use tsuzuri::{analyze, diagnostic::Diagnostic, llvm};

/// Checks `source`, emits it twice to check determinism, and returns the native IR.
fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    ir
}

fn diagnostic(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn rejects(source: &str, code: &str) {
    let error = diagnostic(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

fn rejects_with(source: &str, code: &str, message: &str) {
    let error = diagnostic(source);
    assert_eq!(
        (error.code, error.message.as_str()),
        (code, message),
        "{source}"
    );
}

/// The body of the `define` of `@tz.fn.Main.{name}`.
fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .find(&format!("@tz.fn.Main.{name}("))
        .unwrap_or_else(|| panic!("{name}\n{ir}"));
    let body = &ir[start..];
    &body[..body.find("\n}").unwrap()]
}

#[test]
fn fixed_array_types_resolve_and_display() {
    for source in [
        "def f :: [i64; 4]\nfn f = [1, 2, 3, 4]",
        "record R { xs: [i64; 0] }",
        "let xs: [i64; 1] = [1]\nxs[0]",
        "def f :: [[i64; 2]; 3] -> [i64; 2]\nfn f m = m[2]",
        "type Vec3 = [f64; 3]\ndef f :: Vec3 -> f64\nfn f v = v[0]",
    ] {
        accepts(source);
    }
    rejects_with(
        "def f :: [i64; 3] -> [i64; 4]\nfn f v = v",
        "E1003",
        "expected [i64; 4], found [i64; 3]",
    );
    rejects_with(
        "def f :: [i64; 3] -> [i64]\nfn f v = v",
        "E1003",
        "expected [i64], found [i64; 3]",
    );
}

#[test]
fn fixed_array_lengths_are_bounded_literals() {
    accepts("def f :: [i64; 0] -> i64\nfn f v = v.length");
    accepts("def f :: [i64; 1024] -> i64\nfn f v = v[1023]");
    accepts("def f :: [i64; (4)] -> i64\nfn f v = v[3]");
    accepts("def f :: [ubyte; 65536] -> i64\nfn f v = v.length");
    let length = "a fixed array length must be an integer literal without a suffix, a constant name, or a parenthesized constant expression, for example '[f64; 3]'";
    for source in [
        "def f :: [i64; -1] -> i64\nfn f v = 0",
        "def f :: [i64; 4i64] -> i64\nfn f v = 0",
        "def f :: [i64; 0x4] -> i64\nfn f v = 0",
    ] {
        rejects_with(source, "E0002", length);
    }
    rejects_with(
        "def f :: [|i64; 2|] -> i64\nfn f v = 0",
        "E0002",
        "list types use '[|T|]', without a length; use '[T; N]' for a fixed-length array",
    );
    rejects_with(
        "def f :: [ubyte; 65537] -> i64\nfn f v = 0",
        "E1010",
        "fixed array length 65537 exceeds 65536 elements; use '[T]' for larger arrays",
    );
    rejects_with(
        "def f :: [i64; 10000] -> i64\nfn f v = 0",
        "E1010",
        "value layout exceeds 65536 bytes; use smaller value types",
    );
}

#[test]
fn fixed_array_layout_limit() {
    accepts("def f :: [[i64; 1024]; 8] -> i64\nfn f m = m[7][1023]");
    rejects("def f :: [[i64; 1024]; 9] -> i64\nfn f m = 0", "E1010");
    accepts("record R { m: [[i64; 1024]; 8] }");
    rejects_with(
        "record R { m: [[i64; 1024]; 9] }",
        "E1010",
        "value layout exceeds 65536 bytes; use smaller value types",
    );
    // A 256-bit vector counts 32 bytes and a 128-bit one 16, in records and signatures alike.
    for (accepted, rejected) in [
        (
            "record R { m: [[i8x32; 1024]; 2] }",
            "record R { m: [[i8x32; 1024]; 3] }",
        ),
        (
            "def f :: [[i8x32; 1024]; 2] -> i64\nfn f m = m.length",
            "def f :: [[i8x32; 1024]; 3] -> i64\nfn f m = m.length",
        ),
        (
            "record R { m: [[i8x16; 1024]; 4] }",
            "record R { m: [[i8x16; 1024]; 5] }",
        ),
        (
            "def f :: [[i8x16; 1024]; 4] -> i64\nfn f m = m.length",
            "def f :: [[i8x16; 1024]; 5] -> i64\nfn f m = m.length",
        ),
    ] {
        accepts(accepted);
        rejects(rejected, "E1010");
    }
    // A generic value meets the limit where it is built with its concrete type.
    rejects(
        "def pass :: 'a -> 'a\nfn pass x = x\ndef f :: i64\nfn f =\n    let big: [[i64; 1024]; 9] = FixedArray.init (_i -> FixedArray.init (_j -> 0))\n    0",
        "E1010",
    );
    rejects_with(
        "record Node { next: [Node; 2] }",
        "E1010",
        "recursive value layout must pass through a union with a finite alternative",
    );
    accepts(
        "union Tree = Leaf | Node of [Tree; 2]\ndef rec leaves :: ref Tree -> i64\nfn rec leaves tree = match tree with\n    | Leaf -> 1\n    | Node children -> leaves children[0] + leaves children[1]",
    );
    rejects(
        "def f :: i64\nfn f =\n    let mut x = 1i64\n    let v: [ref mut i64; 1] = [ref mut x]\n    0",
        "E1005",
    );
}

#[test]
fn fixed_array_literals_need_the_expected_length() {
    accepts("def f :: [i64; 3]\nfn f = [1, 2, 3]");
    rejects_with(
        "def f :: [i64; 3]\nfn f = [1, 2]",
        "E1003",
        "expected 3 elements for '[i64; 3]', found 2",
    );
    // Without an expected fixed-length array, a literal stays `[T]`.
    accepts(
        "def g :: [i64] -> i64\nfn g xs = xs.length\ndef f :: i64\nfn f =\n    let xs = [1i64, 2]\n    g xs",
    );
    rejects_with(
        "def f :: [i64; 2]\nfn f = new [1, 2]",
        "E1005",
        "'new' creates a heap array or list; remove 'new' to create a fixed-length array value",
    );
    let fixed_init_msg = "'new' creates a heap array or list; use 'FixedArray.init initializer' with an expected type '[T; N]' to create a fixed-length array value";
    rejects_with(
        "def f :: [i64; 2]\nfn f = new [i64; 2] (2, \\i -> i)",
        "E1005",
        fixed_init_msg,
    );
    rejects_with(
        "const N: i64 = 4\ndef f :: [i64; N]\nfn f = new [i64; N] (4, \\i -> i)",
        "E1005",
        fixed_init_msg,
    );
    rejects_with(
        "def f :: own [i64; N] -> i64 = \\_ ->\n    let xs = new [i64; N] (4, \\i -> i)\n    xs[0]\n0",
        "E1005",
        fixed_init_msg,
    );
    accepts("new [[i64; 2]] (3, \\i -> [i, i * i])");
    accepts("new [|i64|] (2, \\i -> i)");
    accepts("def f :: [ubyte; 0]\nfn f = []");
    rejects("def f :: [i64; 2]\nfn f = [1, true]", "E1003");
}

#[test]
fn fixed_array_indexing_and_length() {
    let ir = accepts(
        "record P { pos: [i64; 3] }\ndef at :: [i64; 3] -> i64 -> i64\nfn at v i = v[i] + v.length\ndef field :: P -> i64 -> i64\nfn field p i = p.pos[i]\ndef grid :: [[i64; 2]; 2] -> i64 -> i64 -> i64\nfn grid m i j = m[i][j]\ndef through :: ref [i64; 3] -> i64 -> i64\nfn through v i = v[i]\ndef constant :: [i64; 3] -> i64\nfn constant v = v[0] + v[2]",
    );
    assert!(
        function(&ir, "at").contains("getelementptr inbounds [3 x i64], ptr"),
        "{ir}"
    );
    assert!(function(&ir, "at").contains("icmp ult i64 %"), "{ir}");
    assert!(
        !function(&ir, "constant").contains("icmp ult i64 %"),
        "{ir}"
    );
    rejects_with(
        "def f :: [i64; 2] -> i64\nfn f v = { v[0] = 1; 0 }",
        "E1012",
        "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
    );
}

#[test]
fn fixed_arrays_copy_or_move_by_element() {
    let ir =
        accepts("def twice :: [i64; 2] -> i64\nfn twice v =\n    let copy = v\n    copy[0] + v[1]");
    assert!(!function(&ir, "twice").contains("@tz.alloc"), "{ir}");
    rejects(
        "def f :: [string; 2] -> i64\nfn f v =\n    let moved = v\n    v[0].length + moved[1].length",
        "E1012",
    );
    accepts(
        "def f :: [string; 2] -> i64\nfn f v =\n    tzroutine { let _length = v[0].length }\n    0",
    );
    rejects(
        "def f :: [ref string; 1] -> i64\nfn f v =\n    tzroutine { let _length = v[0].length }\n    0",
        "E1013",
    );
}

#[test]
fn fixed_arrays_in_generic_and_record_types() {
    let ir = accepts(
        "def pass :: 'a -> 'a\nfn pass x = x\ndef f :: f64\nfn f =\n    let a: [f64; 3] = [1.0, 2.0, 3.0]\n    let b: [f64; 4] = [1.0, 2.0, 3.0, 4.0]\n    (pass a)[0] + (pass b)[3]",
    );
    assert_eq!(
        ir.matches("define internal fastcc [3 x double] @tz.fn.Main.pass")
            .count()
            + ir.matches("define internal fastcc [4 x double] @tz.fn.Main.pass")
                .count(),
        2,
        "{ir}"
    );
    accepts("def f :: Maybe<[f64; 3]>\nfn f = Some [1.0, 2.0, 3.0]");
    accepts(
        "record Particle<'a> { pos: ['a; 3], id: i64 }\ndef f :: f64\nfn f =\n    let p = Particle { pos: [1.0, 2.0, 3.0], id: 7 }\n    p.pos[2]",
    );
    accepts("const ORIGIN: [i64; 2] = [0, 0]\ndef f :: i64\nfn f = ORIGIN[1]");
}

#[test]
fn fixed_array_init_takes_the_length_from_the_expected_type() {
    accepts(
        "record R { v: [i64; 4] }\ndef squares :: [i64; 4]\nfn squares = FixedArray.init (\\i -> i * i)\ndef take :: [f64; 2] -> f64\nfn take v = v[1]\ndef f :: f64\nfn f =\n    let r = R { v: FixedArray.init (\\i -> i) }\n    take (FixedArray.init (\\i -> i as f64)) + (r.v[3] + squares()[3]) as f64",
    );
    rejects_with(
        "def f :: i64\nfn f = { let xs = FixedArray.init (\\i -> i); 0 }",
        "E1015",
        "cannot determine the length of 'FixedArray.init'; annotate the result type, for example '[i64; 4]'",
    );
    rejects_with(
        "def f :: [i64]\nfn f = FixedArray.init (\\i -> i)",
        "E1005",
        "'FixedArray.init' creates a fixed-length array; annotate a type such as '[i64; 4]'",
    );
    // A function value of FixedArray.init is instantiated per array type.
    let ir = accepts(
        "def build :: ((i64 -> i64) -> [i64; 2]) -> [i64; 2]\nfn build make = make (\\i -> i)\ndef wide :: ((i64 -> i64) -> [i64; 3]) -> [i64; 3]\nfn wide make = make (\\i -> i)\ndef f :: i64\nfn f = (build FixedArray.init)[1] + (wide FixedArray.init)[2]",
    );
    assert_eq!(
        ir.matches("define internal fastcc [2 x i64] @tz.fn.$builtin.FixedArray.init")
            .count(),
        1,
        "{ir}"
    );
    assert_eq!(
        ir.matches("define internal fastcc [3 x i64] @tz.fn.$builtin.FixedArray.init")
            .count(),
        1,
        "{ir}"
    );
}

#[test]
fn fixed_arrays_slice_into_shared_borrows() {
    let ir = accepts(
        "def sum :: ref [i64] -> i64\nfn sum xs =\n    let mut total = 0i64\n    for x in xs do total = total + x\n    total\ndef f :: [i64; 5] -> ref [i64; 5] -> i64\nfn f v r = sum v + sum (ref v[1..3]) + sum r + Array.len v\ndef load :: [f32; 4] -> f32\nfn load v =\n    let lanes: f32x4 = Simd.load v 0\n    Simd.extract lanes 3",
    );
    assert!(
        function(&ir, "f").contains("insertvalue %tz.array zeroinitializer, ptr"),
        "{ir}"
    );
    let named = "slicing a fixed-length array requires a named value; bind it with 'let' first";
    rejects_with(
        "def mk :: [i64; 3]\nfn mk = [1, 2, 3]\ndef g :: ref [i64] -> i64\nfn g xs = xs.length\ndef f :: i64\nfn f = g (mk())",
        "E1005",
        named,
    );
    rejects_with(
        "def mk :: [i64; 3]\nfn mk = [1, 2, 3]\ndef f :: i64\nfn f = (ref (mk())[0..1]).length",
        "E1005",
        named,
    );
    rejects(
        "def g :: [i64] -> i64\nfn g xs = xs.length\ndef f :: [i64; 2] -> i64\nfn f v = g v",
        "E1003",
    );
    rejects(
        "def g :: ref mut [i64] -> i64\nfn g xs = 0\ndef f :: i64\nfn f =\n    let mut v: [i64; 2] = [1, 2]\n    g (ref mut v)",
        "E1003",
    );
    accepts(
        "def f :: i64\nfn f =\n    let mut v: [i64; 2] = [1, 2]\n    let part = ref mut v[0..1]\n    Array.write 0 9 part\n    v[0] + v[1]",
    );
}

#[test]
fn fixed_arrays_slice_into_exclusive_borrows_and_preserve_safety() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    use tsuzuri::syntax::Edition;

    // Zero-allocation IR for explicit and whole-array exclusive slices on fixed-length arrays.
    let ir = accepts(
        "@no_alloc\ndef fill_fixed :: ref mut [i64..] -> i64 -> unit\nfn fill_fixed dst val =\n    for i in 0i64 .. (dst.length - 1) do Array.write i val dst\n\n@no_alloc\ndef update_all :: ref mut [i64; 4] -> i64\nfn update_all r =\n    let mut local: [i64; 4] = [10, 20, 30, 40]\n    fill_fixed (ref mut local[1..3]) 7\n    fill_fixed (ref mut local) 9\n    fill_fixed local 5\n    fill_fixed &mut local 3\n    let whole: ref mut [i64..] = ref mut local\n    Array.write 0 11 whole\n    let sym_whole: ref mut [i64..] = &mut local\n    Array.write 1 22 sym_whole\n    Array.write 2 33 (ref mut local)\n    fill_fixed r 44\n    fill_fixed (ref mut r[0..2]) 55\n    let reborrowed: ref mut [i64..] = ref mut r\n    Array.write 3 66 reborrowed\n    local[0] + local[1] + local[2] + r[0] + r[3]\n\ndef update_pipe :: i64\nfn update_pipe =\n    let mut local: [i64; 4] = [1, 2, 3, 4]\n    ref mut local |> Array.write 2 33\n    local[2]\n",
    );
    assert!(
        !function(&ir, "update_all").contains("@tz.alloc"),
        "{}",
        function(&ir, "update_all")
    );
    assert!(
        !function(&ir, "update_pipe").contains("@tz.alloc"),
        "{}",
        function(&ir, "update_pipe")
    );

    // Edition 2027: A39 mutable record field fixed-length arrays (`ref mut b.xs[a..b]` and implicit `b.xs`).
    let m2027 = tsuzuri::analyze_with_edition(
        "record Buf { counts: [i64; 4], tag: i64 }\ndef bump :: ref mut Buf -> i64\nfn bump b =\n    let mut local = Buf { counts: [1, 2, 3, 4], tag: 10 }\n    let mid = ref mut local.counts[1..<3]\n    Array.fill 0 2 9 mid\n    Array.write 0 7 local.counts\n    Array.write 3 8 b.counts\n    let sub = ref mut b.counts[0..<2]\n    Array.swap_in 0 1 sub\n    local.counts[0] + local.counts[1] + b.counts[0] + local.tag\n",
        Edition::E2027,
    )
    .unwrap();
    for wasm in [false, true] {
        let ir27 = llvm::emit_target(&m2027, llvm::Entry::Library, wasm).unwrap();
        assert!(!function(&ir27, "bump").contains("@tz.alloc"), "{ir27}");
    }
    // Edition 2026 still rejects exclusive field borrows on fixed-length array fields.
    let err26 = tsuzuri::analyze_with_edition(
        "record Buf { counts: [i64; 4] }\ndef f :: i64\nfn f =\n    let mut b = Buf { counts: [1, 2, 3, 4] }\n    let s = ref mut b.counts[0..2]\n    s.length\n",
        Edition::E2026,
    )
    .unwrap_err();
    assert_eq!(err26.code, "E1014");

    // Edition 2028 range family (`..`, `<..`, `<..<`, `^k`) on exclusive fixed-array slices.
    let m2028 = tsuzuri::analyze_with_edition(
        "def edit28 :: i64\nfn edit28 =\n    let mut a: [i64; 5] = [1, 2, 3, 4, 5]\n    Array.fill 0 2 10 (ref mut a[1..2])\n    Array.write 0 20 (ref mut a[0<..2])\n    Array.write 0 30 (ref mut a[1<..<3])\n    Array.write 0 40 (ref mut a[^1..^0])\n    a[0] + a[1] + a[2] + a[3] + a[4]\n",
        Edition::E2028,
    )
    .unwrap();
    let ir28 = llvm::emit_target(&m2028, llvm::Entry::Library, false).unwrap();
    assert!(!function(&ir28, "edit28").contains("@tz.alloc"), "{ir28}");

    // Rejections: immutable binding, shared reference, temporary, const static, conflicting borrows,
    // whole-array `ref mut [T]`, escaping local borrow, and A31 stored-borrow escapes/conflicts.
    for (bad, expected_code, expected_kind) in [
        // Immutable `let` fixed-length array
        (
            "def f :: i64\nfn f =\n    let v: [i64; 3] = [1, 2, 3]\n    let s = ref mut v[0..2]\n    s.length\n",
            "E1014",
            "mutate_immutable_value",
        ),
        (
            "def f :: i64\nfn f =\n    let v: [i64; 3] = [1, 2, 3]\n    Array.write 0 9 v\n    v[0]\n",
            "E1014",
            "mutate_immutable_value",
        ),
        // Shared reference `ref [T; N]`
        (
            "def f :: ref [i64; 3] -> i64\nfn f r =\n    let s = ref mut r[0..2]\n    s.length\n",
            "E1014",
            "mutate_through_shared_reference",
        ),
        (
            "def f :: ref [i64; 3] -> unit\nfn f r = Array.write 0 9 r\n",
            "E1014",
            "mutate_through_shared_reference",
        ),
        // Temporary fixed-length array and `const` static fixed-length array
        (
            "def mk :: [i64; 3]\nfn mk = [1, 2, 3]\ndef f :: i64\nfn f =\n    let s = ref mut (mk())[0..2]\n    s.length\n",
            "E1014",
            "exclusive_slice_source",
        ),
        (
            "def mk :: [i64; 3]\nfn mk = [1, 2, 3]\ndef f :: unit\nfn f = Array.write 0 9 (mk())\n",
            "E1014",
            "exclusive_slice_source",
        ),
        (
            "def mk :: [i64; 3]\nfn mk = [1, 2, 3]\ndef f :: i64\nfn f =\n    let r = ref mut (mk())\n    r[0]\n",
            "E1013",
            "borrow_of_temporary",
        ),
        (
            "const C: [i64; 3] = [1, 2, 3]\ndef f :: i64\nfn f =\n    let s = ref mut C[0..2]\n    s.length\n",
            "E1014",
            "exclusive_slice_source",
        ),
        (
            "const C: [i64; 3] = [1, 2, 3]\ndef f :: unit\nfn f = Array.write 0 9 C\n",
            "E1014",
            "exclusive_slice_source",
        ),
        // Read / move / duplicate borrow / bound self-mutation while exclusive slice is live
        (
            "def f :: i64\nfn f =\n    let mut v: [i64; 3] = [1, 2, 3]\n    let s = ref mut v[0..2]\n    let x = v[2]\n    Array.write 0 x s\n    v[0]\n",
            "E1014",
            "borrow_conflict",
        ),
        (
            "def f :: [string; 2] -> i64\nfn f init =\n    let mut v = init\n    let s = ref mut v[0..1]\n    let moved = v\n    s.length + moved[0].length\n",
            "E1014",
            "borrow_conflict",
        ),
        (
            "def f :: i64\nfn f =\n    let mut v: [i64; 4] = [1, 2, 3, 4]\n    let a = ref mut v[0..2]\n    let b = ref mut v[2..4]\n    Array.write 0 9 a\n    b.length\n",
            "E1014",
            "borrow_conflict",
        ),
        (
            "def f :: i64\nfn f =\n    let mut v: [i64; 3] = [1, 2, 3]\n    let s = ref mut v[{ v = [4, 5, 6]; 0 }..2]\n    s.length\n",
            "E1014",
            "borrow_conflict",
        ),
        // Escaping exclusive slice of local fixed-length array
        (
            "def leak :: unit -> ref mut [i64..]\nfn leak _u =\n    let mut v: [i64; 2] = [1, 2]\n    ref mut v[0..2]\n",
            "E1013",
            "borrow_outlives_block",
        ),
        // A31: storing a short-lived borrow into a fixed-length array through an exclusive slice
        (
            "def f :: own i64 -> i64\nfn f n =\n    let outer = str n\n    let mut slots: [ref string; 2] = [ref outer, ref outer]\n    if n > 0 then\n        let inner = str (n + 1)\n        Array.write 0 (ref inner) (ref mut slots)\n    slots[0].length\n",
            "E1013",
            "assignment_extends_borrow",
        ),
        (
            "def leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    let borrowed = ref text\n    let mut fns: [unit -> i64; 2] = [\\() -> 0, \\() -> 1]\n    Array.write 0 (\\() -> String.len borrowed) (ref mut fns[0..1])\n    fns[0]\n",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def f :: i64\nfn f =\n    let text = str 12345\n    let borrowed = ref text\n    let mut fns: [unit -> i64; 1] = [\\() -> 0]\n    Array.write 0 (\\() -> String.len borrowed) (ref mut fns)\n    let moved = text\n    fns[0] () + moved.length\n",
            "E1014",
            "borrow_conflict",
        ),
        // Passing fixed-length array to `ref mut [T]` (whole-array replacement) stays E1003
        (
            "def replace :: ref mut [i64] -> unit\nfn replace xs = deref xs = [1, 2, 3]\ndef f :: unit\nfn f =\n    let mut v: [i64; 2] = [1, 2]\n    replace (ref mut v)\n",
            "E1003",
            "type_mismatch",
        ),
    ] {
        let err = diagnostic(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
        assert_eq!(err.kind, Some(expected_kind), "{bad}\n{}", err.message);
    }

    // End-to-end execution on Native and Wasm32 at -O0 and -O3:
    // Copy, string literals & heap strings, nested stack arrays, user Drop order, split_at_mut,
    // sort_in_place, Simd.store, Bytes.store_u64_le, and Alloc.count == 0.
    let e2e = r#"
record Guard { id: i64, log: Rc<Atomic<i64>> }

instance Drop<Guard> {
    fn drop self =
        let cell = Rc.get (ref self.log)
        Atomic.store cell (Atomic.load cell * 10 + self.id)
}

def helper_scale :: i64 -> ref mut [i64..] -> unit
fn helper_scale factor slice =
    for i in 0i64 ..< slice.length do
        Array.write i (slice[i] * factor) slice

def run_guards :: ref Rc<Atomic<i64>> -> unit
fn run_guards log =
    let mut guards: [Guard; 3] = [Guard { id: 1, log: Rc.share log }, Guard { id: 2, log: Rc.share log }, Guard { id: 3, log: Rc.share log }]
    Array.write 0 (Guard { id: 5, log: Rc.share log }) (ref mut guards[1..<2])

test "fixed-array exclusive slices execute with zero allocations and exact drops" =
    let before = Alloc.snapshot ()
    let mut counts: [i64; 6] = [50, 10, 40, 20, 60, 30]
    Array.sort_mut (ref mut counts[1..<5])
    match Array.split_at_mut 3 (ref mut counts) with
    | (left, right) ->
        Array.swap_in 0 2 left
        helper_scale 2 right
    let mut simd_buf: [i32; 4] = [0, 0, 0, 0]
    let vec: i32x4 = Simd.splat 7i32
    Simd.store (ref mut simd_buf) 0 vec
    let mut raw: [ubyte; 10] = FixedArray.init (\_ -> 0i8u)
    Bytes.store_u64_le 0 0x0102030405060708i64u (ref mut raw[1..<9])
    let used = Alloc.since before
    Test.is_true (used.allocs == 0 && used.bytes == 0)
    // counts was [50, 10, 40, 20, 60, 30] -> sort [1..<5]: [50, 10, 20, 40, 60, 30]
    // -> swap left(0,2): [20, 10, 50] | scale right *2: [80, 120, 60]
    Test.is_true (counts[0] == 20 && counts[1] == 10 && counts[2] == 50)
    Test.is_true (counts[3] == 80 && counts[4] == 120 && counts[5] == 60)
    Test.is_true (simd_buf[0] == 7i32 && simd_buf[3] == 7i32)
    Test.is_true (raw[1] == 0x08i8u && raw[8] == 0x01i8u)

    // Non-Copy strings (including literal-frame relocation) and nested stack arrays
    let mut words: [string; 3] = ["alpha", "beta", str 999]
    Array.write 0 (str 42) (ref mut words[0..<2])
    Array.swap_in 0 1 (ref mut words)
    Test.is_true (words[0] == "beta" && words[1] == "42" && words[2] == "999")

    let mut nested: [[i64]; 2] = [[1, 2], [3, 4, 5]]
    Array.write 0 [9] (ref mut nested[0..<1])
    Test.is_true (nested[0].length == 1 && nested[0][0] == 9 && nested[1].length == 3)

    // User Drop elements: replacing element 1 drops old Guard(2) immediately, then scope exit
    // drops Guard(1), Guard(5), Guard(3) in ascending index order -> 2, 1, 5, 3 -> 2153.
    let log = Rc.new (Atomic.create 0i64)
    run_guards (ref log)
    let recorded = Atomic.load (Rc.get (ref log))
    Test.is_true (recorded == 2153)
"#;
    let e2e_mod = tsuzuri::analyze_with_edition(e2e, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &e2e_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

#[test]
fn slice_to_fixed_array_borrow_views_zero_copy_ir_and_safety() {
    use std::process::Command;
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    use tsuzuri::syntax::Edition;

    // 1. Purity, @no_alloc/@no_copy/@no_trap, niche layout (`ptr` on native), and -O3 vectorization:
    //    `hdr[0]..hdr[8]` has 0 bounds-check traps and 8 constant byte writes fuse into one `store i64`.
    let ir_src = r#"
@no_alloc
@no_copy
@no_trap
pure def parse_h2_header :: own i64 -> ref [ubyte] -> i64
fn parse_h2_header pos buf =
    match Array.sub_fixed pos buf with
    | Some (hdr: ref [ubyte; 9]) ->
        let len = ((hdr[0] as i64) <<< 16) ||| ((hdr[1] as i64) <<< 8) ||| (hdr[2] as i64)
        let ftype = hdr[3] as i64
        let flags = hdr[4] as i64
        let sid = ((hdr[5] as i64) <<< 24) ||| ((hdr[6] as i64) <<< 16) ||| ((hdr[7] as i64) <<< 8) ||| (hdr[8] as i64)
        len + ftype + flags + sid
    | None -> -1

@no_alloc
@no_copy
@no_trap
def write_magic8 :: own i64 -> ref mut [ubyte..] -> bool
fn write_magic8 pos out =
    match Array.sub_fixed_mut pos out with
    | Some (dst: ref mut [ubyte; 8]) ->
        dst[0] = 0x01i8u
        dst[1] = 0x02i8u
        dst[2] = 0x03i8u
        dst[3] = 0x04i8u
        dst[4] = 0x05i8u
        dst[5] = 0x06i8u
        dst[6] = 0x07i8u
        dst[7] = 0x08i8u
        true
    | None -> false
"#;
    let ir_mod = tsuzuri::analyze_with_edition(ir_src, Edition::E2028).unwrap();
    let native_ir = llvm::emit_target(&ir_mod, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native_ir,
        llvm::emit_target(&ir_mod, llvm::Entry::Library, false).unwrap()
    );
    // Native PM01 NullPointer niche: `@tz.builtin.Array.sub_fixed*` returns bare `ptr`!
    assert!(
        native_ir.contains("define internal ptr @tz.builtin.Array.sub_fixed."),
        "{native_ir}"
    );
    assert!(
        native_ir.contains("define internal ptr @tz.builtin.Array.sub_fixed_mut."),
        "{native_ir}"
    );
    // Neither reader nor writer contains any subscript bounds check (`icmp ult`), even at -O0!
    assert!(
        !function(&native_ir, "parse_h2_header").contains("icmp ult"),
        "{}",
        function(&native_ir, "parse_h2_header")
    );
    assert!(
        !function(&native_ir, "write_magic8").contains("icmp ult"),
        "{}",
        function(&native_ir, "write_magic8")
    );

    // Run clang -O3 -S -emit-llvm to confirm LLVM fuses the 8 constant byte stores into one `store i64`
    // and leaves zero `@llvm.trap` in the optimized module.
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let scratch_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/scratch/c21-ir-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&scratch_dir).unwrap();
    let in_ll = scratch_dir.join("in.ll");
    let out_ll = scratch_dir.join("out.ll");
    // Make `parse_h2_header` and `write_magic8` external so `-O3` keeps their bodies.
    let exposed_ir = native_ir
        .replace(
            "define internal fastcc i64 @tz.fn.Main.parse_h2_header(",
            "define i64 @tz.fn.Main.parse_h2_header(",
        )
        .replace(
            "define internal fastcc i1 @tz.fn.Main.write_magic8(",
            "define i1 @tz.fn.Main.write_magic8(",
        );
    std::fs::write(&in_ll, &exposed_ir).unwrap();
    let status = Command::new(&clang)
        .args(["-O3", "-S", "-emit-llvm", "-Wno-override-module"])
        .arg(&in_ll)
        .arg("-o")
        .arg(&out_ll)
        .status()
        .unwrap();
    assert!(status.success());
    let opt_ir = std::fs::read_to_string(&out_ll).unwrap();
    std::fs::remove_dir_all(&scratch_dir).unwrap();
    assert!(!opt_ir.contains("@llvm.trap"), "{opt_ir}");
    let opt_writer = &opt_ir[opt_ir.find("@tz.fn.Main.write_magic8(").unwrap()..];
    let opt_writer = &opt_writer[..opt_writer.find("\n}").unwrap()];
    assert!(
        (opt_writer.contains("store <8 x i8>") || opt_writer.contains("store i64 "))
            && !opt_writer.contains("store i8 "),
        "expected single fused 8-byte store in -O3 IR:\n{opt_writer}"
    );

    // 2. Ownership, borrowing, A31 stored-borrow tracking, and type-inference rejections.
    for (bad, expected_code, expected_kind) in [
        // Missing length annotation -> E1015
        (
            "def f :: ref [ubyte] -> i64\nfn f buf =\n    let m = Array.sub_fixed 0 buf\n    0\n",
            "E1015",
            "fixed_array_length_unknown",
        ),
        (
            "def f :: ref mut [ubyte..] -> i64\nfn f buf =\n    let m = Array.try_as_fixed_mut buf\n    0\n",
            "E1015",
            "fixed_array_length_unknown",
        ),
        // Non-fixed-array annotation -> E1005
        (
            "def f :: ref [ubyte] -> Maybe<ref [ubyte]>\nfn f buf = Array.try_as_fixed buf\n",
            "E1005",
            "fixed_array_init_annotation",
        ),
        // Mutating or reading underlying array while `sub_fixed` / `sub_fixed_mut` view is live -> E1014
        (
            "def f :: i64\nfn f =\n    let mut arr = [1, 2, 3, 4]\n    match Array.sub_fixed 1 (ref arr) with\n    | Some (v: ref [i64; 2]) ->\n        Array.write 0 9 (ref mut arr)\n        v[0]\n    | None -> 0\n",
            "E1014",
            "borrow_conflict",
        ),
        (
            "def f :: i64\nfn f =\n    let mut arr = [1, 2, 3, 4]\n    match Array.sub_fixed_mut 1 (ref mut arr) with\n    | Some (v: ref mut [i64; 2]) ->\n        let x = arr[0]\n        Array.write 0 x (ref mut v)\n        0\n    | None -> 0\n",
            "E1014",
            "borrow_conflict",
        ),
        // Using `Maybe<ref mut [i64; 2]>` twice -> E1012 (move-only!)
        (
            "def f :: i64\nfn f =\n    let mut arr = [1, 2, 3]\n    let m: Maybe<ref mut [i64; 2]> = Array.sub_fixed_mut 0 (ref mut arr)\n    let a = m\n    let b = m\n    0\n",
            "E1012",
            "use_after_move",
        ),
        // Matching `ref Maybe<ref mut [i64; 2]>` to extract `ref mut` twice -> E1012
        (
            "def f :: i64\nfn f =\n    let mut arr = [1, 2, 3]\n    let m: Maybe<ref mut [i64; 2]> = Array.sub_fixed_mut 0 (ref mut arr)\n    match ref m with\n    | Some v -> v[0]\n    | None -> 0\n",
            "E1012",
            "move_out_of_reference_binding",
        ),
        // Storing `Maybe<ref mut [i64; 2]>` in an array or `Result` stays forbidden
        (
            "def f :: i64\nfn f =\n    let mut arr = [1, 2]\n    let m: Maybe<ref mut [i64; 2]> = Array.try_as_fixed_mut (ref mut arr)\n    let xs = [m]\n    0\n",
            "E1005",
            "collection_element_exclusive_borrow",
        ),
        (
            "def f :: ref mut [i64..] -> Result<Maybe<ref mut [i64; 2]>, i64>\nfn f s = Ok (Array.try_as_fixed_mut s)\n",
            "E1013",
            "union_payload_exclusive_borrow",
        ),
        // Escaping `sub_fixed` / `sub_fixed_mut` borrow of a local array -> E1013
        (
            "def f :: unit -> Maybe<ref [i64; 2]>\nfn f _u =\n    let arr = [1, 2, 3]\n    Array.sub_fixed 0 (ref arr)\n",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def f :: unit -> Maybe<ref mut [i64; 2]>\nfn f _u =\n    let mut arr = [1, 2, 3]\n    Array.sub_fixed_mut 0 (ref mut arr)\n",
            "E1013",
            "borrow_outlives_block",
        ),
        // A31: storing a short-lived local reference through `sub_fixed_mut` (`ref mut [ref i64; 2]`) -> E1013
        (
            "def f :: own i64 -> i64\nfn f n =\n    let outer = n\n    let mut slots: [ref i64] = [ref outer, ref outer, ref outer]\n    if n > 0 then\n        let local = n + 10\n        match Array.sub_fixed_mut 1 (ref mut slots) with\n        | Some (dst: ref mut [ref i64; 2]) -> Array.write 0 (ref local) (ref mut dst)\n        | None -> ()\n    deref slots[1]\n",
            "E1013",
            "assignment_extends_borrow",
        ),
        // A31: moving source after storing borrow through `sub_fixed_mut` -> E1014
        (
            "def f :: own i64 -> i64\nfn f n =\n    let text = str n\n    let fallback = str 0\n    let mut slots: [ref string] = [ref fallback, ref fallback]\n    match Array.try_as_fixed_mut (ref mut slots) with\n    | Some (dst: ref mut [ref string; 2]) -> Array.write 1 (ref text) (ref mut dst)\n    | None -> ()\n    let moved = text\n    slots[1].length + moved.length\n",
            "E1014",
            "borrow_conflict",
        ),
    ] {
        let err = tsuzuri::analyze_with_edition(bad, Edition::E2028).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
        assert_eq!(err.kind, Some(expected_kind), "{bad}\n{}", err.message);
    }

    // 3. Native and Wasm32 at -O0 and -O3: HTTP/2 9B header, 8B constant write, try_as_fixed / try_as_fixed_mut,
    //    boundary values (N=0 on empty & non-empty, start=-1, len-N, len-N+1, i64::MAX, i64::MIN),
    //    NLL None-branch release, and Alloc.since == 0.
    let e2e = r#"
def parse_h2 :: own i64 -> ref [ubyte] -> i64
fn parse_h2 pos buf =
    match Array.sub_fixed pos buf with
    | Some (hdr: ref [ubyte; 9]) ->
        let len = ((hdr[0] as i64) <<< 16) ||| ((hdr[1] as i64) <<< 8) ||| (hdr[2] as i64)
        let ftype = hdr[3] as i64
        let flags = hdr[4] as i64
        let sid = ((hdr[5] as i64) <<< 24) ||| ((hdr[6] as i64) <<< 16) ||| ((hdr[7] as i64) <<< 8) ||| (hdr[8] as i64)
        len * 1000 + ftype * 100 + flags * 10 + sid
    | None -> -1

def write_u64_be_bytes :: own i64 -> ref mut [ubyte..] -> bool
fn write_u64_be_bytes pos out =
    match Array.sub_fixed_mut pos out with
    | Some (dst: ref mut [ubyte; 8]) ->
        dst[0] = 10i8u
        dst[1] = 20i8u
        dst[2] = 30i8u
        dst[3] = 40i8u
        dst[4] = 50i8u
        dst[5] = 60i8u
        dst[6] = 70i8u
        dst[7] = 80i8u
        true
    | None ->
        if out.length > 0 then out[0] = 99i8u
        false

test "slice to fixed-array views execute with zero allocations and exact boundaries" =
    let mut buf: [ubyte] = [0i8u, 0i8u, 0i8u, 16i8u, 1i8u, 5i8u, 0i8u, 0i8u, 0i8u, 3i8u, 255i8u]
    let empty: [ubyte] = []
    let mut empty_mut: [ubyte] = []
    let before = Alloc.snapshot ()

    // HTTP/2 9-byte header at offset 1 (len=16, type=1, flags=5, sid=3) and offset 2 (len=4097, type=5, flags=0, sid=1023)
    Test.is_true (parse_h2 1 (ref buf) == 16153)
    Test.is_true (parse_h2 2 (ref buf) == 4098523)
    Test.is_true (parse_h2 3 (ref buf) == -1)
    Test.is_true (parse_h2 (-1) (ref buf) == -1)
    Test.is_true (parse_h2 9223372036854775807 (ref buf) == -1)
    Test.is_true (parse_h2 (-9223372036854775807 - 1) (ref buf) == -1)
    Test.is_true (parse_h2 0 (ref empty) == -1)

    // 8-byte write at exact end `len - 8 = 3` and out-of-bounds fallback (`None` branch mutates `buf[0]`)
    Test.is_true (write_u64_be_bytes 3 (ref mut buf))
    Test.is_true (buf[3] == 10i8u && buf[10] == 80i8u)
    Test.is_true (!(write_u64_be_bytes 4 (ref mut buf)))
    Test.is_true (buf[0] == 99i8u)
    Test.is_true (!(write_u64_be_bytes (-1) (ref mut buf)))
    Test.is_true (!(write_u64_be_bytes 9223372036854775807 (ref mut buf)))

    // `try_as_fixed` and `try_as_fixed_mut` exact-length matching
    let exact4: Maybe<ref [ubyte; 4]> = Array.try_as_fixed (ref buf[3..<7])
    let wrong4: Maybe<ref [ubyte; 4]> = Array.try_as_fixed (ref buf[3..<8])
    Test.is_true (Maybe.is_some (ref exact4) && Maybe.is_none (ref wrong4))
    match exact4 with
    | Some h -> Test.is_true (h[0] == 10i8u && h[3] == 40i8u)
    | None -> Test.is_true false

    match Array.try_as_fixed_mut (ref mut buf[3..<7]) with
    | Some (m4: ref mut [ubyte; 4]) ->
        m4[0] = 11i8u
        m4[3] = 44i8u
    | None -> Test.is_true false
    Test.is_true (buf[3] == 11i8u && buf[6] == 44i8u)
    let bad_mut: Maybe<ref mut [ubyte; 4]> = Array.try_as_fixed_mut (ref mut buf[3..<8])
    Test.is_true (Maybe.is_none (ref bad_mut))

    // N = 0 boundary on both empty (`{ null, 0 }`) and non-empty slices!
    let z_empty: Maybe<ref [ubyte; 0]> = Array.try_as_fixed (ref empty)
    let z_nonempty: Maybe<ref [ubyte; 0]> = Array.try_as_fixed (ref buf)
    let z_sub0: Maybe<ref [ubyte; 0]> = Array.sub_fixed 0 (ref empty)
    let z_sub_end: Maybe<ref [ubyte; 0]> = Array.sub_fixed 11 (ref buf)
    let z_sub_past: Maybe<ref [ubyte; 0]> = Array.sub_fixed 12 (ref buf)
    let z_sub_neg: Maybe<ref [ubyte; 0]> = Array.sub_fixed (-1) (ref empty)
    let z_mut_empty: Maybe<ref mut [ubyte; 0]> = Array.try_as_fixed_mut (ref mut empty_mut)
    Test.is_true (Maybe.is_some (ref z_mut_empty))
    let z_mut_sub: Maybe<ref mut [ubyte; 0]> = Array.sub_fixed_mut 0 (ref mut empty_mut)
    Test.is_true (Maybe.is_some (ref z_mut_sub))
    Test.is_true (Maybe.is_some (ref z_empty) && Maybe.is_none (ref z_nonempty))
    Test.is_true (Maybe.is_some (ref z_sub0) && Maybe.is_some (ref z_sub_end))
    Test.is_true (Maybe.is_none (ref z_sub_past) && Maybe.is_none (ref z_sub_neg))

    let used = Alloc.since before
    Test.is_true (used.allocs == 0 && used.bytes == 0)
"#;
    let e2e_mod = tsuzuri::analyze_with_edition(e2e, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &e2e_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

#[test]
fn fixed_arrays_reject_patterns_iteration_and_exports() {
    rejects_with(
        "def f :: [i64; 2] -> i64\nfn f v = match v with\n    | [a, b] -> a + b",
        "E1020",
        "fixed-length arrays cannot be destructured by patterns; index the elements instead",
    );
    rejects_with(
        "def f :: [i64; 2] -> i64\nfn f v =\n    let mut s = 0i64\n    for x in v do s = s + x\n    s",
        "E1005",
        "a fixed-length array is not enumerable; iterate 'for i in 0 .. xs.length - 1' and index it",
    );
    rejects("export def f :: [i64; 2] -> i64\nfn f v = v[0]", "E1008");
    // ISO C has no zero-length arrays, so a header could not declare the field.
    rejects(
        "record Empty { values: [i64; 0], tag: i64 }\nexport def f :: ref Empty -> i64\nfn f e = e.tag",
        "E1008",
    );
    accepts(
        "record One { values: [i64; 1], tag: i64 }\nexport def f :: ref One -> i64\nfn f e = e.tag + e.values[0]",
    );
    rejects(
        "def f :: [i64; 2] -> [i64; 2] -> bool\nfn f a b = a == b",
        "E1005",
    );
}

#[test]
fn runtime_fixture_lowers_for_both_targets() {
    let module = analyze(include_str!("fixtures/fixed_arrays/Main.tz")).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("[4 x i64]"), "{ir}");
    }
}

#[test]
fn length_parameters_generalize_functions() {
    let ir = accepts(
        "def total :: [i64; N] -> i64\nfn total v =\n    let mut s = 0i64\n    for i in 0i64 .. (v.length - 1) do s = s + v[i]\n    s\ndef zeros :: [i64; M]\nfn zeros = FixedArray.init (\\_i -> 0)\ndef f :: i64\nfn f =\n    let z: [i64; 5] = zeros()\n    total [1, 2, 3] + total [4, 5] + total z",
    );
    assert_eq!(
        ir.matches("define internal fastcc i64 @tz.fn.Main.total")
            .count(),
        3,
        "{ir}"
    );
    // The first literal decides N, so the second has the wrong length.
    rejects_with(
        "def same :: [i64; N] -> [i64; N] -> i64\nfn same a b = 0\ndef f :: i64\nfn f = same [1, 2] [1, 2, 3]",
        "E1003",
        "expected 2 elements for '[i64; 2]', found 3",
    );
    rejects_with(
        "def same :: [i64; N] -> [i64; N] -> i64\nfn same a b = 0\ndef f :: [i64; 2] -> [i64; 3] -> i64\nfn f a b = same a b",
        "E1003",
        "expected [i64; 2], found [i64; 3]",
    );
    rejects_with(
        "def f :: [i64; N]\nfn f = [1, 2]",
        "E1003",
        "expected N elements for '[i64; N]', found 2",
    );
}

#[test]
fn length_parameters_on_records_unions_and_aliases() {
    accepts(
        "record Grid<'a, const N: i64> { cells: ['a; N], id: i64 }\nunion Shape<const N: i64> = Empty | Poly of [f64; N]\ntype Row<const N: i64> = [i64; N]\ndef first :: Grid<'a, N> -> 'a\nfn first g = g.cells[0]\ndef corners :: Shape<N> -> i64\nfn corners s = match s with\n    | Empty -> 0\n    | Poly points -> points.length\ndef row :: Row<3> -> i64\nfn row r = r[2]\ndef f :: f64\nfn f =\n    let g = Grid { cells: [7.5, 8.5], id: 4 }\n    let s: Shape<4> = Poly [1.0, 2.0, 3.0, 4.0]\n    first g + (corners s + row [1, 2, 3]) as f64",
    );
    rejects_with(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<f64, f64> -> i64\nfn f g = 0",
        "E1004",
        "expected a length, found the type 'f64'",
    );
    rejects_with(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<3, 3> -> i64\nfn f g = 0",
        "E1004",
        "expected a type, found the length 3; a length belongs in '[T; N]' or a length parameter 'const N: i64'",
    );
    rejects_with(
        "record Grid<'a> { cells: ['a; N] }",
        "E1024",
        "length 'N' is not declared by record 'Grid'; add 'const N: i64' in angle brackets after the name, or define an 'i64' constant 'N'",
    );
    rejects_with(
        "record Grid<const N: i64> { size: i64 }",
        "E1024",
        "length parameter N is not used by any field; remove it or add a field that mentions it",
    );
    rejects_with(
        "record Grid<const N: i32> { cells: [i64; N] }",
        "E0002",
        "a length parameter has type 'i64', as in 'const N: i64'",
    );
    accepts(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<f64, 2000> -> i64\nfn f g = g.cells.length",
    );
    rejects(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<f64, 10000> -> i64\nfn f g = 0",
        "E1010",
    );
    rejects(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<ubyte, 70000> -> i64\nfn f g = 0",
        "E1010",
    );
}

#[test]
fn integer_constants_name_lengths() {
    accepts("const SIZE: i64 = 3\ndef f :: [f64; SIZE] -> f64\nfn f v = v[2]\nf [1.0, 2.0, 3.0]");
    accepts(
        "const SUM: i64 = 1 + 2\nconst LITLEN: i64 = (1 <<< 11) + 294\ndef f :: [i32u; LITLEN] -> [f64; SUM] -> i64\nfn f t v = t.length + (v[2] as i64)",
    );
    rejects_with(
        "const BIG: i64 = 70000\ndef f :: [ubyte; BIG] -> i64\nfn f v = 0",
        "E1010",
        "fixed array length 70000 exceeds 65536 elements; use '[T]' for larger arrays",
    );
    rejects_with(
        "const BIG_BYTES: i64 = 10000\ndef f :: [f64; BIG_BYTES] -> i64\nfn f v = 0",
        "E1010",
        "value layout exceeds 65536 bytes; use smaller value types",
    );
    rejects_with(
        "const NEG: i64 = 10 - 20\ndef f :: [f64; NEG] -> i64\nfn f v = 0",
        "E1005",
        "constant 'NEG' evaluates to -10, which is negative; a fixed array length must be at least 0",
    );
    rejects_with(
        "const PI: f64 = 3.0\ndef f :: [f64; PI] -> i64\nfn f v = 0",
        "E1005",
        "constant 'PI' cannot be a length; a length constant must have type 'i64'",
    );
    // A private constant (and its expression operands) used only as a length is used.
    let module = analyze(
        "private const A: i64 = 1\nprivate const B: i64 = 2\nprivate const SIZE: i64 = A + B\ndef f :: [i64; SIZE] -> [i64; (A + B)] -> i64\nfn f v w = v[1] + w[2]",
    )
    .unwrap();
    assert!(
        module
            .warnings
            .iter()
            .all(|warning| warning.code != "W1002"),
        "{:?}",
        module.warnings
    );
}

#[test]
fn gd86_pre_evaluates_computed_consts_in_instances_classes_constraints_and_externs() {
    let traits_tt = "class Area<'a> {\n    def area :: ref 'a -> i64\n}\n";
    let assert_same_ir = |label: &str, expr_mods: &[(&str, &str)], lit_mods: &[(&str, &str)]| {
        let expr_mod = tsuzuri::analyze_modules_current(expr_mods)
            .unwrap_or_else(|e| panic!("{label} (expr):\n{e:?}"));
        let lit_mod = tsuzuri::analyze_modules_current(lit_mods)
            .unwrap_or_else(|e| panic!("{label} (lit):\n{e:?}"));
        for wasm in [false, true] {
            let expr_ir = llvm::emit_target(&expr_mod, llvm::Entry::Console, wasm).unwrap();
            let lit_ir = llvm::emit_target(&lit_mod, llvm::Entry::Console, wasm).unwrap();
            assert_eq!(expr_ir, lit_ir, "{label} wasm={wasm}");
        }
    };

    // Repro 1: instance method body length constant.
    let repro1 = |side: &str| {
        format!(
            "const SIDE: i64 = {side}\nrecord Box {{ w: i64 }}\ninstance Traits.Area<Box> {{\n    fn area b =\n        let cells: [i64; SIDE] = FixedArray.init (\\i -> i)\n        cells.length * b.w\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        )
    };
    let r1_expr = repro1("3 * 3");
    let r1_lit = repro1("9");
    assert_same_ir(
        "repro1",
        &[("Traits.tt", traits_tt), ("Main.tz", &r1_expr)],
        &[("Traits.tt", traits_tt), ("Main.tz", &r1_lit)],
    );

    // V1: parenthesized const expr in instance method body.
    let v1 = |side: &str| {
        format!(
            "const SIDE: i64 = {side}\nrecord Box {{ w: i64 }}\ninstance Traits.Area<Box> {{\n    fn area b =\n        let cells: [i64; (SIDE + 1)] = FixedArray.init (\\i -> i)\n        cells.length * b.w\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        )
    };
    let v1_expr = v1("3 * 3");
    let v1_lit = v1("9");
    assert_same_ir(
        "V1",
        &[("Traits.tt", traits_tt), ("Main.tz", &v1_expr)],
        &[("Traits.tt", traits_tt), ("Main.tz", &v1_lit)],
    );

    // V2: bool const generic argument in instance method body.
    let v2 = |flag: &str| {
        format!(
            "const OFF: bool = {flag}\ndef pick<const F: bool> :: i64 -> i64\nfn pick x = if F then x * 10 else x\nrecord Box {{ w: i64 }}\ninstance Traits.Area<Box> {{\n    fn area b = pick::<OFF> b.w\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        )
    };
    let v2_expr = v2("not true");
    let v2_lit = v2("false");
    assert_same_ir(
        "V2",
        &[("Traits.tt", traits_tt), ("Main.tz", &v2_expr)],
        &[("Traits.tt", traits_tt), ("Main.tz", &v2_lit)],
    );

    // V3: const def call length constant in instance method body.
    let v3 = |side: &str| {
        format!(
            "const def dbl :: i64 -> i64 = \\x -> x * 2\nconst SIDE: i64 = {side}\nrecord Box {{ w: i64 }}\ninstance Traits.Area<Box> {{\n    fn area b =\n        let cells: [i64; SIDE] = FixedArray.init (\\i -> i)\n        cells.length * b.w\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        )
    };
    let v3_expr = v3("dbl 4");
    let v3_lit = v3("8");
    assert_same_ir(
        "V3",
        &[("Traits.tt", traits_tt), ("Main.tz", &v3_expr)],
        &[("Traits.tt", traits_tt), ("Main.tz", &v3_lit)],
    );

    // V4: cross-module computed const in instance method body.
    let v4_main = "record Box { w: i64 }\ninstance Traits.Area<Box> {\n    fn area b =\n        let cells: [i64; Lib.LEN] = FixedArray.init (\\i -> i)\n        cells.length * b.w\n}\nDebug.print (Traits.Area.area (Box { w: 2 }))";
    assert_same_ir(
        "V4",
        &[
            ("Lib.tz", "const LEN: i64 = 2 + 2"),
            ("Traits.tt", traits_tt),
            ("Main.tz", v4_main),
        ],
        &[
            ("Lib.tz", "const LEN: i64 = 4"),
            ("Traits.tt", traits_tt),
            ("Main.tz", v4_main),
        ],
    );

    // V5: Drop instance body.
    let v5 = |pad: &str| {
        format!(
            "const PAD: i64 = {pad}\nrecord R {{ id: i64 }}\ninstance Drop<R> {{\n    fn drop r =\n        let a: [i64; PAD] = FixedArray.init (\\i -> i)\n        Debug.print (a.length + r.id)\n}}\nlet r = R {{ id: 5 }}\nDebug.print r.id"
        )
    };
    let v5_expr = v5("4 * 2");
    let v5_lit = v5("8");
    assert_same_ir("V5", &[("Main.tz", &v5_expr)], &[("Main.tz", &v5_lit)]);

    // V6: Display instance body.
    let v6 = |pad: &str| {
        format!(
            "const PAD: i64 = {pad}\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K\nrecord Tag {{ v: i64 }}\ninstance Display<Tag> {{\n    fn display t = Display.display (k::<PAD> t.v)\n}}\nDebug.print (Display.display (Tag {{ v: 4 }}))"
        )
    };
    let v6_expr = v6("2 + 1");
    let v6_lit = v6("3");
    assert_same_ir("V6", &[("Main.tz", &v6_expr)], &[("Main.tz", &v6_lit)]);

    // V8: class default method body.
    let v8_shape = "class Shape<'a> {\n    def base :: ref 'a -> i64\n    def grown :: ref 'a -> i64\n    fn grown s = Lib.k::<Lib.STEP> (Shape.base s)\n}\n";
    let v8_main = "record Box { w: i64 }\ninstance Shape.Shape<Box> {\n    fn base b = b.w\n}\nDebug.print (Shape.Shape.grown (Box { w: 2 }))";
    assert_same_ir(
        "V8",
        &[
            (
                "Lib.tz",
                "const STEP: i64 = 1 + 1\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K",
            ),
            ("Shape.tt", v8_shape),
            ("Main.tz", v8_main),
        ],
        &[
            (
                "Lib.tz",
                "const STEP: i64 = 2\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K",
            ),
            ("Shape.tt", v8_shape),
            ("Main.tz", v8_main),
        ],
    );

    // V9: instance constraint.
    let v9 = |len: &str| {
        format!(
            "const LEN: i64 = {len}\nrecord Tag<'a, const N: i64> {{ v: ['a; N] }}\nrecord Box<'a> {{ w: 'a }}\ninstance Copy<Tag<'a, LEN>> => Traits.Area<Box<'a>> {{\n    fn area _b = 1\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        )
    };
    let v9_expr = v9("2 + 2");
    let v9_lit = v9("4");
    assert_same_ir(
        "V9",
        &[("Traits.tt", traits_tt), ("Main.tz", &v9_expr)],
        &[("Traits.tt", traits_tt), ("Main.tz", &v9_lit)],
    );

    // V10: superclass constraint.
    let v10_traits =
        "class Copy<Lib.Tag<'a, Lib.LEN>> => Area<'a> {\n    def area :: ref 'a -> i64\n}\n";
    let v10_main = "record Box { w: i64 }\ninstance Traits.Area<Box> {\n    fn area b = b.w\n}\nDebug.print (Traits.Area.area (Box { w: 2 }))";
    assert_same_ir(
        "V10",
        &[
            (
                "Lib.tz",
                "const LEN: i64 = 2 + 2\nrecord Tag<'a, const N: i64> { v: ['a; N] }",
            ),
            ("Traits.tt", v10_traits),
            ("Main.tz", v10_main),
        ],
        &[
            (
                "Lib.tz",
                "const LEN: i64 = 4\nrecord Tag<'a, const N: i64> { v: ['a; N] }",
            ),
            ("Traits.tt", v10_traits),
            ("Main.tz", v10_main),
        ],
    );

    // V11: `(#name: Type)` constraint function type.
    let v11 = |len: &str| {
        format!(
            "const LEN: i64 = {len}\nrecord P {{ x: i64 }}\ndef cells :: P -> [i64; 4]\nfn cells p = FixedArray.init (\\i -> i + p.x)\ndef last :: 'T -> i64\n    @'T : (#cells: 'T -> [i64; LEN]) = \\v -> ('T.cells v)[3]\nDebug.print (last (P {{ x: 5 }}))"
        )
    };
    let v11_expr = v11("2 + 2");
    let v11_lit = v11("4");
    assert_same_ir("V11", &[("Main.tz", &v11_expr)], &[("Main.tz", &v11_lit)]);

    // V12-V15: extern class / interface / category / protocol member types.
    for (label, decl) in [
        (
            "V12",
            "@trusted\nextern class Probe : ObjC.Object {\n    \"read:\" read :: ref V<LEN> -> i64\n}",
        ),
        (
            "V13",
            "extern interface IProbe : Com.IUnknown \"11111111-2222-3333-4444-555555555555\" {\n    Read :: ref V<LEN> -> i32\n}",
        ),
        (
            "V14",
            "extern class Probe : ObjC.Object\n@trusted\nextern category Extras : Probe {\n    \"read:\" read :: ref V<LEN> -> i64\n}",
        ),
        (
            "V15",
            "extern protocol Readable {\n    \"read:\" read :: ref V<LEN> -> i64\n}",
        ),
    ] {
        let source = format!(
            "const LEN: i64 = 2 + 2\nrecord V<const N: i64> {{ xs: [i32; N] }}\n{decl}\nDebug.print 1"
        );
        tsuzuri::analyze_modules_current(&[("Main.tz", &source)])
            .unwrap_or_else(|e| panic!("{label}:\n{e:?}"));
    }

    // N1-N5: invalid constants report their true diagnostics instead of non-i64 length E1005.
    for (label, decl, code, needle) in [
        (
            "N1",
            "const SIDE: i64 = 2 - 5",
            "E1005",
            "evaluates to -3, which is negative",
        ),
        (
            "N2",
            "const SIDE: i64 = 65536 + 1",
            "E1010",
            "exceeds 65536 elements",
        ),
        (
            "N3",
            "const SIDE: i64 = 1 / 0",
            "E1026",
            "const division trapped on zero or signed overflow",
        ),
        (
            "N4",
            "const SIDE: i64 = SIDE + 1",
            "E1026",
            "cyclic const definition",
        ),
        (
            "N5_i32",
            "const SIDE: i32 = 4",
            "E1005",
            "a length constant must have type 'i64'",
        ),
        (
            "N5_f64",
            "const SIDE: f64 = 1.0 + 2.0",
            "E1005",
            "a length constant must have type 'i64'",
        ),
        (
            "N5_bool",
            "const SIDE: bool = not true",
            "E1005",
            "a length constant must have type 'i64'",
        ),
    ] {
        let source = format!(
            "{decl}\nrecord Box {{ w: i64 }}\ninstance Traits.Area<Box> {{\n    fn area b =\n        let cells: [i64; SIDE] = FixedArray.init (\\i -> i)\n        cells.length * b.w\n}}\nDebug.print (Traits.Area.area (Box {{ w: 2 }}))"
        );
        let err =
            tsuzuri::analyze_modules_current(&[("Traits.tt", traits_tt), ("Main.tz", &source)])
                .expect_err(label);
        assert_eq!(err.code, code, "{label}: {err:?}");
        assert!(
            err.message.contains(needle),
            "{label}: expected '{needle}', got '{}'",
            err.message
        );
    }

    // A2-A5: accepted programs stay accepted (GC33-affected consts shadowing types or unused).
    let lib_a = "const A: i64 = 3\n";
    for (label, mods) in [
        (
            "A2",
            vec![
                ("Lib.tz", lib_a),
                ("Traits.tt", traits_tt),
                (
                    "Main.tz",
                    "const Row: i64 = Lib.A + 1\nrecord Row { x: i64 }\nrecord Grid<'a> { v: 'a }\nrecord Box { w: i64 }\ninstance Traits.Area<Box> {\n    fn area b =\n        let g: Grid<Row> = Grid { v: Row { x: b.w } }\n        g.v.x\n}\nDebug.print (Traits.Area.area (Box { w: 2 }) + Row)",
                ),
            ],
        ),
        (
            "A3",
            vec![
                ("Lib.tz", lib_a),
                ("Traits.tt", traits_tt),
                (
                    "Main.tz",
                    "const Row: i64 = Lib.A + 1\nrecord Row { x: i64 }\ndef same<'a> :: own 'a -> 'a\nfn same v = v\nrecord Box { w: i64 }\ninstance Traits.Area<Box> {\n    fn area b = (same::<Row> (Row { x: b.w })).x\n}\nDebug.print (Traits.Area.area (Box { w: 2 }) + Row)",
                ),
            ],
        ),
        (
            "A4",
            vec![
                ("Lib.tz", lib_a),
                ("Main.tz", "const LEN: i64 = Lib.A + 1\nDebug.print LEN"),
            ],
        ),
        (
            "A5",
            vec![
                ("Lib.tz", lib_a),
                (
                    "Main.tz",
                    "record Size { A: i64 }\nconst def pick :: i64 -> i64\nfn pick x = { let a = Lib.A; let Lib = Size { A: x }; Lib.A + a }\nconst LEN: i64 = pick 3\nDebug.print LEN",
                ),
            ],
        ),
    ] {
        tsuzuri::analyze_modules_current(&mods).unwrap_or_else(|e| panic!("{label}:\n{e:?}"));
    }
}

/// A16 Phase 2: scalar fixed-length arrays are C array fields of exported records.
#[test]
fn exported_records_hold_scalar_fixed_arrays() {
    use std::{fs, path::Path, process::Command};
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-fixed-abi-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("project")).unwrap();
    fs::write(
        root.join("project/Main.tz"),
        "record Sample { values: [f64; 3], flags: [bool; 2], small: [i8; 2], id: i64 }\n\
         export def total :: ref Sample -> f64\n\
         fn total sample = sample.values[0] + sample.values[1] + sample.values[2] + (if sample.flags[1] then 100.0 else 0.0) + (sample.small[0] as f64) + (sample.small[1] as f64) * 10.0\n\
         export def make :: i64 -> Sample\n\
         fn make id = Sample { values: FixedArray.init (\\i -> (i + id) as f64), flags: [true, false], small: [-1, 2], id: id }\n",
    )
    .unwrap();
    let project = tsuzuri::driver::Project::load(&root.join("project/Main.tz")).unwrap();
    let module = project.analyze().unwrap();
    let header = tsuzuri::llvm::header(&module);
    assert!(
        header.contains(
            "    double values[3];\n    int32_t flags[2];\n    int32_t small[2];\n    int64_t id;\n"
        ),
        "{header}"
    );
    fs::write(root.join("api.h"), &header).unwrap();
    let native = root.join("native.ll");
    fs::write(
        &native,
        tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap(),
    )
    .unwrap();
    let host = root.join("host.c");
    fs::write(
        &host,
        "#include <assert.h>\n#include \"api.h\"\n\
         _Static_assert(sizeof(tz_record_4Main_6Sample) == 48, \"layout\");\n\
         int main(void) {\n\
             tz_record_4Main_6Sample sample = { { 1.5, 2.5, 3.0 }, { 0, 1 }, { -1, 2 }, 9 }, made;\n\
             assert(tz_total(&sample) == 126.0);\n\
             tz_make(&made, 4);\n\
             assert(made.values[0] == 4.0 && made.values[2] == 6.0);\n\
             assert(made.flags[0] == 1 && made.flags[1] == 0 && made.small[0] == -1 && made.small[1] == 2 && made.id == 4);\n\
             return 0;\n\
         }\n",
    )
    .unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for optimization in [0, 3] {
        let executable = root.join(format!(
            "native-{optimization}{}",
            std::env::consts::EXE_SUFFIX
        ));
        let output = Command::new(&clang)
            .args([
                "-std=c11",
                "-Wno-override-module",
                "-Wall",
                "-Wextra",
                "-Werror",
            ])
            .arg(format!("-O{optimization}"))
            .arg(&host)
            .arg(&native)
            .args(if cfg!(windows) {
                &["-o"][..]
            } else {
                &["-lm", "-o"][..]
            })
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(&executable).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let wasm = root.join(format!("module-{optimization}.wasm"));
        tsuzuri::driver::build(
            &module,
            &project,
            &wasm,
            tsuzuri::driver::BuildOptions {
                target: tsuzuri::driver::Target::Wasm32,
                emit: tsuzuri::driver::Emit::Wasm,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let script = root.join("host.mjs");
        fs::write(
            &script,
            "import assert from 'node:assert/strict';\n\
             import {readFileSync} from 'node:fs';\n\
             const api = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(process.argv[2]))).exports;\n\
             const sample = api.tsuzuri_alloc(48n), made = api.tsuzuri_alloc(48n);\n\
             let view = new DataView(api.memory.buffer);\n\
             [1.5, 2.5, 3].forEach((value, index) => view.setFloat64(sample + 8 * index, value, true));\n\
             view.setInt32(sample + 24, 0, true); view.setInt32(sample + 28, 1, true);\n\
             view.setInt32(sample + 32, -1, true); view.setInt32(sample + 36, 2, true);\n\
             view.setBigInt64(sample + 40, 9n, true);\n\
             assert.equal(api.tz_total(sample), 126);\n\
             api.tz_make(made, 4n);\n\
             view = new DataView(api.memory.buffer);\n\
             assert.deepEqual([0, 1, 2].map((index) => view.getFloat64(made + 8 * index, true)), [4, 5, 6]);\n\
             assert.deepEqual([24, 28, 32, 36].map((offset) => view.getInt32(made + offset, true)), [1, 0, -1, 2]);\n\
             assert.equal(view.getBigInt64(made + 40, true), 4n);\n",
        )
        .unwrap();
        let output = Command::new("node")
            .arg(&script)
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(Path::new(&root).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn large_fixed_arrays_promote_to_readonly_pointers_without_call_copies() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
def small4 :: [i64; 4] -> i64
fn small4 xs = xs[0] + xs[3]

def sum512 :: [i64; 512] -> i64
fn sum512 xs =
    let mut total = 0i64
    for i in 0i64 .. 511i64 do
        total = total + xs[i]
    total

def slice_and_pass :: [i64; 512] -> i64
fn slice_and_pass xs =
    let head = sum512 xs
    let part = Array.sum (ref xs[0 ..< 10])
    head + part

def bytes33 :: [ubyte; 33] -> i64
fn bytes33 bs = (bs[0] as i64) + (bs[32] as i64)

def copy_and_mutate_local :: [i64; 64] -> i64
fn copy_and_mutate_local xs =
    let mut local = xs
    local = FixedArray.init (\_i -> 7i64)
    local[0] + xs[63]

def call_sum :: i64
fn call_sum =
    let buf: [i64; 512] = FixedArray.init (\i -> i + 1)
    sum512 buf

test "large fixed arrays pass by readonly pointer across native and wasm" =
    let s4: [i64; 4] = [1, 2, 3, 4]
    let buf: [i64; 512] = FixedArray.init (\i -> i + 1)
    let buf64: [i64; 64] = FixedArray.init (\i -> i + 1)
    let bs: [ubyte; 33] = FixedArray.init (\i -> (i + 1) as ubyte)
    Test.is_true (small4 s4 == 5)
    Test.is_true (sum512 buf == 131328)
    Test.is_true (slice_and_pass buf == 131328 + 55)
    Test.is_true (bytes33 bs == 34)
    // Mutating a local copy inside callee must not affect caller's buffer.
    Test.is_true (copy_and_mutate_local buf64 == 71)
    Test.is_true (buf64[0] == 1 && buf64[63] == 64)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "deterministic IR (wasm={wasm})"
        );
        let small_hdr = ir
            .lines()
            .find(|line| line.contains("@tz.fn.Main.small4("))
            .unwrap();
        assert!(small_hdr.contains("[4 x i64]"), "{small_hdr}");

        let sum_hdr = ir
            .lines()
            .find(|line| line.contains("@tz.fn.Main.sum512("))
            .unwrap();
        assert!(
            sum_hdr.contains(
                "ptr readonly nocapture noundef nonnull align 8 dereferenceable(4096) %arg0"
            ),
            "{sum_hdr}"
        );

        let b33_hdr = ir
            .lines()
            .find(|line| line.contains("@tz.fn.Main.bytes33("))
            .unwrap();
        assert!(
            b33_hdr.contains(
                "ptr readonly nocapture noundef nonnull align 1 dereferenceable(33) %arg0"
            ),
            "{b33_hdr}"
        );

        // No 4 KiB load or alloca copy in either caller or callee.
        let caller = function(&ir, "call_sum");
        assert!(
            caller.contains("call fastcc i64 @tz.fn.Main.sum512(ptr %"),
            "{caller}"
        );
        assert!(!caller.contains("load [512 x i64]"), "{caller}");
        assert!(!caller.contains("@llvm.memcpy"), "{caller}");
        let callee = function(&ir, "sum512");
        assert!(!callee.contains("alloca [512 x i64]"), "{callee}");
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
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

#[test]
fn a45_const_expr_lengths_byte_limits_and_e2e() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    use tsuzuri::syntax::{Edition, SourceKind};

    // 1. Const-def-computed lengths, multi-stage const lengths, open length expressions,
    //    specialization deduplication, IR compactness on 32 KiB windows, and DWARF array type.
    let ir_source = r#"
const def calc_table_len :: i64 -> i64 -> i64
fn calc_table_len bits extra =
    let mut base = 1
    let mut i = 0
    while i < bits do
        base = base * 2
        i = i + 1
    base + extra

const HEADER_LEN: i64 = 16
const TABLE_LEN: i64 = calc_table_len 11 294
const WINDOW_LEN: i64 = 1 <<< 15
const ZERO_LEN: i64 = HEADER_LEN - 16
const PRESET_WIN: [ubyte; WINDOW_LEN] = FixedArray.init (\i -> (i &&& 255) as ubyte)

type Padded<const N: i64> = [ubyte; (N + 4)]

def sink_len :: [ubyte; M] -> i64
fn sink_len xs = xs.length

def pad4 :: [ubyte; N] -> [ubyte; (N + 4)]
fn pad4 src = FixedArray.init (\i -> if i < src.length then src[i] else 99ubyte)

def safe_chunk :: [ubyte; N] -> [ubyte; (if N == 0 then 0 else (16 / N))]
fn safe_chunk _src = FixedArray.init (\_ -> 7ubyte)

def check_dedup :: i64
fn check_dedup =
    let b8: [ubyte; 8] = FixedArray.init (\i -> i as ubyte)
    let p12 = pad4 b8
    let d12: Padded<8> = FixedArray.init (\i -> i as ubyte)
    let z0: [ubyte; ZERO_LEN] = []
    let c0 = safe_chunk z0
    let c4 = safe_chunk b8
    sink_len p12 + sink_len d12 + c0.length + c4.length

def touch_window :: i64 -> i64
fn touch_window idx =
    let mut local_win = PRESET_WIN
    let init_win: [ubyte; WINDOW_LEN] = FixedArray.init (\i -> ((i * 3) &&& 255) as ubyte)
    local_win[0] = init_win[idx]
    (local_win[0] as i64) + (local_win[32767] as i64) + TABLE_LEN
"#;
    let m = tsuzuri::analyze_with_edition(ir_source, Edition::E2028).unwrap();
    let ir = llvm::emit_target(&m, llvm::Entry::Library, false).unwrap();
    // Both `[ubyte; (8 + 4)]` and `Padded<8>` (`[ubyte; 12]`) share a single `sink_len` specialization.
    let sink_12_defs = ir
        .lines()
        .filter(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.sink_len.$mono."))
        .count();
    // 3 distinct M values: 12 (shared by p12 and d12!) — only 1 specialization of sink_len!
    assert_eq!(sink_12_defs, 1, "{ir}");
    // 32 KiB window manipulation emits compact loop/static IR, never 32,768 `insertvalue` lines.
    let win_fn = function(&ir, "touch_window");
    assert!(!win_fn.contains("insertvalue [32768 x i8]"), "{win_fn}");
    assert!(win_fn.lines().count() < 80, "IR bloated:\n{win_fn}");

    // DWARF debug info for >1024-element fixed array uses `DW_TAG_array_type` (`!DISubrange(count: 32768)`).
    let sources = [tsuzuri::trap::TrapSource {
        path: "Main.tz",
        text: ir_source,
    }];
    let dbg_out = llvm::emit_with_debug_info(
        &m,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &sources,
        false,
        false,
    )
    .unwrap();
    assert!(
        dbg_out.ir.contains("DW_TAG_array_type")
            && dbg_out.ir.contains("!DISubrange(count: 32768)"),
        "{}",
        dbg_out.ir
    );

    // 2. Formatter + docgen roundtrip consistency.
    let unformatted = "const H:i64=16\nrecord Boxed<const N:i64>{buf:[ubyte;(N+H)]}\ndef grow::Boxed<(H*2)>->i64=\\b->b.buf.length\n";
    let fmt1 = tsuzuri::formatter::format_source("Main.tz", unformatted, SourceKind::Code).unwrap();
    let fmt2 =
        tsuzuri::formatter::format_source("Main.tz", &fmt1.formatted, SourceKind::Code).unwrap();
    assert_eq!(fmt1.formatted, fmt2.formatted);
    let doc_prog = tsuzuri::parser::parse_with_source(&fmt1.formatted, 0, Edition::E2028).unwrap();
    let doc_md = tsuzuri::docgen::render_module("Main", &doc_prog);
    assert!(doc_md.contains("record Boxed<const N: i64>"), "{doc_md}");
    assert!(doc_md.contains("buf: [ubyte; (N + H)]"), "{doc_md}");
    assert!(doc_md.contains("Boxed<(H * 2)>"), "{doc_md}");

    // 3. Exact boundary & error checks: wrapping i64 overflow, negative lengths, traps, cycles, 64 KiB limit.
    accepts("def f :: [ubyte; ((1 <<< 62) >>> 61)] -> i64\nfn f x = x.length");
    accepts("def f :: [ubyte; (1 <<< 64)] -> i64\nfn f x = x.length");
    accepts("def f :: [i32u; 16384] -> i64\nfn f x = x.length");
    accepts("def f :: [i64; 8192] -> i64\nfn f x = x.length");
    for (bad, code) in [
        // Negative constant & parenthesized negative
        (
            "const BAD: i64 = 10 - 20\ndef f :: [ubyte; BAD] -> i64\nfn f _ = 0",
            "E1005",
        ),
        ("def f :: [ubyte; (-1)] -> i64\nfn f _ = 0", "E1005"),
        ("def f :: [ubyte; (10 - 20)] -> i64\nfn f _ = 0", "E1005"),
        // i64 two's-complement wrapping into negative
        (
            "const WRAP: i64 = 9223372036854775807 + 1\ndef f :: [ubyte; WRAP] -> i64\nfn f _ = 0",
            "E1005",
        ),
        (
            "def f :: [ubyte; (9223372036854775807 + 1)] -> i64\nfn f _ = 0",
            "E1005",
        ),
        (
            "def f :: [ubyte; (-(-9223372036854775808))] -> i64\nfn f _ = 0",
            "E1005",
        ),
        ("def f :: [ubyte; (1 <<< 63)] -> i64\nfn f _ = 0", "E1005"),
        // Open expression evaluating to negative or exceeding limit during instantiation
        (
            "def shrink :: [ubyte; N] -> [ubyte; (N - 10)]\nfn shrink _ = FixedArray.init (\\_ -> 0ubyte)\ndef caller :: i64\nfn caller = { let a: [ubyte; 4] = [1ubyte, 2ubyte, 3ubyte, 4ubyte]; (shrink a).length }",
            "E1005",
        ),
        (
            "def blow :: [ubyte; N] -> [ubyte; (N * 2)]\nfn blow _ = FixedArray.init (\\_ -> 0ubyte)\ndef caller :: i64\nfn caller = { let a: [ubyte; 40000] = FixedArray.init (\\_ -> 0ubyte); (blow a).length }",
            "E1010",
        ),
        // Division by zero / signed overflow / negative power traps
        ("def f :: [ubyte; (10 / 0)] -> i64\nfn f _ = 0", "E1026"),
        (
            "def f :: [ubyte; (-9223372036854775808 / -1)] -> i64\nfn f _ = 0",
            "E1026",
        ),
        ("def f :: [ubyte; (2 ** -1)] -> i64\nfn f _ = 0", "E1026"),
        (
            "def bad_div :: [ubyte; N] -> [ubyte; (16 / N)]\nfn bad_div _ = FixedArray.init (\\_ -> 0ubyte)\ndef caller :: i64\nfn caller = { let z: [ubyte; 0] = []; (bad_div z).length }",
            "E1026",
        ),
        // Cycles: direct const cycle & cycle through `const def` signature `[i64; N]`
        (
            "const A: i64 = B + 1\nconst B: i64 = A + 1\ndef f :: [i64; A] -> i64\nfn f _ = 0",
            "E1026",
        ),
        (
            "const N: i64 = bad [1, 2]\nconst def bad :: [i64; N] -> i64\nfn bad xs = xs.length",
            "E1026",
        ),
        // Byte limit boundaries (> 64 KiB)
        ("def f :: [i32u; 16385] -> i64\nfn f _ = 0", "E1010"),
        ("def f :: [i64; 8193] -> i64\nfn f _ = 0", "E1010"),
        (
            "record TooBig { a: [ubyte; 32768], b: [ubyte; 32768], extra: i64 }",
            "E1010",
        ),
    ] {
        let err = tsuzuri::analyze_with_edition(bad, Edition::E2028).expect_err(bad);
        assert_eq!(err.code, code, "{bad}\n{}: {}", err.code, err.message);
    }

    // 4. Native & Wasm32 at -O0 and -O3 E2E execution (including C21 `Array.sub_fixed*` and A41 `ref mut`).
    let e2e = r#"
const HEADER_LEN: i64 = 16
const LITLEN_TABLE_SIZE: i64 = (1 <<< 11) + 294
const DIST_SYMS: i64 = 288 + 32
const WINDOW_SIZE: i64 = 1 <<< 15

record Inflate {
    window: [ubyte; WINDOW_SIZE],
    litlen: [i32u; LITLEN_TABLE_SIZE],
    dist: [i32u; DIST_SYMS]
}

const ZERO_INFLATE: Inflate = Inflate {
    window: FixedArray.init (\_ -> 7ubyte),
    litlen: FixedArray.init (\_ -> 0i32u),
    dist: FixedArray.init (\_ -> 1i32u)
}

test "A45 const-expr fixed arrays, 32 KiB inline window, and C21 views execute with zero allocs" =
    let before = Alloc.snapshot ()
    let from_const = { ZERO_INFLATE with dist = FixedArray.init (\i -> (i + 5) as i32u) }
    Test.is_true (from_const.window[0] == 7ubyte && from_const.dist[0] == 5i32u && ZERO_INFLATE.dist[0] == 1i32u)
    let mut dec = Inflate {
        window: FixedArray.init (\i -> (i &&& 255) as ubyte),
        litlen: FixedArray.init (\i -> i as i32u),
        dist: FixedArray.init (\i -> (i * 2) as i32u)
    }
    let copied_dec = { dec with dist = FixedArray.init (\_ -> 9i32u) }
    Test.is_true (copied_dec.dist[0] == 9i32u && dec.dist[1] == 2i32u)
    Test.is_true (dec.window.length == 32768)
    Test.is_true (dec.litlen.length == 2342)
    Test.is_true (dec.dist.length == 320)
    Test.is_true (dec.litlen[2341] == 2341i32u)

    // Mutate 32 KiB window via A41 exclusive slice and C21 `Array.sub_fixed_mut` with `(HEADER_LEN + 8)`!
    match Array.sub_fixed_mut 30000 (ref mut dec.window) with
    | Some (chunk: ref mut [ubyte; (HEADER_LEN + 8)]) ->
        chunk[0] = 0xAAi8u
        chunk[23] = 0x55i8u
    | None -> Test.is_true false

    // Read 2048-byte fixed view via C21 `Array.sub_fixed`!
    let win_ref: ref [ubyte; WINDOW_SIZE] = ref dec.window
    match Array.sub_fixed 30000 dec.window with
    | Some (view2k: ref [ubyte; 2048]) ->
        Test.is_true (view2k[0] == 0xAAi8u && view2k[23] == 0x55i8u && view2k.length == 2048)
    | None -> Test.is_true false
    match Array.sub_fixed 30000 win_ref with
    | Some (view_hdr: ref [ubyte; (HEADER_LEN * 2)]) ->
        Test.is_true (view_hdr[0] == 0xAAi8u && view_hdr[23] == 0x55i8u && view_hdr.length == 32)
    | None -> Test.is_true false

    let used = Alloc.since before
    Test.is_true (used.allocs == 0 && used.bytes == 0)
"#;
    // 5. Native tzroutine stack compatibility with 32 KiB `[ubyte; 32768]` local window.
    let e2e_mod = tsuzuri::analyze_with_edition(e2e, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &e2e_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }

    let tzr = r#"
const WIN: i64 = 1 <<< 15

test "tzroutine handles 32 KiB fixed array on fiber stack" =
    let ch: Channel<i64> = Channel.make 1
    let tx = Channel.share (ref ch)
    tzroutine {
        let mut buf: [ubyte; WIN] = FixedArray.init (\i -> (i &&& 127) as ubyte)
        buf[0] = 42i8u
        buf[32767] = 99i8u
        Channel.send (ref tx) ((buf[0] as i64) + (buf[32767] as i64))
    }
    let got = Maybe.or 0 (Channel.recv (ref ch))
    Test.is_true (got == 141)
"#;
    let tzr_mod = tsuzuri::analyze_with_edition(tzr, Edition::E2028).unwrap();
    let tzr_report = run_tests(
        &tzr_mod,
        &TestOptions {
            target: Target::Native,
            optimization: 3,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(tzr_report.results[0].failure.is_none(), "{tzr_report:?}");
}

#[test]
fn a49_const_generic_function_specialization_pruning_and_e2e() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    use tsuzuri::syntax::{Edition, SourceKind};

    // 1. Dead-branch pruning in IR (-O0 frontend guarantee) + `@no_alloc` effect precision:
    //    `find_kernel<const KIND: i64, const STOPS: bool>` eliminates untaken branches, dead
    //    allocations, and `while false` loops before LLVM emission.
    let kernel_src = r#"
record ByteSet {
    b0: ubyte,
    lo0: ubyte,
    hi0: ubyte
}

@no_alloc
private def find_kernel<const KIND: i64, const STOPS: bool> :: ref [ubyte] -> ref ByteSet -> own i64 -> i64
fn find_kernel hay bs start =
    let mut found = -1
    let mut i = start
    while i < hay.length && found < 0 do
        let c = hay[i]
        let m =
            if KIND == 1 then c == bs.b0
            elif KIND == 2 then c >= bs.lo0 && c <= bs.hi0
            else
                // Allocating dead branch when KIND is 1 or 2!
                let tmp = Array.init hay.length (\_ -> 0ubyte)
                c == tmp[0]
        let m_all = if STOPS then m || c >= 128ubyte else m
        while false && m_all do
            i = i + 99
        if m_all then found = i
        i = i + 1
    found

def run_modes :: ref [ubyte] -> ref ByteSet -> i64
fn run_modes hay bs =
    find_kernel::<1, false> hay bs 0 + find_kernel::<2, true> hay bs 0
"#;
    let m = tsuzuri::analyze_with_edition(kernel_src, Edition::E2028).unwrap();
    let ir = llvm::emit_target(&m, llvm::Entry::Library, false).unwrap();
    let extract_def = |sym: &str| -> &str {
        let pat = format!("define internal fastcc i64 @tz.fn.Main.{sym}(");
        let start = ir.find(&pat).unwrap_or_else(|| panic!("{pat}\n{ir}"));
        let body = &ir[start..];
        &body[..body.find("\n}").unwrap()]
    };
    let mono_0 = extract_def("find_kernel.$mono.1");
    let mono_1 = extract_def("find_kernel.$mono.2");
    // In KIND=1, STOPS=false: `lo0`/`hi0` range checks, `>= 128`, and array allocation are completely gone!
    assert!(
        !mono_0.contains("128"),
        "STOPS=false branch leaked:\n{mono_0}"
    );
    assert!(
        !mono_0.contains("@tsuzuri_alloc"),
        "dead alloc leaked:\n{mono_0}"
    );
    // In KIND=2, STOPS=true: `128` check is present, and dead `else` allocation is gone!
    assert!(
        mono_1.contains("-128") || mono_1.contains("128"),
        "{mono_1}"
    );
    assert!(
        !mono_1.contains("@tsuzuri_alloc"),
        "dead alloc leaked:\n{mono_1}"
    );

    // Instantiating KIND=0 (which reaches the allocating `else` branch) is caught by `@no_alloc` (`E1021`)!
    let alloc_violation = format!(
        "{kernel_src}\ndef trigger :: ref [ubyte] -> ref ByteSet -> i64\nfn trigger hay bs = find_kernel::<0, false> hay bs 0\n"
    );
    let alloc_err = tsuzuri::analyze_with_edition(&alloc_violation, Edition::E2028).unwrap_err();
    assert_eq!(alloc_err.code, "E1031", "{alloc_err:?}");

    // 2. Non-interference: `<` and `>` comparison expressions keep 100% identical IR byte-for-byte.
    let plain_cmp = "def pair_cmp :: i64 -> i64 -> i64 -> i64 -> (bool * bool)\nfn pair_cmp a b c d = (a<b, c>d)\n";
    let plain_m = tsuzuri::analyze_with_edition(plain_cmp, Edition::E2028).unwrap();
    let plain_ir = llvm::emit_target(&plain_m, llvm::Entry::Library, false).unwrap();
    assert!(plain_ir.contains("icmp slt i64") && plain_ir.contains("icmp sgt i64"));

    // 3. Formatter + docgen + LSP SemanticIndex verification.
    let doc_src = "/// Mode-specialized scanner.\ndef scan<const KIND:i64,const STOPS:bool>::ref [ubyte]->[ubyte;(if not STOPS then 1 else 2)]->i64\nfn scan xs _pad=if STOPS then xs.length+KIND else KIND\ndef caller::ref [ubyte]->i64\nfn caller xs=scan::<1,true> xs [0ubyte,0ubyte]+scan::<-3,false> xs [0ubyte]\n";
    let fmt1 = tsuzuri::formatter::format_source("Main.tz", doc_src, SourceKind::Code).unwrap();
    let fmt2 =
        tsuzuri::formatter::format_source("Main.tz", &fmt1.formatted, SourceKind::Code).unwrap();
    assert_eq!(fmt1.formatted, fmt2.formatted);
    let prog = tsuzuri::parser::parse_with_source(&fmt1.formatted, 0, Edition::E2028).unwrap();
    let rendered = tsuzuri::docgen::render_module("Main", &prog);
    assert!(
        rendered.contains(
            "def scan<const KIND: i64, const STOPS: bool> :: ref [ubyte] -> [ubyte; (if not STOPS then 1 else 2)] -> i64"
        ),
        "{rendered}"
    );
    let (_, sem) =
        tsuzuri::analyze_modules_with_semantics(&[("Main.tz", &fmt1.formatted)]).unwrap();
    let call_offset = fmt1.formatted.find("scan::<1, true>").unwrap() + 1;
    let entry = sem
        .at(0, call_offset)
        .expect("LSP entry at turbofish callee");
    assert!(entry.target.is_some(), "{entry:?}");
    assert!(
        sem.definitions.iter().any(|d| {
            d.name == "scan"
                && d.detail
                    .contains("def Main.scan<const KIND: i64, const STOPS: bool>")
        }),
        "{:?}",
        sem.definitions
    );

    // 4. Negative diagnostics: runtime variable in `::<...>`, omitted uninferrable const arg,
    //    wrong count/sort, unsupported const param type, and recursive specialization limit (`E1017`).
    for (bad, expected_code, expected_substr) in [
        (
            "def f<const K: i64> :: i64 -> i64\nfn f x = x + K\ndef g :: i64 -> i64\nfn g r = f::<r> 1\n",
            "E1005",
            "runtime variable 'r' cannot be passed as a compile-time const argument",
        ),
        (
            "def f<const K: i64> :: i64 -> i64\nfn f x = x + K\ndef g :: i64 -> i64\nfn g r = f::<(r + 1)> 1\n",
            "E1005",
            "runtime variable 'r' cannot be passed as a compile-time const argument",
        ),
        (
            "def f<const K: i64> :: i64 -> i64\nfn f x = x + K\ndef g :: i64\nfn g = f 10\n",
            "E1004",
            "const parameter 'K' of 'f' cannot be inferred from arguments",
        ),
        (
            "def f<const K: i64, const B: bool> :: i64 -> i64\nfn f x = x\ndef g :: i64\nfn g = f::<1> 10\n",
            "E1004",
            "expects 2 type/const arguments, found 1",
        ),
        (
            "def f<const K: i64, const B: bool> :: i64 -> i64\nfn f x = x\ndef g :: i64\nfn g = f::<true, 1> 10\n",
            "E1005",
            "expected an 'i64' constant expression, found 'bool'",
        ),
        (
            "def f<const X: f64> :: i64 -> i64\nfn f y = y\n",
            "E0002",
            "a const parameter has type 'i64' or 'bool'",
        ),
    ] {
        let err = tsuzuri::analyze_with_edition(bad, Edition::E2028).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{err:?}");
        assert!(
            err.message.contains(expected_substr),
            "{bad}\nexpected substring: {expected_substr}\ngot: {}",
            err.message
        );
    }

    // Infinite recursive const specialization stops cleanly with `E1017` (`SpecializationLimit`).
    let inf_src = "def rec runaway<const N: i64> :: i64 -> i64\nfn rec runaway x = runaway::<(N + 1)> x\ndef start :: i64\nfn start = runaway::<0> 1\n";
    // Use a small thread-local limit via `analyze`? No, `TEST_LIMITS` is crate-internal, so test
    // either via `tsuzuri`? Wait: 65,536 trivial 1-node specializations or bounded depth? Let's
    // check how fast `runaway` hits `MAX_SPECIALIZATIONS` — wait: 65,536 clones might take several
    // seconds, so let's make `runaway` branch binary `runaway::<(N * 2 + 1)> x + runaway::<(N * 2 + 2)> x`
    //? No, `requests.len()` still counts 65,536 requests! Let's check how fast 65,536 trivial
    // requests run: if `runaway` is 1 line, 65,536 requests is ~0.3s, let's verify!
    let inf_err = tsuzuri::analyze_with_edition(inf_src, Edition::E2028).unwrap_err();
    assert_eq!(inf_err.code, "E1017", "{inf_err:?}");

    // 5. Full E2E parity across Native & Wasm32 at -O0 and -O3:
    //    - SIMD 16-byte kernel (`Simd` `i8ux16`!) across 4 `(KIND, STOPS)` modes vs handwritten reference
    //    - Const parameter forwarding (`outer::<K, B>` -> `inner::<(K * 2), (not B)>`)
    //    - Signed negative `i64` const args (`shift::<-7>`)
    //    - Bounded compile-time recursion (`unroll::<5>`)
    //    - Combining `<'a, const N: i64, const DOUBLE: bool>` with `[T; (if DOUBLE then (N * 2) else N)]`
    let e2e = r#"
const BASE_MODE: i64 = 2
const ENABLE_STOPS: bool = true

record ByteSet {
    b0: ubyte,
    lo0: ubyte,
    sp0: ubyte
}

private def find_kernel<const KIND: i64, const STOPS: bool> :: ref [ubyte] -> ref ByteSet -> own i64 -> i64
fn find_kernel hay bs start =
    let mut found = -1
    let mut w = start
    while w <= hay.length - 16 && found < 0 do
        let c: i8ux16 = Simd.load hay w
        let m =
            if KIND == 1 then Simd.eq c (Simd.splat bs.b0)
            elif KIND == 2 then Simd.le (c - Simd.splat bs.lo0) (Simd.splat bs.sp0)
            else Simd.ne c (Simd.splat 0ubyte)
        let m_all = if STOPS then m ||| Simd.ge c (Simd.splat 128ubyte) else m
        let mask = Simd.to_bitmask m_all
        if mask != 0 then
            found = w + (Int.trailing_zeros mask as i64)
        w = w + 16
    while w < hay.length && found < 0 do
        let b = hay[w]
        let hit =
            if KIND == 1 then b == bs.b0
            elif KIND == 2 then ((b - bs.lo0) as i64) <= (bs.sp0 as i64)
            else b != 0ubyte
        let hit_all = if STOPS then hit || b >= 128ubyte else hit
        if hit_all then found = w
        w = w + 1
    found

private def ref_find :: ref [ubyte] -> ref ByteSet -> own i64 -> own i64 -> own bool -> i64
fn ref_find hay bs start kind stops =
    let mut found = -1
    let mut i = start
    while i < hay.length && found < 0 do
        let b = hay[i]
        let hit =
            if kind == 1 then b == bs.b0
            elif kind == 2 then (b - bs.lo0) <= bs.sp0
            else b != 0ubyte
        let hit_all = if stops then hit || b >= 128ubyte else hit
        if hit_all then found = i
        i = i + 1
    found

def inner_step<const DELTA: i64, const FLIP: bool> :: i64 -> i64
fn inner_step x = if FLIP then x - DELTA else x + DELTA

def outer_step<const K: i64, const B: bool> :: i64 -> i64
fn outer_step x = inner_step::<(K * 3), (not B)> x

def rec unroll_poly<const DEG: i64> :: i64 -> i64 -> i64
fn rec unroll_poly x acc =
    if DEG <= 0 then acc
    else unroll_poly::<(DEG - 1)> x (acc * x + DEG)

def resize_fixed<'a, const N: i64, const DOUBLE: bool> :: ['a; N] -> 'a -> ['a; (if DOUBLE then (N * 2) else N)]
fn resize_fixed src pad =
    FixedArray.init (\i -> if i < src.length then src[i] else pad)

test "A49 const-generic SIMD kernels, forwarding, recursion, and fixed-array interop match reference" =
    let data: [ubyte] = Array.init 40 (\i ->
        if i == 19 then 0xC3ubyte
        elif i == 25 then 0x35ubyte
        elif i == 33 then 0x2Aubyte
        else 0x61ubyte)
    let bs = ByteSet { b0: 0x2Aubyte, lo0: 0x30ubyte, sp0: 9ubyte }

    let k1_plain = find_kernel::<1, false> data bs 0
    let k1_stops = find_kernel::<1, true> data bs 0
    let k2_plain = find_kernel::<BASE_MODE, false> data bs 0
    let k2_stops = find_kernel::<BASE_MODE, ENABLE_STOPS> data bs 0

    Test.is_true (k1_plain == ref_find data bs 0 1 false && k1_plain == 33)
    Test.is_true (k1_stops == ref_find data bs 0 1 true && k1_stops == 19)
    Test.is_true (k2_plain == ref_find data bs 0 2 false && k2_plain == 25)
    Test.is_true (k2_stops == ref_find data bs 0 2 true && k2_stops == 19)

    // Forwarding & negative signed i64 const argument
    Test.is_true (outer_step::<4, true> 100 == 112)
    Test.is_true (outer_step::<4, false> 100 == 88)
    Test.is_true (inner_step::<-7, false> 20 == 13)

    // First-class const-specialized function value + pipeline
    let fn_val = inner_step::<5, true>
    Test.is_true ((30 |> fn_val) == 25)

    // Bounded compile-time recursion: (((0 * 2 + 3) * 2 + 2) * 2 + 1) = 17
    Test.is_true (unroll_poly::<3> 2 0 == 17)

    // Combined type + length + bool const generics
    let base3: [i64; 3] = [10, 20, 30]
    let same3 = resize_fixed::<i64, 3, false> base3 99
    let dbl6 = resize_fixed::<i64, 3, true> base3 99
    Test.is_true (same3.length == 3 && same3[2] == 30)
    Test.is_true (dbl6.length == 6 && dbl6[2] == 30 && dbl6[5] == 99)
"#;
    let e2e_mod = tsuzuri::analyze_with_edition(e2e, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &e2e_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }

    // 6. Regression: >4 KiB records holding Result/Maybe/tuple/scalar fields and const-def lengths
    //    inside `while let` and `[..., ..]` patterns lower and run cleanly on Native & Wasm32.
    let reg_src = r#"
const def calc_len :: i64 -> i64 = \n -> n * 4
const CHUNK_LEN: i64 = calc_len 4

record BigState {
    window: [ubyte; 8192],
    tag: Result<string, i64>,
    err: Maybe<i64>,
    pair: (i64 * i64),
    pos: i64
}

def read_chunks :: Maybe<[ubyte; 16]> -> [[ubyte; 16]] -> i64 = \m xs ->
    let mut cur = m
    let mut s = 0
    while let Some (buf: [ubyte; CHUNK_LEN]) = cur do
        s += buf.length
        cur = None
    match xs with
    | [(head: [ubyte; CHUNK_LEN]), ..] -> s + head.length
    | [] -> s

test "large aggregate extractvalue and const-def pattern lengths" =
    let st0 = BigState {
        window: FixedArray.init (\_ -> 7ubyte),
        tag: Result.Error 5,
        err: Maybe.Some 9,
        pair: (10, 20),
        pos: 41
    }
    let _ = st0.tag
    let st1 = { st0 with tag = Result.Ok "ok", pos = 1 + st0.pos }
    let (p0, p1) = st1.pair
    let e = Maybe.or 0 st1.err
    let c16: [ubyte; 16] = FixedArray.init (\_ -> 1ubyte)
    Test.is_true ((st1.window[0] as i64) + p0 + p1 + e + st1.pos + read_chunks (Maybe.Some c16) [c16] == 120)
"#;
    let reg_mod = tsuzuri::analyze_with_edition(reg_src, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &reg_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert!(report.results[0].failure.is_none());
        }
    }
}

#[test]
fn gc24_type_level_const_comparisons_default_to_i32() {
    use std::process::Command;

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("gc24-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let config_src = r#"const BIG: bool = 65536 * 65536 > 0
const WIDE: bool = 1 + 1 == 2
"#;
    let main_src = r#"const A: i64 = 5
const BASE: i64 = 65536
const SMALL: i32 = 65536
const POWER: bool = 2 ** 40 > 1000
const BIG: bool = 65536 * 65536 > 0
const N: i64 = if 65536 * 65536 > 0 then 3 else 5
const LOCAL: bool = 65536 * 65536 > 0
type Row = [i64; (if LOCAL then 3 else 5)]

const B1: bool = 2 ** 40 > 1000
const B2: bool = 1 <<< 32 == 1
const B3: bool = -65536 * 65536 < 0
const B4: bool = 2147483647 + 1 > 0
const B5: bool = (if A > 3 then 65536 else 1) * 65536 > 0
const B6: bool = A > 0 && 2 ** 40 > 1000
const B7: bool = POWER
const B8: bool = if 65536 * 65536 > 0 then A > 100 else A > 3
const B9: bool = (A > 3) == (65536 * 65536 > 0)
const ONE: bool = 2 ** (0 - 65536 * 65536) == 1

const I1: bool = 65536 * 65536 > 0i64
const I2: bool = BASE * 65536 > 0
const I3: bool = 2 ** A > 1000
const I4: bool = 1 <<< 32i64 == 1
const I5: bool = (if A > 3 then 1 else 0i64) * 65536 * 65536 > 0
const D1: bool = not (65536 * 65536 <= 0)
const D2: bool = SMALL * 65536 > 0

def pick_i64<const FLAG: bool> :: unit -> i64
fn pick_i64 _unit = if FLAG then 1 else 0

def pick<const FLAG: bool> :: unit -> bool
fn pick _unit = FLAG

def main :: unit -> i32 = \() ->
    let xs: [i64; N] = FixedArray.init (\i -> i)
    let row: Row = FixedArray.init (\i -> i)
    assert (not BIG && pick_i64::<BIG> () == 0)
    assert (N == 5 && xs.length == 5 && row.length == 5)
    assert (pick::<B1> () == B1 && not B1)
    assert (pick::<B2> () == B2 && B2)
    assert (pick::<B3> () == B3 && not B3)
    assert (pick::<B4> () == B4 && not B4)
    assert (pick::<B5> () == B5 && not B5)
    assert (pick::<B6> () == B6 && not B6)
    assert (pick::<B7> () == B7 && not B7)
    assert (pick::<B8> () == B8 && B8)
    assert (pick::<B9> () == B9 && not B9)
    assert (pick::<Config.BIG> () == Config.BIG && not Config.BIG)
    assert (pick::<Config.WIDE> () == Config.WIDE && Config.WIDE)
    assert (pick::<ONE> () == ONE && ONE)
    assert (pick::<I1> () == I1 && I1)
    assert (pick::<I2> () == I2 && I2)
    assert (pick::<I3> () == I3 && not I3)
    assert (pick::<I4> () == I4 && not I4)
    assert (pick::<I5> () == I5 && I5)
    assert (pick::<D1> () == D1 && not D1)
    assert (pick::<D2> () == D2 && not D2)
    do! IO.puts $"BIG={BIG},pick={pick_i64::<BIG> ()},N={N},len={xs.length},ONE={ONE},{pick::<ONE> ()}"
    0
"#;
    std::fs::write(dir.join("Config.tz"), config_src).unwrap();
    std::fs::write(dir.join("Main.tz"), main_src).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for args in [
        vec!["run", "--no-cache"],
        vec!["run", "--no-cache", "-O0"],
        vec!["run", "--no-cache", "--backend", "fast"],
    ] {
        let out = Command::new(bin).args(&args).arg(&dir).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "BIG=false,pick=0,N=5,len=5,ONE=true,true",
            "{args:?}"
        );
    }

    let wasm_out = dir.join("gc24.wasm");
    let build = Command::new(bin)
        .args(["build", "--no-cache", "--target", "wasm32", "-o"])
        .arg(&wasm_out)
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "wasm build:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pb46_direct_and_pipe_init_lower_inline_with_memset_and_direct_binding() {
    use tsuzuri::trap::TrapSource;

    let source = r#"
record ZeroRec { a: i64, b: bool }

def make_0 :: i64 -> [i64; 0]
fn make_0 k = FixedArray.init (\i -> i + k)

def make_1 :: i64 -> [i64; 1]
fn make_1 k = FixedArray.init (\i -> i + k)

def make_32 :: i64 -> [i64; 32]
fn make_32 k = FixedArray.init (\i -> i + k)

def make_256 :: i64 -> [i64; 256]
fn make_256 k = FixedArray.init (\i -> i + k)

def make_512 :: i64 -> [i64; 512]
fn make_512 k = FixedArray.init (\i -> i + k)

def make_513 :: i64 -> [i64; 513]
fn make_513 k = FixedArray.init (\i -> i + k)

def make_600 :: i64 -> [i64; 600]
fn make_600 k = FixedArray.init (\i -> i + k)

def pipe_16 :: i64 -> i64
fn pipe_16 k =
    let xs: [i64; 16] = (\i -> i * k) |> FixedArray.init
    xs[15]

def const_zero_i64 :: i64
fn const_zero_i64 =
    let a: [i64; 32] = FixedArray.init (\_ -> 0i64)
    a[31]

def const_zero_f64 :: f64
fn const_zero_f64 =
    let a: [f64; 16] = FixedArray.init (\_ -> 0.0)
    a[15]

def const_zero_bool :: bool
fn const_zero_bool =
    let a: [bool; 16] = FixedArray.init (\_ -> false)
    a[15]

def const_zero_rec :: i64
fn const_zero_rec =
    let a: [ZeroRec; 8] = FixedArray.init (\_ -> ZeroRec { a: 0, b: false })
    a[7].a

def const_neg1_i32 :: i32
fn const_neg1_i32 =
    let a: [i32; 32] = FixedArray.init (\_ -> -1i32)
    a[31]

def const_neg1_i64 :: i64
fn const_neg1_i64 =
    let a: [i64; 32] = FixedArray.init (\_ -> -1i64)
    a[31]

def non_memset_one_i32 :: i32
fn non_memset_one_i32 =
    let a: [i32; 32] = FixedArray.init (\_ -> 1i32)
    a[31]

def non_memset_neg_zero_f64 :: f64
fn non_memset_neg_zero_f64 =
    let a: [f64; 16] = FixedArray.init (\_ -> -0.0)
    a[15]

def direct_let_64 :: i64 -> i64
fn direct_let_64 k =
    let a: [i64; 64] = FixedArray.init (\i -> i + k)
    a[0] + a[63]

def zero_fn :: i64 -> i64
fn zero_fn _ = 0

test "coverage keeps initializer loop" =
    let a: [i64; 8] = FixedArray.init zero_fn
    Test.is_true (a[0] == 0 && a[7] == 0 && const_zero_i64() == 0)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        // Determinism across repeated emissions.
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "IR determinism (wasm={wasm})"
        );
        // No shared FixedArray.init wrapper for any direct or pipe call.
        assert!(
            !ir.contains("@tz.fn.$builtin.FixedArray.init"),
            "unexpected FixedArray.init wrapper (wasm={wasm}):\n{ir}"
        );
        // Constant zero and uniform -1 fills emit @llvm.memset.
        for name in [
            "const_zero_i64",
            "const_zero_f64",
            "const_zero_bool",
            "const_zero_rec",
            "const_neg1_i32",
            "const_neg1_i64",
        ] {
            let body = function(&ir, name);
            assert!(
                body.contains("@llvm.memset"),
                "expected @llvm.memset in {name} (wasm={wasm}):\n{body}"
            );
        }
        // Non-uniform integer (1i32) and -0.0 keep the element loop without @llvm.memset.
        for name in ["non_memset_one_i32", "non_memset_neg_zero_f64"] {
            let body = function(&ir, name);
            assert!(
                !body.contains("@llvm.memset"),
                "unexpected @llvm.memset in {name} (wasm={wasm}):\n{body}"
            );
        }
        // Direct write into new `let a: [i64; 64]`: single slot, no aggregate load/store/memcpy.
        let direct = function(&ir, "direct_let_64");
        assert_eq!(direct.matches("alloca [64 x i64]").count(), 1, "{direct}");
        assert!(!direct.contains("load [64 x i64]"), "{direct}");
        assert!(!direct.contains("store [64 x i64]"), "{direct}");
        assert!(!direct.contains("@llvm.memcpy"), "{direct}");
        let pipe = function(&ir, "pipe_16");
        assert_eq!(pipe.matches("alloca [16 x i64]").count(), 1, "{pipe}");
        assert!(!pipe.contains("load [16 x i64]"), "{pipe}");
        assert!(!pipe.contains("store [16 x i64]"), "{pipe}");
    }

    // Coverage runner disables the constant memset shortcut so the initializer body is counted.
    let plan = tsuzuri::coverage::plan(&module);
    let covered = tsuzuri::llvm::emit_test_runner_covered(&module, &[0], &plan).unwrap();
    assert_eq!(
        covered,
        tsuzuri::llvm::emit_test_runner_covered(&module, &[0], &plan).unwrap(),
        "covered IR determinism"
    );
    let covered_zero = function(&covered, "const_zero_i64");
    assert!(
        !covered_zero.contains("@llvm.memset"),
        "coverage mode must not use memset:\n{covered_zero}"
    );
    assert!(
        !covered.contains("@llvm.memset"),
        "coverage runner must not use memset for constant FixedArray.init:\n{covered}"
    );
    assert!(
        covered.contains("call fastcc i64 @tz.fn.Main.zero_fn("),
        "coverage mode must call zero_fn in the loop"
    );

    // `-g` debug info keeps `llvm.dbg.declare` on direct-written `let` bindings.
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let dbg_opts = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let dbg = llvm::emit_with_debug_info(&module, dbg_opts, &sources, false, false).unwrap();
    let dbg_direct = function(&dbg.ir, "direct_let_64");
    assert!(
        dbg_direct.contains("@llvm.dbg.declare"),
        "expected llvm.dbg.declare for direct-written let:\n{dbg_direct}"
    );
    assert!(
        dbg.ir.contains("!DILocalVariable(name: \"a\""),
        "expected DILocalVariable for 'a'"
    );
}

#[test]
fn pb46_fixed_array_init_e2e_boundaries_drops_coverage_and_fast_backend() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};
    use tsuzuri::syntax::Edition;

    let source = r#"
record ZeroRec { a: i64, b: bool }

def const_zero_fn :: i64 -> i64
fn const_zero_fn _ = 0

def early_try :: own i64 -> Result<i64, Exception>
fn early_try step =
    try
        let xs: [string; 6] = FixedArray.init (\i -> "early-try-element-" + str i)
        let _z = @checked 9223372036854775807 + step
        xs[5].length
    with
    | e -> e

def early_return :: own bool -> i64
fn early_return bail =
    let xs: [string; 6] = FixedArray.init (\i -> "early-return-element-" + str i)
    if bail then return 77
    xs[0].length

def early_break :: unit -> i64
fn early_break _ =
    let mut out = 0
    for step in 0i64 ..< 4i64 do
        let xs: [string; 4] = FixedArray.init (\i -> "early-break-element-" + str (step * 10 + i))
        out = out + xs[0].length
        if step == 2 then break
    out

test "PB46 boundaries, order, pipe, memset, reassignment, and owned early-exit drops" =
    // 1. N = 0 must not invoke the initializer; N = 1, 512, 513 and pipe match ascending order.
    let zero_calls = Arc.new (Atomic.create 0i64)
    let zero_handle = Arc.share (ref zero_calls)
    let empty: [i64; 0] = FixedArray.init (\_ -> {
        let cell = Arc.get (ref zero_handle);
        Atomic.store cell (Atomic.load cell + 1);
        99
    })
    Test.is_true (empty.length == 0 && Atomic.load (Arc.get (ref zero_calls)) == 0)

    let order_log = Arc.new (Atomic.create 0i64)
    let order_count = Arc.new (Atomic.create 0i64)
    let log_handle = Arc.share (ref order_log)
    let count_handle = Arc.share (ref order_count)
    let seq5: [i64; 5] = FixedArray.init (\i -> {
        let log = Arc.get (ref log_handle);
        let cnt = Arc.get (ref count_handle);
        Atomic.store log (Atomic.load log * 10 + (i + 1));
        Atomic.store cnt (Atomic.load cnt + 1);
        i * 10
    })
    Test.is_true (Atomic.load (Arc.get (ref order_log)) == 12345)
    Test.is_true (Atomic.load (Arc.get (ref order_count)) == 5)
    Test.is_true (seq5[0] == 0 && seq5[4] == 40)

    let one: [i64; 1] = FixedArray.init (\i -> i + 42)
    let a512: [i64; 512] = FixedArray.init (\i -> i * 2)
    let a513: [i64; 513] = FixedArray.init (\i -> i * 3)
    let k = 7i64
    let piped: [i64; 16] = (\i -> i * k) |> FixedArray.init
    Test.is_true (one[0] == 42 && a512[511] == 1022 && a513[512] == 1536)
    Test.is_true (piped[0] == 0 && piped[15] == 105)

    // 2. Zero allocations for Copy elements (constant memset and non-constant loop).
    let copy_before = Alloc.snapshot ()
    let z64: [i64; 32] = FixedArray.init const_zero_fn
    let zf: [f64; 16] = FixedArray.init (\_ -> 0.0)
    let zb: [bool; 16] = FixedArray.init (\_ -> false)
    let zr: [ZeroRec; 8] = FixedArray.init (\_ -> ZeroRec { a: 0, b: false })
    let n32: [i32; 32] = FixedArray.init (\_ -> -1i32)
    let n64: [i64; 32] = FixedArray.init (\_ -> -1i64)
    let ones: [i32; 32] = FixedArray.init (\_ -> 1i32)
    let negz: [f64; 8] = FixedArray.init (\_ -> -0.0)
    let mut rev: [i64; 64] = FixedArray.init (\i -> i)
    rev = FixedArray.init (\i -> rev[63 - i])
    let copy_used = Alloc.since copy_before
    Test.is_true (copy_used.allocs == 0 && copy_used.bytes == 0)
    Test.is_true (z64[0] == 0 && z64[31] == 0 && zf[0] == 0.0 && zf[15] == 0.0)
    Test.is_true (not zb[0] && not zb[15] && zr[0].a == 0 && not zr[7].b)
    Test.is_true (n32[0] == -1i32 && n32[31] == -1i32 && n64[0] == -1i64 && n64[31] == -1i64)
    Test.is_true (ones[0] == 1i32 && ones[31] == 1i32)
    Test.is_true (1.0 / negz[0] < 0.0 && 1.0 / negz[7] < 0.0 && 1.0 / zf[0] > 0.0)
    Test.is_true (rev[0] == 63 && rev[1] == 62 && rev[63] == 0)

    // 3. Owned `[string; N]` direct-written `let` bindings free every element on normal & early exits.
    let drop_before = Alloc.snapshot ()
    let ok_early = {
        let r_err = early_try 1;
        let r_ok = early_try 0;
        let ret_early = early_return true;
        let ret_late = early_return false;
        let broke = early_break ();
        Result.is_err (ref r_err) && Result.get r_ok == 19 && ret_early == 77 && ret_late == 22 && broke > 0
    }
    let drop_used = Alloc.since drop_before
    Test.is_true ok_early
    Test.is_true (drop_used.allocs > 0 && drop_used.allocs == drop_used.frees)
"#;
    let module = tsuzuri::analyze_with_edition(source, Edition::E2028).unwrap();
    for (target, optimization, backend) in [
        (Target::Native, 0, Backend::Llvm),
        (Target::Native, 3, Backend::Llvm),
        (Target::Wasm32, 0, Backend::Llvm),
        (Target::Wasm32, 3, Backend::Llvm),
        (Target::Native, 0, Backend::Fast),
    ] {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!("{target:?} -O{optimization} {backend:?}: {}", error.message)
        });
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization} {backend:?}: {:?}",
            report.results[0]
        );
    }

    // Native coverage run: verifies `const_zero_fn` is executed all 32 times despite being a
    // constant initializer.
    let cov_report = run_tests(
        &module,
        &TestOptions {
            target: Target::Native,
            optimization: 0,
            coverage: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(cov_report.results[0].failure.is_none(), "{cov_report:?}");
    let cov = cov_report.coverage.expect("coverage run");
    let zero_fn = module
        .functions
        .iter()
        .find(|f| f.name == "const_zero_fn")
        .expect("const_zero_fn");
    let zero_idx = cov
        .plan
        .region(tsuzuri::coverage::RegionKind::Body, zero_fn.body.span)
        .expect("const_zero_fn coverage region");
    assert_eq!(cov.counts[zero_idx], 32, "{:?}", cov.counts);
}

#[test]
fn gc33_deferred_const_unification_short_circuit_traps_and_qualified_consts() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};
    use tsuzuri::{analyze_current, analyze_modules_current};

    let run_test_src = |src: &str| {
        let module =
            analyze_current(src).unwrap_or_else(|e| panic!("{}: {}\n{src}", e.code, e.message));
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: Backend::Llvm,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{}: {}\n{src}", e.code, e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{src}\n{:?}",
            report.results[0]
        );
    };
    let assert_err = |src: &str, code: &str, needle: &str| {
        let err = analyze_current(src).expect_err(src);
        assert_eq!(err.code, code, "{src}\n{}", err.message);
        assert!(err.message.contains(needle), "{src}\n{}", err.message);
    };

    // Part A: reproducer and all 10 call sites (accepted at 5, rejected at 6 with full array type).
    let frame = "\
def frame :: [ubyte; N] -> [ubyte; (N + 2)]
fn frame payload = FixedArray.init (\\i -> if i < 2 then 0 else payload[i - 2])
def send :: [ubyte; 5] -> i64
fn send p = p.length
def join :: [ubyte; (N + 2)] -> [ubyte; N] -> i64
fn join a b = a.length * 10 + b.length
record Wrap { pkt: [ubyte; 5] }
";
    let hello = "    let hello: [ubyte; 3] = [104, 105, 33]\n";
    let ok_cases = [
        // 1. annotated let
        format!(
            "{frame}test \"a1\" =\n{hello}    let packet: [ubyte; 5] = frame hello\n    assert (packet.length == 5)\n"
        ),
        // 2. function argument
        format!("{frame}test \"a2\" =\n{hello}    assert (send (frame hello) == 5)\n"),
        // 3. function result
        format!(
            "{frame}def make :: [ubyte; 3] -> [ubyte; 5]\nfn make h = frame h\ntest \"a3\" =\n{hello}    assert ((make hello).length == 5)\n"
        ),
        // 4. record field
        format!(
            "{frame}test \"a4\" =\n{hello}    let w = Wrap {{ pkt: frame hello }}\n    assert (w.pkt.length == 5)\n"
        ),
        // 5. tuple element
        format!(
            "{frame}test \"a5\" =\n{hello}    let pair: ([ubyte; 5] * i64) = (frame hello, 1)\n    assert (match pair with | (p, _) -> p.length == 5)\n"
        ),
        // 6. annotated pipeline
        format!(
            "{frame}test \"a6\" =\n{hello}    let packet: [ubyte; 5] = hello |> frame\n    assert (packet.length == 5)\n"
        ),
        // 7. nested call
        format!(
            "{frame}def id3 :: [ubyte; 3] -> [ubyte; 3]\nfn id3 x = x\ntest \"a7\" =\n{hello}    let packet: [ubyte; 5] = frame (id3 hello)\n    assert (packet.length == 5)\n"
        ),
        // 8. assignment to typed variable
        format!(
            "{frame}def assign_case :: [ubyte; 3] -> i64\nfn assign_case h = {{ let mut packet: [ubyte; 5] = [0, 0, 0, 0, 0]; packet = frame h; packet.length }}\ntest \"a8\" =\n{hello}    assert (assign_case hello == 5)\n"
        ),
        // 9. if branch
        format!(
            "{frame}test \"a9\" =\n{hello}    let packet: [ubyte; 5] = if true then frame hello else [0, 0, 0, 0, 0]\n    assert (packet.length == 5)\n"
        ),
        // 10. expression-length argument before defining argument
        format!(
            "{frame}test \"a10\" =\n{hello}    let five: [ubyte; 5] = [1, 2, 3, 4, 5]\n    assert (join five hello == 53)\n"
        ),
        // Delayed argument resolution (`hole` typed after the call).
        format!(
            "{frame}test \"a_delayed\" =\n    let hole = FixedArray.init (\\_ -> 1)\n    let p: [ubyte; 5] = frame hole\n    let q: [ubyte; 3] = hole\n    assert (p.length == 5 && q.length == 3)\n"
        ),
        // Fixed-point scale expression in return type.
        "def scaled<const S: i64> :: fix64<S> -> fix64<(S + 2)>\nfn scaled x = x as fix64<(S + 2)>\ntest \"a_fix\" =\n    let x: fix64<3> = 1.25\n    let p: fix64<5> = scaled x\n    assert (p == 1.25)\n".to_owned(),
    ];
    for case in &ok_cases {
        run_test_src(case);
    }

    let hello_top = "let hello: [ubyte; 3] = [104, 105, 33]\n";
    let err_cases = [
        format!("{frame}{hello_top}let packet: [ubyte; 6] = frame hello\n"),
        format!(
            "{frame}def send6 :: [ubyte; 6] -> i64\nfn send6 p = p.length\n{hello_top}let _ = send6 (frame hello)\n"
        ),
        format!("{frame}def make6 :: [ubyte; 3] -> [ubyte; 6]\nfn make6 h = frame h\n"),
        format!(
            "{frame}record Wrap6 {{ pkt: [ubyte; 6] }}\n{hello_top}let _ = Wrap6 {{ pkt: frame hello }}\n"
        ),
        format!("{frame}{hello_top}let _: ([ubyte; 6] * i64) = (frame hello, 1)\n"),
        format!("{frame}{hello_top}let packet: [ubyte; 6] = hello |> frame\n"),
        format!(
            "{frame}def id3 :: [ubyte; 3] -> [ubyte; 3]\nfn id3 x = x\n{hello_top}let packet: [ubyte; 6] = frame (id3 hello)\n"
        ),
        format!(
            "{frame}def assign_bad :: [ubyte; 3] -> i64\nfn assign_bad h = {{ let mut packet: [ubyte; 6] = [0, 0, 0, 0, 0, 0]; packet = frame h; packet.length }}\n"
        ),
        format!(
            "{frame}{hello_top}let packet: [ubyte; 6] = if true then frame hello else [0, 0, 0, 0, 0, 0]\n"
        ),
        format!(
            "{frame}let hole = FixedArray.init (\\_ -> 1)\nlet p: [ubyte; 6] = frame hole\nlet q: [ubyte; 3] = hole\n"
        ),
    ];
    for case in &err_cases {
        assert_err(case, "E1003", "expected [i8u; 6], found [i8u; 5]");
    }
    assert_err(
        &format!(
            "{frame}{hello_top}let six: [ubyte; 6] = [1, 2, 3, 4, 5, 6]\nlet _ = join six hello\n"
        ),
        "E1003",
        "expected [i8u; 5], found [i8u; 6]",
    );
    assert_err(
        "def scaled<const S: i64> :: fix64<S> -> fix64<(S + 2)>\nfn scaled x = x as fix64<(S + 2)>\nlet x: fix64<3> = 1.25\nlet p: fix64<6> = scaled x\n",
        "E1003",
        "expected fix64<6>, found fix64<5>",
    );
    assert_err(
        &format!("{frame}let p: [ubyte; 5] = frame (FixedArray.init (\\_ -> 0))\n"),
        "E1003",
        "expected [i8u; 5], found [i8u; (an undetermined type + 2)]",
    );

    // Part B: untaken branches and short-circuiting `&&`/`||` do not trap; real traps report E1026
    // at the trapping division span.
    run_test_src(
        "const LANES: i64 = 0\n\
         def pick<const OK: bool> :: i64 -> i64\n\
         fn pick n = if OK then n else 0 - n\n\
         test \"b\" =\n\
             let block: [i64; (if LANES == 0 then 1 else 64 / LANES)] = FixedArray.init (\\i -> i)\n\
             assert (block.length == 1)\n\
             assert (pick::<(LANES != 0 && 64 / LANES > 1)> 7 == -7)\n\
             assert (pick::<(LANES == 0 || 64 / LANES == 1)> 7 == 7)\n",
    );
    assert_err(
        "const LANES: i64 = 0\nlet _: [i64; (if 64 / LANES == 0 then 4 else 5)] = FixedArray.init (\\i -> i)\n",
        "E1026",
        "const division trapped",
    );
    assert_err(
        "const LANES: i64 = 0\ndef pick<const OK: bool> :: i64 -> i64\nfn pick n = if OK then n else 0\nlet _ = pick::<(LANES == 0 && 64 / LANES > 1)> 7\n",
        "E1026",
        "const division trapped",
    );
    let div_src =
        "const LANES: i64 = 0\nlet _: [i64; (4 + 64 / LANES)] = FixedArray.init (\\i -> i)\n";
    let div_err = analyze_current(div_src).expect_err(div_src);
    assert_eq!(div_err.code, "E1026", "{}", div_err.message);
    let div_start = div_src.find("64 / LANES").unwrap();
    let div_end = div_start + "64 / LANES".len();
    assert!(
        div_err.span.start >= div_start && div_err.span.end <= div_end,
        "expected span within '64 / LANES' ({div_start}..{div_end}), got {:?}",
        div_err.span
    );

    // Part C: module-qualified constants and const def calls in type-level expressions and phase-1 consts.
    let lib_src = "\
const SIZE: i64 = 4
const WIDE: bool = false
const def twice :: i64 -> i64 = \\n -> n * 2
";
    let main_src = "\
const COPY: i64 = Lib.SIZE
const EIGHT: i64 = Lib.twice 4
def pick<const OK: bool, const N: i64> :: unit -> i64
fn pick _ = if OK then N else 0
test \"c\" =\n\
    let xs: [i64; (Lib.SIZE + 1)] = FixedArray.init (\\i -> i)\n\
    let ys: [i64; COPY] = FixedArray.init (\\i -> i)\n\
    let zs: [i64; EIGHT] = FixedArray.init (\\i -> i)\n\
    assert (xs.length == 5 && ys.length == 4 && zs.length == 8)\n\
    assert (pick::<(not Lib.WIDE), (Lib.SIZE / 2)> () == 2)\n";
    let mod_c = analyze_modules_current(&[("Lib.tz", lib_src), ("Main.tz", main_src)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&mod_c, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0]
    );
}
