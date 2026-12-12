package rustbridge

import (
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"strings"

	"golang.org/x/crypto/blake2b"
)

const (
	ed25519PublicKeyBytes = 32
	ed25519SignatureBytes = 64
	keyIDBytes            = 8
	algorithmIDBytes      = 2
)

// Algorithm IDs in minisign format.
const (
	publicKeyAlgorithmID = "Ed"
	signatureAlgorithmID = "ED" // prehashed with BLAKE2b
	legacyAlgorithmID    = "Ed" // not prehashed
)

const (
	untrustedCommentPrefix = "untrusted comment: "
	trustedCommentPrefix   = "trusted comment: "
)

// MinisignVerifier verifies minisign Ed25519 signatures.
type MinisignVerifier struct {
	publicKey ed25519.PublicKey
	keyID     [keyIDBytes]byte
}

// NewMinisignVerifier creates a verifier from a minisign public key string (base64).
func NewMinisignVerifier(publicKeyBase64 string) (*MinisignVerifier, error) {
	decoded, err := decodeBase64(strings.TrimSpace(publicKeyBase64))
	if err != nil {
		return nil, errors.New("invalid base64 encoding in public key: " + err.Error())
	}

	expectedLen := algorithmIDBytes + keyIDBytes + ed25519PublicKeyBytes
	if len(decoded) != expectedLen {
		return nil, errors.New("invalid public key length")
	}

	// Verify algorithm ID
	if string(decoded[:algorithmIDBytes]) != publicKeyAlgorithmID {
		return nil, errors.New("invalid algorithm ID: expected Ed25519")
	}

	v := &MinisignVerifier{
		publicKey: ed25519.PublicKey(decoded[algorithmIDBytes+keyIDBytes:]),
	}
	copy(v.keyID[:], decoded[algorithmIDBytes:algorithmIDBytes+keyIDBytes])

	return v, nil
}

// Verify checks a minisign signature against data, including its trusted comment.
// The signatureString is the contents of a .minisig file. An error means the signature
// is malformed or has an unsupported type, such as legacy (not prehashed) signatures.
func (v *MinisignVerifier) Verify(data []byte, signatureString string) (bool, error) {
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

type minisignSignature struct {
	keyID           [keyIDBytes]byte
	signature       []byte
	trustedComment  string
	globalSignature []byte
}

// parseSignature parses the contents of a .minisig file.
//
// Format:
//
//	untrusted comment: <comment>
//	<base64-encoded signature>
//	trusted comment: <comment>
//	<base64-encoded global signature>
func parseSignature(signatureString string) (*minisignSignature, error) {
	text := strings.ReplaceAll(signatureString, "\r\n", "\n")
	lines := strings.Split(strings.TrimSuffix(text, "\n"), "\n")
	if len(lines) != 4 {
		return nil, errors.New("invalid signature format: expected 4 lines")
	}
	if !strings.HasPrefix(lines[0], untrustedCommentPrefix) || !strings.HasPrefix(lines[2], trustedCommentPrefix) {
		return nil, errors.New("invalid signature format: missing comment")
	}
	if strings.ContainsFunc(lines[0]+lines[2], isControl) {
		return nil, errors.New("invalid signature format: control character in comment")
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
