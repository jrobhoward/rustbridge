package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.nio.file.Path;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Closing a plugin from its own log callback, on one of its threads.
 * <p>
 * The plugin refuses to shut down on its own thread, so this test leaves a plugin running.
 * It is kept out of the main test task and runs in a JVM of its own (see build.gradle.kts),
 * so that the running plugin cannot affect other tests.
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class FfmPluginCloseFromCallbackTest {

    private static Path PLUGIN_PATH;

    @BeforeAll
    static void setupPluginPath() {
        PLUGIN_PATH = TestPluginLoader.findHelloPluginLibrary();
    }

    @Test
    void close___from_log_callback_on_plugin_thread___leaves_library_loaded() throws Exception {
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        CountDownLatch closed = new CountDownLatch(1);
        LogCallback callback = (level, target, message) -> {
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
    }
}
