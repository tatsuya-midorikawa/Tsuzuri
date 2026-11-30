import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const bin = resolve(
  process.argv[2] ??
    join(root, process.platform === "win32" ? "target/debug/tsuzuri.exe" : "target/debug/tsuzuri"),
);

function run(cmd, args, opts = {}) {
  return spawnSync(cmd, args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024, ...opts });
}

function gcdBig(a, b) {
  a = a < 0n ? -a : a;
  b = b < 0n ? -b : b;
  while (b !== 0n) {
    const t = a % b;
    a = b;
    b = t;
  }
  return a;
}

function reduceBig(num, den, bits = 64n) {
  if (den === 0n) return { divZero: true };
  if (num === 0n) return { num: 0n, den: 1n, overflow: false };
  const neg = (num < 0n) !== (den < 0n);
  let mn = num < 0n ? -num : num;
  let md = den < 0n ? -den : den;
  const g = gcdBig(mn, md);
  mn /= g;
  md /= g;
  const maxMag = (1n << (bits - 1n)) - 1n;
  if (mn > maxMag || md > maxMag) return { num: 0n, den: 1n, overflow: true };
  return { num: neg ? -mn : mn, den: md, overflow: false };
}

function ratOpRef(na, da, nb, db, op, bits = 64n) {
  if ((op === "div" || op === "rem") && nb === 0n) return { divZero: true };
  switch (op) {
    case "add":
      return reduceBig(na * db + nb * da, da * db, bits);
    case "sub":
      return reduceBig(na * db - nb * da, da * db, bits);
    case "mul":
      return reduceBig(na * nb, da * db, bits);
    case "div":
      return reduceBig(na * db, da * nb, bits);
    case "rem": {
      const q = (na * db) / (da * nb);
      return reduceBig(na * db - q * nb * da, da * db, bits);
    }
  }
}

const dir = mkdtempSync(join(tmpdir(), "tsuzuri-rational-"));
try {
  // 1. Zero-allocation verification (`--allocator counting`) on pure rational arithmetic
  const zeroAllocDir = join(dir, "zero-alloc");
  mkdirSync(zeroAllocDir);
  writeFileSync(
    join(zeroAllocDir, "Main.tz"),
    [
      "def main :: unit -> i32 = \\() ->",
      "    let before = Alloc.snapshot ()",
      "    let mut s = 0r64",
      "    for k = 1 to 20 do",
      "        s += 1r64 / (k as r64)",
      "    let exact = ((1r64 / 3r64 + 1r64 / 7r64) * 21r64 == 10r64) && (0.1r128 + 0.2r128 == 0.3r128)",
      "    let used = Alloc.since before",
      "    if exact && s > 3r64 && used.allocs == 0 && used.bytes == 0 then 0i32 else 1i32",
      "",
    ].join("\n"),
  );
  for (const opt of ["-O0", "-O3"]) {
    const res = run(bin, ["run", zeroAllocDir, "--no-cache", opt, "--allocator", "counting"]);
    assert.equal(res.status, 0, `zero-alloc ${opt}:\n${res.stderr}`);
  }

  // 2. Full fixture suite at -O0 and -O3 (both UTF-16 and compact strings)
  const fixture = join(root, "tests/fixtures/rational/Main.tz");
  for (const opt of ["-O0", "-O3"]) {
    for (const strings of ["utf16", "compact"]) {
      const res = run(bin, ["run", fixture, "--no-cache", opt], {
        env: { ...process.env, TSUZURI_STRINGS: strings },
      });
      assert.equal(res.status, 0, `fixture ${opt} (${strings}):\n${res.stdout}\n${res.stderr}`);
    }
  }

  // 3. Outside-@checked rational overflow and division-by-zero traps report exact trap kinds
  const trapOvfDir = join(dir, "trap-ovf");
  mkdirSync(trapOvfDir);
  writeFileSync(join(trapOvfDir, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let m = 9223372036854775807r64\n    let x = m + 1r64\n    if x > 0r64 then 0i32 else 1i32\n");
  const ovfRun = run(bin, ["run", trapOvfDir, "--no-cache", "-O3"]);
  assert.notEqual(ovfRun.status, 0);
  assert.match(ovfRun.stderr, /trap: rational overflow at /);

  const trapZeroDir = join(dir, "trap-zero");
  mkdirSync(trapZeroDir);
  writeFileSync(join(trapZeroDir, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let x = 1r64 / 0r64\n    if x > 0r64 then 0i32 else 1i32\n");
  const zeroRun = run(bin, ["run", trapZeroDir, "--no-cache", "-O3"]);
  assert.notEqual(zeroRun.status, 0);
  assert.match(zeroRun.stderr, /trap: integer division by zero at /);

  // 4. Differential BigInt oracle across standalone WASM (0 imports!) & native at -O0 and -O3
  const oracleDir = join(dir, "oracle");
  mkdirSync(oracleDir);
  const oracleSrc = join(oracleDir, "Main.tz");
  writeFileSync(
    oracleSrc,
    [
      "export def op64_num :: i64 -> i64 -> i64 -> i64 -> i32 -> i64",
      "fn op64_num na da nb db op =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    let r = match op with",
      "        | 0i32 -> Rational.checked_add a b",
      "        | 1i32 -> Rational.checked_sub a b",
      "        | 2i32 -> Rational.checked_mul a b",
      "        | 3i32 -> Rational.checked_div a b",
      "        | _ -> (match (try @checked (a % b) with | e is Exception.OverflowException -> e) with | Ok v -> Some v | Error _ -> None)",
      "    match r with | Some v -> Rational.num v | None -> -999999999999999999i64",
      "",
      "export def op64_den :: i64 -> i64 -> i64 -> i64 -> i32 -> i64",
      "fn op64_den na da nb db op =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    let r = match op with",
      "        | 0i32 -> Rational.checked_add a b",
      "        | 1i32 -> Rational.checked_sub a b",
      "        | 2i32 -> Rational.checked_mul a b",
      "        | 3i32 -> Rational.checked_div a b",
      "        | _ -> (match (try @checked (a % b) with | e is Exception.OverflowException -> e) with | Ok v -> Some v | Error _ -> None)",
      "    match r with | Some v -> Rational.den v | None -> 0i64",
      "",
      "export def cmp64 :: i64 -> i64 -> i64 -> i64 -> i32",
      "fn cmp64 na da nb db =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    if a < b then -1i32 elif a > b then 1i32 else 0i32",
      "",
    ].join("\n"),
  );

  const fractions = [
    [0n, 1n],
    [1n, 1n],
    [-1n, 1n],
    [1n, 3n],
    [-2n, 3n],
    [1n, 7n],
    [22n, 7n],
    [-355n, 113n],
    [1n, 97n],
    [6n, 9n], // unreduced input -> canonicalized by Rational.make
    [1000000007n, 3037000493n],
    [-5n, 2n * 3037000493n],
    [7n, 3n * 3037000493n],
    [(1n << 63n) - 1n, 1n],
    [-((1n << 63n) - 1n), 1n],
    [1n, (1n << 63n) - 1n],
  ];

  const nativeOracleDir = join(dir, "oracle-native");
  mkdirSync(nativeOracleDir);
  const fracPairsLiteral = fractions
    .map(([n, d]) => `(${n}i64, ${d}i64)`)
    .join(", ");
  writeFileSync(
    join(nativeOracleDir, "Main.tz"),
    [
      "def op64 :: i64 -> i64 -> i64 -> i64 -> i32 -> (i64 * i64)",
      "fn op64 na da nb db op =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    let r = match op with",
      "        | 0i32 -> Rational.checked_add a b",
      "        | 1i32 -> Rational.checked_sub a b",
      "        | 2i32 -> Rational.checked_mul a b",
      "        | 3i32 -> Rational.checked_div a b",
      "        | _ -> (match (try @checked (a % b) with | e is Exception.OverflowException -> e) with | Ok v -> Some v | Error _ -> None)",
      "    match r with | Some v -> (Rational.num v, Rational.den v) | None -> (-999999999999999999i64, 0i64)",
      "",
      "def cmp64 :: i64 -> i64 -> i64 -> i64 -> i32",
      "fn cmp64 na da nb db =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    if a < b then -1i32 elif a > b then 1i32 else 0i32",
      "",
      "def main :: unit -> i32 = \\() ->",
      `    let fs = [${fracPairsLiteral}]`,
      "    for i in 0 ..< fs.length do",
      "        let (na, da) = fs[i]",
      "        for j in 0 ..< fs.length do",
      "            let (nb, db) = fs[j]",
      "            let c = cmp64 na da nb db",
      "            let (n0, d0) = op64 na da nb db 0i32",
      "            let (n1, d1) = op64 na da nb db 1i32",
      "            let (n2, d2) = op64 na da nb db 2i32",
      "            let (n3, d3) = op64 na da nb db 3i32",
      "            let (n4, d4) = if nb == 0i64 then (0i64, 0i64) else op64 na da nb db 4i32",
      "            do! IO.writeln $\"{c} {n0}:{d0} {n1}:{d1} {n2}:{d2} {n3}:{d3} {n4}:{d4}\"",
      "    0i32",
      "",
    ].join("\n"),
  );

  for (const opt of [0, 3]) {
    const wasmPath = join(dir, `rat-oracle-O${opt}.wasm`);
    const b = run(bin, ["build", oracleSrc, "--no-cache", "--target", "wasm32", `-O${opt}`, "-o", wasmPath]);
    assert.equal(b.status, 0, b.stderr);
    const mod = new WebAssembly.Module(readFileSync(wasmPath));
    assert.equal(WebAssembly.Module.imports(mod).length, 0, "standalone rational WASM must have 0 imports");
    const { tz_op64_num, tz_op64_den, tz_cmp64 } = new WebAssembly.Instance(mod).exports;

    const nativeRun = run(bin, ["run", nativeOracleDir, "--no-cache", `-O${opt}`]);
    assert.equal(nativeRun.status, 0, nativeRun.stderr);
    const nativeLines = nativeRun.stdout.trim().split(/\r?\n/);
    assert.equal(nativeLines.length, fractions.length * fractions.length);

    let row = 0;
    for (const [na, da] of fractions) {
      const ca = reduceBig(na, da, 64n);
      for (const [nb, db] of fractions) {
        const cb = reduceBig(nb, db, 64n);
        const expectedCmp = ca.num * cb.den < cb.num * ca.den ? -1 : ca.num * cb.den > cb.num * ca.den ? 1 : 0;
        assert.equal(tz_cmp64(na, da, nb, db), expectedCmp, `wasm O${opt} cmp(${na}/${da}, ${nb}/${db})`);

        const cols = nativeLines[row++].split(" ");
        assert.equal(Number(cols[0]), expectedCmp, `native O${opt} cmp(${na}/${da}, ${nb}/${db})`);

        for (const [opIdx, opName] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"], [4, "rem"]]) {
          const [natNStr, natDStr] = cols[1 + opIdx].split(":");
          const natN = BigInt(natNStr);
          const natD = BigInt(natDStr);
          if (opIdx === 4 && nb === 0n) {
            assert.equal(natD, 0n);
            continue; // `% 0` traps even inside @checked
          }
          const ref = ratOpRef(ca.num, ca.den, cb.num, cb.den, opName, 64n);
          const gotN = tz_op64_num(na, da, nb, db, opIdx);
          const gotD = tz_op64_den(na, da, nb, db, opIdx);
          if (ref.divZero || ref.overflow) {
            assert.equal(gotD, 0n, `wasm O${opt} ${opName}(${na}/${da}, ${nb}/${db}) expected None, got ${gotN}/${gotD}`);
            assert.equal(natD, 0n, `native O${opt} ${opName}(${na}/${da}, ${nb}/${db}) expected None, got ${natN}/${natD}`);
          } else {
            assert.equal(gotN, ref.num, `wasm O${opt} ${opName}(${na}/${da}, ${nb}/${db}) num`);
            assert.equal(gotD, ref.den, `wasm O${opt} ${opName}(${na}/${da}, ${nb}/${db}) den`);
            assert.equal(natN, ref.num, `native O${opt} ${opName}(${na}/${da}, ${nb}/${db}) num`);
            assert.equal(natD, ref.den, `native O${opt} ${opName}(${na}/${da}, ${nb}/${db}) den`);
          }
        }
      }
    }
  }
  console.log(`rational: zero-alloc, fixture (utf16 + compact), traps, and ${fractions.length * fractions.length * 5} BigInt oracle vectors passed on native and wasm32 at -O0 and -O3`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
