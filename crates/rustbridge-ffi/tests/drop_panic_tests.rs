//! A panic while a plugin or a panic's payload is dropped must not unwind out of the exports,
//! which would abort the host process, or affect calls to other plugins.

#![allow(non_snake_case, clippy::unwrap_used)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginConfig, PluginContext, PluginResult};
use rustbridge_ffi::{
    PluginHandle, PluginHandleManager, plugin_call, plugin_free_buffer, plugin_get_state,
    plugin_shutdown,
};
use std::ffi::c_void;
use std::panic::panic_any;

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("drop panic");
    }
}

/// Runs a function in every request, and is dropped with a value
struct TestPlugin<F, T> {
    on_request: F,
    _value: T,
}

#[async_trait]
impl<F: Fn() + Send + Sync + 'static, T: Send + Sync + 'static> Plugin for TestPlugin<F, T> {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        (self.on_request)();
        Ok(b"{}".to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

/// Start a plugin and return its handle.
fn start<T: Send + Sync + 'static>(
    on_request: impl Fn() + Send + Sync + 'static,
    _value: T,
) -> u64 {
    let plugin = TestPlugin { on_request, _value };
    let handle = PluginHandle::new(Box::new(plugin), PluginConfig::default()).unwrap();
    handle.start().unwrap();
    PluginHandleManager::global().register(handle)
}

/// Call a plugin, and return the error code, the response or error, and the plugin's state.
fn call(id: u64) -> (u32, String, u8) {
    let handle = id as *mut c_void;
    let mut buffer = unsafe { plugin_call(handle, c"echo".as_ptr(), b"{}".as_ptr(), 2) };
    let response = String::from_utf8(unsafe { buffer.as_slice() }.to_vec()).unwrap();
    let code = buffer.error_code;
    unsafe { plugin_free_buffer(&mut buffer) };
    (code, response, unsafe { plugin_get_state(handle) })
}

#[test]
fn plugin_call___panic_payload_panics_on_drop___returns_error() {
    let id = start(|| panic_any(PanicsOnDrop), ());

    let result = call(id);

    let message = "Plugin panicked with unknown payload".to_string();
    assert_eq!(result, (11, message, 5));
}

#[test]
fn plugin_shutdown___plugin_panics_on_drop___returns_true() {
    let id = start(|| (), PanicsOnDrop);

    let stopped = unsafe { plugin_shutdown(id as *mut c_void) };

    assert!(stopped);
}

// The other plugin is dropped when this call ends, because the call keeps the table of
// handles that contains it: a shutdown on another thread has the same effect.
#[test]
fn plugin_call___other_plugin_removed_and_panics_on_drop___succeeds() {
    let other = start(|| (), PanicsOnDrop);
    let id = start(
        move || drop(PluginHandleManager::global().remove(other)),
        (),
    );

    let result = call(id);

    let response = r#"{"status":"success","payload":{}}"#.to_string();
    assert_eq!(result, (0, response, 2));
}

#[test]
fn plugin_call___other_plugin_panics_on_drop_during_panic___returns_error() {
    let other = start(|| (), PanicsOnDrop);
    let on_request = move || {
        PluginHandleManager::global().remove(other);
        panic!("request panic");
    };
    let id = start(on_request, ());

    let result = call(id);

    let message = "Plugin panicked: request panic".to_string();
    assert_eq!(result, (11, message, 5));
}
