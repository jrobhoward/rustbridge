//! Synchronization primitives, swapped for loom's when model checking
//!
//! `RUSTFLAGS="--cfg rustbridge_loom" cargo test -p rustbridge-ffi --lib --release loom`
//! runs the loom models. The cfg is not loom's usual `loom`, because Tokio
//! has `cfg(loom)` code of its own that would then fail to build.

#[cfg(not(rustbridge_loom))]
pub(crate) use std::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering, fence,
};

#[cfg(rustbridge_loom)]
pub(crate) use loom::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering, fence,
};

#[cfg(not(any(rustbridge_loom, miri)))]
pub(crate) use parking_lot::Mutex;

/// std's `Mutex` with parking_lot's signature, for Miri: parking_lot's
/// futex call fails Miri's argument checks when the lock is contended
#[cfg(all(miri, not(rustbridge_loom)))]
#[derive(Debug, Default)]
pub(crate) struct Mutex<T>(std::sync::Mutex<T>);

#[cfg(all(miri, not(rustbridge_loom)))]
impl<T> Mutex<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, T> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// loom's `Mutex` with parking_lot's signature
#[cfg(rustbridge_loom)]
#[derive(Debug, Default)]
pub(crate) struct Mutex<T>(loom::sync::Mutex<T>);

#[cfg(rustbridge_loom)]
impl<T> Mutex<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(loom::sync::Mutex::new(value))
    }

    #[allow(clippy::unwrap_used)] // model checking only; a poisoned lock fails the model
    pub(crate) fn lock(&self) -> loom::sync::MutexGuard<'_, T> {
        self.0.lock().unwrap()
    }
}
