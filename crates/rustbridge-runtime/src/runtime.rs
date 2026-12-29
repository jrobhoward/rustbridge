//! Tokio runtime management

use crate::caller::RuntimeId;
use crate::shutdown::{ShutdownHandle, ShutdownSignal};
use rustbridge_core::{PluginError, PluginResult};
use std::mem::ManuallyDrop;
use tokio::runtime::{Builder, Runtime};

/// Configuration for the async runtime
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RuntimeConfig {
    /// Number of worker threads (None = number of CPU cores)
    pub worker_threads: Option<usize>,
    /// Name prefix for worker threads
    pub thread_name: String,
    /// Enable I/O driver
    pub enable_io: bool,
    /// Enable time driver
    pub enable_time: bool,
    /// Maximum blocking threads
    pub max_blocking_threads: usize,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            worker_threads: None,
            thread_name: "rustbridge-worker".to_string(),
            enable_io: true,
            enable_time: true,
            max_blocking_threads: 512,
        }
    }
}

impl RuntimeConfig {
    /// Create a new runtime configuration
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the number of worker threads
    pub fn with_worker_threads(mut self, threads: usize) -> Self {
        self.worker_threads = Some(threads);
        self
    }

    /// Set the thread name prefix
    pub fn with_thread_name(mut self, name: impl Into<String>) -> Self {
        self.thread_name = name.into();
        self
    }
}

/// Manages the Tokio async runtime for a plugin
#[derive(Debug)]
pub struct AsyncRuntime {
    runtime: ManuallyDrop<Runtime>,
    id: RuntimeId,
    shutdown_handle: ShutdownHandle,
    config: RuntimeConfig,
}

impl AsyncRuntime {
    /// Create a new async runtime with the given configuration
    pub fn new(config: RuntimeConfig) -> PluginResult<Self> {
        let id = RuntimeId::new();
        let mut builder = Builder::new_multi_thread();

        if let Some(threads) = config.worker_threads {
            builder.worker_threads(threads);
        }

        builder
            .thread_name(&config.thread_name)
            .max_blocking_threads(config.max_blocking_threads)
            .on_thread_start(move || crate::caller::mark_runtime_thread(id));

        if config.enable_io {
            builder.enable_io();
        }

        if config.enable_time {
            builder.enable_time();
        }

        let runtime = builder
            .build()
            .map_err(|e| PluginError::RuntimeError(format!("Failed to create runtime: {}", e)))?;

        Ok(Self {
            runtime: ManuallyDrop::new(runtime),
            id,
            shutdown_handle: ShutdownHandle::new(),
            config,
        })
    }

    /// Create a runtime with default configuration
    pub fn with_defaults() -> PluginResult<Self> {
        Self::new(RuntimeConfig::default())
    }

    /// Get the runtime configuration
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    /// Get a shutdown signal that can be used to detect shutdown
    pub fn shutdown_signal(&self) -> ShutdownSignal {
        self.shutdown_handle.signal()
    }

    /// Block on a future from a sync context
    ///
    /// This is the primary method for bridging sync FFI calls to async handlers.
    pub fn block_on<F>(&self, future: F) -> F::Output
    where
        F: std::future::Future,
    {
        self.runtime.block_on(future)
    }

    /// Run a future to completion on this thread, with less contention
    /// between threads than [`Self::block_on`] (see [`crate::caller::run`])
    pub(crate) fn run_on_caller<F>(&self, future: F) -> F::Output
    where
        F: std::future::Future,
    {
        if crate::caller::on_runtime_thread() {
            // Tokio's `block_on` panics on a runtime's own thread. `block_in_place`
            // moves the thread's other tasks elsewhere while this one waits. The
            // runtime is multi-threaded, so it does not panic either.
            return tokio::task::block_in_place(|| self.runtime.block_on(future));
        }
        crate::caller::run(self.runtime.handle(), future)
    }

    /// Spawn a task on the runtime
    pub fn spawn<F>(&self, future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.runtime.spawn(future)
    }

    /// Spawn a blocking task
    pub fn spawn_blocking<F, R>(&self, func: F) -> tokio::task::JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        self.runtime.spawn_blocking(func)
    }

    /// Initiate graceful shutdown
    ///
    /// This signals all tasks to stop. The runtime will complete shutdown
    /// when dropped. We don't unconditionally sleep for the timeout since
    /// most plugins have no long-running background tasks.
    pub fn shutdown(&self, _timeout: std::time::Duration) -> PluginResult<()> {
        tracing::info!("Initiating runtime shutdown");

        // Signal shutdown to all tasks
        self.shutdown_handle.trigger();

        // Give tasks a brief moment to notice the shutdown signal
        // This is enough for cooperative tasks to start cleanup
        self.run_on_caller(async {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        });

        tracing::info!("Runtime shutdown complete");
        Ok(())
    }

    /// Check if shutdown has been triggered
    pub fn is_shutting_down(&self) -> bool {
        self.shutdown_handle.is_triggered()
    }
}

impl Drop for AsyncRuntime {
    fn drop(&mut self) {
        // Ensure shutdown is triggered when runtime is dropped
        self.shutdown_handle.trigger();

        // SAFETY: self.runtime is not used after this
        let runtime = unsafe { ManuallyDrop::take(&mut self.runtime) };
        // Dropping a runtime waits for its threads, which Tokio refuses with a panic on a
        // runtime's own thread. This is one if its call was the last to use a plugin that has
        // been shut down.
        match crate::caller::runtime_of_this_thread() {
            None => drop(runtime),
            // It would wait for this thread
            Some(id) if id == self.id => runtime.shutdown_background(),
            Some(_) => tokio::task::block_in_place(|| drop(runtime)),
        }
    }
}

#[cfg(test)]
#[path = "runtime/runtime_tests.rs"]
mod runtime_tests;
