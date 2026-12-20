// PX08: paired style benchmarks validate their tables, CLI parsing, failure classification, and a quick run.
// No speed, instruction-count, or ratio threshold is asserted.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readRecords } from "../benchmarks/metrics.mjs";
import { budgetSource, GROUPS } from "../benchmarks/styles/cases.mjs";
import { classifyRun, parseArguments, runStyles } from "../benchmarks/run-styles.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
assert.ok(process.argv[2], "usage: node tests/benchmark_styles.mjs <compiler>");
const compiler = resolve(process.argv[2]);
assert.ok(existsSync(compiler), `the compiler ${compiler} does not exist`);

const ALLOWED_TICKETS = new Set(["PR67", "PR68", "PR69", "PR70", "PR71", "PR72", "PR73"]);
const groupNames = new Set();
for (const entry of GROUPS) {
  assert.ok(!groupNames.has(entry.group), `duplicate group: ${entry.group}`);
  groupNames.add(entry.group);
  assert.ok(entry.reference.variant.startsWith("imp"), `${entry.group}: reference must start with imp`);
  const variants = new Set([entry.reference.variant]);
  const modes = new Set([entry.reference.mode]);
  assert.match(entry.reference.variant, /^[a-z0-9-]+$/, `${entry.group}: reference variant format`);
  for (const formulation of entry.formulations) {
    assert.match(formulation.variant, /^[a-z0-9-]+$/, `${entry.group}: variant ${formulation.variant} format`);
    assert.ok(!variants.has(formulation.variant), `${entry.group}: duplicate variant ${formulation.variant}`);
    assert.ok(!modes.has(formulation.mode), `${entry.group}: duplicate mode ${formulation.mode}`);
    variants.add(formulation.variant);
    modes.add(formulation.mode);
    for (const ticket of formulation.measures) {
      assert.ok(ALLOWED_TICKETS.has(ticket), `${entry.group}/${formulation.variant}: unexpected ticket ${ticket}`);
    }
  }
  if (entry.program !== "budget") {
    assert.ok(existsSync(join(root, "benchmarks/styles", entry.program, "Main.tz")), `${entry.program}/Main.tz missing`);
  }
}

const generated3 = budgetSource(3);
assert.ok(generated3.includes("def k2 ::"), "budgetSource(3) defines k2");
assert.ok(generated3.includes("| 4 -> k2 xs"), "budgetSource(3) dispatches mode 4 to k2");
assert.ok(!generated3.includes("def k3 ::"), "budgetSource(3) does not define k3");
assert.equal(generated3.split("\n").length, 57);

const quickOptions = parseArguments(["--quick"]);
assert.equal(quickOptions.quick, true);
assert.equal(quickOptions.samples, 1);
assert.deepEqual(quickOptions.opt, ["O3", "O0"]);
assert.deepEqual(parseArguments(["--opt", "O3"]).opt, ["O3"]);
assert.deepEqual(parseArguments(["--opt", "O0"]).opt, ["O0"]);
assert.deepEqual(parseArguments(["--opt", "both"]).opt, ["O3", "O0"]);
assert.deepEqual(parseArguments(["--only", "reduce,scan"]).only, ["reduce", "scan"]);
assert.equal(parseArguments(["--no-frees"]).noFrees, true);
for (const bad of [
  ["--unknown"],
  ["--samples", "0"],
  ["--samples"],
  ["--opt", "O2"],
  ["--only", "missing"],
  ["--only", ","],
  ["--metrics", "/some/dir", "--samples", "3"],
  ["a", "b"],
]) {
  assert.throws(() => parseArguments(bad), /Usage:|unknown|invalid|missing|unexpected|empty|--metrics/, bad.join(" "));
}

assert.deepEqual(classifyRun({ status: 0 }), { completed: true });
assert.deepEqual(classifyRun({ status: 134, stderr: "trap: stack overflow\n" }), {
  completed: false,
  reason: "trap: stack overflow",
});
assert.deepEqual(classifyRun({ timedOut: true }), { completed: false, reason: "timeout" });

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-styles-test-"));
try {
  const metrics = join(temporary, "records");
  const summary = runStyles(parseArguments([compiler, "--quick", "--metrics", metrics]));
  assert.equal(summary.schema, 1);
  assert.equal(summary.mode, "quick");
  assert.equal(summary.samples, 1);
  assert.ok(summary.groups.length > 0);
  for (const group of summary.groups) {
    const ref = group.formulations.find((item) => item.variant === group.reference);
    assert.ok(ref, `${group.group}/${group.opt}: reference missing`);
    assert.equal(ref.status, "ok", `${group.group}/${group.opt}: reference status`);
    for (const item of group.formulations) {
      assert.equal(item.status, "ok", `${group.group}/${group.opt}/${item.variant}: status`);
      assert.equal(item.checksum, ref.checksum, `${group.group}/${group.opt}/${item.variant}: checksum`);
    }
  }
  const summaryFile = join(metrics, "styles-summary.json");
  assert.ok(existsSync(summaryFile), "styles-summary.json written");
  assert.deepEqual(JSON.parse(readFileSync(summaryFile, "utf8")), summary);

  const recordsFile = join(metrics, "styles.jsonl");
  if (!existsSync(recordsFile)) {
    assert.equal(summary.instructions, "unavailable", "records omitted only when instructions are unavailable");
    assert.ok(
      summary.groups.every((group) => group.formulations.every((item) => item.peak_rss_mib === undefined || item.peak_rss_mib === null)),
      "records omitted only when RSS is also unavailable",
    );
  } else {
    const records = readRecords(metrics);
    assert.ok(records.length > 0);
    assert.ok(records.every((record) => record.suite === "styles" && record.mode === "quick"));
    assert.ok(records.every((record) => record.metric === "instructions" || record.metric === "peak_rss"));
    if (summary.instructions === "unavailable") {
      assert.ok(records.every((record) => record.metric !== "instructions"), "no instruction records when unavailable");
    } else {
      assert.equal(summary.instructions, "measured");
      assert.ok(records.some((record) => record.metric === "instructions"), "instruction records written");
    }

    const again = spawnSync(process.execPath, [join(root, "benchmarks/run-styles.mjs"), compiler, "--quick", "--metrics", metrics], {
      cwd: root, encoding: "utf8", timeout: 60_000,
    });
    assert.ok(again.status !== 0 && /EEXIST/.test(again.stderr), "refuses to overwrite existing styles.jsonl");
  }
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
console.log("Paired style benchmarks: tables, arguments, classification and quick run verified");
