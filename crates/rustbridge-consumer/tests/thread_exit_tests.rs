//! A thread that called a plugin can exit after the plugin was closed, without
//! crashing the host (see "Known Issues" in `docs/PLUGIN_LIFECYCLE.md`).
//!
//! On Windows the library is really unloaded, so this depends on the Rust
//! version that built the *plugin*: its standard library has to take back the
//! callback that it registered for the thread's exit.
//!
//! These tests require the hello-plugin to be built first:
//! ```bash
//! cargo build --release -p hello-plugin
//! ```
//! Set `HELLO_PLUGIN` to use a library other than `target/release`'s, and pass
//! `--nocapture` to see whether the library was unloaded.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use rustbridge_consumer::{NativePlugin, NativePluginLoader};
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const ROUNDS: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(60);
const MSG_BENCH_SMALL: u32 = 1;

/// Set in the child process, to the directory for its copies of the library
const CHILD_DIR: &str = "RUSTBRIDGE_THREAD_EXIT_DIR";

fn hello_plugin() -> PathBuf {
    std::env::var_os("HELLO_PLUGIN").map_or_else(
        || {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release")
                .join(format!("{DLL_PREFIX}hello_plugin{DLL_SUFFIX}"))
        },
        PathBuf::from,
    )
}

fn call_json(plugin: &NativePlugin) {
    plugin.call("echo", r#"{"message":"hello"}"#).unwrap();
}

fn call_binary(plugin: &NativePlugin) {
    let mut request = [0u8; 76];
    request[0] = 1; // version
    request[4] = b'k'; // key
    request[68..72].copy_from_slice(&1u32.to_ne_bytes()); // key_len
    plugin.call_raw(MSG_BENCH_SMALL, &request).unwrap();
}

/// Run the named test again in a process of its own, which may crash
fn run_in_child(test: &str) -> ExitStatus {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env(CHILD_DIR, dir.path())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{test} did not finish within {TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Load a copy of the plugin, call it on another thread, close it, and only
/// then let that thread exit
fn exit_thread_after_close(dir: &Path, round: usize, call: fn(&NativePlugin)) {
    let library = dir.join(format!("{round}{DLL_SUFFIX}"));
    std::fs::copy(hello_plugin(), &library).unwrap();
    let (plugin_tx, plugin_rx) = mpsc::channel::<NativePlugin>();
    let (called_tx, called_rx) = mpsc::channel();
    let (exit_tx, exit_rx) = mpsc::channel::<()>();
    let caller = thread::spawn(move || {
        let plugin = plugin_rx.recv().unwrap();
        call(&plugin);
        called_tx.send(plugin).unwrap();
        exit_rx.recv().unwrap();
    });

    let path = library.clone();
    thread::spawn(move || {
        plugin_tx
            .send(NativePluginLoader::load(&path).unwrap())
            .unwrap();
        drop(called_rx.recv().unwrap());
    })
    .join()
    .unwrap();
    if cfg!(windows) {
        // Windows refuses to delete a library that is loaded
        let unloaded = std::fs::remove_file(&library).is_ok();
        println!("round {round}: library unloaded: {unloaded}");
    } else {
        // glibc unloads a library whose threads have ended when it closes
        // another. Not on Windows: a second copy could take the first one's
        // address, which would hide the crash.
        let other = dir.join(format!("{round}-other{DLL_SUFFIX}"));
        std::fs::copy(hello_plugin(), &other).unwrap();
        thread::spawn(move || drop(NativePluginLoader::load(&other).unwrap()))
            .join()
            .unwrap();
    }

    exit_tx.send(()).unwrap();
    caller.join().unwrap();
}

fn check(test: &str, call: fn(&NativePlugin)) {
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        for round in 0..ROUNDS {
            exit_thread_after_close(Path::new(&dir), round, call);
        }
        return;
    }

    let status = run_in_child(test);

    assert!(status.success(), "the host process ended with {status}");
}

#[test]
#[ignore = "requires hello-plugin: cargo build --release -p hello-plugin"]
fn closed_plugin___thread_that_made_json_call_exits___host_survives() {
    check(
        "closed_plugin___thread_that_made_json_call_exits___host_survives",
        call_json,
    );
}

#[test]
#[ignore = "requires hello-plugin: cargo build --release -p hello-plugin"]
fn closed_plugin___thread_that_made_binary_call_exits___host_survives() {
    check(
        "closed_plugin___thread_that_made_binary_call_exits___host_survives",
        call_binary,
    );
}
