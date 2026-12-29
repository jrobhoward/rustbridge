"""Tests for platform-specific library names."""

import platform
from pathlib import Path

import pytest

from rustbridge.core.lifecycle_state import LifecycleState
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


def test_load_by_name___library_in_current_directory___loads_plugin(
    monkeypatch: pytest.MonkeyPatch, hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    monkeypatch.chdir(hello_plugin_path.parent)

    with NativePluginLoader.load_by_name("hello_plugin") as plugin:
        assert plugin.state == LifecycleState.ACTIVE


def test_load_by_name___library_in_relative_directory_of_path___loads_plugin(
    monkeypatch: pytest.MonkeyPatch, hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    monkeypatch.chdir(hello_plugin_path.parent.parent)
    monkeypatch.setenv("PATH", hello_plugin_path.parent.name)

    with NativePluginLoader.load_by_name("hello_plugin") as plugin:
        assert plugin.state == LifecycleState.ACTIVE
