package main

import (
	"encoding/binary"
	"errors"
	"math/bits"
	"sort"
)

const (
	WindowSize = 32768
	HashBits   = 15
	HashSize   = 1 << HashBits
	BlockSize  = 65535
)

var (
	lenBase = [29]uint16{
		3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
		35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
	}
	lenExtra = [29]uint8{
		0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
		3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
	}
	distBase = [30]uint16{
		1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
		257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
	}
	distExtra = [30]uint8{
		0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
		7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
	}
	precodeOrder = [19]uint8{
		16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
	}

	lenSlot     [259]uint8
	distSlot    [512]uint8
	crcTab      [256]uint32
	fixedLitLen [512]uint32
	fixedDist   [32]uint32

	errCorrupt = errors.New("corrupt deflate stream")
)

func init() {
	for i := 0; i < 256; i++ {
		c := uint32(i)
		for k := 0; k < 8; k++ {
			if (c & 1) != 0 {
				c = 0xedb88320 ^ (c >> 1)
			} else {
				c >>= 1
			}
		}
		crcTab[i] = c
	}
	for slot := 0; slot < 28; slot++ {
		span := 1 << lenExtra[slot]
		for j := 0; j < span; j++ {
			lenSlot[int(lenBase[slot])+j] = uint8(slot)
		}
	}
	lenSlot[258] = 28
	for slot := 0; slot < 30; slot++ {
		base := int(distBase[slot]) - 1
		span := 1 << distExtra[slot]
		if slot < 16 {
			for j := 0; j < span; j++ {
				distSlot[base+j] = uint8(slot)
			}
		} else {
			start := base >> 7
			end := (base + span - 1) >> 7
			for k := start; k <= end; k++ {
				distSlot[256+k] = uint8(slot)
			}
		}
	}
	var fixedLL [288]uint8
	var fixedD [32]uint8
	for i := 0; i <= 143; i++ {
		fixedLL[i] = 8
	}
	for i := 144; i <= 255; i++ {
		fixedLL[i] = 9
	}
	for i := 256; i <= 279; i++ {
		fixedLL[i] = 7
	}
	for i := 280; i <= 287; i++ {
		fixedLL[i] = 8
	}
	for i := 0; i < 32; i++ {
		fixedD[i] = 5
	}
	buildDecodeTable(fixedLL[:], 9, true, fixedLitLen[:])
	buildDecodeTable(fixedD[:], 5, false, fixedDist[:])
}

type Scratch struct {
	head   [HashSize]int16
	prev   [WindowSize]uint16
	tokens [BlockSize]uint32
}

func MaxCompressedSize(srcLen int) int {
	return srcLen + (srcLen/BlockSize+2)*16 + 128
}

func CRC32(data []byte) uint32 {
	c := uint32(0xffffffff)
	for _, b := range data {
		c = crcTab[(c^uint32(b))&0xff] ^ (c >> 8)
	}
	return ^c
}

func bitrevN(code uint16, n int) uint16 {
	return bits.Reverse16(code) >> (16 - n)
}

func hash4(v uint32) uint32 {
	return (v * 0x1e35a7bd) >> (32 - HashBits)
}

func buildHuffmanCodes(freqs []uint32, maxBits int, lens []uint8, codes []uint16) {
	clear(lens)
	clear(codes)
	var symsBuf [288]uint16
	active := 0
	for s, f := range freqs {
		if f > 0 {
			symsBuf[active] = uint16(s)
			active++
		}
	}
	if active == 0 {
		return
	}
	if active == 1 {
		s0 := int(symsBuf[0])
		s1 := 0
		if s0 == 0 {
			s1 = 1
		}
		lens[s0] = 1
		lens[s1] = 1
		codes[0] = 0
		codes[max(s0, s1)] = 1
		return
	}

	syms := symsBuf[:active]
	sort.Slice(syms, func(i, j int) bool {
		a, b := syms[i], syms[j]
		if freqs[a] != freqs[b] {
			return freqs[a] < freqs[b]
		}
		return a < b
	})

	var weight [576]uint64
	var parent [576]uint16
	var depth [576]uint8
	for i := 0; i < active; i++ {
		weight[i] = uint64(freqs[syms[i]])
	}

	leafI, nodeI := 0, active
	for k := 0; k < active-1; k++ {
		internal := active + k
		var a, b int
		if leafI < active && (nodeI >= internal || weight[leafI] <= weight[nodeI]) {
			a = leafI
			leafI++
		} else {
			a = nodeI
			nodeI++
		}
		if leafI < active && (nodeI >= internal || weight[leafI] <= weight[nodeI]) {
			b = leafI
			leafI++
		} else {
			b = nodeI
			nodeI++
		}
		weight[internal] = weight[a] + weight[b]
		parent[a] = uint16(internal)
		parent[b] = uint16(internal)
	}

	root := 2*active - 2
	depth[root] = 0
	for node := root - 1; node >= 0; node-- {
		depth[node] = depth[parent[node]] + 1
	}

	var blCount [16]int
	overflow := 0
	for i := 0; i < active; i++ {
		d := int(depth[i])
		if d > maxBits {
			d = maxBits
			overflow++
		}
		blCount[d]++
	}

	if overflow > 0 {
		kraft := 0
		for b := 1; b <= maxBits; b++ {
			kraft += blCount[b] << (maxBits - b)
		}
		target := 1 << maxBits
		for kraft > target {
			b := maxBits - 1
			for blCount[b] == 0 {
				b--
			}
			blCount[b]--
			blCount[b+1] += 2
			blCount[maxBits]--
			kraft--
		}
	}

	idx := active
	for b := 1; b <= maxBits; b++ {
		for cnt := blCount[b]; cnt > 0; cnt-- {
			idx--
			lens[syms[idx]] = uint8(b)
		}
	}

	var nextCode [16]uint16
	var code uint16
	blCount[0] = 0
	for b := 1; b <= maxBits; b++ {
		code = (code + uint16(blCount[b-1])) << 1
		nextCode[b] = code
	}
	for s := 0; s < len(freqs); s++ {
		l := int(lens[s])
		if l > 0 {
			c := nextCode[l]
			nextCode[l]++
			codes[s] = bitrevN(c, l)
		}
	}
}

type bitWriter struct {
	out    []byte
	pos    int
	bitbuf uint64
	bitcnt int
}

func (bw *bitWriter) put(val uint64, nbits int) {
	bw.bitbuf |= val << uint(bw.bitcnt)
	bw.bitcnt += nbits
	binary.LittleEndian.PutUint64(bw.out[bw.pos:], bw.bitbuf)
	bytes := bw.bitcnt >> 3
	bw.pos += bytes
	bw.bitbuf >>= uint(bytes << 3)
	bw.bitcnt &= 7
}

func (bw *bitWriter) alignByte() {
	if bw.bitcnt > 0 {
		bw.out[bw.pos] = byte(bw.bitbuf)
		bw.pos++
		bw.bitbuf = 0
		bw.bitcnt = 0
	}
}

func emitBlock(bw *bitWriter, blockRaw []byte, tokens []uint32, freqLL *[288]uint32, freqD *[32]uint32, isFinal bool) {
	freqLL[256] = 1
	var llLens [288]uint8
	var llCodes [288]uint16
	var dLens [32]uint8
	var dCodes [32]uint16
	buildHuffmanCodes(freqLL[:286], 15, llLens[:286], llCodes[:286])

	hasDist := false
	for i := 0; i < 30; i++ {
		if freqD[i] > 0 {
			hasDist = true
			break
		}
	}
	if !hasDist {
		dLens[0], dLens[1] = 1, 1
		dCodes[0], dCodes[1] = 0, 1
	} else {
		buildHuffmanCodes(freqD[:30], 15, dLens[:30], dCodes[:30])
	}

	hlit := 286
	for hlit > 257 && llLens[hlit-1] == 0 {
		hlit--
	}
	hdist := 30
	for hdist > 1 && dLens[hdist-1] == 0 {
		hdist--
	}

	var combined [320]uint8
	copy(combined[:hlit], llLens[:hlit])
	copy(combined[hlit:hlit+hdist], dLens[:hdist])
	totalLens := hlit + hdist

	var rleSym, rleExtra, rleEbits [320]uint8
	var preFreq [19]uint32
	rleCnt := 0
	for i := 0; i < totalLens; {
		l := combined[i]
		j := i + 1
		for j < totalLens && combined[j] == l {
			j++
		}
		run := j - i
		i = j
		if l == 0 {
			for run >= 11 {
				n := min(run, 138)
				rleSym[rleCnt], rleExtra[rleCnt], rleEbits[rleCnt] = 18, uint8(n-11), 7
				preFreq[18]++
				rleCnt++
				run -= n
			}
			if run >= 3 {
				rleSym[rleCnt], rleExtra[rleCnt], rleEbits[rleCnt] = 17, uint8(run-3), 3
				preFreq[17]++
				rleCnt++
				run = 0
			}
			for run > 0 {
				rleSym[rleCnt] = 0
				preFreq[0]++
				rleCnt++
				run--
			}
		} else {
			rleSym[rleCnt] = l
			preFreq[l]++
			rleCnt++
			run--
			for run >= 3 {
				n := min(run, 6)
				rleSym[rleCnt], rleExtra[rleCnt], rleEbits[rleCnt] = 16, uint8(n-3), 2
				preFreq[16]++
				rleCnt++
				run -= n
			}
			for run > 0 {
				rleSym[rleCnt] = l
				preFreq[l]++
				rleCnt++
				run--
			}
		}
	}

	var preLens [19]uint8
	var preCodes [19]uint16
	buildHuffmanCodes(preFreq[:], 7, preLens[:], preCodes[:])
	hclen := 19
	for hclen > 4 && preLens[precodeOrder[hclen-1]] == 0 {
		hclen--
	}

	dynBits := uint64(17 + hclen*3)
	for k := 0; k < rleCnt; k++ {
		dynBits += uint64(preLens[rleSym[k]] + rleEbits[k])
	}
	for s := 0; s < 286; s++ {
		if freqLL[s] > 0 {
			eb := uint8(0)
			if s >= 257 {
				eb = lenExtra[s-257]
			}
			dynBits += uint64(freqLL[s]) * uint64(llLens[s]+eb)
		}
	}
	for s := 0; s < 30; s++ {
		if freqD[s] > 0 {
			dynBits += uint64(freqD[s]) * uint64(dLens[s]+distExtra[s])
		}
	}
	padToByte := uint64((8 - ((bw.bitcnt + 3) & 7)) & 7)
	storedBits := uint64(35) + padToByte + uint64(len(blockRaw))*8
	var bfinal uint64
	if isFinal {
		bfinal = 1
	}

	if len(blockRaw) <= 65535 && storedBits <= dynBits {
		bw.put(bfinal, 3)
		bw.alignByte()
		len16 := uint16(len(blockRaw))
		binary.LittleEndian.PutUint16(bw.out[bw.pos:], len16)
		binary.LittleEndian.PutUint16(bw.out[bw.pos+2:], ^len16)
		bw.pos += 4
		copy(bw.out[bw.pos:], blockRaw)
		bw.pos += len(blockRaw)
		return
	}

	bw.put(bfinal|(2<<1), 3)
	bw.put(uint64((hlit-257)|((hdist-1)<<5)|((hclen-4)<<10)), 14)
	for i := 0; i < hclen; i++ {
		bw.put(uint64(preLens[precodeOrder[i]]), 3)
	}
	for k := 0; k < rleCnt; k++ {
		sym := rleSym[k]
		nl := int(preLens[sym])
		bw.put(uint64(preCodes[sym])|(uint64(rleExtra[k])<<uint(nl)), nl+int(rleEbits[k]))
	}

	for _, tok := range tokens {
		if (tok & 0x80000000) == 0 {
			bw.put(uint64(llCodes[tok]), int(llLens[tok]))
		} else {
			mlen := int((tok >> 16) & 0x1ff)
			dist := int(tok & 0xffff)
			lslot := int(lenSlot[mlen])
			lsym := 257 + lslot
			leb := int(lenExtra[lslot])
			lex := uint64(mlen - int(lenBase[lslot]))
			dm1 := dist - 1
			var dslot int
			if dm1 < 256 {
				dslot = int(distSlot[dm1])
			} else {
				dslot = int(distSlot[256+(dm1>>7)])
			}
			deb := int(distExtra[dslot])
			dex := uint64(dist - int(distBase[dslot]))

			n1 := int(llLens[lsym])
			n2 := n1 + leb
			n3 := n2 + int(dLens[dslot])
			packed := uint64(llCodes[lsym]) |
				(lex << uint(n1)) |
				(uint64(dCodes[dslot]) << uint(n2)) |
				(dex << uint(n3))
			bw.put(packed, n3+deb)
		}
	}
	bw.put(uint64(llCodes[256]), int(llLens[256]))
}

func extendMatch(src []byte, a, b, length, maxLen int) int {
	for length+8 <= maxLen {
		diff := binary.LittleEndian.Uint64(src[a+length:]) ^ binary.LittleEndian.Uint64(src[b+length:])
		if diff != 0 {
			return length + (bits.TrailingZeros64(diff) >> 3)
		}
		length += 8
	}
	for length < maxLen && src[a+length] == src[b+length] {
		length++
	}
	return length
}

func CompressFast(src, dst []byte, scratch *Scratch) int {
	srcLen := len(src)
	if len(dst) < MaxCompressedSize(srcLen) {
		return 0
	}
	bw := bitWriter{out: dst}
	if srcLen == 0 {
		bw.put(3, 3)
		bw.put(0, 7)
		bw.alignByte()
		return bw.pos
	}

	for i := range scratch.head {
		scratch.head[i] = -1
	}
	var freqLL [288]uint32
	var freqD [32]uint32
	blockStart, tokCnt, pos := 0, 0, 0

	for pos < srcLen {
		if pos-blockStart >= BlockSize || tokCnt >= BlockSize {
			emitBlock(&bw, src[blockStart:pos], scratch.tokens[:tokCnt], &freqLL, &freqD, false)
			clear(freqLL[:])
			clear(freqD[:])
			blockStart = pos
			tokCnt = 0
		}
		if pos+4 <= srcLen {
			v := binary.LittleEndian.Uint32(src[pos:])
			h := hash4(v)
			refLow := scratch.head[h]
			scratch.head[h] = int16(pos & 0x7fff)
			if refLow >= 0 {
				cand := (pos & ^0x7fff) | int(uint16(refLow))
				if cand >= pos {
					if cand >= 0x8000 && pos >= 0x8000 {
						cand -= 0x8000
					} else {
						cand = pos
					}
				}
				dist := pos - cand
				if dist >= 1 && dist <= WindowSize && binary.LittleEndian.Uint32(src[cand:]) == v {
					maxL := min(258, srcLen-pos)
					mlen := extendMatch(src, pos, cand, 4, maxL)
					scratch.tokens[tokCnt] = 0x80000000 | (uint32(mlen) << 16) | uint32(dist)
					tokCnt++
					freqLL[257+int(lenSlot[mlen])]++
					dm1 := dist - 1
					if dm1 < 256 {
						freqD[distSlot[dm1]]++
					} else {
						freqD[distSlot[256+(dm1>>7)]]++
					}
					if pos+mlen+4 <= srcLen {
						mid := pos + (mlen >> 1)
						scratch.head[hash4(binary.LittleEndian.Uint32(src[mid:]))] = int16(mid & 0x7fff)
					}
					pos += mlen
					continue
				}
			}
		}
		lit := src[pos]
		pos++
		scratch.tokens[tokCnt] = uint32(lit)
		tokCnt++
		freqLL[lit]++
	}

	emitBlock(&bw, src[blockStart:pos], scratch.tokens[:tokCnt], &freqLL, &freqD, true)
	bw.alignByte()
	return bw.pos
}

func findChainMatch(src []byte, pos int, headEntry int16, prev *[WindowSize]uint16, prevLen, maxChain, niceLen int) (int, int) {
	srcLen := len(src)
	bestLen := max(3, prevLen)
	bestDist := 0
	maxL := min(258, srcLen-pos)
	if maxL < 4 || bestLen >= maxL || headEntry < 0 {
		return 0, 0
	}

	limit := max(0, pos-WindowSize)
	cand := (pos & ^0x7fff) | int(uint16(headEntry))
	if cand >= pos {
		if cand < 0x8000 {
			return 0, 0
		}
		cand -= 0x8000
	}

	bestEnd := binary.LittleEndian.Uint16(src[pos+bestLen-1:])
	head4 := binary.LittleEndian.Uint32(src[pos:])

	for step := 0; step < maxChain && cand >= limit; step++ {
		if binary.LittleEndian.Uint16(src[cand+bestLen-1:]) == bestEnd && binary.LittleEndian.Uint32(src[cand:]) == head4 {
			mlen := extendMatch(src, pos, cand, 4, maxL)
			if mlen > bestLen {
				bestLen = mlen
				bestDist = pos - cand
				if bestLen >= niceLen || bestLen == maxL {
					break
				}
				bestEnd = binary.LittleEndian.Uint16(src[pos+bestLen-1:])
			}
		}
		nextLow := prev[cand&0x7fff]
		if nextLow == 0xffff {
			break
		}
		prevCand := (cand & ^0x7fff) | int(nextLow)
		if prevCand >= cand {
			if prevCand < 0x8000 {
				break
			}
			prevCand -= 0x8000
		}
		if prevCand == cand {
			break
		}
		cand = prevCand
	}
	if bestDist > 0 {
		return bestLen, bestDist
	}
	return 0, 0
}

func CompressDefault(src, dst []byte, scratch *Scratch) int {
	srcLen := len(src)
	if len(dst) < MaxCompressedSize(srcLen) {
		return 0
	}
	bw := bitWriter{out: dst}
	if srcLen == 0 {
		bw.put(3, 3)
		bw.put(0, 7)
		bw.alignByte()
		return bw.pos
	}

	for i := range scratch.head {
		scratch.head[i] = -1
	}
	for i := range scratch.prev {
		scratch.prev[i] = 0xffff
	}
	var freqLL [288]uint32
	var freqD [32]uint32
	blockStart, tokCnt, pos := 0, 0, 0

	for pos < srcLen {
		if pos-blockStart >= BlockSize || tokCnt >= BlockSize {
			emitBlock(&bw, src[blockStart:pos], scratch.tokens[:tokCnt], &freqLL, &freqD, false)
			clear(freqLL[:])
			clear(freqD[:])
			blockStart = pos
			tokCnt = 0
		}

		mlen, mdist := 0, 0
		if pos+4 <= srcLen {
			h := hash4(binary.LittleEndian.Uint32(src[pos:]))
			prevHead := scratch.head[h]
			if prevHead < 0 {
				scratch.prev[pos&0x7fff] = 0xffff
			} else {
				scratch.prev[pos&0x7fff] = uint16(prevHead)
			}
			scratch.head[h] = int16(pos & 0x7fff)
			mlen, mdist = findChainMatch(src, pos, prevHead, &scratch.prev, 3, 24, 64)
		}

		if mlen >= 4 {
			if mlen < 32 && pos+5 <= srcLen {
				h2 := hash4(binary.LittleEndian.Uint32(src[pos+1:]))
				ph2 := scratch.head[h2]
				nextLen, nextDist := findChainMatch(src, pos+1, ph2, &scratch.prev, mlen, 12, 64)
				if nextLen > mlen+1 {
					lit := src[pos]
					pos++
					scratch.tokens[tokCnt] = uint32(lit)
					tokCnt++
					freqLL[lit]++
					if ph2 < 0 {
						scratch.prev[pos&0x7fff] = 0xffff
					} else {
						scratch.prev[pos&0x7fff] = uint16(ph2)
					}
					scratch.head[h2] = int16(pos & 0x7fff)
					mlen = nextLen
					mdist = nextDist
				}
			}
			scratch.tokens[tokCnt] = 0x80000000 | (uint32(mlen) << 16) | uint32(mdist)
			tokCnt++
			freqLL[257+int(lenSlot[mlen])]++
			dm1 := mdist - 1
			if dm1 < 256 {
				freqD[distSlot[dm1]]++
			} else {
				freqD[distSlot[256+(dm1>>7)]]++
			}

			endIns := pos + mlen
			pos++
			for pos < endIns {
				if pos+4 <= srcLen {
					hk := hash4(binary.LittleEndian.Uint32(src[pos:]))
					ph := scratch.head[hk]
					if ph < 0 {
						scratch.prev[pos&0x7fff] = 0xffff
					} else {
						scratch.prev[pos&0x7fff] = uint16(ph)
					}
					scratch.head[hk] = int16(pos & 0x7fff)
				}
				pos++
			}
			continue
		}
		lit := src[pos]
		pos++
		scratch.tokens[tokCnt] = uint32(lit)
		tokCnt++
		freqLL[lit]++
	}

	emitBlock(&bw, src[blockStart:pos], scratch.tokens[:tokCnt], &freqLL, &freqD, true)
	bw.alignByte()
	return bw.pos
}

func buildDecodeTable(lens []uint8, primaryBits int, isLitLen bool, tab []uint32) int {
	var count [16]int
	maxLen := 0
	for _, l0 := range lens {
		l := int(l0)
		if l > 0 {
			if l > 15 {
				return -1
			}
			count[l]++
			if l > maxLen {
				maxLen = l
			}
		}
	}
	primarySize := 1 << primaryBits
	clear(tab[:primarySize])
	if maxLen == 0 {
		return primarySize
	}

	var nextCode [16]int
	code := 0
	for b := 1; b <= 15; b++ {
		code = (code + count[b-1]) << 1
		nextCode[b] = code
	}
	if (nextCode[maxLen] + count[maxLen]) > (1 << maxLen) {
		return -1
	}

	subAlloc := primarySize
	for s, l0 := range lens {
		l := int(l0)
		if l == 0 {
			continue
		}
		c := uint16(nextCode[l])
		nextCode[l]++
		rev := int(bitrevN(c, l))
		var entry uint32
		if isLitLen {
			if s < 256 {
				entry = (uint32(s) << 8) | uint32(l)
			} else if s == 256 {
				entry = (2 << 29) | uint32(l)
			} else if s <= 285 {
				idx := s - 257
				entry = (1 << 29) | (uint32(lenBase[idx]) << 8) | (uint32(lenExtra[idx]) << 4) | uint32(l)
			} else {
				continue
			}
		} else if s < 30 {
			entry = (1 << 29) | (uint32(distBase[s]) << 8) | (uint32(distExtra[s]) << 4) | uint32(l)
		} else {
			continue
		}

		if l <= primaryBits {
			step := 1 << l
			for idx := rev; idx < primarySize; idx += step {
				tab[idx] = entry
			}
		} else {
			pIdx := rev & (primarySize - 1)
			pEnt := tab[pIdx]
			var subBase, subBits int
			if (pEnt & 0x80000000) == 0 {
				subBits = maxLen - primaryBits
				subSize := 1 << subBits
				if subAlloc+subSize > len(tab) {
					return -1
				}
				subBase = subAlloc
				clear(tab[subBase : subBase+subSize])
				subAlloc += subSize
				tab[pIdx] = 0x80000000 | (uint32(subBase) << 8) | (uint32(subBits) << 4) | uint32(primaryBits)
			} else {
				subBase = int((pEnt >> 8) & 0x1fffff)
				subBits = int((pEnt >> 4) & 15)
			}
			subLen := l - primaryBits
			step := 1 << subLen
			subSize := 1 << subBits
			for idx := rev >> primaryBits; idx < subSize; idx += step {
				tab[subBase+idx] = entry
			}
		}
	}
	return subAlloc
}

func Decompress(src, dst []byte, outLimit int) (int, error) {
	if outLimit > len(dst) {
		return 0, errCorrupt
	}
	srcLen := len(src)
	inPos, outPos, bitcnt := 0, 0, 0
	var bitbuf uint64

	refill := func() {
		if bitcnt < 56 {
			if inPos+8 <= srcLen {
				bitbuf |= binary.LittleEndian.Uint64(src[inPos:]) << uint(bitcnt)
				inPos += (63 - bitcnt) >> 3
				bitcnt |= 56
			} else {
				for bitcnt <= 56 && inPos < srcLen {
					bitbuf |= uint64(src[inPos]) << uint(bitcnt)
					inPos++
					bitcnt += 8
				}
			}
		}
	}

	var dynLitLen [2048]uint32
	var dynDist [1024]uint32
	var preTab [128]uint32

	isFinal := false
	for !isFinal {
		if bitcnt < 3 {
			refill()
		}
		if bitcnt < 3 {
			return 0, errCorrupt
		}
		isFinal = (bitbuf & 1) != 0
		btype := int((bitbuf >> 1) & 3)
		bitbuf >>= 3
		bitcnt -= 3

		if btype == 0 {
			skip := bitcnt & 7
			bitcnt -= skip
			inPos -= bitcnt >> 3
			bitbuf = 0
			bitcnt = 0
			if inPos+4 > srcLen {
				return 0, errCorrupt
			}
			blen := binary.LittleEndian.Uint16(src[inPos:])
			nlen := binary.LittleEndian.Uint16(src[inPos+2:])
			inPos += 4
			if ^blen != nlen {
				return 0, errCorrupt
			}
			n := int(blen)
			if inPos+n > srcLen || outPos+n > outLimit {
				return 0, errCorrupt
			}
			copy(dst[outPos:outPos+n], src[inPos:inPos+n])
			inPos += n
			outPos += n
			continue
		}

		var llTab, dTab []uint32
		var llBits, dBits int
		if btype == 1 {
			llTab = fixedLitLen[:]
			dTab = fixedDist[:]
			llBits = 9
			dBits = 5
		} else if btype == 2 {
			if bitcnt < 14 {
				refill()
			}
			if bitcnt < 14 {
				return 0, errCorrupt
			}
			hlit := int(bitbuf&31) + 257
			hdist := int((bitbuf>>5)&31) + 1
			hclen := int((bitbuf>>10)&15) + 4
			bitbuf >>= 14
			bitcnt -= 14
			if hlit > 286 || hdist > 30 {
				return 0, errCorrupt
			}

			var preLens [19]uint8
			for i := 0; i < hclen; i++ {
				if bitcnt < 3 {
					refill()
				}
				if bitcnt < 3 {
					return 0, errCorrupt
				}
				preLens[precodeOrder[i]] = uint8(bitbuf & 7)
				bitbuf >>= 3
				bitcnt -= 3
			}
			if buildDecodeTable(preLens[:], 7, true, preTab[:]) < 0 {
				return 0, errCorrupt
			}

			var lens [320]uint8
			total := hlit + hdist
			idx := 0
			for idx < total {
				if bitcnt < 15 {
					refill()
				}
				pe := preTab[bitbuf&127]
				pb := int(pe & 15)
				if pb == 0 || bitcnt < pb {
					return 0, errCorrupt
				}
				sym := int((pe >> 8) & 0xff)
				bitbuf >>= uint(pb)
				bitcnt -= pb
				if sym < 16 {
					lens[idx] = uint8(sym)
					idx++
				} else if sym == 16 {
					if idx == 0 || bitcnt < 2 {
						return 0, errCorrupt
					}
					rep := 3 + int(bitbuf&3)
					bitbuf >>= 2
					bitcnt -= 2
					if idx+rep > total {
						return 0, errCorrupt
					}
					prev := lens[idx-1]
					for k := 0; k < rep; k++ {
						lens[idx+k] = prev
					}
					idx += rep
				} else if sym == 17 {
					if bitcnt < 3 {
						return 0, errCorrupt
					}
					rep := 3 + int(bitbuf&7)
					bitbuf >>= 3
					bitcnt -= 3
					if idx+rep > total {
						return 0, errCorrupt
					}
					idx += rep
				} else {
					if bitcnt < 7 {
						return 0, errCorrupt
					}
					rep := 11 + int(bitbuf&127)
					bitbuf >>= 7
					bitcnt -= 7
					if idx+rep > total {
						return 0, errCorrupt
					}
					idx += rep
				}
			}
			llBits, dBits = 10, 8
			if buildDecodeTable(lens[:hlit], llBits, true, dynLitLen[:]) < 0 {
				return 0, errCorrupt
			}
			if buildDecodeTable(lens[hlit:total], dBits, false, dynDist[:]) < 0 {
				return 0, errCorrupt
			}
			llTab = dynLitLen[:]
			dTab = dynDist[:]
		} else {
			return 0, errCorrupt
		}

		llMask := uint64(1<<uint(llBits)) - 1
		dMask := uint64(1<<uint(dBits)) - 1

		for {
			if bitcnt < 30 {
				refill()
			}
			entry := llTab[bitbuf&llMask]
			if entry < 0x20000000 {
				nb := int(entry & 15)
				if nb == 0 || bitcnt < nb || outPos >= outLimit {
					return 0, errCorrupt
				}
				dst[outPos] = byte(entry >> 8)
				outPos++
				bitbuf >>= uint(nb)
				bitcnt -= nb
				entry = llTab[bitbuf&llMask]
				if entry > 0 && entry < 0x20000000 {
					nb = int(entry & 15)
					if bitcnt >= nb && outPos < outLimit {
						dst[outPos] = byte(entry >> 8)
						outPos++
						bitbuf >>= uint(nb)
						bitcnt -= nb
					}
				}
				continue
			}
			if (entry & 0x80000000) != 0 {
				subBase := int((entry >> 8) & 0x1fffff)
				subBits := int((entry >> 4) & 15)
				entry = llTab[subBase+int((bitbuf>>uint(llBits))&(uint64(1<<uint(subBits))-1))]
				if entry < 0x20000000 {
					nb := int(entry & 15)
					if nb == 0 || bitcnt < nb || outPos >= outLimit {
						return 0, errCorrupt
					}
					dst[outPos] = byte(entry >> 8)
					outPos++
					bitbuf >>= uint(nb)
					bitcnt -= nb
					continue
				}
			}
			nb := int(entry & 15)
			if nb == 0 || bitcnt < nb {
				return 0, errCorrupt
			}
			bitbuf >>= uint(nb)
			bitcnt -= nb
			if (entry & 0x40000000) != 0 {
				break
			}

			leb := int((entry >> 4) & 15)
			if bitcnt < leb+28 {
				refill()
			}
			if bitcnt < leb {
				return 0, errCorrupt
			}
			mlen := int((entry>>8)&0x1fffff) + int(bitbuf&(uint64(1<<uint(leb))-1))
			bitbuf >>= uint(leb)
			bitcnt -= leb

			de := dTab[bitbuf&dMask]
			if (de & 0x80000000) != 0 {
				subBase := int((de >> 8) & 0x1fffff)
				subBits := int((de >> 4) & 15)
				de = dTab[subBase+int((bitbuf>>uint(dBits))&(uint64(1<<uint(subBits))-1))]
			}
			dnb := int(de & 15)
			deb := int((de >> 4) & 15)
			if dnb == 0 {
				return 0, errCorrupt
			}
			if bitcnt < dnb+deb {
				refill()
				if bitcnt < dnb+deb {
					return 0, errCorrupt
				}
			}
			bitbuf >>= uint(dnb)
			dist := int((de>>8)&0x1fffff) + int(bitbuf&(uint64(1<<uint(deb))-1))
			bitbuf >>= uint(deb)
			bitcnt -= dnb + deb

			if dist == 0 || dist > outPos || outPos+mlen > outLimit {
				return 0, errCorrupt
			}
			if dist >= 8 && outPos+mlen+8 <= len(dst) {
				srcBase := outPos - dist
				for copied := 0; copied < mlen; copied += 8 {
					w := binary.LittleEndian.Uint64(dst[srcBase+copied:])
					binary.LittleEndian.PutUint64(dst[outPos+copied:], w)
				}
			} else if dist == 1 {
				b := dst[outPos-1]
				for k := 0; k < mlen; k++ {
					dst[outPos+k] = b
				}
			} else {
				for k := 0; k < mlen; k++ {
					dst[outPos+k] = dst[outPos-dist+k]
				}
			}
			outPos += mlen
		}
	}
	return outPos, nil
}
