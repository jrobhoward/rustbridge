"""Tests for resource leak detection in plugin lifecycle.

Verifies that plugins and their native resources are properly cleaned up
and not leaked even under stress conditions.

Reference: Java ResourceLeakTest.java
"""

import contextlib
import gc
import shutil
import threading
import time
import weakref
from collections.abc import Callable
from ctypes import Structure, c_uint8
from pathlib import Path
from typing import Any

import pytest

from rustbridge import LifecycleState, NativePluginLoader, PluginException
from rustbridge.native import native_plugin
from rustbridge.native.native_plugin import NativePlugin

CLOSED_FROM_WORKER_CALLBACK_SCRIPT = """
import sys
import threading

from rustbridge import NativePluginLoader, PluginConfig
from rustbridge.native import native_plugin

native_plugin._UNLOADS_LIBRARY = True
stopped = []
closed = threading.Event()
holder = []
messages = []


def on_log(level, target, message):
    messages.append(message)
    if "Logged later from a worker thread" in message and not closed.is_set():
        stopped.append(holder[0].shutdown())
        closed.set()


plugin = NativePluginLoader.load_with_config(
    sys.argv[1], PluginConfig.defaults(), log_callback=on_log
)
holder.append(plugin)
unloads = []
unload = plugin._library.unload
plugin._library.unload = lambda: (unloads.append(None), unload())

plugin.call("test.log_later", '{"duration_ms": 20}')

assert closed.wait(10), "the log callback did not run"
assert stopped == [False], stopped
assert unloads == [], unloads
assert "HelloPlugin stopped" not in messages

assert plugin.shutdown() is True
assert "HelloPlugin stopped" in messages, messages
assert unloads == [None], unloads
assert plugin.shutdown() is True
"""


class _Probe(Structure):
    _fields_ = [("value", c_uint8 * 8)]


FAILING_CALLS: dict[str, Callable[[NativePlugin], object]] = {
    "call": lambda plugin: plugin.call("nonexistent_type", "{}"),
    "call_raw": lambda plugin: plugin.call_raw(999, _Probe(), _Probe),
    "call_raw_bytes": lambda plugin: plugin.call_raw_bytes(999, bytes(8)),
}


class TestResourceLeak:
    """Test for resource leak detection in plugin lifecycle."""

    @pytest.mark.parametrize("kind", list(FAILING_CALLS))
    def test_failed_call___active_calls_back_to_zero(
        self,
        hello_plugin_path: Path,
        skip_if_no_plugin: None,
        monkeypatch: pytest.MonkeyPatch,
        kind: str,
    ) -> None:
        monkeypatch.setattr(native_plugin, "_UNLOADS_LIBRARY", True)
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            with pytest.raises(PluginException):
                FAILING_CALLS[kind](plugin)

            assert plugin._active_calls == 0

    def test_plugin_resources___released_on_close(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Plugin resources are released on close."""
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            # Verify plugin is active
            assert plugin.state == LifecycleState.ACTIVE

            # Use the plugin
            response = plugin.call("echo", '{"message": "test"}')
            assert "test" in response

    def test_library_file___after_close___can_be_deleted(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, tmp_path: Path
    ) -> None:
        """The library is unloaded on close, so Windows lets its file be deleted."""
        library = tmp_path / hello_plugin_path.name
        shutil.copyfile(hello_plugin_path, library)
        with NativePluginLoader.load(str(library)) as plugin:
            plugin.call("echo", '{"message": "test"}')

        library.unlink()

        assert not library.exists()

    def test_library___closed_during_call___unloaded_after_call_finishes(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """A call on another thread is still running code in the library."""
        monkeypatch.setattr(native_plugin, "_UNLOADS_LIBRARY", True)
        plugin = NativePluginLoader.load(str(hello_plugin_path))
        library = plugin._library
        events: list[str] = []
        free_buffer, unload = library.plugin_free_buffer, library.unload
        library.plugin_free_buffer = lambda buffer: (events.append("freed"), free_buffer(buffer))
        library.unload = lambda: (events.append("unloaded"), unload())

        def slow_call() -> None:
            with contextlib.suppress(PluginException):
                plugin.call("test.sleep", '{"duration_ms": 300}')

        caller = threading.Thread(target=slow_call)
        caller.start()
        time.sleep(0.1)

        plugin.close()
        caller.join()

        assert events == ["freed", "unloaded"]

    def test_library___closed_where_not_unloaded___stays_loaded(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Only Windows unloads, so that calls elsewhere need not be counted."""
        monkeypatch.setattr(native_plugin, "_UNLOADS_LIBRARY", False)
        plugin = NativePluginLoader.load(str(hello_plugin_path))
        unloads: list[None] = []
        unload = plugin._library.unload
        plugin._library.unload = lambda: (unloads.append(None), unload())

        plugin.close()

        assert unloads == []

    def test_library___closed_from_log_callback_on_plugin_thread___stays_loaded_until_closed_again(
        self, hello_plugin_path: Path, skip_if_no_plugin: None, run_child: Callable[..., Any]
    ) -> None:
        """The plugin refuses to stop on its own thread; a later shutdown stops and unloads it."""
        result = run_child(CLOSED_FROM_WORKER_CALLBACK_SCRIPT, str(hello_plugin_path))

        assert result.returncode == 0, result.stderr

    def test_sequential_load_close___cycles_dont_leak_resources(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Sequential load/close cycles don't leak resources."""
        for i in range(100):
            with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
                assert plugin.state == LifecycleState.ACTIVE

                # Call the plugin
                plugin.call("echo", f'{{"message": "cycle {i}"}}')

    def test_plugin_objects___gc_eligible_after_close(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Plugin objects are collected after close, once nothing refers to them."""

        def create_and_use_plugin() -> weakref.ref[NativePlugin]:
            with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
                plugin.call("echo", '{"message": "test"}')
                return weakref.ref(plugin)

        plugin_ref = create_and_use_plugin()
        gc.collect()

        assert plugin_ref() is None

    def test_multiple_plugins___close_cleanly(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Multiple plugins close cleanly."""
        # Create and close 20 plugins
        for i in range(20):
            with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
                assert plugin.state == LifecycleState.ACTIVE
                # Use plugin
                plugin.call("echo", f'{{"message": "test {i}"}}')

    def test_plugin_state___correct_after_use_and_close(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Plugin state is correct after use and close."""
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            assert plugin.state == LifecycleState.ACTIVE

            # Make a valid call
            plugin.call("echo", '{"message": "test"}')

            # Still active
            assert plugin.state == LifecycleState.ACTIVE

    def test_large_payload___cycles_dont_leak_memory(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Large payload cycles don't leak memory."""
        # Create a large payload
        large_message = "x" * 10000
        large_payload = f'{{"message": "{large_message}"}}'

        for cycle in range(50):
            with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
                # Send large payload
                plugin.call("echo", large_payload)

    def test_plugin_resources___survive_concurrent_access_before_close(
        self, hello_plugin_path: Path, skip_if_no_plugin: None
    ) -> None:
        """Plugin resources survive concurrent access before close."""
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            # Multiple threads access the plugin
            thread_count = 10
            exceptions: list[Exception] = []
            lock = threading.Lock()

            def thread_work(thread_id: int) -> None:
                try:
                    for j in range(10):
                        response = plugin.call(
                            "echo", f'{{"message": "thread {thread_id} call {j}"}}'
                        )
                        assert response is not None
                except Exception as e:
                    with lock:
                        exceptions.append(e)

            threads = []
            for i in range(thread_count):
                t = threading.Thread(target=thread_work, args=(i,))
                threads.append(t)
                t.start()

            # Wait for all threads
            for t in threads:
                t.join(timeout=10)

            # Check no exceptions occurred
            assert len(exceptions) == 0, f"Threads had exceptions: {exceptions}"
