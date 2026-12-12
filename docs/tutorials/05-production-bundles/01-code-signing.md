# Section 1: Code Signing

In this section, you'll generate a signing key and create signed bundles that consumers can verify.

## Why Sign Bundles?

Code signing provides:

- **Authenticity**: Verify the bundle came from a trusted source
- **Integrity**: Detect tampering or corruption
- **Non-repudiation**: Prove who built the bundle

rustbridge uses [minisign](https://jedisct1.github.io/minisign/), a simple and secure signature scheme.

## Generate a Signing Key

Create a new key pair (one-time setup):

```bash
rustbridge keygen
```

This creates two files:

- `~/.rustbridge/signing.key` - Secret key (keep secure!)
- `~/.rustbridge/signing.pub` - Public key (distribute to consumers)

You'll be prompted for a password to protect the secret key. Where there is no terminal, such as in CI, put it in the
`RUSTBRIDGE_SIGNING_KEY_PASSWORD` environment variable instead.

### Custom Key Location

```bash
rustbridge keygen --output my-project.key
```

This creates `my-project.key` (secret) and `my-project.pub` (public).

## Create a Signed Bundle

Use `rustbridge pack` with `--sign-key` to create a signed bundle:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin

cargo build --release
rustbridge pack --sign-key ~/.rustbridge/signing.key
```

> **Note**: If your signing key is at `~/.rustbridge/signing.key` (the default location from `rustbridge keygen`), `rustbridge pack` uses it automatically — no `--sign-key` flag needed.

You'll be prompted for the key password. In CI, where there is no terminal, put it in the
`RUSTBRIDGE_SIGNING_KEY_PASSWORD` environment variable instead.

## What Gets Signed?

The bundle now includes signature files:

```bash
rustbridge bundle list target/bundle/json-plugin-0.1.0.rbp
```

```
Bundle: json-plugin v0.1.0
Bundle format: v1.0

Platforms:
  linux-x86_64:
    Variants: release

Files:
  manifest.json
  manifest.json.minisig
  lib/linux-x86_64/release/libjson_plugin.so
  lib/linux-x86_64/release/libjson_plugin.so.minisig
```

The manifest also includes the public key:

```json
{
  "public_key": "RWTxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  ...
}
```

## Verify a Signed Bundle

Loaders verify signatures by default, and need your public key (the contents of
`~/.rustbridge/signing.pub`, without the comment line) to do it. Loading fails if the key is
missing, or if the bundle was signed with a different one.

To try it, copy the signed bundle to your consumer project first.

### Java and Kotlin

```java
var bundleLoader = BundleLoader.builder()
    .bundlePath("json-plugin-0.1.0.rbp")
    .trustedPublicKey("RWTxxxxxxxx...")
    .build();

// Disable verification (development only!)
var bundleLoader = BundleLoader.builder()
    .bundlePath("json-plugin-0.1.0.rbp")
    .verifySignatures(false)
    .build();
```

### Python

```python
from rustbridge import BundleLoader

loader = BundleLoader(trusted_public_key="RWTxxxxxxxx...")
plugin = loader.load("json-plugin-0.1.0.rbp")

# Disable verification (development only!)
loader = BundleLoader(verify_signatures=False)
```

### C#

```csharp
using var bundleLoader = BundleLoader.Create()
    .WithBundlePath("json-plugin-0.1.0.rbp")
    .WithTrustedPublicKey("RWTxxxxxxxx...")
    .Build();

// Disable verification (development only!)
using var bundleLoader = BundleLoader.Create()
    .WithBundlePath("json-plugin-0.1.0.rbp")
    .WithSignatureVerification(false)
    .Build();
```

## Distributing Your Public Key

Consumers need your public key to verify bundles. Options:

### 1. Embedded in Bundle

The public key is stored in `manifest.json`. On its own it does not show who made the bundle, because anyone can re-sign a bundle and replace the key. Consumers need to get your key another way, as described below.

### 2. Out-of-Band Distribution

Distribute your public key through a trusted channel:

- Project README or documentation
- Package registry metadata
- HTTPS endpoint

```bash
# Display your public key
cat ~/.rustbridge/signing.pub
```

### 3. Key Pinning

Once consumers know your public key, they can put it in their code or configuration and pass it
to the loader as the trusted key, as shown above.

## Key Management Best Practices

| Practice                 | Description                               |
|--------------------------|-------------------------------------------|
| Protect the secret key   | Never commit to version control           |
| Use strong passwords     | Protect the key file itself               |
| Rotate keys periodically | Generate new keys for major versions      |
| Back up securely         | Store encrypted backups offline           |
| Separate dev/prod keys   | Use different keys for testing vs release |

## Summary

You've learned to:

- Generate minisign key pairs with `rustbridge keygen`
- Create signed bundles with `--sign-key`
- Verify signatures in consumer code
- Distribute public keys securely

## What's Next?

In the next section, you'll embed JSON schemas for message validation.

[Continue to Section 2: JSON Schemas →](./02-json-schemas.md)
