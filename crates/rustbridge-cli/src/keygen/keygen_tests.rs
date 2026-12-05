#![allow(non_snake_case)]

use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn write_secret_key___new_file___only_owner_can_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signing.key");

    write_secret_key(&path, "secret").unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn write_secret_key___existing_readable_file___only_owner_can_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signing.key");
    std::fs::write(&path, "a longer old secret").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664)).unwrap();

    write_secret_key(&path, "secret").unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}
