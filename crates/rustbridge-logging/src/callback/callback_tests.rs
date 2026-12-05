#![allow(non_snake_case)]

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

static CALL_COUNT: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_TEST_LOCK: Mutex<()> = Mutex::new(());

extern "C" fn test_callback(
    _level: u8,
    _target: *const std::ffi::c_char,
    _message: *const u8,
    _message_len: usize,
) {
    CALL_COUNT.fetch_add(1, Ordering::SeqCst);
}

// LogCallbackManager tests

#[test]
fn LogCallbackManager___new___default_level_is_info() {
    let manager = LogCallbackManager::new();

    assert_eq!(manager.level(), LogLevel::Info);
}

#[test]
fn LogCallbackManager___new___no_callback_set() {
    let manager = LogCallbackManager::new();

    assert!(manager.get_callback().is_none());
}

#[test]
fn LogCallbackManager___set_level___changes_level() {
    let manager = LogCallbackManager::new();

    manager.set_level(LogLevel::Debug);

    assert_eq!(manager.level(), LogLevel::Debug);
}

#[test]
fn LogCallbackManager___is_enabled___respects_level_ordering() {
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Debug);

    assert!(manager.is_enabled(LogLevel::Debug));
    assert!(manager.is_enabled(LogLevel::Info));
    assert!(manager.is_enabled(LogLevel::Warn));
    assert!(manager.is_enabled(LogLevel::Error));
    assert!(!manager.is_enabled(LogLevel::Trace));
}

#[test]
fn LogCallbackManager___set_callback___sets_callback() {
    let manager = LogCallbackManager::new();

    manager.set_callback(Some(test_callback));

    assert!(manager.get_callback().is_some());
}

#[test]
fn LogCallbackManager___set_callback_none___clears_callback() {
    let manager = LogCallbackManager::new();
    manager.set_callback(Some(test_callback));

    manager.set_callback(None);

    assert!(manager.get_callback().is_none());
}

#[test]
fn LogCallbackManager___log___invokes_callback_when_enabled() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.set_callback(Some(test_callback));

    manager.log(LogLevel::Info, "test::module", "Test message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 1);
}

#[test]
fn LogCallbackManager___log___skips_callback_when_level_too_low() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.set_callback(Some(test_callback));

    manager.log(LogLevel::Debug, "test::module", "Debug message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 0);
}

#[test]
fn LogCallbackManager___log___higher_levels_pass_filter() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.set_callback(Some(test_callback));

    manager.log(LogLevel::Error, "test::module", "Error message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 1);
}

#[test]
fn LogCallbackManager___log___no_panic_without_callback() {
    let manager = LogCallbackManager::new();

    manager.log(LogLevel::Info, "test", "message");
}

#[test]
fn LogCallbackManager___default___same_as_new() {
    let manager = LogCallbackManager::default();

    assert_eq!(manager.level(), LogLevel::Info);
    assert!(manager.get_callback().is_none());
}

static SLOW_CALL_STARTED: AtomicBool = AtomicBool::new(false);
static SLOW_CALL_FINISHED: AtomicBool = AtomicBool::new(false);

extern "C" fn slow_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    SLOW_CALL_STARTED.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    SLOW_CALL_FINISHED.store(true, Ordering::SeqCst);
}

#[test]
fn LogCallbackManager___unregister_during_call___waits_for_it_to_finish() {
    let manager = LogCallbackManager::new();
    manager.register_plugin(Some(slow_callback));

    let finished = std::thread::scope(|scope| {
        scope.spawn(|| manager.log(LogLevel::Error, "target", "message"));
        while !SLOW_CALL_STARTED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        manager.unregister_plugin();
        SLOW_CALL_FINISHED.load(Ordering::SeqCst)
    });

    assert!(finished);
}

static REENTRANT_MANAGER: OnceLock<LogCallbackManager> = OnceLock::new();

extern "C" fn unregistering_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    if let Some(manager) = REENTRANT_MANAGER.get() {
        manager.unregister_plugin();
    }
}

#[test]
fn LogCallbackManager___unregister_from_inside_callback___does_not_wait_for_itself() {
    let manager = REENTRANT_MANAGER.get_or_init(LogCallbackManager::new);
    manager.register_plugin(Some(unregistering_callback));
    let start = Instant::now();

    manager.log(LogLevel::Error, "target", "message");

    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(manager.get_callback().is_none());
}

static REPLACED_MANAGER: OnceLock<LogCallbackManager> = OnceLock::new();
static OTHER_CALL_STARTED: AtomicBool = AtomicBool::new(false);
static OTHER_CALL_FINISHED: AtomicBool = AtomicBool::new(false);
static FINISHED_BEFORE_UNREGISTER_RETURNED: AtomicBool = AtomicBool::new(false);

extern "C" fn other_slow_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    OTHER_CALL_STARTED.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    OTHER_CALL_FINISHED.store(true, Ordering::SeqCst);
}

extern "C" fn replacing_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    let Some(manager) = REPLACED_MANAGER.get() else {
        return;
    };
    manager.set_callback(Some(other_slow_callback));
    std::thread::scope(|scope| {
        scope.spawn(|| manager.log(LogLevel::Error, "target", "message"));
        while !OTHER_CALL_STARTED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        manager.unregister_plugin();
        FINISHED_BEFORE_UNREGISTER_RETURNED
            .store(OTHER_CALL_FINISHED.load(Ordering::SeqCst), Ordering::SeqCst);
    });
}

#[test]
fn LogCallbackManager___unregister_from_inside_replaced_callback___waits_for_current_one() {
    let manager = REPLACED_MANAGER.get_or_init(LogCallbackManager::new);
    manager.register_plugin(Some(replacing_callback));

    manager.log(LogLevel::Error, "target", "message");

    assert!(FINISHED_BEFORE_UNREGISTER_RETURNED.load(Ordering::SeqCst));
}
