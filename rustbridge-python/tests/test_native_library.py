"""Tests for NativeLibrary."""

import ctypes
import ctypes.util
import sys
from pathlib import Path
from typing import Any

import pytest

from rustbridge.core.plugin_exception import PluginException
from rustbridge.native.library import NativeLibrary


class FakeFreeLibrary:
    """Records the calls that Windows' FreeLibrary would get."""

    def __init__(self) -> None:
        self.argtypes: list[Any] | None = None
        self.restype: Any = None
        self.handles: list[int] = []

    def __call__(self, handle: int) -> int:
        self.handles.append(handle)
        return 1


class TestNativeLibrary:
    """Tests for NativeLibrary."""

    @pytest.mark.parametrize("prefix", ["", "./", "../release/"])
    def test_init___relative_path_object___loads_from_current_directory(
        self,
        hello_plugin_path: Path,
        skip_if_no_plugin: None,
        monkeypatch: pytest.MonkeyPatch,
        prefix: str,
    ) -> None:
        monkeypatch.chdir(hello_plugin_path.parent)

        path = Path(f"{prefix}{hello_plugin_path.name}")

        library = NativeLibrary(path)

        # Windows removes the ".." from the path
        assert Path(library._lib._name).resolve() == hello_plugin_path.resolve()

    def test_init___path_with_nul___raises_plugin_exception(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        with pytest.raises(PluginException):
            NativeLibrary(f"{hello_plugin_path}\0.txt")

    def test_unload___on_windows___frees_library_by_pointer_sized_handle(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """A 64-bit handle would be cut to 32 bits without argtypes."""
        library = NativeLibrary(hello_plugin_path)
        free_library = FakeFreeLibrary()

        class FakeKernel32:
            def __init__(self, name: str) -> None:
                assert name == "kernel32"
                self.FreeLibrary = free_library

        monkeypatch.setattr(ctypes, "WinDLL", FakeKernel32, raising=False)
        monkeypatch.setattr(sys, "platform", "win32")

        library.unload()

        monkeypatch.undo()
        assert free_library.argtypes == [ctypes.c_void_p]
        assert free_library.handles == [library._lib._handle]

    def test_unload___not_on_windows___does_nothing(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Only Windows needs the library unloaded, to delete its file."""
        library = NativeLibrary(hello_plugin_path)
        kernel32_names: list[str] = []
        monkeypatch.setattr(ctypes, "WinDLL", kernel32_names.append, raising=False)
        monkeypatch.setattr(sys, "platform", "linux")

        library.unload()

        monkeypatch.undo()
        assert kernel32_names == []


def test_init___library_without_plugin_symbols___raises_plugin_exception() -> None:
    library = ctypes.util.find_library("c")
    if library is None:
        pytest.skip("no C library to load")

    with pytest.raises(PluginException, match="Not a rustbridge plugin library"):
        NativeLibrary(library)
