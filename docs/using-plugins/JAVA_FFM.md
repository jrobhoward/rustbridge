# Getting Started: Java (FFM)

This guide walks you through using rustbridge plugins from Java using the Foreign Function & Memory API (FFM).

## Prerequisites

- **Java 21 or later** - FFM requires Java 21+
  ```bash
  java --version  # Should be >= 21
  ```
  > **Note:** Java 21 requires `--enable-preview`. Pass `--enable-native-access=ALL-UNNAMED` on every version (see [JVM Arguments](#jvm-arguments)).
- **Gradle or Maven** - For dependency management
- **A rustbridge plugin** - Either a `.rbp` bundle or `.so`/`.dylib`/`.dll` file

## Add Dependencies

### Gradle (Kotlin DSL)

```kotlin
dependencies {
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.2.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.2.0")
}
```

### Gradle (Groovy)

```groovy
dependencies {
    implementation 'io.github.jrobhoward.rustbridge:rustbridge-core:2.2.0'
    implementation 'io.github.jrobhoward.rustbridge:rustbridge-ffm:2.2.0'
}
```

### Maven

```xml
<dependencies>
    <dependency>
        <groupId>io.github.jrobhoward.rustbridge</groupId>
        <artifactId>rustbridge-core</artifactId>
        <version>2.2.0</version>
    </dependency>
    <dependency>
        <groupId>io.github.jrobhoward.rustbridge</groupId>
        <artifactId>rustbridge-ffm</artifactId>
        <version>2.2.0</version>
    </dependency>
</dependencies>
```

rustbridge logs its warnings and errors through SLF4J. If your application has no SLF4J backend yet, add one, or SLF4J
prints `No SLF4J providers were found` at startup and drops the messages. For example, with Gradle:

```kotlin
    runtimeOnly("org.slf4j:slf4j-simple:2.0.20")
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

### Log Callback Rules

- The callback runs on the thread making a call and on the plugin's own threads, sometimes on
  several at once, so it must be thread-safe.
- Anything it throws, `Error`s included, is caught and logged through SLF4J; the plugin keeps running.
- It must not wait for the thread that closes the plugin (a UI thread, or a lock held around
  `close()`): the close would never return.
- Instances loaded from the same library file share one callback: the one given by the most
  recently loaded instance that has one. When that instance closes, the previous one's callback
  takes over. A bundle is extracted to a new directory on each load, so instances loaded from
  bundles each have their own.
- To close the plugin in response to a log message, signal another thread to do it; see
  [Closing a Plugin from Its Own Callbacks](../PLUGIN_LIFECYCLE.md#closing-a-plugin-from-its-own-callbacks).

`close()` refuses new calls at once and stops the plugin, which takes up to about twice
`shutdownTimeoutMs` plus 5 seconds (see [`plugin_shutdown`](../FFI.md#plugin_shutdown) for what it waits for). It then waits
up to 5 seconds for calls in progress on other threads before it unloads the library. If they
have not returned by then, the plugin's log callback is still running, or the plugin refused to
stop, the library stays loaded and a warning is logged.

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

Java 21 has only a preview of FFM, so it needs `--enable-preview`. Without it, loading fails with
`UnsupportedClassVersionError: Preview features are not enabled`.

`--enable-native-access=ALL-UNNAMED` allows the library to call native code. Without it, Java 21
to 25 print a warning ("A restricted method in java.lang.foreign.SymbolLookup has been called")
and the calls work. With `--illegal-native-access=deny`, which a future Java release will make the
default, loading fails with a `PluginException` caused by `IllegalCallerException`. Pass it on
every version.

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

### Fat JARs

`rustbridge-ffm` is a multi-release JAR: Java 22 and later use the classes in
`META-INF/versions/22`. A fat (shaded) JAR must keep `Multi-Release: true` in its manifest.
Without it, Java 22 and later load the Java 21 classes and fail with
`UnsupportedClassVersionError ... compiled with preview features that are unsupported`. With the
Shadow plugin:

```kotlin
tasks.shadowJar {
    manifest {
        attributes("Multi-Release" to "true")
    }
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
