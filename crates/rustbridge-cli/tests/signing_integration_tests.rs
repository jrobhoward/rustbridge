//! Signing bundles without a terminal, as in CI.

#![allow(non_snake_case)]

use minisign::{KeyAlgorithm, KeyPair};
use rustbridge_bundle::{BundleLoader, SignatureCheck};
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

const PASSWORD: &str = "correct horse";

/// Write an encrypted Ed25519 key pair, and return the secret key's path.
fn write_key_pair(dir: &Path) -> String {
    write_key_pair_named(dir, "signing", KeyAlgorithm::Ed25519).0
}

/// Write an encrypted key pair as `<name>.key` and `<name>.pub`, and return the secret
/// key's path and the public key.
fn write_key_pair_named(dir: &Path, name: &str, algorithm: KeyAlgorithm) -> (String, String) {
    let KeyPair { pk, sk } =
        KeyPair::generate_encrypted_keypair(algorithm, Some(PASSWORD.to_string())).unwrap();
    let secret = dir.join(format!("{name}.key"));
    fs::write(&secret, sk.to_box(None).unwrap().to_string()).unwrap();
    fs::write(
        dir.join(format!("{name}.pub")),
        pk.to_box().unwrap().to_string(),
    )
    .unwrap();
    (secret.to_string_lossy().to_string(), pk.to_base64())
}

/// Take away the terminal: redirect standard input and, on Unix, start a new session so
/// that `/dev/tty` cannot be opened, even when the tests run in a terminal.
fn without_terminal(command: &mut Command) {
    command.stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe, and nothing else runs between fork and exec
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
}

/// Run `bundle create` with no terminal to prompt on.
fn create_signed_bundle(dir: &Path, password: Option<&str>) -> Output {
    let key = write_key_pair(dir);
    create_bundle_signed_with(dir, &[key], password)
}

/// Run `bundle create` with these signing keys and no terminal to prompt on.
fn create_bundle_signed_with(dir: &Path, keys: &[String], password: Option<&str>) -> Output {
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
        .args(keys.iter().flat_map(|key| ["--sign-key", key]))
        .arg("--output")
        .arg(dir.join("test.rbp"))
        .env_remove("RUSTBRIDGE_SIGNING_KEY_PASSWORD");
    without_terminal(&mut command);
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
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid password"));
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
    keygen_with(dir, password, &[])
}

/// Run `keygen` with these extra arguments and no terminal to prompt on.
fn keygen_with(dir: &Path, password: Option<&str>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustbridge"));
    command
        .arg("keygen")
        .arg("--output")
        .arg(dir.join("signing.key"))
        .args(args)
        .env_remove("RUSTBRIDGE_SIGNING_KEY_PASSWORD");
    without_terminal(&mut command);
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

#[test]
fn keygen___empty_password_in_environment___fails() {
    let dir = TempDir::new().unwrap();

    let output = keygen(dir.path(), Some(""));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Password cannot be empty"));
    assert!(!dir.path().join("signing.key").exists());
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The public key `keygen` wrote: the second line of the `.pub` file.
fn written_public_key(dir: &Path) -> String {
    let file = fs::read_to_string(dir.join("signing.pub")).unwrap();
    file.lines().nth(1).unwrap().to_string()
}

#[test]
fn keygen___no_algorithm___writes_slh_dsa_key() {
    let dir = TempDir::new().unwrap();

    let output = keygen(dir.path(), Some(PASSWORD));

    assert_success(&output);
    assert!(written_public_key(dir.path()).starts_with("U0"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("--algorithm ed25519"));
}

#[test]
fn keygen___algorithm_ed25519___writes_ed25519_key() {
    let dir = TempDir::new().unwrap();

    let output = keygen_with(dir.path(), Some(PASSWORD), &["--algorithm", "ed25519"]);

    assert_success(&output);
    assert!(written_public_key(dir.path()).starts_with("RW"));
}

#[test]
fn keygen___unknown_algorithm___fails() {
    let dir = TempDir::new().unwrap();

    let output = keygen_with(dir.path(), Some(PASSWORD), &["--algorithm", "rsa"]);

    assert!(!output.status.success());
    assert!(!dir.path().join("signing.key").exists());
}

#[test]
fn bundle_create___keys_of_both_algorithms___signs_with_both() {
    let dir = TempDir::new().unwrap();
    let (slh_dsa, slh_dsa_public) = write_key_pair_named(dir.path(), "slh", KeyAlgorithm::SlhDsa);
    let (ed25519, ed25519_public) = write_key_pair_named(dir.path(), "ed", KeyAlgorithm::Ed25519);

    let output = create_bundle_signed_with(dir.path(), &[slh_dsa, ed25519], Some(PASSWORD));

    assert_success(&output);
    let mut loader = BundleLoader::open(dir.path().join("test.rbp")).unwrap();
    assert_eq!(loader.public_key(), Some(ed25519_public.as_str()));
    assert_eq!(
        loader.manifest().slh_dsa_public_key.as_deref(),
        Some(slh_dsa_public.as_str())
    );
    for key in [&ed25519_public, &slh_dsa_public] {
        let result = loader.verify_manifest_signature(SignatureCheck::TrustedKey(key));
        assert!(result.is_ok(), "{result:?}");
    }
}

#[test]
fn bundle_create___two_keys_of_same_algorithm___fails_without_asking_for_passwords() {
    let dir = TempDir::new().unwrap();
    let (first, _) = write_key_pair_named(dir.path(), "first", KeyAlgorithm::Ed25519);
    let (second, _) = write_key_pair_named(dir.path(), "second", KeyAlgorithm::Ed25519);

    let output = create_bundle_signed_with(dir.path(), &[first, second], None);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("are both Ed25519 keys"), "{stderr}");
    assert!(!dir.path().join("test.rbp").exists());
}

#[test]
fn bundle_create___public_key_of_another_key___fails() {
    let dir = TempDir::new().unwrap();
    let (key, _) = write_key_pair_named(dir.path(), "signing", KeyAlgorithm::SlhDsa);
    write_key_pair_named(dir.path(), "other", KeyAlgorithm::SlhDsa);
    fs::copy(dir.path().join("other.pub"), dir.path().join("signing.pub")).unwrap();

    let output = create_bundle_signed_with(dir.path(), &[key], Some(PASSWORD));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("does not match"), "{stderr}");
}

#[test]
fn bundle_list___bundle_signed_with_both___shows_both_keys() {
    let dir = TempDir::new().unwrap();
    let (slh_dsa, slh_dsa_public) = write_key_pair_named(dir.path(), "slh", KeyAlgorithm::SlhDsa);
    let (ed25519, ed25519_public) = write_key_pair_named(dir.path(), "ed", KeyAlgorithm::Ed25519);
    assert_success(&create_bundle_signed_with(
        dir.path(),
        &[slh_dsa, ed25519],
        Some(PASSWORD),
    ));

    let output = Command::new(env!("CARGO_BIN_EXE_rustbridge"))
        .args(["bundle", "list"])
        .arg(dir.path().join("test.rbp"))
        .output()
        .unwrap();

    assert_success(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("Ed25519 (.minisig): {ed25519_public}")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("SLH-DSA (.minisig2): {slh_dsa_public}")),
        "{stdout}"
    );
}
