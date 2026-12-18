// PX07: benchmarks/handoff gives the same answer in both styles, the probe counts exactly, and the runner writes records. No speed check.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { platform, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readRecords } from "../benchmarks/metrics.mjs";
import { buildFreeProbe, countFrees, countIr, parseArguments, parseInstructions, runHandoff } from "../benchmarks/run-handoff.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
assert.ok(process.argv[2], "usage: node tests/benchmark_handoff.mjs <compiler>");
const compiler = resolve(process.argv[2]);
assert.ok(existsSync(compiler), `the compiler ${compiler} does not exist`);
const exeSuffix = platform() === "win32" ? ".exe" : "";

function run(command, args, options = {}) {
  const child = spawnSync(command, args, { cwd: root, encoding: "utf8", timeout: 600_000, ...options });
  if (child.error) throw child.error;
  return child;
}
function runChecked(command, args, options) {
  const child = run(command, args, options);
  assert.equal(child.status, 0, `${command} ${args.join(" ")}\n${child.stdout}${child.stderr}`);
  return child.stdout;
}

const defaults = parseArguments([]);
assert.deepEqual([defaults.samples, defaults.metrics, defaults.lto, defaults.suites], [9, null, ["default", "full"], ["handoff", "algorithm"]]);
const chosen = parseArguments(["/some/compiler", "--samples", "3", "--lto", "full", "--suite", "algorithm", "--metrics", "/some/run"]);
assert.deepEqual(chosen, { compiler: resolve("/some/compiler"), samples: 3, metrics: resolve("/some/run"), lto: ["full"], suites: ["algorithm"] });
assert.deepEqual(parseArguments(["--lto", "both", "--suite", "all"]), defaults);
for (const bad of [["--samples", "0"], ["--samples"], ["--lto", "thin"], ["--suite", "regex"], ["--quick"], ["a", "b"]]) {
  assert.throws(() => parseArguments(bad), /Usage:/, bad.join(" "));
}

// The two reports, as the tools write them. A hybrid CPU has a line for each kind of core.
assert.equal(parseInstructions("        0.03 real         0.02 user         0.00 sys\n             2981888  maximum resident set size\n           272340853  instructions retired\n            76748878  cycles elapsed\n", "darwin"), 272340853);
assert.equal(parseInstructions("        0.03 real         0.02 user         0.00 sys\n             2981888  maximum resident set size\n", "darwin"), null);
assert.equal(parseInstructions("                   0  instructions retired\n", "darwin"), null);
assert.equal(parseInstructions("# started on Fri Dec 18 10:00:00 2026\n\n272340853,,instructions:u,25000000,100.00,,\n", "linux"), 272340853);
assert.equal(parseInstructions("1000,,cpu_atom/instructions/u,10,40.00,,\n234,,cpu_core/instructions/u,15,60.00,,\n", "linux"), 1234);
for (const absent of ["<not supported>", "<not counted>"]) assert.equal(parseInstructions(`${absent},,instructions:u,0,100.00,,\n`, "linux"), null);

assert.deepEqual(countIr("define void @f(ptr %a) {\n  call void @tz.free(ptr %a)\n  tail call void @tz.free(ptr %a)\n  store { ptr, i64 } zeroinitializer, ptr %b\n  call void @tz.free.other(ptr %a)\n}\n"),
  { lines: 6, frees: 2, zeros: 1 });

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-handoff-test-"));
try {
  runChecked(compiler, ["fmt", "--check", "benchmarks/handoff/Main.tz"]);
  const executables = ["-O0", "-O3"].map((level) => {
    const executable = join(temporary, `handoff${level}${exeSuffix}`);
    runChecked(compiler, ["build", "benchmarks/handoff", level, "--no-kg", "-o", executable]);
    return executable;
  });
  for (const executable of executables) {
    for (const window of [32, 4096, 1048576]) for (const style of ["fp", "imp"]) {
      // MODE 0 never matches. In MODE 1 every byte extends the match, so two repetitions match the 1 MiB text twice.
      for (const [mode, total] of [["0", "0"], ["1", "2097152"]]) {
        assert.equal(runChecked(executable, [style, mode, String(window), "2"]).trim(), total, `${executable}: ${style} mode ${mode} window ${window}`);
      }
    }
    for (const args of [[], ["fp", "1", "32"], ["fp", "1", "32", "2", "2"]]) assert.equal(run(executable, args).status, 2, `${args.length} arguments`);
  }
  console.log("Handoff benchmark: both styles agree at -O0 and -O3");

  // A program that frees null `argv[1]` times and a block `argv[2]` times: the counts of two runs differ by exactly that.
  const probe = buildFreeProbe(temporary);
  if (probe) {
    const source = join(temporary, "frees.c"), program = join(temporary, "frees");
    writeFileSync(source, "#include <stdlib.h>\nint main(int argc, char **argv) {\n    void *volatile null = 0;\n    (void)argc;\n"
      + "    for (int i = atoi(argv[1]); i > 0; --i) free(null);\n    for (int i = atoi(argv[2]); i > 0; --i) { void *volatile block = malloc(8); free(block); }\n}\n");
    runChecked(process.env.TSUZURI_CLANG ?? "clang", ["-std=c11", source, "-o", program]);
    const base = countFrees(probe, program, ["0", "0"]), counted = countFrees(probe, program, ["1000", "30"]);
    assert.deepEqual([counted.null - base.null, counted.nonnull - base.nonnull], [1000, 30]);
    // The probe does not change what a program writes.
    for (const style of ["fp", "imp"]) assert.equal(countFrees(probe, executables[1], [style, "1", "32", "2"]).stdout.trim(), "2097152");
    console.log("Handoff benchmark: the free probe counts exactly");
  }

  const metrics = join(temporary, "records"), runner = join(root, "benchmarks/run-handoff.mjs");
  const args = [runner, compiler, "--suite", "handoff", "--samples", "1", "--metrics", metrics];
  const output = runChecked(process.execPath, args);
  if (output.includes("測れない")) {
    assert.ok(!existsSync(join(metrics, "handoff.jsonl")), "no count, no record");
    console.log("Handoff benchmark: this host cannot count instructions, and the runner says so");
  } else {
    const records = readRecords(metrics);
    assert.deepEqual(records.map(({ workload, variant, size }) => [workload, variant, size]).sort(), ["fp", "imp"].flatMap((style) => ["default", "full"].flatMap((lto) => [
      ["handoff-byte", `${style}-lto-${lto}`, 20 * 1048576], ["handoff-call", `${style}-lto-${lto}`, 20 * (32768 - 256)]])).sort());
    assert.ok(records.every((record) => record.suite === "handoff" && record.metric === "instructions" && record.mode === "quick" && record.median > 0));
    const again = run(process.execPath, args);
    assert.ok(again.status !== 0 && /EEXIST/.test(again.stderr), "a run never replaces the records of another");
    console.log("Handoff benchmark: the runner writes records");
  }

  // A host without a counter measures nothing, says so and succeeds.
  const lines = [], log = console.log;
  console.log = (line) => lines.push(line);
  let unmeasured;
  try {
    unmeasured = runHandoff(parseArguments([compiler, "--suite", "handoff", "--samples", "1", "--metrics", join(temporary, "unmeasured")]), { system: "win32" });
  } finally {
    console.log = log;
  }
  assert.deepEqual(unmeasured, { handoff: [], algorithm: [], ir: [] });
  assert.match(lines.join("\n"), /`fp` \| 測れない \| 測れない \|[^]*実行命令数: 測れない/);
  assert.ok(!existsSync(join(temporary, "unmeasured")));
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
console.log("Handoff benchmark: all checks passed");
