//! rustbridge-logging - Tracing to FFI callback bridge
//!
//! This crate provides:
//! - [`init_logging`] to forward `tracing` events to the FFI callback
//! - [`LogCallback`] type for the FFI log callback function
//! - [`set_log_level`] for dynamic log level filtering
//!
//! # Stability
//!
//! This crate is an implementation detail of `rustbridge`. Plugin authors should
//! depend on the [`rustbridge`](https://docs.rs/rustbridge) crate. Items here that it
//! does not re-export can change in any release.

mod callback;
mod layer;
mod reload;

pub use callback::{CallbackRegistration, LogCallback, LogCallbackManager};
pub use layer::init_logging;
pub use reload::set_log_level;
