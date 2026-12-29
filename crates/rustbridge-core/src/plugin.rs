//! Plugin trait and context types

use crate::{LifecycleState, PluginConfig, PluginError, PluginResult};
use async_trait::async_trait;

/// Context provided to plugin operations
#[derive(Debug)]
pub struct PluginContext {
    /// Plugin configuration
    pub config: PluginConfig,
    /// Current lifecycle state
    state: std::sync::atomic::AtomicU8,
}

impl PluginContext {
    /// Create a new plugin context
    pub fn new(config: PluginConfig) -> Self {
        Self {
            config,
            state: std::sync::atomic::AtomicU8::new(LifecycleState::Installed as u8),
        }
    }

    /// Get current lifecycle state
    pub fn state(&self) -> LifecycleState {
        Self::state_from(self.state.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn state_from(value: u8) -> LifecycleState {
        match value {
            0 => LifecycleState::Installed,
            1 => LifecycleState::Starting,
            2 => LifecycleState::Active,
            3 => LifecycleState::Stopping,
            4 => LifecycleState::Stopped,
            _ => LifecycleState::Failed,
        }
    }

    /// Set lifecycle state directly (bypassing transition validation)
    ///
    /// Use this for error recovery scenarios where normal transitions don't apply.
    pub fn set_state(&self, state: LifecycleState) {
        self.state.store(
            Self::state_value(state),
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    fn state_value(state: LifecycleState) -> u8 {
        match state {
            LifecycleState::Installed => 0,
            LifecycleState::Starting => 1,
            LifecycleState::Active => 2,
            LifecycleState::Stopping => 3,
            LifecycleState::Stopped => 4,
            LifecycleState::Failed => 5,
        }
    }

    /// Attempt to transition to a new state
    pub fn transition_to(&self, target: LifecycleState) -> PluginResult<()> {
        use std::sync::atomic::Ordering::SeqCst;

        // Another thread can change the state at the same time, so check it again then
        let mut value = self.state.load(SeqCst);
        loop {
            let current = Self::state_from(value);
            if !current.can_transition_to(target) {
                return Err(PluginError::InvalidState {
                    expected: format!("state that can transition to {}", target),
                    actual: current.to_string(),
                });
            }
            let new_value = Self::state_value(target);
            match self
                .state
                .compare_exchange(value, new_value, SeqCst, SeqCst)
            {
                Ok(_) => return Ok(()),
                Err(changed) => value = changed,
            }
        }
    }
}

/// Main trait for implementing rustbridge plugins
///
/// Plugins must implement this trait to define their behavior.
/// The async methods are executed on the Tokio runtime.
///
/// # Example
///
/// ```ignore
/// use rustbridge_core::prelude::*;
///
/// struct MyPlugin;
///
/// #[async_trait::async_trait]
/// impl Plugin for MyPlugin {
///     async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
///         // Initialize resources
///         Ok(())
///     }
///
///     async fn handle_request(
///         &self,
///         ctx: &PluginContext,
///         type_tag: &str,
///         payload: &[u8],
///     ) -> PluginResult<Vec<u8>> {
///         match type_tag {
///             "echo" => Ok(payload.to_vec()),
///             _ => Err(PluginError::UnknownMessageType(type_tag.to_string())),
///         }
///     }
///
///     async fn on_stop(&self, ctx: &PluginContext) -> PluginResult<()> {
///         // Cleanup resources
///         Ok(())
///     }
/// }
/// ```
#[async_trait]
pub trait Plugin: Send + Sync + 'static {
    /// Called when the plugin is starting up
    ///
    /// Use this to initialize resources, connections, etc.
    /// The plugin transitions to Active state after this returns successfully.
    async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()>;

    /// Handle an incoming request
    ///
    /// - `type_tag`: Message type identifier (e.g., "user.create")
    /// - `payload`: JSON-encoded request payload
    ///
    /// Returns JSON-encoded response payload
    async fn handle_request(
        &self,
        ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>>;

    /// Called when the plugin is shutting down
    ///
    /// Use this to cleanup resources, close connections, etc.
    /// The plugin transitions to Stopped state after this returns.
    ///
    /// This is not called after a request panicked, or if [`on_start`](Plugin::on_start)
    /// failed. The plugin is always dropped, so release what must not be left behind in
    /// those cases, such as threads, in its [`Drop`].
    async fn on_stop(&self, ctx: &PluginContext) -> PluginResult<()>;

    /// Get plugin metadata
    ///
    /// Override this to provide plugin information
    fn metadata(&self) -> Option<crate::PluginMetadata> {
        None
    }

    /// List supported message types
    ///
    /// Override this to provide a list of supported type tags
    fn supported_types(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// Build the real plugin if this is only a placeholder for it
    ///
    /// Called by the framework when the host's config is known, before
    /// `on_start`. Not meant to be implemented by plugin authors.
    #[doc(hidden)]
    fn __build(&self, _config: &PluginConfig) -> PluginResult<Option<Box<dyn Plugin>>> {
        Ok(None)
    }
}

/// Factory trait for creating plugins with optional configuration.
///
/// The framework calls `create()` with the config the host passes when loading
/// the plugin. If the host set no configuration data, it falls back to
/// `Default::default()`.
///
/// Plugin authors only need to override `create_configured()` if they
/// want to use config.data for initialization.
///
/// # Example
///
/// ```ignore
/// use rustbridge_core::prelude::*;
///
/// struct MyPlugin {
///     cache_size: usize,
/// }
///
/// impl Default for MyPlugin {
///     fn default() -> Self {
///         Self { cache_size: 100 }
///     }
/// }
///
/// impl PluginFactory for MyPlugin {
///     fn create_configured(config: &PluginConfig) -> PluginResult<Self> {
///         let size = config.get::<usize>("cache_size").unwrap_or(100);
///         Ok(Self { cache_size: size })
///     }
/// }
/// ```
pub trait PluginFactory: Default + Plugin + Sized {
    /// Create a plugin instance. Called by the framework.
    ///
    /// Default implementation: uses `Default` when config.data is null or an
    /// empty object (which hosts send when no data is set), otherwise calls
    /// `create_configured()`.
    fn create(config: &PluginConfig) -> PluginResult<Self> {
        let data = &config.data;
        if data.is_null() || data.as_object().is_some_and(|data| data.is_empty()) {
            Ok(Self::default())
        } else {
            Self::create_configured(config)
        }
    }

    /// Create a plugin with non-empty config.data.
    ///
    /// Override this to parse and use configuration data.
    /// Default implementation ignores config and uses `Default`.
    fn create_configured(_config: &PluginConfig) -> PluginResult<Self> {
        Ok(Self::default())
    }
}

/// Placeholder for a plugin that needs the host's config to be constructed
///
/// `plugin_create` has no config, so `rustbridge_entry!(MyPlugin::create)` makes
/// it return this, and `plugin_init` replaces it with the real plugin.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct DeferredPlugin<P>(std::marker::PhantomData<fn() -> P>);

impl<P> DeferredPlugin<P> {
    fn not_built<T>() -> PluginResult<T> {
        Err(PluginError::InvalidState {
            expected: "plugin built from its config".to_string(),
            actual: "placeholder".to_string(),
        })
    }
}

#[async_trait]
impl<P: PluginFactory> Plugin for DeferredPlugin<P> {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Self::not_built()
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        Self::not_built()
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Self::not_built()
    }

    fn __build(&self, config: &PluginConfig) -> PluginResult<Option<Box<dyn Plugin>>> {
        Ok(Some(Box::new(P::create(config)?)))
    }
}

#[cfg(test)]
#[path = "plugin/plugin_tests.rs"]
mod plugin_tests;
