# Plugin Lifecycle Best Practices

This guide covers best practices for managing the rustbridge plugin lifecycle, including initialization, operation, shutdown, and reload patterns.

## Table of Contents

1. [Lifecycle Overview](#lifecycle-overview)
2. [Lifecycle States](#lifecycle-states)
3. [Plugin Initialization](#plugin-initialization)
4. [Plugin Operation](#plugin-operation)
5. [Plugin Shutdown](#plugin-shutdown)
6. [Plugin Unloading and Reloading](#plugin-unloading-and-reloading)
7. [Global State Management](#global-state-management)
8. [Resource Cleanup](#resource-cleanup)
9. [Common Patterns](#common-patterns)
10. [Anti-Patterns to Avoid](#anti-patterns-to-avoid)

## Lifecycle Overview

A rustbridge plugin follows an OSGI-inspired lifecycle with six states:

```
Installed → Starting → Active → Stopping → Stopped → Failed
```

**Typical flow:**
1. **Load**: Host loads dynamic library and calls `plugin_init()`
2. **Start**: Framework transitions to Starting, calls `on_start()`
3. **Active**: Plugin ready to handle requests via `handle_request()`
4. **Shutdown**: Host calls `plugin_shutdown()`, framework calls `on_stop()`
5. **Stopped**: Plugin cleaned up, resources released

### Visual Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Installed: plugin_init()
    Installed --> Starting: Transition
    Starting --> Active: on_start() succeeds
    Starting --> Failed: on_start() fails
    Active --> Stopping: plugin_shutdown()
    Active --> Failed: a request panics
    Stopping --> Stopped: on_stop() succeeds or times out
    Stopping --> Failed: on_stop() fails
    Stopped --> [*]
    Failed --> [*]
```

## Lifecycle States

### 0: Installed
**Description**: Plugin loaded but not yet started.

**What happens:**
- Dynamic library loaded into memory
- `plugin_init()` called with configuration
- Plugin instance created
- Async runtime started
- Log callback registered (if provided)

**Valid operations:**
- None - plugin cannot handle requests yet

**Transitions to:**
- Starting (automatic)

### 1: Starting
**Description**: Plugin is starting up.

**What happens:**
- Framework calls `Plugin::on_start()`
- Plugin initializes resources (database connections, caches, etc.)
- Plugin performs any necessary startup validation

**Valid operations:**
- None - plugin cannot handle requests yet

**Transitions to:**
- Active (if `on_start()` succeeds)
- Failed (if `on_start()` fails)

### 2: Active
**Description**: Plugin is ready and handling requests.

**What happens:**
- Framework calls `Plugin::handle_request()` for each incoming request
- Requests are processed concurrently (within concurrency limits)
- Plugin maintains state and serves requests

**Valid operations:**
- `plugin_call()` - Handle requests
- `plugin_set_log_level()` - Change log level dynamically
- `plugin_get_state()` - Query current state
- `plugin_get_rejected_count()` - Get rejected request count

**Transitions to:**
- Stopping (when `plugin_shutdown()` is called)
- Failed (if a request panics)

### 3: Stopping
**Description**: Plugin is shutting down.

**What happens:**
- New requests are rejected
- Framework calls `Plugin::on_stop()`, for up to `shutdown_timeout_ms`
- Plugin releases resources
- `plugin_shutdown` waits up to `shutdown_timeout_ms` more for requests in progress on other
  threads, including requests to other instances of the same library. They are not cancelled.
- Async runtime shuts down, and its threads are joined
- Log callbacks still running are waited for, up to 5 seconds

`plugin_shutdown` therefore returns within about twice `shutdown_timeout_ms` plus 5 seconds,
unless `on_stop` blocks without awaiting or a runtime thread never returns. A log callback must not wait for the thread that is closing
the plugin, or the close never returns. See [`plugin_shutdown`](./FFI.md#plugin_shutdown).

**Valid operations:**
- None - new requests rejected

**Transitions to:**
- Stopped (if `on_stop()` succeeds, or does not finish within the timeout)
- Failed (if `on_stop()` returns an error or panics)

### 4: Stopped
**Description**: Plugin has shut down cleanly.

**What happens:**
- All resources released
- Handle removed from registry
- Memory freed

**Transitions to:**
- None (terminal state)

### 5: Failed
**Description**: Plugin encountered an error and is unusable.

**What happens:**
- Logged error with details
- New requests are rejected
- Plugin cannot be recovered. The host can only close it, and load it again
- After a panic in a request, closing the plugin does not call `on_stop()`. The plugin is only
  dropped. See [When on_stop() Is Not Called](#when-on_stop-is-not-called)

**Transitions to:**
- None (terminal state)

## Plugin Initialization

### Implementing on_start()

The `on_start()` method is where you initialize resources:

```rust
use async_trait::async_trait;
use rustbridge::{Plugin, PluginContext, PluginResult};
use sqlx::PgPool;
use std::sync::Arc;
use parking_lot::RwLock;

pub struct MyPlugin {
    db_pool: Arc<RwLock<Option<PgPool>>>,
    cache: Arc<RwLock<HashMap<String, String>>>,
}

#[async_trait]
impl Plugin for MyPlugin {
    async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
        tracing::info!("Starting plugin...");

        // Get database URL from config
        let db_url: String = ctx.config()
            .get("database_url")
            .ok_or_else(|| PluginError::ConfigError(
                "Missing required config: database_url".to_string()
            ))?;

        // Connect to database
        let pool = PgPool::connect(&db_url)
            .await
            .map_err(|e| PluginError::InitializationFailed(
                format!("Failed to connect to database: {}", e)
            ))?;

        // Store in plugin state
        *self.db_pool.write() = Some(pool);

        // Initialize cache
        *self.cache.write() = HashMap::new();

        tracing::info!("Plugin started successfully");
        Ok(())
    }

    // ... other trait methods
}
```

**Best practices:**
- ✅ Use `ctx.config()` to access configuration
- ✅ Return `PluginError::InitializationFailed` if startup fails
- ✅ Log startup progress
- ✅ Store resources in plugin state (not globals)
- ✅ Keep initialization fast (< 5 seconds if possible)
- ❌ Don't panic - return errors instead
- ❌ Don't block indefinitely - set timeouts

### Accessing Configuration

```rust
use serde::Deserialize;

#[derive(Deserialize)]
struct DatabaseConfig {
    url: String,
    max_connections: u32,
    timeout_seconds: u64,
}

async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
    // Get typed configuration
    let db_config: DatabaseConfig = ctx.config()
        .get("database")
        .ok_or_else(|| PluginError::ConfigError(
            "Missing database configuration".to_string()
        ))?;

    // Use configuration...
    tracing::info!("Connecting to database: {}", db_config.url);

    Ok(())
}
```

## Plugin Operation

### Handling Requests

```rust
async fn handle_request(
    &self,
    _ctx: &PluginContext,
    type_tag: &str,
    payload: &[u8],
) -> PluginResult<Vec<u8>> {
    tracing::debug!("Handling request: {}", type_tag);

    match type_tag {
        "user.get" => {
            let req: GetUserRequest = serde_json::from_slice(payload)?;

            // Access shared state safely
            let pool = self.db_pool.read()
                .as_ref()
                .ok_or_else(|| PluginError::InvalidState {
                    expected: "Active with database".to_string(),
                    actual: "No database connection".to_string(),
                })?
                .clone();

            // Perform database query
            let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
                .bind(req.user_id)
                .fetch_one(&pool)
                .await
                .map_err(|e| PluginError::HandlerError(e.to_string()))?;

            // Return response
            let response = GetUserResponse {
                user_id: user.id,
                username: user.username,
                email: user.email,
            };

            Ok(serde_json::to_vec(&response)?)
        }
        _ => Err(PluginError::UnknownMessageType(type_tag.to_string())),
    }
}
```

**Best practices:**
- ✅ Use `Arc<RwLock<T>>` for shared state
- ✅ Acquire locks for minimal duration
- ✅ Release locks before async operations
- ✅ Log errors with context
- ✅ Return specific error types
- ❌ Don't hold locks across `.await` points
- ❌ Don't panic on invalid input

## Plugin Shutdown

### Implementing on_stop()

The `on_stop()` method is where you clean up resources:

```rust
async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
    tracing::info!("Stopping plugin...");

    // Close database connection
    if let Some(pool) = self.db_pool.write().take() {
        pool.close().await;
        tracing::info!("Database connection closed");
    }

    // Clear cache
    self.cache.write().clear();
    tracing::info!("Cache cleared");

    // Reset any global state (if using globals)
    if let Some(manager) = MANAGER.get() {
        *manager.write() = Manager::new();
    }

    tracing::info!("Plugin stopped successfully");
    Ok(())
}
```

**Best practices:**
- ✅ Close all connections (database, HTTP, etc.)
- ✅ Clear caches and temporary data
- ✅ Reset global state (if any)
- ✅ Use `Option::take()` to move resources out of locks
- ✅ Log shutdown progress
- ✅ Keep shutdown fast (< 5 seconds)
- ✅ Put cleanup that must also happen after a panic in `Drop` ([why](#when-on_stop-is-not-called))
- ❌ Don't panic during shutdown
- ❌ Don't leave resources open

### Shutdown Timeout

The default shutdown timeout is 5 seconds (configurable via `PluginConfig.shutdown_timeout_ms`):

```java
PluginConfig config = PluginConfig.defaults()
    .shutdownTimeoutMs(10_000);  // 10 seconds
```

If `on_stop()` doesn't complete within the timeout:
- It is cancelled at its next `.await`, and the plugin transitions to Stopped; `plugin_shutdown`
  still returns true. The timeout cannot interrupt code that blocks without awaiting.
- Resources it had not released yet may not be cleaned up
- Warning is logged

If `on_stop()` returns an error or panics, the plugin transitions to Failed and `plugin_shutdown`
returns false.

**Make sure your cleanup logic completes quickly.**

### When on_stop() Is Not Called

A panic can leave the plugin's state half-updated, so rustbridge does not run `on_stop()` after
one. It always drops the plugin, so its `Drop` runs, and that of its fields:

| What happened | `on_stop()` | `Drop` |
|---------------|-------------|--------|
| The plugin was closed normally | Called | Runs |
| A request panicked (JSON or binary), and the plugin was closed later | **Not called** | Runs |
| `on_start()` returned an error or panicked | **Not called** | Runs |
| `on_stop()` returned an error, panicked or timed out | Called, but may not have finished | Runs |

Most Rust types release what they hold when they are dropped, such as files, sockets and
`std::io::BufWriter`, and Tokio tasks end at their next `.await` when the plugin's runtime stops.
Those need nothing more. That is not enough for threads that you start yourself, external locks and
global state, so release them in `Drop`. Nor is it for Tokio's buffered writers, which do not flush
when they are dropped: flush them in the request that writes.

This plugin stops its own thread:

```rust
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

#[derive(Default)]
pub struct MyPlugin {
    /// Tells the worker to return
    stopping: Arc<AtomicBool>,
    /// Started in on_start
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for MyPlugin {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // The panic may have poisoned the lock
        let worker = self.worker.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(worker) = worker.take() {
            let _ = worker.join();
        }
    }
}
```

Keep in mind that `Drop`:
- Cannot `.await`. Cleanup that has to, such as closing a connection pool, belongs in `on_stop()`.
- Has no timeout. `shutdown_timeout_ms` does not apply to it, so it must not wait for long.
- Also runs after `on_stop()`. If both release the same thing, use `Option::take()` so that it is
  released once.
- May see the state that the panic left behind. Release resources, but don't save data that could be
  half-updated.

A thread that is not stopped keeps running after the plugin is closed. Where closing the plugin
unloads the library, that can crash the host: on Windows, and on Linux and FreeBSD with a plugin
that does not [keep its library loaded](#keeping-the-library-loaded).

Closing a plugin after a panic succeeds: `plugin_shutdown` returns true. A host that needs to know
that `on_stop()` will be skipped can check for the Failed state before it closes the plugin.

### Closing a Plugin from Its Own Callbacks

Log callbacks can run on the plugin's own worker threads. A plugin cannot be shut down from one
of them: stopping its runtime waits for those threads, and the host would then unload the library
under the thread that is still running the callback. `plugin_shutdown` refuses on such a thread
and returns false, and the plugin keeps running. Every host package then leaves the library
loaded, refuses further calls, and reports it: Java/Kotlin and C# log a warning, Go's `Close`
returns an error, the Rust consumer's `shutdown` returns an error, and Python's `shutdown` returns
`False`. The host's state query reports Stopped from then on, because calls are refused.

Nothing was torn down, so closing the plugin again from a thread that is not the plugin's (Java/Kotlin
`close`, C# `Dispose`, Go `Close`, Python `shutdown`, or the Rust consumer's `shutdown` or drop) stops
it and unloads the library as usual. Python also tries again at interpreter exit. Until then, the
plugin and its library stay in memory.

Closing from a log callback that runs on the thread making a call (JSON handlers run on the
calling thread) does shut the plugin down. The call can be to another plugin loaded from the same
file, because these [share the log callback](./ARCHITECTURE.md#plugin-reload-and-multiple-instances).
The callback is still running when the close ends, so Java/Kotlin, C# and Go leave the library
loaded and log a warning. Go first waits 5 seconds for calls in progress, which include the one
making that callback.

To close a plugin in response to a log message, signal another thread to do it instead.

## Plugin Unloading and Reloading

> **Not recommended.** Load a plugin once, keep it for the lifetime of the process, and close it when the process shuts down. If you need a different plugin version, restart the process. Closing a plugin is always supported, but do not rely on it to unload the library: that can leak memory and file descriptors, and on Linux it can crash the host. See [Known Issues](#known-issues).

### Overview

It is possible to unload and reload plugins dynamically at runtime. Nothing in rustbridge intentionally prevents or prohibits this -- you can shut down a plugin, drop the handle (which asks the operating system to unload the library; Python does so only on Windows), and load a fresh instance in the same process.

However, **in practice this is generally not worth the risk or effort.** Dynamic unloading of shared libraries is an inherently fragile operation across all platforms and languages. Plugin developers must be mindful of issues that can occur when a library is unloaded:

- **Global state left behind** -- static variables, thread-local storage, or registered callbacks from the unloaded library may leave dangling pointers.
- **Background threads** -- if the plugin spawned threads that outlive the library, the process will crash when those threads return to code that has been unmapped.
- **Third-party library state** -- dependencies used by the plugin may register global handlers (signal handlers, allocators, atexit callbacks) that cannot be reversed.
- **OS-level caching** -- some dynamic linker implementations do not truly unload a library even when the last handle is closed, making reload of an updated binary unpredictable. In our tests, macOS always kept every copy of a plugin library loaded until the process exited, Linux usually did, and Windows unloaded it every time: see [Loading a Bundle Repeatedly](#loading-a-bundle-repeatedly).

**Recommendation:** Load a plugin and restart the process when a new version is needed. If you do pursue dynamic reload, test it thoroughly in your specific environment.

### What Reload Means

1. Shut down the running plugin (`plugin_shutdown()`)
2. Drop the plugin handle (the operating system may unload the library, or keep it loaded)
3. Load the plugin again (`plugin_init()`)
4. Start it again

### Framework Guarantees

rustbridge itself cleans up all framework-managed state during shutdown:

- The plugin handle is removed from the global handle manager
- FFI log callbacks are deregistered
- Binary message handlers are cleared once the last plugin instance is gone (process-global, shared by all instances)
- The tracing subscriber's reload handle persists (process-global, safe)

⚠️ **Known limitations:**
- Log level persists across reloads (global state)
- Logging infrastructure is shared if multiple plugins are loaded
- Tracing subscriber is initialized once per process

These guarantees apply to the **framework's** state. The framework cannot protect against global state introduced by the **plugin itself** or its dependencies -- that is the plugin developer's responsibility.

### Loading a Bundle Repeatedly

**Load each plugin once and keep it open for as long as the process needs it.** One instance serves calls from many threads. Avoid loading and closing plugins repeatedly, for example once per request or job: closing a plugin stops it, but does not give back everything it used. What remains is freed only when the process exits. If you need a fresh plugin each time, load it in a separate process (the Erlang package runs every plugin that way).

#### What Stays Behind

In Rust, Java/Kotlin, C#, Python and Go, each load from a bundle extracts the library to a new path. The operating system treats each path as a different library, with its own global state. Loading and closing the example plugin on macOS (Apple silicon) left this behind each time:

| Left behind by each load | Rust | Java | C# | Python | Go | Erlang |
|--------------------------|------|------|----|--------|----|--------|
| Heap memory | 58 KB | 55 KB | 55 KB | 58 KB | 58 KB | - |
| File descriptors | 2 | 2 | 2 | 2 | 2 | - |
| Thread-local storage keys | 1 | 1 | 1 | 1 | 1 | - |
| Loaded copies of the library | 1 | 1 | 1 | 1 | 1 | - |
| Extracted copies on disk | - | 1, until exit | 1, until exit | 1, until exit | - | - |

On macOS the thread-local storage key is the dynamic linker's: dyld creates one for each library with thread-local variables that it loads, whichever host loads it. It was counted with the Rust host.

With the Rust host on other systems, each load left behind:

| Left behind by each load | Linux (x86-64, ARM64) | FreeBSD (x86-64) | Windows (x86-64) |
|--------------------------|-----------------------|------------------|------------------|
| Heap memory | 72-78 KB | 56 KB | 41 KB |
| File descriptors (handles on Windows) | 2 | 2 | 0 |
| Thread-local storage keys | 1 | 1 | 0 |
| Loaded copies of the library | 1 | 0 | 0 |

Windows unloads the library when the plugin is closed, and with it the copy, its handles and its thread-local storage. Only the memory of its globals is lost (see [Known Issues](#known-issues)). On Windows, Java, C# and Python left 41-46 KB each time, and nothing else. The hosts other than Rust have not been measured on Linux and FreeBSD.

The FreeBSD figures are from before plugins kept their library loaded. A plugin built with a rustbridge version later than 3.1.0 [keeps each copy loaded](#keeping-the-library-loaded) on FreeBSD, as on Linux; that has not been measured.

File descriptors run out first. With a limit of 256 (see `ulimit -n`), the 125th load in Python failed with `plugin_init returned null handle`, which does not name the cause. Java, C# and Go raise the limit themselves, so they fail later. On macOS, with the limit raised, the Rust host aborted on the 510th load, when dyld ran out of TLS keys; hosts that raise the limit themselves can expect the same. On Linux, with a limit of 1024, the 494th load in Rust failed with `null handle returned from plugin`. On Windows, only memory grows.

#### Known Issues

Most of this comes from outside rustbridge:

| What happens | Seen on | Where it comes from | Reference |
|--------------|---------|---------------------|-----------|
| **The host crashes** (segmentation fault) when a thread that called the plugin exits after the library was unloaded | Linux (glibc) | Rust's standard library creates a thread-local storage (TLS) key and never deletes it. When the thread exits, glibc calls the key's destructor, which is no longer in memory | [rust-lang/rust#91979](https://github.com/rust-lang/rust/issues/91979) (open) |
| **The host can crash** on Ctrl+C, or another console event, after a plugin that waited for one with `tokio::signal` was unloaded | Windows (found in Tokio 1.55's code, not tested) | Tokio registers a console control handler the first time it is used, and never removes it | [`signal/windows/sys.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.55.0/tokio/src/signal/windows/sys.rs) |
| **The host aborts** with `out of TLS keys`, on the 256th load on FreeBSD and after about 1,020 on Linux | Linux, FreeBSD | The same key: each loaded copy uses one until the process exits | As above, and [rust-lang/rust#134820](https://github.com/rust-lang/rust/issues/134820) (open), where Rust's maintainers advise against `dlclose` |
| **The host aborts** in `_tlv_bootstrap_error` after about 510 loads, when the newest copy first uses a thread-local variable | macOS | dyld creates a TLS key for each library with thread-local variables that it loads, and keeps it with the library until the process exits. A process has 512, and the system uses some | Seen in our tests: `dyld::ThreadLocalVariables::setUpImage` creates the key during `dlopen` |
| Two sockets, and 11 KB (macOS, FreeBSD) or 21 KB (Linux) of memory, are left behind | macOS, Linux, FreeBSD | Tokio sets up Unix signal handling with its I/O driver if its `signal` or `process` feature is compiled in, and keeps it in a global | [tokio-rs/tokio#3550](https://github.com/tokio-rs/tokio/issues/3550) (closed: constant global state is considered harmless) |
| About 40 KB more memory is left behind | macOS, Linux, FreeBSD, Windows | Rust does not drop global (`static`) variables, not even when a library is unloaded. The largest are `tracing-subscriber`'s registry of log spans (32 KB) and `rustbridge-ffi`'s table of plugin handles (8 KB) | By design |
| The library stays loaded after the plugin is closed | macOS, Linux | macOS never unloads a library that has thread-local variables, used or not; Rust's standard library, Tokio and rustbridge all have them. glibc keeps a library whose thread-local variables still have destructors to run | [glibc's design notes](https://sourceware.org/glibc/wiki/Destructor%20support%20for%20thread_local%20variables) |

A plugin that [keeps its library loaded](#keeping-the-library-loaded) does not crash. Without that, the example plugin did not crash in our tests either, but it did after its binary handler was changed to call `std::thread::current()`: binary handlers run on the host's calling thread, and that call uses the TLS key without making glibc keep the library loaded. It crashed Rust, Java, C# and Go hosts; Python does not unload libraries on Linux. Your plugin's dependencies may do the same.

This crash does not happen on macOS, which never unloads the library. Nor does it on Windows. Up to Rust 1.97, the standard library runs thread-exit destructors from code in the library itself, and from 1.98 it removes its callback for them when the library is unloaded. In our tests, the example plugin did not crash on Windows when built with any Rust version from 1.95 to 1.100, nor with its binary handler changed to call `std::thread::current()`.

Globals in your plugin and its dependencies add to the memory. None of it grows with the number of calls: calls, failed calls and log messages leave nothing behind.

#### If You Cannot Avoid It

Extract the library once and load that file each time, instead of the bundle. Where the library stays loaded, the loads then share one loaded copy and its globals, and nothing more is left behind by each load:

| Host | Extract once | Then, for each load |
|------|--------------|---------------------|
| Rust | - | `NativePluginLoader::load_bundle_to_dir(bundle, dir, ...)` with the same `dir` |
| Java/Kotlin | `bundleLoader.extractLibrary()` | `FfmPluginLoader.load(path, config, logCallback)` |
| C# | `bundleLoader.ExtractLibrary()` | `NativePluginLoader.Load(path, config, logCallback)` |
| Python | `bundle_loader.extract_library_to_temp(bundle)` | `NativePluginLoader.load_with_config(path, config, log_callback)` |
| Go | `bundleLoader.ExtractLibraryToTemp(bundle)`; delete its directory yourself | `rustbridge.Load(path, options...)` |

This has two limits:

- **It helps only where the library stays loaded.** It does on macOS, and on Linux and FreeBSD with a plugin that [keeps its library loaded](#keeping-the-library-loaded). Windows unloads it when the last plugin loaded from it is closed: each load then creates the globals again and the old ones are lost, about 41 KB for the example plugin. To prevent that, [keep it loaded from the host](#on-windows).
- **Plugins loaded from the same file share the library's global state**, including the log callback and log level, if they are open at the same time. Plugins loaded from a bundle separately do not. See [Multiple Plugin Instances](./ARCHITECTURE.md#plugin-reload-and-multiple-instances).

#### Keeping the Library Loaded

On Linux (glibc) and FreeBSD, a plugin built with a rustbridge version later than 3.1.0 keeps its own library loaded: `plugin_init` asks the operating system never to unload it. There is nothing to set up, and it works with every host.

With rustbridge 3.1.0 or earlier, rebuild the plugin with a later version (`cargo update -p rustbridge`), or link it so that it is never unloaded by adding this `build.rs` next to its `Cargo.toml`:

```rust
fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(os.as_str(), "linux" | "freebsd") {
        println!("cargo::rustc-link-arg-cdylib=-Wl,-z,nodelete");
    }
}
```

`readelf -d` on the library then shows `NODELETE`. Either way, closing the plugin still stops it. In our tests both prevented the crash on Linux, and loading the same file repeatedly on FreeBSD left nothing behind.

It does not help with loading a *bundle* repeatedly: each load still extracts and keeps a new copy, about 1 MB of memory for the example plugin. macOS keeps the library loaded without it.

##### On Windows

Plugins do not keep their library loaded on Windows: unloading it did not crash in our tests (see [Known Issues](#known-issues)), and keeping it would cost more. Each load from a bundle would keep a whole copy in memory, and the host could not delete the extracted file, because a loaded library cannot be deleted.

A host that loads the same file repeatedly can keep it loaded itself. Either keep one plugin loaded from that file open, which [shares its global state](#if-you-cannot-avoid-it) with the others, or load the library once more and never unload it:

| Host | Keep the library loaded |
|------|-------------------------|
| Rust | `std::mem::forget(unsafe { libloading::Library::new(&path) }?)` |
| Java/Kotlin | `System.load(path.toString())` |
| C# | `NativeLibrary.Load(path)`, without `NativeLibrary.Free` |
| Python | `ctypes.CDLL(str(path))`: ctypes never unloads a library |

In our tests, each load of the same file then left nothing behind, in each of these hosts. The file cannot be deleted until the process exits, so the Java/Kotlin, C# and Python loaders leave behind the temporary directory they extracted it to. Extract it to a directory of your own instead, with `extractLibrary(dir)`, `ExtractLibrary(dir)` or `extract_library(bundle, dir)`.

### Example: Unload and Reload (Rust)

The `bundle_variant_tests.rs` integration test demonstrates unloading one variant and loading another:

```rust
// Load release variant, use it, shut down and drop
let plugin = NativePluginLoader::load_bundle_variant_with_config(
    bundle_path, "release", &config, None, SignatureCheck::Skip,
)?;
let response: IdentifyResponse = plugin.call_typed("identify", &IdentifyRequest {})?;
assert_eq!(response.variant, "release");
plugin.shutdown()?;
drop(plugin);

// Load debug variant from the same bundle
let plugin = NativePluginLoader::load_bundle_variant_with_config(
    bundle_path, "debug", &config, None, SignatureCheck::Skip,
)?;
let response: IdentifyResponse = plugin.call_typed("identify", &IdentifyRequest {})?;
assert_eq!(response.variant, "debug");
plugin.shutdown()?;
```

See [`crates/rustbridge-consumer/tests/bundle_variant_tests.rs`](../crates/rustbridge-consumer/tests/bundle_variant_tests.rs) for the full test, including parallel loading and log callback verification.

### Example: Reload Cycle (Java)

```java
// First load
try (Plugin plugin = FfmPluginLoader.load("libmyplugin.so")) {
    plugin.call("operation", request);
}
// Clean shutdown happens automatically (try-with-resources)

// Reload
try (Plugin plugin2 = FfmPluginLoader.load("libmyplugin.so")) {
    plugin2.call("operation", request);
}
```

### Guidelines for Plugin Developers

If you intend to support dynamic reload in your plugin:

1. **Keep the library loaded.** See [Keeping the Library Loaded](#keeping-the-library-loaded).
2. **Avoid non-resettable global state.** Use plugin-scoped fields (`self.cache`, `self.pool`) instead of `static` variables. See [Global State Management](#global-state-management) below.
3. **Cancel all background work in `on_stop`.** Abort spawned tasks and join threads before returning. Join threads in `Drop` instead if they must also stop [after a panic](#when-on_stop-is-not-called).
4. **Close all resources in `on_stop`.** Database pools, file handles, HTTP clients -- take ownership and drop them.
5. **Test reload cycles.** Load, call, shutdown, drop, then load again and verify the plugin works correctly.
6. **Document whether your plugin supports reload.** Not all plugins need to.

## Global State Management

### When to Use Global State

**Prefer plugin-scoped state:**
```rust
pub struct MyPlugin {
    // Stored in plugin instance - automatically cleaned up
    cache: Arc<RwLock<HashMap<String, Data>>>,
}
```

**Use globals only when necessary:**
- Shared caches across multiple plugin instances
- Process-wide resources (but consider per-plugin instead)
- Integration with third-party libraries requiring globals

### Safe Global State Patterns

If you must use global state, make it resettable:

```rust
use parking_lot::RwLock;
use std::sync::OnceLock;

static MANAGER: OnceLock<RwLock<Manager>> = OnceLock::new();

impl Plugin for MyPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        // Initialize global on first use
        let manager = MANAGER.get_or_init(|| RwLock::new(Manager::new()));

        // Reset to default state
        *manager.write() = Manager::new();

        Ok(())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        // Reset global state on shutdown
        if let Some(manager) = MANAGER.get() {
            *manager.write() = Manager::new();
        }

        Ok(())
    }
}
```

### Global State in rustbridge

The framework uses these globals (you don't need to manage them):

1. **HANDLE_MANAGER** - Stores active plugin handles (managed by framework)
2. **CALLBACK_MANAGER** - Manages FFI log callbacks (managed by framework)
3. **BINARY_HANDLERS** - Binary handlers shared by all plugin instances (cleared when the last instance is gone)
4. **FILTER** - Tracing subscriber level filter (persists across reloads)

## Resource Cleanup

### Database Connections

```rust
use sqlx::PgPool;
use parking_lot::RwLock;
use std::sync::Arc;

pub struct MyPlugin {
    db_pool: Arc<RwLock<Option<PgPool>>>,
}

impl Plugin for MyPlugin {
    async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
        let pool = PgPool::connect(&db_url).await?;
        *self.db_pool.write() = Some(pool);
        Ok(())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        // Take ownership and close
        if let Some(pool) = self.db_pool.write().take() {
            pool.close().await;
        }
        Ok(())
    }
}
```

### HTTP Clients

```rust
use reqwest::Client;

pub struct MyPlugin {
    http_client: Arc<RwLock<Option<Client>>>,
}

impl Plugin for MyPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| PluginError::InitializationFailed(e.to_string()))?;

        *self.http_client.write() = Some(client);
        Ok(())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        // Client has no explicit close - just drop it
        *self.http_client.write() = None;
        Ok(())
    }
}
```

### File Handles

```rust
use tokio::fs::File;

async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
    // Take and drop file handle
    if let Some(file) = self.log_file.write().take() {
        drop(file);  // Explicitly close
    }

    Ok(())
}
```

### Timers and Background Tasks

```rust
use tokio::task::JoinHandle;

pub struct MyPlugin {
    background_task: Arc<RwLock<Option<JoinHandle<()>>>>,
}

impl Plugin for MyPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        let handle = tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                // Periodic work...
            }
        });

        *self.background_task.write() = Some(handle);
        Ok(())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        // Cancel background task
        if let Some(handle) = self.background_task.write().take() {
            handle.abort();
            // Optionally wait for it to finish
            let _ = handle.await;
        }

        Ok(())
    }
}
```

## Common Patterns

### Pattern 1: Lazy Initialization

Initialize resources on first use rather than in `on_start()`:

```rust
pub struct MyPlugin {
    cache: Arc<RwLock<HashMap<String, Data>>>,
}

impl Plugin for MyPlugin {
    async fn handle_request(...) -> PluginResult<Vec<u8>> {
        // Initialize on first use
        let mut cache = self.cache.write();
        if cache.is_empty() {
            *cache = load_initial_cache()?;
        }

        // Use cache...
    }
}
```

**When to use:**
- Expensive initialization that may not be needed
- Resources that depend on runtime conditions

### Pattern 2: Configuration Validation

Validate configuration in `on_start()` to fail fast:

```rust
async fn on_start(&self, ctx: &PluginContext) -> PluginResult<()> {
    // Validate required fields
    let api_key: String = ctx.config()
        .get("api_key")
        .ok_or_else(|| PluginError::ConfigError(
            "Missing required field: api_key".to_string()
        ))?;

    if api_key.is_empty() {
        return Err(PluginError::ConfigError(
            "api_key cannot be empty".to_string()
        ));
    }

    // Validate URL format
    let api_url: String = ctx.config().get("api_url").unwrap_or_default();
    if !api_url.starts_with("http://") && !api_url.starts_with("https://") {
        return Err(PluginError::ConfigError(
            "api_url must start with http:// or https://".to_string()
        ));
    }

    Ok(())
}
```

### Pattern 3: Health Checks

Provide a health check endpoint:

```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    match type_tag {
        "health" => {
            let healthy = self.check_health().await;

            let response = HealthResponse {
                status: if healthy { "healthy" } else { "unhealthy" },
                timestamp: SystemTime::now(),
            };

            Ok(serde_json::to_vec(&response)?)
        }
        // ... other handlers
    }
}

async fn check_health(&self) -> bool {
    // Check database connection
    if let Some(pool) = self.db_pool.read().as_ref() {
        if pool.is_closed() {
            return false;
        }
    }

    // Check other resources...

    true
}
```

### Pattern 4: Graceful Degradation

Continue operating with reduced functionality if optional resources fail:

```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    match type_tag {
        "get_user" => {
            // Try cache first
            if let Some(cached) = self.cache.read().get(&user_id) {
                return Ok(serde_json::to_vec(cached)?);
            }

            // Fall back to database
            if let Some(pool) = self.db_pool.read().as_ref() {
                let user = fetch_from_db(pool, user_id).await?;
                return Ok(serde_json::to_vec(&user)?);
            }

            // Database unavailable - return error
            Err(PluginError::HandlerError(
                "Database unavailable".to_string()
            ))
        }
    }
}
```

## Anti-Patterns to Avoid

### ❌ Holding Locks Across Await Points

**BAD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let cache = self.cache.write();  // Lock acquired

    let data = fetch_from_network().await;  // ❌ Holding lock while awaiting!

    cache.insert(key, data);
    Ok(serialize(data)?)
}
```

**GOOD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let data = fetch_from_network().await;  // No lock held

    {
        let mut cache = self.cache.write();  // Lock acquired
        cache.insert(key, data.clone());
    }  // Lock released

    Ok(serialize(data)?)
}
```

### ❌ Non-Resettable Global State

**BAD:**
```rust
static mut COUNTER: AtomicUsize = AtomicUsize::new(0);

// This persists across reloads!
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let count = unsafe { COUNTER.fetch_add(1, Ordering::SeqCst) };
    // ...
}
```

**GOOD:**
```rust
pub struct MyPlugin {
    counter: Arc<AtomicUsize>,  // Plugin-scoped
}

async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let count = self.counter.fetch_add(1, Ordering::SeqCst);
    // Automatically reset on plugin reload
}
```

### ❌ Panicking in Production Code

**BAD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let req: MyRequest = serde_json::from_slice(payload)
        .unwrap();  // ❌ Panics on invalid JSON!
    // ...
}
```

**GOOD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    let req: MyRequest = serde_json::from_slice(payload)?;  // ✅ Returns error
    // ...
}
```

### ❌ Ignoring Shutdown Errors

**BAD:**
```rust
async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
    let _ = self.cleanup().await;  // ❌ Silently ignores errors
    Ok(())
}
```

**GOOD:**
```rust
async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
    self.cleanup().await
        .map_err(|e| {
            tracing::error!("Cleanup failed: {}", e);
            PluginError::ShutdownFailed(e.to_string())
        })?;

    Ok(())
}
```

### ❌ Blocking in Async Code

**BAD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    // ❌ Blocking the tokio runtime!
    std::thread::sleep(Duration::from_secs(5));
    Ok(vec![])
}
```

**GOOD:**
```rust
async fn handle_request(...) -> PluginResult<Vec<u8>> {
    // ✅ Async sleep doesn't block runtime
    tokio::time::sleep(Duration::from_secs(5)).await;
    Ok(vec![])
}
```

## Summary

**Key Takeaways:**

1. **Lifecycle States**: Understand the six states and valid transitions
2. **Initialization**: Use `on_start()` for resource setup, validate config, fail fast
3. **Operation**: Handle requests safely, use locks correctly, log errors
4. **Shutdown**: Clean up resources in `on_stop()`, reset global state. After a panic, only `Drop` runs
5. **Reload**: Not recommended. If you need it, keep the library loaded and test reload cycles
6. **Global State**: Prefer plugin-scoped state, make globals resettable
7. **Resource Cleanup**: Close connections, cancel tasks, free resources
8. **Patterns**: Use health checks, graceful degradation, configuration validation
9. **Anti-Patterns**: Avoid locks across awaits, panics, blocking, non-resettable globals

**Testing Checklist:**
- ✅ Plugin starts successfully with valid config
- ✅ Plugin fails gracefully with invalid config
- ✅ Plugin handles requests correctly
- ✅ Plugin shuts down cleanly
- ✅ Plugin can be reloaded multiple times, if you support that
- ✅ Resources are fully cleaned up after shutdown
- ✅ No memory leaks across reload cycles, beyond [what every load leaves behind](#loading-a-bundle-repeatedly)

## Related Documentation

- [GETTING_STARTED.md](./GETTING_STARTED.md) - Plugin creation tutorial
- [ERROR_HANDLING.md](./ERROR_HANDLING.md) - Error handling patterns
- [DEBUGGING.md](./DEBUGGING.md) - Debugging techniques
- [SKILLS.md](./SKILLS.md) - Lock safety and best practices
- [ARCHITECTURE.md](./ARCHITECTURE.md) - System architecture
