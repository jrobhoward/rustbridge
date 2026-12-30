# Section 1: Project Setup

In this section, you'll set up a Kotlin project to consume your regex plugin.

## Generate the Kotlin Consumer

```bash
cd $RUSTBRIDGE_WORKSPACE

rustbridge new regex-kotlin-app --kotlin
cd regex-kotlin-app/consumers/kotlin
```

## Verify the Project Structure

The `rustbridge new` command creates a Rust plugin at the root with consumers in the `consumers/` directory:

```
regex-kotlin-app/
├── .gitignore
├── Cargo.toml                 # Rust plugin
├── src/
│   └── lib.rs
└── consumers/
    └── kotlin/
        ├── .gitignore
        ├── build.gradle.kts
        ├── gradle.properties
        ├── settings.gradle.kts
        ├── gradle/
        ├── gradlew
        ├── gradlew.bat
        └── src/
            └── main/
                └── kotlin/
                    └── com/
                        └── example/
                            └── Main.kt
```

The Rust plugin at the root is the template's echo plugin. This chapter doesn't use it: the Kotlin app loads your regex
plugin from Chapter 1 instead. You can also ignore the next steps that `rustbridge new` printed, which are about the echo
plugin.

> **Tip**: If you're a git user, at this point, you may want to run `git init`, `git add .` and `git commit` from
> `regex-kotlin-app/` (the root). At the end of each tutorial section, you can commit your progress.


> **Tip**: Now would also be a good time to load the project in your IDE or editor of choice.
> I recommend IntelliJ IDEA.

## Copy Your Plugin Bundle

Rebuild the bundle from Chapter 1, then copy it here:

```bash
# From consumers/kotlin/
(cd $RUSTBRIDGE_WORKSPACE/regex-plugin && cargo build --release && rustbridge pack --no-sign)
cp $RUSTBRIDGE_WORKSPACE/regex-plugin/target/bundle/regex-plugin-0.1.0.rbp .
```

`rustbridge pack` bundles the library that is already in `target/release`. It doesn't build one, so build first.
Otherwise the bundle can hold an older build of the plugin, and calls fail with `unknown message type: match`. If the
library is older than the source, `pack` prints `Warning: Release library appears out of date`.

## Examine build.gradle.kts

The template's `build.gradle.kts`:

```kotlin
plugins {
    kotlin("jvm") version "2.5.0"
    application
}

group = "com.example"
version = "1.0.0"

application {
    mainClass.set("com.example.MainKt")
}

repositories {
    mavenCentral()
}

dependencies {
    // rustbridge dependencies
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.2.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.2.0")

    // JSON serialization
    implementation("tools.jackson.module:jackson-module-kotlin:3.1.10")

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
// Java 22+ has FFM as a stable feature and doesn't need this flag
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.withType<org.gradle.api.tasks.compile.JavaCompile> {
    if (needsPreview.get()) {
        options.compilerArgs.add("--enable-preview")
    }
}

tasks.test {
    useJUnitPlatform()
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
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

Key points:

- **mavenCentral()**: Resolves rustbridge libraries from Maven Central
- **rustbridge-ffm**: Uses FFM (Foreign Function & Memory API) for native access (Java 21+)
- **jackson-module-kotlin**: For JSON serialization
- **needsPreview**: On Java 21, FFM is a preview feature, so the build adds `--enable-preview`. Java 22 and later don't need it
- **--enable-native-access**: Allows native access. Without it, current Java versions print a warning, and a future one will refuse to load the plugin
- **stdout.encoding**: Makes text such as `µs` print correctly through Gradle on Windows

## Build the Project

Verify everything compiles:

```bash
./gradlew build
```

Don't run it yet: `Main.kt` still calls the `echo` message, which the regex plugin doesn't have.

## Verify Your Bundle

You can inspect the bundle contents:

```bash
rustbridge bundle list regex-plugin-0.1.0.rbp
```

Output:

```
Bundle: regex-plugin v0.1.0
Bundle format: v1.0

Platforms:
  linux-x86_64:
    Variants: release

Signing keys (named in the manifest, not verified):
  (not signed)

Files:
  manifest.json
  lib/linux-x86_64/release/libregex_plugin.so
```

## What's Next?

In the next section, you'll update Main.kt to load and call the regex plugin.

[Continue to Section 2: Calling the Plugin →](./02-calling-plugin.md)
