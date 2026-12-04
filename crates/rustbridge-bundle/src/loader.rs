//! Bundle loading utilities.
//!
//! The [`BundleLoader`] provides functionality to load and extract plugin bundles.

use crate::builder::verify_sha256;
use crate::error::archive_error;
use crate::{BundleError, BundleResult, MANIFEST_FILE, Manifest, Platform};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// How to check a bundle's signatures.
///
/// Only [`TrustedKey`](Self::TrustedKey) shows who made the bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignatureCheck<'a> {
    /// Require signatures made with this minisign public key (base64).
    ///
    /// The host must get the key from somewhere other than the bundle, such as
    /// its own configuration.
    TrustedKey(&'a str),

    /// Require signatures that match the key stored in the bundle itself.
    ///
    /// This detects accidental corruption, but not tampering: anyone can change
    /// a bundle, sign it with their own key and store that key in it.
    EmbeddedKeyIntegrityOnly,

    /// Do not check signatures.
    Skip,
}

/// Loader for plugin bundles.
///
/// # Example
///
/// ```no_run
/// use rustbridge_bundle::loader::BundleLoader;
///
/// let mut loader = BundleLoader::open("my-plugin-1.0.0.rbp")?;
/// let manifest = loader.manifest();
///
/// // Extract library for current platform to temp directory
/// let library_path = loader.extract_library_for_current_platform("/tmp/plugins")?;
/// # Ok::<(), rustbridge_bundle::BundleError>(())
/// ```
#[derive(Debug)]
pub struct BundleLoader {
    archive: ZipArchive<File>,
    manifest: Manifest,
}

impl BundleLoader {
    /// Open a bundle file for reading.
    pub fn open<P: AsRef<Path>>(path: P) -> BundleResult<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file).map_err(archive_error)?;

        // Read and parse manifest
        let manifest = {
            let mut manifest_file = archive.by_name(MANIFEST_FILE).map_err(|_| {
                BundleError::MissingFile(format!("{MANIFEST_FILE} not found in bundle"))
            })?;

            let mut manifest_json = String::new();
            manifest_file.read_to_string(&mut manifest_json)?;
            Manifest::from_json(&manifest_json)?
        };

        // Validate manifest
        manifest.validate()?;

        Ok(Self { archive, manifest })
    }

    /// Get the bundle manifest.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Check if the bundle supports the current platform.
    #[must_use]
    pub fn supports_current_platform(&self) -> bool {
        Platform::current()
            .map(|p| self.manifest.supports_platform(p))
            .unwrap_or(false)
    }

    /// Get the platform info for the current platform.
    #[must_use]
    pub fn current_platform_info(&self) -> Option<&crate::PlatformInfo> {
        Platform::current().and_then(|p| self.manifest.get_platform(p))
    }

    /// Extract the library for a specific platform to a directory.
    ///
    /// Extracts the release variant (default). For other variants,
    /// use `extract_library_variant` instead.
    ///
    /// Returns the path to the extracted library file.
    pub fn extract_library<P: AsRef<Path>>(
        &mut self,
        platform: Platform,
        output_dir: P,
    ) -> BundleResult<PathBuf> {
        self.extract_library_variant(platform, "release", output_dir)
    }

    /// Extract a specific variant of the library for a platform.
    ///
    /// Returns the path to the extracted library file.
    pub fn extract_library_variant<P: AsRef<Path>>(
        &mut self,
        platform: Platform,
        variant: &str,
        output_dir: P,
    ) -> BundleResult<PathBuf> {
        let output_dir = output_dir.as_ref();

        // Get platform info from manifest
        let platform_info = self.manifest.get_platform(platform).ok_or_else(|| {
            BundleError::UnsupportedPlatform(format!(
                "Platform {} not found in bundle",
                platform.as_str()
            ))
        })?;

        // Get the specific variant
        let variant_info =
            platform_info
                .variant(variant)
                .ok_or_else(|| BundleError::VariantNotFound {
                    platform: platform.as_str().to_string(),
                    variant: variant.to_string(),
                })?;

        let library_path = variant_info.library.clone();
        let expected_checksum = variant_info.checksum.clone();

        // Read the library from the archive
        let contents = {
            let mut library_file = self.archive.by_name(&library_path).map_err(|_| {
                BundleError::MissingFile(format!("Library not found in bundle: {library_path}"))
            })?;

            let mut contents = Vec::new();
            library_file.read_to_end(&mut contents)?;
            contents
        };

        // Verify checksum
        if !verify_sha256(&contents, &expected_checksum) {
            let actual = crate::builder::compute_sha256(&contents);
            return Err(BundleError::ChecksumMismatch {
                path: library_path,
                expected: expected_checksum,
                actual: format!("sha256:{actual}"),
            });
        }

        // Create output directory
        fs::create_dir_all(output_dir)?;

        // Determine output filename
        let file_name = Path::new(&library_path)
            .file_name()
            .ok_or_else(|| BundleError::InvalidManifest("Invalid library path".to_string()))?;

        let output_path = output_dir.join(file_name);

        // Write the library file
        fs::write(&output_path, &contents)?;

        // Set executable permissions on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&output_path)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&output_path, perms)?;
        }

        Ok(output_path)
    }

    /// List all available variants for a platform.
    #[must_use]
    pub fn list_variants(&self, platform: Platform) -> Vec<&str> {
        self.manifest.list_variants(platform)
    }

    /// Check if a specific variant exists for a platform.
    #[must_use]
    pub fn has_variant(&self, platform: Platform, variant: &str) -> bool {
        self.manifest
            .get_platform(platform)
            .map(|p| p.has_variant(variant))
            .unwrap_or(false)
    }

    /// Get the top-level build info from the manifest.
    #[must_use]
    pub fn build_info(&self) -> Option<&crate::BuildInfo> {
        self.manifest.get_build_info()
    }

    /// Get the top-level SBOM info from the manifest.
    #[must_use]
    pub fn sbom(&self) -> Option<&crate::Sbom> {
        self.manifest.get_sbom()
    }

    /// Get the effective build info for a platform/variant (variant-level overrides top-level).
    #[must_use]
    pub fn effective_build_info(&self, platform: &str, variant: &str) -> Option<&crate::BuildInfo> {
        self.manifest.get_effective_build_info(platform, variant)
    }

    /// Get the effective SBOM for a platform/variant (variant-level overrides top-level).
    #[must_use]
    pub fn effective_sbom(&self, platform: &str, variant: &str) -> Option<&crate::Sbom> {
        self.manifest.get_effective_sbom(platform, variant)
    }

    /// Extract the library for the current platform to a directory.
    ///
    /// Returns the path to the extracted library file.
    pub fn extract_library_for_current_platform<P: AsRef<Path>>(
        &mut self,
        output_dir: P,
    ) -> BundleResult<PathBuf> {
        let platform = Platform::current().ok_or_else(|| {
            BundleError::UnsupportedPlatform("Current platform is not supported".to_string())
        })?;

        self.extract_library(platform, output_dir)
    }

    /// Read a file from the bundle as bytes.
    pub fn read_file(&mut self, path: &str) -> BundleResult<Vec<u8>> {
        let mut file = self
            .archive
            .by_name(path)
            .map_err(|_| BundleError::MissingFile(format!("File not found in bundle: {path}")))?;

        let mut contents = Vec::new();
        file.read_to_end(&mut contents)?;
        Ok(contents)
    }

    /// Read a file from the bundle as a string.
    pub fn read_file_string(&mut self, path: &str) -> BundleResult<String> {
        let mut file = self
            .archive
            .by_name(path)
            .map_err(|_| BundleError::MissingFile(format!("File not found in bundle: {path}")))?;

        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        Ok(contents)
    }

    /// List all files in the bundle.
    ///
    /// An entry whose name cannot be decoded is left out; it could not be
    /// opened by name either.
    #[must_use]
    pub fn list_files(&self) -> Vec<String> {
        (0..self.archive.len())
            .filter_map(|i| self.archive.name_for_index(i)?.ok())
            .map(String::from)
            .collect()
    }

    /// Check if a file exists in the bundle.
    #[must_use]
    pub fn has_file(&self, path: &str) -> bool {
        self.archive.index_for_name(path).is_some()
    }

    /// Check if the bundle has signature files.
    #[must_use]
    pub fn has_signatures(&self) -> bool {
        self.has_file("manifest.json.minisig")
    }

    /// Get the public key from the manifest.
    #[must_use]
    pub fn public_key(&self) -> Option<&str> {
        self.manifest.public_key.as_deref()
    }

    /// Verify the manifest signature.
    ///
    /// Always succeeds for [`SignatureCheck::Skip`].
    pub fn verify_manifest_signature(&mut self, check: SignatureCheck<'_>) -> BundleResult<()> {
        let Some(public_key) = self.key_for(check)? else {
            return Ok(());
        };
        let manifest_data = self.read_file(MANIFEST_FILE)?;
        self.verify_file_signature(MANIFEST_FILE, &manifest_data, &public_key)
    }

    /// Verify a library signature.
    ///
    /// Always succeeds for [`SignatureCheck::Skip`].
    ///
    /// # Arguments
    ///
    /// * `library_path` - Path to the library within the bundle
    /// * `library_data` - The library file contents
    /// * `check` - Which key the signature must match
    pub fn verify_library_signature(
        &mut self,
        library_path: &str,
        library_data: &[u8],
        check: SignatureCheck<'_>,
    ) -> BundleResult<()> {
        let Some(public_key) = self.key_for(check)? else {
            return Ok(());
        };
        self.verify_file_signature(library_path, library_data, &public_key)
    }

    /// The key to verify signatures with, or `None` to skip verification.
    fn key_for(&self, check: SignatureCheck<'_>) -> BundleResult<Option<String>> {
        match check {
            SignatureCheck::TrustedKey(key) => Ok(Some(key.to_string())),
            SignatureCheck::EmbeddedKeyIntegrityOnly => self
                .manifest
                .public_key
                .clone()
                .map(Some)
                .ok_or(BundleError::NoPublicKey),
            SignatureCheck::Skip => Ok(None),
        }
    }

    /// Verify `data` against the `.minisig` file stored next to `path`.
    fn verify_file_signature(
        &mut self,
        path: &str,
        data: &[u8],
        public_key: &str,
    ) -> BundleResult<()> {
        let sig_data = self.read_file(&format!("{path}.minisig"))?;
        let signature = String::from_utf8(sig_data).map_err(|e| {
            BundleError::SignatureVerificationFailed(format!("Invalid signature encoding: {e}"))
        })?;

        verify_minisign_signature(public_key, data, &signature)
    }

    /// Extract and verify a library for a platform.
    ///
    /// Verifies the signatures of the manifest and the library as `check` says,
    /// and always verifies the library's checksum. Nothing is written to
    /// `output_dir` if verification fails.
    ///
    /// # Arguments
    ///
    /// * `platform` - Target platform
    /// * `output_dir` - Directory to extract to
    /// * `check` - Which key the signatures must match
    pub fn extract_library_verified<P: AsRef<Path>>(
        &mut self,
        platform: Platform,
        output_dir: P,
        check: SignatureCheck<'_>,
    ) -> BundleResult<PathBuf> {
        self.verify_manifest_signature(check)?;

        let output_dir = output_dir.as_ref();

        // Get platform info from manifest
        let platform_info = self.manifest.get_platform(platform).ok_or_else(|| {
            BundleError::UnsupportedPlatform(format!(
                "Platform {} not found in bundle",
                platform.as_str()
            ))
        })?;

        // Get the release variant
        let variant_info = platform_info
            .release()
            .ok_or_else(|| BundleError::VariantNotFound {
                platform: platform.as_str().to_string(),
                variant: "release".to_string(),
            })?;

        let library_path = variant_info.library.clone();
        let expected_checksum = variant_info.checksum.clone();

        // Read the library from the archive
        let contents = self.read_file(&library_path)?;

        // Verify checksum
        if !verify_sha256(&contents, &expected_checksum) {
            let actual = crate::builder::compute_sha256(&contents);
            return Err(BundleError::ChecksumMismatch {
                path: library_path,
                expected: expected_checksum,
                actual: format!("sha256:{actual}"),
            });
        }

        self.verify_library_signature(&library_path, &contents, check)?;

        // Create output directory
        fs::create_dir_all(output_dir)?;

        // Determine output filename
        let file_name = Path::new(&library_path)
            .file_name()
            .ok_or_else(|| BundleError::InvalidManifest("Invalid library path".to_string()))?;

        let output_path = output_dir.join(file_name);

        // Write the library file
        fs::write(&output_path, &contents)?;

        // Set executable permissions on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&output_path)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&output_path, perms)?;
        }

        Ok(output_path)
    }
}

/// Verify a minisign signature.
///
/// Minisign format:
/// - Public key: 2 bytes algorithm ID ("Ed") + 8 bytes key ID + 32 bytes Ed25519 key
/// - Signature: 2 bytes algorithm ID + 8 bytes key ID + 64 bytes signature
///   - "ED" (0x45, 0x44) = prehashed with BLAKE2b-512
///   - "Ed" (0x45, 0x64) = legacy non-prehashed, not accepted
fn verify_minisign_signature(
    public_key_base64: &str,
    data: &[u8],
    signature_content: &str,
) -> BundleResult<()> {
    use minisign_verify::{PublicKey, Signature};

    let public_key_base64 = public_key_base64.trim();
    let public_key = PublicKey::from_base64(public_key_base64).map_err(|e| {
        BundleError::SignatureVerificationFailed(format!("Invalid public key: {e}"))
    })?;
    // "RW" is the base64 form of "Ed". minisign-verify also accepts "ED", which is for signatures
    if !public_key_base64.starts_with("RW") {
        return Err(BundleError::SignatureVerificationFailed(
            "Invalid public key: unknown algorithm".to_string(),
        ));
    }

    if !has_minisign_format(signature_content) {
        return Err(BundleError::SignatureVerificationFailed(
            "Invalid signature format".to_string(),
        ));
    }
    let signature = Signature::decode(signature_content).map_err(|e| {
        BundleError::SignatureVerificationFailed(format!("Invalid signature format: {e}"))
    })?;

    let allow_legacy = false;
    public_key
        .verify(data, &signature, allow_legacy)
        .map_err(|e| BundleError::SignatureVerificationFailed(e.to_string()))
}

/// Check the parts of the signature format that `minisign-verify` does not: exactly four
/// lines, and comments without control characters.
fn has_minisign_format(signature_content: &str) -> bool {
    let lines: Vec<&str> = signature_content.lines().collect();
    let [untrusted_comment, _, trusted_comment, _] = lines[..] else {
        return false;
    };
    let has_control = |line: &str| line.contains(|c: char| c.is_ascii_control() && c != '\t');

    untrusted_comment.starts_with("untrusted comment: ")
        && trusted_comment.starts_with("trusted comment: ")
        && !has_control(untrusted_comment)
        && !has_control(trusted_comment)
}

#[cfg(test)]
#[path = "loader_tests.rs"]
mod loader_tests;
