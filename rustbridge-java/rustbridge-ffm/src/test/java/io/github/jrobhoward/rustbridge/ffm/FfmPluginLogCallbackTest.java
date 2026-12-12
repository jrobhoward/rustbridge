package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.nio.file.Path;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Log callbacks that fail, call the plugin, or outlive their plugin.
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class FfmPluginLogCallbackTest {

    private static Path PLUGIN_PATH;

    @BeforeAll
    static void setupPluginPath() {
        PLUGIN_PATH = TestPluginLoader.findHelloPluginLibrary();
    }

    @Test
    void logCallback___throws_error___jvm_survives_and_call_succeeds() throws Exception {
        AtomicInteger seen = new AtomicInteger();
        LogCallback callback = (level, target, message) -> {
            if (seen.incrementAndGet() == 1) {
                throw new AssertionError("callback failed");
            }
        };

        try (Plugin plugin = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback)) {
            String first = plugin.call("echo", "{\"message\": \"first\"}");
            int afterFirst = seen.get();
            String second = plugin.call("echo", "{\"message\": \"second\"}");

            assertTrue(first.contains("first"));
            assertTrue(second.contains("second"));
            assertTrue(seen.get() > afterFirst, "later messages did not arrive");
        }
    }

    @Test
    void logCallback___recursion_overflows_stack___jvm_survives_and_call_succeeds() throws Exception {
        AtomicInteger seen = new AtomicInteger();
        LogCallback callback = (level, target, message) -> {
            if (seen.incrementAndGet() == 1) {
                recurse(0);
            }
        };

        try (Plugin plugin = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback)) {
            String first = plugin.call("echo", "{\"message\": \"first\"}");
            int afterFirst = seen.get();
            String second = plugin.call("echo", "{\"message\": \"second\"}");

            assertTrue(first.contains("first"));
            assertTrue(second.contains("second"));
            assertTrue(seen.get() > afterFirst, "later messages did not arrive");
        }
    }

    @Test
    void logCallback___throws_exception___call_succeeds_and_later_messages_arrive() throws Exception {
        AtomicInteger seen = new AtomicInteger();
        LogCallback callback = (level, target, message) -> {
            seen.incrementAndGet();
            throw new IllegalStateException("callback failed");
        };

        try (Plugin plugin = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback)) {
            String first = plugin.call("echo", "{\"message\": \"first\"}");
            int afterFirst = seen.get();
            String second = plugin.call("echo", "{\"message\": \"second\"}");

            assertTrue(first.contains("first"));
            assertTrue(second.contains("second"));
            assertTrue(seen.get() > afterFirst, "later messages did not arrive");
        }
    }

    @Test
    void logCallback___calls_plugin_on_calling_thread___nested_call_succeeds() throws Exception {
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        AtomicBoolean triggered = new AtomicBoolean();
        AtomicReference<String> nested = new AtomicReference<>("not run");
        LogCallback callback = (level, target, message) -> {
            if (message.contains("Handling echo request") && triggered.compareAndSet(false, true)) {
                try {
                    nested.set(pluginRef.get().call("echo", "{\"message\": \"nested\"}"));
                } catch (PluginException e) {
                    nested.set("failed: " + e.getMessage());
                }
            }
        };

        try (FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback)) {
            pluginRef.set(plugin);

            String outer = plugin.call("echo", "{\"message\": \"outer\"}");

            assertTrue(outer.contains("outer"));
            assertTrue(nested.get().contains("nested"), "nested call: " + nested.get());
        }
    }

    @Test
    void logCallback___closes_plugin_on_calling_thread___outer_call_returns_and_later_calls_report_closed() throws Exception {
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        AtomicBoolean triggered = new AtomicBoolean();
        LogCallback callback = (level, target, message) -> {
            if (message.contains("Handling echo request") && triggered.compareAndSet(false, true)) {
                pluginRef.get().close();
            }
        };

        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback);
        pluginRef.set(plugin);

        String outer = plugin.call("echo", "{\"message\": \"outer\"}");

        assertTrue(outer.contains("outer"));
        PluginException error = assertThrows(PluginException.class,
                () -> plugin.call("echo", "{\"message\": \"after close\"}"));
        assertEquals("Plugin has been closed", error.getMessage());
    }

    @Test
    void logCallback___calls_plugin_on_worker_thread___plugin_stays_active() throws Exception {
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        AtomicBoolean triggered = new AtomicBoolean();
        AtomicReference<String> nested = new AtomicReference<>("not run");
        CountDownLatch done = new CountDownLatch(1);
        LogCallback callback = (level, target, message) -> {
            if (message.contains("Logged later from a worker thread") && triggered.compareAndSet(false, true)) {
                try {
                    nested.set(pluginRef.get().call("echo", "{\"message\": \"from worker\"}"));
                } catch (PluginException e) {
                    nested.set("failed: " + e.getMessage());
                } finally {
                    done.countDown();
                }
            }
        };

        try (FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback)) {
            pluginRef.set(plugin);

            plugin.call("test.log_later", "{\"duration_ms\": 20}");
            assertTrue(done.await(10, TimeUnit.SECONDS), "the callback did not run");

            assertTrue(nested.get().contains("from worker"), "nested call: " + nested.get());
            assertEquals(LifecycleState.ACTIVE, plugin.getState());
        }
    }

    @Test
    void load_and_close___repeated_with_log_callback___each_cycle_receives_messages() throws Exception {
        for (int cycle = 0; cycle < 5; cycle++) {
            AtomicInteger received = new AtomicInteger();
            LogCallback callback = (level, target, message) -> received.incrementAndGet();

            try (Plugin plugin = FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults().logLevel(LogLevel.DEBUG), callback)) {
                plugin.call("echo", "{\"message\": \"cycle " + cycle + "\"}");
                awaitAtLeast(received, 1);

                assertTrue(received.get() > 0, "cycle " + cycle + " received no messages");
            }
        }
    }

    private static void awaitAtLeast(AtomicInteger counter, int expected) throws InterruptedException {
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        while (counter.get() < expected && System.nanoTime() < deadline) {
            Thread.sleep(10);
        }
    }

    private static int recurse(int depth) {
        return recurse(depth + 1) + 1;
    }
}
