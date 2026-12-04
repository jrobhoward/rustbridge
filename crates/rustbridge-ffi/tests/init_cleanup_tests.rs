//! A failed `plugin_init` or a panicking `plugin_shutdown` must release
//! everything it was given: the plugin, and the host's log callback, which the
//! host may free as soon as the call returns.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginError, PluginResult};
use rustbridge_ffi::{plugin_init, plugin_shutdown};
use rustbridge_logging::LogCallbackManager;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The log callback is process-wide, so these tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Succeeds,
    FailsToStart,
    PanicsOnStart,
    PanicsOnStop,
}

struct TestPlugin {
    behaviour: Behaviour,
    dropped: Arc<AtomicBool>,
}

impl Drop for TestPlugin {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Plugin for TestPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        match self.behaviour {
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
        if self.behaviour == Behaviour::PanicsOnStop {
            panic!("stop panic");
        }
        Ok(())
    }
}

extern "C" fn log_callback(_: u8, _: *const c_char, _: *const u8, _: usize) {}

/// Returns the handle, and a flag that is set once the plugin is dropped.
fn init(behaviour: Behaviour, config: &str) -> (*mut c_void, Arc<AtomicBool>) {
    let dropped = Arc::new(AtomicBool::new(false));
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin {
        behaviour,
        dropped: dropped.clone(),
    });
    let plugin_ptr = Box::into_raw(Box::new(plugin)) as *mut c_void;

    let handle = unsafe {
        plugin_init(
            plugin_ptr,
            config.as_ptr(),
            config.len(),
            Some(log_callback),
        )
    };
    (handle, dropped)
}

fn assert_log_callback_released() {
    let manager = LogCallbackManager::global();
    assert_eq!(manager.plugin_count(), 0);
    assert!(manager.get_callback().is_none());
}

#[test]
fn plugin_init___invalid_config___drops_plugin() {
    let _serial = serial();

    let (handle, dropped) = init(Behaviour::Succeeds, "not json");

    assert!(handle.is_null());
    assert!(dropped.load(Ordering::SeqCst));
    assert_log_callback_released();
}

#[test]
fn plugin_init___start_fails___releases_plugin_and_log_callback() {
    let _serial = serial();

    let (handle, dropped) = init(Behaviour::FailsToStart, "{}");

    assert!(handle.is_null());
    assert!(dropped.load(Ordering::SeqCst));
    assert_log_callback_released();
}

#[test]
fn plugin_init___start_panics___releases_plugin_and_log_callback() {
    let _serial = serial();

    let (handle, dropped) = init(Behaviour::PanicsOnStart, "{}");

    assert!(handle.is_null());
    assert!(dropped.load(Ordering::SeqCst));
    assert_log_callback_released();
}

#[test]
fn plugin_shutdown___stop_panics___releases_plugin_and_log_callback() {
    let _serial = serial();
    let (handle, dropped) = init(Behaviour::PanicsOnStop, "{}");
    assert!(!handle.is_null());

    let stopped = unsafe { plugin_shutdown(handle) };

    assert!(!stopped);
    assert!(dropped.load(Ordering::SeqCst));
    assert_log_callback_released();
}

#[test]
fn plugin_shutdown___active_plugin___releases_plugin_and_log_callback() {
    let _serial = serial();
    let (handle, dropped) = init(Behaviour::Succeeds, "{}");
    assert!(!handle.is_null());
    assert_eq!(LogCallbackManager::global().plugin_count(), 1);

    let stopped = unsafe { plugin_shutdown(handle) };

    assert!(stopped);
    assert!(dropped.load(Ordering::SeqCst));
    assert_log_callback_released();
}
