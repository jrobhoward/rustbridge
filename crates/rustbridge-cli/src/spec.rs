//! Parsing of colon-separated command-line values, such as `PLATFORM:PATH`
//!
//! A Windows path such as `C:\plugin.dll` has a colon of its own, so these values
//! cannot simply be split at every colon.

/// Split `PLATFORM:PATH` or `PLATFORM:VARIANT:PATH` into platform, variant and path.
/// The variant is `release` when it is left out.
pub(crate) fn parse_library(spec: &str) -> anyhow::Result<(String, String, String)> {
    let invalid = || {
        anyhow::anyhow!(
            "Invalid library format: {spec}. Expected PLATFORM:PATH or PLATFORM:VARIANT:PATH"
        )
    };
    let (platform, rest) = spec.split_once(':').ok_or_else(invalid)?;
    let (variant, path) = match rest.split_once(':') {
        Some((variant, path)) if !starts_with_drive(rest) => (variant, path),
        _ => ("release", rest),
    };
    if platform.is_empty() || variant.is_empty() || path.is_empty() {
        return Err(invalid());
    }
    Ok((platform.to_string(), variant.to_string(), path.to_string()))
}

/// Split `SOURCE:NAME` into the source path and the name in the bundle. The name is
/// after the last colon, so the source can be a Windows path.
pub(crate) fn split_source(spec: &str) -> Option<(&str, &str)> {
    spec.rsplit_once(':')
        .filter(|(source, name)| !source.is_empty() && !name.is_empty())
}

/// Whether the text starts with a Windows drive, such as `C:\` or `c:/`. Only on Windows:
/// elsewhere, `d:/lib.so` is the variant `d` and the path `/lib.so`.
fn starts_with_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    cfg!(windows)
        && bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

#[cfg(test)]
#[path = "spec/spec_tests.rs"]
mod spec_tests;
