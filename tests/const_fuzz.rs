//! D22 / G36 differential equivalence tests for `const` and `const def` in-place mutation,
//! pure `Int.*` / `FixedArray.init` / string-slice operations, shared slices, and `|>`.
//!
//! Each suite compiles one combined Tsuzuri module at native `-O0`, native `-O3`, `wasm32` `-O0`,
//! and `wasm32` `-O3`, keeping runtime inputs opaque to LLVM so `-O3` cannot constant-fold the
//! runtime calls, and checks bit-for-bit equality against `const` evaluation and an independent
//! Rust reference evaluator.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch_dir(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("scratch")
        .join(format!("d22-const-fuzz-{}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_native_and_wasm(label: &str, lib_source: &str, export_check_fn: &str, expected: i64) {
    let dir = scratch_dir(label);
    let native_dir = dir.join("native");
    let wasm_dir = dir.join("wasm");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&wasm_dir).unwrap();
    let manifest = "[package]\nname = \"const-fuzz\"\nversion = \"0.1.0\"\nedition = \"2028\"\n";
    std::fs::write(native_dir.join("Tsuzuri.toml"), manifest).unwrap();
    std::fs::write(wasm_dir.join("Tsuzuri.toml"), manifest).unwrap();

    let native_src = format!(
        "{lib_source}\ndef main :: [string] -> i32\nfn main args =\n    let n = {export_check_fn} (args.length * 0)\n    if n == {expected} then 0i32 else 1i32\n"
    );
    std::fs::write(native_dir.join("Main.tz"), &native_src).unwrap();
    std::fs::write(wasm_dir.join("Main.tz"), lib_source).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for opt in ["-O0", "-O3"] {
        let exe = dir.join(if cfg!(windows) {
            format!("prog{opt}.exe")
        } else {
            format!("prog{opt}")
        });
        let build = Command::new(bin)
            .args(["build", "--no-cache", opt, "-o"])
            .arg(&exe)
            .arg(&native_dir)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let out = Command::new(&exe).output().unwrap();
        assert!(
            out.status.success(),
            "native run {opt} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        let wasm = dir.join(format!("prog{opt}.wasm"));
        let wasm_build = Command::new(bin)
            .args(["build", "--target", "wasm32", "--no-cache", opt, "-o"])
            .arg(&wasm)
            .arg(&wasm_dir)
            .output()
            .unwrap();
        assert!(
            wasm_build.status.success(),
            "wasm build {opt} failed:\n{}",
            String::from_utf8_lossy(&wasm_build.stderr)
        );
        let js = format!(
            "const fs=require('node:fs');\
             const m=new WebAssembly.Module(fs.readFileSync(process.argv[1]));\
             if(WebAssembly.Module.imports(m).length!==0)process.exit(2);\
             const r=new WebAssembly.Instance(m).exports.tz_{export_check_fn}(0n);\
             process.stdout.write(String(r));"
        );
        let wasm_run = Command::new("node")
            .args(["-e", &js])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            wasm_run.status.success(),
            "wasm run {opt} failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
            wasm_run.status.code(),
            String::from_utf8_lossy(&wasm_run.stdout),
            String::from_utf8_lossy(&wasm_run.stderr)
        );
        let wasm_out = String::from_utf8_lossy(&wasm_run.stdout).replace("\r\n", "\n");
        assert_eq!(
            wasm_out.trim(),
            expected.to_string(),
            "wasm {opt} output mismatch"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn differential_boundary_matrix_matches_native_and_wasm() {
    // Tests bit-for-bit equality between `const` evaluation and runtime execution across:
    // - all integer widths (`i8`..`i128`, `i8u`..`i128u`) and boundary values (`0`, `MIN`, `MAX`, `-1`),
    // - negative / over-width rotates, `Int.abs MIN`, `unsigned_abs`, `abs_diff`, `widening_mul`,
    //   `saturating_*`, `wrapping_*`, `checked_*`, `div_floor`, `rem_floor`, `gcd`, `lcm`,
    // - out-of-order Huffman/reverse_bits table filling, nested 2D `grid[y][x] += ...`,
    //   copy-on-write aliasing (`let a = ...; let mut b = a; b[0] = ...`),
    //   `FixedArray.init`, `|>`, shared slices, and `String.slice` / `Utf8String.slice`.
    let source = r#"record State { acc: i64, grid: [[i32]], fixed: [i32u; 8] }

const def mix_u64 :: i64u -> i64u -> i64u
fn mix_u64 h v =
    Int.rotate_left (h ^^^ v) 13 |> Int.wrapping_mul 0x9E3779B97F4A7C15i64u

const def boundary_digest :: i64 -> i64u
fn boundary_digest z =
    let z8 = z as i8
    let z8u = z as i8u
    let z16 = z as i16
    let z16u = z as i16u
    let z32 = z as i32
    let z32u = z as i32u
    let z64 = z
    let z64u = z as i64u
    let z128 = z as i128
    let z128u = z as i128u

    let min8: i8 = -128i8 + z8
    let max8: i8 = 127i8 + z8
    let max8u: i8u = 255i8u + z8u
    let min32: i32 = (-2147483647i32 - 1i32) + z32
    let min64: i64 = (-9223372036854775807i64 - 1i64) + z64
    let min128: i128 = (-170141183460469231731687303715884105727i128 - 1i128) + z128
    let max128u: i128u = 340282366920938463463374607431768211455i128u + z128u

    let mut h = 0x123456789ABCDEF0i64u
    h = mix_u64 h ((Int.abs min8) as i8u as i64u)
    h = mix_u64 h ((Int.unsigned_abs min8) as i64u)
    h = mix_u64 h ((Int.abs_diff min8 max8) as i64u)
    h = mix_u64 h ((Int.abs min32) as i32u as i64u)
    h = mix_u64 h ((Int.unsigned_abs min64) as i64u)
    h = mix_u64 h (((Int.unsigned_abs min128) >>> 64) as i64u)
    h = mix_u64 h (((Int.abs_diff min128 (0i128 - 1i128)) >>> 64) as i64u)
    h = mix_u64 h ((Int.leading_zeros (0i128 + z128)) as i64u)
    h = mix_u64 h ((Int.trailing_zeros (0i128u + z128u)) as i64u)
    h = mix_u64 h ((Int.count_ones max128u) as i64u)
    h = mix_u64 h ((Int.rotate_left (0x81i8u + z8u) (-1 + z64)) as i64u)
    h = mix_u64 h ((Int.rotate_right (0x8001i16u + z16u) (65 + z64)) as i64u)
    h = mix_u64 h ((Int.swap_bytes (0x12345678i32u + z32u)) as i64u)
    h = mix_u64 h (((Int.reverse_bits (1i128u + z128u)) >>> 64) as i64u)
    h = mix_u64 h (if Int.is_power_of_two (1i64u <<< 63) && not (Int.is_power_of_two (0i64u + z64u)) then 11i64u else 22i64u)
    h = mix_u64 h ((Int.widening_mul min8 (-1i8)) as i16u as i64u)
    h = mix_u64 h (((Int.widening_mul min64 (-1i64)) >>> 64) as i64u)
    h = mix_u64 h ((Int.saturating_add max8 10i8) as i8u as i64u)
    h = mix_u64 h ((Int.saturating_sub min8 10i8) as i8u as i64u)
    h = mix_u64 h ((Int.saturating_mul min8 (-1i8)) as i8u as i64u)
    h = mix_u64 h ((Int.saturating_sub (3i8u + z8u) max8u) as i64u)
    h = mix_u64 h ((Int.wrapping_add max8u 5i8u) as i64u)
    h = mix_u64 h ((Int.wrapping_neg min8) as i8u as i64u)
    h = mix_u64 h ((Int.wrapping_pow (3i32 + z32) 19) as i32u as i64u)
    h = mix_u64 h ((Int.div_floor (-7i32 + z32) 3i32) as i32u as i64u)
    h = mix_u64 h ((Int.rem_floor (-7i32 + z32) (-3i32)) as i32u as i64u)
    h = mix_u64 h ((Int.gcd min8 0i8) as i8u as i64u)
    h = mix_u64 h ((Int.lcm (-12i16 + z16) 18i16) as i16u as i64u)

    let chk_tag =
        (match Int.checked_add max8 1i8 with | Maybe.None -> 1i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_neg min8 with | Maybe.None -> 2i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_div min8 (-1i8) with | Maybe.None -> 4i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_rem 10i8 0i8 with | Maybe.None -> 8i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_pow (-2i8) (-1) with | Maybe.None -> 16i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_pow (-128i8) 1 with | Maybe.Some (-128i8) -> 32i64u | _ -> 0i64u) +
        (match Int.checked_gcd min8 0i8 with | Maybe.None -> 64i64u | Maybe.Some _ -> 0i64u) +
        (match Int.checked_lcm 100i8 10i8 with | Maybe.None -> 128i64u | Maybe.Some _ -> 0i64u)
    h = mix_u64 h chk_tag

    // Out-of-order Huffman-style stride table + nested mutations + slices + CoW check.
    let mut huff = new [i32u](64, \_ -> 0i32u)
    for sym in 0 ..< 16 do
        let code = ((Int.reverse_bits ((sym as i8u) <<< 4)) as i64) & 15
        let mut idx = code
        while idx < 64 do
            huff[idx] = ((sym + 1) as i32u) * 17i32u + (idx as i32u)
            idx += 16

    let snap_huff = huff
    huff[0] = 0xDEADBEEFi32u
    huff[63] += 9i32u

    let orig_st = State {
        acc: 5 + z64,
        grid: [[1i32, 2i32, 3i32], [4i32, 5i32, 6i32]],
        fixed: (\i -> ((i + 1) as i32u) * 11i32u) |> FixedArray.init,
    }
    let mut st = orig_st
    st.acc = Int.clamp st.acc 0 100
    st.grid[0][2] += 10i32
    st.grid[1][2] *= 3i32
    st.fixed[3] = 777i32u
    st.fixed[6] += 5i32u
    let mut tag = "Tsuzuri"
    tag += "!"

    let win = ref huff[4..=19]
    let mut win_sum = 0i64u
    for entry in win do
        win_sum = win_sum + (entry as i64u)
    let fixed_sub = deref (ref st.fixed[2..<6])
    let str_len = match tag |> String.slice 1 5 with | Maybe.Some s -> s.length | Maybe.None -> -1
    let utf_bad = match Utf8String.slice 0 2 u8"日本語" with | Maybe.None -> 42 | Maybe.Some _ -> 0

    h = mix_u64 h (snap_huff[0] as i64u)
    h = mix_u64 h (huff[0] as i64u)
    h = mix_u64 h (huff[63] as i64u)
    h = mix_u64 h win_sum
    h = mix_u64 h ((orig_st.grid[0][2] as i64u) * 1000i64u + (st.grid[0][2] as i64u) + (st.grid[1][2] as i64u))
    h = mix_u64 h ((orig_st.fixed[3] as i64u) + (fixed_sub[1] as i64u) + (st.fixed[6] as i64u))
    h = mix_u64 h ((tag.length + str_len + utf_bad) as i64u)
    h

const ExpectedDigest: i64u = boundary_digest 0

export def verify_boundary :: own i64 -> i64
fn verify_boundary opaque_zero =
    let runtime_digest = boundary_digest opaque_zero
    if runtime_digest == ExpectedDigest then 1 else 0
"#;

    run_native_and_wasm("boundary", source, "verify_boundary", 1);
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }
}

#[derive(Clone)]
enum FuzzOp {
    SetArr { idx: usize, delta: i64 },
    AddArr { idx: usize, factor: i64 },
    FromEndSubArr { back: usize, sub: i64 },
    UpdateFixed { idx: usize, rot: u32 },
    MutateGrid { row: usize, col: usize, add: i32 },
    SliceAccum { lo: usize, hi: usize },
    PipeClampAcc { lo: i64, hi: i64 },
    BitMixAcc { byte_mask: u8 },
}

fn generate_ops(seed: u64) -> Vec<FuzzOp> {
    let mut rng = SplitMix64::new(seed);
    let mut ops = Vec::with_capacity(14);
    for _ in 0..14 {
        let op = match rng.range(8) {
            0 => FuzzOp::SetArr {
                idx: rng.range(8),
                delta: (rng.range(41) as i64) - 20,
            },
            1 => FuzzOp::AddArr {
                idx: rng.range(8),
                factor: (rng.range(9) as i64) - 4,
            },
            2 => FuzzOp::FromEndSubArr {
                back: rng.range(8),
                sub: (rng.range(31) as i64) - 15,
            },
            3 => FuzzOp::UpdateFixed {
                idx: rng.range(4),
                rot: (rng.range(31) + 1) as u32,
            },
            4 => FuzzOp::MutateGrid {
                row: rng.range(2),
                col: rng.range(3),
                add: (rng.range(25) as i32) - 12,
            },
            5 => {
                let a = rng.range(8);
                let b = rng.range(9);
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                FuzzOp::SliceAccum { lo, hi }
            }
            6 => {
                let lo = (rng.range(80) as i64) - 100;
                let hi = lo + (rng.range(160) as i64);
                FuzzOp::PipeClampAcc { lo, hi }
            }
            _ => FuzzOp::BitMixAcc {
                byte_mask: (rng.next_u64() & 0xFF) as u8,
            },
        };
        ops.push(op);
    }
    ops
}

fn eval_reference(ops: &[FuzzOp], x: i64) -> i64 {
    let mut arr: Vec<i64> = (0..8)
        .map(|i| x.wrapping_mul(i + 1).wrapping_add(i * 3))
        .collect();
    let snap = arr.clone();
    let mut fixed: [u32; 4] =
        std::array::from_fn(|i| ((x as u32).wrapping_add(i as u32 * 17)) ^ 0xA5A5_0000);
    let mut grid: [[i32; 3]; 2] = [
        [
            x as i32,
            (x as i32).wrapping_add(3),
            (x as i32).wrapping_sub(5),
        ],
        [7, -11, (x as i32).wrapping_mul(2)],
    ];
    let mut acc: i64 = x.wrapping_add(13);

    for op in ops {
        match *op {
            FuzzOp::SetArr { idx, delta } => {
                arr[idx] = acc.wrapping_add(delta);
            }
            FuzzOp::AddArr { idx, factor } => {
                let rhs = (fixed[idx % 4] as i64).wrapping_mul(factor);
                arr[idx] = arr[idx].wrapping_add(rhs);
            }
            FuzzOp::FromEndSubArr { back, sub } => {
                let pos = 8 - 1 - back;
                arr[pos] = arr[pos].wrapping_sub(sub);
            }
            FuzzOp::UpdateFixed { idx, rot } => {
                fixed[idx] = fixed[idx]
                    .rotate_left(rot & 31)
                    .wrapping_add((arr[idx] as u32) & 0xFFFF);
            }
            FuzzOp::MutateGrid { row, col, add } => {
                let sat = grid[row][col].saturating_add(add);
                grid[row][col] = sat;
                acc = acc.wrapping_add(i64::from(grid[row][col]));
            }
            FuzzOp::SliceAccum { lo, hi } => {
                let mut s = 0i64;
                for &v in &arr[lo..hi] {
                    s = s.wrapping_add(v);
                }
                acc = acc.wrapping_add(s).wrapping_add((hi - lo) as i64);
            }
            FuzzOp::PipeClampAcc { lo, hi } => {
                acc = acc.clamp(lo, hi);
            }
            FuzzOp::BitMixAcc { byte_mask } => {
                let b = ((acc as u8) ^ byte_mask).reverse_bits();
                let ones = i64::from(b.count_ones());
                acc = acc.wrapping_add(i64::from(b)).wrapping_sub(ones);
            }
        }
    }

    let mut digest = acc;
    for (i, &v) in arr.iter().enumerate() {
        digest = digest
            .wrapping_mul(31)
            .wrapping_add(v)
            .wrapping_add(snap[i]);
    }
    for &f in &fixed {
        digest = digest.wrapping_mul(17).wrapping_add(i64::from(f));
    }
    for row in &grid {
        for &cell in row {
            digest = digest.wrapping_mul(13).wrapping_add(i64::from(cell));
        }
    }
    digest
}

fn render_function(index: usize, ops: &[FuzzOp]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "const def prog_{index} :: i64 -> i64");
    let _ = writeln!(out, "fn prog_{index} x =");
    let _ = writeln!(
        out,
        "    let arr0 = new [i64](8, \\i -> x * (i + 1) + i * 3)"
    );
    let _ = writeln!(out, "    let snap = arr0");
    let _ = writeln!(out, "    let mut st = FuzzState {{");
    let _ = writeln!(out, "        acc: x + 13,");
    let _ = writeln!(out, "        arr: arr0,");
    let _ = writeln!(
        out,
        "        fixed: (\\i -> ((x as i32u) + (i as i32u) * 17i32u) ^^^ 0xA5A50000i32u) |> FixedArray.init,"
    );
    let _ = writeln!(
        out,
        "        grid: [[x as i32, (x as i32) + 3i32, (x as i32) - 5i32], [7i32, -11i32, (x as i32) * 2i32]],"
    );
    let _ = writeln!(out, "    }}");
    for op in ops {
        match *op {
            FuzzOp::SetArr { idx, delta } => {
                let _ = writeln!(out, "    st.arr[{idx}] = st.acc + ({delta})");
            }
            FuzzOp::AddArr { idx, factor } => {
                let fidx = idx % 4;
                let _ = writeln!(
                    out,
                    "    st.arr[{idx}] += (st.fixed[{fidx}] as i64) * ({factor})"
                );
            }
            FuzzOp::FromEndSubArr { back, sub } => {
                let pos = 8 - 1 - back;
                let _ = writeln!(out, "    st.arr[{pos}] -= ({sub})");
            }
            FuzzOp::UpdateFixed { idx, rot } => {
                let _ = writeln!(
                    out,
                    "    st.fixed[{idx}] = (Int.rotate_left st.fixed[{idx}] {rot}) + ((st.arr[{idx}] as i32u) & 0xFFFFi32u)"
                );
            }
            FuzzOp::MutateGrid { row, col, add } => {
                let _ = writeln!(
                    out,
                    "    st.grid[{row}][{col}] = Int.saturating_add st.grid[{row}][{col}] ({add}i32)"
                );
                let _ = writeln!(out, "    st.acc += st.grid[{row}][{col}] as i64");
            }
            FuzzOp::SliceAccum { lo, hi } => {
                let _ = writeln!(out, "    let win = ref st.arr[{lo}..<{hi}]");
                let _ = writeln!(out, "    let mut s = 0");
                let _ = writeln!(out, "    for v in win do");
                let _ = writeln!(out, "        s += v");
                let _ = writeln!(out, "    st.acc += s + win.length");
            }
            FuzzOp::PipeClampAcc { lo, hi } => {
                let _ = writeln!(out, "    st.acc = ({hi}) |> Int.clamp st.acc ({lo})");
            }
            FuzzOp::BitMixAcc { byte_mask } => {
                let _ = writeln!(
                    out,
                    "    let b = (((st.acc as i8u) ^^^ {byte_mask}i8u) |> Int.reverse_bits)"
                );
                let _ = writeln!(
                    out,
                    "    st.acc = st.acc + (b as i64) - (b |> Int.count_ones)"
                );
            }
        }
    }
    let _ = writeln!(out, "    let mut digest = st.acc");
    let _ = writeln!(out, "    for i in 0 ..< 8 do");
    let _ = writeln!(out, "        digest = digest * 31 + st.arr[i] + snap[i]");
    let _ = writeln!(out, "    for i in 0 ..< 4 do");
    let _ = writeln!(out, "        digest = digest * 17 + (st.fixed[i] as i64)");
    let _ = writeln!(out, "    for r in 0 ..< 2 do");
    let _ = writeln!(out, "        for c in 0 ..< 3 do");
    let _ = writeln!(
        out,
        "            digest = digest * 13 + (st.grid[r][c] as i64)"
    );
    let _ = writeln!(out, "    digest");
    out
}

#[test]
fn differential_seeded_const_def_programs_match_reference_native_and_wasm() {
    const COUNT: usize = 32;
    const INPUTS: [i64; 3] = [-17, 0, 29];

    let mut source = String::from(
        "record FuzzState { acc: i64, arr: [i64], fixed: [i32u; 4], grid: [[i32]] }\n\n",
    );
    let mut all_expected = Vec::with_capacity(COUNT * INPUTS.len());

    for index in 0..COUNT {
        let ops = generate_ops((index as u64) + 1);
        source.push_str(&render_function(index, &ops));
        for (inp_idx, &inp) in INPUTS.iter().enumerate() {
            let expected = eval_reference(&ops, inp);
            all_expected.push((index, inp_idx, inp, expected));
            let _ = writeln!(
                source,
                "const C_{index}_{inp_idx}: i64 = prog_{index} ({inp})"
            );
        }
        source.push('\n');
    }

    source.push_str("export def verify_seeded :: own i64 -> i64\nfn verify_seeded opaque_zero =\n    let mut passed = 0\n");
    for &(index, inp_idx, inp, expected) in &all_expected {
        let _ = writeln!(
            source,
            "    if C_{index}_{inp_idx} == ({expected}) && prog_{index} (({inp}) + opaque_zero) == C_{index}_{inp_idx} then passed += 1 else ()"
        );
    }
    source.push_str("    passed\n");

    run_native_and_wasm(
        "seeded",
        &source,
        "verify_seeded",
        all_expected.len() as i64,
    );
}
