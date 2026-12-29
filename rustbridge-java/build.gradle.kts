plugins {
    java
    `java-library`
    `maven-publish`
    signing
}

allprojects {
    group = "io.github.jrobhoward.rustbridge"
    version = "2.2.0"

    repositories {
        mavenCentral()
    }
}

subprojects {
    apply(plugin = "java")
    apply(plugin = "java-library")

    val isPublished = project.name != "rustbridge-benchmarks"
    if (isPublished) {
        apply(plugin = "maven-publish")
        apply(plugin = "signing")
        apply(plugin = "jacoco")

        // JaCoCo changes the classes under test, so the tests run without it unless asked.
        // See docs/TESTING_JAVA.md.
        tasks.withType<Test> {
            extensions.configure<JacocoTaskExtension> {
                isEnabled = providers.gradleProperty("coverage").isPresent
            }
        }
        tasks.named("jacocoTestReport") {
            dependsOn(tasks.named("test"))
        }
    }

    java {
        toolchain {
            // FFM requires Java 21+
            languageVersion.set(JavaLanguageVersion.of(21))
        }
    }

    // Check if running Java 21 (needs --enable-preview for FFM)
    // Java 22+ has FFM as a stable feature and doesn't need this flag
    val needsPreview = provider {
        java.toolchain.languageVersion.get().asInt() == 21
    }

    // Modules that use FFM APIs directly (rustbridge-core only uses standard Java APIs)
    val usesFfm = project.name != "rustbridge-core"

    tasks.withType<JavaCompile> {
        options.encoding = "UTF-8"
        options.compilerArgs.add("-Xlint:all")
        if (usesFfm && needsPreview.get()) {
            options.compilerArgs.add("--enable-preview")
        }
    }

    tasks.withType<Javadoc> {
        options {
            this as StandardJavadocDocletOptions
            addStringOption("Xdoclint:none", "-quiet")
        }
    }

    tasks.withType<Test> {
        useJUnitPlatform()
        // Without these, Gradle would not run the tests again after a change to the example plugin
        // or the shared test bundles
        inputs.files(
            fileTree(rootDir.resolve("../target/release")) { include("*hello_plugin.*") },
            fileTree(rootDir.resolve("../target/debug")) { include("*hello_plugin.*") },
            fileTree(rootDir.resolve("../crates/rustbridge-bundle/testdata"))
        ).withPropertyName("nativeTestInputs").withPathSensitivity(PathSensitivity.RELATIVE)
        if (usesFfm && needsPreview.get()) {
            jvmArgs("--enable-preview")
        }
    }

    dependencies {
        implementation("org.slf4j:slf4j-api:2.0.20")
        testImplementation("org.junit.jupiter:junit-jupiter:6.1.3")
        testRuntimeOnly("org.junit.platform:junit-platform-launcher")
        testRuntimeOnly("org.slf4j:slf4j-simple:2.0.20")
    }

    if (isPublished) {
        java {
            withJavadocJar()
            withSourcesJar()
        }

        tasks.withType<Jar> {
            metaInf {
                from(rootDir.resolve("../LICENSE-MIT"), rootDir.resolve("../LICENSE-APACHE"))
            }
        }

        publishing {
            publications {
                create<MavenPublication>("maven") {
                    from(components["java"])
                    pom {
                        name.set(project.name)
                        description.set("RustBridge - Rust shared libraries callable from Java/Kotlin")
                        url.set("https://github.com/jrobhoward/rustbridge")

                        licenses {
                            license {
                                name.set("MIT License")
                                url.set("https://opensource.org/licenses/MIT")
                            }
                            license {
                                name.set("Apache License, Version 2.0")
                                url.set("https://www.apache.org/licenses/LICENSE-2.0")
                            }
                        }

                        developers {
                            developer {
                                id.set("jrobhoward")
                            }
                        }

                        scm {
                            connection.set("scm:git:git://github.com/jrobhoward/rustbridge.git")
                            developerConnection.set("scm:git:ssh://github.com/jrobhoward/rustbridge.git")
                            url.set("https://github.com/jrobhoward/rustbridge")
                        }
                    }
                }
            }

            repositories {
                maven {
                    name = "staging"
                    url = uri(layout.buildDirectory.dir("staging-deploy"))
                }
            }
        }

        signing {
            useGpgCmd()
            sign(publishing.publications["maven"])
        }
    }
}
