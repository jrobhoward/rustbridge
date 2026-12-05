#![allow(non_snake_case)]

use super::*;
use crate::builder::{BundleBuilder, compute_sha256};
use std::io::Write;
use tempfile::TempDir;

// Test vectors from the minisign-verify documentation and tests: signatures of "test"
const PUBLIC_KEY: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
const SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1633700835\tfile:test\tprehashed
wLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==
";
const LEGACY_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=
trusted comment: timestamp:1555779966\tfile:test
QtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==
";

#[test]
fn verify_minisign_signature___valid___succeeds() {
    let result = verify_minisign_signature(PUBLIC_KEY, b"test", SIGNATURE);

    assert!(result.is_ok());
}

#[test]
fn verify_minisign_signature___legacy_signature___is_rejected() {
    let result = verify_minisign_signature(PUBLIC_KEY, b"test", LEGACY_SIGNATURE);

    assert!(result.is_err());
}

#[test]
fn verify_minisign_signature___changed_trusted_comment___is_rejected() {
    let signature = SIGNATURE.replace("file:test", "file:other");

    let result = verify_minisign_signature(PUBLIC_KEY, b"test", &signature);

    assert!(result.is_err());
}

#[test]
fn verify_minisign_signature___shared_vectors___match_expected_result() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/minisign_vectors.json");
    let vectors: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();

    let wrong: Vec<&str> = vectors
        .iter()
        .filter(|vector| {
            let text = |field: &str| vector[field].as_str().unwrap();
            let result = verify_minisign_signature(
                text("public_key"),
                text("data").as_bytes(),
                text("signature"),
            );
            result.is_ok() != vector["valid"].as_bool().unwrap()
        })
        .map(|vector| vector["name"].as_str().unwrap())
        .collect();

    assert!(!vectors.is_empty());
    assert_eq!(wrong, Vec::<&str>::new());
}

// signed.rbp also has a file, a platform and manifest fields that this version does not know
#[test]
fn extract_library_verified___signed_bundle_from_future_version___succeeds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/signed.rbp");
    let temp_dir = TempDir::new().unwrap();
    let mut loader = BundleLoader::open(path).unwrap();

    let result = loader.extract_library_verified(
        Platform::LinuxX86_64,
        "release",
        temp_dir.path(),
        SignatureCheck::TrustedKey("RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn"),
    );

    assert!(result.unwrap().exists());
}

// Windows does not let a file be replaced while it is open
#[cfg(unix)]
#[test]
fn replace_file___old_file_in_use___leaves_old_contents_readable() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("libtest.so");
    fs::write(&path, b"old").unwrap();
    let mut in_use = File::open(&path).unwrap();

    replace_file(&path, b"new").unwrap();

    let mut old = Vec::new();
    in_use.read_to_end(&mut old).unwrap();
    assert_eq!(old, b"old");
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(fs::read_dir(temp_dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn replace_file___same_contents___keeps_the_file() {
    use std::os::unix::fs::MetadataExt;
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("libtest.so");
    fs::write(&path, b"same").unwrap();
    let inode = fs::metadata(&path).unwrap().ino();

    replace_file(&path, b"same").unwrap();

    assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
}

fn create_test_bundle(temp_dir: &TempDir) -> PathBuf {
    let bundle_path = temp_dir.path().join("test.rbp");

    // Create a fake library file
    let lib_path = temp_dir.path().join("libtest.so");
    fs::write(&lib_path, b"fake library contents").unwrap();

    // Build the bundle
    let manifest = Manifest::new("test-plugin", "1.0.0");
    BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .add_bytes("schema/messages.h", b"// header".to_vec())
        .write(&bundle_path)
        .unwrap();

    bundle_path
}

fn create_multi_platform_bundle(temp_dir: &TempDir) -> PathBuf {
    let bundle_path = temp_dir.path().join("multi.rbp");

    let linux_lib = temp_dir.path().join("libtest.so");
    let macos_lib = temp_dir.path().join("libtest.dylib");
    let windows_lib = temp_dir.path().join("test.dll");
    fs::write(&linux_lib, b"linux library").unwrap();
    fs::write(&macos_lib, b"macos library").unwrap();
    fs::write(&windows_lib, b"windows library").unwrap();

    let manifest = Manifest::new("multi-platform", "2.0.0");
    BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &linux_lib)
        .unwrap()
        .add_library(Platform::DarwinAarch64, &macos_lib)
        .unwrap()
        .add_library(Platform::WindowsX86_64, &windows_lib)
        .unwrap()
        .write(&bundle_path)
        .unwrap();

    bundle_path
}

#[test]
fn BundleLoader___open___reads_manifest() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let loader = BundleLoader::open(&bundle_path).unwrap();

    assert_eq!(loader.manifest().plugin.name, "test-plugin");
    assert_eq!(loader.manifest().plugin.version, "1.0.0");
}

#[test]
fn BundleLoader___open___nonexistent_file___returns_error() {
    let result = BundleLoader::open("/nonexistent/bundle.rbp");

    assert!(result.is_err());
}

#[test]
fn BundleLoader___open___not_a_zip___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let fake_bundle = temp_dir.path().join("fake.rbp");
    fs::write(&fake_bundle, b"not a zip file").unwrap();

    let result = BundleLoader::open(&fake_bundle);

    assert!(result.is_err());
}

#[test]
fn BundleLoader___open___missing_manifest___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = temp_dir.path().join("no-manifest.rbp");

    // Create a ZIP without manifest.json
    let file = File::create(&bundle_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("some-file.txt", options).unwrap();
    zip.write_all(b"content").unwrap();
    zip.finish().unwrap();

    let result = BundleLoader::open(&bundle_path);

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, BundleError::MissingFile(_)));
    assert!(err.to_string().contains("manifest.json"));
}

#[test]
fn BundleLoader___open___invalid_manifest_json___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = temp_dir.path().join("bad-manifest.rbp");

    // Create a ZIP with invalid JSON in manifest
    let file = File::create(&bundle_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("manifest.json", options).unwrap();
    zip.write_all(b"{ invalid json }").unwrap();
    zip.finish().unwrap();

    let result = BundleLoader::open(&bundle_path);

    assert!(result.is_err());
}

#[test]
fn BundleLoader___list_files___returns_all_files() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let loader = BundleLoader::open(&bundle_path).unwrap();
    let files = loader.list_files();

    assert!(files.iter().any(|f| f == "manifest.json"));
    assert!(files.iter().any(|f| f == "schema/messages.h"));
}

#[test]
fn BundleLoader___has_file___returns_true_for_existing() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let loader = BundleLoader::open(&bundle_path).unwrap();

    assert!(loader.has_file("manifest.json"));
    assert!(loader.has_file("schema/messages.h"));
    assert!(!loader.has_file("nonexistent.txt"));
}

#[test]
fn BundleLoader___read_file___returns_contents() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let contents = loader.read_file_string("schema/messages.h").unwrap();

    assert_eq!(contents, "// header");
}

#[test]
fn BundleLoader___read_file___missing_file___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let result = loader.read_file("nonexistent.txt");

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, BundleError::MissingFile(_)));
}

#[test]
fn BundleLoader___read_file___returns_bytes() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let contents = loader.read_file("schema/messages.h").unwrap();

    assert_eq!(contents, b"// header");
}

#[test]
fn BundleLoader___extract_library___verifies_checksum() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);
    let extract_dir = temp_dir.path().join("extracted");

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let lib_path = loader
        .extract_library(Platform::LinuxX86_64, &extract_dir)
        .unwrap();

    assert!(lib_path.exists());
    let contents = fs::read(&lib_path).unwrap();
    assert_eq!(contents, b"fake library contents");
}

#[test]
fn BundleLoader___extract_library___unsupported_platform___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);
    let extract_dir = temp_dir.path().join("extracted");

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let result = loader.extract_library(Platform::WindowsX86_64, &extract_dir);

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, BundleError::UnsupportedPlatform(_)));
}

#[test]
fn BundleLoader___extract_library___creates_output_directory() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);
    let extract_dir = temp_dir.path().join("deep").join("nested").join("dir");

    let mut loader = BundleLoader::open(&bundle_path).unwrap();
    let lib_path = loader
        .extract_library(Platform::LinuxX86_64, &extract_dir)
        .unwrap();

    assert!(extract_dir.exists());
    assert!(lib_path.exists());
}

#[test]
fn BundleLoader___multi_platform___extract_each_platform() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_multi_platform_bundle(&temp_dir);

    let mut loader = BundleLoader::open(&bundle_path).unwrap();

    // Verify all three platforms are supported
    assert!(loader.manifest().supports_platform(Platform::LinuxX86_64));
    assert!(loader.manifest().supports_platform(Platform::DarwinAarch64));
    assert!(loader.manifest().supports_platform(Platform::WindowsX86_64));

    // Extract Linux
    let linux_dir = temp_dir.path().join("linux");
    let linux_lib = loader
        .extract_library(Platform::LinuxX86_64, &linux_dir)
        .unwrap();
    assert_eq!(fs::read(&linux_lib).unwrap(), b"linux library");

    // Extract macOS
    let macos_dir = temp_dir.path().join("macos");
    let macos_lib = loader
        .extract_library(Platform::DarwinAarch64, &macos_dir)
        .unwrap();
    assert_eq!(fs::read(&macos_lib).unwrap(), b"macos library");

    // Extract Windows
    let windows_dir = temp_dir.path().join("windows");
    let windows_lib = loader
        .extract_library(Platform::WindowsX86_64, &windows_dir)
        .unwrap();
    assert_eq!(fs::read(&windows_lib).unwrap(), b"windows library");
}

#[test]
fn BundleLoader___supports_current_platform___returns_correct_value() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let loader = BundleLoader::open(&bundle_path).unwrap();

    // This test will pass on Linux x86_64, fail on other platforms
    // which is expected behavior
    if Platform::current() == Some(Platform::LinuxX86_64) {
        assert!(loader.supports_current_platform());
    }
}

#[test]
fn BundleLoader___current_platform_info___returns_info_when_supported() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = create_test_bundle(&temp_dir);

    let loader = BundleLoader::open(&bundle_path).unwrap();

    if Platform::current() == Some(Platform::LinuxX86_64) {
        let info = loader.current_platform_info();
        assert!(info.is_some());
        let release = info.unwrap().release().unwrap();
        assert!(release.library.contains("libtest.so"));
    }
}

#[test]
fn roundtrip___create_and_load___preserves_all_data() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = temp_dir.path().join("roundtrip.rbp");

    // Create library
    let lib_path = temp_dir.path().join("libplugin.so");
    let lib_contents = b"roundtrip test library";
    fs::write(&lib_path, lib_contents).unwrap();

    // Create bundle with metadata
    let mut manifest = Manifest::new("roundtrip-plugin", "3.2.1");
    manifest.plugin.description = Some("A test plugin for roundtrip".to_string());
    manifest.plugin.authors = vec!["Author One".to_string(), "Author Two".to_string()];
    manifest.plugin.license = Some("MIT".to_string());

    BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .add_bytes("docs/README.md", b"# Documentation".to_vec())
        .write(&bundle_path)
        .unwrap();

    // Load and verify
    let mut loader = BundleLoader::open(&bundle_path).unwrap();

    assert_eq!(loader.manifest().plugin.name, "roundtrip-plugin");
    assert_eq!(loader.manifest().plugin.version, "3.2.1");
    assert_eq!(
        loader.manifest().plugin.description,
        Some("A test plugin for roundtrip".to_string())
    );
    assert_eq!(loader.manifest().plugin.authors.len(), 2);
    assert_eq!(loader.manifest().plugin.license, Some("MIT".to_string()));

    // Verify checksum in manifest matches actual content
    let platform_info = loader
        .manifest()
        .get_platform(Platform::LinuxX86_64)
        .unwrap();
    let release = platform_info.release().unwrap();
    let expected_checksum = format!("sha256:{}", compute_sha256(lib_contents));
    assert_eq!(release.checksum, expected_checksum);

    // Verify library extraction
    let extract_dir = temp_dir.path().join("extract");
    let extracted = loader
        .extract_library(Platform::LinuxX86_64, &extract_dir)
        .unwrap();
    assert_eq!(fs::read(&extracted).unwrap(), lib_contents);
}

#[test]
fn roundtrip___bundle_with_schemas___preserves_schema_info() {
    let temp_dir = TempDir::new().unwrap();
    let bundle_path = temp_dir.path().join("schema-bundle.rbp");

    let lib_path = temp_dir.path().join("libtest.so");
    let header_path = temp_dir.path().join("messages.h");
    let json_path = temp_dir.path().join("schema.json");
    fs::write(&lib_path, b"lib").unwrap();
    fs::write(&header_path, b"#pragma once").unwrap();
    fs::write(&json_path, b"{}").unwrap();

    let manifest = Manifest::new("schema-plugin", "1.0.0");
    BundleBuilder::new(manifest)
        .add_library(Platform::LinuxX86_64, &lib_path)
        .unwrap()
        .add_schema_file(&header_path, "messages.h")
        .unwrap()
        .add_schema_file(&json_path, "schema.json")
        .unwrap()
        .write(&bundle_path)
        .unwrap();

    let mut loader = BundleLoader::open(&bundle_path).unwrap();

    // Verify schemas are in manifest
    assert_eq!(loader.manifest().schemas.len(), 2);
    assert!(loader.manifest().schemas.contains_key("messages.h"));
    assert!(loader.manifest().schemas.contains_key("schema.json"));

    // Verify schema files can be read
    assert!(loader.has_file("schema/messages.h"));
    assert!(loader.has_file("schema/schema.json"));
    assert_eq!(
        loader.read_file_string("schema/messages.h").unwrap(),
        "#pragma once"
    );
}
