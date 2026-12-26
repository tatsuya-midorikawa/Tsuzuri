use tsuzuri::{analyze, diagnostic::Diagnostic, llvm};

/// Checks `source`, emits it twice to check determinism, checks its symbols, and returns the
/// native IR.
fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    assert_identifier_symbols(&ir);
    ir
}

/// Fails for an unquoted global name of `ir` that is not an LLVM identifier (A29), naming it.
fn assert_identifier_symbols(ir: &str) {
    if let Some((name, line)) = non_identifier_symbol(ir) {
        panic!("'@{name}' is not an LLVM identifier:\n{line}");
    }
}

/// The first unquoted global name of `ir` (an `@` that no `"` follows) that is neither an LLVM
/// identifier, `[-a-zA-Z$._][-a-zA-Z$._0-9]*`, nor the number of an unnamed global, with its line.
/// Quoted text and comments are skipped, so an `@` inside a string constant or a quoted name is
/// not a symbol. A name runs to the next space or `(),[]{}<>"`, so any other character in it counts.
fn non_identifier_symbol(ir: &str) -> Option<(String, &str)> {
    let starts = |byte: u8| byte.is_ascii_alphabetic() || b"-$._".contains(&byte);
    let continues = |byte: u8| starts(byte) || byte.is_ascii_digit();
    for line in ir.lines() {
        let bytes = line.as_bytes();
        let mut quoted = false;
        let mut at = 0;
        while at < bytes.len() {
            match bytes[at] {
                b'"' => quoted = !quoted,
                b';' if !quoted => break,
                b'@' if !quoted && bytes.get(at + 1) != Some(&b'"') => {
                    let end = bytes[at + 1..]
                        .iter()
                        .position(|byte| {
                            byte.is_ascii_whitespace() || b"(),[]{}<>\"".contains(byte)
                        })
                        .map_or(bytes.len(), |length| at + 1 + length);
                    let name = &bytes[at + 1..end];
                    let numbered = !name.is_empty() && name.iter().all(u8::is_ascii_digit);
                    let identifier = name.first().is_some_and(|&byte| starts(byte))
                        && name.iter().all(|&byte| continues(byte));
                    if !numbered && !identifier {
                        return Some((String::from_utf8_lossy(name).into_owned(), line));
                    }
                    at = end;
                    continue;
                }
                _ => {}
            }
            at += 1;
        }
    }
    None
}

fn diagnostic(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn rejects(source: &str, code: &str) -> Diagnostic {
    let error = diagnostic(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error
}

/// Rejects `source` with `code` and a message that contains `text`.
fn rejects_containing(source: &str, code: &str, text: &str) {
    let error = rejects(source, code);
    assert!(error.message.contains(text), "{source}\n{}", error.message);
}

const SHAPE: &str = "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\nrecord Square { side: i64 }\ninstance Shape<Square> {\n    fn area s = s.side * s.side\n}\n";

fn with_shape(rest: &str) -> String {
    format!("{SHAPE}{rest}")
}

#[test]
fn dyn_is_reserved_keyword() {
    let keyword = diagnostic("let match = 1\n()");
    let error = diagnostic("let dyn = 1\n()");
    assert_eq!((error.code, keyword.code), ("E0002", "E0002"));
}

#[test]
fn dyn_types_parse_and_display() {
    let program = tsuzuri::parser::parse(
        "def f :: ref dyn Shape -> [dyn Shape] -> Maybe<dyn (Shape, Send)> -> i64 = \\a b c -> 0",
    )
    .unwrap();
    assert_eq!(program.dyn_types.len(), 3);
    rejects_containing(
        &with_shape("let x: dyn Shape = 42\n()"),
        "E1003",
        "expected dyn Main.Shape, found",
    );
    rejects_containing(
        &with_shape("def f :: dyn Shape<i64> -> i64 = \\s -> 0"),
        "E0002",
        "dyn takes a class name without type arguments; write dyn Shapes.Shape",
    );
    rejects_containing(
        "let x: dyn = 1\n()",
        "E0002",
        "expected a type class name after dyn",
    );
    // The classes are sorted, so their order does not matter.
    accepts(&with_shape(
        "class Tagged<'a> { def tag :: ref 'a -> i64 }\ninstance Tagged<Square> { fn tag s = s.side }\ndef f :: dyn (Tagged, Shape) -> i64\nfn f shape = Shape.area (ref shape)\ndef g :: dyn (Shape, Tagged) -> i64\nfn g shape = f shape",
    ));
}

#[test]
fn dyn_names_must_be_classes() {
    rejects_containing(
        &with_shape("def f :: dyn Nope -> i64 = \\s -> 0"),
        "E1004",
        "unknown type class 'Nope'; dyn needs a type class such as dyn Shapes.Shape",
    );
    rejects_containing(
        &with_shape("def f :: dyn Square -> i64 = \\s -> 0"),
        "E1004",
        "'Square' is not a type class; dyn needs a type class such as dyn Shapes.Shape",
    );
}

#[test]
fn programs_without_dyn_emit_no_dyn_ir() {
    let ir = accepts(&with_shape(
        "def area_of :: Shape<'a> => ref 'a -> i64 = \\shape -> Shape.area shape\nlet square = Square { side: 3 }\narea_of (ref square)",
    ));
    assert!(!ir.contains("tz.dyn") && !ir.contains("tz.vtable"), "{ir}");
}

#[test]
fn dyn_in_exports_and_externs_is_rejected() {
    rejects(
        &with_shape("export def f :: ref (dyn Shape) -> i64 = \\s -> 0"),
        "E1008",
    );
    assert!(analyze(&with_shape("extern def take :: dyn Shape -> i64\n()")).is_err());
}

#[test]
fn rejects_dyn_incompatible_classes() {
    for (declarations, ty, reason) in [
        (
            "class Same<'a> { def same :: ref 'a -> ref 'a -> bool }",
            "dyn Same",
            "method Main.Same.same uses the class type outside its first parameter",
        ),
        (
            "class Make<'a> { def make :: i64 -> 'a }",
            "dyn Make",
            "method Main.Make.make does not take the class type by value, ref, or ref mut as its first parameter",
        ),
        (
            "class Late<'a> { def late :: i64 -> ref 'a -> i64 }",
            "dyn Late",
            "does not take the class type",
        ),
        (
            "class Nested<'a> { def nested :: ref ['a] -> i64 }",
            "dyn Nested",
            "does not take the class type",
        ),
        ("", "dyn Copy", "Copy has no methods to dispatch"),
        ("", "dyn Integer", "Integer has no methods to dispatch"),
        (
            "",
            "dyn Eq",
            "method Eq.eq uses the class type outside its first parameter",
        ),
        (
            "",
            "dyn Ord",
            "uses the class type outside its first parameter",
        ),
        (
            "",
            "dyn Add",
            "uses the class type outside its first parameter",
        ),
        (
            "class Eq<'a> => Keyed<'a> { def key :: ref 'a -> i64 }",
            "dyn Keyed",
            "method Eq.eq uses the class type outside its first parameter",
        ),
        (
            "class Copy<'a> => Plain<'a> { def plain :: ref 'a -> i64 }",
            "dyn Plain",
            "superclass Copy needs the Copy marker",
        ),
        (
            "class Functor<'f: * -> *> { def map :: ('a -> 'b) -> 'f<'a> -> 'f<'b> }",
            "dyn Functor",
            "Main.Functor is higher-kinded",
        ),
        (
            "",
            "dyn Drop",
            "Drop runs by itself when a value is dropped",
        ),
    ] {
        let source = format!("{declarations}\ndef f :: {ty} -> i64 = \\s -> 0");
        let error = rejects(&source, "E1028");
        assert!(
            error
                .message
                .starts_with(&format!("{} is not allowed: ", ty.replace("Main.", "")))
                || error.message.contains(" is not allowed: "),
            "{source}\n{}",
            error.message
        );
        assert!(
            error.message.contains(reason),
            "{source}\n{}",
            error.message
        );
        assert!(
            error.message.contains("use a generic function with"),
            "{}",
            error.message
        );
    }
    // With the marker, a superclass `Copy` is satisfied by the vtable's clone slot (Phase 2).
    accepts(
        "class Copy<'a> => Plain<'a> { def plain :: ref 'a -> i64 }\nrecord Point { x: i64 }\ninstance Plain<Point> { fn plain p = p.x }\ndef f :: i64\nfn f =\n    let point: dyn (Plain, Copy) = Dyn.of (Point { x: 4 })\n    Plain.plain (ref point)",
    );
    rejects_containing(
        &with_shape(
            "def f {r} :: ref {r} i64 -> dyn (Shape, Send) {r}\nfn f side = Dyn.of (Square { side: deref side })",
        ),
        "E1028",
        "a dyn value with a region holds borrows, so it cannot be Send",
    );
}

const NAMED: &str = "class Named<'a> { def id :: ref 'a -> i64 }\nclass Named<'a> => Shape<'a> {\n    def area :: ref 'a -> i64\n    def describe :: ref 'a -> i64 = \\shape -> Shape.area shape * 1000 + Named.id shape\n}\nrecord Square { side: i64 }\ninstance Named<Square> { fn id _s = 1 }\ninstance Shape<Square> { fn area s = s.side * s.side }\n";

#[test]
fn superclass_and_default_methods_are_dispatched() {
    let ir = accepts(&format!(
        "{NAMED}def total :: ref (dyn Shape) -> i64 = \\s -> Shape.describe s + Named.id s\ndef make :: i64 -> dyn Shape = \\side -> Dyn.of (Square {{ side: side }})"
    ));
    // Slot 0 is Named.id, slot 1 Shape.area, and slot 2 the default method describe.
    for slot in [0, 2] {
        assert!(
            ir.contains(&format!(
                "getelementptr inbounds {{ ptr, ptr, i64, i64, [3 x ptr] }}, ptr %v1, i32 0, i32 4, i64 {slot}"
            )),
            "{ir}"
        );
    }
    assert!(
        ir.contains("@\"tz.vtable.Main.Shape[Main.Square]\""),
        "{ir}"
    );
}

#[test]
fn user_instances_for_dyn_heads() {
    accepts(&format!(
        "{NAMED}class Tagged<'a> {{ def tag :: ref 'a -> i64 }}\ninstance Tagged<dyn Shape> {{ fn tag shape = Shape.area shape + 7 }}\ndef f :: dyn Shape -> i64\nfn f shape =\n    let tagged: dyn Tagged = Dyn.of shape\n    Tagged.tag (ref tagged)"
    ));
    rejects(
        &format!("{NAMED}instance Shape<dyn Shape> {{ fn area _s = 0 }}"),
        "E1016",
    );
}

#[test]
fn generic_functions_instantiate_once_for_dyn() {
    let mut source = String::from(
        "class Shape<'a> { def area :: ref 'a -> i64 }\ndef area_of :: Shape<'a> => ref 'a -> i64 = \\s -> Shape.area s\n",
    );
    for index in 0..5 {
        source.push_str(&format!(
            "record R{index} {{ v: i64 }}\ninstance Shape<R{index}> {{ fn area r = r.v + {index} }}\n"
        ));
    }
    let mut dynamic = source.clone();
    let mut direct = source;
    dynamic.push_str("def f :: i64\nfn f =\n    let mut total = 0i64\n");
    direct.push_str("def f :: i64\nfn f =\n    let mut total = 0i64\n");
    for index in 0..5 {
        dynamic.push_str(&format!(
            "    let s{index}: dyn Shape = Dyn.of (R{index} {{ v: {index} }})\n    total = total + area_of (ref s{index})\n"
        ));
        direct.push_str(&format!(
            "    let s{index} = R{index} {{ v: {index} }}\n    total = total + area_of (ref s{index})\n"
        ));
    }
    dynamic.push_str("    total");
    direct.push_str("    total");
    let count = |ir: &str| {
        ir.matches("define internal fastcc i64 @tz.fn.Main.area_of")
            .count()
    };
    assert_eq!(count(&accepts(&dynamic)), 1);
    assert_eq!(count(&accepts(&direct)), 5);
}

#[test]
fn dyn_of_needs_expected_dyn_type() {
    for source in [
        "let s = Dyn.of (Square { side: 1 })\n()",
        "let f = Dyn.of\n()",
        "let s: dyn Shape = Square { side: 1 } |> Dyn.of\n()",
    ] {
        let error = rejects(&with_shape(source), "E1015");
        assert!(error.message.starts_with("Dyn.of "), "{}", error.message);
    }
    rejects_containing(
        &with_shape("let s = Dyn.of (Square { side: 1 })\n()"),
        "E1015",
        "Dyn.of needs an expected dyn type here; annotate the binding, parameter, or field, for example let shape: dyn Shapes.Shape = Dyn.of value",
    );
    rejects_containing(
        &with_shape("let f = Dyn.of\n()"),
        "E1015",
        "Dyn.of must be applied to exactly one argument where a dyn type is expected",
    );
}

#[test]
fn dyn_of_needs_an_instance() {
    let direct = diagnostic(&with_shape("let n = 42\nShape.area (ref n)"));
    let stored = diagnostic(&with_shape("let s: dyn Shape = Dyn.of 42\n()"));
    assert_eq!(stored.code, direct.code, "{}", stored.message);
    // A Copy dyn type needs a Copy value.
    rejects(
        &with_shape(
            "record Label { text: string }\ninstance Shape<Label> { fn area l = l.text.length }\nlet s: dyn (Shape, Copy) = Dyn.of (Label { text: \"a\" })\n()",
        ),
        "E1005",
    );
}

#[test]
fn dyn_rejects_borrowed_data() {
    let source = with_shape(
        "record View { value: ref i64 }\ninstance Shape<View> { fn area v = deref v.value }\ndef f :: i64\nfn f =\n    let number = 4\n    let shape: dyn Shape = Dyn.of (View { value: ref number })\n    Shape.area (ref shape)",
    );
    let error = diagnostic(&source);
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert!(
        error.message.contains("cannot hold borrowed data"),
        "{}",
        error.message
    );
    // Generic code is checked where specialization makes the stored type concrete, upcasts too.
    let view =
        "record View { value: ref i64 }\ninstance Shape<View> { fn area v = deref v.value }\n";
    rejects_containing(
        &with_shape(&format!(
            "{view}def wrap :: Shape<'a> => 'a -> dyn Shape\nfn wrap x = Dyn.of x\ndef f :: i64\nfn f =\n    let number = 4\n    let shape = wrap (View {{ value: ref number }})\n    Shape.area (ref shape)"
        )),
        "E1013",
        "a dyn value without a region cannot hold borrowed data, and Main.View holds borrows",
    );
    rejects_containing(
        &with_shape(&format!(
            "{view}def lift {{r}} :: ref {{r}} i64 -> dyn Shape {{r}}\nfn lift value = Dyn.of (View {{ value: value }})\ndef wrap :: Shape<'a> => 'a -> dyn Shape\nfn wrap x = Dyn.of x\ndef f :: i64\nfn f =\n    let number = 4\n    let shape = wrap (lift (ref number))\n    Shape.area (ref shape)"
        )),
        "E1013",
        "cannot hold borrowed data",
    );
}

#[test]
fn borrowed_dyn_values_keep_their_loans() {
    let view = "record View {r} { value: ref {r} i64 }\ninstance Shape<View> { fn area v = deref v.value }\ndef view {r} :: ref {r} i64 -> dyn Shape {r}\nfn view value = Dyn.of (View { value: value })\n";
    accepts(&with_shape(&format!(
        "{view}def f :: i64\nfn f =\n    let number = 4\n    let shape = view (ref number)\n    Shape.area (ref shape)"
    )));
    // The dyn value borrows `number`, which cannot change while it lives.
    rejects(
        &with_shape(&format!(
            "{view}def f :: i64\nfn f =\n    let mut number = 4\n    let shape = view (ref number)\n    number = 5\n    Shape.area (ref shape)"
        )),
        "E1014",
    );
    // Named regions stay out of local annotations.
    rejects(
        &with_shape(&format!(
            "{view}def f :: i64\nfn f =\n    let number = 4\n    let shape: dyn Shape {{r}} = view (ref number)\n    0"
        )),
        "E1013",
    );
    // Exclusive borrows never go into a dyn value.
    rejects(
        &with_shape(
            "record Counter {r} { value: ref mut {r} i64 }\ninstance Shape<Counter> { fn area c = deref c.value }\ndef wrap {r} :: ref mut {r} i64 -> dyn Shape {r}\nfn wrap value = Dyn.of (Counter { value: value })",
        ),
        "E1013",
    );
}

#[test]
fn dyn_values_are_owned() {
    let label =
        "record Label { text: string }\ninstance Shape<Label> { fn area l = l.text.length }\n";
    rejects(
        &with_shape(&format!(
            "{label}def f :: i64\nfn f =\n    let label = Label {{ text: \"abc\" }}\n    let boxed: dyn Shape = Dyn.of label\n    label.text.length"
        )),
        "E1012",
    );
    rejects(
        &with_shape(
            "def take :: dyn Shape -> i64\nfn take s = Shape.area (ref s)\ndef f :: i64\nfn f =\n    let boxed: dyn Shape = Dyn.of (Square { side: 3 })\n    take boxed + take boxed",
        ),
        "E1012",
    );
    // Only a Copy dyn type is Copy.
    let string = diagnostic(
        "def twice :: Copy<'a> => 'a -> i64\nfn twice _x = 0\ndef f :: string -> i64\nfn f x = twice x",
    );
    let stored = diagnostic(&with_shape(
        "def twice :: Copy<'a> => 'a -> i64\nfn twice _x = 0\ndef f :: dyn Shape -> i64\nfn f x = twice x",
    ));
    assert_eq!(stored.code, string.code, "{}", stored.message);
    accepts(&with_shape(
        "def twice :: Copy<'a> => 'a -> i64\nfn twice _x = 0\ndef f :: dyn (Shape, Copy) -> i64\nfn f x = twice x",
    ));
    // A reusable function value cannot capture a dyn value without a clone slot.
    let owned = diagnostic(
        "def f :: Owned.Function<unit, i64> -> i64\nfn f t =\n    let g = \\k -> k\n    let h = \\k -> { let u = t; k }\n    h 1",
    );
    let stored = diagnostic(&with_shape(
        "def f :: dyn Shape -> i64\nfn f s =\n    let h = \\k -> Shape.area (ref s) * k\n    h 1 + h 2",
    ));
    assert_eq!(stored.code, owned.code, "{}", stored.message);
    accepts(&with_shape(
        "def f :: dyn (Shape, Copy) -> i64\nfn f s =\n    let h = \\k -> Shape.area (ref s) * k\n    h 1 + h 2",
    ));
    // A tzroutine takes only a Send dyn value.
    assert!(
        analyze(&with_shape(
            "def f :: dyn Shape -> i64\nfn f s =\n    tzroutine { let _area = Shape.area (ref s) }\n    0"
        ))
        .is_err()
    );
    accepts(&with_shape(
        "def f :: dyn (Shape, Send) -> i64\nfn f s =\n    tzroutine { let _area = Shape.area (ref s) }\n    0",
    ));
}

#[test]
fn builtin_instances_fill_vtables() {
    let ir = accepts(
        "def f :: i64 -> string\nfn f x =\n    let shown: dyn Display = Dyn.of x\n    str shown",
    );
    assert!(ir.contains("@\"tz.vtable.Display[i64]\""), "{ir}");
    accepts(
        "record Point { x: i64 } deriving (Display)\ndef f :: string\nfn f =\n    let shown: dyn Display = Dyn.of (Point { x: 1 })\n    str shown",
    );
}

#[test]
fn vtables_are_unique_and_deterministic() {
    let ir = accepts(&with_shape(
        "record Rect { w: i64, h: i64 }\ninstance Shape<Rect> { fn area r = r.w * r.h }\ndef a :: dyn Shape = Dyn.of (Square { side: 2 })\ndef b :: dyn Shape = Dyn.of (Rect { w: 2, h: 3 })\ndef c :: dyn Shape = Dyn.of (Square { side: 4 })",
    ));
    assert_eq!(ir.matches("\n@\"tz.vtable.").count(), 2, "{ir}");
    // PM19: 8-byte Copy `Square` is inline (`drop` slot is null), while 16-byte `Rect` is heap-boxed.
    assert_eq!(
        ir.matches("define internal void @\"tz.dyn.drop[").count(),
        1,
        "{ir}"
    );
    assert!(
        ir.contains("@\"tz.vtable.Main.Shape[Main.Square]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [1 x ptr] } { ptr null, ptr null,"),
        "{ir}"
    );
}

#[test]
fn accepts_dyn_values_in_collections() {
    accepts(&with_shape(
        "record Bag { items: [dyn Shape] }\ninstance Shape<Bag> { fn area b = b.items.length }\ndef f :: i64\nfn f =\n    let items: [dyn Shape] = [Dyn.of (Square { side: 1 }), Dyn.of (Square { side: 2 })]\n    let maybe: Maybe<dyn Shape> = Some (Dyn.of (Square { side: 3 }))\n    let bag: dyn Shape = Dyn.of (Bag { items: items })\n    let empty: Vec<dyn Shape> = Vec.empty()\n    Shape.area (ref bag) + empty.length + (match maybe with\n        | Some s -> Shape.area (ref s)\n        | None -> 0)",
    ));
}

#[test]
fn marked_dyn_type_arguments_spell_identifier_symbols() {
    // A dyn type's markers are `+copy`, `+send` and `+ref` in its spelling; a builtin's symbol
    // writes each `+` as `$P` (A29 D1), so `accepts` finds only identifiers. A channel carries
    // Send dyn values, so the Copy one alone and the borrowed one (which cannot be Send) go into a
    // Vec. `Domain.run` cannot make a dyn value (E1038), so no `@tz.domain.thunk.` names one.
    let ir = accepts(&with_shape(
        "record Ruler {r} { side: ref {r} i64 }
instance Shape<Ruler> { fn area r = deref r.side * deref r.side }
def measure {r} :: ref {r} i64 -> dyn Shape {r}
fn measure side = Dyn.of (Ruler { side: side })
def sent :: i64 -> i64
fn sent x =
    let shapes: Channel<dyn (Shape, Send)> = Channel.make 2
    let other = Channel.share shapes
    let out = Channel.send_only shapes
    let input = Channel.receive_only shapes
    SendOnly.send out (Dyn.of (Square { side: x }))
    Channel.send other (Dyn.of (Square { side: x + 1 }))
    let spare: dyn (Shape, Send) = Dyn.of (Square { side: 0 })
    let first = select
        | recv shape from input -> match shape with | Maybe.Some s -> Shape.area (ref s) | Maybe.None -> 0
        | send spare to shapes -> 0
    SendOnly.close out
    let mut total = first
    for shape in shapes do
        total = total + Shape.area (ref shape)
    total
def copied :: i64 -> i64
fn copied x =
    let shapes: Channel<dyn (Shape, Copy, Send)> = Channel.make 1
    Channel.send shapes (Dyn.of (Square { side: x }))
    Channel.close shapes
    match Channel.recv shapes with
    | Maybe.Some shape -> Shape.area (ref shape)
    | Maybe.None -> 0
def copies :: i64 -> i64
fn copies x =
    let shape: dyn (Shape, Copy) = Dyn.of (Square { side: x })
    let shapes: Vec<dyn (Shape, Copy)> = Vec.push shape (Vec.empty())
    shapes.length
def borrowed :: i64 -> i64
fn borrowed x =
    let shape = measure (ref x)
    let shapes = Vec.push shape (Vec.empty())
    shapes.length",
    ));
    for symbol in [
        "@tz.builtin.Channel.make.dyn$LMain.Shape$Psend$R(",
        "@tz.builtin.Channel.make.dyn$LMain.Shape$Pcopy$Psend$R(",
        "@tz.builtin.Vec.empty.dyn$LMain.Shape$Pcopy$R(",
        "@tz.builtin.Vec.empty.dyn$LMain.Shape$Pref$R(",
    ] {
        assert!(ir.contains(symbol), "{symbol}\n{ir}");
    }
    // The check finds a marker that reaches a symbol unescaped, and skips quoted text and comments.
    assert_eq!(
        non_identifier_symbol(
            "  call void @tz.builtin.Channel.send.dyn$LMain.Shape+send$R(ptr %v1)"
        )
        .map(|(name, _)| name),
        Some("tz.builtin.Channel.send.dyn$LMain.Shape+send$R".into())
    );
    assert_eq!(
        non_identifier_symbol(
            "@\"tz.vtable.Main.Shape+send[Main.Square]\" = c\"a@b+c\" ; @+\n  store ptr @0, ptr @tz.x-1.$y"
        ),
        None
    );
}

#[test]
fn dyn_values_count_two_pointers_in_the_value_limit() {
    // Data and vtable pointers: 16 bytes in records and signatures alike (64 KiB, E1010).
    for (accepted, rejected) in [
        (
            "record R { m: [[dyn Shape; 1024]; 4] }",
            "record R { m: [[dyn Shape; 1024]; 5] }",
        ),
        (
            "def f :: [[dyn Shape; 1024]; 4] -> i64\nfn f m = m.length",
            "def f :: [[dyn Shape; 1024]; 5] -> i64\nfn f m = m.length",
        ),
    ] {
        accepts(&with_shape(accepted));
        rejects(&with_shape(rejected), "E1010");
    }
}

#[test]
fn display_and_hash_dispatch_user_instances() {
    let ir = accepts(
        "record Point { x: i64, y: i64 } deriving (Display, Hash)\ndef f :: string\nfn f =\n    let shown: dyn Display = Dyn.of (Point { x: 1, y: 2 })\n    let hashed: dyn Hash = Dyn.of (Point { x: 1, y: 2 })\n    str shown + str (Hash.hash (ref hashed))",
    );
    assert!(ir.contains("@\"tz.vtable.Display[Main.Point]\""), "{ir}");
    assert!(ir.contains("@\"tz.vtable.Hash[Main.Point]\""), "{ir}");
}

#[test]
fn deriving_rejects_dyn_fields() {
    let function = diagnostic("record Holder { f: i64 -> i64 } deriving (Eq)");
    let stored = diagnostic(&with_shape(
        "record Holder { shape: dyn Shape } deriving (Eq)",
    ));
    assert_eq!(stored.code, function.code, "{}", stored.message);
}

#[test]
fn several_classes_and_upcasts() {
    let source = |body: &str| {
        format!(
            "{NAMED}class Tagged<'a> {{ def tag :: ref 'a -> i64 }}\ninstance Tagged<Square> {{ fn tag s = s.side + 100 }}\n{body}"
        )
    };
    let ir = accepts(&source(
        "def f :: i64 -> i64\nfn f x =\n    let both: dyn (Shape, Tagged) = Dyn.of (Square { side: x })\n    let shape: dyn Shape = Dyn.of both\n    let named: dyn Named = Dyn.of shape\n    Named.id (ref named)",
    ));
    // The vtables of (Shape, Tagged) and Shape hold upcast tables; Named's has none.
    assert!(ir.contains("@\"tz.vtable.Main.Shape,Main.Tagged[Main.Square]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [4 x ptr], [1 x ptr] }"), "{ir}");
    assert!(ir.contains("@\"tz.vtable.Main.Shape[Main.Square]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [3 x ptr], [1 x ptr] }"), "{ir}");
    assert!(ir.contains("@\"tz.vtable.Main.Named[Main.Square]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [1 x ptr] }"), "{ir}");
    // An upcast does not store the value again.
    let upcast = &ir[ir
        .find("define internal fastcc i64 @tz.fn.Main.f(")
        .unwrap()..];
    let upcast = &upcast[..upcast.find("\n}").unwrap()];
    assert_eq!(
        upcast.matches("@tz.fn.$builtin.Dyn.of").count(),
        3,
        "{upcast}"
    );
    // A class that the value does not dispatch needs an instance.
    rejects(
        &source(
            "def f :: dyn Named -> i64\nfn f named =\n    let shape: dyn Shape = Dyn.of named\n    0",
        ),
        "E1005",
    );
}

#[test]
fn dyn_breaks_type_growing_recursion() {
    let base = "class Shape<'a> { def area :: ref 'a -> i64 }\nrecord Wrap<'a> { inner: 'a }\ninstance Shape<i64> { fn area n = deref n }\ninstance Shape<'a> => Shape<Wrap<'a>> { fn area w = Shape.area (ref w.inner) + 1 }\n";
    accepts(&format!(
        "{base}def rec deep :: dyn Shape -> i64 -> i64\nfn rec deep x n = if n == 0 then Shape.area (ref x) else deep (Dyn.of (Wrap {{ inner: x }})) (n - 1)\ndef f :: i64\nfn f = deep (Dyn.of 1i64) 3"
    ));
    rejects(
        &format!(
            "{base}def rec deep :: Shape<'a> => 'a -> i64 -> i64\nfn rec deep x n = if n == 0 then Shape.area (ref x) else deep (Wrap {{ inner: x }}) (n - 1)\ndef f :: i64\nfn f = deep 1i64 3"
        ),
        "E1017",
    );
}

#[test]
fn runtime_fixture_lowers_for_both_targets() {
    let module = tsuzuri::analyze_modules(&[
        ("Shapes.tt", include_str!("fixtures/dyn_dispatch/Shapes.tt")),
        ("Main.tz", include_str!("fixtures/dyn_dispatch/Main.tz")),
    ])
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("%tz.dyn = type { ptr, ptr }"), "{ir}");
        assert_identifier_symbols(&ir);
    }
}

#[test]
fn pm19_inline_sbo_respects_target_pointer_width_and_zero_allocs() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // S1: on 64-bit native, 0B/1B/4B/8B Copy types are inline (`drop == null`), while 16B is heap.
    // On wasm32 (4-byte pointers), 0B/1B/4B are inline, while 8B (`i64`, `Square`) MUST stay heap!
    let ir_source = r#"class Shape<'a> {
    def area :: ref 'a -> i64
}
record Empty {}
record Square { side: i64 }
record Rect { w: i64, h: i64 }
instance Shape<unit> { fn area _u = 1 }
instance Shape<Empty> { fn area _e = 2 }
instance Shape<bool> { fn area b = if deref b then 3 else 0 }
instance Shape<i32> { fn area n = deref n as i64 }
instance Shape<i64> { fn area n = deref n }
instance Shape<Square> { fn area s = s.side * s.side }
instance Shape<Rect> { fn area r = r.w * r.h }
export def touch :: i64
fn touch =
    let a: dyn Shape = Dyn.of ()
    let b: dyn Shape = Dyn.of (Empty {})
    let c: dyn Shape = Dyn.of true
    let d: dyn Shape = Dyn.of 4i32
    let e: dyn Shape = Dyn.of 5i64
    let f: dyn Shape = Dyn.of (Square { side: 6 })
    let g: dyn Shape = Dyn.of (Rect { w: 2, h: 3 })
    Shape.area (ref a) + Shape.area (ref b) + Shape.area (ref c) + Shape.area (ref d) + Shape.area (ref e) + Shape.area (ref f) + Shape.area (ref g)
"#;
    let ir_mod = analyze(ir_source).unwrap();
    let native_ir = llvm::emit_target(&ir_mod, llvm::Entry::Library, false).unwrap();
    let wasm_ir = llvm::emit_target(&ir_mod, llvm::Entry::Library, true).unwrap();
    for inline_type in ["unit", "Main.Empty", "bool", "i32"] {
        assert!(
            native_ir.contains(&format!(
                "@\"tz.vtable.Main.Shape[{inline_type}]\" = internal unnamed_addr constant {{ ptr, ptr, i64, i64, [1 x ptr] }} {{ ptr null, ptr null,"
            )),
            "native {inline_type} should be inline:\n{native_ir}"
        );
        assert!(
            wasm_ir.contains(&format!(
                "@\"tz.vtable.Main.Shape[{inline_type}]\" = internal unnamed_addr constant {{ ptr, ptr, i64, i64, [1 x ptr] }} {{ ptr null, ptr null,"
            )),
            "wasm32 {inline_type} should be inline:\n{wasm_ir}"
        );
    }
    for word8_type in ["i64", "Main.Square"] {
        assert!(
            native_ir.contains(&format!(
                "@\"tz.vtable.Main.Shape[{word8_type}]\" = internal unnamed_addr constant {{ ptr, ptr, i64, i64, [1 x ptr] }} {{ ptr null, ptr null,"
            )),
            "native {word8_type} should be inline:\n{native_ir}"
        );
        assert!(
            wasm_ir.contains(&format!(
                "@\"tz.vtable.Main.Shape[{word8_type}]\" = internal unnamed_addr constant {{ ptr, ptr, i64, i64, [1 x ptr] }} {{ ptr @\"tz.dyn.drop[{word8_type}]\","
            )),
            "wasm32 {word8_type} must stay heap-boxed (S1):\n{wasm_ir}"
        );
    }
    assert!(
        native_ir.contains("@\"tz.vtable.Main.Shape[Main.Rect]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [1 x ptr] } { ptr @\"tz.dyn.drop[Main.Rect]\","),
        "native 16B Rect must stay heap-boxed:\n{native_ir}"
    );

    // End-to-end runtime verification on Native & Wasm32 at -O0 and -O3:
    // mixed [dyn Shape] with 0B (`unit`, `Empty`), 1B (`bool`), 4B (`i32`), 8B (`i64`, `Square`),
    // 16B (`Rect`), `ref mut` in-place mutation, by-value `own` dispatch, Clone, Drop, multi-trait
    // upcast (S2), and exact `Alloc` counts (0 allocs for inline types!).
    let runtime_suite = |word8_allocs: i64| {
        format!(
            r#"class Named<'a> {{
    def tag :: ref 'a -> i64
}}
class Named<'a> => Shape<'a> {{
    def area :: ref 'a -> i64
    def bump :: ref mut 'a -> i64 -> unit
    def into_area :: 'a -> i64
}}
class Extra<'a> {{
    def bonus :: ref 'a -> i64
}}

record Empty {{}}
record Square {{ side: i64 }}
record Rect {{ w: i64, h: i64 }}

instance Named<unit> {{ fn tag _u = 1 }}
instance Shape<unit> {{
    fn area _u = 10
    fn bump _u _d = ()
    fn into_area _u = 11
}}
instance Extra<unit> {{ fn bonus _u = 100 }}

instance Named<Empty> {{ fn tag _e = 2 }}
instance Shape<Empty> {{
    fn area _e = 20
    fn bump _e _d = ()
    fn into_area _e = 21
}}

instance Named<bool> {{ fn tag b = if deref b then 3 else 30 }}
instance Shape<bool> {{
    fn area b = if deref b then 31 else 32
    fn bump b _d = {{ deref b = !deref b; }}
    fn into_area b = if b then 33 else 34
}}

instance Named<i32> {{ fn tag n = deref n as i64 }}
instance Shape<i32> {{
    fn area n = (deref n as i64) * 2
    fn bump n d = {{ deref n = deref n + d as i32; }}
    fn into_area n = (n as i64) * 3
}}
instance Extra<i32> {{ fn bonus n = (deref n as i64) + 100 }}

instance Named<i64> {{ fn tag n = deref n }}
instance Shape<i64> {{
    fn area n = deref n * 10
    fn bump n d = {{ deref n = deref n + d; }}
    fn into_area n = n * 10 + 1
}}

instance Named<Square> {{ fn tag s = s.side }}
instance Shape<Square> {{
    fn area s = s.side * s.side
    fn bump s d = {{ deref s = Square {{ side: s.side + d }}; }}
    fn into_area s = s.side * s.side + 1
}}
instance Extra<Square> {{ fn bonus s = s.side + 1000 }}

instance Named<Rect> {{ fn tag r = r.w + r.h }}
instance Shape<Rect> {{
    fn area r = r.w * r.h
    fn bump r d = {{ deref r = Rect {{ w: r.w + d, h: r.h }}; }}
    fn into_area r = r.w * r.h + 1
}}
instance Extra<Rect> {{ fn bonus r = r.w * 100 + r.h }}

def run_small_inline :: unit -> i64
fn run_small_inline _u =
    let a: dyn (Shape, Copy) = Dyn.of ()
    let b: dyn (Shape, Copy) = Dyn.of (Empty {{}})
    let mut c: dyn (Shape, Copy) = Dyn.of true
    let mut d: dyn (Shape, Copy) = Dyn.of 7i32
    // Clone inline Copy dyn values (0 allocs!)
    let a2 = a
    let d2 = d
    Shape.bump (ref mut c) 1
    Shape.bump (ref mut d) 3
    let sum = Shape.area (ref a) + Shape.area (ref a2) + Shape.area (ref b) + Shape.area (ref c) + Shape.area (ref d) + Shape.area (ref d2)
    sum + Shape.into_area a + Shape.into_area b + Shape.into_area c + Shape.into_area d

def run_word8_and_upcast :: unit -> i64
fn run_word8_and_upcast _u =
    let mut n: dyn (Shape, Copy) = Dyn.of 123456789012i64
    let n2 = n
    Shape.bump (ref mut n) 1
    let mut sq: dyn (Shape, Extra, Copy) = Dyn.of (Square {{ side: 5 }})
    let sq_copy = sq
    Shape.bump (ref mut sq) 2
    let bonus = Extra.bonus (ref sq)
    let up_shape: dyn (Shape, Copy) = Dyn.of sq
    let up_named: dyn Named = Dyn.of up_shape
    let sq_copy_shape: dyn Shape = Dyn.of sq_copy
    let r: dyn (Shape, Extra, Copy) = Dyn.of (Rect {{ w: 4, h: 6 }})
    let r2 = r
    let r_shape: dyn Shape = Dyn.of r
    let r_bonus = Extra.bonus (ref r2)
    let p1 = if Shape.area (ref n) == 1234567890130 && Shape.area (ref n2) == 1234567890120 then 1 else 0
    let p2 = if bonus == 1007 && Named.tag (ref up_named) == 7 && Shape.into_area sq_copy_shape == 26 then 10 else 0
    let p3 = if Shape.area (ref r_shape) == 24 && r_bonus == 406 && Shape.into_area r_shape == 25 then 100 else 0
    p1 + p2 + p3

test "0B/1B/4B Copy dyn values allocate 0 bytes across create, mutate, clone, consume, and drop" =
    let start = Alloc.snapshot ()
    let score = run_small_inline ()
    let used = Alloc.since start
    // a:10 + a2:10 + b:20 + c(false):32 + d(10):20 + d2(7):14 = 106
    // into_area: a:11 + b:21 + c(false):34 + d(10):30 = 96 -> total 202
    Test.is_true (score == 202 && used.allocs == 0 && used.frees == 0 && used.bytes == 0)

test "8B and 16B dyn values preserve value semantics, upcasts, mutation, and leak-free allocs" =
    let start = Alloc.snapshot ()
    let score = run_word8_and_upcast ()
    let used = Alloc.since start
    // Rect + r2 clone = 2 heap allocs on native; on wasm32, i64+n2+Square+sq_copy add 4 more = 6.
    Test.is_true (score == 111 && used.allocs == {word8_allocs} && used.frees == {word8_allocs})

def run_mixed :: unit -> i64
fn run_mixed _u =
    let items: [dyn Shape] = [
        Dyn.of (),
        Dyn.of (Empty {{}}),
        Dyn.of true,
        Dyn.of 4i32,
        Dyn.of 5i64,
        Dyn.of (Square {{ side: 6 }}),
        Dyn.of (Rect {{ w: 3, h: 7 }})
    ]
    let mut acc = 0i64
    for idx in 0i64 ..= (items.length - 1) do
        acc = acc + Shape.area (ref items[idx]) + Named.tag (ref items[idx])
    acc

test "mixed [dyn Shape] dispatches across 0B, 1B, 4B, 8B, and 16B types without leaking" =
    let start = Alloc.snapshot ()
    let total = run_mixed ()
    let used = Alloc.since start
    // areas: 10+20+31+8+50+36+21 = 176; tags: 1+2+3+4+5+6+10 = 31; total = 207
    Test.is_true (total == 207 && used.allocs == used.frees)
"#
        )
    };

    for (target, word8_allocs) in [(Target::Native, 2), (Target::Wasm32, 6)] {
        let module = analyze(&runtime_suite(word8_allocs)).unwrap();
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
            assert_eq!(report.results.len(), 3);
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}",
                    result.case.name,
                    result.failure
                );
            }
        }
    }
}

#[test]
fn pm19_consuming_and_borrowed_reference_payloads_slice_and_utf8() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Regression for consuming (`own 'a`) and borrowing (`ref 'a`) dyn methods when the stored
    // type itself is a reference (`ref [i64]`, `ref utf8string`, inline `ref i64`) in a
    // region-bearing `dyn Measure {r}`, plus owned `[i64]` and `utf8string`.
    let source = r#"class Measure<'a> {
    def peek :: ref 'a -> i64
    def consume :: own 'a -> i64
}

instance Measure<ref [i64]> {
    fn peek s =
        let xs = deref s
        xs.length * 100 + xs[0] * 10 + xs[xs.length - 1]
    fn consume xs = xs.length * 1000 + Array.sum xs
}

instance Measure<ref utf8string> {
    fn peek s =
        let t = deref s
        let bs = Utf8String.as_bytes t
        Utf8String.len t * 100 + (bs[0] as i64)
    fn consume t =
        let bs = Utf8String.as_bytes t
        Utf8String.len t * 1000 + (bs[bs.length - 1] as i64)
}

instance Measure<ref i64> {
    fn peek r = deref (deref r) * 2
    fn consume r = deref r * 3 + 1
}

instance Measure<[i64]> {
    fn peek xs = xs.length * 10 + Array.sum xs
    fn consume xs = Array.sum (ref xs) + 5
}

instance Measure<utf8string> {
    fn peek t = Utf8String.len t + 7
    fn consume t = Utf8String.len (ref t) + 11
}

def box_slice {r} :: ref {r} [i64] -> dyn Measure {r}
fn box_slice s = Dyn.of s

def box_u8 {r} :: ref {r} utf8string -> dyn Measure {r}
fn box_u8 t = Dyn.of t

def box_i64_ref {r} :: ref {r} i64 -> dyn Measure {r}
fn box_i64_ref p = Dyn.of p

def run_ref_slice :: ref [i64] -> i64
fn run_ref_slice xs =
    let d = box_slice xs
    let p = Measure.peek (ref d)
    let c = Measure.consume d
    p * 100000 + c

def run_ref_utf8 :: ref utf8string -> i64
fn run_ref_utf8 t =
    let d = box_u8 t
    let p = Measure.peek (ref d)
    let c = Measure.consume d
    p * 100000 + c

def run_ref_i64 :: ref i64 -> i64
fn run_ref_i64 n =
    let d = box_i64_ref n
    let p = Measure.peek (ref d)
    let c = Measure.consume d
    p * 1000 + c

def run_owned :: unit -> i64
fn run_owned _u =
    let da: dyn Measure = Dyn.of [10i64, 20i64, 30i64]
    let pa = Measure.peek (ref da)
    let ca = Measure.consume da
    let du: dyn Measure = Dyn.of u8"hello"
    let pu = Measure.peek (ref du)
    let cu = Measure.consume du
    pa * 10000 + ca * 100 + pu + cu

test "consuming and borrowing ref [i64] and ref utf8string in region-bearing dyn" =
    let nums = [4i64, 5i64, 6i64, 7i64]
    let text = u8"Az"
    let start = Alloc.snapshot ()
    let slice_res = run_ref_slice (ref nums[1..4])
    let utf8_res = run_ref_utf8 (ref text)
    let owned_res = run_owned ()
    let used = Alloc.since start
    // slice [5, 6, 7]: peek = 3*100 + 5*10 + 7 = 357, consume = 3*1000 + 18 = 3018
    // utf8 "Az" (65, 122): peek = 2*100 + 65 = 265, consume = 2*1000 + 122 = 2122
    // owned: pa = 30+60=90, ca = 65, pu = 12, cu = 16 -> 90*10000 + 65*100 + 28 = 906528
    Test.is_true (
        slice_res == 357 * 100000 + 3018
            && utf8_res == 265 * 100000 + 2122
            && owned_res == 906528
            && used.allocs == used.frees
    )

test "inline ref i64 in region-bearing dyn allocates 0 bytes on both peek and consume" =
    let value = 19i64
    let start = Alloc.snapshot ()
    let res = run_ref_i64 (ref value)
    let used = Alloc.since start
    // peek = 38, consume = 58 -> 38058
    Test.is_true (res == 38058 && used.allocs == 0 && used.frees == 0 && used.bytes == 0)
"#;

    let module = analyze(source).unwrap();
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
        .unwrap_or_else(|error| {
            panic!(
                "{target:?} -O{optimization}: {}: {}",
                error.code, error.message
            )
        });
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {}: {:?}",
                result.case.name,
                result.failure
            );
        }
    }
}

#[test]
fn pr53_closed_world_devirtualization() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // 1. IR shape (D3), cap (D2), upcast slot deduplication, pruning, and determinism.
    let shape_source = r#"
class Shape<'a> {
    def area :: ref 'a -> i64
}
class Extra<'a> {
    def bonus :: ref 'a -> i64
}
class Many<'a> {
    def area :: ref 'a -> i64
}
record Sq { side: i64 }
record Re { w: i64, h: i64 }
record Tr { b: i64, h: i64 }
record Unreached { x: i64 }
record M1 { a: i64 }
record M2 { a: i64 }
record M3 { a: i64 }
record M4 { a: i64 }
record M5 { a: i64 }

instance Shape<Sq> { fn area s = s.side * s.side }
instance Shape<Re> { fn area r = r.w * r.h }
instance Shape<Tr> { fn area t = t.b * t.h / 2 }
instance Shape<Unreached> { fn area u = u.x }
instance Extra<Sq> { fn bonus s = s.side + 1 }

instance Many<M1> { fn area x = x.a + 1 }
instance Many<M2> { fn area x = x.a + 2 }
instance Many<M3> { fn area x = x.a + 3 }
instance Many<M4> { fn area x = x.a + 4 }
instance Many<M5> { fn area x = x.a + 5 }

def dead_maker :: own i64 -> dyn Shape = \n -> Dyn.of (Unreached { x: n })

export def check_shape :: own i64 -> i64
fn check_shape n =
    let a: dyn Shape = Dyn.of (Sq { side: n })
    let b: dyn Shape = Dyn.of (Re { w: n, h: 3 })
    let c: dyn Shape = Dyn.of (Tr { b: n, h: 4 })
    let ab: dyn (Shape, Extra) = Dyn.of (Sq { side: n + 1 })
    let up: dyn Shape = Dyn.of ab
    let ms: [dyn Many] = [
        Dyn.of (M1 { a: n }),
        Dyn.of (M2 { a: n }),
        Dyn.of (M3 { a: n }),
        Dyn.of (M4 { a: n }),
        Dyn.of (M5 { a: n })
    ]
    let mut msum = 0i64
    for i in 0i64 ..= 4i64 do msum = msum + Many.area (ref ms[i])
    Shape.area (ref a) + Shape.area (ref b) + Shape.area (ref c) + Shape.area (ref up) + msum

def main :: unit -> i32 = \() -> check_shape 4 as i32
"#;
    let shape_mod = analyze(shape_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // Unpruned (`Entry::Library`): 4 distinct reachable implementations (Sq, Re, Tr, Unreached);
    // upcast `ab` shares Sq's slot so total stays 4 (not 5 > cap) and still devirtualizes.
    // Pruned (`Entry::Console` via `driver::build --emit llvm`): `dead_maker` / `Unreached` is
    // pruned so only 3 candidates remain and the un-emitted adapter is never referenced.
    for wasm in [false, true] {
        let ir = llvm::emit_target(&shape_mod, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&shape_mod, llvm::Entry::Library, wasm).unwrap()
        );
        let dispatch_bodies: Vec<(&str, &str)> = ir
            .split("\ndefine internal fastcc ")
            .skip(1)
            .filter_map(|chunk| {
                let header = chunk.lines().next()?;
                let body = chunk.split("\n}\n").next()?;
                if body.contains("getelementptr inbounds { ptr, ptr, i64, i64, [1 x ptr] }")
                    && body.contains("load ptr, ptr ")
                {
                    Some((header, body))
                } else {
                    None
                }
            })
            .collect();
        let devirt_bodies: Vec<_> = dispatch_bodies
            .iter()
            .filter(|(_, body)| body.contains("icmp eq ptr "))
            .collect();
        let indirect_only: Vec<_> = dispatch_bodies
            .iter()
            .filter(|(_, body)| !body.contains("icmp eq ptr "))
            .collect();
        assert!(
            !devirt_bodies.is_empty(),
            "expected devirtualized Shape<dyn Shape>::area dispatch (wasm={wasm})"
        );
        assert!(
            !indirect_only.is_empty(),
            "expected indirect-only Many<dyn Many>::area dispatch (>4 candidates, wasm={wasm})"
        );
        for (header, body) in &devirt_bodies {
            assert!(
                !body.contains("tz.vtable."),
                "must compare slot adapter addresses, never vtable addresses ({header}):\n{body}"
            );
            assert_eq!(
                body.matches("icmp eq ptr ").count(),
                4,
                "expected 4 deduped slot comparisons (Sq upcast deduplicated, {header}, wasm={wasm}):\n{body}"
            );
            assert_eq!(
                body.matches("call i64 @\"tz.dyn.slot.").count(),
                4,
                "expected 4 direct adapter calls ({header}, wasm={wasm}):\n{body}"
            );
            assert!(
                body.contains("call i64 %"),
                "must retain fallback indirect call ({header}, wasm={wasm}):\n{body}"
            );
        }
    }
    // Pruned build (`emit_native_build` with `Entry::Console`): `dead_maker` / `Unreached` is
    // pruned so only 3 candidates remain and the un-emitted adapter is never referenced.
    {
        let ir = llvm::emit_native_build(
            &shape_mod,
            llvm::EmitOptions {
                entry: llvm::Entry::Console,
                wasm: false,
                wasm_simd128: false,
                debug_output: false,
                runtime_objects: false,
                allocator: llvm::Allocator::System,
                f16: llvm::F16Path::Soft,
            },
            &[],
            None,
            false,
        )
        .unwrap()
        .ir;
        assert!(
            !ir.contains("@\"tz.vtable.Main.Shape[Main.Unreached]\""),
            "dead Unreached vtable must be pruned"
        );
        let devirt_body = ir
            .split("\ndefine internal fastcc ")
            .skip(1)
            .find_map(|chunk| {
                let body = chunk.split("\n}\n").next()?;
                (body.contains("getelementptr inbounds { ptr, ptr, i64, i64, [1 x ptr] }")
                    && body.contains("icmp eq ptr "))
                .then_some(body)
            })
            .expect("pruned build must devirtualize Shape::area");
        assert_eq!(
            devirt_body.matches("icmp eq ptr ").count(),
            3,
            "pruned build should have exactly 3 reachable candidates:\n{devirt_body}"
        );
    }

    // 2. Effect attributes still treat `dyn` dispatch as unknown (`E1031`).
    let effect_err = analyze(
        "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\n\
         record Sq { side: i64 }\n\
         instance Shape<Sq> { fn area s = s.side * s.side }\n\
         @no_trap\n\
         def measure :: ref dyn Shape -> i64 = \\s -> Shape.area s\n\
         def main :: unit -> i32 = \\() ->\n    let d: dyn Shape = Dyn.of (Sq { side: 3 })\n    measure (ref d) as i32\n",
    )
    .unwrap_err();
    assert_eq!(effect_err.code, "E1031");
    assert_eq!(effect_err.kind, Some("effect_unknown_callee"));

    // 3. Runtime end-to-end across receiver modes (ref, ref mut, own), inline (4B & 8B) + heap
    // (16B) payloads, upcast, dyn Copy, dyn {r}, dyn Display, A26 anon union dyn Encode, >4 cap,
    // and Alloc live == 0 on Native & Wasm32 at -O0/-O3 + Native Backend::Fast -O0.
    let runtime_source = r#"
class Base<'a> {
    def tag :: ref 'a -> i64
}
class Base<'a> => Shape<'a> {
    def area :: ref 'a -> i64
    def scale :: ref mut 'a -> own i64 -> unit
    def into_area :: own 'a -> i64
}
class Many<'a> {
    def val :: ref 'a -> i64
}

record Small32 { v: i32 }
record Square { side: i64 }
record Rect { w: i64, h: i64 }
record M1 { a: i64 }
record M2 { a: i64 }
record M3 { a: i64 }
record M4 { a: i64 }
record M5 { a: i64 }

instance Base<Small32> { fn tag _ = 1 }
instance Shape<Small32> {
    fn area s = s.v as i64 * 2
    fn scale s k = deref s = Small32 { v: (s.v as i64 * k) as i32 }
    fn into_area s = s.v as i64 * 2 + 1
}
instance Base<Square> { fn tag _ = 2 }
instance Shape<Square> {
    fn area s = s.side * s.side
    fn scale s k = deref s = Square { side: s.side * k }
    fn into_area s = s.side * s.side + 2
}
instance Base<Rect> { fn tag _ = 3 }
instance Shape<Rect> {
    fn area r = r.w * r.h
    fn scale r k = deref r = Rect { w: r.w * k, h: r.h }
    fn into_area r = r.w * r.h + 3
}

instance Many<M1> { fn val x = x.a + 1 }
instance Many<M2> { fn val x = x.a + 2 }
instance Many<M3> { fn val x = x.a + 3 }
instance Many<M4> { fn val x = x.a + 4 }
instance Many<M5> { fn val x = x.a + 5 }

record Borrowed {r} { p: ref {r} i64 }
instance Base<Borrowed> { fn tag b = deref b.p }

def box_borrowed {r} :: ref {r} i64 -> dyn Base {r}
fn box_borrowed p = Dyn.of (Borrowed { p: p })

test "1. devirtualized ref / ref mut / own, inline 4B & 8B + heap 16B, upcast, Copy, Display, anon union, >4 cap" =
    let s0 = Alloc.snapshot ()
    let mut d32: dyn Shape = Dyn.of (Small32 { v: 5i32 })
    let mut dsq: dyn Shape = Dyn.of (Square { side: 4 })
    let mut dre: dyn Shape = Dyn.of (Rect { w: 3, h: 7 })
    Shape.scale (ref mut d32) 2
    Shape.scale (ref mut dsq) 2
    Shape.scale (ref mut dre) 2
    let a32 = Shape.area (ref d32)
    let asq = Shape.area (ref dsq)
    let are = Shape.area (ref dre)
    let c32 = Shape.into_area d32
    let csq = Shape.into_area dsq
    let cre = Shape.into_area dre

    // Upcast + Copy
    let cpy: dyn (Shape, Copy) = Dyn.of (Rect { w: 2, h: 9 })
    let cpy2 = cpy
    let up: dyn Base = Dyn.of cpy2
    let up_tag = Base.tag (ref up)
    let cpy_area = Shape.area (ref cpy)

    // Region-bearing dyn Base {r}
    let anchor = 41i64
    let db = box_borrowed (ref anchor)
    let b_tag = Base.tag (ref db)

    // Builtin Display
    let dd1: dyn Display = Dyn.of 123i64
    let dd2: dyn Display = Dyn.of "hello"
    let disp = Display.display (ref dd1) + ":" + Display.display (ref dd2)

    // Anonymous union in built-in dyn Encode (A26)
    let u1: (i64 | string) = 7i64
    let u2: (i64 | string) = "abcd"
    let stored_enc: [dyn Encode] = [Dyn.of u1, Dyn.of u2]
    let mut enc_out = ""
    for item in stored_enc do
        enc_out = enc_out + (match Encode.encode item with
            | Ok json -> String.from_utf8 (ref (Json.to_utf8 (ref json)))
            | Error _ -> "err") + ";"

    // >4 implementations stay indirect and return exact sum
    let ms: [dyn Many] = [
        Dyn.of (M1 { a: 10 }),
        Dyn.of (M2 { a: 10 }),
        Dyn.of (M3 { a: 10 }),
        Dyn.of (M4 { a: 10 }),
        Dyn.of (M5 { a: 10 })
    ]
    let mut msum = 0i64
    for i in 0i64 ..= 4i64 do msum = msum + Many.val (ref ms[i])

    let _keep = disp.length + ms.length + enc_out.length
    Test.equal (ref 20i64) (ref a32)
    Test.equal (ref 64i64) (ref asq)
    Test.equal (ref 42i64) (ref are)
    Test.equal (ref 21i64) (ref c32)
    Test.equal (ref 66i64) (ref csq)
    Test.equal (ref 45i64) (ref cre)
    Test.equal (ref 3i64) (ref up_tag)
    Test.equal (ref 18i64) (ref cpy_area)
    Test.equal (ref 41i64) (ref b_tag)
    Test.equal (ref "123:hello") (ref disp)
    Test.equal (ref "7;\"abcd\";") (ref enc_out)
    Test.equal (ref 65i64) (ref msum)
    let _used = Alloc.since s0
    Test.is_true true

test "2. live allocations return to zero after devirtualized dyn scope" =
    let run_once = \() ->
        let mut d: dyn Shape = Dyn.of (Rect { w: 4, h: 5 })
        Shape.scale (ref mut d) 3
        let a = Shape.area (ref d)
        let b = Shape.into_area d
        a + b
    let (stats, total) = Alloc.measure run_once
    Test.equal (ref 123i64) (ref total)
    Test.equal (ref stats.allocs) (ref stats.frees)
"#;
    let runtime_mod =
        analyze(runtime_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &runtime_mod,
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

    // Native dyn (C, Send) across tzroutine
    let send_source = r#"
class Shape<'a> {
    def area :: ref 'a -> i64
}
record Sq { side: i64 }
record Re { w: i64, h: i64 }
instance Shape<Sq> { fn area s = s.side * s.side }
instance Shape<Re> { fn area r = r.w * r.h }

test "devirtualized dyn (Shape, Send) across tzroutine" =
    let ch: Channel<dyn (Shape, Send)> = Channel.make 2
    let tx = Channel.share ch
    tzroutine {
        Channel.send tx (Dyn.of (Sq { side: 6 }))
        Channel.send tx (Dyn.of (Re { w: 3, h: 7 }))
    }
    let a = match Channel.recv ch with | Maybe.Some s -> Shape.area (ref s) | Maybe.None -> -1
    let b = match Channel.recv ch with | Maybe.Some s -> Shape.area (ref s) | Maybe.None -> -1
    Test.equal (ref 57i64) (ref (a + b))
"#;
    let send_mod = analyze(send_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &send_mod,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Send Native -O{optimization}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "Send Native -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }

    // Native Backend::Fast -O0
    #[cfg(all(feature = "fast-backend", unix))]
    {
        let report = run_tests(
            &runtime_mod,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: tsuzuri::driver::Backend::Fast,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Fast Native -O0: {}", e.message));
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "Fast Native -O0 {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }

    // Wasm32 Backend::Fast -O0 via driver::build
    #[cfg(all(
        feature = "fast-backend",
        not(all(target_os = "windows", target_arch = "aarch64"))
    ))]
    {
        use tsuzuri::driver::{Backend, BuildOptions, Emit, OptLevel};
        let scratch = std::env::current_dir()
            .unwrap()
            .join("target")
            .join("pr53-wasm-fast-test");
        let _ = std::fs::remove_dir_all(&scratch);
        let project_classes = "\
class Shape<'a> {\n    def area :: ref 'a -> i64\n}\n\
class Extra<'a> {\n    def bonus :: ref 'a -> i64\n}\n\
class Many<'a> {\n    def area :: ref 'a -> i64\n}\n";
        let project_main = "\
record Sq { side: i64 }\n\
record Re { w: i64, h: i64 }\n\
record Tr { b: i64, h: i64 }\n\
record M1 { a: i64 }\n\
record M2 { a: i64 }\n\
record M3 { a: i64 }\n\
record M4 { a: i64 }\n\
record M5 { a: i64 }\n\
instance Shapes.Shape<Sq> { fn area s = s.side * s.side }\n\
instance Shapes.Shape<Re> { fn area r = r.w * r.h }\n\
instance Shapes.Shape<Tr> { fn area t = t.b * t.h / 2 }\n\
instance Shapes.Extra<Sq> { fn bonus s = s.side + 1 }\n\
instance Shapes.Many<M1> { fn area x = x.a + 1 }\n\
instance Shapes.Many<M2> { fn area x = x.a + 2 }\n\
instance Shapes.Many<M3> { fn area x = x.a + 3 }\n\
instance Shapes.Many<M4> { fn area x = x.a + 4 }\n\
instance Shapes.Many<M5> { fn area x = x.a + 5 }\n\
export def check_shape :: own i64 -> i64\n\
fn check_shape n =\n\
    let a: dyn Shapes.Shape = Dyn.of (Sq { side: n })\n\
    let b: dyn Shapes.Shape = Dyn.of (Re { w: n, h: 3 })\n\
    let c: dyn Shapes.Shape = Dyn.of (Tr { b: n, h: 4 })\n\
    let ab: dyn (Shapes.Shape, Shapes.Extra) = Dyn.of (Sq { side: n + 1 })\n\
    let up: dyn Shapes.Shape = Dyn.of ab\n\
    let ms: [dyn Shapes.Many] = [\n\
        Dyn.of (M1 { a: n }),\n\
        Dyn.of (M2 { a: n }),\n\
        Dyn.of (M3 { a: n }),\n\
        Dyn.of (M4 { a: n }),\n\
        Dyn.of (M5 { a: n })\n\
    ]\n\
    let mut msum = 0i64\n\
    for i in 0i64 ..= 4i64 do msum = msum + Shapes.Many.area (ref ms[i])\n\
    Shapes.Shape.area (ref a) + Shapes.Shape.area (ref b) + Shapes.Shape.area (ref c) + Shapes.Shape.area (ref up) + msum\n";
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("Shapes.tt"), project_classes).unwrap();
        std::fs::write(scratch.join("Main.tz"), project_main).unwrap();
        let project = tsuzuri::driver::Project::load(&scratch).unwrap();
        let built_mod = project.analyze().unwrap();
        let wasm_path = scratch.join("shape.wasm");
        tsuzuri::driver::build(
            &built_mod,
            &project,
            &wasm_path,
            BuildOptions {
                emit: Emit::Wasm,
                target: Target::Wasm32,
                optimization: OptLevel::O0,
                backend: Backend::Fast,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("Fast Wasm32 -O0: {}", e.message));
        let js = "\
const fs = require('node:fs');
const assert = require('node:assert/strict');
const bytes = fs.readFileSync(process.argv[1]);
const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes));
// n=4: Sq(16) + Re(12) + Tr(8) + up Sq(25) + Many(5+6+7+8+9=35) = 96
assert.equal(inst.exports.tz_check_shape(4n), 96n);
";
        let out = std::process::Command::new("node")
            .arg("-e")
            .arg(js)
            .arg(&wasm_path)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&scratch);
        assert!(
            out.status.success(),
            "Fast Wasm32 node check failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn pr53_devirtualized_large_byval_and_preempt_poll() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    // 1. >4096 B promoted by-value Copy aggregate (own [i64; 600] = 4800 B) in a devirtualized
    // dyn method must mint fresh SSA loads in rewrite_large_aggregates (no duplicate SSA locals).
    let large_byval = r#"
class Sink<'a> {
    def feed :: ref 'a -> own [i64; 600] -> i64
}
record A { x: i64 }
record B { y: i64 }
instance Sink<A> { fn feed a buf = a.x + buf[0] + buf[599] }
instance Sink<B> { fn feed b buf = b.y + buf[1] + buf[598] }

test "devirtualized dyn method with >4 KiB promoted by-value parameter" =
    let buf: [i64; 600] = FixedArray.init (\i -> i + 1)
    let da: dyn Sink = Dyn.of (A { x: 10 })
    let db: dyn Sink = Dyn.of (B { y: 20 })
    let ra = Sink.feed (ref da) buf
    let rb = Sink.feed (ref db) buf
    Test.equal (ref 611i64) (ref ra)
    Test.equal (ref 621i64) (ref rb)
"#;
    let large_mod =
        analyze(large_byval).unwrap_or_else(|e| panic!("large_byval {}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &large_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("large_byval {target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "large_byval {target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
    #[cfg(all(feature = "fast-backend", unix))]
    {
        let report = run_tests(
            &large_mod,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: tsuzuri::driver::Backend::Fast,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("large_byval Fast Native -O0: {}", e.message));
        assert!(
            report.results[0].failure.is_none(),
            "large_byval Fast Native -O0: {:?}",
            report.results[0].failure
        );
    }

    // 2. When one devirtualized concrete implementation recurses directly through dyn_dispatch
    // (putting dyn_dispatch into IR cycles), dyn_dispatch must still keep its entry
    // @tz.preempt.poll() so sibling indirectly-recursive or fallback branches cannot starve
    // cooperative preemption.
    let preempt_src = r#"
class Step<'a> {
    def run :: ref 'a -> own i64 -> i64
}
record Direct { tag: i64 }
record Indirect { f: Owned.Function<i64, i64> }

def box_direct {r} :: ref {r} i64 -> own i64 -> dyn Step {r} = \_ tag -> Dyn.of (Direct { tag: tag })
def box_indirect {r} :: ref {r} i64 -> own Owned.Function<i64, i64> -> dyn Step {r} = \_ f -> Dyn.of (Indirect { f: f })

def trampoline :: own i64 -> i64
fn trampoline n =
    if n <= 0 then 0
    else
        let anchor = 0i64
        let d = box_direct (ref anchor) 1
        Step.run (ref d) (n - 1)

instance Step<Direct> {
    fn run d n =
        if n <= 0 then d.tag
        else
            let anchor = 0i64
            let next = box_direct (ref anchor) d.tag
            Step.run (ref next) (n - 1)
}
instance Step<Indirect> {
    fn run ind n =
        if n <= 0 then 2
        else Owned.call (ref ind.f) (n - 1)
}

def main :: unit -> i32 = \() ->
    let ch: Channel<i64> = Channel.make 1
    let tx = Channel.share ch
    tzroutine {
        let anchor = 0i64
        let a = box_direct (ref anchor) 1
        let b = box_indirect (ref anchor) (Owned.function trampoline)
        Channel.send tx (Step.run (ref a) 3 + Step.run (ref b) 3)
    }
    let _ = Channel.recv ch
    0i32
"#;
    let preempt_mod =
        analyze(preempt_src).unwrap_or_else(|e| panic!("preempt {}: {}", e.code, e.message));
    let ir = llvm::emit(&preempt_mod, llvm::Entry::Console).unwrap();
    let dispatch_start = ir
        .find("define internal ")
        .and_then(|_| {
            ir.match_indices("define internal ")
                .find(|&(idx, _)| {
                    let line_end = ir[idx..].find('\n').unwrap_or(ir.len() - idx);
                    let header = &ir[idx..idx + line_end];
                    header.contains("$instance.")
                        && header.contains(".run(")
                        && ir[idx..].split("\n}\n").next().is_some_and(|body| {
                            body.contains("tz.dyn.slot.") && body.contains("icmp eq ptr")
                        })
                })
                .map(|(idx, _)| idx)
        })
        .expect("devirtualized Step::run dispatch function must exist");
    let dispatch_body = ir[dispatch_start..]
        .split("\n}\n")
        .next()
        .expect("dispatch function body");
    let entry_block = dispatch_body
        .split("\nb0:")
        .next()
        .expect("entry block before devirtualized branches");
    assert!(
        entry_block.contains("@tz.preempt.poll()"),
        "devirtualized dyn_dispatch must keep entry @tz.preempt.poll() even when in IR cycles:\n{dispatch_body}"
    );
}

#[test]
fn pm19_wasm32_vtable_header_reports_target_i128_layout() {
    let source = r#"class Tag<'a> {
    def tag :: ref 'a -> i64
}
record Wide { a: i64, b: i128 }
instance Tag<Wide> {
    fn tag w = w.a + (w.b as i64)
}
export def run :: i64 -> i64
fn run n =
    let d: dyn Tag = Dyn.of (Wide { a: n, b: n as i128 })
    Tag.tag (ref d)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        // Both native and wasm32 ABIs align `i128` to 16 bytes, so `{ i64, i128 }` has size 32
        // and alignment 16 in the vtable header (never the 24/8 portable lower bound).
        assert!(
            ir.contains(
                "@\"tz.vtable.Main.Tag[Main.Wide]\" = internal unnamed_addr constant { ptr, ptr, i64, i64, [1 x ptr] } { ptr @\"tz.dyn.drop[Main.Wide]\", ptr null, i64 32, i64 16, [1 x ptr]"
            ),
            "wasm={wasm}\n{ir}"
        );
    }
}

#[test]
fn gc61_dyn_slot_store_facts_match_vtable_slot() {
    let keepers_tt = r#"class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> i64 -> unit
}
"#;
    let repro_main = r#"record Slot { at: i64 }
record Nothing { at: i64 }

instance Keepers.Keeper<Slot> {
    fn keep k name table =
        Array.write k.at name table
        \_level -> ()
}

instance Keepers.Keeper<Nothing> { fn keep _k _name _table _level = () }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let mut table = [ref base]
    let keepers: [dyn Keepers.Keeper] = [Dyn.of (Slot { at: 0 }), Dyn.of (Nothing { at: 0 })]
    if args.length == 0 then
        let name = String.repeat 10 (ref "name")
        Keepers.Keeper.keep (ref keepers[0]) (ref name) (ref mut table[0..]) 1
    let noise = String.repeat 10 (ref "WXYZ")
    do! IO.puts $"[{table[0]}] [{noise}]"
    0
"#;
    let err = tsuzuri::analyze_modules(&[("Keepers.tt", keepers_tt), ("Main.tz", repro_main)])
        .expect_err("curried dyn method storing a short-lived borrow must fail");
    assert_eq!(err.code, "E1013", "{}", err.message);

    // Same bug when the unrelated 4-arg method belongs to a different class (`Shape`).
    let shape_tt = r#"class Shape<'a> {
    def grow :: ref 'a -> i64 -> i64 -> i64 -> i64
}
"#;
    let shape_main = r#"record Slot { at: i64 }
record Box { v: i64 }

instance Keepers.Keeper<Slot> {
    fn keep k name table =
        Array.write k.at name table
        \_level -> ()
}

instance Shapes.Shape<Box> { fn grow b x y z = b.v + x + y + z }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let mut table = [ref base]
    let keeper: dyn Keepers.Keeper = Dyn.of (Slot { at: 0 })
    let shape: dyn Shapes.Shape = Dyn.of (Box { v: 1 })
    let _ = Shapes.Shape.grow (ref shape) 1 2 3
    if args.length == 0 then
        let name = String.repeat 10 (ref "name")
        Keepers.Keeper.keep (ref keeper) (ref name) (ref mut table[0..]) 1
    let noise = String.repeat 10 (ref "WXYZ")
    do! IO.puts $"[{table[0]}] [{noise}]"
    0
"#;
    let err = tsuzuri::analyze_modules(&[
        ("Keepers.tt", keepers_tt),
        ("Shapes.tt", shape_tt),
        ("Main.tz", shape_main),
    ])
    .expect_err("unrelated class method with same arity must not mask Keeper.keep");
    assert_eq!(err.code, "E1013", "{}", err.message);

    // Reverse bug: Reader.read never stores anything, so Keeper.keep sharing its arity must not reject it.
    let readers_tt = r#"class Reader<'a> {
    def read :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
"#;
    let keep3_tt = r#"class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
"#;
    let reverse_main = r#"record Slot { at: i64 }
record Nothing { at: i64 }

instance Keepers.Keeper<Slot> { fn keep k name table = Array.write k.at name table }
instance Readers.Reader<Nothing> { fn read _k _name _table = () }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let mut table = [ref base]
    let keeper: dyn Keepers.Keeper = Dyn.of (Slot { at: 0 })
    Keepers.Keeper.keep (ref keeper) (ref base) (ref mut table[0..])
    let reader: dyn Readers.Reader = Dyn.of (Nothing { at: 0 })
    if args.length == 0 then
        let name = String.repeat 10 (ref "name")
        Readers.Reader.read (ref reader) (ref name) (ref mut table[0..])
    do! IO.puts $"[{table[0]}]"
    0
"#;
    let reverse_mod = tsuzuri::analyze_modules(&[
        ("Readers.tt", readers_tt),
        ("Keepers.tt", keep3_tt),
        ("Main.tz", reverse_main),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(llvm::emit(&reverse_mod, llvm::Entry::Console).is_ok());

    // AC3: naming all parameters and declaring `name` before `table` remains accepted.
    let named_main = r#"record Slot { at: i64 }
record Nothing { at: i64 }

instance Keepers.Keeper<Slot> {
    fn keep k name table _level = Array.write k.at name table
}

instance Keepers.Keeper<Nothing> { fn keep _k _name _table _level = () }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let name = String.repeat 10 (ref "name")
    let mut table = [ref base]
    let keepers: [dyn Keepers.Keeper] = [Dyn.of (Slot { at: 0 }), Dyn.of (Nothing { at: 0 })]
    if args.length == 0 then
        Keepers.Keeper.keep (ref keepers[0]) (ref name) (ref mut table[0..]) 1
    let noise = String.repeat 10 (ref "WXYZ")
    do! IO.puts $"[{table[0]}] [{noise}]"
    0
"#;
    let named_mod =
        tsuzuri::analyze_modules(&[("Keepers.tt", keepers_tt), ("Main.tz", named_main)])
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(llvm::emit(&named_mod, llvm::Entry::Console).is_ok());
}

#[test]
fn gc56_dyn_slot_adapter_matches_class_parameter_count() {
    let rules_tt = r#"class Rule<'a> {
    def price :: ref 'a -> i64 -> i64
}
"#;
    let main_tz = r#"record Discount { percent: i64 }

instance Rules.Rule<Discount> {
    fn price rule =
        let rest = 100 - rule.percent
        \amount -> amount * rest / 100
}

def main :: Array<string> -> i32 = \args ->
    let discount = Discount { percent: 20 + args.length }
    let rule: dyn Rules.Rule = Dyn.of (Discount { percent: 20 + args.length })
    do! IO.puts (Rules.Rule.price (ref discount) 500)
    do! IO.puts (Rules.Rule.price (ref rule) 500)
    0
"#;
    let module = tsuzuri::analyze_modules(&[("Rules.tt", rules_tt), ("Main.tz", main_tz)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();
        let adapter_line = ir
            .lines()
            .find(|line| {
                line.starts_with("define internal ")
                    && line.contains("@\"tz.dyn.slot.Main.$instance.")
                    && line.contains(".price\"(")
            })
            .unwrap_or_else(|| panic!("missing price slot adapter (wasm={wasm}):\n{ir}"));
        assert!(
            adapter_line.contains(" i64 @\"tz.dyn.slot.Main.$instance.")
                && adapter_line.contains(".price\"(ptr %data, i64 %a1)"),
            "wasm={wasm}: {adapter_line}"
        );
    }

    // Type-alias function result (`type Step = i64 -> i64`) keeps parameter count 1, not flattened 2.
    let alias_src = r#"type Step = i64 -> i64
class StepRule<'a> {
    def step :: ref 'a -> Step
}
record Factor { rate: i64 }
instance StepRule<Factor> {
    fn step rule =
        let k = rule.rate
        \n -> n * k
}
test "rule_step alias" =
    let rule: dyn StepRule = Dyn.of (Factor { rate: 20 })
    let f = StepRule.step (ref rule)
    assert (f 3 == 60)
"#;
    let alias_mod = analyze(alias_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &alias_mod,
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
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }

    // GB48: instance method and default implementation bind trailing parameters of a function-alias result.
    let gb48_mod = tsuzuri::analyze_modules_current(&[
        (
            "Makers.tt",
            "class Maker<'a> {\n    def make :: ref 'a -> Main.Step\n    fn make _r x = x\n}\n",
        ),
        (
            "Main.tz",
            "type Step = i64 -> i64\nrecord R { k: i64 }\nrecord D {}\ninstance Makers.Maker<R> {\n    fn make r x = x * r.k\n}\ninstance Makers.Maker<D> {}\ntest \"gb48_dyn\" =\n    let r = R { k: 3 }\n    assert ((Makers.Maker.make (ref r)) 7 == 21)\n    let d: dyn Makers.Maker = Dyn.of r\n    let def_r = D {}\n    assert ((Makers.Maker.make (ref d)) 7 == 21)\n    assert ((Makers.Maker.make (ref def_r)) 7 == 7)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        let report = run_tests(
            &gb48_mod,
            &TestOptions {
                target,
                optimization: 0,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{target:?}: {}", e.message));
        assert!(
            report.results[0].failure.is_none(),
            "{target:?}: {:?}",
            report.results[0].failure
        );
    }
}

#[test]
fn gd06_dyn_partial_application_defers_first_stage_and_trap() {
    let source = r#"
class Rule<'a> {
    def price :: ref 'a -> i64 -> i64
}
record Discount { percent: i64 }
instance Rule<Discount> {
    fn price rule =
        let rest = 100 / rule.percent
        \amount -> amount * rest
}
def defer_trap :: i64 -> i64 = \percent ->
    let zero: dyn Rule = Dyn.of (Discount { percent: percent })
    let _h = Rule.price (ref zero)
    7
test "gd06 partial dyn does not run first stage" =
    assert (defer_trap 0 == 7)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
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
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
}
