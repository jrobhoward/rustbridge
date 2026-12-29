# rustbridge Architecture

This document describes the architecture of rustbridge, the design decisions made, and the tradeoffs considered.

## Overview

rustbridge is a framework for building Rust shared libraries callable from other programming languages (Java, Kotlin, C#, Python, Go, Erlang, and Rust). It provides a high-level abstraction over the C ABI, handling:

- OSGI-like plugin lifecycle management
- Mandatory async runtime (Tokio) for all plugin code
- FFI logging callbacks that route Rust `tracing` to host loggers
- JSON-based data transport with optional binary transport for performance-critical paths
- Multi-platform bundle format (`.rbp`) with optional cryptographic signing

```mermaid
flowchart TB
    subgraph Host["Host Language (Java/Kotlin/C#/Python/Rust)"]
        HL[Host Application]
        LB[Language Bindings]
        BL[BundleLoader]
    end

    subgraph FFI["FFI Boundary (C ABI)"]
        EXP[C Exports<br/>plugin_init, plugin_call,<br/>plugin_shutdown, etc.]
        BUF[FfiBuffer<br/>Memory Transport]
        PG[Panic Guard<br/>catch_unwind]
    end

    subgraph Rust["Rust Runtime"]
        HM[PluginHandleManager]
        PH[PluginHandle]
        AB[AsyncBridge]
        RT[Tokio Runtime]
        LG[Logging Layer]
    end

    subgraph Plugin["Plugin Implementation"]
        PL[Plugin Trait]
        LC[PluginContext]
    end

    HL --> LB
    LB --> BL
    BL -->|dlopen| EXP
    LB --> EXP
    EXP --> PG
    PG --> HM
    HM --> PH
    PH --> AB
    AB -->|enters context| RT
    AB -->|polls on calling thread| PL
    RT -.->|spawned tasks| PL
    PL --> LC
    LG -.->|callback| LB
```

## Version Requirements

| Component | Minimum Version |
|-----------|----------------|
| Rust | 1.95 (Edition 2024) |
| Java (FFM) | 21+ (22+ recommended) |
| .NET | 8.0+ |
| Python | 3.11+ |
| Go | 1.26+ (Tier 2) |
| Erlang/OTP | 27+ (Tier 2) |

## Crate Architecture

The framework is organized as a Rust workspace with layered crates:

```mermaid
flowchart BT
    subgraph Core["Core Layer"]
        RC[rustbridge-core<br/>Traits, Types, Errors]
        RT[rustbridge-transport<br/>JSON/Binary Codec]
    end

    subgraph Runtime["Runtime Layer"]
        RR[rustbridge-runtime<br/>Tokio Integration]
        RL[rustbridge-logging<br/>FFI Log Callbacks]
    end

    subgraph FFI["FFI Layer"]
        RF[rustbridge-ffi<br/>C ABI Exports]
    end

    subgraph Tooling["Tooling Layer"]
        RM[rustbridge-macros<br/>Proc Macros]
        RB[rustbridge-bundle<br/>.rbp Format]
        CLI[rustbridge-cli<br/>Build Tool]
    end

    subgraph Facade["Facade"]
        RST[rustbridge<br/>Re-exports]
    end

    RC --> RR
    RC --> RT
    RT --> RF
    RL --> RF
    RR --> RF
    RC --> RM
    RC --> RB
    RB --> CLI

    RF --> RST
    RM --> RST
    RC --> RST
```

### Crate Responsibilities

| Crate | Purpose | Key Types |
|-------|---------|-----------|
| **rustbridge-core** | Core abstractions | `Plugin`, `PluginFactory`, `LifecycleState`, `PluginError`, `PluginConfig` |
| **rustbridge-transport** | Serialization | `Codec`, `JsonCodec`, `RequestEnvelope`, `ResponseEnvelope` |
| **rustbridge-runtime** | Async execution | `AsyncRuntime`, `AsyncBridge`, `ShutdownSignal` |
| **rustbridge-logging** | Log forwarding | `init_logging`, `LogCallbackManager` |
| **rustbridge-ffi** | C ABI exports | `FfiBuffer`, `PluginHandle`, `RbString`, `RbBytes`, FFI functions |
| **rustbridge-macros** | Code generation | `#[derive(Message)]`, `rustbridge_entry!` |
| **rustbridge-cli** | Build tooling | `new`, `pack`, `promote`, `bundle create/combine/slim/list/extract`, `keygen`, `generate-header` |
| **rustbridge-bundle** | Bundle handling | `BundleBuilder`, `BundleLoader`, `Manifest`, minisign verification |
| **rustbridge-consumer** | Rust consumer | `NativePluginLoader`, `NativePlugin`, bundle loading for Rust hosts |
| **rustbridge** | Facade crate | Re-exports common types for plugin authors |

## Plugin Lifecycle

Plugins follow an OSGI-inspired lifecycle state machine:

```mermaid
stateDiagram-v2
    [*] --> Installed: plugin_create()

    Installed --> Starting: plugin_init()
    Starting --> Active: on_start() success
    Starting --> Failed: on_start() error

    Active --> Stopping: plugin_shutdown()
    Active --> Failed: plugin_call() panic
    Stopping --> Stopped: on_stop() complete
    Stopping --> Failed: on_stop() error

    Stopped --> Starting: restart
    Failed --> [*]: cleanup

    Active --> Active: plugin_call()
```

### State Descriptions

| State | Description | Allowed Operations |
|-------|-------------|-------------------|
| **Installed** | Plugin created, not initialized | `plugin_init()` |
| **Starting** | Initializing runtime and resources | Wait |
| **Active** | Ready to handle requests | `plugin_call()`, `plugin_shutdown()` |
| **Stopping** | Graceful shutdown in progress | Wait |
| **Stopped** | Shutdown complete | Restart or cleanup |
| **Failed** | Error occurred | Cleanup only |

## Request/Response Flow

```mermaid
sequenceDiagram
    participant H as Host
    participant F as FFI Layer
    participant R as Runtime
    participant P as Plugin

    H->>F: plugin_call(handle, "user.create", json)
    F->>F: Validate inputs
    F->>F: Look up handle, acquire request permit
    F->>R: AsyncBridge::call_sync()
    R->>P: handle_request("user.create", payload)
    P->>P: Deserialize, process, serialize
    P-->>R: Result<Vec<u8>>
    R-->>F: Result<Vec<u8>>
    F->>F: Create FfiBuffer
    F-->>H: FfiBuffer { data, len, error_code }
    H->>H: Copy data to managed heap
    H->>F: plugin_free_buffer(buffer)
    F->>F: Deallocate
```

## Concurrency Limits and Backpressure

rustbridge provides built-in protection against memory exhaustion under high concurrent request loads through configurable concurrency limits.

### Configuration

The `max_concurrent_ops` field in `PluginConfig` controls the maximum number of concurrent JSON requests (`plugin_call`). Binary calls (`plugin_call_raw`) are not limited or counted:

- **Limited mode (`max_concurrent_ops > 0`)**: Enforces a hard limit on concurrent JSON requests (default: 1000)
- **Unlimited mode (`max_concurrent_ops = 0`)**: No limit enforced

```rust
let config = PluginConfig::default().with_max_concurrent_ops(100);
```

### Implementation

The concurrency limit is enforced by a `RequestLimiter` in `PluginHandle` (`rustbridge-ffi/src/limiter.rs`):

```rust
pub struct PluginHandle {
    // ... other fields
    request_limiter: Option<RequestLimiter>,
    rejected_requests: AtomicU64,
}
```

Permits are spread over per-thread slots, each on its own cache line. A request takes a permit from its thread's slot and returns it there; an empty slot refills from a shared pool, and a request takes from other slots before it is refused. Every permit is always in one place, so the limit is never exceeded. See [Call Scaling](./CALL_SCALING.md).

**Request flow with concurrency limiting:**

1. `PluginHandle::call()` attempts to acquire a permit using `try_acquire()`
2. If successful, the request proceeds and the permit is held during execution
3. If failed (limit exceeded), returns `PluginError::TooManyRequests` immediately
4. Permit is automatically released when dropped (success or error path)

**Key design decisions:**

- **Non-blocking (`try_acquire`)**: Provides immediate backpressure instead of queuing/blocking
- **Fail-fast**: Callers receive errors immediately when capacity is exceeded
- **No queuing**: Prevents unbounded memory growth from queued requests
- **RAII permits**: Automatic cleanup ensures permits are always released

### Error Handling

When the concurrency limit is exceeded:

1. **Rust**: Returns `PluginError::TooManyRequests` (error code 13)
2. **FFI**: Returns error envelope with code 13
3. **Host Languages**: Throws `PluginException` with error code 13
4. **Metrics**: `rejected_requests` counter is incremented

Callers should implement retry with backoff or load shedding strategies.

### Trade-offs

**Why try_acquire() instead of blocking acquire():**
- Immediate backpressure (fail fast)
- No thread starvation from waiting
- Caller decides retry strategy
- Simpler reasoning about resource usage

**Why per-thread slots instead of a semaphore or an atomic counter:**
- Tokio's semaphore takes a mutex on every release: with 16 threads, JSON calls fell to a fifth of the 8-thread rate
- A single atomic counter is written by every request, so the cache line moves between cores on every call (5-11% slower than no limit with 8-16 threads)
- Per-thread slots cost the same as no limit
- Trade-off: a request near the limit can be refused while a permit moves between a slot and the pool

### Tuning Recommendations

1. **Start with defaults**: The default limit of 1000 is suitable for most applications
2. **Monitor rejection rate**: High rejection rates indicate undersized limits or overload
3. **Consider request latency**: Slower requests need lower limits to prevent memory exhaustion
4. **Profile memory usage**: Set limits based on measured per-request memory consumption
5. **Use unlimited mode (0) only**: When you have external rate limiting or for low-traffic scenarios

## Memory Management

rustbridge uses a **"Rust allocates, host frees"** pattern for memory safety:

```mermaid
flowchart LR
    subgraph Rust["Rust (Native Heap)"]
        A[Allocate FfiBuffer]
        D[Deallocate on free]
    end

    subgraph FFI["FFI Boundary"]
        B[Return FfiBuffer pointer]
        F[plugin_free_buffer]
    end

    subgraph Host["Host (Managed Heap)"]
        C[Copy data]
        M[Managed memory]
    end

    A --> B
    B --> C
    C --> M
    M --> F
    F --> D
```

### FfiBuffer Structure

```rust
#[repr(C)]
pub struct FfiBuffer {
    pub data: *mut u8,      // Pointer to Rust-allocated data
    pub len: usize,         // Data length in bytes
    pub capacity: usize,    // Allocation capacity
    pub error_code: u32,    // 0 = success, non-zero = error
}
```

### Memory Safety Guarantees

1. **Single ownership**: Rust owns native memory until `plugin_free_buffer()` is called
2. **No double-free**: Buffer tracks whether it's been freed
3. **No use-after-free**: Host must copy data before freeing
4. **Thread safety**: Buffer operations are not thread-safe; host must synchronize

### C ABI Exports

| Function | Purpose |
|----------|---------|
| `plugin_create()` | Create plugin instance (default config) |
| `plugin_create_with_config(json, len)` | Create with configuration |
| `plugin_init(handle, config_json, len, log_callback)` | Initialize plugin, start lifecycle |
| `plugin_call(handle, type_tag, request, len)` | Synchronous request dispatch |
| `plugin_shutdown(handle)` | Graceful shutdown with timeout |
| `plugin_get_state(handle)` | Query current lifecycle state |
| `plugin_set_log_level(handle, level)` | Dynamic log level adjustment |
| `plugin_get_rejected_count(handle)` | Rate limiting statistics |
| `plugin_free_buffer(buffer)` | Deallocate response memory |

### Binary Transport Types

For high-performance scenarios, rustbridge provides zero-copy binary types:

| Type | Ownership | Purpose |
|------|-----------|---------|
| `RbString` | Borrowed | UTF-8 string reference (caller-owned) |
| `RbBytes` | Borrowed | Binary data reference (caller-owned) |
| `RbResponse` | Rust-owned | Binary response struct |

### Panic Safety

All FFI entry points are wrapped with `catch_unwind`:

```rust
pub unsafe extern "C" fn plugin_call(...) -> FfiBuffer {
    catch_panic(handle_opt, || {
        // Actual implementation
    })
}
```

- Panics return `FfiBuffer` with error code 11 (Internal)
- Plugin state transitions to Failed
- Host application continues running (no crash)

## Async Runtime Integration

All plugins include a mandatory Tokio runtime:

```mermaid
flowchart TB
    subgraph FFI["FFI Thread"]
        FC[plugin_call]
        AB[AsyncBridge]
    end

    subgraph Tokio["Tokio Runtime"]
        RT[Runtime]
        W1[Worker 1]
        W2[Worker 2]
        W3[Worker N]
    end

    subgraph Plugin["Plugin"]
        HR[handle_request]
        AS[async operations]
    end

    FC --> AB
    AB -->|enters context| RT
    AB -->|polls on calling thread| HR
    RT --> W1 & W2 & W3
    HR --> AS
    AS -.->|spawned tasks, timers, I/O| W1
    HR -.->|result| AB
```

### AsyncBridge

The `AsyncBridge` adapts synchronous FFI calls to the async plugin API:

```rust
impl AsyncBridge {
    // Execute async code from sync FFI context
    pub fn call_sync<F, T>(&self, future: F) -> T
    where
        F: Future<Output = T>,
    {
        // Enters the runtime's context and polls the future on this thread,
        // parking it while the future waits (see "Calls on Many Threads")
        self.runtime.run_on_caller(future)
    }

    // With timeout support
    pub fn call_sync_timeout<F, T>(&self, future: F, duration: Duration) -> Result<T, Timeout>;

    // Fire-and-forget spawn
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>;
}
```

A JSON call's handler runs on the host thread that made the call, inside the runtime's context, so `tokio::spawn`, timers and I/O work in it. Tasks it spawns run on the runtime's workers. On the runtime's own threads, calls use `block_in_place` around Tokio's `block_on`. A worker's other tasks run on another thread meanwhile, so a host's log callback that runs on a worker can call the plugin again.

### Design Decision: Calls on Many Threads

**Problem**: Calls from many host threads to one plugin contended for a few cache lines that every call wrote: the handle map's lock and the handle's reference count, the concurrency semaphore's mutex, and the mutex and reference counts in Tokio's `block_on`. On a 16-core Threadripper, two threads on different dies made fewer calls than one.

**Decision**: The per-call path writes only cache lines that belong to the calling thread. Handles and binary handlers are in immutable tables behind an `AtomicPtr`, replaced on the rare register or remove; calls count themselves in per-thread slots; the limiter keeps its permits in the same slots; and JSON calls are polled on the calling thread after one context enter instead of going through `block_on`. Binary calls now scale almost linearly (86M per second with 16 threads), and JSON calls 9.4x.

**Alternatives rejected**: per-thread caches of the handle, raw pointers as handles, keeping threads inside the runtime context between calls, and a synchronous handler API. They were faster or simpler, but leaked memory, lost validation or changed behaviour. See [Call Scaling](./CALL_SCALING.md) for the measurements, the alternatives and what remains.

### Design Decision: Mandatory Async

**Tradeoff considered**: Optional vs mandatory async runtime

| Approach | Pros | Cons |
|----------|------|------|
| **Optional async** | Smaller binary for sync-only plugins | Complex API, two code paths |
| **Mandatory async** | Simpler API, consistent behavior | ~2MB binary overhead |

**Decision**: Mandatory async. The consistency and simplicity outweigh the binary size cost. Modern applications typically need async I/O anyway.

## Logging Architecture

Logs flow from Rust's `tracing` ecosystem to the host language via callbacks:

```mermaid
flowchart LR
    subgraph Rust["Rust"]
        T[tracing macros]
        L[FfiLoggingLayer]
        M[LogCallbackManager]
    end

    subgraph FFI["FFI"]
        CB[Log Callback]
    end

    subgraph Host["Host"]
        HL[Host Logger]
    end

    T --> L
    L --> M
    M --> CB
    CB --> HL
```

### Log Level Mapping

| Rust Level | Numeric | Description |
|------------|---------|-------------|
| Trace | 0 | Very detailed debugging |
| Debug | 1 | Debugging information |
| Info | 2 | General information |
| Warn | 3 | Warnings |
| Error | 4 | Errors |
| Off | 5 | Logging disabled |

### Design Decision: Callback vs Queue

**Tradeoff considered**: Synchronous callbacks vs async log queue

| Approach | Pros | Cons |
|----------|------|------|
| **Callbacks** | Immediate delivery, simple | Can block Rust if host is slow |
| **Queue** | Non-blocking, buffered | Complexity, potential log loss |

**Decision**: Synchronous callbacks. Logging should be immediate for debugging. Hosts can implement buffering if needed.

## Transport Layer

### JSON-Based Protocol

**Request Envelope:**
```json
{
    "type_tag": "user.create",
    "payload": {"username": "alice", "email": "alice@example.com"},
    "request_id": 12345,
    "correlation_id": "trace-abc-123"
}
```

**Success Response:**
```json
{
    "status": "success",
    "payload": {"user_id": "uuid-123", "created_at": "2025-01-30T12:00:00Z"}
}
```

**Error Response:**
```json
{
    "status": "error",
    "error_code": 7,
    "error_message": "Invalid email format"
}
```

### Binary Transport (High-Performance)

For performance-critical paths, plugins can register binary handlers that exchange `#[repr(C)]` structs as bytes:

```rust
use rustbridge::{PluginHandle, PluginResult, register_binary_handler};

// Register handler with numeric message ID, for example in `on_start`
register_binary_handler(MSG_ECHO, handle_echo_raw);

// Receives the request struct's bytes and returns the response struct's bytes,
// with no JSON in between
fn handle_echo_raw(_handle: &PluginHandle, request: &[u8]) -> PluginResult<Vec<u8>> {
    // ...
}
```

See [Transport](./TRANSPORT.md#registering-binary-handlers) for a complete handler.

### Design Decision: JSON vs Binary

**Tradeoff considered**: JSON vs MessagePack vs Protocol Buffers

| Format | Pros | Cons |
|--------|------|------|
| **JSON** | Universal, debuggable, no schema | Larger, slower |
| **MessagePack** | Compact, fast, schema-optional | Less debuggable |
| **Protobuf** | Very compact, typed | Requires schema, complex |

**Decision**: JSON as primary format with optional binary. Debuggability and universal support are critical for a framework targeting multiple languages. Binary transport available for hot paths.

## Host Language Integration

All language bindings share a common pattern:

1. **Bundle loading** - Extract platform-appropriate native library from `.rbp`
2. **Symbol resolution** - Load C ABI function pointers
3. **Memory management** - Copy FFI buffers to managed memory, call free
4. **Type mapping** - Convert language types to/from JSON or binary
5. **Lifecycle wrapping** - Implement `Closeable`/context manager patterns

### Java/Kotlin Integration

```mermaid
flowchart TB
    subgraph Java["Java Application"]
        APP[Application Code]
        PI[Plugin Interface]
    end

    subgraph FFM["FFM (Java 21+)"]
        FL[FfmPluginLoader]
        FP[FfmPlugin]
        NB[NativeBindings]
    end

    APP --> PI
    PI --> FL
    FL --> FP --> NB
```

| Module | Java Version | Technology |
|--------|--------------|------------|
| `rustbridge-ffm` | 21+ | Foreign Function & Memory API |
| `rustbridge-kotlin` | 21+ | Kotlin DSL extensions |

> **Note**: Java 21 requires `--enable-preview` flag. Java 22+ is recommended for stable FFM APIs.

**Usage:**
```java
try (var plugin = FfmPluginLoader.load("libmyplugin.so")) {
    var response = plugin.call("echo", "{\"message\": \"hello\"}");
    // plugin automatically closed
}
```

### C# Integration (.NET 8.0+)

Uses P/Invoke for native interop:

| Project | Purpose |
|---------|---------|
| `RustBridge.Core` | Interfaces (`IPlugin`), types, enums |
| `RustBridge.Native` | P/Invoke wrapper, `NativePluginLoader` |

**Usage:**
```csharp
using var plugin = NativePluginLoader.Load("myplugin.dll");
var response = plugin.Call("echo", "{\"message\": \"hello\"}");
```

### Python Integration (3.11+)

Uses `ctypes` for FFI:

| Module | Purpose |
|--------|---------|
| `rustbridge.core` | Types: `LogLevel`, `LifecycleState`, `PluginConfig` |
| `rustbridge.native` | `NativePluginLoader`, `NativePlugin` |

**Usage:**
```python
with NativePluginLoader.load("libmyplugin.so") as plugin:
    response = plugin.call("echo", '{"message": "hello"}')
```

### Rust Integration (Consumer)

Uses `libloading` for dynamic library loading:

| Crate | Purpose |
|-------|---------|
| `rustbridge-consumer` | `NativePluginLoader`, `NativePlugin`, bundle loading |

**Usage:**
```rust
use rustbridge_consumer::{NativePluginLoader, ConsumerResult};

fn main() -> ConsumerResult<()> {
    let plugin = NativePluginLoader::load("libmyplugin.so")?;
    let response = plugin.call("echo", r#"{"message": "hello"}"#)?;
    plugin.shutdown()?;
    Ok(())
}
```

Or with bundle loading and signature verification:
```rust
let plugin = NativePluginLoader::load_bundle_with_config(
    "myplugin-1.0.0.rbp",
    &PluginConfig::default(),
    None,   // log callback
    SignatureCheck::TrustedKey("U0..."),  // SLH-DSA ("U0...") or Ed25519 ("RW...") key
)?;
```

### Go Integration (1.26+)

Uses CGo with dlopen/dlsym for direct in-process FFI:

| Module | Purpose |
|--------|---------|
| `rustbridge-go` | Go module with `Plugin`, `Load()`, `Call()`, `CallRaw()` |

**Usage:**
```go
plugin, err := rustbridge.Load("libmyplugin.so")
if err != nil {
    log.Fatal(err)
}
defer plugin.Close()

response, err := plugin.Call("echo", `{"message": "hello"}`)
```

Go provides goroutine-safe concurrent access (calls run at once without a lock; `Close` waits for calls in progress before it unloads the library), functional options configuration, and `log/slog` adapter for log callbacks.

### Erlang Integration (OTP 27+)

Uses a **Port-based architecture** — the plugin runs in a separate OS process and communicates via stdin/stdout with JSON wire protocol. This provides crash isolation (a plugin crash doesn't take down the BEAM VM) and natural OTP supervision.

| Module | Purpose |
|--------|---------|
| `rustbridge_plugin` | gen_server wrapping Port communication |
| `rustbridge_sup` | OTP supervisor for plugin processes |
| `rustbridge-port-driver` | Rust binary bridging Port I/O to FFI |

**Usage:**
```erlang
{ok, Plugin} = rustbridge_plugin:start_link("/path/to/libmyplugin.so",
    #plugin_config{log_level = info}),
{ok, Response} = rustbridge_plugin:call(Plugin, <<"echo">>, <<"{\"message\": \"hello\"}">>),
rustbridge_plugin:shutdown(Plugin).
```

## Language Support Tiers

| Tier | Languages | Support Level |
|------|-----------|---------------|
| **Tier 1** | Java, C#, Python | Full support, tested on Linux/macOS/Windows, prioritized for bug fixes |
| **Tier 2** | Go, Erlang | Expected to work, tested on Linux, community contributions welcome, lower priority for bug fixes |

**Tier 1** languages have complete CI coverage across all supported platforms, published integration tests, and are the primary focus for new features and bug fixes.

**Tier 2** languages are expected to work and have documentation and tests, but not all OS + language permutations have been validated. Bug reports are welcome; fixes may be community-driven.

### Feature Support Matrix

All consumer languages implement the same core feature set. The Rust consumer uses `libloading` for direct in-process FFI. Java/Kotlin uses the Foreign Function & Memory API (FFM). C# uses P/Invoke. Python uses `ctypes`. Go uses CGo with `dlopen`. Erlang uses an OTP Port with a Rust port-driver binary.

| Feature | Rust | Java/Kotlin | C# | Python | Go | Erlang |
|---------|:----:|:-----------:|:--:|:------:|:--:|:------:|
| JSON transport | Yes | Yes | Yes | Yes | Yes | Yes |
| Binary transport | Yes | Yes | Yes | Yes | Yes | Yes |
| Plugin config | Yes | Yes | Yes | Yes | Yes | Yes |
| Bundle loading (.rbp) | Yes | Yes | Yes | Yes | Yes | Yes |
| Bundle variant selection | Yes | Yes | Yes | Yes | Yes | Yes |
| Signature verification (minisign: Ed25519, SLH-DSA) | Yes | Yes | Yes | Yes | Yes | Yes |
| Logging callbacks | Yes | Yes | Yes | Yes | Yes | Yes |
| Dynamic log level | Yes | Yes | Yes | Yes | Yes | Yes |
| Lifecycle management | Yes | Yes | Yes | Yes | Yes | Yes |
| Rejected request counting | Yes | Yes | Yes | Yes | Yes | Yes |
| Typed call helpers | Yes | Yes | Yes | Yes | Yes | — |
| Async / coroutine extensions | — | Yes (Kotlin) | — | — | — | — |
| Auto-cleanup (Closeable / context manager / defer) | Drop | AutoCloseable | IDisposable | `with` statement | `defer Close()` | `gen_server` stop |
| OTP supervisor integration | — | — | — | — | — | Yes |

**Notes:**
- "Typed call helpers" provide automatic serialization/deserialization of request and response types. Erlang uses raw JSON binaries.
- Kotlin adds suspend function variants (`callAsync`, `callAsyncResult`) for coroutine integration. Other languages handle concurrency through threads or goroutines.
- Erlang's Port-based architecture provides crash isolation — a plugin failure does not bring down the BEAM VM.

## Bundle Format (.rbp)

### Structure

```
my-plugin-1.0.0.rbp (ZIP archive)
├── manifest.json                    # Plugin metadata & checksums
├── lib/
│   ├── linux-x86_64/
│   │   ├── release/libmyplugin.so
│   │   └── debug/libmyplugin.so    # Optional debug variant
│   ├── linux-aarch64/
│   │   └── release/libmyplugin.so
│   ├── darwin-x86_64/
│   │   └── release/libmyplugin.dylib
│   ├── darwin-aarch64/
│   │   └── release/libmyplugin.dylib
│   └── windows-x86_64/
│       └── release/myplugin.dll
├── schema/                          # Optional schemas
│   ├── messages.json                # JSON Schema
│   └── messages.h                   # C headers
├── manifest.json.minisig            # Optional signature (Ed25519)
└── manifest.json.minisig2           # Optional signature (SLH-DSA)
```

### Manifest Schema

```json
{
    "bundle_version": "1.0",
    "plugin": {
        "name": "my-plugin",
        "version": "1.0.0",
        "description": "Example plugin",
        "authors": ["Author Name"],
        "license": "MIT"
    },
    "platforms": {
        "linux-x86_64": {
            "variants": {
                "release": {
                    "library": "lib/linux-x86_64/release/libmyplugin.so",
                    "checksum": "sha256:abc123..."
                }
            }
        }
    },
    "public_key": "RWQ...",
    "slh_dsa_public_key": "U0...",
    "build_info": {
        "timestamp": "2025-01-30T12:00:00Z",
        "commit": "abc123",
        "builder": "rustbridge-cli 1.0.0"
    }
}
```

### Supported Platforms

| Platform | Library Extension | Library Prefix |
|----------|------------------|----------------|
| `linux-x86_64` | `.so` | `lib` |
| `linux-aarch64` | `.so` | `lib` |
| `darwin-x86_64` | `.dylib` | `lib` |
| `darwin-aarch64` | `.dylib` | `lib` |
| `windows-x86_64` | `.dll` | (none) |
| `windows-aarch64` | `.dll` | (none) |
| `freebsd-x86_64` | `.so` | `lib` |

## Error Handling Strategy

### Error Code Design

All errors map to stable numeric codes for FFI compatibility:

| Code | Variant | Description |
|------|---------|-------------|
| 0 | (Success) | Operation completed successfully |
| 1 | InvalidState | Invalid lifecycle state transition |
| 2 | InitializationFailed | Plugin failed to start |
| 3 | ShutdownFailed | Shutdown did not complete cleanly |
| 4 | ConfigError | Invalid configuration |
| 5 | SerializationError | JSON/binary encoding failed |
| 6 | UnknownMessageType | Unrecognized type_tag |
| 7 | HandlerError | Handler returned an error |
| 8 | RuntimeError | Async runtime error |
| 9 | Cancelled | Operation was cancelled |
| 10 | Timeout | Operation timed out |
| 11 | Internal | Panic or internal error |
| 12 | FfiError | FFI layer error |
| 13 | TooManyRequests | Concurrency limit exceeded |

**Rationale**: Error codes must be stable across versions for host language error handling. Using an enum with explicit numeric mapping ensures backward compatibility.

## Memory Safety Patterns

### Lock Safety

**Rule:** Never call external code while holding a lock.

This includes logging, callbacks, and async operations. The workspace enforces `await_holding_lock = "deny"` at compile time.

```rust
// WRONG
{
    let guard = self.state.lock();
    tracing::info!("State: {:?}", *guard);  // May deadlock!
}

// CORRECT
let state = {
    let guard = self.state.lock();
    *guard  // Copy value
};
tracing::info!("State: {:?}", state);  // Lock released
```

### Thread-Safe Singletons

| Pattern | Type | Usage |
|---------|------|-------|
| `OnceLock<T>` | Single-init | Global managers (PluginHandleManager, LogCallbackManager) |
| `Arc<T>` | Reference counting | Shared plugin instances, runtime handles |
| `AtomicPtr<T>` to an immutable table | Read without a lock | Plugin handles and binary handlers, read on every call |
| `AtomicU8` | Lock-free state | PluginContext lifecycle state |

### Callback Safety

The host may free its log callback once `plugin_shutdown` has returned, if the callback is not still running. Before returning, shutdown joins the plugin's runtime threads, removes the callback if this instance's was the one in use, then waits up to 5 seconds for calls to it that are still running. Joining the runtime threads has no time limit, so a log callback must not wait for the thread that is closing the plugin. [`plugin_shutdown`](./FFI.md#plugin_shutdown) lists everything it waits for.

## Security Considerations

### FFI Boundary Safety

1. **Input validation**: All FFI functions validate pointers before dereferencing
2. **Null handling**: Null pointers return error buffers, never crash
3. **No panics across FFI**: All panics are caught and converted to errors
4. **Bounded operations**: No unbounded allocations from untrusted input

### Memory Safety

1. **No raw pointer arithmetic**: Use safe Rust abstractions
2. **Clear ownership**: "Rust allocates, host frees" pattern
3. **Miri**: CI checks the FFI and runtime code for undefined behaviour

## Plugin Development

### Basic Plugin Structure

```rust
use rustbridge::prelude::*;

#[derive(Default)]
pub struct MyPlugin;

#[async_trait]
impl Plugin for MyPlugin {
    async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
        tracing::info!("Plugin starting");
        Ok(())
    }

    async fn handle_request(
        &self,
        ctx: &PluginContext,
        type_tag: &str,
        payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        match type_tag {
            "echo" => {
                let req: EchoRequest = serde_json::from_slice(payload)?;
                let resp = EchoResponse { message: req.message };
                Ok(serde_json::to_vec(&resp)?)
            }
            _ => Err(PluginError::UnknownMessageType(type_tag.into())),
        }
    }

    async fn on_stop(&self, ctx: &PluginContext) -> PluginResult<()> {
        tracing::info!("Plugin stopping");
        Ok(())
    }
}

// Generate FFI entry points
rustbridge_entry!(MyPlugin::default);
pub use rustbridge::ffi_exports::*;
```

### Message Types with Derive Macro

```rust
#[derive(Serialize, Deserialize, Message)]
#[message(tag = "user.create")]
pub struct CreateUserRequest {
    pub username: String,
    pub email: String,
}

// Generates: CreateUserRequest::type_tag() -> "user.create"
```

### Configuration with PluginFactory

```rust
#[derive(Serialize, Deserialize)]
pub struct MyPluginConfig {
    pub database_url: String,
    pub pool_size: usize,
}

impl PluginFactory for MyPlugin {
    fn create_configured(config: &PluginConfig) -> PluginResult<Self> {
        let my_config: MyPluginConfig = config
            .get("settings")
            .ok_or_else(|| PluginError::ConfigError("missing settings".into()))?;
        Ok(MyPlugin::new(my_config))
    }
}

rustbridge_entry!(MyPlugin::create);
```

## CLI Tool

```bash
# Create new plugin project
rustbridge new my-plugin

# Generate C headers from Rust types
rustbridge generate-header --source src/messages.rs --output include/messages.h

# Generate an SLH-DSA minisign key pair (the public key is written beside it, as signing.pub);
# --algorithm ed25519 makes an Ed25519 key, for loaders before 3.1
rustbridge keygen --output keys/signing.key

# Create bundle (single-platform, auto-detected)
rustbridge pack

# Or create a multi-platform bundle with explicit flags
rustbridge bundle create \
    --name my-plugin \
    --version 1.0.0 \
    --lib linux-x86_64:target/release/libmyplugin.so \
    --lib darwin-aarch64:target/release/libmyplugin.dylib \
    --sign-key keys/signing.key \
    --output dist/my-plugin-1.0.0.rbp

# List a bundle's contents
rustbridge bundle list my-plugin-1.0.0.rbp

# Extract library for current platform
rustbridge bundle extract my-plugin-1.0.0.rbp --output ./lib/
```

## Performance Considerations

### Overhead Sources

| Operation | Overhead | Mitigation |
|-----------|----------|------------|
| JSON serialization | ~1-10μs | Optional binary transport |
| FFI call | ~10-100ns | Batch operations if needed |
| Tokio runtime | ~2MB memory | Shared across requests |
| Log callbacks | ~1μs | Level filtering |

### Optimization Opportunities

1. **Batch requests**: Combine multiple operations in one call
2. **Binary transport**: Use `#[repr(C)]` structs for hot paths
3. **Arena allocation**: Reuse buffers for repeated calls
4. **Log level filtering**: Filter in Rust before callback

## Current Limitations

### Plugin Reload and Multiple Instances

**Plugin Reload**: Possible but Not Recommended
- Nothing in rustbridge intentionally prevents or prohibits unloading and reloading plugins
- The framework cleans up all framework-managed state during shutdown
- However, dynamic library unloading is inherently fragile (global state, background threads, third-party library side effects)
- Load each plugin once and keep it open. Loading the same bundle repeatedly uses more memory and file descriptors each time, and unloading a library can crash the host on Linux. See [Known Issues](./PLUGIN_LIFECYCLE.md#known-issues)
- **Recommendation:** Prefer restarting the process over dynamic reload. See [PLUGIN_LIFECYCLE.md](./PLUGIN_LIFECYCLE.md#plugin-unloading-and-reloading) for details

**Multiple Plugin Instances**: One Instance Per Library Recommended

Different plugin libraries loaded into one process are independent: each has its own copy of rustbridge, and so its own logging. Instances of the *same* library (loaded more than once, which the operating system maps to one copy) share its logging infrastructure:

**What's Shared by Instances of One Library:**
- Log callback function pointer (the library's `LogCallbackManager`)
- Tracing subscriber (installed once per library via `set_global_default`)
- Dynamic log level filtering (a change affects every instance of that library)

**Impact:**
- Instances of one library use the same log callback
- Log level changes on one instance affect the others
- The callback in use is the one of the most recently started instance that has one. When that instance shuts down, the previous instance's callback takes over; closing an instance does not remove a callback another instance still uses

**Recommended Usage:**
```java
// RECOMMENDED: One plugin per process
try (Plugin plugin = FfmPluginLoader.load("libmyplugin.so")) {
    plugin.call("operation", request);
    plugin.setLogLevel(LogLevel.DEBUG);  // Works great!
}

// POSSIBLE BUT ADVANCED: Reload in same process (see PLUGIN_LIFECYCLE.md)
plugin.close();
Plugin reloaded = FfmPluginLoader.load("libmyplugin.so");  // Works, but test thoroughly

// INDEPENDENT: Different libraries
try (Plugin p1 = FfmPluginLoader.load("lib1.so");
     Plugin p2 = FfmPluginLoader.load("lib2.so")) {
    // Each has its own log callback and level
}

// WORKS BUT SHARES LOGGING: Two instances of one library
try (Plugin a = FfmPluginLoader.load("libmyplugin.so");
     Plugin b = FfmPluginLoader.load("libmyplugin.so")) {
    // Both work, but share log callback and level
}

// ALTERNATIVE: One plugin per process
// Use separate processes or containers for full isolation
```

**Why This Design?**

The shared logging state is an intentional trade-off:
- Simpler implementation for the common case (single plugin)
- Better performance (no per-call overhead for scoped logging)
- Reload is possible (global state doesn't prevent reinitialization)
- Multi-plugin scenarios require awareness of shared state

**Future Enhancement**: If multi-plugin with isolated logging becomes a requirement, we can implement per-handle logging state.

## Future Considerations

### Planned Extensions

1. **Async FFI API**: `plugin_call_async()` with completion callbacks
2. **Streaming**: Bidirectional streaming for large data
3. **Metrics**: Built-in performance metrics export

### Not Planned

1. **Hot reload**: Updating a plugin without restarting the process. Rust libraries cannot be unloaded cleanly ([why](./PLUGIN_LIFECYCLE.md#known-issues))
2. **Shared memory transport**: Complexity outweighs benefits
3. **Custom allocators**: Standard allocator is sufficient
4. **Multiple runtime support**: Tokio-only simplifies API

## Design Principles

1. **Safety First**: Panic guard at FFI boundary, no `unwrap()` in production code
2. **Async by Default**: All plugin code runs on Tokio for scalability
3. **Clear Ownership**: "Rust allocates, host frees" pattern eliminates ambiguity
4. **Language Agnostic**: Unified C ABI with idiomatic wrappers per language
5. **Self-Contained Distribution**: Bundles include all platforms and metadata
6. **Observable**: Logging callbacks, state queries, rejection counters

---

## Related Documentation

- [BUNDLE_FORMAT.md](./BUNDLE_FORMAT.md) - .rbp bundle specification
- [TRANSPORT.md](./TRANSPORT.md) - JSON and binary transport layer
- [MEMORY_MODEL.md](./MEMORY_MODEL.md) - Memory ownership patterns
- [PLUGIN_LIFECYCLE.md](./PLUGIN_LIFECYCLE.md) - Detailed lifecycle documentation
- [GETTING_STARTED.md](./GETTING_STARTED.md) - Tutorial for creating plugins
