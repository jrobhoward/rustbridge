//! rustbridge-ffi - C ABI exports and FFI buffer management
//!
//! This crate provides the FFI boundary layer:
//! - [`FfiBuffer`] for passing data across FFI
//! - [`PluginHandle`] for managing plugin instances
//! - C ABI exported functions (plugin_init, plugin_call, etc.)
//!
//! # FFI Functions
//!
//! The following functions are exported with C linkage:
//!
//! - `plugin_init` - Initialize a plugin instance
//! - `plugin_call` - Make a synchronous request to the plugin
//! - `plugin_free_buffer` - Free a buffer returned by plugin_call
//! - `plugin_shutdown` - Shutdown a plugin instance
//! - `plugin_set_log_level` - Set the log level for a plugin
//!
//! # Stability
//!
//! This crate is an implementation detail of `rustbridge`. Plugin authors should
//! depend on the [`rustbridge`](https://docs.rs/rustbridge) crate. Items here that it
//! does not re-export can change in any release.

#![cfg_attr(not(test), warn(clippy::undocumented_unsafe_blocks))]

mod binary_types;
mod buffer;
mod exports;
mod handle;
mod handler_table;
mod limiter;
mod panic_guard;
mod pin;
mod probes;
mod registry;
mod sync;

pub use binary_types::{RbBytes, RbResponse, RbString};
pub use buffer::FfiBuffer;
pub use handle::PluginHandle;
#[doc(hidden)]
pub use handle::PluginHandleManager;

// Re-export FFI functions for use by plugins
pub use exports::{
    BinaryMessageHandler, plugin_call, plugin_call_raw, plugin_free_buffer,
    plugin_get_rejected_count, plugin_get_state, plugin_init, plugin_set_log_level,
    plugin_shutdown, rb_response_free, register_binary_handler,
};

// Part of the signature of `plugin_init`
pub use rustbridge_logging::LogCallback;
