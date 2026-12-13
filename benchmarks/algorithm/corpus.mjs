// Deterministic multi-regime corpus and RFC 1951 boundary test suite for `benchmarks/algorithm/deflate`.
import { deflateRawSync, inflateRawSync, crc32 as nodeCrc32, constants as zlibConstants } from "node:zlib";

export const DEFAULT_CORPUS_BYTES = 1_048_576; // 1 MiB
export const QUICK_CORPUS_BYTES = 65_536;      // 64 KiB

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    table[i] = c >>> 0;
  }
  return table;
})();

export function crc32(bytes) {
  if (typeof nodeCrc32 === "function") return nodeCrc32(bytes) >>> 0;
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

class SplitMix64 {
  constructor(seed = 0x545a_555a_5552_4931n) {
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

const SERVICES = ["gateway-edge", "auth-token-svc", "order-ledger", "inventory-sync", "search-indexer", "billing-worker", "telemetry-ingest", "cache-router"];
const PATHS = ["/api/v2/orders/checkout", "/api/v2/users/session/refresh", "/api/v1/catalog/items/search?q=compiler", "/internal/healthz/ready", "/api/v2/metrics/batch", "/api/v1/invoices/2026/summary"];
const IDENTIFIERS = ["window_offset", "match_length", "symbol_freq", "codeword_bits", "pending_bytes", "block_header", "hash_bucket", "chain_limit", "decode_entry", "bit_buffer", "extra_mask", "literal_run"];
const KEYWORDS = ["def ", "let mut ", "while ", "match ", "return ", "if ", "elif ", "else ", "for ", "in 0 ..< "];

/**
 * Generates a deterministic mixed-workload buffer of `size` bytes exercising:
 * 1. Structured JSON log lines (short/medium LZ77 matches + skewed ASCII Huffman distribution),
 * 2. Source-code blocks with indentation runs and cross-16KiB repeated templates (rewards lazy matching),
 * 3. Strided 12/16-byte binary records (periodic distances < 16 + word-aligned patterns),
 * 4. High-entropy binary bursts (literal runs & dynamic/stored block cost trade-offs).
 */
export function generateCorpus(size = DEFAULT_CORPUS_BYTES, seed = 0x545a_555a_5552_4931n) {
  const out = Buffer.allocUnsafe(size);
  const rng = new SplitMix64(seed);
  let pos = 0;
  let blockIndex = 0;

  const templates = Array.from({ length: 4 }, (_, idx) => {
    let text = "";
    for (let line = 0; line < 36; line++) {
      const kw = KEYWORDS[(idx * 7 + line) % KEYWORDS.length];
      const idA = IDENTIFIERS[(idx * 3 + line) % IDENTIFIERS.length];
      const idB = IDENTIFIERS[(idx * 5 + line + 4) % IDENTIFIERS.length];
      const indent = "    ".repeat((line % 4) + 1);
      text += `${indent}${kw}${idA}_${idx} = (${idB} + ${(line * 17 + idx) & 255}) ^ (${idA} >>> ${(line % 7) + 1})\n`;
    }
    return Buffer.from(text, "utf8");
  });

  while (pos < size) {
    const targetEnd = Math.min(size, pos + 16_384);
    const mode = blockIndex % 4;
    if (mode === 0) {
      let seq = blockIndex * 100;
      while (pos < targetEnd) {
        const u = rng.nextU32();
        const svc = SERVICES[u & 7];
        const path = PATHS[(u >>> 3) % PATHS.length];
        const status = (u & 0x70) === 0 ? 503 : (u & 0x30) === 0 ? 404 : 200;
        const latency = ((u >>> 8) % 950) + 2;
        const line = `{"ts":17971700${String(seq++ % 10000).padStart(4, "0")},"service":"${svc}","method":"POST","path":"${path}","status":${status},"latency_us":${latency},"ok":${status === 200}}\n`;
        const written = out.write(line, pos, targetEnd - pos, "utf8");
        if (written <= 0) out[pos++] = 0x0a;
        else pos += written;
      }
    } else if (mode === 1) {
      const tpl = templates[(blockIndex >>> 2) & 3];
      while (pos < targetEnd) {
        const take = Math.min(tpl.length, targetEnd - pos);
        tpl.copy(out, pos, 0, take);
        if (take >= 32) {
          const patchAt = pos + (rng.nextU32() % (take - 8));
          out[patchAt] = 0x30 + (rng.nextU32() % 10);
        }
        pos += take;
      }
    } else if (mode === 2) {
      let baseVal = rng.nextU32();
      while (pos < targetEnd) {
        const u = rng.nextU32();
        if ((u & 7) === 0 && targetEnd - pos >= 64) {
          const period = ((u >>> 4) % 7) + 1;
          const runLen = Math.min(targetEnd - pos, 32 + ((u >>> 8) & 31));
          for (let k = 0; k < period; k++) out[pos + k] = (u >>> (k * 3)) & 0xff;
          for (let k = period; k < runLen; k++) out[pos + k] = out[pos + k - period];
          pos += runLen;
        } else if (targetEnd - pos >= 12) {
          baseVal = (baseVal + ((u & 15) - 4)) >>> 0;
          out.writeUInt32LE(0x545a_0100 ^ (u & 0x03), pos);
          out.writeUInt32LE(baseVal, pos + 4);
          out.writeUInt32LE((u >>> 16) & 0x0fff, pos + 8);
          pos += 12;
        } else {
          out[pos++] = u & 0xff;
        }
      }
    } else {
      const burstEnd = Math.min(targetEnd, pos + 2048);
      while (pos + 4 <= burstEnd) {
        out.writeUInt32LE(rng.nextU32(), pos);
        pos += 4;
      }
      while (pos < targetEnd) {
        const u = rng.nextU32();
        const row = `metric=${IDENTIFIERS[u % IDENTIFIERS.length]} host=node-${(u >>> 8) & 15}.dc1 count=${(u >>> 12) & 4095} unit=ns\n`;
        const written = out.write(row, pos, targetEnd - pos, "utf8");
        if (written <= 0) out[pos++] = 0x20;
        else pos += written;
      }
    }
    blockIndex++;
  }
  return out;
}

/** Canonical RFC 1951 stream used as the identical input to every language's `decompress` benchmark. */
export function generateCanonicalDeflate(rawBuffer) {
  const compressed = deflateRawSync(rawBuffer, { level: 6 });
  const check = inflateRawSync(compressed);
  if (!check.equals(rawBuffer)) throw new Error("canonical deflate self-check failed");
  return compressed;
}

/** 25 deterministic boundary cases covering Stored, Fixed, Dynamic, 15-bit Kraft clamping, RLE, and 32 KiB window edges. */
export function boundaryCases() {
  const rng = new SplitMix64(0xdead_beef_cafe_1234n);
  const randomBytes = (n) => {
    const b = Buffer.allocUnsafe(n);
    let i = 0;
    while (i + 4 <= n) {
      b.writeUInt32LE(rng.nextU32(), i);
      i += 4;
    }
    while (i < n) b[i++] = rng.nextU32() & 0xff;
    return b;
  };
  const periodic = (period, length) => {
    const b = Buffer.allocUnsafe(length);
    for (let i = 0; i < length; i++) b[i] = ((i % period) * 37 + 11) & 0xff;
    return b;
  };

  const fibBytes = (() => {
    const chunks = [];
    let a = 1, b = 1;
    for (let sym = 0; sym < 19; sym++) {
      chunks.push(Buffer.alloc(a, 0x41 + sym));
      const next = a + b;
      a = b;
      b = Math.min(next, 8192);
    }
    const flat = Buffer.concat(chunks);
    const fibRng = new SplitMix64(0x1234_5678n);
    for (let i = flat.length - 1; i > 0; i--) {
      const j = fibRng.nextU32() % (i + 1);
      const tmp = flat[i];
      flat[i] = flat[j];
      flat[j] = tmp;
    }
    return flat;
  })();

  const windowEdge = (() => {
    const b = randomBytes(40_000);
    for (let k = 0; k < 258; k++) b[k] = (k * 13 + 7) & 0xff;
    b.copy(b, 32_768, 0, 258);
    return b;
  })();

  const rawCases = [
    ["empty", Buffer.alloc(0)],
    ["single_zero", Buffer.from([0x00])],
    ["single_ff", Buffer.from([0xff])],
    ["single_ascii", Buffer.from("A")],
    ["tiny_2", Buffer.from("ab")],
    ["tiny_3", Buffer.from("abc")],
    ["tiny_4", Buffer.from("abcd")],
    ["tiny_15", Buffer.from("0123456789abcde")],
    ["tiny_16", Buffer.from("0123456789abcdef")],
    ["tiny_17", Buffer.from("0123456789abcdefg")],
    ["tiny_257", periodic(29, 257)],
    ["rle_zeros_4k", Buffer.alloc(4096, 0)],
    ["rle_period_2", periodic(2, 3000)],
    ["rle_period_3", periodic(3, 3000)],
    ["rle_period_5", periodic(5, 3000)],
    ["rle_period_7", periodic(7, 3000)],
    ["rle_period_15", periodic(15, 3000)],
    ["max_match_258", Buffer.concat([periodic(31, 258), Buffer.from([0xfe]), periodic(31, 258), periodic(31, 259)])],
    ["single_symbol_1k", Buffer.alloc(1024, 0x58)],
    ["literals_only_unique", Buffer.from(Array.from({ length: 256 }, (_, i) => i))],
    ["skewed_huffman_15bit", fibBytes],
    ["window_edge_32768", windowEdge],
    ["incompressible_8k", randomBytes(8192)],
    ["incompressible_70k", randomBytes(70_000)],
    ["mixed_blocks_48k", generateCorpus(49_152, 0x9988_7766n)],
  ];

  return rawCases.map(([name, raw], index) => ({
    name,
    raw,
    canonicalDeflate: index % 5 === 1
      ? deflateRawSync(raw, { strategy: zlibConstants.Z_FIXED, level: 6 })
      : index % 5 === 2
        ? deflateRawSync(raw, { level: 0 })
        : deflateRawSync(raw, { level: 9 }),
  }));
}
