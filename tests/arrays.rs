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
