package io.github.jrobhoward.rustbridge;

import org.jetbrains.annotations.NotNull;

/**
 * Callback interface for receiving log messages from plugins.
 * <p>
 * The callback runs on the thread making a call and on the plugin's own threads, sometimes on
 * several at once, so it must be thread-safe. Anything it throws is caught and logged, and the
 * plugin keeps running.
 * <p>
 * It must not wait for the thread that closes the plugin (a UI thread, or a lock held around
 * {@code close()}), or {@code close()} never returns. Closing the plugin from one of the plugin's
 * own threads is refused; signal another thread to do it.
 * <p>
 * Plugins loaded from the same library file share one callback: the one given by the most
 * recently loaded plugin that has one. When that plugin closes, the previous one's callback takes
 * over. A bundle is extracted to a new directory on each load, so plugins loaded from bundles each
 * have their own.
 */
@FunctionalInterface
public interface LogCallback {
    /**
     * Called when the plugin emits a log message.
     *
     * @param level   the log level
     * @param target  the log target (usually module path)
     * @param message the log message
     */
    void log(@NotNull LogLevel level, @NotNull String target, @NotNull String message);
}
