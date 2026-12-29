package rustbridge

import (
	"encoding/json"
	"errors"
	"log"
	"os"
	"strings"
	"sync/atomic"
)

// unknownHandle is what plugin_get_state returns for a handle the plugin does not know.
const unknownHandle = 255

// Where Close has got to, in Plugin.closeState.
const (
	closeOpen int32 = iota
	closeClosing
	// The plugin refused to stop before tearing anything down: another Close may succeed.
	closeRefused
	closeStopped
	// The plugin returned false after removing itself, and may still be running.
	closeAbandoned
)

// Plugin represents a loaded and initialized rustbridge plugin.
// All methods are safe for concurrent use from multiple goroutines.
type Plugin struct {
	lib *nativeLibrary
	// handle is the plugin's small-integer handle. It is not a pointer, so it
	// is not an unsafe.Pointer: see the note on the trampolines in ffi.go.
	handle     uintptr
	calls      callGuard
	closeState atomic.Int32
	cleanupDir string
}

// Call sends a JSON request to the plugin and returns the response payload as a JSON string.
func (p *Plugin) Call(typeTag string, request string) (string, error) {
	// The plugin would only see the part before it
	if strings.IndexByte(typeTag, 0) >= 0 {
		return "", &PluginError{Code: ErrorCodeConfigError, Message: "Type tag contains a NUL character"}
	}

	if !p.calls.enter() {
		return "", errors.New("plugin is closed")
	}
	defer p.calls.exit()

	data, errCode, err := ffiCall(p.lib.fnCall, p.lib.fnFreeBuffer, p.handle, typeTag, request)
	if err != nil {
		return "", err
	}

	if len(data) == 0 {
		if errCode != 0 {
			return "", &PluginError{Code: ErrorCode(errCode), Message: "empty error response"}
		}
		return "", &PluginError{Code: ErrorCodeInternal, Message: "empty response"}
	}

	env, err := parseResponseEnvelope(data)
	if err != nil {
		if errCode != 0 {
			// Errors from before the handler runs, and panics, are plain text
			return "", &PluginError{Code: ErrorCode(errCode), Message: string(data)}
		}
		return "", err
	}

	if !env.IsSuccess() {
		return "", env.ToError()
	}

	return env.PayloadJSON(), nil
}

// CallTyped marshals the request to JSON, calls the plugin, and unmarshals the response.
func (p *Plugin) CallTyped(typeTag string, request any, response any) error {
	reqJSON, err := json.Marshal(request)
	if err != nil {
		return &PluginError{Code: ErrorCodeSerializationError, Message: "failed to marshal request: " + err.Error()}
	}

	respJSON, err := p.Call(typeTag, string(reqJSON))
	if err != nil {
		return err
	}

	if err := json.Unmarshal([]byte(respJSON), response); err != nil {
		return &PluginError{Code: ErrorCodeSerializationError, Message: "failed to unmarshal response: " + err.Error()}
	}

	return nil
}

// State returns the current lifecycle state of the plugin.
func (p *Plugin) State() LifecycleState {
	if !p.calls.enter() {
		return StateStopped
	}
	defer p.calls.exit()

	code := ffiGetState(p.lib.fnGetState, p.handle)
	if code == unknownHandle && p.calls.isClosed() {
		// A Close on another goroutine shut the plugin down during the query
		return StateStopped
	}
	return LifecycleState(code)
}

// SetLogLevel changes the plugin's log level.
func (p *Plugin) SetLogLevel(level LogLevel) {
	if !p.calls.enter() {
		return
	}
	defer p.calls.exit()

	ffiSetLogLevel(p.lib.fnSetLogLevel, p.handle, uint8(level))
}

// RejectedRequestCount returns the number of requests rejected due to concurrency limits.
func (p *Plugin) RejectedRequestCount() uint64 {
	if !p.calls.enter() {
		return 0
	}
	defer p.calls.exit()

	return ffiGetRejectedCount(p.lib.fnGetRejectedCount, p.handle)
}

// HasBinaryTransport returns true if the plugin supports binary transport.
func (p *Plugin) HasBinaryTransport() bool {
	if p.calls.isClosed() {
		return false
	}

	return p.lib.hasBinaryTransport()
}

// Close shuts down the plugin and releases all resources.
// It is safe to call Close multiple times, and from several goroutines; calls
// are refused from the first Close on. Calls in progress on other goroutines
// may finish, and Close waits for them to return before it unloads the
// library, for up to 5 seconds. After that, for example when Close is called
// from a log handler during a call, it leaves the library loaded and logs a
// warning.
// If the plugin does not stop, for example when Close is called from a log
// handler on one of the plugin's own threads, Close returns an error and
// leaves the library loaded. Calling Close again from another goroutine then
// tries again; otherwise only the first Close does anything.
// Close implements io.Closer.
func (p *Plugin) Close() error {
	p.calls.close()
	// One Close at a time; a refused one may be tried again
	if !p.closeState.CompareAndSwap(closeOpen, closeClosing) &&
		!p.closeState.CompareAndSwap(closeRefused, closeClosing) {
		return nil
	}

	if !ffiShutdown(p.lib.fnShutdown, p.handle) {
		// The plugin may still be running code in the library, for example when
		// Close was called from a log handler on one of its threads, which the
		// plugin refuses. If its handle is still known, nothing was torn down
		// and a later Close may succeed
		if ffiGetState(p.lib.fnGetState, p.handle) != unknownHandle {
			p.closeState.Store(closeRefused)
			return errors.New("plugin refused to stop, probably because Close was called on one of its own " +
				"threads; leaving the plugin's library loaded until Close is called again from another goroutine")
		}
		p.closeState.Store(closeAbandoned)
		return errors.New("plugin shutdown returned false; leaving the plugin's library loaded")
	}
	p.closeState.Store(closeStopped)

	// Calls in progress may still be running library code: unload it only once they have returned
	if !p.calls.awaitIdle(closeTimeout) {
		log.Printf("rustbridge: %d call(s) still in progress %v after Close; leaving the plugin's library loaded",
			p.calls.inProgress(), closeTimeout)
		return nil
	}
	p.lib.close()

	if p.cleanupDir != "" {
		os.RemoveAll(p.cleanupDir)
	}

	return nil
}
