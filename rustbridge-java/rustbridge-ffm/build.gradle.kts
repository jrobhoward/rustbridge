plugins {
    `java-library`
}

// Multi-release JAR: supports Java 21+ (preview) and Java 22+ (stable FFM APIs)
java {
    toolchain {
        languageVersion.set(JavaLanguageVersion.of(21))
    }
    withJavadocJar()
    withSourcesJar()
}

dependencies {
    api(project(":rustbridge-core"))
}

// Base classes use Java 21 preview APIs (allocateUtf8String, getUtf8String)
tasks.withType<JavaCompile>().configureEach {
    if (name == "compileJava") {
        options.compilerArgs.add("--enable-preview")
    }
}

// Java 22+ source set with stable APIs (allocateFrom, getString)
sourceSets {
    create("java22") {
        java.srcDir("src/main/java22")
    }
}

// Compile java22 sources with Java 22 toolchain (no preview needed)
// Include main's output so java22 can see NativeBindings, etc.
tasks.named<JavaCompile>("compileJava22Java") {
    dependsOn(tasks.compileJava)
    classpath = sourceSets.main.get().compileClasspath + sourceSets.main.get().output
    javaCompiler.set(javaToolchains.compilerFor {
        languageVersion.set(JavaLanguageVersion.of(22))
    })
}

// Package as multi-release JAR
tasks.jar {
    dependsOn("compileJava22Java")
    into("META-INF/versions/22") {
        from(sourceSets["java22"].output)
    }
    manifest {
        attributes("Multi-Release" to "true")
    }
}

tasks.named<Jar>("sourcesJar") {
    into("META-INF/versions/22") {
        from(sourceSets["java22"].allSource)
    }
}

// Tests need both preview (Java 21) and native access flags
tasks.withType<Test> {
    jvmArgs("--enable-preview", "--enable-native-access=ALL-UNNAMED")
    systemProperty("junit.jupiter.execution.timeout.default", "60s")
}

// Closing a plugin from its own log callback leaves it running (the plugin refuses to shut down
// on its own thread), so that test runs in a JVM of its own, where it cannot affect other tests
val isolatedTest by tasks.registering(Test::class) {
    description = "Runs the tests that leave a plugin running, each in a JVM of its own."
    group = "verification"
    testClassesDirs = tasks.test.get().testClassesDirs
    classpath = tasks.test.get().classpath
    filter {
        includeTestsMatching("io.github.jrobhoward.rustbridge.ffm.FfmPluginCloseFromCallbackTest")
    }
}

tasks.test {
    exclude("**/FfmPluginCloseFromCallbackTest.class")
    useJUnitPlatform { excludeTags("benchmark") }
    finalizedBy(isolatedTest)
}

// Benchmarks compare timings, which are too noisy on shared CI runners to assert on, so they
// run only when asked for. Not part of check.
val benchmarkTest by tasks.registering(Test::class) {
    description = "Runs the tests tagged benchmark."
    group = "verification"
    testClassesDirs = tasks.test.get().testClassesDirs
    classpath = tasks.test.get().classpath
    useJUnitPlatform { includeTags("benchmark") }
}

// The tests above run the Java 21 classes. Run the same tests on Java 25 against the packaged
// JAR, where the Java 22+ classes are used.
val java25 = JavaLanguageVersion.of(25)

val compileTestJava25 by tasks.registering(JavaCompile::class) {
    source = sourceSets.test.get().java
    classpath = sourceSets["java22"].output + sourceSets.test.get().compileClasspath
    destinationDirectory.set(layout.buildDirectory.dir("classes/java/test25"))
    javaCompiler.set(javaToolchains.compilerFor { languageVersion.set(java25) })
}

val testJava25 by tasks.registering(Test::class) {
    description = "Runs the tests on Java 25 against the packaged JAR."
    group = "verification"
    testClassesDirs = files(compileTestJava25)
    exclude("**/FfmPluginCloseFromCallbackTest.class")
    useJUnitPlatform { excludeTags("benchmark") }
    classpath = files(compileTestJava25, tasks.jar) +
        (sourceSets.test.get().runtimeClasspath - sourceSets.main.get().output - sourceSets.test.get().output)
    javaLauncher.set(javaToolchains.launcherFor { languageVersion.set(java25) })
    // Without --enable-preview, and denying native access that has not been allowed, as future
    // Java versions will do by default
    setJvmArgs(listOf("--enable-native-access=ALL-UNNAMED", "--illegal-native-access=deny"))
}

tasks.check {
    dependsOn(testJava25)
}

tasks.jacocoTestReport {
    dependsOn(isolatedTest)
    executionData(isolatedTest.get())
}

// The JAR has a Java 21 and a Java 22+ version of some classes, and a JaCoCo report can only have
// one of each
tasks.register<JacocoReport>("jacocoTestJava25Report") {
    description = "Generates code coverage report for the Java 22+ classes."
    group = "verification"
    dependsOn(testJava25)
    executionData(testJava25.get())
    sourceSets(sourceSets["java22"])
}

tasks.withType<Javadoc> {
    val opts = options as StandardJavadocDocletOptions
    opts.addStringOption("source", "21")
    opts.addBooleanOption("-enable-preview", true)
}
