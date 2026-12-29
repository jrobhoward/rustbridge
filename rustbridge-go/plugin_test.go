package rustbridge

import (
	"encoding/json"
	"errors"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"unsafe"
)

func TestLoad___DefaultConfig___StateIsActive(t *testing.T) {
	plugin := loadTestPlugin(t)

	state := plugin.State()

	if state != StateActive {
		t.Errorf("State() = %s, want Active", state)
	}
}

func TestCall___EchoMessage___ReturnsResponse(t *testing.T) {
	plugin := loadTestPlugin(t)

	response, err := plugin.Call("echo", `{"message": "Hello from Go!"}`)

	if err != nil {
		t.Fatalf("Call error: %v", err)
	}

	var result map[string]any
	if err := json.Unmarshal([]byte(response), &result); err != nil {
		t.Fatalf("json.Unmarshal error: %v", err)
	}

	if result["message"] != "Hello from Go!" {
		t.Errorf("message = %v", result["message"])
	}
	if result["length"] != float64(14) {
		t.Errorf("length = %v, want 14", result["length"])
	}
}

func TestCall___Greet___ReturnsGreeting(t *testing.T) {
	plugin := loadTestPlugin(t)

	response, err := plugin.Call("greet", `{"name": "Gopher"}`)

	if err != nil {
		t.Fatalf("Call error: %v", err)
	}

	var result map[string]any
	if err := json.Unmarshal([]byte(response), &result); err != nil {
		t.Fatalf("json.Unmarshal error: %v", err)
	}

	greeting, ok := result["greeting"].(string)
	if !ok {
		t.Fatal("greeting is not a string")
	}
	if !strings.Contains(greeting, "Gopher") {
		t.Errorf("greeting = %q, does not contain 'Gopher'", greeting)
	}
}

func TestCall___MathAdd___ReturnsSum(t *testing.T) {
	plugin := loadTestPlugin(t)

	response, err := plugin.Call("math.add", `{"a": 10, "b": 32}`)

	if err != nil {
		t.Fatalf("Call error: %v", err)
	}

	var result map[string]any
	if err := json.Unmarshal([]byte(response), &result); err != nil {
		t.Fatalf("json.Unmarshal error: %v", err)
	}

	if result["result"] != float64(42) {
		t.Errorf("result = %v, want 42", result["result"])
	}
}

func TestCall___UserCreate___ReturnsUserId(t *testing.T) {
	plugin := loadTestPlugin(t)

	response, err := plugin.Call("user.create", `{"username": "go_user", "email": "go@example.com"}`)

	if err != nil {
		t.Fatalf("Call error: %v", err)
	}

	var result map[string]any
	if err := json.Unmarshal([]byte(response), &result); err != nil {
		t.Fatalf("json.Unmarshal error: %v", err)
	}

	userId, ok := result["user_id"].(string)
	if !ok || userId == "" {
		t.Errorf("user_id = %v", result["user_id"])
	}

	createdAt, ok := result["created_at"].(string)
	if !ok || createdAt == "" {
		t.Errorf("created_at = %v", result["created_at"])
	}
}

func TestCall___UnknownType___ReturnsErrorCode6(t *testing.T) {
	plugin := loadTestPlugin(t)

	_, err := plugin.Call("nonexistent", `{}`)

	if err == nil {
		t.Fatal("expected error for unknown type_tag")
	}

	pe, ok := IsPluginError(err)
	if !ok {
		t.Fatalf("expected PluginError, got %T: %v", err, err)
	}
	if pe.Code != ErrorCodeUnknownMessageType {
		t.Errorf("Code = %d (%s), want %d (UnknownMessageType)", pe.Code, pe.Code, ErrorCodeUnknownMessageType)
	}
}

func TestCall___TypeTagWithNul___ReturnsErrorCode4(t *testing.T) {
	plugin := loadTestPlugin(t)

	for _, typeTag := range []string{"echo\x00", "echo\x00.admin", "\x00echo"} {
		_, err := plugin.Call(typeTag, `{"message": "x"}`)

		pe, ok := IsPluginError(err)
		if !ok {
			t.Fatalf("Call(%q): expected PluginError, got %T: %v", typeTag, err, err)
		}
		if pe.Code != ErrorCodeConfigError || pe.Message != "Type tag contains a NUL character" {
			t.Errorf("Call(%q): error = %v", typeTag, pe)
		}
	}
}

func TestLoad___PathWithNul___ReturnsError(t *testing.T) {
	path := findHelloPlugin(t) + "\x00.txt"

	plugin, err := Load(path)

	if err == nil {
		plugin.Close()
		t.Fatalf("Load(%q) succeeded", path)
	}
}

func TestCall___PlainTextError___KeepsCodeAndMessage(t *testing.T) {
	plugin := loadTestPlugin(t)

	_, err := plugin.Call("\xff", `{}`)

	pe, ok := IsPluginError(err)
	if !ok {
		t.Fatalf("expected PluginError, got %T: %v", err, err)
	}
	if pe.Code != ErrorCodeConfigError || pe.Message != "Invalid type tag encoding" {
		t.Errorf("got code %d, message %q", pe.Code, pe.Message)
	}
}

func TestCall___AfterClose___ReturnsError(t *testing.T) {
	plugin := loadTestPlugin(t)
	plugin.Close()

	_, err := plugin.Call("echo", `{"message": "test"}`)

	if err == nil {
		t.Fatal("expected error after Close")
	}
}

func TestCall___ConcurrentCalls___AllSucceed(t *testing.T) {
	plugin := loadTestPlugin(t)

	var wg sync.WaitGroup
	var failures atomic.Int64
	goroutines := 10
	callsPerGoroutine := 100

	for i := 0; i < goroutines; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for j := 0; j < callsPerGoroutine; j++ {
				_, err := plugin.Call("echo", `{"message": "concurrent"}`)
				if err != nil {
					failures.Add(1)
				}
			}
		}()
	}

	wg.Wait()

	if f := failures.Load(); f > 0 {
		t.Errorf("%d/%d calls failed", f, goroutines*callsPerGoroutine)
	}
}

func TestSetLogLevel___ChangesLevel___NoError(t *testing.T) {
	plugin := loadTestPlugin(t)

	plugin.SetLogLevel(LogLevelDebug)
	plugin.SetLogLevel(LogLevelError)
	plugin.SetLogLevel(LogLevelInfo)
}

func TestCall___HandlerPanics___ReturnsInternalErrorAndPluginFailed(t *testing.T) {
	plugin := loadTestPlugin(t)

	_, err := plugin.Call("test.panic", "{}")

	var pluginErr *PluginError
	if !errors.As(err, &pluginErr) {
		t.Fatalf("expected a PluginError, got %v", err)
	}
	if pluginErr.Code != ErrorCodeInternal {
		t.Errorf("expected error code %d, got %d", ErrorCodeInternal, pluginErr.Code)
	}
	if state := plugin.State(); state != StateFailed {
		t.Errorf("expected state Failed, got %v", state)
	}
	if _, err := plugin.Call("echo", `{"message": "after"}`); err == nil {
		t.Error("call succeeded after the plugin failed")
	}
}

func TestClose___AfterShutdown___StateIsStopped(t *testing.T) {
	path := findHelloPlugin(t)
	plugin, err := Load(path)
	if err != nil {
		t.Fatalf("Load failed: %v", err)
	}

	plugin.Close()

	state := plugin.State()
	if state != StateStopped {
		t.Errorf("State() = %s, want Stopped", state)
	}
}

// echoLogMessage is logged by the hello-plugin at debug level for every echo call.
const echoLogMessage = "Handling echo request"

func TestLoad___WithLogHandler___ReceivesLogMessages(t *testing.T) {
	var mu sync.Mutex
	var messages []string
	handler := func(level LogLevel, target string, message string) {
		mu.Lock()
		defer mu.Unlock()
		messages = append(messages, message)
	}
	plugin := loadTestPlugin(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler))

	if _, err := plugin.Call("echo", `{"message": "trigger log"}`); err != nil {
		t.Fatalf("Call error: %v", err)
	}

	mu.Lock()
	defer mu.Unlock()
	if !slices.ContainsFunc(messages, func(m string) bool { return strings.Contains(m, echoLogMessage) }) {
		t.Fatalf("handler received %q, want a message containing %q", messages, echoLogMessage)
	}
}

func TestLoad___LogHandlerPanics___CallSucceedsAndLaterMessagesArrive(t *testing.T) {
	var panicked atomic.Bool
	var later atomic.Int64
	handler := func(level LogLevel, target string, message string) {
		if !panicked.Swap(true) {
			panic("log handler failure")
		}
		if strings.Contains(message, echoLogMessage) {
			later.Add(1)
		}
	}
	plugin := loadTestPlugin(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler))

	if _, err := plugin.Call("echo", `{"message": "first"}`); err != nil {
		t.Fatalf("Call after the handler panicked: %v", err)
	}
	if _, err := plugin.Call("echo", `{"message": "second"}`); err != nil {
		t.Fatalf("second Call error: %v", err)
	}

	if later.Load() == 0 {
		t.Fatal("no message arrived after the handler panicked")
	}
}

func TestLoad___LoadCloseLoopWithLogHandler___EachCycleReceivesMessages(t *testing.T) {
	for cycle := 0; cycle < 5; cycle++ {
		var received atomic.Int64
		handler := func(level LogLevel, target string, message string) {
			if strings.Contains(message, echoLogMessage) {
				received.Add(1)
			}
		}
		plugin := loadWithoutCleanup(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler))

		if _, err := plugin.Call("echo", `{"message": "cycle"}`); err != nil {
			t.Fatalf("cycle %d: Call error: %v", cycle, err)
		}
		if err := plugin.Close(); err != nil {
			t.Fatalf("cycle %d: Close error: %v", cycle, err)
		}

		if received.Load() == 0 {
			t.Fatalf("cycle %d: handler received no messages", cycle)
		}
	}
}

// growStack recurses with a large frame, so that the goroutine running it
// must grow its stack and copy every frame below it.
//
//go:noinline
func growStack(depth int) byte {
	var pad [1024]byte
	pad[depth%len(pad)] = byte(depth)
	if depth == 0 {
		return pad[0]
	}
	return growStack(depth-1) + pad[depth%len(pad)]
}

// The plugin handle was once an unsafe.Pointer holding a small integer. When
// a log handler grows the calling goroutine's stack during a call, the runtime
// copies the call's frames and can stop with "invalid pointer found on stack".
func TestCall___LogHandlerGrowsStack___DoesNotCrash(t *testing.T) {
	var grown atomic.Int64
	handler := func(level LogLevel, target string, message string) {
		if strings.Contains(message, echoLogMessage) {
			growStack(512)
			grown.Add(1)
		}
	}
	plugin := loadTestPlugin(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler))

	for i := 0; i < 3; i++ {
		if _, err := plugin.Call("echo", `{"message": "grow"}`); err != nil {
			t.Fatalf("Call error: %v", err)
		}
	}

	if grown.Load() == 0 {
		t.Fatal("log handler did not run")
	}
}

func TestCallTyped___EchoMessage___UnmarshalsResponse(t *testing.T) {
	plugin := loadTestPlugin(t)

	type EchoRequest struct {
		Message string `json:"message"`
	}
	type EchoResponse struct {
		Message string `json:"message"`
		Length  int    `json:"length"`
	}

	var resp EchoResponse
	err := plugin.CallTyped("echo", &EchoRequest{Message: "typed call"}, &resp)

	if err != nil {
		t.Fatalf("CallTyped error: %v", err)
	}
	if resp.Message != "typed call" {
		t.Errorf("Message = %q", resp.Message)
	}
	if resp.Length != 10 {
		t.Errorf("Length = %d, want 10", resp.Length)
	}
}

func TestRejectedRequestCount___DefaultConfig___ReturnsZero(t *testing.T) {
	plugin := loadTestPlugin(t)

	count := plugin.RejectedRequestCount()

	if count != 0 {
		t.Errorf("RejectedRequestCount() = %d, want 0", count)
	}
}

func TestRejectedRequestCount___LowLimit___IncrementsUnderContention(t *testing.T) {
	plugin := loadTestPlugin(t, WithMaxConcurrentOps(1))
	var errorCount atomic.Int64
	var holderDone atomic.Bool
	var wg sync.WaitGroup

	// A slow call holds the only permit while echo calls are made, so some are rejected
	// however the goroutines are scheduled. If the slow call is the one rejected, that counts too.
	wg.Add(1)
	go func() {
		defer wg.Done()
		defer holderDone.Store(true)
		if _, err := plugin.Call("test.sleep", `{"duration_ms": 300}`); err != nil {
			errorCount.Add(1)
		}
	}()
	for !holderDone.Load() {
		if _, err := plugin.Call("echo", `{"message": "flood"}`); err != nil {
			errorCount.Add(1)
		}
		time.Sleep(time.Millisecond)
	}
	wg.Wait()

	rejected := plugin.RejectedRequestCount()
	errors := errorCount.Load()

	if rejected == 0 {
		t.Errorf("RejectedRequestCount() = 0, expected > 0 with max_concurrent_ops=1 and a call holding the permit")
	}
	if rejected != uint64(errors) {
		t.Errorf("RejectedRequestCount() = %d, error count = %d, expected equal", rejected, errors)
	}
}

func TestHasBinaryTransport___HelloPlugin___ReturnsTrue(t *testing.T) {
	plugin := loadTestPlugin(t)

	if !plugin.HasBinaryTransport() {
		t.Error("HasBinaryTransport() = false, want true")
	}
}

func TestCallRaw___AfterClose___ReturnsError(t *testing.T) {
	path := findHelloPlugin(t)
	plugin, err := Load(path)
	if err != nil {
		t.Fatalf("Load failed: %v", err)
	}
	plugin.Close()

	req := NewSmallRequest("test_key", 0)
	_, err = plugin.CallRaw(MsgBenchSmall, unsafe.Pointer(&req), int(unsafe.Sizeof(req)))

	if err == nil {
		t.Fatal("expected error after Close")
	}
}

func TestClose___CalledTwice___ReturnsNilSecondTime(t *testing.T) {
	path := findHelloPlugin(t)
	plugin, err := Load(path)
	if err != nil {
		t.Fatalf("Load failed: %v", err)
	}

	err1 := plugin.Close()
	err2 := plugin.Close()

	if err1 != nil {
		t.Errorf("first Close() returned error: %v", err1)
	}
	if err2 != nil {
		t.Errorf("second Close() returned error: %v", err2)
	}
}

func TestLoad___UnserializableConfig___ReturnsErrorAndKeepsLogHandler(t *testing.T) {
	var original, replacement atomic.Int64
	plugin := loadTestPlugin(t, WithLogLevel(LogLevelDebug), WithLogHandler(func(level LogLevel, target string, message string) {
		if strings.Contains(message, echoLogMessage) {
			original.Add(1)
		}
	}))

	_, err := Load(findHelloPlugin(t),
		WithLogHandler(func(level LogLevel, target string, message string) { replacement.Add(1) }),
		WithData("unserializable", func() {}))

	if err == nil {
		t.Fatal("Load with a config that cannot be serialised succeeded")
	}
	if _, err := plugin.Call("echo", `{"message": "after failed load"}`); err != nil {
		t.Fatalf("Call error: %v", err)
	}
	if replacement.Load() != 0 {
		t.Errorf("failed Load replaced the log handler: replacement received %d messages", replacement.Load())
	}
	if original.Load() == 0 {
		t.Error("the existing log handler received no messages after the failed Load")
	}
}

func TestLoad___InitFails___KeepsExistingLogHandler(t *testing.T) {
	var original, replacement atomic.Int64
	plugin := loadTestPlugin(t, WithLogLevel(LogLevelDebug), WithLogHandler(func(level LogLevel, target string, message string) {
		if strings.Contains(message, echoLogMessage) {
			original.Add(1)
		}
	}))

	_, err := Load(findHelloPlugin(t), WithWorkerThreads(-1),
		WithLogHandler(func(level LogLevel, target string, message string) { replacement.Add(1) }))

	if err == nil {
		t.Fatal("Load with a config the plugin rejects succeeded")
	}
	if _, err := plugin.Call("echo", `{"message": "after failed load"}`); err != nil {
		t.Fatalf("Call error: %v", err)
	}
	if replacement.Load() != 0 {
		t.Errorf("failed Load replaced the log handler: replacement received %d messages", replacement.Load())
	}
	if original.Load() == 0 {
		t.Error("the existing log handler received no messages after the failed Load")
	}
}
