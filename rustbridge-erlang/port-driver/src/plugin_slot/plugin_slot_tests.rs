#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use super::*;
use std::sync::mpsc;
use std::time::Duration;

fn load_error() -> Result<NativePlugin, PortError> {
    Err(PortError::Protocol("load error".to_string()))
}

#[test]
fn load___load_fails___returns_error_and_can_load_again() {
    let slot = PluginSlot::default();

    let first = slot.load(load_error).unwrap_err();
    let second = slot.load(load_error).unwrap_err();

    assert!(first.to_string().contains("load error"));
    assert!(second.to_string().contains("load error"));
}

#[test]
fn load___after_close___is_refused() {
    let slot = PluginSlot::default();
    slot.close();

    let result = slot.load(|| panic!("must not load"));

    assert!(matches!(result, Err(PortError::PluginNotLoaded)));
}

#[test]
fn shutdown___nothing_loaded___returns_plugin_not_loaded() {
    let slot = PluginSlot::default();

    let result = slot.shutdown();

    assert!(matches!(result, Err(PortError::PluginNotLoaded)));
    assert!(matches!(slot.get(), Err(PortError::PluginNotLoaded)));
}

#[test]
fn close___during_load___waits_for_it() {
    let slot = &PluginSlot::default();
    let (loading_tx, loading_rx) = mpsc::channel();
    let (finish_tx, finish_rx) = mpsc::channel::<()>();
    let (closed_tx, closed_rx) = mpsc::channel();

    std::thread::scope(|scope| {
        scope.spawn(move || {
            slot.load(|| {
                loading_tx.send(()).unwrap();
                finish_rx.recv().unwrap();
                load_error()
            })
        });
        loading_rx.recv().unwrap();
        scope.spawn(move || {
            slot.close();
            closed_tx.send(()).unwrap();
        });

        let during_load = closed_rx.recv_timeout(Duration::from_millis(100));
        finish_tx.send(()).unwrap();
        let after_load = closed_rx.recv_timeout(Duration::from_secs(10));

        assert!(during_load.is_err());
        assert!(after_load.is_ok());
    });
}
