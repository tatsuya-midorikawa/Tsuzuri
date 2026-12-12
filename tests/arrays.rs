use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn array_types_do_not_depend_on_length() {
    for source in [
        "def choose :: bool -> [i32]\nfn choose b = if b { [] } else { [1, 2, 3] }",
        "def size :: [i64] -> i64\nfn size xs = xs.length\nsize [1] + size [2, 3]",
        "record R { xs: [i32] }\ndef f :: bool -> R\nfn f b = R { xs: if b { [1] } else { [2, 3] } }",
        "def f :: [[i32]]\nfn f = [[], [1], [2, 3]]",
        "def f :: i64 -> [i32]\nfn f n = new [i32](n, i -> i as i32)",
        "def make :: i64 -> (i64 -> 'a) -> ['a]\nfn make n f = new ['a](n, f)",
        "def f :: i64 -> [i64 -> i64]\nfn f n = new [i64 -> i64](n, i -> x -> i + x)",
        "def f :: i64 -> [string]\nfn f n = { let s = \"owned\"; new [string](n, i -> s) }",
        "def f :: i64 -> [[i32]]\nfn f n = new [[i32]](n, i -> new [i32](i, j -> j as i32))",
        "def size :: [i64] -> i64\nfn size xs = xs.length\nsize new [i64](3, i -> i)",
        "def f :: i64\nfn f = { let mut a = [1]; let b = a; a = [2, 3]; b[0] + a.length }",
        "def f :: &[i64] -> i64\nfn f xs = xs[0] + xs.length",
        // A length and an index take any integer type.
        "def f :: i32 -> [i64]\nfn f n = new [i64](n, i -> i)",
        "def f :: i8u -> [i64]\nfn f n = new [i64](n, i -> i)",
        "def f :: i128 -> [i64]\nfn f n = new [i64](n, i -> i)",
        "def f :: &[i64] -> i8 -> i16u -> i128u -> i64\nfn f xs a b c = xs[a] + xs[b] + xs[c]",
        "def f :: &[i64] -> i32 -> i64u -> i64\nfn f xs a b = (ref xs[a..b]).length",
    ] {
        accepts(source);
    }
    let values = vec!["1"; 1025].join(", ");
    accepts(&format!("def f :: [i64]\nfn f = [{values}]"));
}

#[test]
fn array_constructors_require_a_length_and_typed_initializer() {
    for (source, code) in [
        ("new i64(3, i -> i)", "E0002"),
        ("new [i64](3)", "E0002"),
        ("new [i64](3, i -> i, 4)", "E0002"),
        ("new [i64](true, i -> i)", "E1003"),
        ("new [i64](3.0, i -> i)", "E1003"),
        ("let xs = [1i64]\nxs[1.5]", "E1003"),
        ("let xs = [1i64]\nxs[true]", "E1003"),
        ("let xs = [1i64]\nxs['a']", "E1003"),
        ("let xs = [1i64]\n(ref xs[0..1.0]).length", "E1003"),
        ("new [i32](3, i -> i)", "E1003"),
        ("new [i64](3, 0)", "E1003"),
        ("new [i64](3, i -> true)", "E1003"),
        ("new [Missing](3, i -> i)", "E1004"),
        ("def f :: [i32]\nfn f = new [i64](3, i -> i)", "E1003"),
        ("export def f :: [i32] -> i64\nfn f a = a.length", "E1008"),
    ] {
        rejects(source, code);
    }
}

#[test]
fn arrays_remain_immutable_and_owned() {
    for (source, code) in [
        ("let mut a = new [i64](3, i -> i)\na[0] = 1", "E1012"),
        ("let mut a = new [i64](3, i -> i)\na.length = 1", "E1012"),
        ("let mut a = new [i64](3, i -> i)\n&mut a[0]", "E1014"),
        (
            "def f :: &mut [i64] -> unit\nfn f a = { a[0] = 1; }",
            "E1012",
        ),
        (
            "let a = new [string](3, i -> \"x\")\nlet b = a\na.length",
            "E1012",
        ),
        ("let a = new [string](3, i -> \"x\")\na[0]", "E1012"),
        ("new [string](3, i -> \"x\")[0]", "E1012"),
        (
            "let a = new [string](3, i -> \"x\")\nlet r = &a[0]\nlet b = a\nr.length",
            "E1014",
        ),
        (
            "def f :: i64\nfn f = { let mut a = [1]; let r = &a[0]; a = [2, 3]; *r }",
            "E1014",
        ),
        ("let mut a = [1]\na[{ a = [2, 3]; 0 }]", "E1014"),
    ] {
        rejects(source, code);
    }
    accepts(
        "def replace :: &mut [string] -> unit
         fn replace a = { *a = new [string](3, i -> \"x\"); }
         def f :: i64
         fn f = { let mut a = [\"old\"]; replace (&mut a); a.length }",
    );
}

#[test]
fn generated_arrays_preserve_borrow_lifetimes() {
    accepts(
        "def refs :: &string -> i64 -> [&string]
         fn refs s n = new [&string](n, i -> s)
         def f :: i64
         fn f = { let s = \"hello\"; let a = refs (&s) 2; a[0].length }",
    );
    for (source, code) in [
        (
            "def f :: [&string]\nfn f = { let s = \"x\"; let r = &s; new [&string](2, i -> r) }",
            "E1013",
        ),
        (
            "def f :: i64\nfn f = {
                let mut s = \"x\"; let r = &s;
                let a = new [&string](2, i -> r); let b = a;
                s = \"changed\"; b[0].length
             }",
            "E1014",
        ),
        (
            "def f :: i64\nfn f = {
                let mut s = \"x\"; let r = &s;
                let a = new [unit -> i64](2, i -> u -> r.length);
                let b = a; s = \"changed\"; b[0] ()
             }",
            "E1014",
        ),
        (
            "def f :: i64\nfn f = { let mut n = 0; let r = &mut n; let a = new [&mut i64](2, i -> r); a.length }",
            "E1005",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn arrays_cannot_store_mutable_references() {
    for source in [
        "let mut n = 0\nlet a = [&mut n]\n*a[0] = 1",
        "let mut n = 0\nlet r = &mut n\nlet a = [&r]\n**a[0] = 1",
        "def wrap :: 'a -> ['a]\nfn wrap x = [x]\nlet mut n = 0\nlet a = wrap (&mut n)\n*a[0] = 1",
        "def f :: [&mut i64] -> unit\nfn f a = { *a[0] = 1; }",
        "def f :: [& &mut i64] -> unit\nfn f a = {}",
        "def f :: [[&mut i64]] -> unit\nfn f a = {}",
        "def f :: i64 -> [&mut i64]\nfn f n = new [&mut i64](n, i -> { let mut x = i; &mut x })",
    ] {
        rejects(source, "E1005");
    }
    accepts("def f :: [&mut i64 -> unit]\nfn f = [x -> { *x = 1; }]");
    for source in [
        "let mut a = [[1]]\na[0][0] = 2",
        "record R { x: i64 }\nlet mut a = [R { x: 1 }]\na[0].x = 2",
    ] {
        rejects(source, "E1012");
    }
}

#[test]
fn dynamic_arrays_cross_modules_and_specialize_only_on_element_types() {
    let module = analyze_modules(&[
        (
            "Arrays",
            "def identity :: ['a] -> ['a]\nfn identity a = a
             def generate :: i64 -> (i64 -> 'a) -> ['a]\nfn generate n f = new ['a](n, f)",
        ),
        (
            "Main",
            "let a = Arrays.identity [1i32]
             let b = Arrays.identity [2i32, 3]
             let c = Arrays.identity (Arrays.generate 5 (i -> i as i32))
             a.length + b.length + c.length",
        ),
    ])
    .unwrap();
    assert_eq!(
        module
            .functions
            .iter()
            .filter(|function| function.module == "Arrays" && function.name.starts_with("identity"))
            .count(),
        1
    );
    llvm::emit(&module, llvm::Entry::Console).unwrap();
}

#[test]
fn runtime_fixture_lowers_for_both_targets() {
    let module = analyze(include_str!("fixtures/arrays/Arrays.tz")).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("%tz.array = type { ptr, i64 }"));
        for body in ir.split("define ").skip(1) {
            let body = body.split("\n}").next().unwrap();
            if let Some((_, after_loop)) = body.split_once("\nloop:\n") {
                assert!(!after_loop.contains(" alloca "), "{body}");
            }
        }
    }
}

/// PR13: all-bits-zero `NewArray` / `Array.zero_create` lowers directly to `@tz.calloc` and
/// uniform non-zero byte fills lower to `@llvm.memset`, across all targets and allocators.
#[test]
fn zero_init_and_uniform_byte_arrays_lower_to_calloc_and_memset() {
    let source = "\
record FlatPair { a: i32u, b: i32u } deriving (Default)

export def zero_u8 :: i64 -> i64
fn zero_u8 n =
    let xs: [ubyte] = Array.zero_create n
    if n > 0 then xs[0] as i64 else xs.length

export def zero_i64 :: i64 -> i64
fn zero_i64 n =
    let xs = new [i64](n, \\_ -> 0)
    if n > 0 then xs[0] else xs.length

export def zero_pos_f64 :: i64 -> f64
fn zero_pos_f64 n =
    let xs = new [f64](n, \\_ -> 0.0)
    if n > 0 then xs[0] else 0.0

export def zero_pair :: i64 -> i64
fn zero_pair n =
    let xs: [FlatPair] = Array.zero_create n
    if n > 0 then xs[0].a as i64 else xs.length

export def zero_tuple :: i64 -> i64
fn zero_tuple n =
    let xs: [(i64 * f64)] = Array.zero_create n
    if n > 0 then match xs[0] with | (a, _) -> a else xs.length

export def fill_ff :: i64 -> i64
fn fill_ff n =
    let xs = new [ubyte](n, \\_ -> 0xFFubyte)
    if n > 0 then xs[0] as i64 else xs.length

export def fill_true :: i64 -> i64
fn fill_true n =
    let xs = new [bool](n, \\_ -> true)
    if n > 0 then (if xs[0] then 1 else 0) else 0

export def fill_neg1_i8 :: i64 -> i64
fn fill_neg1_i8 n =
    let xs = new [i8](n, \\_ -> -1i8)
    if n > 0 then xs[0] as i64 else xs.length
";
    let module = analyze(source).unwrap();
    let fn_body = |ir: &str, name: &str| -> String {
        let marker = format!("@tz.fn.Main.{name}(");
        let start = ir.find(&marker).unwrap_or_else(|| panic!("{name} missing"));
        let line_start = ir[..start].rfind('\n').map_or(0, |i| i + 1);
        let end = ir[start..]
            .find("\n}\n")
            .map_or(ir.len(), |i| start + i + 3);
        ir[line_start..end].to_owned()
    };
    for (wasm, allocator) in [
        (false, llvm::Allocator::System),
        (false, llvm::Allocator::Small),
        (false, llvm::Allocator::Counting),
        (false, llvm::Allocator::Host),
        (true, llvm::Allocator::System),
        (true, llvm::Allocator::Counting),
        (true, llvm::Allocator::Host),
    ] {
        let opts = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator,
            f16: llvm::F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, opts).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, opts).unwrap(),
            "deterministic IR (wasm={wasm}, allocator={allocator:?})"
        );
        assert!(
            ir.contains("define internal ") && ir.contains("@tz.calloc(i64 %size)"),
            "wasm={wasm}, allocator={allocator:?}"
        );
        assert!(
            llvm::duplicate_declarations(&ir).is_empty(),
            "no duplicate declarations (wasm={wasm}, allocator={allocator:?}): {:?}",
            llvm::duplicate_declarations(&ir)
        );
        for name in ["zero_i64", "zero_pos_f64"] {
            let body = fn_body(&ir, name);
            assert!(
                body.contains("call ptr @tz.calloc("),
                "{name} (wasm={wasm}):\n{body}"
            );
            assert!(
                body.matches(" phi ").count() <= 1,
                "{name} must have no init loop:\n{body}"
            );
        }
        let memset_intrinsic = if wasm {
            "@llvm.memset.p0.i32("
        } else {
            "@llvm.memset.p0.i64("
        };
        for name in ["fill_ff", "fill_true", "fill_neg1_i8"] {
            let body = fn_body(&ir, name);
            assert!(
                body.contains(memset_intrinsic),
                "{name} (wasm={wasm}):\n{body}"
            );
            assert!(
                body.matches(" phi ").count() <= 1,
                "{name} must have no init loop:\n{body}"
            );
        }
        if allocator == llvm::Allocator::Host {
            assert!(
                !ir.contains("declare ptr @calloc("),
                "host allocator must not declare libc calloc"
            );
        }
    }
}

/// PR13 boundary semantics: `-0.0`, `r64` (`Default` = `{0, 1}`), records with user `Drop`,
/// index-dependent lambdas, and `extern "calloc"` coexistence must preserve exact semantics.
#[test]
fn non_zero_bit_patterns_and_index_initializers_keep_store_loop() {
    let source = "\
extern def drop_sink :: i64 -> unit
record Guarded { x: i64 }
instance Drop<Guarded> { fn drop v = drop_sink v.x }

export def neg_zero_f64 :: i64 -> f64
fn neg_zero_f64 n =
    let xs = new [f64](n, \\_ -> -0.0)
    1.0 / xs[0]

export def neg_zero_f32 :: i64 -> f32
fn neg_zero_f32 n =
    let xs = new [f32](n, \\_ -> -0.0f32)
    1.0f32 / xs[0]

export def zero_r64 :: i64 -> i64
fn zero_r64 n =
    let xs: [r64] = Array.zero_create n
    if n > 0 && xs[0] == 0r64 then 1 else 0

export def indexed :: i64 -> i64
fn indexed n =
    let xs = new [i64](n, \\i -> i)
    if n > 0 then xs[n - 1] else 0

export def guarded :: i64 -> i64
fn guarded n =
    let xs = new [Guarded](n, \\_ -> Guarded { x: 0 })
    xs.length
";
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(
            !ir.contains("@tz.calloc("),
            "none of these cases may use @tz.calloc (wasm={wasm})\n{ir}"
        );
        assert!(
            !ir.contains("@llvm.memset."),
            "none of these cases may use @llvm.memset (wasm={wasm})\n{ir}"
        );
    }

    // Coexistence with an explicit `extern "calloc"` must avoid conflicting `@calloc` declarations.
    let extern_calloc = "\
@trusted
extern \"calloc\" def c_calloc :: i64u -> i64u -> i64

export def both :: i64 -> i64
fn both n =
    let xs: [ubyte] = Array.zero_create n
    let _p = c_calloc 1 8
    xs.length
";
    let module = analyze(extern_calloc).unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(
        llvm::duplicate_declarations(&ir).is_empty(),
        "duplicate declarations: {:?}",
        llvm::duplicate_declarations(&ir)
    );
    assert!(ir.contains("define internal ptr @tz.calloc(i64 %size)"));
    assert!(ir.contains("declare i64 @calloc(i64, i64)"));
    assert!(!ir.contains("declare ptr @calloc(i64, i64)"));
}

/// PR34: comparator-based stable sorts (`Array.sort_with`, `Array.__sort_with`, `Array.sort_by`)
/// specialize known comparators and do not heap-allocate per comparison on native or WebAssembly at
/// `-O0` or `-O3`, while preserving stability, NaN-last ordering, `Copy + Drop` elements, curried
/// factory comparators, and dynamic comparators.
#[test]
fn sort_with_and_sort_by_do_not_allocate_per_comparison() {
    let source = r#"def make_i64_input :: own i64 -> [i64]
fn make_i64_input n =
    new [i64](n, \i -> ((i * 2654435761i64) ^ (i * 40503i64)) % 100000i64)

def make_table :: own i64 -> Vec<(string * i64)>
fn make_table n =
    let mut tbl: Vec<(string * i64)> = Vec.with_capacity n
    for i in 0i64 ..< n do
        let k = ((i * 2654435761i64) ^ (i * 40503i64)) % 100000i64
        tbl = Vec.push_owned ($"key_{k}_{i}", i) tbl
    tbl

def cmp_tbl_ref :: ref Vec<(string * i64)> -> ref i64 -> ref i64 -> i64
fn cmp_tbl_ref tbl l r =
    match Vec.at (deref l) tbl with
    | (a, _) ->
        match Vec.at (deref r) tbl with
        | (b, _) -> String.compare a b

def cmp_tbl_val :: ref Vec<(string * i64)> -> own i64 -> own i64 -> i64
fn cmp_tbl_val tbl a b =
    match Vec.at a tbl with
    | (x, _) ->
        match Vec.at b tbl with
        | (y, _) -> String.compare x y

def is_sorted_i64 :: ref [i64] -> bool
fn is_sorted_i64 xs =
    let mut ok = true
    for i in 1i64 ..< xs.length do
        if xs[i - 1] > xs[i] then ok = false
    ok

def is_sorted_by_tbl :: ref Vec<(string * i64)> -> ref [i64] -> bool
fn is_sorted_by_tbl tbl order =
    let mut ok = true
    for i in 1i64 ..< order.length do
        if cmp_tbl_val tbl order[i - 1] order[i] > 0 then ok = false
    ok

def is_stable_pairs :: ref [(i64 * i64)] -> bool
fn is_stable_pairs arr =
    let mut ok = arr.length == 1000
    for i in 1i64 ..< arr.length do
        match (arr[i - 1], arr[i]) with
        | ((k0, o0), (k1, o1)) -> if !(k0 < k1 || (k0 == k1 && o0 < o1)) then ok = false
    ok

def make_curried_cmp :: own i64 -> (i64 -> i64)
fn make_curried_cmp a =
    let doubled = a * 2
    \b -> doubled - b * 2

test "Array.sort_with on 1000 i64 allocates only output copy and scratch" =
    let input = make_i64_input 1000
    let start = Alloc.snapshot ()
    let sorted = Array.sort_with (\a b -> a - b) (ref input)
    let used = Alloc.since start
    Test.is_true (used.allocs == 2 && used.reallocs == 0 && sorted.length == 1000 && is_sorted_i64 (ref sorted))

test "Array.__sort_with on 1000 i64 and 8-element temporary input has constant allocations" =
    let input = make_i64_input 1000
    let s1 = Alloc.snapshot ()
    let r1 = Array.__sort_with (\l r -> if deref r < deref l then 1i64 else 0i64) (ref input)
    let u1 = Alloc.since s1
    let s2 = Alloc.snapshot ()
    let tmp = new [i64](8, \i -> 8 - i)
    let r2 = Array.__sort_with (\l r -> if deref r < deref l then 1i64 else 0i64) (ref tmp)
    let u2 = Alloc.since s2
    Test.is_true (u1.allocs == 2 && u1.reallocs == 0 && is_sorted_i64 (ref r1) && u2.allocs == 2 && r2[0] == 1 && r2[7] == 8)

test "capturing ref Vec<(string * i64)> comparator allocates only output copy and scratch" =
    let tbl = make_table 1000
    let idx = new [i64](1000, \i -> i)
    let tbl_ref = ref tbl
    let s1 = Alloc.snapshot ()
    let r1 = Array.__sort_with (\l r -> cmp_tbl_ref tbl_ref l r) (ref idx)
    let u1 = Alloc.since s1
    let s2 = Alloc.snapshot ()
    let r2 = Array.sort_with (\a b -> cmp_tbl_val tbl_ref a b) (ref idx)
    let u2 = Alloc.since s2
    let mut same = r1.length == 1000 && r2.length == 1000
    for i in 0i64 ..< 1000 do
        if r1[i] != r2[i] then same = false
    Test.is_true (u1.allocs == 2 && u1.reallocs == 0 && u2.allocs == 2 && u2.reallocs == 0 && same && is_sorted_by_tbl tbl_ref (ref r2))

test "Array.sort_by with integer and string keys does not allocate per comparison" =
    let input = make_i64_input 1000
    let s1 = Alloc.snapshot ()
    let r1 = Array.sort_by (\x -> x % 97) (ref input)
    let u1 = Alloc.since s1
    let mut ok1 = r1.length == 1000
    for i in 1i64 ..< 1000 do
        if (r1[i - 1] % 97) > (r1[i] % 97) then ok1 = false
    let tbl = make_table 1000
    let idx = new [i64](1000, \i -> i)
    let tbl_ref = ref tbl
    let s2 = Alloc.snapshot ()
    let r2 = Array.sort_by (\i -> match Vec.at i tbl_ref with | (k, _) -> String.trim k) (ref idx)
    let u2 = Alloc.since s2
    // 5 constant structural allocations (keys vec, indices, sort copy, scratch, output) + 1000
    // projected strings (0 heap allocs per short key with PM16 inline SSO on 64-bit targets,
    // 1000 heap allocs on wasm32).
    Test.is_true (u1.allocs == 5 && ok1 && (u2.allocs == 5 || u2.allocs == 1005) && is_sorted_by_tbl tbl_ref (ref r2))

test "owned Drop capture, Copy+Drop elements, NaN, curried factory, and dynamic comparator" =
    let tag = "offset"
    let input = make_i64_input 200
    let s1 = Alloc.snapshot ()
    let r1 = Array.sort_with (\a b -> (a + tag.length) - (b + tag.length)) (ref input)
    let u1 = Alloc.since s1
    let fn_pairs = new [(i64 * (i64 -> i64))](8, \i -> ((8 - i) % 4, \x -> x + i))
    let sorted_pairs = Array.sort_with (\l r -> match (l, r) with | ((kl, _), (kr, _)) -> kl - kr) (ref fn_pairs)
    let p0_ok = match sorted_pairs[0] with | (k, f) -> k == 0 && f 0 == 0
    let p1_ok = match sorted_pairs[1] with | (k, f) -> k == 0 && f 0 == 4
    let pairs_ok = p0_ok && p1_ok
    let nan = 0.0 / 0.0
    let floats = [3.0, nan, 1.0, nan, 2.0]
    let sf = Array.sort_with (\a b -> if a < b then -1 elif a > b then 1 else 0) (ref floats)
    let nan_ok = sf[0] == 1.0 && sf[1] == 2.0 && sf[2] == 3.0 && sf[3] != sf[3] && sf[4] != sf[4]
    let curried_in = [5, 1, 4, 2, 3]
    let curried = Array.sort_with make_curried_cmp (ref curried_in)
    let curried_ok = curried[0] == 1 && curried[4] == 5
    let flag = input.length > 10
    let dyn_cmp: ref i64 -> ref i64 -> i64 =
        if flag then (\l r -> if deref r < deref l then 1i64 else 0i64)
        else (\l r -> if deref l < deref r then 1i64 else 0i64)
    let r2 = Array.__sort_with dyn_cmp (ref input)
    Test.is_true (u1.allocs == 2 && is_sorted_i64 (ref r1) && pairs_ok && nan_ok && curried_ok && is_sorted_i64 (ref r2))

test "stability preserves original order for equal keys across 1000 elements" =
    let pairs = new [(i64 * i64)](1000, \i -> ((i * 37) % 13, i))
    let r1 = Array.sort_with (\a b -> match (a, b) with | ((ka, _), (kb, _)) -> ka - kb) (ref pairs)
    let r2 = Array.sort_by (\p -> match p with | (k, _) -> k) (ref pairs)
    let r3 = Array.__sort_with (\l r -> match (deref l, deref r) with | ((kl, _), (kr, _)) -> kl - kr) (ref pairs)
    Test.is_true (is_stable_pairs (ref r1) && is_stable_pairs (ref r2) && is_stable_pairs (ref r3))
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 6);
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
}

/// PR34: comparator and projection traps propagate identically on native and WebAssembly at `-O0`
/// and `-O3` through the specialized sort paths.
#[test]
fn sort_with_comparator_traps_propagate_on_native_and_wasm() {
    let source = r#"test "Array.sort_with comparator trap propagates" =
    let xs = [3, 1, 42, 2]
    let r = Array.sort_with (\a b -> { assert (a != 42 && b != 42); a - b }) (ref xs)
    Test.is_true (r.length == 4)

test "Array.__sort_with capturing comparator trap propagates" =
    let limit = 42
    let xs = [3, 1, 42, 2]
    let r = Array.__sort_with (\l r -> { assert (deref l != limit && deref r != limit); deref l - deref r }) (ref xs)
    Test.is_true (r.length == 4)

test "Array.sort_by projection trap propagates" =
    let xs = [3, 1, 42, 2]
    let r = Array.sort_by (\x -> { assert (x != 42); x }) (ref xs)
    Test.is_true (r.length == 4)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 3);
            for result in &report.results {
                assert!(
                    result.failure.is_some(),
                    "{target:?} -O{optimization} {} should have trapped",
                    result.case.name
                );
            }
        }
    }
}

/// PR37: `stable_array_sort` omits per-element `zeroinitializer` stores, lowers `move_array_run`
/// to `@llvm.memcpy`, and runs stable small-run insertion sort across all run boundaries on
/// native and WebAssembly at `-O0` and `-O3` without leaking owned elements or altering NaN order.
#[test]
fn stable_sort_small_runs_boundary_stability_owned_leaks_and_nan() {
    let source = r#"record Item { key: i64, id: i64 }

def cmp_item :: own Item -> own Item -> i64
fn cmp_item l r = if l.key < r.key then -1 else if l.key > r.key then 1 else 0

def check_stable :: ref [Item] -> bool
fn check_stable xs =
    let mut ok = true
    for i in 1i64 ..< xs.length do
        let prev = xs[i - 1]
        let curr = xs[i]
        if !(prev.key < curr.key || (prev.key == curr.key && prev.id < curr.id)) then ok = false
    ok

def check_size :: own i64 -> bool
fn check_size n =
    let rev = new [Item](n, \i -> Item { key: (n - i) % 7, id: i })
    let asc = new [Item](n, \i -> Item { key: i / 3, id: i })
    let eq = new [Item](n, \i -> Item { key: 5, id: i })
    let rnd = new [Item](n, \i -> Item { key: ((i * 2654435761i64) ^ (i * 40503i64)) % 11, id: i })
    let s1 = Array.sort_with cmp_item (ref rev)
    let s2 = Array.sort_with cmp_item (ref asc)
    let s3 = Array.sort_with cmp_item (ref eq)
    let s4 = Array.sort_with cmp_item (ref rnd)
    let s5 = Array.__sort_with (\l r -> cmp_item (deref l) (deref r)) (ref rnd)
    let mut same = s4.length == n && s5.length == n
    for i in 0i64 ..< n do
        if s4[i].key != s5[i].key || s4[i].id != s5[i].id then same = false
    s1.length == n && s2.length == n && s3.length == n && same
        && check_stable (ref s1) && check_stable (ref s2) && check_stable (ref s3) && check_stable (ref s4)

def sort_owned_closures :: own i64 -> bool
fn sort_owned_closures n =
    let fns = new [(i64 * (i64 -> i64))](n, \i -> ((n - i) % 7, \x -> x + i))
    let sorted = Array.sort_with (\l r ->
        match (l, r) with
        | ((lk, _), (rk, _)) -> lk - rk) (ref fns)
    let mut ok = sorted.length == n
    for i in 1i64 ..< n do
        match (sorted[i - 1], sorted[i]) with
        | ((pk, pf), (ck, cf)) ->
            if !(pk < ck || (pk == ck && pf 0 < cf 0)) then ok = false
    ok

def sort_nested_arrays :: own i64 -> bool
fn sort_nested_arrays n =
    let rows = new [[i64]](n, \i -> [(n - i) % 5, i])
    let sorted = Array.__sort_with (\l r -> l[0] - r[0]) (ref rows)
    let mut ok = sorted.length == n
    for i in 1i64 ..< n do
        let p = sorted[i - 1][0] - sorted[i][0]
        if p > 0 then ok = false
        if p == 0 && sorted[i - 1][1] >= sorted[i][1] then ok = false
    ok

def sort_owned_vec_strings :: own i64 -> bool
fn sort_owned_vec_strings n =
    let mut words: Vec<string> = Vec.with_capacity n
    for i in 0i64 ..< n do
        words = Vec.push_owned ($"k_{(n - i) % 7}_id_{1000 + i}") words
    words = Vec.sort_withr (\l r -> String.compare l r) words
    let mut ok = Vec.length (ref words) == n
    for i in 1i64 ..< n do
        if String.compare (Vec.at (i - 1) (ref words)) (Vec.at i (ref words)) > 0 then ok = false
    ok

test "stability across insertion-sort and merge-pass boundary sizes" =
    let sizes = [0i64, 1, 2, 15, 16, 17, 23, 24, 25, 1000]
    let mut ok = true
    for n in sizes do
        if !check_size n then ok = false
    Test.is_true ok

test "owned closures, nested arrays, and string vecs sort stably with zero heap leaks" =
    let sizes = [0i64, 1, 2, 15, 16, 17, 23, 24, 25, 100]
    let start = Alloc.snapshot ()
    let mut ok = true
    for n in sizes do
        if !sort_owned_closures n then ok = false
        if !sort_nested_arrays n then ok = false
        if !sort_owned_vec_strings n then ok = false
    let used = Alloc.since start
    Test.is_true (ok && used.allocs > 0 && used.allocs == used.frees)

test "f64 NaN and signed zero ordering across boundary sizes" =
    let nan = 0.0 / 0.0
    let mut ok = true
    for n in [0i64, 1, 2, 15, 16, 17, 24, 25] do
        let xs = new [f64](n, \i ->
            if i % 5 == 0 then nan
            elif i % 5 == 1 then -0.0
            elif i % 5 == 2 then 0.0
            elif i % 5 == 3 then -((i as f64) + 1.0)
            else (i as f64) + 1.0)
        let sorted = Array.sort_with (\a b -> if a < b then -1 elif a > b then 1 else 0) (ref xs)
        if sorted.length != n then ok = false
        let mut seen_nan = false
        let mut neg_zeros = 0i64
        let mut pos_zeros = 0i64
        let mut first_zero_is_neg = true
        for i in 0i64 ..< n do
            let v = sorted[i]
            if v != v then seen_nan = true
            else
                if seen_nan then ok = false
                if i > 0 && sorted[i - 1] == sorted[i - 1] && sorted[i - 1] > v then ok = false
                if v == 0.0 then
                    if 1.0 / v < 0.0 then
                        neg_zeros = neg_zeros + 1
                    else
                        if neg_zeros == 0 && pos_zeros == 0 then first_zero_is_neg = false
                        pos_zeros = pos_zeros + 1
        if n >= 3 && (!first_zero_is_neg || neg_zeros == 0 || pos_zeros == 0) then ok = false
    Test.is_true ok
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        // `check_size` lowers via `stable_array_sort` with `@llvm.memcpy` tail runs, natural
        // element alignment (`align 8`), and no `zeroinitializer` element-clear stores.
        let memcpy = if wasm {
            "@llvm.memcpy.p0.p0.i32("
        } else {
            "@llvm.memcpy.p0.p0.i64("
        };
        assert!(
            ir.contains(memcpy),
            "expected {memcpy} in sort IR (wasm={wasm})"
        );
        assert!(
            !ir.contains("store %tz.record.Main.Item zeroinitializer"),
            "unexpected zeroinitializer store in Item sort IR (wasm={wasm})"
        );
        assert!(
            ir.contains("store %tz.record.Main.Item ") && ir.contains(", align 8"),
            "expected aligned Item stores in sort IR (wasm={wasm})"
        );
    }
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 3);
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
}

#[test]
fn pr39_array_fold_and_fold_owned_direct_call_zero_allocs() {
    let source = r#"def top_step :: own i64 -> own i64 -> i64 = \acc x -> acc * 10 + x

def scaled_step :: own i64 -> own i64 -> own i64 -> i64 = \scale acc x -> acc + scale * x

test "Array.fold and Array.fold_owned direct and pipe calls make zero closure allocations" =
    let empty: [i64] = []
    let one = [7i64]
    let many = [1i64, 2, 3, 4, 5]
    let weights = [10i64, 20, 30, 40, 50, 60]
    let tag1 = "captured_non_sso_string_payload_12345"
    let tag2 = "captured_non_sso_string_payload_67890"
    let wref = ref weights
    let tref = ref tag2
    let k = 3i64
    let s0 = Alloc.snapshot ()
    let a0 = Array.fold top_step 99 (ref empty)
    let a1 = Array.fold_owned top_step 4 (ref one)
    let a2 = Array.fold (\acc x -> acc * 10 + x) 0 (ref many)
    let a3 = Array.fold_owned (\acc x -> acc + k * x + wref[x] + (ref tag1).length) 0 (ref many)
    let a4 = Array.fold (scaled_step 5) 0 (ref many)
    let a5 = (ref many) |> Array.fold (\acc x -> acc * 10 + x + k) 0
    let a6 = [2i64, 4, 6] |> Array.fold_owned (\acc x -> acc + wref[x / 2] + k) 0
    let a7 = Array.foldr (\acc x -> acc + deref x + tref.length) 0 (ref many)
    let a8 = (ref many) |> Array.foldr (\acc x -> acc * 10 + deref x) 0
    let a9 = Array.fold_back (\x acc -> acc * 10 + x) 0 (ref many)
    let a10 = (ref many) |> Array.fold_back_owned (\x acc -> acc * 10 + x + k) 0
    let a11 = Array.foldr_back (\x acc -> acc * 10 + deref x) 0 (ref many)
    let stats = Alloc.since s0
    Test.equal (ref 99i64) (ref a0)
    Test.equal (ref 47i64) (ref a1)
    Test.equal (ref 12345i64) (ref a2)
    Test.equal (ref 430i64) (ref a3)
    Test.equal (ref 75i64) (ref a4)
    Test.equal (ref 45678i64) (ref a5)
    Test.equal (ref 99i64) (ref a6)
    Test.equal (ref 200i64) (ref a7)
    Test.equal (ref 12345i64) (ref a8)
    Test.equal (ref 54321i64) (ref a9)
    Test.equal (ref 87654i64) (ref a10)
    Test.equal (ref 54321i64) (ref a11)
    Test.equal (ref 0i64) (ref stats.allocs)
    Test.equal (ref 0i64) (ref stats.frees)

def run_owned_folds :: ref string -> ref [i64] -> ref [i64] -> ref [i64] -> bool = \base empty one many ->
    let r_empty = Array.fold_owned (\acc _x -> acc + "z") (base + "init") empty
    let r_one = Array.fold_owned (\acc x -> if x == 1 then base + "replaced_long_payload" else acc) (base + "first") one
    let r_many = many |> Array.fold_owned (\acc x -> acc + "_" + to_string x) (base + "seq")
    r_empty == "0123456789abcdef_0123456789abcdef_init"
        && r_one == "0123456789abcdef_0123456789abcdef_replaced_long_payload"
        && r_many == "0123456789abcdef_0123456789abcdef_seq_1_2_3_4"

test "Array.fold_owned with owned heap string state drops every intermediate accumulator" =
    let empty: [i64] = []
    let one = [1i64]
    let many = [1i64, 2, 3, 4]
    let base = "0123456789abcdef_0123456789abcdef_"
    let s0 = Alloc.snapshot ()
    let ok = run_owned_folds (ref base) (ref empty) (ref one) (ref many)
    let stats = Alloc.since s0
    Test.is_true ok
    Test.is_true (stats.allocs > 0)
    Test.equal (ref stats.allocs) (ref stats.frees)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        for line in ir.lines() {
            if line.contains("call ") {
                assert!(
                    !line.contains("@tz.fn.Array.fold") && !line.contains("@tz.apply."),
                    "expected inline direct fold loop without Array.fold/curried apply calls (wasm={wasm}): {line}"
                );
            }
        }
    }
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
            assert_eq!(report.results.len(), 2);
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
}

#[test]
fn pr39_array_fold_pipeline_falls_back_cleanly_past_specialization_limit() {
    use std::fmt::Write as _;
    let mut source = String::from(
        "def bump_and_slice :: ref mut i64 -> [i64] = \\calls ->\n    deref calls = deref calls + 1\n    [1i64, 2]\n\n",
    );
    for idx in 0..1026 {
        let _ = writeln!(
            source,
            "def f_{idx} :: own i64 -> own i64 -> own i64 -> i64 = \\k acc x -> acc + k * x + {idx}"
        );
    }
    source.push_str(
        "test \"capturing fold pipelines past 1024 specializations fall back without double-evaluating subject\" =\n    let mut calls = 0i64\n    let k = 3i64\n    let mut total = 0i64\n",
    );
    let mut expected_total = 0i64;
    for idx in 0..1026i64 {
        let _ = writeln!(
            source,
            "    total = total + (bump_and_slice (ref mut calls) |> Array.fold_owned (f_{idx} k) 0)"
        );
        expected_total += 3 * (1 + 2) + 2 * idx;
    }
    let _ = writeln!(source, "    Test.equal (ref 1026i64) (ref calls)");
    let _ = writeln!(
        source,
        "    Test.equal (ref {expected_total}i64) (ref total)"
    );

    let module = analyze(&source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(
        &module,
        &TestOptions {
            target: Target::Native,
            optimization: 0,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("Native -O0: {}", e.message));
    assert_eq!(report.results.len(), 1);
    assert!(
        report.results[0].failure.is_none(),
        "{:?}\n{}",
        report.results[0].failure,
        report.results[0].output
    );
}
