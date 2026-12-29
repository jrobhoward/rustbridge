//! Promote command - slim a dev bundle to a signed release bundle.
//!
//! Takes a dev bundle (containing both release and debug variants) and creates
//! a release-only bundle, optionally signing it.

use anyhow::{Context, Result};
use rustbridge_bundle::Platform;
use std::path::{Path, PathBuf};
use yansi::{Condition, Paint, Style};

/// Yellow bold style for warnings, active only when stderr is a terminal.
static WARN: Style = Style::new()
    .yellow()
    .bold()
    .whenever(Condition::STDERR_IS_TTY);

/// Derive the output path for a promoted bundle.
///
/// If the input filename contains `-dev`, strips that suffix.
/// Otherwise appends `-release` before the extension.
fn derive_promote_output(input_path: &Path) -> PathBuf {
    let stem = input_path.file_stem().unwrap_or_default().to_string_lossy();
    let parent = input_path.parent().unwrap_or_else(|| Path::new("."));

    if let Some(stripped) = stem.strip_suffix("-dev") {
        parent.join(format!("{stripped}.rbp"))
    } else {
        parent.join(format!("{stem}-release.rbp"))
    }
}

/// Return the default signing key path (`~/.rustbridge/signing.key`).
fn default_signing_key_path() -> Result<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .context("Could not determine home directory")?;
    Ok(PathBuf::from(home).join(".rustbridge").join("signing.key"))
}

/// Run the promote command.
pub fn run_promote(
    input: String,
    output: Option<String>,
    sign_key: Vec<String>,
    no_sign: bool,
) -> Result<()> {
    if !sign_key.is_empty() && no_sign {
        anyhow::bail!("Conflicting flags: --sign-key and --no-sign cannot be used together");
    }

    let input_path = Path::new(&input);
    if !input_path.exists() {
        anyhow::bail!("Input bundle not found: {input}");
    }

    let output_path = match output {
        Some(p) => PathBuf::from(p),
        None => derive_promote_output(input_path),
    };

    println!("Promoting bundle: {input}");
    println!("  Output: {}", output_path.display());

    // Detect current platform
    let platform = Platform::current().ok_or_else(|| {
        anyhow::anyhow!(
            "Unsupported platform: {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let platform_str = platform.to_string();
    println!("  Platform: {platform_str}");

    // Resolve signing key
    let resolved_sign_key = if no_sign {
        Vec::new()
    } else if !sign_key.is_empty() {
        sign_key
    } else {
        let default_key = default_signing_key_path()?;
        if default_key.exists() {
            vec![default_key.to_string_lossy().to_string()]
        } else {
            eprintln!(
                "{} No signing key found at {}. Bundle will not be signed. \
                 Use 'rustbridge keygen' to generate a key.",
                "Warning:".paint(WARN),
                default_key.display()
            );
            Vec::new()
        }
    };

    // Delegate to bundle::slim with release variant only, current platform
    crate::bundle::slim(
        &input,
        &output_path.to_string_lossy(),
        Some(vec![platform_str]),
        vec!["release".to_string()],
        false, // keep docs
        &resolved_sign_key,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]

    use super::*;
    use rustbridge_bundle::{BundleBuilder, Manifest};

    #[test]
    fn run_promote___library_does_not_match_checksum___returns_error_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Platform::current().unwrap();
        let mut manifest = Manifest::new("test-plugin", "1.0.0");
        manifest.add_platform(platform, "lib/libtest.so", &"0".repeat(64));
        let input = dir.path().join("test-dev.rbp");
        BundleBuilder::new(manifest)
            .add_bytes("lib/libtest.so", b"changed".to_vec())
            .write(&input)
            .unwrap();

        let result = run_promote(input.to_string_lossy().to_string(), None, vec![], true);

        let message = result.unwrap_err().to_string();
        assert!(message.contains("Checksum mismatch"), "{message}");
        assert!(!dir.path().join("test.rbp").exists());
    }

    #[test]
    fn derive_output___dev_bundle___strips_dev_suffix() {
        let input = Path::new("my-plugin-1.0.0-dev.rbp");

        let output = derive_promote_output(input);

        assert_eq!(output, PathBuf::from("my-plugin-1.0.0.rbp"));
    }

    #[test]
    fn derive_output___no_dev_suffix___appends_release() {
        let input = Path::new("my-plugin-1.0.0.rbp");

        let output = derive_promote_output(input);

        assert_eq!(output, PathBuf::from("my-plugin-1.0.0-release.rbp"));
    }

    #[test]
    fn derive_output___preserves_directory_path() {
        let input = Path::new("/some/dir/my-plugin-1.0.0-dev.rbp");

        let output = derive_promote_output(input);

        assert_eq!(output, PathBuf::from("/some/dir/my-plugin-1.0.0.rbp"));
    }
}
