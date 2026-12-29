#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use super::*;
use serial_test::serial;
use std::sync::Mutex;

type Messages = Arc<Mutex<Vec<(LogLevel, String, String)>>>;

/// A callback, and the messages it has received.
fn recorder() -> (LogCallbackFn, Messages) {
    let messages = Messages::default();
    let received = messages.clone();
    let callback: LogCallbackFn = Arc::new(move |level, target, message| {
        received
            .lock()
            .unwrap()
            .push((level, target.to_string(), message.to_string()));
    });
    (callback, messages)
}

fn log(callback: LogCallback, message: &str) {
    unsafe { callback.unwrap()(2, c"test".as_ptr(), message.as_ptr(), message.len()) }
}

#[test]
#[serial]
fn LogSlot___two_plugins___each_gets_its_own_messages() {
    let (first_callback, first_messages) = recorder();
    let (second_callback, second_messages) = recorder();
    let first = LogSlot::new(first_callback).unwrap();
    let second = LogSlot::new(second_callback).unwrap();

    log(first.ffi_callback(), "from first");
    log(second.ffi_callback(), "from second");

    let expected = |message: &str| vec![(LogLevel::Info, "test".to_string(), message.to_string())];
    assert_eq!(*first_messages.lock().unwrap(), expected("from first"));
    assert_eq!(*second_messages.lock().unwrap(), expected("from second"));
}

#[test]
#[serial]
fn LogSlot___dropped___ignores_messages_and_releases_callback() {
    let (callback, messages) = recorder();
    let slot = LogSlot::new(callback.clone()).unwrap();
    let ffi_callback = slot.ffi_callback();

    drop(slot);
    log(ffi_callback, "late message");

    assert!(messages.lock().unwrap().is_empty());
    assert_eq!(Arc::strong_count(&callback), 1);
}

#[test]
#[serial]
fn LogSlot___null_pointers___uses_empty_strings() {
    let (callback, messages) = recorder();
    let slot = LogSlot::new(callback).unwrap();

    unsafe { slot.ffi_callback().unwrap()(2, std::ptr::null(), std::ptr::null(), 0) };

    let expected = vec![(LogLevel::Info, String::new(), String::new())];
    assert_eq!(*messages.lock().unwrap(), expected);
}

#[test]
#[serial]
fn LogSlot___callback_panics___does_not_abort() {
    let slot = LogSlot::new(Arc::new(|_, _, _| panic!("callback panic"))).unwrap();

    log(slot.ffi_callback(), "message");
}

#[test]
#[serial]
fn LogSlot___callback_panic_payload_panics_on_drop___does_not_abort() {
    struct PanicsOnDrop;
    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("drop panic");
        }
    }
    let slot = LogSlot::new(Arc::new(|_, _, _| std::panic::panic_any(PanicsOnDrop))).unwrap();

    log(slot.ffi_callback(), "message");
}

#[test]
#[serial]
fn LogSlot___all_slots_in_use___returns_none_until_one_is_free() {
    let (callback, _) = recorder();
    let mut slots: Vec<LogSlot> = (0..SLOT_COUNT)
        .map(|_| LogSlot::new(callback.clone()).unwrap())
        .collect();

    let when_full = LogSlot::new(callback.clone());
    slots.pop();
    let when_free = LogSlot::new(callback);

    assert!(when_full.is_none());
    assert!(when_free.is_some());
}
