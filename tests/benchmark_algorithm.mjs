// Unit and quick end-to-end smoke test for `benchmarks/algorithm/deflate` (SLOC, corpus, runner, metrics schema).
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readRecords } from "../benchmarks/metrics.mjs";
import { boundaryCases, crc32, generateCanonicalDeflate, generateCorpus } from "../benchmarks/algorithm/corpus.mjs";
import { ALL_LANGUAGES, collectSloc, parseArguments, renderMarkdownReport, runAlgorithmBenchmark } from "../benchmarks/algorithm/run.mjs";
import { countSourceText } from "../benchmarks/algorithm/sloc.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = process.argv[2] ? resolve(process.argv[2]) : undefined;

// 1. SLOC counter handles comments, block comments, strings, and Python docstrings accurately.
assert.deepEqual(
  countSourceText('// header\nconst s = "http://not-a-comment /* still string */";\n/* block\ncomment */\nlet x = 1; // inline\n\n', "c"),
  { physical: 6, blank: 1, comment: 3, sloc: 2 },
);
assert.deepEqual(
  countSourceText('"""Module docstring\nline 2"""\n# comment\nx = "# not comment"\n\n', "python"),
  { physical: 5, blank: 1, comment: 3, sloc: 1 },
);

// 2. All 9 language implementations exist with positive core and harness SLOC.
const sloc = collectSloc();
assert.deepEqual(Object.keys(sloc), [...ALL_LANGUAGES]);
for (const lang of ALL_LANGUAGES) {
  assert.ok(sloc[lang].core.sloc > 100, `${lang} core SLOC too small: ${sloc[lang].core.sloc}`);
  assert.ok(sloc[lang].total.sloc > sloc[lang].core.sloc, `${lang} total SLOC must exceed core SLOC`);
}

// 3. Deterministic corpus and 25 boundary cases.
const c1 = generateCorpus(8192);
const c2 = generateCorpus(8192);
assert.ok(c1.equals(c2), "corpus generation must be deterministic");
assert.equal(crc32(Buffer.from("123456789", "ascii")), 0xcbf43926);
assert.equal(boundaryCases().length, 25);
assert.ok(generateCanonicalDeflate(c1).length < c1.length);

// 4. Quick smoke run across Tsuzuri + C + JavaScript + Python with schema-1 metrics validation.
const tmp = mkdtempSync(join(tmpdir(), "tsuzuri-test-algo-"));
try {
  const metricsDir = join(tmp, "smoke-run");
  const args = [...(compiler ? [compiler] : []), "--quick", "--languages", "tsuzuri,c,javascript,python", "--metrics", metricsDir];
  const opts = parseArguments(args);
  const report = runAlgorithmBenchmark(opts);
  const md = renderMarkdownReport(report);
  assert.ok(md.includes("Tsuzuri") && md.includes("Python"));
  for (const lang of ["tsuzuri", "c", "javascript", "python"]) {
    assert.equal(report.results[lang].speed.fast_compressed_bytes, report.results.c.speed.fast_compressed_bytes);
    assert.equal(report.results[lang].speed.default_compressed_bytes, report.results.c.speed.default_compressed_bytes);
  }
  const records = readRecords(metricsDir);
  assert.ok(records.length >= 12, `expected metrics records, got ${records.length}`);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

console.log("benchmark_algorithm: all checks passed");
