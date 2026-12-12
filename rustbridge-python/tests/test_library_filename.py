"""Tests for platform-specific library names."""

import platform

import pytest

from rustbridge.native.plugin_loader import NativePluginLoader


@pytest.mark.parametrize(
    ("system", "expected"),
    [
        ("Linux", "libtest.so"),
        ("FreeBSD", "libtest.so"),
        ("Darwin", "libtest.dylib"),
        ("Windows", "test.dll"),
    ],
)
def test_get_library_filename___supported_system___returns_its_name(
    monkeypatch: pytest.MonkeyPatch, system: str, expected: str
) -> None:
    monkeypatch.setattr(platform, "system", lambda: system)

    filename = NativePluginLoader._get_library_filename("test")

    assert filename == expected
