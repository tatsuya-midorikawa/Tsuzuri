//! A21: contract lines (`@requires`, `@ensures`, `@old`): syntax, weaving, purity, the modes and
//! the run-time checks. Expected values are written by hand from the rules of the ticket.

use std::path::{Path, PathBuf};
use std::process::Command;

use tsuzuri::check::contracts::{ContractMode, ContractShape};
use tsuzuri::check::{CheckedModule, TypedExprKind};
use tsuzuri::syntax::{ContractKind, Edition};
use tsuzuri::{analyze, analyze_modules_with_contracts, llvm, parser};

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";

const CLAMP: &str = "def clamp :: i64 -> i64 -> i64 -> i64 = \\lo hi x ->\n    @requires lo <= hi\n    @ensures \\r -> lo <= r && r <= hi\n    if x < lo then lo elif x > hi then hi else x\n";

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

fn rejects(source: &str, code: &str, kind: Option<&str>) -> tsuzuri::diagnostic::Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    if let Some(kind) = kind {
        assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
    }
    error
}

fn function<'a>(module: &'a CheckedModule, name: &str) -> &'a tsuzuri::check::CheckedFunction {
    module
        .functions
        .iter()
        .find(|function| function.qualified_name() == name)
        .unwrap_or_else(|| panic!("no function {name}"))
}

#[test]
fn parses_requires_and_ensures_on_lambda_and_fn_bodies() {
    let source = format!(
        "{CLAMP}def twice :: i64 -> i64\nfn twice x =\n    @requires x > 0\n    x * 2\n\
         def nested :: i64 -> i64 -> i64 = \\a -> \\b ->\n    @ensures \\_ -> a < b\n    a + b\n\
         def answer :: i64 =\n    @ensures \\value -> value == 42\n    42\n{MAIN}"
    );
    let program = parser::parse(&source).unwrap();
    let find = |name: &str| {
        program
            .functions
            .iter()
            .find(|function| function.name.text == name)
            .unwrap()
    };
    let clamp = find("clamp");
    let kinds: Vec<_> = clamp.contracts.iter().map(|clause| clause.kind).collect();
    assert_eq!(kinds, [ContractKind::Requires, ContractKind::Ensures]);
    assert_eq!(clamp.contracts[0].text, "lo <= hi");
    assert_eq!(clamp.contracts[1].binder.as_ref().unwrap().text, "r");
    assert_eq!(clamp.contracts[1].text, "lo <= r && r <= hi");
    assert_eq!(
        &source[clamp.contracts[0].span.start..clamp.contracts[0].span.end],
        "@requires lo <= hi"
    );
    assert_eq!(find("twice").contracts.len(), 1);
    assert_eq!(
        find("nested").contracts[0].binder.as_ref().unwrap().text,
        "_"
    );
    assert_eq!(find("answer").contracts.len(), 1);
    accepts(&source);
}

#[test]
fn keeps_requires_as_an_identifier() {
    accepts(&format!(
        "def ensures :: i64 -> i64 = \\requires -> requires + 1\n\
         def f :: i64 -> i64 = \\x ->\n    let requires = x\n    ensures requires\n{MAIN}"
    ));
}

#[test]
fn gd86_contracts_pre_evaluate_computed_consts_and_respect_const_params() {
    for mode in [ContractMode::Check, ContractMode::Off] {
        for (label, mods) in [
            (
                "repro2_requires",
                vec![(
                    "Main.tz",
                    "const LEN: i64 = 2 + 2\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K\ndef f :: i64 -> i64 = \\x ->\n    @requires (k::<LEN> x) > 0\n    x + 1\nDebug.print (f 1)",
                )],
            ),
            (
                "V7_ensures",
                vec![(
                    "Main.tz",
                    "const LEN: i64 = 2 + 2\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K\ndef f :: i64 -> i64 = \\x ->\n    @ensures \\r -> (k::<LEN> r) > 0\n    x + 1\nDebug.print (f 1)",
                )],
            ),
            (
                "A1_scoped_const_param",
                vec![
                    ("Lib.tz", "const A: i64 = 3\n"),
                    (
                        "Main.tz",
                        "const N: i64 = Lib.A + 1\ndef k<const K: i64> :: i64 -> i64\nfn k x = x + K\ndef f<const N: i64> :: i64 -> i64\nfn f x =\n    @requires (k::<N> x) > 0\n    x + N\nDebug.print (f::<2> 1 + N)",
                    ),
                ],
            ),
        ] {
            analyze_modules_with_contracts(&mods, mode)
                .unwrap_or_else(|e| panic!("{label} mode={mode:?}:\n{e:?}"));
        }
    }
}

#[test]
fn rejects_misplaced_contract_lines() {
    let misplaced = Some("contract_misplaced");
    let error = rejects(
        &format!("def f :: i64 -> i64 = \\x -> @requires x > 0\n    x\n{MAIN}"),
        "E1033",
        misplaced,
    );
    assert_eq!(error.span.start, "def f :: i64 -> i64 = \\x -> ".len());
    rejects(
        &format!("def f :: i64 -> i64 = \\x ->\n    let y = x\n    @requires x > 0\n    y\n{MAIN}"),
        "E1033",
        misplaced,
    );
    let block_err = rejects(
        &format!("def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    {{ x }}\n{MAIN}"),
        "E1033",
        misplaced,
    );
    assert_eq!(
        block_err.message,
        "contract lines cannot be written before a '{ }' block body"
    );
    assert_eq!(
        block_err.help.as_deref(),
        Some(
            "remove the braces and write the statements as indented lines, or put the block in parentheses"
        )
    );
    for body in [
        "def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    { let a = x; a + 6 }\n",
        "def f :: i64 -> unit = \\x ->\n    @requires x > 0\n    { }\n",
        "record Point { x: i64, y: i64 }\ndef f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    { match p.y with | 2 -> 7 | _ -> 0 }\n",
        "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { { p with x = 7 } }\n",
        "def f :: Maybe<i64> -> Maybe<i64> = \\m ->\n    @requires Maybe.is_some (ref m)\n    { let! a = m; return a + 1 }\n",
        "def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    { let a = x; a } + 6\n",
    ] {
        let src = format!("{body}{MAIN}");
        let err = rejects(&src, "E1033", misplaced);
        assert_eq!(
            err.message, "contract lines cannot be written before a '{ }' block body",
            "{body}"
        );
        assert_eq!(&src[err.span.start..err.span.end], "{", "{body}");
    }
    for body in [
        "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @requires p.y > 0\n        { p with x = 7 }\n",
        "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @requires p.y > 0 { p with x = 7 }\n",
    ] {
        let src = format!("{body}{MAIN}");
        let err = rejects(&src, "E1033", misplaced);
        assert!(
            err.message
                .starts_with("a contract line must start a function body"),
            "{body}: {}",
            err.message
        );
    }
    let malformed = tsuzuri::analyze(
        "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with }\n0\n",
    )
    .unwrap_err();
    assert_eq!(malformed.code, "E0002", "{}", malformed.message);
    rejects(
        &format!("def f :: i64 -> i64 = \\x -> x\ndef g :: i64 = f (@requires 1 > 0)\n{MAIN}"),
        "E1033",
        misplaced,
    );
    rejects(
        &format!("test \"t\" =\n    @requires 1 > 0\n    assert true\n{MAIN}"),
        "E1033",
        misplaced,
    );
    rejects(
        &format!(
            "def f :: i64 -> i64 = \\x ->\n    let g = \\y ->\n        @requires y > 0\n        y\n    g x\n{MAIN}"
        ),
        "E1033",
        misplaced,
    );
    // Review of #64: an instance method takes no contract lines; the lines are not attached to
    // the function declared before the instance either.
    for method in [
        "    fn eq left right =\n        @requires left.key >= 0\n        left.key == right.key\n",
        "    fn eq left right = \\l r ->\n        @requires l >= 0\n        l == r\n",
    ] {
        let error = rejects(
            &format!(
                "record Keyed {{ key: i64 }}\ndef before :: i64 -> i64 = \\x -> x\ninstance Eq<Keyed> {{\n{method}    fn ne left right = left.key != right.key\n}}\n{MAIN}"
            ),
            "E1033",
            misplaced,
        );
        assert!(
            error
                .message
                .starts_with("contract lines are for 'def' functions"),
            "{}",
            error.message
        );
    }
    // Other names after `@` keep their old error.
    rejects(
        &format!("def f :: i64 -> i64 = \\x -> @serialize x\n{MAIN}"),
        "E0002",
        None,
    );
}

#[test]
fn rejects_contract_on_const_and_bad_result_lambdas() {
    rejects(
        &format!("const def k :: i64 -> i64 = \\n ->\n    @requires n >= 0\n    n\n{MAIN}"),
        "E1033",
        Some("contract_on_const"),
    );
    for line in [
        "@ensures x > 0",
        "@ensures \\(a, b) -> a > 0",
        "@ensures r -> r > 0",
    ] {
        rejects(
            &format!("def f :: i64 -> i64 = \\x ->\n    {line}\n    x\n{MAIN}"),
            "E1033",
            Some("contract_result_lambda"),
        );
    }
    rejects(
        &format!("def g :: ref i64 -> ref i64 = \\x ->\n    @ensures \\r -> true\n    x\n{MAIN}"),
        "E1033",
        Some("contract_ensures_reference_result"),
    );
    let many: String = (0..33)
        .map(|i| format!("    @requires x > {i}\n"))
        .collect();
    rejects(
        &format!("def f :: i64 -> i64 = \\x ->\n{many}    x\n{MAIN}"),
        "E1017",
        Some("contract_line_limit"),
    );
}

#[test]
fn formats_contract_lines_and_round_trips() {
    let source =
        "def f :: i64 -> i64 = \\x ->\n    @requires   x>0\n    @ensures \\r ->   r>x\n    x+1\n";
    let first =
        tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        first.formatted,
        "def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    @ensures \\r -> r > x\n    x + 1\n"
    );
    let second = tsuzuri::formatter::format_source(
        "Main.tz",
        &first.formatted,
        tsuzuri::syntax::SourceKind::Code,
    )
    .unwrap();
    assert_eq!(first.formatted, second.formatted);
    let rec_src = "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @ensures \\r -> r.x == 7\n    { p   with x=7 }\n";
    let rec_first =
        tsuzuri::formatter::format_source("Main.tz", rec_src, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        rec_first.formatted,
        "record Point { x: i64, y: i64 }\ndef f :: Point -> Point = \\p ->\n    @ensures \\r -> r.x == 7\n    { p with x = 7 }\n"
    );
    let rec_second = tsuzuri::formatter::format_source(
        "Main.tz",
        &rec_first.formatted,
        tsuzuri::syntax::SourceKind::Code,
    )
    .unwrap();
    assert_eq!(rec_first.formatted, rec_second.formatted);
}

#[test]
fn weaves_requires_before_and_ensures_after_the_body() {
    let module = accepts(&format!("{CLAMP}{MAIN}"));
    let clamp = function(&module, "Main.clamp");
    assert_eq!(
        clamp.contracts,
        ContractShape {
            requires: 1,
            olds: 0,
            ensures: 1
        }
    );
    let TypedExprKind::Block { bindings, result } = &clamp.body.kind else {
        panic!("a woven body is a block");
    };
    assert_eq!(bindings.len(), 3);
    assert_eq!(bindings[1].0.name, "$contract.result");
    assert!(matches!(result.kind, TypedExprKind::Local(id) if id == bindings[1].0.id));
    let requires_only = accepts(&format!(
        "def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    x + 1\n{MAIN}"
    ));
    let f = function(&requires_only, "Main.f");
    let TypedExprKind::Block { bindings, result } = &f.body.kind else {
        panic!("a woven body is a block");
    };
    assert_eq!(bindings.len(), 1);
    // The body itself is the block's result: it stays in tail position.
    assert!(
        !matches!(result.kind, TypedExprKind::Local(_)),
        "{result:?}"
    );
}

#[test]
fn ensures_names_alias_the_one_result() {
    accepts(&format!(
        "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r > x\n    @ensures \\value -> value == x + 1\n    x + 1\n{MAIN}"
    ));
}

#[test]
fn contract_not_bool_is_rejected() {
    let source = format!("def f :: i64 -> i64 = \\x ->\n    @requires x\n    x\n{MAIN}");
    let error = rejects(&source, "E1033", Some("contract_not_bool"));
    assert_eq!(&source[error.span.start..error.span.end], "x");
    assert!(
        error.message.contains("but this is 'i64'"),
        "{}",
        error.message
    );
}

#[test]
fn ownership_rules_apply_inside_contracts() {
    rejects(
        &format!(
            "def take :: own string -> string = \\s ->\n    @ensures \\r -> s.length > 0\n    s\n{MAIN}"
        ),
        "E1012",
        None,
    );
}

#[test]
fn generic_functions_carry_contracts_into_every_instance() {
    let module = accepts(&format!(
        "def count :: ref ['a] -> i64 = \\xs ->\n    @requires xs.length > 0\n    xs.length\n\
         def use :: unit -> i64 = \\() -> count [1, 2] + count [\"a\"]\n{MAIN}"
    ));
    let instances: Vec<_> = module
        .functions
        .iter()
        .filter(|function| function.name.starts_with("count"))
        .collect();
    assert!(instances.len() >= 2);
    assert!(
        instances
            .iter()
            .all(|function| function.contracts.requires == 1)
    );
}

#[test]
fn contract_impure_is_rejected() {
    let impure = Some("contract_impure");
    let error = rejects(
        &format!(
            "def noisy :: i64 -> bool = \\x ->\n    Debug.print (ref \"checking\")\n    x > 0\n\
             def f :: i64 -> i64 = \\x ->\n    @requires noisy x\n    x\n{MAIN}"
        ),
        "E1033",
        impure,
    );
    assert!(
        error
            .message
            .starts_with("a contract must be pure: it prints debug output (through 'Main.noisy'"),
        "{}",
        error.message
    );
    rejects(
        &format!(
            "extern \"abs\" def c_abs :: i32 -> i32\n\
             def f :: i32 -> i32 = \\x ->\n    @requires c_abs x > 0i32\n    x\n{MAIN}"
        ),
        "E1033",
        impure,
    );
    rejects(
        &format!(
            "def f :: i64 -> i64 = \\x ->\n    @requires (\\y -> {{ Debug.print (ref y); y > 0 }}) x\n    x\n{MAIN}"
        ),
        "E1033",
        impure,
    );
    rejects(
        &format!(
            "def f :: (i64 -> bool) -> i64 -> i64 = \\p x ->\n    @requires p x\n    x\n{MAIN}"
        ),
        "E1033",
        impure,
    );
    // A pure function that is not declared `pure def`, allocation and traps are allowed.
    accepts(&format!(
        "def positive :: i64 -> bool = \\x -> x > 0\n\
         def f :: ref [i64] -> i64 -> i64 = \\xs i ->\n    @requires positive i && xs[i] > 0 && (Array.init 2 (\\k -> k)).length == 2\n    xs[i]\n{MAIN}"
    ));
}

/// Review of #64: the recorded text of a contract line keeps string literals as written and
/// makes only the space between tokens one space.
#[test]
fn contract_text_keeps_string_literals() {
    let source = "def f :: string -> i64 = \\text ->\n    @requires text == \"a  b\" ||\n        text.length   >  3\n    text.length\n";
    let program = parser::parse(source).unwrap();
    let clause = &program.functions[0].contracts[0];
    assert_eq!(clause.text, "text == \"a  b\" || text.length > 3");
    let single = parser::parse(&source.replace("a  b", "a b")).unwrap();
    assert_ne!(single.functions[0].contracts[0].text, clause.text);
}

/// Review of #64: the operand of `@old` is evaluated on entry in `check` and not at all in
/// `off`, so it must be pure like the conditions.
#[test]
fn old_operands_must_be_pure() {
    rejects(
        &format!(
            "def noisy :: i64 -> i64 = \\x ->\n    Debug.print (ref \"checking\")\n    x\n\
             def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == @old (noisy x)\n    x\n{MAIN}"
        ),
        "E1033",
        Some("contract_impure"),
    );
    accepts(&format!(
        "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == @old (x * 2) / 2\n    x\n{MAIN}"
    ));
}

/// Review of #64: a contract line may read mutable arguments but not change them, or the value
/// it returns: `check` and `off` would compute differently.
#[test]
fn contract_lines_cannot_write_to_the_call() {
    let writes = Some("contract_writes");
    let helper =
        "def touch :: ref mut [i64..] -> bool = \\xs ->\n    Array.write 0 7 xs\n    true\n";
    let error = rejects(
        &format!(
            "{helper}def f :: ref mut [i64..] -> i64 = \\xs ->\n    @requires touch xs\n    xs.length\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    assert!(
        error
            .message
            .starts_with("a contract line cannot change the data"),
        "{}",
        error.message
    );
    rejects(
        &format!(
            "{helper}def f :: ref mut [i64..] -> i64 = \\xs ->\n    @ensures \\r -> touch xs && r >= 0\n    xs.length\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    // Round 2 of the review: a local that holds the argument's reference writes to it too.
    rejects(
        &format!(
            "def set :: ref mut i64 -> unit = \\p ->\n    @ensures \\_ -> {{ let q = p; deref q = 7; true }}\n    ()\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    rejects(
        &format!(
            "def poke :: ref mut i64 -> bool = \\p ->\n    deref p = 1\n    true\ndef set :: ref mut i64 -> unit = \\p ->\n    @ensures \\_ -> {{ let q = p; let r = q; poke r }}\n    ()\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    // Reading a mutable argument, and changing data of the condition's own, are allowed.
    accepts(&format!(
        "{helper}def f :: ref mut [i64..] -> i64 = \\xs ->\n    @requires xs.length > 0 && Array.sum xs >= 0\n    @ensures \\r -> {{ let mut copy = [1, 2]; touch (ref mut copy[0..]) }} && r >= 0\n    xs.length\n{MAIN}"
    ));
}

/// Review 3 of #64: a reference that a conditional, a `match` or a block computes, and an
/// exclusive reference in a record that a call receives, may write to the call as well.
#[test]
fn contract_lines_cannot_write_through_computed_or_nested_references() {
    let writes = Some("contract_writes");
    let poke = "def poke :: ref mut i64 -> bool = \\p ->\n    deref p = 1\n    true\n";
    for condition in [
        "poke (if b then p else p)",
        "poke (match b with | true -> p | false -> p)",
        "poke ({ let n = 1; p })",
        "{ deref (if b then p else p) = 7; true }",
    ] {
        rejects(
            &format!(
                "{poke}def set :: bool -> ref mut i64 -> unit = \\b p ->\n    @ensures \\_ -> {condition}\n    ()\n{MAIN}"
            ),
            "E1033",
            writes,
        );
    }
    let counter = "record Counter {r} { value: ref mut {r} i64, step: i64 }\n\
                   def touch :: own Counter -> bool = \\c ->\n    deref c.value = 5\n    true\n";
    let error = rejects(
        &format!(
            "{counter}def f :: own Counter -> i64 = \\c ->\n    @requires touch c\n    0\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    assert!(
        error.message.contains("exclusive reference"),
        "{}",
        error.message
    );
    rejects(
        &format!(
            "{counter}def bump :: Counter -> bool = \\c ->\n    deref c.value = deref c.value + c.step\n    true\n\
             def f :: own Counter -> i64 = \\c ->\n    @requires {{ let d = c; bump d }}\n    0\n{MAIN}"
        ),
        "E1033",
        writes,
    );
    // A `pure` callee cannot write through what it receives, and a shared reference to the
    // record cannot change the data of its exclusive field (E1014); a condition-local
    // reference is the condition's own.
    accepts(&format!(
        "{counter}pure def read :: Counter -> i64 = \\c -> deref c.value + c.step\n\
         def peek :: ref Counter -> i64 = \\c -> deref c.value\n\
         def f :: own Counter -> bool -> i64 = \\c b ->\n    @requires read c >= 0 && peek (ref c) >= 0\n    @ensures \\r -> {{ let mut x = 1; let mut y = 2; poke (if b then ref mut x else ref mut y) }} && r >= 0\n    0\n{poke}{MAIN}"
    ));
}

/// Review 4 of #64: a pipeline passes its value as a call does, and a reference that an assignment
/// stores in the condition's own storage (a local, a field of a local record, the target of a local
/// reference) may write to the call as a binding does.
#[test]
fn contract_lines_cannot_write_through_pipelines_or_assigned_references() {
    let writes = Some("contract_writes");
    let counter = "record Counter {r} { value: ref mut {r} i64, step: i64 }\n\
                   def touch :: own Counter -> bool = \\c ->\n    deref c.value = 5\n    true\n\
                   def nudge :: i64 -> own Counter -> bool = \\n c ->\n    deref c.value = n\n    true\n";
    for condition in ["c |> touch", "c |> nudge 2"] {
        rejects(
            &format!(
                "{counter}def f :: own Counter -> i64 = \\c ->\n    @requires {condition}\n    0\n{MAIN}"
            ),
            "E1033",
            writes,
        );
    }
    let set = |condition: &str| {
        format!(
            "record Holder {{r}} {{ value: ref mut {{r}} i64 }}\n\
             def set :: ref mut i64 -> unit = \\p ->\n    @ensures \\_ -> {condition}\n    ()\n{MAIN}"
        )
    };
    for condition in [
        "{ let mut n = 0; let mut q = ref mut n; q = p; deref q = 7; true }",
        "{ let mut n = 0; let mut slot = ref mut n; { let q = &mut slot; deref q = p }; deref slot = 7; true }",
        "{ let mut n = 0; let mut slot = ref mut n; let q = &mut slot; deref q = p; deref (deref q) = 7; true }",
    ] {
        rejects(&set(condition), "E1033", writes);
    }
    // Edition 2027 assigns the fields of a mutable record.
    let source = set(
        "{ let mut n = 0; let mut h = Holder { value: ref mut n }; h.value = p; deref h.value = 7; true }",
    );
    let error = tsuzuri::analyze_with_edition(&source, Edition::E2027).expect_err(&source);
    assert_eq!(
        (error.code, error.kind),
        ("E1033", writes),
        "{}",
        error.message
    );
    // A reference to the condition's own data stays its own.
    accepts(&format!(
        "def set :: ref mut i64 -> unit = \\_p ->\n    @ensures \\_ -> {{ let mut n = 0; let mut m = 1; let mut q = ref mut n; q = ref mut m; deref q = 7; true }}\n    ()\n{MAIN}"
    ));
}

/// Review 4 of #64: the contract lines of a generic function are checked before specialization
/// too, in `check` and in `off`, so a function that no program calls cannot hide an impure line or
/// a write. What only an instance resolves (a class method) is checked in each instance.
#[test]
fn uncalled_generic_functions_check_their_contract_lines() {
    let poke = "def poke :: ref mut i64 -> bool = \\p ->\n    deref p = 1\n    true\n";
    for (source, kind) in [
        (
            format!(
                "def f :: 'a -> unit = \\_x ->\n    @requires {{ Debug.print (ref \"checking\"); true }}\n    ()\n{MAIN}"
            ),
            "contract_impure",
        ),
        (
            format!(
                "{poke}def w :: 'a -> ref mut i64 -> unit = \\_x p ->\n    @requires poke p\n    ()\n{MAIN}"
            ),
            "contract_writes",
        ),
    ] {
        for mode in [ContractMode::Check, ContractMode::Off] {
            let error = analyze_modules_with_contracts(&[("Main.tz", &source)], mode)
                .expect_err(&source)
                .first()
                .unwrap();
            assert_eq!(error.code, "E1033", "{source}\n{}", error.message);
            assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
        }
    }
    accepts(&format!(
        "def ordered :: Ord<'a> => 'a -> 'a -> 'a = \\lo hi ->\n    @requires lo <= hi\n    @ensures \\r -> r >= lo\n    hi\n{MAIN}"
    ));
}

/// Review 4 of #64: a helper that calls a function value that the analysis cannot follow (a field
/// of its argument) is not pure, unless the value has a `pure` function type.
#[test]
fn contracts_reject_helpers_that_call_unknown_function_values() {
    rejects(
        &format!(
            "record Callback {{ call: i64 -> bool }}\n\
             def invoke :: ref Callback -> i64 -> bool = \\cb x -> cb.call x\n\
             def f :: ref Callback -> i64 -> i64 = \\cb x ->\n    @requires invoke cb x\n    x\n{MAIN}"
        ),
        "E1033",
        Some("contract_impure"),
    );
    accepts(&format!(
        "record Callback {{ call: pure (i64 -> bool) }}\n\
         def invoke :: ref Callback -> i64 -> bool = \\cb x -> cb.call x\n\
         def f :: ref Callback -> i64 -> i64 = \\cb x ->\n    @requires invoke cb x && cb.call x && (x |> cb.call)\n    x\n{MAIN}"
    ));
}

/// Review 5 of #64: the contract lines of a lambda that the function returns (a later call stage
/// of a `pure def`) would run when the function is called, so they are `E1033`; nested lambdas
/// that become the function's parameters keep their lines.
#[test]
fn contract_lines_of_returned_lambdas_are_rejected() {
    for source in [
        "pure def make :: i64 -> (i64 -> i64) = \\a -> \\b ->\n    @requires a > 0\n    b\n",
        "pure def make :: i64 -> (i64 -> i64) = \\a -> \\b ->\n    @requires b > 0\n    b\n",
        "pure def make :: i64 -> (i64 -> i64)\nfn make a = \\b ->\n    @ensures \\r -> r > a\n    a + b\n",
    ] {
        let error = rejects(
            &format!("{source}{MAIN}"),
            "E1033",
            Some("contract_misplaced"),
        );
        assert!(error.message.contains("returns"), "{}", error.message);
    }
    for source in [
        "def make :: i64 -> (i64 -> i64) = \\a -> \\b ->\n    @requires a > 0\n    b\n",
        "pure def add :: i64 -> i64 -> i64 = \\a -> \\b ->\n    @requires a > 0\n    a + b\n",
        "pure def make :: i64 -> (i64 -> i64) = \\a ->\n    @requires a > 0\n    \\b -> a + b\n",
        "def make :: i64 -> (i64 -> i64)\nfn make a = \\b ->\n    @requires a > 0\n    a + b\n",
    ] {
        accepts(&format!("{source}{MAIN}"));
    }
}

/// GC36: contract lines that only read a borrowed value whose type has a user `Drop` do not drop
/// it and are accepted.
#[test]
fn contract_lines_accept_borrowed_reads_of_droppable_values() {
    for drop_body in ["assert (g.level >= 0)", "()"] {
        tsuzuri::analyze_current(&format!(
            "record Guard {{ level: i64 }}\n\
             instance Drop<Guard> {{\n    fn drop g = {drop_body}\n}}\n\
             pure def level :: ref Guard -> i64 = \\g -> g.level\n\
             def read_direct :: ref Guard -> i64 = \\g ->\n\
                 @requires g.level >= 0\n\
                 @ensures \\r -> r == g.level\n\
                 g.level\n\
             def read_via_pure :: ref Guard -> i64 = \\g ->\n\
                 @requires level g >= 0\n\
                 level g\n\
             {MAIN}"
        ))
        .unwrap_or_else(|e| panic!("{drop_body}: {}: {}", e.code, e.message));
    }
}

/// GC35: std higher-order callbacks taken by `own` do not pollute contract purity even when the
/// program defines a trapping user `Drop`.
#[test]
fn contract_lines_accept_std_callbacks_when_user_drop_exists() {
    tsuzuri::analyze_current(&format!(
        "record Lease {{ taken: i64, returned: i64 }}\n\
         instance Drop<Lease> {{\n    fn drop lease = assert (lease.taken == lease.returned)\n}}\n\
         def check_slice :: ref [i64] -> i64 = \\xs ->\n\
             @requires Array.forall (\\x -> x > 0) xs\n\
             @ensures \\r -> r == Array.fold (\\n x -> n + x) 0 xs\n\
             Array.fold (\\n x -> n + x) 0 xs\n\
         {MAIN}"
    ))
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

/// Review 3 of #64: the 32 contract lines of a function may take more than 255 `@old` values;
/// the woven body is laid out by counts that do not wrap, in `check` and in `off`.
#[test]
fn more_than_255_old_values() {
    let olds = ["@old (x)"; 10].join(" + ");
    let mut source = String::from("def f :: i64 -> i64 = \\x ->\n");
    for _ in 0..4 {
        source.push_str("    @requires x >= 0\n");
    }
    for _ in 0..28 {
        source.push_str(&format!("    @ensures \\r -> r == {olds} - 9 * x\n"));
    }
    source.push_str("    x\ndef use :: unit -> i64 = \\() -> f 3\n");
    source.push_str(MAIN);
    let module = analyze_modules_with_contracts(&[("Main.tz", &source)], ContractMode::Check)
        .unwrap_or_else(|errors| panic!("{:?}", errors.first().map(|e| e.message.clone())));
    let shape = function(&module, "Main.f").contracts;
    assert_eq!((shape.requires, shape.olds, shape.ensures), (4, 280, 28));
    llvm::emit(&module, llvm::Entry::Library).unwrap();
    let plain = without_contract_lines(&source);
    let emit = |text: &str| {
        let module = analyze_modules_with_contracts(&[("Main.tz", text)], ContractMode::Off)
            .unwrap_or_else(|errors| panic!("{:?}", errors.first().map(|e| e.message.clone())));
        llvm::emit(&module, llvm::Entry::Library).unwrap()
    };
    assert_eq!(emit(&source), emit(&plain));
}

/// Review of #64, round 2: `@old` is resolved where the checker reads an argument without
/// `expression` (a qualified call) and inside a computation.
#[test]
fn old_values_reach_call_arguments_and_computations() {
    accepts(&format!(
        "def grow :: i64 -> i64 = \\x ->\n    @ensures \\r -> Int.max (@old (x)) 0 <= r || r < 0\n    @ensures \\r -> {{ let m = Maybe {{ return @old (x) + 1 }}; Maybe.or 0 m == r }}\n    x + 1\n{MAIN}"
    ));
}

/// The functions of `off_ir_equals_the_ir_without_contract_lines`, each with contract lines.
const CONTRACTED: &str = "record Point { x: i64, y: i64 }\n\
def sum :: ref [i64] -> i64 = \\xs ->\n    @requires xs.length >= 0\n    @ensures \\r -> r == r\n    Array.sum xs\n\
def shout :: own string -> string = \\s ->\n    @requires s.length > 0\n    $\"{s}!\"\n\
def norm :: Point -> i64 = \\p ->\n    @ensures \\r -> r >= 0\n    Int.abs p.x + Int.abs p.y\n\
def first :: ref ['a] -> i64 = \\xs ->\n    @requires xs.length > 0\n    xs.length\n\
def bump :: ref mut [i64..] -> unit = \\xs ->\n    @requires xs.length > 0\n    Array.write 0 (xs[0] + 1) xs\n\
def rec down :: i64 -> i64 = \\n ->\n    @requires n >= 0\n    if n == 0 then 0 else down (n - 1)\n\
@cpu [\"avx2\"]\ndef scaled :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == x * 3\n    x * 3\n\
export def exported :: i64 -> i64 = \\x ->\n    @requires x != 0\n    @ensures \\r -> r != 0\n    x\n\
def lambda_body :: i64 -> i64 = \\x ->\n    @requires x >= 0\n    let f = \\y -> y + x\n    f 1\n\
def move_x :: Point -> Point = \\p ->\n    @requires p.y > -10\n    { p with x = 7 }\n\
def use :: unit -> i64 = \\() ->\n    let xs = [1, 2, 3]\n    sum xs + norm (Point { x: 1, y: -2 }) + (move_x (Point { x: 1, y: 2 })).x + first [\"a\"] + first [1] + down 3 + scaled 2 + exported 1 + lambda_body 4\n";

/// `source` with every contract line replaced by a comment of its length, so every other span
/// stays where it was.
fn without_contract_lines(source: &str) -> String {
    source
        .split_inclusive('\n')
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("@requires") || trimmed.starts_with("@ensures") {
                let body = line.trim_end_matches('\n');
                let indent = body.len() - trimmed.trim_end_matches('\n').len();
                format!(
                    "{}//{}{}",
                    &body[..indent],
                    " ".repeat(body.len() - indent - 2),
                    if line.ends_with('\n') { "\n" } else { "" }
                )
            } else {
                line.to_owned()
            }
        })
        .collect()
}

#[test]
fn off_ir_equals_the_ir_without_contract_lines() {
    let source = format!("{CONTRACTED}{MAIN}");
    let plain = without_contract_lines(&source);
    assert_eq!(plain.len(), source.len());
    let emit = |text: &str, mode| {
        let module = analyze_modules_with_contracts(&[("Main.tz", text)], mode)
            .unwrap_or_else(|errors| panic!("{:?}", errors.first().map(|e| e.message.clone())));
        llvm::emit(&module, llvm::Entry::Library).unwrap()
    };
    let off = emit(&source, ContractMode::Off);
    assert_eq!(off, emit(&plain, ContractMode::Off));
    assert_eq!(off, emit(&plain, ContractMode::Check));
    assert!(!off.contains("$requires") && !off.contains("$ensures"));
}

#[test]
fn off_checks_the_woven_form_first() {
    let source = format!(
        "def take :: own string -> string = \\s ->\n    @ensures \\r -> s.length > 0\n    s\n{MAIN}"
    );
    let error = analyze_modules_with_contracts(&[("Main.tz", &source)], ContractMode::Off)
        .expect_err("the woven form is checked in off too");
    assert_eq!(error.first().unwrap().code, "E1012");
}

#[test]
fn check_ir_has_the_contract_calls_and_is_deterministic() {
    let source = format!("{CLAMP}def use :: unit -> i64 = \\() -> clamp 0 10 5\n{MAIN}");
    let emit = || {
        let module =
            analyze_modules_with_contracts(&[("Main.tz", &source)], ContractMode::Check).unwrap();
        llvm::emit(&module, llvm::Entry::Library).unwrap()
    };
    let first = emit();
    assert!(first.contains("@tz.builtin.$requires") && first.contains("@tz.builtin.$ensures"));
    assert_eq!(first, emit());
    assert_eq!(
        first
            .matches("define internal i8 @tz.builtin.$requires")
            .count(),
        1
    );
}

#[test]
fn old_is_hoisted_before_the_body() {
    let source = format!(
        "def bump :: ref mut [i64..] -> i64 -> unit = \\xs v ->\n    @ensures \\_ -> xs[0] == v && @old (xs[0]) != v\n    Array.write 0 v xs\n{MAIN}"
    );
    let module = accepts(&source);
    let bump = function(&module, "Main.bump");
    assert_eq!(bump.contracts.olds, 1);
    rejects(
        &format!(
            "def f :: ref [i64] -> i64 = \\xs ->\n    @ensures \\r -> r == (@old (xs)).length\n    xs.length\n{MAIN}"
        ),
        "E1033",
        Some("contract_old_not_copy"),
    );
    rejects(
        &format!(
            "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r > @old (@old (x))\n    x + 1\n{MAIN}"
        ),
        "E1033",
        Some("contract_old_nested"),
    );
    rejects(
        &format!(
            "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r > @old (r)\n    x + 1\n{MAIN}"
        ),
        "E1033",
        Some("contract_old_operand"),
    );
    rejects(
        &format!("def f :: i64 -> i64 = \\x ->\n    @requires @old (x) > 0\n    x\n{MAIN}"),
        "E1033",
        Some("contract_old_misplaced"),
    );
    rejects(
        &format!("def f :: i64 -> i64 = \\x ->\n    @old (x)\n{MAIN}"),
        "E1033",
        Some("contract_old_misplaced"),
    );
}

fn project(name: &str, source: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("tsuzuri-contracts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Main.tz"), source).unwrap();
    root
}

fn tsuzuri(arguments: &[&str], root: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(arguments)
        .arg(root)
        .output()
        .unwrap()
}

const BROKEN: &str = "def bad :: i64 -> i64 = \\x ->\n    @ensures \\r -> r > x\n    x - 1\n\
def checked :: i64 -> i64 = \\x ->\n    @requires x > 0\n    x\n\
def main :: unit -> i32 = \\() -> (bad 3 + checked 1) as i32\n";

#[test]
fn default_modes_follow_the_command() {
    let root = project("modes", BROKEN);
    let ir = root.join("out.ll");
    assert!(
        tsuzuri(
            &["build", "--emit", "llvm", "-o", ir.to_str().unwrap()],
            &root
        )
        .status
        .success()
    );
    assert!(!std::fs::read_to_string(&ir).unwrap().contains("$ensures"));
    assert!(
        tsuzuri(
            &[
                "build",
                "--contracts",
                "check",
                "--emit",
                "llvm",
                "-o",
                ir.to_str().unwrap()
            ],
            &root
        )
        .status
        .success()
    );
    assert!(std::fs::read_to_string(&ir).unwrap().contains("$ensures"));
    let run = tsuzuri(&["run"], &root);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("trap: contract ensures failed at"));
    let off = tsuzuri(&["run", "--contracts", "off"], &root);
    let stderr = String::from_utf8_lossy(&off.stderr);
    assert!(stderr.contains("program exited with code 3"), "{stderr}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn run_reports_the_contract_line_as_e2005() {
    let root = project("json", BROKEN);
    let run = tsuzuri(&["run", "--json"], &root);
    let stderr = String::from_utf8_lossy(&run.stderr);
    let line = stderr
        .lines()
        .find(|line| line.contains("\"E2005\""))
        .unwrap_or_else(|| panic!("{stderr}"));
    let diagnostic: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(diagnostic["kind"], "contract_ensures");
    assert_eq!(diagnostic["span"]["line"], 2);
    assert_eq!(diagnostic["span"]["column"], 5);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn test_runner_prints_the_contract_trap_line() {
    let root = project(
        "runner",
        "def bad :: i64 -> i64 = \\x ->\n    @ensures \\r -> r > x\n    x - 1\n\ntest \"bad\" = assert (bad 3 == 2)\n",
    );
    let test = tsuzuri(&["test"], &root);
    let stdout = String::from_utf8_lossy(&test.stdout);
    assert!(!test.status.success());
    assert!(
        stdout.contains("trap: contract ensures failed at"),
        "{stdout}"
    );
    assert!(stdout.contains("Main.tz:2:5"), "{stdout}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn rejects_contracts_where_a_command_takes_none() {
    let root = project("cli", BROKEN);
    for (arguments, message) in [
        (
            &["doc", "--contracts", "check"][..],
            "--contracts is only valid with build, run, test, or check",
        ),
        (
            &["build", "--contracts", "test"][..],
            "--contracts test is only valid with test",
        ),
        (
            &["build", "--contracts", "maybe"][..],
            "unknown contract mode 'maybe'",
        ),
    ] {
        let output = tsuzuri(arguments, &root);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn requires_keeps_the_self_tail_call() {
    // Ten million frames would exhaust the stack if `@requires` broke the tail call.
    let root = project(
        "tail",
        "def rec down :: i64 -> i64 -> i64 = \\n acc ->\n    @requires n >= 0\n    if n == 0 then acc else down (n - 1) (acc + 1)\n\
         def main :: unit -> i32 = \\() -> (down 10000000 0 - 10000000) as i32\n",
    );
    let run = tsuzuri(&["run", "-O0"], &root);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn b11_early_return_checks_ensures_and_runs_on_fast_backend() {
    let broken_early = project(
        "b11-ensures-fail",
        "def bad_early :: i64 -> i64 = \\x ->\n    @ensures \\r -> r >= 0\n    if x < 0 then return x\n    x\ndef main :: unit -> i32 = \\() -> bad_early (-3) as i32\n",
    );
    let run = tsuzuri(&["run", "--contracts", "check"], &broken_early);
    assert!(!run.status.success());
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("trap: contract ensures failed at"),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(broken_early);

    let valid_early = project(
        "b11-ensures-fast",
        "def abs_early :: i64 -> string -> i64 = \\x label ->\n    @ensures \\r -> r >= label.length\n    let local = label + \"!\"\n    if x < 0 then return (-x) + local.length\n    x + local.length\ndef main :: unit -> i32 = \\() -> (abs_early (-10) \"ok\" - 13) as i32\n",
    );
    let ok = tsuzuri(&["run", "--contracts", "check"], &valid_early);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let _ = std::fs::remove_dir_all(valid_early);

    // `--contracts test` supports early `return` (passing and failing `@ensures`), and skips
    // const-generic functions whose const parameters do not appear in the runtime signature (`W1009`).
    let test_early = project(
        "b11-contracts-test-pass",
        "def clamp_nonneg :: i64 -> i64 = \\x ->\n    @ensures \\r -> r >= 0\n    if x < 0 then return 0\n    x\ndef add_const<const N: i64> :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == x + N\n    x + N\n",
    );
    let test_ok = tsuzuri(&["test", "--contracts", "test"], &test_early);
    assert!(
        test_ok.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test_ok.stdout),
        String::from_utf8_lossy(&test_ok.stderr)
    );
    assert!(
        String::from_utf8_lossy(&test_ok.stderr).contains("W1009"),
        "expected W1009 for add_const<const N: i64>, got:\n{}",
        String::from_utf8_lossy(&test_ok.stderr)
    );
    let _ = std::fs::remove_dir_all(test_early);

    let test_early_fail = project(
        "b11-contracts-test-fail",
        "def bad_clamp :: i64 -> i64 = \\x ->\n    @ensures \\r -> r >= 0\n    if x < 0 then return x\n    x\n",
    );
    let test_fail = tsuzuri(&["test", "--contracts", "test"], &test_early_fail);
    assert!(!test_fail.status.success());
    let _ = std::fs::remove_dir_all(test_early_fail);
}

#[test]
fn gc63_ensures_body_opens_its_own_scope_for_early_return() {
    let look_up = project(
        "gc63-look-up",
        "def at :: i64 -> ref Vec<i64> -> i64 = \\index list -> list[index]\n\
         def look_up :: Maybe<i64> -> (i64 -> ref Vec<i64> -> i64) -> i64 = \\index f ->\n    \
             @ensures \\result -> result >= -1\n    \
             f (match index with | Some i -> i | None -> return -1) (ref (Vec.of_array [10, 20, 30]))\n\
         def main :: unit -> i32 = \\() ->\n    \
             do! IO.puts $\"Some 1: {look_up (Some 1) at}\"\n    \
             do! IO.puts $\"None: {look_up None at}\"\n    \
             0\n",
    );
    let run_job = project(
        "gc63-run-job",
        "record Job { id: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }\n\
         instance Drop<Job> {\n    fn drop job = do! IO.puts $\"  free {job.id}\"\n}\n\
         def job :: i64 -> Job = \\id -> Job { id: id, a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8 }\n\
         def start :: own Job -> i64 -> i64 = \\job n -> job.id + n\n\
         def run_job :: Maybe<i64> -> i64 = \\given ->\n    \
             @ensures \\result -> result > 0\n    \
             start (job 5) (match given with | Some n -> n | None -> return 9)\n\
         def main :: unit -> i32 = \\() ->\n    \
             do! IO.puts $\"Some 1: {run_job (Some 1)}\"\n    \
             do! IO.puts $\"None: {run_job None}\"\n    \
             0\n",
    );
    for opt in ["-O0", "-O1", "-O2", "-O3"] {
        let out = tsuzuri(&["run", opt], &look_up);
        assert!(
            out.status.success(),
            "look_up {opt}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "Some 1: 20\nNone: -1\n",
            "look_up {opt}"
        );
        let job_out = tsuzuri(&["run", opt], &run_job);
        assert!(
            job_out.status.success(),
            "run_job {opt}:\n{}",
            String::from_utf8_lossy(&job_out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&job_out.stdout),
            "  free 5\nSome 1: 6\n  free 5\nNone: 9\n",
            "run_job {opt}"
        );
    }
    let broken = project(
        "gc63-ensures-fail",
        "def at :: i64 -> ref Vec<i64> -> i64 = \\index list -> list[index]\n\
         def look_up :: Maybe<i64> -> (i64 -> ref Vec<i64> -> i64) -> i64 = \\index f ->\n    \
             @ensures \\result -> result >= 0\n    \
             f (match index with | Some i -> i | None -> return -1) (ref (Vec.of_array [10, 20, 30]))\n\
         def main :: unit -> i32 = \\() ->\n    \
             do! IO.puts $\"{look_up None at}\"\n    \
             0\n",
    );
    let fail = tsuzuri(&["run", "-O3"], &broken);
    assert!(!fail.status.success());
    assert!(
        String::from_utf8_lossy(&fail.stderr).contains("trap: contract ensures failed"),
        "{}",
        String::from_utf8_lossy(&fail.stderr)
    );
    let _ = std::fs::remove_dir_all(look_up);
    let _ = std::fs::remove_dir_all(run_job);
    let _ = std::fs::remove_dir_all(broken);
}

#[test]
fn gd80_ensures_after_early_return_keeps_bounds_checks() {
    let modes: &[&[&str]] = &[
        &["run", "--contracts", "check", "-O0"],
        &["run", "--contracts", "check", "-O1"],
        &["run", "--contracts", "check", "-O3"],
        &["run", "--contracts", "check", "-O0", "--backend", "fast"],
    ];
    let trap_cases: &[(&str, &str, &str, &str)] = &[
        (
            "route1",
            "def choose :: i64 -> i64 = \\n ->\n    @ensures \\out -> [7, 8, 9, 11][out] == 7\n    if n > 50 then return n\n    0\nDebug.print (choose 1)\nDebug.print (choose 77)\n",
            "0\n",
            "Main.tz:2:22",
        ),
        (
            "route2",
            "def at :: [i64] -> i64 -> i64 = \\xs mut i ->\n    @requires xs.length >= 3\n    @ensures \\_ -> xs[i] != 123456\n    if i > 100 then return 0\n    i = 0\n    xs[i]\nDebug.print (at [4, 5, 6] 5)\nDebug.print (at [4, 5, 6] 101)\n",
            "4\n",
            "Main.tz:3:20",
        ),
        (
            "route3",
            "@inline(never)\ndef read :: i64 -> i32\nfn read k = [7, 8, 9, 11][k]\ndef choose :: i64 -> i64 = \\n ->\n    @ensures \\out -> read out == 7\n    if n > 50 then return n\n    0\nDebug.print (choose 1)\nDebug.print (choose 77)\n",
            "0\n",
            "Main.tz:3:13",
        ),
        (
            "route4_items",
            "@inline(never)\ndef opaque :: i64 -> i64\nfn opaque x = x\ndef items :: bool -> [i64] = \\early ->\n    @ensures \\r -> r[2] != 123456\n    [1, 2, (if early then return [9] else 3)]\nDebug.print (items (opaque 1 == 1)).length\n",
            "",
            "Main.tz:5:20",
        ),
        (
            "route4_boxed",
            "record Box { xs: [i64], n: i64 }\n@inline(never)\ndef opaque :: i64 -> i64\nfn opaque x = x\ndef boxed :: bool -> Box = \\early ->\n    @ensures \\r -> r.xs[2] != 123456\n    Box { xs: [1, 2, 3], n: (if early then return Box { xs: [9], n: 0 } else 3) }\nDebug.print (boxed (opaque 1 == 1)).xs.length\n",
            "",
            "Main.tz:6:20",
        ),
        (
            "route4_slot",
            "@inline(never)\ndef opaque :: i64 -> i64\nfn opaque x = x\ndef slot :: [i64] -> i64 -> i64 -> i64 = \\xs m h ->\n    @requires m >= 0 && m < xs.length\n    @ensures \\r -> xs[r] != 123456\n    (if h > 100 then return h else h) &&& m\nDebug.print (slot (new [i64](opaque 4, \\i -> i)) (opaque 3) 101)\n",
            "",
            "Main.tz:6:20",
        ),
        (
            "route4_visit",
            "@inline(never)\ndef opaque :: i64 -> i64\nfn opaque x = x\ndef visit :: [i64] -> i64 -> unit = \\xs i ->\n    @ensures \\_ -> xs[i] != 123456\n    assert ((if i > 100 then return () else true) && i >= 0 && i < xs.length)\nvisit (new [i64](opaque 4, \\i -> i)) (opaque 101)\nDebug.print 5\n",
            "",
            "Main.tz:5:20",
        ),
    ];
    for &(name, source, expected_prefix, expected_loc) in trap_cases {
        let dir = project(&format!("gd80-{name}"), source);
        for args in modes {
            let out = tsuzuri(args, &dir);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{name} {args:?}: expected exit 1, got {:?}, stderr={stderr}",
                out.status
            );
            assert!(
                stderr.starts_with(expected_prefix)
                    && stderr.contains("trap: index out of bounds at ")
                    && stderr.contains(expected_loc),
                "{name} {args:?}: expected prefix {expected_prefix:?}, bounds trap, and {expected_loc:?}, got {stderr:?}"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    let ok_source = r"def v1 :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] >= 7
    if n > 50 then return 3
    0
def v2 :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] >= 7
    if n >= 0 && n < 4 then return n
    0
def v3 :: i64 -> i64 = \n ->
    @ensures \out -> if out >= 0 && out < 4 then [7, 8, 9, 11][out] >= 7 else true
    if n > 50 then return n
    0
def v4 :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] >= 7
    let clamp = \x -> if x > 3 then return 3 else x
    (clamp n) &&& 3
def v5 :: [i64] -> i64 -> i64 = \xs mut i ->
    @requires xs.length >= 3
    @ensures \_ -> xs[i] >= 0
    if i > 100 then
        i = 1
        return 0
    i = 0
    xs[i]
def v6 :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] >= 7
    n &&& 3
def v7 :: [i64] -> i64 -> i64 -> i64 = \xs m h ->
    @requires m >= 0 && m < xs.length
    @ensures \r -> xs[r] >= 0
    (if h > 100 then return 0 else h) &&& m
def v8 :: bool -> [i64] = \early ->
    @ensures \r -> r[2] >= 0
    [1, 2, (if early then return [7, 8, 9] else 3)]
Debug.print (v1 1)
Debug.print (v1 77)
Debug.print (v2 1)
Debug.print (v2 77)
Debug.print (v3 1)
Debug.print (v3 77)
Debug.print (v4 1)
Debug.print (v4 77)
Debug.print (v5 [4, 5, 6] 5)
Debug.print (v5 [4, 5, 6] 101)
Debug.print (v6 1)
Debug.print (v6 77)
Debug.print (v7 [1, 2, 3, 4] 3 5)
Debug.print (v7 [1, 2, 3, 4] 3 101)
Debug.print (v8 false)[0]
Debug.print (v8 true)[0]
";
    let ok_dir = project("gd80-v1-v8", ok_source);
    let expected_out = "0\n3\n1\n0\n0\n77\n1\n3\n4\n0\n1\n1\n1\n0\n1\n7\n";
    for args in modes {
        let out = tsuzuri(args, &ok_dir);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "v1..v8 {args:?} failed: {stderr}");
        assert_eq!(stderr, expected_out, "v1..v8 {args:?}");
    }
    let _ = std::fs::remove_dir_all(ok_dir);
}

#[test]
fn gc97_function_result_early_return_keeps_ensures_check() {
    let modes: &[&[&str]] = &[
        &["run"],
        &["run", "-O0"],
        &["run", "-O1"],
        &["run", "-O3"],
        &["run", "-O0", "--backend", "fast"],
    ];
    let cases = [
        (
            "scaler",
            "\
def scaler :: i32 -> pure (i32 -> i32) = \\k ->
    @ensures \\f -> f 0 == 0
    if k == 0 then return (\\x -> x + 1)
    \\x -> k * x

def main :: unit -> i32 = \\() -> (scaler 0) 1 - 2
",
        ),
        (
            "unused_result",
            "\
def check_arg :: i32 -> pure (i32 -> i32) = \\n ->
    @ensures \\_ -> n < 50
    if n >= 50 then return (\\x -> x)
    \\x -> x + 1

def main :: unit -> i32 = \\() -> (check_arg 60) 0
",
        ),
        (
            "in_for",
            "\
def from_for :: i32 -> pure (i32 -> i32) = \\n ->
    @ensures \\f -> f 0 == 0
    for i in 0 ..< 2 do
        if i == n then return (\\x -> x + 1)
    \\x -> x

def main :: unit -> i32 = \\() -> (from_for 0) 0
",
        ),
        (
            "in_let",
            "\
def from_let :: i32 -> pure (i32 -> i32) = \\n ->
    @ensures \\f -> f 0 == 0
    let step = if n < 1 then return (\\x -> x + 1) else n
    \\x -> x * step

def main :: unit -> i32 = \\() -> (from_let 0) 0
",
        ),
        (
            "named_fn",
            "\
def same :: i32 -> i32 = \\x -> x + 1

def pick :: i32 -> pure (i32 -> i32) = \\k ->
    @ensures \\f -> f 0 == 0
    if k == 0 then return same
    \\x -> x * k

def main :: unit -> i32 = \\() -> (pick 0) 0
",
        ),
    ];
    for (name, source) in cases {
        let dir = project(&format!("gc97-{name}"), source);
        for args in modes {
            let out = tsuzuri(args, &dir);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{name} {args:?}: expected trap exit 1, got {:?}, stderr={stderr}",
                out.status
            );
            assert!(
                stderr.contains("trap: contract ensures failed"),
                "{name} {args:?}: expected ensures trap, got {stderr:?}"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn gd92_accepts_contract_lines_before_a_record_update() {
    let prefix = "record Point { x: i64, y: i64 }\n\
                  def same :: Point -> Point = \\p -> p\n\
                  def getx :: Point -> i64 = \\p -> p.x\n\
                  const BASE: Point = Point { x: 1, y: 2 }\n";
    for (source, expected_contracts) in [
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with x: 7 }\n",
            1,
        ),
        (
            "def f :: Point -> i64 -> Point = \\p y ->\n    @requires y > 0\n    { p with x = 7, y, }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with\n        x = 7;\n        y = 8\n    }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { same p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { { p with y = 5 } with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { match p.y with | 2 -> p | _ -> same p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    { p with x = 7 } |> getx\n",
            1,
        ),
        (
            "def f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    { p with x = 7 }\n    |> getx\n",
            1,
        ),
        (
            "def f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    { p with x = 7 }.x\n",
            1,
        ),
        (
            "def f :: Point -> Point\nfn f p =\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> i64\nfn f p =\n    @requires p.y > 0\n    { p with x = 7 } |> getx\n",
            1,
        ),
        (
            "def f :: i64 -> Point -> Point = \\_x -> \\p ->\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point =\n    @ensures \\r -> r.x == 7\n    { BASE with x = 7 }\n",
            1,
        ),
        (
            "pure def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "private def rec f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "def f :: 'a -> Point -> Point = \\_a p ->\n    @requires p.y > 0\n    { p with x = 7 }\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    ({ p with x = 7 })\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    let q = { p with x = 7 }\n    q\n",
            1,
        ),
        (
            "def f :: Point -> Point = \\p ->\n    @requires p.y > 0\n    let k = 7\n    { p with x = k }\n",
            1,
        ),
        (
            "def f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    ({ let a = p.x; a + 6 })\n",
            1,
        ),
        (
            "def f :: Point -> i64 = \\p ->\n    @requires p.y > 0\n    ({ let a = p.x; a } + 6)\n",
            1,
        ),
    ] {
        let full = format!("{prefix}{source}{MAIN}");
        accepts(&full);
        let parsed = tsuzuri::parser::parse(&full).expect(&full);
        let f = parsed
            .functions
            .iter()
            .find(|f| f.name.text == "f")
            .expect(&full);
        assert_eq!(f.contracts.len(), expected_contracts, "{full}");
    }

    let ok_src = "record Point { x: i64, y: i64 }\n\
                  def without :: Point -> Point = \\p ->\n    { p with x: 7 }\n\
                  def with_contract :: Point -> Point = \\p ->\n    @ensures \\r -> r.x == 7\n    { p with x: 7 }\n\
                  Debug.print ((without (Point { x: 1, y: 2 })).x)\n\
                  Debug.print ((with_contract (Point { x: 1, y: 2 })).x)\n";
    let ok_dir = project("gd92-ok", ok_src);
    for args in [
        &["run", "-O0"][..],
        &["run", "-O3"][..],
        &["run", "-O0", "--backend", "fast"][..],
        &["run", "--contracts", "off"][..],
    ] {
        let out = tsuzuri(args, &ok_dir);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {stderr}");
        assert!(out.stdout.is_empty(), "{args:?}: {:?}", out.stdout);
        assert_eq!(stderr, "7\n7\n", "{args:?}");
    }
    let _ = std::fs::remove_dir_all(ok_dir);

    let fail_src = "record Point { x: i64, y: i64 }\n\
                    def with_contract :: Point -> Point = \\p ->\n    @ensures \\r -> r.x == 7\n    { p with x: 8 }\n\
                    Debug.print ((with_contract (Point { x: 1, y: 2 })).x)\n";
    let fail_dir = project("gd92-fail", fail_src);
    let out = tsuzuri(&["run", "-O0"], &fail_dir);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("trap: contract ensures failed at"),
        "{stderr:?}"
    );
    let _ = std::fs::remove_dir_all(fail_dir);
}

const GD03_PATTERN_PARAMS: &str = "\
def second :: i32 -> i32 -> i32 = \\_ x ->
    @requires x > 0i32
    @ensures \\r -> r > 0i32
    x

def seven :: unit -> i32 = \\() ->
    @ensures \\r -> r == 7i32
    7i32

def next :: i32 -> i32 = \\(x: i32) ->
    @requires x < 2147483647i32
    @ensures \\r -> r > x
    x + 1i32

def width :: (i32 * i32) -> i32 = \\(w, h) ->
    @requires h != 0i32
    @ensures \\r -> r == @old (w)
    w

def main :: unit -> i32 = \\() -> width (3i32, 0i32)
";

#[test]
fn contract_lines_work_with_pattern_parameters() {
    // 1. check passes with no warnings, including record destructuring.
    let root = project("gd03-patterns", GD03_PATTERN_PARAMS);
    let check = tsuzuri(&["check"], &root);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(check.status.success(), "{stderr}");
    assert!(stderr.is_empty(), "unexpected warnings:\n{stderr}");

    // 2. run traps at the @requires line of `width`.
    let run = tsuzuri(&["run"], &root);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("trap: contract requires failed at") && stderr.contains("Main.tz:16:5"),
        "{stderr}"
    );

    // 3. test --contracts test runs second/next/width and uses numbered parameter name for seven.
    let test = tsuzuri(&["test", "--contracts", "test"], &root);
    let test_out = format!(
        "{}{}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
    assert!(test.status.success(), "{test_out}");
    assert!(test_out.contains("contract second"), "{test_out}");
    assert!(test_out.contains("contract next"), "{test_out}");
    assert!(test_out.contains("contract width"), "{test_out}");
    assert!(
        test_out.contains("parameter 1 has type 'unit'") && !test_out.contains("$lambda"),
        "{test_out}"
    );

    // 4. prove proves all 4 functions when z3 is installed.
    if Command::new("z3").arg("--version").output().is_ok() {
        let prove = tsuzuri(&["prove"], &root);
        let stdout = String::from_utf8_lossy(&prove.stdout);
        let stderr = String::from_utf8_lossy(&prove.stderr);
        assert!(prove.status.success(), "{stdout}{stderr}");
        assert_eq!(
            stdout, "proved Main.second\nproved Main.seven\nproved Main.next\nproved Main.width\n",
            "{stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(root);

    // 5. Record destructuring is accepted without warnings.
    let rec_src = "\
record Size { w: i32, h: i32 }
def area :: Size -> i32 = \\{ w, h } ->
    @requires w >= 0i32 && h >= 0i32
    @ensures \\r -> r >= 0i32
    w * h
def main :: unit -> i32 = \\() -> area (Size { w: 2i32, h: 3i32 })
";
    let rec = accepts(rec_src);
    assert!(rec.warnings.is_empty(), "{:?}", rec.warnings);

    // 6. Guarded lambda, brace body, and returned lambda remain E1033.
    let guarded = "\
def f :: i32 -> i32 = \\x when x > 0i32 ->
    @requires x < 10i32
    x
def main :: unit -> i32 = \\() -> f 1i32
";
    rejects(guarded, "E1033", Some("contract_misplaced"));

    let brace = "\
def f :: (i32 * i32) -> i32 = \\(a, b) ->
    @requires a > 0i32
    { a + b }
def main :: unit -> i32 = \\() -> f (1i32, 2i32)
";
    rejects(brace, "E1033", Some("contract_misplaced"));

    let returned = "\
pure def f :: (i32 * i32) -> (i32 -> i32) = \\(a, b) -> \\c ->
    @requires a > 0i32
    a + b + c
def main :: unit -> i32 = \\() -> f (1i32, 2i32) 3i32
";
    let err = rejects(returned, "E1033", Some("contract_misplaced"));
    assert!(
        err.message.contains("lambda that the function returns"),
        "{}",
        err.message
    );

    // 7. Unused binding in neither contract nor body still emits W1001.
    let unused_src = "\
def f :: (i32 * i32) -> i32 = \\(w, h) ->
    @requires w > 0i32
    w
def main :: unit -> i32 = \\() -> f (1i32, 2i32)
";
    let unused_mod = accepts(unused_src);
    assert!(
        unused_mod
            .warnings
            .iter()
            .any(|w| w.code == "W1001" && w.message.contains("'h'")),
        "{:?}",
        unused_mod.warnings
    );

    // 8. Moving a field in the body and reading the parameter directly in @ensures gives E1012
    //    recommending @old (...).
    let moved_src = "\
def first_name :: own (string * i64) -> string = \\(name, size) ->
    @ensures \\_ -> size >= 0
    name
def main :: unit -> i32 = \\() -> 0i32
";
    let err = rejects(moved_src, "E1012", Some("use_after_move"));
    assert!(
        err.message.contains("contract line") && err.help.as_deref().unwrap_or("").contains("@old"),
        "{} / {:?}",
        err.message,
        err.help
    );

    // 9. LSP rename of `w` in `width` updates declaration, `@ensures`, and body (3 edits).
    let root = project("gd03-rename", GD03_PATTERN_PARAMS);
    let root = root.canonicalize().unwrap();
    let uri = tsuzuri::lsp::file_uri(&root.join("Main.tz")).unwrap();
    let offset = GD03_PATTERN_PARAMS.find("\\(w, h)").unwrap() + 2;
    let prefix = &GD03_PATTERN_PARAMS[..offset];
    let line = prefix.matches('\n').count();
    let character = prefix
        .rsplit_once('\n')
        .map_or(prefix, |(_, rest)| rest)
        .encode_utf16()
        .count();
    let mut input = Vec::new();
    for message in [
        serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"rootUri": tsuzuri::lsp::file_uri(&root)}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "languageId": "tsuzuri", "version": 1, "text": GD03_PATTERN_PARAMS}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "textDocument/rename", "params": {"textDocument": {"uri": uri}, "position": {"line": line, "character": character}, "newName": "wide"}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
        serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    ] {
        tsuzuri::lsp::write_message(&mut input, &message).unwrap();
    }
    let mut output = Vec::new();
    assert_eq!(
        tsuzuri::lsp::serve(std::io::Cursor::new(input), &mut output, Vec::new()),
        0
    );
    let mut cursor = std::io::Cursor::new(output);
    let mut rename_response = None;
    while let Some(message) = tsuzuri::lsp::read_message(&mut cursor).unwrap() {
        let message = message.unwrap();
        if message.get("id") == Some(&serde_json::json!(1)) {
            rename_response = Some(message);
        }
    }
    let rename_response = rename_response.expect("missing rename response");
    let edits = rename_response["result"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("{rename_response}"));
    assert_eq!(edits.len(), 3, "{edits:?}");
    let lines: Vec<_> = edits
        .iter()
        .map(|e| e["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert!(
        lines.contains(&14) && lines.contains(&16) && lines.contains(&17),
        "{edits:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn gd03_contract_local_shadowing_does_not_borrow_moved_parameter() {
    let source = "\
def f :: own (string * i64) -> string = \\(name, size) ->
    @ensures \\_ -> { let name = \"ok\"; name.length == 2 }
    let _ = size
    name

def main :: unit -> i32 = \\() -> if (f (\"hello\", 5)).length == 5 then 0i32 else 1i32
";
    let root = project("gd03-shadow", source);
    let check = tsuzuri(&["check"], &root);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(check.status.success(), "{stderr}");
    let run = tsuzuri(&["run"], &root);
    let run_err = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{run_err}");
    let _ = std::fs::remove_dir_all(root);

    let active_src = "\
def (|Above|_|) :: i64 -> i64 -> bool = \\limit n -> n > limit
def check_above :: (i64 * i64) -> i64 = \\(limit, value) ->
    @requires (match value with | Above (limit + 0) -> true | _ -> false)
    value
def main :: unit -> i32 = \\() -> if check_above (3, 5) == 5 then 0i32 else 1i32
";
    let root = project("gd03-active-arg", active_src);
    let check = tsuzuri(&["check"], &root);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(check.status.success(), "{stderr}");
    let run = tsuzuri(&["run"], &root);
    let run_err = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{run_err}");
    let _ = std::fs::remove_dir_all(root);
}
