//! `d32` / `d64` BID fast path (D17): register-passed `@tsuzuri_bid32_*` / `@tsuzuri_bid64_*` emission,
//! absence of `alloca` operand spills and `tzrt_big` multi-precision definitions when `d128`/`f128`
//! are unused, `const` E1026 specification preservation, and IR invariance when unused.

use tsuzuri::{analyze, llvm};

fn emit_library(source: &str) -> String {
    let module = analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(
        ir,
        llvm::emit(&module, llvm::Entry::Library).unwrap(),
        "IR must be deterministic"
    );
    ir
}

fn function_body<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let marker = format!("@{symbol}(");
    let pos = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("missing @{symbol} in IR:\n{ir}"));
    let start = ir[..pos].rfind("define ").unwrap();
    let end = start + ir[start..].find("\n}\n").unwrap() + 3;
    &ir[start..end]
}

#[test]
fn d32_and_d64_arithmetic_and_comparisons_are_register_passed_without_spills_or_tzrt_big() {
    let ir = emit_library(
        r#"
def arith64 :: d64 -> d64 -> d64 = \a b -> (a + b) * (a - b) / b
def cmp64 :: d64 -> d64 -> bool = \a b -> a <= b && a != 0.0d64
def arith32 :: d32 -> d32 -> d32 = \a b -> (a + b) * (a - b) / b
def cmp32 :: d32 -> d32 -> bool = \a b -> a < b || a == b
export def run :: i64 -> i64 = \n ->
    let d64_ok = cmp64 (arith64 (n as d64) 2.5d64) 100.0d64
    let d32_ok = cmp32 (arith32 (n as d32) 2.5d32) 100.0d32
    if d64_ok && d32_ok then 1i64 else 0i64
"#,
    );
    for (fn_name, expected_calls) in [
        (
            "tz.fn.Main.arith64",
            &[
                "call i64 @tz.bid64.add(i64",
                "call i64 @tz.bid64.sub(i64",
                "call i64 @tsuzuri_bid64_mul(i64",
                "call i64 @tsuzuri_bid64_div(i64",
            ][..],
        ),
        ("tz.fn.Main.cmp64", &["call i32 @tz.bid64.cmp(i64"][..]),
        (
            "tz.fn.Main.arith32",
            &[
                "call i32 @tsuzuri_bid32_add(i32",
                "call i32 @tsuzuri_bid32_sub(i32",
                "call i32 @tsuzuri_bid32_mul(i32",
                "call i32 @tsuzuri_bid32_div(i32",
            ][..],
        ),
        ("tz.fn.Main.cmp32", &["call i32 @tsuzuri_bid32_cmp(i32"][..]),
    ] {
        let body = function_body(&ir, fn_name);
        // The two parameters are values too (PB16), so the body has no slot at all.
        assert_eq!(
            body.matches(" = alloca ").count(),
            0,
            "expected no operand/result spill and no parameter slot in {fn_name}:\n{body}"
        );
        assert!(!body.contains("@tsuzuri_soft_"), "{body}");
        for call in expected_calls {
            assert!(
                body.contains(call),
                "missing `{call}` in {fn_name}:\n{body}"
            );
        }
    }
    let user_ir = ir.split("; Generated from numeric.c").next().unwrap();
    assert!(!user_ir.contains("@tsuzuri_soft_"));
}

#[test]
fn d32_and_d64_math_hash_casts_and_display_parse_use_bid_fast_paths() {
    let ir = emit_library(
        r#"
def math_ops :: d64 -> d64 -> d64 -> d64 = \a b c ->
    let x = Math.fma a b c
    let y = Math.clamp (Math.sqrt (Math.abs x)) (Math.floor a) (Math.round_even b)
    Math.min y (Math.max a c)

def hash_and_text :: d64 -> i64u = \x ->
    let s = $"{x} {x:.2f} {str x}"
    let parsed: Maybe<d64> = Parse.parse (ref s)
    let v = Maybe.or 0.0d64 parsed
    Hash.hash (ref v)

def casts :: i64 -> f64 -> d32 = \n f ->
    let a = (n as d64) + (f as d64)
    let _back_i = a as i64
    let _back_f = a as f64
    a as d32

export def run_all :: i64 -> f64 -> i64 = \n f ->
    let d = (casts n f) as d64
    (hash_and_text (math_ops d 1.5d64 2.25d64)) as i64
"#,
    );
    for expected in [
        "@tsuzuri_bid64_fma(",
        "@tsuzuri_bid64_unary(",
        "@tsuzuri_bid64_minmax(",
        "@tsuzuri_bid64_hash_canonical(",
        "@tsuzuri_bid64_format(",
        "@tsuzuri_bid64_format_spec(",
        "@tsuzuri_bid64_parse(",
        "@tsuzuri_bid64_from_i64(",
        "@tsuzuri_bid64_from_f64(",
        "@tsuzuri_bid64_to_i64(",
        "@tsuzuri_bid64_to_f64(",
        "@tsuzuri_bid64_to_bid32(",
        "@tsuzuri_bid32_to_bid64(",
    ] {
        assert!(ir.contains(expected), "expected `{expected}` in IR");
    }
    for fn_name in [
        "tz.fn.Main.math_ops",
        "tz.fn.Main.hash_and_text",
        "tz.fn.Main.casts",
    ] {
        let body = function_body(&ir, fn_name);
        assert!(
            !body.contains("@tsuzuri_soft_"),
            "{fn_name} still calls tz_soft:\n{body}"
        );
    }
}

#[test]
fn d128_keeps_tz_soft_and_non_decimal_programs_link_neither() {
    let d128_ir = emit_library(
        "def wide :: d128 -> d128 -> d128 = \\a b -> a + b\nexport def run_wide :: i64 -> i64 = \\n -> (wide (n as d128) 1.5d128) as i64\n",
    );
    let wide_body = function_body(&d128_ir, "tz.fn.Main.wide");
    assert!(
        wide_body.contains("call void @tsuzuri_soft_op("),
        "{wide_body}"
    );
    assert!(!wide_body.contains("@tsuzuri_bid"), "{wide_body}");

    let int_ir = emit_library("export def add_int :: i64 -> i64 -> i64 = \\a b -> a + b\n");
    assert!(!int_ir.contains("tsuzuri_soft_"));
    assert!(!int_ir.contains("tsuzuri_bid"));

    // Const specification check: literal & unary negate pass; binary arithmetic stays E1026.
    let const_ok = emit_library(
        "const def pass_d64 :: d64 -> d64 = \\x -> -x\nconst NEG: d64 = pass_d64 1.25d64\ndef read_neg :: unit -> d64 = \\() -> NEG\nexport def get_neg :: i64 = (read_neg ()) as i64\n",
    );
    assert!(!const_ok.is_empty());
    let err = analyze("const BAD: d64 = 1.0d64 + 2.0d64\n0\n")
        .expect_err("decimal const binary arithmetic must stay E1026");
    assert_eq!(err.code, "E1026");
}
