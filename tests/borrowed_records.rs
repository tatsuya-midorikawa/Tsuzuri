use tsuzuri::{analyze, llvm};

#[test]
fn parses_named_regions_without_conflicting_with_type_parameters() {
    let source = "record View<'a> {r} { value: ref {r} 'a }\ndef choose {r s} :: ref {r} i64 -> ref {s} i64 -> ref {r} i64\nfn choose left right = left";
    let program = tsuzuri::parser::parse(source).unwrap();
    assert_eq!(program.records[0].regions[0].text, "r");
    assert_eq!(program.functions[0].regions.len(), 2);
    tsuzuri::parser::parse("fn value() -> i64 { 42 }").unwrap();
}

#[test]
fn named_regions_validate_declarations_and_returned_borrows() {
    for source in [
        "def first {r s} :: ref {r} string -> ref {s} string -> ref {r} string\nfn first left right = { assert (right.length > 0); left }",
        "def choose {r} :: bool -> ref {r} string -> ref {r} string -> ref {r} string\nfn choose flag left right = if flag then left else right",
        "record View {r} { text: ref {r} string }\ndef view {r} :: ref {r} string -> View {r}\nfn view text = View { text: text }",
    ] {
        analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    }
    for source in [
        "def bad {r s} :: ref {r} string -> ref {s} string -> ref {r} string\nfn bad left right = right",
        "def bad :: ref {missing} string -> i64\nfn bad value = value.length",
        "def bad {unused} :: i64 -> i64\nfn bad value = value",
        "def bad {r} :: i64 {r} -> i64\nfn bad value = value",
        "record View { text: ref {r} string }",
        "record View {r} { text: ref {r} string }\ndef bad {r s} :: ref {r} string -> ref {s} string -> View {r}\nfn bad left right = View { text: right }",
        "def bad {r s} :: ref {r} string -> ref {s} string -> ref {r} string\nfn bad left = \\right -> right",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1013", "{source}");
    }
}

#[test]
fn named_return_regions_exclude_unrelated_input_lifetimes() {
    let prefix = "def first {r s} :: ref {r} string -> ref {s} string -> ref {r} string\nfn first left right = { assert (right.length > 0); left }\n";
    let source = format!(
        "{prefix}let outer = \"long lived\"\nlet selected = {{ let inner = \"short\"; first (ref outer) (ref inner) }}\nselected.length"
    );
    let module = analyze(&source).unwrap();
    for wasm in [false, true] {
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    }
    let through_value = format!(
        "{prefix}let select = first\nlet outer = \"long lived\"\nlet selected = {{ let inner = \"short\"; select (ref outer) (ref inner) }}\nselected.length"
    );
    assert_eq!(analyze(&through_value).unwrap_err().code, "E1013");
    analyze("record View<'a> {r} { value: ref {r} 'a }\ndef view {r s} :: ref {r} 'a -> ref {s} string -> View<'a> {r}\nfn view value unused = View { value: value }\nlet outer = 42\nlet selected = { let inner = \"short\"; view (ref outer) (ref inner) }\nderef selected.value").unwrap();
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", &source, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        formatted.formatted,
        tsuzuri::formatter::format_source(
            "Main.tz",
            &formatted.formatted,
            tsuzuri::syntax::SourceKind::Code
        )
        .unwrap()
        .formatted
    );
}

#[test]
fn shared_borrowed_fields_nesting_and_generic_views_are_supported() {
    for source in [
        "record View { data: ref [i64] }\nfn view(data: ref [i64]) -> View { View { data: data } }\nlet values = [20, 22]\nlet view = view (ref values)\nview.data[0] + view.data[1]",
        "record TextView { text: ref string }\nrecord Nested { view: TextView }\nfn wrap(text: ref string) -> Nested { Nested { view: TextView { text: text } } }\nlet text = \"borrowed\"\nlet view = wrap (ref text)\nview.view.text.length",
        "record Holder<'a> { value: 'a }\nlet text = \"borrowed\"\nlet view = Holder { value: ref text }\nlet other = view\nview.value.length + other.value.length",
        "record View { text: ref string, owned: string }\nlet text = \"borrowed\"\nlet view = View { text: ref text, owned: \"owned\" }\nlet owned = view.owned\nview.text.length + owned.length",
        "record View { text: ref string }\nlet text = \"borrowed\"\nlet view = View { text: ref text }\nlet read = \\() -> view.text.length\nread () + read ()",
        "record PairView { left: ref string, right: ref string }\nfn pair(left: ref string, right: ref string) -> PairView { PairView { left: left, right: right } }\nlet left = \"a\"\nlet right = \"bc\"\nlet view = pair (ref left) (ref right)\nview.left.length + view.right.length",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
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
fn borrowed_records_preserve_owner_lifetimes_and_exclusivity() {
    for (source, code) in [
        ("record Bad { value: ref mut i64 }", "E1013"),
        ("record Bad { value: [ref mut i64] }", "E1013"),
        (
            "record Holder<'a> { value: 'a }\nfn bad(value: ref mut i64) -> Holder<ref mut i64> { Holder { value: value } }",
            "E1013",
        ),
        (
            "record View { data: ref [i64] }\nfn bad() -> View { let values = [1, 2]; View { data: ref values } }",
            "E1013",
        ),
        (
            "record View { text: ref string }\nlet text = \"x\"\nlet view = View { text: ref text }\nlet moved = text\nview.text.length",
            "E1014",
        ),
        (
            "record View { text: ref string }\nlet text = \"x\"\nlet view = View { text: ref text }\ntzroutine { let _view = view }\n0",
            "E1013",
        ),
        (
            "record View { text: ref string }\nlet text = \"outer\"\nlet mut view = View { text: ref text }\nfor item in Seq.once \"inner\" do view = View { text: ref item }\nview.text.length",
            "E1013",
        ),
        (
            "record View { text: ref string }\nfn update(target: ref mut View, text: ref string) -> unit { deref target = View { text: text } }",
            "E1013",
        ),
        (
            "record View { text: ref string }\nexport def bad :: View -> i64\nfn bad view = view.text.length",
            "E1008",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

const PAIR: &str = "record Pair {r s} { left: ref {r} string, right: ref {s} string }\n";
const FUNCTIONS: &str = "def make_pair {r s} :: ref {r} string -> ref {s} string -> Pair {r s}\n\
    fn make_pair left right = Pair { left: left, right: right }\n\
    def left_of {r s} :: Pair {r s} -> ref {r} string\nfn left_of pair = pair.left\n\
    def swap {r s} :: Pair {r s} -> Pair {s r}\nfn swap pair = Pair { left: pair.right, right: pair.left }\n\
    def pick {r s} :: bool -> ref {r} string -> ref {r} string -> ref {s} string -> Pair {r s}\n\
    fn pick flag first second other = if flag then Pair { left: first, right: other } else Pair { left: second, right: other }\n";

fn program(declarations: &str, body: &str) -> String {
    format!("{declarations}let long = \"abcdefg\"\n{body}")
}

fn many_regions(count: usize) -> String {
    let regions: Vec<_> = (0..count).map(|index| format!("r{index}")).collect();
    let fields: Vec<_> = regions
        .iter()
        .map(|region| format!("f{region}: ref {{{region}}} i64"))
        .collect();
    format!(
        "record Big {{{}}} {{ {} }}",
        regions.join(" "),
        fields.join(", ")
    )
}

fn accepts(source: &str) {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
}

fn rejects(source: &str, code: &str) {
    match analyze(source) {
        Ok(_) => panic!("accepted: {source}"),
        Err(error) => assert_eq!(error.code, code, "{source}\n{error:?}"),
    }
}

#[test]
fn record_regions_are_bounded() {
    accepts(&many_regions(16));
    let error = analyze(&many_regions(17)).unwrap_err();
    assert_eq!(error.code, "E1017");
    assert!(error.message.contains("at most 16"), "{}", error.message);
    let source = many_regions(17);
    assert_eq!(&source[error.span.start..error.span.end], "r16");
}

#[test]
fn multiple_record_regions_validate_declarations() {
    for source in [
        program(
            PAIR,
            "let short = \"xy\"\nlet pair = Pair { left: ref long, right: ref short }\npair.left.length + pair.right.length",
        ),
        "record Pair<'a, 'b> {r s} { left: ref {r} 'a, right: ref {s} 'b }".to_owned(),
        format!("{PAIR}record Swapped {{a b}} {{ pair: Pair {{b a}} }}"),
        "record Keep<'a> {r s} { left: ref {r} i64, right: ref {s} i64, extra: 'a, call: i64 -> i64 }"
            .to_owned(),
    ] {
        accepts(&source);
    }
    for (source, message) in [
        (
            format!("{PAIR}record Outer {{r}} {{ pair: Pair {{r}} }}"),
            "the record declares 2 regions; write exactly 2 region names in declaration order",
        ),
        (
            format!("{PAIR}record Outer {{r s}} {{ pairs: [Pair {{r s}}] }}"),
            "one field cannot mix distinct named regions; give each field one region or use a record type with several regions",
        ),
        (
            "record Bad {r s} { left: ref {r} string, right: ref {s} string, other: ref string }"
                .to_owned(),
            "field 'other' stores a borrow without a region; name one of the record's regions in its type, for example 'ref {r} T'",
        ),
        (
            "record Bad {r s} { both: (ref {r} string * ref {s} string) }".to_owned(),
            "one field cannot mix distinct named regions; give each field one region or use a record type with several regions",
        ),
        (
            "record Bad {r s t} { left: ref {r} string, right: ref {s} string }".to_owned(),
            "unused region 't'; remove it or use it in a borrowed type",
        ),
        (
            "record Bad {r s} { left: ref {r} string, right: ref {q} string }".to_owned(),
            "undeclared region 'q'; add it after the declaration name",
        ),
        (
            "record View {r} { text: ref {r} string }\nrecord Bad {r s} { view: View {r s} }"
                .to_owned(),
            "each borrowed value has one named region; split values with independent regions",
        ),
    ] {
        let error = analyze(&source).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            ("E1013", message),
            "{source}"
        );
    }
    assert_eq!(
        tsuzuri::parser::parse(PAIR).unwrap().records[0]
            .regions
            .len(),
        2
    );
    let source = format!("{PAIR}{FUNCTIONS}");
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", &source, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        formatted.formatted,
        tsuzuri::formatter::format_source(
            "Main.tz",
            &formatted.formatted,
            tsuzuri::syntax::SourceKind::Code
        )
        .unwrap()
        .formatted
    );
    accepts(&formatted.formatted);
}

#[test]
fn multiple_record_regions_split_local_loans() {
    let swapped = format!("{PAIR}record Swapped {{a b}} {{ pair: Pair {{b a}} }}\n");
    let named =
        "record Named {r s} { left: ref {r} string, right: ref {s} string, name: string }\n";
    for source in [
        program(
            PAIR,
            "let kept = { let short = \"xy\"; let pair = Pair { left: ref long, right: ref short }; pair.left }\nkept.length",
        ),
        program(
            &swapped,
            "let kept = { let short = \"xy\"; let swapped = Swapped { pair: Pair { left: ref long, right: ref short } }; swapped.pair.left }\nkept.length",
        ),
        program(
            PAIR,
            "let kept = { let short = \"xy\"; let pair = if long.length > 3 then Pair { left: ref long, right: ref short } else Pair { left: ref long, right: ref short }; pair.left }\nkept.length",
        ),
        program(
            PAIR,
            "let kept = { let short = \"xy\"; let pair = match long.length with | 7 -> Pair { left: ref long, right: ref short } | _ -> Pair { left: ref long, right: ref short }; pair.left }\nkept.length",
        ),
        program(
            PAIR,
            "let mut short = \"xy\"\nlet kept = { let pair = Pair { left: ref long, right: ref short }; pair.left }\nshort = \"changed\"\nkept.length",
        ),
        program(
            PAIR,
            "let t = (Pair { left: ref long, right: ref long }, 1)\nlong.length",
        ),
        program(
            named,
            "let short = \"xy\"\nlet named = Named { left: ref long, right: ref short, name: \"n\" }\nlet name = named.name\nnamed.left.length + name.length",
        ),
    ] {
        accepts(&source);
    }
    for (source, code) in [
        (
            program(
                PAIR,
                "let kept = { let short = \"xy\"; let pair = Pair { left: ref long, right: ref short }; pair.right }\nkept.length",
            ),
            "E1013",
        ),
        (
            program(
                &swapped,
                "let kept = { let short = \"xy\"; let swapped = Swapped { pair: Pair { left: ref long, right: ref short } }; swapped.pair.right }\nkept.length",
            ),
            "E1013",
        ),
        (
            program(
                PAIR,
                "let kept = { let short = \"xy\"; let mut pair = Pair { left: ref long, right: ref short }; pair.left }\nkept.length",
            ),
            "E1013",
        ),
        (
            program(
                PAIR,
                "let kept = { let short = \"xy\"; let pair = Pair { left: ref long, right: ref short }; (pair, 1) }\nlong.length",
            ),
            "E1013",
        ),
        (
            program(
                PAIR,
                "let mut short = \"xy\"\nlet kept = { let pair = Pair { left: ref long, right: ref short }; pair.right }\nshort = \"changed\"\nkept.length",
            ),
            "E1014",
        ),
        (
            program(
                named,
                "let short = \"xy\"\nlet named = Named { left: ref long, right: ref short, name: \"n\" }\nlet moved = named\nnamed.left.length + moved.left.length",
            ),
            "E1012",
        ),
    ] {
        rejects(&source, code);
    }
}

#[test]
fn multiple_regions_follow_record_updates() {
    let declarations = format!("{PAIR}{FUNCTIONS}");
    let block = |pair: &str, update: &str, result: &str| {
        program(
            &declarations,
            &format!(
                "let kept = {{ let short = \"xy\"; let pair = Pair {{ {pair} }}; let updated = {{ pair with {update} }}; {result} }}\nkept.length"
            ),
        )
    };
    // The replacement's loans go only to the replaced field's slot.
    accepts(&block(
        "left: ref long, right: ref long",
        "left = ref short",
        "updated.right",
    ));
    rejects(
        &block(
            "left: ref long, right: ref long",
            "left = ref short",
            "updated.left",
        ),
        "E1013",
    );
    // The fields that the update keeps keep their slots.
    accepts(&block(
        "left: ref long, right: ref short",
        "left = ref long",
        "updated.left",
    ));
    rejects(
        &block(
            "left: ref long, right: ref short",
            "left = ref long",
            "updated.right",
        ),
        "E1013",
    );
    // An update keeps the base's loans in the replaced slot too, which stays conservative.
    rejects(
        &block(
            "left: ref short, right: ref long",
            "left = ref long",
            "updated.left",
        ),
        "E1013",
    );
    // A direct call selects the slots of an updated argument.
    accepts(&block(
        "left: ref long, right: ref long",
        "right = ref short",
        "left_of updated",
    ));
    for (update, code) in [
        ("right = ref short", None),
        ("left = ref short", Some("E1013")),
    ] {
        let source = program(
            &declarations,
            &format!(
                "let kept = {{ let short = \"xy\"; let pair = Pair {{ left: ref long, right: ref long }}; left_of ({{ pair with {update} }}) }}\nkept.length"
            ),
        );
        match code {
            None => accepts(&source),
            Some(code) => rejects(&source, code),
        }
    }
}

#[test]
fn multiple_region_contracts_select_input_slots() {
    let declarations = format!("{PAIR}{FUNCTIONS}");
    let generic = "record Pair2<'a, 'b> {r s} { left: ref {r} 'a, right: ref {s} 'b }\n\
        def first_of {r s} :: Pair2<'a, 'b> {r s} -> ref {r} 'a\nfn first_of pair = pair.left\n";
    for source in [
        program(&declarations, "0"),
        program(
            &declarations,
            "let kept = { let short = \"xy\"; left_of (make_pair (ref long) (ref short)) }\nkept.length",
        ),
        program(
            &declarations,
            "let kept = { let short = \"xy\"; (swap (make_pair (ref short) (ref long))).left }\nkept.length",
        ),
        program(
            &declarations,
            "let kept = { let other = \"xy\"; (pick false (ref long) (ref long) (ref other)).left }\nkept.length",
        ),
        format!(
            "{generic}let n = 42\nlet kept = {{ let s = \"xy\"; first_of (Pair2 {{ left: ref n, right: ref s }}) }}\nderef kept"
        ),
    ] {
        accepts(&source);
    }
    for (source, code) in [
        (
            format!(
                "{PAIR}def bad {{r s}} :: Pair {{r s}} -> ref {{r}} string\nfn bad pair = pair.right"
            ),
            "E1013",
        ),
        (
            format!(
                "{PAIR}def bad {{r s}} :: ref {{r}} string -> ref {{s}} string -> Pair {{r s}}\nfn bad left right = Pair {{ left: right, right: left }}"
            ),
            "E1013",
        ),
        (
            format!("{PAIR}def bad {{r}} :: Pair {{r}} -> i64\nfn bad pair = pair.left.length"),
            "E1013",
        ),
        (
            format!("{PAIR}def bad {{r s}} :: ref Pair {{r s}} -> i64\nfn bad pair = 0"),
            "E1013",
        ),
        (
            format!("{PAIR}def bad {{r}} :: Pair {{r r}} -> i64\nfn bad pair = 0"),
            "E1013",
        ),
        (
            program(
                &declarations,
                "let kept = { let short = \"xy\"; left_of (make_pair (ref short) (ref long)) }\nkept.length",
            ),
            "E1013",
        ),
        (
            program(
                &declarations,
                "let kept = { let short = \"xy\"; (swap (make_pair (ref long) (ref short))).left }\nkept.length",
            ),
            "E1013",
        ),
    ] {
        rejects(&source, code);
    }
}

#[test]
fn multiple_regions_stay_conservative_through_values() {
    let declarations = format!("{PAIR}{FUNCTIONS}");
    for source in [
        program(
            &declarations,
            "let get = left_of\nlet kept = { let short = \"xy\"; get (make_pair (ref long) (ref short)) }\nkept.length",
        ),
        program(
            &declarations,
            "let partial = make_pair (ref long)\nlet kept = { let short = \"xy\"; left_of (partial (ref short)) }\nkept.length",
        ),
        program(
            &declarations,
            "let reader = { let short = \"xy\"; let pair = make_pair (ref long) (ref short); \\() -> pair.left.length }\nreader ()",
        ),
        program(
            &declarations,
            "let view = make_pair (ref long) (ref long)\ntzroutine { let _view = view }\n0",
        ),
        program(
            &declarations,
            "let kept = { let short = \"xy\"; let pair = make_pair (ref long) (ref short); (pair |> swap).right }\nkept.length",
        ),
    ] {
        rejects(&source, "E1013");
    }
    accepts(&program(
        &declarations,
        "let get = left_of\n(get (make_pair (ref long) (ref long))).length",
    ));
}

#[test]
fn multiple_regions_do_not_change_generated_ir() {
    let annotated = format!(
        "{PAIR}def make_pair {{r s}} :: ref {{r}} string -> ref {{s}} string -> Pair {{r s}}\n\
        fn make_pair left right = Pair {{ left: left, right: right }}\n\
        def left_of {{r s}} :: Pair {{r s}} -> ref {{r}} string\nfn left_of pair = pair.left\n\
        let long = \"abcdefg\"\nlet short = \"xy\"\n(left_of (make_pair (ref long) (ref short))).length"
    );
    let erased = annotated
        .replace(" {r s}", "")
        .replace(" {r}", "")
        .replace(" {s}", "");
    let annotated = analyze(&annotated).unwrap();
    let erased = analyze(&erased).unwrap();
    for wasm in [false, true] {
        assert_eq!(
            llvm::emit_target(&annotated, llvm::Entry::Library, wasm).unwrap(),
            llvm::emit_target(&erased, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

const APPLY: &str = "def apply {r} :: ({s} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string\n\
    fn apply f text = f text\n\
    def trim {s} :: ref {s} string -> ref {s} string\nfn trim text = text\n\
    def pick_first {s t} :: ref {s} string -> ref {t} string -> ref {s} string\nfn pick_first a b = a\n\
    def pick_second {s t} :: ref {s} string -> ref {t} string -> ref {t} string\nfn pick_second a b = b\n\
    def keep {r} :: ({s t} ref {s} string -> ref {t} string -> ref {s} string) -> ref {r} string -> ref string -> ref {r} string\n\
    fn keep f kept other = f kept other\n\
    def twice {r} :: ({s} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string\n\
    fn twice f text = apply f (f text)\n";

#[test]
fn region_quantified_parameters_select_their_inputs() {
    for source in [
        program(
            APPLY,
            "let kept = { let other = \"x\"; apply trim (ref long) }\nkept.length",
        ),
        program(
            APPLY,
            "let kept = { let other = \"x\"; apply (\\t -> t) (ref long) }\nkept.length",
        ),
        program(
            APPLY,
            "let kept = { let short = \"xy\"; let r = ref short; apply (\\t -> { assert (r.length > 0); t }) (ref long) }\nkept.length",
        ),
        program(
            APPLY,
            "let kept = { let short = \"xy\"; keep pick_first (ref long) (ref short) }\nkept.length",
        ),
        program(
            APPLY,
            "let kept = { let other = \"x\"; twice trim (ref long) }\nkept.length",
        ),
        program(
            APPLY,
            "let kept = { let short = \"xy\"; keep (\\a b -> { assert (b.length > 0); a }) (ref long) (ref short) }\nkept.length",
        ),
        "def apply_any {r} :: ({s} ref {s} 'a -> ref {s} 'a) -> ref {r} 'a -> ref {r} 'a\n\
         fn apply_any f value = f value\n\
         def same {s} :: ref {s} i64 -> ref {s} i64\nfn same v = v\n\
         let n = 42\nlet kept = { let other = 1; apply_any same (ref n) }\nderef kept"
            .to_owned(),
        "def measure :: ({s} ref {s} string -> i64) -> i64\n\
         fn measure f = { let text = \"abc\"; f (ref text) }\nmeasure (\\t -> t.length)"
            .to_owned(),
    ] {
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
    rejects(
        &program(
            APPLY,
            "let kept = { let short = \"xy\"; apply trim (ref short) }\nkept.length",
        ),
        "E1013",
    );
    // Without a quantifier, the parameter's result keeps the function value's own borrows.
    rejects(
        "def apply {r} :: (ref string -> ref string) -> ref {r} string -> ref {r} string\nfn apply f text = f text",
        "E1013",
    );
}

#[test]
fn region_quantified_arguments_keep_the_contract() {
    let unkept = "this function does not keep the region-quantified parameter type; its result may borrow from an input or a capture that the type does not name";
    let unsupported = "pass a named function with matching named regions, a lambda, or a parameter with the same region-quantified type here";
    let direct = "'apply' takes a function with a region-quantified type, so call it directly with all of its arguments";
    for (body, message) in [
        (
            "let kept = { let short = \"xy\"; let r = ref short; apply (\\t -> r) (ref long) }\nkept.length",
            unkept,
        ),
        (
            "let kept = { let short = \"xy\"; keep pick_second (ref long) (ref short) }\nkept.length",
            unkept,
        ),
        (
            "let kept = { let short = \"xy\"; keep (\\a b -> b) (ref long) (ref short) }\nkept.length",
            unkept,
        ),
        (
            "let f = trim\nlet kept = { let other = \"x\"; apply f (ref long) }\nkept.length",
            unsupported,
        ),
        ("let g = apply trim\n(g (ref long)).length", direct),
        ("let h = apply\n0", direct),
    ] {
        let source = program(APPLY, body);
        let error = analyze(&source).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            ("E1013", message),
            "{source}"
        );
    }
    let error = analyze(&program(
        APPLY,
        "let kept = { let short = \"xy\"; let r = ref short; apply (\\t -> r) (ref long) }\nkept.length",
    ))
    .unwrap_err();
    let source = program(
        APPLY,
        "let kept = { let short = \"xy\"; let r = ref short; apply (\\t -> r) (ref long) }\nkept.length",
    );
    assert_eq!(&source[error.span.start..error.span.end], "(\\t -> r)");
}

#[test]
fn gb19_pure_def_region_quantified_and_plain_borrow() {
    let pure_apply = APPLY
        .replace("def trim {s}", "pure def trim {s}")
        .replace("def pick_first {s t}", "pure def pick_first {s t}")
        .replace("def pick_second {s t}", "pure def pick_second {s t}");
    let pure_src = format!(
        "{pure_apply}\n\
         pure def pick {{s}} :: i64 -> ref {{s}} string -> ref {{s}} string = \\_n text -> text\n\
         let text = \"abc\"\n\
         let a = apply trim (ref text)\n\
         let b = apply (pick 1) (ref text)\n\
         let c = keep pick_first (ref text) (ref text)\n\
         a.length + b.length + c.length\n"
    );
    analyze(&pure_src).unwrap();
    let bad_src = format!(
        "{pure_apply}\n\
         let text = \"abc\"\n\
         let c = keep pick_second (ref text) (ref text)\n\
         c.length\n"
    );
    let bad_err = analyze(&bad_src).unwrap_err();
    assert_eq!(bad_err.code, "E1013", "{}", bad_err.message);
    assert!(
        bad_err
            .message
            .starts_with("this function does not keep the region-quantified parameter type"),
        "{}",
        bad_err.message
    );

    let plain_src = r#"pure def cube :: i64 -> i64 = \x -> x * x * x
def plain :: ref string -> own (unit -> i64) -> (unit -> i64) = \text g ->
    let _n = text.length + (Array.init 2 cube).length
    g
def main :: unit -> i32 = \() ->
    let text = "abc"
    let g = plain (ref text) (\() -> 5i64)
    let moved = text
    do! IO.puts $"{moved.length} {g ()}"
    0
"#;
    analyze(plain_src).unwrap();

    let wrong = analyze(
        r#"def keep_first {a b} :: ({s t} ref {s} string -> ref {t} string -> ref {s} string) -> ref {a} string -> ref {b} string -> ref {a} string = \f x y -> f x y
pure def second {s t} :: ref {s} string -> ref {t} string -> ref {t} string = \_x y -> y
def main :: unit -> i32 = \() ->
    let a = "a"
    let b = "b"
    let kept = keep_first second (ref a) (ref b)
    do! IO.puts $"{kept.length}"
    0
"#,
    )
    .unwrap_err();
    assert_eq!(wrong.code, "E1013", "{}", wrong.message);
    assert!(
        wrong
            .message
            .starts_with("this function does not keep the region-quantified parameter type"),
        "{}",
        wrong.message
    );
}

#[test]
fn region_quantified_types_only_type_named_function_parameters() {
    let misplaced = "region-quantified function types are only supported as whole parameter types of a named function";
    let trim = "def trim {s} :: ref {s} string -> ref {s} string\nfn trim text = text\n";
    for (source, message) in [
        (
            "record Holder { call: {s} ref {s} string -> ref {s} string }".to_owned(),
            misplaced,
        ),
        (
            format!("def bad :: i64 -> ({{s}} ref {{s}} string -> ref {{s}} string)\nfn bad x = trim\n{trim}"),
            misplaced,
        ),
        (
            "def bad :: (({s} ref {s} string -> ref {s} string) -> i64) -> i64\nfn bad f = 0".to_owned(),
            misplaced,
        ),
        (
            "def bad {r} :: ({s} ref {s} string -> ref {r} string) -> ref {r} string -> ref {r} string\nfn bad f text = text".to_owned(),
            "region 'r' belongs to the function, not to the quantified function type; quantify a region of its own",
        ),
        (
            "def bad {r} :: ({r} ref {r} string -> ref {r} string) -> ref {r} string -> ref {r} string\nfn bad f text = f text".to_owned(),
            "region 'r' is already declared by the function; give the quantified region another name",
        ),
        (
            "def bad {r} :: ({s t} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string\nfn bad f text = f text".to_owned(),
            "unused region 't'; remove it or use it in a borrowed type",
        ),
        (
            "def bad :: ({s} ref {s} string) -> i64\nfn bad text = 0".to_owned(),
            "a region quantifier applies to a function type, as in '{r} ref {r} T -> ref {r} T'",
        ),
        (
            "def bad :: ({s} ref {s} string -> ref string) -> i64\nfn bad f = 0".to_owned(),
            "annotate the whole borrowed result with one region, for example 'View {r}' or 'ref {r} T'",
        ),
        (
            "def bad {r} :: ({s} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string\nfn bad mut f text = f text".to_owned(),
            "a parameter with a region-quantified function type cannot be mutable",
        ),
        (
            format!("{trim}let f: {{s}} ref {{s}} string -> ref {{s}} string = trim\n0"),
            "named regions belong in function signatures, record declarations, or union declarations; let local borrows be inferred",
        ),
    ] {
        let error = analyze(&source).unwrap_err();
        assert_eq!((error.code, error.message.as_str()), ("E1013", message), "{source}");
    }
    let program = tsuzuri::parser::parse(APPLY).unwrap();
    assert!(matches!(
        program.functions[0].parameters[0].ty.kind,
        tsuzuri::syntax::TypeExprKind::Quantified(..)
    ));
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", APPLY, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        formatted.formatted,
        tsuzuri::formatter::format_source(
            "Main.tz",
            &formatted.formatted,
            tsuzuri::syntax::SourceKind::Code
        )
        .unwrap()
        .formatted
    );
    accepts(&formatted.formatted);
}

const EXCLUSIVE: &str = "record Counter {r} { value: ref mut {r} i64, step: i64 }\n\
    record Meter {r} { counter: Counter {r}, scale: i64 }\n\
    record Split {r s} { left: ref mut {r} i64, right: ref mut {s} i64 }\n\
    record Mixed {r s} { value: ref mut {r} i64, name: ref {s} string }\n\
    record Slot<'a> {r} { value: ref mut {r} 'a }\n\
    def add_to :: ref mut i64 -> i64 -> unit = \\target amount -> { deref target = deref target + amount; }\n";

/// The source rejects with `code`, and with a message containing `fragment` unless it is empty.
fn rejects_with(source: &str, code: &str, fragment: &str) {
    match analyze(source) {
        Ok(_) => panic!("accepted: {source}"),
        Err(error) => {
            assert_eq!(error.code, code, "{source}\n{error:?}");
            assert!(
                error.message.contains(fragment),
                "{source}\n{}",
                error.message
            );
        }
    }
}

#[test]
fn exclusive_borrow_fields_accept_reborrows_moves_and_regions() {
    for body in [
        // Reborrows from a binding without `mut`, call-site reborrows, and NLL: 7.
        "let mut total = 1\nlet counter = Counter { value: ref mut total, step: 2 }\nadd_to counter.value counter.step\nadd_to (ref mut counter.value) 3\nlet again = ref mut counter.value\nderef again = deref again + 1\ntotal",
        // A record parameter's external loan allows writes: 12.
        "def advance :: Counter -> Counter = \\counter -> { add_to counter.value counter.step; counter }\nlet mut total = 0\nlet counter = advance (advance (Counter { value: ref mut total, step: 4 }))\nlet step = counter.step\nstep + total",
        // Through `ref mut Counter`: 15.
        "def bump :: ref mut Counter -> unit = \\counter -> { deref counter.value = deref counter.value + counter.step; }\nlet mut total = 0\nlet mut counter = Counter { value: ref mut total, step: 5 }\nbump (ref mut counter)\nbump (ref mut counter)\nlet step = counter.step\nstep + total",
        // A result with a named region: 7.
        "def counter_of {r} :: ref mut {r} i64 -> Counter {r} = \\value -> Counter { value: value, step: 7 }\nlet mut total = 0\nlet counter = counter_of (ref mut total)\nadd_to counter.value counter.step\ntotal",
        // A partial move out of a parameter: 9.
        "def value_of {r} :: Counter {r} -> ref mut {r} i64 = \\counter -> counter.value\nlet mut total = 3\nlet value = value_of (Counter { value: ref mut total, step: 1 })\nderef value = 9\ntotal",
        // A nested record: 17.
        "let mut total = 2\nlet meter = Meter { counter: Counter { value: ref mut total, step: 5 }, scale: 3 }\nadd_to meter.counter.value (meter.counter.step * meter.scale)\ntotal",
        // Two exclusive regions reborrowed at once: 1125.
        "let mut left = 10\nlet mut right = 20\nlet split = Split { left: ref mut left, right: ref mut right }\nlet held = ref mut split.left\nadd_to split.right 5\nderef held = deref held + 1\nleft * 100 + right",
        // The shared region stays readable while the exclusive one is reborrowed: 3.
        "let mut total = 0\nlet name = \"abc\"\nlet mixed = Mixed { value: ref mut total, name: ref name }\nlet held = ref mut mixed.value\nadd_to held mixed.name.length\ntotal",
        // Replacing the record while its old borrow is reborrowed: 32.
        "let mut a = 1\nlet mut b = 2\nlet mut counter = Counter { value: ref mut a, step: 0 }\nlet held = ref mut counter.value\ncounter = Counter { value: ref mut b, step: 0 }\nderef held = 10\nadd_to counter.value 20\na + b",
        // An unguarded pattern moves the field out: 11.
        "let mut total = 5\nlet counter = Counter { value: ref mut total, step: 6 }\nmatch counter with | Counter { value: target, step: amount } -> add_to target amount\ntotal",
        // A generic target: 8.
        "let mut total = 1\nlet slot = Slot { value: ref mut total }\nderef slot.value = 8\ntotal",
        // Replacing an owned target frees the old value: 13.
        "let mut text = \"short\"\nlet slot = Slot { value: ref mut text }\nderef slot.value = \"a longer text\"\ntext.length",
        // A guard reads the matched field before the arm moves it: 14.
        "let mut total = 4\nlet counter = Counter { value: ref mut total, step: 1 }\nlet result = match counter with | Counter { value: target } when deref target > 0 -> 1 | _ -> 0\nresult * 10 + total",
        // A mutable binding mixes the regions (A12 D6), and the exclusive loan still selects the target: 3.
        "let mut total = 0\nlet name = \"abc\"\nlet mut mixed = Mixed { value: ref mut total, name: ref name }\nlet length = mixed.name.length\nadd_to mixed.value length\nlet handle = ref mut mixed\nadd_to (deref handle).value 0\ntotal",
        // A parameter with several regions writes through its exclusive slot: 7.
        "def bump_mixed {r s} :: Mixed {r s} -> ref {s} string = \\mixed -> { add_to mixed.value mixed.name.length; mixed.name }\nlet mut total = 1\nlet name = \"abc\"\nlet kept = bump_mixed (Mixed { value: ref mut total, name: ref name })\nkept.length + total",
        // Shared references read the exclusive field: 9.
        "def peek :: ref Counter -> i64 = \\counter -> deref counter.value + counter.step\nlet mut total = 4\nlet counter = Counter { value: ref mut total, step: 1 }\nlet view = ref counter\nlet seen = view.step + deref view.value + peek (ref counter)\nseen - 1",
    ] {
        let source = format!("{EXCLUSIVE}{body}");
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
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
fn exclusive_borrow_field_declarations_are_validated() {
    for (source, code, fragment) in [
        (
            "record Bad { value: ref mut i64 }",
            "E1013",
            "exclusive borrow field 'value' needs a named region",
        ),
        (
            "record Bad {r} { value: ref mut i64 }",
            "E1013",
            "exclusive borrow field 'value' needs a named region",
        ),
        (
            "record Bad {r} { first: ref mut {r} i64, second: ref mut {r} i64 }",
            "E1013",
            "region 'r' belongs to an exclusive borrow, so only one field position may use it; give field 'second' its own region",
        ),
        (
            "record Bad {r} { value: ref mut {r} i64, name: ref {r} string }",
            "E1013",
            "give field 'name' its own region",
        ),
        (
            "record Bad {r} { value: ref mut {r} i64, name: ref string }",
            "E1013",
            "give field 'name' its own region",
        ),
        (
            "record View { text: ref string }\nrecord Bad {r} { value: ref mut {r} View }",
            "E1013",
            "exclusive borrow field 'value' must point to data without borrows",
        ),
        (
            "record Bad {r} { values: [ref mut {r} i64] }",
            "E1013",
            "can hold an exclusive reference only",
        ),
        (
            "record Bad {r} { value: Maybe<ref mut {r} i64> }",
            "E1013",
            "can hold an exclusive reference only",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nrecord Bad { counter: Counter }",
            "E1013",
            "field 'counter' stores an exclusive borrow inside record 'Counter'; apply its regions, for example 'Counter {r}'",
        ),
        (
            "record Split {r s} { left: ref mut {r} i64, right: ref mut {s} i64 }\nrecord Bad {r s} { split: Split, other: ref {r} i64, more: ref {s} i64 }",
            "E1013",
            "for example 'Split {r s}'",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nrecord Bad {r} { counter: Counter {r}, name: ref {r} string }",
            "E1013",
            "give field 'name' its own region",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nrecord Bad {r} { view: ref {r} Counter }",
            "E1013",
            "can hold an exclusive reference only",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nrecord Bad {r} { pair: (Counter {r} * i64) }",
            "E1013",
            "can hold an exclusive reference only",
        ),
        (
            "record Slot<'a> {r} { value: ref mut {r} 'a }\ndef bad :: Slot<ref i64> -> i64\nfn bad slot = 0",
            "E1013",
            "Slot<ref i64> would store borrowed data behind the exclusive field 'value'",
        ),
        (
            "record Holder<'a> { value: 'a }\nrecord Counter {r} { value: ref mut {r} i64 }\ndef bad :: Holder<Counter> -> i64\nfn bad holder = 0",
            "E1013",
            "would store a mutable reference in field 'value'",
        ),
        (
            "record Holder<'a> { value: 'a }\nrecord Counter {r} { value: ref mut {r} i64 }\ndef bad :: Holder<ref Counter> -> i64\nfn bad holder = 0",
            "E1013",
            "would store a mutable reference in field 'value'",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nlet mut total = 0\nlet all = [Counter { value: ref mut total }]\n0",
            "E1005",
            "array and list elements cannot contain mutable references",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nlet mut total = 0\nlet maybe = Some (Counter { value: ref mut total })\n0",
            "E1013",
            "union payloads cannot store mutable references",
        ),
        (
            "record Counter {r} { value: ref mut {r} i64 }\nexport def bad :: Counter -> i64\nfn bad counter = 0",
            "E1008",
            "",
        ),
    ] {
        rejects_with(source, code, fragment);
    }
    accepts(
        "record Counter {r} { value: ref mut {r} i64, step: i64 }\nrecord Pair {a b} { first: Counter {a}, second: Counter {b} }\nrecord Swapped {a b} { split: Split {b a} }\nrecord Split {r s} { left: ref mut {r} i64, right: ref mut {s} i64 }\nrecord Handler {r} { target: ref mut {r} i64, callback: i64 -> i64 }",
    );
    let source = format!("{EXCLUSIVE}0");
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", &source, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    accepts(&formatted.formatted);
}

#[test]
fn exclusive_borrow_fields_preserve_exclusivity() {
    for (body, code, fragment) in [
        // The owner is used while the record lives.
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet seen = total\nadd_to counter.value 1\nseen",
            "E1014",
            "access conflicts with a live borrow",
        ),
        (
            "let mut total = 0\nlet first = Counter { value: ref mut total, step: 1 }\nlet second = Counter { value: ref mut total, step: 1 }\nadd_to first.value 1\nadd_to second.value 1\ntotal",
            "E1014",
            "access conflicts with a live borrow",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet moved = counter\nadd_to counter.value 1\nadd_to moved.value 1\ntotal",
            "E1012",
            "use of moved or partially moved value 'counter'",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet held = ref mut counter.value\nlet moved = counter\nderef held = 3\nadd_to moved.value 1\ntotal",
            "E1014",
            "cannot move an exclusive reference while it is reborrowed",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet held = ref mut counter.value\nadd_to counter.value 1\nderef held = 3\ntotal",
            "E1014",
            "access conflicts with a live borrow",
        ),
        // `let` does not reborrow, so it moves the field out.
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet taken = counter.value\nadd_to counter.value 1\nadd_to taken 1\ntotal",
            "E1012",
            "use of moved or partially moved value 'counter'",
        ),
        (
            "let mut total = 0\nlet name = \"abc\"\nlet mixed = Mixed { value: ref mut total, name: ref name }\nlet bad = ref mut mixed.name\n0",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        // Shared references to a record with exclusive regions only read it.
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet view = ref counter\nadd_to view.value 1\ntotal",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            "def bad :: ref Counter -> unit = \\counter -> add_to counter.value 1\n0",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet view = ref counter\nderef view.value = 5\ntotal",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            "let mut total = 0\nlet meter = Meter { counter: Counter { value: ref mut total, step: 1 }, scale: 2 }\nlet view = ref meter\nlet held = ref mut view.counter.value\n0",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\nlet read = \\() -> counter.step\nread ()",
            "E1005",
            "Counter in a reusable function",
        ),
        (
            "let mut total = 0\nlet counter = Counter { value: ref mut total, step: 1 }\ntzroutine { let _step = counter.step }\n0",
            "E1013",
            "",
        ),
        (
            "def bad :: i64 -> Counter = \\seed -> { let mut total = seed; Counter { value: ref mut total, step: 1 } }\n0",
            "E1013",
            "",
        ),
        // Phase 1 records keep replacing borrowed aggregates through parameters out.
        (
            "def replace :: ref mut Counter -> ref mut i64 -> unit = \\target value -> { deref target = Counter { value: value, step: 0 }; }\n0",
            "E1013",
            "assigning borrowed values through references requires explicit lifetimes",
        ),
        (
            "def bad {r s} :: ref mut {r} i64 -> ref mut {s} i64 -> Counter {r} = \\left right -> Counter { value: right, step: 0 }\n0",
            "E1013",
            "returned borrow does not match the declared result region",
        ),
        // A tuple parameter keeps its shared external loan.
        (
            "def bad :: (Counter * i64) -> unit = \\pair -> match pair with | (counter, amount) -> add_to counter.value amount\n0",
            "E1014",
            "",
        ),
    ] {
        rejects_with(&format!("{EXCLUSIVE}{body}"), code, fragment);
    }
}

const TARGETS: &str = "record View {r} { text: ref {r} string }\n\
    record Editor {r s} { view: ref mut {r} View {s}, edits: i64 }\n\
    def replace {r s} :: ref mut {r} View {s} -> ref {s} string -> unit = \\target text -> { deref target = View { text: text }; }\n\
    def swap_text {r s} :: ref mut {r} View {s} -> ref {s} string -> ref {s} string = \\target text -> { let old = (deref target).text; deref target = View { text: text }; old }\n\
    def text_of {r s} :: ref {r} View {s} -> ref {s} string = \\view -> view.text\n\
    def retarget {r s} :: Editor {r s} -> ref {s} string -> Editor {r s} = \\editor text -> { deref editor.view = View { text: text }; editor }\n\
    def copy_text {r q s} :: ref mut {r} View {s} -> ref {q} View {s} -> unit = \\target source -> { deref target = View { text: (deref source).text }; }\n";

/// `TARGETS`, then `declarations`, then two strings, then `code`.
fn targets(declarations: &str, code: &str) -> String {
    format!("{TARGETS}{declarations}let a = \"alpha\"\nlet b = \"beta!!\"\n{code}")
}

#[test]
fn named_target_regions_store_borrowed_aggregates_through_references() {
    for (declarations, code) in [
        // A local owner keeps the stored borrow: 6.
        (
            "",
            "let mut view = View { text: ref a }\nlet target = ref mut view\nderef target = View { text: ref b }\nview.text.length",
        ),
        // A call stores an input with the target's region: 6.
        (
            "",
            "let mut view = View { text: ref a }\nreplace (ref mut view) (ref b)\nview.text.length",
        ),
        // The old target outlives the reference that replaced it: 65.
        (
            "",
            "let mut view = View { text: ref a }\nlet old = swap_text (ref mut view) (ref b)\nview.text.length * 10 + old.length",
        ),
        // The target's borrow has its own region, so it leaves the block of the view: 5.
        (
            "",
            "let kept = { let view = View { text: ref a }; text_of (ref view) }\nkept.length",
        ),
        // An exclusive field with a named target region: 7.
        (
            "",
            "let mut view = View { text: ref a }\nlet editor = retarget (Editor { view: ref mut view, edits: 1 }) (ref b)\nlet edits = editor.edits\nview.text.length + edits",
        ),
        // A local write through an exclusive field: 6.
        (
            "",
            "let mut view = View { text: ref a }\nlet editor = Editor { view: ref mut view, edits: 0 }\nderef editor.view = View { text: ref b }\nview.text.length",
        ),
        // The stored borrow comes from another reference's target, not from that reference: 6.
        (
            "",
            "let mut first = View { text: ref a }\nlet copied = { let second = View { text: ref b }; copy_text (ref mut first) (ref second); 0 }\nfirst.text.length + copied",
        ),
        // A record parameter reads its exclusive field's target with the target's region: 5.
        (
            "def text_in {r s} :: Editor {r s} -> ref {s} string = \\editor -> (deref editor.view).text\n",
            "let mut view = View { text: ref a }\nlet kept = text_in (Editor { view: ref mut view, edits: 0 })\nkept.length",
        ),
        // A callee forwards its parameters to another call that stores: 6.
        (
            "def forward {r s} :: ref mut {r} View {s} -> ref {s} string -> unit = \\target text -> replace target text\n",
            "let mut view = View { text: ref a }\nforward (ref mut view) (ref b)\nview.text.length",
        ),
        // Two targets exchange their borrows: 65.
        (
            "def exchange {r s} :: ref mut {r} View {s} -> ref mut {r} View {s} -> unit = \\left right -> { let kept = (deref left).text; deref left = View { text: (deref right).text }; deref right = View { text: kept }; }\n",
            "let mut first = View { text: ref a }\nlet mut second = View { text: ref b }\nexchange (ref mut first) (ref mut second)\nfirst.text.length * 10 + second.text.length",
        ),
        // The reference and the target may share one region, as in A09: 5.
        (
            "def same {r} :: ref mut {r} View {r} -> i64 = \\target -> (deref target).text.length\n",
            "let mut view = View { text: ref a }\nsame (ref mut view)",
        ),
    ] {
        let source = targets(declarations, code);
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", TARGETS, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        formatted.formatted,
        tsuzuri::formatter::format_source(
            "Main.tz",
            &formatted.formatted,
            tsuzuri::syntax::SourceKind::Code
        )
        .unwrap()
        .formatted
    );
    accepts(&formatted.formatted);
}

#[test]
fn named_target_regions_keep_stored_borrows_alive() {
    let local = "cannot store a borrow of a local value through a reference parameter";
    let region = "the stored borrow does not have the region of the reference's target";
    let direct = "'replace' may store an input through an exclusive reference, so call it directly with all of its arguments";
    for (declarations, code, error, fragment) in [
        // The owner outlives the borrow that a reference stored in it.
        (
            "",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; let target = ref mut view; deref target = View { text: ref short }; }\nview.text.length",
            "E1013",
            "",
        ),
        (
            "",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; replace (ref mut view) (ref short); }\nview.text.length",
            "E1013",
            "",
        ),
        (
            "",
            "let mut view = View { text: ref a }\nlet editor = Editor { view: ref mut view, edits: 0 }\n{ let short = \"xy\"; deref editor.view = View { text: ref short }; }\nview.text.length",
            "E1013",
            "",
        ),
        // Callers keep what a callee may store, including another reference's target.
        (
            "",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; let other = View { text: ref short }; copy_text (ref mut view) (ref other); }\nview.text.length",
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
        (
            "def exchange {r s} :: ref mut {r} View {s} -> ref mut {r} View {s} -> unit = \\left right -> { let kept = (deref left).text; deref left = View { text: (deref right).text }; deref right = View { text: kept }; }\n",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; let mut other = View { text: ref short }; exchange (ref mut view) (ref mut other); }\nview.text.length",
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
        (
            "def forward {r s} :: ref mut {r} View {s} -> ref {s} string -> unit = \\target text -> replace target text\n",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; forward (ref mut view) (ref short); }\nview.text.length",
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
        (
            "",
            "let mut view = View { text: ref a }\n{ let short = \"xy\"; let _editor = retarget (Editor { view: ref mut view, edits: 0 }) (ref short); }\nview.text.length",
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
        (
            "",
            "let mut view = View { text: ref a }\nlet mut index = 0\nwhile index < 2 do\n    let short = \"xy\"\n    replace (ref mut view) (ref short)\n    index = index + 1\nview.text.length",
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
        // The stored borrow keeps its owner borrowed.
        (
            "",
            "let mut view = View { text: ref a }\nlet target = ref mut view\nderef target = View { text: ref b }\nlet moved = b\nview.text.length",
            "E1014",
            "access conflicts with a live borrow",
        ),
        (
            "",
            "let mut view = View { text: ref a }\nlet old = swap_text (ref mut view) (ref b)\nlet moved = a\nold.length",
            "E1014",
            "access conflicts with a live borrow",
        ),
        // A callee stores only inputs with the target's region.
        (
            "def bad {r s t} :: ref mut {r} View {s} -> ref {t} string -> unit = \\target text -> { deref target = View { text: text }; }\n",
            "0",
            "E1013",
            region,
        ),
        (
            "def bad {r s} :: ref mut {r} View {s} -> unit = \\target -> { let local = \"x\"; deref target = View { text: ref local }; }\n",
            "0",
            "E1013",
            local,
        ),
        (
            "def bad {r s} :: Editor {r s} -> ref {r} string -> unit = \\editor text -> { deref editor.view = View { text: text }; }\n",
            "0",
            "E1013",
            region,
        ),
        (
            "def bad :: ref mut View -> ref string -> unit = \\target text -> { deref target = View { text: text }; }\n",
            "0",
            "E1013",
            "assigning borrowed values through references requires explicit lifetimes; name the target's region",
        ),
        // The target's borrows have their own region.
        (
            "def bad {r s} :: ref {r} View {s} -> ref {r} string = \\view -> view.text\n",
            "0",
            "E1013",
            "returned borrow does not match the declared result region",
        ),
        (
            "def bad {r s} :: ref {r} string -> ref {r} View {s} = \\text -> text\n",
            "0",
            "E1013",
            "result region 's' has no matching input",
        ),
        // A function that stores through a reference runs only in direct calls.
        ("", "let f = replace\n0", "E1013", direct),
        (
            "",
            "let mut view = View { text: ref a }\nlet g = replace (ref mut view)\n0",
            "E1005",
            "cannot capture ref mut",
        ),
        (
            "def put {r s} :: ref {s} string -> ref mut {r} View {s} -> unit = \\text target -> replace target text\n",
            "let g = put (ref b)\n0",
            "E1013",
            "'put' may store an input through an exclusive reference, so call it directly with all of its arguments",
        ),
        (
            "",
            "let mut view = View { text: ref a }\n(ref b) |> replace (ref mut view)\n0",
            "E1013",
            direct,
        ),
        // The target of a reference with its own region holds shared borrows only.
        (
            "record Counter {r} { value: ref mut {r} i64 }\ndef bad {r s} :: ref mut {r} Counter {s} -> unit = \\target -> ()\n",
            "0",
            "E1013",
            "the data behind a reference with its own target region cannot hold exclusive borrows",
        ),
        (
            "record Bad {r s} { view: ref mut {r} View }\n",
            "0",
            "E1013",
            "or name the target's region as in 'ref mut {r} T {s}'",
        ),
        (
            "record Bad {r s} { view: ref mut {r} View {s}, other: ref mut {r} i64 }\n",
            "0",
            "E1013",
            "region 'r' belongs to an exclusive borrow",
        ),
        (
            "def bad :: ({r s} ref mut {r} View {s} -> unit) -> unit = \\f -> ()\n",
            "0",
            "E1013",
            "one parameter or result cannot mix distinct named regions",
        ),
    ] {
        rejects_with(&targets(declarations, code), error, fragment);
    }
}

#[test]
fn named_target_regions_do_not_change_generated_ir() {
    let annotated = targets(
        "",
        "let mut view = View { text: ref a }\nlet old = swap_text (ref mut view) (ref b)\nview.text.length + old.length",
    );
    let erased = annotated
        .replace(" {r q s}", "")
        .replace(" {r s}", "")
        .replace(" {r}", "")
        .replace(" {q}", "")
        .replace(" {s}", "");
    let annotated = analyze(&annotated).unwrap();
    // Without named regions the stores through references are rejected, so compare one
    // shape that only reads.
    let reading = "record View { text: ref string }\ndef text_of :: ref View -> ref string = \\view -> view.text\nlet a = \"alpha\"\nlet view = View { text: ref a }\n(text_of (ref view)).length";
    let named = "record View {r} { text: ref {r} string }\ndef text_of {r s} :: ref {r} View {s} -> ref {s} string = \\view -> view.text\nlet a = \"alpha\"\nlet view = View { text: ref a }\n(text_of (ref view)).length";
    for wasm in [false, true] {
        llvm::emit_target(&annotated, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            llvm::emit_target(&analyze(reading).unwrap(), llvm::Entry::Library, wasm).unwrap(),
            llvm::emit_target(&analyze(named).unwrap(), llvm::Entry::Library, wasm).unwrap()
        );
    }
    assert_eq!(analyze(&erased).unwrap_err().code, "E1013");
}

fn emits_2027(source: &str) -> [String; 2] {
    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2027)
        .unwrap_or_else(|error| {
            let data = error.into_data();
            panic!(
                "{source}\n{}: {} at {:?}",
                data.code,
                data.message,
                &source[data.span.start..]
            );
        });
    [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}: IR is deterministic"
        );
        assert!(
            llvm::duplicate_declarations(&ir).is_empty(),
            "{source}: declarations"
        );
        ir
    })
}

fn rejects_2027(source: &str, code: &str, kind: &str) -> tsuzuri::diagnostic::DiagnosticData {
    let error = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2027)
        .expect_err(source)
        .into_data();
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
    error
}

const A39_PRELUDE: &str = "\
record B { n: i64, xs: [i64] }
record Outer { inner: B, m: i64 }
def bump :: ref mut i64 -> unit = \\p -> deref p = deref p + 10
";

#[test]
fn field_exclusive_borrows_need_edition_2027() {
    let shared_cases = [
        "let mut b = B { n: 1, xs: [10, 20] }\nlet r = ref mut b.xs\nderef r = [99]\nb.xs[0]",
        "let mut b = B { n: 1, xs: [10, 20] }\nlet s = ref mut b.xs[0..]\nArray.write 0 9 s\nb.xs[0]",
        "let mut b = B { n: 1, xs: [10, 20] }\nArray.write 0 9 b.xs\nb.xs[0]",
        "let mut b = B { n: 1, xs: [10, 20] }\nbump (ref mut b.n)\nb.n",
        "def f :: ref mut B -> i64 = \\r -> { let s = ref mut r.xs[0..]; Array.write 0 9 s; r.xs[0] }\nlet mut b = B { n: 1, xs: [10, 20] }\nf (ref mut b)",
        "let mut o = Outer { inner: B { n: 1, xs: [10, 20] }, m: 5 }\nlet s = ref mut o.inner.xs[0..]\nArray.write 0 9 s\no.inner.xs[0] + o.m",
        "let m = Mutex.create (B { n: 1, xs: [10] })\nMutex.with_lock (ref m) (\\value -> bump (ref mut value.n))\nMutex.with_lock (ref m) (\\value -> value.n)",
    ];
    for body in shared_cases {
        let src = format!("{A39_PRELUDE}{body}");
        emits_2027(&src);
        let err_2026 = analyze(&src).expect_err(&src).into_data();
        assert_eq!(err_2026.code, "E1014", "{src}");
        assert_eq!(err_2026.kind, Some("mutate_immutable_value"), "{src}");
        assert!(
            err_2026
                .help
                .as_deref()
                .unwrap_or("")
                .contains("edition 2027"),
            "{src}\nhelp={:?}",
            err_2026.help
        );
    }

    // `mut T` parameter in 2027 (`E1005` in 2026).
    let mut_param_src = format!(
        "{A39_PRELUDE}def put :: mut [i64] -> unit = \\xs -> xs[0] = 9\nlet mut b = B {{ n: 1, xs: [10, 20] }}\nput b.xs\nb.xs[0]"
    );
    emits_2027(&mut_param_src);

    // `IndexMut` on a field `h.g[1] = 42` in 2027 vs 2026.
    let idx_mut = "\
record Grid { data: [i64] }
record Holder { g: Grid, n: i64 }
instance IndexMut<Grid, i64, i64> {
    fn index_mut k v self =
        let mut arr = Array.copy (ref self.data)
        Array.write (deref k) v (ref mut arr)
        deref self = Grid { data: arr }
}
let mut h = Holder { g: Grid { data: [1, 2, 3] }, n: 0 }
h.g[1] = 42
h.g.data[1]";
    emits_2027(idx_mut);
    let err_idx_2026 = analyze(idx_mut).expect_err(idx_mut).into_data();
    assert_eq!(err_idx_2026.code, "E1014");
    assert_eq!(err_idx_2026.kind, Some("mutate_immutable_value"));
    assert!(
        idx_mut[err_idx_2026.span.start..].starts_with("h.g"),
        "span={:?}",
        &idx_mut[err_idx_2026.span.start..]
    );
}

#[test]
fn field_exclusive_borrows_keep_rejections() {
    // 1. Non-array element steps (`ref mut list[0].n` and `ref mut vec[0].n`) stay rejected, while
    // array element steps (`ref mut arr[0].n`, A51) succeed in edition 2027 and stay E1014 in 2026.
    rejects_2027(
        &format!(
            "{A39_PRELUDE}let mut list = [|B {{ n: 1, xs: [2] }}|]\nbump (ref mut list[0].n)\n0"
        ),
        "E1014",
        "mutate_immutable_value",
    );
    let arr_elem =
        format!("{A39_PRELUDE}let mut arr = [B {{ n: 1, xs: [2] }}]\nbump (ref mut arr[0].n)\n0");
    emits_2027(&arr_elem);
    assert_eq!(analyze(&arr_elem).expect_err(&arr_elem).code, "E1014");

    // 2. Immutable `let b` has `DeclaredHere` related note.
    let let_err = rejects_2027(
        &format!("{A39_PRELUDE}let b = B {{ n: 1, xs: [2] }}\nbump (ref mut b.n)\n0"),
        "E1014",
        "mutate_immutable_value",
    );
    assert!(
        let_err
            .related
            .iter()
            .any(|r| r.role == tsuzuri::diagnostic::RelatedRole::DeclaredHere),
        "{:?}",
        let_err.related
    );

    // 3. Captured owner inside a closure has NO `DeclaredHere` related note and explains capture.
    let cap_err = rejects_2027(
        &format!(
            "{A39_PRELUDE}let mut b = B {{ n: 1, xs: [2] }}\nlet f = \\() -> bump (ref mut b.n)\nf (); 0"
        ),
        "E1014",
        "mutate_immutable_value",
    );
    assert!(
        !cap_err
            .related
            .iter()
            .any(|r| r.role == tsuzuri::diagnostic::RelatedRole::DeclaredHere),
        "unexpected DeclaredHere on captured owner: {:?}",
        cap_err.related
    );
    assert!(
        cap_err
            .help
            .as_deref()
            .unwrap_or("")
            .contains("captures 'b'"),
        "help={:?}",
        cap_err.help
    );

    // 4. Pattern variable in `match` is an immutable view (no `DeclaredHere`).
    let pat_err = rejects_2027(
        &format!(
            "{A39_PRELUDE}union U = A of B\nlet mut u = U.A (B {{ n: 1, xs: [2] }})\nmatch u with | U.A b -> bump (ref mut b.n)\n0"
        ),
        "E1014",
        "mutate_immutable_value",
    );
    assert!(
        !pat_err
            .related
            .iter()
            .any(|r| r.role == tsuzuri::diagnostic::RelatedRole::DeclaredHere)
    );

    // 5. Through a shared reference `r: ref B`.
    rejects_2027(
        &format!("{A39_PRELUDE}def f :: ref B -> unit = \\r -> bump (ref mut r.n)\n0"),
        "E1014",
        "mutate_through_shared_reference",
    );

    // 6. Temporary base `ref mut (mk ()).n` stays E1013 (`borrow_of_temporary`).
    rejects_2027(
        &format!(
            "{A39_PRELUDE}def mk :: unit -> B = \\() -> B {{ n: 1, xs: [2] }}\nbump (ref mut (mk ()).n)\n0"
        ),
        "E1013",
        "borrow_of_temporary",
    );

    // 7. Opaque std record field outside `std/` stays E1022.
    rejects_2027(
        "let mut t = Tensor.zeros [2]\nlet _ = ref mut t.data\n0",
        "E1022",
        "opaque_type_representation",
    );
}

#[test]
fn disjoint_field_borrows_coexist_and_overlaps_conflict() {
    emits_2027(&format!(
        "{A39_PRELUDE}\
         let mut b = B {{ n: 1, xs: [10, 20] }}\n\
         let a = ref mut b.n\n\
         let c = ref mut b.xs[0..]\n\
         deref a = 5\n\
         Array.write 0 99 c\n\
         let mut o = Outer {{ inner: B {{ n: 2, xs: [3, 4] }}, m: 7 }}\n\
         let is = ref mut o.inner.xs[0..]\n\
         let mr = ref o.m\n\
         Array.write 1 (deref mr) is\n\
         b.n + b.xs[0] + o.inner.xs[1]"
    ));

    // Overlapping field borrows / whole-owner access are E1014 (`borrow_conflict`).
    for bad in [
        "let mut b = B { n: 1, xs: [2] }\nlet a = ref mut b.n\nlet c = ref mut b.n\nderef a = 2; deref c = 3; 0",
        "let mut b = B { n: 1, xs: [2] }\nlet a = ref mut b.n\nlet whole = b\nderef a = 2; whole.n",
        "let mut b = B { n: 1, xs: [2] }\nlet a = ref mut b.n\nb = B { n: 9, xs: [8] }\nderef a = 2; b.n",
        "let mut o = Outer { inner: B { n: 1, xs: [2] }, m: 3 }\nlet a = ref mut o.inner\nlet sub = ref o.inner.xs\nderef a = B { n: 4, xs: [5] }; sub.length",
    ] {
        rejects_2027(&format!("{A39_PRELUDE}{bad}"), "E1014", "borrow_conflict");
    }
}

#[test]
fn field_borrows_through_params_call_results_region_markers_views_and_closures() {
    // 1. `r: ref mut B` parameter disjoint fields.
    emits_2027(&format!(
        "{A39_PRELUDE}{}",
        r#"def edit :: ref mut B -> unit = \r ->
    let p = ref mut r.n
    let s = ref mut r.xs[0..]
    deref p = 77
    Array.write 0 88 s
let mut b = B { n: 1, xs: [2, 3] }
edit (ref mut b)
b.n + b.xs[0]"#
    ));

    // 2. Call result `choose (ref mut b) (ref mut log)` -> `Array.write 0 9 r.xs` accepted,
    // while `log.count = 3` while `r` is live stays E1014.
    let choose_defs = format!(
        "{A39_PRELUDE}{}",
        "record Log { count: i64 }\ndef choose { r } :: ref mut { r } B -> ref mut { r } Log -> ref mut { r } B = \\b _l -> b\n"
    );
    emits_2027(&format!(
        "{choose_defs}{}",
        r#"let mut b = B { n: 1, xs: [10, 20] }
let mut log = Log { count: 0 }
let r = choose (ref mut b) (ref mut log)
Array.write 0 9 r.xs
b.xs[0] + log.count"#
    ));
    rejects_2027(
        &format!(
            "{choose_defs}{}",
            r#"let mut b = B { n: 1, xs: [10, 20] }
let mut log = Log { count: 0 }
let r = choose (ref mut b) (ref mut log)
log.count = 3
Array.write 0 9 r.xs
0"#
        ),
        "E1014",
        "borrow_conflict",
    );

    // 3. Multi-region external loan marker (`P {r s}`).
    emits_2027(&format!(
        "{A39_PRELUDE}{}",
        r#"record P { r s } { left: ref mut { r } B, right: ref mut { s } B }
def touch { r s } :: P { r s } -> unit = \p -> bump (ref mut p.left.n)
let mut a = B { n: 1, xs: [2] }
let mut c = B { n: 3, xs: [4] }
touch (P { left: ref mut a, right: ref mut c })
a.n + c.n"#
    ));

    // 4. Live non-Copy pattern view conflicts with `ref mut r.xs`, while `ref mut r.n` is accepted.
    let sbox_defs = "record SBox { n: i64, xs: [string] }\ndef bump :: ref mut i64 -> unit = \\p -> deref p = deref p + 1\n";
    emits_2027(&format!(
        "{sbox_defs}{}",
        r#"def ok :: ref mut SBox -> i64 = \r ->
    match deref r with
    | SBox { xs = xs } ->
        bump (ref mut r.n)
        xs.length
let mut s = SBox { n: 1, xs: ["hi"] }
ok (ref mut s) + s.n"#
    ));
    rejects_2027(
        &format!(
            "{sbox_defs}{}",
            r#"def bad :: ref mut SBox -> i64 = \r ->
    match deref r with
    | SBox { xs = xs } ->
        let sl = ref mut r.xs[0..]
        Array.write 0 "bye" sl
        xs.length
0"#
        ),
        "E1014",
        "borrow_conflict",
    );

    // 5. `tzroutine` (`$once`) inherits `field_borrows` from creating function: 2027 accepts, 2026 rejects.
    let tz_src = format!(
        "{A39_PRELUDE}{}",
        r#"tzroutine {
    let mut b = B { n: 1, xs: [2] }
    bump (ref mut b.n)
}
0"#
    );
    let m2027 = tsuzuri::analyze_with_edition(&tz_src, tsuzuri::syntax::Edition::E2027).unwrap();
    llvm::emit_target(&m2027, llvm::Entry::Library, false).unwrap();
    assert_eq!(analyze(&tz_src).unwrap_err().code, "E1014");
}

#[test]
fn field_borrow_self_store_drop_and_owner_loans() {
    // 1. Self-referential store through field exclusive borrow is E1013 (`self_referential_store`).
    rejects_2027(
        r#"record View { r } { data: ref { r } string }
record P { r } { hv: View { r }, s: string }
def set_view { q r } :: ref mut { q } View { r } -> ref { r } string -> unit = \v s ->
    deref v = View { data: s }
let init = "ext"
let mut p = P { hv: View { data: ref init }, s: "self" }
set_view (ref mut p.hv) (ref p.s)
p.hv.data.length"#,
        "E1013",
        "self_referential_store",
    );

    // 2. Storing an external borrow through a field exclusive slice keeps the loan on the owner (A31).
    rejects_2027(
        r#"record PtrBox { r } { ptrs: [ref { r } string] }
let a = "alpha"
let mut other = "beta"
let mut b = PtrBox { ptrs: [ref a] }
Array.write 0 (ref other) b.ptrs
other = "gamma"
b.ptrs[0].length"#,
        "E1014",
        "borrow_conflict",
    );

    // 3. `Drop.drop` field exclusive borrow is E1012 (`drop_replace_whole_value`) in 2027, and E1014 in 2026.
    let drop_src = "\
record D { xs: [i64] }
instance Drop<D> {
    fn drop self =
        let s = ref mut self.xs[0..]
        Array.write 0 9 s
}
let d = D { xs: [1, 2] }
d.xs[0]";
    rejects_2027(drop_src, "E1012", "drop_replace_whole_value");
    let drop_2026 = analyze(drop_src).unwrap_err().into_data();
    assert_eq!(drop_2026.code, "E1014");
    assert_eq!(drop_2026.kind, Some("mutate_immutable_value"));

    // 4. Disjoint field arguments `f (ref mut b.n) (ref b.xs)` accepted; overlapping `f (ref mut b.xs) (ref b)` E1014.
    let [native_ir, _] = emits_2027(&format!(
        "{A39_PRELUDE}\
         def pair_op :: ref mut i64 -> ref [i64] -> unit = \\n xs -> deref n = deref n + xs.length\n\
         let mut b = B {{ n: 10, xs: [1, 2, 3] }}\n\
         pair_op (ref mut b.n) (ref b.xs)\n\
         b.n"
    ));
    assert!(native_ir.contains("noalias"), "{native_ir}");
    rejects_2027(
        &format!(
            "{A39_PRELUDE}\
             def overlap_op :: ref mut [i64] -> ref B -> unit = \\_xs _b -> ()\n\
             let mut b = B {{ n: 10, xs: [1, 2, 3] }}\n\
             overlap_op (ref mut b.xs) (ref b)\n\
             0"
        ),
        "E1014",
        "borrow_conflict",
    );
}

#[test]
fn a42_mutable_union_match_soundness_rejections() {
    // 1. Tag overwrite (`deref u = OtherCase`) while payload `ref mut` is live -> E1014.
    rejects_2027(
        r#"union U = A of [i64] | B of string
def bad :: ref mut U -> i64 = \u ->
    match u with
    | A xs ->
        deref u = B "gone"
        xs[0]
    | B _ -> 0
0"#,
        "E1014",
        "borrow_conflict",
    );
    rejects_2027(
        r#"union U = A of i64 | B of string
let mut u = A 10
match ref mut u with
| A n ->
    u = B "gone"
    deref n = 20
| B _ -> ()
0"#,
        "E1014",
        "borrow_conflict",
    );
    // Recursive union tag overwrite while child payload binding is live -> E1014.
    rejects_2027(
        r#"union Tree = Leaf of i64 | Node of (Tree * i64 * Tree)
def bad :: ref mut Tree -> unit = \t ->
    match t with
    | Node (_l, v, _r) ->
        deref t = Leaf 0
        deref v = 99
    | Leaf _ -> ()
0"#,
        "E1014",
        "borrow_conflict",
    );

    // 2. Reborrow or move of original union while payload `ref mut` is live -> E1014.
    for bad in [
        r#"let mut u = Maybe.Some [1, 2]
match ref mut u with
| Some xs ->
    let r = ref u
    Array.write 0 9 xs
    match r with | Some ys -> ys[0] | None -> 0
| None -> 0"#,
        r#"let mut u = Maybe.Some [1, 2]
match ref mut u with
| Some xs ->
    let r = ref mut u
    Array.write 0 9 xs
    match r with | Some ys -> ys[0] | None -> 0
| None -> 0"#,
        r#"def take :: own Maybe<string> -> i64 = \m -> match m with | Some s -> s.length | None -> 0
let mut u = Maybe.Some ("hi" + "!")
match ref mut u with
| Some s ->
    let k = take u
    deref s = "next"
    k
| None -> 0"#,
    ] {
        rejects_2027(bad, "E1014", "borrow_conflict");
    }
    // Moving `comp` (`ref mut U`) while payload `ref mut` is live -> E1014.
    rejects_2027(
        r#"union U = A of i64 | B
def consume_ref :: own 'a -> unit = \_x -> ()
def bad :: ref mut U -> i64 = \u ->
    match u with
    | A n ->
        consume_ref u
        deref n = 5
        deref n
    | B -> 0
0"#,
        "E1014",
        "move_reborrowed_exclusive_reference",
    );

    // 3. Overlapping bindings in one pattern -> E1014.
    rejects_2027(
        r#"union PairU = Pair of (i64 * i64)
let mut u = Pair (1, 2)
match ref mut u with
| Pair ((a, _b) as whole) ->
    deref whole = (3, 4)
    deref a = 5
0"#,
        "E1014",
        "borrow_conflict",
    );
    rejects_2027(
        r#"union U = A of i64 | B
let mut u = A 1
match ref mut u with
| (A n) as whole ->
    deref whole = B
    deref n = 2
| B -> ()
0"#,
        "E1014",
        "move_reborrowed_exclusive_reference",
    );

    // 4. Immutable value, shared `ref U`, and temporary scrutinee rejections.
    rejects_2027(
        r#"let u = Maybe.Some 1
match ref mut u with
| Some n -> deref n = 2
| None -> ()
0"#,
        "E1014",
        "mutate_immutable_value",
    );
    rejects_2027(
        r#"def bad :: ref Maybe<i64> -> unit = \r ->
    match ref mut r with
    | Some n -> deref n = 2
    | None -> ()
0"#,
        "E1014",
        "mutate_through_shared_reference",
    );
    rejects_2027(
        r#"def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
def bad :: ref Maybe<i64> -> unit = \r ->
    match r with
    | Some n -> bump (ref mut n)
    | None -> ()
0"#,
        "E1014",
        "mutate_immutable_value",
    );
    rejects_2027(
        r#"def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
match Maybe.Some 42 with
| Some n -> bump (ref mut n)
| None -> ()
0"#,
        "E1014",
        "mutate_immutable_value",
    );
    rejects_2027(
        r#"match ref mut (Maybe.Some 42) with
| Some n -> deref n = 2
| None -> ()
0"#,
        "E1013",
        "borrow_of_temporary",
    );

    // 5. Guard expressions cannot mutate payload or overwrite tag -> E1014.
    rejects_2027(
        r#"union U = A of i64 | B
def bad :: ref mut U -> i64 = \u ->
    match u with
    | A n when { deref n = 0; true } -> deref n
    | _ -> 0
0"#,
        "E1014",
        "mutate_through_shared_reference",
    );
    rejects_2027(
        r#"union U = A of i64 | B
def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
def bad :: ref mut U -> i64 = \u ->
    match u with
    | A n when { bump n; true } -> deref n
    | _ -> 0
0"#,
        "E1014",
        "mutate_through_shared_reference",
    );
    rejects_2027(
        r#"union U = A of i64 | B
def bad :: ref mut U -> i64 = \u ->
    match u with
    | A n when { deref u = B; true } -> deref n
    | _ -> 0
0"#,
        "E1014",
        "borrow_conflict",
    );

    // 6. Array pattern destructuring and list elements inside `ref mut U` stay non-exclusively-borrowable
    // -> E1014, while array element paths on `xs: ref mut [i64]` follow the A51 edition-2027 gate.
    rejects_2027(
        r#"union U = Items of [i64]
def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
let mut u = Items [1, 2]
match ref mut u with
| Items [a, _b] -> bump (ref mut a)
| _ -> ()
0"#,
        "E1014",
        "mutate_immutable_value",
    );
    rejects_2027(
        r#"union U = Items of [|i64|]
def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
let mut u = Items [|1, 2|]
match ref mut u with
| Items xs -> bump (ref mut xs[0])
0"#,
        "E1014",
        "mutate_immutable_value",
    );
    let array_elem_on_payload = "union U = Items of [i64]\ndef bump :: ref mut i64 -> unit = \\p -> deref p = deref p + 1\nlet mut u = Items [1, 2]\nmatch ref mut u with\n| Items xs -> bump (ref mut xs[0])\n0";
    emits_2027(array_elem_on_payload);
    assert_eq!(
        analyze(array_elem_on_payload)
            .expect_err(array_elem_on_payload)
            .code,
        "E1014"
    );

    // 7. Record field exclusive borrow on payload (`ref mut st.n`) follows A39 edition gate.
    let field_on_payload = format!(
        "{A39_PRELUDE}union U = A of B\nlet mut u = U.A (B {{ n: 1, xs: [2] }})\nmatch ref mut u with | U.A b -> bump (ref mut b.n)\n0"
    );
    emits_2027(&field_on_payload);
    let err_2026 = analyze(&field_on_payload).expect_err(&field_on_payload);
    assert_eq!(err_2026.code, "E1014");

    // 8. Drop.drop boundary: matching `self` stays read-only; explicit `ref mut (deref self)` is E1012.
    rejects_2027(
        r#"union DropU = Empty | Full of [i64]
instance Drop<DropU> {
    fn drop self =
        match ref mut (deref self) with
        | Full xs -> Array.write 0 9 xs
        | Empty -> ()
}
let d = Full [1, 2]
0"#,
        "E1012",
        "drop_pass_exclusive_value",
    );
    rejects_2027(
        r#"union DropU = Empty | Full of [i64]
instance Drop<DropU> {
    fn drop self =
        match self with
        | Full xs -> Array.write 0 9 xs
        | Empty -> ()
}
let d = Full [1, 2]
0"#,
        "E1014",
        "mutate_immutable_value",
    );

    // 9. A31: storing a local borrow into a mutable payload's array or field -> E1013.
    let err_ext = tsuzuri::analyze_with_edition(
        r#"union Holder = Box of [(unit -> i64)] | Empty
def bad :: ref mut Holder -> unit = \h ->
    let local = "temp"
    let r = ref local
    match h with
    | Box arr -> Array.write 0 (\() -> String.len r) arr
    | Empty -> ()
let mut h = Box [\() -> 0]
bad (ref mut h)
match ref h with | Box arr -> arr[0] () | Empty -> 0"#,
        tsuzuri::syntax::Edition::E2027,
    )
    .expect_err("must reject local borrow stored into external union payload array");
    assert_eq!(err_ext.code, "E1013", "{}", err_ext.message);

    let err_block = tsuzuri::analyze_with_edition(
        r#"union Holder<'a> = Box of ['a] | Empty
let init = "init"
let mut h: Holder<ref string> = Box [ref init]
{ let local = "temp"; match ref mut h with | Box arr -> Array.write 0 (ref local) arr | Empty -> () }
match ref h with
| Box arr -> arr[0].length
| Empty -> 0"#,
        tsuzuri::syntax::Edition::E2027,
    )
    .expect_err("must reject inner-block borrow stored into outer union payload array");
    assert_eq!(err_block.code, "E1013", "{}", err_block.message);

    let err_deref = tsuzuri::analyze_with_edition(
        r#"union Slot = One of (unit -> i64) | Empty
def bad :: ref mut Slot -> unit = \h ->
    let local = "temp"
    let r = ref local
    match h with
    | One p -> deref p = (\() -> String.len r)
    | Empty -> ()
let mut h = One (\() -> 0)
bad (ref mut h)
match ref h with | One f -> f () | Empty -> 0"#,
        tsuzuri::syntax::Edition::E2027,
    )
    .expect_err("must reject local borrow stored through deref of payload");
    assert_eq!(err_deref.code, "E1013", "{}", err_deref.message);

    rejects_2027(
        r#"record View { r } { data: ref { r } string }
union Pair<'a> = Both of ('a * string)
let init = "ext"
let mut p = Both (View { data: ref init }, "self")
match ref mut p with
| Both (v, s) -> deref v = View { data: ref s }
0"#,
        "E1013",
        "self_referential_store",
    );

    let err_escape = tsuzuri::analyze_with_edition(
        r#"union Wrap = WrapVal of i64
def escape :: unit -> ref mut i64 = \() ->
    let mut u = WrapVal 42
    match ref mut u with
    | WrapVal x -> x
0"#,
        tsuzuri::syntax::Edition::E2027,
    )
    .expect_err("must reject escaping ref mut payload of local union");
    assert_eq!(err_escape.code, "E1013", "{}", err_escape.message);
}

const RESP_VIEW: &str = "\
union DecodeError = Truncated | BadPrefix of ubyte
union RespView {r} =
    | Simple of ref {r} [ubyte]
    | Bulk of ref {r} [ubyte]
    | ErrorReply of ref {r} [ubyte]
    | Integer of i64
    | Null
def parse_one {r} :: ref {r} [ubyte] -> Maybe<(RespView {r} * i64)>
fn parse_one input =
    if input.length == 0 then
        Maybe.None
    elif input[0] == 43ubyte then
        Maybe.Some (RespView.Simple (ref input[1..input.length]), input.length)
    elif input[0] == 36ubyte then
        Maybe.Some (RespView.Bulk (ref input[1..input.length]), input.length)
    elif input[0] == 58ubyte then
        Maybe.Some (RespView.Integer 42, input.length)
    else
        Maybe.Some (RespView.Null, 1)
def decode_result {r} :: ref {r} [ubyte] -> Result<RespView {r}, DecodeError>
fn decode_result input =
    match parse_one input with
    | Maybe.Some (resp, _) -> Result.Ok resp
    | Maybe.None -> Result.Error DecodeError.Truncated
";

const EITHER_BORROW: &str = "\
union EitherBorrow {r s} =
    | Left of ref {r} string
    | Right of ref {s} string
    | Number of i64
def make_left {r s} :: ref {r} string -> ref {s} string -> EitherBorrow {r s}
fn make_left left _right = EitherBorrow.Left left
def make_right {r s} :: ref {r} string -> ref {s} string -> EitherBorrow {r s}
fn make_right _left right = EitherBorrow.Right right
def flip_either {r s} :: EitherBorrow {r s} -> EitherBorrow {s r}
fn flip_either eb =
    match eb with
    | EitherBorrow.Left s -> EitherBorrow.Right s
    | EitherBorrow.Right s -> EitherBorrow.Left s
    | EitherBorrow.Number n -> EitherBorrow.Number n
";

#[test]
fn a46_union_named_regions_validate_declarations_and_contracts() {
    let many_union_regions = |count: usize| {
        let regions: Vec<_> = (0..count).map(|i| format!("r{i}")).collect();
        let cases: Vec<_> = regions
            .iter()
            .enumerate()
            .map(|(i, r)| format!("C{i} of ref {{{r}}} i64"))
            .collect();
        format!(
            "union ManyU {{{}}} = {}\n0",
            regions.join(" "),
            cases.join(" | ")
        )
    };
    accepts(&many_union_regions(16));
    rejects_with(
        &many_union_regions(17),
        "E1017",
        "too many regions in union",
    );
    assert_eq!(
        tsuzuri::parser::parse("union Bad {} = A\n0")
            .unwrap_err()
            .code,
        "E0002"
    );

    let full = format!("{RESP_VIEW}{EITHER_BORROW}0");
    accepts(&full);
    let formatted =
        tsuzuri::formatter::format_source("Main.tz", &full, tsuzuri::syntax::SourceKind::Code)
            .unwrap();
    assert_eq!(
        formatted.formatted,
        tsuzuri::formatter::format_source(
            "Main.tz",
            &formatted.formatted,
            tsuzuri::syntax::SourceKind::Code,
        )
        .unwrap()
        .formatted
    );
    accepts(&formatted.formatted);
    let docs = tsuzuri::docgen::render_module("Main", &tsuzuri::parser::parse(&full).unwrap());
    assert!(docs.contains("union RespView {r} ="), "{docs}");
    assert!(docs.contains("union EitherBorrow {r s} ="), "{docs}");

    for (source, code, fragment) in [
        (
            "union Bad = Hold of ref i64\n0".to_owned(),
            "E1013",
            "owned values",
        ),
        (
            "union Bad {r} = Hold of i64\n0".to_owned(),
            "E1013",
            "unused region 'r'",
        ),
        (
            "union Bad {r} = Hold of ref {s} i64\n0".to_owned(),
            "E1013",
            "undeclared region 's'",
        ),
        (
            "union Bad {r s} = Both of (ref {r} string * ref {s} string)\n0".to_owned(),
            "E1013",
            "one case cannot mix distinct named regions",
        ),
        (
            "union Bad {r s} = Left of ref {r} string | Right of ref {s} string | Unmarked of ref string\n0"
                .to_owned(),
            "E1013",
            "case 'Unmarked' stores a borrow without a region",
        ),
        (
            format!("{EITHER_BORROW}def bad {{r}} :: EitherBorrow {{r}} -> i64 = \\_ -> 0\n0"),
            "E1013",
            "the union declares 2 regions; write exactly 2 region names in declaration order",
        ),
        (
            format!(
                "{RESP_VIEW}def bad {{r s}} :: ref {{r}} [ubyte] -> ref {{s}} string -> (RespView {{r}} * ref string) = \\b s -> (RespView.Bulk b, s)\n0"
            ),
            "E1013",
            "annotate the whole borrowed result",
        ),
        (
            format!(
                "{RESP_VIEW}def bad {{r}} :: ref {{r}} [ubyte] -> 'e -> Result<RespView {{r}}, 'e> = \\b e -> Result.Error e\n0"
            ),
            "E1013",
            "annotate the whole borrowed result",
        ),
    ] {
        rejects_with(&source, code, fragment);
    }
}

#[test]
fn a46_union_named_regions_split_loans_and_prevent_escapes() {
    let swapped_holder = format!(
        "{EITHER_BORROW}record Holder {{a b}} {{ eb: EitherBorrow {{b a}} }}\n\
         union WrapPair {{a b}} = Wrapped of Pair {{b a}} | Plain of i64\n{PAIR}"
    );
    for source in [
        // `Integer` arm retains zero loans: buffer can be mutated inside arm and dropped before `n` escapes.
        format!(
            "{RESP_VIEW}let escaped = {{\n    let mut buf = [58ubyte, 52ubyte, 50ubyte];\n    let parsed = parse_one (ref buf);\n    match parsed with\n    | Maybe.Some (RespView.Integer n, _) -> {{ buf = [0ubyte]; n }}\n    | _ -> 0\n}}\nescaped"
        ),
        // `if let` decomposition of borrow-free case also releases buffer immediately.
        format!(
            "{RESP_VIEW}let mut buf = [58ubyte, 52ubyte]\nlet resp = match decode_result (ref buf) with | Result.Ok r -> r | Result.Error _ -> RespView.Null\nlet n = if let RespView.Integer v = resp then {{ buf = [1ubyte]; v }} else 0\nbuf[0] as i64 + n"
        ),
        // Unrelated region parameter on parser does not taint returned `Maybe` / `Result`.
        format!(
            "{RESP_VIEW}def parse_first {{r s}} :: ref {{r}} [ubyte] -> ref {{s}} [ubyte] -> Result<RespView {{r}}, DecodeError>\n\
             fn parse_first a _b = decode_result a\n\
             let long_buf = [36ubyte, 65ubyte, 66ubyte]\n\
             let kept = {{ let short_buf = [43ubyte]; parse_first (ref long_buf) (ref short_buf) }}\n\
             match kept with | Result.Ok (RespView.Bulk s) -> s.length | _ -> 0"
        ),
        // Independent two-region union: `Left` does not inherit `Right`'s shorter lifetime.
        program(
            EITHER_BORROW,
            "let kept = {\n    let mut short = \"xy\";\n    let eb = if long.length > 0 then EitherBorrow.Left (ref long) else EitherBorrow.Right (ref short);\n    match eb with\n    | EitherBorrow.Left s -> { short = \"changed\"; s }\n    | _ -> ref long\n}\nkept.length",
        ),
        // Swapped regions across record <-> union nesting preserve slot independence.
        program(
            &swapped_holder,
            "let kept = {\n    let short = \"xy\";\n    let h = Holder { eb: EitherBorrow.Right (ref long) };\n    let w = WrapPair.Wrapped (Pair { left: ref short, right: ref long });\n    let a = match h.eb with | EitherBorrow.Right s -> s | _ -> ref long;\n    let b = match w with | WrapPair.Wrapped (Pair { right = r }) -> r | _ -> ref long;\n    if a.length == b.length then a else b\n}\nkept.length",
        ),
        // Flipping region slots through a contracted function.
        program(
            EITHER_BORROW,
            "let kept = {\n    let short = \"xy\";\n    let flipped = flip_either (make_right (ref short) (ref long));\n    match flipped with | EitherBorrow.Left s -> s | _ -> ref long\n}\nkept.length",
        ),
    ] {
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }

    for (source, code, fragment) in [
        // Dangling `Bulk` slice escaping buffer scope -> E1013.
        (
            format!(
                "{RESP_VIEW}let bad = {{\n    let buf = [36ubyte, 65ubyte];\n    match parse_one (ref buf) with\n    | Maybe.Some (RespView.Bulk s, _) -> s\n    | _ -> ref [0ubyte][0..0]\n}}\nbad.length"
            ),
            "E1013",
            "",
        ),
        // Mutating buffer while `RespView` is still live -> E1014.
        (
            format!(
                "{RESP_VIEW}let mut buf = [36ubyte, 65ubyte]\nlet r = decode_result (ref buf)\nbuf = [0ubyte]\nmatch r with | Result.Ok (RespView.Bulk s) -> s.length | _ -> 0"
            ),
            "E1014",
            "access conflicts with a live borrow",
        ),
        // `EitherBorrow.Right` carries short lifetime and cannot escape -> E1013.
        (
            program(
                EITHER_BORROW,
                "let bad = {\n    let short = \"xy\";\n    let eb = EitherBorrow.Right (ref short);\n    match eb with | EitherBorrow.Right s -> s | _ -> ref long\n}\nbad.length",
            ),
            "E1013",
            "",
        ),
        // `Vec.push_mut` keeps slot-1 borrows of a multi-region union -> E1013.
        (
            program(
                EITHER_BORROW,
                "let mut items = Vec.empty()\nVec.push_mut (EitherBorrow.Left (ref long)) (ref mut items)\n{ let short = \"xy\"; Vec.push_mut (EitherBorrow.Right (ref short)) (ref mut items); }\nVec.len (ref items)",
            ),
            "E1013",
            "",
        ),
        // Inexact dereference merges slots conservatively -> E1013.
        (
            program(
                &format!(
                    "{EITHER_BORROW}record Trick {{r s}} {{ first: ref {{r}} string, inner: EitherBorrow {{s r}} }}\n\
                     def inner_ref :: ref Trick -> ref EitherBorrow = \\t -> ref t.inner\n"
                ),
                "let bad = {\n    let short = \"xy\";\n    let t = Trick { first: ref long, inner: EitherBorrow.Left (ref short) };\n    let p = inner_ref (ref t);\n    match deref p with | EitherBorrow.Left s -> s | _ -> ref long\n}\nbad.length",
            ),
            "E1013",
            "",
        ),
        // `tzroutine` capture, channel send, and regionless `Dyn.of` rejected with E1013.
        (
            format!(
                "{RESP_VIEW}let buf = [58ubyte, 49ubyte]\nlet r = RespView.Integer 1\ntzroutine {{ let _x = r }}\nbuf.length"
            ),
            "E1013",
            "",
        ),
        (
            format!("{RESP_VIEW}let ch = Channel.make 1\nChannel.send ch (RespView.Integer 1)\n0"),
            "E1013",
            "",
        ),
        (
            format!(
                "{RESP_VIEW}class Tag<'a> {{ def tag_id :: ref 'a -> i64 }}\ninstance Tag<RespView> {{ fn tag_id _ = 1 }}\nlet d: dyn Tag = Dyn.of (RespView.Integer 1)\nTag.tag_id (ref d)"
            ),
            "E1013",
            "cannot hold borrowed data",
        ),
    ] {
        rejects_with(&source, code, fragment);
    }
}

#[test]
fn a46_union_exclusive_borrows_and_nested_views() {
    let exclusive_union = format!(
        "{EXCLUSIVE}\
         union Edit {{r}} = WriteInt of ref mut {{r}} i64 | WriteSlice of ref mut {{r}} [i64..] | Advance of Counter {{r}} | Skip\n\
         record EditSession {{r}} {{ step: Edit {{r}}, count: i64 }}\n\
         union EditorOp {{r s}} = Retarget of ref mut {{r}} View {{s}} | Noop\n{TARGETS}"
    );
    for body in [
        // Exclusive union cases reborrow and mutate targets, and release on `Skip`.
        "let mut x = 10\nlet mut arr = [1, 2, 3]\nlet e1 = Edit.WriteInt (ref mut x)\nmatch e1 with | Edit.WriteInt p -> add_to p 5 | _ -> ()\nlet e2 = Edit.WriteSlice (ref mut arr[0..])\nmatch e2 with | Edit.WriteSlice s -> Array.write 1 20 s | _ -> ()\nlet e3 = EditSession { step: Edit.Advance (Counter { value: ref mut x, step: 7 }), count: 1 }\nmatch e3.step with | Edit.Advance c -> add_to c.value c.step | _ -> ()\nx + arr[1]",
        // Named target region on union case stores borrowed aggregate into caller's owner.
        "def apply_op {r s} :: EditorOp {r s} -> ref {s} string -> unit = \\op text -> match op with | EditorOp.Retarget v -> deref v = View { text: text } | EditorOp.Noop -> ()\nlet long = \"abcdef\"\nlet mut v = View { text: ref long }\nlet next = \"xyz\"\napply_op (EditorOp.Retarget (ref mut v)) (ref next)\nv.text.length",
    ] {
        let source = format!("{exclusive_union}{body}");
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }

    // Phase 2: self-referential slice union (`ArrayVal of ref {r} [RespNode {r}]`) including `Sync` check,
    // plus heap-boxed recursive union with shared borrows (`Expr {r}`).
    let nested_views = "\
union RespNode {r} =
    | Bulk of ref {r} [ubyte]
    | Int of i64
    | ArrayVal of ref {r} [RespNode {r}]
union Expr {r} =
    | Atom of ref {r} utf8string
    | Num of i64
    | Add of (Expr {r} * Expr {r})
def rec sum_resp :: ref RespNode -> i64
fn rec sum_resp node =
    match node with
    | RespNode.Bulk b -> b.length
    | RespNode.Int n -> n
    | RespNode.ArrayVal items ->
        let mut acc = 0
        for item in items do
            acc = acc + sum_resp (ref item)
        acc
def rec eval_expr :: own Expr -> i64
fn rec eval_expr e =
    match e with
    | Expr.Atom s -> s.length
    | Expr.Num n -> n
    | Expr.Add (l, r) -> eval_expr l + eval_expr r
def check_sync :: Sync<'a> => ref 'a -> i64
fn check_sync _ = 1
let raw = [65ubyte, 66ubyte, 67ubyte]
let children = [RespNode.Bulk (ref raw[0..2]), RespNode.Int 10]
let root = RespNode.ArrayVal (ref children[0..])
let sync_ok = check_sync (ref root)
let src = u8\"hello\"
let tree = Expr.Add (Expr.Atom (ref src), Expr.Num 7)
sync_ok + sum_resp (ref root) + eval_expr tree
";
    let nested_mod = analyze(nested_views).unwrap_or_else(|e| panic!("{e:?}"));
    for wasm in [false, true] {
        llvm::emit_target(&nested_mod, llvm::Entry::Library, wasm).unwrap();
    }

    for (source, code, fragment) in [
        (
            "union Bad = Write of ref mut i64\n0".to_owned(),
            "E1013",
            "owned values",
        ),
        (
            "union Bad {r} = Write of ref mut i64 | Other of ref {r} i64\n0".to_owned(),
            "E1013",
            "exclusive borrow payload of case 'Write' needs a named region",
        ),
        (
            format!("{EXCLUSIVE}union Bad = Hold of Counter\n0"),
            "E1013",
            "case 'Hold' stores an exclusive borrow inside record 'Counter'",
        ),
        (
            format!("{exclusive_union}record Bad {{ op: Edit }}\n0"),
            "E1013",
            "field 'op' stores an exclusive borrow inside union 'Edit'",
        ),
        (
            format!(
                "{EXCLUSIVE}record Link {{r}} {{ head: Counter {{r}}, tail: RecBad {{r}} }}\nunion RecBad {{r}} = End | Next of Link {{r}}\n0"
            ),
            "E1013",
            "recursive union 'RecBad' cannot hold exclusive borrows",
        ),
        (
            "record GenExcl<'a> {r} { target: ref mut {r} i64, extra: 'a }\nunion Bad {r} = Hold of GenExcl<ref {r} string> {r}\n0"
                .to_owned(),
            "E1013",
            "only one position in case 'Hold' may use it",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet xs = [Edit.WriteInt (ref mut x)]\nxs.length"),
            "E1005",
            "array and list elements cannot contain mutable references",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet m = Maybe.Some (Edit.WriteInt (ref mut x))\n0"),
            "E1013",
            "union payloads cannot store mutable references",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet e = Edit.WriteInt (ref mut x)\nlet dup = e\nmatch e with | Edit.WriteInt p -> deref p | _ -> 0 + (match dup with | _ -> 0)"),
            "E1012",
            "use of moved or partially moved value 'e'",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet e = Edit.WriteInt (ref mut x)\nlet r = ref e\nmatch r with | Edit.WriteInt p -> deref p = 9 | _ -> ()\nx"),
            "E1012",
            "cannot move a non-Copy value out of a reference",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet e = Edit.WriteInt (ref mut x)\nlet r = ref e\nmatch ref mut (deref r) with | Edit.WriteInt p -> deref (deref p) = 9 | _ -> ()\nx"),
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            format!("{exclusive_union}let mut x = 1\nlet e = Edit.WriteInt (ref mut x)\nlet f = \\() -> match ref e with | Edit.Skip -> 0 | _ -> 1\nf ()"),
            "E1005",
            "Edit in a reusable function",
        ),
        (
            format!(
                "{exclusive_union}def apply_op {{r s}} :: EditorOp {{r s}} -> ref {{s}} string -> unit = \\op text -> match op with | EditorOp.Retarget v -> deref v = View {{ text: text }} | EditorOp.Noop -> ()\n\
                 let long = \"abcdef\"\nlet mut v = View {{ text: ref long }}\n{{ let short = \"xy\"; apply_op (EditorOp.Retarget (ref mut v)) (ref short) }}\nv.text.length"
            ),
            "E1013",
            "assignment lets a reference outlive its owner",
        ),
    ] {
        rejects_with(&source, code, fragment);
    }
}

#[test]
fn c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending() {
    // 1. Zero-copy slice & A46 borrowed-union iterators allow collecting borrowed items across iterations
    //    (because `{a}` ends per step while `{r}` tracks the underlying buffer).
    let collect_ok = r#"union Tok { r } = Word of ref { r } [ubyte] | Num of i64
record TokIter { r } { bytes: ref { r } [ubyte], done: bool }
instance Iterator<TokIter, Tok> {
    fn next self =
        if self.done then Maybe.None
        else
            self.done = true
            let b = self.bytes
            Maybe.Some (Tok.Word (ref b[0..]))
}

export def collect_all :: i64
fn collect_all =
    let hay = "a\nb\nc"B
    let mut lines: Vec<ref [ubyte]> = Vec.empty()
    for line in Iter.lines_bytes (ref hay) do
        Vec.push_mut line (ref mut lines)
    let mut toks: Vec<Tok> = Vec.empty()
    for tok in (TokIter { bytes: ref hay, done: false }) do
        Vec.push_mut tok (ref mut toks)
    // Lending iterator (borrows its own inline buffer) works within each iteration.
    let lend_ok = lending_sum ()
    Vec.len (ref lines) + Vec.len (ref toks) + lend_ok

record Lending { buf: [ubyte; 4], count: i64 }
instance Iterator<Lending, ref [ubyte]> {
    fn next self =
        if self.count <= 0 then Maybe.None
        else
            self.count -= 1
            Maybe.Some (ref self.buf[0 ..< 4])
}
def lending_sum :: unit -> i64 = \() ->
    let mut s = 0
    for chunk in (Lending { buf: [1ubyte, 2ubyte, 3ubyte, 4ubyte], count: 2 }) do
        s += chunk.length
    s
"#;
    let m = tsuzuri::analyze_with_edition(collect_ok, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|e| panic!("{e:?}"));
    for wasm in [false, true] {
        llvm::emit_target(&m, llvm::Entry::Library, wasm).unwrap();
    }

    // 2. Lifetime escapes (E1013), concurrent mutation of underlying buffer (E1014), lending escape (E1013/E1014),
    //    tzroutine / Dyn escape (E1013), and move-after-consumption of non-Copy iterators (E1012).
    for (source, code) in [
        // Returning yielded slice of local buffer from function -> E1013.
        (
            "fn bad() -> ref [ubyte] { let hay = [1ubyte, 2ubyte]; let mut it = Iter.lines_bytes (ref hay); Maybe.get (Iterator.next (ref mut it)) }\n0",
            "E1013",
        ),
        // Escaping yielded slice out of inner block scope -> E1013.
        (
            "let empty = \"\"B\nlet mut out: ref [ubyte] = ref empty\n{ let hay = [1ubyte, 2ubyte]; for line in Iter.lines_bytes (ref hay) do out = line }\nout.length",
            "E1013",
        ),
        // Returning A46 borrowed union yielded by iterator beyond local buffer lifetime -> E1013.
        (
            "union Tok { r } = Word of ref { r } [ubyte] | End\n\
             record Lex { r } { b: ref { r } [ubyte], done: bool }\n\
             instance Iterator<Lex, Tok> { fn next s = if s.done then Maybe.None else { s.done = true; let b = s.b; Maybe.Some (Tok.Word (ref b[0..])) } }\n\
             def escape :: unit -> Tok = \\() -> { let hay = [1ubyte]; let mut it = Lex { b: ref hay, done: false }; Maybe.or Tok.End (Iterator.next (ref mut it)) }\n0",
            "E1013",
        ),
        // Mutating underlying buffer while iterator is live -> E1014.
        (
            "let mut hay = [65ubyte, 10ubyte, 66ubyte]\nlet mut it = Iter.lines_bytes (ref hay)\nhay = [67ubyte]\nlet _ = Iterator.next (ref mut it)\n0",
            "E1014",
        ),
        // Mutating underlying buffer inside loop body while iterator borrows it -> E1014.
        (
            "let mut hay = [65ubyte, 10ubyte, 66ubyte]\nfor _line in Iter.lines_bytes (ref hay) do hay = [67ubyte]\n0",
            "E1014",
        ),
        // Mutating underlying buffer after loop while a yielded slice is still live -> E1014.
        (
            "let empty = \"\"B\nlet mut hay = [65ubyte, 10ubyte, 66ubyte]\nlet mut kept: ref [ubyte] = ref empty\nfor line in Iter.lines_bytes (ref hay) do kept = line\nhay = [67ubyte]\nkept.length",
            "E1014",
        ),
        // Capturing borrowed iterator into tzroutine -> E1013.
        (
            "let hay = [65ubyte]\nlet it = Iter.lines_bytes (ref hay)\ntzroutine { let mut c = 0; for _l in it do c += 1 }\n0",
            "E1013",
        ),
        // Lending iterator slice cannot be stored across iterations -> E1014.
        (
            "record Lending { buf: [ubyte; 4], count: i64 }\n\
             instance Iterator<Lending, ref [ubyte]> { fn next s = if s.count <= 0 then Maybe.None else { s.count -= 1; Maybe.Some (ref s.buf[0 ..< 4]) } }\n\
             let mut out: Vec<ref [ubyte]> = Vec.empty()\n\
             for chunk in (Lending { buf: [1ubyte, 2ubyte, 3ubyte, 4ubyte], count: 2 }) do Vec.push_mut chunk (ref mut out)\n0",
            "E1014",
        ),
        // Lending iterator slice cannot be saved into an outer variable across loop steps -> E1014.
        (
            "record Lending { buf: [ubyte; 4], count: i64 }\n\
             instance Iterator<Lending, ref [ubyte]> { fn next s = if s.count <= 0 then Maybe.None else { s.count -= 1; Maybe.Some (ref s.buf[0 ..< 4]) } }\n\
             let empty = \"\"B\n\
             let mut saved: ref [ubyte] = ref empty\n\
             for chunk in (Lending { buf: [1ubyte, 2ubyte, 3ubyte, 4ubyte], count: 1 }) do saved = chunk\n\
             saved.length",
            "E1014",
        ),
        // Lending iterator slice cannot be returned from a function -> E1013.
        (
            "record Lending { buf: [ubyte; 4], count: i64 }\n\
             instance Iterator<Lending, ref [ubyte]> { fn next s = if s.count <= 0 then Maybe.None else { s.count -= 1; Maybe.Some (ref s.buf[0 ..< 4]) } }\n\
             fn bad() -> ref [ubyte] { let mut l = Lending { buf: [1ubyte, 2ubyte, 3ubyte, 4ubyte], count: 1 }; Maybe.get (Iterator.next (ref mut l)) }\n0",
            "E1013",
        ),
        // Non-Copy iterator (DrainBack) is consumed by by-value `for` -> E1012 on reuse.
        (
            "let mut v = Vec.of_array [1, 2]\nlet it = Iter.drain_back (ref mut v)\nfor _x in it do ()\nfor _y in it do ()\n0",
            "E1012",
        ),
        // Reading or mutating the iterator binding inside `for x in ref mut it` conflicts -> E1014.
        (
            "let mut it = Iter.range 0 4\nfor _x in ref mut it do { let _ = Iterator.next (ref mut it); () }\n0",
            "E1014",
        ),
    ] {
        let err = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .expect_err(source);
        assert_eq!(err.code, code, "{source}\n{}: {}", err.code, err.message);
    }
}

#[test]
fn g88_reborrowing_stored_exclusive_reference_blocks_holder_borrows() {
    let repro = "\
record Cell {r} { items: ref mut {r} [i64], tag: i64 }
def poke :: ref mut Cell -> i64 = \\cell -> { (deref cell.items)[0] = 99; 0 }
let mut xs = [1, 2, 3]
let mut cell = Cell { items: ref mut xs, tag: 0 }
let q = ref mut (deref cell.items)
let k = poke (ref mut cell)
(deref q)[k] += 50
xs[0]";
    let err = tsuzuri::analyze_with_edition(repro, tsuzuri::syntax::Edition::LATEST)
        .expect_err(repro)
        .into_data();
    assert_eq!(err.code, "E1014");
    assert_eq!(&repro[err.span.start..err.span.end], "(ref mut cell)");

    let index_mut_prelude = "\
record Foo { v: i64 }
instance Index<Foo, i64, i64> { fn index _k self = self.v }
instance IndexMut<Foo, i64, i64> { fn index_mut _k x self = deref self = Foo { v: x } }
record Cell {r} { items: ref mut {r} [Foo], tag: i64 }
def tick :: ref mut Cell -> i64 = \\cell -> { cell.tag += 1; 0 }
";
    let tick_in_key = format!(
        "{index_mut_prelude}let mut xs = [Foo {{ v: 1 }}]\nlet mut cell = Cell {{ items: ref mut xs, tag: 0 }}\n(deref cell.items)[0][tick (ref mut cell)] += 50\n0"
    );
    let tick_err = tsuzuri::analyze_with_edition(&tick_in_key, tsuzuri::syntax::Edition::LATEST)
        .expect_err(&tick_in_key)
        .into_data();
    assert_eq!(tick_err.code, "E1014");
    assert_eq!(
        &tick_in_key[tick_err.span.start..tick_err.span.end],
        "(ref mut cell)"
    );
    assert!(
        tick_err
            .help
            .as_deref()
            .is_some_and(|h| h.contains("compute the key into a 'let' first")),
        "{tick_err:?}"
    );

    let cell_prelude = "\
record Cell {r} { items: ref mut {r} [i64], tag: i64 }
record Outer {r} { cell: Cell {r}, n: i64 }
def poke :: ref mut Cell -> i64 = \\cell -> { (deref cell.items)[0] = 99; 0 }
def peek :: ref Cell -> i64 = \\cell -> (deref cell.items)[0]
def poke_outer :: ref mut Outer -> i64 = \\o -> { (deref o.cell.items)[0] = 99; 0 }
def poke_r :: ref mut (ref mut [i64]) -> i64 = \\rr -> { (deref (deref rr))[0] = 99; 0 }
def peek_r :: ref (ref mut [i64]) -> i64 = \\rr -> (deref (deref rr))[0]
";
    for body in [
        // Derived compound-assignment key borrowing `cell`.
        "let mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\n(deref cell.items)[poke (ref mut cell)] += 50\n0",
        // Explicit and implicit shared borrows of `cell` while exclusive reborrow is live.
        "let mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet q = ref mut (deref cell.items)\nlet v = peek (ref cell)\n(deref q)[0] = v + 50\n0",
        "let mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet q = ref mut (deref cell.items)\nlet v = peek cell\n(deref q)[0] = v + 50\n0",
        // Exclusive borrow of `cell` while shared reborrow of its exclusive field is live.
        "let mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\nlet q = ref (deref cell.items)\nlet k = poke (ref mut cell)\nq[k]",
        // Local reference of the same shape (`ref mut (ref mut [i64])` and `ref (ref mut [i64])`).
        "let mut xs = [1, 2, 3]\nlet mut r = ref mut xs\nlet q = ref mut (deref r)\nlet k = poke_r r\n(deref q)[k] += 50\n0",
        "let mut xs = [1, 2, 3]\nlet r = ref mut xs\nlet q = ref mut (deref r)\nlet v = peek_r r\n(deref q)[0] = v + 50\n0",
        // Nested record and record parameter.
        "let mut xs = [1, 2, 3]\nlet mut outer = Outer { cell: Cell { items: ref mut xs, tag: 0 }, n: 1 }\nlet q = ref mut (deref outer.cell.items)\nlet k = poke_outer (ref mut outer)\n(deref q)[k] += 50\n0",
        "def run :: Cell -> i64 = \\c -> { let mut cell = c; let q = ref mut (deref cell.items); let k = poke (ref mut cell); (deref q)[k] += 50; (deref q)[0] }\n0",
        "def run :: ref mut Cell -> i64 = \\cell -> { let q = ref mut (deref cell.items); let k = poke (ref mut cell); (deref q)[k] += 50; (deref q)[0] }\n0",
        // Two-phase call argument activation (both argument orders and implicit shared borrow).
        "def both :: ref mut Cell -> ref mut [i64] -> i64 = \\c q -> { (deref c.items)[0] = 99; (deref q)[0] += 50; 0 }\nlet mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\nboth (ref mut cell) (ref mut (deref cell.items))",
        "def both :: ref mut [i64] -> ref mut Cell -> i64 = \\q c -> { (deref c.items)[0] = 99; (deref q)[0] += 50; 0 }\nlet mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\nboth (ref mut (deref cell.items)) (ref mut cell)",
        "def alias_cell :: ref mut [i64] -> ref Cell -> i64 = \\q c -> { (deref q)[0] = 88; (deref c.items)[0] }\nlet mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nalias_cell (ref mut (deref cell.items)) cell",
        "def alias_rev :: ref Cell -> i64 -> i64 = \\c n -> (deref c.items)[0] + n\nlet mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nalias_rev cell ({ let q = ref mut (deref cell.items); (deref q)[0] = 88; 0 })",
        "instance Eq<Cell> {\n    fn eq a b = (deref a.items)[0] == (deref b.items)[0]\n    fn ne a b = (deref a.items)[0] != (deref b.items)[0]\n}\nlet mut xs = [1, 2, 3]\nlet mut ys = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet other = Cell { items: ref mut ys, tag: 0 }\nif cell == { let q = ref mut (deref cell.items); (deref q)[0] = 88; other } then 1 else 0",
        "instance Eq<Cell> {\n    fn eq a b = (deref a.items)[0] == (deref b.items)[0]\n    fn ne a b = (deref a.items)[0] != (deref b.items)[0]\n}\nlet mut xs = [1, 2, 3]\nlet mut ys = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\nlet other = Cell { items: ref mut ys, tag: 0 }\nlet h = ref mut cell\nif (deref h) == { let q = ref mut (deref h.items); (deref q)[0] = 88; other } then 1 else 0",
        "instance Eq<Cell> {\n    fn eq a b = (deref a.items)[0] == (deref b.items)[0]\n    fn ne a b = (deref a.items)[0] != (deref b.items)[0]\n}\nlet mut xs = [1, 2, 3]\nlet mut ys = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet other = Cell { items: ref mut ys, tag: 0 }\nlet q = ref mut (deref cell.items)\nlet same = cell == other\n(deref q)[0] = 88\nif same then 1 else 0",
        // Symmetric order: shared borrow of `cell` kept live across an exclusive reborrow.
        "let mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet v = ref cell\nlet q = ref mut (deref cell.items)\n(deref q)[0] = 88\npeek v",
        // Overwriting or dropping a `Drop` holder that reads its exclusive field while reborrowed.
        "record Guard {r} { items: ref mut {r} [i64] }\ninstance Drop<Guard> { fn drop self = { let _ = (deref self.items)[0]; () } }\nlet mut xs = [1, 2, 3]\nlet mut ys = [4, 5, 6]\nlet mut g = Guard { items: ref mut xs }\nlet q = ref mut (deref g.items)\ng = Guard { items: ref mut ys }\n(deref q)[0] += 50\n0",
    ] {
        let source = format!("{cell_prelude}{body}");
        let err = tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
            .expect_err(&source);
        assert_eq!(err.code, "E1014", "{source}\n{}: {}", err.code, err.message);
    }

    // Accepted forms: after reborrow's last use, let-bound key before indexing, shared reborrow
    // with shared holder borrow, sibling Copy field access, and shared-reference fields / tuples / Maybe.
    let let_bound_tick = format!(
        "{index_mut_prelude}let mut xs = [Foo {{ v: 1 }}]\nlet mut cell = Cell {{ items: ref mut xs, tag: 0 }}\nlet k = tick (ref mut cell)\n(deref cell.items)[0][k] += 50\nlet tag = cell.tag\nxs[0].v + tag"
    );
    tsuzuri::analyze_with_edition(&let_bound_tick, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|e| panic!("{let_bound_tick}\n{e:?}"));

    for body in [
        "let mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 0 }\nlet q = ref mut (deref cell.items)\n(deref q)[0] += 50\nlet _ = poke (ref mut cell)\nxs[0]",
        "def first {r} :: Cell {r} -> ref {r} i64 = \\c -> ref (deref c.items)[0]\nlet mut xs = [1, 2, 3]\nlet r = { let cell = Cell { items: ref mut xs, tag: 0 }; first cell }\nderef r",
        "instance Eq<Cell> {\n    fn eq a b = (deref a.items)[0] == (deref b.items)[0]\n    fn ne a b = (deref a.items)[0] != (deref b.items)[0]\n}\ndef get_outer {r} :: own string -> ref {r} Outer {r} -> ref {r} Outer {r} = \\_s o -> o\nlet mut xs = [1, 2, 3]\nlet mut ys = [1, 2, 3]\nlet outer = Outer { cell: Cell { items: ref mut xs, tag: 0 }, n: 1 }\nlet other = Cell { items: ref mut ys, tag: 0 }\nlet token = \"tok\" + \"en\"\nif (get_outer token (ref outer)).cell == other then 1 else 0",
        "let mut xs = [1, 2, 3]\nlet mut r = ref mut xs\nlet q = ref mut (deref r)\n(deref q)[0] += 50\nlet _ = poke_r r\nxs[0]",
        "let mut xs = [1, 2, 3]\nlet cell = Cell { items: ref mut xs, tag: 0 }\nlet q = ref (deref cell.items)\nlet v = peek (ref cell) + peek cell\nq[0] + v",
        "let mut xs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut xs, tag: 7 }\nlet q = ref mut (deref cell.items)\ncell.tag = cell.tag + 1\n(deref q)[0] += cell.tag\nxs[0]",
        "record SCell {r} { items: ref {r} [i64], tag: i64 }\ndef poke_s {a b} :: ref mut {a} SCell {b} -> ref {b} [i64] -> unit = \\c y -> c.items = y\ndef poke_m :: ref mut (Maybe<ref [i64]>) -> unit = \\m -> deref m = None\ndef poke_t :: ref mut (ref [i64] * i64) -> unit = \\_t -> ()\nlet xs = [1, 2, 3]\nlet ys = [4, 5, 6]\nlet mut sc = SCell { items: ref xs, tag: 0 }\nlet q1 = ref (deref sc.items)\npoke_s (ref mut sc) (ref ys)\nlet mut m: Maybe<ref [i64]> = Some (ref xs)\nlet q2 = match m with | Some r -> ref (deref r) | None -> ref xs\npoke_m (ref mut m)\nlet mut t = (ref xs, 1)\nlet q3 = match ref t with | (r, _) -> ref (deref r)\npoke_t (ref mut t)\nq1[0] + q2[0] + q3[0]",
    ] {
        let source = format!("{cell_prelude}{body}");
        tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|e| panic!("{source}\n{e:?}"));
    }
}

/// GA27: a lending iterator that lends its inline buffer (elements 101, 201, 301) and one that lends
/// the heap array it owns. Neither gets the region contract `{ a r }`: they hold no stored reference.
const GA27_LENDING: &str = r#"record Lend { buf: [i64; 2], count: i64 }
instance Iterator<Lend, ref i64> {
    fn next self =
        if self.count <= 0 then Maybe.None
        else
            self.count -= 1
            self.buf[0] = self.buf[0] + 100
            Maybe.Some (ref self.buf[0])
}
record Own<'a> { items: ['a], index: i64 }
instance Iterator<Own<'a>, ref 'a> {
    fn next self =
        let i = self.index
        if i >= 0 && i < self.items.length then
            self.index = i + 1
            Maybe.Some (ref self.items[i])
        else Maybe.None
}
"#;

fn ga27_accepts(body: &str) {
    let source = format!("{GA27_LENDING}{body}");
    tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
}

fn ga27_rejects(body: &str, code: &str) {
    let source = format!("{GA27_LENDING}{body}");
    let error = tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
        .expect_err(&source);
    assert_eq!(
        error.code, code,
        "{source}\n{}: {}",
        error.code, error.message
    );
}

/// GA27 Phase 1: `Iter.filter` and `Iter.filter_map` keep no element across the next step, so they
/// check over every iterator; a consumer that keeps a lending iterator's element across steps is
/// still rejected.
#[test]
fn ga27_filter_and_filter_map_accept_borrowing_and_lending_iterators() {
    for body in [
        "let xs = [1, 2, 3, 4]\nIter.count (Iter.filter (\\_v -> true) (Iter.slice (ref xs)))",
        "let xs = [1, 2, 3, 4]\nlet mut total = 0\nfor x in Iter.filter (\\v -> deref (deref v) > 1) (Iter.slice (ref xs)) do total += deref x\ntotal",
        "let xs = [1, 2, 3, 4]\nIter.count (Iter.filter_map (\\v -> if deref v > 1 then Maybe.Some v else Maybe.None) (Iter.slice (ref xs)))",
        "let hay = \"a\\nbb\\nccc\"B\nIter.count (Iter.filter (\\l -> (deref l).length > 1) (Iter.lines_bytes (ref hay)))",
        "let hay = \"a,bb,ccc\"B\nIter.count (Iter.filter (\\l -> (deref l).length > 1) (Iter.split_byte 44ubyte (ref hay)))",
        "let sep = \", \"B\nlet hay = \"a, bb, ccc\"B\nIter.count (Iter.filter (\\l -> (deref l).length > 1) (Iter.split_bytes (ref sep) (ref hay)))",
        "let text = u8\"a\\nbb\\nccc\"\nIter.count (Iter.filter (\\l -> (deref l).length > 1) (Iter.lines_utf8 (ref text)))",
        "let sep = u8\",\"\nlet text = u8\"a,bb,ccc\"\nIter.count (Iter.filter (\\l -> (deref l).length > 1) (Iter.split_utf8 (ref sep) (ref text)))",
        "Iter.count (Iter.filter (\\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend { buf: [1, 0], count: 3 }))",
        "let mut total = 0\nfor v in Iter.filter (\\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend { buf: [1, 0], count: 3 }) do total += deref v\ntotal",
        "let xs = [1, 2, 3, 4, 5, 6]\nIter.fold (\\acc v -> acc + deref v) 0 (Iter.filter (\\v -> (deref (deref v)) % 2 == 0) (Iter.filter (\\v -> deref (deref v) > 2) (Iter.slice (ref xs))))",
        "let xs = [1, 2, 3, 4, 5, 6]\nIter.fold (\\acc v -> acc + deref v) 0 (Iter.take 2 (Iter.filter (\\v -> (deref (deref v)) % 2 == 0) (Iter.skip 1 (Iter.slice (ref xs)))))",
    ] {
        ga27_accepts(body);
    }
    ga27_rejects(
        "match Iter.last (Iter.filter (\\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend { buf: [1, 0], count: 3 })) with\n| Maybe.Some v -> deref v\n| Maybe.None -> 0",
        "E1014",
    );
}

/// GA27 Phase 2 (S2): the result of a contract `{ a r }` call through a reference parameter holds
/// what the parameter's target holds, so an adapter's `next` returns contents and the elements of
/// an adapter over a borrowing iterator outlive the step. Lending iterators, escapes from the
/// source's scope, and writes of the source while an element lives stay rejected.
#[test]
fn ga27_region_contract_results_through_reference_parameters() {
    const LAST: &str = "| Maybe.Some v -> deref v\n| Maybe.None -> 0";
    for body in [
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.take 3 (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.skip 1 (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.chain (Iter.slice (ref xs)) (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.map (\\v -> v) (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.filter (\\v -> deref (deref v) > 1) (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.step_by 2 (Iter.slice (ref xs))) with\n{LAST}"),
        "let xs = [1, 2, 3, 4]\nmatch Iter.last (Iter.enumerate (Iter.slice (ref xs))) with\n| Maybe.Some (i, v) -> i + deref v\n| Maybe.None -> 0".to_owned(),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.find (\\v -> deref (deref v) > 2) (Iter.take 4 (Iter.slice (ref xs))) with\n{LAST}"),
        format!("let xs = [1, 2, 3, 4]\nmatch Iter.nth 1 (Iter.take 4 (Iter.slice (ref xs))) with\n{LAST}"),
        "let xs = [1, 2, 3, 4]\nlet v = Iter.to_vec (Iter.take 3 (Iter.slice (ref xs)))\nVec.len (ref v)".to_owned(),
        "let xs = [1, 2, 3, 4]\nlet a = Iter.to_array (Iter.filter (\\v -> deref (deref v) > 1) (Iter.slice (ref xs)))\nderef a[0]".to_owned(),
        "let xs = [1, 2, 3, 4]\nderef (Iter.fold (\\acc v -> if deref v > deref acc then v else acc) (ref xs[0]) (Iter.take 3 (Iter.slice (ref xs))))".to_owned(),
        "let xs = [1, 2, 3, 4]\nlet mut it = Iter.slice (ref xs)\nlet a = Iter.next (ref mut it)\nlet b = Iter.next (ref mut it)\nmatch (a, b) with\n| (Maybe.Some x, Maybe.Some y) -> deref x + deref y\n| _ -> 0".to_owned(),
        "record Wrap<'it> { inner: 'it }\n\
         def two_w :: Iterator<'it, 'a> => ref mut Wrap<'it> -> Maybe<('a * 'a)> = \\w ->\n    let a = Iterator.next (ref mut w.inner)\n    let b = Iterator.next (ref mut w.inner)\n    match (a, b) with\n    | (Maybe.Some x, Maybe.Some y) -> Maybe.Some (x, y)\n    | _ -> Maybe.None\n\
         let xs = [1, 2, 3, 4]\nlet mut w = Wrap { inner: Iter.slice (ref xs) }\nmatch two_w (ref mut w) with\n| Maybe.Some (x, y) -> deref x + deref y\n| Maybe.None -> 0".to_owned(),
        "let xs = [1, 2, 3, 4]\nlet z = Iter.zip (Iter.slice (ref xs)) (Iter.range 0 3)\nmatch Iter.last z with\n| Maybe.Some (v, i) -> deref v + i\n| Maybe.None -> 0".to_owned(),
        "let hay = \"a\\nb\\nc\"B\nlet mut it = Iter.lines_bytes (ref hay)\nlet a = Iter.next (ref mut it)\nlet b = Iter.next (ref mut it)\nmatch (a, b) with\n| (Maybe.Some x, Maybe.Some y) -> x.length + y.length\n| _ -> 0".to_owned(),
    ] {
        ga27_accepts(&body);
    }
    let two_w = "record Wrap<'it> { inner: 'it }\ndef two_w :: Iterator<'it, 'a> => ref mut Wrap<'it> -> Maybe<('a * 'a)> = \\w ->\n    let a = Iterator.next (ref mut w.inner)\n    let b = Iterator.next (ref mut w.inner)\n    match (a, b) with\n    | (Maybe.Some x, Maybe.Some y) -> Maybe.Some (x, y)\n    | _ -> Maybe.None\n";
    for (body, code) in [
        // Lending iterators: an element kept across steps conflicts with the next step (`E1014`).
        (format!("match Iter.last (Iter.take 2 (Lend {{ buf: [1, 0], count: 3 }})) with\n{LAST}"), "E1014"),
        (format!("match Iter.last (Iter.take 2 (Own {{ items: [1, 2, 3], index: 0 }})) with\n{LAST}"), "E1014"),
        ("let v = Iter.to_vec (Iter.map (\\(r: ref i64) -> r) (Lend { buf: [1, 0], count: 3 }))\nVec.len (ref v)".to_owned(), "E1014"),
        ("let v = Iter.to_vec (Iter.map (\\(r: ref i64) -> r) (Own { items: [1, 2, 3], index: 0 }))\nVec.len (ref v)".to_owned(), "E1014"),
        ("let a = Iter.to_array (Iter.chain (Lend { buf: [1, 0], count: 1 }) (Lend { buf: [1, 0], count: 1 }))\na.length".to_owned(), "E1014"),
        ("let zero = 0\nlet lend = Lend { buf: [1, 0], count: 3 }\nmatch Iter.fold (\\acc p -> p) (0, ref zero) (Iter.enumerate lend) with\n| (i, v) -> i + deref v".to_owned(), "E1014"),
        ("let zero = 0\nlet own = Own { items: [1, 2, 3], index: 0 }\nmatch Iter.fold (\\acc p -> p) (0, ref zero) (Iter.enumerate own) with\n| (i, v) -> i + deref v".to_owned(), "E1014"),
        (format!("match Iter.last (Iter.filter (\\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend {{ buf: [1, 0], count: 3 }})) with\n{LAST}"), "E1014"),
        // Lending iterators: an element that outlives the consumer's own iterator (`E1013`).
        (format!("match Iter.find (\\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend {{ buf: [1, 0], count: 3 }}) with\n{LAST}"), "E1013"),
        (format!("match Iter.find (\\(v: ref (ref i64)) -> deref (deref v) > 1) (Own {{ items: [1, 2, 3], index: 0 }}) with\n{LAST}"), "E1013"),
        (format!("match Iter.nth 1 (Iter.take 3 (Lend {{ buf: [1, 0], count: 3 }})) with\n{LAST}"), "E1013"),
        (format!("match Iter.nth 1 (Own {{ items: [1, 2, 3], index: 0 }}) with\n{LAST}"), "E1013"),
        // A generic function holds two elements of a lending iterator at once.
        (format!("{two_w}let mut w = Wrap {{ inner: Lend {{ buf: [1, 0], count: 3 }} }}\nmatch two_w (ref mut w) with\n| Maybe.Some (x, y) -> deref x + deref y\n| Maybe.None -> 0"), "E1014"),
        (format!("{two_w}let mut w = Wrap {{ inner: Own {{ items: [1, 2, 3], index: 0 }} }}\nmatch two_w (ref mut w) with\n| Maybe.Some (x, y) -> deref x + deref y\n| Maybe.None -> 0"), "E1014"),
        // An iterator with a region that returns a borrow of its own storage breaks its contract.
        ("record Mixed { r } { src: ref { r } [i64], buf: [i64; 2], count: i64 }\ninstance Iterator<Mixed, ref i64> {\n    fn next self =\n        if self.count <= 0 then Maybe.None\n        else\n            self.count -= 1\n            Maybe.Some (ref self.buf[0])\n}\nlet xs = [1, 2]\nIter.count (Mixed { src: ref xs, buf: [1, 2], count: 2 })".to_owned(), "E1013"),
        // The element of an adapter over a borrowing iterator still borrows the source.
        (format!("let r = {{ let xs = [1, 2, 3]; Iter.last (Iter.take 2 (Iter.slice (ref xs))) }}\nmatch r with\n{LAST}"), "E1013"),
        (format!("let mut xs = [1, 2, 3]\nlet r = Iter.last (Iter.take 2 (Iter.slice (ref xs)))\nxs = [4, 5, 6]\nmatch r with\n{LAST}"), "E1014"),
        ("let mut xs = [1, 2, 3, 4]\nlet mut it = Iter.slice (ref xs)\nlet a = Iter.next (ref mut it)\nxs = [9]\nmatch a with\n| Maybe.Some v -> deref v\n| Maybe.None -> 0".to_owned(), "E1014"),
    ] {
        ga27_rejects(&body, code);
    }
}

/// GA27 Phase 3 (S3): `Iter.collect_into` stores borrowed elements behind its output reference, and
/// the output then holds their borrows.
#[test]
fn ga27_collect_into_stores_reference_items() {
    for body in [
        "let xs = [1, 2, 3, 4]\nlet mut out: Vec<ref i64> = Vec.empty()\nIter.collect_into (Iter.slice (ref xs)) (ref mut out)\nVec.len (ref out)",
        "let xs = [1, 2, 3, 4]\nlet mut out: Vec<ref i64> = Vec.empty()\nIter.collect_into (Iter.take 3 (Iter.slice (ref xs))) (ref mut out)\nVec.len (ref out)",
        "let mut out: Vec<i64> = Vec.with_cap 4\nIter.collect_into (Iter.range 1 4) (ref mut out)\nVec.len (ref out)",
    ] {
        ga27_accepts(body);
    }
    for (body, code) in [
        (
            "let mut xs = [1, 2, 3, 4]\nlet mut out: Vec<ref i64> = Vec.empty()\nIter.collect_into (Iter.slice (ref xs)) (ref mut out)\nxs = [5]\nVec.len (ref out)",
            "E1014",
        ),
        (
            "let mut out: Vec<ref i64> = Vec.empty()\n{ let xs = [1, 2, 3, 4]; Iter.collect_into (Iter.slice (ref xs)) (ref mut out) }\nVec.len (ref out)",
            "E1013",
        ),
        (
            "let mut out: Vec<ref i64> = Vec.empty()\nIter.collect_into (Lend { buf: [1, 0], count: 3 }) (ref mut out)\nVec.len (ref out)",
            "E1013",
        ),
    ] {
        ga27_rejects(body, code);
    }
}

/// GA35: in the check before specialization, a call of a class method whose receiver type already
/// determines the instance (`Iterator.next (ref mut it)` and the step of a `for` over a value of a
/// concrete type) uses that instance's region contract and the facts of its body, as the call of
/// the specialized instance does. Its items hold the borrows of the source, not the iterator's
/// exclusive borrow; the items of a lending iterator still hold the iterator's borrow.
#[test]
fn ga35_method_calls_with_a_determined_instance_keep_the_source_borrow() {
    const PAIR: &str =
        "match (a, b) with\n| (Maybe.Some x, Maybe.Some y) -> deref x + deref y\n| _ -> 0";
    const TAKE_SLICE: &str = "record TakeSlice { r } { inner: Iter.SliceIter<i64> { r }, left: i64 }\n\
         instance Iterator<TakeSlice, ref i64> {\n    fn next self =\n        if self.left <= 0 then Maybe.None\n        else\n            self.left -= 1\n            Iterator.next (ref mut self.inner)\n}\n";
    for body in [
        "def f :: ref i64 -> i64 = \\x ->\n    let mut it = Iter.repeat_n 3 x\n    let a = Iterator.next (ref mut it)\n    let b = Iterator.next (ref mut it)\n    match (a, b) with\n    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q\n    | _ -> 0\nf (ref 5)".to_owned(),
        format!("let xs = [1, 2, 3, 4]\nlet mut it = Iter.slice (ref xs)\nlet a = Iterator.next (ref mut it)\nlet b = Iterator.next (ref mut it)\n{PAIR}"),
        format!("let xs = [1, 2, 3, 4]\nlet mut it = Iter.take 3 (Iter.skip 1 (Iter.slice (ref xs)))\nlet a = Iterator.next (ref mut it)\nlet b = Iterator.next (ref mut it)\n{PAIR}"),
        "let hay = \"a\\nbb\\nccc\"B\nlet mut it = Iter.lines_bytes (ref hay)\nlet a = Iterator.next (ref mut it)\nlet b = Iterator.next (ref mut it)\nmatch (a, b) with\n| (Maybe.Some x, Maybe.Some y) -> x.length + y.length\n| _ -> 0".to_owned(),
        "let empty = \"\"B\nlet hay = \"a\\nbb\\nccc\"B\nlet mut kept: ref [ubyte] = ref empty\nfor line in Iter.lines_bytes (ref hay) do kept = line\nkept.length".to_owned(),
        "let xs = [1, 2, 3, 4]\nlet mut best = ref xs[0]\nfor v in Iter.slice (ref xs) do\n    if deref v > deref best then best = v\nderef best".to_owned(),
        format!("{TAKE_SLICE}let xs = [1, 2, 3, 4]\nlet mut it = TakeSlice {{ inner: Iter.slice (ref xs), left: 3 }}\nlet a = Iterator.next (ref mut it)\nlet b = Iterator.next (ref mut it)\n{PAIR}"),
    ] {
        ga27_accepts(&body);
    }
    for (body, code) in [
        // A lending iterator's item is used after the next `next`.
        (format!("let mut l = Lend {{ buf: [1, 0], count: 3 }}\nlet a = Iterator.next (ref mut l)\nlet b = Iterator.next (ref mut l)\n{PAIR}"), "E1014"),
        (format!("let mut o = Own {{ items: [1, 2, 3], index: 0 }}\nlet a = Iterator.next (ref mut o)\nlet b = Iterator.next (ref mut o)\n{PAIR}"), "E1014"),
        (format!("let mut t = Iter.take 2 (Lend {{ buf: [1, 0], count: 3 }})\nlet a = Iterator.next (ref mut t)\nlet b = Iterator.next (ref mut t)\n{PAIR}"), "E1014"),
        (format!("let mut t = Iter.map (\\(r: ref i64) -> r) (Own {{ items: [1, 2, 3], index: 0 }})\nlet a = Iterator.next (ref mut t)\nlet b = Iterator.next (ref mut t)\n{PAIR}"), "E1014"),
        ("let zero = 0\nlet mut kept = ref zero\nfor x in (Lend { buf: [1, 0], count: 3 }) do kept = x\nderef kept".to_owned(), "E1014"),
        ("let zero = 0\nlet mut kept = ref zero\nfor x in Iter.take 2 (Own { items: [1, 2, 3], index: 0 }) do kept = x\nderef kept".to_owned(), "E1014"),
        // The item still borrows the source: it cannot leave the source's block, and the source
        // cannot be replaced while it lives.
        ("def f :: unit -> i64 = \\() ->\n    let r = { let xs = [1, 2, 3]; let mut it = Iter.slice (ref xs); Iterator.next (ref mut it) }\n    match r with\n    | Maybe.Some v -> deref v\n    | Maybe.None -> 0\nf ()".to_owned(), "E1013"),
        ("let mut xs = [1, 2, 3, 4]\nlet mut it = Iter.slice (ref xs)\nlet a = Iterator.next (ref mut it)\nxs = [9]\nmatch a with\n| Maybe.Some v -> deref v\n| Maybe.None -> 0".to_owned(), "E1014"),
        (format!("{TAKE_SLICE}let mut xs = [1, 2, 3, 4]\nlet mut it = TakeSlice {{ inner: Iter.slice (ref xs), left: 3 }}\nlet a = Iterator.next (ref mut it)\nxs = [9]\nmatch a with\n| Maybe.Some v -> deref v\n| Maybe.None -> 0"), "E1014"),
    ] {
        ga27_rejects(&body, code);
    }
    // The two rows of `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending`
    // that the iterator's own borrow used to reject: the line kept by `for` now fails where it
    // outlives `hay` (the block) and where `hay` is replaced while it lives.
    for (source, code, place) in [
        (
            "let empty = \"\"B\nlet mut out: ref [ubyte] = ref empty\n{ let hay = [1ubyte, 2ubyte]; for line in Iter.lines_bytes (ref hay) do out = line }\nout.length",
            "E1013",
            "{ let hay",
        ),
        (
            "let empty = \"\"B\nlet mut hay = [65ubyte, 10ubyte, 66ubyte]\nlet mut kept: ref [ubyte] = ref empty\nfor line in Iter.lines_bytes (ref hay) do kept = line\nhay = [67ubyte]\nkept.length",
            "E1014",
            "hay = [67ubyte]",
        ),
    ] {
        let error = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
        assert_eq!(
            error.span.start,
            source.find(place).unwrap(),
            "{source}\n{error:?}"
        );
    }
}

/// GA35: the check that follows a type error (`check_recovered`) reads the method instances as
/// well, so the form accepted above gets no ownership error next to an unrelated type error.
#[test]
fn ga35_an_unrelated_type_error_adds_no_ownership_error() {
    let body = "def f :: ref i64 -> i64 = \\x ->\n    let mut it = Iter.repeat_n 3 x\n    let a = Iterator.next (ref mut it)\n    let b = Iterator.next (ref mut it)\n    match (a, b) with\n    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q\n    | _ -> 0\n";
    let accepted = format!("{body}f (ref 5)\n");
    tsuzuri::analyze_all(&accepted).unwrap_or_else(|errors| panic!("{accepted}\n{errors:?}"));
    let source = format!("{body}def g :: unit -> i64 = \\() -> \"oops\"\nf (ref 5)\n");
    let codes: Vec<_> = tsuzuri::analyze_all(&source)
        .expect_err(&source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert!(codes.contains(&"E1003"), "{source}\n{codes:?}");
    assert!(!codes.contains(&"E1014"), "{source}\n{codes:?}");
}

fn run_borrowed_record_source(name: &str, source: &str) -> String {
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri_{name}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("Main.tz"), source).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "{source}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// GA44: `builtin_stores` must preserve each callback parameter's type on the `Arg` passed into
/// `$builtin` wrappers so `temporaries_dropped_first` does not conservatively reject temporary
/// lists of non-storing elements (e.g. `i64`) in modules with a `Drop` + `Mutex` sink, while a
/// temporary list of elements that may keep a self-borrow across `Drop` with an opaque callback
/// must still fail with `E1013`.
#[test]
fn ga44_temporary_list_pipeline_with_local_closure_and_drop_sink() {
    let sink_decls = "\
record Caller { f: unit -> i64 }
instance Drop<Caller> {
    fn drop c = { let _x = c.f (); () }
}
def keep :: string -> Mutex<[Caller]> -> unit = \\(s: ref string) (m: ref Mutex<[Caller]>) -> { let t = ref s; Mutex.with_lock m (\\b -> Array.write 0 (Caller { f: \\() -> String.len t }) b) }
";
    let piped = "\
export def f :: i64 -> i64 = \\n ->
    let g: i64 -> i64 = \\v -> v * 3 + 1
    [|n, n + 1|] |> List.map g |> List.sum
f 1
";
    let direct = "\
export def f :: i64 -> i64 = \\n ->
    let g: i64 -> i64 = \\v -> v * 3 + 1
    List.sum (List.map g [|n, n + 1|])
f 1
";
    for (name, source) in [
        ("ga44_sink_piped", format!("{sink_decls}{piped}")),
        ("ga44_sink_direct", format!("{sink_decls}{direct}")),
        ("ga44_plain_piped", piped.to_owned()),
        ("ga44_plain_direct", direct.to_owned()),
    ] {
        tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|e| panic!("{name}:\n{source}\n{}: {}", e.code, e.message));
        assert_eq!(run_borrowed_record_source(name, &source), "11", "{name}");
    }

    // Negative regression: a temporary list holding a record with user `Drop` and a `Mutex` sink
    // passed to `List.map` with an opaque callback parameter may keep a borrow of the temporary
    // element in itself and must still be rejected with `E1013`.
    let negative = "\
record Caller { f: unit -> i64 }
instance Drop<Caller> {
    fn drop c = { let _x = c.f (); () }
}
record Pair { s: string, h: Caller }
def keep :: string -> Mutex<[Caller]> -> unit = \\(s: ref string) (m: ref Mutex<[Caller]>) -> { let t = ref s; Mutex.with_lock m (\\b -> Array.write 0 (Caller { f: \\() -> String.len t }) b) }
def run_map :: own (ref Pair -> i64) -> i64 = \\cb ->
    let mut f = cb
    [|Pair { s: \"hi\", h: Caller { f: \\() -> 1 } }|] |> List.map f |> List.sum
run_map (\\p -> String.len (ref p.s))
";
    let error = tsuzuri::analyze_with_edition(negative, tsuzuri::syntax::Edition::LATEST)
        .expect_err(negative);
    assert_eq!(
        error.code, "E1013",
        "{negative}\n{}: {}",
        error.code, error.message
    );
}

/// GA48: `pop_contents_value` must walk past implicit and explicit reborrows of a `ref mut`
/// parameter to reach the parameter's external root loan, so calling `Iterator.next`, `Iter.next`,
/// `Iterator.next (ref mut (deref it))`, or `Vec.pop_mut` twice on a `ref mut` parameter does not
/// falsely conflict with the first element, while lending iterators and live local reborrow
/// aliasing remain rejected with `E1014`.
#[test]
fn ga48_reference_parameter_iterator_and_pop_mut_walk_to_root_loan() {
    let exact = "\
def two :: ref mut Iter.SliceIter<i64> -> i64 = \\it ->
    let a = Iterator.next it
    let b = Iterator.next it
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two (ref mut it)
";
    let iter_next = "\
def two :: ref mut Iter.SliceIter<i64> -> i64 = \\it ->
    let a = Iter.next it
    let b = Iter.next it
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two (ref mut it)
";
    let explicit_reborrow = "\
def two :: ref mut Iter.SliceIter<i64> -> i64 = \\it ->
    let a = Iterator.next (ref mut (deref it))
    let b = Iterator.next (ref mut (deref it))
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two (ref mut it)
";
    let pop_mut = "\
def pop_two :: ref mut Vec<ref i64> -> i64 = \\v ->
    let a = Vec.pop_mut v
    let b = Vec.pop_mut v
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let x = 2
let y = 3
let mut v: Vec<ref i64> = Vec.empty()
Vec.push_mut (ref x) (ref mut v)
Vec.push_mut (ref y) (ref mut v)
pop_two (ref mut v)
";
    let generic = "\
def two_gen :: ref mut Iter.SliceIter<'t> -> i64 = \\it ->
    let a = Iterator.next it
    let b = Iterator.next it
    match (a, b) with
    | (Maybe.Some _, Maybe.Some _) -> 2
    | _ -> 0
let xs = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two_gen (ref mut it)
";
    let field_reborrow = "\
record Wrap {r} { inner: Iter.SliceIter<i64> { r } }
def two :: ref mut Wrap -> i64 = \\w ->
    let a = Iterator.next (ref mut w.inner)
    let b = Iterator.next (ref mut w.inner)
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs = [1, 2, 3]
let mut w = Wrap { inner: Iter.slice (ref xs) }
two (ref mut w)
";
    for (name, source, expected) in [
        ("ga48_exact", exact, "3"),
        ("ga48_iter_next", iter_next, "3"),
        ("ga48_explicit_reborrow", explicit_reborrow, "3"),
        ("ga48_pop_mut", pop_mut, "5"),
        ("ga48_generic", generic, "2"),
        ("ga48_field_reborrow", field_reborrow, "3"),
    ] {
        tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|e| panic!("{name}:\n{source}\n{}: {}", e.code, e.message));
        assert_eq!(run_borrowed_record_source(name, source), expected, "{name}");
    }

    // Negative: lending iterator parameter must still fail with E1014.
    ga27_rejects(
        "def bad :: ref mut Own<i64> -> i64 = \\it ->\n\
             let a = Iterator.next it\n\
             let b = Iterator.next it\n\
             match (a, b) with\n\
             | (Maybe.Some x, Maybe.Some y) -> deref x + deref y\n\
             | _ -> 0\n\
         let mut o = Own { items: [1, 2, 3], index: 0 }\n\
         bad (ref mut o)",
        "E1014",
    );

    // Negative: live local reborrow aliasing must still fail with E1014.
    ga27_rejects(
        "def bad :: ref mut Iter.SliceIter<i64> -> i64 = \\it ->\n\
             let r = ref mut (deref it)\n\
             let a = Iterator.next r\n\
             let b = Iterator.next it\n\
             let _ = Iterator.next r\n\
             match (a, b) with\n\
             | (Maybe.Some x, Maybe.Some y) -> deref x + deref y\n\
             | _ -> 0\n\
         let xs = [1, 2, 3]\n\
         let mut it = Iter.slice (ref xs)\n\
         bad (ref mut it)",
        "E1014",
    );
}

/// GA49: piped calls of a class method whose instance is determined (`ref mut it |> Iterator.next`)
/// must resolve via `known_callee` (and apply `region_sources` / `region_slots` when present) just
/// like direct calls, while lending iterators and escaping borrows remain rejected.
#[test]
fn ga49_piped_method_call_resolves_known_callee_and_region_contracts() {
    let repeat_n = "\
def f :: ref i64 -> i64 = \\x ->
    let mut it = Iter.repeat_n 3 x
    let a = ref mut it |> Iterator.next
    let b = ref mut it |> Iterator.next
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q
    | _ -> 0
f (ref 5)
";
    let slice_typed = "\
let xs: [i64] = [1, 2, 3]
let mut it = Iter.slice (ref xs)
let a = ref mut it |> Iterator.next
let b = ref mut it |> Iterator.next
match (a, b) with
| (Maybe.Some p, Maybe.Some q) -> deref p + deref q
| _ -> 0
";
    let lines_bytes = "\
let hay = \"a\\nbb\\nccc\"B
let mut it = Iter.lines_bytes (ref hay)
let a = ref mut it |> Iterator.next
let b = ref mut it |> Iterator.next
match (a, b) with
| (Maybe.Some x, Maybe.Some y) -> x.length + y.length
| _ -> 0
";
    let param_piped = "\
def two :: ref mut Iter.SliceIter<i64> -> i64 = \\it ->
    let a = it |> Iterator.next
    let b = it |> Iterator.next
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs: [i64] = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two (ref mut it)
";
    for (name, source, expected) in [
        ("ga49_repeat_n", repeat_n, "10"),
        ("ga49_slice_typed", slice_typed, "3"),
        ("ga49_lines_bytes", lines_bytes, "3"),
        ("ga49_param_piped", param_piped, "3"),
    ] {
        tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|e| panic!("{name}:\n{source}\n{}: {}", e.code, e.message));
        assert_eq!(run_borrowed_record_source(name, source), expected, "{name}");
    }

    // Negative: lending iterator via pipe must still fail with E1014 (typed `[i64]` until GA50).
    ga27_rejects(
        "let items: [i64] = [1, 2, 3]\n\
         let mut o = Own { items: items, index: 0 }\n\
         let a = ref mut o |> Iterator.next\n\
         let b = ref mut o |> Iterator.next\n\
         match (a, b) with\n\
         | (Maybe.Some p, Maybe.Some q) -> deref p + deref q\n\
         | _ -> 0",
        "E1014",
    );

    // Negative: piped item escaping the borrowed slice's block must still fail with E1013.
    ga27_rejects(
        "def f :: unit -> i64 = \\() ->
    let r = { let xs: [i64] = [1, 2, 3]; let mut it = Iter.slice (ref xs); ref mut it |> Iterator.next }
    match r with
    | Maybe.Some v -> deref v
    | Maybe.None -> 0
f ()",
        "E1013",
    );
}

fn run_borrowed_record_modules(name: &str, files: &[(&str, &str)]) -> String {
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri_{name}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    for (path, content) in files {
        std::fs::write(dir.join(path), content).unwrap();
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "{name}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// GA52: `unique_generic_method` resolves any unique non-overlapping declared instance whose head
/// rigidly subsumes a generic receiver type (including constrained `Iterator` instances and
/// non-`Iterator` generic class methods), while rejecting bare type-variable receivers and
/// preserving lending-iterator rejections with `E1014`.
#[test]
fn ga52_unique_generic_method_instances_keep_source_borrow() {
    let slice_two = "\
def two :: ref ['t] -> i64 = \\xs ->
    let mut it = Iter.slice xs
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    match (a, b) with
    | (Maybe.Some _, Maybe.Some _) -> 2
    | _ -> 0
let xs = [1, 2, 3]
two (ref xs)
";
    let slice_for = "\
def last_kept :: ref ['t] -> ref 't -> i64 = \\xs fallback ->
    let mut kept = fallback
    let mut count = 0
    for v in Iter.slice xs do
        kept = v
        count += 1
    let _ = deref kept
    count
let fallback = 0
let xs = [1, 2, 3]
last_kept (ref xs) (ref fallback)
";
    for (name, source, expected) in [
        ("ga52_slice_two", slice_two, "2"),
        ("ga52_slice_for", slice_for, "3"),
    ] {
        tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|e| panic!("{name}:\n{source}\n{}: {}", e.code, e.message));
        assert_eq!(run_borrowed_record_source(name, source), expected, "{name}");
    }

    let classes_tt = "\
class Eq1<'t> {
    def same :: ref 't -> ref 't -> bool
}
class Peek<'s> {
    def peek :: ref mut 's -> ref i64
}
";
    let constrained_iter = "\
instance Classes.Eq1<i64> {
    fn same a b = deref a == deref b
}
record BoxIter<'t> { r } { value: ref { r } 't, done: bool }
instance Classes.Eq1<'t> => Iterator<BoxIter<'t>, ref 't> {
    fn next self =
        if self.done then Maybe.None
        else
            self.done = true
            Maybe.Some self.value
}
def two_box :: Classes.Eq1<'t> => ref 't -> i64 = \\x ->
    let mut it = BoxIter { value: x, done: false }
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> if Classes.Eq1.same p q then 1 else 0
    | (Maybe.Some p, Maybe.None) -> if Classes.Eq1.same p x then 2 else 0
    | _ -> 0
let v = 42i64
two_box (ref v)
";
    let constrained_files = [("Classes.tt", classes_tt), ("Main.tz", constrained_iter)];
    tsuzuri::analyze_modules_with_edition(&constrained_files, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|e| panic!("ga52_constrained_iter: {}: {}", e.code, e.message));
    assert_eq!(
        run_borrowed_record_modules("ga52_constrained_iter", &constrained_files),
        "2"
    );

    let non_iter_class = "\
record Wrap<'t> { r } { item: ref { r } 't, n: ref { r } i64 }
instance Classes.Peek<Wrap<'t>> {
    fn peek self = self.n
}
def two_peek :: ref 't -> ref i64 -> i64 = \\item n ->
    let mut w = Wrap { item: item, n: n }
    let a = Classes.Peek.peek (ref mut w)
    let b = Classes.Peek.peek (ref mut w)
    deref a + deref b
let item = true
let n = 5i64
two_peek (ref item) (ref n)
";
    let non_iter_files = [("Classes.tt", classes_tt), ("Main.tz", non_iter_class)];
    tsuzuri::analyze_modules_with_edition(&non_iter_files, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|e| panic!("ga52_non_iter_class: {}: {}", e.code, e.message));
    assert_eq!(
        run_borrowed_record_modules("ga52_non_iter_class", &non_iter_files),
        "10"
    );

    // Negative: generic lending iterator (`Own<'t>`) must still fail with E1014.
    let lending_generic = "\
record Own<'t> { value: 't }
instance Iterator<Own<'t>, ref 't> {
    fn next self = Maybe.Some (ref self.value)
}
def bad :: own Own<'t> -> i64 = \\it ->
    let mut o = it
    let a = Iterator.next (ref mut o)
    let b = Iterator.next (ref mut o)
    match (a, b) with
    | (Maybe.Some _, Maybe.Some _) -> 2
    | _ -> 0
bad (Own { value: 7 })
";
    let error = tsuzuri::analyze_with_edition(lending_generic, tsuzuri::syntax::Edition::LATEST)
        .expect_err(lending_generic);
    assert_eq!(
        error.code, "E1014",
        "{lending_generic}\n{}: {}",
        error.code, error.message
    );

    // Negative: bare type-variable receiver must still fail with E1014.
    let bare_var = "\
def bad :: Iterator<'it, ref 'a> => own 'it -> i64 = \\it ->
    let mut cur = it
    let a = Iterator.next (ref mut cur)
    let b = Iterator.next (ref mut cur)
    match (a, b) with
    | (Maybe.Some _, Maybe.Some _) -> 2
    | _ -> 0
let xs = [1, 2, 3]
bad (Iter.slice (ref xs))
";
    let error = tsuzuri::analyze_with_edition(bare_var, tsuzuri::syntax::Edition::LATEST)
        .expect_err(bare_var);
    assert_eq!(
        error.code, "E1014",
        "{bare_var}\n{}: {}",
        error.code, error.message
    );
}

#[test]
fn ga69_rejects_temporary_borrows_stored_through_region_contracts() {
    let temp_msg = "cannot store a borrow of a temporary value";
    let outlive_msg = "assignment lets a reference outlive its owner";
    // `(source, code, kind, fragment, also_e2026)`. Cases using edition 2027+ field/element
    // assignment (`c.slot = t`, `v[0] = x`) run in E2027 and E2028; `deref` forms run in E2026 too.
    let cases = [
        // 1a implicit (exact field-assign syntax) and E2026 `deref` equivalent
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \\t c -> { c.slot = t; }
let base = mk 100
let mut cell = Direct { slot: ref base }
set_direct (mk 1) (ref mut cell)
cell.slot.id
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \\t c -> { deref c = Direct { slot: t }; }
let base = mk 100
let mut cell = Direct { slot: ref base }
set_direct (mk 1) (ref mut cell)
cell.slot.id
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1a explicit
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \\t c -> { c.slot = t; }
let base = mk 100
let mut cell = Direct { slot: ref base }
set_direct (ref (mk 1)) (ref mut cell)
cell.slot.id
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \\t c -> { deref c = Direct { slot: t }; }
let base = mk 100
let mut cell = Direct { slot: ref base }
set_direct (ref (mk 1)) (ref mut cell)
cell.slot.id
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_maybe
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Cell {s} { slot: Maybe<ref {s} [i64]> }
def set_maybe {r s} :: ref {s} [i64] -> ref mut {r} Cell {s} -> unit = \\t c -> { c.slot = Maybe.Some t; }
let mut cell = Cell { slot: Maybe.None }
set_maybe (ref (mkarr 1)) (ref mut cell)
match cell.slot with | Some t -> t[0] | None -> -1
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Cell {s} { slot: Maybe<ref {s} [i64]> }
def set_maybe {r s} :: ref {s} [i64] -> ref mut {r} Cell {s} -> unit = \\t c -> { deref c = Cell { slot: Maybe.Some t }; }
let mut cell = Cell { slot: Maybe.None }
set_maybe (ref (mkarr 1)) (ref mut cell)
match cell.slot with | Some t -> t[0] | None -> -1
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_whole
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_whole {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \\t c -> { deref c = Direct { slot: t }; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
set_whole (mkarr 1) (ref mut cell)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_elem
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
def set_elem {r s} :: ref {s} [i64] -> ref mut {r} [ref {s} [i64]] {s} -> unit = \\x v -> { v[0] = x; }
let base = mkarr 100
let mut out = new [ref base]
set_elem (mkarr 1) (ref mut out)
out[0][0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        // 1b: go_first
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_first {r s} :: ref mut {r} Direct {s} -> ref {s} [i64] -> unit = \\c t -> { c.slot = t; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
set_first (ref mut cell) (mkarr 1)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_first {r s} :: ref mut {r} Direct {s} -> ref {s} [i64] -> unit = \\c t -> { deref c = Direct { slot: t }; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
set_first (ref mut cell) (mkarr 1)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_len
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_len {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> i64 = \\t c -> { c.slot = t; t.length }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
let count = set_len (mkarr 1) (ref mut cell)
cell.slot[0] + count - 3
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_len {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> i64 = \\t c -> { deref c = Direct { slot: t }; t.length }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
let count = set_len (mkarr 1) (ref mut cell)
cell.slot[0] + count - 3
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_branch
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_first {r s} :: ref mut {r} Direct {s} -> ref {s} [i64] -> unit = \\c t -> { c.slot = t; }
let n = 1
let base = mkarr 100
let mut cell = Direct { slot: ref base }
set_first (ref mut cell) (if n > 0 then mkarr n else mkarr 50)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        // 1b: go_concat
        (
            "\
record View {s} { text: ref {s} string }
def replace {r s} :: ref mut {r} View {s} -> ref {s} string -> unit = \\target text -> { deref target = View { text: text }; }
let a = \"base\"
let mut view = View { text: ref a }
replace (ref mut view) (\"temporary-value-\" + str 7)
view.text.length
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1b: go_editor
        (
            "\
record View {s} { text: ref {s} string }
record Editor {r s} { view: ref mut {r} View {s}, edits: i64 }
def retarget {r s} :: Editor {r s} -> ref {s} string -> unit = \\editor text -> { deref editor.view = View { text: text }; }
let a = \"base\"
let mut view = View { text: ref a }
retarget (Editor { view: ref mut view, edits: 0 }) (\"temporary-value-\" + str 7)
view.text.length
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1c
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_direct {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \\t c -> { c.slot = t; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
set_direct (mkarr 1) (ref mut cell)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        // 1d: ref {s} View {s}
        (
            "\
record Box { items: [i64] }
record View {s} { item: ref {s} Box }
record Holder {s} { view: ref {s} View {s} }
def mk_box :: i64 -> Box = \\n -> Box { items: new [n, n + 1, n + 2] }
def mk_view {s} :: ref {s} Box -> View {s} = \\item -> View { item: item }
def keep_view {r s} :: ref {s} View {s} -> ref mut {r} Holder {s} -> unit = \\src dst -> { dst.view = src; }
let base = mk_box 100
let first = mk_view (ref base)
let mut holder = Holder { view: ref first }
let one = mk_box 1
keep_view (mk_view (ref one)) (ref mut holder)
holder.view.item.items[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
record Box { items: [i64] }
record View {s} { item: ref {s} Box }
record Holder {s} { view: ref {s} View {s} }
def mk_box :: i64 -> Box = \\n -> Box { items: new [n, n + 1, n + 2] }
def mk_view {s} :: ref {s} Box -> View {s} = \\item -> View { item: item }
def keep_view {r s} :: ref {s} View {s} -> ref mut {r} Holder {s} -> unit = \\src dst -> { deref dst = Holder { view: src }; }
let base = mk_box 100
let first = mk_view (ref base)
let mut holder = Holder { view: ref first }
let one = mk_box 1
keep_view (mk_view (ref one)) (ref mut holder)
holder.view.item.items[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 1d: ref View {s}
        (
            "\
record Box { items: [i64] }
record View {s} { item: ref {s} Box }
record Holder {s} { view: ref {s} View {s} }
def mk_box :: i64 -> Box = \\n -> Box { items: new [n, n + 1, n + 2] }
def mk_view {s} :: ref {s} Box -> View {s} = \\item -> View { item: item }
def keep_view {r s} :: ref View {s} -> ref mut {r} Holder {s} -> unit = \\src dst -> { dst.view = src; }
let base = mk_box 100
let first = mk_view (ref base)
let mut holder = Holder { view: ref first }
let one = mk_box 1
keep_view (mk_view (ref one)) (ref mut holder)
holder.view.item.items[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
record Box { items: [i64] }
record View {s} { item: ref {s} Box }
record Holder {s} { view: ref {s} View {s} }
def mk_box :: i64 -> Box = \\n -> Box { items: new [n, n + 1, n + 2] }
def mk_view {s} :: ref {s} Box -> View {s} = \\item -> View { item: item }
def keep_view {r s} :: ref View {s} -> ref mut {r} Holder {s} -> unit = \\src dst -> { deref dst = Holder { view: src }; }
let base = mk_box 100
let first = mk_view (ref base)
let mut holder = Holder { view: ref first }
let one = mk_box 1
keep_view (mk_view (ref one)) (ref mut holder)
holder.view.item.items[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // keep_part
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
record Pair {s} { left: ref {s} [i64], extra: [i64] }
def keep_part {r s} :: ref {s} Pair {s} -> ref mut {r} Direct {s} -> unit = \\p c -> { c.slot = ref p.extra; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
keep_part (Pair { left: ref base, extra: mkarr 1 }) (ref mut cell)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            false,
        ),
        (
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
record Pair {s} { left: ref {s} [i64], extra: [i64] }
def keep_part {r s} :: ref {s} Pair {s} -> ref mut {r} Direct {s} -> unit = \\p c -> { deref c = Direct { slot: ref p.extra }; }
let base = mkarr 100
let mut cell = Direct { slot: ref base }
keep_part (ref (Pair { left: ref base, extra: mkarr 1 })) (ref mut cell)
cell.slot[0]
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // 2a implicit
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \\item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { dst.item = src.item; }
let base = mk 100
let mut view = View { item: ref base }
{ let one = mk 1; copy_item (mk_view (ref one)) (ref mut view); }
view.item.id
",
            "E1013",
            "assignment_extends_borrow",
            outlive_msg,
            false,
        ),
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \\item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { deref dst = View { item: src.item }; }
let base = mk 100
let mut view = View { item: ref base }
{ let one = mk 1; copy_item (mk_view (ref one)) (ref mut view); }
view.item.id
",
            "E1013",
            "assignment_extends_borrow",
            outlive_msg,
            true,
        ),
        // 2a explicit
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \\item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { dst.item = src.item; }
let base = mk 100
let mut view = View { item: ref base }
{ let one = mk 1; copy_item (ref (mk_view (ref one))) (ref mut view); }
view.item.id
",
            "E1013",
            "assignment_extends_borrow",
            outlive_msg,
            false,
        ),
        (
            "\
record T { id: i64 }
def mk :: i64 -> T = \\id -> T { id: id }
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \\item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { deref dst = View { item: src.item }; }
let base = mk 100
let mut view = View { item: ref base }
{ let one = mk 1; copy_item (ref (mk_view (ref one))) (ref mut view); }
view.item.id
",
            "E1013",
            "assignment_extends_borrow",
            outlive_msg,
            true,
        ),
        // 2b
        (
            "\
record View {s} { text: ref {s} string }
def mk_view {s} :: ref {s} string -> View {s} = \\text -> View { text: text }
def copy_text {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { dst.text = src.text; }
let a = \"base\"
let mut view = View { text: ref a }
{ let b = \"second-\" + str 7; copy_text (mk_view (ref b)) (ref mut view); }
view.text.length
",
            "E1013",
            "assignment_extends_borrow",
            outlive_msg,
            false,
        ),
        // constant (const string expands to a temporary)
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def set_text { w r } :: ref mut { w } Label { r } -> ref { r } string -> unit = \\label text -> deref label = Label { text: text, width: text.length }
const TITLE: string = \"none\"
def clear { w r } :: ref mut { w } Label { r } -> unit = \\label -> set_text label TITLE
let title = \"hello\"
let mut label = Label { text: ref title, width: 0 }
clear (ref mut label)
label.text.length
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // string literal
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def set_text { w r } :: ref mut { w } Label { r } -> ref { r } string -> unit = \\label text -> deref label = Label { text: text, width: text.length }
def clear { w r } :: ref mut { w } Label { r } -> unit = \\label -> set_text label \"none\"
let title = \"hello\"
let mut label = Label { text: ref title, width: 0 }
clear (ref mut label)
label.text.length
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // field of temporary
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
record Item { name: string }
def set_text { w r } :: ref mut { w } Label { r } -> ref { r } string -> unit = \\label text -> deref label = Label { text: text, width: text.length }
let blank = \"-\"
let mut label = Label { text: ref blank, width: 1 }
set_text (ref mut label) (ref (Item { name: String.repeat 40 (ref \"b\") }).name)
label.text.length
",
            "E1013",
            "store_local_borrow_through_reference",
            temp_msg,
            true,
        ),
        // nested (path 2: temporary holds borrow of another temporary)
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def copy { w q r } :: ref mut { w } Label { r } -> ref { q } Label { r } -> unit = \\label source -> deref label = Label { text: source.text, width: source.width }
let blank = \"-\"
let mut label = Label { text: ref blank, width: 1 }
copy (ref mut label) (Label { text: ref (String.repeat 40 (ref \"b\")), width: 40 })
label.text.length
",
            "E1013",
            "assignment_extends_borrow",
            "assignment lets a reference to a temporary value outlive this statement",
            false,
        ),
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def copy { w q r } :: ref mut { w } Label { r } -> ref { q } Label { r } -> unit = \\label source -> deref label = Label { text: source.text, width: source.width }
let blank = \"-\"
let mut label = Label { text: ref blank, width: 1 }
copy (ref mut label) (ref (Label { text: ref (String.repeat 40 (ref \"b\")), width: 40 }))
label.text.length
",
            "E1013",
            "assignment_extends_borrow",
            "assignment lets a reference to a temporary value outlive this statement",
            true,
        ),
        // moved (path 2: borrow source moved after call)
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def copy { w q r } :: ref mut { w } Label { r } -> ref { q } Label { r } -> unit = \\label source -> deref label = Label { text: source.text, width: source.width }
let blank = \"-\"
let mut label = Label { text: ref blank, width: 1 }
let text = String.repeat 40 (ref \"b\")
copy (ref mut label) (Label { text: ref text, width: 40 })
let kept = text + \"!\"
label.text.length + kept.length
",
            "E1014",
            "borrow_conflict",
            "access conflicts with a live borrow",
            false,
        ),
        (
            "\
record Label { r } { text: ref { r } string, width: i64 }
def copy { w q r } :: ref mut { w } Label { r } -> ref { q } Label { r } -> unit = \\label source -> deref label = Label { text: source.text, width: source.width }
let blank = \"-\"
let mut label = Label { text: ref blank, width: 1 }
let text = String.repeat 40 (ref \"b\")
copy (ref mut label) (ref (Label { text: ref text, width: 40 }))
let kept = text + \"!\"
label.text.length + kept.length
",
            "E1014",
            "borrow_conflict",
            "access conflicts with a live borrow",
            true,
        ),
    ];
    for (source, code, kind, fragment, also_e2026) in cases {
        if also_e2026 {
            rejects_with(source, code, fragment);
        }
        let error = rejects_2027(source, code, kind);
        assert!(
            error.message.contains(fragment),
            "{source}\n{}",
            error.message
        );
        let error_2028 = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2028)
            .expect_err(source)
            .into_data();
        assert_eq!(error_2028.code, code, "{source}\n{}", error_2028.message);
        assert_eq!(
            error_2028.kind,
            Some(kind),
            "{source}\n{}",
            error_2028.message
        );
        assert!(
            error_2028.message.contains(fragment),
            "{source}\n{}",
            error_2028.message
        );
    }
}

#[test]
fn ga69_accepts_non_temporary_region_contract_controls() {
    let run_opt = |name: &str, opt: &str, source: &str| -> String {
        let dir = std::env::temp_dir().join(format!(
            "tsuzuri_{name}_{opt}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Tsuzuri.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("Main.tz"), source).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", opt])
            .arg(&dir)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            output.status.success(),
            "{name} {opt}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let controls = [
        (
            "let_bound",
            "\
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts (\"drop \" + str value.id)
}
def mk :: i64 -> T = \\id -> {
    do! IO.puts (\"new \" + str id);
    T { id: id }
}
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \\t c -> { c.slot = t; }
def main :: unit -> i32 = \\() ->
    let base = mk 100
    let one = mk 1
    let mut cell = Direct { slot: ref base }
    set_direct one (ref mut cell)
    do! IO.puts (\"use \" + str cell.slot.id)
    0
",
            "new 100\nnew 1\nuse 1\ndrop 1\ndrop 100",
        ),
        (
            "const_array",
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_direct {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \\t c -> { c.slot = t; }
const XS: [i64] = [7, 8, 9]
def main :: unit -> i32 = \\() ->
    let base = mkarr 100
    let mut cell = Direct { slot: ref base }
    set_direct XS (ref mut cell)
    do! IO.puts (str (cell.slot[0] + cell.slot[1] + cell.slot[2]))
    0
",
            "24",
        ),
        (
            "record_value_param",
            "\
def mkarr :: i64 -> [i64] = \\n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
record Pair {s} { left: ref {s} [i64] }
def set_pair {r s} :: Pair {s} -> ref mut {r} Direct {s} -> unit = \\p c -> { c.slot = p.left; }
def main :: unit -> i32 = \\() ->
    let base = mkarr 100
    let xs = mkarr 1
    let mut cell = Direct { slot: ref base }
    set_pair (Pair { left: ref xs }) (ref mut cell)
    do! IO.puts (str cell.slot[0])
    0
",
            "1",
        ),
        (
            "path2_longer_owner",
            "\
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts (\"drop \" + str value.id)
}
def mk :: i64 -> T = \\id -> {
    do! IO.puts (\"new \" + str id);
    T { id: id }
}
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \\item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \\src dst -> { dst.item = src.item; }
def main :: unit -> i32 = \\() ->
    let base = mk 100
    let one = mk 1
    let mut view = View { item: ref base }
    copy_item (mk_view (ref one)) (ref mut view)
    do! IO.puts (\"use \" + str view.item.id)
    0
",
            "new 100\nnew 1\nuse 1\ndrop 1\ndrop 100",
        ),
    ];
    for (name, source, expected) in controls {
        for opt in ["-O0", "-O3"] {
            assert_eq!(run_opt(name, opt, source), expected, "{name} {opt}");
        }
    }
}

#[test]
fn gd48_rejects_writes_through_shared_references() {
    let rejects_at_2027 = |name: &str, source: &str, at: (usize, usize)| {
        let error = rejects_2027(source, "E1014", "mutate_through_shared_reference");
        assert!(
            error
                .help
                .as_deref()
                .is_some_and(|help| help.contains("let mut")),
            "{name}: {error:?}"
        );
        let before = &source[..error.span.start];
        let position = (
            before.matches('\n').count() + 1,
            before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1,
        );
        assert_eq!(position, at, "{name}\n{source}\n{}", error.message);
    };

    // A: next_row, Cursor, stale, TABLE, mixed.
    let next_row = "\
def next_row :: ref mut i64 -> ref [[i64]] -> ref [i64] = \\pos rows ->
    let row = ref rows[deref pos]
    deref pos = deref pos + 1
    row

def main :: unit -> i32 = \\() ->
    let rows = [[1i64, 2], [3, 4]]
    let mut pos = 0i64
    let row = next_row (ref mut pos) (ref rows)
    row[0] = 9
    do! IO.puts $\"{rows[0][0]} {pos}\"
    0
";
    rejects_at_2027("next_row", next_row, (10, 5));

    let cursor = "\
record Cursor {r} { text: ref {r} [i64], pos: i64 }

def blank :: ref mut Cursor -> unit = \\c ->
    c.text[c.pos] = 0
    c.pos += 1

def main :: unit -> i32 = \\() ->
    let text = [104i64, 105]
    let mut c = Cursor { text: ref text, pos: 0 }
    blank (ref mut c)
    do! IO.puts $\"{text[0]} {c.pos}\"
    0
";
    rejects_at_2027("cursor", cursor, (4, 5));

    let stale = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

export def stale :: i64 -> i64 = \\start ->
    let rows = [numbers start, numbers 50]
    let mut count = 0i64
    let (total, view) = (ref mut count, ref rows)
    let first = ref rows[0][0..]
    view[0] = numbers 700
    let other = numbers 900
    deref total = first[0]
    count + 0 * other[0]
";
    rejects_at_2027("stale", stale, (8, 5));

    let table = "\
const TABLE: [i64] = [1, 2, 3]

def main :: unit -> i32 = \\() ->
    let mut count = 0i64
    let (total, view) = (ref mut count, ref TABLE)
    view[0] = 9
    deref total = TABLE[0]
    do! IO.puts $\"{TABLE[0]} {count}\"
    0
";
    rejects_at_2027("table", table, (6, 5));

    rejects_2027(
        "def mixed :: own (ref [i64] * ref mut i64) -> unit = \\(r, n) -> { r[0] = 1 }\n0",
        "E1014",
        "mutate_through_shared_reference",
    );

    // A: 7 individual functions (`pair`, `close`, `each`, `choose`, `payload`, `element`, `slice`).
    let prelude = "\
record Slot { value: Maybe<i64>, tags: [i64] }
union Loan {r} = Write of ref mut {r} i64 | Read of ref {r} [i64]
def first :: ref mut i64 -> ref 'a -> ref 'a = \\_count v -> v
def bump :: ref mut i64 -> unit = \\n -> deref n = 9
";
    for (name, body) in [
        (
            "pair",
            "def pair :: ref mut i64 -> ref [i64] -> unit = \\count view ->\n    let (_c, v) = (count, view)\n    v[0] = 9\n",
        ),
        (
            "close",
            "def close :: own Loan -> unit = \\loan ->\n    match loan with\n    | Write _count -> ()\n    | Read v -> v[0] = 9\n",
        ),
        (
            "each",
            "def each :: ref mut [ref [i64]] -> unit = \\views ->\n    views[0][0] = 9\n",
        ),
        (
            "choose",
            "def choose :: ref mut i64 -> ref [i64] -> ref [i64] -> unit = \\n a b ->\n    let v = if deref n > 0 then first n a else b\n    v[0] += 8\n",
        ),
        (
            "payload",
            "def payload :: ref mut i64 -> ref Slot -> unit = \\n slot ->\n    let s = first n slot\n    match ref mut s.value with\n    | Some x -> deref x = 9\n    | None -> ()\n",
        ),
        (
            "element",
            "def element :: ref mut i64 -> ref Slot -> unit = \\n slot ->\n    let s = first n slot\n    bump s.tags[0]\n",
        ),
        (
            "slice",
            "def slice :: ref mut i64 -> ref Slot -> unit = \\n slot ->\n    let s = first n slot\n    Array.write 1 9 s.tags\n",
        ),
    ] {
        let src = format!("{prelude}{body}");
        let err = rejects_2027(&src, "E1014", "mutate_through_shared_reference");
        assert!(
            err.help
                .as_deref()
                .is_some_and(|help| help.contains("let mut")),
            "{name}: {err:?}"
        );
    }

    // B: `IndexMut` writes through a shared reference held in a `let mut` variable or collection.
    let grid = "\
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}

def main :: unit -> i32 = \\() ->
    let grid = Grid { cells: [1i64, 2] }
    let mut view = ref grid
    view[0] = 9
    do! IO.puts $\"{grid.cells[0]}\"
    0
";
    rejects_at_2027("grid", grid, (9, 5));
    rejects_2027(
        &grid.replace("    view[0] = 9", "    0@[view] = 9"),
        "E1014",
        "mutate_through_shared_reference",
    );
    rejects_2027(
        &grid.replace(
            "    view[0] = 9",
            "    let mut z = 0i64\n    (view[0], z) = (9, 1)",
        ),
        "E1014",
        "mutate_through_shared_reference",
    );
    rejects_2027(
        &grid.replace(
            "    let mut view = ref grid\n    view[0] = 9",
            "    let mut views = [ref grid]\n    views[0][0] = 9",
        ),
        "E1014",
        "mutate_through_shared_reference",
    );
    let tensor_src = "\
def main :: unit -> i32 = \\() ->
    let table: Tensor<i64> = Tensor.zeros [2, 2]
    let mut view = ref table
    view[0, 0] = 9
    0
";
    rejects_2027(tensor_src, "E1014", "mutate_through_shared_reference");

    // Accepted programs: emit in 2027 and run across -O0, -O3, and --backend fast.
    let ok_editor = "\
record Editor {r s} { cells: ref mut {r} [i64], names: ref {s} [i64], pos: i64 }
def row_at :: ref i64 -> ref mut [i64] -> ref mut [i64] = \\_key cells -> cells
def put :: ref mut Editor -> i64 -> unit = \\editor value ->
    editor.cells[editor.pos] = value + editor.names[0]
    editor.pos += 1
def main :: unit -> i32 = \\() ->
    let names = [1i64, 2]
    let key = 0i64
    let mut cells = [10i64, 20, 30]
    let row = row_at (ref key) (ref mut cells)
    row[2] = 5
    let (view, target) = (ref names, ref mut cells)
    target[2] += view[1]
    let mut editor = Editor { cells: ref mut cells, names: ref names, pos: 0 }
    put (ref mut editor) 6
    editor.cells[1] = 8
    do! IO.puts $\"{cells[0]} {cells[1]} {cells[2]}\"
    0
";
    let ok_grid = grid
        .replace("let grid =", "let mut grid =")
        .replace("ref grid", "ref mut grid");
    emits_2027(ok_editor);
    emits_2027(&ok_grid);

    let run_3_modes = |name: &str, source: &str, expected: &str| {
        let dir = std::env::temp_dir().join(format!(
            "tsuzuri_gd48_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Tsuzuri.toml"),
            "[package]\nname = \"gd48\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("Main.tz"), source).unwrap();
        for args in [
            &["run", "-O0"][..],
            &["run", "-O3"][..],
            &["run", "-O0", "--backend", "fast"][..],
        ] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(args)
                .arg(&dir)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{name} {args:?}\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                expected,
                "{name} {args:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    };
    run_3_modes("ok_editor", ok_editor, "7 8 7");
    run_3_modes("ok_grid", &ok_grid, "9");
}

#[test]
fn gb14_move_shared_reference_holder_while_reborrowed() {
    let twice = "\
def twice :: ref string -> i64 = \\text ->
    let mut parts: Vec<ref string> = Vec.of_array [text]
    parts = Vec.add text parts
    Vec.len (ref parts)

def main :: unit -> i32 = \\() ->
    let title = \"ab\"
    do! IO.puts (twice (ref title))
    0
";
    let four_shapes = "\
record Cursor { r } { text: ref { r } string, word: string }

def width :: ref string -> own (ref string * string) -> i64 = \\text pair ->
    match ref pair with
    | (a, b) -> text.length + a.length + b.length

def step :: ref string -> own Cursor -> i64 = \\text cursor ->
    text.length + cursor.word.length

def tuple :: ref string -> i64 = \\text ->
    let pair = (text, \"x\")
    width text pair

def cursor :: ref string -> i64 = \\text ->
    let state = Cursor { text: text, word: \"xyz\" }
    step text state

def repeated :: ref string -> i64 = \\text ->
    let words: Vec<ref string> = Vec.of_array [text]
    let twice: Vec<ref string> = Vec.add words[0] words
    Vec.len (ref twice)

def shared_view :: ref string -> i64 = \\text ->
    let first: Vec<ref string> = Vec.of_array [text]
    let second: Vec<ref string> = Vec.of_array [text]
    let view = ref first
    let moved = second
    Vec.len view + Vec.len (ref moved)

def main :: unit -> i32 = \\() ->
    let title = \"ab\"
    do! IO.puts $\"{tuple (ref title)} {cursor (ref title)} {repeated (ref title)} {shared_view (ref title)}\"
    0
";
    let mixed_tuple_assign = "\
def count :: ref string -> ref string -> i64 = \\first second ->
    let mut early = 0i64
    let mut late = 0i64
    let head = ref second
    let mut text = first
    let mut slot = ref mut early
    deref slot = text.length
    (text, slot) = (second, ref mut late)
    deref slot = text.length
    early * 100 + late * 10 + head.length

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{count \"abc\" \"defgh\"}\"
    0
";
    for (name, source, expected) in [
        ("twice", twice, "2"),
        ("four_shapes", four_shapes, "5 5 2 2"),
        ("mixed_tuple_assign", mixed_tuple_assign, "355"),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "tsuzuri_gb14_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Tsuzuri.toml"),
            "[package]\nname = \"gb14\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("Main.tz"), source).unwrap();
        for opt in ["-O0", "-O3"] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", opt])
                .arg(&dir)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{name} {opt}\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                expected,
                "{name} {opt}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Tuple parameter whose external loan lacks `Loan::mutable` must still reject moving a
    // reborrowed exclusive reference field.
    let slot_err = tsuzuri::analyze_with_edition(
        "\
record Slot { r } { value: ref mut { r } i64 }

def set :: own Slot -> unit = \\slot -> deref slot.value = 5

def take :: own (Slot * string) -> i64 = \\pair ->
    let (slot, name) = pair
    let held = ref (deref slot.value)
    set slot
    deref held + name.length

def main :: unit -> i32 = \\() ->
    let mut n = 1
    do! IO.puts (take (Slot { value: ref mut n }, \"x\"))
    0
",
        tsuzuri::syntax::Edition::E2028,
    )
    .expect_err("must reject moving reborrowed Slot from tuple parameter")
    .into_data();
    assert_eq!(slot_err.code, "E1014");
    assert_eq!(slot_err.kind, Some("move_reborrowed_exclusive_reference"));
    assert_eq!(
        slot_err.message,
        "cannot move an exclusive reference while it is reborrowed"
    );

    // Direct exclusive reference parameter reborrowed and moved stays rejected.
    let direct_err = tsuzuri::analyze_with_edition(
        "\
def take :: own (ref mut i64) -> i64 = \\r ->
    let held = ref (deref r)
    let other = r
    deref other = 3
    deref held

def main :: unit -> i32 = \\() ->
    let mut n = 1
    do! IO.puts (take (ref mut n))
    0
",
        tsuzuri::syntax::Edition::E2028,
    )
    .expect_err("must reject moving reborrowed exclusive reference")
    .into_data();
    assert_eq!(direct_err.code, "E1014");
    assert_eq!(direct_err.kind, Some("move_reborrowed_exclusive_reference"));
}
