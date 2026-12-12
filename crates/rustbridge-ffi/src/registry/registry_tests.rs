#![allow(non_snake_case)]

use super::*;
use std::sync::atomic::{AtomicBool as StdAtomicBool, AtomicUsize as StdAtomicUsize};

/// A value that counts how many times it is dropped
struct Counted(Arc<StdAtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn counted() -> (Arc<Counted>, Arc<StdAtomicUsize>) {
    let drops = Arc::new(StdAtomicUsize::new(0));
    (Arc::new(Counted(drops.clone())), drops)
}

fn drops(counter: &StdAtomicUsize) -> usize {
    counter.load(std::sync::atomic::Ordering::SeqCst)
}

/// Fewer iterations under Miri, which is slow
const ITERATIONS: usize = if cfg!(miri) { 8 } else { 2_000 };

#[test]
fn Registry___insert_then_lookup___finds_value() {
    let registry = Registry::new();

    let id = registry.insert(Arc::new(5));

    assert_eq!(registry.lookup(id).map(|v| *v), Some(5));
    assert!(registry.lookup(id + 1).is_none());
}

#[test]
fn Registry___remove_without_lookups___frees_at_once() {
    let registry = Registry::new();
    let (value, counter) = counted();
    let id = registry.insert(value);

    drop(registry.remove(id));

    assert_eq!(drops(&counter), 1);
    assert_eq!(registry.retired_count(), 0);
}

#[test]
fn Registry___remove_during_lookup___frees_when_lookup_ends() {
    let registry = Registry::new();
    let (value, counter) = counted();
    let id = registry.insert(value);
    let lookup = registry.lookup(id).unwrap();

    drop(registry.remove(id));
    let dropped_during = drops(&counter);
    let retired_during = registry.retired_count();
    drop(lookup);

    assert_eq!(dropped_during, 0);
    assert_eq!(retired_during, 1);
    assert_eq!(drops(&counter), 1);
    assert_eq!(registry.retired_count(), 0);
}

#[test]
fn Registry___failed_lookup___leaves_shard_idle() {
    let registry = Registry::new();
    let (value, counter) = counted();
    let id = registry.insert(value);
    assert!(registry.lookup(id + 1).is_none());

    drop(registry.remove(id));

    assert_eq!(drops(&counter), 1);
}

#[test]
fn Registry___drop___frees_every_value() {
    let registry = Registry::new();
    let (a, a_drops) = counted();
    let (b, b_drops) = counted();
    registry.insert(a);
    let b_id = registry.insert(b);
    let lookup_kept = registry.remove(b_id);

    drop(registry);
    drop(lookup_kept);

    assert_eq!(drops(&a_drops), 1);
    assert_eq!(drops(&b_drops), 1);
}

#[test]
fn Registry___concurrent_inserts___finds_every_value() {
    let registry = Arc::new(Registry::new());

    let ids: Vec<u64> = (0..4)
        .map(|i| {
            let registry = registry.clone();
            std::thread::spawn(move || registry.insert(Arc::new(i)))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect();

    assert!(ids.iter().all(|&id| registry.lookup(id).is_some()));
}

/// Readers on their own shards and on a shared one, while values are added
/// and removed: every removed value is freed exactly once, and the readers'
/// value stays readable throughout
fn churn(shards: usize, readers: usize) {
    let registry = Arc::new(Registry::with_shards(shards));
    let stable = registry.insert(Arc::new(7u64));
    let stop = Arc::new(StdAtomicBool::new(false));
    let started = Arc::new(std::sync::Barrier::new(readers + 1));
    let threads: Vec<_> = (0..readers)
        .map(|r| {
            let (registry, stop, started) = (registry.clone(), stop.clone(), started.clone());
            std::thread::spawn(move || {
                let mut found = 0usize;
                loop {
                    let value = registry
                        .lookup_on(r % shards, stable)
                        .expect("stable value");
                    assert_eq!(*value, 7);
                    drop(value);
                    if found == 0 {
                        started.wait();
                    }
                    found += 1;
                    if stop.load(std::sync::atomic::Ordering::Relaxed) {
                        break found;
                    }
                    std::thread::yield_now();
                }
            })
        })
        .collect();
    // Churn only once every reader is looking values up
    started.wait();

    let mut counters = Vec::new();
    let churn_registry: Registry<Counted> = Registry::with_shards(shards);
    for _ in 0..ITERATIONS {
        let (value, counter) = counted();
        let id = registry.insert(Arc::new(0));
        let churn_id = churn_registry.insert(value);
        drop(registry.remove(id));
        drop(churn_registry.remove(churn_id));
        counters.push(counter);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let lookups: usize = threads.into_iter().map(|t| t.join().unwrap()).sum();

    assert!(lookups > 0);
    assert_eq!(registry.retired_count(), 0);
    assert!(counters.iter().all(|c| drops(c) == 1));
}

#[test]
fn Registry___churn_with_reader_per_shard___frees_every_removed_value() {
    churn(4, 3);
}

#[test]
fn Registry___churn_with_shared_shard___frees_every_removed_value() {
    churn(1, 3);
}

#[test]
fn Registry___lookups_during_churn_of_same_registry___free_every_removed_value() {
    let registry = Arc::new(Registry::with_shards(2));
    let stop = Arc::new(StdAtomicBool::new(false));
    let reader = {
        let (registry, stop) = (registry.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut id = 1;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // Values come and go, so most lookups miss; the hits must be intact
                if let Some(value) = registry.lookup_on(0, id) {
                    let counted: &Counted = &value;
                    assert!(drops(&counted.0) == 0);
                }
                id = id % (ITERATIONS as u64) + 1;
            }
        })
    };

    let mut counters = Vec::new();
    for _ in 0..ITERATIONS {
        let (value, counter) = counted();
        let id = registry.insert(value);
        drop(registry.remove(id));
        counters.push(counter);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    reader.join().unwrap();

    assert_eq!(registry.retired_count(), 0);
    assert!(counters.iter().all(|c| drops(c) == 1));
}
