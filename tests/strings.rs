use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, lexer, llvm};

fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let mut native = String::new();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        if !wasm {
            native = ir;
        }
    }
    native
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn string_vectors_are_target_opt_in_and_deterministic() {
    let module = analyze(
        "export def decode :: ref utf8string -> string\nfn decode bytes = String.from_utf8 bytes",
    )
    .unwrap();
    for (wasm, simd, vectors) in [
        (false, false, true),
        (true, false, false),
        (true, true, true),
    ] {
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            wasm_simd128: simd,
            debug_output: false,
            runtime_objects: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert_eq!(ir.contains("<16 x i8>"), vectors);
        assert_eq!(ir.contains("<8 x i16>"), vectors);
        if vectors {
            assert!(
                ir.contains("call %tz.string @tz.string.from_utf8.scalar_failure("),
                "rejected vector counts retain the original encoding/size failure path"
            );
        }
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        assert_eq!(ir, llvm::emit_with_options(&module, options).unwrap());
        assert!(
            !ir.contains("@tsuzuri_cpu_utf"),
            "library IR stays self-contained"
        );
    }
}

#[test]
fn module_length_functions_borrow_and_reuse_property_lowering() {
    accepts(
        r#"
def measure :: (ref 'a -> i64) -> ref 'a -> i64
fn measure get_length text = get_length text
let text = "😀\uD800\0"
let bytes = u8"😀\0"
let text_length: ref string -> i64 = String.len
let byte_length: ref utf8string -> i64 = Utf8String.len
assert (String.len ref text == text.length)
assert (Utf8String.len ref bytes == bytes.length)
assert (text_length ref text == 4)
assert (byte_length ref bytes == 5)
assert ((ref text |> String.len) == 4)
assert ((ref bytes |> Utf8String.len) == 5)
assert (measure String.len (ref text) == 4)
assert (measure Utf8String.len (ref bytes) == 5)
text.length + bytes.length
"#,
    );
    for (namespace, ty, literal) in [
        ("String", "string", r#""owned""#),
        ("Utf8String", "utf8string", r#"u8"owned""#),
    ] {
        let ir = accepts(&format!(
            "def by_module :: ref {ty} -> i64\n\
             fn by_module text = {namespace}.len text\n\
             def by_property :: ref {ty} -> i64\n\
             fn by_property text = text.length"
        ));
        let body = |name: &str| {
            ir.split(&format!("define internal fastcc i64 @tz.fn.{name}("))
                .nth(1)
                .unwrap()
                .split_once("{\n")
                .unwrap()
                .1
                .split("\n}\n")
                .next()
                .unwrap()
        };
        let length = body(&format!("{namespace}.len"));
        assert_eq!(length, body("Main.by_property"));
        // The only call is the length fact of PR09, which code generation drops.
        assert!(
            length
                .lines()
                .filter(|line| line.contains("call "))
                .all(|line| line.trim().starts_with("call void @llvm.assume(")),
            "{length}"
        );
        accepts(&format!(
            "let text = {literal}\nlet length = {namespace}.len text\nlength + text.length"
        ));
        rejects(
            &format!("let text = {literal}\nlet moved = text\n{namespace}.len ref text"),
            "E1012",
        );
    }
    rejects(r#"let text = u8"x"; String.len ref text"#, "E1003");
    rejects(r#"let text = "x"; Utf8String.len ref text"#, "E1003");
    rejects(r#"let text = u8"x"; String.len text"#, "E1003");
    rejects(r#"let text = "x"; Utf8String.len text"#, "E1003");
}

#[test]
fn ordinary_literals_are_always_utf16_and_u8_literals_are_always_utf8() {
    accepts(
        r#"
def unit_at :: ref string -> i64 -> i16u
fn unit_at text index = text[index]
def byte_at :: ref utf8string -> i64 -> ubyte
fn byte_at text index = text[index]
let text: string = "日本語😀"
let bytes: utf8string = u8"日本語😀"
let mut total = 0
for unit in text do
    let typed: i16u = unit
    total = total + typed as i64
for byte in bytes do
    let typed: ubyte = byte
    total = total + typed as i64
total + unit_at (ref text) 0 as i64 + byte_at (ref bytes) 0 as i64
"#,
    );
    for source in [
        r#"let value: utf8string = "no implicit encoding""#,
        r#"let value: string = u8"no implicit decoding""#,
        r#"def take :: utf8string -> i64
           fn take text = text.length
           take "ordinary literal""#,
        r#"let texts: [utf8string] = ["ordinary literal"]"#,
        r#"let unit: ubyte = "a"[0]"#,
        r#"let byte: i16u = u8"a"[0]"#,
        r#""a" + u8"b""#,
        r#""a" == u8"a""#,
        r#"let bytes = u8"42"
           let parsed: Maybe<i64> = Parse.parse ref bytes
           0"#,
    ] {
        rejects(source, "E1003");
    }
}

#[test]
fn utf16_escapes_preserve_code_units_but_utf8_keeps_scalar_only_escapes() {
    for literal in [
        r#""\u0000\u007f\u0080\u07FF\u0800\uFFFF""#,
        r#""\uD800\uDC00\uDFFF\uDBFF""#,
        r#""\u{D800}\u{DFFF}\u{10000}\u{10FFFF}""#,
        r#""😀\uD83D\uDE00\u{1f600}""#,
        r#""\u{000000000000}\u{00000000001f600}\u{00000000D800}\u{00000010FFFF}""#,
        r#"u8"\u{0}\u{e9}\u{1f600}\u{10FFFF}\0\n\r\t\\\"""#,
        r#"u8"\u{000061}""#,
    ] {
        accepts(&format!("let text = {literal}\ntext.length"));
    }
    for literal in [
        r#""\u12""#,
        r#""\uZZZZ""#,
        r#""\u{}""#,
        r#""\u{110000}""#,
        r#""\u{0000000000110000}""#,
        r#""\u{100000000000000000000000}""#,
        r#""\q""#,
        r#"u8"\u0061""#,
        r#"u8"\uD800""#,
        r#"u8"\uD83D\uDE00""#,
        r#"u8"\u{D800}""#,
        r#"u8"\u{DFFF}""#,
        r#"u8"\u{110000}""#,
        r#"u8"\u{0000000}""#,
        r#"u8"\u{00000001f600}""#,
        r#"u8"\q""#,
    ] {
        rejects(literal, "E0001");
    }
}

#[test]
fn invalid_utf8_escapes_recover_without_skipping_following_tokens() {
    for literal in [
        r#"u8"\q""#,
        r#"u8"é\q""#,
        r#"u8"\u0041""#,
        r#"u8"\u{D800}""#,
        r#"u8"\u{110000}""#,
        r#"u8"\u{0000000}""#,
        r#"u8"\u{é}""#,
        r#"u8"\u{bad""#,
        "u8\"unterminated",
    ] {
        let source = format!("{literal}\n42\n`");
        let (tokens, diagnostics) = lexer::lex_all(&source, tsuzuri::syntax::Edition::LATEST);
        assert_eq!(diagnostics.len(), 2, "{source}\n{diagnostics:?}");
        assert!(diagnostics.iter().all(|error| error.code == "E0001"));
        assert_eq!(
            lexer::lex(&source, tsuzuri::syntax::Edition::LATEST).unwrap_err(),
            diagnostics[0]
        );
        assert_eq!(diagnostics[1].span.start, source.len() - 1);
        assert!(
            tokens
                .iter()
                .any(|token| &source[token.span.start..token.span.end] == "42"),
            "{source}\n{tokens:?}"
        );
        assert_eq!(tokens.last().unwrap().kind, tsuzuri::syntax::TokenKind::End);
        for diagnostic in diagnostics {
            assert!(source.is_char_boundary(diagnostic.span.start));
            assert!(source.is_char_boundary(diagnostic.span.end));
        }
    }
}

#[test]
fn conversions_and_repair_are_explicit_borrowing_functions_and_first_class_values() {
    accepts(
        r#"
let decode: ref utf8string -> string = String.from_utf8
let encode: ref string -> utf8string = Utf8String.of_str
let clone_bytes: ref utf8string -> utf8string = Utf8String.clone
let valid: ref string -> bool = String.is_well_formed
let repair: ref string -> string = String.to_well_formed
let bytes = u8"😀"
let text = decode ref bytes
let copied = strdup ref text
let encoded = encode ref copied
let again = clone_bytes ref encoded
let repaired = repair ref text
assert (valid ref repaired)
assert (text == copied && bytes == again)
let shown: string = Display.display ref bytes
let consumed: string = str again
text.length + bytes.length + shown.length + consumed.length
"#,
    );
    for source in [
        r#"let text = "x"
           Utf8String.clone ref text"#,
        r#"let bytes = u8"x"
           strdup ref bytes"#,
        r#"let text = "x"
           String.from_utf8 ref text"#,
        r#"let bytes = u8"x"
           Utf8String.of_str ref bytes"#,
        r#"let bytes = u8"x"
           String.is_well_formed ref bytes"#,
        r#"let bytes = u8"x"
           String.to_well_formed ref bytes"#,
    ] {
        rejects(source, "E1003");
    }
}

#[test]
fn strings_support_ord_and_both_encodings_support_add_eq_and_display() {
    accepts(
        r#"
def less :: Ord<'a> => 'a -> 'a -> bool
fn less left right = left < right
def join :: Add<'a> => 'a -> 'a -> 'a
fn join left right = Add.add left right
def show :: Display<'a> => ref 'a -> string
fn show value = Display.display value
let text = join "😀" "\uD800"
let bytes = join u8"😀" u8"é"
let output = show ref bytes
let compare: ref string -> ref string -> bool = Ord.lt
let first = "a"
let second = "b"
assert (less "\uD800" "\uE000")
assert (compare (ref first) (ref second))
assert (Eq.eq (ref text) (ref text))
assert (Eq.eq (ref bytes) (ref bytes))
text == text && bytes == bytes && output.length == 3
"#,
    );
    accepts(
        r#"let left = u8"a"
        let right = u8"b"
        left < right && Ord.lt (ref left) (ref right)"#,
    );
    rejects(r#"u8"a" < "b""#, "E1003");
}

#[test]
fn string_library_buffer_primitives_preserve_encodings() {
    for source in [
        "let text = String.of_u16 [55296i16u, 0i16u]\nlet values = String.to_u16 text\nvalues[0] == 55296i16u",
        "let bytes = Utf8String.to_bytes u8\"hello\"\nlet text = Utf8String.from_bytes bytes\n(Maybe.get text).length",
        "let text = u8\"\\u{1f600}\"\nmatch Utf8String.decode_at 0 (ref text) with | (value, next) -> Utf8Char.to_u32 value == 128512i32u && next == 4",
        "let left = u8\"a\"\nlet right = u8\"b\"\nUtf8String.compare (ref left) (ref right)",
    ] {
        let module = tsuzuri::analyze(source).unwrap();
        for wasm in [false, true] {
            tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        }
    }
}

#[test]
fn string_library_std_apis_preserve_units_and_types() {
    for module in ["String", "Utf8String"] {
        let prefix = if module == "String" { "" } else { "u8" };
        for call in [
            "find (ref needle) (ref text)",
            "rfind (ref needle) (ref text)",
            "contains (ref needle) (ref text)",
            "has_pfx (ref needle) (ref text)",
            "has_sfx (ref needle) (ref text)",
            "slice 0 1 (ref text)",
            "sub 0 1 (ref text)",
            "decode_at 0 (ref text)",
            "chars (ref text)",
            "trim (ref text)",
            "trim_start (ref text)",
            "trim_end (ref text)",
            "upper (ref text)",
            "lower (ref text)",
            "split (ref needle) (ref text)",
            "replace (ref needle) (ref needle) (ref text)",
            "repeat 3 (ref text)",
        ] {
            let source = format!(
                "let text = {prefix}\"hello\"\nlet needle = {prefix}\"l\"\nlet result = {module}.{call}\n()"
            );
            let module = tsuzuri::analyze(&source)
                .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
            tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Library).unwrap();
        }
    }
}

#[test]
fn both_encodings_are_noncopy_and_keep_comparison_and_index_borrows() {
    for (ty, literal) in [("string", r#""x""#), ("utf8string", r#"u8"x""#)] {
        for source in [
            format!("let first = {literal}\nlet second = first\nfirst.length"),
            format!("let first = {literal}\nlet second = str first\nfirst.length"),
            format!("let text = {literal}\nlet rendered = text |> str\ntext.length"),
            format!(
                "def consume :: {ty} -> i64\nfn consume text = text.length\n\
                 let text = {literal}\nlet length = text |> consume\ntext.length"
            ),
            format!("let text = {literal}\ntext + text"),
            format!("def f :: ref {ty} -> {ty}\nfn f value = deref value"),
            format!("let values = [{literal}]\nlet moved = values[0]\n0"),
        ] {
            rejects(&source, "E1012");
        }
        rejects(
            &format!(
                "def twice :: Copy<'a> => 'a -> ('a * 'a)\nfn twice value = (value, value)\ntwice {literal}"
            ),
            "E1005",
        );
        rejects(
            &format!("let text = {literal}\ntext == {{ let moved = text; moved }}"),
            "E1014",
        );
        rejects(
            &format!("let text = {literal}\ntext[{{ let moved = text; 0 }}]"),
            "E1014",
        );
    }
    rejects(
        r#"let text = "x"
           text < { let moved = text; moved }"#,
        "E1014",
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
}

#[test]
fn string_patterns_use_exact_units_without_normalization() {
    let source = r#"
def classify :: string -> i64
fn classify text =
    match text with
    | "😀" -> 1
    | "\uD83D\uDE00" -> 2
    | "é" -> 3
    | "e\u0301" -> 4
    | "\uD800" -> 5
    | "\uD801" -> 6
    | "\uDC00" -> 7
    | "\uDC01" -> 8
    | _ -> 0
classify "\u{1f600}"
"#;
    let module = analyze(source).unwrap();
    assert_eq!(module.warnings.len(), 1);
    assert_eq!(module.warnings[0].code, "W1003");
    let span = module.warnings[0].span;
    assert_eq!(&source[span.start..span.end], r#""\uD83D\uDE00""#);
    accepts(source);
    for (first, second) in [
        (r#""😀""#, r#""\u{00000000001f600}""#),
        (r#""\uD800""#, r#""\u{00000000D800}""#),
    ] {
        let source = format!("match {first} with | {first} -> 1 | {second} -> 2 | _ -> 0");
        let module = analyze(&source).unwrap();
        assert_eq!(module.warnings.len(), 1, "{source}");
        assert_eq!(module.warnings[0].code, "W1003");
    }
    accepts(r#"match u8"😀" with | u8"\u{1f600}" -> 1 | _ -> 0"#);
    rejects(r#"match u8"x" with | "x" -> 1 | _ -> 0"#, "E1003");
    rejects(r#"match "x" with | u8"x" -> 1 | _ -> 0"#, "E1003");
    rejects(r#"match "\uD800" with | "\uD800" -> 1"#, "E1021");
}

#[test]
fn both_encodings_use_borrowed_inputs_and_owned_out_buffers() {
    for (ty, literal) in [("string", r#""x""#), ("utf8string", r#"u8"x""#)] {
        rejects(
            &format!("export def f :: {ty} -> i64\nfn f text = text.length"),
            "E1008",
        );
        accepts(&format!("export def f :: {ty}\nfn f = {literal}"));
        accepts(&format!(
            "export def f :: ref {ty} -> i64\nfn f text = text.length"
        ));
    }
}

#[test]
fn string_reference_fixture_lowers_deterministically_for_native_and_wasm() {
    accepts(include_str!("fixtures/strings/Main.tz"));
}

#[test]
fn programs_without_strings_still_lower_array_and_closure_allocation() {
    accepts(include_str!("fixtures/strings/no_text/Main.tz"));
}

/// D19: `Utf8String.as_bytes` lends the text's bytes and holds the loan of the text; `from_slice` copies, so its
/// result does not hold the loan of the bytes. The unchecked constructors are private to the std module.
#[test]
fn utf8_byte_views_borrow_the_text_and_copies_do_not() {
    accepts(
        r#"
def keep :: ref utf8string -> ref [ubyte]
fn keep text = Utf8String.as_bytes text
let text = u8"héllo"
let view = keep (ref text)
let part = Utf8String.from_slice (ref view[1 ..< 3])
let mut bytes: [ubyte] = [104, 105]
let copy = Utf8String.from_slice (ref bytes)
bytes = [1]
let lent = ref text |> Utf8String.as_bytes |> Utf8String.is_valid
let numbers = Vec.of_array [104ubyte, 105ubyte]
let listed = Utf8String.is_valid (Vec.as_slice (ref numbers))
let as_value: ref [ubyte] -> bool = Utf8String.is_valid
assert (lent && listed && as_value (ref bytes))
view.length + (Maybe.get part).length + (Maybe.get copy).length
"#,
    );
    accepts(
        "let copy = { let bytes: [ubyte] = [104, 105]; Utf8String.from_slice (ref bytes) }\n(Maybe.get copy).length",
    );
    for (source, code) in [
        // A view of a temporary cannot leave the function, nor one of a local leave its block.
        (
            "def leak :: ref utf8string -> ref [ubyte]\nfn leak text = Utf8String.as_bytes (Utf8String.clone text)\n0",
            "E1013",
        ),
        (
            "let view = { let text = u8\"ab\"; Utf8String.as_bytes (ref text) }\nview.length",
            "E1013",
        ),
        // While the view lives, the text is neither replaced nor moved.
        (
            "let mut text = u8\"ab\"\nlet view = Utf8String.as_bytes (ref text)\ntext = u8\"cd\"\nview.length",
            "E1014",
        ),
        (
            "let text = u8\"ab\"\nlet view = Utf8String.as_bytes (ref text)\nlet moved = text\nview.length",
            "E1014",
        ),
        // The view is shared: nothing writes through it.
        (
            "let text = u8\"ab\"\nlet view = Utf8String.as_bytes (ref text)\nArray.write 0 1ubyte view\n0",
            "E1014",
        ),
        (
            "let text = u8\"ab\"\nUtf8String.__from_valid_slice 0 1 (ref text)",
            "E1022",
        ),
        (
            "let bytes: [ubyte] = [104]\nUtf8String.__from_valid_bytes bytes",
            "E1022",
        ),
        ("let text = \"ab\"\nUtf8String.as_bytes (ref text)", "E1003"),
    ] {
        rejects(source, code);
    }
}

/// D19: the view and the check neither allocate, copy nor trap, so functions that promise so may call them; the copy
/// allocates.
#[test]
fn utf8_byte_views_keep_the_effect_promises() {
    accepts(
        "@no_alloc\n@no_trap\n@no_copy\n@terminates\ndef checked :: ref utf8string -> bool\nfn checked text = Utf8String.is_valid (Utf8String.as_bytes text)\n0",
    );
    rejects(
        "@no_alloc\ndef copied :: ref [ubyte] -> bool\nfn copied bytes = Maybe.is_some (ref (Utf8String.from_slice bytes))\n0",
        "E1031",
    );
}

fn function_body<'a>(ir: &'a str, prefix: &str) -> &'a str {
    let start = ir
        .lines()
        .position(|line| line.starts_with("define") && line.contains(prefix))
        .unwrap_or_else(|| panic!("no function {prefix}:\n{ir}"));
    let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
    let body = &ir[offset..];
    &body[..body.find("\n}\n").map_or(body.len(), |end| end + 2)]
}

/// D19: `is_valid`, `from_slice` and `from_bytes` call the one validator of PR05 (no loop of `try_decode_utf8` of their
/// own); `from_slice` returns `None` before it allocates and copies with `llvm.memcpy`; the std functions copy whole
/// characters without a loop of byte pushes and without validating the result again.
#[test]
fn utf8_validation_shares_one_validator_and_std_functions_copy_ranges() {
    let ir = accepts(
        r#"
export def used :: own i64 -> i64
fn used count =
    let text = u8" héllo, wörld "
    let comma = u8","
    let o = u8"ö"
    let parts = Utf8String.split (ref comma) (ref text)
    let joined = Utf8String.join (ref comma) (ref parts)
    let trimmed = Utf8String.trim (ref joined)
    let left = Utf8String.trim_start (ref text)
    let right = Utf8String.trim_end (ref text)
    let lower = Utf8String.lower (ref trimmed)
    let upper = Utf8String.upper (ref trimmed)
    let many = Utf8String.repeat count (ref lower)
    let replaced = Utf8String.replace (ref o) (ref comma) (ref many)
    let piece = Utf8String.slice 1 3 (ref replaced)
    let bytes: [ubyte] = [104, 105]
    let copy = Utf8String.from_slice (ref bytes)
    let owned = Utf8String.from_bytes (Utf8String.to_bytes (Utf8String.clone (ref text)))
    let valid = if Utf8String.is_valid (Utf8String.as_bytes (ref text)) then 1 else 0
    replaced.length + (Maybe.get piece).length + valid + (Maybe.get copy).length + (Maybe.get owned).length +
        left.length + right.length + upper.length
"#,
    );
    for builtin in [
        "@tz.builtin.Utf8String.is_valid(",
        "@tz.builtin.Utf8String.from_slice(",
        "@tz.builtin.Utf8String.from_bytes(",
    ] {
        let body = function_body(&ir, builtin);
        assert_eq!(
            body.matches("call i1 @tz.string.validate_utf8(").count(),
            1,
            "{body}"
        );
        assert!(!body.contains("try_decode_utf8"), "{body}");
    }
    let copy = function_body(&ir, "@tz.builtin.Utf8String.from_slice(");
    let checked = copy.find("@tz.string.validate_utf8(").unwrap();
    let allocated = copy.find("@tz.utf8string.allocate(").unwrap();
    assert!(checked < allocated, "{copy}");
    assert!(copy.contains("call void @llvm.memcpy."), "{copy}");
    let view = function_body(&ir, "@tz.builtin.Utf8String.as_bytes(");
    assert!(!view.contains("call "), "{view}");
    for function in [
        "slice",
        "split",
        "join",
        "trim",
        "trim_start",
        "trim_end",
        "lower",
        "upper",
        "repeat",
        "replace",
    ] {
        let body = function_body(&ir, &format!("@tz.fn.Utf8String.{function}("));
        assert!(
            !body.contains("Utf8String.from_bytes") && !body.contains("validate_utf8"),
            "{body}"
        );
    }
    // No vector of bytes grows one pushed byte at a time.
    assert!(
        !ir.lines().any(|line| line.starts_with("define")
            && line.contains("@tz.fn.$builtin.Vec.push")
            && line.contains("(i8 ")),
        "a byte push is left"
    );
}

/// D19: on native and WASM at -O0 and -O3, `is_valid`, `from_slice` and `from_bytes` agree with the classes of the
/// well-formed byte sequences of the Unicode Standard (table 3-7, written out by hand below) at every offset that the
/// vector and CPU validators split their input at; an invalid slice allocates nothing; `as_bytes` copies nothing; and
/// the std functions copy whole characters once.
#[test]
fn utf8_validation_agrees_on_every_class_and_allocates_only_valid_copies() {
    let source = r#"
// Well-formed: ASCII, two, three and four bytes at the ends of each range of table 3-7 (ids 0 to 4). Ill-formed: a
// continuation byte without a lead (5 to 7), overlong forms (8 to 11), surrogates (12, 13), above U+10FFFF and bytes
// that never occur (14 to 16), a sequence cut at the end (17 to 19), and a lead without its continuation (20, 21).
def sample :: own i64 -> [ubyte]
fn sample id =
    match id with
    | 0 -> new [ubyte](0, \index -> 0ubyte)
    | 1 -> [0x41, 0x00, 0x7F]
    | 2 -> [0xC2, 0x80, 0xDF, 0xBF]
    | 3 -> [0xE0, 0xA0, 0x80, 0xED, 0x9F, 0xBF, 0xEE, 0x80, 0x80, 0xEF, 0xBF, 0xBF]
    | 4 -> [0xF0, 0x90, 0x80, 0x80, 0xF4, 0x8F, 0xBF, 0xBF]
    | 5 -> [0x80]
    | 6 -> [0x41, 0xBF, 0x41]
    | 7 -> [0xC2, 0x80, 0x80]
    | 8 -> [0xC0, 0x80]
    | 9 -> [0xC1, 0xBF]
    | 10 -> [0xE0, 0x9F, 0xBF]
    | 11 -> [0xF0, 0x8F, 0xBF, 0xBF]
    | 12 -> [0xED, 0xA0, 0x80]
    | 13 -> [0xED, 0xBF, 0xBF]
    | 14 -> [0xF4, 0x90, 0x80, 0x80]
    | 15 -> [0xF5, 0x80, 0x80, 0x80]
    | 16 -> [0xFF]
    | 17 -> [0xC2]
    | 18 -> [0xE6, 0x97]
    | 19 -> [0xF0, 0x9F, 0x98]
    | 20 -> [0xE6, 0x41, 0xA5]
    | _ -> [0xF0, 0x9F, 0x98, 0x41]

def padded :: own i64 -> own i64 -> ref [ubyte] -> [ubyte]
fn padded prefix suffix bytes =
    new [ubyte](prefix + bytes.length + suffix, \index -> if index < prefix then 97ubyte elif index < prefix + bytes.length then bytes[index - prefix] else 122ubyte)

def same_bytes :: ref utf8string -> ref [ubyte] -> bool
fn same_bytes text bytes =
    let view = Utf8String.as_bytes text
    let mut same = view.length == bytes.length
    let mut index = 0
    while same && index < view.length do
        same = view[index] == bytes[index]
        index = index + 1
    same

def agrees :: ref [ubyte] -> own bool -> bool
fn agrees bytes expected =
    let owned = Utf8String.from_bytes (Array.copy bytes)
    let copied = match Utf8String.from_slice bytes with
        | Maybe.Some text -> expected && same_bytes (ref text) bytes
        | Maybe.None -> !expected
    Utf8String.is_valid bytes == expected && Maybe.is_some (ref owned) == expected && copied

test "is_valid, from_slice and from_bytes agree on every class of UTF-8" =
    let mut ok = true
    for id in 0 ..= 21 do
        let bytes = sample id
        for prefix in [0, 1, 15, 16, 31, 32, 33, 64] do
            for suffix in [0, 17, 40] do
                let input = padded prefix suffix (ref bytes)
                ok = ok && agrees (ref input) (id <= 4)
    Test.is_true ok

test "an invalid slice allocates nothing and a valid one allocates its bytes once" =
    let bad: [ubyte] = [0x68, 0xED, 0xA0, 0x80]
    let good: [ubyte] = [0x68, 0xC3, 0xA9]
    let empty = new [ubyte](0, \index -> 0ubyte)
    let start = Alloc.snapshot ()
    let none = Utf8String.from_slice (ref bad)
    let invalid = Alloc.since start
    let next = Alloc.snapshot ()
    let some = Utf8String.from_slice (ref good)
    let valid = Alloc.since next
    let last = Alloc.snapshot ()
    let nothing = Utf8String.from_slice (ref empty)
    let blank = Alloc.since last
    Test.is_true (invalid.allocs == 0 && invalid.frees == 0 && Maybe.is_none (ref none) && valid.allocs == 1 && valid.bytes == 3 && Maybe.get some == u8"hé" && blank.allocs == 0 && Maybe.get nothing == u8"")

test "the bytes of a text are lent without a copy" =
    let text = u8"héllo, wörld"
    let start = Alloc.snapshot ()
    let view = Utf8String.as_bytes (ref text)
    let whole = Utf8String.is_valid view
    let cut = Utf8String.is_valid (ref view[0 ..< 2])
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.frees == 0 && whole && !cut && view.length == 14 && view[1] == 0xC3ubyte)

test "the std functions copy whole characters once" =
    let text = u8"  héllo, wörld  "
    let comma = u8","
    let umlaut = u8"ö"
    let parts = [u8"a", u8"é", u8"", u8"日"]
    let start = Alloc.snapshot ()
    let piece = Utf8String.slice 2 5 (ref text)
    let inside = Utf8String.slice 2 4 (ref text)
    let trimmed = Utf8String.trim (ref text)
    let joined = Utf8String.join (ref comma) (ref parts)
    let replaced = Utf8String.replace (ref umlaut) (ref comma) (ref trimmed)
    let repeated = Utf8String.repeat 3 (ref comma)
    let lower = Utf8String.upper (ref trimmed)
    let used = Alloc.since start
    Test.is_true (used.allocs == 6 && used.reallocs == 0 && Maybe.get piece == u8"hé" && Maybe.is_none (ref inside) && trimmed == u8"héllo, wörld" && joined == u8"a,é,,日" && replaced == u8"héllo, w,rld" && repeated == u8",,," && lower == u8"HéLLO, WöRLD")
"#;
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
            assert_eq!(report.results.len(), 4);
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

/// D25: `Utf8String.find` and `rfind` are one call of `Bytes.find_sub` and `Bytes.rfind_sub` on the bytes of their
/// texts, and `split` and `replace` find each match with `Bytes.find_sub` from the end of the one before, so none of
/// them compares bytes in a loop of its own. The searches neither allocate, copy nor trap: functions that promise so may
/// call `find`, `rfind` and `contains`.
#[test]
fn utf8_searches_call_the_byte_searches() {
    let ir = accepts(
        r#"
export def used :: own i64 -> i64
fn used count =
    let text = u8"héllo, wörld"
    let comma = u8","
    let at = Maybe.or (-1) (Utf8String.find (ref comma) (ref text))
    let back = Maybe.or (-1) (Utf8String.rfind (ref comma) (ref text))
    let parts = Utf8String.split (ref comma) (ref text)
    let replaced = Utf8String.replace (ref comma) (ref comma) (ref text)
    at + back + parts.length + replaced.length + count + (if Utf8String.contains (ref comma) (ref text) then 1 else 0)
"#,
    );
    for (function, search) in [
        ("find", ".Bytes.find_sub("),
        ("rfind", ".Bytes.rfind_sub("),
        ("next_match", ".Bytes.find_sub("),
    ] {
        let body = function_body(&ir, &format!("@tz.fn.Utf8String.{function}("));
        assert!(body.contains(search), "{function}\n{body}");
        assert!(!body.contains("icmp eq i8"), "{function}\n{body}");
    }
    for function in ["split", "replace"] {
        let body = function_body(&ir, &format!("@tz.fn.Utf8String.{function}("));
        assert!(
            body.contains("@tz.fn.Utf8String.next_match("),
            "{function}\n{body}"
        );
        assert!(!body.contains("matches_at"), "{function}\n{body}");
    }
    accepts(
        "@no_alloc @no_copy @no_trap @terminates\ndef has :: ref utf8string -> ref utf8string -> bool\nfn has needle text = Utf8String.contains needle text && Maybe.is_some (ref (Utf8String.rfind needle text))\npure def first :: ref utf8string -> ref utf8string -> i64\nfn first needle text = Maybe.or (-1) (Utf8String.find needle text)\nlet text = u8\"abc\"\nlet b = u8\"b\"\nif has (ref b) (ref text) then first (ref b) (ref text) else 0",
    );
}

/// D25: on native and WASM at -O0 and -O3, the searches keep the results that the byte-by-byte searches gave (written
/// out by hand below): the first and last matches, an empty needle at 0 and at the end, the matches of `split` and
/// `replace` from the left that do not overlap, and the characters of several bytes. A text of 4 MiB with a needle of
/// 512 KiB that makes a naive search compare about 10^12 bytes is searched too; no test measures time, the run is the
/// check.
#[test]
fn utf8_searches_keep_their_results_and_finish_on_periodic_texts() {
    let source = r#"
def at :: Maybe<i64> -> i64
fn at result = Maybe.or (-1) result

test "the searches find what the byte-by-byte searches found" =
    let text = u8"héllo, wörld, héllo"
    let hello = u8"héllo"
    let umlaut = u8"ö"
    let empty = u8""
    let missing = u8"x"
    let longer = u8"héllo, wörld, héllo!"
    Test.is_true (at (Utf8String.find (ref hello) (ref text)) == 0 && at (Utf8String.rfind (ref hello) (ref text)) == 16 && at (Utf8String.find (ref umlaut) (ref text)) == 9 && at (Utf8String.rfind (ref umlaut) (ref text)) == 9 && at (Utf8String.find (ref empty) (ref text)) == 0 && at (Utf8String.rfind (ref empty) (ref text)) == 22 && at (Utf8String.find (ref missing) (ref text)) == -1 && at (Utf8String.rfind (ref longer) (ref text)) == -1 && at (Utf8String.find (ref text) (ref text)) == 0 && Utf8String.contains (ref umlaut) (ref text) && !Utf8String.contains (ref longer) (ref text) && at (Utf8String.find (ref empty) (ref empty)) == 0 && at (Utf8String.rfind (ref empty) (ref empty)) == 0)

test "split and replace take the matches from the left that do not overlap" =
    let five = u8"aaaaa"
    let pair = u8"aa"
    let b = u8"b"
    let comma = u8","
    let edges = u8",a,,b,"
    let empty = u8""
    let dash = u8"-"
    let ae = u8"aé"
    let text = u8"héllo héllo"
    let accent = u8"é"
    let plain = u8"e"
    let halves = Utf8String.split (ref pair) (ref five)
    let pieces = Utf8String.split (ref comma) (ref edges)
    let chars = Utf8String.split (ref empty) (ref ae)
    let whole = Utf8String.split (ref text) (ref text)
    let none = Utf8String.split (ref comma) (ref text)
    Test.is_true (halves.length == 3 && halves[0] == u8"" && halves[1] == u8"" && halves[2] == u8"a" && pieces.length == 5 && pieces[0] == u8"" && pieces[1] == u8"a" && pieces[2] == u8"" && pieces[3] == u8"b" && pieces[4] == u8"" && chars.length == 2 && chars[1] == u8"é" && whole.length == 2 && whole[0] == u8"" && whole[1] == u8"" && none.length == 1 && none[0] == text && Utf8String.replace (ref pair) (ref b) (ref five) == u8"bba" && Utf8String.replace (ref empty) (ref dash) (ref ae) == u8"-a-é-" && Utf8String.replace (ref accent) (ref plain) (ref text) == u8"hello hello" && Utf8String.replace (ref comma) (ref dash) (ref text) == text && Utf8String.replace (ref text) (ref empty) (ref text) == u8"")

test "periodic texts take linear time" =
    let n = 4194304
    let m = 524288
    let text = Maybe.get (Utf8String.from_bytes (new [ubyte](n, \index -> if index == n - 1 then 98ubyte else 97ubyte)))
    let needle = Maybe.get (Utf8String.from_bytes (new [ubyte](m, \index -> if index == m - 1 then 98ubyte else 97ubyte)))
    let dense = Maybe.get (Utf8String.from_bytes (new [ubyte](m, \index -> if index == m / 2 then 98ubyte else 97ubyte)))
    let c = u8"c"
    let parts = Utf8String.split (ref dense) (ref text)
    let replaced = Utf8String.replace (ref needle) (ref c) (ref text)
    Test.is_true (at (Utf8String.find (ref needle) (ref text)) == n - m && at (Utf8String.rfind (ref needle) (ref text)) == n - m && !Utf8String.contains (ref dense) (ref text) && at (Utf8String.rfind (ref dense) (ref text)) == -1 && parts.length == 1 && replaced.length == n - m + 1 && replaced[n - m] == 99ubyte)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    wasm_max_memory: (target == Target::Wasm32).then_some(64 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 3);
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

#[test]
fn string_literal_match_word_trie_works_in_utf16_compact_and_wasm() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    let source = r#"
def classify :: ref string -> i64
fn classify text =
    match text with
    | "" -> 0
    | "a" -> 1
    | "ab" -> 2
    | "GET" -> 3
    | "PUT" -> 4
    | "POST" -> 5
    | "HEAD" -> 6
    | "/plaintext" -> 7
    | "/catalog" -> 8
    | "/metrics" -> 9
    | "日本語" -> 10
    | "😀" -> 11
    | "😀a" -> 12
    | "\uD800" -> 13
    | "\uDC00" -> 14
    | "é" -> 15
    | "e\u0301" -> 16
    | "0123456789abcdef" -> 17
    | "0123456789abcdef0" -> 18
    | _ -> -1

test "utf16 and compact strings match exact units including mixed form" =
    // In compact mode, slicing a non-Latin-1 string yields a UTF-16 string carrying ASCII units.
    let wide_host = "あGET"
    let utf16_get = Maybe.get (String.slice 1 4 (ref wide_host))
    let wide_plain = "あ/plaintext"
    let utf16_plain = Maybe.get (String.slice 1 11 (ref wide_plain))
    Test.is_true (classify (ref "") == 0)
    Test.is_true (classify (ref "a") == 1)
    Test.is_true (classify (ref "b") == -1)
    Test.is_true (classify (ref "ab") == 2)
    Test.is_true (classify (ref "GET") == 3)
    Test.is_true (classify (ref utf16_get) == 3)
    Test.is_true (classify (ref "PUT") == 4)
    Test.is_true (classify (ref "GEX") == -1)
    Test.is_true (classify (ref "POST") == 5)
    Test.is_true (classify (ref "HEAD") == 6)
    Test.is_true (classify (ref "/plaintext") == 7)
    Test.is_true (classify (ref utf16_plain) == 7)
    Test.is_true (classify (ref "/plaintexX") == -1)
    Test.is_true (classify (ref "/catalog") == 8)
    Test.is_true (classify (ref "/metrics") == 9)
    Test.is_true (classify (ref "日本語") == 10)
    Test.is_true (classify (ref "日本誤") == -1)
    Test.is_true (classify (ref "😀") == 11)
    Test.is_true (classify (ref "😀a") == 12)
    Test.is_true (classify (ref "😀b") == -1)
    Test.is_true (classify (ref "\uD800") == 13)
    Test.is_true (classify (ref "\uDC00") == 14)
    Test.is_true (classify (ref "é") == 15)
    Test.is_true (classify (ref "e\u0301") == 16)
    Test.is_true (classify (ref "0123456789abcdef") == 17)
    Test.is_true (classify (ref "0123456789abcdeX") == -1)
    Test.is_true (classify (ref "0123456789abcdef0") == 18)
    Test.is_true (classify (ref "0123456789abcdefX") == -1)
"#;
    let module = analyze(source).unwrap();
    // Verify deterministic IR and absence of @tz.string.equal on native and WASM.
    for wasm in [false, true] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, options).unwrap(),
            "deterministic IR (wasm={wasm})"
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        let body = ir
            .split(" @tz.fn.Main.classify(")
            .nth(1)
            .unwrap()
            .split_once("{\n")
            .unwrap()
            .1
            .split("\n}\n")
            .next()
            .unwrap();
        assert!(body.contains("switch i64 "), "{body}");
        assert!(body.contains("load i64, ptr "), "{body}");
        assert!(
            !body.contains("@tz.string.equal"),
            "string match should avoid @tz.string.equal:\n{body}"
        );
    }
    // Run native and WASM at -O0 and -O3.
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
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

/// D27: `String.find`, `rfind`, `contains`, `split` and `replace` use SIMD packed-pair + Two-Way
/// (`<8 x i16>` for UTF-16, `<16 x i8>` for compact Latin-1, `i64` SWAR on scalar WASM) with
/// linear worst-case time, exact boundary behavior across lane widths, mixed UTF-16/Latin-1 forms,
/// surrogate pairs, and `const def` evaluation.
#[test]
fn utf16_and_compact_simd_string_search_boundaries() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    // Private primitives are restricted to std String and Regex.
    rejects(
        "let a = \"a\"\nlet b = \"ba\"\nString.__find_from 0 (ref a) (ref b)",
        "E1022",
    );
    rejects(
        "let a = \"a\"\nlet b = \"ba\"\nString.__rfind (ref a) (ref b)",
        "E1022",
    );
    // Effect promises and `pure` hold on `String.find`, `rfind`, `contains`.
    accepts(
        "@no_alloc @no_copy @no_trap @terminates\n\
         pure def has_both :: ref string -> ref string -> bool\n\
         fn has_both needle text = String.contains needle text && Maybe.is_some (ref (String.rfind needle text))\n\
         let text = \"Tsuzuri\"\nlet needle = \"zu\"\n\
         if has_both (ref needle) (ref text) then 1 else 0",
    );

    let source = r#"
def at :: Maybe<i64> -> i64
fn at result = Maybe.or (-1) result

export def probe_find :: ref string -> ref string -> i64
fn probe_find needle text = at (String.find needle text) + at (String.rfind needle text)

def naive_find :: ref string -> ref string -> i64
fn naive_find needle text =
    let mut i = 0
    let mut res = -1
    while i <= text.length - needle.length && res < 0 do
        let mut j = 0
        while j < needle.length && needle[j] == text[i + j] do j = j + 1
        if j == needle.length then res = i
        i = i + 1
    res

def naive_rfind :: ref string -> ref string -> i64
fn naive_rfind needle text =
    let mut i = text.length - needle.length
    let mut res = -1
    while i >= 0 && res < 0 do
        let mut j = 0
        while j < needle.length && needle[j] == text[i + j] do j = j + 1
        if j == needle.length then res = i
        i = i - 1
    res

test "SIMD lane boundaries 0..64 for ASCII, Japanese, and surrogate pairs" =
    let mut ok = true
    for len in [0, 1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64] do
        let base_ascii = String.repeat len (ref "a")
        let base_jp = String.repeat len (ref "あ")
        let mut pos = 0
        while pos <= len do
            let left_a = Maybe.get (String.slice 0 pos (ref base_ascii))
            let right_a = Maybe.get (String.slice pos len (ref base_ascii))
            for needle in ["", "X", "XY", "XYZ", "XaaY"] do
                let hay = strdup (ref left_a) + strdup (ref needle) + strdup (ref right_a)
                let ef = naive_find (ref needle) (ref hay)
                let er = naive_rfind (ref needle) (ref hay)
                if at (String.find (ref needle) (ref hay)) != ef then ok = false
                if at (String.rfind (ref needle) (ref hay)) != er then ok = false
                if String.contains (ref needle) (ref hay) != (ef >= 0) then ok = false
            let left_j = Maybe.get (String.slice 0 pos (ref base_jp))
            let right_j = Maybe.get (String.slice pos len (ref base_jp))
            for needle in ["", "猫", "吾輩", "😀", "猫あ😀"] do
                let hay = strdup (ref left_j) + strdup (ref needle) + strdup (ref right_j)
                let ef = naive_find (ref needle) (ref hay)
                let er = naive_rfind (ref needle) (ref hay)
                if at (String.find (ref needle) (ref hay)) != ef then ok = false
                if at (String.rfind (ref needle) (ref hay)) != er then ok = false
                if String.contains (ref needle) (ref hay) != (ef >= 0) then ok = false
            pos = pos + (if len > 17 then 7 else 1)
    Test.is_true ok

test "mixed UTF-16 and compact Latin-1 forms, overlapping needles, and replace/split" =
    let wide_src = "あ0123456789abcdef0123456789abcdefneedle0123456789abcdefあ"
    let utf16_ascii_hay = Maybe.get (String.slice 1 (wide_src.length - 1) (ref wide_src))
    let latin1_hay = "0123456789abcdef0123456789abcdefneedle0123456789abcdef"
    let wide_needle_src = "あneedleあ"
    let utf16_ascii_needle = Maybe.get (String.slice 1 7 (ref wide_needle_src))
    let latin1_needle = "needle"
    let wide_needle = "吾輩"
    let single_wide_src = "あnあ"
    let utf16_single_n = Maybe.get (String.slice 1 2 (ref single_wide_src))
    let latin1_single_n = "n"
    let mut ok = true
    // All 4 combinations of (needle form, haystack form) agree.
    ok = ok && at (String.find (ref latin1_needle) (ref latin1_hay)) == 32
    ok = ok && at (String.find (ref utf16_ascii_needle) (ref latin1_hay)) == 32
    ok = ok && at (String.find (ref latin1_needle) (ref utf16_ascii_hay)) == 32
    ok = ok && at (String.find (ref utf16_ascii_needle) (ref utf16_ascii_hay)) == 32
    ok = ok && at (String.rfind (ref latin1_needle) (ref latin1_hay)) == 32
    ok = ok && at (String.rfind (ref utf16_ascii_needle) (ref latin1_hay)) == 32
    ok = ok && at (String.rfind (ref latin1_needle) (ref utf16_ascii_hay)) == 32
    ok = ok && at (String.rfind (ref utf16_ascii_needle) (ref utf16_ascii_hay)) == 32
    ok = ok && at (String.find (ref utf16_single_n) (ref latin1_hay)) == 32
    ok = ok && at (String.find (ref latin1_single_n) (ref utf16_ascii_hay)) == 32
    ok = ok && at (String.rfind (ref utf16_single_n) (ref latin1_hay)) == 32
    ok = ok && at (String.rfind (ref latin1_single_n) (ref utf16_ascii_hay)) == 32
    // Non-Latin-1 needle cannot occur in Latin-1 haystack.
    ok = ok && at (String.find (ref wide_needle) (ref latin1_hay)) == -1
    ok = ok && at (String.rfind (ref wide_needle) (ref latin1_hay)) == -1
    ok = ok && !String.contains (ref wide_needle) (ref latin1_hay)
    // Overlapping needles, empty needle, needle longer than haystack.
    let five = "aaaaa"
    let two = "aa"
    let aba = "aba"
    let abababa = "abababa"
    let long_needle = "aaaaaaaa"
    ok = ok && at (String.find (ref two) (ref five)) == 0
    ok = ok && at (String.rfind (ref two) (ref five)) == 3
    ok = ok && at (String.find (ref aba) (ref abababa)) == 0
    ok = ok && at (String.rfind (ref aba) (ref abababa)) == 4
    ok = ok && at (String.find (ref long_needle) (ref five)) == -1
    ok = ok && at (String.rfind (ref long_needle) (ref five)) == -1
    ok = ok && String.replace (ref two) (ref "X") (ref five) == "XXa"
    ok = ok && String.replace (ref "") (ref "-") (ref "ab") == "-a-b-"
    ok = ok && String.replace (ref "missing") (ref "X") (ref five) == "aaaaa"
    let parts = String.split (ref two) (ref five)
    ok = ok && parts.length == 3 && parts[0] == "" && parts[1] == "" && parts[2] == "a"
    Test.is_true ok

test "periodic UTF-16 input takes linear time" =
    let n = 1048576
    let m = 131072
    let hay = String.of_u16 (new [i16u](n, \index -> if index == n - 1 then 0x3044i16u else 0x3042i16u))
    let needle = String.of_u16 (new [i16u](m, \index -> if index == m - 1 then 0x3044i16u else 0x3042i16u))
    let missing = String.of_u16 (new [i16u](m, \index -> if index == m / 2 then 0x3044i16u else 0x3042i16u))
    Test.is_true (at (String.find (ref needle) (ref hay)) == n - m && at (String.rfind (ref needle) (ref hay)) == n - m && at (String.find (ref missing) (ref hay)) == -1 && at (String.rfind (ref missing) (ref hay)) == -1)
"#;

    let module = analyze(source).unwrap();
    // Verify vector IR emission (both <8 x i16> & <16 x i8> with SIMD, i64 SWAR on scalar WASM).
    for (wasm, simd, has_v8i16, has_v16i8) in [
        (false, false, true, true),
        (true, false, false, false),
        (true, true, true, true),
    ] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128: simd,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        assert_eq!(ir, llvm::emit_with_options(&module, options).unwrap());
        let find_ir = function_body(&ir, "@tz.builtin.String.__find_from(");
        assert_eq!(
            find_ir.contains("<8 x i16>"),
            has_v8i16,
            "wasm={wasm} simd={simd}"
        );
        assert_eq!(
            find_ir.contains("<16 x i8>"),
            has_v16i8,
            "wasm={wasm} simd={simd}"
        );
    }

    // Run on native and WASM at -O0 and -O3.
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    wasm_max_memory: (target == Target::Wasm32).then_some(64 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 3);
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

/// PR30: converting `utf8string` to `string` (`String.from_utf8`, `str`, `Display.display`, `Display.quoted`)
/// calls `@tz.string.from_valid_utf8` without re-validating UTF-8 structure, and `Os.decode`, `Os.split_names`,
/// `IO.try_gets`, and `Cbor.decode` use `String.__try_from_utf8_slice` (`@tz.string.try_from_utf8`) with zero
/// intermediate `[ubyte]` / `utf8string` allocations and a single UTF-8 pass.
#[test]
fn validated_utf8_fast_decode_and_single_pass_std_boundaries() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    rejects(
        "let b: [ubyte] = [97]\nString.__try_from_utf8_slice (ref b)",
        "E1022",
    );
    rejects(
        "let b: [ubyte] = [97]\nString.__try_from_utf8_owned b",
        "E1022",
    );

    let ir_probe = accepts(
        r#"
export def convert_all :: ref utf8string -> ref [ubyte] -> i64
fn convert_all text raw =
    let a = String.from_utf8 text
    let b = Display.display text
    let q = Display.display (ref [Utf8String.clone text])
    let c = str (Utf8String.clone text)
    let d = match Os.decode (Array.copy raw) with
        | Result.Ok s -> s.length
        | Result.Error _ -> -1
    let e = match Os.split_names raw with
        | Result.Ok items -> items.length
        | Result.Error _ -> -1
    let f = match Cbor.decode raw with
        | Result.Ok _ -> 1
        | Result.Error err -> err.offset
    let _g = File.reads "notes.txt"
    a.length + b.length + q.length + c.length + d + e + f
"#,
    );
    for helper in [
        "@tz.builtin.String.from_utf8(",
        "@tz.builtin.display.utf8string(",
        "@tz.builtin.str.utf8string(",
        "@tz.builtin.display_quoted.utf8string(",
    ] {
        let body = function_body(&ir_probe, helper);
        assert!(
            body.contains("@tz.string.from_valid_utf8("),
            "{helper}\n{body}"
        );
        assert!(
            !body.contains("@tz.string.from_utf8("),
            "{helper} should not re-validate:\n{body}"
        );
    }
    for std_fn in [
        "@tz.fn.Os.decode(",
        "@tz.fn.Os.split_names(",
        "@tz.fn.Cbor.value_at(",
    ] {
        let body = function_body(&ir_probe, std_fn);
        assert!(
            body.contains(".String.__try_from_utf8_slice("),
            "{std_fn}\n{body}"
        );
        assert!(
            !body.contains("Utf8String.from_bytes"),
            "{std_fn} should not build intermediate utf8string:\n{body}"
        );
    }
    {
        let file_text_of = function_body(&ir_probe, "@tz.fn.File.text_of(");
        assert!(
            file_text_of.contains(".String.__try_from_utf8_owned("),
            "File.text_of must call String.__try_from_utf8_owned:\n{file_text_of}"
        );
        assert!(
            !file_text_of.contains("@tz.fn.Os.decode(")
                && !file_text_of.contains(".String.__try_from_utf8_slice("),
            "File.text_of must not call Os.decode or __try_from_utf8_slice:\n{file_text_of}"
        );
        let owned_rt = function_body(&ir_probe, "@tz.string.try_from_utf8.owned(");
        let adopt_block = owned_rt
            .split("\nadopt:\n")
            .nth(1)
            .and_then(|rest| rest.split("\ntranscode:\n").next())
            .expect("owned runtime must have adopt branch");
        let fits_pos = adopt_block
            .find("call void @tz.string.latin1_fits(i64 %units)")
            .expect("adopt branch must call @tz.string.latin1_fits before returning");
        let ret_pos = adopt_block
            .find("ret %tz.string ")
            .expect("adopt branch must return %tz.string");
        assert!(fits_pos < ret_pos, "{adopt_block}");
    }
    // PM27: a program using only `File.reads` assembles `@tz.string.try_from_utf8.owned` and its
    // UTF helpers deterministically with zero duplicate declarations on native (including the CPU
    // dispatch runtime via `emit_native_build`) and wasm32.
    {
        let reads_only_source = "def main :: unit -> i32 = \\() ->\n    let! r = File.reads \"a.txt\"\n    match r with\n    | Result.Ok s -> s.length as i32\n    | Result.Error _ -> 1i32\n";
        let reads_only = tsuzuri::analyze(reads_only_source).unwrap();
        for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
            let opts = EmitOptions {
                entry: Entry::Console,
                wasm,
                wasm_simd128,
                debug_output: false,
                runtime_objects: false,
                allocator: Allocator::System,
                f16: F16Path::Soft,
            };
            let ir = tsuzuri::llvm::emit_with_options(&reads_only, opts).unwrap();
            assert_eq!(
                ir,
                tsuzuri::llvm::emit_with_options(&reads_only, opts).unwrap()
            );
            assert!(
                tsuzuri::llvm::duplicate_declarations(&ir).is_empty(),
                "wasm={wasm} simd={wasm_simd128}"
            );
            assert_eq!(
                ir.matches("define internal %tz.string @tz.string.try_from_utf8.owned(")
                    .count(),
                1
            );
            assert_eq!(
                ir.matches("define internal { i64, i32 } @tz.string.utf8_scan(")
                    .count(),
                1
            );
            assert_eq!(
                ir.matches("define internal %tz.string @tz.string.try_from_utf8.utf16(")
                    .count(),
                1
            );
            assert_eq!(
                ir.matches("define internal void @tz.string.latin1_fits(")
                    .count(),
                1
            );
        }
        let trap_sources: Vec<_> = std::iter::once(tsuzuri::trap::TrapSource {
            path: "Main.tz",
            text: reads_only_source,
        })
        .chain(
            tsuzuri::stdlib::SOURCES
                .iter()
                .map(|(path, text)| tsuzuri::trap::TrapSource { path, text }),
        )
        .collect();
        let native_opts = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let native_ir =
            tsuzuri::llvm::emit_native_build(&reads_only, native_opts, &trap_sources, None, false)
                .unwrap()
                .ir;
        assert_eq!(
            native_ir,
            tsuzuri::llvm::emit_native_build(&reads_only, native_opts, &trap_sources, None, false)
                .unwrap()
                .ir
        );
        assert!(tsuzuri::llvm::duplicate_declarations(&native_ir).is_empty());
        assert!(
            native_ir.contains("declare i64 @tsuzuri_cpu_utf8_to_utf16("),
            "File.reads-only native build must include CPU UTF dispatch runtime"
        );
        assert!(
            native_ir.contains("define internal %tz.string @tz.string.try_from_utf8.portable("),
            "File.reads-only native build must rename portable try_from_utf8 under CPU dispatch"
        );
        assert_eq!(
            native_ir
                .matches("define internal %tz.string @tz.string.try_from_utf8.owned(")
                .count(),
            1
        );
    }

    let source = r#"
def eq :: own i64 -> own i64 -> unit
fn eq a b = Test.equal (ref a) (ref b)

test "from_valid_utf8 handles multi-epoch ASCII, Latin-1, CJK, emoji, and mixed strings" =
    let cbor_ok =
        match Cbor.decode (ref [0x65ubyte, 0x63ubyte, 0x61ubyte, 0x66ubyte, 0xC3ubyte, 0xA9ubyte]) with
        | Result.Ok (Json.Text s) -> s
        | _ -> ""
    let ascii = Utf8String.repeat 300 (ref u8"0123456789abcdef")
    let latin1 = Utf8String.repeat 250 (ref u8"café_äöüß")
    let cjk = Utf8String.repeat 200 (ref u8"日本語テキスト")
    let emoji = Utf8String.repeat 200 (ref u8"😀🎉🚀🔥")
    let mixed = Utf8String.repeat 220 (ref u8"A\0Ω😀中z\n")
    let empty = u8""
    let mut ok = cbor_ok == "café"
    ok = ok && String.from_utf8 (ref empty) == ""
    ok = ok && String.from_utf8 (ref ascii) == String.repeat 300 (ref "0123456789abcdef")
    ok = ok && String.from_utf8 (ref latin1) == String.repeat 250 (ref "café_äöüß")
    ok = ok && String.from_utf8 (ref cjk) == String.repeat 200 (ref "日本語テキスト")
    ok = ok && String.from_utf8 (ref emoji) == String.repeat 200 (ref "😀🎉🚀🔥")
    ok = ok && String.from_utf8 (ref mixed) == String.repeat 220 (ref "A\0Ω😀中z\n")
    ok = ok && Display.display (ref mixed) == String.from_utf8 (ref mixed)
    ok = ok && str (Utf8String.clone (ref latin1)) == String.from_utf8 (ref latin1)
    Test.is_true ok

test "Os.decode and Os.split_names eliminate intermediate allocations and preserve errors" =
    let bad_src: [ubyte] = [0x68, 0xED, 0xA0, 0x80]
    let bad = Array.copy (ref bad_src)
    let s0 = Alloc.snapshot ()
    let bad_res = Os.decode bad
    let bad_stats = Alloc.since s0
    eq 0 bad_stats.allocs
    eq 1 bad_stats.frees
    Test.is_true (match bad_res with | Result.Error e -> e.code == 0i32 && (match e.kind with | Os.InvalidEncoding -> true | _ -> false) | _ -> false)

    let good_src: [ubyte] = [0x63, 0x61, 0x66, 0xC3, 0xA9]
    let good = Array.copy (ref good_src)
    let s1 = Alloc.snapshot ()
    let good_res = Os.decode good
    let good_stats = Alloc.since s1
    // Short Latin-1 ("café", 4 bytes): 0 heap allocs with PM16 inline SSO on 64-bit, 1 on wasm32.
    Test.is_true (good_stats.allocs <= 1)
    eq 1 good_stats.frees
    Test.is_true (match good_res with | Result.Ok s -> s == "café" | _ -> false)

    // Heap-sized ASCII (>= 16 bytes): exactly 1 final string alloc and 0 intermediate buffers on every target.
    let long_src: [ubyte] = [0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x6B, 0x6C, 0x6D, 0x6E, 0x6F, 0x70]
    let long_owned = Array.copy (ref long_src)
    let s1b = Alloc.snapshot ()
    let long_res = Os.decode long_owned
    let long_stats = Alloc.since s1b
    eq 1 long_stats.allocs
    eq 1 long_stats.frees
    Test.is_true (match long_res with | Result.Ok s -> s == "abcdefghijklmnop" | _ -> false)

    let names_raw: [ubyte] = [0x61, 0x00, 0x00, 0xE6, 0x97, 0xA5, 0x00]
    let s2 = Alloc.snapshot ()
    let split_ok = Os.split_names (ref names_raw)
    let split_stats = Alloc.since s2
    // 1 Vec/Array backing buffer + "日" + optional heap "a" (0 with PM16 SSO on 64-bit, 1 on wasm32); "" allocates 0.
    Test.is_true (split_stats.allocs == 2 || split_stats.allocs == 3)
    eq 0 split_stats.reallocs
    Test.is_true (match split_ok with | Result.Ok arr -> arr.length == 3 && arr[0] == "a" && arr[1] == "" && arr[2] == "日" | _ -> false)

    let bad_names: [ubyte] = [0x61, 0x00, 0xC0, 0xAF, 0x00]
    let split_err = Os.split_names (ref bad_names)
    Test.is_true (match split_err with | Result.Error e -> (match e.kind with | Os.InvalidEncoding -> true | _ -> false) | _ -> false)

test "Cbor.decode text strings allocate once on valid UTF-8 and zero on invalid UTF-8 with exact start offset" =
    // Top-level invalid 4-byte text (0x64 "a" + surrogate) at offset 0 allocates 0!
    let top_bad: [ubyte] = [0x64, 0x61, 0xED, 0xA0, 0x80]
    let s_top = Alloc.snapshot ()
    let top_res = Cbor.decode (ref top_bad)
    let top_stats = Alloc.since s_top
    eq 0 top_stats.allocs
    Test.is_true (match top_res with | Result.Error e -> e.offset == 0 && (match e.kind with | Json.InvalidUtf8 -> true | _ -> false) | _ -> false)

    // Array of 2 elements: empty text (0x60) at offset 1, invalid 3-byte surrogate (0x63 ED A0 80) at offset 2.
    // Allocates only the outer array Vec + boxed Json.Text "" (2), and 0 for the invalid text string!
    let bad_cbor: [ubyte] = [0x82, 0x60, 0x63, 0xED, 0xA0, 0x80]
    let s0 = Alloc.snapshot ()
    let bad_res = Cbor.decode (ref bad_cbor)
    let bad_stats = Alloc.since s0
    eq 2 bad_stats.allocs
    Test.is_true (match bad_res with | Result.Error e -> e.offset == 2 && (match e.kind with | Json.InvalidUtf8 -> true | _ -> false) | _ -> false)

    // Single valid text string: 0x66 "aé日" (1 + 2 + 3 = 6 bytes): 1 final string + 1 Json.Value box, 0 intermediate buffers.
    let good_cbor: [ubyte] = [0x66, 0x61, 0xC3, 0xA9, 0xE6, 0x97, 0xA5]
    let s1 = Alloc.snapshot ()
    let good_res = Cbor.decode (ref good_cbor)
    let good_stats = Alloc.since s1
    eq 2 good_stats.allocs
    eq 0 good_stats.reallocs
    Test.is_true (match good_res with | Result.Ok (Json.Text s) -> s == "aé日" | _ -> false)
"#;

    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128: wasm,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        assert_eq!(ir, llvm::emit_with_options(&module, options).unwrap());
    }
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    wasm_max_memory: (target == Target::Wasm32).then_some(64 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 3);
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

/// D32: `Utf8String.Error`, `valid_up_to`, zero-copy `try_borrow` and `validate`, WHATWG/Unicode D93b
/// `from_slice_lossy` and `String.from_utf8_lossy`, and 4-byte `StreamDecoder` (`decode_step`, `push_lossy`,
/// `finish_lossy`).
#[test]
fn utf8_error_offset_zero_copy_borrow_lossy_and_streaming() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    for (bad, code) in [
        // Private primitives rejected outside std Utf8String
        (
            "let b = \"hi\"B\nUtf8String.__validate_detail 0 2 (ref b)",
            "E1022",
        ),
        (
            "let b = \"hi\"B\nUtf8String.__borrow_valid_bytes 0 2 (ref b)",
            "E1022",
        ),
        // StreamDecoder is opaque (E1022)
        (
            "let d = Utf8String.StreamDecoder { packed: 99i32u }\nd",
            "E1022",
        ),
        ("let d = Utf8String.decoder ()\nd.packed", "E1022"),
        // E1013 borrow escape from local buffer via try_borrow, validate, and decode_step
        (
            "def f :: unit -> Maybe<ref utf8string>\nfn f _u =\n    let b: [ubyte] = [0x61, 0x62]\n    Utf8String.try_borrow (ref b)",
            "E1013",
        ),
        (
            "def f :: unit -> Result<ref utf8string, Utf8String.Error>\nfn f _u =\n    let b: [ubyte] = [0x61, 0x62]\n    Utf8String.validate (ref b)",
            "E1013",
        ),
        (
            "def f { r } :: ref { r } [ubyte] -> Utf8String.StreamStep { r }\nfn f _outer =\n    let b: [ubyte] = [0x61]\n    Utf8String.decode_step false (ref b) (Utf8String.decoder ())",
            "E1013",
        ),
        // E1014 mutation while borrowed view is live
        (
            "let mut b: [ubyte] = [0x61, 0x62]\nlet r = Utf8String.validate (ref b)\nb = [0x63]\nmatch r with | Result.Ok s -> s.length | Result.Error e -> e.valid_up_to",
            "E1014",
        ),
        (
            "let mut b: [ubyte] = [0x61, 0x62]\nlet m = Utf8String.try_borrow (ref b)\nArray.write 0 0x63ubyte (ref mut b)\nmatch m with | Maybe.Some s -> s.length | Maybe.None -> 0",
            "E1014",
        ),
        (
            "let mut b: [ubyte] = [0x61, 0x62]\nlet st = Utf8String.decode_step false (ref b) (Utf8String.decoder ())\nb = [0x63]\nst.valid.length",
            "E1014",
        ),
        // Lossy constructors allocate, so @no_alloc rejects them
        (
            "@no_alloc\ndef f :: ref [ubyte] -> utf8string\nfn f b = Utf8String.from_slice_lossy b\n0",
            "E1031",
        ),
        (
            "@no_alloc\ndef f :: ref [ubyte] -> string\nfn f b = String.from_utf8_lossy b\n0",
            "E1031",
        ),
    ] {
        rejects(bad, code);
    }

    // Zero-alloc / no-copy / no-trap / terminates / pure contracts hold on all non-allocating APIs!
    accepts(
        r#"
@no_alloc @no_copy @no_trap @terminates
pure def inspect_all :: ref [ubyte] -> i64
fn inspect_all bytes =
    let up = Utf8String.valid_up_to bytes
    let n1 = match Utf8String.try_borrow bytes with | Maybe.Some s -> s.length | Maybe.None -> -1
    let n2 = match Utf8String.validate bytes with | Result.Ok s -> s.length | Result.Error e -> e.valid_up_to
    let dec = Utf8String.decoder ()
    let step = Utf8String.decode_step false bytes dec
    let pend = if Utf8String.has_pending step.decoder then 1 else 0
    up + n1 + n2 + step.valid.length + pend
let sample = "hello"B
inspect_all (ref sample)
"#,
    );

    let source = r#"
const CONST_UP_TO_DIRECT: i64 = Utf8String.valid_up_to [0x61ubyte, 0xFFubyte]
const CONST_UP_TO_PIPED: i64 = [0x61ubyte, 0x62ubyte, 0xE6ubyte, 0x97ubyte] |> Utf8String.valid_up_to
const CONST_U8_LOSSY: utf8string = Utf8String.from_slice_lossy [0xE4ubyte, 0xB8ubyte, 0x41ubyte]
const CONST_STR_LOSSY: string = String.from_utf8_lossy [0xEDubyte, 0xA0ubyte, 0x80ubyte]

const def const_fn_lossy :: [ubyte] -> (i64 * utf8string * string)
fn const_fn_lossy bytes =
    (Utf8String.valid_up_to (ref bytes), Utf8String.from_slice_lossy (ref bytes), String.from_utf8_lossy (ref bytes))

const CONST_FN_RES: (i64 * utf8string * string) = const_fn_lossy [0xE0ubyte, 0x80ubyte, 0x7Aubyte]

// Helper returning zero-copy Result<ref utf8string, Error> of a subslice across stack frames!
def validate_subslice :: own i64 -> own i64 -> ref [ubyte] -> Result<ref utf8string, Utf8String.Error>
fn validate_subslice first last packet =
    Utf8String.validate (ref packet[first ..< last])

def try_borrow_subslice :: own i64 -> own i64 -> ref [ubyte] -> Maybe<ref utf8string>
fn try_borrow_subslice first last packet =
    Utf8String.try_borrow (ref packet[first ..< last])

def eq :: own i64 -> own i64 -> unit
fn eq a b = Test.equal (ref a) (ref b)

def stream_via_step :: ref [ubyte] -> own i64 -> (utf8string * bool * i64)
fn stream_via_step data width =
    let mut dec = Utf8String.decoder ()
    let mut had_err = false
    let mut step_allocs = 0
    let mut out: Vec<ubyte> = Vec.with_cap 16
    let mut offset = 0
    let mut finished = false
    while !finished do
        let next = if offset + width < data.length then offset + width else data.length
        let eof = next == data.length
        let chunk = ref data[offset ..< next]
        let mut pos = 0
        while true do
            let rem = ref chunk[pos ..< chunk.length]
            if rem.length == 0 && (!eof || !(Utf8String.has_pending dec)) then
                break
            let snap = Alloc.snapshot ()
            let step = Utf8String.decode_step eof rem dec
            let used = Alloc.since snap
            step_allocs = step_allocs + used.allocs
            dec = step.decoder
            if step.malformed then had_err = true
            match step.prefix with
            | Maybe.Some ch ->
                let s = str ch
                let u8s = Utf8String.of_str (ref s)
                Vec.extend_slice (Utf8String.as_bytes (ref u8s)) (ref mut out)
            | Maybe.None -> ()
            if step.valid.length > 0 then
                Vec.extend_slice (Utf8String.as_bytes step.valid) (ref mut out)
            pos = pos + step.consumed
            if pos == chunk.length && (!eof || !(Utf8String.has_pending dec)) then
                break
        offset = next
        if eof then finished = true
    (Maybe.get (Utf8String.from_bytes (Vec.to_array out)), had_err, step_allocs)

test "const evaluation, valid_up_to, and error_len distinguish incomplete EOF from maximal subparts" =
    eq 1 CONST_UP_TO_DIRECT
    eq 2 CONST_UP_TO_PIPED
    eq 1 (Utf8String.valid_up_to [0x61ubyte, 0xE4ubyte, 0xB8ubyte, 0x41ubyte])
    Test.is_true (CONST_U8_LOSSY == u8"\u{FFFD}A")
    Test.is_true (CONST_STR_LOSSY == "\u{FFFD}\u{FFFD}\u{FFFD}")
    match CONST_FN_RES with
    | (u, u8s, s16) ->
        eq 0 u
        Test.is_true (u8s == u8"\u{FFFD}\u{FFFD}z" && s16 == "\u{FFFD}\u{FFFD}z")

    // Parallel.map_ref lending descriptor `ref utf8string` on both Native and WASM:
    let words = [u8"hello", u8"日本語", u8""]
    let mapped = Parallel.map_ref (\s -> s.length) (ref words)
    eq 3 mapped.length
    eq 5 mapped[0]
    eq 9 mapped[1]
    eq 0 mapped[2]

    // UTF-8 interpolation `u8$"..."` with owned, borrowed, and padded `utf8string` holes:
    let interp_owned = u8"日本語"
    let raw_view_bytes = "view"B
    let interp_borrowed = Maybe.get (Utf8String.try_borrow (ref raw_view_bytes))
    let interp = u8$"[{interp_owned}|{interp_borrowed}|{interp_owned:*>5}]"
    Test.is_true (interp == u8"[日本語|view|**日本語]")

    // `match ref mut` with `when` guard on `utf8string` payload (single-arm and multi-alternative):
    let mut m_hit: Maybe<utf8string> = Maybe.Some u8"hello"
    match ref mut m_hit with
    | Maybe.Some s when Utf8String.len s == 5 -> deref s = u8"updated"
    | _ -> ()
    Test.is_true (m_hit == Maybe.Some u8"updated")

    let mut m_miss: Maybe<utf8string> = Maybe.Some u8"hi"
    match ref mut m_miss with
    | Maybe.Some s when s.length > 10 -> deref s = u8"bad"
    | _ -> ()
    Test.is_true (m_miss == Maybe.Some u8"hi")

    let mut r_or: Result<utf8string, utf8string> = Result.Error u8"err!"
    match ref mut r_or with
    | (Result.Ok s | Result.Error s) when s.length == 4 -> deref s = u8"fixed"
    | _ -> ()
    Test.is_true (r_or == Result.Error u8"fixed")

    // Multi-byte valid sequences cut at 1B, 2B, 3B across SIMD window boundaries (0, 15, 16, 31, 32, 64):
    let emoji4: [ubyte] = [0xF0, 0x9F, 0x98, 0x80]
    for pad in [0, 1, 15, 16, 31, 32, 33, 64] do
        for cut in [1, 2, 3] do
            let buf = new [ubyte](pad + cut, \i -> if i < pad then 0x61ubyte else emoji4[i - pad])
            eq pad (Utf8String.valid_up_to (ref buf))
            match Utf8String.validate (ref buf) with
            | Result.Ok _ -> Test.is_true false
            | Result.Error e ->
                eq pad e.valid_up_to
                Test.is_true (Maybe.is_none (ref e.error_len))
        // Definite invalid maximal subparts of length 1, 2, 3 followed by 'Z':
        let bad1 = new [ubyte](pad + 3, \i -> if i < pad then 0x61ubyte elif i == pad then 0xE0ubyte elif i == pad + 1 then 0x80ubyte else 0x5Aubyte)
        let bad2 = new [ubyte](pad + 3, \i -> if i < pad then 0x61ubyte elif i == pad then 0xE4ubyte elif i == pad + 1 then 0xB8ubyte else 0x5Aubyte)
        let bad3 = new [ubyte](pad + 4, \i -> if i < pad then 0x61ubyte elif i == pad then 0xF0ubyte elif i == pad + 1 then 0x9Fubyte elif i == pad + 2 then 0x98ubyte else 0x5Aubyte)
        match Utf8String.validate (ref bad1) with
        | Result.Error e ->
            eq pad e.valid_up_to
            eq 1 (Maybe.or (-1) e.error_len)
        | _ -> Test.is_true false
        match Utf8String.validate (ref bad2) with
        | Result.Error e ->
            eq pad e.valid_up_to
            eq 2 (Maybe.or (-1) e.error_len)
        | _ -> Test.is_true false
        match Utf8String.validate (ref bad3) with
        | Result.Error e ->
            eq pad e.valid_up_to
            eq 3 (Maybe.or (-1) e.error_len)
        | _ -> Test.is_true false

test "zero-copy validate and try_borrow allocate zero bytes and cross stack frames safely" =
    let raw = "prefix:{\"k\":42}:suffix"B
    let packet = Array.copy (ref raw)
    let bad_pkt: [ubyte] = [0xFF, 0x61]
    let snap = Alloc.snapshot ()
    let v1 = validate_subslice 7 15 (ref packet)
    let b1 = try_borrow_subslice 0 6 (ref packet)
    let v_bad = validate_subslice 0 2 (ref bad_pkt)
    let used = Alloc.since snap
    eq 0 used.allocs
    eq 0 used.frees
    Test.is_true (Result.is_err (ref v_bad))
    match (v1, b1) with
    | (Result.Ok json_view, Maybe.Some head_view) ->
        Test.is_true (head_view == u8"prefix" && json_view == u8"{\"k\":42}")
        let parsed = Result.get (Json.parse json_view)
        let dumped = Json.to_utf8 (ref parsed)
        Test.is_true (String.from_utf8 (ref dumped) == "{\"k\":42}")
    | _ -> Test.is_true false

test "WHATWG D93b lossy replacement and chunked StreamDecoder agree at 1B, 3B, 7B, and 16B steps" =
    let c1: [ubyte] = [0xE0, 0x80]
    let c2: [ubyte] = [0xED, 0xA0, 0x80]
    let c3: [ubyte] = [0xE4, 0xB8, 0x41]
    let c4: [ubyte] = [0xF0, 0x9F, 0x98, 0x41]
    let c5: [ubyte] = [0xF4, 0x90, 0x80, 0x80]
    Test.is_true (String.from_utf8_lossy (ref c1) == "\u{FFFD}\u{FFFD}")
    Test.is_true (String.from_utf8_lossy (ref c2) == "\u{FFFD}\u{FFFD}\u{FFFD}")
    Test.is_true (String.from_utf8_lossy (ref c3) == "\u{FFFD}A")
    Test.is_true (String.from_utf8_lossy (ref c4) == "\u{FFFD}A")
    Test.is_true (String.from_utf8_lossy (ref c5) == "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}")
    Test.is_true (Utf8String.from_slice_lossy (ref c2) == u8"\u{FFFD}\u{FFFD}\u{FFFD}")

    // Mixed valid + invalid corpus and valid-only corpus across 1B, 3B, 7B, 16B chunk boundaries:
    let pat = u8"abcé日本語😀!"
    let valid_corpus = Utf8String.to_bytes (Utf8String.repeat 15 (ref pat))
    let mixed_corpus: [ubyte] = [
        0x61, 0xC3, 0xA9, 0xE6, 0x97, 0xA5, 0xF0, 0x9F, 0x98, 0x80,
        0xE0, 0x80, 0xED, 0xA0, 0x80, 0xE4, 0xB8, 0x41, 0xF0, 0x9F, 0x98, 0x42,
        0xC0, 0xAF, 0xFF, 0x6F, 0x6B, 0xF0, 0x9F
    ]
    for width in [1, 3, 7, 16] do
        match stream_via_step (ref valid_corpus) width with
        | (text, had_err, step_allocs) ->
            eq 0 step_allocs
            Test.is_true (!had_err && text == Utf8String.from_slice_lossy (ref valid_corpus))
        match stream_via_step (ref mixed_corpus) width with
        | (text, had_err, step_allocs) ->
            eq 0 step_allocs
            Test.is_true (had_err && text == Utf8String.from_slice_lossy (ref mixed_corpus))
            Test.is_true (String.from_utf8 (ref text) == String.from_utf8_lossy (ref mixed_corpus))
"#;

    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128: wasm,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        assert_eq!(ir, llvm::emit_with_options(&module, options).unwrap());
    }
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    wasm_max_memory: (target == Target::Wasm32).then_some(64 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 3);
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

#[test]
fn utf8string_anchor_read_and_parallel_map_ref_descriptor_regression() {
    let source = r#"
test "Anchor.read, Anchor.read_shared, RwMutex.with_read, and Parallel.map_ref lend ref utf8string descriptors" =
    let owned = Anchor.create u8"日本語!"
    let tok = Anchor.token (ref owned)
    let r1 = Anchor.read (\(s: ref utf8string) -> s.length + ((Utf8String.as_bytes s)[0] as i64)) tok
    Test.equal (ref (Result.Ok (10 + 0xE6))) (ref r1)

    let shared = Anchor.create_shared u8"hello"
    let stok = Anchor.shared_token (ref shared)
    let r2 = Anchor.read_shared (\(s: ref utf8string) -> s.length + ((Utf8String.as_bytes s)[4] as i64)) stok
    Test.equal (ref (Result.Ok (5 + 0x6F))) (ref r2)

    let rw = RwMutex.create u8"abc"
    let r3 = RwMutex.with_read (ref rw) (\s -> s.length)
    Test.equal (ref 3) (ref r3)

    let items = [u8"alpha", u8"β", u8"γδ"]
    let lens = Parallel.map_ref (\s -> s.length) (ref items)
    Test.equal (ref [5, 2, 4]) (ref lens)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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

/// PR40: single-pass SIMD `String.split` / `String.replace` (1-char SIMD across 15/16/17/64/70
/// boundaries, empty string/separator, multi-char separators, BMP & surrogate pairs), single-pass
/// `Utf8String.split` / `Utf8String.replace`, and exact-capacity `Vec.__into_array` single-alloc
/// promotion (1 alloc instead of 2) across both `Utf16` and `Compact` modes on Native and WASM.
#[test]
fn pr40_single_pass_simd_split_replace_and_vec_into_array() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    rejects("let v = Vec.of_array [1i64]\nVec.__into_array v", "E1022");
    rejects("String.__split_single \",\" \"a,b\"", "E1022");
    rejects("String.__replace_single \",\" \";\" \"a,b\"", "E1022");

    let source = r#"def eq :: own i64 -> own i64 -> unit
fn eq a b = Test.equal (ref a) (ref b)

def make_delimited :: own i64 -> own string -> own string -> string
fn make_delimited count token sep =
    let parts = new [string](count, \_i -> strdup (ref token))
    String.join (ref sep) (ref parts)

test "String.split empty, 1-char SIMD boundaries (15/16/17/64/70), multi-char, BMP, and surrogates" =
    // Empty text and empty separator
    let empty_split = String.split (ref ",") (ref "")
    eq 1 empty_split.length
    Test.is_true (empty_split[0] == "")
    let empty_sep = String.split (ref "") (ref "a😀")
    eq 3 empty_sep.length
    Test.is_true (empty_sep[0] == "a" && empty_sep[1].length == 1 && empty_sep[2].length == 1)
    let empty_both = String.split (ref "") (ref "")
    eq 0 empty_both.length

    // Consecutive, leading, and trailing separators
    let edge = String.split (ref ",") (ref ",a,,b,")
    eq 5 edge.length
    Test.is_true (edge[0] == "" && edge[1] == "a" && edge[2] == "" && edge[3] == "b" && edge[4] == "")

    // 1-char SIMD boundaries: lengths 15, 16, 17, 63, 64, 65 (and >64 stack-overflow matches = 70!)
    for n in [15i64, 16, 17, 63, 64, 65] do
        let s = String.repeat (n - 1) (ref "a") + ","
        let p = String.split (ref ",") (ref s)
        eq 2 p.length
        eq (n - 1) p[0].length
        eq 0 p[1].length
    for matches in [1i64, 15, 16, 17, 63, 64, 65, 70] do
        let text = make_delimited (matches + 1) "xy" ","
        let parts = String.split (ref ",") (ref text)
        eq (matches + 1) parts.length
        Test.is_true (parts[0] == "xy" && parts[matches] == "xy" && String.join (ref ",") (ref parts) == text)

    // BMP (>0xFF) separator on Latin-1 text (fast no-match) and UTF-16 text, plus surrogate pairs
    let bmp_no = String.split (ref "あ") (ref "hello,world,0123456789abcdef")
    eq 1 bmp_no.length
    Test.is_true (bmp_no[0] == "hello,world,0123456789abcdef")
    let bmp_yes = String.split (ref "あ") (ref "xあyあ😀あz")
    eq 4 bmp_yes.length
    Test.is_true (bmp_yes[0] == "x" && bmp_yes[1] == "y" && bmp_yes[2] == "😀" && bmp_yes[3] == "z")
    let surr = String.split (ref "😀") (ref "a😀b😀😀c")
    eq 4 surr.length
    Test.is_true (surr[0] == "a" && surr[1] == "b" && surr[2] == "" && surr[3] == "c")

    // Multi-char separator across inline-32 stack buffer and overflow (>32 matches)
    for matches in [0i64, 1, 31, 32, 33, 40] do
        let text = make_delimited (matches + 1) "hi" "--"
        let parts = String.split (ref "--") (ref text)
        eq (matches + 1) parts.length
        Test.is_true (String.join (ref "--") (ref parts) == text)

test "String.replace 1-char SIMD, mixed Latin-1/UTF-16, empty result, and multi-char overflow" =
    Test.is_true (String.replace (ref ",") (ref "") (ref ",,,") == "")
    Test.is_true (String.replace (ref ",") (ref ";") (ref "no-match-0123456789abcdef") == "no-match-0123456789abcdef")
    Test.is_true (String.replace (ref "あ") (ref "!") (ref "latin1-0123456789abcdef") == "latin1-0123456789abcdef")
    Test.is_true (String.replace (ref ",") (ref "あ") (ref "a,b,c") == "aあbあc")
    Test.is_true (String.replace (ref "あ") (ref ",") (ref "aあbあc") == "a,b,c")
    Test.is_true (String.replace (ref "あ") (ref "😀") (ref "xあyあz") == "x😀y😀z")
    Test.is_true (String.replace (ref "") (ref "-") (ref "ab") == "-a-b-")
    for matches in [15i64, 16, 17, 64, 65, 70] do
        let src = make_delimited (matches + 1) "ab" ","
        let dst = String.replace (ref ",") (ref "::") (ref src)
        let exp = make_delimited (matches + 1) "ab" "::"
        Test.is_true (dst == exp)
    for matches in [31i64, 32, 33, 40] do
        let src = make_delimited (matches + 1) "ab" "=="
        let dst = String.replace (ref "==") (ref "+") (ref src)
        let exp = make_delimited (matches + 1) "ab" "+"
        Test.is_true (dst == exp)

test "Utf8String.split and replace single-pass SIMD boundaries and multi-byte UTF-8" =
    for matches in [0i64, 1, 15, 16, 17, 31, 32, 33, 40] do
        let parts = new [utf8string](matches + 1, \_i -> u8"日a")
        let sep = u8","
        let joined = Utf8String.join (ref sep) (ref parts)
        let split = Utf8String.split (ref sep) (ref joined)
        eq (matches + 1) split.length
        Test.is_true (Utf8String.join (ref sep) (ref split) == joined)
        let replaced = Utf8String.replace (ref sep) (ref u8"😀") (ref joined)
        Test.is_true (replaced == Utf8String.join (ref u8"😀") (ref parts))

test "Vec.with_cap n + n pushes + array promotion allocates once (exact-fit zero-copy)" =
    let start = Alloc.snapshot ()
    let mut v: Vec<i64> = Vec.with_cap 32
    for i in 0i64 ..< 32 do
        v = Vec.push_owned (i * 3) v
    let arr = Vec.to_array v
    let used = Alloc.since start
    eq 1 used.allocs
    eq 0 used.reallocs
    eq 32 arr.length
    eq 93 arr[31]

    // Stdlib callers wired to Vec.__into_array (Map.keys / Utf8String.chars / String.split):
    // 1 single allocation for exact-fit array promotion and zero leaks across empty & non-empty.
    let mut m: Map<i64, i64> = Map.empty()
    for i in 0i64 ..< 20 do m = Map.insert i (i * 2) m
    let s1 = Alloc.snapshot ()
    let keys = Map.keys (ref m)
    let u1 = Alloc.since s1
    eq 1 u1.allocs
    eq 0 u1.reallocs
    eq 20 keys.length

    let empty_m: Map<i64, i64> = Map.empty()
    let s2 = Alloc.snapshot ()
    let empty_keys = Map.keys (ref empty_m)
    let u2 = Alloc.since s2
    eq 1 u2.allocs
    eq 0 empty_keys.length

    let s3 = Alloc.snapshot ()
    let cs = Utf8String.chars (ref u8"héllo😀")
    let u3 = Alloc.since s3
    eq 1 u3.allocs
    eq 0 u3.reallocs
    eq 6 cs.length

test "single-pass overflow (>64 matches) split and replace preserve output and leak zero bytes" =
    for matches in [65i64, 130, 260] do
        let comma = ","
        let dot = "."
        let empty = ""
        let all_commas = String.repeat matches (ref comma)
        let s0 = Alloc.snapshot ()
        let erased = String.replace (ref comma) (ref empty) (ref all_commas)
        let u0 = Alloc.since s0
        eq 0 erased.length
        eq u0.allocs u0.frees

        let items = new [string](matches + 1, \i -> if i % 2 == 0 then "ab" else "cd")
        let joined = String.join (ref comma) (ref items)
        let s1 = Alloc.snapshot ()
        let parts = String.split (ref comma) (ref joined)
        let replaced = String.replace (ref comma) (ref dot) (ref joined)
        let expected_rep = String.join (ref dot) (ref items)
        let ok_l1 = parts.length == matches + 1 && String.join (ref comma) (ref parts) == joined && replaced == expected_rep
        Test.is_true ok_l1
        let wide_items = new [string](matches + 1, \i -> if i % 2 == 0 then "あ" else "い")
        let wide_sep = "、"
        let wide_dot = "。"
        let wide_joined = String.join (ref wide_sep) (ref wide_items)
        let wide_parts = String.split (ref wide_sep) (ref wide_joined)
        let wide_rep = String.replace (ref wide_sep) (ref wide_dot) (ref wide_joined)
        Test.is_true (wide_parts.length == matches + 1 && String.join (ref wide_sep) (ref wide_parts) == wide_joined && wide_rep == String.join (ref wide_dot) (ref wide_items))
        let _keep = (parts.length, replaced.length, wide_parts.length, wide_rep.length)
        let u1 = Alloc.since s1
        // Overflow offset buffers are freed before returning; live allocations belong strictly to local outputs.
        Test.is_true (u1.allocs >= u1.frees)
    // After a helper scope drops all split/replace outputs, allocs == frees (0 leaked overflow buffers).
    let run_once = \n ->
        let big_sep = ","
        let big_in = String.repeat n (ref "x,")
        let p = String.split (ref big_sep) (ref big_in)
        let r = String.replace (ref big_sep) (ref ":") (ref big_in)
        let all_s = String.repeat n (ref big_sep)
        let e = String.replace (ref big_sep) (ref "") (ref all_s)
        p.length + r.length + e.length
    let s_end = Alloc.snapshot ()
    let counts = run_once 200
    let u_end = Alloc.since s_end
    eq 601 counts
    eq u_end.allocs u_end.frees
"#;

    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir_probe = analyze(
        r#"
export def probe :: ref string -> ref string -> ref string -> i64
fn probe sep repl text =
    let parts = String.split sep text
    let rep = String.replace sep repl text
    parts.length + rep.length
"#,
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for (wasm, simd) in [(false, false), (true, false), (true, true)] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128: simd,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&ir_probe, options).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        assert_eq!(ir, llvm::emit_with_options(&ir_probe, options).unwrap());
        for builtin in [
            "@tz.builtin.String.__split_single(",
            "@tz.builtin.String.__replace_single(",
        ] {
            let body = function_body(&ir, builtin);
            assert!(
                !body.contains("@llvm.ctpop."),
                "{builtin} must retain overflow offsets in a single pass instead of rescanning:\n{body}"
            );
            assert!(
                body.contains("@tz.realloc("),
                "{builtin} must grow overflow offset buffer instead of dropping matches > 64:\n{body}"
            );
        }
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
            assert_eq!(report.results.len(), 5);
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

#[test]
fn pm16_inline_sso_boundaries_niche_and_zero_alloc_short_strings() {
    let source = r#"def eq :: own i64 -> own i64 -> unit
fn eq a b = Test.equal (ref a) (ref b)

def mk_ascii :: own i64 -> string
fn mk_ascii n =
    let base = "0123456789abcdef0123"
    match String.slice 0 n (ref base) with
    | Some s -> s
    | None -> ""

def mk_latin1 :: own i64 -> string
fn mk_latin1 n =
    let base = "\u00e0\u00e1\u00e2\u00e3\u00e4\u00e5\u00e6\u00e7\u00e8\u00e9\u00ea\u00eb\u00ec\u00ed\u00ee\u00ef\u00f0"
    match String.slice 0 n (ref base) with
    | Some s -> s
    | None -> ""

def mk_utf16 :: own i64 -> string
fn mk_utf16 n =
    let base = "\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f\u3051"
    match String.slice 0 n (ref base) with
    | Some s -> s
    | None -> ""

test "SSO boundaries 0, 1, 6, 7, 8, 14, 15, 16 across Latin-1, UTF-16, hash, match, and Maybe niche" =
    let lens = [0i64, 1, 6, 7, 8, 14, 15, 16]
    let mut map: HashMap<string, i64> = HashMap.empty()
    let mut set: HashSet<string> = HashSet.empty()
    for n in lens do
        let a = mk_ascii n
        let b = mk_latin1 n
        eq n a.length
        eq n b.length
        let a_clone = strdup (ref a)
        Test.is_true (a == a_clone && String.compare (ref a) (ref a_clone) == 0)
        let units = String.to_u16 (strdup (ref b))
        eq n units.length
        let back = String.of_u16 units
        Test.is_true (back == b)
        let u8 = Utf8String.of_str (ref b)
        Test.is_true (String.from_utf8 (ref u8) == b)
        let wide_wrap = "\u3042" + strdup (ref b) + "\u3042"
        let wide_b = match String.slice 1 (1 + n) (ref wide_wrap) with | Some s -> s | None -> ""
        Test.is_true (wide_b == b && String.compare (ref wide_b) (ref b) == 0)
        let mut sum_idx = 0i64
        for i in 0i64 ..< n do sum_idx = sum_idx + (b[i] as i64)
        let mut sum_for = 0i64
        for ch in b do sum_for = sum_for + (ch as i64)
        eq sum_idx sum_for
        let some_a: Maybe<string> = Maybe.Some (strdup (ref a))
        let none_s: Maybe<string> = Maybe.None
        Test.is_true (Maybe.is_some (ref some_a) && Maybe.is_none (ref none_s))
        eq n (match some_a with | Some s -> s.length | None -> -1)
        map = HashMap.insert (strdup (ref b)) (n + 100) map
        set = HashSet.insert (strdup (ref a)) set
        Test.is_true (HashMap.has_ref (ref wide_b) (ref map))
        eq (n + 100) (match HashMap.get_ref (ref wide_b) (ref map) with | Some v -> v | None -> -1)
        Test.is_true (HashSet.contains_ref (ref a_clone) (ref set))

    for n in [0i64, 1, 6, 7, 8] do
        let u = mk_utf16 n
        eq n u.length
        let u_clone = strdup (ref u)
        Test.is_true (u == u_clone && String.compare (ref u) (ref u_clone) == 0)
        let some_u: Maybe<string> = Maybe.Some (strdup (ref u))
        eq n (match some_u with | Some s -> s.length | None -> -1)
        let u8 = Utf8String.of_str (ref u)
        Test.is_true (String.from_utf8 (ref u8) == u)
        let back = String.of_u16 (String.to_u16 (strdup (ref u)))
        Test.is_true (back == u)
        let grown = strdup (ref u) + "\u3053"
        eq (n + 1) grown.length
        Test.is_true (grown[n] == 0x3053i16u)

    let hit = \s -> match s with
        | "0" -> 1
        | "0123456" -> 7
        | "0123456789abcde" -> 15
        | "0123456789abcdef" -> 16
        | "\u3042\u3044\u3046\u3048\u304a\u304b\u304d" -> 107
        | _ -> 0
    eq 1 (hit (mk_ascii 1))
    eq 7 (hit (mk_ascii 7))
    eq 15 (hit (mk_ascii 15))
    eq 16 (hit (mk_ascii 16))
    eq 107 (hit (mk_utf16 7))

    let num_s = str 123456789012345i64
    eq 15 num_s.length
    let parsed_i: Maybe<i64> = Parse.parse (ref num_s)
    eq 123456789012345 (Maybe.or 0 parsed_i)
    let interp = $"k_{42}_v"
    Test.is_true (interp == "k_42_v")
    let repl = String.replace (ref "_") (ref "-") (ref interp)
    Test.is_true (repl == "k-42-v")
    let ch_s = str 'Z'
    let parsed_c: Maybe<char> = Parse.parse (ref ch_s)
    Test.is_true (match parsed_c with | Some c -> c == 'Z' | None -> false)

test "inline SSO <= 15 ASCII and <= 7 UTF-16 balanced allocs on native and wasm32" =
    let big = "0123456789abcdef_0123456789abcdef"
    let big_u16 = "\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f\u3051\u3053"
    let s0 = Alloc.snapshot ()
    let mut acc = 0i64
    for n in [0i64, 1, 6, 7, 14, 15] do
        let piece = match String.slice 0 n (ref big) with | Some s -> s | None -> ""
        let copy = strdup (ref piece)
        let left = match String.slice 0 (n / 2) (ref piece) with | Some s -> s | None -> ""
        let right = match String.slice (n / 2) n (ref copy) with | Some s -> s | None -> ""
        let joined = left + right
        let formatted = str (n * 1234567)
        let parsed: Maybe<i64> = Parse.parse (ref formatted)
        let interp = $"x{n}y"
        acc = acc + joined.length + Maybe.or 0 parsed + interp.length
    for n in [1i64, 6, 7] do
        let u = match String.slice 0 n (ref big_u16) with | Some s -> s | None -> ""
        let uc = strdup (ref u)
        acc = acc + uc.length
    let stats = Alloc.since s0
    Test.is_true (acc > 0)
    Test.is_true (stats.allocs == stats.frees)
"#;

    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            assert_eq!(report.results.len(), 2);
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

    let native_zero = r#"test "native SSO strict zero heap allocs for <=15 ASCII and <=7 UTF-16" =
    let big = "0123456789abcdef_0123456789abcdef"
    let big_u16 = "\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f\u3051\u3053"
    let s0 = Alloc.snapshot ()
    let mut acc = 0i64
    for n in [0i64, 1, 6, 7, 14, 15] do
        let piece = match String.slice 0 n (ref big) with | Some s -> s | None -> ""
        let copy = strdup (ref piece)
        let left = match String.slice 0 (n / 2) (ref piece) with | Some s -> s | None -> ""
        let right = match String.slice (n / 2) n (ref copy) with | Some s -> s | None -> ""
        let joined = left + right
        let formatted = str (n * 1234567)
        let parsed: Maybe<i64> = Parse.parse (ref formatted)
        let interp = $"x{n}y"
        let replaced = String.replace (ref "x") (ref "z") (ref interp)
        acc = acc + joined.length + Maybe.or 0 parsed + replaced.length
    for n in [1i64, 6, 7] do
        let u = match String.slice 0 n (ref big_u16) with | Some s -> s | None -> ""
        let uc = strdup (ref u)
        acc = acc + uc.length
    let stats = Alloc.since s0
    Test.is_true (acc > 0)
    Test.equal (ref 0i64) (ref stats.allocs)
    Test.equal (ref 0i64) (ref stats.frees)
"#;
    let native_mod = analyze(native_zero).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &native_mod,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Native -O{optimization}: {}", e.message));
        assert!(
            report.results[0].failure.is_none(),
            "Native -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

#[test]
fn pr39_literal_concat_fold_noalias_and_concat_length_boundaries() {
    let ir_source = r#"export def folded :: i64 -> i64 = \n ->
    let a = "hello" + " world"
    let b = "0123456789abcdef" + "_more_latin1_bytes_" + "end"
    let c = u8"hello" + u8" " + u8"world"
    a.length + b.length + c.length + n

export def alloc_probe :: i64 -> [i64] = \n -> new [i64](n, \i -> i)
"#;
    let ir_mod = analyze(ir_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        for allocator in [
            llvm::Allocator::System,
            llvm::Allocator::Host,
            llvm::Allocator::Counting,
        ] {
            let ir = llvm::emit_with_options(
                &ir_mod,
                llvm::EmitOptions {
                    entry: llvm::Entry::Library,
                    wasm,
                    wasm_simd128: false,
                    debug_output: false,
                    runtime_objects: false,
                    allocator,
                    f16: llvm::F16Path::Soft,
                },
            )
            .unwrap();
            assert!(
                ir.contains("define internal noalias ptr @tz.alloc("),
                "wasm={wasm} allocator={allocator:?}"
            );
            assert!(
                !ir.contains("noalias ptr @tz.realloc("),
                "realloc must never carry noalias (S3): wasm={wasm} allocator={allocator:?}"
            );
            let fn_body = ir
                .split("define internal fastcc ")
                .find(|part| part.contains("@tz.fn.Main.folded("))
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            for forbidden in [
                "@tz.string.concat",
                "@tz.string.append",
                "@tz.utf8string.concat",
                "@tz.utf8string.append",
                "@tz.alloc(",
            ] {
                assert!(
                    !fn_body.contains(forbidden),
                    "unexpected {forbidden} in folded body (wasm={wasm}):\n{fn_body}"
                );
            }
        }
    }

    let ok_source = r#"def make_ascii :: own i64 -> string = \count ->
    let mut chunk = "x"
    let mut rem = count
    let mut out = ""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

def make_u8 :: own i64 -> utf8string = \count ->
    let mut chunk = u8"x"
    let mut rem = count
    let mut out = u8""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

def record_step :: ref mut i64 -> own i64 -> own string -> string = \tr tag s ->
    deref tr = deref tr * 10 + tag
    s

test "literal concat and chained (s1 + s2).length allocate zero heap blocks and preserve order" =
    let long_l1_a = make_ascii 90
    let long_l1_b = make_ascii 85
    let long_l1_c = make_ascii 70
    let mut long_u16 = ""
    for _ in 0i64 ..< 25 do
        long_u16 = long_u16 + "\u3042\u3044\u3046\u3048"
    let long_u8_a = make_u8 95
    let long_u8_b = make_u8 80
    let step_a = make_ascii 90
    let step_b = make_ascii 85
    let step_c = make_ascii 70
    let s0 = Alloc.snapshot ()
    let lit1 = "hello" + " world"
    let lit2 = "0123456789abcdef" + "_0123456789abcdef" + "!"
    let lit3 = u8"alpha" + u8"_" + u8"beta"
    let mut trace = 0i64
    let n_sso = ((ref lit1) + "!").length
    let n_l1 = ((record_step (ref mut trace) 1 step_a + record_step (ref mut trace) 2 step_b) + record_step (ref mut trace) 3 step_c).length
    let n_borrow_l1 = ((ref long_l1_a) + (ref long_l1_b) + (ref long_l1_c)).length
    let n_u16 = ((ref long_u16) + (ref long_l1_a) + "\u304a").length
    let n_u8 = ((ref long_u8_a) + (ref long_u8_b) + u8"!").length
    let ok = lit1 == "hello world"
        && lit2 == "0123456789abcdef_0123456789abcdef!"
        && lit3 == u8"alpha_beta"
        && n_sso == 12
        && n_l1 == 245
        && n_borrow_l1 == 245
        && n_u16 == 191
        && n_u8 == 176
        && trace == 123
    let stats = Alloc.since s0
    Test.is_true ok
    Test.equal (ref 0i64) (ref stats.allocs)
    Test.equal (ref 3i64) (ref stats.frees)

def check_str_ceiling :: unit -> bool = \() ->
    let s = make_ascii 2097146
    let s0 = Alloc.snapshot ()
    let exact_str = ((ref s) + (ref s) + (ref s) + (ref s)).length
    let s_stats = Alloc.since s0
    exact_str == 8388584 && s_stats.allocs == 0 && s_stats.frees == 0

def check_u8_ceiling :: unit -> bool = \() ->
    let u = make_u8 2097146
    let u0 = Alloc.snapshot ()
    let exact_u8 = ((ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u)).length
    let u_stats = Alloc.since u0
    exact_u8 == 16777168 && u_stats.allocs == 0 && u_stats.frees == 0

test "exact WASM 16 MiB counting-allocator string and utf8string concat_length ceiling succeeds with zero allocs" =
    Test.is_true (check_str_ceiling ())
    Test.is_true (check_u8_ceiling ())
"#;
    let ok_mod = analyze(ok_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &ok_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 2);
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

    let trap_source = r#"def make_ascii :: own i64 -> string = \count ->
    let mut chunk = "x"
    let mut rem = count
    let mut out = ""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

def make_u8 :: own i64 -> utf8string = \count ->
    let mut chunk = u8"x"
    let mut rem = count
    let mut out = u8""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

test "string concat_length one unit over WASM heap limit traps (S1)" =
    let s = make_ascii 2097148
    let over = ((ref s) + (ref s) + (ref s) + (ref s) + "x").length
    Test.is_true (over > 0)

test "utf8string concat_length one byte over WASM heap limit traps (S1)" =
    let u = make_u8 2097148
    let over = ((ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u) + (ref u) + u8"x").length
    Test.is_true (over > 0)
"#;
    let trap_mod = analyze(trap_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &trap_mod,
            &TestOptions {
                target: Target::Wasm32,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Wasm32 -O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_some(),
                "Wasm32 -O{optimization} {} must trap on WASM heap limit overflow",
                result.case.name
            );
        }
    }

    let counting_trap_source = r#"def make_u8 :: own i64 -> utf8string = \count ->
    let mut chunk = u8"x"
    let mut rem = count
    let mut out = u8""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

test "utf8string concat_length exceeding WASM counting-allocator header budget traps (S1)" =
    let _s0 = Alloc.snapshot ()
    let u = make_u8 8388588
    let over = ((ref u) + (ref u) + u8"").length
    Test.is_true (over > 0)
"#;
    let counting_trap_mod =
        analyze(counting_trap_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &counting_trap_mod,
            &TestOptions {
                target: Target::Wasm32,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Wasm32 counting -O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_some(),
            "Wasm32 counting -O{optimization} must trap when 16,777,176 + 16 > 16,777,184"
        );
    }
}

#[test]
fn pr44_zero_copy_split_loop_swar_parse_and_concat2_compare() {
    let source = r#"
def p_u64 :: ref string -> Maybe<i64u> = \s -> Parse.parse s
def p_i64 :: ref string -> Maybe<i64> = \s -> Parse.parse s
def p_i8 :: ref string -> Maybe<i8> = \s -> Parse.parse s

def parse_u64 :: ref string -> i64u
fn parse_u64 text = Maybe.get (p_u64 text)

def make_repeated :: own i64 -> ref string -> string
fn make_repeated count unit =
    String.repeat count unit

def utf16_compare_kernel :: own string -> own i64 -> (i64 * i64 * i64)
fn utf16_compare_kernel text seed =
    let s0 = Alloc.snapshot ()
    let left = strdup ref text + (if (seed & 2) == 0 then "a" else "b")
    let right = text + (if (seed & 4) == 0 then "a" else "b")
    let code = if left == right then 1 elif left < right then 2 else 4
    let len_sum = left.length + String.len (ref right)
    let used = Alloc.since s0
    (code * 1000000 + len_sum, used.allocs, used.bytes)

test "1. zero-copy String.split for-loop matches stdlib across empty, SIMD, break/continue, and UTF-16 fallback" =
    // Exact format_join pattern with >15B 20-digit integers: 0 allocations during split + SWAR parse!
    let parts = new [string](64, \i -> str (10000000000000000000i64u + (i as i64u) * 1234567890123i64u))
    let sep = ","
    let csv = String.join (ref sep) (ref parts)
    let mut expected_sum = 0i64u
    for i in 0i64 ..< 64 do
        expected_sum = expected_sum + (10000000000000000000i64u + (i as i64u) * 1234567890123i64u)

    let s0 = Alloc.snapshot ()
    let fields = String.split (ref sep) (ref csv)
    let mut total = 0i64u
    for field in fields do total = total + parse_u64 (ref field)
    let mut inline_total = 0i64u
    for field in String.split "," (ref csv) do inline_total = inline_total + parse_u64 (ref field)
    let mut piped_total = 0i64u
    for field in ((ref csv) |> String.split (ref sep)) do piped_total = piped_total + parse_u64 (ref field)
    let used = Alloc.since s0
    let _keep_csv = csv.length
    Test.equal (ref expected_sum) (ref total)
    Test.equal (ref expected_sum) (ref inline_total)
    Test.equal (ref expected_sum) (ref piped_total)
    Test.equal (ref 0i64) (ref used.allocs)
    Test.equal (ref 0i64) (ref used.bytes)

    // Edge cases: "", ",", ",a,,bc,", SSO <=15B, 16/17/32/65B SIMD boundaries, break & continue
    let s1 = Alloc.snapshot ()
    let mut empty_cnt = 0i64
    let mut empty_len = 0i64
    for tok in String.split "," "" do
        empty_cnt = empty_cnt + 1
        empty_len = empty_len + tok.length
    let mut comma_cnt = 0i64
    for tok in String.split "," "," do
        if tok == "" then comma_cnt = comma_cnt + 1
    let mut edge_acc = 0i64
    for tok in String.split "," ",a,,bc,0123456789abcdef_tail," do
        if tok.length == 0 then continue
        edge_acc = edge_acc * 100 + tok.length
        if tok.length > 10 then break
    let used_edge = Alloc.since s1
    Test.equal (ref 1i64) (ref empty_cnt)
    Test.equal (ref 0i64) (ref empty_len)
    Test.equal (ref 2i64) (ref comma_cnt)
    Test.equal (ref 10221i64) (ref edge_acc)
    Test.equal (ref 0i64) (ref used_edge.allocs)

    // Fallbacks: empty separator "", multi-char separator "--", UTF-16 text, UTF-16 separator (balanced allocs == frees)
    let run_fallbacks = \() ->
        let mut c0 = 0i64
        for _t in String.split "" "" do c0 = c0 + 1
        let mut c1 = 0i64
        for t in String.split "" "ab\u3042" do c1 = c1 * 10 + t.length
        let mut c2 = 0i64
        for t in String.split "--" "aa--bbb----c" do c2 = c2 * 10 + t.length
        let mut c3 = 0i64
        for t in String.split "," "x,\u3042,\uD83D\uDE00,yz" do c3 = c3 * 10 + t.length
        let mut c4 = 0i64
        for t in String.split "\u3001" "\u3042\u3001\u3044\u3046\u3001" do c4 = c4 * 10 + t.length
        c0 * 100000 + c1 * 100 + c2 + c3 + c4
    let (fb_stats, fb_val) = Alloc.measure run_fallbacks
    Test.equal (ref fb_stats.allocs) (ref fb_stats.frees)
    Test.equal (ref (0 + 111 * 100 + 2301 + 1122 + 120)) (ref fb_val)

test "2. 8-digit SWAR base-10 Latin-1 integer parse across all widths, signs, underscores, and overflow edges" =
    let none_u64: Maybe<i64u> = Maybe.None
    let none_i64: Maybe<i64> = Maybe.None
    let none_i8: Maybe<i8> = Maybe.None
    Test.equal (ref (Maybe.Some 0i64u)) (ref (p_u64 "0"))
    Test.equal (ref (Maybe.Some 12345678i64u)) (ref (p_u64 "12345678"))
    Test.equal (ref (Maybe.Some 123456789i64u)) (ref (p_u64 "123456789"))
    Test.equal (ref (Maybe.Some 1234567890123456i64u)) (ref (p_u64 "1234567890123456"))
    Test.equal (ref (Maybe.Some 1234567890123456789i64u)) (ref (p_u64 "1234567890123456789"))
    Test.equal (ref (Maybe.Some 18446744073709551615i64u)) (ref (p_u64 "18446744073709551615"))
    Test.equal (ref none_u64) (ref (p_u64 "18446744073709551616"))
    Test.equal (ref none_u64) (ref (p_u64 "99999999999999999999"))
    Test.equal (ref (Maybe.Some 9223372036854775807i64)) (ref (p_i64 "9223372036854775807"))
    Test.equal (ref (Maybe.Some (-9223372036854775807i64 - 1))) (ref (p_i64 "-9223372036854775808"))
    Test.equal (ref none_i64) (ref (p_i64 "9223372036854775808"))
    Test.equal (ref none_i64) (ref (p_i64 "-9223372036854775809"))
    Test.equal (ref (Maybe.Some 123456789i64)) (ref (p_i64 "12345678_9"))
    Test.equal (ref (Maybe.Some (-123456789012i64))) (ref (p_i64 "-12_345_678_9012"))
    Test.equal (ref none_i64) (ref (p_i64 "_12345678"))
    Test.equal (ref none_i64) (ref (p_i64 "12345678_"))
    Test.equal (ref none_i64) (ref (p_i64 "1234__5678"))
    Test.equal (ref none_i64) (ref (p_i64 "1234567\u00b0"))
    Test.equal (ref none_i64) (ref (p_i64 "\u00f01234567"))
    Test.equal (ref (Maybe.Some 255i64)) (ref (p_i64 "0xff"))
    Test.equal (ref (Maybe.Some (-10i64))) (ref (p_i64 "-0b1010"))
    Test.equal (ref (Maybe.Some 127i8)) (ref (p_i8 "00000127"))
    Test.equal (ref (Maybe.Some (-128i8))) (ref (p_i8 "-00000128"))
    Test.equal (ref none_i8) (ref (p_i8 "00000128"))
    Test.equal (ref none_i8) (ref (p_i8 "99999999"))

test "3. zero-allocation 2-segment temporary string concatenation comparisons (Latin-1 and UTF-16)" =
    let lat_big = make_repeated 250 (ref "01234567")
    let u16_big = make_repeated 250 (ref "\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f")
    let (r_eq, a_eq, b_eq) = utf16_compare_kernel (strdup (ref u16_big)) 0
    let (r_lt, a_lt, b_lt) = utf16_compare_kernel u16_big 4
    let (r_gt, a_gt, b_gt) = utf16_compare_kernel lat_big 2
    Test.equal (ref (1 * 1000000 + 4002)) (ref r_eq)
    Test.equal (ref (2 * 1000000 + 4002)) (ref r_lt)
    Test.equal (ref (4 * 1000000 + 4002)) (ref r_gt)
    Test.equal (ref 0i64) (ref (a_eq + a_lt + a_gt))
    Test.equal (ref 0i64) (ref (b_eq + b_lt + b_gt))

    // Cross-boundary and mixed Latin-1/UTF-16 2-segment comparisons with 0 heap allocations
    let p_a = "0123456789abcdef_ab"
    let p_b = "cdef_0123456789abcdef"
    let q_a = "0123456789abcdef_abcd"
    let q_b = "ef_0123456789abcdef"
    let u_tail = "z\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f"
    let u_only = "\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f"
    let p_az = "0123456789abcdef_abz"
    let s0 = Alloc.snapshot ()
    let cross_eq = ((ref p_a) + (ref p_b)) == ((ref q_a) + (ref q_b))
    let cross_ne = ((ref p_a) + (ref p_b)) != ((ref q_a) + "ef_0123456789abcdeg")
    let cross_lt = ((ref p_a) + (ref p_b)) < ((ref q_a) + "ef_0123456789abcdeg")
    let cross_le = ((ref p_a) + (ref p_b)) <= ((ref q_a) + (ref q_b))
    let cross_gt = ((ref q_a) + "gz") > ((ref p_a) + (ref p_b))
    let cross_ge = ((ref p_az) + (ref u_only)) >= ((ref p_a) + (ref u_tail))
    let mixed_eq = ((ref p_az) + (ref u_only)) == ((ref p_a) + (ref u_tail))
    let one_side = ((ref p_a) + "!") > p_a
    let used_cmp = Alloc.since s0
    let _keep = p_a.length + p_b.length + q_a.length + q_b.length + u_tail.length + u_only.length + p_az.length
    Test.is_true (cross_eq && cross_ne && cross_lt && cross_le && cross_gt && cross_ge && mixed_eq && one_side)
    Test.equal (ref 0i64) (ref used_cmp.allocs)
    Test.equal (ref 0i64) (ref used_cmp.bytes)

    // PR #312 review regressions:
    // (a) `(ref joined).length` on a virtualized concat reads `total_len` rather than an empty slot
    let vc_base = make_repeated 4 (ref "01234567")
    let vc_joined = (ref vc_base) + "!"
    let vc_ok = vc_joined == "01234567012345670123456701234567!"
    let vc_ref_len = (ref vc_joined).length
    Test.is_true vc_ok
    Test.equal (ref 33i64) (ref vc_ref_len)

    // (b) Escaping `ref field` out of a `String.split` loop falls back to owning split (no dangling slice)
    let big_csv = "0123456789abcdef_first,0123456789abcdef_second"
    let first_tok = ""
    let mut saved: ref string = ref first_tok
    let split_escaped = String.split "," (ref big_csv)
    for field in split_escaped do
        if saved.length == 0 then saved = ref field
    Test.is_true (deref saved == "0123456789abcdef_first")
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            assert_eq!(report.results.len(), 3);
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

    // Verify WASM F11 linear-memory ceiling trap is preserved on virtualized 2-segment concat compare.
    let wasm_trap_source = r#"def make_ascii :: own i64 -> string = \count ->
    let mut chunk = "x"
    let mut rem = count
    let mut out = ""
    while rem > 0 do
        if (rem & 1) != 0 then out = out + (ref chunk)
        rem = rem / 2
        if rem > 0 then chunk = (ref chunk) + (ref chunk)
    out

test "concat2 comparison exceeding WASM 16 MiB limit still traps (F11)" =
    let a = make_ascii 4194298
    let b = make_ascii 4194298
    let same = ((ref a) + (ref b)) == ""
    Test.is_true (!same)
"#;
    let wasm_trap_mod =
        analyze(wasm_trap_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &wasm_trap_mod,
            &TestOptions {
                target: Target::Wasm32,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Wasm32 -O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_some(),
            "Wasm32 -O{optimization} must trap when virtual concat exceeds WASM heap limit"
        );
    }
}

#[test]
fn gd67_deferred_split_and_virtual_concat_check_text_owner() {
    use tsuzuri::analyze_current;
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Page { body: string, visits: i64 }
record User { name: string, visits: i64 }
def words :: i64 -> string = \n -> String.repeat n "0123456789abcdef,"
def admin :: i64 -> string = \n -> $"administrator-of-group-{n}"
def size :: own string -> i64 = \s -> s.length
def rec pick :: ref string -> i64 -> Maybe<ref string> = \text k ->
    if k == 0 then Some text else pick text (k - 1)

def a_pattern :: i64 -> i64 = \n ->
    let mut line = Some (words n)
    let mut found = 0
    if let Some text = ref line then
        let parts = String.split "," text
        for part in parts do
            line = None
            if part == "0123456789abcdef" then found += 1
    found

def a_exclusive :: i64 -> i64 = \n ->
    let mut line = words n
    let mut found = 0
    let text = ref mut line
    let parts = String.split "," text
    for part in parts do
        line = ""
        if part == "0123456789abcdef" then found += 1
    found

def a_let_else :: i64 -> i64 = \n ->
    let mut line = Some (words n)
    let mut found = 0
    let Some text = ref line else return -1
    let parts = String.split "," text
    for part in parts do
        line = None
        if part == "0123456789abcdef" then found += 1
    found

def a_record_field :: i64 -> i64 = \n ->
    let mut page = Page { body: words n, visits: 0 }
    let mut found = 0
    match ref page with
    | { body, visits: _ } ->
        let parts = String.split "," body
        for part in parts do
            page.body = ""
            if part == "0123456789abcdef" then found += 1
    found

def a_tuple :: i64 -> i64 = \n ->
    let mut line = words n
    let mut found = 0
    let (text, _) = (ref line, 1)
    let parts = String.split "," text
    for part in parts do
        line = ""
        if part == "0123456789abcdef" then found += 1
    found

def a_reborrowed :: i64 -> i64 = \n ->
    let mut line = Some (words n)
    let mut found = 0
    if let Some inner = ref line then
        let text = ref inner
        let parts = String.split "," text
        for part in parts do
            line = None
            if part == "0123456789abcdef" then found += 1
    found

def a_returned :: i64 -> i64 = \n ->
    let mut line = words n
    let mut found = 0
    if let Some text = pick (ref line) n then
        let parts = String.split "," text
        for part in parts do
            line = ""
            if part == "0123456789abcdef" then found += 1
    found

def b_removed :: i64 -> bool = \id ->
    let users = Map.insert id $"administrator-of-group-{id}" Map.empty()
    let name = Map.at id (ref users)
    let label = "user " + name
    let users = Map.remove id users
    label == $"user administrator-of-group-{id}" && Map.is_empty (ref users)

def b_moved :: i64 -> bool = \n ->
    let name = admin n
    let view = ref name
    let label = "user " + view
    let length = size name
    label == $"user administrator-of-group-{n}" && length > 0

def b_field :: i64 -> bool = \n ->
    let mut user = User { name: admin n, visits: 1 }
    let view = ref user.name
    let label = "user " + view
    user.name = ""
    label == $"user administrator-of-group-{n}" && user.visits == 1

def b_exclusive :: i64 -> bool = \n ->
    let mut name = admin n
    let view = ref mut name
    let label = "user " + view
    name = ""
    label == $"user administrator-of-group-{n}" && name.length == 0

def b_pattern :: i64 -> bool = \n ->
    let mut slot = Some (admin n)
    let mut same = false
    if let Some name = ref slot then
        let label = "user " + ref name
        slot = None
        same = label == $"user administrator-of-group-{n}"
    same

def b_cloned :: i64 -> bool = \n ->
    let mut slot = Some (admin n)
    let mut same = false
    if let Some name = ref slot then
        let label = "user " + strdup name
        slot = None
        same = label == $"user administrator-of-group-{n}"
    same

def count :: ref string -> i64 = \text ->
    let mut found = 0
    let parts = String.split "," text
    for part in parts do
        if part == "0123456789abcdef" then found += 1
    found

def count_all :: ref [string] -> i64 = \lines ->
    let mut found = 0
    for line in lines do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

def count_nested :: ref string -> i64 = \text ->
    let mut found = 0
    for line in String.split ";" text do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

def count_some :: ref Maybe<string> -> i64 = \line ->
    let mut found = 0
    if let Some text = line then
        for part in String.split "," text do
            if part == "0123456789abcdef" then found += 1
    found

def count_queue :: ref mut Vec<string> -> i64 = \queue ->
    let mut found = 0
    while let Some line = Vec.pop_mut queue do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

def is_admin :: ref string -> ref string -> bool = \expected name ->
    let label = "user " + name
    label == expected

def admins :: ref string -> ref [string] -> i64 = \expected names ->
    let mut found = 0
    for name in names do
        let label = "user " + ref name
        if label == expected then found += 1
    found

test "A: deferred split materializes when owner is unknown or mutated" =
    assert (a_pattern 3 == 3)
    assert (a_exclusive 3 == 3)
    assert (a_let_else 3 == 3)
    assert (a_record_field 3 == 3)
    assert (a_tuple 3 == 3)
    assert (a_reborrowed 3 == 3)
    assert (a_returned 3 == 3)

test "B: virtual concat materializes when owner is unknown, moved, or mutated" =
    assert (b_removed 1)
    assert (b_moved 1)
    assert (b_field 1)
    assert (b_exclusive 1)
    assert (b_pattern 1)
    assert (b_cloned 1)

test "valid zero-alloc deferred split and virtual concat stay zero-alloc" =
    let line = String.repeat 3 "0123456789abcdef,"
    let lines = [strdup line, strdup line]
    let nested = String.repeat 2 "0123456789abcdef,0123456789abcdef;"
    let some = Some (strdup line)
    let mut queue = Vec.of_array [strdup line, strdup line]
    let name = String.repeat 20 "0123456789abcdef"
    let names = [strdup name, strdup name]
    let mut marked = (ref name) + "!"
    let mut admin_str = "user " + ref name
    let before = Alloc.snapshot ()
    let text = ref line
    let parts = String.split "," text
    let mut found = 0
    for part in parts do
        if part == "0123456789abcdef" then found += 1
    let fixed = String.split "," "0123456789abcdef,0123456789abcdef"
    for part in fixed do
        if part == "0123456789abcdef" then found += 1
    found = found + count line + count_all lines + count_nested nested + count_some some
    found += count_queue (ref mut queue)
    let view = ref name
    let label = view + "!"
    let copied = strdup (ref name) + "!"
    let same = label == marked && copied == marked && is_admin admin_str name && admins admin_str names == 2
    let used = Alloc.since before
    let kept = line.length + lines.length + nested.length + name.length + names.length + count_some some
    assert (same && found == 27 && kept == 446 && used.allocs == 0)
"#;
    let module = analyze_current(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            assert_eq!(report.results.len(), 3, "{target:?} -O{optimization}");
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
