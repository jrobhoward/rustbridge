//! A plugin's library stays loaded after the plugin is closed, because
//! unloading it can crash the host (see "Known Issues" in
//! `docs/PLUGIN_LIFECYCLE.md`).
//!
//! These tests require the hello-plugin to be built first:
//! ```bash
//! cargo build --release -p hello-plugin
//! ```

#![cfg(all(target_os = "linux", target_env = "gnu"))]
#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use rustbridge_consumer::NativePluginLoader;
use std::path::{Path, PathBuf};

fn hello_plugin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/libhello_plugin.so")
}

/// Load a library and close it, on a thread of its own: glibc keeps a library
/// loaded anyway while a thread that initialized its thread-locals is alive
fn load_and_close(library: &Path) {
    let library = library.to_path_buf();
    std::thread::spawn(move || {
        let plugin = NativePluginLoader::load(&library).unwrap();
        plugin.shutdown().unwrap();
    })
    .join()
    .unwrap();
}

fn is_loaded(library: &Path) -> bool {
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .contains(library.to_str().unwrap())
}

#[test]
#[ignore = "requires hello-plugin: cargo build --release -p hello-plugin"]
fn closed_plugin___its_threads_ended___library_stays_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let [first, second] = ["first.so", "second.so"].map(|name| dir.join(name));
    std::fs::copy(hello_plugin(), &first).unwrap();
    std::fs::copy(hello_plugin(), &second).unwrap();

    load_and_close(&first);
    // glibc unloads a library whose threads have ended when it closes another
    load_and_close(&second);

    assert!(is_loaded(&first));
}
