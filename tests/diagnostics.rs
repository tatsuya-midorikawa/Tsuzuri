use tsuzuri::check::{Type, TypeContext, TypedExprKind};
use tsuzuri::diagnostic::{
    Diagnostic, DiagnosticKind, DiagnosticSet, MAX_REPORTED_ERRORS, MAX_UNIQUE_DIAGNOSTICS, Span,
};
use tsuzuri::{
    analyze, analyze_all, analyze_modules, analyze_modules_all, analyze_modules_with_std_all,
    lexer, llvm, parser,
};

fn errors(source: &str) -> DiagnosticSet {
    let first = analyze_all(source).expect_err(source);
    assert_eq!(first, analyze_all(source).unwrap_err(), "{source}");
    assert!(!first.is_empty());
    assert_eq!(analyze(source).unwrap_err(), first.diagnostics[0]);
    first
}

fn codes(source: &str) -> Vec<&'static str> {
    let set = errors(source);
    assert!(
        set.diagnostics
            .iter()
            .all(|diagnostic| !diagnostic.message.contains("erroneous")),
        "{source}\n{set:?}"
    );
    set.diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn collects_function_errors_in_source_order_without_changing_legacy_api() {
    let source = "def z :: i64\nfn z = true\ndef a :: i64\nfn a = \"text\"\n";
    let set = errors(source);
    assert_eq!(set.diagnostics.len(), 2);
    assert!(
        set.diagnostics
            .iter()
            .all(|d| d.code == "E1003" && d.span.source == Some(0))
    );
    assert!(set.diagnostics[0].span.start < set.diagnostics[1].span.start);
    assert_eq!(set.omitted, 0);
    assert!(!set.omitted_is_lower_bound);
    let set = errors("fn a() -> i64 { true }\nfn b() -> i64 { false }");
    assert_eq!(set.diagnostics.len(), 2);
}

#[test]
fn recovers_independent_type_errors_within_one_function() {
    let cases: &[(&str, &[&str])] = &[
        (
            "fn f() -> i64 { let a: i64 = true; let b: bool = 1; 0 }",
            &["E1003", "E1003"],
        ),
        (
            "fn f() -> i64 { missing_one + missing_two }",
            &["E1002", "E1002"],
        ),
        (
            "fn f() -> i64 { if true then missing_one else missing_two }",
            &["E1002", "E1002"],
        ),
        (
            "def add :: i64 -> i64 -> i64\nfn add x y = x + y\ndef f :: i64\nfn f = add missing true",
            &["E1002", "E1003"],
        ),
        (
            "def add :: i64 -> i64 -> i64\nfn add x y = x + y\ndef f :: i64\nfn f = add (true 1) false",
            &["E1005", "E1003"],
        ),
        (
            "fn f() -> i64 { let l = [m0, m1, m2]; 0 }",
            &["E1002", "E1002", "E1002"],
        ),
        (
            "fn f() -> i64 { let values: [i64] = [true, false]; 0 }",
            &["E1003", "E1003"],
        ),
        ("missing_one + missing_two", &["E1002", "E1002"]),
        (
            "def bad :: Missing -> i64\nfn bad x = x\ndef caller :: i64\nfn caller = { let a = bad 1; let b: i64 = true; 0 }",
            &["E1004", "E1003"],
        ),
        (
            "fn f() -> i64 { let x: Missing = 1; let y: i64 = true; 0 }",
            &["E1004", "E1003"],
        ),
        (
            "fn f() -> i64 { let x: Missing = missing; let y: i64 = true; 0 }",
            &["E1004", "E1002", "E1003"],
        ),
        (
            "fn f() -> i64 { let x = match 1 with | 0 -> missing_one | _ -> missing_two; 0 }",
            &["E1002", "E1002"],
        ),
        (
            "fn f() -> i64 { missing_one(missing_two) }",
            &["E1002", "E1002"],
        ),
        (
            "fn f() -> i64 { missing_one |> missing_two }",
            &["E1002", "E1002"],
        ),
        ("fn f() -> i64 { 1 missing }", &["E1005", "E1002"]),
        ("fn f() -> i64 { missing |> 1 }", &["E1002", "E1005"]),
        (
            "fn f() -> i64 { let x = missing; let v = []; 0 }",
            &["E1002", "E1004"],
        ),
    ];
    for &(source, expected) in cases {
        assert_eq!(codes(source), expected, "{source}");
    }
    let set = errors("fn f() -> i64 { missing_one + missing_two }");
    assert_eq!(set.diagnostics[0].message, "unknown value 'missing_one'");
    assert_eq!(set.diagnostics[1].message, "unknown value 'missing_two'");
}

#[test]
fn recovery_does_not_report_cascades() {
    for (source, code) in [
        (
            "fn f() -> i64 { let x = missing; let y = x + 1; let z = y.field; x }",
            "E1002",
        ),
        (
            "fn f() -> i64 { let x = missing; if x then 1 else x }",
            "E1002",
        ),
        (
            "fn f() -> i64 { let x = missing; match x with | Some y -> y | None -> 0 }",
            "E1002",
        ),
        ("fn f() -> i64 { let g = y -> missing; g 1 }", "E1002"),
        ("fn f() -> i64 { let x: Missing = 1; x + 1 }", "E1004"),
        (
            "fn f() -> i64 { let values: [[i64]] = [true, []]; 0 }",
            "E1003",
        ),
        (
            "fn f() -> i64 { let values: [[i64]] = [missing, []]; 0 }",
            "E1002",
        ),
        ("fn f() -> [i64] { if true then missing else [] }", "E1002"),
        ("fn f() -> i64 { let v = [missing, []]; 0 }", "E1002"),
        (
            "fn f() -> i64 { let v = if true then missing else []; 0 }",
            "E1002",
        ),
        ("fn f() -> i64 { let x: Missing = []; 0 }", "E1004"),
        (
            "fn f() -> i64 { let v = [missing, \\x -> x.name]; 0 }",
            "E1002",
        ),
        (
            "fn f() -> i64 { let x = match 1 with | 0 -> missing | _ -> []; 0 }",
            "E1002",
        ),
        ("fn f() -> i64 { missing_fn (\\x -> x.name) }", "E1002"),
        ("fn f() -> i64 { missing_fn (Some []) }", "E1002"),
        ("fn f() -> i64 { missing_fn (1, \\x -> x.name) }", "E1002"),
        (
            "fn f() -> i64 { missing_fn 300000000000000000000 }",
            "E1002",
        ),
        ("fn f() -> i64 { missing_fn &[] }", "E1002"),
    ] {
        assert_eq!(codes(source), [code], "{source}");
    }
}

#[test]
fn recovery_restores_scopes_after_a_failed_construct() {
    let source = "fn f() -> i64 { let r = match (1il, 2il) with | (y, true) -> y | _ -> 0; y }";
    assert_eq!(codes(source), ["E1003", "E1002"]);
    let set = errors(source);
    assert_eq!(set.diagnostics[1].message, "unknown value 'y'");
}

#[test]
fn recovery_limits_match_the_existing_caps() {
    let values = (0..62)
        .map(|index| format!("missing{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let set = errors(&format!("fn f() -> i64 {{ let values = [{values}]; 0 }}"));
    assert_eq!(set.diagnostics.len(), MAX_REPORTED_ERRORS);
    assert_eq!(set.omitted, 12);
    assert!(!set.omitted_is_lower_bound);
    assert_eq!(
        set.omission_note().as_deref(),
        Some("12 more errors not shown")
    );

    let bindings: String = (0..11)
        .map(|group| {
            let values = (0..100)
                .map(|index| format!("missing{}", group * 100 + index))
                .collect::<Vec<_>>()
                .join(", ");
            format!("let values{group} = [{values}]; ")
        })
        .collect();
    let set = errors(&format!("fn f() -> i64 {{ {bindings}0 }}"));
    assert_eq!(set.diagnostics.len(), MAX_REPORTED_ERRORS);
    assert_eq!(set.omitted, MAX_UNIQUE_DIAGNOSTICS - MAX_REPORTED_ERRORS);
    assert!(set.omitted_is_lower_bound);
    assert_eq!(
        set.omission_note().as_deref(),
        Some("at least 950 more errors not shown")
    );
}

#[test]
fn recovery_keeps_stack_depth_bounded() {
    let nested = format!("{}missing{}", "(".repeat(100), ")".repeat(100));
    let source = format!("fn f() -> i64 {{ let a = {nested}; let b: bool = 1; 0 }}");
    assert_eq!(codes(&source), ["E1002", "E1003"]);
    let nested = (0..=100)
        .map(|index| format!("missing{index}"))
        .collect::<Vec<_>>()
        .join(" + ");
    let set = errors(&format!("fn f() -> i64 {{ {nested} }}"));
    assert_eq!(set.diagnostics.len(), MAX_REPORTED_ERRORS);
    assert_eq!(set.omitted, 51);
    assert!(!set.omitted_is_lower_bound);
}

const CONSUME: &str = "def consume :: string -> unit\nfn consume s = ()\n";
const MIXED_ERRORS: &str = "def consume :: own string -> unit\nfn consume s = ()\ndef f :: i64\nfn f = { let a = missing_one; let s = \"x\"; consume s; consume s; let b = missing_two; 0 }";

#[test]
fn recovers_ownership_errors_on_distinct_roots() {
    for (body, expected) in [
        (
            "let s = \"a\"; let t = \"b\"; consume s; consume s; consume t; consume t",
            &["E1012", "E1012"][..],
        ),
        (
            "let s = \"a\"; consume s; consume s; consume s",
            &["E1012"][..],
        ),
        (
            "let s = \"a\"; let r = &s; consume s; r; let t = \"b\"; consume t; consume t",
            &["E1014", "E1012"][..],
        ),
        (
            "let s = \"a\"; let g = _ -> { let t = \"b\"; consume t; consume t }; consume s; consume s; g ()",
            &["E1012", "E1012"][..],
        ),
    ] {
        let source = format!("{CONSUME}def f :: unit\nfn f = {{ {body} }}");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checks_ownership_of_recovered_bodies_without_cascades() {
    assert_eq!(codes(MIXED_ERRORS), ["E1002", "E1012", "E1002"]);
    for (definitions, expected) in [
        (
            "def f :: unit\nfn f = { let s = \"a\"; missing s; consume s }",
            &["E1002"][..],
        ),
        (
            "def f :: unit\nfn f = { let x = missing; consume x; consume x }",
            &["E1002"][..],
        ),
        (
            "def g :: i64\nfn g = true\ndef f :: unit\nfn f = { let s = \"a\"; consume s; consume s }",
            &["E1003", "E1012"][..],
        ),
        (
            "def h :: string -> string\nfn h s = missing\ndef f :: unit\nfn f = { let s = \"a\"; let t = h s; consume s }",
            &["E1002", "E1012"][..],
        ),
        (
            "let x = missing; let s = \"a\"; consume s; consume s",
            &["E1002", "E1012"][..],
        ),
        (
            "def f :: unit\nfn f = { let x: Missing = \"a\"; consume x; consume x }",
            &["E1004"][..],
        ),
        (
            "def h :: &i64 -> &i64\nfn h n = missing\ndef f :: i64 -> i64\nfn f n = { let r = h &n; *r }",
            &["E1002"][..],
        ),
        (
            "def h :: &i64 -> &i64\nfn h n = { let x = missing; n }\ndef f :: i64 -> i64\nfn f n = { let r = h &n; *r }",
            &["E1002"][..],
        ),
        (
            "def h :: &i64 -> &i64\nfn h n = missing\ndef g :: &i64 -> &i64\nfn g n = h n\ndef f :: i64 -> i64\nfn f n = { let r = g &n; *r }",
            &["E1002"][..],
        ),
    ] {
        let source = format!("{CONSUME}{definitions}");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn cli_json_lists_every_recovered_error_in_order() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-recovered-diagnostics-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Main.tz"), MIXED_ERRORS).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("check")
        .arg(&root)
        .arg("--json")
        .output()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 3, "{stderr}");
    for (line, expected) in lines.iter().zip(["E1002", "E1012", "E1002"]) {
        assert!(
            line.starts_with("{\"severity\":\"error\",\"code\":\""),
            "{line}"
        );
        let diagnostic: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(diagnostic["code"], expected);
    }
}

#[test]
fn recovers_lexer_errors_without_splitting_utf8_or_skipping_next_line() {
    let source = "\"unterminated\n`\n1bad ` /*";
    let latest = tsuzuri::syntax::Edition::LATEST;
    let (tokens, diagnostics) = lexer::lex_all(source, latest);
    assert_eq!(diagnostics.len(), 5, "{diagnostics:?}");
    assert!(diagnostics.iter().all(|d| d.code == "E0001"));
    assert_eq!(lexer::lex(source, latest).unwrap_err(), diagnostics[0]);
    assert_eq!(tokens.last().unwrap().kind, tsuzuri::syntax::TokenKind::End);
    let (_, diagnostics) = lexer::lex_all("日 ` 1__2 \"bad\\q\"\n`", latest);
    assert_eq!(diagnostics.len(), 5);
    for diagnostic in diagnostics {
        assert!("日 ` 1__2 \"bad\\q\"\n`".is_char_boundary(diagnostic.span.start));
        assert!("日 ` 1__2 \"bad\\q\"\n`".is_char_boundary(diagnostic.span.end));
    }
    assert_eq!(errors("` `").diagnostics.len(), 2);
}

#[test]
fn parser_recovers_only_at_balanced_top_level_declarations() {
    for source in [
        "fn first =\nrecord R { x: i64 }\nfn second =\n",
        "fn first() -> i64 {\ntrue + ;\nlet inside = )\n}\nfn second() -> i64 { false + ; }\n",
        "fn first =\nprivate union Choice = Chosen of i64\nfn second =\n",
        "fn rec first =\nand second x =\nfn third =\n",
        "let first =\nlet second =\n",
        "record Bad<'a 'b> { value: 'a }\nrecord Good<'a> { value: 'a }\nfn second =\n",
        "def first :: Maybe<Maybe<i64>>=>\nfn second =\n",
    ] {
        let set =
            parser::parse_with_source_all(source, 7, tsuzuri::syntax::Edition::LATEST).unwrap_err();
        assert_eq!(set.len(), 2, "{source}\n{set:?}");
        assert!(
            set.iter()
                .all(|d| d.code == "E0002" && d.span.source == Some(7))
        );
    }
    // An unclosed explicit block never makes its inner declarations top-level.
    let source = "fn first() -> i64 {\ntrue + ;\nlet inside = )\nfn nested =\n";
    assert_eq!(
        parser::parse_with_source_all(source, 0, tsuzuri::syntax::Edition::LATEST)
            .unwrap_err()
            .len(),
        1
    );
}

#[test]
fn parses_every_source_but_does_not_type_check_broken_fragments() {
    let sources = [
        ("Main.tz", "fn first =\n"),
        ("Other.tz", "fn second =\n"),
        ("Types.tz", "fn third() -> i64 { true }"),
    ];
    let set = analyze_modules_all(&sources).unwrap_err();
    assert_eq!(set.diagnostics.len(), 2);
    assert_eq!(set.diagnostics[0].span.source, Some(0));
    assert_eq!(set.diagnostics[1].span.source, Some(1));
    assert!(set.diagnostics.iter().all(|d| d.code == "E0002"));
    assert_eq!(analyze_modules(&sources).unwrap_err(), set.diagnostics[0]);
}

#[test]
fn poisoned_signatures_suppress_dependent_errors_on_every_expression_surface() {
    for body in [
        "bad 1",
        "bad []",
        "(bad 1).field",
        "(bad 1)[0]",
        "bad 1 as i64",
        "bad 1 + 1",
        "1 + bad 1",
        "! (bad 1)",
        "bad 1 |> identity",
        "identity (bad 1)",
        "(str (bad 1)).length",
        "let x: bool = bad 1; x",
        "[bad 1]",
        "[|bad 1|]",
        "(bad 1, true)",
        "Some (bad 1)",
        "Pair { first: bad 1, second: true }",
        "* (bad 1)",
        "&(bad 1)",
        "&mut (bad 1)",
        "*(bad 1) = 42",
        "if bad 1 then 0 else 1",
        "match bad 1 with | Some x -> x | None -> 0",
        "for x in bad 1 do ()",
        "let f = x -> bad x; f 1",
        "tzroutine { let _value = bad 1 }",
    ] {
        let source = format!(
            "record Pair<'a, 'b> {{ first: 'a, second: 'b }}
             def identity :: 'a -> 'a\nfn identity x = x
             def bad :: Missing -> i64\nfn bad x = x
             def caller :: i64\nfn caller = {{ let unused = {{ {body} }}; 0 }}
             def independent :: i64\nfn independent = true"
        );
        let set = errors(&source);
        assert_eq!(set.diagnostics.len(), 2, "{body}\n{set:?}");
        assert_eq!(set.diagnostics[0].code, "E1004", "{body}");
        assert_eq!(set.diagnostics[1].code, "E1003", "{body}");
        assert!(
            !set.diagnostics
                .iter()
                .any(|d| d.message.contains("erroneous"))
        );
    }
}

#[test]
fn poisoned_active_recognizers_do_not_panic_or_cascade() {
    let set = errors(
        "def (|Bad|_|) :: Missing -> bool
         fn (|Bad|_|) x = true
         def use :: i64 -> i64
         fn use x = match x with | Bad -> 1 | _ -> 0
         def other :: i64
         fn other = true",
    );
    assert_eq!(set.diagnostics.len(), 2, "{set:?}");
    assert_eq!(set.diagnostics[0].code, "E1004");
    assert_eq!(set.diagnostics[1].code, "E1003");
}

#[test]
fn collects_ownership_errors_during_inference_instead_of_stopping_at_first_function() {
    let set = errors(
        "def consume :: string -> unit\nfn consume s = ()
         def a :: unit\nfn a = { let s = \"a\"; consume s; consume s }
         def b :: unit\nfn b = { let s = \"b\"; consume s; consume s }",
    );
    assert_eq!(set.diagnostics.len(), 2, "{set:?}");
    assert!(set.diagnostics.iter().all(|d| d.code == "E1012"));
    let module = analyze("42").unwrap();
    assert!(tsuzuri::ownership::check_all(&module).is_empty());
    tsuzuri::ownership::check(&module).unwrap();
}

#[test]
fn collects_independent_declaration_and_module_errors_at_safe_phase_boundaries() {
    for source in [
        "record A { x: Missing }\nrecord B { y: AlsoMissing }",
        "union A = First of Missing\nunion B = Second of AlsoMissing",
        "record A { x: i64 }\nrecord A { x: i64 }\nrecord B { x: i64 }\nrecord B { x: i64 }",
        "union A = First | First\nunion B = Second | Second",
        "record A { a: A }\nrecord B { b: B }",
        "class A<'a> { def a :: Missing -> 'a }\nclass B<'a> { def b :: AlsoMissing -> 'a }",
        "instance Display<i64> { fn display x = \"\" }\ninstance Display<bool> { fn display x = \"\" }",
    ] {
        assert_eq!(errors(source).diagnostics.len(), 2, "{source}");
    }
    let set = analyze_modules_all(&[("Bad-name.tz", ""), ("Other-name.tz", "")]).unwrap_err();
    assert_eq!(set.diagnostics.len(), 2);
    assert!(set.diagnostics.iter().all(|d| d.code == "E1011"));
    let set = analyze_modules_all(&[
        ("Bad.tt", "record A { x: i64 }"),
        ("Other.tt", "record B { y: i64 }"),
    ])
    .unwrap_err();
    assert_eq!(set.diagnostics.len(), 2);
    assert!(set.diagnostics.iter().all(|d| d.code == "E1018"));
}

#[test]
fn sorts_sources_and_preserves_std_origins() {
    let set = analyze_modules_with_std_all(
        &[("Main", "def f :: i64\nfn f = true")],
        &[("std/Extra.tz", "def g :: i64\nfn g = false")],
    )
    .unwrap_err();
    assert_eq!(set.diagnostics.len(), 2);
    assert_eq!(set.diagnostics[0].span.source, Some(0));
    assert_eq!(set.diagnostics[1].span.source, Some(1));
    let a = Diagnostic::of(
        DiagnosticKind::TypeMismatch,
        "a",
        Span::new(5, 8).in_source(1),
    );
    let b = Diagnostic::of(
        DiagnosticKind::UnknownValue,
        "b",
        Span::new(5, 8).in_source(1),
    );
    let c = Diagnostic::of(DiagnosticKind::TypeMismatch, "c", Span::new(0, 0));
    let set = DiagnosticSet::from_diagnostics([a.clone(), c.clone(), b.clone(), a.clone()], 2);
    assert_eq!(set.diagnostics, [b, a, c]);
}

fn many_errors(count: usize) -> String {
    (0..count)
        .map(|index| format!("def f{index} :: i64\nfn f{index} = true\n"))
        .collect()
}

#[test]
fn display_cap_counts_all_unique_errors_until_the_separate_hard_limit() {
    let set = errors(&many_errors(62));
    assert_eq!(set.diagnostics.len(), MAX_REPORTED_ERRORS);
    assert_eq!(set.omitted, 12);
    assert!(!set.omitted_is_lower_bound);
    assert_eq!(
        set.omission_note().as_deref(),
        Some("12 more errors not shown")
    );
    let set = errors(&many_errors(MAX_UNIQUE_DIAGNOSTICS + 3));
    assert_eq!(set.diagnostics.len(), MAX_REPORTED_ERRORS);
    assert_eq!(set.omitted, MAX_UNIQUE_DIAGNOSTICS - MAX_REPORTED_ERRORS);
    assert!(set.omitted_is_lower_bound);
    assert_eq!(
        set.omission_note().as_deref(),
        Some("at least 950 more errors not shown")
    );
    let set = errors(&"?\n".repeat(MAX_UNIQUE_DIAGNOSTICS + 3));
    assert!(set.omitted_is_lower_bound);
    let duplicate = Diagnostic::of(DiagnosticKind::TypeMismatch, "same", Span::default());
    let set = DiagnosticSet::from_diagnostics(
        std::iter::repeat_n(duplicate, MAX_UNIQUE_DIAGNOSTICS + 3),
        0,
    );
    assert_eq!(set.diagnostics.len(), 1);
    assert_eq!(set.omitted, 0);
    assert!(!set.omitted_is_lower_bound);
}

#[test]
fn error_type_properties_and_codegen_barrier_are_explicit() {
    let types = TypeContext {
        records: &[],
        unions: &[],
    };
    assert_eq!(Type::Error.display(&types), "an erroneous type");
    assert!(Type::Error.is_copy(&types));
    assert!(!Type::Error.needs_drop(&types));
    assert!(!Type::Error.contains_reference());
    assert!(!Type::Error.exportable());
    for ty in [
        Type::Array(Box::new(Type::Error)),
        Type::List(Box::new(Type::Error)),
        Type::Tuple(vec![Type::Error]),
        Type::function(vec![Type::Error], Type::Unit),
        Type::Reference(Box::new(Type::Error), false),
        Type::Record(0, vec![Type::Error].into()),
        Type::Union(0, vec![Type::Error].into()),
    ] {
        assert!(ty.contains_error());
    }
    let mut module = analyze("42").unwrap();
    let entry = module.entry.unwrap();
    module.functions[entry].body.kind = TypedExprKind::Error;
    assert!(
        llvm::emit(&module, llvm::Entry::Library)
            .unwrap_err()
            .message
            .contains("erroneous")
    );
}

/// GA27 (S4): an ownership error inside the specialized body of a std function is reported at the
/// user's call that uses the function with these types, with the std place as a note and a help
/// about the call; one inside an instance of a user generic function keeps its place and notes the
/// call. The incremental check gives the same diagnostic as a cold one.
#[test]
fn ga27_ownership_error_in_std_instantiation_points_at_the_user_call() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    const LENDING: &str = "record Lend { buf: [i64; 2], count: i64 }
instance Iterator<Lend, ref i64> {
    fn next self =
        if self.count <= 0 then Maybe.None
        else
            self.count -= 1
            self.buf[0] = self.buf[0] + 100
            Maybe.Some (ref self.buf[0])
}
def two :: Iterator<'it, 'a> => ref mut 'it -> Maybe<('a * 'a)> = \\it ->
    let a = Iterator.next it
    let b = Iterator.next it
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> Maybe.Some (x, y)
    | _ -> Maybe.None
";
    const LAST: &str = "Iter.last (Iter.take 2 (Lend { buf: [1, 0], count: 3 }))";
    const TWO: &str = "two (ref mut l)";
    let in_std =
        format!("{LENDING}match {LAST} with\n| Maybe.Some v -> deref v\n| Maybe.None -> 0\n");
    let in_generic = format!(
        "{LENDING}let mut l = Lend {{ buf: [1, 0], count: 3 }}\nmatch {TWO} with\n| Maybe.Some (x, y) -> deref x + deref y\n| Maybe.None -> 0\n"
    );
    let check_json = |source: &str| -> serde_json::Value {
        let root = std::env::temp_dir().join(format!(
            "tsuzuri-ga27-call-site-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Main.tz"), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("check")
            .arg(&root)
            .arg("--json")
            .output()
            .unwrap();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8(output.stderr).unwrap();
        let lines: Vec<_> = stderr.lines().collect();
        assert_eq!(lines.len(), 1, "{stderr}");
        serde_json::from_str(lines[0]).unwrap()
    };
    let path = |value: &serde_json::Value| value["path"].as_str().unwrap().replace('\\', "/");
    let roles = |diagnostic: &serde_json::Value, role: &str| -> Vec<serde_json::Value> {
        diagnostic["related"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|related| related["role"] == role)
            .cloned()
            .collect()
    };

    // An error of `Iter.last` over a lending iterator: at the call of `Iter.last`.
    let diagnostic = check_json(&in_std);
    assert_eq!(diagnostic["code"], "E1014");
    assert_eq!(diagnostic["kind"], "borrow_conflict");
    assert!(path(&diagnostic).ends_with("Main.tz"), "{diagnostic}");
    let call = in_std.find(LAST).unwrap();
    assert_eq!(diagnostic["span"]["start"], call);
    assert_eq!(diagnostic["span"]["end"], call + LAST.len());
    let notes = roles(&diagnostic, "note");
    assert_eq!(notes.len(), 1, "{diagnostic}");
    assert_eq!(path(&notes[0]), "std/Iter.tz");
    assert_eq!(
        notes[0]["message"],
        "reported inside 'Iter.last', which this call uses as 'Iter.Take<Main.Lend> -> Maybe<ref i64>'"
    );
    let std = include_str!("../std/Iter.tz");
    let kept = std
        .find("\n    while true do\n        match Iterator.__step (ref mut it) with\n        | Step.Yield item -> result = Maybe.Some item")
        .map(|at| at + "\n    while true do\n".len())
        .unwrap();
    assert_eq!(
        notes[0]["span"]["line"],
        std[..kept].matches('\n').count() + 1
    );
    assert_eq!(notes[0]["span"]["column"], 31);
    assert_eq!(
        diagnostic["help"],
        "the standard library function cannot be used with these types here; call it with other types or write the loop at this call"
    );

    // The same error through a pipeline without arguments: at the whole pipeline.
    const PIPED: &str = "Iter.take 2 (Lend { buf: [1, 0], count: 3 }) |> Iter.last";
    let piped = format!("{LENDING}match {PIPED} with\n| Maybe.Some _ -> 1\n| Maybe.None -> 0\n");
    let diagnostic = check_json(&piped);
    assert_eq!(diagnostic["code"], "E1014");
    let call = piped.find(PIPED).unwrap();
    assert_eq!(diagnostic["span"]["start"], call);
    assert_eq!(diagnostic["span"]["end"], call + PIPED.len());
    assert_eq!(roles(&diagnostic, "note").len(), 1, "{diagnostic}");

    // An error in an instance of the user's generic function: in place, with the call as `via_call`.
    let diagnostic = check_json(&in_generic);
    assert_eq!(diagnostic["code"], "E1014");
    assert!(path(&diagnostic).ends_with("Main.tz"), "{diagnostic}");
    let second =
        in_generic.find("let b = Iterator.next it").unwrap() + "let b = Iterator.next ".len();
    assert_eq!(diagnostic["span"]["start"], second);
    let via = roles(&diagnostic, "via_call");
    assert_eq!(via.len(), 1, "{diagnostic}");
    assert_eq!(via[0]["message"], "used with these types by this call");
    let call = in_generic.find(TWO).unwrap();
    assert_eq!(via[0]["span"]["start"], call);
    assert_eq!(via[0]["span"]["end"], call + TWO.len());
    assert!(roles(&diagnostic, "note").is_empty(), "{diagnostic}");

    // The resident (incremental) check reports what a cold check reports.
    let valid = format!("{LENDING}Iter.count (Iter.take 2 (Lend {{ buf: [1, 0], count: 3 }}))\n");
    let mut resident = tsuzuri::resident::ResidentState::new();
    let warm = |resident: &mut tsuzuri::resident::ResidentState, source: &str| {
        let _scope = tsuzuri::resident::Scope::enter(resident);
        tsuzuri::analyze_modules_with_edition(&[("Main", source)], tsuzuri::syntax::Edition::LATEST)
    };
    warm(&mut resident, &valid).unwrap();
    let incremental = warm(&mut resident, &in_std).unwrap_err();
    let cold = tsuzuri::analyze_modules_with_edition(
        &[("Main", in_std.as_str())],
        tsuzuri::syntax::Edition::LATEST,
    )
    .unwrap_err();
    assert_eq!(incremental, cold);
    assert_eq!(cold.span.source, Some(0));
    assert_eq!(cold.span.start, in_std.find(LAST).unwrap());

    // GC67: an error inside a lifted lambda of a std function moves to the user's call with no
    // `$lambda` in the diagnostic.
    const OF_ITER: &str = "(Seq.of_iter (Lend { buf: [1, 0], count: 3 }))";
    let in_std_lambda = format!("{LENDING}let first = Seq.next {OF_ITER}\n0\n");
    let diagnostic = check_json(&in_std_lambda);
    assert_eq!(diagnostic["code"], "E1014");
    assert_eq!(diagnostic["kind"], "borrow_conflict");
    assert!(path(&diagnostic).ends_with("Main.tz"), "{diagnostic}");
    let call = in_std_lambda.find(OF_ITER).unwrap();
    assert_eq!(diagnostic["span"]["start"], call);
    assert_eq!(diagnostic["span"]["end"], call + OF_ITER.len());
    let notes = roles(&diagnostic, "note");
    assert_eq!(notes.len(), 1, "{diagnostic}");
    assert_eq!(path(&notes[0]), "std/Seq.tz");
    assert_eq!(
        notes[0]["message"],
        "reported inside 'Seq.of_iter', which this call uses as 'Main.Lend -> Seq<ref i64>'"
    );
    assert_eq!(
        diagnostic["help"],
        "the standard library function cannot be used with these types here; call it with other types or write the loop at this call"
    );
    assert!(!diagnostic.to_string().contains("$lambda"), "{diagnostic}");

    // GC67: an error inside a lifted lambda of a user generic function stays in place and notes
    // the call via `via_call`.
    const STEPPER_CALL: &str = "stepper (ref lend)";
    let in_generic_lambda = format!(
        "{LENDING}def stepper :: Iterator<'it, 'a> => ref 'it -> ('it -> Maybe<('it * 'a)>) = \\_ -> \\iterator ->\n    let mut current = iterator\n    match Iterator.next (ref mut current) with\n    | Maybe.Some value -> Maybe.Some (current, value)\n    | Maybe.None -> Maybe.None\nlet lend = Lend {{ buf: [1, 0], count: 3 }}\nlet _f = {STEPPER_CALL}\n0\n"
    );
    let diagnostic = check_json(&in_generic_lambda);
    assert_eq!(diagnostic["code"], "E1014");
    assert!(path(&diagnostic).ends_with("Main.tz"), "{diagnostic}");
    let current_in_some = in_generic_lambda
        .find("Maybe.Some (current, value)")
        .unwrap()
        + "Maybe.Some (".len();
    assert_eq!(diagnostic["span"]["start"], current_in_some);
    let via = roles(&diagnostic, "via_call");
    assert_eq!(via.len(), 1, "{diagnostic}");
    assert_eq!(via[0]["message"], "used with these types by this call");
    let call = in_generic_lambda.find(STEPPER_CALL).unwrap();
    assert_eq!(via[0]["span"]["start"], call);
    assert_eq!(via[0]["span"]["end"], call + STEPPER_CALL.len());
    assert!(roles(&diagnostic, "note").is_empty(), "{diagnostic}");
    assert!(!diagnostic.to_string().contains("$lambda"), "{diagnostic}");
}
