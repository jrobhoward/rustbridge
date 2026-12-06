package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.*;

import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Test loading multiple plugin instances in the same process.
 * This verifies whether plugins share global state or are properly isolated.
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)  // Prevent tests from hanging indefinitely
class MultiplePluginTest {

    private static Path PLUGIN_PATH;

    @BeforeAll
    static void setupPluginPath() {
        PLUGIN_PATH = TestPluginLoader.findHelloPluginLibrary();
        System.out.println("Using plugin: " + PLUGIN_PATH);
    }

    @Test
    @DisplayName("Two plugins can be loaded simultaneously")
    void testTwoPluginsSimultaneously() throws PluginException {
        try (Plugin plugin1 = FfmPluginLoader.load(PLUGIN_PATH.toString());
             Plugin plugin2 = FfmPluginLoader.load(PLUGIN_PATH.toString())) {

            String response1 = plugin1.call("echo", "{\"message\": \"from plugin 1\"}");
            String response2 = plugin2.call("echo", "{\"message\": \"from plugin 2\"}");

            assertTrue(response1.contains("from plugin 1"), "Plugin 1 should echo its message");
            assertTrue(response2.contains("from plugin 2"), "Plugin 2 should echo its message");
            assertEquals(LifecycleState.ACTIVE, plugin1.getState());
            assertEquals(LifecycleState.ACTIVE, plugin2.getState());
        }
    }

    @Test
    @DisplayName("The newest instance with a callback receives the logs; an older one receives none")
    void testNewestInstanceOwnsLogCallback() throws PluginException, InterruptedException {
        List<String> plugin1Logs = new CopyOnWriteArrayList<>();
        List<String> plugin2Logs = new CopyOnWriteArrayList<>();

        LogCallback callback1 = (level, target, message) -> plugin1Logs.add(message);
        LogCallback callback2 = (level, target, message) -> plugin2Logs.add(message);

        try (Plugin plugin1 = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback1);
             Plugin plugin2 = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback2)) {

            Thread.sleep(100);

            plugin1Logs.clear();
            plugin2Logs.clear();

            plugin1.call("user.create", "{\"username\": \"alice\", \"email\": \"alice@example.com\"}");
            plugin2.call("user.create", "{\"username\": \"bob\", \"email\": \"bob@example.com\"}");

            Thread.sleep(100);

            assertTrue(plugin1Logs.isEmpty(), "older callback received " + plugin1Logs);
            assertTrue(plugin2Logs.stream().anyMatch(message -> message.contains("alice")), "no alice logs");
            assertTrue(plugin2Logs.stream().anyMatch(message -> message.contains("bob")), "no bob logs");
        }
    }

    @Test
    @DisplayName("Log level is shared by all instances: the last one set applies to all")
    void testLogLevelIsSharedAcrossInstances() throws PluginException, InterruptedException {
        AtomicInteger plugin1DebugCount = new AtomicInteger(0);
        AtomicInteger plugin2DebugCount = new AtomicInteger(0);

        LogCallback callback1 = (level, target, message) -> {
            if (level == LogLevel.DEBUG) {
                plugin1DebugCount.incrementAndGet();
            }
        };

        LogCallback callback2 = (level, target, message) -> {
            if (level == LogLevel.DEBUG) {
                plugin2DebugCount.incrementAndGet();
            }
        };

        try (Plugin plugin1 = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback1);
             Plugin plugin2 = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback2)) {

            Thread.sleep(100);

            plugin1.setLogLevel(LogLevel.DEBUG);
            plugin2.setLogLevel(LogLevel.ERROR);
            Thread.sleep(100);

            plugin1DebugCount.set(0);
            plugin2DebugCount.set(0);

            plugin1.call("echo", "{\"message\": \"test1\"}");
            plugin2.call("echo", "{\"message\": \"test2\"}");
            Thread.sleep(100);

            assertEquals(0, plugin1DebugCount.get(), "plugin1 saw DEBUG logs after plugin2 set ERROR");
            assertEquals(0, plugin2DebugCount.get(), "plugin2 saw DEBUG logs");
        }
    }

    @Test
    @DisplayName("Shutting down one plugin doesn't affect another")
    @SuppressWarnings("try") // Intentional explicit close to test plugin isolation
    void testShutdownOnePluginDoesntAffectOther() throws PluginException, InterruptedException {
        try (Plugin plugin1 = FfmPluginLoader.load(PLUGIN_PATH.toString());
             Plugin plugin2 = FfmPluginLoader.load(PLUGIN_PATH.toString())) {

            // Both should work
            assertDoesNotThrow(() -> plugin1.call("echo", "{\"message\": \"test1\"}"));
            assertDoesNotThrow(() -> plugin2.call("echo", "{\"message\": \"test2\"}"));

            // Close plugin1 explicitly to test that plugin2 remains unaffected
            plugin1.close();
            Thread.sleep(100);

            // Plugin2 should still be ACTIVE and functional
            assertEquals(LifecycleState.ACTIVE, plugin2.getState(),
                    "Plugin2 should still be active");
            assertDoesNotThrow(() -> plugin2.call("echo", "{\"message\": \"test3\"}"),
                    "Plugin2 should still work after plugin1 shutdown");
        }
    }
}
