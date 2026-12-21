//! Tests for adding binary handlers to a table

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)] // test code

use super::*;

const FIRST: BinaryMessageHandler = |_, _| Ok(vec![1]);
const SECOND: BinaryMessageHandler = |_, _| Ok(vec![2]);

fn ids(table: &HandlerTable) -> Vec<u32> {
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
