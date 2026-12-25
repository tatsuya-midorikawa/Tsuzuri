use tsuzuri::{analyze, analyze_modules_with_std, llvm};

fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        for external in ["@printf", "@memcmp", "@strtod", "@strtof", "@snprintf"] {
            assert!(!ir.contains(external), "{external}");
        }
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
    }
    llvm::emit(&module, llvm::Entry::Library).unwrap()
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn provides_display_for_primitives_and_parse_for_numbers_and_bool() {
    for ty in [
        "i8", "i16", "i32", "i64", "i128", "i8u", "i16u", "i32u", "i64u", "i128u", "f16", "f32",
        "f64", "f128", "d32", "d64", "d128", "bool",
    ] {
        accepts(&format!(
            "def show :: {ty} -> string\nfn show value = str value
             def display :: &{ty} -> string\nfn display value = Display.display value
             def parse :: &string -> Maybe<{ty}>\nfn parse text = Parse.parse text"
        ));
    }
    accepts("str ()");
    accepts("let text = \"abc\"\nDisplay.display (&text)");
    let ir = accepts("str 42");
    // An integer has its own formatter; floats and decimals still use the numeric runtime.
    assert!(ir.contains("@tz.integer.format"));
    assert!(!ir.contains("@tsuzuri_soft_"), "{ir}");
    assert!(accepts("str 0.1").contains("@tsuzuri_soft_format"));
    // An integer is parsed by the integer runtime; floats and decimals by the numeric runtime.
    let ir = accepts("def parse :: &string -> Maybe<i64>\nfn parse s = Parse.parse s");
    assert!(ir.contains("@tz.integer.parse("), "{ir}");
    assert!(!ir.contains("@tsuzuri_soft_"), "{ir}");
    assert!(
        accepts("def parse :: &string -> Maybe<f64>\nfn parse s = Parse.parse s")
            .contains("@tsuzuri_soft_parse")
    );
}

#[test]
fn method_values_and_generic_constraints_use_normal_specialization() {
    accepts(
        "def render :: Display<'a> => 'a -> string
         fn render value = str value
         let show = Display.display
         let value = 42
         show (&value) + render true",
    );
    accepts(
        "def parse :: Parse<'a> => &string -> Maybe<'a>
         fn parse text = Parse.parse text
         let parser: &string -> Maybe<i64> = Parse.parse
         let text = \"42\"
         let first = parser (&text)
         let second: Maybe<i64> = parse (&text)
         Maybe.get first + Maybe.get second",
    );
}

#[test]
fn user_instances_are_used_by_to_string_and_parse() {
    let ir = accepts(
        "record Label { text: string }
         instance Display<Label> {
             fn display value = strdup (&value.text)
         }
         instance Parse<Label> {
             fn parse text = Some (Label { text: strdup text })
         }
         let text = \"owned\"
         let parsed: Maybe<Label> = Parse.parse (&text)
         str (Maybe.get parsed)",
    );
    assert!(ir.contains("$instance."));
    accepts(
        "union Flag = On | Off
         instance Display<Flag> {
             fn display flag = match flag with | On -> \"on\" | Off -> \"off\"
         }
         str On",
    );
    rejects(
        "record Label { text: string }
         instance Display<Label> {
             fn display value = str (Label { text: strdup (&value.text) })
         }
         0",
        "E1019",
    );
}

#[test]
fn rejects_missing_or_overridden_instances_and_preserves_ownership() {
    for (source, code) in [
        (
            "record R { x: i64 }\ndef f :: R -> string\nfn f r = str r",
            "E1005",
        ),
        (
            "def f :: &string -> Maybe<string>\nfn f text = Parse.parse text",
            "E1005",
        ),
        (
            "def f :: &string -> Maybe<unit>\nfn f text = Parse.parse text",
            "E1005",
        ),
        ("def str :: i64\nfn str = 1", "E1001"),
        ("instance Display<i64> { fn display x = \"\" }", "E1016"),
        ("instance Parse<bool> { fn parse x = None }", "E1016"),
        (
            "let text = \"owned\"\nlet rendered = str text\ntext.length",
            "E1012",
        ),
    ] {
        rejects(source, code);
    }
    accepts(
        "let text = \"owned\"
         let rendered = Display.display (&text)
         let parsed: Maybe<i64> = Parse.parse (&text)
         text.length + rendered.length",
    );
    let ir = accepts("def transfer :: string -> string\nfn transfer text = str text");
    let transfer = ir
        .split(" @tz.fn.Main.transfer(")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(!transfer.contains("call %tz.string @tz.string.new"));
    let str_fn = ir
        .split("define internal %tz.string @tz.builtin.str.string(")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(str_fn.contains("ret %tz.string %x"), "{str_fn}");
    assert!(!str_fn.contains("call "), "{str_fn}");
    let ir = accepts("def copy :: &string -> string\nfn copy text = Display.display text");
    let display = ir
        .split("define internal %tz.string @tz.builtin.display.string(")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(
        display.contains("call %tz.string @tz.string.new"),
        "{display}"
    );
}

#[test]
fn missing_standard_maybe_is_diagnosed_only_when_parse_is_used() {
    analyze_modules_with_std(&[("Main", "str 42")], &[]).unwrap();
    let error =
        analyze_modules_with_std(&[("Main", "let text = \"42\"\nParse.parse (&text)")], &[])
            .unwrap_err();
    assert_eq!(error.code, "E1004");
    assert!(error.message.contains("Maybe"));
}

#[test]
fn numeric_and_boolean_console_output_uses_the_shared_buffered_path() {
    for source in ["0.1", "0.1f32", "42", "true"] {
        let module = analyze(source).unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert!(!ir.contains("@printf"));
        assert!(ir.contains("@tz.console.write"));
        match source {
            "true" => {}
            // The result of an integer expression is written by the integer formatter.
            "42" => {
                assert!(ir.contains("@tz.integer.format"));
                assert!(!ir.contains("@tsuzuri_soft_"), "{ir}");
            }
            _ => assert!(ir.contains("@tsuzuri_soft_format")),
        }
    }
}
