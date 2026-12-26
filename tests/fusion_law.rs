//! PR71 Phase 2: tests for single-law stream fusion (`src/fusion_law.rs`).

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::llvm;

fn emit_test_ir(source: &str, wasm: bool, allocator: llvm::Allocator, debug_info: bool) -> String {
    let module = tsuzuri::analyze_current(source).unwrap_or_else(|e| {
        let line = source[..e.span.start].lines().count();
        panic!("line {line} {}: {}", e.code, e.message);
    });
    let opts = llvm::EmitOptions {
        entry: llvm::Entry::TestRunner,
        wasm,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator,
        f16: llvm::F16Path::Soft,
    };
    if debug_info {
        let sources = [tsuzuri::trap::TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let out = llvm::emit_with_debug_info(&module, opts, &sources, false, false).unwrap();
        assert_eq!(
            out.ir,
            llvm::emit_with_debug_info(&module, opts, &sources, false, false)
                .unwrap()
                .ir,
            "emitted IR must be deterministic"
        );
        return out.ir;
    }
    let ir = llvm::emit_simplified(&module, opts).unwrap();
    assert_eq!(
        ir,
        llvm::emit_simplified(&module, opts).unwrap(),
        "emitted IR must be deterministic"
    );
    ir
}

fn fn_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let needle = format!("@tz.fn.Main.{name}(");
    ir.split(&needle)
        .nth(1)
        .unwrap_or_else(|| panic!("missing function {name} in IR"))
        .split("\n}\n")
        .next()
        .unwrap()
}

fn run_all_modes(source: &str) {
    let module = tsuzuri::analyze_current(source).unwrap_or_else(|e| {
        let line = source[..e.span.start].lines().count();
        panic!("line {line} {}: {}", e.code, e.message);
    });
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert!(!report.results.is_empty(), "expected at least one test");
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }
    #[cfg(all(feature = "fast-backend", unix))]
    {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: tsuzuri::driver::Backend::Fast,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("fast -O0: {}", e.message));
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "fast -O0 {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

#[test]
fn fusion_law_shapes_callbacks_and_allocations() {
    let source = r#"
def dbl :: i64 -> i64 = \x -> x * 2
def inc :: i64 -> i64 = \x -> x + 1
def is_even :: i64 -> bool = \x -> x % 2 == 0

def filter_map_sum :: ref [i64] -> i64 = \xs ->
    Array.filter is_even xs |> Array.map (dbl >> inc) |> Array.sum

def map_count :: ref [i64] -> i64 = \xs ->
    Array.map (\x -> x * 3) xs |> Array.count (\x -> x >= 6)

def map_max :: ref [i64] -> i64 = \xs ->
    Array.map (\x -> x + 10) xs |> Array.max

def map_exists :: ref [i64] -> bool = \xs ->
    Array.map (\x -> x * 2) xs |> Array.exists (\x -> x == 6)

def map2_sum :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    Array.map2 (\a b -> a + b) xs ys |> Array.sum

def zip_fold :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    Array.zip xs ys |> Array.fold (\acc p -> { let (a, b) = p; acc + a * b }) 0

def nested_mapir_mapi_sum :: ref [[i64]] -> i64 = \rows ->
    Array.mapir (\r row -> Array.mapi (\c v -> v + r * 10 + c) row |> Array.sum) rows |> Array.sum

def filter_map_array :: ref [i64] -> [i64] = \xs ->
    Array.filter is_even xs |> Array.map (\x -> x * 10)

def map_map_array :: ref [i64] -> [i64] = \xs ->
    let f = \x -> x + 1
    let g = \x -> x * 2
    Array.map f xs |> Array.map g

def scan_fold :: ref [i64] -> i64 = \xs ->
    Array.scan (\acc x -> acc + x) 0 xs |> Array.fold (\acc s -> acc + s) 0

def filter_mapi_array :: ref [i64] -> [i64] = \xs ->
    Array.filter is_even xs |> Array.mapi (\i x -> i * 100 + x)

test "shapes and edge cases" =
    let xs = [1, 2, 3, 4]
    let ys = [10, 20, 30, 40]
    let empty: [i64] = []
    let all_odd = [1, 3, 5]
    let rows = [[1, 2], [3, 4]]

    Test.equal (ref 14i64) (ref (filter_map_sum (ref xs)))
    Test.equal (ref 0i64) (ref (filter_map_sum (ref empty)))
    Test.equal (ref 0i64) (ref (filter_map_sum (ref all_odd)))

    Test.equal (ref 3i64) (ref (map_count (ref xs)))
    Test.equal (ref 0i64) (ref (map_count (ref empty)))

    Test.equal (ref 14i64) (ref (map_max (ref xs)))
    Test.equal (ref true) (ref (map_exists (ref xs)))
    Test.equal (ref false) (ref (map_exists (ref [1, 5, 7])))
    Test.equal (ref false) (ref (map_exists (ref empty)))
    Test.equal (ref 110i64) (ref (map2_sum (ref xs) (ref ys)))
    Test.equal (ref 300i64) (ref (zip_fold (ref xs) (ref ys)))
    Test.equal (ref 32i64) (ref (nested_mapir_mapi_sum (ref rows)))

    let fm = filter_map_array (ref xs)
    Test.equal (ref [20i64, 40i64]) (ref fm)
    let mm = map_map_array (ref xs)
    Test.equal (ref [4i64, 6i64, 8i64, 10i64]) (ref mm)
    Test.equal (ref 20i64) (ref (scan_fold (ref xs)))
    let fmi = filter_mapi_array (ref xs)
    Test.equal (ref [2i64, 104i64]) (ref fmi)

    let before_scan = Alloc.snapshot ()
    let scanned = Array.scan (\acc x -> acc + x) 0 (ref xs)
    let scan_delta = Alloc.since before_scan
    Test.equal (ref [0i64, 1i64, 3i64, 6i64, 10i64]) (ref scanned)
    Test.equal (ref 1i64) (ref scan_delta.allocs)
"#;
    // Native IR: fused scalar pipelines have zero intermediate allocations and no closure desc.
    let native_ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in [
        "filter_map_sum",
        "map_count",
        "map_max",
        "map_exists",
        "map2_sum",
        "zip_fold",
        "scan_fold",
    ] {
        let body = fn_body(&native_ir, name);
        assert_eq!(
            body.matches("@tz.alloc(").count(),
            0,
            "{name} should allocate nothing after fusion:\n{body}"
        );
        assert!(
            !body.contains("@tz.desc."),
            "{name} should have no curried closure descriptor:\n{body}"
        );
    }
    let fm_body = fn_body(&native_ir, "filter_map_array");
    assert_eq!(
        fm_body.matches("@tz.alloc(").count(),
        0,
        "filter_map_array body should not allocate intermediate array directly (Vec grows via helper):\n{fm_body}"
    );
    let mm_body = fn_body(&native_ir, "map_map_array");
    assert!(
        mm_body.matches("@tz.alloc(").count() <= 1,
        "map_map_array should allocate only output array:\n{mm_body}"
    );

    // WASM limited heap: growing `filter` does NOT fuse, while bounded `map` emits `heap_fits`.
    let wasm_counting_ir = emit_test_ir(source, true, llvm::Allocator::Counting, false);
    let wasm_map_count = fn_body(&wasm_counting_ir, "map_count");
    assert!(
        wasm_map_count.contains("heap_fits"),
        "bounded map_count under wasm limited heap must keep heap_fits check:\n{wasm_map_count}"
    );
    let wasm_filter_map = fn_body(&wasm_counting_ir, "filter_map_sum");
    assert!(
        wasm_filter_map.contains("@tz.fn.Array.where")
            || wasm_filter_map.contains("@tz.fn.Array.filter")
            || wasm_filter_map.contains("@tz.vec.grow_one")
            || wasm_filter_map.contains("@tz.specialized."),
        "growing filter must NOT be eliminated under wasm limited heap:\n{wasm_filter_map}"
    );

    // WASM host allocator: `filter_map_sum` fuses just like native (separate source without Alloc).
    let host_source = r#"
def dbl :: i64 -> i64 = \x -> x * 2
def inc :: i64 -> i64 = \x -> x + 1
def is_even :: i64 -> bool = \x -> x % 2 == 0
def filter_map_sum :: ref [i64] -> i64 = \xs ->
    Array.filter is_even xs |> Array.map (dbl >> inc) |> Array.sum
test "host" = Test.equal (ref 14i64) (ref (filter_map_sum (ref [1, 2, 3, 4])))
"#;
    let wasm_host_ir = emit_test_ir(host_source, true, llvm::Allocator::Host, false);
    let wasm_host_fm = fn_body(&wasm_host_ir, "filter_map_sum");
    assert!(
        !wasm_host_fm.contains("heap_fits") && !wasm_host_fm.contains("@tz.vec.grow_one"),
        "filter_map_sum under wasm host allocator should fuse cleanly:\n{wasm_host_fm}"
    );

    // Debug info builds disable simplify and fusion, keeping separate scan and fold calls.
    let debug_ir = emit_test_ir(source, false, llvm::Allocator::Counting, true);
    let debug_body = fn_body(&debug_ir, "scan_fold");
    assert!(
        debug_body.matches("@tz.specialized.").count() >= 2
            && !debug_body.contains("phi i64 [ 0, "),
        "debug builds must skip fusion:\n{debug_body}"
    );

    run_all_modes(source);
}

#[test]
fn fusion_law_standalone_map_map_without_vec_wrappers() {
    let source = r#"
def map_map_only :: ref [i64] -> [i64] = \xs ->
    xs |> Array.map (\x -> x * 2) |> Array.map (\x -> x + 1)

test "standalone map |> map" =
    let xs = [1i64, 2, 3, 4]
    let ys = map_map_only (ref xs)
    Test.equal (ref 3i64) (ref ys[0])
    Test.equal (ref 9i64) (ref ys[3])
"#;
    for wasm in [false, true] {
        let ir = emit_test_ir(source, wasm, llvm::Allocator::System, false);
        let body = fn_body(&ir, "map_map_only");
        assert!(
            body.matches("@tz.alloc(").count() <= 1,
            "map_map_only should fuse into single bounded output allocation (wasm={wasm}):\n{body}"
        );
    }
    run_all_modes(source);
}

#[test]
fn fusion_law_respects_effects_traps_drop_and_early_exit() {
    let source = r#"
def trap_map_exists :: ref [i64] -> bool = \xs ->
    Array.map (\x -> 100 / x) xs |> Array.exists (\v -> v == 50)

def map2_mismatch :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    let mut called = 0
    let _ = Array.map2 (\a b -> { called = called + 1; a + b }) xs ys |> Array.sum
    called

def drop_intermediate :: ref [i64] -> i64 = \xs ->
    Array.map (\x -> $"{x}") xs |> Array.fold (\acc s -> acc + s.length) 0

def (|Above|_|) :: i64 -> i64 -> bool = \limit value -> value > limit

def active_grade :: ref [i64] -> i64 -> i64 = \limits score ->
    match score with
    | Above (limits[1] * 10) -> 2
    | Above (limits[0] * 10) -> 1
    | _ -> 0

def active_grade_loop :: unit -> i64 = \() ->
    let limits = [5]
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        acc = acc + active_grade (ref limits) x
    acc

record Loop { step: pure (ref Loop -> i64 -> i64) }

pure def call_loop :: pure (ref Loop -> i64 -> i64) -> ref Loop -> i64 -> i64 = \f self k -> f self k

def spin_value :: i64 -> i64 = \n ->
    let knot = Loop { step: \self k -> call_loop self.step self (k + 1) }
    call_loop knot.step (ref knot) n

def spin_loop :: unit -> i64 = \() ->
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        acc = acc + spin_value x
    acc

def ref_mut_consumer :: ref [i64] -> i64 = \xs ->
    let mut acc = 0
    let r = ref mut acc
    Array.map (\x -> x + 1) xs |> Array.iter (\v -> { deref r = deref r + v })
    acc

test "early exit, drop, traps, and min/max edge cases" =
    let has_zero = [2, 0, 5]
    let trapped = Domain.run (\() -> trap_map_exists (ref has_zero))
    match trapped with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()

    let mismatch = Domain.run (\() -> map2_mismatch (ref [1, 2]) (ref [1]))
    match mismatch with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()

    Test.equal (ref 4i64) (ref (drop_intermediate (ref [1, 22, 3])))
    Test.equal (ref 9i64) (ref (ref_mut_consumer (ref [1, 2, 3])))

    let empty: [i64] = []
    match Domain.run (\() -> Array.min (ref empty)) with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()
    match Domain.run (\() -> Array.max (ref empty)) with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()

    let nan = 0.0 / 0.0
    let fmin = Array.min (ref [nan, 1.0, 2.0])
    Test.equal (ref true) (ref (fmin != fmin))
    let fmax = Array.max (ref [nan, 1.0, 2.0])
    Test.equal (ref true) (ref (fmax != fmax))

    match Domain.run (\() -> active_grade_loop ()) with
    | Result.Ok _ -> assert false
    | Result.Error failure -> assert (String.contains "division by zero" failure.message)

    match Domain.run (\() -> spin_loop ()) with
    | Result.Ok _ -> assert false
    | Result.Error failure -> assert (String.contains "division by zero" failure.message)
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let trap_body = fn_body(&ir, "trap_map_exists");
    assert!(
        trap_body.contains("@tz.fn.Array.map") || trap_body.contains("@tz.alloc("),
        "early-exit consumer must NOT fuse over trapping producer:\n{trap_body}"
    );
    let drop_body = fn_body(&ir, "drop_intermediate");
    assert!(
        drop_body.contains("@tz.alloc(") || drop_body.contains("@tz.fn.Array.map"),
        "needs_drop intermediate must NOT fuse:\n{drop_body}"
    );
    let rmut_body = fn_body(&ir, "ref_mut_consumer");
    assert!(
        rmut_body.contains("@tz.alloc(") || rmut_body.contains("@tz.fn.Array.map"),
        "ref mut consumer must NOT fuse:\n{rmut_body}"
    );
    let active_body = fn_body(&ir, "active_grade_loop");
    assert!(
        active_body.contains("@tz.alloc(") || active_body.contains("alloca [3 x i64]"),
        "active-pattern index trap must NOT fuse producer with consumer:\n{active_body}"
    );
    let spin_body = fn_body(&ir, "spin_loop");
    assert!(
        spin_body.contains("@tz.alloc(") || spin_body.contains("alloca [3 x i64]"),
        "self-calling function value must NOT fuse producer with consumer:\n{spin_body}"
    );

    run_native_modes(source);
}

/// GC35 D2: hidden drops in intervening statements never overtake a producer trap, while
/// drop-free closures and movable drops keep fusion intact.
#[test]
fn fusion_law_defers_or_blocks_hidden_drops_before_producer_trap() {
    let trap_source = r#"
record Lease { taken: i64, returned: i64 }
instance Drop<Lease> {
    fn drop lease = assert (lease.taken == lease.returned)
}

def adder :: i64 -> (i64 -> i64) = \n ->
    let held = Arc.new (Lease { taken: 3, returned: 2 })
    \x -> x + n * (Arc.get held).taken

def spend_block :: i64 -> i64 = \n ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let mut total = { let _held = work; 0 }
    for part in parts do
        total = total + part
    total

def spend_match :: i64 -> i64 = \n ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let mut total = match work with | _w -> 0
    for part in parts do
        total = total + part
    total

def spend_branch :: bool -> i64 -> i64 = \flag n ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let mut total = if flag then { let _held = work; 0 } else 0
    for part in parts do
        total = total + part
    total

def spend_inner_alias :: i64 -> i64 = \n ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let mut total = { let inner = work; let _held = inner; 0 }
    for part in parts do
        total = total + part
    total

def spend_with_heap_fits :: i64 -> i64 -> i64 = \n m ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let s = new [i64] (m, \j -> j) |> Array.sum
    let mut total = { let _held = work; s }
    for part in parts do
        total = total + part
    total

def spend_owned :: i64 -> i64 = \n ->
    let lease = Lease { taken: 3, returned: 2 }
    let work = Owned.function (\x -> x + lease.taken)
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    Owned.drop work
    let mut total = 0
    for part in parts do
        total = total + part
    total

test "spend_block traps" =
    ignore (spend_block 4)

test "spend_match traps" =
    ignore (spend_match 4)

test "spend_branch traps" =
    ignore (spend_branch true 4)

test "spend_inner_alias traps" =
    ignore (spend_inner_alias 4)

test "spend_with_heap_fits traps" =
    ignore (spend_with_heap_fits 4 4)

test "spend_owned traps" =
    ignore (spend_owned 4)
"#;
    let trap_ir = emit_test_ir(trap_source, false, llvm::Allocator::Counting, false);
    // `spend_branch`, `spend_inner_alias`, and `spend_with_heap_fits` must not fuse.
    for name in ["spend_branch", "spend_inner_alias", "spend_with_heap_fits"] {
        let body = fn_body(&trap_ir, name);
        assert!(
            body.contains("@tz.alloc(") || body.contains("alloca [4 x i64]"),
            "{name} must NOT fuse producer with consumer:\n{body}"
        );
    }
    let wasm_trap_ir = emit_test_ir(trap_source, true, llvm::Allocator::Counting, false);
    for name in ["spend_inner_alias", "spend_with_heap_fits"] {
        let body = fn_body(&wasm_trap_ir, name);
        assert!(
            body.contains("@tz.alloc(") || body.contains("alloca [4 x i64]"),
            "wasm {name} must NOT fuse producer with consumer:\n{body}"
        );
    }
    // `spend_block`, `spend_match`, and `spend_owned` rescue the drop to after the fused loop
    // (after the loop's division call / `sdiv`, before returning).
    for name in ["spend_block", "spend_match", "spend_owned"] {
        let body = fn_body(&trap_ir, name);
        let prod_pos = body
            .find("sdiv i64")
            .or_else(|| body.find("call fastcc i64 @tz.fn.$lambda."))
            .unwrap_or_else(|| panic!("{name}: missing producer in IR:\n{body}"));
        let drop_pos = body
            .rfind("@tz.fn.$builtin.Owned.drop")
            .or_else(|| body.rfind("@tz.closure.drop"))
            .or_else(|| body.rfind("@tz.release"))
            .or_else(|| body.rfind("@tz.fn.Main.$instance."))
            .unwrap_or_else(|| panic!("{name}: missing release/drop in IR:\n{body}"));
        assert!(
            prod_pos < drop_pos,
            "{name}: drop/release at {drop_pos} must come after producer loop at {prod_pos}:\n{body}"
        );
    }
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    let scratch = std::env::temp_dir().join(format!("tz-gc35-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&scratch);
    for (name, call) in [
        ("spend_block", "spend_block 4"),
        ("spend_match", "spend_match 4"),
        ("spend_branch", "spend_branch true 4"),
        ("spend_inner_alias", "spend_inner_alias 4"),
        ("spend_with_heap_fits", "spend_with_heap_fits 4 4"),
        ("spend_owned", "spend_owned 4"),
    ] {
        let dir = scratch.join(name);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("Main.tz");
        let source = format!(
            "{trap_source}\ndef main :: unit -> i32 = \\() ->\n    let _ = {call}\n    0i32\n"
        );
        std::fs::write(&path, source).unwrap();
        for optimization in [0, 3] {
            let opt = format!("-O{optimization}");
            let output = std::process::Command::new(bin)
                .args(["run", &opt])
                .arg(&path)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success(),
                "native {opt} {name} unexpectedly succeeded:\n{stderr}"
            );
            assert!(
                stderr.contains("division by zero"),
                "native {opt} {name} trapped for wrong reason:\n{stderr}"
            );
        }
    }

    let wasm_dir = scratch.join("wasm");
    let _ = std::fs::create_dir_all(&wasm_dir);
    let wasm_tz = wasm_dir.join("Main.tz");
    let wasm_source = format!(
        "{trap_source}
export def run_block :: i64 -> i64 = \\n -> spend_block n
export def run_match :: i64 -> i64 = \\n -> spend_match n
export def run_branch :: bool -> i64 -> i64 = \\flag n -> spend_branch flag n
export def run_inner_alias :: i64 -> i64 = \\n -> spend_inner_alias n
export def run_with_heap_fits :: i64 -> i64 -> i64 = \\n m -> spend_with_heap_fits n m
export def run_owned :: i64 -> i64 = \\n -> spend_owned n
"
    );
    std::fs::write(&wasm_tz, wasm_source).unwrap();
    let mjs_path = wasm_dir.join("trap.mjs");
    let glue_build = std::process::Command::new(bin)
        .args([
            "build",
            "--no-cache",
            "--target",
            "wasm32",
            "--emit",
            "bindings-js",
        ])
        .arg(&wasm_tz)
        .arg("-o")
        .arg(&mjs_path)
        .output()
        .unwrap();
    assert!(
        glue_build.status.success(),
        "wasm32 bindings-js build failed:\n{}",
        String::from_utf8_lossy(&glue_build.stderr)
    );
    let wasm_runner = r#"
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
const [mjsPath, wasmPath] = process.argv.slice(1);
const { load, TsuzuriTrap } = await import(pathToFileURL(mjsPath).href);
const bytes = readFileSync(wasmPath);
const sites = JSON.parse(readFileSync(`${wasmPath}.trap.json`, "utf8")).sites;
const api = await load(bytes, { sites });
for (const [name, fn] of [
  ["spend_block", () => api.exports.run_block(4n)],
  ["spend_match", () => api.exports.run_match(4n)],
  ["spend_branch", () => api.exports.run_branch(true, 4n)],
  ["spend_inner_alias", () => api.exports.run_inner_alias(4n)],
  ["spend_with_heap_fits", () => api.exports.run_with_heap_fits(4n, 4n)],
  ["spend_owned", () => api.exports.run_owned(4n)],
]) {
  let caught;
  try { fn(); } catch (e) { caught = e; }
  if (!(caught instanceof TsuzuriTrap) || caught.trap.reason !== "trap" || caught.trap.kind !== "integer division by zero") {
    console.error(`${name}: expected integer division by zero TsuzuriTrap, got`, caught);
    process.exit(1);
  }
}
"#;
    for opt in ["-O0", "-O3"] {
        let wasm_file = wasm_dir.join(format!("trap{opt}.wasm"));
        let build = std::process::Command::new(bin)
            .args([
                "build",
                "--no-cache",
                "--target",
                "wasm32",
                "--trap-info",
                opt,
            ])
            .arg(&wasm_tz)
            .arg("-o")
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm32 {opt} build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run_wasm = std::process::Command::new("node")
            .args(["--input-type=module", "-e", wasm_runner])
            .arg(&mjs_path)
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            run_wasm.status.success(),
            "wasm32 {opt} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run_wasm.stdout),
            String::from_utf8_lossy(&run_wasm.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&scratch);

    // Keep.tz & KeepDrop.tz: fusion stays intact (no `@tz.alloc(`) and outputs match.
    let keep_source = r#"
record Lease { taken: i64, returned: i64 }
instance Drop<Lease> {
    fn drop lease = assert (lease.taken == lease.returned)
}
record Door { lease: Lease, width: i64 }

@inline(never)
def total :: i64 -> i64 = \n ->
    let price = \x -> x + n
    let t = new [i64] (n, \i -> i * 2)
    let mut s = price 1
    for y in t do
        s = s + price y
    s

@inline(never)
def rate :: i64 -> ref [i64] -> i64 = \k xs ->
    xs |> Array.map (\x -> 1000000 / x) |> Array.map (\x -> x + k) |> Array.sum

@inline(never)
def area :: own Door -> i64 -> i64 = \door n ->
    let t = new [i64] (n, \i -> 100 / (i + 1))
    let width = door.width
    let mut s = 0
    for y in t do
        s = s + y * width
    s

@inline(never)
def hold :: own (i64 -> i64) -> i64 -> i64 = \work n ->
    let t = new [i64] (n, \i -> 100 / (i + 1))
    let mut s = { let _held = work; 0 }
    for y in t do
        s = s + y
    s

test "keep and keep_drop preserve fused results" =
    let door = Door { lease: Lease { taken: 1, returned: 1 }, width: 3 }
    let k = door.width
    Test.equal (ref 33i64) (ref (total 4))
    Test.equal (ref 1750006i64) (ref (rate 2 (ref [1, 2, 4])))
    Test.equal (ref 624i64) (ref (area door 4))
    Test.equal (ref 208i64) (ref (hold (\x -> x + k) 4))
"#;
    let keep_ir = emit_test_ir(keep_source, false, llvm::Allocator::Counting, false);
    for name in ["total", "rate", "area", "hold"] {
        let body = fn_body(&keep_ir, name);
        assert!(
            !body.contains("@tz.alloc("),
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(keep_source);
}

fn run_native_modes(source: &str) {
    let module = tsuzuri::analyze_current(source).unwrap_or_else(|e| {
        let line = source[..e.span.start].lines().count();
        panic!("line {line} {}: {}", e.code, e.message);
    });
    for optimization in [0, 3] {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Native -O{optimization}: {}", e.message));
        assert!(!report.results.is_empty(), "expected at least one test");
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "Native -O{optimization} {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

#[test]
fn fusion_law_user_builder_single_vs_multi_use() {
    let source = r#"
def user_single_use :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.with_cap xs.length
    for x in xs do
        Vec.push_mut (x * 2) (ref mut b)
    let arr = Vec.to_array b
    let mut total = 0
    for v in arr do
        total = total + v
    total

def user_two_uses :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.with_cap xs.length
    for x in xs do
        Vec.push_mut (x * 2) (ref mut b)
    let arr = Vec.to_array b
    let mut total = 0
    for v in arr do
        total = total + v
    total + arr.length

test "user builder fusion" =
    let xs = [1, 2, 3, 4]
    Test.equal (ref 20i64) (ref (user_single_use (ref xs)))
    Test.equal (ref 24i64) (ref (user_two_uses (ref xs)))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let single = fn_body(&ir, "user_single_use");
    assert!(
        !single.contains("Vec.with_cap")
            && !single.contains("Vec.to_array")
            && !single.contains("@tz.vec.grow_one")
            && !single.contains("@tz.alloc("),
        "single-use user builder must fuse:\n{single}"
    );
    let multi = fn_body(&ir, "user_two_uses");
    assert!(
        multi.contains("Vec.with_cap") || multi.contains("Vec.to_array"),
        "multi-use user builder must NOT fuse:\n{multi}"
    );
    run_all_modes(source);
}

#[test]
fn fusion_law_round1_soundness_and_trap_preservation() {
    let value_source = r#"
def escaped_elem_ref :: unit -> i64 = \() ->
    let t = new [i64](3, \i -> (i + 1) * 100)
    let mut saved: Maybe<ref i64> = Maybe.None
    for x in t do
        match saved with
        | Maybe.None -> saved = Maybe.Some (ref x)
        | Maybe.Some _ -> ()
    match saved with
    | Maybe.Some r -> deref r
    | Maybe.None -> -1

def reverse_dep :: ref [i64] -> i64 = \xs ->
    let mut k = 0
    let mut b = Vec.empty()
    for x in xs do
        k = k + 1
        Vec.push_mut x (ref mut b)
    let arr = Vec.to_array b
    let mut total = 0
    for _v in arr do total = total + k
    total

def p2_newarray_eval_once :: i64 -> i64 = \n ->
    let mut calls = 0
    let t = new [i64](n, \i -> { calls = calls + 1; i + 1 })
    let out = new [i64](t.length, \i -> t[i] + t[i])
    calls * 100 + out[0] + out[1]

test "escaped element reference, reverse dependency, and eval-once preserve semantics" =
    Test.equal (ref 100i64) (ref (escaped_elem_ref ()))
    let xs = [1, 2, 3, 4]
    Test.equal (ref 16i64) (ref (reverse_dep (ref xs)))
    Test.equal (ref 206i64) (ref (p2_newarray_eval_once 2))
"#;
    run_all_modes(value_source);

    let trap_source = r#"
def growing_cap_traps :: i64 -> i64 = \divisor ->
    let mut b = Vec.with_cap (10 / divisor)
    for i in 0 ..< 3 do
        Vec.push_mut i (ref mut b)
    let arr = Vec.to_array b
    let mut total = 0
    for v in arr do total = total + v
    total

def neg_len_sum :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut total = 0
    for v in t do total = total + v
    total

def p2_newarray_trap :: i64 -> [i64] = \n ->
    let t = new [i64](n, \i -> 100 / i)
    new [i64](t.length, \i -> if i == 0 then 0 else t[i])

test "growing builder cap traps" =
    match Domain.run (\() -> growing_cap_traps 0) with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()

test "negative length traps" =
    match Domain.run (\() -> neg_len_sum (-1)) with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()

test "skipped-branch producer traps" =
    match Domain.run (\() -> (p2_newarray_trap 3).length) with
    | Result.Ok _ -> assert false
    | Result.Error _ -> ()
"#;
    run_native_modes(trap_source);

    let native_ir = emit_test_ir(trap_source, false, llvm::Allocator::Counting, false);
    let neg_native = fn_body(&native_ir, "neg_len_sum");
    assert!(
        neg_native.contains("@tz.builtin.$wasm.__heap_fits."),
        "native neg_len_sum must call __heap_fits:\n{neg_native}"
    );
    let heap_fits_def = native_ir
        .split("define internal i8 @tz.builtin.$wasm.__heap_fits.")
        .nth(1)
        .and_then(|s| s.split("\n}\n").next())
        .expect("missing @tz.builtin.$wasm.__heap_fits definition");
    assert!(
        heap_fits_def.contains("icmp ule i64 %arg0,")
            && heap_fits_def.contains("udiv i64 9223372036854775807"),
        "native __heap_fits must validate negative length and byte-size overflow:\n{heap_fits_def}"
    );
    let wasm_ir = emit_test_ir(trap_source, true, llvm::Allocator::Counting, false);
    let neg_wasm = fn_body(&wasm_ir, "neg_len_sum");
    assert!(
        neg_wasm.contains("@tz.builtin.$wasm.__heap_fits.")
            && wasm_ir.contains("@tz.wasm.heap_fits("),
        "wasm neg_len_sum must retain heap_fits check:\n{neg_wasm}"
    );
    let value_ir = emit_test_ir(value_source, false, llvm::Allocator::Counting, false);
    let escaped = fn_body(&value_ir, "escaped_elem_ref");
    assert!(
        escaped.contains("@tz.alloc(") || escaped.contains("alloca [3 x i64]"),
        "escaping element borrow must NOT fuse:\n{escaped}"
    );
    let rev = fn_body(&value_ir, "reverse_dep");
    assert!(
        rev.contains("Vec.to_array"),
        "reverse dependency (P mutating local read by C) must NOT fuse:\n{rev}"
    );
}

#[test]
fn fusion_law_drops_borrowed_owned_temp_args() {
    let source = r#"
def make_a :: unit -> [f64] = \() -> [3.0, -2.0, 0.0, 5.0, 1.0]
def make_b :: unit -> [f64] = \() -> [-1.0, 4.0, 2.0]

pure def add_polys :: ref [f64] -> ref [f64] -> [f64] = \left right ->
    let longer = if left.length > right.length then left.length else right.length
    new [f64](if longer == 0 then 1 else longer, \i ->
        (if i < left.length then left[i] else 0.0) + (if i < right.length then right[i] else 0.0))

def sum_added :: unit -> i64 = \() ->
    let out = add_polys (ref (make_a ())) (ref (make_b ()))
    let mut total = out.length
    for i in 0 ..< out.length do
        total = total + (out[i] as i64)
    total

test "borrowed owned temporaries passed to fused producer are freed" =
    Test.equal (ref 17i64) (ref (sum_added ()))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let body = fn_body(&ir, "sum_added");
    assert!(
        body.matches("@tz.free(").count() >= 2,
        "sum_added must free both temporary arrays after fusion:\n{body}"
    );
    run_all_modes(source);
}

#[test]
fn ga63_fusion_soundness_mut_len_and_continue() {
    let source = r#"
@inline(never)
def bug1_mut_len :: i64 -> i64 = \init ->
    let mut n = init
    let t = new [i64](n, \i -> i * 2)
    let mut sum = 0
    for x in t do
        sum = sum + x
    n = 999
    sum + t.length

@inline(never)
def grown :: i64 -> i64 = \first ->
    let mut size = first
    let mut total = 0
    while size <= 4 do
        let buf = new [i64](size, \i -> i)
        let mut s = 0
        for x in buf do
            s = s + x
        size = size * 2
        total = total + s + buf.length
    total

def bump :: ref mut i64 -> unit = \r -> deref r = deref r + 95

@inline(never)
def indexed :: i64 -> i64 = \k ->
    let mut n = k
    let t = new [i64](n, \i -> i + 1)
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[i]
    bump (ref mut n)
    s + t.length

@inline(never)
def bug2_ice :: i64 -> i64 = \flag ->
    let t = {
        let mut b = Vec.empty();
        Vec.push_mut flag (ref mut b);
        Vec.push_mut 10 (ref mut b);
        Vec.to_array b
    }
    let mut total = 0
    for x in t do
        if x == 0 then continue
        total = total + x
    total

@inline(never)
def bug2_hijack :: i64 -> i64 = \flag ->
    let mut total = 0
    for _outer in 0 ..< 3 do
        let t = {
            let mut b = Vec.empty();
            Vec.push_mut flag (ref mut b);
            Vec.push_mut 10 (ref mut b);
            Vec.to_array b
        }
        let mut inner = 0
        for x in t do
            if x == 0 then continue
            inner = inner + x
        total = total + inner + 100
    total

@inline(never)
def bug3_if_loop :: bool -> i64 -> i64 = \flag limit ->
    let mut skipped = 0
    let t = {
        let mut b = Vec.empty();
        if flag then
            for i in 0 ..< limit do
                Vec.push_mut i (ref mut b)
                skipped = skipped + 1;
        Vec.to_array b
    }
    let mut sum = 0
    for x in t do
        if x == 0 then continue
        sum = sum + x
    sum * 100 + skipped

@inline(never)
def bug3_match_loop :: i64 -> i64 -> i64 = \tag limit ->
    let mut skipped = 0
    let t = {
        let mut b = Vec.empty();
        match tag with
        | 0 -> ()
        | _ ->
            for i in 0 ..< limit do
                Vec.push_mut i (ref mut b)
                skipped = skipped + 1;
        Vec.to_array b
    }
    let mut sum = 0
    for x in t do
        if x == 0 then continue
        sum = sum + x
    sum * 100 + skipped

@inline(never)
def bug3_block_loop :: i64 -> i64 = \limit ->
    let mut skipped = 0
    let t = {
        let mut b = Vec.empty();
        {
            for i in 0 ..< limit do
                Vec.push_mut i (ref mut b)
                skipped = skipped + 1
        };
        Vec.to_array b
    }
    let mut sum = 0
    for x in t do
        if x == 0 then continue
        sum = sum + x
    sum * 100 + skipped

@inline(never)
def scan_continue :: i64 -> i64 = \extra ->
    let xs = new [i64](5 + extra, \i -> i + 1)
    let sums = xs |> Array.scan (\a x -> a + x) 0
    let mut s = 0
    for y in sums do
        if y % 2 == 1 then continue
        s = s + y
    s

@inline(never)
def tail_in_if :: i64 -> i64 -> i64 = \n on ->
    let mut b = Vec.empty()
    if on > 0 then
        for x in 0 ..< n do
            Vec.push_mut (x * 3) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s

test "GA63 fusion soundness for mutable length and builder continue" =
    Test.equal (ref 25i64) (ref (bug1_mut_len 5))
    Test.equal (ref 13i64) (ref (grown 2))
    Test.equal (ref 20i64) (ref (indexed 5))
    Test.equal (ref 10i64) (ref (bug2_ice 0))
    Test.equal (ref 330i64) (ref (bug2_hijack 0))
    Test.equal (ref 604i64) (ref (bug3_if_loop true 4))
    Test.equal (ref 604i64) (ref (bug3_match_loop 1 4))
    Test.equal (ref 604i64) (ref (bug3_block_loop 4))
    Test.equal (ref 16i64) (ref (scan_continue 0))
    Test.equal (ref 18i64) (ref (tail_in_if 5 1))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in ["bug1_mut_len", "grown", "indexed", "tail_in_if"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("@tz.alloc("),
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(source);
}

#[test]
fn ga72_fusion_between_moves_and_flat_builder_locals() {
    let source = r#"
record Holder { xs: [i64], tag: Vec<i64> }
record Look {r} { at: ref {r} Vec<i64>, tag: i64 }

def make_vec :: i64 -> Vec<i64> = \n -> Vec.of_array (new [i64](n, \i -> i + 1))

@inline(never)
def eat_vec :: own Vec<i64> -> i64 = \v -> Vec.len (ref v)

@inline(never)
def len_vec :: ref Vec<i64> -> i64 = \v -> Vec.len v

@inline(never)
def eat_str :: own string -> i64 = \s -> s.length

@inline(never)
def take_holder :: own Holder -> i64 = \h -> Vec.len (ref h.tag)

@inline(never)
def scratch_len :: i64 -> i64 = \n ->
    let tmp = Vec.of_array (new [i64](n, \_ -> 7))
    Vec.len (ref tmp)

@inline(never)
def builder_reads_moved :: i64 -> i64 = \n ->
    let v = make_vec n
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do
            Vec.push_mut ((Maybe.or 0 (Vec.get i (ref v))) * 2) (ref mut b);
        Vec.to_array b
    }
    let m = eat_vec v
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def comprehension_reads_moved :: i64 -> i64 = \n ->
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> (Maybe.or 0 (Vec.get i r)) * 2)
    let m = eat_vec v
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def alloc_in_producer :: i64 -> i64 = \n ->
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> (Maybe.or 0 (Vec.get i r)) * 2 + scratch_len n - n)
    let m = eat_vec v
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def string_reads_moved :: i64 -> i64 = \n ->
    let s = String.repeat n "abcdefghijklmnopqrstuvwxyz"
    let r = ref s
    let t = new [i64](r.length, \i -> (r[i] as i64) - 96)
    let m = eat_str s
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def holder_let :: i64 -> i64 = \n ->
    let h = Holder { xs: new [i64](n, \i -> i + 1), tag: Vec.of_array [1, 2, 3] }
    let t = Array.map (\x -> x * 2) (ref h.xs)
    let init = take_holder h
    Array.fold (\acc x -> acc + x) init t

@inline(never)
def holder_pipe :: i64 -> i64 = \n ->
    let h = Holder { xs: new [i64](n, \i -> i + 1), tag: Vec.of_array [1, 2, 3] }
    Array.map (\x -> x * 2) (ref h.xs) |> Array.fold (\acc x -> acc + x) (take_holder h)

@inline(never)
def through_mutable :: i64 -> i64 = \n ->
    let u = make_vec n
    let v = make_vec n
    let mut m = ref u
    m = ref v
    let r = m
    let t = new [i64](n, \i -> r[i] * 2)
    let mut s = eat_vec v
    for y in t do
        s = s + y
    s

@inline(never)
def in_record :: i64 -> i64 = \n ->
    let v = make_vec n
    let look = Look { at: ref v, tag: 1 }
    let t = new [i64](n, \i -> look.at[i] * 2)
    let mut s = eat_vec v
    for y in t do
        s = s + y
    s

@inline(never)
def in_closure :: i64 -> i64 = \n ->
    let v = make_vec n
    let rv = ref v
    let f = \(i: i64) -> rv[i] * 2
    let t = new [i64](n, \i -> f i)
    let mut s = eat_vec v
    for y in t do
        s = s + y
    s

@inline(never)
def in_pattern :: i64 -> i64 = \n ->
    let v = make_vec n
    match Maybe.Some (ref v) with
    | Maybe.Some r ->
        let t = new [i64](n, \i -> r[i] * 2)
        let mut s = eat_vec v
        for y in t do
            s = s + y
        s
    | Maybe.None -> 0

@inline(never)
def one_branch :: i64 -> i64 = \n ->
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> r[i] * 2)
    let mut s = if n > 0 then eat_vec v else 7
    for y in t do
        s = s + y
    s

@inline(never)
def in_capture :: i64 -> i64 = \n ->
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> r[i] * 2)
    let u = {
        let k = eat_vec v;
        new [i64](t.length, \i -> t[i] + k)
    }
    u[0] + u[n - 1]

@inline(never)
def into_block :: i64 -> i64 = \n ->
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> r[i] * 2)
    let mut s = {
        let gone = v;
        Vec.len (ref gone)
    }
    for y in t do
        s = s + y
    s

def reassigned :: i64 -> ref Vec<i64> -> i64 = \n mut r ->
    let v = make_vec n
    r = ref v
    let t = new [i64](n, \i -> r[i] * 2)
    let mut s = eat_vec v
    for y in t do
        s = s + y
    s

@inline(never)
def through_parameter :: i64 -> i64 = \n ->
    let u = make_vec n
    reassigned n (ref u)

@inline(never)
def keep_read_only :: i64 -> i64 = \n ->
    let v = make_vec n
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do
            Vec.push_mut ((Maybe.or 0 (Vec.get i (ref v))) * 2) (ref mut b);
        Vec.to_array b
    }
    let m = len_vec (ref v)
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def keep_move_after :: i64 -> i64 = \n ->
    let v = make_vec n
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do
            Vec.push_mut ((Maybe.or 0 (Vec.get i (ref v))) * 2) (ref mut b);
        Vec.to_array b
    }
    let mut total = 0
    for x in t do
        total = total + x
    let m = eat_vec v
    total + m

@inline(never)
def keep_move_other :: i64 -> i64 = \n ->
    let other = Vec.of_array [1, 2, 3]
    let v = make_vec n
    let r = ref v
    let t = new [i64](n, \i -> (Maybe.or 0 (Vec.get i r)) * 2)
    let m = eat_vec other
    let mut total = 0
    for x in t do
        total = total + x
    total + m

@inline(never)
def compared :: i64 -> i64 = \n ->
    let w = String.repeat n "ab"
    let r = ref w
    let t = new [i64](n * 2, \i -> r[i] as i64)
    let same = if w == "abab" then 1 else 0
    let mut s = 0
    for y in t do
        s = s + y
    s * 10 + same

@inline(never)
def beside :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do
        Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * k
    s

@inline(never)
def k_reads_count :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in xs do
        count = count + 1
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * count
    s

@inline(never)
def k_reads_count_cap :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.with_cap xs.length
    let mut count = 0
    for x in xs do
        count = count + 1
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * count
    s

@inline(never)
def k_reads_reassigned :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let mut m = 1
    for x in xs do
        Vec.push_mut x (ref mut b)
    m = 5
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * m
    s

@inline(never)
def weighted :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let mut largest = 0
    for x in xs do
        if x > largest then largest = x
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut above_half = 0
    for y in t do
        if y * 2 >= largest then above_half = above_half + 1
    above_half

@inline(never)
def filter_count_sum :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in xs do
        if x % 2 == 0 then
            count = count + 1
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let n = count
    let mut s = 0
    for y in t do
        s = s + y
    s * 100 + n

@inline(never)
def between_reads_body_local :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let scale = xs.length + 1
    for x in xs do
        Vec.push_mut (x * scale) (ref mut b)
    let t = Vec.to_array b
    let offset = scale + 1
    let mut s = 0
    for y in t do
        s = s + y
    s * 100 + offset

@inline(never)
def k_reads_later_local :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    for x in xs do
        Vec.push_mut x (ref mut b)
    let k = xs.length * 2
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * k
    s

@inline(never)
def reverse_dep_after_empty :: ref [i64] -> i64 = \xs ->
    let mut b = Vec.empty()
    let mut k = 0
    for x in xs do
        k = k + 1
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + (if y <= k then 1 else 0)
    k * 3 + s

@inline(never)
def rebuilt :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do
        Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let u = new [i64](t.length, \i -> t[i] * k)
    u[0] + u[3]

def scaled :: i64 -> ref [i64] -> i64 = \k values ->
    let mut s = 0
    for v in values do
        s = s + v * k
    s

@inline(never)
def passed :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do
        Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let r = scaled k (ref t)
    r + 1

@inline(never)
def mapped :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in 0 ..< n do
        count = count + 1
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let u = Array.map (\y -> y * count) (ref t)
    u[1] + u[4]

@inline(never)
def before_builder_b :: ref [i64] -> i64 = \xs ->
    let scale = xs.length + 1
    let mut b = Vec.empty()
    for x in xs do
        Vec.push_mut (x * scale) (ref mut b)
    let t = Vec.to_array b
    let offset = scale + 1
    let mut s = 0
    for y in t do
        s = s + y
    s * 100 + offset

@inline(never)
def before_builder_c :: ref [i64] -> i64 = \xs ->
    let k = xs.length * 2
    let mut b = Vec.empty()
    for x in xs do
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y * k
    s

test "GA72 fusion rejects moved owners and flat builder locals" =
    Test.equal (ref 24i64) (ref (builder_reads_moved 4))
    Test.equal (ref 24i64) (ref (comprehension_reads_moved 4))
    Test.equal (ref 24i64) (ref (alloc_in_producer 4))
    Test.equal (ref 754i64) (ref (string_reads_moved 2))
    Test.equal (ref 23i64) (ref (holder_let 4))
    Test.equal (ref 23i64) (ref (holder_pipe 4))
    Test.equal (ref 24i64) (ref (through_mutable 4))
    Test.equal (ref 24i64) (ref (in_record 4))
    Test.equal (ref 24i64) (ref (in_closure 4))
    Test.equal (ref 24i64) (ref (in_pattern 4))
    Test.equal (ref 24i64) (ref (one_branch 4))
    Test.equal (ref 18i64) (ref (in_capture 4))
    Test.equal (ref 24i64) (ref (into_block 4))
    Test.equal (ref 24i64) (ref (through_parameter 4))
    Test.equal (ref 24i64) (ref (keep_read_only 4))
    Test.equal (ref 24i64) (ref (keep_move_after 4))
    Test.equal (ref 23i64) (ref (keep_move_other 4))
    Test.equal (ref 3901i64) (ref (compared 2))
    Test.equal (ref 648i64) (ref (beside 4))
    Test.equal (ref 18i64) (ref (k_reads_count (ref [1, 2, 3])))
    Test.equal (ref 18i64) (ref (k_reads_count_cap (ref [1, 2, 3])))
    Test.equal (ref 30i64) (ref (k_reads_reassigned (ref [1, 2, 3])))
    Test.equal (ref 1i64) (ref (weighted (ref [1, 2, 3, 10])))
    Test.equal (ref 1203i64) (ref (filter_count_sum (ref [1, 2, 3, 4, 6])))
    Test.equal (ref 2405i64) (ref (between_reads_body_local (ref [1, 2, 3])))
    Test.equal (ref 36i64) (ref (k_reads_later_local (ref [1, 2, 3])))
    Test.equal (ref 16i64) (ref (reverse_dep_after_empty (ref [1, 2, 3, 4])))
    Test.equal (ref 324i64) (ref (rebuilt 4))
    Test.equal (ref 649i64) (ref (passed 4))
    Test.equal (ref 25i64) (ref (mapped 5))
    Test.equal (ref 2405i64) (ref (before_builder_b (ref [1, 2, 3])))
    Test.equal (ref 36i64) (ref (before_builder_c (ref [1, 2, 3])))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in [
        "builder_reads_moved",
        "comprehension_reads_moved",
        "alloc_in_producer",
    ] {
        let body = fn_body(&ir, name);
        let eat_pos = body
            .find("@tz.fn.Main.eat_vec")
            .unwrap_or_else(|| panic!("{name} missing eat_vec:\n{body}"));
        assert!(
            !body[eat_pos..].contains("Vec.get"),
            "{name} must NOT read Vec.get after eat_vec:\n{body}"
        );
    }
    let wasm_ir = emit_test_ir(source, true, llvm::Allocator::Host, false);
    for name in [
        "k_reads_count",
        "k_reads_count_cap",
        "k_reads_reassigned",
        "weighted",
        "filter_count_sum",
        "k_reads_later_local",
    ] {
        let body = fn_body(&ir, name);
        assert!(
            body.contains("Vec.to_array"),
            "native {name} must NOT fuse:\n{body}"
        );
        let wasm_body = fn_body(&wasm_ir, name);
        assert!(
            wasm_body.contains("Vec.to_array"),
            "wasm {name} must NOT fuse:\n{wasm_body}"
        );
    }
    for name in ["keep_read_only", "keep_move_after"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("Vec.push_mut") && !body.contains("Vec.to_array"),
            "{name} must stay fused:\n{body}"
        );
    }
    let other_body = fn_body(&ir, "keep_move_other");
    assert!(
        other_body.contains("@tz.builtin.$wasm.__heap_fits."),
        "keep_move_other must stay fused:\n{other_body}"
    );
    let compared_body = fn_body(&ir, "compared");
    assert!(
        !compared_body.contains("@tz.alloc("),
        "compared must stay fused without @tz.alloc(:\n{compared_body}"
    );
    for name in ["beside", "between_reads_body_local"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("Vec.push_mut") && !body.contains("Vec.to_array"),
            "{name} must stay fused:\n{body}"
        );
    }
    for name in ["before_builder_b", "before_builder_c"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("Vec.to_array"),
            "{name} must stay fused:\n{body}"
        );
    }
    run_all_modes(source);
}

#[test]
fn gb18_pipe_argument_order_keeps_fusion() {
    let source = r#"
def below :: i64 -> ref [i64] -> [i64] = \limit xs ->
    let mut b = Vec.empty()
    for x in xs do
        if x < limit then Vec.push_mut x (ref mut b)
    Vec.to_array b

@inline(never)
def piped :: ref [i64] -> i64 -> i64 = \xs k ->
    let t = xs |> below (k * 2)
    let mut s = 0
    for y in t do
        s = s + y
    s

test "GB18 pipe with pure partial argument stays fused" =
    let xs = [5, 6, 7]
    Test.equal (ref 5i64) (ref (piped (ref xs) 3))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let body = fn_body(&ir, "piped");
    assert!(
        !body.contains("@tz.alloc("),
        "piped must stay fused without @tz.alloc(:\n{body}"
    );
    run_all_modes(source);
}

#[test]
fn ga90_fusion_respects_casts_and_forwarding_types() {
    let source = r#"
@inline(never)
def idx_u8 :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[(i as i8u) as i64]
    s

@inline(never)
def idx_u8_single_cast :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[i as i8u]
    s

@inline(never)
def idx_u8_builder :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for i in 0 ..< n do
        Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[(i as i8u) as i64]
    s

@inline(never)
def len_cast_loop :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for i in 0 ..< ((t.length as i8u) as i64) do
        s = s + t[i]
    s

@inline(never)
def len_cast_alias :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let lim = (t.length as i8u) as i64
    let mut s = 0
    for i in 0 ..< lim do
        s = s + t[i]
    s

@inline(never)
def len_cast_after :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for x in t do
        s = s + x
    let _ = s
    (t.length as i8u) as i64

@inline(never)
def len_cast_i32_after :: i64 -> i32 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for x in t do
        s = s + x
    let _ = s
    t.length as i32

@inline(never)
def len_cast_i32_loop :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for i in 0 ..< (t.length as i32) do
        s = s + t[i]
    s

@inline(never)
def new_len_cast :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let u = new [i64]((t.length as i8u) as i64, \i -> t[i])
    u.length

@inline(never)
def new_idx_cast :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let u = new [i64](t.length, \i -> t[(i as i8u) as i64])
    u[n - 1]

@inline(never)
def mean_f64 :: i64 -> f64 = \n ->
    let t = new [f64](n, \i -> (i as f64) + 0.5)
    let mut s = 0.0
    for x in t do
        s = s + x
    s / (t.length as f64)

def mean_fn :: ref [f64] -> f64 = \t ->
    let mut s = 0.0
    for x in t do
        s = s + x
    s / (t.length as f64)

@inline(never)
def mean_via_fn :: i64 -> f64 = \n ->
    let t = new [f64](n, \i -> (i as f64) + 0.5)
    mean_fn (ref t)

@inline(never)
def mean_array_map :: unit -> f64 = \() ->
    let xs = [1i64, 2, 3, 4]
    let ys = Array.map (\x -> (x as f64) * 2.0) (ref xs)
    mean_fn (ref ys)

def scaled :: i64 -> ref [i64] -> i64 = \k xs ->
    let mut s = 0
    for x in xs do
        s = s + x * k
    s

def narrow :: i64 -> ref [i64] -> i64 = \k xs -> scaled ((k as i8) as i64) xs
def widened :: i32 -> ref [i64] -> i64 = \k xs -> scaled (k as i64) xs
def by_ref :: ref i64 -> ref [i64] -> i64 = \k xs -> scaled (deref k) xs

@inline(never)
def call_narrow :: i64 -> i64 = \k ->
    let t = new [i64](3, \i -> i + 1)
    narrow k (ref t)

@inline(never)
def call_narrow_pipe :: i64 -> i64 = \k ->
    new [i64](3, \i -> i + 1) |> narrow k

@inline(never)
def call_widened :: i64 -> i64 = \k ->
    let t = new [i64](3, \i -> i + 1)
    widened (k as i32) (ref t)

@inline(never)
def call_by_ref :: i64 -> i64 = \k ->
    let t = new [i64](3, \i -> i + 1)
    by_ref (ref k) (ref t)

def multiples :: i64 -> i64 -> [i64] = \n k -> new [i64](n, \i -> i * k)
def narrow_multiples :: i64 -> i64 -> [i64] = \n k -> multiples n ((k as i8) as i64)
def squares :: i64 -> [i64] = \n -> new [i64](n, \i -> i * i)
def few_squares :: i64 -> [i64] = \n -> squares ((n as i8u) as i64)

@inline(never)
def call_narrow_multiples :: i64 -> i64 -> i64 = \n k ->
    let t = narrow_multiples n k
    let mut s = 0
    for x in t do
        s = s + x
    s

@inline(never)
def call_few_squares :: i64 -> i64 = \n ->
    let t = few_squares n
    let mut s = 0
    for x in t do
        s = s + x
    s

// Kept fusion functions
def pass :: i64 -> ref [i64] -> i64 = \k xs -> scaled k xs
@inline(never)
def forwarded :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i + 1)
    let sum = pass n (ref t)
    sum

def lend :: i64 -> own [i64] -> i64 = \k xs -> scaled k xs
@inline(never)
def owned :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i + 1)
    let sum = lend n t
    sum

def scaled_ref :: ref i64 -> ref [i64] -> i64 = \k xs ->
    let mut s = 0
    for x in xs do
        s = s + x * deref k
    s
def relay :: ref i64 -> ref [i64] -> i64 = \k xs -> scaled_ref k xs
@inline(never)
def relayed :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i + 1)
    let sum = relay (ref n) (ref t)
    sum

test "GA90 casts and forwarding wrapper types" =
    Test.equal (ref 33586i64) (ref (idx_u8 300))
    Test.equal (ref 33586i64) (ref (idx_u8_single_cast 300))
    Test.equal (ref 33586i64) (ref (idx_u8_builder 300))
    Test.equal (ref 946i64) (ref (len_cast_loop 300))
    Test.equal (ref 946i64) (ref (len_cast_alias 300))
    Test.equal (ref 44i64) (ref (len_cast_after 300))
    Test.equal (ref 300i32) (ref (len_cast_i32_after 300))
    Test.equal (ref 44850i64) (ref (len_cast_i32_loop 300))
    Test.equal (ref 44i64) (ref (new_len_cast 300))
    Test.equal (ref 43i64) (ref (new_idx_cast 300))
    Test.equal (ref 2.5) (ref (mean_f64 5))
    Test.equal (ref 2.5) (ref (mean_via_fn 5))
    Test.equal (ref 5.0) (ref (mean_array_map ()))
    Test.equal (ref 6i64) (ref (call_narrow 257))
    Test.equal (ref 6i64) (ref (call_narrow_pipe 257))
    Test.equal (ref 42i64) (ref (call_widened 7))
    Test.equal (ref 42i64) (ref (call_by_ref 7))
    Test.equal (ref 6i64) (ref (call_narrow_multiples 4 257))
    Test.equal (ref 14i64) (ref (call_few_squares 260))
    Test.equal (ref 75i64) (ref (forwarded 5))
    Test.equal (ref 75i64) (ref (owned 5))
    Test.equal (ref 75i64) (ref (relayed 5))
"#;
    let trap_source = r#"
@inline(never)
def idx_i8_trap :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[(i as i8) as i64]
    s

@inline(never)
def init_cast_trap :: i64 -> i64 = \n ->
    let r = new [i64](n, \i -> i)
    let v = ref r
    let t = new [i64](r.length, \i -> v[(i as i8) as i64])
    let mut s = 0
    for x in t do
        if x == 4 then break
        s = s + x
    s

test "GA90 cast traps preserved" =
    let a = Domain.run (\() -> idx_i8_trap 300)
    match a with
    | Result.Error _ -> ()
    | Result.Ok v -> Test.equal (ref (-1i64)) (ref v)
    let b = Domain.run (\() -> init_cast_trap 200)
    match b with
    | Result.Error _ -> ()
    | Result.Ok v -> Test.equal (ref (-1i64)) (ref v)
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in ["mean_f64", "forwarded", "owned", "relayed"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("@tz.alloc("),
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(source);
    run_native_modes(trap_source);
}

#[test]
fn ga92_fusion_reference_elements_and_loan_carrying_new() {
    let source = r#"
record Item { id: i64, price: i64 }
record User { name: string }
record Point { x: i64, y: i64 }
record View {r} { cell: ref {r} i64, index: i64 }

@inline(never)
def picked_for :: i64 -> i64 = \n ->
    let items = new [Item](n, \i -> Item { id: i, price: (i + 1) * 10 })
    let r = ref items
    let picked = new [ref Item](n, \i -> ref r[n - 1 - i])
    let mut total = 0
    for it in picked do
        total = total + it.price
    total

@inline(never)
def ref_i64_array :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i + 1)
    let r = ref xs
    let refs = new [ref i64](n, \i -> ref r[i])
    let mut s = 0
    for p in refs do
        s = s + deref p
    s

@inline(never)
def ref_i64_list :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i + 1)
    let r = ref xs
    let refs = new [| ref i64 |](n, \i -> ref r[i])
    let mut s = 0
    for p in refs do
        s = s + deref p
    s

@inline(never)
def ref_string_array :: i64 -> i64 = \n ->
    let ss = new [string](n, \_ -> "12345678901234567890")
    let r = ref ss
    let refs = new [ref string](n, \i -> ref r[i])
    let mut s = 0
    for w in refs do
        s = s + w.length
    s

@inline(never)
def ref_vec_array :: i64 -> i64 = \n ->
    let vs = new [Vec<i64>](n, \_ -> Vec.of_array [1, 2])
    let r = ref vs
    let refs = new [ref Vec<i64>](n, \i -> ref r[i])
    let mut s = 0
    for v in refs do
        s = s + v.length
    s

@inline(never)
def push_mut_refs :: i64 -> i64 = \n ->
    let items = new [Item](n, \i -> Item { id: i, price: (i + 1) * 10 })
    let r = ref items
    let mut b = Vec.empty()
    for i in 0 ..< n do
        if i % 2 == 0 then
            Vec.push_mut (ref r[i]) (ref mut b)
    let picked = Vec.to_array b
    let mut total = 0
    for it in picked do
        total = total + it.price
    total

@inline(never)
def map_ref_names :: i64 -> i64 = \n ->
    let users = new [User](n, \_ -> User { name: "abcdef" })
    let names = Array.map (\u -> ref u.name) (ref users)
    let mut total = 0
    for name in names do
        total = total + name.length
    total

@inline(never)
def map_same_refs :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i + 1)
    let same = \v -> v
    let refs = Array.map same (ref xs)
    let mut total = 0
    for p in refs do
        total = total + deref p
    total

@inline(never)
def filter_refs :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i + 1)
    let r = ref xs
    let refs = new [ref i64](n, \i -> ref r[i])
    let big = Array.filter (\p -> deref p > 3) (ref refs)
    let mut total = 0
    for p in big do
        total = total + deref p
    total

@inline(never)
def fold_picked :: i64 -> i64 = \n ->
    let items = new [Item](n, \i -> Item { id: i, price: (i + 1) * 10 })
    let r = ref items
    let picked = new [ref Item](n, \i -> ref r[n - 1 - i])
    picked |> Array.fold (\sum it -> sum + it.price) 0

@inline(never)
def collect_refs_direct :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let refs = new [ref i64](t.length, \i -> ref r[i])
    deref refs[0] * 1000 + deref refs[n - 1]

def cells :: ref [i64] -> [ref i64] = \xs -> new [ref i64](xs.length, \i -> ref xs[i])
@inline(never)
def collect_refs_fn :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let refs = cells (ref t)
    deref refs[0] * 1000 + deref refs[n - 1]

@inline(never)
def collect_field_refs :: i64 -> i64 = \n ->
    let points = new [Point](n, \i -> Point { x: (i + 1) * 10, y: i })
    let p = ref points
    let refs = new [ref i64](points.length, \i -> ref p[i].x)
    deref refs[0] * 1000 + deref refs[n - 1]

def x_of :: ref Point -> ref i64 = \point -> ref point.x
@inline(never)
def collect_x_of :: i64 -> i64 = \n ->
    let points = new [Point](n, \i -> Point { x: (i + 1) * 10, y: i })
    let p = ref points
    let refs = new [ref i64](points.length, \i -> x_of (ref p[i]))
    deref refs[0] * 1000 + deref refs[n - 1]

def reader :: ref i64 -> (unit -> i64) = \p -> (\() -> deref p)
@inline(never)
def collect_closures :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let fns = new [unit -> i64](t.length, \i -> reader (ref r[i]))
    fns[0] () * 1000 + fns[n - 1] ()

@inline(never)
def collect_containers :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let pairs = new [(i64 * ref i64)](t.length, \i -> (i, ref r[i]))
    let views = new [View](t.length, \i -> View { cell: ref r[i], index: i })
    let opts = new [Maybe<ref i64>](t.length, \i -> Maybe.Some (ref r[i]))
    let arrs = new [[ref i64]](t.length, \i -> [ref r[i]])
    let (_, p0) = pairs[0]
    let (_, p1) = pairs[n - 1]
    let o0 = match opts[0] with | Maybe.Some p -> deref p | Maybe.None -> 0
    let o1 = match opts[n - 1] with | Maybe.Some p -> deref p | Maybe.None -> 0
    let a = deref p0 * 1000 + deref p1
    let b = deref views[0].cell * 1000 + deref views[n - 1].cell
    let c = o0 * 1000 + o1
    let d = deref arrs[0][0] * 1000 + deref arrs[n - 1][0]
    if a == b && b == c && c == d then a else -1

@inline(never)
def collect_mapped_field_refs :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i + 1)
    let points = Array.map (\v -> Point { x: v * v, y: v }) (ref xs)
    let p = ref points
    let refs = new [ref i64](points.length, \i -> ref p[i].x)
    deref refs[0] * 1000 + deref refs[n - 1]

// Kept fusion functions
@inline(never)
def last_first :: i64 -> i64 = \n ->
    let items = new [Item](n, \i -> Item { id: i, price: (i + 1) * 10 })
    let r = ref items
    let picked = new [ref Item](n, \i -> ref r[n - 1 - i])
    let mut total = 0
    for it in picked do
        total = total + it.price
    total

@inline(never)
def chain :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let refs = new [ref i64](t.length, \i -> ref r[i])
    let mut s = 0
    for p in refs do
        s = s + deref p
    s

@inline(never)
def reads :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let u = new [i64](t.length, \i -> deref (ref r[i]) + 1)
    u[0] * 1000 + u[n - 1]

@inline(never)
def pairs :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> (i + 1) * 10)
    let r = ref t
    let u = new [(i64 * i64)](t.length, \i -> (i, r[i]))
    let (a, b) = u[n - 1]
    a * 1000 + b

test "GA92 reference elements and loan-carrying NewArray" =
    Test.equal (ref 150i64) (ref (picked_for 5))
    Test.equal (ref 15i64) (ref (ref_i64_array 5))
    Test.equal (ref 15i64) (ref (ref_i64_list 5))
    Test.equal (ref 100i64) (ref (ref_string_array 5))
    Test.equal (ref 10i64) (ref (ref_vec_array 5))
    Test.equal (ref 90i64) (ref (push_mut_refs 5))
    Test.equal (ref 30i64) (ref (map_ref_names 5))
    Test.equal (ref 15i64) (ref (map_same_refs 5))
    Test.equal (ref 9i64) (ref (filter_refs 5))
    Test.equal (ref 150i64) (ref (fold_picked 5))
    Test.equal (ref 10050i64) (ref (collect_refs_direct 5))
    Test.equal (ref 10050i64) (ref (collect_refs_fn 5))
    Test.equal (ref 10050i64) (ref (collect_field_refs 5))
    Test.equal (ref 10050i64) (ref (collect_x_of 5))
    Test.equal (ref 10050i64) (ref (collect_closures 5))
    Test.equal (ref 10050i64) (ref (collect_containers 5))
    Test.equal (ref 1025i64) (ref (collect_mapped_field_refs 5))
    Test.equal (ref 150i64) (ref (last_first 5))
    Test.equal (ref 150i64) (ref (chain 5))
    Test.equal (ref 11051i64) (ref (reads 5))
    Test.equal (ref 4050i64) (ref (pairs 5))
"#;
    let isolated_builder = r#"
@inline(never)
def builder_collect_refs :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for i in 0 ..< n do
        Vec.push_mut ((i + 1) * 10) (ref mut b)
    let t = Vec.to_array b
    let r = ref t
    let refs = new [ref i64](t.length, \i -> ref r[i])
    deref refs[0] * 1000 + deref refs[n - 1]

test "GA92 isolated builder collecting refs" =
    Test.equal (ref 10050i64) (ref (builder_collect_refs 5))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    assert_eq!(
        fn_body(&ir, "last_first").matches("@tz.alloc(").count(),
        1,
        "last_first should allocate only items:\n{}",
        fn_body(&ir, "last_first")
    );
    for name in ["chain", "reads", "pairs"] {
        let body = fn_body(&ir, name);
        assert_eq!(
            body.matches("@tz.alloc(").count(),
            0,
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(source);
    run_all_modes(isolated_builder);
}

#[test]
fn gb86_fusion_preserves_drop_timing() {
    let source = r#"
record Config { scale: i64, cache: Arc<[i64]> }

@inline(never)
def nested :: i64 -> i64 = \n ->
    let rc = Rc.new 100i64
    let t = new [i64](n, \i -> i)
    let r = {
        let mut s = 0;
        for v in t do s = s + v;
        let mine = Rc.share (ref rc);
        s + deref (Rc.get (ref mine))
    }
    r * 10 + Rc.strong_count (ref rc)

@inline(never)
def captured :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64](n, \i -> i * config.scale)
    let mut s = 0
    for v in t do
        s = s + v
    s * 10 + Arc.strong_count (ref cache)

@inline(never)
def rebuilt :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64](n, \i -> i + 1)
    let u = new [i64](t.length, \i -> t[i] * config.scale)
    u[3] * 10 + Arc.strong_count (ref cache)

def evens :: own Config -> i64 -> [i64] = \config n ->
    let mut b = Vec.empty()
    for i in 0 ..< n do
        if i % 2 == 0 then Vec.push_mut (i * config.scale) (ref mut b)
    Vec.to_array b

@inline(never)
def taken :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = evens config n
    let mut s = 0
    for v in t do
        s = s + v
    s * 10 + Arc.strong_count (ref cache)

def scaled :: own Config -> ref [i64] -> i64 = \config values ->
    let mut s = 0
    for v in values do
        s = s + v
    s * config.scale

@inline(never)
def lent :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64](n, \i -> i)
    let s = scaled config (ref t)
    s * 10 + Arc.strong_count (ref cache)

def tripled :: i64 -> own Config -> [i64] = \n config ->
    let scale = config.scale
    new [i64](n, \i -> i * scale)

def sum :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do
        s = s + v
    s

@inline(never)
def piped :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let s = config |> tripled n |> sum
    s * 10 + Arc.strong_count (ref cache)

@inline(never)
def mapped :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let xs = [1i64, 2, n]
    let t = Array.map (\x -> x * config.scale) (ref xs)
    let mut s = 0
    for v in t do
        s = s + v
    s * 10 + Arc.strong_count (ref cache)

def added :: ref Rc<i64> -> ref [i64] -> i64 = \rc values ->
    let mut s = 0
    for v in values do
        s = s + v
    let mine = Rc.share rc
    s + deref (Rc.get (ref mine))

@inline(never)
def unwrapped :: i64 -> i64 = \n ->
    let rc = Rc.new 100i64
    let t = new [i64](n, \i -> i)
    let r = added (ref rc) (ref t)
    match Rc.try_unwrap rc with
    | Ok v -> r * 10 + v
    | Error _ -> -1

@inline(never)
def outer :: i64 -> i64 = \n ->
    let rc = Rc.new 100i64
    let mut b = Vec.empty()
    for x in 0 ..< n do
        Vec.push_mut x (ref mut b)
    let names = new [i64](n, \i -> i + 7)
    let t = Vec.to_array b
    let r = added (ref rc) (ref t)
    let other = new [i64](n, \i -> i + 1000)
    r + names[2] + other[1] * 10000

// Kept fusion functions
def doubled_small :: i64 -> [i64] = \n ->
    let work = new [i64](n + 1, \i -> i + n)
    new [i64](n, \i -> work[i] * 2)

@inline(never)
def made :: i64 -> i64 = \n ->
    let t = doubled_small n
    let mut s = 0
    for v in t do
        s = s + v
    s + 1

def last_added :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do
        s = s + v
    let work = new [i64](values.length, \i -> i + s)
    s + work[1]

@inline(never)
def read :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let r = last_added (ref t)
    r + 1

def total_of :: (i64 -> i64) -> ref [i64] -> i64 = \f values ->
    let mapped_xs = Array.map f values
    let mut s = 0
    for v in mapped_xs do
        s = s + v
    s

@inline(never)
def lambda :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> i)
    let k = n + 1
    total_of (\x -> x * k) (ref xs)

test "GB86 observable drops and kept fusions" =
    Test.equal (ref 1101i64) (ref (nested 5))
    Test.equal (ref 181i64) (ref (captured 4))
    Test.equal (ref 121i64) (ref (rebuilt 4))
    Test.equal (ref 181i64) (ref (taken 5))
    Test.equal (ref 301i64) (ref (lent 5))
    Test.equal (ref 301i64) (ref (piped 5))
    Test.equal (ref 211i64) (ref (mapped 4))
    Test.equal (ref 1200i64) (ref (unwrapped 5))
    Test.equal (ref 10010119i64) (ref (outer 5))
    Test.equal (ref 71i64) (ref (made 5))
    Test.equal (ref 22i64) (ref (read 5))
    Test.equal (ref 60i64) (ref (lambda 5))
"#;
    let memory_source = r#"
def total_work :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do
        s = s + v
    let work = new [i64](1200000, \i -> i + s)
    s + work[5]

@inline(never)
def reads :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let r = total_work (ref t)
    let other = new [i64](1200000, \i -> i + r)
    r + other[7]

def doubled_work :: i64 -> [i64] = \n ->
    let work = new [i64](1200000, \i -> i + n)
    new [i64](n, \i -> work[i] * 2)

@inline(never)
def makes :: i64 -> i64 = \n ->
    let t = doubled_work n
    let mut s = 0
    for v in t do
        s = s + v
    let other = new [i64](1200000, \i -> i + s)
    s + other[7]

def lows :: i64 -> [i8] = \n ->
    let work = new [i64](n, \i -> i % 100)
    new [i8](n, \i -> work[i] as i8)

@inline(never)
def copied :: i64 -> i64 = \n ->
    let t = lows n
    let u = new [i64](t.length, \i -> (t[i] as i64) * 2)
    u[7]

test "GB86 wasm limited heap releases memory-only drops before alloc" =
    Test.equal (ref 57i64) (ref (reads 5))
    Test.equal (ref 147i64) (ref (makes 5))
    Test.equal (ref 14i64) (ref (copied 1200000))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in ["made", "read", "lambda"] {
        let body = fn_body(&ir, name);
        let alloc_lines = body.lines().filter(|l| l.contains("@tz.alloc(")).count();
        assert_eq!(
            alloc_lines, 1,
            "{name} must keep fusion with exactly 1 @tz.alloc( line:\n{body}"
        );
    }
    run_all_modes(source);
    run_all_modes(memory_source);
}

#[test]
fn gc26_fusion_borrowed_length_and_capture_order() {
    let source = r#"
def next_ref :: ref i64 -> i64 = \n -> deref n + 1

@inline(never)
def fmt_sum_and_len :: i64 -> string = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for y in t do
        s = s + y
    $"{s} {t.length}"

@inline(never)
def ref_len :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for y in t do
        s = s + y
    s + next_ref (ref t.length)

@inline(never)
def auto_ref :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for y in t do
        s = s + y
    s + next_ref t.length

@inline(never)
def literal_ref :: i64 -> i64 = \first ->
    let t = new [i64](5, \i -> i)
    let mut s = first
    for y in t do
        s = s + y
    s + next_ref (ref t.length)

@inline(never)
def between_ref :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    let k = next_ref (ref t.length)
    let mut s = 0
    for y in t do
        s = s + y
    s + k

@inline(never)
def position_ref :: i64 -> i64 = \n ->
    let sizes = [4, 5, 6]
    let t = new [i64](n, \i -> i)
    let mut s = 0
    for y in t do
        s = s + y
    let at = match Array.index_of (ref t.length) (ref sizes) with
        | Some k -> k
        | None -> -1
    s * 10 + at

@inline(never)
def map_fmt_sum_and_len :: unit -> string = \() ->
    let xs = [1i64, 2, 3, 4]
    let ys = Array.map (\x -> x * 3) (ref xs)
    let s = Array.sum (ref ys)
    $"{s} {ys.length}"

def read_len :: ref [i64] -> ref mut i64 -> i64 = \data pos ->
    let n = data[deref pos]
    deref pos = deref pos + 1
    n

@inline(never)
def prefixed :: ref [i64] -> i64 = \data ->
    let mut pos = 0
    let t = new [i64](read_len data (ref mut pos), \i -> data[pos + i])
    let mut s = 0
    for y in t do
        s = s + y
    s

@inline(never)
def captured_after_count :: i64 -> i64 = \n ->
    let mut k = 1
    let t = new [i64]({ k = k + 1; n }, \i -> i + k)
    let mut s = 0
    for y in t do
        s = s + y
    s

test "GC26 borrowed t.length and count-before-capture evaluation order" =
    Test.equal (ref "10 5") (ref (fmt_sum_and_len 5))
    Test.equal (ref 16i64) (ref (ref_len 5))
    Test.equal (ref 16i64) (ref (auto_ref 5))
    Test.equal (ref 16i64) (ref (literal_ref 0))
    Test.equal (ref 16i64) (ref (between_ref 5))
    Test.equal (ref 101i64) (ref (position_ref 5))
    Test.equal (ref "30 4") (ref (map_fmt_sum_and_len ()))
    Test.equal (ref 60i64) (ref (prefixed (ref [3i64, 10, 20, 30])))
    Test.equal (ref 9i64) (ref (captured_after_count 3))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    for name in [
        "fmt_sum_and_len",
        "ref_len",
        "auto_ref",
        "literal_ref",
        "between_ref",
        "position_ref",
        "map_fmt_sum_and_len",
        "prefixed",
        "captured_after_count",
    ] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("@tz.alloc("),
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(source);
}

#[test]
fn gb85_top_level_ref_fuses_and_nested_ref_does_not() {
    let source = r#"
record Row { id: i64, items: [i64] }
def load :: i64 -> Row = \n -> Row { id: n, items: Array.init 40 (\i -> n + i) }
def items_of :: ref Row -> ref [i64] = \row -> ref row.items
def make_items :: i64 -> [i64] = \n -> Array.init 40 (\i -> n + i)

@inline(never)
def fuse_top_level_ref :: i64 -> i64 = \n ->
    Array.map (\x -> x + 1) (ref (make_items n)) |> Array.fold (\sum x -> sum + x) 0

@inline(never)
def no_fuse_nested_ref :: i64 -> i64 = \n ->
    Array.map (\x -> x + 1) (items_of (ref (load n))) |> Array.fold (\sum x -> sum + x) 0

test "GB85 top-level ref fuses and nested ref preserves temporary lifetime" =
    Test.equal (ref 1020i64) (ref (fuse_top_level_ref 5))
    Test.equal (ref 1020i64) (ref (no_fuse_nested_ref 5))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let top_body = fn_body(&ir, "fuse_top_level_ref");
    assert!(
        !top_body.contains("@tz.alloc("),
        "fuse_top_level_ref must stay fused without @tz.alloc(:\n{top_body}"
    );
    let nested_body = fn_body(&ir, "no_fuse_nested_ref");
    assert!(
        nested_body.contains("@tz.fn.Array.map") || nested_body.contains("@tz.fn.Main.items_of"),
        "no_fuse_nested_ref must not fuse across nested ref temporary:\n{nested_body}"
    );
    run_all_modes(source);
}

#[test]
fn ga73_exits_and_early_exit_writes_preserve_semantics_and_keep_safe_fusion() {
    let value_source = r#"
@inline(never)
def between_return_vs_prod_return :: i64 -> i64
fn between_return_vs_prod_return n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    if n > 3 then return -2
    let mut total = 0
    for x in t do total = total + x
    total

@inline(never)
def prod_return_vs_consumer_return :: i64 -> i64
fn prod_return_vs_consumer_return n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    for x in t do {
        if x == 0 then return 7
    }
    0

@inline(never)
def prod_return_vs_consumer_break :: i64 -> i64
fn prod_return_vs_consumer_break n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    let mut found = 100
    for x in t do {
        if x == 0 then {
            found = x;
            break
        }
    }
    found

@inline(never)
def break_skips_last :: i64 -> i64
fn break_skips_last n =
    let mut last = -1
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            last = i;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    let mut found = -1
    for x in t do {
        if x == 2 then {
            found = x;
            break
        }
    }
    found * 100 + last

@inline(never)
def break_skips_last_flat :: i64 -> i64
fn break_skips_last_flat n =
    let mut last = -1
    let mut b = Vec.empty()
    for i in 0 ..< n do {
        last = i;
        Vec.push_mut i (ref mut b)
    }
    let t = Vec.to_array b
    let mut found = -1
    for x in t do {
        if x == 2 then {
            found = x;
            break
        }
    }
    found * 100 + last

@inline(never)
def count_rejected_then_find :: ref [i64] -> i64
fn count_rejected_then_find xs =
    let mut skipped = 0
    let evens = {
        let mut b = Vec.empty();
        for x in xs do {
            if x % 2 == 0 then Vec.push_mut x (ref mut b) else skipped = skipped + 1
        };
        Vec.to_array b
    }
    let mut first_big = -1
    for e in evens do {
        if e > 10 then {
            first_big = e;
            break
        }
    }
    first_big * 1000 + skipped

@inline(never)
def kept :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in 0 ..< n do
        if x % 2 == 0 then
            count = count + 1
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut first = -1
    for y in t do
        if y > 3 then
            first = y
            break
    first * 100 + count

@inline(never)
def rounds :: i64 -> i64 = \n ->
    let mut total = 7
    for _round in 0 ..< 3 do
        let mut b = Vec.empty()
        for x in 0 ..< n do
            Vec.push_mut x (ref mut b)
        if n > 3 then break
        let t = Vec.to_array b
        if n > 2 then return -1
        let mut s = 0
        for y in t do
            s = s + y
        total = total + s
    total

@inline(never)
def k_bound_continue :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut pos = 0
    for x in 0 ..< n do
        Vec.push_mut (x + pos * 10) (ref mut b)
        pos = pos + 1
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        for _j in 0 ..< { if y % 2 == 1 then continue; 1 } do
            s = s + y
    s

@inline(never)
def k_bound_break_panic :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    Vec.push_mut 7 (ref mut b)
    for x in 0 ..< n do
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        for _j in 0 ..< { if y == 3 then break; 1 } do
            s = s + y
    s

test "GA73 producer/consumer exits and early-exit writes" =
    Test.equal (ref (-1i64)) (ref (between_return_vs_prod_return 5))
    Test.equal (ref (-1i64)) (ref (prod_return_vs_consumer_return 5))
    Test.equal (ref (-1i64)) (ref (prod_return_vs_consumer_break 5))
    Test.equal (ref 204i64) (ref (break_skips_last 5))
    Test.equal (ref 204i64) (ref (break_skips_last_flat 5))
    Test.equal (ref 12004i64) (ref (count_rejected_then_find (ref [1, 12, 3, 5, 7, 20])))
    Test.equal (ref 405i64) (ref (kept 9))
    Test.equal (ref 7i64) (ref (rounds 4))
    Test.equal (ref 66i64) (ref (k_bound_continue 5))
    Test.equal (ref 10i64) (ref (k_bound_break_panic 5))
"#;
    let ir_native = emit_test_ir(value_source, false, llvm::Allocator::Counting, false);
    let ir_wasm_host = emit_test_ir(value_source, true, llvm::Allocator::Host, false);
    for name in [
        "between_return_vs_prod_return",
        "prod_return_vs_consumer_return",
        "prod_return_vs_consumer_break",
        "break_skips_last",
        "break_skips_last_flat",
        "kept",
        "rounds",
    ] {
        assert!(
            fn_body(&ir_native, name).contains("Vec.to_array"),
            "native {name} must reject fusion"
        );
        assert!(
            fn_body(&ir_wasm_host, name).contains("Vec.to_array"),
            "wasm host {name} must reject fusion"
        );
    }
    run_all_modes(value_source);

    let trap_source = r#"
@inline(never)
def between_return_over_trap :: i64 -> i64 -> i64
fn between_return_over_trap n d =
    let t = new [i64](n, \_i -> 100 / d)
    if d == 0 then return -1
    let mut total = 0
    for x in t do total = total + x
    total

@inline(never)
def between_continue_over_trap :: i64 -> i64 -> i64
fn between_continue_over_trap n d =
    let mut acc = 0
    for _round in 0 ..< 2 do {
        let t = new [i64](n, \_i -> 100 / d);
        if d == 0 then continue;
        let mut total = 0;
        for x in t do total = total + x;
        acc = acc + total
    }
    acc

@inline(never)
def between_break_over_trap :: i64 -> i64 -> i64
fn between_break_over_trap n d =
    let mut acc = 0
    for _round in 0 ..< 2 do {
        let t = new [i64](n, \_i -> 100 / d);
        if d == 0 then break;
        let mut total = 0;
        for x in t do total = total + x;
        acc = acc + total
    }
    acc

@inline(never)
def between_range_bound_return :: i64 -> i64 -> i64
fn between_range_bound_return n d =
    let t = new [i64](n, \_i -> 100 / d)
    let mut steps = 0
    for _j in 0 ..< (if d == 0 then return -1 else 2) do steps = steps + 1
    let mut total = 0
    for x in t do total = total + x
    total + steps

@inline(never)
def neg_len_between_return :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i)
    if n < 0 then return 0
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def k_bound_return_trap :: unit -> i64 = \() ->
    let t = new [i64](5, \i -> 100 / (4 - i))
    let mut s = 0
    for y in t do
        for _j in 0 ..< (if s > 3 then return s else 1) do
            s = s + y
    s

@inline(never)
def k_bound_break_finish_trap :: unit -> i64 = \() ->
    let t = new [i64](5, \i -> 100 / (4 - i))
    let mut s = 0
    for y in t do
        for _j in 0 ..< { if y > 30 then break; 1 } do
            s = s + y
    s

@inline(never)
def k_bound_break_start_trap :: unit -> i64 = \() ->
    let t = new [i64](5, \i -> 100 / (4 - i))
    let mut s = 0
    for y in t do
        for _j in { if y > 30 then break; 0 } ..< 1 do
            s = s + y
    s

test "GA73 trap preservation across intervening and range-bound exits" =
    Test.equal (ref 60i64) (ref (between_return_over_trap 3 5))
    Test.equal (ref 62i64) (ref (between_range_bound_return 3 5))
    match Domain.run (\() -> between_return_over_trap 3 0) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> between_continue_over_trap 3 0) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> between_break_over_trap 3 0) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> between_range_bound_return 3 0) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> neg_len_between_return (-1)) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> k_bound_return_trap ()) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> k_bound_break_finish_trap ()) with | Result.Error _ -> () | Result.Ok _ -> assert false
    match Domain.run (\() -> k_bound_break_start_trap ()) with | Result.Error _ -> () | Result.Ok _ -> assert false
"#;
    run_native_modes(trap_source);

    let ir_source = r#"
@inline(never)
def between_return_over_trap :: i64 -> i64 -> i64
fn between_return_over_trap n d =
    let t = new [i64](n, \_i -> 100 / d)
    if d == 0 then return -1
    let mut total = 0
    for x in t do total = total + x
    total

@inline(never)
def guard_after_map :: ref [i64] -> i64
fn guard_after_map xs =
    let t = Array.map (\x -> 100 / x) xs
    if xs.length == 3 then return -1
    Array.sum t

@inline(never)
def pipe_init_return :: ref [i64] -> i64
fn pipe_init_return xs =
    Array.map (\x -> 100 / x) xs |> Array.fold (\acc x -> acc + x) (if xs.length == 3 then return -1 else 0)

@inline(never)
def between_range_bound_return :: i64 -> i64 -> i64
fn between_range_bound_return n d =
    let t = new [i64](n, \_i -> 100 / d)
    let mut steps = 0
    for _j in 0 ..< (if d == 0 then return -1 else 2) do steps = steps + 1
    let mut total = 0
    for x in t do total = total + x
    total + steps

@inline(never)
def between_bias_no_exit :: i64 -> i64 -> i64
fn between_bias_no_exit n d =
    let t = new [i64](n, \_i -> 100 / d)
    let bias = if d == 0 then -1 else 0
    let mut total = 0
    for x in t do total = total + x
    total + bias

@inline(never)
def break_no_assign :: i64 -> i64 = \n ->
    let last = n - 1
    let mut b = Vec.empty()
    for i in 0 ..< n do Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut found = -1
    for x in t do
        if x == 2 then
            found = x
            break
    found * 100 + last

@inline(never)
def no_break_with_assign :: i64 -> i64 = \n ->
    let mut last = -1
    let mut b = Vec.empty()
    for i in 0 ..< n do
        last = i
        Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut found = -1
    for x in t do
        if x == 2 then found = x
    found * 100 + last

@inline(never)
def prod_return_no_exit :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for i in 0 ..< n do
        if i == 2 then return -1
        Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut found = 100
    for x in t do
        if x == 0 then found = x
    found

@inline(never)
def break_unread_pos :: i64 -> i64 = \n ->
    let t = {
        let mut b = Vec.empty();
        let mut pos = 0;
        for x in 0 ..< n do {
            pos = pos + 1;
            Vec.push_mut (x + pos) (ref mut b)
        };
        Vec.to_array b
    }
    let mut found = -1
    for y in t do
        if y > 4 then
            found = y
            break
    found

@inline(never)
def prod_break_k_return :: i64 -> i64 -> i64 = \n target ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        if x == 30 then break
        Vec.push_mut (x * 2) (ref mut b)
    let t = Vec.to_array b
    for y in t do
        if y == target then return 1
    0

@inline(never)
def k_bound_return_pure_p :: i64 -> i64 = \n ->
    let t = new [i64](n, \i -> i * 3)
    let mut s = 0
    for y in t do
        for _j in 0 ..< (if s > 3 then return s else 1) do
            s = s + y
    s

test "GA73 ir roots" =
    Test.equal (ref 60i64) (ref (between_return_over_trap 3 5))
    Test.equal (ref 150i64) (ref (guard_after_map (ref [1, 2])))
    Test.equal (ref 150i64) (ref (pipe_init_return (ref [1, 2])))
    Test.equal (ref 62i64) (ref (between_range_bound_return 3 5))
    Test.equal (ref 60i64) (ref (between_bias_no_exit 3 5))
    Test.equal (ref 204i64) (ref (break_no_assign 5))
    Test.equal (ref 204i64) (ref (no_break_with_assign 5))
    Test.equal (ref (-1i64)) (ref (prod_return_no_exit 5))
    Test.equal (ref 6i64) (ref (break_unread_pos 5))
    Test.equal (ref 1i64) (ref (prod_break_k_return 5 4))
    Test.equal (ref 6i64) (ref (k_bound_return_pure_p 5))
"#;
    let ir = emit_test_ir(ir_source, false, llvm::Allocator::Counting, false);
    for rejected in [
        "between_return_over_trap",
        "guard_after_map",
        "pipe_init_return",
        "between_range_bound_return",
    ] {
        let body = fn_body(&ir, rejected);
        assert!(
            body.contains("@tz.alloc("),
            "{rejected} must stay unfused with @tz.alloc(:\n{body}"
        );
    }
    for kept in [
        "between_bias_no_exit",
        "break_no_assign",
        "no_break_with_assign",
        "prod_return_no_exit",
        "break_unread_pos",
        "prod_break_k_return",
        "k_bound_return_pure_p",
    ] {
        let body = fn_body(&ir, kept);
        assert!(
            !body.contains("@tz.alloc(") && !body.contains("Vec.to_array"),
            "{kept} must stay fused without @tz.alloc( or Vec.to_array:\n{body}"
        );
    }
}

#[test]
fn gd68_header_and_pattern_pushes_preserve_semantics_and_keep_safe_fusion() {
    let source = r#"
def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v

@inline(never)
def total :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut i = 0
    while { Vec.push_mut i (ref mut b); i = i + 1; i < n } do ()
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y == 2 then continue
        s = s + y
    s

@inline(never)
def total_outer_loop :: i64 -> i64 = \n ->
    let mut acc = 0
    for _round in 0 ..< 3 do
        let mut b = Vec.empty()
        let mut i = 0
        while { Vec.push_mut i (ref mut b); i = i + 1; i < n } do ()
        let t = Vec.to_array b
        let mut s = 0
        for y in t do
            if y == 2 then continue
            s = s + y
        acc = acc + s
    acc

@inline(never)
def for_source_push_break :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for _x in { Vec.push_mut n (ref mut b); [1i64, 2, 3] } do ()
    let t = Vec.to_array b
    let mut found = 0
    for y in t do
        if y == 2 then break
        found = y
    found

@inline(never)
def pattern_push :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        match x with
        | Is (2 + { Vec.push_mut x (ref mut b); 0 }) -> Vec.push_mut 100 (ref mut b)
        | _ -> Vec.push_mut 200 (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y == 1 then continue
        s = s + y
    s

@inline(never)
def pattern_read :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        match x with
        | Is (Vec.len (ref b)) -> ()
        | _ -> Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y
    s

test "GD68 loop header and pattern arg pushes" =
    Test.equal (ref 8i64) (ref (total 5))
    Test.equal (ref 24i64) (ref (total_outer_loop 5))
    Test.equal (ref 5i64) (ref (for_source_push_break 5))
    Test.equal (ref 909i64) (ref (pattern_push 5))
    Test.equal (ref 10i64) (ref (pattern_read 5))
"#;
    run_all_modes(source);

    let keep_source = r#"
@inline(never)
def evens :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        if x % 3 == 0 then
            Vec.push_mut (x * 2 + 1) (ref mut b)
        else
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s

@inline(never)
def evens_if :: i64 -> bool -> i64 = \n enabled ->
    let mut b = Vec.empty()
    if enabled then
        for x in 0 ..< n do
            Vec.push_mut (x * 3) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s

@inline(never)
def search :: i64 -> i64 -> i64 = \n target ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        if x == 30 then break
        Vec.push_mut (x * 2) (ref mut b)
    let t = Vec.to_array b
    for y in t do
        if y == target then return 1
    0

test "GD68 keep safe fusion" =
    Test.equal (ref 6i64) (ref (evens 5))
    Test.equal (ref 18i64) (ref (evens_if 5 true))
    Test.equal (ref 1i64) (ref (search 5 4))
"#;
    let ir = emit_test_ir(keep_source, false, llvm::Allocator::Counting, false);
    for name in ["evens", "evens_if", "search"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("@tz.alloc(") && !body.contains("Vec.push_mut"),
            "{name} must stay fused without @tz.alloc( or Vec.push_mut:\n{body}"
        );
    }
    run_all_modes(keep_source);
}

#[test]
fn gb88_synthesized_vec_builtins_and_preserved_consumer_binding() {
    let filter_map_source = r#"
@inline(never)
def filter_map_f64 :: ref [i64] -> f64 = \ages ->
    let mid = ages |> Array.filter (\a -> a >= 18) |> Array.map (\a -> (a as f64) + 0.5)
    mid[0] * 100.0 + mid[1] * 10.0 + mid[2]

test "GB88 filter then map to f64" =
    Test.equal (ref 3490.5) (ref (filter_map_f64 (ref [12i64, 30, 41, 7, 25])))
"#;
    let ir_fm = emit_test_ir(filter_map_source, false, llvm::Allocator::Counting, false);
    let fm_body = fn_body(&ir_fm, "filter_map_f64");
    assert_eq!(
        fm_body.matches("@tz.builtin.Vec.push_mut.f64").count(),
        1,
        "filter_map_f64 must synthesize one Vec.push_mut.f64:\n{fm_body}"
    );
    assert!(
        !fm_body.contains("@tz.builtin.Vec.push_mut.i64"),
        "filter_map_f64 must fuse away intermediate i64 builder:\n{fm_body}"
    );
    let _ = emit_test_ir(filter_map_source, true, llvm::Allocator::Host, false);
    run_all_modes(filter_map_source);

    let choose_map_source = r#"
@inline(never)
def choose_map_f64 :: ref [i64] -> f64 = \ages ->
    let mid = ages |> Array.choose (\a -> if a >= 18 then Some a else None) |> Array.map (\a -> (a as f64) + 0.5)
    mid[0] + mid[1] + mid[2]

test "GB88 choose then map to f64" =
    Test.equal (ref 97.5) (ref (choose_map_f64 (ref [12i64, 30, 41, 7, 25])))
"#;
    let _ = emit_test_ir(choose_map_source, false, llvm::Allocator::Counting, false);
    let _ = emit_test_ir(choose_map_source, true, llvm::Allocator::Host, false);
    run_all_modes(choose_map_source);

    let manual_loop_source = r#"
@inline(never)
def manual_loop_f64 :: unit -> f64 = \() ->
    let mut kept = Vec.empty()
    for a in 0 ..< 50 do
        if a == 30 || a == 41 then Vec.push_mut a (ref mut kept)
    let ages = Vec.to_array kept
    let mid = new [f64] (ages.length, \i -> (ages[i] as f64) + 0.5)
    mid[0] + mid[1]

test "GB88 manual growing builder then new array of f64" =
    Test.equal (ref 72.0) (ref (manual_loop_f64 ()))
"#;
    let _ = emit_test_ir(manual_loop_source, false, llvm::Allocator::Counting, false);
    let _ = emit_test_ir(manual_loop_source, true, llvm::Allocator::Host, false);
    run_all_modes(manual_loop_source);

    let spread_source = r#"
def spread :: ref [i64] -> i64 = \xs ->
    let scaled = new [i64] (xs.length, \i -> xs[i] * 10)
    scaled[scaled.length - 1] - scaled[0]

@inline(never)
def call_spread :: unit -> i64 = \() ->
    let squares = new [i64] (3, \i -> (i + 1) * (i + 1))
    let d = spread (ref squares)
    d

@inline(never)
def block_spread :: unit -> i64 = \() ->
    let squares = new [i64] (3, \i -> (i + 1) * (i + 1))
    let d = {
        let scaled = new [i64] (squares.length, \i -> squares[i] * 10);
        scaled[2] - scaled[0]
    }
    d

@inline(never)
def filter_spread :: ref [i64] -> i64 = \ages ->
    let picked = ages |> Array.filter (\a -> a >= 18)
    let d = spread (ref picked)
    d

test "GB88 preserved consumer_binding_local" =
    Test.equal (ref 80i64) (ref (call_spread ()))
    Test.equal (ref 80i64) (ref (block_spread ()))
    Test.equal (ref (-50i64)) (ref (filter_spread (ref [12i64, 30, 41, 7, 25])))
"#;
    let _ = emit_test_ir(spread_source, false, llvm::Allocator::Counting, false);
    let _ = emit_test_ir(spread_source, true, llvm::Allocator::Host, false);
    run_all_modes(spread_source);
}

#[test]
fn ga77_heap_fits_reports_allocation_size_kind_and_message() {
    let source = r#"
record Predecoded { code: i64 }
record Preconcat { left: i64 }

@inline(never)
def neg_new :: i64 -> i64
fn neg_new n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def neg_new_kept :: i64 -> i64
fn neg_new_kept n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s + t.length + t[0]

@inline(never)
def decoded_sum :: i64 -> i64
fn decoded_sum n =
    let t = new [Predecoded](n, \i -> Predecoded { code: i * 2 })
    let mut s = 0
    for x in t do s = s + x.code
    s

@inline(never)
def concat_sum :: i64 -> i64
fn concat_sum n =
    let t = new [Preconcat](n, \i -> Preconcat { left: i * 2 })
    let mut s = 0
    for x in t do s = s + x.left
    s

@inline(never)
def neg_cap :: i64 -> i64
fn neg_cap n =
    let t = {
        let mut b = Vec.with_cap n;
        for i in 0 ..< 3 do Vec.push_mut i (ref mut b);
        Vec.to_array b
    }
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def neg_cap_flat :: i64 -> i64
fn neg_cap_flat n =
    let mut b = Vec.with_cap n
    for i in 0 ..< 3 do Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for x in t do s = s + x
    s

def check_alloc_size :: Result<i64, Domain.Failure> -> unit = \res ->
    match res with
    | Result.Ok _ -> assert false
    | Result.Error err ->
        Test.equal (ref 4i64) (ref err.kind)
        Test.equal (ref "allocation size overflow") (ref err.message)

test "GA77 heap_fits trap kind and message" =
    check_alloc_size (Domain.run (\() -> neg_new (0 - 1)))
    check_alloc_size (Domain.run (\() -> neg_new 4611686018427387904))
    check_alloc_size (Domain.run (\() -> neg_new_kept (0 - 1)))
    check_alloc_size (Domain.run (\() -> decoded_sum (0 - 1)))
    check_alloc_size (Domain.run (\() -> concat_sum (0 - 1)))
    check_alloc_size (Domain.run (\() -> neg_cap (0 - 1)))
    check_alloc_size (Domain.run (\() -> neg_cap_flat (0 - 1)))
"#;
    run_native_modes(source);
}

#[test]
fn gb89_heap_fits_traps_and_preserved_fusion() {
    let trap_source = r#"
@inline(never)
def p1_neg_row :: unit -> i64 = \() ->
    let sums = new [i64] (4, \i -> {
        let row = new [i64] (2 - i, \j -> j + 1);
        let mut sum = 0;
        for v in row do sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    k

@inline(never)
def p2_div_before_row :: unit -> i64 = \() ->
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        let row = new [i64] (5 - x, \j -> j)
        let mut sum = 0
        for v in row do sum = sum + v
        acc = acc + sum
    acc

@inline(never)
def row_sum :: i64 -> i64 = \len ->
    let row = new [i64] (len, \j -> j + 1)
    let mut sum = 0
    for v in row do sum = sum + v
    sum

@inline(never)
def p1_outlined_row :: unit -> i64 = \() ->
    let sums = new [i64] (4, \i -> row_sum (2 - i))
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    k

@inline(never)
def p1_list_row :: unit -> i64 = \() ->
    let sums = new [i64] (4, \i -> {
        let row = new [|i64|] (2 - i, \j -> j + 1);
        let mut sum = 0;
        for v in row do sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    k

@inline(never)
def cap_two :: i64 -> i64 -> i64 = \m n ->
    let a = new [i64] (n, \i -> 10 / (1 - i))
    let mut b = Vec.with_cap m
    for x in a do Vec.push_mut x (ref mut b)
    let c = Vec.to_array b
    let mut sum = 0
    for v in c do sum = sum + v
    sum

@inline(never)
def push_first :: i64 -> i64 -> i64 = \m k ->
    let mut b = Vec.empty()
    Vec.push_mut 1 (ref mut b)
    let row = new [i64] (m, \j -> j)
    let mut s = 0
    for v in row do s = s + v
    Vec.push_mut s (ref mut b)
    let t = Vec.to_array b
    let mut acc = 0
    for x in t do
        let r = new [i64] (k - x, \j -> j)
        let mut q = 0
        for v in r do q = q + v
        acc = acc + q
    acc

def expect_kind :: i64 -> Result<i64, Domain.Failure> -> unit = \expected res ->
    match res with
    | Result.Ok _ -> assert false
    | Result.Error err -> Test.equal (ref expected) (ref err.kind)

test "GB89 residual WasmHeapFits trap preservation and order" =
    expect_kind 4 (Domain.run (\() -> p1_neg_row ()))
    expect_kind 1 (Domain.run (\() -> p2_div_before_row ()))
    expect_kind 4 (Domain.run (\() -> p1_outlined_row ()))
    expect_kind 4 (Domain.run (\() -> p1_list_row ()))
    expect_kind 1 (Domain.run (\() -> cap_two (-1) 3))
    expect_kind 4 (Domain.run (\() -> push_first (-1) 0))
"#;
    run_native_modes(trap_source);

    let keep_source = r#"
@inline(never)
def scanned :: ref [[i64]] -> bool = \rows ->
    rows |> Array.map (\row -> row |> Array.scan (\a x -> a + x) 0 |> Array.sum) |> Array.exists (\s -> s > 100)

@inline(never)
def first_big :: ref [i64] -> i64 = \xs ->
    let sums = new [i64] (50, \i -> {
        let row = new [i64] (xs.length, \j -> i + j);
        let mut sum = 0;
        for v in row do sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s > 100 then break
        k = k + 1
    k

@inline(never)
def triangles :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let mut acc = 0
    for x in t do
        let row = new [i64] (5 - x, \j -> j)
        let mut sum = 0
        for v in row do sum = sum + v
        acc = acc + sum
    acc

test "GB89 safe fusion stays fused" =
    let rows = [[1i64, 2, 3], [4, 5, 6]]
    let xs = [1i64, 2, 3]
    Test.equal (ref false) (ref (scanned (ref rows)))
    Test.equal (ref 33i64) (ref (first_big (ref xs)))
    Test.equal (ref 19i64) (ref (triangles 3))
"#;
    let ir = emit_test_ir(keep_source, false, llvm::Allocator::Counting, false);
    for name in ["scanned", "first_big", "triangles"] {
        let body = fn_body(&ir, name);
        assert!(
            !body.contains("@tz.alloc("),
            "{name} must stay fused without @tz.alloc(:\n{body}"
        );
    }
    run_all_modes(keep_source);

    // Empty-record length can reach 2^62 on stack, so `layout_bound.0 == 0` must prevent exempting
    // `WasmHeapFits(xs.length)` for a non-ZST inner array. Run at -O3 only because -O0 loops 2^62x.
    let zst_source = r#"
record Empty { }

@inline(never)
def count :: ref [Empty] -> ref [Empty] -> i64 = \none huge ->
    let sums = new [i64] (2, \i -> {
        let xs = if i == 0 then none else huge;
        let row = new [i64] (xs.length, \j -> j + 1);
        let mut sum = 0;
        for v in row do sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    k

def expect_alloc_size :: Result<i64, Domain.Failure> -> unit = \res ->
    match res with
    | Result.Ok _ -> assert false
    | Result.Error err -> Test.equal (ref 4i64) (ref err.kind)

test "GB89 ZST collection length is not exempted" =
    expect_alloc_size (Domain.run (\() -> {
        let none = new [Empty] (0, \_ -> Empty { });
        let huge = new [Empty] (4611686018427387904, \_ -> Empty { });
        count (ref none) (ref huge)
    }))
"#;
    let module = tsuzuri::analyze_current(zst_source).unwrap_or_else(|e| {
        let line = zst_source[..e.span.start].lines().count();
        panic!("line {line} {}: {}", e.code, e.message);
    });
    let report = run_tests(
        &module,
        &TestOptions {
            target: Target::Native,
            optimization: 3,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("Native -O3 ZST: {}", e.message));
    assert_eq!(report.results.len(), 1);
    for result in &report.results {
        assert!(
            result.failure.is_none(),
            "Native -O3 {}: {:?}\n{}",
            result.case.name,
            result.failure,
            result.output
        );
    }
}

#[test]
fn gd14_deferred_output_allocation_keeps_fusion_and_counts() {
    let source = r#"
@inline(never)
def widen :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1]

@inline(never)
def widen_len :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide.length

@inline(never)
def silent :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> i as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1]

@inline(never)
def same :: i64 -> i64 = \n ->
    let first = new [i64] (n, \i -> 10 / (5 - i))
    let second = new [i64] (first.length, \i -> first[i] + 1)
    second[n - 1]

@inline(never)
def chained :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    let mut sum = 0
    for x in wide do
        sum = sum + x
    sum

@inline(never)
def mapped :: i64 -> i64 = \n ->
    let xs = new [ubyte] (n, \i -> i as ubyte)
    let wide = ref xs |> Array.map (\x -> (10 / (5 - (x as i64))) as i32) |> Array.map (\x -> x as i64)
    wide[0]

@inline(never)
def scanned :: i64 -> i64 = \n ->
    let xs = new [ubyte] (n, \i -> i as ubyte)
    let wide = ref xs |> Array.scan (\state x -> state + (10 / (5 - (x as i64))) as i32) 0 |> Array.map (\x -> x as i64)
    wide[0]

@inline(never)
def live :: i64 -> i64 = \n ->
    let keep = new [ubyte] (8000000, \i -> i as ubyte)
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1] + (keep[n % 100] as i64)

@inline(never)
def add2 :: i64 -> i64 -> i64 = \n k ->
    let xs = new [i32] (n, \i -> i as i32)
    let ys = new [i32] (k, \i -> (i * 3) as i32)
    let zs = Array.map2 (\x y -> x + y) (ref xs) (ref ys) |> Array.map (\x -> x as i64)
    zs[n - 1]

test "GD14 runtime values" =
    Test.equal (ref 6i64) (ref (widen 4))
    Test.equal (ref 0i64) (ref (widen_len 0))
    Test.equal (ref 4i64) (ref (silent 4))
    Test.equal (ref 6i64) (ref (same 4))
    Test.equal (ref 16i64) (ref (chained 4))
    Test.equal (ref 2i64) (ref (mapped 4))
    Test.equal (ref 0i64) (ref (scanned 4))
    Test.equal (ref 10i64) (ref (live 4))
    Test.equal (ref 12i64) (ref (add2 4 4))
"#;
    let expected_allocs = [
        ("widen", 0),
        ("silent", 0),
        ("same", 0),
        ("chained", 0),
        ("mapped", 1),
        ("scanned", 1),
        ("live", 1),
        ("add2", 2),
    ];
    for wasm in [false, true] {
        let ir = emit_test_ir(source, wasm, llvm::Allocator::System, false);
        for (name, count) in expected_allocs {
            let body = fn_body(&ir, name);
            let actual = body.matches("@tz.alloc(").count();
            assert_eq!(
                actual, count,
                "wasm={wasm} {name}: expected {count} @tz.alloc( calls, got {actual}:\n{body}"
            );
        }
        for name in ["silent", "same", "chained"] {
            let body = fn_body(&ir, name);
            assert!(
                !body.contains("Vec.__cap_failed"),
                "wasm={wasm} {name} must not call Vec.__cap_failed:\n{body}"
            );
        }
    }
    run_native_modes(source);

    // On wasm32, `ref i32` is 4 bytes while `i64` is 8 bytes, so `Vec.__try_cap` must emit
    // `@tz.alloc.try` rather than treating the mapping as non-expanding.
    let widen_ref_source = r#"
@inline(never)
def widen_ref_with :: ref i32 -> i64 -> i64 = \slot n ->
    let refs = new [ref i32] (n, \i -> { let _ = 10 / (5 - i); slot })
    let wide = new [i64] (refs.length, \i -> (deref refs[i]) as i64 + 1)
    wide[n - 1]

@inline(never)
def widen_ref :: i64 -> i64 = \n ->
    let slot = 42i32
    widen_ref_with (ref slot) n

test "GD14 widen_ref" =
    Test.equal (ref 43i64) (ref (widen_ref 4))
"#;
    let wasm_ir = emit_test_ir(widen_ref_source, true, llvm::Allocator::System, false);
    assert!(
        wasm_ir.contains("call ptr @tz.alloc.try("),
        "wasm32 widen_ref must emit @tz.alloc.try:\n{}",
        fn_body(&wasm_ir, "widen_ref_with")
    );
}

#[test]
fn gb19_pure_def_initializer_fuses_without_alloc() {
    let source = r#"
pure def cell :: i64 -> i64 = \i -> i * i + 7

export def total :: i64 -> i64 = \n -> Array.sum (new [i64] (n, cell))

test "GB19 pure def initializer fuses" =
    Test.equal (ref 42i64) (ref (total 4))
"#;
    let ir = emit_test_ir(source, false, llvm::Allocator::Counting, false);
    let body = fn_body(&ir, "total");
    assert!(
        !body.contains("@tz.alloc("),
        "total must fuse pure def initializer without @tz.alloc(:\n{body}"
    );
    run_all_modes(source);
}
