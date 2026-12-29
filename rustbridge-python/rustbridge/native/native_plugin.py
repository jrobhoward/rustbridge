"""Native plugin implementation using ctypes."""

from __future__ import annotations

import atexit
import contextlib
import ctypes
import json
import os
import sys
import threading
import weakref
from ctypes import Structure, addressof, c_void_p, memmove, sizeof
from typing import Any, Callable, TypeVar

from rustbridge.core.lifecycle_state import LifecycleState
from rustbridge.core.log_level import LogLevel
from rustbridge.core.plugin_exception import PluginException
from rustbridge.core.response_envelope import ResponseEnvelope
from rustbridge.native.library import NativeLibrary
from rustbridge.native.structures import LogCallbackFnType

T = TypeVar("T")
R = TypeVar("R")
TRequest = TypeVar("TRequest", bound=Structure)
TResponse = TypeVar("TResponse", bound=Structure)

# Type alias for log callback
LogCallbackFn = Callable[[LogLevel, str, str], None]

# Whether closing a plugin unloads its library. Only Windows needs it, to delete the
# library's temporary copy: elsewhere a loaded file can be deleted, and glibc keeps a
# Rust library loaded anyway. Counting the calls in the library, so that it is not
# unloaded under one, adds about 1 us to each call, so it is done only where needed
_UNLOADS_LIBRARY = sys.platform == "win32"

# Plugins that have not been shut down. Their threads may call the log callback at any time, so
# they are closed at exit, while the interpreter can still run Python code
_open_plugins: weakref.WeakSet[NativePlugin] = weakref.WeakSet()
# Plugins whose shutdown returned False. The plugin keeps running and keeps calling its log
# callback, so the callback and the library must outlive the Python object: these references
# keep them. A refused shutdown is tried again at exit
_refused_plugins: set[NativePlugin] = set()
# In a forked child, the plugins that its parent had open. They are never shut down here, so
# their libraries may still call their log callbacks, which these references keep
_inherited_plugins: list[NativePlugin] = []
_registry_lock = threading.RLock()

# What plugin_get_state returns for a handle the plugin does not know
_UNKNOWN_HANDLE = 255

# Where NativePlugin.shutdown has got to
_OPEN = "open"
_CLOSING = "closing"
# The plugin refused to stop before tearing anything down: another shutdown may succeed
_REFUSED = "refused"
_STOPPED = "stopped"
# plugin_shutdown returned False after removing the plugin, which may still be running
_ABANDONED = "abandoned"


def close_open_plugins() -> None:
    """Shut down every plugin that is still open, or refused to stop. Runs at interpreter exit."""
    with _registry_lock:
        plugins = list(_open_plugins) + list(_refused_plugins)
    for plugin in plugins:
        with contextlib.suppress(Exception):
            plugin.shutdown()


def _leave_plugins_to_parent() -> None:
    """Forget the plugins of the parent process. Runs in every forked child."""
    global _registry_lock
    # The thread that held the lock may not exist in the child
    _registry_lock = threading.RLock()
    _inherited_plugins.extend([*_open_plugins, *_refused_plugins])
    _open_plugins.clear()
    _refused_plugins.clear()


atexit.register(close_open_plugins)
if hasattr(os, "register_at_fork"):  # Windows has no fork
    os.register_at_fork(after_in_child=_leave_plugins_to_parent)


class NativePlugin:
    """
    Native plugin implementation using ctypes.

    This implementation uses Python's ctypes to call native plugin functions directly.

    Thread Safety: This class delegates to the Rust plugin implementation which is
    thread-safe (Send + Sync), allowing concurrent execution. Closing the plugin while
    other threads are in calls refuses new calls. On Windows, it unloads the library
    once those calls have returned.

    Example:
        with NativePluginLoader.load("libmyplugin.so") as plugin:
            response = plugin.call("echo", '{"message": "hello"}')
            print(response)
    """

    def __init__(
        self,
        library: NativeLibrary,
        handle: c_void_p,
        log_callback: LogCallbackFn | None = None,
        _callback_ref: LogCallbackFnType | None = None,
    ) -> None:
        """
        Create a new NativePlugin.

        This should not be called directly. Use NativePluginLoader.load() instead.

        Args:
            library: The loaded native library.
            handle: Plugin handle from plugin_init.
            log_callback: Python log callback (kept for reference).
            _callback_ref: ctypes callback reference (prevents GC).
        """
        self._library = library
        self._handle = handle
        self._process = os.getpid()
        self._log_callback = log_callback
        self._callback_ref = _callback_ref
        # Set by the first shutdown: calls are refused from then on
        self._disposed = False
        self._close_state = _OPEN
        # Calls that may be running code in the library. It is unloaded only when there
        # are none, so a call on another thread can finish after the plugin is closed
        self._unloads_library = _UNLOADS_LIBRARY
        self._lock = threading.Lock()
        self._active_calls = 0
        self._unload_pending = False
        with _registry_lock:
            _open_plugins.add(self)

    @property
    def state(self) -> LifecycleState:
        """
        Get the current lifecycle state of the plugin.

        Returns:
            The current LifecycleState.

        Raises:
            PluginException: If the handle is invalid.
        """
        if not self._enter_library():
            return LifecycleState.STOPPED
        try:
            state_code = self._library.plugin_get_state(self._handle)
        finally:
            self._leave_library()
        if state_code == _UNKNOWN_HANDLE:
            if self._disposed:
                # A shutdown on another thread removed the handle during the query
                return LifecycleState.STOPPED
            raise PluginException("Invalid plugin handle")
        return LifecycleState.from_code(state_code)

    @property
    def rejected_request_count(self) -> int:
        """
        Get the number of requests rejected due to concurrency limits.

        Returns:
            Number of rejected requests.
        """
        if not self._enter_library():
            raise PluginException("Plugin has been closed")
        try:
            return self._library.plugin_get_rejected_count(self._handle)
        finally:
            self._leave_library()

    def call(self, type_tag: str, request: str) -> str:
        """
        Make a call to the plugin with JSON request/response.

        Args:
            type_tag: Message type identifier (e.g., "echo", "user.create").
            request: JSON request payload.

        Returns:
            JSON response payload.

        Raises:
            PluginException: If the call fails or plugin is disposed.
        """
        if "\0" in type_tag:
            # The plugin would only see the part before it
            raise PluginException("Type tag contains a NUL character", 4)
        request_bytes = request.encode("utf-8")
        if not self._enter_library():
            raise PluginException("Plugin has been closed")
        try:
            buffer = self._library.plugin_call(self._handle, type_tag, request_bytes)
            try:
                return self._parse_result_buffer(buffer)
            finally:
                self._library.plugin_free_buffer(buffer)
        finally:
            self._leave_library()

    def call_typed(
        self, type_tag: str, request: Any, response_type: type[T] | None = None
    ) -> T | Any:
        """
        Make a typed call to the plugin.

        Args:
            type_tag: Message type identifier.
            request: Request object (will be JSON serialized).
            response_type: Optional response type for deserialization.

        Returns:
            Response object (deserialized from JSON).

        Raises:
            PluginException: If the call fails.
        """
        request_json = json.dumps(request)
        response_json = self.call(type_tag, request_json)
        return json.loads(response_json)

    def call_raw(
        self,
        message_id: int,
        request: TRequest,
        response_type: type[TResponse],
    ) -> TResponse:
        """
        Make a binary call to the plugin using ctypes structures.

        This method bypasses JSON serialization for high-performance scenarios.
        Request and response must be ctypes.Structure subclasses with layouts
        matching the Rust `#[repr(C)]` structs.

        Args:
            message_id: Numeric message identifier (registered with register_binary_handler).
            request: Request struct (ctypes.Structure subclass).
            response_type: Response struct type (ctypes.Structure subclass).

        Returns:
            Response struct populated with data from the plugin.

        Raises:
            PluginException: If the call fails or binary transport is not supported.

        Example:
            ```python
            from ctypes import Structure, c_uint8, c_uint32

            class SmallRequest(Structure):
                _fields_ = [
                    ("version", c_uint8),
                    ("_reserved", c_uint8 * 3),
                    ("key", c_uint8 * 64),
                    ("key_len", c_uint32),
                    ("flags", c_uint32),
                ]

            class SmallResponse(Structure):
                _fields_ = [
                    ("version", c_uint8),
                    ("_reserved", c_uint8 * 3),
                    ("value", c_uint8 * 64),
                    ("value_len", c_uint32),
                    ("ttl_seconds", c_uint32),
                    ("cache_hit", c_uint8),
                    ("_padding", c_uint8 * 3),
                ]

            request = SmallRequest(...)
            response = plugin.call_raw(1, request, SmallResponse)
            ```
        """
        if not self._enter_library():
            raise PluginException("Plugin has been closed")
        try:
            if not self._library.has_binary_transport:
                raise PluginException("Binary transport not supported by this library")

            # Get pointer to request struct directly (avoids copy)
            request_ptr = c_void_p(addressof(request))
            request_size = sizeof(request)

            # Make the raw call
            rb_response = self._library.plugin_call_raw(
                self._handle, message_id, request_ptr, request_size
            )

            try:
                # Check for errors
                if rb_response.is_error():
                    error_message = rb_response.get_error_message() or "Unknown error"
                    raise PluginException(error_message, rb_response.error_code)

                # Validate response size
                expected_size = sizeof(response_type)
                if rb_response.len != expected_size:
                    raise PluginException(
                        f"Response size mismatch: expected {expected_size}, got {rb_response.len}"
                    )

                # Create response struct and copy data into it
                response = response_type()
                memmove(addressof(response), rb_response.data, expected_size)

                return response
            finally:
                # Free the response
                self._library.rb_response_free(rb_response)
        finally:
            self._leave_library()

    def call_raw_bytes(
        self,
        message_id: int,
        request: bytes,
    ) -> bytes:
        """
        Make a binary call to the plugin with raw bytes.

        Unlike ``call_raw`` which returns a fixed-size ctypes Structure,
        this method returns raw bytes of any length. This is useful for
        variable-length responses such as images or compressed data.

        Args:
            message_id: Numeric message identifier (registered with register_binary_handler).
            request: Request bytes (header + optional payload).

        Returns:
            Response bytes from the plugin.

        Raises:
            PluginException: If the call fails or binary transport is not supported.

        Example:
            ```python
            # Build request (header struct + image bytes)
            request = bytes(header) + image_data
            response_bytes = plugin.call_raw_bytes(100, request)
            ```
        """
        if not self._enter_library():
            raise PluginException("Plugin has been closed")
        try:
            if not self._library.has_binary_transport:
                raise PluginException("Binary transport not supported by this library")

            # Create ctypes array from bytes
            request_array = (ctypes.c_uint8 * len(request)).from_buffer_copy(request)
            request_ptr = c_void_p(ctypes.addressof(request_array))
            request_size = len(request)

            # Make the raw call
            rb_response = self._library.plugin_call_raw(
                self._handle, message_id, request_ptr, request_size
            )

            try:
                # Check for errors
                if rb_response.is_error():
                    error_message = rb_response.get_error_message() or "Unknown error"
                    raise PluginException(error_message, rb_response.error_code)

                # Return raw bytes (no size validation — variable-length)
                return rb_response.get_bytes()
            finally:
                # Free the response
                self._library.rb_response_free(rb_response)
        finally:
            self._leave_library()

    @property
    def has_binary_transport(self) -> bool:
        """
        Check if this plugin supports binary transport.

        Returns:
            True if binary transport is available.
        """
        return self._library.has_binary_transport

    def set_log_level(self, level: LogLevel) -> None:
        """
        Set the log level for the plugin.

        Args:
            level: The new log level.
        """
        if not self._enter_library():
            raise PluginException("Plugin has been closed")
        try:
            self._library.plugin_set_log_level(self._handle, int(level))
        finally:
            self._leave_library()

    def shutdown(self) -> bool:
        """
        Shutdown the plugin.

        Calls are refused from the first shutdown on. A plugin refuses to stop when this is
        called on one of its own threads, for example from a log callback on a worker: this
        then returns False, and the plugin keeps running. Calling it again from another thread
        tries again; plugins still running at interpreter exit are tried once more then.

        In a forked child, this does not stop a plugin that the parent process loaded: it
        only refuses further calls in the child.

        Returns:
            True if the plugin stopped, another thread is stopping it, or it belongs to the
            parent process.
        """
        # The plugin's threads are not in the child, and shutting it down would wait for them
        # forever. Before taking the lock, whose holder may not be in the child either
        if self._process != os.getpid():
            self._disposed = True
            return True
        with self._lock:
            if self._close_state in (_CLOSING, _STOPPED):
                return True
            if self._close_state == _ABANDONED:
                return False
            self._close_state = _CLOSING
            self._disposed = True
        with _registry_lock:
            _open_plugins.discard(self)

        stopped = self._library.plugin_shutdown(self._handle)
        if not stopped:
            # The plugin may still be running, and calling its log callback from its own
            # threads. If its handle is still known, nothing was torn down
            refused = self._library.plugin_get_state(self._handle) != _UNKNOWN_HANDLE
            with _registry_lock:
                _refused_plugins.add(self)
            with self._lock:
                self._close_state = _REFUSED if refused else _ABANDONED
            return False
        with self._lock:
            self._close_state = _STOPPED
        with _registry_lock:
            _refused_plugins.discard(self)
        if self._unloads_library:
            with self._lock:
                self._unload_pending = True
                unload = self._claim_unload()
            if unload:
                self._library.unload()
        return True

    def close(self) -> None:
        """Close the plugin (alias for context manager exit)."""
        self.shutdown()

    def _parse_result_buffer(self, buffer: Any) -> str:
        """Parse the result buffer and extract the payload."""
        if buffer.is_error():
            error_message = "Unknown error"
            if not buffer.is_empty():
                error_message = self._get_error_message(buffer.get_string())
            raise PluginException(error_message, buffer.error_code)

        if buffer.is_empty():
            return "null"

        response_json = buffer.get_string()
        envelope = ResponseEnvelope.from_json(response_json)

        if not envelope.is_success:
            raise envelope.to_exception()

        return envelope.get_payload_json()

    @staticmethod
    def _get_error_message(response: str) -> str:
        """Get the message of a failed call."""
        # Errors from before the handler runs, and panics, are plain text
        if not response.startswith("{"):
            return response
        try:
            return ResponseEnvelope.from_json(response).error_message or response
        except PluginException:
            return response

    def _enter_library(self) -> bool:
        """Count a call into the library, unless the plugin has been closed."""
        if not self._unloads_library:
            return not self._disposed
        with self._lock:
            if self._disposed:
                return False
            self._active_calls += 1
            return True

    def _leave_library(self) -> None:
        """Finish a call into the library, and unload it if it was the last after close."""
        if not self._unloads_library:
            return
        with self._lock:
            self._active_calls -= 1
            unload = self._claim_unload()
        # Not under the lock, which no external code may run under
        if unload:
            self._library.unload()

    def _claim_unload(self) -> bool:
        """Whether the caller should unload the library now. Call with the lock held."""
        if self._unload_pending and self._active_calls == 0:
            self._unload_pending = False
            return True
        return False

    def __enter__(self) -> "NativePlugin":
        """Context manager entry."""
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        """Context manager exit - shutdown the plugin."""
        self.shutdown()

    def __del__(self) -> None:
        """Destructor - ensure plugin is shutdown."""
        if not self._disposed:
            try:
                self.shutdown()
            except Exception:
                pass
