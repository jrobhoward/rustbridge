#![allow(non_snake_case)]

use super::*;
use minisign::KeyPair;

fn encrypted_key_file(password: &str) -> (String, String) {
    let KeyPair { pk, sk } =
        KeyPair::generate_encrypted_keypair(Some(password.to_string())).unwrap();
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

#[test]
fn SigningKey___from_minisign_garbage___is_invalid_signing_key() {
    let result = SigningKey::from_minisign("not a key file", None, "RWS...");

    assert!(matches!(result, Err(BundleError::InvalidSigningKey(_))));
}

#[test]
fn SigningKey___debug___omits_secret_key() {
    let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair().unwrap();
    let key = SigningKey::from_parts(pk.to_base64(), sk);

    let debug = format!("{key:?}");

    assert!(debug.contains("public_key_base64"));
    assert!(!debug.contains("secret_key"));
}

#[test]
fn SigningKey___signed_bundle___verifies_with_embedded_key() {
    use crate::{BundleBuilder, BundleLoader, Manifest, Platform};
    use std::fs;

    let temp = tempfile::TempDir::new().unwrap();
    let lib_path = temp.path().join("libtest.so");
    fs::write(&lib_path, b"fake library").unwrap();
    let (key_file, public_key) = encrypted_key_file("hunter2");
    let key = SigningKey::from_minisign(&key_file, Some("hunter2".to_string()), public_key.clone())
        .unwrap();
    let bundle_path = temp.path().join("signed.rbp");

    BundleBuilder::new(Manifest::new("test", "1.0.0"))
        .with_signing_key(key)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .write(&bundle_path)
        .unwrap();
    let mut loader = BundleLoader::open(&bundle_path).unwrap();

    assert_eq!(loader.public_key(), Some(public_key.as_str()));
    assert!(loader.has_signatures());
    loader.verify_manifest_signature().unwrap();
    loader
        .verify_library_signature("lib/linux-x86_64/release/libtest.so", b"fake library")
        .unwrap();
    assert!(
        loader
            .verify_library_signature("lib/linux-x86_64/release/libtest.so", b"tampered")
            .is_err()
    );
}
