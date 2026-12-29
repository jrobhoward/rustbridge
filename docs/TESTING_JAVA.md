# rustbridge Java Testing Conventions

This document describes the testing conventions for the Java modules in `rustbridge-java/`:
`rustbridge-core` (interfaces, configuration, bundle loading and signature checks) and
`rustbridge-ffm` (the FFM implementation that loads and calls plugins). The Kotlin extensions are
covered by [TESTING_KOTLIN.md](./TESTING_KOTLIN.md).

> **Note**: This guide follows the [shared testing conventions](./TESTING.md#cross-language-testing-conventions) used across all rustbridge languages, including the triple-underscore naming pattern and Arrange-Act-Assert structure.

## Checks

No Checkstyle or SpotBugs task is configured. `javac` runs with `-Xlint:all`; on Java 21 the
`[preview]` warnings for the FFM API are expected.

From `rustbridge-java/`, `./gradlew check` runs every module's tests, including the
`rustbridge-ffm` tests on Java 25 (see [Two JDKs](#two-jdks)). Run it before code is considered
ready for review.

## Where Tests Live

Tests are in the same package as the code they test, so that they can use package-private hooks
such as `FfmPlugin.isLibraryLoaded()` and `FfmPlugin.setCloseTimeout(...)`:

```
rustbridge-java/
├── rustbridge-core/src/
│   ├── main/java/io/github/jrobhoward/rustbridge/
│   │   ├── PluginConfig.java
│   │   ├── MinisignVerifier.java
│   │   └── ...
│   └── test/java/io/github/jrobhoward/rustbridge/
│       ├── PluginConfigTest.java
│       ├── MinisignVerifierTest.java
│       ├── PublicApiTest.java
│       └── ...
└── rustbridge-ffm/src/
    ├── main/java/io/github/jrobhoward/rustbridge/ffm/      Java 21 classes (FFM preview API)
    ├── main/java22/io/github/jrobhoward/rustbridge/ffm/    Java 22+ classes (stable FFM API)
    └── test/java/io/github/jrobhoward/rustbridge/ffm/
        ├── CallGuardTest.java
        ├── FfmPluginCloseTest.java
        ├── TestPluginLoader.java                           finds the plugin libraries
        └── ...
```

A class's tests are in `{ClassName}Test.java` (`CallGuard` → `CallGuardTest`). A class for one
concern that cuts across classes is named for that concern, such as `FfmPluginCloseTest` or
`SharedCallbackMultiPluginTest`. Test classes and methods are package-private.

## Test Names

Tests follow the shared pattern, with **triple underscores** as separators:

```
subjectUnderTest___condition___expectedResult
```

The subject is the method under test, spelled as in the code (`callRawBytes`, `enter`, `close`).
The condition and the expected result are lowercase words joined by underscores:

```java
@Test
void enter___after_close___is_refused_and_not_counted() { ... }

@Test
void getEffectiveBuildInfo___variant_no_build_info___falls_back_to_top_level() throws Exception { ... }
```

Some older tests use PascalCase for the condition and result
(`callRawBytes___ConcurrentCalls___AllSucceed`); use lowercase for new ones. Many tests also have
a `@DisplayName` with a sentence. It is optional; the method name is what must read as a
specification.

## Test Body Structure

Tests follow the **Arrange-Act-Assert** pattern, separated by single blank lines, without
`// Arrange`, `// Act` or `// Assert` comments:

```java
@Test
void enter___before_close___is_counted_until_exit() {
    CallGuard guard = new CallGuard();

    int slot = guard.enter();
    long during = guard.inProgress();
    guard.exit(slot);

    assertTrue(slot >= 0);
    assertEquals(1, during);
    assertEquals(0, guard.inProgress());
}
```

When the act step has to happen while something else is in progress (a call on another thread,
for example), record what you need into local variables during the act step and assert on them
afterwards, as above.

## Assertions

Use JUnit Jupiter's assertions (`import static org.junit.jupiter.api.Assertions.*`). `assertThrows`
returns the exception, so check its message or code rather than only its type:

```java
@Test
void call___after_close___throws_closed() throws Exception {
    FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
    plugin.close();

    PluginException error = assertThrows(PluginException.class,
            () -> plugin.call("echo", "{\"message\": \"after close\"}"));

    assertEquals("Plugin has been closed", error.getMessage());
    assertEquals(LifecycleState.STOPPED, plugin.getState());
}
```

Prefer specific assertions (`assertEquals` with the expected value) over `assertTrue` on a
condition, and give `assertTrue`/`assertFalse` a message saying what went wrong. Don't use Java's
`assert` statement.

## Tests Without the Native Library

Test classes that do not call into a plugin directly: `CallGuardTest` creates a `CallGuard`,
`PluginConfigTest` builds configurations. To test code that takes a `Plugin`, implement the
interface with a small fake. The build has no mocking library.

## Tests Against hello-plugin

Most `rustbridge-ffm` tests load the example plugin, so build it first, from the repository root:

```bash
cargo build -p hello-plugin --release
```

`TestPluginLoader.findHelloPluginLibrary()` looks for it in `target/release`, then
`target/debug`, relative to `rustbridge-java/rustbridge-ffm` (where Gradle runs the tests), and
fails with a message saying how to build it. `TestPluginLoader.findLibrary(name)` finds other
plugins built in the workspace.

Load a plugin for each test and close it afterwards, with `@BeforeEach`/`@AfterEach` or
try-with-resources, so that tests do not depend on each other:

```java
@BeforeEach
void loadPlugins() throws PluginException {
    PluginConfig config = PluginConfig.defaults().workerThreads(4);
    plugin = FfmPluginLoader.load(PLUGIN_PATH, config, null);
}

@AfterEach
void closePlugins() {
    if (plugin != null) {
        plugin.close();
        plugin = null;
    }
}
```

Some classes number their tests with `@Order`; that only orders the output, and each test must
still pass on its own.

Cast to `FfmPlugin` only when a test needs a package-private hook. Useful requests to
hello-plugin: `echo`, `test.sleep` (`{"duration_ms": N}`) for a call that stays in progress, and
the binary benchmark messages.

### Tests with threads

Several tests close a plugin while other threads call it. Don't rely on sleeps alone to order
threads: start the other thread, wait on a `CountDownLatch` it releases, then sleep briefly so its
call is inside the plugin. Give every `Future.get` and `join` a timeout, and shut executors down.
On a slow CI runner (Windows especially), something released by one thread may reach another a
little later: wait for the state you need rather than asserting it straight after.

### Tests that leave a plugin running

A plugin refuses to shut down on one of its own threads, so a test that closes it from its log
callback leaves it running. Such tests are in `FfmPluginCloseFromCallbackTest`, which the
`isolatedTest` task runs in a JVM of its own and the `test` task excludes. Put any other test that
leaves a plugin or a thread behind there as well.

## Two JDKs

`rustbridge-ffm` is a multi-release JAR: the classes in `src/main/java` use Java 21's preview FFM
API, and those in `src/main/java22` replace them on Java 22 and later. So the tests run twice:

- `test` (and `isolatedTest`) on Java 21, with `--enable-preview`, against the Java 21 classes
- `testJava25` on Java 25 against the packaged JAR, so against the Java 22+ classes, without
  `--enable-preview` and with `--illegal-native-access=deny`, as later Java versions will default to

The same test sources are compiled for both. In tests, use only FFM API that is the same in Java
21 and 22 (`Arena`, `MemorySegment` reads and writes); for example, not
`allocateUtf8String` (Java 21) or `allocateFrom` (Java 22). A change to a class in `src/main/java`
usually needs the same change in `src/main/java22`; `testJava25` catches a missed one.

## Checks Shared With Other Modules

- **`PublicApiTest`** (`rustbridge-core`) fails if a public signature in the core package uses a
  Jackson type, so that Jackson's next major version does not force a major version of
  rustbridge. Keep Jackson types out of the public API.
- **`MinisignVerifierTest`** runs the signature vectors shared by every host's verifier, from
  `crates/rustbridge-bundle/testdata/minisign_vectors.json` (Ed25519) and `minisign2_vectors.json`
  (SLH-DSA). When a verifier changes, add new
  cases there rather than only in Java, so that all six verifiers keep accepting and rejecting the
  same inputs.

## Test Timeouts

Every test in `rustbridge-ffm` and `rustbridge-kotlin` has a 60-second limit by default: their
`build.gradle.kts` files set `junit.jupiter.execution.timeout.default`. Classes that load a plugin
also declare `@Timeout(value = 60, unit = TimeUnit.SECONDS)` at class level, so the limit is
visible in the code. Give a test that should finish much sooner its own `@Timeout`.

## Benchmarks

Timing assertions are too noisy for shared CI runners, so they are kept out of `test` and
`check`:

- Tests tagged `@Tag("benchmark")` (`TransportBenchmarkTest`) run only with the `benchmarkTest`
  task.
- JMH benchmarks are in `rustbridge-benchmarks`, which is not published. See
  [Benchmark Results](./BENCHMARK_RESULTS.md).

## Running Tests

From `rustbridge-java/`:

```bash
# Every module on Java 21
./gradlew test

# Every module, plus the rustbridge-ffm tests on Java 25
./gradlew check

# One module
./gradlew :rustbridge-ffm:test

# One test class
./gradlew :rustbridge-ffm:test --tests "io.github.jrobhoward.rustbridge.ffm.FfmPluginCloseTest"

# One test
./gradlew :rustbridge-ffm:test --tests "*FfmPluginCloseTest.call___after_close___throws_closed"

# The same tests on Java 25
./gradlew :rustbridge-ffm:testJava25 --tests "*FfmPluginCloseTest*"

# The timing benchmarks
./gradlew :rustbridge-ffm:benchmarkTest -i
```

The build adds `--enable-preview` on Java 21 and `--enable-native-access=ALL-UNNAMED` to the
test JVM; nothing needs to be passed by hand. The build uses Java 21, 22 and 25 toolchains;
Gradle uses installed JDKs and downloads any that are missing (the Foojay resolver in
`settings.gradle.kts`).

## Coverage

JaCoCo measures the coverage of the three published modules (`rustbridge-core`, `rustbridge-ffm`
and `rustbridge-kotlin`). It changes the classes under test, so the tests run without it unless
`-Pcoverage` is given:

```bash
# Every module, with rustbridge-ffm's classes for Java 21
./gradlew -Pcoverage jacocoTestReport

# rustbridge-ffm's classes for Java 22 and later (see Two JDKs)
./gradlew -Pcoverage :rustbridge-ffm:jacocoTestJava25Report
```

The reports are in each module's `build/reports/jacoco/<task>/html/index.html`, where `<task>` is
`test` or `jacocoTestJava25Report`. Each module's report counts only its own tests, so code in
`rustbridge-core` that only the `rustbridge-ffm` tests reach shows as missed. No coverage
threshold is enforced.

## Best Practices

1. **Test names as specifications**: a test name should read like a sentence describing behavior
2. **One outcome per test**: each test checks one logical result
3. **Independent tests**: load and close a plugin in each test; don't rely on test order
4. **Both source sets**: change `src/main/java` and `src/main/java22` together, and run `check`
5. **No sleeps as synchronisation**: use latches, and timeouts on every wait
