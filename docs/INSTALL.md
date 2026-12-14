# Installation

rustbridge is published to standard package registries. Install the CLI and language libraries for your target language(s).

## CLI

Install the rustbridge CLI from [crates.io](https://crates.io/crates/rustbridge-cli):

```bash
cargo install rustbridge-cli --locked
rustbridge --version  # Verify installation
```

`--locked` builds the CLI with the dependency versions it was tested with. Without it, Cargo
may pick newer versions, and a dependency that breaks its API in a minor or patch release then
stops the install.

## Language Libraries

### Java/Kotlin

Add the dependency from [Maven Central](https://central.sonatype.com/namespace/io.github.jrobhoward.rustbridge) to your `build.gradle.kts`:

```kotlin
repositories {
    mavenCentral()
}
dependencies {
    implementation("io.github.jrobhoward.rustbridge:rustbridge-ffm:2.1.0")       // Java 21+
    // implementation("io.github.jrobhoward.rustbridge:rustbridge-kotlin:2.1.0")  // Optional: Kotlin extensions
}
```

Or for Maven:

```xml
<dependency>
    <groupId>io.github.jrobhoward.rustbridge</groupId>
    <artifactId>rustbridge-ffm</artifactId>
    <version>2.1.0</version>
</dependency>
```

rustbridge logs its warnings and errors through SLF4J. If your application has no SLF4J backend yet, add one, such as
`org.slf4j:slf4j-simple:2.0.20` (runtime only), or SLF4J prints `No SLF4J providers were found` at startup. Projects
made with `rustbridge new` already have it.

### C#

Install from [NuGet](https://www.nuget.org/packages/RustBridge.Core):

```bash
dotnet add package RustBridge.Core
dotnet add package RustBridge.Native
```

### Python

Install from [PyPI](https://pypi.org/project/rustbridge/). It needs Python 3.11 or later:

```bash
pip install rustbridge
```

With an older Python, pip fails with "No matching distribution found for rustbridge". On macOS, `/usr/bin/python3` is
3.9, so use a newer Python, such as one from Homebrew.

On Debian and Ubuntu, the system Python refuses `pip install` ("externally-managed-environment"). Install into a virtual
environment instead, which needs the `python3-venv` package:

```bash
sudo apt install python3-venv
python3 -m venv .venv
source .venv/bin/activate
pip install rustbridge
```

### Rust

Add from [crates.io](https://crates.io/crates/rustbridge-consumer):

```bash
cargo add rustbridge-consumer
```

Or manually in `Cargo.toml`:

```toml
[dependencies]
rustbridge-consumer = "3.1"
```

**Note**: Rust consumers must be created as separate projects with `cargo new` to avoid Cargo workspace conflicts.

### Go

```bash
go get github.com/jrobhoward/rustbridge/rustbridge-go
```

### Erlang

Not published to Hex ([why](./VERSIONING.md#erlang)). Clone this repository, and link the Erlang package into your project's `_checkouts` directory:

```bash
git clone https://github.com/jrobhoward/rustbridge.git
cd my-project
mkdir -p _checkouts
ln -s /path/to/rustbridge/rustbridge-erlang _checkouts/rustbridge
```

Then add it to `rebar.config`:

```erlang
{deps, [rustbridge]}.
```

## Building from Source

For contributors who want to build rustbridge from source, see the [Development Guide](./DEVELOPMENT.md).

## What's Next?

Now that you have rustbridge installed, continue to the [Getting Started Guide](./GETTING_STARTED.md) to build your first plugin.
