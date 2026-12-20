// Runs existing node suites with TSUZURI_TAG_FACTS=audit and proven (PR67).
// Audit mode traps whenever a pattern-matching read of an integer-stored union tag is out of
// range, so passing shows that compiled code never writes an out-of-range tag on those programs;
// proven mode marks full-case union switch defaults unreachable and emits llvm.assume facts.
//
//   node tests/tag_facts_audit.mjs [compiler] [mode ...]
//
// TSUZURI_AUDIT_SUITES=features,control names the suites to run instead.
import { spawnSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/debug/tsuzuri"));
const modes = process.argv.length > 3 ? process.argv.slice(3) : ["audit", "proven"];
if (!modes.every((mode) => ["audit", "proven", "off"].includes(mode))) {
  console.error("usage: node tests/tag_facts_audit.mjs [compiler] [audit|proven|off ...]");
  process.exit(2);
}

const defaults = ["features", "control", "computations", "json", "e2e"];
const named = process.env.TSUZURI_AUDIT_SUITES?.split(",").filter(Boolean);
const suites = (named ?? defaults).map((name) => [name, [`tests/${name}.mjs`, compiler]]);

let failed = 0;
for (const mode of modes) {
  for (const [name, args] of suites) {
    const start = Date.now();
    const result = spawnSync("node", args, {
      cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024, timeout: 2 * 60 * 60 * 1000,
      env: { ...process.env, TSUZURI_TAG_FACTS: mode },
    });
    const seconds = Math.round((Date.now() - start) / 1000);
    const ok = result.status === 0;
    failed += ok ? 0 : 1;
    console.log(`${ok ? "ok  " : "FAIL"} ${mode.padEnd(6)} ${name} ${seconds}s`);
    if (!ok) {
      console.log(`${result.stdout.split("\n").slice(-20).join("\n")}\n${result.stderr.split("\n").slice(-30).join("\n")}`);
    }
  }
}
if (failed) {
  console.error(`${failed} failed`);
  process.exit(1);
}
console.log("tag facts audit: every suite passed");
