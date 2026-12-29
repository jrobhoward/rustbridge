using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace RustBridge;

/// <summary>
/// Loader for RustBridge plugin bundles (.rbp files).
/// <para>
/// Provides functionality to:
/// <list type="bullet">
/// <item>Extract and parse bundle manifests</item>
/// <item>Extract platform-specific libraries</item>
/// <item>Verify SHA256 checksums</item>
/// <item>Verify minisign signatures (optional)</item>
/// </list>
/// </para>
/// <example>
/// <code>
/// // Load with signature verification
/// using var loader = BundleLoader.Create()
///     .WithBundlePath("my-plugin-1.0.0.rbp")
///     .WithTrustedPublicKey("U0...") // or an Ed25519 key, "RW..."
///     .Build();
///
/// string libPath = loader.ExtractLibrary();
///
/// // Load without signature verification (development only)
/// using var loader = BundleLoader.Create()
///     .WithBundlePath("my-plugin-1.0.0.rbp")
///     .WithSignatureVerification(false)
///     .Build();
/// </code>
/// </example>
/// </summary>
public sealed class BundleLoader : IDisposable
{
    // Finds what a schema name must not have, because the schema is written to a file of that name:
    // an empty, "." or ".." part, which includes absolute paths, or a drive ("C:") or NUL character.
    // Windows ignores spaces and dots at the end of a part, so ".. " counts as "..". The rule is the
    // same on every OS and in every loader: see schema_names.json in rustbridge-bundle's test data.
    private static readonly Regex UnsafeSchemaName =
        new(@"[:\x00]|(?:^|[/\\])[. ]*(?:[/\\]|\z)", RegexOptions.CultureInvariant);

    // The largest manifest that is read, in bytes. The manifest is read before anything is
    // verified, and a small bundle can contain a file that decompresses to many gigabytes.
    private const long MaxManifestSize = 16L * 1024 * 1024;

    // The largest signature file that is read, in bytes
    private const long MaxSignatureSize = 1024L * 1024;

    // The largest other file that is read, in bytes, unless the host sets another limit
    private const long DefaultMaxFileSize = 1024L * 1024 * 1024;

    private readonly string _bundlePath;
    private readonly bool _verifySignatures;
    private readonly string? _trustedPublicKey;
    private readonly bool _embeddedKeyIntegrityOnly;
    private readonly long _maxFileSize;
    private readonly ZipArchive _zipArchive;
    private readonly FileStream _fileStream;
    private bool _disposed;

    /// <summary>
    /// The bundle manifest.
    /// </summary>
    public BundleManifest Manifest { get; }

    private BundleLoader(Builder builder)
    {
        _bundlePath = builder.BundlePath ?? throw new InvalidOperationException("bundlePath must be set");
        _verifySignatures = builder.VerifySignatures;
        _trustedPublicKey = builder.TrustedPublicKey;
        _embeddedKeyIntegrityOnly = builder.EmbeddedKeyIntegrityOnly;
        _maxFileSize = builder.MaxFileSize;

        _fileStream = new FileStream(_bundlePath, FileMode.Open, FileAccess.Read, FileShare.Read);

        try
        {
            _zipArchive = new ZipArchive(_fileStream, ZipArchiveMode.Read);

            // Read only once: another program could change the bundle in between
            var manifestData = ReadManifest();
            Manifest = ParseManifest(manifestData);

            if (_verifySignatures)
            {
                VerifyManifestSignature(manifestData);
            }
        }
        catch (Exception e)
        {
            _zipArchive?.Dispose();
            _fileStream.Dispose();
            if (e is InvalidDataException)
            {
                throw new IOException($"Not a valid bundle: {_bundlePath}", e);
            }
            throw;
        }
    }

    /// <summary>
    /// Create a new builder for constructing a BundleLoader.
    /// </summary>
    public static Builder Create() => new();

    /// <summary>
    /// Extract the library for the current platform to a unique temporary directory.
    /// <para>
    /// The library is extracted to a unique subdirectory under the system temp directory,
    /// ensuring no conflicts with other extractions. It is deleted when the program exits,
    /// except on Windows if the library is still loaded.
    /// </para>
    /// <para>
    /// Load a plugin once and keep it open, instead of loading and closing it repeatedly: the
    /// operating system may keep every extracted copy loaded until the process exits, with its memory
    /// and file descriptors. If you cannot avoid it, call this once and load the returned path each
    /// time. Plugins loaded from the same path share the library's log callback and log level while
    /// they are open at the same time.
    /// </para>
    /// <para>Uses the default variant (typically "release").</para>
    /// </summary>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractLibrary()
    {
        var tempDir = CreateTempDirectory();
        var platform = DetectPlatform();
        var variant = GetDefaultVariant(platform);
        return ExtractLibraryInternal(platform, variant, tempDir, failIfExists: false);
    }

    /// <summary>
    /// Create a unique directory under the system temp path, which is deleted when the program exits.
    /// On Unix, only the current user can use it: another user could replace the library otherwise.
    /// </summary>
    private static string CreateTempDirectory()
    {
        var tempDir = Directory.CreateTempSubdirectory("rustbridge-").FullName;
        AppDomain.CurrentDomain.ProcessExit += (_, _) =>
        {
            try
            {
                Directory.Delete(tempDir, recursive: true);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // Windows cannot delete a library that is still loaded
            }
        };
        return tempDir;
    }

    /// <summary>
    /// Extract the library for the current platform to the specified directory.
    /// <para>
    /// This method will fail if the library file already exists at the target path.
    /// This prevents accidental overwrites and ensures the caller has explicit control
    /// over file lifecycle.
    /// </para>
    /// <para>Uses the default variant (typically "release").</para>
    /// </summary>
    /// <param name="outputDir">Directory to extract the library to.</param>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails or file already exists.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractLibrary(string outputDir)
    {
        var platform = DetectPlatform();
        return ExtractLibrary(platform, outputDir);
    }

    /// <summary>
    /// Extract the library for a specific platform to the specified directory.
    /// <para>
    /// This method will fail if the library file already exists at the target path.
    /// This prevents accidental overwrites and ensures the caller has explicit control
    /// over file lifecycle.
    /// </para>
    /// <para>Uses the default variant (typically "release").</para>
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <param name="outputDir">Directory to extract the library to.</param>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails or file already exists.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractLibrary(string platform, string outputDir)
    {
        var variant = GetDefaultVariant(platform);
        return ExtractLibraryInternal(platform, variant, outputDir, failIfExists: true);
    }

    /// <summary>
    /// Extract a specific variant of the library for a platform to the specified directory.
    /// <para>
    /// This method will fail if the library file already exists at the target path.
    /// </para>
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <param name="variant">Variant name (e.g., "release", "debug").</param>
    /// <param name="outputDir">Directory to extract the library to.</param>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails, file already exists, or variant not found.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractLibrary(string platform, string variant, string outputDir)
    {
        return ExtractLibraryInternal(platform, variant, outputDir, failIfExists: true);
    }

    /// <summary>
    /// Get the default variant for a platform.
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <returns>Default variant name (typically "release").</returns>
    public string GetDefaultVariant(string platform)
    {
        if (Manifest.Platforms == null || !Manifest.Platforms.TryGetValue(platform, out var platformInfo))
        {
            return "release";
        }
        return platformInfo.GetDefaultVariant();
    }

    /// <summary>
    /// List available variants for a platform.
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <returns>List of available variant names.</returns>
    /// <exception cref="IOException">If platform is not supported.</exception>
    public IReadOnlyList<string> ListVariants(string platform)
    {
        if (Manifest.Platforms == null || !Manifest.Platforms.TryGetValue(platform, out var platformInfo))
        {
            throw new IOException($"Platform not supported: {platform}");
        }
        return platformInfo.ListVariants();
    }

    /// <summary>
    /// Get top-level build info from the manifest.
    /// </summary>
    public BundleManifest.BuildInfo? BuildInfo => Manifest.BuildInfoData;

    /// <summary>
    /// Get the effective build info for a platform/variant (v1.1).
    /// Variant-level overrides top-level.
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <param name="variant">Variant name (e.g., "release").</param>
    /// <returns>Effective build info, or null if neither set.</returns>
    public BundleManifest.BuildInfo? GetBuildInfo(string platform, string variant)
    {
        return Manifest.GetEffectiveBuildInfo(platform, variant);
    }

    /// <summary>
    /// Check if the bundle includes a JNI bridge library.
    /// </summary>
    /// <returns>True if the bundle contains at least one JNI bridge library.</returns>
    public bool HasJniBridge()
    {
        return Manifest.Bridges?.Jni != null && Manifest.Bridges.Jni.Count > 0;
    }

    /// <summary>
    /// Extract the JNI bridge library for the current platform to a unique temporary directory.
    /// <para>
    /// The library is extracted to a unique subdirectory under the system temp directory,
    /// ensuring no conflicts with other extractions. It is deleted when the program exits,
    /// except on Windows if the library is still loaded.
    /// </para>
    /// <para>Uses the default variant (typically "release").</para>
    /// </summary>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails or no JNI bridge is available.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractJniBridge()
    {
        var tempDir = CreateTempDirectory();
        var platform = DetectPlatform();
        var variant = GetJniBridgeDefaultVariant(platform);
        return ExtractJniBridgeInternal(platform, variant, tempDir, failIfExists: false);
    }

    /// <summary>
    /// Extract the JNI bridge library for the current platform to the specified directory.
    /// <para>
    /// This method will fail if the library file already exists at the target path.
    /// </para>
    /// <para>Uses the default variant (typically "release").</para>
    /// </summary>
    /// <param name="outputDir">Directory to extract the library to.</param>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails, file already exists, or no JNI bridge available.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractJniBridge(string outputDir)
    {
        var platform = DetectPlatform();
        var variant = GetJniBridgeDefaultVariant(platform);
        return ExtractJniBridgeInternal(platform, variant, outputDir, failIfExists: true);
    }

    /// <summary>
    /// Extract a specific variant of the JNI bridge library to the specified directory.
    /// <para>
    /// This method will fail if the library file already exists at the target path.
    /// </para>
    /// </summary>
    /// <param name="platform">Platform string (e.g., "linux-x86_64").</param>
    /// <param name="variant">Variant name (e.g., "release", "debug").</param>
    /// <param name="outputDir">Directory to extract the library to.</param>
    /// <returns>Path to the extracted library.</returns>
    /// <exception cref="IOException">If extraction fails, file already exists, or variant not found.</exception>
    /// <exception cref="CryptographicException">If signature verification fails (when enabled).</exception>
    public string ExtractJniBridge(string platform, string variant, string outputDir)
    {
        return ExtractJniBridgeInternal(platform, variant, outputDir, failIfExists: true);
    }

    /// <summary>
    /// Get the default variant for the JNI bridge on a platform.
    /// </summary>
    private string GetJniBridgeDefaultVariant(string platform)
    {
        if (Manifest.Bridges?.Jni == null || !Manifest.Bridges.Jni.TryGetValue(platform, out var platformInfo))
        {
            return "release";
        }
        return platformInfo.GetDefaultVariant();
    }

    /// <summary>
    /// Internal method to extract the JNI bridge library.
    /// </summary>
    private string ExtractJniBridgeInternal(string platform, string variant, string outputDir, bool failIfExists)
    {
        if (!HasJniBridge())
        {
            throw new IOException("Bundle does not contain a JNI bridge library");
        }

        if (!Manifest.Bridges!.Jni!.TryGetValue(platform, out var platformInfo))
        {
            throw new IOException($"JNI bridge not available for platform: {platform}");
        }

        // Get library path and checksum for the requested variant
        var libraryPath = platformInfo.GetLibrary(variant);
        var checksum = platformInfo.GetChecksum(variant);

        if (string.IsNullOrEmpty(libraryPath))
        {
            throw new IOException($"JNI bridge variant '{variant}' not found for platform '{platform}'");
        }

        var libEntry = _zipArchive.GetEntry(libraryPath)
            ?? throw new IOException($"JNI bridge library not found in bundle: {libraryPath}");

        var libData = ReadZipEntry(libEntry, _maxFileSize);

        // Verify checksum
        if (!VerifyChecksum(libData, checksum))
        {
            throw new IOException($"Checksum verification failed for JNI bridge: {libraryPath}");
        }

        // Verify signature if enabled
        if (_verifySignatures)
        {
            VerifyLibrarySignature(libraryPath, libData);
        }

        // Determine output path
        var outputPath = OutputPath(libraryPath, outputDir);

        // Check if file already exists when user specifies path
        if (failIfExists && File.Exists(outputPath))
        {
            throw new IOException(
                $"JNI bridge already exists at target path: {outputPath}. " +
                "Remove the existing file or use ExtractJniBridge() for automatic temp directory.");
        }

        // Ensure output directory exists
        Directory.CreateDirectory(outputDir);

        // Write the library
        File.WriteAllBytes(outputPath, libData);

        // Make executable on Unix
        if (!RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
        {
            File.SetUnixFileMode(outputPath,
                UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute |
                UnixFileMode.GroupRead | UnixFileMode.GroupExecute |
                UnixFileMode.OtherRead | UnixFileMode.OtherExecute);
        }

        return outputPath;
    }

    /// <summary>
    /// Internal method to extract the library with configurable overwrite behavior.
    /// </summary>
    private string ExtractLibraryInternal(string platform, string variant, string outputDir, bool failIfExists)
    {
        if (Manifest.Platforms == null || !Manifest.Platforms.TryGetValue(platform, out var platformInfo))
        {
            throw new IOException($"Platform not supported: {platform}");
        }

        // Get library path and checksum for the requested variant
        var libraryPath = platformInfo.GetLibrary(variant);
        var checksum = platformInfo.GetChecksum(variant);

        if (string.IsNullOrEmpty(libraryPath))
        {
            throw new IOException($"Variant '{variant}' not found for platform '{platform}'");
        }

        var libEntry = _zipArchive.GetEntry(libraryPath)
            ?? throw new IOException($"Library not found in bundle: {libraryPath}");

        var libData = ReadZipEntry(libEntry, _maxFileSize);

        // Verify checksum
        if (!VerifyChecksum(libData, checksum))
        {
            throw new IOException($"Checksum verification failed for {libraryPath}");
        }

        // Verify signature if enabled
        if (_verifySignatures)
        {
            VerifyLibrarySignature(libraryPath, libData);
        }

        // Determine output path
        var outputPath = OutputPath(libraryPath, outputDir);

        // Check if file already exists when user specifies path
        if (failIfExists && File.Exists(outputPath))
        {
            throw new IOException(
                $"Library already exists at target path: {outputPath}. " +
                "Remove the existing file or use ExtractLibrary() for automatic temp directory.");
        }

        // Ensure output directory exists
        Directory.CreateDirectory(outputDir);

        // Write the library
        File.WriteAllBytes(outputPath, libData);

        // Make executable on Unix
        if (!RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
        {
            File.SetUnixFileMode(outputPath,
                UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute |
                UnixFileMode.GroupRead | UnixFileMode.GroupExecute |
                UnixFileMode.OtherRead | UnixFileMode.OtherExecute);
        }

        return outputPath;
    }

    /// <summary>
    /// List all files in the bundle.
    /// </summary>
    public IReadOnlyList<string> ListFiles()
    {
        return _zipArchive.Entries.Select(e => e.FullName).ToList();
    }

    /// <summary>
    /// Get all available schemas in the bundle.
    /// </summary>
    public IReadOnlyDictionary<string, BundleManifest.SchemaInfo> GetSchemas()
    {
        return Manifest.Schemas ?? new Dictionary<string, BundleManifest.SchemaInfo>();
    }

    /// <summary>
    /// Extract a schema file from the bundle.
    /// <para>
    /// The file is named after the schema, in <paramref name="outputDir"/> or, for a name such as
    /// "v1/messages.h", in a subdirectory of it. An existing file is overwritten.
    /// </para>
    /// </summary>
    /// <param name="schemaName">Name of the schema (e.g., "messages.h").</param>
    /// <param name="outputDir">Directory to extract the schema to.</param>
    /// <returns>Path to the extracted schema file.</returns>
    /// <exception cref="IOException">
    /// If extraction fails, or the schema's name is not a path inside <paramref name="outputDir"/>.
    /// </exception>
    public string ExtractSchema(string schemaName, string outputDir)
    {
        if (Manifest.Schemas == null || !Manifest.Schemas.TryGetValue(schemaName, out var schemaInfo))
        {
            throw new IOException($"Schema not found in bundle: {schemaName}");
        }

        // The name comes from the manifest, which anyone can have written unless a trusted key is set
        if (UnsafeSchemaName.IsMatch(schemaName))
        {
            throw new IOException($"Schema name cannot be used as a file name: {schemaName}");
        }

        var schemaEntry = _zipArchive.GetEntry(schemaInfo.Path ?? "")
            ?? throw new IOException($"Schema file not found in bundle: {schemaInfo.Path}");

        var schemaData = ReadZipEntry(schemaEntry, _maxFileSize);

        // Verify checksum
        if (!VerifyChecksum(schemaData, schemaInfo.Checksum))
        {
            throw new IOException($"Checksum verification failed for schema {schemaName}");
        }

        var outputPath = Path.Combine(outputDir, schemaName);
        Directory.CreateDirectory(Path.GetDirectoryName(outputPath)!);
        File.WriteAllBytes(outputPath, schemaData);

        return outputPath;
    }

    /// <summary>
    /// Read a schema file content as string.
    /// </summary>
    /// <param name="schemaName">Name of the schema (e.g., "messages.h").</param>
    /// <returns>Schema file content.</returns>
    /// <exception cref="IOException">If reading fails.</exception>
    public string ReadSchema(string schemaName)
    {
        if (Manifest.Schemas == null || !Manifest.Schemas.TryGetValue(schemaName, out var schemaInfo))
        {
            throw new IOException($"Schema not found in bundle: {schemaName}");
        }

        var schemaEntry = _zipArchive.GetEntry(schemaInfo.Path ?? "")
            ?? throw new IOException($"Schema file not found in bundle: {schemaInfo.Path}");

        var schemaData = ReadZipEntry(schemaEntry, _maxFileSize);

        // Verify checksum
        if (!VerifyChecksum(schemaData, schemaInfo.Checksum))
        {
            throw new IOException($"Checksum verification failed for schema {schemaName}");
        }

        return System.Text.Encoding.UTF8.GetString(schemaData);
    }

    /// <inheritdoc/>
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;

        try
        {
            _zipArchive.Dispose();
        }
        finally
        {
            _fileStream.Dispose();
        }
    }

    private byte[] ReadManifest()
    {
        var manifestEntry = _zipArchive.GetEntry("manifest.json")
            ?? throw new IOException("manifest.json not found in bundle");

        return ReadZipEntry(manifestEntry, MaxManifestSize);
    }

    private static BundleManifest ParseManifest(byte[] manifestData)
    {
        var options = new JsonSerializerOptions
        {
            PropertyNameCaseInsensitive = true
        };

        BundleManifest manifest;
        try
        {
            manifest = JsonSerializer.Deserialize<BundleManifest>(manifestData, options)
                ?? throw new IOException("Invalid bundle manifest: it is null");
        }
        catch (JsonException e)
        {
            throw new IOException("Failed to parse bundle manifest", e);
        }
        CheckManifest(manifest);
        return manifest;
    }

    /// <summary>
    /// Check the fields that hosts and this loader use without checking for null.
    /// </summary>
    private static void CheckManifest(BundleManifest manifest)
    {
        if (manifest.BundleVersion is not ("1.0" or "1.1"))
        {
            throw new IOException($"Unsupported bundle_version: {manifest.BundleVersion}");
        }
        if (string.IsNullOrEmpty(manifest.Plugin?.Name) || string.IsNullOrEmpty(manifest.Plugin.Version))
        {
            throw new IOException("Invalid bundle manifest: plugin.name and plugin.version are required");
        }
        if (manifest.Platforms == null)
        {
            throw new IOException("Invalid bundle manifest: platforms is required");
        }
        CheckNoNull("schema", manifest.Schemas);
        foreach (var platforms in new[] { manifest.Platforms, manifest.Bridges?.Jni })
        {
            foreach (var platform in CheckNoNull("platform", platforms))
            {
                foreach (var variant in CheckNoNull("variant", platform.Variants))
                {
                    CheckNoNull("schema", variant.Schemas);
                }
            }
        }
    }

    /// <summary>
    /// Get the values of a map in the manifest, if none of them is null.
    /// </summary>
    private static IEnumerable<T> CheckNoNull<T>(string kind, Dictionary<string, T>? entries)
    {
        entries ??= [];
        foreach (var (name, entry) in entries)
        {
            if (entry == null)
            {
                throw new IOException($"Invalid bundle manifest: {kind} {name} is null");
            }
        }
        return entries.Values;
    }

    /// <summary>
    /// Get the verifiers that signatures must pass: the trusted key's, or with embedded-key
    /// integrity checking one for each key in the manifest.
    /// <para>
    /// A key's algorithm chooses the signature files checked: .minisig for an Ed25519 key,
    /// .minisig2 for an SLH-DSA key. Signatures of other algorithms are ignored.
    /// </para>
    /// </summary>
    private List<MinisignVerifier> GetVerifiers()
    {
        if (!string.IsNullOrEmpty(_trustedPublicKey))
        {
            return [new MinisignVerifier(_trustedPublicKey)];
        }
        if (!_embeddedKeyIntegrityOnly)
        {
            throw new IOException(
                "No trusted public key to verify the bundle's signatures with. Set one with " +
                "WithTrustedPublicKey(), or turn verification off with WithSignatureVerification(false).");
        }
        var verifiers = new List<MinisignVerifier>();
        if (!string.IsNullOrEmpty(Manifest.PublicKey))
        {
            verifiers.Add(EmbeddedVerifier(Manifest.PublicKey, "public_key", ".minisig"));
        }
        if (!string.IsNullOrEmpty(Manifest.SlhDsaPublicKey))
        {
            verifiers.Add(EmbeddedVerifier(Manifest.SlhDsaPublicKey, "slh_dsa_public_key", ".minisig2"));
        }
        if (verifiers.Count == 0)
        {
            throw new IOException("The bundle does not contain a public key");
        }
        return verifiers;
    }

    /// <summary>
    /// A verifier for a key from the manifest, which must be of the algorithm its field is for.
    /// </summary>
    private static MinisignVerifier EmbeddedVerifier(string key, string field, string suffix)
    {
        MinisignVerifier verifier;
        try
        {
            verifier = new MinisignVerifier(key);
        }
        catch (ArgumentException e)
        {
            throw new IOException($"The manifest's {field} is not a valid key", e);
        }
        if (verifier.SignatureSuffix != suffix)
        {
            throw new IOException($"The manifest's {field} is a key of the wrong algorithm");
        }
        return verifier;
    }

    /// <summary>
    /// Read the signature of <paramref name="path"/> that <paramref name="verifier"/> checks.
    /// </summary>
    private string ReadSignature(string path, MinisignVerifier verifier)
    {
        var sigPath = path + verifier.SignatureSuffix;
        var sigEntry = _zipArchive.GetEntry(sigPath)
            ?? throw new IOException(
                $"Signature verification enabled but {sigPath} not found in bundle");
        var signature = ReadZipEntry(sigEntry, MaxSignatureSize);
        try
        {
            // Unlike Encoding.UTF8, this does not replace invalid characters
            return new System.Text.UTF8Encoding(false, throwOnInvalidBytes: true).GetString(signature);
        }
        catch (ArgumentException e)
        {
            throw new IOException($"{sigPath} is not valid UTF-8", e);
        }
    }

    private void VerifyManifestSignature(byte[] manifestData)
    {
        foreach (var verifier in GetVerifiers())
        {
            var signature = ReadSignature("manifest.json", verifier);
            try
            {
                if (!verifier.Verify(manifestData, signature))
                {
                    throw new IOException("Manifest signature verification failed");
                }
            }
            catch (CryptographicException e)
            {
                throw new IOException("Manifest signature verification failed", e);
            }
        }
    }

    private void VerifyLibrarySignature(string libraryPath, byte[] libraryData)
    {
        foreach (var verifier in GetVerifiers())
        {
            if (!verifier.Verify(libraryData, ReadSignature(libraryPath, verifier)))
            {
                throw new CryptographicException($"Library signature verification failed: {libraryPath}");
            }
        }
    }

    /// <summary>
    /// Read a file from the archive, if it is not larger than <paramref name="limit"/> bytes.
    /// </summary>
    private static byte[] ReadZipEntry(ZipArchiveEntry entry, long limit)
    {
        try
        {
            using var stream = entry.Open();
            using var memoryStream = new MemoryStream();
            var buffer = new byte[81920];
            int count;
            while ((count = stream.Read(buffer)) > 0)
            {
                // Counts the bytes, because the size that the archive states can be wrong
                if (memoryStream.Length + count > limit)
                {
                    throw new IOException($"{entry.FullName} is larger than {limit} bytes");
                }
                memoryStream.Write(buffer, 0, count);
            }
            return memoryStream.ToArray();
        }
        catch (InvalidDataException e)
        {
            throw new IOException($"Cannot read {entry.FullName} in bundle", e);
        }
    }

    /// <summary>
    /// Get the path in <paramref name="outputDir"/> to extract a library to.
    /// </summary>
    private static string OutputPath(string libraryPath, string outputDir)
    {
        var fileName = Path.GetFileName(libraryPath);
        // On Windows, combining a name such as "C:plugin.dll" gives a path outside outputDir. The rule
        // is the same on every OS
        if (fileName is "" or "." or ".." || fileName.Contains('\0') || libraryPath.Contains(':'))
        {
            throw new IOException($"Not the path of a file: {libraryPath}");
        }
        return Path.Combine(outputDir, fileName);
    }

    private static bool VerifyChecksum(byte[] data, string? expectedChecksum)
    {
        if (expectedChecksum == null)
        {
            return false;
        }
        var hash = SHA256.HashData(data);
        var actualChecksum = Convert.ToHexString(hash).ToLowerInvariant();

        // Handle both "sha256:xxx" and raw "xxx" formats
        var expected = expectedChecksum.StartsWith("sha256:", StringComparison.OrdinalIgnoreCase)
            ? expectedChecksum[7..]
            : expectedChecksum;

        return actualChecksum.Equals(expected, StringComparison.OrdinalIgnoreCase);
    }

    private static string DetectPlatform()
    {
        string osName;
        if (RuntimeInformation.IsOSPlatform(OSPlatform.Linux))
            osName = "linux";
        else if (RuntimeInformation.IsOSPlatform(OSPlatform.OSX))
            osName = "darwin";
        else if (RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
            osName = "windows";
        else
            osName = "unknown";

        var arch = RuntimeInformation.OSArchitecture;
        var archName = arch switch
        {
            Architecture.X64 => "x86_64",
            Architecture.Arm64 => "aarch64",
            Architecture.X86 => "x86",
            Architecture.Arm => "arm",
            _ => arch.ToString().ToLowerInvariant()
        };

        return $"{osName}-{archName}";
    }

    /// <summary>
    /// Builder for BundleLoader.
    /// </summary>
    public sealed class Builder
    {
        internal string? BundlePath { get; private set; }
        internal bool VerifySignatures { get; private set; } = true; // Secure by default
        internal string? TrustedPublicKey { get; private set; }
        internal bool EmbeddedKeyIntegrityOnly { get; private set; }
        internal long MaxFileSize { get; private set; } = DefaultMaxFileSize;

        /// <summary>
        /// Set the path to the bundle file.
        /// </summary>
        public Builder WithBundlePath(string path)
        {
            BundlePath = path;
            return this;
        }

        /// <summary>
        /// Enable or disable signature verification.
        /// <para>
        /// Default: true (verification enabled), which needs a trusted public key
        /// </para>
        /// <para>
        /// <b>WARNING:</b> Disabling signature verification means
        /// the bundle can contain malicious code. Only disable for development/testing.
        /// </para>
        /// </summary>
        public Builder WithSignatureVerification(bool verify)
        {
            VerifySignatures = verify;
            return this;
        }

        /// <summary>
        /// Set the public key that the bundle's signatures must match.
        /// <para>
        /// Required unless signature verification is turned off. Get the key from the
        /// plugin's author, not from the bundle.
        /// </para>
        /// </summary>
        /// <param name="publicKey">
        /// Minisign public key in base64 format. An Ed25519 key ("RW...") checks the bundle's Ed25519
        /// signatures and an SLH-DSA key ("U0...") its SLH-DSA signatures; signatures of the other
        /// algorithm are ignored.
        /// </param>
        public Builder WithTrustedPublicKey(string? publicKey)
        {
            TrustedPublicKey = publicKey;
            return this;
        }

        /// <summary>
        /// Without a trusted public key, verify signatures against the keys inside the bundle:
        /// those of every algorithm the manifest has a key for.
        /// <para>
        /// <b>WARNING:</b> This detects corruption, but not tampering: anyone can
        /// change a bundle and sign it again with their own key.
        /// </para>
        /// </summary>
        public Builder WithEmbeddedKeyIntegrityOnly(bool integrityOnly)
        {
            EmbeddedKeyIntegrityOnly = integrityOnly;
            return this;
        }

        /// <summary>
        /// Set the largest file to read from the bundle, in bytes once decompressed.
        /// <para>
        /// Default: 1 GiB. Reading a larger file throws an <see cref="IOException"/>. A file must
        /// also fit in a byte array, so it cannot be larger than about 2 GiB.
        /// </para>
        /// <para>
        /// Files are read into memory before their checksum and signature are checked, so this
        /// also limits how much memory a malicious bundle can use. It does not apply to the
        /// manifest (16 MiB) and signatures (1 MiB).
        /// </para>
        /// </summary>
        /// <param name="bytes">The limit.</param>
        /// <exception cref="ArgumentOutOfRangeException">If <paramref name="bytes"/> is not positive.</exception>
        public Builder WithMaxFileSize(long bytes)
        {
            ArgumentOutOfRangeException.ThrowIfNegativeOrZero(bytes);
            MaxFileSize = bytes;
            return this;
        }

        /// <summary>
        /// Build the BundleLoader.
        /// </summary>
        /// <exception cref="InvalidOperationException">If bundlePath is not set.</exception>
        /// <exception cref="FileNotFoundException">If the bundle file doesn't exist.</exception>
        /// <exception cref="IOException">If the bundle cannot be opened or manifest is invalid.</exception>
        public BundleLoader Build()
        {
            if (string.IsNullOrEmpty(BundlePath))
            {
                throw new InvalidOperationException("bundlePath must be set");
            }
            if (!File.Exists(BundlePath))
            {
                throw new FileNotFoundException($"Bundle not found: {BundlePath}", BundlePath);
            }
            return new BundleLoader(this);
        }
    }
}
