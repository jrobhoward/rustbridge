//! What a panic during a call leaves behind, wherever in the call it happens
//!
//! Panics in the constructor, `on_start`, `on_stop` and the plugin's `Drop`
//! are covered by their own tests (`init_cleanup_tests`, `shutdown_drop_tests`
//! and `export_panic_tests`).

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use super::*;
use async_trait::async_trait;
use rustbridge_core::{LifecycleState, Plugin, PluginContext, PluginResult};
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use test_case::test_case;

/// Binary message whose handler panics; registered by every instance
const MSG_PANIC: u32 = 0x5041_4e43;

const MAX_CONCURRENT_OPS: usize = 4;

/// Where the call panics
#[derive(Clone, Copy, Debug)]
enum Where {
    /// In `handle_request`, before it first awaits
    HandlerBeforeAwait,
    /// In `handle_request`, after an await that a worker wakes
    HandlerAfterAwait,
    /// In a task on a worker that `handle_request` awaits
    AwaitedTask,
    /// In a binary handler
    BinaryHandler,
}

struct PanicPlugin {
    panic_at: Where,
    stopped: Arc<AtomicBool>,
    dropped: Arc<AtomicBool>,
}

impl Drop for PanicPlugin {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Plugin for PanicPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        register_binary_handler(MSG_PANIC, |_, _| panic!("binary handler panicked"));
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        match type_tag {
            "panic" => match self.panic_at {
                Where::HandlerBeforeAwait => panic!("handler panicked before awaiting"),
                Where::HandlerAfterAwait => {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    panic!("handler panicked after awaiting")
                }
                Where::AwaitedTask => {
                    tokio::spawn(async { panic!("awaited task panicked") })
                        .await
                        .unwrap();
                    Ok(Vec::new())
                }
                Where::BinaryHandler => Ok(Vec::new()),
            },
            // Waits on a timer, so the calling thread parks until a worker wakes it
            "sleep" => {
                tokio::time::sleep(Duration::from_millis(1)).await;
                Ok(payload.to_vec())
            }
            _ => Ok(payload.to_vec()),
        }
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        self.stopped.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// Returns the handle and the flag the instance sets when it is dropped
fn init(panic_at: Where) -> (FfiPluginHandle, Arc<AtomicBool>) {
    let (handle, _, dropped) = init_with_stopped_flag(panic_at);
    (handle, dropped)
}

/// Returns the handle and the flags the instance sets in `on_stop` and when it is dropped
fn init_with_stopped_flag(panic_at: Where) -> (FfiPluginHandle, Arc<AtomicBool>, Arc<AtomicBool>) {
    let stopped = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let plugin: Box<dyn Plugin> = Box::new(PanicPlugin {
        panic_at,
        stopped: stopped.clone(),
        dropped: dropped.clone(),
    });
    let plugin_ptr = Box::into_raw(Box::new(plugin)) as *mut c_void;
    let config = format!(r#"{{"max_concurrent_ops": {MAX_CONCURRENT_OPS}, "worker_threads": 2}}"#);

    let handle = unsafe { plugin_init(plugin_ptr, config.as_ptr(), config.len(), None) };

    assert!(!handle.is_null(), "plugin_init failed");
    (handle, stopped, dropped)
}

/// The error code of a JSON call, 0 on success
fn call_json(handle: FfiPluginHandle, type_tag: &CStr) -> u32 {
    let body = b"{}";
    let mut buffer = unsafe { plugin_call(handle, type_tag.as_ptr(), body.as_ptr(), body.len()) };
    let code = buffer.error_code;
    unsafe { buffer.free() };
    code
}

/// The error code of a binary call, 0 on success
fn call_binary(handle: FfiPluginHandle, message_id: u32) -> u32 {
    let request = [0u8; 8];
    let mut response =
        unsafe { plugin_call_raw(handle, message_id, request.as_ptr().cast(), request.len()) };
    let code = response.error_code;
    unsafe { rb_response_free(&mut response) };
    code
}

fn free_permits(handle: FfiPluginHandle) -> Option<usize> {
    PluginHandleManager::global()
        .get(handle as u64)
        .and_then(|h| h.free_permits())
}

fn wait_until_dropped(dropped: &AtomicBool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dropped.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    dropped.load(Ordering::SeqCst)
}

#[test_case(Where::HandlerBeforeAwait ; "handler before await")]
#[test_case(Where::HandlerAfterAwait ; "handler after await")]
#[test_case(Where::AwaitedTask ; "awaited task")]
#[test_case(Where::BinaryHandler ; "binary handler")]
fn plugin_call___panics___fails_call_and_plugin_and_leaves_rest_usable(panic_at: Where) {
    let (failing, failing_dropped) = init(panic_at);
    let (other, other_dropped) = init(panic_at);

    let code = match panic_at {
        Where::BinaryHandler => call_binary(failing, MSG_PANIC),
        _ => call_json(failing, c"panic"),
    };

    assert_eq!(code, 11, "error code of the call that panicked");
    assert_eq!(
        unsafe { plugin_get_state(failing) },
        LifecycleState::Failed as u8
    );
    assert_ne!(
        call_json(failing, c"echo"),
        0,
        "a Failed plugin took a call"
    );
    assert_eq!(free_permits(failing), Some(MAX_CONCURRENT_OPS));
    // The same thread can call another instance, including a call that waits
    assert_eq!(call_json(other, c"sleep"), 0);
    assert_eq!(call_json(other, c"echo"), 0);
    assert_eq!(free_permits(other), Some(MAX_CONCURRENT_OPS));
    assert!(unsafe { plugin_shutdown(failing) });
    assert!(
        wait_until_dropped(&failing_dropped),
        "the instance was not dropped"
    );
    let (fresh, fresh_dropped) = init(panic_at);
    assert_eq!(call_json(fresh, c"sleep"), 0);
    assert!(unsafe { plugin_shutdown(fresh) });
    assert!(unsafe { plugin_shutdown(other) });
    assert!(wait_until_dropped(&fresh_dropped));
    assert!(wait_until_dropped(&other_dropped));
}

/// See "When on_stop() Is Not Called" in docs/PLUGIN_LIFECYCLE.md
#[test]
fn plugin_shutdown___after_a_call_panicked___drops_plugin_without_calling_on_stop() {
    let (panicked, panicked_stopped, panicked_dropped) =
        init_with_stopped_flag(Where::HandlerBeforeAwait);
    let (healthy, healthy_stopped, healthy_dropped) =
        init_with_stopped_flag(Where::HandlerBeforeAwait);
    call_json(panicked, c"panic");

    let shut_down = unsafe { [plugin_shutdown(panicked), plugin_shutdown(healthy)] };

    assert_eq!(shut_down, [true, true]);
    assert!(wait_until_dropped(&panicked_dropped));
    assert!(wait_until_dropped(&healthy_dropped));
    assert!(!panicked_stopped.load(Ordering::SeqCst));
    assert!(healthy_stopped.load(Ordering::SeqCst));
}
