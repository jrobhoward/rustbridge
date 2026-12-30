package io.github.jrobhoward.rustbridge;

import com.fasterxml.jackson.annotation.JsonProperty;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;
import tools.jackson.core.JacksonException;
import tools.jackson.databind.DeserializationFeature;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.InvalidKeyException;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.security.SignatureException;
import java.util.*;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Loader for rustbridge plugin bundles (.rbp files).
 *
 * <p>Provides functionality to:
 * <ul>
 *   <li>Extract and parse bundle manifests</li>
 *   <li>Extract platform-specific libraries</li>
 *   <li>Verify SHA256 checksums</li>
 *   <li>Verify minisign signatures (optional)</li>
 * </ul>
 *
 * <h2>Usage</h2>
 * <pre>{@code
 * // Load with signature verification
 * BundleLoader loader = BundleLoader.builder()
 *     .bundlePath("my-plugin-1.0.0.rbp")
 *     .trustedPublicKey("U0...") // or an Ed25519 key, "RW..."
 *     .build();
 *
 * Path libPath = loader.extractLibrary();
 *
 * // Load without signature verification (development only)
 * BundleLoader loader = BundleLoader.builder()
 *     .bundlePath("my-plugin-1.0.0.rbp")
 *     .verifySignatures(false)
 *     .build();
 * }</pre>
 */
public class BundleLoader implements AutoCloseable {
    /**
     * Finds what a schema name must not have, because the schema is written to a file of that name:
     * an empty, "." or ".." part, which includes absolute paths, or a drive ("C:") or NUL character.
     * Windows ignores spaces and dots at the end of a part, so ".. " counts as "..". The rule is the
     * same on every OS and in every loader: see schema_names.json in rustbridge-bundle's test data.
     */
    private static final Pattern UNSAFE_SCHEMA_NAME =
            Pattern.compile("[:\\x00]|(?:^|[/\\\\])[. ]*(?:[/\\\\]|\\z)");

    /**
     * The largest manifest that is read, in bytes. The manifest is read before anything is
     * verified, and a small bundle can contain a file that decompresses to many gigabytes.
     */
    private static final long MAX_MANIFEST_SIZE = 16L * 1024 * 1024;

    /** The largest signature file that is read, in bytes. */
    private static final long MAX_SIGNATURE_SIZE = 1024L * 1024;

    /** The largest other file that is read, in bytes, unless the host sets another limit. */
    private static final long DEFAULT_MAX_FILE_SIZE = 1024L * 1024 * 1024;

    /** The largest file that fits in a byte array, with one byte to spare to notice a larger one. */
    private static final int MAX_ARRAY_SIZE = Integer.MAX_VALUE - 9;

    private final Path bundlePath;
    private final boolean verifySignatures;
    private final String trustedPublicKey;
    private final boolean embeddedKeyIntegrityOnly;
    private final long maxFileSize;
    private final ZipFile zipFile;
    private final BundleManifest manifest;

    private BundleLoader(Builder builder) throws IOException {
        this.bundlePath = builder.bundlePath;
        this.verifySignatures = builder.verifySignatures;
        this.trustedPublicKey = builder.trustedPublicKey;
        this.embeddedKeyIntegrityOnly = builder.embeddedKeyIntegrityOnly;
        this.maxFileSize = builder.maxFileSize;
        this.zipFile = new ZipFile(bundlePath.toFile());

        try {
            // Read only once: another program could change the bundle in between
            byte[] manifestData = readManifest();
            this.manifest = parseManifest(manifestData);

            // Verify manifest signature if enabled
            if (verifySignatures) {
                verifyManifestSignature(manifestData);
            }
        } catch (IOException | RuntimeException | Error e) {
            // Ensure ZipFile is closed if construction fails
            zipFile.close();
            throw e;
        }
    }

    /**
     * Create a new builder for constructing a BundleLoader.
     */
    public static @NotNull Builder builder() {
        return new Builder();
    }

    /**
     * Convert bytes to hex string.
     */
    private static String bytesToHex(byte[] bytes) {
        StringBuilder sb = new StringBuilder();
        for (byte b : bytes) {
            sb.append(String.format("%02x", b));
        }
        return sb.toString();
    }

    /**
     * Get the bundle manifest.
     */
    public @NotNull BundleManifest getManifest() {
        return manifest;
    }

    /**
     * Extract the library for the current platform to a unique temporary directory.
     *
     * <p>The library is extracted to a unique subdirectory under the system temp directory,
     * ensuring no conflicts with other extractions. It is deleted when the program exits,
     * except on Windows if the library is still loaded.
     *
     * <p>Load a plugin once and keep it open, instead of loading and closing it repeatedly: the
     * operating system may keep every extracted copy loaded until the process exits, with its memory
     * and file descriptors. If you cannot avoid it, call this once and load the returned path each
     * time. Plugins loaded from the same path share the library's log callback and log level while
     * they are open at the same time.
     *
     * <p>Uses the default variant (typically "release").
     *
     * @return path to the extracted library
     * @throws IOException        if extraction fails
     * @throws SignatureException if signature verification fails (when enabled)
     */
    public @NotNull Path extractLibrary() throws IOException, SignatureException {
        // Create unique temp directory under system temp path
        Path tempBase = Paths.get(System.getProperty("java.io.tmpdir"));
        Path tempDir = Files.createTempDirectory(tempBase, "rustbridge-");
        tempDir.toFile().deleteOnExit();
        String platform = detectPlatform();
        String variant = getDefaultVariant(platform);
        Path library = extractLibraryInternal(platform, variant, tempDir);
        library.toFile().deleteOnExit();
        return library;
    }

    /**
     * Extract the library for the current platform to the specified directory.
     *
     * <p>This method will fail if the library file already exists at the target path.
     * This prevents accidental overwrites and ensures the caller has explicit control
     * over file lifecycle.
     *
     * <p>Uses the default variant (typically "release").
     *
     * @param outputDir directory to extract the library to
     * @return path to the extracted library
     * @throws IOException        if extraction fails or file already exists
     * @throws SignatureException if signature verification fails (when enabled)
     */
    public @NotNull Path extractLibrary(@NotNull Path outputDir) throws IOException, SignatureException {
        String platform = detectPlatform();
        return extractLibrary(platform, outputDir);
    }

    /**
     * Extract the library for a specific platform to the specified directory.
     *
     * <p>This method will fail if the library file already exists at the target path.
     * This prevents accidental overwrites and ensures the caller has explicit control
     * over file lifecycle.
     *
     * <p>Uses the default variant (typically "release").
     *
     * @param platform  platform string (e.g., "linux-x86_64")
     * @param outputDir directory to extract the library to
     * @return path to the extracted library
     * @throws IOException        if extraction fails or file already exists
     * @throws SignatureException if signature verification fails (when enabled)
     */
    public @NotNull Path extractLibrary(@NotNull String platform, @NotNull Path outputDir)
            throws IOException, SignatureException {
        String variant = getDefaultVariant(platform);
        return extractLibraryInternal(platform, variant, outputDir);
    }

    /**
     * Extract a specific variant of the library for a platform to the specified directory.
     *
     * <p>This method will fail if the library file already exists at the target path.
     *
     * @param platform  platform string (e.g., "linux-x86_64")
     * @param variant   variant name (e.g., "release", "debug")
     * @param outputDir directory to extract the library to
     * @return path to the extracted library
     * @throws IOException        if extraction fails, file already exists, or variant not found
     * @throws SignatureException if signature verification fails (when enabled)
     */
    public @NotNull Path extractLibrary(
            @NotNull String platform,
            @NotNull String variant,
            @NotNull Path outputDir
    ) throws IOException, SignatureException {
        return extractLibraryInternal(platform, variant, outputDir);
    }

    /**
     * Get the default variant for a platform.
     *
     * @param platform platform string (e.g., "linux-x86_64")
     * @return default variant name (typically "release")
     */
    public @NotNull String getDefaultVariant(@NotNull String platform) {
        BundleManifest.PlatformInfo platformInfo = manifest.platforms.get(platform);
        if (platformInfo == null) {
            return "release";
        }
        return platformInfo.getDefaultVariant();
    }

    /**
     * List available variants for a platform.
     *
     * @param platform platform string (e.g., "linux-x86_64")
     * @return list of available variant names
     * @throws IOException if platform is not supported
     */
    public @NotNull List<String> listVariants(@NotNull String platform) throws IOException {
        BundleManifest.PlatformInfo platformInfo = manifest.platforms.get(platform);
        if (platformInfo == null) {
            throw new IOException("Platform not supported: " + platform);
        }
        return platformInfo.listVariants();
    }

    /**
     * Get top-level build info from the manifest.
     *
     * @return build info, or null if not present
     */
    public @Nullable BundleManifest.BuildInfo getBuildInfo() {
        return manifest.buildInfo;
    }

    /**
     * Get the effective build info for a platform/variant (v1.1).
     * Variant-level overrides top-level.
     *
     * @param platform platform string (e.g., "linux-x86_64")
     * @param variant  variant name (e.g., "release")
     * @return effective build info, or null if neither set
     */
    public @Nullable BundleManifest.BuildInfo getBuildInfo(@NotNull String platform, @NotNull String variant) {
        return manifest.getEffectiveBuildInfo(platform, variant);
    }

    /**
     * Internal method to extract the library.
     *
     * @param platform           platform string (e.g., "linux-x86_64")
     * @param variant            variant name (e.g., "release", "debug")
     * @param outputDir          directory to extract the library to
     * @return path to the extracted library
     */
    private @NotNull Path extractLibraryInternal(
            @NotNull String platform,
            @NotNull String variant,
            @NotNull Path outputDir
    ) throws IOException, SignatureException {
        BundleManifest.PlatformInfo platformInfo = manifest.platforms.get(platform);
        if (platformInfo == null) {
            throw new IOException("Platform not supported: " + platform);
        }

        // Get library path and checksum for the requested variant
        String libraryPath = platformInfo.getLibrary(variant);
        String checksum = platformInfo.getChecksum(variant);

        if (libraryPath == null || libraryPath.isEmpty()) {
            throw new IOException(
                    "Variant '" + variant + "' not found for platform '" + platform + "'"
            );
        }

        // Extract the library
        ZipEntry libEntry = zipFile.getEntry(libraryPath);
        if (libEntry == null) {
            throw new IOException("Library not found in bundle: " + libraryPath);
        }

        byte[] libData = readZipEntry(libEntry, maxFileSize);

        // Verify checksum
        if (!verifyChecksum(libData, checksum)) {
            throw new IOException(
                    "Checksum verification failed for " + libraryPath
            );
        }

        // Verify signature if enabled
        if (verifySignatures) {
            verifyLibrarySignature(libraryPath, libData);
        }

        // Determine output path
        Path outputPath = outputDir.resolve(fileName(libraryPath));

        // Ensure output directory exists
        Files.createDirectories(outputDir);

        // Write the library. CREATE_NEW neither replaces a file nor follows a symbolic link.
        try {
            Files.write(outputPath, libData, StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
        } catch (FileAlreadyExistsException e) {
            throw new IOException(
                    "Library already exists at target path: " + outputPath + ". " +
                    "Remove the existing file or use extractLibrary() for automatic temp directory.", e
            );
        }

        // Make executable on Unix
        if (!System.getProperty("os.name").toLowerCase(Locale.ROOT).contains("win")) {
            outputPath.toFile().setExecutable(true);
        }

        return outputPath;
    }

    /**
     * Get the file name of a path from the manifest.
     * <p>
     * A path with a colon is refused, on every OS: on Windows, "C:plugin.dll" is a path on a drive.
     */
    private static Path fileName(String path) throws IOException {
        try {
            Path fileName = Paths.get(path).getFileName();
            if (path.indexOf(':') < 0 && fileName != null && !fileName.equals(Path.of(".")) && !fileName.equals(Path.of(".."))) {
                return fileName;
            }
        } catch (InvalidPathException e) {
            // Not a file name either
        }
        throw new IOException("Not the path of a file: " + path);
    }

    /**
     * List all files in the bundle.
     */
    public @NotNull List<String> listFiles() {
        List<String> files = new ArrayList<>();
        Enumeration<? extends ZipEntry> entries = zipFile.entries();
        while (entries.hasMoreElements()) {
            files.add(entries.nextElement().getName());
        }
        return files;
    }

    /**
     * Get all available schemas in the bundle.
     *
     * @return map of schema name to schema info
     */
    public @NotNull Map<String, BundleManifest.SchemaInfo> getSchemas() {
        if (manifest.schemas == null) {
            return new HashMap<>();
        }
        return manifest.schemas;
    }

    /**
     * Extract a schema file from the bundle.
     * <p>
     * The file is named after the schema, in {@code outputDir} or, for a name such as
     * "v1/messages.h", in a subdirectory of it. An existing file is overwritten.
     *
     * @param schemaName name of the schema (e.g., "messages.h")
     * @param outputDir  directory to extract the schema to
     * @return path to the extracted schema file
     * @throws IOException if extraction fails, or the schema's name is not a path inside {@code outputDir}
     */
    public @NotNull Path extractSchema(@NotNull String schemaName, @NotNull Path outputDir) throws IOException {
        BundleManifest.SchemaInfo schemaInfo = manifest.schemas != null
                ? manifest.schemas.get(schemaName)
                : null;

        if (schemaInfo == null) {
            throw new IOException("Schema not found in bundle: " + schemaName);
        }

        // The name comes from the manifest, which anyone can have written unless a trusted key is set
        if (UNSAFE_SCHEMA_NAME.matcher(schemaName).find()) {
            throw new IOException("Schema name cannot be used as a file name: " + schemaName);
        }

        // Extract the schema file
        ZipEntry schemaEntry = schemaInfo.path() != null ? zipFile.getEntry(schemaInfo.path()) : null;
        if (schemaEntry == null) {
            throw new IOException("Schema file not found in bundle: " + schemaInfo.path());
        }

        byte[] schemaData = readZipEntry(schemaEntry, maxFileSize);

        // Verify checksum
        if (!verifyChecksum(schemaData, schemaInfo.checksum())) {
            throw new IOException(
                    "Checksum verification failed for schema " + schemaName
            );
        }

        // Write to output directory
        Files.createDirectories(outputDir);
        Path outputPath = outputDir.resolve(schemaName);
        if (outputPath.getParent() != null) {
            Files.createDirectories(outputPath.getParent());
        }
        Files.write(outputPath, schemaData);

        return outputPath;
    }

    /**
     * Read a schema file content as string.
     *
     * @param schemaName name of the schema (e.g., "messages.h")
     * @return schema file content
     * @throws IOException if reading fails
     */
    public @NotNull String readSchema(@NotNull String schemaName) throws IOException {
        BundleManifest.SchemaInfo schemaInfo = manifest.schemas != null
                ? manifest.schemas.get(schemaName)
                : null;

        if (schemaInfo == null) {
            throw new IOException("Schema not found in bundle: " + schemaName);
        }

        // Extract the schema file
        ZipEntry schemaEntry = schemaInfo.path() != null ? zipFile.getEntry(schemaInfo.path()) : null;
        if (schemaEntry == null) {
            throw new IOException("Schema file not found in bundle: " + schemaInfo.path());
        }

        byte[] schemaData = readZipEntry(schemaEntry, maxFileSize);

        // Verify checksum
        if (!verifyChecksum(schemaData, schemaInfo.checksum())) {
            throw new IOException(
                    "Checksum verification failed for schema " + schemaName
            );
        }

        return new String(schemaData);
    }

    @Override
    public void close() throws IOException {
        zipFile.close();
    }

    /**
     * Load and parse the manifest.json from the bundle.
     */
    private byte[] readManifest() throws IOException {
        ZipEntry manifestEntry = zipFile.getEntry("manifest.json");
        if (manifestEntry == null) {
            throw new IOException("manifest.json not found in bundle");
        }

        return readZipEntry(manifestEntry, MAX_MANIFEST_SIZE);
    }

    private static BundleManifest parseManifest(byte[] manifestData) throws IOException {
        BundleManifest manifest;
        try {
            manifest = JsonMapper.getInstance()
                    .readerFor(BundleManifest.class)
                    .with(DeserializationFeature.FAIL_ON_TRAILING_TOKENS)
                    .readValue(manifestData);
        } catch (JacksonException e) {
            throw new IOException("Failed to parse bundle manifest", e);
        }
        checkManifest(manifest);
        return manifest;
    }

    /**
     * Check the fields that hosts and this loader use without checking for null.
     */
    private static void checkManifest(@Nullable BundleManifest manifest) throws IOException {
        if (manifest == null) {
            throw new IOException("Invalid bundle manifest: it is null");
        }
        if (!"1.0".equals(manifest.bundleVersion) && !"1.1".equals(manifest.bundleVersion)) {
            throw new IOException("Unsupported bundle_version: " + manifest.bundleVersion);
        }
        if (manifest.plugin == null || isEmpty(manifest.plugin.name()) || isEmpty(manifest.plugin.version())) {
            throw new IOException("Invalid bundle manifest: plugin.name and plugin.version are required");
        }
        if (manifest.platforms == null) {
            throw new IOException("Invalid bundle manifest: platforms is required");
        }
        checkNoNull("platform", manifest.platforms);
        checkNoNull("schema", manifest.schemas);
        for (BundleManifest.PlatformInfo platform : manifest.platforms.values()) {
            checkNoNull("variant", platform.variants());
            if (platform.variants() != null) {
                for (BundleManifest.VariantInfo variant : platform.variants().values()) {
                    checkNoNull("schema", variant.schemas());
                }
            }
        }
    }

    private static void checkNoNull(String kind, @Nullable Map<String, ?> entries) throws IOException {
        if (entries != null) {
            for (Map.Entry<String, ?> entry : entries.entrySet()) {
                if (entry.getValue() == null) {
                    throw new IOException("Invalid bundle manifest: " + kind + " " + entry.getKey() + " is null");
                }
            }
        }
    }

    private static boolean isEmpty(@Nullable String value) {
        return value == null || value.isEmpty();
    }

    /**
     * Get the verifiers that signatures must pass: the trusted key's, or with
     * {@code embeddedKeyIntegrityOnly} one for each key in the manifest.
     *
     * <p>A key's algorithm chooses the signature files checked: {@code .minisig} for an Ed25519
     * key, {@code .minisig2} for an SLH-DSA key. Signatures of other algorithms are ignored.
     */
    private List<MinisignVerifier> verifiers() throws IOException {
        try {
            if (trustedPublicKey != null) {
                return List.of(new MinisignVerifier(trustedPublicKey));
            }
            if (!embeddedKeyIntegrityOnly) {
                throw new IOException(
                        "No trusted public key to verify the bundle's signatures with. Set one with " +
                                "trustedPublicKey(), or turn verification off with verifySignatures(false)."
                );
            }
            List<MinisignVerifier> verifiers = new ArrayList<>();
            if (manifest.publicKey != null) {
                verifiers.add(embeddedVerifier(manifest.publicKey, "public_key", ".minisig"));
            }
            if (manifest.slhDsaPublicKey != null) {
                verifiers.add(embeddedVerifier(manifest.slhDsaPublicKey, "slh_dsa_public_key", ".minisig2"));
            }
            if (verifiers.isEmpty()) {
                throw new IOException("The bundle does not contain a public key");
            }
            return verifiers;
        } catch (InvalidKeyException e) {
            throw new IOException("Invalid public key", e);
        }
    }

    /**
     * A verifier for a key from the manifest, which must be of the algorithm its field is for.
     */
    private static MinisignVerifier embeddedVerifier(String key, String field, String suffix)
            throws InvalidKeyException {
        MinisignVerifier verifier = new MinisignVerifier(key);
        if (!verifier.signatureSuffix().equals(suffix)) {
            throw new InvalidKeyException("The manifest's " + field + " is a key of the wrong algorithm");
        }
        return verifier;
    }

    /**
     * Read the signature of {@code path} that {@code verifier} checks.
     */
    private String readSignature(String path, MinisignVerifier verifier) throws IOException {
        String sigPath = path + verifier.signatureSuffix();
        ZipEntry sigEntry = zipFile.getEntry(sigPath);
        if (sigEntry == null) {
            throw new IOException(
                    "Signature verification enabled but " + sigPath + " not found in bundle"
            );
        }
        byte[] signature = readZipEntry(sigEntry, MAX_SIGNATURE_SIZE);
        try {
            // Unlike new String(...), this does not replace invalid characters
            return StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(signature)).toString();
        } catch (CharacterCodingException e) {
            throw new IOException(sigPath + " is not valid UTF-8", e);
        }
    }

    /**
     * Verify the manifest signature.
     */
    private void verifyManifestSignature(byte[] manifestData) throws IOException {
        for (MinisignVerifier verifier : verifiers()) {
            String signature = readSignature("manifest.json", verifier);
            try {
                if (!verifier.verify(manifestData, signature)) {
                    throw new IOException("Manifest signature verification failed");
                }
            } catch (SignatureException e) {
                throw new IOException("Manifest signature verification failed", e);
            }
        }
    }

    /**
     * Verify a library signature.
     */
    private void verifyLibrarySignature(String libraryPath, byte[] libraryData)
            throws IOException, SignatureException {
        for (MinisignVerifier verifier : verifiers()) {
            String signature = readSignature(libraryPath, verifier);
            if (!verifier.verify(libraryData, signature)) {
                throw new SignatureException("Library signature verification failed: " + libraryPath);
            }
        }
    }

    /**
     * Read a zip entry into a byte array, if it is not larger than {@code limit} bytes.
     */
    private byte[] readZipEntry(ZipEntry entry, long limit) throws IOException {
        int max = (int) Math.min(limit, MAX_ARRAY_SIZE);
        try (InputStream is = zipFile.getInputStream(entry)) {
            // Counts the bytes, because the size that the archive states can be wrong
            byte[] data = is.readNBytes(max + 1);
            if (data.length > max) {
                throw new IOException(entry.getName() + " is larger than " + max + " bytes");
            }
            return data;
        }
    }

    /**
     * Verify SHA256 checksum.
     */
    private boolean verifyChecksum(byte[] data, @Nullable String expectedChecksum) {
        if (expectedChecksum == null) {
            return false;
        }
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            byte[] hash = digest.digest(data);
            String actualChecksum = bytesToHex(hash);

            // Handle both "sha256:xxx" and raw "xxx" formats
            String expected = expectedChecksum.startsWith("sha256:")
                    ? expectedChecksum.substring(7)
                    : expectedChecksum;

            return actualChecksum.equalsIgnoreCase(expected);
        } catch (NoSuchAlgorithmException e) {
            return false;
        }
    }

    /**
     * Detect the current platform string.
     */
    private String detectPlatform() {
        String os = System.getProperty("os.name").toLowerCase(Locale.ROOT);
        String arch = System.getProperty("os.arch").toLowerCase(Locale.ROOT);

        String osName;
        if (os.contains("linux")) {
            osName = "linux";
        } else if (os.contains("mac") || os.contains("darwin")) {
            osName = "darwin";
        } else if (os.contains("win")) {
            osName = "windows";
        } else {
            osName = "unknown";
        }

        String archName;
        if (arch.contains("amd64") || arch.contains("x86_64")) {
            archName = "x86_64";
        } else if (arch.contains("aarch64") || arch.contains("arm64")) {
            archName = "aarch64";
        } else {
            archName = arch;
        }

        return osName + "-" + archName;
    }

    /**
     * Builder for BundleLoader.
     */
    public static class Builder {
        private Path bundlePath;
        private boolean verifySignatures = true; // Secure by default
        private String trustedPublicKey;
        private boolean embeddedKeyIntegrityOnly;
        private long maxFileSize = DEFAULT_MAX_FILE_SIZE;

        /**
         * Set the path to the bundle file.
         */
        public @NotNull Builder bundlePath(@NotNull String path) {
            this.bundlePath = Paths.get(path);
            return this;
        }

        /**
         * Set the path to the bundle file.
         */
        public @NotNull Builder bundlePath(@NotNull Path path) {
            this.bundlePath = path;
            return this;
        }

        /**
         * Enable or disable signature verification.
         *
         * <p>Default: true (verification enabled), which needs a {@link #trustedPublicKey}
         *
         * <p><strong>WARNING:</strong> Disabling signature verification means
         * the bundle can contain malicious code. Only disable for development/testing.
         */
        public @NotNull Builder verifySignatures(boolean verify) {
            this.verifySignatures = verify;
            return this;
        }

        /**
         * Set the public key that the bundle's signatures must match.
         *
         * <p>Required unless signature verification is turned off. Get the key from the
         * plugin's author, not from the bundle.
         *
         * <p>An Ed25519 key ({@code RW...}) checks the bundle's Ed25519 signatures and an
         * SLH-DSA key ({@code U0...}) its SLH-DSA signatures; signatures of the other algorithm
         * are ignored.
         *
         * @param publicKey minisign public key in base64 format (e.g., "RW..." or "U0...")
         */
        public @NotNull Builder trustedPublicKey(@Nullable String publicKey) {
            this.trustedPublicKey = publicKey;
            return this;
        }

        /**
         * Without a trusted public key, verify signatures against the keys inside the bundle:
         * those of every algorithm the manifest has a key for.
         *
         * <p><strong>WARNING:</strong> This detects corruption, but not tampering: anyone can
         * change a bundle and sign it again with their own key.
         */
        public @NotNull Builder embeddedKeyIntegrityOnly(boolean integrityOnly) {
            this.embeddedKeyIntegrityOnly = integrityOnly;
            return this;
        }

        /**
         * Set the largest file to read from the bundle, in bytes once decompressed.
         *
         * <p>Default: 1 GiB. Reading a larger file throws an {@link IOException}. A file must also
         * fit in a byte array, so it cannot be larger than about 2 GiB.
         *
         * <p>Files are read into memory before their checksum and signature are checked, so this
         * also limits how much memory a malicious bundle can use. It does not apply to the manifest
         * (16 MiB) and signatures (1 MiB).
         *
         * @param bytes the limit
         * @throws IllegalArgumentException if {@code bytes} is not positive
         */
        public @NotNull Builder maxFileSize(long bytes) {
            if (bytes <= 0) {
                throw new IllegalArgumentException("maxFileSize must be positive: " + bytes);
            }
            this.maxFileSize = bytes;
            return this;
        }

        /**
         * Build the BundleLoader.
         *
         * @throws IOException if the bundle cannot be opened or manifest is invalid
         */
        public @NotNull BundleLoader build() throws IOException {
            if (bundlePath == null) {
                throw new IllegalStateException("bundlePath must be set");
            }
            if (!Files.exists(bundlePath)) {
                throw new FileNotFoundException("Bundle not found: " + bundlePath);
            }
            return new BundleLoader(this);
        }
    }

    /**
     * Bundle manifest structure.
     */
    public static class BundleManifest {
        @JsonProperty("bundle_version")
        public String bundleVersion;

        public PluginInfo plugin;
        public Map<String, PlatformInfo> platforms;

        @JsonProperty("public_key")
        public String publicKey; // Ed25519 minisign public key (base64, "RW..."), for .minisig files

        @JsonProperty("slh_dsa_public_key")
        public String slhDsaPublicKey; // SLH-DSA minisign public key (base64, "U0..."), for .minisig2 files

        public Map<String, SchemaInfo> schemas; // Schema files in the bundle

        @JsonProperty("build_info")
        public BuildInfo buildInfo; // Build metadata (v1.0+)

        public Sbom sbom; // SBOM information (v1.0+)

        @JsonProperty("schema_checksum")
        public String schemaChecksum; // Combined schema checksum for validation (v1.0+)

        public String notices; // Path to license notices file in bundle (v1.0+)

        /**
         * Plugin metadata information.
         *
         * @param name        plugin name
         * @param version     plugin version
         * @param description plugin description
         * @param authors     plugin authors
         * @param license     plugin license
         * @param repository  plugin repository URL
         */
        public record PluginInfo(
                String name,
                String version,
                String description,
                List<String> authors,
                String license,
                String repository
        ) {}

        /**
         * Variant-specific library information.
         *
         * @param library         path to the library file within the bundle
         * @param checksum        SHA256 checksum of the library
         * @param build           optional build metadata (profile, opt_level, features, etc.)
         * @param buildInfo       variant-level build info (v1.1, overrides top-level)
         * @param sbom            variant-level SBOM paths (v1.1, overrides top-level)
         * @param schemaChecksum  variant-level schema checksum (v1.1, overrides top-level)
         * @param schemas         variant-level schemas (v1.1, overrides top-level)
         */
        public record VariantInfo(
                String library,
                String checksum,
                Object build,
                @JsonProperty("build_info") BuildInfo buildInfo,
                Sbom sbom,
                @JsonProperty("schema_checksum") String schemaChecksum,
                Map<String, SchemaInfo> schemas
        ) {}

        /**
         * Platform-specific library information with variant support.
         *
         * <p>Variants contain the actual library info.
         * For backward compatibility, library/checksum
         * are also populated directly at the platform level.
         *
         * @param library        path to the library file (backward compat / default variant)
         * @param checksum       SHA256 checksum of the library (backward compat / default variant)
         * @param defaultVariant the default variant name (usually "release")
         * @param variants       map of variant name to VariantInfo
         */
        public record PlatformInfo(
                String library,
                String checksum,
                @JsonProperty("default_variant") String defaultVariant,
                Map<String, VariantInfo> variants
        ) {
            /**
             * Get the effective library path, preferring variant if available.
             *
             * @param variant variant name (e.g., "release", "debug")
             * @return library path
             */
            public String getLibrary(String variant) {
                if (variants != null && variants.containsKey(variant)) {
                    return variants.get(variant).library();
                }
                return library;
            }

            /**
             * Get the effective checksum, preferring variant if available.
             *
             * @param variant variant name (e.g., "release", "debug")
             * @return checksum
             */
            public String getChecksum(String variant) {
                if (variants != null && variants.containsKey(variant)) {
                    return variants.get(variant).checksum();
                }
                return checksum;
            }

            /**
             * Get the default variant name.
             *
             * @return default variant name, or "release" if not specified
             */
            public String getDefaultVariant() {
                return defaultVariant != null ? defaultVariant : "release";
            }

            /**
             * List available variants for this platform.
             *
             * @return list of variant names
             */
            public List<String> listVariants() {
                if (variants == null || variants.isEmpty()) {
                    return List.of("release");
                }
                return new ArrayList<>(variants.keySet());
            }
        }

        /**
         * Schema file information.
         *
         * @param path        path to the schema file within the bundle
         * @param format      schema format (e.g., "json-schema", "c-header")
         * @param checksum    SHA256 checksum of the schema file
         * @param description schema description
         */
        public record SchemaInfo(
                String path,
                String format,
                String checksum,
                String description
        ) {}

        /**
         * Git repository information.
         *
         * @param commit  full commit hash (required if git section present)
         * @param branch  branch name
         * @param tag     tag name (if on a tagged commit)
         * @param dirty   whether working directory had uncommitted changes
         */
        public record GitInfo(
                String commit,
                String branch,
                String tag,
                Boolean dirty
        ) {}

        /**
         * Build metadata information.
         *
         * @param builtBy           who/what built the bundle (e.g., "CI/CD", "developer")
         * @param builtAt           ISO 8601 timestamp
         * @param host              host triple (e.g., "x86_64-unknown-linux-gnu")
         * @param compiler          compiler version (e.g., "rustc 1.90.0")
         * @param rustbridgeVersion rustbridge CLI version
         * @param git               git repository info
         * @param custom            custom key-value metadata
         */
        public record BuildInfo(
                @JsonProperty("built_by") String builtBy,
                @JsonProperty("built_at") String builtAt,
                String host,
                String compiler,
                @JsonProperty("rustbridge_version") String rustbridgeVersion,
                GitInfo git,
                Map<String, String> custom
        ) {}

        /**
         * Software Bill of Materials (SBOM) paths.
         *
         * @param cyclonedx path to CycloneDX SBOM file (e.g., "sbom/sbom.cdx.json")
         * @param spdx      path to SPDX SBOM file (e.g., "sbom/sbom.spdx.json")
         */
        public record Sbom(
                String cyclonedx,
                String spdx
        ) {}

        /**
         * Get the effective schema checksum for a platform/variant (v1.1).
         * Variant-level overrides top-level.
         *
         * @param platform platform string (e.g., "linux-x86_64")
         * @param variant  variant name (e.g., "release")
         * @return effective schema checksum, or empty if neither set
         */
        public Optional<String> getEffectiveSchemaChecksum(String platform, String variant) {
            if (platforms != null) {
                PlatformInfo pi = platforms.get(platform);
                if (pi != null && pi.variants() != null) {
                    VariantInfo vi = pi.variants().get(variant);
                    if (vi != null && vi.schemaChecksum() != null) {
                        return Optional.of(vi.schemaChecksum());
                    }
                }
            }
            return Optional.ofNullable(schemaChecksum);
        }

        /**
         * Get the effective build info for a platform/variant (v1.1).
         * Variant-level overrides top-level.
         *
         * @param platform platform string (e.g., "linux-x86_64")
         * @param variant  variant name (e.g., "release")
         * @return effective build info, or null if neither set
         */
        public BuildInfo getEffectiveBuildInfo(String platform, String variant) {
            if (platforms != null) {
                PlatformInfo pi = platforms.get(platform);
                if (pi != null && pi.variants() != null) {
                    VariantInfo vi = pi.variants().get(variant);
                    if (vi != null && vi.buildInfo() != null) {
                        return vi.buildInfo();
                    }
                }
            }
            return buildInfo;
        }

        /**
         * Get the effective SBOM for a platform/variant (v1.1).
         * Variant-level overrides top-level.
         *
         * @param platform platform string (e.g., "linux-x86_64")
         * @param variant  variant name (e.g., "release")
         * @return effective SBOM, or null if neither set
         */
        public Sbom getEffectiveSbom(String platform, String variant) {
            if (platforms != null) {
                PlatformInfo pi = platforms.get(platform);
                if (pi != null && pi.variants() != null) {
                    VariantInfo vi = pi.variants().get(variant);
                    if (vi != null && vi.sbom() != null) {
                        return vi.sbom();
                    }
                }
            }
            return sbom;
        }

        /**
         * Get the effective schemas for a platform/variant (v1.1).
         * Variant-level overrides top-level.
         *
         * @param platform platform string (e.g., "linux-x86_64")
         * @param variant  variant name (e.g., "release")
         * @return effective schemas map
         */
        public Map<String, SchemaInfo> getEffectiveSchemas(String platform, String variant) {
            if (platforms != null) {
                PlatformInfo pi = platforms.get(platform);
                if (pi != null && pi.variants() != null) {
                    VariantInfo vi = pi.variants().get(variant);
                    if (vi != null && vi.schemas() != null && !vi.schemas().isEmpty()) {
                        return vi.schemas();
                    }
                }
            }
            return schemas != null ? schemas : new HashMap<>();
        }

    }
}
