#![allow(non_snake_case)]

use super::*;
use std::panic::panic_any;
use std::sync::Arc;

/// Panics when it is dropped, with a payload that does the same.
struct PanicsOnDrop(#[allow(dead_code)] Arc<()>);

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic_any(PanicsOnDrop(self.0.clone()));
    }
}

#[test]
fn drop_contained___ordinary_value___is_dropped() {
    let value = Arc::new(());

    drop_contained(value.clone());

    assert_eq!(Arc::strong_count(&value), 1);
}

#[test]
fn drop_contained___value_and_payload_panic_on_drop___returns() {
    let value = Arc::new(());

    drop_contained(PanicsOnDrop(value.clone()));

    // The value was dropped, and the panic's payload leaked
    assert_eq!(Arc::strong_count(&value), 2);
}
