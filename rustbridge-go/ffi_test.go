package rustbridge

import (
	"math"
	"testing"
)

func TestCheckedGoBytesLen___AtLimit___Accepted(t *testing.T) {
	n, err := checkedGoBytesLen(math.MaxInt32)

	if err != nil {
		t.Fatalf("checkedGoBytesLen(MaxInt32) error: %v", err)
	}
	if n != math.MaxInt32 {
		t.Errorf("n = %d, want %d", n, math.MaxInt32)
	}
}

func TestCheckedGoBytesLen___TwoGiB___ReturnsFfiError(t *testing.T) {
	_, err := checkedGoBytesLen(1 << 31)

	pe, ok := IsPluginError(err)
	if !ok {
		t.Fatalf("expected PluginError, got %T: %v", err, err)
	}
	if pe.Code != ErrorCodeFfiError {
		t.Errorf("Code = %d, want %d (FfiError)", pe.Code, ErrorCodeFfiError)
	}
}
