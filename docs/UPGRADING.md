# Upgrading

- [From 3.1 to 3.2](#from-31-to-32)
- [From 3.0 to 3.1](#from-30-to-31)
- [From 1.x or 2.x to 3.0](#from-1x-or-2x-to-30)

The [changelog](../CHANGELOG.md) lists every change.

## From 3.1 to 3.2

3.2 is a minor release: code that compiled with 3.1 still compiles, and bundles made by the `rustbridge` CLI or `BundleBuilder` still load, unless they are [very large](./BUNDLE_FORMAT.md#size-limits). The host packages that go with it are Java/Kotlin, C# and Python 2.2, Go v0.13 and Erlang 2.2. Some behaviour changed, mostly to make loading bundles safer:

**Plugins**

- **Rebuild them with 3.2.** A panic in a plugin's `Drop` could abort the host, and closing one while it is in use could report a failure although it had stopped. Those fixes are in the plugin. Every other fix is in the host packages.

**Rust and Erlang applications**

- **Bundles are extracted to the system's temporary directory.** `NativePluginLoader::load_bundle` and `rustbridge_plugin:start_link_bundle` used `.rustbridge-cache` next to the bundle, where another user could replace the library. You can delete those directories. If `/tmp` is mounted with `noexec`, plugins do not load from there: set `TMPDIR` to another directory that only trusted users can write to, or use `load_bundle_to_dir` in Rust.
- **Erlang: stopping a plugin during a call** gives that call `shutdown_timeout_ms` to finish and drops the calls that are queued. Before, the port driver ran them all first.

**All applications that load bundles**

- **Large files are refused.** The limit is 1 GiB for a library, which you can change, and less for the manifest and signatures. See [Size Limits](./BUNDLE_FORMAT.md#size-limits).
- **Bundles must be stored or compressed with Deflate**, as rustbridge makes them. Rust, Erlang and Python accepted other methods, such as LZMA. If you repack bundles, use Deflate.
- **Malformed bundles are reported with the documented exception:** `IOException` in Java and C#, or for a library's signature `SignatureException` (Java) and `CryptographicException` (C#), and `PluginException` in Python. If your code catches another one, such as `RuntimeException`, `JsonException` or `BadZipFile`, catch the documented one instead.
- **More malformed bundles are refused** when they are opened, such as one without a plugin name or with an unknown `bundle_version`. Rust already refused these.
- **Schema names must be relative paths without `..`.** The Java, C# and Python loaders do not extract other names, and the CLI and `BundleBuilder` do not write them. See the [rules](./BUNDLE_FORMAT.md#optional-fields).
- **Library paths must not contain a `:`.** No loader extracts such a library, and the CLI and `BundleBuilder` do not write one.
- **C#: extracted libraries are private.** On Unix, a library that `ExtractLibrary()` puts in a temporary directory can be loaded only by the user who extracted it. Use `ExtractLibrary(outputDir)` if other users need it.
- **Python: a `Path` without a directory**, such as `Path("libplugin.so")`, means the file in the current directory. A string without a directory is still looked for in the system's library directories.

## From 3.0 to 3.1

3.1 is a minor release: apart from the Rust version, nothing that compiled or loaded with 3.0 needs to change. The host packages that go with it are Java/Kotlin, C# and Python 2.1, Go v0.12 and Erlang 2.1.

- **Rust 1.95.** Plugins and Rust applications need Rust 1.95 or later, up from 1.93.1, because a dependency (`parking_lot` 0.13) needs it. So does the Erlang app: `rebar3 compile` builds its port driver with your `cargo`.
- **SLH-DSA signatures.** Bundles can now be signed with SLH-DSA-SHA2-128s, a post-quantum algorithm, as well as Ed25519. The 3.1 loaders verify both: a trusted key starting `U0` checks the bundle's SLH-DSA signatures (`.minisig2` files), and one starting `RW` its Ed25519 signatures (`.minisig` files), as before. See [Code Signing](./BUNDLE_FORMAT.md#code-signing-optional).
- **`rustbridge keygen` makes SLH-DSA keys by default.** Loaders before 3.1 cannot verify SLH-DSA signatures, and fail to load a bundle that has only those. If your users have not all upgraded, keep signing with your Ed25519 key (`rustbridge keygen --algorithm ed25519` makes a new one), or sign with both: give `--sign-key` twice, once with each key. Your existing Ed25519 keys keep working.
- **The CLI refuses a mismatched key pair.** Signing stops with an error if the `.pub` file next to a secret key holds a different key, rather than putting the wrong public key in the manifest. In Rust code, `SigningKey::from_minisign` returns `BundleError::InvalidSigningKey` for such a pair. Before, the bundle was written and failed verification later.
- **Java and Kotlin projects need an SLF4J backend.** Projects made by `rustbridge new` from 3.1 on include `slf4j-simple`. In a project made earlier, SLF4J prints "No SLF4J providers were found" and drops rustbridge's log messages, including its warnings. Add your usual backend, or `slf4j-simple`:
  ```kotlin
  runtimeOnly("org.slf4j:slf4j-simple:2.0.20")
  ```
- **C#: one new dependency.** `RustBridge.Core` 2.1 depends on `BouncyCastle.Cryptography` 2.7.0 (MIT licence), which verifies SLH-DSA signatures. The Python and Go packages verify them with their own code and add no dependency.
- **Install the CLI with `--locked`:** `cargo install rustbridge-cli --locked`. It builds with the dependency versions rustbridge was tested with.

## From 1.x or 2.x to 3.0

This part is for plugins and applications that use rustbridge 1.x or 2.x.

Plugins and the applications that load them can be upgraded separately, in any order. The C ABI and the `.rbp` bundle format have not changed, with one exception: a bundle that contains a FreeBSD library (`freebsd-x86_64`) is rejected by Rust and Erlang applications older than 3.0 and 2.0, so leave FreeBSD out of bundles for them. Some fixes need both sides on 3.0, though: for example, closing a plugin again after a refused close (see [below](#closing-a-plugin-from-its-own-log-callback)) needs a 3.0 plugin and a 3.0 host package. Upgrade both to get all of them.

The same goes for speed. A 3.0 plugin takes less time to return a JSON response, and lets calls on many threads run without contending. The Java and Kotlin packages need 2.0 too for calls on several threads to scale: with 1.x, they still contend in the host. The Python package needs 2.0 to copy large requests and responses in one step, not byte by byte. See [Benchmark Results](./BENCHMARK_RESULTS.md#changes-since-100).

### Plugins

1. Use Rust 1.95 or later.
2. In `Cargo.toml`, change the `rustbridge` version to `"3.0"`.
3. Rebuild the plugin.

Most plugins need no other change. If yours does not compile, look for these:

| Your code | Change |
|-----------|--------|
| `match` on `PluginError`, `LogLevel` or `LifecycleState` | Add a wildcard arm (`_ => ...`) |
| `PluginConfig { ... }` | `PluginConfig::default()`, then `with_log_level(...)` or set the fields |
| `impl_plugin!`, `#[rustbridge_plugin]` or `#[rustbridge_handler]` | Remove it. They did not do anything useful |
| `rustbridge_ffi::plugin_entry!` | `rustbridge_entry!` |
| `RbResponse::as_ref` | `RbResponse::read` |
| `RequestContext`, `ResponseBuilder`, `RbStringOwned` or `RbBytesOwned` | Remove it. They were unused, or could not be freed |
| A sub-crate's `prelude` | `rustbridge::prelude` |
| `AsyncRuntime::handle` | `tokio::runtime::Handle::current()`, inside a handler |
| `ReloadHandle` | `rustbridge_logging::set_log_level` |

These compile unchanged but behave differently:

- **The constructor gets the host's configuration.** A plugin created with `rustbridge_entry!(MyPlugin::create)` was always built with `Default`, because no host passed the configuration data on. Now `create_configured` receives it, and an error from it makes `plugin_init` fail.
- **`shutdown_timeout_ms` is respected.** It was always 5 seconds.
- **`log_level` applies to every plugin instance**, not only the first one in a process.
- **Hosts get JSON responses exactly as the plugin wrote them.** Previously their keys were sorted and their whitespace removed.
- **Binary transport:** if your plugin reads request or response structs by casting a byte pointer to a struct reference, as the old examples did, read them with `ptr::read_unaligned` instead. The cast is undefined behaviour when the bytes are not aligned.

### Applications that load plugins

The Java, Kotlin, C# and Python packages go from 1.x to 2.0.

**Loading a bundle needs the publisher's public key.** It now fails unless you pass the key, or turn verification off:

| Language | Pass the key | Turn verification off |
|----------|--------------|-----------------------|
| Java, Kotlin | `trustedPublicKey("RWS...")` | `verifySignatures(false)` |
| C# | `WithTrustedPublicKey("RWS...")` | `WithSignatureVerification(false)` |
| Python | `trusted_public_key="RWS..."` | `verify_signatures=False` |
| Go | `WithTrustedPublicKey("RWS...")` | `WithVerifySignatures(false)` |
| Erlang | `trusted_public_key => <<"RWS...">>` | `verify_signatures => false` |
| Rust | `SignatureCheck::TrustedKey(key)` | `SignatureCheck::Skip` |

The options for the key were renamed: Java and Kotlin `publicKey`, C# `WithPublicKey`, Python `public_key_override`, Go `WithPublicKeyOverride` and Erlang `public_key`. To keep checking against the key inside the bundle, which detects corruption but not tampering, use the new embedded-key option (`embeddedKeyIntegrityOnly`, `WithEmbeddedKeyIntegrityOnly`, `embedded_key_integrity_only`).

**Legacy minisign signatures are rejected** by every host, as the Rust loader already did. Signatures made without prehashing are legacy ones; bundles made with the rustbridge CLI are not affected.

**Closing a plugin can take longer.** The plugin's shutdown now waits, up to its `shutdown_timeout_ms`, for calls in progress on other threads, including calls on other instances of the same library, before it frees the plugin. Calls are not cancelled. The Java, Kotlin, C# and Go packages then wait up to 5 seconds more before they unload the library. See [`plugin_shutdown`](./FFI.md#plugin_shutdown) for the whole list, and keep a log callback from waiting for the thread that closes the plugin.

**Error messages are the plugin's message.** Previously they were the plugin's whole JSON response, so code that parsed the message must read it as text instead.

Other changes by language:

- **Java, Kotlin**
  - If your code uses Jackson for more than its annotations, add it as a dependency, because rustbridge no longer provides it.
  - Recompile code that uses the Kotlin extensions. The Kotlin extensions need Kotlin 2.3 or later.
  - Typed Kotlin calls throw a `RuntimeException` with the Jackson exception as its cause when the JSON does not match the type, as the Java ones do.
  - `close()` waits up to 5 seconds for calls in progress on other threads to return. Previously it failed with an `IllegalStateException`.
- **C#**
  - `NativePluginLoader.Load` throws `PluginException` when the config cannot be serialised. Code that caught `NotSupportedException` must catch `PluginException` instead.
  - `Dispose` waits up to 5 seconds for calls in progress on other threads to return.
- **Python**
  - Python 3.11 or later is required.
  - Reading a bundle's manifest or schemas also needs the key.
  - A library without the plugin symbols raises `PluginException` instead of `AttributeError`.
  - `state` returns `STOPPED` while another thread closes the plugin, instead of raising `PluginException`.
  - On Windows, closing a plugin unloads its library once calls on other threads have returned, so its temporary copy can be deleted. Elsewhere the library stays loaded, as before.
- **Go**
  - Go 1.26 or later is required, and the module is now `github.com/jrobhoward/rustbridge/rustbridge-go`.
  - `LoadBundle` takes the trusted public key as its second argument. To load without verifying, use `NewBundleLoader(WithVerifySignatures(false)).Load(path, opts...)`.
  - Reading a bundle's manifest also needs the key.
  - `Close` returns an error when the plugin does not stop, and waits up to 5 seconds for calls in progress to return.
  - `State` returns `StateStopped` while another goroutine closes the plugin, instead of the unknown state 255.
  - A plugin that panics returns an error with the panic message and code 11. Previously it was a JSON parse error.
- **Erlang**
  - `start_link_bundle` always takes an options map.
  - `call_raw` returns the response bytes as they are. Previously they were base64-encoded: remove any decoding.
  - A call that panics returns `{error, {11, Message}}`. Previously the code was 1.
- **Rust** (`rustbridge-consumer`)
  - The bundle loading functions take a `SignatureCheck`, and `load_bundle_with_verification` is removed: use `load_bundle_with_config`.
  - A `match` on `ConsumerError` needs a wildcard arm.
  - A call that panics returns `ConsumerError::CallFailed` with error code 11 and the panic message. Previously it returned `NotActive(Failed)`. Later calls still return `NotActive(Failed)`.
  - `state()` returns `Stopped` while another thread shuts the plugin down. Previously it returned `Failed`.
- **Rust** (`rustbridge-bundle` and the other sub-crates)
  - Signing bundles needs the new `sign` feature. Verifying does not.
  - `BundleLoader`'s signature checks take a `SignatureCheck` instead of a `bool` and an optional key, and the `_with_key` variants are removed.
  - The manifest types are `#[non_exhaustive]`: use their constructors or `Default`, then set fields.
  - `rustbridge-ffi`, `rustbridge-runtime`, `rustbridge-logging` and `rustbridge-transport` expose less. Depend on `rustbridge` where you can.
- **C**: `RbLogCallback` in `include/rustbridge_types.h` has a `target` parameter that the header used to leave out. Add it to your callback.

### Closing a plugin from its own log callback

A log callback may run on one of the plugin's own threads. Closing the plugin from there is refused: the plugin keeps running and its library stays loaded, because unloading it under that thread could crash the process. Previously the close failed partway.

Close the plugin again from another thread, and it stops and unloads as usual. A refused close shows up as:

| Language | Refused close |
|----------|---------------|
| Java, Kotlin | `close()` logs a warning |
| C# | `Dispose` writes a warning |
| Python | `shutdown()` returns `False`; the plugin is closed again at interpreter exit |
| Go | `Close` returns an error |
| Rust | `shutdown()` returns an error |

See "Closing a Plugin from Its Own Callbacks" in [PLUGIN_LIFECYCLE.md](./PLUGIN_LIFECYCLE.md).

### Signing keys

`rustbridge keygen` now creates secret keys that only you can read. Keys made with earlier versions may be readable by other users:

```bash
chmod 600 ~/.rustbridge/signing.key
```
