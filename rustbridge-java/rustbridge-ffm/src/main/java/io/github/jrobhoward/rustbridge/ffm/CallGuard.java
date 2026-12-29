package io.github.jrobhoward.rustbridge.ffm;

import java.time.Duration;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLongArray;

/**
 * Counts a plugin's calls in progress, so that closing it can wait for them before
 * unloading its library.
 * <p>
 * Each thread counts its calls in a slot of its own, on its own cache line, so calls on
 * several threads do not write the same memory. Keeping the library loaded through its
 * shared {@link java.lang.foreign.Arena} instead would make every call acquire and release
 * the arena's session, which every thread writes; with several threads that limited binary
 * calls to about one thread's throughput. {@code rustbridge-ffi} counts the readers of its
 * handle table the same way (see {@code docs/CALL_SCALING.md}).
 * <p>
 * A call increments its slot and then reads {@code closed}; closing writes {@code closed}
 * and then reads the slots. All of these are volatile, so either the call sees that the
 * plugin is closed, or closing sees the call.
 * <p>
 * Another guard counts the running calls to the plugin's log callback. It is never closed.
 * <p>
 * This class uses no FFM API, so the Java 21 and Java 22 classes share it.
 */
final class CallGuard {
    /** Slots; more threads than this share slots, which is correct but slower */
    private static final int SLOTS = 64;
    /** Longs per slot: 128 bytes, so neighbouring slots never share a cache line */
    private static final int STRIDE = 16;

    private static final AtomicInteger NEXT_SLOT = new AtomicInteger();
    /** Each thread's slot, the same for every plugin */
    private static final ThreadLocal<Integer> SLOT =
            ThreadLocal.withInitial(() -> (NEXT_SLOT.getAndIncrement() & (SLOTS - 1)) + 1);

    /** Calls in progress, at index slot * STRIDE; slot 0 and the last are padding */
    private final AtomicLongArray active = new AtomicLongArray((SLOTS + 2) * STRIDE);
    private final AtomicBoolean closed = new AtomicBoolean();

    /**
     * Start a call.
     *
     * @return the index to pass to {@link #exit}, or -1 if the plugin is closed
     */
    int enter() {
        if (closed.get()) {
            return -1;
        }
        int index = SLOT.get() * STRIDE;
        active.getAndIncrement(index);
        if (closed.get()) {
            active.getAndDecrement(index);
            return -1;
        }
        return index;
    }

    /**
     * End a call started by {@link #enter}.
     *
     * @param index the index {@link #enter} returned
     */
    void exit(int index) {
        active.getAndDecrement(index);
    }

    /**
     * Refuse new calls.
     *
     * @return true for the first close, false if already closed
     */
    boolean close() {
        return closed.compareAndSet(false, true);
    }

    /** Whether {@link #close} has been called */
    boolean isClosed() {
        return closed.get();
    }

    /**
     * Wait for calls in progress to end, after {@link #close}.
     * <p>
     * An interrupt does not end the wait early: the wait runs to the deadline, and the
     * interrupt status is restored before returning.
     *
     * @param timeout how long to wait
     * @return true if no call is in progress, false if the wait timed out
     */
    boolean awaitIdle(Duration timeout) {
        long deadline = System.nanoTime() + timeout.toNanos();
        boolean interrupted = false;
        try {
            while (inProgress() != 0) {
                if (System.nanoTime() - deadline > 0) {
                    return false;
                }
                try {
                    Thread.sleep(0, 100_000);
                } catch (InterruptedException e) {
                    interrupted = true;
                }
            }
            return true;
        } finally {
            if (interrupted) {
                Thread.currentThread().interrupt();
            }
        }
    }

    /** Calls in progress, including any that will see the plugin closed and leave */
    long inProgress() {
        long total = 0;
        for (int slot = 1; slot <= SLOTS; slot++) {
            total += active.get(slot * STRIDE);
        }
        return total;
    }
}
