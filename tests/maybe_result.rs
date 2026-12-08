use tsuzuri::check::CheckedModule;
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn standard_types_constructors_and_functions_need_no_user_modules() {
    for source in [
        "let x: Maybe<i64> = Some 1\nMaybe.get x",
        "let x: Maybe<i64> = None\nMaybe.default_value 42 x",
        "let x: Result<i64, string> = Ok 42\nResult.get x",
        "let x: Result<i64, string> = Error \"bad\"\nResult.default_value 42 x",
        "Maybe.get (Maybe.map (n -> n + 1) (Some 41))",
        "Maybe.get (Maybe.filter (n -> *n > 0) (Some 42))",
        "let r: Result<i64, string> = Result.map_error (s -> s + \"!\") (Error \"bad\")\nResult.get_error r",
        "Result.get (Maybe.to_result \"missing\" (Some 42))",
        "let r: Result<i64, string> = Ok 42\nMaybe.get (Result.to_maybe r)",
        "let r: Result<Maybe<i64>, string> = Ok (Some 42)\nMaybe.get (Result.get r)",
        "let xs: [Maybe<i64>] = [None, Some 42]\nMaybe.default_value 0 xs[1]",
        "let constructor: i64 -> Maybe<i64> = Some\nMaybe.get (constructor 42)",
        "let constructor: string -> Result<i64, string> = Error\nResult.get_error (constructor \"bad\")",
    ] {
        accepts(source);
    }
    let module = accepts("42");
    assert!(module.warnings.is_empty(), "{:?}", module.warnings);
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(!ir.contains("tz.union.Maybe"));
    assert!(!ir.contains("tz.union.Result"));
}

#[test]
fn user_cases_take_precedence_without_changing_standard_library_types() {
    accepts(
        "union Local = None | Some of bool
         let x: Local = Some true
         let y: Maybe<i64> = Maybe.Some 42
         Maybe.get y",
    );
    let error = analyze_modules(&[
        ("Main.tz", "let value = Some 42\n0"),
        ("First.tz", "union First = Some of i64"),
        ("Second.tz", "union Second = Some of i64"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1004");
}

#[test]
fn rejects_unresolved_types_invalid_errors_noncopy_iteration_and_abi() {
    for (source, code) in [
        ("let x = None\n0", "E1015"),
        ("let x = Error \"bad\"\n0", "E1015"),
        (
            "let r: Result<i64, string> = Result { let! n = Ok 1; return! Error 2 }\n0",
            "E1003",
        ),
        (
            "Maybe.get (Maybe { for s in [\"a\"] do do! Some (); return 1 })",
            "E1005",
        ),
        ("export def bad :: Maybe<i64>\nfn bad = Some 42", "E1008"),
        (
            "let result: Result<i64, string> = Ok 1\nlet mapped = Result.map_ref (r -> *r) (&result)\n0",
            "E1005",
        ),
        ("def unreachable :: i64\nfn unreachable = 0", "E1001"),
    ] {
        rejects(source, code);
    }
    accepts("def fail :: string\nfn fail = unreachable ()");
}

#[test]
fn shared_union_payloads_preserve_owners_and_input_lifetimes() {
    for source in [
        "let owner = 42\nlet borrowed: Maybe<&i64> = Some (ref owner)\n*(Maybe.get borrowed)",
        "let owner = 42\nlet borrowed: Result<&i64, i64> = Ok (ref owner)\n*(Result.get borrowed)",
        "def first :: ref [string] -> Maybe<ref string>\nfn first values = if values.length == 0 then None else Some (ref values[0])\nlet values = [\"owned\"]\n(Maybe.get (first (ref values))).length",
        "let number = 42\nlet value = Some (Some (ref number))\nlet copy = value\nmatch copy with | Some (Some borrowed) -> deref borrowed | _ -> 0",
        "def choose :: ref i64 -> ref i64 -> Maybe<ref i64>\nfn choose left right = Some left\nlet left = 20\nlet right = 22\nderef (Maybe.get (choose (ref left) (ref right)))",
        "record Stored { value: Maybe<ref i64> }\nlet owner = 42\nlet stored = Stored { value: Some (ref owner) }\nderef (Maybe.get stored.value)",
        "let mut value = 42\nlet borrowed = Some (ref mut value)\nmatch borrowed with | Some p -> deref p = 99 | None -> ()\nvalue",
    ] {
        let module = accepts(source);
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for source in [
        "def nested :: ref (Maybe<ref i64>) -> ref i64\nfn nested value = Maybe.get (deref value)\nlet mut owner = 42\nlet container = Some (ref owner)\nlet borrowed = nested (ref container)\nowner = 1\nderef borrowed",
        "def nested :: ref (Maybe<ref i64>) -> ref i64\nfn nested value = Maybe.get (deref value)\nlet owner = 42\nlet borrowed = { let container = Some (ref owner); nested (ref container) }\nderef borrowed",
        "let option = Some 42\nlet borrowed: Maybe<&i64> = Maybe.map_ref (value -> value) (&option)\n*(Maybe.get borrowed)",
        "let result: Result<i64, i64> = Ok 42\nlet borrowed: Result<&i64, i64> = Result.bind_ref (value -> Ok value) (&result)\n*(Result.get borrowed)",
        "let borrowed = { let value = 42; Some (ref value) }\n*(Maybe.get borrowed)",
        "let mut value = 42\nlet borrowed = Some (ref value)\nvalue = 1\n*(Maybe.get borrowed)",
        "let mut value = 42\nlet borrowed = Some (ref mut value)\nvalue = 1\nmatch borrowed with | Some p -> deref p | None -> 0",
        "let mut value = 42\nlet borrowed: Result<ref mut i64, i64> = Ok (ref mut value)\n()",
        "let mut value = 42\nlet borrowed = Some (Some (ref mut value))\n()",
        "record Stored { value: Maybe<ref mut i64> }",
        "let value = 42\nlet borrowed = Some (ref value)\ntzroutine { let _kept = borrowed }\n()",
        "def choose :: ref i64 -> ref i64 -> Maybe<ref i64>\nfn choose left right = Some left\nlet left = 20\nlet borrowed = { let right = 22; choose (ref left) (ref right) }\n*(Maybe.get borrowed)",
    ] {
        let error = analyze(source).expect_err(source);
        assert!(
            matches!(error.code, "E1013" | "E1014"),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
    }
}

#[test]
fn maps_borrowed_noncopy_payloads_without_inferred_copy_constraints() {
    for source in [
        "let option = Some \"hello\"\nMaybe.get (Maybe.map_ref size (&option))",
        "let option = Some \"hello\"\nMaybe.get (Maybe.bind_ref (s -> Some s.length) (&option))",
        "let result: Result<string, i64> = Ok \"hello\"\nResult.get (Result.map_ref size (&result))",
        "let result: Result<string, i64> = Ok \"hello\"\nResult.get (Result.bind_ref (s -> Ok s.length) (&result))",
        "let option = Some \"hello\"\nMaybe.get (Maybe.filter (s -> size s > 0) option)",
        "def length :: &(Maybe<'a>) -> (&'a -> i64) -> i64
         fn length option size =
             match option with
             | Some value -> size (&value)
             | None -> 0
         let value = Some \"hello\"
         length (&value) (s -> s.length)",
    ] {
        accepts(&format!(
            "def size :: &string -> i64\nfn size text = text.length\n{source}"
        ));
    }
}

#[test]
fn views_cover_nested_patterns_collections_strings_and_iteration() {
    for source in [
        "let value = Some (Some \"hello\")
         match &value with
         | Some inner -> match inner with | Some text -> text.length | None -> 0
         | None -> 0",
        "let words = [\"a\", \"bb\"]
         match &words with | [a; b] -> a.length + b.length | _ -> 0",
        "let words = [|\"a\", \"bb\", \"ccc\"|]
         match &words with
         | head :: tail ->
             let mut count = head.length
             for word in tail do count = count + word.length
             count
         | [||] -> 0",
        "let pairs = [(\"a\", 1), (\"bb\", 2)]
         let mut count = 0
         for (word, n) in pairs do count = count + word.length + n
         count",
        "def length :: &string -> i64
         fn length text = match *text with | value -> value.length
         let text = \"hello\"
         length (&text)",
        "let pair = ([\"a\"], \"bb\")
         match pair with | ([text], _) | (_, text) -> text.length",
        "let value = Some \"hello\"
         match &value with
         | Some text ->
             let borrowed = &text
             let length = u -> borrowed.length
             length ()
         | None -> 0",
    ] {
        accepts(source);
    }
}

#[test]
fn views_cannot_move_mutate_escape_or_outlive_the_matched_storage() {
    for (source, code) in [
        (
            "def bad :: &(Maybe<string>) -> string
             fn bad value = match value with | Some text -> text | None -> \"\"",
            "E1012",
        ),
        (
            "def bad :: &mut (Maybe<string>) -> i64
             fn bad value =
                 match *value with
                 | Some text ->
                     *value = None
                     text.length
                 | None -> 0",
            "E1014",
        ),
        (
            "def bad :: &mut (Maybe<string>) -> i64
             fn bad value =
                 match *value with
                 | Some text ->
                     let borrowed = &text
                     *value = None
                     borrowed.length
                 | None -> 0",
            "E1014",
        ),
        (
            "def bad :: &(Maybe<string>) -> &string
             fn bad value =
                 match value with | Some text -> &text | None -> unreachable ()",
            "E1013",
        ),
        (
            "def bad :: &(Maybe<string>) -> (unit -> i64)
             fn bad value =
                 match value with
                 | Some text ->
                     let borrowed = &text
                     u -> borrowed.length
                 | None -> u -> 0",
            "E1013",
        ),
        (
            "let pair = ([\"a\"], \"bb\")
             match pair with | ([text], _) | (_, text) -> text",
            "E1012",
        ),
        (
            "let value = Some \"hello\"
             match &value with | Some text -> { let r = &mut text; 0 } | None -> 0",
            "E1014",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn view_last_use_and_copy_snapshot_semantics_are_preserved() {
    accepts(
        "def size_and_clear :: &mut (Maybe<string>) -> i64
         fn size_and_clear value =
             match *value with
             | Some text ->
                 let size = text.length
                 *value = None
                 size
             | None -> 0",
    );
    const TAKE: &str = "def take :: &mut (Maybe<'a>) -> Maybe<'a>
        fn take value =
            match *value with
            | Some item ->
                *value = None
                Some item
            | None -> None\n";
    accepts(&format!(
        "{TAKE}let mut value = Some 42\nMaybe.get (take (&mut value))"
    ));
    accepts(&format!(
        "{TAKE}let mut value = Some [20, 22]\n(Maybe.get (take (&mut value))).length"
    ));
    rejects(
        &format!("{TAKE}let mut value = Some \"hello\"\nMaybe.get (take (&mut value))"),
        "E1005",
    );
}

#[test]
fn runtime_fixture_has_deterministic_import_free_lowering() {
    let module =
        analyze_modules(&[("Main.tz", include_str!("fixtures/maybe_result/Main.tz"))]).unwrap();
    assert!(module.warnings.is_empty(), "{:?}", module.warnings);
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(ir.contains("@tz.specialized."));
        assert!(ir.contains("switch i32"));
        for function in ir.split("\n\n").filter(|function| {
            function.starts_with("define internal")
                && ["@tz.fn.Maybe.For.", "@tz.fn.Result.For."]
                    .iter()
                    .any(|name| function.lines().next().unwrap().contains(name))
        }) {
            assert!(!function.contains("@tz.alloc("), "{function}");
        }
    }
}

/// B13: `Maybe` derives `Eq`, `Ord`, `Display`, `Hash` and `Default`, and `Result` derives `Eq`,
/// `Ord`, `Display` and `Hash`, with the constraints of `deriving` on their payloads.
#[test]
fn standard_instances_follow_the_rules_of_deriving() {
    for source in [
        "Some 1 == Some 1",
        "let missing: Maybe<i64> = None\nmissing < Some 0",
        "let parsed: Result<i64, string> = Ok 1\nparsed != Error \"bad\"",
        "let parsed: Result<f64, f64> = Ok (0.0 / 0.0)\nparsed >= Ok 1.0",
        "let text = Some \"a\"\nDisplay.display (ref text)",
        "let parsed: Result<i64, string> = Error \"bad\"\n$\"{parsed} {Some 'c'}\"",
        "let value = Some [1, 2]\nHash.hash (ref value)",
        "let missing: Maybe<string> = Default.default()\nMaybe.is_none (ref missing)",
        "let missing: Maybe<i64 -> i64> = Default.default()\nMaybe.is_none (ref missing)",
        "let keys = HashSet.empty() |> HashSet.insert (Some \"a\") |> HashSet.insert None\nHashSet.length (ref keys)",
        "let keys: Set<Result<i64, string>> = Set.empty() |> Set.insert (Ok 1) |> Set.insert (Error \"a\")\nSet.length (ref keys)",
        "let counts: Map<Maybe<i64>, i64> = Map.empty() |> Map.insert None 1\nMap.length (ref counts)",
        "def same :: Eq<'a> => ref Maybe<'a> -> ref Maybe<'a> -> bool\nfn same left right = Eq.eq left right\nlet value = Some \"a\"\nsame (ref value) (ref value)",
        "def lowest :: Ord<'a> => ref Result<'a, 'e> -> ref Result<'a, 'e> -> bool\nfn lowest left right = Ord.lt left right\n0",
    ] {
        let module = accepts(source);
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
    for (source, code) in [
        (
            "record Plain { x: i64 }\nSome (Plain { x: 1 }) == Some (Plain { x: 1 })",
            "E1005",
        ),
        (
            "record Equal { x: i64 } deriving (Eq)\nSome (Equal { x: 1 }) < Some (Equal { x: 2 })",
            "E1005",
        ),
        (
            "record Plain { x: i64 }\nlet value: Result<i64, Plain> = Ok 1\nDisplay.display (ref value)",
            "E1005",
        ),
        (
            "let callback: Maybe<i64 -> i64> = None\nHash.hash (ref callback)",
            "E1005",
        ),
        (
            "let parsed: Result<i64, string> = Default.default()\n0",
            "E1005",
        ),
        (
            "record Tag { x: i64 }\ninstance Display<Maybe<Tag>> { fn display _value = \"tag\" }\n0",
            "E1016",
        ),
        (
            "instance Hash<Result<'a, 'e>> { fn hash _value = 0i64u }\n0",
            "E1016",
        ),
        (
            "instance Default<Maybe<i64>> { fn default = Some 0 }\n0",
            "E1016",
        ),
    ] {
        rejects(source, code);
    }
    // A program that does not use them specializes none of their methods.
    let module = accepts(
        "let value: Maybe<i64> = Some 1\nlet parsed: Result<i64, string> = Ok 2\nMaybe.get value + Result.get parsed",
    );
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("Maybe.$instance"), "{ir}");
        assert!(!ir.contains("Result.$instance"), "{ir}");
    }
}
