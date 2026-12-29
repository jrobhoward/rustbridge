"""Tests for the lifetime of log callbacks and plugins, and for errors raised while loading.

The child-process tests end an interpreter while a plugin is still running, which is the case
that aborted it before the fix.
"""

import ctypes.util
import os
import threading
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from rustbridge import LifecycleState, LogLevel, NativePluginLoader, PluginConfig, PluginException
from rustbridge.core.bundle_loader import _remove_temp_dir
from rustbridge.native import native_plugin
from rustbridge.native.library import NativeLibrary

REFUSED_THEN_COLLECTED_SCRIPT = """
import gc
import sys
import time

from rustbridge import NativePluginLoader, PluginConfig

library = sys.argv[1]
refused = []
received = []
holder = []


def on_log(level, target, message):
    received.append(message)
    if "Logged later from a worker thread" in message and not refused:
        refused.append(holder[0].shutdown())


plugin = NativePluginLoader.load_with_config(library, PluginConfig.defaults(), log_callback=on_log)
holder.append(plugin)
plugin.call("test.log_later", '{"duration_ms": 400}')
plugin.call("test.log_later", '{"duration_ms": 10}')
deadline = time.monotonic() + 10
while not refused and time.monotonic() < deadline:
    time.sleep(0.01)
assert refused == [False], refused

holder.clear()
del plugin
gc.collect()

other = NativePluginLoader.load(library)
deadline = time.monotonic() + 10
while received.count("Logged later from a worker thread") < 2 and time.monotonic() < deadline:
    time.sleep(0.01)
assert received.count("Logged later from a worker thread") == 2, received
assert "still running" in other.call("echo", '{"message": "still running"}')
"""

INTERPRETER_EXIT_SCRIPT = """
import random
import sys
import time

from rustbridge import NativePluginLoader, PluginConfig

plugin = NativePluginLoader.load_with_config(
    sys.argv[1], PluginConfig.defaults(), log_callback=lambda level, target, message: None
)
for i in range(150):
    plugin.call("test.log_later", '{"duration_ms": %d}' % random.randint(0, 300))
    time.sleep(random.random() * 0.01)
"""


def test_plugin___shutdown_refused_then_collected___later_logs_do_not_crash(
    hello_plugin_path: Path, skip_if_no_plugin: None, run_child: Callable[..., Any]
) -> None:
    result = run_child(REFUSED_THEN_COLLECTED_SCRIPT, str(hello_plugin_path))

    assert result.returncode == 0, result.stderr


def test_interpreter_exit___plugin_open_while_workers_log___exits_cleanly(
    hello_plugin_path: Path, skip_if_no_plugin: None, run_child: Callable[..., Any]
) -> None:
    result = run_child(INTERPRETER_EXIT_SCRIPT, str(hello_plugin_path))

    assert result.returncode == 0, result.stderr


@pytest.mark.parametrize(
    "error",
    [ValueError("callback failed"), SystemExit(3)],
    ids=["exception", "system_exit"],
)
def test_log_callback___raises___call_succeeds_and_later_messages_arrive(
    hello_plugin_path: Path, skip_if_no_plugin: None, error: BaseException
) -> None:
    messages: list[str] = []

    def on_log(level: LogLevel, target: str, message: str) -> None:
        messages.append(message)
        raise error

    with NativePluginLoader.load_with_config(
        str(hello_plugin_path), PluginConfig.defaults(), log_callback=on_log
    ) as plugin:
        response = plugin.call("echo", '{"message": "after raise"}')

        plugin.call("test.log_later", '{"duration_ms": 10}')
        deadline = time.monotonic() + 10
        while not any("Logged later" in m for m in messages) and time.monotonic() < deadline:
            time.sleep(0.01)

    assert "after raise" in response
    assert any("Logged later" in m for m in messages)


def test_log_callback___calls_plugin_on_calling_thread___nested_call_succeeds(
    hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    holder: list[Any] = []
    nested: list[str] = []
    calls: list[str] = []

    def on_log(level: LogLevel, target: str, message: str) -> None:
        if "Handling echo request" in message and not calls:
            calls.append(message)
            nested.append(holder[0].call("echo", '{"message": "nested"}'))

    config = PluginConfig.defaults().log_level(LogLevel.DEBUG)
    with NativePluginLoader.load_with_config(
        str(hello_plugin_path), config, log_callback=on_log
    ) as plugin:
        holder.append(plugin)

        response = plugin.call("echo", '{"message": "outer"}')

    assert "outer" in response
    assert len(nested) == 1
    assert "nested" in nested[0]


def test_load_and_close_in_loop___each_cycle_receives_messages(
    hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    messages: list[str] = []

    def on_log(level: LogLevel, target: str, message: str) -> None:
        messages.append(message)

    for cycle in range(20):
        messages.clear()

        with NativePluginLoader.load_with_config(
            str(hello_plugin_path), PluginConfig.defaults(), log_callback=on_log
        ) as plugin:
            plugin.call("echo", '{"message": "cycle"}')

        assert any("HelloPlugin started successfully" in m for m in messages), f"cycle {cycle}"


def _load_without_plugin_symbols(hello_plugin_path: Path) -> None:
    library = ctypes.util.find_library("c")
    if library is None:
        pytest.skip("no C library to load")
    NativePluginLoader.load(library)


def _load_from_missing_path(hello_plugin_path: Path) -> None:
    NativePluginLoader.load(str(hello_plugin_path.parent / "no_such_library.so"))


def _load_with_init_failing_config(hello_plugin_path: Path) -> None:
    config = PluginConfig.defaults().worker_threads(-5)
    NativePluginLoader.load_with_config(str(hello_plugin_path), config)


def _load_with_unserialisable_config(hello_plugin_path: Path) -> None:
    config = PluginConfig.defaults().set("value", object())
    NativePluginLoader.load_with_config(str(hello_plugin_path), config)


@pytest.mark.parametrize(
    ("load", "error"),
    [
        (_load_without_plugin_symbols, PluginException),
        (_load_from_missing_path, PluginException),
        (_load_with_init_failing_config, PluginException),
        (_load_with_unserialisable_config, TypeError),
    ],
    ids=["no_plugin_symbols", "missing_path", "init_fails", "unserialisable_config"],
)
def test_load___fails___error_raised_and_other_instance_keeps_logging(
    hello_plugin_path: Path,
    skip_if_no_plugin: None,
    load: Callable[[Path], None],
    error: type[BaseException],
) -> None:
    messages: list[str] = []

    with NativePluginLoader.load_with_config(
        str(hello_plugin_path),
        PluginConfig.defaults(),
        log_callback=lambda level, target, message: messages.append(message),
    ) as plugin:
        with pytest.raises(error):
            load(hello_plugin_path)

        plugin.call("test.log_later", '{"duration_ms": 10}')
        deadline = time.monotonic() + 10
        while not any("Logged later" in m for m in messages) and time.monotonic() < deadline:
            time.sleep(0.01)

    assert any("Logged later" in m for m in messages)


def test_load___init_fails___library_unloaded(
    hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    unloads: list[None] = []
    unload = NativeLibrary.unload
    monkeypatch.setattr(NativeLibrary, "unload", lambda self: (unloads.append(None), unload(self)))

    with pytest.raises(PluginException):
        NativePluginLoader.load_with_config(
            str(hello_plugin_path), PluginConfig.defaults().worker_threads(-5)
        )

    assert unloads == [None]


def test_load___config_cannot_be_serialised___no_plugin_created(
    hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    created: list[None] = []
    plugin_create = NativeLibrary.plugin_create

    def recording_plugin_create(self: NativeLibrary) -> Any:
        created.append(None)
        return plugin_create(self)

    monkeypatch.setattr(NativeLibrary, "plugin_create", recording_plugin_create)

    with pytest.raises(TypeError):
        NativePluginLoader.load_with_config(
            str(hello_plugin_path), PluginConfig.defaults().set("value", object())
        )

    assert created == []


def test_close_open_plugins___plugin_still_open___plugin_closed(
    hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    plugin = NativePluginLoader.load(str(hello_plugin_path))

    native_plugin.close_open_plugins()

    assert plugin.state == LifecycleState.STOPPED
    with pytest.raises(PluginException, match="closed"):
        plugin.call("echo", '{"message": "test"}')


def test_state___shutdown_on_another_thread_during_query___returns_stopped(
    hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    plugin = NativePluginLoader.load(str(hello_plugin_path))
    get_state = plugin._library.plugin_get_state

    def shut_down_then_get_state(handle: Any) -> int:
        closer = threading.Thread(target=plugin.shutdown)
        closer.start()
        closer.join(timeout=10)
        return get_state(handle)

    plugin._library.plugin_get_state = shut_down_then_get_state

    state = plugin.state

    assert state == LifecycleState.STOPPED


def test_shutdown___refused_on_plugin_thread___later_shutdown_stops_plugin(
    hello_plugin_path: Path, skip_if_no_plugin: None
) -> None:
    messages: list[str] = []
    refused: list[bool] = []
    holder: list[Any] = []

    def on_log(level: LogLevel, target: str, message: str) -> None:
        messages.append(message)
        if "Logged later from a worker thread" in message and not refused:
            refused.append(holder[0].shutdown())

    plugin = NativePluginLoader.load_with_config(
        str(hello_plugin_path), PluginConfig.defaults(), log_callback=on_log
    )
    holder.append(plugin)
    plugin.call("test.log_later", '{"duration_ms": 10}')
    deadline = time.monotonic() + 10
    while not refused and time.monotonic() < deadline:
        time.sleep(0.01)
    assert refused == [False]
    with pytest.raises(PluginException, match="closed"):
        plugin.call("echo", '{"message": "test"}')

    stopped = plugin.shutdown()

    assert stopped is True
    assert "HelloPlugin stopped" in messages
    assert plugin not in native_plugin._refused_plugins
    assert plugin.shutdown() is True


def test_shutdown___from_several_threads_while_calls_run___unloads_once_after_last_call(
    hello_plugin_path: Path, skip_if_no_plugin: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(native_plugin, "_UNLOADS_LIBRARY", True)
    plugin = NativePluginLoader.load(str(hello_plugin_path))
    unloads: list[None] = []
    unload = plugin._library.unload
    plugin._library.unload = lambda: (unloads.append(None), unload())
    errors: list[BaseException] = []
    start = threading.Barrier(6)

    def caller() -> None:
        start.wait()
        try:
            while True:
                try:
                    plugin.call("echo", '{"message": "busy"}')
                except PluginException:
                    return
        except BaseException as e:
            errors.append(e)

    def closer() -> None:
        start.wait()
        plugin.shutdown()

    callers = [threading.Thread(target=caller) for _ in range(4)]
    closers = [threading.Thread(target=closer) for _ in range(2)]
    for thread in callers + closers:
        thread.start()
    for thread in callers + closers:
        thread.join(timeout=10)

    assert errors == []
    assert unloads == [None]


def test_remove_temp_dir___plugin_open_in_it___plugin_closed_before_removal(
    hello_plugin_path: Path, skip_if_no_plugin: None, tmp_path: Path
) -> None:
    temp_dir = tmp_path / "rustbridge-bundle"
    temp_dir.mkdir()
    library = temp_dir / hello_plugin_path.name
    library.write_bytes(hello_plugin_path.read_bytes())
    plugin = NativePluginLoader.load(str(library))

    _remove_temp_dir(str(temp_dir), os.getpid())

    assert plugin.state == LifecycleState.STOPPED
    assert not temp_dir.exists()
