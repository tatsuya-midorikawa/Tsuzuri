use tsuzuri::{analyze_modules, llvm};

const IDENTITY: &str = include_str!("fixtures/computations/Identity.tc");
const CHOICE: &str = include_str!("fixtures/computations/Choice.tc");
const FLOW: &str = include_str!("fixtures/computations/Flow.tc");
const LAZY: &str = include_str!("fixtures/computations/Lazy.tc");
const PHRASE: &str = include_str!("fixtures/computations/Phrase.tc");

#[test]
fn parses_implicit_computation_bodies() {
    for source in [
        "def answer :: Maybe<i64>\nfn answer =\n    let! value = Some 42\n    return value",
        "def answer :: Maybe<i64>\nfn answer = { do assert true; let! value = Some 42; return value }",
        "let! value = Some 42\nreturn value",
        "Result { let! value = Ok 42; return value }",
        "Maybe { let! value = Some 42; return value }",
    ] {
        tsuzuri::parser::parse(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    }
}

#[test]
fn implicit_computation_binds_follow_source_types() {
    for source in [
        "def answer :: Maybe<i64>\nfn answer =\n    let! first = Some 20\n    let! second = Some 22\n    return first + second\nMaybe.get (answer())",
        "def answer :: bool -> Result<i64, string>\nfn answer valid =\n    let source: Result<i64, string> = if valid then Ok 20 else Error \"failure\"\n    let! first = source\n    return first + 22\nResult.get (answer true)",
        "def answer :: Maybe<i64>\nfn answer =\n    let increment: fn(i64) -> i64 = value -> value + 1\n    let! value = Some 41\n    return increment value\nMaybe.get (answer())",
        "def run :: IO<Maybe<unit>>\nfn run =\n    let! line = IO.gets ()\n    let! value = line\n    do! IO.puts value\nrun()",
        "let! line = IO.gets ()\nlet! value = line\ndo! IO.puts value",
        "let! value = IO.pure (Some \"owned\")\nlet! text = value\nreturn text",
        "def run :: IO<Maybe<i64>>\nfn run =\n    do! IO.pure ()\n    return! Some 42\nrun()",
        "do! IO.pure ()\nreturn! Some 42",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
        llvm::emit(&module, llvm::Entry::Console).unwrap();
    }
}

#[test]
fn implicit_computations_work_in_all_function_bodies() {
    let helpers = "private def choose :: bool -> i64 -> Maybe<i64>
fn choose enabled input =
    let! value = if enabled then Some input else None
    do assert enabled
    return value + 1

def answer :: i64
fn answer = Maybe.get (choose true 41)

def identity :: Capture<'a> => Maybe<'a> -> Maybe<'a>
fn identity source =
    let! value = source
    return value

def curried :: i64 -> Maybe<i64> -> Maybe<i64>
fn curried offset = \\source ->
    let! value = source
    return value + offset

def implemented_with_let :: i64 -> Maybe<i64>
let implemented_with_let = \\input ->
    let! value = Some input
    return value + 1

def rec repeated :: i64 -> Maybe<i64>
fn rec repeated count =
    let! value = Some count
    if value == 0 then return 42
    else return! repeated (value - 1)

def echo :: Capture<'a> => IO<Maybe<'a>> -> IO<Maybe<'a>>
fn echo source =
    let! option = source
    let! value = option
    return value

instance Computed<i64> {
    fn selected input =
        let! value = Some input
        return value + 1
}
";
    let traits = "class Computed<'a> {
    def selected :: 'a -> Maybe<i64>
    def defaulted :: 'a -> Maybe<i64>
    fn defaulted _input =
        let! value = Some 41
        return value + 1
}";
    let builder = format!(
        "{IDENTITY}\ndef forwarded :: Maybe<i64> -> Maybe<i64>\nfn forwarded source =\n    let! value = source\n    return value + 1"
    );
    let main = "let transform: i64 -> Maybe<i64> = \\input ->
    let! value = Some input
    return value + 1
let _first = Helpers.answer()
let _second = Helpers.identity (Some \"owned\")
let add_one = Helpers.curried 1
let _third = add_one (Some 41)
let _fourth = Helpers.implemented_with_let 41
let _fifth = Helpers.repeated 2
let _sixth = Computed.selected 41i64
let _seventh = Computed.defaulted 0i64
let _eighth = Builder.forwarded (Some 41)
let _ninth = transform 41
IO {
    let! value = Helpers.echo (IO.pure (Some \"owned\"))
    do! IO.puts (Maybe.get value)
}";
    let sources = [
        ("Helpers.tz", helpers),
        ("Traits.tt", traits),
        ("Builder.tc", builder.as_str()),
        ("Main.tz", main),
    ];
    let module = analyze_modules(&sources).unwrap_or_else(|error| panic!("{error:?}"));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
    for (path, source) in &sources {
        let extension = std::path::Path::new(path)
            .extension()
            .unwrap()
            .to_str()
            .unwrap();
        let kind = tsuzuri::syntax::SourceKind::from_extension(extension).unwrap();
        let formatted = tsuzuri::formatter::format_source(path, source, kind).unwrap();
        tsuzuri::parser::parse(&formatted.formatted).unwrap();
    }
}

#[test]
fn implicit_computations_preserve_cold_values_and_foreign_short_circuiting() {
    for source in [
        "def work :: IO<i64>\nfn work =\n    let! first = IO.pure 20\n    let! second = IO.pure 22\n    return first + second\nwork()",
        "def work :: IO<Maybe<i64>>\nfn work =\n    let! option = IO.pure (Some 20)\n    let! first = option\n    let! second = IO.pure 22\n    return first + second\nwork()",
        "let! first = IO.pure 20\nlet! second = Some 22\ndo! IO.puts (first + second)",
        "def main :: unit -> i32 = \\() ->\n    let mut sum = 0\n    for number in [20, 22] do\n        let! value = IO.pure number\n        sum = sum + value\n    while false do do! IO.pure ()\n    do! IO.puts (str sum)\n    0\n",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
}

#[test]
fn implicit_match_and_applicative_bindings_select_source_builders() {
    for source in [
        "def answer :: Maybe<i64>\nfn answer =\n    let! mut first: i64 = Some 20\n    and! second = Some 21\n    first = first + 1\n    return first + second\nMaybe.get (answer())",
        "def answer :: Maybe<i64>\nfn answer =\n    let! first = Some 20\n    and! second = Some 22\n    return first + second\nMaybe.get (answer())",
        "def run :: IO<Maybe<i64>>\nfn run =\n    let! first = Some 20\n    and! second = Some 22\n    do! IO.puts (first + second)\n    return first + second\nrun()",
        "let! source = IO.pure (Some (20, 22))\nmatch! source with\n| (first, second) ->\n    do! IO.puts (first + second)",
        "def answer :: Maybe<i64>\nfn answer =\n    match! Some true with\n    | true -> return 42\n    | false -> return 0\nMaybe.get (answer())",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
        let formatted =
            tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
                .unwrap();
        analyze_modules(&[("Main.tz", &formatted.formatted)]).unwrap();
    }
}

#[test]
fn implicit_builders_use_signatures_and_generic_composition_operations() {
    let deferred = "record Action<'a> { work: unit -> 'a }
        def Return :: Capture<'a> => 'a -> Action<'a>
        fn Return value = Action { work: \\() -> value }
        def Bind :: Action<'a> -> ('a -> Action<'b>) -> Action<'b>
        fn Bind source next = Action { work: \\() -> (next (source.work ())).work () }
        def Zero :: Action<unit>
        fn Zero = Return ()
        def Delay :: (unit -> Action<'a>) -> Action<'a>
        fn Delay source = Action { work: \\() -> (source ()).work () }
        def Using :: (('a -> 'b) -> 'c) -> ('a -> Action<'b>) -> Action<'c>
        fn Using source next = Action { work: \\() -> source (value -> (next value).work ()) }";
    for (builder, source) in [
        (
            deferred,
            "def answer :: Deferred.Action<Maybe<i64>>\nfn answer =\n    let! first = Deferred.Return 20\n    let! second = Some 22\n    return first + second\nMaybe.get ((answer()).work ())",
        ),
        (
            deferred,
            "def answer :: Maybe<Result<i64, string>>\nfn answer =\n    let! first = Some 20\n    let second: Result<i64, string> = Ok 22\n    let! value = second\n    return first + value\nResult.get (Maybe.get (answer()))",
        ),
    ] {
        let module = analyze_modules(&[("Deferred.tc", builder), ("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

#[test]
fn implicit_computations_reject_ambiguity_and_preserve_safety_limits() {
    let builder = "def Return :: 'a -> Maybe<'a>\nfn Return value = Some value\ndef Bind :: Maybe<'a> -> ('a -> Maybe<'b>) -> Maybe<'b>\nfn Bind value next = Maybe.bind next value";
    let error = analyze_modules(&[
        ("First.tc", builder),
        ("Second.tc", builder),
        ("Main.tz", "let! value = Some 42\nreturn value"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1018");
    assert!(error.message.contains("ambiguous"));
    analyze_modules(&[
        ("First.tc", builder),
        ("Second.tc", builder),
        ("Main.tz", "Maybe { let! value = Some 42; return value }"),
    ])
    .unwrap();
    for (source, code) in [
        ("let! value = 42\nreturn value", "E1018"),
        (
            "def answer :: Maybe<i64>\nfn answer =\n    let mut counter = 0\n    let! value = Some 42\n    counter = value\n    return counter",
            "E1014",
        ),
        (
            "def answer :: Maybe<i64>\nfn answer =\n    let work = Owned.function (\\() -> 22)\n    let! first = Some 20\n    let! second = Some (Owned.call (ref work) ())\n    return first + second",
            "E1005",
        ),
        (
            "def work :: Maybe<i64>\nfn work =\n    let source = Some \"21\"\n    let! first = source\n    let! second = source\n    return first.length + second.length",
            "E1012",
        ),
        (
            "def answer :: Maybe<i64>\nfn answer =\n    let! first = Some 1\n    and! second = Some first\n    return second",
            "E1002",
        ),
    ] {
        let error = analyze_modules(&[("Main.tz", source)]).unwrap_err();
        assert_eq!(error.code, code, "{source}\n{error:?}");
    }
    for (result, binding) in [("Maybe<i64>", "Some 1"), ("IO<i64>", "IO.pure 1")] {
        let source = format!(
            "def answer :: {result}\nfn answer =\n{}    return 42",
            format!("    let! _value = {binding}\n").repeat(128)
        );
        assert_eq!(
            analyze_modules(&[("Main.tz", &source)]).unwrap_err().code,
            "E0002"
        );
    }
}

#[test]
fn recognizes_optional_builder_operations_and_try_expressions() {
    for operation in ["MergeSources", "BindReturn", "Bind2"] {
        analyze_modules(&[(
            "Only.tc",
            &format!("def {operation} :: i64 -> i64\nfn {operation} value = value"),
        )])
        .unwrap();
    }
    // `try` is an expression of type `Result`, not a builder operation, and
    // it always has `with` arms.
    for (source, code) in [
        ("Identity { try 1 with | _ -> 0 }", "E1003"),
        ("Identity { try return 1 with | _ -> return 0 }", "E1023"),
        ("Identity { try return 1 finally () }", "E0002"),
    ] {
        assert_eq!(
            analyze_modules(&[("Identity.tc", IDENTITY), ("Main.tz", source)])
                .unwrap_err()
                .code,
            code,
            "{source}"
        );
    }
    // B07: use and use! bind values whose type implements Drop.
    for source in [
        "Identity { use value = 1il; return value }",
        "Identity { use! value = 1il; return value }",
    ] {
        let error = analyze_modules(&[("Identity.tc", IDENTITY), ("Main.tz", source)]).unwrap_err();
        assert_eq!(error.code, "E1005", "{source}");
        assert!(
            error
                .message
                .starts_with("'use' needs a value whose type implements Drop; i64 does not"),
            "{source}\n{}",
            error.message
        );
    }
    analyze_modules(&[(
        "Main.tz",
        "fn use(value: i64) -> i64 { value }\nfn try(value: i64) -> i64 { value }\nuse 20 + try 22",
    )])
    .unwrap();
}

#[test]
fn match_bang_uses_bind_and_normal_pattern_semantics() {
    for source in [
        "Maybe.get (Maybe { match! Some 1 with | 1 -> return 42 | _ -> return 0 })",
        "let result: Result<i64, string> = Result { match! Ok (20, 22) with | (left, right) -> return left + right }\nResult.get result",
        "let missing: Maybe<i64> = None\nlet result: Maybe<i64> = Maybe { match! missing with | _ -> return 1 / 0 }\nMaybe.is_none (ref result)",
        "Maybe {\n    match! Some \"owned\" with\n    | value when value.length == 5 ->\n        let! other = Some \"text\"\n        return value + other\n    | value -> return value\n}",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
        let formatted =
            tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
                .unwrap();
        analyze_modules(&[("Main.tz", &formatted.formatted)]).unwrap();
    }
    let source = "Maybe { match! Some true with | true -> return 42 }";
    assert_eq!(
        analyze_modules(&[("Main.tz", source)]).unwrap_err().code,
        "E1021"
    );
}

#[test]
fn applicative_bindings_use_optional_fused_operations() {
    let fallback = "def Return :: 'a -> 'a\nfn Return value = value\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\ndef MergeSources :: 'a -> 'b -> ('a * 'b)\nfn MergeSources left right = (left, right)";
    let fused = format!(
        "{fallback}\ndef BindReturn :: 'a -> ('a -> 'b) -> 'b\nfn BindReturn value next = next value\ndef Bind2 :: 'a -> 'b -> ('a -> 'b -> 'c) -> 'c\nfn Bind2 left right next = next left right"
    );
    for (builder, operation, source) in [
        (
            &fused,
            "BindReturn",
            "Builder { let! value = 41; return value + 1 }",
        ),
        (
            &fused,
            "Bind2",
            "Builder { let! left = 20 and! right = 22; return left + right }",
        ),
        (
            &fused,
            "Bind2",
            "Builder { let! mut left: i64 = 20 and! right = 21; return { left = left + 1; left + right } }",
        ),
        (
            &fallback.to_owned(),
            "MergeSources",
            "Builder { let! left = 20 and! right = 22; return left + right }",
        ),
        (
            &fused,
            "MergeSources",
            "Builder { let! left = 10 and! middle = 20 and! right = 12; return left + middle + right }",
        ),
        (
            &fallback.to_owned(),
            "MergeSources",
            "Builder { let! mut left: i64 = 20 and! right: i64 = 21; left = left + 1; return left + right }",
        ),
    ] {
        let module = analyze_modules(&[("Builder.tc", builder), ("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert!(
            ir.contains(&format!("@tz.fn.Builder.{operation}")),
            "{operation}"
        );
        let formatted =
            tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
                .unwrap();
        analyze_modules(&[("Builder.tc", builder), ("Main.tz", &formatted.formatted)]).unwrap();
    }
    analyze_modules(&[(
        "Main.tz",
        "Maybe.get (Maybe { let! left = Some 20 and! right = Some 22; return left + right })",
    )])
    .unwrap();
    analyze_modules(&[("Main.tz", "let result: Result<i64, string> = Result { let! left = Ok 20 and! right = Ok 22; return left + right }\nResult.get result")]).unwrap();
    analyze_modules(&[("Identity.tc", IDENTITY), ("Main.tz", "fn try(value: unit) -> unit { value }\nIdentity { try (match 1 with | _ -> ()); return 42 }")]).unwrap();
    assert_eq!(
        analyze_modules(&[
            ("Identity.tc", IDENTITY),
            (
                "Main.tz",
                "Identity { let! left = 20 and! right = 22; return left + right }"
            )
        ])
        .unwrap_err()
        .code,
        "E1018"
    );
    assert_eq!(
        analyze_modules(&[
            ("Builder.tc", &fused),
            (
                "Main.tz",
                "Builder { let! left = 1 and! right = left; return right }"
            )
        ])
        .unwrap_err()
        .code,
        "E1002"
    );
    assert_eq!(
        analyze_modules(&[
            ("Builder.tc", &fused),
            (
                "Main.tz",
                "Builder { let! left = 1 and! left = 2; return left }"
            )
        ])
        .unwrap_err()
        .code,
        "E1001"
    );
}

#[test]
fn result_propagation_operations_exist() {
    let module = analyze_modules(&[(
        "Main.tz",
        "let option = Maybe.Run (Maybe.Delay (_ ->
             Maybe.Combine (Maybe.Zero()) (_ ->
                 Maybe.Bind (Maybe.Return 20) (value -> Maybe.ReturnFrom (Some value)))))
         let result: Result<i64, string> = Result.Run (Result.Delay (_ ->
             Result.Combine (Result.Zero()) (_ ->
                 Result.Bind (Result.Return 22) (value -> Result.ReturnFrom (Ok value)))))
         Maybe.get option + Result.get result",
    )])
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn standard_builders_compose_without_local_builder_files() {
    let module = analyze_modules(&[(
        "Main.tz",
        "let option = Maybe {
               for _n in [1, 2] do do! Some ()
             return! Maybe { let! n = Some 20; return n }
         }
         let result: Result<i64, string> = Result {
             while false do do! Ok ()
             let! n = Ok 22
             return n
         }
         Maybe.get option + Result.get result",
    )])
    .unwrap();
    assert!(module.warnings.is_empty());
    llvm::emit(&module, llvm::Entry::Library).unwrap();
}

#[test]
fn maybe_result_builder_expansion() {
    for source in [
        "Maybe.get (Maybe { let! left = Some 20; let! right = Some 22; return left + right })",
        "Maybe { let! _: unit = None; return 1i64 / 0 }",
        "Result { let! _: unit = Error 42i64; return 1i64 / 0 }",
        "Maybe.get (Maybe { let! mut value = Some 20; value = value + 2; do! Some (); return! Some (value + 20) })",
        "let value: Result<i64, string> = Result { let first = 20; assert true; do! Ok (); let! second = Ok 22; return first + second }\nResult.get value",
        "Result.get (Result { let! value = Maybe.to_result 42i64 (Some 20); return value + 22 })",
        "let result: Result<i64, string> = Ok 42i64\nMaybe.get (Maybe { let! value = Result.to_maybe result; return value })",
        "Maybe { if true { do! Some () } else { do! None }; for value in [1, 2] do do! Some (); while false do do! Some (); return 42 }",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

#[test]
fn result_builder_rejects_mismatched_error_types() {
    for (source, code) in [
        (
            "Result { let! _: unit = Error \"bad\"; let! _: unit = Error 1i64; return 0i64 }",
            "E1003",
        ),
        (
            "Maybe { let! value = Error \"bad\"; return value }",
            "E1003",
        ),
        ("Result { let! value = None; return value }", "E1003"),
        ("let value = Maybe { return None }\n()", "E1015"),
        ("Result { if true { return 1i64 } }", "E1003"),
        ("Maybe { if true { return 1i64 } }", "E1003"),
        ("Maybe { do! Some 1i64; return 42 }", "E1003"),
        ("Result { do! Ok 1i64; return 42 }", "E1003"),
        (
            "Maybe { for text in [\"owned\"] do do! Some (); return 1 }",
            "E1005",
        ),
    ] {
        let error = analyze_modules(&[("Main.tz", source)]).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

fn sources(main: &str) -> [(&str, &str); 6] {
    [
        ("Identity.tc", IDENTITY),
        ("Choice.tc", CHOICE),
        ("Flow.tc", FLOW),
        ("Lazy.tc", LAZY),
        ("Phrase.tc", PHRASE),
        ("Main.tz", main),
    ]
}

fn accepts(source: &str) -> String {
    let module = analyze_modules(&sources(source))
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    ir
}

fn rejects(source: &str, code: &str) -> tsuzuri::diagnostic::Diagnostic {
    let error = analyze_modules(&sources(source)).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error
}

#[test]
fn composes_generic_bind_return_return_from_and_unit_bind() {
    accepts(
        "Identity {
             let! first = Identity { return 20 }
             let! mut second: i64 = 21
             second = second + 1
             do! Identity {}
             return! Identity { return first + second }
         }",
    );
    accepts("Identity {\r\nlet! n = 42\r\nreturn n\r\n}");
    accepts("Identity { let _ = 1; }");
    accepts("Identity { let! _ = 1; }");
    accepts("Identity { do! (); }");
    accepts("let result: [i32] = Identity { return [] }\nresult.length");
    accepts(
        "def pure :: 'a -> 'a
         fn pure value = Identity { return value }
         let number: i32 = pure 42
         let text = pure \"owned\"
         number",
    );
}

#[test]
fn preserves_ordinary_bindings_shadowing_annotations_and_curried_results() {
    accepts(
        "let Identity = 1
         let Bind = 2
         Identity {
             let! Identity = 20
             let! Bind = 22
             let! Bind: i64 = Bind
             return Identity + Bind
         }",
    );
    accepts(
        "let f: i64 -> i64 = Identity { return n -> n + 1 }
         f 41",
    );
    accepts(
        "let work = Identity { return Owned.function (\\() -> 42) }
         Owned.call (ref work) ()",
    );
    accepts(
        "let text = \"hello\"
         Identity { let! size = text.length; return size }",
    );
}

#[test]
fn translates_yield_combine_branches_loops_delay_and_run() {
    let ir = accepts(
        "Flow {
             yield 1
             yield! 2
             if false { yield 100 }
             if true { yield 3 } else if false { yield 100 } else { yield 200 }
             for n in [4, 5, 6] { yield n }
             while false { yield 1000 }
             return 21
         }",
    );
    for operation in [
        "Delay",
        "Run",
        "Combine",
        "For",
        "While",
        "Yield",
        "YieldFrom",
    ] {
        assert!(
            ir.contains(&format!("@tz.fn.Flow.{operation}")),
            "{operation}"
        );
    }
    accepts("Flow {}");
    accepts("Flow { if false { return 1 } }");
    accepts("Flow { let x = if true { 40 } else { 0 }; return x + 2 }");
    accepts("Flow { for _ in [] { yield 1 }; yield 42 }");
    accepts("Flow { assert true; }");
    accepts("Flow { do! (); return 42 }");
    accepts("let delayed: unit -> i64 = Lazy { return 42 }\ndelayed ()");
}

#[test]
fn supports_nested_builders_records_and_builtin_builders() {
    accepts(
        "let result = Choice {
             let! x = Choice { return 20 }
             return Identity { return x + 22 }
         }
         result.value",
    );
    accepts("Maybe.get (Maybe { let! n = Maybe { return Identity { return 42 } }; return n })");
    accepts("Identity { return Maybe.get (Maybe { return 42 }) }");
    accepts(
        "record Empty {}
         record R { value: i64 }
         let _ = Empty {}
         let _ = R { value: Identity { return 42 } }
         let _ = Choice.Result { valid: false, value: 0 }
         Identity {}",
    );
    accepts("Flow { yield Flow { yield 20 }; return Identity { return 22 } }");
}

#[test]
fn preserves_owned_values_and_borrow_lifetimes() {
    accepts(
        "let text = \"hello\"
         let result = Phrase { let! prefix = text; return prefix + \" world\" }
         result.length",
    );
    accepts(
        "let n = 42
         let r = &n
         let result: &i64 = Identity { return r }
         *result",
    );
    accepts(
        "let n = 42\nlet r = &n\nlet result: &i64 = Identity { let! value = r; return value }\n*result",
    );
    rejects(
        "let text = \"owned\"\nlet _ = Phrase { return text }\ntext",
        "E1012",
    );
    rejects(
        "let mut n = 1\nIdentity { let! x = 1; n = x; return n }",
        "E1014",
    );
    rejects(
        "let mut n = 1\nlet r = &mut n\nIdentity { let! x = 1; return *r + x }",
        "E1005",
    );
    rejects(
        "let work = Owned.function (\\() -> 42)\nIdentity { let! x = 1; return Owned.call (ref work) () + x }",
        "E1005",
    );
    rejects("Identity { let! x = 1; return &x }", "E1013");
    rejects("let r = Lazy { let x = 1; return &x }\nr ()", "E1013");
    rejects(
        "let mut n = 1
         let r = &n
         let later = Lazy { return *r }
         let _ = { n = 2; }
         later ()",
        "E1014",
    );
}

#[test]
fn reports_missing_operations_and_wrong_signatures_at_the_use_site() {
    for (source, operation) in [
        ("Identity { yield 1 }", "Yield"),
        ("Identity { yield! 1 }", "YieldFrom"),
        ("Identity { for n in [1] { return n } }", "For"),
        ("Identity { while false { return () } }", "Delay"),
        ("Identity { if true { return () }; return () }", "Combine"),
    ] {
        let error = rejects(source, "E1018");
        assert!(error.message.contains(operation), "{}", error.message);
        assert_eq!(error.span.source, Some(5));
    }
    rejects("Missing { return 42 }", "E1018");
    rejects("Choice { let! n = 42; return n }", "E1003");
    rejects("Identity { let! n: bool = 42; return n }", "E1003");
    rejects("Identity { do! 42; return () }", "E1003");
    rejects("Flow { while 42 { yield 1 } }", "E1003");
    rejects("Identity { 42 }", "E1003");
    rejects("Identity { if 1 { return 1 } else { return 2 } }", "E1003");
}

#[test]
fn requires_exact_operation_names_arities_and_thunk_types_without_defaults() {
    for (builder, main, code, message) in [
        (
            "def Return :: 'a -> 'a\nfn Return value = value",
            "Builder {}",
            "E1018",
            "Zero",
        ),
        (
            "def Return :: 'a -> 'a\nfn Return value = value",
            "Builder { return! 42 }",
            "E1018",
            "ReturnFrom",
        ),
        (
            "def Yield :: i64 -> i64\nfn Yield value = value",
            "Builder { yield 1; yield 2 }",
            "E1018",
            "Combine",
        ),
        (
            "def Zero :: unit -> unit\nfn Zero value = value",
            "Builder {}",
            "E1006",
            "argument",
        ),
        (
            "def Return :: i64\nfn Return = 42",
            "Builder { return 1 }",
            "E1006",
            "argument",
        ),
        (
            "def Return :: i64 -> i64\nfn Return n = n\ndef Delay :: (i64 -> i64) -> i64\nfn Delay body = body 0",
            "Builder { return 42 }",
            "E1003",
            "unit",
        ),
        (
            "def Return :: i64 -> i64\nfn Return n = n\ndef Run :: bool -> i64\nfn Run flag = 42",
            "Builder { return 42 }",
            "E1003",
            "bool",
        ),
    ] {
        let error = analyze_modules(&[("Builder.tc", builder), ("Main.tz", main)]).unwrap_err();
        assert_eq!(error.code, code, "{main}: {}", error.message);
        assert!(error.message.contains(message), "{main}: {}", error.message);
        assert_eq!(error.span.source, Some(1));
    }
    let error = analyze_modules(&[
        (
            "Builder.tc",
            "def Return :: i64 -> i64\nfn Return n = n\ndef Return :: i64 -> i64",
        ),
        ("Main.tz", "42"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1001");
}

#[test]
fn supports_partial_worker_definitions_and_custom_iteration_source_types() {
    let builder = "def Return :: i64 -> i64
             let Return = value -> value
             def Bind :: i64 -> (i64 -> i64) -> i64
             fn Bind value = { let adjusted = value + 1; next -> next adjusted }
             def For :: [|i64|] -> (i64 -> i64) -> i64
             fn For values body = body values[0]";
    let module = analyze_modules(&[
        ("Builder.tc", builder),
        (
            "Main.tz",
            "Builder { for value in [|40|] { let! next = value; return next + 1 } }",
        ),
    ])
    .unwrap();
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    // A qualified name binds nothing in a builder's `for` either.
    let error = analyze_modules(&[
        ("Builder.tc", builder),
        (
            "Main.tz",
            "Builder { for foo::Bar in [|40|] { let! next = 1; return next + 1 } }",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1020", "{}", error.message);
}

#[test]
fn implicit_bodies_do_not_relax_malformed_computation_syntax() {
    for source in [
        "for n in [1] { n }",
        "while false {}",
        "Identity { return 1; return 2 }",
        "Identity { return! 1; let x = 2 }",
        "Identity { let x = 1 let y = 2; return x + y }",
    ] {
        rejects(source, "E0002");
    }
    rejects("yield 1", "E1018");
    for source in ["return 1", "Identity { let x = { return 1 }; return x }"] {
        rejects(source, "E1023");
    }
    for source in [
        "Identity { let f = n -> { return n }; return f 1 }",
        "Identity { do () }",
    ] {
        accepts(source);
    }
}

#[test]
fn enforces_file_kinds_and_one_module_or_builder_per_stem() {
    for (name, source, code) in [
        ("Classes.tz", "class C<'a> { def f :: 'a -> 'a }", "E1018"),
        ("Builder.tc", "class C<'a> { def f :: 'a -> 'a }", "E1018"),
        ("Classes.tt", "record R {}", "E1018"),
        ("Classes.tt", "def f :: i64\nfn f = 1", "E1018"),
        (
            "Classes.tt",
            "instance Add<bool> { fn add a b = a }",
            "E1018",
        ),
        ("Main.tt", "42", "E1018"),
        (
            "Main.tc",
            "def Return :: i64 -> i64\nfn Return n = n\n42",
            "E2004",
        ),
        ("Empty.tc", "", "E1018"),
        ("Helper.tc", "def helper :: i64\nfn helper = 1", "E1018"),
    ] {
        let error = analyze_modules(&[(name, source)]).unwrap_err();
        assert_eq!(error.code, code, "{name}: {}", error.message);
        assert_eq!(error.span.source, Some(0));
    }
    let error = analyze_modules(&[("Same.tz", ""), ("Same.tt", "")]).unwrap_err();
    assert_eq!(error.code, "E1011");
    let error = analyze_modules(&[("Same.tc", IDENTITY), ("Same.tz", "")]).unwrap_err();
    assert_eq!(error.code, "E1011");
    let error = analyze_modules(&[
        ("Identity.tz", IDENTITY),
        ("Main.tz", "Identity { return 1 }"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1018");
    let error = analyze_modules(&[("Vec.tc", IDENTITY)]).unwrap_err();
    assert_eq!(error.code, "E1011");
}

#[test]
fn resolves_multiple_type_classes_from_one_file_in_code_and_builders() {
    let module = analyze_modules(&[
        ("Main.tz", "Scored { return 42i32 }"),
        (
            "Scored.tc",
            "def Return :: (Traits.Score<'a>, Traits.Size<'a>) => &'a -> i64
             fn Return value = Traits.Score.score value + Traits.Size.size value",
        ),
        (
            "Traits.tt",
            "class Score<'a> { def score :: &'a -> i64 }
             class Size<'a> { def size :: &'a -> i64 }",
        ),
        (
            "Instances.tz",
            "instance Traits.Score<i32> { fn score n = (*n) as i64 }
             instance Traits.Size<i32> { fn size n = 0 }",
        ),
    ]);
    assert!(module.is_err(), "Return requires a borrow, not a value");
    let module = analyze_modules(&[
        ("Main.tz", "let n = 42i32\nScored { return &n }"),
        (
            "Scored.tc",
            "def Return :: (Traits.Score<'a>, Traits.Size<'a>) => &'a -> i64
             fn Return value = Traits.Score.score value + Traits.Size.size value",
        ),
        (
            "Traits.tt",
            "class Score<'a> { def score :: &'a -> i64 }
             class Size<'a> { def size :: &'a -> i64 }",
        ),
        (
            "Instances.tz",
            "instance Traits.Score<i32> { fn score n = (*n) as i64 }
             instance Traits.Size<i32> { fn size n = 0 }",
        ),
    ])
    .unwrap();
    llvm::emit(&module, llvm::Entry::Console).unwrap();
}

#[test]
fn checks_unused_builder_bodies_and_does_not_use_tc_main_as_an_entry() {
    let error = analyze_modules(&[
        ("Bad.tc", "def Return :: i64 -> i64\nfn Return n = true"),
        ("Main.tz", "42"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1003");
    assert_eq!(error.span.source, Some(0));
    let module = analyze_modules(&[(
        "Main.tc",
        "def Return :: 'a -> 'a\nfn Return n = n\ndef main :: i64\nfn main = 42",
    )])
    .unwrap();
    assert!(module.entry.is_none());
}

#[test]
fn bounds_computation_syntax_and_expansion() {
    rejects(
        &format!("{}1{}", "Identity { return ".repeat(200), " }".repeat(200)),
        "E0002",
    );
    rejects(
        &format!("Identity {{ {}return 1 }}", "let! x = 1; ".repeat(200)),
        "E0002",
    );
    rejects(
        &format!("Flow {{ {}yield 1 }}", "yield 1; ".repeat(200)),
        "E0002",
    );
    rejects(
        &format!(
            "Flow {{ {}{{ yield 1 }} }}",
            "if false { yield 0 } else ".repeat(200)
        ),
        "E0002",
    );
    accepts(&format!(
        "Identity {{ {}return 42 }}",
        "let x = 1; ".repeat(200)
    ));
}

#[test]
fn bounds_nested_builder_expansion_not_just_source_syntax() {
    accepts(&format!(
        "{}42{}",
        "Flow { return ".repeat(25),
        " }".repeat(25)
    ));
    for source in [
        format!("{}42{}", "Flow { return ".repeat(26), " }".repeat(26)),
        format!("{}42{}", "Flow { return ".repeat(32), " }".repeat(32)),
        format!(
            "{}{}42{}{}",
            "Identity.Return(".repeat(32),
            "Flow { return ".repeat(20),
            " }".repeat(20),
            ")".repeat(32)
        ),
    ] {
        tsuzuri::parser::parse(&source).unwrap();
        let error = analyze_modules(&sources(&source)).err();
        assert!(
            error.is_some(),
            "nested generated continuations must respect the depth limit"
        );
        assert_eq!(error.unwrap().code, "E0002");
    }
}

#[test]
fn runtime_fixture_lowers_deterministically_for_both_targets() {
    let mut sources = sources(include_str!("fixtures/computations/Main.tz")).to_vec();
    sources.extend([
        (
            "Optimization.tz",
            include_str!("fixtures/computations/Optimization.tz"),
        ),
        ("Skew.tc", include_str!("fixtures/computations/Skew.tc")),
        ("Traits.tt", include_str!("fixtures/computations/Traits.tt")),
        ("First.tc", include_str!("fixtures/computations/First.tc")),
        (
            "JustOnce.tc",
            include_str!("fixtures/computations/JustOnce.tc"),
        ),
        (
            "RunOnly.tc",
            include_str!("fixtures/computations/RunOnly.tc"),
        ),
    ]);
    let module = analyze_modules(&sources).unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
}

#[test]
fn deterministic_computation_mutations_do_not_panic() {
    let mut seed = 0x1428_5714_u32;
    let mut mutated = Vec::new();
    for original in [
        "Identity { let! value: i64 = 20; do! (); return value + 22 }",
        "Flow { for n in [1, 2] { yield n }; while false { yield 3 }; return 4 }",
        "Choice { if true { return 42 } else { let! n = Choice {}; return n } }",
        "let body = Lazy { return Phrase { yield \"a\"; yield! \"b\" } }\n(body ()).length",
    ] {
        for _ in 0..500 {
            let mut bytes = original.as_bytes().to_vec();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let position = seed as usize % bytes.len();
                match seed % 3 {
                    0 => {
                        bytes.remove(position);
                    }
                    1 => bytes.insert(position, (32 + seed % 95) as u8),
                    _ => bytes[position] = (32 + seed % 95) as u8,
                }
            }
            mutated.push(String::from_utf8(bytes).unwrap());
        }
    }
    // The inputs are generated in order above, so the set is the same on every run; only the analysis is spread over threads.
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let mutated = &mutated;
            scope.spawn(move || {
                for source in mutated.iter().skip(worker).step_by(workers) {
                    if let Ok(module) = analyze_modules(&sources(source)) {
                        llvm::emit(&module, llvm::Entry::Library).unwrap();
                    }
                }
            });
        }
    });
}

#[test]
fn entry_statements_before_the_first_bind_run_directly() {
    for source in [
        "let mut n = 0\nwhile n < 3 do\n    n = n + 1\ndo! IO.puts $\"n={n}\"\nn\n",
        "let mut n = 0\nfor i in 1 ..= 3 do\n    n = n + i\ndo! IO.puts $\"n={n}\"\nn\n",
        "let mut n = 0\nif n == 0 then\n    n = 4\ndo! IO.puts $\"n={n}\"\nn\n",
        "let mut n = 0\nif n == 0 then n = 4\ndo! IO.puts $\"n={n}\"\nn\n",
        "let mut n = 0\nwhile n < 3 do\n    n = n + 1\nlet label = $\"n={n}\"\ndo! IO.puts label\nn\n",
        "let rec step = \\k -> if k <= 0 then 0 else 1 + step (k - 1)\nlet mut n = 0\nwhile n < 2 do\n    n = n + step 1\ndo! IO.puts $\"n={n}\"\nn\n",
        "for k in [1, 2] do\n    do! IO.puts $\"k={k}\"\ndo! IO.puts \"done\"\n0\n",
        "let mut n = 0\nwhile n < 3 do\n    n = n + 1\ndo Debug.print \"x\"\nn\n",
        "let mut n = 0\nwhile n < 3 do\n    n = n + 1\nlet! base = IO.pure 10\nn + base\n",
        "let mut n = 0\nfor _ in 1 ..= 2 do\n    let mut j = 0\n    while j < 2 do\n        j = j + 1\n        n = n + 1\ndo! IO.puts $\"n={n}\"\nn\n",
        // Combined W02 + W31: `break` inside top-level `while` before the first `do!`.
        "let mut n = 0\nwhile true do\n    n = n + 1\n    if n == 3 then break\ndo! IO.puts $\"n={n}\"\nn\n",
    ] {
        let module = analyze_modules(&sources(source))
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        let console_ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(
            console_ir,
            llvm::emit(&module, llvm::Entry::Console).unwrap()
        );
        let wasm_ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
        assert_eq!(
            wasm_ir,
            llvm::emit_target(&module, llvm::Entry::Library, true).unwrap()
        );
    }
    tsuzuri::analyze_with_edition(
        "for k in [1, 2] do\n    do! IO.puts $\"k={k}\"\ndo! IO.puts \"done\"\n0\n",
        tsuzuri::syntax::Edition::E2027,
    )
    .unwrap();

    let maybe_after = "let mut n = 0\nwhile n < 3 do\n    n = n + 1\nlet! x = Maybe.Some n\nx\n";
    let error = rejects(maybe_after, "E1018");
    assert_eq!(error.kind, Some("cannot_infer_builder"));
    assert_eq!(error.span.start, 0);

    let ends_in_do = "let mut n = 0\nwhile n < 3 do\n    n = n + 1\ndo! IO.puts $\"n={n}\"\n";
    let error = rejects(ends_in_do, "E1018");
    assert_eq!(error.kind, Some("cannot_infer_builder"));
    assert_eq!(error.span.start, 0);

    let lambda_body = "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        while n < 3 do\n            n = n + 1\n        do! IO.puts $\"n={n}\"\n        n\n    let _ = f\n    0\n";
    let error = rejects(lambda_body, "E1018");
    assert_eq!(error.kind, Some("cannot_infer_builder"));
    assert_eq!(error.span.start, lambda_body.find("let mut n = 0").unwrap());

    let nested_non_io = "let mut n = 0\nwhile n < 3 do\n    let! v = Maybe.Some 1\n    n = n + v\ndo! IO.puts $\"n={n}\"\nn\n";
    let error = rejects(nested_non_io, "E1003");
    assert_eq!(
        error.span.start,
        nested_non_io.find("Maybe.Some 1").unwrap()
    );
}

/// The result type of the entry of top-level code, as the language writes it.
fn entry_type(source: &str) -> String {
    let module = analyze_modules(&sources(source))
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let entry = &module.functions[module.entry.expect("top-level code has an entry")];
    entry.signature.result.display(&module.types())
}

#[test]
fn entry_value_after_bare_do_statements() {
    // W38: bare `do`s are unit statements, so top-level code that binds nothing keeps its last
    // expression as the entry's value, as the same code without `do` does.
    for (source, ty) in [
        ("let mut n = 0\ndo Debug.print \"x\"\nn\n", "i32"),
        ("let n = 5\ndo Debug.print \"x\"\nn\n", "i32"),
        ("let n: i64 = 5\ndo Debug.print \"x\"\nn\n", "i64"),
        ("do Debug.print \"x\"\n\"s\"\n", "string"),
        ("do Debug.print \"x\"\nIO.puts \"y\"\n", "IO<unit>"),
        (
            "let rec even = \\k -> if k == 0 then true else odd (k - 1)\nand odd = \\k -> if k == 0 then false else even (k - 1)\ndo Debug.print \"x\"\neven 4\n",
            "bool",
        ),
        // A parenthesized last expression is a value like any other.
        ("let n = 41\ndo Debug.print \"x\"\n(n + 1)\n", "i32"),
        // A last `match` whose arms are values, one of them a body with a bare `do`.
        (
            "let c = Maybe.Some 3\ndo Debug.print \"x\"\nmatch c with\n| Some v ->\n    do Debug.print \"some\"\n    v\n| None -> 0\n",
            "i32",
        ),
    ] {
        accepts(source);
        assert_eq!(entry_type(source), ty, "{source}");
    }
    // Accepted before and after, with the same entry type: code that ends in unit keeps its unit
    // statement, and an open last expression such as `unreachable ()` stays a unit statement.
    for (source, ty) in [
        ("let mut n = 0\ndo Debug.print \"x\"\n", "unit"),
        ("do Debug.print \"x\"\ndo Debug.print \"y\"\n", "unit"),
        (
            "let xs = [1, 2]\ndo Debug.print \"x\"\nDebug.print \"y\"\n",
            "unit",
        ),
        ("do Debug.print \"x\"\nunreachable ()\n", "unit"),
        ("let mut n = 0\nDebug.print \"x\"\nn\n", "i32"),
        ("let mut n = 0\ndo! IO.puts \"x\"\nn\n", "i32"),
        (
            "let n = 0\ndo if n == 0 then Debug.print \"zero\"\ndo Debug.print \"x\"\n",
            "unit",
        ),
        // The arms of a last unit `match` still run where they are written: a `do!` in one is an
        // IO action that runs in place, not a value of the arm.
        (
            "let c = Maybe.Some 3\ndo Debug.print \"x\"\nmatch c with\n| Some v ->\n    do Debug.print \"some\"\n    Debug.print (str v)\n| None -> Debug.print \"none\"\n",
            "unit",
        ),
        (
            "let c = true\ndo Debug.print \"a\"\nmatch c with\n| true -> do! IO.puts \"t\"\n| false -> ()\n",
            "unit",
        ),
        // Code that ends in `do!` builds its IO computation; the bare `do` before it is a statement.
        (
            "let mut n = 0\ndo Debug.print \"x\"\ndo! IO.puts \"y\"\n",
            "IO<unit>",
        ),
    ] {
        accepts(source);
        assert_eq!(entry_type(source), ty, "{source}");
    }
    // A computation that a builder composes still ends in a unit expression (no implicit return).
    rejects(
        "let mut n = 0\nlet! s = Maybe.Some 0\nlet! x = Maybe.Some n\nx\n",
        "E1003",
    );
    rejects("let n: i64 = 5\nlet! x = Maybe.Some n\nx\n", "E1003");
    // A last statement written with `do` is a unit statement, not the entry's value: its operand
    // must be unit, as before.
    for source in [
        "do Debug.print \"x\"\ndo 42\n",
        "do Debug.print \"x\"\ndo IO.puts \"y\"\n",
        "do 42\n",
    ] {
        let error = rejects(source, "E1003");
        assert_eq!(
            error.span.start,
            source.rfind("do ").unwrap() + 3,
            "{source}"
        );
    }
    // So is the last statement of a nested body in the value position: a block or an arm of a last
    // `match` that ends in `do expr` has no value, and its operand must be unit.
    for source in [
        "do Debug.print \"outer\"\n{ do 42i32 }\n",
        "do Debug.print \"outer\"\nmatch true with\n| true -> {\n    do Debug.print \"a\";\n    do 42\n}\n| false -> 0\n",
    ] {
        let error = rejects(source, "E1003");
        assert_eq!(
            error.span.start,
            source.rfind("do ").unwrap() + 3,
            "{source}"
        );
    }
    // After an arm that is a value, an arm that ends in `do expr` is still no value: the whole
    // `match` is the unit statement that it was, whatever type the first arm has.
    for source in [
        "do Debug.print \"outer\"\nmatch true with\n| true -> 0\n| false -> {\n    do Debug.print \"a\";\n    do 42\n}\n",
        "do Debug.print \"outer\"\nmatch false with\n| true -> 0i32\n| false -> { do 42i32 }\n",
    ] {
        let error = rejects(source, "E1003");
        assert_eq!(
            error.span.start,
            source.find("-> 0").unwrap() + 3,
            "{source}"
        );
    }
    // So are the branches of a last `if` statement of a nested body.
    let branches = "do Debug.print \"outer\"\n{ do Debug.print \"inner\"; if true then do 42i32 else do 0i32 }\n";
    let error = rejects(branches, "E1003");
    assert_eq!(error.span.start, branches.find("42i32").unwrap());
    // A nested body that ends in a unit `do` is a unit statement as before.
    let nested_unit = "do Debug.print \"outer\"\n{ do Debug.print \"in\" }\n";
    accepts(nested_unit);
    assert_eq!(entry_type(nested_unit), "unit");
    // GD38 / D1: an arm with only bare `do` statements and no binds is tried as a plain block
    // first even when its expected type is a builder's type, so both arm orders give `IO<unit>`.
    let block_first = "do Debug.print \"outer\"\nmatch false with\n| false -> {\n    do Debug.print \"arm\";\n    IO.puts \"b\"\n}\n| true -> IO.puts \"a\"\n";
    accepts(block_first);
    assert_eq!(entry_type(block_first), "IO<unit>");
    let block_second = "do Debug.print \"outer\"\nmatch true with\n| true -> IO.puts \"a\"\n| false -> {\n    do Debug.print \"arm\";\n    IO.puts \"b\"\n}\n";
    accepts(block_second);
    assert_eq!(entry_type(block_second), "IO<unit>");
}

#[test]
fn last_value_after_bare_do_in_lambdas_and_blocks() {
    // W43: a lambda or block without a result type follows the rule of top-level code (W38). Its
    // bare `do`s are unit statements, so when it binds nothing its last expression is its value.
    for source in [
        // l1
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let n = 5\n        do Debug.print \"x\"\n        n\n    f () as i32\n",
        // q2
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let n = 5\n        do Debug.print \"x\"\n        n\n    do! IO.puts (str (f ()))\n    0\n",
        // g3
        "def main :: unit -> i32 = \\() ->\n    let f = \\(x: i32) ->\n        do Debug.print \"x\"\n        x\n    f 5\n",
        // b1
        "def main :: unit -> i32 = \\() ->\n    let v = {\n        let n = 5\n        do Debug.print \"x\"\n        n\n    }\n    v as i32\n",
        // i1
        "def main :: unit -> i32 = \\() ->\n    let c = true\n    let v =\n        if c then\n            do Debug.print \"x\"\n            1\n        else\n            0\n    v\n",
        // m1
        "def main :: unit -> i32 = \\() ->\n    let c = true\n    let v =\n        match c with\n        | true ->\n            do Debug.print \"x\"\n            1\n        | false -> 0\n    v\n",
        // a1
        "def main :: unit -> i32 = \\() ->\n    let xs = [1, 2]\n    let ys = Array.map (\\x ->\n        do Debug.print \"x\"\n        x + 1) xs\n    ys[0] as i32\n",
        // t3
        "def main :: unit -> i32 = \\() ->\n    let f = \\(c: Maybe<i64>) ->\n        do Debug.print \"x\"\n        match c with\n        | Some v ->\n            do Debug.print \"some\"\n            v\n        | None -> 0\n    f (Maybe.Some 3) as i32\n",
        // j2
        "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        do Debug.print \"a\"\n        match c with\n        | true ->\n            do! IO.puts \"t\"\n            1\n        | false -> 0\n    f true\n",
        // a lambda in a lambda
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let g = \\() ->\n            do Debug.print \"g\"\n            2\n        do Debug.print \"f\"\n        g () + 1\n    f ()\n",
        // an IO value
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        do Debug.print \"x\"\n        IO.puts \"y\"\n    do! f ()\n    0\n",
    ] {
        accepts(source);
    }
    // Top-level code, where the lambda is a statement before the last expression.
    let top = "do Debug.print \"outer\"\nlet f = \\() ->\n    do Debug.print \"x\"\n    5\nf ()\n";
    accepts(top);
    assert_eq!(entry_type(top), "i32");
    // Accepted before and after: bodies that end in unit, that have a result type, or have no `do`.
    for source in [
        // u1
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let n = 5\n        do Debug.print \"x\"\n    f ()\n    0\n",
        // n5
        "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        do Debug.print \"a\"\n        match c with\n        | true -> Debug.print \"t\"\n        | false -> Debug.print \"f\"\n    f true\n    0\n",
        // t2
        "def main :: unit -> i32 = \\() ->\n    let f = \\(c: Maybe<i64>) ->\n        do Debug.print \"x\"\n        match c with\n        | Some v ->\n            do Debug.print \"some\"\n            Debug.print (str v)\n        | None -> Debug.print \"none\"\n    f (Maybe.Some 3)\n    0\n",
        // h1
        "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        do Debug.print \"a\"\n        match c with\n        | true -> do! IO.puts \"t\"\n        | false -> ()\n    f true\n    0\n",
        // l3
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let n = 5\n        Debug.print \"x\"\n        n\n    f () as i32\n",
        // a body that ends in a unit do
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        do Debug.print \"x\"\n        do Debug.print \"y\"\n    f ()\n    0\n",
        // t1: the arms of a last unit `match` of top-level code.
        "let c = Maybe.Some 3\ndo Debug.print \"x\"\nmatch c with\n| Some v ->\n    do Debug.print \"some\"\n    Debug.print (str v)\n| None -> Debug.print \"none\"\n",
    ] {
        accepts(source);
    }
    // l2: a body whose result type is annotated was a value before. It is checked in a project
    // without the fixture builders, because `Flow` produces `i64` and so composes an `i64` body.
    let annotated = "def main :: unit -> i32 = \\() ->\n    let f: unit -> i64 = \\() ->\n        let n = 5\n        do Debug.print \"x\"\n        n\n    f () as i32\n";
    let module = analyze_modules(&[("Main.tz", annotated)])
        .unwrap_or_else(|error| panic!("{annotated}\n{}: {}", error.code, error.message));
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    // Rejected before and after, with the same code.
    for (source, code) in [
        // g2: an open last expression is a unit statement
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\x ->\n        do Debug.print \"x\"\n        x\n    f 5\n",
            "E1003",
        ),
        // h2
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        match c with\n        | true -> do! IO.puts \"t\"\n        | false -> ()\n    f true\n    0\n",
            "E1003",
        ),
        // j1
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        do Debug.print \"a\"\n        match c with\n        | true ->\n            let! x = Maybe.Some 1\n            Debug.print (str x)\n        | false -> ()\n    f true\n    0\n",
            "E1003",
        ),
        // a last statement written do
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        do Debug.print \"x\"\n        do 42\n    f ()\n    0\n",
            "E1003",
        ),
        // a block that ends in do
        (
            "def main :: unit -> i32 = \\() ->\n    let v = { do Debug.print \"x\"; do 42 }\n    0\n",
            "E1003",
        ),
        // an arm that ends in do
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\(c: bool) ->\n        do Debug.print \"a\"\n        match c with\n        | true -> 0i32\n        | false -> { do 42i32 }\n    f true\n",
            "E1003",
        ),
    ] {
        rejects(source, code);
    }
}

/// Top-level code in a project with one more builder, whose source is `builder`.
fn with_builder(name: &str, builder: &str, main: &str) -> String {
    let module = analyze_modules(&[(name, builder), ("Main.tz", main)])
        .unwrap_or_else(|error| panic!("{main}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    ir
}

#[test]
fn entry_value_keeps_the_unit_context_of_a_unit_builder() {
    // W38, review round 1: an arm of a last `match` was checked against `unit`. In a project
    // where a builder produces `unit`, that builder composed the arm's body and still does: its
    // `Zero` runs after the arm's statements, and its `Bind` takes the arm's `let!`.
    let trace = "def Zero :: unit\nfn Zero = Debug.print \"zero\"\n";
    let ir = with_builder(
        "Trace.tc",
        trace,
        "do Debug.print \"outer\"\nmatch true with\n| true -> {\n    do Debug.print \"inner\";\n    ()\n}\n| false -> ()\n",
    );
    assert!(
        ir.lines()
            .any(|line| line.contains("call ") && line.contains("Trace.Zero")),
        "the arm's body is a Trace computation"
    );
    let step = "def Bind :: i64 -> (i64 -> unit) -> unit\nfn Bind value next = next value\n\ndef Zero :: unit\nfn Zero = Debug.print \"zero\"\n";
    let ir = with_builder(
        "Step.tc",
        step,
        "do Debug.print \"outer\"\nmatch true with\n| true -> {\n    let! v = 41i64;\n    Debug.print (str v)\n}\n| false -> ()\n",
    );
    assert!(
        ir.contains("@tz.fn.Step.Bind(")
            && ir
                .lines()
                .any(|line| line.contains("call ") && line.contains("(i64 41,")),
        "the arm's let! is a Step.Bind"
    );
    // The value of code without such a body is the entry's value in that project too.
    let module = analyze_modules(&[
        ("Trace.tc", trace),
        ("Main.tz", "let n = 41\ndo Debug.print \"x\"\nn + 1\n"),
    ])
    .unwrap();
    let entry = &module.functions[module.entry.unwrap()];
    assert_eq!(entry.signature.result.display(&module.types()), "i32");
}

#[test]
fn control_statements_after_bare_do_without_binds() {
    // W46: a bare-`do` body with no binds runs directly when it contains or ends in `if`,
    // `if let`, `while`, or `for`, matching the same body without `do`.
    for (with_do, without_do) in [
        // n3: unannotated lambda ending in `if`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        do Debug.print \"a\"\n        if c then 1 else 2\n    f true\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        Debug.print \"a\"\n        if c then 1 else 2\n    f true\n",
        ),
        // w1: unannotated lambda ending in `while`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        do Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n    f ()\n    0\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n    f ()\n    0\n",
        ),
        // lambda ending in `for`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut sum = 0\n        do Debug.print \"a\"\n        for i in 1 ..= 3 do\n            sum = sum + i\n    f ()\n    0\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut sum = 0\n        Debug.print \"a\"\n        for i in 1 ..= 3 do\n            sum = sum + i\n    f ()\n    0\n",
        ),
        // lambda ending in `if let`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\opt ->\n        do Debug.print \"a\"\n        if let Maybe.Some v = opt then v else 0\n    f (Maybe.Some 42)\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\opt ->\n        Debug.print \"a\"\n        if let Maybe.Some v = opt then v else 0\n    f (Maybe.Some 42)\n",
        ),
        // lambda ending in `if` without `else`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        do Debug.print \"a\"\n        if c then Debug.print \"b\"\n    f true\n    0\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        Debug.print \"a\"\n        if c then Debug.print \"b\"\n    f true\n    0\n",
        ),
        // nested bare `do` inside `if` branch and `while` before final expression
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        let mut n = 0\n        do Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n        if c then\n            do Debug.print \"b\"\n            n\n        else\n            0\n    f true\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        let mut n = 0\n        Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n        if c then\n            Debug.print \"b\"\n            n\n        else\n            0\n    f true\n",
        ),
        // `break` inside loop in bare-`do` body and inside bare-`do` block nested in outer loop
        (
            "def main :: unit -> i32 = \\() ->\n    let mut total = 0\n    for i in 1 ..= 4 do\n        let _ = {\n            do Debug.print \"a\"\n            if i == 3 then break\n        }\n        total = total + i\n    total\n",
            "def main :: unit -> i32 = \\() ->\n    let mut total = 0\n    for i in 1 ..= 4 do\n        let _ = {\n            Debug.print \"a\"\n            if i == 3 then break\n        }\n        total = total + i\n    total\n",
        ),
        // destructuring `let` after bare `do`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        do Debug.print \"a\"\n        let (x, y) = (20, 22)\n        if x < y then x + y else 0\n    f ()\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        Debug.print \"a\"\n        let (x, y) = (20, 22)\n        if x < y then x + y else 0\n    f ()\n",
        ),
        // concrete trailing expression after `while` and after destructuring `let`
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        do Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n        n\n    f ()\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        Debug.print \"a\"\n        while n < 3 do\n            n = n + 1\n        n\n    f ()\n",
        ),
        (
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        do Debug.print \"a\"\n        let (x, y) = (20, 22)\n        x + y\n    f ()\n",
            "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        Debug.print \"a\"\n        let (x, y) = (20, 22)\n        x + y\n    f ()\n",
        ),
    ] {
        accepts(with_do);
        accepts(without_do);
    }

    // Top-level e1, e2, for, and if-let match the entry type of the same code without `do`.
    for (source, ty) in [
        ("do Debug.print \"x\"\nif true then 1 else 2\n", "i32"),
        (
            "let mut n = 0\ndo Debug.print \"x\"\nwhile n < 3 do\n    n = n + 1\n",
            "unit",
        ),
        (
            "let mut sum = 0\ndo Debug.print \"x\"\nfor i in 1 ..= 3 do\n    sum = sum + i\n",
            "unit",
        ),
        (
            "let x = Maybe.Some 7\ndo Debug.print \"x\"\nif let Maybe.Some v = x then v else 0\n",
            "i32",
        ),
        (
            "do Debug.print \"x\"\nif true then\n    do Debug.print \"t\"\nelse\n    ()\n",
            "unit",
        ),
    ] {
        accepts(source);
        assert_eq!(entry_type(source), ty, "{source}");
    }

    // A branch or tail written `do expr` keeps its `unit` operand requirement (E1003), and an
    // unresolved trailing expression after preceding controls keeps CTL-035's `unit` rule (g2).
    for source in [
        "do Debug.print \"x\"\nif true then do 42 else do 0\n",
        "do Debug.print \"x\"\nif true then do 42 else 0\n",
        "do Debug.print \"x\"\nif true then 0 else do 42\n",
        "let mut n = 0\ndo Debug.print \"x\"\nwhile n < 3 do\n    n = n + 1\ndo 42\n",
        "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        do Debug.print \"a\"\n        if c then\n            do 42\n        else\n            0\n    f true\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    let f = \\x ->\n        do ()\n        while false do ()\n        x\n    f 5\n",
        "def main :: unit -> i32 = \\() ->\n    let f = \\x ->\n        do ()\n        let (a, b) = (1, 2)\n        x\n    f 5\n",
    ] {
        rejects(source, "E1003");
    }

    // With a builder that produces `unit`, a plain bare-`do` block checked against `unit` inside a
    // loop is composed by that builder, so `break` inside it is still rejected with E1023.
    let trace = "def Zero :: unit\nfn Zero = Debug.print \"zero\"\n";
    let err = analyze_modules(&[
        ("Trace.tc", trace),
        (
            "Main.tz",
            "def main :: unit -> i32 = \\() ->\n    while true do\n        if true then\n            do Debug.print \"a\"\n            break\n        else\n            ()\n    0\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(err.code, "E1023");

    // Bodies containing binds or builder operations inside or after control statements remain E1018
    // (preserving W31 and preventing builder-intended computations from silently running directly).
    for source in [
        // W31: bind after control statement when not top-level expression entry
        "let mut n = 0\ndo Debug.print \"x\"\nwhile n < 3 do\n    n = n + 1\ndo! IO.puts $\"n={n}\"\n",
        "let mut n = 0\ndo Debug.print \"x\"\nwhile n < 3 do\n    n = n + 1\nlet! x = Maybe.Some n\nx\n",
        // builder operations inside control statement
        "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        do Debug.print \"a\"\n        if c then\n            yield 1\n        else\n            yield 2\n    let _ = f\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        do Debug.print \"a\"\n        if c then\n            return 1\n        else\n            return 2\n    let _ = f\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    let f = \\() ->\n        let mut n = 0\n        do Debug.print \"a\"\n        while n < 3 do\n            do! IO.puts \"tick\"\n            n = n + 1\n    let _ = f\n    0\n",
    ] {
        let error = rejects(source, "E1018");
        assert_eq!(error.kind, Some("cannot_infer_builder"), "{source}");
    }
}

#[test]
fn direct_body_trailing_bare_do_requires_unit() {
    // W45: a direct-execution body whose result type is known rejects a trailing bare `do expr`
    // whose operand is not `unit` with E1003 at the operand's span, rather than taking the operand
    // as the body's value.
    for source in [
        // m1: function body with known non-unit result type ending in bare `do`
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    do 42\n",
        // single-statement direct body
        "def main :: unit -> i32 = \\() ->\n    do 42\n",
        // typed block with known non-unit result type
        "def main :: unit -> i32 = \\() ->\n    let x: i32 = { do Debug.print \"x\"; do 42 }\n    x\n",
        // direct IO body ending in bare `do`
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts \"x\"\n    do 42\n",
        // top-level direct IO entry ending in bare `do`
        "do! IO.puts \"x\"\ndo 42\n",
        // branch of `if` in direct body ending in bare `do`
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    if true then\n        do Debug.print \"t\"\n        do 42\n    else\n        0\n",
        // `else` branch checked against concrete type of `then` branch
        "def main :: unit -> i32 = \\() ->\n    let f = \\c ->\n        if c then 0i32\n        else\n            do Debug.print \"x\"\n            do 42\n    f true\n",
        // `match!` arm in direct body ending in bare `do`
        "def main :: unit -> i32 = \\() ->\n    match! IO.pure true with\n    | true -> do 42\n    | false -> 0\n",
        // non-unit IO expression as operand of bare `do`
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    do IO.puts \"y\"\n",
        // direct body with anonymous union expected type still rejects non-unit `do` operand
        "def f :: unit -> (unit | i32) = \\() ->\n    do Debug.print \"x\"\n    do 42\n",
    ] {
        let error = rejects(source, "E1003");
        let expected_start = source.rfind("do ").unwrap() + 3;
        assert_eq!(
            error.span.start, expected_start,
            "{source}\n{}: {}",
            error.code, error.message
        );
        assert!(
            error.message.contains("expected unit"),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
    }

    // m1 produces exactly one E1003 diagnostic (no cascading mismatch on the body span).
    let m1 = "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    do 42\n";
    let errors = tsuzuri::analyze_all(m1).unwrap_err();
    assert_eq!(errors.diagnostics.len(), 1, "{errors:?}");
    assert_eq!(errors.diagnostics[0].code, "E1003");
    assert_eq!(errors.diagnostics[0].span.start, m1.rfind("42").unwrap());

    // A trailing bare `do` with a valid `unit` operand still yields `unit` and mismatches a
    // non-unit expected return type with E1003 at the trailing `do` statement.
    for source in [
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    do Debug.print \"y\"\n",
        "def main :: unit -> i32 = \\() ->\n    let x: i32 = { do Debug.print \"x\" }\n    x\n",
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    if true then\n        do Debug.print \"y\"\n    else\n        0\n",
    ] {
        let error = rejects(source, "E1003");
        assert_eq!(
            error.span.start,
            source.rfind("do ").unwrap(),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
        assert!(
            error.message.contains("expected i32, found unit"),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
    }

    // Valid direct bodies ending in a `unit` bare `do` remain accepted with identical IR to
    // omitting `do`.
    for (with_do, without_do) in [
        (
            "def helper :: unit -> unit = \\() ->\n    do Debug.print \"x\"\n    do Debug.print \"y\"\ndef main :: unit -> i32 = \\() ->\n    helper ()\n    0\n",
            "def helper :: unit -> unit = \\() ->\n    Debug.print \"x\"\n    Debug.print \"y\"\ndef main :: unit -> i32 = \\() ->\n    helper ()\n    0\n",
        ),
        (
            "def helper :: unit -> unit = \\() ->\n    do! IO.puts \"x\"\n    do Debug.print \"y\"\ndef main :: unit -> i32 = \\() ->\n    helper ()\n    0\n",
            "def helper :: unit -> unit = \\() ->\n    do! IO.puts \"x\"\n    Debug.print \"y\"\ndef main :: unit -> i32 = \\() ->\n    helper ()\n    0\n",
        ),
        (
            "do! IO.puts \"x\"\ndo Debug.print \"y\"\n",
            "do! IO.puts \"x\"\nDebug.print \"y\"\n",
        ),
    ] {
        let mod_with = analyze_modules(&[("Main.tz", with_do)]).unwrap();
        let mod_without = analyze_modules(&[("Main.tz", without_do)]).unwrap();
        let ir_with = llvm::emit(&mod_with, llvm::Entry::Console).unwrap();
        let ir_without = llvm::emit(&mod_without, llvm::Entry::Console).unwrap();
        assert_eq!(ir_with, ir_without, "IR changed for:\n{with_do}");
    }

    // A direct body with `do` followed by an ordinary expression or `return`, or an anonymous
    // union containing `unit`, remains accepted.
    for source in [
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    42\n",
        "def main :: unit -> i32 = \\() ->\n    do Debug.print \"x\"\n    return 42\n",
        "def f :: unit -> (unit | i32) = \\() ->\n    do Debug.print \"x\"\ndef main :: unit -> i32 = \\() ->\n    let _ = f ()\n    0\n",
    ] {
        accepts(source);
    }
}

#[test]
fn io_builder_mutable_loops_and_capture_safety() {
    let resource_header = "record Resource { id: i64 }\ninstance Drop<Resource> {\n    fn drop _value = ()\n}\ndef make_resource :: i64 -> Resource = \\id -> Resource { id: id }\n";

    for source in [
        // Copy + non-Copy (`Vec`, `string`, record, union) mutable locals across `while` and `for`
        // with `let!`, `do!`, `and!`, `match!`, `if let`, `break`, `continue`, `return`, `return!`.
        "record Decoder { buffer: string, count: i64 }
union Step = | Keep of i64 | Skip | Stop
def stream_sum :: i64 -> IO<i64> = \\limit -> IO {
    let mut acc: Vec<i64> = Vec.with_cap 4
    let mut dec = Decoder { buffer: \"\", count: 0 }
    let mut idx = 0
    while idx < limit do
        idx = idx + 1
        let! step = IO.pure (if idx == 2 then Skip elif idx > 5 then Stop else Keep (idx * 10))
        match step with
        | Skip -> continue
        | Stop -> break
        | Keep value ->
            acc = Vec.push value acc
            let next_buf = dec.buffer + str value + \",\"
            dec = Decoder { buffer: next_buf, count: dec.count + 1 }
    for item in [1i64, 2i64, 3i64] do
        if item == 2 then continue
        let! delta = IO.pure item
        Vec.push_mut delta (ref mut acc)
    let! left = IO.pure 5i64
    and! right = IO.pure 7i64
    let mut total = left + right + dec.count + dec.buffer.length
    for pos in 0 .. Vec.len (ref acc) - 1 do
        total = total + acc[pos]
    return total
}
def run_twice :: IO<i64> = IO {
    let act = stream_sum 8
    let! first = act
    let! second = act
    return! IO.pure (first * 1000 + second)
}
run_twice",
        // `std::IO` spelling and local variable named `IO` do not break direct lowering.
        "def qualified_io :: IO<i64> =
    let IO = 10i64
    std::IO {
        let mut sum = IO
        for i in 1i64 ..= 4i64 do
            let! v = std::IO.pure i
            if v == 4 then break
            sum = sum + v
        return sum
    }
qualified_io",
        // `use` and `use!` with `Drop` values inside `IO { ... }` across `let!`, `while`, `break`, `continue`,
        // plus explicit `IO.Using`.
        &format!(
            "{resource_header}def open_resource :: i64 -> IO<Resource> = \\id -> IO {{ return make_resource id }}
def with_resources :: IO<i64> = IO {{
    use outer = make_resource 10
    use! fetched = open_resource 20
    let mut total = outer.id + fetched.id
    let mut n = 0
    while n < 4 do
        n = n + 1
        use iter_guard = make_resource n
        do! IO.pure ()
        if n == 2 then continue
        if n == 4 then break
        total = total + iter_guard.id
    let! via_using = IO.Using (\\k -> k 12) (\\x -> IO {{ return x + 1 }})
    return total + via_using
}}
with_resources"
        ),
        // Snapshot capture of an outer `Vec<i64>` moved once per invocation inside `IO { ... }` and run twice.
        "def snapshot_twice :: IO<i64> =
    let seed = Vec.of_array [10i64, 20i64]
    let act = IO {
        let mut local_vec = seed
        let! extra = IO.pure 5i64
        local_vec = Vec.push extra local_vec
        return Vec.len (ref local_vec)
    }
    IO {
        let! a = act
        let! b = act
        return a * 10 + b
    }
snapshot_twice",
        // Empty `IO {}` and `std::IO {}`.
        "IO {\n    do! IO {}\n    do! std::IO {}\n}",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
        let formatted =
            tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
                .unwrap();
        analyze_modules(&[("Main.tz", &formatted.formatted)]).unwrap();
    }

    // Namespace shadowing: custom `App/IO.tc` keeps custom builder expansion, while `std::IO` uses std::IO.
    let custom_io = "namespace App\n\ndef Return :: 'a -> i64\nfn Return _value = 99\ndef Bind :: i64 -> (i64 -> i64) -> i64\nfn Bind value next = next value\n";
    let shadowed_ok = "namespace App\n\ndef custom_val :: i64 = IO { let! x = 1; return x }\ndef std_val :: std::IO<i64> = std::IO {\n    let mut s = 0\n    while s < 3 do\n        let! step = std::IO.pure 1\n        s = s + step\n    return s + custom_val()\n}\n0\n";
    analyze_modules(&[("App/IO.tc", custom_io), ("Main.tz", shadowed_ok)]).unwrap();

    // Custom `App/IO.tc` does NOT get direct-IO loop lowering (`While` missing -> E1018).
    let shadowed_while = analyze_modules(&[
        ("App/IO.tc", custom_io),
        (
            "Main.tz",
            "namespace App\n\nIO { while false do return () }\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(shadowed_while.code, "E1018");

    // Non-builder `App/IO.tz` shadows `IO` so `IO { ... }` is rejected with E1018 while `std::IO { ... }` works.
    let non_builder_io = "namespace App\n\ndef helper :: i64 = 1\n";
    let shadowed_non_builder = analyze_modules(&[
        ("App/IO.tz", non_builder_io),
        ("Main.tz", "namespace App\n\nIO { return 1 }\n"),
    ])
    .unwrap_err();
    assert_eq!(shadowed_non_builder.code, "E1018");
    analyze_modules(&[
        ("App/IO.tz", non_builder_io),
        (
            "Main.tz",
            "namespace App\n\nlet _act = std::IO { return IO.helper() }\n0\n",
        ),
    ])
    .unwrap();

    // Ownership & boundary rejections.
    let drop_capture = format!(
        "{resource_header}let res = make_resource 1\nlet act = IO {{\n    let moved = res\n    return moved.id\n}}\nIO {{\n    let! a = act\n    let! b = act\n    return a + b\n}}\n"
    );
    for (source, code) in [
        // Outer non-Capture `Drop` resource captured & moved inside `IO` and run twice -> E1005.
        (drop_capture.as_str(), "E1005"),
        // Outer `Owned.Function` captured inside `IO` -> E1005.
        (
            "let work = Owned.function (\\() -> 42)\nlet act = IO { return Owned.call (ref work) () }\nIO { let! a = act; let! b = act; return a + b }",
            "E1005",
        ),
        // Outer non-Copy `Vec` moved into `IO` cannot be used again in outer scope -> E1012.
        (
            "let v = Vec.of_array [1i64, 2i64]\nlet act1 = IO { let w = v; return Vec.len (ref w) }\nlet act2 = IO { let w = v; return Vec.len (ref w) }\n(act1, act2)",
            "E1012",
        ),
        // Outer non-Copy `Vec` moved inside a `while` loop inside `IO` -> E1012.
        (
            "let v = Vec.of_array [1i64, 2i64]\nlet act = IO {\n    let mut n = 0\n    while n < 2 do\n        let w = v\n        n = n + Vec.len (ref w)\n    return n\n}\nIO { let! a = act; let! b = act; return a + b }",
            "E1012",
        ),
        // Outer `let mut` variable mutated or `ref mut`-borrowed inside `IO` -> E1014.
        (
            "let mut v: Vec<i64> = Vec.empty()\nIO {\n    while false do\n        Vec.push_mut 1i64 (ref mut v)\n    return 0\n}",
            "E1014",
        ),
        // A31: returning borrow of local declared inside `IO` -> E1013.
        ("IO { let x = 1i64; return ref x }", "E1013"),
        // A31: mutating borrowed outer variable while `IO` holding its borrow is live -> E1014.
        (
            "let mut n = 1i64\nlet r = ref n\nlet act = IO { return deref r }\nn = 2i64\nact",
            "E1014",
        ),
        // `break` cannot cross an `IO` boundary to an enclosing loop -> E1023.
        (
            "def main :: unit -> i32 = \\() ->\n    while true do\n        let _ = IO { break }\n    0",
            "E1023",
        ),
        (
            "IO {\n    while true do\n        do! IO { break }\n}",
            "E1023",
        ),
        // Non-IO builders (`Maybe`) preserve closure-based loop semantics -> E1014.
        (
            "Maybe {\n    let mut v: Vec<i64> = Vec.empty()\n    while false do\n        Vec.push_mut 1i64 (ref mut v)\n        do! Some ()\n    return 0i64\n}",
            "E1014",
        ),
        // Missing operation (`yield`), non-unit plain tail, and non-unit `do!` inside `IO`.
        ("IO { yield 1 }", "E1018"),
        ("IO { 42 }", "E1003"),
        ("let act = IO { do! IO.pure 42 }\n()", "E1003"),
    ] {
        let error = analyze_modules(&[("Main.tz", source)]).expect_err(source);
        assert_eq!(
            error.code, code,
            "{source}\n{}: {}",
            error.code, error.message
        );
    }
}

#[test]
fn pm29_sync_maybe_result_direct_match_and_custom_shadow_safety() {
    use std::path::Path;
    use std::process::Command;
    use tsuzuri::driver::{BuildOptions, Emit, OptLevel, Project, Target};

    // 1. 6-stage Maybe & Result CEs emit zero continuation lambdas, zero specialized workers,
    //    and zero heap allocations on both Native and Wasm32.
    let chain_source = "
def step_m :: i64 -> i64 -> Maybe<i64> = \\x d -> if x < 0 then None else Some (x + d)
def chain6_maybe :: i64 -> Maybe<i64> = \\x ->
    Maybe {
        let! a = step_m x 1
        let! b = step_m a 2
        let! c = step_m b 3
        let! d = step_m c 4
        let! e = step_m d 5
        let! f = step_m e 6
        return f
    }

def step_r :: i64 -> i64 -> Result<i64, i64> = \\x d -> if x < 0 then Error x else Ok (x + d)
def chain6_result :: i64 -> Result<i64, i64> = \\x ->
    Result {
        let! a = step_r x 1
        let! b = step_r a 2
        let! c = step_r b 3
        let! d = step_r c 4
        let! e = step_r d 5
        let! f = step_r e 6
        return f
    }
";
    let chain_module = analyze_modules(&[("Main.tz", chain_source)]).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&chain_module, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("@tz.fn.$lambda."), "wasm={wasm}");
        assert!(!ir.contains("@tz.specialized."), "wasm={wasm}");
        for name in ["chain6_maybe", "chain6_result"] {
            let start = ir
                .find(&format!("@tz.fn.Main.{name}("))
                .unwrap_or_else(|| panic!("missing {name}"));
            let fn_body = &ir[start..start + ir[start..].find("\n}\n").unwrap()];
            assert!(
                !fn_body.contains("@tz.alloc"),
                "{name} wasm={wasm}:\n{fn_body}"
            );
        }
        assert_eq!(
            ir,
            llvm::emit_target(&chain_module, llvm::Entry::Library, wasm).unwrap()
        );
    }

    // 2. Custom user-defined `Custom::Maybe` (shadowing `Maybe` via `using Custom`) is NEVER
    //    bypassed by PM29's std-only shortcut (D1 / S1): its custom `Bind` runs at every `let!`,
    //    while explicit `std::Maybe { ... }` in the same module still uses direct `match`.
    let custom_maybe = "
union Maybe<'a> = | None | Some of 'a
def Return :: own 'a -> Maybe<'a> = \\v -> Some v
def Bind :: own Maybe<i64> -> own (i64 -> Maybe<i64>) -> Maybe<i64> = \\m k ->
    match m with | Some v -> k (v + 100) | None -> None
def Delay :: own (unit -> Maybe<'a>) -> (unit -> Maybe<'a>) = \\f -> f
def Run :: own (unit -> Maybe<'a>) -> Maybe<'a> = \\f -> f ()
";
    let custom_main = "
using Custom
export def run_custom :: i64 -> i64 = \\x ->
    let custom =
        match Maybe { let! a = Maybe.Some x; let! b = Maybe.Some (a + 1); return b } with
        | Maybe.Some v -> v
        | Maybe.None -> -1
    let std_val =
        std::Maybe.or (-1) (std::Maybe { let! a = std::Maybe.Some x; let! b = std::Maybe.Some (a + 1); return b })
    custom * 100 + std_val
";
    let custom_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("pm29-custom-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&custom_dir);
    std::fs::create_dir_all(custom_dir.join("Custom")).unwrap();
    std::fs::write(custom_dir.join("Custom").join("Maybe.tc"), custom_maybe).unwrap();
    std::fs::write(
        custom_dir.join("Main.tz"),
        format!("{custom_main}\nrun_custom 5\n"),
    )
    .unwrap();
    // custom: 5 -> +100 = 105 -> +1 = 106 -> +100 = 206; std_val: 5 + 1 = 6 -> 20606
    let custom_project = Project::load(&custom_dir.join("Main.tz")).unwrap();
    let custom_checked = custom_project.analyze().unwrap();
    for opt in [OptLevel::O0, OptLevel::O3] {
        let exe = custom_dir.join(format!("custom-{opt:?}"));
        let opts = BuildOptions {
            target: Target::Native,
            emit: Emit::Executable,
            optimization: opt,
            ..BuildOptions::default()
        };
        tsuzuri::driver::build(&custom_checked, &custom_project, &exe, opts).unwrap();
        let out = Command::new(&exe).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "20606");
    }
    let _ = std::fs::remove_dir_all(&custom_dir);

    // 3. Linear owned `Vec` threading + exact `Drop` count on early `Error` across Native & Wasm32
    //    at `-O0` and `-O3` (compiles without E1005 / copy and drops owned values exactly once).
    let drop_source = "
record Token { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Token> {
    fn drop t =
        let _ = Atomic.fetch_add (Arc.get (ref t.log)) t.id
        ()
}

def maybe_fail :: bool -> i64 -> Result<i64, i64> = \\ok v ->
    if ok then Result.Ok v else Result.Error (-v)

export def run_linear :: i64 -> i64 = \\mode ->
    let drops = Arc.new (Atomic.create 0)
    let drops_in = Arc.share (ref drops)
    let mut base: Vec<i64> = Vec.with_cap 8
    Vec.push_mut 10 (ref mut base)
    Vec.push_mut 20 (ref mut base)
    let res: Result<(i64 * Vec<i64>), i64> = Result {
        let t1 = Arc.new (Token { id: 1, log: Arc.share (ref drops_in) })
        let! a = maybe_fail (mode != 1) 7
        let v1 = Vec.push_owned a base
        let t2 = Arc.new (Token { id: 10, log: Arc.share (ref drops_in) })
        let! b = maybe_fail (mode != 2) (a + 3)
        let v2 = Vec.push_owned b v1
        let! c = maybe_fail (mode != 3) (b + 5)
        return (c + (Arc.get (ref t1)).id + (Arc.get (ref t2)).id, v2)
    }
    let drop_sum = Atomic.load (Arc.get (ref drops))
    match res with
    | Result.Ok (v, vec) -> v * 10000 + Vec.len (ref vec) * 100 + drop_sum
    | Result.Error e -> e * 1000 - drop_sum
";
    let drop_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("pm29-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drop_dir);
    std::fs::create_dir_all(&drop_dir).unwrap();
    std::fs::write(
        drop_dir.join("Main.tz"),
        format!(
            "{drop_source}\n$\"{{run_linear 0}} {{run_linear 1}} {{run_linear 2}} {{run_linear 3}}\"\n"
        ),
    )
    .unwrap();
    // mode 0 (Ok): c=15, t1.id=1, t2.id=10 -> v=26; len=4; drop_sum=11 -> 260411
    // mode 1 (Err at a): e=-7; t1 dropped (1), t2 never created -> -7001
    // mode 2 (Err at b): e=-10; t1+t2 dropped (11) -> -10011
    // mode 3 (Err at c): e=-15; t1+t2 dropped (11) -> -15011
    let expected = "260411 -7001 -10011 -15011";
    let drop_project = Project::load(&drop_dir.join("Main.tz")).unwrap();
    let drop_checked = drop_project.analyze().unwrap();
    for opt in [OptLevel::O0, OptLevel::O3] {
        let exe = drop_dir.join(format!("drop-{opt:?}"));
        let opts = BuildOptions {
            target: Target::Native,
            emit: Emit::Executable,
            optimization: opt,
            ..BuildOptions::default()
        };
        tsuzuri::driver::build(&drop_checked, &drop_project, &exe, opts).unwrap();
        let out = Command::new(&exe).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);

        let wasm_out = drop_dir.join(format!("drop-{opt:?}.wasm"));
        let wasm_opts = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            optimization: opt,
            ..BuildOptions::default()
        };
        tsuzuri::driver::build(&drop_checked, &drop_project, &wasm_out, wasm_opts).unwrap();
        let script = format!(
            "const fs=require('fs'); WebAssembly.instantiate(fs.readFileSync({:?})).then(({{instance}})=>{{ const e=instance.exports; console.log([0n,1n,2n,3n].map(m=>e.tz_run_linear(m).toString()).join(' ')); }});",
            wasm_out
        );
        let node = Command::new("node").args(["-e", &script]).output().unwrap();
        assert!(node.status.success(), "{node:?}");
        assert_eq!(String::from_utf8_lossy(&node.stdout).trim(), expected);
    }
    let _ = std::fs::remove_dir_all(&drop_dir);
}

#[test]
fn pm29_owned_captures_drop_when_ce_returns_including_skipped_continuations() {
    let source = r#"
record Tok { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<Tok> {
    fn drop self =
        let _ = Atomic.fetch_add (Arc.get (ref self.drops)) self.id
        ()
}
record OrdTok { digit: i64, log: Arc<Atomic<i64>> }
instance Drop<OrdTok> {
    fn drop self =
        let cell = Arc.get (ref self.log)
        let prev = Atomic.load cell
        Atomic.store cell (prev * 10 + self.digit)
}

test "owned captures in Maybe.Bind and Maybe CE drop immediately on return" =
    let drops = Arc.new (Atomic.create 0)
    // 1. Skipped continuation: Maybe.Bind None (\x -> ...) must drop sole captured Arc<Tok> when Bind returns
    let tok1 = Arc.new (Tok { id: 10, drops: Arc.share (ref drops) })
    let r1: Maybe<i64> = Maybe.Bind Maybe.None (\x -> Maybe.Some ((Arc.get (ref tok1)).id + x))
    let after_bind_none = Atomic.load (Arc.get (ref drops))
    Test.is_true (after_bind_none == 10 && Maybe.is_none (ref r1))

    // 2. CE Run with owned capture: Maybe { return ... } drops sole captured Arc<Tok> before CE returns
    let tok2 = Arc.new (Tok { id: 20, drops: Arc.share (ref drops) })
    let r2: Maybe<i64> = Maybe {
        return (Arc.get (ref tok2)).id
    }
    let after_ce_return = Atomic.load (Arc.get (ref drops))
    Test.is_true (after_ce_return == 30 && Maybe.or 0 r2 == 20)

    // 3. CE Bind short-circuit: Maybe { let! x = Maybe.None; return ... } drops sole captured Arc<Tok> immediately
    let tok3 = Arc.new (Tok { id: 30, drops: Arc.share (ref drops) })
    let r3: Maybe<i64> = Maybe {
        let! x = Maybe.None
        return (Arc.get (ref tok3)).id + x
    }
    let after_ce_none = Atomic.load (Arc.get (ref drops))
    Test.is_true (after_ce_none == 60 && Maybe.is_none (ref r3))

    // 4. Maybe.Bind2 and Result.Bind2 left short-circuit drop RHS before continuation captures (12, not 21)
    let order = Arc.new (Atomic.create 0)
    let lhs_m: Maybe<i64> = Maybe.None
    let rhs_m = Maybe.Some (Arc.new (OrdTok { digit: 1, log: Arc.share (ref order) }))
    let cap_m = Arc.new (OrdTok { digit: 2, log: Arc.share (ref order) })
    let r4: Maybe<i64> = Maybe.Bind2 lhs_m rhs_m (\x y -> x + (Arc.get (ref y)).digit + (Arc.get (ref cap_m)).digit)
    Test.is_true (Maybe.is_none (ref r4) && Atomic.load (Arc.get (ref order)) == 12)

    let order2 = Arc.new (Atomic.create 0)
    let lhs_r: Result<i64, i64> = Result.Error 9
    let rhs_r: Result<Arc<OrdTok>, i64> = Result.Ok (Arc.new (OrdTok { digit: 1, log: Arc.share (ref order2) }))
    let cap_r = Arc.new (OrdTok { digit: 2, log: Arc.share (ref order2) })
    let r5: Result<i64, i64> = Result.Bind2 lhs_r rhs_r (\x y -> x + (Arc.get (ref y)).digit + (Arc.get (ref cap_r)).digit)
    let r5_ok = match r5 with | Result.Error 9 -> true | _ -> false
    Test.is_true (r5_ok && Atomic.load (Arc.get (ref order2)) == 12)
"#;
    let module = tsuzuri::analyze(source).unwrap();
    for target in [
        tsuzuri::driver::Target::Native,
        tsuzuri::driver::Target::Wasm32,
    ] {
        for optimization in [0, 3] {
            let report = tsuzuri::driver::run_tests(
                &module,
                &tsuzuri::driver::TestOptions {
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

    // Also verify structured-section emission (`emit_units` with `suppress_closure_inlining = true`)
    // applies PM29 CE inlining and leaves zero `@tz.fn.Maybe.Bind` / `@tz.fn.Result.Bind` calls.
    let ce_source = r#"
def parse_sum :: Maybe<i64> -> Maybe<i64> -> Maybe<i64>
fn parse_sum a b =
    Maybe {
        let! x = a
        let! y = b
        return x + y
    }

def run_sum :: i64 -> i64
fn run_sum n = Maybe.or 0 (parse_sum (Maybe.Some n) (Maybe.Some (n + 1)))
"#;
    let ce_module = tsuzuri::analyze(ce_source).unwrap();
    let units = llvm::emit_units(
        &ce_module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &["Main"],
        llvm::split::SplitOptions::default(),
        true,
    )
    .unwrap()
    .expect("structured section emission succeeds");
    let combined: String = units.iter().map(|u| u.text.as_str()).collect();
    assert!(
        !combined.contains("@tz.fn.Maybe.Bind"),
        "structured-section emission must inline std::Maybe CE Bind calls:\n{combined}"
    );
}

/// The definition of `symbol` in `ir`.
fn ir_definition<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let start = ir
        .match_indices(&format!("{symbol}("))
        .find(|(at, _)| {
            let line = ir[..*at].rfind('\n').map_or(0, |end| end + 1);
            ir[line..].starts_with("define ")
        })
        .unwrap_or_else(|| panic!("missing {symbol}\n{ir}"))
        .0;
    &ir[start..start + ir[start..].find("\n}").unwrap()]
}

/// PR66: `let!`, `do!`, `return!` and `match!` of a call of a function whose body is exactly an
/// `IO { ... }` block call the block's lifted body directly: no environment, no call through a
/// descriptor. Every other `IO` value goes through `IO.run` as before.
#[test]
fn io_values_that_are_made_and_run_at_once_call_their_body_directly() {
    let source = "
def add :: i64 -> i64 -> IO<i64> = \\a b -> IO { return a * 100 + b }
def tick :: unit -> IO<i64> = \\() -> IO { return 7 }
def count_items :: ref [i64] -> IO<i64> = \\items -> IO { return items.length }
def spaced :: i64 -> IO<i64>
fn spaced a =
    IO {
        return a + 1
    }
def pair :: own 'a -> i64 -> IO<('a * i64)> = \\value n -> IO { return (value, n) }
def second :: i64 -> i64 -> IO<i64> = \\_first n -> IO { return n }
def positive :: i64 -> IO<Maybe<i64>> = \\a -> IO { return (if a > 0 then Some a else None) }
def forward :: i64 -> IO<i64> = \\a -> IO { return! add a 1 }
def matched :: i64 -> IO<i64> = \\a -> IO {
    match! positive a with
    | Some v -> return! add v 2
    | None -> return 0
}
def run_all :: ref [i64] -> i64 -> i64
fn run_all items n =
    let! a = add n 2
    let! b = tick ()
    let! c = count_items items
    let! d = spaced c
    let! (e, f) = pair d 3
    let! g = second 5 e
    let! h = forward f
    let! i = matched g
    do! IO.pure ()
    a + b + c + d + e + f + g + h + i
";
    let module = analyze_modules(&[("Main.tz", source)]).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let lambda = |name: &str| {
            let made = ir_definition(&ir, &format!("@tz.fn.Main.{name}"));
            let id = made
                .split_once("@tz.desc.$lambda.")
                .unwrap_or_else(|| panic!("{name} makes no thunk\n{made}"))
                .1
                .split('.')
                .next()
                .unwrap();
            format!("@tz.fn.$lambda.{id}")
        };
        let caller = ir_definition(&ir, "@tz.fn.Main.run_all");
        for name in [
            "add",
            "tick",
            "count_items",
            "spaced",
            "second",
            "forward",
            "matched",
        ] {
            assert!(
                caller.contains(&format!("{}(", lambda(name))),
                "{name} wasm={wasm}\n{caller}"
            );
            assert!(
                !caller.contains(&format!("@tz.fn.Main.{name}(")),
                "{name} wasm={wasm}\n{caller}"
            );
        }
        // An instance of a generic function that is only run at once is not made at all.
        assert!(!ir.contains("@tz.fn.Main.pair"), "wasm={wasm}\n{ir}");
        // `IO.pure ()` is not an `IO { ... }` block, so its run stays a call of `IO.run`.
        assert_eq!(caller.matches("@tz.fn.IO.run.").count(), 1, "{caller}");
        assert!(
            !caller.contains("@tz.alloc") && !caller.contains("@tz.apply."),
            "wasm={wasm}\n{caller}"
        );
        for (name, target) in [("forward", "add"), ("matched", "positive")] {
            let body = ir_definition(&ir, &lambda(name));
            assert!(
                body.contains(&format!("{}(", lambda(target))),
                "{name} wasm={wasm}\n{body}"
            );
            assert!(
                !body.contains("@tz.fn.IO.run.") && !body.contains("@tz.alloc"),
                "{name} wasm={wasm}\n{body}"
            );
        }
    }

    // An `IO` value that is kept in a variable, chosen between two blocks or made after a binding
    // runs through `IO.run`, and so does a call with an argument that has an effect but that the
    // block does not use.
    for (source, made, runs) in [
        (
            "def add :: i64 -> i64 -> IO<i64> = \\a b -> IO { return a * 100 + b }
def twice :: i64 -> i64
fn twice n =
    let action = add n 1
    let! first = action
    let! again = action
    first + again",
            "@tz.fn.Main.add(",
            2,
        ),
        (
            "def choose :: bool -> IO<i64> = \\flag -> if flag then IO { return 1 } else IO { return 2 }
def twice :: i64 -> i64
fn twice n =
    let! value = choose (n > 0)
    value",
            "@tz.fn.Main.choose(",
            1,
        ),
        (
            "def prepared :: i64 -> IO<i64>
fn prepared n =
    let start = n * 3
    IO { return start }
def twice :: i64 -> i64
fn twice n =
    let! value = prepared n
    value",
            "@tz.fn.Main.prepared(",
            1,
        ),
        (
            "def noisy :: i64 -> i64
fn noisy n =
    Debug.print n
    n
def ignoring :: i64 -> IO<i64> = \\_unused -> IO { return 1 }
def twice :: i64 -> i64
fn twice n =
    let! value = ignoring (noisy n)
    value",
            "@tz.fn.Main.ignoring(",
            1,
        ),
    ] {
        let module = analyze_modules(&[("Main.tz", source)]).unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        let body = ir_definition(&ir, "@tz.fn.Main.twice");
        assert_eq!(body.matches(made).count(), 1, "{source}\n{body}");
        assert_eq!(
            body.matches("@tz.fn.IO.run.").count(),
            runs,
            "{source}\n{body}"
        );
    }
    // A program's own `IO` module (here the namespaced `App::IO`) is not the standard library's.
    let own_io = "namespace App

record IO<'a> { work: unit -> 'a }
def run :: own IO<'a> -> 'a = \\action -> action.work ()
def thunk :: own (unit -> 'a) -> IO<'a> = \\work -> IO { work: work }";
    let module = analyze_modules(&[
        ("App/IO.tz", own_io),
        (
            "Main.tz",
            "namespace App

def add :: i64 -> i64 -> IO<i64> = \\a b -> IO.thunk (\\() -> a * 100 + b)
def twice :: i64 -> i64 = \\n -> IO.run (add n 1)",
        ),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let body = ir_definition(&ir, "@tz.fn.App.Main.twice");
    assert!(
        body.contains("@tz.fn.App.Main.add(") && body.contains("@tz.fn.App.IO.run."),
        "{body}"
    );
}

/// PR66: running an `IO` value at once keeps the order that the calls of the function and of
/// `IO.run` had: the arguments from left to right, a parameter that the block does not capture
/// dropped before the block runs, the captured values dropped after it has returned, and a `use` of
/// a round of a recursion dropped after the rounds that it starts.
#[test]
fn io_direct_runs_keep_the_order_of_evaluation_and_drops() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    let source = r#"
record Mark { digit: i64, log: Arc<Atomic<i64>> }
instance Drop<Mark> {
    fn drop self = note (ref self.log) self.digit
}

def note :: ref Arc<Atomic<i64>> -> i64 -> unit
fn note log digit =
    let cell = Arc.get log
    Atomic.store cell (Atomic.load cell * 10 + digit)

def traced :: ref Arc<Atomic<i64>> -> i64 -> i64
fn traced log digit =
    note log digit
    digit

def fresh :: unit -> Arc<Atomic<i64>> = \() -> Arc.new (Atomic.create 0)
def read :: ref Arc<Atomic<i64>> -> i64 = \log -> Atomic.load (Arc.get log)
def mark :: ref Arc<Atomic<i64>> -> i64 -> Arc<Mark> = \log digit -> Arc.new (Mark { digit: digit, log: Arc.share log })
def eat :: own Arc<Mark> -> unit = \_mark -> ()

def pair :: i64 -> i64 -> IO<i64> = \a b -> IO { return a * 10 + b }
def consumes :: own Arc<Mark> -> own Arc<Atomic<i64>> -> IO<unit> = \held log -> IO {
    eat held
    note (ref log) 1
}
def ignoring :: own Arc<Mark> -> own Arc<Atomic<i64>> -> IO<unit> = \_unused log -> IO {
    note (ref log) 1
}
def rec nest :: i64 -> own Arc<Atomic<i64>> -> IO<unit> = \n log -> IO {
    use _held = Mark { digit: n + 3, log: Arc.share (ref log) }
    note (ref log) n
    if n > 1 then return! nest (n - 1) (Arc.share (ref log))
}

test "an IO value that is run at once keeps its order" =
    let arguments = fresh ()
    let! value = pair (traced (ref arguments) 1) (traced (ref arguments) 2)
    assert (value == 12 && read (ref arguments) == 12)
    // The block consumes its own copy of `held`; the IO value drops its capture after the block.
    let captured = fresh ()
    do! consumes (mark (ref captured) 2) (Arc.share (ref captured))
    assert (read (ref captured) == 12)
    // `ignoring` drops a parameter that its block does not use before the block runs.
    let dropped = fresh ()
    do! ignoring (mark (ref dropped) 2) (Arc.share (ref dropped))
    assert (read (ref dropped) == 21)
    // Each round runs to its end before the `use` of the round that started it is dropped.
    let rounds = fresh ()
    do! nest 3 (Arc.share (ref rounds))
    assert (read (ref rounds) == 321456)
"#;
    let module = tsuzuri::analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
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
fn gd38_implicit_body_builder_selection_and_return_from() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // A: non-std builder `match!` followed by trailing statement keeps `Combine` outside `Bind`.
    let each_tc = r#"
def Bind :: own [i64] -> own (i64 -> [i64]) -> [i64] = \items next -> Array.collect next (ref items)
def Yield :: own i64 -> [i64] = \n -> [n]
def Combine :: own [i64] -> own [i64] -> [i64] = \first rest -> Array.append (ref first) (ref rest)
"#;
    let a_main = r#"
def named :: own [i64] -> [i64] = \prices ->
    Each {
        match! prices with
        | 0 -> yield (-1)
        | price -> yield price
        yield 500
    }
def bare :: own [i64] -> [i64] = \prices ->
    match! prices with
    | 0 -> yield (-1)
    | price -> yield price
    yield 500
test "gd38 a" =
    assert (named [120, 0] == [120, -1, 500])
    assert (bare [120, 0] == [120, -1, 500])
    assert (named [] == [500])
    assert (bare [] == [500])
"#;
    let a_mod = analyze_modules(&[("Each.tc", each_tc), ("Main.tz", a_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &a_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }

    // B: bare `do` in builder-typed bodies runs as a plain block across all 9 positions & 3 types,
    // including early return and `Maybe<Maybe<i64>>` (giving `None`, not `Some None`).
    let b_main = r#"
def half :: i64 -> Maybe<i64> = \n ->
    do assert (n >= 0)
    if n % 2 == 0 then Some (n / 2) else None
def wrap_early :: i64 -> Maybe<Maybe<i64>> = \n ->
    do assert (n >= 0)
    return None
def early_maybe :: i64 -> Maybe<i64> = \n ->
    do assert (n >= 0)
    if n == 0 then return Some 0
    Some (n * 2)
def res_expr :: i64 -> Result<i64, string> = \n ->
    do assert (n >= 0)
    Ok n
def res_if :: bool -> Result<i64, string> = \c ->
    do assert true
    if c then Ok 1 else Error "no"
def res_if_let :: Maybe<i64> -> Result<i64, string> = \m ->
    do assert true
    if let Some v = m then Ok v else Error "no"
def res_match :: Maybe<i64> -> Result<i64, string> = \m ->
    do assert true
    match m with | Some v -> Ok v | None -> Error "no"
def res_after_for :: i64 -> Result<i64, string> = \n ->
    do assert true
    let mut s = 0
    for i in 1 ..= n do s = s + i
    Ok s
def io_expr :: i64 -> IO<i64> = \n ->
    do assert (n >= 0)
    IO.pure n
def io_branch :: bool -> IO<i64> = \c ->
    if c then
        do assert true
        IO.pure 1
    else
        IO.pure 2
def io_arm :: Maybe<i64> -> IO<i64> = \m ->
    match m with
    | Some v ->
        do assert true
        IO.pure v
    | None -> IO.pure 0
def io_typed_block :: i64 -> IO<i64> = \n ->
    let x: IO<i64> = {
        do assert true
        IO.pure n
    }
    x
def io_typed_lambda :: i64 -> IO<i64> = \n ->
    let f: i64 -> IO<i64> = \k ->
        do assert true
        IO.pure k
    f n
test "gd38 b" =
    assert (Maybe.or (-1) (half 6) == 3)
    assert (Maybe.or (-1) (half 7) == -1)
    assert (Maybe.is_none (wrap_early 1))
    assert (Maybe.or (-1) (early_maybe 0) == 0)
    assert (Maybe.or (-1) (early_maybe 3) == 6)
    assert (Result.get (res_expr 5) == 5)
    assert (Result.get (res_if true) == 1)
    assert (Result.get (res_if_let (Some 4)) == 4)
    assert (Result.get (res_match (Some 9)) == 9)
    assert (Result.get (res_after_for 3) == 6)
    let! v1 = io_expr 7
    let! v2 = io_branch true
    let! v3 = io_arm (Some 8)
    let! v4 = io_typed_block 11
    let! v5 = io_typed_lambda 12
    assert (v1 + v2 + v3 + v4 + v5 == 39)
"#;
    let b_mod = analyze_modules(&[("Main.tz", b_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &b_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }

    // B with `Timed.tc`: function/lambda bodies returning `unit` stay plain blocks (D1).
    let timed_tc = r#"
def Delay :: own (unit -> unit) -> (unit -> unit) = \body -> body
def Run :: own (unit -> unit) -> unit = \body ->
    Debug.print "[timer started]"
    body ()
    Debug.print "[timer stopped]"
def Zero :: unit = ()
def Combine :: own unit -> own (unit -> unit) -> unit = \_first rest -> rest ()
"#;
    let timed_main = r#"
def greet :: ref Atomic<i64> -> string -> unit = \log name ->
    do Atomic.store log 1
    if name == "Ann" then
        let _ = Atomic.fetch_add log 10
        ()
def greet_checked :: ref Atomic<i64> -> string -> unit = \log name ->
    @requires (name != "")
    do Atomic.store log 2
    if name == "Ann" then
        let _ = Atomic.fetch_add log 20
        ()
test "gd38 timed" =
    let log = Atomic.create 0i64
    greet (ref log) "Ann"
    assert (Atomic.load (ref log) == 11)
    greet_checked (ref log) "Ann"
    assert (Atomic.load (ref log) == 22)
"#;
    let timed_mod = analyze_modules(&[("Timed.tc", timed_tc), ("Main.tz", timed_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let timed_ir = llvm::emit(&timed_mod, llvm::Entry::Library).unwrap();
    for fn_name in ["Main.greet(", "Main.greet_checked("] {
        let body = timed_ir
            .split("\n\n")
            .find(|b| {
                b.starts_with("define ")
                    && b.lines()
                        .next()
                        .unwrap()
                        .contains(&format!("@tz.fn.{fn_name}"))
            })
            .unwrap();
        assert!(!body.contains("Timed.Run"), "{fn_name}: {body}");
    }

    let each_full_tc = r#"
def Bind :: own [i64] -> own (i64 -> [i64]) -> [i64] = \items next -> Array.collect next (ref items)
def Return :: own i64 -> [i64] = \n -> [n]
def Yield :: own i64 -> [i64] = \n -> [n]
def Zero :: [i64] = []
def For :: own [i64] -> own (i64 -> [i64]) -> [i64] = \items body -> Array.collect body (ref items)
def Combine :: own [i64] -> own [i64] -> [i64] = \first rest -> Array.append (ref first) (ref rest)
"#;
    let each_sum_main = r#"
def sum :: own [i64] -> own [i64] -> [i64] = \xs m ->
    let mut total = 0i64
    for x in xs do
        total = total + x
    if total > 3 then
        let! k = m
        return k + total
    else
        let! k = m
        return k
test "gd38 each sum" =
    assert (sum [1, 2, 3] [4] == [10])
"#;
    let each_sum_mod = analyze_modules(&[("Each.tc", each_full_tc), ("Main.tz", each_sum_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&each_sum_mod, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // C: control statements containing binds in IO / Maybe bodies.
    let list_src = "def list :: own [i64] -> IO<unit> = \\numbers ->\n    for n in numbers do\n        do! IO.puts n\n    IO.puts \"done\"\n";
    let list_err = analyze_modules(&[("Main.tz", list_src)])
        .expect_err("trailing IO.puts after control-only do! must fail");
    assert_eq!(list_err.code, "E1003");
    let list_line = list_src[..list_err.span.start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    assert_eq!(list_line, 4, "{}", list_err.message);
    for bad in [
        "def m :: i64 -> IO<unit> = \\n ->\n    match n with\n    | 0 -> do! IO.puts \"zero\"\n    | _ -> ()\n    IO.puts \"done\"\n",
        "def f :: bool -> IO<unit> = \\ok ->\n    if ok then do! IO.puts \"a\"\n    IO.puts \"c\"\n",
        "def br :: unit -> IO<unit> = \\() ->\n    do! IO.pure ()\n    while true do\n        break\n",
    ] {
        let code = if bad.contains("break") {
            "E1023"
        } else {
            "E1003"
        };
        rejects(bad, code);
    }
    let warn_mod = analyze_modules(&[(
        "Main.tz",
        "def unreachable_line :: i64 -> i64 = \\n ->\n    if n > 5 then\n        return 1\n        Debug.print \"never\"\n    if n > 3 then\n        do! IO.puts \"large\"\n    n\n",
    )])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(
        warn_mod.warnings.iter().any(|w| w.code == "W1003"),
        "{:?}",
        warn_mod.warnings
    );
    let c_main = r#"
def list_ok :: own [i64] -> IO<unit> = \numbers ->
    for n in numbers do
        do! IO.pure ()
    do! IO.pure ()
def loop_only :: own [i64] -> IO<unit> = \numbers ->
    for _n in numbers do
        do! IO.pure ()
def if_only :: bool -> IO<unit> = \ok ->
    if ok then
        do! IO.pure ()
def if_braced :: bool -> IO<unit> = \ok -> { if ok then do! IO.pure () }
def if_else_unit :: bool -> IO<unit> = \ok ->
    if ok then do! IO.pure () else ()
def match_unit :: i64 -> IO<unit> = \n ->
    match n with
    | 0 -> do! IO.pure ()
    | _ -> ()
def maybe_branch :: i64 -> Maybe<i64> -> Maybe<i64> = \n m ->
    if n < 0 then return 0
    else
        let! x = m
        return x + n
def count_lazy :: ref Atomic<i64> -> bool -> IO<i64> = \count ok ->
    let k = Atomic.fetch_add count 1 + 1
    if ok then
        do! IO.pure ()
        return k
    else
        do! IO.pure ()
        return 0
def count_lazy_loop :: ref Atomic<i64> -> bool -> IO<i64> = \count ok ->
    let mut k = 0i64
    for _i in 1 ..= 2 do
        k = Atomic.fetch_add count 1 + 1
    if ok then
        do! IO.pure ()
        return k
    else
        return 0
def add :: i64 -> Maybe<i64> -> Maybe<i64> = \n m ->
    if n > 0 then
        let! x = m
        return x + n
    else
        None
def greet_ok :: bool -> IO<unit> = \ok ->
    if ok then
        do! IO.pure ()
    else
        IO.pure ()
def find :: ref [i64] -> i64 -> Maybe<i64> = \xs n ->
    for x in xs do
        if x == n then
            do! IO.pure ()
            return Some x
    None
def only_do :: unit -> IO<unit> = \() ->
    do Debug.print "x"
def log_std :: Maybe<i64> -> own string -> Maybe<i64> = \m label ->
    match! m with
    | 0 -> Debug.print $"zero {label}"
    | _ -> ()
    Debug.print label
    return 1
def sum_maybe :: own [i64] -> Maybe<i64> -> Maybe<i64> = \xs m ->
    let mut total = 0i64
    for x in xs do total = total + x
    if total > 3 then
        let! k = m
        return k + total
    else
        let! k = m
        return k
def wrap_maybe :: i64 -> Maybe<i64> -> Maybe<Maybe<i64>> = \n m ->
    if n > 0 then
        let! x = m
        return Some x
    else
        return None
def count_direct :: i32 -> i32 = \limit ->
    let mut n = 0
    for i = 1 to 3 do
        n = n + i
    if n > limit then
        do! IO.pure ()
    n + 10;
    n
test "gd38 c" =
    assert (count_direct 3 == 6)
    do! list_ok [1, 2]
    do! loop_only [1, 2]
    do! if_only true
    do! if_braced true
    do! if_else_unit true
    do! match_unit 0
    assert (Maybe.or (-1) (maybe_branch (-1) None) == 0)
    assert (Maybe.or (-1) (maybe_branch 2 (Some 5)) == 7)
    let counter = Atomic.create 0i64
    let action = count_lazy (ref counter) true
    assert (Atomic.load (ref counter) == 0)
    let! t1 = action
    let! t2 = action
    assert (t1 == 1 && t2 == 2)
    let c2 = Atomic.create 0i64
    let a2 = count_lazy_loop (ref c2) true
    assert (Atomic.load (ref c2) == 0)
    let! l1 = a2
    let! l2 = a2
    assert (l1 == 2 && l2 == 4)
    assert (Maybe.or (-1) (add 3 (Some 4)) == 7)
    do! greet_ok true
    assert (Maybe.or (-1) (find (ref [1, 2, 3]) 2) == 2)
    assert (Maybe.or (-1) (sum_maybe [1, 2, 3] (Some 4)) == 10)
    assert (Maybe.is_none (wrap_maybe 0 (Some 1)))
    assert (Maybe.or (-1) (log_std (Some 0) "a") == 1)
"#;
    let c_mod = analyze_modules(&[("Main.tz", c_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &c_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }

    // D: builder without `Bind` (only `BindReturn` / `Bind2` / `Return`).
    for plan_tc in [
        r#"
record Plan<'a> { value: 'a, hours: i64 }
def Bind2 :: own Plan<'a> -> own Plan<'b> -> own ('a -> 'b -> 'c) -> Plan<'c> = \a b f ->
    Plan { value: f a.value b.value, hours: Int.max a.hours b.hours }
def BindReturn :: own Plan<'a> -> own ('a -> 'b) -> Plan<'b> = \a f ->
    Plan { value: f a.value, hours: a.hours }
def Return :: own 'a -> Plan<'a> = \x -> Plan { value: x, hours: 0 }
def step :: i64 -> i64 -> Plan<i64> = \hours value -> Plan { value: value, hours: hours }
"#,
        r#"
record Plan<'a> { value: 'a, hours: i64 }
def Bind2 :: own Plan<'a> -> own Plan<'b> -> own ('a -> 'b -> 'c) -> Plan<'c> = \a b f ->
    Plan { value: f a.value b.value, hours: Int.max a.hours b.hours }
def BindReturn :: own Plan<'a> -> own ('a -> 'b) -> Plan<'b> = \a f ->
    Plan { value: f a.value, hours: a.hours }
def step :: i64 -> i64 -> Plan<i64> = \hours value -> Plan { value: value, hours: hours }
"#,
    ] {
        let d_main = r#"
def both :: i64 -> Plan<i64> = \n ->
    let! a = Plan.step 3 n
    and! b = Plan.step 5 (n * 10)
    return a + b
def single :: i64 -> Plan<i64> = \n ->
    let! a = Plan.step 3 n
    return a + 1
test "gd38 d" =
    let p = both 4
    let q = single 4
    assert (p.value == 44 && p.hours == 5 && q.value == 5 && q.hours == 3)
"#;
        let d_mod = analyze_modules(&[("Plan.tc", plan_tc), ("Main.tz", d_main)])
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let report = run_tests(&d_mod, &TestOptions::default()).unwrap();
        assert!(
            report.results[0].failure.is_none(),
            "{:?}",
            report.results[0].failure
        );
    }
    let d_err = analyze_modules(&[
        (
            "Plan.tc",
            "record Plan<'a> { value: 'a, hours: i64 }\ndef BindReturn :: own Plan<'a> -> own ('a -> 'b) -> Plan<'b> = \\a f -> Plan { value: f a.value, hours: a.hours }\ndef step :: i64 -> i64 -> Plan<i64> = \\h v -> Plan { value: v, hours: h }\n",
        ),
        (
            "Main.tz",
            "def two :: i64 -> Plan<i64> = \\n ->\n    let! a = Plan.step 1 n\n    let! b = Plan.step 2 a\n    return b\n",
        ),
    ])
    .expect_err("two let! without Bind must fail");
    assert_eq!(d_err.code, "E1018");
    assert!(
        d_err.message.contains("does not define 'Bind'"),
        "{}",
        d_err.message
    );

    // D-cont: `return!` prefers the current builder's `ReturnFrom` when it matches the value and
    // closed expected result type, and falls back to `Bind` / `Return` otherwise.
    let bag_tc = r#"
record Bag { items: [i64] }
def Yield :: i64 -> Bag = \v -> Bag { items: [v] }
def ReturnFrom :: own [i64] -> Bag = \vs -> Bag { items: vs }
def Combine :: own Bag -> own Bag -> Bag = \a b -> Bag { items: Array.append a.items b.items }
"#;
    let bag_main = r#"
def bare :: unit -> Bag = \() ->
    yield 1
    return! [2, 3]
def branch :: bool -> Bag = \c ->
    if c then return! [2, 3] else yield 1
test "gd38 return_from" =
    assert ((bare ()).items.length == 3)
    assert ((branch true).items.length == 2)
    assert ((branch false).items.length == 1)
"#;
    let bag_mod = analyze_modules(&[("Bag.tc", bag_tc), ("Main.tz", bag_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let bag_bind_tc = r#"
record Bag { items: [i64] }
def Bind :: i64 -> own (i64 -> Bag) -> Bag = \v f -> f v
def Yield :: i64 -> Bag = \v -> Bag { items: [v] }
def ReturnFrom :: own [i64] -> Bag = \vs -> Bag { items: vs }
def Combine :: own Bag -> own Bag -> Bag = \a b -> Bag { items: Array.append a.items b.items }
"#;
    let bag_bind_main = r#"
def bare :: unit -> Bag = \() ->
    let! a = 5i64
    yield a
    return! [2, 3]
test "gd38 return_from bind" =
    assert ((bare ()).items.length == 3)
"#;
    let bag_bind_mod = analyze_modules(&[("Bag.tc", bag_bind_tc), ("Main.tz", bag_bind_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &bag_bind_mod,
            &TestOptions {
                optimization,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}",
            report.results[0].failure
        );
    }
    for optimization in [0, 3] {
        let report = run_tests(
            &bag_mod,
            &TestOptions {
                optimization,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}",
            report.results[0].failure
        );
    }

    let bag_bad = analyze_modules(&[
        ("Bag.tc", bag_tc),
        (
            "Main.tz",
            "def bare :: unit -> Bag = \\() ->\n    return! true\n",
        ),
    ])
    .expect_err("mismatched return! must fail");
    assert_eq!(bag_bad.code, "E1003");
    let bag_missing = analyze_modules(&[
        (
            "Bag.tc",
            "record Bag { items: [i64] }\ndef Yield :: i64 -> Bag = \\v -> Bag { items: [v] }\n",
        ),
        (
            "Main.tz",
            "def bare :: unit -> Bag = \\() ->\n    return! [2, 3]\n",
        ),
    ])
    .expect_err("missing ReturnFrom must fail");
    assert_eq!(bag_missing.code, "E1018");
    assert!(
        bag_missing.message.contains("does not define 'ReturnFrom'"),
        "{}",
        bag_missing.message
    );

    let wrap_tc = r#"
record Wrap<'a> { value: Maybe<'a> }
def Bind :: own Wrap<'a> -> own ('a -> Wrap<'b>) -> Wrap<'b> = \w f ->
    match w.value with | Some v -> f v | None -> Wrap { value: None }
def Return :: own 'a -> Wrap<'a> = \x -> Wrap { value: Some x }
def ReturnFrom :: own Maybe<'a> -> Wrap<'a> = \m -> Wrap { value: m }
"#;
    let par_tc = r#"
record Par { tag: i64 }
def Return :: i64 -> Par = \v -> Par { tag: v }
def ReturnFrom :: own Maybe<i64> -> Par = \m -> Par { tag: Maybe.or (-1) m + 100 }
"#;
    let tag_tc = r#"
record Tag { kind: i64 }
def Return :: own [i64] -> Tag = \vs -> Tag { kind: vs.length }
def ReturnFrom :: own [i64] -> Tag = \vs -> Tag { kind: vs.length + 10 }
"#;
    let arr_tc = r#"
def Bind :: own [i64] -> own (i64 -> [i64]) -> [i64] = \xs f -> Array.collect f (ref xs)
def Return :: i64 -> [i64] = \x -> [x]
"#;
    let box_tc = r#"
record Box<'a> { value: 'a }
def Bind :: own Box<'a> -> own ('a -> Box<'b>) -> Box<'b> = \b f -> f b.value
def Return :: own 'a -> Box<'a> = \x -> Box { value: x }
def ReturnFrom :: own 'a -> Box<'a> = \x -> Box { value: x }
"#;
    let rf_main = r#"
def box_closed :: unit -> Box<Maybe<i64>> = \() ->
    return! Some 1i64
def tag_bare :: unit -> Tag = \() ->
    return! [2, 3]
def par_bare :: unit -> Par = \() ->
    return! Maybe.Some 42i64
def wrap_closed :: unit -> Wrap<Maybe<i64>> = \() ->
    return! Some 1i64
def wrap_open :: unit -> Wrap<Maybe<i64>> = \() ->
    let f = \() ->
        let! x = Wrap { value: Some 1i64 }
        return! Some (x + 1)
    f ()
def io_nested :: unit -> IO<Maybe<i64>> = \() ->
    do! IO.pure ()
    return! Some 1i64
def maybe_rf :: Maybe<i64> -> Maybe<i64> = \m ->
    let! x = m
    return! Some (x + 1)
test "gd38 return_from priority" =
    assert (Maybe.or 0 (box_closed ()).value == 1)
    assert ((tag_bare ()).kind == 12)
    assert ((par_bare ()).tag == 142)
    assert (Maybe.is_some (wrap_closed ()).value)
    assert (Maybe.is_some (wrap_open ()).value)
    let! io_v = io_nested ()
    assert (Maybe.or 0 io_v == 1)
    assert (Maybe.or 0 (maybe_rf (Some 1)) == 2)
"#;
    let rf_mod = analyze_modules(&[
        ("Box.tc", box_tc),
        ("Wrap.tc", wrap_tc),
        ("Par.tc", par_tc),
        ("Tag.tc", tag_tc),
        ("Arr.tc", arr_tc),
        ("Main.tz", rf_main),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &rf_mod,
            &TestOptions {
                optimization,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}",
            report.results[0].failure
        );
    }

    // Nested statement blocks keep their own lexical scope instead of shadowing enclosing bindings.
    let nested_scope_main = r#"
def plain_block :: bool -> IO<i64> = \ok -> {
    let x = 1i64;
    {
        let x = 2i64;
        ()
    };
    if ok then {
        do! IO.pure ();
        return x
    } else {
        return 0i64
    }
}
def bind_block :: bool -> IO<i64> = \ok -> {
    let x = 1i64;
    {
        let x = 2i64;
        do! IO.pure ()
    };
    if ok then {
        do! IO.pure ();
        return x
    } else {
        return 0i64
    }
}
test "gd38 nested block scope" =
    let! a = plain_block true
    let! b = plain_block false
    let! c = bind_block true
    let! d = bind_block false
    assert (a == 1)
    assert (b == 0)
    assert (c == 1)
    assert (d == 0)
"#;
    let nested_mod = analyze_modules(&[("Main.tz", nested_scope_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &nested_mod,
            &TestOptions {
                optimization,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            report.results[0].failure.is_none(),
            "-O{optimization}: {:?}",
            report.results[0].failure
        );
    }

    // Memoization regression: 20-deep nested bodies are accepted deterministically without exponential blowup.
    let mut nested_io = String::from("    do Debug.print \"x\"\n    Debug.print \"y\"");
    for _ in 0..20 {
        nested_io = format!(
            "    do Debug.print \"x\"\n    let _v: IO<unit> = {{\n{nested_io}\n    }}\n    Debug.print \"y\""
        );
    }
    let deep_io = format!("def f :: unit -> unit = \\() ->\n{nested_io}\n");
    let _ = analyze_modules(&[("Main.tz", &deep_io)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    let mut nested_maybe = format!("{}m", "    ".repeat(21));
    for i in (0..20).rev() {
        let indent = "    ".repeat(i + 1);
        nested_maybe = format!(
            "{indent}let f{i}: i64 -> Maybe<i64> = \\k ->\n{indent}    if k > 0 then\n{indent}        let! x = m\n{indent}        return x\n{indent}    else\n{nested_maybe}\n{indent}f{i} n"
        );
    }
    let deep_maybe =
        format!("def f :: i64 -> Maybe<i64> -> Maybe<i64> = \\n m ->\n{nested_maybe}\n");
    let _ = analyze_modules(&[("Main.tz", &deep_maybe)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn gd81_discarded_brace_block_branches_run_io_binds_directly() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Repro, both tables (missing effects & wrongly rejected), return/break/mut, and Step 4 `keep`.
    let main_src = r#"
def make :: i64 -> [i64] = \n -> new [i64](n, \i -> i)
def check_braces :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 {
        do! IO.pure ()
        let _ = Atomic.fetch_add log 1
    } else {
        do! IO.pure ()
        let _ = Atomic.fetch_add log 10
    }
    5
}
def check_indented :: i64 -> ref Atomic<i64> -> i64 = \p log ->
    if p > 0 {
        do! IO.pure ()
        let _ = Atomic.fetch_add log 1
    } else {
        do! IO.pure ()
        let _ = Atomic.fetch_add log 10
    }
    5
def early_branch :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; return 1; } else { do! IO.pure (); return 2; };
    5
}
def let_bang_branch :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { let! n = IO.pure 3; let _ = Atomic.fetch_add log n; } else { do! IO.pure (); };
    5
}
def if_let_branch :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if let Maybe.Some _ = Maybe.Some p { do! IO.pure (); let _ = Atomic.fetch_add log 1; } else { do! IO.pure (); };
    5
}
def match_branch :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    match p with | 1 -> { do! IO.pure (); let _ = Atomic.fetch_add log 1; } | _ -> { do! IO.pure (); };
    5
}
def nested_block :: ref Atomic<i64> -> i64 = \log -> {
    { do! IO.pure (); let _ = Atomic.fetch_add log 1; };
    5
}
def in_for :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    for _i in 0 ..< 2 do {
        if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; } else { do! IO.pure (); };
    };
    5
}
def if_no_else :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; };
    5
}
def if_else_plain :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; } else { let _ = Atomic.fetch_add log 10; };
    5
}
def mut_in_branches :: i64 -> i64 = \p -> {
    let mut n = 0;
    if p > 0 { do! IO.pure (); n = 1; } else { do! IO.pure (); n = 2; };
    n
}
def break_in_branch :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    for _i in 0 ..< 3 do {
        if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; break; } else { do! IO.pure (); };
    };
    5
}
def loop_before_bind :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { for _i in 0 ..< 2 do { let _ = Atomic.fetch_add log 1; }; do! IO.pure (); } else { do! IO.pure (); };
    5
}
def after_do_bang :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    do! IO.pure ();
    (if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 1; } else { do! IO.pure (); });
    5
}
def keep_maybe :: Maybe<i64> -> ref Atomic<i64> -> i64 = \m log -> {
    1 + 2;
    make 3;
    IO.pure ();
    IO { do! IO.pure (); };
    let _ = if true { do! IO.pure (); } else { do! IO.pure (); };
    if true { let _ = Atomic.fetch_add log 1; let! x = m; let _ = Atomic.fetch_add log x; return x } else { return 0 };
    { do Debug.print "a"; 42 };
    5
}
test "gd81" =
    let log = Atomic.create 0i64
    assert (check_braces 1 (ref log) == 5 && Atomic.load (ref log) == 1)
    assert (check_indented 1 (ref log) == 5 && Atomic.load (ref log) == 2)
    assert (early_branch 1 (ref log) == 1 && Atomic.load (ref log) == 3)
    assert (let_bang_branch 1 (ref log) == 5 && Atomic.load (ref log) == 6)
    assert (if_let_branch 1 (ref log) == 5 && Atomic.load (ref log) == 7)
    assert (match_branch 1 (ref log) == 5 && Atomic.load (ref log) == 8)
    assert (nested_block (ref log) == 5 && Atomic.load (ref log) == 9)
    assert (in_for 1 (ref log) == 5 && Atomic.load (ref log) == 11)
    assert (if_no_else 1 (ref log) == 5 && Atomic.load (ref log) == 12)
    assert (if_else_plain 1 (ref log) == 5 && Atomic.load (ref log) == 13)
    assert (mut_in_branches 1 == 1 && mut_in_branches 0 == 2)
    assert (break_in_branch 1 (ref log) == 5 && Atomic.load (ref log) == 14)
    assert (loop_before_bind 1 (ref log) == 5 && Atomic.load (ref log) == 16)
    assert (after_do_bang 1 (ref log) == 5 && Atomic.load (ref log) == 17)
    let mlog = Atomic.create 0i64
    assert (keep_maybe (Maybe.Some 7) (ref mlog) == 5 && Atomic.load (ref mlog) == 8)
"#;
    let module = analyze_modules(&[("Main.tz", main_src)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(
        module.warnings.iter().any(|w| w.code == "W1003"),
        "{:?}",
        module.warnings
    );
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
            .unwrap();
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }

    // Step 4 with `Step.tc`: custom unit builder still handles `i64` binds, while `IO` binds stay direct.
    let step_tc = r#"
def Bind :: i64 -> own (i64 -> unit) -> unit = \v f -> f v
def Zero :: unit = ()
"#;
    let step_main = r#"
def f :: i64 -> ref Atomic<i64> -> i64 = \p log -> {
    if p > 0 { let! v = 41i64; let _ = Atomic.fetch_add log v; } else { let! v = 42i64; let _ = Atomic.fetch_add log v; };
    if p > 0 { do! IO.pure (); let _ = Atomic.fetch_add log 100; } else { do! IO.pure (); let _ = Atomic.fetch_add log 200; };
    5
}
test "gd81 step" =
    let log = Atomic.create 0i64
    assert (f 1 (ref log) == 5 && Atomic.load (ref log) == 141)
"#;
    let step_mod = analyze_modules(&[("Step.tc", step_tc), ("Main.tz", step_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let step_report = run_tests(&step_mod, &TestOptions::default()).unwrap();
    assert!(step_report.results[0].failure.is_none());

    // Step 4 rejections (now consistent with indented blocks).
    for (bad, expected_msg) in [
        (
            "def f :: i64 -> i64 = \\p -> { if p > 0 { do! IO.puts \"x\"; } else { IO.puts \"y\" }; 5 }\n",
            "expected unit, found IO<unit>",
        ),
        (
            "def f :: i64 -> i64 = \\p -> { if p > 0 { do! IO.puts \"x\"; return \"s\"; }; 5 }\n",
            "expected i64, found string",
        ),
    ] {
        let err = analyze_modules(&[("Main.tz", bad)]).expect_err(bad);
        assert_eq!(err.code, "E1003", "{bad}: {}", err.message);
        assert!(err.message.contains(expected_msg), "{bad}: {}", err.message);
    }

    // `select`, lambda, `tzroutine`, `Arena.cyclic`, and top-level `AB;`.
    let extra = r#"
record Node { peer: Arena.Handle<Node> }
def lam :: i64 -> i64 = \p ->
    let f = \q -> { if q > 0 { do! IO.puts "x"; } else { do! IO.puts "y"; }; 5 }
    f p
def arena_ok :: i64 -> unit = \p -> {
    let mut g: Arena<Node> = Arena.empty();
    Arena.cyclic g {
        let a = Node { peer: b };
        let b = Node { peer: a };
        if p > 0 { do! IO.puts "x"; } else { do! IO.puts "y"; };
    }
}
def rt :: i64 -> unit = \p ->
    let h = tzroutine {
        if p > 0 { do! IO.puts "x"; } else { do! IO.puts "y"; };
        ()
    }
    let _ = h
def sel :: i64 -> i64 = \p -> {
    let ch: Channel<i64> = Channel.make 1;
    select
    | send 1i64 to ch -> { if p > 0 { do! IO.puts "x"; } else { do! IO.puts "y"; }; 5 }
    | default -> 0
}
if true { do! IO.puts "top"; } else { do! IO.puts "no"; };
0
"#;
    analyze_modules(&[("Main.tz", extra)]).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn gb45_std_maybe_result_blocks_inline_owners_and_drop_timing() {
    use std::process::Command;
    use tsuzuri::driver::{BuildOptions, Emit, OptLevel, Project, Target};

    let dir = std::env::temp_dir().join(format!("tz-gb45-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lib_source = r#"
record Level { depth: i64, log: Arc<Atomic<i64>> }
instance Drop<Level> {
    fn drop level =
        let log = Arc.get (ref level.log)
        Atomic.store log (Atomic.load log * 10 + level.depth)
}

record Holder { item: Maybe<i64> }

def count_owned :: own Arc<i64> -> i64 = \v -> Arc.strong_count (ref v)
def drop_level_arc :: own Arc<Level> -> unit = \_ -> ()
def take_maybe :: own Maybe<i64> -> i64 = \m -> Maybe.or (-1) m

export def with_block :: i64 -> i64 = \x0 ->
    let shared = Arc.new 5i64
    let r = Maybe {
        let! x = Some x0
        return (match Arc.try_unwrap shared with | Ok value -> value + x | Error _ -> 0)
    }
    Maybe.or 100 r

export def with_call :: i64 -> i64 = \x0 ->
    let shared = Arc.new 5i64
    let r = Maybe.map (\x -> match Arc.try_unwrap shared with | Ok value -> value + x | Error _ -> 0) (Some x0)
    Maybe.or 100 r

def rec descend_inner :: ref Arc<Atomic<i64>> -> i64 -> Maybe<i64> = \log n -> Maybe {
    let! x = if n == 0 then None else Some n
    let level = Level { depth: x, log: Arc.share log }
    return! descend_inner log (level.depth - 1)
}

export def descend_order :: i64 -> i64 = \n ->
    let log = Arc.new (Atomic.create 0)
    let none = Maybe.is_none (descend_inner (ref log) n)
    Atomic.load (Arc.get (ref log)) * 10 + (if none then 1 else 0)

export def maybe_one_move :: i64 -> i64 = \v ->
    let shared = Arc.new v
    Maybe.or (-1) (Maybe { let! _x = Some 1i64; return count_owned shared })

export def maybe_two_move :: i64 -> i64 = \v ->
    let shared = Arc.new v
    Maybe.or (-1) (Maybe { let! _x = Some 1i64; let! _y = Some 2i64; return count_owned shared })

export def maybe_one_borrow :: i64 -> i64 = \v ->
    let shared = Arc.new v
    Maybe.or (-1) (Maybe { let! _x = Some 1i64; return Arc.strong_count (ref shared) })

export def maybe_if_branch :: i64 -> i64 = \flag ->
    let shared = Arc.new 5i64
    let m = if flag > 0 then Maybe { let! _x = Some 1i64; return count_owned shared } else None
    Maybe.or (-1) m

export def maybe_match_result :: i64 -> i64 = \flag ->
    let shared = Arc.new 5i64
    let m = match flag > 0 with
        | true -> Maybe { let! _x = Some 1i64; return count_owned shared }
        | false -> None
    Maybe.or (-1) m

export def maybe_record_field :: i64 -> i64 = \v ->
    let shared = Arc.new v
    let h = Holder { item: Maybe { let! _x = Some 1i64; return count_owned shared } }
    Maybe.or (-1) h.item

export def maybe_own_arg :: i64 -> i64 = \v ->
    let shared = Arc.new v
    take_maybe (Maybe { let! _x = Some 1i64; return count_owned shared })

export def result_one_move :: i64 -> i64 = \v ->
    let shared = Arc.new v
    let r: Result<i64, string> = Result { let! _x = Ok 1i64; return count_owned shared }
    Result.or (-1) r

export def result_two_move :: i64 -> i64 = \v ->
    let shared = Arc.new v
    let r: Result<i64, string> = Result { let! _x = Ok 1i64; let! _y = Ok 2i64; return count_owned shared }
    Result.or (-1) r

export def result_one_borrow :: i64 -> i64 = \v ->
    let shared = Arc.new v
    let r: Result<i64, string> = Result { let! _x = Ok 1i64; return Arc.strong_count (ref shared) }
    Result.or (-1) r

export def arc_drop_mid_body :: i64 -> i64 = \v ->
    let log = Arc.new (Atomic.create 0)
    let log_in = Arc.share (ref log)
    let held = Arc.new (Level { depth: v, log: Arc.share (ref log) })
    let r = Maybe {
        let! _x = Some 1i64
        drop_level_arc held
        let after_move = Atomic.load (Arc.get (ref log_in))
        return after_move
    }
    Maybe.or (-1) r * 10 + Atomic.load (Arc.get (ref log))

def rec tail_arc_loop :: i64 -> Maybe<i64> = \n -> Maybe {
    let! x = Some n
    let held = Arc.new x
    if Arc.strong_count (ref held) != 1 then return (-1)
    elif x == 0 then return 0
    else return! tail_arc_loop (x - 1)
}

export def tail_arc :: i64 -> i64 = \n ->
    Maybe.or 99 (tail_arc_loop n)
"#;
    let main_src = format!(
        "{lib_source}\nlet out = $\"{{with_block 1}} {{with_call 1}} {{descend_order 2}} {{maybe_one_move 5}} {{maybe_two_move 5}} {{maybe_one_borrow 5}} {{maybe_if_branch 1}} {{maybe_match_result 1}} {{maybe_record_field 5}} {{maybe_own_arg 5}} {{result_one_move 5}} {{result_two_move 5}} {{result_one_borrow 5}} {{arc_drop_mid_body 7}} {{tail_arc 1000000}}\"\nout\n"
    );
    std::fs::write(dir.join("Main.tz"), &main_src).unwrap();
    let project = Project::load(&dir.join("Main.tz")).unwrap();
    let checked = project.analyze().unwrap();
    let ir = llvm::emit_target(&checked, llvm::Entry::Library, false).unwrap();
    assert!(
        !ir.contains("@tz.fn.Maybe.Bind"),
        "Maybe blocks with Arc/Drop must inline Bind:\n{ir}"
    );
    assert!(
        !ir.contains("@tz.fn.Result.Bind"),
        "Result blocks with Arc/Drop must inline Bind:\n{ir}"
    );

    let expected_native = "6 0 211 1 1 1 1 1 1 1 1 1 1 77 0";
    let expected_wasm = "6 0 211 1 1 1 1 1 1 1 1 1 1 77";
    for opt in [OptLevel::O0, OptLevel::O3] {
        let exe = dir.join(format!("gb45-{opt:?}"));
        tsuzuri::driver::build(
            &checked,
            &project,
            &exe,
            BuildOptions {
                target: Target::Native,
                emit: Emit::Executable,
                optimization: opt,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let out = Command::new(&exe).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected_native);

        let wasm_out = dir.join(format!("gb45-{opt:?}.wasm"));
        tsuzuri::driver::build(
            &checked,
            &project,
            &wasm_out,
            BuildOptions {
                target: Target::Wasm32,
                emit: Emit::Wasm,
                optimization: opt,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let script = format!(
            "const fs=require('fs'); WebAssembly.instantiate(fs.readFileSync({:?})).then(({{instance}})=>{{ const e=instance.exports; const vals=[e.tz_with_block(1n),e.tz_with_call(1n),e.tz_descend_order(2n),e.tz_maybe_one_move(5n),e.tz_maybe_two_move(5n),e.tz_maybe_one_borrow(5n),e.tz_maybe_if_branch(1n),e.tz_maybe_match_result(1n),e.tz_maybe_record_field(5n),e.tz_maybe_own_arg(5n),e.tz_result_one_move(5n),e.tz_result_two_move(5n),e.tz_result_one_borrow(5n),e.tz_arc_drop_mid_body(7n)]; console.log(vals.map(v=>v.toString()).join(' ')); }});",
            wasm_out
        );
        let node = Command::new("node").args(["-e", &script]).output().unwrap();
        assert!(node.status.success(), "{node:?}");
        assert_eq!(String::from_utf8_lossy(&node.stdout).trim(), expected_wasm);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gc40_counted_loops_in_computation_bodies() {
    let accepted = [
        r#"
def main :: unit -> i32 = \() ->
    let mut total = 0
    for i = 1 to 3 do
        total = total + i
    do! IO.puts $"{total}"
    0
"#,
        r#"
def main :: unit -> i32 = \() ->
    do! IO.puts "start"
    let mut total = 0
    for i = 1 to 3 do
        total = total + i
    0
"#,
        r#"
def main :: unit -> i32 = \() ->
    let mut total = 0
    for i = 1 to 3 do
        total = total + i
    do Debug.print $"{total}"
    0
"#,
        r#"
def sum_to :: i64 -> i64 = \n ->
    let mut total = 0
    for i = 1 to n do
        total = total + i
    return total
"#,
        r#"
def down :: i64 -> unit = \n ->
    for i = n downto 1 do
        Debug.print $"{i}"
    do! IO.puts "end"
"#,
        r#"
def nested :: bool -> unit = \flag ->
    if flag then
        for i = 1 to 3 do
            Debug.print $"{i}"
    for i = 1 to 2 do
        for j = 1 to 2 do
            Debug.print $"{i + j}"
    do! IO.puts "done"
"#,
        r#"
def in_io :: i64 -> IO<i64> = \n -> IO {
    let mut total = 0
    for i = 1 to n do
        total = total + i
    for j = 2i8u downto 0i8u do
        total = total + j as i64
    return total
}
"#,
        r#"
def in_routine :: unit -> unit = \() ->
    let _ = tzroutine {
        let mut total = 0
        for i = 1 to 3 do
            total = total + i
        do! IO.puts $"{total}"
    }
    ()
"#,
        r#"
let mut total = 0
for i = 1 to 3 do
    total = total + i
do! IO.puts $"{total}"
0
"#,
        r#"
def self_do :: i64 -> unit = \n ->
    for i = n downto 1 do
        do! IO.puts $"{i}"
"#,
    ];
    for source in accepted {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
        let formatted =
            tsuzuri::formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
                .unwrap();
        analyze_modules(&[("Main.tz", &formatted.formatted)]).unwrap_or_else(|error| {
            panic!("{}\n{}: {}", formatted.formatted, error.code, error.message)
        });
    }

    let err_range = analyze_modules(&[(
        "Main.tz",
        "def f :: Maybe<i64> = { let! x = Some 1; for i = 1 to 3 do { do! Some () }; return x }",
    )])
    .expect_err("range in Maybe.For must fail");
    assert_eq!(err_range.code, "E1005", "{}", err_range.message);

    let err_pat = analyze_modules(&[(
        "Main.tz",
        "def main :: unit -> i32 = \\() ->\n    for (a, b) = 1 to 3 do\n        Debug.print $\"{a}\"\n    do! IO.puts \"done\"\n    0\n",
    )])
    .expect_err("tuple pattern with for...to must fail");
    assert_eq!(err_pat.code, "E0002", "{}", err_pat.message);
    assert!(
        err_pat
            .message
            .contains("a for...to loop requires an identifier"),
        "{}",
        err_pat.message
    );
}

#[test]
fn gd91_destructuring_let_before_bind_and_numeric_literal_builders() {
    let count_poly = "def Return :: i64 -> i64 = \\value -> value\ndef Bind :: own 'a -> own ('a -> i64) -> i64 = \\value next -> next value + 1\n";
    let count_i64 = "def Return :: i64 -> i64 = \\value -> value\ndef Bind :: i64 -> own (i64 -> i64) -> i64 = \\value next -> next value + 1\n";
    let float_b = "def Return :: f64 -> f64 = \\value -> value\ndef Bind :: f64 -> own (f64 -> f64) -> f64 = \\value next -> next value + 0.5\n";

    // Defect 1 accepted shapes (including nested 20-deep destructuring let, shadowing, entry control).
    for source in [
        "let (a, b) = (1, 2)\nlet! x = IO.pure a\ndo! IO.puts (x + b)",
        "let f = \\(n: i64) ->\n    let (a, b) = (n, n + 1)\n    let! x = Some a\n    return x + b\nDebug.print (Maybe.or 0 (f 1))",
        "record P { x: i64, y: i64 }\nlet f = \\() ->\n    let P { x, y } = P { x: 1, y: 2 }\n    let! v = Some x\n    return v + y\nDebug.print (Maybe.or 0 (f ()))",
        "let () = Debug.print \"u\"\nlet! x = IO.pure 1\ndo! IO.puts x",
        "let (a, b) = (1, 2)\nlet (c, d) = (3, 4)\nlet! x = IO.pure (a + c)\ndo! IO.puts (x + b + d)",
        "let f = \\() ->\n    let (a, b) = (1, 2)\n    do! Some ()\n    return a + b\nMaybe.or 0 (f ())",
        "let f = \\() ->\n    let (a, b) = (1, 2)\n    match! Some a with\n    | v -> return v + b\nMaybe.or 0 (f ())",
        "let f = \\() ->\n    let (a, b) = (1, 2)\n    let! x = Some a\n    and! y = Some b\n    return x + y\nMaybe.or 0 (f ())",
        "let f = \\() ->\n    let (a, b) = (1, 2)\n    return! Some (a + b)\nMaybe.or 0 (f ())",
        "let v = {\n    let (a, b) = (1, 2)\n    let! x = Some a\n    return x + b\n}\nMaybe.or 0 v",
        "let (a, b) = (1, 2)\nfor _i in 0 ..< 1 do Debug.print \"loop\"\ndo! IO.puts (a + b)\n0",
        "let f = \\(a: i64) ->\n    let (b, a) = (a + 1, a * 10)\n    let! x = Some a\n    return x + b\nMaybe.or 0 (f 1)",
    ] {
        let module = analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }

    // 20-deep nested destructuring let must not re-probe exponentially.
    let mut nested = String::from("Some 1i64");
    for _ in 0..20 {
        nested = format!("{{ let (m, b) = ({nested}, 2i64); let! x = m; return x + b }}");
    }
    let deep_src = format!("let v = {nested}\nDebug.print (Maybe.or 0 v)\n");
    let deep_mod = analyze_modules(&[("Main.tz", &deep_src)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    llvm::emit(&deep_mod, llvm::Entry::Library).unwrap();

    // Error propagation after destructuring let must not be masked by E1018.
    let err_type = analyze_modules(&[(
        "Main.tz",
        "let (a, b) = (1, \"s\")\nlet! x = IO.pure a\ndo! IO.puts (x + b)",
    )])
    .expect_err("type error after destructuring let");
    assert_eq!(err_type.code, "E1003", "{}", err_type.message);

    let err_exh = analyze_modules(&[(
        "Main.tz",
        "let f = \\() ->\n    let Some a = Some 1\n    let! x = Some a\n    return x\n",
    )])
    .expect_err("refutable let before bind");
    assert_eq!(err_exh.code, "E1021", "{}", err_exh.message);

    // Control statement before bind in untyped lambda remains E1018.
    let err_ctrl = analyze_modules(&[(
        "Main.tz",
        "let f = \\() ->\n    let (a, _b) = (1, 2)\n    for _i in 0 ..< 1 do ()\n    let! x = Some a\n    return x\n",
    )])
    .expect_err("control before bind in lambda");
    assert_eq!(err_ctrl.code, "E1018", "{}", err_ctrl.message);

    // Defect 2: numeric literal builders.
    let err_no_builder = analyze_modules(&[("Main.tz", "let! first = 20\nreturn first")])
        .expect_err("no builder accepts integer literal");
    assert_eq!(err_no_builder.code, "E1018", "{}", err_no_builder.message);
    assert!(
        err_no_builder
            .message
            .contains("no computation builder has a Bind operation for this value"),
        "{}",
        err_no_builder.message
    );

    let err_float_only = analyze_modules(&[
        ("FloatB.tc", float_b),
        ("Main.tz", "let! first = 20\nreturn first"),
    ])
    .expect_err("float-only builder rejects integer literal with E1003");
    assert_eq!(err_float_only.code, "E1003", "{}", err_float_only.message);

    for (files, code) in [
        (
            vec![
                ("Count.tc", count_poly),
                (
                    "Main.tz",
                    "def lit :: unit -> i64 = \\() ->\n    let! first = 20\n    let! second = 22\n    return first + second\n",
                ),
            ],
            "count_poly fn",
        ),
        (
            vec![
                ("Count.tc", count_i64),
                (
                    "Main.tz",
                    "let lit = {\n    let! first = 20\n    return first\n}\nDebug.print lit\n",
                ),
            ],
            "count_i64 block",
        ),
        (
            vec![
                ("Count.tc", count_poly),
                ("FloatB.tc", float_b),
                (
                    "Main.tz",
                    "def lit :: unit -> i64 = \\() ->\n    let! first = 20\n    let! second = 22\n    return first + second\n",
                ),
            ],
            "count_poly + float_b fn",
        ),
        (
            vec![
                ("Count.tc", count_i64),
                ("FloatB.tc", float_b),
                (
                    "Main.tz",
                    "let a = { let! first = 20; return first }\nlet b = { let! first = 20 + 1; return first }\nlet c = { let! first = -20; return first }\nlet d = { let! first = 2.5; return first }\nDebug.print (a + b + c)\nDebug.print d\n",
                ),
            ],
            "count_i64 + float_b dispatch",
        ),
        (
            vec![
                ("Count.tc", count_poly),
                (
                    "Main.tz",
                    "let! line = IO.pure (Some 3)\nlet! value = line\ndo! IO.puts value\n",
                ),
            ],
            "preserved IO with count_poly",
        ),
    ] {
        let module =
            analyze_modules(&files).unwrap_or_else(|e| panic!("{code}: {}: {}", e.code, e.message));
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }
}

#[test]
fn gd94_spaced_bang_reads_as_logical_not() {
    let no_return_from =
        "def Return :: 'a -> 'a = \\v -> v\ndef Bind :: 'a -> ('a -> 'b) -> 'b = \\v k -> k v\n";
    let accepted = [
        vec![(
            "Main.tz",
            "def is_odd :: i64 -> bool = \\n ->\n    let even = n % 2 == 0\n    return !even\ndef pick :: bool -> i64 = \\ok ->\n    match !ok with\n    | true -> 1\n    | false -> 2\ndef flip :: bool -> Maybe<bool> = \\ok -> Maybe {\n    let! _ = Some 1\n    return !ok\n}\n",
        )],
        vec![(
            "Main.tz",
            "def a :: bool -> bool = \\even -> { let x = even; return !x }\ndef b :: bool -> i64 = \\ok -> { match !ok with | true -> 1 | false -> 2 }\n",
        )],
        vec![(
            "Main.tz",
            "def f :: bool -> bool = \\ok ->\n    if true then\n        match !ok with\n        | true -> return true\n        | false -> return false\n    false\n",
        )],
        vec![(
            "Main.tz",
            "let ok = true\nmatch !ok with\n| true -> Debug.print \"1\"\n| false -> Debug.print \"2\"\n",
        )],
        vec![(
            "Main.tz",
            "let f = \\(n: i64) ->\n    let even = n % 2 == 0\n    return !even\nDebug.print (str (f 3))\n",
        )],
        vec![(
            "Main.tz",
            "const def is_odd :: i64 -> bool = \\n ->\n    let even = n % 2 == 0\n    return !even\n",
        )],
        vec![(
            "Main.tz",
            "def f :: bool -> bool = \\even ->\n    let x = even\n    return\n        !x\ndef g :: bool -> bool = \\even ->\n    let x = even\n    return /* c */ !x\n",
        )],
        vec![(
            "Main.tz",
            "def f :: bool -> IO<unit> = \\ok -> IO {\n    do !ok |> ignore\n    return ()\n}\n",
        )],
        vec![
            ("NoRf.tc", no_return_from),
            (
                "Main.tz",
                "def f :: bool -> bool = \\seen -> NoRf {\n    let! x = seen\n    return !x\n}\n",
            ),
        ],
    ];
    for files in accepted {
        let module = analyze_modules(&files)
            .unwrap_or_else(|e| panic!("{files:?}\n{}: {}", e.code, e.message));
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }

    // Programs that previously abused spaced `!` as keyword-bang now fail with E1003.
    for source in [
        "def ret :: Maybe<i64> -> Maybe<i64> = \\m -> Maybe {\n    let! _x = m\n    return ! Some 3\n}\n",
        "def act :: Maybe<unit> -> Maybe<i64> = \\m -> Maybe {\n    do !m\n    return 1\n}\n",
        "def pick :: Maybe<bool> -> Maybe<i64> = \\m -> Maybe {\n    match !m with\n    | true -> return 1\n    | false -> return 2\n}\n",
    ] {
        let err = analyze_modules(&[("Main.tz", source)]).expect_err(source);
        assert_eq!(err.code, "E1003", "{source}\n{}", err.message);
    }
}
