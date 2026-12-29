# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

rustbridge is a framework for developing Rust shared libraries callable from other languages (Java, C#, Python, etc.). It uses C ABI under the hood but abstracts the complexity, providing OSGI-like lifecycle, mandatory async (Tokio), logging callbacks, and JSON-based data transport with optional binary transport for performance-critical paths.

## Quick Reference

```bash
# Pre-commit validation (run before committing)
./scripts/pre-commit.sh              # Full validation (Linux/macOS)
./scripts/pre-commit.sh --fast       # Skip clippy and integration tests
./scripts/pre-commit.sh --smart      # Only test changed components
scripts\pre-commit.bat               # Windows (full validation)
scripts\pre-commit.bat --fast        # Windows (skip clippy/integration)

# Common development commands
cargo fmt --all                                                    # Format code
cargo clippy --workspace --examples --tests -- -D warnings         # Lint (must pass)
cargo test --workspace                                             # Test all crates
cargo test -p rustbridge-ffi                                       # Test specific crate
cargo test lifecycle___installed                                   # Run tests matching pattern
cargo bench -p rustbridge-transport -- small_roundtrip             # Run specific benchmark

# Bundle operations
rustbridge pack                                                    # Auto-detect and bundle from current dir
rustbridge pack --no-sign                                          # Bundle without signing
rustbridge promote plugin-dev.rbp --sign-key secret.key -o plugin.rbp  # Slim dev bundle to signed release
rustbridge bundle create --name my-plugin --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so --output plugin.rbp  # Manual bundle creation

# Build native library (required before Java/C#/Python tests)
cargo build --release -p hello-plugin                             # Example plugin
# Output: target/release/libhello_plugin.so (Linux), .dylib (macOS), .dll (Windows)

# Java/Kotlin (from rustbridge-java/)
./gradlew build && ./gradlew test                                 # Linux/macOS
./gradlew test --tests "*PluginTest*"                             # Run tests matching pattern
gradlew.bat build && gradlew.bat test                             # Windows

# Python (from rustbridge-python/)
source .venv/bin/activate && python -m pytest tests/ -v
python -m pytest tests/test_log_level.py::test_log_level___debug___has_correct_value -v  # Single test
```

## Common Workflows

1. **Making code changes**: Edit → `cargo fmt --all` → `cargo clippy --workspace --examples --tests -- -D warnings` → `cargo test -p <changed-crate>`
2. **Before committing**: Run `./scripts/pre-commit.sh --smart` (tests only changed components)
3. **Full validation**: Run `./scripts/pre-commit.sh` (required before PRs)
4. **Cross-language changes**: If modifying FFI code in Rust, rebuild native lib (`cargo build --release`), then run Java/C#/Python tests

## Version Requirements

| Component | Minimum Version |
|-----------|----------------|
| Rust | 1.95 (Edition 2024) |
| Java | 21+ (22+ recommended) |
| .NET | 8.0+ |
| Python | 3.11+ |
| Go | 1.26+ |
| Erlang/OTP | 27+ |

**Note**: Java 21 requires `--enable-preview` flag in addition to `--enable-native-access=ALL-UNNAMED`. Java 22+ only needs `--enable-native-access=ALL-UNNAMED`.

Use `cargo msrv verify` when adding Rust dependencies.

## Versioning

Each language ecosystem is versioned independently. There is no lock-step version across ecosystems.

| Ecosystem | Registry | Version source |
|-----------|----------|----------------|
| Rust (10 crates) | crates.io | `Cargo.toml` workspace version (all crates share one version) |
| Java/Kotlin | Maven Central | `rustbridge-java/build.gradle.kts` `allprojects { version }` |
| C# | NuGet | `RustBridge.Core.csproj` and `RustBridge.Native.csproj` `<Version>` |
| Python | PyPI | `rustbridge-python/pyproject.toml` `version` |
| Erlang | not published | `rustbridge-erlang/src/rustbridge.app.src` `{vsn, ...}` |
| Go | Go modules | Git tags (no version in `go.mod`) |

**Key rules:**
- All 10 published Rust crates are always versioned in lock-step via `[workspace.package] version` in the root `Cargo.toml`. The workspace's two example plugins are not published.
- Bump only the ecosystems that actually changed. Don't publish empty releases.
- When updating CLI templates (`crates/rustbridge-cli/templates/`), use the latest published version for each ecosystem's package references.
- CHANGELOG entries use ecosystem prefixes (`**C#**:`, `**Python**:`, `**Rust**:`, etc.) and release headers list which packages were published.

See [docs/VERSIONING.md](./docs/VERSIONING.md) for the full policy.

## API Stability (avoiding major version bumps)

A major version is expensive here: it ripples through docs, tutorials, CLI templates and up to five registries. Rust 2.0.0 was forced by a dependency (`zip`) whose error type had leaked into the public API. Treat every change as "could this force a major later?" and prefer the design that cannot.

**Rules for public Rust API:**
- **No third-party types in public signatures.** Wrap foreign errors in an opaque type and expose the original only through `std::error::Error::source` (see `ArchiveError` in `rustbridge-bundle`, `LibraryLoadError` in `rustbridge-consumer`). No public `impl From<ForeignError>`.
- **Public dependency allow-list:** `serde`, `serde_json`, `tokio` (all 1.x), plus `tracing` 0.1 and `async_trait` 0.1 via the `rustbridge` facade re-exports. Nothing else may appear in a public signature, trait impl or `pub use`. Any other dependency is internal and can cross its own major versions without affecting ours.
- **New public enums and public-field structs are `#[non_exhaustive]`**, with constructors or `Default` for structs. Exception: `#[repr(C)]` FFI structs, whose layout is the ABI.
- **Keep the surface small.** Default to `pub(crate)`. Plugin authors depend on the `rustbridge` facade; don't add public items to the sub-crates for convenience.
- **Don't publish stubs** ("reserved for future use" items): removing them later is breaking.
- Run `cargo semver-checks` (install with `cargo install cargo-semver-checks`) before any Rust release. Cargo's own public/private dependency checking is still nightly-only.

**Rules for the C ABI and bundle format:**
- Additive only. New capabilities are new optional symbols that hosts detect by lookup; never change an existing signature or `#[repr(C)]` layout.
- Bundle changes are new optional manifest fields or new files. Loaders must ignore unknown fields and files.

**Rules for dependencies and runtimes:**
- A dependency's new major is only our problem if its types are public. Check that first; if they are not, it is a normal update.
- Raising the MSRV or dropping an out-of-support host runtime (.NET, Python, Java, Go, OTP) should not need a major on its own. Propose it as a minor release and confirm with the maintainer.
- When a breaking change is truly unavoidable, batch every other pending breaking change into the same major rather than spending two.

## Architecture Overview

```
Host Language → FFI Boundary → Async Runtime → Plugin Implementation → Response → FFI → Host
```

**Layered crate structure:**
- **Core** (`rustbridge-core`, `rustbridge-transport`): Traits, types, serialization
- **Runtime** (`rustbridge-runtime`, `rustbridge-logging`): Tokio integration, tracing callbacks
- **FFI** (`rustbridge-ffi`): C ABI exports, buffer management
- **Consumer** (`rustbridge-consumer`): Rust host library for loading plugins
- **Tooling** (`rustbridge-macros`, `rustbridge-cli`, `rustbridge-bundle`): Code generation, CLI (`new`, `pack`, `promote`, `bundle`, `keygen`, `generate-header`), `.rbp` packaging

Memory follows "Rust allocates, host frees" pattern. See [docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md) for details.

## Code Quality Requirements

### Forbidden in Production Code

- `.unwrap()` / `.expect()` - Use `?` or proper error handling. If truly safe, annotate with `#[allow(clippy::unwrap_used)]` and comment.
- `panic!()` - Handle errors gracefully, especially in FFI code

**Exceptions**: Allowed in test code (`#[cfg(test)]`) and examples.

### Error Handling

- Use `thiserror` for library crates, `anyhow` only in CLI/examples
- All errors have stable numeric codes for FFI
- Never panic across FFI boundary

### Lock Safety

**Never call external code while holding a lock.** This includes logging, callbacks, and async operations. Release locks before any external calls. See [docs/SKILLS.md](./docs/SKILLS.md) for patterns.

The workspace enforces `await_holding_lock = "deny"` to catch async violations at compile time.

## Testing Conventions

See [docs/TESTING.md](./docs/TESTING.md), [docs/TESTING_KOTLIN.md](./docs/TESTING_KOTLIN.md), [docs/TESTING_JAVA.md](./docs/TESTING_JAVA.md), [docs/TESTING_CSHARP.md](./docs/TESTING_CSHARP.md), [docs/TESTING_GO.md](./docs/TESTING_GO.md), [docs/TESTING_ERLANG.md](./docs/TESTING_ERLANG.md).

**Key conventions:**
- Test naming: `subjectUnderTest___condition___expectedResult` (triple underscores)
- Arrange-Act-Assert pattern with blank lines (no comments)
- Tests in separate files (Rust: `module_tests.rs`)
- Async: `#[tokio::test]` (Rust), `runTest` (Kotlin)

## FFI Safety

All FFI functions must:
1. Be marked `unsafe extern "C"` with thorough `# Safety` docs
2. Validate all pointers before dereferencing
3. Handle null pointers gracefully
4. Never panic across the FFI boundary (use `catch_unwind`)

**Do NOT use `panic = "abort"`** - this crashes the host application. The default `panic = "unwind"` allows graceful panic handling.

## Java/Kotlin Integration

The `rustbridge-java/` directory contains:
- `rustbridge-core`: Core Java interfaces
- `rustbridge-ffm`: FFM implementation (Java 21+)
- `rustbridge-kotlin`: Kotlin extensions and DSL

## C# Integration

**Requires .NET 8.0 or later.** Building from source needs the .NET 10 SDK; the tests also need the .NET 8 runtime.

The `rustbridge-csharp/` directory contains:
- `RustBridge.Core`: Core interfaces and types (IPlugin, PluginConfig)
- `RustBridge.Native`: P/Invoke-based native plugin loader
- `RustBridge.Tests`: Unit and integration tests
- `RustBridge.Benchmarks`: Performance benchmarks

```bash
# C# development (from rustbridge-csharp/)
dotnet build                                        # Build all projects
dotnet test                                         # Run all tests
dotnet test --filter "FullyQualifiedName~FromCode"  # Run tests matching pattern
```

See [docs/TESTING_CSHARP.md](./docs/TESTING_CSHARP.md) for C# testing conventions.

## Python Integration

The `rustbridge-python/` directory contains:
- `rustbridge.core`: Core types (LogLevel, LifecycleState, PluginConfig, etc.)
- `rustbridge.native`: ctypes-based native plugin loader
- `rustbridge.core.bundle_loader`: Bundle loading with minisign signature verification

```bash
# Python development (from rustbridge-python/)
python -m venv .venv && source .venv/bin/activate  # Create virtual environment
pip install -e ".[dev]"                             # Install with dev dependencies
python -m pytest tests/ -v                          # Run all tests
python -m pytest tests/test_log_level.py -v         # Run tests matching pattern
```

See [docs/TESTING_PYTHON.md](./docs/TESTING_PYTHON.md) for Python testing conventions.

## Erlang Integration

**Requires Erlang/OTP 27+ and rebar3.**

The `rustbridge-erlang/` directory is an OTP application that communicates with plugins via an Erlang Port. A Rust binary (`rustbridge-port-driver`) bridges stdin/stdout to the plugin FFI.

The `rustbridge-erlang/port-driver/` crate is the Rust port driver binary (outside the Cargo workspace for isolation).

```bash
# Erlang development (from rustbridge-erlang/)
rebar3 compile                                      # Build (also builds port driver via pre-hook)
rebar3 eunit                                        # Run unit tests (protocol, config, log)
rebar3 ct                                           # Run integration tests (against hello-plugin)
rebar3 ct --verbose                                 # Verbose integration tests
```

See [docs/TESTING_ERLANG.md](./docs/TESTING_ERLANG.md) for Erlang testing conventions.

## Go Integration

**Requires Go 1.26+ and a C compiler (for CGo).**

The `rustbridge-go/` directory is a Go module that loads plugins via CGo + dlopen for direct in-process FFI calls.

```bash
# Go development (from rustbridge-go/)
go test -count=1 -v ./...                           # Run all tests (requires hello-plugin; -count=1 notices a rebuilt one)
go test -run 'Test(LogLevel|Config|ResponseEnvelope)' ./...  # Unit tests only (no plugin)
go test -bench=. -benchmem ./...                    # Run benchmarks
make test                                           # Build plugin + run tests
make bench                                          # Build plugin + run benchmarks
```

See [docs/TESTING_GO.md](./docs/TESTING_GO.md) for Go testing conventions.

## Rust Consumer Integration

The `rustbridge-consumer` crate allows Rust applications to load and call rustbridge plugins.

**Note**: Rust consumers should be created as standalone projects with `cargo new` to avoid Cargo workspace conflicts. Do not use CLI scaffolding for Rust consumers.

```bash
# Create a Rust consumer project
cargo new my-consumer
cd my-consumer

# Add dependency to Cargo.toml
# rustbridge-consumer = "3.2"

# Build and run
cargo build --release
cargo run
```

See [docs/TESTING_RUST_CONSUMER.md](./docs/TESTING_RUST_CONSUMER.md) for Rust consumer testing conventions.

## Periodic Maintenance

The project is in maintenance mode: fixes, hardening and dependency upkeep across **all six ecosystems**, not new features (unless a GitHub issue justifies one). A maintenance pass covers the questions below. Report findings before changing anything, and do experiments in a scratch clone, not the working tree.

Start with `./scripts/maintenance-check.sh`, which reports advisories, newer dependencies (Rust and the host packages), upcoming lints and CI warnings. It does not cover runtime support dates (section 3) or signing (section 5).

Before a release, run `./scripts/tutorial-env.sh`. It builds every package locally, checks a new project in each language, and prints how to follow the tutorials with those packages. If a change could affect a tutorial, follow it.

### 1. Rust

```bash
cargo deny check                                           # advisories, licences, sources
(cd rustbridge-erlang/port-driver && cargo deny check advisories)   # outside the workspace: not covered above
cargo info <crate>                                         # prints "version: X (latest Y)" — shows new majors
cargo clippy --workspace --all-targets --all-features      # current stable
cargo +nightly clippy --workspace --all-targets            # lints that will reach stable in ~12 weeks
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo +1.95 check --workspace --all-targets                # MSRV (keep in sync with Cargo.toml and ci.yml)
cargo semver-checks                                        # before a release
cargo publish --workspace --dry-run                        # packaging check; uploads nothing
```

Things that have misled before:
- `cargo outdated --root-deps-only` reported "all up to date" while new majors of `sha2` and `parking_lot` existed. Use `cargo info`.
- Some cargo commands rewrite `Cargo.lock`. Run `git status` afterwards and restore it if the change was not intended.
- To trial extra lints, pass them all in one run with `--message-format=json` and a fresh `CARGO_TARGET_DIR`, and count by lint code. Don't combine with `-A warnings` (it silences everything) and don't trust a cached run.
- Clippy and `cargo deny` do not catch allocation-layout, aliasing or memory-ordering bugs in FFI code. CI runs Miri (`rustup +nightly component add miri`) on the `rustbridge-ffi` and `rustbridge-runtime` unit tests and some whole plugin lifetimes, and loom on the registry, binary handler table and limiter. Before a release, also run the TLA+ models, the long soak test, the leak check and ThreadSanitizer ([docs/TESTING.md](./docs/TESTING.md#checks-before-a-release)).

### 2. Host-language dependencies

None of the five host packages is covered by `cargo deny`. Their pinned dependencies live in:

| Ecosystem | Where the pins are |
|-----------|--------------------|
| Java/Kotlin | `rustbridge-java/build.gradle.kts`, `rustbridge-java/*/build.gradle.kts`, `gradle/wrapper/gradle-wrapper.properties` |
| C# | `rustbridge-csharp/*/*.csproj` (`PackageReference`, `TargetFramework`) |
| Python | `rustbridge-python/pyproject.toml` (`dependencies`, `requires-python`, classifiers, ruff target) |
| Go | `rustbridge-go/go.mod` (`go` directive, `require`) |
| Erlang | `rustbridge-erlang/rebar.config` (no hex deps), `port-driver/Cargo.lock` |
| CLI templates | `crates/rustbridge-cli/templates/*` (pin published host-package versions) |

`gradle-wrapper.properties` also has the checksum of the Gradle download, so update both together: `./gradlew wrapper --gradle-version X --gradle-distribution-sha256-sum <sum>`, with the sum from https://gradle.org/release-checksums. The CLI templates leave it out, because their users would have to do the same.

Check each pinned version against the OSV database (public package names only):

```bash
curl -s -X POST https://api.osv.dev/v1/querybatch -d '{"queries":[
  {"package":{"ecosystem":"Maven","name":"tools.jackson.core:jackson-databind"},"version":"<pinned>"},
  {"package":{"ecosystem":"Maven","name":"org.bouncycastle:bcprov-jdk18on"},"version":"<pinned>"},
  {"package":{"ecosystem":"NuGet","name":"NSec.Cryptography"},"version":"<pinned>"},
  {"package":{"ecosystem":"NuGet","name":"BouncyCastle.Cryptography"},"version":"<pinned>"},
  {"package":{"ecosystem":"PyPI","name":"pynacl"},"version":"<floor>"},
  {"package":{"ecosystem":"Go","name":"golang.org/x/crypto"},"version":"<pinned>"}]}'
# then GET https://api.osv.dev/v1/vulns/<id> for summary, affected packages and fixed versions
```

A hit does not mean the code is exploitable (the Go module imports only `blake2b` from `x/crypto`, for example), but module-level scanners flag every downstream user, so bump anyway. Say which you checked: "flagged" versus "reachable".

No hit does not mean there is no advisory either: OSV listed two for Jackson 3.1.9 by Git commit, without Maven versions, so this query missed them. `maintenance-check.sh` therefore also lists the pinned versions that have a newer patch release. Read those releases' notes, or take the update.

The crypto dependencies exist only for minisign verification: Ed25519 with BLAKE2b (`.minisig`), and SLH-DSA-SHA2-128s with SHA-256 (`.minisig2`). Python and Go verify SLH-DSA with rustbridge's own code (`rustbridge-python/rustbridge/core/_slh_dsa.py`, `rustbridge-go/slh_dsa.go`), which must keep passing NIST's test vectors in `testdata/slh_dsa_nist_vectors.json` (`testdata/fetch_nist_vectors.py` re-creates the file). All six verifiers must accept and reject the same inputs; when touching one, run the same negative cases against the others. The shared cases are in `crates/rustbridge-bundle/testdata/` (`minisign_vectors.json`, `minisign2_vectors.json` and the signed bundles), and every suite runs them (Erlang uses the Rust verifier).

Also check when support ends for the version lines we are on, not only for advisories. Only Jackson's annotations are in the public Java/Kotlin API (`PublicApiTest` checks the core package), so its next major version is a normal update. Keep it out of Kotlin `inline` functions too, because they are compiled into users' code ([Jackson releases](https://github.com/FasterXML/jackson/wiki/Jackson-Releases)).

### 3. Runtime and toolchain floors

Check each floor in the Version Requirements table against the vendor's support page, and check CI tests the currently supported releases:

| Runtime | Support status |
|---------|----------------|
| Rust | https://releases.rs/ |
| Java | https://www.oracle.com/java/technologies/java-se-support-roadmap.html, https://adoptium.net/support/ |
| .NET | https://dotnet.microsoft.com/en-us/platform/support/policy/dotnet-core |
| Python | https://devguide.python.org/versions/ |
| Go | https://go.dev/doc/devel/release (only the two newest releases are supported) |
| Erlang/OTP | https://www.erlang.org/downloads (the three newest releases are supported) |

Also check whether Java's FFM API has changed or gained a successor (JEP index: https://openjdk.org/jeps/0) and whether `--illegal-native-access=deny` has become the default (JEP 472).

### 4. CI health

```bash
gh run list --limit 10                 # is the weekly schedule still firing?
gh run view <run-id>                   # read the ANNOTATIONS: deprecation warnings appear only here
gh workflow list --all
```

GitHub disables scheduled workflows after 60 days without repository activity, and moves `*-latest` runner labels to new OS images without notice. Check the action major versions in `.github/workflows/ci.yml` against each action's latest release.

### 5. Signing

Check the `minisign` and `minisign-verify` crates for new releases and read the tag diff (upstream publishes no changelog). A format change would have to be mirrored in all six verifiers.

### Snapshot from the last review (2026-12-04)

Dated facts, to be re-verified rather than trusted:
- Out of support: .NET 8 (since 2026-11-10), Python 3.10 (since 2026-10). Supported Go: 1.26, 1.27. Supported OTP: 27, 28, 29 (27 drops when OTP 30 ships, expected mid-2027). Java 21 still vendor-supported; current LTS is 25.
- GitHub's Intel macOS runners are being wound down (macOS 15 image retires Fall 2027); `darwin-x86_64` has no CI coverage.
- `tracing` 0.2, `tokio` 2 and `serde` 2 did not exist; `async-trait` was still required for `dyn` async traits.
- Jackson 3.1 is an LTS line, supported until at least February 2028.
- Upstream announced "Minisign 2" (post-quantum signatures) on 2026-12-04. `minisign` 0.11 and `minisign-verify` 0.3.2 support it, and rustbridge 3.1 signs and verifies it in every host (checked 2026-12-13).

## Documentation

- [docs/INSTALL.md](./docs/INSTALL.md) - Installation from published packages
- [docs/DEVELOPMENT.md](./docs/DEVELOPMENT.md) - Building from source for contributors
- [docs/GETTING_STARTED.md](./docs/GETTING_STARTED.md) - Tutorial for creating your first plugin
- [docs/CLI.md](./docs/CLI.md) - CLI reference (new, pack, promote, bundle, keygen, generate-header)
- [docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md) - System architecture and design decisions
- [docs/CALL_SCALING.md](./docs/CALL_SCALING.md) - How calls on many threads avoid contending; findings and alternatives
- [docs/BUNDLE_FORMAT.md](./docs/BUNDLE_FORMAT.md) - .rbp bundle specification
- [docs/TRANSPORT.md](./docs/TRANSPORT.md) - JSON and binary transport (binary is 7x faster)
- [docs/MEMORY_MODEL.md](./docs/MEMORY_MODEL.md) - Memory ownership patterns
- [docs/SKILLS.md](./docs/SKILLS.md) - Development best practices
- [docs/PLUGIN_LIFECYCLE.md](./docs/PLUGIN_LIFECYCLE.md) - Plugin lifecycle and resource cleanup
- [docs/ERROR_HANDLING.md](./docs/ERROR_HANDLING.md) - Error types and FFI error codes
- [docs/DEBUGGING.md](./docs/DEBUGGING.md) - Debugging techniques
- [docs/VERSIONING.md](./docs/VERSIONING.md) - Versioning policy and release process
- [docs/UPGRADING.md](./docs/UPGRADING.md) - Moving from 3.1 to 3.2, from 3.0 to 3.1, and from 1.x or 2.x to 3.0
- [docs/ROADMAP.md](./docs/ROADMAP.md) - Ideas for later, including work left out of past maintenance passes
