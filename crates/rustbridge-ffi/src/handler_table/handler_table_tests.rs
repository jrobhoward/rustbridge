//! Tests for the binary handler table

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use super::*;

const FIRST: BinaryMessageHandler = |_, _| Ok(vec![1]);
const SECOND: BinaryMessageHandler = |_, _| Ok(vec![2]);

fn ids(table: &Entries) -> Vec<u32> {
    table.iter().map(|&(id, _)| id).collect()
}

#[test]
fn with_handler___new_id___keeps_table_sorted() {
    let handler = FIRST;
    let table = vec![(1, handler), (3, handler)];

    let updated = with_handler(&table, 2, handler).unwrap();

    assert_eq!(ids(&updated), [1, 2, 3]);
}

#[test]
fn with_handler___same_handler_again___returns_none() {
    let handler = FIRST;
    let table = with_handler(&[], 1, handler).unwrap();

    let updated = with_handler(&table, 1, table[0].1);

    assert!(updated.is_none());
}

#[test]
fn with_handler___other_handler_for_id___replaces_it() {
    let second = SECOND;
    let table = with_handler(&[], 1, FIRST).unwrap();

    let updated = with_handler(&table, 1, second).unwrap();

    assert_eq!(ids(&updated), [1]);
    assert!(ptr::fn_addr_eq(updated[0].1, second));
}

/// Whether a claim finds this handler for a message ID
fn finds(claim: &BinaryHandlerClaim<'_>, message_id: u32, handler: BinaryMessageHandler) -> bool {
    claim
        .get(message_id)
        .is_some_and(|found| ptr::fn_addr_eq(found, handler))
}

#[test]
fn BinaryHandlerClaim___get___returns_newest_handler() {
    let handlers = BinaryHandlers::new();
    let (first, second) = (FIRST, SECOND);
    let claim = handlers.claim();

    handlers.register(1, first);
    handlers.register(1, second);

    assert!(finds(&claim, 1, second));
    assert!(claim.get(2).is_none());
}

#[test]
fn BinaryHandlerClaim___drop___clears_handlers_only_if_last() {
    let handlers = BinaryHandlers::new();
    let first = FIRST;
    let claims = (handlers.claim(), handlers.claim());
    handlers.register(1, first);

    drop(claims.0);
    let kept = finds(&claims.1, 1, first);
    drop(claims.1);
    let left = handlers.claim().get(1);

    assert!(kept);
    assert!(left.is_none());
}

/// Miri checks that no thread reads a table that has been freed or is still being written
#[test]
fn BinaryHandlerClaim___get_during_changes_on_other_threads___finds_own_handler() {
    let handlers = BinaryHandlers::new();
    let (first, second) = (FIRST, SECOND);

    std::thread::scope(|scope| {
        for id in 0..4 {
            let handlers = &handlers;
            scope.spawn(move || {
                for _ in 0..20 {
                    let claim = handlers.claim();
                    handlers.register(id, first);
                    assert!(finds(&claim, id, first));
                    handlers.register(id, second);
                    assert!(finds(&claim, id, second));
                }
            });
        }
    });

    assert!(handlers.claim().get(0).is_none());
}
