package io.github.jrobhoward.rustbridge;

import org.junit.jupiter.api.DynamicTest;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.TestFactory;
import org.junit.jupiter.api.condition.DisabledOnOs;
import org.junit.jupiter.api.condition.OS;
import org.junit.jupiter.api.io.TempDir;
import tools.jackson.databind.JsonNode;

import java.io.FileOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.security.SignatureException;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import java.util.stream.StreamSupport;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipInputStream;
import java.util.zip.ZipOutputStream;

import static org.junit.jupiter.api.Assertions.*;

class BundleLoaderTest {

    // A signed bundle shared by every loader's tests
    private static final Path SIGNED_BUNDLE = Path.of("../../crates/rustbridge-bundle/testdata/signed.rbp");
    private static final String SIGNED_BUNDLE_KEY = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn";
    private static final String OTHER_KEY = "RWRX0dXiesomR/SPv8ukThZBrY9f8LrZd0XFz/H5E9jtSR0G9/sRXPu0";
    // Signed with SLH-DSA only
    private static final Path SLH_DSA_BUNDLE = Path.of("../../crates/rustbridge-bundle/testdata/signed-slh-dsa.rbp");
    private static final String SLH_DSA_KEY = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj";
    private static final String OTHER_SLH_DSA_KEY = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftk";

    @TempDir
    Path tempDir;

    @Test
    void builder___no_bundle_path___throws_exception() {
        IllegalStateException exception = assertThrows(IllegalStateException.class, () -> {
            BundleLoader.builder().build();
        });

        assertTrue(exception.getMessage().contains("bundlePath"));
    }

    @Test
    void builder___nonexistent_path___throws_exception() {
        assertThrows(IOException.class, () -> {
            BundleLoader.builder()
                    .bundlePath("/nonexistent/path/bundle.rbp")
                    .build();
        });
    }

    @Test
    void builder___path_as_string___works() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath.toString())
                .verifySignatures(false)
                .build()) {

            assertNotNull(loader);
            assertNotNull(loader.getManifest());
        }
    }

    @Test
    void builder___path_as_path___works() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            assertNotNull(loader);
        }
    }

    @Test
    void builder___verify_signatures_default___is_true() throws IOException {
        Path bundlePath = createMinimalBundle();

        IOException exception = assertThrows(IOException.class, () -> {
            BundleLoader.builder()
                    .bundlePath(bundlePath)
                    .build();
        });

        assertTrue(exception.getMessage().contains("trustedPublicKey()"));
    }

    @Test
    void builder___signed_bundle_without_trusted_key___throws_exception() {
        IOException exception = assertThrows(IOException.class, () ->
                BundleLoader.builder().bundlePath(SIGNED_BUNDLE).build());

        assertTrue(exception.getMessage().contains("trustedPublicKey()"));
    }

    // The signed bundle also has a file and manifest fields that this version does not know
    @Test
    void extractLibrary___trusted_key___succeeds() throws Exception {
        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(SIGNED_BUNDLE)
                .trustedPublicKey(SIGNED_BUNDLE_KEY)
                .build()) {

            Path library = loader.extractLibrary();

            assertTrue(Files.exists(library));
        }
    }

    @Test
    void extractLibrary___existing_file___throws_exception_and_keeps_file() throws Exception {
        try (BundleLoader loader = unverified(SIGNED_BUNDLE).build()) {
            Path existing = Files.writeString(tempDir.resolve("libtest.so"), "existing");

            IOException exception = assertThrows(IOException.class, () -> loader.extractLibrary(tempDir));

            assertTrue(exception.getMessage().contains("already exists"));
            assertEquals("existing", Files.readString(existing));
        }
    }

    @Test
    @DisabledOnOs(OS.WINDOWS) // Creating a symbolic link needs a privilege there
    void extractLibrary___dangling_symbolic_link___throws_exception_and_does_not_follow_it() throws Exception {
        try (BundleLoader loader = unverified(SIGNED_BUNDLE).build()) {
            Path target = tempDir.resolve("target");
            Files.createSymbolicLink(tempDir.resolve("libtest.so"), target);

            IOException exception = assertThrows(IOException.class, () -> loader.extractLibrary(tempDir));

            assertTrue(exception.getMessage().contains("already exists"));
            assertFalse(Files.exists(target));
        }
    }

    @Test
    void builder___other_trusted_key___throws_exception() {
        assertThrows(IOException.class, () ->
                BundleLoader.builder()
                        .bundlePath(SIGNED_BUNDLE)
                        .trustedPublicKey(OTHER_KEY)
                        .embeddedKeyIntegrityOnly(true)
                        .build());
    }

    @Test
    void extractLibrary___embedded_key_integrity_only___succeeds() throws Exception {
        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(SIGNED_BUNDLE)
                .embeddedKeyIntegrityOnly(true)
                .build()) {

            Path library = loader.extractLibrary();

            assertTrue(Files.exists(library));
        }
    }

    @Test
    void extractLibrary___slh_dsa_trusted_key___succeeds() throws Exception {
        for (Path bundle : List.of(SIGNED_BUNDLE, SLH_DSA_BUNDLE)) {
            try (BundleLoader loader = BundleLoader.builder()
                    .bundlePath(bundle)
                    .trustedPublicKey(SLH_DSA_KEY)
                    .build()) {

                Path library = loader.extractLibrary(tempDir.resolve(bundle.getFileName().toString()));

                assertTrue(Files.exists(library), bundle.toString());
            }
        }
    }

    @Test
    void builder___other_slh_dsa_trusted_key___throws_exception() {
        assertThrows(IOException.class, () ->
                BundleLoader.builder()
                        .bundlePath(SIGNED_BUNDLE)
                        .trustedPublicKey(OTHER_SLH_DSA_KEY)
                        .build());
    }

    @Test
    void builder___slh_dsa_only_bundle_with_ed25519_key___throws_exception() {
        IOException exception = assertThrows(IOException.class, () ->
                BundleLoader.builder()
                        .bundlePath(SLH_DSA_BUNDLE)
                        .trustedPublicKey(SIGNED_BUNDLE_KEY)
                        .build());

        assertTrue(exception.getMessage().contains("manifest.json.minisig not found"), exception.getMessage());
    }

    @Test
    void extractLibrary___ed25519_key___ignores_bad_slh_dsa_signature() throws Exception {
        Path bundle = copyReplacing(SIGNED_BUNDLE, "lib/libtest.so.minisig2", "bad");

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundle)
                .trustedPublicKey(SIGNED_BUNDLE_KEY)
                .build()) {

            Path library = loader.extractLibrary();

            assertTrue(Files.exists(library));
        }
    }

    @Test
    void extractLibrary___slh_dsa_key_with_bad_slh_dsa_signature___throws_exception() throws Exception {
        Path bundle = copyReplacing(SIGNED_BUNDLE, "lib/libtest.so.minisig2", "bad");

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundle)
                .trustedPublicKey(SLH_DSA_KEY)
                .build()) {

            assertThrows(SignatureException.class, loader::extractLibrary);
        }
    }

    @Test
    void extractLibrary___embedded_keys___checks_both_algorithms() throws Exception {
        Path badEd25519 = copyReplacing(SIGNED_BUNDLE, "lib/libtest.so.minisig", "bad");
        Path badSlhDsa = copyReplacing(SIGNED_BUNDLE, "lib/libtest.so.minisig2", "bad");

        for (Path bundle : List.of(SIGNED_BUNDLE, SLH_DSA_BUNDLE)) {
            try (BundleLoader loader = BundleLoader.builder().bundlePath(bundle).embeddedKeyIntegrityOnly(true).build()) {
                assertTrue(Files.exists(loader.extractLibrary(tempDir.resolve(bundle.getFileName().toString()))));
            }
        }
        for (Path bundle : List.of(badEd25519, badSlhDsa)) {
            try (BundleLoader loader = BundleLoader.builder().bundlePath(bundle).embeddedKeyIntegrityOnly(true).build()) {
                assertThrows(SignatureException.class, loader::extractLibrary, bundle.toString());
            }
        }
    }

    @Test
    void getManifest___slh_dsa_only_bundle___has_slh_dsa_key_only() throws Exception {
        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(SLH_DSA_BUNDLE)
                .trustedPublicKey(SLH_DSA_KEY)
                .build()) {

            assertNull(loader.getManifest().publicKey);
            assertEquals(SLH_DSA_KEY, loader.getManifest().slhDsaPublicKey);
        }
    }

    /**
     * Copy a bundle into the temporary directory, replacing one file in it.
     */
    private Path copyReplacing(Path source, String name, String contents) throws IOException {
        Path copy = Files.createTempFile(tempDir, "bundle", ".rbp");
        try (var in = new ZipInputStream(Files.newInputStream(source));
             var out = new ZipOutputStream(Files.newOutputStream(copy))) {
            for (var entry = in.getNextEntry(); entry != null; entry = in.getNextEntry()) {
                byte[] data = entry.getName().equals(name)
                        ? contents.getBytes(StandardCharsets.UTF_8)
                        : in.readAllBytes();
                out.putNextEntry(new ZipEntry(entry.getName()));
                out.write(data);
                out.closeEntry();
            }
        }
        return copy;
    }

    @Test
    void extractLibrary___program_exits___deletes_directory() throws Exception {
        Process process = new ProcessBuilder(
                Path.of(System.getProperty("java.home"), "bin", "java").toString(),
                "-cp", System.getProperty("java.class.path"),
                ExtractLibrary.class.getName())
                .redirectError(ProcessBuilder.Redirect.INHERIT)
                .start();
        String library = new String(process.getInputStream().readAllBytes(), StandardCharsets.UTF_8).strip();

        assertEquals(0, process.waitFor());
        assertFalse(library.isEmpty());
        assertFalse(Files.exists(Path.of(library).getParent()));
    }

    /** A program that extracts the library, prints its path and exits. */
    static class ExtractLibrary {
        public static void main(String[] args) throws Exception {
            try (BundleLoader loader = BundleLoader.builder()
                    .bundlePath(SIGNED_BUNDLE)
                    .verifySignatures(false)
                    .build()) {
                System.out.println(loader.extractLibrary());
            }
        }
    }

    @Test
    void getManifest___returns_parsed_manifest() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            BundleLoader.BundleManifest manifest = loader.getManifest();

            assertNotNull(manifest);
            assertEquals("1.0", manifest.bundleVersion);
            assertNotNull(manifest.plugin);
            assertEquals("test-plugin", manifest.plugin.name());
            assertEquals("1.0.0", manifest.plugin.version());
        }
    }

    @Test
    void listFiles___returns_all_files() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            List<String> files = loader.listFiles();

            assertTrue(files.contains("manifest.json"));
        }
    }

    @Test
    void extractLibrary___unsupported_platform___throws_exception() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            IOException exception = assertThrows(IOException.class, () -> {
                loader.extractLibrary("unknown-platform", tempDir);
            });

            assertTrue(exception.getMessage().contains("not supported"));
        }
    }

    @Test
    void extractLibrary___missing_library_file___throws_exception() throws IOException {
        Path bundlePath = createBundleWithPlatformButNoLibrary();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            IOException exception = assertThrows(IOException.class, () -> {
                loader.extractLibrary("linux-x86_64", tempDir);
            });

            assertTrue(exception.getMessage().contains("not found"));
        }
    }

    @Test
    void extractLibrary___checksum_mismatch___throws_exception() throws IOException {
        Path bundlePath = createBundleWithBadChecksum();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            IOException exception = assertThrows(IOException.class, () -> {
                loader.extractLibrary("linux-x86_64", tempDir);
            });

            assertTrue(exception.getMessage().contains("Checksum"));
        }
    }

    @Test
    void extractLibrary___valid_checksum___succeeds() throws IOException, SignatureException {
        Path bundlePath = createBundleWithValidLibrary();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            Path extractedLib = loader.extractLibrary("linux-x86_64", tempDir);

            assertTrue(Files.exists(extractedLib));
            assertTrue(extractedLib.toString().contains("libtest.so"));
        }
    }

    @Test
    void getSchemas___no_schemas___returns_empty_map() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            Map<String, BundleLoader.BundleManifest.SchemaInfo> schemas = loader.getSchemas();

            assertTrue(schemas.isEmpty());
        }
    }

    @Test
    void extractSchema___missing_schema___throws_exception() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            IOException exception = assertThrows(IOException.class, () -> {
                loader.extractSchema("nonexistent.h", tempDir);
            });

            assertTrue(exception.getMessage().contains("not found"));
        }
    }

    @Test
    void readSchema___valid_schema___returns_content() throws IOException {
        Path bundlePath = createBundleWithSchema();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            String content = loader.readSchema("messages.h");

            assertTrue(content.contains("typedef struct"));
        }
    }

    @Test
    void readSchema___missing_schema___throws_exception() throws IOException {
        Path bundlePath = createMinimalBundle();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            IOException exception = assertThrows(IOException.class, () -> {
                loader.readSchema("nonexistent.h");
            });

            assertTrue(exception.getMessage().contains("not found"));
        }
    }

    @Test
    void extractSchema___valid_schema___extracts_to_file() throws IOException {
        Path bundlePath = createBundleWithSchema();

        try (BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build()) {

            Path schemaPath = loader.extractSchema("messages.h", tempDir.resolve("schemas"));

            assertTrue(Files.exists(schemaPath));
            String content = Files.readString(schemaPath);
            assertTrue(content.contains("typedef struct"));
        }
    }

    /** The schema names shared by every loader that extracts schemas. */
    @TestFactory
    Stream<DynamicTest> extractSchema___shared_schema_name___stays_in_output_dir() {
        Path path = Path.of("../../crates/rustbridge-bundle/testdata/schema_names.json");
        JsonNode cases = JsonMapper.getInstance().readTree(path.toFile());

        return StreamSupport.stream(cases.spliterator(), false)
                .map(testCase -> DynamicTest.dynamicTest(testCase.get("name").asString(), () -> {
                    String schemaName = testCase.get("schema").asString();
                    Path root = Files.createTempDirectory(tempDir, "schema-name");
                    Path outputDir = root.resolve("a/b/schemas");
                    Path bundlePath = createBundleWithSchema(root.resolve("test.rbp"), schemaName);

                    try (BundleLoader loader = BundleLoader.builder()
                            .bundlePath(bundlePath)
                            .verifySignatures(false)
                            .build()) {
                        if (testCase.get("valid").asBoolean()) {
                            Path schemaPath = loader.extractSchema(schemaName, outputDir);

                            assertEquals(outputDir.resolve(schemaName), schemaPath);
                            assertTrue(Files.readString(schemaPath).contains("typedef struct"));
                        } else {
                            assertThrows(IOException.class, () -> loader.extractSchema(schemaName, outputDir));

                            assertEquals(Set.of(bundlePath), filesIn(root));
                        }
                    }
                }));
    }

    @Test
    void build___bundle_changes_while_loading___reports_only_signed_manifest() throws Exception {
        Path bundle = Files.copy(SIGNED_BUNDLE, tempDir.resolve("changing.rbp"));
        ByteBuffer signed = ByteBuffer.wrap(Files.readAllBytes(SIGNED_BUNDLE));
        ByteBuffer swapped = ByteBuffer.wrap(
                Files.readAllBytes(SIGNED_BUNDLE.resolveSibling("signed-swapped.rbp")));
        AtomicBoolean stop = new AtomicBoolean();
        Map<String, Integer> loadedNames = new HashMap<>();

        try (FileChannel file = FileChannel.open(bundle, StandardOpenOption.WRITE)) {
            Thread writer = new Thread(() -> {
                while (!stop.get()) {
                    try {
                        file.write(swapped.duplicate(), 0);
                        file.write(signed.duplicate(), 0);
                    } catch (IOException e) {
                        throw new UncheckedIOException(e);
                    }
                }
            });
            writer.start();
            for (int i = 0; i < 200; i++) {
                try (BundleLoader loader = BundleLoader.builder()
                        .bundlePath(bundle).trustedPublicKey(SIGNED_BUNDLE_KEY).build()) {
                    loadedNames.merge(loader.getManifest().plugin.name(), 1, Integer::sum);
                } catch (IOException | RuntimeException e) {
                    // It loaded the unsigned manifest, or parts of both
                }
            }
            stop.set(true);
            writer.join();
        }

        assertEquals(Set.of("signed-test"), loadedNames.keySet(), loadedNames.toString());
    }

    private interface LoaderAction {
        void run(BundleLoader loader) throws IOException, SignatureException;
    }

    @TestFactory
    Stream<DynamicTest> malformedBundles___shared_cases___have_expected_result() throws IOException {
        Path path = Path.of("../../crates/rustbridge-bundle/testdata/malformed_bundles.json");
        JsonNode cases = JsonMapper.getInstance().readTree(Files.readAllBytes(path));

        return StreamSupport.stream(cases.spliterator(), false)
                .map(c -> DynamicTest.dynamicTest(c.get("name").asString(), () -> checkMalformedBundle(c)));
    }

    private void checkMalformedBundle(JsonNode malformed) throws IOException {
        Path directory = Files.createTempDirectory(tempDir, "malformed");
        Path bundle = directory.resolve("test.rbp");
        Files.write(bundle, HexFormat.of().parseHex(malformed.get("bundle").asString()));
        BundleLoader.Builder builder = BundleLoader.builder().bundlePath(bundle);
        switch (malformed.get("check").asString()) {
            case "trusted" -> builder.trustedPublicKey(SIGNED_BUNDLE_KEY);
            case "embedded" -> builder.embeddedKeyIntegrityOnly(true);
            default -> builder.verifySignatures(false);
        }
        List<LoaderAction> actions = switch (malformed.get("uses").asString()) {
            case "library" -> List.of(
                    loader -> loader.extractLibrary(directory.resolve("out")), BundleLoader::extractLibrary);
            case "schema" -> List.of(
                    loader -> loader.readSchema("messages.json"),
                    loader -> loader.extractSchema("messages.json", directory.resolve("out")));
            default -> List.of(); // This loader does not extract bridges
        };

        // Any other exception is not documented, and fails the test
        for (LoaderAction action : actions) {
            boolean loaded;
            try (BundleLoader loader = builder.build()) {
                action.run(loader);
                loaded = true;
            } catch (IOException | SignatureException e) {
                loaded = false;
            }

            if (!malformed.get("result").asString().equals("either")) {
                assertEquals(malformed.get("result").asString().equals("loads"), loaded);
            }
        }
        try (BundleLoader loader = builder.build()) {
            loader.getDefaultVariant("linux-x86_64");
            loader.listFiles();
            loader.listVariants("linux-x86_64");
        } catch (IOException e) {
            assertNotEquals("loads", malformed.get("result").asString());
        }
    }

    private static BundleLoader.Builder unverified(Path bundlePath) {
        return BundleLoader.builder().bundlePath(bundlePath).verifySignatures(false);
    }

    /** A copy of the signed bundle, with spaces after its manifest to make it this many bytes long. */
    private Path copyWithManifestOfSize(int size) throws IOException {
        try (ZipFile bundle = new ZipFile(SIGNED_BUNDLE.toFile())) {
            byte[] manifest = bundle.getInputStream(bundle.getEntry("manifest.json")).readAllBytes();
            String padding = " ".repeat(size - manifest.length);
            return copyReplacing(SIGNED_BUNDLE, "manifest.json", new String(manifest, StandardCharsets.UTF_8) + padding);
        }
    }

    @Test
    void build___manifest_at_size_limit___succeeds() throws IOException {
        Path bundle = copyWithManifestOfSize(16 * 1024 * 1024);

        try (BundleLoader loader = unverified(bundle).build()) {
            assertNotNull(loader.getManifest());
        }
    }

    @Test
    void build___manifest_over_size_limit___throws_exception() throws IOException {
        Path bundle = copyWithManifestOfSize(16 * 1024 * 1024 + 1);

        IOException exception = assertThrows(IOException.class, () -> unverified(bundle).build());

        assertTrue(exception.getMessage().contains("manifest.json is larger than 16777216 bytes"));
    }

    @Test
    void extractLibrary___signature_over_size_limit___throws_exception() throws IOException {
        for (String file : List.of("manifest.json.minisig", "lib/libtest.so.minisig")) {
            Path bundle = copyReplacing(SIGNED_BUNDLE, file, " ".repeat(1024 * 1024 + 1));

            IOException exception = assertThrows(IOException.class, () -> {
                try (BundleLoader loader = BundleLoader.builder()
                        .bundlePath(bundle).trustedPublicKey(SIGNED_BUNDLE_KEY).build()) {
                    loader.extractLibrary(tempDir.resolve("out"));
                }
            });

            assertTrue(exception.getMessage().contains(file + " is larger than 1048576 bytes"));
        }
    }

    @Test
    void maxFileSize___library_at_limit___is_extracted() throws Exception {
        long size = signedLibrarySize();

        try (BundleLoader loader = unverified(SIGNED_BUNDLE).maxFileSize(size).build()) {
            Path library = loader.extractLibrary(tempDir.resolve("out"));

            assertEquals(size, Files.size(library));
        }
    }

    @Test
    void maxFileSize___library_over_limit___writes_nothing() throws Exception {
        try (BundleLoader loader = unverified(SIGNED_BUNDLE).maxFileSize(signedLibrarySize() - 1).build()) {
            IOException exception = assertThrows(IOException.class,
                    () -> loader.extractLibrary(tempDir.resolve("out")));

            assertTrue(exception.getMessage().contains("is larger than"));
            assertFalse(Files.exists(tempDir.resolve("out")));
        }
    }

    @Test
    void maxFileSize___larger_than_an_array___reads_files() throws Exception {
        try (BundleLoader loader = unverified(SIGNED_BUNDLE).maxFileSize(Long.MAX_VALUE).build()) {
            assertTrue(Files.exists(loader.extractLibrary(tempDir.resolve("out"))));
        }
    }

    @Test
    void maxFileSize___zero___throws_exception() {
        BundleLoader.Builder builder = BundleLoader.builder();

        assertThrows(IllegalArgumentException.class, () -> builder.maxFileSize(0));
    }

    private static long signedLibrarySize() throws IOException {
        try (ZipFile bundle = new ZipFile(SIGNED_BUNDLE.toFile())) {
            return bundle.getEntry("lib/libtest.so").getSize();
        }
    }

    @Test
    void close___can_be_called_multiple_times() throws IOException {
        Path bundlePath = createMinimalBundle();

        BundleLoader loader = BundleLoader.builder()
                .bundlePath(bundlePath)
                .verifySignatures(false)
                .build();

        assertDoesNotThrow(() -> {
            loader.close();
            loader.close();
        });
    }

    @Test
    void bundle___without_manifest___throws_exception() throws IOException {
        Path bundlePath = createBundleWithoutManifest();

        IOException exception = assertThrows(IOException.class, () -> {
            BundleLoader.builder()
                    .bundlePath(bundlePath)
                    .verifySignatures(false)
                    .build();
        });

        assertTrue(exception.getMessage().contains("manifest.json"));
    }

    // Helper methods to create test bundles

    private Path createMinimalBundle() throws IOException {
        Path bundlePath = tempDir.resolve("test.rbp");

        String manifest = """
                {
                    "bundle_version": "1.0",
                    "plugin": {
                        "name": "test-plugin",
                        "version": "1.0.0"
                    },
                    "platforms": {}
                }
                """;

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry entry = new ZipEntry("manifest.json");
            zos.putNextEntry(entry);
            zos.write(manifest.getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();
        }

        return bundlePath;
    }

    private Path createBundleWithPlatformButNoLibrary() throws IOException {
        Path bundlePath = tempDir.resolve("test.rbp");

        String manifest = """
                {
                    "bundle_version": "1.0",
                    "plugin": {
                        "name": "test-plugin",
                        "version": "1.0.0"
                    },
                    "platforms": {
                        "linux-x86_64": {
                            "library": "lib/linux-x86_64/libtest.so",
                            "checksum": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                        }
                    }
                }
                """;

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry entry = new ZipEntry("manifest.json");
            zos.putNextEntry(entry);
            zos.write(manifest.getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();
        }

        return bundlePath;
    }

    private static Set<Path> filesIn(Path directory) throws IOException {
        try (Stream<Path> paths = Files.walk(directory)) {
            return paths.filter(Files::isRegularFile).collect(Collectors.toSet());
        }
    }

    private Path createBundleWithSchema() throws IOException {
        return createBundleWithSchema(tempDir.resolve("test-schema.rbp"), "messages.h");
    }

    private Path createBundleWithSchema(Path bundlePath, String schemaName) throws IOException {
        byte[] schemaContent = """
                // Auto-generated header
                typedef struct {
                    uint32_t version;
                    uint8_t key[64];
                } SmallRequest;
                """.getBytes(StandardCharsets.UTF_8);
        String schemaChecksum = sha256Hex(schemaContent);

        String manifest = """
                {
                    "bundle_version": "1.0",
                    "plugin": {
                        "name": "test-plugin",
                        "version": "1.0.0"
                    },
                    "platforms": {},
                    "schemas": {
                        %s: {
                            "path": "schemas/messages.h",
                            "format": "c-header",
                            "checksum": "sha256:%s",
                            "description": "C struct definitions"
                        }
                    }
                }
                """.formatted(JsonMapper.getInstance().writeValueAsString(schemaName), schemaChecksum);

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry manifestEntry = new ZipEntry("manifest.json");
            zos.putNextEntry(manifestEntry);
            zos.write(manifest.getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();

            ZipEntry schemaEntry = new ZipEntry("schemas/messages.h");
            zos.putNextEntry(schemaEntry);
            zos.write(schemaContent);
            zos.closeEntry();
        }

        return bundlePath;
    }

    private Path createBundleWithBadChecksum() throws IOException {
        Path bundlePath = tempDir.resolve("test.rbp");

        String manifest = """
                {
                    "bundle_version": "1.0",
                    "plugin": {
                        "name": "test-plugin",
                        "version": "1.0.0"
                    },
                    "platforms": {
                        "linux-x86_64": {
                            "library": "lib/linux-x86_64/libtest.so",
                            "checksum": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                        }
                    }
                }
                """;

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry manifestEntry = new ZipEntry("manifest.json");
            zos.putNextEntry(manifestEntry);
            zos.write(manifest.getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();

            ZipEntry libEntry = new ZipEntry("lib/linux-x86_64/libtest.so");
            zos.putNextEntry(libEntry);
            zos.write("fake library content".getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();
        }

        return bundlePath;
    }

    private Path createBundleWithValidLibrary() throws IOException {
        Path bundlePath = tempDir.resolve("test.rbp");

        byte[] libContent = "fake library content for testing".getBytes(StandardCharsets.UTF_8);
        String checksum = sha256Hex(libContent);

        String manifest = """
                {
                    "bundle_version": "1.0",
                    "plugin": {
                        "name": "test-plugin",
                        "version": "1.0.0"
                    },
                    "platforms": {
                        "linux-x86_64": {
                            "library": "lib/linux-x86_64/libtest.so",
                            "checksum": "sha256:%s"
                        }
                    }
                }
                """.formatted(checksum);

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry manifestEntry = new ZipEntry("manifest.json");
            zos.putNextEntry(manifestEntry);
            zos.write(manifest.getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();

            ZipEntry libEntry = new ZipEntry("lib/linux-x86_64/libtest.so");
            zos.putNextEntry(libEntry);
            zos.write(libContent);
            zos.closeEntry();
        }

        return bundlePath;
    }

    private Path createBundleWithoutManifest() throws IOException {
        Path bundlePath = tempDir.resolve("test.rbp");

        try (ZipOutputStream zos = new ZipOutputStream(new FileOutputStream(bundlePath.toFile()))) {
            ZipEntry entry = new ZipEntry("some-file.txt");
            zos.putNextEntry(entry);
            zos.write("content".getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();
        }

        return bundlePath;
    }

    private String sha256Hex(byte[] data) {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            byte[] hash = digest.digest(data);
            StringBuilder sb = new StringBuilder();
            for (byte b : hash) {
                sb.append(String.format("%02x", b));
            }
            return sb.toString();
        } catch (NoSuchAlgorithmException e) {
            throw new RuntimeException(e);
        }
    }
}
