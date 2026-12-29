package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.lang.foreign.*;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * FFM-based plugin implementation using Java 21+ Foreign Function and Memory API.
 * <p>
 * This implementation uses Project Panama to call native plugin functions directly.
 *
 * <h2>Thread Safety</h2>
 * This class is fully thread-safe and supports concurrent calls from multiple threads.
 * Each call creates its own {@link Arena} for temporary memory allocations, ensuring
 * no contention between threads. The Rust plugin implementation is also thread-safe
 * (Send + Sync), allowing true concurrent execution.
 *
 * <h2>Memory Management</h2>
 * The plugin uses two types of arenas:
 * <ul>
 *   <li><b>Plugin-lifetime arena</b>: Created at load time using {@link Arena#ofShared()},
 *       holds the library and the log upcall stub. {@link #close} closes it, unloading the
 *       library, once calls in progress on other threads have returned. Calls do not
 *       acquire it: each counts itself in a {@link CallGuard} slot of its own thread, so
 *       calls on several threads do not contend.</li>
 *   <li><b>Per-call arenas</b>: Created for each {@link #call} using {@link Arena#ofConfined()},
 *       which is faster than shared arenas since no synchronization is needed.</li>
 * </ul>
 *
 * <h2>Binary Transport</h2>
 * For high-performance binary transport, use {@link #callRawBytes(int, BinaryStruct)} which
 * bypasses JSON serialization and returns a byte array.
 *
 * @see FfmPluginLoader
 * @see Arena
 */
public class FfmPlugin implements Plugin {
    private static final Logger log = LoggerFactory.getLogger(FfmPlugin.class);

    /** How long {@link #close} waits for calls on other threads before leaving the library loaded */
    private static final Duration CLOSE_TIMEOUT = Duration.ofSeconds(5);

    private final Arena pluginArena;
    private final MemorySegment handle;
    private final NativeBindings bindings;
    private final LogCallback logCallback;
    private final CallGuard logCalls;

    private final CallGuard calls = new CallGuard();
    private volatile Duration closeTimeout = CLOSE_TIMEOUT;

    /** What {@code plugin_get_state} returns for a handle the plugin does not know */
    private static final int UNKNOWN_HANDLE = 255;

    // Where close has got to
    private static final int OPEN = 0;
    private static final int CLOSING = 1;
    /** The plugin refused to stop before tearing anything down: another close may succeed */
    private static final int REFUSED = 2;
    private static final int STOPPED = 3;
    /** The plugin returned false after removing itself, and may still be running */
    private static final int ABANDONED = 4;

    private final AtomicInteger closeState = new AtomicInteger(OPEN);

    /**
     * Create a new FFM plugin wrapper.
     *
     * @param pluginArena the memory arena for this plugin's lifetime (library symbols, upcall stub)
     * @param handle      the native plugin handle
     * @param bindings    the native function bindings
     * @param logCallback optional log callback
     * @param logCalls    counts the calls to logCallback that are running
     */
    FfmPlugin(@NotNull Arena pluginArena, @NotNull MemorySegment handle, @NotNull NativeBindings bindings,
              @Nullable LogCallback logCallback, @NotNull CallGuard logCalls) {
        this.pluginArena = pluginArena;
        this.handle = handle;
        this.bindings = bindings;
        this.logCallback = logCallback;
        this.logCalls = logCalls;
    }

    @Override
    public @NotNull LifecycleState getState() {
        // After close, return STOPPED instead of throwing
        int slot = calls.enter();
        if (slot < 0) {
            return LifecycleState.STOPPED;
        }
        try {
            byte stateCode = (byte) bindings.pluginGetState().invokeExact(handle);
            int stateCodeInt = Byte.toUnsignedInt(stateCode);
            if (stateCodeInt == UNKNOWN_HANDLE) {
                // The plugin was shut down by a close that raced this call; close sets the flag before it shuts down
                if (calls.isClosed()) {
                    return LifecycleState.STOPPED;
                }
                throw new IllegalStateException("Invalid plugin handle");
            }
            return LifecycleState.fromCode(stateCodeInt);
        } catch (Throwable t) {
            throw new RuntimeException("Failed to get plugin state", t);
        } finally {
            calls.exit(slot);
        }
    }

    @Override
    public @NotNull String call(@NotNull String typeTag, @NotNull String request) throws PluginException {
        int slot = enterCall();
        try {
            return callNative(typeTag, request);
        } finally {
            calls.exit(slot);
        }
    }

    private @NotNull String callNative(@NotNull String typeTag, @NotNull String request) throws PluginException {
        // The plugin would only see the part before it
        if (typeTag.indexOf('\0') >= 0) {
            throw new PluginException(4, "Type tag contains a NUL character");
        }

        // Use confined arena - faster than shared, safe since we only use it in this thread
        try (Arena callArena = Arena.ofConfined()) {
            // Allocate type tag as null-terminated string
            MemorySegment typeTagSegment = callArena.allocateUtf8String(typeTag);

            // Allocate request data
            byte[] requestBytes = request.getBytes(StandardCharsets.UTF_8);
            MemorySegment requestSegment = callArena.allocate(requestBytes.length);
            requestSegment.copyFrom(MemorySegment.ofArray(requestBytes));

            // Call the plugin - use callArena as SegmentAllocator for return struct
            MemorySegment resultBuffer = (MemorySegment) bindings.pluginCall().invoke(
                    callArena,  // SegmentAllocator for return value
                    handle,
                    typeTagSegment,
                    requestSegment,
                    (long) requestBytes.length
            );

            // Parse the result buffer (copies data to Java heap, then frees native buffer)
            return parseResultBuffer(resultBuffer);
        } catch (PluginException e) {
            throw e;
        } catch (Throwable t) {
            throw new PluginException("Native call failed", t);
        }
    }

    /**
     * Call the plugin with a binary struct request, returning response as byte array.
     * <p>
     * This is the <b>simplest</b> high-performance binary transport method. No arena
     * management is needed - the response is copied to a Java byte array.
     *
     * <pre>{@code
     * byte[] response = plugin.callRawBytes(MSG_ID, request);
     * // Parse response bytes...
     * }</pre>
     *
     * @param messageId the binary message ID
     * @param request   the request struct
     * @return response data as a byte array
     * @throws PluginException if the call fails
     */
    public byte @NotNull [] callRawBytes(int messageId, @NotNull BinaryStruct request) throws PluginException {
        int slot = enterCall();
        try {
            return callRawBytesNative(messageId, request);
        } finally {
            calls.exit(slot);
        }
    }

    private byte @NotNull [] callRawBytesNative(int messageId, @NotNull BinaryStruct request) throws PluginException {
        if (!bindings.hasBinaryTransport()) {
            throw new PluginException(1, "Binary transport not supported by this plugin");
        }

        // The plugin reads this many bytes from the request, so it must not exceed the memory behind it
        long requestSize = request.byteSize();
        if (requestSize < 0 || requestSize > request.segment().byteSize()) {
            throw new IllegalArgumentException("Request struct reports " + requestSize
                    + " bytes but its memory is " + request.segment().byteSize() + " bytes");
        }

        try (Arena ffiArena = Arena.ofConfined()) {
            MemorySegment resultBuffer = (MemorySegment) bindings.pluginCallRaw().invoke(
                    ffiArena,
                    handle,
                    messageId,
                    request.segment(),
                    requestSize
            );

            return parseRawResultBufferToBytes(resultBuffer);
        } catch (PluginException e) {
            throw e;
        } catch (Throwable t) {
            throw new PluginException("Native raw call failed", t);
        }
    }

    /**
     * Parse the RbResponse buffer and return as byte array.
     */
    private byte[] parseRawResultBufferToBytes(MemorySegment responseStruct) throws PluginException {
        int errorCode = responseStruct.get(ValueLayout.JAVA_INT, 0);
        int len = responseStruct.get(ValueLayout.JAVA_INT, 4);
        MemorySegment data = responseStruct.get(ValueLayout.ADDRESS, 16);

        try {
            if (errorCode != 0) {
                String errorMessage = "Unknown error";
                if (!data.equals(MemorySegment.NULL) && len > 0) {
                    MemorySegment slice = data.reinterpret(len);
                    errorMessage = new String(slice.toArray(ValueLayout.JAVA_BYTE), StandardCharsets.UTF_8);
                }
                throw new PluginException(errorCode, errorMessage);
            }

            if (data.equals(MemorySegment.NULL) || len == 0) {
                throw new PluginException("Empty response from raw call");
            }

            // Copy directly to byte array - no intermediate arena needed
            MemorySegment sourceSlice = data.reinterpret(len);
            return sourceSlice.toArray(ValueLayout.JAVA_BYTE);
        } finally {
            freeRawResponse(responseStruct);
        }
    }

    /**
     * Free a raw response buffer.
     */
    private void freeRawResponse(MemorySegment responseStruct) {
        try {
            bindings.rbResponseFree().invokeExact(responseStruct);
        } catch (Throwable t) {
            log.warn("Failed to free raw response: {}", t.getMessage());
        }
    }

    @Override
    public void setLogLevel(@NotNull LogLevel level) {
        int slot = enterOrThrowIllegalState();
        try {
            bindings.pluginSetLogLevel().invokeExact(handle, (byte) level.getCode());
        } catch (Throwable t) {
            throw new RuntimeException("Failed to set log level", t);
        } finally {
            calls.exit(slot);
        }
    }

    @Override
    public long getRejectedRequestCount() {
        int slot = enterOrThrowIllegalState();
        try {
            return (long) bindings.pluginGetRejectedCount().invokeExact(handle);
        } catch (Throwable t) {
            throw new RuntimeException("Failed to get rejected request count", t);
        } finally {
            calls.exit(slot);
        }
    }

    /**
     * Check if binary transport is supported by this plugin.
     * <p>
     * Binary transport allows high-performance calls using fixed-size C structs
     * instead of JSON serialization. Use {@link #callRawBytes(int, BinaryStruct)}
     * for binary transport calls.
     *
     * @return true if binary transport is available
     */
    public boolean hasBinaryTransport() {
        return bindings.hasBinaryTransport();
    }

    /**
     * Close the plugin and unload its library.
     * <p>
     * New calls are refused at once. Calls in progress on other threads finish or fail, and
     * the library is unloaded once they have returned. If they have not returned within 5
     * seconds, for example because one is waiting for the thread calling {@code close}, or the
     * plugin's log callback is still running, for example because it called {@code close}, the
     * library is left loaded and a warning is logged.
     * <p>
     * A plugin refuses to stop when {@code close} is called on one of its own threads, for
     * example from a log callback on a worker: the plugin keeps running, its library stays
     * loaded, and a warning is logged. Calls are refused from the first {@code close} on;
     * calling {@code close} again from another thread tries to stop the plugin again.
     */
    @Override
    public void close() {
        calls.close();
        // One close at a time; a refused one may be tried again
        if (!closeState.compareAndSet(OPEN, CLOSING) && !closeState.compareAndSet(REFUSED, CLOSING)) {
            return;
        }

        boolean stopped = false;
        try {
            stopped = (boolean) bindings.pluginShutdown().invokeExact(handle);
        } catch (Throwable t) {
            log.warn("Exception during plugin shutdown: {}", t.getMessage());
        }
        if (!stopped) {
            // The plugin may still be running code in the library, for example when this was
            // called from a log callback on one of its threads, which the plugin refuses. If
            // its handle is still known, nothing was torn down and a later close may succeed
            boolean refused = stateCode() != UNKNOWN_HANDLE;
            closeState.set(refused ? REFUSED : ABANDONED);
            log.warn(refused
                    ? "Plugin refused to stop, probably because close was called on one of its own threads; "
                            + "leaving the plugin's library loaded until close is called again from another thread"
                    : "Plugin shutdown returned false; leaving the plugin's library loaded");
            return;
        }
        closeState.set(STOPPED);

        // plugin_shutdown waits 5 seconds for running log callbacks, except on this thread, where they
        // cannot end before it returns. They return through the upcall stub, so it must not be freed
        if (logCalls.inProgress() != 0) {
            log.warn("The plugin's log callback is still running after close; leaving the plugin's library loaded");
            return;
        }

        // Calls in progress may still be running library code: unload it only once they have returned
        Duration timeout = closeTimeout;
        if (calls.awaitIdle(timeout)) {
            // Close the plugin-lifetime arena (unloads the library, frees the upcall stub)
            pluginArena.close();
        } else {
            log.warn("{} call(s) still in progress {} after close; leaving the plugin's library loaded",
                    calls.inProgress(), timeout);
        }
    }

    /** Shorten {@link #CLOSE_TIMEOUT}, for tests that need a call to outlast it */
    void setCloseTimeout(Duration timeout) {
        closeTimeout = timeout;
    }

    /** The plugin's state code, or {@link #UNKNOWN_HANDLE} if it cannot be read */
    private int stateCode() {
        try {
            return Byte.toUnsignedInt((byte) bindings.pluginGetState().invokeExact(handle));
        } catch (Throwable t) {
            return UNKNOWN_HANDLE;
        }
    }

    /**
     * Parse the result buffer from a plugin call.
     */
    private String parseResultBuffer(MemorySegment bufferStruct) throws PluginException {
        // FfiBuffer layout: { data: *mut u8, len: usize, capacity: usize, error_code: u32 }
        // On 64-bit: data(8) + len(8) + capacity(8) + error_code(4) = 28 bytes (aligned to 32)

        MemorySegment data = bufferStruct.get(ValueLayout.ADDRESS, 0);
        long len = bufferStruct.get(ValueLayout.JAVA_LONG, 8);
        int errorCode = bufferStruct.get(ValueLayout.JAVA_INT, 24);

        try {
            if (errorCode != 0) {
                String errorMessage = "Unknown error";
                if (!data.equals(MemorySegment.NULL) && len > 0) {
                    MemorySegment slice = data.reinterpret(len);
                    errorMessage = errorMessage(new String(slice.toArray(ValueLayout.JAVA_BYTE), StandardCharsets.UTF_8));
                }
                throw new PluginException(errorCode, errorMessage);
            }

            // Success case - parse response envelope
            if (data.equals(MemorySegment.NULL) || len == 0) {
                return "null";
            }

            MemorySegment slice = data.reinterpret(len);
            String responseJson = new String(slice.toArray(ValueLayout.JAVA_BYTE), StandardCharsets.UTF_8);

            // Parse envelope and extract payload
            ResponseEnvelope envelope = ResponseEnvelope.fromJson(responseJson);
            if (!envelope.isSuccess()) {
                throw envelope.toException();
            }

            return envelope.getPayloadJson();
        } finally {
            // Free the buffer
            freeBuffer(bufferStruct);
        }
    }

    /**
     * Get the message of a failed call.
     * Errors from before the handler runs, and panics, are plain text. Others are in an envelope.
     */
    private static String errorMessage(String response) {
        if (response.startsWith("{")) {
            try {
                String message = ResponseEnvelope.fromJson(response).getErrorMessage();
                if (message != null) {
                    return message;
                }
            } catch (RuntimeException e) {
                log.debug("Error response is not an envelope: {}", e.getMessage());
            }
        }
        return response;
    }

    /**
     * Free a result buffer.
     */
    private void freeBuffer(MemorySegment bufferStruct) {
        try {
            bindings.pluginFreeBuffer().invokeExact(bufferStruct);
        } catch (Throwable t) {
            log.warn("Failed to free buffer: {}", t.getMessage());
        }
    }

    /** Whether the plugin's library is still loaded (its arena open); for tests */
    boolean isLibraryLoaded() {
        return pluginArena.scope().isAlive();
    }

    /** Start a call, or throw if the plugin is closed; returns the slot for {@link CallGuard#exit} */
    private int enterCall() throws PluginException {
        int slot = calls.enter();
        if (slot < 0) {
            throw new PluginException(1, "Plugin has been closed");
        }
        return slot;
    }

    /** As {@link #enterCall}, for methods that report a closed plugin with {@link IllegalStateException} */
    private int enterOrThrowIllegalState() {
        int slot = calls.enter();
        if (slot < 0) {
            throw new IllegalStateException("Plugin has been closed");
        }
        return slot;
    }
}
