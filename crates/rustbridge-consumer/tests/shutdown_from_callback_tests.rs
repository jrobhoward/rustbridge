//! Shutting a plugin down from its own log callback, on one of its threads.
//!
//! In a file of its own: plugins loaded from the same library share one log
//! callback, and the instance loaded last receives the messages, so plugins
//! loaded by tests on other threads would take this test's messages. Requires
//! `cargo build --release -p hello-plugin`.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use rustbridge_consumer::{ConsumerError, NativePluginLoader, PluginConfig};
use std::path::PathBuf;
use std::sync::Arc;

fn hello_plugin_path() -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    #[cfg(target_os = "macos")]
    let lib_name = "libhello_plugin.dylib";
    #[cfg(target_os = "windows")]
    let lib_name = "hello_plugin.dll";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let lib_name = "libhello_plugin.so";
    base.join("target").join("release").join(lib_name)
}

fn plugin_available() -> bool {
    hello_plugin_path().exists()
}

#[test]
#[ignore = "requires hello-plugin to be built"]
fn NativePlugin___shutdown___from_log_callback_on_plugin_thread___is_refused_and_later_shutdown_stops_plugin()
 {
    if !plugin_available() {
        eprintln!("Skipping test: hello-plugin not built");
        return;
    }
    let plugin_slot: Arc<std::sync::OnceLock<std::sync::Weak<rustbridge_consumer::NativePlugin>>> =
        Arc::default();
    let result: Arc<std::sync::Mutex<Option<bool>>> = Arc::default();
    let messages: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let callback: rustbridge_consumer::LogCallbackFn = {
        let (plugin_slot, result, messages) =
            (plugin_slot.clone(), result.clone(), messages.clone());
        Arc::new(move |_level, _target, message| {
            messages.lock().unwrap().push(message.to_string());
            if message.contains("Logged later from a worker thread")
                && let Some(plugin) = plugin_slot.get().and_then(std::sync::Weak::upgrade)
            {
                *result.lock().unwrap() = Some(plugin.shutdown().is_ok());
            }
        })
    };
    let plugin = Arc::new(
        NativePluginLoader::load_with_config(
            hello_plugin_path(),
            &PluginConfig::default(),
            Some(callback),
        )
        .unwrap(),
    );
    plugin_slot.set(Arc::downgrade(&plugin)).unwrap();

    plugin
        .call("test.log_later", r#"{"duration_ms": 20}"#)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let stopped = loop {
        if let Some(stopped) = *result.lock().unwrap() {
            break stopped;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the callback did not run"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    assert!(!stopped, "shutdown on a plugin thread succeeded");
    assert!(matches!(
        plugin.call("echo", r#"{"message": "after"}"#),
        Err(ConsumerError::NotActive(_))
    ));
    assert!(
        !messages
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.contains("HelloPlugin stopped"))
    );

    let retried = plugin.shutdown();

    assert!(
        retried.is_ok(),
        "a shutdown from the test thread, after the refused one, failed"
    );
    assert!(
        messages
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.contains("HelloPlugin stopped")),
        "on_stop did not run"
    );
    assert!(plugin.shutdown().is_ok());
}
