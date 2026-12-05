using System.Security.Cryptography;
using System.Text;
using NSec.Cryptography;

namespace RustBridge;

/// <summary>
/// Minisign signature verification using Ed25519.
/// <para>
/// This class parses and verifies minisign signatures.
/// Minisign uses Ed25519 signatures with a specific file format.
/// </para>
/// <para>
/// <b>Minisign Format:</b>
/// <list type="bullet">
/// <item>Public key: Base64-encoded 42 bytes (2-byte algorithm ID "Ed" + 8-byte key ID + 32-byte key)</item>
/// <item>Signature: Base64-encoded 74 bytes (2-byte algorithm ID "ED" + 8-byte key ID + 64-byte signature)</item>
/// </list>
/// </para>
/// </summary>
/// <seealso href="https://jedisct1.github.io/minisign/">Minisign</seealso>
public class MinisignVerifier
{
    private const int Ed25519PublicKeyBytes = 32;
    private const int Ed25519SignatureBytes = 64;
    private const int KeyIdBytes = 8;
    private const int AlgorithmIdBytes = 2;

    private const string UntrustedCommentPrefix = "untrusted comment: ";
    private const string TrustedCommentPrefix = "trusted comment: ";

    private static ReadOnlySpan<byte> PublicKeyAlgorithmId => "Ed"u8;
    private static ReadOnlySpan<byte> SignatureAlgorithmId => "ED"u8; // prehashed with BLAKE2b
    private static ReadOnlySpan<byte> LegacyAlgorithmId => "Ed"u8; // not prehashed

    private readonly PublicKey _publicKey;
    private readonly byte[] _keyId;

    /// <summary>
    /// Create a verifier from a minisign public key string.
    /// </summary>
    /// <param name="publicKeyBase64">Minisign public key in base64 format (e.g., "RWS...").</param>
    /// <exception cref="ArgumentNullException">If publicKeyBase64 is null.</exception>
    /// <exception cref="ArgumentException">If the key format is invalid.</exception>
    public MinisignVerifier(string publicKeyBase64)
    {
        ArgumentNullException.ThrowIfNull(publicKeyBase64);
        if (string.IsNullOrWhiteSpace(publicKeyBase64))
        {
            throw new ArgumentException("Public key cannot be empty or whitespace", nameof(publicKeyBase64));
        }

        var (publicKeyBytes, keyId) = ParsePublicKey(publicKeyBase64);
        _keyId = keyId;

        // Create NSec public key from raw bytes
        if (!PublicKey.TryImport(SignatureAlgorithm.Ed25519, publicKeyBytes, KeyBlobFormat.RawPublicKey, out var key) || key == null)
        {
            throw new ArgumentException("Failed to import Ed25519 public key");
        }
        _publicKey = key;
    }

    /// <summary>
    /// Parse a minisign public key from base64 format.
    /// Format: 2 bytes algorithm ID + 8 bytes key ID + 32 bytes public key
    /// </summary>
    private static (byte[] publicKey, byte[] keyId) ParsePublicKey(string publicKeyBase64)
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

        var expectedLength = AlgorithmIdBytes + KeyIdBytes + Ed25519PublicKeyBytes;
        if (decoded.Length != expectedLength)
        {
            throw new ArgumentException(
                $"Invalid public key length: expected {expectedLength}, got {decoded.Length}");
        }

        // Verify algorithm ID
        var algorithmId = decoded.AsSpan(0, AlgorithmIdBytes);
        if (!algorithmId.SequenceEqual(PublicKeyAlgorithmId))
        {
            throw new ArgumentException(
                $"Invalid algorithm ID: expected Ed25519, got {Convert.ToHexString(algorithmId)}");
        }

        // Extract the 8-byte key ID (right after algorithm ID)
        var keyId = decoded.AsSpan(AlgorithmIdBytes, KeyIdBytes).ToArray();

        // Extract the 32-byte Ed25519 public key (after key ID)
        var publicKey = decoded.AsSpan(AlgorithmIdBytes + KeyIdBytes, Ed25519PublicKeyBytes).ToArray();

        return (publicKey, keyId);
    }

    /// <summary>
    /// Parse the contents of a .minisig file.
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
        var text = signatureString.Replace("\r\n", "\n", StringComparison.Ordinal);
        if (text.EndsWith('\n'))
        {
            text = text[..^1];
        }

        var lines = text.Split('\n');
        if (lines.Length != 4)
        {
            throw new CryptographicException("Invalid signature format: expected 4 lines");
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
    /// <param name="signatureString">The contents of a .minisig file.</param>
    /// <returns>True if the signature is valid, false otherwise.</returns>
    /// <exception cref="CryptographicException">
    /// If the signature is malformed or has an unsupported type, such as legacy (not prehashed) signatures.
    /// </exception>
    public bool Verify(byte[] data, string signatureString)
    {
        return Verify((ReadOnlySpan<byte>)data, signatureString);
    }

    /// <inheritdoc cref="Verify(byte[], string)"/>
    public bool Verify(ReadOnlySpan<byte> data, string signatureString)
    {
        var sig = ParseSignature(signatureString);

        if (!sig.KeyId.AsSpan().SequenceEqual(_keyId))
        {
            return false;
        }

        var hash = NSec.Cryptography.HashAlgorithm.Blake2b_512.Hash(data);
        // The global signature covers the signature and the trusted comment
        byte[] signedComment = [.. sig.Signature, .. Encoding.UTF8.GetBytes(sig.TrustedComment)];

        return SignatureAlgorithm.Ed25519.Verify(_publicKey, hash, sig.Signature)
            && SignatureAlgorithm.Ed25519.Verify(_publicKey, signedComment, sig.GlobalSignature);
    }

    private sealed record ParsedSignature(
        byte[] KeyId, byte[] Signature, string TrustedComment, byte[] GlobalSignature);
}
