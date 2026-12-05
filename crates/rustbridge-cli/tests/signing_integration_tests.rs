//! Signing bundles without a terminal, as in CI.

#![allow(non_snake_case)]

use minisign::KeyPair;
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

const PASSWORD: &str = "correct horse";

/// Write an encrypted key pair, and return the secret key's path.
fn write_key_pair(dir: &Path) -> String {
    let KeyPair { pk, sk } =
        KeyPair::generate_encrypted_keypair(Some(PASSWORD.to_string())).unwrap();
    let secret = dir.join("signing.key");
    fs::write(&secret, sk.to_box(None).unwrap().to_string()).unwrap();
    fs::write(dir.join("signing.pub"), pk.to_box().unwrap().to_string()).unwrap();
    secret.to_string_lossy().to_string()
}

/// Run `bundle create` with no terminal to prompt on.
fn create_signed_bundle(dir: &Path, password: Option<&str>) -> Output {
    let library = dir.join("libtest.so");
    fs::write(&library, b"fake library").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustbridge"));
    command
        .args([
            "bundle",
            "create",
            "--name",
            "test",
            "--version",
            "1.0.0",
            "--no-metadata",
        ])
        .arg("--lib")
        .arg(format!("linux-x86_64:{}", library.display()))
        .arg("--sign-key")
        .arg(write_key_pair(dir))
        .arg("--output")
        .arg(dir.join("test.rbp"))
        .env_remove("RUSTBRIDGE_SIGNING_KEY_PASSWORD")
        .stdin(Stdio::null());
    if let Some(password) = password {
        command.env("RUSTBRIDGE_SIGNING_KEY_PASSWORD", password);
    }
    command.output().unwrap()
}

#[test]
fn bundle_create___password_in_environment___signs_without_prompting() {
    let dir = TempDir::new().unwrap();

    let output = create_signed_bundle(dir.path(), Some(PASSWORD));

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut loader = rustbridge_bundle::BundleLoader::open(dir.path().join("test.rbp")).unwrap();
    assert!(loader.read_file("manifest.json.minisig").is_ok());
}

#[test]
fn bundle_create___wrong_password_in_environment___fails() {
    let dir = TempDir::new().unwrap();

    let output = create_signed_bundle(dir.path(), Some("wrong"));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid password"));
}

#[test]
fn bundle_create___no_password_and_no_terminal___fails_without_prompting() {
    let dir = TempDir::new().unwrap();

    let output = create_signed_bundle(dir.path(), None);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("RUSTBRIDGE_SIGNING_KEY_PASSWORD"));
}

/// Run `keygen` with no terminal to prompt on.
fn keygen(dir: &Path, password: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustbridge"));
    command
        .arg("keygen")
        .arg("--output")
        .arg(dir.join("signing.key"))
        .env_remove("RUSTBRIDGE_SIGNING_KEY_PASSWORD")
        .stdin(Stdio::null());
    if let Some(password) = password {
        command.env("RUSTBRIDGE_SIGNING_KEY_PASSWORD", password);
    }
    command.output().unwrap()
}

#[test]
fn keygen___password_in_environment___writes_key_encrypted_with_it() {
    let dir = TempDir::new().unwrap();

    let output = keygen(dir.path(), Some(PASSWORD));

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.path().join("signing.pub").exists());
    let secret =
        minisign::SecretKey::from_file(dir.path().join("signing.key"), Some(PASSWORD.to_string()));
    assert!(secret.is_ok());
}

#[test]
fn keygen___no_password_and_no_terminal___fails_without_prompting() {
    let dir = TempDir::new().unwrap();

    let output = keygen(dir.path(), None);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("RUSTBRIDGE_SIGNING_KEY_PASSWORD"));
    assert!(!dir.path().join("signing.key").exists());
}
