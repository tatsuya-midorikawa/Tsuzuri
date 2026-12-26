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

const hasMemory64 = WebAssembly.validate(
  new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 5, 3, 1, 4, 0]),
);
if (!hasMemory64 && process.env.CI) {
  assert.fail("tests/rational.mjs needs memory64 (Node.js 24 or newer) in CI");
}

function splitI128(v) {
  const u = BigInt.asUintN(128, v);
  return [BigInt.asIntN(64, u & ((1n << 64n) - 1n)), BigInt.asIntN(64, u >> 64n)];
}

function joinI128(lo, hi) {
  return BigInt.asIntN(128, (BigInt.asUintN(64, hi) << 64n) | BigInt.asUintN(64, lo));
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

  // 2. Full fixture suite at -O0 and -O3
  const fixture = join(root, "tests/fixtures/rational/Main.tz");
  for (const opt of ["-O0", "-O3"]) {
    const res = run(bin, ["run", fixture, "--no-cache", opt]);
    assert.equal(res.status, 0, `fixture ${opt}:\n${res.stdout}\n${res.stderr}`);
  }

  // 3. Outside-@checked rational overflow and division-by-zero traps report exact trap kinds & locations (`--trap-info`)
  const trapOvfDir = join(dir, "trap-ovf");
  mkdirSync(trapOvfDir);
  writeFileSync(join(trapOvfDir, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let m = 9223372036854775807r64\n    let x = m + 1r64\n    if x > 0r64 then 0i32 else 1i32\n");
  for (const extra of [[], ["--trap-info"]]) {
    const ovfRun = run(bin, ["run", trapOvfDir, "--no-cache", "-O3", ...extra]);
    assert.notEqual(ovfRun.status, 0);
    assert.match(ovfRun.stderr, /trap: rational overflow at .*Main\.tz:3:/);
  }

  const trapZeroDir = join(dir, "trap-zero");
  mkdirSync(trapZeroDir);
  writeFileSync(join(trapZeroDir, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let x = 1r64 / 0r64\n    if x > 0r64 then 0i32 else 1i32\n");
  for (const extra of [[], ["--trap-info"]]) {
    const zeroRun = run(bin, ["run", trapZeroDir, "--no-cache", "-O3", ...extra]);
    assert.notEqual(zeroRun.status, 0);
    assert.match(zeroRun.stderr, /trap: integer division by zero at .*Main\.tz:2:/);
  }

  // 4. Differential BigInt oracle across standalone WASM (wasm32 + wasm64, 0 imports!) & native at -O0 and -O3,
  //    covering r64 boundaries, unreduced r64 chains, and r128 boundaries + unreduced chains (PR50 D5).
  const oracleDir = join(dir, "oracle");
  mkdirSync(oracleDir);
  const oracleSrc = join(oracleDir, "Main.tz");
  const oracleCommon = [
    "def apply64 :: r64 -> r64 -> i32 -> Maybe<r64>",
    "fn apply64 a b op =",
    "    match op with",
    "    | 0i32 -> Rational.checked_add a b",
    "    | 1i32 -> Rational.checked_sub a b",
    "    | 2i32 -> Rational.checked_mul a b",
    "    | 3i32 -> Rational.checked_div a b",
    "    | _ -> (match (try @checked (a % b) with | e is Exception.OverflowException -> e) with | Ok v -> Some v | Error _ -> None)",
    "",
    "def apply64_raw :: r64 -> r64 -> i32 -> r64",
    "fn apply64_raw a b op =",
    "    match op with",
    "    | 0i32 -> a + b",
    "    | 1i32 -> a - b",
    "    | 2i32 -> a * b",
    "    | _ -> a / b",
    "",
    "def mk128 :: i64 -> i64 -> i128",
    "fn mk128 lo hi = ((hi as i128) <<< 64) ||| ((lo as i64u) as i128)",
    "",
    "def lo128 :: i128 -> i64",
    "fn lo128 v = ((v as i128u) as i64u) as i64",
    "",
    "def hi128 :: i128 -> i64",
    "fn hi128 v = (((v as i128u) >>> 64) as i64u) as i64",
    "",
    "def apply128 :: r128 -> r128 -> i32 -> Maybe<r128>",
    "fn apply128 a b op =",
    "    match op with",
    "    | 0i32 -> Rational.checked_add a b",
    "    | 1i32 -> Rational.checked_sub a b",
    "    | 2i32 -> Rational.checked_mul a b",
    "    | 3i32 -> Rational.checked_div a b",
    "    | _ -> (match (try @checked (a % b) with | e is Exception.OverflowException -> e) with | Ok v -> Some v | Error _ -> None)",
    "",
    "def apply128_raw :: r128 -> r128 -> i32 -> r128",
    "fn apply128_raw a b op =",
    "    match op with",
    "    | 0i32 -> a + b",
    "    | 1i32 -> a - b",
    "    | 2i32 -> a * b",
    "    | _ -> a / b",
    "",
  ];
  writeFileSync(
    oracleSrc,
    [
      ...oracleCommon,
      "export def op64_num :: i64 -> i64 -> i64 -> i64 -> i32 -> i64",
      "fn op64_num na da nb db op =",
      "    match apply64 (Rational.make na da) (Rational.make nb db) op with",
      "    | Some v -> Rational.num v",
      "    | None -> -999999999999999999i64",
      "",
      "export def op64_den :: i64 -> i64 -> i64 -> i64 -> i32 -> i64",
      "fn op64_den na da nb db op =",
      "    match apply64 (Rational.make na da) (Rational.make nb db) op with",
      "    | Some v -> Rational.den v",
      "    | None -> 0i64",
      "",
      "export def cmp64 :: i64 -> i64 -> i64 -> i64 -> i32",
      "fn cmp64 na da nb db =",
      "    let a: r64 = Rational.make na da",
      "    let b: r64 = Rational.make nb db",
      "    if a < b then -1i32 elif a > b then 1i32 else 0i32",
      "",
      // Unreduced runtime chain: `(a op1 b) op2 c` without constant folding
      "export def unred64_num :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> i32 -> i64",
      "fn unred64_num na da nb db nc dc op1 op2 =",
      "    let u = apply64_raw (Rational.make na da) (Rational.make nb db) op1",
      "    match apply64 u (Rational.make nc dc) op2 with",
      "    | Some v -> Rational.num v",
      "    | None -> -999999999999999999i64",
      "",
      "export def unred64_den :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> i32 -> i64",
      "fn unred64_den na da nb db nc dc op1 op2 =",
      "    let u = apply64_raw (Rational.make na da) (Rational.make nb db) op1",
      "    match apply64 u (Rational.make nc dc) op2 with",
      "    | Some v -> Rational.den v",
      "    | None -> 0i64",
      "",
      "export def op128_part :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> i32 -> i64",
      "fn op128_part nalo nahi dalo dahi nblo nbhi dblo dbhi op part =",
      "    let a: r128 = Rational.make (mk128 nalo nahi) (mk128 dalo dahi)",
      "    let b: r128 = Rational.make (mk128 nblo nbhi) (mk128 dblo dbhi)",
      "    match apply128 a b op with",
      "    | Some v ->",
      "        let n = Rational.num v",
      "        let d = Rational.den v",
      "        if part == 0i32 then lo128 n elif part == 1i32 then hi128 n elif part == 2i32 then lo128 d else hi128 d",
      "    | None -> 0i64",
      "",
      "export def cmp128 :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32",
      "fn cmp128 nalo nahi dalo dahi nblo nbhi dblo dbhi =",
      "    let a: r128 = Rational.make (mk128 nalo nahi) (mk128 dalo dahi)",
      "    let b: r128 = Rational.make (mk128 nblo nbhi) (mk128 dblo dbhi)",
      "    if a < b then -1i32 elif a > b then 1i32 else 0i32",
      "",
      "export def unred128_part :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> i32 -> i32 -> i64",
      "fn unred128_part nalo nahi dalo dahi nblo nbhi dblo dbhi nclo nchi dclo dchi op1 op2 part =",
      "    let a: r128 = Rational.make (mk128 nalo nahi) (mk128 dalo dahi)",
      "    let b: r128 = Rational.make (mk128 nblo nbhi) (mk128 dblo dbhi)",
      "    let c: r128 = Rational.make (mk128 nclo nchi) (mk128 dclo dchi)",
      "    let u = apply128_raw a b op1",
      "    match apply128 u c op2 with",
      "    | Some v ->",
      "        let n = Rational.num v",
      "        let d = Rational.den v",
      "        if part == 0i32 then lo128 n elif part == 1i32 then hi128 n elif part == 2i32 then lo128 d else hi128 d",
      "    | None -> 0i64",
      "",
    ].join("\n"),
  );

  const M64 = (1n << 63n) - 1n;
  const M128 = (1n << 127n) - 1n;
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
    // PR50 boundaries: sqrt(M_64) neighbors, M_64 exact divisors, 2^31 / 2^62 / M_64 boundaries, i64::MIN sum boundary
    [1n, 3037000499n],
    [1n, 3037000500n],
    [3037000499n, 1n],
    [3037000500n, 1n],
    [1n, M64 / 7n], // 7 * (M_64 / 7) == M_64
    [1n, (1n << 31n) - 1n],
    [1n, 1n << 31n],
    [(1n << 31n) - 1n, 1n],
    [1n << 31n, 1n],
    [(1n << 62n) - 1n, 1n],
    [1n << 62n, 1n],
    [-(1n << 62n), 1n], // (-2^62) + (-2^62) == -2^63 == i64::MIN (must overflow!)
    [M64, 1n],
    [-M64, 1n],
    [1n, M64],
    [-1n, M64],
  ];

  // Runtime unreduced r64 chains: `(a op1 b) op2 c` where `a op1 b` produces unreduced large denominators in [2^31, M_64].
  const unreduced64Chains = [
    // (1/3221225466 + 1/2147483646) has unreduced d > 2^62 and gcd >= 2
    [[1n, 3221225466n], [1n, 2147483646n], [1n, 3n], 0],
    [[1n, 3221225466n], [1n, 2147483646n], [-1n, 2147483646n], 0],
    [[1n, 3221225466n], [1n, 2147483646n], [2n, 1n], 0],
    [[1n, 3221225466n], [1n, 2147483646n], [1n, 9223372036854775783n], 0],
    // (2/6 + 4/6) same-den unreduced, then mul/div/add/sub near M_64
    [[1n, 1n << 31n], [1n, (1n << 31n) - 2n], [1n << 30n, 1n], 0],
    [[(1n << 30n) - 1n, 1n << 31n], [2n, 3n], [3n, 2n], 2],
    [[1n << 30n, 3n], [1n << 30n, 2n], [1n, 1n << 30n], 2],
    [[(1n << 31n) - 1n, 7n], [3n, (1n << 30n) - 1n], [7n, 3n], 3],
    // Exact M_64 divisor unreduced product
    [[7n, 1n], [M64 / 7n, 7n], [1n, 7n], 2],
    [[-(1n << 61n), 1n], [-(1n << 61n), 1n], [-(1n << 62n), 1n], 0],
  ];

  // PR50 D5: r128 boundary oracle vectors
  const fractions128 = [
    [0n, 1n],
    [1n, 1n],
    [-1n, 1n],
    [1n, 3n],
    [-2n, 7n],
    [1n, (1n << 63n) - 1n],
    [1n, 1n << 63n],
    [1n, (1n << 63n) + 1n],
    [(1n << 63n) - 1n, 1n],
    [1n << 63n, 1n],
    [(1n << 126n) - 1n, 1n],
    [1n << 126n, 1n],
    [-(1n << 126n), 1n], // (-2^126) + (-2^126) == -2^127 == i128::MIN (must overflow!)
    [M128, 1n],
    [-M128, 1n],
    [1n, M128],
    [-1n, M128],
  ];

  const unreduced128Chains = [
    // d1 = 6*(2^61 - 1) (64 bits, even), d2 = 2^63 - 2 (63 bits, even) -> bl = 64+63 = 127 -> unreduced d > 2^126!
    [[1n, 6n * ((1n << 61n) - 1n)], [1n, (1n << 63n) - 2n], [1n, 3n], 0],
    [[1n, 6n * ((1n << 61n) - 1n)], [1n, (1n << 63n) - 2n], [2n, 1n], 0],
    [[(1n << 62n) - 1n, 1n << 63n], [2n, 3n], [3n, 2n], 2],
    [[-(1n << 125n), 1n], [-(1n << 125n), 1n], [-(1n << 126n), 1n], 0],
  ];

  const nativeOracleDir = join(dir, "oracle-native");
  mkdirSync(nativeOracleDir);
  const fracPairsLiteral = fractions.map(([n, d]) => `(${n}i64, ${d}i64)`).join(", ");
  const unred64Literal = unreduced64Chains
    .map(([[na, da], [nb, db], [nc, dc], op1]) => `(${na}i64, ${da}i64, ${nb}i64, ${db}i64, ${nc}i64, ${dc}i64, ${op1}i32)`)
    .join(", ");
  const frac128Literal = fractions128
    .map(([n, d]) => {
      const [nlo, nhi] = splitI128(n);
      const [dlo, dhi] = splitI128(d);
      return `(${nlo}i64, ${nhi}i64, ${dlo}i64, ${dhi}i64)`;
    })
    .join(", ");
  const unred128Literal = unreduced128Chains
    .map(([[na, da], [nb, db], [nc, dc], op1]) => {
      const [nalo, nahi] = splitI128(na);
      const [dalo, dahi] = splitI128(da);
      const [nblo, nbhi] = splitI128(nb);
      const [dblo, dbhi] = splitI128(db);
      const [nclo, nchi] = splitI128(nc);
      const [dclo, dchi] = splitI128(dc);
      return `(${nalo}i64, ${nahi}i64, ${dalo}i64, ${dahi}i64, ${nblo}i64, ${nbhi}i64, ${dblo}i64, ${dbhi}i64, ${nclo}i64, ${nchi}i64, ${dclo}i64, ${dchi}i64, ${op1}i32)`;
    })
    .join(", ");

  writeFileSync(
    join(nativeOracleDir, "Main.tz"),
    [
      ...oracleCommon,
      "def op64 :: i64 -> i64 -> i64 -> i64 -> i32 -> (i64 * i64)",
      "fn op64 na da nb db op =",
      "    match apply64 (Rational.make na da) (Rational.make nb db) op with",
      "    | Some v -> (Rational.num v, Rational.den v)",
      "    | None -> (-999999999999999999i64, 0i64)",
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
      "            do! IO.puts $\"{c} {n0}:{d0} {n1}:{d1} {n2}:{d2} {n3}:{d3} {n4}:{d4}\"",
      `    let u64s = [${unred64Literal}]`,
      "    for i in 0 ..< u64s.length do",
      "        let (na, da, nb, db, nc, dc, op1) = u64s[i]",
      "        let u = apply64_raw (Rational.make na da) (Rational.make nb db) op1",
      "        let c = Rational.make nc dc",
      "        for op2 in 0 ..= 3 do",
      "            let (rn, rd) = match apply64 u c (op2 as i32) with | Some v -> (Rational.num v, Rational.den v) | None -> (-999999999999999999i64, 0i64)",
      "            do! IO.puts $\"U64 {rn}:{rd}\"",
      `    let f128s = [${frac128Literal}]`,
      "    for i in 0 ..< f128s.length do",
      "        let (nalo, nahi, dalo, dahi) = f128s[i]",
      "        let a: r128 = Rational.make (mk128 nalo nahi) (mk128 dalo dahi)",
      "        for j in 0 ..< f128s.length do",
      "            let (nblo, nbhi, dblo, dbhi) = f128s[j]",
      "            let b: r128 = Rational.make (mk128 nblo nbhi) (mk128 dblo dbhi)",
      "            let c = if a < b then -1i32 elif a > b then 1i32 else 0i32",
      "            do! IO.puts $\"C128 {c}\"",
      "            for op in 0 ..= 3 do",
      "                match apply128 a b (op as i32) with",
      "                | Some v ->",
      "                    let rn = Rational.num v",
      "                    let rd = Rational.den v",
      "                    do! IO.puts $\"R128 {lo128 rn}:{hi128 rn}:{lo128 rd}:{hi128 rd}\"",
      "                | None -> do! IO.puts \"R128 NONE\"",
      `    let u128s = [${unred128Literal}]`,
      "    for i in 0 ..< u128s.length do",
      "        let (nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, nclo, nchi, dclo, dchi, op1) = u128s[i]",
      "        let a: r128 = Rational.make (mk128 nalo nahi) (mk128 dalo dahi)",
      "        let b: r128 = Rational.make (mk128 nblo nbhi) (mk128 dblo dbhi)",
      "        let c: r128 = Rational.make (mk128 nclo nchi) (mk128 dclo dchi)",
      "        let u = apply128_raw a b op1",
      "        for op2 in 0 ..= 3 do",
      "            match apply128 u c (op2 as i32) with",
      "            | Some v ->",
      "                let rn = Rational.num v",
      "                let rd = Rational.den v",
      "                do! IO.puts $\"U128 {lo128 rn}:{hi128 rn}:{lo128 rd}:{hi128 rd}\"",
      "            | None -> do! IO.puts \"U128 NONE\"",
      "    0i32",
      "",
    ].join("\n"),
  );

  const wasmTargets = hasMemory64 ? ["wasm32", "wasm64"] : ["wasm32"];
  if (!hasMemory64) {
    console.log("rational: skipping wasm64 checks (needs memory64 / Node 24: npx --yes --package=node@24 node tests/rational.mjs <compiler>)");
  }

  function verifyWasmOracle(target, opt, extraArgs = []) {
    const label = `${target}-O${opt}${extraArgs.length ? "-fast" : ""}`;
    const wasmPath = join(dir, `rat-oracle-${label}.wasm`);
    const b = run(bin, ["build", oracleSrc, "--no-cache", "--target", target, `-O${opt}`, ...extraArgs, "-o", wasmPath]);
    assert.equal(b.status, 0, `${label}:\n${b.stderr}`);
    const mod = new WebAssembly.Module(readFileSync(wasmPath));
    assert.equal(WebAssembly.Module.imports(mod).length, 0, `standalone rational ${label} must have 0 imports`);
    const ex = new WebAssembly.Instance(mod).exports;

    for (const [na, da] of fractions) {
      const ca = reduceBig(na, da, 64n);
      for (const [nb, db] of fractions) {
        const cb = reduceBig(nb, db, 64n);
        const expectedCmp = ca.num * cb.den < cb.num * ca.den ? -1 : ca.num * cb.den > cb.num * ca.den ? 1 : 0;
        assert.equal(ex.tz_cmp64(na, da, nb, db), expectedCmp, `${label} cmp64(${na}/${da}, ${nb}/${db})`);
        for (const [opIdx, opName] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"], [4, "rem"]]) {
          if (opIdx === 4 && nb === 0n) continue;
          const ref = ratOpRef(ca.num, ca.den, cb.num, cb.den, opName, 64n);
          const gotN = ex.tz_op64_num(na, da, nb, db, opIdx);
          const gotD = ex.tz_op64_den(na, da, nb, db, opIdx);
          if (ref.divZero || ref.overflow) {
            assert.equal(gotD, 0n, `${label} ${opName}(${na}/${da}, ${nb}/${db}) expected None, got ${gotN}/${gotD}`);
          } else {
            assert.equal(gotN, ref.num, `${label} ${opName}(${na}/${da}, ${nb}/${db}) num`);
            assert.equal(gotD, ref.den, `${label} ${opName}(${na}/${da}, ${nb}/${db}) den`);
          }
        }
      }
    }

    for (const [[na, da], [nb, db], [nc, dc], op1] of unreduced64Chains) {
      const op1Name = ["add", "sub", "mul", "div"][op1];
      const ca = reduceBig(na, da, 64n);
      const cb = reduceBig(nb, db, 64n);
      const cc = reduceBig(nc, dc, 64n);
      const uRef = ratOpRef(ca.num, ca.den, cb.num, cb.den, op1Name, 64n);
      assert.ok(!uRef.overflow && !uRef.divZero);
      for (const [op2, op2Name] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"]]) {
        const ref = ratOpRef(uRef.num, uRef.den, cc.num, cc.den, op2Name, 64n);
        const gotN = ex.tz_unred64_num(na, da, nb, db, nc, dc, op1, op2);
        const gotD = ex.tz_unred64_den(na, da, nb, db, nc, dc, op1, op2);
        if (ref.divZero || ref.overflow) {
          assert.equal(gotD, 0n, `${label} unred64 ${op1Name}+${op2Name} expected None, got ${gotN}/${gotD}`);
        } else {
          assert.equal(gotN, ref.num, `${label} unred64 ${op1Name}+${op2Name} num`);
          assert.equal(gotD, ref.den, `${label} unred64 ${op1Name}+${op2Name} den`);
        }
      }
    }

    for (const [na, da] of fractions128) {
      const ca = reduceBig(na, da, 128n);
      const [nalo, nahi] = splitI128(na);
      const [dalo, dahi] = splitI128(da);
      for (const [nb, db] of fractions128) {
        const cb = reduceBig(nb, db, 128n);
        const [nblo, nbhi] = splitI128(nb);
        const [dblo, dbhi] = splitI128(db);
        const expectedCmp = ca.num * cb.den < cb.num * ca.den ? -1 : ca.num * cb.den > cb.num * ca.den ? 1 : 0;
        assert.equal(ex.tz_cmp128(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi), expectedCmp, `${label} cmp128`);
        for (const [opIdx, opName] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"]]) {
          const ref = ratOpRef(ca.num, ca.den, cb.num, cb.den, opName, 128n);
          const gotN = joinI128(
            ex.tz_op128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, opIdx, 0),
            ex.tz_op128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, opIdx, 1),
          );
          const gotD = joinI128(
            ex.tz_op128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, opIdx, 2),
            ex.tz_op128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, opIdx, 3),
          );
          if (ref.divZero || ref.overflow) {
            assert.equal(gotD, 0n, `${label} r128 ${opName}(${na}/${da}, ${nb}/${db}) expected None`);
          } else {
            assert.equal(gotN, ref.num, `${label} r128 ${opName}(${na}/${da}, ${nb}/${db}) num`);
            assert.equal(gotD, ref.den, `${label} r128 ${opName}(${na}/${da}, ${nb}/${db}) den`);
          }
        }
      }
    }

    for (const [[na, da], [nb, db], [nc, dc], op1] of unreduced128Chains) {
      const op1Name = ["add", "sub", "mul", "div"][op1];
      const ca = reduceBig(na, da, 128n);
      const cb = reduceBig(nb, db, 128n);
      const cc = reduceBig(nc, dc, 128n);
      const uRef = ratOpRef(ca.num, ca.den, cb.num, cb.den, op1Name, 128n);
      const [nalo, nahi] = splitI128(na);
      const [dalo, dahi] = splitI128(da);
      const [nblo, nbhi] = splitI128(nb);
      const [dblo, dbhi] = splitI128(db);
      const [nclo, nchi] = splitI128(nc);
      const [dclo, dchi] = splitI128(dc);
      for (const [op2, op2Name] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"]]) {
        const ref = ratOpRef(uRef.num, uRef.den, cc.num, cc.den, op2Name, 128n);
        const gotN = joinI128(
          ex.tz_unred128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, nclo, nchi, dclo, dchi, op1, op2, 0),
          ex.tz_unred128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, nclo, nchi, dclo, dchi, op1, op2, 1),
        );
        const gotD = joinI128(
          ex.tz_unred128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, nclo, nchi, dclo, dchi, op1, op2, 2),
          ex.tz_unred128_part(nalo, nahi, dalo, dahi, nblo, nbhi, dblo, dbhi, nclo, nchi, dclo, dchi, op1, op2, 3),
        );
        if (ref.divZero || ref.overflow) {
          assert.equal(gotD, 0n, `${label} unred128 ${op1Name}+${op2Name} expected None`);
        } else {
          assert.equal(gotN, ref.num, `${label} unred128 ${op1Name}+${op2Name} num`);
          assert.equal(gotD, ref.den, `${label} unred128 ${op1Name}+${op2Name} den`);
        }
      }
    }
  }

  function verifyNativeLines(label, stdout) {
    const lines = stdout.trim().split(/\r?\n/);
    let row = 0;
    for (const [na, da] of fractions) {
      const ca = reduceBig(na, da, 64n);
      for (const [nb, db] of fractions) {
        const cb = reduceBig(nb, db, 64n);
        const expectedCmp = ca.num * cb.den < cb.num * ca.den ? -1 : ca.num * cb.den > cb.num * ca.den ? 1 : 0;
        const cols = lines[row++].split(" ");
        assert.equal(Number(cols[0]), expectedCmp, `${label} cmp64(${na}/${da}, ${nb}/${db})`);
        for (const [opIdx, opName] of [[0, "add"], [1, "sub"], [2, "mul"], [3, "div"], [4, "rem"]]) {
          const [natNStr, natDStr] = cols[1 + opIdx].split(":");
          const natN = BigInt(natNStr);
          const natD = BigInt(natDStr);
          if (opIdx === 4 && nb === 0n) {
            assert.equal(natD, 0n);
            continue;
          }
          const ref = ratOpRef(ca.num, ca.den, cb.num, cb.den, opName, 64n);
          if (ref.divZero || ref.overflow) {
            assert.equal(natD, 0n, `${label} ${opName}(${na}/${da}, ${nb}/${db}) expected None, got ${natN}/${natD}`);
          } else {
            assert.equal(natN, ref.num, `${label} ${opName}(${na}/${da}, ${nb}/${db}) num`);
            assert.equal(natD, ref.den, `${label} ${opName}(${na}/${da}, ${nb}/${db}) den`);
          }
        }
      }
    }
    for (const [[na, da], [nb, db], [nc, dc], op1] of unreduced64Chains) {
      const op1Name = ["add", "sub", "mul", "div"][op1];
      const ca = reduceBig(na, da, 64n);
      const cb = reduceBig(nb, db, 64n);
      const cc = reduceBig(nc, dc, 64n);
      const uRef = ratOpRef(ca.num, ca.den, cb.num, cb.den, op1Name, 64n);
      for (const op2Name of ["add", "sub", "mul", "div"]) {
        const ref = ratOpRef(uRef.num, uRef.den, cc.num, cc.den, op2Name, 64n);
        const line = lines[row++];
        assert.ok(line.startsWith("U64 "), `${label}: ${line}`);
        const [rn, rd] = line.slice(4).split(":").map(BigInt);
        if (ref.divZero || ref.overflow) {
          assert.equal(rd, 0n, `${label} unred64 ${op1Name}+${op2Name} expected None`);
        } else {
          assert.equal(rn, ref.num, `${label} unred64 ${op1Name}+${op2Name} num`);
          assert.equal(rd, ref.den, `${label} unred64 ${op1Name}+${op2Name} den`);
        }
      }
    }
    for (const [na, da] of fractions128) {
      const ca = reduceBig(na, da, 128n);
      for (const [nb, db] of fractions128) {
        const cb = reduceBig(nb, db, 128n);
        const expectedCmp = ca.num * cb.den < cb.num * ca.den ? -1 : ca.num * cb.den > cb.num * ca.den ? 1 : 0;
        assert.equal(lines[row++], `C128 ${expectedCmp}`, `${label} cmp128`);
        for (const opName of ["add", "sub", "mul", "div"]) {
          const ref = ratOpRef(ca.num, ca.den, cb.num, cb.den, opName, 128n);
          const line = lines[row++];
          if (ref.divZero || ref.overflow) {
            assert.equal(line, "R128 NONE", `${label} r128 ${opName}(${na}/${da}, ${nb}/${db})`);
          } else {
            const [nlo, nhi, dlo, dhi] = line.slice(5).split(":").map(BigInt);
            assert.equal(joinI128(nlo, nhi), ref.num, `${label} r128 ${opName} num`);
            assert.equal(joinI128(dlo, dhi), ref.den, `${label} r128 ${opName} den`);
          }
        }
      }
    }
    for (const [[na, da], [nb, db], [nc, dc], op1] of unreduced128Chains) {
      const op1Name = ["add", "sub", "mul", "div"][op1];
      const ca = reduceBig(na, da, 128n);
      const cb = reduceBig(nb, db, 128n);
      const cc = reduceBig(nc, dc, 128n);
      const uRef = ratOpRef(ca.num, ca.den, cb.num, cb.den, op1Name, 128n);
      for (const op2Name of ["add", "sub", "mul", "div"]) {
        const ref = ratOpRef(uRef.num, uRef.den, cc.num, cc.den, op2Name, 128n);
        const line = lines[row++];
        if (ref.divZero || ref.overflow) {
          assert.equal(line, "U128 NONE", `${label} unred128 ${op1Name}+${op2Name}`);
        } else {
          const [nlo, nhi, dlo, dhi] = line.slice(5).split(":").map(BigInt);
          assert.equal(joinI128(nlo, nhi), ref.num, `${label} unred128 ${op1Name}+${op2Name} num`);
          assert.equal(joinI128(dlo, dhi), ref.den, `${label} unred128 ${op1Name}+${op2Name} den`);
        }
      }
    }
    assert.equal(row, lines.length, `${label}: consumed all oracle output lines`);
  }

  for (const opt of [0, 3]) {
    for (const target of wasmTargets) verifyWasmOracle(target, opt);
    const nativeRun = run(bin, ["run", nativeOracleDir, "--no-cache", `-O${opt}`]);
    assert.equal(nativeRun.status, 0, `native O${opt}:\n${nativeRun.stderr}`);
    verifyNativeLines(`native O${opt}`, nativeRun.stdout);
  }

  // 5. Fast backend parity (`--backend fast -O0`) on native and wasm32 (PR50 Test Plan 4)
  {
    const ext = process.platform === "win32" ? ".exe" : "";
    const fastExe = join(dir, `oracle-fast${ext}`);
    const llvmExe = join(dir, `oracle-llvm${ext}`);
    const bf = run(bin, ["build", nativeOracleDir, "--no-cache", "-O0", "--backend", "fast", "-o", fastExe]);
    assert.equal(bf.status, 0, `fast native build:\n${bf.stderr}`);
    const bl = run(bin, ["build", nativeOracleDir, "--no-cache", "-O0", "--backend", "llvm", "-o", llvmExe]);
    assert.equal(bl.status, 0, `llvm native build:\n${bl.stderr}`);
    const rf = run(fastExe, []);
    const rl = run(llvmExe, []);
    assert.equal(rf.status, 0, rf.stderr);
    assert.equal(rl.status, 0, rl.stderr);
    assert.equal(rf.stdout, rl.stdout, "fast -O0 and llvm -O0 native rational oracle outputs must match");
    verifyWasmOracle("wasm32", 0, ["--backend", "fast"]);
  }

  // 6. GD66: long rational JSON numbers, stack probe, TensorCodec CSV, and standalone 1025-char binary
  {
    const ext = process.platform === "win32" ? ".exe" : "";
    const gd66Dir = join(dir, "gd66");
    mkdirSync(gd66Dir);
    writeFileSync(
      join(gd66Dir, "Main.tz"),
      [
        "record Order { price: r64 } deriving (Decode)",
        "",
        "def probe :: i64 -> string = \\n ->",
        "    let (a, b, c, d) = (Int.abs (n + 1), Int.abs (n + 2), Int.abs (n + 3), Int.abs (n + 4))",
        "    let (e, f, g, h) = (Int.abs (n + 5), Int.abs (n + 6), Int.abs (n + 7), Int.abs (n + 8))",
        "    let value: Maybe<r64> = Parse.parse (ref (String.repeat n \"7\"))",
        "    $\"{Maybe.is_some (ref value)} {a - n} {b - n} {c - n} {d - n} {e - n} {f - n} {g - n} {h - n}\"",
        "",
        "def main :: Array<string> -> i32 = \\args ->",
        "    let text = \"{\\\"price\\\": 1\" + String.repeat 2000 \"0\" + \"}\"",
        "    let order: Result<Order, Json.Error> = Json.deserialize (ref (Utf8String.of_str (ref text)))",
        "    match order with",
        "    | Ok _ -> do! IO.puts \"accepted\"",
        "    | Error _ -> do! IO.puts \"rejected\"",
        "    do! IO.puts (probe (args.length + 1024))",
        "    do! IO.puts (probe (args.length + 1064))",
        "    let csv = \"1/2,1/3\\n0.5\" + String.repeat (1500 + args.length) \"0\" + \",2\\n\"",
        "    let csv_u8 = Utf8String.of_str (ref csv)",
        "    let parsed: Result<Tensor<r64>, TensorCodec.Error> = TensorCodec.decode_text (TensorCodec.csv ()) (ref csv_u8)",
        "    match parsed with",
        "    | Ok t ->",
        "        let vals = Tensor.to_array t",
        "        let ok = vals.length == 4 && vals[0] == 1r64 / 2r64 && vals[1] == 1r64 / 3r64 && vals[2] == 1r64 / 2r64 && vals[3] == 2r64",
        "        do! IO.puts $\"csv {ok}\"",
        "    | Error _ -> do! IO.puts \"csv false\"",
        "    0",
        "",
      ].join("\n"),
    );
    const expected = "rejected\nfalse 1 2 3 4 5 6 7 8\nfalse 1 2 3 4 5 6 7 8\ncsv true\n";
    for (const extra of [["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
      const res = run(bin, ["run", gd66Dir, "--no-cache", ...extra]);
      assert.equal(res.status, 0, `gd66 ${extra.join(" ")}:\n${res.stderr}`);
      assert.equal(res.stdout, expected, `gd66 ${extra.join(" ")}`);
    }

    const half64Dir = join(dir, "gd66-half64");
    mkdirSync(half64Dir);
    writeFileSync(
      join(half64Dir, "Main.tz"),
      [
        "export def half64 :: i64 -> i64 = \\n ->",
        "    let s = \"0.5\" + String.repeat n \"0\"",
        "    let r: Maybe<r64> = Parse.parse (ref s)",
        "    match r with | Some v -> if v == 1r64 / 2r64 then 1 else 2 | None -> 0",
        "def main :: Array<string> -> i32 = \\args ->",
        "    if half64 (1022 + args.length) == 1 then 0i32 else 1i32",
        "",
      ].join("\n"),
    );
    for (const [label, extra] of [["o0", ["-O0"]], ["fast", ["-O0", "--backend", "fast"]]]) {
      const exe = join(dir, `half64-${label}${ext}`);
      const b = run(bin, ["build", half64Dir, "--no-cache", ...extra, "-o", exe]);
      assert.equal(b.status, 0, `half64 build ${label}:\n${b.stderr}`);
      const r = run(exe, []);
      assert.equal(r.status, 0, `half64 run ${label}:\n${r.stderr}`);
    }
  }

  // 7. GD71: Rational.approximate with integer part > max_den, and 0r +/- INT_MIN overflow
  {
    const gd71ApproxDir = join(dir, "gd71-approx");
    mkdirSync(gd71ApproxDir);
    writeFileSync(
      join(gd71ApproxDir, "Main.tz"),
      [
        "def main :: unit -> i32 = \\() ->",
        "    do! IO.puts $\"{Rational.approximate 8 12.4r}\"",
        "    do! IO.puts $\"{Rational.approximate 8 33.36r}\"",
        "    do! IO.puts $\"{Rational.approximate 8 (-12r)}\"",
        "    do! IO.puts $\"{Rational.approximate 8 7.36r}\"",
        "    0",
        "",
      ].join("\n"),
    );
    for (const extra of [["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
      const res = run(bin, ["run", gd71ApproxDir, "--no-cache", ...extra]);
      assert.equal(res.status, 0, `gd71-approx ${extra.join(" ")}:\n${res.stderr}`);
      assert.equal(res.stdout, "62/5\n267/8\n-12\n59/8\n", `gd71-approx ${extra.join(" ")}`);
    }

    for (const op of ["-=", "+="]) {
      const gd71TrapDir = join(dir, op === "-=" ? "gd71-sub-min" : "gd71-add-min");
      mkdirSync(gd71TrapDir);
      writeFileSync(
        join(gd71TrapDir, "Main.tz"),
        [
          "def main :: unit -> i32 = \\() ->",
          "    let low = -9223372036854775808i64",
          "    let mut total = 0r",
          `    total ${op} low`,
          "    do! IO.puts $\"{total}\"",
          "    0",
          "",
        ].join("\n"),
      );
      for (const extra of [["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
        const res = run(bin, ["run", gd71TrapDir, "--no-cache", ...extra]);
        assert.notEqual(res.status, 0, `gd71 ${op} ${extra.join(" ")} must trap`);
        assert.equal(res.stdout, "", `gd71 ${op} ${extra.join(" ")} must print nothing before trap`);
        assert.match(res.stderr, /trap: rational overflow at .*Main\.tz:4:11/);
      }
    }

    const gd71OracleDir = join(dir, "gd71-oracle");
    mkdirSync(gd71OracleDir);
    const gd71OracleSrc = join(gd71OracleDir, "Main.tz");
    const scalarFracs = [[0n, 1n], [1n, 1n], [-1n, 1n], [1n, 3n], [M64, 1n], [-M64, 1n]];
    const I64_MIN = -(1n << 63n);
    const I64_MAX = (1n << 63n) - 1n;
    const scalarInts64 = [0n, 1n, -1n, I64_MIN, I64_MAX];
    const I128_MIN = -(1n << 127n);
    const I128_MAX = (1n << 127n) - 1n;
    const scalarInts128 = [0n, 1n, -1n, I128_MIN, I128_MAX];
    const gd71OracleLib = [
        "def mk128 :: i64 -> i64 -> i128",
        "fn mk128 lo hi = ((hi as i128) <<< 64) ||| ((lo as i64u) as i128)",
        "def lo128 :: i128 -> i64",
        "fn lo128 v = ((v as i128u) as i64u) as i64",
        "def hi128 :: i128 -> i64",
        "fn hi128 v = (((v as i128u) >>> 64) as i64u) as i64",
        "export def sc64_num :: i64 -> i64 -> i64 -> i32 -> i64",
        "fn sc64_num n d k mode =",
        "    let q = Rational.make n d",
        "    let res = match mode with",
        "        | 0i32 -> try @checked (q + k) with | e is Exception.OverflowException -> e",
        "        | 1i32 -> try @checked (k + q) with | e is Exception.OverflowException -> e",
        "        | 2i32 -> try @checked (q - k) with | e is Exception.OverflowException -> e",
        "        | _ -> try @checked (k - q) with | e is Exception.OverflowException -> e",
        "    match res with | Ok v -> Rational.num v | Error _ -> 0i64",
        "export def sc64_den :: i64 -> i64 -> i64 -> i32 -> i64",
        "fn sc64_den n d k mode =",
        "    let q = Rational.make n d",
        "    let res = match mode with",
        "        | 0i32 -> try @checked (q + k) with | e is Exception.OverflowException -> e",
        "        | 1i32 -> try @checked (k + q) with | e is Exception.OverflowException -> e",
        "        | 2i32 -> try @checked (q - k) with | e is Exception.OverflowException -> e",
        "        | _ -> try @checked (k - q) with | e is Exception.OverflowException -> e",
        "    match res with | Ok v -> Rational.den v | Error _ -> 0i64",
        "export def sc128_part :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> i32 -> i64",
        "fn sc128_part nlo nhi dlo dhi klo khi mode part =",
        "    let q: r128 = Rational.make (mk128 nlo nhi) (mk128 dlo dhi)",
        "    let k = mk128 klo khi",
        "    let res = match mode with",
        "        | 0i32 -> try @checked (q + k) with | e is Exception.OverflowException -> e",
        "        | 1i32 -> try @checked (k + q) with | e is Exception.OverflowException -> e",
        "        | 2i32 -> try @checked (q - k) with | e is Exception.OverflowException -> e",
        "        | _ -> try @checked (k - q) with | e is Exception.OverflowException -> e",
        "    match res with",
        "    | Ok v ->",
        "        let rn = Rational.num v",
        "        let rd = Rational.den v",
        "        if part == 0i32 then lo128 rn elif part == 1i32 then hi128 rn elif part == 2i32 then lo128 rd else hi128 rd",
        "    | Error _ -> 0i64",
    ];
    const gd71OracleWasmSrc = join(gd71OracleDir, "WasmLib.tz");
    writeFileSync(gd71OracleWasmSrc, [...gd71OracleLib, ""].join("\n"));
    const gd71OracleNativeDir = join(dir, "gd71-oracle-native");
    mkdirSync(gd71OracleNativeDir);
    writeFileSync(
      join(gd71OracleNativeDir, "Main.tz"),
      [
        ...gd71OracleLib,
        "def main :: unit -> i32 = \\() ->",
        `    let q64s = [${scalarFracs.map(([n, d]) => `(${n}i64, ${d}i64)`).join(", ")}]`,
        `    let k64s = [${scalarInts64.map((k) => `${k}i64`).join(", ")}]`,
        "    for i in 0 ..< q64s.length do",
        "        let (n, d) = q64s[i]",
        "        for j in 0 ..< k64s.length do",
        "            let k = k64s[j]",
        "            for m in 0 ..= 3 do",
        "                do! IO.puts $\"S64 {sc64_num n d k (m as i32)}:{sc64_den n d k (m as i32)}\"",
        `    let q128s = [${[[0n, 1n], [1n, 1n], [-1n, 1n], [1n, 3n], [M128, 1n], [-M128, 1n]].map(([n, d]) => { const [nl, nh] = splitI128(n); const [dl, dh] = splitI128(d); return `(${nl}i64, ${nh}i64, ${dl}i64, ${dh}i64)`; }).join(", ")}]`,
        `    let k128s = [${scalarInts128.map((k) => { const [kl, kh] = splitI128(k); return `(${kl}i64, ${kh}i64)`; }).join(", ")}]`,
        "    for i in 0 ..< q128s.length do",
        "        let (nl, nh, dl, dh) = q128s[i]",
        "        for j in 0 ..< k128s.length do",
        "            let (kl, kh) = k128s[j]",
        "            for m in 0 ..= 3 do",
        "                let p0 = sc128_part nl nh dl dh kl kh (m as i32) 0i32",
        "                let p1 = sc128_part nl nh dl dh kl kh (m as i32) 1i32",
        "                let p2 = sc128_part nl nh dl dh kl kh (m as i32) 2i32",
        "                let p3 = sc128_part nl nh dl dh kl kh (m as i32) 3i32",
        "                do! IO.puts $\"S128 {p0}:{p1}:{p2}:{p3}\"",
        "    0i32",
        "",
      ].join("\n"),
    );
    const scalarFracs128 = [[0n, 1n], [1n, 1n], [-1n, 1n], [1n, 3n], [M128, 1n], [-M128, 1n]];
    function scalarRef(n, d, k, mode, bits) {
      if (mode === 0) return ratOpRef(n, d, k, 1n, "add", bits);
      if (mode === 1) return ratOpRef(k, 1n, n, d, "add", bits);
      if (mode === 2) return ratOpRef(n, d, k, 1n, "sub", bits);
      return ratOpRef(k, 1n, n, d, "sub", bits);
    }
    for (const extra of [["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
      const res = run(bin, ["run", gd71OracleNativeDir, "--no-cache", ...extra]);
      assert.equal(res.status, 0, `gd71-oracle native ${extra.join(" ")}:\n${res.stderr}`);
      const lines = res.stdout.trim().split(/\r?\n/);
      let row = 0;
      for (const [n, d] of scalarFracs) {
        for (const k of scalarInts64) {
          for (let m = 0; m < 4; m++) {
            const ref = scalarRef(n, d, k, m, 64n);
            const [gn, gd] = lines[row++].slice(4).split(":").map(BigInt);
            if (ref.overflow) assert.equal(gd, 0n, `S64 ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
            else {
              assert.equal(gn, ref.num, `S64 num ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
              assert.equal(gd, ref.den, `S64 den ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
            }
          }
        }
      }
      for (const [n, d] of scalarFracs128) {
        for (const k of scalarInts128) {
          for (let m = 0; m < 4; m++) {
            const ref = scalarRef(n, d, k, m, 128n);
            const [p0, p1, p2, p3] = lines[row++].slice(5).split(":").map(BigInt);
            if (ref.overflow) assert.equal(joinI128(p2, p3), 0n, `S128 ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
            else {
              assert.equal(joinI128(p0, p1), ref.num, `S128 num ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
              assert.equal(joinI128(p2, p3), ref.den, `S128 den ${extra.join(" ")} (${n}/${d}, ${k}, m=${m})`);
            }
          }
        }
      }
      assert.equal(row, lines.length);
    }
    for (const target of wasmTargets) {
      for (const opt of [0, 3]) {
        const wasmPath = join(dir, `gd71-oracle-${target}-O${opt}.wasm`);
        const b = run(bin, ["build", gd71OracleWasmSrc, "--no-cache", "--target", target, `-O${opt}`, "-o", wasmPath]);
        assert.equal(b.status, 0, `gd71-oracle ${target}-O${opt}:\n${b.stderr}`);
        const mod = new WebAssembly.Module(readFileSync(wasmPath));
        assert.equal(WebAssembly.Module.imports(mod).length, 0);
        const ex = new WebAssembly.Instance(mod).exports;
        for (const [n, d] of scalarFracs) {
          for (const k of scalarInts64) {
            for (let m = 0; m < 4; m++) {
              const ref = scalarRef(n, d, k, m, 64n);
              const gn = ex.tz_sc64_num(n, d, k, m);
              const gd = ex.tz_sc64_den(n, d, k, m);
              if (ref.overflow) assert.equal(gd, 0n, `wasm S64 ${target}-O${opt} (${n}/${d}, ${k}, m=${m})`);
              else {
                assert.equal(gn, ref.num);
                assert.equal(gd, ref.den);
              }
            }
          }
        }
        for (const [n, d] of scalarFracs128) {
          const [nl, nh] = splitI128(n);
          const [dl, dh] = splitI128(d);
          for (const k of scalarInts128) {
            const [kl, kh] = splitI128(k);
            for (let m = 0; m < 4; m++) {
              const ref = scalarRef(n, d, k, m, 128n);
              const gn = joinI128(
                ex.tz_sc128_part(nl, nh, dl, dh, kl, kh, m, 0),
                ex.tz_sc128_part(nl, nh, dl, dh, kl, kh, m, 1),
              );
              const gd = joinI128(
                ex.tz_sc128_part(nl, nh, dl, dh, kl, kh, m, 2),
                ex.tz_sc128_part(nl, nh, dl, dh, kl, kh, m, 3),
              );
              if (ref.overflow) assert.equal(gd, 0n, `wasm S128 ${target}-O${opt} (${n}/${d}, ${k}, m=${m})`);
              else {
                assert.equal(gn, ref.num);
                assert.equal(gd, ref.den);
              }
            }
          }
        }
      }
    }
  }

  const r64Vectors = fractions.length * fractions.length * 5 + unreduced64Chains.length * 4;
  const r128Vectors = fractions128.length * fractions128.length * 4 + unreduced128Chains.length * 4;
  console.log(`rational: zero-alloc, fixture, traps, fast-backend, and ${r64Vectors} r64 + ${r128Vectors} r128 BigInt oracle vectors passed on native/${wasmTargets.join("/")} at -O0 and -O3`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
