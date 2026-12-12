using RustBridge.Native;

namespace RustBridge.Tests;

/// <summary>
/// Tests for concurrency limiting and backpressure.
/// <para>
/// Reference: Java ConcurrencyLimitTest.java
/// </para>
/// </summary>
[Trait("Category", "Integration")]
public class ConcurrencyLimitTest : IDisposable
{
    private readonly string? _pluginPath;
    private readonly string? _skipReason;

    public ConcurrencyLimitTest()
    {
        _pluginPath = FindHelloPlugin();
        if (_pluginPath == null)
        {
            _skipReason = "hello-plugin not found. Run: cargo build --release -p hello-plugin";
        }
    }

    public void Dispose()
    {
        // Nothing to dispose at test class level
    }

    private static string? FindHelloPlugin()
    {
        var libraryName = GetLibraryFileName("hello_plugin");
        var assemblyLocation = typeof(ConcurrencyLimitTest).Assembly.Location;
        var assemblyDir = Path.GetDirectoryName(assemblyLocation) ?? ".";

        var searchBases = new[]
        {
            Environment.CurrentDirectory,
            assemblyDir,
            Path.Combine(assemblyDir, "..", "..", "..", ".."),
            Path.Combine(assemblyDir, "..", "..", "..", "..", ".."),
        };

        foreach (var baseDir in searchBases)
        {
            var releasePath = Path.Combine(baseDir, "target", "release", libraryName);
            if (File.Exists(releasePath))
            {
                return Path.GetFullPath(releasePath);
            }

            var debugPath = Path.Combine(baseDir, "target", "debug", libraryName);
            if (File.Exists(debugPath))
            {
                return Path.GetFullPath(debugPath);
            }
        }

        return null;
    }

    private static string GetLibraryFileName(string name)
    {
        if (OperatingSystem.IsWindows()) return $"{name}.dll";
        if (OperatingSystem.IsMacOS()) return $"lib{name}.dylib";
        return $"lib{name}.so";
    }

    private void SkipIfPluginNotAvailable()
    {
        Skip.If(_skipReason != null, _skipReason);
    }

    [SkippableFact]
    public async Task ConcurrencyLimit___Exceeded___ReturnsError()
    {
        SkipIfPluginNotAvailable();

        const int concurrencyLimit = 2;
        const int additionalRequests = 5;
        var config = PluginConfig.Defaults().MaxConcurrentOps(concurrencyLimit);

        using var plugin = NativePluginLoader.Load(_pluginPath!, config);

        var blockingTasks = StartCallsHoldingPermits(plugin, concurrencyLimit, 3000);
        WaitUntilPermitsHeld(plugin);
        var rejectedBefore = plugin.RejectedRequestCount;

        // Every call made while the permits are held is refused
        var additionalRefusedCount = 0;
        for (int i = 0; i < additionalRequests; i++)
        {
            if (IsRefused(plugin))
            {
                additionalRefusedCount++;
            }
        }

        Assert.Equal(additionalRequests, additionalRefusedCount);
        Assert.Equal(rejectedBefore + additionalRequests, plugin.RejectedRequestCount);

        await Task.WhenAll(blockingTasks);
    }

    /// <summary>
    /// Start <paramref name="count"/> calls that each hold a permit for <paramref name="holdMs"/>,
    /// each on a thread of its own: with Task.Run, a busy thread pool can start them late.
    /// A call refused because <see cref="WaitUntilPermitsHeld"/>'s call held the last permit for
    /// a moment is made again. The tasks fail if a call fails for any other reason.
    /// </summary>
    private static List<Task> StartCallsHoldingPermits(IPlugin plugin, int count, int holdMs)
    {
        var request = $$"""{"duration_ms": {{holdMs}}}""";
        var tasks = new List<Task>();
        for (int i = 0; i < count; i++)
        {
            tasks.Add(Task.Factory.StartNew(() =>
            {
                while (true)
                {
                    try
                    {
                        plugin.Call("test.sleep", request);
                        return;
                    }
                    catch (PluginException e) when (e.ErrorCode == TooManyRequestsErrorCode)
                    {
                        Thread.Yield();
                    }
                }
            }, TaskCreationOptions.LongRunning));
        }
        return tasks;
    }

    /// <summary>
    /// Wait until every permit is held. Only the caller's own calls run besides the ones holding
    /// permits, and one at a time, so a call refused here can only be refused because they do.
    /// Take <see cref="IPlugin.RejectedRequestCount"/> after this: the waiting adds to it.
    /// </summary>
    private static void WaitUntilPermitsHeld(IPlugin plugin)
    {
        var deadline = DateTime.UtcNow.AddSeconds(2);
        while (!IsRefused(plugin))
        {
            Assert.True(DateTime.UtcNow < deadline, "The calls holding permits did not take them within 2 seconds");
            Thread.Sleep(10);
        }
    }

    /// <summary>
    /// Make a quick call, and report whether the concurrency limit refused it.
    /// </summary>
    private static bool IsRefused(IPlugin plugin)
    {
        try
        {
            plugin.Call("greet", """{"name": "Probe"}""");
            return false;
        }
        catch (PluginException e) when (e.ErrorCode == TooManyRequestsErrorCode)
        {
            return true;
        }
    }

    /// <summary>
    /// Error code of a call refused by the concurrency limit (Rust's PluginError::TooManyRequests).
    /// </summary>
    private const int TooManyRequestsErrorCode = 13;

    [SkippableFact]
    public async Task ConcurrencyLimit___Unlimited___AllSucceed()
    {
        SkipIfPluginNotAvailable();

        var config = PluginConfig.Defaults().MaxConcurrentOps(0); // Unlimited

        using var plugin = NativePluginLoader.Load(_pluginPath!, config);

        var successCount = 0;
        var errorCount = 0;
        var lockObj = new object();

        // Submit many concurrent requests
        var tasks = new List<Task>();
        for (int i = 0; i < 20; i++)
        {
            var id = i;
            var task = Task.Run(() =>
            {
                try
                {
                    plugin.Call("greet", $$$"""{"name": "User{{{id}}}"}""");
                    lock (lockObj) { successCount++; }
                }
                catch (PluginException)
                {
                    lock (lockObj) { errorCount++; }
                    throw;
                }
            });
            tasks.Add(task);
        }

        await Task.WhenAll(tasks);

        // All should succeed
        Assert.Equal(20, successCount);
        Assert.Equal(0, errorCount);
        Assert.Equal(0, plugin.RejectedRequestCount);
    }

    [SkippableFact]
    public void ConcurrencyLimit___PermitReleased___AfterCompletion()
    {
        SkipIfPluginNotAvailable();

        var config = PluginConfig.Defaults().MaxConcurrentOps(1);

        using var plugin = NativePluginLoader.Load(_pluginPath!, config);

        // Make several sequential calls
        for (int i = 0; i < 10; i++)
        {
            var result = plugin.Call("greet", $$$"""{"name": "User{{{i}}}"}""");
            Assert.NotNull(result);
        }

        // All should succeed since they're sequential
        Assert.Equal(0, plugin.RejectedRequestCount);
    }

    [SkippableFact]
    public async Task RejectedRequestCount___TracksRejectedRequests()
    {
        SkipIfPluginNotAvailable();

        const int concurrencyLimit = 2;
        const int additionalRequests = 10;
        var config = PluginConfig.Defaults().MaxConcurrentOps(concurrencyLimit);

        using var plugin = NativePluginLoader.Load(_pluginPath!, config);

        var blockingTasks = StartCallsHoldingPermits(plugin, concurrencyLimit, 3000);
        WaitUntilPermitsHeld(plugin);
        var rejectedBefore = plugin.RejectedRequestCount;

        // Refused calls on several threads at once are all counted. Threads of their own, so
        // that a busy thread pool cannot start them after the permits are released
        var additionalTasks = new List<Task>();
        for (int i = 0; i < additionalRequests; i++)
        {
            additionalTasks.Add(Task.Factory.StartNew(() => IsRefused(plugin), TaskCreationOptions.LongRunning));
        }
        await Task.WhenAll(additionalTasks);

        Assert.Equal(rejectedBefore + additionalRequests, plugin.RejectedRequestCount);

        await Task.WhenAll(blockingTasks);
    }
}
