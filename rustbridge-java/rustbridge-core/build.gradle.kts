plugins {
    `java-library`
}

dependencies {
    api("tools.jackson.core:jackson-databind:3.1.9")
    api("tools.jackson.module:jackson-module-kotlin:3.1.9")
    api("org.jetbrains:annotations:26.1.0") // Null-safety annotations
    implementation("org.bouncycastle:bcprov-jdk18on:1.87") // BLAKE2b for minisign prehashing
}

java {
    withJavadocJar()
    withSourcesJar()
}

// Compile for Java 21 (FFM is the only implementation, requires 21+)
tasks.withType<JavaCompile> {
    options.release.set(21)
}
