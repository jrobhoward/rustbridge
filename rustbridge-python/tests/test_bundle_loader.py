"""Tests for BundleLoader."""

import hashlib
import io
import json
import os
import platform
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

import pytest

from rustbridge import BundleLoader, BundleManifest, PlatformInfo, SchemaInfo, PluginException


class TestBundleLoader:
    """Tests for BundleLoader."""

    def test_get_current_platform___linux_x86_64(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(platform, "system", lambda: "Linux")
        monkeypatch.setattr(platform, "machine", lambda: "x86_64")

        result = BundleLoader.get_current_platform()

        assert result == "linux-x86_64"

    def test_get_current_platform___darwin_aarch64(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(platform, "system", lambda: "Darwin")
        monkeypatch.setattr(platform, "machine", lambda: "arm64")

        result = BundleLoader.get_current_platform()

        assert result == "darwin-aarch64"

    def test_get_current_platform___windows_x86_64(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(platform, "system", lambda: "Windows")
        monkeypatch.setattr(platform, "machine", lambda: "AMD64")

        result = BundleLoader.get_current_platform()

        assert result == "windows-x86_64"

    def test_load___file_not_found___raises_file_not_found(self) -> None:
        loader = BundleLoader(verify_signatures=False)

        with pytest.raises(FileNotFoundError):
            loader.load("/nonexistent/path/bundle.rbp")

    def test_load_variant_with_config___file_not_found___raises_file_not_found(self) -> None:
        from rustbridge.core.plugin_config import PluginConfig

        loader = BundleLoader(verify_signatures=False)

        with pytest.raises(FileNotFoundError):
            loader.load_variant_with_config(
                "/nonexistent/path/bundle.rbp", "debug", PluginConfig.defaults()
            )


class TestBundleManifest:
    """Tests for BundleManifest parsing."""

    def test_from_json___valid_manifest___parses_correctly(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {
                "name": "test-plugin",
                "version": "1.0.0",
                "description": "A test plugin",
            },
            "platforms": {
                "linux-x86_64": {
                    "library": "lib/linux-x86_64/libtest.so",
                    "checksum": "sha256:abc123",
                }
            },
            "public_key": "RWS...",
        })

        manifest = BundleManifest.from_json(manifest_json)

        assert manifest.bundle_version == "1.0"
        assert manifest.plugin_name == "test-plugin"
        assert manifest.plugin_version == "1.0.0"
        assert manifest.public_key == "RWS..."
        assert "linux-x86_64" in manifest.platforms
        assert manifest.platforms["linux-x86_64"].library == "lib/linux-x86_64/libtest.so"

    def test_from_json___missing_bundle_version___raises_exception(self) -> None:
        manifest_json = json.dumps({
            "plugin": {"name": "test", "version": "1.0.0"},
            "platforms": {},
        })

        with pytest.raises(PluginException, match="bundle_version"):
            BundleManifest.from_json(manifest_json)

    def test_from_json___missing_plugin_name___raises_exception(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {"version": "1.0.0"},
            "platforms": {},
        })

        with pytest.raises(PluginException, match="plugin.name"):
            BundleManifest.from_json(manifest_json)

    def test_from_json___missing_plugin_version___raises_exception(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {"name": "test"},
            "platforms": {},
        })

        with pytest.raises(PluginException, match="plugin.version"):
            BundleManifest.from_json(manifest_json)

    def test_from_json___invalid_json___raises_exception(self) -> None:
        with pytest.raises(PluginException, match="Failed to parse"):
            BundleManifest.from_json("not valid json")

    def test_get_platform___existing___returns_platform_info(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {"name": "test", "version": "1.0.0"},
            "platforms": {
                "linux-x86_64": {
                    "library": "lib/linux-x86_64/libtest.so",
                    "checksum": "sha256:abc123",
                }
            },
        })

        manifest = BundleManifest.from_json(manifest_json)
        platform_info = manifest.get_platform("linux-x86_64")

        assert platform_info is not None
        assert platform_info.library == "lib/linux-x86_64/libtest.so"
        assert platform_info.checksum == "sha256:abc123"

    def test_get_platform___non_existing___returns_none(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {"name": "test", "version": "1.0.0"},
            "platforms": {},
        })

        manifest = BundleManifest.from_json(manifest_json)

        assert manifest.get_platform("linux-x86_64") is None

    def test_from_json___with_schemas___parses_schemas(self) -> None:
        manifest_json = json.dumps({
            "bundle_version": "1.0",
            "plugin": {"name": "test", "version": "1.0.0"},
            "platforms": {},
            "schemas": {
                "messages.h": {
                    "path": "schemas/messages.h",
                    "checksum": "sha256:abc123",
                    "format": "c-header",
                    "description": "C header for binary messages",
                },
                "api.json": {
                    "path": "schemas/api.json",
                    "checksum": "sha256:def456",
                    "format": "json-schema",
                },
            },
        })

        manifest = BundleManifest.from_json(manifest_json)

        assert len(manifest.schemas) == 2
        assert "messages.h" in manifest.schemas
        assert manifest.schemas["messages.h"].path == "schemas/messages.h"
        assert manifest.schemas["messages.h"].format == "c-header"
        assert manifest.schemas["api.json"].checksum == "sha256:def456"


def _create_test_bundle_with_schemas(
    schemas: dict[str, str],
    path: str | None = None,
) -> tuple[bytes, dict[str, str]]:
    """
    Create a test bundle ZIP with the given schemas.

    Args:
        schemas: Dictionary mapping schema name to schema content.
        path: Where to store a single schema in the bundle, instead of under its name.

    Returns:
        Tuple of (zip_bytes, checksums) where checksums maps schema name to its SHA256.
    """
    buffer = io.BytesIO()
    checksums: dict[str, str] = {}

    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as zf:
        # Calculate checksums and add schema files
        schema_manifest: dict[str, dict[str, str]] = {}
        for name, content in schemas.items():
            content_bytes = content.encode("utf-8")
            checksum = hashlib.sha256(content_bytes).hexdigest()
            checksums[name] = checksum
            archive_path = path or f"schemas/{name}"
            zf.writestr(archive_path, content_bytes)
            schema_manifest[name] = {
                "path": archive_path,
                "checksum": f"sha256:{checksum}",
                "format": "text",
            }

        # Create manifest
        manifest = {
            "bundle_version": "1.0",
            "plugin": {"name": "test-plugin", "version": "1.0.0"},
            "platforms": {},
            "schemas": schema_manifest,
        }
        zf.writestr("manifest.json", json.dumps(manifest))

    return buffer.getvalue(), checksums


# The schema names shared by every loader that extracts schemas
SHARED_SCHEMA_NAMES = json.loads(
    (Path(__file__).parents[2] / "crates/rustbridge-bundle/testdata/schema_names.json").read_text("utf-8")
)


class TestBundleLoaderSchemas:
    """Tests for BundleLoader schema extraction."""

    @pytest.mark.parametrize("case", SHARED_SCHEMA_NAMES, ids=lambda case: case["name"])
    def test_extract_schema___shared_schema_name___stays_in_output_dir(
        self, case: dict, tmp_path: Path
    ) -> None:
        schema_name = case["schema"]
        output_dir = tmp_path / "a" / "b" / "schemas"
        bundle_path = tmp_path / "test.rbp"
        bundle_bytes, _ = _create_test_bundle_with_schemas(
            {schema_name: "schema content"}, path="schemas/schema.txt"
        )
        bundle_path.write_bytes(bundle_bytes)
        loader = BundleLoader(verify_signatures=False)

        if case["valid"]:
            schema_path = loader.extract_schema(bundle_path, schema_name, output_dir)

            assert schema_path == output_dir / schema_name
            assert schema_path.read_text() == "schema content"
        else:
            with pytest.raises(PluginException):
                loader.extract_schema(bundle_path, schema_name, output_dir)

            assert [p for p in tmp_path.rglob("*") if p.is_file()] == [bundle_path]

    def test_get_schemas___bundle_with_schemas___returns_schema_dict(self) -> None:
        schemas = {
            "messages.h": "// Test header\nstruct TestMessage {};",
            "api.json": '{"type": "object"}',
        }
        bundle_bytes, _ = _create_test_bundle_with_schemas(schemas)

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            result = loader.get_schemas(bundle_path)

            assert len(result) == 2
            assert "messages.h" in result
            assert "api.json" in result
            assert result["messages.h"].path == "schemas/messages.h"
        finally:
            bundle_path.unlink()

    def test_get_schemas___bundle_without_schemas___returns_empty_dict(self) -> None:
        bundle_bytes, _ = _create_test_bundle_with_schemas({})

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            result = loader.get_schemas(bundle_path)

            assert result == {}
        finally:
            bundle_path.unlink()

    def test_read_schema___existing_schema___returns_content(self) -> None:
        schema_content = "// Test C header\nstruct Message { int32_t id; };"
        schemas = {"messages.h": schema_content}
        bundle_bytes, _ = _create_test_bundle_with_schemas(schemas)

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            result = loader.read_schema(bundle_path, "messages.h")

            assert result == schema_content
        finally:
            bundle_path.unlink()

    def test_read_schema___nonexistent_schema___raises_exception(self) -> None:
        bundle_bytes, _ = _create_test_bundle_with_schemas({})

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException, match="Schema not found"):
                loader.read_schema(bundle_path, "nonexistent.h")
        finally:
            bundle_path.unlink()

    def test_extract_schema___existing_schema___extracts_to_file(self) -> None:
        schema_content = '{"$schema": "http://json-schema.org/draft-07/schema#"}'
        schemas = {"api.json": schema_content}
        bundle_bytes, _ = _create_test_bundle_with_schemas(schemas)

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with tempfile.TemporaryDirectory() as dest_dir:
                new_dir = Path(dest_dir) / "schemas"
                result_path = loader.extract_schema(bundle_path, "api.json", new_dir)

                assert result_path.exists()
                assert result_path.name == "api.json"
                assert result_path.read_text() == schema_content
        finally:
            bundle_path.unlink()

    def test_extract_schema___nonexistent_schema___raises_exception(self) -> None:
        bundle_bytes, _ = _create_test_bundle_with_schemas({})

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(bundle_bytes)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with tempfile.TemporaryDirectory() as dest_dir:
                with pytest.raises(PluginException, match="Schema not found"):
                    loader.extract_schema(bundle_path, "nonexistent.h", dest_dir)
        finally:
            bundle_path.unlink()

    def test_extract_schema___corrupted_checksum___raises_exception(self) -> None:
        schema_content = "test content"
        schemas = {"test.txt": schema_content}
        bundle_bytes, _ = _create_test_bundle_with_schemas(schemas)

        # Corrupt the bundle by modifying the schema content but keeping old checksum
        buffer = io.BytesIO(bundle_bytes)
        with zipfile.ZipFile(buffer, "a") as zf:
            # Overwrite with different content
            zf.writestr("schemas/test.txt", "corrupted content")

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(buffer.getvalue())
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException, match="Checksum verification failed"):
                loader.read_schema(bundle_path, "test.txt")
        finally:
            bundle_path.unlink()


class TestBundleLoaderEdgeCases:
    """Tests for BundleLoader error handling with corrupted or malformed bundles."""

    def test_load___corrupted_zip___raises_exception(self) -> None:
        """Test that a corrupted ZIP file raises an appropriate exception."""
        # Create a file with invalid ZIP content
        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(b"This is not a valid ZIP file")
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___truncated_zip___raises_exception(self) -> None:
        """Test that a truncated ZIP file raises an appropriate exception."""
        # Create a valid bundle then truncate it
        bundle_bytes, _ = _create_test_bundle_with_schemas({"test.txt": "content"})

        # Truncate to half the size
        truncated = bundle_bytes[: len(bundle_bytes) // 2]

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(truncated)
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___empty_file___raises_exception(self) -> None:
        """Test that an empty file raises an appropriate exception."""
        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            # Write nothing - empty file
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___zip_without_manifest___raises_exception(self) -> None:
        """Test that a ZIP without manifest.json raises an appropriate exception."""
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as zf:
            # Add some content but no manifest
            zf.writestr("some_file.txt", "content")

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(buffer.getvalue())
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException, match="manifest"):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___zip_with_empty_manifest___raises_exception(self) -> None:
        """Test that a ZIP with empty manifest.json raises an appropriate exception."""
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("manifest.json", "")

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(buffer.getvalue())
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___zip_with_invalid_json_manifest___raises_exception(self) -> None:
        """Test that a ZIP with malformed JSON manifest raises an appropriate exception."""
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("manifest.json", "{ not valid json }")

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(buffer.getvalue())
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException, match="Failed to parse"):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()

    def test_load___zip_with_incomplete_manifest___raises_exception(self) -> None:
        """Test that a ZIP with incomplete manifest raises an appropriate exception."""
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as zf:
            # Missing required fields
            manifest = {"bundle_version": "1.0"}
            zf.writestr("manifest.json", json.dumps(manifest))

        with tempfile.NamedTemporaryFile(suffix=".rbp", delete=False) as f:
            f.write(buffer.getvalue())
            bundle_path = Path(f.name)

        try:
            loader = BundleLoader(verify_signatures=False)

            with pytest.raises(PluginException):
                loader.load(bundle_path)
        finally:
            bundle_path.unlink()


# A signed bundle shared by every loader's tests
SIGNED_BUNDLE = Path(__file__).parents[2] / "crates/rustbridge-bundle/testdata/signed.rbp"
SIGNED_BUNDLE_KEY = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn"
OTHER_KEY = "RWRX0dXiesomR/SPv8ukThZBrY9f8LrZd0XFz/H5E9jtSR0G9/sRXPu0"
# Signed with SLH-DSA only
SLH_DSA_BUNDLE = SIGNED_BUNDLE.with_name("signed-slh-dsa.rbp")
SLH_DSA_KEY = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj"
OTHER_SLH_DSA_KEY = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftk"


def _copy_replacing(source: Path, directory: Path, name: str, contents: bytes) -> Path:
    """Copy a bundle into directory, replacing one file in it."""
    copy = directory / f"copy-{source.name}"
    with zipfile.ZipFile(source) as original, zipfile.ZipFile(copy, "w") as replaced:
        for item in original.infolist():
            replaced.writestr(item.filename, contents if item.filename == name else original.read(item))
    return copy


class TestBundleLoaderSignatures:
    """Tests for the key that signatures are verified with."""

    def test_extract_library___no_trusted_key___raises_plugin_exception(self, tmp_path: Path) -> None:
        loader = BundleLoader()

        with pytest.raises(PluginException, match="trusted_public_key"):
            loader.extract_library(SIGNED_BUNDLE, tmp_path)

    # The signed bundle also has a file and manifest fields that this version does not know
    def test_extract_library___trusted_key___succeeds(self, tmp_path: Path) -> None:
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        library = loader.extract_library(SIGNED_BUNDLE, tmp_path)

        assert library.exists()

    def test_extract_library___other_trusted_key___raises_plugin_exception(
        self, tmp_path: Path
    ) -> None:
        loader = BundleLoader(trusted_public_key=OTHER_KEY, embedded_key_integrity_only=True)

        with pytest.raises(PluginException, match="verification failed"):
            loader.extract_library(SIGNED_BUNDLE, tmp_path)

    def test_extract_library___embedded_key_integrity_only___succeeds(self, tmp_path: Path) -> None:
        loader = BundleLoader(embedded_key_integrity_only=True)

        library = loader.extract_library(SIGNED_BUNDLE, tmp_path)

        assert library.exists()

    def test_extract_library_to_temp___program_exits___deletes_directory(self) -> None:
        program = (
            "from rustbridge import BundleLoader\n"
            "loader = BundleLoader(verify_signatures=False)\n"
            f"library = loader.extract_library_to_temp({str(SIGNED_BUNDLE)!r})\n"
            "assert library.exists()\n"
            "print(library)"
        )

        result = subprocess.run(
            [sys.executable, "-c", program], capture_output=True, text=True, check=True
        )

        assert not Path(result.stdout.strip()).parent.exists()

    def test_get_manifest___other_trusted_key___raises_plugin_exception(self) -> None:
        loader = BundleLoader(trusted_public_key=OTHER_KEY)

        with pytest.raises(PluginException, match="verification failed"):
            loader.get_manifest(SIGNED_BUNDLE)

    def test_get_manifest___bundle_changes_after_parsing___checks_parsed_manifest(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        bundle = tmp_path / "test.rbp"
        bundle.write_bytes(SIGNED_BUNDLE.with_name("signed-swapped.rbp").read_bytes())
        names = []
        from_json = BundleManifest.from_json

        def parse_and_change_bundle(data: str) -> BundleManifest:
            manifest = from_json(data)
            names.append(manifest.plugin_name)
            bundle.write_bytes(SIGNED_BUNDLE.read_bytes())
            return manifest

        monkeypatch.setattr(BundleManifest, "from_json", parse_and_change_bundle)
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        # Without a buffer, which would hide a second read of a manifest this small
        with bundle.open("rb", buffering=0) as file:
            zip_file = zipfile.ZipFile(file)
            monkeypatch.setattr(zipfile, "ZipFile", lambda *args, **kwargs: zip_file)
            with pytest.raises(PluginException, match="Manifest signature verification failed"):
                loader.get_manifest(bundle)

        assert names == ["other-name!"]

    def test_get_manifest___trusted_key___succeeds(self) -> None:
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        manifest = loader.get_manifest(SIGNED_BUNDLE)

        assert manifest.platforms

    def test_read_schema___other_trusted_key___raises_plugin_exception(self) -> None:
        loader = BundleLoader(trusted_public_key=OTHER_KEY)

        with pytest.raises(PluginException, match="verification failed"):
            loader.read_schema(SIGNED_BUNDLE, "messages.json")

    def test_extract_schema___other_trusted_key___raises_plugin_exception(
        self, tmp_path: Path
    ) -> None:
        loader = BundleLoader(trusted_public_key=OTHER_KEY)

        with pytest.raises(PluginException, match="verification failed"):
            loader.extract_schema(SIGNED_BUNDLE, "messages.json", tmp_path)


class TestBundleLoaderSlhDsaSignatures:
    """Tests for bundles signed with SLH-DSA, alone or with Ed25519."""

    @pytest.mark.parametrize("bundle", [SIGNED_BUNDLE, SLH_DSA_BUNDLE], ids=lambda path: path.name)
    def test_extract_library___slh_dsa_trusted_key___succeeds(self, bundle: Path, tmp_path: Path) -> None:
        loader = BundleLoader(trusted_public_key=SLH_DSA_KEY)

        library = loader.extract_library(bundle, tmp_path)

        assert library.exists()

    def test_get_manifest___other_slh_dsa_trusted_key___raises_plugin_exception(self) -> None:
        loader = BundleLoader(trusted_public_key=OTHER_SLH_DSA_KEY)

        with pytest.raises(PluginException, match="verification failed"):
            loader.get_manifest(SIGNED_BUNDLE)

    def test_get_manifest___slh_dsa_only_bundle_with_ed25519_key___raises_plugin_exception(self) -> None:
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        with pytest.raises(PluginException, match="manifest.json.minisig not found"):
            loader.get_manifest(SLH_DSA_BUNDLE)

    def test_extract_library___ed25519_key___ignores_bad_slh_dsa_signature(self, tmp_path: Path) -> None:
        bundle = _copy_replacing(SIGNED_BUNDLE, tmp_path, "lib/libtest.so.minisig2", b"bad")
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        library = loader.extract_library(bundle, tmp_path)

        assert library.exists()

    def test_extract_library___slh_dsa_key_with_bad_slh_dsa_signature___raises(self, tmp_path: Path) -> None:
        bundle = _copy_replacing(SIGNED_BUNDLE, tmp_path, "lib/libtest.so.minisig2", b"bad")
        loader = BundleLoader(trusted_public_key=SLH_DSA_KEY)

        with pytest.raises(PluginException):
            loader.extract_library(bundle, tmp_path)

    @pytest.mark.parametrize(
        ("bundle", "broken", "succeeds"),
        [
            (SIGNED_BUNDLE, None, True),
            (SLH_DSA_BUNDLE, None, True),
            (SIGNED_BUNDLE, "lib/libtest.so.minisig", False),
            (SIGNED_BUNDLE, "lib/libtest.so.minisig2", False),
        ],
    )
    def test_extract_library___embedded_keys___checks_every_algorithm(
        self, bundle: Path, broken: str | None, succeeds: bool, tmp_path: Path
    ) -> None:
        if broken:
            bundle = _copy_replacing(bundle, tmp_path, broken, b"bad")
        loader = BundleLoader(embedded_key_integrity_only=True)

        try:
            loader.extract_library(bundle, tmp_path / "out")
            result = True
        except PluginException:
            result = False

        assert result is succeeds

    def test_get_manifest___slh_dsa_only_bundle___has_slh_dsa_key_only(self) -> None:
        loader = BundleLoader(trusted_public_key=SLH_DSA_KEY)

        manifest = loader.get_manifest(SLH_DSA_BUNDLE)

        assert manifest.public_key is None
        assert manifest.slh_dsa_public_key == SLH_DSA_KEY


class TestBundleLoaderSizeLimits:
    """Tests for the limits on the size of the files in a bundle, once decompressed."""

    @staticmethod
    def _read(name: str) -> bytes:
        with zipfile.ZipFile(SIGNED_BUNDLE) as bundle:
            return bundle.read(name)

    def test_get_manifest___manifest_at_size_limit___succeeds(self, tmp_path: Path) -> None:
        manifest = self._read("manifest.json").ljust(16 * 1024 * 1024)
        bundle = _copy_replacing(SIGNED_BUNDLE, tmp_path, "manifest.json", manifest)

        result = BundleLoader(verify_signatures=False).get_manifest(bundle)

        assert result.platforms

    def test_get_manifest___manifest_over_size_limit___raises_exception(self, tmp_path: Path) -> None:
        manifest = self._read("manifest.json").ljust(16 * 1024 * 1024 + 1)
        bundle = _copy_replacing(SIGNED_BUNDLE, tmp_path, "manifest.json", manifest)
        loader = BundleLoader(verify_signatures=False)

        with pytest.raises(PluginException, match="manifest.json is larger than 16777216 bytes"):
            loader.get_manifest(bundle)

    @pytest.mark.parametrize("file", ["manifest.json.minisig", "lib/libtest.so.minisig"])
    def test_extract_library___signature_over_size_limit___raises_exception(
        self, file: str, tmp_path: Path
    ) -> None:
        bundle = _copy_replacing(SIGNED_BUNDLE, tmp_path, file, b" " * (1024 * 1024 + 1))
        loader = BundleLoader(trusted_public_key=SIGNED_BUNDLE_KEY)

        with pytest.raises(PluginException, match=f"{file} is larger than 1048576 bytes"):
            loader.extract_library(bundle, tmp_path)

    def test_max_file_size___library_at_limit___is_extracted(self, tmp_path: Path) -> None:
        contents = self._read("lib/libtest.so")
        loader = BundleLoader(verify_signatures=False, max_file_size=len(contents))

        library = loader.extract_library(SIGNED_BUNDLE, tmp_path)

        assert library.read_bytes() == contents

    def test_max_file_size___library_over_limit___writes_nothing(self, tmp_path: Path) -> None:
        size = len(self._read("lib/libtest.so"))
        loader = BundleLoader(verify_signatures=False, max_file_size=size - 1)

        with pytest.raises(PluginException, match="is larger than"):
            loader.extract_library(SIGNED_BUNDLE, tmp_path)

        assert list(tmp_path.iterdir()) == []

    def test_max_file_size___larger_than_sys_maxsize___reads_files(self, tmp_path: Path) -> None:
        loader = BundleLoader(verify_signatures=False, max_file_size=2**64)

        library = loader.extract_library(SIGNED_BUNDLE, tmp_path)

        assert library.exists()

    def test_max_file_size___zero___raises_value_error(self) -> None:
        with pytest.raises(ValueError, match="max_file_size"):
            BundleLoader(verify_signatures=False, max_file_size=0)

    # zipfile decompresses these in chunks of any size, so no limit would hold
    @pytest.mark.parametrize("compression", [zipfile.ZIP_BZIP2, zipfile.ZIP_LZMA])
    def test_get_manifest___other_compression___raises_exception(
        self, compression: int, tmp_path: Path
    ) -> None:
        bundle = tmp_path / "test.rbp"
        with zipfile.ZipFile(bundle, "w", compression) as zf:
            zf.writestr("manifest.json", self._read("manifest.json"))
        loader = BundleLoader(verify_signatures=False)

        with pytest.raises(PluginException, match="compression"):
            loader.get_manifest(bundle)


MALFORMED_BUNDLES = json.loads(SIGNED_BUNDLE.with_name("malformed_bundles.json").read_text("utf-8"))


@pytest.mark.parametrize("case", MALFORMED_BUNDLES, ids=[case["name"] for case in MALFORMED_BUNDLES])
def test_malformed_bundles___shared_cases___have_expected_result(
    case: dict[str, str], tmp_path: Path
) -> None:
    bundle = tmp_path / "test.rbp"
    bundle.write_bytes(bytes.fromhex(case["bundle"]))
    loader = BundleLoader(
        verify_signatures=case["check"] != "none",
        trusted_public_key=SIGNED_BUNDLE_KEY if case["check"] == "trusted" else None,
        embedded_key_integrity_only=case["check"] == "embedded",
    )
    actions = {
        "library": [
            lambda: loader.extract_library(bundle, tmp_path / "out"),
            lambda: loader.extract_library_to_temp(bundle),
        ],
        "schema": [
            lambda: loader.read_schema(bundle, "messages.json"),
            lambda: loader.extract_schema(bundle, "messages.json", tmp_path / "out"),
        ],
        "bridge": [
            lambda: loader.extract_jni_bridge(bundle, tmp_path / "out"),
            lambda: loader.extract_jni_bridge_to_temp(bundle),
        ],
    }[case["uses"]]

    # Any other exception is not documented, and fails the test
    for action in actions:
        try:
            action()
            result = "loads"
        except PluginException:
            result = "fails"

        assert case["result"] in (result, "either")
    for action in (loader.list_files, loader.has_jni_bridge, loader.get_schemas, loader.list_variants):
        try:
            action(bundle)
        except PluginException:
            assert case["result"] != "loads"


class TestBundleLoaderExistingFile:
    """Tests for extracting to a path that is in use."""

    @pytest.fixture
    def bundle(self, tmp_path: Path) -> Path:
        """A bundle that has a library and a JNI bridge for every platform."""
        case = next(case for case in MALFORMED_BUNDLES if case["name"] == "valid, bridge")
        bundle = tmp_path / "test.rbp"
        bundle.write_bytes(bytes.fromhex(case["bundle"]))
        return bundle

    @pytest.mark.parametrize("method", ["extract_library", "extract_jni_bridge"])
    def test_extract___existing_file___raises_and_keeps_file(
        self, bundle: Path, tmp_path: Path, method: str
    ) -> None:
        loader = BundleLoader(verify_signatures=False)
        existing = tmp_path / "libtest.so"
        existing.write_text("existing")

        with pytest.raises(FileExistsError, match="already exists at target path"):
            getattr(loader, method)(bundle, tmp_path)

        assert existing.read_text() == "existing"

    @pytest.mark.skipif(os.name == "nt", reason="creating a symbolic link needs a privilege")
    @pytest.mark.parametrize("method", ["extract_library", "extract_jni_bridge"])
    def test_extract___dangling_symbolic_link___raises_and_does_not_follow_it(
        self, bundle: Path, tmp_path: Path, method: str
    ) -> None:
        loader = BundleLoader(verify_signatures=False)
        target = tmp_path / "target"
        (tmp_path / "libtest.so").symlink_to(target)

        with pytest.raises(FileExistsError, match="already exists at target path"):
            getattr(loader, method)(bundle, tmp_path)

        assert not target.exists()
