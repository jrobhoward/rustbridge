namespace RustBridge.Native;

/// <summary>
/// Counts a plugin's calls in progress, so that disposing it can wait for them before
/// unloading its library.
/// <para>
/// Each thread counts its calls in a slot of its own, on its own cache line, so calls on
/// several threads do not write the same memory. A lock or a single shared counter would
/// make every call write memory that every other thread writes. <c>rustbridge-ffi</c>
/// counts the readers of its handle table the same way, and so does the Java binding's
/// <c>CallGuard</c> (see <c>docs/CALL_SCALING.md</c>).
/// </para>
/// <para>
/// A call increments its slot and then reads <c>_closed</c>; closing sets <c>_closed</c>
/// and then reads the slots. The increment and the set are <see cref="Interlocked"/>
/// operations, which are full fences, so either the call sees that the plugin is closed,
/// or closing sees the call.
/// </para>
/// <para>
/// Another guard counts the running calls to the plugin's log callback. It is never closed.
/// </para>
/// </summary>
internal sealed class CallGuard
{
    /// <summary>Slots; more threads than this share slots, which is correct but slower</summary>
    private const int Slots = 64;

    /// <summary>Longs per slot: 128 bytes, so neighbouring slots never share a cache line</summary>
    private const int Stride = 16;

    private static int s_nextSlot;

    /// <summary>This thread's slot, the same for every plugin; 0 until assigned</summary>
    [ThreadStatic]
    private static int t_slot;

    /// <summary>Calls in progress, at index slot * Stride; slot 0 and the last are padding</summary>
    private readonly long[] _active = new long[(Slots + 2) * Stride];

    private int _closed;

    /// <summary>
    /// Start a call.
    /// </summary>
    /// <returns>The index to pass to <see cref="Exit"/>, or -1 if the plugin is closed</returns>
    public int Enter()
    {
        // A closed plugin takes no new calls, so do not count one that will leave at once:
        // threads polling a closed plugin would otherwise keep AwaitIdle from reaching zero
        if (Volatile.Read(ref _closed) != 0)
        {
            return -1;
        }

        var slot = t_slot;
        if (slot == 0)
        {
            slot = ((Interlocked.Increment(ref s_nextSlot) - 1) & (Slots - 1)) + 1;
            t_slot = slot;
        }
        var index = slot * Stride;
        Interlocked.Increment(ref _active[index]);
        if (Volatile.Read(ref _closed) != 0)
        {
            Interlocked.Decrement(ref _active[index]);
            return -1;
        }
        return index;
    }

    /// <summary>
    /// End a call started by <see cref="Enter"/>.
    /// </summary>
    /// <param name="index">The index <see cref="Enter"/> returned</param>
    public void Exit(int index)
    {
        Interlocked.Decrement(ref _active[index]);
    }

    /// <summary>
    /// Refuse new calls.
    /// </summary>
    /// <returns>True for the first close, false if already closed</returns>
    public bool Close()
    {
        return Interlocked.CompareExchange(ref _closed, 1, 0) == 0;
    }

    /// <summary>Whether <see cref="Close"/> has been called</summary>
    public bool IsClosed => Volatile.Read(ref _closed) != 0;

    /// <summary>
    /// Wait for calls in progress to end, after <see cref="Close"/>.
    /// </summary>
    /// <param name="timeout">How long to wait</param>
    /// <returns>True if no call is in progress, false if the wait timed out</returns>
    public bool AwaitIdle(TimeSpan timeout)
    {
        var deadline = Environment.TickCount64 + (long)timeout.TotalMilliseconds;
        var spin = new SpinWait();
        while (InProgress() != 0)
        {
            if (Environment.TickCount64 > deadline)
            {
                return false;
            }
            spin.SpinOnce(sleep1Threshold: 20);
        }
        return true;
    }

    /// <summary>Calls in progress, including any that will see the plugin closed and leave</summary>
    public long InProgress()
    {
        long total = 0;
        for (var slot = 1; slot <= Slots; slot++)
        {
            total += Interlocked.Read(ref _active[slot * Stride]);
        }
        return total;
    }
}
