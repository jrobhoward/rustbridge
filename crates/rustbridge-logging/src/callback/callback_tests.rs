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
fn LogCallbackManager___register_plugin___sets_callback() {
    let manager = LogCallbackManager::new();

    manager.register_plugin(Some(test_callback));

    assert!(manager.get_callback().is_some());
}

#[test]
fn LogCallbackManager___unregister_plugin___clears_callback() {
    let manager = LogCallbackManager::new();
    let registration = manager.register_plugin(Some(test_callback));

    manager.unregister_plugin(registration);

    assert!(manager.get_callback().is_none());
}

#[test]
fn LogCallbackManager___unregister_plugin_without_callback___keeps_other_callback() {
    let manager = LogCallbackManager::new();
    manager.register_plugin(Some(test_callback));
    let without_callback = manager.register_plugin(None);

    manager.unregister_plugin(without_callback);

    assert!(manager.get_callback().is_some());
    assert_eq!(manager.plugin_count(), 1);
}

static NEWER_CALL_COUNT: AtomicUsize = AtomicUsize::new(0);

extern "C" fn newer_callback(
    _level: u8,
    _target: *const std::ffi::c_char,
    _message: *const u8,
    _len: usize,
) {
    NEWER_CALL_COUNT.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn LogCallbackManager___unregister_newer_plugin___restores_older_callback() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    NEWER_CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    let older = manager.register_plugin(Some(test_callback));
    let newer = manager.register_plugin(Some(newer_callback));

    manager.unregister_plugin(newer);
    manager.log(LogLevel::Error, "test::module", "message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 1);
    assert_eq!(NEWER_CALL_COUNT.load(Ordering::SeqCst), 0);
    manager.unregister_plugin(older);
    assert!(manager.get_callback().is_none());
}

#[test]
fn LogCallbackManager___unregister_older_plugin___keeps_newer_callback() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    NEWER_CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    let older = manager.register_plugin(Some(test_callback));
    manager.register_plugin(Some(newer_callback));

    manager.unregister_plugin(older);
    manager.log(LogLevel::Error, "test::module", "message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 0);
    assert_eq!(NEWER_CALL_COUNT.load(Ordering::SeqCst), 1);
}

#[test]
fn LogCallbackManager___log___invokes_callback_when_enabled() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.register_plugin(Some(test_callback));

    manager.log(LogLevel::Info, "test::module", "Test message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 1);
}

#[test]
fn LogCallbackManager___log___skips_callback_when_level_too_low() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.register_plugin(Some(test_callback));

    manager.log(LogLevel::Debug, "test::module", "Debug message");

    assert_eq!(CALL_COUNT.load(Ordering::SeqCst), 0);
}

#[test]
fn LogCallbackManager___log___higher_levels_pass_filter() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    CALL_COUNT.store(0, Ordering::SeqCst);
    let manager = LogCallbackManager::new();
    manager.set_level(LogLevel::Info);
    manager.register_plugin(Some(test_callback));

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
    let registration = manager.register_plugin(Some(slow_callback));

    let finished = std::thread::scope(|scope| {
        scope.spawn(|| manager.log(LogLevel::Error, "target", "message"));
        while !SLOW_CALL_STARTED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        manager.unregister_plugin(registration);
        SLOW_CALL_FINISHED.load(Ordering::SeqCst)
    });

    assert!(finished);
}

static REENTRANT_MANAGER: OnceLock<LogCallbackManager> = OnceLock::new();
static REENTRANT_REGISTRATION: std::sync::Mutex<Option<CallbackRegistration>> =
    std::sync::Mutex::new(None);

extern "C" fn unregistering_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    if let Some(manager) = REENTRANT_MANAGER.get() {
        let registration = REENTRANT_REGISTRATION.lock().unwrap().take();
        if let Some(registration) = registration {
            manager.unregister_plugin(registration);
        }
    }
}

#[test]
fn LogCallbackManager___unregister_from_inside_callback___does_not_wait_for_itself() {
    let manager = REENTRANT_MANAGER.get_or_init(LogCallbackManager::new);
    let registration = manager.register_plugin(Some(unregistering_callback));
    *REENTRANT_REGISTRATION.lock().unwrap() = Some(registration);
    let start = Instant::now();

    manager.log(LogLevel::Error, "target", "message");

    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(manager.get_callback().is_none());
}

static REPLACED_MANAGER: OnceLock<LogCallbackManager> = OnceLock::new();
static REPLACED_REGISTRATION: std::sync::Mutex<Option<CallbackRegistration>> =
    std::sync::Mutex::new(None);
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
    let other = manager.register_plugin(Some(other_slow_callback));
    std::thread::scope(|scope| {
        scope.spawn(|| manager.log(LogLevel::Error, "target", "message"));
        while !OTHER_CALL_STARTED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        manager.unregister_plugin(other);
        FINISHED_BEFORE_UNREGISTER_RETURNED
            .store(OTHER_CALL_FINISHED.load(Ordering::SeqCst), Ordering::SeqCst);
    });
    if let Some(registration) = REPLACED_REGISTRATION.lock().unwrap().take() {
        manager.unregister_plugin(registration);
    }
}

#[test]
fn LogCallbackManager___unregister_from_inside_replaced_callback___waits_for_current_one() {
    let manager = REPLACED_MANAGER.get_or_init(LogCallbackManager::new);
    let registration = manager.register_plugin(Some(replacing_callback));
    *REPLACED_REGISTRATION.lock().unwrap() = Some(registration);

    manager.log(LogLevel::Error, "target", "message");

    assert!(FINISHED_BEFORE_UNREGISTER_RETURNED.load(Ordering::SeqCst));
}

#[test]
fn LogCallbackManager___churn_from_several_threads___no_callback_left_after_all_unregister() {
    let _guard = CALLBACK_TEST_LOCK.lock().unwrap();
    let manager = LogCallbackManager::new();
    let calls = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..200 {
                    let registration = manager.register_plugin(Some(test_callback));
                    manager.log(LogLevel::Error, "target", "message");
                    calls.fetch_add(1, Ordering::SeqCst);
                    manager.unregister_plugin(registration);
                }
            });
        }
    });

    assert_eq!(calls.load(Ordering::SeqCst), 800);
    assert_eq!(manager.plugin_count(), 0);
    assert!(manager.get_callback().is_none());
}

static REPLACED_CALL_STARTED: AtomicBool = AtomicBool::new(false);
static REPLACED_CALL_FINISHED: AtomicBool = AtomicBool::new(false);

extern "C" fn replaced_slow_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {
    REPLACED_CALL_STARTED.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    REPLACED_CALL_FINISHED.store(true, Ordering::SeqCst);
}

extern "C" fn replacing_newer_callback(_: u8, _: *const std::ffi::c_char, _: *const u8, _: usize) {}

// Found by docs/models/LogCallback.tla: the newer instance's register waited
// for the call, but the older instance's unregister, which changed nothing,
// did not, so its host could free the callback while it was still running
#[test]
fn LogCallbackManager___unregister_after_newer_plugin_replaced_callback_during_call___waits_for_the_call()
 {
    let manager = LogCallbackManager::new();
    let older = manager.register_plugin(Some(replaced_slow_callback));

    let finished_before_return = std::thread::scope(|scope| {
        scope.spawn(|| manager.log(LogLevel::Error, "target", "message"));
        while !REPLACED_CALL_STARTED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let newer = scope.spawn(|| manager.register_plugin(Some(replacing_newer_callback)));
        // Registered and settled under one lock: the callback is replaced
        while manager.plugin_count() < 2 {
            std::thread::yield_now();
        }
        manager.unregister_plugin(older);
        let finished = REPLACED_CALL_FINISHED.load(Ordering::SeqCst);
        manager.unregister_plugin(newer.join().unwrap());
        finished
    });

    assert!(finished_before_return);
}
