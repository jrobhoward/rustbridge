//! Bridge between sync FFI calls and async handlers

use crate::{AsyncRuntime, ShutdownSignal};
use rustbridge_core::{PluginError, PluginResult};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Bridge for executing async operations from sync FFI context
#[derive(Debug)]
pub struct AsyncBridge {
    runtime: Arc<AsyncRuntime>,
    request_counter: AtomicU64,
}

impl AsyncBridge {
    /// Create a new async bridge
    pub fn new(runtime: Arc<AsyncRuntime>) -> Self {
        Self {
            runtime,
            request_counter: AtomicU64::new(0),
        }
    }

    /// Get the next request ID
    pub fn next_request_id(&self) -> u64 {
        self.request_counter.fetch_add(1, Ordering::SeqCst)
    }

    /// Execute an async operation synchronously (blocking)
    ///
    /// This is the primary method for handling sync FFI calls.
    pub fn call_sync<F, T>(&self, future: F) -> PluginResult<T>
    where
        F: Future<Output = PluginResult<T>>,
    {
        if self.runtime.is_shutting_down() {
            return Err(PluginError::RuntimeError(
                "Runtime is shutting down".to_string(),
            ));
        }
        self.runtime.run_on_caller(future)
    }

    /// Execute an async operation with timeout
    pub fn call_sync_timeout<F, T>(
        &self,
        future: F,
        timeout: std::time::Duration,
    ) -> PluginResult<T>
    where
        F: Future<Output = PluginResult<T>>,
    {
        self.runtime.run_on_caller(async move {
            match tokio::time::timeout(timeout, future).await {
                Ok(result) => result,
                Err(_) => Err(PluginError::Timeout),
            }
        })
    }

    /// Spawn an async task and return a handle
    pub fn spawn<F, T>(&self, future: F) -> tokio::task::JoinHandle<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.runtime.spawn(future)
    }

    /// Get a shutdown signal
    pub fn shutdown_signal(&self) -> ShutdownSignal {
        self.runtime.shutdown_signal()
    }

    /// Check if the runtime is shutting down
    pub fn is_shutting_down(&self) -> bool {
        self.runtime.is_shutting_down()
    }
}

#[cfg(test)]
#[path = "bridge/bridge_tests.rs"]
mod bridge_tests;
