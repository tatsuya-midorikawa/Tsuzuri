use tsuzuri::check::CheckedModule;
use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::{analyze, analyze_modules, llvm};

const MAYBE: &str = "union Maybe<'a> = None | Some of 'a\n";
const SHAPE: &str = "union Shape = Empty | Circle of f64 | Rect of f64 * f64\n";
const EVEN: &str = "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\n";

fn checked(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

/// Accepts an exhaustive program without warnings and lowers it.
fn accepts(source: &str) {
    let module = checked(source);
    assert!(
        module.warnings.is_empty(),
        "{source}\n{:?}",
        module.warnings
    );
    for wasm in [false, true] {
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    }
}

fn missing(source: &str, witness: &str) -> Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "E1021",
            format!("match is not exhaustive; missing: {witness}").as_str()
        ),
        "{source}"
    );
    error
}

/// The source text of each `W1003` warning.
fn unreachable(source: &str) -> Vec<&str> {
    checked(source)
        .warnings
        .iter()
        .map(|warning| {
            assert_eq!(warning.code, "W1003", "{source}");
            &source[warning.span.start..warning.span.end]
        })
        .collect()
}

#[test]
fn exhaustive_matches_are_accepted() {
    for source in [
        "match true with\n| true -> 1\n| false -> 0".to_string(),
        "match () with\n| () -> 42".into(),
        format!("{MAYBE}match Some 42 with\n| Some n -> n\n| None -> 0"),
        format!(
            "{SHAPE}match Rect (3.0, 4.0) with\n| Empty -> 0.0\n| Circle r -> r\n| Rect (w, h) -> w * h"
        ),
        "match (true, ()) with\n| (true, ()) -> 1\n| (false, ()) -> 0".into(),
        "record R { ok: bool, value: i64 }\nmatch R { ok: true, value: 42 } with\n| { ok = true } -> 1\n| { ok = false } -> 0".into(),
        "match [1, 2] with\n| [] -> 0\n| [x] -> x\n| _ -> 42".into(),
        "match [|1, 2|] with\n| [||] -> 0\n| _ :: _ -> 1".into(),
        "match [|1, 2|] with\n| [||] -> 0\n| [|x|] -> x\n| _ :: _ :: _ -> 2".into(),
        "match [|true|] with\n| true :: _ -> 1\n| [|false|] -> 2\n| false :: _ :: _ -> 3\n| [||] -> 0".into(),
        "match (true, false) with\n| (true, _) | (_, true) -> 1\n| (false, false) -> 0".into(),
        "match (true, false) with\n| (true, _) & (_, _b) -> 1\n| (false, _) -> 0".into(),
        "match true with\n| (true as _t) -> 1\n| (false: bool) -> 0".into(),
        format!("{MAYBE}match Some 42 with\n| Some n when n > 0 -> n\n| Some _ -> 0\n| None -> -1"),
        format!(
            "{MAYBE}def f :: Maybe<Maybe<bool>> -> i64\nfn f x =\n    match x with\n    | Some (Some true) -> 2\n    | Some (Some false) -> 3\n    | Some None -> 1\n    | None -> 0\nf None"
        ),
        "def (|Parts|) :: i64 -> (i64 * i64)\nfn (|Parts|) n = (n, n + 1)\nmatch 20 with\n| Parts (a, b) -> a + b".into(),
        "def (|Id|) :: bool -> bool\nfn (|Id|) b = b\nmatch true with\n| Id (true | false) -> 1".into(),
        format!("{EVEN}match 42 with\n| Even -> 1\n| _ -> 0"),
        "match 1 with\n| 0 -> 0\n| n -> n".into(),
        "match \"a\" with\n| \"a\" -> 1\n| _ -> 0".into(),
        "def classify :: bool -> i64\nfn classify flag\n    | true -> 1\n    | false -> 0\nclassify true".into(),
        "def f :: i64 -> i64\nfn f n\n    | n < 0 -> -1\n    | otherwise -> 1\nf 1".into(),
        "def f :: bool -> bool -> i64\nfn f a b\n    | (true, _) -> 1\n    | (_, x) when x -> 2\n    | (false, _) -> 0\nf true false".into(),
    ] {
        accepts(&source);
    }
}

#[test]
fn non_exhaustive_matches_report_a_missing_value() {
    missing("match true with\n| true -> 1", "false");
    missing("match () with\n| _ when true -> 1", "_");
    missing("match 2 with | 1 -> 0", "_");
    missing(
        &format!("{MAYBE}def f :: Maybe<i64> -> i64\nfn f x = match x with | Some n -> n\nf None"),
        "None",
    );
    missing(
        &format!(
            "{SHAPE}def f :: Shape -> i64\nfn f s = match s with | Empty -> 0 | Circle _ -> 1\nf Empty"
        ),
        "Rect _",
    );
    missing(
        &format!(
            "{MAYBE}def f :: Maybe<Maybe<bool>> -> i64\nfn f x =\n    match x with\n    | None -> 0\n    | Some None -> 1\n    | Some (Some true) -> 2\nf None"
        ),
        "Some (Some false)",
    );
    missing(
        &format!("{MAYBE}match Some 42 with\n| Some n when n > 0 -> n\n| None -> -1"),
        "Some _",
    );
    missing("match [1] with\n| [] -> 0\n| [x] -> x", "_");
    missing("match [|1|] with\n| [||] -> 0\n| [|x|] -> x", "_ :: _ :: _");
    missing(
        "match [|true|] with\n| [||] -> 0\n| true :: _ -> 1",
        "false :: _",
    );
    missing(
        "def f :: (bool * bool) -> i64\nfn f x =\n    match x with\n    | (true, _) -> 1\n    | (_, true) -> 2\nf (false, false)",
        "(false, false)",
    );
    missing(
        "record R { ok: bool, value: i64 }\nmatch R { ok: true, value: 42 } with\n| { ok = true } -> 1",
        "{ ok = false }",
    );
    missing(
        "match (true, false) with\n| (true, _) & (_, true) -> 1\n| (false, _) -> 0",
        "(true, false)",
    );
    // Integer, floating-point, and string domains are never enumerated.
    missing("match 0i8u with\n| 0i8u -> 0\n| 1i8u -> 1", "_");
    missing("match 0.0 with\n| 0.0 -> 0", "_");
    missing("match \"a\" with\n| \"a\" -> 1", "_");
    // Partial recognizers, and total recognizers with a refutable payload,
    // never cover values.
    missing(&format!("{EVEN}match 42 with\n| Even -> 1"), "_");
    missing(
        "def (|IsBig|) :: i64 -> bool\nfn (|IsBig|) n = n > 10\nmatch 20 with\n| IsBig true -> 1\n| IsBig false -> 0",
        "_",
    );
}

#[test]
fn function_guards_are_checked_like_matches() {
    missing(
        "def f :: bool -> i64\nfn f x\n    | true -> 1\nf true",
        "false",
    );
    missing(
        "def f :: i64 -> i64\nfn f n\n    | n < 0 -> -1\n    | n > 0 -> 1\nf 1",
        "_",
    );
    let error = missing(
        "def f :: bool -> bool -> i64\nfn f a b\n    | (true, true) -> 1\n    | (false, _) -> 0\nf true false",
        "(true, false)",
    );
    assert_eq!(
        error.span.start,
        "def f :: bool -> bool -> i64\nfn f a b\n    ".len()
    );
}

#[test]
fn unreachable_arms_are_warnings_at_their_patterns() {
    assert_eq!(
        unreachable(&format!(
            "{MAYBE}match Some 1 with\n| _ -> 0\n| Some n -> n"
        )),
        ["Some n"]
    );
    assert_eq!(
        unreachable("match true with\n| true -> 1\n| true -> 2\n| false -> 0"),
        ["true"]
    );
    assert_eq!(
        unreachable(
            "let expensive = true\nmatch true with\n| true when expensive -> 1\n| true -> 2\n| false -> 0"
        ),
        [] as [&str; 0]
    );
    // A guarded arm is still reported when earlier arms cover its pattern.
    assert_eq!(
        unreachable("let ok = true\nmatch true with\n| _ -> 0\n| true when ok -> 1"),
        ["true"]
    );
    assert_eq!(
        unreachable(&format!("{EVEN}match 42 with\n| _ -> 0\n| Even -> 1")),
        ["Even"]
    );
    assert_eq!(
        unreachable(&format!(
            "{EVEN}match 42 with\n| Even -> 1\n| Even -> 2\n| _ -> 0"
        )),
        [] as [&str; 0]
    );
    assert_eq!(
        unreachable("match (true, false) with\n| (true, _) | (false, _) -> 1\n| (_, true) -> 2"),
        ["(_, true)"]
    );
    assert_eq!(
        unreachable("match [|1|] with\n| [||] -> 0\n| _ :: _ -> 1\n| [|x|] -> x"),
        ["[|x|]"]
    );
    assert_eq!(
        unreachable("match [1] with\n| [x] -> x\n| [_] -> 0\n| _ -> 1"),
        ["[_]"]
    );
    // Nested matches are checked too, and warnings follow source order.
    assert_eq!(
        unreachable(
            "match true with\n| _ ->\n    match false with\n    | _ -> 0\n    | false -> 1\n| true -> 2"
        ),
        ["false", "true"]
    );
    assert_eq!(
        unreachable(
            "match true with\n| _ -> 0\n| true ->\n    match false with\n    | _ -> 0\n    | false -> 1"
        ),
        ["true", "false"]
    );
}

#[test]
fn literal_keys_follow_runtime_equality() {
    for (source, expected) in [
        (
            "match 0.0 with\n| -0.0 -> 1\n| 0.0 -> 2\n| _ -> 3",
            vec!["0.0"],
        ),
        (
            "match 0.0f32 with\n| 0.0f32 -> 1\n| -0.0f32 -> 2\n| _ -> 3",
            vec!["-0.0f32"],
        ),
        (
            "match 1.5f16 with\n| 1.5f16 -> 1\n| 1.50f16 -> 2\n| -1.5f16 -> 3\n| _ -> 3",
            vec!["1.50f16"],
        ),
        (
            "match 0.0f128 with\n| -0.0f128 -> 1\n| 0.0f128 -> 2\n| _ -> 3",
            vec!["0.0f128"],
        ),
        (
            "match 0.1 with\n| 0.1 -> 1\n| 0.10000000000000001 -> 2\n| _ -> 3",
            vec!["0.10000000000000001"],
        ),
        (
            "match 0.1d128 + 0.2d128 with\n| 0.3d128 -> 1\n| 0.3000000000000000000000000000000000d128 -> 2\n| _ -> 0",
            vec!["0.3000000000000000000000000000000000d128"],
        ),
        (
            "match 0.0d64 with\n| -0.0d64 -> 1\n| 0.00d64 -> 2\n| _ -> 3",
            vec!["0.00d64"],
        ),
        (
            "match 1.0d32 with\n| 1.0d32 -> 1\n| 1.000d32 -> 2\n| -1.0d32 -> 3\n| _ -> 3",
            vec!["1.000d32"],
        ),
        (
            "match 7i8 with\n| 7i8 -> 1\n| -7i8 -> 2\n| 7i8 -> 3\n| _ -> 4",
            vec!["7i8"],
        ),
        (
            "match \"a\" with\n| \"a\" -> 1\n| \"b\" -> 2\n| \"a\" -> 3\n| _ -> 4",
            vec!["\"a\""],
        ),
        (
            "match 1i64u with\n| 1i64u -> 1\n| 2i64u -> 2\n| _ -> 3",
            vec![],
        ),
    ] {
        let warnings = unreachable(source);
        assert_eq!(warnings.len(), expected.len(), "{source}\n{warnings:?}");
        for (warning, expected) in warnings.iter().zip(&expected) {
            assert_eq!(warning, expected, "{source}");
        }
    }
    // Generic literals are keyed after their type is known.
    assert_eq!(
        unreachable("def f :: 'a -> i64\nfn f x = match x with | 0 -> 0 | -0 -> 1 | _ -> 2\nf 1"),
        ["-0"]
    );
}

#[test]
fn missing_cases_are_qualified_only_when_ambiguous() {
    let error = analyze_modules(&[
        ("Shapes.tz", "union Shape = Dot | Line"),
        ("Main.tz", "match Shapes.Dot with | Shapes.Dot -> 1"),
    ])
    .unwrap_err();
    assert_eq!(error.message, "match is not exhaustive; missing: Line");
    let error = analyze_modules(&[
        ("Shapes.tz", "union Shape = Dot | Line"),
        ("Other.tz", "union Other = Line | Point"),
        ("Main.tz", "match Shapes.Dot with | Shapes.Dot -> 1"),
    ])
    .unwrap_err();
    assert_eq!(
        error.message,
        "match is not exhaustive; missing: Shapes.Line"
    );
}

#[test]
fn oversized_matches_are_rejected() {
    let tuple = ["0"; 11].join(", ");
    let pattern = ["(0 | 1)"; 11].join(", ");
    let error = analyze(&format!(
        "match ({tuple}) with\n| ({pattern}) -> 1\n| _ -> 0"
    ))
    .unwrap_err();
    assert_eq!(error.code, "E1017");
    // Each row fixes one of the first columns and the last one, so the search
    // must split every first column before any row is decided.
    let columns = 25;
    let value = vec!["true"; columns].join(", ");
    let mut arms = String::new();
    for column in 0..columns - 1 {
        for constructor in ["true", "false"] {
            let mut row = vec!["_"; columns];
            row[column] = constructor;
            row[columns - 1] = "true";
            arms += &format!("| ({}) -> 0\n", row.join(", "));
        }
    }
    let mut row = vec!["_"; columns];
    row[columns - 1] = "false";
    arms += &format!("| ({}) -> 1\n", row.join(", "));
    let error = analyze(&format!("match ({value}) with\n{arms}")).unwrap_err();
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "E1017",
            "the match is too large to check for exhaustiveness; split the match"
        )
    );
}

#[test]
fn refutable_lambda_and_for_patterns_are_rejected_in_2027_and_warn_in_2026() {
    use tsuzuri::syntax::Edition;
    for (source, place, missing) in [
        (
            "let xs = [Maybe.Some 1, Maybe.None]\nArray.map (\\(Maybe.Some x) -> x) (ref xs)\n",
            "a lambda parameter",
            "None",
        ),
        (
            "let f: [i64] -> i64 = \\[a, b] -> a + b\nf [1, 2]\n",
            "a lambda parameter",
            "_",
        ),
        ("let f = \\0 -> 1\nf 0\n", "a lambda parameter", "_"),
        (
            "let f = \\x when x > 0 -> x\nf 1\n",
            "a lambda parameter",
            "_",
        ),
        (
            "for Maybe.Some _x in [Maybe.Some 1] do ()\n0\n",
            "a 'for' binding",
            "None",
        ),
        (
            "Maybe {\n    let! (Maybe.Some x) = Maybe.Some (Maybe.Some 1)\n    return x\n}\n",
            "a computation binding",
            "None",
        ),
        (
            "Maybe {\n    for Maybe.Some _x in [Maybe.Some 1] do ()\n    return 0\n}\n",
            "a computation binding",
            "None",
        ),
    ] {
        let error = tsuzuri::analyze_with_edition(source, Edition::E2027).unwrap_err();
        assert_eq!(error.code, "E1021", "{source}: {}", error.message);
        assert_eq!(error.kind, Some("refutable_binding_pattern"), "{source}");
        assert_eq!(
            error.message,
            format!("pattern in {place} is refutable; missing: {missing}"),
            "{source}"
        );

        let module = tsuzuri::analyze_with_edition(source, Edition::E2026).expect(source);
        assert_eq!(module.warnings.len(), 1, "{source}: {:?}", module.warnings);
        assert_eq!(module.warnings[0].code, "W1012", "{source}");
        assert_eq!(
            module.warnings[0].kind,
            Some("refutable_binding_pattern_warning"),
            "{source}"
        );
        assert_eq!(
            module.warnings[0].message,
            format!("pattern in {place} is refutable; missing: {missing}"),
            "{source}"
        );
    }

    // Irrefutable destructuring produces no error or warning in either edition.
    for source in [
        "record Point { x: i64, y: i64 }\nunion Boxed = Wrap of i64\n\
         let add = \\(x, y) -> x + y\n\
         let px = \\(Point { x: x }) -> x\n\
         let uid = \\(Wrap n) -> n\n\
         let mut total = 0\n\
         for (k, v) in [(1, 2), (3, 4)] do total = total + k + v\n\
         add (1, 2) + px (Point { x: 5, y: 6 }) + uid (Wrap 7) + total\n",
        "Maybe {\n    let! (a, b) = Maybe.Some (20, 22)\n    return a + b\n}\n",
    ] {
        for edition in [Edition::E2026, Edition::E2027] {
            let module = tsuzuri::analyze_with_edition(source, edition).expect(source);
            assert!(
                module.warnings.is_empty(),
                "{edition}: {:?}",
                module.warnings
            );
        }
    }
}

#[test]
fn let_destructuring_accepts_irrefutable_patterns_and_rejects_refutable_ones() {
    use tsuzuri::syntax::{Edition, SourceKind};
    for edition in [Edition::E2026, Edition::E2027] {
        for source in [
            "let (a, b) = (20, 22)\na + b\n",
            "let (a, _): (i64 * string) = (42, \"ok\")\na\n",
            "record Point { x: i64, y: string }\nlet p = Point { x: 10, y: \"hello\" }\nlet Point { x: x, y: y } = p\nx + String.len (ref y)\n",
            "union Boxed = Wrap of i64\nlet Wrap n = Wrap 42\nn\n",
            "const def sum_pair :: (i64 * i64) -> i64\nfn sum_pair pair =\n    let (a, b) = pair\n    a + b\nconst TOTAL: i64 = sum_pair (20, 22)\nTOTAL\n",
            "def main :: unit -> i32 = \\() ->\n    let (a, b) = (20i32, 22i32)\n    do! IO.puts (str (a + b))\n    0\n",
        ] {
            let module = tsuzuri::analyze_with_edition(source, edition).expect(source);
            let _ = tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console).expect(source);
        }

        // Refutable `let` patterns are E1021 in every edition.
        for (source, missing) in [
            ("let Maybe.Some x = Maybe.Some 1\nx\n", "None"),
            ("let [a, b] = [1, 2]\na + b\n", "_"),
            ("let 0 = 0\n1\n", "_"),
        ] {
            let error = tsuzuri::analyze_with_edition(source, edition).unwrap_err();
            assert_eq!(error.code, "E1021", "{edition}: {source}");
            assert_eq!(error.kind, Some("refutable_binding_pattern"));
            assert_eq!(
                error.message,
                format!("pattern in a 'let' binding is refutable; missing: {missing}")
            );
        }

        // `let mut` stays restricted to a single identifier.
        let mut_err =
            tsuzuri::analyze_with_edition("let mut (a, b) = (1, 2)\na\n", edition).unwrap_err();
        assert_eq!(mut_err.code, "E0002");
    }

    // Partial move out of a non-Copy field works just like `match`.
    let partial_move = "record Pair { first: string, second: string }\n\
                        let p = Pair { first: \"a\", second: \"b\" }\n\
                        let Pair { first: first } = p\n\
                        String.len (ref p.first)\n";
    assert_eq!(
        tsuzuri::analyze_with_edition(partial_move, Edition::E2027)
            .unwrap_err()
            .code,
        "E1012"
    );

    // Formatting preserves `let <pattern> [: Type] = <expr>` without rewriting to `match`.
    let formatted_source = "let (a, b): (i64 * i64) = (20, 22)\na + b\n";
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", formatted_source, SourceKind::Code).unwrap();
    assert_eq!(formatted.formatted, formatted_source);
    assert!(!formatted.changed);
}

#[test]
fn b16_shorthand_match_lambda_semantics_conventions_diagnostics_and_ir() {
    use tsuzuri::syntax::Edition;

    let emit_ir = |edition: Edition, source: &str, wasm: bool| -> String {
        let module = tsuzuri::analyze_with_edition(source, edition)
            .unwrap_or_else(|e| panic!("{edition:?}\n{source}\n{}: {}", e.code, e.message));
        assert!(
            module.warnings.is_empty(),
            "{edition:?}\n{source}\n{:?}",
            module.warnings
        );
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        ir
    };

    // 1. Single-line pipeline, multiline higher-order argument, `when` guard, `def` / `let`
    //    bindings, tuple 1-arg, nested `\match`, `Owned.function`, `let rec`, and `:? T` type test.
    for (shorthand, explicit, edition) in [
        // Single-line pipeline (Edition 2027: Read convention on callback parameter & auto-borrowed array)
        (
            "def sum_some :: [Maybe<i64>] -> i64 = \\items ->\n\
             \x20   items |> Array.map (\\match | Maybe.Some x -> x | Maybe.None -> 0) |> Array.sum\n\
             export def answer :: i64 = sum_some [Maybe.Some 10, Maybe.None, Maybe.Some 32]\n",
            "def sum_some :: [Maybe<i64>] -> i64 = \\items ->\n\
             \x20   items |> Array.map (\\arg -> match arg with | Maybe.Some x -> x | Maybe.None -> 0) |> Array.sum\n\
             export def answer :: i64 = sum_some [Maybe.Some 10, Maybe.None, Maybe.Some 32]\n",
            Edition::E2027,
        ),
        // Multiline indented higher-order callback with `ref` (shared borrow)
        (
            "union Resp = SimpleString of string | ErrorReply of string | Integer of i64\n\
             union ClientError = ServerError of string | Unexpected of i64\n\
             def decode_with :: (ref Resp -> Result<i64, ClientError>) -> Resp -> Result<i64, ClientError> =\n\
             \x20   \\handler resp -> handler resp\n\
             def run :: Resp -> i64 = \\resp ->\n\
             \x20   let out = decode_with (\\match\n\
             \x20       | SimpleString s -> Result.Ok s.length\n\
             \x20       | ErrorReply err -> Result.Error (ServerError (strdup (ref err)))\n\
             \x20       | Integer n when n > 0 -> Result.Ok n\n\
             \x20       | Integer n -> Result.Error (Unexpected n)) resp\n\
             \x20   match out with\n\
             \x20   | Result.Ok n -> n\n\
             \x20   | Result.Error _ -> -1\n\
             export def answer :: i64 = run (SimpleString \"OK\") + run (Integer 40)\n",
            "union Resp = SimpleString of string | ErrorReply of string | Integer of i64\n\
             union ClientError = ServerError of string | Unexpected of i64\n\
             def decode_with :: (ref Resp -> Result<i64, ClientError>) -> Resp -> Result<i64, ClientError> =\n\
             \x20   \\handler resp -> handler resp\n\
             def run :: Resp -> i64 = \\resp ->\n\
             \x20   let out = decode_with (\\arg -> match arg with\n\
             \x20       | SimpleString s -> Result.Ok s.length\n\
             \x20       | ErrorReply err -> Result.Error (ServerError (strdup (ref err)))\n\
             \x20       | Integer n when n > 0 -> Result.Ok n\n\
             \x20       | Integer n -> Result.Error (Unexpected n)) resp\n\
             \x20   match out with\n\
             \x20   | Result.Ok n -> n\n\
             \x20   | Result.Error _ -> -1\n\
             export def answer :: i64 = run (SimpleString \"OK\") + run (Integer 40)\n",
            Edition::E2027,
        ),
        // Multiline indented higher-order callback with owned parameter consumption
        (
            "union Resp = SimpleString of string | ErrorReply of string | Integer of i64\n\
             union ClientError = ServerError of string | Unexpected of i64\n\
             def decode_with :: (Resp -> Result<i64, ClientError>) -> own Resp -> Result<i64, ClientError> =\n\
             \x20   \\handler resp -> handler resp\n\
             def run :: own Resp -> i64 = \\resp ->\n\
             \x20   let out = decode_with (\\match\n\
             \x20       | SimpleString s -> Result.Ok s.length\n\
             \x20       | ErrorReply err -> Result.Error (ServerError err)\n\
             \x20       | Integer n when n > 0 -> Result.Ok n\n\
             \x20       | Integer n -> Result.Error (Unexpected n)) resp\n\
             \x20   match out with\n\
             \x20   | Result.Ok n -> n\n\
             \x20   | Result.Error _ -> -1\n\
             export def answer :: i64 = run (SimpleString \"OK\") + run (Integer 40)\n",
            "union Resp = SimpleString of string | ErrorReply of string | Integer of i64\n\
             union ClientError = ServerError of string | Unexpected of i64\n\
             def decode_with :: (Resp -> Result<i64, ClientError>) -> own Resp -> Result<i64, ClientError> =\n\
             \x20   \\handler resp -> handler resp\n\
             def run :: own Resp -> i64 = \\resp ->\n\
             \x20   let out = decode_with (\\arg -> match arg with\n\
             \x20       | SimpleString s -> Result.Ok s.length\n\
             \x20       | ErrorReply err -> Result.Error (ServerError err)\n\
             \x20       | Integer n when n > 0 -> Result.Ok n\n\
             \x20       | Integer n -> Result.Error (Unexpected n)) resp\n\
             \x20   match out with\n\
             \x20   | Result.Ok n -> n\n\
             \x20   | Result.Error _ -> -1\n\
             export def answer :: i64 = run (SimpleString \"OK\") + run (Integer 40)\n",
            Edition::E2027,
        ),
        // Edition 2027 [Read] convention: non-Copy shared borrow (argument remains live after call)
        (
            "def measure :: Maybe<string> -> i64 = \\match\n\
             \x20   | Maybe.Some s -> s.length\n\
             \x20   | Maybe.None -> 0\n\
             export def answer :: i64 =\n\
             \x20   let item: Maybe<string> = Maybe.Some \"hello\"\n\
             \x20   measure item + measure item\n",
            "def measure :: Maybe<string> -> i64 = \\arg ->\n\
             \x20   match arg with\n\
             \x20   | Maybe.Some s -> s.length\n\
             \x20   | Maybe.None -> 0\n\
             export def answer :: i64 =\n\
             \x20   let item: Maybe<string> = Maybe.Some \"hello\"\n\
             \x20   measure item + measure item\n",
            Edition::E2027,
        ),
        // Edition 2027 `own` convention: non-Copy ownership consumption
        (
            "def unwrap_or :: own Maybe<string> -> string = \\match\n\
             \x20   | Maybe.Some s -> s\n\
             \x20   | Maybe.None -> \"\"\n\
             export def answer :: i64 =\n\
             \x20   let s = unwrap_or (Maybe.Some \"hello\")\n\
             \x20   s.length\n",
            "def unwrap_or :: own Maybe<string> -> string = \\arg ->\n\
             \x20   match arg with\n\
             \x20   | Maybe.Some s -> s\n\
             \x20   | Maybe.None -> \"\"\n\
             export def answer :: i64 =\n\
             \x20   let s = unwrap_or (Maybe.Some \"hello\")\n\
             \x20   s.length\n",
            Edition::E2027,
        ),
        // Explicit `ref` expected function type in `let` binding
        (
            "export def answer :: i64 =\n\
             \x20   let f: ref Maybe<string> -> i64 = \\match\n\
             \x20       | Maybe.Some s -> s.length\n\
             \x20       | Maybe.None -> 0\n\
             \x20   let item: Maybe<string> = Maybe.Some \"abc\"\n\
             \x20   f (ref item) + f (ref item)\n",
            "export def answer :: i64 =\n\
             \x20   let f: ref Maybe<string> -> i64 = \\arg ->\n\
             \x20       match arg with\n\
             \x20       | Maybe.Some s -> s.length\n\
             \x20       | Maybe.None -> 0\n\
             \x20   let item: Maybe<string> = Maybe.Some \"abc\"\n\
             \x20   f (ref item) + f (ref item)\n",
            Edition::E2027,
        ),
        // Edition 2026 owned value consumption
        (
            "def unwrap_or :: Maybe<string> -> string = \\match\n\
             \x20   | Maybe.Some s -> s\n\
             \x20   | Maybe.None -> \"\"\n\
             export def answer :: i64 =\n\
             \x20   let s = unwrap_or (Maybe.Some \"hello\")\n\
             \x20   String.len (ref s)\n",
            "def unwrap_or :: Maybe<string> -> string = \\arg ->\n\
             \x20   match arg with\n\
             \x20   | Maybe.Some s -> s\n\
             \x20   | Maybe.None -> \"\"\n\
             export def answer :: i64 =\n\
             \x20   let s = unwrap_or (Maybe.Some \"hello\")\n\
             \x20   String.len (ref s)\n",
            Edition::E2026,
        ),
    ] {
        for wasm in [false, true] {
            let short_ir = emit_ir(edition, shorthand, wasm);
            let explicit_ir = emit_ir(edition, explicit, wasm);
            assert_eq!(
                short_ir, explicit_ir,
                "IR mismatch ({edition:?}, wasm={wasm})\n{shorthand}"
            );
        }
    }

    // 2. Non-Copy pipeline borrow + array stays live, nested `\match`, tuple 1-arg,
    //    `Owned.function`, `let rec`, and anonymous union `:? T` type test.
    for source in [
        "let items: [Maybe<string>] = [Maybe.Some \"hi\", Maybe.None]\n\
         let lens = items |> Array.map (\\match | Maybe.Some s -> s.length | Maybe.None -> 0)\n\
         Array.sum lens + items.length\n",
        "let f: bool -> Maybe<i64> -> i64 = \\match\n\
         \x20   | true -> \\match\n\
         \x20       | Maybe.Some x -> x\n\
         \x20       | Maybe.None -> 0\n\
         \x20   | false -> \\match\n\
         \x20       | Maybe.Some x -> -x\n\
         \x20       | Maybe.None -> 0\n\
         f true (Maybe.Some 42)\n",
        "let pair_sum: (i64 * i64) -> i64 = \\match | (a, b) -> a + b\n\
         pair_sum (20, 22)\n",
        "let f = Owned.function (\\match | Maybe.Some x -> x | Maybe.None -> 0)\n\
         Owned.call f (Maybe.Some 42)\n",
        "let rec count: [|i64|] -> i64 = \\match\n\
         \x20   | [||] -> 0\n\
         \x20   | _ :: tail -> 1 + count tail\n\
         count [|1, 2, 3|]\n",
        "let describe: (i64 | string) -> i64 = \\match\n\
         \x20   | :? i64 as n -> n\n\
         \x20   | :? string as s -> s.length\n\
         let v: (i64 | string) = \"hello\"\n\
         describe v\n",
    ] {
        emit_ir(Edition::E2027, source, false);
    }

    // 3. Moving non-Copy payload out of a borrowed `[Read]` / `ref` `\match` is rejected with E1012,
    //    and double-moving via `as` is rejected with E1012 without leaking the synthetic parameter name.
    for bad_move in [
        "def bad :: Maybe<string> -> string = \\match\n\
         \x20   | Maybe.Some s -> s\n\
         \x20   | Maybe.None -> \"\"\n",
        "def bad :: own Maybe<string> -> (string * Maybe<string>) = \\match\n\
         \x20   | (Maybe.Some s as whole) -> (s, whole)\n\
         \x20   | Maybe.None -> (\"\", Maybe.None)\n",
    ] {
        let error = tsuzuri::analyze_with_edition(bad_move, Edition::E2027).unwrap_err();
        assert_eq!(error.code, "E1012", "{bad_move}\n{}", error.message);
        assert!(
            !error.message.contains("$case"),
            "leaked synthetic name: {}",
            error.message
        );
    }

    // 4. Exhaustiveness E1021 (with quick-fix), unreachable arm W1003, and 0-arm E0002.
    let non_exhaustive = "let f: Maybe<i64> -> i64 = \\match | Maybe.Some x -> x\nf Maybe.None\n";
    let error = tsuzuri::analyze_with_edition(non_exhaustive, Edition::E2027).unwrap_err();
    assert_eq!(error.code, "E1021", "{}", error.message);
    assert_eq!(error.message, "match is not exhaustive; missing: None");
    assert!(
        error
            .fixes
            .iter()
            .any(|fix| fix.title.contains("None -> unreachable ()")),
        "expected missing-arm quick fix: {:?}",
        error.fixes
    );

    let redundant = "let f: Maybe<i64> -> i64 = \\match | Maybe.Some x -> x | Maybe.None -> 0 | _ -> 1\nf Maybe.None\n";
    let module = tsuzuri::analyze_with_edition(redundant, Edition::E2027).unwrap();
    assert_eq!(module.warnings.len(), 1, "{:?}", module.warnings);
    assert_eq!(module.warnings[0].code, "W1003");
    assert_eq!(
        &redundant[module.warnings[0].span.start..module.warnings[0].span.end],
        "_"
    );

    for empty_arms in [
        "let f = \\match\n",
        "let xs = [1]\nxs |> Array.map (\\match)\n",
        "let f = \\match\nlet x = 1\nx\n",
    ] {
        let error = tsuzuri::analyze_with_edition(empty_arms, Edition::E2027).unwrap_err();
        assert_eq!(error.code, "E0002", "{empty_arms}\n{}", error.message);
    }

    // 5. Legacy arrow lambda before `\match` in Edition 2026 stays curried and canonicalizes cleanly.
    let legacy =
        "let add = x -> \\match | Maybe.Some y -> x + y | Maybe.None -> x\nadd 1 (Maybe.Some 2)\n";
    let parsed = tsuzuri::parser::parse_with_source_all(legacy, 0, Edition::E2026).unwrap();
    assert_eq!(parsed.noncanonical.len(), 1, "{:?}", parsed.noncanonical);
    let finding = &parsed.noncanonical[0];
    assert_eq!(finding.canonical, "\\x ->");
    assert!(
        !finding.canonical.contains("$case"),
        "canonical leaked synthetic name: {}",
        finding.canonical
    );
    let mut fixed = legacy.to_owned();
    for edit in finding.edits.iter().rev() {
        fixed.replace_range(edit.span.start..edit.span.end, &edit.text);
    }
    assert!(fixed.starts_with("let add = \\x -> \\match"), "{fixed}");
    tsuzuri::analyze_with_edition(legacy, Edition::E2026).unwrap();
    let e0004 = tsuzuri::analyze_with_edition(legacy, Edition::E2027).unwrap_err();
    assert_eq!(e0004.code, "E0004", "{}", e0004.message);
    tsuzuri::analyze_with_edition(&fixed, Edition::E2027).unwrap();
}

#[test]
fn a44_byte_string_and_array_rest_exhaustiveness_and_syntax() {
    // 1. Exhaustive combinations with `[]` / `""B` and `[head, ..tail]` / `[..init, last]` / `[..]`
    for ok in [
        "def f :: ref [i64] -> i64 = \\xs ->\n    match xs with\n    | [] -> 0\n    | [h, ..t] -> h + t.length\nf [1, 2, 3]\n",
        "def f :: ref [ubyte] -> i64 = \\bs ->\n    match bs with\n    | \"\"B -> 0\n    | [h, ..t] -> h as i64 + t.length\nf \"OK\"B\n",
        "def f :: [i64] -> i64 = \\xs ->\n    match xs with\n    | [..rest] -> rest.length\nf [1, 2]\n",
        "def f :: [bool] -> i64 = \\xs ->\n    match xs with\n    | [] -> 0\n    | [true] -> 1\n    | [false] -> 2\n    | [a, ..mid, z] -> (if a then 10 else 0) + mid.length + (if z then 1 else 0)\nf [true, false]\n",
        // `[true, ..]` and `[.., false]` together cover length 1 (`[true]` and `[false]`), leaving length >= 2 `[false, .., true]` for arm 4!
        "def f :: [bool] -> i64 = \\xs ->\n    match xs with\n    | [] -> 0\n    | [true, ..] -> 1\n    | [.., false] -> 2\n    | [false, .., true] -> 3\nf [false, true]\n",
        "union Reply = SimpleString of [ubyte] | Bulk of [ubyte]\ndef f :: ref Reply -> i64 = \\r ->\n    match r with\n    | SimpleString \"OK\"B -> 1\n    | SimpleString \"PONG\"B -> 2\n    | SimpleString _ -> 3\n    | Bulk \"\\r\\n\\x00\\xff\"B -> 4\n    | Bulk [..] -> 5\nf (ref (SimpleString \"OK\"B))\n",
    ] {
        accepts(ok);
    }

    // 2. Non-exhaustive cases (`E1021`) with precise witnesses.
    missing("match [1, 2] with\n| [h, ..t] -> h + t.length", "[]");
    missing("match \"OK\"B with\n| \"OK\"B -> 1\n| \"ERR\"B -> 2", "_");
    missing(
        "match [true] with\n| [] -> 0\n| [true, ..] -> 1",
        "[false, ..]",
    );
    missing(
        "match [true] with\n| [] -> 0\n| [.., true] -> 1",
        "[.., false]",
    );
    missing(
        "match [true, false] with\n| [] -> 0\n| [_] -> 1\n| [true, .., true] -> 2\n| [false, ..] -> 3",
        "[true, .., false]",
    );
    let let_err = analyze("let [x, ..xs] = [1, 2]\nx + xs.length\n").unwrap_err();
    assert_eq!(let_err.code, "E1021");
    assert!(
        let_err.message.contains("missing: []"),
        "{}",
        let_err.message
    );

    // 3. Unreachable arms (`W1003`) across `"..."B`, fixed-length, and rest patterns.
    assert_eq!(
        unreachable("match \"OK\"B with\n| \"OK\"B -> 1\n| ['O'B, 'K'B] -> 2\n| _ -> 0"),
        ["['O'B, 'K'B]"]
    );
    assert_eq!(
        unreachable("match \"\"B with\n| [] -> 1\n| \"\"B -> 2\n| [_, ..] -> 3"),
        ["\"\"B"]
    );
    assert_eq!(
        unreachable("match \"OK\"B with\n| [_, ..] -> 1\n| \"OK\"B -> 2\n| [] -> 0"),
        ["\"OK\"B"]
    );
    assert_eq!(
        unreachable(
            "match [1, 2] with\n| [x] -> x\n| [x, y, ..] -> x + y\n| [a, ..] -> a\n| [] -> 0"
        ),
        ["[a, ..]"]
    );
    let long_lit = format!("\"{}\"B", "a".repeat(129));
    assert_eq!(
        unreachable(&format!("match \"\"B with\n| [..] -> 0\n| {long_lit} -> 1")),
        [long_lit]
    );
    // Exponential `&` + `..` Cartesian blowup stops cleanly with `E1017` instead of OOM.
    let left_row = ["[_, _, _, _, _, _, _, _, ..]"; 10].join(", ");
    let right_row = ["[.., _, _, _, _, _, _, _, _]"; 10].join(", ");
    let blowup = format!(
        "def boom :: [[i64]] -> i64 = \\xs ->\n    match xs with\n    | [{left_row}] & [{right_row}] -> 1\n    | _ -> 0\n0\n"
    );
    assert_eq!(analyze(&blowup).unwrap_err().code, "E1017");

    // 4. Syntax rejections: multiple `..` in `[...]` and `..` in list `[|...|]`.
    for bad_syntax in [
        "match [1, 2, 3] with | [a, ..r1, ..r2] -> 0 | _ -> 1\n",
        "match [1, 2, 3] with | [.., a, ..] -> a | _ -> 0\n",
        "match [|1, 2|] with | [|a, ..rest|] -> a | _ -> 0\n",
    ] {
        let err = analyze(bad_syntax).unwrap_err();
        assert_eq!(err.code, "E0002", "{bad_syntax}\n{}", err.message);
    }
}

#[test]
fn ga67_long_bytestring_and_array_patterns_with_rest() {
    for n in [127usize, 128, 129, 130, 5000] {
        let bytes = format!("\"{}\"B", "a".repeat(n));
        let wilds = vec!["_"; n].join(", ");
        let wilds_split = format!("{}, .., _", vec!["_"; n - 1].join(", "));

        // Exhaustive forms with byte literals and fixed/variadic array patterns.
        for source in [
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | {bytes} -> 1\n    | [..] -> 2\nf \"\"B\n"
            ),
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | {bytes} -> 1\n    | [] -> 2\n    | [_, ..] -> 3\nf \"\"B\n"
            ),
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [] -> 1\n    | {bytes} -> 2\n    | [_, ..] -> 3\nf \"\"B\n"
            ),
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [{wilds}] -> 1\n    | [..] -> 2\nf \"\"B\n"
            ),
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [{wilds_split}] -> 1\n    | [..] -> 2\nf \"\"B\n"
            ),
            format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [{wilds}, ..] -> 1\n    | [..] -> 2\nf \"\"B\n"
            ),
            format!(
                "{MAYBE}def f :: ref Maybe<[i8u]> -> i64 = \\m ->\n    match m with\n    | Some {bytes} -> 1\n    | Some [..] -> 2\n    | None -> 3\nf None\n"
            ),
            format!(
                "def f :: (ref [i8u] * bool) -> i64 = \\p ->\n    match p with\n    | ({bytes}, true) -> 1\n    | ([..], _) -> 2\nlet bs = \"\"B\nf (ref bs, false)\n"
            ),
        ] {
            accepts(&source);
        }

        // Unreachable arms (`W1003`).
        assert_eq!(
            unreachable(&format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [..] -> 1\n    | {bytes} -> 2\nf \"\"B\n"
            )),
            [bytes.as_str()]
        );
        assert_eq!(
            unreachable(&format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [] -> 1\n    | [_, ..] -> 2\n    | {bytes} -> 3\nf \"\"B\n"
            )),
            [bytes.as_str()]
        );
        let wilds_pat = format!("[{wilds}]");
        assert_eq!(
            unreachable(&format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [] -> 1\n    | [_, ..] -> 2\n    | {wilds_pat} -> 3\nf \"\"B\n"
            )),
            [wilds_pat.as_str()]
        );
        assert_eq!(
            unreachable(&format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | [{wilds}] -> 1\n    | {bytes} -> 2\n    | _ -> 3\nf \"\"B\n"
            )),
            [bytes.as_str()]
        );
        assert_eq!(
            unreachable(&format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | {bytes} -> 1\n    | [] -> 2\n    | [_, ..] -> 3\n    | _ -> 4\nf \"\"B\n"
            )),
            ["_"]
        );

        // Non-exhaustive forms still report `E1021` with precise witnesses.
        missing(
            &format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | {bytes} -> 1\nf \"\"B\n"
            ),
            "_",
        );
        missing(
            &format!(
                "def f :: ref [i8u] -> i64 = \\bs ->\n    match bs with\n    | {bytes} -> 1\n    | [_, ..] -> 2\nf \"\"B\n"
            ),
            "[]",
        );
    }
}
