//! Error types for the consumer crate.

use std::error::Error as StdError;
use std::fmt;

use rustbridge_core::LifecycleState;
use thiserror::Error;

/// Errors that can occur when loading or calling plugins.
///
/// New variants may be added in a minor release, so a `match` on this type
/// needs a wildcard arm.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ConsumerError {
    /// Failed to load the shared library, or to resolve a required symbol in
    /// it.
    #[error("failed to load library: {0}")]
    LibraryLoad(LibraryLoadError),

    /// Plugin initialization failed.
    #[error("plugin initialization failed: {0}")]
    InitFailed(String),

    /// Plugin call failed.
    #[error("plugin call failed: {0}")]
    CallFailed(#[from] rustbridge_core::PluginError),

    /// Bundle loading error.
    #[error("bundle error: {0}")]
    Bundle(#[from] rustbridge_bundle::BundleError),

    /// Failed to parse response from plugin.
    #[error("invalid response: {0}")]
    InvalidResponse(String),

    /// Plugin is not in Active state.
    #[error("plugin not active (state: {0:?})")]
    NotActive(LifecycleState),

    /// Plugin initialization returned null handle.
    #[error("null handle returned from plugin")]
    NullHandle,

    /// Required FFI symbol not found in library.
    #[error("missing symbol: {0}")]
    MissingSymbol(String),

    /// I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Serialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

/// Result type for consumer operations.
pub type ConsumerResult<T> = Result<T, ConsumerError>;

/// An error from the dynamic-loading library that opens plugin libraries.
///
/// Opaque on purpose: the dynamic-loading library's own error type is not
/// part of this crate's API, so upgrading that library is not a breaking
/// change here. The message is available through
/// [`Display`](fmt::Display), and the underlying error through
/// [`std::error::Error::source`].
#[derive(Debug)]
pub struct LibraryLoadError {
    inner: libloading::Error,
}

impl fmt::Display for LibraryLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.inner, f)
    }
}

impl StdError for LibraryLoadError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&self.inner)
    }
}

/// Converts a dynamic-loading error into a [`ConsumerError`].
///
/// Deliberately not a `From` impl: a public `impl From<libloading::Error>
/// for ConsumerError` would put the dynamic-loading library's type back into
/// this crate's API. Use as `.map_err(library_load_error)?`.
pub(crate) fn library_load_error(err: libloading::Error) -> ConsumerError {
    ConsumerError::LibraryLoad(LibraryLoadError { inner: err })
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]

    use super::*;

    #[test]
    fn ConsumerError___library_load___displays_message() {
        // Create a libloading error by trying to load a nonexistent library
        let lib_result: Result<libloading::Library, _> =
            unsafe { libloading::Library::new("/nonexistent/library.so") };

        let err = library_load_error(lib_result.unwrap_err());

        assert!(err.to_string().contains("failed to load library"));
        let ConsumerError::LibraryLoad(load) = &err else {
            panic!("expected ConsumerError::LibraryLoad, got {err:?}");
        };
        assert!(StdError::source(load).is_some());
    }

    #[test]
    fn ConsumerError___init_failed___displays_message() {
        let err = ConsumerError::InitFailed("config parse error".to_string());

        assert_eq!(
            err.to_string(),
            "plugin initialization failed: config parse error"
        );
    }

    #[test]
    fn ConsumerError___not_active___displays_state() {
        let err = ConsumerError::NotActive(LifecycleState::Stopped);

        assert!(err.to_string().contains("Stopped"));
    }

    #[test]
    fn ConsumerError___null_handle___displays_message() {
        let err = ConsumerError::NullHandle;

        assert_eq!(err.to_string(), "null handle returned from plugin");
    }

    #[test]
    fn ConsumerError___missing_symbol___displays_symbol_name() {
        let err = ConsumerError::MissingSymbol("plugin_init".to_string());

        assert_eq!(err.to_string(), "missing symbol: plugin_init");
    }

    #[test]
    fn ConsumerError___invalid_response___displays_reason() {
        let err = ConsumerError::InvalidResponse("malformed JSON".to_string());

        assert_eq!(err.to_string(), "invalid response: malformed JSON");
    }
}
