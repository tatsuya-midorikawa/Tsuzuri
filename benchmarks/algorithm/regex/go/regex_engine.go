package main

import "bytes"

const (
	MaxGroups    = 16
	maxLits      = 16
	maxLitLen    = 32
	dfaCap       = 256
	dfaTableSize = dfaCap * 256
	dfaMask      = dfaTableSize - 1

	assertBOL     uint8 = 1
	assertEOL     uint8 = 2
	assertWord    uint8 = 4
	assertNotWord uint8 = 8
	assertBOS     uint8 = 16
	assertEOS     uint8 = 32

	opMatch  uint8 = 0
	opByte   uint8 = 1
	opClass  uint8 = 2
	opSplit  uint8 = 3
	opJmp    uint8 = 4
	opSave   uint8 = 5
	opAssert uint8 = 6

	preNone       uint8 = 0
	preExactLit   uint8 = 1
	preMultiLit   uint8 = 2
	preFixedInner uint8 = 3

	dfaUncompiled int32 = -1
	dfaDead       int32 = -2
	dfaStopMatch  int32 = -3
	dfaOverflow   int32 = -4
	dfaMatchBase  int32 = 0x10000
)

var wordTable [256]bool

func init() {
	for c := byte('0'); c <= '9'; c++ {
		wordTable[c] = true
	}
	for c := byte('A'); c <= 'Z'; c++ {
		wordTable[c] = true
	}
	for c := byte('a'); c <= 'z'; c++ {
		wordTable[c] = true
	}
	wordTable['_'] = true
}

func isWord(b byte) bool { return wordTable[b] }

type bitmap [4]uint64

func bmSet(bm *bitmap, c byte)         { bm[c>>6] |= 1 << (c & 63) }
func bmTest(bm *bitmap, c byte) bool   { return ((bm[c>>6] >> (c & 63)) & 1) != 0 }
func bmInvert(bm *bitmap)              { bm[0], bm[1], bm[2], bm[3] = ^bm[0], ^bm[1], ^bm[2], ^bm[3] }
func addByteCi(bm *bitmap, c byte, ci bool) {
	bmSet(bm, c)
	if ci {
		if c >= 'a' && c <= 'z' {
			bmSet(bm, c-32)
		} else if c >= 'A' && c <= 'Z' {
			bmSet(bm, c+32)
		}
	}
}

func fillShorthand(bm *bitmap, esc byte) {
	var tmp bitmap
	switch esc | 32 {
	case 'd':
		for c := byte('0'); c <= '9'; c++ {
			bmSet(&tmp, c)
		}
	case 'w':
		for c := byte('a'); c <= 'z'; c++ {
			bmSet(&tmp, c)
		}
		for c := byte('A'); c <= 'Z'; c++ {
			bmSet(&tmp, c)
		}
		for c := byte('0'); c <= '9'; c++ {
			bmSet(&tmp, c)
		}
		bmSet(&tmp, '_')
	case 's':
		for _, c := range []byte{' ', '\t', '\n', '\r', '\f', '\v'} {
			bmSet(&tmp, c)
		}
	}
	if esc >= 'A' && esc <= 'Z' {
		bmInvert(&tmp)
	}
	for i := 0; i < 4; i++ {
		bm[i] |= tmp[i]
	}
}

func hexVal(c byte) int {
	switch {
	case c >= '0' && c <= '9':
		return int(c - '0')
	case c >= 'a' && c <= 'f':
		return int(c - 'a' + 10)
	case c >= 'A' && c <= 'F':
		return int(c - 'A' + 10)
	default:
		return -1
	}
}

const (
	astEmpty uint8 = iota
	astByte
	astClass
	astAssert
	astConcat
	astAlt
	astRepeat
	astGroup
)

type astNode struct {
	kind   uint8
	bval   byte
	greedy bool
	gid    int
	rmin   int
	rmax   int
	cstart int
	ccount int
}

type parser struct {
	pat      []byte
	pos      int
	ci       bool
	groups   int
	nodes    []astNode
	children []int
	classes  []bitmap
}

func (p *parser) pushNode(n astNode) int {
	id := len(p.nodes)
	p.nodes = append(p.nodes, n)
	return id
}

func (p *parser) pushClass(bm bitmap) int {
	cid := len(p.classes)
	p.classes = append(p.classes, bm)
	return p.pushNode(astNode{kind: astClass, gid: cid})
}

func (p *parser) parseEscape() (byte, bool) {
	if p.pos >= len(p.pat) {
		return '\\', false
	}
	c := p.pat[p.pos]
	p.pos++
	switch c {
	case 'n':
		return '\n', false
	case 'r':
		return '\r', false
	case 't':
		return '\t', false
	case 'f':
		return '\f', false
	case 'v':
		return '\v', false
	case 'd', 'D', 'w', 'W', 's', 'S':
		return c, true
	case 'x':
		if p.pos+2 <= len(p.pat) {
			hi, lo := hexVal(p.pat[p.pos]), hexVal(p.pat[p.pos+1])
			if hi >= 0 && lo >= 0 {
				p.pos += 2
				return byte((hi << 4) | lo), false
			}
		}
		return 'x', false
	default:
		return c, false
	}
}

func (p *parser) parseClass() int {
	var bm bitmap
	neg := false
	if p.pos < len(p.pat) && p.pat[p.pos] == '^' {
		neg = true
		p.pos++
	}
	first, havePrev := true, false
	var prevB byte
	for p.pos < len(p.pat) {
		c := p.pat[p.pos]
		if c == ']' && !first {
			p.pos++
			break
		}
		first = false
		if c == '-' && havePrev && p.pos+1 < len(p.pat) && p.pat[p.pos+1] != ']' {
			p.pos++
			var endB byte
			var isSh bool
			if p.pat[p.pos] == '\\' {
				p.pos++
				endB, isSh = p.parseEscape()
			} else {
				endB = p.pat[p.pos]
				p.pos++
			}
			if isSh {
				addByteCi(&bm, '-', p.ci)
				fillShorthand(&bm, endB)
			} else if prevB <= endB {
				for b := int(prevB); b <= int(endB); b++ {
					addByteCi(&bm, byte(b), p.ci)
				}
			}
			havePrev = false
			continue
		}
		p.pos++
		if c == '\\' {
			eb, isSh := p.parseEscape()
			if isSh {
				fillShorthand(&bm, eb)
				havePrev = false
			} else {
				addByteCi(&bm, eb, p.ci)
				prevB = eb
				havePrev = true
			}
		} else {
			addByteCi(&bm, c, p.ci)
			prevB = c
			havePrev = true
		}
	}
	if neg {
		bmInvert(&bm)
	}
	return p.pushClass(bm)
}

func (p *parser) makeByte(b byte) int {
	if p.ci && ((b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z')) {
		var bm bitmap
		addByteCi(&bm, b, true)
		return p.pushClass(bm)
	}
	return p.pushNode(astNode{kind: astByte, bval: b})
}

func (p *parser) parseAtom() int {
	if p.pos >= len(p.pat) {
		return p.pushNode(astNode{kind: astEmpty})
	}
	c := p.pat[p.pos]
	p.pos++
	switch c {
	case '.':
		bm := bitmap{^uint64(0) & ^(uint64(1) << '\n'), ^uint64(0), ^uint64(0), ^uint64(0)}
		return p.pushClass(bm)
	case '^':
		return p.pushNode(astNode{kind: astAssert, bval: assertBOL})
	case '$':
		return p.pushNode(astNode{kind: astAssert, bval: assertEOL})
	case '[':
		return p.parseClass()
	case '(':
		savedCi := p.ci
		isCap := true
		gid := 0
		if p.pos < len(p.pat) && p.pat[p.pos] == '?' {
			p.pos++
			isCap = false
			for p.pos < len(p.pat) && p.pat[p.pos] != ':' && p.pat[p.pos] != ')' {
				if p.pat[p.pos] == 'i' {
					p.ci = true
				}
				p.pos++
			}
			if p.pos < len(p.pat) && p.pat[p.pos] == ')' {
				p.pos++
				p.ci = savedCi
				return p.pushNode(astNode{kind: astEmpty})
			}
			if p.pos < len(p.pat) && p.pat[p.pos] == ':' {
				p.pos++
			}
		} else {
			p.groups++
			gid = p.groups
		}
		inner := p.parseAlt()
		if p.pos < len(p.pat) && p.pat[p.pos] == ')' {
			p.pos++
		}
		p.ci = savedCi
		if !isCap {
			return inner
		}
		return p.pushNode(astNode{kind: astGroup, gid: gid, cstart: inner})
	case '\\':
		if p.pos < len(p.pat) {
			pk := p.pat[p.pos]
			if pk == 'b' || pk == 'B' || pk == 'A' || pk == 'z' {
				p.pos++
				ak := assertEOS
				switch pk {
				case 'b':
					ak = assertWord
				case 'B':
					ak = assertNotWord
				case 'A':
					ak = assertBOS
				}
				return p.pushNode(astNode{kind: astAssert, bval: ak})
			}
		}
		eb, isSh := p.parseEscape()
		if isSh {
			var bm bitmap
			fillShorthand(&bm, eb)
			return p.pushClass(bm)
		}
		return p.makeByte(eb)
	default:
		return p.makeByte(c)
	}
}

func (p *parser) parseQuant() int {
	atom := p.parseAtom()
	if p.pos >= len(p.pat) {
		return atom
	}
	q := p.pat[p.pos]
	rmin, rmax := -1, -2
	switch q {
	case '*':
		rmin, rmax = 0, -1
		p.pos++
	case '+':
		rmin, rmax = 1, -1
		p.pos++
	case '?':
		rmin, rmax = 0, 1
		p.pos++
	case '{':
		cur := p.pos + 1
		m, hasM := 0, false
		for cur < len(p.pat) && p.pat[cur] >= '0' && p.pat[cur] <= '9' {
			m = m*10 + int(p.pat[cur]-'0')
			cur++
			hasM = true
		}
		if hasM && cur < len(p.pat) {
			if p.pat[cur] == '}' {
				rmin, rmax = m, m
				p.pos = cur + 1
			} else if p.pat[cur] == ',' {
				cur++
				n, hasN := 0, false
				for cur < len(p.pat) && p.pat[cur] >= '0' && p.pat[cur] <= '9' {
					n = n*10 + int(p.pat[cur]-'0')
					cur++
					hasN = true
				}
				if cur < len(p.pat) && p.pat[cur] == '}' {
					rmin = m
					if hasN {
						rmax = n
					} else {
						rmax = -1
					}
					p.pos = cur + 1
				}
			}
		}
	}
	if rmin < 0 {
		return atom
	}
	greedy := true
	if p.pos < len(p.pat) && p.pat[p.pos] == '?' {
		greedy = false
		p.pos++
	}
	return p.pushNode(astNode{kind: astRepeat, greedy: greedy, rmin: rmin, rmax: rmax, cstart: atom})
}

func (p *parser) parseConcat() int {
	var items []int
	for p.pos < len(p.pat) && p.pat[p.pos] != '|' && p.pat[p.pos] != ')' {
		sub := p.parseQuant()
		if p.nodes[sub].kind != astEmpty {
			items = append(items, sub)
		}
	}
	if len(items) == 0 {
		return p.pushNode(astNode{kind: astEmpty})
	}
	if len(items) == 1 {
		return items[0]
	}
	cs := len(p.children)
	p.children = append(p.children, items...)
	return p.pushNode(astNode{kind: astConcat, cstart: cs, ccount: len(items)})
}

func (p *parser) parseAlt() int {
	var brs []int
	for {
		brs = append(brs, p.parseConcat())
		if p.pos < len(p.pat) && p.pat[p.pos] == '|' {
			p.pos++
		} else {
			break
		}
	}
	if len(brs) == 1 {
		return brs[0]
	}
	cs := len(p.children)
	p.children = append(p.children, brs...)
	return p.pushNode(astNode{kind: astAlt, cstart: cs, ccount: len(brs)})
}

type nfaInst struct {
	op        uint8
	byteVal   byte
	slotOrCls uint16
	out1      int32
	out2      int32
}

type nfaBuilder struct {
	insts   []nfaInst
	classes *[]bitmap
}

func (b *nfaBuilder) emit(op uint8, o1, o2 int32) int32 {
	id := int32(len(b.insts))
	b.insts = append(b.insts, nfaInst{op: op, out1: o1, out2: o2})
	return id
}

func (b *nfaBuilder) addClass(bm bitmap) uint16 {
	for i, c := range *b.classes {
		if c == bm {
			return uint16(i)
		}
	}
	id := uint16(len(*b.classes))
	*b.classes = append(*b.classes, bm)
	return id
}

func compileAst(p *parser, b *nfaBuilder, id int, rev, saves bool) (int32, int32) {
	n := p.nodes[id]
	switch n.kind {
	case astEmpty:
		s := b.emit(opJmp, -1, -1)
		return s, s
	case astByte:
		s := b.emit(opByte, -1, -1)
		b.insts[s].byteVal = n.bval
		return s, s
	case astClass:
		cid := b.addClass(p.classes[n.gid])
		s := b.emit(opClass, -1, -1)
		b.insts[s].slotOrCls = cid
		return s, s
	case astAssert:
		if rev {
			s := b.emit(opJmp, -1, -1)
			return s, s
		}
		s := b.emit(opAssert, -1, -1)
		b.insts[s].byteVal = n.bval
		return s, s
	case astGroup:
		is, ie := compileAst(p, b, n.cstart, rev, saves)
		if !saves || rev || n.gid >= MaxGroups {
			return is, ie
		}
		so := b.emit(opSave, is, -1)
		b.insts[so].slotOrCls = uint16(2 * n.gid)
		sc := b.emit(opSave, -1, -1)
		b.insts[sc].slotOrCls = uint16(2*n.gid + 1)
		b.insts[ie].out1 = sc
		return so, sc
	case astConcat:
		cnt := n.ccount
		first := 0
		if rev {
			first = cnt - 1
		}
		cs, ce := compileAst(p, b, p.children[n.cstart+first], rev, saves)
		for k := 1; k < cnt; k++ {
			idx := k
			if rev {
				idx = cnt - 1 - k
			}
			ns, ne := compileAst(p, b, p.children[n.cstart+idx], rev, saves)
			b.insts[ce].out1 = ns
			ce = ne
		}
		return cs, ce
	case astAlt:
		cnt := n.ccount
		endJ := b.emit(opJmp, -1, -1)
		curS, le := compileAst(p, b, p.children[n.cstart+cnt-1], rev, saves)
		b.insts[le].out1 = endJ
		for k := cnt - 2; k >= 0; k-- {
			bs, be := compileAst(p, b, p.children[n.cstart+k], rev, saves)
			b.insts[be].out1 = endJ
			curS = b.emit(opSplit, bs, curS)
		}
		return curS, endJ
	case astRepeat:
		gr := rev || n.greedy
		if n.rmax == 0 {
			s := b.emit(opJmp, -1, -1)
			return s, s
		}
		accS, accE := int32(-1), int32(-1)
		for i := 0; i < n.rmin; i++ {
			fs, fe := compileAst(p, b, n.cstart, rev, saves)
			if accS < 0 {
				accS, accE = fs, fe
			} else {
				b.insts[accE].out1 = fs
				accE = fe
			}
		}
		if n.rmax < 0 {
			endJ := b.emit(opJmp, -1, -1)
			bs, be := compileAst(p, b, n.cstart, rev, saves)
			var sp int32
			if gr {
				sp = b.emit(opSplit, bs, endJ)
			} else {
				sp = b.emit(opSplit, endJ, bs)
			}
			b.insts[be].out1 = sp
			if accS < 0 {
				return sp, endJ
			}
			b.insts[accE].out1 = sp
			return accS, endJ
		}
		for i := n.rmin; i < n.rmax; i++ {
			endJ := b.emit(opJmp, -1, -1)
			bs, be := compileAst(p, b, n.cstart, rev, saves)
			var sp int32
			if gr {
				sp = b.emit(opSplit, bs, endJ)
			} else {
				sp = b.emit(opSplit, endJ, bs)
			}
			b.insts[be].out1 = endJ
			if accS < 0 {
				accS, accE = sp, endJ
			} else {
				b.insts[accE].out1 = sp
				accE = endJ
			}
		}
		return accS, accE
	}
	s := b.emit(opJmp, -1, -1)
	return s, s
}

func astHasAssertions(p *parser, id int) bool {
	n := p.nodes[id]
	switch n.kind {
	case astAssert:
		return true
	case astGroup, astRepeat:
		return astHasAssertions(p, n.cstart)
	case astConcat, astAlt:
		for i := 0; i < n.ccount; i++ {
			if astHasAssertions(p, p.children[n.cstart+i]) {
				return true
			}
		}
	}
	return false
}

func astLenBounds(p *parser, id int) (int, int) {
	n := p.nodes[id]
	switch n.kind {
	case astEmpty, astAssert:
		return 0, 0
	case astByte, astClass:
		return 1, 1
	case astGroup:
		return astLenBounds(p, n.cstart)
	case astRepeat:
		cmin, cmax := astLenBounds(p, n.cstart)
		if n.rmax < 0 || cmax < 0 {
			return cmin * n.rmin, -1
		}
		return cmin * n.rmin, cmax * n.rmax
	case astConcat:
		smin, smax := 0, 0
		for i := 0; i < n.ccount; i++ {
			cmin, cmax := astLenBounds(p, p.children[n.cstart+i])
			smin += cmin
			if smax < 0 || cmax < 0 {
				smax = -1
			} else {
				smax += cmax
			}
		}
		return smin, smax
	case astAlt:
		bmin, bmax := 0x7fffffff, 0
		for i := 0; i < n.ccount; i++ {
			cmin, cmax := astLenBounds(p, p.children[n.cstart+i])
			if cmin < bmin {
				bmin = cmin
			}
			if bmax < 0 || cmax < 0 {
				bmax = -1
			} else if cmax > bmax {
				bmax = cmax
			}
		}
		return bmin, bmax
	}
	return 0, -1
}

func extractExact(p *parser, id int, out *[]byte) bool {
	n := p.nodes[id]
	switch n.kind {
	case astGroup:
		return extractExact(p, n.cstart, out)
	case astByte:
		if len(*out) >= maxLitLen {
			return false
		}
		*out = append(*out, n.bval)
		return true
	case astConcat:
		for i := 0; i < n.ccount; i++ {
			if !extractExact(p, p.children[n.cstart+i], out) {
				return false
			}
		}
		return true
	}
	return false
}

type Regex struct {
	numGroups     int
	hasAssertions bool
	startBol      bool
	vmInsts       []nfaInst
	vmStart       int32
	fwdInsts      []nfaInst
	fwdStart      int32
	revInsts      []nfaInst
	revStart      int32
	classes       []bitmap
	byteCls       [256]uint8
	clsRep        [256]byte
	preMode       uint8
	wordLeft      bool
	wordRight     bool
	lits          [][]byte
	fixedOffset   int
	teddyM0       [256]uint8
	teddyM1       [256]uint8
	teddyTwoByte  bool
	startRanges   int
	srLo0, srSp0  byte
	srLo1, srSp1  byte
	onepassOk     bool
	onepassTable  []uint64
	onepassHasM   []uint8
	onepassWins   []uint8
	onepassSaves  []uint32
}

type lazyDfa struct {
	nfaOff     [dfaCap]int
	nfaLen     [dfaCap]int
	nfaPool    []int32
	isMatch    [dfaCap]uint8
	spawnMode  [dfaCap]uint8
	firstMatch [dfaCap]uint8
	stateCount int
	trans      [dfaTableSize]int32
}

func (d *lazyDfa) reset() {
	limit := d.stateCount * 256
	if limit < 256 {
		limit = 256
	}
	for i := 0; i < limit; i++ {
		d.trans[i] = dfaUncompiled
	}
	d.stateCount = 1
	d.nfaPool = d.nfaPool[:0]
}

type Scratch struct {
	fwd         lazyDfa
	rev         lazyDfa
	currStates  []int32
	nextStates  []int32
	visited     []uint32
	visitGen    uint32
	vmCurrSlots []int
	vmNextSlots []int
}

func NewScratch(re *Regex) *Scratch {
	maxNfa := len(re.vmInsts) + len(re.fwdInsts) + len(re.revInsts) + 16
	slots := re.numGroups * 2
	sc := &Scratch{
		currStates:  make([]int32, maxNfa),
		nextStates:  make([]int32, maxNfa),
		visited:     make([]uint32, maxNfa),
		visitGen:    1,
		vmCurrSlots: make([]int, maxNfa*slots),
		vmNextSlots: make([]int, maxNfa*slots),
	}
	sc.fwd.nfaPool = make([]int32, 0, 4096)
	sc.rev.nfaPool = make([]int32, 0, 4096)
	for i := range sc.fwd.trans {
		sc.fwd.trans[i] = dfaUncompiled
		sc.rev.trans[i] = dfaUncompiled
	}
	return sc
}

func (sc *Scratch) bumpGen() uint32 {
	sc.visitGen++
	if sc.visitGen == 0 {
		clear(sc.visited)
		sc.visitGen = 1
	}
	return sc.visitGen
}

func dfaEpsClosure(insts []nfaInst, pc int32, gen uint32, visited []uint32, outList []int32, outCnt *int, trunc bool) bool {
	var stk [256]int32
	sp := 1
	stk[0] = pc
	for sp > 0 {
		sp--
		id := int(stk[sp])
		if visited[id] == gen {
			continue
		}
		visited[id] = gen
		in := insts[id]
		if in.op == opJmp {
			stk[sp] = in.out1
			sp++
		} else if in.op == opSplit {
			stk[sp] = in.out2
			stk[sp+1] = in.out1
			sp += 2
		} else {
			outList[*outCnt] = int32(id)
			*outCnt++
			if in.op == opMatch && trunc {
				return true
			}
		}
	}
	return false
}

func applySaves(packed uint32, pos int, slots []int) {
	for packed != 0 {
		slots[(packed&0xff)-1] = pos
		packed >>= 8
	}
}

func Compile(pat []byte) *Regex {
	p := parser{pat: pat}
	if len(pat) >= 4 && string(pat[:4]) == "(?i)" {
		p.ci = true
		p.pos = 4
	}
	root := p.parseAlt()
	ng := p.groups + 1
	if ng > MaxGroups {
		ng = MaxGroups
	}
	re := &Regex{
		numGroups:     ng,
		hasAssertions: astHasAssertions(&p, root),
	}

	core := root
	for p.nodes[core].kind == astGroup {
		core = p.nodes[core].cstart
	}
	cn := p.nodes[core]

	if cn.kind == astConcat && cn.ccount >= 2 && re.numGroups == 1 {
		f := p.nodes[p.children[cn.cstart]]
		l := p.nodes[p.children[cn.cstart+cn.ccount-1]]
		wl := f.kind == astAssert && f.bval == assertWord
		wr := l.kind == astAssert && l.bval == assertWord
		if wl || wr {
			si, ei := 0, cn.ccount
			if wl {
				si = 1
			}
			if wr {
				ei--
			}
			if ei-si == 1 {
				inner := p.children[cn.cstart+si]
				for p.nodes[inner].kind == astGroup {
					inner = p.nodes[inner].cstart
				}
				var buf []byte
				if extractExact(&p, inner, &buf) && len(buf) >= 1 {
					re.preMode = preExactLit
					re.wordLeft, re.wordRight = wl, wr
					re.lits = [][]byte{buf}
				} else if p.nodes[inner].kind == astAlt && p.nodes[inner].ccount <= maxLits {
					inN := p.nodes[inner]
					all := make([][]byte, 0, inN.ccount)
					ok := true
					for i := 0; i < inN.ccount; i++ {
						var b []byte
						if !extractExact(&p, p.children[inN.cstart+i], &b) || len(b) == 0 {
							ok = false
							break
						}
						all = append(all, b)
					}
					if ok {
						re.preMode = preMultiLit
						re.wordLeft, re.wordRight = wl, wr
						re.lits = all
					}
				}
			}
		}
	}
	if re.preMode == preNone && re.numGroups == 1 && !re.hasAssertions {
		var buf []byte
		if extractExact(&p, core, &buf) && len(buf) >= 1 {
			re.preMode = preExactLit
			re.lits = [][]byte{buf}
		} else if cn.kind == astAlt && cn.ccount <= maxLits {
			all := make([][]byte, 0, cn.ccount)
			ok := true
			for i := 0; i < cn.ccount; i++ {
				var b []byte
				if !extractExact(&p, p.children[cn.cstart+i], &b) || len(b) == 0 {
					ok = false
					break
				}
				all = append(all, b)
			}
			if ok {
				re.preMode = preMultiLit
				re.lits = all
			}
		}
	}
	if re.preMode == preMultiLit {
		minL := 255
		for _, lit := range re.lits {
			if len(lit) < minL {
				minL = len(lit)
			}
		}
		re.teddyTwoByte = minL >= 2
		for i, lit := range re.lits {
			bit := uint8(1 << (i & 7))
			re.teddyM0[lit[0]] |= bit
			if re.teddyTwoByte {
				re.teddyM1[lit[1]] |= bit
			}
		}
	}
	if re.preMode == preNone && cn.kind == astConcat {
		if cn.ccount > 0 && p.nodes[p.children[cn.cstart]].kind == astAssert && p.nodes[p.children[cn.cstart]].bval == assertBOL {
			re.startBol = true
		}
		prefixExact := 0
		var bestLit, curLit []byte
		bestOff, curOff := 0, 0
		for i := 0; i < cn.ccount; i++ {
			cid := p.children[cn.cstart+i]
			sn := p.nodes[cid]
			if sn.kind == astByte && prefixExact >= 0 && len(curLit) < maxLitLen {
				if len(curLit) == 0 {
					curOff = prefixExact
				}
				curLit = append(curLit, sn.bval)
				if len(curLit) > len(bestLit) {
					bestLit = append(bestLit[:0], curLit...)
					bestOff = curOff
				}
				prefixExact++
			} else {
				curLit = curLit[:0]
				cmin, cmax := astLenBounds(&p, cid)
				if prefixExact >= 0 && cmin == cmax && cmax >= 0 && prefixExact+cmax <= 256 {
					prefixExact += cmax
				} else {
					prefixExact = -1
				}
			}
		}
		if len(bestLit) >= 2 || (len(bestLit) == 1 && bestOff == 0) {
			re.preMode = preFixedInner
			re.lits = [][]byte{bestLit}
			re.fixedOffset = bestOff
		}
	}

	bVm := nfaBuilder{classes: &re.classes}
	s0 := bVm.emit(opSave, -1, -1)
	bVm.insts[s0].slotOrCls = 0
	vms, vme := compileAst(&p, &bVm, root, false, true)
	bVm.insts[s0].out1 = vms
	s1 := bVm.emit(opSave, -1, -1)
	bVm.insts[s1].slotOrCls = 1
	bVm.insts[vme].out1 = s1
	mVm := bVm.emit(opMatch, -1, -1)
	bVm.insts[s1].out1 = mVm
	re.vmInsts, re.vmStart = bVm.insts, s0

	bFwd := nfaBuilder{classes: &re.classes}
	fws, fwe := compileAst(&p, &bFwd, root, false, false)
	mFwd := bFwd.emit(opMatch, -1, -1)
	bFwd.insts[fwe].out1 = mFwd
	re.fwdInsts, re.fwdStart = bFwd.insts, fws

	bRev := nfaBuilder{classes: &re.classes}
	rvs, rve := compileAst(&p, &bRev, root, true, false)
	mRev := bRev.emit(opMatch, -1, -1)
	bRev.insts[rve].out1 = mRev
	re.revInsts, re.revStart = bRev.insts, rvs

	var sigLo, sigHi [256]uint64
	bit := 0
	for _, in := range re.fwdInsts {
		if bit >= 128 {
			break
		}
		if in.op == opByte {
			if bit < 64 {
				sigLo[in.byteVal] |= 1 << bit
			} else {
				sigHi[in.byteVal] |= 1 << (bit - 64)
			}
			bit++
		} else if in.op == opClass {
			bm := &re.classes[in.slotOrCls]
			for c := 0; c < 256; c++ {
				if bmTest(bm, byte(c)) {
					if bit < 64 {
						sigLo[c] |= 1 << bit
					} else {
						sigHi[c] |= 1 << (bit - 64)
					}
				}
			}
			bit++
		}
	}
	if bit >= 128 {
		for c := 0; c < 256; c++ {
			re.byteCls[c] = uint8(c)
			re.clsRep[c] = byte(c)
		}
	} else {
		var rlo, rhi [256]uint64
		ncls := 0
		for c := 0; c < 256; c++ {
			found := -1
			for k := 0; k < ncls; k++ {
				if rlo[k] == sigLo[c] && rhi[k] == sigHi[c] {
					found = k
					break
				}
			}
			if found < 0 {
				found = ncls
				ncls++
				rlo[found], rhi[found] = sigLo[c], sigHi[c]
				re.clsRep[found] = byte(c)
			}
			re.byteCls[c] = uint8(found)
		}
	}

	if !re.hasAssertions && len(re.fwdInsts) <= 512 {
		var vis [512]uint32
		var list [512]int32
		cnt := 0
		dfaEpsClosure(re.fwdInsts, re.fwdStart, 1, vis[:], list[:], &cnt, true)
		var active [256]bool
		nullable := false
		for _, st := range list[:cnt] {
			in := re.fwdInsts[st]
			if in.op == opMatch {
				nullable = true
				break
			}
			if in.op == opByte {
				active[in.byteVal] = true
			} else if in.op == opClass {
				bm := &re.classes[in.slotOrCls]
				for c := 0; c < 256; c++ {
					if bmTest(bm, byte(c)) {
						active[c] = true
					}
				}
			}
		}
		if !nullable {
			rcnt := 0
			for c := 0; c < 256; c++ {
				if active[c] {
					s := byte(c)
					for c+1 < 256 && active[c+1] {
						c++
					}
					sp := byte(c) - s
					if rcnt == 0 {
						re.srLo0, re.srSp0, rcnt = s, sp, 1
					} else if rcnt == 1 {
						re.srLo1, re.srSp1, rcnt = s, sp, 2
					} else {
						rcnt = 0
						break
					}
				}
			}
			re.startRanges = rcnt
		}
	}

	if !re.hasAssertions && len(re.vmInsts) > 0 && len(re.vmInsts) <= 256 {
		var entryPcs [128]int32
		var pcToSid [256]int32
		for i := range pcToSid {
			pcToSid[i] = -1
		}
		entryPcs[0] = s0
		pcToSid[s0] = 0
		nst := 1
		ok := true
		for _, in := range re.vmInsts {
			if in.op == opByte || in.op == opClass {
				if in.out1 >= 0 && pcToSid[in.out1] < 0 {
					if nst >= 128 {
						ok = false
						break
					}
					pcToSid[in.out1] = int32(nst)
					entryPcs[nst] = in.out1
					nst++
				}
			}
		}
		if ok {
			tab := make([]uint64, nst*256)
			for i := range tab {
				tab[i] = 0xffff
			}
			hm := make([]uint8, nst)
			mw := make([]uint8, nst)
			ms := make([]uint32, nst)
			var stkPc [256]int32
			var stkCnt [256]int
			var stkSv [256]uint32
			var vis [256]bool
			for sid := 0; sid < nst && ok; sid++ {
				clear(vis[:len(re.vmInsts)])
				stkPc[0], stkCnt[0], stkSv[0] = entryPcs[sid], 0, 0
				sp := 1
				sawCons := false
				base := sid * 256
				for sp > 0 {
					sp--
					pc, scnt, sbits := stkPc[sp], stkCnt[sp], stkSv[sp]
					if vis[pc] {
						ok = false
						break
					}
					vis[pc] = true
					in := re.vmInsts[pc]
					switch in.op {
					case opJmp:
						stkPc[sp], stkCnt[sp], stkSv[sp] = in.out1, scnt, sbits
						sp++
					case opSplit:
						if sp+2 > 256 {
							ok = false
							break
						}
						stkPc[sp], stkCnt[sp], stkSv[sp] = in.out2, scnt, sbits
						stkPc[sp+1], stkCnt[sp+1], stkSv[sp+1] = in.out1, scnt, sbits
						sp += 2
					case opSave:
						if scnt >= 4 {
							ok = false
							break
						}
						nb := sbits | ((uint32(in.slotOrCls) + 1) << (scnt * 8))
						stkPc[sp], stkCnt[sp], stkSv[sp] = in.out1, scnt+1, nb
						sp++
					case opAssert:
						ok = false
					case opMatch:
						hm[sid], ms[sid] = 1, sbits
						if !sawCons {
							mw[sid] = 1
						}
						sp = 0
					case opByte:
						sawCons = true
						c := int(in.byteVal)
						if (tab[base+c] & 0xffff) != 0xffff {
							ok = false
							break
						}
						tab[base+c] = uint64(pcToSid[in.out1]) | (uint64(sbits) << 16)
					case opClass:
						sawCons = true
						bm := &re.classes[in.slotOrCls]
						ent := uint64(pcToSid[in.out1]) | (uint64(sbits) << 16)
						for c := 0; c < 256; c++ {
							if bmTest(bm, byte(c)) {
								if (tab[base+c] & 0xffff) != 0xffff {
									ok = false
									break
								}
								tab[base+c] = ent
							}
						}
					}
					if !ok {
						break
					}
				}
			}
			if ok {
				re.onepassOk = true
				re.onepassTable = tab
				re.onepassHasM = hm
				re.onepassWins = mw
				re.onepassSaves = ms
			}
		}
	}
	return re
}

func (re *Regex) NumGroups() int { return re.numGroups }

func (re *Regex) checkWordBounds(text []byte, s, e int) bool {
	n := len(text)
	if re.wordLeft && ((s > 0 && isWord(text[s-1])) == (s < n && isWord(text[s]))) {
		return false
	}
	if re.wordRight && ((e > 0 && isWord(text[e-1])) == (e < n && isWord(text[e]))) {
		return false
	}
	return true
}

func (re *Regex) verifyMultiLit(text []byte, pos int, bmask uint8) int {
	for i, lit := range re.lits {
		if (bmask & uint8(1<<(i&7))) == 0 {
			continue
		}
		m := len(lit)
		if pos+m <= len(text) && bytes.Equal(text[pos:pos+m], lit) && re.checkWordBounds(text, pos, pos+m) {
			return pos + m
		}
	}
	return -1
}

func (re *Regex) dfaCompileStep(sc *Scratch, isFwd bool, sid int, byteVal byte, trunc bool) int32 {
	gen := sc.bumpGen()
	clsID := re.byteCls[byteVal]
	rep := re.clsRep[clsID]
	insts := re.fwdInsts
	nfaStart := re.fwdStart
	d := &sc.fwd
	if !isFwd {
		insts = re.revInsts
		nfaStart = re.revStart
		d = &sc.rev
	}

	spawnStart := d.spawnMode[sid]
	off, srcLen := d.nfaOff[sid], d.nfaLen[sid]
	outCnt := 0
	hitM := false

	for i := 0; i < srcLen; i++ {
		pc := d.nfaPool[off+i]
		in := insts[pc]
		ok := (in.op == opByte && in.byteVal == rep) || (in.op == opClass && bmTest(&re.classes[in.slotOrCls], rep))
		if ok && dfaEpsClosure(insts, in.out1, gen, sc.visited, sc.nextStates, &outCnt, trunc) {
			hitM = true
			break
		}
	}
	if !hitM && spawnStart != 0 {
		for _, st := range sc.nextStates[:outCnt] {
			if insts[st].op == opMatch {
				hitM = true
				break
			}
		}
		if !hitM {
			dfaEpsClosure(insts, nfaStart, gen, sc.visited, sc.nextStates, &outCnt, trunc)
		}
	}

	firstM := outCnt > 0 && insts[sc.nextStates[0]].op == opMatch
	var filt [512]int32
	fcnt := 0
	var hasM uint8
	for _, st := range sc.nextStates[:outCnt] {
		if insts[st].op == opMatch {
			hasM = 1
		} else if fcnt < 512 {
			filt[fcnt] = st
			fcnt++
		}
	}

	target := -2000
	if firstM {
		target = -1000
	} else if fcnt == 0 {
		if hasM != 0 {
			target = -1000
		}
	} else {
		var nspawn uint8
		if spawnStart != 0 && hasM == 0 {
			nspawn = 1
		}
		found := -1
		for s := 1; s < d.stateCount; s++ {
			if d.nfaLen[s] == fcnt && d.isMatch[s] == hasM && d.spawnMode[s] == nspawn {
				same := true
				po := d.nfaOff[s]
				for k := 0; k < fcnt; k++ {
					if d.nfaPool[po+k] != filt[k] {
						same = false
						break
					}
				}
				if same {
					found = s
					break
				}
			}
		}
		if found >= 0 {
			target = found
		} else if d.stateCount >= dfaCap {
			target = -3000
		} else {
			s := d.stateCount
			d.stateCount++
			d.nfaOff[s] = len(d.nfaPool)
			d.nfaLen[s] = fcnt
			d.nfaPool = append(d.nfaPool, filt[:fcnt]...)
			d.isMatch[s] = hasM
			d.spawnMode[s] = nspawn
			d.firstMatch[s] = 0
			for c := 0; c < 256; c++ {
				d.trans[s*256+c] = dfaUncompiled
			}
			target = s
		}
	}

	var enc int32
	if target == -1000 {
		enc = dfaStopMatch
	} else if target == -2000 {
		enc = dfaDead
	} else if target < 0 {
		enc = dfaOverflow
	} else if d.isMatch[target] != 0 {
		enc = -(dfaMatchBase | int32(target<<8))
	} else {
		enc = int32(target << 8)
	}

	if enc != dfaOverflow {
		base := sid * 256
		for c := 0; c < 256; c++ {
			if re.byteCls[c] == clsID {
				d.trans[base+c] = enc
			}
		}
	}
	return enc
}

func (re *Regex) ensureSeeded(sc *Scratch) {
	if sc.fwd.stateCount > 1 {
		return
	}
	g1 := sc.bumpGen()
	cnt := 0
	dfaEpsClosure(re.fwdInsts, re.fwdStart, g1, sc.visited, sc.nextStates, &cnt, true)
	var fm, hm uint8
	if cnt > 0 && re.fwdInsts[sc.nextStates[0]].op == opMatch {
		fm = 1
	}
	fcnt := 0
	for i := 0; i < cnt; i++ {
		st := sc.nextStates[i]
		if re.fwdInsts[st].op == opMatch {
			hm = 1
		} else {
			sc.currStates[fcnt] = st
			fcnt++
		}
	}
	sc.fwd.stateCount = 3
	sc.fwd.nfaOff[1], sc.fwd.nfaLen[1] = 0, fcnt
	sc.fwd.nfaPool = append(sc.fwd.nfaPool[:0], sc.currStates[:fcnt]...)
	sc.fwd.isMatch[1] = hm
	if hm == 0 {
		sc.fwd.spawnMode[1] = 1
	} else {
		sc.fwd.spawnMode[1] = 0
	}
	sc.fwd.firstMatch[1] = fm

	sc.fwd.nfaOff[2], sc.fwd.nfaLen[2] = fcnt, fcnt
	sc.fwd.nfaPool = append(sc.fwd.nfaPool, sc.currStates[:fcnt]...)
	sc.fwd.isMatch[2], sc.fwd.spawnMode[2], sc.fwd.firstMatch[2] = hm, 0, fm
	for i := 256; i < 768; i++ {
		sc.fwd.trans[i] = dfaUncompiled
	}

	g2 := sc.bumpGen()
	cnt = 0
	dfaEpsClosure(re.revInsts, re.revStart, g2, sc.visited, sc.nextStates, &cnt, false)
	hm, fcnt = 0, 0
	for i := 0; i < cnt; i++ {
		st := sc.nextStates[i]
		if re.revInsts[st].op == opMatch {
			hm = 1
		} else {
			sc.currStates[fcnt] = st
			fcnt++
		}
	}
	sc.rev.stateCount = 2
	sc.rev.nfaOff[1], sc.rev.nfaLen[1] = 0, fcnt
	sc.rev.nfaPool = append(sc.rev.nfaPool[:0], sc.currStates[:fcnt]...)
	sc.rev.isMatch[1], sc.rev.spawnMode[1], sc.rev.firstMatch[1] = hm, 0, 0
	for i := 256; i < 512; i++ {
		sc.rev.trans[i] = dfaUncompiled
	}
}

func (re *Regex) vmAddThread(sc *Scratch, pc int32, text []byte, pos int, gen uint32, slots []int, nslots int, nextCnt *int) bool {
	id := int(pc)
	if sc.visited[id] == gen {
		return false
	}
	sc.visited[id] = gen
	in := re.vmInsts[id]
	switch in.op {
	case opJmp:
		return re.vmAddThread(sc, in.out1, text, pos, gen, slots, nslots, nextCnt)
	case opSplit:
		if re.vmAddThread(sc, in.out1, text, pos, gen, slots, nslots, nextCnt) {
			return true
		}
		return re.vmAddThread(sc, in.out2, text, pos, gen, slots, nslots, nextCnt)
	case opAssert:
		n := len(text)
		ok := false
		switch in.byteVal {
		case assertBOL:
			ok = pos == 0 || text[pos-1] == '\n'
		case assertEOL:
			ok = pos == n || text[pos] == '\n'
		case assertBOS:
			ok = pos == 0
		case assertEOS:
			ok = pos == n
		case assertWord:
			ok = (pos > 0 && isWord(text[pos-1])) != (pos < n && isWord(text[pos]))
		default:
			ok = (pos > 0 && isWord(text[pos-1])) == (pos < n && isWord(text[pos]))
		}
		if !ok {
			return false
		}
		return re.vmAddThread(sc, in.out1, text, pos, gen, slots, nslots, nextCnt)
	case opSave:
		var tmp [MaxGroups * 2]int
		copy(tmp[:nslots], slots[:nslots])
		tmp[in.slotOrCls] = pos
		return re.vmAddThread(sc, in.out1, text, pos, gen, tmp[:nslots], nslots, nextCnt)
	default:
		idx := *nextCnt
		*nextCnt++
		sc.nextStates[idx] = pc
		copy(sc.vmNextSlots[idx*nslots:(idx+1)*nslots], slots[:nslots])
		return in.op == opMatch
	}
}

func (re *Regex) pikevmExec(text []byte, startPos, limitEnd int, anchored bool, sc *Scratch, outSlots []int) bool {
	nslots := re.numGroups * 2
	var initSl [MaxGroups * 2]int
	for i := 0; i < nslots; i++ {
		initSl[i] = -1
		outSlots[i] = -1
	}
	currCnt := 0
	matched := false

	for pos := startPos; pos <= limitEnd; pos++ {
		if pos == startPos {
			g0 := sc.bumpGen()
			scnt := 0
			re.vmAddThread(sc, re.vmStart, text, pos, g0, initSl[:nslots], nslots, &scnt)
			copy(sc.currStates[:scnt], sc.nextStates[:scnt])
			copy(sc.vmCurrSlots[:scnt*nslots], sc.vmNextSlots[:scnt*nslots])
			currCnt = scnt
		}
		hitNow := false
		for i := 0; i < currCnt; i++ {
			if re.vmInsts[sc.currStates[i]].op == opMatch {
				copy(outSlots[:nslots], sc.vmCurrSlots[i*nslots:(i+1)*nslots])
				matched, hitNow = true, true
				break
			}
		}
		if currCnt == 0 && (matched || (anchored && pos > startPos)) {
			break
		}
		if hitNow && currCnt > 0 && re.vmInsts[sc.currStates[0]].op == opMatch {
			break
		}
		if pos == limitEnd {
			break
		}
		b := text[pos]
		gen := sc.bumpGen()
		nextCnt := 0
		stopSpawn := matched
		for i := 0; i < currCnt; i++ {
			pc := sc.currStates[i]
			in := re.vmInsts[pc]
			if in.op == opMatch {
				break
			}
			ok := (in.op == opByte && in.byteVal == b) || (in.op == opClass && bmTest(&re.classes[in.slotOrCls], b))
			if ok {
				var curSl [MaxGroups * 2]int
				copy(curSl[:nslots], sc.vmCurrSlots[i*nslots:(i+1)*nslots])
				if re.vmAddThread(sc, in.out1, text, pos+1, gen, curSl[:nslots], nslots, &nextCnt) {
					stopSpawn = true
					break
				}
			}
		}
		if !anchored && !stopSpawn {
			re.vmAddThread(sc, re.vmStart, text, pos+1, gen, initSl[:nslots], nslots, &nextCnt)
		}
		sc.currStates, sc.nextStates = sc.nextStates, sc.currStates
		sc.vmCurrSlots, sc.vmNextSlots = sc.vmNextSlots, sc.vmCurrSlots
		currCnt = nextCnt
	}
	return matched
}

func (re *Regex) onepassAnchored(text []byte, startPos, limitEnd int, outSlots []int) bool {
	nslots := re.numGroups * 2
	var work [MaxGroups * 2]int
	for i := 0; i < nslots; i++ {
		work[i], outSlots[i] = -1, -1
	}
	work[0] = startPos
	matched := false
	sid := 0
	pos := startPos
	for pos < limitEnd {
		if re.onepassHasM[sid] != 0 {
			copy(outSlots[:nslots], work[:nslots])
			applySaves(re.onepassSaves[sid], pos, outSlots)
			matched = true
			if re.onepassWins[sid] != 0 {
				return true
			}
		}
		entry := re.onepassTable[(sid<<8)|int(text[pos])]
		nextSid := int(entry & 0xffff)
		if nextSid == 0xffff {
			return matched
		}
		saves := uint32(entry >> 16)
		if saves != 0 {
			applySaves(saves, pos, work[:nslots])
		}
		sid = nextSid
		pos++
	}
	if re.onepassHasM[sid] != 0 {
		copy(outSlots[:nslots], work[:nslots])
		applySaves(re.onepassSaves[sid], pos, outSlots)
		matched = true
	}
	return matched
}

func (re *Regex) dfaFindAnchored(text []byte, startPos int, sc *Scratch) int {
	re.ensureSeeded(sc)
	if sc.fwd.firstMatch[2] != 0 {
		return startPos
	}
	lastEnd := -1
	if sc.fwd.isMatch[2] != 0 {
		lastEnd = startPos
	}
	if sc.fwd.nfaLen[2] == 0 {
		return lastEnd
	}
	state := 2 << 8
	p, n := startPos, len(text)
	for p < n {
		next := sc.fwd.trans[(state|int(text[p]))&dfaMask]
		if next >= 0 {
			state = int(next)
			p++
			continue
		}
		if next == dfaUncompiled {
			next = re.dfaCompileStep(sc, true, state>>8, text[p], true)
			if next == dfaOverflow {
				var sl [MaxGroups * 2]int
				if re.pikevmExec(text, startPos, n, true, sc, sl[:]) {
					return sl[1]
				}
				return -1
			}
			if next >= 0 {
				state = int(next)
				p++
				continue
			}
		}
		if next == dfaStopMatch {
			lastEnd = p + 1
			break
		}
		if next == dfaDead {
			break
		}
		lastEnd = p + 1
		state = int(-next) & 0xff00
		p++
	}
	return lastEnd
}

func (re *Regex) FindAt(text []byte, startPos int, sc *Scratch) (int, int, bool) {
	n := len(text)
	if startPos > n {
		return 0, 0, false
	}
	if re.preMode == preExactLit {
		lit := re.lits[0]
		m := len(lit)
		cur := startPos
		for cur+m <= n {
			rel := bytes.Index(text[cur:], lit)
			if rel < 0 {
				return 0, 0, false
			}
			s := cur + rel
			if re.checkWordBounds(text, s, s+m) {
				return s, s + m, true
			}
			cur = s + 1
		}
		return 0, 0, false
	}
	if re.preMode == preMultiLit {
		pos := startPos
		if re.teddyTwoByte && n >= 9 {
			for pos+9 <= n {
				w := text[pos : pos+9]
				m0 := re.teddyM0[w[0]] & re.teddyM1[w[1]]
				m1 := re.teddyM0[w[1]] & re.teddyM1[w[2]]
				m2 := re.teddyM0[w[2]] & re.teddyM1[w[3]]
				m3 := re.teddyM0[w[3]] & re.teddyM1[w[4]]
				m4 := re.teddyM0[w[4]] & re.teddyM1[w[5]]
				m5 := re.teddyM0[w[5]] & re.teddyM1[w[6]]
				m6 := re.teddyM0[w[6]] & re.teddyM1[w[7]]
				m7 := re.teddyM0[w[7]] & re.teddyM1[w[8]]
				if (m0 | m1 | m2 | m3 | m4 | m5 | m6 | m7) != 0 {
					ms := [8]uint8{m0, m1, m2, m3, m4, m5, m6, m7}
					for k, mk := range ms {
						if mk != 0 {
							if ep := re.verifyMultiLit(text, pos+k, mk); ep >= 0 {
								return pos + k, ep, true
							}
						}
					}
				}
				pos += 8
			}
		}
		for pos < n {
			m := re.teddyM0[text[pos]]
			if m != 0 && re.teddyTwoByte {
				if pos+1 >= n {
					break
				}
				m &= re.teddyM1[text[pos+1]]
			}
			if m != 0 {
				if ep := re.verifyMultiLit(text, pos, m); ep >= 0 {
					return pos, ep, true
				}
			}
			pos++
		}
		return 0, 0, false
	}
	if re.preMode == preFixedInner {
		k := re.fixedOffset
		lit := re.lits[0]
		m := len(lit)
		sf := startPos + k
		var sl [MaxGroups * 2]int
		for sf+m <= n {
			rel := bytes.Index(text[sf:], lit)
			if rel < 0 {
				return 0, 0, false
			}
			hit := sf + rel
			cand := hit - k
			if !re.hasAssertions {
				if ep := re.dfaFindAnchored(text, cand, sc); ep >= 0 {
					return cand, ep, true
				}
			} else if re.pikevmExec(text, cand, n, true, sc, sl[:]) {
				return sl[0], sl[1], true
			}
			sf = hit + 1
		}
		return 0, 0, false
	}
	if re.startBol {
		cur := startPos
		var sl [MaxGroups * 2]int
		if cur > 0 && text[cur-1] != '\n' {
			nl := bytes.IndexByte(text[cur:], '\n')
			if nl < 0 {
				return 0, 0, false
			}
			cur += nl + 1
		}
		for cur <= n {
			if re.pikevmExec(text, cur, n, true, sc, sl[:]) {
				return sl[0], sl[1], true
			}
			if cur >= n {
				break
			}
			nl := bytes.IndexByte(text[cur:], '\n')
			if nl < 0 {
				break
			}
			cur += nl + 1
		}
		return 0, 0, false
	}
	if !re.hasAssertions {
		re.ensureSeeded(sc)
		if sc.fwd.firstMatch[1] != 0 {
			return startPos, startPos, true
		}
		lastEnd := -1
		if sc.fwd.isMatch[1] != 0 {
			lastEnd = startPos
		}
		state := 1 << 8
		p := startPos
		sr := re.startRanges
		lo0, sp0, lo1, sp1 := re.srLo0, re.srSp0, re.srLo1, re.srSp1

		for p < n {
			if state == 256 && sr > 0 && lastEnd < 0 {
				if sr == 1 {
					for p+8 <= n {
						w := text[p : p+8]
						if w[0]-lo0 <= sp0 || w[1]-lo0 <= sp0 || w[2]-lo0 <= sp0 || w[3]-lo0 <= sp0 ||
							w[4]-lo0 <= sp0 || w[5]-lo0 <= sp0 || w[6]-lo0 <= sp0 || w[7]-lo0 <= sp0 {
							break
						}
						p += 8
					}
				} else {
					for p+8 <= n {
						w := text[p : p+8]
						if w[0]-lo0 <= sp0 || w[0]-lo1 <= sp1 || w[1]-lo0 <= sp0 || w[1]-lo1 <= sp1 ||
							w[2]-lo0 <= sp0 || w[2]-lo1 <= sp1 || w[3]-lo0 <= sp0 || w[3]-lo1 <= sp1 ||
							w[4]-lo0 <= sp0 || w[4]-lo1 <= sp1 || w[5]-lo0 <= sp0 || w[5]-lo1 <= sp1 ||
							w[6]-lo0 <= sp0 || w[6]-lo1 <= sp1 || w[7]-lo0 <= sp0 || w[7]-lo1 <= sp1 {
							break
						}
						p += 8
					}
				}
			}
			for p < n {
				next := sc.fwd.trans[(state|int(text[p]))&dfaMask]
				if next < 0 {
					break
				}
				state = int(next)
				p++
			}
			if p >= n {
				break
			}
			b := text[p]
			next := sc.fwd.trans[(state|int(b))&dfaMask]
			if next == dfaUncompiled {
				next = re.dfaCompileStep(sc, true, state>>8, b, true)
				if next == dfaOverflow {
					var sl [MaxGroups * 2]int
					if re.pikevmExec(text, startPos, n, false, sc, sl[:]) {
						return sl[0], sl[1], true
					}
					return 0, 0, false
				}
			}
			if next >= 0 {
				state = int(next)
				p++
			} else if next == dfaStopMatch {
				lastEnd = p + 1
				break
			} else if next == dfaDead {
				break
			} else {
				lastEnd = p + 1
				state = int(-next) & 0xff00
				p++
			}
		}
		if lastEnd < 0 {
			return 0, 0, false
		}
		if lastEnd == startPos {
			return startPos, startPos, true
		}

		bestS := startPos
		if sc.rev.isMatch[1] != 0 {
			bestS = lastEnd
		}
		rstate := 1 << 8
		q := lastEnd
		for q > startPos {
			for q > startPos {
				rnext := sc.rev.trans[(rstate|int(text[q-1]))&dfaMask]
				if rnext < 0 {
					break
				}
				rstate = int(rnext)
				q--
			}
			if q <= startPos {
				break
			}
			q--
			rb := text[q]
			rnext := sc.rev.trans[(rstate|int(rb))&dfaMask]
			if rnext == dfaUncompiled {
				rnext = re.dfaCompileStep(sc, false, rstate>>8, rb, false)
				if rnext == dfaOverflow {
					var sl [MaxGroups * 2]int
					re.pikevmExec(text, startPos, lastEnd, false, sc, sl[:])
					return sl[0], sl[1], true
				}
			}
			if rnext >= 0 {
				rstate = int(rnext)
			} else if rnext == dfaDead {
				break
			} else if rnext == dfaStopMatch {
				bestS = q
				break
			} else {
				bestS = q
				rstate = int(-rnext) & 0xff00
			}
		}
		return bestS, lastEnd, true
	}

	var sl [MaxGroups * 2]int
	if re.pikevmExec(text, startPos, n, false, sc, sl[:]) {
		return sl[0], sl[1], true
	}
	return 0, 0, false
}

func (re *Regex) CapturesAt(text []byte, startPos int, sc *Scratch, outSlots []int) bool {
	n := len(text)
	if re.preMode == preFixedInner {
		k := re.fixedOffset
		lit := re.lits[0]
		m := len(lit)
		sf := startPos + k
		for sf+m <= n {
			rel := bytes.Index(text[sf:], lit)
			if rel < 0 {
				return false
			}
			hit := sf + rel
			cand := hit - k
			if re.onepassOk {
				if re.onepassAnchored(text, cand, n, outSlots) {
					return true
				}
			} else if !re.hasAssertions {
				if ep := re.dfaFindAnchored(text, cand, sc); ep >= 0 {
					return re.pikevmExec(text, cand, ep, true, sc, outSlots)
				}
			} else if re.pikevmExec(text, cand, n, true, sc, outSlots) {
				return true
			}
			sf = hit + 1
		}
		return false
	}
	s, e, ok := re.FindAt(text, startPos, sc)
	if !ok {
		return false
	}
	if re.onepassOk {
		return re.onepassAnchored(text, s, e, outSlots)
	}
	return re.pikevmExec(text, s, e, true, sc, outSlots)
}

func (re *Regex) ScanStats(text []byte, sc *Scratch, withCaptures bool) (int, uint32) {
	sc.fwd.reset()
	sc.rev.reset()
	h := uint32(2166136261)
	count := 0
	pos, n := 0, len(text)
	if !withCaptures {
		for pos <= n {
			s, e, ok := re.FindAt(text, pos, sc)
			if !ok {
				break
			}
			h = (h ^ uint32(s)) * 16777619
			h = (h ^ uint32(e)) * 16777619
			count++
			if e > s {
				pos = e
			} else {
				pos = s + 1
			}
		}
	} else {
		var slots [MaxGroups * 2]int
		ng := re.numGroups
		for pos <= n && re.CapturesAt(text, pos, sc, slots[:]) {
			for g := 0; g < ng; g++ {
				gs, ge := uint32(0xffffffff), uint32(0xffffffff)
				if slots[2*g] >= 0 {
					gs = uint32(slots[2*g])
				}
				if slots[2*g+1] >= 0 {
					ge = uint32(slots[2*g+1])
				}
				h = (h ^ gs) * 16777619
				h = (h ^ ge) * 16777619
			}
			count++
			s, e := slots[0], slots[1]
			if e > s {
				pos = e
			} else {
				pos = s + 1
			}
		}
	}
	return count, h
}
