package io.github.jrobhoward.rustbridge.ffm;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Tests for {@link CallGuard}, which lets closing a plugin wait for calls in progress.
 */
@Timeout(value = 60, unit = TimeUnit.SECONDS)
class CallGuardTest {

    @Test
    void enter___before_close___is_counted_until_exit() {
        CallGuard guard = new CallGuard();

        int slot = guard.enter();
        long during = guard.inProgress();
        guard.exit(slot);

        assertTrue(slot >= 0);
        assertEquals(1, during);
        assertEquals(0, guard.inProgress());
    }

    @Test
    void enter___after_close___is_refused_and_not_counted() {
        CallGuard guard = new CallGuard();
        guard.close();

        int slot = guard.enter();

        assertEquals(-1, slot);
        assertEquals(0, guard.inProgress());
    }

    @Test
    void close___twice___only_first_returns_true() {
        CallGuard guard = new CallGuard();

        boolean first = guard.close();
        boolean second = guard.close();

        assertTrue(first);
        assertFalse(second);
    }

    @Test
    void awaitIdle___call_in_progress___times_out() {
        CallGuard guard = new CallGuard();
        int slot = guard.enter();
        guard.close();

        boolean idle = guard.awaitIdle(Duration.ofMillis(50));

        assertFalse(idle);
        guard.exit(slot);
    }

    @Test
    void awaitIdle___call_ends_on_another_thread___returns_true() throws Exception {
        CallGuard guard = new CallGuard();
        CountDownLatch entered = new CountDownLatch(1);
        Thread caller = new Thread(() -> {
            int slot = guard.enter();
            entered.countDown();
            try {
                Thread.sleep(100);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            guard.exit(slot);
        });
        caller.start();
        entered.await();
        guard.close();

        boolean idle = guard.awaitIdle(Duration.ofSeconds(5));

        assertTrue(idle);
        caller.join();
    }

    @Test
    void awaitIdle___threads_entering_while_closing___no_call_is_inside_afterwards() throws Exception {
        CallGuard guard = new CallGuard();
        AtomicInteger inside = new AtomicInteger();
        AtomicBoolean stop = new AtomicBoolean();
        AtomicInteger enteredAfterIdle = new AtomicInteger();
        AtomicBoolean idleSeen = new AtomicBoolean();
        List<Thread> threads = new ArrayList<>();
        for (int t = 0; t < 8; t++) {
            Thread thread = new Thread(() -> {
                while (!stop.get()) {
                    int slot = guard.enter();
                    if (slot < 0) {
                        continue;
                    }
                    if (idleSeen.get()) {
                        enteredAfterIdle.incrementAndGet();
                    }
                    inside.incrementAndGet();
                    inside.decrementAndGet();
                    guard.exit(slot);
                }
            });
            threads.add(thread);
            thread.start();
        }
        Thread.sleep(50);

        guard.close();
        boolean idle = guard.awaitIdle(Duration.ofSeconds(5));
        idleSeen.set(true);
        int insideAfterIdle = inside.get();
        Thread.sleep(20);
        stop.set(true);
        for (Thread thread : threads) {
            thread.join();
        }

        assertTrue(idle);
        assertEquals(0, insideAfterIdle);
        assertEquals(0, enteredAfterIdle.get());
    }

    @Test
    void enter___more_threads_than_slots___every_call_is_counted() throws Exception {
        CallGuard guard = new CallGuard();
        int threads = 100;
        CountDownLatch entered = new CountDownLatch(threads);
        CountDownLatch release = new CountDownLatch(1);
        AtomicInteger refused = new AtomicInteger();
        ExecutorService executor = Executors.newFixedThreadPool(threads);
        List<Callable<Void>> callers = new ArrayList<>();
        for (int t = 0; t < threads; t++) {
            callers.add(() -> {
                int slot = guard.enter();
                if (slot < 0) {
                    refused.incrementAndGet();
                    return null;
                }
                entered.countDown();
                release.await();
                guard.exit(slot);
                return null;
            });
        }

        List<Future<Void>> futures = new ArrayList<>();
        for (Callable<Void> caller : callers) {
            futures.add(executor.submit(caller));
        }
        entered.await();
        long during = guard.inProgress();
        release.countDown();
        for (Future<Void> future : futures) {
            future.get();
        }
        executor.shutdown();

        assertEquals(0, refused.get());
        assertEquals(threads, during);
        assertEquals(0, guard.inProgress());
    }

    @Test
    void enter___on_virtual_threads_that_remount___count_returns_to_zero() throws Exception {
        CallGuard guard = new CallGuard();
        int calls = 200;
        CountDownLatch entered = new CountDownLatch(calls);
        CountDownLatch release = new CountDownLatch(1);
        AtomicInteger refused = new AtomicInteger();
        List<Future<Void>> futures = new ArrayList<>();
        try (ExecutorService executor = Executors.newVirtualThreadPerTaskExecutor()) {
            for (int c = 0; c < calls; c++) {
                futures.add(executor.submit(() -> {
                    int slot = guard.enter();
                    if (slot < 0) {
                        refused.incrementAndGet();
                        return null;
                    }
                    entered.countDown();
                    release.await();
                    guard.exit(slot);
                    return null;
                }));
            }
            entered.await();
            long during = guard.inProgress();
            release.countDown();
            for (Future<Void> future : futures) {
                future.get();
            }

            assertEquals(0, refused.get());
            assertEquals(calls, during);
        }

        assertEquals(0, guard.inProgress());
    }

    @Test
    void awaitIdle___interrupted_while_call_in_progress___waits_and_keeps_interrupt_flag() throws Exception {
        CallGuard guard = new CallGuard();
        CountDownLatch entered = new CountDownLatch(1);
        Thread caller = new Thread(() -> {
            int slot = guard.enter();
            entered.countDown();
            try {
                Thread.sleep(200);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            guard.exit(slot);
        });
        caller.start();
        entered.await();
        guard.close();
        Thread.currentThread().interrupt();

        boolean idle = guard.awaitIdle(Duration.ofSeconds(5));
        boolean interruptKept = Thread.currentThread().isInterrupted();
        Thread.interrupted();
        caller.join();

        assertTrue(idle);
        assertTrue(interruptKept);
    }
}
