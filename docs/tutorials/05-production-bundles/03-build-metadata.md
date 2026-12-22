# Section 3: Build Metadata

In this section, you'll add build provenance information to your bundles for traceability.

## Why Include Build Metadata?

Build metadata provides:

- **Traceability**: Know exactly which commit produced a bundle
- **Reproducibility**: Recreate builds with the same configuration
- **Debugging**: Correlate issues with specific builds
- **Compliance**: Meet audit and regulatory requirements

## Automatic Metadata Collection

By default, `rustbridge pack` (and `rustbridge bundle create`) automatically collects:

- Build timestamp
- Where it was built (`local`, or the CI system)
- Rust compiler version
- rustbridge CLI version
- Git information (if in a git repository)

`rustbridge new` doesn't create a git repository. To see the git information in this section, make one and commit your
project first:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin
git init
git add .
git commit -m "Initial commit"
```

Then build a bundle:

```bash
rustbridge pack --no-sign
```

## View Build Metadata

```bash
rustbridge bundle list --show-build target/bundle/json-plugin-0.1.0.rbp
```

Or extract and inspect the manifest directly:

```bash
unzip -p target/bundle/json-plugin-0.1.0.rbp manifest.json | jq '.build_info'
```

## Manifest Structure

The build information is stored in `manifest.json`:

```json
{
  "build_info": {
    "built_by": "local",
    "built_at": "2025-01-30T14:32:00Z",
    "host": "x86_64-unknown-linux-gnu",
    "compiler": "rustc 1.95.0",
    "rustbridge_version": "3.1.1",
    "git": {
      "commit": "a1b2c3d4e5f6789012345678901234567890abcd",
      "branch": "main",
      "tag": "v0.1.0",
      "dirty": false
    }
  }
}
```

## Disable Automatic Metadata

The `bundle create` commands on this page need your platform and library. Set them once, on Linux:

```bash
export PLUGIN_LIB=linux-x86_64:target/release/libjson_plugin.so
```

Or on macOS:

```bash
export PLUGIN_LIB=darwin-aarch64:target/release/libjson_plugin.dylib
```

Or on Windows, in Git Bash:

```bash
export PLUGIN_LIB=windows-x86_64:target/release/json_plugin.dll
```

Or on Windows, in PowerShell:

```powershell
$env:PLUGIN_LIB = "windows-x86_64:target/release/json_plugin.dll"
```

In PowerShell, write `$env:PLUGIN_LIB` where the commands below have `$PLUGIN_LIB`.

On Windows, keep the library path relative, as here. Git Bash doesn't convert a path such as `/c/...` that follows
`windows-x86_64:`, so the CLI can't find it.

For reproducible builds or privacy, skip metadata collection:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --no-metadata \
  --output json-plugin-0.1.0.rbp
```

## Git Information

### Clean vs Dirty Builds

The `dirty` flag indicates uncommitted changes:

| State | `dirty` | Meaning                              |
|-------|---------|--------------------------------------|
| Clean | `false` | Working directory matches the commit |
| Dirty | `true`  | Uncommitted changes present          |

**Best practice**: Only release bundles built from clean git state.

### Tag Detection

If the current commit has a tag, it's included:

```json
{
  "git": {
    "commit": "a1b2c3d4...",
    "tag": "v0.1.0"
  }
}
```

### Non-Git Projects

If not in a git repository, the `git` section is omitted:

```json
{
  "build_info": {
    "built_by": "local",
    "built_at": "2025-01-30T14:32:00Z",
    "host": "x86_64-unknown-linux-gnu",
    "compiler": "rustc 1.95.0",
    "rustbridge_version": "3.1.1"
  }
}
```

## Custom Metadata

The `--metadata` flag lets you add arbitrary key/value pairs for informational purposes. This is useful for data that
rustbridge can't automatically detect, like source repository URLs.

### Adding Repository URL

Since git doesn't inherently know the remote URL (you might have multiple remotes, or build from a tarball), you can
explicitly add it:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --metadata repository=https://github.com/jrobhoward/rustbridge \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

### Multiple Custom Fields

You can add any key/value pairs that are useful for your workflow:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --metadata repository=https://github.com/jrobhoward/rustbridge \
  --metadata ci_job_id=12345 \
  --metadata pipeline=release \
  --output json-plugin-0.1.0.rbp
```

### Custom Metadata in Manifest

Custom metadata appears in `build_info.custom`:

```json
{
  "build_info": {
    "built_at": "2025-01-30T14:32:00Z",
    "host": "x86_64-unknown-linux-gnu",
    "compiler": "rustc 1.95.0",
    "git": {
      "commit": "a1b2c3d4...",
      "branch": "main"
    },
    "custom": {
      "repository": "https://github.com/jrobhoward/rustbridge",
      "ci_job_id": "12345",
      "pipeline": "release"
    }
  }
}
```

### Viewing Custom Metadata

```bash
rustbridge bundle list --show-build json-plugin-0.1.0.rbp
```

```
Build Info:
  Built by: local
  Built at: 2025-01-30T14:32:00Z
  Host: x86_64-unknown-linux-gnu
  Compiler: rustc 1.95.0
  Git commit: a1b2c3d4...
  Git branch: main
  Git tag: v0.1.0
  Dirty: false
  Custom metadata:
    repository: https://github.com/jrobhoward/rustbridge
    ci_job_id: 12345
    pipeline: release
```

`Git tag` appears only if the commit has a tag. The custom keys can be listed in any order.

> **Note**: Custom metadata is purely informational. rustbridge doesn't validate or use these values—they're for your
> own documentation and tooling purposes.

## Variant-Specific Build Info

Each library variant can also have its own build metadata, in a free-form `build` field. The CLI doesn't write it:
tools that build bundles with the Rust `rustbridge-bundle` crate can set it with
`BundleBuilder::add_library_variant_with_build`. (`rustbridge bundle combine` does give each variant its own copy of
the `build_info` from the bundle it came from: see [Chapter 6](../06-cross-compilation/02-native-toolchains.md).) In the
manifest, `build` looks like this:

```json
{
  "platforms": {
    "linux-x86_64": {
      "variants": {
        "release": {
          "library": "lib/linux-x86_64/release/libplugin.so",
          "checksum": "sha256:...",
          "build": {
            "profile": "release",
            "opt_level": "3",
            "lto": true,
            "features": [
              "json"
            ]
          }
        },
        "debug": {
          "library": "lib/linux-x86_64/debug/libplugin.so",
          "checksum": "sha256:...",
          "build": {
            "profile": "debug",
            "opt_level": "0",
            "debug_assertions": true
          }
        }
      }
    }
  }
}
```

## Accessing Metadata in Consumer Code

### Java

```java
try (var loader = BundleLoader.builder()
        .bundlePath("json-plugin-0.1.0.rbp")
        .verifySignatures(false)
        .build()) {

    var buildInfo = loader.getBuildInfo();
    if (buildInfo != null) {
        System.out.println("Built at: " + buildInfo.builtAt());
        System.out.println("Compiler: " + buildInfo.compiler());

        if (buildInfo.git() != null) {
            System.out.println("Git commit: " + buildInfo.git().commit());
            System.out.println("Git branch: " + buildInfo.git().branch());
        }
    }
}
```

### Python

```python
from rustbridge import BundleLoader

loader = BundleLoader(verify_signatures=False)
build_info = loader.get_build_info("json-plugin-0.1.0.rbp")

if build_info:
    print(f"Built at: {build_info.built_at}")
    print(f"Compiler: {build_info.compiler}")

    if build_info.git:
        print(f"Git commit: {build_info.git.commit}")
        print(f"Git branch: {build_info.git.branch}")
```

## JSON Output for Scripting

Since bundles are ZIP archives, you can extract the manifest directly:

```bash
unzip -p json-plugin-0.1.0.rbp manifest.json | jq '.build_info'
```

```json
{
  "built_by": "local",
  "built_at": "2025-01-30T14:32:00Z",
  "host": "x86_64-unknown-linux-gnu",
  "compiler": "rustc 1.95.0",
  "rustbridge_version": "3.1.1",
  "git": {
    "commit": "a1b2c3d4e5f6789012345678901234567890abcd",
    "branch": "main",
    "dirty": false
  },
  "custom": {
    "repository": "https://github.com/jrobhoward/rustbridge",
    "ci_job_id": "12345"
  }
}
```

## Plugin License File

The `--license` flag lets you include your plugin's own LICENSE file in the bundle. This is separate from:

- The manifest's optional `plugin.license` field, an SPDX identifier. `pack` and `bundle create` don't set it
- Third-party notices (`--notices`)
- Dependency license info in the SBOM

### Including Your License

`rustbridge new` doesn't create a `LICENSE` file, so add one to the project first, such as the text of the MIT or
Apache-2.0 license. Then:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --license LICENSE \
  --metadata repository=https://github.com/jrobhoward/rustbridge \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

The license file is stored in `legal/LICENSE` within the bundle:

```
json-plugin-0.1.0.rbp
├── manifest.json
├── legal/
│   └── LICENSE               ← Your plugin's license
├── lib/
│   └── linux-x86_64/
│       └── release/
│           └── libjson_plugin.so
└── ...
```

### Manifest Structure

The license file path is recorded in the manifest:

```json
{
  "plugin": {
    "name": "json-plugin",
    "version": "0.1.0"
  },
  "license_file": "legal/LICENSE"
}
```

### Accessing the License Programmatically

Since bundles are ZIP archives, you can extract the license file directly:

```bash
# Extract the license file
unzip -p json-plugin-0.1.0.rbp legal/LICENSE

# Or check if it exists and extract
unzip -l json-plugin-0.1.0.rbp | grep -q "legal/LICENSE" && \
  unzip -p json-plugin-0.1.0.rbp legal/LICENSE
```

#### Java

```java
import java.util.zip.ZipFile;
import java.util.zip.ZipEntry;

try (var zipFile = new ZipFile("json-plugin-0.1.0.rbp")) {
    ZipEntry licenseEntry = zipFile.getEntry("legal/LICENSE");
    if (licenseEntry != null) {
        try (var stream = zipFile.getInputStream(licenseEntry)) {
            String licenseText = new String(stream.readAllBytes());
            System.out.println(licenseText);
        }
    }
}
```

#### Python

```python
import zipfile

with zipfile.ZipFile("json-plugin-0.1.0.rbp", "r") as zf:
    try:
        license_text = zf.read("legal/LICENSE").decode("utf-8")
        print(license_text)
    except KeyError:
        print("No license file in bundle")
```

### When to Use

| Flag        | Purpose                 | Content                                                |
|-------------|-------------------------|--------------------------------------------------------|
| `--license` | Plugin's own license    | Full license text (MIT, Apache-2.0, proprietary, etc.) |
| `--notices` | Third-party attribution | Apache NOTICE-style acknowledgments                    |
| `--sbom`    | Dependency inventory    | CycloneDX/SPDX with dependency licenses                |

> **Best practice**: Include `--license` for both open-source and proprietary plugins to make licensing terms clear to
> consumers.

## Summary

You've learned to:

- Understand automatic build metadata collection
- View metadata with `rustbridge bundle list --show-build`
- Add custom metadata with `--metadata KEY=VALUE` (e.g., repository URL)
- Control metadata with `--no-metadata`
- Include your plugin's license with `--license`
- Access metadata programmatically in consumer code

## What's Next?

In the next section, you'll add a Software Bill of Materials (SBOM) for dependency transparency.

[Continue to Section 4: SBOM →](./04-sbom.md)
