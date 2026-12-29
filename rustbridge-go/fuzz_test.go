package rustbridge

import (
	"archive/zip"
	"bytes"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

// Run one of these with, for example,
//
//	go test -run '^$' -fuzz FuzzExtractLibrary___AnyManifest -fuzztime 1m .
//
// Without -fuzz, `go test` runs them with only their seeds.

const (
	testdataDir  = "../crates/rustbridge-bundle/testdata"
	fuzzPlatform = "linux-x86_64"
)

// addMalformedBundles adds the bundles that every host's tests share as seeds. Many have a null
// in the manifest, which a fuzzer is slow to find.
func addMalformedBundles(f *testing.F, seed func(bundle []byte) []byte) {
	f.Helper()
	data, err := os.ReadFile(filepath.Join(testdataDir, "malformed_bundles.json"))
	if err != nil {
		f.Fatal(err)
	}
	var cases []struct{ Bundle string }
	if err := json.Unmarshal(data, &cases); err != nil {
		f.Fatal(err)
	}
	for _, test := range cases {
		bundle, err := hex.DecodeString(test.Bundle)
		if err != nil {
			f.Fatal(err)
		}
		f.Add(seed(bundle))
	}
}

// useBundle does everything that a host does with a bundle. It may fail, but must not panic, and
// must not write outside the output directory.
func useBundle(t *testing.T, bundle []byte) {
	t.Helper()
	dir := t.TempDir()
	path := filepath.Join(dir, "test.rbp")
	if err := os.WriteFile(path, bundle, 0o600); err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(dir, "out")
	if err := os.Mkdir(out, 0o700); err != nil {
		t.Fatal(err)
	}

	for _, option := range []BundleOption{
		WithTrustedPublicKey(signedBundleKey),
		WithEmbeddedKeyIntegrityOnly(),
		WithVerifySignatures(false),
	} {
		loader := NewBundleLoader(option, WithMaxFileSize(1<<20))
		if library, err := loader.ExtractLibrary(path, out); err == nil && filepath.Dir(library) != out {
			t.Errorf("extracted to %q", library)
		}
		loader.ListVariants(path, fuzzPlatform)
		manifest, err := loader.GetManifest(path)
		if err != nil {
			continue
		}
		manifest.GetEffectiveBuildInfo(fuzzPlatform, "release")
		manifest.GetEffectiveSbom(fuzzPlatform, "release")
		manifest.GetEffectiveSchemas(fuzzPlatform, "release")
		manifest.GetEffectiveSchemaChecksum(fuzzPlatform, "release")
	}

	if files, err := os.ReadDir(dir); err != nil || len(files) != 2 {
		t.Errorf("a file was written outside the output directory: %v, error %v", files, err)
	}
}

func FuzzExtractLibrary___AnyFile___DoesNotPanic(f *testing.F) {
	addMalformedBundles(f, func(bundle []byte) []byte { return bundle })

	f.Fuzz(useBundle)
}

// The manifest is put in a valid zip file: changing one in place would only make its CRC-32 wrong.
func FuzzExtractLibrary___AnyManifest___DoesNotPanic(f *testing.F) {
	addMalformedBundles(f, func(bundle []byte) []byte {
		archive, err := zip.NewReader(bytes.NewReader(bundle), int64(len(bundle)))
		if err != nil {
			return nil
		}
		manifest, err := readZipEntry(archive, "manifest.json", maxManifestSize)
		if err != nil {
			return nil
		}
		return manifest
	})

	f.Fuzz(func(t *testing.T, manifest []byte) {
		var bundle bytes.Buffer
		archive := zip.NewWriter(&bundle)
		for name, contents := range map[string][]byte{
			"manifest.json":  manifest,
			"lib/libtest.so": []byte("not a real library"),
		} {
			file, err := archive.CreateHeader(&zip.FileHeader{Name: name, Method: zip.Store})
			if err != nil {
				t.Fatal(err)
			}
			if _, err := file.Write(contents); err != nil {
				t.Fatal(err)
			}
		}
		if err := archive.Close(); err != nil {
			t.Fatal(err)
		}

		useBundle(t, bundle.Bytes())
	})
}

func FuzzMinisignVerifier___AnyKeyAndSignature___DoesNotPanic(f *testing.F) {
	for _, name := range []string{"minisign_vectors.json", "minisign2_vectors.json"} {
		data, err := os.ReadFile(filepath.Join(testdataDir, name))
		if err != nil {
			f.Fatal(err)
		}
		var vectors []struct {
			PublicKey string `json:"public_key"`
			Data      string
			Signature string
		}
		if err := json.Unmarshal(data, &vectors); err != nil {
			f.Fatal(err)
		}
		for _, vector := range vectors {
			f.Add(vector.PublicKey, []byte(vector.Data), vector.Signature)
		}
	}

	f.Fuzz(func(t *testing.T, publicKey string, data []byte, signature string) {
		verifier, err := NewMinisignVerifier(publicKey)
		if err != nil {
			return
		}
		verifier.Verify(data, signature)
	})
}
