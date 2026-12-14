import fs from "node:fs";
import { performance } from "node:perf_hooks";
import {
  buildGraph,
  createScratch,
  graphChecksum,
  queryBidir,
  querySssp,
  runBidirBatch,
  runSsspBatch,
} from "./dijkstra.mjs";

let sink = 0;

function readUint(buf, p, delim) {
  let v = 0;
  while (p < buf.length && buf[p] !== delim) {
    v = v * 10 + (buf[p++] - 48);
  }
  return [v, p + 1];
}

function runCheck(bundlePath, outPath) {
  const buf = fs.readFileSync(bundlePath);
  const lines = [];
  let [numCases, p] = readUint(buf, 0, 10);

  for (let c = 0; c < numCases; c++) {
    const isSssp = buf[p] === 115;
    while (p < buf.length && buf[p] !== 32) p++;
    p++;
    let srcId, dstId, clen;
    [srcId, p] = readUint(buf, p, 32);
    [dstId, p] = readUint(buf, p, 32);
    [clen, p] = readUint(buf, p, 10);
    const csv = buf.subarray(p, p + clen);
    p += clen + 1;

    const g = buildGraph(csv);
    const sc = createScratch(g);
    const res = isSssp ? querySssp(g, sc, srcId, dstId) : queryBidir(g, sc, srcId, dstId);
    if (res.dist < 0) {
      lines.push("UNREACHABLE");
    } else {
      const hops = res.routeLen > 0 ? res.routeLen - 1 : 0;
      const parts = [];
      for (let i = 0; i < res.routeLen; i++) parts.push(String(sc.route[i]));
      lines.push(`${res.dist} ${hops} ${parts.join("->")}`);
    }
  }
  fs.writeFileSync(outPath, `${lines.join("\n")}\n`, "utf8");
  return 0;
}

const args = process.argv.slice(2);
if (args.length < 1) process.exit(2);

if (args[0] === "check") {
  if (args.length !== 3) process.exit(2);
  process.exit(runCheck(args[1], args[2]));
} else if (args[0] === "rss") {
  if (args.length !== 4) process.exit(2);
  const csv = fs.readFileSync(args[2]);
  const expected = Number(args[3]);
  const g = buildGraph(csv);
  const sc = createScratch(g);
  const res = args[1] === "sssp" ? runSsspBatch(g, sc) : runBidirBatch(g, sc);
  sink ^= res.checksum ^ res.routeAcc;
  process.exit(res.primary === expected ? 0 : 1);
} else if (args[0] === "bench") {
  if (args.length !== 4) process.exit(2);
  const csv = fs.readFileSync(args[1]);
  const warmups = Number(args[2]);
  const samples = Number(args[3]);

  const tBuild = [];
  const tSssp = [];
  const tBidir = [];

  let g = null;
  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    g = buildGraph(csv);
    const dt = performance.now() - t0;
    sink ^= g.numNodes ^ g.numEdges;
    if (i >= 0) tBuild.push(Number(dt.toFixed(6)));
  }
  const buildCsum = graphChecksum(g);
  const sc = createScratch(g);

  let rSssp = null;
  let rBidir = null;
  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    rSssp = runSsspBatch(g, sc);
    const dt = performance.now() - t0;
    sink ^= rSssp.checksum ^ rSssp.routeAcc;
    if (i >= 0) tSssp.push(Number(dt.toFixed(6)));
  }
  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    rBidir = runBidirBatch(g, sc);
    const dt = performance.now() - t0;
    sink ^= rBidir.checksum ^ rBidir.routeAcc;
    if (i >= 0) tBidir.push(Number(dt.toFixed(6)));
  }

  if (sink === 0xdeadbeef) console.error(sink);
  console.log(
    JSON.stringify({
      raw_bytes: csv.length,
      num_nodes: g.numNodes,
      num_edges: g.numEdges,
      build_checksum: buildCsum,
      sssp_visited: rSssp.primary,
      sssp_checksum: rSssp.checksum,
      bidir_reachable: rBidir.primary,
      bidir_checksum: rBidir.checksum,
      build_ms: tBuild,
      sssp_ms: tSssp,
      bidir_ms: tBidir,
    }),
  );
} else {
  process.exit(2);
}
