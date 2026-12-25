use tsuzuri::{analyze, llvm};

fn accepts(source: &str) {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    llvm::emit(&module, llvm::Entry::Library).unwrap();
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn record_updates_preserve_types_and_block_parsing() {
    for source in [
        "record Point { x: i64, y: i64 }\nlet point = Point { x: 1, y: 2 }\n{ point with x = 3 }.x",
        "record Point { x: i64, y: i64 }\nlet point = Point { x: 1, y: 2 }\n{ point with x: 3, y: 4, }.y",
        "record Point { x: i64 }\nlet point = Point { x: 1 }\n{ match point with | { x = value } -> value }",
        "record Point { x: i64 }\nlet point = Point { x: 1 }\n{ (match true with | true -> point | false -> point) with x = 42 }.x",
        "record Pair<'a, 'b> { first: 'a, second: 'b }\ndef update :: Pair<i64, string> -> Pair<i64, string>\nfn update pair = { pair with second = \"updated\" }",
        "record Owned { text: string, count: i64 }\ndef update :: Owned -> Owned\nfn update value = { value with count = 2 }",
        "record Point { x: i64 }\nlet point = Point { x: 1 }\nlet other = { point with x = 2 }\npoint.x + other.x",
        "record Point { x: i64 }\nlet point = Point { x: 1 }\nlet update = value -> { point with x = value }\nupdate 42",
        "record Point { x: i64 }\nlet point = Point { x: 1 }\n{ point with x = Maybe.get (Maybe { return 42 }) }.x",
    ] {
        accepts(source);
    }
    let module = analyze("record Point { x: i64 }\ndef update :: Point -> Point\nfn update point = { point with x = 42 }").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("insertvalue %tz.record.Main.Point"));
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn record_updates_reject_invalid_fields_and_ownership() {
    rejects("{ 1 with x = 2 }", "E1005");
    for (update, code) in [
        ("{ point with missing = 1 }", "E1007"),
        ("{ point with x = 1; x = 2 }", "E1001"),
        ("{ point with x = true }", "E1003"),
    ] {
        rejects(
            &format!("record Point {{ x: i64 }}\nlet point = Point {{ x: 1 }}\n{update}.x"),
            code,
        );
    }
    rejects(
        "record Pair<'a> { value: 'a }\nlet pair: Pair<i64> = Pair { value: 1 }\n{ pair with value = \"text\" }",
        "E1003",
    );
    rejects(
        "record Owned { text: string, count: i64 }\nlet value = Owned { text: \"text\", count: 1 }\nlet other = { value with count = 2 }\nvalue.text.length",
        "E1012",
    );
    rejects(
        "record Owned { text: string, count: i64 }\nlet value = Owned { text: \"text\", count: 1 }\nlet borrowed = ref value.text\nlet other = { value with count = 2 }\nborrowed.length",
        "E1014",
    );
    rejects(
        "record Owned { text: string, count: i64 }\ndef update :: ref Owned -> Owned\nfn update borrowed = { deref borrowed with count = 2 }",
        "E1012",
    );
    accepts(
        "record Owned { text: string, count: i64 }\nlet value = Owned { text: \"text\", count: 1 }\n{ value with count = value.text.length }.count",
    );
    rejects(
        "record Owned { text: string, count: i64 }\nlet value = Owned { text: \"text\", count: 1 }\n{ value with count = { let moved = value.text; moved.length } }",
        "E1012",
    );
    rejects(
        "record Owned { text: string, count: i64 }\nlet value = Owned { text: \"text\", count: 1 }\n{ { let moved = value; moved } with count = value.text.length }",
        "E1012",
    );
}

#[test]
fn partial_move_record_updates_enforce_ownership_borrows_and_a31() {
    for source in [
        // Moving one or multiple non-Copy fields before overwriting all of them in `with`.
        "record State { stack: Vec<i64>, label: string, offset: i64 }\n\
         let state = State { stack: Vec.with_cap 4, label: \"init\", offset: 10 }\n\
         let stack = Vec.push 42 state.stack\n\
         let next = { state with stack, offset = state.offset + 1 }\n\
         Vec.len (ref next.stack) + next.label.length + next.offset",
        // Multiple moved fields overwritten, mixed with an unmoved owned field that gets dropped.
        "record Bundle { a: Vec<i64>, b: string, c: string, d: i64 }\n\
         let bundle = Bundle { a: Vec.empty(), b: \"one\", c: \"two\", d: 7 }\n\
         let moved_a = bundle.a\n\
         let moved_b = bundle.b\n\
         let next = { bundle with a = moved_a, b = moved_b + \"!\", c = \"three\", d = bundle.d + 1 }\n\
         next.b.length + next.c.length + next.d",
        // Inline move inside an update expression for an overwritten field + nested partial move.
        "record Inner { left: string, right: string }\n\
         record Outer { inner: Inner, count: i64 }\n\
         let outer = Outer { inner: Inner { left: \"a\", right: \"b\" }, count: 3 }\n\
         let taken = outer.inner.left\n\
         let next = { outer with inner = Inner { left: taken + \"!\", right: \"c\" }, count = outer.count + 1 }\n\
         next.inner.left.length + next.count",
        // Generic record: moving an overwritten field does not infer Copy<'a>.
        "record Pair<'a, 'b> { first: 'a, second: 'b }\ndef replace_first :: Pair<'a, 'b> -> 'a -> ('a * Pair<'a, 'b>)\nfn replace_first pair replacement = { let previous = pair.first; (previous, { pair with first = replacement }) }\nlet (old_vec, updated) = replace_first (Pair { first: Vec.of_array [1, 2], second: \"kept\" }) (Vec.of_array [3])\nVec.len (ref old_vec) + Vec.len (ref updated.first) + updated.second.length",
        // Exclusive borrow in a moved-out field releases its target once dead before record update.
        "record MutView {r} { stack: Vec<i64>, view: ref mut {r} i64 }\n\
         let mut x = 1\n\
         let mut y = 2\n\
         let state = MutView { stack: Vec.empty(), view: ref mut x }\n\
         let taken = state.view\n\
         deref taken = 10\n\
         let next = { state with view = ref mut y }\n\
         x = 20\n\
         deref next.view + x + Vec.len (ref next.stack)",
    ] {
        accepts(source);
    }

    // Kept field already moved -> E1012 naming the moved binding.
    let kept_moved = "record State { stack: Vec<i64>, label: string, offset: i64 }\n\
        let state = State { stack: Vec.empty(), label: \"hi\", offset: 0 }\n\
        let _taken = state.label\n\
        { state with stack = Vec.empty(), offset = 1 }";
    let err = analyze(kept_moved).expect_err(kept_moved);
    assert_eq!(err.code, "E1012", "{kept_moved}\n{}", err.message);
    assert!(err.message.contains("state"), "{}", err.message);

    // Whole record already moved -> E1012 even if all fields are listed in `with`.
    rejects(
        "record Pair { a: string, b: i64 }\n\
         let p = Pair { a: \"x\", b: 1 }\n\
         let _moved = p\n\
         { p with a = \"y\", b = 2 }",
        "E1012",
    );

    // Using any field of a non-Copy record after `{ r with ... }` -> E1012.
    rejects(
        "record State { stack: Vec<i64>, items: [i64] }\n\
         let state = State { stack: Vec.empty(), items: [10, 20] }\n\
         let _moved = state.stack\n\
         let next = { state with stack = Vec.empty() }\n\
         state.items[0] + next.items[0]",
        "E1012",
    );

    // User Drop record itself rejects partial move and record update -> E1012.
    rejects(
        "extern def drop_log :: i64 -> unit\n\
         record Guard { name: string, count: i64 }\n\
         instance Drop<Guard> { fn drop g = drop_log g.count }\n\
         let g = Guard { name: \"a\", count: 1 }\n\
         { g with count = 2 }",
        "E1012",
    );

    // Exclusive borrow of a kept field alive across `{ r with ... }` (edition 2027) -> E1014.
    let borrow_conflict = "record State { stack: Vec<i64>, count: i64 }\n\
        let mut r = State { stack: Vec.empty(), count: 1 }\n\
        let _s = r.stack\n\
        let m = ref mut r.count\n\
        let next = { r with stack = Vec.empty() }\n\
        deref m = 9\n\
        next.count";
    let err_2027 = tsuzuri::analyze_with_edition(borrow_conflict, tsuzuri::syntax::Edition::E2027)
        .expect_err(borrow_conflict);
    assert_eq!(err_2027.code, "E1014", "{}", err_2027.message);

    // Borrowing an overwritten unmoved field into the updated record's own view -> E1014.
    rejects(
        "record SelfView {r} { text: string, view: ref {r} string }\n\
         let outer = \"outer\"\n\
         let r = SelfView { text: \"inner\", view: ref outer }\n\
         let _next = { r with view = ref r.text, text = \"replaced\" }\n\
         0",
        "E1014",
    );

    // A31: local borrow stored in a kept field still cannot escape its owner's block -> E1013.
    rejects(
        "record Holder {r} { stack: Vec<i64>, view: ref {r} string }\nlet escaped = { let local = \"short\" + \"!\"; let h = Holder { stack: Vec.empty(), view: ref local }; let _s = h.stack; { h with stack = Vec.empty() } }\nescaped.view.length",
        "E1013",
    );

    // B14: tuple destructuring assignment enforces A31 stored-borrow lifetimes, exclusivity, and non-Copy moves.
    accepts(
        "let mut a = \"one\"\nlet mut b = Vec.of_array [1, 2]\n(a, _, b) = (\"two\", Vec.of_array [9], b)\na.length + Vec.len (ref b)",
    );
    rejects(
        "let long = \"long\"\nlet mut out = ref long\n{ let short = \"short\" + \"!\"; (out, _) = (ref short, 1) }\nout.length",
        "E1013",
    );
    rejects("let mut x = 1\n(x, x) = (2, 3)\nx", "E1014");
}

#[test]
fn checks_every_integer_width_signedness_and_boundary() {
    for bits in [8, 16, 32, 64, 128] {
        let signed_max = (1u128 << (bits - 1)) - 1;
        let unsigned_max = u128::MAX >> (128 - bits);
        for (ty, maximum) in [
            (format!("i{bits}"), signed_max),
            (format!("i{bits}u"), unsigned_max),
        ] {
            accepts(&format!(
                "fn f(x: {ty}) -> {ty} {{ let y: {ty} = {maximum}; (x + y) * 2 / 1 % 3 }}"
            ));
            accepts(&format!("fn f() -> {ty} {{ {maximum}{ty} }}"));
            if maximum != u128::MAX {
                rejects(&format!("fn f() -> {ty} {{ {} }}", maximum + 1), "E1009");
            }
            if ty.ends_with('u') {
                rejects(&format!("fn f() -> {ty} {{ -1 }}"), "E1009");
            } else {
                accepts(&format!("fn f() -> {ty} {{ -{} }}", signed_max + 1));
                rejects(
                    &format!("fn f() -> {ty} {{ -{} }}", signed_max + 2),
                    "E1009",
                );
            }
        }
    }
    accepts("fn f(x: sbyte) -> i8 { x } fn g(x: byte) -> i8u { x } fn h(x: ubyte) -> i8u { x }");
    accepts("fn f(x: &i8) -> i128u { let y = *x as i128u; y + (-128i8 as i128u) }");
    rejects("fn f(x: i8) -> i16 { x }", "E1003");
    rejects("fn f(x: i8) -> i8u { x }", "E1003");
    rejects("fn f() -> Int { 1 }", "E1004");
    rejects("record f128 {}", "E1001");
}

#[test]
fn checks_all_float_formats_and_contextual_literals() {
    for ty in ["f16", "f32", "f64", "f128", "d32", "d64", "d128"] {
        accepts(&format!(
            "fn f(x: {ty}) -> {ty} {{ let a: {ty} = 0.1; (x + a) / 2.0 }}"
        ));
        accepts(&format!("fn f() -> {ty} {{ 1{ty} + -0.25{ty} }}"));
        accepts(&format!("fn f(x: {ty}) -> bool {{ 1.0 < x }}"));
        accepts(&format!("fn f(x: {ty}) -> d128 {{ x as d128 }}"));
    }
    accepts("fn f() -> f128 { 1.189731495357231765085759326628007e4932 }");
    accepts("fn f() -> d128 { 9.999999999999999999999999999999999e6144 }");
    rejects("fn f() -> f128 { 1e4933 }", "E1009");
    rejects("fn f() -> d128 { 1e6145 }", "E1009");
    rejects("fn f() -> d32 { 1.0f64 }", "E1003");
    rejects("fn f() -> f16 { 65520.0 }", "E1009");
}

#[test]
fn lowers_common_numeric_casts_to_native_instructions() {
    for bits in [8, 16, 32, 64] {
        for (suffix, instruction, sign) in [("", "sitofp", "s"), ("u", "uitofp", "u")] {
            for (float, llvm_float) in [(32, "float"), (64, "double")] {
                let source = format!(
                    "def to_float_value :: i{bits}{suffix} -> f{float}\n\
                     fn to_float_value x = x as f{float}\n\
                     def to_integer_value :: f{float} -> i{bits}{suffix}\n\
                     fn to_integer_value x = x as i{bits}{suffix}"
                );
                let module = analyze(&source).unwrap();
                let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
                assert!(ir.contains(&format!("{instruction} i{bits}")));
                let declaration =
                    format!("declare i{bits} @llvm.fpto{sign}i.sat.i{bits}.f{float}({llvm_float})");
                assert_eq!(ir.matches(&declaration).count(), 1);
                assert!(!ir.contains("@tsuzuri_soft_"));
            }
        }
    }
    let module = analyze(
        "def narrow :: f64 -> f32\nfn narrow x = x as f32\n\
         def widen :: f32 -> f64\nfn widen x = x as f64\n\
         def integer :: f64 -> i64\nfn integer x = (x as i64) + int x",
    )
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("fptrunc double"));
    assert!(ir.contains("fpext float"));
    assert_eq!(
        ir.matches("declare i64 @llvm.fptosi.sat.i64.f64(double)")
            .count(),
        1
    );
    assert!(!ir.contains("@tsuzuri_soft_"));
}

#[test]
fn retains_exact_software_conversions_for_wide_and_decimal_types() {
    for (from, to) in [
        ("i128", "f32"),
        ("i128u", "f64"),
        ("f64", "i128"),
        ("f32", "i128u"),
        ("f16", "f32"),
        ("f64", "f16"),
        ("f128", "f64"),
        ("i64", "f128"),
        ("d32", "f64"),
        ("f32", "d64"),
        ("d128", "i64"),
    ] {
        let module = analyze(&format!(
            "def convert :: {from} -> {to}\nfn convert x = x as {to}"
        ))
        .unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert!(
            ir.contains("call void @tsuzuri_soft_cast"),
            "{from} -> {to}"
        );
    }
}

#[test]
fn accepts_moves_borrows_partial_moves_and_local_mutation() {
    for source in [
        "fn f() -> string { let a = \"hello\"; let b = a; b }",
        "fn f(s: &string) -> i64 { s.length } fn g() -> i64 { let s = \"日本語\"; f(&s) + f(&s) }",
        "fn f() -> string { let s = \"x\"; let r = &s; let _ = r.length; s }",
        "fn id(s: &string) -> &string { s } fn f() -> i64 { let s = \"x\"; id(&s).length }",
        "fn choose(left: &string, right: &string) -> &string { left } fn use() -> i64 { let left = \"left\"; let right = \"right\"; choose(&left, &right).length }",
        "fn first(s: &[string]) -> &string { &s[0] } fn f() -> string { let a = [\"a\", \"b\"]; strdup(first(&a)) }",
        "fn f(x: &mut i64) -> unit { *x = *x + 1; } fn g() -> i64 { let mut x = 1; f(&mut x); x }",
        "fn f() -> string { let mut x = \"a\"; let r = &mut x; *r = \"b\"; x }",
        "fn f() -> i64 { let mut x = 1; let a = &x; let b = &x; let n = *a + *b; x = n; x }",
        "fn f() -> i64 { let mut x = 1; let r = &mut x; let s = &mut *r; *s = 2; *r = 3; x }",
        "record R { x: string, y: string } fn f() -> string { let r = R { x: \"a\", y: \"b\" }; let x = r.x; x + r.y }",
        "record R { x: string, y: i64 } fn f() -> i64 { let r = R { x: \"a\", y: 1 }; let _ = r.x; r.y }",
        "fn f() -> bool { let s = \"x\"; s == s && { let t = \"x\"; t } == s }",
        "fn f() -> string { let mut s = \"a\"; let t = s; s = \"b\"; t + s }",
        "fn f(flag: bool) -> string { let s = \"a\"; if flag { s } else { s } }",
        "fn f() -> string { let s = \"\\u{1f600}\\n\\0\"; strdup(&s) }",
        "fn f(x: i32) -> i32 { let a: [i32] = [x, 2, 3, 4]; let b = a; a[0] + b[1] }",
        "fn f() -> unit { (); {} }",
    ] {
        accepts(source);
    }
}

#[test]
fn rejects_use_after_move_borrow_conflicts_and_escaping_references() {
    for (source, code) in [
        ("fn f() -> string { let s = \"x\"; let t = s; s }", "E1012"),
        ("fn f(s: &string) -> string { *s }", "E1012"),
        ("fn f() -> string { let a = [\"a\", \"b\"]; a[0] }", "E1012"),
        (
            "record R { x: string } fn f() -> R { let r = R { x: \"a\" }; let _ = r.x; r }",
            "E1012",
        ),
        (
            "fn f(flag: bool) -> string { let s = \"x\"; let _ = if flag { s } else { \"y\" }; s }",
            "E1012",
        ),
        (
            "fn f(flag: bool) -> string { let s = \"x\"; let _ = flag && { let _ = s; true }; s }",
            "E1012",
        ),
        (
            "fn f() -> i64 { let s = \"x\"; let r = &s; let t = s; r.length }",
            "E1014",
        ),
        (
            "fn f() -> i64 { let mut x = 1; let a = &x; let b = &mut x; *a + *b }",
            "E1014",
        ),
        (
            "fn f() -> i64 { let mut x = 1; let a = &mut x; let b = &mut x; *a + *b }",
            "E1014",
        ),
        (
            "fn f() -> i64 { let mut x = 1; let a = &mut x; x + *a }",
            "E1014",
        ),
        ("fn f() -> i64 { let x = 1; let a = &mut x; *a }", "E1014"),
        ("fn f(x: &i64) -> unit { *x = 2; }", "E1014"),
        (
            "fn f() -> i64 { let mut x = 1; let a = &mut x; let b = &mut *a; *a = 2; *b }",
            "E1014",
        ),
        (
            "record R { x: i64 } fn f() -> unit { let mut r = R { x: 1 }; r.x = 2; }",
            "E1012",
        ),
        ("fn f() -> &string { let s = \"x\"; &s }", "E1013"),
        ("fn f(s: &string) -> &string { let t = \"x\"; &t }", "E1013"),
        (
            "fn choose(left: &string, right: &string) -> &string { left } fn use() -> i64 { let left = \"left\"; let borrowed = { let right = \"right\"; choose(&left, &right) }; borrowed.length }",
            "E1013",
        ),
        (
            "fn f() -> i64 { let r = { let s = \"x\"; &s }; r.length }",
            "E1013",
        ),
        (
            "fn f() -> i64 { let s = \"outer\"; let mut r = &s; { let t = \"inner\"; r = &t; }; r.length }",
            "E1013",
        ),
        (
            "fn f() -> i64 { let r = &\"temporary\"; r.length }",
            "E1013",
        ),
        ("record R { s: &mut string }", "E1013"),
        ("fn f() -> utf8string { u8\"\\u{d800}\" }", "E0001"),
        ("fn f() -> string { \"\\q\" }", "E0001"),
        ("export fn f(s: string) -> i64 { s.length }", "E1008"),
        ("export fn f(x: f128) -> f128 { x }", "E1008"),
    ] {
        rejects(source, code);
    }
}

#[test]
fn guards_reads_while_other_operands_are_evaluated() {
    rejects(
        "record R { s: string } fn f() -> string { let a = [R { s: \"x\" }]; a[0].s }",
        "E1012",
    );
    accepts("fn f(value: &[[i128]]) -> unit {}");
    rejects(
        "fn replace(s: &mut string) -> unit { *s = \"changed\"; } fn f() -> i64 { let mut s = \"original\"; let r = &mut s; let shared = &*r; replace(r); shared.length }",
        "E1014",
    );
    rejects(
        "fn replace(s: [&mut string]) -> unit { *s[0] = \"changed\"; } fn f() -> i64 { let mut s = \"original\"; let refs = [&mut s]; let shared = &*refs[0]; replace(refs); shared.length }",
        "E1005",
    );
    rejects(
        "fn f() -> bool { let s = \"x\"; s == { let t = s; t } }",
        "E1014",
    );
    rejects(
        "fn f() -> i16u { let s = \"x\"; s[{ let t = s; 0 }] }",
        "E1014",
    );
    rejects(
        "fn use(a: &string, b: string) -> unit {} fn f() -> unit { let s = \"x\"; use(&s, s) }",
        "E1014",
    );
}
