//! Bundle creation utilities.
//!
//! The [`BundleBuilder`] provides a fluent API for creating `.rbp` bundle archives.

use crate::error::archive_error;
#[cfg(any(test, feature = "sign"))]
use crate::loader::Algorithm;
use crate::signing::SigningKey;
use crate::{BundleError, BundleResult, MANIFEST_FILE, Manifest, Platform};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Builder for creating plugin bundles.
///
/// # Example
///
/// ```no_run
/// use rustbridge_bundle::{BundleBuilder, Manifest, Platform};
///
/// let manifest = Manifest::new("my-plugin", "1.0.0");
/// let builder = BundleBuilder::new(manifest)
///     .add_library(Platform::LinuxX86_64, "target/release/libmyplugin.so")?
///     .add_schema_file("schema/messages.h", "include/messages.h")?;
///
/// builder.write("my-plugin-1.0.0.rbp")?;
/// # Ok::<(), rustbridge_bundle::BundleError>(())
/// ```
#[derive(Debug)]
pub struct BundleBuilder {
    manifest: Manifest,
    files: Vec<BundleFile>,
    /// At most one key per algorithm, in algorithm order.
    signing_keys: Vec<SigningKey>,
}

/// A file to include in the bundle.
#[derive(Debug)]
struct BundleFile {
    /// Path within the bundle archive.
    archive_path: String,
    /// File contents.
    contents: Vec<u8>,
}

impl BundleBuilder {
    /// Create a new bundle builder with the given manifest.
    #[must_use]
    pub fn new(manifest: Manifest) -> Self {
        Self {
            manifest,
            files: Vec::new(),
            signing_keys: Vec::new(),
        }
    }

    /// Add a key to sign the bundle with.
    ///
    /// The key signs the manifest and every library, and its public key is embedded in
    /// the manifest: in `public_key` for an Ed25519 key, `slh_dsa_public_key` for an
    /// SLH-DSA key. To sign with both algorithms, call this once with each kind of key.
    /// A second key of the same algorithm replaces the first.
    ///
    /// Build the key with [`SigningKey::from_minisign`].
    #[cfg(any(test, feature = "sign"))]
    #[must_use]
    pub fn with_signing_key(mut self, key: SigningKey) -> Self {
        let algorithm = key.algorithm();
        let public_key = Some(key.public_key_base64().to_string());
        match algorithm {
            Algorithm::Ed25519 => self.manifest.public_key = public_key,
            Algorithm::SlhDsa => self.manifest.slh_dsa_public_key = public_key,
        }
        self.signing_keys
            .retain(|other| other.algorithm() != algorithm);
        self.signing_keys.push(key);
        self.signing_keys.sort_by_key(SigningKey::algorithm);
        self
    }

    /// Add a platform-specific library to the bundle as the release variant.
    ///
    /// This reads the library file, computes its SHA256 checksum,
    /// and updates the manifest with the platform information.
    ///
    /// This is a convenience method that adds the library as the `release` variant.
    /// For other variants, use `add_library_variant` instead.
    pub fn add_library<P: AsRef<Path>>(
        self,
        platform: Platform,
        library_path: P,
    ) -> BundleResult<Self> {
        self.add_library_variant(platform, "release", library_path)
    }

    /// Add a variant-specific library to the bundle.
    ///
    /// This reads the library file, computes its SHA256 checksum,
    /// and updates the manifest with the platform and variant information.
    ///
    /// # Arguments
    /// * `platform` - Target platform
    /// * `variant` - Variant name (e.g., "release", "debug")
    /// * `library_path` - Path to the library file
    pub fn add_library_variant<P: AsRef<Path>>(
        mut self,
        platform: Platform,
        variant: &str,
        library_path: P,
    ) -> BundleResult<Self> {
        let library_path = library_path.as_ref();

        // Read the library file
        let contents = fs::read(library_path).map_err(|e| {
            BundleError::LibraryNotFound(format!("{}: {}", library_path.display(), e))
        })?;

        // Compute SHA256 checksum
        let checksum = compute_sha256(&contents);

        // Determine the archive path (now includes variant)
        let file_name = library_path
            .file_name()
            .ok_or_else(|| {
                BundleError::InvalidManifest(format!(
                    "Invalid library path: {}",
                    library_path.display()
                ))
            })?
            .to_string_lossy();
        let archive_path = format!("lib/{}/{}/{}", platform.as_str(), variant, file_name);

        // Update manifest
        self.manifest
            .add_platform_variant(platform, variant, &archive_path, &checksum, None);

        // Add to files list
        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add a variant-specific library with build metadata.
    ///
    /// Similar to `add_library_variant` but also attaches build metadata
    /// to the variant (e.g., compiler flags, features, etc.).
    pub fn add_library_variant_with_build<P: AsRef<Path>>(
        mut self,
        platform: Platform,
        variant: &str,
        library_path: P,
        build: serde_json::Value,
    ) -> BundleResult<Self> {
        let library_path = library_path.as_ref();

        // Read the library file
        let contents = fs::read(library_path).map_err(|e| {
            BundleError::LibraryNotFound(format!("{}: {}", library_path.display(), e))
        })?;

        // Compute SHA256 checksum
        let checksum = compute_sha256(&contents);

        // Determine the archive path
        let file_name = library_path
            .file_name()
            .ok_or_else(|| {
                BundleError::InvalidManifest(format!(
                    "Invalid library path: {}",
                    library_path.display()
                ))
            })?
            .to_string_lossy();
        let archive_path = format!("lib/{}/{}/{}", platform.as_str(), variant, file_name);

        // Update manifest with build metadata
        self.manifest.add_platform_variant(
            platform,
            variant,
            &archive_path,
            &checksum,
            Some(build),
        );

        // Add to files list
        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add a schema file to the bundle.
    ///
    /// Schema files are stored in the `schema/` directory within the bundle.
    ///
    /// The schema format is automatically detected from the file extension:
    /// - `.h` -> "c-header"
    /// - `.json` -> "json-schema"
    /// - Others -> "unknown"
    pub fn add_schema_file<P: AsRef<Path>>(
        mut self,
        source_path: P,
        archive_name: &str,
    ) -> BundleResult<Self> {
        let source_path = source_path.as_ref();

        let contents = fs::read(source_path).map_err(|e| {
            BundleError::Io(std::io::Error::new(
                e.kind(),
                format!(
                    "Failed to read schema file {}: {}",
                    source_path.display(),
                    e
                ),
            ))
        })?;

        // Compute checksum
        let checksum = compute_sha256(&contents);

        // Detect format from extension
        let format = detect_schema_format(archive_name);

        let archive_path = format!("schema/{archive_name}");

        // Add to manifest
        self.manifest.add_schema(
            archive_name.to_string(),
            archive_path.clone(),
            format,
            checksum,
            None, // No description by default
        );

        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add a documentation file to the bundle.
    ///
    /// Documentation files are stored in the `docs/` directory within the bundle.
    pub fn add_doc_file<P: AsRef<Path>>(
        mut self,
        source_path: P,
        archive_name: &str,
    ) -> BundleResult<Self> {
        let source_path = source_path.as_ref();

        let contents = fs::read(source_path).map_err(|e| {
            BundleError::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to read doc file {}: {}", source_path.display(), e),
            ))
        })?;

        let archive_path = format!("docs/{archive_name}");

        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add raw bytes as a file in the bundle.
    pub fn add_bytes(mut self, archive_path: &str, contents: Vec<u8>) -> Self {
        self.files.push(BundleFile {
            archive_path: archive_path.to_string(),
            contents,
        });
        self
    }

    /// Set the build information for the bundle.
    pub fn with_build_info(mut self, build_info: crate::BuildInfo) -> Self {
        self.manifest.set_build_info(build_info);
        self
    }

    /// Set the SBOM paths.
    pub fn with_sbom(mut self, sbom: crate::Sbom) -> Self {
        self.manifest.set_sbom(sbom);
        self
    }

    /// Add a notices file to the bundle.
    ///
    /// The file will be stored in the `docs/` directory.
    pub fn add_notices_file<P: AsRef<Path>>(mut self, source_path: P) -> BundleResult<Self> {
        let source_path = source_path.as_ref();

        let contents = fs::read(source_path).map_err(|e| {
            BundleError::Io(std::io::Error::new(
                e.kind(),
                format!(
                    "Failed to read notices file {}: {}",
                    source_path.display(),
                    e
                ),
            ))
        })?;

        let archive_path = "docs/NOTICES.txt".to_string();
        self.manifest.set_notices(archive_path.clone());

        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add the plugin's license file to the bundle.
    ///
    /// The file will be stored in the `legal/` directory as `LICENSE`.
    /// This is for the plugin's own license, not third-party notices.
    pub fn add_license_file<P: AsRef<Path>>(mut self, source_path: P) -> BundleResult<Self> {
        let source_path = source_path.as_ref();

        let contents = fs::read(source_path).map_err(|e| {
            BundleError::Io(std::io::Error::new(
                e.kind(),
                format!(
                    "Failed to read license file {}: {}",
                    source_path.display(),
                    e
                ),
            ))
        })?;

        let archive_path = "legal/LICENSE".to_string();
        self.manifest.set_license_file(archive_path.clone());

        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Add an SBOM file to the bundle.
    ///
    /// The file will be stored in the `sbom/` directory.
    pub fn add_sbom_file<P: AsRef<Path>>(
        mut self,
        source_path: P,
        archive_name: &str,
    ) -> BundleResult<Self> {
        let source_path = source_path.as_ref();

        let contents = fs::read(source_path).map_err(|e| {
            BundleError::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to read SBOM file {}: {}", source_path.display(), e),
            ))
        })?;

        let archive_path = format!("sbom/{archive_name}");

        self.files.push(BundleFile {
            archive_path,
            contents,
        });

        Ok(self)
    }

    /// Write the bundle to a file.
    pub fn write<P: AsRef<Path>>(self, output_path: P) -> BundleResult<()> {
        let output_path = output_path.as_ref();

        // Validate the manifest
        self.manifest.validate()?;

        // Loaders ignore platforms they don't know, but a new bundle should not have any
        let mut platforms = self.manifest.platforms.keys();
        if let Some(unknown) = platforms.find(|key| Platform::parse(key).is_none()) {
            return Err(BundleError::InvalidManifest(format!(
                "unknown platform: {unknown}"
            )));
        }

        // Loaders do not extract libraries with such paths
        let mut variants = self
            .manifest
            .platforms
            .values()
            .flat_map(|platform| platform.variants.values());
        if let Some(variant) = variants.find(|variant| variant.library.contains(':')) {
            return Err(BundleError::InvalidManifest(format!(
                "library path must not contain ':': {}",
                variant.library
            )));
        }

        // Loaders do not extract schemas with other names
        if let Some(name) = self.schema_names().find(|name| !is_valid_schema_name(name)) {
            return Err(BundleError::InvalidManifest(format!(
                "schema name cannot be used as a file name: {name:?}"
            )));
        }

        // Create the ZIP file
        let file = File::create(output_path)?;
        let mut zip = ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        // Write manifest.json
        let manifest_json = self.manifest.to_json()?;
        zip.start_file(MANIFEST_FILE, options)
            .map_err(archive_error)?;
        zip.write_all(manifest_json.as_bytes())?;

        // Write one signature file per signing key: manifest.json.minisig and .minisig2
        let write_signatures = |zip: &mut ZipWriter<File>, path: &str, data: &[u8]| {
            for key in &self.signing_keys {
                let signature = key.sign(data)?;
                zip.start_file(key.algorithm().signature_path(path), options)
                    .map_err(archive_error)?;
                zip.write_all(signature.as_bytes())?;
            }
            BundleResult::Ok(())
        };
        write_signatures(&mut zip, MANIFEST_FILE, manifest_json.as_bytes())?;

        // Write all other files
        for bundle_file in &self.files {
            zip.start_file(&bundle_file.archive_path, options)
                .map_err(archive_error)?;
            zip.write_all(&bundle_file.contents)?;

            // Sign library files (in lib/ or bridge/ directory)
            if bundle_file.archive_path.starts_with("lib/")
                || bundle_file.archive_path.starts_with("bridge/")
            {
                write_signatures(&mut zip, &bundle_file.archive_path, &bundle_file.contents)?;
            }
        }

        zip.finish().map_err(archive_error)?;

        Ok(())
    }

    /// Set variant-level build info (v1.1).
    ///
    /// The variant must already exist for the given platform.
    pub fn set_variant_build_info(
        &mut self,
        platform: Platform,
        variant: &str,
        build_info: crate::BuildInfo,
    ) -> BundleResult<()> {
        let variant_info = self.get_variant_mut(platform, variant)?;
        variant_info.build_info = Some(build_info);
        Ok(())
    }

    /// Set variant-level SBOM (v1.1).
    pub fn set_variant_sbom(
        &mut self,
        platform: Platform,
        variant: &str,
        sbom: crate::Sbom,
    ) -> BundleResult<()> {
        let variant_info = self.get_variant_mut(platform, variant)?;
        variant_info.sbom = Some(sbom);
        Ok(())
    }

    /// Set variant-level schema checksum (v1.1).
    pub fn set_variant_schema_checksum(
        &mut self,
        platform: Platform,
        variant: &str,
        checksum: String,
    ) -> BundleResult<()> {
        let variant_info = self.get_variant_mut(platform, variant)?;
        variant_info.schema_checksum = Some(checksum);
        Ok(())
    }

    /// Set variant-level schemas (v1.1).
    pub fn set_variant_schemas(
        &mut self,
        platform: Platform,
        variant: &str,
        schemas: std::collections::HashMap<String, crate::SchemaInfo>,
    ) -> BundleResult<()> {
        let variant_info = self.get_variant_mut(platform, variant)?;
        variant_info.schemas = schemas;
        Ok(())
    }

    /// The names of all schemas in the manifest, including those of single variants.
    fn schema_names(&self) -> impl Iterator<Item = &String> {
        let variants = self
            .manifest
            .platforms
            .values()
            .flat_map(|platform| platform.variants.values());
        self.manifest
            .schemas
            .keys()
            .chain(variants.flat_map(|variant| variant.schemas.keys()))
    }

    /// Get a mutable reference to a specific variant.
    fn get_variant_mut(
        &mut self,
        platform: Platform,
        variant: &str,
    ) -> BundleResult<&mut crate::VariantInfo> {
        let platform_info = self
            .manifest
            .platforms
            .get_mut(platform.as_str())
            .ok_or_else(|| {
                BundleError::UnsupportedPlatform(format!(
                    "Platform {} not in manifest",
                    platform.as_str()
                ))
            })?;
        platform_info
            .variants
            .get_mut(variant)
            .ok_or_else(|| BundleError::VariantNotFound {
                platform: platform.as_str().to_string(),
                variant: variant.to_string(),
            })
    }

    /// Get the current manifest (for inspection).
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Get a mutable reference to the manifest (for modification).
    pub fn manifest_mut(&mut self) -> &mut Manifest {
        &mut self.manifest
    }
}

/// Compute SHA256 hash of data and return as hex string.
pub fn compute_sha256(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let result = hasher.finalize();
    hex::encode(result)
}

/// Verify SHA256 checksum of data.
pub fn verify_sha256(data: &[u8], expected: &str) -> bool {
    let actual = compute_sha256(data);

    // Handle both "sha256:xxx" and raw "xxx" formats
    let expected_hex = expected.strip_prefix("sha256:").unwrap_or(expected);

    actual == expected_hex
}

/// Whether loaders can extract a schema with this name: it is a file name, or a relative path with
/// `/`, that stays inside the output directory on every operating system.
///
/// The loaders have the same rule. See `testdata/schema_names.json`.
fn is_valid_schema_name(name: &str) -> bool {
    !name.contains([':', '\0'])
        && name
            .split(['/', '\\'])
            // Windows ignores dots and spaces at the end of a name
            .all(|part| !part.trim_matches(['.', ' ']).is_empty())
}

/// Detect schema format from file extension.
fn detect_schema_format(filename: &str) -> String {
    if filename.ends_with(".h") || filename.ends_with(".hpp") {
        "c-header".to_string()
    } else if filename.ends_with(".json") {
        "json-schema".to_string()
    } else {
        "unknown".to_string()
    }
}

#[cfg(test)]
#[path = "builder_tests.rs"]
mod builder_tests;
