# Call Scaling: Calls on Many Threads

How rustbridge 3.0 keeps calls on many host threads from contending with each other: what was measured, what was changed, what else was considered, and why. Written in December 2026. "Before" in the tables below is the 3.0 code before these changes; for 3.0.0 against 1.0.0, see [Benchmark Results](./BENCHMARK_RESULTS.md#changes-since-100).

## Summary

Calls from several host threads to one plugin instance scaled badly, and on a 16-core AMD Threadripper got *slower* with more threads: two threads on different dies made fewer calls than one. Every call wrote to a few cache lines shared by all threads, and on a CPU with several L3 caches each write moves the line between them.

Each of these shared writes was removed from the per-call path:

| Where | What every call wrote | Now |
|-------|-----------------------|-----|
| `rustbridge-consumer` | asked the plugin for its state (a second handle lookup) | asks only after a call fails |
| Binary handler lookup | `DashMap` shard read lock | immutable table behind an `AtomicPtr` |
| Plugin handle lookup | `DashMap` shard read lock, `Arc<PluginHandle>` clone and drop | immutable table, per-thread reader counters, borrowed handle |
| `max_concurrent_ops` | Tokio semaphore: a mutex on every release | permits in per-thread slots |
| JSON calls | Tokio `Runtime::block_on`: seed mutex, two runtime-handle `Arc` clones | handler polled on the calling thread, one context enter |

Results from a Rust host (`thread_sweep`, hello-plugin), millions of calls per second:

| Threads | Binary before | Binary after | JSON before | JSON after |
|---------|---------------|--------------|-------------|------------|
| 1 | 4.66 | 7.55 | 1.07 | 1.24 |
| 2 | 1.24 | 15.28 | 1.19 | 1.90 |
| 4 | 1.43 | 30.62 | 1.30 | 3.31 |
| 8 | 2.48 | 51.24 | 2.04 | 6.44 |
| 16 | 4.08 | 85.55 | 0.61 | 11.69 |

Binary calls now scale almost linearly (11.3x with 16 threads). JSON calls scale 9.4x; most of what remains is inside Tokio (see [What remains](#what-remains)).

### Apple M1

On an Apple M1 (4 performance and 4 efficiency cores, macOS 27.2.1), measured back to back against the code before these changes. Rust host, millions of calls per second:

| Threads | Binary before | Binary after | JSON before | JSON after |
|---------|---------------|--------------|-------------|------------|
| 1 | 8.12 | 11.39 | 2.05 | 2.35 |
| 2 | 5.16 | 21.80 | 2.82 | 4.40 |
| 4 | 5.19 | 41.98 | 3.85 | 8.10 |
| 8 | 2.53 | 55.55 | 1.45 | 7.60 |

Before, throughput fell once calls spread over both core clusters (past 4 threads). Now binary calls keep scaling on the efficiency cores, and JSON calls hold at about 7.6M.

From the other hosts on the same machine, concurrent Go calls now give 3.1x the sequential throughput, against 1.1x before, and C# JSON calls from 100 concurrent tasks take 48.4 μs, against 111.6 μs. Java binary calls did not change with these changes alone: what limited them was in the Java package, which was fixed afterwards ([Java host](#java-host)). [Benchmark Results](./BENCHMARK_RESULTS.md#concurrent-scaling) has every host's figures.

### Java host

The Java/Kotlin package looked up the plugin's functions in a shared arena (`Arena.ofShared()` in `FfmPluginLoader`), so each downcall acquired and released that arena's session, which every thread writes, to keep the library loaded during the call. A binary call makes two downcalls. On the M1 with 8 threads, a JMH stack profile (`-prof stack`) put about 70% of the benchmark threads' running time in `SharedSession.acquire0` and `release0`.

The downcall handles now target the functions' addresses without the arena's scope, so calls no longer acquire it. Instead, each call counts itself in a slot of its own thread (`CallGuard`, as `rustbridge-ffi` counts readers of its handle table). `close()` refuses new calls, shuts the plugin down, waits for calls in progress to return and only then closes the arena, unloading the library. Unloading stays in `close()`: an automatic arena (`Arena.ofAuto()`) gave the same throughput, but would unload the library only at some later garbage collection. A library still loaded at exit could not be deleted on Windows, where bundles extract it to a temporary file.

With JMH's `ConcurrentBenchmark` on the Threadripper (Linux, JDK 25), binary calls with 16 threads went from 4.15M to 38.2M per second, and JSON calls from 3.34M to 4.97M; with one thread, binary calls were unchanged at 2.89M. Binary calls now scale 13x with 16 threads. JSON calls scale 8.6x, about as well as from a Rust host. At 16 threads a stack profile shows no shared write left in a JSON call: about a quarter of the time is the native call, and most of the rest is Jackson, which parses the response, writes it out and parses it again (see the [roadmap](./ROADMAP.md)).

On the [Apple M1](#apple-m1) (JDK 22), before any of the changes in this document and after all of them, binary calls with 8 threads went from 1.48M to 14.3M per second, and JSON calls from 1.22M to 3.85M. Before, throughput fell once calls spread over both core clusters (past 4 threads); now binary calls keep rising on the efficiency cores.

### Windows

On the same Threadripper under Windows 11 Home 24H2 (build 26100), measured back to back against the code before these changes, with all of them in place (the Java fix included). Rust host, millions of calls per second, the median of three processes:

| Threads | Binary before | Binary after | JSON before | JSON after |
|---------|---------------|--------------|-------------|------------|
| 1 | 3.22 | 2.08 | 0.83 | 0.96 |
| 2 | 4.63 | 6.05 | 1.41 | 1.69 |
| 4 | 1.99 | 13.02 | 1.78 | 3.06 |
| 8 | 2.77 | 27.57 | 2.39 | 5.49 |
| 16 | 4.24 | 50.83 | 0.65 | 10.16 |

As on Linux, calls before the changes got slower with more threads, and JSON calls collapsed with 16. Binary calls now reach 50.8M with 16 threads (85.6M on Linux) and JSON calls 10.2M (11.7M on Linux). Binary results with several threads vary from process to process: 41-58M with 16 threads.

The single-thread binary figures do not show a slowdown. One thread's binary calls run at one of two speeds, depending only on the process's memory layout: changing the sweep's command-line arguments moves them from one to the other. After the changes they run at 2.1M or 4.3M, before at 1.8M or 3.2M; the table has the sweep's default arguments, which happen to give the slow speed after and the fast one before. No other thread uses the CPU during the slow runs and the calling thread spends no time in the kernel, so it is not contention. The cause was not found ([roadmap](./ROADMAP.md)).

From the other hosts on the same machine, Java (JDK 25) binary calls with 16 threads went from 3.79M to 24.2M per second, and JSON calls from 2.07M to 4.50M: 12x and 9.8x the single-thread figures. C# JSON calls from 100 concurrent tasks went from 113.5 to 99.3 μs, much less of a gain than on the [Apple M1](#apple-m1); that was not looked into.

## How it was measured

- **Machine:** AMD Ryzen Threadripper 1950X, 16 cores, SMT off, Linux 6.8. The cores are in four core complexes (CCX) of four, 0-3, 4-7, 8-11 and 12-15, each with its own L3, on two dies. Moving a cache line between CCXs, and more so between dies, is slow, which makes contention easy to see. The first two fixes were found and measured on an Apple M1, where binary calls went from 8.07M to 10.43M per second with one thread. The finished changes were measured on the M1 too ([Apple M1](#apple-m1)).
- **Harness:** `crates/rustbridge-consumer/examples/thread_sweep.rs`. Every thread calls the same hello-plugin instance as fast as it can; each thread count is measured five times and the median printed.

  ```bash
  cargo build --release -p hello-plugin
  cargo run --release -p rustbridge-consumer --example thread_sweep -- binary
  cargo run --release -p rustbridge-consumer --example thread_sweep -- json 1 2 4 8 16
  taskset -c 0,8 cargo run --release -p rustbridge-consumer --example thread_sweep -- binary 2
  ```

- **Profiling:** `perf record` (add `--call-graph dwarf` for call stacks, as the release build has no frame pointers) and `perf annotate` on the hot symbols. A contended atomic shows as a hot instruction just after a `lock`-prefixed one. Build with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` to map instructions to source lines. `perf c2c` would find contended lines directly, but needs AMD IBS, which this machine does not expose.
- **Isolating a cause:** each suspect was removed with a throwaway change (for example, caching the handle per thread, or turning the limiter off) and the sweep run again. A cause was accepted only if removing it moved the numbers.

hello-plugin's handlers do almost no work, so these numbers show the framework's per-call cost. A handler that takes microseconds hides much of it.

## Findings

### Placement decides the cost

With the first two fixes, binary calls pinned to two cores:

| Cores | Calls per second |
|-------|------------------|
| 1 thread | 6.8M |
| 2 threads, same CCX (0,1) | 9.2M |
| 2 threads, different CCXs (0,4) | 3.2M |
| 2 threads, different dies (0,8) | 2.6M |
| 4 threads, one CCX (0-3) | 17.1M |
| 16 threads (0-15) | 12.6M |

Within one CCX, calls scaled. Across CCXs they collapsed, so every call still wrote a shared cache line. Unpinned, the scheduler spreads two threads across dies, which is why unpinned sweeps fell from one thread to two.

### Handle lookup

`PluginHandleManager::get` took a `DashMap` shard read lock and cloned the handle's `Arc`: four atomic writes to two shared lines per call. It was nearly all of the binary profile. Caching the handle per thread (unsafe, measurement only) took 16 threads from 12.6M to 85M binary calls per second, so this was the only remaining cause for binary calls.

### The concurrency limiter

`max_concurrent_ops` (default 1000) used `tokio::sync::Semaphore`. Its `release` takes the waiter-list mutex on every call, even with nothing waiting. With 16 threads, threads parked on that mutex in the kernel: more system time than user time, and JSON throughput fell from 3.3M with 8 threads to 0.6M with 16.

### Tokio's `block_on`

Every JSON call ran the handler with `Runtime::block_on`. On a multi-thread runtime this sets the current runtime twice (each clones the scheduler's `Arc`) and locks a mutex in `RngSeedGenerator::next_seed`. With the limiter fixed, this capped 16 threads at about 4.8M JSON calls per second.

### False sharing from a heap neighbour

The first handle table ran at 86M in some processes and 41M in others, depending only on heap layout (a different number of command-line arguments was enough). `perf annotate` showed lookups waiting on the load of the table's length: the 24-byte `Vec` header shared a cache line with memory that other threads wrote on every call. The table and its entries are now aligned to 128 bytes (some CPUs fetch lines in adjacent pairs), and every layout runs at the same speed.

## Design

One rule: **the per-call path writes only cache lines that belong to the calling thread.** Data that every call reads, such as the handle table, may be shared, as long as nothing writes near it on every call. Registering, removing and shutting down are rare, so they pay instead.

The per-thread lines are 64 slots, each 128 bytes. A thread takes the next slot the first time it calls (`reader_shard_index` in `rustbridge-ffi`), so up to 64 calling threads never share one.

### Handle table (`rustbridge-ffi/src/registry.rs`, used by `handle.rs`)

- Handles are in a sorted, immutable table behind an `AtomicPtr`. Registering or removing a handle copies the table under a mutex and publishes the copy.
- A call adds one to its thread's reader counter, loads the table, binary-searches its handle and borrows it for the length of the call. It does not clone the handle's `Arc`. It subtracts one when the call ends.
- A replaced table, which may hold the last reference to a removed handle, is freed once every reader counter has been idle since it was replaced. `remove` frees it at once when no call is in progress. Otherwise the last call that could still be reading it frees it, outside the lock. Each counter records the newest table generation it has been idle after, so a busy counter is not missed between samples.
- The public API is unchanged: `get`, `remove` and `register` keep their signatures, and `get` still returns an `Arc`.

One difference from before: a removed handle used to be freed when the last call on *that* handle finished. Now the registry keeps it until every counter has been idle, so a call on another instance of the same library (one loaded copy of it: each library has its own registry) also holds it. Freeing the handle joins the runtime's threads and runs the plugin's `Drop`. At first that happened in whichever call freed the table, after `plugin_shutdown` had returned, perhaps on a thread calling a different instance. Now `plugin_shutdown` waits for those calls to end, up to `shutdown_timeout_ms`, and frees the handle itself. It does not wait on a thread that is inside a call (a thread-local count of lookups tells it), because it would be waiting for itself. When it does not wait, or the wait times out, the handle is freed when the last of those calls ends, as before. That thread can be another plugin's worker, where Tokio refuses to drop a runtime, so `AsyncRuntime` then drops it inside `block_in_place`. On a worker of the same runtime, which cannot wait for itself, it stops the runtime in the background. `tests/shutdown_drop_tests.rs` and `tests/shutdown_race_tests.rs` check these cases.

### Limiter (`rustbridge-ffi/src/limiter.rs`)

- Permits are spread over the same 64 slots. A call takes a permit from its own slot and returns it there, so in steady state it touches no shared line.
- A call whose slot is empty takes one permit from a shared pool. A slot holding more than two batches (a batch is 7 with the default limit) gives one batch back. Before refusing, a call takes a permit from any other slot.
- Every permit is always in one place: a slot, the pool, or a call in progress. The limit is never exceeded.
- A call near the limit can be refused while permits are moving from a slot back to the pool, or while a permit moves to a slot it has already searched. The semaphore had no such window. An empty slot used to refill a whole batch at a time, and the rest of the batch was then in neither place: loom found a call refused with half the permits free. It now takes one. Requests are refused, never queued, so the caller already has to handle `TooManyRequests`.

### Running JSON calls (`rustbridge-runtime/src/caller.rs`)

- `AsyncBridge::call_sync` enters the runtime's context with `Handle::enter`, then polls the handler on the calling thread. When the handler is waiting, the thread parks; its waker, one per thread, unparks it.
- Inside the context, `tokio::spawn`, timers and I/O work as before. Spawned tasks run on the runtime's workers, as before. Timers and I/O are driven by the workers, as they were for an external thread calling `block_on`.
- A call nested inside another call's poll (a handler calling another plugin) shares the thread's waker. It may take a wake meant for the outer call, so it re-arms the waker as it returns, costing the outer call at most one extra poll.
- The runtime marks its own worker and blocking threads (`on_thread_start`). A call on one of those threads runs under `tokio::task::block_in_place` around Tokio's `block_on`, so the worker's other tasks move to another thread while it waits. A call from a log callback on a worker therefore works and does not stop the plugin. A call from a `spawn_blocking` thread works, as before.
- One difference from before: a handler may now call `Handle::block_on` itself. Inside `Runtime::block_on`, Tokio refused that with a panic. Calls from a worker thread used to panic, which marked the plugin Failed; they now succeed.
- `AsyncRuntime::block_on` is unchanged, and the new method is `pub(crate)`.
- Since 3.2, `on_stop` runs this way as well. Under Tokio's `block_on`, code in it (or in a log callback it triggers) could not close another plugin of the same library.

## Alternatives considered

### Handle lookup

| Alternative | Why not |
|-------------|---------|
| Cache the handle's `Arc` per thread | It was the fastest (85M), but nothing tells other threads' caches that a handle was removed, and each cache keeps its handle alive until that thread exits, running the handle's destructor after the host may have unloaded the library. Used only to measure the ceiling. |
| Use the handle's address as the FFI handle | Removes the lookup, but a stale or wrong handle from the host would then be a dangling pointer, not an "Invalid handle" error. |
| Hold a global read-side counter for the whole call and make `remove` wait for it (RCU with a blocking grace period) | `plugin_shutdown` would wait for calls on every plugin instance, and a handler that shuts down a plugin would wait for itself. |
| Per-handle sharded reference counts (like Linux `percpu_ref`) | Gives back per-handle freeing, but needs a mode switch and a grace period of its own. More code for a difference nothing observes. |
| `crossbeam-epoch`, `arc-swap` | Not tried: a new dependency, whose types must stay out of the public API, for about 200 lines of code. |

### Limiter

| Alternative | Why not |
|-------------|---------|
| Keep `tokio::sync::Semaphore` | A mutex on every release; JSON calls collapsed with 16 threads. |
| One shared atomic count | Simple and exact, and no mutex, but every call still writes one shared line: 5-11% slower than no limit with 8-16 threads, and 11% slower with two threads on different dies. The sharded limiter cannot be told apart from no limit. |
| No limit by default | Changes behaviour: the default of 1000 protects hosts that never set it. |

### Running JSON calls

| Alternative | Why not |
|-------------|---------|
| Poll the handler once outside the runtime, and fall back to `block_on` if it is not ready | A handler that calls `tokio::spawn` or creates a timer on its first poll would panic outside a runtime context. There is no way to know beforehand. |
| Keep each host thread inside the context between calls (enter once, never leave) | Reaches the ceiling, 17.1M with 16 threads. But it leaks a runtime handle on every host thread, leaves a stopped runtime as the thread's current one after shutdown, gives only one plugin instance per thread the fast path, and depends on Tokio's guard-ordering rules holding for guards that are never dropped. |
| A current-thread runtime per calling thread | Tasks a handler spawns would run only while that thread is in a call, a change in behaviour. |
| An opt-in synchronous handler path that skips the runtime | A new public API. The project is in maintenance mode, and no issue asks for it. |
| Ask Tokio for a cheaper way to enter a runtime's context | Possible, and costs nothing here. Recorded in the [roadmap](./ROADMAP.md). |

## Why this design

- **Behaviour stays the same where hosts can see it.** Handlers keep the full Tokio context. Stale handles and the limit behave as before. The differences are noted above: calls from the plugin's own threads now work instead of panicking, a handler may call `Handle::block_on`, and `plugin_shutdown` waits for calls in progress. The public API and the C ABI are unchanged.
- **Each piece is small and self-contained.** One pattern, per-thread slots plus read-only tables, is used three times. No new dependency, `dashmap` is gone, and `rustbridge-ffi` no longer uses Tokio directly (`rustbridge-runtime` still uses `tokio::sync::broadcast` for its shutdown signal).
- **The rest of the cost is inside Tokio.** At 16 threads, about 43% of a JSON call is `Handle::enter` cloning and dropping the scheduler's `Arc`. Removing it needs one of the hacks above or a change in Tokio. With no context enter at all, hello-plugin reached 17.1M, against 11.7M now. For a handler doing real work, the difference is a fraction of a microsecond per call.

## Verification

The handle table, the binary handler table and the limiter are lock-free code whose bugs show up rarely, on some CPUs, as a use-after-free or a leak. Besides the unit tests, four checks cover them, each catching a different kind of bug.

| Check | What it covers | Where | How to run |
|-------|----------------|-------|------------|
| loom | every interleaving and memory ordering of small cases | `registry/registry_loom_tests.rs`, `handler_table/handler_table_loom_tests.rs`, `limiter/limiter_loom_tests.rs` | `RUSTFLAGS="--cfg rustbridge_loom" cargo test -p rustbridge-ffi --lib --release loom` |
| Miri | undefined behaviour: aliasing, data races, use-after-free | the unit tests, which include the registry, handler table, limiter and caller | `cargo +nightly miri test -p rustbridge-ffi -p rustbridge-runtime --lib` |
| TLA+ | the reclamation protocol, all interleavings, more threads than loom can | `docs/models/` | `kripke -workers auto -config HandleRegistry.cfg HandleRegistry.tla` (from `docs/models/`) |
| Soak | the whole call path, real threads, minutes | `rustbridge-ffi/tests/soak_tests.rs` | `RB_SOAK_SECS=300 cargo test --release -p rustbridge-ffi --test soak_tests -- --nocapture` |

`rustbridge_loom` is a custom cfg, not `loom`, because Tokio changes its own code under `cfg(loom)`. Under it, `rustbridge-ffi/src/sync.rs` swaps in loom's atomics and mutex, and a freed table is marked through a loom `UnsafeCell` (and its memory leaked), so a read after the free is reported. Under Miri it uses std's mutex in place of parking_lot's, whose futex call fails Miri's argument checks.

### What the checks found

- **loom: a retired table could be kept indefinitely.** A call that read the generation counter before a writer replaced a table could leave without freeing it: its idle claim was not new, so it skipped the free, and the writer had seen it active. Nothing was read after being freed, but the table (and the removed handle in it) stayed until the next write. Fixed: a call also frees when the generation it read is older than the current one. The soak test cannot see this one (the next write frees the table), and TLA+ confirms it: with the old condition (`HandleRegistry_OldGating.cfg`), `NoLeakAtEnd` is violated.
- **Miri: retired tables were kept as `Box`es.** Moving a `Box` asserts that nothing else refers to its contents, but calls may still be reading a retired table. Miri reported it as a data race. No compiler is known to miscompile this, but it was undefined behaviour. Retired tables (and retired binary handler tables in `handler_table.rs`) are now raw pointers until they are freed.
- **Miri: a lookup's `Ref` held references into the table it could free.** Dropping the last `Ref` can free a retired table, while the `Ref` still held a `&Table` and a `&Arc<T>` into it, so a live reference outlived its memory. `Arc` keeps raw pointers internally for the same reason. `Ref` now holds raw pointers and makes a reference only when it is dereferenced.
- **Two lock-free assumptions made explicit.** A call's "I'm reading" store followed by its table load, and the writer's flag store followed by its scan of the reader counters, are each a store followed by a load of another location. Both need a full fence (`fence(SeqCst)`), not only SeqCst operations, which loom models as acquire/release. Throughput did not change measurably.

### Checking the checks

Each check was run against code broken on purpose, to see that it fails:

| Change | Caught by |
|--------|-----------|
| The writer frees retired tables without looking at the reader counters | loom (read after free), TLA+ (`NoUseAfterFree`) |
| No fence between a call's counter store and its table load | loom (read after free) |
| No fence before a leaving call checks for retired tables | loom (table left retired) |
| The old free condition, before the fix above | loom, TLA+ (`NoLeakAtEnd`) |
| The limiter grants a stolen permit without taking one | loom (limit exceeded) |
| A slot giving permits back loses one | loom (permit count) |
| A slot refills a batch at a time (before the fix above) | loom (refused with permits free) |
| A replaced handler table is freed at once | loom (read after free) |
| The handler table is cleared while a claim is left, or claims are counted outside the lock | loom (handler lost) |
| The handler table is published or read without release/acquire ordering | loom (read before it is complete) |
| `plugin_shutdown` checks the state before it changes it, or treats a call's panic during `on_stop` as its own failure | TLA+ (`Lifecycle_BeforeFix.cfg`: `FalseMeansOnStopFailed`) |
| A nested call does not re-arm the waker | TLA+ (`CallerWaker_NoFix.cfg`: deadlock: the thread parks and no wake comes) |

The TLA+ models are in `docs/models/`: `HandleRegistry.tla` (the reclamation protocol: safety, no leak at the end, termination) and `CallerWaker.tla` (the caller executor's wake protocol with a nested call). Each `.cfg` file next to them is one configuration; on a 16-core machine with kripke (a TLC-compatible checker; TLC itself also works):

| Configuration | Distinct states | Time |
|---------------|-----------------|------|
| `HandleRegistry.cfg`: 2 readers on one shard, 2 lookups each, 2 publishes | 388K | 3s |
| `HandleRegistry_TwoShards.cfg`: 2 readers on their own shards | 863K | 7s |
| `HandleRegistry_ThreeReaders.cfg`: 3 readers on 2 shards, 1 lookup each | 1.84M | 23s |
| `HandleRegistry_OldGating.cfg`: the free condition before the fix | fails `NoLeakAtEnd` | <1s |
| `CallerWaker.cfg` / `CallerWaker_NoFix.cfg` | 329 / deadlocks | <1s |

`LogCallback.tla` is not about calls on many threads but is kept with them: it models the log callback shared by the instances of one library (`rustbridge-logging`'s `LogCallbackManager`), with instances registering and shutting down while threads log. It checks that no callback is entered after its instance's `plugin_shutdown` returned, and that one instance's shutdown never takes the callback from another.

| Configuration | Distinct states | Time |
|---------------|-----------------|------|
| `LogCallback.cfg`: 3 instances with callbacks, 2 threads logging | 25K | <1s |
| `LogCallback_ThreeLoggers.cfg`: 3 threads logging | 219K | 2s |
| `LogCallback_AlwaysClear.cfg`: any shutdown removes the callback in use (before the 3.0 fix) | fails `CallbackIsNewest` | <1s |
| `LogCallback_WaitReplaced.cfg`: shutdown waits only for a callback it replaces | fails `NoCallAfterShutdown` | <1s |
| `LogCallback_NoWait.cfg`: no wait for log calls | fails `NoCallAfterShutdown` | <1s |

The model found that `WaitReplaced` was what the code did: an instance's shutdown waited for calls to its callback only if that changed the callback in use. If a newer instance had already replaced it, a call still running the older callback was not waited for, and the host could free the callback during that call. Each registration now keeps one reference-counted callback for its whole life, and shutdown waits until no call holds it.

`Lifecycle.tla` models the state of one instance, with calls that can panic on some threads and `plugin_shutdown` on others. It checks that `on_stop` runs at most once and is skipped only after a panic, and that `plugin_shutdown` returns `false` only if `on_stop` failed.

| Configuration | Distinct states | Time |
|---------------|-----------------|------|
| `Lifecycle.cfg`: 3 threads calling, 2 shutting down | 8.6K | <1s |
| `Lifecycle_BeforeFix.cfg`: the state changes before the 3.2 fix | fails `FalseMeansOnStopFailed` | <1s |

Three readers with two lookups each and three publishes did not finish in 20 minutes (15 GB of memory and growing), so it is not kept.

### Results

All of the following passed with these changes:

| Machine | Tests | Soak (300s) | loom, Miri, TLA+ |
|---------|-------|-------------|------------------|
| Linux x86_64, 16-core Threadripper | workspace (759) | 2s and 20s runs | all |
| Linux aarch64, Raspberry Pi 5 | `rustbridge-ffi`, `rustbridge-runtime`; registry, limiter and caller tests 50 times each | 3.3M calls, 23K plugin init/shutdown cycles | - |
| FreeBSD 15 x86_64, 4 cores | as the Pi | 3.1M calls, 19K plugin init/shutdown cycles | - |
| macOS aarch64, Apple M1 | workspace (759); Go, Python, C# and Java/Kotlin suites | 60s run: 1.6M calls, 4.6K plugin init/shutdown cycles | loom, Miri |
| Windows 11 x86_64, the same Threadripper | workspace; Python, C# and Java/Kotlin (JDK 21 and 25) suites | 1.2M calls, 9.5K plugin init/shutdown cycles | loom |

The Pi and the FreeBSD machine are where the churn tests first failed, 18 and 32 times in 50. That was the test: the writer could finish before any reader had started, so nothing overlapped. The readers now start before the churn does. On the 4-core machines, JSON calls scale linearly to 4 threads; binary calls reach 3.4x on the Pi and 3.9x on FreeBSD.

On Windows the soak makes fewer calls per second than elsewhere because a handler that waits on a Tokio timer takes about 15.6 ms there, Windows' default timer resolution. Before these changes it took the same.

Windows hosts unload the plugin's library when it is closed, so on Windows a restart was also tested with the library unloaded, with a throwaway Rust host: 300 cycles of loading a copy of hello-plugin, calling it from 8 host threads that outlive every cycle (JSON, binary and timer-waiting JSON calls), shutting it down while calls were in progress, unloading it and deleting the copy. No call failed before shutdown, nothing crashed, and every copy could be deleted, so each load was unloaded. Each cycle left about 53 KB of memory that unloading does not free, against 65 KB before these changes.

## What remains

- **`Handle::enter`** clones a shared `Arc` on every JSON call (see above).
- **More than 64 calling threads** share slots, and with them cache lines. Throughput then degrades gradually; nothing breaks.
- **A removed plugin is freed once every reader shard has been idle.** With more than 64 calling threads that never pause, on instances of one library, a shard may never go idle: `plugin_shutdown` then waits its full `shutdown_timeout_ms` before it returns, and the plugin is freed only when the load eases. It needs several instances of one library and a sustained load, so it is rare.
- **`PluginHandle` is not padded.** Its memory can share a cache line with a heap neighbour written on every call. Padding it means adding `repr(align)` to a public type.
- **Binary calls ignore `max_concurrent_ops`.** This was already so before.
- **Python was not measured with calls on several threads.** Its test suites pass. Erlang's benchmarks gave the same figures before and after these changes ([Benchmark Results](./BENCHMARK_RESULTS.md#erlangotp-27)).
