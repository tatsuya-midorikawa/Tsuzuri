package main

import "bytes"

const (
	distInf      int32 = 0x7fffffff
	ssspQueries  int   = 16
	bidirQueries int   = 64
)

type idSlot struct {
	key int32
	val int32
}

type Graph struct {
	numNodes int
	numEdges int
	idx2id   []int32
	idSlots  []idSlot
	idMask   uint32
	idShift  uint32
	fwdHead  []uint32
	fwdEdges []uint64
	revHead  []uint32
	revEdges []uint64
}

type Scratch struct {
	dist   []int32
	prev   []int32
	stateF []uint64
	stateB []uint64
	prevF  []int32
	prevB  []int32
	epoch  uint32
	heapA  []uint64
	heapB  []uint64
	route  []int32
}

func fnv1a(h, v uint32) uint32 {
	return (h ^ v) * 16777619
}

func packKey(dist int32, node int) uint64 {
	return (uint64(uint32(dist)) << 32) | uint64(uint32(node))
}

func packEdge(dst int, w int32) uint64 {
	return (uint64(uint32(w)) << 32) | uint64(uint32(dst))
}

func growIDTable(old []idSlot, mask uint32, shift uint32) ([]idSlot, uint32, uint32) {
	nextLog2 := (32 - shift) + 1
	cap := uint32(1) << nextLog2
	nextMask := cap - 1
	nextShift := 32 - nextLog2
	next := make([]idSlot, cap)
	for i := range next {
		next[i].val = -1
	}
	for _, s := range old {
		if s.val >= 0 {
			pos := ((uint32(s.key) * 0x9E3779B9) >> nextShift) & nextMask
			for next[pos].val >= 0 {
				pos = (pos + 1) & nextMask
			}
			next[pos] = s
		}
	}
	return next, nextMask, nextShift
}

func internNode(slots []idSlot, mask, shift uint32, key, nextID int32) (int, bool) {
	pos := ((uint32(key) * 0x9E3779B9) >> shift) & mask
	for {
		s := slots[pos&mask]
		if s.val < 0 {
			slots[pos&mask] = idSlot{key: key, val: nextID}
			return int(nextID), true
		}
		if s.key == key {
			return int(s.val), false
		}
		pos = (pos + 1) & mask
	}
}

func buildGraph(csv []byte) *Graph {
	n := len(csv)
	estEdges := 32
	if n > 64 {
		estEdges = (n-46)/32 + 32
	}
	var log2 uint32 = 6
	for (int(1) << log2) < estEdges*2 {
		log2++
	}
	initCap := uint32(1) << log2
	idSlots := make([]idSlot, initCap)
	for i := range idSlots {
		idSlots[i].val = -1
	}
	idMask := initCap - 1
	idShift := 32 - log2

	idx2id := make([]int32, 0, estEdges)
	fwdDeg := make([]uint32, 0, estEdges)
	revDeg := make([]uint32, 0, estEdges)
	rawUV := make([]uint64, 0, estEdges)
	rawW := make([]int32, 0, estEdges)

	p := n
	if nl0 := bytes.IndexByte(csv, '\n'); nl0 >= 0 {
		p = nl0 + 1
	}

	for p < n {
		for p < n && csv[p] <= 32 {
			p++
		}
		if p >= n {
			break
		}
		for csv[p] != ',' {
			p++
		}
		p++
		for csv[p] != ',' {
			p++
		}
		p++
		var sID int32
		for csv[p] != ',' {
			sID = sID*10 + int32(csv[p]-'0')
			p++
		}
		p++
		var eID int32
		for csv[p] != ',' {
			eID = eID*10 + int32(csv[p]-'0')
			p++
		}
		p++
		for csv[p] != ',' {
			p++
		}
		p++
		var w int32
		place := 2
		for p < n {
			b := csv[p]
			if b <= 32 {
				break
			}
			p++
			if b == '.' {
				for p < n && csv[p] > 32 {
					if place > 0 {
						w = w*10 + int32(csv[p]-'0')
						place--
					}
					p++
				}
				break
			}
			w = w*10 + int32(b-'0')
		}
		if place == 2 {
			w *= 100
		} else if place == 1 {
			w *= 10
		}

		if (len(idx2id)+2)*2 >= len(idSlots) {
			idSlots, idMask, idShift = growIDTable(idSlots, idMask, idShift)
		}
		u, insU := internNode(idSlots, idMask, idShift, sID, int32(len(idx2id)))
		if insU {
			idx2id = append(idx2id, sID)
			fwdDeg = append(fwdDeg, 0)
			revDeg = append(revDeg, 0)
		}
		v, insV := internNode(idSlots, idMask, idShift, eID, int32(len(idx2id)))
		if insV {
			idx2id = append(idx2id, eID)
			fwdDeg = append(fwdDeg, 0)
			revDeg = append(revDeg, 0)
		}
		fwdDeg[u]++
		revDeg[v]++
		rawUV = append(rawUV, (uint64(uint32(u))<<32)|uint64(uint32(v)))
		rawW = append(rawW, w)
	}

	vCnt := len(idx2id)
	eCnt := len(rawUV)
	fwdHead := make([]uint32, vCnt+1)
	revHead := make([]uint32, vCnt+1)
	fCur := make([]uint32, vCnt+1)
	rCur := make([]uint32, vCnt+1)

	var fOff, rOff uint32
	for i := 0; i < vCnt; i++ {
		fwdHead[i] = fOff
		fCur[i] = fOff
		fOff += fwdDeg[i]
		revHead[i] = rOff
		rCur[i] = rOff
		rOff += revDeg[i]
	}
	fwdHead[vCnt] = fOff
	revHead[vCnt] = rOff

	fwdEdges := make([]uint64, eCnt)
	revEdges := make([]uint64, eCnt)
	for i := 0; i < eCnt; i++ {
		uv := rawUV[i]
		wt := rawW[i]
		u := int(uv >> 32)
		v := int(uint32(uv))
		fp := fCur[u]
		fCur[u]++
		fwdEdges[fp] = packEdge(v, wt)
		rp := rCur[v]
		rCur[v]++
		revEdges[rp] = packEdge(u, wt)
	}

	return &Graph{
		numNodes: vCnt,
		numEdges: eCnt,
		idx2id:   idx2id,
		idSlots:  idSlots,
		idMask:   idMask,
		idShift:  idShift,
		fwdHead:  fwdHead,
		fwdEdges: fwdEdges,
		revHead:  revHead,
		revEdges: revEdges,
	}
}

func (g *Graph) findNode(key int32) int {
	if g.numNodes == 0 {
		return -1
	}
	slots := g.idSlots
	mask := g.idMask
	pos := ((uint32(key) * 0x9E3779B9) >> g.idShift) & mask
	for {
		s := slots[pos&mask]
		if s.val < 0 {
			return -1
		}
		if s.key == key {
			return int(s.val)
		}
		pos = (pos + 1) & mask
	}
}

func (g *Graph) checksum() uint32 {
	var h uint32 = 0x811c9dc5
	h = fnv1a(h, uint32(g.numNodes))
	h = fnv1a(h, uint32(g.numEdges))
	for u := 0; u < g.numNodes; u++ {
		beg := g.fwdHead[u]
		fin := g.fwdHead[u+1]
		var wSum uint32
		for _, e := range g.fwdEdges[beg:fin] {
			wSum += uint32(e >> 32)
		}
		h = fnv1a(h, uint32(g.idx2id[u]))
		h = fnv1a(h, fin-beg)
		h = fnv1a(h, wSum)
	}
	return h
}

func newScratch(g *Graph) *Scratch {
	v := g.numNodes
	if v < 1 {
		v = 1
	}
	hcap := g.numEdges + 16
	if hcap < 64 {
		hcap = 64
	}
	return &Scratch{
		dist:   make([]int32, v),
		prev:   make([]int32, v),
		stateF: make([]uint64, v),
		stateB: make([]uint64, v),
		prevF:  make([]int32, v),
		prevB:  make([]int32, v),
		heapA:  make([]uint64, hcap),
		heapB:  make([]uint64, hcap),
		route:  make([]int32, v),
	}
}

func siftUp(data []uint64, i int, key uint64) {
	for i > 0 {
		p := (i - 1) >> 2
		pv := data[p]
		if key >= pv {
			break
		}
		data[i] = pv
		i = p
	}
	data[i] = key
}

//go:noinline
func siftDownTail(data []uint64, newLen, i int, moved uint64) {
	c0 := (i << 2) + 1
	if c0 < newLen {
		bestI := c0
		bestV := data[c0]
		for c := c0 + 1; c < newLen; c++ {
			if data[c] < bestV {
				bestV = data[c]
				bestI = c
			}
		}
		if moved > bestV {
			data[i] = bestV
			i = bestI
		}
	}
	data[i] = moved
}

func siftDown(data []uint64, newLen int) uint64 {
	top := data[0]
	if newLen > 0 {
		moved := data[newLen]
		i := 0
		for (i<<2)+4 <= newLen {
			c0 := (i << 2) + 1
			ch := data[c0 : c0+4 : c0+4]
			m01V, m01I := ch[0], c0
			if ch[1] < m01V {
				m01V, m01I = ch[1], c0+1
			}
			m23V, m23I := ch[2], c0+2
			if ch[3] < m23V {
				m23V, m23I = ch[3], c0+3
			}
			if m23V < m01V {
				m01V, m01I = m23V, m23I
			}
			if moved <= m01V {
				data[i] = moved
				return top
			}
			data[i] = m01V
			i = m01I
		}
		siftDownTail(data, newLen, i, moved)
	}
	return top
}

func ssspCore(head []uint32, edges []uint64, dist []int32, prev []int32, heap []uint64, src int) int32 {
	for i := range dist {
		dist[i] = distInf
	}
	dist[src] = 0
	prev[src] = -1
	heap[0] = packKey(0, src)
	hlen := 1
	var visited int32

	for hlen > 0 {
		hlen--
		top := siftDown(heap, hlen)
		d := int32(top >> 32)
		u := int(uint32(top))
		if d > dist[u] {
			continue
		}
		visited++
		beg := head[u]
		fin := head[u+1]
		for _, e := range edges[beg:fin] {
			to := int(uint32(e))
			nd := d + int32(e>>32)
			if nd < dist[to] {
				dist[to] = nd
				prev[to] = int32(u)
				siftUp(heap, hlen, packKey(nd, to))
				hlen++
			}
		}
	}
	return visited
}

func extractSsspRoute(ids, prev []int32, src, dst int, outRoute []int32) int {
	n := 0
	cur := int32(dst)
	for cur >= 0 {
		cu := int(cur)
		outRoute[n] = ids[cu]
		n++
		if cu == src {
			break
		}
		cur = prev[cu]
	}
	for lo, hi := 0, n-1; lo < hi; lo, hi = lo+1, hi-1 {
		outRoute[lo], outRoute[hi] = outRoute[hi], outRoute[lo]
	}
	return n
}

func querySssp(g *Graph, sc *Scratch, srcID, dstID int32) (int32, int32, int) {
	s := g.findNode(srcID)
	t := g.findNode(dstID)
	if s < 0 || t < 0 {
		return -1, 0, 0
	}
	vis := ssspCore(g.fwdHead, g.fwdEdges, sc.dist[:g.numNodes], sc.prev[:g.numNodes], sc.heapA, s)
	ans := sc.dist[t]
	if ans == distInf {
		return -1, vis, 0
	}
	return ans, vis, extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route)
}

func runSsspBatch(g *Graph, sc *Scratch) (int64, uint32, int) {
	vCnt := g.numNodes
	if vCnt == 0 {
		return 0, 0x811c9dc5, 0
	}
	var h uint32 = 0x811c9dc5
	var totalVis int64
	routeAcc := 0

	for q := 0; q < ssspQueries; q++ {
		s := (q*997 + 17) % vCnt
		t := (q*2027 + 521) % vCnt
		vis := ssspCore(g.fwdHead, g.fwdEdges, sc.dist[:vCnt], sc.prev[:vCnt], sc.heapA, s)
		d := sc.dist[t]
		totalVis += int64(vis)
		h = fnv1a(h, uint32(vis))
		if d < distInf {
			h = fnv1a(h, uint32(d))
			routeAcc += extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route)
		} else {
			h = fnv1a(h, 0xffffffff)
		}
	}
	return totalVis, h, routeAcc
}

func bidirCore(g *Graph, stF, stB []uint64, pf, pb []int32, hf, hb []uint64, ep uint32, s, t int) (int32, int) {
	ep64 := uint64(ep) << 32
	stF[s] = ep64
	pf[s] = -1
	stB[t] = ep64
	pb[t] = -1

	hf[0] = packKey(0, s)
	hb[0] = packKey(0, t)
	lenF, lenB := 1, 1

	fHead, fEdges := g.fwdHead, g.fwdEdges
	rHead, rEdges := g.revHead, g.revEdges

	mu := int64(distInf)
	meet := -1

	for lenF > 0 && lenB > 0 {
		for lenF > 0 {
			top := hf[0]
			if uint32(top>>32) <= uint32(stF[uint32(top)]) {
				break
			}
			lenF--
			_ = siftDown(hf, lenF)
		}
		if lenF == 0 {
			break
		}
		for lenB > 0 {
			top := hb[0]
			if uint32(top>>32) <= uint32(stB[uint32(top)]) {
				break
			}
			lenB--
			_ = siftDown(hb, lenB)
		}
		if lenB == 0 {
			break
		}

		topF := int64(hf[0] >> 32)
		topB := int64(hb[0] >> 32)
		if topF+topB >= mu {
			break
		}

		if topF <= topB {
			lenF--
			top := siftDown(hf, lenF)
			d := int32(top >> 32)
			u := int(uint32(top))
			for _, e := range fEdges[fHead[u]:fHead[u+1]] {
				to := int(uint32(e))
				nd := d + int32(e>>32)
				rawF := stF[to]
				curF := distInf
				if (rawF & 0xffffffff00000000) == ep64 {
					curF = int32(uint32(rawF))
				}
				if nd < curF {
					stF[to] = ep64 | uint64(uint32(nd))
					pf[to] = int32(u)
					siftUp(hf, lenF, packKey(nd, to))
					lenF++
					rawB := stB[to]
					if (rawB & 0xffffffff00000000) == ep64 {
						cand := int64(nd) + int64(uint32(rawB))
						if cand < mu {
							mu = cand
							meet = to
						}
					}
				}
			}
		} else {
			lenB--
			top := siftDown(hb, lenB)
			d := int32(top >> 32)
			u := int(uint32(top))
			for _, e := range rEdges[rHead[u]:rHead[u+1]] {
				frm := int(uint32(e))
				nd := d + int32(e>>32)
				rawB := stB[frm]
				curB := distInf
				if (rawB & 0xffffffff00000000) == ep64 {
					curB = int32(uint32(rawB))
				}
				if nd < curB {
					stB[frm] = ep64 | uint64(uint32(nd))
					pb[frm] = int32(u)
					siftUp(hb, lenB, packKey(nd, frm))
					lenB++
					rawF := stF[frm]
					if (rawF & 0xffffffff00000000) == ep64 {
						cand := int64(uint32(rawF)) + int64(nd)
						if cand < mu {
							mu = cand
							meet = frm
						}
					}
				}
			}
		}
	}
	if meet < 0 {
		return -1, -1
	}
	return int32(mu), meet
}

func stitchBidirRoute(ids, pf, pb []int32, meet int, outRoute []int32) int {
	n := 0
	for cur := int32(meet); cur >= 0; cur = pf[cur] {
		outRoute[n] = ids[cur]
		n++
	}
	for lo, hi := 0, n-1; lo < hi; lo, hi = lo+1, hi-1 {
		outRoute[lo], outRoute[hi] = outRoute[hi], outRoute[lo]
	}
	for cur := pb[meet]; cur >= 0; cur = pb[cur] {
		outRoute[n] = ids[cur]
		n++
	}
	return n
}

func bumpEpoch(sc *Scratch) uint32 {
	sc.epoch++
	if sc.epoch == 0 {
		clear(sc.stateF)
		clear(sc.stateB)
		sc.epoch = 1
	}
	return sc.epoch
}

func queryBidir(g *Graph, sc *Scratch, srcID, dstID int32) (int32, int) {
	s := g.findNode(srcID)
	t := g.findNode(dstID)
	if s < 0 || t < 0 {
		return -1, 0
	}
	if s == t {
		sc.route[0] = srcID
		return 0, 1
	}
	ep := bumpEpoch(sc)
	ans, meet := bidirCore(g, sc.stateF, sc.stateB, sc.prevF, sc.prevB, sc.heapA, sc.heapB, ep, s, t)
	if ans < 0 {
		return -1, 0
	}
	return ans, stitchBidirRoute(g.idx2id, sc.prevF, sc.prevB, meet, sc.route)
}

func runBidirBatch(g *Graph, sc *Scratch) (int64, uint32, int) {
	vCnt := g.numNodes
	if vCnt == 0 {
		return 0, 0x811c9dc5, 0
	}
	var h uint32 = 0x811c9dc5
	var reachable int64
	routeAcc := 0

	for q := 0; q < bidirQueries; q++ {
		s := (q*613 + 7) % vCnt
		t := (q*1493 + 311) % vCnt
		if s == t {
			sc.route[0] = g.idx2id[s]
			reachable++
			routeAcc++
			h = fnv1a(h, 0)
		} else {
			ep := bumpEpoch(sc)
			ans, meet := bidirCore(g, sc.stateF, sc.stateB, sc.prevF, sc.prevB, sc.heapA, sc.heapB, ep, s, t)
			if ans >= 0 {
				reachable++
				h = fnv1a(h, uint32(ans))
				routeAcc += stitchBidirRoute(g.idx2id, sc.prevF, sc.prevB, meet, sc.route)
			} else {
				h = fnv1a(h, 0xffffffff)
			}
		}
	}
	return reachable, h, routeAcc
}
