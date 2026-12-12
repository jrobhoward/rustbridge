"""Minisign signature verification using Ed25519."""

from __future__ import annotations

import base64
import hashlib
from typing import NamedTuple

from nacl.signing import VerifyKey
from nacl.exceptions import BadSignatureError


# Minisign format constants
_ED25519_PUBLIC_KEY_BYTES = 32
_ED25519_SIGNATURE_BYTES = 64
_KEY_ID_BYTES = 8
_ALGORITHM_ID_BYTES = 2

# Algorithm IDs
_PUBLIC_KEY_ALGORITHM_ID = b"Ed"
_SIGNATURE_ALGORITHM_ID = b"ED"  # prehashed with BLAKE2b
_LEGACY_ALGORITHM_ID = b"Ed"  # not prehashed

_UNTRUSTED_COMMENT_PREFIX = "untrusted comment: "
_TRUSTED_COMMENT_PREFIX = "trusted comment: "


class _Signature(NamedTuple):
    key_id: bytes
    signature: bytes
    trusted_comment: str
    global_signature: bytes


def _decode_base64(encoded: str) -> bytes:
    """Decode standard base64, accepting only the canonical encoding."""
    decoded = base64.b64decode(encoded, validate=True)
    if base64.b64encode(decoded).decode() != encoded:
        raise ValueError("not canonical")
    return decoded


def _has_control_character(text: str) -> bool:
    """Check for ASCII control characters other than tab."""
    return any((c < " " and c != "\t") or c == "\x7f" for c in text)


class MinisignVerifier:
    """
    Minisign signature verification using Ed25519.

    This class parses and verifies minisign signatures.
    Minisign uses Ed25519 signatures with a specific file format.

    Minisign Format:
    - Public key: Base64-encoded 42 bytes (2-byte algorithm ID "Ed" + 8-byte key ID + 32-byte key)
    - Signature: Base64-encoded 74 bytes (2-byte algorithm ID "ED" + 8-byte key ID + 64-byte signature)

    Example:
        verifier = MinisignVerifier("RWS...")
        if verifier.verify(data, signature_content):
            print("Signature valid")
    """

    def __init__(self, public_key_base64: str) -> None:
        """
        Create a verifier from a minisign public key string.

        Args:
            public_key_base64: Minisign public key in base64 format (e.g., "RWS...").

        Raises:
            ValueError: If the key format is invalid.
        """
        public_key_bytes, key_id = self._parse_public_key(public_key_base64)
        self._key_id = key_id
        self._verify_key = VerifyKey(public_key_bytes)

    @staticmethod
    def _parse_public_key(public_key_base64: str) -> tuple[bytes, bytes]:
        """
        Parse a minisign public key from base64 format.

        Format: 2 bytes algorithm ID + 8 bytes key ID + 32 bytes public key

        Returns:
            Tuple of (public_key_bytes, key_id).

        Raises:
            ValueError: If the key format is invalid.
        """
        try:
            decoded = _decode_base64(public_key_base64.strip())
        except Exception as e:
            raise ValueError(f"Invalid base64 encoding in public key: {e}") from e

        expected_length = _ALGORITHM_ID_BYTES + _KEY_ID_BYTES + _ED25519_PUBLIC_KEY_BYTES
        if len(decoded) != expected_length:
            raise ValueError(
                f"Invalid public key length: expected {expected_length}, got {len(decoded)}"
            )

        # Verify algorithm ID
        algorithm_id = decoded[:_ALGORITHM_ID_BYTES]
        if algorithm_id != _PUBLIC_KEY_ALGORITHM_ID:
            raise ValueError(
                f"Invalid algorithm ID: expected Ed25519, got {algorithm_id.hex()}"
            )

        # Extract the 8-byte key ID (right after algorithm ID)
        key_id = decoded[_ALGORITHM_ID_BYTES : _ALGORITHM_ID_BYTES + _KEY_ID_BYTES]

        # Extract the 32-byte Ed25519 public key (after key ID)
        public_key = decoded[_ALGORITHM_ID_BYTES + _KEY_ID_BYTES :]

        return public_key, key_id

    @staticmethod
    def _parse_signature(signature_string: str) -> _Signature:
        """
        Parse the contents of a .minisig file.

        Format:
            untrusted comment: <comment>
            <base64-encoded signature>
            trusted comment: <comment>
            <base64-encoded global signature>

        Raises:
            ValueError: If signature parsing fails.
        """
        text = signature_string.replace("\r\n", "\n").removesuffix("\n")
        lines = text.split("\n")
        if len(lines) != 4:
            raise ValueError("Invalid signature format: expected 4 lines")
        untrusted_comment, signature_base64, trusted_comment, global_signature_base64 = lines

        if not untrusted_comment.startswith(
            _UNTRUSTED_COMMENT_PREFIX
        ) or not trusted_comment.startswith(_TRUSTED_COMMENT_PREFIX):
            raise ValueError("Invalid signature format: missing comment")
        if _has_control_character(untrusted_comment + trusted_comment):
            raise ValueError("Invalid signature format: control character in comment")

        try:
            decoded = _decode_base64(signature_base64)
            global_signature = _decode_base64(global_signature_base64)
        except ValueError as e:
            raise ValueError(f"Invalid base64 encoding in signature: {e}") from e

        expected_length = _ALGORITHM_ID_BYTES + _KEY_ID_BYTES + _ED25519_SIGNATURE_BYTES
        if len(decoded) != expected_length:
            raise ValueError(
                f"Invalid signature length: expected {expected_length}, got {len(decoded)}"
            )
        if len(global_signature) != _ED25519_SIGNATURE_BYTES:
            raise ValueError(
                f"Invalid global signature length: expected {_ED25519_SIGNATURE_BYTES}, "
                f"got {len(global_signature)}"
            )

        algorithm_id = decoded[:_ALGORITHM_ID_BYTES]
        if algorithm_id == _LEGACY_ALGORITHM_ID:
            raise ValueError("Legacy minisign signatures are not supported")
        if algorithm_id != _SIGNATURE_ALGORITHM_ID:
            raise ValueError(
                f"Invalid algorithm ID in signature: expected Ed25519, got {algorithm_id.hex()}"
            )

        return _Signature(
            key_id=decoded[_ALGORITHM_ID_BYTES : _ALGORITHM_ID_BYTES + _KEY_ID_BYTES],
            signature=decoded[_ALGORITHM_ID_BYTES + _KEY_ID_BYTES :],
            trusted_comment=trusted_comment.removeprefix(_TRUSTED_COMMENT_PREFIX),
            global_signature=global_signature,
        )

    def verify(self, data: bytes, signature_string: str) -> bool:
        """
        Verify a minisign signature against data, including its trusted comment.

        Args:
            data: The data that was signed.
            signature_string: The contents of a .minisig file.

        Returns:
            True if the signature is valid, False otherwise.

        Raises:
            ValueError: If the signature is malformed or has an unsupported type,
                such as legacy (not prehashed) signatures.
        """
        sig = self._parse_signature(signature_string)

        if sig.key_id != self._key_id:
            return False

        data_hash = hashlib.blake2b(data, digest_size=64).digest()
        # The global signature covers the signature and the trusted comment
        signed_comment = sig.signature + sig.trusted_comment.encode("utf-8")
        try:
            self._verify_key.verify(data_hash, sig.signature)
            self._verify_key.verify(signed_comment, sig.global_signature)
            return True
        except BadSignatureError:
            return False
