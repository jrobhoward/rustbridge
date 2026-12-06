# Transport Layer

rustbridge supports two transport modes for FFI communication: JSON (default) and binary (opt-in for performance-critical paths).

## Overview

| Transport | Use Case | Serialization | Typical Latency |
|-----------|----------|---------------|-----------------|
| **JSON** | General purpose, flexibility | serde_json | ~650 ns |
| **Binary** | Performance-critical paths | Zero-copy C structs | ~90 ns |

## JSON Transport (Default)

JSON transport is the default and recommended approach for most use cases.

### Request/Response Envelopes

```rust
// Request from host to plugin
pub struct RequestEnvelope {
    pub type_tag: String,      // Message type identifier (e.g., "echo")
    pub payload: Vec<u8>,      // JSON-encoded payload
    pub request_id: Option<u64>, // Optional correlation ID
}

// Response from plugin to host
pub struct ResponseEnvelope {
    pub status: ResponseStatus, // "success" or "error"
    pub payload: Option<Vec<u8>>, // JSON-encoded response (success)
    pub error_code: Option<u32>,  // Error code (error)
    pub error_message: Option<String>, // Error message (error)
}
```

### Message Flow

```mermaid
sequenceDiagram
    participant H as Host
    participant F as FFI Layer
    participant P as Plugin

    H->>H: Serialize request to JSON
    H->>F: plugin_call(handle, "echo", json_bytes)
    F->>P: handle_request("echo", payload)
    P->>P: Deserialize, process
    P->>P: Serialize response
    P-->>F: Ok(response_bytes)
    F-->>H: FfiBuffer { data, len, error_code: 0 }
    H->>H: Deserialize response JSON
    H->>F: plugin_free_buffer(buffer)
```

### Example Usage

**Rust Plugin:**
```rust
async fn handle_request(
    &self,
    _ctx: &PluginContext,
    type_tag: &str,
    payload: &[u8],
) -> PluginResult<Vec<u8>> {
    match type_tag {
        "echo" => {
            let req: EchoRequest = serde_json::from_slice(payload)?;
            let resp = EchoResponse {
                message: req.message.clone(),
                length: req.message.len(),
            };
            Ok(serde_json::to_vec(&resp)?)
        }
        _ => Err(PluginError::UnknownMessageType(type_tag.to_string())),
    }
}
```

**Java:**
```java
String request = "{\"message\": \"Hello\"}";
String response = plugin.call("echo", request);
// response: {"message":"Hello","length":5}
```

**Python:**
```python
request = json.dumps({"message": "Hello"})
response = plugin.call("echo", request)
result = json.loads(response)
```

### When to Use JSON

- Schema flexibility is needed
- Message sizes vary significantly
- Developer ergonomics matter more than raw performance
- Debugging/logging readability is important
- Cross-language interoperability is the priority

## Binary Transport (Opt-in)

Binary transport uses C-compatible structs for high-performance scenarios.

### Performance Comparison

| Metric | JSON | Binary | Improvement |
|--------|------|--------|-------------|
| Latency (small payload) | ~650 ns | ~90 ns | **7.1x faster** |
| Memory allocation | Dynamic | Fixed | Predictable |
| Message size | Variable | Fixed | Cacheable |

### When to Use Binary

- Request/response latency is critical (< 1μs target)
- Message structure is fixed and well-defined
- Calling from C/C++/Java FFM where struct mapping is natural
- High-frequency calls (>10K ops/s)

Binary calls are not limited by `max_concurrent_ops` and are not counted in the rejected-request
count: that limit applies to JSON calls only.

### Defining Binary Messages (Rust)

Binary messages must be `#[repr(C)]` structs with fixed layouts:

```rust
/// Message ID for routing
pub const MSG_ECHO: u32 = 1;

/// Request struct (must be #[repr(C)])
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct EchoRequestRaw {
    /// Struct version for forward compatibility
    pub version: u8,
    /// Reserved for alignment
    pub _reserved: [u8; 3],
    /// Message content (fixed-size buffer)
    pub message: [u8; 256],
    /// Actual message length
    pub message_len: u32,
}

/// Response struct
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct EchoResponseRaw {
    pub version: u8,
    pub _reserved: [u8; 3],
    pub message: [u8; 256],
    pub message_len: u32,
    pub length: u32,
}

impl EchoRequestRaw {
    pub const VERSION: u8 = 1;

    pub fn new(message: &str) -> Self {
        let mut msg_buf = [0u8; 256];
        let msg_bytes = message.as_bytes();
        let len = msg_bytes.len().min(256);
        msg_buf[..len].copy_from_slice(&msg_bytes[..len]);

        Self {
            version: Self::VERSION,
            _reserved: [0; 3],
            message: msg_buf,
            message_len: len as u32,
        }
    }
}
```

### Layout Rules

1. **Version field first** - Always include `version: u8` for forward compatibility
2. **Alignment padding** - Use `_reserved: [u8; N]` for natural alignment
3. **Fixed-size strings** - Use `[u8; N]` with a separate `*_len: u32` field
4. **No pointers** - Use inline arrays, not heap allocations
5. **8-byte alignment** - Align on 8 bytes for efficient access

### Registering Binary Handlers

```rust
use rustbridge::{PluginError, PluginHandle, PluginResult, register_binary_handler};

pub fn register_handlers() {
    register_binary_handler(MSG_ECHO, handle_echo_raw);
}

fn handle_echo_raw(_handle: &PluginHandle, request: &[u8]) -> PluginResult<Vec<u8>> {
    // Validate size
    if request.len() < std::mem::size_of::<EchoRequestRaw>() {
        return Err(PluginError::HandlerError("Request too small".into()));
    }

    // Parse request (safe: validated size, repr(C) struct). The bytes are not
    // necessarily aligned for the struct, so copy it out instead of casting.
    let req = unsafe { std::ptr::read_unaligned(request.as_ptr().cast::<EchoRequestRaw>()) };

    // Validate version
    if req.version != EchoRequestRaw::VERSION {
        return Err(PluginError::HandlerError(format!(
            "Unsupported version: {}", req.version
        )));
    }

    // Build response
    let response = EchoResponseRaw {
        version: 1,
        _reserved: [0; 3],
        message: req.message,
        message_len: req.message_len,
        length: req.message_len,
    };

    // Return as bytes
    let bytes = unsafe {
        std::slice::from_raw_parts(
            &response as *const _ as *const u8,
            std::mem::size_of::<EchoResponseRaw>(),
        )
    };
    Ok(bytes.to_vec())
}
```

## Language-Specific Usage

All in-process FFI languages (Java, C#, Python, Go, Rust) use JSON and binary transport directly. Erlang uses a Port-based architecture where JSON is the wire protocol between Erlang and the port driver process; binary transport data is base64-encoded within the JSON wire protocol.

### Java FFM (Java 21+)

```java
import io.github.jrobhoward.rustbridge.ffm.BinaryStruct;
import io.github.jrobhoward.rustbridge.ffm.FfmPlugin;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;

public static final int MSG_ECHO = 1;

/** The plugin's #[repr(C)] EchoRequestRaw: version, 3 reserved bytes, message[256], message_len */
static final class EchoRequestRaw extends BinaryStruct {
    static final long BYTE_SIZE = 264;

    EchoRequestRaw(Arena arena, String message) {
        super(arena.allocate(BYTE_SIZE));
        segment.fill((byte) 0);
        setByte(0, (byte) 1);                  // version
        setFixedString(message, 4, 256, 260);  // message and message_len
    }

    @Override
    public long byteSize() {
        return BYTE_SIZE;
    }
}

/** The plugin's #[repr(C)] EchoResponseRaw: as the request, then length */
static final class EchoResponseRaw extends BinaryStruct {
    EchoResponseRaw(byte[] bytes) {
        super(MemorySegment.ofArray(bytes));
    }

    int length() {
        return getInt(264);
    }

    @Override
    public long byteSize() {
        return 268;
    }
}

// Binary calls are on FfmPlugin, the type FfmPluginLoader returns
FfmPlugin ffmPlugin = (FfmPlugin) plugin;

try (Arena arena = Arena.ofConfined()) {
    EchoRequestRaw request = new EchoRequestRaw(arena, "Hello");

    // The response is copied into a byte array, and its native memory freed, before this returns
    EchoResponseRaw response = new EchoResponseRaw(ffmPlugin.callRawBytes(MSG_ECHO, request));
    System.out.println("Length: " + response.length());
}
```

`callRawBytes` copies the response into a `byte[]` and frees the plugin's memory before it returns, so there is nothing to close. The request's memory must stay valid during the call; `byteSize()` may not be larger than it, or `callRawBytes` throws `IllegalArgumentException`.

### C# (.NET)

```csharp
using System.Runtime.InteropServices;
using RustBridge;

// Usage
const int MsgEcho = 1;

var request = new EchoRequestRaw { Version = 1 };
request.SetMessage("Hello");

var response = plugin.CallRaw<EchoRequestRaw, EchoResponseRaw>(MsgEcho, request);

Console.WriteLine($"Length: {response.Length}");

// Structs matching the plugin's #[repr(C)] types
[StructLayout(LayoutKind.Sequential, Pack = 1)]
public unsafe struct EchoRequestRaw : IBinaryStruct
{
    public byte Version;
    private fixed byte _reserved[3];
    private fixed byte _message[256];
    public uint MessageLen;

    public int ByteSize => 264;

    public void SetMessage(string msg)
    {
        var bytes = System.Text.Encoding.UTF8.GetBytes(msg);
        var len = Math.Min(bytes.Length, 256);
        fixed (byte* ptr = _message)
        {
            Marshal.Copy(bytes, 0, (IntPtr)ptr, len);
        }
        MessageLen = (uint)len;
    }
}

[StructLayout(LayoutKind.Sequential, Pack = 1)]
public unsafe struct EchoResponseRaw : IBinaryStruct
{
    public byte Version;
    private fixed byte _reserved[3];
    private fixed byte _message[256];
    public uint MessageLen;
    public uint Length;

    public int ByteSize => 268;
}
```

### Python (ctypes)

```python
from ctypes import Structure, c_uint8, c_uint32, c_char, sizeof

class EchoRequestRaw(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("message", c_char * 256),
        ("message_len", c_uint32),
    ]

class EchoResponseRaw(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("message", c_char * 256),
        ("message_len", c_uint32),
        ("length", c_uint32),
    ]

# Create request
request = EchoRequestRaw()
request.version = 1
msg = b"Hello"
request.message = msg.ljust(256, b'\x00')
request.message_len = len(msg)

# Call binary transport
response = plugin.call_raw(MSG_ECHO, request, sizeof(EchoResponseRaw))
result = EchoResponseRaw.from_buffer_copy(response)
print(f"Length: {result.length}")
```

### Rust (rustbridge-consumer)

```rust
use rustbridge_consumer::{NativePluginLoader, ConsumerResult};

/// Request header (matching plugin's #[repr(C)] struct)
#[repr(C)]
#[derive(Clone, Copy)]
struct EchoRequestRaw {
    version: u8,
    _reserved: [u8; 3],
    message: [u8; 256],
    message_len: u32,
}

/// Response header
#[repr(C)]
#[derive(Clone, Copy)]
struct EchoResponseRaw {
    version: u8,
    _reserved: [u8; 3],
    message: [u8; 256],
    message_len: u32,
    length: u32,
}

const MSG_ECHO: u32 = 1;

fn call_binary(plugin: &rustbridge_consumer::NativePlugin) -> ConsumerResult<()> {
    // Build request
    let mut request = EchoRequestRaw {
        version: 1,
        _reserved: [0; 3],
        message: [0; 256],
        message_len: 5,
    };
    request.message[..5].copy_from_slice(b"Hello");

    // Serialize to bytes
    let request_bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            &request as *const _ as *const u8,
            std::mem::size_of::<EchoRequestRaw>(),
        )
    };

    // Call binary transport
    let response = plugin.call_raw(MSG_ECHO, request_bytes)?;

    // Parse response (the bytes are not necessarily aligned, so copy the struct out)
    assert!(response.len() >= std::mem::size_of::<EchoResponseRaw>());
    let result = unsafe {
        std::ptr::read_unaligned(response.as_ptr().cast::<EchoResponseRaw>())
    };
    println!("Length: {}", result.length);

    Ok(())
}
```

## Generating C Headers

Use the CLI to generate C headers from Rust structs:

```bash
rustbridge generate-header \
    --source src/binary_messages.rs \
    --output include/messages.h

# With compilation verification
rustbridge generate-header \
    --source src/binary_messages.rs \
    --output include/messages.h \
    --verify
```

**Generated header example:**

```c
#ifndef MESSAGES_H
#define MESSAGES_H

#include <stdint.h>

#define MSG_ECHO ((uint32_t)1)

typedef struct {
    uint8_t version;
    uint8_t _reserved[3];
    uint8_t message[256];
    uint32_t message_len;
} EchoRequestRaw;

typedef struct {
    uint8_t version;
    uint8_t _reserved[3];
    uint8_t message[256];
    uint32_t message_len;
    uint32_t length;
} EchoResponseRaw;

#endif
```

## Versioning and Compatibility

### Version Field

Every binary struct should start with a `version: u8` field:

```rust
#[repr(C)]
pub struct MyRequest {
    pub version: u8,       // First field
    pub _reserved: [u8; 7], // Reserved for future use
    pub field_a: u32,
    pub field_b: u32,
}
```

### Adding Fields

Use reserved space to add fields without breaking compatibility:

```rust
// Version 1
#[repr(C)]
pub struct MyRequestV1 {
    pub version: u8,
    pub _reserved: [u8; 7],
    pub field_a: u32,
}

// Version 2 - uses reserved space
#[repr(C)]
pub struct MyRequestV2 {
    pub version: u8,
    pub new_flag: u8,      // New field
    pub _reserved: [u8; 6], // Less reserved space
    pub field_a: u32,
}
```

### Handler Compatibility

Support multiple versions in handlers:

```rust
fn handle_request(request: &[u8]) -> PluginResult<Vec<u8>> {
    let version = request[0];

    match version {
        1 => handle_v1(request),
        2 => handle_v2(request),
        _ => Err(PluginError::HandlerError(
            format!("Unsupported version: {}", version)
        )),
    }
}
```

## Error Handling

### Binary Transport Error Codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Invalid handle, or plugin not active |
| 6 | Unknown message ID |
| 7 | Handler returned a `HandlerError`, such as for a bad size or version |
| 11 | Panic caught, or response too large |

A handler that returns another `PluginError` gives that error's code. See
[FFI.md](./FFI.md#error-codes) for the full list.

### Response Structure

Binary responses use `RbResponse` wrapper:

```c
typedef struct {
    uint32_t error_code; // 0 = success, non-zero = error
    uint32_t len;        // Response size in bytes
    uint32_t capacity;   // Allocation capacity
    void* data;          // Response struct bytes (or error message)
} RbResponse;
```

`data` is not necessarily aligned for the response struct, so copy the bytes out before interpreting them. All the provided host loaders do this.

## Migration Checklist

When migrating a JSON endpoint to binary:

- [ ] Define `#[repr(C)]` request/response structs with version field
- [ ] Add message ID constant
- [ ] Implement and register binary handler
- [ ] Generate C header with CLI
- [ ] Create Java/C#/Python struct wrappers
- [ ] Update client code to use the binary call (`callRawBytes` in Java/Kotlin, `CallRaw` in C#, `call_raw` in Python and Rust, `CallRaw` in Go)
- [ ] Benchmark to verify improvement

## Performance Tips

1. **Reuse allocations** - Keep request structs alive across calls
2. **Batch operations** - Group multiple operations into array requests
3. **Align on 8 bytes** - Ensures efficient memory access
4. **Avoid copies** - Use zero-copy methods where available
5. **Profile first** - Verify binary transport is actually needed

## Related Documentation

- [MEMORY_MODEL.md](./MEMORY_MODEL.md) - Memory ownership patterns
- [BUNDLE_FORMAT.md](./BUNDLE_FORMAT.md) - Schema embedding in bundles
- [BENCHMARK_RESULTS.md](./BENCHMARK_RESULTS.md) - Performance comparisons
- [Tutorial: Binary Transport](./tutorials/08-binary-transport/README.md) - Hands-on binary transport tutorial
