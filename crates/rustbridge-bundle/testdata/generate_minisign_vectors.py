"""Writes minisign_vectors.json, the signature test cases shared by every loader.

Run with PyNaCl installed: python generate_minisign_vectors.py
The keys are derived from fixed strings, so the output only changes when the cases do.
"""

import hashlib
import json
from base64 import b64encode
from pathlib import Path

from nacl.signing import SigningKey

ED25519_ORDER = 2**252 + 27742317777372353535851937790883648493
DATA = "Hello, rustbridge!"
KEY_ID = b"rbtestID"
KEY = SigningKey(hashlib.sha256(b"rustbridge test key").digest())
OTHER_KEY = SigningKey(hashlib.sha256(b"another rustbridge test key").digest())


def b64(data):
    return b64encode(data).decode()


def public_key(algorithm=b"Ed", key=KEY):
    return b64(algorithm + KEY_ID + bytes(key.verify_key))


def add_order(signature):
    """Add the group order to S: the same signature to a verifier that does not check its range."""
    s = int.from_bytes(signature[32:], "little") + ED25519_ORDER
    return signature[:32] + s.to_bytes(32, "little")


def sign(
    data=DATA,
    key=KEY,
    key_id=KEY_ID,
    algorithm=b"ED",
    prehash=True,
    untrusted="untrusted comment: test signature",
    trusted="trusted comment: timestamp:1700000000\tfile:test",
    change=lambda signature: signature,
    change_global=lambda signature: signature,
):
    message = data.encode()
    if prehash:
        message = hashlib.blake2b(message).digest()
    signature = change(key.sign(message).signature)
    comment = trusted.removeprefix("trusted comment: ").encode()
    global_signature = change_global(key.sign(signature + comment).signature)
    lines = [untrusted, b64(algorithm + key_id + signature), trusted, b64(global_signature)]
    return "\n".join(lines) + "\n"


def edit_line(number, edit):
    lines = sign().split("\n")
    lines[number - 1] = edit(lines[number - 1])
    return "\n".join(lines)


VALID = sign()
LINES = VALID.splitlines()


def case(name, signature=VALID, valid=False, data=DATA, key=None):
    return {
        "name": name,
        "public_key": public_key() if key is None else key,
        "data": data,
        "signature": signature,
        "valid": valid,
    }


CASES = [
    case("valid", valid=True),
    case("valid, empty data", sign(data=""), valid=True, data=""),
    case("valid, no final newline", VALID.rstrip("\n"), valid=True),
    case("valid, CRLF line endings", VALID.replace("\n", "\r\n"), valid=True),
    case("valid, non-ASCII comments", sign(untrusted="untrusted comment: é", trusted="trusted comment: 日本"), valid=True),
    case("valid, whitespace around public key", valid=True, key=f" {public_key()}\n"),
    # Wrong data or key
    case("changed data", data="Hello, rustbridge?"),
    case("signed by another key with the same key ID", sign(key=OTHER_KEY)),
    case("wrong key ID", sign(key_id=b"otherkey")),
    # Algorithms
    case("legacy signature", sign(algorithm=b"Ed", prehash=False)),
    case("legacy signature labelled as prehashed", sign(prehash=False)),
    case("prehashed signature labelled as legacy", sign(algorithm=b"Ed")),
    case("unknown signature algorithm", sign(algorithm=b"XX")),
    # Signature values
    case("S not reduced in signature", sign(change=add_order)),
    case("S not reduced in global signature", sign(change_global=add_order)),
    case("changed signature", sign(change=lambda s: bytes([s[0] ^ 1]) + s[1:])),
    case("changed global signature", sign(change_global=lambda s: bytes([s[0] ^ 1]) + s[1:])),
    # Comments
    case("changed trusted comment", VALID.replace("file:test", "file:evil")),
    case("control character in trusted comment", sign(trusted="trusted comment: a\x1b[2Kb")),
    case("control character in untrusted comment", sign(untrusted="untrusted comment: a\x1b[2Kb")),
    case("delete character in trusted comment", sign(trusted="trusted comment: a\x7fb")),
    case("bare carriage return in trusted comment", sign(trusted="trusted comment: a\rb")),
    case("bare carriage return in untrusted comment", sign(untrusted="untrusted comment: a\rb")),
    case("no untrusted comment prefix", sign(untrusted="test signature")),
    case("no trusted comment prefix", sign(trusted="timestamp:1700000000")),
    # Lines
    case("empty signature", ""),
    case("no trusted comment or global signature", "\n".join(LINES[:2])),
    case("no global signature", "\n".join(LINES[:3])),
    case("extra line", VALID + "extra\n"),
    case("extra blank line", VALID + "\n"),
    case("blank first line", "\n" + VALID),
    case("bare carriage return at the end", VALID.rstrip("\n") + "\r"),
    # Base64
    case("space after signature", edit_line(2, lambda line: line + " ")),
    case("space after global signature", edit_line(4, lambda line: line + " ")),
    case("invalid character in signature", edit_line(2, lambda line: line[:20] + "!" + line[20:])),
    case("no base64 padding", edit_line(2, lambda line: line.rstrip("="))),
    # The last character before the padding carries two unused bits, which must be zero
    case("unused base64 bits set", edit_line(2, lambda line: line[:-2] + chr(ord(line[-2]) + 1) + "=")),
    case("short signature", edit_line(2, lambda line: line[:96])),
    case("short global signature", edit_line(4, lambda line: line[:84])),
    # Public keys
    case("empty public key", key=""),
    case("short public key", key=public_key()[:52]),
    case("unknown public key algorithm", key=public_key(b"XX")),
    case("signature algorithm in public key", key=public_key(b"ED")),
]

output = Path(__file__).with_name("minisign_vectors.json")
output.write_text(json.dumps(CASES, indent=2) + "\n", encoding="utf-8", newline="\n")
