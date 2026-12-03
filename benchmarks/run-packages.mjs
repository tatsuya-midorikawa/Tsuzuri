import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { platform } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { captureRun, parseTimeOutput, processRecords, writeRecords } from "./metrics.mjs";
import { moduleSource } from "./build/generate.mjs";

// PB20: a small root package (`app`) that uses a few modules of a large dependency package
// (`sdk`, a path dependency). Every sample follows an edit of a function body of the root, so
// the caches of the dependency are warm and the root is new each time.
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const compiler = resolve(args.shift() ?? "target/release/tsuzuri");
let out, modules = 500, used = 3, quick = false;
while (args.length) {
  const option = args.shift();
  if (option === "--out") out = resolve(args.shift());
  else if (option === "--modules") modules = Number(args.shift());
  else if (option === "--used") used = Number(args.shift());
  else if (option === "--quick") quick = true;
  else throw new Error(`unknown option ${option}`);
}
assert.ok(out, "--out is required");
if (quick) modules = Math.min(modules, 20);
assert.ok(Number.isSafeInteger(modules) && modules > 0 && modules <= 1000);
assert.ok(Number.isSafeInteger(used) && used > 0 && used <= modules);
assert.ok(["darwin", "linux"].includes(platform()), "RSS measurement requires macOS or Linux");
// A directory that an earlier run wrote to holds its projects and its cache.
for (const name of ["packages.jsonl", "projects", "cache"]) assert.ok(!existsSync(join(out, name)), `EEXIST: ${join(out, name)}`);
mkdirSync(out, { recursive: true });
const context = captureRun(out, { compiler, mode: quick ? "quick" : "benchmark" });

const sdk = join(out, "projects", "sdk"), app = join(out, "projects", "app");
mkdirSync(sdk, { recursive: true });
mkdirSync(app, { recursive: true });
writeFileSync(join(sdk, "Tsuzuri.toml"), `[package]\nname = "sdk"\nversion = "0.1.0"\n`);
for (let index = 0; index < modules; index++) writeFileSync(join(sdk, `Module${index}.tz`), moduleSource(index));
writeFileSync(join(app, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nsdk = { path = "../sdk" }\n`);
const picks = Array.from({ length: used }, (_, pick) => Math.floor(pick * modules / used));
// The edit changes a literal in the body of `total`: the interface of the root stays.
let edits = 0;
function edit() {
  edits += 1;
  writeFileSync(join(app, "Main.tz"), `using Sdk

private def total :: i64u -> i64u = \\seed ->
    let mut sum = ${edits}i64u
${picks.map((index) => `    sum = sum + Module${index}.run seed`).join("\n")}
    sum

def main :: unit -> i32 = \\() ->
    let! line = IO.readln ()
    let text = Maybe.default_value "" line
    let seed = String.length text as i64u
    do! IO.writeln (to_string (total seed))
    0
`);
}

// The knowledge graph is the project's default (in its own directory), whatever the shell sets.
const { TSUZURI_KG: _kg, TSUZURI_KG_DIR: _kgDirectory, ...environment } = process.env;
const cache = join(out, "cache");
const executable = join(out, "app.out");
const variants = [
  // `check` as a developer runs it: with the caches and the knowledge graph of the project.
  ["check", ["check", app], cache, "none"],
  ["check-no-kg", ["check", app, "--no-kg"], cache, "none"],
  // The reference: the analysis of the whole program, without any cache.
  ["check-uncached", ["check", app, "--no-kg"], "", "none"],
  ["build-o0", ["build", app, "-O0", "-o", executable], cache, "O0"],
  ["build-o3", ["build", app, "-O3", "-o", executable], cache, "O3"],
];
const workload = `sdk-${modules}-used-${used}`;
const records = [];
const manifests = [];
let checkDiagnostics;
for (const [variant, command, cacheDirectory, opt] of variants) {
  const samples = { wall_ms: [], user_ms: [], sys_ms: [], peak_rss_bytes: [], stderr: [] };
  for (let sample = 0; sample <= (quick ? 1 : 9); ++sample) {
    edit();
    const report = join(out, `${variant}-${sample}.time`);
    const start = process.hrtime.bigint();
    const child = spawnSync("/usr/bin/time", [platform() === "darwin" ? "-l" : "-v", "-o", report, compiler, ...command], {
      cwd: root, encoding: "utf8", timeout: 600_000, maxBuffer: 256 * 1024 * 1024,
      detached: true,
      env: { ...environment, LC_ALL: "C", TSUZURI_CACHE_DIR: cacheDirectory, TSUZURI_TIME_PASSES: "1" },
    });
    const wall = Number(process.hrtime.bigint() - start) / 1e6;
    if (child.error && child.pid) {
      try { process.kill(-child.pid, "SIGKILL"); }
      catch (error) { if (error.code !== "ESRCH") throw error; }
    }
    assert.ifError(child.error);
    assert.equal(child.status, 0, `${variant}: ${child.stdout}${child.stderr}`);
    if (variant.startsWith("check")) {
      // The summary of the dependency must not change what `check` prints.
      const diagnostics = child.stdout + child.stderr.split(/\r?\n/)
        .filter((line) => !line.startsWith('{"time_passes":')).join("\n");
      checkDiagnostics ??= diagnostics;
      assert.equal(diagnostics, checkDiagnostics, `${variant}: diagnostics changed`);
    }
    // The first sample fills the caches.
    if (sample === 0) continue;
    const timing = parseTimeOutput(readFileSync(report, "utf8"), platform());
    samples.wall_ms.push(wall);
    samples.user_ms.push(timing.user_ms);
    samples.sys_ms.push(timing.sys_ms);
    samples.peak_rss_bytes.push(timing.peak_rss_bytes);
    samples.stderr.push(child.stderr);
  }
  records.push(...processRecords(context, {
    suite: "packages", workload, size: modules, language: "tsuzuri", variant, target: "native", opt,
  }, samples, { phases: variant.startsWith("check") }));
  manifests.push({ workload, variant, command: [compiler, ...command], cache: cacheDirectory === "" ? "disabled" : "warm" });
  console.log(`${workload}/${variant}: ${samples.wall_ms.length} samples`);
}
writeFileSync(join(out, "projects.json"), JSON.stringify({ context, manifests, modules, used }, null, 2) + "\n");
console.log(writeRecords(out, "packages", records));
