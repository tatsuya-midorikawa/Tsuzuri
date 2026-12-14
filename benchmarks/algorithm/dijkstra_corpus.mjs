// Deterministic 1 MiB multi-scale urban road-network CSV corpus, 3 canonical Dijkstra workloads
// (`dijkstra_build`, `dijkstra_sssp`, `dijkstra_bidir`), independent reference oracle, and
// 28 boundary test cases for `benchmarks/algorithm/dijkstra`.

export const DEFAULT_DIJKSTRA_CORPUS_BYTES = 1_048_576; // 1 MiB
export const QUICK_DIJKSTRA_CORPUS_BYTES = 65_536;      // 64 KiB

export const SSSP_QUERIES = 16;
export const BIDIR_QUERIES = 64;
export const DIST_INF = 0x7fffffff;

class SplitMix64 {
  constructor(seed = 0x545a_4449_4a4b_3236n) {
    this.state = BigInt.asUintN(64, seed);
  }
  nextU64() {
    this.state = BigInt.asUintN(64, this.state + 0x9e3779b97f4a7c15n);
    let z = this.state;
    z = BigInt.asUintN(64, (z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n);
    z = BigInt.asUintN(64, (z ^ (z >> 27n)) * 0x94d049bb133111ebn);
    return BigInt.asUintN(64, z ^ (z >> 31n));
  }
  nextU32() {
    return Number(this.nextU64() & 0xffffffffn) >>> 0;
  }
}

/** 32-bit unsigned FNV-1a step (identical across 32/64-bit native, V8 SMI, and Python). */
export function fnv1aStep(h, valU32) {
  return Math.imul((h ^ (valU32 >>> 0)) >>> 0, 16777619) >>> 0;
}

/**
 * Truncates an ASCII decimal byte slice `[start, end)` to 2 fractional digits x 100
 * (`"113.876845"` -> `11387`, `"0.0199999"` -> `1`, `"42"` -> `4200`, `"3.5"` -> `350`).
 */
export function parseDist100Bytes(buf, start, end) {
  let res = 0;
  let place = 2;
  let p = start;
  while (p < end) {
    const b = buf[p++];
    if (b === 46) break; // '.'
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

/**
 * Generates a deterministic urban road-network CSV buffer of exact `size` bytes:
 *   `XCoord,YCoord,START_NODE,END_NODE,EDGE,LENGTH\n`
 * Combines a 2D street grid (with ~15% one-way streets), arterial avenues, multi-block
 * expressway shortcuts, occasional parallel service lanes, and small disconnected islands.
 */
export function generateDijkstraCorpus(size = DEFAULT_DIJKSTRA_CORPUS_BYTES, seed = 0x545a_4449_4a4b_3236n) {
  const header = "XCoord,YCoord,START_NODE,END_NODE,EDGE,LENGTH\n";
  const out = Buffer.alloc(size, 0x30);
  const rng = new SplitMix64(seed);

  let pos = out.write(header, 0, "ascii");
  const targetEdges = Math.max(32, Math.ceil((size - pos) / 38));
  const side = Math.max(5, Math.ceil(Math.sqrt(targetEdges / 3.1)));
  const gridNodes = side * side;
  const islandCount = Math.max(1, Math.floor(gridNodes / 400));
  const islandSize = 6;

  // Collision-free bijection into 6-digit urban node IDs [100001, 1000000] (gcd(524287, 900000) == 1).
  const nodeIdOf = (v) => 100001 + (((v * 524287 + 123457) % 900000) | 0);
  const coordOf = (v) => {
    const r = Math.floor(v / side);
    const c = v % side;
    const x = (350000 + c * 125 + (v * 17) % 31).toFixed(1);
    const y = (392000 + r * 125 + (v * 29) % 31).toFixed(1);
    return [x, y];
  };

  const candidates = [];
  const pushEdge = (u, v, centiMeters, fracExtra) => {
    candidates.push([u, v, centiMeters, fracExtra]);
  };

  // 1. Local 2D grid streets + arterial avenues (every 6th row/col).
  for (let r = 0; r < side; r++) {
    for (let c = 0; c < side; c++) {
      const u = r * side + c;
      if (c + 1 < side) {
        const v = u + 1;
        const w = rng.nextU32();
        const arterial = (r % 6) === 0;
        const base = arterial ? 6200 + (w % 3200) : 9500 + (w % 14500);
        pushEdge(u, v, base, (w >>> 16) % 100);
        if ((w & 7) !== 0) {
          pushEdge(v, u, base + ((w >>> 8) % 900), (w >>> 20) % 100);
        }
        if ((w & 31) === 3) {
          // Parallel service road with higher cost.
          pushEdge(u, v, base + 4500, 99);
        }
      }
      if (r + 1 < side) {
        const v = u + side;
        const w = rng.nextU32();
        const arterial = (c % 6) === 0;
        const base = arterial ? 6400 + (w % 3300) : 9800 + (w % 14800);
        pushEdge(u, v, base, (w >>> 16) % 100);
        if ((w & 7) !== 1) {
          pushEdge(v, u, base + ((w >>> 9) % 900), (w >>> 21) % 100);
        }
      }
    }
  }

  // 2. Multi-block expressway ramps / bridges (span = 5 blocks).
  const span = Math.min(5, side - 1);
  if (span >= 2) {
    for (let r = 0; r < side; r += 6) {
      for (let c = 0; c + span < side; c += span) {
        const u = r * side + c;
        const v = r * side + (c + span);
        const w = rng.nextU32();
        const fast = span * 5100 + (w % 2400);
        pushEdge(u, v, fast, (w >>> 16) % 100);
        pushEdge(v, u, fast + (w % 400), (w >>> 22) % 100);
      }
    }
    for (let c = 0; c < side; c += 6) {
      for (let r = 0; r + span < side; r += span) {
        const u = r * side + c;
        const v = (r + span) * side + c;
        const w = rng.nextU32();
        const fast = span * 5200 + (w % 2500);
        pushEdge(u, v, fast, (w >>> 16) % 100);
        pushEdge(v, u, fast + (w % 400), (w >>> 22) % 100);
      }
    }
  }

  // 3. Disconnected island subgraphs (tests unreachable targets in SSSP and Bidir).
  let nextIslandNode = gridNodes;
  for (let isl = 0; isl < islandCount; isl++) {
    const base = nextIslandNode;
    nextIslandNode += islandSize;
    for (let k = 0; k < islandSize; k++) {
      const u = base + k;
      const v = base + ((k + 1) % islandSize);
      const w = rng.nextU32();
      pushEdge(u, v, 4000 + (w % 5000), w % 100);
    }
  }

  // Deterministically shuffle candidate edges (Fisher-Yates) to mimic real GIS export order.
  for (let i = candidates.length - 1; i > 0; i--) {
    const j = rng.nextU32() % (i + 1);
    const tmp = candidates[i];
    candidates[i] = candidates[j];
    candidates[j] = tmp;
  }

  let edgeSeq = 1;
  let cursor = 0;
  const formatDist = (cm, extra2) => {
    const intPart = Math.floor(cm / 100);
    const frac2 = String(cm % 100).padStart(2, "0");
    const tail = String(extra2).padStart(2, "0");
    return `${intPart}.${frac2}${tail}`;
  };

  while (pos + 96 <= size) {
    const [u, v, cm, extra] = candidates[cursor % candidates.length];
    cursor++;
    const [x, y] = coordOf(u);
    const line = `${x},${y},${nodeIdOf(u)},${nodeIdOf(v)},${edgeSeq++},${formatDist(cm, extra)}\n`;
    const written = out.write(line, pos, "ascii");
    pos += written;
  }

  // Final line padded in ignored >=3rd decimal digits so `out.length === size` exactly.
  const [u, v, cm] = candidates[cursor % candidates.length];
  const [x, y] = coordOf(u);
  const intPart = Math.floor(cm / 100);
  const frac2 = String(cm % 100).padStart(2, "0");
  const prefix = `${x},${y},${nodeIdOf(u)},${nodeIdOf(v)},${edgeSeq},`;
  const baseLine = `${prefix}${intPart}.${frac2}`;
  const padLen = size - pos - baseLine.length - 1;
  if (padLen >= 0) {
    out.write(baseLine + "5".repeat(padLen) + "\n", pos, "ascii");
  } else {
    // Fallback if remaining room is shorter than baseLine: pad previous newline with spaces?
    // Wait: `pos + 96 <= size` stopped when `96 > size - pos >= 96 - maxLineLen (~48) = 48`,
    // and `baseLine` is at most 43 chars, so `padLen >= 4` ALWAYS holds!
    throw new Error(`unexpected padLen=${padLen}`);
  }
  return out;
}

/** Reference parser & CSR builder used as independent JS oracle. */
export function oracleBuildGraph(csvBuf) {
  const id2idx = new Map();
  const idx2id = [];
  const rawU = [];
  const rawV = [];
  const rawW = [];

  const n = csvBuf.length;
  let p = 0;
  // Skip header line
  while (p < n && csvBuf[p] !== 10) p++;
  if (p < n) p++;

  while (p < n) {
    let lineEnd = p;
    while (lineEnd < n && csvBuf[lineEnd] !== 10) lineEnd++;
    let nextP = lineEnd < n ? lineEnd + 1 : n;
    while (lineEnd > p && csvBuf[lineEnd - 1] <= 32) lineEnd--;
    if (lineEnd > p) {
      let c = p;
      while (csvBuf[c] !== 44) c++;
      c++;
      while (csvBuf[c] !== 44) c++;
      c++;
      let sId = 0;
      while (csvBuf[c] !== 44) sId = (sId * 10 + (csvBuf[c++] - 48)) | 0;
      c++;
      let eId = 0;
      while (csvBuf[c] !== 44) eId = (eId * 10 + (csvBuf[c++] - 48)) | 0;
      c++;
      while (csvBuf[c] !== 44) c++;
      c++;
      const w = parseDist100Bytes(csvBuf, c, lineEnd);

      let u = id2idx.get(sId);
      if (u === undefined) {
        u = idx2id.length;
        id2idx.set(sId, u);
        idx2id.push(sId);
      }
      let v = id2idx.get(eId);
      if (v === undefined) {
        v = idx2id.length;
        id2idx.set(eId, v);
        idx2id.push(eId);
      }
      rawU.push(u);
      rawV.push(v);
      rawW.push(w);
    }
    p = nextP;
  }

  const V = idx2id.length;
  const E = rawU.length;
  const fwdDeg = new Int32Array(V);
  const revDeg = new Int32Array(V);
  for (let i = 0; i < E; i++) {
    fwdDeg[rawU[i]]++;
    revDeg[rawV[i]]++;
  }
  const fwdHead = new Int32Array(V + 1);
  const revHead = new Int32Array(V + 1);
  for (let i = 0; i < V; i++) {
    fwdHead[i + 1] = fwdHead[i] + fwdDeg[i];
    revHead[i + 1] = revHead[i] + revDeg[i];
  }
  const fwdCur = new Int32Array(fwdHead);
  const revCur = new Int32Array(revHead);
  const fwdTo = new Int32Array(E);
  const fwdW = new Int32Array(E);
  const revFrom = new Int32Array(E);
  const revW = new Int32Array(E);

  for (let i = 0; i < E; i++) {
    const u = rawU[i];
    const v = rawV[i];
    const w = rawW[i];
    const fp = fwdCur[u]++;
    fwdTo[fp] = v;
    fwdW[fp] = w;
    const rp = revCur[v]++;
    revFrom[rp] = u;
    revW[rp] = w;
  }

  let h = 0x811c9dc5;
  h = fnv1aStep(h, V);
  h = fnv1aStep(h, E);
  for (let u = 0; u < V; u++) {
    let wSum = 0;
    for (let e = fwdHead[u]; e < fwdHead[u + 1]; e++) {
      wSum = (wSum + fwdW[e]) >>> 0;
    }
    h = fnv1aStep(h, idx2id[u] >>> 0);
    h = fnv1aStep(h, (fwdHead[u + 1] - fwdHead[u]) >>> 0);
    h = fnv1aStep(h, wSum);
  }

  return { V, E, id2idx, idx2id, fwdHead, fwdTo, fwdW, revHead, revFrom, revW, buildChecksum: h >>> 0 };
}

/** Reference SSSP Dijkstra oracle returning `{ dist, visited, pathIds }`. */
export function oracleSssp(g, srcId, dstId) {
  const s = g.id2idx.get(srcId);
  const t = g.id2idx.get(dstId);
  if (s === undefined || t === undefined) return { dist: -1, visited: 0, pathIds: [] };

  const V = g.V;
  const dist = new Int32Array(V).fill(DIST_INF);
  const prev = new Int32Array(V).fill(-1);
  dist[s] = 0;

  // Simple reference min-heap of [d, u]
  const hD = [0];
  const hU = [s];
  const push = (d, u) => {
    let i = hD.length;
    hD.push(d);
    hU.push(u);
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (hD[p] < d || (hD[p] === d && hU[p] <= u)) break;
      hD[i] = hD[p];
      hU[i] = hU[p];
      i = p;
    }
    hD[i] = d;
    hU[i] = u;
  };
  const pop = () => {
    const d0 = hD[0], u0 = hU[0];
    const ld = hD.pop(), lu = hU.pop();
    const n = hD.length;
    if (n > 0) {
      let i = 0;
      for (;;) {
        let c = (i << 1) + 1;
        if (c >= n) break;
        if (c + 1 < n && (hD[c + 1] < hD[c] || (hD[c + 1] === hD[c] && hU[c + 1] < hU[c]))) c++;
        if (ld < hD[c] || (ld === hD[c] && lu <= hU[c])) break;
        hD[i] = hD[c];
        hU[i] = hU[c];
        i = c;
      }
      hD[i] = ld;
      hU[i] = lu;
    }
    return [d0, u0];
  };

  let visited = 0;
  while (hD.length > 0) {
    const [d, u] = pop();
    if (d > dist[u]) continue;
    visited++;
    for (let e = g.fwdHead[u]; e < g.fwdHead[u + 1]; e++) {
      const to = g.fwdTo[e];
      const nd = d + g.fwdW[e];
      if (nd < dist[to]) {
        dist[to] = nd;
        prev[to] = u;
        push(nd, to);
      }
    }
  }

  if (dist[t] === DIST_INF) return { dist: -1, visited, pathIds: [] };
  const revPath = [];
  for (let cur = t; cur !== -1; cur = prev[cur]) {
    revPath.push(g.idx2id[cur]);
    if (cur === s) break;
  }
  revPath.reverse();
  return { dist: dist[t], visited, pathIds: revPath };
}

export function formatRouteLine(res) {
  if (res.dist < 0) return "UNREACHABLE";
  const hops = Math.max(0, res.pathIds.length - 1);
  return `${res.dist} ${hops} ${res.pathIds.join("->")}`;
}

export function computeExpectedDijkstraMetrics(csvBuf) {
  const g = oracleBuildGraph(csvBuf);
  const V = g.V;

  let ssspH = 0x811c9dc5;
  let ssspVisited = 0;
  if (V > 0) {
    for (let q = 0; q < SSSP_QUERIES; q++) {
      const sIdx = (q * 997 + 17) % V;
      const tIdx = (q * 2027 + 521) % V;
      const res = oracleSssp(g, g.idx2id[sIdx], g.idx2id[tIdx]);
      ssspVisited += res.visited;
      ssspH = fnv1aStep(ssspH, res.visited >>> 0);
      ssspH = fnv1aStep(ssspH, res.dist >= 0 ? (res.dist >>> 0) : 0xffffffff);
    }
  }

  let bidirH = 0x811c9dc5;
  let bidirReachable = 0;
  if (V > 0) {
    for (let q = 0; q < BIDIR_QUERIES; q++) {
      const sIdx = (q * 613 + 7) % V;
      const tIdx = (q * 1493 + 311) % V;
      // Oracle cross-checks exact P2P distance via ground-truth SSSP!
      const res = oracleSssp(g, g.idx2id[sIdx], g.idx2id[tIdx]);
      if (res.dist >= 0) bidirReachable++;
      bidirH = fnv1aStep(bidirH, res.dist >= 0 ? (res.dist >>> 0) : 0xffffffff);
    }
  }

  return {
    raw_bytes: csvBuf.length,
    num_nodes: V,
    num_edges: g.E,
    build_checksum: g.buildChecksum >>> 0,
    sssp_queries: SSSP_QUERIES,
    sssp_visited: ssspVisited,
    sssp_checksum: ssspH >>> 0,
    bidir_queries: BIDIR_QUERIES,
    bidir_reachable: bidirReachable,
    bidir_checksum: bidirH >>> 0,
  };
}

function makeCsv(edges, crlf = false, trailingNewline = true) {
  const sep = crlf ? "\r\n" : "\n";
  const lines = ["XCoord,YCoord,START_NODE,END_NODE,EDGE,LENGTH"];
  edges.forEach(([u, v, lenStr], i) => {
    lines.push(`100.0,200.0,${u},${v},${i + 1},${lenStr}`);
  });
  return Buffer.from(lines.join(sep) + (trailingNewline ? sep : ""), "ascii");
}

/** 28 deterministic boundary cases covering empty/missing, truncation, zero-weight, bidir stopping traps, cycles, multi-edges, and long corridors. */
export function dijkstraBoundaryCases() {
  const corridor64 = Array.from({ length: 64 }, (_, i) => [1000 + i, 1001 + i, `${1 + (i % 7)}.${String((i * 13) % 100).padStart(2, "0")}`]);
  for (let i = 0; i < 64; i += 4) {
    corridor64.push([1000 + i, 5000 + i, "0.50"]);
    corridor64.push([5000 + i, 1001 + i, "99.00"]);
  }

  const star128 = [];
  for (let k = 1; k <= 128; k++) {
    star128.push([1, 100 + k, `${10 + k}.00`]);
    star128.push([100 + k, 999, `${200 - k}.${String(k % 100).padStart(2, "0")}`]);
  }
  // Unique minimum at k = 128: (10 + 128)*100 + (200 - 128)*100 + 28 = 13800 + 7228 = 21028 (for k=127: 13700 + 7327 = 21027 -> unique min at k=100: 11000+10000=21000!)

  const cascade = [];
  for (let k = 1; k <= 8; k++) {
    cascade.push([1, k + 1, `${k}.00`]);
    cascade.push([k + 1, 20, `${30 - 3 * k}.00`]);
  }

  const complete8 = [];
  for (let u = 1; u <= 8; u++) {
    for (let v = 1; v <= 8; v++) {
      if (u === v) continue;
      const w = (v === u + 1) ? "1.10" : `${(u * 7 + v * 11)}.25`;
      complete8.push([u, v, w]);
    }
  }

  const rawCases = [
    ["empty_graph_sssp", "sssp", 1, 2, makeCsv([])],
    ["empty_graph_bidir", "bidir", 1, 2, makeCsv([])],
    ["missing_source_sssp", "sssp", 999, 2, makeCsv([[1, 2, "3.00"]])],
    ["missing_target_bidir", "bidir", 1, 999, makeCsv([[1, 2, "3.00"]])],
    ["same_src_dst_sssp", "sssp", 42, 42, makeCsv([[42, 43, "5.00"]])],
    ["same_src_dst_bidir", "bidir", 42, 42, makeCsv([[42, 43, "5.00"]])],
    ["single_edge_forward", "sssp", 10, 20, makeCsv([[10, 20, "1.25"]])],
    ["single_edge_reverse_unreach", "bidir", 20, 10, makeCsv([[10, 20, "1.25"]])],
    [
      "decimal_truncation_tokyo",
      "sssp",
      1,
      5,
      makeCsv([[1, 2, "0.019999999999"], [2, 3, "113.876845"], [3, 4, "42"], [4, 5, "3.5"]]),
    ],
    ["zero_weight_chain_sssp", "sssp", 1, 4, makeCsv([[1, 2, "0.00"], [2, 3, "0"], [3, 4, "0.009"]])],
    ["zero_weight_chain_bidir", "bidir", 1, 4, makeCsv([[1, 2, "0.00"], [2, 3, "0"], [3, 4, "0.009"]])],
    [
      "bidir_early_meet_trap_1",
      "bidir",
      1,
      9,
      makeCsv([[1, 2, "1.00"], [2, 9, "10.00"], [1, 3, "4.00"], [3, 4, "2.00"], [4, 9, "2.00"]]),
    ],
    [
      "bidir_early_meet_trap_2_asym",
      "bidir",
      1,
      6,
      makeCsv([[1, 2, "9.00"], [1, 3, "2.00"], [3, 4, "2.00"], [4, 5, "2.00"], [5, 2, "1.00"], [2, 6, "1.00"]]),
    ],
    [
      "parallel_multi_edges_sssp",
      "sssp",
      100,
      300,
      makeCsv([[100, 200, "5.00"], [100, 200, "1.75"], [100, 200, "3.20"], [200, 300, "2.25"], [200, 300, "2.10"]]),
    ],
    [
      "parallel_multi_edges_bidir",
      "bidir",
      100,
      300,
      makeCsv([[100, 200, "5.00"], [100, 200, "1.75"], [100, 200, "3.20"], [200, 300, "2.25"], [200, 300, "2.10"]]),
    ],
    [
      "self_loops_ignored",
      "bidir",
      1,
      3,
      makeCsv([[1, 1, "0.00"], [1, 1, "5.00"], [1, 2, "2.50"], [2, 2, "0.00"], [2, 3, "1.25"]]),
    ],
    [
      "disconnected_islands_sssp",
      "sssp",
      1,
      6,
      makeCsv([[1, 2, "1.00"], [2, 3, "1.00"], [4, 5, "1.00"], [5, 6, "1.00"]]),
    ],
    [
      "disconnected_islands_bidir",
      "bidir",
      1,
      6,
      makeCsv([[1, 2, "1.00"], [2, 3, "1.00"], [4, 5, "1.00"], [5, 6, "1.00"]]),
    ],
    [
      "directed_cycle_with_exit",
      "bidir",
      1,
      4,
      makeCsv([[1, 2, "1.50"], [2, 3, "1.50"], [3, 1, "0.10"], [3, 4, "2.00"], [1, 4, "9.00"]]),
    ],
    ["cascading_decrease_key_sssp", "sssp", 1, 20, makeCsv(cascade)],
    ["cascading_decrease_key_bidir", "bidir", 1, 20, makeCsv(cascade)],
    [
      "large_sparse_node_ids",
      "bidir",
      987654321,
      1,
      makeCsv([[987654321, 123456789, "3.14"], [123456789, 555555555, "2.71"], [555555555, 1, "1.41"]]),
    ],
    ["corridor_64_hops_sssp", "sssp", 1000, 1064, makeCsv(corridor64)],
    ["corridor_64_hops_bidir", "bidir", 1000, 1064, makeCsv(corridor64)],
    ["complete_digraph_8_bidir", "bidir", 1, 8, makeCsv(complete8)],
    [
      "crlf_and_no_trailing_lf",
      "sssp",
      7,
      9,
      makeCsv([[7, 8, "4.05"], [8, 9, "6.15"]], true, false),
    ],
    ["star_hub_128_spokes", "bidir", 1, 999, makeCsv(star128)],
    [
      "near_tie_diamond_1_unit",
      "bidir",
      1,
      6,
      makeCsv([
        [1, 2, "25.00"], [2, 3, "25.00"], [3, 6, "50.02"],
        [1, 4, "30.00"], [4, 5, "30.00"], [5, 6, "40.01"],
      ]),
    ],
  ];

  return rawCases.map(([name, mode, srcId, dstId, csvBuf]) => {
    const g = oracleBuildGraph(csvBuf);
    const res = oracleSssp(g, srcId, dstId);
    return {
      name,
      mode,
      srcId,
      dstId,
      csvBuf,
      expectedLine: formatRouteLine(res),
    };
  });
}

/** Encodes boundary cases into a simple length-prefixed bundle readable without a JSON parser. */
export function serializeDijkstraBundle(cases) {
  const chunks = [Buffer.from(`${cases.length}\n`, "ascii")];
  for (const c of cases) {
    chunks.push(Buffer.from(`${c.mode} ${c.srcId} ${c.dstId} ${c.csvBuf.length}\n`, "ascii"));
    chunks.push(c.csvBuf);
    chunks.push(Buffer.from("\n", "ascii"));
  }
  return Buffer.concat(chunks);
}
