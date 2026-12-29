package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;

import java.nio.file.Path;
import java.time.Duration;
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
    void close___from_several_threads_at_once___shuts_down_once() throws Exception {
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
        CountDownLatch start = new CountDownLatch(1);
        List<Callable<Void>> closers = new ArrayList<>();
        for (int t = 0; t < 8; t++) {
            closers.add(() -> {
                start.await();
                plugin.close();
                return null;
            });
        }
        ExecutorService executor = Executors.newFixedThreadPool(closers.size());
        List<Future<Void>> futures = new ArrayList<>();
        for (Callable<Void> closer : closers) {
            futures.add(executor.submit(closer));
        }

        start.countDown();
        for (Future<Void> future : futures) {
            future.get();
        }
        executor.shutdown();

        assertFalse(plugin.isLibraryLoaded(), "library still loaded after close");
        assertEquals(LifecycleState.STOPPED, plugin.getState());
    }

    @Test
    void getState___polled_while_closing___never_throws_and_close_unloads() throws Exception {
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
        AtomicBoolean stop = new AtomicBoolean();
        List<Throwable> unexpected = new CopyOnWriteArrayList<>();
        ExecutorService executor = Executors.newFixedThreadPool(32);
        List<Future<?>> pollers = new ArrayList<>();
        for (int t = 0; t < 32; t++) {
            pollers.add(executor.submit(() -> {
                while (!stop.get()) {
                    try {
                        plugin.getState();
                    } catch (Throwable e) {
                        unexpected.add(e);
                    }
                }
            }));
        }
        Thread.sleep(100);

        long start = System.nanoTime();
        plugin.close();
        long closeMillis = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start);
        boolean loadedAfterClose = plugin.isLibraryLoaded();
        Thread.sleep(50);
        stop.set(true);
        for (Future<?> poller : pollers) {
            poller.get();
        }
        executor.shutdown();

        assertTrue(unexpected.isEmpty(), "getState threw: " + unexpected);
        assertFalse(loadedAfterClose, "library still loaded after close");
        assertTrue(closeMillis < 5_000, "close waited for its timeout: " + closeMillis + " ms");
        assertEquals(LifecycleState.STOPPED, plugin.getState());
    }

    @Test
    void close___while_worker_logs_later___no_callback_after_close_returns() throws Exception {
        AtomicBoolean closeReturned = new AtomicBoolean();
        AtomicInteger lateMessages = new AtomicInteger();
        LogCallback callback = (level, target, message) -> {
            if (closeReturned.get()) {
                lateMessages.incrementAndGet();
            }
        };
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), callback);
        plugin.call("test.log_later", "{\"duration_ms\": 100}");
        Thread.sleep(90);

        plugin.close();
        closeReturned.set(true);
        Thread.sleep(300);

        assertEquals(0, lateMessages.get(), "callbacks ran after close returned");
        assertFalse(plugin.isLibraryLoaded(), "library still loaded after close");
    }

    @Test
    void close___on_interrupted_thread_with_call_in_progress___unloads_and_keeps_interrupt_flag() throws Exception {
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, PluginConfig.defaults(), null);
        CountDownLatch started = new CountDownLatch(1);
        ExecutorService executor = Executors.newSingleThreadExecutor();
        Future<?> call = executor.submit(() -> {
            started.countDown();
            try {
                plugin.call("test.sleep", "{\"duration_ms\": 400}");
            } catch (PluginException e) {
                // A call cut short by shutdown fails; either outcome is fine
            }
            return null;
        });
        started.await();
        Thread.sleep(50);

        Thread.currentThread().interrupt();
        plugin.close();
        boolean interruptKept = Thread.currentThread().isInterrupted();
        boolean loadedAfterClose = plugin.isLibraryLoaded();
        Thread.interrupted();
        call.get();
        executor.shutdown();

        assertTrue(interruptKept, "close cleared the interrupt flag");
        assertFalse(loadedAfterClose, "library still loaded after close");
    }

    @Test
    void close___call_outlasts_timeout___leaves_library_loaded_then_call_returns() throws Exception {
        PluginConfig config = PluginConfig.defaults().shutdownTimeout(100);
        FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, config, null);
        plugin.setCloseTimeout(Duration.ofMillis(200));
        CountDownLatch started = new CountDownLatch(1);
        ExecutorService executor = Executors.newSingleThreadExecutor();
        Future<String> call = executor.submit(() -> {
            started.countDown();
            return plugin.call("test.sleep", "{\"duration_ms\": 1500}");
        });
        started.await();
        Thread.sleep(50);

        plugin.close();
        boolean loadedAfterClose = plugin.isLibraryLoaded();
        String response = call.get(10, TimeUnit.SECONDS);
        executor.shutdown();

        assertTrue(loadedAfterClose, "library unloaded under a call in progress");
        assertTrue(response.contains("\"slept_ms\":1500"), "unexpected response: " + response);
    }

    @ParameterizedTest
    @ValueSource(booleans = {true, false})
    void close___from_log_callback_during_call___leaves_library_loaded(boolean callToAnotherPlugin) throws Exception {
        PluginConfig config = PluginConfig.defaults().logLevel(LogLevel.DEBUG);
        AtomicReference<FfmPlugin> pluginRef = new AtomicReference<>();
        LogCallback callback = (level, target, message) -> {
            if (message.contains("Handling echo request") && pluginRef.get().getState() != LifecycleState.STOPPED) {
                pluginRef.get().close();
            }
        };
        try (Plugin other = FfmPluginLoader.load(PLUGIN_PATH, config, null)) {
            FfmPlugin plugin = (FfmPlugin) FfmPluginLoader.load(PLUGIN_PATH, config, callback);
            pluginRef.set(plugin);

            String response = (callToAnotherPlugin ? other : plugin).call("echo", "{\"message\": \"x\"}");

            assertEquals("{\"message\":\"x\",\"length\":1}", response);
            assertEquals(LifecycleState.STOPPED, plugin.getState());
            assertTrue(plugin.isLibraryLoaded(), "library unloaded under its log callback");
            assertEquals(response, other.call("echo", "{\"message\": \"x\"}"));
        }
    }
}
