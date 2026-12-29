//! Calls that panic or outlive `plugin_shutdown`'s wait for them, and shutting
//! an instance down from another one's `on_stop`
//!
//! The tests share the process's handle registry, where a call on any
//! instance delays freeing a removed one, so they run one at a time.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginResult};
use rustbridge_ffi::{plugin_call, plugin_get_state, plugin_init, plugin_shutdown};
use rustbridge_logging::LogCallback;
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

fn serial() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a test and its plugin tell each other
#[derive(Default)]
struct Shared {
    /// Handle that a "call_target" request calls and `on_stop` shuts down, or 0
    target: AtomicUsize,
    /// A "wait" request has started
    waiting: AtomicBool,
    /// Lets "wait" requests return
    release: AtomicBool,
    stopped: AtomicBool,
    dropped: AtomicBool,
}

fn wait_for(flag: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !flag.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct TestPlugin {
    shared: Arc<Shared>,
    /// Receives the error code of the call that a "call_target" request makes
    nested_code: mpsc::Sender<u32>,
}

impl Drop for TestPlugin {
    fn drop(&mut self) {
        self.shared.dropped.store(true, Ordering::SeqCst);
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
            "wait" => {
                self.shared.waiting.store(true, Ordering::SeqCst);
                while !self.shared.release.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
            // The call is made on this plugin's own thread, and outlives this request
            "call_target" => {
                let target = self.shared.target.swap(0, Ordering::SeqCst);
                let nested_code = self.nested_code.clone();
                tokio::spawn(async move { nested_code.send(call(target, c"wait")) });
            }
            _ => panic!("intentional panic"),
        }
        Ok(payload.to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        let target = self.shared.target.load(Ordering::SeqCst);
        if target != 0 {
            assert!(shutdown(target), "the other instance did not stop");
        }
        self.shared.stopped.store(true, Ordering::SeqCst);
        Ok(())
    }
}

struct Instance {
    handle: usize,
    shared: Arc<Shared>,
    nested_code: mpsc::Receiver<u32>,
}

fn init(callback: Option<LogCallback>) -> Instance {
    let shared = Arc::new(Shared::default());
    let (sender, nested_code) = mpsc::channel();
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin {
        shared: shared.clone(),
        nested_code: sender,
    });
    let raw = Box::into_raw(Box::new(plugin)) as *mut c_void;
    let config = r#"{"worker_threads": 1, "shutdown_timeout_ms": 100}"#;
    let handle = unsafe { plugin_init(raw, config.as_ptr(), config.len(), callback) };
    assert!(!handle.is_null(), "plugin_init failed");
    Instance {
        handle: handle as usize,
        shared,
        nested_code,
    }
}

fn shutdown(handle: usize) -> bool {
    unsafe { plugin_shutdown(handle as *mut c_void) }
}

fn call(handle: usize, type_tag: &CStr) -> u32 {
    let handle = handle as *mut c_void;
    let mut buffer = unsafe { plugin_call(handle, type_tag.as_ptr(), b"{}".as_ptr(), 2) };
    let code = buffer.error_code;
    unsafe { buffer.free() };
    code
}

static HANDLE: AtomicUsize = AtomicUsize::new(0);
static STATE_WHEN_LOGGED: AtomicU8 = AtomicU8::new(u8::MAX);

extern "C" fn record_state(_: u8, _: *const c_char, message: *const u8, len: usize) {
    let message = unsafe { std::slice::from_raw_parts(message, len) };
    if message.starts_with(b"Marking plugin as failed") {
        let handle = HANDLE.load(Ordering::SeqCst) as *mut c_void;
        STATE_WHEN_LOGGED.store(unsafe { plugin_get_state(handle) }, Ordering::SeqCst);
    }
}

#[test]
fn plugin_call___handler_panics___is_failed_before_host_is_told() {
    let _serial = serial();
    let plugin = init(Some(record_state));
    HANDLE.store(plugin.handle, Ordering::SeqCst);

    let code = call(plugin.handle, c"panic");

    assert_eq!(code, 11);
    assert_eq!(STATE_WHEN_LOGGED.load(Ordering::SeqCst), 5, "not Failed");
    assert!(shutdown(plugin.handle));
    assert!(!plugin.shared.stopped.load(Ordering::SeqCst));
}

#[test]
fn plugin_call___last_use_of_closed_instance_on_another_ones_thread___succeeds() {
    let _serial = serial();
    let outer = init(None);
    let closed = init(None);
    outer.shared.target.store(closed.handle, Ordering::SeqCst);
    assert_eq!(call(outer.handle, c"call_target"), 0);
    wait_for(&closed.shared.waiting);

    assert!(shutdown(closed.handle));
    let dropped_on_return = closed.shared.dropped.load(Ordering::SeqCst);
    closed.shared.release.store(true, Ordering::SeqCst);
    let code = outer.nested_code.recv().unwrap();

    assert!(!dropped_on_return, "the call did not outlive the shutdown");
    assert_eq!(code, 0);
    assert!(closed.shared.dropped.load(Ordering::SeqCst));
    assert!(shutdown(outer.handle));
}

#[test]
fn plugin_call___last_use_of_closed_instance_on_its_own_thread___succeeds() {
    let _serial = serial();
    let closed = init(None);
    closed.shared.target.store(closed.handle, Ordering::SeqCst);
    assert_eq!(call(closed.handle, c"call_target"), 0);
    wait_for(&closed.shared.waiting);

    assert!(shutdown(closed.handle));
    let dropped_on_return = closed.shared.dropped.load(Ordering::SeqCst);
    closed.shared.release.store(true, Ordering::SeqCst);
    let code = closed.nested_code.recv_timeout(Duration::from_secs(10));

    assert!(!dropped_on_return, "the call did not outlive the shutdown");
    assert_eq!(code, Ok(0));
    assert!(closed.shared.dropped.load(Ordering::SeqCst));
}

#[test]
fn plugin_shutdown___from_on_stop_of_another_instance___stops_both() {
    let _serial = serial();
    let outer = init(None);
    let inner = init(None);
    outer.shared.target.store(inner.handle, Ordering::SeqCst);

    let stopped = shutdown(outer.handle);

    assert!(stopped);
    for plugin in [outer, inner] {
        assert!(plugin.shared.stopped.load(Ordering::SeqCst));
        assert!(plugin.shared.dropped.load(Ordering::SeqCst));
    }
}
