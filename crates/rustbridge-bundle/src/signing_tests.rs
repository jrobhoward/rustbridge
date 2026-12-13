#![allow(non_snake_case)]

use super::*;
use crate::{BundleBuilder, BundleLoader, Manifest, Platform, SignatureCheck};
use minisign::{KeyAlgorithm, KeyPair};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn encrypted_key_file(password: &str) -> (String, String) {
    let KeyPair { pk, sk } =
        KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(password.to_string()))
            .unwrap();
    let key_file = sk.to_box(None).unwrap().to_string();
    (key_file, pk.to_base64())
}

#[test]
fn SigningKey___from_minisign_right_password___keeps_public_key() {
    let (key_file, public_key) = encrypted_key_file("hunter2");

    let key = SigningKey::from_minisign(&key_file, Some("hunter2".to_string()), public_key.clone())
        .unwrap();

    assert_eq!(key.public_key_base64(), public_key);
}

#[test]
fn SigningKey___from_minisign_wrong_password___is_invalid_signing_key() {
    let (key_file, public_key) = encrypted_key_file("hunter2");

    let result = SigningKey::from_minisign(&key_file, Some("wrong".to_string()), public_key);

    assert!(matches!(result, Err(BundleError::InvalidSigningKey(_))));
}

/// A throwaway key written by minisign 0.7, which the first `rustbridge keygen` used.
const KEYGEN_0_7_KEY: &str = "untrusted comment: test key
RWRTY0IyXqUAjpbKRlF2OCXPDye6vJC+ZqViY7Sw0FUJE/CQXG8AABAAAAAAAAAAAAIAAAAA7LjUcu86hwpaqFllDEzUWyp8AiF81prnXZqRBcfXC0vmLv7I1ssNHIo6oQy1P+aRQ5g/SZCeriRcw2xljJLU2DeU3vLcc0xRfda7oRBU/ybxEaohsU3x0Pe0W08Vi7cHynHebt0fxpE=
";
const KEYGEN_0_7_PUBLIC_KEY: &str = "RWQY4t6D3PVtOufni/rAV4qJRg/VuCfiPjEN9ZWdHwJOv7bEXPpvuGOs";

#[test]
fn SigningKey___from_minisign_key_of_first_keygen___signs_verifiable_bundle() {
    let temp = TempDir::new().unwrap();
    let key = SigningKey::from_minisign(
        KEYGEN_0_7_KEY,
        Some("hunter2".to_string()),
        KEYGEN_0_7_PUBLIC_KEY,
    )
    .unwrap();
    let mut loader = write_signed_bundle(temp.path(), key);

    let result =
        loader.verify_manifest_signature(SignatureCheck::TrustedKey(KEYGEN_0_7_PUBLIC_KEY));

    assert!(result.is_ok());
}

#[test]
fn SigningKey___from_minisign_unencrypted_key___loads_without_password() {
    let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let key_file = sk.to_box(None).unwrap().to_string();

    let result = SigningKey::from_minisign(&key_file, None, pk.to_base64());

    assert!(result.is_ok());
}

#[test]
fn SigningKey___from_minisign_encrypted_key_without_password___is_invalid_signing_key() {
    let result = SigningKey::from_minisign(KEYGEN_0_7_KEY, None, KEYGEN_0_7_PUBLIC_KEY);

    assert!(matches!(result, Err(BundleError::InvalidSigningKey(_))));
}

#[test]
fn SigningKey___from_minisign_garbage___is_invalid_signing_key() {
    let result = SigningKey::from_minisign("not a key file", None, "RWS...");

    assert!(matches!(result, Err(BundleError::InvalidSigningKey(_))));
}

#[test]
fn SigningKey___from_minisign_slh_dsa_key___is_invalid_signing_key() {
    let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
    let key_file = sk.to_box(None).unwrap().to_string();

    let result = SigningKey::from_minisign(&key_file, None, pk.to_base64());

    assert!(matches!(result, Err(BundleError::InvalidSigningKey(_))));
}

#[test]
fn SigningKey___debug___omits_secret_key() {
    let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let key = SigningKey::from_parts(pk.to_base64(), sk);

    let debug = format!("{key:?}");

    assert!(debug.contains("public_key_base64"));
    assert!(!debug.contains("secret_key"));
}

const LIBRARY: &str = "lib/linux-x86_64/release/libtest.so";

fn write_signed_bundle(dir: &Path, key: SigningKey) -> BundleLoader {
    let lib_path = dir.join("libtest.so");
    fs::write(&lib_path, b"fake library").unwrap();
    let bundle_path = dir.join("signed.rbp");
    BundleBuilder::new(Manifest::new("test", "1.0.0"))
        .with_signing_key(key)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .write(&bundle_path)
        .unwrap();
    BundleLoader::open(&bundle_path).unwrap()
}

/// Write a bundle signed with a new key, and return it with that key.
fn signed_bundle(dir: &Path) -> (BundleLoader, String) {
    let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let public_key = pk.to_base64();
    let loader = write_signed_bundle(dir, SigningKey::from_parts(public_key.clone(), sk));
    (loader, public_key)
}

fn other_key() -> String {
    KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
        .unwrap()
        .pk
        .to_base64()
}

#[test]
fn BundleLoader___signed_bundle___embeds_public_key() {
    let temp = TempDir::new().unwrap();

    let (loader, public_key) = signed_bundle(temp.path());

    assert_eq!(loader.public_key(), Some(public_key.as_str()));
    assert!(loader.has_signatures());
}

#[test]
fn BundleLoader___trusted_key_signed_bundle___extracts_library() {
    let temp = TempDir::new().unwrap();
    let (mut loader, public_key) = signed_bundle(temp.path());

    let path = loader
        .extract_library_verified(
            Platform::LinuxX86_64,
            "release",
            temp.path().join("out"),
            SignatureCheck::TrustedKey(&public_key),
        )
        .unwrap();

    assert_eq!(fs::read(path).unwrap(), b"fake library");
}

#[test]
fn BundleLoader___bundle_signed_by_another_key___is_rejected_and_not_extracted() {
    let temp = TempDir::new().unwrap();
    let (mut loader, _) = signed_bundle(temp.path());
    let trusted = other_key();
    let out = temp.path().join("out");

    let result = loader.extract_library_verified(
        Platform::LinuxX86_64,
        "release",
        &out,
        SignatureCheck::TrustedKey(&trusted),
    );

    assert!(matches!(
        result,
        Err(BundleError::SignatureVerificationFailed(_))
    ));
    assert!(!out.exists());
}

#[test]
fn BundleLoader___embedded_key_integrity_only___accepts_any_signer() {
    let temp = TempDir::new().unwrap();
    let (mut loader, _) = signed_bundle(temp.path());

    let result = loader.verify_manifest_signature(SignatureCheck::EmbeddedKeyIntegrityOnly);

    assert!(result.is_ok());
}

#[test]
fn BundleLoader___tampered_library___fails_both_key_checks() {
    let temp = TempDir::new().unwrap();
    let (mut loader, public_key) = signed_bundle(temp.path());

    let trusted = loader.verify_library_signature(
        LIBRARY,
        b"tampered",
        SignatureCheck::TrustedKey(&public_key),
    );
    let embedded = loader.verify_library_signature(
        LIBRARY,
        b"tampered",
        SignatureCheck::EmbeddedKeyIntegrityOnly,
    );

    assert!(trusted.is_err());
    assert!(embedded.is_err());
}

#[test]
fn BundleLoader___unsigned_bundle___only_passes_when_skipped() {
    let temp = TempDir::new().unwrap();
    let lib_path = temp.path().join("libtest.so");
    fs::write(&lib_path, b"fake library").unwrap();
    let bundle_path = temp.path().join("unsigned.rbp");
    BundleBuilder::new(Manifest::new("test", "1.0.0"))
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .write(&bundle_path)
        .unwrap();
    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let key = other_key();

    let trusted = loader.verify_manifest_signature(SignatureCheck::TrustedKey(&key));
    let embedded = loader.verify_manifest_signature(SignatureCheck::EmbeddedKeyIntegrityOnly);
    let skipped = loader.verify_manifest_signature(SignatureCheck::Skip);

    assert!(matches!(trusted, Err(BundleError::MissingFile(_))));
    assert!(matches!(embedded, Err(BundleError::NoPublicKey)));
    assert!(skipped.is_ok());
}
