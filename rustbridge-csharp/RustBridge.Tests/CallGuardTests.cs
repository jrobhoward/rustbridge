using RustBridge.Native;

namespace RustBridge.Tests;

/// <summary>
/// Tests for <see cref="CallGuard"/>, which lets <see cref="NativePlugin.Dispose"/> wait
/// for calls on other threads before it unloads the library.
/// </summary>
public class CallGuardTests
{
    [Fact]
    public void Enter___AfterClose___IsRefused()
    {
        var guard = new CallGuard();
        guard.Close();

        var call = guard.Enter();

        Assert.Equal(-1, call);
        Assert.Equal(0, guard.InProgress());
    }

    [Fact]
    public void Close___Twice___OnlyFirstReturnsTrue()
    {
        var guard = new CallGuard();

        var first = guard.Close();
        var second = guard.Close();

        Assert.True(first);
        Assert.False(second);
    }

    [Fact]
    public void Close___FromManyThreadsAtOnce___ExactlyOneReturnsTrue()
    {
        var guard = new CallGuard();
        using var start = new ManualResetEventSlim();
        var firsts = 0;
        var threads = Enumerable.Range(0, 8).Select(_ => new Thread(() =>
        {
            start.Wait();
            if (guard.Close())
            {
                Interlocked.Increment(ref firsts);
            }
        })).ToList();
        threads.ForEach(t => t.Start());

        start.Set();
        threads.ForEach(t => t.Join());

        Assert.Equal(1, firsts);
    }

    [Fact]
    public void AwaitIdle___CallInProgressOnAnotherThread___WaitsUntilItExits()
    {
        var guard = new CallGuard();
        using var entered = new ManualResetEventSlim();
        var exitedAt = 0L;
        var caller = new Thread(() =>
        {
            var call = guard.Enter();
            entered.Set();
            Thread.Sleep(200);
            Interlocked.Exchange(ref exitedAt, Environment.TickCount64);
            guard.Exit(call);
        });
        caller.Start();
        entered.Wait();
        guard.Close();

        var idle = guard.AwaitIdle(TimeSpan.FromSeconds(5));
        var returnedAt = Environment.TickCount64;
        caller.Join();

        Assert.True(idle);
        Assert.NotEqual(0, Interlocked.Read(ref exitedAt));
        Assert.True(returnedAt >= Interlocked.Read(ref exitedAt));
    }

    [Fact]
    public void AwaitIdle___CallNeverExits___TimesOut()
    {
        var guard = new CallGuard();
        guard.Enter();
        guard.Close();

        var idle = guard.AwaitIdle(TimeSpan.FromMilliseconds(100));

        Assert.False(idle);
        Assert.Equal(1, guard.InProgress());
    }

    [Fact]
    public void EnterAndClose___RacingOnManyThreads___NoCallAdmittedAfterIdle()
    {
        for (var round = 0; round < 200; round++)
        {
            var guard = new CallGuard();
            var admittedAfterIdle = 0;
            var idleSeen = 0;
            using var start = new ManualResetEventSlim();
            var callers = Enumerable.Range(0, 4).Select(_ => new Thread(() =>
            {
                start.Wait();
                while (true)
                {
                    var call = guard.Enter();
                    if (call < 0)
                    {
                        return;
                    }
                    if (Volatile.Read(ref idleSeen) != 0)
                    {
                        Interlocked.Increment(ref admittedAfterIdle);
                    }
                    guard.Exit(call);
                }
            })).ToList();
            callers.ForEach(t => t.Start());

            start.Set();
            Thread.SpinWait(1000);
            guard.Close();
            var idle = guard.AwaitIdle(TimeSpan.FromSeconds(5));
            Volatile.Write(ref idleSeen, 1);
            callers.ForEach(t => t.Join());

            Assert.True(idle);
            Assert.Equal(0, admittedAfterIdle);
        }
    }
}
