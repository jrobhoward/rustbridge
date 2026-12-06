//! FFI log callback management

use parking_lot::{Mutex, RwLock};
use rustbridge_core::LogLevel;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering, fence};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// How long to wait for calls to a callback that is being removed
///
/// A limit is needed because a call may never finish: for example, it may be
/// waiting for the thread that is shutting the plugin down.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

thread_local! {
    /// The log callbacks this thread is inside
    static CALLS: RefCell<Vec<*const LogCallback>> = const { RefCell::new(Vec::new()) };
}

/// FFI callback function type for logging
///
/// # Parameters
/// - `level`: Log level (0=Trace, 1=Debug, 2=Info, 3=Warn, 4=Error)
/// - `target`: Log target (module path), null-terminated C string
/// - `message`: Log message, pointer to UTF-8 bytes
/// - `message_len`: Length of the message in bytes
///
/// # Safety
/// The callback is invoked from Rust code. The `target` string is null-terminated.
/// The `message` pointer is valid for `message_len` bytes during the callback.
pub type LogCallback = extern "C" fn(
    level: u8,
    target: *const std::ffi::c_char,
    message: *const u8,
    message_len: usize,
);

/// Global log callback manager
static CALLBACK_MANAGER: OnceLock<LogCallbackManager> = OnceLock::new();

/// Identifies one plugin instance's registration with a [`LogCallbackManager`]
///
/// Returned by [`LogCallbackManager::register_plugin`] and given back, once, to
/// [`LogCallbackManager::unregister_plugin`]. It cannot be made by hand.
#[derive(Debug)]
pub struct CallbackRegistration(u64);

/// One live registration: a plugin instance and the callback it gave, if any
///
/// The callback is one `Arc` for the registration's whole life, used each time
/// it becomes the callback in use. Log calls hold clones of it, so the
/// registration can wait for every call to its callback, whichever
/// registration replaced it.
#[derive(Debug)]
struct Entry {
    id: u64,
    callback: Option<Arc<LogCallback>>,
}

/// The live registrations, and which of them owns the callback in use
#[derive(Debug, Default)]
struct Registrations {
    /// Oldest first
    entries: Vec<Entry>,
    /// The registration whose callback is in use, if any
    owner: Option<u64>,
}

/// Manager for FFI log callbacks
///
/// Every plugin instance registers with the manager when it starts and
/// unregisters when it shuts down. The callback in use is the one given by the
/// most recently registered instance that has one. When that instance
/// unregisters, the callback of the instance before it takes over again, so
/// closing one instance does not silence another. The callback is removed when
/// no instance that has one is left, before the host may free it.
///
/// Log level is shared globally and persists across plugin reload cycles.
#[derive(Debug)]
pub struct LogCallbackManager {
    /// The callback in use. Each call in progress holds a reference to it.
    callback: RwLock<Option<Arc<LogCallback>>>,
    /// Live registrations. Never held while the callback runs or is waited for.
    registrations: Mutex<Registrations>,
    next_id: AtomicU64,
    level: AtomicU8,
}

impl LogCallbackManager {
    /// Create a new callback manager
    pub fn new() -> Self {
        Self {
            callback: RwLock::new(None),
            registrations: Mutex::new(Registrations::default()),
            next_id: AtomicU64::new(0),
            level: AtomicU8::new(LogLevel::Info as u8),
        }
    }

    /// Get the global callback manager instance
    pub fn global() -> &'static LogCallbackManager {
        CALLBACK_MANAGER.get_or_init(LogCallbackManager::new)
    }

    /// Register a plugin instance, with its log callback if it has one
    ///
    /// If the instance has a callback, it becomes the callback in use. A
    /// callback it replaces belongs to an instance that is still registered,
    /// whose own [`Self::unregister_plugin`] waits for calls to it.
    pub fn register_plugin(&self, callback: Option<LogCallback>) -> CallbackRegistration {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut registrations = self.registrations.lock();
        registrations.entries.push(Entry {
            id,
            callback: callback.map(Arc::new),
        });
        self.settle(&mut registrations);
        CallbackRegistration(id)
    }

    /// Unregister a plugin instance
    ///
    /// Removes only this instance's registration. If it owned the callback in
    /// use, the callback of the previous instance that has one takes over, or
    /// none does. Waits for calls to this instance's callback to finish, even if
    /// another instance's registration replaced it earlier, so the host may free
    /// it once this returns. A call on this thread to that callback does not
    /// wait for itself.
    ///
    /// This should be called during plugin shutdown, after the plugin's threads
    /// have stopped.
    pub fn unregister_plugin(&self, registration: CallbackRegistration) {
        let (own, remaining) = {
            let mut registrations = self.registrations.lock();
            let own = registrations
                .entries
                .iter()
                .position(|entry| entry.id == registration.0)
                .and_then(|index| registrations.entries.remove(index).callback);
            // If the callback in use changes, the one it replaces is `own`,
            // whose reference from the callback in use is dropped here
            self.settle(&mut registrations);
            (own, registrations.entries.len())
        };
        Self::wait_for_calls(own);
        tracing::debug!(
            "Plugin unregistered from log callbacks, {} remaining",
            remaining
        );
    }

    /// Get the current number of registered plugin instances
    pub fn plugin_count(&self) -> usize {
        self.registrations.lock().entries.len()
    }

    /// Get the current log callback
    pub fn get_callback(&self) -> Option<LogCallback> {
        self.callback.read().as_deref().copied()
    }

    /// Set the log level
    pub fn set_level(&self, level: LogLevel) {
        self.level.store(level as u8, Ordering::SeqCst);
    }

    /// Get the current log level
    pub fn level(&self) -> LogLevel {
        LogLevel::from_u8(self.level.load(Ordering::SeqCst))
    }

    /// Check if a log level is enabled
    pub fn is_enabled(&self, level: LogLevel) -> bool {
        level >= self.level()
    }

    /// Make the callback in use match the registrations
    ///
    /// Must be called with the registrations lock held.
    fn settle(&self, registrations: &mut Registrations) {
        let owner = registrations
            .entries
            .iter()
            .rev()
            .find(|entry| entry.callback.is_some());
        let owner_id = owner.map(|entry| entry.id);
        if owner_id == registrations.owner {
            return;
        }
        let next = owner.and_then(|entry| entry.callback.clone());
        registrations.owner = owner_id;
        *self.callback.write() = next;
    }

    /// Wait for calls to a removed registration's callback to finish
    ///
    /// The registration and the callback in use no longer refer to it, so the
    /// only other references are calls in progress. Gives up after
    /// [`CALL_TIMEOUT`], because a call may be waiting for the thread that is
    /// waiting here. Must be called without any lock held.
    fn wait_for_calls(removed: Option<Arc<LogCallback>>) {
        let Some(previous) = removed else {
            return;
        };

        // Calls on this thread can't finish until this returns
        let id = Arc::as_ptr(&previous);
        let own_calls = CALLS
            .try_with(|calls| calls.borrow().iter().filter(|call| **call == id).count())
            .unwrap_or(0);
        let references = 1 + own_calls;
        let deadline = Instant::now() + CALL_TIMEOUT;
        while Arc::strong_count(&previous) > references && Instant::now() < deadline {
            thread::sleep(Duration::from_micros(100));
        }
        // Pairs with the release when a call drops its reference
        fence(Ordering::Acquire);
    }

    /// Invoke the callback if set and level is enabled
    ///
    /// # Safety
    /// The callback must be a valid function pointer that follows the
    /// LogCallback signature contract.
    pub fn log(&self, level: LogLevel, target: &str, message: &str) {
        // Check if level is enabled
        if !self.is_enabled(level) {
            return;
        }

        // Get callback. Holding a reference keeps `wait_for_calls` waiting.
        let callback = self.callback.read().clone();
        let Some(callback) = callback else {
            return;
        };

        // Prepare target as C string
        let target_cstring = match std::ffi::CString::new(target) {
            Ok(s) => s,
            Err(_) => return, // Invalid target string
        };

        // Invoke callback. `CALLS` is not available while the thread is exiting.
        let _ = CALLS.try_with(|calls| calls.borrow_mut().push(Arc::as_ptr(&callback)));
        callback(
            level as u8,
            target_cstring.as_ptr(),
            message.as_ptr(),
            message.len(),
        );
        let _ = CALLS.try_with(|calls| calls.borrow_mut().pop());
    }
}

impl Default for LogCallbackManager {
    fn default() -> Self {
        Self::new()
    }
}

// Ensure LogCallbackManager is thread-safe
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<LogCallbackManager>();
};

#[cfg(test)]
#[path = "callback/callback_tests.rs"]
mod callback_tests;
