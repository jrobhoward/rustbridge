#![allow(non_snake_case)]

use super::*;
use tempfile::TempDir;

/// Create a bundle for one platform, with a schema, licence, notices and SBOM
fn create_bundle(dir: &TempDir, platform: &str, schema: &str, sbom: &str) -> String {
    let write = |name: &str, contents: &str| {
        let path = dir.path().join(format!("{platform}-{name}"));
        fs::write(&path, contents).unwrap();
        path.to_string_lossy().to_string()
    };
    let library = (
        platform.to_string(),
        "release".to_string(),
        write("libtest.so", platform),
    );
    let output = write("test.rbp", "");

    create(
        "test-plugin",
        "1.0.0",
        &[library],
        Some(output.clone()),
        &[(write("schema", schema), "messages.json".to_string())],
        None,
        None,
        None,
        Some(write("notices", "notices")),
        Some(write("license", "license")),
        false,
        &[(write("sbom", sbom), "sbom.cdx.json".to_string())],
        &[],
    )
    .unwrap();
    output
}

fn output_path(dir: &TempDir) -> String {
    dir.path().join("output.rbp").to_string_lossy().to_string()
}

#[test]
fn slim___bundle_with_metadata___keeps_manifest_entries() {
    let dir = TempDir::new().unwrap();
    let input = create_bundle(&dir, "linux-x86_64", "{}", "sbom");
    let output = output_path(&dir);

    slim(&input, &output, None, vec!["release".into()], false, None).unwrap();

    let loader = BundleLoader::open(&output).unwrap();
    let manifest = loader.manifest();
    assert!(loader.has_file(&manifest.schemas["messages.json"].path));
    assert!(loader.has_file(manifest.get_notices().unwrap()));
    assert!(loader.has_file(manifest.get_license_file().unwrap()));
}

#[test]
fn slim___exclude_docs___has_no_notices_entry() {
    let dir = TempDir::new().unwrap();
    let input = create_bundle(&dir, "linux-x86_64", "{}", "sbom");
    let output = output_path(&dir);

    slim(&input, &output, None, vec!["release".into()], true, None).unwrap();

    let loader = BundleLoader::open(&output).unwrap();
    assert_eq!(loader.manifest().get_notices(), None);
}

#[test]
fn combine___bundles_with_metadata___keeps_manifest_entries() {
    let dir = TempDir::new().unwrap();
    let inputs = [
        create_bundle(&dir, "linux-x86_64", "{}", "sbom"),
        create_bundle(&dir, "linux-aarch64", "{}", "sbom"),
    ];
    let output = output_path(&dir);

    combine(&inputs, &output, None, "error").unwrap();

    let loader = BundleLoader::open(&output).unwrap();
    let manifest = loader.manifest();
    assert!(loader.has_file(&manifest.schemas["messages.json"].path));
    assert!(loader.has_file(manifest.get_notices().unwrap()));
    assert!(loader.has_file(manifest.get_license_file().unwrap()));
}

#[test]
fn combine___different_sboms___keeps_the_sbom_of_each_platform() {
    let dir = TempDir::new().unwrap();
    let inputs = [
        create_bundle(&dir, "linux-x86_64", "{}", "sbom for x86_64"),
        create_bundle(&dir, "linux-aarch64", "{}", "sbom for aarch64"),
    ];
    let output = output_path(&dir);

    combine(&inputs, &output, None, "error").unwrap();

    let mut loader = BundleLoader::open(&output).unwrap();
    for arch in ["x86_64", "aarch64"] {
        let sbom = loader.effective_sbom(&format!("linux-{arch}"), "release");
        let path = sbom.unwrap().cyclonedx.clone().unwrap();
        let contents = loader.read_file_string(&path).unwrap();
        assert_eq!(contents, format!("sbom for {arch}"));
    }
}

#[test]
fn combine___different_schemas___returns_error() {
    let dir = TempDir::new().unwrap();
    let inputs = [
        create_bundle(&dir, "linux-x86_64", r#"{"a": 1}"#, "sbom"),
        create_bundle(&dir, "linux-aarch64", r#"{"a": 2}"#, "sbom"),
    ];

    let result = combine(&inputs, &output_path(&dir), None, "error");

    assert!(result.unwrap_err().to_string().contains("mismatch"));
}

// Git can check out the same file with different line endings on Windows
#[test]
fn combine___schemas_differ_in_line_endings___succeeds() {
    let dir = TempDir::new().unwrap();
    let inputs = [
        create_bundle(&dir, "linux-x86_64", "{\n}\n", "sbom"),
        create_bundle(&dir, "windows-x86_64", "{\r\n}\r\n", "sbom"),
    ];

    let result = combine(&inputs, &output_path(&dir), None, "error");

    assert!(result.is_ok());
}
