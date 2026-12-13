# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Enter the runtime's context more cheaply on JSON calls.** Tokio's `Handle::enter` clones and drops a shared `Arc` on every call, about 43% of a JSON call with 16 threads. Without it, hello-plugin made 17.1M JSON calls per second with 16 threads, against 11.7M. Ask Tokio for a way to enter without the clone. See [Call Scaling](./CALL_SCALING.md#what-remains) for this and the other known limits.
- **Parse responses once in the Java/Kotlin and Python packages.** They parse a plugin's response, write it out as JSON again, and then parse that. The Rust package stopped doing this in 3.0, and its calls took about half as long.
- **Deliver log messages without shared writes.** Each message a plugin logs takes two read locks and copies a shared reference before the host's callback runs, so a plugin that logs on every call from many threads contends for them. This has not been measured. The handle table's design (a read-only table and per-thread counters) would fit.
- **Count Go calls without a shared counter.** The Go package counts the calls in progress in one counter, which every call writes twice. The other hosts count in per-thread slots, which Go does not have. Measure first whether it matters next to the cost of cgo itself.

## Closing plugins and log callbacks

- **Put an upper limit on closing a plugin whose log callback does not return.** Closing a plugin waits, without a limit, for the plugin's threads that are inside the host's log callback. If the callback is waiting for the thread that closes the plugin, neither finishes. The plugin could stop its runtime with a timeout instead, and report that it did not stop, so that the host keeps the library loaded.
- **Unload the library when the last call returns (Java/Kotlin, C#, Go).** Closing a plugin from a log callback during a call waits 5 seconds for that call, which cannot end, and then leaves the library loaded. Python unloads when the last call returns, without the wait. The others could do the same.
- **Give each Go plugin its own log handler.** The Go package has one log handler for the whole process: the last one set receives every plugin's messages. The Rust host package gives each plugin its own.
- **Keep the host's log callback out of the panic hook.** A panic is logged from the panic hook, on the panicking thread, through the host's callback. If the callback calls the plugin and that call panics too, the process aborts. The hook could record the message, to be logged once the panic has been caught.

## Benchmarks

Measured for 3.0 and not yet explained. See [Benchmark Results](./BENCHMARK_RESULTS.md) and [Call Scaling](./CALL_SCALING.md).

- **One thread's binary calls on Windows run at one of two speeds.** On the Threadripper, a Rust host's binary calls from one thread run at 2.1M or 4.3M per second (1.8M or 3.2M before the changes in [Call Scaling](./CALL_SCALING.md#windows)), depending only on the process's memory layout: different command-line arguments to `thread_sweep` are enough to switch. Nothing else uses the CPU and no kernel time is spent, so it is not contention. Profile both layouts with hardware counters (for example with AMD uProf) to find the slow access.
- **Python binary calls on macOS are slower than in 1.0.0.** 3.0 takes 2.96 μs per call on Python 3.14 and 2.36 μs on Python 3.10, against 1.94 μs measured for 1.0.0 on Python 3.10. Measure the 1.0.0 code on the same machine and Python to find where the remaining 0.4 μs comes from. macOS was also upgraded between the two runs (26.2 to 27.2.1).

## Testing

- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.

## Dependencies

- **`parking_lot` 0.13.** It needs Rust 1.95, so update it with the next MSRV raise. `dashmap`, which held it back, is no longer used.
- **`minisign` 0.11 and Minisign 2.** `minisign` 0.11 adds post-quantum SLH-DSA signatures ("Minisign 2") and makes them the default for new keys. All six verifiers accept only Ed25519, so updating needs `rustbridge keygen` to ask for Ed25519 explicitly, and bundle signing to refuse SLH-DSA secret keys, which 0.10 refuses already. Supporting SLH-DSA itself would be new work in all six verifiers, with new shared test cases. `minisign-verify` 0.3.2 already verifies SLH-DSA, but the Rust loader accepts only public keys that start with `RW` (Ed25519), so the six still agree.

## Packages

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
- **Make the Erlang port driver handle calls at the same time, and stop cleanly.** The driver handles one request at a time, so one slow call holds up the rest and `max_concurrent_ops` is never reached. Stopping a plugin does not wait for the driver to exit, anything a plugin prints to standard output breaks the message framing, and a driver that dies is not always reported as `port_crashed`.
- **Search every directory in `java.library.path`.** `loadByName` in the Java/Kotlin package treats the whole path as one directory.
