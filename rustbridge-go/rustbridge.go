// Package rustbridge provides a Go consumer for rustbridge plugins.
//
// It loads native shared libraries (.so, .dylib, .dll) via CGo and dlopen,
// providing direct in-process FFI calls for low-latency communication with
// Rust plugins built using the rustbridge framework.
//
// Basic usage:
//
//	plugin, err := rustbridge.Load("/path/to/libmyplugin.so")
//	if err != nil {
//	    log.Fatal(err)
//	}
//	defer plugin.Close()
//
//	response, err := plugin.Call("echo", `{"message": "hello"}`)
package rustbridge

import (
	"fmt"
	"unsafe"
)

// Load opens a native plugin library and initializes it with the given options.
// The returned Plugin must be closed with Close() when no longer needed.
func Load(libraryPath string, opts ...Option) (*Plugin, error) {
	cfg := defaultConfig()
	for _, opt := range opts {
		opt(cfg)
	}

	// Serialise the config before any plugin object exists, so that a config
	// that cannot be serialised does not leak one
	configJSON, err := cfg.toJSON()
	if err != nil {
		return nil, fmt.Errorf("failed to serialize config: %w", err)
	}

	lib, err := openLibrary(libraryPath)
	if err != nil {
		return nil, fmt.Errorf("failed to load library: %w", err)
	}

	pluginPtr := ffiCreate(lib.fnCreate)
	if pluginPtr == nil {
		lib.close()
		return nil, &PluginError{Code: ErrorCodeInitializationFailed, Message: "plugin_create returned null"}
	}

	var logCallbackPtr unsafe.Pointer
	if cfg.logHandler != nil {
		logCallbackPtr = ffiLogCallbackPtr()
	}

	handle := ffiInit(lib.fnInit, pluginPtr, configJSON, logCallbackPtr)
	if handle == 0 {
		lib.close()
		return nil, &PluginError{Code: ErrorCodeInitializationFailed, Message: "plugin_init returned null"}
	}

	// The handler replaces the process-wide one only once this plugin has
	// initialised: a failed Load must not change where another plugin's messages go
	if cfg.logHandler != nil {
		setGlobalLogHandler(cfg.logHandler)
	}

	return &Plugin{
		lib:    lib,
		handle: handle,
	}, nil
}
