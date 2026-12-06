//! When and where `plugin_shutdown` drops the instance, while calls on other
//! instances are in progress, and where it refuses to run
//!
//! The tests share the process's handle registry, where a call on any
//! instance delays freeing a removed one, so they run one at a time.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginResult};
use rustbridge_ffi::{plugin_call, plugin_get_state, plugin_init, plugin_shutdown};
use std::ffi::{CString, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Records when it is dropped, and on which thread
#[derive(Default)]
struct Dropped {
    done: AtomicBool,
    thread: Mutex<Option<String>>,
}

struct TestPlugin {
    dropped: Arc<Dropped>,
    /// Handle that a "shutdown" request shuts down
    target: Arc<AtomicUsize>,
}

impl Drop for TestPlugin {
    fn drop(&mut self) {
        *self.dropped.thread.lock().unwrap() = std::thread::current().name().map(String::from);
        self.dropped.done.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Plugin for TestPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        match type_tag {
            "shutdown" => {
                let target = self.target.load(Ordering::SeqCst);
                assert!(unsafe { plugin_shutdown(target as *mut c_void) });
            }
            "shutdown_on_worker" => {
                let target = self.target.load(Ordering::SeqCst);
                let stopped =
                    tokio::spawn(async move { unsafe { plugin_shutdown(target as *mut c_void) } })
                        .await
                        .unwrap();
                return Ok(stopped.to_string().into_bytes());
            }
            _ => tokio::time::sleep(Duration::from_millis(300)).await,
        }
        Ok(payload.to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

struct Instance {
    handle: usize,
    dropped: Arc<Dropped>,
    target: Arc<AtomicUsize>,
}

fn init() -> Instance {
    let dropped = Arc::new(Dropped::default());
    let target = Arc::new(AtomicUsize::new(0));
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin {
        dropped: dropped.clone(),
        target: target.clone(),
    });
    let raw = Box::into_raw(Box::new(plugin)) as *mut c_void;
    let config = r#"{"worker_threads": 1}"#;
    let handle = unsafe { plugin_init(raw, config.as_ptr(), config.len(), None) };
    assert!(!handle.is_null(), "plugin_init failed");
    Instance {
        handle: handle as usize,
        dropped,
        target,
    }
}

fn call(handle: usize, type_tag: &str) -> serde_json::Value {
    let tag = CString::new(type_tag).unwrap();
    let body = b"{}";
    let mut buffer = unsafe {
        plugin_call(
            handle as *mut c_void,
            tag.as_ptr(),
            body.as_ptr(),
            body.len(),
        )
    };
    assert!(!buffer.is_error(), "call failed");
    let envelope: serde_json::Value = serde_json::from_slice(unsafe { buffer.as_slice() }).unwrap();
    unsafe { buffer.free() };
    envelope["payload"].clone()
}

#[test]
fn plugin_shutdown___call_on_another_instance_in_progress___drops_instance_before_returning() {
    let _serial = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let busy = init();
    let stopping = init();
    let busy_handle = busy.handle;
    let caller = std::thread::Builder::new()
        .name("caller".into())
        .spawn(move || call(busy_handle, "sleep"))
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));

    assert!(unsafe { plugin_shutdown(stopping.handle as *mut c_void) });
    let dropped_on_return = stopping.dropped.done.load(Ordering::SeqCst);
    caller.join().unwrap();

    assert!(
        dropped_on_return,
        "instance not dropped when plugin_shutdown returned"
    );
    assert_eq!(
        stopping.dropped.thread.lock().unwrap().as_deref(),
        std::thread::current().name()
    );
    assert!(unsafe { plugin_shutdown(busy.handle as *mut c_void) });
}

#[test]
fn plugin_shutdown___from_inside_a_call___returns_without_waiting_for_that_call() {
    let _serial = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let outer = init();
    let stopping = init();
    outer.target.store(stopping.handle, Ordering::SeqCst);
    let start = Instant::now();

    call(outer.handle, "shutdown");
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "waited {elapsed:?}, as long as the shutdown timeout"
    );
    assert!(stopping.dropped.done.load(Ordering::SeqCst));
    assert!(unsafe { plugin_shutdown(outer.handle as *mut c_void) });
}

#[test]
fn plugin_shutdown___on_a_plugin_runtime_thread___refuses_and_leaves_plugin_running() {
    let _serial = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let outer = init();
    let target = init();
    outer.target.store(target.handle, Ordering::SeqCst);

    let stopped = call(outer.handle, "shutdown_on_worker");

    assert_eq!(stopped, serde_json::Value::Bool(false));
    assert_eq!(
        unsafe { plugin_get_state(target.handle as *mut c_void) },
        2,
        "not Active"
    );
    assert!(!target.dropped.done.load(Ordering::SeqCst));
    assert!(unsafe { plugin_shutdown(target.handle as *mut c_void) });
    assert!(unsafe { plugin_shutdown(outer.handle as *mut c_void) });
}
