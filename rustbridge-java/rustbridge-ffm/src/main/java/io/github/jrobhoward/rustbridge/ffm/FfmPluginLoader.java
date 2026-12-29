package io.github.jrobhoward.rustbridge.ffm;

import io.github.jrobhoward.rustbridge.*;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.lang.foreign.*;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;

/**
 * Loader for rustbridge plugins using Java 21+ FFM API.
 * <p>
 * This loader uses Project Panama's Foreign Function and Memory API
 * to load and interact with native plugins.
 *
 * <h2>Usage</h2>
 * <pre>{@code
 * try (Plugin plugin = FfmPluginLoader.load("libmyplugin.so")) {
 *     String response = plugin.call("echo", "{\"message\": \"hello\"}");
 *     System.out.println(response);
 * }
 * }</pre>
 */
public class FfmPluginLoader {
    private static final Logger log = LoggerFactory.getLogger(FfmPluginLoader.class);

    private FfmPluginLoader() {
        // Utility class
    }

    /**
     * Load a plugin from the specified library path.
     *
     * @param libraryPath path to the shared library
     * @return the loaded plugin
     * @throws PluginException if loading fails
     */
    public static @NotNull Plugin load(@NotNull String libraryPath) throws PluginException {
        return load(Path.of(libraryPath), PluginConfig.defaults(), null);
    }

    /**
     * Load a plugin with configuration.
     *
     * @param libraryPath path to the shared library
     * @param config      plugin configuration
     * @return the loaded plugin
     * @throws PluginException if loading fails
     */
    public static @NotNull Plugin load(@NotNull String libraryPath, @NotNull PluginConfig config) throws PluginException {
        return load(Path.of(libraryPath), config, null);
    }

    /**
     * Load a plugin with configuration and log callback.
     *
     * @param libraryPath path to the shared library
     * @param config      plugin configuration
     * @param logCallback optional callback for log messages
     * @return the loaded plugin
     * @throws PluginException if loading fails
     */
    public static @NotNull Plugin load(@NotNull Path libraryPath, @NotNull PluginConfig config, @Nullable LogCallback logCallback)
            throws PluginException {

        // Serialise the config before creating the plugin, so that a config that cannot be
        // serialised does not leave a plugin object behind
        byte[] configBytes;
        try {
            configBytes = config.toJsonBytes();
        } catch (RuntimeException e) {
            throw new PluginException("Failed to load plugin", e);
        }

        // Create plugin-lifetime arena for library symbols and upcall stub (shared for concurrent access)
        Arena pluginArena = Arena.ofShared();
        CallGuard logCalls = new CallGuard();
        boolean loaded = false;

        try {
            // Load the native library
            Linker linker = Linker.nativeLinker();
            SymbolLookup lookup = SymbolLookup.libraryLookup(libraryPath, pluginArena);

            // Create bindings
            NativeBindings bindings = new NativeBindings(lookup, linker);

            // Look up plugin_create function
            MethodHandle pluginCreate = linker.downcallHandle(
                    lookup.find("plugin_create").orElseThrow(() ->
                            new PluginException("plugin_create function not found")),
                    FunctionDescriptor.of(ValueLayout.ADDRESS)
            );

            // Create the plugin instance
            MemorySegment pluginPtr;
            try {
                pluginPtr = (MemorySegment) pluginCreate.invokeExact();
            } catch (Throwable t) {
                throw new PluginException("Failed to create plugin instance", t);
            }

            if (pluginPtr.equals(MemorySegment.NULL)) {
                throw new PluginException("plugin_create returned null");
            }

            MemorySegment configSegment = pluginArena.allocate(configBytes.length);
            configSegment.copyFrom(MemorySegment.ofArray(configBytes));

            // Prepare log callback upcall
            MemorySegment logCallbackPtr = createLogCallbackUpcall(linker, pluginArena, logCallback, logCalls);

            // Initialize the plugin
            MemorySegment handle;
            try {
                handle = (MemorySegment) bindings.pluginInit().invokeExact(
                        pluginPtr,
                        configSegment,
                        (long) configBytes.length,
                        logCallbackPtr
                );
            } catch (Throwable t) {
                throw new PluginException("Failed to initialize plugin", t);
            }

            if (handle.equals(MemorySegment.NULL)) {
                throw new PluginException("plugin_init returned null handle");
            }

            loaded = true;
            return new FfmPlugin(pluginArena, handle, bindings, logCallback, logCalls);

        } catch (PluginException e) {
            throw e;
        } catch (Exception e) {
            throw new PluginException("Failed to load plugin", e);
        } finally {
            // Also runs for an Error, which would otherwise leave the library and upcall open.
            // They stay open if another plugin's call is in the log callback, which returns through the upcall
            if (!loaded && logCalls.inProgress() == 0) {
                pluginArena.close();
            }
        }
    }

    /**
     * Load a plugin by name, searching in standard library paths.
     *
     * @param libraryName the library name (without lib prefix or extension)
     * @return the loaded plugin
     * @throws PluginException if loading fails
     */
    public static @NotNull Plugin loadByName(@NotNull String libraryName) throws PluginException {
        return loadByName(libraryName, PluginConfig.defaults());
    }

    /**
     * Load a plugin by name with configuration.
     *
     * @param libraryName the library name (without lib prefix or extension)
     * @param config      plugin configuration
     * @return the loaded plugin
     * @throws PluginException if loading fails
     */
    public static @NotNull Plugin loadByName(@NotNull String libraryName, @NotNull PluginConfig config) throws PluginException {
        String libraryFileName = PlatformUtil.getLibraryFileName(libraryName);

        for (String basePath : PlatformUtil.getDefaultSearchPaths()) {
            if (basePath.isEmpty()) continue;

            Path fullPath = Path.of(basePath, libraryFileName);
            if (fullPath.toFile().exists()) {
                return load(fullPath, config, null);
            }
        }

        throw new PluginException("Could not find library: " + libraryFileName);
    }

    /**
     * Create an upcall stub for the log callback.
     * <p>
     * This creates a native function pointer that can be called from Rust code.
     * When called, it will invoke the Java LogCallback.
     *
     * @param linker      the native linker
     * @param pluginArena the plugin-lifetime memory arena for the upcall stub
     * @param logCallback the Java log callback (nullable)
     * @param logCalls    counts the calls to logCallback that are running
     * @return memory segment pointing to the upcall stub, or NULL if callback is null
     */
    private static MemorySegment createLogCallbackUpcall(
            Linker linker,
            Arena pluginArena,
            LogCallback logCallback,
            CallGuard logCalls) {

        if (logCallback == null) {
            return MemorySegment.NULL;
        }

        // Define the native callback signature
        // extern "C" fn(level: u8, target: *const c_char, message: *const u8, message_len: usize)
        FunctionDescriptor callbackDescriptor = FunctionDescriptor.ofVoid(
                ValueLayout.JAVA_BYTE,  // level
                ValueLayout.ADDRESS,     // target (null-terminated C string)
                ValueLayout.ADDRESS,     // message (raw bytes)
                ValueLayout.JAVA_LONG    // message_len
        );

        // Create a method handle for our Java callback wrapper
        try {
            MethodHandle wrapperHandle = MethodHandles.lookup().findStatic(
                    FfmPluginLoader.class,
                    "logCallbackWrapper",
                    MethodType.methodType(
                            void.class,
                            LogCallback.class,
                            CallGuard.class,
                            byte.class,
                            MemorySegment.class,
                            MemorySegment.class,
                            long.class
                    )
            );

            // Bind the LogCallback instance and its counter to the wrapper
            MethodHandle boundHandle = MethodHandles.insertArguments(wrapperHandle, 0, logCallback, logCalls);

            // Create the upcall stub (persists in plugin arena)
            return linker.upcallStub(boundHandle, callbackDescriptor, pluginArena);

        } catch (NoSuchMethodException | IllegalAccessException e) {
            throw new RuntimeException("Failed to create log callback upcall", e);
        }
    }

    /**
     * Wrapper method that bridges the native callback to the Java LogCallback.
     * <p>
     * This method is called from native code via the upcall stub.
     * <p>
     * <b>Exception Handling:</b> Anything thrown by the LogCallback, including an
     * {@link Error}, is caught and logged rather than propagated back to native code. This is
     * necessary because letting a Java throwable propagate across the FFI boundary would corrupt
     * the native call stack and potentially crash the JVM. If you need to handle callback
     * errors, implement error handling within your LogCallback implementation.
     *
     * @param callback   the Java log callback
     * @param logCalls   counts the calls to callback that are running
     * @param level      the log level (0=Trace, 1=Debug, 2=Info, 3=Warn, 4=Error)
     * @param targetPtr  pointer to null-terminated target string
     * @param messagePtr pointer to message bytes
     * @param messageLen length of the message
     */
    private static void logCallbackWrapper(
            LogCallback callback,
            CallGuard logCalls,
            byte level,
            MemorySegment targetPtr,
            MemorySegment messagePtr,
            long messageLen) {

        int slot = -1;
        try {
            slot = logCalls.enter();

            // Convert level byte to LogLevel enum
            LogLevel logLevel = LogLevel.fromCode(Byte.toUnsignedInt(level));

            // Extract target as null-terminated C string
            // Need to reinterpret as unbounded segment to read null-terminated string
            String target;
            if (targetPtr.equals(MemorySegment.NULL)) {
                target = "";
            } else {
                MemorySegment unboundedTarget = targetPtr.reinterpret(Long.MAX_VALUE);
                target = unboundedTarget.getUtf8String(0);
            }

            // Extract message from raw bytes
            String message;
            if (messagePtr.equals(MemorySegment.NULL) || messageLen == 0) {
                message = "";
            } else {
                // Reinterpret to the actual message length
                MemorySegment boundedMessage = messagePtr.reinterpret(messageLen);
                byte[] messageBytes = boundedMessage.toArray(ValueLayout.JAVA_BYTE);
                message = new String(messageBytes, StandardCharsets.UTF_8);
            }

            // Invoke the Java callback
            callback.log(logLevel, target, message);

        } catch (Throwable t) {
            // Don't let anything propagate back to native code: an Error (such as a failed
            // assertion or a stack overflow) would end the JVM, which cannot unwind through native frames
            try {
                log.error("Error in log callback: {}", t.getMessage(), t);
            } catch (Throwable logFailure) {
                // Nowhere left to report it; the plugin keeps running
            }
        } finally {
            if (slot >= 0) {
                logCalls.exit(slot);
            }
        }
    }
}
