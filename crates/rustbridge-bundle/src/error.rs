//! Error types for bundle operations.

use std::error::Error as StdError;
use std::fmt;

use thiserror::Error;

/// Errors that can occur during bundle operations.
///
/// New variants may be added in a minor release, so a `match` on this type
/// needs a wildcard arm.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum BundleError {
    /// I/O error during file operations.
    ///
    /// The message includes the wrapped error's message, so
    /// [`source`](std::error::Error::source) returns `None` rather than
    /// repeating it. Match on the variant to reach the wrapped error.
    #[error("I/O error: {0}")]
    Io(std::io::Error),

    /// JSON parsing or serialization error.
    ///
    /// The message includes the wrapped error's message, so
    /// [`source`](std::error::Error::source) returns `None` rather than
    /// repeating it. Match on the variant to reach the wrapped error.
    #[error("JSON error: {0}")]
    Json(serde_json::Error),

    /// Error reading or writing the bundle's ZIP container.
    #[error("Archive error: {0}")]
    Zip(ArchiveError),

    /// Manifest validation error.
    #[error("Invalid manifest: {0}")]
    InvalidManifest(String),

    /// Checksum mismatch.
    #[error("Checksum mismatch for {path}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: String,
        expected: String,
        actual: String,
    },

    /// Platform not supported in this bundle.
    #[error("Platform not supported: {0}")]
    UnsupportedPlatform(String),

    /// Missing required file in bundle.
    #[error("Missing required file: {0}")]
    MissingFile(String),

    /// A file in the bundle is larger than the loader accepts, once decompressed.
    #[error("File too large: {0}")]
    FileTooLarge(String),

    /// Library file not found.
    #[error("Library not found: {0}")]
    LibraryNotFound(String),

    /// Requested variant not found for platform.
    #[error("Variant '{variant}' not found for platform '{platform}'")]
    VariantNotFound { platform: String, variant: String },

    /// Invalid variant name format.
    #[error("Invalid variant name '{0}': must be lowercase alphanumeric with hyphens")]
    InvalidVariantName(String),

    /// Schema mismatch when combining bundles.
    #[error("Schema mismatch: {0}")]
    SchemaMismatch(String),

    /// Signature verification failed.
    #[error("Signature verification failed: {0}")]
    SignatureVerificationFailed(String),

    /// No public key available for verification.
    #[error("No public key available for signature verification")]
    NoPublicKey,

    /// A signing key could not be read or decrypted.
    #[error("Invalid signing key: {0}")]
    InvalidSigningKey(String),
}

// Written out instead of `#[from]`, which would also make the wrapped error the
// `source`, so that a printed error chain would show its message twice.
impl From<std::io::Error> for BundleError {
    fn from(err: std::io::Error) -> Self {
        BundleError::Io(err)
    }
}

impl From<serde_json::Error> for BundleError {
    fn from(err: serde_json::Error) -> Self {
        BundleError::Json(err)
    }
}

/// An error from the ZIP library that reads and writes bundles.
///
/// Opaque on purpose: the ZIP library's own error type is not part of this
/// crate's API, so upgrading that library is not a breaking change here. The
/// message is available through [`Display`](fmt::Display), and the underlying
/// error through [`std::error::Error::source`].
#[derive(Debug)]
pub struct ArchiveError {
    inner: zip::result::ZipError,
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.inner, f)
    }
}

impl StdError for ArchiveError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&self.inner)
    }
}

/// Converts a ZIP library error into a [`BundleError`].
///
/// Deliberately not a `From` impl: a public `impl From<zip::result::ZipError>
/// for BundleError` would put the ZIP library's type back into this crate's
/// API. Use as `.map_err(archive_error)?`.
pub(crate) fn archive_error(err: zip::result::ZipError) -> BundleError {
    BundleError::Zip(ArchiveError { inner: err })
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]

    use super::*;

    #[test]
    fn BundleError___io___displays_message() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
        let err: BundleError = io_err.into();

        assert!(err.to_string().contains("I/O error"));
    }

    #[test]
    fn BundleError___invalid_manifest___displays_message() {
        let err = BundleError::InvalidManifest("missing name".to_string());

        assert_eq!(err.to_string(), "Invalid manifest: missing name");
    }

    #[test]
    fn BundleError___checksum_mismatch___displays_all_fields() {
        let err = BundleError::ChecksumMismatch {
            path: "lib/test.so".to_string(),
            expected: "sha256:expected".to_string(),
            actual: "sha256:actual".to_string(),
        };

        let msg = err.to_string();
        assert!(msg.contains("lib/test.so"));
        assert!(msg.contains("sha256:expected"));
        assert!(msg.contains("sha256:actual"));
    }

    #[test]
    fn BundleError___unsupported_platform___displays_platform() {
        let err = BundleError::UnsupportedPlatform("linux-arm".to_string());

        assert_eq!(err.to_string(), "Platform not supported: linux-arm");
    }

    #[test]
    fn BundleError___missing_file___displays_path() {
        let err = BundleError::MissingFile("manifest.json".to_string());

        assert_eq!(err.to_string(), "Missing required file: manifest.json");
    }

    #[test]
    fn BundleError___library_not_found___displays_path() {
        let err = BundleError::LibraryNotFound("/path/to/lib.so".to_string());

        assert_eq!(err.to_string(), "Library not found: /path/to/lib.so");
    }

    #[test]
    fn BundleError___from_io_error___converts() {
        let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied");
        let bundle_err: BundleError = io_err.into();

        assert!(matches!(bundle_err, BundleError::Io(_)));
    }

    #[test]
    fn BundleError___variant_not_found___displays_details() {
        let err = BundleError::VariantNotFound {
            platform: "linux-x86_64".to_string(),
            variant: "debug".to_string(),
        };

        let msg = err.to_string();
        assert!(msg.contains("debug"));
        assert!(msg.contains("linux-x86_64"));
    }

    #[test]
    fn BundleError___invalid_variant_name___displays_name() {
        let err = BundleError::InvalidVariantName("INVALID".to_string());

        assert_eq!(
            err.to_string(),
            "Invalid variant name 'INVALID': must be lowercase alphanumeric with hyphens"
        );
    }

    #[test]
    fn BundleError___schema_mismatch___displays_reason() {
        let err = BundleError::SchemaMismatch("checksums differ".to_string());

        assert_eq!(err.to_string(), "Schema mismatch: checksums differ");
    }

    #[test]
    fn BundleError___io___has_no_source() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");

        let err: BundleError = io_err.into();

        assert_eq!(err.to_string(), "I/O error: file not found");
        assert!(StdError::source(&err).is_none());
    }

    #[test]
    fn BundleError___json___has_no_source() {
        let json_err = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
        let json_msg = json_err.to_string();

        let err: BundleError = json_err.into();

        assert_eq!(err.to_string(), format!("JSON error: {json_msg}"));
        assert!(StdError::source(&err).is_none());
    }

    #[test]
    fn BundleError___zip___displays_message_and_keeps_source() {
        let err = archive_error(zip::result::ZipError::FileNotFound);

        assert!(err.to_string().starts_with("Archive error: "));
        let BundleError::Zip(archive) = &err else {
            panic!("expected BundleError::Zip, got {err:?}");
        };
        assert!(StdError::source(archive).is_some());
    }
}
