package rustbridge

import (
	"errors"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestCallGuard___EnterAfterClose___IsRefused(t *testing.T) {
	var g callGuard
	g.close()

	entered := g.enter()

	if entered {
		t.Fatal("enter succeeded after close")
	}
	if n := g.inProgress(); n != 0 {
		t.Fatalf("%d calls in progress after a refused enter", n)
	}
}

func TestCallGuard___CloseFromManyGoroutines___ExactlyOneFirst(t *testing.T) {
	var g callGuard
	var firsts atomic.Int64
	var wg sync.WaitGroup
	start := make(chan struct{})
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			if g.close() {
				firsts.Add(1)
			}
		}()
	}

	close(start)
	wg.Wait()

	if n := firsts.Load(); n != 1 {
		t.Fatalf("%d closes returned true, want 1", n)
	}
}

func TestCallGuard___AwaitIdle___WaitsForCallInProgress(t *testing.T) {
	var g callGuard
	g.enter()
	var exited atomic.Bool
	go func() {
		time.Sleep(100 * time.Millisecond)
		exited.Store(true)
		g.exit()
	}()
	g.close()

	idle := g.awaitIdle(5 * time.Second)

	if !idle {
		t.Fatal("awaitIdle timed out")
	}
	if !exited.Load() {
		t.Fatal("awaitIdle returned before the call exited")
	}
}

func TestCallGuard___AwaitIdle___TimesOutIfCallNeverExits(t *testing.T) {
	var g callGuard
	g.enter()
	g.close()

	idle := g.awaitIdle(50 * time.Millisecond)

	if idle {
		t.Fatal("awaitIdle reported idle with a call in progress")
	}
}

// shortCloseTimeout makes Close give up quickly for the length of a test.
func shortCloseTimeout(t *testing.T) {
	t.Helper()
	saved := closeTimeout
	closeTimeout = 200 * time.Millisecond
	t.Cleanup(func() { closeTimeout = saved })
}

// loadWithoutCleanup loads the test plugin without closing it when the test
// ends: after a deadlock that Close would block too, and hang the test run.
func loadWithoutCleanup(t *testing.T, opts ...Option) *Plugin {
	t.Helper()
	plugin, err := Load(findHelloPlugin(t), opts...)
	if err != nil {
		t.Fatalf("Load failed: %v", err)
	}
	return plugin
}

// within fails the test if f does not return in time, as a deadlock would not.
func within(t *testing.T, d time.Duration, what string, f func()) {
	t.Helper()
	done := make(chan struct{})
	go func() {
		defer close(done)
		f()
	}()
	select {
	case <-done:
	case <-time.After(d):
		t.Fatalf("%s did not return within %v", what, d)
	}
}

func TestClose___FromLogHandlerDuringCall___DoesNotDeadlock(t *testing.T) {
	shortCloseTimeout(t)
	var plugin atomic.Pointer[Plugin]
	var once sync.Once
	handler := func(level LogLevel, target, message string) {
		if strings.Contains(message, "echo") {
			once.Do(func() { plugin.Load().Close() })
		}
	}
	plugin.Store(loadWithoutCleanup(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler)))
	var err error

	within(t, 10*time.Second, "a call whose log handler closes the plugin", func() {
		_, err = plugin.Load().Call("echo", `{"message": "close from handler"}`)
	})

	if err != nil {
		t.Fatalf("call failed: %v", err)
	}
	if _, err := plugin.Load().Call("echo", `{"message": "after"}`); err == nil {
		t.Fatal("call succeeded after Close")
	}
}

func TestState___FromLogHandlerWhileCloseWaits___DoesNotDeadlock(t *testing.T) {
	shortCloseTimeout(t)
	var plugin atomic.Pointer[Plugin]
	inHandler := make(chan struct{})
	closing := make(chan struct{})
	var once sync.Once
	var stateInHandler atomic.Int32
	handler := func(level LogLevel, target, message string) {
		if !strings.Contains(message, "echo") {
			return
		}
		once.Do(func() {
			close(inHandler)
			<-closing
			time.Sleep(50 * time.Millisecond)
			stateInHandler.Store(int32(plugin.Load().State()))
		})
	}
	plugin.Store(loadWithoutCleanup(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler)))
	callDone := make(chan error, 1)
	go func() {
		_, err := plugin.Load().Call("echo", `{"message": "state from handler"}`)
		callDone <- err
	}()
	<-inHandler

	within(t, 10*time.Second, "Close while a log handler asks for the state", func() {
		close(closing)
		plugin.Load().Close()
		<-callDone
	})

	if s := LifecycleState(stateInHandler.Load()); s != StateStopped {
		t.Fatalf("state in handler = %v, want Stopped", s)
	}
}

func TestClose___DuringCallsOnOtherGoroutines___CallsSucceedOrReportClosed(t *testing.T) {
	plugin := loadTestPlugin(t)
	var stop atomic.Bool
	var succeeded, closedErrs atomic.Int64
	var unexpected sync.Map
	var wg sync.WaitGroup
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for !stop.Load() {
				_, err := plugin.Call("echo", `{"message": "close test"}`)
				var pe *PluginError
				switch {
				case err == nil:
					succeeded.Add(1)
				case err.Error() == "plugin is closed", errors.As(err, &pe):
					closedErrs.Add(1)
				default:
					unexpected.Store(err.Error(), true)
				}
			}
		}()
	}
	time.Sleep(100 * time.Millisecond)

	start := time.Now()
	plugin.Close()
	closeTook := time.Since(start)
	time.Sleep(50 * time.Millisecond)
	stop.Store(true)
	wg.Wait()

	unexpected.Range(func(k, _ any) bool {
		t.Errorf("unexpected error: %v", k)
		return true
	})
	if succeeded.Load() == 0 {
		t.Error("no call succeeded before Close")
	}
	if closedErrs.Load() == 0 {
		t.Error("no call saw the plugin closed")
	}
	if closeTook >= closeTimeout {
		t.Errorf("Close waited for its timeout: %v", closeTook)
	}
}

func TestClose___FromLogHandlerOnPluginThread___LeavesLibraryLoadedUntilClosedAgain(t *testing.T) {
	var plugin atomic.Pointer[Plugin]
	closeErr := make(chan error, 1)
	var once sync.Once
	var stopped atomic.Bool
	handler := func(level LogLevel, target, message string) {
		if message == "HelloPlugin stopped" {
			stopped.Store(true)
		}
		if strings.Contains(message, "Logged later from a worker thread") {
			once.Do(func() { closeErr <- plugin.Load().Close() })
		}
	}
	plugin.Store(loadWithoutCleanup(t, WithLogHandler(handler)))

	if _, err := plugin.Load().Call("test.log_later", `{"duration_ms": 20}`); err != nil {
		t.Fatalf("call failed: %v", err)
	}
	var err error
	select {
	case err = <-closeErr:
	case <-time.After(10 * time.Second):
		t.Fatal("the log handler did not run")
	}

	if err == nil {
		t.Fatal("Close on a plugin thread returned nil")
	}
	if plugin.Load().lib.handle == nil {
		t.Fatal("library unloaded under the plugin's own thread")
	}
	if _, err := plugin.Load().Call("echo", `{"message": "after"}`); err == nil {
		t.Fatal("call succeeded after Close")
	}
	if stopped.Load() {
		t.Fatal("on_stop ran although the plugin refused to stop")
	}

	err = plugin.Load().Close()

	if err != nil {
		t.Fatalf("second Close, from the test goroutine, failed: %v", err)
	}
	if !stopped.Load() {
		t.Fatal("on_stop did not run")
	}
	if plugin.Load().lib.handle != nil {
		t.Fatal("library still loaded after the second Close")
	}
}

func TestClose___FromManyGoroutines___AllReturnNilAndLibraryUnloads(t *testing.T) {
	plugin := loadWithoutCleanup(t)
	var stop atomic.Bool
	var pollers sync.WaitGroup
	var unexpected atomic.Int64
	for i := 0; i < 32; i++ {
		pollers.Add(1)
		go func() {
			defer pollers.Done()
			for !stop.Load() {
				if state := plugin.State(); state != StateActive && state != StateStopped {
					unexpected.Store(int64(state))
				}
			}
		}()
	}
	start := make(chan struct{})
	errs := make(chan error, 8)
	var closers sync.WaitGroup
	for i := 0; i < 8; i++ {
		closers.Add(1)
		go func() {
			defer closers.Done()
			<-start
			errs <- plugin.Close()
		}()
	}

	within(t, 10*time.Second, "Close from many goroutines", func() {
		close(start)
		closers.Wait()
	})
	stop.Store(true)
	pollers.Wait()
	close(errs)

	for err := range errs {
		if err != nil {
			t.Errorf("Close returned %v", err)
		}
	}
	if plugin.lib.handle != nil {
		t.Fatal("library still loaded after Close")
	}
	if state := unexpected.Load(); state != 0 {
		t.Fatalf("State returned %d while the plugin closed", state)
	}
}

func TestClose___WhileLongCallInProgress___WaitsForCallThenUnloads(t *testing.T) {
	plugin := loadWithoutCleanup(t)
	callDone := make(chan error, 1)
	go func() {
		_, err := plugin.Call("test.sleep", `{"duration_ms": 500}`)
		callDone <- err
	}()
	deadline := time.Now().Add(5 * time.Second)
	for plugin.calls.inProgress() == 0 {
		if time.Now().After(deadline) {
			t.Fatal("the long call did not start")
		}
		time.Sleep(time.Millisecond)
	}

	var closeErr error
	within(t, 10*time.Second, "Close during a long call", func() {
		closeErr = plugin.Close()
	})

	if closeErr != nil {
		t.Fatalf("Close returned %v", closeErr)
	}
	if plugin.lib.handle != nil {
		t.Fatal("library still loaded after Close returned")
	}
	select {
	case err := <-callDone:
		if err != nil {
			t.Fatalf("long call failed: %v", err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("the long call did not return")
	}
}

func TestClose___FromGoroutineStartedByLogHandler___UnloadsLibrary(t *testing.T) {
	var plugin atomic.Pointer[Plugin]
	closeErr := make(chan error, 1)
	var once sync.Once
	handler := func(level LogLevel, target, message string) {
		if strings.Contains(message, echoLogMessage) {
			once.Do(func() {
				go func() { closeErr <- plugin.Load().Close() }()
			})
		}
	}
	plugin.Store(loadWithoutCleanup(t, WithLogLevel(LogLevelDebug), WithLogHandler(handler)))

	if _, err := plugin.Load().Call("echo", `{"message": "close from another goroutine"}`); err != nil {
		t.Fatalf("call failed: %v", err)
	}
	var err error
	select {
	case err = <-closeErr:
	case <-time.After(10 * time.Second):
		t.Fatal("Close from a goroutine started by the log handler did not return")
	}

	if err != nil {
		t.Fatalf("Close returned %v", err)
	}
	if plugin.Load().lib.handle != nil {
		t.Fatal("library still loaded after Close")
	}
}
