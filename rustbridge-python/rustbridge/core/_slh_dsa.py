"""SLH-DSA-SHA2-128s signature verification (FIPS 205), for minisign 2 signatures.

Only verification, and only the SLH-DSA-SHA2-128s parameter set that minisign uses. It handles
public data only, so it does not need to run in constant time. Algorithm numbers refer to
FIPS 205: https://doi.org/10.6028/NIST.FIPS.205
"""

from __future__ import annotations

import hashlib

# SLH-DSA-SHA2-128s parameters (FIPS 205, Table 2)
N = 16  # security parameter: bytes per hash value
_H = 63  # total tree height
_D = 7  # layers of the hypertree
_HP = 9  # height of each XMSS tree (h')
_A = 12  # height of each FORS tree
_K = 14  # number of FORS trees
_LG_W = 4
_W = 1 << _LG_W
_M = 30  # bytes of message digest

_LEN1 = 32  # ceil(8n / lg_w)
_LEN2 = 3  # floor(log2(len1 * (w - 1)) / lg_w) + 1
_LEN = _LEN1 + _LEN2

PUBLIC_KEY_BYTES = 2 * N
SIGNATURE_BYTES = (1 + _K * (1 + _A) + _H + _D * _LEN) * N  # 7856

# Address types (FIPS 205, section 4.2)
_WOTS_HASH = 0
_WOTS_PK = 1
_TREE = 2
_FORS_TREE = 3
_FORS_ROOTS = 4


class _Address:
    """A 32-byte hash address (FIPS 205, section 4.2), written in its 22-byte compressed form."""

    def __init__(self) -> None:
        self.layer = 0
        self.tree = 0
        self.type = 0
        self.words = [0, 0, 0]  # key pair; chain or tree height; hash or tree index

    def copy(self) -> _Address:
        other = _Address()
        other.layer, other.tree, other.type, other.words = (
            self.layer,
            self.tree,
            self.type,
            list(self.words),
        )
        return other

    def set_type_and_clear(self, address_type: int) -> None:
        self.type = address_type
        self.words = [0, 0, 0]

    def compressed(self) -> bytes:
        """ADRS^c (FIPS 205, section 11.2): layer, low 8 bytes of tree, type, and the three words."""
        return (
            bytes([self.layer])
            + (self.tree % (1 << 64)).to_bytes(8, "big")
            + bytes([self.type])
            + b"".join(word.to_bytes(4, "big") for word in self.words)
        )


class _Hashes:
    """The SHA2 hash functions for security category 1 (FIPS 205, section 11.2.1)."""

    def __init__(self, pk_seed: bytes) -> None:
        # F, H and T all hash PK.seed padded to a 64-byte block first
        self._seeded = hashlib.sha256(pk_seed + bytes(64 - N))

    def tweak(self, address: _Address, message: bytes) -> bytes:
        """F, H and T_l: SHA-256(PK.seed || toByte(0, 64 - n) || ADRS^c || M), truncated to n bytes."""
        sha = self._seeded.copy()
        sha.update(address.compressed())
        sha.update(message)
        return sha.digest()[:N]


def _h_msg(r: bytes, pk_seed: bytes, pk_root: bytes, message: bytes) -> bytes:
    """H_msg: MGF1-SHA-256(R || PK.seed || SHA-256(R || PK.seed || PK.root || M), m)."""
    seed = r + pk_seed + hashlib.sha256(r + pk_seed + pk_root + message).digest()
    output = b""
    counter = 0
    while len(output) < _M:
        output += hashlib.sha256(seed + counter.to_bytes(4, "big")).digest()
        counter += 1
    return output[:_M]


def _base_2b(x: bytes, b: int, out_len: int) -> list[int]:
    """Algorithm 4: split a byte string into out_len integers of b bits each."""
    result = []
    position = 0
    bits = 0
    total = 0
    for _ in range(out_len):
        while bits < b:
            total = (total << 8) + x[position]
            position += 1
            bits += 8
        bits -= b
        result.append((total >> bits) % (1 << b))
    return result


def _chain(hashes: _Hashes, x: bytes, start: int, steps: int, address: _Address) -> bytes:
    """Algorithm 5: apply F steps times, starting at chain position start."""
    for j in range(start, start + steps):
        address.words[2] = j
        x = hashes.tweak(address, x)
    return x


def _wots_pk_from_sig(hashes: _Hashes, sig: bytes, message: bytes, address: _Address) -> bytes:
    """Algorithm 8: the WOTS+ public key a signature of message implies."""
    msg = _base_2b(message, _LG_W, _LEN1)
    checksum = sum(_W - 1 - value for value in msg)
    checksum <<= (8 - (_LEN2 * _LG_W) % 8) % 8
    msg += _base_2b(checksum.to_bytes((_LEN2 * _LG_W + 7) // 8, "big"), _LG_W, _LEN2)

    ends = []
    for i in range(_LEN):
        address.words[1] = i
        ends.append(_chain(hashes, sig[i * N : (i + 1) * N], msg[i], _W - 1 - msg[i], address))

    pk_address = address.copy()
    pk_address.set_type_and_clear(_WOTS_PK)
    pk_address.words[0] = address.words[0]
    return hashes.tweak(pk_address, b"".join(ends))


def _climb(
    hashes: _Hashes, node: bytes, index: int, auth: bytes, height: int, address: _Address
) -> bytes:
    """The authentication path loop of Algorithms 11 and 17: hash a leaf up to its tree's root.

    The address's tree index must already be the leaf's.
    """
    for j in range(height):
        address.words[1] = j + 1
        sibling = auth[j * N : (j + 1) * N]
        if (index >> j) % 2 == 0:
            address.words[2] //= 2
            node = hashes.tweak(address, node + sibling)
        else:
            address.words[2] = (address.words[2] - 1) // 2
            node = hashes.tweak(address, sibling + node)
    return node


def _xmss_pk_from_sig(
    hashes: _Hashes, index: int, sig_xmss: bytes, message: bytes, address: _Address
) -> bytes:
    """Algorithm 11: the XMSS tree root a signature of message implies."""
    address.set_type_and_clear(_WOTS_HASH)
    address.words[0] = index
    node = _wots_pk_from_sig(hashes, sig_xmss[: _LEN * N], message, address)

    address.set_type_and_clear(_TREE)
    address.words[2] = index
    return _climb(hashes, node, index, sig_xmss[_LEN * N :], _HP, address)


def _ht_verify(
    hashes: _Hashes, message: bytes, sig_ht: bytes, idx_tree: int, idx_leaf: int, pk_root: bytes
) -> bool:
    """Algorithm 13: verify a hypertree signature."""
    xmss_bytes = (_HP + _LEN) * N
    address = _Address()
    address.tree = idx_tree
    node = _xmss_pk_from_sig(hashes, idx_leaf, sig_ht[:xmss_bytes], message, address)
    for layer in range(1, _D):
        idx_leaf = idx_tree % (1 << _HP)
        idx_tree >>= _HP
        address.layer = layer
        address.tree = idx_tree
        sig_xmss = sig_ht[layer * xmss_bytes : (layer + 1) * xmss_bytes]
        node = _xmss_pk_from_sig(hashes, idx_leaf, sig_xmss, node, address)
    return node == pk_root


def _fors_pk_from_sig(hashes: _Hashes, sig_fors: bytes, md: bytes, address: _Address) -> bytes:
    """Algorithm 17: the FORS public key a signature of md implies."""
    indices = _base_2b(md, _A, _K)
    tree_bytes = (_A + 1) * N
    roots = []
    for i in range(_K):
        tree_sig = sig_fors[i * tree_bytes : (i + 1) * tree_bytes]
        address.words[1] = 0
        address.words[2] = (i << _A) + indices[i]
        leaf = hashes.tweak(address, tree_sig[:N])
        roots.append(_climb(hashes, leaf, indices[i], tree_sig[N:], _A, address))

    pk_address = address.copy()
    pk_address.set_type_and_clear(_FORS_ROOTS)
    pk_address.words[0] = address.words[0]
    return hashes.tweak(pk_address, b"".join(roots))


def verify_internal(public_key: bytes, message: bytes, signature: bytes) -> bool:
    """Algorithm 20, slh_verify_internal: verify a signature of a message as given."""
    if len(public_key) != PUBLIC_KEY_BYTES or len(signature) != SIGNATURE_BYTES:
        return False
    pk_seed, pk_root = public_key[:N], public_key[N:]
    hashes = _Hashes(pk_seed)

    r = signature[:N]
    fors_end = (1 + _K * (1 + _A)) * N
    sig_fors, sig_ht = signature[N:fors_end], signature[fors_end:]

    digest = _h_msg(r, pk_seed, pk_root, message)
    md_bytes = (_K * _A + 7) // 8
    tree_bytes = (_H - _H // _D + 7) // 8
    leaf_bytes = (_H // _D + 7) // 8
    md = digest[:md_bytes]
    idx_tree = int.from_bytes(digest[md_bytes : md_bytes + tree_bytes], "big") % (
        1 << (_H - _H // _D)
    )
    idx_leaf = int.from_bytes(
        digest[md_bytes + tree_bytes : md_bytes + tree_bytes + leaf_bytes], "big"
    ) % (1 << (_H // _D))

    address = _Address()
    address.tree = idx_tree
    address.set_type_and_clear(_FORS_TREE)
    address.words[0] = idx_leaf
    pk_fors = _fors_pk_from_sig(hashes, sig_fors, md, address)
    return _ht_verify(hashes, pk_fors, sig_ht, idx_tree, idx_leaf, pk_root)


def verify(public_key: bytes, message: bytes, signature: bytes, context: bytes) -> bool:
    """Algorithm 24, slh_verify: verify a pure SLH-DSA signature made with a context string."""
    if len(context) > 255:
        return False
    return verify_internal(public_key, bytes([0, len(context)]) + context + message, signature)
