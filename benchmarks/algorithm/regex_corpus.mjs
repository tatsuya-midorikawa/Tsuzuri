// Deterministic 1 MiB multi-regime text corpus, 3 canonical regular expression workloads,
// reference ECMA/PCRE leftmost-first oracle, and 28 boundary test cases for `benchmarks/algorithm/regex`.

export const DEFAULT_REGEX_CORPUS_BYTES = 1_048_576; // 1 MiB
export const QUICK_REGEX_CORPUS_BYTES = 65_536;      // 64 KiB

export const REGEX_WORKLOADS = Object.freeze({
  prefilter: {
    id: "prefilter",
    name: "regex_prefilter",
    pattern: String.raw`\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b`,
    description: "6分岐キーワード選択 + 単語境界 (SIMD Teddy / 多肢プレフィルタ + 境界検証)",
  },
  dfa: {
    id: "dfa",
    name: "regex_dfa",
    pattern: String.raw`[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?`,
    description: "snake_case 識別子 + 有界量指定子 (バイト同値類 Lazy DFA 遷移スループット)",
  },
  captures: {
    id: "captures",
    name: "regex_captures",
    pattern: String.raw`\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us`,
    description: "構造化ログ 4 キャプチャ抽出 (内部リテラル + DFA 区間絞り込み + PikeVM)",
  },
});

class SplitMix64 {
  constructor(seed = 0x545a_5247_5832_3032n) {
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

const SERVICES = [
  "gateway-edge", "auth-token", "order-ledger", "inventory-sync",
  "search-index", "billing-core", "telemetry-hub", "cache-router",
];
const LEVELS_MATCH = ["INFO", "INFO", "INFO", "WARN", "ERROR"];
const ALERTS_TRUE = ["ERROR", "WARN", "FATAL", "CRITICAL", "TIMEOUT", "REFUSED"];
const ALERTS_NEAR_MISS = ["WARNING", "ERROR_CODE", "CRITICALITY", "TIMEOUT_MS", "REFUSED_BY_PEER", "SUB_ERROR"];
const SNAKE_STEMS = [
  "window_offset", "match_length", "symbol_freq", "pending_bytes",
  "state_cache", "dfa_stride", "nfa_thread", "capture_slot",
  "packet_header", "retry_budget", "socket_queue", "arena_chunk",
];
const LONG_IDENTIFIERS = [
  "excessively_long_prefix_identifier_name",
  "ab_xy",
  "UPPER_CASE_TOKEN_NAME",
];

/**
 * Generates a deterministic UTF-8 text buffer of exact `size` bytes containing:
 * 1. ISO-8601 telemetry log records (both matching INFO/WARN/ERROR and near-miss DEBUG/TRACE lines),
 * 2. Systems source-code snippets with snake_case identifiers, near-miss identifiers, and hex constants,
 * 3. Incident prose & UTF-8 Japanese operational notes (verifying UTF-8 multibyte safety),
 * 4. Dense key=value configuration and metric lines.
 */
export function generateRegexCorpus(size = DEFAULT_REGEX_CORPUS_BYTES, seed = 0x545a_5247_5832_3032n) {
  const out = Buffer.alloc(size, 0x20);
  const rng = new SplitMix64(seed);
  let pos = 0;
  let blockIdx = 0;

  const appendLine = (line) => {
    const buf = Buffer.from(line, "utf8");
    if (pos + buf.length > size) return false;
    buf.copy(out, pos);
    pos += buf.length;
    return true;
  };

  while (pos < size) {
    const blockEnd = Math.min(size, pos + 8192);
    const regime = blockIdx & 3;

    if (regime === 0) {
      while (pos < blockEnd) {
        const u = rng.nextU32();
        const sec = String(u % 60).padStart(2, "0");
        const min = String((u >>> 6) % 60).padStart(2, "0");
        const hr = String((u >>> 12) % 24).padStart(2, "0");
        const day = String(((u >>> 17) % 28) + 1).padStart(2, "0");
        const svc = SERVICES[u & 7];
        const lat = ((u >>> 8) % 9800) + 12;
        let line;
        if ((u & 3) !== 0) {
          const lvl = LEVELS_MATCH[(u >>> 3) % LEVELS_MATCH.length];
          const extra = (u & 15) === 1
            ? ` reason=${ALERTS_TRUE[(u >>> 19) % ALERTS_TRUE.length]}`
            : ` tag=${SNAKE_STEMS[(u >>> 19) % SNAKE_STEMS.length]}_${(u >>> 24) & 31}`;
          line = `[2026-12-${day}T${hr}:${min}:${sec}Z] ${lvl} svc=${svc} lat=${lat}us${extra}\n`;
        } else {
          const miss = ALERTS_NEAR_MISS[(u >>> 5) % ALERTS_NEAR_MISS.length];
          line = `[2026-12-${day}T${hr}:${min}:${sec}Z] DEBUG svc=${svc} lat=${lat}us flag=${miss}\n`;
        }
        if (!appendLine(line)) break;
      }
    } else if (regime === 1) {
      while (pos < blockEnd) {
        const u = rng.nextU32();
        const idA = SNAKE_STEMS[u % SNAKE_STEMS.length];
        const idB = SNAKE_STEMS[(u >>> 5) % SNAKE_STEMS.length];
        const noisy = LONG_IDENTIFIERS[(u >>> 10) % LONG_IDENTIFIERS.length];
        const suffix = (u & 1) === 0 ? `_${(u >>> 16) % 1024}` : "";
        const comment = (u & 31) === 0 ? ` // alert: ${ALERTS_TRUE[(u >>> 20) % ALERTS_TRUE.length]}` : "";
        const line = `    let ${idA}${suffix} = compute(${idB}, ${noisy}, 0x${((u >>> 12) & 0xffff).toString(16)});${comment}\n`;
        if (!appendLine(line)) break;
      }
    } else if (regime === 2) {
      while (pos < blockEnd) {
        const u = rng.nextU32();
        let line;
        if ((u & 3) === 0) {
          const alert = (u & 8) === 0
            ? ALERTS_TRUE[(u >>> 7) % ALERTS_TRUE.length]
            : ALERTS_NEAR_MISS[(u >>> 7) % ALERTS_NEAR_MISS.length];
          line = `# 運用記録: ノード状態=${alert} 対象=${SNAKE_STEMS[u % SNAKE_STEMS.length]} 応答確認済\n`;
        } else {
          const svc = SERVICES[(u >>> 4) & 7];
          const stem = SNAKE_STEMS[(u >>> 9) % SNAKE_STEMS.length];
          line = `POST /v2/${svc}/dispatch client=${stem}_${u & 99} bytes=${(u >>> 14) & 8191} ok=true\n`;
        }
        if (!appendLine(line)) break;
      }
    } else {
      while (pos < blockEnd) {
        const u = rng.nextU32();
        const k1 = SNAKE_STEMS[u % SNAKE_STEMS.length];
        const k2 = SNAKE_STEMS[(u >>> 6) % SNAKE_STEMS.length];
        const st = (u & 15) === 0
          ? ALERTS_TRUE[(u >>> 12) % ALERTS_TRUE.length]
          : ALERTS_NEAR_MISS[(u >>> 12) % ALERTS_NEAR_MISS.length];
        const line = `${k1}_${u & 15}=${(u >>> 16) & 4095} ${k2}=${(u >>> 20) & 255} health=${st}\n`;
        if (!appendLine(line)) break;
      }
    }

    if (pos + 96 > size) {
      if (pos < size) out[size - 1] = 0x0a;
      break;
    }
    blockIdx++;
  }
  return out;
}

/** 32-bit FNV-1a span folding checksum (identical across 32/64-bit native, V8 SMI, and Python). */
export function foldSpanChecksum(spans, groupCount = 1) {
  let h = 0x811c9dc5;
  if (groupCount === 1) {
    for (const [s, e] of spans) {
      h = Math.imul(h ^ (s >>> 0), 16777619) >>> 0;
      h = Math.imul(h ^ (e >>> 0), 16777619) >>> 0;
    }
  } else {
    for (const groups of spans) {
      for (let g = 0; g < groupCount; g++) {
        const pair = groups[g];
        const s = pair ? (pair[0] >>> 0) : 0xffffffff;
        const e = pair ? (pair[1] >>> 0) : 0xffffffff;
        h = Math.imul(h ^ s, 16777619) >>> 0;
        h = Math.imul(h ^ e, 16777619) >>> 0;
      }
    }
  }
  return h >>> 0;
}

/**
 * Reference byte-offset regex oracle using Node's `RegExp` on 1:1 Latin-1 mapped bytes.
 * Handles inline leading `(?i)` flag and multiline `^` / `$`.
 */
export function oracleRun(pattern, textBuf, mode = "find") {
  let flags = "dgm";
  let jsPat = pattern;
  if (jsPat.startsWith("(?i)")) {
    flags += "i";
    jsPat = jsPat.slice(4);
  }
  // Encode any non-ASCII pattern characters into their exact UTF-8 \xHH byte sequence,
  // and enforce ASCII-only \s semantics on 1:1 Latin-1 mapped bytes.
  jsPat = jsPat
    .replace(/[^\x00-\x7f]/g, (ch) =>
      Array.from(Buffer.from(ch, "utf8"), (b) => `\\x${b.toString(16).padStart(2, "0")}`).join(""),
    )
    .replace(/\\s/g, "[ \\t\\n\\r\\f\\v]")
    .replace(/\\S/g, "[^ \\t\\n\\r\\f\\v]");

  const re = new RegExp(jsPat, flags);
  const latin1 = textBuf.toString("latin1");
  const out = [];
  let pos = 0;
  const len = latin1.length;

  while (pos <= len) {
    re.lastIndex = pos;
    const m = re.exec(latin1);
    if (!m) break;
    const [s, e] = m.indices[0];
    if (mode === "find") {
      out.push([s, e]);
    } else {
      out.push(m.indices.map((pair) => (pair ? [pair[0], pair[1]] : [-1, -1])));
    }
    pos = e > s ? e : s + 1;
  }
  return out;
}

export function formatOracleLine(spans, mode = "find") {
  if (spans.length === 0) return "0";
  if (mode === "find") {
    return `${spans.length} ` + spans.map(([s, e]) => `${s}:${e}`).join(" ");
  }
  return `${spans.length} ` + spans
    .map((groups) => groups.map(([s, e]) => `${s}:${e}`).join(","))
    .join(" ");
}

export function computeExpectedBenchmarkMetrics(corpusBuf) {
  const preSpans = oracleRun(REGEX_WORKLOADS.prefilter.pattern, corpusBuf, "find");
  const dfaSpans = oracleRun(REGEX_WORKLOADS.dfa.pattern, corpusBuf, "find");
  const capSpans = oracleRun(REGEX_WORKLOADS.captures.pattern, corpusBuf, "captures");
  return {
    raw_bytes: corpusBuf.length,
    prefilter_matches: preSpans.length,
    prefilter_checksum: foldSpanChecksum(preSpans, 1),
    dfa_matches: dfaSpans.length,
    dfa_checksum: foldSpanChecksum(dfaSpans, 1),
    captures_matches: capSpans.length,
    captures_checksum: foldSpanChecksum(capSpans, 5),
  };
}

/** 28 deterministic boundary cases covering SIMD lane edges, alternation priority, anchors, quantifiers, UTF-8, and captures. */
export function regexBoundaryCases() {
  const laneText = Buffer.from(
    "0123456789abcdeneedle_0123456789needle0123456789abcdefneedle!",
    "utf8",
  );
  const rawCases = [
    ["empty_haystack_nomatch", "find", "abc", ""],
    ["empty_haystack_nullable", "find", "a*", ""],
    ["single_byte_edges", "find", "x", "xaxbxx"],
    ["simd_lane_boundaries", "find", "needle", laneText],
    ["alternation_leftmost_first", "find", "foo|foobar|bar", "foobar barfoo foo"],
    ["alternation_longer_first", "find", "foobar|foo", "foobar foo"],
    ["word_boundaries_ascii", "find", String.raw`\b(?:cat|dog|bird)\b`, "cat dogma _bird cat_1 dog! bird"],
    ["non_word_boundary_B", "find", String.raw`\Bcat\B`, "scatty cat concatenate"],
    ["multiline_anchors", "find", String.raw`^[a-z]+=\d+$`, "ok=12\nbad = 3\nnext=456\ntrail=7 "],
    ["dot_excludes_newline", "find", "a.+b", "a123b\na45\n6b\nab\na_b"],
    ["negated_class_and_dash", "find", String.raw`\[[^\]\n-]+\]`, "[abc] [a-b] [] [xy_z] [a\nb]"],
    ["shorthands_d_w_s", "find", String.raw`\w+\s*:\s*\d+`, "alpha_1 : 42, beta:0, _9: 999"],
    ["negated_shorthands_D_W_S", "find", String.raw`\D+\d+`, "abc123---45"],
    ["hex_and_escape_chars", "find", String.raw`\x41\t\x5a\r?\n`, "A\tZ\nB\tZ\r\nA\tZ\r\n"],
    ["case_insensitive_flag", "find", String.raw`(?i)error|warn(?:ing)?`, "Error WARN warning errOR"],
    ["bounded_quantifier_window", "find", String.raw`[a-z]{3,5}_\d{2,4}`, "ab_12 abc_123 abcde_1234 abcdef_12345"],
    ["lazy_quantifier_tags", "find", "<.+?>", "<a><b><cd> <efg>"],
    ["lazy_plus_and_question", "find", "a+?b??", "aaab aa"],
    ["nested_group_repeats", "find", "(?:ab|cd){2,3}e", "ababe cdcdabe abcdcdcde"],
    ["nullable_star_progression", "find", "a*", "baaab"],
    ["overlapping_kmp_trap", "find", "ababc", "abababc ababababc"],
    ["fixed_prefix_inner_literal", "find", String.raw`\[\d{4}\]-(?:OK|NG)`, "[1234]-OK [99]-OK [5678]-NG [0000]-XX"],
    ["utf8_japanese_alternation", "find", "エラー|警告", "正常 警告:10 エラー発生 完了"],
    ["dfa_dense_subset_states", "find", "a[ab]{0,6}c", "abbbac aaaaaac abababac"],
    ["captures_iso_date", "caps", String.raw`(\d{4})-(\d{2})-(\d{2})`, "date 2026-12-14 and 1999-01-09"],
    ["captures_optional_unmatched", "caps", String.raw`([a-z]+)(?::(\d+))?`, "host:8080 local db:5432"],
    ["captures_repeated_group_last", "caps", String.raw`(?:([a-z]+)-)+(\d+)`, "foo-bar-baz-42 x-9"],
    ["captures_nested_alternation", "caps", String.raw`((https?)|ftp)://([a-z.]+)(/[a-z0-9/]*)?`, "https://example.com/a/b ftp://files.org"],
  ];

  return rawCases.map(([name, mode, pattern, text]) => {
    const patBuf = Buffer.from(pattern, "utf8");
    const textBuf = Buffer.isBuffer(text) ? text : Buffer.from(text, "utf8");
    const oracleMode = mode === "caps" ? "captures" : "find";
    const spans = oracleRun(pattern, textBuf, oracleMode);
    return {
      name,
      mode,
      pattern,
      patBuf,
      textBuf,
      expectedLine: formatOracleLine(spans, oracleMode),
    };
  });
}

/** Encodes boundary cases into a simple binary bundle readable without a JSON parser. */
export function serializeBoundaryBundle(cases) {
  const chunks = [Buffer.from(`${cases.length}\n`, "ascii")];
  for (const c of cases) {
    // Pattern has no raw '\n' (newlines in regexes are written `\n`); text length is explicit so text may contain '\n'.
    chunks.push(Buffer.from(`${c.mode} ${c.patBuf.length} ${c.textBuf.length}\n`, "ascii"));
    chunks.push(c.patBuf, Buffer.from("\n", "ascii"));
    chunks.push(c.textBuf, Buffer.from("\n", "ascii"));
  }
  return Buffer.concat(chunks);
}
