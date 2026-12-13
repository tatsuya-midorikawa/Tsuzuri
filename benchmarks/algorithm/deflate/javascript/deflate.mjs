// Idiomatic high-speed V8/Node.js RFC 1951 DEFLATE using TypedArrays, DataView, and 32-bit SMI bit-buffers.

export const WINDOW_SIZE = 32768;
export const HASH_BITS = 15;
export const HASH_SIZE = 1 << HASH_BITS;
export const BLOCK_SIZE = 65535;

const LEN_BASE = new Uint16Array([
  3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
  35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
]);
const LEN_EXTRA = new Uint8Array([
  0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
  3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
]);
const DIST_BASE = new Uint16Array([
  1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
  257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
]);
const DIST_EXTRA = new Uint8Array([
  0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
  7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
]);
const PRECODE_ORDER = new Uint8Array([
  16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
]);

const BITREV8 = new Uint8Array(256);
const LEN_SLOT = new Uint8Array(259);
const DIST_SLOT = new Uint8Array(512);
const CRC_TAB = new Uint32Array(256);
const FIXED_LITLEN = new Uint32Array(512);
const FIXED_DIST = new Uint32Array(32);

function bitrevN(code, n) {
  return (((BITREV8[code & 0xff] << 8) | BITREV8[(code >>> 8) & 0xff]) >>> (16 - n)) & 0xffff;
}

function buildDecodeTable(lens, numSyms, primaryBits, isLitLen, tab) {
  const count = DEC_COUNT;
  count.fill(0);
  let maxLen = 0;
  for (let s = 0; s < numSyms; s++) {
    const l = lens[s];
    if (l > 0) {
      if (l > 15) return -1;
      count[l]++;
      if (l > maxLen) maxLen = l;
    }
  }
  const primarySize = 1 << primaryBits;
  tab.fill(0, 0, primarySize);
  if (maxLen === 0) return primarySize;

  const nextCode = DEC_NEXT;
  let code = 0;
  for (let b = 1; b <= 15; b++) {
    code = (code + count[b - 1]) << 1;
    nextCode[b] = code;
  }
  if (nextCode[maxLen] + count[maxLen] > (1 << maxLen)) return -1;

  let subAlloc = primarySize;
  for (let s = 0; s < numSyms; s++) {
    const l = lens[s];
    if (l === 0) continue;
    const rev = bitrevN(nextCode[l]++, l);
    let entry = 0;
    if (isLitLen) {
      if (s < 256) entry = ((s << 8) | l) >>> 0;
      else if (s === 256) entry = (0x40000000 | l) >>> 0;
      else if (s <= 285) {
        const idx = s - 257;
        entry = (0x20000000 | (LEN_BASE[idx] << 8) | (LEN_EXTRA[idx] << 4) | l) >>> 0;
      } else continue;
    } else if (s < 30) {
      entry = (0x20000000 | (DIST_BASE[s] << 8) | (DIST_EXTRA[s] << 4) | l) >>> 0;
    } else continue;

    if (l <= primaryBits) {
      const step = 1 << l;
      for (let idx = rev; idx < primarySize; idx += step) tab[idx] = entry;
    } else {
      const pIdx = rev & (primarySize - 1);
      const pEnt = tab[pIdx];
      let subBase = 0;
      let subBits = 0;
      if ((pEnt & 0x80000000) === 0) {
        subBits = maxLen - primaryBits;
        const subSize = 1 << subBits;
        if (subAlloc + subSize > tab.length) return -1;
        subBase = subAlloc;
        tab.fill(0, subBase, subBase + subSize);
        subAlloc += subSize;
        tab[pIdx] = (0x80000000 | (subBase << 8) | (subBits << 4) | primaryBits) >>> 0;
      } else {
        subBase = (pEnt >>> 8) & 0x1fffff;
        subBits = (pEnt >>> 4) & 15;
      }
      const subLen = l - primaryBits;
      const step = 1 << subLen;
      const totalSub = 1 << subBits;
      for (let idx = rev >>> primaryBits; idx < totalSub; idx += step) tab[subBase + idx] = entry;
    }
  }
  return subAlloc;
}

const DEC_COUNT = new Int32Array(16);
const DEC_NEXT = new Int32Array(16);

// Static table initialization
(() => {
  for (let i = 0; i < 256; i++) {
    let r = 0;
    for (let b = 0; b < 8; b++) r = (r << 1) | ((i >>> b) & 1);
    BITREV8[i] = r;
    let c = i;
    for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    CRC_TAB[i] = c >>> 0;
  }
  for (let slot = 0; slot < 28; slot++) {
    const span = 1 << LEN_EXTRA[slot];
    for (let j = 0; j < span; j++) LEN_SLOT[LEN_BASE[slot] + j] = slot;
  }
  LEN_SLOT[258] = 28;
  for (let slot = 0; slot < 30; slot++) {
    const base = DIST_BASE[slot] - 1;
    const span = 1 << DIST_EXTRA[slot];
    if (slot < 16) {
      for (let j = 0; j < span; j++) DIST_SLOT[base + j] = slot;
    } else {
      const start = base >>> 7;
      const end = (base + span - 1) >>> 7;
      for (let k = start; k <= end; k++) DIST_SLOT[256 + k] = slot;
    }
  }
  const fixedLL = new Uint8Array(288);
  const fixedD = new Uint8Array(32);
  fixedLL.fill(8, 0, 144);
  fixedLL.fill(9, 144, 256);
  fixedLL.fill(7, 256, 280);
  fixedLL.fill(8, 280, 288);
  fixedD.fill(5);
  buildDecodeTable(fixedLL, 288, 9, true, FIXED_LITLEN);
  buildDecodeTable(fixedD, 32, 5, false, FIXED_DIST);
})();

export class Scratch {
  constructor() {
    this.head = new Int16Array(HASH_SIZE);
    this.prev = new Uint16Array(WINDOW_SIZE);
    this.tokens = new Uint32Array(BLOCK_SIZE);
    this.freqLL = new Uint32Array(288);
    this.freqD = new Uint32Array(32);
    this.syms = new Uint16Array(288);
    this.weight = new Float64Array(576);
    this.parent = new Uint16Array(576);
    this.depth = new Uint8Array(576);
    this.blCount = new Int32Array(16);
    this.nextCode = new Uint16Array(16);
    this.llLens = new Uint8Array(288);
    this.llCodes = new Uint16Array(288);
    this.dLens = new Uint8Array(32);
    this.dCodes = new Uint16Array(32);
    this.combined = new Uint8Array(320);
    this.rleSym = new Uint8Array(320);
    this.rleExtra = new Uint8Array(320);
    this.rleEbits = new Uint8Array(320);
    this.preFreq = new Uint32Array(19);
    this.preLens = new Uint8Array(19);
    this.preCodes = new Uint16Array(19);
  }
}

const INF_LITLEN = new Uint32Array(2048);
const INF_DIST = new Uint32Array(1024);
const INF_PRE = new Uint32Array(128);
const INF_PRE_LENS = new Uint8Array(19);
const INF_LENS = new Uint8Array(320);

export function maxCompressedSize(srcLen) {
  return srcLen + (Math.trunc(srcLen / BLOCK_SIZE) + 2) * 16 + 128;
}

export function crc32(data) {
  let c = 0xffffffff;
  for (let i = 0; i < data.length; i++) c = CRC_TAB[(c ^ data[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function hash4(v) {
  return Math.imul(v, 0x1e35a7bd) >>> (32 - HASH_BITS);
}

function buildHuffmanCodes(freqs, numSyms, maxBits, lens, codes, sc) {
  lens.fill(0, 0, numSyms);
  codes.fill(0, 0, numSyms);
  const syms = sc.syms;
  let active = 0;
  for (let s = 0; s < numSyms; s++) {
    if (freqs[s] > 0) syms[active++] = s;
  }
  if (active === 0) return;
  if (active === 1) {
    const s0 = syms[0];
    const s1 = s0 === 0 ? 1 : 0;
    lens[s0] = 1;
    lens[s1] = 1;
    codes[0] = 0;
    codes[s0 > s1 ? s0 : s1] = 1;
    return;
  }

  for (let gap = active >> 1; gap > 0; gap >>= 1) {
    for (let i = gap; i < active; i++) {
      const cur = syms[i];
      const cf = freqs[cur];
      let j = i;
      while (j >= gap) {
        const p = syms[j - gap];
        const pf = freqs[p];
        if (pf < cf || (pf === cf && p < cur)) break;
        syms[j] = p;
        j -= gap;
      }
      syms[j] = cur;
    }
  }

  const weight = sc.weight;
  const parent = sc.parent;
  const depth = sc.depth;
  for (let i = 0; i < active; i++) weight[i] = freqs[syms[i]];

  let leafI = 0, nodeI = active;
  for (let k = 0; k < active - 1; k++) {
    const internal = active + k;
    const a = (leafI < active && (nodeI >= internal || weight[leafI] <= weight[nodeI])) ? leafI++ : nodeI++;
    const b = (leafI < active && (nodeI >= internal || weight[leafI] <= weight[nodeI])) ? leafI++ : nodeI++;
    weight[internal] = weight[a] + weight[b];
    parent[a] = internal;
    parent[b] = internal;
  }

  const root = 2 * active - 2;
  depth[root] = 0;
  for (let node = root - 1; node >= 0; node--) depth[node] = depth[parent[node]] + 1;

  const blCount = sc.blCount;
  blCount.fill(0);
  let overflow = 0;
  for (let i = 0; i < active; i++) {
    let d = depth[i];
    if (d > maxBits) { d = maxBits; overflow++; }
    blCount[d]++;
  }

  if (overflow > 0) {
    let kraft = 0;
    for (let b = 1; b <= maxBits; b++) kraft += blCount[b] << (maxBits - b);
    const target = 1 << maxBits;
    while (kraft > target) {
      let b = maxBits - 1;
      while (blCount[b] === 0) b--;
      blCount[b]--;
      blCount[b + 1] += 2;
      blCount[maxBits]--;
      kraft--;
    }
  }

  let idx = active;
  for (let b = 1; b <= maxBits; b++) {
    for (let c = blCount[b]; c > 0; c--) lens[syms[--idx]] = b;
  }

  const nextCode = sc.nextCode;
  let code = 0;
  blCount[0] = 0;
  for (let b = 1; b <= maxBits; b++) {
    code = (code + blCount[b - 1]) << 1;
    nextCode[b] = code;
  }
  for (let s = 0; s < numSyms; s++) {
    const l = lens[s];
    if (l > 0) codes[s] = bitrevN(nextCode[l]++, l);
  }
}

function emitBlock(src, blockStart, blockLen, tokCnt, isFinal, sc, out, outView, state) {
  const { freqLL, freqD, llLens, llCodes, dLens, dCodes, combined, rleSym, rleExtra, rleEbits, preFreq, preLens, preCodes, tokens } = sc;
  freqLL[256] = 1;
  buildHuffmanCodes(freqLL, 286, 15, llLens, llCodes, sc);

  let hasDist = false;
  for (let i = 0; i < 30; i++) if (freqD[i] > 0) { hasDist = true; break; }
  if (!hasDist) {
    dLens.fill(0); dCodes.fill(0);
    dLens[0] = 1; dLens[1] = 1;
    dCodes[0] = 0; dCodes[1] = 1;
  } else {
    buildHuffmanCodes(freqD, 30, 15, dLens, dCodes, sc);
  }

  let hlit = 286;
  while (hlit > 257 && llLens[hlit - 1] === 0) hlit--;
  let hdist = 30;
  while (hdist > 1 && dLens[hdist - 1] === 0) hdist--;

  combined.set(llLens.subarray(0, hlit), 0);
  combined.set(dLens.subarray(0, hdist), hlit);
  const totalLens = hlit + hdist;

  preFreq.fill(0);
  let rleCnt = 0;
  for (let i = 0; i < totalLens;) {
    const len = combined[i];
    let j = i + 1;
    while (j < totalLens && combined[j] === len) j++;
    let run = j - i;
    i = j;
    if (len === 0) {
      while (run >= 11) {
        const n = run > 138 ? 138 : run;
        rleSym[rleCnt] = 18; rleExtra[rleCnt] = n - 11; rleEbits[rleCnt] = 7;
        preFreq[18]++; rleCnt++; run -= n;
      }
      if (run >= 3) {
        rleSym[rleCnt] = 17; rleExtra[rleCnt] = run - 3; rleEbits[rleCnt] = 3;
        preFreq[17]++; rleCnt++; run = 0;
      }
      while (run-- > 0) {
        rleSym[rleCnt] = 0; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
        preFreq[0]++; rleCnt++;
      }
    } else {
      rleSym[rleCnt] = len; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
      preFreq[len]++; rleCnt++; run--;
      while (run >= 3) {
        const n = run > 6 ? 6 : run;
        rleSym[rleCnt] = 16; rleExtra[rleCnt] = n - 3; rleEbits[rleCnt] = 2;
        preFreq[16]++; rleCnt++; run -= n;
      }
      while (run-- > 0) {
        rleSym[rleCnt] = len; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
        preFreq[len]++; rleCnt++;
      }
    }
  }

  buildHuffmanCodes(preFreq, 19, 7, preLens, preCodes, sc);
  let hclen = 19;
  while (hclen > 4 && preLens[PRECODE_ORDER[hclen - 1]] === 0) hclen--;

  let dynBits = 17 + hclen * 3;
  for (let k = 0; k < rleCnt; k++) dynBits += preLens[rleSym[k]] + rleEbits[k];
  for (let s = 0; s < 286; s++) if (freqLL[s] > 0) dynBits += freqLL[s] * (llLens[s] + (s >= 257 ? LEN_EXTRA[s - 257] : 0));
  for (let s = 0; s < 30; s++) if (freqD[s] > 0) dynBits += freqD[s] * (dLens[s] + DIST_EXTRA[s]);

  let pos = state.pos;
  let bitbuf = state.bitbuf;
  let bitcnt = state.bitcnt;

  const put16 = (val, nbits) => {
    bitbuf |= val << bitcnt;
    bitcnt += nbits;
    if (bitcnt >= 16) {
      outView.setUint16(pos, bitbuf & 0xffff, true);
      pos += 2;
      bitbuf >>>= 16;
      bitcnt -= 16;
    }
  };

  const padToByte = (8 - ((bitcnt + 3) & 7)) & 7;
  const storedBits = 35 + padToByte + blockLen * 8;
  const bfinal = isFinal ? 1 : 0;

  if (blockLen <= 65535 && storedBits <= dynBits) {
    put16(bfinal, 3);
    while (bitcnt >= 8) {
      out[pos++] = bitbuf & 0xff;
      bitbuf >>>= 8;
      bitcnt -= 8;
    }
    if (bitcnt > 0) {
      out[pos++] = bitbuf & 0xff;
      bitbuf = 0;
      bitcnt = 0;
    }
    outView.setUint16(pos, blockLen, true);
    outView.setUint16(pos + 2, (~blockLen) & 0xffff, true);
    pos += 4;
    if (blockLen > 0) out.set(src.subarray(blockStart, blockStart + blockLen), pos);
    pos += blockLen;
    state.pos = pos; state.bitbuf = bitbuf; state.bitcnt = bitcnt;
    return;
  }

  put16(bfinal | 4, 3);
  put16((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10), 14);
  for (let i = 0; i < hclen; i++) put16(preLens[PRECODE_ORDER[i]], 3);
  for (let k = 0; k < rleCnt; k++) {
    const sym = rleSym[k];
    const nl = preLens[sym];
    put16(preCodes[sym] | (rleExtra[k] << nl), nl + rleEbits[k]);
  }

  for (let i = 0; i < tokCnt; i++) {
    const tok = tokens[i];
    if ((tok & 0x80000000) === 0) {
      put16(llCodes[tok], llLens[tok]);
    } else {
      const mlen = (tok >>> 16) & 0x1ff;
      const dist = tok & 0xffff;
      const lslot = LEN_SLOT[mlen];
      const lsym = 257 + lslot;
      put16(llCodes[lsym], llLens[lsym]);
      const leb = LEN_EXTRA[lslot];
      if (leb > 0) put16(mlen - LEN_BASE[lslot], leb);
      const dm1 = dist - 1;
      const dslot = dm1 < 256 ? DIST_SLOT[dm1] : DIST_SLOT[256 + (dm1 >>> 7)];
      put16(dCodes[dslot], dLens[dslot]);
      const deb = DIST_EXTRA[dslot];
      if (deb > 0) put16(dist - DIST_BASE[dslot], deb);
    }
  }
  put16(llCodes[256], llLens[256]);
  state.pos = pos; state.bitbuf = bitbuf; state.bitcnt = bitcnt;
}

function extendMatch(src, srcView, a, b, len, maxLen) {
  while (len + 4 <= maxLen) {
    const diff = (srcView.getUint32(a + len, true) ^ srcView.getUint32(b + len, true)) >>> 0;
    if (diff !== 0) return len + ((31 - Math.clz32((diff & -diff) >>> 0)) >>> 3);
    len += 4;
  }
  while (len < maxLen && src[a + len] === src[b + len]) len++;
  return len;
}

export function compressFast(src, dst, sc) {
  const srcLen = src.length;
  if (dst.length < maxCompressedSize(srcLen)) return 0;
  if (srcLen === 0) {
    dst[0] = 0x03;
    dst[1] = 0x00;
    return 2;
  }

  const srcView = new DataView(src.buffer, src.byteOffset, src.byteLength);
  const outView = new DataView(dst.buffer, dst.byteOffset, dst.byteLength);
  const { head, tokens, freqLL, freqD } = sc;
  head.fill(-1);
  freqLL.fill(0);
  freqD.fill(0);

  const state = { pos: 0, bitbuf: 0, bitcnt: 0 };
  let blockStart = 0, tokCnt = 0, pos = 0;

  while (pos < srcLen) {
    if (pos - blockStart >= BLOCK_SIZE || tokCnt >= BLOCK_SIZE) {
      emitBlock(src, blockStart, pos - blockStart, tokCnt, false, sc, dst, outView, state);
      freqLL.fill(0);
      freqD.fill(0);
      blockStart = pos;
      tokCnt = 0;
    }
    if (pos + 4 <= srcLen) {
      const v = srcView.getUint32(pos, true);
      const h = hash4(v);
      const refLow = head[h];
      head[h] = pos & 0x7fff;
      if (refLow >= 0) {
        let cand = (pos & ~0x7fff) | refLow;
        if (cand >= pos) cand = (cand >= 0x8000 && pos >= 0x8000) ? cand - 0x8000 : pos;
        const dist = pos - cand;
        if (dist >= 1 && dist <= WINDOW_SIZE && srcView.getUint32(cand, true) === v) {
          const maxL = srcLen - pos < 258 ? srcLen - pos : 258;
          const mlen = extendMatch(src, srcView, pos, cand, 4, maxL);
          tokens[tokCnt++] = (0x80000000 | (mlen << 16) | dist) >>> 0;
          freqLL[257 + LEN_SLOT[mlen]]++;
          const dm1 = dist - 1;
          freqD[dm1 < 256 ? DIST_SLOT[dm1] : DIST_SLOT[256 + (dm1 >>> 7)]]++;
          if (pos + mlen + 4 <= srcLen) {
            const mid = pos + (mlen >>> 1);
            head[hash4(srcView.getUint32(mid, true))] = mid & 0x7fff;
          }
          pos += mlen;
          continue;
        }
      }
    }
    const lit = src[pos++];
    tokens[tokCnt++] = lit;
    freqLL[lit]++;
  }

  emitBlock(src, blockStart, pos - blockStart, tokCnt, true, sc, dst, outView, state);
  while (state.bitcnt >= 8) {
    dst[state.pos++] = state.bitbuf & 0xff;
    state.bitbuf >>>= 8;
    state.bitcnt -= 8;
  }
  if (state.bitcnt > 0) dst[state.pos++] = state.bitbuf & 0xff;
  return state.pos;
}

function findChainMatch(src, srcView, pos, headEntry, prev, prevLen, maxChain, niceLen) {
  const srcLen = src.length;
  let bestLen = prevLen < 3 ? 3 : prevLen;
  let bestDist = 0;
  const maxL = srcLen - pos < 258 ? srcLen - pos : 258;
  if (maxL < 4 || bestLen >= maxL || headEntry < 0) return 0;

  const limit = pos > WINDOW_SIZE ? pos - WINDOW_SIZE : 0;
  let cand = (pos & ~0x7fff) | headEntry;
  if (cand >= pos) {
    if (cand < 0x8000) return 0;
    cand -= 0x8000;
  }

  let bestEnd = srcView.getUint16(pos + bestLen - 1, true);
  const head4 = srcView.getUint32(pos, true);

  for (let step = 0; step < maxChain && cand >= limit; step++) {
    if (srcView.getUint16(cand + bestLen - 1, true) === bestEnd && srcView.getUint32(cand, true) === head4) {
      const mlen = extendMatch(src, srcView, pos, cand, 4, maxL);
      if (mlen > bestLen) {
        bestLen = mlen;
        bestDist = pos - cand;
        if (bestLen >= niceLen || bestLen === maxL) break;
        bestEnd = srcView.getUint16(pos + bestLen - 1, true);
      }
    }
    const nextLow = prev[cand & 0x7fff];
    if (nextLow === 0xffff) break;
    let prevCand = (cand & ~0x7fff) | nextLow;
    if (prevCand >= cand) {
      if (prevCand < 0x8000) break;
      prevCand -= 0x8000;
    }
    if (prevCand === cand) break;
    cand = prevCand;
  }
  return bestDist > 0 ? ((bestLen << 16) | bestDist) : 0;
}

export function compressDefault(src, dst, sc) {
  const srcLen = src.length;
  if (dst.length < maxCompressedSize(srcLen)) return 0;
  if (srcLen === 0) {
    dst[0] = 0x03;
    dst[1] = 0x00;
    return 2;
  }

  const srcView = new DataView(src.buffer, src.byteOffset, src.byteLength);
  const outView = new DataView(dst.buffer, dst.byteOffset, dst.byteLength);
  const { head, prev, tokens, freqLL, freqD } = sc;
  head.fill(-1);
  prev.fill(0xffff);
  freqLL.fill(0);
  freqD.fill(0);

  const state = { pos: 0, bitbuf: 0, bitcnt: 0 };
  let blockStart = 0, tokCnt = 0, pos = 0;

  while (pos < srcLen) {
    if (pos - blockStart >= BLOCK_SIZE || tokCnt >= BLOCK_SIZE) {
      emitBlock(src, blockStart, pos - blockStart, tokCnt, false, sc, dst, outView, state);
      freqLL.fill(0);
      freqD.fill(0);
      blockStart = pos;
      tokCnt = 0;
    }

    let mlen = 0, mdist = 0;
    if (pos + 4 <= srcLen) {
      const h = hash4(srcView.getUint32(pos, true));
      const prevHead = head[h];
      prev[pos & 0x7fff] = prevHead < 0 ? 0xffff : prevHead;
      head[h] = pos & 0x7fff;
      const packed = findChainMatch(src, srcView, pos, prevHead, prev, 3, 24, 64);
      if (packed !== 0) {
        mlen = packed >>> 16;
        mdist = packed & 0xffff;
      }
    }

    if (mlen >= 4) {
      if (mlen < 32 && pos + 5 <= srcLen) {
        const h2 = hash4(srcView.getUint32(pos + 1, true));
        const ph2 = head[h2];
        const packed2 = findChainMatch(src, srcView, pos + 1, ph2, prev, mlen, 12, 64);
        const nextLen = packed2 >>> 16;
        if (nextLen > mlen + 1) {
          const lit = src[pos++];
          tokens[tokCnt++] = lit;
          freqLL[lit]++;
          prev[pos & 0x7fff] = ph2 < 0 ? 0xffff : ph2;
          head[h2] = pos & 0x7fff;
          mlen = nextLen;
          mdist = packed2 & 0xffff;
        }
      }
      tokens[tokCnt++] = (0x80000000 | (mlen << 16) | mdist) >>> 0;
      freqLL[257 + LEN_SLOT[mlen]]++;
      const dm1 = mdist - 1;
      freqD[dm1 < 256 ? DIST_SLOT[dm1] : DIST_SLOT[256 + (dm1 >>> 7)]]++;

      const endIns = pos + mlen;
      pos++;
      while (pos < endIns) {
        if (pos + 4 <= srcLen) {
          const hk = hash4(srcView.getUint32(pos, true));
          const ph = head[hk];
          prev[pos & 0x7fff] = ph < 0 ? 0xffff : ph;
          head[hk] = pos & 0x7fff;
        }
        pos++;
      }
      continue;
    }
    const lit = src[pos++];
    tokens[tokCnt++] = lit;
    freqLL[lit]++;
  }

  emitBlock(src, blockStart, pos - blockStart, tokCnt, true, sc, dst, outView, state);
  while (state.bitcnt >= 8) {
    dst[state.pos++] = state.bitbuf & 0xff;
    state.bitbuf >>>= 8;
    state.bitcnt -= 8;
  }
  if (state.bitcnt > 0) dst[state.pos++] = state.bitbuf & 0xff;
  return state.pos;
}

export function decompress(src, dst, outLimit) {
  if (outLimit > dst.length) return -1;
  const srcLen = src.length;
  const srcView = new DataView(src.buffer, src.byteOffset, src.byteLength);
  const dstView = new DataView(dst.buffer, dst.byteOffset, dst.byteLength);
  let inPos = 0, outPos = 0, bitbuf = 0, bitcnt = 0;

  const refill16 = () => {
    if (bitcnt <= 16) {
      if (inPos + 2 <= srcLen) {
        bitbuf = (bitbuf | (srcView.getUint16(inPos, true) << bitcnt)) >>> 0;
        inPos += 2;
        bitcnt += 16;
      } else if (inPos < srcLen) {
        bitbuf = (bitbuf | (src[inPos++] << bitcnt)) >>> 0;
        bitcnt += 8;
      }
    }
    if (bitcnt <= 16 && inPos < srcLen) {
      bitbuf = (bitbuf | (src[inPos++] << bitcnt)) >>> 0;
      bitcnt += 8;
    }
  };

  let isFinal = 0;
  while (!isFinal) {
    if (bitcnt < 3) refill16();
    if (bitcnt < 3) return -1;
    isFinal = bitbuf & 1;
    const btype = (bitbuf >>> 1) & 3;
    bitbuf >>>= 3;
    bitcnt -= 3;

    if (btype === 0) {
      const skip = bitcnt & 7;
      bitcnt -= skip;
      inPos -= bitcnt >> 3;
      bitbuf = 0;
      bitcnt = 0;
      if (inPos + 4 > srcLen) return -1;
      const blen = srcView.getUint16(inPos, true);
      const nlen = srcView.getUint16(inPos + 2, true);
      inPos += 4;
      if (((~blen) & 0xffff) !== nlen) return -1;
      if (inPos + blen > srcLen || outPos + blen > outLimit) return -1;
      if (blen > 0) dst.set(src.subarray(inPos, inPos + blen), outPos);
      inPos += blen;
      outPos += blen;
      continue;
    }

    let llTab, dTab, llBits, dBits;
    if (btype === 1) {
      llTab = FIXED_LITLEN;
      dTab = FIXED_DIST;
      llBits = 9;
      dBits = 5;
    } else if (btype === 2) {
      if (bitcnt < 14) refill16();
      if (bitcnt < 14) return -1;
      const hlit = (bitbuf & 31) + 257;
      const hdist = ((bitbuf >>> 5) & 31) + 1;
      const hclen = ((bitbuf >>> 10) & 15) + 4;
      bitbuf >>>= 14;
      bitcnt -= 14;
      if (hlit > 286 || hdist > 30) return -1;

      INF_PRE_LENS.fill(0);
      for (let i = 0; i < hclen; i++) {
        if (bitcnt < 3) refill16();
        if (bitcnt < 3) return -1;
        INF_PRE_LENS[PRECODE_ORDER[i]] = bitbuf & 7;
        bitbuf >>>= 3;
        bitcnt -= 3;
      }
      if (buildDecodeTable(INF_PRE_LENS, 19, 7, true, INF_PRE) < 0) return -1;

      INF_LENS.fill(0);
      const total = hlit + hdist;
      let idx = 0;
      while (idx < total) {
        if (bitcnt < 15) refill16();
        const pe = INF_PRE[bitbuf & 127];
        const pb = pe & 15;
        if (pb === 0 || bitcnt < pb) return -1;
        const sym = (pe >>> 8) & 0xff;
        bitbuf >>>= pb;
        bitcnt -= pb;
        if (sym < 16) {
          INF_LENS[idx++] = sym;
        } else if (sym === 16) {
          if (idx === 0 || bitcnt < 2) return -1;
          const rep = 3 + (bitbuf & 3);
          bitbuf >>>= 2; bitcnt -= 2;
          if (idx + rep > total) return -1;
          INF_LENS.fill(INF_LENS[idx - 1], idx, idx + rep);
          idx += rep;
        } else if (sym === 17) {
          if (bitcnt < 3) return -1;
          const rep = 3 + (bitbuf & 7);
          bitbuf >>>= 3; bitcnt -= 3;
          if (idx + rep > total) return -1;
          idx += rep;
        } else {
          if (bitcnt < 7) return -1;
          const rep = 11 + (bitbuf & 127);
          bitbuf >>>= 7; bitcnt -= 7;
          if (idx + rep > total) return -1;
          idx += rep;
        }
      }
      llBits = 10;
      dBits = 8;
      if (buildDecodeTable(INF_LENS, hlit, llBits, true, INF_LITLEN) < 0) return -1;
      if (buildDecodeTable(INF_LENS.subarray(hlit, total), hdist, dBits, false, INF_DIST) < 0) return -1;
      llTab = INF_LITLEN;
      dTab = INF_DIST;
    } else return -1;

    const llMask = (1 << llBits) - 1;
    const dMask = (1 << dBits) - 1;

    for (;;) {
      if (bitcnt <= 16) refill16();
      let entry = llTab[bitbuf & llMask];
      if (entry < 0x20000000) {
        const nb = entry & 15;
        if (nb === 0 || bitcnt < nb || outPos >= outLimit) return -1;
        dst[outPos++] = (entry >>> 8) & 0xff;
        bitbuf >>>= nb;
        bitcnt -= nb;
        continue;
      }
      if ((entry & 0x80000000) !== 0) {
        const subBase = (entry >>> 8) & 0x1fffff;
        const subBits = (entry >>> 4) & 15;
        entry = llTab[subBase + ((bitbuf >>> llBits) & ((1 << subBits) - 1))];
        if (entry < 0x20000000) {
          const nb = entry & 15;
          if (nb === 0 || bitcnt < nb || outPos >= outLimit) return -1;
          dst[outPos++] = (entry >>> 8) & 0xff;
          bitbuf >>>= nb;
          bitcnt -= nb;
          continue;
        }
      }
      const nb = entry & 15;
      if (nb === 0 || bitcnt < nb) return -1;
      bitbuf >>>= nb;
      bitcnt -= nb;
      if ((entry & 0x40000000) !== 0) break;

      const leb = (entry >>> 4) & 15;
      if (bitcnt < leb) refill16();
      if (bitcnt < leb) return -1;
      const mlen = ((entry >>> 8) & 0x1fffff) + (bitbuf & ((1 << leb) - 1));
      bitbuf >>>= leb;
      bitcnt -= leb;

      if (bitcnt <= 16) refill16();
      let de = dTab[bitbuf & dMask];
      if ((de & 0x80000000) !== 0) {
        const subBase = (de >>> 8) & 0x1fffff;
        const subBits = (de >>> 4) & 15;
        de = dTab[subBase + ((bitbuf >>> dBits) & ((1 << subBits) - 1))];
      }
      const dnb = de & 15;
      const deb = (de >>> 4) & 15;
      if (dnb === 0 || bitcnt < dnb) return -1;
      bitbuf >>>= dnb;
      bitcnt -= dnb;
      if (bitcnt < deb) refill16();
      if (bitcnt < deb) return -1;
      const dist = ((de >>> 8) & 0x1fffff) + (bitbuf & ((1 << deb) - 1));
      bitbuf >>>= deb;
      bitcnt -= deb;

      if (dist === 0 || dist > outPos || outPos + mlen > outLimit) return -1;
      if (dist >= 4 && outPos + mlen + 4 <= dst.length) {
        const srcBase = outPos - dist;
        for (let copied = 0; copied < mlen; copied += 4) {
          dstView.setUint32(outPos + copied, dstView.getUint32(srcBase + copied, true), true);
        }
      } else if (dist === 1) {
        dst.fill(dst[outPos - 1], outPos, outPos + mlen);
      } else {
        for (let k = 0; k < mlen; k++) dst[outPos + k] = dst[outPos - dist + k];
      }
      outPos += mlen;
    }
  }
  return outPos;
}
