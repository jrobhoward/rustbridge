//! Bundle loading utilities.
//!
//! The [`BundleLoader`] provides functionality to load and extract plugin bundles.

use crate::builder::verify_sha256;
use crate::error::archive_error;
use crate::{BundleError, BundleResult, MANIFEST_FILE, Manifest, Platform};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zip::ZipArchive;
use zip::result::ZipError;

/// The largest manifest that is read, in bytes. The manifest is read before anything is
/// verified, and a small bundle can contain a file that decompresses to many gigabytes.
const MAX_MANIFEST_SIZE: u64 = 16 * 1024 * 1024;

/// The largest signature file that is read, in bytes.
const MAX_SIGNATURE_SIZE: u64 = 1024 * 1024;

/// The largest other file that is read, in bytes, unless the host sets another limit.
const DEFAULT_MAX_FILE_SIZE: u64 = 1024 * 1024 * 1024;

/// How to check a bundle's signatures.
///
/// Only [`TrustedKey`](Self::TrustedKey) shows who made the bundle.
///
/// A bundle can be signed with Ed25519 (`.minisig` files), SLH-DSA (`.minisig2` files) or
/// both. See `docs/BUNDLE_FORMAT.md` for which signatures each value checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignatureCheck<'a> {
    /// Require signatures made with this minisign public key (base64).
    ///
    /// The key's algorithm chooses the signatures checked: `.minisig` for an Ed25519
    /// key (`RW...`), `.minisig2` for an SLH-DSA key (`U0...`). The others are ignored.
    ///
    /// The host must get the key from somewhere other than the bundle, such as
    /// its own configuration.
    TrustedKey(&'a str),

    /// Require signatures that match the keys stored in the bundle itself.
    ///
    /// Checks the signatures of every algorithm the manifest has a key for, and fails
    /// if it has none.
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
    /// What `manifest` was parsed from, for verifying its signature. A second read of the file
    /// could return something else, if another program changes the bundle in between.
    manifest_json: String,
    max_file_size: u64,
}

impl BundleLoader {
    /// Open a bundle file for reading.
    ///
    /// Fails with [`BundleError::FileTooLarge`] if the manifest is larger than 16 MiB.
    pub fn open<P: AsRef<Path>>(path: P) -> BundleResult<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file).map_err(archive_error)?;

        // Read and parse manifest
        if archive.index_for_name(MANIFEST_FILE).is_none() {
            return Err(BundleError::MissingFile(format!(
                "{MANIFEST_FILE} not found in bundle"
            )));
        }
        let manifest_json =
            into_string(read_entry(&mut archive, MANIFEST_FILE, MAX_MANIFEST_SIZE)?)?;
        let manifest = Manifest::from_json(&manifest_json)?;

        // Validate manifest
        manifest.validate()?;

        Ok(Self {
            archive,
            manifest,
            manifest_json,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
        })
    }

    /// Set the largest file to read from the bundle, in bytes once decompressed. The default is
    /// 1 GiB. Reading a larger one fails with [`BundleError::FileTooLarge`].
    ///
    /// Files are read into memory before their checksum and signature are checked, so this also
    /// limits how much memory a malicious bundle can use. It does not apply to the manifest
    /// (16 MiB) and signatures (1 MiB).
    pub fn set_max_file_size(&mut self, bytes: u64) {
        self.max_file_size = bytes;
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

    /// Extract a specific variant of the library for a platform, without verifying signatures.
    ///
    /// Returns the path to the extracted library file.
    pub fn extract_library_variant<P: AsRef<Path>>(
        &mut self,
        platform: Platform,
        variant: &str,
        output_dir: P,
    ) -> BundleResult<PathBuf> {
        self.extract_library_verified(platform, variant, output_dir, SignatureCheck::Skip)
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
        read_entry(&mut self.archive, path, self.max_file_size)
    }

    /// Read a file from the bundle as a string.
    pub fn read_file_string(&mut self, path: &str) -> BundleResult<String> {
        into_string(self.read_file(path)?)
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

    /// Check if the bundle has signature files, of either algorithm.
    #[must_use]
    pub fn has_signatures(&self) -> bool {
        [Algorithm::Ed25519, Algorithm::SlhDsa]
            .iter()
            .any(|algorithm| self.has_file(&algorithm.signature_path(MANIFEST_FILE)))
    }

    /// Get the Ed25519 public key from the manifest.
    ///
    /// The SLH-DSA key is in [`Manifest::slh_dsa_public_key`].
    #[must_use]
    pub fn public_key(&self) -> Option<&str> {
        self.manifest.public_key.as_deref()
    }

    /// Verify the manifest signature.
    ///
    /// Always succeeds for [`SignatureCheck::Skip`].
    pub fn verify_manifest_signature(&mut self, check: SignatureCheck<'_>) -> BundleResult<()> {
        for (algorithm, public_key) in self.keys_for(check)? {
            let data = self.manifest_json.as_bytes();
            verify_file_signature(
                &mut self.archive,
                MANIFEST_FILE,
                data,
                algorithm,
                &public_key,
            )?;
        }
        Ok(())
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
        for (algorithm, public_key) in self.keys_for(check)? {
            verify_file_signature(
                &mut self.archive,
                library_path,
                library_data,
                algorithm,
                &public_key,
            )?;
        }
        Ok(())
    }

    /// The keys to verify signatures with, and their algorithms. Empty to skip verification.
    fn keys_for(&self, check: SignatureCheck<'_>) -> BundleResult<Vec<(Algorithm, String)>> {
        match check {
            SignatureCheck::TrustedKey(key) => {
                let algorithm = Algorithm::of_key(key).ok_or_else(|| {
                    BundleError::SignatureVerificationFailed(
                        "Invalid public key: unknown algorithm".to_string(),
                    )
                })?;
                Ok(vec![(algorithm, key.to_string())])
            }
            SignatureCheck::EmbeddedKeyIntegrityOnly => {
                let keys: Vec<(Algorithm, String)> = [
                    (Algorithm::Ed25519, &self.manifest.public_key),
                    (Algorithm::SlhDsa, &self.manifest.slh_dsa_public_key),
                ]
                .into_iter()
                .filter_map(|(algorithm, key)| Some((algorithm, key.clone()?)))
                .collect();
                if keys.is_empty() {
                    return Err(BundleError::NoPublicKey);
                }
                Ok(keys)
            }
            SignatureCheck::Skip => Ok(Vec::new()),
        }
    }

    /// Extract and verify a variant of the library for a platform.
    ///
    /// Verifies the signatures of the manifest and the library as `check` says,
    /// and always verifies the library's checksum. Nothing is written to
    /// `output_dir` if verification fails.
    ///
    /// # Arguments
    ///
    /// * `platform` - Target platform
    /// * `variant` - Variant name, such as "release"
    /// * `output_dir` - Directory to extract to
    /// * `check` - Which key the signatures must match
    pub fn extract_library_verified<P: AsRef<Path>>(
        &mut self,
        platform: Platform,
        variant: &str,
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

        // Determine output filename. On Windows, joining a name such as "C:plugin.dll" gives a
        // path outside the output directory. The rule is the same on every OS
        let file_name = Path::new(&library_path)
            .file_name()
            .filter(|_| !library_path.contains(':'))
            .ok_or_else(|| {
                BundleError::InvalidManifest(format!("Invalid library path: {library_path:?}"))
            })?;

        // Create output directory
        fs::create_dir_all(output_dir)?;

        let output_path = output_dir.join(file_name);

        replace_file(&output_path, &contents)?;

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

/// Verify `data` against the signature file of `algorithm` stored next to `path`.
fn verify_file_signature(
    archive: &mut ZipArchive<File>,
    path: &str,
    data: &[u8],
    algorithm: Algorithm,
    public_key: &str,
) -> BundleResult<()> {
    let sig_path = algorithm.signature_path(path);
    let sig_data = read_entry(archive, &sig_path, MAX_SIGNATURE_SIZE)?;
    let signature = String::from_utf8(sig_data).map_err(|e| {
        BundleError::SignatureVerificationFailed(format!("Invalid signature encoding: {e}"))
    })?;

    verify_minisign_signature(algorithm, public_key, data, &signature)
}

/// Read a file from the archive, if it is not larger than `limit` bytes.
fn read_entry(archive: &mut ZipArchive<File>, path: &str, limit: u64) -> BundleResult<Vec<u8>> {
    let file = archive.by_name(path).map_err(|e| match e {
        ZipError::FileNotFound => {
            BundleError::MissingFile(format!("File not found in bundle: {path}"))
        }
        // Such as an encrypted file
        e => archive_error(e),
    })?;

    // Counts the bytes, because the size that the archive states can be wrong
    let mut contents = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut contents)?;
    if contents.len() as u64 > limit {
        return Err(BundleError::FileTooLarge(format!(
            "{path} is larger than {limit} bytes"
        )));
    }
    Ok(contents)
}

fn into_string(contents: Vec<u8>) -> BundleResult<String> {
    String::from_utf8(contents).map_err(|e| {
        BundleError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            e.utf8_error(),
        ))
    })
}

/// Put a file with these contents at `path`.
///
/// Another program may have the old file loaded as a library, and overwriting it could crash
/// either program. So this puts a new file in its place, or keeps the old one if it is the same.
fn replace_file(path: &Path, contents: &[u8]) -> BundleResult<()> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let new_path = path.with_extension(format!("{}-{id}.tmp", std::process::id()));
    let result = fs::write(&new_path, contents).and_then(|()| fs::rename(&new_path, path));
    if result.is_err() {
        let _ = fs::remove_file(&new_path);
    }
    Ok(result?)
}

/// A signature algorithm. The public key's first two bytes name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Algorithm {
    /// Minisign 1: key "Ed", signatures in `.minisig` files.
    Ed25519,
    /// Minisign 2, SLH-DSA-SHA2-128s: key "SL", signatures in `.minisig2` files.
    SlhDsa,
}

impl Algorithm {
    /// The algorithm of a base64 public key. "RW" is the base64 form of "Ed" and "U0" of "SL".
    /// minisign-verify also accepts keys starting "ED", which names a signature algorithm.
    pub(crate) fn of_key(public_key_base64: &str) -> Option<Self> {
        match public_key_base64.trim().get(..2) {
            Some("RW") => Some(Self::Ed25519),
            Some("U0") => Some(Self::SlhDsa),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Ed25519 => "Ed25519",
            Self::SlhDsa => "SLH-DSA",
        }
    }

    /// The path of the signature file for the file at `path`.
    pub(crate) fn signature_path(self, path: &str) -> String {
        match self {
            Self::Ed25519 => format!("{path}.minisig"),
            Self::SlhDsa => format!("{path}.minisig2"),
        }
    }

    /// The number of lines in a signature file.
    fn signature_lines(self) -> usize {
        match self {
            Self::Ed25519 => 4,
            Self::SlhDsa => 3,
        }
    }
}

/// Verify a minisign signature made with a key of `algorithm`.
///
/// Minisign format:
/// - Public key: 2 bytes algorithm ID ("Ed" or "SL") + 8 bytes key ID + 32 bytes key
/// - Signature: 2 bytes algorithm ID + 8 bytes key ID + signature
///   - "ED" (0x45, 0x44) = Ed25519 over BLAKE2b-512 of the data, plus a global signature line
///   - "Ed" (0x45, 0x64) = legacy Ed25519 not hashed first, not accepted
///   - "SL" = SLH-DSA-SHA2-128s over SHA-256 of the data and the trusted comment
///
/// minisign-verify checks that the signature's algorithm matches the key's.
fn verify_minisign_signature(
    algorithm: Algorithm,
    public_key_base64: &str,
    data: &[u8],
    signature_content: &str,
) -> BundleResult<()> {
    use minisign_verify::{PublicKey, Signature};

    let public_key_base64 = public_key_base64.trim();
    let public_key = PublicKey::from_base64(public_key_base64).map_err(|e| {
        BundleError::SignatureVerificationFailed(format!("Invalid public key: {e}"))
    })?;
    if Algorithm::of_key(public_key_base64) != Some(algorithm) {
        return Err(BundleError::SignatureVerificationFailed(format!(
            "Invalid public key: not an {} key",
            algorithm.name()
        )));
    }

    if !has_minisign_format(signature_content, algorithm.signature_lines()) {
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

/// Check the parts of the signature format that `minisign-verify` does not: exactly
/// `line_count` lines, and comments without control characters.
fn has_minisign_format(signature_content: &str, line_count: usize) -> bool {
    let lines: Vec<&str> = signature_content.lines().collect();
    if lines.len() != line_count {
        return false;
    }
    let [untrusted_comment, _, trusted_comment, ..] = lines[..] else {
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
