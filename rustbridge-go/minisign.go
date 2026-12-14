package rustbridge

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"fmt"
	"strings"

	"golang.org/x/crypto/blake2b"
)

const (
	publicKeyBytes        = 32
	ed25519SignatureBytes = 64
	keyIDBytes            = 8
	algorithmIDBytes      = 2
)

// Algorithm IDs in minisign format.
const (
	publicKeyAlgorithmID = "Ed"
	signatureAlgorithmID = "ED" // prehashed with BLAKE2b
	legacyAlgorithmID    = "Ed" // not prehashed
	slhDsaAlgorithmID    = "SL" // key and signature
)

// slhDsaContext is the context string of minisign's SLH-DSA signatures. They sign
// SHA-256(data) || trusted comment, in pure mode.
var slhDsaContext = []byte("minisign")

const (
	untrustedCommentPrefix = "untrusted comment: "
	trustedCommentPrefix   = "trusted comment: "
)

// MinisignVerifier verifies minisign signatures. The public key chooses the algorithm: an
// Ed25519 key ("RW...") verifies minisign 1 signatures (.minisig files), and an
// SLH-DSA-SHA2-128s key ("U0...") verifies minisign 2 signatures (.minisig2 files).
type MinisignVerifier struct {
	// Exactly one of these is set
	publicKey ed25519.PublicKey
	slhDsaKey []byte
	keyID     [keyIDBytes]byte
}

// NewMinisignVerifier creates a verifier from a minisign public key string (base64): an
// Ed25519 key ("RW...") or an SLH-DSA key ("U0...").
func NewMinisignVerifier(publicKeyBase64 string) (*MinisignVerifier, error) {
	decoded, err := decodeBase64(strings.TrimSpace(publicKeyBase64))
	if err != nil {
		return nil, errors.New("invalid base64 encoding in public key: " + err.Error())
	}

	expectedLen := algorithmIDBytes + keyIDBytes + publicKeyBytes
	if len(decoded) != expectedLen {
		return nil, errors.New("invalid public key length")
	}

	v := &MinisignVerifier{}
	key := decoded[algorithmIDBytes+keyIDBytes:]
	switch string(decoded[:algorithmIDBytes]) {
	case publicKeyAlgorithmID:
		v.publicKey = ed25519.PublicKey(key)
	case slhDsaAlgorithmID:
		v.slhDsaKey = key
	default:
		return nil, errors.New("invalid algorithm ID: expected Ed25519 or SLH-DSA")
	}
	copy(v.keyID[:], decoded[algorithmIDBytes:algorithmIDBytes+keyIDBytes])

	return v, nil
}

// signatureSuffix returns the suffix of the signature files this key verifies: ".minisig"
// (Ed25519) or ".minisig2" (SLH-DSA).
func (v *MinisignVerifier) signatureSuffix() string {
	if v.slhDsaKey != nil {
		return ".minisig2"
	}
	return ".minisig"
}

// Verify checks a minisign signature against data, including its trusted comment.
// The signatureString is the contents of a .minisig file (Ed25519 key) or .minisig2 file
// (SLH-DSA key). An error means the signature is malformed or has an unsupported type, such
// as legacy (not prehashed) signatures, or a signature of the other algorithm.
func (v *MinisignVerifier) Verify(data []byte, signatureString string) (bool, error) {
	if v.slhDsaKey != nil {
		return v.verifySlhDsa(data, signatureString)
	}

	sig, err := parseSignature(signatureString)
	if err != nil {
		return false, err
	}

	if sig.keyID != v.keyID {
		return false, nil
	}

	hash := blake2b.Sum512(data)
	if !ed25519.Verify(v.publicKey, hash[:], sig.signature) {
		return false, nil
	}

	// The global signature covers the signature and the trusted comment
	signed := append(append([]byte{}, sig.signature...), sig.trustedComment...)
	return ed25519.Verify(v.publicKey, signed, sig.globalSignature), nil
}

func (v *MinisignVerifier) verifySlhDsa(data []byte, signatureString string) (bool, error) {
	sig, err := parseSlhDsaSignature(signatureString)
	if err != nil {
		return false, err
	}

	if sig.keyID != v.keyID {
		return false, nil
	}

	hash := sha256.Sum256(data)
	message := append(hash[:], sig.trustedComment...)
	return slhVerify(v.slhDsaKey, message, sig.signature, slhDsaContext), nil
}

type minisignSignature struct {
	keyID           [keyIDBytes]byte
	signature       []byte
	trustedComment  string
	globalSignature []byte
}

// parseSignature parses the contents of a .minisig (Ed25519) file.
//
// Format:
//
//	untrusted comment: <comment>
//	<base64-encoded signature>
//	trusted comment: <comment>
//	<base64-encoded global signature>
func parseSignature(signatureString string) (*minisignSignature, error) {
	lines, err := splitSignatureLines(signatureString, 4)
	if err != nil {
		return nil, err
	}

	decoded, err := decodeBase64(lines[1])
	if err != nil {
		return nil, errors.New("invalid base64 encoding in signature: " + err.Error())
	}
	if len(decoded) != algorithmIDBytes+keyIDBytes+ed25519SignatureBytes {
		return nil, errors.New("invalid signature length")
	}

	switch string(decoded[:algorithmIDBytes]) {
	case signatureAlgorithmID:
	case legacyAlgorithmID:
		return nil, errors.New("legacy minisign signatures are not supported")
	default:
		return nil, errors.New("invalid algorithm ID in signature")
	}

	globalSignature, err := decodeBase64(lines[3])
	if err != nil {
		return nil, errors.New("invalid base64 encoding in global signature: " + err.Error())
	}
	if len(globalSignature) != ed25519SignatureBytes {
		return nil, errors.New("invalid global signature length")
	}

	sig := &minisignSignature{
		signature:       decoded[algorithmIDBytes+keyIDBytes:],
		trustedComment:  strings.TrimPrefix(lines[2], trustedCommentPrefix),
		globalSignature: globalSignature,
	}
	copy(sig.keyID[:], decoded[algorithmIDBytes:])
	return sig, nil
}

// parseSlhDsaSignature parses the contents of a .minisig2 (SLH-DSA) file.
//
// Format:
//
//	untrusted comment: <comment>
//	<base64-encoded signature>
//	trusted comment: <comment>
func parseSlhDsaSignature(signatureString string) (*minisignSignature, error) {
	lines, err := splitSignatureLines(signatureString, 3)
	if err != nil {
		return nil, err
	}

	decoded, err := decodeBase64(lines[1])
	if err != nil {
		return nil, errors.New("invalid base64 encoding in signature: " + err.Error())
	}
	if len(decoded) != algorithmIDBytes+keyIDBytes+slhSignatureBytes {
		return nil, errors.New("invalid signature length")
	}
	if string(decoded[:algorithmIDBytes]) != slhDsaAlgorithmID {
		return nil, errors.New("invalid algorithm ID in signature: expected SLH-DSA")
	}

	sig := &minisignSignature{
		signature:      decoded[algorithmIDBytes+keyIDBytes:],
		trustedComment: strings.TrimPrefix(lines[2], trustedCommentPrefix),
	}
	copy(sig.keyID[:], decoded[algorithmIDBytes:])
	return sig, nil
}

// splitSignatureLines splits a signature file into exactly count lines, and checks its
// comment lines (the first and third).
func splitSignatureLines(signatureString string, count int) ([]string, error) {
	text := strings.ReplaceAll(signatureString, "\r\n", "\n")
	lines := strings.Split(strings.TrimSuffix(text, "\n"), "\n")
	if len(lines) != count {
		return nil, fmt.Errorf("invalid signature format: expected %d lines", count)
	}
	if !strings.HasPrefix(lines[0], untrustedCommentPrefix) || !strings.HasPrefix(lines[2], trustedCommentPrefix) {
		return nil, errors.New("invalid signature format: missing comment")
	}
	if strings.ContainsFunc(lines[0]+lines[2], isControl) {
		return nil, errors.New("invalid signature format: control character in comment")
	}
	return lines, nil
}

// isControl reports whether c is an ASCII control character other than tab.
func isControl(c rune) bool {
	return (c < 0x20 && c != '\t') || c == 0x7f
}

// decodeBase64 decodes standard base64, accepting only the canonical encoding.
func decodeBase64(encoded string) ([]byte, error) {
	decoded, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, err
	}
	if base64.StdEncoding.EncodeToString(decoded) != encoded {
		return nil, errors.New("not canonical")
	}
	return decoded, nil
}
