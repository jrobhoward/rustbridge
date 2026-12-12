package rustbridge

import (
	"sync/atomic"
	"time"
)

// closeTimeout is how long Close waits for calls in progress to return
// (a variable so that tests can shorten it).
var closeTimeout = 5 * time.Second

// callGuard counts a plugin's calls in progress, so that Close can wait for
// them before it unloads the library.
//
// A call reads closed, then increments active and reads closed again; Close
// sets closed and then reads active. Go's atomics are sequentially
// consistent, so either the call sees that the plugin is closed, or Close sees
// the call. The first read of closed lets a call on a closed plugin return
// without touching active, so callers polling a closed plugin cannot keep
// awaitIdle from seeing zero.
//
// Unlike a read lock held across the call, it does not block a call made
// while Close is waiting (for example from a log handler during another call,
// which then sees the plugin closed), and Close called during a call gives up
// after closeTimeout instead of waiting forever. The Java and C# bindings use
// the same protocol.
type callGuard struct {
	active atomic.Int64
	closed atomic.Bool
}

// enter starts a call. It returns false, and the call must not go on, if the
// plugin is closed.
func (g *callGuard) enter() bool {
	if g.closed.Load() {
		return false
	}
	g.active.Add(1)
	if g.closed.Load() {
		g.active.Add(-1)
		return false
	}
	return true
}

// exit ends a call that enter started.
func (g *callGuard) exit() {
	g.active.Add(-1)
}

// close refuses new calls. It returns true for the first close only.
func (g *callGuard) close() bool {
	return g.closed.CompareAndSwap(false, true)
}

// isClosed reports whether close has been called.
func (g *callGuard) isClosed() bool {
	return g.closed.Load()
}

// awaitIdle waits up to timeout for calls in progress to end, after close.
// It returns true if none is in progress.
func (g *callGuard) awaitIdle(timeout time.Duration) bool {
	deadline := time.Now().Add(timeout)
	for g.active.Load() != 0 {
		if time.Now().After(deadline) {
			return false
		}
		time.Sleep(100 * time.Microsecond)
	}
	return true
}

// inProgress returns the number of calls in progress, including any that
// will see the plugin closed and leave.
func (g *callGuard) inProgress() int64 {
	return g.active.Load()
}
