//! Std `Json`, the built-in classes `Encode`/`Decode`, and `deriving (Encode, Decode)` (D08).

use std::fmt::Write;
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) -> tsuzuri::check::CheckedModule {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
    module
}

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn ir(source: &str) -> String {
    llvm::emit(&accepts(source), llvm::Entry::Library).unwrap()
}

/// A function that encodes a borrowed `ty` and decodes the JSON value back.
fn round_trip(ty: &str) -> String {
    format!(
        "def round :: ref {ty} -> Result<{ty}, Json.Error>\nfn round value =\n    match Json.encode value with\n    | Ok json -> Json.decode (ref json)\n    | Error error -> Error error\n"
    )
}

#[test]
fn json_module_is_reserved_and_loaded() {
    let error = analyze_modules(&[
        ("Json.tz", "def answer :: i64\nfn answer = 1"),
        ("Main.tz", "()"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1011");
    accepts("let value = Json.Null\nlet items = Json.Items [Json.Bool true, Json.Text \"a\"]\n()");
    accepts("let value = std::Json.Object [(\"a\", std::Json.Null)]\n()");
    // The cases of `Json.Value` are visible unqualified, after the user's own names.
    accepts(
        "union Token = Text of string | Number of i64\nlet token = Text \"a\"\nmatch token with\n| Text _ -> 1\n| Number n -> n",
    );
    accepts("const Text: string = \"hello\"\nString.length (ref Text)");
}

#[test]
fn numeral_functions_type_check() {
    accepts(
        "def check :: utf8string -> i64\nfn check text =\n    match Json.numeral (ref text) with\n    | Some numeral ->\n        let whole: Result<i64, Json.Error> = Json.to_i64 (ref numeral)\n        let real: Result<f64, Json.Error> = Json.to_f64 (ref numeral)\n        if Result.is_ok (ref whole) && Result.is_ok (ref real) then 1 else 0\n    | None -> -1\n",
    );
    rejects("let numeral = Json.numeral \"12\"\n()", "E1003");
    rejects(
        "let value = Json.Number (Json.Numeral { text: \"1\" })\n()",
        "E1003",
    );
}

#[test]
fn parse_signature_and_ir_are_deterministic() {
    let used = ir(
        "def round :: utf8string -> utf8string\nfn round text =\n    match Json.parse (ref text) with\n    | Ok value -> Json.to_utf8string (ref value)\n    | Error error -> Utf8String.from_string (ref (Display.display (ref error)))\n",
    );
    assert!(used.contains("@tz.fn.Json.parse("), "{used}");
    assert!(used.contains("@tz.fn.Json.to_utf8string("));
    let unused = ir("def answer :: i64 -> i64\nfn answer x = x + 1\n");
    assert!(!unused.contains("Json."), "{unused}");
    rejects("let value = Json.parse \"[1]\"\n()", "E1003");
    rejects(
        "let value: Result<Json.Value, string> = Json.parse (ref u8\"1\")\n()",
        "E1003",
    );
}

#[test]
fn builtin_classes_have_json_signatures() {
    accepts(
        "def encode :: ref i64 -> Result<Json.Value, Json.Error>\nfn encode value = Encode.encode value\ndef decode :: ref Json.Value -> Result<i64, Json.Error>\nfn decode json = Decode.decode json\n",
    );
    rejects(
        "def encode :: ref i64 -> Json.Value\nfn encode value = Encode.encode value\n",
        "E1003",
    );
    // A custom std without `Json` type-checks programs that do not use the classes.
    tsuzuri::analyze_modules_with_std(&[("Main.tz", "let x = 1\nx")], &[]).unwrap();
    for (source, class) in [
        (
            "def encode :: ref i64 -> i64\nfn encode value = Encode.encode value\n",
            "Encode",
        ),
        ("record Point { x: i64 } deriving (Decode)\n()", "Decode"),
    ] {
        let error = tsuzuri::analyze_modules_with_std(&[("Main.tz", source)], &[]).unwrap_err();
        assert_eq!(error.code, "E1004", "{source}: {}", error.message);
        assert_eq!(
            error.message,
            format!("{class} needs the standard module Json")
        );
    }
    // `Encode` and `Decode` are reserved class names.
    rejects("record Encode { x: i64 }\n()", "E1001");
    rejects("union Decode = A | B\n()", "E1001");
}

#[test]
fn scalar_instances_type_check() {
    for ty in [
        "bool",
        "i8",
        "i16",
        "i32",
        "i64",
        "i128",
        "i8u",
        "i16u",
        "i32u",
        "i64u",
        "i128u",
        "f32",
        "f64",
        "string",
        "utf8string",
    ] {
        accepts(&round_trip(ty));
    }
}

#[test]
fn user_instances_cannot_overlap_std() {
    let message = rejects(
        "instance Encode<i64> { fn encode _value = Ok Json.Null }\n()",
        "E1016",
    );
    assert_eq!(message, "overlapping instance for Encode<i64>");
    rejects(
        "instance Decode<'a> => Decode<['a]> { fn decode _json = Ok [] }\n()",
        "E1016",
    );
    let meters = "record Meters { value: f64 }\ninstance Encode<Meters> { fn encode meters = Encode.encode (ref meters.value) }\ninstance Decode<Meters> { fn decode json = Result.map (\\value -> Meters { value: value }) (Decode.decode json) }\n";
    accepts(meters);
    accepts(&format!("{meters}{}", round_trip("[Maybe<Meters>]")));
    // The polymorphic `Json` functions may reach every instance, so a method that calls them is
    // part of a recursive group and needs `rec`.
    let polymorphic = "record Meters { value: f64 }\ninstance Decode<Meters> { fn decode json = Result.map (\\value -> Meters { value: value }) (Json.decode json) }\n";
    rejects(polymorphic, "E1019");
    accepts(&polymorphic.replace("fn decode", "fn rec decode"));
}

#[test]
fn container_instances_type_check() {
    for ty in [
        "Maybe<i64>",
        "[string]",
        "[|f64|]",
        "Vec<bool>",
        "(i64 * string)",
        "(i64 * string * bool)",
        "(i8 * i16 * i32 * i64)",
        "Json.Value",
        "Maybe<[(string * Vec<[|Maybe<i64>|]>)]>",
        "[[(Json.Value * utf8string)]]",
    ] {
        accepts(&round_trip(ty));
    }
    accepts(
        "def text :: ref [Maybe<f32>] -> Result<utf8string, Json.Error>\nfn text values = Json.serialize values\ndef back :: ref utf8string -> Result<[Maybe<f32>], Json.Error>\nfn back text = Json.deserialize text\n",
    );
}

#[test]
fn unsupported_types_report_e1005() {
    for ty in [
        "char",
        "utf8char",
        "unit",
        "[i64; 2]",
        "i64 -> i64",
        "(i64 * i64 * i64 * i64 * i64)",
        "Owned.Function<unit, i64>",
    ] {
        let message = rejects(
            &format!(
                "def encode :: ref ({ty}) -> Result<Json.Value, Json.Error>\nfn encode value = Json.encode value\n"
            ),
            "E1005",
        );
        assert!(
            message.starts_with("no instance for Encode<"),
            "{ty}: {message}"
        );
        rejects(
            &format!(
                "def decode :: ref Json.Value -> Result<({ty}), Json.Error>\nfn decode json = Json.decode json\n"
            ),
            "E1005",
        );
    }
}

#[test]
fn derives_records_with_constant_depth() {
    let fields = (0..128)
        .map(|index| format!("field{index}: i64"))
        .collect::<Vec<_>>()
        .join(", ");
    let module = accepts(&format!(
        "record Large {{ {fields} }} deriving (Encode, Decode)\n{}",
        round_trip("Large")
    ));
    assert!(!module.functions.is_empty());
    accepts(&format!(
        "record Empty {{}} deriving (Encode, Decode)\n{}",
        round_trip("Empty")
    ));
    let record = accepts(&format!(
        "record Point {{ x: i64, y: f64 }} deriving (Encode, Decode)\n{}",
        round_trip("Point")
    ));
    let text = llvm::emit(&record, llvm::Entry::Library).unwrap();
    assert!(text.contains("@tz.fn.Json.encode_field"), "{text}");
    assert!(text.contains("@tz.fn.Json.decode_field"));
}

#[test]
fn derives_generic_and_recursive_records() {
    accepts(&format!(
        "record Box<'a> {{ value: 'a }} deriving (Encode, Decode)\n{}{}",
        round_trip("Box<i64>"),
        round_trip("Box<Maybe<[string]>>").replace("round", "round_text")
    ));
    accepts(&format!(
        "record Node {{ value: i64, next: Maybe<Node> }} deriving (Encode, Decode)\n{}",
        round_trip("Node")
    ));
    accepts(&format!(
        "union Tree = Leaf of string | Branch of [Tree] | Pair of Tree * Tree deriving (Encode, Decode)\n{}",
        round_trip("Tree")
    ));
    // Other `Maybe` fields next to the recursive one (review of D08 with C10's src/recursive.rs fix).
    accepts(&format!(
        "record Person {{ name: string, email: Maybe<string>, manager: Maybe<Person> }} deriving (Encode, Decode)\n{}",
        round_trip("Person")
    ));
    accepts(&format!(
        "record Node {{ a: Maybe<i64>, next: Maybe<Node> }} deriving (Decode)\n{}",
        "def first :: ref Json.Value -> Result<Node, Json.Error>\nfn first value = Json.decode value\n"
    ));
    accepts(&format!(
        "union Expr = Num of i64 | Add of Expr * Expr | Call of string * Maybe<Expr> * Maybe<string> deriving (Encode, Decode)\n{}",
        round_trip("Expr")
    ));
}

#[test]
fn derives_unions_with_constant_depth() {
    let cases = (0..128)
        .map(|index| {
            if index % 2 == 0 {
                format!("Case{index}")
            } else {
                format!("Case{index} of i64 * string")
            }
        })
        .collect::<Vec<_>>()
        .join(" | ");
    accepts(&format!(
        "union Large = {cases} deriving (Encode, Decode)\n{}",
        round_trip("Large")
    ));
    accepts(&format!(
        "union Shape = Circle of f64 | Rect of f64 * f64 | Empty deriving (Encode, Decode)\n{}",
        round_trip("Shape")
    ));
    accepts(&format!(
        "union Single = Only of i64 deriving (Encode, Decode)\nunion Mark = Marked deriving (Encode, Decode)\n{}{}",
        round_trip("Single"),
        round_trip("Mark").replace("round", "round_mark")
    ));
}

#[test]
fn derive_components_without_instances_report_e1025() {
    for source in [
        "record R { f: i64 -> i64 } deriving (Encode)\n()",
        "record R { c: char } deriving (Decode)\n()",
        "union U = A of utf8char | B deriving (Encode)\n()",
        "union U = A of i64 | B of Owned.Function<unit, i64> deriving (Decode)\n()",
    ] {
        let message = rejects(source, "E1025");
        assert!(
            message.starts_with("no instance for "),
            "{source}: {message}"
        );
    }
    let message = rejects("record R { value: i64 } deriving (Copy)\n()", "E1025");
    assert_eq!(
        message,
        "only Eq, Ord, Display, Hash, Default, Encode, Decode and Arbitrary can be derived"
    );
    rejects(
        "record R { value: i64 } deriving (Encode, Encode)\n()",
        "E1001",
    );
    // A generic record's missing instance is reported where it is used.
    rejects(
        "record Box<'a> { value: 'a } deriving (Decode)\ndef decode :: ref Json.Value -> Result<Box<char>, Json.Error>\nfn decode json = Json.decode json\n",
        "E1005",
    );
}

/// std holds many `Encode` and `Decode` instances. Heads with different outermost constructors
/// cannot overlap, so only pairs with the same constructor count toward the 1024 unified pairs.
#[test]
fn overlap_budget_counts_only_unifiable_heads() {
    let mut records = String::new();
    for index in 0..100 {
        writeln!(
            records,
            "record R{index} {{ value: i64 }} deriving (Eq, Hash, Encode, Decode)"
        )
        .unwrap();
    }
    accepts(&format!("{records}()"));
    let classes = "class Show<'a> { def show :: ref 'a -> i64 }";
    let mut boxes = String::from("record Box<'a> { value: 'a }\n");
    for index in 0..47 {
        writeln!(
            boxes,
            "record S{index} {{ value: i64 }}\ninstance Shows.Show<Box<S{index}>> {{ fn show _value = {index} }}"
        )
        .unwrap();
    }
    let error = analyze_modules(&[("Main.tz", &boxes), ("Shows.tt", classes)]).unwrap_err();
    assert_eq!(error.code, "E1017", "{}", error.message);
    assert_eq!(
        error.message,
        "instance overlap checking exceeds 1024 pairs"
    );
    // A variable head may unify with every other head of its class.
    let mut open = String::from("instance Shows.Show<'a> { fn show _value = 0 }\n");
    for index in 0..3 {
        writeln!(
            open,
            "record S{index} {{ value: i64 }}\ninstance Shows.Show<S{index}> {{ fn show _value = {index} }}"
        )
        .unwrap();
    }
    let error = analyze_modules(&[("Main.tz", &open), ("Shows.tt", classes)]).unwrap_err();
    assert_eq!(error.code, "E1016", "{}", error.message);
    let mut plain = String::new();
    for index in 0..200 {
        writeln!(
            plain,
            "record S{index} {{ value: i64 }}\ninstance Shows.Show<S{index}> {{ fn show _value = {index} }}"
        )
        .unwrap();
    }
    analyze_modules(&[("Main.tz", &plain), ("Shows.tt", classes)]).unwrap();
}

#[test]
fn phase_two_instances_type_check() {
    for ty in [
        "f16",
        "f128",
        "d32",
        "d64",
        "d128",
        "Map<string, i64>",
        "Map<i64, [string]>",
        "Map<(i64 * string), Maybe<f64>>",
        "Set<string>",
        "HashMap<string, Vec<i64>>",
        "HashMap<utf8string, Set<i8>>",
        "HashSet<i64>",
        "Maybe<HashSet<string>>",
    ] {
        accepts(&round_trip(ty));
    }
    accepts(
        "union Color = Red | Green deriving (Encode, Decode, Eq, Ord, Hash)\nrecord Palette { by_name: Map<Color, f16>, used: HashSet<Color> } deriving (Encode, Decode)\ndef text :: ref Palette -> Result<utf8string, Json.Error>\nfn text palette = Json.serialize_pretty 2 palette\n",
    );
    // Decoding a map or set needs the key operations of its container.
    let message = rejects(&round_trip("Map<Json.Value, i64>"), "E1005");
    assert!(message.contains("Ord<Json.Value>"), "{message}");
    let message = rejects(&round_trip("HashSet<Json.Value>"), "E1005");
    assert!(message.contains("Hash<Json.Value>"), "{message}");
    accepts(
        "def pretty :: ref Json.Value -> utf8string\nfn pretty value = Json.to_utf8string_pretty 4 value\n",
    );
}

#[test]
fn json_attributes_parse_format_and_check() {
    let source = "record User { @json \"user_id\" id: i64, name: string } deriving (Encode, Decode)\nunion Event = | @json \"created\" Created of User | Reset deriving (Encode, Decode)\n";
    let program = tsuzuri::parser::parse(source).unwrap();
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    assert_eq!(
        program.records[0].fields[0].json.as_ref().unwrap().units,
        units("user_id")
    );
    assert!(program.records[0].fields[1].json.is_none());
    assert_eq!(
        program.unions[0].cases[0].json.as_ref().unwrap().units,
        units("created")
    );
    accepts(&format!("{source}{}", round_trip("[Event]")));
    let formatted = tsuzuri::formatter::format_source(
        "Main.tz",
        "record User {  @json    \"user_id\"   id: i64,@json\"n\" name: string } deriving (Encode)\n",
        tsuzuri::syntax::SourceKind::Code,
    )
    .unwrap();
    assert_eq!(
        formatted.formatted,
        "record User { @json \"user_id\" id: i64, @json \"n\" name: string } deriving (Encode)\n"
    );
    let rendered = tsuzuri::docgen::render_module("Main", &program);
    assert!(rendered.contains("@json \"user_id\" id: i64"), "{rendered}");
    assert!(
        rendered.contains("| @json \"created\" Created of User"),
        "{rendered}"
    );
    for (source, code, message) in [
        (
            "record R { @json \"x\" x: i64 }\n()",
            "E1025",
            "'@json' names a field only for deriving (Encode, Decode); derive one of them or remove the attribute",
        ),
        (
            "record R { @json \"y\" x: i64, y: i64 } deriving (Encode)\n()",
            "E1025",
            "the JSON name \"y\" of field 'y' repeats another; give each field a distinct '@json' name",
        ),
        (
            "union U = @json \"B\" A | B deriving (Decode)\n()",
            "E1025",
            "the JSON name \"B\" of case 'B' repeats another; give each case a distinct '@json' name",
        ),
        (
            "record R { @foo \"x\" x: i64 } deriving (Encode)\n()",
            "E0002",
            "only '@json \"name\"' can come before a record field",
        ),
        (
            "record R { @json u8\"x\" x: i64 } deriving (Encode)\n()",
            "E0002",
            "expected the JSON name as a string literal after '@json', as in '@json \"name\"'",
        ),
        (
            "union U = A | @json \"a\" @json \"b\" B deriving (Encode)\n()",
            "E0002",
            "a union case takes one '@json' attribute",
        ),
    ] {
        assert_eq!(rejects(source, code), message, "{source}");
    }
}

#[test]
fn streaming_reader_and_writer_type_check() {
    accepts(
        "def count :: utf8string -> i64\nfn count text =\n    let mut total = 0\n    let mut state = Json.reader (ref text)\n    let mut going = true\n    while going do\n        match state with\n        | Ok reader ->\n            match Json.next (ref text) reader with\n            | Ok (event, after) ->\n                match event with\n                | Json.KeyToken token -> if Json.token_matches (ref \"id\") (ref text) (ref token) then total = total + 1\n                | Json.EndOfInput -> going = false\n                | _ -> ()\n                state = Ok after\n            | Error error ->\n                going = false\n                state = Error error\n        | Error error ->\n            going = false\n            state = Error error\n    total\n",
    );
    accepts(
        "def write :: unit -> Result<utf8string, Json.Error>\nfn write _unit = Result {\n    let! w0 = Json.open_array (Json.writer ())\n    let! w1 = Json.write_text (ref \"a\") w0\n    let! w2 = Json.close_array w1\n    return! Json.finish w2\n}\n",
    );
    for source in [
        "let reader = Json.Reader { position: 0, containers: Vec.empty(), keys: Vec.empty(), marks: Vec.empty(), state: 0 }\n0",
        "let writer = Json.writer ()\nwriter.state",
        "let text = u8\"1\"\nlet reader = Result.get (Json.reader (ref text))\nreader.position",
    ] {
        rejects(source, "E1022");
    }
}

#[test]
fn byte_reader_type_checks_and_stays_opaque() {
    accepts(
        "def count :: ref [ubyte] -> i64\nfn count input =\n    let mut total = 0\n    match Json.slice_reader input with\n    | Ok start ->\n        let mut reader = start\n        let mut text = Vec.with_capacity 16\n        let mut going = true\n        while going do\n            match Json.next_token input (ref mut reader) with\n            | Ok (Json.KeyToken key) -> if Json.token_equals (ref u8\"id\") input (ref key) then total = total + 1 else ignore (Json.skip_value input (ref mut reader))\n            | Ok (Json.TextToken token) -> ignore (Json.unescape_into input (ref token) (ref mut text))\n            | Ok Json.EndOfInput -> going = false\n            | Ok _ -> ()\n            | Error _ -> going = false\n        total + Vec.length (ref text)\n    | Error _ -> -1\n",
    );
    for source in [
        "let reader = Json.SliceReader { position: 0, depth: 0, objects: 0i64u, deeper: 0i64u, state: 0 }\n0",
        "let bytes: [ubyte] = [49]\nlet reader = Result.get (Json.slice_reader (ref bytes))\nreader.position",
    ] {
        rejects(source, "E1022");
    }
}

/// `text` as a Tsuzuri `u8"..."` literal: `"` and `\` escaped, control characters as `\u{...}`.
fn literal(text: &str) -> String {
    let mut out = String::from("u8\"");
    for character in text.chars() {
        match character {
            '"' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            c if (c as u32) < 0x20 => write!(out, "\\u{{{:x}}}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Runs the tests of `source` on native and WASM at -O0 and -O3 and checks that all `count` of them pass.
fn runs_everywhere(source: &str, count: usize) {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), count);
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }
}

const SYNTAX: i64 = 1;
const UNEXPECTED_END: i64 = 2;
const INVALID_ESCAPE: i64 = 3;
const CONTROL_CHARACTER: i64 = 4;
const DUPLICATE_KEY: i64 = 5;
const TOO_DEEP: i64 = 6;
const LONE_SURROGATE: i64 = 13;
const INVALID_UTF8: i64 = 14;

/// The status that `first_error` gives: the error kind times 2^40 plus its offset.
fn status(kind: i64, offset: usize) -> i64 {
    kind * (1 << 40) + offset as i64
}

/// The helpers of the byte reader tests: the number of a kind, the first error of an input, and the fields of a request.
const BYTE_READER_HELPERS: &str = r#"
def kind_number :: ref Json.ErrorKind -> i64
fn kind_number kind =
    match kind with
    | Json.Syntax -> 1
    | Json.UnexpectedEnd -> 2
    | Json.InvalidEscape -> 3
    | Json.ControlCharacter -> 4
    | Json.DuplicateKey _ -> 5
    | Json.TooDeep -> 6
    | Json.LoneSurrogate -> 13
    | Json.InvalidUtf8 -> 14
    | _ -> 99

def code :: ref Json.Error -> i64
fn code error = kind_number (ref error.kind) * 1099511627776 + error.offset

/// The status of the first error of the byte reader over `input`, or -1 once it reads the whole input; an error
/// leaves the reader where it was, so a second call gives the same error (-3 otherwise).
def first_error :: ref [ubyte] -> i64
fn first_error input =
    match Json.slice_reader input with
    | Error error -> code (ref error)
    | Ok start ->
        let mut reader = start
        let mut result = -2
        while result == -2 do
            match Json.next_token input (ref mut reader) with
            | Error error ->
                result = match Json.next_token input (ref mut reader) with
                    | Error same -> if same == error then code (ref error) else -3
                    | Ok _ -> -3
            | Ok Json.EndOfInput ->
                result = match Json.next_token input (ref mut reader) with
                    | Ok Json.EndOfInput -> -1
                    | _ -> -4
            | Ok _ -> ()
        result

/// The number that the digits of `token` spell.
def digits :: ref [ubyte] -> ref Json.Lexeme -> i64
fn digits input token =
    let mut value = 0
    let mut index = token.start
    while index < token.finish do
        value = value * 10 + ((input[index] as i64) - 48)
        index = index + 1
    value

/// `delay` plus `min_price` plus 1000 times the length of `search`, read with the byte reader; other members are
/// skipped. A negative number when the input is not what it expects.
def fields :: ref [ubyte] -> i64
fn fields input =
    match Json.slice_reader input with
    | Error _ -> -1
    | Ok start ->
        let mut reader = start
        let mut total = 0
        let mut going = true
        while going do
            match Json.next_token input (ref mut reader) with
            | Error _ ->
                total = -1
                going = false
            | Ok (Json.KeyToken key) ->
                if Json.token_equals u8"delay" input key || Json.token_equals u8"min_price" input key then
                    match Json.next_token input (ref mut reader) with
                    | Ok (Json.NumberToken number) -> total = total + digits input (ref number)
                    | _ -> total = -1000000
                elif Json.token_equals u8"search" input key then
                    match Json.next_token input (ref mut reader) with
                    | Ok (Json.TextToken text) -> total = total + 1000 * (text.finish - text.start)
                    | _ -> total = -1000000
                else
                    match Json.skip_value input (ref mut reader) with
                    | Ok _ -> ()
                    | Error _ -> total = -2000000
            | Ok Json.EndOfInput -> going = false
            | Ok _ -> ()
        total

/// The first token of each `skip_value` and the token after them, as numbers: 1 `{`, 2 `}`, 3 `[`, 4 `]`, 5 a key,
/// 6 a text, 7 a number, 8 a literal, 9 the end, 0 an error.
def kind_of :: ref Result<Json.Event, Json.Error> -> i64
fn kind_of result =
    match result with
    | Ok Json.ObjectStart -> 1
    | Ok Json.ObjectEnd -> 2
    | Ok Json.ArrayStart -> 3
    | Ok Json.ArrayEnd -> 4
    | Ok (Json.KeyToken _) -> 5
    | Ok (Json.TextToken _) -> 6
    | Ok (Json.NumberToken _) -> 7
    | Ok Json.EndOfInput -> 9
    | Ok _ -> 8
    | Error _ -> 0
"#;

#[test]
fn byte_reader_allocates_nothing_and_checks_as_parse_does() {
    let mut source = String::from(BYTE_READER_HELPERS);
    source.push_str(r#"
test "the byte reader reads the fields of a request without allocating" =
    let text = u8"{\"delay\":0,\"search\":\"hat\",\"min_price\":10}"
    let input = Utf8String.as_bytes (ref text)
    let start = Alloc.snapshot ()
    let total = fields input
    let used = Alloc.since start
    Test.is_true (total == 3010 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0)

test "skipping unknown members and comparing escaped keys allocate nothing" =
    let text = u8"{\"extra\":[1,{\"x\":null,\"y\":[true,false,\"\\u00e9\"]}],\"de\\u006cay\":7,\"more\":{\"deep\":[[[]]]},\"search\":\"\",\"min_price\":12}"
    let input = Utf8String.as_bytes (ref text)
    let start = Alloc.snapshot ()
    let total = fields input
    let used = Alloc.since start
    Test.is_true (total == 19 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0)

test "unescape_into resolves every escape into a buffer with room without allocating" =
    let text = u8"[\"caf\\u00e9 \\ud83d\\ude00 \\\"q\\\" \\/\\b\\f\\n\\r\\t\\\\\", \"plain\"]"
    let input = Utf8String.as_bytes (ref text)
    let mut reader = Result.get (Json.slice_reader input)
    let mut buffer = Vec.with_capacity 64
    ignore (Json.next_token input (ref mut reader))
    let first = Json.next_token input (ref mut reader)
    let second = Json.next_token input (ref mut reader)
    let start = Alloc.snapshot ()
    let a = match first with
        | Ok (Json.TextToken token) -> Result.is_ok (ref (Json.unescape_into input (ref token) (ref mut buffer)))
        | _ -> false
    let b = match second with
        | Ok (Json.TextToken token) -> Result.is_ok (ref (Json.unescape_into input (ref token) (ref mut buffer)))
        | _ -> false
    let used = Alloc.since start
    let expected = u8"café 😀 \"q\" /\u{8}\u{c}\n\r\t\\plain"
    Test.is_true (a && b && used.allocs == 0 && used.reallocs == 0 && Vec.to_array buffer == Utf8String.to_bytes expected)

test "a lone surrogate cannot become UTF-8 and leaves the buffer as it was" =
    let text = u8"[\"ab\\ud800x\", \"\\udc00\", \"\\ud800\\u0041\"]"
    let input = Utf8String.as_bytes (ref text)
    let mut reader = Result.get (Json.slice_reader input)
    let mut buffer = Vec.empty()
    ignore (Json.next_token input (ref mut reader))
    let mut offsets = Vec.empty()
    while Vec.length (ref offsets) < 3 do
        match Json.next_token input (ref mut reader) with
        | Ok (Json.TextToken token) ->
            match Json.unescape_into input (ref token) (ref mut buffer) with
            | Error error -> offsets = Vec.push_owned (code (ref error)) offsets
            | Ok _ -> offsets = Vec.push_owned 0 offsets
        | _ -> offsets = Vec.push_owned (-1) offsets
    Test.is_true (Vec.to_array offsets == [LONE_4, LONE_15, LONE_25] && Vec.length (ref buffer) == 0)

test "token_equals and unescape_into refuse a token that is not a string of the input" =
    let text = u8"[12, \"a\\u0062\"]"
    let input = Utf8String.as_bytes (ref text)
    let number = Json.Lexeme { start: 1, finish: 3, escaped: false }
    let forged = Json.Lexeme { start: 6, finish: 12, escaped: true }
    let beyond = Json.Lexeme { start: 6, finish: 99, escaped: true }
    let reversed = Json.Lexeme { start: 9223372036854775807, finish: -9223372036854775808, escaped: false }
    let mut buffer = Vec.empty()
    let refused = match Json.unescape_into input (ref number) (ref mut buffer) with
        | Error error -> code (ref error) == SYNTAX_1
        | Ok _ -> false
    Test.is_true (refused && !(Json.token_equals u8"b" input (ref forged)) && !(Json.token_equals u8"ab" input (ref beyond)) && Result.is_error (ref (Json.unescape_into input (ref beyond) (ref mut buffer))) && !(Json.token_equals u8"a" input (ref reversed)) && Result.is_error (ref (Json.unescape_into input (ref reversed) (ref mut buffer))) && Vec.length (ref buffer) == 0)

test "token_equals holds only for a string token of the input that spells the text" =
    let text = u8"[12, \"a\\u0062\", \"plain\"]"
    let input = Utf8String.as_bytes (ref text)
    let number = Json.Lexeme { start: 1, finish: 3, escaped: false }
    let escaped = Json.Lexeme { start: 6, finish: 13, escaped: true }
    let unflagged = Json.Lexeme { start: 6, finish: 13, escaped: false }
    let plain = Json.Lexeme { start: 17, finish: 22, escaped: false }
    let flagged = Json.Lexeme { start: 17, finish: 22, escaped: true }
    let short_end = Json.Lexeme { start: 17, finish: 21, escaped: false }
    let short_start = Json.Lexeme { start: 18, finish: 22, escaped: false }
    let refused = !(Json.token_equals u8"12" input (ref number)) && !(Json.token_equals u8"plai" input (ref short_end)) && !(Json.token_equals u8"lain" input (ref short_start)) && !(Json.token_equals u8"a\\u0062" input (ref unflagged))
    let accepted = Json.token_equals u8"ab" input (ref escaped) && Json.token_equals u8"ab" input (ref unflagged) && Json.token_equals u8"plain" input (ref plain) && Json.token_equals u8"plain" input (ref flagged)
    Test.is_true (refused && accepted)

test "skip_value skips one value or reads the one token that comes instead" =
    let text = u8"{\"a\":[1,2,{\"b\":null}],\"c\":{},\"d\":[]}"
    let input = Utf8String.as_bytes (ref text)
    let mut reader = Result.get (Json.slice_reader input)
    let whole = Json.skip_value input (ref mut reader)
    let after = Json.next_token input (ref mut reader)
    let mut inside = Result.get (Json.slice_reader input)
    let opened = Json.next_token input (ref mut inside)
    let key = Json.skip_value input (ref mut inside)
    let array = Json.skip_value input (ref mut inside)
    let next_key = Json.next_token input (ref mut inside)
    let object = Json.skip_value input (ref mut inside)
    let last_key = Json.next_token input (ref mut inside)
    let empty = Json.next_token input (ref mut inside)
    let closing = Json.skip_value input (ref mut inside)
    let outer = Json.skip_value input (ref mut inside)
    let finished = Json.skip_value input (ref mut inside)
    let kinds = [kind_of (ref whole), kind_of (ref after), kind_of (ref opened), kind_of (ref key), kind_of (ref array), kind_of (ref next_key), kind_of (ref object), kind_of (ref last_key), kind_of (ref empty), kind_of (ref closing), kind_of (ref outer), kind_of (ref finished)]
    Test.is_true (kinds == [1, 9, 1, 5, 3, 5, 1, 5, 3, 4, 2, 9])

test "a failed skip_value leaves the reader where it was" =
    let text = u8"{\"a\":[1,}"
    let input = Utf8String.as_bytes (ref text)
    let mut reader = Result.get (Json.slice_reader input)
    ignore (Json.next_token input (ref mut reader))
    ignore (Json.next_token input (ref mut reader))
    let failed = Json.skip_value input (ref mut reader)
    let again = Json.next_token input (ref mut reader)
    let code_of = match failed with
        | Error error -> code (ref error)
        | Ok _ -> 0
    Test.is_true (code_of == SYNTAX_8 && kind_of (ref again) == 3)
"#);
    let source = source
        .replace("LONE_4", &status(LONE_SURROGATE, 4).to_string())
        .replace("LONE_15", &status(LONE_SURROGATE, 15).to_string())
        .replace("LONE_25", &status(LONE_SURROGATE, 25).to_string())
        .replace("SYNTAX_1", &status(SYNTAX, 1).to_string())
        .replace("SYNTAX_8", &status(SYNTAX, 8).to_string());
    let mut source = source;
    // Inputs as bytes, with the status of the first error that RFC 8259, RFC 3629 and the offsets of `parse` give.
    let deep = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    // Arrays at even levels and objects at odd ones, so that both words of the bit stack hold both kinds.
    let mixed = |levels: usize, wrong: Option<usize>| {
        let mut text = String::new();
        for level in 0..levels {
            text.push_str(if level % 2 == 0 { "[" } else { "{\"k\":" });
        }
        text.push('1');
        for level in (0..levels).rev() {
            let object = level % 2 == 1;
            let close = if Some(level) == wrong {
                !object
            } else {
                object
            };
            text.push(if close { '}' } else { ']' });
        }
        text
    };
    let wrong_at = |levels: usize, wrong: usize| {
        let text = mixed(levels, Some(wrong));
        let opened = (0..levels)
            .map(|level| if level % 2 == 0 { 1 } else { 5 })
            .sum::<usize>();
        (text, opened + 1 + (levels - 1 - wrong))
    };
    let (wrong64, at64) = wrong_at(128, 64);
    let (wrong65, at65) = wrong_at(128, 65);
    let quoted = |inner: &[u8]| [&b"\""[..], inner, &b"\""[..]].concat();
    let cases: Vec<(Vec<u8>, i64)> = vec![
        (
            b"{\"delay\":0,\"search\":\"hat\",\"min_price\":10}".to_vec(),
            -1,
        ),
        (b"  { \"a\" : [ 1 , true , null ] }  ".to_vec(), -1),
        (quoted(b"h\xC3\xA9"), -1),
        (quoted(b"\xC0\x80"), status(INVALID_UTF8, 1)),
        (quoted(b"\xC1\xBF"), status(INVALID_UTF8, 1)),
        (quoted(b"\x80"), status(INVALID_UTF8, 1)),
        (quoted(b"\xF5\x80\x80\x80"), status(INVALID_UTF8, 1)),
        (quoted(b"\xFF"), status(INVALID_UTF8, 1)),
        (quoted(b"\xC3\x41"), status(INVALID_UTF8, 2)),
        (quoted(b"\xE0\x80\x80"), status(INVALID_UTF8, 2)),
        (quoted(b"\xE0\xA0\x80"), -1),
        (quoted(b"\xED\xA0\x80"), status(INVALID_UTF8, 2)),
        (quoted(b"\xED\x9F\xBF"), -1),
        (quoted(b"\xEE\x80\x80"), -1),
        (quoted(b"\xF0\x8F\xBF\xBF"), status(INVALID_UTF8, 2)),
        (quoted(b"\xF0\x90\x80\x80"), -1),
        (quoted(b"\xF4\x8F\xBF\xBF"), -1),
        (quoted(b"\xF4\x90\x80\x80"), status(INVALID_UTF8, 2)),
        (quoted(b"\xE2\x82"), status(INVALID_UTF8, 3)),
        (b"\"\xE2\x82".to_vec(), status(UNEXPECTED_END, 3)),
        (b"\"\xF0\x9F\x98".to_vec(), status(UNEXPECTED_END, 4)),
        (b"{\"\xFF\":1}".to_vec(), status(INVALID_UTF8, 2)),
        (quoted(b"\xFF\x01"), status(INVALID_UTF8, 1)),
        (quoted(b"\x01\xFF"), status(CONTROL_CHARACTER, 1)),
        (b"[\xC3\xA9]".to_vec(), status(SYNTAX, 1)),
        (b"\xEF\xBB\xBF1".to_vec(), status(SYNTAX, 0)),
        (quoted(b"\x00"), status(CONTROL_CHARACTER, 1)),
        (quoted(b"\x1F"), status(CONTROL_CHARACTER, 1)),
        (quoted(b"a\tb"), status(CONTROL_CHARACTER, 2)),
        (quoted(b"a\x7F"), -1),
        (quoted(b"\\x"), status(INVALID_ESCAPE, 2)),
        (quoted(b"\\u12G4"), status(INVALID_ESCAPE, 5)),
        (b"\"\\u".to_vec(), status(UNEXPECTED_END, 3)),
        (quoted(b"\\ud800"), -1),
        (b"01".to_vec(), status(SYNTAX, 1)),
        (b"-01".to_vec(), status(SYNTAX, 2)),
        (b"-".to_vec(), status(UNEXPECTED_END, 1)),
        (b"1.".to_vec(), status(UNEXPECTED_END, 2)),
        (b"1.e5".to_vec(), status(SYNTAX, 2)),
        (b"1e+".to_vec(), status(UNEXPECTED_END, 3)),
        (b"[-0, 1E5, 0.5e-3, -12.25E+2]".to_vec(), -1),
        (b"[1,2,]".to_vec(), status(SYNTAX, 5)),
        (b"{\"a\":1,}".to_vec(), status(SYNTAX, 7)),
        (b"{\"a\" 1}".to_vec(), status(SYNTAX, 5)),
        (b"{\"a\"".to_vec(), status(UNEXPECTED_END, 4)),
        (b"tru".to_vec(), status(UNEXPECTED_END, 3)),
        (b"trUe".to_vec(), status(SYNTAX, 2)),
        (b"[1] x".to_vec(), status(SYNTAX, 4)),
        (b"".to_vec(), status(UNEXPECTED_END, 0)),
        (b"{\"a\":1,\"a\":2}".to_vec(), -1),
        (deep(128).into_bytes(), -1),
        (deep(129).into_bytes(), status(TOO_DEEP, 128)),
        (
            format!("{}1{}", "{\"a\":".repeat(129), "}".repeat(129)).into_bytes(),
            status(TOO_DEEP, 640),
        ),
        (mixed(128, None).into_bytes(), -1),
        (wrong64.into_bytes(), status(SYNTAX, at64)),
        (wrong65.into_bytes(), status(SYNTAX, at65)),
    ];
    for (index, (bytes, expected)) in cases.iter().enumerate() {
        let items: Vec<String> = bytes.iter().map(u8::to_string).collect();
        write!(
            source,
            "\ntest \"byte reader case {index}\" =\n    let input: [ubyte] = [{}]\n    Test.is_true (first_error (ref input) == {expected})\n",
            items.join(", ")
        )
        .unwrap();
    }
    runs_everywhere(&source, 8 + cases.len());
}

#[test]
fn duplicate_keys_of_large_objects_report_the_first_offset() {
    let members = |count: usize| {
        (0..count)
            .map(|index| format!("\"k{index}\":{index}"))
            .collect::<Vec<_>>()
    };
    let mut source = String::from(BYTE_READER_HELPERS);
    source.push_str("\ndef parse_status :: ref utf8string -> i64\nfn parse_status text =\n    match Json.parse text with\n    | Ok (Json.Object members) -> members.length\n    | Ok _ -> -5\n    | Error error -> code (ref error)\n");
    let mut cases: Vec<(String, i64)> = Vec::new();
    let wide = format!("{{{}}}", members(1000).join(","));
    cases.push((wide.clone(), 1000));
    let trailing = format!("{{{},\"k500\":1}}", members(1000).join(","));
    cases.push((
        trailing.clone(),
        status(DUPLICATE_KEY, trailing.rfind("\"k500\"").unwrap()),
    ));
    // In key order `k2` comes before `k5`, but `k5` repeats first in the document.
    // 16 and 17 members are the last that compare each key and the first that sort them.
    for count in [10, 14, 15, 40] {
        let mut keys = members(count);
        keys.push("\"k5\":0".to_owned());
        keys.push("\"k2\":0".to_owned());
        let text = format!("{{{}}}", keys.join(","));
        let offset = text.rfind("\"k5\"").unwrap();
        cases.push((text, status(DUPLICATE_KEY, offset)));
    }
    // A repeated key before a syntax error wins; a syntax error before the repeated key wins.
    let late = format!("{{{},\"k7\":1,\"z\":[1,]}}", members(30).join(","));
    let late_offset = late.rfind("\"k7\"").unwrap();
    cases.push((late, status(DUPLICATE_KEY, late_offset)));
    let early = format!("{{{},\"z\":[1,],\"k7\":1}}", members(30).join(","));
    let early_offset = early.find("[1,]").unwrap() + 3;
    cases.push((early, status(SYNTAX, early_offset)));
    // The value of the repeated key fails after the key: the key comes first.
    let failing = format!("{{{},\"k3\":[1,]}}", members(20).join(","));
    let failing_offset = failing.rfind("\"k3\"").unwrap();
    cases.push((failing, status(DUPLICATE_KEY, failing_offset)));
    let nested = format!(
        "{{\"outer\":{{{},\"k9\":0}},\"outer\":1}}",
        members(20).join(",")
    );
    let nested_offset = nested.rfind("\"k9\"").unwrap();
    cases.push((nested, status(DUPLICATE_KEY, nested_offset)));
    cases.push((
        "{\"a\":1,\"b\":2,\"\\u0061\":3}".to_owned(),
        status(DUPLICATE_KEY, 13),
    ));
    cases.push(("{\"a\":1}".to_owned(), 1));
    cases.push(("{}".to_owned(), 0));
    for (index, (text, expected)) in cases.iter().enumerate() {
        write!(
            source,
            "\ntest \"duplicate key case {index}\" =\n    let text = {}\n    Test.is_true (parse_status (ref text) == {expected})\n",
            literal(text)
        )
        .unwrap();
    }
    write!(
        source,
        "\ntest \"the message names the first repeated key\" =\n    let text = {}\n    match Json.parse (ref text) with\n    | Error error -> Test.is_true (error.kind == Json.DuplicateKey \"k500\")\n    | Ok _ -> Test.is_true false\n",
        literal(&trailing)
    )
    .unwrap();
    runs_everywhere(&source, cases.len() + 1);
}

#[test]
fn cbor_module_is_reserved_and_typed() {
    let error = analyze_modules(&[
        ("Cbor.tz", "def answer :: i64\nfn answer = 1"),
        ("Main.tz", "()"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1011");
    accepts(
        "record Point { x: i64, y: f64 } deriving (Encode, Decode)\ndef bytes :: ref Point -> Result<[ubyte], Json.Error>\nfn bytes point = Cbor.serialize point\ndef back :: ref [ubyte] -> Result<Point, Json.Error>\nfn back bytes = Cbor.deserialize bytes\ndef raw :: ref [ubyte] -> Result<Json.Value, Json.Error>\nfn raw bytes = Cbor.decode bytes\ndef value :: ref Json.Value -> Result<[ubyte], Json.Error>\nfn value json = Cbor.encode json\n",
    );
    rejects("let bytes = Cbor.serialize (ref 'a')\n()", "E1005");
    let unused = ir("def answer :: i64 -> i64\nfn answer x = x + 1\n");
    assert!(!unused.contains("Cbor."), "{unused}");
}
