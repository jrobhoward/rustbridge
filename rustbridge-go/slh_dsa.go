package rustbridge

// SLH-DSA-SHA2-128s signature verification (FIPS 205), for minisign 2 signatures.
//
// Only verification, and only the SLH-DSA-SHA2-128s parameter set that minisign uses. It handles
// public data only, so it does not need to run in constant time. Algorithm numbers refer to
// FIPS 205: https://doi.org/10.6028/NIST.FIPS.205

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
)

// SLH-DSA-SHA2-128s parameters (FIPS 205, Table 2).
const (
	slhN   = 16 // security parameter: bytes per hash value
	slhH   = 63 // total tree height
	slhD   = 7  // layers of the hypertree
	slhHP  = 9  // height of each XMSS tree (h')
	slhA   = 12 // height of each FORS tree
	slhK   = 14 // number of FORS trees
	slhLgW = 4
	slhW   = 1 << slhLgW
	slhM   = 30 // bytes of message digest

	slhLen1 = 32 // ceil(8n / lg_w)
	slhLen2 = 3  // floor(log2(len1 * (w - 1)) / lg_w) + 1
	slhLen  = slhLen1 + slhLen2

	slhPublicKeyBytes = 2 * slhN
	slhSignatureBytes = (1 + slhK*(1+slhA) + slhH + slhD*slhLen) * slhN // 7856
)

// Address types (FIPS 205, section 4.2).
const (
	slhWotsHash  = 0
	slhWotsPK    = 1
	slhTree      = 2
	slhForsTree  = 3
	slhForsRoots = 4
)

// slhAddress is a hash address (FIPS 205, section 4.2).
type slhAddress struct {
	layer uint32
	tree  uint64
	typ   uint32
	words [3]uint32 // key pair; chain or tree height; hash or tree index
}

func (a *slhAddress) setTypeAndClear(addressType uint32) {
	a.typ = addressType
	a.words = [3]uint32{}
}

// appendCompressed appends ADRS^c (FIPS 205, section 11.2): layer, low 8 bytes of tree, type,
// and the three words.
func (a *slhAddress) appendCompressed(b []byte) []byte {
	b = append(b, byte(a.layer))
	b = binary.BigEndian.AppendUint64(b, a.tree)
	b = append(b, byte(a.typ))
	for _, word := range a.words {
		b = binary.BigEndian.AppendUint32(b, word)
	}
	return b
}

// slhHashes holds the SHA2 hash functions for security category 1 (FIPS 205, section 11.2.1).
type slhHashes struct {
	prefix []byte // PK.seed || toByte(0, 64 - n)
	buf    []byte
}

func newSLHHashes(pkSeed []byte) *slhHashes {
	prefix := make([]byte, 64)
	copy(prefix, pkSeed)
	return &slhHashes{prefix: prefix}
}

// tweak computes F, H and T_l: SHA-256(PK.seed || toByte(0, 64 - n) || ADRS^c || M), truncated
// to n bytes. M is the concatenation of parts.
func (h *slhHashes) tweak(a *slhAddress, parts ...[]byte) []byte {
	b := append(h.buf[:0], h.prefix...)
	b = a.appendCompressed(b)
	for _, part := range parts {
		b = append(b, part...)
	}
	h.buf = b
	sum := sha256.Sum256(b)
	return append([]byte(nil), sum[:slhN]...)
}

// slhHMsg computes H_msg: MGF1-SHA-256(R || PK.seed || SHA-256(R || PK.seed || PK.root || M), m).
func slhHMsg(r, pkSeed, pkRoot, message []byte) []byte {
	inner := sha256.New()
	for _, part := range [][]byte{r, pkSeed, pkRoot, message} {
		inner.Write(part)
	}
	seed := append(append(append([]byte(nil), r...), pkSeed...), inner.Sum(nil)...)

	var output []byte
	for counter := uint32(0); len(output) < slhM; counter++ {
		sum := sha256.Sum256(binary.BigEndian.AppendUint32(append([]byte(nil), seed...), counter))
		output = append(output, sum[:]...)
	}
	return output[:slhM]
}

// slhBase2b is Algorithm 4: split a byte string into outLen integers of b bits each.
func slhBase2b(x []byte, b uint, outLen int) []uint32 {
	result := make([]uint32, outLen)
	position := 0
	var bits uint
	var total uint64
	for i := range result {
		for bits < b {
			total = total<<8 | uint64(x[position])
			position++
			bits += 8
		}
		bits -= b
		result[i] = uint32(total>>bits) & (1<<b - 1)
	}
	return result
}

// slhChain is Algorithm 5: apply F steps times, starting at chain position start.
func slhChain(h *slhHashes, x []byte, start, steps uint32, a *slhAddress) []byte {
	for j := start; j < start+steps; j++ {
		a.words[2] = j
		x = h.tweak(a, x)
	}
	return x
}

// slhWotsPKFromSig is Algorithm 8: the WOTS+ public key a signature of message implies.
func slhWotsPKFromSig(h *slhHashes, sig, message []byte, a *slhAddress) []byte {
	msg := slhBase2b(message, slhLgW, slhLen1)
	var checksum uint32
	for _, value := range msg {
		checksum += slhW - 1 - value
	}
	checksum <<= (8 - (slhLen2*slhLgW)%8) % 8
	checksumBytes := binary.BigEndian.AppendUint16(nil, uint16(checksum)) // (len2 * lg_w + 7) / 8 = 2
	msg = append(msg, slhBase2b(checksumBytes, slhLgW, slhLen2)...)

	ends := make([]byte, 0, slhLen*slhN)
	for i := range slhLen {
		a.words[1] = uint32(i)
		ends = append(ends, slhChain(h, sig[i*slhN:(i+1)*slhN], msg[i], slhW-1-msg[i], a)...)
	}

	pkAddress := *a
	pkAddress.setTypeAndClear(slhWotsPK)
	pkAddress.words[0] = a.words[0]
	return h.tweak(&pkAddress, ends)
}

// slhClimb is the authentication path loop of Algorithms 11 and 17: hash a leaf up to its
// tree's root. The address's tree index must already be the leaf's.
func slhClimb(h *slhHashes, node []byte, index uint32, auth []byte, height int, a *slhAddress) []byte {
	for j := range height {
		a.words[1] = uint32(j + 1)
		sibling := auth[j*slhN : (j+1)*slhN]
		if (index>>j)%2 == 0 {
			a.words[2] /= 2
			node = h.tweak(a, node, sibling)
		} else {
			a.words[2] = (a.words[2] - 1) / 2
			node = h.tweak(a, sibling, node)
		}
	}
	return node
}

// slhXmssPKFromSig is Algorithm 11: the XMSS tree root a signature of message implies.
func slhXmssPKFromSig(h *slhHashes, index uint32, sigXmss, message []byte, a *slhAddress) []byte {
	a.setTypeAndClear(slhWotsHash)
	a.words[0] = index
	node := slhWotsPKFromSig(h, sigXmss[:slhLen*slhN], message, a)

	a.setTypeAndClear(slhTree)
	a.words[2] = index
	return slhClimb(h, node, index, sigXmss[slhLen*slhN:], slhHP, a)
}

// slhHtVerify is Algorithm 13: verify a hypertree signature.
func slhHtVerify(h *slhHashes, message, sigHt []byte, idxTree uint64, idxLeaf uint32, pkRoot []byte) bool {
	const xmssBytes = (slhHP + slhLen) * slhN
	a := slhAddress{tree: idxTree}
	node := slhXmssPKFromSig(h, idxLeaf, sigHt[:xmssBytes], message, &a)
	for layer := 1; layer < slhD; layer++ {
		idxLeaf = uint32(idxTree % (1 << slhHP))
		idxTree >>= slhHP
		a.layer = uint32(layer)
		a.tree = idxTree
		node = slhXmssPKFromSig(h, idxLeaf, sigHt[layer*xmssBytes:(layer+1)*xmssBytes], node, &a)
	}
	return bytes.Equal(node, pkRoot)
}

// slhForsPKFromSig is Algorithm 17: the FORS public key a signature of md implies.
func slhForsPKFromSig(h *slhHashes, sigFors, md []byte, a *slhAddress) []byte {
	const treeBytes = (slhA + 1) * slhN
	indices := slhBase2b(md, slhA, slhK)
	roots := make([]byte, 0, slhK*slhN)
	for i := range slhK {
		treeSig := sigFors[i*treeBytes : (i+1)*treeBytes]
		a.words[1] = 0
		a.words[2] = uint32(i)<<slhA + indices[i]
		leaf := h.tweak(a, treeSig[:slhN])
		roots = append(roots, slhClimb(h, leaf, indices[i], treeSig[slhN:], slhA, a)...)
	}

	pkAddress := *a
	pkAddress.setTypeAndClear(slhForsRoots)
	pkAddress.words[0] = a.words[0]
	return h.tweak(&pkAddress, roots)
}

// slhVerifyInternal is Algorithm 20, slh_verify_internal: verify a signature of a message as given.
func slhVerifyInternal(publicKey, message, signature []byte) bool {
	if len(publicKey) != slhPublicKeyBytes || len(signature) != slhSignatureBytes {
		return false
	}
	pkSeed, pkRoot := publicKey[:slhN], publicKey[slhN:]
	h := newSLHHashes(pkSeed)

	const forsEnd = (1 + slhK*(1+slhA)) * slhN
	r, sigFors, sigHt := signature[:slhN], signature[slhN:forsEnd], signature[forsEnd:]

	const (
		mdBytes   = (slhK*slhA + 7) / 8
		treeBits  = slhH - slhH/slhD
		treeBytes = (treeBits + 7) / 8
		leafBits  = slhH / slhD
		leafBytes = (leafBits + 7) / 8
	)
	digest := slhHMsg(r, pkSeed, pkRoot, message)
	md := digest[:mdBytes]
	var idxTree uint64
	for _, b := range digest[mdBytes : mdBytes+treeBytes] {
		idxTree = idxTree<<8 | uint64(b)
	}
	idxTree %= 1 << treeBits
	var idxLeaf uint32
	for _, b := range digest[mdBytes+treeBytes : mdBytes+treeBytes+leafBytes] {
		idxLeaf = idxLeaf<<8 | uint32(b)
	}
	idxLeaf %= 1 << leafBits

	a := slhAddress{tree: idxTree}
	a.setTypeAndClear(slhForsTree)
	a.words[0] = idxLeaf
	pkFors := slhForsPKFromSig(h, sigFors, md, &a)
	return slhHtVerify(h, pkFors, sigHt, idxTree, idxLeaf, pkRoot)
}

// slhVerify is Algorithm 24, slh_verify: verify a pure SLH-DSA signature made with a context string.
func slhVerify(publicKey, message, signature, context []byte) bool {
	if len(context) > 255 {
		return false
	}
	prefixed := append([]byte{0, byte(len(context))}, context...)
	return slhVerifyInternal(publicKey, append(prefixed, message...), signature)
}
