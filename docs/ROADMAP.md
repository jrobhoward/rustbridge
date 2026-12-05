# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Parse responses once in the Java/Kotlin and Python packages.** They parse a plugin's response, write it out as JSON again, and then parse that. The Rust package stopped doing this in 3.0, and its calls took about half as long.

## Benchmarks

Measured on the Apple M1 for 3.0 and not yet explained. See [Benchmark Results](./BENCHMARK_RESULTS.md).

- **Python binary calls on macOS are slower than in 1.0.0.** 3.0 takes 2.96 μs per call on Python 3.14 and 2.36 μs on Python 3.10, against 1.94 μs measured for 1.0.0 on Python 3.10. Measure the 1.0.0 code on the same machine and Python to find where the remaining 0.4 μs comes from. macOS was also upgraded between the two runs (26.2 to 27.2.1).
- **Java throughput on the M1 drops with 8 threads.** Binary calls reach 6.37M ops/s with 4 threads and 1.47M with 8 (JSON: 2.73M and 1.20M). Two runs agreed. The M1 has 4 performance and 4 efficiency cores; try 5-7 threads and JDK 25 (only JDK 22 was measured) to see whether that is the cause.
- **Go concurrency barely helps on the M1.** Concurrent JSON calls (GOMAXPROCS=8) give 1.1-1.2x the sequential throughput, against 2-5x on Linux. Check whether it is the same core split, or a limit in the plugin or CGo.

## Testing

- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.

## Dependencies

- **`parking_lot` 0.13.** It needs Rust 1.95. Update it once `dashmap` 7 is released, so that plugins do not contain two versions.

## Packages

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
