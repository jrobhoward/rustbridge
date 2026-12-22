//! Plugin loader for dynamically loading rustbridge plugins.

use crate::error::{ConsumerError, ConsumerResult, library_load_error};
use crate::ffi_bindings::{
    FfiPluginHandle, PluginCallFn, PluginCallRawFn, PluginCreateFn, PluginFreeBufferFn,
    PluginGetRejectedCountFn, PluginGetStateFn, PluginInitFn, PluginSetLogLevelFn,
    PluginShutdownFn, RbResponseFreeFn,
};
use crate::log_callback::{LogCallbackFn, LogSlot};
use crate::plugin::NativePlugin;
use libloading::Library;
use rustbridge_bundle::{BundleLoader, SignatureCheck};
use rustbridge_core::PluginConfig;
use std::ffi::OsStr;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};
use tracing::{debug, warn};

/// Monotonic counter to ensure each bundle extraction gets a unique directory.
/// This prevents SIGBUS when multiple threads extract to the same path concurrently
/// (one thread truncates the .so file while another has it mmap'd).
static EXTRACT_INSTANCE: AtomicU64 = AtomicU64::new(0);

/// Loader for native plugins.
///
/// Provides methods to load plugins from shared libraries or bundles.
#[derive(Debug)]
pub struct NativePluginLoader;

impl NativePluginLoader {
    /// Load a plugin from a shared library path.
    ///
    /// Uses default configuration and no log callback.
    ///
    /// # Arguments
    ///
    /// * `path` - Path to the shared library (.so, .dylib, or .dll)
    ///
    /// # Example
    ///
    /// ```ignore
    /// let plugin = NativePluginLoader::load("target/release/libmy_plugin.so")?;
    /// ```
    pub fn load<P: AsRef<Path>>(path: P) -> ConsumerResult<NativePlugin> {
        Self::load_with_config(path, &PluginConfig::default(), None)
    }

    /// Load a plugin with custom configuration.
    ///
    /// # Arguments
    ///
    /// * `path` - Path to the shared library
    /// * `config` - Plugin configuration
    /// * `log_callback` - Optional callback to receive log messages
    ///
    /// # Example
    ///
    /// ```ignore
    /// let config = PluginConfig::default();
    /// let log_callback: LogCallbackFn = Arc::new(|level, target, msg| {
    ///     println!("[{level}] {target}: {msg}");
    /// });
    ///
    /// let plugin = NativePluginLoader::load_with_config(
    ///     "target/release/libmy_plugin.so",
    ///     &config,
    ///     Some(log_callback),
    /// )?;
    /// ```
    pub fn load_with_config<P: AsRef<Path>>(
        path: P,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
    ) -> ConsumerResult<NativePlugin> {
        let path = path.as_ref();
        debug!("Loading plugin from: {}", path.display());

        // Load the shared library
        // SAFETY: We're loading a shared library which requires unsafe
        let library = unsafe { Library::new(path) }.map_err(library_load_error)?;

        // Loads a symbol as the type of the variable it is assigned to
        macro_rules! symbol {
            ($name:literal) => {
                // SAFETY: the types in `ffi_bindings` match the C ABI
                unsafe { library.get($name).map(|symbol| *symbol) }
            };
        }

        let plugin_create: PluginCreateFn =
            symbol!(b"plugin_create\0").map_err(library_load_error)?;
        let plugin_init: PluginInitFn = symbol!(b"plugin_init\0").map_err(library_load_error)?;
        let plugin_call: PluginCallFn = symbol!(b"plugin_call\0").map_err(library_load_error)?;
        let plugin_shutdown: PluginShutdownFn =
            symbol!(b"plugin_shutdown\0").map_err(library_load_error)?;
        let plugin_get_state: PluginGetStateFn =
            symbol!(b"plugin_get_state\0").map_err(library_load_error)?;
        let plugin_get_rejected_count: PluginGetRejectedCountFn =
            symbol!(b"plugin_get_rejected_count\0").map_err(library_load_error)?;
        let plugin_set_log_level: PluginSetLogLevelFn =
            symbol!(b"plugin_set_log_level\0").map_err(library_load_error)?;
        let plugin_free_buffer: PluginFreeBufferFn =
            symbol!(b"plugin_free_buffer\0").map_err(library_load_error)?;

        // Optional binary transport symbols
        let plugin_call_raw: Option<PluginCallRawFn> = symbol!(b"plugin_call_raw\0").ok();
        let rb_response_free: Option<RbResponseFreeFn> = symbol!(b"rb_response_free\0").ok();

        let log_slot = log_callback.and_then(|callback| {
            let slot = LogSlot::new(callback);
            if slot.is_none() {
                warn!("Too many plugins have log callbacks, so this one's messages are dropped");
            }
            slot
        });
        let ffi_callback = log_slot.as_ref().and_then(LogSlot::ffi_callback);

        // Create the plugin instance
        // SAFETY: plugin_create returns a valid pointer or null
        let plugin_ptr = unsafe { plugin_create() };
        if plugin_ptr.is_null() {
            return Err(ConsumerError::NullHandle);
        }

        // Serialize config to JSON
        let config_json = serde_json::to_vec(config)?;

        // Initialize the plugin
        // SAFETY: plugin_ptr is valid, config_json is valid for its length
        let handle: FfiPluginHandle = unsafe {
            plugin_init(
                plugin_ptr,
                config_json.as_ptr(),
                config_json.len(),
                ffi_callback,
            )
        };

        if handle.is_null() {
            return Err(ConsumerError::NullHandle);
        }

        debug!("Plugin initialized with handle: {:?}", handle);

        // SAFETY: All pointers are valid and came from the library
        Ok(unsafe {
            NativePlugin::new(
                library,
                handle,
                plugin_call,
                plugin_call_raw,
                plugin_shutdown,
                plugin_get_state,
                plugin_get_rejected_count,
                plugin_set_log_level,
                plugin_free_buffer,
                rb_response_free,
                log_slot,
            )
        })
    }

    /// Load a plugin from a bundle file.
    ///
    /// Extracts the library for the current platform and loads it.
    ///
    /// Load a bundle once and keep the plugin open, instead of loading and closing it repeatedly.
    /// Each call extracts the library to a new directory, `.rustbridge-cache` next to the bundle,
    /// and the operating system may keep every copy loaded until the process exits, with its
    /// memory and file descriptors. If you cannot avoid it, use [`Self::load_bundle_to_dir`] with
    /// the same directory each time.
    ///
    /// # Arguments
    ///
    /// * `bundle_path` - Path to the .rbp bundle file
    /// * `check` - Which key the bundle's signatures must match
    ///
    /// # Example
    ///
    /// ```ignore
    /// let plugin = NativePluginLoader::load_bundle(
    ///     "my-plugin-1.0.0.rbp",
    ///     SignatureCheck::TrustedKey("U0..."),
    /// )?;
    /// ```
    pub fn load_bundle<P: AsRef<Path>>(
        bundle_path: P,
        check: SignatureCheck<'_>,
    ) -> ConsumerResult<NativePlugin> {
        Self::load_bundle_with_config(bundle_path, &PluginConfig::default(), None, check)
    }

    /// Load a plugin from a bundle with custom configuration.
    ///
    /// Avoid loading a bundle repeatedly in one process: see [`Self::load_bundle`].
    ///
    /// # Arguments
    ///
    /// * `bundle_path` - Path to the .rbp bundle file
    /// * `config` - Plugin configuration
    /// * `log_callback` - Optional callback to receive log messages
    /// * `check` - Which key the bundle's signatures must match
    ///
    /// # Example
    ///
    /// ```ignore
    /// let plugin = NativePluginLoader::load_bundle_with_config(
    ///     "my-plugin-1.0.0.rbp",
    ///     &PluginConfig::default(),
    ///     None,
    ///     SignatureCheck::TrustedKey("U0..."),
    /// )?;
    /// ```
    pub fn load_bundle_with_config<P: AsRef<Path>>(
        bundle_path: P,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
        check: SignatureCheck<'_>,
    ) -> ConsumerResult<NativePlugin> {
        Self::load_bundle_variant_with_config(bundle_path, "release", config, log_callback, check)
    }

    /// Load a specific variant from a bundle with custom configuration.
    ///
    /// Unlike `load_bundle_with_config` which always extracts the default (release) variant,
    /// this method extracts the named variant (e.g., "debug", "release").
    ///
    /// Avoid loading a bundle repeatedly in one process: see [`Self::load_bundle`].
    ///
    /// # Arguments
    ///
    /// * `bundle_path` - Path to the .rbp bundle file
    /// * `variant` - Variant name (e.g., "release", "debug")
    /// * `config` - Plugin configuration
    /// * `log_callback` - Optional callback to receive log messages
    /// * `check` - Which key the bundle's signatures must match
    ///
    /// # Example
    ///
    /// ```ignore
    /// let plugin = NativePluginLoader::load_bundle_variant_with_config(
    ///     "my-plugin-1.0.0.rbp",
    ///     "debug",
    ///     &PluginConfig::default(),
    ///     None,
    ///     SignatureCheck::TrustedKey("U0..."),
    /// )?;
    /// ```
    pub fn load_bundle_variant_with_config<P: AsRef<Path>>(
        bundle_path: P,
        variant: &str,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
        check: SignatureCheck<'_>,
    ) -> ConsumerResult<NativePlugin> {
        let bundle_path = bundle_path.as_ref();
        Self::load_bundle_from(bundle_path, variant, None, config, log_callback, check)
    }

    /// Load a plugin from a bundle to a specific extraction directory.
    ///
    /// This is useful when you want to control where the library is extracted, or if you
    /// cannot avoid loading the same bundle repeatedly: with the same directory each time, the loads
    /// can share one copy of the library (see [`Self::load_bundle`]).
    /// Plugins open at the same time then share its log callback and log level.
    ///
    /// # Arguments
    ///
    /// * `bundle_path` - Path to the .rbp bundle file
    /// * `extract_dir` - Directory to extract the library to
    /// * `config` - Plugin configuration
    /// * `log_callback` - Optional callback to receive log messages
    /// * `check` - Which key the bundle's signatures must match
    pub fn load_bundle_to_dir<P: AsRef<Path>, Q: AsRef<Path>>(
        bundle_path: P,
        extract_dir: Q,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
        check: SignatureCheck<'_>,
    ) -> ConsumerResult<NativePlugin> {
        Self::load_bundle_from(
            bundle_path.as_ref(),
            "release",
            Some(extract_dir.as_ref()),
            config,
            log_callback,
            check,
        )
    }

    /// Load a bundle with all options.
    fn load_bundle_from(
        bundle_path: &Path,
        variant: &str,
        extract_dir: Option<&Path>,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
        check: SignatureCheck<'_>,
    ) -> ConsumerResult<NativePlugin> {
        debug!(
            "Loading bundle variant '{variant}' from: {}",
            bundle_path.display()
        );

        // Open and validate the bundle
        let mut loader = BundleLoader::open(bundle_path)?;

        // Check platform support
        let platform = rustbridge_bundle::Platform::current().ok_or_else(|| {
            ConsumerError::Bundle(rustbridge_bundle::BundleError::UnsupportedPlatform(
                "Current platform is not supported".to_string(),
            ))
        })?;

        if !loader.supports_current_platform() {
            return Err(ConsumerError::Bundle(
                rustbridge_bundle::BundleError::UnsupportedPlatform(
                    "Current platform not supported by bundle".to_string(),
                ),
            ));
        }

        // When no explicit dir is provided, each load gets a unique directory to
        // prevent SIGBUS from concurrent threads overwriting a mmap'd file.
        let extract_dir = match extract_dir {
            Some(dir) => dir.to_path_buf(),
            None => {
                let plugin = &loader.manifest().plugin;
                let name = cache_dir_name("plugin.name", &plugin.name)?;
                let version = cache_dir_name("plugin.version", &plugin.version)?;
                let instance_id = EXTRACT_INSTANCE.fetch_add(1, Ordering::Relaxed);
                bundle_path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(".rustbridge-cache")
                    .join(name)
                    .join(version)
                    .join(format!("{variant}-{instance_id}"))
            }
        };

        let lib_path = loader.extract_library_verified(platform, variant, &extract_dir, check)?;

        debug!("Extracted library to: {}", lib_path.display());

        // Load the extracted library
        Self::load_with_config(lib_path, config, log_callback)
    }

    /// Load a plugin by name, searching standard library paths.
    ///
    /// Searches for the library in:
    /// 1. Current directory
    /// 2. `./target/release`
    /// 3. `./target/debug`
    /// 4. System library paths (LD_LIBRARY_PATH on Linux, etc.)
    ///
    /// # Arguments
    ///
    /// * `name` - Library name without prefix/suffix (e.g., "myplugin" finds "libmyplugin.so")
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Searches for libmyplugin.so (Linux), libmyplugin.dylib (macOS), myplugin.dll (Windows)
    /// let plugin = NativePluginLoader::load_by_name("myplugin")?;
    /// ```
    pub fn load_by_name(name: &str) -> ConsumerResult<NativePlugin> {
        Self::load_by_name_with_config(name, &PluginConfig::default(), None)
    }

    /// Load a plugin by name with custom configuration.
    pub fn load_by_name_with_config(
        name: &str,
        config: &PluginConfig,
        log_callback: Option<LogCallbackFn>,
    ) -> ConsumerResult<NativePlugin> {
        let lib_name = library_filename(name);

        // Search paths relative to CWD
        let mut search_paths = vec![
            std::path::PathBuf::from("."),
            std::path::PathBuf::from("./target/release"),
            std::path::PathBuf::from("./target/debug"),
        ];

        // During `cargo test`, CARGO_MANIFEST_DIR points to the crate root.
        // Walk up to find the workspace target directory so load_by_name works
        // regardless of which crate's tests are running.
        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            let manifest_path = std::path::PathBuf::from(manifest_dir);
            for ancestor in manifest_path.ancestors().skip(1) {
                let release = ancestor.join("target").join("release");
                if release.is_dir() {
                    search_paths.push(release);
                    search_paths.push(ancestor.join("target").join("debug"));
                    break;
                }
            }
        }

        for search_path in &search_paths {
            let full_path = search_path.join(&lib_name);
            if full_path.exists() {
                debug!("Found library at: {}", full_path.display());
                return Self::load_with_config(full_path, config, log_callback);
            }
        }

        // Try loading directly (system library paths)
        debug!("Attempting to load '{}' from system paths", lib_name);
        Self::load_with_config(&lib_name, config, log_callback)
    }
}

/// Get the platform-specific library filename for a given name.
///
/// - Linux: `lib{name}.so`
/// - macOS: `lib{name}.dylib`
/// - Windows: `{name}.dll`
fn library_filename(name: &str) -> String {
    #[cfg(target_os = "linux")]
    {
        format!("lib{name}.so")
    }
    #[cfg(target_os = "macos")]
    {
        format!("lib{name}.dylib")
    }
    #[cfg(target_os = "windows")]
    {
        format!("{name}.dll")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        format!("lib{name}.so")
    }
}

/// A manifest field as one directory of the extraction cache, or an error if it
/// would name another directory
///
/// The manifest is whatever the bundle's maker wrote, and unless the bundle is
/// checked against a trusted key, that can be anyone. A name such as `../..` or
/// an absolute path would otherwise extract the library outside the cache.
fn cache_dir_name<'a>(field: &str, value: &'a str) -> ConsumerResult<&'a str> {
    let mut components = Path::new(value).components();
    match (components.next(), components.next()) {
        // `components` drops a trailing separator, which the comparison catches
        (Some(Component::Normal(name)), None) if name == OsStr::new(value) => Ok(value),
        _ => Err(ConsumerError::Bundle(
            rustbridge_bundle::BundleError::InvalidManifest(format!(
                "{field} '{value}' cannot be used as a directory name"
            )),
        )),
    }
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn NativePluginLoader___load___nonexistent_library___returns_error() {
        let result = NativePluginLoader::load("/nonexistent/library.so");

        assert!(result.is_err());
        let err = result.err().unwrap();
        assert!(matches!(err, ConsumerError::LibraryLoad(_)));
    }

    #[test]
    fn NativePluginLoader___load_bundle___nonexistent_bundle___returns_error() {
        let result =
            NativePluginLoader::load_bundle("/nonexistent/bundle.rbp", SignatureCheck::Skip);

        assert!(result.is_err());
        let err = result.err().unwrap();
        assert!(matches!(err, ConsumerError::Bundle(_)));
    }

    #[test]
    fn NativePluginLoader___load_bundle_variant___nonexistent_bundle___returns_error() {
        let result = NativePluginLoader::load_bundle_variant_with_config(
            "/nonexistent/bundle.rbp",
            "debug",
            &PluginConfig::default(),
            None,
            SignatureCheck::Skip,
        );

        assert!(result.is_err());
        let err = result.err().unwrap();
        assert!(matches!(err, ConsumerError::Bundle(_)));
    }
}
