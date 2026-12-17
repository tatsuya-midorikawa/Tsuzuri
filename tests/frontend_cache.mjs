import assert from "node:assert/strict";
import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";

// G17: the frontend cache under <cache root>/frontend/ must not change any output.
const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const repository = resolve(fileURLToPath(new URL("..", import.meta.url)));
const directory = mkdtempSync(join(tmpdir(), "tsuzuri-frontend-cache-e2e-"));
const cache = join(directory, "cache");
const frontend = join(cache, "frontend");
const env = { ...process.env, TSUZURI_CACHE_DIR: cache };
const disabled = { TSUZURI_CACHE_DIR: "" };

function cli(args, { success = true, overrides = {} } = {}) {
  const result = spawnSync(compiler, args, { encoding: "utf8", timeout: 300000, env: { ...env, ...overrides }, maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
function concurrent(args) {
  return new Promise((resolveChild, reject) => {
    const child = spawn(compiler, args, { env, stdio: ["ignore", "pipe", "pipe"] });
    let stderr = "";
    child.stderr.on("data", chunk => { stderr += chunk; });
    child.on("error", reject);
    child.on("exit", code => code === 0 ? resolveChild() : reject(new Error(stderr)));
  });
}
const files = prefix => readdirSync(frontend).filter(name => name.startsWith(prefix)).sort();
const packs = () => files("p-");
const manifests = () => files("m-");
const only = list => { assert.equal(list.length, 1, list.join(", ")); return list[0]; };
const manifest = () => JSON.parse(readFileSync(join(frontend, only(manifests()))));
const moduleOf = name => manifest().modules.find(module => module.name === name);
const same = (left, right) => assert.deepEqual(readFileSync(left), readFileSync(right));
const outcome = result => ({ status: result.status, stdout: result.stdout, stderr: result.stderr });

// The std modules that a program loads without naming an opt-in module (D-40).
const optIn = new Set([...readFileSync(join(repository, "src/stdlib.rs"), "utf8").matchAll(/module: "(\w+)",/g)].map(match => match[1]));
const defaultStd = readdirSync(join(repository, "std"))
  .filter(name => /\.(tz|tt|tc)$/.test(name))
  .map(name => name.replace(/\.(tz|tt|tc)$/, ""))
  .filter(name => !optIn.has(name))
  .sort();
assert.ok(optIn.size > 0 && defaultStd.length > 10, `${[...optIn]} ${defaultStd}`);

// The project of benchmarks/run-cache.mjs: Module<i>.value() is i, Main.tz sums them.
const count = 20;
const project = join(directory, "project");
mkdirSync(project);
const modulePath = index => join(project, `Module${index}.tz`);
const main = ["let mut total = 0"];
for (let index = 0; index < count; index++) {
  writeFileSync(modulePath(index), `def value :: i64\nfn value = ${index}\n`);
  main.push(`total = total + Module${index}.value()`);
}
main.push("total");
writeFileSync(join(project, "Main.tz"), `${main.join("\n")}\n`);
const sum = count * (count - 1) / 2;

const builds = [];
for (const target of ["native", "wasm32"]) {
  for (const level of ["-O0", "-O3"]) {
    builds.push([target, level, ["--emit", "llvm", level, ...(target === "wasm32" ? ["--target", "wasm32"] : [])]]);
  }
}
function emit(label, extra, overrides) {
  const outputs = [];
  for (const [target, level, args] of builds) {
    const output = join(directory, `${label}-${target}${level}.ll`);
    cli(["build", project, ...args, "-o", output, ...extra], { overrides });
    outputs.push(output);
  }
  return outputs;
}

try {
  // 1. The IR is byte-identical without the cache, cold and warm.
  const reference = emit("reference", ["--no-cache"]);
  assert.throws(() => statSync(cache), /ENOENT/);
  const cold = emit("cold", []);
  const warm = emit("warm", []);
  reference.forEach((path, index) => { same(path, cold[index]); same(path, warm[index]); });

  // 2. Running gives the independently computed sum, cold and warm.
  rmSync(frontend, { recursive: true, force: true });
  assert.equal(cli(["run", project]).stdout, `${sum}\n`);
  assert.equal(cli(["run", project]).stdout, `${sum}\n`);

  // 3. One pack and one manifest per project and kind; a warm run rewrites neither.
  const pack = join(frontend, only(packs()));
  const manifestPath = join(frontend, only(manifests()));
  const modules = manifest().modules;
  const user = modules.filter(module => module.origin === "user").map(module => module.name);
  const std = modules.filter(module => module.origin === "std").map(module => module.name);
  assert.deepEqual(user, ["Main", ...Array.from({ length: count }, (_, index) => `Module${index}`)].sort());
  assert.deepEqual(std.sort(), defaultStd);
  assert.deepEqual(modules.map(module => module.name), modules.map(module => module.name).sort());
  assert.equal(manifest().kind, "program");
  const coldPack = readFileSync(pack);
  const stamps = [statSync(pack).mtimeMs, statSync(manifestPath).mtimeMs];
  cli(["build", project, "--emit", "llvm", "-O0", "-o", join(directory, "again.ll")]);
  assert.deepEqual([statSync(pack).mtimeMs, statSync(manifestPath).mtimeMs], stamps);

  // 4. A body-only edit changes the module's source key but not its interface.
  const before = moduleOf("Module3");
  writeFileSync(modulePath(3), "def value :: i64\nfn value = 30\n");
  const edited = join(directory, "edited.ll");
  const editedReference = join(directory, "edited-reference.ll");
  cli(["build", project, "--emit", "llvm", "-o", edited]);
  cli(["build", project, "--emit", "llvm", "--no-cache", "-o", editedReference]);
  same(editedReference, edited);
  const after = moduleOf("Module3");
  assert.notEqual(after.source, before.source);
  assert.equal(after.interface, before.interface);
  assert.equal(moduleOf("Module4").source, modules.find(module => module.name === "Module4").source);
  assert.equal(cli(["run", project]).stdout, `${sum - 3 + 30}\n`);

  // 5. A header edit changes the interface; the diagnostics match the uncached ones.
  writeFileSync(modulePath(3), "def value :: i32\nfn value = 30\n");
  const failed = cli(["build", project, "--emit", "llvm", "--json", "-o", edited], { success: false });
  const failedReference = cli(["build", project, "--emit", "llvm", "--json", "--no-cache", "-o", edited], { success: false });
  assert.deepEqual(outcome(failed), outcome(failedReference));
  assert.notEqual(failed.status, 0);
  assert.match(failed.stderr, /"code":"E1003"/);
  assert.notEqual(moduleOf("Module3").interface, before.interface);
  writeFileSync(modulePath(3), "def value :: i64\nfn value = 3\n");
  cli(["build", project, "--emit", "llvm", "-O0", "-o", edited]);
  same(reference[0], edited);
  assert.deepEqual(readFileSync(pack), coldPack);

  // 6. A corrupt, empty or symlinked pack is a miss that the next build replaces.
  const corruptions = [
    () => { const bytes = readFileSync(pack); bytes[bytes.length - 1] ^= 1; writeFileSync(pack, bytes); },
    () => writeFileSync(pack, ""),
    () => { const elsewhere = join(directory, "elsewhere.tzp"); writeFileSync(elsewhere, coldPack); rmSync(pack); symlinkSync(elsewhere, pack); },
  ];
  for (const corrupt of corruptions) {
    corrupt();
    const output = join(directory, "corrupt.ll");
    cli(["build", project, "--emit", "llvm", "-O0", "-o", output]);
    same(reference[0], output);
    assert.ok(lstatSync(pack).isFile());
    assert.deepEqual(readFileSync(pack), coldPack);
  }

  // 7. Concurrent cold builds all succeed with the same IR and leave no temporary files.
  rmSync(frontend, { recursive: true, force: true });
  await Promise.all(Array.from({ length: 6 }, (_, index) => concurrent(["build", project, "--emit", "llvm", "-O0", "-o", join(directory, `race-${index}.ll`)])));
  for (let index = 0; index < 6; index++) same(reference[0], join(directory, `race-${index}.ll`));
  assert.deepEqual(files(".tmp-"), []);
  assert.deepEqual(readFileSync(pack), coldPack);

  // 8. Diagnostics keep their codes, messages, positions and order.
  const syntax = join(directory, "syntax");
  mkdirSync(syntax);
  writeFileSync(join(syntax, "Main.tz"), "Alpha.one () + Beta.two ()\n");
  writeFileSync(join(syntax, "Alpha.tz"), "def one :: unit -> i64 = \\_ -> (1 +\n");
  writeFileSync(join(syntax, "Beta.tz"), "def two :: unit -> = 2\n");
  const typed = join(directory, "typed");
  mkdirSync(typed);
  writeFileSync(join(typed, "Main.tz"), "let unused = 1\nAlpha.one () + Beta.two () + Gamma.three ()\n");
  writeFileSync(join(typed, "Alpha.tz"), "def one :: unit -> i64 = \\_ ->\n    let spare = 2\n    true\n");
  writeFileSync(join(typed, "Beta.tz"), "def two :: unit -> i64 = \\_ -> \"two\"\n");
  writeFileSync(join(typed, "Gamma.tz"), "def three :: unit -> i64 = \\_ ->\n    let idle = 3\n    3\n");
  for (const target of [syntax, typed]) {
    rmSync(frontend, { recursive: true, force: true });
    const uncached = cli(["check", target, "--json"], { success: false, overrides: disabled });
    const coldCheck = cli(["check", target, "--json"], { success: false });
    const warmCheck = cli(["check", target, "--json"], { success: false });
    assert.notEqual(uncached.status, 0);
    assert.deepEqual(outcome(coldCheck), outcome(uncached));
    assert.deepEqual(outcome(warmCheck), outcome(uncached));
    const build = ["build", target, "--emit", "llvm", "--json", "-o", join(directory, "failed.ll")];
    assert.deepEqual(outcome(cli(build, { success: false })), outcome(cli([...build, "--no-cache"], { success: false })));
  }
  const reported = cli(["check", syntax, "--json"], { success: false }).stderr.trim().split("\n").map(line => JSON.parse(line));
  assert.ok(reported.filter(diagnostic => diagnostic.code === "E0002").length >= 2, JSON.stringify(reported));
  writeFileSync(join(typed, "Alpha.tz"), "def one :: unit -> i64 = \\_ ->\n    let spare = 2\n    1\n");
  writeFileSync(join(typed, "Beta.tz"), "def two :: unit -> i64 = \\_ -> 2\n");
  const warned = cli(["check", typed, "--json"]);
  assert.deepEqual(outcome(warned), outcome(cli(["check", typed, "--json"], { overrides: disabled })));
  assert.equal((warned.stderr.match(/"code":"W1001"/g) ?? []).length, 3, warned.stderr);

  // 9. TSUZURI_CACHE_DIR= disables both caches; an unrelated directory is left alone.
  const empty = cli(["build", project, "--emit", "llvm", "-O0", "-o", join(directory, "empty.ll")], { overrides: disabled });
  assert.match(empty.stderr, /build cache disabled/);
  same(reference[0], join(directory, "empty.ll"));
  const unrelated = join(directory, "unrelated");
  mkdirSync(unrelated);
  writeFileSync(join(unrelated, "keep"), "preserved");
  const foreign = cli(["build", project, "--emit", "llvm", "-O0", "-o", join(directory, "foreign.ll")], { overrides: { TSUZURI_CACHE_DIR: unrelated } });
  assert.match(foreign.stderr, /cache disabled/);
  assert.deepEqual(readdirSync(unrelated), ["keep"]);
  same(reference[0], join(directory, "foreign.ll"));

  // 10. check, test and doc use the cache too (D5) with unchanged output; --no-cache stays build/run only.
  rmSync(cache, { recursive: true, force: true });
  const checked = cli(["check", project]);
  only(packs());
  assert.equal(manifest().kind, "program");
  assert.deepEqual(outcome(cli(["check", project])), outcome(checked));
  assert.deepEqual(outcome(checked), outcome(cli(["check", project], { overrides: disabled })));
  assert.equal(JSON.parse(cli(["check", project, "--no-cache", "--json"], { success: false }).stderr).code, "E2000");
  assert.equal(JSON.parse(cli(["test", project, "--no-cache", "--json"], { success: false }).stderr).code, "E2000");
  const tested = join(directory, "tested");
  mkdirSync(tested);
  writeFileSync(join(tested, "Math2.tz"), "def double :: i64 -> i64 = \\x -> x * 2\n\ntest \"doubles\" = assert (double 21 == 42)\n\ntest \"fails\" = assert (double 2 == 5)\n");
  const testUncached = cli(["test", tested], { success: false, overrides: disabled });
  assert.notEqual(testUncached.status, 0);
  for (let run = 0; run < 2; run++) assert.deepEqual(outcome(cli(["test", tested], { success: false })), outcome(testUncached));
  const documented = [join(directory, "docs-uncached"), join(directory, "docs-cold"), join(directory, "docs-warm")];
  cli(["doc", project, "-o", documented[0]], { overrides: disabled });
  cli(["doc", project, "-o", documented[1]]);
  cli(["doc", project, "-o", documented[2]]);
  for (const name of readdirSync(documented[0])) {
    same(join(documented[0], name), join(documented[1], name));
    same(join(documented[0], name), join(documented[2], name));
  }
  const kinds = manifests().map(name => JSON.parse(readFileSync(join(frontend, name))).kind).sort();
  assert.deepEqual(kinds, ["docs", "program", "tests"]);

  // 11. PB28: reduced dependency analysis in builds produces byte-identical LLVM IR to full
  // uncached analysis across native (-O0, -O3, -g, --trap-info) and standalone wasm32 (-O0, -O3).
  const pb28Root = join(directory, "pb28");
  const pb28Sdk = join(pb28Root, "sdk");
  const pb28App = join(pb28Root, "app");
  const pb28Cache = join(pb28Root, "cache");
  mkdirSync(pb28Sdk, { recursive: true });
  mkdirSync(pb28App, { recursive: true });
  writeFileSync(join(pb28Sdk, "Tsuzuri.toml"), `[package]\nname = "sdk"\nversion = "0.1.0"\n`);
  writeFileSync(join(pb28Sdk, "Core.tz"), `record Boxed<'a> { value: 'a }

record Handle { id: i64 }

instance Drop<Handle> {
    fn drop _h = ()
}

record DeadHandle<'a> { item: 'a }

instance Drop<DeadHandle<'a>> {
    fn drop _h = ()
}

const Offsets: [i64] = [4, 9, 13]

def id :: 'a -> 'a = \\x -> x

def compute :: i64 -> i64 = \\n ->
    let shift = \\k -> k + Offsets[1]
    let boxed = Boxed { value: id (shift n) }
    let h = Handle { id: boxed.value }
    h.id

def unreached :: i64 -> i64 = \\x ->
    let f = \\v -> v * 3 + Offsets[0]
    let u: (i64 | string) = if x > 0 then f x else "none"
    let dh = DeadHandle { item: Boxed { value: id true } }
    let _ = id [1i64, 2i64]
    let n = match u with
        | :? i64 as a -> a
        | :? string as s -> String.len s
    if dh.item.value then n else 0
`);
  writeFileSync(join(pb28Sdk, "Unused.tz"), `def extra :: i64 -> i64 = \\x -> Core.unreached x + 1\n`);
  writeFileSync(join(pb28App, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nsdk = { path = "../sdk" }\n`);
  const writePb28Main = (seed) => writeFileSync(join(pb28App, "Main.tz"), `using Sdk

def main :: unit -> i32 = \\() ->
    do! IO.puts (str (Core.compute ${seed}))
    0

export def calc :: i64 -> i64 = \\n -> Core.compute (n + ${seed})
`);
  writePb28Main(1);

  const spyDir = join(pb28Root, "spy");
  mkdirSync(spyDir, { recursive: true });
  const realClang = process.env.TSUZURI_CLANG ?? "clang";
  const realStem = basename(realClang).replace(/\.(exe|cmd|bat)$/i, "");
  const spyName = realStem === "tsuzuri-clang" ? "tsuzuri-clang" : "clang-spy";
  const spyScript = join(spyDir, `${spyName}.mjs`);
  writeFileSync(spyScript, `#!${process.execPath}
import { spawnSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import { basename } from "node:path";
const args = process.argv.slice(2);
const save = process.env.PB28_IR_OUT;
if (save) {
  for (const arg of args) {
    if (basename(arg) === "module.ll") copyFileSync(arg, save);
  }
}
const result = spawnSync(process.env.PB28_REAL_CLANG, args, { stdio: "inherit" });
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
`);
  let spyClang = spyScript;
  if (process.platform === "win32") {
    spyClang = join(spyDir, `${spyName}.cmd`);
    writeFileSync(spyClang, `@"${process.execPath}" "${spyScript}" %*\r\n`);
  } else {
    chmodSync(spyScript, 0o755);
  }

  const exeSuffix = process.platform === "win32" ? ".exe" : "";
  // Cold build records the dependency summary in `pb28Cache`.
  cli(["build", pb28App, "-O0", "--no-kg", "-o", join(pb28Root, `cold${exeSuffix}`)], {
    overrides: { TSUZURI_CACHE_DIR: pb28Cache },
  });
  // Edit root function body only so the summary is reused without reparsing dependencies.
  writePb28Main(5);
  const pb28Cases = [
    ["native-o0", ["-O0", "--no-kg"], `native-o0${exeSuffix}`],
    ["native-o3", ["-O3", "--no-kg"], `native-o3${exeSuffix}`],
    ["native-trap", ["-O0", "--trap-info", "--no-kg"], `native-trap${exeSuffix}`],
    ["native-debug", ["-O0", "-g", "--no-kg"], `native-debug${exeSuffix}`],
    ["wasm32-o0", ["--target", "wasm32", "-O0", "--no-kg"], "wasm32-o0.wasm"],
    ["wasm32-o3", ["--target", "wasm32", "-O3", "--no-kg"], "wasm32-o3.wasm"],
  ];
  for (const [label, extraArgs, artifactName] of pb28Cases) {
    const refIr = join(pb28Root, `${label}-ref.ll`);
    const redIr = join(pb28Root, `${label}-red.ll`);
    const refOut = join(pb28Root, `ref-${artifactName}`);
    const redOut = join(pb28Root, `red-${artifactName}`);
    cli(["build", pb28App, ...extraArgs, "-o", refOut], {
      overrides: {
        TSUZURI_CACHE_DIR: "",
        TSUZURI_CODEGEN_UNITS: "single",
        TSUZURI_CLANG: spyClang,
        PB28_REAL_CLANG: realClang,
        PB28_IR_OUT: refIr,
      },
    });
    const reduced = cli(["build", pb28App, ...extraArgs, "-o", redOut], {
      overrides: {
        TSUZURI_CACHE_DIR: pb28Cache,
        TSUZURI_CODEGEN_UNITS: "single",
        TSUZURI_CLANG: spyClang,
        PB28_REAL_CLANG: realClang,
        PB28_IR_OUT: redIr,
        TSUZURI_TIME_PASSES: "1",
      },
    });
    assert.match(reduced.stderr, /"name":"summary-plan"/, `${label}: expected reduced analysis`);
    assert.doesNotMatch(reduced.stderr, /"name":"parse"/, `${label}: unexpected full parse`);
    same(refIr, redIr);
    if (label === "native-o0") {
      const refRun = spawnSync(refOut, [], { encoding: "utf8", timeout: 30000 });
      const redRun = spawnSync(redOut, [], { encoding: "utf8", timeout: 30000 });
      assert.equal(refRun.status, 0);
      assert.equal(redRun.status, 0);
      assert.equal(redRun.stdout, "14\n");
      assert.equal(redRun.stdout, refRun.stdout);
    }
  }

  // 12. PB34: alternating `check` (ContractMode::Check) and `build` (ContractMode::Off) with KG
  // enabled keeps both mode-scoped `.tzg` records, stays in reduced analysis across native
  // (-O0, -O3, -g) and wasm32 (-O0, -O3), and produces byte-identical IR and KG output.
  const pb34Cache = join(pb28Root, "cache-pb34");
  const readKg = (dir) => {
    const entries = [];
    const walk = (current, rel) => {
      for (const name of readdirSync(current).sort()) {
        if (name === ".tsuzuri-kg") continue;
        const full = join(current, name);
        const childRel = rel ? `${rel}/${name}` : name;
        if (statSync(full).isDirectory()) walk(full, childRel);
        else entries.push([childRel, readFileSync(full)]);
      }
    };
    walk(dir, "");
    return entries;
  };
  let pb34Seed = 10;
  writePb28Main(pb34Seed++);
  cli(["check", pb28App], {
    overrides: { TSUZURI_CACHE_DIR: pb34Cache, TSUZURI_KG: "1", TSUZURI_KG_DIR: join(pb28Root, "kg-pb34-warm-check") },
  });
  writePb28Main(pb34Seed++);
  cli(["build", pb28App, "-O0", "-o", join(pb28Root, `pb34-warm${exeSuffix}`)], {
    overrides: { TSUZURI_CACHE_DIR: pb34Cache, TSUZURI_KG: "1", TSUZURI_KG_DIR: join(pb28Root, "kg-pb34-warm-build") },
  });
  const pb34Graphs = readdirSync(join(pb34Cache, "frontend")).filter(name => name.endsWith(".tzg")).sort();
  assert.equal(pb34Graphs.length, 2, pb34Graphs.join(", "));
  assert.ok(pb34Graphs.some(name => name.endsWith("-check.tzg")), pb34Graphs.join(", "));
  assert.ok(pb34Graphs.some(name => name.endsWith("-off.tzg")), pb34Graphs.join(", "));

  const pb34Cases = [
    ["native-o0", ["-O0"], `pb34-native-o0${exeSuffix}`],
    ["native-o3", ["-O3"], `pb34-native-o3${exeSuffix}`],
    ["native-debug", ["-O0", "-g"], `pb34-native-debug${exeSuffix}`],
    ["wasm32-o0", ["--target", "wasm32", "-O0"], "pb34-wasm32-o0.wasm"],
    ["wasm32-o3", ["--target", "wasm32", "-O3"], "pb34-wasm32-o3.wasm"],
  ];
  for (const [label, extraArgs, artifactName] of pb34Cases) {
    // Alternate to `check` with KG enabled.
    writePb28Main(pb34Seed++);
    const chkRefKg = join(pb28Root, `kg-pb34-${label}-chk-ref`);
    const chkRedKg = join(pb28Root, `kg-pb34-${label}-chk-red`);
    cli(["check", pb28App], {
      overrides: { TSUZURI_CACHE_DIR: "", TSUZURI_KG: "1", TSUZURI_KG_DIR: chkRefKg },
    });
    const chkRed = cli(["check", pb28App], {
      overrides: {
        TSUZURI_CACHE_DIR: pb34Cache,
        TSUZURI_KG: "1",
        TSUZURI_KG_DIR: chkRedKg,
        TSUZURI_TIME_PASSES: "1",
      },
    });
    assert.match(chkRed.stderr, /"name":"summary-plan"/, `pb34 check before ${label}: expected reduced analysis`);
    assert.doesNotMatch(chkRed.stderr, /"name":"parse"/, `pb34 check before ${label}: unexpected full parse`);
    assert.deepEqual(readKg(chkRedKg), readKg(chkRefKg), `pb34 check KG before ${label}`);

    // Alternate to `build` with KG enabled and verify both IR and KG match full uncached build.
    writePb28Main(pb34Seed++);
    const refIr = join(pb28Root, `pb34-${label}-ref.ll`);
    const redIr = join(pb28Root, `pb34-${label}-red.ll`);
    const refOut = join(pb28Root, `ref-${artifactName}`);
    const redOut = join(pb28Root, `red-${artifactName}`);
    const bldRefKg = join(pb28Root, `kg-pb34-${label}-bld-ref`);
    const bldRedKg = join(pb28Root, `kg-pb34-${label}-bld-red`);
    cli(["build", pb28App, ...extraArgs, "-o", refOut], {
      overrides: {
        TSUZURI_CACHE_DIR: "",
        TSUZURI_KG: "1",
        TSUZURI_KG_DIR: bldRefKg,
        TSUZURI_CODEGEN_UNITS: "single",
        TSUZURI_CLANG: spyClang,
        PB28_REAL_CLANG: realClang,
        PB28_IR_OUT: refIr,
      },
    });
    const bldRed = cli(["build", pb28App, ...extraArgs, "-o", redOut], {
      overrides: {
        TSUZURI_CACHE_DIR: pb34Cache,
        TSUZURI_KG: "1",
        TSUZURI_KG_DIR: bldRedKg,
        TSUZURI_CODEGEN_UNITS: "single",
        TSUZURI_CLANG: spyClang,
        PB28_REAL_CLANG: realClang,
        PB28_IR_OUT: redIr,
        TSUZURI_TIME_PASSES: "1",
      },
    });
    assert.match(bldRed.stderr, /"name":"summary-plan"/, `pb34 build ${label}: expected reduced analysis`);
    assert.doesNotMatch(bldRed.stderr, /"name":"parse"/, `pb34 build ${label}: unexpected full parse`);
    same(refIr, redIr);
    assert.deepEqual(readKg(bldRedKg), readKg(bldRefKg), `pb34 build KG ${label}`);
  }

  // 13. PB36: compiler-shared embedded `std` summary (`std-*.tzs`) skips unreachable `std`
  // bodies in single-shot `check`, `build`, and `run` while preserving byte-identical IR and KG.
  const pb36Cache = join(pb28Root, "cache-pb36");
  const helloDir = join(repository, "examples/hello");
  const polyDir = join(repository, "examples/polymorphism");
  const gpuDir = join(repository, "tests/fixtures/gpu_device_forms");
  // Cold check records `std-*.tzs` in `pb36Cache`.
  cli(["check", helloDir, "--no-server"], {
    overrides: { TSUZURI_CACHE_DIR: pb36Cache, TSUZURI_KG: "0" },
  });
  const stdSummaries = readdirSync(join(pb36Cache, "frontend")).filter(name => name.startsWith("std-") && name.endsWith(".tzs"));
  assert.ok(stdSummaries.length >= 1, `expected std-*.tzs in ${pb36Cache}/frontend`);
  for (const [tag, projDir, requireReduced, targets] of [
    ["hello", helloDir, false, [
      ["native-o0", ["-O0", "--no-kg"], `pb36-hello-native-o0${exeSuffix}`],
      ["native-o3", ["-O3", "--no-kg"], `pb36-hello-native-o3${exeSuffix}`],
      ["wasm32-o0", ["--target", "wasm32", "-O0", "--no-kg"], "pb36-hello-wasm32.wasm"],
    ]],
    ["poly", polyDir, false, [
      ["native-o0", ["-O0", "--no-kg"], `pb36-poly-native-o0${exeSuffix}`],
    ]],
    ["gpu", gpuDir, true, [
      ["native-o0", ["-O0", "--no-kg"], `pb36-gpu-native-o0${exeSuffix}`],
      ["wasm32-webgpu-o0", ["--target", "wasm32", "--wasm-feature", "webgpu", "-O0", "--no-kg"], "pb36-gpu-wasm32.wasm"],
    ]],
  ]) {
    for (const [label, extraArgs, artifact] of targets) {
      const refIr = join(pb28Root, `pb36-${tag}-${label}-ref.ll`);
      const redIr = join(pb28Root, `pb36-${tag}-${label}-red.ll`);
      cli(["build", projDir, ...extraArgs, "--no-server", "-o", join(pb28Root, `ref-${artifact}`)], {
        overrides: {
          TSUZURI_CACHE_DIR: "",
          TSUZURI_CODEGEN_UNITS: "single",
          TSUZURI_CLANG: spyClang,
          PB28_REAL_CLANG: realClang,
          PB28_IR_OUT: refIr,
        },
      });
      const reduced = cli(["build", projDir, ...extraArgs, "--no-server", "-o", join(pb28Root, `red-${artifact}`)], {
        overrides: {
          TSUZURI_CACHE_DIR: pb36Cache,
          TSUZURI_CODEGEN_UNITS: "single",
          TSUZURI_CLANG: spyClang,
          PB28_REAL_CLANG: realClang,
          PB28_IR_OUT: redIr,
          TSUZURI_TIME_PASSES: "1",
        },
      });
      assert.match(reduced.stderr, /"name":"std-summary-plan"/, `pb36 ${tag} ${label}: expected std-summary-plan`);
      if (requireReduced) {
        assert.match(reduced.stderr, /"name":"std-summary-reduced"/, `pr49 ${tag} ${label}: expected std-summary-reduced`);
      }
      same(refIr, redIr);
    }
  }
  // 14. E31: the pack is shared by every target, and keeps the parses of the sources of other targets. Checking macOS,
  // Windows and macOS again parses each source once: the third check finds every source in the pack and rewrites
  // neither the pack nor its manifest.
  {
    const targetsRoot = join(directory, "targets");
    const kit = join(targetsRoot, "kit");
    const targetsCache = join(targetsRoot, "cache");
    const targetsFrontend = join(targetsCache, "frontend");
    mkdirSync(join(kit, "MacOS"), { recursive: true });
    mkdirSync(join(kit, "Windows"), { recursive: true });
    writeFileSync(join(kit, "Tsuzuri.toml"), '[package]\nname = "kit"\nversion = "0.1.0"\n\n[sources]\nmacos = ["MacOS"]\nwindows = ["Windows"]\n');
    writeFileSync(join(kit, "Main.tz"), "def main :: unit -> i32 = \\() -> 0\n");
    writeFileSync(join(kit, "MacOS", "Os.tz"), "def os :: i64 = 1\n");
    writeFileSync(join(kit, "Windows", "Os.tz"), "def os :: i64 = 2\n");
    const check = target => cli(["check", kit, "--target", target], { overrides: { TSUZURI_CACHE_DIR: targetsCache } });
    const stored = () => readdirSync(targetsFrontend).filter(name => name.startsWith("p-") || name.startsWith("m-")).sort()
      .map(name => [name, createHash("sha256").update(readFileSync(join(targetsFrontend, name))).digest("hex"), statSync(join(targetsFrontend, name)).mtimeMs]);
    check("aarch64-apple-darwin");
    check("x86_64-pc-windows-msvc");
    const before = stored();
    assert.equal(before.filter(([name]) => name.startsWith("p-")).length, 1, before.map(([name]) => name).join(", "));
    check("aarch64-apple-darwin");
    assert.deepEqual(stored(), before);
  }
  console.log("frontend cache e2e: ok");
} finally {
  rmSync(directory, { recursive: true, force: true });
}
