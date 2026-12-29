//! Native plugin wrapper for calling plugins loaded via FFI.

use crate::error::{ConsumerError, ConsumerResult};
use crate::extract_dir::ExtractDir;
use crate::ffi_bindings::{
    FfiBuffer, FfiPluginHandle, PluginCallFn, PluginCallRawFn, PluginFreeBufferFn,
    PluginGetRejectedCountFn, PluginGetStateFn, PluginSetLogLevelFn, PluginShutdownFn, RbResponse,
    RbResponseFreeFn,
};
use crate::log_callback::LogSlot;
use libloading::Library;
use rustbridge_core::{LifecycleState, LogLevel, PluginError};
use rustbridge_transport::ResponseStatus;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::ffi::CString;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Where [`NativePlugin::shutdown`] has got to, in `NativePlugin::close_state`
mod close_state {
    /// Not shut down
    pub(super) const OPEN: u8 = 0;
    /// A shutdown is running
    pub(super) const CLOSING: u8 = 1;
    /// The plugin refused to stop, and nothing was torn down: a later
    /// shutdown, from a thread that is not the plugin's, tries again
    pub(super) const REFUSED: u8 = 2;
    /// The plugin stopped
    pub(super) const STOPPED: u8 = 3;
    /// `plugin_shutdown` returned false after removing the plugin, which may
    /// still be running code in the library
    pub(super) const ABANDONED: u8 = 4;
}

/// A loaded native plugin that can be called via FFI.
///
/// The plugin is automatically shut down when dropped.
pub struct NativePlugin {
    /// The loaded shared library (must be kept alive). Unloaded on drop only
    /// if the plugin stopped.
    library: ManuallyDrop<Library>,

    /// Handle to the initialized plugin.
    handle: FfiPluginHandle,

    /// Whether shutdown has begun: calls are refused from then on.
    shutdown: AtomicBool,

    /// One of the [`close_state`] values. The library is unloaded on drop only
    /// if the plugin stopped.
    close_state: AtomicU8,

    // Cached function pointers
    call_fn: PluginCallFn,
    call_raw_fn: Option<PluginCallRawFn>,
    shutdown_fn: PluginShutdownFn,
    get_state_fn: PluginGetStateFn,
    get_rejected_count_fn: PluginGetRejectedCountFn,
    set_log_level_fn: PluginSetLogLevelFn,
    free_buffer_fn: PluginFreeBufferFn,
    rb_response_free_fn: Option<RbResponseFreeFn>,

    /// The log callback, kept until the plugin has shut down.
    log_slot: ManuallyDrop<Option<LogSlot>>,

    /// Where the library was extracted to, if it came from a bundle. Fields are
    /// dropped after `drop` has run, so this deletes it once it is unloaded.
    extract_dir: Option<ExtractDir>,
}

impl std::fmt::Debug for NativePlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativePlugin")
            .field("handle", &self.handle)
            .field("shutdown", &self.shutdown)
            .finish_non_exhaustive()
    }
}

impl NativePlugin {
    /// Create a new NativePlugin from loaded library and handle.
    ///
    /// # Safety
    ///
    /// The caller must ensure:
    /// - `library` contains valid FFI exports
    /// - `handle` is a valid plugin handle from `plugin_init`
    /// - The function pointers are valid for the library's lifetime
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn new(
        library: Library,
        handle: FfiPluginHandle,
        call_fn: PluginCallFn,
        call_raw_fn: Option<PluginCallRawFn>,
        shutdown_fn: PluginShutdownFn,
        get_state_fn: PluginGetStateFn,
        get_rejected_count_fn: PluginGetRejectedCountFn,
        set_log_level_fn: PluginSetLogLevelFn,
        free_buffer_fn: PluginFreeBufferFn,
        rb_response_free_fn: Option<RbResponseFreeFn>,
        log_slot: Option<LogSlot>,
    ) -> Self {
        Self {
            library: ManuallyDrop::new(library),
            handle,
            shutdown: AtomicBool::new(false),
            close_state: AtomicU8::new(close_state::OPEN),
            call_fn,
            call_raw_fn,
            shutdown_fn,
            get_state_fn,
            get_rejected_count_fn,
            set_log_level_fn,
            free_buffer_fn,
            rb_response_free_fn,
            log_slot: ManuallyDrop::new(log_slot),
            extract_dir: None,
        }
    }

    /// Delete this directory once the plugin has been dropped.
    pub(crate) fn set_extract_dir(&mut self, dir: ExtractDir) {
        self.extract_dir = Some(dir);
    }

    /// Make a JSON call to the plugin.
    ///
    /// # Arguments
    ///
    /// * `type_tag` - Message type identifier (e.g., "echo", "user.create")
    /// * `request` - JSON request payload as a string
    ///
    /// # Returns
    ///
    /// The JSON response payload as a string, or an error.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let response = plugin.call("echo", r#"{"message": "Hello"}"#)?;
    /// ```
    pub fn call(&self, type_tag: &str, request: &str) -> ConsumerResult<String> {
        self.ensure_active()?;

        let type_tag_cstr =
            CString::new(type_tag).map_err(|e| ConsumerError::InvalidResponse(e.to_string()))?;

        let request_bytes = request.as_bytes();

        // SAFETY: We validated that the plugin is active and the handle is valid
        let buffer: FfiBuffer = unsafe {
            (self.call_fn)(
                self.handle,
                type_tag_cstr.as_ptr(),
                request_bytes.as_ptr(),
                request_bytes.len(),
            )
        };

        // Always free the buffer when we're done
        let result = self.process_buffer(&buffer);

        // SAFETY: buffer was returned from plugin_call and hasn't been freed
        unsafe {
            let mut buffer = buffer;
            (self.free_buffer_fn)(&mut buffer);
        }

        self.explain_failure(result)
    }

    /// Make a typed call to the plugin with automatic serialization.
    ///
    /// # Arguments
    ///
    /// * `type_tag` - Message type identifier
    /// * `request` - Request value to serialize to JSON
    ///
    /// # Returns
    ///
    /// The deserialized response, or an error.
    ///
    /// # Example
    ///
    /// ```ignore
    /// #[derive(Serialize)]
    /// struct EchoRequest { message: String }
    ///
    /// #[derive(Deserialize)]
    /// struct EchoResponse { message: String, length: usize }
    ///
    /// let response: EchoResponse = plugin.call_typed("echo", &EchoRequest {
    ///     message: "Hello".to_string(),
    /// })?;
    /// ```
    pub fn call_typed<Req, Res>(&self, type_tag: &str, request: &Req) -> ConsumerResult<Res>
    where
        Req: Serialize,
        Res: DeserializeOwned,
    {
        let request_json = serde_json::to_string(request)?;
        let response_json = self.call(type_tag, &request_json)?;
        let response: Res = serde_json::from_str(&response_json)?;
        Ok(response)
    }

    /// Make a binary call to the plugin.
    ///
    /// This is used for high-performance binary transport.
    ///
    /// # Arguments
    ///
    /// * `message_id` - Numeric message identifier
    /// * `request` - Raw request bytes
    ///
    /// # Returns
    ///
    /// The raw response bytes, or an error.
    ///
    /// # Errors
    ///
    /// Returns `ConsumerError::MissingSymbol` if binary transport is not available.
    pub fn call_raw(&self, message_id: u32, request: &[u8]) -> ConsumerResult<Vec<u8>> {
        self.ensure_active()?;

        let call_raw_fn = self.call_raw_fn.ok_or_else(|| {
            ConsumerError::MissingSymbol("plugin_call_raw (binary transport not available)".into())
        })?;

        let rb_response_free_fn = self.rb_response_free_fn.ok_or_else(|| {
            ConsumerError::MissingSymbol("rb_response_free (binary transport not available)".into())
        })?;

        // SAFETY: We validated that the plugin is active and the handle is valid
        let response: RbResponse = unsafe {
            call_raw_fn(
                self.handle,
                message_id,
                request.as_ptr() as *const std::ffi::c_void,
                request.len(),
            )
        };

        // Extract data before freeing
        let result = if response.is_error() {
            let error_msg = if response.data.is_null() {
                "Unknown error".to_string()
            } else {
                // SAFETY: the response is valid until it is freed below
                let slice = unsafe { response.as_slice() };
                String::from_utf8_lossy(slice).into_owned()
            };
            Err(call_failed(response.error_code, &error_msg))
        } else {
            // SAFETY: success response data is valid for len bytes
            let data = unsafe { response.as_slice().to_vec() };
            Ok(data)
        };

        // SAFETY: response was returned from plugin_call_raw and hasn't been freed
        unsafe {
            let mut response = response;
            rb_response_free_fn(&mut response);
        }

        self.explain_failure(result)
    }

    /// Get the current lifecycle state of the plugin.
    ///
    /// Once [`Self::shutdown`] has been called this is `Stopped`, as calls are
    /// refused, even when the plugin refused to stop.
    pub fn state(&self) -> LifecycleState {
        if self.shutdown.load(Ordering::SeqCst) {
            return LifecycleState::Stopped;
        }

        // SAFETY: the library stays loaded while `self` is borrowed. Handles
        // are never reused, so one that was shut down gives 255.
        let state_code = unsafe { (self.get_state_fn)(self.handle) };
        if state_code == UNKNOWN_HANDLE && self.shutdown.load(Ordering::SeqCst) {
            // A shutdown on another thread removed the handle during the query
            return LifecycleState::Stopped;
        }
        state_from_u8(state_code)
    }

    /// Get the number of requests rejected due to concurrency limits.
    pub fn rejected_request_count(&self) -> u64 {
        // SAFETY: handle is valid
        unsafe { (self.get_rejected_count_fn)(self.handle) }
    }

    /// Check if binary transport is available.
    pub fn has_binary_transport(&self) -> bool {
        self.call_raw_fn.is_some() && self.rb_response_free_fn.is_some()
    }

    /// Set the log level for the plugin.
    pub fn set_log_level(&self, level: LogLevel) {
        // SAFETY: handle is valid
        unsafe { (self.set_log_level_fn)(self.handle, level as u8) }
    }

    /// Shutdown the plugin gracefully.
    ///
    /// This is called automatically when the plugin is dropped, but can be
    /// called explicitly to handle shutdown errors. Calls are refused from the
    /// first shutdown on.
    ///
    /// A plugin refuses to stop when this is called on one of its own threads,
    /// for example from a log callback on a worker: this then returns an error,
    /// and the plugin keeps running. Calling it again from another thread, or
    /// dropping the plugin there, tries again. Otherwise only the first call
    /// does anything.
    pub fn shutdown(&self) -> ConsumerResult<()> {
        self.shutdown.store(true, Ordering::SeqCst);

        // One shutdown at a time; a refused one may be tried again
        let claimed = [close_state::OPEN, close_state::REFUSED]
            .into_iter()
            .any(|from| {
                self.close_state
                    .compare_exchange(
                        from,
                        close_state::CLOSING,
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                    )
                    .is_ok()
            });
        if !claimed {
            return Ok(());
        }

        // SAFETY: the handle is valid until plugin_shutdown returns true, and
        // this is the only shutdown in progress
        let success = unsafe { (self.shutdown_fn)(self.handle) };

        if success {
            self.close_state
                .store(close_state::STOPPED, Ordering::SeqCst);
            return Ok(());
        }

        // The plugin may still be running code in the library, so it stays
        // loaded. If the handle is still known, the plugin refused before
        // tearing anything down, and another shutdown may succeed.
        // SAFETY: the library is loaded, and a removed handle gives 255
        let refused = unsafe { (self.get_state_fn)(self.handle) } != UNKNOWN_HANDLE;
        self.close_state.store(
            if refused {
                close_state::REFUSED
            } else {
                close_state::ABANDONED
            },
            Ordering::SeqCst,
        );
        Err(ConsumerError::InitFailed(
            "plugin shutdown returned false".to_string(),
        ))
    }

    /// Refuse calls after shutdown, when the handle is no longer valid.
    ///
    /// The plugin checks its own state on every call, so its state is asked
    /// for only after a call fails (see [`Self::explain_failure`]). Asking
    /// before every call made calls on several threads contend for the
    /// plugin's handle.
    fn ensure_active(&self) -> ConsumerResult<()> {
        if self.shutdown.load(Ordering::SeqCst) {
            Err(ConsumerError::NotActive(LifecycleState::Stopped))
        } else {
            Ok(())
        }
    }

    /// Report a call the plugin refused for its state as `NotActive`.
    ///
    /// Only an invalid-state error (code 1, which is also what a removed
    /// handle gives) is replaced. Any other error is the call's own: a call
    /// that panicked, for example, fails with code 11 and leaves the plugin
    /// Failed, and must not be reported as refused.
    fn explain_failure<T>(&self, result: ConsumerResult<T>) -> ConsumerResult<T> {
        if let Err(ConsumerError::CallFailed(PluginError::InvalidState { .. })) = &result {
            let state = self.state();
            if !state.can_handle_requests() {
                return Err(ConsumerError::NotActive(state));
            }
        }
        result
    }

    /// Process a buffer response from the plugin.
    fn process_buffer(&self, buffer: &FfiBuffer) -> ConsumerResult<String> {
        if buffer.is_error() {
            if buffer.is_empty() {
                return Err(call_failed(buffer.error_code, "Unknown error"));
            }
            // SAFETY: the caller frees the buffer after this function returns
            let data = unsafe { buffer.as_slice() };
            // Errors from before the handler runs, and panics, are plain text
            return Err(match parse_response(data) {
                Err(e @ ConsumerError::CallFailed(_)) => e,
                _ => call_failed(buffer.error_code, &String::from_utf8_lossy(data)),
            });
        }

        // SAFETY: success buffer data is valid JSON
        let data = unsafe { buffer.as_slice() };

        parse_response(data)
    }
}

impl Drop for NativePlugin {
    fn drop(&mut self) {
        // Ignore errors on drop. A shutdown refused earlier is tried again here.
        let _ = self.shutdown();
        // A plugin that did not stop may still be running code in the library,
        // and logging through the callback: leave both in place
        if *self.close_state.get_mut() == close_state::STOPPED {
            // SAFETY: each is dropped once, here, and not used afterwards
            unsafe {
                ManuallyDrop::drop(&mut self.log_slot);
                ManuallyDrop::drop(&mut self.library);
            }
        }
    }
}

// SAFETY: NativePlugin owns all its data and the library is thread-safe.
// The FFI functions are designed to be called from any thread.
unsafe impl Send for NativePlugin {}

// SAFETY: The FFI functions may be called from several threads at once; the
// plugin synchronizes its own state. All function pointers are constant after
// initialization, and `shutdown` is atomic.
unsafe impl Sync for NativePlugin {}

/// What `plugin_get_state` returns for a handle it does not know
const UNKNOWN_HANDLE: u8 = 255;

/// Convert a u8 state code to LifecycleState.
fn state_from_u8(code: u8) -> LifecycleState {
    match code {
        0 => LifecycleState::Installed,
        1 => LifecycleState::Starting,
        2 => LifecycleState::Active,
        3 => LifecycleState::Stopping,
        4 => LifecycleState::Stopped,
        5 => LifecycleState::Failed,
        _ => LifecycleState::Failed, // Unknown state treated as failed
    }
}

/// Get the payload of a response envelope, as JSON
fn parse_response(data: &[u8]) -> ConsumerResult<String> {
    // Like `ResponseEnvelope`, but does not parse the payload
    #[derive(Deserialize)]
    struct Envelope<'a> {
        status: ResponseStatus,
        #[serde(borrow)]
        payload: Option<&'a RawValue>,
        error_code: Option<u32>,
        error_message: Option<String>,
    }

    let envelope: Envelope =
        serde_json::from_slice(data).map_err(|e| ConsumerError::InvalidResponse(e.to_string()))?;

    if envelope.status == ResponseStatus::Success {
        Ok(envelope.payload.map_or("null", RawValue::get).to_string())
    } else {
        let code = envelope.error_code.unwrap_or(11);
        let message = envelope.error_message.unwrap_or_default();
        Err(call_failed(code, &message))
    }
}

/// Create the error for a failed call
///
/// Plugins send the whole text of a `PluginError`, which starts with a prefix
/// for its type. The prefix is removed here, because displaying the new error
/// adds it again.
fn call_failed(code: u32, message: &str) -> ConsumerError {
    let prefix = PluginError::from_code(code, String::new()).to_string();
    let message = message.strip_prefix(&prefix).unwrap_or(message);
    ConsumerError::CallFailed(PluginError::from_code(code, message.to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]

    use super::*;

    #[test]
    fn state_from_u8___valid_codes___returns_correct_state() {
        assert_eq!(state_from_u8(0), LifecycleState::Installed);
        assert_eq!(state_from_u8(1), LifecycleState::Starting);
        assert_eq!(state_from_u8(2), LifecycleState::Active);
        assert_eq!(state_from_u8(3), LifecycleState::Stopping);
        assert_eq!(state_from_u8(4), LifecycleState::Stopped);
        assert_eq!(state_from_u8(5), LifecycleState::Failed);
    }

    #[test]
    fn state_from_u8___invalid_code___returns_failed() {
        assert_eq!(state_from_u8(255), LifecycleState::Failed);
        assert_eq!(state_from_u8(100), LifecycleState::Failed);
    }

    #[test]
    fn parse_response___success___returns_payload_unchanged() {
        let data = br#"{"status":"success","payload":{"b": 1.50, "a": [1, 2]}}"#;

        let payload = parse_response(data).unwrap();

        assert_eq!(payload, r#"{"b": 1.50, "a": [1, 2]}"#);
    }

    #[test]
    fn parse_response___no_payload___returns_null() {
        let payload = parse_response(br#"{"status":"success"}"#).unwrap();

        assert_eq!(payload, "null");
    }

    #[test]
    fn parse_response___error___returns_call_failed() {
        let data = br#"{"status":"error","error_code":6,"error_message":"no such type"}"#;

        let error = parse_response(data).unwrap_err();

        assert!(matches!(error, ConsumerError::CallFailed(_)));
        assert!(error.to_string().contains("no such type"));
    }
}
