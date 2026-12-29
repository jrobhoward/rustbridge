using System.IO.Compression;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace RustBridge.Tests;

/// <summary>
/// Tests for <see cref="BundleLoader"/>.
/// </summary>
public class BundleLoaderTests : IDisposable
{
    // A signed bundle shared by every loader's tests
    private static readonly string SignedBundle = Path.Combine(AppContext.BaseDirectory, "signed.rbp");
    private const string SignedBundleKey = "RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn";
    private const string OtherKey = "RWRX0dXiesomR/SPv8ukThZBrY9f8LrZd0XFz/H5E9jtSR0G9/sRXPu0";

    // The same bundle with another plugin name in its manifest, and the same size and checksums
    private static readonly string SwappedBundle = Path.Combine(AppContext.BaseDirectory, "signed-swapped.rbp");

    // Signed with SLH-DSA only
    private static readonly string SlhDsaBundle = Path.Combine(AppContext.BaseDirectory, "signed-slh-dsa.rbp");
    private const string SlhDsaKey = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj";
    private const string OtherSlhDsaKey = "U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftk";

    private readonly string _tempDir;

    public BundleLoaderTests()
    {
        _tempDir = Path.Combine(Path.GetTempPath(), $"rustbridge-test-{Guid.NewGuid():N}");
        Directory.CreateDirectory(_tempDir);
    }

    public void Dispose()
    {
        if (Directory.Exists(_tempDir))
        {
            Directory.Delete(_tempDir, recursive: true);
        }
    }

    [Fact]
    public void Builder___NoBundlePath___ThrowsInvalidOperationException()
    {
        var exception = Assert.Throws<InvalidOperationException>(() =>
            BundleLoader.Create().Build());

        Assert.Contains("bundlePath", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void Builder___NonexistentPath___ThrowsFileNotFoundException()
    {
        Assert.Throws<FileNotFoundException>(() =>
            BundleLoader.Create()
                .WithBundlePath("/nonexistent/path/bundle.rbp")
                .Build());
    }

    [Fact]
    public void Builder___PathAsString___Works()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        Assert.NotNull(loader);
        Assert.NotNull(loader.Manifest);
    }

    [Fact]
    public void Builder___VerifySignaturesDefault___IsTrue()
    {
        var bundlePath = CreateMinimalBundle();

        var exception = Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(bundlePath)
                .Build());

        Assert.Contains("WithTrustedPublicKey()", exception.Message);
    }

    [Fact]
    public void Builder___SignedBundleWithoutTrustedKey___ThrowsIOException()
    {
        var exception = Assert.Throws<IOException>(() =>
            BundleLoader.Create().WithBundlePath(SignedBundle).Build());

        Assert.Contains("WithTrustedPublicKey()", exception.Message);
    }

    // The signed bundle also has a file and manifest fields that this version does not know
    [Fact]
    public void ExtractLibrary___TrustedKey___Succeeds()
    {
        using var loader = BundleLoader.Create()
            .WithBundlePath(SignedBundle)
            .WithTrustedPublicKey(SignedBundleKey)
            .Build();

        var library = loader.ExtractLibrary();

        Assert.True(File.Exists(library));
    }

    [Fact]
    public void Builder___OtherTrustedKey___ThrowsIOException()
    {
        Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(SignedBundle)
                .WithTrustedPublicKey(OtherKey)
                .WithEmbeddedKeyIntegrityOnly(true)
                .Build());
    }

    [Theory]
    [InlineData("signed.rbp")]
    [InlineData("signed-slh-dsa.rbp")]
    public void ExtractLibrary___SlhDsaTrustedKey___Succeeds(string bundle)
    {
        using var loader = BundleLoader.Create()
            .WithBundlePath(Path.Combine(AppContext.BaseDirectory, bundle))
            .WithTrustedPublicKey(SlhDsaKey)
            .Build();

        var library = loader.ExtractLibrary(_tempDir);

        Assert.True(File.Exists(library));
    }

    [Fact]
    public void Builder___OtherSlhDsaTrustedKey___ThrowsIOException()
    {
        Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(SignedBundle)
                .WithTrustedPublicKey(OtherSlhDsaKey)
                .Build());
    }

    [Fact]
    public void Builder___SlhDsaOnlyBundleWithEd25519Key___ThrowsIOException()
    {
        var exception = Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(SlhDsaBundle)
                .WithTrustedPublicKey(SignedBundleKey)
                .Build());

        Assert.Contains("manifest.json.minisig not found", exception.Message);
    }

    [Fact]
    public void ExtractLibrary___Ed25519Key___IgnoresBadSlhDsaSignature()
    {
        var bundle = CopyReplacing(SignedBundle, "lib/libtest.so.minisig2", "bad");
        using var loader = BundleLoader.Create()
            .WithBundlePath(bundle)
            .WithTrustedPublicKey(SignedBundleKey)
            .Build();

        var library = loader.ExtractLibrary(_tempDir);

        Assert.True(File.Exists(library));
    }

    [Fact]
    public void ExtractLibrary___SlhDsaKeyWithBadSlhDsaSignature___ThrowsCryptographicException()
    {
        var bundle = CopyReplacing(SignedBundle, "lib/libtest.so.minisig2", "bad");
        using var loader = BundleLoader.Create()
            .WithBundlePath(bundle)
            .WithTrustedPublicKey(SlhDsaKey)
            .Build();

        Assert.Throws<CryptographicException>(() => loader.ExtractLibrary(_tempDir));
    }

    [Theory]
    [InlineData("signed.rbp", null, true)]
    [InlineData("signed-slh-dsa.rbp", null, true)]
    [InlineData("signed.rbp", "lib/libtest.so.minisig", false)]
    [InlineData("signed.rbp", "lib/libtest.so.minisig2", false)]
    public void ExtractLibrary___EmbeddedKeys___ChecksEveryAlgorithm(string bundle, string? broken, bool succeeds)
    {
        var path = Path.Combine(AppContext.BaseDirectory, bundle);
        if (broken != null)
        {
            path = CopyReplacing(path, broken, "bad");
        }
        using var loader = BundleLoader.Create()
            .WithBundlePath(path)
            .WithEmbeddedKeyIntegrityOnly(true)
            .Build();

        var exception = Record.Exception(() => loader.ExtractLibrary(_tempDir));

        Assert.Equal(succeeds, exception == null);
    }

    [Fact]
    public void Manifest___SlhDsaOnlyBundle___HasSlhDsaKeyOnly()
    {
        using var loader = BundleLoader.Create()
            .WithBundlePath(SlhDsaBundle)
            .WithTrustedPublicKey(SlhDsaKey)
            .Build();

        Assert.Null(loader.Manifest.PublicKey);
        Assert.Equal(SlhDsaKey, loader.Manifest.SlhDsaPublicKey);
    }

    /// <summary>
    /// Copy a bundle into the temporary directory, replacing one file in it.
    /// </summary>
    private string CopyReplacing(string source, string name, string contents)
    {
        var copy = Path.Combine(_tempDir, $"bundle-{Guid.NewGuid():N}.rbp");
        File.Copy(source, copy);
        using (var archive = ZipFile.Open(copy, ZipArchiveMode.Update))
        {
            archive.GetEntry(name)!.Delete();
            using var writer = new StreamWriter(archive.CreateEntry(name).Open());
            writer.Write(contents);
        }
        return copy;
    }

    [Fact]
    public void ExtractLibrary___EmbeddedKeyIntegrityOnly___Succeeds()
    {
        using var loader = BundleLoader.Create()
            .WithBundlePath(SignedBundle)
            .WithEmbeddedKeyIntegrityOnly(true)
            .Build();

        var library = loader.ExtractLibrary();

        Assert.True(File.Exists(library));
    }

    [Fact]
    public void GetManifest___ReturnsParsedManifest()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var manifest = loader.Manifest;

        Assert.NotNull(manifest);
        Assert.Equal("1.0", manifest.BundleVersion);
        Assert.NotNull(manifest.Plugin);
        Assert.Equal("test-plugin", manifest.Plugin.Name);
        Assert.Equal("1.0.0", manifest.Plugin.Version);
    }

    [Fact]
    public void ListFiles___ReturnsAllFiles()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var files = loader.ListFiles();

        Assert.Contains("manifest.json", files);
    }

    [Fact]
    public void ExtractLibrary___UnsupportedPlatform___ThrowsIOException()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var exception = Assert.Throws<IOException>(() =>
            loader.ExtractLibrary("unknown-platform", _tempDir));

        Assert.Contains("not supported", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void ExtractLibrary___MissingLibraryFile___ThrowsIOException()
    {
        var bundlePath = CreateBundleWithPlatformButNoLibrary();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var exception = Assert.Throws<IOException>(() =>
            loader.ExtractLibrary("linux-x86_64", _tempDir));

        Assert.Contains("not found", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void ExtractLibrary___ChecksumMismatch___ThrowsIOException()
    {
        var bundlePath = CreateBundleWithBadChecksum();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var exception = Assert.Throws<IOException>(() =>
            loader.ExtractLibrary("linux-x86_64", _tempDir));

        Assert.Contains("Checksum", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void ExtractLibrary___ValidChecksum___Succeeds()
    {
        var bundlePath = CreateBundleWithValidLibrary();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var extractedLib = loader.ExtractLibrary("linux-x86_64", _tempDir);

        Assert.True(File.Exists(extractedLib));
        Assert.Contains("libtest.so", extractedLib);
    }

    [Fact]
    public void ExtractLibrary___ChecksumWithoutPrefix___Succeeds()
    {
        var bundlePath = CreateBundleWithValidLibraryNoChecksumPrefix();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var extractedLib = loader.ExtractLibrary("linux-x86_64", _tempDir);

        Assert.True(File.Exists(extractedLib));
    }

    [Fact]
    public void GetSchemas___NoSchemas___ReturnsEmptyDictionary()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var schemas = loader.GetSchemas();

        Assert.Empty(schemas);
    }

    [Fact]
    public void ExtractSchema___MissingSchema___ThrowsIOException()
    {
        var bundlePath = CreateMinimalBundle();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var exception = Assert.Throws<IOException>(() =>
            loader.ExtractSchema("nonexistent.h", _tempDir));

        Assert.Contains("not found", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void ExtractSchema___ValidSchema___Succeeds()
    {
        var bundlePath = CreateBundleWithSchema();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var schemaPath = loader.ExtractSchema("messages.h", Path.Combine(_tempDir, "schemas"));

        Assert.True(File.Exists(schemaPath));
        var content = File.ReadAllText(schemaPath);
        Assert.Contains("typedef struct", content);
    }

    /// <summary>
    /// The schema names shared by every loader that extracts schemas.
    /// </summary>
    [Theory]
    [MemberData(nameof(SharedSchemaNames))]
    public void ExtractSchema___SharedSchemaName___StaysInOutputDir(string name, string schemaName, bool valid)
    {
        _ = name; // shown in the test's display name
        var outputDir = Path.Combine(_tempDir, "a", "b", "schemas");
        var bundlePath = CreateBundleWithSchema(schemaName);

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        if (valid)
        {
            var schemaPath = loader.ExtractSchema(schemaName, outputDir);

            Assert.Equal(Path.Combine(outputDir, schemaName), schemaPath);
            Assert.Contains("typedef struct", File.ReadAllText(schemaPath));
        }
        else
        {
            Assert.Throws<IOException>(() => loader.ExtractSchema(schemaName, outputDir));

            Assert.Equal([bundlePath], Directory.GetFiles(_tempDir, "*", SearchOption.AllDirectories));
        }
    }

    public static TheoryData<string, string, bool> SharedSchemaNames()
    {
        var json = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "schema_names.json"));
        using var cases = JsonDocument.Parse(json);
        var data = new TheoryData<string, string, bool>();
        foreach (var testCase in cases.RootElement.EnumerateArray())
        {
            data.Add(
                testCase.GetProperty("name").GetString()!,
                testCase.GetProperty("schema").GetString()!,
                testCase.GetProperty("valid").GetBoolean());
        }

        return data;
    }

    [Fact]
    public async Task Build___BundleChangesWhileLoading___ReportsOnlySignedManifest()
    {
        if (OperatingSystem.IsWindows())
        {
            return; // The file cannot be opened for writing while a loader has it open
        }
        var bundle = Path.Combine(_tempDir, "changing.rbp");
        var signed = File.ReadAllBytes(SignedBundle);
        var swapped = File.ReadAllBytes(SwappedBundle);
        File.WriteAllBytes(bundle, signed);
        var loadedNames = new Dictionary<string, int>();
        using var stop = new CancellationTokenSource();
        using var file = new FileStream(bundle, FileMode.Open, FileAccess.Write, FileShare.ReadWrite);

        var writer = Task.Run(() =>
        {
            while (!stop.IsCancellationRequested)
            {
                RandomAccess.Write(file.SafeFileHandle, swapped, 0);
                RandomAccess.Write(file.SafeFileHandle, signed, 0);
            }
        });
        for (var i = 0; i < 200; i++)
        {
            try
            {
                using var loader = BundleLoader.Create()
                    .WithBundlePath(bundle).WithTrustedPublicKey(SignedBundleKey).Build();
                var name = loader.Manifest.Plugin!.Name!;
                loadedNames[name] = loadedNames.GetValueOrDefault(name) + 1;
            }
            catch (Exception e) when (e is IOException or JsonException or InvalidDataException)
            {
                // It loaded the unsigned manifest, or parts of both
            }
        }
        stop.Cancel();
        await writer;

        Assert.Equal(["signed-test"], loadedNames.Keys);
    }

    private static readonly Dictionary<string, JsonElement> MalformedBundles =
        JsonDocument.Parse(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "malformed_bundles.json")))
            .RootElement.EnumerateArray().ToDictionary(c => c.GetProperty("name").GetString()!);

    public static TheoryData<string> MalformedBundleNames => new(MalformedBundles.Keys);

    [Theory]
    [MemberData(nameof(MalformedBundleNames))]
    public void MalformedBundles___SharedCases___HaveExpectedResult(string name)
    {
        string Field(string field) => MalformedBundles[name].GetProperty(field).GetString()!;
        var bundle = Path.Combine(_tempDir, "test.rbp");
        File.WriteAllBytes(bundle, Convert.FromHexString(Field("bundle")));
        var output = Path.Combine(_tempDir, "out");
        var builder = BundleLoader.Create().WithBundlePath(bundle);
        _ = Field("check") switch
        {
            "trusted" => builder.WithTrustedPublicKey(SignedBundleKey),
            "embedded" => builder.WithEmbeddedKeyIntegrityOnly(true),
            _ => builder.WithSignatureVerification(false),
        };
        Action<BundleLoader>[] actions = Field("uses") switch
        {
            "library" => [loader => loader.ExtractLibrary(output), loader => loader.ExtractLibrary()],
            "schema" => [loader => loader.ReadSchema("messages.json"), loader => loader.ExtractSchema("messages.json", output)],
            _ => [loader => loader.ExtractJniBridge(output), loader => loader.ExtractJniBridge()],
        };

        // Any other exception is not documented, and fails the test
        foreach (var action in actions)
        {
            bool loaded;
            try
            {
                using var loader = builder.Build();
                action(loader);
                loaded = true;
            }
            catch (Exception e) when (e is IOException or CryptographicException)
            {
                loaded = false;
            }

            if (Field("result") != "either")
            {
                Assert.Equal(Field("result") == "loads", loaded);
            }
        }
        try
        {
            using var loader = builder.Build();
            loader.HasJniBridge();
            loader.GetDefaultVariant("linux-x86_64");
            loader.ListFiles();
            loader.ListVariants("linux-x86_64");
        }
        catch (IOException)
        {
            Assert.NotEqual("loads", Field("result"));
        }
    }

    [Fact]
    public void Extract___ExistingFile___ThrowsIOExceptionAndKeepsFile()
    {
        using var loader = Unverified(WriteBundleWithBridge()).Build();
        var existing = Path.Combine(_tempDir, "libtest.so");
        File.WriteAllText(existing, "existing");

        var library = Assert.Throws<IOException>(() => loader.ExtractLibrary(_tempDir));
        var bridge = Assert.Throws<IOException>(() => loader.ExtractJniBridge(_tempDir));

        Assert.Contains("already exists", library.Message);
        Assert.Contains("already exists", bridge.Message);
        Assert.Equal("existing", File.ReadAllText(existing));
    }

    [Fact]
    public void Extract___DanglingSymbolicLink___ThrowsIOExceptionAndDoesNotFollowIt()
    {
        // Creating a symbolic link needs a privilege on Windows
        if (OperatingSystem.IsWindows())
        {
            return;
        }
        using var loader = Unverified(WriteBundleWithBridge()).Build();
        var target = Path.Combine(_tempDir, "target");
        File.CreateSymbolicLink(Path.Combine(_tempDir, "libtest.so"), target);

        Assert.Throws<IOException>(() => loader.ExtractLibrary(_tempDir));
        Assert.Throws<IOException>(() => loader.ExtractJniBridge(_tempDir));

        Assert.False(File.Exists(target));
    }

    /// <summary>
    /// Write a bundle that has a library and a JNI bridge for every platform.
    /// </summary>
    private string WriteBundleWithBridge()
    {
        var bundle = Path.Combine(_tempDir, "test.rbp");
        var contents = MalformedBundles["valid, bridge"].GetProperty("bundle").GetString()!;
        File.WriteAllBytes(bundle, Convert.FromHexString(contents));
        return bundle;
    }

    [Fact]
    public void Extract___ToTempDirectory___DirectoryIsPrivate()
    {
        // Windows has no file modes. A user's temporary directory is private there
        if (OperatingSystem.IsWindows())
        {
            return;
        }
        using var loader = Unverified(WriteBundleWithBridge()).Build();

        var library = File.GetUnixFileMode(Path.GetDirectoryName(loader.ExtractLibrary())!);
        var bridge = File.GetUnixFileMode(Path.GetDirectoryName(loader.ExtractJniBridge())!);

        Assert.Equal(UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute, library);
        Assert.Equal(library, bridge);
    }

    private static BundleLoader.Builder Unverified(string bundlePath) =>
        BundleLoader.Create().WithBundlePath(bundlePath).WithSignatureVerification(false);

    /// <summary>
    /// A copy of the signed bundle, with spaces after its manifest to make it this many bytes long.
    /// </summary>
    private string CopyWithManifestOfSize(int size)
    {
        using var bundle = ZipFile.OpenRead(SignedBundle);
        using var reader = new StreamReader(bundle.GetEntry("manifest.json")!.Open());
        return CopyReplacing(SignedBundle, "manifest.json", reader.ReadToEnd().PadRight(size));
    }

    private static long SignedLibrarySize()
    {
        using var bundle = ZipFile.OpenRead(SignedBundle);
        return bundle.GetEntry("lib/libtest.so")!.Length;
    }

    [Fact]
    public void Build___ManifestAtSizeLimit___Succeeds()
    {
        var bundle = CopyWithManifestOfSize(16 * 1024 * 1024);

        using var loader = Unverified(bundle).Build();

        Assert.NotNull(loader.Manifest);
    }

    [Fact]
    public void Build___ManifestOverSizeLimit___ThrowsIOException()
    {
        var bundle = CopyWithManifestOfSize(16 * 1024 * 1024 + 1);

        var exception = Assert.Throws<IOException>(() => Unverified(bundle).Build());

        Assert.Contains("manifest.json is larger than 16777216 bytes", exception.Message);
    }

    [Theory]
    [InlineData("manifest.json.minisig")]
    [InlineData("lib/libtest.so.minisig")]
    public void ExtractLibrary___SignatureOverSizeLimit___ThrowsIOException(string file)
    {
        var bundle = CopyReplacing(SignedBundle, file, new string(' ', 1024 * 1024 + 1));

        var exception = Assert.Throws<IOException>(() =>
        {
            using var loader = BundleLoader.Create()
                .WithBundlePath(bundle).WithTrustedPublicKey(SignedBundleKey).Build();
            loader.ExtractLibrary(Path.Combine(_tempDir, "out"));
        });

        Assert.Contains($"{file} is larger than 1048576 bytes", exception.Message);
    }

    [Fact]
    public void WithMaxFileSize___LibraryAtLimit___IsExtracted()
    {
        var size = SignedLibrarySize();
        using var loader = Unverified(SignedBundle).WithMaxFileSize(size).Build();

        var library = loader.ExtractLibrary(Path.Combine(_tempDir, "out"));

        Assert.Equal(size, new FileInfo(library).Length);
    }

    [Fact]
    public void WithMaxFileSize___LibraryOverLimit___WritesNothing()
    {
        var output = Path.Combine(_tempDir, "out");
        using var loader = Unverified(SignedBundle).WithMaxFileSize(SignedLibrarySize() - 1).Build();

        var exception = Assert.Throws<IOException>(() => loader.ExtractLibrary(output));

        Assert.Contains("is larger than", exception.Message);
        Assert.False(Directory.Exists(output));
    }

    [Fact]
    public void WithMaxFileSize___LargestValue___ReadsFiles()
    {
        using var loader = Unverified(SignedBundle).WithMaxFileSize(long.MaxValue).Build();

        var library = loader.ExtractLibrary(Path.Combine(_tempDir, "out"));

        Assert.True(File.Exists(library));
    }

    [Fact]
    public void WithMaxFileSize___Zero___ThrowsArgumentOutOfRangeException()
    {
        Assert.Throws<ArgumentOutOfRangeException>(() => BundleLoader.Create().WithMaxFileSize(0));
    }

    [Fact]
    public void ReadSchema___ValidSchema___ReturnsContent()
    {
        var bundlePath = CreateBundleWithSchema();

        using var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var content = loader.ReadSchema("messages.h");

        Assert.Contains("typedef struct", content);
    }

    [Fact]
    public void Dispose___CanBeCalledMultipleTimes()
    {
        var bundlePath = CreateMinimalBundle();

        var loader = BundleLoader.Create()
            .WithBundlePath(bundlePath)
            .WithSignatureVerification(false)
            .Build();

        var exception = Record.Exception(() =>
        {
            loader.Dispose();
            loader.Dispose();
        });

        Assert.Null(exception);
    }

    [Fact]
    public void Bundle___WithoutManifest___ThrowsIOException()
    {
        var bundlePath = CreateBundleWithoutManifest();

        var exception = Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(bundlePath)
                .WithSignatureVerification(false)
                .Build());

        Assert.Contains("manifest.json", exception.Message);
    }

    [Fact]
    public void Bundle___InvalidManifestJson___ThrowsIOException()
    {
        var bundlePath = CreateBundleWithInvalidManifest();

        Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(bundlePath)
                .WithSignatureVerification(false)
                .Build());
    }

    [Fact]
    public void Builder___UnsignedBundleWithTrustedKey___ThrowsIOException()
    {
        var bundlePath = CreateMinimalBundle();

        var exception = Assert.Throws<IOException>(() =>
            BundleLoader.Create()
                .WithBundlePath(bundlePath)
                .WithSignatureVerification(true)
                .WithTrustedPublicKey(SignedBundleKey)
                .Build());

        // Should fail because there's no signature file, not because of missing key
        Assert.Contains("minisig", exception.Message, StringComparison.OrdinalIgnoreCase);
    }

    // Helper methods to create test bundles

    private string CreateMinimalBundle()
    {
        var bundlePath = Path.Combine(_tempDir, "test.rbp");

        const string manifest = """
            {
                "bundle_version": "1.0",
                "plugin": {
                    "name": "test-plugin",
                    "version": "1.0.0"
                },
                "platforms": {}
            }
            """;

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var entry = archive.CreateEntry("manifest.json");
            using var writer = new StreamWriter(entry.Open());
            writer.Write(manifest);
        }

        return bundlePath;
    }

    private string CreateBundleWithPlatformButNoLibrary()
    {
        var bundlePath = Path.Combine(_tempDir, "test-no-lib.rbp");

        const string manifest = """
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

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var entry = archive.CreateEntry("manifest.json");
            using var writer = new StreamWriter(entry.Open());
            writer.Write(manifest);
        }

        return bundlePath;
    }

    private string CreateBundleWithBadChecksum()
    {
        var bundlePath = Path.Combine(_tempDir, "test-bad-checksum.rbp");

        const string manifest = """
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

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var manifestEntry = archive.CreateEntry("manifest.json");
            using (var writer = new StreamWriter(manifestEntry.Open()))
            {
                writer.Write(manifest);
            }

            var libEntry = archive.CreateEntry("lib/linux-x86_64/libtest.so");
            using (var writer = new StreamWriter(libEntry.Open()))
            {
                writer.Write("fake library content");
            }
        }

        return bundlePath;
    }

    private string CreateBundleWithValidLibrary()
    {
        var bundlePath = Path.Combine(_tempDir, "test-valid.rbp");

        var libContent = Encoding.UTF8.GetBytes("fake library content for testing");
        var checksum = Sha256Hex(libContent);

        var manifest = $$"""
            {
                "bundle_version": "1.0",
                "plugin": {
                    "name": "test-plugin",
                    "version": "1.0.0"
                },
                "platforms": {
                    "linux-x86_64": {
                        "library": "lib/linux-x86_64/libtest.so",
                        "checksum": "sha256:{{checksum}}"
                    }
                }
            }
            """;

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var manifestEntry = archive.CreateEntry("manifest.json");
            using (var writer = new StreamWriter(manifestEntry.Open()))
            {
                writer.Write(manifest);
            }

            var libEntry = archive.CreateEntry("lib/linux-x86_64/libtest.so");
            using (var stream = libEntry.Open())
            {
                stream.Write(libContent);
            }
        }

        return bundlePath;
    }

    private string CreateBundleWithValidLibraryNoChecksumPrefix()
    {
        var bundlePath = Path.Combine(_tempDir, "test-valid-no-prefix.rbp");

        var libContent = Encoding.UTF8.GetBytes("fake library content for testing");
        var checksum = Sha256Hex(libContent);

        // Note: checksum without "sha256:" prefix
        var manifest = $$"""
            {
                "bundle_version": "1.0",
                "plugin": {
                    "name": "test-plugin",
                    "version": "1.0.0"
                },
                "platforms": {
                    "linux-x86_64": {
                        "library": "lib/linux-x86_64/libtest.so",
                        "checksum": "{{checksum}}"
                    }
                }
            }
            """;

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var manifestEntry = archive.CreateEntry("manifest.json");
            using (var writer = new StreamWriter(manifestEntry.Open()))
            {
                writer.Write(manifest);
            }

            var libEntry = archive.CreateEntry("lib/linux-x86_64/libtest.so");
            using (var stream = libEntry.Open())
            {
                stream.Write(libContent);
            }
        }

        return bundlePath;
    }

    private string CreateBundleWithSchema(string schemaName = "messages.h")
    {
        var bundlePath = Path.Combine(_tempDir, "test-schema.rbp");

        var schemaContent = Encoding.UTF8.GetBytes("""
            // Auto-generated header
            typedef struct {
                uint32_t version;
                uint8_t key[64];
            } SmallRequest;
            """);
        var schemaChecksum = Sha256Hex(schemaContent);

        var manifest = $$"""
            {
                "bundle_version": "1.0",
                "plugin": {
                    "name": "test-plugin",
                    "version": "1.0.0"
                },
                "platforms": {},
                "schemas": {
                    {{JsonSerializer.Serialize(schemaName)}}: {
                        "path": "schemas/messages.h",
                        "format": "c-header",
                        "checksum": "sha256:{{schemaChecksum}}",
                        "description": "C struct definitions"
                    }
                }
            }
            """;

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var manifestEntry = archive.CreateEntry("manifest.json");
            using (var writer = new StreamWriter(manifestEntry.Open()))
            {
                writer.Write(manifest);
            }

            var schemaEntry = archive.CreateEntry("schemas/messages.h");
            using (var stream = schemaEntry.Open())
            {
                stream.Write(schemaContent);
            }
        }

        return bundlePath;
    }

    private string CreateBundleWithoutManifest()
    {
        var bundlePath = Path.Combine(_tempDir, "test-no-manifest.rbp");

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var entry = archive.CreateEntry("some-file.txt");
            using var writer = new StreamWriter(entry.Open());
            writer.Write("content");
        }

        return bundlePath;
    }

    private string CreateBundleWithInvalidManifest()
    {
        var bundlePath = Path.Combine(_tempDir, "test-invalid-manifest.rbp");

        using (var zipStream = new FileStream(bundlePath, FileMode.Create))
        using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
        {
            var entry = archive.CreateEntry("manifest.json");
            using var writer = new StreamWriter(entry.Open());
            writer.Write("{ invalid json }}}");
        }

        return bundlePath;
    }

    private static string Sha256Hex(byte[] data)
    {
        var hash = SHA256.HashData(data);
        return Convert.ToHexString(hash).ToLowerInvariant();
    }
}
