//! Soak test: calls on many threads while plugin instances come and go
//!
//! Runs for 2 seconds by default; set `RB_SOAK_SECS` for longer, for example
//! on a weakly ordered CPU (ARM) or under a sanitizer:
//!
//! ```bash
//! RB_SOAK_SECS=300 cargo test --release -p rustbridge-ffi --test soak_tests -- --nocapture
//! ```
//!
//! It is the only test in its file, so it has the process's handle registry
//! and binary handlers to itself.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginError, PluginResult};
use rustbridge_ffi::{
    FfiBuffer, plugin_call, plugin_call_raw, plugin_get_rejected_count, plugin_init,
    plugin_shutdown, rb_response_free, register_binary_handler,
};
use std::ffi::{CString, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MSG_PING: u32 = 1;
const TOO_MANY_REQUESTS: u32 = 13;

/// Plugin instances alive: created and not yet dropped
static LIVE: AtomicIsize = AtomicIsize::new(0);

/// A plugin that counts its instances and the calls it handles at once
struct SoakPlugin {
    in_flight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

impl SoakPlugin {
    fn boxed(in_flight: Arc<AtomicUsize>, peak: Arc<AtomicUsize>) -> *mut c_void {
        LIVE.fetch_add(1, Ordering::SeqCst);
        let plugin: Box<dyn Plugin> = Box::new(SoakPlugin { in_flight, peak });
        Box::into_raw(Box::new(plugin)) as *mut c_void
    }
}

impl Drop for SoakPlugin {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl Plugin for SoakPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        register_binary_handler(MSG_PING, |_, request| {
            Ok(request.iter().rev().copied().collect())
        });
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        let result = match type_tag {
            "echo" => Ok(payload.to_vec()),
            // Waits on a timer: the calling thread parks until a worker wakes it
            "sleep" => {
                tokio::time::sleep(Duration::from_micros(50)).await;
                Ok(payload.to_vec())
            }
            // Waits on a task running on a worker
            "spawn" => {
                let payload = payload.to_vec();
                tokio::spawn(async move { payload })
                    .await
                    .map_err(|e| PluginError::Internal(e.to_string()))
            }
            other => Err(PluginError::UnknownMessageType(other.to_string())),
        };
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        result
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

/// A plugin instance initialized through the FFI
struct Instance {
    handle: usize,
    peak: Arc<AtomicUsize>,
}

fn init(max_concurrent_ops: usize) -> Instance {
    let peak = Arc::new(AtomicUsize::new(0));
    let plugin = SoakPlugin::boxed(Arc::new(AtomicUsize::new(0)), peak.clone());
    let config = format!(r#"{{"max_concurrent_ops": {max_concurrent_ops}, "worker_threads": 2}}"#);
    let handle = unsafe { plugin_init(plugin, config.as_ptr(), config.len(), None) };
    assert!(!handle.is_null(), "plugin_init failed");
    Instance {
        handle: handle as usize,
        peak,
    }
}

/// How a call ended
#[derive(Debug, PartialEq)]
enum Outcome {
    Ok,
    Refused,
    Failed(u32),
}

fn json(handle: usize, type_tag: &str, payload: &[u8]) -> Outcome {
    let tag = CString::new(type_tag).unwrap();
    let mut buffer: FfiBuffer = unsafe {
        plugin_call(
            handle as *mut c_void,
            tag.as_ptr(),
            payload.as_ptr(),
            payload.len(),
        )
    };
    let outcome = if buffer.is_error() {
        if buffer.error_code == TOO_MANY_REQUESTS {
            Outcome::Refused
        } else {
            Outcome::Failed(buffer.error_code)
        }
    } else {
        // SAFETY: the buffer came from plugin_call and is not freed yet
        let envelope: serde_json::Value =
            serde_json::from_slice(unsafe { buffer.as_slice() }).unwrap();
        match envelope.get("payload") {
            Some(p) if serde_json::to_vec(p).unwrap() == payload => Outcome::Ok,
            _ if envelope.get("error_code").and_then(|c| c.as_u64())
                == Some(u64::from(TOO_MANY_REQUESTS)) =>
            {
                Outcome::Refused
            }
            _ => panic!("unexpected response: {envelope}"),
        }
    };
    unsafe { buffer.free() };
    outcome
}

fn binary(handle: usize, request: &[u8]) -> Outcome {
    let mut response = unsafe {
        plugin_call_raw(
            handle as *mut c_void,
            MSG_PING,
            request.as_ptr().cast(),
            request.len(),
        )
    };
    let outcome = if response.error_code == 0 {
        let data = unsafe {
            std::slice::from_raw_parts(response.data as *const u8, response.len as usize)
        };
        let expected: Vec<u8> = request.iter().rev().copied().collect();
        assert_eq!(data, expected.as_slice(), "binary response");
        Outcome::Ok
    } else {
        Outcome::Failed(response.error_code)
    };
    unsafe { rb_response_free(&mut response) };
    outcome
}

/// One call of each kind in turn, checking the response
fn call(handle: usize, n: u64) -> Outcome {
    let payload = format!(r#"{{"n":{n}}}"#);
    match n % 4 {
        0 => json(handle, "echo", payload.as_bytes()),
        1 => json(handle, "sleep", payload.as_bytes()),
        2 => json(handle, "spawn", payload.as_bytes()),
        _ => binary(handle, payload.as_bytes()),
    }
}

fn soak_duration() -> Duration {
    let secs = std::env::var("RB_SOAK_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    Duration::from_secs(secs)
}

#[test]
fn soak___calls_on_many_threads_while_instances_come_and_go___all_succeed_and_free() {
    let callers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(4, 16);
    let a = init(64);
    let c = init(2);
    let stop = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicU64::new(0));
    let refused_c = Arc::new(AtomicU64::new(0));

    let mut threads = Vec::new();
    for t in 0..callers {
        let (stop, calls, handle) = (stop.clone(), calls.clone(), a.handle);
        threads.push(std::thread::spawn(move || {
            let mut n = t as u64;
            while !stop.load(Ordering::Relaxed) {
                assert_eq!(call(handle, n), Outcome::Ok, "call {n} on plugin A");
                calls.fetch_add(1, Ordering::Relaxed);
                n += 1;
            }
        }));
    }
    for _ in 0..4 {
        let (stop, refused, handle) = (stop.clone(), refused_c.clone(), c.handle);
        threads.push(std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let payload = format!(r#"{{"n":{n}}}"#);
                match json(handle, "sleep", payload.as_bytes()) {
                    Outcome::Ok => {}
                    Outcome::Refused => {
                        refused.fetch_add(1, Ordering::Relaxed);
                    }
                    other => panic!("plugin C call {n}: {other:?}"),
                }
                n += 1;
            }
        }));
    }
    let churn = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut cycles = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let b = init(64);
                for n in 0..4 {
                    assert_eq!(call(b.handle, n), Outcome::Ok, "call {n} on plugin B");
                }
                assert!(unsafe { plugin_shutdown(b.handle as *mut c_void) });
                cycles += 1;
            }
            cycles
        })
    };

    let start = Instant::now();
    std::thread::sleep(soak_duration());
    stop.store(true, Ordering::Relaxed);
    threads.into_iter().for_each(|t| t.join().unwrap());
    let cycles = churn.join().unwrap();
    let elapsed = start.elapsed();

    // Shut A down while calls are in progress: calls after it fail, none crash
    let stop_final = Arc::new(AtomicBool::new(false));
    let finals: Vec<_> = (0..callers)
        .map(|t| {
            let (stop, handle) = (stop_final.clone(), a.handle);
            std::thread::spawn(move || {
                let mut failed = false;
                let mut n = t as u64;
                while !stop.load(Ordering::Relaxed) {
                    match call(handle, n) {
                        Outcome::Ok => assert!(!failed, "call succeeded after one failed"),
                        Outcome::Failed(_) => failed = true,
                        Outcome::Refused => panic!("plugin A refused a call"),
                    }
                    n += 1;
                }
                failed
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let rejected_a = unsafe { plugin_get_rejected_count(a.handle as *mut c_void) };
    let rejected_c = unsafe { plugin_get_rejected_count(c.handle as *mut c_void) };
    assert!(unsafe { plugin_shutdown(a.handle as *mut c_void) });
    std::thread::sleep(Duration::from_millis(100));
    stop_final.store(true, Ordering::Relaxed);
    let saw_shutdown = finals
        .into_iter()
        .map(|t| t.join().unwrap())
        .filter(|&f| f)
        .count();
    assert!(unsafe { plugin_shutdown(c.handle as *mut c_void) });

    println!(
        "soak: {:.1}s, {} calls on A from {callers} threads ({:.0}/s), {cycles} B cycles, \
         {} C refusals",
        elapsed.as_secs_f64(),
        calls.load(Ordering::Relaxed),
        calls.load(Ordering::Relaxed) as f64 / elapsed.as_secs_f64(),
        refused_c.load(Ordering::Relaxed),
    );
    assert!(calls.load(Ordering::Relaxed) > 0);
    assert!(cycles > 0);
    assert_eq!(rejected_a, 0, "plugin A, limit 64, refused calls");
    assert!(a.peak.load(Ordering::SeqCst) <= 64);
    assert!(
        c.peak.load(Ordering::SeqCst) <= 2,
        "plugin C ran more than 2 calls at once"
    );
    assert_eq!(rejected_c, refused_c.load(Ordering::Relaxed));
    assert_eq!(saw_shutdown, callers, "every final caller saw A shut down");
    assert_eq!(LIVE.load(Ordering::SeqCst), 0, "plugin instances not freed");
}
