//! rustbridge-runtime - Tokio async runtime integration
//!
//! This crate provides:
//! - [`AsyncRuntime`] for managing the Tokio runtime
//! - [`AsyncBridge`] for bridging sync FFI calls to async handlers
//! - Graceful shutdown support with broadcast signals
//!
//! # Stability
//!
//! This crate is an implementation detail of `rustbridge`. Plugin authors should
//! depend on the [`rustbridge`](https://docs.rs/rustbridge) crate. Items here that it
//! does not re-export can change in any release.

mod bridge;
mod caller;
mod runtime;
mod shutdown;

pub use bridge::AsyncBridge;
pub use runtime::{AsyncRuntime, RuntimeConfig};
pub use shutdown::{ShutdownHandle, ShutdownSignal};

/// Whether the current thread is one of a plugin runtime's own threads (a
/// worker or blocking thread), in this copy of the library
#[doc(hidden)]
pub fn on_runtime_thread() -> bool {
    caller::on_runtime_thread()
}
