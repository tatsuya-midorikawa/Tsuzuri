import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const objdump = process.env.TSUZURI_OBJDUMP ?? "llvm-objdump";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-wasm-simd-"));
const vectorInstruction = /\b(?:v128|i8x16|i16x8|i32x4|i64x2|f32x4|f64x2)\./;
function execute(program, args, env = process.env) {
  const result = spawnSync(program, args, { encoding: "utf8", env, timeout: 180_000, maxBuffer: 16 * 1024 * 1024 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}
function runAsync(program, args, env = process.env) {
  return new Promise((res, rej) => {
    const child = spawn(program, args, { env, stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "", stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("error", rej);
    child.on("close", (status) => {
      if (status === 0) res(stdout);
      else rej(new Error(`${program} ${args.join(" ")} exited ${status}\n${stdout}\n${stderr}`));
    });
  });
}
function checkNarrowExports(instance) {
  const u = (b, v) => BigInt.asUintN(b, v);
  const s = (b, v) => BigInt.asIntN(b, v);
  const m = (b, c) => c & BigInt(b - 1);
  const lshr = (b, v, c) => u(b, v) >> m(b, c);
  const ashr = (b, v, c) => s(b, s(b, v) >> m(b, c));
  const shl = (b, v, c) => u(b, u(b, v) << m(b, c));
  const rotl = (b, v, c) => {
    const k = m(b, c), x = u(b, v);
    return k === 0n ? x : u(b, (x << k) | (x >> (BigInt(b) - k)));
  };
  const rotr = (b, v, c) => {
    const k = m(b, c), x = u(b, v);
    return k === 0n ? x : u(b, (x >> k) | (x << (BigInt(b) - k)));
  };
  const pair = (v1, v0) => v1 * 1000n + v0;
  const sum64 = (fn) => {
    let acc = 0n;
    for (let i = 0n; i < 64n; i++) acc += fn(i);
    return acc;
  };
  const ex = instance.exports;
  for (const value of [240n, -16n, 496n]) {
    for (const count of [0n, 4n, 7n, 8n, -5n]) {
      const x8 = u(8, value), sq8 = u(8, x8 * x8);
      assert.equal(ex.tz_narrow_shift_i8ux16(value, count), pair(lshr(8, x8, count), x8));
      assert.equal(ex.tz_narrow_shift_i8ux32(value, count), pair(lshr(8, x8, count), x8));
      assert.equal(ex.tz_narrow_ushr_i8x16(value, count), pair(lshr(8, x8, count), x8));
      assert.equal(ex.tz_narrow_shift_assign_i8ux16(value, count), pair(lshr(8, x8, count), x8));
      assert.equal(ex.tz_narrow_mul_shift_i8ux16(value, count), pair(lshr(8, sq8, count), sq8));
      assert.equal(ex.tz_narrow_mul_shift_i8ux32(value, count), pair(lshr(8, sq8, count), sq8));
      assert.equal(ex.tz_narrow_scalar_and_splat(value, count), pair(lshr(8, x8, count), lshr(8, x8, count)));
      assert.equal(ex.tz_narrow_shl_i8ux16(value, count), pair(shl(8, x8, count), x8));
      assert.equal(ex.tz_narrow_ashr_i8x16(value, count), pair(ashr(8, value, count), s(8, value)));
      assert.equal(ex.tz_narrow_loop_i8u(value, count), sum64((i) => lshr(8, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_ushr_i8(value, count), sum64((i) => s(8, lshr(8, value + i, count + i))));
      assert.equal(ex.tz_narrow_loop_via_i32u(value, count), sum64((i) => lshr(8, value + i, (count + i) & 7n)));
      assert.equal(ex.tz_narrow_loop_nonneg_ashr(value, count), sum64((i) => s(8, value + i) >= 0n ? ashr(8, value + i, count + i) : 0n));
      assert.equal(ex.tz_narrow_loop_div_pow2(value, count), sum64((i) => u(8, value + i) / (1n << m(8, count + i))));
      assert.equal(ex.tz_narrow_loop_rotr_i8u(value, count), sum64((i) => rotr(8, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_rotl_i8u(value, count), sum64((i) => rotl(8, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_ashr_i8(value, count), sum64((i) => ashr(8, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_shl_i8u(value, count), sum64((i) => shl(8, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_uniform_i8u(value, count), sum64((i) => lshr(8, value + i, count)));
    }
    assert.equal(ex.tz_narrow_mask_shr(value), 0xfffdn);
  }
  assert.equal(ex.tz_narrow_mul_shift_i8ux16(20n, 2n), 36144n);
  assert.equal(ex.tz_narrow_mul_shift_i8ux32(20n, 2n), 36144n);
  for (const value of [-4096n, 496n]) {
    for (const count of [0n, 4n, 8n, 12n, -5n]) {
      const x16 = u(16, value);
      assert.equal(ex.tz_narrow_shift_i16ux8(value, count), pair(lshr(16, x16, count), x16));
      assert.equal(ex.tz_narrow_shift_i16ux16(value, count), pair(lshr(16, x16, count), x16));
      assert.equal(ex.tz_narrow_ushr_i16x8(value, count), pair(lshr(16, x16, count), x16));
      assert.equal(ex.tz_narrow_loop_i16u(value, count), sum64((i) => lshr(16, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_rotr_i16u(value, count), sum64((i) => rotr(16, value + i, count + i)));
      assert.equal(ex.tz_narrow_loop_rotl_i16u(value, count), sum64((i) => rotl(16, value + i, count + i)));
    }
  }
  assert.equal(ex.tz_narrow_mul_shift_i16ux8(300n, 2n), pair(lshr(16, u(16, 300n * 300n), 2n), u(16, 300n * 300n)));
  assert.equal(ex.tz_narrow_lshr_i32ux4(-268435456n, 28n), 4026546840n);
  assert.equal(ex.tz_narrow_loop_i32u(-268435456n, 28n), 16106127429n);
  const allLanes = (b, lanes, stride, value, count) => {
    let acc = 0n;
    for (let k = 0n; k < BigInt(lanes); k++) {
      const x = u(b, value + k * stride);
      const lane = lshr(b, u(b, x * x), count + k);
      acc = BigInt.asIntN(64, BigInt.asIntN(64, acc * 131n) + lane);
    }
    return acc;
  };
  for (const [value, count] of [[240n, 0n], [-16n, 4n], [496n, -5n]]) {
    assert.equal(ex.tz_narrow_all_lanes_i8ux16(value, count), allLanes(8, 16, 19n, value, count));
    assert.equal(ex.tz_narrow_all_lanes_i8ux32(value, count), allLanes(8, 32, 19n, value, count));
    assert.equal(ex.tz_narrow_all_lanes_ushr_i8x16(value, count), allLanes(8, 16, 19n, value, count));
  }
  for (const [value, count] of [[-4096n, 0n], [300n, 4n], [496n, -5n]]) {
    assert.equal(ex.tz_narrow_all_lanes_i16ux8(value, count), allLanes(16, 8, 257n, value, count));
    assert.equal(ex.tz_narrow_all_lanes_i16ux16(value, count), allLanes(16, 16, 257n, value, count));
    assert.equal(ex.tz_narrow_all_lanes_ushr_i16x8(value, count), allLanes(16, 8, 257n, value, count));
  }
}
function isConstantSplatOperand(operand) {
  const op = operand.trim();
  if (op === "zeroinitializer" || op === "poison" || op === "undef" || /^splat \([^)]+\)$/.test(op)) return true;
  if (op.startsWith("<") && op.endsWith(">")) {
    const items = op.slice(1, -1).split(",").map((s) => s.trim());
    const vals = items.map((item) => item.split(/\s+/).at(-1));
    return vals.length > 0 && vals.every((v) => /^-?\d+$/.test(v) && v === vals[0]);
  }
  return false;
}
function countNarrowShiftLines(ir) {
  let count = 0;
  for (const line of ir.split(/\r?\n/)) {
    const t = line.trim();
    const lshr = t.match(/^%\S+ = lshr (?:exact )?<(?:[2-9]|[1-9]\d+) x i(?:8|16)> (.*)$/);
    if (lshr) {
      const args = lshr[1].split(", !")[0].split(",");
      if (args.length >= 2 && !isConstantSplatOperand(args[args.length - 1])) count++;
    } else if (/^%\S+ = (?:(?:tail|musttail|notail) )?call (?:(?:noundef|nonnull) )?<(?:[2-9]|[1-9]\d+) x i(?:8|16)> @llvm\.fsh[lr]\.v/.test(t)) {
      count++;
    }
  }
  return count;
}
function makeShiftFreeProject(dir, bias) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "Tsuzuri.toml"), '[package]\nname = "shiftfree"\nversion = "0.1.0"\n');
  writeFileSync(join(dir, "Helper.tz"), `export def combine :: i64 -> i64\nfn combine x = x * 3 + ${bias}\n`);
  writeFileSync(join(dir, "Main.tz"), `export def run :: i64 -> i64\nfn run n =\n    let xs = Array.init 64 (\\i -> (i as i32) + (n as i32))\n    let mut s = 0i32\n    for x in xs do s = s + x\n    Helper.combine (s as i64)\n`);
}
function makeThinLtoShiftProject(dir, factor) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "Tsuzuri.toml"), '[package]\nname = "shiftthin"\nversion = "0.1.0"\n');
  writeFileSync(join(dir, "Shift.tz"), `export def total :: i64 -> i64 -> i64\nfn total value count =\n    let xs = Array.init 64 (\\i -> ((value + i) as ubyte) >>> ((count + i) as ubyte))\n    let mut s = 0\n    for x in xs do s = s + (x as i64)\n    s * ${factor}\n`);
  writeFileSync(join(dir, "Main.tz"), `export def run :: i64 -> i64 -> i64\nfn run value count = Shift.total value count\n`);
}
function writeShellWrapper(path, body) {
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}
try {
  execute(objdump, ["--version"]);
  for (const optimization of ["-O0", "-O3"]) {
    const artifacts = [];
    for (const simd of [false, true]) {
      const path = join(root, `${optimization}-${simd}.wasm`);
      const options = simd ? ["--wasm-feature", "simd128"] : [];
      execute(compiler, ["build", "tests/fixtures/wasm_simd", "--target", "wasm32", optimization, ...options, "-o", path]);
      const bytes = readFileSync(path);
      assert.ok(WebAssembly.validate(bytes));
      const module = new WebAssembly.Module(bytes);
      assert.deepEqual(WebAssembly.Module.imports(module), []);
      const disassembly = execute(objdump, ["-d", path]);
      if (!simd) assert.doesNotMatch(disassembly, vectorInstruction);
      const instance = new WebAssembly.Instance(module);
      for (const count of [0n, 1n, 3n, 4n, 17n, 1024n, 10000n]) for (const seed of [0, -1, 2147483647, -2147483648]) {
        let expected = 0n;
        for (let index = 0n; index < count; index++) expected += BigInt.asIntN(32, (index + BigInt(seed)) * 3n + 7n);
        assert.equal(instance.exports.tz_transform(count, seed), expected);
      }
      for (const bias of [0n, 5n, 15n]) {
        const table = Array.from({ length: 16 }, (_, k) => ((k * 13 + 19 + Number(bias & 15n)) % 251) + 1);
        const indices = [0, 1, 14, 15, 16, 17, 31, 64, 111, 112, 127, 128, 129, 200, 254, 255];
        const swz = indices.map((idx) => (idx < 16 ? table[idx] : 0));
        const satHi = swz.map((v) => Math.min(255, v + 200));
        const satLo = swz.map((v) => Math.max(0, v - 100));
        const lo = Math.min(...swz.map((_, i) => Math.min(satHi[i], satLo[i])));
        const hi = Math.max(...swz.map((_, i) => Math.max(satHi[i], satLo[i])));
        let expected = BigInt(lo) * 1000n + BigInt(hi);
        for (const v of swz) expected = BigInt.asIntN(64, expected * 33n + BigInt(v));
        assert.equal(instance.exports.tz_swizzle_and_sat(bias), expected);
      }
      if (simd && optimization === "-O3") {
        assert.match(disassembly, /\bi8x16\.swizzle\b/);
        assert.match(disassembly, /\bi8x16\.shuffle\b/);
        assert.match(disassembly, /\bi8x16\.(?:add_sat_u|sub_sat_u)\b/);
      }
      for (const seed of [0n, 7n, 15n]) {
        const s = Number(seed & 15n);
        const raw = Array.from({ length: 32 }, (_, i) => ((i * 9 + 17 + s) % 251) + 1);
        const out16 = raw.slice(15, 31);
        const idxArr = Array.from({ length: 32 }, (_, i) =>
          i < 16 ? (i % 3 === 0 ? 16 + i * 7 : i) : (i % 3 === 1 ? 120 + i : 31 - i)
        );
        const out32 = idxArr.map((idx, lane) => (idx < 16 ? raw[Math.floor(lane / 16) * 16 + idx] : 0));
        let expected = 0n;
        for (const v of out16) expected = BigInt.asIntN(64, expected * 31n + BigInt(v));
        for (const v of out32) expected = BigInt.asIntN(64, expected * 37n + BigInt(v));
        assert.equal(instance.exports.tz_alignr_and_swizzle32(seed), expected);
      }
      artifacts.push(bytes);
      console.log(`wasm SIMD: ${optimization} enabled=${simd}, vector instructions=${vectorInstruction.test(disassembly)}`);
    }
    if (optimization === "-O3") assert.notDeepEqual(artifacts[0], artifacts[1]);
  }

  // GD84 (D-77): simd128 -O1/-O2/-Os/-Oz and -O3 --lto thin on tests/fixtures/simd.
  const simdModes = [["-O1"], ["-O2"], ["-Os"], ["-Oz"], ["-O3", "--lto", "thin"]];
  for (const args of simdModes) {
    const out = join(root, `gd84-${args.join("_")}.wasm`);
    execute(compiler, ["build", "tests/fixtures/simd", "--target", "wasm32", "--wasm-feature", "simd128", ...args, "-o", out]);
    const bytes = readFileSync(out);
    assert.ok(WebAssembly.validate(bytes));
    checkNarrowExports(new WebAssembly.Instance(new WebAssembly.Module(bytes)));
    console.log(`GD84 simd: ${args.join(" ")} ok`);
  }

  // GD84: shift-free fixture object is byte-identical to compiling its LLVM IR directly with Clang.
  const clang = process.env.TSUZURI_CLANG ?? "clang";
  const sfDir = join(root, "shiftfree-obj");
  makeShiftFreeProject(sfDir, 7);
  const sfLl = join(root, "shiftfree.ll");
  const sfObj = join(root, "shiftfree.o");
  const sfRefObj = join(root, "shiftfree-ref.o");
  execute(compiler, ["build", sfDir, "--target", "wasm32", "-O3", "--wasm-feature", "simd128", "--emit", "llvm", "-o", sfLl]);
  execute(compiler, ["build", sfDir, "--target", "wasm32", "-O3", "--wasm-feature", "simd128", "--emit", "object", "-o", sfObj]);
  execute(clang, ["-x", "ir", "-Wno-override-module", "-Wno-pass-failed", "-O3", "--target=wasm32-unknown-unknown", "-msimd128", "-mbulk-memory", "-mno-tail-call", "-c", sfLl, "-o", sfRefObj]);
  assert.deepEqual(readFileSync(sfObj), readFileSync(sfRefObj), "shift-free object must be byte-identical");
  console.log("GD84 shift-free object: byte-identical");

  // GD84 ThinLTO checks (explicit --lto thin works on both LLD 21 and LLD 23).
  const realWld = process.env.TSUZURI_WASM_LD ?? "wasm-ld";
  const thinCache = join(root, "thin-cache");
  const thinEnv = { ...process.env, TSUZURI_CACHE_DIR: thinCache };
  const thinDir = join(root, "thin-shift");
  makeThinLtoShiftProject(thinDir, 1);
  for (const label of ["cold", "warm"]) {
    const out = join(root, `thin-${label}.wasm`);
    execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", out], thinEnv);
    const inst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(out)));
    assert.equal(inst.exports.tz_run(240n, 4n), 1256n, label);
    assert.equal(inst.exports.tz_run(-16n, 4n), 1256n, label);
  }
  makeThinLtoShiftProject(thinDir, 2);
  const editedOut = join(root, "thin-edited.wasm");
  execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", editedOut], thinEnv);
  const editedInst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(editedOut)));
  assert.equal(editedInst.exports.tz_run(-16n, 4n), 2512n, "edited");
  console.log("GD84 ThinLTO cache cold/warm/edit: ok");

  // 3 concurrent builds sharing one cache.
  const concCache = join(root, "conc-cache");
  await Promise.all([1, 2, 3].map(async (k) => {
    const dir = join(root, `conc-${k}`);
    makeThinLtoShiftProject(dir, k);
    const out = join(root, `conc-${k}.wasm`);
    await runAsync(compiler, ["build", dir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", out], { ...process.env, TSUZURI_CACHE_DIR: concCache });
    const inst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(out)));
    assert.equal(inst.exports.tz_run(-16n, 4n), 1256n * BigInt(k), `concurrent-${k}`);
  }));
  console.log("GD84 ThinLTO 3 concurrent builds: ok");

  // Stale `.narrow-shift.checking` marker clears old `llvmcache-*` entries.
  const markerCache = join(root, "marker-cache");
  execute(compiler, ["build", sfDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", join(root, "marker-init.wasm")], { ...process.env, TSUZURI_CACHE_DIR: markerCache });
  const markerDir = join(markerCache, "thinlto", "simd128");
  mkdirSync(markerDir, { recursive: true });
  writeFileSync(join(markerDir, "llvmcache-stale"), "stale");
  writeFileSync(join(markerDir, ".narrow-shift.checking"), "");
  const markerOut = join(root, "marker.wasm");
  execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", markerOut], { ...process.env, TSUZURI_CACHE_DIR: markerCache });
  assert.equal(existsSync(join(markerDir, "llvmcache-stale")), false, "stale cache entry must be cleared");
  assert.equal(existsSync(join(markerDir, ".narrow-shift.checking")), false, "marker must be cleared");
  assert.equal(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(markerOut))).exports.tz_run(-16n, 4n), 2512n);
  console.log("GD84 ThinLTO stale marker cleanup: ok");

  // Shell-wrapper checks use `.sh` scripts that Windows `CreateProcess` cannot invoke directly.
  if (process.platform !== "win32") {
    // Shift-free ThinLTO build invokes wasm-ld once and matches output without dump flags byte-for-byte.
    const countFile = join(root, "wld-count.txt");
    const sawDumpFile = join(root, "wld-saw-dump.txt");
    const refWasm = join(root, "wld-ref.wasm");
    const countWrapper = join(root, "wld-count.sh");
    writeShellWrapper(countWrapper, `
if [ "$#" -eq 1 ] && [ "$1" = "--version" ]; then
  exec "${realWld}" "$@"
fi
echo x >> "${countFile}"
case "$*" in *--mllvm=-ir-dump-directory=*) echo yes > "${sawDumpFile}" ;; esac
args_file="${root}/wld-args.$$"
printf '%s\\n' "$@" > "$args_file"
"${realWld}" "$@"
rc=$?
if [ $rc -eq 0 ]; then
  node -e '
    const fs = require("node:fs");
    const { execFileSync } = require("node:child_process");
    const args = fs.readFileSync(process.argv[1], "utf8").split("\\n").slice(0, -1);
    const cleaned = args.filter((a) => !a.startsWith("--mllvm=-ir-dump-directory=") && a !== "--mllvm=-print-after=constmerge" && a !== "--mllvm=-print-module-scope" && !a.startsWith("--thinlto-cache-dir=") && !a.startsWith("--thinlto-cache-policy="));
    const idx = cleaned.indexOf("-o");
    if (idx >= 0) cleaned[idx + 1] = process.argv[2];
    execFileSync(process.argv[3], cleaned, { stdio: "inherit" });
  ' "$args_file" "${refWasm}" "${realWld}"
fi
rm -f "$args_file"
exit $rc
`);
    const sfThinOut = join(root, "shiftfree-thin.wasm");
    const sfThinCache = join(root, "shiftfree-thin-cache");
    execute(compiler, ["build", sfDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", sfThinOut], { ...process.env, TSUZURI_WASM_LD: countWrapper, TSUZURI_CACHE_DIR: sfThinCache });
    assert.equal(readFileSync(countFile, "utf8").trim().split("\n").length, 1, "shift-free ThinLTO must run wasm-ld once");
    assert.equal(existsSync(sawDumpFile), true, "shift-free ThinLTO must exercise ThinLTO IR dump flags");
    assert.deepEqual(readFileSync(sfThinOut), readFileSync(refWasm), "shift-free ThinLTO output must be byte-identical");
    console.log("GD84 shift-free ThinLTO: 1 wasm-ld call, byte-identical");

    // Wrapper rejecting `-ir-dump-directory` falls back cleanly to single-module build.
    const rejectWrapper = join(root, "wld-reject.sh");
    writeShellWrapper(rejectWrapper, `
for a in "$@"; do
  case "$a" in
    *ir-dump-directory*) echo "wasm-ld: error: unknown argument: -ir-dump-directory" >&2; exit 1 ;;
  esac
done
exec "${realWld}" "$@"
`);
    const rejectOut = join(root, "thin-reject.wasm");
    execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", rejectOut], { ...process.env, TSUZURI_WASM_LD: rejectWrapper, TSUZURI_CACHE_DIR: join(root, "reject-cache") });
    assert.equal(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(rejectOut))).exports.tz_run(-16n, 4n), 2512n);
    console.log("GD84 ThinLTO rejected-flag fallback: ok");

    // Missing dump + cache-count mismatch falls back to the checked single-module rewrite instead
    // of re-running wasm-ld without dump flags and keeping the miscompilation.
    const mismatchCache = join(root, "mismatch-cache");
    const mismatchWrapper = join(root, "wld-mismatch.sh");
    writeShellWrapper(mismatchWrapper, `
if [ "$#" -eq 1 ] && [ "$1" = "--version" ]; then
  exec "${realWld}" "$@"
fi
mkdir -p "${mismatchCache}/thinlto/simd128"
echo unverified > "${mismatchCache}/thinlto/simd128/llvmcache-missing-dump"
args_file="${root}/wld-mismatch-args.$$"
printf '%s\\n' "$@" > "$args_file"
node -e '
  const fs = require("node:fs");
  const { execFileSync } = require("node:child_process");
  const args = fs.readFileSync(process.argv[1], "utf8").split("\\n").slice(0, -1);
  const cleaned = args.filter((a) => !a.startsWith("--mllvm=-ir-dump-directory=") && a !== "--mllvm=-print-after=constmerge" && a !== "--mllvm=-print-module-scope");
  execFileSync(process.argv[2], cleaned, { stdio: "inherit" });
' "$args_file" "${realWld}"
rc=$?
rm -f "$args_file"
exit $rc
`);
    const mismatchOut = join(root, "thin-mismatch.wasm");
    execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "-o", mismatchOut], { ...process.env, TSUZURI_WASM_LD: mismatchWrapper, TSUZURI_CACHE_DIR: mismatchCache });
    assert.equal(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(mismatchOut))).exports.tz_run(-16n, 4n), 2512n);
    console.log("GD84 ThinLTO missing-dump mismatch fallback: ok");

    // Same missing-dump check applies when caching is disabled (`--no-cache`).
    const mismatchNoCacheOut = join(root, "thin-mismatch-nocache.wasm");
    execute(compiler, ["build", thinDir, "--target", "wasm32", "-O3", "--lto", "thin", "--wasm-feature", "simd128", "--no-cache", "-o", mismatchNoCacheOut], { ...process.env, TSUZURI_WASM_LD: mismatchWrapper, TSUZURI_CACHE_DIR: mismatchCache });
    assert.equal(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(mismatchNoCacheOut))).exports.tz_run(-16n, 4n), 2512n);
    console.log("GD84 ThinLTO missing-dump --no-cache fallback: ok");
  }

  // Dump-position check: compare `constmerge` dump count with `--save-temps` `*.5.precodegen.bc` count.
  const dumpDir = join(root, "pos-dump");
  const tempsDir = join(root, "pos-temps");
  mkdirSync(dumpDir, { recursive: true });
  mkdirSync(tempsDir, { recursive: true });
  const posBc = join(tempsDir, "pos.bc");
  const posWasm = join(tempsDir, "pos.wasm");
  const posDumpWasm = join(tempsDir, "pos-dump.wasm");
  execute(compiler, ["build", "tests/fixtures/simd", "--target", "wasm32", "-O3", "--wasm-feature", "simd128", "--emit", "bitcode", "-o", posBc]);
  execute(realWld, ["--no-entry", "--export-all", "--lto-O3", "--mllvm=-ir-dump-directory=" + dumpDir, "--mllvm=-print-after=constmerge", "--mllvm=-print-module-scope", posBc, "-o", posDumpWasm]);
  const dumpFiles = readdirSync(dumpDir).filter((f) => f.endsWith(".ll"));
  assert.ok(dumpFiles.length >= 1, "expected constmerge dump");
  const dumpCount = dumpFiles.reduce((acc, f) => acc + countNarrowShiftLines(readFileSync(join(dumpDir, f), "utf8")), 0);
  execute(realWld, ["--no-entry", "--export-all", "--lto-O3", "--save-temps", posBc, "-o", posWasm]);
  const preBc = join(tempsDir, "pos.bc.5.precodegen.bc");
  const preLl = join(tempsDir, "pos.pre.ll");
  const disAttempt = spawnSync(clang, ["-x", "ir", "-Wno-override-module", "--target=wasm32-unknown-unknown", "-msimd128", "-mbulk-memory", "-mno-tail-call", "-O0", "-Xclang", "-disable-llvm-passes", "-S", "-emit-llvm", preBc, "-o", preLl], { encoding: "utf8" });
  if (disAttempt.status === 0) {
    const bcCount = countNarrowShiftLines(readFileSync(preLl, "utf8"));
    assert.equal(dumpCount, bcCount, `constmerge dump count (${dumpCount}) must match *.5.precodegen.bc (${bcCount})`);
    assert.ok(bcCount > 0, "expected Path 2 fixture to produce narrow-lane shift/rotate lines");
    console.log(`GD84 dump-position check: constmerge=${dumpCount} == precodegen=${bcCount}`);
  } else {
    assert.match(disAttempt.stderr, /Unknown attribute kind|Invalid record|bitcode/i, disAttempt.stderr);
    console.log(`GD84 dump-position check: skipped bc compare (clang cannot read wasm-ld bc: ${disAttempt.stderr.trim().split("\n")[0]})`);
  }
} finally { rmSync(root, { recursive: true, force: true }); }
