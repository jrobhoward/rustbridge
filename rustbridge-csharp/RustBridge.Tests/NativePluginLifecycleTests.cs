using System.Collections.Concurrent;
using RustBridge.Native;

namespace RustBridge.Tests;

/// <summary>
/// Lifecycle tests for <see cref="NativePluginLoader"/> and <see cref="NativePlugin"/> against
/// hello-plugin: the log callback, several loads and disposals at once, and failed loads.
/// </summary>
[Trait("Category", "Integration")]
public class NativePluginLifecycleTests
{
    private const string MissingLibrary = "libnot_a_plugin.so";

    [SkippableTheory]
    [InlineData(true)]
    [InlineData(false)]
    public void Dispose___FromLogCallbackDuringCall___LeavesLibraryLoaded(bool callToAnotherPlugin)
    {
        var libraryPath = RequireLibraryPath();
        var config = PluginConfig.Defaults().WithLogLevel(LogLevel.Debug);
        NativePlugin? plugin = null;
        var callbackThreadId = -1;
        LogCallback callback = (_, _, message) =>
        {
            if (message.Contains("Handling echo request") && callbackThreadId == -1)
            {
                callbackThreadId = Environment.CurrentManagedThreadId;
                plugin!.Dispose();
            }
        };
        using var other = NativePluginLoader.Load(libraryPath, config);
        plugin = (NativePlugin)NativePluginLoader.Load(libraryPath, config, callback);

        var response = (callToAnotherPlugin ? other : plugin).Call("echo", """{"message": "from callback"}""");

        Assert.Equal(Environment.CurrentManagedThreadId, callbackThreadId);
        Assert.Contains("from callback", response);
        Assert.True(plugin.IsLibraryLoaded);
        Assert.Throws<ObjectDisposedException>(() => plugin.Call("echo", """{"message": "after"}"""));
        Assert.Contains("again", other.Call("echo", """{"message": "again"}"""));
    }

    [SkippableFact]
    public async Task Load___SameLibraryFromManyThreads___AllInstancesWork()
    {
        var libraryPath = RequireLibraryPath();
        const int threads = 8;

        var results = await Task.WhenAll(Enumerable.Range(0, threads).Select(i => Task.Run(() =>
        {
            using var plugin = NativePluginLoader.Load(libraryPath);
            var response = plugin.Call("echo", $$$"""{"message": "instance {{{i}}}"}""");
            return (State: plugin.State, Response: response);
        })));

        for (var i = 0; i < threads; i++)
        {
            Assert.Equal(LifecycleState.Active, results[i].State);
            Assert.Contains($"instance {i}", results[i].Response);
        }
    }

    [SkippableFact]
    public void State___PolledWhileClosing___NeverThrowsAndUnloadsLibrary()
    {
        var libraryPath = RequireLibraryPath();
        const int cycles = 10;
        const int pollers = 32;
        var errors = new ConcurrentBag<Exception>();

        for (var cycle = 0; cycle < cycles; cycle++)
        {
            var plugin = (NativePlugin)NativePluginLoader.Load(libraryPath);
            using var start = new ManualResetEventSlim();
            var stop = 0;
            var threads = Enumerable.Range(0, pollers).Select(index => new Thread(() =>
            {
                start.Wait();
                while (Volatile.Read(ref stop) == 0)
                {
                    try
                    {
                        _ = plugin.State;
                    }
                    catch (Exception e)
                    {
                        errors.Add(e);
                    }
                }
            })).ToList();
            threads.ForEach(t => t.Start());

            start.Set();
            Thread.Sleep(20);
            plugin.Dispose();
            Volatile.Write(ref stop, 1);
            threads.ForEach(t => t.Join());

            Assert.Empty(errors);
            Assert.Equal(LifecycleState.Stopped, plugin.State);
            Assert.False(plugin.IsLibraryLoaded, $"library still loaded after cycle {cycle}");
        }
    }

    [SkippableFact]
    public void Load___InLoopWithLogCallback___EachCycleReceivesMessages()
    {
        var libraryPath = RequireLibraryPath();
        var config = PluginConfig.Defaults().WithLogLevel(LogLevel.Debug);

        for (var cycle = 0; cycle < 10; cycle++)
        {
            var messages = new ConcurrentQueue<string>();
            using var plugin = NativePluginLoader.Load(libraryPath, config,
                (_, _, message) => messages.Enqueue(message));

            plugin.Call("echo", $$$"""{"message": "cycle {{{cycle}}}"}""");
            plugin.Dispose();

            Assert.Contains(messages, message => message.Contains("HelloPlugin started successfully"));
            Assert.Contains(messages, message => message.Contains("Handling echo request"));
        }
    }

    [SkippableFact]
    public void Call___LogCallbackThrows___CallSucceedsAndLaterMessagesArrive()
    {
        var libraryPath = RequireLibraryPath();
        var thrown = 0;
        var messages = new ConcurrentQueue<string>();
        var config = PluginConfig.Defaults().WithLogLevel(LogLevel.Debug);

        using var plugin = NativePluginLoader.Load(libraryPath, config, (_, _, message) =>
        {
            if (Interlocked.Exchange(ref thrown, 1) == 0)
            {
                throw new InvalidOperationException("log sink failed");
            }
            messages.Enqueue(message);
        });

        var response = plugin.Call("echo", """{"message": "after throw"}""");

        Assert.Equal(1, Volatile.Read(ref thrown));
        Assert.Contains("after throw", response);
        Assert.Contains(messages, message => message.Contains("Handling echo request"));
    }

    [Fact]
    public void Load___LibraryDoesNotExist___ThrowsPluginExceptionNamingLibrary()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "does-not-exist", MissingLibrary);

        var ex = Assert.Throws<PluginException>(() => NativePluginLoader.Load(path));

        Assert.Equal($"Failed to load native library: {path}", ex.Message);
    }

    [SkippableFact]
    public void LoadByName___LibraryInLaterDirectoryOfPath___LoadsPlugin()
    {
        var directory = Path.GetDirectoryName(RequireLibraryPath());
        var originalPath = Environment.GetEnvironmentVariable("PATH");
        Environment.SetEnvironmentVariable("PATH", string.Join(Path.PathSeparator, originalPath, "", directory));

        try
        {
            using var plugin = NativePluginLoader.LoadByName("hello_plugin");

            Assert.Equal(LifecycleState.Active, plugin.State);
        }
        finally
        {
            Environment.SetEnvironmentVariable("PATH", originalPath);
        }
    }

    [SkippableFact]
    public void Load___PathWithNul___ThrowsPluginException()
    {
        var path = RequireLibraryPath() + "\0.txt";

        Assert.Throws<PluginException>(() => NativePluginLoader.Load(path));
    }

    [SkippableFact]
    public void Load___InitFails___ThrowsPluginExceptionAndLaterLoadWorks()
    {
        var libraryPath = RequireLibraryPath();
        var badConfig = PluginConfig.Defaults().WithLogLevel("not-a-level");

        var ex = Assert.Throws<PluginException>(() => NativePluginLoader.Load(libraryPath, badConfig));
        var messages = new ConcurrentQueue<string>();
        using var plugin = NativePluginLoader.Load(libraryPath, PluginConfig.Defaults(),
            (_, _, message) => messages.Enqueue(message));
        plugin.Call("echo", """{"message": "after failed init"}""");

        Assert.Equal("plugin_init returned null handle", ex.Message);
        Assert.Contains(messages, message => message.Contains("HelloPlugin started successfully"));
    }

    [SkippableFact]
    public void Load___LibraryWithoutPluginSymbols___ThrowsPluginExceptionNamingSymbol()
    {
        Skip.IfNot(OperatingSystem.IsLinux(), "uses the system C library, which is only known on Linux");

        var ex = Assert.Throws<PluginException>(() => NativePluginLoader.Load("libc.so.6"));

        Assert.Equal("Function not found: plugin_create", ex.Message);
    }

    [Fact]
    public void Load___ConfigCannotBeSerialised___ThrowsBeforeLoadingLibrary()
    {
        var config = PluginConfig.Defaults().Set("callback", (Func<int>)(() => 1));
        var path = Path.Combine(AppContext.BaseDirectory, "does-not-exist", MissingLibrary);

        var ex = Assert.Throws<PluginException>(() => NativePluginLoader.Load(path, config));

        Assert.IsType<NotSupportedException>(ex.InnerException);
    }

    private static string RequireLibraryPath()
    {
        var libraryPath = HelloPluginIntegrationTest.FindHelloPlugin();
        Skip.If(libraryPath == null, "hello-plugin not found. Run: cargo build --release -p hello-plugin");
        return libraryPath!;
    }
}
