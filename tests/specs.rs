//! The language changes of `_specs/`: literals, operators, `@checked`,
//! `try ... with ... finally`, IO direct style, and callback-first std functions.
//! Runtime results on native and WASM at -O0/-O3 are in `tests/features.mjs`
//! (suite `exceptions`).
use tsuzuri::check::{Type, TypedExprKind};
use tsuzuri::{analyze, llvm};

fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    ir
}

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn entry_type(source: &str) -> Type {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    module.functions[module.entry.unwrap()]
        .signature
        .result
        .clone()
}

#[test]
fn literal_suffixes_and_defaults_follow_the_spec() {
    let fix = |bits, scale| Type::FixedPoint(bits, Box::new(Type::Length(scale)));
    for (source, ty) in [
        ("86y", Type::Integer(8, true)),
        ("86uy", Type::Integer(8, false)),
        ("86s", Type::Integer(16, true)),
        ("86us", Type::Integer(16, false)),
        ("86", Type::Integer(32, true)),
        ("86i", Type::Integer(32, true)),
        ("86u", Type::Integer(32, false)),
        ("86il", Type::Integer(64, true)),
        ("86ul", Type::Integer(64, false)),
        ("86q", Type::Integer(128, true)),
        ("86iq", Type::Integer(128, true)),
        ("86uq", Type::Integer(128, false)),
        ("0x10il", Type::Integer(64, true)),
        ("0b101uy", Type::Integer(8, false)),
        ("4.14hf", Type::Binary(16)),
        ("4.14f", Type::Binary(32)),
        ("4.14", Type::Binary(64)),
        ("4.14lf", Type::Binary(64)),
        ("4.14qf", Type::Binary(128)),
        ("0.7833hm", Type::Decimal(32)),
        ("0.7833m", Type::Decimal(64)),
        ("0.7833qm", Type::Decimal(128)),
        ("0.5r", Type::Rational(64)),
        ("0.5qr", Type::Rational(128)),
        ("-0.5r", Type::Rational(64)),
        ("12.50fx", fix(64, 2)),
        ("-12.50fx", fix(64, 2)),
        ("-92233720368547758.08fx", fix(64, 2)),
        ("1200fx", fix(64, 0)),
        ("1200fx2", fix(64, 2)),
        ("1.2e-3fx", fix(64, 4)),
        ("12.50qfx", fix(128, 2)),
        ("1qfx38", fix(128, 38)),
        (
            "const C: fix64<2> = 12.50fx\nconst D: fix64<2> = -2.50fx\nC + D",
            fix(64, 2),
        ),
        // Type-name suffixes and `I` coexist with short suffixes.
        ("1200d64", Type::Decimal(64)),
        ("86i8u", Type::Integer(8, false)),
        ("86ubyte", Type::Integer(8, false)),
        ("86sbyte", Type::Integer(8, true)),
        ("99n == 99I", Type::Bool),
        ("'a'B", Type::Integer(8, false)),
        ("let x: byte = 1\nx", Type::Integer(8, false)),
        ("let x: sbyte = 1\nx", Type::Integer(8, true)),
        // Literals take the type their uses require, like Rust.
        ("let x = 1\nlet y: i64 = x\ny", Type::I64),
        ("let r: f64 = 2\nr", Type::F64),
        ("let r: d64 = -2\nr", Type::Decimal(64)),
    ] {
        assert_eq!(entry_type(source), ty, "{source}");
    }
    // Top-level code shows these arrays through Display, so check them through annotations.
    accepts(
        "let bytes: [i8u] = \"ab\"B\nlet scalars: [utf8char] = u8\"é\"B\nbytes.length + scalars.length",
    );
    accepts("let x = 12.50fx\nmatch x with | 12.50fx -> 1 | -12.50fx -> 2 | _ -> 0");
    // A literal outside i32 needs a suffix or a wider use.
    rejects("let big = 3000000000\nbig", "E1009");
    entry_type("let big = 3000000000\nlet wide: i64 = big\nwide");
    rejects("0.125fx2", "E1003");
    rejects("-0.125fx2", "E1003");
    for source in ["12fx19", "12qfx39", "0.1234567890123456789fx"] {
        assert_eq!(
            tsuzuri::parser::parse(source).unwrap_err().code,
            "E1003",
            "{source}"
        );
    }
    for (legacy, hint) in [
        ("86l", "'il'"),
        ("86L", "'q'"),
        ("86UL", "'uq'"),
        ("1.5F", "'qf'"),
        ("1.5M", "'qm'"),
    ] {
        let err = tsuzuri::parser::parse(legacy).unwrap_err();
        assert_eq!(err.code, "E0001", "{legacy}");
        assert!(
            err.into_data().help.as_deref().unwrap_or("").contains(hint),
            "{legacy}"
        );
    }
    for source in [
        "0x10hf", "0b1m", "0x10fx", "0b10fx", "1.5n", "1.5I", "'é'B", "\"é\"B", "$\"x\"B",
    ] {
        assert_eq!(
            tsuzuri::parser::parse(source).unwrap_err().code,
            "E0001",
            "{source}"
        );
    }
    // An integer literal used where another type is required reports a mismatch.
    rejects("let xs = [1, true]\n0", "E1003");
}

#[test]
fn bigint_literals_and_operators_are_typed() {
    let module = analyze(
        "let a = 9999999999999999999999999999I\nlet b: bigint = 2\nlet c = -a * b ** 3I % 7I\nc < a && c != b",
    )
    .unwrap();
    assert_eq!(
        module.functions[module.entry.unwrap()].signature.result,
        Type::Bool
    );
    rejects("let a = 1I + 1\nlet b: i64 = a\nb", "E1003");
    // The representation is opaque, so every value keeps canonical digits.
    for source in [
        "let value = BigInt { negative: true, limbs: [] }\n0",
        "let value = 5I\nvalue.limbs.length",
        "let value = 5I\nlet other = { value with negative = true }\n0",
        "match 5I with\n| BigInt { negative = sign } -> 0",
    ] {
        rejects(source, "E1022");
    }
    // GD58 Part A: unsuffixed integers >= 2^128 accepted as bigint, f64/f128, and d128.
    let p128 = "340282366920938463463374607431768211456";
    let hex128 = "0x100000000000000000000000000000000";
    let bin128 = format!("0b1{}", "0".repeat(128));
    let p10_39 = format!("1{}", "0".repeat(39));
    let wide_bigint = format!(
        "let a: bigint = {p128}\n\
         let b: bigint = -{p128}\n\
         let c: bigint = {hex128}\n\
         let d: bigint = {bin128}\n\
         let e = 1n + {p128}\n\
         let f = {p128} + 1n\n\
         let xs = [1n, {p128}]\n\
         a == {p128}n && b == -{p128}n && c == a && d == a && e == f && xs[1] == a"
    );
    accepts(&wide_bigint);
    accepts(&format!(
        "const K: f64 = {p128}\nlet x: f64 = {p128}\nlet y: f128 = {p128}\nlet z: d128 = {p10_39}\nlet xs = [1.5, {p128}]\nlet _: f64 = xs[1]\nx + K"
    ));
    // Unconstrained / integer-typed wide unsuffixed literals report E1009; suffixed uq keeps E0002.
    for source in [
        format!("let x = {p128}\nx"),
        format!("let x: i64 = {p128}\nx"),
    ] {
        let err = analyze(&source).expect_err(&source);
        assert_eq!(err.code, "E1009", "{source}: {}", err.message);
        assert_eq!(err.kind, Some("integer_literal_out_of_range"), "{source}");
    }
    rejects(&format!("let x = {p128}uq\nx"), "E0002");
    rejects(
        "type Bad = [i64; (340282366920938463463374607431768211456)]",
        "E1009",
    );
}

#[test]
fn operators_have_fsharp_forms_and_precedence() {
    for source in [
        "let a = +1\nlet b = -a\na + b",
        "2 ** 3 ** 2 == 512 && 1 + 2 * 3 ** 2 == 19",
        "((0b1100 &&& 0b1010 ||| 1 <<< 4) ^^^ ~~~0) == ((8 | 16) ^ ~0)",
        "-16 >>> 2 == -4 && Bits.ushr (-16) 30 == 3",
        "let f = (\\x -> x + 1) >> (\\x -> x * 2)\nlet g = (\\x -> x + 1) << (\\x -> x * 2)\nf 1 + g 1",
        "not true || (false |> not)",
        "ignore \"dropped\"\n1",
        "let total = 1\n         |> (\\x -> x + 1)\n         >> (\\x -> x * 2)\ntotal",
        "2.0 ** 0.5 > 1.4 && 2.0f ** 2.0f == 4.0f",
    ] {
        accepts(source);
    }
    rejects("\"a\" ** \"b\"", "E1005");
    rejects("+\"text\"", "E1005");
    // `not` is a builtin name, like `assert`.
    rejects("def not :: bool -> bool = \\x -> x\n0", "E1001");
}

#[test]
fn power_lowers_without_generic_dispatch() {
    let ir = accepts("export def p :: i64 -> i64 -> i64 = \\a b -> a ** b");
    let body = ir.split("@tz.fn.Main.p(").nth(1).unwrap();
    assert!(body.contains("mul i64"), "{body}");
    let ir = accepts("export def p :: f64 -> f64 -> f64 = \\a b -> a ** b");
    assert!(ir.contains("call double @tsuzuri_math_pow_f64"), "{ir}");
    let ir = accepts("export def p :: i64 -> i64 -> i64 = \\a b -> @checked a ** b");
    assert!(ir.contains("@llvm.smul.with.overflow.i64"), "{ir}");
    // A group holding a decimal literal is typed as floating-point regardless of order (TYP-028);
    // a previously bound integer literal stays an integer and is rejected.
    assert_eq!(entry_type("let x = 2 ** 0.5\nx"), Type::F64);
    rejects("let n = 2\nlet x = n ** 0.5\nx", "E1005");
}

#[test]
fn try_with_finally_returns_result_and_checks_its_rules() {
    let module = analyze(
        "def f :: i32 -> Result<i32, Exception> = \\x ->\n    try\n        @checked x + 1\n    with\n    | e is OverflowException -> e\n    finally\n        ()\nf 1",
    )
    .unwrap();
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "f")
        .unwrap();
    assert!(matches!(function.signature.result, Type::Union(..)));
    // The entry drops the `Result`, which has no Display instance.
    assert_eq!(
        module.functions[module.entry.unwrap()].signature.result,
        Type::Unit
    );
    // A result-only `'E` is the caught exception, with or without `@'E : Err`.
    for constraint in ["\n    @'E : Err", ""] {
        accepts(&format!(
            "def f :: i32 -> Result<i32, 'E>{constraint} = \\x ->\n    try\n        @checked x * x\n    with\n    | e -> e\nf 3"
        ));
    }
    // The handler's value must implement Err.
    rejects(
        "def f :: i32 -> i32 = \\x ->\n    match try x with | _ -> 0 with\n    | Ok v -> v\n    | Error _ -> 0\nf 1",
        "E1005",
    );
    // break and continue cannot leave a try whose finally must run first.
    rejects(
        "while true do\n    let r = try break with | e -> e finally ()\n    ()\n0",
        "E1023",
    );
    accepts("while true do\n    let r = try 1 with | e -> e\n    break\n0");
    // Handler arms need not be exhaustive: an unmatched exception propagates.
    accepts(
        "def f :: i64 -> Result<i64, Exception> = \\x ->\n    try @checked x * x with | e when x < 0 -> e\nf 2",
    );
    rejects("try 1 finally ()", "E0002");
}

#[test]
fn checked_arithmetic_raises_or_traps_by_scope() {
    let ir = accepts("export def f :: i64 -> i64 = \\x -> @checked x + 1");
    assert!(ir.contains("@llvm.sadd.with.overflow.i64"), "{ir}");
    assert!(ir.contains("call void @llvm.trap()"), "{ir}");
    let ir = accepts(
        "export def f :: i64 -> i64 = \\x ->\n    match try (@checked x - 1) with | e -> e with\n    | Ok v -> v\n    | Error _ -> 0",
    );
    let body = ir.split("@tz.fn.Main.f(").nth(1).unwrap();
    assert!(body.contains("@llvm.ssub.with.overflow.i64"), "{body}");
    // Unchecked arithmetic still wraps without overflow intrinsics.
    let ir = accepts("export def f :: i64 -> i64 = \\x -> x * 3");
    assert!(!ir.contains("with.overflow"), "{ir}");
    // Floats are unchanged by @checked.
    accepts("export def f :: f64 -> f64 = \\x -> @checked x * x");
}

#[test]
fn entry_values_print_through_display_or_are_dropped() {
    assert_eq!(entry_type("[1, 2]"), Type::String);
    assert_eq!(entry_type("record R { x: i64 }\nR { x: 1 }"), Type::Unit);
    // B13: `Maybe` and `Result` have `Display`, so their values print too.
    assert_eq!(entry_type("Some 1"), Type::String);
    assert_eq!(
        entry_type("record R { x: i64 }\nSome (R { x: 1 })"),
        Type::Unit
    );
    // Top-level IO binds followed by a plain value run directly.
    assert_eq!(
        entry_type("do! IO.puts \"hi\" |> ignore\n42"),
        Type::Integer(32, true)
    );
    // Ending in `do!` still builds the IO action that the entry runs.
    assert!(matches!(entry_type("do! IO.puts \"hi\""), Type::Record(..)));
}

#[test]
fn functions_accept_spec_signatures_guards_and_constraints() {
    for source in [
        "def add :: i32 -> i32 -> i32 = \\x y -> x + y\nadd 1 2",
        "@literal\ndef PI :: f64 = 3.14\nlet r: f64 = 2\nPI * (r ** 2)",
        "let positive = \\x when x > 0 -> x * 2\npositive 3",
        "def run :: i32 =\n    do! IO.puts \"Hello\"\n    |> ignore\n    0\nrun",
    ] {
        accepts(source);
    }
    // Every 'def' form writes '::' before its type.
    for source in [
        "def add : i32 -> i32 -> i32 = \\x y -> x + y\nadd 1 2",
        "@literal\ndef PI : f64 = 3.14\nPI",
        "def rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)\nand odd : i64 -> bool = \\n -> n != 0 && even (n - 1)\neven 4",
        "class Size<'a> { def size : 'a -> i64 }\n0",
        "extern def host_add : i64 -> i64 -> i64\n0",
    ] {
        assert!(rejects(source, "E0002").starts_with("use '::'"), "{source}");
    }
    let module = analyze(
        "record Foo { num: i32 }\ndef value :: Foo -> i32 = \\x -> x.num\ndef add :: 'T -> 'T -> 'U\n    @'T : (#value: 'T -> 'U) = \\x -> \\y ->\n        ('T.value x) + ('T.value y)\nadd (Foo { num: 10 }) (Foo { num: 20 })",
    )
    .unwrap();
    assert_eq!(
        module.functions[module.entry.unwrap()].signature.result,
        Type::Integer(32, true)
    );
    // The annotation must match the module function.
    rejects(
        "record Foo { num: i32 }\ndef value :: Foo -> i32 = \\x -> x.num\ndef get :: 'T -> string\n    @'T : (#value: 'T -> string) = \\x -> 'T.value x\nget (Foo { num: 1 })",
        "E1003",
    );
}

#[test]
fn std_higher_order_functions_take_the_callback_first() {
    for source in [
        "let values = [3, 5, 8]\nvalues |> Array.map (\\x -> x * 2) |> Array.sum",
        "let values = [3, 5, 8]\nvalues |> (Array.map (\\x -> x * 2) >> Array.sum)",
        "let texts = [\"a\", \"bb\"]\ntexts |> Array.mapr (\\t -> t.length) |> Array.sum",
        "let texts = [\"a\", \"bb\"]\nArray.foldr (\\total t -> total + t.length) 0 (ref texts)",
        "let xs = [1, 2, 3]\nArray.fold_back (\\x state -> state * 10 + x) 0 (ref xs)",
        "let xs = [|1, 2, 3|]\nList.fold (\\s x -> s + x) 0 (ref xs)",
        "Seq.unfold (\\n -> if n < 3 then Maybe.Some (n, n + 1) else Maybe.None) 0 |> Seq.map (\\n -> n * 2) |> Seq.to_array",
        "let set = Set.singleton \"x\"\nSet.fold (\\total key -> total + key.length) 0 (ref set)",
    ] {
        accepts(source);
    }
    // A temporary passed where a shared reference is expected lives until the call returns.
    let ir = accepts("Array.sum (Array.map (\\x -> x + 1) (ref [1il, 2]))");
    assert!(ir.contains("@tz.fn.Array.sum"), "{ir}");
    rejects(
        "let values = [1, 2]\nlet first = Array.try_findr (\\x -> deref x > 0) (Array.copy (ref values))\n0",
        "E1013",
    );
}

#[test]
fn not_and_full_applications_lower_to_the_operator() {
    let module = analyze("export def f :: bool -> bool = \\x -> not x").unwrap();
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "f")
        .unwrap();
    assert!(matches!(function.body.kind, TypedExprKind::Unary(..)));
}

#[test]
fn nl02_symmetric_unsuffixed_inference_and_deferred_float_literals() {
    let d64_defs = "def add_d64 :: d64 -> d64 -> d64 = \\a b -> a + b\n\
                    def sum_d64 :: ref [d64] -> d64 = \\xs -> Array.fold (\\acc x -> acc + x) 0 xs\n\
                    def borrow_d64 :: ref d64 -> d64 = \\r -> deref r + 1\n";
    for (body, expected_ty) in [
        ("12 |> add_d64 24", Type::Decimal(64)),
        ("(10 + 2) |> add_d64 24", Type::Decimal(64)),
        ("12.5 |> add_d64 24.0", Type::Decimal(64)),
        ("(10 + 2) |> borrow_d64", Type::Decimal(64)),
        ("(12 + 24) + 36m", Type::Decimal(64)),
        ("(-12 + 24) + 36m", Type::Decimal(64)),
        ("(10 / 4) + 0.5m", Type::Decimal(64)),
        ("(12 * 2) < 30m", Type::Bool),
        (
            "let price = 1200m\nlet xs = [0, price]\nxs[0]",
            Type::Decimal(64),
        ),
        (
            "let price = 1200m\nlet xs = [10 + 2, 24, price]\nxs[0]",
            Type::Decimal(64),
        ),
        (
            "let price = 1200m\nmatch [|0, price|] with | h :: _ -> h | [||] -> 0",
            Type::Decimal(64),
        ),
        (
            "let price = 1200m\nif true then 0 else price",
            Type::Decimal(64),
        ),
        (
            "let price = 1200m\nif false then 0 elif true then 10 + 2 else price",
            Type::Decimal(64),
        ),
        (
            "let opt: Maybe<d64> = Maybe.Some 1200m\nmatch opt with\n| Maybe.None -> 0\n| Maybe.Some p -> p",
            Type::Decimal(64),
        ),
        (
            "let u: (i64 | f64 | bool) = true\nmatch u with\n| :? (i64 | f64) as _n -> 0\n| :? bool -> 1m",
            Type::Decimal(64),
        ),
        ("let x = 0.1\nlet y = 0.2\nadd_d64 x y", Type::Decimal(64)),
        ("let x = -0.1\nlet y = 0.4\nadd_d64 x y", Type::Decimal(64)),
        ("let xs = [1.5, 2.5]\nsum_d64 (ref xs)", Type::Decimal(64)),
        ("let z = 1.5\nz", Type::F64),
    ] {
        let src = format!("{d64_defs}{body}");
        assert_eq!(entry_type(&src), expected_ty, "{body}");
        accepts(&src);
    }

    // Verify exact decimal preservation (`0.1 + 0.2 == 0.3m`) and symmetric runtime values.
    let runtime_check = "\
def add_d64 :: d64 -> d64 -> d64 = \\a b -> a + b
def poly_add :: Add<'a> => own 'a -> own 'a -> 'a = \\a b -> a + b
def add_fix2 :: fix64<2> -> fix64<2> -> fix64<2> = \\a b -> a + b
def add_r64 :: r64 -> r64 -> r64 = \\a b -> a + b

test \"nl02 exact decimal and symmetric inference\" =
    let x = 0.1
    let y = 0.2
    assert (add_d64 x y == 0.3m)
    assert ((12 |> add_d64 24) == 36m)
    assert (((10 + 2) |> add_d64 24) == 36m)
    assert ((0.5 |> poly_add 1) == 1.5)
    assert ((12 |> poly_add 0.5) == 12.5)
    let piped_dec: d64 = 0.5 |> poly_add 1
    assert (piped_dec == 1.5m)
    assert ((0.5 |> add_fix2 1) == 1.50fx)
    assert ((0.5 |> add_r64 1) == 1.5r)
    assert ((12 + 24) + 36m == 72m)
    assert ((10 / 4) + 0.5m == 3.0m)
    assert ((12 * 2) < 30m)
    let price = 50m
    let xs = [0, 10 + 5, price]
    assert (xs[0] == 0m && xs[1] == 15m && xs[2] == 50m)
    assert ((if true then 10 + 5 else price) == 15m)
    let opt: Maybe<d64> = Maybe.None
    assert ((match opt with | Maybe.None -> 0 | Maybe.Some p -> p) == 0m)
";
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("nl02-spec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, runtime_check).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("test")
        .arg(&main_tz)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Unannotated integer binding stays Integer (`TYP-004` / `TYP-027` preserved).
    rejects("let n = 0\nlet u: unit = n\n0", "E1003");
    rejects("let x = 1.5\nlet u: unit = x\n0", "E1003");
    rejects("let xs = [1.5, true]\n0", "E1003");
    rejects("let big = 1e500\nbig", "E1009");
    rejects(
        "def bad :: own 'a -> 'a = \\x ->\n    let y = 1e500\n    x\n0",
        "E1009",
    );
    rejects(
        "def bad_int :: own 'a -> 'a = \\x ->\n    let y = 3000000000\n    x\n0",
        "E1009",
    );
}

#[test]
fn ga82_unsuffixed_literal_group_typing_order() {
    let poly_id = "def poly_id :: own 'a -> 'a = \\x -> x\n";
    let firsts = "def firsts :: own ['a] -> ['a] = \\xs -> xs\n";
    for (src, expected_ty) in [
        ("1 + 2.5", Type::F64),
        ("1 / 2.0", Type::F64),
        ("2 * 3.5", Type::F64),
        ("1 - 2.5", Type::F64),
        ("-1 + 0.5", Type::F64),
        ("1 + -2.5", Type::F64),
        ("2 ** 0.5", Type::F64),
        ("1 < 2.5", Type::Bool),
        ("1 == 1.0", Type::Bool),
        ("(1 + 2) + 2.5", Type::F64),
        ("2.5 + (1 + 2)", Type::F64),
        ("(10 / 4) + 0.5", Type::F64),
        ("0.5 + 10 / 4", Type::F64),
        ("(1 + 2) < 2.5", Type::Bool),
        ("2.5 > (1 + 2)", Type::Bool),
        ("2.5 + 1 + 2", Type::F64),
        ("0.5 + 10 + 4", Type::F64),
        ("let xs = [1, 2.5]\nxs[0]", Type::F64),
        ("let xs = [1, 2, 2.5, 3]\nxs[0]", Type::F64),
        (
            "let xs = [|1, 2.5|]\nmatch xs with | h :: _ -> h | [||] -> 0.0",
            Type::F64,
        ),
        ("let c = true\nif c then 0 else 0.5", Type::F64),
        (
            "let c = false\nlet d = false\nif c then 0 elif d then 1 else 0.5",
            Type::F64,
        ),
        (
            "let c = false\nlet d = true\nif c then 0 elif d then 0.5 else 1",
            Type::F64,
        ),
        ("let f = \\c -> if c then 0 else 0.5\nf true", Type::F64),
        (
            "let o: Maybe<i32> = None\nmatch o with\n| None -> 0\n| Some _ -> 0.5",
            Type::F64,
        ),
        (
            "let n = 2\nmatch n with\n| 0 -> 0\n| 1 -> 1\n| _ -> 0.5",
            Type::F64,
        ),
        (&format!("{poly_id}poly_id (1 + 2.5)"), Type::F64),
        (&format!("{poly_id}(poly_id [1, 2.5])[0]"), Type::F64),
        (&format!("{firsts}(firsts [1, 2.5])[0]"), Type::F64),
        (
            &format!("{poly_id}poly_id (if true then 0 else 0.5)"),
            Type::F64,
        ),
        (
            &format!(
                "{poly_id}let o: Maybe<i32> = None\npoly_id (match o with | None -> 0 | Some _ -> 0.5)"
            ),
            Type::F64,
        ),
        (
            "def half :: f64 -> f64 = \\x -> x / 2.0\nlet x = 1 + 2.5\nhalf x",
            Type::F64,
        ),
        (
            "let xs = [1, 2.5]\nlet ys: [f32] = xs\nys[1]",
            Type::Binary(32),
        ),
    ] {
        assert_eq!(entry_type(src), expected_ty, "{src}");
        accepts(src);
    }

    // All 30 sequences of integer/decimal literals of length 1..=4 as arrays and `+` chains.
    for len in 1..=4 {
        for mask in 0..(1u32 << len) {
            let has_dec = mask != 0;
            let expected_ty = if has_dec {
                Type::F64
            } else {
                Type::Integer(32, true)
            };
            let elems: Vec<&str> = (0..len)
                .map(|i| if (mask >> i) & 1 == 1 { "2.5" } else { "1" })
                .collect();
            let arr_src = format!("let xs = [{}]\nxs[0]", elems.join(", "));
            assert_eq!(entry_type(&arr_src), expected_ty, "{arr_src}");
            if len >= 2 {
                let add_src = elems.join(" + ");
                assert_eq!(entry_type(&add_src), expected_ty, "{add_src}");
            }
        }
    }

    // Runtime check for Repro 5 via `tsuzuri test`.
    let repro5 = r#"test "integer literal first" =
    let a = 1 + 2.5
    let b = [1, 2.5]
    let c = if false then 0 else 0.5
    let o: Maybe<i32> = None
    let d = match o with
        | Some _ -> 0
        | None -> 0.5
    let e = (1 + 2) + 2.5
    let f = 2.5 + (1 + 2)
    let g = (10 / 4) + 0.5
    assert (a == 3.5)
    assert (b[0] == 1.0 && b[1] == 2.5)
    assert (c == 0.5)
    assert (d == 0.5)
    assert (e == 5.5)
    assert (f == 5.5)
    assert (g == 3.0)
    assert (1 < 2.5)
"#;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("ga82-spec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, repro5).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("test")
        .arg(&main_tz)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Unchanged rejections: bound integers and `%` on float.
    let rem_err = rejects("7 % 2.5", "E1005");
    assert!(rem_err.contains("Rem<f64>"), "{rem_err}");
    rejects("let a = 1\nlet b = a + 2.5\nb", "E1005");
    rejects("let x = 10 / 4\nx + 0.5", "E1005");
    rejects("let n = 0\nlet r: f64 = n\nr", "E1003");
}

#[test]
fn nl02_unsuffixed_integer_inexact_in_float_is_rejected_with_e1009() {
    for (source, hint) in [
        ("let a: f16 = 2049\na", "'2049hf'"),
        ("let a: f32 = 16_777_217\na", "'16777217f'"),
        ("let a: f32 = -16_777_217\na", "'-16777217f'"),
        (
            "def f :: f32 -> f32 = \\x -> x\n16_777_217 |> f",
            "'16777217f'",
        ),
        (
            "def f :: f32 -> f32 = \\x -> x\n(-16_777_217) |> f",
            "'-16777217f'",
        ),
        (
            "const def cf :: unit -> f32 = \\() ->\n    let y = 1.0 + (-16_777_217)\n    y\nconst V: f32 = cf ()\nV",
            "'-16777217f'",
        ),
        (
            "let a: f64 = 9_007_199_254_740_993\na",
            "'9007199254740993lf'",
        ),
        ("let b: d32 = 12_345_678\nb", "'12345678hm'"),
        (
            "let c: d64 = 10_000_000_000_000_001\nc",
            "'10000000000000001m'",
        ),
        (
            "def f :: f32 -> f32 = \\x -> x\nlet y = 1.0 + 16_777_217\nf y",
            "'16777217f'",
        ),
        (
            "def f :: f32 -> f32 = \\x -> x\nlet y = 16_777_217 + 1.0\nf y",
            "'16777217f'",
        ),
        (
            "def f :: f32 -> f32 = \\x -> x\nlet y = 1.0 + (-16_777_217)\nf y",
            "'-16777217f'",
        ),
    ] {
        let err = analyze(source).expect_err(source);
        assert_eq!(err.code, "E1009", "{source}: {}", err.message);
        assert_eq!(err.kind, Some("float_literal_inexact"), "{source}");
        let data = err.into_data();
        assert!(
            data.help.as_deref().unwrap_or("").contains(hint),
            "{source}: {:?}",
            data.help
        );
    }

    // Overflow to infinity still reports out-of-range rather than inexact.
    let overflow = analyze("let big: f16 = 65536\nbig").unwrap_err();
    assert_eq!(overflow.code, "E1009");
    assert_eq!(overflow.kind, Some("float_literal_out_of_range"));

    // Exact integers, explicit float suffixes, and fractional literals remain accepted.
    for source in [
        "let a: f16 = 2048\nlet b: f16 = 2050\na + b",
        "let a: f32 = 16_777_216\nlet b: f32 = 16_777_218\na + b",
        "let a: f32 = 16_777_217f\na",
        "let a: f64 = 9_007_199_254_740_992\nlet b: f64 = 9_007_199_254_740_994\na + b",
        "let a: d32 = 9_999_999\nlet b: d32 = 10_000_000\nlet c: d32 = 12_345_670\na + b + c",
        "let a: d32 = 12_345_678hm\na",
        "let a: d64 = 10_000_000_000_000_000\na",
        "let a: d64 = 10_000_000_000_000_001m\na",
        "def add_d32 :: d32 -> d32 -> d32 = \\a b -> a + b\nlet x = 12345678.0\nadd_d32 x 1.0",
    ] {
        accepts(source);
    }

    // GD58 Part A: 2^128 + 1 is inexact in f64 directly, in a float array, and in a const.
    let p128_p1 = "340282366920938463463374607431768211457";
    for source in [
        format!("let a: f64 = {p128_p1}\na"),
        format!("let xs = [1.5, {p128_p1}]\nlet x: f64 = xs[1]\nx"),
        format!("const K: f64 = {p128_p1}\nK"),
    ] {
        let err = analyze(&source).expect_err(&source);
        assert_eq!(err.code, "E1009", "{source}: {}", err.message);
        assert_eq!(err.kind, Some("float_literal_inexact"), "{source}");
    }
}
