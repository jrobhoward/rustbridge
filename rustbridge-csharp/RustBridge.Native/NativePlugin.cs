using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace RustBridge.Native;

/// <summary>
/// P/Invoke-based plugin implementation.
/// <para>
/// This implementation uses .NET's P/Invoke to call native plugin functions directly.
/// </para>
/// <para>
/// <b>Thread Safety</b>: This class is thread-safe. The underlying Rust plugin
/// implementation is also thread-safe (Send + Sync), allowing true concurrent execution.
/// <see cref="Dispose"/> may be called while other threads are calling the plugin: it
/// waits for their calls to return before it unloads the library.
/// </para>
/// </summary>
public sealed class NativePlugin : IPlugin
{
    private readonly NativeLibraryHandle _library;
    private readonly IntPtr _handle;
    private readonly LogCallback? _logCallback;
    private readonly GCHandle? _callbackHandle;
    private readonly CallGuard _logCalls;
    private readonly CallGuard _calls = new();

    /// <summary>How long <see cref="Dispose"/> waits for calls in progress to return</summary>
    private static readonly TimeSpan DisposeTimeout = TimeSpan.FromSeconds(5);

    /// <summary>What <c>plugin_get_state</c> returns for a handle the plugin does not know</summary>
    private const byte UnknownHandle = 255;

    // Where Dispose has got to
    private const int Open = 0;
    private const int Closing = 1;
    /// <summary>The plugin refused to stop before tearing anything down: another Dispose may succeed</summary>
    private const int Refused = 2;
    private const int Stopped = 3;
    /// <summary>The plugin returned false after removing itself, and may still be running</summary>
    private const int Abandoned = 4;

    private int _closeState = Open;

    internal NativePlugin(
        NativeLibraryHandle library,
        IntPtr handle,
        LogCallback? logCallback,
        GCHandle? callbackHandle,
        CallGuard logCalls)
    {
        _library = library;
        _handle = handle;
        _logCallback = logCallback;
        _callbackHandle = callbackHandle;
        _logCalls = logCalls;
    }

    /// <inheritdoc/>
    public LifecycleState State
    {
        get
        {
            var call = _calls.Enter();
            if (call < 0)
            {
                return LifecycleState.Stopped;
            }

            byte stateCode;
            try
            {
                stateCode = _library.PluginGetState(_handle);
            }
            finally
            {
                _calls.Exit(call);
            }
            if (stateCode == UnknownHandle)
            {
                // Dispose shut the plugin down while this query was running
                if (_calls.IsClosed)
                {
                    return LifecycleState.Stopped;
                }
                throw new InvalidOperationException("Invalid plugin handle");
            }
            return LifecycleStateExtensions.FromCode(stateCode);
        }
    }

    /// <inheritdoc/>
    public string Call(string typeTag, string request)
    {
        // The plugin would only see the part before it
        if (typeTag.Contains('\0'))
        {
            throw new PluginException(4, "Type tag contains a NUL character");
        }

        var typeTagBytes = Encoding.UTF8.GetBytes(typeTag + '\0');
        var requestBytes = Encoding.UTF8.GetBytes(request);

        var call = EnterOrThrow();
        try
        {
            unsafe
            {
                fixed (byte* typeTagPtr = typeTagBytes)
                fixed (byte* requestPtr = requestBytes)
                {
                    var buffer = _library.PluginCall(
                        _handle,
                        (IntPtr)typeTagPtr,
                        (IntPtr)requestPtr,
                        (nuint)requestBytes.Length
                    );

                    return ParseResultBuffer(buffer);
                }
            }
        }
        finally
        {
            _calls.Exit(call);
        }
    }

    /// <inheritdoc/>
    public TResponse Call<TRequest, TResponse>(string typeTag, TRequest request)
    {
        var requestJson = JsonSerializer.Serialize(request);
        var responseJson = Call(typeTag, requestJson);
        return JsonSerializer.Deserialize<TResponse>(responseJson)
            ?? throw new PluginException("Failed to deserialize response");
    }

    /// <inheritdoc/>
    public void SetLogLevel(LogLevel level)
    {
        var call = EnterOrThrow();
        try
        {
            _library.PluginSetLogLevel(_handle, (byte)level);
        }
        finally
        {
            _calls.Exit(call);
        }
    }

    /// <inheritdoc/>
    public long RejectedRequestCount
    {
        get
        {
            var call = EnterOrThrow();
            try
            {
                return (long)_library.PluginGetRejectedCount(_handle);
            }
            finally
            {
                _calls.Exit(call);
            }
        }
    }

    /// <inheritdoc/>
    public bool HasBinaryTransport => _library.HasBinaryTransport;

    /// <inheritdoc/>
    public TResponse CallRaw<TRequest, TResponse>(int messageId, TRequest request)
        where TRequest : unmanaged, IBinaryStruct
        where TResponse : unmanaged, IBinaryStruct
    {
        if (!HasBinaryTransport)
        {
            throw new PluginException("Binary transport not supported by this plugin");
        }

        // The plugin reads this many bytes from the request, so it must not exceed the struct
        var requestSize = request.ByteSize;
        var structSize = Unsafe.SizeOf<TRequest>();
        if (requestSize < 0 || requestSize > structSize)
        {
            throw new ArgumentException(
                $"Request struct reports {requestSize} bytes but is {structSize} bytes", nameof(request));
        }

        var call = EnterOrThrow();
        try
        {
            unsafe
            {
                // Get pointer to request struct
                var requestPtr = (IntPtr)Unsafe.AsPointer(ref request);

                var response = _library.PluginCallRaw!(
                    _handle,
                    messageId,
                    requestPtr,
                    (nuint)requestSize
                );

                return ParseRawResponse<TResponse>(response);
            }
        }
        finally
        {
            _calls.Exit(call);
        }
    }

    /// <inheritdoc/>
    public byte[] CallRawBytes(int messageId, byte[] request)
    {
        if (!HasBinaryTransport)
        {
            throw new PluginException("Binary transport not supported by this plugin");
        }

        var call = EnterOrThrow();
        try
        {
            unsafe
            {
                fixed (byte* requestPtr = request)
                {
                    var response = _library.PluginCallRaw!(
                        _handle,
                        messageId,
                        (IntPtr)requestPtr,
                        (nuint)request.Length
                    );

                    return ParseRawResponseToBytes(response);
                }
            }
        }
        finally
        {
            _calls.Exit(call);
        }
    }

    private unsafe byte[] ParseRawResponseToBytes(NativeBindings.RbResponse response)
    {
        try
        {
            if (response.ErrorCode != 0)
            {
                var errorMessage = "Unknown error";
                if (response.Data != IntPtr.Zero && response.Len > 0)
                {
                    errorMessage = Marshal.PtrToStringUTF8(response.Data, (int)response.Len) ?? errorMessage;
                }
                throw new PluginException((int)response.ErrorCode, errorMessage);
            }

            if (response.Data == IntPtr.Zero || response.Len == 0)
            {
                return Array.Empty<byte>();
            }

            // Copy response data to managed byte array (no size validation — variable-length)
            var result = new byte[(int)response.Len];
            Marshal.Copy(response.Data, result, 0, (int)response.Len);

            return result;
        }
        finally
        {
            FreeRawResponse(response);
        }
    }

    private unsafe TResponse ParseRawResponse<TResponse>(NativeBindings.RbResponse response)
        where TResponse : unmanaged, IBinaryStruct
    {
        try
        {
            if (response.ErrorCode != 0)
            {
                var errorMessage = "Unknown error";
                if (response.Data != IntPtr.Zero && response.Len > 0)
                {
                    errorMessage = Marshal.PtrToStringUTF8(response.Data, (int)response.Len) ?? errorMessage;
                }
                throw new PluginException((int)response.ErrorCode, errorMessage);
            }

            if (response.Data == IntPtr.Zero || response.Len == 0)
            {
                throw new PluginException("Empty response from raw call");
            }

            var expectedSize = Unsafe.SizeOf<TResponse>();
            if (response.Len != expectedSize)
            {
                throw new PluginException($"Response size mismatch: expected {expectedSize}, got {response.Len}");
            }

            // Copy response data to managed struct
            TResponse result = default;
            var resultPtr = (IntPtr)Unsafe.AsPointer(ref result);
            Buffer.MemoryCopy((void*)response.Data, (void*)resultPtr, expectedSize, expectedSize);

            return result;
        }
        finally
        {
            FreeRawResponse(response);
        }
    }

    private unsafe void FreeRawResponse(NativeBindings.RbResponse response)
    {
        try
        {
            if (_library.RbResponseFree != null)
            {
                var responsePtr = (IntPtr)Unsafe.AsPointer(ref response);
                _library.RbResponseFree(responsePtr);
            }
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Warning: Failed to free raw response: {ex.Message}");
        }
    }

    /// <summary>
    /// Shut the plugin down and unload its library.
    /// </summary>
    /// <remarks>
    /// Calls are refused from the first <c>Dispose</c> on. Calls in progress on other threads
    /// finish or fail, and the library is unloaded once they have returned; if they have not
    /// returned within 5 seconds, or the plugin's log callback is still running, the library is
    /// left loaded. A plugin refuses to stop when <c>Dispose</c> is called on one of its own
    /// threads, for example from a log callback on a worker: the plugin keeps running and its
    /// library stays loaded. Calling <c>Dispose</c> again from another thread tries again.
    /// </remarks>
    public void Dispose()
    {
        _calls.Close();
        // One Dispose at a time, even when several threads call it at once; a refused one may be tried again
        if (Interlocked.CompareExchange(ref _closeState, Closing, Open) != Open
            && Interlocked.CompareExchange(ref _closeState, Closing, Refused) != Refused)
        {
            return;
        }

        var stopped = false;
        try
        {
            stopped = _library.PluginShutdown(_handle);
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Warning: Exception during plugin shutdown: {ex.Message}");
        }
        if (!stopped)
        {
            // The plugin may still be running code in the library, for example when this was
            // called from a log callback on one of its threads, which the plugin refuses. If its
            // handle is still known, nothing was torn down and a later Dispose may succeed
            var refused = StateCode() != UnknownHandle;
            Volatile.Write(ref _closeState, refused ? Refused : Abandoned);
            Console.Error.WriteLine(refused
                ? "Warning: Plugin refused to stop, probably because Dispose was called on one of its own threads; " +
                  "leaving the plugin's library loaded until Dispose is called again from another thread"
                : "Warning: Plugin shutdown returned false; leaving the plugin's library loaded");
            return;
        }
        Volatile.Write(ref _closeState, Stopped);

        // plugin_shutdown waits 5 seconds for running log callbacks, except on this thread, where they
        // cannot end before it returns. The delegate must not be freed while one is running
        if (_logCalls.InProgress() != 0)
        {
            Console.Error.WriteLine(
                "Warning: The plugin's log callback is still running after Dispose; leaving the plugin's library loaded");
            return;
        }

        // Calls in progress may still be running library code, which may call the log
        // callback: free the delegate and unload the library only once they have returned
        if (_calls.AwaitIdle(DisposeTimeout))
        {
            _callbackHandle?.Free();
            _library.Dispose();
        }
        else
        {
            Console.Error.WriteLine(
                $"Warning: {_calls.InProgress()} call(s) still in progress {DisposeTimeout.TotalSeconds} s " +
                "after Dispose; leaving the plugin's library loaded");
        }
    }

    /// <summary>The plugin's state code, or <see cref="UnknownHandle"/> if it cannot be read</summary>
    private byte StateCode()
    {
        try
        {
            return _library.PluginGetState(_handle);
        }
        catch (Exception)
        {
            return UnknownHandle;
        }
    }

    /// <summary>Whether the plugin's library is still loaded (for tests)</summary>
    internal bool IsLibraryLoaded => _library.IsLoaded;

    /// <summary>The plugin's calls in progress (for tests)</summary>
    internal CallGuard Calls => _calls;

    // Errors from before the handler runs, and panics, are plain text. Others are in an envelope.
    private static string GetErrorMessage(string response)
    {
        if (response.StartsWith('{'))
        {
            try
            {
                return ResponseEnvelope.FromJson(response).ErrorMessage ?? response;
            }
            catch (Exception e) when (e is System.Text.Json.JsonException or PluginException)
            {
                // Plain text that looks like JSON
            }
        }
        return response;
    }

    private string ParseResultBuffer(NativeBindings.FfiBuffer buffer)
    {
        try
        {
            if (buffer.ErrorCode != 0)
            {
                var errorMessage = "Unknown error";
                if (buffer.Data != IntPtr.Zero && buffer.Len > 0)
                {
                    errorMessage = GetErrorMessage(Marshal.PtrToStringUTF8(buffer.Data, (int)buffer.Len));
                }
                throw new PluginException((int)buffer.ErrorCode, errorMessage);
            }

            if (buffer.Data == IntPtr.Zero || buffer.Len == 0)
            {
                return "null";
            }

            var responseJson = Marshal.PtrToStringUTF8(buffer.Data, (int)buffer.Len)
                ?? throw new PluginException("Failed to read response");

            var envelope = ResponseEnvelope.FromJson(responseJson);
            if (!envelope.IsSuccess)
            {
                throw envelope.ToException();
            }

            return envelope.GetPayloadJson();
        }
        finally
        {
            FreeBuffer(buffer);
        }
    }

    private void FreeBuffer(NativeBindings.FfiBuffer buffer)
    {
        try
        {
            unsafe
            {
                // We need to pass a pointer to the buffer struct
                var bufferPtr = (IntPtr)(&buffer);
                _library.PluginFreeBuffer(bufferPtr);
            }
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Warning: Failed to free buffer: {ex.Message}");
        }
    }

    /// <summary>
    /// Start a call that uses the library, or throw if the plugin is disposed.
    /// </summary>
    /// <returns>The index to pass to <see cref="CallGuard.Exit"/> when the call returns</returns>
    private int EnterOrThrow()
    {
        var call = _calls.Enter();
        if (call < 0)
        {
            throw new ObjectDisposedException(nameof(NativePlugin), "Plugin has been closed");
        }
        return call;
    }
}
