//! Plugin handle management

use crate::exports::BinaryMessageHandler;
use crate::handler_table::{BINARY_HANDLERS, BinaryHandlerClaim};
use crate::limiter::RequestLimiter;
use crate::registry::{Ref, Registry};
use parking_lot::{Mutex, RwLock};
use rustbridge_core::{
    LifecycleState, Plugin, PluginConfig, PluginContext, PluginError, PluginResult, drop_contained,
};
use rustbridge_logging::CallbackRegistration;
use rustbridge_runtime::{AsyncBridge, AsyncRuntime, RuntimeConfig};
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Global handle manager
static HANDLE_MANAGER: OnceLock<PluginHandleManager> = OnceLock::new();

/// A call's use of a handle found by [`PluginHandleManager::lookup`]
pub(crate) type HandleRef<'a> = Ref<'a, PluginHandle>;

/// Manages plugin handles
///
/// Calls find their handle without a lock and without touching its reference
/// count, so calls on many threads do not write the same cache lines (see
/// `docs/CALL_SCALING.md`).
pub struct PluginHandleManager {
    handles: Registry<PluginHandle>,
}

impl std::fmt::Debug for PluginHandleManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHandleManager")
            .finish_non_exhaustive()
    }
}

impl PluginHandleManager {
    /// Create a new handle manager
    pub fn new() -> Self {
        Self {
            handles: Registry::new(),
        }
    }

    /// Get the global handle manager
    pub fn global() -> &'static PluginHandleManager {
        HANDLE_MANAGER.get_or_init(PluginHandleManager::new)
    }

    /// Register a new handle
    pub fn register(&self, handle: PluginHandle) -> u64 {
        self.handles.insert(Arc::new(handle))
    }

    /// Get a handle by ID
    pub fn get(&self, id: u64) -> Option<Arc<PluginHandle>> {
        self.handles.lookup(id).map(|h| Arc::clone(h.arc()))
    }

    /// Find a handle for the length of a call, without cloning its `Arc`
    pub(crate) fn lookup(&self, id: u64) -> Option<HandleRef<'_>> {
        self.handles.lookup(id)
    }

    /// Remove a handle
    pub fn remove(&self, id: u64) -> Option<Arc<PluginHandle>> {
        self.handles.remove(id)
    }
}

impl Default for PluginHandleManager {
    fn default() -> Self {
        Self::new()
    }
}

/// A plugin whose `Drop` does not unwind if it panics
///
/// The last thread that uses a handle drops its plugin. That thread can be in a call to
/// another plugin, which would fail, or already be unwinding, which would abort the host.
struct ContainedPlugin(ManuallyDrop<Box<dyn Plugin>>);

impl Deref for ContainedPlugin {
    type Target = dyn Plugin;

    fn deref(&self) -> &Self::Target {
        &**self.0
    }
}

impl Drop for ContainedPlugin {
    fn drop(&mut self) {
        // SAFETY: self.0 is not used after this
        drop_contained(unsafe { ManuallyDrop::take(&mut self.0) });
    }
}

/// Handle to an initialized plugin instance
pub struct PluginHandle {
    /// The plugin implementation
    plugin: ContainedPlugin,
    /// Plugin context (state, config)
    context: PluginContext,
    /// Async runtime
    runtime: Arc<AsyncRuntime>,
    /// Async bridge for FFI calls
    bridge: AsyncBridge,
    /// Handle ID (set after registration)
    id: RwLock<Option<u64>>,
    /// Optional request limiter (None = unlimited)
    request_limiter: Option<RequestLimiter>,
    /// Counter for requests rejected due to concurrency limit
    rejected_requests: AtomicU64,
    /// Keeps the shared binary handlers registered while this instance exists
    binary_handlers: BinaryHandlerClaim<'static>,
    /// This instance's log callback registration, until shutdown takes it
    log_registration: Mutex<Option<CallbackRegistration>>,
}

impl std::fmt::Debug for PluginHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHandle")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl PluginHandle {
    /// Create a new plugin handle
    #[doc(hidden)]
    pub fn new(plugin: Box<dyn Plugin>, config: PluginConfig) -> PluginResult<Self> {
        // Create runtime configuration from plugin config
        let mut runtime_config = RuntimeConfig::default();
        runtime_config.worker_threads = config.worker_threads;

        // Create the async runtime
        let runtime = Arc::new(AsyncRuntime::new(runtime_config)?);

        // Create the async bridge
        let bridge = AsyncBridge::new(runtime.clone());

        // Create request limiter based on max_concurrent_ops
        let request_limiter = if config.max_concurrent_ops > 0 {
            Some(RequestLimiter::new(config.max_concurrent_ops))
        } else {
            None // 0 means unlimited
        };

        // Create plugin context
        let context = PluginContext::new(config);

        Ok(Self {
            plugin: ContainedPlugin(ManuallyDrop::new(plugin)),
            context,
            runtime,
            bridge,
            id: RwLock::new(None),
            request_limiter,
            rejected_requests: AtomicU64::new(0),
            binary_handlers: BINARY_HANDLERS.claim(),
            log_registration: Mutex::new(None),
        })
    }

    /// Get the handle ID
    pub fn id(&self) -> Option<u64> {
        *self.id.read()
    }

    /// Set the handle ID (called after registration)
    pub(crate) fn set_id(&self, id: u64) {
        *self.id.write() = Some(id);
    }

    /// Keep the log callback registration until shutdown
    pub(crate) fn set_log_registration(&self, registration: CallbackRegistration) {
        *self.log_registration.lock() = Some(registration);
    }

    /// Take the log callback registration back, to remove it at shutdown
    pub(crate) fn take_log_registration(&self) -> Option<CallbackRegistration> {
        self.log_registration.lock().take()
    }

    /// Look up the handler for a binary message ID
    pub(crate) fn binary_handler(&self, message_id: u32) -> Option<BinaryMessageHandler> {
        self.binary_handlers.get(message_id)
    }

    /// Get the current lifecycle state
    pub fn state(&self) -> LifecycleState {
        self.context.state()
    }

    /// Start the plugin
    #[doc(hidden)]
    pub fn start(&self) -> PluginResult<()> {
        // Transition to Starting state
        self.context.transition_to(LifecycleState::Starting)?;

        // Call plugin's on_start
        let result = self.bridge.call_sync(self.plugin.on_start(&self.context));

        match result {
            Ok(()) => {
                // Transition to Active
                self.context.transition_to(LifecycleState::Active)?;
                tracing::info!("Plugin started successfully");
                Ok(())
            }
            Err(e) => {
                // Transition to Failed
                self.context.set_state(LifecycleState::Failed);
                tracing::error!("Plugin failed to start: {}", e);
                Err(e)
            }
        }
    }

    /// Handle a request
    pub fn call(&self, type_tag: &str, request: &[u8]) -> PluginResult<Vec<u8>> {
        // Check state
        if !self.context.state().can_handle_requests() {
            return Err(PluginError::InvalidState {
                expected: "Active".to_string(),
                actual: self.context.state().to_string(),
            });
        }

        // Try to acquire permit (immediate, non-blocking)
        let _permit = if let Some(sem) = &self.request_limiter {
            match sem.try_acquire() {
                Some(permit) => Some(permit),
                None => {
                    self.rejected_requests.fetch_add(1, Ordering::Relaxed);
                    return Err(PluginError::TooManyRequests);
                }
            }
        } else {
            None
        };

        // Call the plugin handler
        // Permit is automatically released when dropped
        self.bridge
            .call_sync(self.plugin.handle_request(&self.context, type_tag, request))
    }

    /// Get the shutdown timeout from the plugin's config
    pub(crate) fn shutdown_timeout_ms(&self) -> u64 {
        self.context.config.shutdown_timeout_ms
    }

    /// Shutdown the plugin
    #[doc(hidden)]
    pub fn shutdown(&self, timeout_ms: u64) -> PluginResult<()> {
        // Can only shutdown from Active state. A request that panics can change the state to
        // Failed at any time, so this must not check the state first and change it afterwards
        if self
            .context
            .transition_to(LifecycleState::Stopping)
            .is_err()
        {
            let current_state = self.context.state();
            if current_state.is_terminal() {
                return Ok(()); // Already stopped/failed
            }
            return Err(PluginError::InvalidState {
                expected: "Active".to_string(),
                actual: current_state.to_string(),
            });
        }

        // Call plugin's on_stop with timeout
        let timeout = std::time::Duration::from_millis(timeout_ms);
        let result = self
            .bridge
            .call_sync_timeout(self.plugin.on_stop(&self.context), timeout);

        // Shutdown runtime
        let runtime_timeout = std::time::Duration::from_millis(timeout_ms / 2);
        let _ = self.runtime.shutdown(runtime_timeout);

        match result {
            Ok(()) => {
                // Also if a request that panicked meanwhile changed the state to Failed
                self.context.set_state(LifecycleState::Stopped);
                tracing::info!("Plugin shutdown complete");
                Ok(())
            }
            Err(PluginError::Timeout) => {
                self.context.set_state(LifecycleState::Stopped);
                tracing::warn!("Plugin shutdown timed out");
                Ok(()) // Consider timeout as successful shutdown
            }
            Err(e) => {
                self.context.set_state(LifecycleState::Failed);
                tracing::error!("Plugin shutdown failed: {}", e);
                Err(e)
            }
        }
    }

    /// Set the log level
    pub fn set_log_level(&self, level: rustbridge_core::LogLevel) {
        rustbridge_logging::set_log_level(level);
    }

    /// Mark the plugin as failed
    ///
    /// This is called when a panic is caught at the FFI boundary or when
    /// an unrecoverable error occurs. It immediately transitions the plugin
    /// to the Failed state.
    ///
    /// After calling this method, the plugin will reject all further requests.
    /// The host should call plugin_shutdown to clean up resources.
    #[doc(hidden)]
    pub fn mark_failed(&self) {
        // Before logging it, which calls the host
        self.context.set_state(LifecycleState::Failed);
        tracing::error!("Marking plugin as failed due to panic or unrecoverable error");
    }

    /// Get the count of requests rejected due to concurrency limits
    pub fn rejected_request_count(&self) -> u64 {
        self.rejected_requests.load(Ordering::Relaxed)
    }

    /// Permits of the request limiter that no call holds, if there is a limit
    #[cfg(test)]
    pub(crate) fn free_permits(&self) -> Option<usize> {
        self.request_limiter
            .as_ref()
            .map(RequestLimiter::free_permits)
    }
}

// Plugin handles are used from any host thread
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PluginHandle>();
};

#[cfg(test)]
#[path = "handle/handle_tests.rs"]
mod handle_tests;
