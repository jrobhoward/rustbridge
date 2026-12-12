plugins {
    `java-library`
    kotlin("jvm") version "2.4.21"
}

dependencies {
    api(project(":rustbridge-core"))
    api(project(":rustbridge-ffm"))

    // Kotlin stdlib
    implementation(kotlin("stdlib"))

    // Coroutines
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")

    // JSON serialization (reuse Jackson with Kotlin module)
    implementation("tools.jackson.module:jackson-module-kotlin:3.1.9")

    // Test dependencies
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
}

java {
    withJavadocJar()
    withSourcesJar()
}

kotlin {
    // FFM requires Java 21+
    jvmToolchain(21)
}

// Check if running Java 21 (needs --enable-preview for FFM)
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile> {
    compilerOptions {
        freeCompilerArgs.add("-Xjsr305=strict")
    }
}

tasks.withType<Test> {
    // --enable-preview on Java 21; --enable-native-access avoids a warning, and Java will require it
    // --enable-preview is only needed for Java 21 (FFM is stable in Java 22+)
    if (needsPreview.get()) {
        jvmArgs("--enable-preview")
    }
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    systemProperty("junit.jupiter.execution.timeout.default", "60s")
}
