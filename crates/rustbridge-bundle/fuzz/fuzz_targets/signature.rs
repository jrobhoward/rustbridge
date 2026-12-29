//! Any public key and signature file. The input is the key, a line feed, and the file.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rustbridge_bundle::{BundleLoader, SignatureCheck};
use rustbridge_bundle_fuzz::zip_file;

const MANIFEST: &[u8] = br#"{"bundle_version":"1.0","plugin":{"name":"test","version":"1.0.0"},"platforms":{"linux-x86_64":{"variants":{"release":{"library":"lib/libtest.so","checksum":"sha256:00"}}}}}"#;

fuzz_target!(|input: &[u8]| {
    let Some(end) = input.iter().position(|&byte| byte == b'\n') else {
        return;
    };
    let Ok(key) = std::str::from_utf8(&input[..end]) else {
        return;
    };
    let signature = &input[end + 1..];
    let bundle = zip_file(&[
        ("manifest.json", MANIFEST),
        ("manifest.json.minisig", signature),
        ("manifest.json.minisig2", signature),
    ]);
    let file = tempfile::NamedTempFile::new().expect("temporary file");
    std::fs::write(file.path(), bundle).expect("temporary file");
    let mut loader = BundleLoader::open(file.path()).expect("valid bundle");

    let _ = loader.verify_manifest_signature(SignatureCheck::TrustedKey(key));
});
