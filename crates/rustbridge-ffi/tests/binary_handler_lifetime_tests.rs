//! Binary handlers are shared by every plugin instance in the process, so they
//! must outlive any single instance and go away with the last one.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginError, PluginResult};
use rustbridge_ffi::{
    plugin_call_raw, plugin_init, plugin_shutdown, rb_response_free, register_binary_handler,
};
use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, PoisonError};

const MSG_PING: u32 = 1;
const UNKNOWN_MESSAGE_ID: u32 = 6;

/// The handler registry is process-wide, so these tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    RegistersHandler,
    NoHandler,
    FailsToStart,
    PanicsOnStart,
    PanicsOnStop,
}

struct TestPlugin(Behaviour);

#[async_trait]
impl Plugin for TestPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        if self.0 != Behaviour::NoHandler {
            register_binary_handler(MSG_PING, |_, _| Ok(vec![1]));
        }
        match self.0 {
            Behaviour::FailsToStart => Err(PluginError::Internal("start failed".to_string())),
            Behaviour::PanicsOnStart => panic!("start panic"),
            _ => Ok(()),
        }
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
        if self.0 == Behaviour::PanicsOnStop {
            panic!("stop panic");
        }
        Ok(())
    }
}

fn init(behaviour: Behaviour) -> *mut c_void {
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin(behaviour));
    let plugin_ptr = Box::into_raw(Box::new(plugin)) as *mut c_void;

    unsafe { plugin_init(plugin_ptr, std::ptr::null(), 0, None) }
}

fn ping(handle: *mut c_void) -> u32 {
    unsafe {
        let mut response = plugin_call_raw(handle, MSG_PING, std::ptr::null(), 0);
        let error_code = response.error_code;
        rb_response_free(&mut response);
        error_code
    }
}

/// Whether a handler registered by an earlier instance is still there.
fn handler_is_left_over() -> bool {
    let handle = init(Behaviour::NoHandler);
    let error_code = ping(handle);
    unsafe { plugin_shutdown(handle) };
    error_code != UNKNOWN_MESSAGE_ID
}

#[test]
fn plugin_shutdown___other_instance_alive___keeps_binary_handlers() {
    let _serial = serial();
    let first = init(Behaviour::RegistersHandler);
    let second = init(Behaviour::RegistersHandler);

    unsafe { plugin_shutdown(first) };

    assert_eq!(ping(second), 0);
    unsafe { plugin_shutdown(second) };
}

#[test]
fn plugin_shutdown___last_instance___clears_binary_handlers() {
    let _serial = serial();
    let first = init(Behaviour::RegistersHandler);
    let second = init(Behaviour::RegistersHandler);

    unsafe { plugin_shutdown(first) };
    unsafe { plugin_shutdown(second) };

    assert!(!handler_is_left_over());
}

#[test]
fn plugin_shutdown___on_stop_panics___clears_binary_handlers() {
    let _serial = serial();
    let handle = init(Behaviour::PanicsOnStop);

    unsafe { plugin_shutdown(handle) };

    assert!(!handler_is_left_over());
}

#[test]
fn plugin_init___start_fails___clears_binary_handlers() {
    let _serial = serial();

    let failed = init(Behaviour::FailsToStart);
    let panicked = init(Behaviour::PanicsOnStart);

    assert!(failed.is_null());
    assert!(panicked.is_null());
    assert!(!handler_is_left_over());
}

#[test]
fn plugin_init___start_fails_with_other_instance_alive___keeps_binary_handlers() {
    let _serial = serial();
    let alive = init(Behaviour::RegistersHandler);

    let failed = init(Behaviour::FailsToStart);

    assert!(failed.is_null());
    assert_eq!(ping(alive), 0);
    unsafe { plugin_shutdown(alive) };
}
