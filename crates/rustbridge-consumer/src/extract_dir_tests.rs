#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn ExtractDir___new_in___creates_empty_directory_in_parent() {
    let parent = tempfile::tempdir().unwrap();

    let dir = ExtractDir::new_in(parent.path()).unwrap();

    assert_eq!(dir.path().parent().unwrap(), parent.path());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn ExtractDir___new_in_twice___creates_two_directories() {
    let parent = tempfile::tempdir().unwrap();

    let first = ExtractDir::new_in(parent.path()).unwrap();
    let second = ExtractDir::new_in(parent.path()).unwrap();

    assert_ne!(first.path(), second.path());
}

#[cfg(unix)]
#[test]
fn ExtractDir___new_in___only_owner_has_access() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();

    let dir = ExtractDir::new_in(parent.path()).unwrap();

    let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn ExtractDir___missing_parent___error_names_it() {
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("missing");

    let error = ExtractDir::new_in(&missing).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains(missing.to_str().unwrap()));
}

#[test]
fn ExtractDir___dropped___deletes_directory_and_files() {
    let parent = tempfile::tempdir().unwrap();
    let dir = ExtractDir::new_in(parent.path()).unwrap();
    std::fs::write(dir.path().join("library"), b"library").unwrap();

    drop(dir);

    assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn ExtractDir___dropped_in_forked_child___keeps_parents_directory() {
    let parent = tempfile::tempdir().unwrap();
    let mut dir = ExtractDir::new_in(parent.path()).unwrap();
    let path = dir.path().to_path_buf();
    // As in a child, which has a copy of `dir` but another process ID
    dir.process = dir.process.wrapping_add(1);

    drop(dir);

    assert!(path.is_dir());
}

#[test]
fn create_private_dir___existing_directory___fails() {
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("existing");
    std::fs::create_dir(&path).unwrap();

    let error = create_private_dir(&path).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
}

#[cfg(unix)]
#[test]
fn create_private_dir___dangling_symlink___fails_without_following_it() {
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("link");
    let target = parent.path().join("target");
    std::os::unix::fs::symlink(&target, &path).unwrap();

    let error = create_private_dir(&path).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert!(!target.exists());
}

/// Runs itself in another process, which never drops the directory
#[cfg(unix)]
#[test]
fn ExtractDir___never_dropped___deleted_at_process_exit() {
    const PARENT: &str = "RUSTBRIDGE_TEST_EXTRACT_PARENT";
    if let Some(parent) = std::env::var_os(PARENT) {
        let dir = ExtractDir::new_in(Path::new(&parent)).unwrap();
        std::fs::write(dir.path().join("library"), b"library").unwrap();
        std::fs::write(Path::new(&parent).join("created"), b"").unwrap();
        std::mem::forget(dir);
        return;
    }
    let parent = tempfile::tempdir().unwrap();

    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "extract_dir::extract_dir_tests::ExtractDir___never_dropped___deleted_at_process_exit",
        ])
        .env(PARENT, parent.path())
        .status()
        .unwrap();

    assert!(status.success());
    let left: Vec<_> = std::fs::read_dir(parent.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["created"]);
}
