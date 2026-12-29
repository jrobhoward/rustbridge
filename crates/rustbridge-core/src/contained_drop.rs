//! Dropping values whose `Drop` can panic

use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Drop a value, without unwinding if its `Drop` panics
///
/// Used for values of types that plugins and hosts choose, where a panic would unwind into a
/// host or abort it: plugins, and the payloads of caught panics, which can be of any type
/// (see [`std::panic::panic_any`]).
pub fn drop_contained<T>(value: T) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| drop(value))) {
        // Dropping the payload could panic as well, and so on. Leaking it ends that
        mem::forget(payload);
    }
}

#[cfg(test)]
#[path = "contained_drop/contained_drop_tests.rs"]
mod contained_drop_tests;
