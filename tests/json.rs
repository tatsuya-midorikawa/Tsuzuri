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
    accepts("const Text: string = \"hello\"\nString.len (ref Text)");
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
        "def round :: utf8string -> utf8string\nfn round text =\n    match Json.parse (ref text) with\n    | Ok value -> Json.to_utf8 (ref value)\n    | Error error -> Utf8String.of_str (ref (Display.display (ref error)))\n",
    );
    assert!(used.contains("@tz.fn.Json.parse("), "{used}");
    assert!(used.contains("@tz.fn.Json.to_utf8("));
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

    // GB47: Iterator instances index `self_ty` by `overlap_head` instead of counting every pair.
    let mut iters = String::new();
    for index in 0..300 {
        writeln!(
            iters,
            "record C{index} {{ n: i64 }}\ninstance Iterator<C{index}, i64> {{ fn next _c = None }}"
        )
        .unwrap();
    }
    iters.push_str("def main :: unit -> i32 = \\() ->\n    for _x in (C0 { n: 3 }) do ()\n    0\n");
    accepts(&iters);
    let mut iter_std = String::new();
    for index in 0..17 {
        writeln!(
            iter_std,
            "record C{index} {{ n: i64 }}\ninstance Iterator<C{index}, i64> {{ fn next _c = None }}"
        )
        .unwrap();
    }
    iter_std.push_str(
        "def main :: unit -> i32 = \\() ->\n    let m: Map<i64, i64> = Map.empty()\n    let s: Set<i64> = Set.empty()\n    do! IO.puts (Map.len (ref m) + Set.len (ref s) + (Iter.range 0 4 |> Iter.fold (\\a x -> a + x) 0))\n    for _x in (C0 { n: 3 }) do ()\n    0\n",
    );
    accepts(&iter_std);

    // GB47: `dyn`, `Rc`, `Arc`, function, fixed array, `ref`, and partial constructor heads do
    // not collide with disjoint record heads or with each other.
    let mut dyns = String::new();
    for index in 0..1000 {
        writeln!(dyns, "record P{index} {{ v: i64 }} deriving (Display)").unwrap();
    }
    for (k, ty) in [
        "Display",
        "(Display, Send)",
        "(Display, Copy)",
        "(Display, Copy, Send)",
    ]
    .iter()
    .enumerate()
    {
        writeln!(
            dyns,
            "def show{k} :: ref (dyn {ty}) -> string = \\x -> Display.display x"
        )
        .unwrap();
    }
    dyns.push_str(
        "def main :: unit -> i32 = \\() ->\n    let p: dyn Display = Dyn.of (P0 { v: 22 })\n    do! IO.puts (show0 (ref p))\n    0\n",
    );
    accepts(&dyns);

    let tags = "class Tag<'a> { def tag :: ref 'a -> i64 }\n";
    for wrapped in [
        "Rc<T>",
        "Arc<T>",
        "(T -> i64)",
        "[T; 3]",
        "ref T",
        "Maybe<T>",
    ] {
        let mut src = String::new();
        for index in 0..27 {
            let w = wrapped.replace('T', &format!("R{index}"));
            writeln!(
                src,
                "record R{index} {{ v: i64 }}\ninstance Tags.Tag<R{index}> {{ fn tag _x = {index} }}\ninstance Tags.Tag<{w}> {{ fn tag _x = {index} }}"
            )
            .unwrap();
        }
        src.push_str(
            "def main :: unit -> i32 = \\() ->\n    do! IO.puts (Tags.Tag.tag (ref (R1 { v: 1 })))\n    0\n",
        );
        analyze_modules(&[("Main.tz", &src), ("Tags.tt", tags)]).unwrap();
    }

    let kind_sig = "class Kind<'f: * -> *> { def tag :: ref 'f<i64> -> i64 }\n";
    let mut kinds = String::new();
    for index in 0..200 {
        writeln!(
            kinds,
            "record H{index}<'a> {{ v: 'a }}\ninstance Tags.Kind<H{index}> {{ fn tag _x = {index} }}"
        )
        .unwrap();
    }
    kinds.push_str(
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts (Tags.Kind.tag (ref (H1 { v: 1i64 })))\n    0\n",
    );
    analyze_modules(&[("Main.tz", &kinds), ("Tags.tt", kind_sig)]).unwrap();

    // GB47: overlapping instances with the newly keyed heads still report E1016.
    let rc_overlap = "instance Tags.Tag<Rc<'a>> { fn tag _x = 0 }\ninstance Tags.Tag<Rc<i64>> { fn tag _x = 1 }\n";
    let error = analyze_modules(&[("Main.tz", rc_overlap), ("Tags.tt", tags)]).unwrap_err();
    assert_eq!(error.code, "E1016", "{}", error.message);

    let fn_overlap = "instance Tags.Tag<'a> { fn tag _x = 0 }\ninstance Tags.Tag<(i64 -> i64)> { fn tag _x = 1 }\n";
    let error = analyze_modules(&[("Main.tz", fn_overlap), ("Tags.tt", tags)]).unwrap_err();
    assert_eq!(error.code, "E1016", "{}", error.message);

    let iter_overlap = "record Dup { n: i64 }\ninstance Iterator<Dup, i64> { fn next _c = None }\ninstance Iterator<Dup, string> { fn next _c = None }\n";
    let message = rejects(iter_overlap, "E1016");
    assert!(message.contains("Iterator"), "{message}");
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
        "union Color = Red | Green deriving (Encode, Decode, Eq, Ord, Hash)\nrecord Palette { by_name: Map<Color, f16>, used: HashSet<Color> } deriving (Encode, Decode)\ndef text :: ref Palette -> Result<utf8string, Json.Error>\nfn text palette = Json.encode_pretty 2 palette\n",
    );
    // Decoding a map or set needs the key operations of its container.
    let message = rejects(&round_trip("Map<Json.Value, i64>"), "E1005");
    assert!(message.contains("Ord<Json.Value>"), "{message}");
    let message = rejects(&round_trip("HashSet<Json.Value>"), "E1005");
    assert!(message.contains("Hash<Json.Value>"), "{message}");
    accepts(
        "def pretty :: ref Json.Value -> utf8string\nfn pretty value = Json.to_utf8_pretty 4 value\n",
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
        "def count :: ref [ubyte] -> i64\nfn count input =\n    let mut total = 0\n    match Json.slice_reader input with\n    | Ok start ->\n        let mut reader = start\n        let mut text = Vec.with_cap 16\n        let mut going = true\n        while going do\n            match Json.next_token input (ref mut reader) with\n            | Ok (Json.KeyToken key) -> if Json.token_equals (ref u8\"id\") input (ref key) then total = total + 1 else ignore (Json.skip_value input (ref mut reader))\n            | Ok (Json.TextToken token) -> ignore (Json.unescape_into input (ref token) (ref mut text))\n            | Ok Json.EndOfInput -> going = false\n            | Ok _ -> ()\n            | Error _ -> going = false\n        total + Vec.len (ref text)\n    | Error _ -> -1\n",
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
    let mut buffer = Vec.with_cap 64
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
    while Vec.len (ref offsets) < 3 do
        match Json.next_token input (ref mut reader) with
        | Ok (Json.TextToken token) ->
            match Json.unescape_into input (ref token) (ref mut buffer) with
            | Error error -> offsets = Vec.push_owned (code (ref error)) offsets
            | Ok _ -> offsets = Vec.push_owned 0 offsets
        | _ -> offsets = Vec.push_owned (-1) offsets
    Test.is_true (Vec.to_array offsets == [LONE_4, LONE_15, LONE_25] && Vec.len (ref buffer) == 0)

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
    Test.is_true (refused && !(Json.token_equals u8"b" input (ref forged)) && !(Json.token_equals u8"ab" input (ref beyond)) && Result.is_err (ref (Json.unescape_into input (ref beyond) (ref mut buffer))) && !(Json.token_equals u8"a" input (ref reversed)) && Result.is_err (ref (Json.unescape_into input (ref reversed) (ref mut buffer))) && Vec.len (ref buffer) == 0)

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

#[test]
fn direct_streaming_json_ir_and_opacity() {
    let source = r#"
record Signals { delay: Maybe<i64>, count: i64, active: bool } deriving (Encode, Decode)
union Cmd = Ping | Set of i64 deriving (Encode, Decode)

def enc :: ref Signals -> ref mut Vec<ubyte> -> Result<unit, Json.Error>
fn enc s out = Json.encode_into s out

def enc_u8 :: ref Cmd -> Result<utf8string, Json.Error>
fn enc_u8 c = Json.encode_utf8 c

def dec :: ref [ubyte] -> Result<Signals, Json.Error>
fn dec bytes = Json.decode_bytes bytes

def dec_cmd :: ref utf8string -> Result<Cmd, Json.Error>
fn dec_cmd text = Json.decode_utf8 text
"#;
    let text = ir(source);
    assert!(text.contains("@tz.fn.Json.write_field_into"), "{text}");
    assert!(text.contains("@tz.fn.Json.decode_slot"), "{text}");
    assert!(text.contains("@tz.fn.Json.write_case_into"), "{text}");
    assert!(text.contains("@tz.fn.Json.decode_union_case"), "{text}");
    assert!(
        !text.contains("@tz.fn.Json.parse("),
        "direct streaming decode must not pull in Value-based parse"
    );
    // Verify the generated `encode_into` and `decode_from` bodies never call Value-based helpers.
    for body in text.split("\ndefine ").filter(|f| {
        f.lines()
            .next()
            .is_some_and(|h| h.contains("encode_into") || h.contains("decode_from"))
    }) {
        let fn_ir = body.split("\n}").next().unwrap();
        assert!(!fn_ir.contains("@tz.fn.Json.encode_field"), "{fn_ir}");
        assert!(!fn_ir.contains("@tz.fn.Json.decode_field"), "{fn_ir}");
        assert!(!fn_ir.contains("@tz.fn.Json.parse("), "{fn_ir}");
    }
    // Internal streaming decoder states stay opaque.
    for bad in [
        "let st = Json.DecodeUnionState { kind: 0, key: Json.Lexeme { start: 0, finish: 0, escaped: false }, problem: None }\n0",
        "def f :: ref Json.DecodeObjectState -> bool\nfn f s = s.active\n",
        "def f :: ref Json.DecodeUnionState -> i64\nfn f s = s.kind\n",
    ] {
        rejects(bad, "E1022");
    }
}

#[test]
fn direct_streaming_json_zero_alloc_and_rollback() {
    let source = r#"
record Signals { delay: Maybe<i64>, count: i64, active: bool } deriving (Eq, Encode, Decode)
union Event = Ping | Pong of i64 | Pair of i64 * bool deriving (Eq, Encode, Decode)
record WithFloat { a: i64, b: f64, c: bool } deriving (Encode, Decode)
record Ints {
    a: i8, b: i16, c: i32, d: i64, e: i128,
    f: i8u, g: i16u, h: i32u, i: i64u, j: i128u
} deriving (Eq, Encode, Decode)

test "Signals encode_into and decode_bytes allocate nothing" =
    let s1 = Signals { delay: Some 42, count: -9223372036854775808, active: true }
    let s2 = Signals { delay: None, count: 0, active: false }
    let mut buf: Vec<ubyte> = Vec.with_cap 128
    let start_enc = Alloc.snapshot ()
    let r1 = Json.encode_into (ref s1) (ref mut buf)
    let len1 = Vec.len (ref buf)
    let r2 = Json.encode_into (ref s2) (ref mut buf)
    let used_enc = Alloc.since start_enc
    let ok_enc = Result.is_ok (ref r1) && Result.is_ok (ref r2) && used_enc.allocs == 0 && used_enc.reallocs == 0 && used_enc.frees == 0
    let bytes = Vec.as_slice (ref buf)
    let slice1 = ref bytes[0 ..< len1]
    let slice2 = ref bytes[len1 ..< bytes.length]
    let start_dec = Alloc.snapshot ()
    let d1: Result<Signals, Json.Error> = Json.decode_bytes slice1
    let d2: Result<Signals, Json.Error> = Json.decode_bytes slice2
    let used_dec = Alloc.since start_dec
    let ok_dec = d1 == Ok s1 && d2 == Ok s2 && used_dec.allocs == 0 && used_dec.reallocs == 0 && used_dec.frees == 0
    Test.is_true (ok_enc && ok_dec)

test "decode_bytes with reordered keys, omitted Maybe, escaped keys, and unknown nested objects allocates nothing" =
    let raw = u8"{\"extra1\":[1,{\"k\":true,\"m\":null}],\"active\":true,\"extra2\":99,\"de\\u006cay\":7,\"count\":-1234567890123,\"extra3\":{},\"extra4\":\"ok\"}"
    let input = Utf8String.as_bytes (ref raw)
    let omitted = u8"{\"active\":false,\"count\":5}"
    let omitted_bytes = Utf8String.as_bytes (ref omitted)
    let start = Alloc.snapshot ()
    let d1: Result<Signals, Json.Error> = Json.decode_bytes input
    let d2: Result<Signals, Json.Error> = Json.decode_bytes omitted_bytes
    let used = Alloc.since start
    let expect1 = Signals { delay: Some 7, count: -1234567890123, active: true }
    let expect2 = Signals { delay: None, count: 5, active: false }
    Test.is_true (d1 == Ok expect1 && d2 == Ok expect2 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0)

test "union, tuple, and anonymous union encode_into and decode_bytes allocate nothing" =
    let e1 = Ping
    let e2 = Pong (-77)
    let e3 = Pair (10, true)
    let tup: (i64 * bool * i32u) = (-99, false, 4294967295i32u)
    let anon1: (i64 | bool) = 123456
    let anon2: (i64 | bool) = false
    let mut b1: Vec<ubyte> = Vec.with_cap 64
    let mut b2: Vec<ubyte> = Vec.with_cap 64
    let mut b3: Vec<ubyte> = Vec.with_cap 64
    let mut bt: Vec<ubyte> = Vec.with_cap 64
    let mut ba1: Vec<ubyte> = Vec.with_cap 64
    let mut ba2: Vec<ubyte> = Vec.with_cap 64
    let start = Alloc.snapshot ()
    let ok_e = Result.is_ok (ref (Json.encode_into (ref e1) (ref mut b1)))
        && Result.is_ok (ref (Json.encode_into (ref e2) (ref mut b2)))
        && Result.is_ok (ref (Json.encode_into (ref e3) (ref mut b3)))
        && Result.is_ok (ref (Json.encode_into (ref tup) (ref mut bt)))
        && Result.is_ok (ref (Json.encode_into (ref anon1) (ref mut ba1)))
        && Result.is_ok (ref (Json.encode_into (ref anon2) (ref mut ba2)))
    let r1: Result<Event, Json.Error> = Json.decode_bytes (Vec.as_slice (ref b1))
    let r2: Result<Event, Json.Error> = Json.decode_bytes (Vec.as_slice (ref b2))
    let r3: Result<Event, Json.Error> = Json.decode_bytes (Vec.as_slice (ref b3))
    let rt: Result<(i64 * bool * i32u), Json.Error> = Json.decode_bytes (Vec.as_slice (ref bt))
    let ra1: Result<(i64 | bool), Json.Error> = Json.decode_bytes (Vec.as_slice (ref ba1))
    let ra2: Result<(i64 | bool), Json.Error> = Json.decode_bytes (Vec.as_slice (ref ba2))
    let used = Alloc.since start
    Test.is_true (ok_e && r1 == Ok e1 && r2 == Ok e2 && r3 == Ok e3 && rt == Ok tup && ra1 == Ok anon1 && ra2 == Ok anon2 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0)

test "all 10 integer types encode and decode boundary values without allocating" =
    let lo = Ints {
        a: -128i8, b: -32768i16, c: -2147483648i32, d: -9223372036854775808i64,
        e: (-170141183460469231731687303715884105727i128) - 1i128,
        f: 0i8u, g: 0i16u, h: 0i32u, i: 0i64u, j: 0i128u
    }
    let hi = Ints {
        a: 127i8, b: 32767i16, c: 2147483647i32, d: 9223372036854775807i64,
        e: 170141183460469231731687303715884105727i128,
        f: 255i8u, g: 65535i16u, h: 4294967295i32u, i: 18446744073709551615i64u,
        j: 340282366920938463463374607431768211455i128u
    }
    let mut b_lo: Vec<ubyte> = Vec.with_cap 256
    let mut b_hi: Vec<ubyte> = Vec.with_cap 256
    let neg_zero = u8"-0"
    let start = Alloc.snapshot ()
    let ok1 = Result.is_ok (ref (Json.encode_into (ref lo) (ref mut b_lo)))
    let ok2 = Result.is_ok (ref (Json.encode_into (ref hi) (ref mut b_hi)))
    let d_lo: Result<Ints, Json.Error> = Json.decode_bytes (Vec.as_slice (ref b_lo))
    let d_hi: Result<Ints, Json.Error> = Json.decode_bytes (Vec.as_slice (ref b_hi))
    let nz_u64: Result<i64u, Json.Error> = Json.decode_bytes (Utf8String.as_bytes (ref neg_zero))
    let nz_u128: Result<i128u, Json.Error> = Json.decode_bytes (Utf8String.as_bytes (ref neg_zero))
    let nz_i64: Result<i64, Json.Error> = Json.decode_bytes (Utf8String.as_bytes (ref neg_zero))
    let used = Alloc.since start
    let ser_lo = Json.serialize (ref lo) |> Result.get
    let ser_hi = Json.serialize (ref hi) |> Result.get
    let eq_lo = Vec.as_slice (ref b_lo) == Utf8String.as_bytes (ref ser_lo)
    let eq_hi = Vec.as_slice (ref b_hi) == Utf8String.as_bytes (ref ser_hi)
    Test.is_true (ok1 && ok2 && d_lo == Ok lo && d_hi == Ok hi && nz_u64 == Ok 0i64u && nz_u128 == Ok 0i128u && nz_i64 == Ok 0 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && eq_lo && eq_hi)

test "encode_into rolls back output length and bytes on NonFinite error" =
    let mut buf: Vec<ubyte> = Vec.with_cap 128
    let prefix = u8"PREFIX:"
    Vec.extend_slice (Utf8String.as_bytes (ref prefix)) (ref mut buf)
    let cap_before = Vec.cap (ref buf)
    let nan = 0.0 / 0.0
    let inf = 1.0 / 0.0
    let ninf = -1.0 / 0.0
    let r1 = Json.encode_into (ref (WithFloat { a: 123, b: nan, c: true })) (ref mut buf)
    let ok1 = r1 == Error (Json.Error { kind: Json.NonFinite, offset: -1 }) && Vec.as_slice (ref buf) == Utf8String.as_bytes (ref prefix)
    let r2 = Json.encode_into (ref [1.0, inf, 2.0]) (ref mut buf)
    let ok2 = r2 == Error (Json.Error { kind: Json.NonFinite, offset: -1 }) && Vec.as_slice (ref buf) == Utf8String.as_bytes (ref prefix)
    let r3 = Json.encode_into (ref (1i64, ninf)) (ref mut buf)
    let ok3 = r3 == Error (Json.Error { kind: Json.NonFinite, offset: -1 }) && Vec.as_slice (ref buf) == Utf8String.as_bytes (ref prefix)
    let mut m: Map<string, f64> = Map.empty()
    m = Map.insert "ok" 1.5 m
    m = Map.insert "bad" nan m
    let r4 = Json.encode_into (ref m) (ref mut buf)
    let ok4 = r4 == Error (Json.Error { kind: Json.NonFinite, offset: -1 }) && Vec.as_slice (ref buf) == Utf8String.as_bytes (ref prefix) && Vec.cap (ref buf) == cap_before
    Test.is_true (ok1 && ok2 && ok3 && ok4)
"#;
    runs_everywhere(source, 5);
}

#[test]
fn direct_streaming_json_full_parity() {
    let source = r#"
record Empty {} deriving (Eq, Encode, Decode)
record Point { x: i64, y: i64 } deriving (Eq, Encode, Decode)
record Tagged {
    @json "a\"b\\c\n" quoted_key: string,
    @json "café" utf8_key: utf8string,
    @json "\uD800" lone_key: Maybe<i64>
} deriving (Eq, Encode, Decode)
record Node { value: i64, next: Maybe<Node> } deriving (Eq, Encode, Decode)
union Shape = EmptyShape | @json "c\"1" Circle of f64 | Rect of f64 * f64 deriving (Eq, Encode, Decode)
record Wide {
    f0: i64, f1: i64, f2: i64, f3: i64, f4: i64,
    f5: i64, f6: i64, f7: i64, f8: i64, f9: i64,
    f10: i64, f11: i64, f12: i64, f13: i64, f14: i64,
    f15: i64, f16: i64, f17: i64, f18: i64, f19: i64
} deriving (Eq, Encode, Decode)
union WideUnion =
    | U0 | U1 | U2 | U3 | U4 | U5 | U6 | U7 | U8 | U9
    | U10 | U11 | U12 | U13 | U14 | U15 | U16 | U17 of i64 | U18 of string | U19
    deriving (Eq, Encode, Decode)

// Hand-written instances implementing ONLY `encode` and `decode` (must fall back seamlessly!).
record Meters { value: i64 } deriving (Eq)
instance Encode<Meters> {
    fn encode m = Encode.encode (ref m.value)
}
instance Decode<Meters> {
    fn decode json =
        match json with
        | Json.Null -> Ok (Meters { value: -1 })
        | _ -> Result.map (\v -> Meters { value: v }) (Decode.decode json)
}
record Wrapped { m: Meters, label: string } deriving (Eq, Encode, Decode)

def same_encode :: Encode<'a> => ref 'a -> bool
fn same_encode value = Json.encode_utf8 value == Json.serialize value

def same_decode :: (Decode<'a>, Eq<'a>) => ref utf8string -> ref 'a -> bool
fn same_decode text expected =
    let a: Result<'a, Json.Error> = Json.decode_utf8 text
    let b: Result<'a, Json.Error> = Json.deserialize text
    match (a, b) with
    | (Ok va, Ok vb) -> va == vb && va == deref expected
    | _ -> false

def same_decode_json :: (Decode<'a>, Encode<'a>) => ref utf8string -> ref 'a -> bool
fn same_decode_json text expected =
    let a: Result<'a, Json.Error> = Json.decode_utf8 text
    let b: Result<'a, Json.Error> = Json.deserialize text
    match (a, b) with
    | (Ok va, Ok vb) -> Json.encode_utf8 (ref va) == Json.encode_utf8 (ref vb) && Json.encode_utf8 (ref va) == Json.encode_utf8 expected
    | _ -> false

def decode_error_parity :: Decode<'a> => ref utf8string -> ref 'a -> bool
fn decode_error_parity text _witness =
    let a: Result<'a, Json.Error> = Json.decode_utf8 text
    let b: Result<'a, Json.Error> = Json.deserialize text
    match (a, b) with
    | (Error ea, Error eb) -> ea == eb
    | _ -> false

test "derived records, @json names (including lone surrogate), recursive, wide (>16), unions, and hand-written instances" =
    let empty = Empty {}
    let tagged = Tagged { quoted_key: "hi\n\"\\😀\uD800", utf8_key: u8"café \"q\" \t", lone_key: Some 9 }
    let node = Node { value: 1, next: Some (Node { value: 2, next: None }) }
    let shapes = [EmptyShape, Circle 2.5, Rect (3.0, 4.0)]
    let wide = Wide {
        f0: 0, f1: 1, f2: 2, f3: 3, f4: 4,
        f5: 5, f6: 6, f7: 7, f8: 8, f9: 9,
        f10: 10, f11: 11, f12: 12, f13: 13, f14: 14,
        f15: 15, f16: 16, f17: 17, f18: 18, f19: 19
    }
    let wus = [U0, U17 77, U18 "hi", U19]
    let wrapped = Wrapped { m: Meters { value: 55 }, label: "km" }
    let enc_ok = same_encode (ref empty)
        && same_encode (ref tagged)
        && same_encode (ref node)
        && same_encode (ref shapes)
        && same_encode (ref wide)
        && same_encode (ref wus)
        && same_encode (ref wrapped)
        && same_encode (ref (Meters { value: 9 }))
    let t_empty = Json.encode_utf8 (ref empty) |> Result.get
    let t_tagged = Json.encode_utf8 (ref tagged) |> Result.get
    let t_node = Json.encode_utf8 (ref node) |> Result.get
    let t_shapes = Json.encode_utf8 (ref shapes) |> Result.get
    let t_wide = Json.encode_utf8 (ref wide) |> Result.get
    let t_wus = Json.encode_utf8 (ref wus) |> Result.get
    let t_wrapped = Json.encode_utf8 (ref wrapped) |> Result.get
    // Missing field with custom null-accepting Decode<Meters> decodes as Meters { value: -1 }!
    let t_missing_custom = u8"{\"label\":\"default\"}"
    let expected_missing = Wrapped { m: Meters { value: -1 }, label: "default" }
    let dec_ok = same_decode (ref t_empty) (ref empty)
        && same_decode (ref t_tagged) (ref tagged)
        && same_decode (ref t_node) (ref node)
        && same_decode (ref t_shapes) (ref shapes)
        && same_decode (ref t_wide) (ref wide)
        && same_decode (ref t_wus) (ref wus)
        && same_decode (ref t_wrapped) (ref wrapped)
        && same_decode (ref t_missing_custom) (ref expected_missing)
    Test.is_true (enc_ok && dec_ok)

test "collections, tuples, maps (string, int, mixed keys), sets, floats, decimals, rationals, and Json.Value parity" =
    let xs = [1i64, -2, 3]
    let v = Vec.of_array [u8"a", u8"b\"c", u8"日本"]
    let lst = [|true, false, true|]
    let t2 = (1i64, "two")
    let t3 = (1i64, "two", true)
    let t4 = (1i8, 2i16, 3i32, 4i64)
    let mut smap: Map<string, i64> = Map.empty()
    smap = Map.insert "b" 2 (Map.insert "a" 1 smap)
    let mut imap: Map<i64, string> = Map.empty()
    imap = Map.insert 2 "two" (Map.insert 1 "one" imap)
    let mut mmap: Map<(i64 | string), i64> = Map.empty()
    let k1: (i64 | string) = "s"
    let k2: (i64 | string) = 9
    mmap = Map.insert k2 20 (Map.insert k1 10 mmap)
    let emap: Map<i64, i64> = Map.empty()
    let mut hmap: HashMap<string, i64> = HashMap.empty()
    hmap = HashMap.insert "x" 1 (HashMap.insert "y" 2 hmap)
    let mut himap: HashMap<i64, bool> = HashMap.empty()
    himap = HashMap.insert 3 true (HashMap.insert 4 false himap)
    let mut sset: Set<i64> = Set.empty()
    sset = Set.insert 3 (Set.insert 1 sset)
    let mut hset: HashSet<string> = HashSet.empty()
    hset = HashSet.insert "a" (HashSet.insert "b" hset)
    let jval = Json.parse (ref u8"{\"a\":[1,true,null,\"hi\"],\"b\":-0}") |> Result.get
    let fvals = (1.5f16, -0.25f32, 3.141592653589793f64, 1.25d64)
    let rval: r64 = 1r64 / 3r64
    let rint: r64 = 4r64
    let enc_ok = same_encode (ref xs) && same_encode (ref v) && same_encode (ref lst)
        && same_encode (ref t2) && same_encode (ref t3) && same_encode (ref t4)
        && same_encode (ref smap) && same_encode (ref imap) && same_encode (ref mmap) && same_encode (ref emap)
        && same_encode (ref hmap) && same_encode (ref himap)
        && same_encode (ref sset) && same_encode (ref hset)
        && same_encode (ref jval) && same_encode (ref fvals) && same_encode (ref rval) && same_encode (ref rint)
    let dec_ok = same_decode (ref (Json.encode_utf8 (ref xs) |> Result.get)) (ref xs)
        && same_decode_json (ref (Json.encode_utf8 (ref v) |> Result.get)) (ref v)
        && same_decode (ref (Json.encode_utf8 (ref lst) |> Result.get)) (ref lst)
        && same_decode (ref (Json.encode_utf8 (ref t2) |> Result.get)) (ref t2)
        && same_decode (ref (Json.encode_utf8 (ref t3) |> Result.get)) (ref t3)
        && same_decode (ref (Json.encode_utf8 (ref t4) |> Result.get)) (ref t4)
        && same_decode_json (ref (Json.encode_utf8 (ref smap) |> Result.get)) (ref smap)
        && same_decode_json (ref (Json.encode_utf8 (ref imap) |> Result.get)) (ref imap)
        && same_decode_json (ref (Json.encode_utf8 (ref mmap) |> Result.get)) (ref mmap)
        && same_decode_json (ref (Json.encode_utf8 (ref emap) |> Result.get)) (ref emap)
        && same_decode_json (ref (Json.encode_utf8 (ref hmap) |> Result.get)) (ref hmap)
        && same_decode_json (ref (Json.encode_utf8 (ref himap) |> Result.get)) (ref himap)
        && same_decode_json (ref (Json.encode_utf8 (ref sset) |> Result.get)) (ref sset)
        && same_decode_json (ref (Json.encode_utf8 (ref hset) |> Result.get)) (ref hset)
        && same_decode (ref (Json.encode_utf8 (ref jval) |> Result.get)) (ref jval)
        && same_decode (ref (Json.encode_utf8 (ref fvals) |> Result.get)) (ref fvals)
        && same_decode (ref (Json.encode_utf8 (ref rval) |> Result.get)) (ref rval)
        && same_decode (ref (Json.encode_utf8 (ref rint) |> Result.get)) (ref rint)
    Test.is_true (enc_ok && dec_ok)

test "error classification, priority, duplicate keys, trailing tokens, and invalid UTF-8 parity" =
    let wp = Point { x: 0, y: 0 }
    let ws = EmptyShape
    let wt: (i64 * i64) = (0, 0)
    let wu = u8""
    let wi = 0i64
    let wm: Map<string, i64> = Map.empty()
    let wset: Set<i64> = Set.empty()
    // Declaration-order MissingField beats later field's type error; syntax error beats type error!
    let p_ok = decode_error_parity (ref u8"{\"y\":\"bad\"}") (ref wp)
        && decode_error_parity (ref u8"{\"y\":\"bad\",\"x\":\"bad\"}") (ref wp)
        && decode_error_parity (ref u8"{\"y\":\"bad\",\"x\":[1,]}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":1,\"x\":2,\"y\":3}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":1,\"\\u0078\":2,\"y\":3}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":\"bad\",\"x\":2,\"y\":3}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":1,\"y\":2,\"u\":1,\"u\":2}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":1,\"y\":2,\"u\":{\"a\":1,\"a\":2}}") (ref wp)
        && decode_error_parity (ref u8"{\"x\":1,\"y\":2} trailing") (ref wp)
        && decode_error_parity (ref u8"{\"y\":\"bad\"} trailing") (ref wp)
        && decode_error_parity (ref u8"[1,]") (ref wp)
        && decode_error_parity (ref u8"123") (ref wp)
    // Union error priority: multi-member object beats unknown case / wrong tag / bad payload, dup beats multi-member!
    let u_ok = decode_error_parity (ref u8"{}") (ref ws)
        && decode_error_parity (ref u8"\"Unknown\"") (ref ws)
        && decode_error_parity (ref u8"{\"Unknown\":1}") (ref ws)
        && decode_error_parity (ref u8"{\"Unknown\":1,\"b\":2}") (ref ws)
        && decode_error_parity (ref u8"{\"EmptyShape\":1}") (ref ws)
        && decode_error_parity (ref u8"{\"EmptyShape\":1,\"b\":2}") (ref ws)
        && decode_error_parity (ref u8"\"c\\\"1\"") (ref ws)
        && decode_error_parity (ref u8"{\"c\\\"1\":\"bad\",\"b\":2}") (ref ws)
        && decode_error_parity (ref u8"{\"c\\\"1\":1,\"c\\\"1\":2}") (ref ws)
        && decode_error_parity (ref u8"123") (ref ws)
    // Tuple length-before-element priority!
    let t_ok = decode_error_parity (ref u8"[\"bad\"]") (ref wt)
        && decode_error_parity (ref u8"[1,\"bad\",3]") (ref wt)
        && decode_error_parity (ref u8"[\"bad\",2]") (ref wt)
        && decode_error_parity (ref u8"[1,2,]") (ref wt)
    // Lone surrogate in utf8string -> LoneSurrogate at -1; integer range/fraction errors; Map & Set duplicates!
    let s_ok = decode_error_parity (ref u8"\"\\ud800\"") (ref wu)
        && decode_error_parity (ref u8"9223372036854775808") (ref wi)
        && decode_error_parity (ref u8"-9223372036854775809") (ref wi)
        && decode_error_parity (ref u8"1.0") (ref wi)
        && decode_error_parity (ref u8"1e2") (ref wi)
        && decode_error_parity (ref u8"{\"a\":1,\"a\":2}") (ref wm)
        && decode_error_parity (ref u8"[[\"a\",1],[\"a\",2]]") (ref wm)
        && decode_error_parity (ref u8"[1,2,1]") (ref wset)
    // Raw invalid UTF-8 bytes to decode_bytes -> InvalidUtf8 at exact byte offset!
    let bad_utf8: [ubyte] = [34, 0xFF, 34]
    let bad_r: Result<utf8string, Json.Error> = Json.decode_bytes (ref bad_utf8)
    let bad_rec: [ubyte] = [123, 34, 120, 34, 58, 49, 44, 34, 121, 34, 58, 34, 0xC0, 0x80, 34, 125]
    let bad_rec_r: Result<Point, Json.Error> = Json.decode_bytes (ref bad_rec)
    let utf8_ok = bad_r == Error (Json.Error { kind: Json.InvalidUtf8, offset: 1 })
        && bad_rec_r == Error (Json.Error { kind: Json.InvalidUtf8, offset: 12 })
    Test.is_true (p_ok && u_ok && t_ok && s_ok && utf8_ok)

test "more than 16 unknown keys still report earliest duplicate and respect syntax offset" =
    let dup_first = u8"{\"k0\":0,\"k1\":1,\"k2\":2,\"k3\":3,\"k4\":4,\"k5\":5,\"k6\":6,\"k7\":7,\"k8\":8,\"k9\":9,\"k10\":10,\"k11\":11,\"k12\":12,\"k13\":13,\"k14\":14,\"k15\":15,\"k16\":16,\"k5\":99,\"k2\":88,\"x\":1,\"y\":2}"
    let syn_first = u8"{\"k0\":0,\"k1\":1,\"k2\":2,\"k3\":3,\"k4\":4,\"k5\":5,\"k6\":6,\"k7\":7,\"k8\":8,\"k9\":9,\"k10\":10,\"k11\":11,\"k12\":12,\"k13\":13,\"k14\":14,\"k15\":15,\"k16\":16,\"z\":[1,],\"k5\":99,\"x\":1,\"y\":2}"
    let wp = Point { x: 0, y: 0 }
    Test.is_true (decode_error_parity (ref dup_first) (ref wp) && decode_error_parity (ref syn_first) (ref wp))
"#;
    runs_everywhere(source, 4);
}
