//! Instances of one loaded library share one log callback. Closing one instance
//! must not remove the callback another instance still needs, and a call made
//! from a log callback on a plugin's own thread must not stop the plugin.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{LifecycleState, Plugin, PluginContext, PluginError, PluginResult};
use rustbridge_ffi::{plugin_call, plugin_get_state, plugin_init, plugin_shutdown};
use rustbridge_logging::LogCallbackManager;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The log callback is process-wide, so these tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Succeeds,
    FailsToStart,
}

struct TestPlugin {
    behaviour: Behaviour,
}

#[async_trait]
impl Plugin for TestPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        match self.behaviour {
            Behaviour::FailsToStart => Err(PluginError::Internal("start failed".to_string())),
            Behaviour::Succeeds => Ok(()),
        }
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        if type_tag == "log_later" {
            // Logs from a worker thread, after this call has returned
            tokio::spawn(async {
                tracing::error!("logged on a worker");
            });
        }
        Ok(b"{}".to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

extern "C" fn noop_callback(_: u8, _: *const c_char, _: *const u8, _: usize) {}

/// Returns the handle, or null when init fails
fn init(behaviour: Behaviour, callback: Option<rustbridge_logging::LogCallback>) -> *mut c_void {
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin { behaviour });
    let plugin_ptr = Box::into_raw(Box::new(plugin)) as *mut c_void;
    let config = b"{}";

    unsafe { plugin_init(plugin_ptr, config.as_ptr(), config.len(), callback) }
}

fn shutdown(handle: *mut c_void) -> bool {
    unsafe { plugin_shutdown(handle) }
}

#[test]
fn plugin_shutdown___instance_without_callback___keeps_other_instances_callback() {
    let _serial = serial();
    let with_callback = init(Behaviour::Succeeds, Some(noop_callback));
    let without_callback = init(Behaviour::Succeeds, None);
    assert!(!with_callback.is_null());
    assert!(!without_callback.is_null());

    let stopped = shutdown(without_callback);

    assert!(stopped);
    assert!(LogCallbackManager::global().get_callback().is_some());
    assert!(shutdown(with_callback));
    assert!(LogCallbackManager::global().get_callback().is_none());
}

#[test]
fn plugin_shutdown___older_instance___keeps_newer_instances_callback() {
    let _serial = serial();
    let older = init(Behaviour::Succeeds, Some(noop_callback));
    let newer = init(Behaviour::Succeeds, Some(noop_callback));
    assert!(!older.is_null());
    assert!(!newer.is_null());

    let stopped = shutdown(older);

    assert!(stopped);
    assert!(LogCallbackManager::global().get_callback().is_some());
    assert_eq!(LogCallbackManager::global().plugin_count(), 1);
    assert!(shutdown(newer));
}

#[test]
fn plugin_shutdown___newer_instance___restores_older_instances_callback() {
    let _serial = serial();
    let older = init(Behaviour::Succeeds, Some(noop_callback));
    let newer = init(Behaviour::Succeeds, Some(noop_callback));
    assert!(!newer.is_null());

    let stopped = shutdown(newer);

    assert!(stopped);
    assert!(LogCallbackManager::global().get_callback().is_some());
    assert!(shutdown(older));
    assert!(LogCallbackManager::global().get_callback().is_none());
}

#[test]
fn plugin_init___fails_with_callback___other_instance_keeps_callback() {
    let _serial = serial();
    let alive = init(Behaviour::Succeeds, Some(noop_callback));
    assert!(!alive.is_null());

    let failed = init(Behaviour::FailsToStart, Some(noop_callback));

    assert!(failed.is_null());
    assert!(LogCallbackManager::global().get_callback().is_some());
    assert_eq!(LogCallbackManager::global().plugin_count(), 1);
    assert!(shutdown(alive));
}

static NESTED_RUNS: AtomicUsize = AtomicUsize::new(0);
static NESTED_RESULT: AtomicU8 = AtomicU8::new(0);
static NESTED_HANDLE: AtomicUsize = AtomicUsize::new(0);
static NESTED_DONE: AtomicBool = AtomicBool::new(false);

extern "C" fn nested_call_callback(_: u8, _: *const c_char, message: *const u8, len: usize) {
    let message = unsafe { std::slice::from_raw_parts(message, len) };
    if message != b"logged on a worker" {
        return;
    }
    if NESTED_RUNS.fetch_add(1, Ordering::SeqCst) > 0 {
        return;
    }
    let handle = NESTED_HANDLE.load(Ordering::SeqCst) as *mut c_void;
    let tag = c"echo";
    let body = b"{}";
    let mut buffer = unsafe { plugin_call(handle, tag.as_ptr(), body.as_ptr(), body.len()) };
    let succeeded = !buffer.is_error();
    unsafe { buffer.free() };
    NESTED_RESULT.store(u8::from(succeeded), Ordering::SeqCst);
    NESTED_DONE.store(true, Ordering::SeqCst);
}

#[test]
fn plugin_call___from_log_callback_on_worker_thread___succeeds_and_plugin_stays_active() {
    let _serial = serial();
    NESTED_RUNS.store(0, Ordering::SeqCst);
    NESTED_RESULT.store(0, Ordering::SeqCst);
    NESTED_DONE.store(false, Ordering::SeqCst);
    let handle = init(Behaviour::Succeeds, Some(nested_call_callback));
    assert!(!handle.is_null());
    NESTED_HANDLE.store(handle as usize, Ordering::SeqCst);

    let tag = c"log_later";
    let body = b"{}";
    let mut buffer = unsafe { plugin_call(handle, tag.as_ptr(), body.as_ptr(), body.len()) };
    assert!(!buffer.is_error());
    unsafe { buffer.free() };

    let deadline = Instant::now() + Duration::from_secs(5);
    while !NESTED_DONE.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }

    assert!(NESTED_DONE.load(Ordering::SeqCst));
    assert_eq!(NESTED_RESULT.load(Ordering::SeqCst), 1);
    assert_eq!(
        unsafe { plugin_get_state(handle) },
        LifecycleState::Active as u8
    );
    assert!(shutdown(handle));
}

#[test]
fn plugin_init_and_shutdown___instances_on_several_threads___all_stop_and_callback_is_released() {
    let _serial = serial();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..25 {
                    let handle = init(Behaviour::Succeeds, Some(noop_callback));
                    assert!(!handle.is_null());
                    assert!(shutdown(handle));
                }
            });
        }
    });

    assert_eq!(LogCallbackManager::global().plugin_count(), 0);
    assert!(LogCallbackManager::global().get_callback().is_none());
}
