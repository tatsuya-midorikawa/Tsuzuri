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

    run_native_modes(source);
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
        heap_fits_def.contains("icmp slt i64 %count, 0")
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
