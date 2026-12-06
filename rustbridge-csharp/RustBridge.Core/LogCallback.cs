namespace RustBridge;

/// <summary>
/// Delegate for receiving log messages from plugins.
/// </summary>
/// <remarks>
/// <para>
/// The callback runs on the thread making a call and on the plugin's own threads, sometimes on
/// several at once, so it must be thread-safe. An exception it throws is caught and written to
/// standard error, and the plugin keeps running.
/// </para>
/// <para>
/// It must not wait for the thread that disposes of the plugin (a UI thread, or a lock held around
/// <c>Dispose</c>), or <c>Dispose</c> never returns. Disposing of the plugin from one of the
/// plugin's own threads is refused; signal another thread to do it.
/// </para>
/// <para>
/// Plugins loaded from the same library file share one callback: the one given by the most
/// recently loaded plugin that has one. When that plugin is disposed of, the previous one's
/// callback takes over. A bundle is extracted to a new directory on each load, so plugins loaded
/// from bundles each have their own.
/// </para>
/// </remarks>
/// <param name="level">The log level.</param>
/// <param name="target">The log target (usually module path).</param>
/// <param name="message">The log message.</param>
public delegate void LogCallback(LogLevel level, string target, string message);
