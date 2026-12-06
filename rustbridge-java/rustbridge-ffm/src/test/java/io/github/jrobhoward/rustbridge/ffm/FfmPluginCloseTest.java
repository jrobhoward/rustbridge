package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Tests for closing a plugin while other threads are calling it.
 * <p>
 * Calls keep the library loaded with a {@link CallGuard}, not by acquiring the plugin's arena,
 * so closing must wait for them before it unloads the library and frees the log upcall stub.
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class FfmPluginCloseTest {

    private static Path PLUGIN_PATH;

    @BeforeAll
    static void setupPluginPath() {
        PLUGIN_PATH = TestPluginLoader.findHelloPluginLibrary();
    }

    @Test
    void close___during_logging_calls_on_other_threads___calls_succeed_or_report_closed() throws Exception {
        AtomicInteger logged = new AtomicInteger();
        LogCallback callback = (level, target, message) -> logged.incrementAndGet();
        PluginConfig config = PluginConfig.defaults().logLevel(LogLevel.DEBUG);
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, config, callback);
        AtomicBoolean stop = new AtomicBoolean();
        AtomicInteger succeeded = new AtomicInteger();
        AtomicInteger closedErrors = new AtomicInteger();
        List<Throwable> unexpected = new CopyOnWriteArrayList<>();
        ExecutorService executor = Executors.newFixedThreadPool(8);
        List<Future<?>> callers = new ArrayList<>();
        for (int t = 0; t < 8; t++) {
            callers.add(executor.submit(() -> {
                while (!stop.get()) {
                    try {
                        plugin.call("echo", "{\"message\": \"close test\"}");
                        succeeded.incrementAndGet();
                    } catch (PluginException e) {
                        closedErrors.incrementAndGet();
                    } catch (Throwable t2) {
                        unexpected.add(t2);
                    }
                }
            }));
        }
        Thread.sleep(200);

        long start = System.nanoTime();
        plugin.close();
        long closeMillis = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start);
        boolean loadedAfterClose = plugin.isLibraryLoaded();
        Thread.sleep(50);
        stop.set(true);
        for (Future<?> caller : callers) {
            caller.get();
        }
        executor.shutdown();

        assertTrue(unexpected.isEmpty(), "unexpected failures: " + unexpected);
        assertTrue(succeeded.get() > 0, "no call succeeded before close");
        assertTrue(closedErrors.get() > 0, "no call saw the plugin closed");
        assertTrue(logged.get() > 0, "no call logged");
        assertFalse(loadedAfterClose, "library still loaded after close");
        assertTrue(closeMillis < 5_000, "close waited for its timeout: " + closeMillis + " ms");
    }

    @Test
    void close___while_call_in_progress___unloads_after_call_returns() throws Exception {
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
        CountDownLatch started = new CountDownLatch(1);
        ExecutorService executor = Executors.newSingleThreadExecutor();
        Future<?> call = executor.submit(() -> {
            started.countDown();
            try {
                plugin.call("test.sleep", "{\"duration_ms\": 300}");
            } catch (PluginException e) {
                // A call cut short by shutdown fails; either outcome is fine
            }
            return null;
        });
        started.await();
        Thread.sleep(50);

        plugin.close();
        boolean callDoneAtClose = call.isDone();
        boolean loadedAfterClose = plugin.isLibraryLoaded();
        call.get();
        executor.shutdown();

        assertTrue(callDoneAtClose, "close returned while a call was still in the library");
        assertFalse(loadedAfterClose, "library still loaded after close");
    }

    @Test
    void call___after_close___throws_closed() throws Exception {
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
        plugin.close();

        PluginException error = assertThrows(PluginException.class,
                () -> plugin.call("echo", "{\"message\": \"after close\"}"));

        assertEquals("Plugin has been closed", error.getMessage());
        assertEquals(LifecycleState.STOPPED, plugin.getState());
        assertThrows(IllegalStateException.class, () -> plugin.setLogLevel(LogLevel.INFO));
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
