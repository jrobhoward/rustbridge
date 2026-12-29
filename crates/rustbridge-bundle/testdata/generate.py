"""Writes the test data shared by every loader:

- minisign_vectors.json: Ed25519 (.minisig) signature test cases
- minisign2_vectors.json: SLH-DSA (.minisig2) signature test cases
- signed.rbp: a bundle signed with both algorithms, with a file, a platform and manifest
  fields from a future version
- signed-slh-dsa.rbp: the same bundle signed only with SLH-DSA
- signed-swapped.rbp: signed.rbp with another plugin name in its manifest, which makes the
  signatures wrong. The files have the same size and checksums (CRC-32), so that a test can
  overwrite one with the other while a loader has it open

Run with PyNaCl and PyCryptodome 4.8 or later installed: python generate.py
The keys are derived from fixed strings and SLH-DSA signs deterministically, so the output
only changes when the cases do.
"""

import hashlib
import json
import zipfile
import zlib
from base64 import b64encode
from pathlib import Path

from Crypto.Hash import SHA256
from Crypto.PublicKey import SLHDSA
from Crypto.Signature import slhdsa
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


def seeded(label):
    """A deterministic stand-in for a random number generator."""
    stream = b""
    counter = 0

    def read(n):
        nonlocal stream, counter
        while len(stream) < n:
            stream += hashlib.sha256(label + counter.to_bytes(4, "big")).digest()
            counter += 1
        out, stream = stream[:n], stream[n:]
        return out

    return read


SLH_DSA_KEY = SLHDSA.generate(param_set=SLHDSA.SLH_DSA_SHA2_128s, randfunc=seeded(b"rustbridge test SLH-DSA key"))
OTHER_SLH_DSA_KEY = SLHDSA.generate(
    param_set=SLHDSA.SLH_DSA_SHA2_128s, randfunc=seeded(b"another rustbridge test SLH-DSA key")
)


def slh_dsa_public_key(algorithm=b"SL", key=SLH_DSA_KEY):
    return b64(algorithm + KEY_ID + key.pk)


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
    message = data.encode() if isinstance(data, str) else data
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


def sign2(
    data=DATA,
    key=SLH_DSA_KEY,
    key_id=KEY_ID,
    algorithm=b"SL",
    untrusted="untrusted comment: test signature",
    trusted="trusted comment: timestamp:1700000000\tfile:test",
    context=b"minisign",
    message=lambda data, comment: hashlib.sha256(data).digest() + comment,
    change=lambda signature: signature,
):
    """A Minisign 2 signature: SLH-DSA-SHA2-128s over SHA-256(data) || trusted comment."""
    data = data.encode() if isinstance(data, str) else data
    comment = trusted.removeprefix("trusted comment: ").encode()
    signature = slhdsa.new(key, context=context, deterministic=True).sign(message(data, comment))
    lines = [untrusted, b64(algorithm + key_id + change(signature)), trusted]
    return "\n".join(lines) + "\n"


def edit_line2(number, edit):
    lines = VALID2.split("\n")
    lines[number - 1] = edit(lines[number - 1])
    return "\n".join(lines)


def flip(index):
    return lambda s: s[:index] + bytes([s[index] ^ 1]) + s[index + 1 :]


VALID2 = sign2()
LINES2 = VALID2.splitlines()


def case2(name, signature=VALID2, valid=False, data=DATA, key=None):
    return case(name, signature, valid, data, slh_dsa_public_key() if key is None else key)


CASES2 = [
    case2("valid", valid=True),
    case2("valid, empty data", sign2(data=""), valid=True, data=""),
    case2("valid, no final newline", VALID2.rstrip("\n"), valid=True),
    case2("valid, CRLF line endings", VALID2.replace("\n", "\r\n"), valid=True),
    case2("valid, non-ASCII comments", sign2(untrusted="untrusted comment: é", trusted="trusted comment: 日本"), valid=True),
    case2("valid, empty trusted comment", sign2(trusted="trusted comment: "), valid=True),
    case2("valid, whitespace around public key", valid=True, key=f" {slh_dsa_public_key()}\n"),
    # Wrong data or key
    case2("changed data", data="Hello, rustbridge?"),
    case2("signed by another key with the same key ID", sign2(key=OTHER_SLH_DSA_KEY)),
    case2("wrong key ID", sign2(key_id=b"otherkey")),
    # Algorithms: the key and the signature must agree
    case2("Ed25519 signature, SLH-DSA key", VALID),
    case2("SLH-DSA signature, Ed25519 key", key=public_key()),
    case2("SLH-DSA signature labelled as Ed25519", sign2(algorithm=b"ED")),
    case2("unknown signature algorithm", sign2(algorithm=b"XX")),
    # What is signed
    case2("no context", sign2(context=b"")),
    case2("other context", sign2(context=b"minisign2")),
    case2("data signed without hashing", sign2(message=lambda data, comment: data + comment)),
    case2("BLAKE2b instead of SHA-256", sign2(message=lambda data, comment: hashlib.blake2b(data).digest() + comment)),
    case2("trusted comment not signed", sign2(message=lambda data, comment: hashlib.sha256(data).digest())),
    case2("HashSLH-DSA instead of pure SLH-DSA", sign2(message=lambda data, comment: SHA256.new(data + comment))),
    # Signature values
    case2("changed signature randomness", sign2(change=flip(0))),
    case2("changed FORS signature", sign2(change=flip(1000))),
    case2("changed hypertree signature", sign2(change=flip(7855))),
    # Comments
    case2("changed trusted comment", VALID2.replace("file:test", "file:evil")),
    case2("control character in trusted comment", sign2(trusted="trusted comment: a\x1b[2Kb")),
    case2("control character in untrusted comment", sign2(untrusted="untrusted comment: a\x1b[2Kb")),
    case2("delete character in trusted comment", sign2(trusted="trusted comment: a\x7fb")),
    case2("bare carriage return in trusted comment", sign2(trusted="trusted comment: a\rb")),
    case2("bare carriage return in untrusted comment", sign2(untrusted="untrusted comment: a\rb")),
    case2("no untrusted comment prefix", sign2(untrusted="test signature")),
    case2("no trusted comment prefix", sign2(trusted="timestamp:1700000000")),
    # Lines
    case2("empty signature", ""),
    case2("no trusted comment", "\n".join(LINES2[:2])),
    case2("global signature line", VALID2 + LINES[3] + "\n"),
    case2("extra line", VALID2 + "extra\n"),
    case2("extra blank line", VALID2 + "\n"),
    case2("blank first line", "\n" + VALID2),
    case2("bare carriage return at the end", VALID2.rstrip("\n") + "\r"),
    # Base64 (7866 bytes encode without padding)
    case2("space after signature", edit_line2(2, lambda line: line + " ")),
    case2("invalid character in signature", edit_line2(2, lambda line: line[:20] + "!" + line[20:])),
    case2("padding after signature", edit_line2(2, lambda line: line + "=")),
    case2("short signature", sign2(change=lambda s: s[:-3])),
    case2("long signature", sign2(change=lambda s: s + b"\0\0\0")),
    # Public keys
    case2("short public key", key=slh_dsa_public_key()[:52]),
    case2("signature algorithm in public key", key=slh_dsa_public_key(b"ED")),
    case2("SLH-DSA key labelled as Ed25519", key=slh_dsa_public_key(b"Ed")),
]

output = Path(__file__).with_name("minisign2_vectors.json")
output.write_text(json.dumps(CASES2, indent=2) + "\n", encoding="utf-8", newline="\n")


def write_signed_bundle(path, ed25519=True):
    """All platforms share one fake library, so the bundle can be extracted anywhere."""
    library = b"not a real library"
    info = {
        "library": "lib/libtest.so",
        "checksum": "sha256:" + hashlib.sha256(library).hexdigest(),
        "future_variant_field": True,
    }
    platforms = [
        f"{system}-{arch}" for system in ("linux", "darwin", "windows") for arch in ("x86_64", "aarch64")
    ] + ["freebsd-x86_64", "future-cpu"]
    manifest = {
        "bundle_version": "1.0",
        "plugin": {"name": "signed-test", "version": "1.0.0", "future_plugin_field": 1},
        "platforms": {
            platform: {"variants": {"release": info}, "future_platform_field": []} for platform in platforms
        },
        "public_key": public_key(),
        "slh_dsa_public_key": slh_dsa_public_key(),
        # Makes the manifest larger than the 4 KB that .NET buffers when reading a file. With a
        # smaller one, a loader that reads it twice gets the same contents both times.
        "future_field": {"a": "x" * 4096},
    }
    if not ed25519:
        del manifest["public_key"]
    manifest = json.dumps(manifest, indent=2).encode()
    files = {
        "manifest.json": manifest,
        "manifest.json.minisig": sign(manifest),
        "manifest.json.minisig2": sign2(manifest),
        "manifest.json.minisig3": "a signature in a future format",
        "lib/libtest.so": library,
        "lib/libtest.so.minisig": sign(library),
        "lib/libtest.so.minisig2": sign2(library),
    }
    if not ed25519:
        del files["manifest.json.minisig"], files["lib/libtest.so.minisig"]
    with zipfile.ZipFile(path, "w") as bundle:
        for name, contents in files.items():
            bundle.writestr(zipfile.ZipInfo(name), contents)


write_signed_bundle(Path(__file__).with_name("signed.rbp"))
write_signed_bundle(Path(__file__).with_name("signed-slh-dsa.rbp"), ed25519=False)


def with_crc(data, crc):
    """Change spaces in data to tabs so that its CRC-32 is crc.

    Changing a byte changes the same bits of the CRC whatever the other bytes are, so this
    looks for a set of spaces whose changes add up (XOR) to the wanted one.
    """
    wanted = zlib.crc32(data) ^ crc
    basis = {}  # Highest bit of a change -> the change, and the spaces that make it
    for position in (i for i, byte in enumerate(data) if byte == ord(" ")):
        changed = data[:position] + b"\t" + data[position + 1 :]
        change, positions = zlib.crc32(data) ^ zlib.crc32(changed), {position}
        while change and change.bit_length() in basis:
            other_change, other_positions = basis[change.bit_length()]
            change, positions = change ^ other_change, positions ^ other_positions
        if change:
            basis[change.bit_length()] = change, positions
    tabs = set()
    while wanted:
        change, positions = basis[wanted.bit_length()]
        wanted, tabs = wanted ^ change, tabs ^ positions
    return bytes(ord("\t") if i in tabs else byte for i, byte in enumerate(data))


def write_swapped_bundle(path, signed_path):
    with zipfile.ZipFile(signed_path) as signed, zipfile.ZipFile(path, "w") as bundle:
        for info in signed.infolist():
            contents = signed.read(info)
            if info.filename == "manifest.json":
                contents = contents.replace(b'"signed-test"', b'"other-name!"')
                contents = with_crc(contents, info.CRC)
            bundle.writestr(zipfile.ZipInfo(info.filename), contents)


write_swapped_bundle(Path(__file__).with_name("signed-swapped.rbp"), Path(__file__).with_name("signed.rbp"))
