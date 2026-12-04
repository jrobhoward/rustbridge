//! Plugin bundle format for rustbridge
//!
//! This crate provides types and utilities for creating and loading `.rbp`
//! (rustbridge plugin) bundles - standardized archives containing multi-platform
//! plugin libraries and metadata.
//!
//! # Bundle Structure
//!
//! ```text
//! my-plugin-1.0.0.rbp
//! ├── manifest.json
//! ├── schema/
//! │   ├── messages.json          # JSON Schema for message types
//! │   └── messages.h             # C header with struct definitions
//! ├── lib/
//! │   ├── linux-x86_64/
//! │   │   └── libmyplugin.so
//! │   ├── darwin-aarch64/
//! │   │   └── libmyplugin.dylib
//! │   └── windows-x86_64/
//! │       └── myplugin.dll
//! └── docs/
//!     └── README.md
//! ```
//!
//! # Example
//!
//! ```no_run
//! use rustbridge_bundle::{BundleBuilder, Manifest, Platform};
//!
//! // Create a bundle
//! let manifest = Manifest::new("my-plugin", "1.0.0");
//! let builder = BundleBuilder::new(manifest)
//!     .add_library(Platform::LinuxX86_64, "target/release/libmyplugin.so")?
//!     .add_library(Platform::DarwinAarch64, "target/release/libmyplugin.dylib")?;
//!
//! builder.write("my-plugin-1.0.0.rbp")?;
//! # Ok::<(), rustbridge_bundle::BundleError>(())
//! ```
//!
//! # Features
//!
//! - `sign`: sign bundles while building them, with `BundleBuilder::with_signing_key`.
//!   Verifying signatures does not need it.

#![forbid(unsafe_code)]

mod error;
mod manifest;
mod platform;
#[cfg(any(test, feature = "sign"))]
mod signing;
#[cfg(not(any(test, feature = "sign")))]
#[path = "signing_disabled.rs"]
mod signing;

pub mod builder;
pub mod loader;

pub use builder::BundleBuilder;
pub use error::{ArchiveError, BundleError};
pub use loader::{BundleLoader, SignatureCheck};
pub use manifest::{
    BuildInfo, GitInfo, Manifest, PlatformInfo, PluginInfo, Sbom, SchemaInfo, VariantInfo,
};
pub use platform::Platform;
#[cfg(any(test, feature = "sign"))]
pub use signing::SigningKey;

/// Result type for bundle operations.
pub type BundleResult<T> = Result<T, BundleError>;

/// Bundle file extension.
pub const BUNDLE_EXTENSION: &str = "rbp";

/// Current bundle format version.
pub const BUNDLE_VERSION: &str = "1.0";

/// Bundle format version 1.1 (variant-level metadata).
pub const BUNDLE_VERSION_1_1: &str = "1.1";

/// Manifest file name within the bundle.
pub const MANIFEST_FILE: &str = "manifest.json";
