//! A registry of values by ID that calls on many threads read without
//! writing any cache line another thread writes
//!
//! Values are in an immutable table behind an [`AtomicPtr`]. Inserting or
//! removing a value copies the table under a mutex and publishes the copy.
//! A reader counts itself in its thread's [`ReaderShard`] while it uses a
//! value, and borrows the value from the table. A replaced table, which may
//! hold the last reference to a removed value, is freed once every shard has
//! been idle since it was replaced: by the writer when no reader is active,
//! otherwise by the last reader that could still be reading it.
//!
//! The reader's count and the writer's scan of the counts, and the reader's
//! check for retired tables and the writer's flag, are each a store followed
//! by a load of the other side's location, so both sides put a `SeqCst`
//! fence between them: at least one side then sees the other's store.
//! See `docs/CALL_SCALING.md` and `docs/models/HandleRegistry.tla`.

use crate::sync::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Mutex, Ordering, fence};
use std::cell::Cell;
use std::ptr::NonNull;
use std::sync::Arc;

/// Number of reader shards. Threads take shards in turn, so up to this many
/// threads never write the same cache line.
pub(crate) const READER_SHARDS: usize = 64;

/// The shard the current thread counts itself in
pub(crate) fn reader_shard_index() -> usize {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    thread_local! {
        static INDEX: Cell<usize> = const { Cell::new(usize::MAX) };
    }
    INDEX.with(|index| {
        let mut i = index.get();
        if i == usize::MAX {
            i = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % READER_SHARDS;
            index.set(i);
        }
        i
    })
}

thread_local! {
    /// Lookups in progress on this thread, in any registry
    static LOOKUPS: Cell<usize> = const { Cell::new(0) };
}

/// Whether this thread is inside a lookup, in any registry
///
/// Its shard is then not idle until the lookup ends, so a wait on this thread
/// for replaced tables to be freed would wait for itself.
pub(crate) fn in_lookup_on_this_thread() -> bool {
    LOOKUPS.try_with(Cell::get).unwrap_or(0) > 0
}

/// Values sorted by ID. Never changed once published.
///
/// Every call reads the table, so it and its entries are kept on cache lines
/// of their own: a heap neighbour written on every call would otherwise make
/// each lookup wait for the line (false sharing).
#[repr(align(128))]
struct Table<T> {
    entries: Vec<Entry<T>>,
    /// Under loom, freeing a table writes this cell and readers read it, so
    /// loom reports a reader that can still see a freed table
    #[cfg(rustbridge_loom)]
    alive: loom::cell::UnsafeCell<()>,
}

#[repr(align(128))]
struct Entry<T> {
    id: u64,
    value: Arc<T>,
}

impl<T> Table<T> {
    fn new(entries: Vec<Entry<T>>) -> Self {
        Self {
            entries,
            #[cfg(rustbridge_loom)]
            alive: loom::cell::UnsafeCell::new(()),
        }
    }

    fn copy(&self) -> Vec<Entry<T>> {
        self.entries
            .iter()
            .map(|e| Entry {
                id: e.id,
                value: Arc::clone(&e.value),
            })
            .collect()
    }

    fn position(&self, id: u64) -> Option<usize> {
        self.entries.binary_search_by_key(&id, |e| e.id).ok()
    }

    /// Note a reader's use of the table (loom only)
    fn read(&self) {
        #[cfg(rustbridge_loom)]
        self.alive.with(|_| ());
    }

    /// Free a table no reader can hold
    fn free(table: Box<Self>) {
        #[cfg(rustbridge_loom)]
        {
            // Keep the memory, so a reader the model lets through reads a
            // marked table rather than freed memory, but drop the values
            table.alive.with_mut(|_| ());
            let mut table = std::mem::ManuallyDrop::new(table);
            drop(std::mem::take(&mut table.entries));
        }
        #[cfg(not(rustbridge_loom))]
        drop(table);
    }
}

/// Count of the readers one group of threads has active, on its own cache
/// line (128 bytes, because some CPUs fetch lines in adjacent pairs)
#[repr(align(128))]
#[derive(Default)]
struct ReaderShard {
    /// Lookups in progress on threads using this shard
    active: AtomicUsize,
    /// Highest table generation this shard has been idle after
    idle_after: AtomicU64,
}

/// Tables replaced but possibly still being read, with the generation that
/// replaced them
///
/// Kept as raw pointers, not `Box`es, until they are freed: a `Box` asserts
/// that nothing else refers to the table, and readers still may (Miri reports
/// this as a data race on the `Box`'s retag).
struct Retired<T> {
    tables: Vec<(u64, NonNull<Table<T>>)>,
}

pub(crate) struct Registry<T> {
    /// The current table; never null
    table: AtomicPtr<Table<T>>,
    readers: Box<[ReaderShard]>,
    /// Generation of the current table, raised when a table is replaced
    generation: AtomicU64,
    /// Whether replaced tables are waiting to be freed
    retired_pending: AtomicBool,
    retired: Mutex<Retired<T>>,
    next_id: AtomicU64,
}

// SAFETY: the registry hands out `&T` and `Arc<T>` to other threads, and
// drops `Arc<T>`s on whichever thread frees a table
unsafe impl<T: Send + Sync> Send for Registry<T> {}
// SAFETY: as above; all shared state is atomic or behind the mutex
unsafe impl<T: Send + Sync> Sync for Registry<T> {}

/// A reader's use of a value found by [`Registry::lookup`]
///
/// Holds raw pointers into the table, not references: dropping the `Ref` can
/// free the table, and a reference (here, in `drop`'s argument) must not
/// outlive what it points to. Miri reports that as undefined behaviour.
pub(crate) struct Ref<'a, T> {
    registry: &'a Registry<T>,
    shard: &'a ReaderShard,
    table: NonNull<Table<T>>,
    value: NonNull<Arc<T>>,
}

impl<T> Ref<'_, T> {
    pub(crate) fn arc(&self) -> &Arc<T> {
        // SAFETY: the table holding the value is not freed while this Ref's
        // shard is active, which lasts until the Ref is dropped
        unsafe { self.value.as_ref() }
    }
}

impl<T> std::ops::Deref for Ref<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.arc()
    }
}

impl<T> Drop for Ref<'_, T> {
    fn drop(&mut self) {
        // SAFETY: as in `arc`; the reference ends before `exit` may free the table
        unsafe { self.table.as_ref() }.read();
        self.registry.exit(self.shard);
    }
}

impl<T> Registry<T> {
    pub(crate) fn new() -> Self {
        Self::with_shards(READER_SHARDS)
    }

    /// A registry with `shards` reader shards (fewer keep loom models small)
    pub(crate) fn with_shards(shards: usize) -> Self {
        Self {
            table: AtomicPtr::new(Box::into_raw(Box::new(Table::new(Vec::new())))),
            readers: (0..shards).map(|_| ReaderShard::default()).collect(),
            generation: AtomicU64::new(0),
            retired_pending: AtomicBool::new(false),
            retired: Mutex::new(Retired { tables: Vec::new() }),
            next_id: AtomicU64::new(1),
        }
    }

    /// Add a value, returning its ID
    pub(crate) fn insert(&self, value: Arc<T>) -> u64 {
        let (id, freed) = {
            let mut retired = self.retired.lock();
            // Taken under the lock, so IDs are added in order and the table stays sorted
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            // SAFETY: tables are replaced only under `retired`, which we hold
            let mut entries = unsafe { &*self.table.load(Ordering::Acquire) }.copy();
            entries.push(Entry { id, value });
            (id, self.publish(&mut retired, entries))
        };
        Self::free_all(freed);
        id
    }

    /// Remove a value, returning it
    pub(crate) fn remove(&self, id: u64) -> Option<Arc<T>> {
        let (value, freed) = {
            let mut retired = self.retired.lock();
            // SAFETY: tables are replaced only under `retired`, which we hold
            let current = unsafe { &*self.table.load(Ordering::Acquire) };
            let i = current.position(id)?;
            let value = Arc::clone(&current.entries[i].value);
            let mut entries = current.copy();
            entries.remove(i);
            (value, self.publish(&mut retired, entries))
        };
        // Tables are freed outside the lock: freeing one can drop a value
        Self::free_all(freed);
        Some(value)
    }

    /// Find a value for as long as the returned `Ref` lives
    pub(crate) fn lookup(&self, id: u64) -> Option<Ref<'_, T>> {
        self.lookup_on(reader_shard_index() % self.readers.len(), id)
    }

    /// [`Self::lookup`], counted in a given shard
    pub(crate) fn lookup_on(&self, shard: usize, id: u64) -> Option<Ref<'_, T>> {
        let shard = &self.readers[shard];
        // `exit` runs on this thread too: `Ref` is neither Send nor Sync
        let _ = LOOKUPS.try_with(|n| n.set(n.get() + 1));
        // Acquire: a reader that left this shard idle may have seen a newer
        // generation (see `exit`), and this lookup must see that table or a later one
        shard.active.fetch_add(1, Ordering::AcqRel);
        // Pairs with the fence in `free_retired`: either the writer sees this
        // count, or this lookup sees the table the writer published
        fence(Ordering::SeqCst);
        // SAFETY: a table is freed only after every shard has been idle since
        // it was replaced, and this shard is not idle until `exit`
        let table = unsafe { &*self.table.load(Ordering::Acquire) };
        table.read();
        match table.position(id) {
            Some(i) => Some(Ref {
                registry: self,
                shard,
                table: NonNull::from(table),
                value: NonNull::from(&table.entries[i].value),
            }),
            None => {
                self.exit(shard);
                None
            }
        }
    }

    /// End a lookup, and free replaced tables if this was the last reader they waited for
    fn exit(&self, shard: &ReaderShard) {
        let _ = LOOKUPS.try_with(|n| n.set(n.get().saturating_sub(1)));
        // Read before leaving: if this leaves the shard idle, it is idle after
        // every table replaced up to this generation
        let generation = self.generation.load(Ordering::Acquire);
        let was = shard.active.fetch_sub(1, Ordering::AcqRel);
        if was != 1 {
            return;
        }
        // Pairs with the fence in `free_retired`: either the writer sees this
        // shard idle, or this reader sees that tables are waiting
        fence(Ordering::SeqCst);
        if !self.retired_pending.load(Ordering::Acquire) {
            return;
        }
        // Take the lock once per shard and generation, not on every call: a
        // long call elsewhere can keep tables retired for a while. But also
        // when `generation` was read before a table this shard held was
        // retired: the writer saw this shard active then, and the claim
        // above is too old to free it, but the shard is idle now.
        let first_idle = shard.idle_after.fetch_max(generation, Ordering::AcqRel) < generation;
        // Acquire on the flag above makes the generation stored before it visible
        if first_idle || generation < self.generation.load(Ordering::Acquire) {
            let freed = self.free_retired(&mut self.retired.lock());
            Self::free_all(freed);
        }
    }

    /// Publish a table of `entries`, retire the one it replaces and take
    /// what can be freed
    fn publish(&self, retired: &mut Retired<T>, entries: Vec<Entry<T>>) -> Vec<NonNull<Table<T>>> {
        let new = Box::into_raw(Box::new(Table::new(entries)));
        let old = self.table.swap(new, Ordering::AcqRel);
        let generation = self.generation.load(Ordering::Relaxed) + 1;
        self.generation.store(generation, Ordering::Release);
        if let Some(old) = NonNull::new(old) {
            retired.tables.push((generation, old));
        }
        // Release: a reader that sees the flag sees this generation (see `exit`)
        self.retired_pending.store(true, Ordering::Release);
        self.free_retired(retired)
    }

    /// Take the retired tables no reader can still hold, for the caller to
    /// free once it has released the lock
    fn free_retired(&self, retired: &mut Retired<T>) -> Vec<NonNull<Table<T>>> {
        // Pairs with the fences in `lookup_on` and `exit`
        fence(Ordering::SeqCst);
        let current = self.generation.load(Ordering::Acquire);
        let safe = self
            .readers
            .iter()
            .map(|shard| {
                if shard.active.load(Ordering::Acquire) == 0 {
                    current
                } else {
                    shard.idle_after.load(Ordering::Acquire)
                }
            })
            .min()
            .unwrap_or(current);
        let (freed, kept) = std::mem::take(&mut retired.tables)
            .into_iter()
            .partition(|(generation, _)| *generation <= safe);
        retired.tables = kept;
        if retired.tables.is_empty() {
            self.retired_pending.store(false, Ordering::Relaxed);
        }
        freed.into_iter().map(|(_, table)| table).collect()
    }

    /// Free tables that no reader can hold
    fn free_all(tables: Vec<NonNull<Table<T>>>) {
        for table in tables {
            // SAFETY: published tables come from Box::into_raw, and these are
            // retired and no reader can still hold them
            Table::free(unsafe { Box::from_raw(table.as_ptr()) });
        }
    }

    /// Number of replaced tables not yet freed
    #[cfg(test)]
    pub(crate) fn retired_count(&self) -> usize {
        self.retired.lock().tables.len()
    }
}

impl<T> Drop for Registry<T> {
    fn drop(&mut self) {
        // SAFETY: with &mut self no lookup is in progress, and the table came from Box::into_raw
        Table::free(unsafe { Box::from_raw(self.table.load(Ordering::Relaxed)) });
        let retired = std::mem::take(&mut self.retired.lock().tables);
        Self::free_all(retired.into_iter().map(|(_, t)| t).collect());
    }
}

#[cfg(test)]
#[path = "registry/registry_tests.rs"]
mod registry_tests;

#[cfg(all(test, rustbridge_loom))]
#[path = "registry/registry_loom_tests.rs"]
mod registry_loom_tests;
