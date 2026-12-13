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

    // Build for Kotlin 2.4 whatever compiler builds it, so that users need Kotlin 2.3 or later
    // (a compiler reads metadata up to one version ahead) and get kotlin-stdlib 2.4.
    // Raise these on purpose, as a change to what users need, not with a compiler update.
    coreLibrariesVersion = "2.4.21"
    compilerOptions {
        languageVersion.set(org.jetbrains.kotlin.gradle.dsl.KotlinVersion.KOTLIN_2_4)
        apiVersion.set(org.jetbrains.kotlin.gradle.dsl.KotlinVersion.KOTLIN_2_4)
    }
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
