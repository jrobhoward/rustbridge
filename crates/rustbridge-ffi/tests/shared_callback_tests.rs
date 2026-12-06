//! Instances of one loaded library share one log callback. Closing one instance
//! must not remove the callback another instance still needs, and a call made
//! from a log callback on a plugin's own thread must not stop the plugin.

#![allow(non_snake_case)]

use async_trait::async_trait;
use rustbridge_core::{LifecycleState, Plugin, PluginContext, PluginError, PluginResult};
use rustbridge_ffi::{plugin_call, plugin_get_state, plugin_init, plugin_shutdown};
use rustbridge_logging::LogCallbackManager;
use std::cell::Cell;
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
        match type_tag {
            "log_later" => {
                // Logs from a worker thread, after this call has returned
                tokio::spawn(async {
                    tracing::error!("logged on a worker");
                });
            }
            "churn" => {
                tracing::error!("churn on the calling thread");
                tokio::spawn(async {
                    tracing::error!("churn on a worker");
                });
            }
            _ => {}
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

/// Instances in the churn test that have a callback of their own
const CHURN_SLOTS: usize = 4;

/// Whether slot `i`'s instance may have its callback called: from just before
/// `plugin_init` until `plugin_shutdown` returns
static CHURN_LIVE: [AtomicBool; CHURN_SLOTS] = [const { AtomicBool::new(false) }; CHURN_SLOTS];
/// Calls of a slot's callback when it was not live
static CHURN_LATE: AtomicUsize = AtomicUsize::new(0);
/// Messages delivered, from calling threads and from workers
static CHURN_DELIVERED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Set when this thread's call delivered its message
    static CHURN_GOT_MESSAGE: Cell<bool> = const { Cell::new(false) };
}

/// A callback of its own for each slot: the callback is a plain function, so
/// the function is what tells the instances apart
extern "C" fn churn_callback<const SLOT: usize>(
    _: u8,
    _: *const c_char,
    message: *const u8,
    len: usize,
) {
    if !CHURN_LIVE[SLOT].load(Ordering::SeqCst) {
        CHURN_LATE.fetch_add(1, Ordering::SeqCst);
    }
    CHURN_DELIVERED.fetch_add(1, Ordering::SeqCst);
    let message = unsafe { std::slice::from_raw_parts(message, len) };
    if message == b"churn on the calling thread" {
        CHURN_GOT_MESSAGE.with(|got| got.set(true));
    }
}

const CHURN_CALLBACKS: [rustbridge_logging::LogCallback; CHURN_SLOTS] = [
    churn_callback::<0>,
    churn_callback::<1>,
    churn_callback::<2>,
    churn_callback::<3>,
];

/// One call that logs on the calling thread and from a spawned task. Returns
/// whether the message from the calling thread reached a callback.
fn churn_call(handle: *mut c_void) -> bool {
    CHURN_GOT_MESSAGE.with(|got| got.set(false));
    let tag = c"churn";
    let body = b"{}";
    let mut buffer = unsafe { plugin_call(handle, tag.as_ptr(), body.as_ptr(), body.len()) };
    assert!(!buffer.is_error());
    unsafe { buffer.free() };
    CHURN_GOT_MESSAGE.with(Cell::get)
}

#[test]
fn plugin_init_and_shutdown___instances_with_callbacks_churn_while_logging___no_late_callback_and_no_lost_message()
 {
    let _serial = serial();
    CHURN_LATE.store(0, Ordering::SeqCst);
    CHURN_DELIVERED.store(0, Ordering::SeqCst);
    let lost = AtomicUsize::new(0);
    let cycles = AtomicUsize::new(0);
    let deadline = Instant::now() + Duration::from_secs(1);

    std::thread::scope(|scope| {
        for (slot, callback) in CHURN_CALLBACKS.into_iter().enumerate() {
            let (lost, cycles) = (&lost, &cycles);
            scope.spawn(move || {
                while Instant::now() < deadline {
                    CHURN_LIVE[slot].store(true, Ordering::SeqCst);
                    let handle = init(Behaviour::Succeeds, Some(callback));
                    assert!(!handle.is_null());
                    for _ in 0..5 {
                        // This instance's registration exists, so some callback must get it
                        if !churn_call(handle) {
                            lost.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    assert!(shutdown(handle));
                    CHURN_LIVE[slot].store(false, Ordering::SeqCst);
                    cycles.fetch_add(1, Ordering::SeqCst);
                    // Leave a gap in which a late call of this callback is seen
                    let gap = Instant::now() + Duration::from_micros(200);
                    while Instant::now() < gap {
                        std::thread::yield_now();
                    }
                }
            });
        }
        // An instance without a callback, whose shutdown must not clear the others'
        scope.spawn(move || {
            while Instant::now() < deadline {
                let handle = init(Behaviour::Succeeds, None);
                assert!(!handle.is_null());
                churn_call(handle);
                assert!(shutdown(handle));
            }
        });
    });

    assert!(cycles.load(Ordering::SeqCst) > CHURN_SLOTS);
    assert!(CHURN_DELIVERED.load(Ordering::SeqCst) > 0);
    assert_eq!(
        CHURN_LATE.load(Ordering::SeqCst),
        0,
        "callbacks called after their instance's plugin_shutdown returned"
    );
    assert_eq!(
        lost.load(Ordering::SeqCst),
        0,
        "messages logged during a call on an instance with a callback were not delivered"
    );
    assert_eq!(LogCallbackManager::global().plugin_count(), 0);
    assert!(LogCallbackManager::global().get_callback().is_none());
}
