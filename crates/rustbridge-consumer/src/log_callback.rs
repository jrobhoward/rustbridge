//! Routes log messages from each plugin to its own callback.
//!
//! The C log callback has no context argument, so plugins can only be told apart by the
//! function they call. Each plugin with a callback gets its own slot, and a trampoline
//! function that calls the callback in that slot.

use crate::ffi_bindings::LogCallback;
use rustbridge_core::{LogLevel, drop_contained};
use std::ffi::{CStr, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, PoisonError, RwLock};

/// Rust-friendly log callback type.
///
/// This callback receives log messages from the plugin. It runs on the thread making a call and
/// on the plugin's own threads, sometimes on several at once. A panic in it is caught, and the
/// plugin keeps running.
///
/// It must not wait for the thread that shuts the plugin down, or the shutdown never returns, and
/// it must not shut the plugin down itself: a shutdown on one of the plugin's threads is refused.
///
/// Plugins loaded from the same library file share one callback: the one given by the most
/// recently loaded plugin that has one. When that plugin shuts down, the previous one's callback
/// takes over. Plugins loaded from bundles are not affected, as each gets its own copy of the
/// library.
pub type LogCallbackFn = Arc<dyn Fn(LogLevel, &str, &str) + Send + Sync>;

type Trampoline = unsafe extern "C" fn(u8, *const c_char, *const u8, usize);

macro_rules! trampolines {
    ($($row:literal)*) => {
        [$(
            trampoline::<{ $row * 8 }>,
            trampoline::<{ $row * 8 + 1 }>,
            trampoline::<{ $row * 8 + 2 }>,
            trampoline::<{ $row * 8 + 3 }>,
            trampoline::<{ $row * 8 + 4 }>,
            trampoline::<{ $row * 8 + 5 }>,
            trampoline::<{ $row * 8 + 6 }>,
            trampoline::<{ $row * 8 + 7 }>,
        )*]
    };
}

/// How many plugins can have a log callback at the same time.
const SLOT_COUNT: usize = 256;

static SLOTS: [RwLock<Option<LogCallbackFn>>; SLOT_COUNT] =
    [const { RwLock::new(None) }; SLOT_COUNT];

static TRAMPOLINES: [Trampoline; SLOT_COUNT] = trampolines!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
);

/// A plugin's log callback. Messages stop reaching it when this is dropped.
pub(crate) struct LogSlot(usize);

impl LogSlot {
    /// Install a callback, or return `None` if all slots are in use.
    pub(crate) fn new(callback: LogCallbackFn) -> Option<Self> {
        SLOTS.iter().enumerate().find_map(|(index, slot)| {
            let mut slot = slot.write().unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                return None;
            }
            *slot = Some(callback.clone());
            Some(Self(index))
        })
    }

    /// The function to pass to the plugin.
    pub(crate) fn ffi_callback(&self) -> LogCallback {
        Some(TRAMPOLINES[self.0])
    }
}

impl Drop for LogSlot {
    fn drop(&mut self) {
        let callback = SLOTS[self.0]
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Dropping the callback can run the host's code, so the lock is released first
        drop(callback);
    }
}

/// FFI-compatible log callback that forwards to the callback in slot `SLOT`.
///
/// # Safety
/// - `target` must be a valid null-terminated C string or null
/// - `message` must be valid for `message_len` bytes or null
unsafe extern "C" fn trampoline<const SLOT: usize>(
    level: u8,
    target: *const c_char,
    message: *const u8,
    message_len: usize,
) {
    // A panic must not unwind into the plugin
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller upholds the same requirements
        unsafe { forward(SLOT, level, target, message, message_len) }
    }));
    if let Err(payload) = result {
        // Dropping it can panic too
        drop_contained(payload);
    }
}

/// Forward a log message to the callback in a slot.
///
/// # Safety
/// See [`trampoline`].
unsafe fn forward(
    slot: usize,
    level: u8,
    target: *const c_char,
    message: *const u8,
    message_len: usize,
) {
    let callback = SLOTS[slot]
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(callback) = callback else {
        return;
    };

    let target = if target.is_null() {
        ""
    } else {
        // SAFETY: target is a valid null-terminated C string
        unsafe { CStr::from_ptr(target) }.to_str().unwrap_or("")
    };

    let message = if message.is_null() || message_len == 0 {
        ""
    } else {
        // SAFETY: message is valid for message_len bytes (NOT null-terminated)
        let bytes = unsafe { std::slice::from_raw_parts(message, message_len) };
        std::str::from_utf8(bytes).unwrap_or("")
    };

    callback(LogLevel::from_u8(level), target, message);
}

#[cfg(test)]
#[path = "log_callback_tests.rs"]
mod log_callback_tests;
