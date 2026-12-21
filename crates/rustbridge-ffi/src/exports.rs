//! C ABI exported functions
//!
//! These functions are the FFI entry points called by host languages.

use crate::binary_types::RbResponse;
use crate::buffer::FfiBuffer;
use crate::handle::{PluginHandle, PluginHandleManager};
use crate::panic_guard::{catch_panic, catch_panic_or};
use crate::probes::Call;
use parking_lot::Mutex;
use rustbridge_core::{LogLevel, PluginConfig};
use rustbridge_logging::{CallbackRegistration, LogCallback, LogCallbackManager};
use rustbridge_transport::{ResponseEnvelope, ResponseStatus};
use serde::Serialize;
use serde_json::value::RawValue;
use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

/// Opaque handle type for FFI
pub type FfiPluginHandle = *mut c_void;

/// Initialize a plugin instance
///
/// # Parameters
/// - `plugin_ptr`: Pointer to the plugin instance (from plugin_create)
/// - `config_json`: JSON configuration bytes (can be null for defaults)
/// - `config_len`: Length of config_json
/// - `log_callback`: Optional log callback function
///
/// # Returns
/// Handle to the initialized plugin, or null on failure
///
/// # Safety
/// - `plugin_ptr` must be a valid pointer from `plugin_create`. This call takes ownership of
///   it, even on failure, so it must not be used again
/// - `config_json` must be valid for `config_len` bytes if not null
/// - The log callback must remain valid for the lifetime of the plugin
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_init(
    plugin_ptr: *mut c_void,
    config_json: *const u8,
    config_len: usize,
    log_callback: Option<LogCallback>,
) -> FfiPluginHandle {
    // Wrap in panic handler (handle_id = 0 since no handle exists yet)
    catch_panic_or(
        0,
        ptr::null_mut(),
        // SAFETY: same requirements as this function
        AssertUnwindSafe(|| unsafe {
            plugin_init_impl(plugin_ptr, config_json, config_len, log_callback)
        }),
    )
}

/// Internal implementation of plugin_init (wrapped by panic handler)
unsafe fn plugin_init_impl(
    plugin_ptr: *mut c_void,
    config_json: *const u8,
    config_len: usize,
    log_callback: Option<LogCallback>,
) -> FfiPluginHandle {
    // Validate plugin pointer
    if plugin_ptr.is_null() {
        return ptr::null_mut();
    }

    // Before anything here can use a thread-local variable
    crate::pin::keep_library_loaded();

    // Take ownership of the plugin, so that every early return drops it
    // SAFETY: caller guarantees plugin_ptr is from plugin_create
    let plugin: Box<Box<dyn rustbridge_core::Plugin>> =
        unsafe { Box::from_raw(plugin_ptr as *mut Box<dyn rustbridge_core::Plugin>) };

    // Parse configuration FIRST (before initializing logging)
    let config = if config_json.is_null() || config_len == 0 {
        PluginConfig::default()
    } else {
        // SAFETY: caller guarantees config_json is valid for config_len bytes
        let config_slice = unsafe { std::slice::from_raw_parts(config_json, config_len) };
        match PluginConfig::from_json(config_slice) {
            Ok(c) => c,
            Err(e) => {
                // Can't use tracing yet since logging isn't initialized
                if let Some(callback) = log_callback {
                    let message = format!("Failed to parse config: {}", e);
                    callback(
                        LogLevel::Error as u8,
                        c"rustbridge_ffi".as_ptr(),
                        message.as_ptr(),
                        message.len(),
                    );
                }
                return ptr::null_mut();
            }
        }
    };

    // Register plugin with callback manager, until init fails or the plugin shuts down
    let mut log_registration = LogRegistration::new(log_callback);

    // Set the log level from config BEFORE initializing logging
    rustbridge_logging::set_log_level(config.log_level);

    // Initialize logging with the configured level
    rustbridge_logging::init_logging();

    // Install panic hook to log panics via FFI callback
    crate::panic_guard::install_panic_hook();

    // A plugin that is constructed from its config is only a placeholder until now
    let plugin = match plugin.__build(&config) {
        Ok(Some(built)) => built,
        Ok(None) => *plugin,
        Err(e) => {
            tracing::error!("Failed to create plugin: {}", e);
            return ptr::null_mut();
        }
    };

    // Create the handle
    let handle = match PluginHandle::new(plugin, config) {
        Ok(h) => h,
        Err(e) => {
            tracing::error!("Failed to create handle: {}", e);
            return ptr::null_mut();
        }
    };

    // Start the plugin
    if let Err(e) = handle.start() {
        tracing::error!("Failed to start plugin: {}", e);
        return ptr::null_mut();
    }

    // The handle keeps the log registration until shutdown
    log_registration.keep_until_shutdown(&handle);

    // Register and return handle
    let id = PluginHandleManager::global().register(handle);

    // Store ID in the handle
    if let Some(h) = PluginHandleManager::global().get(id) {
        h.set_id(id);
    }

    id as FfiPluginHandle
}

/// A plugin instance's registration with the log callback manager
///
/// Dropping it removes the instance's registration, and with it the host's log
/// callback if the instance owns it. The host may free the callback as soon as
/// a failed `plugin_init` or any `plugin_shutdown` returns, so this must also
/// happen when they return early or panic. Once the plugin is started, the
/// handle keeps the registration until `plugin_shutdown` takes it back.
struct LogRegistration(Option<CallbackRegistration>);

impl LogRegistration {
    fn new(log_callback: Option<LogCallback>) -> Self {
        Self(Some(
            LogCallbackManager::global().register_plugin(log_callback),
        ))
    }

    /// Hand the registration to the handle, which keeps it until shutdown
    fn keep_until_shutdown(&mut self, handle: &PluginHandle) {
        if let Some(registration) = self.0.take() {
            handle.set_log_registration(registration);
        }
    }

    /// Take back the registration of a plugin that is shutting down
    fn resume(registration: Option<CallbackRegistration>) -> Self {
        Self(registration)
    }
}

impl Drop for LogRegistration {
    fn drop(&mut self) {
        if let Some(registration) = self.0.take() {
            LogCallbackManager::global().unregister_plugin(registration);
        }
    }
}

/// Make a synchronous call to the plugin
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
/// - `type_tag`: Message type identifier (null-terminated C string)
/// - `request`: Request payload bytes
/// - `request_len`: Length of request payload
///
/// # Returns
/// FfiBuffer containing the response (must be freed with plugin_free_buffer)
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
/// - `type_tag` must be a valid null-terminated C string
/// - `request` must be valid for `request_len` bytes
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_call(
    handle: FfiPluginHandle,
    type_tag: *const std::ffi::c_char,
    request: *const u8,
    request_len: usize,
) -> FfiBuffer {
    // Wrap in panic handler
    let handle_id = handle as u64;
    match catch_panic(
        handle_id,
        // SAFETY: same requirements as this function
        AssertUnwindSafe(|| unsafe { plugin_call_impl(handle, type_tag, request, request_len) }),
    ) {
        Ok(result) => result,
        Err(error_buffer) => error_buffer,
    }
}

/// Internal implementation of plugin_call (wrapped by panic handler)
unsafe fn plugin_call_impl(
    handle: FfiPluginHandle,
    type_tag: *const std::ffi::c_char,
    request: *const u8,
    request_len: usize,
) -> FfiBuffer {
    // Validate handle
    let id = handle as u64;
    let plugin_handle = match PluginHandleManager::global().lookup(id) {
        Some(h) => h,
        None => return FfiBuffer::error(1, "Invalid handle"),
    };

    // Parse type tag
    let type_tag_str = if type_tag.is_null() {
        return FfiBuffer::error(4, "Type tag is null");
    } else {
        // SAFETY: caller guarantees type_tag is a valid null-terminated C string
        match unsafe { std::ffi::CStr::from_ptr(type_tag) }.to_str() {
            Ok(s) => s,
            Err(_) => return FfiBuffer::error(4, "Invalid type tag encoding"),
        }
    };

    // Get request data
    let request_data = if request.is_null() || request_len == 0 {
        &[]
    } else {
        // SAFETY: caller guarantees request is valid for request_len bytes
        unsafe { std::slice::from_raw_parts(request, request_len) }
    };

    // Make the call
    let call = Call::json(type_tag_str, request_data);
    let buffer = match plugin_handle.call(type_tag_str, request_data) {
        Ok(response_data) => {
            // Wrap in response envelope
            match success_envelope(&response_data) {
                Ok(bytes) => FfiBuffer::from_vec(bytes),
                Err(e) => FfiBuffer::error(5, &format!("Serialization error: {}", e)),
            }
        }
        Err(e) => {
            let envelope = ResponseEnvelope::from_error(&e);
            match envelope.to_bytes() {
                Ok(bytes) => {
                    let mut buf = FfiBuffer::from_vec(bytes);
                    buf.error_code = e.error_code();
                    buf
                }
                Err(se) => FfiBuffer::error(e.error_code(), &format!("{}: {}", e, se)),
            }
        }
    };

    // SAFETY: the buffer was just created, and nothing else has access to it yet
    call.done(buffer.error_code, unsafe { buffer.as_slice() });
    buffer
}

/// Wrap a plugin's response in a [`ResponseEnvelope`]
///
/// The response is checked to be valid JSON, then copied as it is. Parsing it
/// into a value and writing it again would take much longer.
fn success_envelope(response: &[u8]) -> Result<Vec<u8>, serde_json::Error> {
    #[derive(Serialize)]
    struct Envelope<'a> {
        status: ResponseStatus,
        payload: &'a RawValue,
    }

    serde_json::to_vec(&Envelope {
        status: ResponseStatus::Success,
        payload: serde_json::from_slice(response)?,
    })
}

/// Free a buffer returned by plugin_call
///
/// # Safety
/// - `buffer` must be a valid FfiBuffer from plugin_call
/// - Must only be called once per buffer
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_free_buffer(buffer: *mut FfiBuffer) {
    catch_panic_or(
        0,
        (),
        AssertUnwindSafe(|| {
            if !buffer.is_null() {
                // SAFETY: caller guarantees buffer is a valid FfiBuffer, freed only once
                unsafe { (*buffer).free() };
            }
        }),
    )
}

/// Shutdown a plugin instance
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
///
/// # Returns
/// true on success, false on failure
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
/// - After this call, the handle is no longer valid
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_shutdown(handle: FfiPluginHandle) -> bool {
    // Wrap in panic handler
    let handle_id = handle as u64;
    catch_panic_or(
        handle_id,
        false,
        AssertUnwindSafe(|| plugin_shutdown_impl(handle)),
    )
}

/// Internal implementation of plugin_shutdown (wrapped by panic handler)
fn plugin_shutdown_impl(handle: FfiPluginHandle) -> bool {
    let id = handle as u64;

    // For example a host's log callback, called on a worker, that closes the
    // plugin. Stopping a runtime from one of its own threads fails partway, and
    // the host would then unload the library under this thread. Refuse instead,
    // leaving the plugin running: hosts keep the library loaded when this
    // returns false.
    if rustbridge_runtime::on_runtime_thread() {
        tracing::error!(
            "plugin_shutdown was called on one of a plugin's own threads; the plugin keeps running"
        );
        return false;
    }

    // Remove from manager
    let plugin_handle = match PluginHandleManager::global().remove(id) {
        Some(h) => h,
        None => return false,
    };

    // Unregister from the callback manager on return, even if on_stop panics
    let _log_registration = LogRegistration::resume(plugin_handle.take_log_registration());

    let timeout_ms = plugin_handle.shutdown_timeout_ms();
    let stopped = match plugin_handle.shutdown(timeout_ms) {
        Ok(()) => true,
        Err(e) => {
            tracing::error!("Shutdown error: {}", e);
            false
        }
    };
    drop_when_unused(plugin_handle, Duration::from_millis(timeout_ms));
    stopped
}

/// Drop a removed plugin instance on this thread, which joins its runtime's
/// threads and runs the plugin's `Drop`
///
/// The registry keeps a removed handle until no lookup that began before the
/// removal is in progress, on any instance. Without the wait, whichever of
/// those calls ended last would drop the instance after `plugin_shutdown` had
/// returned, perhaps a call on another instance. Waits at most `timeout`, and
/// not at all on a thread inside a call, which would wait for itself; the
/// instance is then dropped when the last such call ends, as before.
fn drop_when_unused(mut handle: Arc<PluginHandle>, timeout: Duration) {
    if !crate::registry::in_lookup_on_this_thread() {
        let deadline = Instant::now() + timeout;
        loop {
            match Arc::try_unwrap(handle) {
                Ok(only) => {
                    drop(only);
                    return;
                }
                Err(shared) => handle = shared,
            }
            if Instant::now() >= deadline {
                tracing::warn!("Calls still in progress; the plugin is freed when they end");
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    }
    drop(handle);
}

/// Set the log level for a plugin
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
/// - `level`: Log level (0=Trace, 1=Debug, 2=Info, 3=Warn, 4=Error, 5=Off)
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_set_log_level(handle: FfiPluginHandle, level: u8) {
    let id = handle as u64;

    catch_panic_or(
        id,
        (),
        AssertUnwindSafe(|| {
            if let Some(plugin_handle) = PluginHandleManager::global().lookup(id) {
                plugin_handle.set_log_level(LogLevel::from_u8(level));
            }
        }),
    )
}

/// Get the current state of a plugin
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
///
/// # Returns
/// State code (0=Installed, 1=Starting, 2=Active, 3=Stopping, 4=Stopped, 5=Failed)
/// Returns 255 if handle is invalid or an internal panic was caught
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_get_state(handle: FfiPluginHandle) -> u8 {
    let id = handle as u64;

    catch_panic_or(
        id,
        255,
        AssertUnwindSafe(|| match PluginHandleManager::global().lookup(id) {
            Some(h) => match h.state() {
                rustbridge_core::LifecycleState::Installed => 0,
                rustbridge_core::LifecycleState::Starting => 1,
                rustbridge_core::LifecycleState::Active => 2,
                rustbridge_core::LifecycleState::Stopping => 3,
                rustbridge_core::LifecycleState::Stopped => 4,
                rustbridge_core::LifecycleState::Failed => 5,
                // LifecycleState is non-exhaustive: a new state needs its own code here
                _ => 255,
            },
            None => 255,
        }),
    )
}

/// Get the number of requests rejected due to concurrency limits
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
///
/// # Returns
/// Number of rejected requests since plugin initialization. Returns 0 if handle is invalid
/// or an internal panic was caught.
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_get_rejected_count(handle: FfiPluginHandle) -> u64 {
    let id = handle as u64;

    catch_panic_or(
        id,
        0,
        AssertUnwindSafe(|| match PluginHandleManager::global().lookup(id) {
            Some(h) => h.rejected_request_count(),
            None => 0,
        }),
    )
}

// ============================================================================
// Binary Transport Functions
// ============================================================================

/// Handler function type for binary message processing
///
/// Plugins that want to support binary transport must register handlers
/// using this signature. The handler receives the request struct as raw bytes
/// and must return response bytes (which will be wrapped in RbResponse).
pub type BinaryMessageHandler =
    fn(handle: &PluginHandle, request: &[u8]) -> Result<Vec<u8>, rustbridge_core::PluginError>;

/// Binary message handlers, sorted by message ID. A table is never changed
/// once published: registering a handler publishes a new one.
type HandlerTable = Vec<(u32, BinaryMessageHandler)>;

/// The current handler table, shared by every plugin instance in the process,
/// or null if none has been registered
///
/// Calls read it with one atomic load and no lock, so calls on many threads
/// do not contend for it. Tables that are replaced are kept in
/// [`HandlerRegistry::retired`] until the last [`BinaryHandlerClaim`] is
/// dropped: a call holds a claim through its `PluginHandle`, so no call can
/// still be reading them then.
static BINARY_HANDLERS: AtomicPtr<HandlerTable> = AtomicPtr::new(ptr::null_mut());

/// State that changes only when handlers are registered or claims change
struct HandlerRegistry {
    /// Number of live [`BinaryHandlerClaim`]s
    claims: usize,
    /// Tables replaced since the registry was last cleared, which calls may
    /// still be reading
    retired: Vec<RetiredTable>,
}

/// A replaced handler table, kept as a raw pointer rather than a `Box` until
/// it is freed: a `Box` asserts that nothing else refers to the table, and
/// calls still may (Miri reports this as a data race on the `Box`'s retag)
struct RetiredTable(ptr::NonNull<HandlerTable>);

// SAFETY: a retired table is only freed, under HANDLER_REGISTRY, and the
// table itself (message IDs and function pointers) is Send
unsafe impl Send for RetiredTable {}

static HANDLER_REGISTRY: Mutex<HandlerRegistry> = Mutex::new(HandlerRegistry {
    claims: 0,
    retired: Vec::new(),
});

/// Register a binary message handler
///
/// Call this during plugin initialization to register handlers for
/// binary transport message types.
pub fn register_binary_handler(message_id: u32, handler: BinaryMessageHandler) {
    let mut registry = HANDLER_REGISTRY.lock();
    let current = BINARY_HANDLERS.load(Ordering::Acquire);
    // SAFETY: tables are freed only under HANDLER_REGISTRY, which we hold
    let entries = unsafe { current.as_ref() }.map_or(&[][..], Vec::as_slice);
    let Some(table) = with_handler(entries, message_id, handler) else {
        return;
    };
    BINARY_HANDLERS.store(Box::into_raw(Box::new(table)), Ordering::Release);
    // Calls that loaded it before the store can still read it until it is freed
    if let Some(current) = ptr::NonNull::new(current) {
        registry.retired.push(RetiredTable(current));
    }
}

/// A copy of a table with a handler added or replaced, or `None` if the table
/// already has it
///
/// Every instance registers its handlers when it starts, usually the same ones.
/// Publishing a new table each time would retire one per instance, and those
/// are kept for as long as any instance is open.
fn with_handler(
    table: &[(u32, BinaryMessageHandler)],
    message_id: u32,
    handler: BinaryMessageHandler,
) -> Option<HandlerTable> {
    let position = table.binary_search_by_key(&message_id, |&(id, _)| id);
    // Functions at the same address do the same. If one function has two
    // addresses, the table is only replaced needlessly.
    if position.is_ok_and(|i| ptr::fn_addr_eq(table[i].1, handler)) {
        return None;
    }
    let mut table = table.to_vec();
    match position {
        Ok(i) => table[i].1 = handler,
        Err(i) => table.insert(i, (message_id, handler)),
    }
    Some(table)
}

/// Look up the handler for a message ID
///
/// The caller must hold a [`BinaryHandlerClaim`], as every `PluginHandle` does.
fn binary_handler(message_id: u32) -> Option<BinaryMessageHandler> {
    let table = BINARY_HANDLERS.load(Ordering::Acquire);
    if table.is_null() {
        return None;
    }
    // SAFETY: tables are freed only when no claim is held, and the caller holds one
    let table = unsafe { &*table };
    table
        .binary_search_by_key(&message_id, |&(id, _)| id)
        .ok()
        .map(|i| table[i].1)
}

/// A plugin instance's claim on the shared binary handler registry
///
/// Each `PluginHandle` holds one from before `on_start` runs until it is
/// dropped. Dropping the last claim clears the registry, so handlers don't
/// persist across plugin reload cycles.
pub(crate) struct BinaryHandlerClaim(());

impl BinaryHandlerClaim {
    pub(crate) fn new() -> Self {
        HANDLER_REGISTRY.lock().claims += 1;
        Self(())
    }
}

impl Drop for BinaryHandlerClaim {
    fn drop(&mut self) {
        // Clear under the lock: an instance starting on another thread either
        // holds its claim already or registers its handlers after the clear.
        let mut registry = HANDLER_REGISTRY.lock();
        registry.claims -= 1;
        if registry.claims == 0 {
            let current = BINARY_HANDLERS.swap(ptr::null_mut(), Ordering::AcqRel);
            if !current.is_null() {
                // SAFETY: current came from Box::into_raw, and with no claims
                // held no call can be reading it
                drop(unsafe { Box::from_raw(current) });
            }
            for RetiredTable(table) in registry.retired.drain(..) {
                // SAFETY: tables come from Box::into_raw, and with no claims
                // held no call can be reading them
                drop(unsafe { Box::from_raw(table.as_ptr()) });
            }
        }
    }
}

/// Make a synchronous binary call to the plugin
///
/// # Parameters
/// - `handle`: Plugin handle from plugin_init
/// - `message_id`: Numeric message identifier
/// - `request`: Pointer to request struct
/// - `request_size`: Size of request struct (for validation)
///
/// # Returns
/// RbResponse containing the binary response (must be freed with rb_response_free)
///
/// # Safety
/// - `handle` must be a valid handle from plugin_init
/// - `request` must be valid for `request_size` bytes
/// - The request struct must match the expected type for `message_id`
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugin_call_raw(
    handle: FfiPluginHandle,
    message_id: u32,
    request: *const c_void,
    request_size: usize,
) -> RbResponse {
    // Wrap in panic handler
    let handle_id = handle as u64;
    match catch_panic(
        handle_id,
        // SAFETY: same requirements as this function
        AssertUnwindSafe(|| unsafe {
            plugin_call_raw_impl(handle, message_id, request, request_size)
        }),
    ) {
        Ok(result) => result,
        Err(error_buffer) => {
            // Convert FfiBuffer error to RbResponse error
            let msg = if error_buffer.is_error() && !error_buffer.data.is_null() {
                // SAFETY: error buffer contains a valid string
                let slice =
                    unsafe { std::slice::from_raw_parts(error_buffer.data, error_buffer.len) };
                String::from_utf8_lossy(slice).into_owned()
            } else {
                "Internal error (panic)".to_string()
            };
            // Free the original error buffer
            let mut buf = error_buffer;
            // SAFETY: buf is a valid FfiBuffer from catch_panic
            unsafe { buf.free() };
            RbResponse::error(11, &msg)
        }
    }
}

/// Internal implementation of plugin_call_raw (wrapped by panic handler)
unsafe fn plugin_call_raw_impl(
    handle: FfiPluginHandle,
    message_id: u32,
    request: *const c_void,
    request_size: usize,
) -> RbResponse {
    // Validate handle
    let id = handle as u64;
    let plugin_handle = match PluginHandleManager::global().lookup(id) {
        Some(h) => h,
        None => return RbResponse::error(1, "Invalid handle"),
    };

    // Check plugin state
    if !plugin_handle.state().can_handle_requests() {
        return RbResponse::error(1, "Plugin not in Active state");
    }

    // Get request data
    let request_data = if request.is_null() || request_size == 0 {
        &[]
    } else {
        // SAFETY: caller guarantees request is valid for request_size bytes
        unsafe { std::slice::from_raw_parts(request as *const u8, request_size) }
    };

    // Look up handler
    let handler = binary_handler(message_id);

    let call = Call::binary(message_id, request_data);
    let response = match handler {
        Some(h) => {
            // Call the handler
            match h(&plugin_handle, request_data) {
                // The caller is responsible for interpreting the bytes as the correct struct
                Ok(response_bytes) => RbResponse::from_vec(response_bytes),
                Err(e) => RbResponse::error(e.error_code(), &e.to_string()),
            }
        }
        None => RbResponse::error(6, &format!("Unknown message ID: {}", message_id)),
    };

    let data = if response.data.is_null() {
        &[]
    } else {
        // SAFETY: the response was just created, and its data is valid for `len` bytes
        unsafe { std::slice::from_raw_parts(response.data.cast::<u8>(), response.len as usize) }
    };
    call.done(response.error_code, data);
    response
}

/// Free an RbResponse returned by plugin_call_raw
///
/// # Safety
/// - `response` must be a valid pointer to an RbResponse from plugin_call_raw
/// - Must only be called once per response
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rb_response_free(response: *mut RbResponse) {
    catch_panic_or(
        0,
        (),
        AssertUnwindSafe(|| {
            if !response.is_null() {
                // SAFETY: caller guarantees response is a valid RbResponse, freed only once
                unsafe { (*response).free() };
            }
        }),
    )
}

// ============================================================================
// Async API (future implementation)
// ============================================================================

#[cfg(test)]
#[path = "exports/exports_tests.rs"]
mod exports_tests;

#[cfg(test)]
#[path = "exports/ffi_boundary_tests.rs"]
mod ffi_boundary_tests;

#[cfg(test)]
#[path = "exports/panic_table_tests.rs"]
mod panic_table_tests;

#[cfg(test)]
#[path = "exports/handler_table_tests.rs"]
mod handler_table_tests;
