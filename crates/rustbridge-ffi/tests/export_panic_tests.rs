//! A panic must not unwind out of the exports that have no error value to
//! return, which would abort the host process.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginConfig, PluginContext, PluginResult};
use rustbridge_ffi::{PluginHandle, PluginHandleManager, plugin_get_state, plugin_set_log_level};
use std::ffi::c_void;
use tracing::span;

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("drop panic");
    }
}

#[async_trait]
impl Plugin for PanicsOnDrop {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        Ok(Vec::new())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

/// Removes a handle from the manager on the first log event, standing in for a
/// shutdown on another thread while an export is still using the handle.
struct RemoveHandleOnEvent(u64);

impl tracing::Subscriber for RemoveHandleOnEvent {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, _event: &tracing::Event<'_>) {
        PluginHandleManager::global().remove(self.0);
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

// The process already has a subscriber when init_logging runs, so the log filter
// is not in use and plugin_set_log_level logs a warning: that is the event above.
#[test]
fn plugin_set_log_level___plugin_drop_panics_after_concurrent_shutdown___does_not_abort() {
    let handle = PluginHandle::new(Box::new(PanicsOnDrop), PluginConfig::default()).unwrap();
    let id = PluginHandleManager::global().register(handle);
    tracing::subscriber::set_global_default(RemoveHandleOnEvent(id)).unwrap();
    rustbridge_logging::init_logging();

    unsafe { plugin_set_log_level(id as *mut c_void, 2) };

    let state = unsafe { plugin_get_state(id as *mut c_void) };
    assert_eq!(state, 255);
}
