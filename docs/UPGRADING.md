# Upgrading to 3.0

This guide is for plugins and applications that use rustbridge 1.x or 2.x. The [changelog](../CHANGELOG.md) lists every change.

Plugins and the applications that load them can be upgraded separately, in any order. The C ABI and the `.rbp` bundle format have not changed.

## Plugins

1. Use Rust 1.93.1 or later.
2. In `Cargo.toml`, change the `rustbridge` version to `"3.0"`.
3. Rebuild the plugin.

Most plugins need no other change. If yours does not compile, look for these:

| Your code | Change |
|-----------|--------|
| `match` on `PluginError`, `LogLevel` or `LifecycleState` | Add a wildcard arm (`_ => ...`) |
| `PluginConfig { ... }` | `PluginConfig::default()`, then `with_log_level(...)` or set the fields |
| `impl_plugin!`, `#[rustbridge_plugin]` or `#[rustbridge_handler]` | Remove it. They did not do anything useful |
| `rustbridge_ffi::plugin_entry!` | `rustbridge_entry!` |

## Applications that load plugins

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

Other changes by language:

- **Java, Kotlin**: If your code uses Jackson for more than its annotations, add it as a dependency, because rustbridge no longer provides it. Recompile code that uses the Kotlin extensions. The Kotlin extensions need Kotlin 2.3 or later.
- **Python**: Python 3.11 or later is required. Reading a bundle's manifest or schemas also needs the key.
- **Go**: Go 1.26 or later is required, and the module is now `github.com/jrobhoward/rustbridge/rustbridge-go`. Reading a bundle's manifest also needs the key.
- **Erlang**: `start_link_bundle` always takes an options map.
- **Rust**: the bundle loading functions of `rustbridge-consumer` take a `SignatureCheck`, and a `match` on `ConsumerError` needs a wildcard arm.
