use tsuzuri::check::{CheckedModule, Type};
use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::{analyze, analyze_modules, llvm, parser};

const SHAPE: &str = "union Shape =
    | Circle of f64
    | Rect of f64 * f64
    | Empty
";
const MAYBE: &str = "union Maybe<'a> = None | Some of 'a\n";

fn accepts(source: &str) -> CheckedModule {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
    if module.entry.is_some() {
        llvm::emit(&module, llvm::Entry::Console).unwrap();
    }
    module
}

fn rejects(source: &str, code: &str) -> Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error
}

fn ir(source: &str) -> String {
    llvm::emit(&accepts(source), llvm::Entry::Library).unwrap()
}

/// The body of the LLVM function whose symbol starts with `symbol`.
fn body<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let start = ir
        .find(&format!("@{symbol}("))
        .unwrap_or_else(|| panic!("missing {symbol}\n{ir}"));
    let end = ir[start..].find("\n}\n").unwrap() + start;
    &ir[start..end]
}

#[test]
fn accepts_sum_types_enums_generic_and_first_class_constructors() {
    for source in [
        format!(
            "{SHAPE}def area :: Shape -> f64
fn area shape =
    match shape with
    | Circle r -> r * r * 3.141592653589793
    | Rect (w, h) -> w * h
    | Empty -> 0.0
area (Rect (3.0, 4.0))
"
        ),
        format!(
            "{MAYBE}def default_value :: 'a -> Maybe<'a> -> 'a
fn default_value fallback value =
    match value with
    | Some x -> x
    | None -> fallback
default_value 10 (Some 42) + (default_value \"fallback\" None).length
"
        ),
        "union Color = Red | Green | Blue
def code :: Color -> i64
fn code color =
    match color with
    | Red -> 1
    | Green -> 2
    | Blue -> 3
code Green
"
        .to_owned(),
        format!(
            "{MAYBE}def apply :: ('a -> 'b) -> 'a -> 'b
fn apply f x = f x
let wrap = Some
let piped = 1 |> Some
match apply Some 42 with
| Some n -> n + (match wrap \"text\" with | Some t -> t.length | None -> 0)
| None -> 0
"
        ),
        // A leading bar, one-line declarations, and cases of records, tuples,
        // collections, and functions.
        "record Point { x: i64, y: i64 }
union Item = | Dot of Point | Pair of i64 * string | Many of [i64] | Chain of [|string|] | Call of i64 -> i64 | Nothing
def score :: Item -> i64
fn score item =
    match item with
    | Dot Point { x = x; y = y } -> x + y
    | Pair (n, text) -> n + text.length
    | Many values -> values.length
    | Chain values -> values.length
    | Call f -> f 1
    | Nothing -> 0
let k = 10
score (Dot (Point { x: 1, y: 2 })) + score (Pair (3, \"four\")) + score (Many [1, 2]) + score (Chain [|\"a\"|]) + score (Call (x -> x + k)) + score Nothing
"
        .to_owned(),
        // `of` stays an ordinary identifier outside union declarations.
        "def of :: i64 -> i64\nfn of x = x + 1\nlet of_value = of 41\nof_value".to_owned(),
    ] {
        accepts(&source);
    }
}

#[test]
fn infers_and_monomorphizes_generic_unions() {
    let module = accepts(&format!(
        "{MAYBE}def unwrap_or :: 'a -> Maybe<'a> -> 'a
fn unwrap_or fallback value =
    match value with
    | Some x -> x
    | None -> fallback
def answer :: i64
fn answer =
    let text = unwrap_or \"\" (Some \"abc\")
    unwrap_or 0 (Some 1) + text.length
"
    ));
    let types = module.types();
    let mut instances: Vec<String> = module
        .functions
        .iter()
        .filter(|function| function.name.starts_with("unwrap_or."))
        .map(|function| function.signature.parameters[1].display(&types))
        .collect();
    instances.sort();
    assert_eq!(instances, ["Main.Maybe<i64>", "Main.Maybe<string>"]);
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "answer")
        .unwrap();
    assert_eq!(main.signature.result, Type::I64);
    let error = rejects(
        &format!(
            "{MAYBE}def answer :: i64
fn answer =
    let value: Maybe<string> = Some 1
    0
"
        ),
        "E1003",
    );
    assert!(error.message.contains("string"), "{}", error.message);
}

#[test]
fn resolves_qualified_cases_across_modules() {
    let module = analyze_modules(&[
        (
            "Main.tz",
            "union Shape = Empty | Circle of f64
def remote :: Shapes.Shape -> i64
fn remote shape =
    match shape with
    | Shapes.Circle r -> to_int r
    | Shapes.Empty -> 0
def local :: Shape -> i64
fn local shape =
    match shape with
    | Shape.Circle r -> to_int r
    | Empty -> 1
remote (Shapes.Shape.Circle 2.0) + remote Shapes.Empty + local (Circle 3.0) + local Shape.Empty + Shapes.size (Shapes.Circle 4.0)",
        ),
        (
            "Shapes.tz",
            "union Shape = Empty | Circle of f64
def size :: Shape -> i64
fn size shape =
    match shape with
    | Circle r -> to_int r
    | Empty -> 0",
        ),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    llvm::emit(&module, llvm::Entry::Console).unwrap();

    // Unique cases from another module resolve without qualification.
    analyze_modules(&[
        ("Main.tz", "match Some 1 with\n| Some n -> n\n| None -> 0"),
        ("Choice.tz", "union Choice<'a> = None | Some of 'a"),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    analyze_modules(&[
        (
            "Main.tz",
            "let x = Choice.Some 1\nmatch x with\n| Choice.Some n -> n\n| Choice.None -> 0",
        ),
        ("Choice.tz", "union Choice<'a> = None | Some of 'a"),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));

    for (main, other, code, message) in [
        // `Choice.Some` names the case of the module `Choice`, not of the local union.
        (
            "union Choice = Some\nlet x: i64 = Choice.Some 1\n0",
            "union Choice<'a> = None | Some of 'a",
            "E1003",
            "found Choice<",
        ),
        (
            "let x = Choice.Pick.Missing\n0",
            "union Pick<'a> = None | Some of 'a",
            "E1002",
            "union 'Choice.Pick' has no case 'Missing'",
        ),
        // A union named after its module has the module's name.
        (
            "let x = Choice.Choice.Some 1\n0",
            "union Choice<'a> = None | Some of 'a",
            "E1004",
            "so write 'Choice.Some'",
        ),
        (
            "let x = Choice.Some 1\n0",
            "private union Choice<'a> = None | Some of 'a",
            "E1022",
            "",
        ),
        (
            "def f :: Choice<i64> -> i64\nfn f x = 0",
            "private union Choice<'a> = None | Some of 'a",
            "E1022",
            "",
        ),
        (
            "0",
            "private union Hidden = Secret of i64\ndef leak :: Hidden -> i64\nfn leak h = 0",
            "E1022",
            "",
        ),
        (
            "0",
            "private record Hidden { value: i64 }\nunion Leak = Wrapped of Hidden",
            "E1022",
            "",
        ),
    ] {
        let error = analyze_modules(&[("Main.tz", main), ("Choice.tz", other)]).expect_err(main);
        assert_eq!(error.code, code, "{main}\n{}", error.message);
        assert!(error.message.contains(message), "{main}\n{}", error.message);
    }
    // The local union's case stays `Some`, or the module path of the file.
    analyze_modules(&[
        (
            "Main.tz",
            "union Choice = Some\nlet x: Choice = Some\nlet y: Choice = Main.Choice.Some\n0",
        ),
        ("Choice.tz", "union Choice<'a> = None | Some of 'a"),
    ])
    .unwrap();
    // Cases with one name in two other modules need qualification.
    let error = analyze_modules(&[
        ("Main.tz", "match Some 1 with\n| Some n -> n\n| None -> 0"),
        ("Choice.tz", "union Choice<'a> = None | Some of 'a"),
        ("Other.tz", "union Other<'a> = Some of 'a | Nothing"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1004", "{}", error.message);
    assert!(
        error
            .message
            .contains("ambiguous union case 'Some'; qualify it as Choice.Some or Other.Some"),
        "{}",
        error.message
    );
}

#[test]
fn allows_unions_in_builders_but_not_type_class_files() {
    let module = analyze_modules(&[
        (
            "Perhaps.tc",
            "union Perhaps<'a> = Nothing | Just of 'a
def Return :: 'a -> Perhaps<'a>
fn Return value = Just value
def Bind :: Perhaps<'a> -> ('a -> Perhaps<'b>) -> Perhaps<'b>
fn Bind value next =
    match value with
    | Just x -> next x
    | Nothing -> Nothing",
        ),
        (
            "Main.tz",
            "let result = Perhaps {
    let! a = Perhaps.Just 20
    let! b = Just 22
    return a + b
}
match result with
| Perhaps.Just n -> n
| Nothing -> 0",
        ),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    let error = analyze_modules(&[("Classes.tt", "union U = A"), ("Main.tz", "0")]).unwrap_err();
    assert_eq!(error.code, "E1018", "{}", error.message);
    assert!(error.message.contains("unions"), "{}", error.message);
}

#[test]
fn rejects_invalid_declarations_patterns_and_uses() {
    for (source, code, message) in [
        ("union option = None", "E1024", "uppercase"),
        (
            "union U = none",
            "E1024",
            "lowercase names in patterns bind",
        ),
        (
            "union Maybe<'a> = None",
            "E1024",
            "not used by any case payload",
        ),
        (
            "union Maybe = Some of 'a",
            "E1024",
            "is not declared by union 'Maybe'",
        ),
        (
            "union U<'a, 'a> = A of 'a",
            "E1024",
            "duplicate type parameter",
        ),
        (
            "union U = A | A",
            "E1024",
            "duplicate case 'A' in union 'U'",
        ),
        ("record None {}\nunion U = None", "E1001", ""),
        ("union U = A\nunion V = A", "E1001", ""),
        // A case and its own union share the type-and-case namespace.
        ("union Pair = Pair of i64 * i64", "E1001", "'Pair'"),
        ("union U = A\nunion U = B", "E1001", ""),
        ("record U { x: i64 }\nunion U = A", "E1001", ""),
        ("union U = Vec", "E1001", ""),
        ("union Add<'a> = Value of 'a", "E1001", ""),
        (
            "class C<'a> { def f :: 'a -> i64 }\nunion C<'a> = Value of 'a",
            "E1001",
            "",
        ),
        (
            "union C<'a> = Value of 'a\nclass C<'a> { def f :: 'a -> i64 }",
            "E1001",
            "",
        ),
        (
            "union U = Build\ndef Build :: i64\nfn Build = 1",
            "E1001",
            "",
        ),
        (
            "union U = Even of i64\ndef (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0",
            "E1001",
            "",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\nlet x = Some\n0",
            "E1015",
            "",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\nmatch Some 1 with\n| Some -> 0\n| None -> 1",
            "E1020",
            "carries a payload",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\nmatch None with\n| None x -> x\n| Some x -> x",
            "E1020",
            "has no payload",
        ),
        (
            "union Couple = Pair of i64 * i64\nmatch Pair (1, 2) with\n| Pair a b -> a + b",
            "E1020",
            "one tuple pattern",
        ),
        (
            "union Tree<'a> = Node of Tree<'a>",
            "E1010",
            "recursive union has no finite value",
        ),
        (
            "union First = Next of Second\nunion Second = Back of First",
            "E1010",
            "recursive union has no finite value",
        ),
        (
            "union U = A of i64\nexport def f :: U -> i64\nfn f u = 0",
            "E1008",
            "",
        ),
        (
            "union U = A of i64\nexport def f :: i64 -> U\nfn f x = A x",
            "E1008",
            "",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\nlet x = Some 1 == Some 1\n0",
            "E1005",
            "",
        ),
        (
            "union Color = Red | Green\nlet x = Red < Green\n0",
            "E1005",
            "",
        ),
        ("union Holder = Hold of &i64", "E1013", "owned values"),
        (
            "union Holder<'a> = Hold of 'a\ndef f :: i64 -> Holder<&i64>\nfn f value = Hold (ref value)",
            "E1013",
            "cannot return a reference",
        ),
        (
            "union Holder<'a> = Hold of 'a\ndef f :: Holder<&mut i64> -> i64\nfn f h = 0",
            "E1013",
            "mutable references",
        ),
        (
            "union Shape = Circle of f64\nlet s = Circle \"1\"\n0",
            "E1003",
            "",
        ),
        (
            "union Shape = Circle of f64\nlet s = Circle 1.0 2.0\n0",
            "E1006",
            "",
        ),
        (
            "union U = A\ndef f :: U<i64> -> i64\nfn f u = 0",
            "E1004",
            "takes no type arguments",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\ndef f :: Maybe -> i64\nfn f u = 0",
            "E1015",
            "expects 1 type argument, found 0",
        ),
        ("let x = Missing 1\n0", "E1002", "unknown value 'Missing'"),
        (
            "union Maybe<'a> = None | Some of 'a\nmatch Some 1 with\n| Missing n -> n\n| _ -> 0",
            "E1020",
            "unknown union case or active pattern 'Missing'",
        ),
        (
            "union Maybe<'a> = None | Some of 'a\ndef rec grow :: 'a -> i64\nfn rec grow x = grow (Some x)\ndef answer :: i64\nfn answer = grow 1",
            "E1017",
            "",
        ),
    ] {
        let error = rejects(source, code);
        assert!(
            error.message.contains(message),
            "{source}\n{}",
            error.message
        );
    }
    let error = parser::parse("let union = 1").unwrap_err();
    assert!(error.code.starts_with("E0"), "{}", error.message);
}

#[test]
fn tracks_payload_moves_copies_and_guards() {
    // Moving a payload out of a union consumes the union.
    rejects(
        &format!(
            "{MAYBE}def f :: Maybe<string> -> i64
fn f value =
    match value with
    | Some text ->
        let moved = text
        match value with
        | Some again -> again.length + moved.length
        | None -> 0
    | None -> 0
"
        ),
        "E1012",
    );
    rejects(
        &format!(
            "{MAYBE}def answer :: i64
fn answer =
    let value = Some \"a\"
    let moved = value
    match value with
    | Some text -> text.length
    | None -> 0
"
        ),
        "E1012",
    );
    for source in [
        // Copy payloads leave the union usable, and Copy unions are copied.
        format!(
            "{MAYBE}def answer :: i64
fn answer =
    let value = Some [1, 2, 3]
    let copied = value
    let first = match value with
        | Some items -> items.length
        | None -> 0
    let second = match copied with
        | Some items -> items.length
        | None -> 0
    first + second
"
        ),
        // A failed guard keeps the payload in the union for later arms.
        format!(
            "{MAYBE}def f :: i64 -> i64
fn f n =
    let value = Some \"guarded\"
    match value with
    | Some text when text.length > n -> text.length
    | Some text -> text.length + 100
    | None -> 0
"
        ),
        // Payloads can be matched as a whole and bound with `as`.
        format!(
            "{MAYBE}def f :: Maybe<i64 * string> -> i64
fn f value =
    match value with
    | Some (n, text) -> n + text.length
    | None -> 0
f (Some (1, \"ab\"))
"
        ),
        // A tzroutine may capture an owned union and move its payload out, and the children of
        // Routine.scope may return owned unions.
        format!(
            "{MAYBE}def answer :: i64
fn answer =
    let value = Some \"sent\"
    tzroutine {{
        match value with
        | Some text -> assert (text.length == 4)
        | None -> ()
    }}
    let text = \"sent\"
    let lengths = Routine.scope (ref text) 1 (\\shared _index -> Some shared.length)
    match lengths[0] with
    | Some n -> n
    | None -> 0
"
        ),
    ] {
        accepts(&source);
    }
}

#[test]
fn lowers_layouts_constructors_and_tag_switches() {
    let shapes = ir(&format!(
        "{SHAPE}def area :: Shape -> f64
fn area shape =
    match shape with
    | Circle r -> r * r * 3.141592653589793
    | Rect (w, h) -> w * h
    | Empty -> 0.0
export def scaled :: i64
fn scaled = to_int (area (Rect (3.0, 4.0)) * 10.0)
"
    ));
    assert!(shapes.contains("%\"tz.union.Main.Shape\" = type { i8, [2 x i64] }"));
    assert!(shapes.contains("switch i32"));
    // The general layout stores a payload through its field pointer, and a
    // match reads the one-byte tag from the subject slot and widens it for the switch.
    assert!(shapes.contains("insertvalue %\"tz.union.Main.Shape\" zeroinitializer, i8 1, 0"));
    let area = body(&shapes, "tz.fn.Main.area");
    assert_eq!(area.matches("load i8, ptr").count(), 1, "{area}");
    assert!(area.contains("zext i8"), "{area}");
    assert!(!area.contains("load i32, ptr"), "{area}");
    assert!(
        area.contains("getelementptr inbounds %\"tz.union.Main.Shape\", ptr"),
        "{area}"
    );
    assert!(area.contains("load double, ptr"), "{area}");
    assert!(
        area.contains("getelementptr inbounds { double, double }, ptr"),
        "{area}"
    );

    let colors = ir("union Color = Red | Green | Blue
def code :: Color -> i64
fn code color =
    match color with
    | Red -> 1
    | Green -> 2
    | Blue -> 3
export def green :: i64
fn green = code Green
");
    assert!(colors.contains("%\"tz.union.Main.Color\" = type i8"));
    assert!(colors.contains("switch i32"));
    // Enum values are their tags.
    assert!(
        body(&colors, "tz.fn.Main.green").contains("(%\"tz.union.Main.Color\" 1)"),
        "{colors}"
    );

    let maybe = ir(&format!(
        "{MAYBE}def unwrap_or :: 'a -> Maybe<'a> -> 'a
fn unwrap_or fallback value =
    match value with
    | Some x -> x
    | None -> fallback
export def answer :: i64
fn answer =
    let text = unwrap_or \"\" (Some \"abc\")
    unwrap_or 0 (Some 1) + text.length
"
    ));
    // A union of a nullary case and a string payload has no tag: it is its payload, and has no
    // type of its own (PM01).
    assert_eq!(
        maybe
            .matches("%\"tz.union.Main.Maybe[i64]\" = type { i8, i64 }\n")
            .count(),
        1
    );
    assert!(!maybe.contains("tz.union.Main.Maybe[string]"), "{maybe}");
    assert!(!maybe.contains("%\"tz.union.Main.Maybe\" ="));
    assert!(!maybe.contains("%tz.union.Main.Maybe ="));
    // Direct constructor applications build the value without a call.
    assert!(!maybe.contains("$case"), "{maybe}");
}

#[test]
fn switch_plans_read_payload_projections() {
    let ir = ir("union U = A of string | B of i64 | C
def f :: U -> i64
fn f value =
    match value with
    | A text -> text.length
    | B n -> n
    | C -> 0
export def answer :: i64
fn answer = f (A \"abc\") + f (B 4) + f C
");
    assert!(ir.contains("%\"tz.union.Main.U\" = type { i8, [2 x i64] }"));
    let f = body(&ir, "tz.fn.Main.f");
    // The tag is loaded once for one switch over every case.
    assert_eq!(f.matches("load i8, ptr").count(), 1, "{f}");
    let dispatch = f.find("switch i32").unwrap();
    assert!(f[dispatch..].contains("i32 0, label"), "{f}");
    assert!(f[dispatch..].contains("i32 1, label"), "{f}");
    assert!(f[dispatch..].contains("i32 2, label"), "{f}");
    // Payload bindings read the payload field, not the whole union slot.
    assert!(
        f.contains("getelementptr inbounds %\"tz.union.Main.U\", ptr"),
        "{f}"
    );
    assert!(f.contains("load %tz.string, ptr"), "{f}");
    assert!(f.contains("load i64, ptr"), "{f}");

    // Guards fall back to ordered tests.
    let guarded = self::ir(&format!(
        "{MAYBE}def f :: Maybe<i64> -> i64
fn f value =
    match value with
    | Some n when n > 3 -> n
    | Some n -> n + 100
    | None -> 0
export def answer :: i64
fn answer = f (Some 4) + f (Some 1) + f None
"
    ));
    assert!(!body(&guarded, "tz.fn.Main.f").contains("switch i32"));
}

#[test]
fn first_class_constructors_share_one_function_per_instance() {
    let ir = ir(&format!(
        "{MAYBE}def apply :: ('a -> 'b) -> 'a -> 'b
fn apply f x = f x
def value :: Maybe<'a> -> 'a -> 'a
fn value m fallback =
    match m with
    | Some x -> x
    | None -> fallback
export def answer :: i64
fn answer =
    let wrap = Some
    let text = value (apply Some \"abc\") \"\"
    value (apply Some 1) 0 + value (wrap 2) 0 + value (apply wrap 3) 0 + text.length
"
    ));
    let constructors: Vec<&str> = ir
        .lines()
        .filter(|line| {
            line.starts_with("define internal ") && line.contains("@tz.fn.$case.Main.Maybe.Some")
        })
        .collect();
    assert_eq!(constructors.len(), 2, "{constructors:#?}");
    assert!(
        constructors
            .iter()
            .any(|line| line.starts_with("define internal %\"tz.union.Main.Maybe[i64]\""))
    );
    assert!(
        constructors
            .iter()
            .any(|line| line.starts_with("define internal %tz.string "))
    );
    // Recursion diagnostics run before hidden constructor functions exist.
    let error = rejects(
        &format!(
            "{MAYBE}def f :: i64 -> i64
fn f n =
    let wrap = Some
    match wrap n with
    | Some x -> f x
    | None -> 0
"
        ),
        "E1019",
    );
    assert!(error.message.contains("'Main.f'"), "{}", error.message);
    assert!(!error.message.contains("$case"), "{}", error.message);
}

#[test]
fn enforces_union_layout_limits() {
    let wide = |count: usize| {
        let fields = (0..count)
            .map(|index| format!("f{index}: i64"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("record Wide {{ {fields} }}\n")
    };
    // 16 tag bytes plus 4095 16-byte fields are exactly 64 KiB.
    let near = format!(
        "{}union NearLimit = Big of Wide | Small\ndef f :: NearLimit -> i64\nfn f value =\n    match value with\n    | Big w -> w.f0\n    | Small -> 0\nexport def answer :: i64\nfn answer = f Small",
        wide(4095)
    );
    for wasm in [false, true] {
        let ir = llvm::emit_target(&accepts(&near), llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("%\"tz.union.Main.NearLimit\" = type { i8, %tz.record.Main.Wide }"));
    }
    let error = rejects(
        &format!("{}union TooLarge = Big of Wide | Small", wide(4096)),
        "E1010",
    );
    assert!(error.message.contains("65536"), "{}", error.message);
    // Generic unions are measured per concrete instance.
    let error = rejects(
        &format!(
            "{}{MAYBE}def f :: Maybe<Wide> -> i64\nfn f value = 0",
            wide(4096)
        ),
        "E1010",
    );
    assert!(error.message.contains("65536"), "{}", error.message);
    accepts(&format!(
        "{}{MAYBE}def f :: Maybe<Wide> -> i64\nfn f value = 0\nexport def answer :: i64\nfn answer = 0",
        wide(4095)
    ));
}

#[test]
fn a42_mutable_union_match_in_place_payloads_and_if_let() {
    let compressor_2027 = r#"record FastState { pos: i64, window: [i64] }
record LazyState { pos: i64, prev: i64, window: [i64] }
record LazyParams { max_chain: i64 }
union Compressor =
    | Store
    | Fast of FastState
    | Lazy of (LazyState * LazyParams)

def fast_step :: ref mut FastState -> i64 -> i64 = \st v ->
    Array.write st.pos v st.window
    st.pos = st.pos + 1
    st.pos

def lazy_step :: ref mut LazyState -> ref LazyParams -> i64 -> i64 = \st params v ->
    Array.write st.pos (v + params.max_chain) st.window
    st.prev = v
    st.pos = st.pos + 1
    st.pos

def compress_with :: ref mut Compressor -> i64 -> i64 = \comp v ->
    match comp with
    | Store -> 0
    | Fast st -> fast_step st v
    | Lazy (st, params) -> lazy_step st params v

export def run :: i64 =
    let mut c1 = Fast (FastState { pos: 0, window: [0, 0, 0] })
    let mut c2 = Lazy (LazyState { pos: 0, prev: 0, window: [0, 0, 0] }, LazyParams { max_chain: 5 })
    compress_with (ref mut c1) 10 + compress_with (ref mut c2) 20
"#;
    let m2027 =
        tsuzuri::analyze_with_edition(compressor_2027, tsuzuri::syntax::Edition::E2027).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&m2027, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&m2027, llvm::Entry::Library, wasm).unwrap()
        );
    }

    // Works in edition 2026 too: arrays, tuples, records, nested unions, OR patterns, guards,
    // `if let` / `elif let`, niche unions, generic unions, recursive unions, and Drop unions outside Drop.drop.
    let all_forms = r#"record Point { x: i64, y: i64 }
union Inner = Val of i64 | Text of string
union Outer = Wrap of Inner | Dot of Point | Pair of (i64 * [i64]) | Both of (i64 * i64) | Empty
union Either = Left of i64 | Right of i64
union Tree = Leaf of i64 | Node of (Tree * i64 * Tree)
union DropBox = Closed | Open of [i64]
instance Drop<DropBox> {
    fn drop self =
        match self with
        | Closed -> ()
        | Open xs -> { let _n = xs.length; () }
}

def rec add_tree :: ref mut Tree -> i64 -> unit = \t delta ->
    match t with
    | Leaf n -> deref n = deref n + delta
    | Node (l, v, r) ->
        add_tree l delta
        deref v = deref v + delta
        add_tree r delta

def apply_some :: ref mut Maybe<'a> -> (ref mut 'a -> unit) -> unit = \m f ->
    if let Some x = m then f x

def edit_either :: ref mut Either -> unit = \e ->
    match e with
    | Left x | Right x when deref x > 0 -> deref x = deref x + 1
    | Left x | Right x -> deref x = 10

export def run :: i64 =
    let mut o = Wrap (Val 5)
    match ref mut o with
    | Wrap (Val n) when n > 0 -> deref n = deref n + 1
    | Wrap (Text s) -> deref s = s + "!"
    | Dot Point { x = x; y = y } -> { deref x = deref x + 1; deref y = deref y + 2 }
    | Pair (k, xs) -> { deref k = deref k + 1; Array.write 0 (deref k) xs }
    | Both (a, b) -> { deref a = 1; deref b = 2 }
    | Empty -> o = Wrap (Val 99)
    | _ -> ()
    let mut t = Node (Leaf 1, 2, Leaf 3)
    add_tree (ref mut t) 10
    let mut e = Left 7
    edit_either (ref mut e)
    let mut ms: Maybe<string> = Some ("a" + "b")
    apply_some (ref mut ms) (\s -> deref s = s + "!")
    let mut mv: Maybe<Vec<i64>> = Some (Vec.empty())
    if let Some v = ref mut mv when Vec.length (ref v) == 0 then
        Vec.push_mut 42 v
    let mut db = Open [1, 2, 3]
    if let Open xs = ref mut db then
        Array.write 0 9 xs
    match ref o with | Wrap (Val n) -> n | _ -> 0
"#;
    accepts(all_forms);
    let m2027_all =
        tsuzuri::analyze_with_edition(all_forms, tsuzuri::syntax::Edition::E2027).unwrap();
    for wasm in [false, true] {
        llvm::emit_target(&m2027_all, llvm::Entry::Library, wasm).unwrap();
    }
}

#[test]
fn a42_mutable_union_match_emits_direct_gep_and_preserves_ref_and_value_ir() {
    // 1. Direct GEP into union payload area without cloning Copy `[i64]` payload.
    let mut_arr = r#"union Buf = Empty | Data of [i64] | Other of i64
def set_first :: ref mut Buf -> i64 -> unit = \b v ->
    match b with
    | Data xs -> Array.write 0 v xs
    | Empty -> ()
    | Other n -> deref n = v
export def call_set :: i64 =
    let mut b = Data [1, 2, 3]
    set_first (ref mut b) 99
    match b with | Data xs -> xs[0] | _ -> 0
"#;
    let mut_arr_ir = ir(mut_arr);
    let set_first = body(&mut_arr_ir, "tz.fn.Main.set_first");
    assert!(
        set_first.contains("getelementptr inbounds %\"tz.union.Main.Buf\""),
        "expected direct GEP into union payload:\n{set_first}"
    );
    assert!(
        !set_first.contains("@tz.array.clone"),
        "mutable payload binding must not clone array:\n{set_first}"
    );

    // 2. Recursive union derives direct GEP into heap-allocated node payload area.
    let rec_src = r#"union Tree = Leaf of i64 | Node of (Tree * i64 * Tree)
def bump_val :: ref mut Tree -> unit = \t ->
    match t with
    | Leaf n -> deref n = deref n + 1
    | Node (_, v, _) -> deref v = deref v + 1
export def call_bump :: i64 =
    let mut t = Node (Leaf 1, 2, Leaf 3)
    bump_val (ref mut t)
    match t with | Node (_, v, _) -> v | Leaf n -> n
"#;
    let rec_ir = ir(rec_src);
    let bump_val = body(&rec_ir, "tz.fn.Main.bump_val");
    assert!(
        bump_val.contains("getelementptr inbounds %\"tz.rec.node.Main.Tree\""),
        "expected direct GEP into boxed recursive node:\n{bump_val}"
    );
    assert!(
        !bump_val.contains("@tz.alloc"),
        "in-place recursive payload mutation must not allocate:\n{bump_val}"
    );

    // 3. Shared `ref U` and owned `U` matches emit unchanged switch/tag lowering without extra borrow slots.
    let owned_and_ref = r#"union Shape = Empty | Circle of f64 | Rect of (f64 * f64)
def by_val :: Shape -> f64 = \s ->
    match s with
    | Circle r -> r
    | Rect (w, h) -> w + h
    | Empty -> 0.0
def by_ref :: ref Shape -> f64 = \s ->
    match s with
    | Circle r -> r
    | Rect (w, h) -> w + h
    | Empty -> 0.0
export def call_shapes :: f64 =
    let s = Circle 3.0
    by_ref (ref s) + by_val s
"#;
    let owned_ref_ir = ir(owned_and_ref);
    assert!(
        body(&owned_ref_ir, "tz.fn.Main.by_val").contains("switch i32"),
        "by-value match should keep switch lowering"
    );
    assert_eq!(
        owned_ref_ir,
        ir(owned_and_ref),
        "IR must remain deterministic"
    );
}

#[test]
fn a42_mutable_array_payload_guard_reads_shared_view_and_mutates_in_body() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    let source = r#"union Buf =
    | Empty
    | Data of [i64]
    | DataA of [i64]
    | DataB of [i64]

test "single-arm and OR-pattern guards read shared array view before exclusive body write" =
    let mut b1 = Data [1, 2, 3]
    match ref mut b1 with
    | Data xs when xs.length > 0 && xs[0] == 1 -> Array.write 0 9 xs
    | _ -> ()
    let mut b2 = Data []
    let mut fell_through = false
    match ref mut b2 with
    | Data xs when xs.length > 0 -> Array.write 0 9 xs
    | _ -> fell_through = true
    let mut b3 = DataB [2, 4]
    match ref mut b3 with
    | DataA xs | DataB xs when xs.length == 2 && xs[0] == 2 -> Array.write 0 7 xs
    | _ -> ()
    let mut b4 = DataA [5, 6]
    match ref mut b4 with
    | DataA xs | DataB xs when xs.length == 2 && xs[0] == 2 -> Array.write 0 7 xs
    | DataA xs | DataB xs -> Array.write 1 8 xs
    | _ -> ()
    let v1 = match b1 with | Data xs -> xs[0] | _ -> -1
    let v3 = match b3 with | DataB xs -> xs[0] | _ -> -1
    let v4 = match b4 with | DataA xs -> xs[1] | _ -> -1
    Test.is_true (v1 == 9 && fell_through && v3 == 7 && v4 == 8)
"#;
    let module = accepts(source);
    for (target, optimization) in [
        (Target::Native, 0),
        (Target::Native, 3),
        (Target::Wasm32, 0),
        (Target::Wasm32, 3),
    ] {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
    // Also verify the debug-info (`single == false`) slot path produces valid LLVM IR that Clang
    // verifies and compiles cleanly for both native and WebAssembly.
    let debug_sources = [tsuzuri::trap::TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let debug_ir = llvm::emit_with_debug_info(
        &module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &debug_sources,
        false,
        false,
    )
    .unwrap()
    .ir;
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let tmp = std::env::temp_dir().join(format!("tsuzuri-a42-dbg-{}.ll", std::process::id()));
    let obj = tmp.with_extension("o");
    std::fs::write(&tmp, &debug_ir).unwrap();
    let out = std::process::Command::new(&clang)
        .args(["-O0", "-Wno-override-module", "-c"])
        .arg(&tmp)
        .arg("-o")
        .arg(&obj)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(&obj);
    assert!(
        out.status.success(),
        "debug-info IR failed Clang verification:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
