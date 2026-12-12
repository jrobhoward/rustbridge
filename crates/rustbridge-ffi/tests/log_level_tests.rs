//! Every `plugin_init` must apply its own log level, not only the first one in
//! the process.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginResult};
use rustbridge_ffi::{plugin_init, plugin_shutdown};
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

struct ChattyPlugin;

#[async_trait]
impl Plugin for ChattyPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        tracing::debug!("debug message from on_start");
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

static DEBUG_MESSAGES: AtomicUsize = AtomicUsize::new(0);

extern "C" fn log_callback(_: u8, _: *const c_char, message: *const u8, len: usize) {
    let message = unsafe { std::slice::from_raw_parts(message, len) };
    if message.starts_with(b"debug message") {
        DEBUG_MESSAGES.fetch_add(1, Ordering::SeqCst);
    }
}

fn init(config: &str) -> *mut c_void {
    let plugin: Box<dyn Plugin> = Box::new(ChattyPlugin);
    let plugin = Box::into_raw(Box::new(plugin)) as *mut c_void;
    unsafe { plugin_init(plugin, config.as_ptr(), config.len(), Some(log_callback)) }
}

#[test]
fn plugin_init___later_instance_more_verbose___its_level_applies() {
    let first = init(r#"{"log_level":"info"}"#);
    let before = DEBUG_MESSAGES.load(Ordering::SeqCst);

    let second = init(r#"{"log_level":"debug"}"#);

    assert_eq!(before, 0);
    assert_eq!(DEBUG_MESSAGES.load(Ordering::SeqCst), 1);
    unsafe {
        plugin_shutdown(second);
        plugin_shutdown(first);
    }
}
