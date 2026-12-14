# Getting Started with rustbridge

rustbridge is a framework for building Rust shared libraries that can be bundled and called from various languages. This
guide walks you through creating a plugin, packaging it, and running it from your language of choice.

```
┌─────────────────┐     ┌──────────────────┐     ┌─────────────────┐
│  Rust Plugin    │────▶│   .rbp Bundle    │────▶│   Host App      │
│  (you write)    │     │  (portable ZIP)  │     │  (JVM/C#/Py)    │
│                 │     │                  │     │                 │
│  cargo build    │     │  rustbridge      │     │  plugin.call()  │
│                 │     │  pack            │     │                 │
└─────────────────┘     └──────────────────┘     └─────────────────┘
```

---

## Prerequisites

**Before starting this guide**, install the CLI and language libraries from the [Installation Guide](./INSTALL.md):

1. Install the CLI: `cargo install rustbridge-cli --locked`
2. Install language libraries for your target language(s)

Verify your installation:

```bash
rustbridge --version  # Should show rustbridge 3.0.0 or later
```

> **macOS**: To paste commands that have comments, run `setopt interactive_comments` first. Otherwise zsh treats `#` as
> part of the command. Add it to your `~/.zshrc` to keep it.

---

## Step 1: Build a Plugin

Generate a plugin with consumer projects for all supported languages:

```bash
# Run from any directory where you want to create your plugin
rustbridge new my-plugin --all
cd my-plugin
```

This creates a Rust plugin at the root with a `consumers/` directory containing ready-to-run projects for Kotlin, Java,
C#, and Python.

> **Tip**: You can generate only the languages you need by replacing `--all` with one or more of: `--kotlin`,
`--java-ffm`, `--csharp`, `--python`.
> Or omit all flags for a Rust-only plugin.

> **Note**: For Rust consumers, create a separate standalone project using `cargo new` and add `rustbridge-consumer`
> as a dependency. This avoids Cargo workspace conflicts. See the [tutorials](./tutorials/README.md) for examples.

> **Tip**: If you're a git user, at this point, you may want to run
`git init && git add . && git commit -m "Initial plugin scaffold"`.

Build it:

```bash
cargo build --release
```

What we've done so far creates a standard shared library:

- **Linux**: `target/release/libmy_plugin.so`
- **macOS**: `target/release/libmy_plugin.dylib`
- **Windows**: `target/release/my_plugin.dll`

---

## Step 2: Create a Bundle

From your plugin directory, use `rustbridge pack` to package it as a portable `.rbp` file:

```bash
rustbridge pack --no-sign
```

This auto-detects the plugin name, version, platform, and library path from `Cargo.toml` and creates `target/bundle/<name>-<version>.rbp`.

Verify:

```bash
rustbridge bundle list target/bundle/my-plugin-0.1.0.rbp

# additional/optional inspection
unzip -l target/bundle/my-plugin-0.1.0.rbp
unzip -p target/bundle/my-plugin-0.1.0.rbp manifest.json
```

> **Windows**: PowerShell has no `unzip`. Use `tar -tf target/bundle/my-plugin-0.1.0.rbp` to list the files instead.

> **Tip**: For cross-compilation or CI pipelines where you need explicit control over platforms and flags, use `rustbridge bundle create` directly. See the [Packaging Guide](./packaging/README.md) for details.

---

## Step 3: Run from Your Language

If you ran `rustbridge new my-plugin --all` in Step 1, you already have consumer projects in `consumers/`.
Pick your language below and run it. Each block starts from the `my-plugin` directory.

### Kotlin

```bash
cd consumers/kotlin
cp ../../target/bundle/my-plugin-0.1.0.rbp .
./gradlew run
```

### Java (FFM) - Java 21+

> **Note**: Java 21 requires `--enable-preview` flag. Java 22+ is recommended for stable FFM APIs.

```bash
cd consumers/java-ffm
cp ../../target/bundle/my-plugin-0.1.0.rbp .
./gradlew run
```

> **Note**: The Kotlin and Java output starts with three `SLF4J(W): No SLF4J providers were found` lines. They
> are harmless: the Java library logs through SLF4J, and the template doesn't add a logging backend. Add one, such as
> `logback-classic`, to see the plugin's log messages
> ([Chapter 2](./tutorials/02-kotlin-consumer/03-logging-callbacks.md) shows how).

### C#

```bash
cd consumers/csharp
cp ../../target/bundle/my-plugin-0.1.0.rbp .
dotnet run
```

### Python

```bash
cd consumers/python
cp ../../target/bundle/my-plugin-0.1.0.rbp .

# Create and activate virtual environment (needs Python 3.11+: check with python3 --version)
python3 -m venv .venv
source .venv/bin/activate  # Linux/macOS
# .venv\Scripts\activate   # Windows

# Install rustbridge Python library
pip install rustbridge

python main.py
```

> **Note**: The `rustbridge` package needs Python 3.11 or later. With an older Python, `pip install` fails with
> "No matching distribution found for rustbridge". On macOS, `/usr/bin/python3` is 3.9: create the environment with a
> newer Python instead, such as `python3.13 -m venv .venv` from Homebrew.

### Rust

You can also call rustbridge plugins from other Rust applications using `rustbridge-consumer`. Create the project
next to `my-plugin`, not inside it. If you create it inside `my-plugin`, Cargo adds it to the plugin's workspace:

```bash
cd ..
cargo new my-consumer
cd my-consumer
```

Add to `Cargo.toml`:

```toml
[dependencies]
rustbridge-consumer = "3.1"
serde = { version = "1.0", features = ["derive"] }
```

Update `src/main.rs`:

```rust
use rustbridge_consumer::{NativePluginLoader, SignatureCheck};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct EchoRequest { message: String }

#[derive(Deserialize)]
struct EchoResponse { message: String, length: usize }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Load from bundle (or direct library path)
    let plugin = NativePluginLoader::load_bundle("../my-plugin/target/bundle/my-plugin-0.1.0.rbp", SignatureCheck::Skip)?;

    let response: EchoResponse = plugin.call_typed("echo", &EchoRequest {
        message: "Hello from Rust!".to_string(),
    })?;

    println!("Response: {} (length: {})", response.message, response.length);
    Ok(())
}
```

Run it:

```bash
cargo run --release
```

### Go and Erlang (Tier 2)

Go and Erlang consumers are set up manually (no `rustbridge new` template). See the language-specific guides:
- [Go Consumer Guide](./using-plugins/GO.md)
- [Erlang Consumer Guide](./using-plugins/ERLANG.md)

---

## What Just Happened?

1. **You built a Rust plugin** that exports FFI functions
2. **You packaged it** into a portable `.rbp` bundle
3. **You loaded it** from another language via FFM/PInvoke/ctypes
4. **You called a function** using JSON messages

The template plugin implements an "echo" message type:

- **Request**: `{"message": "Hello"}`
- **Response**: `{"message": "Hello", "length": 5}`

---

## Next Steps

### Tutorials

Follow the step-by-step tutorials to learn advanced topics:

- **[Tutorials](./tutorials/README.md)** - Production bundles, cross-compilation, backpressure, and binary transport

### Language Guides

The language guides below walk you through evolving the echo template into a  
calculator with multiple message types:

> **Note:** These guides are generally accurate but may not reflect the latest
> changes. For the most current approach, see the                              
[Tutorials](./tutorials/README.md).

| Language   | Guide                                                      |
|------------|------------------------------------------------------------|
| Kotlin     | [KOTLIN.md](./using-plugins/KOTLIN.md)                     |
| Java       | [JAVA_FFM.md](./using-plugins/JAVA_FFM.md) (Java 21+)      |
| C#         | [CSHARP.md](./using-plugins/CSHARP.md)                     |
| Python     | [PYTHON.md](./using-plugins/PYTHON.md)                     |
| Rust       | [RUST.md](./using-plugins/RUST.md)                         |
| Go         | [GO.md](./using-plugins/GO.md) (Tier 2)                   |
| Erlang     | [ERLANG.md](./using-plugins/ERLANG.md) (Tier 2)           |

### Learn More

- **[Creating Plugins](./creating-plugins/README.md)** - Deep dive into plugin development
- **[Packaging](./packaging/README.md)** - Multi-platform bundles, signing, CI/CD
- **[Binary Transport](./TRANSPORT.md)** - 7x faster than JSON for performance-critical paths
- **[Architecture](./ARCHITECTURE.md)** - System design and concepts

---

## Templates Reference

The `rustbridge new` command generates projects from templates embedded in the CLI:

| Command                               | Creates                  |
|---------------------------------------|--------------------------|
| `rustbridge new my-plugin`            | Rust plugin only         |
| `rustbridge new my-plugin --kotlin`   | Rust + Kotlin consumer   |
| `rustbridge new my-plugin --java-ffm` | Rust + Java FFM consumer |
| `rustbridge new my-plugin --csharp`   | Rust + C# consumer       |
| `rustbridge new my-plugin --python`   | Rust + Python consumer   |
| `rustbridge new my-plugin --all`      | Rust + all consumers     |

> **Note**: For Rust consumers, create a separate standalone project using `cargo new` and add `rustbridge-consumer`
> as a dependency. This avoids Cargo workspace conflicts. See the [tutorials](./tutorials/README.md) for examples.

| Template  | Description                       | Requirements |
|-----------|-----------------------------------|--------------|
| rust      | Rust plugin                       | Rust 1.95+   |
| kotlin    | Kotlin consumer                   | Java 21+     |
| java-ffm  | Java FFM consumer                 | Java 21+     |
| csharp    | C# consumer                       | .NET 10+     |
| python    | Python consumer                   | Python 3.11+ |

---

## Troubleshooting

### "command not found: rustbridge"

The CLI isn't in your PATH. Either:

- Run `cargo install rustbridge-cli --locked` to install from crates.io
- Or run `cargo install --locked --path crates/rustbridge-cli` if building from source

### "Plugin library not found" or "symbol not found"

Your plugin is missing FFI exports. Ensure your `lib.rs` includes:

```rust
pub use rustbridge::ffi_exports::*;
```

### Java: "IllegalCallerException" or "A restricted method ... has been called"

Allow native access. Without it, Java 21 to 25 print the warning and work; with
`--illegal-native-access=deny`, which a future Java release will make the default, loading throws
`IllegalCallerException`:

```kotlin
tasks.withType<JavaExec> {
    jvmArgs("--enable-native-access=ALL-UNNAMED")
}
```

### Java: "Preview features are not enabled" or "compiled with preview features that are unsupported"

On Java 21, add `--enable-preview` as well. On Java 22 or later, the cause is a fat JAR whose
manifest lost `Multi-Release: true`; see [Fat JARs](./using-plugins/JAVA_FFM.md#fat-jars).

### "Platform not supported"

Your bundle doesn't include a library for your OS/architecture. Rebuild with the correct platform flag (e.g.,
`linux-x86_64`, `darwin-aarch64`).

### C#: Package not found

If NuGet can't resolve `RustBridge.Core` or `RustBridge.Native`, make sure you've run:

```bash
dotnet add package RustBridge.Core
dotnet add package RustBridge.Native
```

If you're building from source instead, see the [Development Guide](./DEVELOPMENT.md) for local project reference setup.
