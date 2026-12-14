# Section 4: SBOM (Software Bill of Materials)

In this section, you'll add a Software Bill of Materials to your bundle for dependency transparency and compliance.

## What is SBOM?

A Software Bill of Materials (SBOM) is a formal record of all components in your software:

- Direct dependencies
- Transitive dependencies
- Versions and licenses
- Known vulnerabilities (optional)

## Why Include SBOM?

- **Security**: Identify vulnerable dependencies
- **Compliance**: Meet regulatory requirements (US Executive Order 14028, EU CRA)
- **Supply Chain**: Understand what's in your software
- **License Audit**: Track open-source license obligations

## Supported Formats

rustbridge supports two industry-standard SBOM formats:

| Format                              | File             | Use Case                                 |
|-------------------------------------|------------------|------------------------------------------|
| [CycloneDX](https://cyclonedx.org/) | `sbom.cdx.json`  | Security-focused, vulnerability tracking |
| [SPDX](https://spdx.dev/)           | `sbom.spdx.json` | License-focused, compliance              |

## Generate SBOM for Rust Projects

### Using cargo-sbom (CycloneDX)

Install the tool:

```bash
cargo install cargo-sbom
```

Generate SBOM:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin
cargo sbom --output-format cyclone_dx_json_1_6 > sbom.cdx.json
```

> **Note**: Use `cargo sbom --help` to see all available formats. CycloneDX 1.6 is recommended.

> **Windows**: In Windows PowerShell 5.1, `>` saves the SBOM as UTF-16, which other tools can't read from the bundle. Run the command through cmd instead, here and below: `cmd /c "cargo sbom --output-format cyclone_dx_json_1_6 > sbom.cdx.json"`. Git Bash and PowerShell 7 save it correctly.

> **Note**: The SBOM can contain your name, as its author. Check it before you publish the bundle.

### Using cargo-sbom (SPDX)

`cargo-sbom` can also generate SPDX format (it's actually the default):

```bash
cargo sbom --output-format spdx_json_2_3 > sbom.spdx.json
```

> **Note**: You only need `cargo-sbom` installed—it supports both CycloneDX and SPDX formats.

## Include SBOM in Bundle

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

Or on Windows, in PowerShell, then write `$env:PLUGIN_LIB` for `$PLUGIN_LIB` below:

```powershell
$env:PLUGIN_LIB = "windows-x86_64:target/release/json_plugin.dll"
```

Use the `--sbom` flag:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --sbom sbom.cdx.json:sbom.cdx.json \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

Include both formats:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --sbom sbom.cdx.json:sbom.cdx.json \
  --sbom sbom.spdx.json:sbom.spdx.json \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

## Verify SBOM Inclusion

```bash
rustbridge bundle list json-plugin-0.1.0.rbp
```

```
Bundle: json-plugin v0.1.0
Bundle format: v1.0

Platforms:
  linux-x86_64:
    Variants: release

SBOM:
  CycloneDX: sbom/sbom.cdx.json
  SPDX: sbom/sbom.spdx.json

Signing keys (named in the manifest, not verified):
  SLH-DSA (.minisig2): U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx

Files:
  manifest.json
  manifest.json.minisig2
  lib/linux-x86_64/release/libjson_plugin.so
  lib/linux-x86_64/release/libjson_plugin.so.minisig2
  sbom/sbom.cdx.json
  sbom/sbom.spdx.json
```

The manifest references the SBOM files:

```json
{
  "sbom": {
    "cyclonedx": "sbom/sbom.cdx.json",
    "spdx": "sbom/sbom.spdx.json"
  }
}
```

The manifest records only the paths, not checksums, so the bundle's signatures don't cover the SBOM files (see
[What Gets Signed?](./01-code-signing.md#what-gets-signed)).

## Extract SBOM from Bundle

### Command Line

```bash
unzip -j json-plugin-0.1.0.rbp "sbom/*" -d extracted-sbom
```

### Java

```java
import java.util.zip.ZipFile;
import java.util.zip.ZipEntry;

try (var zipFile = new ZipFile("json-plugin-0.1.0.rbp")) {
    // Check manifest for SBOM path
    ZipEntry sbomEntry = zipFile.getEntry("sbom/sbom.cdx.json");
    if (sbomEntry != null) {
        try (var stream = zipFile.getInputStream(sbomEntry)) {
            String sbom = new String(stream.readAllBytes());
            System.out.println(sbom);
        }
    }
}
```

### Python

```python
import zipfile

with zipfile.ZipFile("json-plugin-0.1.0.rbp", "r") as zf:
    # List SBOM files
    sbom_files = [f for f in zf.namelist() if f.startswith("sbom/")]

    for sbom_file in sbom_files:
        sbom_content = zf.read(sbom_file).decode("utf-8")
        print(f"{sbom_file}:\n{sbom_content}")
```

## CycloneDX Format Example

```json
{
  "bomFormat": "CycloneDX",
  "specVersion": "1.6",
  "version": 1,
  "metadata": {
    "timestamp": "2025-01-30T14:32:00Z",
    "tools": [
      {
        "name": "cargo-sbom",
        "version": "0.10.0"
      }
    ],
    "component": {
      "type": "application",
      "name": "json-plugin",
      "version": "0.1.0"
    }
  },
  "components": [
    {
      "type": "library",
      "name": "serde",
      "version": "1.0.217",
      "purl": "pkg:cargo/serde@1.0.217",
      "licenses": [
        {
          "expression": "MIT OR Apache-2.0"
        }
      ]
    },
    {
      "type": "library",
      "name": "serde_json",
      "version": "1.0.138",
      "purl": "pkg:cargo/serde_json@1.0.138"
    }
  ]
}
```

## Notices File

For license compliance, include a NOTICES file with full license texts.

You can generate it with cargo-about. List the licenses you accept in `about.toml`:

```toml
accepted = ["MIT", "Apache-2.0", "Unicode-3.0"]
```

Create a template, `about.hbs`:

```handlebars
{{#each licenses}}
{{name}}, used by:
{{#each used_by}}
- {{crate.name}} {{crate.version}}
{{/each}}

{{{text}}}

{{/each}}
```

Generate NOTICES.txt:

```bash
cargo install cargo-about --features cli
cargo about generate about.hbs -o NOTICES.txt
```

`cargo about` warns `crate 'json-plugin 0.1.0' doesn't have a license field`, and that it is `unable to synthesize
license expression for 'json-plugin 0.1.0'`, until you add your plugin's license to `[package]` in `Cargo.toml`, such
as `license = "MIT"`.

Then add it to the bundle:

```bash
rustbridge bundle create \
  --name json-plugin \
  --version 0.1.0 \
  --lib $PLUGIN_LIB \
  --generate-schema src/lib.rs:messages.json \
  --sbom sbom.cdx.json:sbom.cdx.json \
  --notices NOTICES.txt \
  --sign-key ~/.rustbridge/signing.key \
  --output json-plugin-0.1.0.rbp
```

`bundle create` doesn't read `schema-source` from `Cargo.toml` (only `pack` does), so `--generate-schema` adds the
schema from Section 2.

## Summary

You've learned to:

- Generate SBOM files with cargo-sbom
- Include SBOM in bundles with `--sbom`
- Extract and analyze SBOM from bundles
- Include license notices with `--notices`

## Chapter Summary

In this chapter, you've built a production-ready bundle with:

| Feature        | Purpose                                |
|----------------|----------------------------------------|
| Code signing   | Verify authenticity and integrity      |
| JSON schemas   | Document and validate messages         |
| Build metadata | Track provenance and reproducibility   |
| SBOM           | Dependency transparency and compliance |

## Next Steps

Continue to [Chapter 6: Cross-Compilation](../06-cross-compilation/README.md) to learn about building multi-platform
bundles for Linux, macOS, and Windows.
