package rustbridge

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

// createTestBundle creates a minimal .rbp bundle ZIP file in memory.
func createTestBundle(t *testing.T, libContent []byte, platform string) string {
	t.Helper()

	checksum := sha256.Sum256(libContent)
	checksumStr := "sha256:" + hex.EncodeToString(checksum[:])

	var libName string
	switch {
	case strings.Contains(platform, "linux"):
		libName = "libtest.so"
	case strings.Contains(platform, "darwin"):
		libName = "libtest.dylib"
	case strings.Contains(platform, "windows"):
		libName = "test.dll"
	default:
		libName = "libtest.so"
	}

	libPath := "lib/" + platform + "/" + libName

	manifest := map[string]any{
		"bundle_version": "1.0",
		"plugin": map[string]any{
			"name":    "test-plugin",
			"version": "1.0.0",
		},
		"platforms": map[string]any{
			platform: map[string]any{
				"library":  libPath,
				"checksum": checksumStr,
			},
		},
	}

	manifestJSON, err := json.Marshal(manifest)
	if err != nil {
		t.Fatalf("json.Marshal manifest: %v", err)
	}

	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)

	w, _ := zw.Create("manifest.json")
	w.Write(manifestJSON)

	w, _ = zw.Create(libPath)
	w.Write(libContent)

	zw.Close()

	tmpFile := filepath.Join(t.TempDir(), "test-plugin.rbp")
	if err := os.WriteFile(tmpFile, buf.Bytes(), 0o644); err != nil {
		t.Fatalf("write bundle: %v", err)
	}

	return tmpFile
}

func TestCurrentPlatform___Default___ReturnsValidFormat(t *testing.T) {
	platform := CurrentPlatform()

	parts := strings.SplitN(platform, "-", 2)
	if len(parts) != 2 {
		t.Fatalf("CurrentPlatform() = %q, expected os-arch format", platform)
	}
	if parts[0] == "" || parts[1] == "" {
		t.Fatalf("CurrentPlatform() = %q, has empty component", platform)
	}
}

func TestCurrentPlatform___LinuxAmd64___ReturnsLinuxX86_64(t *testing.T) {
	if runtime.GOOS != "linux" || runtime.GOARCH != "amd64" {
		t.Skip("test only runs on linux/amd64")
	}

	platform := CurrentPlatform()

	if platform != "linux-x86_64" {
		t.Errorf("CurrentPlatform() = %q, want linux-x86_64", platform)
	}
}

func TestGetManifest___ValidBundle___ParsesManifest(t *testing.T) {
	bundlePath := createTestBundle(t, []byte("fake lib content"), CurrentPlatform())
	loader := NewBundleLoader(WithVerifySignatures(false))

	m, err := loader.GetManifest(bundlePath)

	if err != nil {
		t.Fatalf("GetManifest error: %v", err)
	}
	if m.Plugin.Name != "test-plugin" {
		t.Errorf("Plugin.Name = %q", m.Plugin.Name)
	}
	if m.Plugin.Version != "1.0.0" {
		t.Errorf("Plugin.Version = %q", m.Plugin.Version)
	}
}

func TestExtractLibrary___ValidBundle___ExtractsLibrary(t *testing.T) {
	libContent := []byte("fake library binary content")
	bundlePath := createTestBundle(t, libContent, CurrentPlatform())
	loader := NewBundleLoader(WithVerifySignatures(false))

	destDir := t.TempDir()
	libPath, err := loader.ExtractLibrary(bundlePath, destDir)

	if err != nil {
		t.Fatalf("ExtractLibrary error: %v", err)
	}
	if libPath == "" {
		t.Fatal("libPath is empty")
	}

	data, err := os.ReadFile(libPath)
	if err != nil {
		t.Fatalf("ReadFile error: %v", err)
	}
	if !bytes.Equal(data, libContent) {
		t.Error("extracted content does not match original")
	}
}

func TestExtractLibrary___UnsupportedPlatform___ReturnsError(t *testing.T) {
	bundlePath := createTestBundle(t, []byte("lib"), "some-other-arch")
	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.ExtractLibrary(bundlePath, t.TempDir())

	if err == nil {
		t.Fatal("expected error for unsupported platform")
	}
	if !strings.Contains(err.Error(), "platform not supported") {
		t.Errorf("error = %v, want 'platform not supported'", err)
	}
}

func TestGetManifest___FileNotFound___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.GetManifest("/nonexistent/path/bundle.rbp")

	if err == nil {
		t.Fatal("expected error for file not found")
	}
}

func TestExtractLibrary___CorruptedZip___ReturnsError(t *testing.T) {
	tmpFile := filepath.Join(t.TempDir(), "bad.rbp")
	os.WriteFile(tmpFile, []byte("not a zip file"), 0o644)

	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.ExtractLibrary(tmpFile, t.TempDir())

	if err == nil {
		t.Fatal("expected error for corrupted zip")
	}
}

func TestExtractLibrary___MissingManifest___ReturnsError(t *testing.T) {
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	w, _ := zw.Create("some_file.txt")
	w.Write([]byte("content"))
	zw.Close()

	tmpFile := filepath.Join(t.TempDir(), "no-manifest.rbp")
	os.WriteFile(tmpFile, buf.Bytes(), 0o644)

	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.ExtractLibrary(tmpFile, t.TempDir())

	if err == nil {
		t.Fatal("expected error for missing manifest")
	}
	if !strings.Contains(err.Error(), "manifest") {
		t.Errorf("error = %v, want mention of manifest", err)
	}
}

func TestExtractLibrary___ChecksumMismatch___ReturnsError(t *testing.T) {
	platform := CurrentPlatform()
	libContent := []byte("original content")

	// Create bundle with correct checksum
	bundlePath := createTestBundle(t, libContent, platform)

	// Now tamper with the library inside the zip
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)

	// Read original manifest
	r, _ := zip.OpenReader(bundlePath)
	manifestData, _ := readZipEntry(&r.Reader, "manifest.json", maxManifestSize)
	r.Close()

	// Write manifest unchanged
	w, _ := zw.Create("manifest.json")
	w.Write(manifestData)

	// Write tampered library
	var libName string
	switch {
	case strings.Contains(platform, "linux"):
		libName = "libtest.so"
	case strings.Contains(platform, "darwin"):
		libName = "libtest.dylib"
	default:
		libName = "libtest.so"
	}
	w, _ = zw.Create("lib/" + platform + "/" + libName)
	w.Write([]byte("tampered content that does not match checksum"))
	zw.Close()

	tmpFile := filepath.Join(t.TempDir(), "tampered.rbp")
	os.WriteFile(tmpFile, buf.Bytes(), 0o644)

	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.ExtractLibrary(tmpFile, t.TempDir())

	if err == nil {
		t.Fatal("expected error for checksum mismatch")
	}
	if !strings.Contains(err.Error(), "checksum") {
		t.Errorf("error = %v, want checksum error", err)
	}
}

func TestVerifyChecksum___ValidSHA256___ReturnsTrue(t *testing.T) {
	data := []byte("hello rustbridge")
	hash := sha256.Sum256(data)
	checksum := hex.EncodeToString(hash[:])

	result := verifyChecksum(data, checksum)

	if !result {
		t.Error("verifyChecksum returned false for valid checksum")
	}
}

func TestVerifyChecksum___WithPrefix___HandlesCorrectly(t *testing.T) {
	data := []byte("hello rustbridge")
	hash := sha256.Sum256(data)
	checksum := "sha256:" + hex.EncodeToString(hash[:])

	result := verifyChecksum(data, checksum)

	if !result {
		t.Error("verifyChecksum returned false for valid checksum with sha256: prefix")
	}
}

func TestVerifyChecksum___WrongData___ReturnsFalse(t *testing.T) {
	data := []byte("hello rustbridge")
	hash := sha256.Sum256(data)
	checksum := hex.EncodeToString(hash[:])

	result := verifyChecksum([]byte("different data"), checksum)

	if result {
		t.Error("verifyChecksum returned true for wrong data")
	}
}

func TestListVariants___ValidBundle___ReturnsVariants(t *testing.T) {
	platform := CurrentPlatform()

	// Create a bundle with variants
	checksum1 := sha256.Sum256([]byte("release"))
	checksum2 := sha256.Sum256([]byte("debug"))
	manifest := map[string]any{
		"bundle_version": "1.0",
		"plugin": map[string]any{
			"name":    "test-plugin",
			"version": "1.0.0",
		},
		"platforms": map[string]any{
			platform: map[string]any{
				"library":         "lib/libtest.so",
				"checksum":        "sha256:" + hex.EncodeToString(checksum1[:]),
				"default_variant": "release",
				"variants": map[string]any{
					"release": map[string]any{
						"library":  "lib/release/libtest.so",
						"checksum": "sha256:" + hex.EncodeToString(checksum1[:]),
					},
					"debug": map[string]any{
						"library":  "lib/debug/libtest.so",
						"checksum": "sha256:" + hex.EncodeToString(checksum2[:]),
					},
				},
			},
		},
	}

	manifestJSON, _ := json.Marshal(manifest)
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	w, _ := zw.Create("manifest.json")
	w.Write(manifestJSON)
	zw.Close()

	tmpFile := filepath.Join(t.TempDir(), "variants.rbp")
	os.WriteFile(tmpFile, buf.Bytes(), 0o644)

	loader := NewBundleLoader(WithVerifySignatures(false))

	variants, err := loader.ListVariants(tmpFile, "")

	if err != nil {
		t.Fatalf("ListVariants error: %v", err)
	}
	if len(variants) != 2 {
		t.Fatalf("len(variants) = %d, want 2", len(variants))
	}
}

func TestExtractLibraryToTemp___ValidBundle___ExtractsToTempDir(t *testing.T) {
	libContent := []byte("fake lib for temp test")
	bundlePath := createTestBundle(t, libContent, CurrentPlatform())
	loader := NewBundleLoader(WithVerifySignatures(false))

	libPath, err := loader.ExtractLibraryToTemp(bundlePath)

	if err != nil {
		t.Fatalf("ExtractLibraryToTemp error: %v", err)
	}

	defer os.RemoveAll(filepath.Dir(libPath))

	data, err := os.ReadFile(libPath)
	if err != nil {
		t.Fatalf("ReadFile error: %v", err)
	}
	if !bytes.Equal(data, libContent) {
		t.Error("extracted content does not match original")
	}
}

const (
	signedBundleKey = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn"
	otherKey        = "RWRX0dXiesomR/SPv8ukThZBrY9f8LrZd0XFz/H5E9jtSR0G9/sRXPu0"
)

// signedBundle returns the path of a signed bundle shared by every loader's tests.
func signedBundle(t *testing.T) string {
	t.Helper()
	path := "../crates/rustbridge-bundle/testdata/signed.rbp"
	if _, err := os.Stat(path); os.IsNotExist(err) {
		t.Skip("shared test data is only in the rustbridge repository")
	}
	return path
}

func TestExtractLibrary___NoTrustedKey___ReturnsError(t *testing.T) {
	loader := NewBundleLoader()

	_, err := loader.ExtractLibrary(signedBundle(t), t.TempDir())

	if err == nil || !strings.Contains(err.Error(), "WithTrustedPublicKey") {
		t.Errorf("error = %v, want one that mentions WithTrustedPublicKey", err)
	}
}

// The signed bundle also has a file and manifest fields that this version does not know.
func TestExtractLibrary___TrustedKey___Succeeds(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))

	_, err := loader.ExtractLibrary(signedBundle(t), t.TempDir())

	if err != nil {
		t.Errorf("ExtractLibrary error: %v", err)
	}
}

func TestExtractLibrary___OtherTrustedKey___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(otherKey), WithEmbeddedKeyIntegrityOnly())

	_, err := loader.ExtractLibrary(signedBundle(t), t.TempDir())

	if err == nil {
		t.Error("expected error for a bundle signed with another key")
	}
}

func TestExtractLibrary___EmbeddedKeyIntegrityOnly___Succeeds(t *testing.T) {
	loader := NewBundleLoader(WithEmbeddedKeyIntegrityOnly())

	_, err := loader.ExtractLibrary(signedBundle(t), t.TempDir())

	if err != nil {
		t.Errorf("ExtractLibrary error: %v", err)
	}
}

func TestGetManifest___OtherTrustedKey___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(otherKey))

	_, err := loader.GetManifest(signedBundle(t))

	if err == nil {
		t.Error("expected error for a bundle signed with another key")
	}
}

func TestGetManifest___TrustedKey___Succeeds(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))

	_, err := loader.GetManifest(signedBundle(t))

	if err != nil {
		t.Errorf("GetManifest error: %v", err)
	}
}

func TestListVariants___OtherTrustedKey___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(otherKey))

	_, err := loader.ListVariants(signedBundle(t), "linux-x86_64")

	if err == nil || !strings.Contains(err.Error(), "signature") {
		t.Errorf("error = %v, want a signature error", err)
	}
}

func TestLoadBundle___EmptyTrustedKey___ReturnsError(t *testing.T) {
	_, err := LoadBundle(signedBundle(t), "")

	if err == nil || !strings.Contains(err.Error(), "WithTrustedPublicKey") {
		t.Errorf("error = %v, want one that mentions WithTrustedPublicKey", err)
	}
}

func TestBundleLoaderLoad___ValidBundle___RemovesTempDirOnClose(t *testing.T) {
	libContent, err := os.ReadFile(findHelloPlugin(t))
	if err != nil {
		t.Fatalf("ReadFile error: %v", err)
	}
	bundlePath := createTestBundle(t, libContent, CurrentPlatform())
	loader := NewBundleLoader(WithVerifySignatures(false))

	plugin, err := loader.Load(bundlePath)

	if err != nil {
		t.Fatalf("Load error: %v", err)
	}
	cleanupDir := plugin.cleanupDir
	if cleanupDir == "" {
		t.Fatal("bundle plugin has no temp dir to clean up")
	}
	if _, err := os.Stat(cleanupDir); err != nil {
		t.Fatalf("temp dir missing before Close: %v", err)
	}
	if state := plugin.State(); state != StateActive {
		t.Fatalf("State() = %s, want Active", state)
	}

	if err := plugin.Close(); err != nil {
		t.Fatalf("Close error: %v", err)
	}

	if _, err := os.Stat(cleanupDir); !os.IsNotExist(err) {
		t.Fatalf("temp dir %s still exists after Close (stat error: %v)", cleanupDir, err)
	}
}

const (
	slhDsaKey      = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj"
	otherSlhDsaKey = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftk"
)

// slhDsaBundle returns the path of the shared test bundle signed with SLH-DSA only.
func slhDsaBundle(t *testing.T) string {
	t.Helper()
	return filepath.Join(filepath.Dir(signedBundle(t)), "signed-slh-dsa.rbp")
}

// copyReplacing copies a bundle into a temporary directory, replacing one file in it.
func copyReplacing(t *testing.T, source, name string, contents []byte) string {
	t.Helper()
	original, err := zip.OpenReader(source)
	if err != nil {
		t.Fatal(err)
	}
	defer original.Close()
	var buf bytes.Buffer
	replaced := zip.NewWriter(&buf)
	for _, file := range original.File {
		data := contents
		if file.Name != name {
			data, err = readZipEntry(&original.Reader, file.Name, defaultMaxFileSize)
			if err != nil {
				t.Fatal(err)
			}
		}
		w, err := replaced.Create(file.Name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatal(err)
		}
	}
	if err := replaced.Close(); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "copy.rbp")
	if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestExtractLibrary___SlhDsaTrustedKey___Succeeds(t *testing.T) {
	for _, bundle := range []string{signedBundle(t), slhDsaBundle(t)} {
		loader := NewBundleLoader(WithTrustedPublicKey(slhDsaKey))

		_, err := loader.ExtractLibrary(bundle, t.TempDir())

		if err != nil {
			t.Errorf("%s: %v", bundle, err)
		}
	}
}

func TestGetManifest___OtherSlhDsaTrustedKey___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(otherSlhDsaKey))

	_, err := loader.GetManifest(signedBundle(t))

	if err == nil || !strings.Contains(err.Error(), "verification failed") {
		t.Errorf("error = %v, want a verification failure", err)
	}
}

func TestGetManifest___SlhDsaOnlyBundleWithEd25519Key___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))

	_, err := loader.GetManifest(slhDsaBundle(t))

	if err == nil || !strings.Contains(err.Error(), "manifest.json.minisig not found") {
		t.Errorf("error = %v, want one that says manifest.json.minisig is missing", err)
	}
}

func TestExtractLibrary___Ed25519Key___IgnoresBadSlhDsaSignature(t *testing.T) {
	bundle := copyReplacing(t, signedBundle(t), "lib/libtest.so.minisig2", []byte("bad"))
	loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))

	_, err := loader.ExtractLibrary(bundle, t.TempDir())

	if err != nil {
		t.Error(err)
	}
}

func TestExtractLibrary___SlhDsaKeyWithBadSlhDsaSignature___ReturnsError(t *testing.T) {
	bundle := copyReplacing(t, signedBundle(t), "lib/libtest.so.minisig2", []byte("bad"))
	loader := NewBundleLoader(WithTrustedPublicKey(slhDsaKey))

	_, err := loader.ExtractLibrary(bundle, t.TempDir())

	if err == nil {
		t.Error("a bad SLH-DSA signature was accepted")
	}
}

func TestExtractLibrary___EmbeddedKeys___ChecksEveryAlgorithm(t *testing.T) {
	cases := []struct {
		bundle   string
		broken   string
		succeeds bool
	}{
		{signedBundle(t), "", true},
		{slhDsaBundle(t), "", true},
		{signedBundle(t), "lib/libtest.so.minisig", false},
		{signedBundle(t), "lib/libtest.so.minisig2", false},
	}
	for _, c := range cases {
		bundle := c.bundle
		if c.broken != "" {
			bundle = copyReplacing(t, bundle, c.broken, []byte("bad"))
		}
		loader := NewBundleLoader(WithEmbeddedKeyIntegrityOnly())

		_, err := loader.ExtractLibrary(bundle, t.TempDir())

		if (err == nil) != c.succeeds {
			t.Errorf("%s with %q broken: error = %v, want success %v", c.bundle, c.broken, err, c.succeeds)
		}
	}
}

func TestGetManifest___SlhDsaOnlyBundle___HasSlhDsaKeyOnly(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(slhDsaKey))

	manifest, err := loader.GetManifest(slhDsaBundle(t))

	if err != nil {
		t.Fatal(err)
	}
	if manifest.PublicKey != "" || manifest.SlhDsaPublicKey != slhDsaKey {
		t.Errorf("keys = %q, %q; want only the SLH-DSA key", manifest.PublicKey, manifest.SlhDsaPublicKey)
	}
}

// readSignedBundle reads a file of the shared signed test bundle.
func readSignedBundle(t *testing.T, name string) []byte {
	t.Helper()
	bundle, err := zip.OpenReader(signedBundle(t))
	if err != nil {
		t.Fatal(err)
	}
	defer bundle.Close()
	data, err := readZipEntry(&bundle.Reader, name, defaultMaxFileSize)
	if err != nil {
		t.Fatal(err)
	}
	return data
}

// withManifestOfSize copies the signed bundle, with spaces after its manifest to make it size bytes long.
func withManifestOfSize(t *testing.T, size int) string {
	t.Helper()
	manifest := readSignedBundle(t, "manifest.json")
	padding := bytes.Repeat([]byte(" "), size-len(manifest))
	return copyReplacing(t, signedBundle(t), "manifest.json", append(manifest, padding...))
}

func TestGetManifest___ManifestAtSizeLimit___Succeeds(t *testing.T) {
	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.GetManifest(withManifestOfSize(t, maxManifestSize))

	if err != nil {
		t.Errorf("GetManifest error: %v", err)
	}
}

func TestGetManifest___ManifestOverSizeLimit___ReturnsError(t *testing.T) {
	loader := NewBundleLoader(WithVerifySignatures(false))

	_, err := loader.GetManifest(withManifestOfSize(t, maxManifestSize+1))

	if err == nil || !strings.Contains(err.Error(), "manifest.json is larger than 16777216 bytes") {
		t.Errorf("err = %v", err)
	}
}

func TestExtractLibrary___SignatureOverSizeLimit___ReturnsError(t *testing.T) {
	for _, file := range []string{"manifest.json.minisig", "lib/libtest.so.minisig"} {
		bundle := copyReplacing(t, signedBundle(t), file, bytes.Repeat([]byte(" "), maxSignatureSize+1))
		loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))

		_, err := loader.ExtractLibrary(bundle, t.TempDir())

		if err == nil || !strings.Contains(err.Error(), file+" is larger than 1048576 bytes") {
			t.Errorf("%s: err = %v", file, err)
		}
	}
}

func TestExtractLibrary___ZeroValueLoader___UsesDefaultLimit(t *testing.T) {
	var loader BundleLoader

	_, err := loader.ExtractLibrary(signedBundle(t), t.TempDir())

	if err != nil {
		t.Errorf("ExtractLibrary error: %v", err)
	}
}

func TestExtractLibrary___MaxFileSize___ChecksLibrary(t *testing.T) {
	size := int64(len(readSignedBundle(t, "lib/libtest.so")))
	for _, test := range []struct {
		name string
		max  int64
		ok   bool
	}{
		{"at the limit", size, true},
		{"over the limit", size - 1, false},
		{"largest value", math.MaxInt64, true},
		{"zero keeps the default", 0, true},
	} {
		dir := t.TempDir()
		loader := NewBundleLoader(WithVerifySignatures(false), WithMaxFileSize(test.max))

		_, err := loader.ExtractLibrary(signedBundle(t), dir)

		if (err == nil) != test.ok {
			t.Errorf("%s: err = %v", test.name, err)
		}
		files, _ := os.ReadDir(dir)
		if (len(files) == 1) != test.ok {
			t.Errorf("%s: extracted files = %v", test.name, files)
		}
	}
}

// Overwriting a library that is loaded, instead of replacing its file, can crash the program.
func TestExtractLibrary___OtherLibraryAtPath___LeavesOldFileUnchanged(t *testing.T) {
	loader := NewBundleLoader(WithVerifySignatures(false))
	dir := t.TempDir()
	oldPath, err := loader.ExtractLibrary(createTestBundle(t, []byte("old library"), CurrentPlatform()), dir)
	if err != nil {
		t.Fatal(err)
	}
	oldFile, err := os.Open(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	defer oldFile.Close()

	newPath, err := loader.ExtractLibrary(createTestBundle(t, []byte("new"), CurrentPlatform()), dir)

	if err != nil || newPath != oldPath {
		t.Fatalf("ExtractLibrary = %q, %v", newPath, err)
	}
	if data, _ := io.ReadAll(oldFile); string(data) != "old library" {
		t.Errorf("the old file contains %q", data)
	}
	if data, _ := os.ReadFile(newPath); string(data) != "new" {
		t.Errorf("the new file contains %q", data)
	}
	if files, _ := os.ReadDir(dir); len(files) != 1 {
		t.Errorf("files in the directory: %v", files)
	}
}

func TestExtractLibrary___SameLibraryAtPath___KeepsFile(t *testing.T) {
	loader := NewBundleLoader(WithTrustedPublicKey(signedBundleKey))
	dir := t.TempDir()
	path, err := loader.ExtractLibrary(signedBundle(t), dir)
	if err != nil {
		t.Fatal(err)
	}
	before, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}

	_, err = loader.ExtractLibrary(signedBundle(t), dir)

	after, statErr := os.Stat(path)
	if err != nil || statErr != nil {
		t.Fatalf("ExtractLibrary error: %v, Stat error: %v", err, statErr)
	}
	if !os.SameFile(before, after) || !before.ModTime().Equal(after.ModTime()) {
		t.Error("the file was written again")
	}
}

func TestExtractLibrary___SharedMalformedBundles___HaveExpectedResult(t *testing.T) {
	data, err := os.ReadFile(filepath.Join(filepath.Dir(signedBundle(t)), "malformed_bundles.json"))
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct{ Name, Check, Uses, Result, Bundle string }
	if err := json.Unmarshal(data, &cases); err != nil {
		t.Fatal(err)
	}
	options := map[string]BundleOption{
		"none":     WithVerifySignatures(false),
		"trusted":  WithTrustedPublicKey(signedBundleKey),
		"embedded": WithEmbeddedKeyIntegrityOnly(),
	}
	for _, test := range cases {
		t.Run(test.Name, func(t *testing.T) {
			bundle, err := hex.DecodeString(test.Bundle)
			if err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(t.TempDir(), "test.rbp")
			if err := os.WriteFile(path, bundle, 0o644); err != nil {
				t.Fatal(err)
			}
			loader := NewBundleLoader(options[test.Check])

			_, err = loader.ExtractLibrary(path, t.TempDir())

			// This loader does not read schemas or extract bridges
			if test.Result == "loads" && err != nil || test.Result == "fails" && test.Uses == "library" && err == nil {
				t.Errorf("result should be %q, error = %v", test.Result, err)
			}
			loader.ListVariants(path, "")
		})
	}
}
