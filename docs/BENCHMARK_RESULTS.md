# RustBridge Benchmark Results

**Version:** 3.0.0
**Updated:** 2026-12-05

All results were measured again for 3.0.0: Linux and Windows on the same x86-64 machine, and macOS on an Apple M1. The runtimes are not all the same on every platform; see [Test Environments](#test-environments).

## Executive Summary

RustBridge supports five host languages (C#, Java, Go, Python, Erlang) with two transport options (JSON and binary). This document provides benchmark data to help you make informed decisions, but **don't let raw numbers drive premature optimization**.

### The Bottom Line

| Transport | Best For | Trade-off |
|-----------|----------|-----------|
| **JSON** | Most applications | Easier debugging, flexible schemas, faster development |
| **Binary** | High-frequency hot paths | 2-6x faster, but harder to debug and maintain |

> **Recommendation:** Start with JSON. It's human-readable, easier to debug, and simpler to evolve. Only switch to binary for specific hot paths where profiling shows it matters. In most business applications, the difference between 300 ns and 2 μs is invisible to users but the difference in development time is very real.

---

## Quick Reference

### All Platforms Summary

| Platform | Language | Binary | JSON | Speedup |
|----------|----------|--------|------|---------|
| **Linux x86** | C# | 251 ns | 1.61 μs | 6.4x |
| **Linux x86** | Java FFM (JDK 25) | 373 ns | 1.87 μs | 5.0x |
| **Linux x86** | Go (CGo) | 758 ns | 3.14 μs | 4.1x |
| **Linux x86** | Python | 5.1 μs | 18.4 μs | 3.6x |
| **Linux x86** | Erlang (Port) | 31 μs | 35 μs | 1.1x |
| **macOS M1** | C# | 129 ns | 755 ns | 5.8x |
| **macOS M1** | Java FFM (JDK 22) | 372 ns | 1.05 μs | 2.8x |
| **macOS M1** | Go (CGo) | 211 ns | 905 ns | 4.3x |
| **macOS M1** | Python | 2.96 μs | 6.78 μs | 2.3x |
| **Windows x86** | C# | 285 ns | 1.77 μs | 6.2x |
| **Windows x86** | Java FFM (JDK 25) | 556 ns | 2.27 μs | 4.1x |
| **Windows x86** | Python | 6.8 μs | 22.0 μs | 3.2x |

### Key Observations

1. **Apple Silicon is fast** - M1 has the lowest latencies for C#, Go and Python. Java binary calls on the M1 (JDK 22) take as long as on Linux (JDK 25)
2. **Linux outperforms Windows** on the same x86 machine: calls take 9-33% less time, depending on language and transport
3. **Binary is 2-6x faster** than JSON for in-process FFI, but this rarely matters in practice
4. **C# achieves lowest latency**, Java FFM and Go come next (Go is ahead of Java on macOS, behind it on Linux), Python is adequate for most uses
5. **Erlang uses Port IPC** (separate process) — higher per-call latency but excellent concurrent throughput via BEAM scheduling

---

## A Word on Premature Optimization

Binary transport is faster. That's undeniable. But consider what "faster" means in context:

| Scenario | JSON Latency | Binary Latency | Actual Difference |
|----------|--------------|----------------|-------------------|
| Single API call | 2.5 μs | 300 ns | 2.2 μs saved |
| 100 calls/second | 250 μs total | 30 μs total | 220 μs saved |
| 10,000 calls/second | 25 ms total | 3 ms total | 22 ms saved |

**At 100 calls/second**, you save 220 microseconds. Your users will never notice.

**At 10,000 calls/second**, you save 22 milliseconds. This might matter if it's on a critical path.

Meanwhile, binary transport requires:
- Manually maintaining C struct layouts in multiple languages
- Careful attention to padding, alignment, and endianness
- More complex debugging (no human-readable payloads)
- Tighter coupling between Rust and host language code

**JSON gives you:**
- Human-readable payloads for logging and debugging
- Flexible schema evolution (add fields without breaking clients)
- Simpler code that's easier to maintain
- Faster development iteration

**Use binary transport when:**
- Profiling shows the FFI boundary is a bottleneck
- You're making >1,000 calls/second on a latency-critical path
- The data schema is stable and unlikely to change
- You have the engineering resources to maintain struct parity

**Use JSON transport when:**
- You're building a new feature (start simple, optimize later)
- Debugging or observability is important
- Schema flexibility matters
- Development velocity is more valuable than raw performance

---

## Platform Comparison

### By Operating System (x86-64), 3.0.0

Comparing Linux and Windows on identical hardware (AMD Ryzen Threadripper 1950X), with the same runtimes where both have them (.NET 10, JDK 25):

| Language | Transport | Linux | Windows | Linux Advantage |
|----------|-----------|-------|---------|-----------------|
| C# | Binary | 251 ns | 285 ns | **12% faster** |
| C# | JSON | 1.61 μs | 1.77 μs | **9% faster** |
| Java FFM | Binary | 373 ns | 556 ns | **33% faster** |
| Java FFM | JSON | 1.87 μs | 2.27 μs | **18% faster** |
| Go (CGo) | Binary | 758 ns | — | Linux only* |
| Go (CGo) | JSON | 3.14 μs | — | Linux only* |
| Python | Binary | 5.1 μs | 6.8 μs | **25% faster** |
| Python | JSON | 18.4 μs | 22.0 μs | **16% faster** |

\* Go has not been measured on Windows, and Erlang has only been measured on Linux.

**Analysis:**
- Linux consistently outperforms Windows across all languages
- Java FFM binary calls show the largest Linux advantage (33%)
- About 1 μs of each Python call on Windows is spent counting calls, so that closing a plugin can unload its library safely. Python on Linux does not count them (see [Python](#python-311))
- For latency-sensitive deployments, prefer Linux

### By Architecture (x86 vs ARM), 3.0.0

Comparing x86-64 (Linux, Threadripper) vs ARM64 (macOS, M1). C# (.NET 10) and Go (1.27) run on the same versions on both; Java runs on JDK 25 on Linux and JDK 22 on macOS, and Python on 3.12 and 3.14:

| Language | Transport | x86 Linux | ARM macOS | ARM Advantage |
|----------|-----------|-----------|-----------|---------------|
| C# | Binary | 251 ns | 129 ns | **49% faster** |
| C# | JSON | 1.61 μs | 755 ns | **53% faster** |
| Java FFM | Binary | 373 ns | 372 ns | ~equal |
| Java FFM | JSON | 1.87 μs | 1.05 μs | **44% faster** |
| Go (CGo) | Binary | 758 ns | 211 ns | **72% faster** |
| Go (CGo) | JSON | 3.14 μs | 905 ns | **71% faster** |
| Python | Binary | 5.1 μs | 2.96 μs | **42% faster** |
| Python | JSON | 18.4 μs | 6.78 μs | **63% faster** |

**Analysis:**
- Apple M1 significantly outperforms x86 for C#, Go and Python
- Java FFM binary is roughly equivalent, even with an older JDK on the M1; JSON is much faster on M1
- Go sees the largest gains on ARM (71-72%)

---

## Language Comparison

### C# (.NET 8+)

C# consistently achieves the lowest latencies via P/Invoke's optimized struct marshaling. All three platforms were measured on .NET 10.

| Platform | Binary | JSON | Memory (Binary) |
|----------|--------|------|-----------------|
| Linux x86 | 251 ns | 1.61 μs | 40 B |
| macOS M1 | 129 ns | 755 ns | 40 B |
| Windows x86 | 285 ns | 1.77 μs | 40 B |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 4.17M | 619K |
| macOS M1 | 7.77M | 1.31M |
| Windows x86 | 3.51M | 559K |

### Java FFM (Java 21+)

Java FFM provides excellent performance without JNI complexity. JDK version significantly impacts performance. macOS was measured on JDK 22, as for 1.0.0.

| Platform | JDK | Binary | JSON |
|----------|-----|--------|------|
| Linux x86 | 25 | 373 ns | 1.87 μs |
| macOS M1 | 22 | 372 ns | 1.05 μs |
| Windows x86 | 25 | 556 ns | 2.27 μs |

**JDK Version Impact:**
| Platform | JDK | Binary | JSON | Notes |
|----------|-----|--------|------|-------|
| Linux x86 | 21 (preview) | 536 ns | 2.06 μs | Requires `--enable-preview` |
| Linux x86 | 25 | 373 ns | 1.87 μs | Best performance |
| Windows x86 | 21 (preview) | 734 ns | 2.53 μs | Requires `--enable-preview` |
| Windows x86 | 25 | 556 ns | 2.27 μs | Best performance |

**Recommendation:** Use JDK 25, the current LTS, where you can. Binary calls are 24-30% faster than on JDK 21, and JSON calls 9-10% faster.

### Go (1.26+)

Go uses CGo with dlopen/dlsym for direct in-process FFI calls. On Linux, CGo overhead (~100 ns per call) places Go between Java FFM and Python; on macOS, Go calls are faster than Java's. Binary transport avoids JSON marshaling and achieves sub-microsecond latency.

| Platform | Binary | JSON | Memory (Binary) | Memory (JSON) |
|----------|--------|------|-----------------|----------------|
| Linux x86 | 758 ns | 3.14 μs | 104 B (2 allocs) | 272 B (5 allocs) |
| macOS M1 | 211 ns | 905 ns | 104 B (2 allocs) | 272 B (5 allocs) |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 1.32M | 318K |
| macOS M1 | 4.74M | 1.10M |

**Payload Size Impact (JSON):**
| Payload | Linux x86 | macOS M1 | Memory |
|---------|-----------|----------|--------|
| Small (~30 B) | 3.14 μs | 905 ns | 272 B |
| Medium (~1 KB) | 8.6 μs | 3.29 μs | ~3.5 KB |

**Note:** Go's CGo boundary adds ~100 ns overhead per call compared to pure C FFI. A JSON call makes 5 allocations, for string conversions and copies to the Go heap. Binary transport reduces this to 2 allocations (response buffer copy + slice header).

### Python (3.11+)

Python has the highest latency due to interpreter overhead, but remains practical for many use cases.

| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 5.1 μs | 18.4 μs |
| macOS M1 | 2.96 μs | 6.78 μs |
| Windows x86 | 6.8 μs | 22.0 μs |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 196K | 54K |
| macOS M1 | 338K | 147K |
| Windows x86 | 147K | 46K |

**Note:** Python performance varies significantly by platform. Calls on the M1 take 42-63% less time than on the Threadripper under Linux. The macOS figures are medians of five runs: single runs of the JSON benchmark sometimes include outliers.

**Note:** The Python version matters too. On macOS, binary calls take 2.96 μs on Python 3.14 and 2.36 μs on Python 3.10; JSON calls take about 6.8 μs on both.

**Note:** On Windows, each call is counted so that closing a plugin unloads its library only after calls on other threads have returned; that lets the library's temporary copy be deleted. Counting adds about 1 μs to each call (binary 6.2 μs against 5.3 μs without it, measured back to back). Python on other platforms does not unload the library, so it does not count calls.

### Erlang/OTP (27+)

Erlang uses a **Port-based architecture** rather than in-process FFI. The plugin runs in a separate OS process and communicates via stdin/stdout with `{packet, 4}` framing and JSON wire protocol. This adds IPC overhead per call but provides crash isolation and natural OTP integration.

| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 31 μs | 35 μs |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 32K | 29K |

**Concurrent Throughput (10 BEAM processes):**
| Platform | JSON (ops/s) | Mean Latency |
|----------|--------------|--------------|
| Linux x86 | 103K | 9.7 μs |

The benchmark suite makes 5,000 calls per case, and its results vary by about 15% from run to run. These figures are the medians of four runs.

**Why Erlang numbers are higher than other languages:**

The other consumers (C#, Java, Python) use **in-process FFI** — they call directly into the shared library within the same process. Erlang uses an **out-of-process Port** which adds:
- Pipe write (Erlang → Rust port driver)
- JSON decode + plugin call + JSON encode (in the port driver)
- Pipe write (Rust → Erlang)
- JSON decode (in Erlang)

This is a deliberate trade-off: the Port approach gives crash isolation (a plugin crash doesn't take down the BEAM VM), clean OTP supervisor integration, and avoids the complexity of NIF-based FFI. For most applications, ~35 μs per call (29K ops/s sequential, 103K ops/s concurrent) is more than sufficient.

**Note:** Erlang's binary transport speedup (1.1x) is smaller than other languages because binary data is base64-encoded in the JSON wire protocol. The performance benefit comes from skipping JSON serialization *inside the plugin*, not on the wire.

---

## Transport Comparison

### Binary vs JSON Speedup by Language

| Language | Linux x86 | macOS M1 | Windows x86 |
|----------|-----------|----------|-------------|
| C# | 6.4x | 5.8x | 6.2x |
| Java FFM | 5.0x | 2.8x | 4.1x |
| Go (CGo) | 4.1x | 4.3x | — |
| Python | 3.6x | 2.3x | 3.2x |
| Erlang (Port) | 1.1x | — | — |

The speedups are smaller than in 1.0.0 because JSON calls got faster, while binary calls changed little (Python binary calls on macOS got slower; see [Changes in v3.0.0](#changes-in-v300)).

### Memory Allocation

| Language | Binary (per call) | JSON (per call) | Binary Savings |
|----------|-------------------|-----------------|----------------|
| C# | 40 B | 688 B | **17x less** |
| Go | 104 B (2 allocs) | 272 B (5 allocs) | **2.6x less** |

Lower allocations reduce GC pressure, which matters for latency-sensitive applications.

### When Binary Speedup Matters

| Calls/Second | Time Saved (JSON → Binary) | Verdict |
|--------------|----------------------------|---------|
| 10 | 22 μs/sec | Irrelevant |
| 100 | 220 μs/sec | Irrelevant |
| 1,000 | 2.2 ms/sec | Marginal |
| 10,000 | 22 ms/sec | Consider binary |
| 100,000 | 220 ms/sec | Use binary |

---

## Concurrent Scaling

### Java FFM (Linux x86, JDK 25)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 2.68M | 560K |
| 4 | 2.17M | 1.14M |
| 8 | 3.11M | 1.62M |

### Java FFM (Windows x86, JDK 25)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 1.82M | 438K |
| 4 | 2.74M | 1.25M |
| 8 | 2.92M | 1.77M |

### Java FFM (macOS M1, JDK 22)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 2.71M | 969K |
| 4 | 6.37M | 2.73M |
| 8 | 1.47M | 1.20M |

The M1 has 4 performance and 4 efficiency cores. With 8 threads, throughput is far lower than with 4 (binary 1.47M against 6.37M ops/s), and a second run gave the same result.

### Go

| Platform | Benchmark | Latency (per op) | Throughput |
|----------|-----------|------------------|------------|
| Linux x86 (16 cores) | Sequential JSON | 3.14 μs | 318K ops/s |
| Linux x86 (16 cores) | Concurrent JSON (GOMAXPROCS=16) | 0.6-1.8 μs/op | 550K-1.6M ops/s |
| macOS M1 (8 cores) | Sequential JSON | 905 ns | 1.10M ops/s |
| macOS M1 (8 cores) | Concurrent JSON (GOMAXPROCS=8) | 0.75-0.80 μs/op | 1.26-1.33M ops/s |

On Linux, Go's concurrent performance scales well with goroutines: concurrent throughput is **2-5x** higher than sequential, demonstrating effective use of the Rust plugin's thread-safe design. On that machine the concurrent results fall into two groups from run to run, around 0.6 μs and around 1.6 μs per call, with 1.0.0 and 3.0.0 alike. Run it several times before you compare. On the M1, concurrent throughput is only 1.1-1.2x the sequential throughput.

### C# Concurrent (100 parallel tasks)

| Platform | Binary | JSON | Binary Advantage |
|----------|--------|------|------------------|
| Linux x86 | 56.0 μs | 78.8 μs | 29% faster |
| macOS M1 | 34.0 μs | 108.8 μs | 69% faster |
| Windows x86 | 65.8 μs | 107.7 μs | 39% faster |

---

## Recommendations

### Language Selection

| Use Case | Recommended | Why |
|----------|-------------|-----|
| Maximum performance | C# (.NET 8+) | Lowest latency, excellent ARM support |
| Enterprise/Server | Java FFM (JDK 25) | Mature ecosystem, good performance |
| Systems/Infrastructure | Go 1.26+ | Low latency, excellent concurrency, single binary deployment |
| Scripting/Automation | Python 3.11+ | Rapid development, adequate performance |
| Fault-tolerant/Telecom | Erlang/OTP 27+ | Crash isolation, supervisor trees, hot code loading |
| Cross-platform desktop | C# or Java | Both have excellent cross-platform support |

### Platform Selection

| Priority | Recommendation |
|----------|----------------|
| Lowest latency | macOS ARM64 (M1/M2/M3) |
| Best x86 performance | Linux |
| Windows required | Expect calls to take 10-50% longer than on Linux |

### Transport Selection

| Scenario | Use JSON | Use Binary |
|----------|----------|------------|
| New feature development | Yes | |
| Debugging/troubleshooting | Yes | |
| Schema likely to change | Yes | |
| Calls < 1,000/sec | Yes | |
| Proven hot path > 10,000/sec | | Yes |
| Memory-constrained environment | | Yes |
| Stable, well-defined schema | | Yes |

---

## Reproducing These Benchmarks

### Prerequisites

```bash
cargo build --release -p hello-plugin
```

### C# Benchmarks

```bash
cd rustbridge-csharp
dotnet run -c Release --project RustBridge.Benchmarks -- --filter "*"
```

### Java Benchmarks

The benchmarks build for Java 21 unless you give another version with `-PbenchmarkJava`. Run the JAR with the same version of `java`.

```bash
cd rustbridge-java

# Java 25
./gradlew :rustbridge-benchmarks:jmhJar -PbenchmarkJava=25
java --enable-native-access=ALL-UNNAMED \
  -jar rustbridge-benchmarks/build/libs/rustbridge-benchmarks-*-jmh.jar \
  -f 2 -wi 3 -i 5

# Java 21: the benchmark JVMs that JMH starts need --enable-preview too
./gradlew :rustbridge-benchmarks:jmhJar
java --enable-preview --enable-native-access=ALL-UNNAMED \
  -jar rustbridge-benchmarks/build/libs/rustbridge-benchmarks-*-jmh.jar \
  -jvmArgsAppend --enable-preview -f 2 -wi 3 -i 5
```

### Go Benchmarks

```bash
cd rustbridge-go
go test -run '^$' -bench=. -benchmem -count=3 ./...
```

### Python Benchmarks

```bash
cd rustbridge-python
pip install -e ".[dev]"
python -m pytest tests/test_benchmarks.py tests/test_binary_transport.py -v \
  --benchmark-only --benchmark-columns=mean,stddev,ops
```

### Erlang Benchmarks

```bash
cd rustbridge-erlang
rebar3 ct --suite rustbridge_bench_SUITE --verbose
```

Results are printed in the Common Test log output. The port driver and hello-plugin are built automatically by rebar3 pre-hooks. Run it a few times: the results vary by about 15%.

---

## Test Environments

### Linux (x86-64), rustbridge 3.0.0
- **OS:** Ubuntu 24.04.5 LTS (kernel 6.8.0-146-generic)
- **CPU:** AMD Ryzen Threadripper 1950X (16 cores)
- **Runtimes:** .NET 10.0.15, JDK 21.0.13.1 and 25.0.5.1 (Eclipse Temurin), Go 1.27.4, Python 3.12.3, Erlang/OTP 28

### Windows (x86-64), rustbridge 3.0.0
- **OS:** Windows 11 Home 24H2 (10.0.26100.9711)
- **CPU:** AMD Ryzen Threadripper 1950X (16 cores), the same machine as Linux
- **Runtimes:** .NET 10.0.15, JDK 21.0.9 and 25.0.5.1 (Eclipse Temurin), Python 3.13.14

### macOS (ARM64), rustbridge 3.0.0
- **OS:** macOS 27.2.1, on AC power
- **CPU:** Apple M1 (8 cores: 4P + 4E)
- **Runtimes:** .NET 10.0.15, JDK 22.0.2 (Azul Zulu), Go 1.27.4, Python 3.14.10

---

## Historical Notes

### Changes in v3.0.0
- **Linux and Windows measured again** on the same machine as 1.0.0, and **macOS** on an M1, as for 1.0.0. JSON calls are faster in C#, Java, Go and Python, partly because a plugin's JSON response is now passed to the host without being parsed and written again
- **macOS now runs C# on .NET 10**, as the other platforms do; 1.0.0 measured .NET 8. Go was measured on macOS for the first time. Java still runs on JDK 22, as in 1.0.0: binary calls take 372 ns, against 384 ns, and JSON calls 1.05 μs, against 1.28 μs
- **Python binary calls on macOS are slower than in 1.0.0** (2.96 μs, against 1.94 μs). Part of that is the newer Python: on Python 3.10, which 1.0.0 was measured on, 3.0.0 takes 2.36 μs per binary call. JSON calls are faster (6.78 μs, against 8.7 μs)
- **Windows now runs C# on .NET 10 and Java on JDK 25**, as Linux does; 1.0.0 measured .NET 8 and JDK 21. On JDK 21, Windows JSON calls took 2.53 μs, against 3.26 μs in 1.0.0, and binary calls 734 ns, against 667 ns
- **Python binary calls on Windows are slower than in 1.0.0** (6.8 μs, against 5.66 μs), because closing a plugin now unloads its library once calls on other threads have returned. Counting those calls costs about 1 μs each; without it, a binary call takes 5.3 μs
- **Newer runtimes account for part of the change.** For example, the 1.0.0 plugin takes 3.6 μs per Go JSON call with Go 1.27, against 5.68 μs measured with Go 1.25; the 3.0.0 plugin takes 3.1-3.4 μs. Compare versions on the same runtime before you credit a change to rustbridge
- **Erlang binary calls are slower than the 1.0.0 figure, but not because of rustbridge.** On OTP 28, the whole 1.0.0 stack (Erlang code, port driver and plugin) takes as long per binary call as 3.0.0 (31-35 μs from run to run), against 25.6 μs measured on OTP 27. With the same setup, 3.0.0 JSON calls are 10-20% faster than 1.0.0
- **Java on JDK 21 and 25:** the benchmarks now build for either, with `-PbenchmarkJava`

### Changes in v1.0.0
- **JNI Removed:** Java integration now uses FFM exclusively (Java 21+)
- **Simplified Setup:** No native library compilation required for Java
- **Performance Improved:** JDK 25 FFM is 28% faster than JDK 21 preview

### Archived Data
Previous benchmark data including JNI comparisons is available in the git history.
