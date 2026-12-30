package rustbridge

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"unicode/utf8"
)

const (
	// The largest manifest that is read, in bytes. The manifest is read before anything is
	// verified, and a small bundle can contain a file that decompresses to many gigabytes.
	maxManifestSize = 16 * 1024 * 1024

	// The largest signature file that is read, in bytes.
	maxSignatureSize = 1024 * 1024

	// The largest other file that is read, in bytes, unless the host sets another limit.
	defaultMaxFileSize = 1024 * 1024 * 1024
)

// errNotInBundle means that a bundle does not contain a file.
var errNotInBundle = errors.New("file not found in bundle")

// BundleLoader extracts and verifies .rbp plugin bundles.
type BundleLoader struct {
	verifySignatures         bool
	trustedPublicKey         string
	embeddedKeyIntegrityOnly bool
	maxFileSize              int64 // 0 for the default
}

// BundleOption configures a BundleLoader.
type BundleOption func(*BundleLoader)

// WithVerifySignatures enables or disables signature verification.
func WithVerifySignatures(verify bool) BundleOption {
	return func(bl *BundleLoader) {
		bl.verifySignatures = verify
	}
}

// WithTrustedPublicKey sets the minisign public key that the bundle's signatures must match.
// It is required unless signature verification is turned off. Get the key from the plugin's
// author, not from the bundle. An Ed25519 key ("RW...") checks the bundle's Ed25519
// signatures and an SLH-DSA key ("U0...") its SLH-DSA signatures; the others are ignored.
func WithTrustedPublicKey(key string) BundleOption {
	return func(bl *BundleLoader) {
		bl.trustedPublicKey = key
	}
}

// WithEmbeddedKeyIntegrityOnly verifies signatures against the keys inside the bundle, of
// every algorithm it has a key for, when there is no trusted public key. This detects corruption, but not tampering: anyone can
// change a bundle and sign it again with their own key.
func WithEmbeddedKeyIntegrityOnly() BundleOption {
	return func(bl *BundleLoader) {
		bl.embeddedKeyIntegrityOnly = true
	}
}

// WithMaxFileSize sets the largest file to read from a bundle, in bytes once decompressed. The
// default is 1 GiB, which a value of zero or less keeps. Reading a larger file fails.
//
// Files are read into memory before their checksum and signature are checked, so this also limits
// how much memory a malicious bundle can use. It does not apply to the manifest (16 MiB) and
// signatures (1 MiB).
func WithMaxFileSize(bytes int64) BundleOption {
	return func(bl *BundleLoader) {
		bl.maxFileSize = max(bytes, 0)
	}
}

func (bl *BundleLoader) fileSizeLimit() int64 {
	if bl.maxFileSize == 0 {
		return defaultMaxFileSize
	}
	return bl.maxFileSize
}

// NewBundleLoader creates a new BundleLoader with the given options.
// Signature verification is enabled by default, and needs WithTrustedPublicKey.
func NewBundleLoader(opts ...BundleOption) *BundleLoader {
	bl := &BundleLoader{
		verifySignatures: true,
	}
	for _, opt := range opts {
		opt(bl)
	}
	return bl
}

// LoadBundle loads a plugin from an .rbp bundle file whose signatures match trustedPublicKey,
// a minisign public key. To load a bundle without verifying it, use
// NewBundleLoader(WithVerifySignatures(false)).Load(bundlePath).
//
// The library is extracted to a temporary directory.
// The returned Plugin must be closed with Close() when no longer needed.
func LoadBundle(bundlePath, trustedPublicKey string, opts ...Option) (*Plugin, error) {
	loader := NewBundleLoader(WithTrustedPublicKey(trustedPublicKey))
	return loader.Load(bundlePath, opts...)
}

// Load extracts the library from a bundle and loads it as a plugin.
//
// Load a bundle once and keep the plugin open, instead of loading and closing it repeatedly. Each
// Load extracts the library to a new path, and the operating system may keep every copy loaded
// until the process exits, with its memory and file descriptors, even after Close. If you cannot
// avoid it, call ExtractLibraryToTemp once and pass its path to the Load function each time.
func (bl *BundleLoader) Load(bundlePath string, pluginOpts ...Option) (*Plugin, error) {
	tmpDir, err := os.MkdirTemp("", "rustbridge-")
	if err != nil {
		return nil, fmt.Errorf("failed to create temp dir: %w", err)
	}

	libPath, err := bl.ExtractLibrary(bundlePath, tmpDir)
	if err != nil {
		os.RemoveAll(tmpDir)
		return nil, err
	}

	plugin, err := Load(libPath, pluginOpts...)
	if err != nil {
		os.RemoveAll(tmpDir)
		return nil, err
	}

	plugin.cleanupDir = tmpDir
	return plugin, nil
}

// ExtractLibrary extracts the platform-specific library from a bundle to destDir.
// Returns the path to the extracted library file.
//
// If destDir already has a file with the library's name, a new file replaces it, unless it is the
// same library. Plugins that were loaded from the old file keep using it.
func (bl *BundleLoader) ExtractLibrary(bundlePath, destDir string) (string, error) {
	return bl.extractVariant(bundlePath, destDir, "")
}

// ExtractVariant extracts a specific variant of the library from a bundle to destDir. It treats
// an existing file as ExtractLibrary does.
func (bl *BundleLoader) ExtractVariant(bundlePath, destDir, variant string) (string, error) {
	return bl.extractVariant(bundlePath, destDir, variant)
}

// ExtractLibraryToTemp extracts the library to a unique temporary directory.
// The caller is responsible for deleting the directory that the returned path is in.
// Plugins loaded from the same path share the library's log level while they are open at the same time.
func (bl *BundleLoader) ExtractLibraryToTemp(bundlePath string) (string, error) {
	tmpDir, err := os.MkdirTemp("", "rustbridge-")
	if err != nil {
		return "", fmt.Errorf("failed to create temp dir: %w", err)
	}

	libPath, err := bl.ExtractLibrary(bundlePath, tmpDir)
	if err != nil {
		os.RemoveAll(tmpDir)
		return "", err
	}

	return libPath, nil
}

// GetManifest reads the manifest from a bundle without extracting.
func (bl *BundleLoader) GetManifest(bundlePath string) (*BundleManifest, error) {
	r, err := zip.OpenReader(bundlePath)
	if err != nil {
		return nil, fmt.Errorf("failed to open bundle: %w", err)
	}
	defer r.Close()

	return bl.readManifest(&r.Reader)
}

// readManifest reads the manifest, and verifies its signature if enabled.
func (bl *BundleLoader) readManifest(z *zip.Reader) (*BundleManifest, error) {
	manifestData, err := readZipEntry(z, "manifest.json", maxManifestSize)
	if err != nil {
		return nil, err
	}

	manifest, err := ParseManifest(manifestData)
	if err != nil {
		return nil, err
	}

	if bl.verifySignatures {
		if err := bl.verifyManifestSignature(z, manifest, manifestData); err != nil {
			return nil, err
		}
	}

	return manifest, nil
}

// ListVariants lists available variants for a platform.
// If platform is empty, the current platform is used.
func (bl *BundleLoader) ListVariants(bundlePath, platform string) ([]string, error) {
	manifest, err := bl.GetManifest(bundlePath)
	if err != nil {
		return nil, err
	}

	if platform == "" {
		platform = CurrentPlatform()
	}

	pi, ok := manifest.Platforms[platform]
	if !ok {
		return nil, fmt.Errorf("platform not supported: %s", platform)
	}

	return pi.ListVariants(), nil
}

// CurrentPlatform returns the platform string for the current system
// in the format used by .rbp manifests (e.g., "linux-x86_64").
func CurrentPlatform() string {
	osName := runtime.GOOS
	arch := runtime.GOARCH

	osMap := map[string]string{
		"linux":   "linux",
		"darwin":  "darwin",
		"windows": "windows",
	}

	archMap := map[string]string{
		"amd64": "x86_64",
		"arm64": "aarch64",
	}

	if mapped, ok := osMap[osName]; ok {
		osName = mapped
	}
	if mapped, ok := archMap[arch]; ok {
		arch = mapped
	}

	return osName + "-" + arch
}

func (bl *BundleLoader) extractVariant(bundlePath, destDir, variant string) (string, error) {
	r, err := zip.OpenReader(bundlePath)
	if err != nil {
		return "", fmt.Errorf("failed to open bundle: %w", err)
	}
	defer r.Close()

	manifest, err := bl.readManifest(&r.Reader)
	if err != nil {
		return "", err
	}

	// Detect platform
	currentPlatform := CurrentPlatform()
	pi, ok := manifest.Platforms[currentPlatform]
	if !ok {
		return "", fmt.Errorf("platform not supported: %s", currentPlatform)
	}

	// Get effective variant
	if variant == "" {
		variant = pi.GetDefaultVariant()
	}

	// Get library path and checksum
	libraryPath := pi.GetLibrary(variant)
	checksum := pi.GetChecksum(variant)

	if libraryPath == "" {
		return "", fmt.Errorf("variant '%s' not found for platform '%s'", variant, currentPlatform)
	}

	// Read library data
	libData, err := readZipEntry(&r.Reader, libraryPath, bl.fileSizeLimit())
	if err != nil {
		return "", err
	}

	// Verify checksum
	if !verifyChecksum(libData, checksum) {
		return "", fmt.Errorf("checksum verification failed for %s", libraryPath)
	}

	// Verify library signature if enabled
	if bl.verifySignatures {
		if err := bl.verifyLibrarySignature(&r.Reader, manifest, libraryPath, libData); err != nil {
			return "", err
		}
	}

	// On Windows, a name such as "C:plugin.dll" is a path on a drive. The rule is the same on every OS
	if strings.Contains(libraryPath, ":") {
		return "", fmt.Errorf("not the path of a file: %q", libraryPath)
	}

	// Write to destination
	libFilename := filepath.Base(libraryPath)
	outputPath := filepath.Join(destDir, libFilename)

	if err := os.MkdirAll(destDir, 0o755); err != nil {
		return "", fmt.Errorf("failed to create output directory: %w", err)
	}

	if err := replaceFile(destDir, libFilename, libData); err != nil {
		return "", fmt.Errorf("failed to write library: %w", err)
	}

	return outputPath, nil
}

// replaceFile puts an executable file with this name and contents in dir.
//
// A program may have the old file loaded as a library, and overwriting it could crash that program.
// So this puts a new file in its place, or keeps the old one if it is the same.
func replaceFile(dir, name string, contents []byte) error {
	path := filepath.Join(dir, name)
	if existing, err := os.ReadFile(path); err == nil && bytes.Equal(existing, contents) {
		return nil
	}

	// In dir, because a file cannot be renamed to another file system
	tmpDir, err := os.MkdirTemp(dir, ".rustbridge-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmpDir)

	newPath := filepath.Join(tmpDir, "library")
	if err := os.WriteFile(newPath, contents, 0o755); err != nil {
		return err
	}
	return os.Rename(newPath, path)
}

// verifiers returns the verifiers that signatures must pass: the trusted key's, or with
// WithEmbeddedKeyIntegrityOnly one for each key in the manifest. A key's algorithm chooses
// the signature files checked: .minisig for an Ed25519 key, .minisig2 for an SLH-DSA key.
// Signatures of other algorithms are ignored.
func (bl *BundleLoader) verifiers(manifest *BundleManifest) ([]*MinisignVerifier, error) {
	if bl.trustedPublicKey != "" {
		verifier, err := NewMinisignVerifier(bl.trustedPublicKey)
		if err != nil {
			return nil, fmt.Errorf("invalid public key: %w", err)
		}
		return []*MinisignVerifier{verifier}, nil
	}
	if !bl.embeddedKeyIntegrityOnly {
		return nil, errors.New("no trusted public key to verify the bundle's signatures with: " +
			"set one with WithTrustedPublicKey, or turn verification off with WithVerifySignatures(false)")
	}
	var verifiers []*MinisignVerifier
	for _, embedded := range []struct{ key, field, suffix string }{
		{manifest.PublicKey, "public_key", ".minisig"},
		{manifest.SlhDsaPublicKey, "slh_dsa_public_key", ".minisig2"},
	} {
		if embedded.key == "" {
			continue
		}
		verifier, err := NewMinisignVerifier(embedded.key)
		if err != nil {
			return nil, fmt.Errorf("invalid public key: %w", err)
		}
		if verifier.signatureSuffix() != embedded.suffix {
			return nil, fmt.Errorf("the manifest's %s is a key of the wrong algorithm", embedded.field)
		}
		verifiers = append(verifiers, verifier)
	}
	if len(verifiers) == 0 {
		return nil, errors.New("the bundle does not contain a public key")
	}
	return verifiers, nil
}

// readSignature reads the signature of path that verifier checks.
func readSignature(z *zip.Reader, path string, verifier *MinisignVerifier) (string, error) {
	sigPath := path + verifier.signatureSuffix()
	sigData, err := readZipEntry(z, sigPath, maxSignatureSize)
	if errors.Is(err, errNotInBundle) {
		return "", fmt.Errorf("signature verification enabled but %s not found in bundle", sigPath)
	}
	if err != nil {
		return "", err
	}
	if !utf8.Valid(sigData) {
		return "", fmt.Errorf("%s is not valid UTF-8", sigPath)
	}
	return string(sigData), nil
}

func (bl *BundleLoader) verifyManifestSignature(z *zip.Reader, manifest *BundleManifest, manifestData []byte) error {
	verifiers, err := bl.verifiers(manifest)
	if err != nil {
		return err
	}

	for _, verifier := range verifiers {
		signature, err := readSignature(z, "manifest.json", verifier)
		if err != nil {
			return err
		}
		valid, err := verifier.Verify(manifestData, signature)
		if err != nil {
			return fmt.Errorf("manifest signature verification error: %w", err)
		}
		if !valid {
			return errors.New("manifest signature verification failed")
		}
	}

	return nil
}

func (bl *BundleLoader) verifyLibrarySignature(z *zip.Reader, manifest *BundleManifest, libraryPath string, libraryData []byte) error {
	verifiers, err := bl.verifiers(manifest)
	if err != nil {
		return err
	}

	for _, verifier := range verifiers {
		signature, err := readSignature(z, libraryPath, verifier)
		if err != nil {
			return err
		}
		valid, err := verifier.Verify(libraryData, signature)
		if err != nil {
			return fmt.Errorf("library signature verification error: %w", err)
		}
		if !valid {
			return fmt.Errorf("library signature verification failed: %s", libraryPath)
		}
	}

	return nil
}

// readZipEntry reads a file from a zip archive by path, if it is not larger than limit bytes.
func readZipEntry(z *zip.Reader, path string, limit int64) ([]byte, error) {
	for _, f := range z.File {
		if f.Name == path {
			rc, err := f.Open()
			if err != nil {
				return nil, fmt.Errorf("failed to open %s in bundle: %w", path, err)
			}
			defer rc.Close()
			// Counts the bytes, because the size that the archive states can be wrong
			data, err := io.ReadAll(io.LimitReader(rc, min(limit, math.MaxInt64-1)+1))
			if err != nil {
				return nil, fmt.Errorf("failed to read %s in bundle: %w", path, err)
			}
			if int64(len(data)) > limit {
				return nil, fmt.Errorf("%s is larger than %d bytes", path, limit)
			}
			return data, nil
		}
	}
	return nil, fmt.Errorf("%w: %s", errNotInBundle, path)
}

// verifyChecksum verifies a SHA256 checksum. Handles both "sha256:xxx" and raw "xxx" formats.
func verifyChecksum(data []byte, expectedChecksum string) bool {
	hash := sha256.Sum256(data)
	actual := hex.EncodeToString(hash[:])

	expected := expectedChecksum
	if strings.HasPrefix(strings.ToLower(expected), "sha256:") {
		expected = expected[7:]
	}

	return strings.EqualFold(actual, expected)
}
