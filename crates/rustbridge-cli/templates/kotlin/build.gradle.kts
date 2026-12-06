plugins {
    kotlin("jvm") version "2.3.0"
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
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.0.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.0.0")

    // JSON serialization
    implementation("tools.jackson.module:jackson-module-kotlin:3.1.9")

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
