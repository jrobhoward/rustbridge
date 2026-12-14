# Section 2: Calling the Plugin

In this section, you'll load the regex plugin bundle and make JSON calls.

## Update Main.kt

Replace the contents of `src/main/kotlin/com/example/Main.kt`:

```kotlin
package com.example

import io.github.jrobhoward.rustbridge.BundleLoader
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader

fun main(args: Array<String>) {
    // Path to your plugin bundle
    val bundlePath = "regex-plugin-0.1.0.rbp"

    // Extract library from bundle and load plugin
    BundleLoader.builder()
        .bundlePath(bundlePath)
        .verifySignatures(false)  // Development only
        .build().use { bundle ->
            val libraryPath = bundle.extractLibrary()
            FfmPluginLoader.load(libraryPath.toString()).use { plugin ->
                // Make a raw JSON call
                val requestJson = """{"pattern": "\\d+", "text": "test123"}"""
                println("Request: $requestJson")

                val responseJson = plugin.call("match", requestJson)
                println("Response: $responseJson")
            }
        }
}
```

The `BundleLoader` extracts the platform-specific library from the bundle, then `FfmPluginLoader.load()` loads it.

## Run the Application

```bash
./gradlew run
```

Output:

```
Request: {"pattern": "\\d+", "text": "test123"}
Response: {"matches":true,"cached":false}
```

## Make Multiple Calls

Let's see the cache in action. Update the plugin loading block:

```kotlin
BundleLoader.builder()
    .bundlePath(bundlePath)
    .verifySignatures(false)
    .build().use { bundle ->
        val libraryPath = bundle.extractLibrary()
        FfmPluginLoader.load(libraryPath.toString()).use { plugin ->
            // First call - compiles the pattern
            println("First call:")
            var request = """{"pattern": "^\\d{4}-\\d{2}-\\d{2}$", "text": "2024-01-15"}"""
            var response = plugin.call("match", request)
            println("Response: $response")

            // Second call - uses cached pattern
            println("\nSecond call (same pattern):")
            request = """{"pattern": "^\\d{4}-\\d{2}-\\d{2}$", "text": "2024-12-25"}"""
            response = plugin.call("match", request)
            println("Response: $response")

            // Third call - different pattern
            println("\nThird call (different pattern):")
            request = """{"pattern": "[a-z]+", "text": "hello"}"""
            response = plugin.call("match", request)
            println("Response: $response")
        }
    }
```

Output:

```
First call:
Response: {"matches":true,"cached":false}

Second call (same pattern):
Response: {"matches":true,"cached":true}

Third call (different pattern):
Response: {"matches":true,"cached":false}
```

Notice how `"cached": true` appears on the second call.

If you run into problems, check that you didn't run into JSON backslash escaping problems. Verify the number of
backslashes in `var request`'s value matches what's on this page.

## Handle Errors

What happens with an invalid regex?
Try commenting out the original `var request` and replace it with this line

```kotlin
// Invalid regex pattern
var request = """{"pattern": "[invalid", "text": "test"}"""
```

Output:

```
First call:
Exception in thread "main" io.github.jrobhoward.rustbridge.PluginException: handler error: Invalid regex pattern: regex parse error:
    [invalid
    ^
error: unclosed character class
        at io.github.jrobhoward.rustbridge.ffm.FfmPlugin.parseResultBuffer(FfmPlugin.java:368)
        at io.github.jrobhoward.rustbridge.ffm.FfmPlugin.callNative(FfmPlugin.java:144)
        at io.github.jrobhoward.rustbridge.ffm.FfmPlugin.call(FfmPlugin.java:117)
        at com.example.MainKt.main(Main.kt:22)
```

Gradle then reports `BUILD FAILED`, because the program ended with an exception. The line numbers in your stack trace
may differ.

Remove the invalid `var request` line and uncomment the original.

## Pass Configuration

To configure the cache size, pass a `PluginConfig` when loading:

```kotlin
import io.github.jrobhoward.rustbridge.PluginConfig

// Create config with custom cache size
val config = PluginConfig.defaults()
    .set("cache_size", 10)

// Load plugin with config
BundleLoader.builder()
    .bundlePath(bundlePath)
    .verifySignatures(false)
    .build().use { bundle ->
        val libraryPath = bundle.extractLibrary()
        FfmPluginLoader.load(libraryPath.toString(), config).use { plugin ->
            // One call is enough to try the configuration
            val request = """{"pattern": "\\d+", "text": "test123"}"""
            val response = plugin.call("match", request)
            println("Response: $response")
        }
    }
```

The response looks the same as before: a cache of 10 patterns is still plenty. The next section leaves the
configuration out and uses the default size; in section 4, the plugin's log messages show the size you configure.

## What's Next?

The raw JSON calls work, but they're error-prone when you try to escape regex patterns into JSON. We'll address that in
section 4 of this tutorial. In the next section, you'll add logging callbacks to see what's happening inside the plugin.

[Continue to Section 3: Logging Callbacks →](./03-logging-callbacks.md)
