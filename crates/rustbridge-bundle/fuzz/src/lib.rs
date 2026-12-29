//! What the fuzz targets have in common

use rustbridge_bundle::{BundleLoader, Platform, SignatureCheck};
use std::io::{Cursor, Write};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// The key of the shared signed test bundles
const TRUSTED_KEY: &str = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn";

/// A zip file with these files, uncompressed
pub fn zip_file(files: &[(&str, &[u8])]) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in files {
        zip.start_file(*name, options).expect("valid file name");
        zip.write_all(contents).expect("writes to memory");
    }
    zip.finish().expect("writes to memory").into_inner()
}

/// Do everything that a host does with a bundle. It may fail, but must not panic, and must not
/// write outside the output directory.
pub fn use_bundle(bundle: &[u8]) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("test.rbp");
    std::fs::write(&path, bundle).expect("temporary file");
    let Ok(mut loader) = BundleLoader::open(&path) else {
        return;
    };
    // A small file can decompress to a very large one
    loader.set_max_file_size(1 << 20);
    let out = dir.path().join("out");

    let platform = Platform::LinuxX86_64;
    for check in [
        SignatureCheck::TrustedKey(TRUSTED_KEY),
        SignatureCheck::EmbeddedKeyIntegrityOnly,
        SignatureCheck::Skip,
    ] {
        let _ = loader.verify_manifest_signature(check);
        if let Ok(library) = loader.extract_library_verified(platform, "release", &out, check) {
            assert_eq!(library.parent(), Some(out.as_path()));
        }
    }
    let schemas: Vec<String> = loader
        .manifest()
        .schemas
        .values()
        .map(|schema| schema.path.clone())
        .collect();
    for path in &schemas {
        let _ = loader.read_file_string(path);
    }
    let _ = loader.list_files();
    let _ = loader.list_variants(platform);
    let _ = loader.effective_build_info(platform.as_str(), "release");
    let _ = loader.effective_sbom(platform.as_str(), "release");
    assert_eq!(
        std::fs::read_dir(dir.path()).expect("exists").count(),
        1 + usize::from(out.exists()),
        "a file was written outside the output directory"
    );
}
