// Idiomatic V8/Node.js regular expression engine (zero JS RegExp; TypedArrays, Buffer.indexOf, and 32-bit SMI tables).

export const MAX_GROUPS = 16;
const MAX_LITS = 16;
const MAX_LIT_LEN = 32;
const DFA_CAP = 256;
const DFA_TABLE_SIZE = DFA_CAP * 256;
const DFA_MASK = DFA_TABLE_SIZE - 1;

const ASSERT_BOL = 1, ASSERT_EOL = 2, ASSERT_WORD = 4, ASSERT_NOT_WORD = 8, ASSERT_BOS = 16, ASSERT_EOS = 32;
const OP_MATCH = 0, OP_BYTE = 1, OP_CLASS = 2, OP_SPLIT = 3, OP_JMP = 4, OP_SAVE = 5, OP_ASSERT = 6;
const PRE_NONE = 0, PRE_EXACT_LIT = 1, PRE_MULTI_LIT = 2, PRE_FIXED_INNER = 3;
const DFA_UNCOMPILED = -1, DFA_DEAD = -2, DFA_STOP_MATCH = -3, DFA_OVERFLOW = -4, DFA_MATCH_BASE = 0x10000;

const WORD_TABLE = (() => {
  const t = new Uint8Array(256);
  for (let c = 48; c <= 57; c++) t[c] = 1;
  for (let c = 65; c <= 90; c++) t[c] = 1;
  for (let c = 97; c <= 122; c++) t[c] = 1;
  t[95] = 1;
  return t;
})();

const bmEmpty = () => new Uint32Array(8);
const bmSet = (bm, c) => { bm[c >>> 5] |= 1 << (c & 31); };
const bmTest = (bm, c) => ((bm[c >>> 5] >>> (c & 31)) & 1) !== 0;
const bmInvert = (bm) => { for (let i = 0; i < 8; i++) bm[i] = ~bm[i] >>> 0; };
const bmEqual = (a, b) => {
  for (let i = 0; i < 8; i++) if (a[i] !== b[i]) return false;
  return true;
};

function addByteCi(bm, c, ci) {
  bmSet(bm, c);
  if (ci) {
    if (c >= 97 && c <= 122) bmSet(bm, c - 32);
    else if (c >= 65 && c <= 90) bmSet(bm, c + 32);
  }
}

function fillShorthand(bm, esc) {
  const tmp = bmEmpty();
  const lo = esc | 32;
  if (lo === 100) {
    for (let c = 48; c <= 57; c++) bmSet(tmp, c);
  } else if (lo === 119) {
    for (let c = 97; c <= 122; c++) bmSet(tmp, c);
    for (let c = 65; c <= 90; c++) bmSet(tmp, c);
    for (let c = 48; c <= 57; c++) bmSet(tmp, c);
    bmSet(tmp, 95);
  } else if (lo === 115) {
    bmSet(tmp, 32); bmSet(tmp, 9); bmSet(tmp, 10); bmSet(tmp, 13); bmSet(tmp, 12); bmSet(tmp, 11);
  }
  if (esc >= 65 && esc <= 90) bmInvert(tmp);
  for (let i = 0; i < 8; i++) bm[i] = (bm[i] | tmp[i]) >>> 0;
}

function hexVal(c) {
  if (c >= 48 && c <= 57) return c - 48;
  if (c >= 97 && c <= 102) return c - 87;
  if (c >= 65 && c <= 70) return c - 55;
  return -1;
}

function parsePattern(pat) {
  let pos = 0, ci = false, groups = 0;
  if (pat.length >= 4 && pat[0] === 40 && pat[1] === 63 && pat[2] === 105 && pat[3] === 41) {
    ci = true; pos = 4;
  }

  function parseEscape() {
    if (pos >= pat.length) return [92, false];
    const c = pat[pos++];
    if (c === 110) return [10, false];
    if (c === 114) return [13, false];
    if (c === 116) return [9, false];
    if (c === 102) return [12, false];
    if (c === 118) return [11, false];
    if (c === 100 || c === 68 || c === 119 || c === 87 || c === 115 || c === 83) return [c, true];
    if (c === 120 && pos + 2 <= pat.length) {
      const hi = hexVal(pat[pos]), lo = hexVal(pat[pos + 1]);
      if (hi >= 0 && lo >= 0) { pos += 2; return [(hi << 4) | lo, false]; }
    }
    return [c, false];
  }

  function parseClass() {
    const bm = bmEmpty();
    let neg = false;
    if (pos < pat.length && pat[pos] === 94) { neg = true; pos++; }
    let first = true, havePrev = false, prevB = 0;
    while (pos < pat.length) {
      const c = pat[pos];
      if (c === 93 && !first) { pos++; break; }
      first = false;
      if (c === 45 && havePrev && pos + 1 < pat.length && pat[pos + 1] !== 93) {
        pos++;
        const [endB, isSh] = pat[pos] === 92 ? (pos++, parseEscape()) : [pat[pos++], false];
        if (isSh) { addByteCi(bm, 45, ci); fillShorthand(bm, endB); }
        else if (prevB <= endB) { for (let b = prevB; b <= endB; b++) addByteCi(bm, b, ci); }
        havePrev = false;
        continue;
      }
      pos++;
      if (c === 92) {
        const [eb, isSh] = parseEscape();
        if (isSh) { fillShorthand(bm, eb); havePrev = false; }
        else { addByteCi(bm, eb, ci); prevB = eb; havePrev = true; }
      } else {
        addByteCi(bm, c, ci); prevB = c; havePrev = true;
      }
    }
    if (neg) bmInvert(bm);
    return { kind: "class", bm };
  }

  function makeByte(b) {
    if (ci && ((b >= 97 && b <= 122) || (b >= 65 && b <= 90))) {
      const bm = bmEmpty();
      addByteCi(bm, b, true);
      return { kind: "class", bm };
    }
    return { kind: "byte", b };
  }

  function parseAtom() {
    if (pos >= pat.length) return { kind: "empty" };
    const c = pat[pos++];
    if (c === 46) {
      const bm = new Uint32Array(8).fill(0xffffffff);
      bm[0] = (bm[0] & ~(1 << 10)) >>> 0;
      return { kind: "class", bm };
    }
    if (c === 94) return { kind: "assert", ak: ASSERT_BOL };
    if (c === 36) return { kind: "assert", ak: ASSERT_EOL };
    if (c === 91) return parseClass();
    if (c === 40) {
      const savedCi = ci;
      let isCap = true, gid = 0;
      if (pos < pat.length && pat[pos] === 63) {
        pos++; isCap = false;
        while (pos < pat.length && pat[pos] !== 58 && pat[pos] !== 41) {
          if (pat[pos] === 105) ci = true;
          pos++;
        }
        if (pos < pat.length && pat[pos] === 41) { pos++; ci = savedCi; return { kind: "empty" }; }
        if (pos < pat.length && pat[pos] === 58) pos++;
      } else {
        gid = ++groups;
      }
      const inner = parseAlt();
      if (pos < pat.length && pat[pos] === 41) pos++;
      ci = savedCi;
      return isCap ? { kind: "group", gid, sub: inner } : inner;
    }
    if (c === 92) {
      if (pos < pat.length) {
        const pk = pat[pos];
        if (pk === 98 || pk === 66 || pk === 65 || pk === 122) {
          pos++;
          const ak = pk === 98 ? ASSERT_WORD : pk === 66 ? ASSERT_NOT_WORD : pk === 65 ? ASSERT_BOS : ASSERT_EOS;
          return { kind: "assert", ak };
        }
      }
      const [eb, isSh] = parseEscape();
      if (isSh) {
        const bm = bmEmpty();
        fillShorthand(bm, eb);
        return { kind: "class", bm };
      }
      return makeByte(eb);
    }
    return makeByte(c);
  }

  function parseQuant() {
    const atom = parseAtom();
    if (pos >= pat.length) return atom;
    const q = pat[pos];
    let rmin = -1, rmax = -2;
    if (q === 42) { rmin = 0; rmax = -1; pos++; }
    else if (q === 43) { rmin = 1; rmax = -1; pos++; }
    else if (q === 63) { rmin = 0; rmax = 1; pos++; }
    else if (q === 123) {
      let cur = pos + 1, m = 0, hasM = false;
      while (cur < pat.length && pat[cur] >= 48 && pat[cur] <= 57) { m = m * 10 + (pat[cur++] - 48); hasM = true; }
      if (hasM && cur < pat.length) {
        if (pat[cur] === 125) { rmin = rmax = m; pos = cur + 1; }
        else if (pat[cur] === 44) {
          cur++;
          let n = 0, hasN = false;
          while (cur < pat.length && pat[cur] >= 48 && pat[cur] <= 57) { n = n * 10 + (pat[cur++] - 48); hasN = true; }
          if (cur < pat.length && pat[cur] === 125) { rmin = m; rmax = hasN ? n : -1; pos = cur + 1; }
        }
      }
    }
    if (rmin < 0) return atom;
    let greedy = true;
    if (pos < pat.length && pat[pos] === 63) { greedy = false; pos++; }
    return { kind: "repeat", sub: atom, rmin, rmax, greedy };
  }

  function parseConcat() {
    const items = [];
    while (pos < pat.length && pat[pos] !== 124 && pat[pos] !== 41) {
      const sub = parseQuant();
      if (sub.kind !== "empty") items.push(sub);
    }
    if (items.length === 0) return { kind: "empty" };
    if (items.length === 1) return items[0];
    return { kind: "concat", items };
  }

  function parseAlt() {
    const brs = [];
    for (;;) {
      brs.push(parseConcat());
      if (pos < pat.length && pat[pos] === 124) pos++;
      else break;
    }
    return brs.length === 1 ? brs[0] : { kind: "alt", items: brs };
  }

  return { root: parseAlt(), groups };
}

function astHasAssertions(n) {
  if (n.kind === "assert") return true;
  if (n.kind === "group" || n.kind === "repeat") return astHasAssertions(n.sub);
  if (n.kind === "concat" || n.kind === "alt") return n.items.some(astHasAssertions);
  return false;
}

function astLenBounds(n) {
  switch (n.kind) {
    case "empty": case "assert": return [0, 0];
    case "byte": case "class": return [1, 1];
    case "group": return astLenBounds(n.sub);
    case "repeat": {
      const [cmin, cmax] = astLenBounds(n.sub);
      return [cmin * n.rmin, (n.rmax < 0 || cmax < 0) ? -1 : cmax * n.rmax];
    }
    case "concat": {
      let smin = 0, smax = 0;
      for (const x of n.items) {
        const [cmin, cmax] = astLenBounds(x);
        smin += cmin;
        smax = (smax < 0 || cmax < 0) ? -1 : smax + cmax;
      }
      return [smin, smax];
    }
    case "alt": {
      let bmin = 0x7fffffff, bmax = 0;
      for (const x of n.items) {
        const [cmin, cmax] = astLenBounds(x);
        if (cmin < bmin) bmin = cmin;
        bmax = (bmax < 0 || cmax < 0) ? -1 : Math.max(bmax, cmax);
      }
      return [bmin, bmax];
    }
    default: return [0, -1];
  }
}

function extractExact(n, out) {
  if (n.kind === "group") return extractExact(n.sub, out);
  if (n.kind === "byte") {
    if (out.length >= MAX_LIT_LEN) return false;
    out.push(n.b);
    return true;
  }
  if (n.kind === "concat") return n.items.every((x) => extractExact(x, out));
  return false;
}

class NfaBuilder {
  constructor(classes) {
    this.op = [];
    this.bval = [];
    this.sc = [];
    this.out1 = [];
    this.out2 = [];
    this.classes = classes;
  }
  emit(op, o1 = -1, o2 = -1, bv = 0, sc = 0) {
    const id = this.op.length;
    this.op.push(op); this.bval.push(bv); this.sc.push(sc);
    this.out1.push(o1); this.out2.push(o2);
    return id;
  }
  addClass(bm) {
    for (let i = 0; i < this.classes.length; i++) if (bmEqual(this.classes[i], bm)) return i;
    this.classes.push(bm);
    return this.classes.length - 1;
  }
  pack() {
    return {
      len: this.op.length,
      op: Uint8Array.from(this.op),
      bval: Uint8Array.from(this.bval),
      sc: Uint16Array.from(this.sc),
      out1: Int32Array.from(this.out1),
      out2: Int32Array.from(this.out2),
    };
  }
}

function compileAst(n, b, rev, saves) {
  switch (n.kind) {
    case "empty": { const s = b.emit(OP_JMP); return [s, s]; }
    case "byte":  { const s = b.emit(OP_BYTE, -1, -1, n.b); return [s, s]; }
    case "class": { const cid = b.addClass(n.bm); const s = b.emit(OP_CLASS, -1, -1, 0, cid); return [s, s]; }
    case "assert": {
      if (rev) { const s = b.emit(OP_JMP); return [s, s]; }
      const s = b.emit(OP_ASSERT, -1, -1, n.ak); return [s, s];
    }
    case "group": {
      const [is, ie] = compileAst(n.sub, b, rev, saves);
      if (!saves || rev || n.gid >= MAX_GROUPS) return [is, ie];
      const so = b.emit(OP_SAVE, is, -1, 0, 2 * n.gid);
      const sc = b.emit(OP_SAVE, -1, -1, 0, 2 * n.gid + 1);
      b.out1[ie] = sc;
      return [so, sc];
    }
    case "concat": {
      const cnt = n.items.length;
      let [cs, ce] = compileAst(n.items[rev ? cnt - 1 : 0], b, rev, saves);
      for (let k = 1; k < cnt; k++) {
        const [ns, ne] = compileAst(n.items[rev ? cnt - 1 - k : k], b, rev, saves);
        b.out1[ce] = ns;
        ce = ne;
      }
      return [cs, ce];
    }
    case "alt": {
      const cnt = n.items.length;
      const endJ = b.emit(OP_JMP);
      let [curS, le] = compileAst(n.items[cnt - 1], b, rev, saves);
      b.out1[le] = endJ;
      for (let k = cnt - 2; k >= 0; k--) {
        const [bs, be] = compileAst(n.items[k], b, rev, saves);
        b.out1[be] = endJ;
        curS = b.emit(OP_SPLIT, bs, curS);
      }
      return [curS, endJ];
    }
    default: {
      const gr = rev || n.greedy;
      if (n.rmax === 0) { const s = b.emit(OP_JMP); return [s, s]; }
      let accS = -1, accE = -1;
      for (let i = 0; i < n.rmin; i++) {
        const [fs, fe] = compileAst(n.sub, b, rev, saves);
        if (accS < 0) { accS = fs; accE = fe; }
        else { b.out1[accE] = fs; accE = fe; }
      }
      if (n.rmax < 0) {
        const endJ = b.emit(OP_JMP);
        const [bs, be] = compileAst(n.sub, b, rev, saves);
        const sp = gr ? b.emit(OP_SPLIT, bs, endJ) : b.emit(OP_SPLIT, endJ, bs);
        b.out1[be] = sp;
        if (accS < 0) return [sp, endJ];
        b.out1[accE] = sp;
        return [accS, endJ];
      }
      for (let i = n.rmin; i < n.rmax; i++) {
        const endJ = b.emit(OP_JMP);
        const [bs, be] = compileAst(n.sub, b, rev, saves);
        const sp = gr ? b.emit(OP_SPLIT, bs, endJ) : b.emit(OP_SPLIT, endJ, bs);
        b.out1[be] = endJ;
        if (accS < 0) { accS = sp; accE = endJ; }
        else { b.out1[accE] = sp; accE = endJ; }
      }
      return [accS, accE];
    }
  }
}

const EPS_STK = new Int32Array(256);

function dfaEpsClosure(nfa, pc, gen, visited, outList, startCnt, trunc) {
  let sp = 1, cnt = startCnt;
  EPS_STK[0] = pc;
  while (sp > 0) {
    const id = EPS_STK[--sp];
    if (visited[id] === gen) continue;
    visited[id] = gen;
    const op = nfa.op[id];
    if (op === OP_JMP) EPS_STK[sp++] = nfa.out1[id];
    else if (op === OP_SPLIT) { EPS_STK[sp++] = nfa.out2[id]; EPS_STK[sp++] = nfa.out1[id]; }
    else {
      outList[cnt++] = id;
      if (op === OP_MATCH && trunc) return [cnt, true];
    }
  }
  return [cnt, false];
}

function applySaves(packed, pos, slots) {
  let p = packed >>> 0;
  while (p !== 0) {
    slots[(p & 0xff) - 1] = pos;
    p >>>= 8;
  }
}

export class Scratch {
  constructor(re) {
    const makeDfa = () => ({
      nfaOff: new Int32Array(DFA_CAP),
      nfaLen: new Int32Array(DFA_CAP),
      nfaPool: new Int32Array(4096),
      poolUsed: 0,
      isMatch: new Uint8Array(DFA_CAP),
      spawnMode: new Uint8Array(DFA_CAP),
      firstMatch: new Uint8Array(DFA_CAP),
      stateCount: 0,
      trans: new Int32Array(DFA_TABLE_SIZE).fill(DFA_UNCOMPILED),
    });
    this.fwd = makeDfa();
    this.rev = makeDfa();
    const maxNfa = re.vm.len + re.fwd.len + re.rev.len + 16;
    const slots = re.numGroups * 2;
    this.currStates = new Int32Array(maxNfa);
    this.nextStates = new Int32Array(maxNfa);
    this.visited = new Uint32Array(maxNfa);
    this.visitGen = 1;
    this.vmCurrSlots = new Int32Array(maxNfa * slots);
    this.vmNextSlots = new Int32Array(maxNfa * slots);
    this.tmpSlots = new Int32Array(MAX_GROUPS * 2);
    this.workSlots = new Int32Array(MAX_GROUPS * 2);
    this.pair = new Int32Array(2);
  }

  reset() {
    for (const d of [this.fwd, this.rev]) {
      const lim = Math.max(256, d.stateCount * 256);
      d.trans.fill(DFA_UNCOMPILED, 0, lim);
      d.stateCount = 1;
      d.poolUsed = 0;
    }
  }

  bumpGen() {
    this.visitGen = (this.visitGen + 1) >>> 0;
    if (this.visitGen === 0) {
      this.visited.fill(0);
      this.visitGen = 1;
    }
    return this.visitGen;
  }
}

export class CompiledRegex {
  static compile(patBuf) {
    const pat = Buffer.isBuffer(patBuf) ? patBuf : Buffer.from(patBuf);
    const { root, groups } = parsePattern(pat);
    const re = new CompiledRegex();
    re.numGroups = Math.min(MAX_GROUPS, groups + 1);
    re.hasAssertions = astHasAssertions(root);
    re.startBol = false;
    re.preMode = PRE_NONE;
    re.wordLeft = false;
    re.wordRight = false;
    re.lits = [];
    re.fixedOffset = 0;

    let core = root;
    while (core.kind === "group") core = core.sub;

    if (core.kind === "concat" && core.items.length >= 2 && re.numGroups === 1) {
      const f = core.items[0], l = core.items[core.items.length - 1];
      const wl = f.kind === "assert" && f.ak === ASSERT_WORD;
      const wr = l.kind === "assert" && l.ak === ASSERT_WORD;
      if (wl || wr) {
        const si = wl ? 1 : 0, ei = wr ? core.items.length - 1 : core.items.length;
        if (ei - si === 1) {
          let inner = core.items[si];
          while (inner.kind === "group") inner = inner.sub;
          const b0 = [];
          if (extractExact(inner, b0) && b0.length >= 1) {
            re.preMode = PRE_EXACT_LIT; re.wordLeft = wl; re.wordRight = wr;
            re.lits = [Buffer.from(b0)];
          } else if (inner.kind === "alt" && inner.items.length <= MAX_LITS) {
            const all = [];
            let ok = true;
            for (const br of inner.items) {
              const bi = [];
              if (!extractExact(br, bi) || bi.length === 0) { ok = false; break; }
              all.push(Buffer.from(bi));
            }
            if (ok) { re.preMode = PRE_MULTI_LIT; re.wordLeft = wl; re.wordRight = wr; re.lits = all; }
          }
        }
      }
    }
    if (re.preMode === PRE_NONE && re.numGroups === 1 && !re.hasAssertions) {
      const b0 = [];
      if (extractExact(core, b0) && b0.length >= 1) { re.preMode = PRE_EXACT_LIT; re.lits = [Buffer.from(b0)]; }
      else if (core.kind === "alt" && core.items.length <= MAX_LITS) {
        const all = [];
        let ok = true;
        for (const br of core.items) {
          const bi = [];
          if (!extractExact(br, bi) || bi.length === 0) { ok = false; break; }
          all.push(Buffer.from(bi));
        }
        if (ok) { re.preMode = PRE_MULTI_LIT; re.lits = all; }
      }
    }

    re.teddyM0 = new Uint8Array(256);
    re.teddyM1 = new Uint8Array(256);
    re.teddyTwoByte = false;
    if (re.preMode === PRE_MULTI_LIT) {
      re.teddyTwoByte = Math.min(...re.lits.map((x) => x.length)) >= 2;
      for (let i = 0; i < re.lits.length; i++) {
        const bit = 1 << (i & 7);
        re.teddyM0[re.lits[i][0]] |= bit;
        if (re.teddyTwoByte) re.teddyM1[re.lits[i][1]] |= bit;
      }
    }
    if (re.preMode === PRE_NONE && core.kind === "concat") {
      if (core.items.length > 0 && core.items[0].kind === "assert" && core.items[0].ak === ASSERT_BOL) re.startBol = true;
      let prefixExact = 0, bestOff = 0, curOff = 0;
      let bestLit = [], curLit = [];
      for (const sn of core.items) {
        if (sn.kind === "byte" && prefixExact >= 0 && curLit.length < MAX_LIT_LEN) {
          if (curLit.length === 0) curOff = prefixExact;
          curLit.push(sn.b);
          if (curLit.length > bestLit.length) { bestLit = curLit.slice(); bestOff = curOff; }
          prefixExact++;
        } else {
          curLit = [];
          const [cmin, cmax] = astLenBounds(sn);
          prefixExact = (prefixExact >= 0 && cmin === cmax && cmax >= 0 && prefixExact + cmax <= 256) ? prefixExact + cmax : -1;
        }
      }
      if (bestLit.length >= 2 || (bestLit.length === 1 && bestOff === 0)) {
        re.preMode = PRE_FIXED_INNER;
        re.lits = [Buffer.from(bestLit)];
        re.fixedOffset = bestOff;
      }
    }

    const classes = [];
    const bVm = new NfaBuilder(classes);
    const s0 = bVm.emit(OP_SAVE, -1, -1, 0, 0);
    const [vms, vme] = compileAst(root, bVm, false, true);
    bVm.out1[s0] = vms;
    const s1 = bVm.emit(OP_SAVE, -1, -1, 0, 1);
    bVm.out1[vme] = s1;
    bVm.out1[s1] = bVm.emit(OP_MATCH);

    const bFwd = new NfaBuilder(classes);
    const [fws, fwe] = compileAst(root, bFwd, false, false);
    bFwd.out1[fwe] = bFwd.emit(OP_MATCH);

    const bRev = new NfaBuilder(classes);
    const [rvs, rve] = compileAst(root, bRev, true, false);
    bRev.out1[rve] = bRev.emit(OP_MATCH);

    re.vm = bVm.pack(); re.vmStart = s0;
    re.fwd = bFwd.pack(); re.fwdStart = fws;
    re.rev = bRev.pack(); re.revStart = rvs;
    re.classes = classes;

    re.byteCls = new Uint8Array(256);
    re.clsRep = new Uint8Array(256);
    const sig = Array.from({ length: 256 }, () => new Uint32Array(4));
    let bit = 0;
    for (let i = 0; i < re.fwd.len && bit < 128; i++) {
      const op = re.fwd.op[i];
      if (op === OP_BYTE) {
        sig[re.fwd.bval[i]][bit >>> 5] |= 1 << (bit & 31);
        bit++;
      } else if (op === OP_CLASS) {
        const bm = classes[re.fwd.sc[i]];
        for (let c = 0; c < 256; c++) if (bmTest(bm, c)) sig[c][bit >>> 5] |= 1 << (bit & 31);
        bit++;
      }
    }
    if (bit >= 128) {
      for (let c = 0; c < 256; c++) { re.byteCls[c] = c; re.clsRep[c] = c; }
    } else {
      const reps = [];
      for (let c = 0; c < 256; c++) {
        let found = -1;
        for (let k = 0; k < reps.length; k++) {
          const r = reps[k], s = sig[c];
          if (r[0] === s[0] && r[1] === s[1] && r[2] === s[2] && r[3] === s[3]) { found = k; break; }
        }
        if (found < 0) { found = reps.length; reps.push(sig[c]); re.clsRep[found] = c; }
        re.byteCls[c] = found;
      }
    }

    // 32-bit SMI One-Pass tables (`opNext` + `opSaves`, zero BigInt)
    re.onepassOk = false;
    if (!re.hasAssertions && re.vm.len > 0 && re.vm.len <= 256) {
      const entryPcs = new Int32Array(128).fill(-1);
      const pcToSid = new Int32Array(256).fill(-1);
      entryPcs[0] = s0; pcToSid[s0] = 0;
      let nst = 1, ok = true;
      for (let i = 0; i < re.vm.len; i++) {
        const op = re.vm.op[i];
        if ((op === OP_BYTE || op === OP_CLASS) && re.vm.out1[i] >= 0 && pcToSid[re.vm.out1[i]] < 0) {
          if (nst >= 128) { ok = false; break; }
          pcToSid[re.vm.out1[i]] = nst;
          entryPcs[nst++] = re.vm.out1[i];
        }
      }
      if (ok) {
        const opNext = new Int32Array(nst * 256).fill(-1);
        const opSaves = new Uint32Array(nst * 256);
        const hm = new Uint8Array(nst), mw = new Uint8Array(nst);
        const ms = new Uint32Array(nst);
        const stkPc = new Int32Array(256), stkCnt = new Int32Array(256), stkSv = new Uint32Array(256);
        const vis = new Uint8Array(256);

        for (let sid = 0; sid < nst && ok; sid++) {
          vis.fill(0, 0, re.vm.len);
          stkPc[0] = entryPcs[sid]; stkCnt[0] = 0; stkSv[0] = 0;
          let sp = 1, sawCons = false;
          const base = sid * 256;
          while (sp > 0) {
            --sp;
            const pc = stkPc[sp], scnt = stkCnt[sp], sbits = stkSv[sp];
            if (vis[pc]) { ok = false; break; }
            vis[pc] = 1;
            const op = re.vm.op[pc];
            if (op === OP_JMP) { stkPc[sp] = re.vm.out1[pc]; stkCnt[sp] = scnt; stkSv[sp] = sbits; sp++; }
            else if (op === OP_SPLIT) {
              if (sp + 2 > 256) { ok = false; break; }
              stkPc[sp] = re.vm.out2[pc]; stkCnt[sp] = scnt; stkSv[sp] = sbits;
              stkPc[sp + 1] = re.vm.out1[pc]; stkCnt[sp + 1] = scnt; stkSv[sp + 1] = sbits;
              sp += 2;
            } else if (op === OP_SAVE) {
              if (scnt >= 4) { ok = false; break; }
              const nb = (sbits | (((re.vm.sc[pc] + 1) & 0xff) << (scnt * 8))) >>> 0;
              stkPc[sp] = re.vm.out1[pc]; stkCnt[sp] = scnt + 1; stkSv[sp] = nb; sp++;
            } else if (op === OP_ASSERT) { ok = false; break; }
            else if (op === OP_MATCH) {
              hm[sid] = 1; ms[sid] = sbits;
              if (!sawCons) mw[sid] = 1;
              sp = 0;
            } else if (op === OP_BYTE) {
              sawCons = true;
              const c = re.vm.bval[pc];
              if (opNext[base + c] >= 0) { ok = false; break; }
              opNext[base + c] = pcToSid[re.vm.out1[pc]];
              opSaves[base + c] = sbits;
            } else if (op === OP_CLASS) {
              sawCons = true;
              const bm = classes[re.vm.sc[pc]];
              const targetSid = pcToSid[re.vm.out1[pc]];
              for (let c = 0; c < 256; c++) {
                if (bmTest(bm, c)) {
                  if (opNext[base + c] >= 0) { ok = false; break; }
                  opNext[base + c] = targetSid;
                  opSaves[base + c] = sbits;
                }
              }
            }
          }
        }
        if (ok) {
          re.onepassOk = true;
          re.opNext = opNext; re.opSaves = opSaves;
          re.opHasM = hm; re.opWins = mw; re.opMatchSaves = ms;
        }
      }
    }
    return re;
  }

  checkWordBounds(text, s, e) {
    const n = text.length;
    if (this.wordLeft && ((s > 0 ? WORD_TABLE[text[s - 1]] : 0) === (s < n ? WORD_TABLE[text[s]] : 0))) return false;
    if (this.wordRight && ((e > 0 ? WORD_TABLE[text[e - 1]] : 0) === (e < n ? WORD_TABLE[text[e]] : 0))) return false;
    return true;
  }

  verifyMultiLit(text, pos, bmask) {
    const n = text.length;
    for (let i = 0; i < this.lits.length; i++) {
      if ((bmask & (1 << (i & 7))) === 0) continue;
      const lit = this.lits[i], m = lit.length;
      if (pos + m <= n) {
        let eq = true;
        for (let k = 0; k < m; k++) if (text[pos + k] !== lit[k]) { eq = false; break; }
        if (eq && this.checkWordBounds(text, pos, pos + m)) return pos + m;
      }
    }
    return -1;
  }

  dfaCompileStep(sc, isFwd, sid, byteVal, trunc) {
    const gen = sc.bumpGen();
    const clsId = this.byteCls[byteVal], rep = this.clsRep[clsId];
    const nfa = isFwd ? this.fwd : this.rev;
    const nfaStart = isFwd ? this.fwdStart : this.revStart;
    const d = isFwd ? sc.fwd : sc.rev;

    const spawnStart = d.spawnMode[sid];
    const off = d.nfaOff[sid], srcLen = d.nfaLen[sid];
    let outCnt = 0, hitM = false;

    for (let i = 0; i < srcLen; i++) {
      const pc = d.nfaPool[off + i], op = nfa.op[pc];
      const ok = (op === OP_BYTE && nfa.bval[pc] === rep) || (op === OP_CLASS && bmTest(this.classes[nfa.sc[pc]], rep));
      if (ok) {
        const [nc, hm] = dfaEpsClosure(nfa, nfa.out1[pc], gen, sc.visited, sc.nextStates, outCnt, trunc);
        outCnt = nc;
        if (hm) { hitM = true; break; }
      }
    }
    if (!hitM && spawnStart !== 0) {
      for (let i = 0; i < outCnt; i++) if (nfa.op[sc.nextStates[i]] === OP_MATCH) { hitM = true; break; }
      if (!hitM) [outCnt] = dfaEpsClosure(nfa, nfaStart, gen, sc.visited, sc.nextStates, outCnt, trunc);
    }

    const firstM = outCnt > 0 && nfa.op[sc.nextStates[0]] === OP_MATCH;
    let fcnt = 0, hasM = 0;
    for (let i = 0; i < outCnt; i++) {
      const st = sc.nextStates[i];
      if (nfa.op[st] === OP_MATCH) hasM = 1;
      else sc.currStates[fcnt++] = st;
    }

    let target;
    if (firstM) target = -1000;
    else if (fcnt === 0) target = hasM ? -1000 : -2000;
    else {
      const nspawn = (spawnStart !== 0 && hasM === 0) ? 1 : 0;
      let found = -1;
      for (let s = 1; s < d.stateCount; s++) {
        if (d.nfaLen[s] === fcnt && d.isMatch[s] === hasM && d.spawnMode[s] === nspawn) {
          let same = true;
          const po = d.nfaOff[s];
          for (let k = 0; k < fcnt; k++) if (d.nfaPool[po + k] !== sc.currStates[k]) { same = false; break; }
          if (same) { found = s; break; }
        }
      }
      if (found >= 0) target = found;
      else if (d.stateCount >= DFA_CAP) target = -3000;
      else {
        const s = d.stateCount++;
        if (d.poolUsed + fcnt > d.nfaPool.length) {
          const grown = new Int32Array(Math.max(d.nfaPool.length * 2, d.poolUsed + fcnt));
          grown.set(d.nfaPool);
          d.nfaPool = grown;
        }
        d.nfaOff[s] = d.poolUsed; d.nfaLen[s] = fcnt;
        for (let k = 0; k < fcnt; k++) d.nfaPool[d.poolUsed++] = sc.currStates[k];
        d.isMatch[s] = hasM; d.spawnMode[s] = nspawn; d.firstMatch[s] = 0;
        d.trans.fill(DFA_UNCOMPILED, s * 256, (s + 1) * 256);
        target = s;
      }
    }

    const enc = target === -1000 ? DFA_STOP_MATCH
      : target === -2000 ? DFA_DEAD
      : target < 0 ? DFA_OVERFLOW
      : d.isMatch[target] ? -(DFA_MATCH_BASE | (target << 8)) : (target << 8);
    if (enc !== DFA_OVERFLOW) {
      const base = sid * 256;
      for (let c = 0; c < 256; c++) if (this.byteCls[c] === clsId) d.trans[base + c] = enc;
    }
    return enc;
  }

  ensureSeeded(sc) {
    if (sc.fwd.stateCount > 1) return;
    let gen = sc.bumpGen();
    let [cnt] = dfaEpsClosure(this.fwd, this.fwdStart, gen, sc.visited, sc.nextStates, 0, true);
    const fm = (cnt > 0 && this.fwd.op[sc.nextStates[0]] === OP_MATCH) ? 1 : 0;
    let hm = 0, fcnt = 0;
    for (let i = 0; i < cnt; i++) {
      const st = sc.nextStates[i];
      if (this.fwd.op[st] === OP_MATCH) hm = 1;
      else sc.currStates[fcnt++] = st;
    }
    sc.fwd.stateCount = 3;
    sc.fwd.nfaOff[1] = 0; sc.fwd.nfaLen[1] = fcnt;
    for (let k = 0; k < fcnt; k++) sc.fwd.nfaPool[k] = sc.currStates[k];
    sc.fwd.isMatch[1] = hm; sc.fwd.spawnMode[1] = hm ? 0 : 1; sc.fwd.firstMatch[1] = fm;

    sc.fwd.nfaOff[2] = fcnt; sc.fwd.nfaLen[2] = fcnt;
    for (let k = 0; k < fcnt; k++) sc.fwd.nfaPool[fcnt + k] = sc.currStates[k];
    sc.fwd.poolUsed = fcnt * 2;
    sc.fwd.isMatch[2] = hm; sc.fwd.spawnMode[2] = 0; sc.fwd.firstMatch[2] = fm;
    sc.fwd.trans.fill(DFA_UNCOMPILED, 256, 768);

    gen = sc.bumpGen();
    [cnt] = dfaEpsClosure(this.rev, this.revStart, gen, sc.visited, sc.nextStates, 0, false);
    hm = 0; fcnt = 0;
    for (let i = 0; i < cnt; i++) {
      const st = sc.nextStates[i];
      if (this.rev.op[st] === OP_MATCH) hm = 1;
      else sc.currStates[fcnt++] = st;
    }
    sc.rev.stateCount = 2;
    sc.rev.nfaOff[1] = 0; sc.rev.nfaLen[1] = fcnt;
    for (let k = 0; k < fcnt; k++) sc.rev.nfaPool[k] = sc.currStates[k];
    sc.rev.poolUsed = fcnt;
    sc.rev.isMatch[1] = hm; sc.rev.spawnMode[1] = 0; sc.rev.firstMatch[1] = 0;
    sc.rev.trans.fill(DFA_UNCOMPILED, 256, 512);
  }

  vmAddThread(sc, pc, text, pos, gen, slots, slotsOff, nslots, nextCnt) {
    if (sc.visited[pc] === gen) return [nextCnt, false];
    sc.visited[pc] = gen;
    const op = this.vm.op[pc];
    if (op === OP_JMP) return this.vmAddThread(sc, this.vm.out1[pc], text, pos, gen, slots, slotsOff, nslots, nextCnt);
    if (op === OP_SPLIT) {
      const [c1, m1] = this.vmAddThread(sc, this.vm.out1[pc], text, pos, gen, slots, slotsOff, nslots, nextCnt);
      if (m1) return [c1, true];
      return this.vmAddThread(sc, this.vm.out2[pc], text, pos, gen, slots, slotsOff, nslots, c1);
    }
    if (op === OP_ASSERT) {
      const n = text.length, ak = this.vm.bval[pc];
      const ok = ak === ASSERT_BOL ? (pos === 0 || text[pos - 1] === 10)
        : ak === ASSERT_EOL ? (pos === n || text[pos] === 10)
        : ak === ASSERT_BOS ? pos === 0
        : ak === ASSERT_EOS ? pos === n
        : ak === ASSERT_WORD ? ((pos > 0 ? WORD_TABLE[text[pos - 1]] : 0) !== (pos < n ? WORD_TABLE[text[pos]] : 0))
        : ((pos > 0 ? WORD_TABLE[text[pos - 1]] : 0) === (pos < n ? WORD_TABLE[text[pos]] : 0));
      if (!ok) return [nextCnt, false];
      return this.vmAddThread(sc, this.vm.out1[pc], text, pos, gen, slots, slotsOff, nslots, nextCnt);
    }
    if (op === OP_SAVE) {
      const tmp = new Int32Array(nslots);
      for (let k = 0; k < nslots; k++) tmp[k] = slots[slotsOff + k];
      tmp[this.vm.sc[pc]] = pos;
      return this.vmAddThread(sc, this.vm.out1[pc], text, pos, gen, tmp, 0, nslots, nextCnt);
    }
    sc.nextStates[nextCnt] = pc;
    const dst = nextCnt * nslots;
    for (let k = 0; k < nslots; k++) sc.vmNextSlots[dst + k] = slots[slotsOff + k];
    return [nextCnt + 1, op === OP_MATCH];
  }

  pikevmExec(text, startPos, limitEnd, anchored, sc, outSlots) {
    const nslots = this.numGroups * 2;
    const initSl = sc.tmpSlots;
    initSl.fill(-1, 0, nslots);
    outSlots.fill(-1, 0, nslots);
    let currCnt = 0, matched = false;

    for (let pos = startPos; pos <= limitEnd; pos++) {
      if (pos === startPos) {
        const g0 = sc.bumpGen();
        const [scnt] = this.vmAddThread(sc, this.vmStart, text, pos, g0, initSl, 0, nslots, 0);
        for (let i = 0; i < scnt; i++) sc.currStates[i] = sc.nextStates[i];
        sc.vmCurrSlots.set(sc.vmNextSlots.subarray(0, scnt * nslots), 0);
        currCnt = scnt;
      }
      let hitNow = false;
      for (let i = 0; i < currCnt; i++) {
        if (this.vm.op[sc.currStates[i]] === OP_MATCH) {
          for (let k = 0; k < nslots; k++) outSlots[k] = sc.vmCurrSlots[i * nslots + k];
          matched = hitNow = true;
          break;
        }
      }
      if (currCnt === 0 && (matched || (anchored && pos > startPos))) break;
      if (hitNow && currCnt > 0 && this.vm.op[sc.currStates[0]] === OP_MATCH) break;
      if (pos === limitEnd) break;

      const b = text[pos], gen = sc.bumpGen();
      let nextCnt = 0, stopSpawn = matched;
      for (let i = 0; i < currCnt; i++) {
        const pc = sc.currStates[i], op = this.vm.op[pc];
        if (op === OP_MATCH) break;
        const ok = (op === OP_BYTE && this.vm.bval[pc] === b) || (op === OP_CLASS && bmTest(this.classes[this.vm.sc[pc]], b));
        if (ok) {
          let hm;
          [nextCnt, hm] = this.vmAddThread(sc, this.vm.out1[pc], text, pos + 1, gen, sc.vmCurrSlots, i * nslots, nslots, nextCnt);
          if (hm) { stopSpawn = true; break; }
        }
      }
      if (!anchored && !stopSpawn) {
        [nextCnt] = this.vmAddThread(sc, this.vmStart, text, pos + 1, gen, initSl, 0, nslots, nextCnt);
      }
      const ts = sc.currStates; sc.currStates = sc.nextStates; sc.nextStates = ts;
      const tl = sc.vmCurrSlots; sc.vmCurrSlots = sc.vmNextSlots; sc.vmNextSlots = tl;
      currCnt = nextCnt;
    }
    return matched;
  }

  onepassAnchored(text, startPos, limitEnd, sc, outSlots) {
    const nslots = this.numGroups * 2;
    const work = sc.workSlots;
    for (let i = 0; i < nslots; i++) { work[i] = -1; outSlots[i] = -1; }
    work[0] = startPos;
    let matched = false, sid = 0, pos = startPos;
    const opNext = this.opNext, opSaves = this.opSaves, opHasM = this.opHasM, opWins = this.opWins, opMS = this.opMatchSaves;
    while (pos < limitEnd) {
      if (opHasM[sid] !== 0) {
        for (let k = 0; k < nslots; k++) outSlots[k] = work[k];
        applySaves(opMS[sid], pos, outSlots);
        matched = true;
        if (opWins[sid] !== 0) return true;
      }
      const idx = (sid << 8) | text[pos];
      const nextSid = opNext[idx];
      if (nextSid < 0) return matched;
      const saves = opSaves[idx];
      if (saves !== 0) applySaves(saves, pos, work);
      sid = nextSid;
      pos++;
    }
    if (opHasM[sid] !== 0) {
      for (let k = 0; k < nslots; k++) outSlots[k] = work[k];
      applySaves(opMS[sid], pos, outSlots);
      matched = true;
    }
    return matched;
  }

  dfaFindAnchored(text, startPos, sc) {
    this.ensureSeeded(sc);
    if (sc.fwd.firstMatch[2] !== 0) return startPos;
    let lastEnd = sc.fwd.isMatch[2] !== 0 ? startPos : -1;
    if (sc.fwd.nfaLen[2] === 0) return lastEnd;
    let state = 2 << 8, p = startPos;
    const len = text.length, trans = sc.fwd.trans;
    while (p < len) {
      let next = trans[(state | text[p]) & DFA_MASK];
      if (next >= 0) { state = next; p++; continue; }
      if (next === DFA_UNCOMPILED) {
        next = this.dfaCompileStep(sc, true, state >> 8, text[p], true);
        if (next === DFA_OVERFLOW) {
          return this.pikevmExec(text, startPos, len, true, sc, sc.workSlots) ? sc.workSlots[1] : -1;
        }
        if (next >= 0) { state = next; p++; continue; }
      }
      if (next === DFA_STOP_MATCH) { lastEnd = p + 1; break; }
      if (next === DFA_DEAD) break;
      lastEnd = p + 1;
      state = (-next) & 0xff00;
      p++;
    }
    return lastEnd;
  }

  findAt(text, startPos, sc, outPair) {
    const len = text.length;
    if (startPos > len) return false;

    if (this.preMode === PRE_EXACT_LIT) {
      const lit = this.lits[0], m = lit.length;
      let cur = startPos;
      while (cur + m <= len) {
        const s = text.indexOf(lit, cur);
        if (s < 0) return false;
        if (this.checkWordBounds(text, s, s + m)) { outPair[0] = s; outPair[1] = s + m; return true; }
        cur = s + 1;
      }
      return false;
    }

    if (this.preMode === PRE_MULTI_LIT) {
      let pos = startPos;
      const m0 = this.teddyM0, m1 = this.teddyM1, two = this.teddyTwoByte;
      while (pos + 4 <= len) {
        let mask = m0[text[pos]];
        if (mask && (!two || (mask &= m1[text[pos + 1]]))) {
          const ep = this.verifyMultiLit(text, pos, mask);
          if (ep >= 0) { outPair[0] = pos; outPair[1] = ep; return true; }
        }
        pos++;
      }
      while (pos < len) {
        let mask = m0[text[pos]];
        if (mask !== 0 && two) {
          if (pos + 1 >= len) break;
          mask &= m1[text[pos + 1]];
        }
        if (mask !== 0) {
          const ep = this.verifyMultiLit(text, pos, mask);
          if (ep >= 0) { outPair[0] = pos; outPair[1] = ep; return true; }
        }
        pos++;
      }
      return false;
    }

    if (this.preMode === PRE_FIXED_INNER) {
      const k = this.fixedOffset, lit = this.lits[0], m = lit.length;
      let sf = startPos + k;
      while (sf + m <= len) {
        const hit = text.indexOf(lit, sf);
        if (hit < 0) return false;
        const cand = hit - k;
        if (!this.hasAssertions) {
          const ep = this.dfaFindAnchored(text, cand, sc);
          if (ep >= 0) { outPair[0] = cand; outPair[1] = ep; return true; }
        } else if (this.pikevmExec(text, cand, len, true, sc, sc.workSlots)) {
          outPair[0] = sc.workSlots[0]; outPair[1] = sc.workSlots[1]; return true;
        }
        sf = hit + 1;
      }
      return false;
    }

    if (this.startBol) {
      let cur = startPos;
      if (cur > 0 && text[cur - 1] !== 10) {
        const nl = text.indexOf(10, cur);
        if (nl < 0) return false;
        cur = nl + 1;
      }
      while (cur <= len) {
        if (this.pikevmExec(text, cur, len, true, sc, sc.workSlots)) {
          outPair[0] = sc.workSlots[0]; outPair[1] = sc.workSlots[1]; return true;
        }
        if (cur >= len) break;
        const nl = text.indexOf(10, cur);
        if (nl < 0) break;
        cur = nl + 1;
      }
      return false;
    }

    if (!this.hasAssertions) {
      this.ensureSeeded(sc);
      if (sc.fwd.firstMatch[1] !== 0) { outPair[0] = outPair[1] = startPos; return true; }
      let lastEnd = sc.fwd.isMatch[1] !== 0 ? startPos : -1;
      let state = 1 << 8, p = startPos;
      const ftrans = sc.fwd.trans;
      while (p < len) {
        let next = ftrans[(state | text[p]) & DFA_MASK];
        if (next >= 0) { state = next; p++; continue; }
        if (next === DFA_UNCOMPILED) {
          next = this.dfaCompileStep(sc, true, state >> 8, text[p], true);
          if (next === DFA_OVERFLOW) {
            if (!this.pikevmExec(text, startPos, len, false, sc, sc.workSlots)) return false;
            outPair[0] = sc.workSlots[0]; outPair[1] = sc.workSlots[1]; return true;
          }
          if (next >= 0) { state = next; p++; continue; }
        }
        if (next === DFA_STOP_MATCH) { lastEnd = p + 1; break; }
        if (next === DFA_DEAD) break;
        lastEnd = p + 1;
        state = (-next) & 0xff00;
        p++;
      }
      if (lastEnd < 0) return false;
      if (lastEnd === startPos) { outPair[0] = outPair[1] = startPos; return true; }

      let bestS = sc.rev.isMatch[1] !== 0 ? lastEnd : startPos;
      let rstate = 1 << 8, q = lastEnd;
      const rtrans = sc.rev.trans;
      while (q > startPos) {
        --q;
        let rnext = rtrans[(rstate | text[q]) & DFA_MASK];
        if (rnext >= 0) { rstate = rnext; continue; }
        if (rnext === DFA_UNCOMPILED) {
          rnext = this.dfaCompileStep(sc, false, rstate >> 8, text[q], false);
          if (rnext === DFA_OVERFLOW) {
            this.pikevmExec(text, startPos, lastEnd, false, sc, sc.workSlots);
            outPair[0] = sc.workSlots[0]; outPair[1] = sc.workSlots[1]; return true;
          }
          if (rnext >= 0) { rstate = rnext; continue; }
        }
        if (rnext === DFA_DEAD) break;
        bestS = q;
        if (rnext === DFA_STOP_MATCH) break;
        rstate = (-rnext) & 0xff00;
      }
      outPair[0] = bestS; outPair[1] = lastEnd;
      return true;
    }

    if (!this.pikevmExec(text, startPos, len, false, sc, sc.workSlots)) return false;
    outPair[0] = sc.workSlots[0]; outPair[1] = sc.workSlots[1];
    return true;
  }

  capturesAt(text, startPos, sc, outSlots) {
    const len = text.length;
    if (this.preMode === PRE_FIXED_INNER) {
      const k = this.fixedOffset, lit = this.lits[0], m = lit.length;
      let sf = startPos + k;
      while (sf + m <= len) {
        const hit = text.indexOf(lit, sf);
        if (hit < 0) return false;
        const cand = hit - k;
        if (this.onepassOk) {
          if (this.onepassAnchored(text, cand, len, sc, outSlots)) return true;
        } else if (!this.hasAssertions) {
          const ep = this.dfaFindAnchored(text, cand, sc);
          if (ep >= 0) return this.pikevmExec(text, cand, ep, true, sc, outSlots);
        } else if (this.pikevmExec(text, cand, len, true, sc, outSlots)) return true;
        sf = hit + 1;
      }
      return false;
    }
    if (!this.findAt(text, startPos, sc, sc.pair)) return false;
    const s = sc.pair[0], e = sc.pair[1];
    return this.onepassOk ? this.onepassAnchored(text, s, e, sc, outSlots) : this.pikevmExec(text, s, e, true, sc, outSlots);
  }

  scanStats(text, sc, withCaptures) {
    sc.reset();
    let h = 0x811c9dc5;
    let count = 0, pos = 0;
    const len = text.length;
    if (!withCaptures) {
      const pair = sc.pair;
      while (pos <= len && this.findAt(text, pos, sc, pair)) {
        const s = pair[0], e = pair[1];
        h = Math.imul(h ^ s, 16777619) >>> 0;
        h = Math.imul(h ^ e, 16777619) >>> 0;
        count++;
        pos = e > s ? e : s + 1;
      }
    } else {
      const slots = new Int32Array(MAX_GROUPS * 2);
      const ng = this.numGroups;
      while (pos <= len && this.capturesAt(text, pos, sc, slots)) {
        for (let g = 0; g < ng; g++) {
          const gs = slots[2 * g] < 0 ? 0xffffffff : (slots[2 * g] >>> 0);
          const ge = slots[2 * g + 1] < 0 ? 0xffffffff : (slots[2 * g + 1] >>> 0);
          h = Math.imul(h ^ gs, 16777619) >>> 0;
          h = Math.imul(h ^ ge, 16777619) >>> 0;
        }
        count++;
        const s = slots[0], e = slots[1];
        pos = e > s ? e : s + 1;
      }
    }
    return { count, checksum: h >>> 0 };
  }
}
