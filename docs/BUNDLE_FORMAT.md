# .rbp Bundle Format Specification

This document specifies the rustbridge plugin bundle (`.rbp`) format for portable plugin distribution.

## Overview

A `.rbp` file is a ZIP archive containing:
- Multi-platform native libraries with variant support (release, debug, etc.)
- Manifest with metadata, checksums, and build information
- Optional schemas for message types
- Optional documentation and license notices
- Optional code signatures (minisign: Ed25519, post-quantum SLH-DSA, or both)
- Optional Software Bill of Materials (SBOM)
- Optional bridge libraries

**Bundle Version**: 1.0 / 1.1

## Archive Structure

```
my-plugin-1.0.0.rbp
├── manifest.json                    # Required: Plugin metadata
├── manifest.json.minisig            # Optional: Manifest signature (Ed25519)
├── manifest.json.minisig2           # Optional: Manifest signature (SLH-DSA)
├── lib/
│   ├── linux-x86_64/
│   │   ├── release/
│   │   │   ├── libmyplugin.so
│   │   │   ├── libmyplugin.so.minisig
│   │   │   └── libmyplugin.so.minisig2
│   │   └── debug/                   # Optional variant
│   │       └── libmyplugin.so
│   ├── linux-aarch64/
│   │   └── release/
│   │       └── libmyplugin.so
│   ├── darwin-x86_64/
│   │   └── release/
│   │       └── libmyplugin.dylib
│   ├── darwin-aarch64/
│   │   └── release/
│   │       └── libmyplugin.dylib
│   ├── windows-x86_64/
│   │   └── release/
│   │       └── myplugin.dll
│   └── windows-aarch64/
│       └── release/
│           └── myplugin.dll
├── schema/                          # Optional
│   ├── messages.json
│   └── messages.h
├── legal/                           # Optional
│   └── LICENSE                      # Plugin's own license file
├── docs/                            # Optional
│   ├── README.md
│   └── NOTICES.txt
├── sbom/                            # Optional
│   ├── sbom.cdx.json                # CycloneDX format
│   └── sbom.spdx.json               # SPDX format
```

Files must be stored uncompressed or compressed with Deflate, which is what the CLI writes.
Loaders may refuse any other compression method. The files' dates have no meaning: the CLI writes
1980-01-01.

### Size Limits

A small bundle can contain files that decompress to many gigabytes, and loaders read files into
memory before they can check them. So they refuse files larger than this, once decompressed:

| File | Limit |
|------|-------|
| `manifest.json` | 16 MiB |
| Signatures | 1 MiB each |
| Libraries and other files | 1 GiB each, unless the host sets another limit |

| Host | Set the limit for libraries and other files |
|------|---------------------------------------------|
| Rust | `BundleLoader::set_max_file_size(bytes)` in `rustbridge-bundle` |
| Java/Kotlin | `BundleLoader.builder().maxFileSize(bytes)` |
| C# | `BundleLoader.Create().WithMaxFileSize(bytes)` |
| Python | `BundleLoader(max_file_size=bytes)` |
| Go | `NewBundleLoader(WithMaxFileSize(bytes))` |

- While it reads a file, a loader can use up to about 2.5 times the file's size in memory. Set a
  lower limit if you load bundles that you do not trust.
- Java and C# cannot read a file larger than about 2 GiB, whatever the limit.
- `NativePluginLoader::load_bundle` in Rust and `rustbridge_plugin:start_link_bundle` in Erlang always
  use 1 GiB. To load a larger library, extract it first, with `rustbridge bundle extract` or the
  Rust `BundleLoader`, and load the extracted file.
- The CLI limits only the manifest and signatures.

## Manifest Schema

The `manifest.json` file describes the bundle contents:

```json
{
  "bundle_version": "1.0",
  "plugin": {
    "name": "my-plugin",
    "version": "1.0.0",
    "description": "Example plugin description",
    "authors": ["Author Name <author@example.com>"],
    "license": "MIT",
    "repository": "https://github.com/example/my-plugin"
  },
  "platforms": {
    "linux-x86_64": {
      "variants": {
        "release": {
          "library": "lib/linux-x86_64/release/libmyplugin.so",
          "checksum": "sha256:abc123def456...",
          "build": {
            "profile": "release",
            "opt_level": "3",
            "features": ["json", "binary"]
          }
        },
        "debug": {
          "library": "lib/linux-x86_64/debug/libmyplugin.so",
          "checksum": "sha256:789xyz...",
          "build": {
            "profile": "debug",
            "opt_level": "0"
          }
        }
      }
    },
    "darwin-aarch64": {
      "variants": {
        "release": {
          "library": "lib/darwin-aarch64/release/libmyplugin.dylib",
          "checksum": "sha256:..."
        }
      }
    }
  },
  "build_info": {
    "built_by": "GitHub Actions",
    "built_at": "2025-01-26T10:30:00Z",
    "host": "x86_64-unknown-linux-gnu",
    "compiler": "rustc 1.90.0",
    "rustbridge_version": "0.2.0",
    "git": {
      "commit": "a1b2c3d4e5f6",
      "branch": "main",
      "tag": "v1.0.0",
      "dirty": false
    },
    "custom": {
      "repository": "https://github.com/example/my-plugin",
      "ci_job_id": "12345"
    }
  },
  "sbom": {
    "cyclonedx": "sbom/sbom.cdx.json",
    "spdx": "sbom/sbom.spdx.json"
  },
  "schema_checksum": "sha256:combined_hash_of_all_schemas",
  "notices": "docs/NOTICES.txt",
  "license_file": "legal/LICENSE",
  "public_key": "RWTxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  "slh_dsa_public_key": "U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  "api": {
    "min_rustbridge_version": "1.0.0",
    "transports": ["json", "cstruct"],
    "messages": [...]
  },
  "schemas": {
    "json_schema": {
      "path": "schema/messages.json",
      "format": "json-schema-draft-07",
      "checksum": "sha256:..."
    }
  }
}
```

## Variants

Each platform contains one or more **variants** of the native library. This allows a single bundle to include release builds, debug builds, builds with different feature flags, or builds from different compilers.

### Variant Rules

| Rule | Description |
|------|-------------|
| `release` is mandatory | Every platform must have a `release` variant |
| `release` is the default | Loaders use `release` unless explicitly told otherwise |
| Other variants are optional | Add `debug`, `nightly`, `opt-size`, etc. as needed |
| Variant names | Lowercase alphanumeric with hyphens (e.g., `release`, `debug`, `nightly-experimental`) |

### Variant Structure

Each variant contains:

| Field | Required | Description |
|-------|----------|-------------|
| `library` | Yes | Relative path to the library within the bundle. New bundles cannot contain, and loaders do not extract, a library whose path has a `:` |
| `checksum` | Yes | SHA256 checksum (format: `sha256:hexdigest`) |
| `build` | No | Build metadata (flexible JSON object) |
| `build_info` | No | Variant-level build info (v1.1, overrides top-level) |
| `sbom` | No | Variant-level SBOM paths (v1.1, overrides top-level) |
| `schema_checksum` | No | Variant-level schema checksum (v1.1, overrides top-level) |
| `schemas` | No | Variant-level schema files (v1.1, overrides top-level) |

### Build Metadata (Flexible Schema)

The `build` field accepts **any JSON object** to support different toolchains:

```json
{
  "variants": {
    "release": {
      "library": "lib/linux-x86_64/release/libplugin.so",
      "checksum": "sha256:...",
      "build": {
        "profile": "release",
        "opt_level": "3",
        "features": ["json", "binary"],
        "lto": true
      }
    }
  }
}
```

**For Rust projects**, common fields include:
- `profile` - Build profile (release, debug)
- `opt_level` - Optimization level (0, 1, 2, 3, s, z)
- `features` - Enabled cargo features
- `lto` - Link-time optimization enabled

**For Go projects**:
- `go_version` - Go compiler version
- `go_tags` - Build tags
- `cgo` - CGO enabled

**For C/C++ projects**:
- `compiler` - Compiler used (gcc, clang, msvc)
- `cflags` - Compiler flags
- `ldflags` - Linker flags

**For any project**:
- `notes` - Freeform build notes

## Build Information

The optional `build_info` section provides traceability for the bundle:

```json
{
  "build_info": {
    "built_by": "GitHub Actions",
    "built_at": "2025-01-26T10:30:00Z",
    "host": "x86_64-unknown-linux-gnu",
    "compiler": "rustc 1.90.0",
    "rustbridge_version": "0.2.0",
    "git": {
      "commit": "a1b2c3d4e5f6789012345678901234567890abcd",
      "branch": "main",
      "tag": "v1.0.0",
      "dirty": false
    }
  }
}
```

### Build Info Fields

| Field | Required | Description |
|-------|----------|-------------|
| `built_by` | No | Builder identity (username, CI system) |
| `built_at` | No | Build timestamp (ISO 8601) |
| `host` | No | Host platform that built the bundle |
| `compiler` | No | Compiler version |
| `rustbridge_version` | No | rustbridge CLI version used |
| `git` | No | Git repository information |
| `custom` | No | Arbitrary key/value metadata (see below) |

### Custom Metadata

The `custom` field accepts arbitrary key/value pairs for informational purposes:

```json
{
  "build_info": {
    "custom": {
      "repository": "https://github.com/example/my-plugin",
      "ci_job_id": "12345",
      "pipeline": "release"
    }
  }
}
```

Use this for data that rustbridge can't automatically detect, such as:
- Source repository URL (git remotes aren't captured automatically)
- CI/CD job identifiers
- Custom build tags or labels

Add custom metadata with the `--metadata` flag:

```bash
rustbridge bundle create \
  --name my-plugin --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so \
  --metadata repository=https://github.com/example/my-plugin \
  --metadata ci_job_id=12345 \
  --output my-plugin-1.0.0.rbp
```

### Git Information

The `git` section is **optional** - omit it entirely if not using git:

| Field | Required | Description |
|-------|----------|-------------|
| `commit` | Yes* | Full or short commit hash (*required if `git` section present) |
| `branch` | No | Branch name |
| `tag` | No | Git tag if on a tagged commit |
| `dirty` | No | `true` if working directory had uncommitted changes |

## Software Bill of Materials (SBOM)

Bundles can include SBOM files for dependency transparency:

```json
{
  "sbom": {
    "cyclonedx": "sbom/sbom.cdx.json",
    "spdx": "sbom/sbom.spdx.json"
  }
}
```

Both formats can be included simultaneously. Supported formats:
- **CycloneDX** 1.5 (JSON) - `sbom/sbom.cdx.json`
- **SPDX** 2.3 (JSON) - `sbom/sbom.spdx.json`

## License Files

Bundles support two types of license files:

| Field | Path | Purpose |
|-------|------|---------|
| `notices` | `docs/NOTICES.txt` | Third-party attribution (Apache NOTICE-style) |
| `license_file` | `legal/LICENSE` | Plugin's own license text |

### Plugin License

Include your plugin's license file with `--license`:

```bash
rustbridge bundle create \
  --name my-plugin --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so \
  --license LICENSE \
  --output my-plugin-1.0.0.rbp
```

The manifest records the path:

```json
{
  "license_file": "legal/LICENSE"
}
```

### Third-Party Notices

Include attribution notices with `--notices`:

```bash
rustbridge bundle create \
  --name my-plugin --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so \
  --notices NOTICES.txt \
  --output my-plugin-1.0.0.rbp
```

## Schema Checksum

The `schema_checksum` field contains a combined hash of all schema files, for comparing the schemas of bundles:

```json
{
  "schema_checksum": "sha256:abc123..."
}
```

This checksum is computed by hashing the concatenation of all schema file checksums in sorted order.

## Required Fields

| Field | Type | Description |
|-------|------|-------------|
| `bundle_version` | string | Bundle format version ("1.0" or "1.1") |
| `plugin.name` | string | Plugin identifier (lowercase, hyphens allowed) |
| `plugin.version` | string | Semantic version (e.g., "1.0.0") |
| `platforms` | object | Map of platform keys to variant info |
| `platforms.{key}.variants.release` | object | Release variant (mandatory for each platform) |

## Optional Fields

| Field | Type | Description |
|-------|------|-------------|
| `plugin.description` | string | Human-readable description |
| `plugin.authors` | string[] | List of authors |
| `plugin.license` | string | SPDX license identifier |
| `plugin.repository` | string | Source repository URL |
| `build_info` | object | Build metadata and provenance |
| `sbom` | object | Paths to SBOM files |
| `schema_checksum` | string | Combined hash of schema files |
| `notices` | string | Path to third-party license notices file |
| `license_file` | string | Path to the plugin's own license file |
| `public_key` | string | Minisign Ed25519 public key the bundle was signed with (not proof of who signed it, see [Trust Model](#trust-model)) |
| `slh_dsa_public_key` | string | Minisign SLH-DSA public key the bundle was signed with (rustbridge 3.1 and later; not proof of who signed it) |
| `api` | object | API metadata including message definitions |
| `schemas` | object | Schema file references, by schema name. A name is a file name, or a relative path with `/`, such as `v1/messages.h`. New bundles cannot contain, and loaders do not extract, a schema whose name has an empty, `.` or `..` part, a `:` or a NUL character |
| `bridges` | object | Bridge libraries |

## Platform Support

### Platform Keys

Platform keys follow the pattern: `{os}-{arch}`

| Platform | Key | Library Name | Notes |
|----------|-----|--------------|-------|
| Linux x86_64 | `linux-x86_64` | `lib{name}.so` | Most common server/desktop |
| Linux ARM64 | `linux-aarch64` | `lib{name}.so` | Raspberry Pi, AWS Graviton |
| macOS Intel | `darwin-x86_64` | `lib{name}.dylib` | Older Macs |
| macOS Apple Silicon | `darwin-aarch64` | `lib{name}.dylib` | M-series Macs |
| Windows x64 | `windows-x86_64` | `{name}.dll` | No `lib` prefix |
| Windows ARM64 | `windows-aarch64` | `{name}.dll` | Surface Pro X, etc. |
| FreeBSD x86_64 | `freebsd-x86_64` | `lib{name}.so` | Rust and Python hosts only, not tested in CI |

Loaders ignore platforms that they don't know. Before Rust 3.0 and Erlang 2.0, those hosts refuse to open a bundle that has one, so leave FreeBSD out of bundles for them.

### Library Naming Conventions

- **Unix** (Linux, macOS): Libraries use `lib` prefix: `libmyplugin.so`, `libmyplugin.dylib`
- **Windows**: No prefix: `myplugin.dll`

### Platform Detection

The bundle loader automatically detects the current platform:

```python
# Python example
platform_key = f"{os_name}-{arch}"  # e.g., "linux-x86_64"
```

```java
// Java example
String platformKey = String.format("%s-%s",
    System.getProperty("os.name").toLowerCase().contains("linux") ? "linux" : ...,
    System.getProperty("os.arch").equals("amd64") ? "x86_64" : ...
);
```

## Code Signing (Optional)

Bundles support code signing using [minisign](https://jedisct1.github.io/minisign/) to show who made a bundle and that it has not been changed.

### Algorithms

| Algorithm | Minisign | Signature files | Public keys start with | Loaders |
|-----------|----------|-----------------|------------------------|---------|
| Ed25519 | 1 | `.minisig` | `RW` | All |
| SLH-DSA-SHA2-128s (post-quantum, FIPS 205) | 2 | `.minisig2` | `U0` | Rust 3.1, Java/Kotlin, C# and Python 2.1, Go v0.12, Erlang 2.1 and later |

A bundle can be signed with either algorithm or with both. Signing with both keeps the bundle
loadable by older loaders, which check the Ed25519 signatures and ignore the SLH-DSA ones,
while newer loaders can be given the SLH-DSA key.

### Signature Files

Each signed file has a signature file next to it, named after the file and the algorithm:

| File | Signs |
|------|-------|
| `manifest.json.minisig` / `manifest.json.minisig2` | `manifest.json` |
| `lib/{platform}/{variant}/{library}.minisig` / `.minisig2` | The native library |

A bundle signed with an algorithm has a signature of that algorithm for the manifest and for
every library.

Schemas are covered through the manifest: it records a checksum for each schema, which loaders
check when they read one. The SBOM, notices and license files are not covered. The manifest
records only their paths, so a loader cannot tell if they were changed.

### Public Keys in Manifest

The manifest names the keys the bundle was signed with, one field per algorithm:

```json
{
  "public_key": "RWTxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  "slh_dsa_public_key": "U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
}
```

`public_key` is always an Ed25519 key and `slh_dsa_public_key` always an SLH-DSA key. Each is
present only if the bundle has signatures of that algorithm. These keys are not proof of who
signed the bundle: see the [Trust Model](#trust-model).

### Signature File Format

Both formats are text, one item per line. Lines end with LF or CRLF, and the last line ending
is optional.

**Ed25519 (`.minisig`)**, four lines:

```
untrusted comment: <text>
base64("ED" || key_id || signature)
trusted comment: <text>
base64(global_signature)
```

- `signature` (64 bytes) is Ed25519 over the BLAKE2b-512 hash of the file
- `global_signature` (64 bytes) is Ed25519 over `signature` followed by the trusted comment's
  text

**SLH-DSA (`.minisig2`)**, three lines:

```
untrusted comment: <text>
base64("SL" || key_id || signature)
trusted comment: <text>
```

- `signature` (7856 bytes) is SLH-DSA-SHA2-128s in pure mode, with the context string
  `minisign`, over the SHA-256 hash of the file followed by the trusted comment's text. The
  trusted comment is covered by this signature, so there is no global signature line

In both, `key_id` is 8 bytes, and the trusted comment's text is everything after
`trusted comment: `, exactly as written.

A public key is `base64(algorithm || key_id || key)`: `"Ed"` and a 32-byte Ed25519 key, or
`"SL"` and a 32-byte SLH-DSA key.

### Verification Rules

Every loader accepts and rejects the same signature files. A signature is valid only if:

- The file has exactly the lines shown above for its format: no blank or extra lines, and no
  carriage return other than in a CRLF line ending
- The file is valid UTF-8
- The comment lines start with `untrusted comment: ` and `trusted comment: `, and contain no
  ASCII control characters (0x00–0x1F and 0x7F) other than tab. Other text, including
  non-ASCII, is allowed
- The base64 lines use the standard alphabet with padding, with no spaces and no unused bits set
- The decoded lengths are exact: 74 bytes (Ed25519) or 7866 bytes (SLH-DSA) for the signature
  line, and 64 bytes for the global signature
- The signature algorithm matches the key: `ED` for an Ed25519 key, `SL` for an SLH-DSA key.
  Legacy Ed25519 signatures (`Ed`, not hashed first) are rejected
- The key ID matches the public key's
- The signature, and for Ed25519 the global signature, verify

Spaces and line endings around a public key are ignored.

A loader must verify the same bytes that it then uses. If it reads a file from the bundle again,
another program may have changed it in between.

### Trust Model

To know who made a bundle, the host must verify it with a public key it got from
somewhere other than the bundle, such as the publisher's website or the host's own
configuration.

The keys in the manifest cannot be used for this. Anyone can change a bundle,
sign it with their own key and put that key in the manifest. Verifying against them only
detects accidental corruption.

The Rust loader makes the choice explicit with `SignatureCheck`:

| Value | Accepts | Checks |
|-------|---------|--------|
| `TrustedKey(key)` | Bundles signed with `key` | The signatures of the key's algorithm: `.minisig` for an `RW...` key, `.minisig2` for a `U0...` key. Signatures of the other algorithm are ignored |
| `EmbeddedKeyIntegrityOnly` | Bundles signed with any key, if they are not corrupted | Every algorithm the manifest has a key for. Fails if it has none |
| `Skip` | Any bundle, signed or not | Nothing |

A bundle without a signature for the trusted key's algorithm is rejected.

### Creating Signed Bundles

```bash
# Generate a key pair (one-time). SLH-DSA by default; add --algorithm ed25519 for Ed25519.
# Writes the secret key and, next to it, the public key (signing.pub).
rustbridge keygen --output signing.key

# Sign files during bundle creation
rustbridge bundle create \
  --name my-plugin \
  --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so \
  --sign-key signing.key \
  --output my-plugin-1.0.0.rbp
```

To sign with both algorithms, give `--sign-key` twice, once with each kind of key:

```bash
rustbridge keygen --output slh-dsa.key
rustbridge keygen --algorithm ed25519 --output ed25519.key

rustbridge pack --sign-key slh-dsa.key --sign-key ed25519.key
```

`RUSTBRIDGE_SIGNING_KEY_PASSWORD` is used for every key given. Without it, the CLI asks for each
key's password.

### Verifying Signatures

The Java, Kotlin, C#, Python, Go and Erlang loaders verify signatures by default, and need a
trusted public key to do it. Without one, loading fails. See the [Trust Model](#trust-model).
The trusted key can be an Ed25519 (`RW...`) or an SLH-DSA (`U0...`) key.

| Language | Trusted key | No verification (testing only) | Key inside the bundle (integrity only) |
|----------|-------------|--------------------------------|----------------------------------------|
| Java/Kotlin | `.trustedPublicKey("U0...")` | `.verifySignatures(false)` | `.embeddedKeyIntegrityOnly(true)` |
| C# | `.WithTrustedPublicKey("U0...")` | `.WithSignatureVerification(false)` | `.WithEmbeddedKeyIntegrityOnly(true)` |
| Python | `trusted_public_key="U0..."` | `verify_signatures=False` | `embedded_key_integrity_only=True` |
| Go | `WithTrustedPublicKey("U0...")` | `WithVerifySignatures(false)` | `WithEmbeddedKeyIntegrityOnly()` |
| Erlang | `trusted_public_key => <<"U0...">>` | `verify_signatures => false` | `embedded_key_integrity_only => true` |

In Rust, `load_bundle` and the other bundle functions take a `SignatureCheck`.

```python
from rustbridge import BundleLoader

loader = BundleLoader(trusted_public_key="U0...")
plugin = loader.load("my-plugin-1.0.0.rbp")
```

```java
try (var loader = BundleLoader.builder()
        .bundlePath("my-plugin-1.0.0.rbp")
        .trustedPublicKey("U0...")
        .build()) {
    Path library = loader.extractLibrary();
}
```

## Schema Embedding

### JSON Schema

Embed JSON Schema definitions for type-safe message handling:

```json
{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "definitions": {
    "EchoRequest": {
      "type": "object",
      "properties": {
        "message": { "type": "string" }
      },
      "required": ["message"]
    },
    "EchoResponse": {
      "type": "object",
      "properties": {
        "message": { "type": "string" },
        "length": { "type": "integer" }
      },
      "required": ["message", "length"]
    }
  }
}
```

### C Header

For binary transport, embed C headers with struct definitions:

```c
#ifndef MESSAGES_H
#define MESSAGES_H

#include <stdint.h>

#define MSG_ECHO 1
#define MSG_GREET 2

typedef struct {
    uint8_t version;
    uint8_t _reserved[3];
    uint8_t message[256];
    uint32_t message_len;
} EchoRequest;

typedef struct {
    uint8_t version;
    uint8_t _reserved[3];
    uint8_t message[256];
    uint32_t message_len;
    uint32_t length;
} EchoResponse;

#endif
```

## API Metadata

The `api` section describes the plugin's message interface:

### Message Definitions

```json
{
  "api": {
    "min_rustbridge_version": "1.0.0",
    "transports": ["json", "cstruct"],
    "messages": [
      {
        "type_tag": "echo",
        "message_id": 1,
        "description": "Echo a message back with its length",
        "transport": ["json", "cstruct"],
        "request_schema": "schema/messages.json#/definitions/EchoRequest",
        "response_schema": "schema/messages.json#/definitions/EchoResponse",
        "cstruct_request": "EchoRequest",
        "cstruct_response": "EchoResponse"
      }
    ]
  }
}
```

### Message Fields

| Field | Type | Description |
|-------|------|-------------|
| `type_tag` | string | JSON transport message identifier |
| `message_id` | integer | Binary transport message identifier |
| `description` | string | Human-readable description |
| `transport` | string[] | Supported transports: "json", "cstruct" |
| `request_schema` | string | JSON Schema reference for request |
| `response_schema` | string | JSON Schema reference for response |
| `cstruct_request` | string | C struct name for binary request |
| `cstruct_response` | string | C struct name for binary response |

## Bundle Loading Flow

```mermaid
flowchart TD
    A[Open .rbp file] --> B[Parse manifest.json]
    B --> C{Verify signatures?}
    C -->|Yes| D[Verify manifest signature]
    D --> E{Valid?}
    E -->|No| F[Reject bundle]
    E -->|Yes| G[Detect current platform]
    C -->|No| G
    G --> H{Platform in manifest?}
    H -->|No| I[Error: unsupported platform]
    H -->|Yes| J[Select variant]
    J --> K[Extract library to temp]
    K --> L[Verify library checksum]
    L --> M{Checksum valid?}
    M -->|No| N[Error: corrupted library]
    M -->|Yes| O{Verify library signature?}
    O -->|Yes| P[Verify .minisig or .minisig2]
    O -->|No| Q[Load library]
    P --> R{Valid?}
    R -->|No| S[Reject library]
    R -->|Yes| Q
    Q --> T[Call plugin_init]
    T --> U[Plugin ready]
```

## Creating Bundles

### Using rustbridge CLI

```bash
# Single platform, release only (default)
rustbridge bundle create \
  --name my-plugin \
  --version 1.0.0 \
  --lib linux-x86_64:target/release/libmyplugin.so \
  --output my-plugin-1.0.0.rbp

# With debug variant
rustbridge bundle create \
  --name my-plugin \
  --version 1.0.0 \
  --lib linux-x86_64:release:target/release/libmyplugin.so \
  --lib linux-x86_64:debug:target/debug/libmyplugin.so \
  --output my-plugin-1.0.0.rbp

# Multi-platform with SBOM
rustbridge bundle create \
  --name my-plugin \
  --version 1.0.0 \
  --lib linux-x86_64:target/x86_64-unknown-linux-gnu/release/libmyplugin.so \
  --lib darwin-aarch64:target/aarch64-apple-darwin/release/libmyplugin.dylib \
  --lib windows-x86_64:target/x86_64-pc-windows-msvc/release/myplugin.dll \
  --schema schema/messages.json \
  --sbom cyclonedx,spdx \
  --notices NOTICES.txt \
  --sign-key signing.key \
  --output my-plugin-1.0.0.rbp
```

### Combining Bundles

Merge multiple single-platform bundles into one multi-platform bundle:

```bash
rustbridge bundle combine \
  --output combined.rbp \
  --sign-key signing.key \
  linux-only.rbp macos-only.rbp windows-only.rbp
```

By default, combining fails if the schema files differ:

```bash
# Warn instead of error
rustbridge bundle combine --schema-mismatch warn ...

# Skip schema check
rustbridge bundle combine --schema-mismatch ignore ...
```

### Slimming Bundles

Extract a subset of platforms/variants from a larger bundle:

```bash
rustbridge bundle slim \
  --input developer.rbp \
  --output production.rbp \
  --platforms linux-x86_64,darwin-aarch64 \
  --variants release \
  --exclude-docs \
  --sign-key signing.key
```

### Inspecting Bundles

```bash
# List contents
rustbridge bundle list my-plugin-1.0.0.rbp

# With build metadata and every variant
rustbridge bundle list --show-build --show-variants my-plugin-1.0.0.rbp

# The manifest itself, as JSON for scripting
unzip -p my-plugin-1.0.0.rbp manifest.json
```

## Loading Bundles

### Default Behavior

All loaders automatically select the `release` variant. These examples use a Python, Java or C#
`loader` set up with a trusted key, as in [Verifying Signatures](#verifying-signatures):

```python
# Python
plugin = loader.load("plugin.rbp")
```

```java
// Java
Path library = loader.extractLibrary();
Plugin plugin = FfmPluginLoader.load(library.toString());
```

```csharp
// C#
var library = loader.ExtractLibrary();
using var plugin = NativePluginLoader.Load(library);
```

### Selecting a Variant

To load a specific variant (e.g., debug):

```python
# Python
plugin = loader.load_variant_with_config("plugin.rbp", "debug", PluginConfig.defaults())
```

```java
// Java
Path library = loader.extractLibrary("linux-x86_64", "debug", outputDir);
```

```csharp
// C#
var library = loader.ExtractLibrary("linux-x86_64", "debug", outputDir);
```

### Listing Available Variants

```python
# Python
variants = loader.list_variants("plugin.rbp", "linux-x86_64")
# Returns: ["release", "debug"]
```

```java
// Java
List<String> variants = loader.listVariants("linux-x86_64");
```

## For Non-Rust Developers

The `.rbp` bundle format is language-agnostic. You can create bundles manually or with tooling in any language.

### Manual Bundle Creation

1. Create a ZIP archive with the required structure
2. Write a `manifest.json` with at least:
   - `bundle_version`: `"1.0"`
   - `plugin.name` and `plugin.version`
   - `platforms` with at least one platform containing a `release` variant
3. Compute SHA256 checksums for each library
4. Optionally sign the manifest and each library with minisign, writing `.minisig` (Ed25519) or
   `.minisig2` (SLH-DSA) files, and add the public keys to the manifest (see [Code Signing](#code-signing-optional))

### Required FFI Symbols

Your shared library must export these C-ABI symbols:

| Symbol | Signature | Description |
|--------|-----------|-------------|
| `plugin_init` | `fn(*const PluginConfig) -> i32` | Initialize plugin |
| `plugin_shutdown` | `fn() -> i32` | Shutdown plugin |
| `plugin_send` | `fn(*const u8, usize, *mut FfiBuffer) -> i32` | Send message |
| `plugin_free_buffer` | `fn(*mut FfiBuffer)` | Free response buffer |

See [FFI.md](./FFI.md) for detailed type definitions.

### Example: Go Plugin

```go
package main

import "C"

//export plugin_init
func plugin_init(config *C.PluginConfig) C.int {
    // Initialize
    return 0
}

//export plugin_shutdown
func plugin_shutdown() C.int {
    // Cleanup
    return 0
}

// ... other exports
```

Build and package:

```bash
go build -buildmode=c-shared -o libmyplugin.so

# Create manifest.json manually
# Compute checksum: sha256sum libmyplugin.so
# Create ZIP archive with correct structure
```

## Bundle Version 1.1: Variant-Level Metadata

Version 1.1 extends each variant with optional `build_info`, `sbom`, `schema_checksum`, and `schemas` fields. These override the corresponding top-level manifest values when present.

### When is v1.1 Used?

Version 1.1 is set automatically by `rustbridge bundle combine` when combining bundles from different build environments. Each source bundle's build provenance flows to its variants, since no single build produced the combined artifact.

Single-build bundles created by `rustbridge pack` remain v1.0.

### Resolution Rules

When a loader needs `build_info` (or `sbom`, `schemas`, `schema_checksum`) for a specific platform/variant:

1. Check the variant's own `build_info` field
2. If absent, fall back to the top-level manifest `build_info`
3. If both are absent, return `None`/`null`

### Example: Combined Bundle Manifest

```json
{
  "bundle_version": "1.1",
  "plugin": {
    "name": "my-plugin",
    "version": "1.0.0"
  },
  "platforms": {
    "linux-x86_64": {
      "variants": {
        "release": {
          "library": "lib/linux-x86_64/release/libmyplugin.so",
          "checksum": "sha256:abc123...",
          "build_info": {
            "built_by": "GitHub Actions (Linux runner)",
            "built_at": "2026-02-14T10:00:00Z",
            "host": "x86_64-unknown-linux-gnu",
            "compiler": "rustc 1.90.0",
            "git": {
              "commit": "a1b2c3d4",
              "branch": "main"
            }
          }
        }
      }
    },
    "darwin-aarch64": {
      "variants": {
        "release": {
          "library": "lib/darwin-aarch64/release/libmyplugin.dylib",
          "checksum": "sha256:def456...",
          "build_info": {
            "built_by": "GitHub Actions (macOS runner)",
            "built_at": "2026-02-14T10:05:00Z",
            "host": "aarch64-apple-darwin",
            "compiler": "rustc 1.90.0",
            "git": {
              "commit": "a1b2c3d4",
              "branch": "main"
            }
          }
        }
      }
    }
  }
}
```

Note: The top-level `build_info` is absent in combined bundles because no single build produced the combined artifact.

### Backward Compatibility

- v1.0 bundles are fully compatible: the new variant fields are absent, so loaders always fall back to top-level values.
- Older loaders that don't understand v1.1 will ignore the new variant fields (per the forward compatibility rule below), but will reject `bundle_version: "1.1"` if they validate strictly. Updated loaders accept both "1.0" and "1.1".

## Version Compatibility

### Bundle Format Versions

| Version | Changes | Min rustbridge |
|---------|---------|----------------|
| 1.0 | Multi-variant support, build_info, SBOM, schema_checksum | 0.2.0 |
| 1.1 | Variant-level build_info, sbom, schema_checksum, schemas | 0.9.2 |

### Forward Compatibility

- Bundle loaders SHOULD ignore unknown fields in the manifest
- Bundle loaders MUST accept both `"1.0"` and `"1.1"` as valid `bundle_version` values, and refuse any other value
- Bundle loaders SHOULD warn about `min_rustbridge_version` mismatches
- Bundle loaders MUST ignore files they don't use, such as `.minisig2` files in loaders that
  verify only Ed25519

SLH-DSA signatures (rustbridge 3.1) did not change `bundle_version`: the `.minisig2` files and
the `slh_dsa_public_key` field are optional, and older loaders ignore them.

## Related Documentation

- [TRANSPORT.md](./TRANSPORT.md) - JSON and binary transport details
- [GETTING_STARTED.md](./GETTING_STARTED.md) - Creating your first bundle
- [MEMORY_MODEL.md](./MEMORY_MODEL.md) - Memory ownership patterns
