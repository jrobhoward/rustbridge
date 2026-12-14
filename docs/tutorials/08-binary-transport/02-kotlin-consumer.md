# Section 2: Kotlin Consumer

In this section, you'll implement binary transport in Kotlin using FFM with idiomatic Kotlin patterns including extension functions and data classes.

## Prerequisites

Complete the [project setup](./README.md#project-setup) from the chapter introduction:

1. Scaffold the project with `rustbridge new thumbnail-plugin --all`
2. Replace `src/lib.rs` with the thumbnail plugin implementation
3. Replace `Cargo.toml` to add the `image` dependency
4. Build the plugin and create the bundle
5. Copy the bundle to `consumers/kotlin/`
6. Copy a test image to `consumers/kotlin/`

## Verify the Generated Consumer

```bash
cd $RUSTBRIDGE_WORKSPACE/thumbnail-plugin/consumers/kotlin
./gradlew run
```

You should see the basic echo response:

```
Response: Hello from Kotlin!
Length: 18
```

## Define Struct Layouts

Create `src/main/kotlin/com/example/ThumbnailRequest.kt`:

```kotlin
package com.example

import io.github.jrobhoward.rustbridge.ffm.BinaryStruct
import java.lang.foreign.*

/**
 * Binary request for thumbnail creation.
 *
 * Contains a 24-byte header followed by variable-length image data.
 * Extends BinaryStruct for use with FfmPlugin.callRawBytes().
 */
class ThumbnailRequest private constructor(
    segment: MemorySegment,
    private val totalSize: Long
) : BinaryStruct(segment) {

    override fun byteSize(): Long = totalSize

    companion object {
        const val HEADER_SIZE: Int = 24

        // Output format constants
        const val FORMAT_JPEG: Int = 0
        const val FORMAT_PNG: Int = 1
        const val FORMAT_WEBP: Int = 2

        // Message ID for thumbnail creation
        const val MSG_THUMBNAIL_CREATE: Int = 100

        /**
         * Create a thumbnail request with image data.
         */
        fun create(
            arena: Arena,
            targetWidth: Int,
            targetHeight: Int,
            outputFormat: Int,
            quality: Int,
            imageData: ByteArray
        ): ThumbnailRequest {
            val totalSize = HEADER_SIZE.toLong() + imageData.size
            val segment = arena.allocate(totalSize)

            // Set header fields
            segment.set(ValueLayout.JAVA_BYTE, 0L, 1.toByte()) // version
            segment.set(ValueLayout.JAVA_INT_UNALIGNED, 4L, targetWidth)
            segment.set(ValueLayout.JAVA_INT_UNALIGNED, 8L, targetHeight)
            segment.set(ValueLayout.JAVA_INT_UNALIGNED, 12L, outputFormat)
            segment.set(ValueLayout.JAVA_INT_UNALIGNED, 16L, quality)
            segment.set(ValueLayout.JAVA_INT_UNALIGNED, 20L, imageData.size)

            // Copy image data after header
            MemorySegment.copy(
                imageData, 0,
                segment, ValueLayout.JAVA_BYTE,
                HEADER_SIZE.toLong(), imageData.size
            )

            return ThumbnailRequest(segment, totalSize)
        }
    }
}
```

Create `src/main/kotlin/com/example/ThumbnailStructs.kt`:

```kotlin
package com.example

import java.lang.foreign.*
import java.lang.foreign.MemoryLayout.PathElement

/**
 * Response parsing for thumbnail plugin.
 *
 * Parses the ByteArray returned by callRawBytes() into a ThumbnailResponse.
 */
object ThumbnailStructs {

    // ========================================================================
    // ThumbnailResponseHeader (20 bytes)
    // ========================================================================

    /**
     * Layout matching Rust ThumbnailResponseHeader:
     *
     *   Offset 0:  version (u8)
     *   Offset 1:  _reserved (3 bytes)
     *   Offset 4:  width (u32)
     *   Offset 8:  height (u32)
     *   Offset 12: format (u32)
     *   Offset 16: payload_size (u32)
     *   Total: 20 bytes
     */
    val RESPONSE_HEADER_LAYOUT: StructLayout = MemoryLayout.structLayout(
        ValueLayout.JAVA_BYTE.withName("version"),
        MemoryLayout.sequenceLayout(3, ValueLayout.JAVA_BYTE).withName("_reserved"),
        ValueLayout.JAVA_INT_UNALIGNED.withName("width"),
        ValueLayout.JAVA_INT_UNALIGNED.withName("height"),
        ValueLayout.JAVA_INT_UNALIGNED.withName("format"),
        ValueLayout.JAVA_INT_UNALIGNED.withName("payload_size")
    ).withName("ThumbnailResponseHeader")

    val RESPONSE_HEADER_SIZE: Long = RESPONSE_HEADER_LAYOUT.byteSize() // 20

    // Offsets of response header fields
    private val RESP_VERSION_OFFSET: Long =
        RESPONSE_HEADER_LAYOUT.byteOffset(PathElement.groupElement("version"))
    private val RESP_WIDTH_OFFSET: Long =
        RESPONSE_HEADER_LAYOUT.byteOffset(PathElement.groupElement("width"))
    private val RESP_HEIGHT_OFFSET: Long =
        RESPONSE_HEADER_LAYOUT.byteOffset(PathElement.groupElement("height"))
    private val RESP_FORMAT_OFFSET: Long =
        RESPONSE_HEADER_LAYOUT.byteOffset(PathElement.groupElement("format"))
    private val RESP_PAYLOAD_SIZE_OFFSET: Long =
        RESPONSE_HEADER_LAYOUT.byteOffset(PathElement.groupElement("payload_size"))

    /**
     * Parse a thumbnail response from a byte array.
     */
    fun parseResponse(responseBytes: ByteArray): ThumbnailResponse {
        // Wrap ByteArray as a MemorySegment to read fields by offset
        val response = MemorySegment.ofArray(responseBytes)

        // Validate minimum size
        require(response.byteSize() >= RESPONSE_HEADER_SIZE) {
            "Response too small: ${response.byteSize()} bytes"
        }

        // Read header fields
        val version = response.get(ValueLayout.JAVA_BYTE, RESP_VERSION_OFFSET)
        require(version.toInt() == 1) { "Unsupported version: $version" }

        val width = response.get(ValueLayout.JAVA_INT_UNALIGNED, RESP_WIDTH_OFFSET)
        val height = response.get(ValueLayout.JAVA_INT_UNALIGNED, RESP_HEIGHT_OFFSET)
        val format = response.get(ValueLayout.JAVA_INT_UNALIGNED, RESP_FORMAT_OFFSET)
        val payloadSize = response.get(ValueLayout.JAVA_INT_UNALIGNED, RESP_PAYLOAD_SIZE_OFFSET)

        // Validate total size
        val expectedSize = RESPONSE_HEADER_SIZE + payloadSize
        require(response.byteSize() >= expectedSize) {
            "Response size mismatch: ${response.byteSize()} bytes, expected $expectedSize"
        }

        // Copy thumbnail data to Kotlin array
        val thumbnailData = ByteArray(payloadSize)
        MemorySegment.copy(
            response, ValueLayout.JAVA_BYTE,
            RESPONSE_HEADER_SIZE, thumbnailData, 0, payloadSize
        )

        return ThumbnailResponse(width, height, OutputFormat.fromInt(format), thumbnailData)
    }
}

/**
 * Output format enum with human-readable names.
 */
enum class OutputFormat(val value: Int) {
    JPEG(0),
    PNG(1),
    WEBP(2);

    companion object {
        fun fromInt(value: Int): OutputFormat = entries.find { it.value == value } ?: JPEG
    }
}

/**
 * Parsed thumbnail response.
 */
data class ThumbnailResponse(
    val width: Int,
    val height: Int,
    val format: OutputFormat,
    val thumbnailData: ByteArray
) {
    val dimensions: String get() = "${width}x${height}"
    val sizeKb: Double get() = thumbnailData.size / 1024.0

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is ThumbnailResponse) return false
        return width == other.width && height == other.height &&
               format == other.format && thumbnailData.contentEquals(other.thumbnailData)
    }

    override fun hashCode(): Int {
        var result = width
        result = 31 * result + height
        result = 31 * result + format.hashCode()
        result = 31 * result + thumbnailData.contentHashCode()
        return result
    }
}
```

## Add Extension Functions

Create `src/main/kotlin/com/example/ThumbnailExtensions.kt`:

```kotlin
package com.example

import io.github.jrobhoward.rustbridge.ffm.FfmPlugin
import java.lang.foreign.Arena
import kotlin.time.Duration
import kotlin.time.measureTimedValue

/**
 * Extension functions for thumbnail plugin operations.
 *
 * These extend FfmPlugin (not Plugin) because callRawBytes()
 * is specific to the FFM implementation.
 */

/**
 * Create a thumbnail from image data.
 *
 * @param imageData Raw image bytes (JPEG, PNG, etc.)
 * @param width Target width (0 = proportional to height)
 * @param height Target height (0 = proportional to width)
 * @param format Output format (default: JPEG)
 * @param quality Quality 1-100 for JPEG/WebP (default: 85)
 * @return ThumbnailResponse with the generated thumbnail
 */
fun FfmPlugin.createThumbnail(
    imageData: ByteArray,
    width: Int = 100,
    height: Int = 100,
    format: OutputFormat = OutputFormat.JPEG,
    quality: Int = 85
): ThumbnailResponse {
    Arena.ofConfined().use { arena ->
        val request = ThumbnailRequest.create(
            arena, width, height, format.value, quality, imageData
        )

        val responseBytes = callRawBytes(ThumbnailRequest.MSG_THUMBNAIL_CREATE, request)
        return ThumbnailStructs.parseResponse(responseBytes)
    }
}

/**
 * Create a thumbnail and measure processing time.
 */
fun FfmPlugin.createThumbnailTimed(
    imageData: ByteArray,
    width: Int = 100,
    height: Int = 100,
    format: OutputFormat = OutputFormat.JPEG,
    quality: Int = 85
): Pair<ThumbnailResponse, Duration> {
    val (result, duration) = measureTimedValue {
        createThumbnail(imageData, width, height, format, quality)
    }
    return result to duration
}

/**
 * Create thumbnails at multiple sizes.
 */
fun FfmPlugin.createThumbnailSizes(
    imageData: ByteArray,
    sizes: List<Pair<Int, Int>>,
    format: OutputFormat = OutputFormat.JPEG,
    quality: Int = 85
): List<ThumbnailResponse> {
    return sizes.map { (w, h) ->
        createThumbnail(imageData, w, h, format, quality)
    }
}

/**
 * Create thumbnails at multiple quality levels.
 */
fun FfmPlugin.createThumbnailQualities(
    imageData: ByteArray,
    width: Int,
    height: Int,
    qualities: List<Int>
): List<Pair<Int, ThumbnailResponse>> {
    return qualities.map { quality ->
        quality to createThumbnail(imageData, width, height, OutputFormat.JPEG, quality)
    }
}
```

## Update Main.kt

Replace `src/main/kotlin/com/example/Main.kt`:

```kotlin
package com.example

import io.github.jrobhoward.rustbridge.BundleLoader
import io.github.jrobhoward.rustbridge.ffm.FfmPlugin
import io.github.jrobhoward.rustbridge.ffm.FfmPluginLoader
import java.io.File
import kotlin.time.measureTime

fun main(args: Array<String>) {
    println("=== Binary Transport Demo (Kotlin) ===\n")

    val bundlePath = "thumbnail-plugin-0.1.0.rbp"
    val imagePath = "test-image.jpg"

    // Load the test image
    val imageFile = File(imagePath)
    require(imageFile.exists()) {
        "Image not found: $imagePath\nPlease copy a test image to the current directory."
    }
    val imageData = imageFile.readBytes()
    println("Loaded image: $imagePath (${imageData.size} bytes)\n")

    val bundleLoader = BundleLoader.builder()
        .bundlePath(bundlePath)
        .verifySignatures(false)
        .build()

    FfmPluginLoader.load(bundleLoader.extractLibrary().toString()).use { plugin ->
        // Cast to FfmPlugin for binary transport access
        val ffmPlugin = plugin as FfmPlugin

        // Demo 1: Basic thumbnail creation
        println("Demo 1: Create JPEG thumbnail (100x100)")
        val (thumb1, time1) = ffmPlugin.createThumbnailTimed(
            imageData,
            width = 100,
            height = 100,
            format = OutputFormat.JPEG,
            quality = 85
        )
        println("  Thumbnail: ${thumb1.dimensions} ${thumb1.format} (${thumb1.thumbnailData.size} bytes)")
        println("  Processing time: ${time1.inWholeMilliseconds} ms")
        File("thumbnail-kt-100x100.jpg").writeBytes(thumb1.thumbnailData)
        println("  Saved: thumbnail-kt-100x100.jpg")

        // Demo 2: Proportional sizing
        println("\nDemo 2: Proportional sizing (width=200, height=0)")
        val thumb2 = ffmPlugin.createThumbnail(
            imageData,
            width = 200,
            height = 0,  // Proportional
            format = OutputFormat.PNG
        )
        println("  Thumbnail: ${thumb2.dimensions} ${thumb2.format} (${thumb2.thumbnailData.size} bytes)")
        File("thumbnail-kt-200xN.png").writeBytes(thumb2.thumbnailData)
        println("  Saved: thumbnail-kt-200xN.png")

        // Demo 3: Multiple sizes at once
        println("\nDemo 3: Multiple sizes")
        val sizes = listOf(50 to 50, 100 to 100, 150 to 150, 200 to 200)
        val thumbs = ffmPlugin.createThumbnailSizes(imageData, sizes)
        thumbs.forEach { thumb ->
            println("  ${thumb.dimensions}: ${thumb.thumbnailData.size} bytes")
        }

        // Demo 4: Quality comparison
        println("\nDemo 4: Quality comparison (JPEG)")
        val qualities = listOf(20, 50, 80, 95)
        val qualityResults = ffmPlugin.createThumbnailQualities(imageData, 150, 150, qualities)
        qualityResults.forEach { (quality, thumb) ->
            println("  Quality $quality: ${thumb.thumbnailData.size} bytes (%.1f KB)".format(thumb.sizeKb))
            File("thumbnail-kt-q$quality.jpg").writeBytes(thumb.thumbnailData)
        }

        // Demo 5: Performance benchmark
        println("\nDemo 5: Performance benchmark (20 iterations)")
        val iterations = 20

        // Warm up
        repeat(3) {
            ffmPlugin.createThumbnail(imageData, 100, 100)
        }

        // Measure
        val totalTime = measureTime {
            repeat(iterations) {
                ffmPlugin.createThumbnail(imageData, 100, 100)
            }
        }

        val avgMs = totalTime.inWholeMilliseconds.toDouble() / iterations
        println("  Total time: ${totalTime.inWholeMilliseconds} ms")
        println("  Average per thumbnail: %.2f ms".format(avgMs))
        println("  Throughput: %.1f thumbnails/sec".format(1000.0 / avgMs))

        // Demo 6: Format comparison
        println("\nDemo 6: Format comparison (150x150)")
        for (format in OutputFormat.entries) {
            val quality = if (format == OutputFormat.PNG) 0 else 80
            val (thumb, time) = ffmPlugin.createThumbnailTimed(
                imageData, 150, 150, format, quality
            )
            println("  ${format.name} -> ${thumb.format.name}: ${thumb.thumbnailData.size} bytes in ${time.inWholeMilliseconds} ms")
        }
    }

    bundleLoader.close()
    println("\n=== Demo Complete ===")
}
```

## Check build.gradle.kts

The generated `build.gradle.kts` already enables FFM, so you don't need to change it. These are the parts that do it:

```kotlin
kotlin {
    // Use the Java that runs Gradle. FFM requires Java 21+
    jvmToolchain(maxOf(21, JavaVersion.current().majorVersion.toInt()))
}

// Check if running Java 21 (needs --enable-preview for FFM)
// Java 22+ has FFM as a stable feature and doesn't need this flag
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.withType<org.gradle.api.tasks.compile.JavaCompile> {
    if (needsPreview.get()) {
        options.compilerArgs.add("--enable-preview")
    }
}

tasks.withType<JavaExec> {
    // --enable-preview on Java 21; --enable-native-access avoids a warning, and Java will require it
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    // Gradle reads the program's output as UTF-8, which is not the default on Windows
    jvmArgs("-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8")
}
```

## Run the Demo

```bash
./gradlew run
```

Expected output (your byte counts and times will differ: they depend on your image and machine):

```
=== Binary Transport Demo (Kotlin) ===

Loaded image: test-image.jpg (45678 bytes)

Demo 1: Create JPEG thumbnail (100x100)
  Thumbnail: 100x75 JPEG (2847 bytes)
  Processing time: 12 ms
  Saved: thumbnail-kt-100x100.jpg

Demo 2: Proportional sizing (width=200, height=0)
  Thumbnail: 200x150 PNG (18234 bytes)
  Saved: thumbnail-kt-200xN.png

Demo 3: Multiple sizes
  50x38: 987 bytes
  100x75: 2847 bytes
  150x113: 5234 bytes
  200x150: 8456 bytes

Demo 4: Quality comparison (JPEG)
  Quality 20: 1234 bytes (1.2 KB)
  Quality 50: 2567 bytes (2.5 KB)
  Quality 80: 4123 bytes (4.0 KB)
  Quality 95: 7890 bytes (7.7 KB)

Demo 5: Performance benchmark (20 iterations)
  Total time: 168 ms
  Average per thumbnail: 8.40 ms
  Throughput: 119.0 thumbnails/sec

Demo 6: Format comparison (150x150)
  JPEG -> JPEG: 4123 bytes in 8 ms
  PNG -> PNG: 12456 bytes in 15 ms
  WEBP -> JPEG: 4123 bytes in 8 ms

=== Demo Complete ===
```

## Key Observations

### BinaryStruct for Requests

`ThumbnailRequest` extends `BinaryStruct` to work with `callRawBytes()`:

```kotlin
class ThumbnailRequest private constructor(
    segment: MemorySegment,
    private val totalSize: Long
) : BinaryStruct(segment) {
    override fun byteSize(): Long = totalSize
}
```

### Idiomatic Kotlin Patterns

Extension functions on `FfmPlugin` make the API feel native to Kotlin:

```kotlin
// Clean, expressive API
val thumbnail = ffmPlugin.createThumbnail(
    imageData,
    width = 100,
    height = 100,
    format = OutputFormat.JPEG,
    quality = 85
)

// Timed version with destructuring
val (result, duration) = ffmPlugin.createThumbnailTimed(imageData, 100, 100)
println("Created ${result.dimensions} in ${duration.inWholeMilliseconds} ms")
```

### Memory Management

```kotlin
Arena.ofConfined().use { arena ->
    val request = ThumbnailRequest.create(arena, ...)
    val responseBytes = ffmPlugin.callRawBytes(MSG_THUMBNAIL_CREATE, request)
    // responseBytes is a managed Kotlin ByteArray — no manual freeing needed
}
```

- **Arena**: Manages request memory lifetime (freed when `use` block exits)
- **Response**: `callRawBytes()` returns a `ByteArray` managed by the JVM
- **No manual freeing**: Native memory cleanup is handled internally by `callRawBytes()`

### Data Classes

Kotlin data classes provide:
- Automatic `equals()`, `hashCode()`, `toString()`
- Destructuring support
- Copy with modifications

A generated `equals()` compares a `ByteArray` property by reference, not by contents, so `ThumbnailResponse` overrides
`equals()` and `hashCode()` to use `contentEquals()` and `contentHashCode()` (shown in full earlier, left out here):

```kotlin
data class ThumbnailResponse(
    val width: Int,
    val height: Int,
    val format: OutputFormat,
    val thumbnailData: ByteArray
) {
    val dimensions: String get() = "${width}x${height}"
    val sizeKb: Double get() = thumbnailData.size / 1024.0
}
```

### Enum with Values

Enums with associated values and companion objects:

```kotlin
enum class OutputFormat(val value: Int) {
    JPEG(0), PNG(1), WEBP(2);

    companion object {
        fun fromInt(value: Int): OutputFormat =
            entries.find { it.value == value } ?: JPEG
    }
}
```

### Kotlin Time API

Using `kotlin.time` for measurements:

```kotlin
import kotlin.time.measureTimedValue
import kotlin.time.measureTime

val (result, duration) = measureTimedValue {
    ffmPlugin.createThumbnail(imageData, 100, 100)
}
println("Took ${duration.inWholeMilliseconds} ms")
```

## Error Handling

Kotlin-style error handling with `require` and `runCatching`:

```kotlin
// Validation
require(imageData.isNotEmpty()) { "Image data cannot be empty" }

// Safe parsing
val result = runCatching {
    ffmPlugin.createThumbnail(imageData, width, height)
}.getOrElse { e ->
    println("Failed to create thumbnail: ${e.message}")
    null
}
```

## What's Next?

Continue to the C# implementation, which uses unsafe structs and StructLayout.

[Continue to Section 3: C# Consumer](./03-csharp-consumer.md)
