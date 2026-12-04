package io.github.jrobhoward.rustbridge;

import org.bouncycastle.crypto.digests.Blake2bDigest;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.InvalidKeyException;
import java.security.KeyFactory;
import java.security.NoSuchAlgorithmException;
import java.security.PublicKey;
import java.security.Signature;
import java.security.SignatureException;
import java.security.spec.X509EncodedKeySpec;
import java.util.Arrays;
import java.util.Base64;
import java.util.HexFormat;

/**
 * Minisign signature verification using Ed25519.
 *
 * <p>This class parses and verifies minisign signatures.
 * Minisign uses Ed25519 signatures with a specific file format.
 *
 * <h2>Minisign Format</h2>
 * <ul>
 *   <li>Public key: Base64-encoded 42 bytes (2-byte algorithm ID + 8-byte key ID + 32-byte key)</li>
 *   <li>Signature: Base64-encoded 74 bytes (2-byte algorithm ID + 8-byte key ID + 64-byte signature)</li>
 * </ul>
 *
 * @see <a href="https://jedisct1.github.io/minisign/">Minisign</a>
 */
public class MinisignVerifier {
    private static final int ED25519_PUBLIC_KEY_BYTES = 32;
    private static final int ED25519_SIGNATURE_BYTES = 64;
    private static final int KEY_ID_BYTES = 8;
    private static final int ALGORITHM_ID_BYTES = 2;

    private static final byte[] PUBLIC_KEY_ALGORITHM_ID = {'E', 'd'};
    private static final byte[] SIGNATURE_ALGORITHM_ID = {'E', 'D'}; // prehashed with BLAKE2b
    private static final byte[] LEGACY_ALGORITHM_ID = {'E', 'd'}; // not prehashed

    private static final String UNTRUSTED_COMMENT_PREFIX = "untrusted comment: ";
    private static final String TRUSTED_COMMENT_PREFIX = "trusted comment: ";

    // What comes before the 32 key bytes in an X.509-encoded Ed25519 public key
    private static final byte[] X509_PREFIX = HexFormat.of().parseHex("302a300506032b6570032100");

    private final PublicKey publicKey;
    private final byte[] keyId;

    /**
     * Create a verifier from a minisign public key string.
     *
     * @param publicKeyBase64 Minisign public key in base64 format (e.g., "RWS...")
     * @throws InvalidKeyException if the key format is invalid
     */
    public MinisignVerifier(String publicKeyBase64) throws InvalidKeyException {
        byte[] decoded;
        try {
            decoded = decodeBase64(publicKeyBase64.trim());
        } catch (IllegalArgumentException e) {
            throw new InvalidKeyException("Invalid base64 encoding in public key", e);
        }

        int keyOffset = ALGORITHM_ID_BYTES + KEY_ID_BYTES;
        int expectedLength = keyOffset + ED25519_PUBLIC_KEY_BYTES;
        if (decoded.length != expectedLength) {
            throw new InvalidKeyException(
                    "Invalid public key length: expected " + expectedLength + ", got " + decoded.length
            );
        }

        byte[] algorithmId = Arrays.copyOf(decoded, ALGORITHM_ID_BYTES);
        if (!Arrays.equals(algorithmId, PUBLIC_KEY_ALGORITHM_ID)) {
            throw new InvalidKeyException(
                    "Invalid algorithm ID: expected Ed25519, got " + HexFormat.of().formatHex(algorithmId)
            );
        }

        this.keyId = Arrays.copyOfRange(decoded, ALGORITHM_ID_BYTES, keyOffset);
        byte[] keyBytes = Arrays.copyOfRange(decoded, keyOffset, expectedLength);
        try {
            this.publicKey = KeyFactory.getInstance("Ed25519")
                    .generatePublic(new X509EncodedKeySpec(concat(X509_PREFIX, keyBytes)));
        } catch (GeneralSecurityException e) {
            throw new InvalidKeyException("Failed to parse public key", e);
        }
    }

    /**
     * Parse the contents of a .minisig file.
     *
     * <p>Format:
     * <pre>
     * untrusted comment: &lt;comment&gt;
     * &lt;base64-encoded signature&gt;
     * trusted comment: &lt;comment&gt;
     * &lt;base64-encoded global signature&gt;
     * </pre>
     *
     * @throws SignatureException if parsing fails
     */
    private static ParsedSignature parseSignature(String signatureString) throws SignatureException {
        String text = signatureString.replace("\r\n", "\n");
        if (text.endsWith("\n")) {
            text = text.substring(0, text.length() - 1);
        }

        String[] lines = text.split("\n", -1);
        if (lines.length != 4) {
            throw new SignatureException("Invalid signature format: expected 4 lines");
        }
        if (!lines[0].startsWith(UNTRUSTED_COMMENT_PREFIX) || !lines[2].startsWith(TRUSTED_COMMENT_PREFIX)) {
            throw new SignatureException("Invalid signature format: missing comment");
        }
        if (hasControlCharacter(lines[0]) || hasControlCharacter(lines[2])) {
            throw new SignatureException("Invalid signature format: control character in comment");
        }

        byte[] decoded;
        byte[] globalSignature;
        try {
            decoded = decodeBase64(lines[1]);
            globalSignature = decodeBase64(lines[3]);
        } catch (IllegalArgumentException e) {
            throw new SignatureException("Invalid base64 encoding in signature", e);
        }

        int signatureOffset = ALGORITHM_ID_BYTES + KEY_ID_BYTES;
        int expectedLength = signatureOffset + ED25519_SIGNATURE_BYTES;
        if (decoded.length != expectedLength) {
            throw new SignatureException(
                    "Invalid signature length: expected " + expectedLength + ", got " + decoded.length
            );
        }
        if (globalSignature.length != ED25519_SIGNATURE_BYTES) {
            throw new SignatureException(
                    "Invalid global signature length: expected " + ED25519_SIGNATURE_BYTES +
                            ", got " + globalSignature.length
            );
        }

        byte[] algorithmId = Arrays.copyOf(decoded, ALGORITHM_ID_BYTES);
        if (Arrays.equals(algorithmId, LEGACY_ALGORITHM_ID)) {
            throw new SignatureException("Legacy minisign signatures are not supported");
        }
        if (!Arrays.equals(algorithmId, SIGNATURE_ALGORITHM_ID)) {
            throw new SignatureException(
                    "Invalid algorithm ID in signature: expected Ed25519, got " +
                            HexFormat.of().formatHex(algorithmId)
            );
        }

        return new ParsedSignature(
                Arrays.copyOfRange(decoded, ALGORITHM_ID_BYTES, signatureOffset),
                Arrays.copyOfRange(decoded, signatureOffset, expectedLength),
                lines[2].substring(TRUSTED_COMMENT_PREFIX.length()),
                globalSignature
        );
    }

    /**
     * Check for ASCII control characters other than tab.
     */
    private static boolean hasControlCharacter(String text) {
        return text.chars().anyMatch(c -> (c < ' ' && c != '\t') || c == 0x7f);
    }

    /**
     * Decode standard base64, accepting only the canonical encoding.
     */
    private static byte[] decodeBase64(String encoded) {
        byte[] decoded = Base64.getDecoder().decode(encoded);
        if (!Base64.getEncoder().encodeToString(decoded).equals(encoded)) {
            throw new IllegalArgumentException("Base64 encoding is not canonical");
        }
        return decoded;
    }

    private static byte[] concat(byte[] first, byte[] second) {
        byte[] result = Arrays.copyOf(first, first.length + second.length);
        System.arraycopy(second, 0, result, first.length, second.length);
        return result;
    }

    /**
     * Verify a minisign signature against data, including its trusted comment.
     *
     * @param data            the data that was signed
     * @param signatureString the contents of a .minisig file
     * @return true if the signature is valid, false otherwise
     * @throws SignatureException if the signature is malformed or has an unsupported type, such as
     *                            legacy (not prehashed) signatures
     */
    public boolean verify(byte[] data, String signatureString) throws SignatureException {
        ParsedSignature sig = parseSignature(signatureString);

        if (!Arrays.equals(keyId, sig.keyId)) {
            return false;
        }

        Blake2bDigest blake2b = new Blake2bDigest(512);
        blake2b.update(data, 0, data.length);
        byte[] hash = new byte[blake2b.getDigestSize()];
        blake2b.doFinal(hash, 0);

        // The global signature covers the signature and the trusted comment
        byte[] signedComment = concat(sig.signature, sig.trustedComment.getBytes(StandardCharsets.UTF_8));

        return verifyEd25519(hash, sig.signature) && verifyEd25519(signedComment, sig.globalSignature);
    }

    private boolean verifyEd25519(byte[] message, byte[] signature) throws SignatureException {
        Signature verifier;
        try {
            verifier = Signature.getInstance("Ed25519");
            verifier.initVerify(publicKey);
        } catch (NoSuchAlgorithmException | InvalidKeyException e) {
            throw new SignatureException("Ed25519 verification failed", e);
        }
        verifier.update(message);
        try {
            return verifier.verify(signature);
        } catch (SignatureException e) {
            // The JDK throws for values that cannot be part of a valid signature
            return false;
        }
    }

    private record ParsedSignature(byte[] keyId, byte[] signature, String trustedComment, byte[] globalSignature) {
    }
}
