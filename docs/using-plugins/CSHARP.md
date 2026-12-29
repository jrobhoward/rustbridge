# Getting Started: C#

This guide walks you through using rustbridge plugins from C# using P/Invoke.

## Prerequisites

- **.NET 8.0 or later** - Required for latest features
  ```bash
  dotnet --version  # Should be >= 8.0
  ```
- **A rustbridge plugin** - Either a `.rbp` bundle or native library

## Add Package References

### Using Package Reference

```xml
<ItemGroup>
    <PackageReference Include="RustBridge.Core" Version="2.1.0" />
    <PackageReference Include="RustBridge.Native" Version="2.1.0" />
</ItemGroup>
```

### Using .NET CLI

```bash
dotnet add package RustBridge.Core
dotnet add package RustBridge.Native
```

## Local Development

For building against rustbridge source instead of published NuGet packages, see the [Development Guide](../DEVELOPMENT.md#c).

## Loading a Plugin

### From Bundle (Recommended)

```csharp
using RustBridge;
using RustBridge.Native;

// Load bundle and extract library for current platform
using var bundleLoader = BundleLoader.Create()
    .WithBundlePath("my-plugin-1.0.0.rbp")
    .WithTrustedPublicKey("U0...")  // The publisher's public key: SLH-DSA ("U0...") or Ed25519 ("RW...")
    .Build();

string libraryPath = bundleLoader.ExtractLibrary();

// Load the plugin
using var plugin = NativePluginLoader.Load(libraryPath);

string response = plugin.Call("echo", """{"message": "Hello"}""");
Console.WriteLine(response);
```

### From Raw Library

```csharp
using RustBridge.Native;

// Platform-specific path
string pluginPath = "target/release/libmyplugin.so";  // Linux
// string pluginPath = "target/release/libmyplugin.dylib";  // macOS
// string pluginPath = "target/release/myplugin.dll";  // Windows

using var plugin = NativePluginLoader.Load(pluginPath);

string response = plugin.Call("echo", """{"message": "Hello"}""");
Console.WriteLine(response);
```

## Making JSON Calls

```csharp
using System.Text.Json;
using RustBridge.Native;

using var plugin = NativePluginLoader.Load(pluginPath);

// Simple call
string response = plugin.Call("echo", """{"message": "Hello, World!"}""");
Console.WriteLine(response);

// With System.Text.Json for type-safe serialization (the plugin's JSON uses snake_case names)
var jsonOptions = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };
var request = new EchoRequest("Hello");
string requestJson = JsonSerializer.Serialize(request, jsonOptions);

string responseJson = plugin.Call("echo", requestJson);
var parsedResponse = JsonSerializer.Deserialize<EchoResponse>(responseJson, jsonOptions);

Console.WriteLine($"Length: {parsedResponse?.Length}");

// Type declarations go after top-level statements
record EchoRequest(string Message);
record EchoResponse(string Message, int Length);
```

## Configuration

```csharp
using RustBridge;
using RustBridge.Native;

var config = PluginConfig.Defaults()
    .WithLogLevel(LogLevel.Debug)
    .WorkerThreads(4)
    .MaxConcurrentOps(100)
    .ShutdownTimeoutMs(5000);

using var plugin = NativePluginLoader.Load(pluginPath, config);
```

## Logging

```csharp
using RustBridge;
using RustBridge.Native;

// Can run on the plugin's own threads as well as the calling thread, on several at once
void LogCallback(LogLevel level, string target, string message)
{
    Console.WriteLine($"[{level}] {target}: {message}");
}

using var plugin = NativePluginLoader.Load(pluginPath, config, LogCallback);

// Change log level dynamically
plugin.SetLogLevel(LogLevel.Debug);
```

### Log Callback Rules

- The callback runs on the thread making a call and on the plugin's own threads, sometimes on
  several at once, so it must be thread-safe.
- An exception it throws is caught and written to standard error; the plugin keeps running.
- It must not wait for the thread that closes the plugin (a UI thread, or a lock held around
  `Dispose()`): the close would never return.
- Instances loaded from the same library file share one callback: the one given by the most
  recently loaded instance that has one. When that instance closes, the previous one's callback
  takes over. A bundle is extracted to a new directory on each load, so instances loaded from
  bundles each have their own.
- To close the plugin in response to a log message, signal another thread to do it; see
  [Closing a Plugin from Its Own Callbacks](../PLUGIN_LIFECYCLE.md#closing-a-plugin-from-its-own-callbacks).

`Dispose()` refuses new calls at once and stops the plugin, which takes up to about twice
`ShutdownTimeoutMs` plus 5 seconds (see [`plugin_shutdown`](../FFI.md#plugin_shutdown) for what it waits for). It then waits
up to 5 seconds for calls in progress on other threads before it unloads the library. If they
have not returned by then, the plugin's log callback is still running, or the plugin refused to
stop, the library stays loaded and a warning is logged.

## Binary Transport (Advanced)

For performance-critical paths, use binary transport with C# structs.

### Define Structs

```csharp
using System.Runtime.InteropServices;
using RustBridge;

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

Structs with `fixed` buffers need `<AllowUnsafeBlocks>true</AllowUnsafeBlocks>` in the project file.
```

### Make Binary Calls

```csharp
const int MsgEcho = 1;

var request = new EchoRequestRaw { Version = 1 };
request.SetMessage("Hello");

var response = plugin.CallRaw<EchoRequestRaw, EchoResponseRaw>(MsgEcho, request);

Console.WriteLine($"Length: {response.Length}");
```

`CallRaw` passes `ByteSize` bytes of the request to the plugin, so `ByteSize` may not be larger than the struct; it throws `ArgumentException` if it is. A response whose size is not `sizeof(TResponse)` throws `PluginException`.

## Error Handling

```csharp
using RustBridge;

try
{
    string response = plugin.Call("invalid.type", "{}");
}
catch (PluginException ex)
{
    Console.WriteLine($"Error code: {ex.ErrorCode}");
    Console.WriteLine($"Message: {ex.Message}");

    switch (ex.ErrorCode)
    {
        case 6:
            Console.WriteLine("Unknown message type");
            break;
        case 7:
            Console.WriteLine("Handler error");
            break;
        case 13:
            Console.WriteLine("Too many concurrent requests");
            break;
        default:
            Console.WriteLine("Unexpected error");
            break;
    }
}
```

## Async Usage

```csharp
using RustBridge;

// Usage
string response = await plugin.CallAsync("echo", """{"message": "Hello"}""");

// Wrap synchronous calls for async usage
public static class PluginAsyncExtensions
{
    public static Task<string> CallAsync(this IPlugin plugin, string typeTag, string request)
    {
        return Task.Run(() => plugin.Call(typeTag, request));
    }
}
```

### Concurrent Calls

```csharp
var tasks = Enumerable.Range(1, 100)
    .Select(i => plugin.CallAsync("echo", $$$"""{"message": "Message {{{i}}}"}"""))
    .ToArray();

string[] responses = await Task.WhenAll(tasks);
Console.WriteLine($"Completed {responses.Length} calls");
```

## Monitoring

```csharp
// Check plugin state
LifecycleState state = plugin.State;
Console.WriteLine($"State: {state}");  // Active

// Monitor rejected requests
long rejectedCount = plugin.RejectedRequestCount;
if (rejectedCount > 0)
{
    Console.WriteLine($"Rejected: {rejectedCount} requests");
}
```

## Dependency Injection

```csharp
using System.Text.Json;
using Microsoft.Extensions.DependencyInjection;
using RustBridge;
using RustBridge.Native;

// Registration
services.AddSingleton<IPlugin>(sp =>
{
    var config = PluginConfig.Defaults().WithLogLevel(LogLevel.Info);
    return NativePluginLoader.Load("path/to/plugin.so", config);
});

// Usage
public class MyService
{
    private readonly IPlugin _plugin;

    public MyService(IPlugin plugin)
    {
        _plugin = plugin;
    }

    // The plugin's JSON uses snake_case names
    private static readonly JsonSerializerOptions JsonOptions =
        new() { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };

    public async Task<EchoResponse> EchoAsync(string message)
    {
        var request = new EchoRequest(message);
        var requestJson = JsonSerializer.Serialize(request, JsonOptions);

        var responseJson = await Task.Run(() =>
            _plugin.Call("echo", requestJson));

        return JsonSerializer.Deserialize<EchoResponse>(responseJson, JsonOptions)!;
    }
}

public record EchoRequest(string Message);
public record EchoResponse(string Message, int Length);
```

## Platform-Specific Library Paths

```csharp
using System.Runtime.InteropServices;

string GetPluginPath()
{
    if (RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
    {
        return "target/release/myplugin.dll";
    }
    else if (RuntimeInformation.IsOSPlatform(OSPlatform.OSX))
    {
        return "target/release/libmyplugin.dylib";
    }
    else
    {
        return "target/release/libmyplugin.so";
    }
}
```

## Complete Example

```csharp
using System.Text.Json;
using RustBridge;
using RustBridge.Native;

record AddRequest(long A, long B);
record AddResponse(long Result);

class Program
{
    static void Main()
    {
        var config = PluginConfig.Defaults()
            .WithLogLevel(LogLevel.Info);

        void LogCallback(LogLevel level, string target, string message)
        {
            Console.WriteLine($"[{level}] {message}");
        }

        using var plugin = NativePluginLoader.Load(
            "target/release/libcalculator_plugin.so",
            config,
            LogCallback);

        // Make typed call. The plugin's JSON uses snake_case names
        var jsonOptions = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };
        var request = new AddRequest(42, 58);
        var requestJson = JsonSerializer.Serialize(request, jsonOptions);

        var responseJson = plugin.Call("math.add", requestJson);
        var response = JsonSerializer.Deserialize<AddResponse>(responseJson, jsonOptions);

        Console.WriteLine($"42 + 58 = {response?.Result}");
    }
}
```

## Performance Notes

C# achieves the lowest latency among all supported languages. On Linux, a binary call takes about 250 ns and a JSON call about 1.6 μs, so binary transport is **6.4x faster**. See [BENCHMARK_RESULTS.md](../BENCHMARK_RESULTS.md) for other platforms.

## Related Documentation

- [../TRANSPORT.md](../TRANSPORT.md) - Transport layer details
- [../MEMORY_MODEL.md](../MEMORY_MODEL.md) - Memory ownership
- [../BENCHMARK_RESULTS.md](../BENCHMARK_RESULTS.md) - Performance data
- [../ERROR_HANDLING.md](../ERROR_HANDLING.md) - Error codes and handling patterns
