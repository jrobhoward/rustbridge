//! loom models of the binary handler table: every interleaving of a few
//! threads, with C11 memory ordering. Run with:
//!
//! ```bash
//! RUSTFLAGS="--cfg rustbridge_loom" cargo test -p rustbridge-ffi --lib --release handler_table_loom
//! ```
//!
//! A call that can see a table before it is complete, or after it was freed,
//! fails the model (see `Table::alive`). Each model also checks that no table
//! is left once every claim has been dropped.
#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use super::*;
use loom::sync::Arc;
use loom::thread;

const FIRST: BinaryMessageHandler = |_, _| Ok(vec![1]);
const SECOND: BinaryMessageHandler = |_, _| Ok(vec![2]);

fn model(f: impl Fn(&'static BinaryHandlers) + Sync + Send + 'static) {
    let mut builder = loom::model::Builder::new();
    if builder.preemption_bound.is_none() {
        builder.preemption_bound = Some(3);
    }
    builder.check(move || {
        // Leaked, because claims borrow it as they do the process's handlers
        let handlers: &'static BinaryHandlers = Box::leak(Box::new(BinaryHandlers::new()));

        f(handlers);

        assert!(handlers.current.load(Ordering::Acquire).is_null());
        assert!(handlers.writer.lock().retired.is_empty());
    });
}

/// Calls share the claim of their instance's `PluginHandle`, which the last of them can drop
#[test]
fn handler_table_loom___call_while_handler_is_replaced___finds_a_handler() {
    model(|handlers| {
        let claim = Arc::new(handlers.claim());
        handlers.register(1, FIRST);
        let call = {
            let claim = claim.clone();
            thread::spawn(move || claim.get(1).is_some() && claim.get(1).is_some())
        };

        handlers.register(1, SECOND);
        drop(claim);

        assert!(call.join().unwrap());
    });
}

#[test]
fn handler_table_loom___last_claim_dropped_while_another_starts___new_claim_keeps_its_handler() {
    model(|handlers| {
        let claim = handlers.claim();
        handlers.register(1, FIRST);
        let starting = thread::spawn(move || {
            let claim = handlers.claim();
            handlers.register(1, FIRST);
            claim.get(1).is_some()
        });

        drop(claim);

        assert!(starting.join().unwrap());
    });
}

#[test]
fn handler_table_loom___two_threads_register___each_finds_its_own_handler() {
    model(|handlers| {
        let threads: Vec<_> = (0..2)
            .map(|id| {
                thread::spawn(move || {
                    let claim = handlers.claim();
                    handlers.register(id, FIRST);
                    claim.get(id).is_some()
                })
            })
            .collect();

        let found = threads.into_iter().all(|t| t.join().unwrap());

        assert!(found);
    });
}
