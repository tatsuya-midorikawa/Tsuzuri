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
    let length =
        "a fixed array length must be an integer literal without a suffix, for example '[f64; 3]'";
    for source in [
        "def f :: [i64; -1] -> i64\nfn f v = 0",
        "def f :: [i64; 4i64] -> i64\nfn f v = 0",
        "def f :: [i64; 0x4] -> i64\nfn f v = 0",
        "def f :: [i64; (4)] -> i64\nfn f v = 0",
    ] {
        rejects_with(source, "E0002", length);
    }
    rejects_with(
        "def f :: [|i64; 2|] -> i64\nfn f v = 0",
        "E0002",
        "list types use '[|T|]', without a length; use '[T; N]' for a fixed-length array",
    );
    rejects_with(
        "def f :: [i64; 1025] -> i64\nfn f v = 0",
        "E1010",
        "fixed array length 1025 exceeds 1024 elements; use '[T]' for larger arrays",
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
        ir.matches("define internal [3 x double] @tz.fn.Main.pass")
            .count()
            + ir.matches("define internal [4 x double] @tz.fn.Main.pass")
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
        ir.matches("define internal [2 x i64] @tz.fn.$builtin.FixedArray.init")
            .count(),
        1,
        "{ir}"
    );
    assert_eq!(
        ir.matches("define internal [3 x i64] @tz.fn.$builtin.FixedArray.init")
            .count(),
        1,
        "{ir}"
    );
}

#[test]
fn fixed_arrays_slice_into_shared_borrows() {
    let ir = accepts(
        "def sum :: ref [i64] -> i64\nfn sum xs =\n    let mut total = 0i64\n    for x in xs do total = total + x\n    total\ndef f :: [i64; 5] -> ref [i64; 5] -> i64\nfn f v r = sum v + sum (ref v[1..3]) + sum r + Array.length v\ndef load :: [f32; 4] -> f32\nfn load v =\n    let lanes: f32x4 = Simd.load v 0\n    Simd.extract lanes 3",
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
            "def f :: own i64 -> i64\nfn f n =\n    let outer = to_string n\n    let mut slots: [ref string; 2] = [ref outer, ref outer]\n    if n > 0 then\n        let inner = to_string (n + 1)\n        Array.write 0 (ref inner) (ref mut slots)\n    slots[0].length\n",
            "E1013",
            "assignment_extends_borrow",
        ),
        (
            "def leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = to_string n\n    let borrowed = ref text\n    let mut fns: [unit -> i64; 2] = [\\() -> 0, \\() -> 1]\n    Array.write 0 (\\() -> String.length borrowed) (ref mut fns[0..1])\n    fns[0]\n",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def f :: i64\nfn f =\n    let text = to_string 12345\n    let borrowed = ref text\n    let mut fns: [unit -> i64; 1] = [\\() -> 0]\n    Array.write 0 (\\() -> String.length borrowed) (ref mut fns)\n    let moved = text\n    fns[0] () + moved.length\n",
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
    Array.sort_in_place (ref mut counts[1..<5])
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
    let mut words: [string; 3] = ["alpha", "beta", to_string 999]
    Array.write 0 (to_string 42) (ref mut words[0..<2])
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
        ir.matches("define internal i64 @tz.fn.Main.total").count(),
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
    rejects(
        "record Grid<'a, const N: i64> { cells: ['a; N] }\ndef f :: Grid<f64, 2000> -> i64\nfn f g = 0",
        "E1010",
    );
}

#[test]
fn integer_constants_name_lengths() {
    accepts("const SIZE: i64 = 3\ndef f :: [f64; SIZE] -> f64\nfn f v = v[2]\nf [1.0, 2.0, 3.0]");
    rejects_with(
        "const BIG: i64 = 5000\ndef f :: [f64; BIG] -> i64\nfn f v = 0",
        "E1010",
        "fixed array length 5000 exceeds 1024 elements; use '[T]' for larger arrays",
    );
    rejects_with(
        "const SUM: i64 = 1 + 2\ndef f :: [f64; SUM] -> i64\nfn f v = 0",
        "E1005",
        "constant 'SUM' cannot be a length; a length constant has type 'i64' and an integer literal value",
    );
    // A private constant used only as a length is used.
    let module =
        analyze("private const SIZE: i64 = 2\ndef f :: [i64; SIZE] -> i64\nfn f v = v[1]").unwrap();
    assert!(
        module
            .warnings
            .iter()
            .all(|warning| warning.code != "W1002"),
        "{:?}",
        module.warnings
    );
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
            caller.contains("call i64 @tz.fn.Main.sum512(ptr %"),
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
