using RustBridge.Native;

namespace RustBridge.Tests;

/// <summary>
/// Edge case and error handling tests.
/// <para>
/// Tests for error conditions, race conditions, and edge cases that are
/// critical for production reliability.
/// </para>
/// </summary>
[Trait("Category", "EdgeCase")]
public class EdgeCaseTests : IDisposable
{
    private readonly IPlugin? _plugin;
    private readonly string? _skipReason;
    private readonly string? _libraryPath;

    public EdgeCaseTests()
    {
        _libraryPath = FindHelloPlugin();
        if (_libraryPath == null)
        {
            _skipReason = "hello-plugin not found. Run: cargo build --release -p hello-plugin";
            return;
        }

        try
        {
            _plugin = NativePluginLoader.Load(_libraryPath);
        }
        catch (Exception ex)
        {
            _skipReason = $"Failed to load plugin: {ex.Message}";
        }
    }

    public void Dispose()
    {
        _plugin?.Dispose();
    }

    private static string? FindHelloPlugin()
    {
        var libraryName = GetLibraryFileName("hello_plugin");
        var assemblyLocation = typeof(EdgeCaseTests).Assembly.Location;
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

    // ==================== Missing/Invalid Library Tests ====================

    [Fact]
    public void Load___NonexistentPath___ThrowsPluginException()
    {
        var nonexistentPath = "/nonexistent/path/to/libfake_plugin.so";

        var exception = Assert.Throws<PluginException>(() =>
        {
            NativePluginLoader.Load(nonexistentPath);
        });

        Assert.Contains("Failed to load", exception.Message);
    }

    [Fact]
    public void Load___InvalidFilePath___ThrowsPluginException()
    {
        // Create a temp file that is NOT a valid shared library
        var tempFile = Path.GetTempFileName();
        try
        {
            File.WriteAllText(tempFile, "This is not a valid library");

            var exception = Assert.Throws<PluginException>(() =>
            {
                NativePluginLoader.Load(tempFile);
            });

            Assert.Contains("Failed to load", exception.Message);
        }
        finally
        {
            File.Delete(tempFile);
        }
    }

    [Fact]
    public void Load___EmptyPath___ThrowsPluginException()
    {
        var exception = Assert.Throws<PluginException>(() =>
        {
            NativePluginLoader.Load("");
        });

        Assert.Contains("Failed to load", exception.Message);
    }

    // ==================== Concurrent Dispose Tests ====================

    [SkippableFact]
    public async Task Dispose___DuringActiveCall___CompletesGracefully()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        // Create a fresh plugin for this test
        using var plugin = NativePluginLoader.Load(_libraryPath);

        // Start a slow call in a background task
        var callTask = Task.Run(() =>
        {
            try
            {
                // This call should either complete or fail gracefully when disposed
                plugin.Call("test.sleep", """{"duration_ms": 500}""");
                return true;
            }
            catch (ObjectDisposedException)
            {
                // Expected if dispose happens during call
                return false;
            }
            catch (PluginException)
            {
                // Also acceptable - plugin may reject call during shutdown
                return false;
            }
        });

        // Give the call time to start
        await Task.Delay(50);

        // Dispose while call is in-flight - should not deadlock or crash
        plugin.Dispose();

        // Wait for the call task with timeout
        var completed = await Task.WhenAny(callTask, Task.Delay(5000)) == callTask;

        Assert.True(completed, "Call task should complete (success or failure) within timeout");
    }

    [SkippableFact]
    public async Task Dispose___ConcurrentFromMultipleThreads___IsThreadSafe()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        using var plugin = NativePluginLoader.Load(_libraryPath);

        // Try to dispose from multiple threads simultaneously
        var tasks = Enumerable.Range(0, 5).Select(_ => Task.Run(() =>
        {
            // Should not throw or crash even if called concurrently
            plugin.Dispose();
        })).ToArray();

        await Task.WhenAll(tasks);

        // Verify plugin is in disposed state
        Assert.Equal(LifecycleState.Stopped, plugin.State);
    }

    [SkippableFact]
    public async Task Dispose___WhileCallInProgress___UnloadsAfterCallReturns()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);
        var plugin = (NativePlugin)NativePluginLoader.Load(_libraryPath);
        using var started = new ManualResetEventSlim();
        var callTask = Task.Run(() =>
        {
            started.Set();
            try
            {
                plugin.Call("test.sleep", """{"duration_ms": 300}""");
            }
            catch (PluginException)
            {
                // A call cut short by shutdown fails; either outcome is fine
            }
        });
        started.Wait();
        await Task.Delay(50);

        plugin.Dispose();
        var callDoneAtDispose = callTask.IsCompleted;
        var loadedAfterDispose = plugin.IsLibraryLoaded;
        await callTask;

        Assert.True(callDoneAtDispose, "Dispose returned while a call was still in the library");
        Assert.False(loadedAfterDispose, "library still loaded after Dispose");
    }

    [SkippableFact]
    public async Task Dispose___CallInProgress___WaitsForItBeforeUnloading()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);
        var plugin = (NativePlugin)NativePluginLoader.Load(_libraryPath);
        var call = plugin.Calls.Enter();

        var dispose = Task.Run(plugin.Dispose);
        await Task.Delay(200);
        var loadedDuringCall = plugin.IsLibraryLoaded;
        var disposeDoneDuringCall = dispose.IsCompleted;
        plugin.Calls.Exit(call);
        await dispose;

        Assert.True(loadedDuringCall, "library unloaded while a call was in progress");
        Assert.False(disposeDoneDuringCall, "Dispose returned while a call was in progress");
        Assert.False(plugin.IsLibraryLoaded, "library still loaded after the call returned");
    }

    [SkippableFact]
    public async Task Dispose___DuringLoggingCallsOnOtherThreads___CallsSucceedOrReportDisposed()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);
        var logged = 0;
        var config = PluginConfig.Defaults().WithLogLevel(LogLevel.Debug);
        var plugin = (NativePlugin)NativePluginLoader.Load(
            _libraryPath, config, (_, _, _) => Interlocked.Increment(ref logged));
        var stop = 0;
        var succeeded = 0;
        var disposedErrors = 0;
        var unexpected = new System.Collections.Concurrent.ConcurrentBag<Exception>();
        var callers = Enumerable.Range(0, 8).Select(_ => Task.Factory.StartNew(() =>
        {
            while (Volatile.Read(ref stop) == 0)
            {
                try
                {
                    plugin.Call("echo", """{"message": "dispose test"}""");
                    Interlocked.Increment(ref succeeded);
                }
                catch (Exception e) when (e is ObjectDisposedException or PluginException)
                {
                    Interlocked.Increment(ref disposedErrors);
                }
                catch (Exception e)
                {
                    unexpected.Add(e);
                }
            }
        }, TaskCreationOptions.LongRunning)).ToArray();
        await Task.Delay(200);

        var watch = System.Diagnostics.Stopwatch.StartNew();
        plugin.Dispose();
        var disposeMillis = watch.ElapsedMilliseconds;
        var loadedAfterDispose = plugin.IsLibraryLoaded;
        await Task.Delay(50);
        Volatile.Write(ref stop, 1);
        await Task.WhenAll(callers);

        Assert.Empty(unexpected);
        Assert.True(succeeded > 0, "no call succeeded before Dispose");
        Assert.True(disposedErrors > 0, "no call saw the plugin disposed");
        Assert.True(logged > 0, "no call logged");
        Assert.False(loadedAfterDispose, "library still loaded after Dispose");
        Assert.True(disposeMillis < 5_000, $"Dispose waited for its timeout: {disposeMillis} ms");
    }

    [SkippableFact]
    public void Dispose___FromLogCallbackOnPluginThread___LeavesLibraryLoadedUntilDisposedAgain()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);
        NativePlugin? plugin = null;
        using var disposed = new ManualResetEventSlim();
        var messages = new System.Collections.Concurrent.ConcurrentQueue<string>();
        LogCallback callback = (_, _, message) =>
        {
            messages.Enqueue(message);
            if (message.Contains("Logged later from a worker thread"))
            {
                Volatile.Read(ref plugin)!.Dispose();
                disposed.Set();
            }
        };
        Volatile.Write(ref plugin, (NativePlugin)NativePluginLoader.Load(_libraryPath, PluginConfig.Defaults(), callback));

        plugin.Call("test.log_later", """{"duration_ms": 20}""");
        var callbackDisposed = disposed.Wait(TimeSpan.FromSeconds(10));

        Assert.True(callbackDisposed, "the callback did not run");
        Assert.True(plugin.IsLibraryLoaded, "library unloaded under the plugin's own thread");
        Assert.Throws<ObjectDisposedException>(() => plugin.Call("echo", """{"message": "after"}"""));
        Assert.DoesNotContain("HelloPlugin stopped", messages);

        plugin.Dispose();

        Assert.Contains("HelloPlugin stopped", messages);
        Assert.False(plugin.IsLibraryLoaded, "library still loaded after the second Dispose");
    }

    [SkippableFact]
    public void Call___AfterDispose___ThrowsObjectDisposedException()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        var plugin = NativePluginLoader.Load(_libraryPath);
        plugin.Dispose();

        Assert.Throws<ObjectDisposedException>(() =>
        {
            plugin.Call("echo", """{"message": "test"}""");
        });
    }

    [SkippableFact]
    public void SetLogLevel___AfterDispose___ThrowsObjectDisposedException()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        var plugin = NativePluginLoader.Load(_libraryPath);
        plugin.Dispose();

        Assert.Throws<ObjectDisposedException>(() =>
        {
            plugin.SetLogLevel(LogLevel.Debug);
        });
    }

    [SkippableFact]
    public void State___AfterDispose___ReturnsStopped()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        var plugin = NativePluginLoader.Load(_libraryPath);
        plugin.Dispose();

        // State should be accessible and return Stopped
        Assert.Equal(LifecycleState.Stopped, plugin.State);
    }

    // ==================== Double Dispose Tests ====================

    [SkippableFact]
    public void Dispose___CalledTwice___IsIdempotent()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        var plugin = NativePluginLoader.Load(_libraryPath);

        // First dispose
        plugin.Dispose();

        // Second dispose should not throw
        plugin.Dispose();

        Assert.Equal(LifecycleState.Stopped, plugin.State);
    }

    // ==================== Using Statement Exception Safety ====================

    [SkippableFact]
    public void UsingStatement___ExceptionInBlock___PluginStillDisposed()
    {
        SkipIfPluginNotAvailable();
        Skip.If(_libraryPath == null);

        IPlugin? capturedPlugin = null;

        try
        {
            using var plugin = NativePluginLoader.Load(_libraryPath);
            capturedPlugin = plugin;

            // Verify plugin is active
            Assert.Equal(LifecycleState.Active, plugin.State);

            // Throw exception inside using block
            throw new InvalidOperationException("Intentional test exception");
        }
        catch (InvalidOperationException)
        {
            // Expected
        }

        // Plugin should be disposed even after exception
        Assert.NotNull(capturedPlugin);
        Assert.Equal(LifecycleState.Stopped, capturedPlugin.State);
    }
}
