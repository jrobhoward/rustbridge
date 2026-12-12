//! Property test of the limiter on one thread, against a plain count
//!
//! With one thread nothing moves between the checks of `try_acquire`, so a
//! request must be granted exactly when fewer than `max` are held, and every
//! permit must be either free or held after each step.

#![allow(non_snake_case)]

use super::*;
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    /// Take a permit from this slot (modulo the slot count)
    Acquire(usize),
    /// Release the held permit at this index (modulo the number held), if any
    Release(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        any::<usize>().prop_map(Op::Acquire),
        any::<usize>().prop_map(Op::Release),
    ]
}

/// A slot count, and a `max` that is 1, below the slot count, at a batch
/// boundary (where `max / (2 * slots)` changes) or anything up to 300
fn limits() -> impl Strategy<Value = (usize, usize)> {
    (1usize..=8).prop_flat_map(|slots| {
        let boundary = (1usize..=17).prop_map(move |k| 2 * slots * k);
        let max = prop_oneof![
            Just(1),
            1..=slots,
            boundary.clone(),
            boundary.prop_map(|m| m - 1),
            1usize..=300
        ];
        (Just(slots), max)
    })
}

proptest! {
    #[test]
    fn RequestLimiter___any_acquires_and_releases_on_one_thread___match_a_plain_count(
        (slots, max) in limits(),
        ops in prop::collection::vec(op(), 0..400),
    ) {
        let limiter = RequestLimiter::with_slots(max, slots);
        let mut held: Vec<Permit<'_>> = Vec::new();

        for op in ops {
            match op {
                Op::Acquire(slot) => {
                    let below_max = held.len() < max;
                    let permit = limiter.try_acquire_on(slot % slots);
                    prop_assert_eq!(permit.is_some(), below_max, "held {} of {}", held.len(), max);
                    held.extend(permit);
                }
                Op::Release(index) => {
                    if !held.is_empty() {
                        let index = index % held.len();
                        drop(held.swap_remove(index));
                    }
                }
            }
            prop_assert_eq!(limiter.free_permits() + held.len(), max);
        }

        held.clear();
        prop_assert_eq!(limiter.free_permits(), max);
    }
}
