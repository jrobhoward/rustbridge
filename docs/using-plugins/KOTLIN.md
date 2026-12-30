# Getting Started: Kotlin

This guide walks you through using rustbridge plugins from Kotlin with idiomatic patterns.

## Prerequisites

- **Kotlin 2.3+**
- **Java 21+** - Required for FFM
- **Gradle** - For dependency management
- **A rustbridge plugin** - Either a `.rbp` bundle or native library

> **Note:** Java 21 requires `--enable-preview` flag in addition to `--enable-native-access=ALL-UNNAMED`. Java 22+ only needs `--enable-native-access=ALL-UNNAMED`.

## Project Setup

### Gradle (Kotlin DSL)

```kotlin
plugins {
    kotlin("jvm") version "2.5.0"
    application
}

application {
    mainClass.set("com.example.MainKt")
}

repositories {
    mavenCentral()
}

dependencies {
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.2.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.2.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-kotlin:2.2.0")  // Kotlin extensions
    implementation("tools.jackson.module:jackson-module-kotlin:3.1.10")

    // Optional: for coroutine support
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")

    // Logging backend for SLF4J, which rustbridge logs its warnings and errors through. Replace it
    // with your application's own, such as logback-classic: use one backend only.
    runtimeOnly("org.slf4j:slf4j-simple:2.0.20")

    testImplementation(kotlin("test"))
}

kotlin {
    // Use the Java that runs Gradle. FFM requires Java 21+
    jvmToolchain(maxOf(21, JavaVersion.current().majorVersion.toInt()))
}

// Check if running Java 21 (needs --enable-preview for FFM)
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.test {
    useJUnitPlatform()
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
}

// Required for FFM native access
tasks.withType<JavaExec> {
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    // Gradle reads the program's output as UTF-8, which is not the default on Windows
    jvmArgs("-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8")
}
```

> **Important**: Java 21 requires `--enable-preview`; without it, loading fails with `UnsupportedClassVersionError`. `--enable-native-access=ALL-UNNAMED` allows FFM to call native code: without it, Java 21 to 25 print a warning and the calls work, and with `--illegal-native-access=deny` (a future default) loading fails with a `PluginException` caused by `IllegalCallerException`. A fat JAR must keep `Multi-Release: true` in its manifest; see [Fat JARs](./JAVA_FFM.md#fat-jars).

## The rustbridge-kotlin Module

The `rustbridge-kotlin` module provides idiomatic Kotlin extensions:

- **Type-safe calls** with reified generics (`call<T, R>()`)
- **Coroutine support** with suspend functions (`callAsync<T, R>()`)
- **Result-based error handling** with sealed classes (`PluginResult`)
- **DSL for configuration** (`pluginConfig { ... }`)
- **Plugin lifecycle helpers** (`withPlugin`, `lazyPlugin`)

## Local Development

For building against rustbridge source instead of published packages, see the [Development Guide](../DEVELOPMENT.md#javakotlin).

## Loading a Plugin

### From Bundle (Recommended)

```kotlin
import io.github.jrobhoward.rustbridge.BundleLoader
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader

fun main() {
    val bundleLoader = BundleLoader.builder()
        .bundlePath("my-plugin-1.0.0.rbp")
        .verifySignatures(false)  // Development only
        .build()

    val libraryPath = bundleLoader.extractLibrary()

    FfmPluginLoader.load(libraryPath.toString()).use { plugin ->
        val response = plugin.call("echo", """{"message": "Hello"}""")
        println(response)
    }

    bundleLoader.close()
}
```

### From Raw Library

```kotlin
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader

val pluginPath = "target/release/libmyplugin.so"

FfmPluginLoader.load(pluginPath).use { plugin ->
    val response = plugin.call("echo", """{"message": "Hello"}""")
    println(response)
}
```

## Type-Safe Calls with Data Classes

The `rustbridge-kotlin` module provides built-in type-safe extensions:

```kotlin
import io.github.jrobhoward.rustbridge.kotlin.call  // Extension functions

data class EchoRequest(val message: String)
data class EchoResponse(val message: String, val length: Int)

// Using built-in extension (recommended)
FfmPluginLoader.load(pluginPath).use { plugin ->
    val response: EchoResponse = plugin.call("echo", EchoRequest("Hello, Kotlin!"))
    println("Message: ${response.message}")
    println("Length: ${response.length}")
}
```

Available type-safe call variants:

```kotlin
// Typed request and response
val response: EchoResponse = plugin.call("echo", EchoRequest("Hello"))

// JSON request, typed response (plugin.call with a String is the plain JSON call)
val response: EchoResponse = plugin.callAs("echo", """{"message": "Hello"}""")

// Typed request, JSON response
val json: String = plugin.callJson("echo", EchoRequest("Hello"))

// With Result wrapper (no exceptions)
val result: Result<EchoResponse> = plugin.callResult("echo", EchoRequest("Hello"))

// Null on failure
val response: EchoResponse? = plugin.callOrNull("echo", EchoRequest("Hello"))

// Default on failure
val response: EchoResponse = plugin.callOrDefault("echo", request) { EchoResponse("", 0) }
```

## Configuration

### Using Java Builder

```kotlin
import io.github.jrobhoward.rustbridge.PluginConfig
import io.github.jrobhoward.rustbridge.LogLevel

val config = PluginConfig.defaults()
    .logLevel(LogLevel.DEBUG)
    .workerThreads(4)
    .maxConcurrentOps(100)
    .shutdownTimeoutMs(5000)

FfmPluginLoader.load(pluginPath, config).use { plugin ->
    // Plugin configured...
}
```

### Using Kotlin DSL (Recommended)

```kotlin
import io.github.jrobhoward.rustbridge.kotlin.pluginConfig
import io.github.jrobhoward.rustbridge.kotlin.sec
import io.github.jrobhoward.rustbridge.LogLevel

val config = pluginConfig {
    logLevel = LogLevel.DEBUG
    workerThreads = 4
    maxConcurrentOps = 100
    shutdownTimeout = 5.sec  // Kotlin Duration extension
    data {
        "custom_key" to "custom_value"
    }
    initParams {
        "init_key" to 42
    }
}
```

## Logging with Lambdas

```kotlin
import io.github.jrobhoward.rustbridge.LogCallback
import java.nio.file.Path

val callback = LogCallback { level, target, message ->
    println("[$level] $target: $message")
}

// With a callback, the library path is a Path
FfmPluginLoader.load(Path.of(pluginPath), config, callback).use { plugin ->
    plugin.call("echo", """{"message": "test"}""")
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

## Coroutines Integration

The `rustbridge-kotlin` module provides built-in suspend functions:

```kotlin
import io.github.jrobhoward.rustbridge.kotlin.callAsync
import io.github.jrobhoward.rustbridge.kotlin.callAsyncResult
import kotlinx.coroutines.*

// Usage
runBlocking {
    FfmPluginLoader.load(pluginPath).use { plugin ->
        // Suspending call
        val response: EchoResponse = plugin.callAsync("echo", EchoRequest("Hello"))
        println(response)

        // With Result wrapper
        val result: Result<EchoResponse> = plugin.callAsyncResult("echo", EchoRequest("Hello"))
        result.onSuccess { println(it) }
              .onFailure { println("Error: ${it.message}") }
    }
}
```

### Concurrent Calls

```kotlin
runBlocking {
    FfmPluginLoader.load(pluginPath).use { plugin ->
        val results = (1..100).map { i ->
            async(Dispatchers.IO) {
                plugin.call<EchoRequest, EchoResponse>("echo", EchoRequest("Message $i"))
            }
        }.awaitAll()

        println("Completed ${results.size} calls")
    }
}
```

## Error Handling

```kotlin
import io.github.jrobhoward.rustbridge.PluginException

try {
    plugin.call("invalid.type", "{}")
} catch (e: PluginException) {
    when (e.errorCode) {
        6 -> println("Unknown message type: ${e.message}")
        7 -> println("Handler error: ${e.message}")
        13 -> println("Too many concurrent requests")
        else -> println("Error (${e.errorCode}): ${e.message}")
    }
}
```

### Result-Based Error Handling

The `rustbridge-kotlin` module provides a `PluginResult` sealed class:

```kotlin
import io.github.jrobhoward.rustbridge.kotlin.callSafe
import io.github.jrobhoward.rustbridge.kotlin.PluginResult

// Using built-in PluginResult
val result: PluginResult<EchoResponse> = plugin.callSafe("echo", request)

when (result) {
    is PluginResult.Success -> println("Result: ${result.value}")
    is PluginResult.Error -> println("Error ${result.code}: ${result.message}")
}

// PluginResult utility methods
result.getOrNull()                           // Returns value or null
result.getOrThrow()                          // Returns value or throws
result.getOrElse { EchoResponse("", 0) }     // Returns value or default
result.map { it.message }                    // Transform success value
result.recover { EchoResponse("fallback", 0) } // Recover from error
result.onSuccess { println(it) }            // Side effect on success
result.onError { println(it.message) }      // Side effect on error
result.toResult()                           // Convert to kotlin.Result
```

## Binary Transport

Each request and response is a `#[repr(C)]` struct on the plugin side; on the Kotlin side, extend `BinaryStruct` with the same layout:

```kotlin
import io.github.jrobhoward.rustbridge.Plugin
import io.github.jrobhoward.rustbridge.ffm.BinaryStruct
import io.github.jrobhoward.rustbridge.ffm.FfmPlugin
import java.lang.foreign.Arena
import java.lang.foreign.MemorySegment

const val MSG_ECHO = 1

/** The plugin's #[repr(C)] EchoRequestRaw: version, 3 reserved bytes, message[256], message_len */
class EchoRequestRaw(arena: Arena, message: String) : BinaryStruct(arena.allocate(BYTE_SIZE)) {
    init {
        segment.fill(0)
        setByte(0, 1)                         // version
        setFixedString(message, 4, 256, 260)  // message and message_len
    }

    override fun byteSize(): Long = BYTE_SIZE

    companion object {
        const val BYTE_SIZE = 264L
    }
}

/** The plugin's #[repr(C)] EchoResponseRaw: as the request, then length */
class EchoResponseRaw(bytes: ByteArray) : BinaryStruct(MemorySegment.ofArray(bytes)) {
    val length: Int get() = getInt(264)

    override fun byteSize(): Long = 268
}

fun Plugin.callBinaryEcho(message: String): Int {
    // Binary calls are on FfmPlugin, the type FfmPluginLoader returns
    val ffmPlugin = this as FfmPlugin
    Arena.ofConfined().use { arena ->
        val request = EchoRequestRaw(arena, message)
        return EchoResponseRaw(ffmPlugin.callRawBytes(MSG_ECHO, request)).length
    }
}
```

`callRawBytes` copies the response into a `byte[]` and frees the plugin's memory before it returns, so there is nothing to close. The request's memory must stay valid during the call; `byteSize()` may not be larger than it, or `callRawBytes` throws `IllegalArgumentException`.

## Plugin Lifecycle Helpers

The `rustbridge-kotlin` module provides convenient lifecycle management:

```kotlin
import io.github.jrobhoward.rustbridge.kotlin.loadPlugin
import io.github.jrobhoward.rustbridge.kotlin.withPlugin
import io.github.jrobhoward.rustbridge.kotlin.lazyPlugin

// DSL-style loading
val plugin = loadPlugin(pluginPath) {
    logLevel = LogLevel.DEBUG
    workerThreads = 4
}

// Auto-closing block
withPlugin(pluginPath) { plugin ->
    val response: EchoResponse = plugin.call("echo", EchoRequest("Hello"))
    println(response)
}

// Receiver-style block
withPluginContext(pluginPath) {
    val response: EchoResponse = call("echo", EchoRequest("Hello"))
    println(response)
}

// Lazy initialization
val lazyPlugin by lazyPlugin(pluginPath) {
    logLevel = LogLevel.INFO
}
```

## Complete Example

```kotlin
import io.github.jrobhoward.rustbridge.*
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader
import io.github.jrobhoward.rustbridge.kotlin.*
import java.nio.file.Path
import kotlinx.coroutines.*

data class AddRequest(val a: Long, val b: Long)
data class AddResponse(val result: Long)

fun main() = runBlocking {
    val config = pluginConfig {
        logLevel = LogLevel.INFO
    }

    val callback = LogCallback { level, _, message ->
        println("[$level] $message")
    }

    FfmPluginLoader.load(
        Path.of("target/release/libcalculator_plugin.so"),
        config,
        callback
    ).use { plugin ->
        // Single call using built-in extension
        val response: AddResponse = plugin.call("math.add", AddRequest(42, 58))
        println("42 + 58 = ${response.result}")

        // Concurrent calls using built-in async extension
        val results = (1..10).map { i ->
            async(Dispatchers.IO) {
                plugin.callAsync<AddRequest, AddResponse>("math.add", AddRequest(i.toLong(), i.toLong()))
            }
        }.awaitAll()

        results.forEachIndexed { i, r ->
            println("${i + 1} + ${i + 1} = ${r.result}")
        }
    }
}
```

## Related Documentation

- [JAVA_FFM.md](./JAVA_FFM.md) - Java FFM details
- [../TRANSPORT.md](../TRANSPORT.md) - Transport layer details
- [../MEMORY_MODEL.md](../MEMORY_MODEL.md) - Memory ownership
- [../ERROR_HANDLING.md](../ERROR_HANDLING.md) - Error codes and handling patterns
