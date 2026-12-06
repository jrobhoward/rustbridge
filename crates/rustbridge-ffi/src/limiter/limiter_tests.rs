#![allow(non_snake_case)]

use super::*;
use std::sync::Arc;

fn acquire_all(limiter: &RequestLimiter, n: usize) -> Vec<Permit<'_>> {
    (0..n).map_while(|_| limiter.try_acquire()).collect()
}

#[test]
fn RequestLimiter___at_max___refuses_until_a_permit_is_released() {
    let limiter = RequestLimiter::new(5);
    let mut held = acquire_all(&limiter, 5);

    let refused = limiter.try_acquire().is_none();
    held.pop();
    let after_release = limiter.try_acquire();

    assert_eq!(held.len(), 4);
    assert!(refused);
    assert!(after_release.is_some());
}

#[test]
fn RequestLimiter___refusals___do_not_free_permits() {
    let limiter = RequestLimiter::new(1);
    let _held = limiter.try_acquire();

    let refusals = (0..3).filter(|_| limiter.try_acquire().is_none()).count();

    assert_eq!(refusals, 3);
}

#[test]
fn RequestLimiter___permits_left_in_another_threads_slot___are_still_granted() {
    let limiter = Arc::new(RequestLimiter::new(1000));
    let other = limiter.clone();
    std::thread::spawn(move || drop(acquire_all(&other, 40)))
        .join()
        .unwrap();

    let held = acquire_all(&limiter, 1001);

    assert_eq!(held.len(), 1000);
}

#[test]
fn RequestLimiter___many_threads___never_exceed_max() {
    let max = 6;
    let limiter = Arc::new(RequestLimiter::new(max));
    let in_use = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    let threads: Vec<_> = (0..12)
        .map(|_| {
            let (limiter, in_use, peak) = (limiter.clone(), in_use.clone(), peak.clone());
            std::thread::spawn(move || {
                let mut granted = 0;
                // Miri runs threads one step at a time, so fewer rounds still interleave
                for _ in 0..if cfg!(miri) { 100 } else { 20_000 } {
                    if let Some(permit) = limiter.try_acquire() {
                        let now = in_use.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        in_use.fetch_sub(1, Ordering::SeqCst);
                        drop(permit);
                        granted += 1;
                    }
                }
                granted
            })
        })
        .collect();
    let granted: usize = threads.into_iter().map(|t| t.join().unwrap()).sum();

    assert!(peak.load(Ordering::SeqCst) <= max);
    assert!(granted > 0);
    assert_eq!(limiter.free_permits(), max);
    assert_eq!(acquire_all(&limiter, max + 1).len(), max);
}
