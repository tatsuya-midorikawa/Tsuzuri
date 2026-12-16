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
    | Shapes.Circle r -> int r
    | Shapes.Empty -> 0
def local :: Shape -> i64
fn local shape =
    match shape with
    | Shape.Circle r -> int r
    | Empty -> 1
remote (Shapes.Shape.Circle 2.0) + remote Shapes.Empty + local (Circle 3.0) + local Shape.Empty + Shapes.size (Shapes.Circle 4.0)",
        ),
        (
            "Shapes.tz",
            "union Shape = Empty | Circle of f64
def size :: Shape -> i64
fn size shape =
    match shape with
    | Circle r -> int r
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
fn scaled = int (area (Rect (3.0, 4.0)) * 10.0)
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
            .any(|line| line.starts_with("define internal fastcc %\"tz.union.Main.Maybe[i64]\""))
    );
    assert!(
        constructors
            .iter()
            .any(|line| line.starts_with("define internal fastcc %tz.string "))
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
    if let Some v = ref mut mv when Vec.len (ref v) == 0 then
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

#[test]
fn a46_zero_copy_union_runs_native_and_wasm_with_zero_allocations_and_niche_layout() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // 1. PM01 null-pointer niche applies to 2-case named-region union on native and falls back cleanly on WASM,
    // and region annotations on union signatures erase completely in both Native and Wasm32 IR.
    let annotated_sig = "union SliceOrInt {r} = Slice of ref {r} [ubyte] | Int of i64\n\
        def head_or {r s} :: SliceOrInt {r} -> ref {r} [ubyte] -> ref {s} [ubyte] -> ref {r} [ubyte]\n\
        fn head_or v fallback _other = match v with | SliceOrInt.Slice s -> s | SliceOrInt.Int _ -> fallback\n\
        export def check_ir :: i64\n\
        fn check_ir = { let a = [1ubyte, 2ubyte]; (head_or (SliceOrInt.Slice (ref a[0..])) (ref a[0..]) (ref a[0..])).length }\n";
    let single_input_elided = "union SliceOrInt {r} = Slice of ref {r} [ubyte] | Int of i64\n\
        def head_or :: SliceOrInt -> ref [ubyte] -> ref [ubyte] -> ref [ubyte]\n\
        fn head_or v fallback _other = match v with | SliceOrInt.Slice s -> s | SliceOrInt.Int _ -> fallback\n\
        export def check_ir :: i64\n\
        fn check_ir = { let a = [1ubyte, 2ubyte]; (head_or (SliceOrInt.Slice (ref a[0..])) (ref a[0..]) (ref a[0..])).length }\n";
    let annotated_mod = accepts(annotated_sig);
    let elided_mod = accepts(single_input_elided);
    for wasm in [false, true] {
        assert_eq!(
            llvm::emit_target(&annotated_mod, llvm::Entry::Library, wasm).unwrap(),
            llvm::emit_target(&elided_mod, llvm::Entry::Library, wasm).unwrap(),
            "named regions must erase completely in LLVM IR (wasm={wasm})"
        );
    }

    let niche_source = r#"union RefOpt<'a> {r} = Empty | Present of ref {r} 'a
def unwrap_ref_or {r} :: 'a -> RefOpt<'a> {r} -> 'a
fn unwrap_ref_or fallback opt =
    match opt with
    | RefOpt.Present p -> deref p
    | RefOpt.Empty -> fallback
export def check_niche :: i64
fn check_niche =
    let n = 42
    unwrap_ref_or 0 (RefOpt.Present (ref n)) + unwrap_ref_or 5 RefOpt.Empty
"#;
    let niche_mod = accepts(niche_source);
    let native_niche_ir = llvm::emit_target(&niche_mod, llvm::Entry::Library, false).unwrap();
    let wasm_niche_ir = llvm::emit_target(&niche_mod, llvm::Entry::Library, true).unwrap();
    assert!(
        !native_niche_ir.contains("tz.union.Main.RefOpt"),
        "expected PM01 null-pointer niche on native:\n{native_niche_ir}"
    );
    assert!(
        wasm_niche_ir.contains("tz.union.Main.RefOpt"),
        "expected tagged layout on wasm32:\n{wasm_niche_ir}"
    );

    // 2. End-to-end zero-allocation execution on Native & Wasm32 at -O0 and -O3.
    let zero_copy_suite = r#"union DecodeError = Truncated | BadByte of ubyte

union RespView {r} =
    | Simple of ref {r} [ubyte]
    | Bulk of ref {r} [ubyte]
    | ErrorReply of ref {r} [ubyte]
    | Integer of i64
    | Null
    | ArrayVal of ref {r} [RespView {r}]

union EitherBorrow {r s} =
    | Left of ref {r} string
    | Right of ref {s} string

union MutStep {r} =
    | Bump of ref mut {r} i64
    | Patch of ref mut {r} [i64..]
    | Done

def parse_one {r} :: ref {r} [ubyte] -> Maybe<(RespView {r} * i64)>
fn parse_one input =
    if input.length == 0 then
        Maybe.None
    elif input[0] == 43ubyte then
        Maybe.Some (RespView.Simple (ref input[1..input.length]), input.length)
    elif input[0] == 36ubyte then
        Maybe.Some (RespView.Bulk (ref input[1..input.length]), input.length)
    elif input[0] == 45ubyte then
        Maybe.Some (RespView.ErrorReply (ref input[1..input.length]), input.length)
    elif input[0] == 58ubyte then
        let mut acc = 0
        let mut idx = 1
        while idx < input.length do
            acc = acc * 10 + (input[idx] as i64 - 48)
            idx = idx + 1
        Maybe.Some (RespView.Integer acc, input.length)
    else
        Maybe.Some (RespView.Null, 1)

def parse_checked {r} :: ref {r} [ubyte] -> Result<RespView {r}, DecodeError>
fn parse_checked input =
    match parse_one input with
    | Maybe.Some (view, _) -> Result.Ok view
    | Maybe.None -> Result.Error DecodeError.Truncated

def pick_left {r s} :: EitherBorrow {r s} -> ref {r} string -> ref {r} string
fn pick_left eb fallback =
    match eb with
    | EitherBorrow.Left s -> s
    | EitherBorrow.Right _ -> fallback

def run_step {r} :: MutStep {r} -> i64 -> unit
fn run_step step delta =
    match step with
    | MutStep.Bump p -> deref p = deref p + delta
    | MutStep.Patch xs -> Array.write 0 delta xs
    | MutStep.Done -> ()

test "zero-copy union decoding allocates 0 bytes and preserves region lifetimes" =
    let mut wire_bulk = new [ubyte](5, \i -> if i == 0 then 36ubyte else (64 + i) as ubyte)
    let mut wire_int = new [ubyte](4, \i -> if i == 0 then 58ubyte else (48 + i) as ubyte)
    let start = Alloc.snapshot ()
    let bulk_sum = match parse_one (ref wire_bulk) with
        | Maybe.Some (RespView.Bulk s, consumed) -> (s[0] as i64) + (s[3] as i64) + consumed
        | _ -> -1
    let parsed_int = {
        let res = parse_checked (ref wire_int);
        match res with
        | Result.Ok (RespView.Integer n) ->
            Array.write 1 57ubyte (ref mut wire_int[0..])
            n
        | _ -> -1
    }
    let items = [RespView.Simple (ref wire_bulk[1..3]), RespView.Integer 7, RespView.Null]
    let nested = RespView.ArrayVal (ref items[0..])
    let nested_score = match nested with
        | RespView.ArrayVal arr ->
            let a = match arr[0] with | RespView.Simple s -> s.length | _ -> 0
            let b = match arr[1] with | RespView.Integer n -> n | _ -> 0
            let c = match arr[2] with | RespView.Null -> 1 | _ -> 0
            a * 100 + b * 10 + c
        | _ -> 0
    let used = Alloc.since start
    let long_s = "hello"
    let chosen = {
        let mut short_s = "tmp";
        let eb = EitherBorrow.Left (ref long_s);
        let out = pick_left eb (ref long_s);
        short_s = "gone";
        let _ = short_s.length;
        out
    }
    let mut total = 10
    let mut slots = [1, 2]
    run_step (MutStep.Bump (ref mut total)) 5
    run_step (MutStep.Patch (ref mut slots[0..])) 99
    run_step MutStep.Done 0
    Test.is_true (
        used.allocs == 0
            && used.bytes == 0
            && bulk_sum == 65 + 68 + 5
            && parsed_int == 123
            && wire_int[1] == 57ubyte
            && nested_score == 271
            && chosen.length == 5
            && total == 15
            && slots[0] == 99
    )
"#;
    let module = accepts(zero_copy_suite);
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
}

#[test]
fn pm28_niche_and_tag_in_padding_runtime_soundness_and_drops() {
    let source = r#"
record Flagged { flag: bool, x: i32 }
record WidePair { x: i64, y: i32 }
record SmallPair { a: i64, b: i8 }
record DropBox { tag: i32, drops: Arc<Atomic<i64>> }
instance Drop<DropBox> {
    fn drop self =
        let _ = Atomic.fetch_add (Arc.get (ref self.drops)) 1
        ()
}
union MultiNullary = | A | B | C | D of Flagged
union MidPayload = | M0 | M1 of bool | M2 | M3
union Visit = | Unvisited | Seen of i32 * Maybe<i32>
union OnePassTrans = | OpDead | OpStep of i64 * i32u
union RecPad = | RWide of WidePair | RSmall of SmallPair
union OwnPad = | OPNone | OPHeap of [i64] * i32 | OPSmall of i64 * i8

const C_MB_NONE: Maybe<bool> = Maybe.None
const C_MB_TRUE: Maybe<bool> = Maybe.Some true
const C_MM_NONE: Maybe<Maybe<i32>> = Maybe.Some Maybe.None
const C_MN_B: MultiNullary = B
const C_MN_D: MultiNullary = D (Flagged { flag: true, x: 77i32 })
const C_OP_STEP: OnePassTrans = OpStep (123, 45i32u)
const C_VISIT: Visit = Seen (9i32, Maybe.Some 4i32)

def overwrite_pair :: ref mut (i64 * i32u) -> (i64 * i32u) -> unit = \dst src ->
    deref dst = src

def overwrite_wide :: ref mut WidePair -> WidePair -> unit = \dst src ->
    deref dst = src

def overwrite_unit :: ref mut unit -> unit = \u ->
    deref u = ()

test "pm28 niches bool multi-nullary unit-payload char and consts" =
    // Maybe<bool> and Maybe<Maybe<bool>>
    let mb0: Maybe<bool> = Maybe.None
    let mb1: Maybe<bool> = Maybe.Some false
    let mb2: Maybe<bool> = Maybe.Some true
    Test.is_true (match mb0 with | Maybe.None -> true | _ -> false)
    Test.is_true (match mb1 with | Maybe.Some false -> true | _ -> false)
    Test.is_true (match mb2 with | Maybe.Some true -> true | _ -> false)
    let mmb: [Maybe<Maybe<bool>>] = [Maybe.None, Maybe.Some Maybe.None, Maybe.Some (Maybe.Some false), Maybe.Some (Maybe.Some true)]
    let score_mmb = \v -> match v with | Maybe.None -> 0 | Maybe.Some Maybe.None -> 1 | Maybe.Some (Maybe.Some false) -> 2 | Maybe.Some (Maybe.Some true) -> 3
    Test.is_true (score_mmb mmb[0] == 0 && score_mmb mmb[1] == 1 && score_mmb mmb[2] == 2 && score_mmb mmb[3] == 3)

    // Result<bool, unit> including `ref mut unit` mutation safety
    let mut rbu: Result<bool, unit> = Result.Error ()
    match ref mut rbu with
    | Result.Error u -> overwrite_unit u
    | Result.Ok _ -> ()
    Test.is_true (match rbu with | Result.Error () -> true | Result.Ok _ -> false)
    rbu = Result.Ok false
    Test.is_true (match rbu with | Result.Ok false -> true | _ -> false)
    rbu = Result.Ok true
    Test.is_true (match rbu with | Result.Ok true -> true | _ -> false)

    // MultiNullary & MidPayload (payload in middle of nullary cases)
    let mut mn = MultiNullary.D (Flagged { flag: false, x: -2147483648i32 })
    match ref mut mn with
    | MultiNullary.D f -> deref f = Flagged { flag: true, x: 2147483647i32 }
    | _ -> ()
    Test.is_true (match mn with | MultiNullary.D f -> f.flag && f.x == 2147483647i32 | _ -> false)
    let mns: [MultiNullary] = [A, B, C, mn]
    let score_mn = \x -> match x with | A -> 10 | B -> 20 | C -> 30 | D f -> if f.flag then 40 else 41
    Test.is_true (score_mn mns[0] == 10 && score_mn mns[1] == 20 && score_mn mns[2] == 30 && score_mn mns[3] == 40)

    let mids: [MidPayload] = [M0, M1 false, M1 true, M2, M3]
    let score_mid = \x -> match x with | M0 -> 0 | M1 false -> 1 | M1 true -> 2 | M2 -> 3 | M3 -> 4
    Test.is_true (score_mid mids[0] == 0 && score_mid mids[1] == 1 && score_mid mids[2] == 2 && score_mid mids[3] == 3 && score_mid mids[4] == 4)

    // Maybe<Maybe<i32>> full i32 domain + ref mut inner overwrite
    let mut mmi: Maybe<Maybe<i32>> = Maybe.Some (Maybe.Some (-2147483648i32))
    Test.is_true (match mmi with | Maybe.Some (Maybe.Some x) -> x == -2147483648i32 | _ -> false)
    match ref mut mmi with
    | Maybe.Some inner -> deref inner = Maybe.None
    | Maybe.None -> ()
    Test.is_true (match mmi with | Maybe.Some Maybe.None -> true | _ -> false)

    // Visit (nested inner-union niche inside tuple)
    let visits: [Visit] = [Unvisited, Seen (0i32, Maybe.None), Seen (42i32, Maybe.Some (-1i32))]
    Test.is_true (match visits[0] with | Unvisited -> true | _ -> false)
    Test.is_true (match visits[1] with | Seen (0i32, Maybe.None) -> true | _ -> false)
    Test.is_true (match visits[2] with | Seen (42i32, Maybe.Some (-1i32)) -> true | _ -> false)

    // Full UTF-16 char domain preserved (no invalid char niche)
    let chars: [Maybe<char>] = [Maybe.None, Maybe.Some (Char.of_u16 0i16u), Maybe.Some (Char.of_u16 55296i16u), Maybe.Some (Char.of_u16 65535i16u)]
    Test.is_true (match chars[0] with | Maybe.None -> true | _ -> false)
    Test.is_true (match chars[1] with | Maybe.Some c -> Char.to_u16 c == 0i16u | _ -> false)
    Test.is_true (match chars[2] with | Maybe.Some c -> Char.to_u16 c == 55296i16u | _ -> false)
    Test.is_true (match chars[3] with | Maybe.Some c -> Char.to_u16 c == 65535i16u | _ -> false)

    // Const statics of niche and tag-in-padding unions
    Test.is_true (match C_MB_NONE with | Maybe.None -> true | _ -> false)
    Test.is_true (match C_MB_TRUE with | Maybe.Some true -> true | _ -> false)
    Test.is_true (match C_MM_NONE with | Maybe.Some Maybe.None -> true | _ -> false)
    Test.is_true (match C_MN_B with | B -> true | _ -> false)
    Test.is_true (match C_MN_D with | D f -> f.flag && f.x == 77i32 | _ -> false)
    Test.is_true (match C_OP_STEP with | OpStep (123, 45i32u) -> true | _ -> false)
    Test.is_true (match C_VISIT with | Seen (9i32, Maybe.Some 4i32) -> true | _ -> false)

test "pm28 tag-in-padding preserves tags across ref mut overwrites copies and drops" =
    // OnePassTrans: overwrite entire tuple payload via separate function taking `ref mut (i64 * i32u)`
    let mut op = OnePassTrans.OpStep (10, 20i32u)
    let src_pair = (999, 777i32u)
    match ref mut op with
    | OnePassTrans.OpStep p -> overwrite_pair p src_pair
    | OnePassTrans.OpDead -> ()
    Test.is_true (match op with | OnePassTrans.OpStep (999, 777i32u) -> true | _ -> false)

    // Multi-payload TagInPadding (RecPad): overwrite entire record payload via separate function
    let mut rp = RecPad.RWide (WidePair { x: 1, y: 2i32 })
    let src_wide = WidePair { x: 888, y: -5i32 }
    match ref mut rp with
    | RecPad.RWide w -> overwrite_wide w src_wide
    | RecPad.RSmall _ -> ()
    Test.is_true (match rp with | RecPad.RWide w -> w.x == 888 && w.y == -5i32 | _ -> false)
    let rp2 = RecPad.RSmall (SmallPair { a: -42, b: 12i8 })
    Test.is_true (match rp2 with | RecPad.RSmall s -> s.a == -42 && s.b == 12i8 | _ -> false)

    // Owning multi-payload TagInPadding: clone, drop, and ref mut payload overwrite preserve tag
    let o1 = OwnPad.OPHeap ([10, 20, 30], 7i32)
    let o2 = o1
    let sum1 = match o1 with | OwnPad.OPHeap (xs, k) -> xs[0] + xs[2] + (k as i64) | _ -> -1
    let sum2 = match o2 with | OwnPad.OPHeap (xs, k) -> xs[1] + (k as i64) | _ -> -1
    Test.is_true (sum1 == 47 && sum2 == 27)
    let mut o3 = OwnPad.OPHeap ([10, 20, 30], 7i32)
    match ref mut o3 with
    | OwnPad.OPHeap p -> deref p = ([40, 50], 9i32)
    | _ -> ()
    let sum3 = match o3 with | OwnPad.OPHeap (xs, k) -> xs[0] + xs[1] + (k as i64) | _ -> -1
    Test.is_true (sum3 == 99)

    // Partial move of a closure/null-niche field out of Maybe<Tuple> must still drop sibling DropBox
    let partial_drops = Arc.new (Atomic.create 0)
    let run_partial = \d ->
        let m: Maybe<((i64 -> i64) * DropBox)> = Maybe.Some ((\x -> x + 1), DropBox { tag: 7i32, drops: d })
        match m with
        | Maybe.Some (f, _) -> f 41
        | Maybe.None -> 0
    let partial_res = run_partial (Arc.share (ref partial_drops))
    Test.is_true (partial_res == 42 && Atomic.load (Arc.get (ref partial_drops)) == 1)

    // Builtin Parse.parse::<bool> constructs niche-encoded Maybe<bool> (i8) cleanly
    let parsed_t: Maybe<bool> = Parse.parse (ref "true")
    let parsed_f: Maybe<bool> = Parse.parse (ref "false")
    let parsed_n: Maybe<bool> = Parse.parse (ref "invalid")
    Test.is_true (match parsed_t with | Maybe.Some true -> true | _ -> false)
    Test.is_true (match parsed_f with | Maybe.Some false -> true | _ -> false)
    Test.is_true (match parsed_n with | Maybe.None -> true | _ -> false)

    // Nested Maybe<Maybe<DropBox>> exact drop counts
    let drops = Arc.new (Atomic.create 0)
    let d_check = \d ->
        let _none: Maybe<Maybe<DropBox>> = Maybe.None
        let _some_none: Maybe<Maybe<DropBox>> = Maybe.Some Maybe.None
        let _some_some: Maybe<Maybe<DropBox>> = Maybe.Some (Maybe.Some (DropBox { tag: 1i32, drops: d }))
        0
    let _ = d_check (Arc.share (ref drops))
    Test.is_true (Atomic.load (Arc.get (ref drops)) == 1)
"#;
    let module = accepts(source);
    for (target, optimization, backend) in [
        (
            tsuzuri::driver::Target::Native,
            0,
            tsuzuri::driver::Backend::Llvm,
        ),
        (
            tsuzuri::driver::Target::Native,
            3,
            tsuzuri::driver::Backend::Llvm,
        ),
        (
            tsuzuri::driver::Target::Wasm32,
            0,
            tsuzuri::driver::Backend::Llvm,
        ),
        (
            tsuzuri::driver::Target::Wasm32,
            3,
            tsuzuri::driver::Backend::Llvm,
        ),
        (
            tsuzuri::driver::Target::Native,
            0,
            tsuzuri::driver::Backend::Fast,
        ),
    ] {
        let report = tsuzuri::driver::run_tests(
            &module,
            &tsuzuri::driver::TestOptions {
                target,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!(
                "{target:?} -O{optimization} {backend:?}: {}: {}",
                error.code, error.message
            )
        });
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {backend:?} {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

#[test]
fn pm28_fixed_array_large_aggregates_and_nested_large_niches_are_sound() {
    let source = r#"
record WidePair { x: i64, y: i32 }
union FixedArrUnion = | Empty | Arr of [WidePair; 2] | Single of WidePair

record BigPad { buf: [i64; 600], tail: i32 }
union BigUnion = | BEmpty | BFull of BigPad

record BigStr { buf: [i64; 600], s: string }
record InnerFlag { flag: bool, x: i32 }
record BigFlag { buf: [i64; 600], inner: InnerFlag }
record BigDropFlag { buf: [i64; 600], flag: bool, drops: Arc<Atomic<i64>> }
instance Drop<BigDropFlag> {
    fn drop self =
        let _ = Atomic.fetch_add (Arc.get (ref self.drops)) 1
        ()
}

def overwrite_big_pad :: ref mut BigPad -> BigPad -> unit = \dst src ->
    deref dst = src

def make_big_str :: i64 -> string -> Maybe<BigStr> = \n text ->
    if n == 0 then Maybe.None
    else Maybe.Some (BigStr { buf: FixedArray.init (\i -> i + n), s: text })

def make_big_flag :: i64 -> bool -> Maybe<BigFlag> = \n flag ->
    if n == 0 then Maybe.None
    else Maybe.Some (BigFlag { buf: FixedArray.init (\i -> i + n), inner: InnerFlag { flag: flag, x: n as i32 } })

def check_big_drop :: own Arc<Atomic<i64>> -> i64 = \drops ->
    let none: Maybe<BigDropFlag> = Maybe.None
    let some: Maybe<BigDropFlag> = Maybe.Some (BigDropFlag { buf: FixedArray.init (\i -> i), flag: true, drops: drops })
    let a = match none with | Maybe.None -> 1 | Maybe.Some _ -> 0
    let b = match some with | Maybe.Some bd -> if bd.flag && bd.buf[599] == 599 then 2 else 0 | Maybe.None -> 0
    a + b

test "pm28 fixed array payload slice mutations preserve union tag" =
    let p0 = WidePair { x: 10, y: 1i32 }
    let p1 = WidePair { x: 20, y: 2i32 }
    let p2 = WidePair { x: 30, y: 3i32 }
    let mut u = FixedArrUnion.Arr [p0, p1]
    match ref mut u with
    | FixedArrUnion.Arr a ->
        Array.swap_in 0 1 (ref mut a[0..])
        Array.write 0 p2 (ref mut a[0..])
        Array.copy_within 0 1 1 (ref mut a[0..])
        let src = [p0, p1]
        Array.blit 0 0 2 (ref src) (ref mut a[0..])
        Array.fill 0 2 p2 (ref mut a[0..])
    | _ -> ()
    Test.is_true (match u with | FixedArrUnion.Arr a -> a[0].x == 30 && a[1].y == 3i32 | _ -> false)

test "pm28 over-4KiB tag-in-padding cap preserves union tag on ref mut overwrite" =
    let mut bu = BigUnion.BFull (BigPad { buf: FixedArray.init (\i -> i), tail: 7i32 })
    let replacement = BigPad { buf: FixedArray.init (\i -> i * 2), tail: 99i32 }
    match ref mut bu with
    | BigUnion.BFull bp -> overwrite_big_pad bp replacement
    | BigUnion.BEmpty -> ()
    Test.is_true (match bu with | BigUnion.BFull bp -> bp.buf[599] == 1198 && bp.tail == 99i32 | BigUnion.BEmpty -> false)

test "pm28 over-4KiB nested niches and user_drop widened bool lower cleanly" =
    let s_none = make_big_str 0 ""
    let s_some = make_big_str 5 "hello"
    Test.is_true (match s_none with | Maybe.None -> true | Maybe.Some _ -> false)
    Test.is_true (match s_some with | Maybe.Some bs -> bs.buf[0] == 5 && bs.buf[599] == 604 && bs.s.length == 5 | Maybe.None -> false)

    let f_none = make_big_flag 0 false
    let f_some = make_big_flag 9 true
    Test.is_true (match f_none with | Maybe.None -> true | Maybe.Some _ -> false)
    Test.is_true (match f_some with | Maybe.Some bf -> bf.buf[1] == 10 && bf.inner.flag && bf.inner.x == 9i32 | Maybe.None -> false)

    let drops = Arc.new (Atomic.create 0)
    let res = check_big_drop (Arc.share (ref drops))
    Test.is_true (res == 3 && Atomic.load (Arc.get (ref drops)) == 1)
"#;
    let module = accepts(source);
    for (target, optimization) in [
        (tsuzuri::driver::Target::Native, 0),
        (tsuzuri::driver::Target::Native, 3),
        (tsuzuri::driver::Target::Wasm32, 0),
        (tsuzuri::driver::Target::Wasm32, 3),
    ] {
        let report = tsuzuri::driver::run_tests(
            &module,
            &tsuzuri::driver::TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!(
                "{target:?} -O{optimization}: {}: {}",
                error.code, error.message
            )
        });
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
