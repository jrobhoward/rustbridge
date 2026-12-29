//! The table of binary message handlers, which calls on many threads read
//! without a lock
//!
//! Calls read the current table with one atomic load, so calls on many threads
//! do not contend for it. Registering a handler publishes a changed copy.
//! Tables that are replaced are kept until the last [`BinaryHandlerClaim`] is
//! dropped: a table can only be read through a claim, so no call can still be
//! reading one then.

use crate::exports::BinaryMessageHandler;
use crate::sync::{AtomicPtr, Mutex, Ordering};
use std::ptr::{self, NonNull};

/// The handlers of every plugin instance in the process
#[cfg(not(rustbridge_loom))]
pub(crate) static BINARY_HANDLERS: BinaryHandlers = BinaryHandlers::new();

/// loom's types cannot be created in a constant
#[cfg(rustbridge_loom)]
pub(crate) static BINARY_HANDLERS: std::sync::LazyLock<BinaryHandlers> =
    std::sync::LazyLock::new(BinaryHandlers::new);

/// Handlers sorted by message ID
type Entries = Vec<(u32, BinaryMessageHandler)>;

/// A handler table. Never changed once published.
struct Table {
    entries: Entries,
    /// Under loom, publishing and freeing a table write this cell and calls
    /// read it, so loom reports a call that can see a table too early or late
    #[cfg(rustbridge_loom)]
    alive: loom::cell::UnsafeCell<()>,
}

impl Table {
    fn new(entries: Entries) -> Self {
        let table = Self {
            entries,
            #[cfg(rustbridge_loom)]
            alive: loom::cell::UnsafeCell::new(()),
        };
        #[cfg(rustbridge_loom)]
        table.alive.with_mut(|_| ());
        table
    }

    fn get(&self, message_id: u32) -> Option<BinaryMessageHandler> {
        #[cfg(rustbridge_loom)]
        self.alive.with(|_| ());
        let position = self.entries.binary_search_by_key(&message_id, |e| e.0);
        position.ok().map(|i| self.entries[i].1)
    }

    /// Free a table that no call can be reading
    ///
    /// # Safety
    /// `table` must come from `Box::into_raw`, and must not be used again
    unsafe fn free(table: NonNull<Self>) {
        // SAFETY: guaranteed by the caller
        let table = unsafe { Box::from_raw(table.as_ptr()) };
        #[cfg(rustbridge_loom)]
        {
            // Keep the memory, so a call the model lets through reads a marked
            // table rather than freed memory
            table.alive.with_mut(|_| ());
            std::mem::forget(table);
        }
        #[cfg(not(rustbridge_loom))]
        drop(table);
    }
}

/// Binary message handlers, shared by every plugin instance that has a claim
pub(crate) struct BinaryHandlers {
    /// The current table, or null if there are no handlers
    current: AtomicPtr<Table>,
    writer: Mutex<Writer>,
}

/// State that changes only when handlers are registered or claims change
struct Writer {
    /// Number of live [`BinaryHandlerClaim`]s
    claims: usize,
    /// Tables replaced since the handlers were last cleared, which calls may
    /// still be reading
    retired: Vec<RetiredTable>,
}

/// A replaced table, kept as a raw pointer rather than a `Box` until it is
/// freed: a `Box` asserts that nothing else refers to the table, and calls
/// still may (Miri reports this as a data race on the `Box`'s retag)
struct RetiredTable(NonNull<Table>);

// SAFETY: a retired table is only freed, under the writer's lock, and the
// table itself (message IDs and function pointers) is Send
unsafe impl Send for RetiredTable {}

impl Writer {
    const fn new() -> Self {
        Self {
            claims: 0,
            retired: Vec::new(),
        }
    }
}

impl BinaryHandlers {
    #[cfg(not(rustbridge_loom))]
    pub(crate) const fn new() -> Self {
        Self {
            current: AtomicPtr::new(ptr::null_mut()),
            writer: Mutex::new(Writer::new()),
        }
    }

    #[cfg(rustbridge_loom)]
    pub(crate) fn new() -> Self {
        Self {
            current: AtomicPtr::new(ptr::null_mut()),
            writer: Mutex::new(Writer::new()),
        }
    }

    /// Add a handler, or replace the one for this message ID
    pub(crate) fn register(&self, message_id: u32, handler: BinaryMessageHandler) {
        let mut writer = self.writer.lock();
        let current = self.current.load(Ordering::Acquire);
        // SAFETY: tables are freed only under the writer's lock, which we hold
        let entries = unsafe { current.as_ref() }.map_or(&[][..], |table| &table.entries);
        let Some(entries) = with_handler(entries, message_id, handler) else {
            return;
        };
        let table = Box::into_raw(Box::new(Table::new(entries)));
        self.current.store(table, Ordering::Release);
        // Calls that loaded it before the store can still read it until it is freed
        if let Some(current) = NonNull::new(current) {
            writer.retired.push(RetiredTable(current));
        }
    }

    /// Keep the handlers registered until the claim is dropped
    pub(crate) fn claim(&self) -> BinaryHandlerClaim<'_> {
        self.writer.lock().claims += 1;
        BinaryHandlerClaim(self)
    }
}

/// A copy of a table with a handler added or replaced, or `None` if the table
/// already has it
///
/// Every instance registers its handlers when it starts, usually the same ones.
/// Publishing a new table each time would retire one per instance, and those
/// are kept for as long as any instance is open.
fn with_handler(
    table: &[(u32, BinaryMessageHandler)],
    message_id: u32,
    handler: BinaryMessageHandler,
) -> Option<Entries> {
    let position = table.binary_search_by_key(&message_id, |&(id, _)| id);
    // Functions at the same address do the same. If one function has two
    // addresses, the table is only replaced needlessly.
    if position.is_ok_and(|i| ptr::fn_addr_eq(table[i].1, handler)) {
        return None;
    }
    let mut table = table.to_vec();
    match position {
        Ok(i) => table[i].1 = handler,
        Err(i) => table.insert(i, (message_id, handler)),
    }
    Some(table)
}

/// A plugin instance's claim on the shared binary handlers
///
/// Each `PluginHandle` holds one from before `on_start` runs until it is
/// dropped. Dropping the last claim clears the handlers, so they don't persist
/// across plugin reload cycles.
pub(crate) struct BinaryHandlerClaim<'a>(&'a BinaryHandlers);

impl BinaryHandlerClaim<'_> {
    /// Look up the handler for a message ID
    pub(crate) fn get(&self, message_id: u32) -> Option<BinaryMessageHandler> {
        let table = self.0.current.load(Ordering::Acquire);
        // SAFETY: tables are freed only when there is no claim, and this is one
        unsafe { table.as_ref() }?.get(message_id)
    }
}

impl Drop for BinaryHandlerClaim<'_> {
    fn drop(&mut self) {
        // Clear under the lock: an instance starting on another thread either
        // holds its claim already or registers its handlers after the clear.
        let mut writer = self.0.writer.lock();
        writer.claims -= 1;
        if writer.claims == 0 {
            let current = self.0.current.swap(ptr::null_mut(), Ordering::AcqRel);
            if let Some(current) = NonNull::new(current) {
                // SAFETY: it came from Box::into_raw, and with no claims no
                // call can be reading it
                unsafe { Table::free(current) };
            }
            for RetiredTable(table) in writer.retired.drain(..) {
                // SAFETY: as above
                unsafe { Table::free(table) };
            }
        }
    }
}

// loom's atomics work only inside a model
#[cfg(all(test, not(rustbridge_loom)))]
#[path = "handler_table/handler_table_tests.rs"]
mod handler_table_tests;

#[cfg(all(test, rustbridge_loom))]
#[path = "handler_table/handler_table_loom_tests.rs"]
mod handler_table_loom_tests;
