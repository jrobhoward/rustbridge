"""Integration tests with hello-plugin."""

import json
from pathlib import Path

import pytest

from rustbridge import (
    NativePluginLoader,
    PluginConfig,
    LogLevel,
    LifecycleState,
    PluginException,
)


class TestHelloPluginIntegration:
    """Integration tests with the hello-plugin."""

    def test_load___default_config___plugin_active(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            assert plugin.state == LifecycleState.ACTIVE

    def test_load___with_config___plugin_active(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        config = PluginConfig.defaults().log_level(LogLevel.DEBUG)

        with NativePluginLoader.load_with_config(str(hello_plugin_path), config) as plugin:
            assert plugin.state == LifecycleState.ACTIVE

    def test_call___echo_message___returns_response(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            request = json.dumps({"message": "Hello from Python!"})

            response = plugin.call("echo", request)
            response_data = json.loads(response)

            assert "message" in response_data
            assert "Hello from Python!" in response_data["message"]

    def test_call___unknown_type___raises_exception(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            with pytest.raises(PluginException) as error:
                plugin.call("nonexistent_type", "{}")

            assert error.value.error_code == 6
            assert error.value.message == "unknown message type: nonexistent_type"

    @pytest.mark.parametrize("type_tag", ["echo\0", "echo\0.admin", "\0echo"])
    def test_call___type_tag_with_nul___raises_exception(
        self, skip_if_no_plugin: None, hello_plugin_path: Path, type_tag: str
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            with pytest.raises(PluginException) as error:
                plugin.call(type_tag, '{"message": "x"}')

            assert error.value.error_code == 4
            assert error.value.message == "Type tag contains a NUL character"

    def test_call___multiple_calls___all_succeed(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            for i in range(10):
                request = json.dumps({"message": f"Message {i}"})
                response = plugin.call("echo", request)
                response_data = json.loads(response)
                assert f"Message {i}" in response_data["message"]

    def test_shutdown___explicit___state_becomes_stopped(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        plugin = NativePluginLoader.load(str(hello_plugin_path))

        assert plugin.state == LifecycleState.ACTIVE

        result = plugin.shutdown()

        assert result is True
        assert plugin.state == LifecycleState.STOPPED

    def test_call___after_shutdown___raises_exception(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        plugin = NativePluginLoader.load(str(hello_plugin_path))
        plugin.shutdown()

        with pytest.raises(PluginException, match="closed"):
            plugin.call("echo", '{"message": "test"}')

    def test_context_manager___exit___shutdowns_plugin(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            plugin_ref = plugin
            assert plugin.state == LifecycleState.ACTIVE

        assert plugin_ref.state == LifecycleState.STOPPED

    def test_set_log_level___changes_level(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            # Should not raise
            plugin.set_log_level(LogLevel.DEBUG)
            plugin.set_log_level(LogLevel.ERROR)
            plugin.set_log_level(LogLevel.OFF)

    def test_rejected_request_count___initially_zero(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            count = plugin.rejected_request_count

            assert count == 0

    def test_call_typed___with_dict___returns_dict(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            response = plugin.call_typed("echo", {"message": "typed test"})

            assert isinstance(response, dict)
            assert "message" in response

    def test_load_with_log_callback___callback_invoked(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        log_messages: list[tuple[LogLevel, str, str]] = []

        def on_log(level: LogLevel, target: str, message: str) -> None:
            log_messages.append((level, target, message))

        config = PluginConfig.defaults().log_level(LogLevel.TRACE)

        with NativePluginLoader.load_with_config(
            str(hello_plugin_path), config, log_callback=on_log
        ) as plugin:
            plugin.call("echo", '{"message": "test"}')

        messages = [message for _, _, message in log_messages]
        assert "HelloPlugin started successfully" in messages
        assert any("Handling echo request" in message for message in messages)

    def test_call___handler_panics___raises_and_plugin_failed(
        self, skip_if_no_plugin: None, hello_plugin_path: Path
    ) -> None:
        with NativePluginLoader.load(str(hello_plugin_path)) as plugin:
            with pytest.raises(PluginException) as raised:
                plugin.call("test.panic", "{}")

            assert raised.value.error_code == 11
            assert plugin.state == LifecycleState.FAILED
            with pytest.raises(PluginException):
                plugin.call("echo", '{"message": "after"}')
