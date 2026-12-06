//! Limits how many requests a plugin handles at once (`max_concurrent_ops`)

use crate::registry::{READER_SHARDS, reader_shard_index};
use crate::sync::{AtomicUsize, Ordering};

/// Free permits on a cache line of their own
#[repr(align(128))]
#[derive(Default)]
struct Slot {
    free: AtomicUsize,
}

/// Permits spread over per-thread slots, so a request takes and returns one
/// without writing a cache line that other threads write
///
/// A single shared count, or Tokio's semaphore (which also takes a mutex on
/// every release), makes calls on several threads contend for one cache line.
///
/// Every permit is in exactly one place: a slot, the pool or a request in
/// progress, so no more than `max` requests are ever handled at once. A
/// request whose slot is empty takes a permit from the pool, a slot holding
/// too many gives some back, and a request takes from other slots before it
/// is refused.
pub(crate) struct RequestLimiter {
    pool: Slot,
    slots: Box<[Slot]>,
    /// Permits a slot gives back to the pool at a time, once it holds more
    /// than twice as many
    batch: usize,
}

/// Held while a request is handled; returns its permit when dropped
pub(crate) struct Permit<'a> {
    limiter: &'a RequestLimiter,
    slot: usize,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.limiter.release(self.slot);
    }
}

impl RequestLimiter {
    pub(crate) fn new(max: usize) -> Self {
        Self::with_slots(max, READER_SHARDS)
    }

    /// A limiter with `slots` slots (fewer keep loom models small)
    pub(crate) fn with_slots(max: usize, slots: usize) -> Self {
        let pool = Slot::default();
        pool.free.store(max, Ordering::Relaxed);
        Self {
            pool,
            slots: (0..slots).map(|_| Slot::default()).collect(),
            batch: (max / (2 * slots)).clamp(1, 16),
        }
    }

    /// Take a permit, or `None` if `max` requests are already being handled
    pub(crate) fn try_acquire(&self) -> Option<Permit<'_>> {
        self.try_acquire_on(reader_shard_index() % self.slots.len())
    }

    /// [`Self::try_acquire`], from a given slot
    pub(crate) fn try_acquire_on(&self, slot: usize) -> Option<Permit<'_>> {
        let own = &self.slots[slot];
        // From the pool one permit, not a batch: the rest of a batch would be
        // in neither the pool nor the slot until added to the slot, and a
        // request looking then would be refused with permits free
        let granted = take(&own.free, 1) == 1
            || take(&self.pool.free, 1) == 1
            // The pool is empty, so free permits can only be in other slots
            || self.slots.iter().any(|other| take(&other.free, 1) == 1);
        // Lazily: a Permit built and dropped on refusal would return a permit never taken
        granted.then(|| Permit {
            limiter: self,
            slot,
        })
    }

    fn release(&self, slot: usize) {
        let own = &self.slots[slot];
        let free = own.free.fetch_add(1, Ordering::Release) + 1;
        // Keep a slot from holding on to permits other threads may need
        if free > 2 * self.batch {
            let got = take(&own.free, self.batch);
            self.pool.free.fetch_add(got, Ordering::Release);
        }
    }
}

/// Take up to `n` permits from `free`, returning how many were taken
fn take(free: &AtomicUsize, n: usize) -> usize {
    let mut f = free.load(Ordering::Relaxed);
    while f > 0 {
        let got = f.min(n);
        match free.compare_exchange_weak(f, f - got, Ordering::Acquire, Ordering::Relaxed) {
            Ok(_) => return got,
            Err(now) => f = now,
        }
    }
    0
}

impl RequestLimiter {
    /// Permits not held by a request: in the pool and in every slot
    #[cfg(test)]
    pub(crate) fn free_permits(&self) -> usize {
        self.pool.free.load(Ordering::Relaxed)
            + self
                .slots
                .iter()
                .map(|s| s.free.load(Ordering::Relaxed))
                .sum::<usize>()
    }
}

#[cfg(test)]
#[path = "limiter/limiter_tests.rs"]
mod limiter_tests;

// Not under Miri, which would take too long and cannot write proptest's
// regression file, nor under loom, whose atomics work only inside a model
#[cfg(all(test, not(miri), not(rustbridge_loom)))]
#[path = "limiter/limiter_proptests.rs"]
mod limiter_proptests;

#[cfg(all(test, rustbridge_loom))]
#[path = "limiter/limiter_loom_tests.rs"]
mod limiter_loom_tests;
