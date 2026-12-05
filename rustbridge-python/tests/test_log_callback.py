"""Tests for the log callback passed to native plugins."""

import ctypes

from rustbridge.core.log_level import LogLevel
from rustbridge.native.plugin_loader import NativePluginLoader


def log(message: bytes, message_len: int) -> list[tuple[LogLevel, str, str]]:
    """Send a message through the native callback, and return what the Python callback got."""
    received = []
    callback = NativePluginLoader._create_log_callback(
        lambda level, target, text: received.append((level, target, text))
    )
    # Call it through the C signature, as a plugin does
    native = ctypes.CFUNCTYPE(
        None, ctypes.c_uint8, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t
    )(ctypes.cast(callback, ctypes.c_void_p).value)
    buffer = ctypes.create_string_buffer(message, len(message))
    native(2, b"test", ctypes.addressof(buffer) if message else None, message_len)
    return received


def test_log_callback___message_followed_by_other_data___reads_only_message():
    received = log(b"hello, other data", 5)

    assert received == [(LogLevel.INFO, "test", "hello")]


def test_log_callback___message_contains_nul___is_not_cut_off():
    received = log(b"before\0after", 12)

    assert received == [(LogLevel.INFO, "test", "before\0after")]


def test_log_callback___null_message___is_empty():
    received = log(b"", 0)

    assert received == [(LogLevel.INFO, "test", "")]
