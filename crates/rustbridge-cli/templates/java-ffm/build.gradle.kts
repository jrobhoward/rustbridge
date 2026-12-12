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
    implementation("io.github.jrobhoward.rustbridge:rustbridge-core:2.0.0")
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.0.0")

    // JSON serialization
    implementation("com.google.code.gson:gson:2.10.1")

    testImplementation("org.junit.jupiter:junit-jupiter:5.10.0")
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
