export const DIST_INF = 0x7fffffff;
export const SSSP_QUERIES = 16;
export const BIDIR_QUERIES = 64;

function fnv1a(h, v) {
  return Math.imul((h ^ v) >>> 0, 16777619) >>> 0;
}

function parseDist100(buf, p, end) {
  let res = 0;
  let place = 2;
  while (p < end) {
    const b = buf[p++];
    if (b === 46) break;
    res = (res * 10 + (b - 48)) | 0;
  }
  while (p < end && place > 0) {
    res = (res * 10 + (buf[p++] - 48)) | 0;
    place--;
  }
  while (place > 0) {
    res = (res * 10) | 0;
    place--;
  }
  return res;
}

function growIdTable(oldKeys, oldVals, shift) {
  const nextLog2 = (32 - shift) + 1;
  const cap = 1 << nextLog2;
  const nextMask = cap - 1;
  const nextShift = 32 - nextLog2;
  const keys = new Int32Array(cap);
  const vals = new Int32Array(cap);
  vals.fill(-1);
  for (let i = 0; i < oldVals.length; i++) {
    const v = oldVals[i];
    if (v >= 0) {
      const k = oldKeys[i];
      let pos = (Math.imul(k, 0x9e3779b9) >>> nextShift) & nextMask;
      while (vals[pos] >= 0) pos = (pos + 1) & nextMask;
      keys[pos] = k;
      vals[pos] = v;
    }
  }
  return { keys, vals, mask: nextMask, shift: nextShift };
}

function growInt32(arr, newCap) {
  const next = new Int32Array(newCap);
  next.set(arr);
  return next;
}

export function buildGraph(csv) {
  const len = csv.length;
  const estEdges = len > 64 ? ((len - 46) >> 5) + 32 : 32;
  let log2 = 6;
  while ((1 << log2) < estEdges * 2) log2++;
  const initCap = 1 << log2;
  let idKeys = new Int32Array(initCap);
  let idVals = new Int32Array(initCap);
  idVals.fill(-1);
  let idMask = initCap - 1;
  let idShift = 32 - log2;

  let idx2id = new Int32Array(estEdges);
  let fwdDeg = new Int32Array(estEdges);
  let revDeg = new Int32Array(estEdges);
  let rawU = new Int32Array(estEdges);
  let rawV = new Int32Array(estEdges);
  let rawW = new Int32Array(estEdges);

  let numNodes = 0;
  let numEdges = 0;

  const nl0 = csv.indexOf(10);
  let p = nl0 >= 0 ? nl0 + 1 : len;

  while (p < len) {
    const nl = csv.indexOf(10, p);
    let lineEnd = nl >= 0 ? nl : len;
    const nextP = nl >= 0 ? nl + 1 : len;
    while (lineEnd > p && csv[lineEnd - 1] <= 32) lineEnd--;
    if (lineEnd > p) {
      let c = p;
      while (csv[c] !== 44) c++;
      c++;
      while (csv[c] !== 44) c++;
      c++;
      let sId = 0;
      while (csv[c] !== 44) sId = (sId * 10 + (csv[c++] - 48)) | 0;
      c++;
      let eId = 0;
      while (csv[c] !== 44) eId = (eId * 10 + (csv[c++] - 48)) | 0;
      c++;
      while (csv[c] !== 44) c++;
      c++;
      const w = parseDist100(csv, c, lineEnd);

      if ((numNodes + 2) * 2 >= idVals.length) {
        const grown = growIdTable(idKeys, idVals, idShift);
        idKeys = grown.keys;
        idVals = grown.vals;
        idMask = grown.mask;
        idShift = grown.shift;
      }
      if (numNodes + 2 >= idx2id.length) {
        const nc = idx2id.length * 2;
        idx2id = growInt32(idx2id, nc);
        fwdDeg = growInt32(fwdDeg, nc);
        revDeg = growInt32(revDeg, nc);
      }

      let posU = (Math.imul(sId, 0x9e3779b9) >>> idShift) & idMask;
      let u = -1;
      for (;;) {
        const sv = idVals[posU];
        if (sv < 0) {
          u = numNodes++;
          idKeys[posU] = sId;
          idVals[posU] = u;
          idx2id[u] = sId;
          break;
        }
        if (idKeys[posU] === sId) {
          u = sv;
          break;
        }
        posU = (posU + 1) & idMask;
      }

      let posV = (Math.imul(eId, 0x9e3779b9) >>> idShift) & idMask;
      let v = -1;
      for (;;) {
        const sv = idVals[posV];
        if (sv < 0) {
          v = numNodes++;
          idKeys[posV] = eId;
          idVals[posV] = v;
          idx2id[v] = eId;
          break;
        }
        if (idKeys[posV] === eId) {
          v = sv;
          break;
        }
        posV = (posV + 1) & idMask;
      }

      fwdDeg[u]++;
      revDeg[v]++;
      if (numEdges >= rawU.length) {
        const ec = rawU.length * 2;
        rawU = growInt32(rawU, ec);
        rawV = growInt32(rawV, ec);
        rawW = growInt32(rawW, ec);
      }
      rawU[numEdges] = u;
      rawV[numEdges] = v;
      rawW[numEdges] = w;
      numEdges++;
    }
    p = nextP;
  }

  const fwdHead = new Int32Array(numNodes + 1);
  const revHead = new Int32Array(numNodes + 1);
  const fCur = new Int32Array(numNodes + 1);
  const rCur = new Int32Array(numNodes + 1);
  let fOff = 0;
  let rOff = 0;
  for (let i = 0; i < numNodes; i++) {
    fwdHead[i] = fCur[i] = fOff;
    fOff += fwdDeg[i];
    revHead[i] = rCur[i] = rOff;
    rOff += revDeg[i];
  }
  fwdHead[numNodes] = fOff;
  revHead[numNodes] = rOff;

  const fwdTo = new Int32Array(numEdges);
  const fwdW = new Int32Array(numEdges);
  const revFrom = new Int32Array(numEdges);
  const revW = new Int32Array(numEdges);
  for (let i = 0; i < numEdges; i++) {
    const u = rawU[i];
    const v = rawV[i];
    const wt = rawW[i];
    const fp = fCur[u]++;
    fwdTo[fp] = v;
    fwdW[fp] = wt;
    const rp = rCur[v]++;
    revFrom[rp] = u;
    revW[rp] = wt;
  }

  return {
    numNodes,
    numEdges,
    idx2id: idx2id.subarray(0, numNodes),
    idKeys,
    idVals,
    idMask,
    idShift,
    fwdHead,
    fwdTo,
    fwdW,
    revHead,
    revFrom,
    revW,
  };
}

export function findNode(g, key) {
  if (g.numNodes === 0) return -1;
  const keys = g.idKeys;
  const vals = g.idVals;
  const mask = g.idMask;
  let pos = (Math.imul(key, 0x9e3779b9) >>> g.idShift) & mask;
  for (;;) {
    const v = vals[pos];
    if (v < 0) return -1;
    if (keys[pos] === key) return v;
    pos = (pos + 1) & mask;
  }
}

export function graphChecksum(g) {
  let h = 0x811c9dc5;
  h = fnv1a(h, g.numNodes >>> 0);
  h = fnv1a(h, g.numEdges >>> 0);
  const { fwdHead, fwdW, idx2id } = g;
  for (let u = 0; u < g.numNodes; u++) {
    const beg = fwdHead[u];
    const fin = fwdHead[u + 1];
    let wSum = 0;
    for (let e = beg; e < fin; e++) wSum = (wSum + fwdW[e]) >>> 0;
    h = fnv1a(h, idx2id[u] >>> 0);
    h = fnv1a(h, (fin - beg) >>> 0);
    h = fnv1a(h, wSum);
  }
  return h >>> 0;
}

export function createScratch(g) {
  const v = Math.max(g.numNodes, 1);
  const hcap = Math.max(g.numEdges + 16, 64);
  return {
    dist: new Int32Array(v),
    prev: new Int32Array(v),
    stampF: new Uint32Array(v),
    stampB: new Uint32Array(v),
    distF: new Int32Array(v),
    distB: new Int32Array(v),
    prevF: new Int32Array(v),
    prevB: new Int32Array(v),
    epoch: 0,
    heapAD: new Int32Array(hcap),
    heapAU: new Int32Array(hcap),
    heapBD: new Int32Array(hcap),
    heapBU: new Int32Array(hcap),
    route: new Int32Array(v),
  };
}

function heapPush(hd, hu, i, d, u) {
  while (i > 0) {
    const p = (i - 1) >> 2;
    const pd = hd[p];
    const pu = hu[p];
    if (d > pd || (d === pd && u >= pu)) break;
    hd[i] = pd;
    hu[i] = pu;
    i = p;
  }
  hd[i] = d;
  hu[i] = u;
}

function heapPopDown(hd, hu, newLen) {
  if (newLen > 0) {
    const md = hd[newLen];
    const mu = hu[newLen];
    let i = 0;
    while ((i << 2) + 4 <= newLen) {
      const c0 = (i << 2) + 1;
      const d0 = hd[c0], u0 = hu[c0];
      const d1 = hd[c0 + 1], u1 = hu[c0 + 1];
      const d2 = hd[c0 + 2], u2 = hu[c0 + 2];
      const d3 = hd[c0 + 3], u3 = hu[c0 + 3];
      let m01D = d0, m01U = u0, m01I = c0;
      if (d1 < d0 || (d1 === d0 && u1 < u0)) { m01D = d1; m01U = u1; m01I = c0 + 1; }
      let m23D = d2, m23U = u2, m23I = c0 + 2;
      if (d3 < d2 || (d3 === d2 && u3 < u2)) { m23D = d3; m23U = u3; m23I = c0 + 3; }
      let bestD = m01D, bestU = m01U, bestI = m01I;
      if (m23D < m01D || (m23D === m01D && m23U < m01U)) { bestD = m23D; bestU = m23U; bestI = m23I; }
      if (md < bestD || (md === bestD && mu <= bestU)) {
        hd[i] = md;
        hu[i] = mu;
        return;
      }
      hd[i] = bestD;
      hu[i] = bestU;
      i = bestI;
    }
    const c0 = (i << 2) + 1;
    if (c0 < newLen) {
      let bestI = c0;
      let bestD = hd[c0];
      let bestU = hu[c0];
      for (let c = c0 + 1; c < newLen; c++) {
        const cd = hd[c];
        const cu = hu[c];
        if (cd < bestD || (cd === bestD && cu < bestU)) {
          bestD = cd;
          bestU = cu;
          bestI = c;
        }
      }
      if (md > bestD || (md === bestD && mu > bestU)) {
        hd[i] = bestD;
        hu[i] = bestU;
        i = bestI;
      }
    }
    hd[i] = md;
    hu[i] = mu;
  }
}

function ssspCore(g, sc, src) {
  const { numNodes, fwdHead, fwdTo, fwdW } = g;
  const { dist, prev, heapAD: hd, heapAU: hu } = sc;
  dist.fill(DIST_INF, 0, numNodes);
  dist[src] = 0;
  prev[src] = -1;
  hd[0] = 0;
  hu[0] = src;
  let hlen = 1;
  let visited = 0;

  while (hlen > 0) {
    const d = hd[0];
    const u = hu[0];
    heapPopDown(hd, hu, --hlen);
    if (d > dist[u]) continue;
    visited++;
    const beg = fwdHead[u];
    const fin = fwdHead[u + 1];
    for (let idx = beg; idx < fin; idx++) {
      const to = fwdTo[idx];
      const nd = (d + fwdW[idx]) | 0;
      if (nd < dist[to]) {
        dist[to] = nd;
        prev[to] = u;
        heapPush(hd, hu, hlen++, nd, to);
      }
    }
  }
  return visited;
}

function extractSsspRoute(ids, prev, src, dst, outRoute) {
  let n = 0;
  for (let cur = dst; cur >= 0; cur = prev[cur]) {
    outRoute[n++] = ids[cur];
    if (cur === src) break;
  }
  for (let lo = 0, hi = n - 1; lo < hi; lo++, hi--) {
    const tmp = outRoute[lo];
    outRoute[lo] = outRoute[hi];
    outRoute[hi] = tmp;
  }
  return n;
}

export function querySssp(g, sc, srcId, dstId) {
  const s = findNode(g, srcId);
  const t = findNode(g, dstId);
  if (s < 0 || t < 0) return { dist: -1, visited: 0, routeLen: 0 };
  const visited = ssspCore(g, sc, s);
  const ans = sc.dist[t];
  if (ans === DIST_INF) return { dist: -1, visited, routeLen: 0 };
  return { dist: ans, visited, routeLen: extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route) };
}

export function runSsspBatch(g, sc) {
  const vCnt = g.numNodes;
  if (vCnt === 0) return { primary: 0, checksum: 0x811c9dc5, routeAcc: 0 };
  let h = 0x811c9dc5;
  let totalVis = 0;
  let routeAcc = 0;

  for (let q = 0; q < SSSP_QUERIES; q++) {
    const s = (q * 997 + 17) % vCnt;
    const t = (q * 2027 + 521) % vCnt;
    const vis = ssspCore(g, sc, s);
    const d = sc.dist[t];
    totalVis += vis;
    h = fnv1a(h, vis >>> 0);
    if (d < DIST_INF) {
      h = fnv1a(h, d >>> 0);
      routeAcc += extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route);
    } else {
      h = fnv1a(h, 0xffffffff);
    }
  }
  return { primary: totalVis, checksum: h >>> 0, routeAcc };
}

function bidirCore(g, sc, ep, s, t) {
  const { fwdHead, fwdTo, fwdW, revHead, revFrom, revW } = g;
  const { stampF, stampB, distF, distB, prevF, prevB, heapAD: fD, heapAU: fU, heapBD: bD, heapBU: bU } = sc;

  stampF[s] = ep;
  distF[s] = 0;
  prevF[s] = -1;
  stampB[t] = ep;
  distB[t] = 0;
  prevB[t] = -1;

  fD[0] = 0;
  fU[0] = s;
  bD[0] = 0;
  bU[0] = t;
  let lenF = 1;
  let lenB = 1;

  let mu = DIST_INF;
  let meet = -1;

  while (lenF > 0 && lenB > 0) {
    while (lenF > 0 && fD[0] > distF[fU[0]]) heapPopDown(fD, fU, --lenF);
    if (lenF === 0) break;
    while (lenB > 0 && bD[0] > distB[bU[0]]) heapPopDown(bD, bU, --lenB);
    if (lenB === 0) break;

    const topF = fD[0];
    const topB = bD[0];
    if (topF + topB >= mu) break;

    if (topF <= topB) {
      const d = topF;
      const u = fU[0];
      heapPopDown(fD, fU, --lenF);
      const beg = fwdHead[u];
      const fin = fwdHead[u + 1];
      for (let idx = beg; idx < fin; idx++) {
        const to = fwdTo[idx];
        const nd = (d + fwdW[idx]) | 0;
        const curF = stampF[to] === ep ? distF[to] : DIST_INF;
        if (nd < curF) {
          stampF[to] = ep;
          distF[to] = nd;
          prevF[to] = u;
          heapPush(fD, fU, lenF++, nd, to);
          if (stampB[to] === ep) {
            const cand = nd + distB[to];
            if (cand < mu) {
              mu = cand;
              meet = to;
            }
          }
        }
      }
    } else {
      const d = topB;
      const u = bU[0];
      heapPopDown(bD, bU, --lenB);
      const beg = revHead[u];
      const fin = revHead[u + 1];
      for (let idx = beg; idx < fin; idx++) {
        const frm = revFrom[idx];
        const nd = (d + revW[idx]) | 0;
        const curB = stampB[frm] === ep ? distB[frm] : DIST_INF;
        if (nd < curB) {
          stampB[frm] = ep;
          distB[frm] = nd;
          prevB[frm] = u;
          heapPush(bD, bU, lenB++, nd, frm);
          if (stampF[frm] === ep) {
            const cand = distF[frm] + nd;
            if (cand < mu) {
              mu = cand;
              meet = frm;
            }
          }
        }
      }
    }
  }
  return { dist: meet < 0 ? -1 : mu, meet };
}

function stitchBidirRoute(ids, pf, pb, meet, outRoute) {
  let n = 0;
  for (let cur = meet; cur >= 0; cur = pf[cur]) outRoute[n++] = ids[cur];
  for (let lo = 0, hi = n - 1; lo < hi; lo++, hi--) {
    const tmp = outRoute[lo];
    outRoute[lo] = outRoute[hi];
    outRoute[hi] = tmp;
  }
  for (let cur = pb[meet]; cur >= 0; cur = pb[cur]) outRoute[n++] = ids[cur];
  return n;
}

function bumpEpoch(sc) {
  let ep = (sc.epoch + 1) >>> 0;
  if (ep === 0) {
    sc.stampF.fill(0);
    sc.stampB.fill(0);
    ep = 1;
  }
  sc.epoch = ep;
  return ep;
}

export function queryBidir(g, sc, srcId, dstId) {
  const s = findNode(g, srcId);
  const t = findNode(g, dstId);
  if (s < 0 || t < 0) return { dist: -1, routeLen: 0 };
  if (s === t) {
    sc.route[0] = srcId;
    return { dist: 0, routeLen: 1 };
  }
  const ep = bumpEpoch(sc);
  const res = bidirCore(g, sc, ep, s, t);
  if (res.dist < 0) return { dist: -1, routeLen: 0 };
  return { dist: res.dist, routeLen: stitchBidirRoute(g.idx2id, sc.prevF, sc.prevB, res.meet, sc.route) };
}

export function runBidirBatch(g, sc) {
  const vCnt = g.numNodes;
  if (vCnt === 0) return { primary: 0, checksum: 0x811c9dc5, routeAcc: 0 };
  let h = 0x811c9dc5;
  let reachable = 0;
  let routeAcc = 0;

  for (let q = 0; q < BIDIR_QUERIES; q++) {
    const s = (q * 613 + 7) % vCnt;
    const t = (q * 1493 + 311) % vCnt;
    if (s === t) {
      sc.route[0] = g.idx2id[s];
      reachable++;
      routeAcc++;
      h = fnv1a(h, 0);
    } else {
      const ep = bumpEpoch(sc);
      const res = bidirCore(g, sc, ep, s, t);
      if (res.dist >= 0) {
        reachable++;
        h = fnv1a(h, res.dist >>> 0);
        routeAcc += stitchBidirRoute(g.idx2id, sc.prevF, sc.prevB, res.meet, sc.route);
      } else {
        h = fnv1a(h, 0xffffffff);
      }
    }
  }
  return { primary: reachable, checksum: h >>> 0, routeAcc };
}
