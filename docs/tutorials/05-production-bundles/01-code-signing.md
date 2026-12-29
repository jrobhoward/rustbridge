# Section 1: Code Signing

In this section, you'll generate a signing key and create signed bundles that consumers can verify.

## Why Sign Bundles?

Code signing provides:

- **Authenticity**: Verify the bundle came from a trusted source
- **Integrity**: Detect tampering or corruption
- **Non-repudiation**: Prove who built the bundle

rustbridge uses [minisign](https://jedisct1.github.io/minisign/), a simple and secure signature scheme, with one of two
algorithms:

| Algorithm | Public key starts with | Signature files | Loaders that verify it |
|-----------|------------------------|-----------------|------------------------|
| SLH-DSA (post-quantum, the default) | `U0` | `.minisig2` | rustbridge 3.1 (Java/Kotlin, C# and Python 2.1, Go v0.12) and later |
| Ed25519 | `RW` | `.minisig` | Every version |

SLH-DSA-SHA2-128s (FIPS 205) is designed to stay secure against quantum computers. Its signatures are larger, about
7.7 KiB each against 64 bytes (a `.minisig2` file holds one in base64, about 10 KiB), which matters little next to a
native library.

## Generate a Signing Key

Create a new key pair (one-time setup):

```bash
rustbridge keygen
```

This creates an SLH-DSA key pair in two files:

- `~/.rustbridge/signing.key` - Secret key (keep secure!)
- `~/.rustbridge/signing.pub` - Public key (distribute to consumers)

You'll be prompted for a password to protect the secret key. Where there is no terminal, such as in CI, put it in the
`RUSTBRIDGE_SIGNING_KEY_PASSWORD` environment variable instead.

### Custom Key Location

```bash
rustbridge keygen --output ~/.rustbridge/my-project.key
```

This creates `my-project.key` (secret) and `my-project.pub` (public) in `~/.rustbridge`. Keep secret keys outside your
project's directory, so that you can't commit them by accident.

### Ed25519 Keys

```bash
rustbridge keygen --algorithm ed25519 --output ~/.rustbridge/signing-ed25519.key
```

Use an Ed25519 key if your users load bundles with a loader older than rustbridge 3.1 (Java/Kotlin, C# or Python
before 2.1, Go before v0.12), which cannot verify SLH-DSA signatures. To serve both, sign with both keys, as shown below.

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

### Signing With Both Keys

Give `--sign-key` twice, once with an SLH-DSA key and once with an Ed25519 key:

```bash
rustbridge pack --sign-key ~/.rustbridge/signing.key --sign-key ~/.rustbridge/signing-ed25519.key
```

You'll be asked for each key's password. `RUSTBRIDGE_SIGNING_KEY_PASSWORD` is used for both keys, so to use it, give
both keys the same password. The bundle then has a
`.minisig2` and a `.minisig` signature for each file. A loader checks the signatures that match the key it trusts and
ignores the others, so older loaders keep working with your Ed25519 key while newer ones can use the SLH-DSA key.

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

Signing keys (named in the manifest, not verified):
  SLH-DSA (.minisig2): U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx

Files:
  manifest.json
  manifest.json.minisig2
  lib/linux-x86_64/release/libjson_plugin.so
  lib/linux-x86_64/release/libjson_plugin.so.minisig2
```

This is a bundle signed with the SLH-DSA key alone. An Ed25519 key writes `.minisig` files instead. If you just signed
with both keys, you also see an `Ed25519 (.minisig): RW...` line and a `.minisig` file next to each `.minisig2` file.

The signatures cover `manifest.json` and each library. Schemas (Section 2) are covered too, through the checksum the
signed manifest records for each one, which loaders check when they read a schema. The SBOM, NOTICES and LICENSE files
(Sections 3 and 4) are not: the manifest names them but records no checksum, so a changed copy still loads. If your
users rely on those files, give them a way to check them separately, such as publishing their checksums.

The manifest also includes the public key, in `slh_dsa_public_key` for an SLH-DSA key or `public_key` for an Ed25519
key:

```json
{
  "slh_dsa_public_key": "U0xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  ...
}
```

## Verify a Signed Bundle

Loaders verify signatures by default, and need your public key (the contents of
`~/.rustbridge/signing.pub`, without the comment line) to do it. Loading fails if the key is
missing, or if the bundle was signed with a different one. The examples use an SLH-DSA key (`U0...`); an Ed25519 key
(`RW...`) works the same way, and checks the bundle's Ed25519 signatures instead.

To try it, copy the signed bundle to your consumer project first.

### Java and Kotlin

```java
var bundleLoader = BundleLoader.builder()
    .bundlePath("json-plugin-0.1.0.rbp")
    .trustedPublicKey("U0xxxxxxxx...")
    .build();

// Disable verification (development only!)
var unverifiedLoader = BundleLoader.builder()
    .bundlePath("json-plugin-0.1.0.rbp")
    .verifySignatures(false)
    .build();
```

### Python

```python
from rustbridge import BundleLoader

loader = BundleLoader(trusted_public_key="U0xxxxxxxx...")
plugin = loader.load("json-plugin-0.1.0.rbp")

# Disable verification (development only!)
loader = BundleLoader(verify_signatures=False)
```

### C#

```csharp
using var bundleLoader = BundleLoader.Create()
    .WithBundlePath("json-plugin-0.1.0.rbp")
    .WithTrustedPublicKey("U0xxxxxxxx...")
    .Build();

// Disable verification (development only!)
using var unverifiedLoader = BundleLoader.Create()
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

- Generate minisign key pairs with `rustbridge keygen`, SLH-DSA or Ed25519
- Create signed bundles with `--sign-key`, with one key or both
- Verify signatures in consumer code
- Distribute public keys securely

## What's Next?

In the next section, you'll embed JSON schemas for message validation.

[Continue to Section 2: JSON Schemas →](./02-json-schemas.md)
