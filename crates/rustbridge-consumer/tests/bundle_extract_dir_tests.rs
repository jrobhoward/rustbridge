//! `load_bundle` extracts the library to a private temporary directory, and
//! never next to the bundle, where another user may be able to replace it
//! after its signature was checked.

#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use rustbridge_bundle::{BundleBuilder, Manifest, Platform, SignatureCheck};
use rustbridge_consumer::{ConsumerError, NativePluginLoader};
use serial_test::serial;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Write a bundle in `root/a/b`, two directories below `root`
fn write_bundle(root: &Path, name: &str, version: &str, library: &Path) -> PathBuf {
    let dir = root.join("a").join("b");
    std::fs::create_dir_all(&dir).unwrap();
    let bundle = dir.join("plugin.rbp");
    BundleBuilder::new(Manifest::new(name, version))
        .add_library(Platform::current().unwrap(), library)
        .unwrap()
        .write(&bundle)
        .unwrap();
    bundle
}

/// Write a bundle whose library is not a real one: it is extracted, but fails to load
fn write_fake_bundle(root: &Path, name: &str, version: &str) -> PathBuf {
    let library = root.join("library");
    std::fs::write(&library, b"not a library").unwrap();
    write_bundle(root, name, version, &library)
}

/// Everything below `dir`
fn entries(dir: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut unread = vec![dir.to_path_buf()];
    while let Some(dir) = unread.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                unread.push(path.clone());
            }
            found.insert(path);
        }
    }
    found
}

/// The directories this process has extracted a library to
fn extract_dirs() -> Vec<PathBuf> {
    let prefix = format!("rustbridge-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .collect()
}

fn hello_plugin() -> PathBuf {
    let name = format!(
        "{}hello_plugin{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release")
        .join(name)
}

/// The names and versions are whatever the bundle's maker wrote
#[test]
#[serial]
fn load_bundle___names_that_are_paths___writes_nothing_near_the_bundle() {
    let absolute = std::env::temp_dir().join("rustbridge-escaped");
    let absolute = absolute.to_str().unwrap();
    for (name, version) in [
        ("my-plugin", "1.0.0-beta.1"),
        ("org/hello", "1.0.0"),
        ("../../../escaped", "1.0.0"),
        ("plugin", "../../../../escaped"),
        (absolute, "1.0.0"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let bundle = write_fake_bundle(root.path(), name, version);
        let before = entries(root.path());

        let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

        assert!(
            matches!(result, Err(ConsumerError::LibraryLoad(_))),
            "{name} {version}: {result:?}"
        );
        assert_eq!(entries(root.path()), before, "{name} {version}");
        assert!(!Path::new(absolute).exists());
    }
}

#[cfg(unix)]
#[test]
#[serial]
fn load_bundle___read_only_bundle_dir___extracts_library() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let bundle = write_fake_bundle(root.path(), "my-plugin", "1.0.0");
    let bundle_dir = bundle.parent().unwrap();
    std::fs::set_permissions(bundle_dir, PermissionsExt::from_mode(0o500)).unwrap();

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    std::fs::set_permissions(bundle_dir, PermissionsExt::from_mode(0o700)).unwrap();
    assert!(
        matches!(result, Err(ConsumerError::LibraryLoad(_))),
        "{result:?}"
    );
}

#[test]
#[serial]
fn load_bundle___library_fails_to_load___deletes_extract_dir() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_fake_bundle(root.path(), "my-plugin", "1.0.0");

    let result = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip);

    assert!(result.is_err());
    assert_eq!(extract_dirs(), Vec::<PathBuf>::new());
}

#[test]
#[serial]
#[ignore = "requires hello-plugin: cargo build --release -p hello-plugin"]
fn load_bundle___two_plugins___each_has_extract_dir_until_dropped() {
    let root = tempfile::tempdir().unwrap();
    let bundle = write_bundle(root.path(), "hello-plugin", "1.0.0", &hello_plugin());

    let first = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip).unwrap();
    let first_dirs = extract_dirs();
    let second = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip).unwrap();
    let both_dirs = extract_dirs();
    drop(first);
    let dirs_without_first = extract_dirs();
    let response = second.call("echo", r#"{"message": "still here"}"#).unwrap();
    drop(second);

    assert_eq!(first_dirs.len(), 1);
    assert_eq!(both_dirs.len(), 2);
    assert_eq!(dirs_without_first.len(), 1);
    assert_ne!(dirs_without_first, first_dirs);
    assert!(response.contains("still here"));
    assert_eq!(extract_dirs(), Vec::<PathBuf>::new());
}
