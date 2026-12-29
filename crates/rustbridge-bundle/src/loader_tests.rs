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

const TEST_ED25519_KEY: &str = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn";
const TEST_SLH_DSA_KEY: &str = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj";

fn testdata(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(name)
}

/// Check a signature as `SignatureCheck::TrustedKey(public_key)` does.
fn verify_with_trusted_key(public_key: &str, data: &[u8], signature: &str) -> bool {
    Algorithm::of_key(public_key).is_some_and(|algorithm| {
        verify_minisign_signature(algorithm, public_key, data, signature).is_ok()
    })
}

/// The names of the cases in a shared vectors file whose result is not the expected one.
fn wrong_shared_vectors(file: &str) -> Vec<String> {
    let vectors: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(testdata(file)).unwrap()).unwrap();
    assert!(!vectors.is_empty());

    vectors
        .iter()
        .filter(|vector| {
            let text = |field: &str| vector[field].as_str().unwrap();
            let valid = verify_with_trusted_key(
                text("public_key"),
                text("data").as_bytes(),
                text("signature"),
            );
            valid != vector["valid"].as_bool().unwrap()
        })
        .map(|vector| vector["name"].as_str().unwrap().to_string())
        .collect()
}

/// Copy a test bundle, replacing one file in it.
fn copy_bundle_replacing(name: &str, temp_dir: &TempDir, file: &str, contents: &[u8]) -> PathBuf {
    let mut source = ZipArchive::new(File::open(testdata(name)).unwrap()).unwrap();
    let path = temp_dir.path().join(name);
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        let entry_name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if entry_name == file {
            data = contents.to_vec();
        }
        zip.start_file(entry_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    path
}

/// Extract the bundle's Linux library, returning whether the file was written.
fn extract_verified(path: &Path, check: SignatureCheck<'_>) -> BundleResult<bool> {
    let temp_dir = TempDir::new().unwrap();
    let mut loader = BundleLoader::open(path).unwrap();
    loader
        .extract_library_verified(Platform::LinuxX86_64, "release", temp_dir.path(), check)
        .map(|library| library.exists())
}

#[test]
fn verify_minisign_signature___valid___succeeds() {
    let result = verify_minisign_signature(Algorithm::Ed25519, PUBLIC_KEY, b"test", SIGNATURE);

    assert!(result.is_ok());
}

#[test]
fn verify_minisign_signature___legacy_signature___is_rejected() {
    let result =
        verify_minisign_signature(Algorithm::Ed25519, PUBLIC_KEY, b"test", LEGACY_SIGNATURE);

    assert!(result.is_err());
}

#[test]
fn verify_minisign_signature___changed_trusted_comment___is_rejected() {
    let signature = SIGNATURE.replace("file:test", "file:other");

    let result = verify_minisign_signature(Algorithm::Ed25519, PUBLIC_KEY, b"test", &signature);

    assert!(result.is_err());
}

#[test]
fn verify_minisign_signature___key_of_other_algorithm___is_rejected() {
    let result = verify_minisign_signature(Algorithm::SlhDsa, PUBLIC_KEY, b"test", SIGNATURE);

    assert!(result.is_err());
}

#[test]
fn verify_minisign_signature___shared_ed25519_vectors___match_expected_result() {
    let wrong = wrong_shared_vectors("minisign_vectors.json");

    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn verify_minisign_signature___shared_slh_dsa_vectors___match_expected_result() {
    let wrong = wrong_shared_vectors("minisign2_vectors.json");

    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn Algorithm___of_key___reads_the_key_prefix() {
    assert_eq!(
        Algorithm::of_key(TEST_ED25519_KEY),
        Some(Algorithm::Ed25519)
    );
    assert_eq!(
        Algorithm::of_key(&format!(" {TEST_SLH_DSA_KEY}\n")),
        Some(Algorithm::SlhDsa)
    );
    assert_eq!(Algorithm::of_key("RUQf6LRCGA9i5"), None);
    assert_eq!(Algorithm::of_key("R"), None);
}

// signed.rbp also has a file, a platform and manifest fields that this version does not know
#[test]
fn extract_library_verified___signed_bundle_from_future_version___succeeds() {
    let result = extract_verified(
        &testdata("signed.rbp"),
        SignatureCheck::TrustedKey(TEST_ED25519_KEY),
    );

    assert!(result.unwrap());
}

#[test]
fn extract_library_verified___bundle_signed_with_both___accepts_slh_dsa_key() {
    let result = extract_verified(
        &testdata("signed.rbp"),
        SignatureCheck::TrustedKey(TEST_SLH_DSA_KEY),
    );

    assert!(result.unwrap());
}

#[test]
fn extract_library_verified___slh_dsa_only_bundle___accepts_slh_dsa_key() {
    let result = extract_verified(
        &testdata("signed-slh-dsa.rbp"),
        SignatureCheck::TrustedKey(TEST_SLH_DSA_KEY),
    );

    assert!(result.unwrap());
}

#[test]
fn extract_library_verified___slh_dsa_only_bundle___rejects_ed25519_key() {
    let result = extract_verified(
        &testdata("signed-slh-dsa.rbp"),
        SignatureCheck::TrustedKey(TEST_ED25519_KEY),
    );

    assert!(
        matches!(result, Err(BundleError::MissingFile(_))),
        "{result:?}"
    );
}

#[test]
fn extract_library_verified___trusted_key_of_unknown_algorithm___is_rejected() {
    let key = TEST_ED25519_KEY.replacen("RW", "XX", 1);

    let result = extract_verified(&testdata("signed.rbp"), SignatureCheck::TrustedKey(&key));

    assert!(
        matches!(result, Err(BundleError::SignatureVerificationFailed(_))),
        "{result:?}"
    );
}

#[test]
fn extract_library_verified___ed25519_key_ignores_bad_slh_dsa_signature() {
    let temp_dir = TempDir::new().unwrap();
    let path = copy_bundle_replacing("signed.rbp", &temp_dir, "lib/libtest.so.minisig2", b"bad");

    let result = extract_verified(&path, SignatureCheck::TrustedKey(TEST_ED25519_KEY));

    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn extract_library_verified___slh_dsa_key_with_bad_slh_dsa_signature___is_rejected() {
    let temp_dir = TempDir::new().unwrap();
    let path = copy_bundle_replacing("signed.rbp", &temp_dir, "lib/libtest.so.minisig2", b"bad");

    let result = extract_verified(&path, SignatureCheck::TrustedKey(TEST_SLH_DSA_KEY));

    assert!(
        matches!(result, Err(BundleError::SignatureVerificationFailed(_))),
        "{result:?}"
    );
}

#[test]
fn extract_library_verified___embedded_keys___checks_both_algorithms() {
    let temp_dir = TempDir::new().unwrap();
    let both = testdata("signed.rbp");
    let slh_dsa_only = testdata("signed-slh-dsa.rbp");
    let bad_ed25519 =
        copy_bundle_replacing("signed.rbp", &temp_dir, "lib/libtest.so.minisig", b"bad");
    let bad_slh_dsa = copy_bundle_replacing(
        "signed-slh-dsa.rbp",
        &temp_dir,
        "lib/libtest.so.minisig2",
        b"bad",
    );

    let check = SignatureCheck::EmbeddedKeyIntegrityOnly;

    assert!(extract_verified(&both, check).is_ok());
    assert!(extract_verified(&slh_dsa_only, check).is_ok());
    assert!(extract_verified(&bad_ed25519, check).is_err());
    assert!(extract_verified(&bad_slh_dsa, check).is_err());
}

#[test]
fn has_signatures___slh_dsa_only_bundle___is_true() {
    let loader = BundleLoader::open(testdata("signed-slh-dsa.rbp")).unwrap();

    assert!(loader.has_signatures());
    assert_eq!(loader.public_key(), None);
    assert_eq!(
        loader.manifest().slh_dsa_public_key.as_deref(),
        Some(TEST_SLH_DSA_KEY)
    );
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

/// The manifest of a test bundle, with spaces after it to make it `len` bytes long
fn padded_manifest(name: &str, len: u64) -> Vec<u8> {
    let mut manifest = BundleLoader::open(testdata(name))
        .unwrap()
        .read_file(MANIFEST_FILE)
        .unwrap();
    manifest.resize(usize::try_from(len).unwrap(), b' ');
    manifest
}

#[test]
fn BundleLoader___open___manifest_at_size_limit___succeeds() {
    let temp_dir = TempDir::new().unwrap();
    let manifest = padded_manifest("signed.rbp", MAX_MANIFEST_SIZE);
    let path = copy_bundle_replacing("signed.rbp", &temp_dir, MANIFEST_FILE, &manifest);

    let result = BundleLoader::open(path);

    assert!(result.is_ok());
}

#[test]
fn BundleLoader___open___manifest_over_size_limit___returns_error() {
    let temp_dir = TempDir::new().unwrap();
    let manifest = padded_manifest("signed.rbp", MAX_MANIFEST_SIZE + 1);
    let path = copy_bundle_replacing("signed.rbp", &temp_dir, MANIFEST_FILE, &manifest);

    let result = BundleLoader::open(path);

    assert!(matches!(result, Err(BundleError::FileTooLarge(_))));
}

#[test]
fn extract_library_verified___signature_over_size_limit___returns_error() {
    let signature = " ".repeat(usize::try_from(MAX_SIGNATURE_SIZE).unwrap() + 1);
    for file in ["manifest.json.minisig", "lib/libtest.so.minisig"] {
        let temp_dir = TempDir::new().unwrap();
        let path = copy_bundle_replacing("signed.rbp", &temp_dir, file, signature.as_bytes());

        let result = extract_verified(&path, SignatureCheck::TrustedKey(TEST_ED25519_KEY));

        assert!(
            matches!(&result, Err(BundleError::FileTooLarge(message)) if message.contains(file)),
            "{file}: {result:?}"
        );
    }
}

#[test]
fn BundleLoader___set_max_file_size___library_at_limit___is_extracted() {
    let temp_dir = TempDir::new().unwrap();
    let mut loader = BundleLoader::open(testdata("signed.rbp")).unwrap();
    let size = loader.read_file("lib/libtest.so").unwrap().len() as u64;
    loader.set_max_file_size(size);

    let result = loader.extract_library(Platform::LinuxX86_64, temp_dir.path());

    assert!(result.is_ok());
}

#[test]
fn BundleLoader___set_max_file_size___library_over_limit___writes_nothing() {
    let temp_dir = TempDir::new().unwrap();
    let mut loader = BundleLoader::open(testdata("signed.rbp")).unwrap();
    let size = loader.read_file("lib/libtest.so").unwrap().len() as u64;
    loader.set_max_file_size(size - 1);

    let result = loader.extract_library(Platform::LinuxX86_64, temp_dir.path());

    assert!(matches!(result, Err(BundleError::FileTooLarge(_))));
    assert_eq!(fs::read_dir(temp_dir.path()).unwrap().count(), 0);
}

#[test]
fn BundleLoader___set_max_file_size___largest_value___reads_file() {
    let mut loader = BundleLoader::open(testdata("signed.rbp")).unwrap();
    loader.set_max_file_size(u64::MAX);

    let result = loader.read_file("lib/libtest.so");

    assert!(result.is_ok());
}

/// Change the compression method that every header of a zip file states.
fn set_compression_method(path: &Path, method: u16) {
    let mut data = fs::read(path).unwrap();
    for (signature, offset) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
        let headers: Vec<usize> = data
            .windows(signature.len())
            .enumerate()
            .filter(|(_, bytes)| bytes == signature)
            .map(|(start, _)| start)
            .collect();
        assert!(!headers.is_empty());
        for start in headers {
            data[start + offset..start + offset + 2].copy_from_slice(&method.to_le_bytes());
        }
    }
    fs::write(path, data).unwrap();
}

#[test]
fn BundleLoader___open___other_compression_method___returns_error() {
    for (name, method) in [
        ("deflate64", 9),
        ("bzip2", 12),
        ("lzma", 14),
        ("zstd", 93),
        ("xz", 95),
        ("ppmd", 98),
    ] {
        let temp_dir = TempDir::new().unwrap();
        let path = copy_bundle_replacing("signed.rbp", &temp_dir, "", b"");
        set_compression_method(&path, method);

        let result = BundleLoader::open(&path);

        let error = result.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            error.contains(&format!("compression method not supported: {method}")),
            "{name}: {error}"
        );
    }
}

#[test]
fn BundleLoader___open___stored_and_deflated_files___succeeds() {
    for method in [
        zip::CompressionMethod::Stored,
        zip::CompressionMethod::Deflated,
    ] {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("test.rbp");
        let manifest = BundleLoader::open(testdata("signed.rbp"))
            .unwrap()
            .read_file(MANIFEST_FILE)
            .unwrap();
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        zip.start_file(MANIFEST_FILE, options).unwrap();
        zip.write_all(&manifest).unwrap();
        zip.finish().unwrap();

        let result = BundleLoader::open(&path);

        assert!(result.is_ok(), "{method}");
    }
}

#[test]
fn verify_manifest_signature___bundle_changed_after_open___checks_the_parsed_manifest() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("test.rbp");
    fs::copy(testdata("signed-swapped.rbp"), &path).unwrap();
    let mut loader = BundleLoader::open(&path).unwrap();
    fs::write(&path, fs::read(testdata("signed.rbp")).unwrap()).unwrap();

    let result = loader.verify_manifest_signature(SignatureCheck::TrustedKey(TEST_ED25519_KEY));

    assert_eq!(loader.manifest().plugin.name, "other-name!");
    assert!(matches!(
        result,
        Err(BundleError::SignatureVerificationFailed(_))
    ));
}

#[test]
fn BundleLoader___set_max_file_size___does_not_limit_the_manifest() {
    let mut loader = BundleLoader::open(testdata("signed.rbp")).unwrap();
    loader.set_max_file_size(1);

    let result = loader.verify_manifest_signature(SignatureCheck::TrustedKey(TEST_ED25519_KEY));

    assert!(result.is_ok());
}

/// The cases of the shared malformed bundles, and the result of loading each.
fn load_malformed_bundles() -> Vec<(serde_json::Value, BundleResult<PathBuf>)> {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(testdata("malformed_bundles.json")).unwrap())
            .unwrap();
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("test.rbp");

    cases
        .into_iter()
        .map(|case| {
            let check = match case["check"].as_str().unwrap() {
                "trusted" => SignatureCheck::TrustedKey(TEST_ED25519_KEY),
                "embedded" => SignatureCheck::EmbeddedKeyIntegrityOnly,
                _ => SignatureCheck::Skip,
            };
            fs::write(
                &path,
                hex::decode(case["bundle"].as_str().unwrap()).unwrap(),
            )
            .unwrap();
            let output_dir = TempDir::new().unwrap();
            let result = BundleLoader::open(&path).and_then(|mut loader| {
                let platform = Platform::current().unwrap();
                loader.extract_library_verified(platform, "release", output_dir.path(), check)
            });
            (case, result)
        })
        .collect()
}

#[test]
fn BundleLoader___shared_malformed_bundles___have_expected_result() {
    let wrong: Vec<String> = load_malformed_bundles()
        .into_iter()
        .filter(|(case, result)| match case["result"].as_str().unwrap() {
            "loads" => result.is_err(),
            // This loader does not read schemas or extract bridges
            "fails" => case["uses"] == "library" && result.is_ok(),
            _ => false,
        })
        .map(|(case, result)| format!("{}: {result:?}", case["name"]))
        .collect();

    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn BundleLoader___encrypted_file___is_not_reported_as_missing() {
    let results = load_malformed_bundles();

    for name in ["manifest encrypted", "library encrypted"] {
        let (_, result) = results
            .iter()
            .find(|(case, _)| case["name"] == name)
            .unwrap();
        assert!(matches!(result, Err(BundleError::Zip(_))), "{result:?}");
    }
}
