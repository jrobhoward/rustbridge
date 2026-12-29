"""Tests that a forked child leaves the plugins and temporary directories of its parent alone.

Each test forks in a new interpreter, and an alarm ends a child that waits forever.
"""

import os
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

pytestmark = pytest.mark.skipif(not hasattr(os, "fork"), reason="requires fork")

# Defines in_child, which runs a function in a forked child and returns the child's status
PREAMBLE = """
import gc
import os
import signal
import sys
import threading
from pathlib import Path

from rustbridge import NativePluginLoader, PluginConfig
from rustbridge.core import bundle_loader
from rustbridge.native import native_plugin

library, temp_dir = sys.argv[1:]
received = []


def load(callback=lambda level, target, message: received.append(message)):
    return NativePluginLoader.load_with_config(library, PluginConfig.defaults(), callback)


def in_child(function):
    sys.stdout.flush()
    pid = os.fork()
    if pid == 0:
        signal.alarm(10)
        function()
        sys.exit(0)
    return os.waitpid(pid, 0)[1]


"""

CHILD_EXITS = """
plugin = load()
print(in_child(lambda: None), plugin.call("echo", '{"message": "x"}'))
"""

CHILD_LEAVES_WITH_BLOCK = """
def leave():
    plugin.__exit__(None, None, None)


with load() as plugin:
    print(in_child(leave), plugin.call("echo", '{"message": "x"}'))
"""

CHILD_DELETES_PLUGIN = """
def delete():
    global plugin
    del plugin
    gc.collect()


plugin = load()
print(in_child(delete), plugin.call("echo", '{"message": "x"}'))
"""


@pytest.mark.parametrize(
    "script",
    [
        pytest.param(CHILD_EXITS, id="exits"),
        pytest.param(CHILD_LEAVES_WITH_BLOCK, id="leaves with block"),
        pytest.param(CHILD_DELETES_PLUGIN, id="deletes plugin"),
    ],
)
def test_fork___child_ends_with_parents_plugin___plugin_stays_open_in_parent(
    script: str,
    hello_plugin_path: Path,
    skip_if_no_plugin: None,
    run_child: Callable[..., Any],
    tmp_path: Path,
) -> None:
    result = run_child(PREAMBLE + script, str(hello_plugin_path), str(tmp_path))

    assert result.stdout == '0 {"message": "x", "length": 1}\n', result.stderr
    assert result.returncode == 0


CHILD_LOADS_PLUGIN = """
def load_another():
    global plugin
    del plugin
    gc.collect()
    received.clear()
    with load(None) as another:
        print(another.call("test.sleep", '{"duration_ms": 1}'), len(native_plugin._open_plugins))


def hold_lock():
    with native_plugin._registry_lock:
        held.set()
        forked.wait()


plugin = load()
held, forked = threading.Event(), threading.Event()
thread = threading.Thread(target=hold_lock)
thread.start()
held.wait()
status = in_child(load_another)
forked.set()
thread.join()
print(status)
"""


def test_fork___child_loads_plugin___works_and_is_closed(
    hello_plugin_path: Path, skip_if_no_plugin: None, run_child: Callable[..., Any], tmp_path: Path
) -> None:
    result = run_child(PREAMBLE + CHILD_LOADS_PLUGIN, str(hello_plugin_path), str(tmp_path))

    assert result.stdout == '{"slept_ms": 1} 1\n0\n', result.stderr


CHILD_EXITS_WITH_TEMP_DIR = """
import tempfile

tempfile.tempdir = temp_dir


def make_temp_dir():
    Path(bundle_loader._make_temp_dir("child-"), "file").touch()


parents = bundle_loader._make_temp_dir("parent-")
print(in_child(make_temp_dir), [path.name[:7] for path in Path(temp_dir).iterdir()])
"""


def test_fork___child_exits___deletes_only_its_own_temp_dirs(
    run_child: Callable[..., Any], tmp_path: Path
) -> None:
    result = run_child(PREAMBLE + CHILD_EXITS_WITH_TEMP_DIR, "", str(tmp_path))

    assert result.stdout == "0 ['parent-']\n", result.stderr
    assert list(tmp_path.iterdir()) == []
