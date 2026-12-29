# rustbridge Documentation

This directory contains the technical documentation for rustbridge.

## Getting Started

| Document | Description |
|----------|-------------|
| [GETTING_STARTED.md](./GETTING_STARTED.md) | Quick start guide for new users |
| [INSTALL.md](./INSTALL.md) | Installation instructions |
| [UPGRADING.md](./UPGRADING.md) | Moving from 3.1 to 3.2, from 3.0 to 3.1, and from 1.x or 2.x to 3.0 |
| [CLI.md](./CLI.md) | CLI reference (`new`, `pack`, `promote`, `bundle`, `keygen`, `generate-header`) |
| [creating-plugins/](./creating-plugins/README.md) | Guide to creating your first plugin |
| [using-plugins/](./using-plugins/README.md) | Loading and using plugins from host languages |

## Architecture & Design

| Document | Description |
|----------|-------------|
| [ARCHITECTURE.md](./ARCHITECTURE.md) | System architecture, crate structure, design decisions |
| [FFI.md](./FFI.md) | C ABI interface specification |
| [MEMORY_MODEL.md](./MEMORY_MODEL.md) | Memory ownership patterns across FFI |
| [PLUGIN_LIFECYCLE.md](./PLUGIN_LIFECYCLE.md) | Plugin lifecycle states and transitions |
| [TRANSPORT.md](./TRANSPORT.md) | JSON and binary transport layer |
| [BUNDLE_FORMAT.md](./BUNDLE_FORMAT.md) | `.rbp` bundle format specification |
| [CALL_SCALING.md](./CALL_SCALING.md) | How calls on many threads avoid contending, and the alternatives considered |

## Development

| Document | Description |
|----------|-------------|
| [SKILLS.md](./SKILLS.md) | Best practices and coding conventions |
| [ERROR_HANDLING.md](./ERROR_HANDLING.md) | Error types, codes, and handling patterns |
| [DEBUGGING.md](./DEBUGGING.md) | Debugging techniques across FFI |
| [BENCHMARK_RESULTS.md](./BENCHMARK_RESULTS.md) | Performance benchmarks |
| [ROADMAP.md](./ROADMAP.md) | Ideas for later |

## Testing

| Document | Description |
|----------|-------------|
| [TESTING.md](./TESTING.md) | Cross-language testing conventions |
| [TESTING_JAVA.md](./TESTING_JAVA.md) | Java testing conventions |
| [TESTING_KOTLIN.md](./TESTING_KOTLIN.md) | Kotlin testing conventions |
| [TESTING_CSHARP.md](./TESTING_CSHARP.md) | C# testing conventions |
| [TESTING_PYTHON.md](./TESTING_PYTHON.md) | Python testing conventions |
| [TESTING_GO.md](./TESTING_GO.md) | Go testing conventions |
| [TESTING_ERLANG.md](./TESTING_ERLANG.md) | Erlang testing conventions |
| [TESTING_RUST_CONSUMER.md](./TESTING_RUST_CONSUMER.md) | Rust consumer testing conventions |

## Language-Specific Guides

### Using Plugins

| Language | Guide | Requirements |
|----------|-------|--------------|
| Java | [JAVA_FFM.md](./using-plugins/JAVA_FFM.md) | Java 21+ |
| Kotlin | [KOTLIN.md](./using-plugins/KOTLIN.md) | Java 21+, Kotlin 2.3+ |
| C# | [CSHARP.md](./using-plugins/CSHARP.md) | .NET 8.0+ |
| Python | [PYTHON.md](./using-plugins/PYTHON.md) | Python 3.11+ |
| Rust | [RUST.md](./using-plugins/RUST.md) | Rust 1.95+ |
| Go | [GO.md](./using-plugins/GO.md) | Go 1.26+ (Tier 2) |
| Erlang | [ERLANG.md](./using-plugins/ERLANG.md) | Erlang/OTP 27+ (Tier 2) |

> **Rust consumers**: Use `cargo new` to create a standalone project and add `rustbridge-consumer` as a dependency.

## Tutorials

Step-by-step tutorials for common tasks:

| Tutorial | Description |
|----------|-------------|
| [01-regex-plugin](./tutorials/01-regex-plugin/README.md) | Build a regex plugin with LRU caching |
| [02-kotlin-consumer](./tutorials/02-kotlin-consumer/README.md) | Consume plugins from Kotlin |
| [03-json-plugin](./tutorials/03-json-plugin/README.md) | JSON validation and formatting plugin |
| [04-java-consumer](./tutorials/04-java-consumer/README.md) | Consume plugins from Java |
| [05-production-bundles](./tutorials/05-production-bundles/README.md) | Code signing, schemas, SBOMs |
| [06-cross-compilation](./tutorials/06-cross-compilation/README.md) | Cross-platform builds |
| [07-backpressure-queues](./tutorials/07-backpressure-queues/README.md) | Handling concurrency limits |
| [08-binary-transport](./tutorials/08-binary-transport/README.md) | High-performance binary transport |
| [09-tracing](./tutorials/09-tracing/README.md) | Find slow calls in a running application |

## Packaging & Distribution

| Document | Description |
|----------|-------------|
| [packaging/](./packaging/README.md) | Multi-platform bundles, signing, CI/CD |

## Version Requirements

| Component | Minimum Version |
|-----------|----------------|
| Rust | 1.95 (Edition 2024) |
| Java | 21+ (22+ recommended for FFM) |
| .NET | 8.0+ |
| Python | 3.11+ |
| Go | 1.26+ (Tier 2) |
| Erlang/OTP | 27+ (Tier 2) |
