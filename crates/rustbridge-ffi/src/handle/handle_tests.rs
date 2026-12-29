#![allow(non_snake_case)]

use super::*;
use async_trait::async_trait;

struct TestPlugin;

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
        if type_tag == "echo" {
            Ok(payload.to_vec())
        } else {
            Err(PluginError::UnknownMessageType(type_tag.to_string()))
        }
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

/// A plugin whose `"gated"` requests wait inside the handler until the test
/// releases them, so a test knows exactly how many calls hold a concurrency
/// permit instead of sleeping and hoping.
///
/// `PluginHandle::call` takes its permit before the handler runs, so once a
/// call reaches `entered` it holds one. `call_sync` runs the handler on the
/// calling thread, so the blocking `Barrier::wait` stalls only that caller.
struct GatedPlugin {
    entered: Arc<std::sync::Barrier>,
    release: Arc<std::sync::Barrier>,
}

/// Barriers for `held` gated calls: the test waits on `entered` until every
/// call is inside the handler, then on `release` to let them finish.
struct Gate {
    entered: Arc<std::sync::Barrier>,
    release: Arc<std::sync::Barrier>,
}

impl GatedPlugin {
    fn new(held: usize) -> (Self, Gate) {
        let entered = Arc::new(std::sync::Barrier::new(held + 1));
        let release = Arc::new(std::sync::Barrier::new(held + 1));
        let plugin = Self {
            entered: entered.clone(),
            release: release.clone(),
        };
        (plugin, Gate { entered, release })
    }
}

#[async_trait]
impl Plugin for GatedPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        if type_tag == "gated" {
            self.entered.wait();
            self.release.wait();
        }
        Ok(payload.to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

// PluginHandle tests

#[test]
fn PluginHandle___new___starts_in_installed_state() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    assert_eq!(handle.state(), LifecycleState::Installed);
}

#[test]
fn PluginHandle___start___transitions_to_active() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    handle.start().unwrap();

    assert_eq!(handle.state(), LifecycleState::Active);
}

#[test]
fn PluginHandle___shutdown___transitions_to_stopped() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();
    handle.start().unwrap();

    handle.shutdown(1000).unwrap();

    assert_eq!(handle.state(), LifecycleState::Stopped);
}

/// A plugin whose `on_stop` waits at both barriers
struct SlowStopPlugin(Gate);

#[async_trait]
impl Plugin for SlowStopPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        Ok(payload.to_vec())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        self.0.entered.wait();
        self.0.release.wait();
        Ok(())
    }
}

#[test]
fn PluginHandle___shutdown___marked_failed_during_on_stop___succeeds() {
    let (_, gate) = GatedPlugin::new(1);
    let plugin = SlowStopPlugin(Gate {
        entered: gate.entered.clone(),
        release: gate.release.clone(),
    });
    let handle = PluginHandle::new(Box::new(plugin), PluginConfig::default()).unwrap();
    handle.start().unwrap();

    let result = std::thread::scope(|scope| {
        let shutdown = scope.spawn(|| handle.shutdown(5000));
        gate.entered.wait();
        handle.mark_failed();
        gate.release.wait();
        shutdown.join().unwrap()
    });

    assert!(result.is_ok(), "{result:?}");
    assert_eq!(handle.state(), LifecycleState::Stopped);
}

#[test]
fn PluginHandle___shutdown___before_start___returns_error() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    let result = handle.shutdown(1000);

    assert!(matches!(result, Err(PluginError::InvalidState { .. })));
}

#[test]
fn PluginHandle___call___echo_returns_payload() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();
    handle.start().unwrap();

    let response = handle.call("echo", b"hello").unwrap();

    assert_eq!(response, b"hello");

    handle.shutdown(1000).unwrap();
}

#[test]
fn PluginHandle___call___unknown_type_returns_error() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();
    handle.start().unwrap();

    let result = handle.call("unknown", b"test");

    assert!(result.is_err());

    handle.shutdown(1000).unwrap();
}

#[test]
fn PluginHandle___call___before_start_returns_error() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    let result = handle.call("echo", b"hello");

    assert!(matches!(result, Err(PluginError::InvalidState { .. })));
}

#[test]
fn PluginHandle___id___initially_none() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    assert!(handle.id().is_none());
}

#[test]
fn PluginHandle___set_id___sets_id() {
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    handle.set_id(42);

    assert_eq!(handle.id(), Some(42));
}

// PluginHandleManager tests

#[test]
fn PluginHandleManager___new___creates_empty_manager() {
    let manager = PluginHandleManager::new();

    assert!(manager.get(1).is_none());
}

#[test]
fn PluginHandleManager___register___returns_positive_id() {
    let manager = PluginHandleManager::new();
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();

    let id = manager.register(handle);

    assert!(id > 0);
}

#[test]
fn PluginHandleManager___get___retrieves_registered_handle() {
    let manager = PluginHandleManager::new();
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();
    let id = manager.register(handle);

    let retrieved = manager.get(id);

    assert!(retrieved.is_some());
}

#[test]
fn PluginHandleManager___remove___removes_handle() {
    let manager = PluginHandleManager::new();
    let handle = PluginHandle::new(Box::new(TestPlugin), PluginConfig::default()).unwrap();
    let id = manager.register(handle);

    let removed = manager.remove(id);

    assert!(removed.is_some());
    assert!(manager.get(id).is_none());
}

#[test]
fn PluginHandleManager___remove___returns_none_for_unknown_id() {
    let manager = PluginHandleManager::new();

    let removed = manager.remove(999);

    assert!(removed.is_none());
}

#[test]
fn PluginHandleManager___default___same_as_new() {
    let manager = PluginHandleManager::default();

    assert!(manager.get(1).is_none());
}

fn small_handle() -> PluginHandle {
    PluginHandle::new(
        Box::new(TestPlugin),
        PluginConfig::default().with_worker_threads(1),
    )
    .unwrap()
}

#[test]
fn PluginHandleManager___remove_without_lookups___drops_table_reference_at_once() {
    let manager = PluginHandleManager::new();
    let id = manager.register(small_handle());

    let removed = manager.remove(id).unwrap();

    assert_eq!(Arc::strong_count(&removed), 1);
}

#[test]
fn PluginHandleManager___remove_during_lookup___keeps_handle_until_lookup_ends() {
    let manager = PluginHandleManager::new();
    let id = manager.register(small_handle());
    let lookup = manager.lookup(id).unwrap();

    let weak = Arc::downgrade(&manager.remove(id).unwrap());
    let alive_during = weak.upgrade().is_some();
    let state_during = lookup.state();
    drop(lookup);

    assert!(alive_during);
    assert_eq!(state_during, LifecycleState::Installed);
    assert!(weak.upgrade().is_none());
    assert!(manager.get(id).is_none());
}

#[test]
fn PluginHandleManager___lookups_during_churn___see_live_handle_and_free_removed_ones() {
    let manager = Arc::new(PluginHandleManager::new());
    let stable = manager.register(small_handle());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let manager = manager.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut found = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    let handle = manager.lookup(stable).expect("stable handle is registered");
                    assert_eq!(handle.state(), LifecycleState::Installed);
                    found += 1;
                }
                found
            })
        })
        .collect();

    let mut removed = Vec::new();
    // Miri takes a second or two for each
    for _ in 0..if cfg!(miri) { 5 } else { 50 } {
        let id = manager.register(small_handle());
        removed.push(Arc::downgrade(&manager.remove(id).unwrap()));
    }
    stop.store(true, Ordering::Relaxed);
    let lookups: u64 = readers.into_iter().map(|r| r.join().unwrap()).sum();
    // A final table change frees whatever readers left retired
    let last = manager.register(small_handle());
    manager.remove(last);

    assert!(lookups > 0);
    assert!(removed.iter().all(|weak| weak.upgrade().is_none()));
    assert!(manager.get(stable).is_some());
}

#[test]
fn PluginHandleManager___concurrent_registration___finds_every_handle() {
    let manager = Arc::new(PluginHandleManager::new());
    let barrier = Arc::new(std::sync::Barrier::new(8));

    let ids: Vec<u64> = (0..8)
        .map(|_| {
            let manager = manager.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let handle = small_handle();
                barrier.wait();
                manager.register(handle)
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect();

    assert!(ids.iter().all(|&id| manager.get(id).is_some()));
}

// Concurrency limiting tests

#[test]
fn concurrency_limit___exceeded___returns_error() {
    let config = PluginConfig::default().with_max_concurrent_ops(2);
    let (plugin, gate) = GatedPlugin::new(2);
    let handle = Arc::new(PluginHandle::new(Box::new(plugin), config).unwrap());
    handle.start().unwrap();
    let h1 = handle.clone();
    let h2 = handle.clone();
    let t1 = std::thread::spawn(move || h1.call("gated", b"1"));
    let t2 = std::thread::spawn(move || h2.call("gated", b"2"));
    gate.entered.wait();

    let result3 = handle.call("gated", b"3");
    gate.release.wait();
    let result1 = t1.join().unwrap();
    let result2 = t2.join().unwrap();

    assert!(result1.is_ok());
    assert!(result2.is_ok());
    assert!(matches!(result3, Err(PluginError::TooManyRequests)));
    assert_eq!(handle.rejected_request_count(), 1);

    handle.shutdown(1000).unwrap();
}

#[test]
fn concurrency_limit___zero___unlimited() {
    let config = PluginConfig::default().with_max_concurrent_ops(0);
    let handle = Arc::new(PluginHandle::new(Box::new(TestPlugin), config).unwrap());
    handle.start().unwrap();

    // Spawn many concurrent calls
    let handles: Vec<_> = (0..10)
        .map(|i| {
            let h = handle.clone();
            std::thread::spawn(move || h.call("echo", format!("{}", i).as_bytes()))
        })
        .collect();

    // All should succeed
    for thread_handle in handles {
        let result = thread_handle.join().unwrap();
        assert!(result.is_ok());
    }

    assert_eq!(handle.rejected_request_count(), 0);
    handle.shutdown(1000).unwrap();
}

#[test]
fn concurrency_limit___permit_released___on_error() {
    let config = PluginConfig::default().with_max_concurrent_ops(1);
    let handle = PluginHandle::new(Box::new(TestPlugin), config).unwrap();
    handle.start().unwrap();

    // First call that errors
    let result1 = handle.call("unknown", b"test");
    assert!(result1.is_err());

    // Second call should succeed (permit was released)
    let result2 = handle.call("echo", b"test");
    assert!(result2.is_ok());

    assert_eq!(handle.rejected_request_count(), 0);
    handle.shutdown(1000).unwrap();
}

#[test]
fn rejected_request_count___incremented___on_limit_exceeded() {
    let config = PluginConfig::default().with_max_concurrent_ops(1);
    let (plugin, gate) = GatedPlugin::new(1);
    let handle = Arc::new(PluginHandle::new(Box::new(plugin), config).unwrap());
    handle.start().unwrap();
    let h1 = handle.clone();
    let t1 = std::thread::spawn(move || h1.call("gated", b"1"));
    gate.entered.wait();

    let results: Vec<_> = (0..5).map(|_| handle.call("echo", b"test")).collect();
    gate.release.wait();
    let held = t1.join().unwrap();

    assert!(held.is_ok());
    assert!(
        results
            .iter()
            .all(|r| matches!(r, Err(PluginError::TooManyRequests)))
    );
    assert_eq!(handle.rejected_request_count(), 5);
    handle.shutdown(1000).unwrap();
}
