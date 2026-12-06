//! loom models of the limiter. Run with:
//!
//! ```bash
//! RUSTFLAGS="--cfg rustbridge_loom" cargo test -p rustbridge-ffi --lib --release limiter_loom
//! ```
//!
//! Each checks that no more than `max` permits are held at once, and that
//! every permit is back once the threads finish.
#![allow(non_snake_case)]

use super::*;
use loom::thread;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize as StdAtomicUsize;

fn model(f: impl Fn() + Sync + Send + 'static) {
    let mut builder = loom::model::Builder::new();
    if builder.preemption_bound.is_none() {
        builder.preemption_bound = Some(3);
    }
    builder.check(f);
}

/// A thread's work: from `slot`, `rounds` times take up to `hold` permits
/// at once, then return them
#[derive(Clone, Copy)]
struct Work {
    slot: usize,
    rounds: usize,
    hold: usize,
}

fn worker(limiter: &RequestLimiter, held: &StdAtomicUsize, max: usize, work: Work) {
    for _ in 0..work.rounds {
        let permits: Vec<_> = (0..work.hold)
            .filter_map(|_| limiter.try_acquire_on(work.slot))
            .collect();
        let now =
            held.fetch_add(permits.len(), std::sync::atomic::Ordering::SeqCst) + permits.len();
        assert!(now <= max, "{now} permits held, max {max}");
        held.fetch_sub(permits.len(), std::sync::atomic::Ordering::SeqCst);
        drop(permits);
    }
}

fn one_at_a_time(slot: usize, rounds: usize) -> Work {
    Work {
        slot,
        rounds,
        hold: 1,
    }
}

fn run(max: usize, slots: usize, threads: &[Work]) {
    let max_held = max;
    let threads = threads.to_vec();
    model(move || {
        let limiter = Arc::new(RequestLimiter::with_slots(max, slots));
        let held = Arc::new(StdAtomicUsize::new(0));
        let handles: Vec<_> = threads
            .iter()
            .map(|&work| {
                let (limiter, held) = (limiter.clone(), held.clone());
                thread::spawn(move || worker(&limiter, &held, max_held, work))
            })
            .collect();
        handles.into_iter().for_each(|h| h.join().unwrap());

        assert_eq!(limiter.free_permits(), max);
    });
}

#[test]
fn limiter_loom___one_permit_two_slots___never_exceeded_and_all_returned() {
    run(1, 2, &[one_at_a_time(0, 2), one_at_a_time(1, 1)]);
}

#[test]
fn limiter_loom___two_permits_shared_slot___never_exceeded_and_all_returned() {
    run(
        2,
        1,
        &[
            one_at_a_time(0, 1),
            one_at_a_time(0, 1),
            one_at_a_time(0, 1),
        ],
    );
}

#[test]
fn limiter_loom___permits_moving_between_slots___never_exceeded_and_all_returned() {
    run(3, 2, &[one_at_a_time(0, 2), one_at_a_time(1, 2)]);
}

#[test]
fn limiter_loom___slot_giving_permits_back_while_another_steals___never_exceeded_and_all_returned()
{
    // batch is 1, so returning all 3 permits to one slot gives one back to
    // the pool, while the other thread takes from the pool or that slot
    run(
        3,
        2,
        &[
            Work {
                slot: 0,
                rounds: 1,
                hold: 3,
            },
            one_at_a_time(1, 1),
        ],
    );
}

/// Each `(slot, rounds)` thread takes and returns one permit `rounds` times,
/// and fails the model if it is refused: no thread holds more than one
/// permit and there are at least as many permits as threads, so one is
/// always free when a thread asks
fn run_never_refused(max: usize, slots: usize, threads: &[(usize, usize)]) {
    assert!(threads.len() <= max);
    let threads = threads.to_vec();
    model(move || {
        let limiter = Arc::new(RequestLimiter::with_slots(max, slots));
        let handles: Vec<_> = threads
            .iter()
            .map(|&(slot, rounds)| {
                let limiter = limiter.clone();
                thread::spawn(move || {
                    for _ in 0..rounds {
                        assert!(
                            limiter.try_acquire_on(slot).is_some(),
                            "refused with a permit free"
                        );
                    }
                })
            })
            .collect();
        handles.into_iter().for_each(|h| h.join().unwrap());
    });
}

#[test]
fn limiter_loom___permit_per_thread_on_own_slots___never_refused() {
    run_never_refused(3, 3, &[(0, 2), (1, 2), (2, 2)]);
}

#[test]
fn limiter_loom___empty_slot_with_batch_of_two___never_refused() {
    // max 4 with one slot makes a batch 2: refilling a batch at a time left
    // a permit in neither the pool nor the slot, and a third thread refused
    run_never_refused(4, 1, &[(0, 1), (0, 1), (0, 1)]);
}
