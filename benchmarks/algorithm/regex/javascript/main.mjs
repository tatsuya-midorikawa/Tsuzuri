import { readFileSync, writeFileSync } from "node:fs";
import { CompiledRegex, MAX_GROUPS, Scratch } from "./regex_engine.mjs";

const PAT_PREFILTER = Buffer.from(String.raw`\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b`, "utf8");
const PAT_DFA       = Buffer.from(String.raw`[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?`, "utf8");
const PAT_CAPTURES  = Buffer.from(String.raw`\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us`, "utf8");

export let sink = 0;

function readUint(buf, p, delim) {
  let v = 0;
  while (p < buf.length && buf[p] !== delim) v = v * 10 + (buf[p++] - 48);
  return [v, p + 1];
}

function runCheck(bundlePath, outPath) {
  const buf = readFileSync(bundlePath);
  let [numCases, p] = readUint(buf, 0, 10);
  const lines = [];

  for (let c = 0; c < numCases; c++) {
    const isFind = buf[p] === 102;
    while (p < buf.length && buf[p] !== 32) p++;
    p++;
    const [plen, p1] = readUint(buf, p, 32);
    const [tlen, p2] = readUint(buf, p1, 10);
    const pat = buf.subarray(p2, p2 + plen);
    const tstart = p2 + plen + 1;
    const text = buf.subarray(tstart, tstart + tlen);
    p = tstart + tlen + 1;

    const re = CompiledRegex.compile(pat);
    const sc = new Scratch(re);
    if (isFind) {
      const spans = [];
      const pair = new Int32Array(2);
      let pos = 0;
      while (pos <= tlen && re.findAt(text, pos, sc, pair)) {
        spans.push(`${pair[0]}:${pair[1]}`);
        pos = pair[1] > pair[0] ? pair[1] : pair[0] + 1;
      }
      lines.push(spans.length === 0 ? "0" : `${spans.length} ${spans.join(" ")}`);
    } else {
      const ng = re.numGroups;
      const slots = new Int32Array(MAX_GROUPS * 2);
      const matches = [];
      let pos = 0;
      while (pos <= tlen && re.capturesAt(text, pos, sc, slots)) {
        const gparts = [];
        for (let g = 0; g < ng; g++) gparts.push(`${slots[2 * g]}:${slots[2 * g + 1]}`);
        matches.push(gparts.join(","));
        pos = slots[1] > slots[0] ? slots[1] : slots[0] + 1;
      }
      lines.push(matches.length === 0 ? "0" : `${matches.length} ${matches.join(" ")}`);
    }
  }
  writeFileSync(outPath, lines.join("\n") + "\n");
}

const args = process.argv.slice(2);
if (args.length < 1) process.exit(2);

if (args[0] === "check") {
  if (args.length !== 3) process.exit(2);
  runCheck(args[1], args[2]);
} else if (args[0] === "rss") {
  if (args.length !== 4) process.exit(2);
  const isCaps = args[1] === "captures";
  const text = readFileSync(args[2]);
  const expected = Number(args[3]);
  const re = CompiledRegex.compile(isCaps ? PAT_CAPTURES : PAT_DFA);
  const sc = new Scratch(re);
  const res = re.scanStats(text, sc, isCaps);
  if (res.count !== expected) process.exit(1);
  sink ^= res.checksum;
} else if (args[0] === "bench") {
  if (args.length !== 4) process.exit(2);
  const text = readFileSync(args[1]);
  const warmups = Number(args[2]);
  const samples = Number(args[3]);

  const rePre = CompiledRegex.compile(PAT_PREFILTER);
  const reDfa = CompiledRegex.compile(PAT_DFA);
  const reCap = CompiledRegex.compile(PAT_CAPTURES);
  const scPre = new Scratch(rePre);
  const scDfa = new Scratch(reDfa);
  const scCap = new Scratch(reCap);

  const tPre = [], tDfa = [], tCap = [];
  let rPre, rDfa, rCap;

  for (let i = -warmups; i < samples; i++) {
    const t0 = process.hrtime.bigint();
    rPre = rePre.scanStats(text, scPre, false);
    const dt = Number(process.hrtime.bigint() - t0) / 1e6;
    sink ^= rPre.checksum;
    if (i >= 0) tPre.push(Number(dt.toFixed(6)));
  }
  for (let i = -warmups; i < samples; i++) {
    const t0 = process.hrtime.bigint();
    rDfa = reDfa.scanStats(text, scDfa, false);
    const dt = Number(process.hrtime.bigint() - t0) / 1e6;
    sink ^= rDfa.checksum;
    if (i >= 0) tDfa.push(Number(dt.toFixed(6)));
  }
  for (let i = -warmups; i < samples; i++) {
    const t0 = process.hrtime.bigint();
    rCap = reCap.scanStats(text, scCap, true);
    const dt = Number(process.hrtime.bigint() - t0) / 1e6;
    sink ^= rCap.checksum;
    if (i >= 0) tCap.push(Number(dt.toFixed(6)));
  }

  console.log(JSON.stringify({
    raw_bytes: text.length,
    prefilter_matches: rPre.count,
    prefilter_checksum: rPre.checksum,
    dfa_matches: rDfa.count,
    dfa_checksum: rDfa.checksum,
    captures_matches: rCap.count,
    captures_checksum: rCap.checksum,
    prefilter_ms: tPre,
    dfa_ms: tDfa,
    captures_ms: tCap,
  }));
} else {
  process.exit(2);
}
