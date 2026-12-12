package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Closing a plugin from its own log callback, on one of its threads.
 * <p>
 * The plugin refuses to shut down on its own thread, and keeps running until it is closed
 * again from another thread. If an assertion fails before that, the plugin is left running,
 * so the test is kept out of the main test task and runs in a JVM of its own (see
 * build.gradle.kts).
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class FfmPluginCloseFromCallbackTest {

    private static Path PLUGIN_PATH;

    @BeforeAll
    static void setupPluginPath() {
        PLUGIN_PATH = TestPluginLoader.findHelloPluginLibrary();
    }

    @Test
    void close___from_log_callback_on_plugin_thread___leaves_library_loaded_until_closed_again() throws Exception {
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        CountDownLatch closed = new CountDownLatch(1);
        List<String> messages = new CopyOnWriteArrayList<>();
        LogCallback callback = (level, target, message) -> {
            messages.add(message);
            if (message.contains("Logged later from a worker thread")) {
                pluginRef.get().close();
                closed.countDown();
            }
        };
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback);
        pluginRef.set(plugin);

        plugin.call("test.log_later", "{\"duration_ms\": 20}");
        boolean callbackClosed = closed.await(10, TimeUnit.SECONDS);

        assertTrue(callbackClosed, "the callback did not run");
        assertTrue(plugin.isLibraryLoaded(), "library unloaded under the plugin's own thread");
        PluginException error = assertThrows(PluginException.class,
                () -> plugin.call("echo", "{\"message\": \"after close\"}"));
        assertEquals("Plugin has been closed", error.getMessage());
        assertFalse(messages.contains("HelloPlugin stopped"));

        plugin.close();

        assertTrue(messages.contains("HelloPlugin stopped"), "on_stop did not run");
        assertFalse(plugin.isLibraryLoaded(), "library still loaded after the second close");
    }
}
