package io.github.jrobhoward.rustbridge.ffm;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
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
}
