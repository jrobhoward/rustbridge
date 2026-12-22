//! A bundle's manifest cannot make `load_bundle` extract the library outside
//! `.rustbridge-cache`, next to the bundle.
//!
//! The library in these bundles is not a real one: what matters is where it
//! would be extracted, which happens before it is loaded.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use rustbridge_bundle::{BundleBuilder, BundleError, Manifest, Platform, SignatureCheck};
use rustbridge_consumer::{ConsumerError, NativePluginLoader};
use std::path::{Path, PathBuf};

/// Write a bundle in `root/a/b`, two directories below `root`
fn write_bundle(root: &Path, name: &str, version: &str) -> PathBuf {
    let dir = root.join("a").join("b");
    std::fs::create_dir_all(&dir).unwrap();
    let library = dir.join("library");
    std::fs::write(&library, b"not a library").unwrap();
    let bundle = dir.join("plugin.rbp");
    BundleBuilder::new(Manifest::new(name, version))
        .add_library(Platform::current().unwrap(), &library)
        .unwrap()
        .write(&bundle)
        .unwrap();
    bundle
}

fn is_invalid_manifest(result: Result<rustbridge_consumer::NativePlugin, ConsumerError>) -> bool {
    matches!(
        result,
        Err(ConsumerError::Bundle(BundleError::InvalidManifest(_)))
    )
}

#[test]
fn load_bundle___name_leads_out_of_cache___fails_without_extracting() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_bundle(root.path(), "../../../escaped", "1.0.0");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(is_invalid_manifest(result));
    assert!(!root.path().join("escaped").exists());
}

#[test]
fn load_bundle___name_is_absolute_path___fails_without_extracting() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("absolute");
    let bundle = write_bundle(root.path(), target.to_str().unwrap(), "1.0.0");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(is_invalid_manifest(result));
    assert!(!target.exists());
}

#[test]
fn load_bundle___version_leads_out_of_cache___fails_without_extracting() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_bundle(root.path(), "plugin", "../../../../escaped");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(is_invalid_manifest(result));
    assert!(!root.path().join("escaped").exists());
}

#[test]
fn load_bundle___name_with_trailing_separator___fails() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_bundle(root.path(), "plugin/", "1.0.0");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(is_invalid_manifest(result));
}

#[test]
fn load_bundle___ordinary_name_and_version___extracts_into_cache() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_bundle(root.path(), "my-plugin", "1.0.0-beta.1");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(matches!(result, Err(ConsumerError::LibraryLoad(_))));
    let cache = root
        .path()
        .join("a/b/.rustbridge-cache/my-plugin/1.0.0-beta.1");
    assert!(cache.is_dir());
}
