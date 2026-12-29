"""Bundle loader for .rbp plugin bundles."""

from __future__ import annotations

import atexit
import hashlib
import os
import platform
import re
import shutil
import stat
import sys
import tempfile
import zipfile
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from typing import TYPE_CHECKING, Callable

from rustbridge.core.bundle_manifest import BundleManifest, BridgeInfo, BuildInfo, SchemaInfo
from rustbridge.core.minisign_verifier import MinisignVerifier
from rustbridge.core.plugin_exception import PluginException

if TYPE_CHECKING:
    from rustbridge.core.log_level import LogLevel
    from rustbridge.core.plugin_config import PluginConfig
    from rustbridge.native.native_plugin import NativePlugin

# Finds what a schema name must not have, because the schema is written to a file of that name:
# an empty, "." or ".." part, which includes absolute paths, or a drive ("C:") or NUL character.
# Windows ignores spaces and dots at the end of a part, so ".. " counts as "..". The rule is the
# same on every OS and in every loader: see schema_names.json in rustbridge-bundle's test data.
_UNSAFE_SCHEMA_NAME = re.compile(r"[:\x00]|(?:^|[/\\])[. ]*(?:[/\\]|\Z)")

# The largest manifest that is read, in bytes. The manifest is read before anything is
# verified, and a small bundle can contain a file that decompresses to many gigabytes.
_MAX_MANIFEST_SIZE = 16 * 1024 * 1024

# The largest signature file that is read, in bytes
_MAX_SIGNATURE_SIZE = 1024 * 1024

# The largest other file that is read, in bytes, unless the host sets another limit
_DEFAULT_MAX_FILE_SIZE = 1024 * 1024 * 1024

# Type alias for log callback
LogCallbackFn = Callable[["LogLevel", str, str], None]


def _make_temp_dir(prefix: str) -> str:
    """Create a temporary directory that is deleted when the program exits."""
    temp_dir = tempfile.mkdtemp(prefix=prefix)
    atexit.register(_remove_temp_dir, temp_dir, os.getpid())
    return temp_dir


def _remove_temp_dir(temp_dir: str, process: int) -> None:
    """Delete a temporary directory at exit, after closing the plugins that may use it.

    Does nothing in a forked child of the process that created the directory.

    atexit runs the last registered function first, so the plugins are closed here rather
    than relying on the order of registration. Windows cannot delete a loaded library.
    """
    from rustbridge.native.native_plugin import close_open_plugins

    if process != os.getpid():
        return
    close_open_plugins()
    shutil.rmtree(temp_dir, ignore_errors=True)


class BundleLoader:
    """
    Loader for RustBridge plugin bundles (.rbp files).

    Provides functionality to:
    - Extract and parse bundle manifests
    - Extract platform-specific libraries
    - Verify SHA256 checksums
    - Verify minisign signatures (optional)

    Example:
        # Load with signature verification (default)
        loader = BundleLoader(trusted_public_key="U0...")  # or an Ed25519 key, "RW..."
        with loader.load("my-plugin-1.0.0.rbp") as plugin:
            response = plugin.call("echo", '{"message": "hello"}')

        # Load without signature verification (development only)
        loader = BundleLoader(verify_signatures=False)
        with loader.load("my-plugin-1.0.0.rbp") as plugin:
            ...
    """

    def __init__(
        self,
        verify_signatures: bool = True,
        trusted_public_key: str | None = None,
        embedded_key_integrity_only: bool = False,
        max_file_size: int = _DEFAULT_MAX_FILE_SIZE,
    ) -> None:
        """
        Create a new BundleLoader.

        Args:
            verify_signatures: Whether to verify minisign signatures (default: True).
            trusted_public_key: The minisign public key that signatures must match. Required
                unless verify_signatures is False. Get it from the plugin's author, not from
                the bundle. An Ed25519 key ("RW...") checks the bundle's Ed25519 signatures and
                an SLH-DSA key ("U0...") its SLH-DSA signatures; the others are ignored.
            embedded_key_integrity_only: Without a trusted_public_key, verify signatures
                against the keys inside the bundle, of every algorithm it has a key for. This detects corruption, but not tampering:
                anyone can change a bundle and sign it again with their own key.
            max_file_size: The largest file to read from a bundle, in bytes once decompressed
                (default: 1 GiB). Reading a larger one raises PluginException. Files are read
                into memory before their checksum and signature are checked, so this also limits
                how much memory a malicious bundle can use. It does not apply to the manifest
                (16 MiB) and signatures (1 MiB).

        Raises:
            ValueError: If max_file_size is not positive.
        """
        if max_file_size <= 0:
            raise ValueError(f"max_file_size must be positive: {max_file_size}")
        self._max_file_size = max_file_size
        self._verify_signatures = verify_signatures
        self._trusted_public_key = trusted_public_key
        self._embedded_key_integrity_only = embedded_key_integrity_only

    def load(self, bundle_path: str | Path) -> "NativePlugin":
        """
        Load plugin from .rbp bundle.

        Load a bundle once and keep the plugin open, instead of loading and closing it repeatedly.
        Each load extracts the library to a new path, and the operating system may keep every copy
        loaded until the process exits, with its memory and file descriptors. If you cannot avoid
        it, call extract_library_to_temp once and pass its path to NativePluginLoader each time.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            The loaded NativePlugin.

        Raises:
            PluginException: If loading fails.
            FileNotFoundError: If bundle file doesn't exist.
        """
        from rustbridge.core.plugin_config import PluginConfig

        return self.load_with_config(bundle_path, PluginConfig.defaults())

    def load_with_config(
        self,
        bundle_path: str | Path,
        config: "PluginConfig",
        log_callback: LogCallbackFn | None = None,
    ) -> "NativePlugin":
        """
        Load plugin from .rbp bundle with configuration.

        Avoid loading a bundle repeatedly in one process: see load.

        Args:
            bundle_path: Path to the .rbp bundle file.
            config: Plugin configuration.
            log_callback: Optional callback for log messages; see
                NativePluginLoader.load_with_config for its rules.

        Returns:
            The loaded NativePlugin.

        Raises:
            PluginException: If loading fails.
            FileNotFoundError: If bundle file doesn't exist.
        """
        from rustbridge.native.plugin_loader import NativePluginLoader

        bundle_path = Path(bundle_path)
        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        # Extract library to unique temp directory
        temp_dir = _make_temp_dir("rustbridge-")
        try:
            lib_path = self._extract_library_internal(
                bundle_path, Path(temp_dir), fail_if_exists=False
            )
            return NativePluginLoader.load_with_config(
                str(lib_path), config, log_callback
            )
        except Exception:
            # Clean up temp directory on failure
            shutil.rmtree(temp_dir, ignore_errors=True)
            raise

    def load_variant_with_config(
        self,
        bundle_path: str | Path,
        variant: str,
        config: "PluginConfig",
        log_callback: LogCallbackFn | None = None,
    ) -> "NativePlugin":
        """
        Load a specific variant from .rbp bundle with configuration.

        Unlike `load_with_config` which always extracts the default (release) variant,
        this method extracts the named variant (e.g., "debug", "release").

        Args:
            bundle_path: Path to the .rbp bundle file.
            variant: Variant name (e.g., "release", "debug").
            config: Plugin configuration.
            log_callback: Optional callback for log messages; see
                NativePluginLoader.load_with_config for its rules.

        Returns:
            The loaded NativePlugin.

        Raises:
            PluginException: If loading fails or variant not found.
            FileNotFoundError: If bundle file doesn't exist.
        """
        from rustbridge.native.plugin_loader import NativePluginLoader

        bundle_path = Path(bundle_path)
        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        # Include variant in the temp directory name to prevent cache collisions
        temp_dir = _make_temp_dir(f"rustbridge-{variant}-")
        try:
            lib_path = self._extract_library_internal(
                bundle_path, Path(temp_dir), fail_if_exists=False, variant=variant
            )
            return NativePluginLoader.load_with_config(
                str(lib_path), config, log_callback
            )
        except Exception:
            # Clean up temp directory on failure
            shutil.rmtree(temp_dir, ignore_errors=True)
            raise

    def extract_library_to_temp(self, bundle_path: str | Path) -> Path:
        """
        Extract and verify library from bundle to a unique temporary directory.

        The library is extracted to a unique subdirectory under the system temp
        directory, ensuring no conflicts with other extractions. It is deleted when
        the program exits, except on Windows if the library is still loaded.

        Plugins loaded from the same path share the library's log callback and log level while
        they are open at the same time.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            Path to the extracted library file.

        Raises:
            PluginException: If extraction or verification fails.
        """
        bundle_path = Path(bundle_path)
        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        # Create unique temp directory under system temp path
        temp_dir = _make_temp_dir("rustbridge-")
        return self._extract_library_internal(
            bundle_path, Path(temp_dir), fail_if_exists=False
        )

    def extract_library(self, bundle_path: str | Path, dest_dir: str | Path) -> Path:
        """
        Extract and verify library from bundle to the specified directory.

        This method will fail if the library file already exists at the target path.
        This prevents accidental overwrites and ensures the caller has explicit
        control over file lifecycle.

        Args:
            bundle_path: Path to the .rbp bundle file.
            dest_dir: Directory to extract the library to.

        Returns:
            Path to the extracted library file.

        Raises:
            PluginException: If extraction or verification fails.
            FileExistsError: If the library file already exists at the target path.
        """
        bundle_path = Path(bundle_path)
        dest_dir = Path(dest_dir)

        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        return self._extract_library_internal(bundle_path, dest_dir, fail_if_exists=True)

    def _extract_library_internal(
        self,
        bundle_path: Path,
        dest_dir: Path,
        *,
        fail_if_exists: bool,
        variant: str | None = None,
    ) -> Path:
        """
        Internal method to extract the library with configurable overwrite behavior.

        Args:
            bundle_path: Path to the .rbp bundle file.
            dest_dir: Directory to extract the library to.
            fail_if_exists: If True, raise FileExistsError if file already exists.
            variant: Variant to extract (defaults to platform's default variant).

        Returns:
            Path to the extracted library file.
        """
        with self._open_bundle(bundle_path) as zip_file:
            # Load manifest
            manifest = self._load_manifest(zip_file)

            # Detect platform
            current_platform = self.get_current_platform()
            platform_info = manifest.get_platform(current_platform)
            if not platform_info:
                raise PluginException(f"Platform not supported: {current_platform}")

            # Get effective variant
            effective_variant = variant or platform_info.get_default_variant()

            # Get library path and checksum for the variant
            library_path = platform_info.get_library(effective_variant)
            checksum = platform_info.get_checksum(effective_variant)

            if not library_path:
                raise PluginException(
                    f"Variant '{effective_variant}' not found for platform '{current_platform}'"
                )

            # Read library data
            lib_data = self._read_zip_entry(zip_file, library_path, self._max_file_size)

            # Verify checksum
            if not self._verify_checksum(lib_data, checksum):
                raise PluginException(f"Checksum verification failed for {library_path}")

            # Verify library signature if enabled
            if self._verify_signatures:
                self._verify_library_signature(zip_file, manifest, library_path, lib_data)

            # Determine output path
            output_path = self._output_path(library_path, dest_dir)

            # Check if file already exists when user specifies path
            if fail_if_exists and output_path.exists():
                raise FileExistsError(
                    f"Library already exists at target path: {output_path}. "
                    "Remove the existing file or use extract_library_to_temp() "
                    "for automatic temp directory."
                )

            # Ensure output directory exists
            dest_dir.mkdir(parents=True, exist_ok=True)

            # Write the library
            output_path.write_bytes(lib_data)

            # Make executable on Unix
            if os.name != "nt":
                current_mode = output_path.stat().st_mode
                output_path.chmod(
                    current_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
                )

            return output_path

    def extract_library_variant(
        self,
        bundle_path: str | Path,
        dest_dir: str | Path,
        variant: str,
    ) -> Path:
        """
        Extract a specific variant of the library from bundle to the specified directory.

        This method will fail if the library file already exists at the target path.

        Args:
            bundle_path: Path to the .rbp bundle file.
            dest_dir: Directory to extract the library to.
            variant: Variant name (e.g., "release", "debug").

        Returns:
            Path to the extracted library file.

        Raises:
            PluginException: If extraction or verification fails, or variant not found.
            FileExistsError: If the library file already exists at the target path.
        """
        bundle_path = Path(bundle_path)
        dest_dir = Path(dest_dir)

        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        return self._extract_library_internal(
            bundle_path, dest_dir, fail_if_exists=True, variant=variant
        )

    def list_variants(self, bundle_path: str | Path, platform: str | None = None) -> list[str]:
        """
        List available variants for a platform.

        Args:
            bundle_path: Path to the .rbp bundle file.
            platform: Platform string (e.g., "linux-x86_64"). Defaults to current platform.

        Returns:
            List of available variant names.

        Raises:
            PluginException: If platform is not supported.
        """
        manifest = self.get_manifest(bundle_path)
        platform = platform or self.get_current_platform()
        platform_info = manifest.get_platform(platform)
        if not platform_info:
            raise PluginException(f"Platform not supported: {platform}")
        return platform_info.list_variants()

    def get_default_variant(self, bundle_path: str | Path, platform: str | None = None) -> str:
        """
        Get the default variant for a platform.

        Args:
            bundle_path: Path to the .rbp bundle file.
            platform: Platform string (e.g., "linux-x86_64"). Defaults to current platform.

        Returns:
            Default variant name (typically "release").
        """
        manifest = self.get_manifest(bundle_path)
        platform = platform or self.get_current_platform()
        platform_info = manifest.get_platform(platform)
        if not platform_info:
            return "release"
        return platform_info.get_default_variant()

    def get_build_info(self, bundle_path: str | Path) -> BuildInfo | None:
        """
        Get top-level build info from the manifest.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            BuildInfo if present, None otherwise.
        """
        manifest = self.get_manifest(bundle_path)
        return manifest.build_info

    def get_effective_build_info(
        self,
        bundle_path: str | Path,
        platform: str | None = None,
        variant: str = "release",
    ) -> BuildInfo | None:
        """
        Get effective build info for a platform/variant (v1.1).

        Variant-level overrides top-level.

        Args:
            bundle_path: Path to the .rbp bundle file.
            platform: Platform string. Defaults to current platform.
            variant: Variant name (e.g., "release").

        Returns:
            Effective BuildInfo, or None if neither set.
        """
        manifest = self.get_manifest(bundle_path)
        platform = platform or self.get_current_platform()
        return manifest.get_effective_build_info(platform, variant)

    def has_jni_bridge(self, bundle_path: str | Path) -> bool:
        """
        Check if the bundle includes a JNI bridge library.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            True if the bundle contains at least one JNI bridge library.
        """
        manifest = self.get_manifest(bundle_path)
        return (
            manifest.bridges is not None
            and manifest.bridges.jni is not None
            and len(manifest.bridges.jni) > 0
        )

    def extract_jni_bridge_to_temp(self, bundle_path: str | Path) -> Path:
        """
        Extract and verify JNI bridge library from bundle to a unique temp directory.

        The library is extracted to a unique subdirectory under the system temp
        directory, ensuring no conflicts with other extractions. It is deleted when
        the program exits, except on Windows if the library is still loaded.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            Path to the extracted library file.

        Raises:
            PluginException: If extraction or verification fails.
        """
        bundle_path = Path(bundle_path)
        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        # Create unique temp directory under system temp path
        temp_dir = _make_temp_dir("rustbridge-")
        return self._extract_jni_bridge_internal(
            bundle_path, Path(temp_dir), fail_if_exists=False
        )

    def extract_jni_bridge(self, bundle_path: str | Path, dest_dir: str | Path) -> Path:
        """
        Extract and verify JNI bridge library from bundle to the specified directory.

        This method will fail if the library file already exists at the target path.

        Args:
            bundle_path: Path to the .rbp bundle file.
            dest_dir: Directory to extract the library to.

        Returns:
            Path to the extracted library file.

        Raises:
            PluginException: If extraction or verification fails.
            FileExistsError: If the library file already exists at the target path.
        """
        bundle_path = Path(bundle_path)
        dest_dir = Path(dest_dir)

        if not bundle_path.exists():
            raise FileNotFoundError(f"Bundle not found: {bundle_path}")

        return self._extract_jni_bridge_internal(bundle_path, dest_dir, fail_if_exists=True)

    def _extract_jni_bridge_internal(
        self,
        bundle_path: Path,
        dest_dir: Path,
        *,
        fail_if_exists: bool,
        variant: str | None = None,
    ) -> Path:
        """
        Internal method to extract the JNI bridge library.

        Args:
            bundle_path: Path to the .rbp bundle file.
            dest_dir: Directory to extract the library to.
            fail_if_exists: If True, raise FileExistsError if file already exists.
            variant: Variant to extract (defaults to platform's default variant).

        Returns:
            Path to the extracted library file.
        """
        with self._open_bundle(bundle_path) as zip_file:
            # Load manifest
            manifest = self._load_manifest(zip_file)

            # Check if JNI bridge is available
            if manifest.bridges is None or not manifest.bridges.jni:
                raise PluginException("Bundle does not contain a JNI bridge library")

            # Detect platform
            current_platform = self.get_current_platform()
            platform_info = manifest.bridges.jni.get(current_platform)
            if not platform_info:
                raise PluginException(
                    f"JNI bridge not available for platform: {current_platform}"
                )

            # Get effective variant
            effective_variant = variant or platform_info.get_default_variant()

            # Get library path and checksum for the variant
            library_path = platform_info.get_library(effective_variant)
            checksum = platform_info.get_checksum(effective_variant)

            if not library_path:
                raise PluginException(
                    f"JNI bridge variant '{effective_variant}' not found for platform '{current_platform}'"
                )

            # Read library data
            lib_data = self._read_zip_entry(zip_file, library_path, self._max_file_size)

            # Verify checksum
            if not self._verify_checksum(lib_data, checksum):
                raise PluginException(f"Checksum verification failed for JNI bridge: {library_path}")

            # Verify library signature if enabled
            if self._verify_signatures:
                self._verify_library_signature(zip_file, manifest, library_path, lib_data)

            # Determine output path
            output_path = self._output_path(library_path, dest_dir)

            # Check if file already exists when user specifies path
            if fail_if_exists and output_path.exists():
                raise FileExistsError(
                    f"JNI bridge already exists at target path: {output_path}. "
                    "Remove the existing file or use extract_jni_bridge_to_temp() "
                    "for automatic temp directory."
                )

            # Ensure output directory exists
            dest_dir.mkdir(parents=True, exist_ok=True)

            # Write the library
            output_path.write_bytes(lib_data)

            # Make executable on Unix
            if os.name != "nt":
                current_mode = output_path.stat().st_mode
                output_path.chmod(
                    current_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
                )

            return output_path

    def get_manifest(self, bundle_path: str | Path) -> BundleManifest:
        """
        Read the manifest from a bundle without extracting.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            The parsed BundleManifest.

        Raises:
            PluginException: If the manifest cannot be read, or its signature is not valid.
        """
        with self._open_bundle(bundle_path) as zip_file:
            return self._load_manifest(zip_file)

    def list_files(self, bundle_path: str | Path) -> list[str]:
        """
        List all files in the bundle.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            List of file paths within the bundle.
        """
        with self._open_bundle(bundle_path) as zip_file:
            return zip_file.namelist()

    def get_schemas(self, bundle_path: str | Path) -> dict[str, SchemaInfo]:
        """
        Get all available schemas in the bundle.

        Args:
            bundle_path: Path to the .rbp bundle file.

        Returns:
            Dictionary mapping schema names to SchemaInfo objects.
        """
        manifest = self.get_manifest(bundle_path)
        return manifest.schemas

    def extract_schema(
        self, bundle_path: str | Path, schema_name: str, dest_dir: str | Path
    ) -> Path:
        """
        Extract a schema file from the bundle.

        The file is named after the schema, in dest_dir or, for a name such as
        "v1/messages.h", in a subdirectory of it. An existing file is overwritten.

        Args:
            bundle_path: Path to the .rbp bundle file.
            schema_name: Name of the schema (e.g., "messages.h").
            dest_dir: Directory to extract the schema to.

        Returns:
            Path to the extracted schema file.

        Raises:
            PluginException: If extraction fails, the schema is not found, or its name
                is not a path inside dest_dir.
        """
        bundle_path = Path(bundle_path)
        dest_dir = Path(dest_dir)

        with self._open_bundle(bundle_path) as zip_file:
            manifest = self._load_manifest(zip_file)

            schema_info = manifest.schemas.get(schema_name)
            if not schema_info:
                raise PluginException(f"Schema not found in bundle: {schema_name}")

            # The name comes from the manifest, which anyone can have written unless a
            # trusted key is set
            if _UNSAFE_SCHEMA_NAME.search(schema_name):
                raise PluginException(
                    f"Schema name cannot be used as a file name: {schema_name}"
                )

            # Read schema data
            schema_data = self._read_zip_entry(
                zip_file, schema_info.path, self._max_file_size
            )

            # Verify checksum
            if not self._verify_checksum(schema_data, schema_info.checksum):
                raise PluginException(
                    f"Checksum verification failed for schema {schema_name}"
                )

            # Write to output directory
            output_path = dest_dir / schema_name
            output_path.parent.mkdir(parents=True, exist_ok=True)
            output_path.write_bytes(schema_data)

            return output_path

    def read_schema(self, bundle_path: str | Path, schema_name: str) -> str:
        """
        Read a schema file content as string.

        Args:
            bundle_path: Path to the .rbp bundle file.
            schema_name: Name of the schema (e.g., "messages.h").

        Returns:
            Schema file content as a string.

        Raises:
            PluginException: If reading fails or schema not found.
        """
        with self._open_bundle(bundle_path) as zip_file:
            manifest = self._load_manifest(zip_file)

            schema_info = manifest.schemas.get(schema_name)
            if not schema_info:
                raise PluginException(f"Schema not found in bundle: {schema_name}")

            # Read schema data
            schema_data = self._read_zip_entry(
                zip_file, schema_info.path, self._max_file_size
            )

            # Verify checksum
            if not self._verify_checksum(schema_data, schema_info.checksum):
                raise PluginException(
                    f"Checksum verification failed for schema {schema_name}"
                )

            return self._decode(schema_data, schema_info.path)

    @staticmethod
    def get_current_platform() -> str:
        """
        Return platform string for current system.

        Returns:
            Platform string like "linux-x86_64", "darwin-aarch64", etc.
        """
        system = platform.system().lower()
        machine = platform.machine().lower()

        os_map = {"linux": "linux", "darwin": "darwin", "windows": "windows"}
        arch_map = {
            "x86_64": "x86_64",
            "amd64": "x86_64",
            "aarch64": "aarch64",
            "arm64": "aarch64",
        }

        os_name = os_map.get(system, system)
        arch_name = arch_map.get(machine, machine)

        return f"{os_name}-{arch_name}"

    @staticmethod
    @contextmanager
    def _open_bundle(bundle_path: str | Path) -> Iterator[zipfile.ZipFile]:
        """Open a bundle, and raise PluginException if it is not a valid zip file."""
        with open(bundle_path, "rb") as file:
            try:
                zip_file = zipfile.ZipFile(file)
            except Exception as e:  # zipfile raises many types, not only BadZipFile
                raise PluginException(f"Not a valid bundle: {e}") from e
            with zip_file:
                yield zip_file

    def _load_manifest(self, zip_file: zipfile.ZipFile) -> BundleManifest:
        """Load the manifest from a zip file, and verify its signature if enabled."""
        # Read only once: another program could change the bundle in between
        manifest_data = self._read_zip_entry(zip_file, "manifest.json", _MAX_MANIFEST_SIZE)
        manifest = BundleManifest.from_json(self._decode(manifest_data, "manifest.json"))
        if self._verify_signatures:
            self._verify_manifest_signature(zip_file, manifest, manifest_data)
        return manifest

    def _verifiers(self, manifest: BundleManifest) -> list[MinisignVerifier]:
        """Get the verifiers that signatures must pass.

        The trusted key's, or with embedded_key_integrity_only one for each key in the manifest.
        A key's algorithm chooses the signature files checked: .minisig for an Ed25519 key,
        .minisig2 for an SLH-DSA key. Signatures of other algorithms are ignored.
        """
        if self._trusted_public_key:
            return [MinisignVerifier(self._trusted_public_key)]
        if not self._embedded_key_integrity_only:
            raise PluginException(
                "No trusted public key to verify the bundle's signatures with. Pass one as "
                "trusted_public_key, or turn verification off with verify_signatures=False."
            )
        verifiers = []
        for key, field_name, suffix in (
            (manifest.public_key, "public_key", ".minisig"),
            (manifest.slh_dsa_public_key, "slh_dsa_public_key", ".minisig2"),
        ):
            if key:
                try:
                    verifier = MinisignVerifier(key)
                except ValueError as e:
                    raise PluginException(f"The manifest's {field_name} is not valid: {e}") from e
                if verifier.signature_suffix != suffix:
                    raise PluginException(
                        f"The manifest's {field_name} is a key of the wrong algorithm"
                    )
                verifiers.append(verifier)
        if not verifiers:
            raise PluginException("The bundle does not contain a public key")
        return verifiers

    def _read_signature(
        self, zip_file: zipfile.ZipFile, path: str, verifier: MinisignVerifier
    ) -> str:
        """Read the signature of path that verifier checks."""
        sig_path = path + verifier.signature_suffix
        if sig_path not in zip_file.namelist():
            raise PluginException(
                f"Signature verification enabled but {sig_path} not found in bundle"
            )
        data = self._read_zip_entry(zip_file, sig_path, _MAX_SIGNATURE_SIZE)
        return self._decode(data, sig_path)

    @staticmethod
    def _decode(data: bytes, path: str) -> str:
        """Decode the contents of a text file in the bundle."""
        try:
            return data.decode("utf-8")
        except UnicodeDecodeError as e:
            raise PluginException(f"{path} is not valid UTF-8: {e}") from e

    @staticmethod
    def _output_path(library_path: str, dest_dir: Path) -> Path:
        """Get the path in dest_dir to extract a library to."""
        name = Path(library_path).name
        if name in ("", ".."):
            raise PluginException(f"Not the path of a file: {library_path}")
        return dest_dir / name

    def _verify_manifest_signature(
        self, zip_file: zipfile.ZipFile, manifest: BundleManifest, manifest_data: bytes
    ) -> None:
        """Verify the signature of manifest_data, which manifest was parsed from."""
        for verifier in self._verifiers(manifest):
            signature = self._read_signature(zip_file, "manifest.json", verifier)
            self._check_signature(
                verifier, manifest_data, signature, "Manifest signature verification failed"
            )

    def _verify_library_signature(
        self,
        zip_file: zipfile.ZipFile,
        manifest: BundleManifest,
        library_path: str,
        library_data: bytes,
    ) -> None:
        """Verify the library signature."""
        for verifier in self._verifiers(manifest):
            signature = self._read_signature(zip_file, library_path, verifier)
            self._check_signature(
                verifier,
                library_data,
                signature,
                f"Library signature verification failed: {library_path}",
            )

    @staticmethod
    def _check_signature(
        verifier: MinisignVerifier, data: bytes, signature: str, failure: str
    ) -> None:
        """Raise PluginException with the message failure if the signature is not valid."""
        try:
            valid = verifier.verify(data, signature)
        except ValueError as e:
            raise PluginException(f"{failure}: {e}") from e
        if not valid:
            raise PluginException(failure)

    @staticmethod
    def _read_zip_entry(zip_file: zipfile.ZipFile, path: str, limit: int) -> bytes:
        """Read a file from the zip archive, if it is not larger than limit bytes."""
        try:
            info = zip_file.getinfo(path)
        except KeyError:
            raise PluginException(f"File not found in bundle: {path}") from None
        # The other formats are decompressed in chunks of any size, whatever size is asked for
        if info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            raise PluginException(
                f"{path} uses an unsupported compression method: {info.compress_type}"
            )
        limit = min(limit, sys.maxsize - 1)
        try:
            with zip_file.open(info) as file:
                # Counts the bytes, because the size that the archive states can be wrong
                data = file.read(limit + 1)
        except Exception as e:  # zipfile raises many types, not only BadZipFile
            raise PluginException(f"Cannot read {path} in bundle: {e}") from e
        if len(data) > limit:
            raise PluginException(f"{path} is larger than {limit} bytes")
        return data

    @staticmethod
    def _verify_checksum(data: bytes, expected_checksum: str) -> bool:
        """Verify SHA256 checksum."""
        actual_hash = hashlib.sha256(data).hexdigest()

        # Handle both "sha256:xxx" and raw "xxx" formats
        expected = expected_checksum
        if expected.lower().startswith("sha256:"):
            expected = expected[7:]

        return actual_hash.lower() == expected.lower()
