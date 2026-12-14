# RustBridge Benchmark Results

**Version:** 3.0.0
**Updated:** 2026-12-06

All results are for rustbridge 3.0.0: Linux and Windows on the same x86-64 machine, and macOS on an Apple M1. The runtimes are not all the same on every platform; see [Test Environments](#test-environments). For how the results changed since 1.0.0, and why, see [Changes Since 1.0.0](#changes-since-100). On macOS, 1.0.0 and 3.0.0 were measured back to back on the same runtimes.

## Executive Summary

RustBridge supports five host languages (C#, Java, Go, Python, Erlang) with two transport options (JSON and binary). This document provides benchmark data to help you make informed decisions, but **don't let raw numbers drive premature optimization**.

### The Bottom Line

| Transport | Best For | Trade-off |
|-----------|----------|-----------|
| **JSON** | Most applications | Easier debugging, flexible schemas, faster development |
| **Binary** | High-frequency hot paths | 2-7x faster, but harder to debug and maintain |

> **Recommendation:** Start with JSON. It's human-readable, easier to debug, and simpler to evolve. Only switch to binary for specific hot paths where profiling shows it matters. In most business applications, the difference between 300 ns and 2 μs is invisible to users but the difference in development time is very real.

---

## Quick Reference

### All Platforms Summary

| Platform | Language | Binary | JSON | Speedup |
|----------|----------|--------|------|---------|
| **Linux x86** | C# | 224 ns | 1.58 μs | 7.1x |
| **Linux x86** | Java FFM (JDK 25) | 359 ns | 1.75 μs | 4.9x |
| **Linux x86** | Go (CGo) | 729 ns | 3.25 μs | 4.5x |
| **Linux x86** | Python | 5.1 μs | 18.5 μs | 3.6x |
| **Linux x86** | Erlang (Port) | 34 μs | 36 μs | 1.1x |
| **macOS M1** | C# | 123 ns | 726 ns | 5.9x |
| **macOS M1** | Java FFM (JDK 25) | 182 ns | 890 ns | 4.9x |
| **macOS M1** | Go (CGo) | 194 ns | 864 ns | 4.5x |
| **macOS M1** | Python | 2.84 μs | 6.75 μs | 2.4x |
| **Windows x86** | C# | 249 ns | 1.60 μs | 6.4x |
| **Windows x86** | Java FFM (JDK 25) | 525 ns | 2.19 μs | 4.2x |
| **Windows x86** | Python | 7.0 μs | 21.6 μs | 3.1x |

### Key Observations

1. **Apple Silicon is fast** - M1 has the lowest latencies in every language measured: calls take 44-73% less time than on the Threadripper under Linux
2. **Linux outperforms Windows** on the same x86 machine: calls take up to 32% less time, depending on language and transport. C# JSON calls take about as long on both
3. **Binary is 2-7x faster** than JSON for in-process FFI, but this rarely matters in practice
4. **C# achieves lowest latency**, Java FFM and Go come next (about equal on macOS, Go behind Java on Linux), Python is adequate for most uses
5. **Erlang uses Port IPC** (separate process) — higher per-call latency but excellent concurrent throughput via BEAM scheduling
6. **Calls on many threads scale** in 3.0: with 16 threads on Linux, Java makes 13x as many binary calls per second as with one. In 1.0.0, calls from several threads contended with each other: on the M1, 8 Java threads made fewer binary calls than one ([Concurrent Scaling](#concurrent-scaling))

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
| C# | Binary | 224 ns | 249 ns | **10% faster** |
| C# | JSON | 1.58 μs | 1.60 μs | ~equal |
| Java FFM | Binary | 359 ns | 525 ns | **32% faster** |
| Java FFM | JSON | 1.75 μs | 2.19 μs | **20% faster** |
| Go (CGo) | Binary | 729 ns | — | Linux only* |
| Go (CGo) | JSON | 3.25 μs | — | Linux only* |
| Python | Binary | 5.1 μs | 7.0 μs | **27% faster** |
| Python | JSON | 18.5 μs | 21.6 μs | **14% faster** |

\* Go has not been measured on Windows, and Erlang has only been measured on Linux.

**Analysis:**
- Linux outperforms Windows in every language; only C# JSON calls take about as long on both
- Java FFM binary calls show the largest Linux advantage (32%)
- About 1 μs of each Python call on Windows is spent counting calls, so that closing a plugin can unload its library safely. Python on Linux does not count them (see [Python](#python-311))
- For latency-sensitive deployments, prefer Linux

### By Architecture (x86 vs ARM), 3.0.0

Comparing x86-64 (Linux, Threadripper) vs ARM64 (macOS, M1). C# (.NET 10), Java (JDK 25) and Go (1.27) run on the same versions on both; Python runs on 3.12 on Linux and 3.14 on macOS:

| Language | Transport | x86 Linux | ARM macOS | ARM Advantage |
|----------|-----------|-----------|-----------|---------------|
| C# | Binary | 224 ns | 123 ns | **45% faster** |
| C# | JSON | 1.58 μs | 726 ns | **54% faster** |
| Java FFM | Binary | 359 ns | 182 ns | **49% faster** |
| Java FFM | JSON | 1.75 μs | 890 ns | **49% faster** |
| Go (CGo) | Binary | 729 ns | 194 ns | **73% faster** |
| Go (CGo) | JSON | 3.25 μs | 864 ns | **73% faster** |
| Python | Binary | 5.1 μs | 2.84 μs | **44% faster** |
| Python | JSON | 18.5 μs | 6.75 μs | **64% faster** |

**Analysis:**
- Apple M1 significantly outperforms x86 in every language
- Go sees the largest gains on ARM (73%)
- Java on the M1 used to be measured on JDK 22. On JDK 25, binary calls take half as long and JSON calls 15% less ([Java FFM](#java-ffm-java-21))

---

## Language Comparison

### C# (.NET 8+)

C# consistently achieves the lowest latencies via P/Invoke's optimized struct marshaling. All three platforms were measured on .NET 10.

| Platform | Binary | JSON | Memory (Binary) |
|----------|--------|------|-----------------|
| Linux x86 | 224 ns | 1.58 μs | 40 B |
| macOS M1 | 123 ns | 726 ns | 40 B |
| Windows x86 | 249 ns | 1.60 μs | 40 B |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 4.49M | 646K |
| macOS M1 | 8.13M | 1.38M |
| Windows x86 | 4.02M | 600K |

### Java FFM (Java 21+)

Java FFM provides excellent performance without JNI complexity. JDK version significantly impacts performance.

| Platform | JDK | Binary | JSON |
|----------|-----|--------|------|
| Linux x86 | 25 | 359 ns | 1.75 μs |
| macOS M1 | 25 | 182 ns | 890 ns |
| Windows x86 | 25 | 525 ns | 2.19 μs |

**JDK Version Impact:**
| Platform | JDK | Binary | JSON | Notes |
|----------|-----|--------|------|-------|
| Linux x86 | 21 (preview) | 513 ns | 2.04 μs | Requires `--enable-preview` |
| Linux x86 | 25 | 359 ns | 1.75 μs | Best performance |
| Windows x86 | 21 (preview) | 708 ns | 2.56 μs | Requires `--enable-preview` |
| Windows x86 | 25 | 525 ns | 2.19 μs | Best performance |
| macOS M1 | 22 | 372 ns | 1.05 μs | Measured 2026-12-05, before the call-path changes* |
| macOS M1 | 25 | 182 ns | 890 ns | Best performance |

\* Those changes made little difference to calls on a single thread ([Changes Since 1.0.0](#why)).

**Recommendation:** Use JDK 25, the current LTS, where you can. On x86, binary calls are 26-30% faster than on JDK 21, and JSON calls 14% faster. On the M1, binary calls take half as long as on JDK 22.

### Go (1.26+)

Go uses CGo with dlopen/dlsym for direct in-process FFI calls. On Linux, CGo overhead (~100 ns per call) places Go between Java FFM and Python; on macOS, Go and Java calls take about as long. Binary transport avoids JSON marshaling and achieves sub-microsecond latency.

| Platform | Binary | JSON | Memory (Binary) | Memory (JSON) |
|----------|--------|------|-----------------|----------------|
| Linux x86 | 729 ns | 3.25 μs | 104 B (2 allocs) | 272 B (5 allocs) |
| macOS M1 | 194 ns | 864 ns | 104 B (2 allocs) | 272 B (5 allocs) |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 1.37M | 308K |
| macOS M1 | 5.15M | 1.16M |

**Payload Size Impact (JSON):**
| Payload | Linux x86 | macOS M1 | Memory |
|---------|-----------|----------|--------|
| Small (~30 B) | 3.25 μs | 864 ns | 272 B |
| Medium (~1 KB) | 8.5 μs | 3.30 μs | ~3.5 KB |

**Note:** Go's CGo boundary adds ~100 ns overhead per call compared to pure C FFI. A JSON call makes 5 allocations, for string conversions and copies to the Go heap. Binary transport reduces this to 2 allocations (response buffer copy + slice header).

### Python (3.11+)

Python has the highest latency due to interpreter overhead, but remains practical for many use cases.

| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 5.1 μs | 18.5 μs |
| macOS M1 | 2.84 μs | 6.75 μs |
| Windows x86 | 7.0 μs | 21.6 μs |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 196K | 54K |
| macOS M1 | 352K | 148K |
| Windows x86 | 143K | 46K |

**Note:** Python performance varies significantly by platform. Calls on the M1 take 44-64% less time than on the Threadripper under Linux. The macOS figures are medians of five runs: single runs of the JSON benchmark sometimes include outliers, and single runs of the binary benchmark range from 2.7 to 2.9 μs.

**Note:** The Python version matters too. On macOS, before the call-path changes, binary calls took 2.96 μs on Python 3.14 and 2.36 μs on Python 3.10; JSON calls took about 6.8 μs on both.

**Note:** On Windows, each call is counted so that closing a plugin unloads its library only after calls on other threads have returned; that lets the library's temporary copy be deleted. Counting adds about 1 μs to each call (binary 6.2 μs against 5.3 μs without it, measured back to back). Python on other platforms does not unload the library, so it does not count calls.

### Erlang/OTP (27+)

Erlang uses a **Port-based architecture** rather than in-process FFI. The plugin runs in a separate OS process and communicates via stdin/stdout with `{packet, 4}` framing and JSON wire protocol. This adds IPC overhead per call but provides crash isolation and natural OTP integration.

| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 34 μs | 36 μs |

**Throughput (ops/s):**
| Platform | Binary | JSON |
|----------|--------|------|
| Linux x86 | 29K | 28K |

**Concurrent Throughput (10 BEAM processes):**
| Platform | JSON (ops/s) | Mean Latency |
|----------|--------------|--------------|
| Linux x86 | 96K | 10.4 μs |

The benchmark suite makes 5,000 calls per case, and its results vary by about 15% from run to run. These figures are the medians of seven runs. Run alternately with the code from before the call-path changes, the old code gave the same figures within that spread.

**Why Erlang numbers are higher than other languages:**

The other consumers (C#, Java, Python) use **in-process FFI** — they call directly into the shared library within the same process. Erlang uses an **out-of-process Port** which adds:
- Pipe write (Erlang → Rust port driver)
- JSON decode + plugin call + JSON encode (in the port driver)
- Pipe write (Rust → Erlang)
- JSON decode (in Erlang)

This is a deliberate trade-off: the Port approach gives crash isolation (a plugin crash doesn't take down the BEAM VM), clean OTP supervisor integration, and avoids the complexity of NIF-based FFI. For most applications, ~36 μs per call (28K ops/s sequential, 96K ops/s concurrent) is more than sufficient.

**Note:** Erlang's binary transport speedup (1.1x) is smaller than other languages because binary data is base64-encoded in the JSON wire protocol. The performance benefit comes from skipping JSON serialization *inside the plugin*, not on the wire.

---

## Transport Comparison

### Binary vs JSON Speedup by Language

| Language | Linux x86 | macOS M1 | Windows x86 |
|----------|-----------|----------|-------------|
| C# | 7.1x | 5.9x | 6.4x |
| Java FFM | 4.9x | 4.9x | 4.2x |
| Go (CGo) | 4.5x | 4.5x | — |
| Python | 3.6x | 2.4x | 3.1x |
| Erlang (Port) | 1.1x | — | — |

The speedups are smaller than in 1.0.0 because JSON calls got faster, while binary calls changed little (see [Changes Since 1.0.0](#changes-since-100)).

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

Calls on several threads to one plugin no longer contend with each other in 3.0. For the figures from 1.0.0, see [Changes Since 1.0.0](#changes-since-100); for what changed in the call path, and results from a Rust host on each machine, see [Call Scaling](./CALL_SCALING.md).

### Java FFM (Linux x86, JDK 25)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 2.83M | 571K |
| 4 | 10.7M | 1.69M |
| 8 | 21.7M | 3.18M |
| 16 | 37.9M | 5.08M |

### Java FFM (Windows x86, JDK 25)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 1.95M | 465K |
| 4 | 7.34M | 1.49M |
| 8 | 14.6M | 2.65M |
| 16 | 26.1M | 4.65M |

### Java FFM (macOS M1, JDK 25)

| Threads | Binary (ops/s) | JSON (ops/s) |
|---------|----------------|--------------|
| 1 | 5.52M | 1.10M |
| 4 | 18.9M | 3.64M |
| 8 | 22.9M | 3.88M |

The M1 has 4 performance and 4 efficiency cores. Binary calls keep scaling past 4 threads on the efficiency cores, and JSON calls hold at about 3.6-3.9M. With 1.0.0 on the same JDK, 8 threads made 1.3-1.9M binary calls per second, fewer than one thread.

### Go

| Platform | Benchmark | Latency (per op) | Throughput |
|----------|-----------|------------------|------------|
| Linux x86 (16 cores) | Sequential JSON | 3.25 μs | 308K ops/s |
| Linux x86 (16 cores) | Concurrent JSON (GOMAXPROCS=16) | 345 ns/op | 2.90M ops/s |
| macOS M1 (8 cores) | Sequential JSON | 864 ns | 1.16M ops/s |
| macOS M1 (8 cores) | Concurrent JSON (GOMAXPROCS=8) | 279 ns/op | 3.58M ops/s |

Concurrent calls give 9.4x the sequential throughput on Linux and 3.1x on the M1. Before 3.0 they gave 2-5x and 1.2x, and on Linux the results fell into two groups from run to run; they no longer do.

### C# Concurrent (100 parallel tasks)

| Platform | Binary | JSON | Binary Advantage |
|----------|--------|------|------------------|
| Linux x86 | 54.9 μs | 67.0 μs | 18% faster |
| macOS M1 | 31.7 μs | 47.7 μs | 34% faster |
| Windows x86 | 63.0 μs | 100.2 μs | 37% faster |

---

## Changes Since 1.0.0

Both versions were measured on the same machines. On Linux and Windows, 1.0.0's figures are those measured for its release, and 3.0.0 mostly ran on newer runtimes. On macOS, both versions were measured back to back on the same runtimes, so those rows show only what changed in rustbridge. The Runtime column gives the version for 1.0.0 → 3.0.0, or one version where both used the same.

### Single Calls

Time per call, 1.0.0 → 3.0.0:

| Platform | Language | Binary | JSON | Runtime |
|----------|----------|--------|------|---------|
| Linux x86 | C# | 259 → 224 ns | 2.38 → 1.58 μs | .NET 8 → 10 |
| Linux x86 | Java FFM | 366 → 359 ns | 2.20 → 1.75 μs | JDK 25 |
| Linux x86 | Go (CGo) | 862 → 729 ns | 5.68 → 3.25 μs | Go 1.25 → 1.27 |
| Linux x86 | Python | 4.83 → 5.1 μs | 24.8 → 18.5 μs | Python 3.12 |
| Linux x86 | Erlang (Port) | 25.6 → 34 μs | 36.7 → 36 μs | OTP 27 → 28 |
| macOS M1 | C# | 125 → 123 ns | 937 → 726 ns | .NET 10 |
| macOS M1 | Java FFM | 179 → 182 ns | 888 → 890 ns | JDK 25 |
| macOS M1 | Go (CGo) | 204 → 194 ns | 1.09 μs → 864 ns | Go 1.27 |
| macOS M1 | Python | 2.68 → 2.84 μs | 12.7 → 6.75 μs | Python 3.14 |
| Windows x86 | C# | 305 → 249 ns | 2.52 → 1.60 μs | .NET 8 → 10 |
| Windows x86 | Java FFM | 667 → 708 ns | 3.26 → 2.56 μs | JDK 21 |
| Windows x86 | Python | 5.66 → 7.0 μs | 27 → 21.6 μs | Python 3.13 |

Windows Java on JDK 25 takes 525 ns per binary call and 2.19 μs per JSON call.

Larger JSON payloads gained more. On the M1, a Python call with about 1 KB took 123 μs in 1.0.0 and 10.7 μs in 3.0.0, and one with about 100 KB 12.5 ms and 378 μs: 1.0.0 copied responses one byte at a time. A Go call with about 1 KB went from 3.94 to 3.30 μs.

### Calls on Several Threads

| Platform | Benchmark | 1.0.0 | 3.0.0 |
|----------|-----------|-------|-------|
| Linux x86 | Java FFM binary, 8 threads (JDK 25) | 3.00M ops/s | 21.7M ops/s |
| Linux x86 | Java FFM JSON, 8 threads (JDK 25) | 1.67M ops/s | 3.18M ops/s |
| Linux x86 | Go concurrent JSON (GOMAXPROCS=16) | 939K ops/s | 2.90M ops/s |
| macOS M1 | Java FFM binary, 8 threads (JDK 25) | 1.3-1.9M ops/s | 22.9M ops/s |
| macOS M1 | Java FFM JSON, 8 threads (JDK 25) | 2.0M ops/s | 3.88M ops/s |
| macOS M1 | Go concurrent JSON (GOMAXPROCS=8) | 1.08M ops/s | 3.58M ops/s |
| Linux x86 | C# 100 tasks, binary / JSON | ~70 / ~125 μs | 54.9 / 67.0 μs |
| macOS M1 | C# 100 tasks, binary / JSON | 34.1 / 129.4 μs | 31.7 / 47.7 μs |
| Windows x86 | C# 100 tasks, binary / JSON | 71.3 / 128.1 μs | 63.0 / 100.2 μs |
| Linux x86 | Erlang, 10 BEAM processes, JSON | 96K ops/s | 96K ops/s |

In 1.0.0, Java calls with 8 threads made about as many binary calls per second as with one on Linux (3.00M against 2.74M), and fewer on the M1 (1.3-1.9M against 5.5M).

### Why

- **JSON calls are faster on every platform**, partly because a plugin's JSON response is now passed to the host without being parsed and written again. On the M1, on the same runtimes, that saves about 200 ns per call from C# and Go.
- **Java JSON calls on the M1 did not get faster** (888 → 890 ns on JDK 25), unlike C# and Go calls to the same plugin. The Java package reads responses the same way in both versions. A likely cause, not verified: 3.0.0's Java package uses Jackson 3.1 in place of Jackson 2.18, and Jackson parses and writes each response envelope on the host. If that takes about 200 ns longer, it cancels what the plugin saves. The Linux and Windows Java JSON figures for 1.0.0 were measured for its release, not back to back, so their gains may include other changes.
- **Calls on several threads no longer contend.** In 1.0.0, every call wrote to a few cache lines shared by all threads, and the Java package acquired a shared arena's session on every downcall. On a CPU with several L3 caches, such as the Threadripper, calls got slower as threads were added. [Call Scaling](./CALL_SCALING.md) has the details. These changes made little difference to calls on a single thread.
- **Binary calls changed little.** On the M1, on the same Python, 3.0.0 takes about as long per binary call as 1.0.0 (2.84 against 2.68 μs; single runs of either range from 2.3 to 2.9 μs). The slowdown shown before for macOS compared Python 3.10 with 3.14. On Windows, Python binary calls are slower: closing a plugin now unloads its library once calls on other threads have returned. Counting those calls costs about 1 μs each; without it, a binary call takes 5.3 μs.
- **Newer runtimes account for part of the change.** For example, the 1.0.0 plugin takes 3.6 μs per Go JSON call with Go 1.27, against 5.68 μs measured with Go 1.25; the 3.0.0 plugin takes 3.1-3.4 μs. On the M1, Java binary calls take about 180 ns on JDK 25 in both versions, against about 375 ns on JDK 22. Compare versions on the same runtime before you credit a change to rustbridge.
- **Erlang binary calls are slower, but not because of rustbridge.** On OTP 28, the whole 1.0.0 stack (Erlang code, port driver and plugin) takes as long per binary call as 3.0.0 (31-35 μs from run to run), against 25.6 μs measured on OTP 27. With the same setup, 3.0.0 JSON calls are 10-20% faster than 1.0.0.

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
| Lowest latency | macOS on Apple Silicon (measured on an M1) |
| Best x86 performance | Linux |
| Windows required | Expect calls to take up to 46% longer than on Linux |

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
- **Measured:** 2026-12-06, at commit `00e6c35`
- **OS:** Ubuntu 24.04.5 LTS (kernel 6.8.0-146-generic)
- **CPU:** AMD Ryzen Threadripper 1950X (16 cores)
- **Runtimes:** .NET 10.0.15, JDK 21.0.13.1 and 25.0.5.1 (Eclipse Temurin), Go 1.27.4, Python 3.12.3, Erlang/OTP 28

### Windows (x86-64), rustbridge 3.0.0
- **Measured:** 2026-12-06, at commit `277eaa5`
- **OS:** Windows 11 Home 24H2 (10.0.26100.9711)
- **CPU:** AMD Ryzen Threadripper 1950X (16 cores), the same machine as Linux
- **Runtimes:** .NET 10.0.15, JDK 21.0.9 and 25.0.5.1 (Eclipse Temurin), Python 3.13.14

### macOS (ARM64), rustbridge 3.0.0 and 1.0.0
- **Measured:** 2026-12-06, 3.0.0 at commit `81fafb2` and 1.0.0 at tag `v1.0.0`, alternating between them: C# and Java twice each, Go twice with `-count=5`, Python five times
- **OS:** macOS 27.2.1, on AC power
- **CPU:** Apple M1 (8 cores: 4P + 4E)
- **Runtimes:** .NET 10.0.15, JDK 25.0.5.1 (Eclipse Temurin), Go 1.27.4, Python 3.14.10
- **1.0.0 harness:** built for .NET 10 with warnings not treated as errors, and with 3.0.0's `rustbridge-benchmarks/build.gradle.kts`, so that JMH runs 1.0.0's Java 22 classes on JDK 25. The benchmarks themselves and the libraries are 1.0.0's

---

## Historical Notes

### Changes in v3.0.0
- **Results compared with 1.0.0:** see [Changes Since 1.0.0](#changes-since-100)
- **Java on JDK 21 and 25:** the benchmarks now build for either, with `-PbenchmarkJava`
- **macOS on JDK 25**, as Linux and Windows, in place of JDK 22; and 1.0.0 measured again on the same runtimes

### Changes in v1.0.0
- **JNI Removed:** Java integration now uses FFM exclusively (Java 21+)
- **Simplified Setup:** No native library compilation required for Java
- **Performance Improved:** JDK 25 FFM is 28% faster than JDK 21 preview

### Archived Data
Previous benchmark data including JNI comparisons is available in the git history.
