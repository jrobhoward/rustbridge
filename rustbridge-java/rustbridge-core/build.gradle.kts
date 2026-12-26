plugins {
    `java-library`
}

dependencies {
    // The only part of Jackson in the API: annotations, which are the same in Jackson 2 and 3
    api("com.fasterxml.jackson.core:jackson-annotations:2.21")
    implementation("tools.jackson.core:jackson-databind:3.1.10")
    api("org.jetbrains:annotations:26.1.0") // Null-safety annotations
    implementation("org.bouncycastle:bcprov-jdk18on:1.87") // minisign: BLAKE2b prehashing, SLH-DSA
}

java {
    withJavadocJar()
    withSourcesJar()
}

// Compile for Java 21 (FFM is the only implementation, requires 21+)
tasks.withType<JavaCompile> {
    options.release.set(21)
}
