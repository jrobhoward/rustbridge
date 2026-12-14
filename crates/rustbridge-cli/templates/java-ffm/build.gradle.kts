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
