# Section 1: Project Setup

In this section, you'll set up the Java FFM consumer project that was generated with your plugin.

## Use the Generated Consumer

If you created your plugin with `--java-ffm` in Chapter 3, you already have a consumer project:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin/consumers/java-ffm
```

If you didn't, generate one now:

```bash
cd $RUSTBRIDGE_WORKSPACE
rustbridge new json-plugin --java-ffm
cd json-plugin/consumers/java-ffm
```

## Verify the Project Structure

```
consumers/java-ffm/
├── build.gradle.kts
├── settings.gradle.kts
├── gradle/
│   └── wrapper/
├── gradlew
├── gradlew.bat
└── src/
    └── main/
        └── java/
            └── com/
                └── example/
                    └── Main.java
```

## Copy Your Plugin Bundle

Copy the bundle you created in Chapter 3:

```bash
cp ../../target/bundle/json-plugin-0.1.0.rbp .
```

> **Note**: The bundle path is relative to the consumers/java-ffm directory.

## Examine build.gradle.kts

The generated `build.gradle.kts` includes:

```kotlin
plugins {
    java
    application
}

group = "com.example"
version = "1.0.0"

application {
    mainClass.set("com.example.Main")
}

repositories {
    mavenCentral()
}

dependencies {
    // rustbridge dependencies
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.1.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.1.0")

    // JSON serialization
    implementation("com.google.code.gson:gson:2.15.0")

    // Logging backend for SLF4J, which rustbridge logs its warnings and errors through. Replace it
    // with your application's own, such as logback-classic: use one backend only.
    runtimeOnly("org.slf4j:slf4j-simple:2.0.20")

    testImplementation("org.junit.jupiter:junit-jupiter:6.1.3")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

java {
    toolchain {
        // Use the Java that runs Gradle. FFM requires Java 21+
        languageVersion.set(JavaLanguageVersion.of(maxOf(21, JavaVersion.current().majorVersion.toInt())))
    }
}

// Check if running Java 21 (needs --enable-preview for FFM)
// Java 22+ has FFM as a stable feature and doesn't need this flag
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.test {
    useJUnitPlatform()
}

tasks.withType<JavaCompile> {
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

tasks.withType<Test> {
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
}
```

Key points:

- **mavenCentral()**: Resolves rustbridge libraries from Maven Central
- **rustbridge-ffm**: Uses Java's Foreign Function & Memory API
- **gson**: For JSON serialization (simpler than Jackson for Java)
- **needsPreview**: Automatically detects Java 21 and adds `--enable-preview`
- **jvmArgs**: `--enable-native-access` lets FFM call native code without a warning

## Build the Project

Verify everything compiles:

```bash
./gradlew build
```

## What's Next?

In the next section, you'll update Main.java to load and call the JSON plugin.

[Continue to Section 2: Calling the Plugin →](./02-calling-plugin.md)
