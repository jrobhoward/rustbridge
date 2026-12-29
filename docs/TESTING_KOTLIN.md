# rustbridge Kotlin Testing Conventions

This document describes the testing conventions for the Kotlin extensions in
`rustbridge-java/rustbridge-kotlin`. The Java FFM implementation they build on, in
`rustbridge-java/rustbridge-ffm`, is covered by [TESTING_JAVA.md](./TESTING_JAVA.md).

> **Note**: This guide follows the [shared testing conventions](./TESTING.md#cross-language-testing-conventions) used across all rustbridge languages, including the triple-underscore naming pattern and Arrange-Act-Assert structure.

## Checks

No ktlint or detekt task is configured. The Kotlin compiler runs with `-Xjsr305=strict`, so the
`@NotNull` and `@Nullable` annotations on the Java API in `rustbridge-core` become non-null and
nullable Kotlin types.

From `rustbridge-java/`, `./gradlew check` runs every module's tests, Kotlin included. Run it
before code is considered ready for review.

## Where Tests Live

```
rustbridge-java/rustbridge-kotlin/src/
├── main/kotlin/io/github/jrobhoward/rustbridge/kotlin/
│   ├── PluginExtensions.kt         typed calls: call, callAs, callSafe, callOrNull, ...
│   ├── CoroutineSupport.kt         suspend calls: callAsync, callAllAsync, ...
│   ├── PluginLoaderExtensions.kt   loadPlugin, withPlugin, lazyPlugin
│   ├── PluginConfigDsl.kt
│   └── PluginResult.kt
└── test/kotlin/io/github/jrobhoward/rustbridge/kotlin/
    ├── PluginExtensionsTest.kt
    ├── CoroutineSupportTest.kt
    ├── TypedCallErrorsTest.kt
    ├── TestPluginLoader.kt         finds the hello-plugin library
    └── ...
```

Each source file has a test class named after it (`PluginExtensions.kt` →
`PluginExtensionsTest.kt`). A class for one concern that cuts across files is named for that
concern, such as `TypedCallErrorsTest`.

## Test Names

Tests follow the shared pattern, with **triple underscores** as separators:

```
subjectUnderTest___condition___expectedResult
```

The subject is the function under test, spelled as in the code (`callAsync`, `withPlugin`). The
condition and the expected result are lowercase words joined by underscores:

```kotlin
@Test
fun callOrNull___failure___returns_null() { ... }

@Test
fun withPlugin___returns_block_result___result_accessible() { ... }
```

Where a phrase reads better with spaces, use a backticked name, keeping the separators:

```kotlin
@Test
fun `call___null response for a nullable type___returns null`() { ... }
```

## Test Body Structure

Tests follow the **Arrange-Act-Assert** pattern, separated by single blank lines, without
`// Arrange`, `// Act` or `// Assert` comments:

```kotlin
@Test
fun `call___generic type___keeps the element type`() {
    val plugin = FixedPlugin("""[{"message": "hi"}]""")

    val response = plugin.callAs<List<Response>>("tag", "{}")

    assertEquals(listOf(Response("hi")), response)
}
```

Tests may use `!!`: a failure then stops the test with a clear exception.

## Assertions

Use JUnit Jupiter's assertions (`org.junit.jupiter.api.Assertions.*`), and its Kotlin
`assertThrows<T>` (`org.junit.jupiter.api.assertThrows`), which returns the exception so that
its message can be checked. The `kotlin.test` library is not a dependency.

```kotlin
val error = assertThrows<RuntimeException> { plugin.callAs<Response>("tag", "{}") }

assertEquals("Failed to deserialize response", error.message)
```

Prefer specific assertions (`assertEquals` with the expected value) over `assertTrue` on a
condition, and give `assertTrue`/`assertFalse` a message.

## Tests Without the Native Library

To test the extensions' own logic, such as how a typed call decodes a response, implement
`Plugin` with a small fake rather than loading a library. The build has no mocking library.

```kotlin
/** A plugin that answers every call with the same JSON. */
private class FixedPlugin(private val response: String) : Plugin {
    override fun getState() = LifecycleState.ACTIVE
    override fun call(typeTag: String, request: String) = response
    override fun setLogLevel(level: LogLevel) {}
    override fun getRejectedRequestCount() = 0L
    override fun close() {}
}
```

## Tests Against hello-plugin

Most tests call the example plugin, so build it first, from the repository root:

```bash
cargo build -p hello-plugin --release
```

`TestPluginLoader.findHelloPluginLibrary()` looks for it in `target/release`, then
`target/debug`, in the current directory and up to four directories above it, and fails with a
message saying how to build it.

Load a plugin for each test and close it afterwards, so that tests do not depend on each other:

```kotlin
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class CoroutineSupportTest {

    companion object {
        private lateinit var pluginPath: Path

        @JvmStatic
        @BeforeAll
        fun setupPluginPath() {
            pluginPath = TestPluginLoader.findHelloPluginLibrary()
        }
    }

    private lateinit var plugin: Plugin

    @BeforeEach
    fun loadPlugin() {
        plugin = FfmPluginLoader.load(pluginPath, PluginConfig.defaults().workerThreads(4), null)
    }

    @AfterEach
    fun closePlugin() {
        plugin.close()
    }
}
```

A test that needs a plugin only briefly can use `withPlugin`, which closes it when the block
returns. Some classes number their tests with `@Order`; that only orders the output, and each test
must still pass on its own.

## Coroutine Tests

Use `runTest` from `kotlinx-coroutines-test`:

```kotlin
@Test
fun callAsync___concurrent_calls___all_succeed() = runTest {
    val requests = (1..10).map { EchoRequest("concurrent $it") }

    val responses = requests.map { request ->
        async { plugin.callAsync<EchoRequest, EchoResponse>("echo", request) }
    }.awaitAll()

    assertEquals(10, responses.size)
}
```

`callAsync` and the other suspend functions move the blocking plugin call to `Dispatchers.IO`, so
it runs on real threads, outside `runTest`'s virtual time. This matters for timeouts:

- **Don't wrap such a call in `withTimeout` inside `runTest`.** While the test waits for
  `Dispatchers.IO`, `runTest` skips virtual time forward, so the timeout expires at once: a
  `withTimeout(5.seconds)` around a 300 ms call throws `TimeoutCancellationException`.
- To bound a test in real time, pass a timeout to `runTest` itself:
  `runTest(timeout = 30.seconds) { ... }`. Its default is 60 seconds.

## Inline Functions

Most of the API is `inline` with reified type parameters, so it is compiled into the caller's
code. A test calling it compiles it just as a user's project would. Test the type shapes that
reification has to get right (nullable types, generic types such as `List<T>`), as
`TypedCallErrorsTest` does.

An inline function's body may only use public or `@PublishedApi internal` declarations, and
whatever it uses becomes part of what users' code depends on. Keep Jackson out of inline bodies:
they call the `@PublishedApi internal` helpers `toJson` and `fromJson` in `PluginExtensions.kt`,
which keep Jackson inside the library.

## Test Timeouts

Every test has a 60-second limit by default: `rustbridge-kotlin/build.gradle.kts` sets
`junit.jupiter.execution.timeout.default`. Classes that load the plugin also declare
`@Timeout(value = 60, unit = TimeUnit.SECONDS)`, so the limit is visible in the code. Give a test
that should finish much sooner its own `@Timeout`, and a coroutine test `runTest(timeout = ...)`
(see [Coroutine Tests](#coroutine-tests)).

## Running Tests

From `rustbridge-java/`:

```bash
# The Kotlin module's tests
./gradlew :rustbridge-kotlin:test

# One test class
./gradlew :rustbridge-kotlin:test --tests "io.github.jrobhoward.rustbridge.kotlin.CoroutineSupportTest"

# One test (a wildcard also matches backticked names with spaces)
./gradlew :rustbridge-kotlin:test --tests "*CoroutineSupportTest.callAsync___concurrent_calls___all_succeed"

# Every module, including the rustbridge-ffm tests on Java 25
./gradlew check
```

The build adds `--enable-preview` on Java 21 and `--enable-native-access=ALL-UNNAMED` to the
test JVM; nothing needs to be passed by hand.

## Coverage

`./gradlew -Pcoverage :rustbridge-kotlin:jacocoTestReport` measures it with JaCoCo; see
[Coverage](./TESTING_JAVA.md#coverage) in the Java document. The report shows every `inline`
function as missed, even if tests call it, because its code runs from the caller's class. Only the
numbers for the other functions mean anything.

## Best Practices

1. **Test names as specifications**: a test name should read like a sentence describing behavior
2. **One outcome per test**: each test checks one logical result
3. **Independent tests**: load and close a plugin in each test; don't rely on test order
4. **Fakes before the native library**: test the extensions' logic with a fake `Plugin`, and use
   hello-plugin for what needs a real call
5. **Real-time limits**: bound coroutine tests with `runTest(timeout = ...)`, never `withTimeout`
