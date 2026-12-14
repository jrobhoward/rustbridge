using System.Security.Cryptography;
using System.Text;
using NSec.Cryptography;
using Org.BouncyCastle.Crypto.Parameters;
using Org.BouncyCastle.Crypto.Signers;

namespace RustBridge;

/// <summary>
/// Minisign signature verification, for Ed25519 and SLH-DSA keys.
/// <para>
/// This class parses and verifies minisign signatures. The public key chooses the algorithm:
/// an Ed25519 key ("RW...") verifies minisign 1 signatures (.minisig files), and an
/// SLH-DSA-SHA2-128s key ("U0...") verifies minisign 2 signatures (.minisig2 files).
/// </para>
/// <para>
/// <b>Minisign Format:</b>
/// <list type="bullet">
/// <item>Public key: Base64-encoded 42 bytes (2-byte algorithm ID "Ed" or "SL" + 8-byte key ID + 32-byte key)</item>
/// <item>Ed25519 signature: Base64-encoded 74 bytes (2-byte algorithm ID "ED" + 8-byte key ID + 64-byte
/// signature), and a global signature line</item>
/// <item>SLH-DSA signature: Base64-encoded 7866 bytes (2-byte algorithm ID "SL" + 8-byte key ID +
/// 7856-byte signature), and no global signature</item>
/// </list>
/// </para>
/// </summary>
/// <seealso href="https://jedisct1.github.io/minisign/">Minisign</seealso>
public class MinisignVerifier
{
    private const int PublicKeyBytes = 32;
    private const int Ed25519SignatureBytes = 64;
    private const int SlhDsaSignatureBytes = 7856;
    private const int KeyIdBytes = 8;
    private const int AlgorithmIdBytes = 2;

    private const string UntrustedCommentPrefix = "untrusted comment: ";
    private const string TrustedCommentPrefix = "trusted comment: ";

    private static ReadOnlySpan<byte> PublicKeyAlgorithmId => "Ed"u8;
    private static ReadOnlySpan<byte> SignatureAlgorithmId => "ED"u8; // prehashed with BLAKE2b
    private static ReadOnlySpan<byte> LegacyAlgorithmId => "Ed"u8; // not prehashed
    private static ReadOnlySpan<byte> SlhDsaAlgorithmId => "SL"u8; // key and signature

    // SLH-DSA signs SHA-256(data) || trusted comment, in pure mode with this context string
    private static readonly byte[] SlhDsaContext = "minisign"u8.ToArray();

    // Exactly one of these is set
    private readonly PublicKey? _ed25519Key;
    private readonly SlhDsaPublicKeyParameters? _slhDsaKey;
    private readonly byte[] _keyId;

    /// <summary>
    /// Create a verifier from a minisign public key string.
    /// </summary>
    /// <param name="publicKeyBase64">Minisign public key in base64 format: Ed25519 ("RW...") or SLH-DSA ("U0...").</param>
    /// <exception cref="ArgumentNullException">If publicKeyBase64 is null.</exception>
    /// <exception cref="ArgumentException">If the key format is invalid.</exception>
    public MinisignVerifier(string publicKeyBase64)
    {
        ArgumentNullException.ThrowIfNull(publicKeyBase64);
        if (string.IsNullOrWhiteSpace(publicKeyBase64))
        {
            throw new ArgumentException("Public key cannot be empty or whitespace", nameof(publicKeyBase64));
        }

        var (isSlhDsa, publicKeyBytes, keyId) = ParsePublicKey(publicKeyBase64);
        _keyId = keyId;

        if (isSlhDsa)
        {
            _slhDsaKey = SlhDsaPublicKeyParameters.FromEncoding(SlhDsaParameters.slh_dsa_sha2_128s, publicKeyBytes);
            return;
        }

        // Create NSec public key from raw bytes
        if (!PublicKey.TryImport(SignatureAlgorithm.Ed25519, publicKeyBytes, KeyBlobFormat.RawPublicKey, out var key) || key == null)
        {
            throw new ArgumentException("Failed to import Ed25519 public key");
        }
        _ed25519Key = key;
    }

    /// <summary>
    /// The suffix of the signature files this key verifies: ".minisig" (Ed25519) or ".minisig2" (SLH-DSA).
    /// </summary>
    internal string SignatureSuffix => _slhDsaKey != null ? ".minisig2" : ".minisig";

    /// <summary>
    /// Parse a minisign public key from base64 format.
    /// Format: 2 bytes algorithm ID + 8 bytes key ID + 32 bytes public key
    /// </summary>
    private static (bool isSlhDsa, byte[] publicKey, byte[] keyId) ParsePublicKey(string publicKeyBase64)
    {
        byte[] decoded;
        try
        {
            decoded = DecodeBase64(publicKeyBase64.Trim());
        }
        catch (FormatException ex)
        {
            throw new ArgumentException("Invalid base64 encoding in public key", ex);
        }

        var expectedLength = AlgorithmIdBytes + KeyIdBytes + PublicKeyBytes;
        if (decoded.Length != expectedLength)
        {
            throw new ArgumentException(
                $"Invalid public key length: expected {expectedLength}, got {decoded.Length}");
        }

        // Verify algorithm ID
        var algorithmId = decoded.AsSpan(0, AlgorithmIdBytes);
        var isSlhDsa = algorithmId.SequenceEqual(SlhDsaAlgorithmId);
        if (!isSlhDsa && !algorithmId.SequenceEqual(PublicKeyAlgorithmId))
        {
            throw new ArgumentException(
                $"Invalid algorithm ID: expected Ed25519 or SLH-DSA, got {Convert.ToHexString(algorithmId)}");
        }

        // Extract the 8-byte key ID (right after algorithm ID)
        var keyId = decoded.AsSpan(AlgorithmIdBytes, KeyIdBytes).ToArray();

        // Extract the 32-byte public key (after key ID)
        var publicKey = decoded.AsSpan(AlgorithmIdBytes + KeyIdBytes, PublicKeyBytes).ToArray();

        return (isSlhDsa, publicKey, keyId);
    }

    /// <summary>
    /// Parse the contents of a .minisig (Ed25519) file.
    /// <para>
    /// Format:
    /// <code>
    /// untrusted comment: &lt;comment&gt;
    /// &lt;base64-encoded signature&gt;
    /// trusted comment: &lt;comment&gt;
    /// &lt;base64-encoded global signature&gt;
    /// </code>
    /// </para>
    /// </summary>
    private static ParsedSignature ParseSignature(string signatureString)
    {
        var lines = SplitLines(signatureString, 4);

        byte[] decoded;
        byte[] globalSignature;
        try
        {
            decoded = DecodeBase64(lines[1]);
            globalSignature = DecodeBase64(lines[3]);
        }
        catch (FormatException ex)
        {
            throw new CryptographicException("Invalid base64 encoding in signature", ex);
        }

        var expectedLength = AlgorithmIdBytes + KeyIdBytes + Ed25519SignatureBytes;
        if (decoded.Length != expectedLength)
        {
            throw new CryptographicException(
                $"Invalid signature length: expected {expectedLength}, got {decoded.Length}");
        }
        if (globalSignature.Length != Ed25519SignatureBytes)
        {
            throw new CryptographicException(
                $"Invalid global signature length: expected {Ed25519SignatureBytes}, got {globalSignature.Length}");
        }

        var algorithmId = decoded.AsSpan(0, AlgorithmIdBytes);
        if (algorithmId.SequenceEqual(LegacyAlgorithmId))
        {
            throw new CryptographicException("Legacy minisign signatures are not supported");
        }
        if (!algorithmId.SequenceEqual(SignatureAlgorithmId))
        {
            throw new CryptographicException(
                $"Invalid algorithm ID in signature: expected Ed25519, got {Convert.ToHexString(algorithmId)}");
        }

        return new ParsedSignature(
            KeyId: decoded[AlgorithmIdBytes..(AlgorithmIdBytes + KeyIdBytes)],
            Signature: decoded[(AlgorithmIdBytes + KeyIdBytes)..],
            TrustedComment: lines[2][TrustedCommentPrefix.Length..],
            GlobalSignature: globalSignature);
    }

    /// <summary>
    /// Parse the contents of a .minisig2 (SLH-DSA) file.
    /// <para>
    /// Format:
    /// <code>
    /// untrusted comment: &lt;comment&gt;
    /// &lt;base64-encoded signature&gt;
    /// trusted comment: &lt;comment&gt;
    /// </code>
    /// </para>
    /// </summary>
    private static ParsedSignature ParseSlhDsaSignature(string signatureString)
    {
        var lines = SplitLines(signatureString, 3);

        byte[] decoded;
        try
        {
            decoded = DecodeBase64(lines[1]);
        }
        catch (FormatException ex)
        {
            throw new CryptographicException("Invalid base64 encoding in signature", ex);
        }

        var expectedLength = AlgorithmIdBytes + KeyIdBytes + SlhDsaSignatureBytes;
        if (decoded.Length != expectedLength)
        {
            throw new CryptographicException(
                $"Invalid signature length: expected {expectedLength}, got {decoded.Length}");
        }

        var algorithmId = decoded.AsSpan(0, AlgorithmIdBytes);
        if (!algorithmId.SequenceEqual(SlhDsaAlgorithmId))
        {
            throw new CryptographicException(
                $"Invalid algorithm ID in signature: expected SLH-DSA, got {Convert.ToHexString(algorithmId)}");
        }

        return new ParsedSignature(
            KeyId: decoded[AlgorithmIdBytes..(AlgorithmIdBytes + KeyIdBytes)],
            Signature: decoded[(AlgorithmIdBytes + KeyIdBytes)..],
            TrustedComment: lines[2][TrustedCommentPrefix.Length..],
            GlobalSignature: []);
    }

    /// <summary>
    /// Split a signature file into exactly <paramref name="count"/> lines, and check its comment
    /// lines (the first and third).
    /// </summary>
    private static string[] SplitLines(string signatureString, int count)
    {
        var text = signatureString.Replace("\r\n", "\n", StringComparison.Ordinal);
        if (text.EndsWith('\n'))
        {
            text = text[..^1];
        }

        var lines = text.Split('\n');
        if (lines.Length != count)
        {
            throw new CryptographicException($"Invalid signature format: expected {count} lines");
        }
        if (!lines[0].StartsWith(UntrustedCommentPrefix, StringComparison.Ordinal)
            || !lines[2].StartsWith(TrustedCommentPrefix, StringComparison.Ordinal))
        {
            throw new CryptographicException("Invalid signature format: missing comment");
        }
        if (HasControlCharacter(lines[0]) || HasControlCharacter(lines[2]))
        {
            throw new CryptographicException("Invalid signature format: control character in comment");
        }
        return lines;
    }

    /// <summary>
    /// Check for ASCII control characters other than tab.
    /// </summary>
    private static bool HasControlCharacter(string text) =>
        text.Any(c => (c < ' ' && c != '\t') || c == '\x7f');

    /// <summary>
    /// Decode standard base64, accepting only the canonical encoding.
    /// </summary>
    private static byte[] DecodeBase64(string encoded)
    {
        var decoded = Convert.FromBase64String(encoded);
        if (Convert.ToBase64String(decoded) != encoded)
        {
            throw new FormatException("Base64 encoding is not canonical");
        }
        return decoded;
    }

    /// <summary>
    /// Verify a minisign signature against data, including its trusted comment.
    /// </summary>
    /// <param name="data">The data that was signed.</param>
    /// <param name="signatureString">The contents of a .minisig file (Ed25519 key) or .minisig2 file (SLH-DSA key).</param>
    /// <returns>True if the signature is valid, false otherwise.</returns>
    /// <exception cref="CryptographicException">
    /// If the signature is malformed or has an unsupported type, such as legacy (not prehashed) signatures,
    /// or a signature of the other algorithm.
    /// </exception>
    public bool Verify(byte[] data, string signatureString)
    {
        return Verify((ReadOnlySpan<byte>)data, signatureString);
    }

    /// <inheritdoc cref="Verify(byte[], string)"/>
    public bool Verify(ReadOnlySpan<byte> data, string signatureString)
    {
        if (_slhDsaKey != null)
        {
            return VerifySlhDsa(_slhDsaKey, data, signatureString);
        }

        var sig = ParseSignature(signatureString);

        if (!sig.KeyId.AsSpan().SequenceEqual(_keyId))
        {
            return false;
        }

        var hash = NSec.Cryptography.HashAlgorithm.Blake2b_512.Hash(data);
        // The global signature covers the signature and the trusted comment
        byte[] signedComment = [.. sig.Signature, .. Encoding.UTF8.GetBytes(sig.TrustedComment)];

        return SignatureAlgorithm.Ed25519.Verify(_ed25519Key!, hash, sig.Signature)
            && SignatureAlgorithm.Ed25519.Verify(_ed25519Key!, signedComment, sig.GlobalSignature);
    }

    private bool VerifySlhDsa(SlhDsaPublicKeyParameters key, ReadOnlySpan<byte> data, string signatureString)
    {
        var sig = ParseSlhDsaSignature(signatureString);

        if (!sig.KeyId.AsSpan().SequenceEqual(_keyId))
        {
            return false;
        }

        byte[] message = [.. SHA256.HashData(data), .. Encoding.UTF8.GetBytes(sig.TrustedComment)];

        var verifier = new SlhDsaSigner(SlhDsaParameters.slh_dsa_sha2_128s, deterministic: false);
        verifier.Init(false, new ParametersWithContext(key, SlhDsaContext));
        verifier.BlockUpdate(message);
        return verifier.VerifySignature(sig.Signature);
    }

    private sealed record ParsedSignature(
        byte[] KeyId, byte[] Signature, string TrustedComment, byte[] GlobalSignature);
}
