use tsuzuri::{analyze, llvm};

fn function_ir(source: &str, name: &str) -> String {
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let first = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(first, llvm::emit(&module, llvm::Entry::Library).unwrap());
    first
        .split_once(&format!("@tz.fn.Main.{name}("))
        .unwrap()
        .1
        .split("\n}")
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn emits_integer_argument_arithmetic_after_operand_evaluation() {
    for update in ["n - 1", "Sub.sub n 1", "{ n - 1 }", "subtract n 1"] {
        let source = format!(
            "def step :: i64 -> i64\nfn step x = x ^ (Bits.ushr x 13)
             def subtract :: i64 -> i64 -> i64\nfn subtract x y = {{ x - y }}
             def rec f :: i64 -> i64 -> i64
             fn rec f n state = match n with | 0 -> state | n -> f ({update}) (step state)"
        );
        let body = function_ir(&source, "f");
        assert!(!body.contains("call fastcc i64 @tz.fn.Main.f("));
        assert!(
            body.find("call fastcc i64 @tz.fn.Main.step(").unwrap() < body.find("sub i64").unwrap(),
            "{update}\n{body}"
        );
        assert!(
            !body.contains("call fastcc i64 @tz.fn.Main.subtract("),
            "{update}"
        );
        assert!(!body.contains("add nsw") && !body.contains("sub nsw"));
        assert!(!body.contains("nuw") && !body.contains("llvm.assume"));
        assert!(body.split("loop:").nth(1).unwrap().find("alloca").is_none());
    }
}

/// PB16: the parameters have no slot, so an argument that is another parameter is that parameter's
/// phi. The phis of a block read their values on the edge together: an exchange needs no copy.
#[test]
fn exchanged_arguments_are_phis_that_read_each_other() {
    let source = "
        def rec f :: i64 -> i64 -> i64 -> i64
        fn rec f n a b = if n == 0 then a * 1000 + b else f (n - 1) b a
    ";
    let body = function_ir(source, "f");
    assert!(!body.contains("alloca") && !body.contains("call fastcc i64 @tz.fn.Main.f("));
    let next = body
        .lines()
        .find(|line| line.contains("sub i64 %p0, 1"))
        .and_then(|line| line.split_once(" = "))
        .map(|(name, _)| name.trim())
        .unwrap_or_else(|| panic!("{body}"));
    let phis: Vec<_> = body
        .lines()
        .filter(|line| line.contains(" = phi "))
        .map(str::trim)
        .collect();
    assert_eq!(phis.len(), 3, "{body}");
    assert!(phis[0].starts_with(&format!("%p0 = phi i64 [ %arg0, %entry ], [ {next}, %")));
    assert!(phis[1].starts_with("%p1 = phi i64 [ %arg1, %entry ], [ %p2, %"));
    assert!(phis[2].starts_with("%p2 = phi i64 [ %arg2, %entry ], [ %p1, %"));
}

#[test]
fn snapshots_both_operands_before_later_argument_effects() {
    let source = "
        def mark :: &mut i64 -> i64 -> i64
        fn mark p digit = { *p = *p * 10 + digit; *p }
        def last :: &mut i64 -> i64
        fn last p = { *p = *p * 10 + 3; *p }
        def rec f :: i64 -> i64 -> i64 -> i64
        fn rec f n mut state observed =
            if n == 0 then state + observed else
            f (n - 1) (mark (&mut state) 1 + mark (&mut state) 2) (last (&mut state))
    ";
    let body = function_ir(source, "f");
    let marks: Vec<_> = body
        .match_indices("call fastcc i64 @tz.fn.Main.mark(")
        .collect();
    let last = body.find("call fastcc i64 @tz.fn.Main.last(").unwrap();
    assert_eq!(marks.len(), 2);
    assert!(marks[0].0 < marks[1].0 && marks[1].0 < last);
    assert!(last < body.find("sub i64").unwrap());
    assert!(last < body.rfind("add i64").unwrap());
}

#[test]
fn preserves_trapping_operations_and_nontrivial_helpers() {
    for (helper, operator, call) in [
        ("", "n / 2", "sdiv i64"),
        ("", "n % 2", "srem i64"),
        (
            "def checked :: i64 -> i64 -> i64\nfn checked x y = { assert (x > 0); x - y }",
            "checked n 1",
            "call fastcc i64 @tz.fn.Main.checked(",
        ),
    ] {
        let source = format!(
            "{helper}
             def step :: i64 -> i64\nfn step x = x ^ (Bits.ushr x 13)
             def rec f :: i64 -> i64 -> i64
             fn rec f n state = if n == 0 then state else f ({operator}) (step state)"
        );
        let body = function_ir(&source, "f");
        assert!(
            body.find(call).unwrap() < body.find("call fastcc i64 @tz.fn.Main.step(").unwrap(),
            "{body}"
        );
    }
}

#[test]
fn preserves_floating_arithmetic_order_and_ordinary_call_fallbacks() {
    let body = function_ir(
        "def step :: i64 -> i64\nfn step n = n - 1
         def rec f :: f64 -> i64 -> f64
         fn rec f state n = if n == 0 then state else f (state + 0.5) (step n)",
        "f",
    );
    assert!(
        body.find("fadd double").unwrap() < body.find("call fastcc i64 @tz.fn.Main.step(").unwrap()
    );
    let local_borrow = function_ir(
        "def rec f :: &i64 -> i64 -> i64
         fn rec f value n = if n == 0 then *value else { let next = n; f (&next) (n - 1) }",
        "f",
    );
    assert!(local_borrow.contains("call fastcc i64 @tz.fn.Main.f("));
    let exclusive_borrow = function_ir(
        "def rec f :: &mut i64 -> i64 -> i64
         fn rec f value n = if n == 0 then *value else f value (n - 1)",
        "f",
    );
    // PR69 Phase 5 (D8): unchanged `ref mut T` (where `T` carries no loans) now loops.
    assert!(exclusive_borrow.contains("br label %loop"));
    assert!(!exclusive_borrow.contains("call fastcc i64 @tz.fn.Main.f("));
    let ordinary = function_ir(
        "def step :: i64 -> i64\nfn step n = n ^ 13
         def rec f :: i64 -> i64 -> i64
         fn rec f n state = if n == 0 then state else f (n - 1) (step state) + 1",
        "f",
    );
    assert!(ordinary.contains("call fastcc i64 @tz.fn.Main.f("));
    assert!(
        ordinary.find("sub i64").unwrap()
            < ordinary.find("call fastcc i64 @tz.fn.Main.step(").unwrap()
    );
}

#[test]
fn keeps_owned_temporaries_in_entry_and_drops_on_back_edges() {
    let module = analyze(include_str!("fixtures/control/Recursion.tz")).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for name in ["owned", "temporaries"] {
            let body = ir
                .split_once(&format!("@tz.fn.Main.{name}("))
                .unwrap()
                .1
                .split("\n}")
                .next()
                .unwrap();
            assert!(body.contains("call void @tz.free") || body.contains("@tz.fn.Main.length"));
            assert!(!body.split("loop:").nth(1).unwrap().contains("alloca"));
            assert!(!body.contains(&format!("call fastcc i64 @tz.fn.Main.{name}(")));
        }
    }
}

#[test]
fn wasm_keeps_stack_machine_argument_scheduling() {
    let module = analyze(
        "def step :: i64 -> i64\nfn step x = x ^ (Bits.ushr x 13)
             def rec f :: i64 -> i64 -> i64
             fn rec f n state = if n == 0 then state else f (n - 1) (step state)",
    )
    .unwrap();
    let ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    let body = ir
        .split_once("@tz.fn.Main.f(")
        .unwrap()
        .1
        .split("\n}")
        .next()
        .unwrap();
    assert!(!body.contains("call fastcc i64 @tz.fn.Main.f("));
    assert!(
        body.find("sub i64").unwrap() < body.find("call fastcc i64 @tz.fn.Main.step(").unwrap()
    );
}

// PM09: calls that the language guarantees to be tail calls are `musttail` calls.

const EVEN_ODD: &str = "def rec even :: i64 -> bool
    def and odd :: i64 -> bool
    fn rec even n = if n == 0 then true else odd (n - 1)
    and odd n = if n == 0 then false else even (n - 1)";

const CYCLE: &str = "def rec a :: i64 -> i64 -> i64
    def and b :: i64 -> i64 -> i64
    def and c :: i64 -> i64 -> i64
    fn rec a n acc = if n == 0 then acc else b (n - 1) (acc + 1)
    and b n acc = if n == 0 then acc else c (n - 1) (acc + 2)
    and c n acc = if n == 0 then acc else a (n - 1) (acc + 3)";

/// Each `musttail call` of `body` with the line after it.
fn musttail_lines(body: &str) -> Vec<(String, String)> {
    let lines: Vec<_> = body.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("musttail call"))
        .map(|(index, line)| ((*line).to_owned(), lines[index + 1].to_owned()))
        .collect()
}

/// The value that a line defines: `  %v5 = ...` is `%v5`.
fn defined(line: &str) -> &str {
    line.trim().split_once(" = ").unwrap().0
}

fn native(source: &str) -> String {
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let first = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(first, llvm::emit(&module, llvm::Entry::Library).unwrap());
    first
}

/// What follows the header of the definition of `@tz.fn.Main.<name>` in `ir`, up to its closing brace:
/// the first mention of the name may be a call in a function of the same group.
fn definition(ir: &str, name: &str) -> String {
    let header = format!("@tz.fn.Main.{name}(");
    let start = ir
        .match_indices("define ")
        .map(|(at, _)| at)
        .find(|at| {
            let line = ir[*at..].lines().next().unwrap();
            line.contains(&header)
        })
        .unwrap_or_else(|| panic!("no definition of {name}\n{ir}"));
    let rest = &ir[start..];
    let body = rest.split_once(&header).unwrap().1;
    body.split("\n}").next().unwrap().to_owned()
}

#[test]
fn marks_mutual_tail_calls_musttail() {
    for (source, calls) in [
        (
            EVEN_ODD,
            vec![
                ("even", "i1 @tz.fn.Main.odd(i64"),
                ("odd", "i1 @tz.fn.Main.even(i64"),
            ],
        ),
        (
            CYCLE,
            vec![
                ("a", "i64 @tz.fn.Main.b(i64"),
                ("b", "i64 @tz.fn.Main.c(i64"),
                ("c", "i64 @tz.fn.Main.a(i64"),
            ],
        ),
    ] {
        for (name, call) in calls {
            let body = definition(&native(source), name);
            let found = musttail_lines(&body);
            assert_eq!(found.len(), 1, "{body}");
            let (line, next) = &found[0];
            assert!(
                line.contains(&format!("musttail call fastcc {call}")),
                "{body}"
            );
            // The next line returns the value of the call, and nothing else comes between.
            assert_eq!(
                next.trim(),
                format!(
                    "ret {} {}",
                    if name == "even" || name == "odd" {
                        "i1"
                    } else {
                        "i64"
                    },
                    defined(line)
                ),
                "{body}"
            );
        }
    }
    // WebAssembly has no tail calls unless the build asks for them: the same program has none.
    for source in [EVEN_ODD, CYCLE] {
        let module = analyze(source).unwrap();
        let ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
        assert!(!ir.contains("musttail"), "{ir}");
        assert!(ir.contains("call fastcc i"), "{ir}");
    }
}

#[test]
fn drops_owned_locals_before_guaranteed_tail_calls() {
    // The strings are heap strings: a function of a recursion keeps no buffer in its frame.
    let source = "def rec ping :: i64 -> i64
        def and pong :: i64 -> i64
        fn rec ping n = {
            let s = (if n > 0 then \"ab\" else \"abc\") + \"x\";
            if n == 0 then s.length else pong (n - 1)
        }
        and pong n = {
            let s = (if n > 0 then \"cd\" else \"cde\") + \"y\";
            if n == 0 then s.length else ping (n - 1)
        }";
    for name in ["ping", "pong"] {
        let body = definition(&native(source), name);
        let lines: Vec<_> = body.lines().collect();
        let call = lines
            .iter()
            .position(|line| line.contains("musttail call"))
            .unwrap();
        // The string that the function owns is freed before the call, and the `ret` follows it.
        let freed = lines[..call]
            .iter()
            .rposition(|line| line.contains("call void @tz.free("))
            .unwrap();
        let argument = lines[..freed]
            .iter()
            .rposition(|line| line.contains("sub i64"))
            .unwrap();
        assert!(argument < freed && freed < call, "{body}");
        assert!(lines[call + 1].trim().starts_with("ret i64 "), "{body}");
        // The call is the only call after the drops: the order is arguments, drops, call, ret.
        assert!(
            lines[freed + 1..call]
                .iter()
                .all(|line| !line.contains("call ")),
            "{body}"
        );
        // The other way out frees the string before it returns, as an ordinary function does.
        assert!(
            lines
                .iter()
                .any(|line| line.contains("ret i64 ") && !line.contains("musttail")),
            "{body}"
        );
    }
}

#[test]
fn keeps_ordinary_calls_outside_the_guarantee() {
    for (what, source, names) in [
        (
            "a function of another group",
            format!("{EVEN_ODD}\ndef asks :: i64 -> bool\nfn asks n = even n"),
            vec!["asks"],
        ),
        (
            "a result that is not a scalar",
            "def rec f :: i64 -> string
             def and g :: i64 -> string
             fn rec f n = if n == 0 then \"x\" else g (n - 1)
             and g n = if n == 0 then \"y\" else f (n - 1)"
                .to_owned(),
            vec!["f", "g"],
        ),
        (
            "a parameter that holds a borrow",
            "def rec f :: &i64 -> i64 -> i64
             def and g :: &i64 -> i64 -> i64
             fn rec f value n = if n == 0 then *value else g value (n - 1)
             and g value n = if n == 0 then *value else f value (n - 1)"
                .to_owned(),
            vec!["f", "g"],
        ),
        (
            "different parameter types",
            "def rec f :: i64 -> bool
             def and g :: i32 -> bool
             fn rec f n = if n == 0 then true else g (n as i32)
             and g m = if m == 0 then false else f (m as i64)"
                .to_owned(),
            vec!["f", "g"],
        ),
        (
            "a call through a function value",
            "def rec f :: i64 -> i64
             fn rec f n = { let next = \\i -> f (i - 1); if n == 0 then 0 else next n }"
                .to_owned(),
            vec!["f"],
        ),
        (
            "a call that is not the last thing",
            "def rec f :: i64 -> i64
             def and g :: i64 -> i64
             fn rec f n = if n == 0 then 0 else g (n - 1) + 1
             and g n = if n == 0 then 0 else f (n - 1) + 1"
                .to_owned(),
            vec!["f", "g"],
        ),
        (
            "a different number of parameters",
            "def rec f :: i64 -> bool
             def and g :: i64 -> i64 -> bool
             fn rec f n = if n == 0 then true else g (n - 1) 1
             and g n m = if n == 0 then false else f (n - m)"
                .to_owned(),
            vec!["f", "g"],
        ),
    ] {
        let source = analyze(&source).unwrap_or_else(|error| panic!("{what}\n{error:?}"));
        let ir = llvm::emit(&source, llvm::Entry::Library).unwrap();
        for name in names {
            let body = definition(&ir, name);
            assert!(!body.contains("musttail"), "{what}\n{body}");
        }
    }
    // A tail call of the function itself is a jump back to its loop, and a call through a name of a
    // function of the group is a `musttail` call.
    let body = function_ir(
        "def rec f :: i64 -> i64 -> i64
         fn rec f n acc = if n == 0 then acc else f (n - 1) (acc + 1)",
        "f",
    );
    assert!(
        !body.contains("musttail") && body.contains("br label %loop"),
        "{body}"
    );
}

/// The mutual recursion `f`, `g` that returns `ty` from the two bases, with an owned heap string in each function that its base
/// case reads.
fn recursion_returning(ty: &str, prelude: &str, bases: [&str; 2]) -> String {
    format!(
        "{prelude}
         def rec f :: i64 -> {ty}
         def and g :: i64 -> {ty}
         fn rec f n = {{
             let s = (if n > 0 then \"ab\" else \"abc\") + \"x\";
             if s.length == 0 then {second} else if n == 0 then {first} else g (n - 1)
         }}
         and g n = {{
             let s = (if n > 0 then \"cd\" else \"cde\") + \"y\";
             if s.length == 0 then {first} else if n == 0 then {second} else f (n - 1)
         }}",
        first = bases[0],
        second = bases[1],
    )
}

#[test]
fn guarantees_the_results_that_the_language_type_names_and_no_other() {
    // The type of the result decides: a flag, a character, `unit`, or a number of at most 64 bits. The calls of
    // these are `musttail` calls, and the strings that the functions own are freed before them.
    for (ty, prelude, bases) in [
        ("bool", "", ["true", "false"]),
        ("unit", "", ["()", "()"]),
        ("char", "", ["'a'", "'b'"]),
        ("utf8char", "", ["u8'a'", "u8'b'"]),
        ("i8", "", ["1i8", "2i8"]),
        ("i8u", "", ["(1 as i8u)", "(2 as i8u)"]),
        ("i16", "", ["1i16", "2i16"]),
        ("i16u", "", ["(1 as i16u)", "(2 as i16u)"]),
        ("i32", "", ["1i32", "2i32"]),
        ("i32u", "", ["(1 as i32u)", "(2 as i32u)"]),
        ("i64", "", ["1", "2"]),
        ("i64u", "", ["(1 as i64u)", "(2 as i64u)"]),
        ("f16", "", ["1.0f16", "2.0f16"]),
        ("f32", "", ["1.0f32", "2.0f32"]),
        ("f64", "", ["1.0", "2.0"]),
        ("d32", "", ["1.5d32", "2.5d32"]),
        ("d64", "", ["1.5d64", "2.5d64"]),
    ] {
        let ir = native(&recursion_returning(ty, prelude, bases));
        for (name, other) in [("f", "g"), ("g", "f")] {
            let body = definition(&ir, name);
            let found = musttail_lines(&body);
            assert_eq!(found.len(), 1, "{ty}\n{body}");
            let (line, next) = &found[0];
            assert!(
                line.contains(&format!("@tz.fn.Main.{other}(i64")),
                "{ty}\n{body}"
            );
            assert_eq!(
                next.trim()
                    .strip_prefix("ret ")
                    .map(|rest| rest.split_once(' ').unwrap().1),
                Some(defined(line)),
                "{ty}\n{body}"
            );
            let lines: Vec<_> = body.lines().collect();
            let call = lines
                .iter()
                .position(|line| line.contains("musttail call"))
                .unwrap();
            // The string is freed before the call (with at most the 1-bit SSO inline-skip join
            // block from PM16 between `@tz.free` and `musttail call`), and never after it.
            let freed = lines[..call]
                .iter()
                .rposition(|line| line.contains("call void @tz.free("))
                .unwrap_or_else(|| panic!("{ty}: no free before the call\n{body}"));
            let labels_between = lines[freed..call]
                .iter()
                .filter(|line| line.ends_with(':'))
                .count();
            assert!(labels_between <= 1, "{ty}\n{body}");
            assert!(
                !lines[call..]
                    .iter()
                    .any(|line| line.contains("call void @tz.free(")),
                "{ty}\n{body}"
            );
        }
    }
    // The type of any other result is not guaranteed, whatever its representation: a union is not, be it a tag, a
    // payload, a niche or a pointer (a recursive union), and neither is a shared pointer or a number of more than
    // 64 bits. The calls are ordinary calls: the string that the function owns is freed after the call returns.
    for (ty, prelude, bases) in [
        ("i128", "", ["1i128", "2i128"]),
        ("f128", "", ["1.0f128", "2.0f128"]),
        ("d128", "", ["1.5d128", "2.5d128"]),
        ("string", "", ["\"x\"", "\"y\""]),
        ("utf8string", "", ["u8\"x\"", "u8\"y\""]),
        ("[i64]", "", ["[1, 2]", "[3, 4]"]),
        ("[|i64|]", "", ["[|1, 2|]", "[|3, 4|]"]),
        ("i64 * i64", "", ["(1, 2)", "(3, 4)"]),
        ("i32x4", "", ["Simd.splat 1i32", "Simd.splat 2i32"]),
        ("P", "record P { a: i64 }", ["P { a: 1 }", "P { a: 2 }"]),
        ("Color", "union Color = Red | Green", ["Red", "Green"]),
        (
            "Pick",
            "union Pick = Left of i64 | Right of i64 | Neither",
            ["Left 1", "Neither"],
        ),
        (
            "Maybe<i64>",
            "union Maybe<'a> = None | Some of 'a",
            ["Some 1", "None"],
        ),
        (
            "Maybe<string>",
            "union Maybe<'a> = None | Some of 'a",
            ["Some \"x\"", "None"],
        ),
        (
            "Nat",
            "union Nat = Zero | Succ of Nat",
            ["Zero", "Succ Zero"],
        ),
        ("Arc<i64>", "", ["Arc.new 1", "Arc.new 2"]),
        (
            "Maybe<Arc<i64>>",
            "union Maybe<'a> = None | Some of 'a",
            ["Some (Arc.new 1)", "None"],
        ),
    ] {
        let ir = native(&recursion_returning(ty, prelude, bases));
        for (name, other) in [("f", "g"), ("g", "f")] {
            let body = definition(&ir, name);
            assert!(!body.contains("musttail"), "{ty}\n{body}");
            let lines: Vec<_> = body.lines().collect();
            let call = lines
                .iter()
                .position(|line| {
                    line.contains("= call ") && line.contains(&format!("@tz.fn.Main.{other}("))
                })
                .unwrap_or_else(|| panic!("{ty}: no call of {other}\n{body}"));
            let ret = call
                + lines[call..]
                    .iter()
                    .position(|line| line.trim().starts_with("ret "))
                    .unwrap();
            assert!(
                lines[call..ret]
                    .iter()
                    .any(|line| line.contains("call void @tz.free(")),
                "{ty}\n{body}"
            );
        }
    }
}

#[test]
fn self_tail_calls_stay_loops() {
    // `f` calls itself and `g`: the call of itself is a jump to its loop, as it was, and the call of `g` is
    // a `musttail` call.
    let ir = native(
        "def rec f :: i64 -> i64 -> i64
         def and g :: i64 -> i64 -> i64
         fn rec f n acc = if n == 0 then acc else if n % 2 == 0 then f (n - 1) (acc + 1) else g (n - 1) (acc + 2)
         and g n acc = if n == 0 then acc else f (n - 1) (acc + 3)",
    );
    let body = definition(&ir, "f");
    let found = musttail_lines(&body);
    assert_eq!(found.len(), 1, "{body}");
    assert!(found[0].0.contains("@tz.fn.Main.g("), "{body}");
    assert!(!body.contains("@tz.fn.Main.f("), "{body}");
    assert!(body.contains("br label %loop"), "{body}");
    let body = definition(&ir, "g");
    assert!(
        musttail_lines(&body)[0].0.contains("@tz.fn.Main.f("),
        "{body}"
    );
}

#[test]
fn pipes_into_a_function_of_the_group_are_tail_calls() {
    let ir = native(
        "def rec even :: i64 -> bool
         def and odd :: i64 -> bool
         fn rec even n = if n == 0 then true else (n - 1) |> odd
         and odd n = if n == 0 then false else (n - 1) |> even",
    );
    for name in ["even", "odd"] {
        let body = definition(&ir, name);
        assert_eq!(musttail_lines(&body).len(), 1, "{body}");
    }
}

#[test]
fn native_trap_context_and_debug_builds_keep_the_prototypes_equal() {
    let module = analyze(EVEN_ODD).unwrap();
    let sources = [tsuzuri::trap::TrapSource {
        path: "Main.tz",
        text: EVEN_ODD,
    }];
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    // Trap information gives each function an `i32` context as its last parameter and each call an
    // `i32` argument: the prototypes still match, and the line after the call is still the `ret`.
    let traced = llvm::emit_with_trap_info(&module, options, &sources).unwrap();
    for (name, other) in [("even", "odd"), ("odd", "even")] {
        let body = definition(&traced.ir, name);
        assert!(
            body.starts_with("i64 noundef %arg0, i32 %tz.context)"),
            "{body}"
        );
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{body}");
        assert!(
            found[0].0.contains(&format!(
                "musttail call fastcc i1 @tz.fn.Main.{other}(i64 %v"
            )),
            "{body}"
        );
        assert!(
            found[0].0.contains(", i32 ") && found[0].0.trim_end().ends_with(')'),
            "{body}"
        );
        assert!(found[0].1.trim().starts_with("ret i1 "), "{body}");
        assert!(!found[0].0.contains("!tz.site"), "{body}");
    }
    // Line tables put a location on the call and on the `ret`; nothing else comes between them.
    let debugged = llvm::emit_with_debug_info(&module, options, &sources, false, false).unwrap();
    let body = definition(&debugged.ir, "even");
    let found = musttail_lines(&body);
    assert_eq!(found.len(), 1, "{body}");
    assert!(
        found[0].0.contains("!dbg") && found[0].1.contains("ret i1") && found[0].1.contains("!dbg")
    );
}

#[test]
fn loops_unchanged_shared_borrow_parameters_and_preserves_sound_fallbacks() {
    for (label, source) in [
        (
            "scalar shared borrow direct",
            "def rec f :: ref i64 -> own i64 -> i64\nfn rec f value n = if n == 0 then deref value else f value (n - 1)",
        ),
        (
            "scalar shared borrow explicit reborrow",
            "def rec f :: ref i64 -> own i64 -> i64\nfn rec f value n = if n == 0 then deref value else f (ref value) (n - 1)",
        ),
        (
            "slice shared borrow with Routine.scope in same module",
            "def rec f :: ref [i64] -> own i64 -> own i64 -> i64\nfn rec f values index total = if index >= values.length then total else f values (index + 1) (total + values[index])\ndef par :: own i64 -> [i64]\nfn par seed = Routine.scope (ref seed) 2 (\\s i -> deref s + i)",
        ),
        (
            "string shared borrow",
            "def rec f :: ref string -> own i64 -> own i64 -> i64\nfn rec f text index total = if index >= text.length then total else f text (index + 1) (total + text[index] as i64)",
        ),
        (
            "frozen nested shared borrow record",
            "record Pair<'a> { left: ref ['a], right: ref string }\ndef rec f :: ref Pair<i64> -> own i64 -> i64\nfn rec f pair n = if n == 0 then pair.left.length + pair.right.length else f pair (n - 1)",
        ),
        (
            "single-parameter pipe shared borrow",
            "def rec f :: ref [i64] -> i64\nfn rec f values = if values.length >= 0 then values.length else values |> f",
        ),
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{label}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let body = definition(&ir, "f");
            let loop_body = body.split_once("\nloop:\n").unwrap().1;
            assert!(
                !body.contains("call fastcc i64 @tz.fn.Main.f("),
                "{label} wasm={wasm}\n{body}"
            );
            assert!(
                !loop_body.contains("@tz.preempt.poll"),
                "{label} wasm={wasm}\n{body}"
            );
            assert!(
                body.matches("br label %loop").count() >= 2,
                "{label} wasm={wasm}\n{body}"
            );
        }
    }

    // With `Routine.scope` in the same module (`spawn = true`), the loop body of a recursive
    // `ref [i64]` sum has no preemption poll and vectorizes at `-O3`.
    let vec_module = analyze(
        "def rec sum :: ref [i64] -> own i64 -> own i64 -> i64
         fn rec sum values index total =
             if index >= values.length then total
             else sum values (index + 1) (total + values[index])
         export def array_sum :: own i64 -> own i64 -> i64
         fn array_sum count seed =
             assert (count >= 0 && count <= 100000000)
             let values = new [i64](count, \\i -> (i ^ seed) * 6364136223846793005 + 1442695040888963407)
             sum (ref values) 0 0
         export def par :: own i64 -> i64
         fn par seed =
             let parts = Routine.scope (ref seed) 2 (\\s i -> deref s + i)
             parts[0] + parts[1]",
    )
    .unwrap();
    let vec_ir = llvm::emit(&vec_module, llvm::Entry::Library).unwrap();
    let opt = std::process::Command::new(
        std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".into()),
    )
    .args([
        "-O3",
        "-S",
        "-emit-llvm",
        "-Wno-override-module",
        "-x",
        "ir",
        "-",
        "-o",
        "-",
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .and_then(|mut child| {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(vec_ir.as_bytes())?;
        child.wait_with_output()
    })
    .unwrap();
    assert!(
        opt.status.success(),
        "{}",
        String::from_utf8_lossy(&opt.stderr)
    );
    let opt_ir = String::from_utf8(opt.stdout).unwrap();
    let tz_array_sum = opt_ir
        .split_once("define i64 @tz_array_sum(")
        .unwrap()
        .1
        .split("\n}")
        .next()
        .unwrap();
    assert!(
        tz_array_sum.contains("@llvm.vector.reduce.add."),
        "{tz_array_sum}"
    );

    for (label, source) in [
        (
            "rebindable shared-reference parameter",
            "def rec f :: ref [i64] -> ref [i64] -> own i64 -> i64\nfn rec f mut values other n = if n == 0 then values.length else { values = other; f values other (n - 1) }",
        ),
        (
            "local-frame borrow passed as argument",
            "def rec f :: ref [i64] -> own i64 -> i64\nfn rec f values n = if n == 0 then values.length else { let local = [n]; f (ref local) (n - 1) }",
        ),
        (
            "shared borrow of mutex carrying closures",
            "def rec f :: ref Mutex<[unit -> i64]> -> own i64 -> i64\nfn rec f cell n = if n == 0 then Mutex.with_lock cell (\\slot -> slot[0] ()) else f cell (n - 1)",
        ),
    ] {
        let body = function_ir(source, "f");
        assert!(
            body.contains("call fastcc i64 @tz.fn.Main.f("),
            "{label}\n{body}"
        );
        assert_eq!(body.matches("br label %loop").count(), 0, "{label}\n{body}");
    }

    // PR69 Phase 4 (D1) & Phase 5 (D8): resliced shared views, unchanged `ref mut T`, and shared
    // borrows of function-value carriers loop instead of calling themselves.
    for (label, source) in [
        (
            "subslice argument",
            "def rec f :: ref [i64] -> own i64 -> i64\nfn rec f values acc = if values.length == 0 then acc else f (ref values[1..<values.length]) (acc + values[0])",
        ),
        (
            "exclusive reference parameter",
            "def rec f :: ref mut i64 -> own i64 -> i64\nfn rec f value n = if n == 0 then deref value else { deref value = deref value + 1; f value (n - 1) }",
        ),
        (
            "shared borrow of closure",
            "def rec f :: ref (i64 -> i64) -> own i64 -> i64\nfn rec f step n = if n == 0 then (deref step) 0 else f step (n - 1)",
        ),
    ] {
        let body = function_ir(source, "f");
        assert!(
            !body.contains("call fastcc i64 @tz.fn.Main.f("),
            "{label}\n{body}"
        );
        assert!(
            body.matches("br label %loop").count() >= 2,
            "{label}\n{body}"
        );
    }

    // Mixed branches: forwarding `values` jumps to `%loop`, while passing `ref local` stays an
    // ordinary call that drops `local` only after the nested call returns.
    let mixed = function_ir(
        "def rec f :: ref [i64] -> own i64 -> own i64 -> i64
         fn rec f values n acc =
             if n == 0 then acc
             elif n == 2 then
                 let local = new [i64](4, \\i -> i + 10)
                 f (ref local) 1 (acc + values[0])
             else f values (n - 1) (acc + values[0])",
        "f",
    );
    assert_eq!(
        mixed.matches("call fastcc i64 @tz.fn.Main.f(").count(),
        1,
        "{mixed}"
    );
    assert_eq!(mixed.matches("br label %loop").count(), 2, "{mixed}");
}

#[test]
fn pr57_large_owned_self_tail_recursion_runs_100k_depth_in_constant_stack() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record BigAcc {
    v0: Vec<i64>,
    v1: Vec<i64>,
    v2: Vec<i64>,
    v3: Vec<i64>,
    pad: [i64; 64],
    sum: i64
}

def rec loop_unchanged :: own i64 -> own BigAcc -> BigAcc
fn rec loop_unchanged n acc =
    if n <= 0 then acc
    else loop_unchanged (n - 1) acc

def rec loop_updated :: own i64 -> own BigAcc -> BigAcc
fn rec loop_updated n acc =
    if n <= 0 then acc
    else loop_updated (n - 1) ({ acc with sum = acc.sum + 1 })

test "100k self tail recursion over >512B owned record runs in O(1) stack" =
    let init0 = BigAcc {
        v0: Vec.of_array [1, 2],
        v1: Vec.of_array [3, 4],
        v2: Vec.empty(),
        v3: Vec.empty(),
        pad: FixedArray.init (\_ -> 0),
        sum: 10
    }
    let r0 = loop_unchanged 100000 init0
    assert (r0.sum == 10 && r0.v0[1] == 2 && r0.v1[0] == 3)

    let init1 = BigAcc {
        v0: Vec.of_array [7],
        v1: Vec.empty(),
        v2: Vec.empty(),
        v3: Vec.empty(),
        pad: FixedArray.init (\_ -> 0),
        sum: 0
    }
    let r1 = loop_updated 100000 init1
    assert (r1.sum == 100000 && r1.v0[0] == 7)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let unch = definition(&ir, "loop_unchanged");
        assert!(unch.contains("br label %loop"), "wasm={wasm}\n{unch}");
        assert!(
            !unch.contains("call fastcc void @tz.fn.Main.loop_unchanged("),
            "wasm={wasm}\n{unch}"
        );
        let upd = definition(&ir, "loop_updated");
        assert!(upd.contains("br label %loop"), "wasm={wasm}\n{upd}");
        assert!(
            !upd.contains("call fastcc void @tz.fn.Main.loop_updated("),
            "wasm={wasm}\n{upd}"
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
}

/// The lifted body of the thunk that function `name` of `Main` makes.
fn thunk_body(ir: &str, name: &str) -> (String, String) {
    let made = definition(ir, name);
    let lambda = made
        .split_once("@tz.desc.$lambda.")
        .unwrap_or_else(|| panic!("{name} makes no thunk\n{made}"))
        .1
        .split('.')
        .next()
        .unwrap();
    let symbol = format!("@tz.fn.$lambda.{lambda}(");
    let body = ir
        .split("\ndefine ")
        .find(|definition| definition.lines().next().unwrap().contains(&symbol))
        .unwrap_or_else(|| panic!("{symbol}\n{ir}"))
        .to_owned();
    (symbol, body)
}

/// PR66: `return! f ...` at the end of `f`'s `IO { ... }` block is a self tail call of the thunk's
/// lifted body, which is a jump to its loop. `f` still makes the thunk for every other use.
#[test]
fn io_self_tail_recursion_loops_in_the_body_of_its_thunk() {
    for (label, source) in [
        (
            "owned state",
            "def rec f :: own i64 -> own Vec<i64> -> IO<i64> = \\i acc -> IO { if i == 0 then return (Vec.len (ref acc)) else return! f (i - 1) (Vec.push_owned i acc) }",
        ),
        (
            "shared borrow",
            "def rec f :: ref [i64] -> i64 -> i64 -> IO<i64> = \\xs i acc -> IO { if i < xs.length then return! f xs (i + 1) (acc * 3 + xs[i]) else return acc }",
        ),
        (
            "match!",
            "def next :: i64 -> IO<Maybe<i64>> = \\i -> IO { return (if i < 3 then Some i else None) }\ndef rec f :: i64 -> i64 -> IO<i64> = \\i acc -> IO {\n    match! next i with\n    | Some v -> return! f (i + 1) (acc + v)\n    | None -> return acc\n}",
        ),
        (
            "explicit reborrow",
            "def rec f :: ref Vec<i64> -> i64 -> IO<i64> = \\xs i -> IO { if i == 0 then return Vec.len xs else return! f (ref xs) (i - 1) }",
        ),
        (
            "function value",
            "def rec f :: i64 -> own (i64 -> i64) -> i64 -> IO<i64> = \\n step acc -> IO { if n == 0 then return acc else return! f (n - 1) step (step acc) }",
        ),
        (
            "unit parameter",
            "def rec f :: unit -> IO<i64> = \\() -> IO {\n    let items: Vec<i64> = Vec.empty()\n    if Vec.len (ref items) > 0 then return 1 else return! f ()\n}",
        ),
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{label}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
            let (symbol, body) = thunk_body(&ir, "f");
            assert!(
                body.contains("br label %loop"),
                "{label} wasm={wasm}\n{body}"
            );
            assert!(
                !body.contains(&format!("call fastcc i64 {symbol}"))
                    && !body.contains("@tz.fn.Main.f(")
                    && !body.contains("@tz.fn.IO.run."),
                "{label} wasm={wasm}\n{body}"
            );
        }
    }

    // A value whose drop the program sees, here a `Drop` instance and a reference count, is dropped
    // when the thunk returns, after the rounds that it starts. A jump would drop it before them, so
    // the call stays as it is, also where an `IO` function makes the value and nothing names it.
    for source in [
        "record Guard { id: i64 }\ninstance Drop<Guard> { fn drop g = Debug.print g.id }\ndef rec f :: i64 -> IO<unit> = \\n -> IO {\n    use _guard = Guard { id: n }\n    if n > 0 then return! f (n - 1)\n}",
        "record Guard { id: i64 }\ninstance Drop<Guard> { fn drop g = Debug.print g.id }\ndef guard :: i64 -> IO<Guard> = \\id -> IO { return Guard { id: id } }\ndef rec f :: i64 -> IO<unit> = \\n -> IO {\n    use! _guard = guard n\n    if n > 0 then return! f (n - 1)\n}",
        "def rec f :: i64 -> own Arc<i64> -> IO<i64> = \\n count -> IO { if n == 0 then return Arc.strong_count (ref count) else return! f (n - 1) (Arc.share (ref count)) }",
    ] {
        let ir = llvm::emit(&analyze(source).unwrap(), llvm::Entry::Library).unwrap();
        let (_, body) = thunk_body(&ir, "f");
        assert!(!body.contains("br label %loop"), "{source}\n{body}");
        assert!(body.contains("@tz.fn.Main.f("), "{source}\n{body}");
    }
}

/// PR66: a worker that is specialized for a function value borrows it from its caller, which drops
/// it after the call. Each round of the loop passes that value on as it is: a clone would belong to
/// no round and leak, and a call per round would not fit 200,000 rounds in 1 MiB of WASM stack.
#[test]
fn io_loops_pass_function_values_on_without_a_clone() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    let source = r#"
record Step { name: string, apply: i64 -> i64 }
def adder :: own [i64] -> (i64 -> i64) = \values -> \x -> x + values[0] + values[1]
def rec applied :: i64 -> own (i64 -> i64) -> i64 -> IO<i64> = \n step acc -> IO {
    if n == 0 then return acc else return! applied (n - 1) step (step acc)
}
def rec carried :: i64 -> own (i64 -> i64) -> IO<i64> = \n step -> IO {
    if n == 0 then return 1 else return! carried (n - 1) step
}
def rec recorded :: i64 -> own Step -> IO<i64> = \n step -> IO {
    if n == 0 then return 2 else return! recorded (n - 1) step
}
def rec between :: i64 -> own (i64 -> i64) -> own string -> own (i64 -> i64) -> i64 -> IO<i64> = \n f text g acc -> IO {
    if n == 0 then return acc + text.length else return! between (n - 1) f text g (g (f acc))
}

test "every block that a loop passes on is freed" =
    let weights = [7i64, 8i64]
    let start = Alloc.snapshot ()
    let! a = applied 200000 (\x -> x + weights[0]) 0
    let! b = applied 1000 (adder [3, 4]) 0
    let! c = carried 200000 (\x -> x + weights[0])
    let! d = recorded 200000 (Step { name: strdup (ref "a name that needs a block of its own"), apply: \x -> x + weights[1] })
    let! e = between 1000 (\x -> x + weights[0]) (strdup (ref "a text that needs a block of its own")) (adder [1, 2]) 0
    let used = Alloc.since start
    assert (a == 1400000 && b == 7000 && c == 1 && d == 2 && e == 10036)
    assert (used.allocs == used.frees)
"#;
    let module = analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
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
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

/// Recursion groups whose functions pass owned values that need a drop, which the callee takes in memory (PR57, PR64): records of
/// 80, 190 and 580 bytes, a tuple, a union and a record of 32 bytes without a drop (a value); a value that is passed on, updated,
/// new in each round, or exchanged with another; a function that also calls itself, and a parameter that is assigned. Each group
/// runs 1,000,000 rounds in the stack of one call. The expected values come from a model of the functions in Python.
const OWNED_RECURSIONS: &str = r#"
record Cargo { a: Vec<i64>, b: Vec<i64>, c: Vec<i64>, n: i64 }
record Wide { a: Vec<i64>, pad: [i64; 20], n: i64 }
record Huge { a: Vec<i64>, pad: [i64; 70], n: i64 }
record Quad { a: i64, b: i64, c: i64, n: i64 }
union Load = Nothing | Carry of Cargo

def cargo :: own i64 -> Cargo = \n -> Cargo { a: Vec.of_array [1], b: Vec.of_array [2], c: Vec.of_array [3], n }
def wide :: own i64 -> Wide = \n -> Wide { a: Vec.of_array [1], pad: FixedArray.init (\i -> i), n }
def huge :: own i64 -> Huge = \n -> Huge { a: Vec.of_array [1], pad: FixedArray.init (\i -> i), n }
def quad :: own i64 -> Quad = \n -> Quad { a: 1, b: 2, c: 3, n }

def rec ping :: i64 -> own Cargo -> i64
def and pong :: i64 -> own Cargo -> i64
fn rec ping n c = if n == 0 then c.n + Vec.len (ref c.a) else pong (n - 1) ({ c with n = c.n + 1 })
and pong n c = if n == 0 then c.n else ping (n - 1) ({ c with n = c.n + 2 })

@inline(never)
def fresh :: own i64 -> Cargo = \k -> cargo k
def rec renew_a :: i64 -> own Cargo -> i64
def and renew_b :: i64 -> own Cargo -> i64
fn rec renew_a n c = if n == 0 then c.n else renew_b (n - 1) (fresh (c.n + 1))
and renew_b n c = if n == 0 then c.n else renew_a (n - 1) (fresh (c.n + 2))

def rec swap_a :: i64 -> own Cargo -> own Cargo -> i64
def and swap_b :: i64 -> own Cargo -> own Cargo -> i64
fn rec swap_a n a b = if n == 0 then a.n * 1000 + b.n else swap_b (n - 1) b ({ a with n = a.n + 1 })
and swap_b n a b = if n == 0 then a.n * 1000 + b.n else swap_a (n - 1) b ({ a with n = a.n + 2 })
def rec keep_a :: i64 -> own Cargo -> i64
def and keep_b :: i64 -> own Cargo -> i64
fn rec keep_a n c = if n == 0 then c.n else keep_b (n - 1) c
and keep_b n c = if n == 0 then c.n + 1 else keep_a (n - 1) c

def rec wide_a :: i64 -> own Wide -> i64
def and wide_b :: i64 -> own Wide -> i64
fn rec wide_a n w = if n == 0 then w.n + w.pad[19] else wide_b (n - 1) ({ w with n = w.n + 1 })
and wide_b n w = if n == 0 then w.n else wide_a (n - 1) ({ w with n = w.n + 3 })
def rec huge_a :: i64 -> own Huge -> i64
def and huge_b :: i64 -> own Huge -> i64
fn rec huge_a n h = if n == 0 then h.n + h.pad[69] else huge_b (n - 1) ({ h with n = h.n + 1 })
and huge_b n h = if n == 0 then h.n else huge_a (n - 1) ({ h with n = h.n + 3 })
def rec quad_a :: i64 -> own Quad -> i64
def and quad_b :: i64 -> own Quad -> i64
fn rec quad_a n q = if n == 0 then q.n + q.c else quad_b (n - 1) ({ q with n = q.n + 1 })
and quad_b n q = if n == 0 then q.n else quad_a (n - 1) ({ q with n = q.n + 3 })
def rec tick :: i64 -> own (Vec<i64> * Vec<i64> * Vec<i64>) -> i64
def and tock :: i64 -> own (Vec<i64> * Vec<i64> * Vec<i64>) -> i64
fn rec tick n t = if n == 0 then 5 else tock (n - 1) t
and tock n t = if n == 0 then 1 else tick (n - 1) t
def rec left :: i64 -> own Load -> i64
def and right :: i64 -> own Load -> i64
fn rec left n l = if n == 0 then 7 else right (n - 1) l
and right n l = if n == 0 then 8 else left (n - 1) l

def rec mix_a :: i64 -> own Cargo -> i64
def and mix_b :: i64 -> own Cargo -> i64
fn rec mix_a n c = if n == 0 then c.n elif n % 3 == 0 then mix_a (n - 1) ({ c with n = c.n + 1 }) else mix_b (n - 1) ({ c with n = c.n + 10 })
and mix_b n c = if n == 0 then c.n + 1000 else mix_a (n - 1) ({ c with n = c.n + 100 })
def rec mut_a :: i64 -> own Cargo -> i64 = \n mut c ->
    c = { c with n = c.n + 1 }
    if n == 0 then c.n else mut_b (n - 1) c
def and mut_b :: i64 -> own Cargo -> i64 = \n mut c ->
    c = { c with n = c.n * 2 % 1000003 }
    if n == 0 then c.n else mut_a (n - 1) c

def balanced :: own string -> own i64 -> own (unit -> i64) -> unit = \name expected scenario ->
    let start = Alloc.snapshot ()
    let value = scenario ()
    let used = Alloc.since start
    if value != expected || used.allocs != used.frees then
        Debug.print $"{name}: value {value}/{expected} allocs {used.allocs} frees {used.frees}"
    assert (value == expected && used.allocs == used.frees)

test "mutual tail calls that pass owned values in memory run in constant stack" =
    balanced "ping" 1500001 (\() -> ping 1000000 (cargo 0))
    balanced "renew" 1500000 (\() -> renew_a 1000000 (cargo 0))
    balanced "swap" 501000000 (\() -> swap_a 1000000 (cargo 0) (cargo 0))
    balanced "keep" 1 (\() -> keep_a 1000001 (cargo 0))
    balanced "wide" 2000019 (\() -> wide_a 1000000 (wide 0))
    balanced "huge" 2000069 (\() -> huge_a 1000000 (huge 0))
    balanced "quad" 2000003 (\() -> quad_a 1000000 (quad 0))
    balanced "tick" 5 (\() -> tick 1000000 (Vec.of_array [1], Vec.of_array [2], Vec.of_array [3]))
    balanced "tock" 1 (\() -> tick 1000001 (Vec.of_array [1], Vec.of_array [2], Vec.of_array [3]))
    balanced "left" 7 (\() -> left 1000000 (Carry (cargo 0)))
    balanced "right" 8 (\() -> left 1000001 (Carry (cargo 0)))
    balanced "mix" 37000072 (\() -> mix_a 1000000 (cargo 0))
    balanced "mut" 1000001 (\() -> mut_a 1000000 (cargo 0))
"#;

/// The functions of `OWNED_RECURSIONS` with the one that they call at their end, and the arguments that they pass in memory.
const OWNED_CALLS: [(&str, &str, &str); 22] = [
    ("ping", "pong", "ptr %arg1"),
    ("pong", "ping", "ptr %arg1"),
    ("renew_a", "renew_b", "ptr %arg1"),
    ("renew_b", "renew_a", "ptr %arg1"),
    ("swap_a", "swap_b", "ptr %arg1, ptr %arg2"),
    ("swap_b", "swap_a", "ptr %arg1, ptr %arg2"),
    ("keep_a", "keep_b", "ptr %arg1"),
    ("keep_b", "keep_a", "ptr %arg1"),
    ("wide_a", "wide_b", "ptr %arg1"),
    ("wide_b", "wide_a", "ptr %arg1"),
    ("huge_a", "huge_b", "ptr %arg1"),
    ("huge_b", "huge_a", "ptr %arg1"),
    ("quad_a", "quad_b", "%tz.record.Main.Quad %v"),
    ("quad_b", "quad_a", "%tz.record.Main.Quad %v"),
    ("tick", "tock", "ptr %arg1"),
    ("tock", "tick", "ptr %arg1"),
    ("left", "right", "ptr %arg1"),
    ("right", "left", "ptr %arg1"),
    ("mix_a", "mix_b", "ptr %arg1"),
    ("mix_b", "mix_a", "ptr %arg1"),
    ("mut_a", "mut_b", "ptr %arg1"),
    ("mut_b", "mut_a", "ptr %arg1"),
];

/// A callee that takes an owned value in memory gets the memory that the caller got its own parameter in: the caller of the caller
/// keeps that until the chain returns, unlike the frame that the `musttail` call takes away. The value that the function builds
/// goes there once the old one is dropped; a parameter that is passed on as it is stays.
#[test]
fn mutual_tail_calls_pass_an_owned_value_in_the_memory_of_the_parameter() {
    let ir = native(OWNED_RECURSIONS);
    for (name, callee, passed) in OWNED_CALLS {
        let body = definition(&ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        let (line, next) = &found[0];
        let call = format!("musttail call fastcc i64 @tz.fn.Main.{callee}(i64 ");
        // The record of 32 bytes is a value, which a callee takes as it is.
        let ends = if passed.starts_with("ptr") {
            line.trim_end().ends_with(&format!("{passed})"))
        } else {
            line.contains(passed)
        };
        assert!(line.contains(&call) && ends, "{name}\n{body}");
        assert_eq!(next.trim(), format!("ret i64 {}", defined(line)), "{name}");
        // The group has no ordinary call besides: the stack does not grow.
        let ordinary = format!("call fastcc i64 @tz.fn.Main.{callee}(");
        assert!(
            body.lines()
                .all(|line| !line.contains(&ordinary) || line.contains("musttail")),
            "{name}\n{body}"
        );
    }
    let position = |body: &str, text: &str| body.lines().position(|line| line.contains(text));
    let last = |body: &str, text: &str| {
        body.lines()
            .enumerate()
            .filter(|(_, line)| line.contains(text))
            .map(|(index, _)| index)
            .last()
    };
    // A record that is new in each round is built, the old one dropped, and the new one stored where the old one was.
    let body = definition(&ir, "renew_a");
    let store = position(&body, "store %tz.record.Main.Cargo %v").unwrap();
    let call = position(&body, "musttail call").unwrap();
    assert!(
        last(&body, "call void @tz.free(").unwrap() < store && store < call,
        "{body}"
    );
    assert!(
        body.lines().nth(store).unwrap().ends_with("ptr %arg1"),
        "{body}"
    );
    // Two values that change places are both read before either is written.
    let body = definition(&ir, "swap_b");
    let first = position(&body, "store %tz.record.Main.Cargo %v").unwrap();
    assert!(
        last(&body, "load %tz.record.Main.Cargo").unwrap() < first,
        "{body}"
    );
    for text in ["ptr %arg1", "ptr %arg2"] {
        assert!(
            body.lines().any(
                |line| line.contains("store %tz.record.Main.Cargo %v") && line.ends_with(text)
            ),
            "{body}"
        );
    }
    // What is passed on as it is has no copy: the old value is not dropped, and nothing is stored.
    for name in ["keep_a", "tick", "left"] {
        let body = definition(&ir, name);
        assert!(
            !body.contains("store %tz.record")
                && !body.contains("store { %tz.vec")
                && !body.contains("store %\"tz.union")
                && !body.contains("@llvm.memcpy"),
            "{name}\n{body}"
        );
    }
}

#[test]
fn mutual_tail_calls_that_pass_owned_values_in_memory_run_in_constant_stack() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};

    let module = analyze(OWNED_RECURSIONS).unwrap();
    let mut runs = vec![(Backend::Llvm, 0), (Backend::Llvm, 3)];
    if cfg!(any(target_os = "macos", target_os = "linux")) {
        runs.push((Backend::Fast, 0));
    }
    for (backend, optimization) in runs {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{backend:?} -O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{backend:?} -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

/// The functions of a recursion drop what they own before the call that ends them, and an owned record is a value that they own:
/// the drops of `bounce 3` come in the order of the rounds, which a call that returns here would reverse.
#[test]
fn an_owned_record_is_dropped_before_the_guaranteed_tail_call() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Token { digit: i64, log: Arc<Atomic<i64>> }
instance Drop<Token> {
    fn drop token =
        let log = Arc.get (ref token.log)
        Atomic.store log (Atomic.load log * 10 + token.digit)
}
record Cell { tokens: Vec<Token>, spare: Vec<i64>, more: Vec<i64>, id: i64, log: Arc<Atomic<i64>> }
def cell :: own Arc<Atomic<i64>> -> own i64 -> Cell = \log id ->
    Cell { tokens: Vec.push_owned (Token { digit: id, log: Arc.share (ref log) }) (Vec.empty()), spare: Vec.empty(), more: Vec.empty(), id, log }

def rec bounce :: i64 -> own Cell -> i64
def and rebound :: i64 -> own Cell -> i64
fn rec bounce n c = if n == 0 then c.id else rebound (n - 1) (cell (Arc.share (ref c.log)) (c.id + 1))
and rebound n c = if n == 0 then c.id else bounce (n - 1) (cell (Arc.share (ref c.log)) (c.id + 1))

test "the record of a round is dropped before the next round runs" =
    let log = Arc.new (Atomic.create 0)
    let last = bounce 3 (cell (Arc.share (ref log)) 1)
    // Cell 1 drops before round 2 runs, and so on; the last cell drops where the last round returns.
    assert (last == 4 && Atomic.load (Arc.get (ref log)) == 1234)
"#;
    let module = analyze(source).unwrap();
    for optimization in [0, 3] {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("-O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

/// PR64: a self tail call passes on the argument that comes back in the storage of the caller by
/// leaving it where it is. The loop of a function shaped like `scan_fp` of `benchmarks/handoff` reads
/// and writes no whole `Cache`, makes no `phi` of one, and runs 100,000 rounds, of a state that comes
/// back and of a pair that trades places, in constant stack.
#[test]
fn pr64_self_tail_recursion_over_an_in_place_state_runs_100k_rounds_in_constant_stack() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Cache { fwd: Vec<i64>, rev: Vec<i64>, hits: Vec<i64>, misses: Vec<i64>, work: Vec<i64>, count: i64 }

def new_cache :: i64 -> Cache
fn new_cache k = Cache { fwd: Vec.of_array [k], rev: Vec.empty(), hits: Vec.empty(), misses: Vec.empty(), work: Vec.empty(), count: 0 }

@inline(never)
def find :: own i64 -> own Cache -> (i64 * Cache)
fn find n c = (n % 3, { c with count = c.count + 1 })

def rec scan :: own i64 -> own i64 -> own Cache -> (i64 * Cache)
fn rec scan n total c =
    if n <= 0 then (total, c)
    else
        let (hit, c1) = find n c
        scan (n - 1) (total + hit) c1

@inline(never)
def trade :: own Cache -> own Cache -> (Cache * Cache)
fn trade a b = (b, a)

def rec swap_rounds :: own i64 -> own Cache -> own Cache -> (Cache * Cache)
fn rec swap_rounds n a b =
    if n <= 0 then (a, b)
    else
        let (c, d) = trade a b
        swap_rounds (n - 1) c d

test "100k rounds of a state that comes back, and of a pair that trades places, run in O(1) stack" =
    // The hits are n % 3 for n = 100000 down to 1: 33,333 groups of 1 + 2 + 0, and the last 1.
    let (total, c) = scan 100000 0 (new_cache 5)
    assert (total == 100000 && c.count == 100000 && c.fwd[0] == 5)
    let (p, q) = swap_rounds 100000 (new_cache 1) (new_cache 2)
    assert (p.fwd[0] == 1 && q.fwd[0] == 2)
    let (p, q) = swap_rounds 100001 (new_cache 1) (new_cache 2)
    assert (p.fwd[0] == 2 && q.fwd[0] == 1)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let scan = definition(&ir, "scan");
        assert!(scan.contains("br label %loop"), "wasm={wasm}\n{scan}");
        assert!(!scan.contains("@tz.fn.Main.scan("), "wasm={wasm}\n{scan}");
        // The state is in the storage of the caller in every round: no `phi`, no copy.
        let cache = "%tz.record.Main.Cache";
        assert!(
            !scan.contains(&format!("= phi {cache}")) && !scan.contains(" = phi ptr [ %arg2"),
            "wasm={wasm}\n{scan}"
        );
        assert!(
            !scan.contains(&format!("= load {cache}"))
                && !scan.contains(&format!("store {cache}"))
                && !scan.contains("@llvm.memcpy"),
            "wasm={wasm}\n{scan}"
        );
        assert!(
            scan.contains("@tz.fn.Main.find(i64 "),
            "wasm={wasm}\n{scan}"
        );
        assert!(scan.contains(", ptr %arg2)"), "wasm={wasm}\n{scan}");
        let swap = definition(&ir, "swap_rounds");
        assert!(swap.contains("br label %loop"), "wasm={wasm}\n{swap}");
        assert!(
            !swap.contains("@tz.fn.Main.swap_rounds("),
            "wasm={wasm}\n{swap}"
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn pr69_function_carriers_exclusive_borrows_reslices_and_short_circuit_loop() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Looping IR shapes for PR69 Phase 4 (rule 4) and Phase 5 (rules 5, 6, && / ||).
    for (label, source) in [
        (
            "function value parameter",
            "def rec f :: own (i64 -> i64 -> i64) -> own i64 -> own i64 -> i64\nfn rec f step acc n = if n == 0 then acc else f step (step acc n) (n - 1)",
        ),
        (
            "record of function values",
            "record Ops { step: i64 -> i64 -> i64 }\ndef rec f :: own Ops -> own i64 -> own i64 -> i64\nfn rec f ops acc n = if n == 0 then acc else f ops (ops.step acc n) (n - 1)",
        ),
        (
            "tuple of function value",
            "def rec f :: own ((i64 -> i64 -> i64) * i64) -> own i64 -> own i64 -> i64\nfn rec f pair acc n = if n == 0 then acc else { let (step, k) = pair; f pair (step acc (n + k)) (n - 1) }",
        ),
        (
            "fixed array of function values",
            "def rec f :: own [i64 -> i64; 1] -> own i64 -> own i64 -> i64\nfn rec f steps acc n = if n == 0 then acc else f steps (acc + (steps[0] n)) (n - 1)",
        ),
        (
            "shared ref to function value",
            "def rec f :: ref (i64 -> i64 -> i64) -> own i64 -> own i64 -> i64\nfn rec f step acc n = if n == 0 then acc else f step ((deref step) acc n) (n - 1)",
        ),
        (
            "and / or right-hand side",
            "def rec f :: ref [i64] -> own i64 -> own i64 -> bool\nfn rec f xs i limit = i >= xs.length || (xs[i] < limit && f xs (i + 1) limit)",
        ),
    ] {
        let body = function_ir(source, "f");
        assert!(body.contains("br label %loop"), "{label}\n{body}");
        assert!(!body.contains("@tz.fn.Main.f("), "{label}\n{body}");
    }

    // Sound fallbacks that must stay ordinary calls.
    for (label, source) in [
        (
            "different function value passed",
            "def rec f :: own (i64 -> i64) -> own (i64 -> i64) -> own i64 -> i64\nfn rec f a b n = if n == 0 then a 0 else f b a (n - 1)",
        ),
        (
            "function value with borrowing parameter",
            "def rec f :: own (ref i64 -> i64) -> own i64 -> i64\nfn rec f g n = if n == 0 then g (ref n) else f g (n - 1)",
        ),
        (
            "mutable function value parameter",
            "def rec f :: own (i64 -> i64) -> own (i64 -> i64) -> own i64 -> i64\nfn rec f mut g h n = if n == 0 then g 0 else { g = h; f g h (n - 1) }",
        ),
        (
            "exclusive ref to borrowing value",
            "def rec f :: ref mut (ref i64) -> own i64 -> i64\nfn rec f p n = if n == 0 then deref (deref p) else f p (n - 1)",
        ),
    ] {
        let body = function_ir(source, "f");
        assert!(
            body.contains("call fastcc i64 @tz.fn.Main.f("),
            "{label}\n{body}"
        );
        assert_eq!(body.matches("br label %loop").count(), 0, "{label}\n{body}");
    }

    // Constant-stack execution at depth 1,000,000 (Native & wasm32, -O0 & -O3) plus
    // sibling consumption of a forwarded closure value with live == 0.
    let runtime = r#"
record Ops { step: i64 -> i64 -> i64 }

def rec hof :: own (i64 -> i64 -> i64) -> own i64 -> own i64 -> i64
fn rec hof step acc n =
    if n == 0 then acc else hof step (step acc n) (n - 1)

def rec rec_ops :: own Ops -> own i64 -> own i64 -> i64
fn rec rec_ops ops acc n =
    if n == 0 then acc else rec_ops ops (ops.step acc n) (n - 1)

def rec ref_fn :: ref (i64 -> i64 -> i64) -> own i64 -> own i64 -> i64
fn rec ref_fn step acc n =
    if n == 0 then acc else ref_fn step ((deref step) acc n) (n - 1)

def rec bump :: ref mut i64 -> own i64 -> i64
fn rec bump value n =
    if n == 0 then deref value
    else
        deref value = deref value + 1
        bump value (n - 1)

def rec slice_sum :: ref [i64] -> own i64 -> i64
fn rec slice_sum values acc =
    if values.length == 0 then acc
    else slice_sum (ref values[1..<values.length]) (acc + values[0])

def rec all_small :: ref [i64] -> own i64 -> own i64 -> bool
fn rec all_small xs i limit =
    i >= xs.length || (xs[i] < limit && all_small xs (i + 1) limit)

def consume :: own (i64 -> i64) -> i64 -> i64
fn consume f x = f x

def rec consume_fwd :: own (i64 -> i64) -> own i64 -> own i64 -> i64
fn rec consume_fwd f acc n =
    if n == 0 then acc else consume_fwd f (acc + consume f n) (n - 1)

def make_ops :: own i64 -> Ops
fn make_ops bias = Ops { step: \a b -> a + 1 + bias }

def make_adder :: own i64 -> (i64 -> i64)
fn make_adder bias = \x -> x + bias

test "depth 1000000 loops and sibling closure consume keeps live == 0" =
    let n = 1000000
    let ops = make_ops 0
    let step = \a b -> a + 1
    let r1 = hof step 0 n
    let r2 = rec_ops ops 0 n
    let r3 = ref_fn (ref step) 0 n
    let mut counter = 0
    let r4 = bump (ref mut counter) n
    let xs = new [i64](n, \_ -> 1)
    let r5 = slice_sum (ref xs) 0
    let r6 = all_small (ref xs) 0 2
    let start = Alloc.snapshot ()
    let r7 = consume_fwd (make_adder 1) 0 1000
    let used = Alloc.since start
    Test.is_true (r1 == n && r2 == n && r3 == n && r4 == n && r5 == n && r6 && r7 == 501500 && used.allocs == used.frees)
"#;
    let module = analyze(runtime).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn pr69_mutable_reslice_destination_remains_an_ordinary_call() {
    let source = "\
def rec mut_reslice :: ref [i64] -> ref [i64] -> i64 -> i64
fn rec mut_reslice mut xs source n =
    if n == 0 then xs.length
    else mut_reslice (ref source[0..<source.length]) source (n - 1)
0
";
    let body = function_ir(source, "mut_reslice");
    assert!(
        body.contains("call fastcc i64 @tz.fn.Main.mut_reslice("),
        "mutable destination reslice must remain an ordinary call:\n{body}"
    );
    assert!(
        !body.contains("br label %loop"),
        "mutable destination reslice must not jump to %loop:\n{body}"
    );
}

// GA59: PR20-promoted `Copy` aggregates (> 32 B) keep mutual `musttail` guarantees when both
// callees share the same SCC, LLVM signature, and exact parameter type at the reused slot.

const GA59_FLAT_REPRO: &str = r#"
record Flat { pad: [i64; 10], n: i64 }

def flat :: own i64 -> Flat = \n -> Flat { pad: FixedArray.init (\i -> i), n }
const STATIC_FLAT: Flat = Flat { pad: FixedArray.init (\i -> i), n: 0 }

def rec flat_a :: i64 -> own Flat -> i64
def and flat_b :: i64 -> own Flat -> i64
fn rec flat_a n f = if n == 0 then f.n + f.pad[9] else flat_b (n - 1) ({ f with n = f.n + 1 })
and flat_b n f = if n == 0 then f.n else flat_a (n - 1) ({ f with n = f.n + 3 })

def rec swap_flat_a :: i64 -> own Flat -> own Flat -> i64
def and swap_flat_b :: i64 -> own Flat -> own Flat -> i64
fn rec swap_flat_a n a b =
    if n == 0 then a.n * 1000 + b.n + a.pad[9]
    else swap_flat_b (n - 1) ({ b with n = b.n + 1 }) ({ a with n = a.n + 2 })
and swap_flat_b n a b =
    if n == 0 then a.n * 1000 + b.n
    else swap_flat_a (n - 1) b a

def rec mix_flat_a :: i64 -> own Flat -> i64
def and mix_flat_b :: i64 -> own Flat -> i64
fn rec mix_flat_a n f =
    if n == 0 then f.n
    elif n % 3 == 0 then mix_flat_a (n - 1) ({ f with n = f.n + 1 })
    else mix_flat_b (n - 1) ({ f with n = f.n + 2 })
and mix_flat_b n f =
    if n == 0 then f.n + 1000
    else mix_flat_a (n - 1) ({ f with n = f.n + 3 })

def rec mut_flat_a :: i64 -> own Flat -> i64 = \n mut f ->
    f = { f with n = f.n + 1 }
    if n == 0 then f.n else mut_flat_b (n - 1) f
def and mut_flat_b :: i64 -> own Flat -> i64 = \n mut f ->
    f = { f with n = f.n + 2 }
    if n == 0 then f.n else mut_flat_a (n - 1) f

def rec nontail_flat_a :: i64 -> own Flat -> i64
def and nontail_flat_b :: i64 -> own Flat -> i64
fn rec nontail_flat_a n f =
    if n == 0 then f.n
    else
        let inner = nontail_flat_b (n - 1) ({ f with n = f.n + 1 })
        inner + f.n
and nontail_flat_b n f =
    if n == 0 then f.n
    else nontail_flat_a (n - 1) ({ f with n = f.n + 2 })

def rec keep_flat_a :: i64 -> own Flat -> i64
def and keep_flat_b :: i64 -> own Flat -> i64
fn rec keep_flat_a n f = if n == 0 then f.n + f.pad[9] else keep_flat_b (n - 1) f
and keep_flat_b n f = if n == 0 then f.n else keep_flat_a (n - 1) f

def rec half_write_a :: i64 -> own Flat -> i64
def and half_write_b :: i64 -> own Flat -> i64
fn rec half_write_a n f = if n == 0 then f.n + f.pad[9] else half_write_b (n - 1) ({ f with n = f.n + 1 })
and half_write_b n f = if n == 0 then f.n else half_write_a (n - 1) f

test "GA59 large Copy mutual tail calls run in constant stack and preserve callers" =
    assert (flat_a 1000000 (flat 0) == 2000009)
    let orig = flat 0
    assert (flat_a 10 orig == 29 && orig.n == 0)
    assert (flat_a 10 STATIC_FLAT == 29 && STATIC_FLAT.n == 0)
    let x = flat 0
    assert (swap_flat_a 1000000 x x == 1000500009 && x.n == 0)
    assert (keep_flat_a 1000000 (flat 7) == 16)
    assert (half_write_a 1000000 (flat 0) == 500009)
    assert (mix_flat_a 1000000 (flat 0) == 2000002)
    assert (mut_flat_a 1000000 (flat 0) == 1500001)
    assert (nontail_flat_a 6 orig == 18 && orig.n == 0)
    let partial = flat_a 10
    assert (partial orig + partial orig == 58 && orig.n == 0)
"#;

#[test]
fn ga59_large_copy_mutual_tail_calls_emit_musttail_without_readonly() {
    let ir = native(GA59_FLAT_REPRO);
    for (name, callee) in [("flat_a", "flat_b"), ("flat_b", "flat_a")] {
        let header = ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap_or_else(|| panic!("no header for {name}\n{ir}"));
        assert!(header.contains("ptr noalias noundef nonnull"), "{header}");
        assert!(!header.contains("readonly"), "{header}");
        assert!(!header.contains("nocapture"), "{header}");
        assert!(!header.contains("memory(argmem: read)"), "{header}");
        assert!(!header.contains("memory(none)"), "{header}");
        let body = definition(&ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        assert!(
            found[0].0.contains(&format!(
                "musttail call fastcc i64 @tz.fn.Main.{callee}(i64 "
            )),
            "{name}\n{body}"
        );
        assert!(
            found[0].0.trim_end().ends_with(", ptr %arg1)"),
            "{name}\n{body}"
        );
        assert_eq!(
            found[0].1.trim(),
            format!("ret i64 {}", defined(&found[0].0)),
            "{name}\n{body}"
        );
        let store = body
            .lines()
            .position(|line| {
                line.contains("store %tz.record.Main.Flat ") && line.ends_with("ptr %arg1")
            })
            .unwrap_or_else(|| panic!("{name}: no store to %arg1\n{body}"));
        let call = body
            .lines()
            .position(|line| line.contains("musttail call"))
            .unwrap();
        assert!(store < call, "{name}\n{body}");
    }
    // `swap_flat_b` forwards both parameters; `swap_flat_a` loads both before either store.
    let swap_a = definition(&ir, "swap_flat_a");
    let first_store = swap_a
        .lines()
        .position(|line| line.contains("store %tz.record.Main.Flat "))
        .unwrap();
    let last_load = swap_a
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("load %tz.record.Main.Flat"))
        .map(|(i, _)| i)
        .last()
        .unwrap();
    assert!(last_load < first_store, "{swap_a}");
    assert_eq!(musttail_lines(&swap_a).len(), 1, "{swap_a}");
    // Forwarding-only mutual recursion keeps `readonly nocapture`, `musttail`, and zero stores.
    for (name, callee) in [
        ("keep_flat_a", "keep_flat_b"),
        ("keep_flat_b", "keep_flat_a"),
    ] {
        let header = ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap_or_else(|| panic!("no header for {name}\n{ir}"));
        assert!(header.contains("readonly nocapture"), "{name}: {header}");
        let body = definition(&ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        assert!(
            found[0].0.contains(&format!("@tz.fn.Main.{callee}(")),
            "{name}\n{body}"
        );
        assert!(
            found[0].0.trim_end().ends_with(", ptr %arg1)"),
            "{name}\n{body}"
        );
        assert!(
            !body.contains("store %tz.record.Main.Flat"),
            "{name}\n{body}"
        );
    }
    // Asymmetric writer + forwarder pair drops `readonly` on both; only writer stores to `%arg1`.
    for (name, callee, writes) in [
        ("half_write_a", "half_write_b", true),
        ("half_write_b", "half_write_a", false),
    ] {
        let header = ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap_or_else(|| panic!("no header for {name}\n{ir}"));
        assert!(header.contains("ptr noalias noundef nonnull"), "{header}");
        assert!(!header.contains("readonly"), "{header}");
        assert!(!header.contains("nocapture"), "{header}");
        let body = definition(&ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        assert!(
            found[0].0.contains(&format!("@tz.fn.Main.{callee}(")),
            "{name}\n{body}"
        );
        assert!(
            found[0].0.trim_end().ends_with(", ptr %arg1)"),
            "{name}\n{body}"
        );
        assert_eq!(
            body.contains("store %tz.record.Main.Flat"),
            writes,
            "{name}\n{body}"
        );
    }
    // Mixed self-tail + mutual-tail and `mut` param store to `%arg1` before `musttail`.
    for (name, callee) in [
        ("mix_flat_a", "mix_flat_b"),
        ("mix_flat_b", "mix_flat_a"),
        ("mut_flat_a", "mut_flat_b"),
        ("mut_flat_b", "mut_flat_a"),
    ] {
        let body = definition(&ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        assert!(
            found[0].0.contains(&format!("@tz.fn.Main.{callee}(")),
            "{name}\n{body}"
        );
        assert!(
            body.lines()
                .any(|line| line.contains("store %tz.record.Main.Flat ")
                    && line.ends_with("ptr %arg1")),
            "{name}\n{body}"
        );
    }
    // Default WASM (without tail-call feature) keeps `readonly` and no `musttail`.
    let module = analyze(GA59_FLAT_REPRO).unwrap();
    let wasm_ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    assert!(!wasm_ir.contains("musttail"), "{wasm_ir}");
    let wasm_header = wasm_ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.flat_a("))
        .unwrap();
    assert!(wasm_header.contains("readonly nocapture"), "{wasm_header}");
}

#[test]
fn ga59_large_copy_mutual_tail_calls_run_in_constant_stack() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let module = analyze(GA59_FLAT_REPRO).unwrap();
    for optimization in [0, 3] {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("-O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

#[test]
fn ga59_non_matching_and_non_mutual_large_copy_params_stay_readonly_and_ordinary() {
    // Self-recursive and non-mutual functions taking `Flat` keep `readonly nocapture`.
    let self_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         def rec self_flat :: i64 -> own Flat -> i64
         fn rec self_flat n f = if n == 0 then f.n else self_flat (n - 1) ({ f with n = f.n + 1 })",
    );
    let self_header = self_ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.self_flat("))
        .unwrap();
    assert!(self_header.contains("readonly nocapture"), "{self_header}");
    assert!(!self_ir.contains("musttail"), "{self_ir}");

    // Different types at same position and same type at different position stay ordinary + readonly.
    for (label, source, names) in [
        (
            "different types at same position",
            "record Flat { pad: [i64; 10], n: i64 }
             record OtherBig { pad: [i64; 10], m: i64 }
             def flat :: i64 -> Flat = \\n -> Flat { pad: FixedArray.init (\\i -> i), n }
             def other :: i64 -> OtherBig = \\m -> OtherBig { pad: FixedArray.init (\\i -> i), m }
             def rec a :: i64 -> own Flat -> own OtherBig -> i64
             def and b :: i64 -> own OtherBig -> own Flat -> i64
             fn rec a n f o = if n == 0 then f.n + o.m else b (n - 1) (other (o.m + 1)) (flat (f.n + 1))
             and b n o f = if n == 0 then o.m + f.n else a (n - 1) (flat (f.n + 2)) (other (o.m + 2))",
            vec!["a", "b"],
        ),
        (
            "same type at different position",
            "record Flat { pad: [i64; 10], n: i64 }
             def rec a :: i64 -> own Flat -> i64
             def and b :: own Flat -> i64 -> i64
             fn rec a n f = if n == 0 then f.n else b ({ f with n = f.n + 1 }) (n - 1)
             and b f n = if n == 0 then f.n else a (n - 1) ({ f with n = f.n + 2 })",
            vec!["a", "b"],
        ),
    ] {
        let ir = native(source);
        for name in names {
            let header = ir
                .lines()
                .find(|line| line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}(")))
                .unwrap();
            assert!(header.contains("readonly nocapture"), "{label} {name}: {header}");
            let body = definition(&ir, name);
            assert!(!body.contains("musttail"), "{label} {name}:\n{body}");
        }
    }

    // 3-function SCC: `a` has `(i64, Flat, OtherBig)`, `b` and `c` have `(i64, OtherBig, Flat)`.
    // `a -> b` stays ordinary and `a` keeps `readonly nocapture`, while `b <-> c` uses `musttail`.
    let scc_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         record OtherBig { pad: [i64; 10], m: i64 }
         def rec a :: i64 -> own Flat -> own OtherBig -> i64
         def and b :: i64 -> own OtherBig -> own Flat -> i64
         def and c :: i64 -> own OtherBig -> own Flat -> i64
         fn rec a n f o = if n == 0 then f.n + o.m else b (n - 1) ({ o with m = o.m + 1 }) ({ f with n = f.n + 1 })
         and b n o f = if n == 0 then o.m + f.n elif n % 5 == 0 then a (n - 1) ({ f with n = f.n + 1 }) ({ o with m = o.m + 1 }) else c (n - 1) ({ o with m = o.m + 2 }) ({ f with n = f.n + 2 })
         and c n o f = if n == 0 then o.m + f.n else b (n - 1) ({ o with m = o.m + 3 }) ({ f with n = f.n + 3 })",
    );
    let a_header = scc_ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.a("))
        .unwrap();
    assert!(a_header.contains("readonly nocapture"), "{a_header}");
    assert!(!definition(&scc_ir, "a").contains("musttail"));
    for (name, callee) in [("b", "c"), ("c", "b")] {
        let header = scc_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        assert!(!header.contains("readonly"), "{name}: {header}");
        let body = definition(&scc_ir, name);
        let found = musttail_lines(&body);
        assert_eq!(found.len(), 1, "{name}\n{body}");
        assert!(
            found[0].0.contains(&format!("@tz.fn.Main.{callee}(")),
            "{name}\n{body}"
        );
    }

    // Partially matching signatures `(i64, Flat, OtherA)` <-> `(i64, Flat, OtherB)` constructing
    // fresh large `Copy` arguments cannot `musttail` because the final parameter mismatches, so
    // the shared `Flat` parameter must keep `readonly nocapture` and avoid staging copies.
    let partial_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         record OtherA { pad: [i64; 10], a: i64 }
         record OtherB { pad: [i64; 10], b: i64 }
         def other_a :: i64 -> OtherA = \\a -> OtherA { pad: FixedArray.init (\\i -> i), a }
         def other_b :: i64 -> OtherB = \\b -> OtherB { pad: FixedArray.init (\\i -> i), b }
         def rec pa :: i64 -> own Flat -> own OtherA -> i64
         def and pb :: i64 -> own Flat -> own OtherB -> i64
         fn rec pa n f x = if n == 0 then f.n + x.a else pb (n - 1) ({ f with n = f.n + 1 }) (other_b (x.a + 1))
         and pb n f y = if n == 0 then f.n + y.b else pa (n - 1) ({ f with n = f.n + 2 }) (other_a (y.b + 1))",
    );
    for name in ["pa", "pb"] {
        let header = partial_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        assert!(header.contains("readonly nocapture"), "{name}: {header}");
        assert!(!definition(&partial_ir, name).contains("musttail"));
    }

    // Asymmetric aliasing guard: `a` shares `(Flat)` at index 1 with `b` (and `(OtherBig)` at 2
    // with `c`), while `b` has `(Flat, Flat)` (index 2 is `readonly`). `b -> a` passes a static
    // `OtherBig` at index 2 so index 1 becomes reusable on `a` and `b`. Passing updated `f` at
    // index 1 and `f` at index 2 to `b` must NOT `musttail`-alias writable `%arg1` and `readonly` `%arg2`.
    let alias_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         record OtherBig { pad: [i64; 10], m: i64 }
         record ThirdBig { pad: [i64; 10], k: i64 }
         const STATIC_OTHER: OtherBig = OtherBig { pad: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9], m: 0 }
         def flat :: i64 -> Flat = \\n -> Flat { pad: FixedArray.init (\\i -> i), n }
         def third :: i64 -> ThirdBig = \\k -> ThirdBig { pad: FixedArray.init (\\i -> i), k }
         def rec a :: i64 -> own Flat -> own OtherBig -> i64
         def and b :: i64 -> own Flat -> own Flat -> i64
         def and c :: i64 -> own ThirdBig -> own OtherBig -> i64
         fn rec a n f o =
             if n == 0 then f.n + o.m
             elif n % 2 == 0 then b (n - 1) ({ f with n = f.n + 1 }) f
             else c (n - 1) (third n) o
         and b n x y = if n == 0 then x.n + y.n else a (n - 1) ({ x with n = x.n + 1 }) STATIC_OTHER
         and c n t o = if n == 0 then t.k + o.m else a (n - 1) (flat t.k) ({ o with m = o.m + 1 })",
    );
    let a_header = alias_ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.a("))
        .unwrap();
    let a_param1 = a_header.split(',').nth(1).unwrap();
    assert!(
        a_param1.contains("noalias") && !a_param1.contains("readonly"),
        "{a_header}"
    );
    let a_body = definition(&alias_ir, "a");
    assert!(
        !a_body
            .lines()
            .any(|line| line.contains("musttail") && line.contains("@tz.fn.Main.b(")),
        "a -> b with duplicate `f` must not musttail-alias writable and readonly params:\n{a_body}"
    );

    // Mixed-parameter-order forwarding cycle (`a(n, x: A, y: B)` <-> `b(n, y: B, x: A)`) must
    // keep `readonly nocapture` and `musttail` even when `a` also calls `c(n, updated_x: A, y: B)`.
    let mixed_order_source = "
record A { pad: [i64; 10], x: i64 }
record B { pad: [i64; 10], y: i64 }
def mk_a :: i64 -> A = \\x -> A { pad: FixedArray.init (\\i -> i), x }
def mk_b :: i64 -> B = \\y -> B { pad: FixedArray.init (\\i -> i), y }
def rec a :: i64 -> own A -> own B -> i64
def and b :: i64 -> own B -> own A -> i64
def and c :: i64 -> own A -> own B -> i64
fn rec a n x y =
    if n == 0 then x.x + y.y
    elif n == -1 then
        let r = a 0 ({ x with x = x.x + 1 }) y
        r + 1
    elif n < 0 then c n ({ x with x = x.x + 1 }) y
    else b (n - 1) y x
and b n y x =
    if n == 0 then x.x + y.y
    elif n < 0 then
        let r = b 0 y ({ x with x = x.x + 1 })
        r + 1
    else a (n - 1) x y
and c n x y =
    if n == 0 then x.x + y.y
    else a (n - 1) x y

test \"mixed parameter order forwarding cycle stays constant stack\" =
    assert (a 1000000 (mk_a 3) (mk_b 4) == 7)
";
    let mixed_ir = native(mixed_order_source);
    for (name, callee) in [("a", "b"), ("b", "a")] {
        let header = mixed_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        assert!(header.contains("readonly nocapture"), "{name}: {header}");
        let body = definition(&mixed_ir, name);
        assert!(
            body.lines().any(|line| line.contains("musttail")
                && line.contains(&format!("@tz.fn.Main.{callee}("))),
            "{name}:\n{body}"
        );
    }
    let mixed_module = tsuzuri::analyze(mixed_order_source).unwrap();
    let mixed_report = tsuzuri::driver::run_tests(
        &mixed_module,
        &tsuzuri::driver::TestOptions {
            target: tsuzuri::driver::Target::Native,
            optimization: 0,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        mixed_report.results[0].failure.is_none(),
        "{mixed_report:?}"
    );

    // Short-circuit `||` boolean mutual pair where `emit_tail` does not descend into RHS (no self
    // tail call in RHS) must keep `readonly nocapture` and avoid staging copies.
    let sc_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         def rec sc_a :: i64 -> own Flat -> bool
         def and sc_b :: i64 -> own Flat -> bool
         fn rec sc_a n f = n == 0 || sc_b (n - 1) ({ f with n = f.n + 1 })
         and sc_b n f = n == 0 || sc_a (n - 1) f",
    );
    for name in ["sc_a", "sc_b"] {
        let header = sc_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        assert!(header.contains("readonly nocapture"), "{name}: {header}");
        assert!(!definition(&sc_ir, name).contains("musttail"));
    }

    // One-sided write + swap: `os_a` updates `x` and forwards `y`, `os_b` swaps `y` and `x`.
    // Both positions stay allowed in Step 1 and propagate in Step 2 so both emit `musttail`.
    let os_ir = native(
        "record Flat { pad: [i64; 10], n: i64 }
         def rec os_a :: i64 -> own Flat -> own Flat -> i64
         def and os_b :: i64 -> own Flat -> own Flat -> i64
         fn rec os_a n x y = if n == 0 then x.n + y.n else os_b (n - 1) ({ x with n = x.n + 1 }) y
         and os_b n x y = if n == 0 then x.n + y.n else os_a (n - 1) y x",
    );
    for (name, callee) in [("os_a", "os_b"), ("os_b", "os_a")] {
        let header = os_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        assert!(!header.contains("readonly"), "{name}: {header}");
        let body = definition(&os_ir, name);
        assert!(
            body.lines().any(|line| line.contains("musttail")
                && line.contains(&format!("@tz.fn.Main.{callee}("))),
            "{name}:\n{body}"
        );
    }

    // Partial-pruning 3-arg variant: `(pa3, 1)`/`(pc3, 1)` is pruned because `pa3 -> pb3` swaps
    // `A` and `B`, so `pa3 -> pc3` cannot become `musttail` and `%arg3` (`C`) stays `readonly`.
    let pa3_ir = native(
        "record A { pad: [i64; 10], x: i64 }
         record B { pad: [i64; 10], y: i64 }
         record C { pad: [i64; 10], z: i64 }
         def rec pa3 :: i64 -> own A -> own B -> own C -> i64
         def and pb3 :: i64 -> own B -> own A -> own C -> i64
         def and pc3 :: i64 -> own A -> own B -> own C -> i64
         fn rec pa3 n x y z =
             if n == 0 then x.x + y.y + z.z
             elif n < 0 then pc3 n ({ x with x = x.x + 1 }) y ({ z with z = z.z + 1 })
             else pb3 (n - 1) y x z
         and pb3 n y x z =
             if n == 0 then x.x + y.y + z.z
             else pa3 (n - 1) x y z
         and pc3 n x y z =
             if n == 0 then x.x + y.y + z.z
             else pa3 (n - 1) x y z",
    );
    for name in ["pa3", "pb3", "pc3"] {
        let header = pa3_ir
            .lines()
            .find(|line| {
                line.starts_with("define ") && line.contains(&format!("@tz.fn.Main.{name}("))
            })
            .unwrap();
        let arg3 = header.split(',').nth(3).unwrap();
        assert!(arg3.contains("readonly nocapture"), "{name}: {header}");
    }
    for (name, callee) in [("pa3", "pb3"), ("pb3", "pa3")] {
        let body = definition(&pa3_ir, name);
        assert!(
            body.lines().any(|line| line.contains("musttail")
                && line.contains(&format!("@tz.fn.Main.{callee}("))),
            "{name}:\n{body}"
        );
    }
}

#[test]
fn ga59_musttail_ir_passes_clang_verification_on_six_targets() {
    let ir = native(GA59_FLAT_REPRO);
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for target in [
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "x86_64-pc-windows-gnu",
        "aarch64-apple-darwin",
    ] {
        let mut child = std::process::Command::new(&clang)
            .args([
                "-x",
                "ir",
                "-target",
                target,
                "-Wno-override-module",
                "-S",
                "-o",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
                "-",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn clang");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(ir.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "clang rejected GA59 IR for {target}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
