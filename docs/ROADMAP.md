# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Enter the runtime's context more cheaply on JSON calls.** Tokio's `Handle::enter` clones and drops a shared `Arc` on every call, about 43% of a JSON call with 16 threads. Without it, hello-plugin made 17.1M JSON calls per second with 16 threads, against 11.7M. Ask Tokio for a way to enter without the clone. See [Call Scaling](./CALL_SCALING.md#what-remains) for this and the other known limits.
- **Parse responses once in the Java/Kotlin and Python packages.** They parse a plugin's response, write it out as JSON again, and then parse that. The Rust package stopped doing this in 3.0, and its calls took about half as long.

## Benchmarks

Measured for 3.0 and not yet explained. See [Benchmark Results](./BENCHMARK_RESULTS.md) and [Call Scaling](./CALL_SCALING.md).

- **One thread's binary calls on Windows run at one of two speeds.** On the Threadripper, a Rust host's binary calls from one thread run at 2.1M or 4.3M per second (1.8M or 3.2M before the changes in [Call Scaling](./CALL_SCALING.md#windows)), depending only on the process's memory layout: different command-line arguments to `thread_sweep` are enough to switch. Nothing else uses the CPU and no kernel time is spent, so it is not contention. Profile both layouts with hardware counters (for example with AMD uProf) to find the slow access.
- **Python binary calls on macOS are slower than in 1.0.0.** 3.0 takes 2.96 μs per call on Python 3.14 and 2.36 μs on Python 3.10, against 1.94 μs measured for 1.0.0 on Python 3.10. Measure the 1.0.0 code on the same machine and Python to find where the remaining 0.4 μs comes from. macOS was also upgraded between the two runs (26.2 to 27.2.1).

## Testing

- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.

## Dependencies

- **`parking_lot` 0.13.** It needs Rust 1.95, so update it with the next MSRV raise. `dashmap`, which held it back, is no longer used.

## Packages

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
