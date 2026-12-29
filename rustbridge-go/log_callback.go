package rustbridge

/*
#include <stdint.h>
*/
import "C"

import (
	"log/slog"
	"sync"
	"unsafe"
)

// LogHandler is a function that receives log messages from the plugin.
// It is called from a CGo callback on the goroutine making a call and on the
// plugin's own threads, sometimes on several at once, so it must be safe for
// concurrent use. A panic in it is recovered and the message dropped.
// It must not wait for the goroutine that closes the plugin, or Close never
// returns, and Close called from it on one of the plugin's threads is refused.
type LogHandler func(level LogLevel, target string, message string)

// globalLogHandler is the process-wide log handler. There is only one global
// log handler per process. If multiple plugins are loaded with different
// handlers, only the last one takes effect.
var (
	globalLogHandler LogHandler
	logHandlerMu     sync.RWMutex
)

func setGlobalLogHandler(handler LogHandler) {
	logHandlerMu.Lock()
	globalLogHandler = handler
	logHandlerMu.Unlock()
}

//export goLogCallback
func goLogCallback(level C.uint8_t, target *C.char, message *C.uint8_t, messageLen C.size_t) {
	defer func() {
		recover()
	}()

	logHandlerMu.RLock()
	handler := globalLogHandler
	logHandlerMu.RUnlock()

	if handler == nil {
		return
	}

	goTarget := C.GoString(target)
	// Not C.GoStringN, whose length is a C.int: a message of 2 GiB would end the process
	goMessage := string(unsafe.Slice((*byte)(message), uint64(messageLen)))

	handler(LogLevel(level), goTarget, goMessage)
}

// SlogLogHandler returns a LogHandler that forwards messages to a slog.Logger.
func SlogLogHandler(logger *slog.Logger) LogHandler {
	return func(level LogLevel, target string, message string) {
		var slogLevel slog.Level
		switch level {
		case LogLevelTrace:
			slogLevel = slog.LevelDebug - 4
		case LogLevelDebug:
			slogLevel = slog.LevelDebug
		case LogLevelInfo:
			slogLevel = slog.LevelInfo
		case LogLevelWarn:
			slogLevel = slog.LevelWarn
		case LogLevelError:
			slogLevel = slog.LevelError
		default:
			return
		}

		logger.LogAttrs(nil, slogLevel, message, slog.String("target", target))
	}
}
