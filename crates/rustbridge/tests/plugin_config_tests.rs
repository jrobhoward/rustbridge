//! The config a host passes to `plugin_init` must reach the plugin's
//! constructor and its shutdown, using the calls every host loader makes.

#![allow(non_snake_case)]

use rustbridge::ffi_exports::{plugin_call, plugin_free_buffer, plugin_init, plugin_shutdown};
use rustbridge::prelude::*;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

struct SizedPlugin {
    size: u64,
}

impl Default for SizedPlugin {
    fn default() -> Self {
        Self { size: 100 }
    }
}

impl PluginFactory for SizedPlugin {
    fn create_configured(config: &PluginConfig) -> PluginResult<Self> {
        let size = config
            .get("size")
            .ok_or_else(|| PluginError::ConfigError("size is required".to_string()))?;
        Ok(Self { size })
    }
}

#[async_trait]
impl Plugin for SizedPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        Ok(self.size.to_string().into_bytes())
    }

    async fn on_stop(&self, ctx: &PluginContext) -> PluginResult<()> {
        if ctx.config.get::<bool>("slow_stop").unwrap_or(false) {
            rustbridge::tokio::time::sleep(Duration::from_secs(30)).await;
        }
        Ok(())
    }
}

rustbridge_entry!(SizedPlugin::create);

/// The log callback is process-wide, so these tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

extern "C" fn log_callback(_: u8, _: *const c_char, message: *const u8, len: usize) {
    let message = unsafe { std::slice::from_raw_parts(message, len) };
    let message = String::from_utf8_lossy(message).into_owned();
    LOGGED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(message);
}

fn load(config: &str) -> *mut c_void {
    unsafe {
        plugin_init(
            plugin_create(),
            config.as_ptr(),
            config.len(),
            Some(log_callback),
        )
    }
}

fn size(handle: *mut c_void) -> String {
    unsafe {
        let mut buffer = plugin_call(handle, c"size".as_ptr(), std::ptr::null(), 0);
        let response = String::from_utf8_lossy(buffer.as_slice()).into_owned();
        plugin_free_buffer(&mut buffer);
        response
    }
}

#[test]
fn plugin_init___data_set___reaches_create_configured() {
    let _serial = serial();
    let handle = load(r#"{"data":{"size":7}}"#);

    assert!(size(handle).contains(r#""payload":7"#));
    unsafe { plugin_shutdown(handle) };
}

#[test]
fn plugin_init___empty_data___uses_default() {
    let _serial = serial();
    let handle = load(r#"{"data":{}}"#);

    assert!(size(handle).contains(r#""payload":100"#));
    unsafe { plugin_shutdown(handle) };
}

#[test]
fn plugin_init___no_config___uses_default() {
    let _serial = serial();
    let handle = load("");

    assert!(size(handle).contains(r#""payload":100"#));
    unsafe { plugin_shutdown(handle) };
}

#[test]
fn plugin_init___create_configured_fails___returns_null_and_logs_error() {
    let _serial = serial();
    let handle = load(r#"{"data":{"other":1}}"#);

    assert!(handle.is_null());
    let logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(logged.iter().any(|m| m.contains("size is required")));
}

#[test]
fn plugin_shutdown___on_stop_exceeds_configured_timeout___returns_early() {
    let _serial = serial();
    let handle = load(r#"{"data":{"size":7,"slow_stop":true},"shutdown_timeout_ms":50}"#);
    let start = Instant::now();

    let stopped = unsafe { plugin_shutdown(handle) };

    assert!(stopped);
    assert!(start.elapsed() < Duration::from_secs(4));
}
