# Section 3: Cross-Compilation

In this section, you'll cross-compile your plugin for ARM64 and create a portable bundle that runs on both x86_64 and
ARM64 Linux systems.

## Goal

Build a single `.rbp` bundle and Java JAR that work on:

- Your development machine (x86_64)
- A Raspberry Pi or other ARM64 device

## Prerequisites

This tutorial assumes you're on **Ubuntu 24.04 x86_64**. The concepts apply to other distributions with minor
adjustments.

> **macOS and Windows**: The `aarch64-linux-gnu-gcc` cross-linker in Steps 2 and 3 comes from Ubuntu's packages, so
> on macOS those steps fail with ``linker `aarch64-linux-gnu-gcc` not found``. Build the Linux libraries with
> [`cross`](#alternative-using-cross) instead, which needs Docker or Podman, or on a Linux machine or CI runner. On a
> Mac, you can follow Steps 4 to 6 with a bundle of both macOS architectures instead, as in
> [Native Toolchains](./02-native-toolchains.md#both-macos-architectures-from-one-mac-optional).

You should have completed the json-plugin from earlier tutorials:

```
$RUSTBRIDGE_WORKSPACE/json-plugin/
```

## Step 1: Build for Native x86_64

First, build the plugin for your local architecture:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin
cargo build --release
```

The library is at `target/release/libjson_plugin.so`.

## Step 2: Set Up ARM64 Cross-Compilation

Install the ARM64 cross-compiler and add the Rust target:

```bash
# Install cross-compiler
sudo apt install gcc-aarch64-linux-gnu

# Add Rust target
rustup target add aarch64-unknown-linux-gnu
```

## Step 3: Build for ARM64

Point Cargo at the cross-linker for this build only:

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    cargo build --release --target aarch64-unknown-linux-gnu
```

> **Why an environment variable and not `.cargo/config.toml`?**
>
> The equivalent config block:
> ```toml
> [target.aarch64-unknown-linux-gnu]
> linker = "aarch64-linux-gnu-gcc"
> ```
> applies whenever that triple is built — including *natively*, on an ARM64
> Linux machine, where it is the host target. Not every such machine has a
> compiler with that name. Debian and Ubuntu install their native ARM64 `gcc`
> as `aarch64-linux-gnu-gcc` too, so there the config happens to work, but on
> other systems a committed config can break native ARM64 builds for anyone who
> checks out your project on ARM hardware (an ARM CI runner, a Graviton box, an
> ARM64 container). Cargo has no "only when cross-compiling" conditional, so
> keep the setting out of the committed config and scope it to the command
> that needs it.
>
> If you prefer the config file for local convenience, add `.cargo/config.toml`
> to `.gitignore` so it stays a machine-local choice.

The ARM64 library is at `target/aarch64-unknown-linux-gnu/release/libjson_plugin.so`.

The library needs at least the glibc version of the toolchain that linked it. Ubuntu 24.04's cross-compiler makes it
need glibc 2.34, so it won't load on older systems such as Debian 11 or Raspberry Pi OS 11 (glibc 2.31). To support
those, build with [`cross`](#alternative-using-cross) instead, whose images link against an older glibc (2.30 for
this plugin), or build on the oldest system you support. To check what a library needs:

```bash
objdump -T target/aarch64-unknown-linux-gnu/release/libjson_plugin.so | grep -o 'GLIBC_[0-9.]*' | sort -V | tail -1
```

Verify the architectures:

```bash
file target/release/libjson_plugin.so
# ELF 64-bit LSB shared object, x86-64, ...

file target/aarch64-unknown-linux-gnu/release/libjson_plugin.so
# ELF 64-bit LSB shared object, ARM aarch64, ...
```

## Step 4: Create Multi-Platform Bundle

Bundle both libraries into a single signed `.rbp` file. If you don't have a signing key yet, create one first with
`rustbridge keygen` ([Chapter 5](../05-production-bundles/01-code-signing.md)). You'll be asked for the key's password;
where there is no terminal, put it in the `RUSTBRIDGE_SIGNING_KEY_PASSWORD` environment variable.

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib linux-x86_64:target/release/libjson_plugin.so \
  --lib linux-aarch64:target/aarch64-unknown-linux-gnu/release/libjson_plugin.so \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

Verify the bundle contains both platforms:

```bash
rustbridge bundle list json-plugin-0.1.0.rbp
```

```
Bundle: json-plugin v0.1.0
Bundle format: v1.0

Platforms:
  linux-aarch64:
    Variants: release
  linux-x86_64:
    Variants: release

Signing keys (named in the manifest, not verified):
  SLH-DSA (.minisig2): U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx

Files:
  manifest.json
  manifest.json.minisig2
  lib/linux-x86_64/release/libjson_plugin.so
  lib/linux-x86_64/release/libjson_plugin.so.minisig2
  lib/linux-aarch64/release/libjson_plugin.so
  lib/linux-aarch64/release/libjson_plugin.so.minisig2
```

## Step 5: Build the Java Consumer JAR

Navigate to your Java consumer project and build a fat JAR with all dependencies:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin/consumers/java-ffm
```

In `build.gradle.kts`, add the Shadow plugin to the `plugins` block, and add a `tasks.shadowJar` block:

```kotlin
plugins {
    java
    application
    id("com.gradleup.shadow") version "9.6.1"
}

tasks.shadowJar {
    // Lets Java 22+ find its own version of the rustbridge classes
    manifest {
        attributes("Multi-Release" to "true")
    }
}
```

The Chapter 4 application always opens `json-plugin-0.1.0.rbp` and doesn't check signatures. In `Main.java`, make `main` take the bundle from its first argument, and verify the bundle with your public key, which is the second line of `~/.rustbridge/signing.pub`:

```java
String bundlePath = args.length > 0 ? args[0] : "json-plugin-0.1.0.rbp";

var bundleLoader = BundleLoader.builder()
    .bundlePath(bundlePath)
    .trustedPublicKey("U0...")  // your public key
    .build();
```

Build the fat JAR:

```bash
./gradlew shadowJar
```

Shadow may warn that `META-INF/annotations.kotlin_module` is matched by a transformer whose duplicates strategy is
`EXCLUDE`. The file comes from the `org.jetbrains:annotations` dependency and isn't needed at run time, so you can ignore
the warning.

The JAR is at `build/libs/json-plugin-java-ffm-1.0.0-all.jar` (the name includes the project name and version).

## Step 6: Run Locally (x86_64)

Test on your development machine:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin

# Run with the bundle
java --enable-preview --enable-native-access=ALL-UNNAMED \
  -jar consumers/java-ffm/build/libs/json-plugin-java-ffm-1.0.0-all.jar \
  json-plugin-0.1.0.rbp
```

The `BundleLoader` checks the bundle's signatures against your public key, then extracts the correct library for your platform. A bundle signed with a different key fails to load.

## Step 7: Deploy to Raspberry Pi (ARM64)

Copy the two files to your Raspberry Pi:

```bash
scp json-plugin-0.1.0.rbp pi@raspberrypi:~/
scp consumers/java-ffm/build/libs/json-plugin-java-ffm-1.0.0-all.jar pi@raspberrypi:~/
```

SSH into the Pi and run:

```bash
ssh pi@raspberrypi
cd ~
java --enable-preview --enable-native-access=ALL-UNNAMED \
  -jar json-plugin-java-ffm-1.0.0-all.jar json-plugin-0.1.0.rbp
```

The same JAR and `.rbp` file work on both platforms—the bundle loader extracts the ARM64 library automatically.

The Pi needs the same Java version as the machine that built the JAR, or a newer one. Gradle compiles for the Java it
runs on, so a JAR built on Java 25 fails on a Pi with Java 21, with `UnsupportedClassVersionError`. Check `java -version`
on the Pi, and build the JAR with that version (set `JAVA_HOME` before running `./gradlew shadowJar`), or install a newer
Java on the Pi.

> **Tip**: On Java 22+, FFM is stable, so you can leave out `--enable-preview`.

## Alternative: Using `cross`

If you prefer Docker-based cross-compilation, the [cross](https://github.com/cross-rs/cross) tool provides
pre-configured containers:

```bash
cargo install cross --git https://github.com/cross-rs/cross
cross build --release --target aarch64-unknown-linux-gnu
```

This avoids manual toolchain setup but requires Docker or Podman.

## Cross-Compilation Limitations

Cross-compilation works well for **pure Rust** plugins. If your plugin uses C libraries (via `-sys` crates), you'll
need:

- Cross-compiled versions of those libraries, or
- Pure Rust alternatives (e.g., `rustls` instead of `openssl`), or
- Native builds on each target platform

The json-plugin uses only pure Rust dependencies, so it cross-compiles without issues.

## Summary

You've learned to:

1. Cross-compile a Rust plugin for ARM64 from x86_64
2. Bundle multiple architectures into a single `.rbp` file
3. Build a portable Java JAR
4. Deploy and run on different platforms with the same files

The combination of multi-platform bundles and Java's "write once, run anywhere" makes deployment simple—copy two files
and run.

## What's Next?

Continue to [Chapter 7: Backpressure Queues](../07-backpressure-queues/README.md) to learn how to implement bounded queues with flow control for C#, Python, and Rust consumers.
