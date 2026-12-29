#![allow(non_snake_case)]

use super::*;
use tempfile::TempDir;

#[test]
fn compute_sha256___returns_consistent_hash() {
    let data = b"hello world";
    let hash1 = compute_sha256(data);
    let hash2 = compute_sha256(data);

    assert_eq!(hash1, hash2);
    assert_eq!(hash1.len(), 64); // SHA256 is 32 bytes = 64 hex chars
}

#[test]
fn compute_sha256___different_data___different_hash() {
    let hash1 = compute_sha256(b"hello");
    let hash2 = compute_sha256(b"world");

    assert_ne!(hash1, hash2);
}

#[test]
fn compute_sha256___empty_data___returns_valid_hash() {
    let hash = compute_sha256(b"");

    assert_eq!(hash.len(), 64);
    // Known SHA256 of empty string
    assert_eq!(
        hash,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn verify_sha256___accepts_valid_checksum() {
    let data = b"hello world";
    let checksum = compute_sha256(data);

    assert!(verify_sha256(data, &checksum));
    assert!(verify_sha256(data, &format!("sha256:{checksum}")));
}

#[test]
fn verify_sha256___rejects_invalid_checksum() {
    let data = b"hello world";

    assert!(!verify_sha256(data, "invalid"));
    assert!(!verify_sha256(data, "sha256:invalid"));
}

#[test]
fn verify_sha256___case_sensitive___rejects_uppercase() {
    let data = b"hello world";
    let checksum = compute_sha256(data).to_uppercase();

    assert!(!verify_sha256(data, &checksum));
}

#[test]
fn BundleBuilder___add_bytes___adds_file() {
    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest).add_bytes("test.txt", b"hello".to_vec());

    assert_eq!(builder.files.len(), 1);
    assert_eq!(builder.files[0].archive_path, "test.txt");
    assert_eq!(builder.files[0].contents, b"hello");
}

#[test]
fn BundleBuilder___add_bytes___multiple_files() {
    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_bytes("file1.txt", b"content1".to_vec())
        .add_bytes("file2.txt", b"content2".to_vec())
        .add_bytes("dir/file3.txt", b"content3".to_vec());

    assert_eq!(builder.files.len(), 3);
}

#[test]
fn BundleBuilder___add_library___nonexistent_file___returns_error() {
    let manifest = Manifest::new("test", "1.0.0");
    let result = BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, "/nonexistent/path/libtest.so");

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, BundleError::LibraryNotFound(_)));
    assert!(err.to_string().contains("/nonexistent/path/libtest.so"));
}

#[test]
fn BundleBuilder___add_library___valid_file___computes_checksum() {
    let temp_dir = TempDir::new().unwrap();
    let lib_path = temp_dir.path().join("libtest.so");
    fs::write(&lib_path, b"fake library").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap();

    let platform_info = builder
        .manifest
        .get_platform(Platform::LinuxX86_64)
        .unwrap();
    let release = platform_info.release().unwrap();
    assert!(release.checksum.starts_with("sha256:"));
    assert_eq!(release.library, "lib/linux-x86_64/release/libtest.so");
}

#[test]
fn BundleBuilder___add_library_variant___adds_multiple_variants() {
    let temp_dir = TempDir::new().unwrap();
    let release_lib = temp_dir.path().join("libtest_release.so");
    let debug_lib = temp_dir.path().join("libtest_debug.so");
    fs::write(&release_lib, b"release library").unwrap();
    fs::write(&debug_lib, b"debug library").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_library_variant(Platform::LinuxX86_64, "release", &release_lib)
        .unwrap()
        .add_library_variant(Platform::LinuxX86_64, "debug", &debug_lib)
        .unwrap();

    let platform_info = builder
        .manifest
        .get_platform(Platform::LinuxX86_64)
        .unwrap();

    assert!(platform_info.has_variant("release"));
    assert!(platform_info.has_variant("debug"));

    let release = platform_info.variant("release").unwrap();
    let debug = platform_info.variant("debug").unwrap();

    assert_eq!(
        release.library,
        "lib/linux-x86_64/release/libtest_release.so"
    );
    assert_eq!(debug.library, "lib/linux-x86_64/debug/libtest_debug.so");
}

#[test]
fn BundleBuilder___add_library___multiple_platforms() {
    let temp_dir = TempDir::new().unwrap();

    let linux_lib = temp_dir.path().join("libtest.so");
    let macos_lib = temp_dir.path().join("libtest.dylib");
    fs::write(&linux_lib, b"linux lib").unwrap();
    fs::write(&macos_lib, b"macos lib").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &linux_lib)
        .unwrap()
        .add_library(Platform::DarwinAarch64, &macos_lib)
        .unwrap();

    assert!(builder.manifest.supports_platform(Platform::LinuxX86_64));
    assert!(builder.manifest.supports_platform(Platform::DarwinAarch64));
    assert!(!builder.manifest.supports_platform(Platform::WindowsX86_64));
}

#[test]
fn BundleBuilder___add_schema_file___nonexistent___returns_error() {
    let manifest = Manifest::new("test", "1.0.0");
    let result = BundleBuilder::new(manifest).add_schema_file("/nonexistent/schema.h", "schema.h");

    assert!(result.is_err());
}

#[test]
fn BundleBuilder___add_schema_file___detects_c_header_format() {
    let temp_dir = TempDir::new().unwrap();
    let schema_path = temp_dir.path().join("messages.h");
    fs::write(&schema_path, b"#include <stdint.h>").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_schema_file(&schema_path, "messages.h")
        .unwrap();

    let schema_info = builder.manifest.schemas.get("messages.h").unwrap();
    assert_eq!(schema_info.format, "c-header");
}

#[test]
fn BundleBuilder___add_schema_file___detects_json_schema_format() {
    let temp_dir = TempDir::new().unwrap();
    let schema_path = temp_dir.path().join("schema.json");
    fs::write(&schema_path, b"{}").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_schema_file(&schema_path, "schema.json")
        .unwrap();

    let schema_info = builder.manifest.schemas.get("schema.json").unwrap();
    assert_eq!(schema_info.format, "json-schema");
}

#[test]
fn BundleBuilder___add_schema_file___unknown_format() {
    let temp_dir = TempDir::new().unwrap();
    let schema_path = temp_dir.path().join("schema.xyz");
    fs::write(&schema_path, b"content").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_schema_file(&schema_path, "schema.xyz")
        .unwrap();

    let schema_info = builder.manifest.schemas.get("schema.xyz").unwrap();
    assert_eq!(schema_info.format, "unknown");
}

#[test]
fn BundleBuilder___write___invalid_manifest___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let output_path = temp_dir.path().join("test.rbp");

    // Manifest without any platforms is invalid
    let manifest = Manifest::new("test", "1.0.0");
    let result = BundleBuilder::new(manifest).write(&output_path);

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, BundleError::InvalidManifest(_)));
}

#[test]
fn BundleBuilder___write___creates_valid_bundle() {
    let temp_dir = TempDir::new().unwrap();
    let lib_path = temp_dir.path().join("libtest.so");
    let output_path = temp_dir.path().join("test.rbp");
    fs::write(&lib_path, b"fake library").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .write(&output_path)
        .unwrap();

    assert!(output_path.exists());

    // Verify it's a valid ZIP
    let file = File::open(&output_path).unwrap();
    let archive = zip::ZipArchive::new(file).unwrap();
    assert!(archive.len() >= 2); // manifest + library
}

#[test]
fn BundleBuilder___manifest_mut___allows_modification() {
    let manifest = Manifest::new("test", "1.0.0");
    let mut builder = BundleBuilder::new(manifest);

    builder.manifest_mut().plugin.description = Some("Modified".to_string());

    assert_eq!(
        builder.manifest().plugin.description,
        Some("Modified".to_string())
    );
}

#[test]
fn detect_schema_format___hpp_extension___returns_c_header() {
    assert_eq!(detect_schema_format("types.hpp"), "c-header");
}

// ========================================================================
// Minisign Signature Tests
// ========================================================================
// These tests verify that minisign signature generation and verification
// work correctly. The test vectors are used as reference for consumer
// language implementations (Java, C#, Python).

#[test]
fn sign_data___generates_verifiable_signature() {
    use minisign::{KeyAlgorithm, KeyPair, PublicKey};
    use std::io::Cursor;

    // Generate a test keypair
    let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();

    // Test data
    let test_data = b"Hello, rustbridge!";

    // Sign the data
    let mut reader = Cursor::new(test_data.as_slice());
    let signature_box = minisign::sign(
        Some(&keypair.pk),
        &keypair.sk,
        &mut reader,
        Some("trusted comment"),
        Some("untrusted comment"),
    )
    .unwrap();

    // Verify the signature
    let pk = PublicKey::from_base64(&keypair.pk.to_base64()).unwrap();
    let mut verify_reader = Cursor::new(test_data.as_slice());
    let result = minisign::verify(&pk, &signature_box, &mut verify_reader, true, false, false);

    assert!(result.is_ok(), "Signature verification should succeed");
}

#[test]
fn sign_data___wrong_data___verification_fails() {
    use minisign::{KeyAlgorithm, KeyPair, PublicKey};
    use std::io::Cursor;

    let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let test_data = b"Hello, rustbridge!";
    let wrong_data = b"Hello, rustbridge?"; // Changed ! to ?

    // Sign the original data
    let mut reader = Cursor::new(test_data.as_slice());
    let signature_box =
        minisign::sign(Some(&keypair.pk), &keypair.sk, &mut reader, None, None).unwrap();

    // Try to verify with wrong data
    let pk = PublicKey::from_base64(&keypair.pk.to_base64()).unwrap();
    let mut verify_reader = Cursor::new(wrong_data.as_slice());
    let result = minisign::verify(&pk, &signature_box, &mut verify_reader, true, false, false);

    assert!(result.is_err(), "Verification should fail with wrong data");
}

#[test]
fn sign_data___signature_format___has_prehash_algorithm_id() {
    use base64::Engine;
    use minisign::{KeyAlgorithm, KeyPair};
    use std::io::Cursor;

    let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let test_data = b"test";

    let mut reader = Cursor::new(test_data.as_slice());
    let signature_box = minisign::sign(
        Some(&keypair.pk),
        &keypair.sk,
        &mut reader,
        Some("trusted"),
        Some("untrusted"),
    )
    .unwrap();

    let sig_string = signature_box.into_string();
    let lines: Vec<&str> = sig_string.lines().collect();

    // The signature line is the second line
    let sig_base64 = lines[1];
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(sig_base64)
        .unwrap();

    // First two bytes should be "ED" (0x45, 0x44) for prehashed signatures
    assert_eq!(sig_bytes[0], 0x45, "First byte should be 'E'");
    assert_eq!(
        sig_bytes[1], 0x44,
        "Second byte should be 'D' for prehashed"
    );
    assert_eq!(sig_bytes.len(), 74, "Signature should be 74 bytes");
}

#[test]
fn sign_data___public_key_format___has_ed_algorithm_id() {
    use base64::Engine;
    use minisign::{KeyAlgorithm, KeyPair};

    let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let pk_base64 = keypair.pk.to_base64();
    let pk_bytes = base64::engine::general_purpose::STANDARD
        .decode(&pk_base64)
        .unwrap();

    // First two bytes should be "Ed" (0x45, 0x64) for public keys
    assert_eq!(pk_bytes[0], 0x45, "First byte should be 'E'");
    assert_eq!(
        pk_bytes[1], 0x64,
        "Second byte should be 'd' for public key"
    );
    assert_eq!(pk_bytes.len(), 42, "Public key should be 42 bytes");
}

#[test]
fn BundleBuilder___add_license_file___adds_file_to_legal_dir() {
    let temp_dir = TempDir::new().unwrap();
    let license_path = temp_dir.path().join("LICENSE");
    fs::write(&license_path, b"MIT License\n\nCopyright...").unwrap();

    let manifest = Manifest::new("test", "1.0.0");
    let builder = BundleBuilder::new(manifest)
        .add_license_file(&license_path)
        .unwrap();

    // Check file was added
    assert_eq!(builder.files.len(), 1);
    assert_eq!(builder.files[0].archive_path, "legal/LICENSE");

    // Check manifest was updated
    assert_eq!(builder.manifest.get_license_file(), Some("legal/LICENSE"));
}

#[test]
fn BundleBuilder___add_license_file___nonexistent___returns_error() {
    let manifest = Manifest::new("test", "1.0.0");
    let result = BundleBuilder::new(manifest).add_license_file("/nonexistent/LICENSE");

    assert!(result.is_err());
}

#[test]
fn BundleBuilder___write_unknown_platform___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let mut manifest = Manifest::new("test", "1.0.0");
    manifest.add_platform(Platform::LinuxX86_64, "lib/libtest.so", "abc123");
    let info = manifest.platforms["linux-x86_64"].clone();
    manifest.platforms.insert("future-cpu".to_string(), info);

    let result = BundleBuilder::new(manifest).write(temp_dir.path().join("test.rbp"));

    assert!(result.unwrap_err().to_string().contains("unknown platform"));
}

/// The shared schema names that every loader refuses to extract, or extracts, as given by `valid`.
fn shared_schema_names(valid: bool) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/schema_names.json");
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    cases
        .iter()
        .filter(|case| case["valid"].as_bool().unwrap() == valid)
        .map(|case| case["schema"].as_str().unwrap().to_string())
        .collect()
}

/// Write a bundle with this schema, for all variants or only in the release variant.
fn write_with_schema(dir: &Path, name: &str, in_variant: bool) -> BundleResult<()> {
    let source = dir.join("source");
    fs::write(&source, "{}")?;
    let mut builder = BundleBuilder::new(Manifest::new("test", "1.0.0"))
        .add_library(Platform::LinuxX86_64, &source)?
        .add_schema_file(&source, name)?;
    if in_variant {
        let schemas = std::mem::take(&mut builder.manifest_mut().schemas);
        builder.set_variant_schemas(Platform::LinuxX86_64, "release", schemas)?;
    }
    builder.write(dir.join("test.rbp"))
}

#[test]
fn BundleBuilder___write___schema_name_that_loaders_extract___succeeds() {
    let names = shared_schema_names(true);

    for name in &names {
        for in_variant in [false, true] {
            let dir = TempDir::new().unwrap();

            let result = write_with_schema(dir.path(), name, in_variant);

            assert!(result.is_ok(), "{name:?}: {result:?}");
        }
    }
    assert!(!names.is_empty());
}

#[test]
fn BundleBuilder___write___schema_name_that_loaders_refuse___returns_error_and_writes_nothing() {
    let names = shared_schema_names(false);

    for name in &names {
        for in_variant in [false, true] {
            let dir = TempDir::new().unwrap();

            let result = write_with_schema(dir.path(), name, in_variant);

            assert!(
                matches!(&result, Err(BundleError::InvalidManifest(message)) if message.contains(&format!("{name:?}"))),
                "{name:?}: {result:?}"
            );
            assert!(!dir.path().join("test.rbp").exists());
        }
    }
    assert!(!names.is_empty());
}

#[test]
fn BundleBuilder___write___library_name_that_loaders_refuse___returns_error_and_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let output = dir.path().join("test.rbp");
    let mut manifest = Manifest::new("test", "1.0.0");
    let path = "lib/linux-x86_64/release/C:test.so";
    manifest.add_platform_variant(Platform::LinuxX86_64, "release", path, "00", None);

    let result = BundleBuilder::new(manifest)
        .add_bytes(path, b"library".to_vec())
        .write(&output);

    assert!(
        matches!(&result, Err(BundleError::InvalidManifest(message)) if message.contains(path)),
        "{result:?}"
    );
    assert!(!output.exists());
}
