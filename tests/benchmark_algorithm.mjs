// Unit and quick end-to-end smoke test for `benchmarks/algorithm/{deflate,regex,dijkstra}` (SLOC, corpus, runner, metrics schema).
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readRecords } from "../benchmarks/metrics.mjs";
import { boundaryCases, crc32, generateCanonicalDeflate, generateCorpus } from "../benchmarks/algorithm/corpus.mjs";
import { computeExpectedDijkstraMetrics, dijkstraBoundaryCases, generateDijkstraCorpus } from "../benchmarks/algorithm/dijkstra_corpus.mjs";
import { computeExpectedBenchmarkMetrics, generateRegexCorpus, regexBoundaryCases } from "../benchmarks/algorithm/regex_corpus.mjs";
import { ALL_LANGUAGES, ALL_SUITES, collectSloc, parseArguments, renderMarkdownReport, runAlgorithmBenchmark } from "../benchmarks/algorithm/run.mjs";
import { countSourceText } from "../benchmarks/algorithm/sloc.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = process.argv[2] ? resolve(process.argv[2]) : undefined;

/**
 * Strip Tsuzuri comments (`//`, nested `/* ... *\/`) and string / byte-string / char literals
 * so keyword checks inspect executable code only. For interpolated strings (`$"..."`), preserve
 * embedded `{ ... }` code expressions while blanking literal text.
 */
function stripTsuzuriNonCode(source) {
  let out = "";
  let i = 0;
  const n = source.length;
  const scanString = (interpolated) => {
    out += " ";
    i += 1; // opening quote
    while (i < n) {
      const ch = source[i];
      if (ch === "\\") {
        out += "  ";
        i += 2;
      } else if (ch === '"') {
        out += " ";
        i += 1;
        return;
      } else if (interpolated && ch === "{") {
        if (source[i + 1] === "{") {
          out += "  ";
          i += 2;
        } else {
          out += "{";
          i += 1;
          let depth = 1;
          while (i < n && depth > 0) {
            const c = source[i];
            if (c === "/" && source[i + 1] === "/") {
              while (i < n && source[i] !== "\n") { out += " "; i += 1; }
            } else if (c === "/" && source[i + 1] === "*") {
              let bdepth = 1;
              out += "  ";
              i += 2;
              while (i < n && bdepth > 0) {
                if (source[i] === "/" && source[i + 1] === "*") { bdepth += 1; out += "  "; i += 2; }
                else if (source[i] === "*" && source[i + 1] === "/") { bdepth -= 1; out += "  "; i += 2; }
                else { out += source[i] === "\n" ? "\n" : " "; i += 1; }
              }
            } else if (c === "$" && source[i + 1] === '"') {
              out += " ";
              i += 1;
              scanString(true);
            } else if (c === '"') {
              scanString(false);
            } else if (c === "'") {
              const cn = source[i + 1];
              if (cn === "\\" && i + 3 < n && source[i + 3] === "'") {
                out += "    ";
                i += 4;
              } else if (cn && cn !== "'" && cn !== "\n" && source[i + 2] === "'") {
                out += "   ";
                i += 3;
              } else {
                out += c;
                i += 1;
              }
            } else if (c === "{") {
              depth += 1;
              out += c;
              i += 1;
            } else if (c === "}") {
              depth -= 1;
              out += c;
              i += 1;
            } else {
              out += c;
              i += 1;
            }
          }
        }
      } else {
        out += ch === "\n" ? "\n" : " ";
        i += 1;
      }
    }
  };
  while (i < n) {
    const ch = source[i];
    const next = source[i + 1];
    if (ch === "/" && next === "/") {
      while (i < n && source[i] !== "\n") { out += " "; i += 1; }
    } else if (ch === "/" && next === "*") {
      let depth = 1;
      out += "  ";
      i += 2;
      while (i < n && depth > 0) {
        if (source[i] === "/" && source[i + 1] === "*") { depth += 1; out += "  "; i += 2; }
        else if (source[i] === "*" && source[i + 1] === "/") { depth -= 1; out += "  "; i += 2; }
        else { out += source[i] === "\n" ? "\n" : " "; i += 1; }
      }
    } else if (ch === "$" && next === '"') {
      out += " ";
      i += 1;
      scanString(true);
    } else if (ch === '"') {
      scanString(false);
    } else if (ch === "'") {
      // Distinguish char literal `'x'` / `'\n'` from type variable `'a`.
      if (next === "\\" && i + 3 < n && source[i + 3] === "'") {
        out += "    ";
        i += 4;
      } else if (next && next !== "'" && next !== "\n" && source[i + 2] === "'") {
        out += "   ";
        i += 3;
      } else {
        out += ch;
        i += 1;
      }
    } else {
      out += ch;
      i += 1;
    }
  }
  return out;
}

/**
 * Strip monadic computation expression bodies (`Maybe { ... }`, `Result { ... }`, `IO { ... }`)
 * only for distinguishing CE `return` / `return!` from imperative early `return`.
 */
function findImperativeViolations(source) {
  const code = stripTsuzuriNonCode(source);
  const violations = [];
  const alwaysForbidden = [
    ["let mut", /\blet\s+mut\b/g],
    ["ref mut", /\bref\s+mut\b/g],
    ["while", /\bwhile\b/g],
    ["for", /\bfor\b/g],
    ["break", /\bbreak\b/g],
    ["continue", /\bcontinue\b/g],
  ];
  for (const [label, regex] of alwaysForbidden) {
    for (const match of code.matchAll(regex)) {
      const line = code.slice(0, match.index).split("\n").length;
      violations.push(`${label} at line ${line}`);
    }
  }
  // Track brace-delimited computation expression blocks (`Maybe { ... }`, `Result { ... }`, `IO { ... }`)
  // so CE builder `return` / `return!` is permitted while imperative early `return` is rejected.
  const outsideCe = code.replace(/\b(?:Maybe|Result|IO)\s*\{/g, (m) => `${" ".repeat(m.length - 1)}\x01`);
  let ceMasked = "";
  let ceDepth = 0;
  for (let i = 0; i < outsideCe.length; i += 1) {
    const ch = outsideCe[i];
    if (ch === "\x01") {
      ceDepth += 1;
      ceMasked += " ";
    } else if (ceDepth > 0) {
      if (ch === "{") ceDepth += 1;
      else if (ch === "}") ceDepth -= 1;
      ceMasked += ch === "\n" ? "\n" : " ";
    } else {
      ceMasked += ch;
    }
  }
  for (const match of ceMasked.matchAll(/\breturn\b/g)) {
    const line = ceMasked.slice(0, match.index).split("\n").length;
    violations.push(`return at line ${line}`);
  }
  return violations;
}

// 0. Pure-functional static guard self-test and verification on `tsuzuri_fp` core modules (PR59 D1).
assert.deepEqual(
  findImperativeViolations('// let mut x = 1\n/* while true do break */\nlet s = "for x in y do return 0"\nlet m = Maybe { let! x = a\n return x }\n'),
  [],
);
assert.equal(findImperativeViolations("let mut x = 1\n").length, 1);
assert.equal(findImperativeViolations("def f :: ref mut [i64..] -> unit\n").length, 1);
assert.equal(findImperativeViolations("while x > 0 do break\n").length, 2);
assert.equal(findImperativeViolations("for i in 0 ..< 10 do continue\n").length, 2);
assert.equal(findImperativeViolations("def f :: i64 -> i64 = \\x -> if x == 0 then return 1 else x\n").length, 1);
assert.equal(findImperativeViolations("let m = Maybe { let mut x = 1\n return x }\n").length, 1);
assert.equal(findImperativeViolations('let s = $"{$"{({ let mut n = 0; n })}"}"\n').length, 1);
assert.equal(findImperativeViolations('let s = $"{({ let c = \'{\'; 1 })}"\nlet mut n = 0\n').length, 1);

for (const rel of [
  "benchmarks/algorithm/deflate/tsuzuri_fp/Deflate.tz",
  "benchmarks/algorithm/regex/tsuzuri_fp/RegexEngine.tz",
  "benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz",
]) {
  const text = readFileSync(join(root, rel), "utf8");
  const violations = findImperativeViolations(text);
  assert.deepEqual(violations, [], `${rel} must remain strictly pure functional: ${violations.join(", ")}`);
}

// 1. SLOC counter handles comments, block comments, strings, and Python docstrings accurately.
assert.deepEqual(
  countSourceText('// header\nconst s = "http://not-a-comment /* still string */";\n/* block\ncomment */\nlet x = 1; // inline\n\n', "c"),
  { physical: 6, blank: 1, comment: 3, sloc: 2 },
);
assert.deepEqual(
  countSourceText('"""Module docstring\nline 2"""\n# comment\nx = "# not comment"\n\n', "python"),
  { physical: 5, blank: 1, comment: 3, sloc: 1 },
);

// 2. All language implementations (9 languages + functional Tsuzuri variant) exist across every registered suite (`deflate`, `regex`, `dijkstra`) with positive core and harness SLOC.
assert.deepEqual(ALL_SUITES, ["deflate", "regex", "dijkstra"]);
assert.ok(ALL_LANGUAGES.includes("tsuzuri") && ALL_LANGUAGES.includes("tsuzuri_fp"));
for (const suite of ALL_SUITES) {
  const sloc = collectSloc(ALL_LANGUAGES, suite);
  assert.deepEqual(Object.keys(sloc), [...ALL_LANGUAGES]);
  for (const lang of ALL_LANGUAGES) {
    assert.ok(sloc[lang].core.sloc > 100, `${suite}/${lang} core SLOC too small: ${sloc[lang].core.sloc}`);
    assert.ok(sloc[lang].total.sloc > sloc[lang].core.sloc, `${suite}/${lang} total SLOC must exceed core SLOC`);
  }
}

// 3. Deterministic corpora and boundary cases (`deflate`: 25, `regex`: 28, `dijkstra`: 28).
const c1 = generateCorpus(8192);
const c2 = generateCorpus(8192);
assert.ok(c1.equals(c2), "deflate corpus generation must be deterministic");
assert.equal(crc32(Buffer.from("123456789", "ascii")), 0xcbf43926);
assert.equal(boundaryCases().length, 25);
assert.ok(generateCanonicalDeflate(c1).length < c1.length);

const r1 = generateRegexCorpus(8192);
const r2 = generateRegexCorpus(8192);
assert.ok(r1.equals(r2), "regex corpus generation must be deterministic");
assert.equal(regexBoundaryCases().length, 28);
const rxExpected = computeExpectedBenchmarkMetrics(r1);
assert.ok(rxExpected.prefilter_matches > 0 && rxExpected.dfa_matches > 0 && rxExpected.captures_matches > 0);

const d1 = generateDijkstraCorpus(8192);
const d2 = generateDijkstraCorpus(8192);
assert.ok(d1.equals(d2), "dijkstra corpus generation must be deterministic");
assert.equal(dijkstraBoundaryCases().length, 28);
const dkExpected = computeExpectedDijkstraMetrics(d1);
assert.ok(dkExpected.num_nodes > 0 && dkExpected.num_edges > 0 && dkExpected.sssp_visited > 0 && dkExpected.bidir_reachable > 0);

// 4. Quick smoke run across Tsuzuri + Tsuzuri (FP) + C + JavaScript + Python for all suites (`deflate`, `regex`, `dijkstra`) with schema-1 metrics validation.
const tmp = mkdtempSync(join(tmpdir(), "tsuzuri-test-algo-"));
try {
  const metricsDir = join(tmp, "smoke-run");
  const args = [...(compiler ? [compiler] : []), "--quick", "--languages", "tsuzuri,tsuzuri_fp,c,javascript,python", "--metrics", metricsDir];
  const opts = parseArguments(args);
  const report = runAlgorithmBenchmark(opts);
  const md = renderMarkdownReport(report);
  assert.ok(md.includes("DEFLATE") && md.includes("Regex") && md.includes("Dijkstra") && md.includes("Tsuzuri") && md.includes("Tsuzuri (FP)") && md.includes("Python"));
  for (const lang of ["tsuzuri", "tsuzuri_fp", "c", "javascript", "python"]) {
    assert.equal(report.suites.deflate.results[lang].speed.fast_compressed_bytes, report.suites.deflate.results.c.speed.fast_compressed_bytes);
    assert.equal(report.suites.deflate.results[lang].speed.default_compressed_bytes, report.suites.deflate.results.c.speed.default_compressed_bytes);
    assert.equal(report.suites.regex.results[lang].speed.prefilter_matches, report.suites.regex.results.c.speed.prefilter_matches);
    assert.equal(report.suites.regex.results[lang].speed.dfa_matches, report.suites.regex.results.c.speed.dfa_matches);
    assert.equal(report.suites.regex.results[lang].speed.captures_matches, report.suites.regex.results.c.speed.captures_matches);
    assert.equal(report.suites.dijkstra.results[lang].speed.num_nodes, report.suites.dijkstra.results.c.speed.num_nodes);
    assert.equal(report.suites.dijkstra.results[lang].speed.num_edges, report.suites.dijkstra.results.c.speed.num_edges);
    assert.equal(report.suites.dijkstra.results[lang].speed.sssp_visited, report.suites.dijkstra.results.c.speed.sssp_visited);
    assert.equal(report.suites.dijkstra.results[lang].speed.bidir_reachable, report.suites.dijkstra.results.c.speed.bidir_reachable);
  }
  const records = readRecords(metricsDir);
  assert.ok(records.some((r) => r.workload === "deflate-compress-fast" && r.language === "tsuzuri" && r.variant === "default"));
  assert.ok(records.some((r) => r.workload === "deflate-compress-fast" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "regex-prefilter" && r.language === "tsuzuri" && r.variant === "default"));
  assert.ok(records.some((r) => r.workload === "regex-prefilter" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "regex-dfa" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "regex-captures" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "dijkstra-graph-build" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "dijkstra-sssp" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.some((r) => r.workload === "dijkstra-bidir" && r.language === "tsuzuri" && r.variant === "functional"));
  assert.ok(records.length >= 60, `expected metrics records across all 3 suites and variants, got ${records.length}`);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

console.log("benchmark_algorithm: all checks passed");
