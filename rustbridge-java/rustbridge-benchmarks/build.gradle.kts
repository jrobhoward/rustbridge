plugins {
    java
    id("me.champeau.jmh") version "0.7.2"
}

dependencies {
    // Project dependencies
    implementation(project(":rustbridge-core"))
    implementation(project(":rustbridge-ffm"))

    // JMH
    jmh("org.openjdk.jmh:jmh-core:1.37")
    jmhAnnotationProcessor("org.openjdk.jmh:jmh-generator-annprocess:1.37")
}

// The Java version to build and run the benchmarks with, such as -PbenchmarkJava=25.
// FFM requires Java 21+
val benchmarkJava = providers.gradleProperty("benchmarkJava").map { it.toInt() }.getOrElse(21)
require(benchmarkJava >= 21) { "benchmarkJava must be 21 or later, not $benchmarkJava" }

java {
    toolchain {
        languageVersion.set(JavaLanguageVersion.of(benchmarkJava))
    }
}

// Check if running Java 21 (needs --enable-preview for FFM)
val needsPreview = provider {
    java.toolchain.languageVersion.get().asInt() == 21
}

// On Java 22+, use rustbridge-ffm's multi-release JAR, whose Java 22 classes replace the
// Java 21 preview classes. Its class directories hold only the preview classes
if (benchmarkJava >= 22) {
    listOf("jmhCompileClasspath", "jmhRuntimeClasspath").forEach { name ->
        configurations.named(name) {
            attributes {
                attribute(
                    LibraryElements.LIBRARY_ELEMENTS_ATTRIBUTE,
                    objects.named(LibraryElements.JAR),
                )
            }
        }
    }
}

// The benchmark JAR merges rustbridge-ffm's, so it must be multi-release too, or Java 22+
// would load the preview classes
tasks.named<Jar>("jmhJar") {
    manifest {
        attributes("Multi-Release" to "true")
    }
}

// The generator loads the benchmark classes, which are compiled with preview features on Java 21
tasks.named<me.champeau.jmh.JmhBytecodeGeneratorTask>("jmhRunBytecodeGenerator") {
    if (needsPreview.get()) {
        jvmArgs.add("--enable-preview")
    }
}

jmh {
    // JMH configuration
    warmupIterations.set(3)
    iterations.set(5)
    fork.set(2)
    threads.set(1)

    // Output format
    resultFormat.set("JSON")
    resultsFile.set(project.file("build/reports/jmh/results.json"))

    // Include all benchmarks by default
    includes.set(listOf(".*Benchmark.*"))

    // JVM args for benchmark execution
    // --enable-preview on Java 21; --enable-native-access avoids a warning, and Java will require it
    // --enable-preview is only needed for Java 21 (FFM is stable in Java 22+)
    jvmArgs.set(buildList {
        if (needsPreview.get()) {
            add("--enable-preview")
        }
        add("--enable-native-access=ALL-UNNAMED")
        add("-Djava.library.path=${rootProject.projectDir.parentFile}/target/release")
    })
}
