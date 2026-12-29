"""Bundle manifest parsing for .rbp files."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from typing import Any, TypeVar

from rustbridge.core.plugin_exception import PluginException

_T = TypeVar("_T")


def _check_type(value: Any, expected: type[_T], name: str) -> _T:
    if not isinstance(value, expected):
        raise PluginException(
            f"Invalid manifest: {name} is {type(value).__name__}, not {expected.__name__}"
        )
    return value


def _get(data: dict[str, Any], name: str, expected: type[_T]) -> _T | None:
    """Get an optional field. null is the same as no field."""
    value = data.get(name)
    return None if value is None else _check_type(value, expected, name)


def _get_objects(data: dict[str, Any], name: str) -> dict[str, dict[str, Any]]:
    """Get an optional field that contains objects by name, such as platforms."""
    objects = _get(data, name, dict) or {}
    for key, value in objects.items():
        _check_type(value, dict, f"{name}.{key}")
    return objects


@dataclass
class VariantInfo:
    """Variant-specific library information."""

    library: str
    """Path to the library file within the bundle."""

    checksum: str
    """SHA256 checksum of the library."""

    build: Any | None = None
    """Optional build metadata (profile, opt_level, features, etc.)."""

    build_info: BuildInfo | None = None
    """Variant-level build info (v1.1, overrides top-level)."""

    sbom: Sbom | None = None
    """Variant-level SBOM paths (v1.1, overrides top-level)."""

    schema_checksum: str | None = None
    """Variant-level schema checksum (v1.1, overrides top-level)."""

    schemas: dict[str, SchemaInfo] = field(default_factory=dict)
    """Variant-level schemas (v1.1, overrides top-level)."""


@dataclass
class PlatformInfo:
    """Platform-specific library information with variant support."""

    library: str
    """Path to the library file within the bundle (backward compat / default variant)."""

    checksum: str
    """SHA256 checksum of the library (backward compat / default variant)."""

    default_variant: str | None = None
    """The default variant name (usually "release")."""

    variants: dict[str, VariantInfo] = field(default_factory=dict)
    """Map of variant name to VariantInfo (v1.0+)."""

    def get_library(self, variant: str) -> str:
        """Get the effective library path for a variant."""
        if self.variants and variant in self.variants:
            return self.variants[variant].library
        return self.library

    def get_checksum(self, variant: str) -> str:
        """Get the effective checksum for a variant."""
        if self.variants and variant in self.variants:
            return self.variants[variant].checksum
        return self.checksum

    def get_default_variant(self) -> str:
        """Get the default variant name."""
        return self.default_variant if self.default_variant else "release"

    def list_variants(self) -> list[str]:
        """List available variants for this platform."""
        if not self.variants:
            return ["release"]
        return list(self.variants.keys())


@dataclass
class PluginInfo:
    """Plugin metadata information."""

    name: str
    version: str
    description: str | None = None
    authors: list[str] = field(default_factory=list)
    license: str | None = None
    repository: str | None = None


@dataclass
class SchemaInfo:
    """Schema file information."""

    path: str
    """Path to the schema file within the bundle."""

    checksum: str
    """SHA256 checksum of the schema file."""

    format: str | None = None
    """Schema format (e.g., "json-schema", "c-header")."""

    description: str | None = None
    """Schema description."""


@dataclass
class GitInfo:
    """Git repository information."""

    commit: str | None = None
    """Full commit hash (required if git section present)."""

    branch: str | None = None
    """Branch name."""

    tag: str | None = None
    """Tag name (if on a tagged commit)."""

    dirty: bool | None = None
    """Whether working directory had uncommitted changes."""


@dataclass
class BuildInfo:
    """Build metadata information."""

    built_by: str | None = None
    """Who/what built the bundle (e.g., "CI/CD", "developer")."""

    built_at: str | None = None
    """ISO 8601 timestamp."""

    host: str | None = None
    """Host triple (e.g., "x86_64-unknown-linux-gnu")."""

    compiler: str | None = None
    """Compiler version (e.g., "rustc 1.90.0")."""

    rustbridge_version: str | None = None
    """rustbridge CLI version."""

    git: GitInfo | None = None
    """Git repository info."""

    custom: dict[str, str] | None = None
    """Custom key-value metadata."""


@dataclass
class Sbom:
    """Software Bill of Materials (SBOM) paths."""

    cyclonedx: str | None = None
    """Path to CycloneDX SBOM file (e.g., "sbom/sbom.cdx.json")."""

    spdx: str | None = None
    """Path to SPDX SBOM file (e.g., "sbom/sbom.spdx.json")."""


@dataclass
class BridgeInfo:
    """Bridge libraries bundled with the plugin.

    Allows bundling bridge libraries (like the JNI bridge) alongside
    the plugin for self-contained distribution.
    """

    jni: dict[str, PlatformInfo] = field(default_factory=dict)
    """JNI bridge libraries by platform."""


@dataclass
class BundleManifest:
    """
    Bundle manifest structure.

    Parsed from manifest.json in .rbp bundle files.
    """

    bundle_version: str
    """Bundle format version."""

    plugin_name: str
    """Plugin name."""

    plugin_version: str
    """Plugin version."""

    platforms: dict[str, PlatformInfo]
    """Platform-specific libraries."""

    public_key: str | None = None
    """Ed25519 minisign public key (base64, "RW..."), present if the bundle has .minisig signatures."""

    plugin_info: PluginInfo | None = None
    """Full plugin metadata."""

    schemas: dict[str, SchemaInfo] = field(default_factory=dict)
    """Schema files in the bundle."""

    build_info: BuildInfo | None = None
    """Build metadata (v1.0+)."""

    sbom: Sbom | None = None
    """SBOM information (v1.0+)."""

    schema_checksum: str | None = None
    """Combined schema checksum for validation (v1.0+)."""

    notices: str | None = None
    """Path to license notices file in bundle (v1.0+)."""

    bridges: BridgeInfo | None = None
    """Bridge libraries bundled with the plugin (e.g., JNI bridge)."""

    slh_dsa_public_key: str | None = None
    """SLH-DSA minisign public key (base64, "U0..."), present if the bundle has .minisig2 signatures."""

    @classmethod
    def from_json(cls, json_str: str) -> BundleManifest:
        """
        Parse a BundleManifest from JSON string.

        Args:
            json_str: The JSON string.

        Returns:
            The parsed BundleManifest.

        Raises:
            PluginException: If parsing fails.
        """
        try:
            data = json.loads(json_str)
        except (ValueError, RecursionError) as e:
            raise PluginException(f"Failed to parse manifest JSON: {e}") from e

        return cls.from_dict(data)

    @staticmethod
    def _parse_build_info(parent: dict[str, Any]) -> BuildInfo | None:
        """Parse the BuildInfo of a manifest or variant."""
        data = _get(parent, "build_info", dict)
        if not data:
            return None
        git_info: GitInfo | None = None
        git_data = _get(data, "git", dict)
        if git_data:
            git_info = GitInfo(
                commit=_get(git_data, "commit", str),
                branch=_get(git_data, "branch", str),
                tag=_get(git_data, "tag", str),
                dirty=_get(git_data, "dirty", bool),
            )
        custom_data = _get(data, "custom", dict)
        custom: dict[str, str] | None = None
        if custom_data:
            custom = {str(k): str(v) for k, v in custom_data.items()}
        return BuildInfo(
            built_by=_get(data, "built_by", str),
            built_at=_get(data, "built_at", str),
            host=_get(data, "host", str),
            compiler=_get(data, "compiler", str),
            rustbridge_version=_get(data, "rustbridge_version", str),
            git=git_info,
            custom=custom,
        )

    @staticmethod
    def _parse_sbom(parent: dict[str, Any]) -> Sbom | None:
        """Parse the Sbom of a manifest or variant."""
        data = _get(parent, "sbom", dict)
        if not data:
            return None
        return Sbom(
            cyclonedx=_get(data, "cyclonedx", str),
            spdx=_get(data, "spdx", str),
        )

    @staticmethod
    def _parse_schemas(parent: dict[str, Any]) -> dict[str, SchemaInfo]:
        """Parse the schemas of a manifest or variant."""
        return {
            name: SchemaInfo(
                path=_get(schema, "path", str) or "",
                checksum=_get(schema, "checksum", str) or "",
                format=_get(schema, "format", str),
                description=_get(schema, "description", str),
            )
            for name, schema in _get_objects(parent, "schemas").items()
        }

    @classmethod
    def _parse_variant(cls, data: dict[str, Any]) -> VariantInfo:
        """Parse a VariantInfo from a dictionary, including v1.1 fields."""
        return VariantInfo(
            library=_get(data, "library", str) or "",
            checksum=_get(data, "checksum", str) or "",
            build=data.get("build"),
            build_info=cls._parse_build_info(data),
            sbom=cls._parse_sbom(data),
            schema_checksum=_get(data, "schema_checksum", str),
            schemas=cls._parse_schemas(data),
        )

    @classmethod
    def _parse_platforms(cls, parent: dict[str, Any], name: str) -> dict[str, PlatformInfo]:
        """Parse the libraries of a plugin or bridge, by platform."""
        return {
            platform: PlatformInfo(
                library=_get(data, "library", str) or "",
                checksum=_get(data, "checksum", str) or "",
                default_variant=_get(data, "default_variant", str),
                variants={
                    variant: cls._parse_variant(variant_data)
                    for variant, variant_data in _get_objects(data, "variants").items()
                },
            )
            for platform, data in _get_objects(parent, name).items()
        }

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> BundleManifest:
        """
        Create a BundleManifest from a dictionary.

        Args:
            data: The manifest data as a dictionary.

        Returns:
            The parsed BundleManifest.

        Raises:
            PluginException: If required fields are missing, or a field has the wrong type.
        """
        _check_type(data, dict, "the manifest")
        bundle_version = _get(data, "bundle_version", str)
        if not bundle_version:
            raise PluginException("Missing required field: bundle_version")
        if bundle_version not in ("1.0", "1.1"):
            raise PluginException(f"Unsupported bundle_version: {bundle_version}")

        plugin_data = _get(data, "plugin", dict) or {}
        plugin_name = _get(plugin_data, "name", str)
        plugin_version = _get(plugin_data, "version", str)

        if not plugin_name:
            raise PluginException("Missing required field: plugin.name")
        if not plugin_version:
            raise PluginException("Missing required field: plugin.version")

        bridges: BridgeInfo | None = None
        bridges_data = _get(data, "bridges", dict)
        if bridges_data:
            bridges = BridgeInfo(jni=cls._parse_platforms(bridges_data, "jni"))

        return cls(
            bundle_version=bundle_version,
            plugin_name=plugin_name,
            plugin_version=plugin_version,
            platforms=cls._parse_platforms(data, "platforms"),
            public_key=_get(data, "public_key", str),
            plugin_info=PluginInfo(
                name=plugin_name,
                version=plugin_version,
                description=_get(plugin_data, "description", str),
                authors=_get(plugin_data, "authors", list) or [],
                license=_get(plugin_data, "license", str),
                repository=_get(plugin_data, "repository", str),
            ),
            schemas=cls._parse_schemas(data),
            build_info=cls._parse_build_info(data),
            sbom=cls._parse_sbom(data),
            schema_checksum=_get(data, "schema_checksum", str),
            notices=_get(data, "notices", str),
            bridges=bridges,
            slh_dsa_public_key=_get(data, "slh_dsa_public_key", str),
        )

    def get_effective_build_info(
        self, platform: str, variant: str = "release"
    ) -> BuildInfo | None:
        """Get effective build info for a platform/variant (v1.1).

        Variant-level overrides top-level.

        Args:
            platform: Platform string (e.g., "linux-x86_64").
            variant: Variant name (e.g., "release").

        Returns:
            Effective BuildInfo, or None if neither set.
        """
        pi = self.platforms.get(platform)
        if pi and pi.variants:
            vi = pi.variants.get(variant)
            if vi and vi.build_info is not None:
                return vi.build_info
        return self.build_info

    def get_effective_schema_checksum(
        self, platform: str, variant: str = "release"
    ) -> str | None:
        """Get effective schema checksum for a platform/variant (v1.1).

        Variant-level overrides top-level.

        Args:
            platform: Platform string (e.g., "linux-x86_64").
            variant: Variant name (e.g., "release").

        Returns:
            Effective schema checksum, or None if neither set.
        """
        pi = self.platforms.get(platform)
        if pi and pi.variants:
            vi = pi.variants.get(variant)
            if vi and vi.schema_checksum is not None:
                return vi.schema_checksum
        return self.schema_checksum

    def get_effective_sbom(
        self, platform: str, variant: str = "release"
    ) -> Sbom | None:
        """Get effective SBOM for a platform/variant (v1.1).

        Variant-level overrides top-level.

        Args:
            platform: Platform string (e.g., "linux-x86_64").
            variant: Variant name (e.g., "release").

        Returns:
            Effective Sbom, or None if neither set.
        """
        pi = self.platforms.get(platform)
        if pi and pi.variants:
            vi = pi.variants.get(variant)
            if vi and vi.sbom is not None:
                return vi.sbom
        return self.sbom

    def get_effective_schemas(
        self, platform: str, variant: str = "release"
    ) -> dict[str, SchemaInfo]:
        """Get effective schemas for a platform/variant (v1.1).

        Variant-level overrides top-level.

        Args:
            platform: Platform string (e.g., "linux-x86_64").
            variant: Variant name (e.g., "release").

        Returns:
            Effective schemas dictionary.
        """
        pi = self.platforms.get(platform)
        if pi and pi.variants:
            vi = pi.variants.get(variant)
            if vi and vi.schemas:
                return vi.schemas
        return self.schemas

    def get_platform(self, platform: str) -> PlatformInfo | None:
        """
        Get platform info for a specific platform.

        Args:
            platform: Platform string (e.g., "linux-x86_64").

        Returns:
            PlatformInfo if found, None otherwise.
        """
        return self.platforms.get(platform)
