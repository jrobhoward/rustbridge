//! Generate minisign key pairs for signing bundles.

use anyhow::{Context, Result};
use minisign::{KeyAlgorithm, KeyPair};
use std::fs::OpenOptions;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Generate a new minisign key pair.
///
/// Creates a secret key and public key pair for signing plugin bundles.
/// The secret key is encrypted with the password in `RUSTBRIDGE_SIGNING_KEY_PASSWORD`,
/// or else one the user types twice.
///
/// # Arguments
/// * `output` - Optional output path for the secret key. If None, uses ~/.rustbridge/signing.key
/// * `algorithm` - SLH-DSA (post-quantum) or Ed25519
/// * `force` - If true, overwrites existing keys without prompting
pub fn run(output: Option<String>, algorithm: KeyAlgorithm, force: bool) -> Result<()> {
    // Determine output paths
    let secret_key_path = match output {
        Some(path) => PathBuf::from(path),
        None => {
            let home = std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .context("Could not determine home directory")?;
            let rustbridge_dir = PathBuf::from(home).join(".rustbridge");
            std::fs::create_dir_all(&rustbridge_dir)
                .context("Failed to create ~/.rustbridge directory")?;
            rustbridge_dir.join("signing.key")
        }
    };

    let public_key_path = secret_key_path.with_extension("pub");

    // Check if keys already exist
    if secret_key_path.exists() && !force {
        anyhow::bail!(
            "Secret key already exists at {}. Use --force to overwrite.",
            secret_key_path.display()
        );
    }

    println!("Generating new {algorithm} minisign key pair...");
    println!();

    let password = match crate::password::from_environment() {
        Some(password) if password.is_empty() => anyhow::bail!("Password cannot be empty"),
        Some(password) => password,
        None => ask_new_password()?,
    };

    // Generate key pair
    let KeyPair { pk, sk } = KeyPair::generate_encrypted_keypair(algorithm, Some(password.clone()))
        .context("Failed to generate key pair")?;

    // Save secret key
    let secret_key_box = sk.to_box(None).context("Failed to encode secret key")?;
    write_secret_key(&secret_key_path, &secret_key_box.to_string())
        .context("Failed to write secret key")?;

    // Save public key
    let public_key_box = pk.to_box().context("Failed to encode public key")?;
    std::fs::write(&public_key_path, public_key_box.to_string())
        .context("Failed to write public key")?;

    println!();
    println!("✓ Key pair generated successfully!");
    println!();
    println!("  Secret key: {}", secret_key_path.display());
    println!("  Public key: {}", public_key_path.display());
    println!();
    println!("Public key (for distribution):");
    println!("{}", pk.to_base64());
    println!();
    if algorithm == KeyAlgorithm::SlhDsa {
        println!(
            "Loaders before rustbridge 3.1 verify only Ed25519 signatures. To keep bundles \
             loadable by them, also generate an Ed25519 key (--algorithm ed25519) and sign \
             with both: --sign-key <this key> --sign-key <Ed25519 key>."
        );
        println!();
    }
    println!("Keep your secret key safe and never commit it to version control!");

    Ok(())
}

/// Ask for a new password twice on the terminal
fn ask_new_password() -> Result<String> {
    let password = crate::password::prompt("Enter password to encrypt secret key: ")?;
    if password.is_empty() {
        anyhow::bail!("Password cannot be empty");
    }

    let password_confirm = crate::password::prompt("Confirm password: ")?;
    if password != password_confirm {
        anyhow::bail!("Passwords do not match");
    }
    Ok(password)
}

/// Write a secret key to a file that only its owner can read
fn write_secret_key(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;

    // The mode above has no effect on a file that already exists
    #[cfg(unix)]
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;

    file.write_all(contents.as_bytes())
}

#[cfg(all(test, unix))]
#[path = "keygen/keygen_tests.rs"]
mod keygen_tests;
