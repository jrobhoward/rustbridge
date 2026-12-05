#![allow(non_snake_case)]

use super::*;

fn library(platform: &str, variant: &str, path: &str) -> (String, String, String) {
    (platform.to_string(), variant.to_string(), path.to_string())
}

#[test]
fn parse_library___platform_and_path___uses_release_variant() {
    let parsed = parse_library("linux-x86_64:target/release/libplugin.so").unwrap();

    assert_eq!(
        parsed,
        library("linux-x86_64", "release", "target/release/libplugin.so")
    );
}

#[test]
fn parse_library___platform_variant_and_path___uses_variant() {
    let parsed = parse_library("linux-x86_64:debug:target/debug/libplugin.so").unwrap();

    assert_eq!(
        parsed,
        library("linux-x86_64", "debug", "target/debug/libplugin.so")
    );
}

#[test]
fn parse_library___no_colon___fails() {
    let result = parse_library("target/release/libplugin.so");

    assert!(result.is_err());
}

#[test]
fn parse_library___empty_path___fails() {
    let result = parse_library("linux-x86_64:debug:");

    assert!(result.is_err());
}

#[cfg(windows)]
#[test]
fn parse_library___windows_absolute_path___uses_release_variant() {
    let parsed = parse_library(r"windows-x86_64:C:\build\plugin.dll").unwrap();

    assert_eq!(
        parsed,
        library("windows-x86_64", "release", r"C:\build\plugin.dll")
    );
}

#[cfg(windows)]
#[test]
fn parse_library___variant_and_windows_absolute_path___uses_variant() {
    let parsed = parse_library("windows-x86_64:debug:c:/build/plugin.dll").unwrap();

    assert_eq!(
        parsed,
        library("windows-x86_64", "debug", "c:/build/plugin.dll")
    );
}

#[cfg(not(windows))]
#[test]
fn parse_library___one_letter_variant_and_absolute_path___uses_variant() {
    let parsed = parse_library("linux-x86_64:d:/build/libplugin.so").unwrap();

    assert_eq!(parsed, library("linux-x86_64", "d", "/build/libplugin.so"));
}

#[test]
fn split_source___relative_source___splits_at_colon() {
    let parsed = split_source("src/messages.rs:messages.h");

    assert_eq!(parsed, Some(("src/messages.rs", "messages.h")));
}

#[test]
fn split_source___windows_absolute_source___splits_at_last_colon() {
    let parsed = split_source(r"C:\plugin\src\messages.rs:messages.h");

    assert_eq!(parsed, Some((r"C:\plugin\src\messages.rs", "messages.h")));
}

#[test]
fn split_source___no_name___is_none() {
    let parsed = split_source("src/messages.rs:");

    assert_eq!(parsed, None);
}
