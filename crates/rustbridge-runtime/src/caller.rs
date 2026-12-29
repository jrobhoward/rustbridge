//! Run a future to completion on the calling thread, inside a runtime's context

use std::cell::Cell;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

/// Wakes the calling thread when the future it waits on can make progress
struct Notify {
    thread: Thread,
    notified: AtomicBool,
}

impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.notified.swap(true, Ordering::Release) {
            self.thread.unpark();
        }
    }
}

struct Caller {
    notify: Arc<Notify>,
    waker: Waker,
    /// How many `run` calls are in progress on this thread
    depth: Cell<usize>,
}

thread_local! {
    /// The runtime that this thread belongs to (as a worker or blocking thread)
    static RUNTIME: Cell<Option<RuntimeId>> = const { Cell::new(None) };

    static CALLER: Caller = {
        let notify = Arc::new(Notify {
            thread: std::thread::current(),
            notified: AtomicBool::new(false),
        });
        Caller {
            waker: Waker::from(notify.clone()),
            notify,
            depth: Cell::new(0),
        }
    };
}

/// Identifies a runtime. Tokio's own ID also matches a thread that has only
/// entered the runtime's context, as [`run`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeId(u64);

impl RuntimeId {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Mark the current thread as one of a runtime's own threads
pub(crate) fn mark_runtime_thread(runtime: RuntimeId) {
    RUNTIME.with(|r| r.set(Some(runtime)));
}

/// The runtime that the current thread belongs to, if any
pub(crate) fn runtime_of_this_thread() -> Option<RuntimeId> {
    RUNTIME.with(Cell::get)
}

/// Whether the current thread is one of a runtime's own threads
pub(crate) fn on_runtime_thread() -> bool {
    runtime_of_this_thread().is_some()
}

/// Run `future` to completion on this thread, inside `handle`'s context
///
/// Not for a runtime's own threads: parking a worker could stall the futures
/// it should run. Callers there use `block_in_place` around Tokio's `block_on`.
///
/// Tokio's `Runtime::block_on` does the same, but on a multi-thread runtime
/// it also takes a mutex for a new random seed and sets the current runtime
/// twice, on every call: calls on several threads contend for both. Entering
/// the context once keeps `tokio::spawn`, timers and I/O working in the future.
pub(crate) fn run<F: Future>(handle: &tokio::runtime::Handle, future: F) -> F::Output {
    let _context = handle.enter();
    let mut future = pin!(future);
    CALLER.with(|caller| {
        caller.depth.set(caller.depth.get() + 1);
        // Restores the depth even if the future panics
        let _depth = DepthGuard(caller);
        let mut cx = Context::from_waker(&caller.waker);
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                break output;
            }
            while !caller.notify.notified.swap(false, Ordering::Acquire) {
                std::thread::park();
            }
        }
    })
}

/// Leaves one level of [`run`] when dropped
struct DepthGuard<'a>(&'a Caller);

impl Drop for DepthGuard<'_> {
    fn drop(&mut self) {
        let depth = self.0.depth.get() - 1;
        self.0.depth.set(depth);
        if depth > 0 {
            // A run nested in another future's poll shares this thread's
            // waker, and may have taken a wake meant for the outer future
            self.0.notify.notified.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
#[path = "caller/caller_tests.rs"]
mod caller_tests;
