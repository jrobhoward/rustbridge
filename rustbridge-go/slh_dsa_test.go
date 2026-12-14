package rustbridge

import (
	"encoding/hex"
	"encoding/json"
	"os"
	"strconv"
	"testing"
)

type nistSlhDsaCase struct {
	TcID       int    `json:"tcId"`
	TestPassed bool   `json:"testPassed"`
	Reason     string `json:"reason"`
	PK         string `json:"pk"`
	Context    string `json:"context"`
	Message    string `json:"message"`
	Signature  string `json:"signature"`
}

// nistSlhDsaCases reads NIST's ACVP SLH-DSA-SHA2-128s verification tests of one interface.
func nistSlhDsaCases(t *testing.T, signatureInterface string) []nistSlhDsaCase {
	t.Helper()
	data, err := os.ReadFile("../crates/rustbridge-bundle/testdata/slh_dsa_nist_vectors.json")
	if os.IsNotExist(err) {
		t.Skip("NIST test vectors are only in the rustbridge repository")
	}
	if err != nil {
		t.Fatal(err)
	}
	var vectors struct {
		Groups []struct {
			Interface string           `json:"interface"`
			Tests     []nistSlhDsaCase `json:"tests"`
		} `json:"groups"`
	}
	if err := json.Unmarshal(data, &vectors); err != nil {
		t.Fatal(err)
	}
	for _, group := range vectors.Groups {
		if group.Interface == signatureInterface {
			return group.Tests
		}
	}
	t.Fatalf("no %s group", signatureInterface)
	return nil
}

func mustHex(t *testing.T, s string) []byte {
	t.Helper()
	decoded, err := hex.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return decoded
}

func TestSlhVerify___NistExternalCases___MatchExpectedResult(t *testing.T) {
	for _, c := range nistSlhDsaCases(t, "external") {
		t.Run(strconv.Itoa(c.TcID), func(t *testing.T) {
			result := slhVerify(mustHex(t, c.PK), mustHex(t, c.Message), mustHex(t, c.Signature), mustHex(t, c.Context))

			if result != c.TestPassed {
				t.Errorf("got %v, want %v (%s)", result, c.TestPassed, c.Reason)
			}
		})
	}
}

func TestSlhVerifyInternal___NistInternalCases___MatchExpectedResult(t *testing.T) {
	for _, c := range nistSlhDsaCases(t, "internal") {
		t.Run(strconv.Itoa(c.TcID), func(t *testing.T) {
			result := slhVerifyInternal(mustHex(t, c.PK), mustHex(t, c.Message), mustHex(t, c.Signature))

			if result != c.TestPassed {
				t.Errorf("got %v, want %v (%s)", result, c.TestPassed, c.Reason)
			}
		})
	}
}

func TestSlhVerify___ContextLongerThan255Bytes___ReturnsFalse(t *testing.T) {
	for _, c := range nistSlhDsaCases(t, "external") {
		if !c.TestPassed {
			continue
		}

		result := slhVerify(mustHex(t, c.PK), mustHex(t, c.Message), mustHex(t, c.Signature), make([]byte, 256))

		if result {
			t.Error("a context longer than 255 bytes was accepted")
		}
		return
	}
}

func BenchmarkSlhVerify(b *testing.B) {
	t := &testing.T{}
	for _, c := range nistSlhDsaCases(t, "external") {
		if !c.TestPassed {
			continue
		}
		pk, msg, sig, ctx := mustHex(t, c.PK), mustHex(t, c.Message), mustHex(t, c.Signature), mustHex(t, c.Context)
		for b.Loop() {
			slhVerify(pk, msg, sig, ctx)
		}
		return
	}
}
