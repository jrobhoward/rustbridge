//! FFI log callback management

use parking_lot::RwLock;
use rustbridge_core::LogLevel;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering, fence};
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

/// Manager for FFI log callbacks
///
/// Each plugin can register its own log callback. The callback is cleared
/// when the plugin that registered it shuts down to prevent use-after-free
/// (the callback function pointer is tied to the plugin's FFI arena lifetime).
///
/// Log level is shared globally and persists across plugin reload cycles.
#[derive(Debug)]
pub struct LogCallbackManager {
    /// Each call in progress holds a reference to the callback
    callback: RwLock<Option<Arc<LogCallback>>>,
    level: AtomicU8,
    /// Number of active plugins using this callback manager
    ref_count: AtomicUsize,
}

impl LogCallbackManager {
    /// Create a new callback manager
    pub fn new() -> Self {
        Self {
            callback: RwLock::new(None),
            level: AtomicU8::new(LogLevel::Info as u8),
            ref_count: AtomicUsize::new(0),
        }
    }

    /// Get the global callback manager instance
    pub fn global() -> &'static LogCallbackManager {
        CALLBACK_MANAGER.get_or_init(LogCallbackManager::new)
    }

    /// Set the log callback
    ///
    /// Waits for calls to the previous callback to finish, because the host may
    /// free it as soon as this returns.
    pub fn set_callback(&self, callback: Option<LogCallback>) {
        let previous = std::mem::replace(&mut *self.callback.write(), callback.map(Arc::new));
        let Some(previous) = previous else {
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

    /// Register a plugin with the callback manager
    ///
    /// This increments the reference count and optionally sets the callback.
    /// If a callback is provided, it replaces any existing callback.
    ///
    /// **Important**: The callback function pointer is tied to the plugin's
    /// FFI arena lifetime. When the plugin shuts down, the callback becomes
    /// invalid and must be cleared before the arena is closed.
    ///
    /// This should be called during plugin initialization.
    pub fn register_plugin(&self, callback: Option<LogCallback>) {
        // Increment reference count
        self.ref_count.fetch_add(1, Ordering::SeqCst);

        // Set callback if provided
        if callback.is_some() {
            self.set_callback(callback);
        }
    }

    /// Unregister a plugin from the callback manager
    ///
    /// **Critical**: This ALWAYS clears the callback to prevent use-after-free.
    /// The callback function pointer is tied to the plugin's FFI arena, which
    /// will be closed immediately after this function returns. If we didn't
    /// clear the callback, any subsequent logging would call an invalid pointer.
    ///
    /// This means that with multiple plugins, the last one to unregister will
    /// disable logging for any remaining plugins until they re-register a callback.
    /// This is a safety trade-off: we prioritize crash prevention over convenience.
    ///
    /// Note: The reload handle is NOT cleared because logging initialization
    /// only happens once per process. The reload handle must persist across
    /// plugin reload cycles.
    ///
    /// This should be called during plugin shutdown.
    pub fn unregister_plugin(&self) {
        // ALWAYS clear the callback first, before decrementing ref count.
        // This prevents use-after-free when the plugin's arena is closed.
        self.set_callback(None);

        let prev_count = self.ref_count.fetch_sub(1, Ordering::SeqCst);

        if prev_count == 1 {
            tracing::debug!("Last plugin unregistered, cleared log callback");
        } else {
            tracing::debug!(
                "Plugin unregistered, cleared log callback (safety). {} plugins remaining",
                prev_count - 1
            );
        }
    }

    /// Get the current reference count (number of active plugins)
    pub fn plugin_count(&self) -> usize {
        self.ref_count.load(Ordering::SeqCst)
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

        // Get callback. Holding a reference keeps `set_callback` waiting.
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
