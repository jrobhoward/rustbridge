# Memory Model

This document describes the memory ownership patterns in rustbridge, including how memory flows across the FFI boundary for each supported language.

## Core Principle

rustbridge follows a **"Rust allocates, host frees"** pattern:

1. Host prepares request data in its managed memory
2. Host calls FFI function, passing pointer to request
3. Rust processes request and allocates response buffer
4. Rust returns `FfiBuffer` containing response pointer
5. Host copies response data to managed memory
6. Host calls `plugin_free_buffer()` to release Rust memory

This pattern ensures:
- Clear ownership at every step
- No double-free or use-after-free
- Predictable memory lifecycle
- Safe cleanup even on errors

## FfiBuffer Structure

All FFI responses use the `FfiBuffer` structure:

```rust
#[repr(C)]
pub struct FfiBuffer {
    /// Pointer to Rust-allocated data
    pub data: *mut u8,
    /// Data length in bytes
    pub len: usize,
    /// Allocation capacity (for Vec recreation)
    pub capacity: usize,
    /// Error code: 0 = success, non-zero = error
    pub error_code: u32,
}
```

```c
// C equivalent
typedef struct {
    uint8_t* data;
    size_t len;
    size_t capacity;
    uint32_t error_code;
} FfiBuffer;
```

## Memory Flow by Language

### Java FFM (Java 21+)

FFM uses Arena-based memory management with automatic cleanup.

```mermaid
sequenceDiagram
    participant JVM as Java (JVM Heap)
    participant Arena as Arena (Native)
    participant FFI as FFI Boundary
    participant Rust as Rust (Native Heap)

    JVM->>Arena: Arena.ofConfined()
    JVM->>Arena: Allocate request segment
    JVM->>Arena: Copy request data

    Arena->>FFI: plugin_call(handle, type_tag, request_ptr, len)
    FFI->>Rust: Process request
    Rust->>Rust: Allocate response Vec
    Rust-->>FFI: FfiBuffer { data, len, capacity, error_code }
    FFI-->>Arena: Return FfiBuffer

    Arena->>JVM: Copy response to byte[]
    Arena->>FFI: plugin_free_buffer(&buffer)
    FFI->>Rust: Drop Vec from raw parts
    Rust-->>FFI: Memory freed

    JVM->>Arena: arena.close()
    Arena->>Arena: Free Arena memory
```

**Key Points:**
- Arena manages native memory lifecycle
- Response data copied to JVM heap before freeing
- `arena.close()` releases all Arena allocations
- Try-with-resources ensures cleanup

**Code Example:**
```java
try (Arena arena = Arena.ofConfined()) {
    // Allocate and copy request
    MemorySegment request = arena.allocateFrom(jsonBytes);

    // Call plugin
    FfiBuffer response = nativeBindings.pluginCall(
        handle, typeTag, request, jsonBytes.length);

    try {
        if (response.errorCode() != 0) {
            throw new PluginException(response.errorCode(), ...);
        }
        // Copy to JVM heap before freeing
        byte[] result = response.data()
            .reinterpret(response.len())
            .toArray(ValueLayout.JAVA_BYTE);
        return new String(result, StandardCharsets.UTF_8);
    } finally {
        nativeBindings.pluginFreeBuffer(response);
    }
}
// Arena cleanup happens here
```

### C# (.NET)

C# uses P/Invoke with `fixed` statements and `Marshal` for safe memory handling.

```mermaid
sequenceDiagram
    participant CLR as C# (Managed Heap)
    participant PInvoke as P/Invoke
    participant Rust as Rust (Native Heap)

    CLR->>CLR: Encode request to byte[]
    CLR->>CLR: fixed (byte* ptr = requestBytes)
    Note over CLR: Array pinned in memory

    CLR->>PInvoke: plugin_call(handle, typeTag, ptr, len)
    PInvoke->>Rust: FFI call
    Rust->>Rust: Allocate response Vec
    Rust-->>PInvoke: FfiBuffer
    PInvoke-->>CLR: FfiBuffer struct (copied)

    CLR->>CLR: Marshal.PtrToStringUTF8(buffer.data, buffer.len)
    Note over CLR: Response copied to managed string

    CLR->>PInvoke: plugin_free_buffer(ref buffer)
    PInvoke->>Rust: Drop Vec
    Rust-->>PInvoke: Memory freed

    CLR->>CLR: Unpin (end of fixed block)
```

**Key Points:**
- `fixed` statement pins managed arrays during FFI
- `Marshal` methods copy data to managed heap
- FfiBuffer struct is copied (blittable)
- Native memory freed explicitly

**Code Example:**
```csharp
public string Call(string typeTag, string request)
{
    byte[] requestBytes = Encoding.UTF8.GetBytes(request);
    FfiBuffer buffer;

    unsafe
    {
        fixed (byte* requestPtr = requestBytes)
        {
            buffer = NativeBindings.plugin_call(
                _handle,
                typeTag,
                requestPtr,
                (nuint)requestBytes.Length);
        }
    }

    try
    {
        if (buffer.ErrorCode != 0)
        {
            throw new PluginException(buffer.ErrorCode, ...);
        }

        // Copy to managed string
        return Marshal.PtrToStringUTF8(buffer.Data, (int)buffer.Len)
            ?? string.Empty;
    }
    finally
    {
        NativeBindings.plugin_free_buffer(ref buffer);
    }
}
```

### Python (ctypes)

Python uses ctypes for FFI with automatic memory management through garbage collection.

```mermaid
sequenceDiagram
    participant Python as Python (Object Heap)
    participant ctypes as ctypes
    participant Rust as Rust (Native Heap)

    Python->>Python: request_bytes = json.encode()
    Python->>ctypes: c_char_p(request_bytes)
    Note over ctypes: Python manages bytes object

    ctypes->>Rust: plugin_call(handle, type_tag, request_ptr, len)
    Rust->>Rust: Allocate response Vec
    Rust-->>ctypes: FfiBuffer struct

    ctypes->>Python: FfiBuffer instance
    Python->>Python: bytes(buffer.data[:buffer.len])
    Note over Python: Slice copies to Python bytes

    Python->>ctypes: plugin_free_buffer(byref(buffer))
    ctypes->>Rust: Drop Vec
    Rust-->>ctypes: Memory freed

    Note over Python: Python bytes now independent
```

**Key Points:**
- ctypes handles type conversion automatically
- Python bytes objects are immutable, require copy
- Slice notation `data[:len]` copies data
- `byref()` passes struct by reference

**Code Example:**
```python
def call(self, type_tag: str, request: str) -> str:
    """Make a JSON call to the plugin."""
    request_bytes = request.encode('utf-8')

    # Call FFI
    buffer = self._lib.plugin_call(
        self._handle,
        type_tag.encode('utf-8'),
        request_bytes,
        len(request_bytes)
    )

    try:
        if buffer.error_code != 0:
            raise PluginException(buffer.error_code, ...)

        # Copy response to Python bytes
        response_bytes = bytes(buffer.data[:buffer.len])
        return response_bytes.decode('utf-8')

    finally:
        # Free native memory
        self._lib.plugin_free_buffer(ctypes.byref(buffer))
```

### Rust (rustbridge-consumer)

Rust consumers follow the same "plugin allocates, plugin frees" pattern as other languages. Even though both sides are Rust, **they have separate heaps** (the plugin is a shared library with its own allocator), so memory cannot be safely transferred across the FFI boundary.

```mermaid
sequenceDiagram
    participant Consumer as Rust Consumer (Consumer Heap)
    participant FFI as FFI Boundary
    participant Plugin as Rust Plugin (Plugin Heap)

    Consumer->>Consumer: request: String (owned)
    Consumer->>FFI: CString::new(request)
    Note over FFI: Temporary C string

    FFI->>Plugin: plugin_call(handle, type_tag, request_ptr, len)
    Plugin->>Plugin: Allocate response Vec on plugin heap
    Plugin-->>FFI: FfiBuffer struct (pointer + length)

    FFI->>Consumer: FfiBuffer (pointer to plugin heap)
    Consumer->>Consumer: Copy data via serde_json::from_slice()
    Note over Consumer: Data copied to consumer heap

    Consumer->>FFI: plugin_free_buffer(&mut buffer)
    FFI->>Plugin: Drop Vec on plugin heap
    Plugin-->>FFI: Memory freed

    Note over Consumer: Consumer's copy is independent
```

**Key Points:**
- Plugin and consumer have **separate heaps** (shared library boundary)
- Consumer **copies** data from FfiBuffer before freeing
- `plugin_free_buffer` is called internally by `rustbridge-consumer`
- The API hides this complexity - users get a `String` result

**Code Example:**
```rust
use rustbridge_consumer::{NativePluginLoader, ConsumerResult, SignatureCheck};

fn call_plugin() -> ConsumerResult<String> {
    let plugin = NativePluginLoader::load_bundle("my-plugin.rbp", SignatureCheck::Skip)?;

    let request = r#"{"message": "Hello"}"#;

    // Internally: plugin allocates, consumer copies, plugin frees
    // User sees: simple String return value
    let response = plugin.call("echo", request)?;

    Ok(response)
}
```

**Why not transfer ownership?** Shared libraries can use different allocators than the host executable. Memory allocated by the plugin's allocator must be freed by the same allocator. Attempting to free plugin-allocated memory with the consumer's allocator would cause undefined behavior (heap corruption, crashes).

### Go (CGo)

Go uses CGo with dlopen/dlsym. Data is copied across the CGo boundary; Go's garbage collector manages Go heap memory while Rust manages native heap memory.

```mermaid
sequenceDiagram
    participant Go as Go (Go Heap)
    participant CGo as CGo Boundary
    participant Rust as Rust (Native Heap)

    Go->>Go: request := json.Marshal(data)
    Go->>CGo: C.plugin_call(handle, type_tag, request_ptr, len)
    CGo->>Rust: FFI call
    Rust->>Rust: Allocate response Vec
    Rust-->>CGo: FfiBuffer struct
    CGo->>Go: Copy response to Go []byte
    Go->>CGo: C.plugin_free_buffer(&buffer)
    CGo->>Rust: Drop Vec
    Rust-->>CGo: Memory freed
    Note over Go: Go []byte now independent
```

**Key Points:**
- CGo copies data across the Go/C boundary automatically
- Go GC manages all Go heap allocations
- `plugin_free_buffer` called via deferred cleanup in `Call()`
- Plugin implements `io.Closer` for resource cleanup
- Thread-safe: calls from several goroutines run at once without a lock; `Close` waits up to 5 seconds for calls in progress before it unloads the library

### Erlang (Port)

Erlang uses a **Port-based architecture** with no shared memory. The plugin runs in a separate OS process; data is serialized as JSON and sent via stdin/stdout pipes with `{packet, 4}` framing.

```mermaid
sequenceDiagram
    participant BEAM as Erlang (BEAM Heap)
    participant Port as Erlang Port (pipe)
    participant Driver as Port Driver (Rust)
    participant Plugin as Rust Plugin

    BEAM->>BEAM: Encode request as JSON binary
    BEAM->>Port: port_command(Port, LengthPrefixedJSON)
    Port->>Driver: stdin pipe (4-byte length + JSON)
    Driver->>Plugin: plugin_call(handle, type_tag, request)
    Plugin->>Plugin: Process request
    Plugin-->>Driver: FfiBuffer response
    Driver->>Driver: JSON encode response
    Driver-->>Port: stdout pipe (4-byte length + JSON)
    Port-->>BEAM: {Port, {data, ResponseJSON}}
    BEAM->>BEAM: Decode JSON to Erlang term
```

**Key Points:**
- No shared memory between Erlang and Rust — complete process isolation
- Each side manages its own heap independently (BEAM heap vs native heap)
- Data serialized as JSON over pipes; no pointer sharing
- Plugin crash does not take down the BEAM VM
- Binary transport data is base64-encoded within the JSON wire protocol

## Binary Transport Memory

Binary transport follows similar patterns but with struct pointers.

### Request Memory (Host-Owned)

```mermaid
sequenceDiagram
    participant Host as Host Language
    participant FFI as FFI Boundary
    participant Rust as Rust Plugin

    Host->>Host: Allocate request struct
    Host->>Host: Populate struct fields

    Host->>FFI: plugin_call_raw(handle, msg_id, &request, sizeof(request))
    FFI->>Rust: Read struct bytes
    Rust->>Rust: Cast to &RequestStruct
    Rust->>Rust: Process request

    Note over Host: Request struct still owned by host
    Host->>Host: Free/drop request struct (optional)
```

### Response Memory (Rust-Owned)

```mermaid
sequenceDiagram
    participant Host as Host Language
    participant FFI as FFI Boundary
    participant Rust as Rust Plugin

    Rust->>Rust: Create response struct
    Rust->>Rust: Convert to Vec<u8>
    Rust-->>FFI: RbResponse { error_code, len, capacity, data: ptr }
    FFI-->>Host: RbResponse

    Host->>Host: Copy len bytes into its own response struct
    Host->>Host: Read struct fields

    Host->>FFI: rb_response_free(&response)
    FFI->>Rust: Rebuild the Vec<u8> from data and capacity
    Rust->>Rust: Drop Vec (frees memory)
```

Every `RbResponse` payload, success or error, is allocated as a `Vec<u8>`. Its alignment is therefore only guaranteed to be 1, whatever struct it holds. Hosts must copy the bytes out before interpreting them and must not cast `data` to a struct pointer. All the provided host loaders copy.

`len` and `capacity` are 32-bit. A response that does not fit is returned as an error (code 11) instead.

## Callback Memory

Log callbacks require special handling to prevent garbage collection.

### Java Callbacks

```java
// Pass the callback to the loader. The plugin holds the upcall stub that native code calls in its
// own arena, so the callback stays reachable until close() has unloaded the library (and for the
// rest of the process if the plugin refuses to stop). The caller need not keep a reference.
LogCallback callback = (level, target, message) ->
        System.out.printf("[%s] %s: %s%n", level, target, message);

try (Plugin plugin = FfmPluginLoader.load(Path.of(libraryPath), config, callback)) {
    plugin.call("echo", "{\"message\": \"hi\"}");
}
```

### C# Callbacks

```csharp
// C# side - prevent GC
private readonly GCHandle _callbackHandle;
private readonly LogCallbackDelegate _callback;

public NativePlugin(string libraryPath)
{
    _callback = OnLog;
    _callbackHandle = GCHandle.Alloc(_callback);  // Pin delegate

    // Pass to native code
    NativeBindings.plugin_init(..., _callback);
}

public void Dispose()
{
    // Release pin when done
    _callbackHandle.Free();
}
```

### Python Callbacks

```python
class NativePlugin:
    def __init__(self, library_path: str):
        # Store callback reference to prevent GC
        # The message is a pointer and a length, not a null-terminated string
        self._log_callback = CFUNCTYPE(None, c_uint8, c_char_p, c_void_p, c_size_t)(
            self._on_log
        )

        # Pass to native code
        self._lib.plugin_init(..., self._log_callback)

    def _on_log(self, level: int, target: bytes, message: int, msg_len: int):
        # Copy exactly msg_len bytes: nothing after them is part of the message
        text = string_at(message, msg_len).decode("utf-8", errors="replace")
```

## Memory Safety Rules

### For Host Language Implementers

1. **Always free buffers** - Call `plugin_free_buffer()` after reading response
2. **Copy before free** - Copy response data to managed heap before freeing
3. **No concurrent access** - FfiBuffer operations are not thread-safe
4. **Pin callbacks** - Prevent GC of callback functions during plugin lifetime
5. **Handle errors** - Free buffers even on error paths

### For Plugin Implementers

1. **Never return stack pointers** - Response data must be heap-allocated
2. **Use Vec for responses** - Let rustbridge convert to FfiBuffer
3. **No static mut** - Avoid mutable statics for response data
4. **Clear on shutdown** - Release all resources in `on_stop()`, or in `Drop` if they must also be released [after a panic](./PLUGIN_LIFECYCLE.md#when-on_stop-is-not-called)

## Debugging Memory Issues

### Common Issues

| Issue | Symptom | Cause | Fix |
|-------|---------|-------|-----|
| Double free | Crash/corruption | Calling free twice | Track freed buffers |
| Use after free | Garbage data | Reading after free | Copy before free |
| Memory leak | Growing memory | Missing free call | Add finally/dispose |
| Dangling callback | Crash on log | GC'd callback | Pin callback reference |

### Tools

- **Valgrind** (Linux): Memory leak detection
- **AddressSanitizer**: Use-after-free detection
- **heaptrack** (Linux): Memory profiling
- **dotMemory** (.NET): Managed heap analysis

## Related Documentation

- [TRANSPORT.md](./TRANSPORT.md) - Transport layer details
- [ARCHITECTURE.md](./ARCHITECTURE.md) - System architecture
- [DEBUGGING.md](./DEBUGGING.md) - Debugging techniques
