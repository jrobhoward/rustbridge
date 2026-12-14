package rustbridge

import (
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"testing"

	"golang.org/x/crypto/blake2b"
)

// buildMinisignPublicKey encodes an Ed25519 public key in minisign format.
func buildMinisignPublicKey(pub ed25519.PublicKey, keyID [8]byte) string {
	buf := make([]byte, 0, 42)
	buf = append(buf, 0x45, 0x64) // "Ed" algorithm ID
	buf = append(buf, keyID[:]...)
	buf = append(buf, pub...)
	return base64.StdEncoding.EncodeToString(buf)
}

// buildMinisignSignature encodes an Ed25519 signature in minisign format.
func buildMinisignSignature(priv ed25519.PrivateKey, sig []byte, keyID [8]byte, prehashed bool) string {
	buf := make([]byte, 0, 74)
	if prehashed {
		buf = append(buf, 0x45, 0x44) // "ED"
	} else {
		buf = append(buf, 0x45, 0x64) // "Ed"
	}
	buf = append(buf, keyID[:]...)
	buf = append(buf, sig...)
	sigB64 := base64.StdEncoding.EncodeToString(buf)
	globalSig := ed25519.Sign(priv, append(append([]byte{}, sig...), "test"...))
	return fmt.Sprintf("untrusted comment: test\n%s\ntrusted comment: test\n%s",
		sigB64, base64.StdEncoding.EncodeToString(globalSig))
}

func TestNewMinisignVerifier___ValidKey___Succeeds(t *testing.T) {
	pub, _, _ := ed25519.GenerateKey(nil)
	keyID := [8]byte{1, 2, 3, 4, 5, 6, 7, 8}
	encoded := buildMinisignPublicKey(pub, keyID)

	v, err := NewMinisignVerifier(encoded)

	if err != nil {
		t.Fatalf("NewMinisignVerifier error: %v", err)
	}
	if v == nil {
		t.Fatal("verifier is nil")
	}
}

func TestNewMinisignVerifier___InvalidBase64___ReturnsError(t *testing.T) {
	_, err := NewMinisignVerifier("not-valid-base64!!!")

	if err == nil {
		t.Fatal("expected error for invalid base64")
	}
}

func TestNewMinisignVerifier___WrongLength___ReturnsError(t *testing.T) {
	encoded := base64.StdEncoding.EncodeToString([]byte{0x45, 0x64, 1, 2, 3})

	_, err := NewMinisignVerifier(encoded)

	if err == nil {
		t.Fatal("expected error for wrong length")
	}
}

func TestNewMinisignVerifier___WrongAlgorithmID___ReturnsError(t *testing.T) {
	buf := make([]byte, 42)
	buf[0] = 0xFF // wrong algorithm ID
	buf[1] = 0xFF
	encoded := base64.StdEncoding.EncodeToString(buf)

	_, err := NewMinisignVerifier(encoded)

	if err == nil {
		t.Fatal("expected error for wrong algorithm ID")
	}
}

func TestVerify___ValidPrehashedSignature___ReturnsTrue(t *testing.T) {
	pub, priv, _ := ed25519.GenerateKey(nil)
	keyID := [8]byte{1, 2, 3, 4, 5, 6, 7, 8}

	data := []byte("hello rustbridge")
	hash := blake2b.Sum512(data)
	sig := ed25519.Sign(priv, hash[:])

	pubKey := buildMinisignPublicKey(pub, keyID)
	sigStr := buildMinisignSignature(priv, sig, keyID, true)

	v, err := NewMinisignVerifier(pubKey)
	if err != nil {
		t.Fatalf("NewMinisignVerifier error: %v", err)
	}

	valid, err := v.Verify(data, sigStr)

	if err != nil {
		t.Fatalf("Verify error: %v", err)
	}
	if !valid {
		t.Error("Verify returned false, want true")
	}
}

func TestVerify___LegacySignature___ReturnsError(t *testing.T) {
	pub, priv, _ := ed25519.GenerateKey(nil)
	keyID := [8]byte{1, 2, 3, 4, 5, 6, 7, 8}

	data := []byte("hello rustbridge")
	sig := ed25519.Sign(priv, data)

	pubKey := buildMinisignPublicKey(pub, keyID)
	sigStr := buildMinisignSignature(priv, sig, keyID, false)

	v, err := NewMinisignVerifier(pubKey)
	if err != nil {
		t.Fatalf("NewMinisignVerifier error: %v", err)
	}

	valid, err := v.Verify(data, sigStr)

	if err == nil {
		t.Error("expected error for legacy signature")
	}
	if valid {
		t.Error("Verify returned true for legacy signature")
	}
}

func TestVerify___TamperedData___ReturnsFalse(t *testing.T) {
	pub, priv, _ := ed25519.GenerateKey(nil)
	keyID := [8]byte{1, 2, 3, 4, 5, 6, 7, 8}

	data := []byte("hello rustbridge")
	hash := blake2b.Sum512(data)
	sig := ed25519.Sign(priv, hash[:])

	pubKey := buildMinisignPublicKey(pub, keyID)
	sigStr := buildMinisignSignature(priv, sig, keyID, true)

	v, _ := NewMinisignVerifier(pubKey)

	valid, err := v.Verify([]byte("tampered data"), sigStr)

	if err != nil {
		t.Fatalf("Verify error: %v", err)
	}
	if valid {
		t.Error("Verify returned true for tampered data")
	}
}

func TestVerify___WrongKeyID___ReturnsFalse(t *testing.T) {
	pub, priv, _ := ed25519.GenerateKey(nil)
	keyID := [8]byte{1, 2, 3, 4, 5, 6, 7, 8}
	wrongKeyID := [8]byte{9, 9, 9, 9, 9, 9, 9, 9}

	data := []byte("hello rustbridge")
	hash := blake2b.Sum512(data)
	sig := ed25519.Sign(priv, hash[:])

	pubKey := buildMinisignPublicKey(pub, keyID)
	sigStr := buildMinisignSignature(priv, sig, wrongKeyID, true) // different key ID in signature

	v, _ := NewMinisignVerifier(pubKey)

	valid, err := v.Verify(data, sigStr)

	if err != nil {
		t.Fatalf("Verify error: %v", err)
	}
	if valid {
		t.Error("Verify returned true for wrong key ID")
	}
}

// The Ed25519 signature test cases shared by every loader.
func TestVerify___SharedVectors___MatchExpectedResult(t *testing.T) {
	testSharedVectors(t, "minisign_vectors.json")
}

// The SLH-DSA signature test cases shared by every loader.
func TestVerify___SharedSlhDsaVectors___MatchExpectedResult(t *testing.T) {
	testSharedVectors(t, "minisign2_vectors.json")
}

func TestSignatureSuffix___EachAlgorithm___NamesItsFiles(t *testing.T) {
	for key, want := range map[string]string{
		"RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn": ".minisig",
		"U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj": ".minisig2",
	} {
		verifier, err := NewMinisignVerifier(key)
		if err != nil {
			t.Fatal(err)
		}

		if got := verifier.signatureSuffix(); got != want {
			t.Errorf("signatureSuffix() = %q, want %q", got, want)
		}
	}
}

func testSharedVectors(t *testing.T, file string) {
	data, err := os.ReadFile("../crates/rustbridge-bundle/testdata/" + file)
	if os.IsNotExist(err) {
		t.Skip("shared test vectors are only in the rustbridge repository")
	}
	if err != nil {
		t.Fatal(err)
	}
	var vectors []struct {
		Name      string `json:"name"`
		PublicKey string `json:"public_key"`
		Data      string `json:"data"`
		Signature string `json:"signature"`
		Valid     bool   `json:"valid"`
	}
	if err := json.Unmarshal(data, &vectors); err != nil {
		t.Fatal(err)
	}

	for _, vector := range vectors {
		t.Run(vector.Name, func(t *testing.T) {
			valid := false
			verifier, err := NewMinisignVerifier(vector.PublicKey)
			if err == nil {
				valid, err = verifier.Verify([]byte(vector.Data), vector.Signature)
			}

			if valid != vector.Valid {
				t.Errorf("valid = %v, want %v (error: %v)", valid, vector.Valid, err)
			}
		})
	}
}
