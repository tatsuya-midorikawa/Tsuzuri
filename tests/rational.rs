use tsuzuri::{
    analyze,
    check::Type,
    diagnostic::{Diagnostic, DiagnosticKind},
    llvm,
};

fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    let wasm_ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    assert_eq!(
        wasm_ir,
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap()
    );
    ir
}

fn diagnostic(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn rejects_kind(source: &str, code: &str, kind: DiagnosticKind) {
    let error = diagnostic(source);
    assert_eq!(
        (error.code, error.kind),
        (code, Some(kind.id())),
        "{source}\nmessage: {}",
        error.message
    );
}

fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .find(&format!("@tz.fn.Main.{name}("))
        .unwrap_or_else(|| panic!("{name}\n{ir}"));
    let body = &ir[start..];
    &body[..body.find("\n}").unwrap()]
}

#[test]
fn type_size_invariant_and_literal_range_checks() {
    assert!(std::mem::size_of::<Type>() <= 32);

    accepts(
        "def ok :: bool\nfn ok =\n\
         \x20   let a = 0.1r64 + 0.2r64\n\
         \x20   let b: r64 = 1 / 3\n\
         \x20   let c = 1.25e-3r128\n\
         \x20   let d: r128 = -42\n\
         \x20   let hex: r64 = 0xff\n\
         \x20   a == 0.3r64 && b * 3r64 == 1r64 && c == 1r128 / 800r128 && d < 0 && hex == 255r64",
    );

    // Symmetric bound: -2^63 (`-9223372036854775808`) is outside `[-M_64, M_64]`, while `-9223372036854775807` fits.
    accepts("let min_ok: r64 = -9223372036854775807\nRational.num min_ok");
    for bad in [
        "let x = 9223372036854775808r64\n0",
        "let x: r64 = -9223372036854775808\n0",
        "let x = 1e-25r64\n0",
        "let x = 1e40r128\n0",
    ] {
        rejects_kind(bad, "E1003", DiagnosticKind::RationalLiteralOutOfRange);
    }

    // `r64` and `r128` do not implicitly convert.
    assert_eq!(diagnostic("let x = 1r64 + 1r128\n0").code, "E1003");
    // Private helper is inaccessible to user code.
    assert_eq!(
        diagnostic("let x = Rational.__scalar_op 1r64 2i64 0i32\n0").code,
        "E1022"
    );
    // Raw C/WASM `export def` rejects 16/32-byte rational aggregates (`E1008`).
    assert_eq!(
        diagnostic("export def f :: r64 -> r64\nfn f x = x").code,
        "E1008"
    );
}

#[test]
fn inline_fast_path_canonical_hash_and_unused_baseline_invariance() {
    let ir = accepts(
        "def cmp64 :: r64 -> r64 -> bool\nfn cmp64 a b = a < b\n\
         def neg64 :: r64 -> r64\nfn neg64 a = -a\n\
         def add64 :: r64 -> r64 -> r64\nfn add64 a b = a + b\n\
         def h64 :: ref r64 -> i64u\nfn h64 a = Hash.hash a",
    );
    let cmp_body = function(&ir, "cmp64");
    assert!(cmp_body.contains("mul nsw i128"), "{cmp_body}");
    assert!(!cmp_body.contains("call "), "{cmp_body}");

    let neg_body = function(&ir, "neg64");
    assert!(neg_body.contains("sub i64 0,"), "{neg_body}");
    assert!(!neg_body.contains("call "), "{neg_body}");

    let add_body = function(&ir, "add64");
    assert!(add_body.contains("@tz.rat.op0.b64("), "{add_body}");
    assert!(
        ir.contains("define internal { { i64, i64 }, i1 } @tz.rat.op0.b64("),
        "{ir}"
    );
    assert!(ir.contains("@tsuzuri_rat64_canonical("), "{ir}");

    // PR50: bit-length-sum fast path uses `@llvm.ctlz.i64` / `.i128`, never `@llvm.smul.with.overflow.i128`,
    // and deduplicates `@llvm.ctlz.i64` declarations when user code also declares it.
    let ctlz_ir = accepts(
        "def add64 :: r64 -> r64 -> r64\nfn add64 a b = a + b\n\
         def add128 :: r128 -> r128 -> r128\nfn add128 a b = a + b\n\
         def lz :: i64 -> i64\nfn lz x = Int.leading_zeros x",
    );
    assert!(
        ctlz_ir.contains("call i64 @llvm.ctlz.i64(i64 %abs_na, i1 false)"),
        "{ctlz_ir}"
    );
    assert!(
        ctlz_ir.contains("call i128 @llvm.ctlz.i128(i128 %abs_na, i1 false)"),
        "{ctlz_ir}"
    );
    assert!(
        !ctlz_ir.contains("llvm.smul.with.overflow.i128"),
        "{ctlz_ir}"
    );
    assert!(llvm::duplicate_declarations(&ctlz_ir).is_empty());
    assert_eq!(
        ctlz_ir
            .lines()
            .filter(|line| line.starts_with("declare ") && line.contains("@llvm.ctlz.i64("))
            .count(),
        1,
        "{ctlz_ir}"
    );

    let unused_ir = accepts("def plain :: i64 -> i64\nfn plain x = x + 1");
    assert!(!unused_ir.contains("tsuzuri_rat"), "{unused_ir}");
    assert!(!unused_ir.contains("tz.rat."), "{unused_ir}");
}

#[test]
fn const_eval_static_arrays_anonymous_unions_and_mutual_fixed_casts() {
    let ir = accepts(
        r#"const THIRD: r64 = 1 / 3
const SEVENTH: r64 = 1 / 7
const TOTAL: r64 = (THIRD + SEVENTH) * 21
const IS_TEN: bool = TOTAL == 10
const FIX125: fix64<2> = 1.25
const FROM_FIX: r64 = FIX125 as r64
const TO_FIX: fix64<2> = (1r64 / 8r64) as fix64<2>
const TABLE: [r64] = [1 / 3, 2 / 5, -7 / 8]

const def sum_ratios :: i64 -> r64
fn sum_ratios n =
    let mut acc: r64 = 0
    for k = 1 to n do
        acc += 1 / (k as r64)
    acc

const H4: r64 = sum_ratios 4

def use_table :: ref r64 -> r64
fn use_table r = deref r

export def check_all :: bool
fn check_all =
    let u1: (i64 | r64) = 42
    let u2: (i64 | r64) = 0.25
    let m1 = match u1 with | :? i64 as n -> n == 42 | _ -> false
    let m2 = match u2 with | :? r64 as q -> q == 1r64 / 4r64 | _ -> false
    IS_TEN && FROM_FIX == 5r64 / 4r64 && TO_FIX == 0.12 && H4 == 25r64 / 12r64 && use_table (ref TABLE[0]) == THIRD && m1 && m2
"#,
    );
    let user_ir = ir.split("; Generated from numeric.c").next().unwrap_or(&ir);
    assert!(
        user_ir.contains("{ i64, i64 } { i64 1, i64 3 }, { i64, i64 } { i64 2, i64 5 }, { i64, i64 } { i64 -7, i64 8 }"),
        "{user_ir}"
    );

    // Const division by zero and const overflow report E1026 `const_evaluation_trapped`.
    rejects_kind(
        "const BAD: r64 = 1 / 0\ndef f :: r64 = BAD",
        "E1026",
        DiagnosticKind::ConstEvaluationTrapped,
    );
    rejects_kind(
        "const BIG: r64 = 9223372036854775807\nconst BAD: r64 = BIG + 1\ndef f :: r64 = BAD",
        "E1026",
        DiagnosticKind::ConstEvaluationTrapped,
    );

    // Opt-in `std/Rational.tz` auto-discovery triggers on uppercase `E` and `_`-separated exponents/digits
    // even when no explicit `r64` type annotation or `Rational.*` call is written.
    for (expr, expected) in [
        ("1E2r64 + 2i64", "102r64"),
        ("1e1_0r64 + 2i64", "10000000002r64"),
        ("1_000r64 + 2i64", "1002r64"),
        ("1E1_0r128 + 2i128", "10000000002r128"),
    ] {
        let src = format!("export def f :: bool\nfn f = ({expr}) == {expected}\n");
        let _ = accepts(&src);
    }
}
