//! loom models of the registry: every interleaving of a few threads, with
//! C11 memory ordering. Run with:
//!
//! ```bash
//! RUSTFLAGS="--cfg rustbridge_loom" cargo test -p rustbridge-ffi --lib --release registry_loom
//! ```
//!
//! A reader that can still see a freed table fails the model (see
//! `Table::read`). Each model also checks that, once every thread has
//! finished, no replaced table is left waiting and every removed value was
//! dropped once.
#![allow(non_snake_case)]

use super::*;
use loom::thread;
use std::sync::atomic::AtomicUsize as StdAtomicUsize;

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

fn model(f: impl Fn() + Sync + Send + 'static) {
    let mut builder = loom::model::Builder::new();
    if builder.preemption_bound.is_none() {
        builder.preemption_bound = Some(3);
    }
    builder.check(f);
}

#[test]
fn registry_loom___lookup_during_remove___never_sees_freed_table() {
    model(|| {
        let registry = Arc::new(Registry::with_shards(2));
        let (value, drops) = counted();
        let id = registry.insert(value);
        let reader = {
            let registry = registry.clone();
            thread::spawn(move || {
                if let Some(v) = registry.lookup_on(0, id) {
                    assert_eq!(v.0.load(std::sync::atomic::Ordering::SeqCst), 0);
                }
            })
        };

        drop(registry.remove(id));
        reader.join().unwrap();

        assert_eq!(registry.retired_count(), 0);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    });
}

#[test]
fn registry_loom___two_readers_one_shard_during_remove___free_once_done() {
    model(|| {
        let registry = Arc::new(Registry::with_shards(1));
        let (value, drops) = counted();
        let id = registry.insert(value);
        let readers: Vec<_> = (0..2)
            .map(|_| {
                let registry = registry.clone();
                thread::spawn(move || drop(registry.lookup_on(0, id)))
            })
            .collect();

        drop(registry.remove(id));
        readers.into_iter().for_each(|r| r.join().unwrap());

        assert_eq!(registry.retired_count(), 0);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    });
}

#[test]
fn registry_loom___readers_on_two_shards_during_insert_and_remove___free_once_done() {
    model(|| {
        let registry = Arc::new(Registry::with_shards(2));
        let (value, drops) = counted();
        let id = registry.insert(value);
        let readers: Vec<_> = (0..2)
            .map(|shard| {
                let registry = registry.clone();
                thread::spawn(move || drop(registry.lookup_on(shard, id)))
            })
            .collect();

        let (other, other_drops) = counted();
        let other_id = registry.insert(other);
        drop(registry.remove(id));
        readers.into_iter().for_each(|r| r.join().unwrap());

        assert_eq!(registry.retired_count(), 0);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
        drop(registry.remove(other_id));
        assert_eq!(other_drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    });
}

#[test]
fn registry_loom___writers_on_two_threads_during_lookup___free_once_done() {
    model(|| {
        let registry = Arc::new(Registry::with_shards(2));
        let (a, a_drops) = counted();
        let (b, b_drops) = counted();
        let a_id = registry.insert(a);
        let b_id = registry.insert(b);
        let writer = {
            let registry = registry.clone();
            thread::spawn(move || drop(registry.remove(b_id)))
        };
        let reader = {
            let registry = registry.clone();
            thread::spawn(move || drop(registry.lookup_on(1, a_id)))
        };

        drop(registry.remove(a_id));
        writer.join().unwrap();
        reader.join().unwrap();

        assert_eq!(registry.retired_count(), 0);
        assert_eq!(a_drops.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(b_drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    });
}
