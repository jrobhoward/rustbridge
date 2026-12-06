# Getting Started: Java (FFM)

This guide walks you through using rustbridge plugins from Java using the Foreign Function & Memory API (FFM).

## Prerequisites

- **Java 21 or later** - FFM requires Java 21+
  ```bash
  java --version  # Should be >= 21
  ```
  > **Note:** Java 21 requires `--enable-preview` flag in addition to `--enable-native-access=ALL-UNNAMED`. Java 22+ only needs `--enable-native-access=ALL-UNNAMED`.
- **Gradle or Maven** - For dependency management
- **A rustbridge plugin** - Either a `.rbp` bundle or `.so`/`.dylib`/`.dll` file

## Add Dependencies

### Gradle (Kotlin DSL)

```kotlin
dependencies {
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.0.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.0.0")
}
```

### Gradle (Groovy)

```groovy
dependencies {
    implementation 'io.github.jrobhoward.rustbridge:rustbridge-core:2.0.0'
    implementation 'io.github.jrobhoward.rustbridge:rustbridge-ffm:2.0.0'
}
```

### Maven

```xml
<dependencies>
    <dependency>
        <groupId>io.github.jrobhoward.rustbridge</groupId>
        <artifactId>rustbridge-core</artifactId>
        <version>2.0.0</version>
    </dependency>
    <dependency>
        <groupId>io.github.jrobhoward.rustbridge</groupId>
        <artifactId>rustbridge-ffm</artifactId>
        <version>2.0.0</version>
    </dependency>
</dependencies>
```

## Local Development

For building against rustbridge source instead of published packages, see the [Development Guide](../DEVELOPMENT.md#javakotlin).

## Loading a Plugin

### From Bundle (Recommended)

```java
import io.github.jrobhoward.rustbridge.BundleLoader;
import io.github.jrobhoward.rustbridge.Plugin;
import io.github.jrobhoward.rustbridge.PluginConfig;
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader;
import java.nio.file.Path;

public class Example {
    public static void main(String[] args) throws Exception {
        // Load bundle and extract library for current platform
        BundleLoader bundleLoader = BundleLoader.builder()
            .bundlePath("my-plugin-1.0.0.rbp")
            .verifySignatures(false)  // Development only
            .build();

        Path libraryPath = bundleLoader.extractLibrary();

        // Load the plugin
        try (Plugin plugin = FfmPluginLoader.load(libraryPath.toString())) {
            // Use the plugin...
            String response = plugin.call("echo", "{\"message\": \"Hello\"}");
            System.out.println(response);
        }

        bundleLoader.close();
    }
}
```

### From Raw Library

```java
import io.github.jrobhoward.rustbridge.Plugin;
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader;

// Platform-specific path
String pluginPath = "target/release/libmyplugin.so";  // Linux
// String pluginPath = "target/release/libmyplugin.dylib";  // macOS
// String pluginPath = "target/release/myplugin.dll";  // Windows

try (Plugin plugin = FfmPluginLoader.load(pluginPath)) {
    String response = plugin.call("echo", "{\"message\": \"Hello\"}");
    System.out.println(response);
}
```

## Making JSON Calls

```java
try (Plugin plugin = FfmPluginLoader.load(pluginPath)) {
    // Simple call
    String response = plugin.call("echo", "{\"message\": \"Hello, World!\"}");
    System.out.println(response);
    // Output: {"message":"Hello, World!","length":13}

    // Typed call
    record EchoRequest(String message) {}
    record EchoResponse(String message, int length) {}

    EchoResponse typed = plugin.call("echo", new EchoRequest("Hello"), EchoResponse.class);

    System.out.println("Length: " + typed.length());
}
```

## Configuration

```java
import io.github.jrobhoward.rustbridge.PluginConfig;
import io.github.jrobhoward.rustbridge.LogLevel;

PluginConfig config = PluginConfig.defaults()
    .logLevel(LogLevel.DEBUG)           // Log level
    .workerThreads(4)                   // Async worker threads
    .maxConcurrentOps(100)              // Concurrency limit
    .shutdownTimeoutMs(5000);           // Shutdown timeout

try (Plugin plugin = FfmPluginLoader.load(pluginPath, config)) {
    // Plugin configured...
}
```

## Logging

Receive logs from the Rust plugin:

```java
import io.github.jrobhoward.rustbridge.LogCallback;
import java.nio.file.Path;

LogCallback callback = (level, target, message) -> {
    System.out.printf("[%s] %s: %s%n", level, target, message);
};

// With a callback, the library path is a Path
try (Plugin plugin = FfmPluginLoader.load(Path.of(pluginPath), config, callback)) {
    // Logs from Rust will be forwarded to your callback
    plugin.call("echo", "{\"message\": \"test\"}");

    // Change log level dynamically
    plugin.setLogLevel(LogLevel.DEBUG);
}
```

## Binary Transport (Advanced)

For performance-critical paths, use binary transport. Each request and response is a `#[repr(C)]` struct on the plugin side; on the Java side, extend `BinaryStruct` with the same layout:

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

## Error Handling

```java
import io.github.jrobhoward.rustbridge.PluginException;

try {
    String response = plugin.call("invalid.type", "{}");
} catch (PluginException e) {
    System.err.println("Error code: " + e.getErrorCode());
    System.err.println("Message: " + e.getMessage());

    switch (e.getErrorCode()) {
        case 6 -> System.err.println("Unknown message type");
        case 7 -> System.err.println("Handler error");
        case 13 -> System.err.println("Too many concurrent requests");
        default -> System.err.println("Unexpected error");
    }
}
```

## Monitoring

```java
// Check plugin state
LifecycleState state = plugin.getState();
System.out.println("State: " + state);  // ACTIVE

// Monitor rejected requests (due to concurrency limits)
long rejectedCount = plugin.getRejectedRequestCount();
if (rejectedCount > 0) {
    System.out.println("Rejected: " + rejectedCount + " requests");
}
```

## JVM Arguments

For FFM to work, you need to enable native access. Java 21 also requires preview features:

**Java 21:**
```bash
java --enable-preview --enable-native-access=ALL-UNNAMED -jar myapp.jar
```

**Java 22+:**
```bash
java --enable-native-access=ALL-UNNAMED -jar myapp.jar
```

Or in Gradle (with automatic Java version detection):

```kotlin
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.withType<JavaExec> {
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    // Gradle reads the program's output as UTF-8, which is not the default on Windows
    jvmArgs("-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8")
}
```


## Complete Example

```java
import io.github.jrobhoward.rustbridge.*;
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader;
import java.nio.file.Path;

public class CalculatorExample {
    record AddRequest(long a, long b) {}
    record AddResponse(long result) {}

    public static void main(String[] args) throws Exception {
        PluginConfig config = PluginConfig.defaults()
            .logLevel(LogLevel.INFO);

        LogCallback logCallback = (level, target, message) -> {
            System.out.printf("[%s] %s%n", level, message);
        };

        try (Plugin plugin = FfmPluginLoader.load(
                Path.of("target/release/libcalculator_plugin.so"),
                config,
                logCallback)) {

            // Make typed call
            AddRequest request = new AddRequest(42, 58);
            AddResponse response = plugin.call("math.add", request, AddResponse.class);

            System.out.println("42 + 58 = " + response.result());
        }
    }
}
```

## Related Documentation

- [KOTLIN.md](./KOTLIN.md) - Kotlin-specific guide
- [../TRANSPORT.md](../TRANSPORT.md) - Transport layer details
- [../MEMORY_MODEL.md](../MEMORY_MODEL.md) - Memory ownership
- [../ERROR_HANDLING.md](../ERROR_HANDLING.md) - Error codes and handling patterns
