"""Writes the test data shared by every loader:

- minisign_vectors.json: Ed25519 (.minisig) signature test cases
- minisign2_vectors.json: SLH-DSA (.minisig2) signature test cases
- signed.rbp: a bundle signed with both algorithms, with a file, a platform and manifest
  fields from a future version
- signed-slh-dsa.rbp: the same bundle signed only with SLH-DSA
- signed-swapped.rbp: signed.rbp with another plugin name in its manifest, which makes the
  signatures wrong. The files have the same size and checksums (CRC-32), so that a test can
  overwrite one with the other while a loader has it open
- malformed_bundles.json: small bundles, most of them malformed, for checking that a loader
  reports the error it documents. In each case:
  - "bundle" is the file, in hexadecimal
  - "check" says how to verify signatures: "none", "trusted" (with signed.rbp's Ed25519 key)
    or "embedded" (only with the key in the bundle)
  - "uses" is what to do after opening the bundle: extract the "library", read the "schema"
    messages.json, or extract the JNI "bridge". A loader that cannot do that may accept the case
  - "result" is "loads", "fails", or "either" if the loaders' parsers differ

Run with PyNaCl and PyCryptodome 4.8 or later installed: python generate.py
The keys are derived from fixed strings and SLH-DSA signs deterministically, so the output
only changes when the cases do.
"""

import copy
import hashlib
import io
import json
import struct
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
    # A lone surrogate, such as "\udcff", stands for the byte 0xff, which is not valid UTF-8
    comment = trusted.removeprefix("trusted comment: ").encode(errors="surrogateescape")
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


LIBRARY = b"not a real library"
SCHEMA = b"{}"
REMOVED = object()  # Removes a field


def malformed_manifest(changes=(), uses="library"):
    """A valid manifest, with changes: a dict of paths, such as "plugin/name", to values."""
    release = {"library": "lib/libtest.so", "checksum": "sha256:" + hashlib.sha256(LIBRARY).hexdigest()}
    platforms = [
        f"{system}-{arch}" for system in ("linux", "darwin", "windows") for arch in ("x86_64", "aarch64")
    ] + ["freebsd-x86_64"]
    manifest = {
        "bundle_version": "1.0",
        "plugin": {"name": "test", "version": "1.0.0"},
        "platforms": {platform: {"variants": {"release": dict(release)}} for platform in platforms},
        "public_key": public_key(),
    }
    if uses == "schema":
        checksum = "sha256:" + hashlib.sha256(SCHEMA).hexdigest()
        manifest["schemas"] = {"messages.json": {"path": "schema/messages.json", "format": "json-schema", "checksum": checksum}}
    if uses == "bridge":
        manifest["bridges"] = {"jni": copy.deepcopy(manifest["platforms"])}
    for path, value in dict(changes).items():
        *parents, last = path.split("/")
        targets = [manifest]
        for part in parents:  # "*" stands for every platform
            targets = [child for t in targets for child in (t.values() if part == "*" else [t[part]])]
        for target in targets:
            for key in list(target) if last == "*" else [last]:
                if value is REMOVED:
                    del target[key]
                else:
                    target[key] = value
    return json.dumps(manifest, separators=(",", ":")).encode()


VALID_MANIFEST = malformed_manifest()


def malformed_bundle(changes=(), files=(), manifest=None, edit=lambda bundle: bundle, check="none", uses="library"):
    """A bundle with the manifest changed, files added, replaced or removed (None), and its bytes edited."""
    if manifest is None:
        manifest = malformed_manifest(changes, uses)
    contents = {"manifest.json": manifest, "lib/libtest.so": LIBRARY}
    if uses == "schema":
        contents["schema/messages.json"] = SCHEMA
    if check != "none":
        contents["manifest.json.minisig"] = sign(manifest).encode()
        contents["lib/libtest.so.minisig"] = sign(LIBRARY).encode()
    contents.update(files)
    file = io.BytesIO()
    with zipfile.ZipFile(file, "w") as bundle:
        for name, data in contents.items():
            if data is not None:
                bundle.writestr(zipfile.ZipInfo(name), data)
    return edit(file.getvalue())


def edit_headers(name, local=(), central=(), data=None):
    """Change fields of a file's zip headers, given as (offset, format, value), and its data."""

    def edit(bundle):
        bundle = bytearray(bundle)
        with zipfile.ZipFile(io.BytesIO(bundle)) as archive:
            info = archive.getinfo(name)
        start = info.header_offset
        for offset, form, value in local:
            struct.pack_into(form, bundle, start + offset, value)
        if data is not None:
            data_start = start + 30 + len(name)
            size = info.file_size
            bundle[data_start : data_start + size] = data(bundle[data_start : data_start + size])
        entry = bundle.find(b"PK\x01\x02")
        while bundle[entry + 46 : entry + 46 + len(name)] != name.encode():
            entry = bundle.index(b"PK\x01\x02", entry + 1)
        for offset, form, value in central:
            struct.pack_into(form, bundle, entry + offset, value)
        return bytes(bundle)

    return edit


def set_method(name, method):
    return edit_headers(name, local=[(8, "<H", method)], central=[(10, "<H", method)])


def encrypt(name):
    """Mark a file as encrypted, and change its contents as if it was."""
    return edit_headers(
        name,
        local=[(6, "<H", 1)],
        central=[(8, "<H", 1)],
        data=lambda contents: bytes(byte ^ 0xA5 for byte in contents),
    )


def malformed(name, changes=(), result="fails", bundle=None, check="none", uses="library", **options):
    if bundle is None:
        bundle = malformed_bundle(changes, check=check, uses=uses, **options)
    return {"name": name, "check": check, "uses": uses, "result": result, "bundle": bundle.hex()}


VALID_BUNDLE = malformed_bundle()
VARIANT = "platforms/*/variants/release"
JNI_VARIANT = "bridges/jni/*/variants/release"
MALFORMED = [
    # So that a mistake that makes every case fail is noticed
    malformed("valid", result="loads"),
    malformed("valid, trusted key", result="loads", check="trusted"),
    malformed("valid, embedded key", result="loads", check="embedded"),
    malformed("valid, schema", result="loads", uses="schema"),
    malformed("valid, bridge", result="loads", uses="bridge"),
    malformed("valid, version 1.1", {"bundle_version": "1.1"}, result="loads"),
    # The zip file
    malformed("empty file", bundle=b""),
    malformed("not a zip file", bundle=b"This is not a zip file.\n" * 10),
    malformed("only the first half", bundle=VALID_BUNDLE[: len(VALID_BUNDLE) // 2]),
    malformed("without its first 100 bytes", bundle=VALID_BUNDLE[100:], result="either"),
    malformed("zip file without files", bundle=b"PK\x05\x06" + bytes(18)),
    malformed(
        "file count too high",
        bundle=VALID_BUNDLE[:-14] + b"\xff\x7f" * 2 + VALID_BUNDLE[-10:],
        result="either",
    ),
    malformed(
        "directory offset too high", bundle=VALID_BUNDLE[:-6] + b"\xff\xff\xff\x7f" + VALID_BUNDLE[-2:]
    ),
    malformed("manifest encrypted", edit=encrypt("manifest.json")),
    malformed("library encrypted", edit=encrypt("lib/libtest.so")),
    malformed("manifest compressed with bzip2", edit=set_method("manifest.json", 12)),
    malformed("library compressed with bzip2", edit=set_method("lib/libtest.so", 12)),
    malformed("library's compression method unknown", edit=set_method("lib/libtest.so", 77)),
    malformed("manifest is not Deflate data", edit=set_method("manifest.json", 8)),
    malformed("library is not Deflate data", edit=set_method("lib/libtest.so", 8)),
    malformed(
        "manifest's offset too high",
        edit=edit_headers("manifest.json", central=[(42, "<I", 0x7FFFFFFF)]),
    ),
    malformed(
        "library's offset too high",
        edit=edit_headers("lib/libtest.so", central=[(42, "<I", 0x7FFFFFFF)]),
    ),
    malformed(
        "library's sizes too high",
        edit=edit_headers("lib/libtest.so", central=[(20, "<I", 0x7FFFFFF0), (24, "<I", 0x7FFFFFF0)]),
    ),
    malformed(
        "library's CRC-32 wrong",
        edit=edit_headers("lib/libtest.so", local=[(14, "<I", 1)], central=[(16, "<I", 1)]),
        result="either",
    ),
    malformed(
        "another file's name is not UTF-8",
        files={"aa": b""},
        edit=edit_headers("aa", central=[(8, "<H", 0x800), (46, "<H", 0xFFFF)]),
        result="either",
    ),
    # The manifest as a whole
    malformed("no manifest", files={"manifest.json": None}),
    malformed("empty manifest", manifest=b""),
    malformed("manifest is not JSON", manifest=b"not JSON"),
    malformed("manifest cut off", manifest=VALID_MANIFEST[:-10]),
    malformed("manifest is not UTF-8", manifest=b"\xff" + VALID_MANIFEST),
    malformed("plugin name is not UTF-8", manifest=VALID_MANIFEST.replace(b'"test"', b'"\xff"')),
    malformed("text after the manifest", manifest=VALID_MANIFEST + b" {}"),
    malformed("manifest is null", manifest=b"null"),
    malformed("manifest is a list", manifest=b"[]"),
    malformed("manifest is a string", manifest=b'"text"'),
    malformed("manifest is a number", manifest=b"1"),
    malformed("manifest is empty object", manifest=b"{}"),
    malformed(
        "manifest nested 11000 deep",
        manifest=VALID_MANIFEST[:-1] + b',"future":' + b"[" * 11000 + b"]" * 11000 + b"}",
        result="either",
    ),
    malformed(
        "number of 5000 digits",
        manifest=VALID_MANIFEST[:-1] + b',"future":' + b"9" * 5000 + b"}",
        result="either",
    ),
    # Its fields
    malformed("no bundle_version", {"bundle_version": REMOVED}),
    malformed("bundle_version is null", {"bundle_version": None}),
    malformed("bundle_version is empty", {"bundle_version": ""}),
    malformed("bundle_version is unknown", {"bundle_version": "2.0"}),
    malformed("bundle_version is a list", {"bundle_version": ["1.0"]}),
    malformed("no plugin", {"plugin": REMOVED}),
    malformed("plugin is null", {"plugin": None}),
    malformed("plugin is a string", {"plugin": "test"}),
    malformed("no plugin name", {"plugin/name": REMOVED}),
    malformed("plugin name is null", {"plugin/name": None}),
    malformed("plugin name is empty", {"plugin/name": ""}),
    malformed("plugin name is an object", {"plugin/name": {}}),
    malformed("no plugin version", {"plugin/version": REMOVED}),
    malformed("plugin version is null", {"plugin/version": None}),
    malformed("plugin authors is a number", {"plugin/authors": 1}),
    malformed("no platforms", {"platforms": REMOVED}),
    malformed("platforms is null", {"platforms": None}),
    malformed("platforms is a list", {"platforms": []}),
    malformed("platforms is a string", {"platforms": "linux-x86_64"}),
    malformed("platforms is empty", {"platforms": {}}),
    malformed("platform is null", {"platforms/*": None}),
    malformed("platform is a string", {"platforms/*": "lib/libtest.so"}),
    malformed("platform is empty", {"platforms/*": {}}),
    malformed("variants is null", {"platforms/*/variants": None}),
    malformed("variants is a list", {"platforms/*/variants": ["release"]}),
    malformed("variant is null", {VARIANT: None}),
    malformed("variant is a string", {VARIANT: "lib/libtest.so"}),
    malformed("variant is empty", {VARIANT: {}}),
    malformed("default_variant is a list", {"platforms/*/default_variant": []}, result="either"),
    malformed("default_variant is an object", {"platforms/*/default_variant": {"a": 1}}, result="either"),
    malformed("default_variant does not exist", {"platforms/*/default_variant": "other"}, result="either"),
    malformed("library is null", {f"{VARIANT}/library": None}),
    malformed("library is a list", {f"{VARIANT}/library": ["lib/libtest.so"]}),
    malformed("library is a number", {f"{VARIANT}/library": 1}),
    malformed("library is not in the bundle", {f"{VARIANT}/library": "lib/other.so"}),
    malformed("no checksum", {f"{VARIANT}/checksum": REMOVED}),
    malformed("checksum is null", {f"{VARIANT}/checksum": None}),
    malformed("checksum is a number", {f"{VARIANT}/checksum": 1}),
    malformed("checksum is empty", {f"{VARIANT}/checksum": ""}),
    malformed("checksum is wrong", {f"{VARIANT}/checksum": "sha256:" + "0" * 64}),
    malformed("build_info is a string", {"build_info": "text"}),
    malformed("build_info of a variant is a string", {f"{VARIANT}/build_info": "text"}),
    malformed("git is a string", {"build_info": {"git": "text"}}),
    malformed("custom is a string", {"build_info": {"custom": "text"}}, result="either"),
    malformed("sbom is a string", {"sbom": "text"}),
    malformed("bridges is a string", {"bridges": "text"}, result="either"),
    malformed("schemas is a list", {"schemas": ["messages.json"]}),
    malformed("schemas of a variant is a list", {f"{VARIANT}/schemas": ["messages.json"]}),
    # The names that files are extracted to
    *(
        malformed(f"library is {name!r}", {f"{VARIANT}/library": name}, result, files={name: LIBRARY})
        for name, result in [
            ("..", "fails"),
            ("lib/..", "fails"),
            (".", "fails"),
            ("/", "fails"),
            ("lib/", "either"),
            ("lib/a\0b.so", "fails"),
            ("a\0/b.so", "either"),
            # On Windows, joining "C:escaped.so" to a directory gives a path outside it
            ("C:escaped.so", "fails"),
            ("lib/C:escaped.so", "fails"),
        ]
    ),
    # Schemas
    malformed("schema is null", {"schemas/messages.json": None}, uses="schema"),
    malformed("schema is a string", {"schemas/messages.json": "schema/messages.json"}, uses="schema"),
    malformed("schemas is null", {"schemas": None}, uses="schema"),
    malformed("no schema path", {"schemas/messages.json/path": REMOVED}, uses="schema"),
    malformed("schema path is null", {"schemas/messages.json/path": None}, uses="schema"),
    malformed("schema path is a list", {"schemas/messages.json/path": ["schema/messages.json"]}, uses="schema"),
    malformed("no schema checksum", {"schemas/messages.json/checksum": REMOVED}, uses="schema"),
    malformed("schema checksum is null", {"schemas/messages.json/checksum": None}, uses="schema"),
    malformed("schema is not in the bundle", {"schemas/messages.json/path": "schema/other.json"}, uses="schema"),
    # Bridges
    malformed("bridges is null", {"bridges": None}, uses="bridge"),
    malformed("jni is null", {"bridges/jni": None}, uses="bridge"),
    malformed("jni is a list", {"bridges/jni": ["linux-x86_64"]}, uses="bridge"),
    malformed("jni platform is null", {"bridges/jni/*": None}, uses="bridge"),
    malformed("jni variants is null", {"bridges/jni/*/variants": None}, uses="bridge"),
    malformed("jni variant is null", {JNI_VARIANT: None}, uses="bridge"),
    malformed("jni library is null", {f"{JNI_VARIANT}/library": None}, uses="bridge"),
    malformed("jni checksum is null", {f"{JNI_VARIANT}/checksum": None}, uses="bridge"),
    malformed(
        "jni library is 'lib/..'",
        {f"{JNI_VARIANT}/library": "lib/.."},
        files={"lib/..": LIBRARY},
        uses="bridge",
    ),
    malformed(
        "jni library is 'lib/C:escaped.so'",
        {f"{JNI_VARIANT}/library": "lib/C:escaped.so"},
        files={"lib/C:escaped.so": LIBRARY},
        uses="bridge",
    ),
    # Signatures
    *(
        malformed(f"{file} {name}", files={f"{file}.minisig": signature}, check="trusted")
        for file in ("manifest.json", "lib/libtest.so")
        for name, signature in [
            ("not signed", None),
            ("signature is empty", b""),
            ("signature is garbage", b"garbage\n" * 4),
            ("signature is not UTF-8", b"\xff\xfe" * 20),
            ("signature is not base64", VALID.replace(LINES[1], "!" + LINES[1][1:]).encode()),
            ("signature is of other data", VALID.encode()),
        ]
    ),
    # These would be valid signatures if the comments were valid UTF-8
    *(
        malformed(
            f"{file} {name}",
            files={f"{file}.minisig": sign(data, **{comment: f"{comment} comment: {text}"}).encode(errors="surrogateescape")},
            result=result,
            check="trusted",
        )
        for file, data in (("manifest.json", VALID_MANIFEST), ("lib/libtest.so", LIBRARY))
        for comment in ("untrusted", "trusted")
        for name, text, result in [
            (f"{comment} comment is not ASCII", "\u00e9\U0001f980", "loads"),
            (f"{comment} comment is not UTF-8", "\udcff", "fails"),
            (f"{comment} comment has an encoded surrogate", "\udced\udca0\udc80", "fails"),
        ]
    ),
    malformed("public_key is not a key", {"public_key": "text"}, check="embedded"),
    malformed("public_key is a list", {"public_key": ["text"]}, check="embedded"),
    malformed("public_key is null", {"public_key": None}, check="embedded"),
    malformed("public_key is an SLH-DSA key", {"public_key": slh_dsa_public_key()}, check="embedded"),
]
output = Path(__file__).with_name("malformed_bundles.json")
output.write_text(json.dumps(MALFORMED, indent=2) + "\n", encoding="utf-8", newline="\n")
