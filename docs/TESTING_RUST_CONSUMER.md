# Testing Rust Consumer

This document describes testing conventions for the `rustbridge-consumer` crate.

## Running Tests

```bash
# Run all consumer tests
cargo test -p rustbridge-consumer

# Run tests matching a pattern
cargo test -p rustbridge-consumer NativePluginLoader

# Run with verbose output
cargo test -p rustbridge-consumer -- --nocapture
```

## Test Naming Convention

Tests follow the project-wide triple-underscore naming convention:

```
subject___condition___expectedResult
```

Examples:
```rust
#[test]
fn NativePluginLoader___load___nonexistent_library___returns_error() { }

#[test]
fn NativePlugin___call___returns_json_response() { }

#[test]
fn ffi_log_callback___null_pointers___uses_empty_strings() { }
```

## Test Structure

Tests use the Arrange-Act-Assert pattern with blank lines separating sections:

```rust
#[test]
fn NativePluginLoader___load___nonexistent_library___returns_error() {
    // Arrange (implicit - no setup needed)

    let result = NativePluginLoader::load("/nonexistent/library.so");

    assert!(result.is_err());
    let err = result.err().unwrap();
    assert!(matches!(err, ConsumerError::LibraryLoad(_)));
}
```

## Integration Tests

Integration tests require building a plugin first:

```bash
# Build the hello-plugin example
cargo build --release -p hello-plugin

# Run integration tests (these are ignored by default)
cargo test -p rustbridge-consumer -- --ignored
```

## Writing Integration Tests

Integration tests should:
1. Load a real plugin (e.g., `hello-plugin`)
2. Make actual FFI calls
3. Verify the responses

```rust
#[test]
#[ignore = "requires hello-plugin to be built"]
fn integration___hello_plugin___echo_roundtrip() {
    let plugin = NativePluginLoader::load(
        "../../target/release/libhello_plugin.so"
    ).expect("Failed to load plugin");

    let response = plugin.call("echo", r#"{"message":"Hello"}"#).unwrap();

    assert!(response.contains("Hello"));
}
```

## Test Modules

Tests are organized in each module file:

```
src/
├── error.rs              # ConsumerError tests
├── ffi_bindings.rs       # FfiBuffer and RbResponse tests
├── loader.rs             # NativePluginLoader tests
├── log_callback_tests.rs # Log callback slot tests (for log_callback.rs)
├── plugin.rs             # NativePlugin tests
└── lib.rs                # Module exports
```

## Mocking

Since the consumer crate deals with dynamic library loading, most tests are:
1. **Unit tests** - Test individual functions and types
2. **Error path tests** - Verify error handling for invalid inputs
3. **Integration tests** - Test with real plugins (marked `#[ignore]`)

To test a log callback, load a plugin with one and count what it receives. Each plugin has its own callback, given to `load_with_config`:

```rust
#[test]
#[ignore = "requires hello-plugin to be built"]
fn NativePluginLoader___load_with_config___with_log_callback___receives_logs() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let log_count = Arc::new(AtomicUsize::new(0));
    let log_count_clone = log_count.clone();
    let callback: LogCallbackFn = Arc::new(move |_level, _target, _message| {
        log_count_clone.fetch_add(1, Ordering::SeqCst);
    });
    let config = PluginConfig::default().with_log_level(LogLevel::Debug);
    let plugin = NativePluginLoader::load_with_config(
        "../../target/release/libhello_plugin.so",
        &config,
        Some(callback),
    )
    .unwrap();

    plugin.call("echo", r#"{"message":"log test"}"#).unwrap();

    assert!(log_count.load(Ordering::SeqCst) > 0);
}
```

The callback can run on the plugin's own threads as well as the calling thread, so count with atomics or a `Mutex`, not a `Cell`.

## Test Dependencies

The crate uses these test dependencies (in `Cargo.toml`):

```toml
[dev-dependencies]
tempfile = "3.24"
tokio = { workspace = true }
```

## Running Clippy on Tests

```bash
cargo clippy -p rustbridge-consumer --tests -- -D warnings
```

## Coverage

To generate test coverage:

```bash
cargo tarpaulin -p rustbridge-consumer --out Html
```
