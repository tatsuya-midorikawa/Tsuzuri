use tsuzuri::check::Type;
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) -> tsuzuri::check::CheckedModule {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    module
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn specializes_shared_non_generic_callee_once() {
    let source = "def helper :: i64 -> i64\nfn helper x = x + 1\n\
                  def apply :: 'a -> i64 -> i64\nfn apply _value n = helper n\n\
                  def run :: i64 -> i64\nfn run n = apply true n + apply 2 n + helper n";
    let module = accepts(source);
    let helpers: Vec<_> = module
        .functions
        .iter()
        .filter(|function| function.name == "helper")
        .collect();
    assert_eq!(helpers.len(), 1);
    assert!(!matches!(
        helpers[0].body.kind,
        tsuzuri::check::TypedExprKind::Error
    ));
    assert_eq!(
        module
            .functions
            .iter()
            .filter(|function| function.name.contains("apply.$mono."))
            .count(),
        2
    );
    for wasm in [false, true] {
        let first = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            first,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn parses_typeclass_contexts_and_default_methods() {
    let source = "class (Eq<'a>, Ord<'a>) => Total<'a> { def same :: ref 'a -> ref 'a -> bool; fn same left right = Eq.eq left right }\nrecord Box<'a> { value: 'a }\ninstance Eq<'a> => Eq<Box<'a>> { fn eq left right = left.value == right.value; let ne = \\left right -> !(Eq.eq left right) }";
    let program = tsuzuri::parser::parse(source).unwrap();
    assert_eq!(program.classes[0].superclasses.len(), 2);
    assert_eq!(program.classes[0].methods.len(), 1);
    assert_eq!(program.classes[0].defaults.len(), 1);
    assert_eq!(program.classes[0].defaults[0].name.text, "same");
    assert_eq!(program.instances[0].constraints.len(), 1);
    assert_eq!(program.instances[0].methods.len(), 2);
}

#[test]
fn borrowed_comparison_method_signatures() {
    for (method, ty) in [
        ("Eq.eq", "i64"),
        ("Eq.ne", "string"),
        ("Ord.lt", "f64"),
        ("Ord.ge", "string"),
    ] {
        accepts(&format!(
            "def compare :: &{ty} -> &{ty} -> bool\nfn compare left right = {{ let method: &{ty} -> &{ty} -> bool = {method}; method left right }}"
        ));
    }
    accepts(
        "def compare :: Eq<'a> => &'a -> &'a -> bool\nfn compare left right = Eq.eq left right\nlet left = 42\nlet right = 42\ncompare (ref left) (ref right)",
    );
    accepts(
        "record Named { text: string }\ninstance Eq<Named> { fn eq left right = left.text == right.text; fn ne left right = !(Eq.eq left right) }\nlet left = Named { text: \"text\" }\nlet right = Named { text: \"text\" }\nEq.eq (ref left) (ref right)",
    );
    rejects("let method: string -> string -> bool = Eq.eq\n()", "E1003");
    rejects("let method: i64 -> i64 -> bool = Ord.lt\n()", "E1003");
    accepts("let method: i64 -> i64 -> i64 = Add.add\nmethod 20 22");
}

#[test]
fn superclasses_are_resolved_and_required() {
    accepts(
        "class Eq<'a> => Total<'a> { def same :: ref 'a -> ref 'a -> bool }\ninstance Total<i64> { fn same left right = Eq.eq left right }\nlet number = 42il\nTotal.same (ref number) (ref number)",
    );
    accepts(
        "class Later<'a> => Earlier<'a> { def first :: 'a -> i64 }\nclass Later<'a> { def last :: 'a -> i64 }\ninstance Earlier<bool> { fn first _value = 1 }\ninstance Later<bool> { fn last _value = 2 }\nEarlier.first true",
    );
    for source in [
        "class Missing<'a> => C<'a> { def value :: 'a -> i64 }",
        "class Eq<'b> => C<'a> { def value :: 'a -> i64 }",
        "class B<'a> => A<'a> { def first :: 'a -> i64 }\nclass A<'a> => B<'a> { def second :: 'a -> i64 }",
        "record Point { value: i64 }\ninstance Ord<Point> { fn lt left right = left.value < right.value; fn le left right = left.value <= right.value; fn gt left right = left.value > right.value; fn ge left right = left.value >= right.value }",
    ] {
        rejects(source, "E1027");
    }
}

#[test]
fn generic_class_dispatch_keeps_explicit_recursion() {
    for recursive in [false, true] {
        let marker = if recursive { "rec " } else { "" };
        let source = format!(
            "class G<'a> {{ def value :: 'a -> i64 }}\ndef {marker}forward :: G<'a> => 'a -> i64\nfn {marker}forward value = G.value value\ninstance G<i64> {{ fn {marker}value value = forward value }}"
        );
        let result = analyze(&source);
        if recursive {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert_eq!(result.as_ref().err().map(|error| error.code), Some("E1019"));
        }
    }
}

#[test]
fn conditional_instances_normalize_and_specialize_method_arguments() {
    let context = "record Box<'a> { value: 'a }\ninstance Eq<'a> => Eq<Box<'a>> { fn eq left right = left.value == right.value; fn ne left right = !(Eq.eq left right) }\n";
    for source in [
        "let left = Box { value: 42 }\nlet right = Box { value: 42 }\nleft == right",
        "def same :: ref Box<'a> -> ref Box<'a> -> bool\nfn same left right = Eq.eq left right\nlet left = Box { value: \"abc\" }\nlet right = Box { value: \"abc\" }\nsame (ref left) (ref right)",
        "let left = Box { value: 42 }\nlet same: ref Box<i64> -> ref Box<i64> -> bool = Eq.eq\nsame (ref left) (ref left)",
    ] {
        accepts(&format!("{context}{source}"));
    }
    rejects(
        &format!(
            "{context}instance Eq<Box<i64>> {{ fn eq _left _right = true; fn ne _left _right = false }}"
        ),
        "E1016",
    );
    rejects(
        "record Box<'a> { value: 'a }\ninstance Eq<'b> => Eq<Box<'a>> { fn eq _left _right = true; fn ne _left _right = false }",
        "E1027",
    );
    rejects(
        &format!(
            "{context}record NoEquality {{ number: i64 }}\nlet left = Box {{ value: NoEquality {{ number: 1 }} }}\nleft == left"
        ),
        "E1005",
    );
    rejects(
        "class C<'a> { def value :: 'a -> i64 }\ninstance C<'a> => C<'a> { fn value _value = 0 }\nC.value 1",
        "E1017",
    );
    // B13: std provides `Eq<'a> => Eq<Maybe<'a>>`; a user copy of it overlaps.
    accepts("let left = Some \"abc\"\nlet right = Some \"abc\"\nleft == right");
    rejects(
        "instance Eq<'a> => Eq<Maybe<'a>> { fn eq left right = match left with | None -> (match right with | None -> true | Some _ -> false) | Some value -> (match right with | Some other -> Eq.eq value other | None -> false); fn ne left right = !(Eq.eq left right) }\nlet left = Some \"abc\"\nlet right = Some \"abc\"\nleft == right",
        "E1016",
    );
}

#[test]
fn default_methods_are_checked_once_even_without_instances() {
    accepts(
        "class C<'a> { def value :: 'a -> i64; fn value _value = 42 }\ninstance C<bool> {}\nC.value true",
    );
    accepts(
        "class Eq<'a> => Total<'a> { def same :: ref 'a -> ref 'a -> bool; fn same left right = Eq.eq left right }\ninstance Total<i64> {}\nlet number = 42il\nTotal.same (ref number) (ref number)",
    );
    accepts(
        "record Box<'a> { value: 'a }\nclass Size<'a> { def size :: ref 'a -> i64; def empty :: ref 'a -> bool; fn empty value = Size.size value == 0 }\ninstance Size<'a> => Size<Box<'a>> { fn size value = Size.size (ref value.value) }\ninstance Size<string> { fn size value = value.length }\nlet value = Box { value: \"abc\" }\nSize.empty (ref value)",
    );
    for (source, code) in [
        (
            "class C<'a> { def value :: 'a -> i64; fn value _value = true }",
            "E1003",
        ),
        (
            "class C<'a> { def value :: 'a -> i64; fn missing _value = 42 }",
            "E1016",
        ),
        (
            "class C<'a> { def value :: 'a -> i64; fn value value = C.value value }",
            "E1019",
        ),
        (
            "class C<'a> { def twice :: 'a -> 'a; fn twice value = value + value }",
            "E1027",
        ),
        (
            "class C<'a> { def twice :: 'a -> 'a }\ninstance C<'a> { fn twice value = value + value }",
            "E1027",
        ),
    ] {
        rejects(source, code);
    }
    let error = analyze_modules(&[
        (
            "Traits.tt",
            "class C<'a> { def value :: 'a -> i64; fn value _value = true }",
        ),
        ("Main.tz", "42"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1003");
    assert_eq!(error.span.source, Some(0));
}

#[test]
fn structural_comparisons_propagate_element_constraints() {
    for source in [
        "[1, 2] == [1, 2]",
        "[|1, 2|] < [|1, 2, 0|]",
        "(1, \"abc\") != (1, \"abd\")",
        "def equal :: ref ['a] -> ref ['a] -> bool\nfn equal left right = Eq.eq left right\nlet left = [\"abc\"]\nequal (ref left) (ref left)",
        "record Box<'a> { value: 'a }\ninstance Eq<'a> => Eq<Box<'a>> { fn eq left right = left.value == right.value; fn ne left right = !(Eq.eq left right) }\n[Box { value: \"abc\" }] == [Box { value: \"abc\" }]",
    ] {
        accepts(source);
    }
    for source in [
        "instance Eq<'a> => Eq<['a]> { fn eq _left _right = true; fn ne _left _right = false }",
        "instance Ord<'a> => Ord<[|'a|]> { fn lt _left _right = false; fn le _left _right = true; fn gt _left _right = false; fn ge _left _right = true }",
        "instance Eq<'a * 'b> { fn eq _left _right = true; fn ne _left _right = false }",
    ] {
        rejects(source, "E1016");
    }
    rejects(
        "record NoEquality { value: i64 }\n[NoEquality { value: 1 }] == [NoEquality { value: 1 }]",
        "E1005",
    );
    let module =
        accepts("export def compare :: i64 -> bool\nfn compare number = [|1, number|] < [|1, 3|]");
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.matches("phi ptr").count() >= 2);
    let elements = vec!["i64"; 100].join(" * ");
    accepts(&format!(
        "def compare :: ref ({elements}) -> ref ({elements}) -> bool\nfn compare left right = Ord.lt left right"
    ));
}

#[test]
fn instance_resolution_limits_and_alpha_renaming_are_enforced() {
    rejects(
        "record Box<'a> { value: 'a }\nclass C<'a> { def value :: 'a -> i64 }\ninstance C<Box<'a>> => C<'a> { fn value _value = 0 }\nC.value 1",
        "E1017",
    );
    rejects(
        "record Pair<'a, 'b> { first: 'a, second: 'b }\nclass C<'a> { def value :: 'a -> i64 }\ninstance C<Pair<'a, i64>> { fn value _value = 0 }\ninstance C<Pair<bool, 'b>> { fn value _value = 1 }",
        "E1016",
    );
    // Only heads with the same outermost constructor are unified and counted (D08).
    let declarations = (0..47)
        .map(|index| {
            format!(
                "record R{index} {{ value: i64 }}\ninstance C<Box<R{index}>> {{ fn value _value = 0 }}\n"
            )
        })
        .collect::<String>();
    rejects(
        &format!(
            "record Box<'a> {{ value: 'a }}\nclass C<'a> {{ def value :: 'a -> i64 }}\n{declarations}"
        ),
        "E1017",
    );
    let error = analyze_modules(&[("Main.tz", "record Box<'a> { value: 'a }\ninstance Eq<'missing> => Eq<Box<i64>> { fn eq _left _right = true; fn ne _left _right = false }")]).unwrap_err();
    assert_eq!(error.code, "E1027");
    assert_eq!(error.span.source, Some(0));
}

const BORROWED_EQUALITY: &str = "record Named { text: string }\n\
    instance Eq<Named> { fn eq left right = left.text == right.text; fn ne left right = !(Eq.eq left right) }\n";

#[test]
fn borrowed_comparison_operators_preserve_noncopy_values() {
    for source in [
        "let value = Named { text: \"text\" }\nlet same = value == value\nsame && value.text.length == 4",
        "Named { text: \"text\" } == Named { text: \"text\" }",
        "let values = new [Named { text: \"text\" }, Named { text: \"text\" }]\nvalues[0] == values[1] && values[0].text.length == 4",
        "let values = new [|Named { text: \"text\" }, Named { text: \"text\" }|]\nvalues[0] == values[1]",
        "def same :: Eq<'a> => 'a -> 'a -> bool\nfn same left right = left == right\nsame (Named { text: \"text\" }) (Named { text: \"text\" })",
    ] {
        accepts(&format!("{BORROWED_EQUALITY}{source}"));
    }
    accepts(
        "record Key { name: string, rank: i64 }\ninstance Eq<Key> { fn eq left right = left.name == right.name && left.rank == right.rank; fn ne left right = !(Eq.eq left right) }\ninstance Ord<Key> { fn lt left right = left.name < right.name || (left.name == right.name && left.rank < right.rank); fn le left right = !(Ord.lt right left); fn gt left right = Ord.lt right left; fn ge left right = !(Ord.lt left right) }\nlet key = Key { name: \"same\", rank: 42 }\nkey <= key && key.rank == 42",
    );
}

#[test]
fn borrowed_comparisons_preserve_conflicts_and_source_borrow_rules() {
    for source in [
        "let value = Named { text: \"text\" }\nvalue == { let moved = value; moved }",
        "let mut value = Named { text: \"text\" }\nvalue == { value = Named { text: \"next\" }; value }",
    ] {
        rejects(&format!("{BORROWED_EQUALITY}{source}"), "E1014");
    }
    rejects(
        &format!("{BORROWED_EQUALITY}let value = ref (Named {{ text: \"text\" }})\n()"),
        "E1013",
    );
    rejects(
        "record Named { text: string }\ninstance Eq<Named> { fn eq left right = left == right; fn ne left right = false }",
        "E1019",
    );
    rejects(
        "record Named { text: string }\ninstance Eq<Named> { fn eq left right = (&left) == (&right); fn ne left right = false }",
        "E1005",
    );
    rejects(
        "record Named { text: string }\ndef consume :: Named -> i64\nfn consume value = value.text.length\ninstance Eq<Named> { fn eq left right = consume (*left) == consume (*right); fn ne left right = false }",
        "E1012",
    );
    rejects(
        "record Named { text: string }\ninstance Eq<Named> { fn eq left right = Eq.eq left right; fn ne left right = false }",
        "E1019",
    );

    // GD64: operands that carry shared borrows, function values, or `dyn` must still hold a
    // shared borrow of the operand's place while evaluating later operands of comparisons.
    let main_src = "\
record Line { source: ref string, text: string }
instance Eq<Line> {
    fn eq a b = a.text == b.text
    fn ne a b = a.text != b.text
}
def tidy :: own Line -> Line = \\line ->
    Line { source: line.source, text: strdup (String.trim (ref line.text)) }
def main :: unit -> i32 = \\() ->
    let source = \"a source text that is longer than the inline buffer\"
    let line = Line { source: ref source, text: strdup (ref source) }
    let same = line == tidy line
    do! IO.puts $\"{same}\"
    0
";
    let err = tsuzuri::analyze_with_edition(main_src, tsuzuri::syntax::Edition::E2028)
        .expect_err("gd64 main_src");
    assert_eq!(err.code, "E1014", "{err:?}");

    let gd64_prelude = "\
record Rule { name: string, accepts: i64 -> bool }
instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}
instance Ord<Rule> {
    fn lt a b = a.name < b.name
    fn le a b = a.name <= b.name
    fn gt a b = a.name > b.name
    fn ge a b = a.name >= b.name
}
record Entry { rule: Rule, count: i64 }
record Cursor { text: ref string, pos: i64 }
instance Eq<Cursor> {
    fn eq a b = a.pos == b.pos
    fn ne a b = a.pos != b.pos
}
def make :: i64 -> Rule = \\n ->
    Rule { name: $\"a rule name that is longer than the inline buffer {n}\", accepts: \\x -> x > 3 }
def rename :: own Rule -> Rule = \\rule ->
    Rule { name: strdup (String.trim (ref rule.name)), accepts: rule.accepts }
def skip :: ref mut Cursor -> Cursor = \\c ->
    if c.pos < c.text.length && c.text[c.pos] == 32us then c.pos = c.pos + 1
    deref c
def lend :: ref Rule -> ref Rule = \\rule -> rule
";
    for (name, body) in [
        (
            "equal",
            "export def equal :: i64 -> i64 = \\n ->\n    let rule = make n\n    if rule == rename rule then 1 else 0\n",
        ),
        (
            "less_equal",
            "export def less_equal :: i64 -> i64 = \\n ->\n    let rule = make n\n    if rule <= rename rule then 1 else 0\n",
        ),
        (
            "tuple",
            "export def tuple :: i64 -> i64 = \\n ->\n    let pair = (make n, n)\n    if pair == { let (r, k) = pair; (rename r, k) } then 1 else 0\n",
        ),
        (
            "array",
            "export def array :: i64 -> i64 = \\n ->\n    let rules = [make n]\n    if rules == { let _old = rules; [make n] } then 1 else 0\n",
        ),
        (
            "field",
            "export def field :: i64 -> i64 = \\n ->\n    let mut entry = Entry { rule: make n, count: 1 }\n    if entry.rule == { entry.rule = make 7; make n } then 1 else 0\n",
        ),
        (
            "through_ref",
            "export def through_ref :: i64 -> i64 = \\n ->\n    let mut rule = make n\n    let r = ref mut rule\n    if deref r == { deref r = make 7; make n } then 1 else 0\n",
        ),
        (
            "element",
            "export def element :: i64 -> i64 = \\n ->\n    let rules = [make n]\n    if rules[0] == { let _old = rules; make n } then 1 else 0\n",
        ),
        (
            "vec_element",
            "export def vec_element :: i64 -> i64 = \\n ->\n    let mut rules = Vec.of_array [make n]\n    if rules[0] == { for i in 0 ..< 40 do Vec.push (make i) rules; make n } then 1 else 0\n",
        ),
        (
            "lent",
            "export def lent :: i64 -> i64 = \\n ->\n    let rule = make n\n    if deref (lend (ref rule)) == rename rule then 1 else 0\n",
        ),
        (
            "spaces",
            "export def spaces :: i64 -> i64 = \\_ ->\n    let text = \"   abc\"\n    let mut cur = Cursor { text: ref text, pos: 0 }\n    while cur != skip (ref mut cur) do ()\n    cur.pos\n",
        ),
    ] {
        let src = format!("{gd64_prelude}{body}");
        let err =
            tsuzuri::analyze_with_edition(&src, tsuzuri::syntax::Edition::E2028).expect_err(name);
        assert_eq!(err.code, "E1014", "{name}\n{src}\n{}", err.message);
    }

    let unaffected = "\
record Rule { name: string, accepts: i64 -> bool }
instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}
instance Add<Rule> {
    fn add a b = Rule { name: $\"{a.name}{b.name}\", accepts: a.accepts }
}
record Entry { rule: Rule, count: i64 }
def make :: i64 -> Rule = \\n ->
    Rule { name: str n, accepts: \\x -> x > 3 }
export def unaffected :: i64 -> i64 = \\n ->
    let mut entry = Entry { rule: make n, count: 1 }
    let mut other = make 5
    let same = entry.rule == entry.rule
    let counted = entry.rule == { entry.count = 2; make n }
    let replaced = entry.rule != { other = make 7; other }
    let sum = entry.rule + entry.rule
    let mut last = make 0
    let mut rounds = 0
    while last != entry.rule do
        last = make (n - 2 + rounds)
        rounds = rounds + 1
    if same && counted && replaced then sum.name.length * 100 + entry.count * 10 + rounds else 0
def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{unaffected 123}\"
    0
";
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri_gd64_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"gd64\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("Main.tz"), unaffected).unwrap();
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
            "{args:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            "623",
            "{args:?}"
        );
    }
    let unaffected_test = unaffected.replace(
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts $\"{unaffected 123}\"\n    0",
        "test \"unaffected 123 is 623\" = assert (unaffected 123 == 623)",
    );
    std::fs::write(dir.join("Main.tz"), unaffected_test).unwrap();
    for args in [
        &["test", "--target", "wasm32", "-O0"][..],
        &["test", "--target", "wasm32", "-O3"][..],
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(args)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn accepts_the_requested_signatures_and_space_separated_arguments() {
    accepts("def add :: i32 -> i32 -> i32\nfn add x y =\n  x + y\nadd 20 22");
    let module = accepts(
        "def add :: 'a -> 'a -> 'a
         fn add x y =
           x + y
         export def integer :: i32 -> i32 -> i32
         fn integer x y = add x y
         export def floating :: f64 -> f64 -> f64
         fn floating x y = add x y
         def text :: string
         fn text = add \"hello\" \" world\"
         def answer :: i32
         fn answer = add 20 (22)",
    );
    let specializations: Vec<_> = module
        .functions
        .iter()
        .filter(|function| function.name.starts_with("add.$mono."))
        .collect();
    assert_eq!(specializations.len(), 3);
    assert!(
        specializations
            .iter()
            .any(|f| f.signature.result == Type::Integer(32, true))
    );
    assert!(
        specializations
            .iter()
            .any(|f| f.signature.result == Type::F64)
    );
    assert!(
        specializations
            .iter()
            .any(|f| f.signature.result == Type::String)
    );
}

#[test]
fn supports_parametric_values_aggregates_borrows_and_higher_order_functions() {
    accepts(
        "record Box { value: i32 }
         def id :: 'a -> 'a
         fn id x = x
         def apply :: ('a -> 'b) -> 'a -> 'b
         fn apply f x = f x
         def first :: ['a] -> 'a
         fn first xs = xs[0]
         def borrow :: &'a -> &'a
         fn borrow x = x
         def choose :: bool -> ('a -> 'a)
         fn choose flag = if flag { id } else { id }
         def answer :: i32
         fn answer = {
           let f: i32 -> i32 = id;
           let g = choose true;
           let boxed = id (Box { value: 40i32 });
           let text = id \"owned\";
           let size = (borrow (&text)).length;
           apply id (f (g (first [boxed.value, 0i32]))) + (size as i32) - 3i32
         }",
    );
    accepts(
        "def id :: 'a -> 'a\nfn id x = x\ndef answer :: i64\nfn answer = { let text = \"x\"; (id (&text)).length }",
    );
    accepts(
        "def replace :: &mut 'a -> 'a -> unit\nfn replace p x = { *p = x; }\ndef answer :: string\nfn answer = { let mut x = \"old\"; replace (&mut x) \"new\"; x }",
    );
}

#[test]
fn infers_constraints_through_forward_calls_and_recursion() {
    accepts(
        "def twice :: 'a -> 'a
         fn twice x = plus x x
         def plus :: 'a -> 'a -> 'a
         fn plus x y = x + y
         def rec total :: i64 -> 'a -> 'a -> 'a
         fn rec total n x acc = if n == 0 { acc } else { total (n - 1) x (plus acc x) }
         def answer :: i32
         fn answer = total 10 (twice 2i32) 2",
    );
    rejects(
        "def twice :: 'a -> 'a\nfn twice x = plus x x\ndef plus :: 'a -> 'a -> 'a\nfn plus x y = x + y\ntwice true",
        "E1005",
    );
    rejects("def id :: 'a -> 'a\nfn id x = true", "E1003");
    rejects("def bad :: 'a -> 'b\nfn bad x = x", "E1003");
    rejects("def bad :: 'a -> 'a\nfn bad x = x.missing", "E1007");
    rejects("def bad :: 'a -> 'a\nfn bad x = missing", "E1002");
}

#[test]
fn supports_explicit_constraints_and_literal_specialization() {
    accepts(
        "def increment :: (Add<'a>, Integer<'a>) => 'a -> 'a
         fn increment x = x + 1
         def fraction :: 'a -> 'a
         fn fraction x = x + 0.1
         def negate :: 'a -> 'a
         fn negate x = -x
         def narrow :: i8
         fn narrow = increment 126
         def wide :: i128
         fn wide = increment 170141183460469231731687303715884105726
         def decimal :: d128
         fn decimal = fraction 0.2d128
         def answer :: i32
         fn answer = negate (increment (-43i32))",
    );
    rejects(
        "def huge :: 'a -> 'a\nfn huge x = x + 128\ndef answer :: i8\nfn answer = huge 0",
        "E1009",
    );
    rejects(
        "def number :: 'a -> 'a\nfn number x = x + 1\nnumber 1.0",
        "E1005",
    );
    rejects("def f :: Unknown<'a> => 'a -> 'a\nfn f x = x", "E1016");
    rejects("def f :: Add<'b> => 'a -> 'a\nfn f x = x", "E1015");
    accepts("def f :: Copy<fn() -> i64> => i32\nfn f = 42");
}

#[test]
fn supports_indented_type_class_constraints() {
    accepts(
        "def increment :: 'a -> 'a\n  @'a : Add, Integer\nfn increment value = value + 1\nincrement 41i32",
    );
    accepts(
        "def keep :: 'a -> 'b -> 'a\n  @'a : Add, Integer\n  @'b : Copy\nfn keep value other = value\nkeep 42i32 true",
    );
    accepts(
        "def add :: Add<'a> -> 'a -> 'a\n  @'a : Integer\nfn add left right = left + right\nadd 20i32 22",
    );
    accepts("def id :: 'a -> 'a\r\n  @'a : Copy\r\nfn id value = value\r\nid 42i32");
    rejects(
        "def id :: 'a -> 'a\n  @'a : Add, Integer\nfn id value = value\nid 1.0",
        "E1005",
    );
    rejects(
        "def id :: 'a -> 'a\n  @'b : Copy\nfn id value = value",
        "E1015",
    );
    rejects(
        "def id :: 'a -> 'a\n  @'a : Unknown\nfn id value = value",
        "E1016",
    );
    for declaration in [
        "def id :: 'a -> 'a @'a : Copy",
        "def id :: 'a -> 'a\n@'a : Copy",
        "def id :: 'a -> 'a\n  @'a :",
        "def id :: 'a -> 'a\n  @'a : Copy,",
        "def id :: 'a -> 'a\n  @'a Copy",
        "def id :: 'a -> 'a\n  @i32 : Copy",
        "def id :: 'a -> 'a\n  @\n  'a : Copy",
        "def id :: 'a -> 'a\n  @'a\n  : Copy",
        "def id :: 'a -> 'a\n  @'a : #\n  distance",
        "def id :: 'a -> 'a\n  @'a : #Point.distance",
    ] {
        rejects(&format!("{declaration}\nfn id value = value"), "E0002");
    }
}

#[test]
fn resolves_module_function_constraints_and_infers_results() {
    let module = analyze_modules(&[
        (
            "Main.tz",
            "def func :: 'T -> 'U\n  @'T : #distance\nfn func value = 'T.distance value\nlet result = func (Point { x: 3.0, y: 4.0 })\nresult",
        ),
        (
            "Point.tz",
            "record Point { x: f64, y: f64 }\ndef distance :: Point -> f64\nfn distance point = sqrt (point.x * point.x + point.y * point.y)",
        ),
    ])
    .unwrap();
    assert_eq!(
        module.functions[module.entry.unwrap()].signature.result,
        Type::F64
    );
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("call fastcc double @tz.fn.Point.distance"));
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

#[test]
fn pure_module_targets_satisfy_ordinary_function_constraints() {
    for constraint in ["#distance", "(#distance: 'T -> i64)"] {
        let main = format!(
            "def measure :: 'T -> i64\n  @'T : {constraint}\n\
             fn measure value = 'T.distance value\n\
             export def answer :: i64 = measure (Point {{ value: 42 }})"
        );
        let module = analyze_modules(&[
            ("Main.tz", &main),
            (
                "Point.tz",
                "record Point { value: i64 }\n\
                 pure def distance :: Point -> i64 = \\point -> point.value",
            ),
        ])
        .unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert!(ir.contains("@tz.fn.Point.distance"));
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    }
    let error = analyze_modules(&[
        (
            "Main.tz",
            "def measure :: 'T -> i64\n  @'T : (#distance: pure ('T -> i64))\n\
             fn measure value = 'T.distance value\nmeasure (Point { value: 42 })",
        ),
        (
            "Point.tz",
            "record Point { value: i64 }\n\
             def distance :: Point -> i64 = \\point -> point.value",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1003");
}

#[test]
fn propagates_function_constraints_and_supports_function_values() {
    let sources = [
        (
            "Main.tz",
            "def forward :: 'T -> 'U
fn forward value = measure value
def measure :: 'T -> 'U
    @'T : Copy, #distance, #constant
fn measure value = { let offset: 'U = 'T.constant(); (apply 'T.distance value) + offset }
def apply :: ('a -> 'b) -> 'a -> 'b
fn apply action value = action value
def unbox :: 'T -> 'U
  @'T : #unwrap
fn unbox value = (\\item -> 'T.unwrap item) value
def scaled :: 'T -> (f64 -> 'T)
  @'T : #scale
fn scaled value = 'T.scale value
export def left :: f64
fn left = forward (Left.Point { value: 5.0 })
export def right :: i64
fn right = forward (Right.Point { value: 42 })
export def boxed :: i64
fn boxed = unbox (Boxes.Box { value: 42i64 })
export def owned :: i64
fn owned = { let text: string = unbox (Boxes.Box { value: \"owned\" }); text.length }
export def partial :: f64
fn partial = Left.distance ((scaled (Left.Point { value: 5.0 })) 2.0)",
        ),
        (
            "Left.tz",
            "record Point { value: f64 }
def distance :: Point -> f64
fn distance point = point.value
def constant :: f64
fn constant = 0.0
def scale :: Point -> f64 -> Point
fn scale point factor = Point { value: point.value * factor }",
        ),
        (
            "Right.tz",
            "record Point { value: i64 }
def distance :: Point -> i64
fn distance point = point.value
def constant :: i64
fn constant = 0",
        ),
        (
            "Boxes.tz",
            "record Box<'a> { value: 'a }
def unwrap :: Box<'a> -> 'a
fn unwrap box = box.value",
        ),
    ];
    for sources in [sources.to_vec(), sources.into_iter().rev().collect()] {
        let module = analyze_modules(&sources).unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert!(ir.contains("call fastcc double @tz.fn.Left.distance"));
        assert!(ir.contains("call fastcc i64 @tz.fn.Right.distance"));
        assert!(ir.contains("@tz.fn.Boxes.unwrap.$mono."));
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    }
}

#[test]
fn rejects_missing_inaccessible_and_mismatched_function_constraints() {
    let declaration = "def func :: 'T -> 'U\n  @'T : #distance\nfn func value = 'T.distance value";
    let record = "record Point { value: i64 }";
    for (implementation, call, code) in [
        ("", "func (Point { value: 42 })", "E1005"),
        ("", "func 42i64", "E1005"),
        (
            "private def distance :: Point -> i64\nfn distance point = point.value",
            "func (Point { value: 42 })",
            "E1022",
        ),
        (
            "def distance :: i64 -> i64\nfn distance value = value",
            "func (Point { value: 42 })",
            "E1003",
        ),
        (
            "def distance :: Point -> i64\nfn distance point = point.value",
            "let result: bool = func (Point { value: 42 })",
            "E1003",
        ),
        (
            "def distance :: Point -> i64 -> i64\nfn distance point extra = point.value + extra",
            "let result: i64 = func (Point { value: 42 })",
            "E1003",
        ),
    ] {
        let main = format!("{declaration}\n{call}");
        let point = format!("{record}\n{implementation}");
        let error = analyze_modules(&[("Main.tz", &main), ("Point.tz", &point)]).unwrap_err();
        assert_eq!(error.code, code, "{main}\n{point}\n{}", error.message);
        assert_eq!(error.span.source, Some(0));
    }
    rejects("def f :: 'T -> 'U\nfn f value = 'T.distance value", "E1016");
    rejects(
        "def f :: i64 -> i64\nfn f value = 'T.distance value",
        "E1015",
    );
    rejects(
        "def f :: 'T -> 'T\n  @'U : #distance\nfn f value = value",
        "E1015",
    );
    let error = analyze_modules(&[
        (
            "Main.tz",
            "def id :: 'T -> 'T\n  @'T : #distance\nfn id value = value\nid (Point { value: 42 })",
        ),
        ("Point.tz", record),
        (
            "Unrelated.tz",
            "def distance :: Point -> i64\nfn distance point = point.value",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1005");
}

#[test]
fn function_constraints_preserve_module_visibility_ownership_and_recursion() {
    let module = analyze_modules(&[
        (
            "Main.tz",
            "let value = Point { value: 42 }\nPoint.reveal value",
        ),
        (
            "Point.tz",
            "record Point { value: i64 }
private def distance :: Point -> i64
fn distance point = point.value
def reveal :: 'T -> 'U
  @'T : #distance
fn reveal value = 'T.distance value",
        ),
    ])
    .unwrap();
    llvm::emit(&module, llvm::Entry::Library).unwrap();
    let point = "record Point { value: string }
def distance :: Point -> i64
fn distance point = point.value.length";
    let error = analyze_modules(&[
        (
            "Main.tz",
            "def twice :: 'T -> i64
  @'T : #distance
fn twice value = { let first = 'T.distance value; first + 'T.distance value }
twice (Point { value: \"owned\" })",
        ),
        ("Point.tz", point),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1005");
    let module = analyze_modules(&[
        ("Main.tz", "def borrow :: ref 'T -> ref 'T
  @'T : #borrow
fn borrow value = 'T.borrow value
def size :: i64
fn size = { let point = Point { value: \"owned\" }; (borrow (ref point)).value.length }"),
        ("Point.tz", "record Point { value: string }\ndef borrow :: ref Point -> ref Point\nfn borrow value = value"),
    ]).unwrap();
    llvm::emit(&module, llvm::Entry::Library).unwrap();
    for recursive in [false, true] {
        let recursion = if recursive { "rec " } else { "" };
        let main = format!(
            "def {recursion}func :: 'T -> 'U\n  @'T : #distance\nfn {recursion}func value = 'T.distance value\nfunc (Point {{ value: 42 }})"
        );
        let point = format!(
            "record Point {{ value: i64 }}\ndef {recursion}distance :: Point -> i64\nfn {recursion}distance value = Main.func value"
        );
        let result = analyze_modules(&[("Main.tz", &main), ("Point.tz", &point)]);
        if recursive {
            llvm::emit(&result.unwrap(), llvm::Entry::Library).unwrap();
        } else {
            assert_eq!(result.unwrap_err().code, "E1019");
        }
    }
}

#[test]
fn function_constraint_recursion_ignores_instance_method_names() {
    let module = analyze_modules(&[
        (
            "Main.tz",
            "def func :: 'T -> 'U\n  @'T : #distance\nfn func value = 'T.distance value",
        ),
        (
            "Point.tz",
            "record Point { value: i64 }
def distance :: Point -> i64
fn distance point = point.value
instance Traits.Distance<Point> { fn distance point = Main.func point }",
        ),
        (
            "Traits.tt",
            "class Distance<'a> { def distance :: 'a -> i64 }",
        ),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("call fastcc i64 @tz.fn.Point.distance"));
}

#[test]
fn bounds_and_deduplicates_function_constraints() {
    for (count, accepted) in [(128, true), (129, false)] {
        let constraints = (0..count)
            .map(|index| format!("#f{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let source = format!("def id :: 'T -> 'T\n  @'T : {constraints}\nfn id value = value");
        if accepted {
            accepts(&source);
        } else {
            rejects(&source, "E1017");
        }
    }
    let constraints = vec!["#distance"; 200].join(", ");
    accepts(&format!(
        "def id :: 'T -> 'T\n  @'T : {constraints}\nfn id value = value"
    ));
}

#[test]
fn supports_user_classes_instances_and_operator_instances() {
    accepts(
        "record Point { x: i32, y: i32 }
         class Measure<'a> {
           def measure :: &'a -> i32
         }
         instance Measure<Point> {
           fn measure p = p.x + p.y
         }
         instance Measure<i32> {
           fn measure x = *x
         }
         instance Add<Point> {
           fn add p q = Point { x: p.x + q.x, y: p.y + q.y }
         }
         def sum :: 'a -> 'a -> 'a
         fn sum x y = x + y
         def measure :: Measure<'a> => &'a -> i32
         fn measure x = Measure.measure x
         def answer :: i32
         fn answer = {
           let p = sum (Point { x: 10, y: 20 }) (Point { x: 5, y: 7 });
           let f: &Point -> i32 = Measure.measure;
           f (&p)
         }",
    );
    accepts(
        "def f :: i32\nfn f = Add.add 20 22\ndef g :: f64\nfn g = { let op: f64 -> f64 -> f64 = Mul.mul; op 2.0 3.0 }",
    );
    rejects(
        "class C<'a> { def f :: 'a -> i32 }\ninstance C<bool> {}\n",
        "E1016",
    );
    rejects(
        "class C<'a> { def f :: 'a -> i32 }\ninstance C<bool> { fn f x = true }",
        "E1003",
    );
    rejects(
        "class C<'a> { def f :: 'a -> i32 }\ninstance C<bool> { fn other x = 1 }",
        "E1016",
    );
    rejects("instance Add<i32> { fn add x y = x - y }", "E1016");
    rejects("instance Copy<string> {}", "E1016");
    rejects(
        "class C<'a> { def f :: 'a -> i32 }\ninstance C<bool> { fn f x = 1 }\ninstance C<bool> { fn f x = 2 }",
        "E1016",
    );
}

#[test]
fn resolves_polymorphism_across_modules_and_preserves_diagnostics() {
    let module = analyze_modules(&[
        ("Library", "class Size<'a> { def size :: &'a -> i64 }\ndef id :: 'a -> 'a\nfn id x = x\ndef size :: &'a -> i64\nfn size x = Size.size x"),
        ("Main", "instance Library.Size<string> { fn size text = text.length }\nlet text = Library.id \"hello\"\nLibrary.size (&text)"),
    ]).unwrap();
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    let error = analyze_modules(&[
        ("Library", "def add :: 'a -> 'a -> 'a\nfn add x y = x + y"),
        ("Main", "Library.add true false"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1005");
    assert_eq!(error.span.source, Some(1));
    let module = analyze_modules(&[
        ("Add", "def add :: i32 -> i32 -> i32\nfn add x y = x - y"),
        (
            "Main",
            "def answer :: i32\nfn answer = Add.add 20 22\nanswer()",
        ),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("call fastcc i32 @tz.fn.Add.add"));
}

#[test]
fn rejects_ambiguous_mismatched_and_unsafe_instantiations() {
    rejects("def id :: 'a -> 'a\nfn id x = x\nlet f = id", "E1015");
    rejects(
        "def add :: 'a -> 'a -> 'a\nfn add x y = x + y\nadd 1i32 2i64",
        "E1003",
    );
    rejects("def add :: i32 -> i32 -> i32\nfn add x = x", "E1003");
    rejects("fn add x y = x + y", "E0002");
    rejects("def add :: i32 -> i32 -> i32", "E0002");
    rejects("export def id :: 'a -> 'a\nfn id x = x", "E1008");
    rejects(
        "def rec answer :: 'a\nfn rec answer = answer()\nanswer()",
        "E1015",
    );
    rejects(
        "def duplicate :: 'a -> ['a]\nfn duplicate x = [x, x]\nduplicate \"owned\"",
        "E1005",
    );
    rejects(
        "def first :: ['a] -> 'a\nfn first x = x[0]\nfirst [\"a\", \"b\"]",
        "E1005",
    );
    rejects(
        "def id :: 'a -> 'a\nfn id x = x\ndef answer :: &string\nfn answer = { let x = \"x\"; id (&x) }",
        "E1013",
    );
}

#[test]
fn bounds_type_growing_polymorphic_recursion() {
    rejects("def rec f :: 'a -> unit\nfn rec f x = f [x]\nf 1", "E1017");
    rejects(
        "def rec f :: 'a -> unit\nfn rec f x = { let y = x + x; f [y] }",
        "E1017",
    );
    rejects(
        &format!(
            "def f :: i32\nfn f = {}0{}",
            "f (".repeat(200),
            ")".repeat(200)
        ),
        "E0002",
    );
    rejects(
        &format!(
            "def f :: {}i32{}\nfn f = 0",
            "(".repeat(200),
            ")".repeat(200)
        ),
        "E0002",
    );
}

#[test]
fn accepts_more_specializations_than_the_old_limit() {
    // G17 Phase 3 raised the limit of 1,024 to 65,536 and stops type-growing recursion on its
    // own. `check::polymorph::tests::honors_the_exact_specialization_limit` tests the boundary
    // with small limits, and `tests/e2e.mjs` the real one.
    use std::fmt::Write;
    let mut source = String::from("def id :: 'a -> 'a\nfn id x = x\n");
    for index in 0..1024 {
        writeln!(
            source,
            "record R{index} {{ value: i8 }}\nfn f{index}(x: R{index}) -> R{index} {{ id x }}"
        )
        .unwrap();
    }
    source.push_str("fn extra(x: [i8]) -> [i8] { id x }");
    assert!(analyze(&source).is_ok());
}

#[test]
fn accepts_growth_that_instances_end_for_many_types() {
    // Each `h` grows `total` from `Box<R>` to `[Box<R>]` once, where the instance for lists
    // ends the recursion: about four specializations per record, far below the limit, however
    // many records take the step (G17 review: a program-wide count of such steps rejected it).
    use std::fmt::Write;
    let traits = "class Size<'a> { def size :: 'a -> i64 }\n";
    let mut main = String::from(
        "record Box<'a> { value: 'a }\n\
         instance Size<Box<'a>> { fn rec size b = total [b] }\n\
         instance Size<['a]> { fn size xs = xs.length }\n\
         def rec total :: Size<'a> => 'a -> i64\n\
         fn rec total x = Size.size x\n",
    );
    for index in 0..1100 {
        writeln!(
            main,
            "record R{index} {{ v: i64 }}\ndef h{index} :: Box<R{index}> -> i64\nfn h{index} b = total b"
        )
        .unwrap();
    }
    let module = analyze_modules(&[("Main.tz", &main), ("Traits.tt", traits)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    assert!(module.functions.len() > 4 * 1100);
}

#[test]
fn reports_type_growing_recursion_by_name() {
    for recursion in ["f [x]", "{ f (ref x, 1); f (ref x, true) }"] {
        let source = format!("def rec f :: 'a -> unit\nfn rec f x = {recursion}\nf 1");
        let error = analyze(&source).expect_err(&source);
        assert_eq!(error.code, "E1017", "{}", error.message);
        assert!(
            error
                .message
                .starts_with("polymorphic recursion grows the types of 'Main.f' without bound;"),
            "{}",
            error.message
        );
    }
}

#[test]
fn honors_the_constraint_limit_and_deduplicates_repeated_requirements() {
    use std::fmt::Write;
    let mut declarations = String::new();
    for index in 0..129 {
        writeln!(declarations, "class C{index}<'a> {{ def f :: 'a -> i64 }}").unwrap();
    }
    for (count, accepted) in [(128, true), (129, false)] {
        let constraints = (0..count)
            .map(|index| format!("C{index}<'a>"))
            .collect::<Vec<_>>()
            .join(", ");
        let source = format!("{declarations}def f :: ({constraints}) => 'a -> 'a\nfn f x = x");
        if accepted {
            accepts(&source);
        } else {
            rejects(&source, "E1017");
        }
    }
    let constraints = vec!["Copy<'a>"; 200].join(", ");
    accepts(&format!("def f :: ({constraints}) => 'a -> 'a\nfn f x = x"));
}

#[test]
fn checks_declarations_and_specialized_layouts_even_when_unused() {
    rejects("def f :: i32 -> i32\nfn f x = x\nfn f x = x", "E1001");
    rejects("def f :: i32\ndef f :: i32\nfn f = 1", "E1001");
    rejects("class C<'a> { def f :: 'b -> 'b }", "E1016");
    accepts("class C<'a> { def f :: 'a -> [[i64]] }");
    accepts("class C<'a> { def f :: 'a -> i64 }\ninstance C<'a> { fn f _value = 1 }");
    rejects(
        "class C<'a> { def f :: 'a -> i64 }\ninstance C<sbyte> { fn f x = 1 }\ninstance C<i8> { fn f x = 2 }",
        "E1016",
    );
    rejects(
        "class C<'a> { def f :: 'a -> i64 }\ninstance C<byte> { fn f x = 1 }\ninstance C<i8u> { fn f x = 2 }",
        "E1016",
    );
    accepts(
        "record Big { values: [[i64]] }
         def pair :: 'a -> ['a]
         fn pair x = [x, x]
         def f :: Big -> unit
         fn f x = { let _ = pair x; }",
    );
}

#[test]
fn distinguishes_multi_argument_application_from_returned_function_application() {
    accepts(
        "record R { x: i32 }
         def id :: 'a -> 'a
         fn id x = x
         def add :: i32 -> i32 -> i32
         fn add x y = x + y
         def choose :: bool -> (i32 -> i32)
         fn choose flag = id
         def answer :: i32
         fn answer = add ((choose true) (R { x: 20 }).x) 22",
    );
    accepts(
        "def id :: i32 -> i32\nfn id x = x\ndef choose :: bool -> (i32 -> i32)\nfn choose flag = id\n(choose true) 42",
    );
    accepts("fn f(x: i64, y: i64) -> i64 { x + y }\nf (20, 22)");
    accepts("def unit :: unit -> i32\nfn unit x = 42\nunit ()");
    accepts("def add :: i32 -> i32 -> i32\nfn add x y = x + y\nadd 1");
}

#[test]
fn infers_copy_only_when_required_by_ownership() {
    for source in [
        "def choose :: bool -> 'a -> 'a\nfn choose flag x = if flag { x } else { x }\nchoose true \"owned\"",
        "def first :: 'a -> 'b -> 'a\nfn first x y = x\nfirst \"owned\" \"dropped\"",
        "def rec loop :: i64 -> 'a -> 'a\nfn rec loop n x = if n == 0 { x } else { loop (n - 1) x }\nloop 10 \"owned\"",
        "def replace :: 'a -> 'a -> 'a\nfn replace mut x y = { let old = x; x = y; x }\nreplace \"old\" \"new\"",
        "def dup :: 'a -> ['a]\nfn dup x = [x, x]\ndup 2i32",
        "def read :: &'a -> 'a\nfn read x = *x\ndef answer :: i64\nfn answer = { let x = 42; read (&x) }",
    ] {
        accepts(source);
    }
    rejects(
        "def read :: &'a -> 'a\nfn read x = *x\ndef answer :: string\nfn answer = { let x = \"x\"; read (&x) }",
        "E1005",
    );
    rejects(
        "def f :: Copy<'a> => 'a -> 'a\nfn f x = x\nf [\"owned\"]",
        "E1005",
    );
    rejects(
        "def f :: 'a -> 'a\nfn f x = { let s = \"x\"; let t = s; let u = s; x }",
        "E1012",
    );
}

#[test]
fn specializes_operators_for_every_numeric_representation() {
    for ty in [
        "i8", "i16", "i32", "i64", "i128", "i8u", "i16u", "i32u", "i64u", "i128u", "f16", "f32",
        "f64", "f128", "d32", "d64", "d128",
    ] {
        accepts(&format!(
            "def arithmetic :: 'a -> 'a -> 'a
             fn arithmetic x y = (x + y) * x - x / y
             def compare :: 'a -> 'a -> bool
             fn compare x y = x == y || x != y && x < y || x <= y || x > y || x >= y
             def f :: {ty} -> {ty} -> {ty}
             fn f x y = arithmetic x y
             def g :: {ty} -> {ty} -> bool
             fn g x y = compare x y"
        ));
    }
    accepts(
        "def bits :: 'a -> 'a -> 'a\nfn bits x y = Bits.ushr ((~~~x &&& y ||| x ^^^ y) <<< y >>> y) (y % x)\ndef answer :: i32\nfn answer = bits 42 2",
    );
    accepts(
        "record IntVec { items: [i32] }\ninstance Add<IntVec> { fn add x _y = IntVec { items: Array.copy (ref x.items) } }\ndef answer :: IntVec\nfn answer = IntVec { items: [] } + IntVec { items: [] }",
    );
    let err = analyze("instance Add<[i32]> { fn add x _y = Array.copy x }\n0")
        .unwrap_err()
        .into_data();
    assert_eq!((err.code, err.kind), ("E1016", Some("orphan_instance")));
}

#[test]
fn arithmetic_instances_need_an_operand_type_of_this_program() {
    let check_orphan = |sources: &[(&str, &str)]| {
        let err = tsuzuri::analyze_modules(sources).unwrap_err().into_data();
        assert_eq!(err.code, "E1016", "{sources:?}\n{}", err.message);
        assert_eq!(err.kind, Some("orphan_instance"), "{sources:?}");
        assert!(
            err.message
                .ends_with("needs a type declared in this program as its operand type"),
            "{sources:?}\n{}",
            err.message
        );
    };
    for source in [
        "instance Mul<Tensor<f64>> { fn mul _a _b = Tensor.init [2] (\\_ -> 0.0) }\n0",
        "instance Add<Maybe<i64>> { fn add _a _b = Maybe.None }\n0",
        "instance Add<(i64 * i64)> { fn add _a _b = (0, 0) }\n0",
        "instance Add<[i32]> { fn add x _y = Array.copy x }\n0",
        "instance Neg<i32u> { fn neg _x = 0i32u }\n0",
        "instance Add<bool> { fn add a b = a || b }\n0",
        "record Point { x: i64 }\ninstance Add<ref Point> { fn add a _b = deref a }\n0",
    ] {
        check_orphan(&[("Main.tz", source)]);
    }
    check_orphan(&[
        ("C.tt", "class C<'a> {\n    def f :: ref 'a -> i64\n}\n"),
        (
            "Main.tz",
            "record Box { v: i64 }\ninstance C.C<Box> { fn f b = b.v }\ninstance Add<dyn C.C> { fn add a _b = Dyn.of (Box { v: C.C.f a }) }\n0",
        ),
    ]);

    for source in [
        "instance Add<i32> { fn add _a _b = 0 }\n0",
        "type Meters = f64\ninstance Add<Meters> { fn add _a _b = 0.0 }\n0",
    ] {
        let err = analyze(source).unwrap_err().into_data();
        assert_eq!(
            (err.code, err.kind),
            ("E1016", Some("builtin_instance_override")),
            "{source}"
        );
    }

    accepts(
        "record Point { x: i64 }\n\
         record Pair<'a, 'b> { a: 'a, b: 'b }\n\
         extern type copy Buf\n\
         instance Add<Point> { fn add a b = Point { x: a.x + b.x } }\n\
         instance Add<Pair<i64, i64>> { fn add a b = Pair { a: a.a + b.a, b: a.b + b.b } }\n\
         instance Add<Buf> { fn add a _b = deref a }\n\
         instance Index<Buf, i64, f64> { fn index _k _self = 0.0 }\n\
         instance Eq<ref Point> {\n\
             fn eq a b = (deref a).x == (deref b).x\n\
             fn ne a b = (deref a).x != (deref b).x\n\
         }\n\
         0",
    );
}

// PB15: one module holds one definition of the generated functions that are equal.

/// How many functions `ir` defines whose name starts with `prefix` (after the `@`).
fn definitions(ir: &str, prefix: &str) -> usize {
    let marker = format!(" @{prefix}");
    ir.lines()
        .filter(|line| line.starts_with("define ") && line.contains(&marker))
        .count()
}

/// Two lambdas with one body, and `Array.len` over two element types with one layout.
const EQUAL_GENERATED_FUNCTIONS: &str = "record Meters { value: i64 }\n\
    record Seconds { value: i64 }\n\
    \n\
    def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
    \n\
    export def run :: i64 -> i64 = \\seed ->\n    \
        let meters = [Meters { value: seed }]\n    \
        let seconds = [Seconds { value: seed }]\n    \
        let one = apply (\\x -> x + 1) seed\n    \
        let two = apply (\\y -> y + 1) seed\n    \
        Array.len meters + Array.len seconds + one + two\n";

#[test]
fn equal_generated_functions_are_merged_into_one_definition() {
    let module = accepts(EQUAL_GENERATED_FUNCTIONS);
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(definitions(&ir, "tz.fn.$lambda."), 2, "{ir}");
    assert_eq!(definitions(&ir, "tz.fn.Array.len.$mono."), 2, "{ir}");

    let merged = llvm::deduplicate_generated_functions(&ir).expect("equal generated functions");
    assert_eq!(definitions(&merged, "tz.fn.$lambda."), 1, "{merged}");
    assert_eq!(
        definitions(&merged, "tz.fn.Array.len.$mono."),
        1,
        "{merged}"
    );
    // What the user named and what a host links against stay.
    assert_eq!(definitions(&merged, "tz.fn.Main.apply("), 1, "{merged}");
    assert_eq!(definitions(&merged, "tz_run("), 1, "{merged}");
    // No name is left without its definition: every function that the text calls or stores is defined or declared.
    let known: std::collections::BTreeSet<&str> = merged
        .lines()
        .filter(|line| line.starts_with("define ") || line.starts_with("declare "))
        .filter_map(|line| {
            let name = &line[line.find('@')? + 1..];
            Some(&name[..name.find('(')?])
        })
        .collect();
    for line in merged.lines() {
        let mut rest = line;
        while let Some(at) = rest.find("@tz.") {
            let name = &rest[at + 1..];
            let end = name
                .find(|c: char| !(c.is_ascii_alphanumeric() || "._$-".contains(c)))
                .unwrap_or(name.len());
            let name = &name[..end];
            if ["tz.fn.", "tz.apply.", "tz.env.", "tz.specialized."]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                assert!(known.contains(name), "@{name} has no definition:\n{merged}");
            }
            rest = &rest[at + 1 + end..];
        }
    }
    // The result depends on the text alone, and nothing equal is left.
    assert_eq!(
        llvm::deduplicate_generated_functions(&ir).as_deref(),
        Some(merged.as_str())
    );
    assert_eq!(llvm::deduplicate_generated_functions(&merged), None);
}

#[test]
fn a_program_without_equal_generated_functions_keeps_its_text() {
    let module = accepts(
        "def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
         \n\
         export def run :: i64 -> i64 = \\seed ->\n    \
             apply (\\x -> x + 1) seed + apply (\\y -> y * 3) seed\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(definitions(&ir, "tz.fn.$lambda."), 2, "{ir}");
    assert_eq!(llvm::deduplicate_generated_functions(&ir), None);
}

#[test]
fn a_generated_function_alone_under_its_name_keeps_its_text() {
    // PB30: one lambda and its adapter are the only candidates of their names, and the first key leaves neither.
    let module = accepts(
        "def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
         \n\
         export def run :: i64 -> i64 = \\seed -> apply (\\x -> x + 1) seed\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(definitions(&ir, "tz.fn.$lambda."), 1, "{ir}");
    assert_eq!(llvm::deduplicate_generated_functions(&ir), None);
}

#[test]
fn equal_lambdas_with_trap_sites_of_their_own_are_not_merged() {
    let source = "def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
        \n\
        export def run :: i64 -> i64 = \\seed ->\n    \
            apply (\\x -> 100 / x) seed + apply (\\y -> 100 / y) seed\n";
    let module = accepts(source);
    // Without `--trap-info` the two divisions trap alike, and the lambdas are one function.
    let plain = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(definitions(&plain, "tz.fn.$lambda."), 2, "{plain}");
    let merged = llvm::deduplicate_generated_functions(&plain).expect("equal lambdas");
    assert_eq!(definitions(&merged, "tz.fn.$lambda."), 1, "{merged}");
    // With it each division reports the line and column of its own lambda.
    let sources = [tsuzuri::trap::TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let located = llvm::emit_with_trap_info(&module, options, &sources)
        .unwrap()
        .ir;
    assert_eq!(definitions(&located, "tz.fn.$lambda."), 2, "{located}");
    let after = llvm::deduplicate_generated_functions(&located).unwrap_or(located);
    assert_eq!(definitions(&after, "tz.fn.$lambda."), 2, "{after}");
}

#[test]
fn callbacks_of_equal_functions_keep_an_address_each() {
    let module = accepts(
        "@trusted\n\
         extern \"host_ptr\" def host_ptr :: FnPtr<(i64 -> i64)> -> unit\n\
         \n\
         def step :: i64 -> i64 = \\x -> x + 1\n\
         def other :: i64 -> i64 = \\x -> x + 1\n\
         \n\
         def main :: unit -> i32 = \\() ->\n    \
             host_ptr (FnPtr.of step)\n    \
             host_ptr (FnPtr.of other)\n    \
             0\n",
    );
    let ir = llvm::emit_target(&module, llvm::Entry::Console, false).unwrap();
    let merged = llvm::deduplicate_generated_functions(&ir).unwrap_or(ir);
    for name in [
        "tz.callback.Main.step(",
        "tz.callback.Main.other(",
        "tz.fn.Main.step(",
        "tz.fn.Main.other(",
    ] {
        assert_eq!(definitions(&merged, name), 1, "{name}\n{merged}");
    }
}

#[test]
fn the_build_merges_equal_generated_functions_only_where_one_module_is_optimized() {
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-pb15-merge-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("Main.tz"), EQUAL_GENERATED_FUNCTIONS).unwrap();
    let lambdas = |arguments: &[&str]| {
        let output = directory.join("out.ll");
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("build")
            .arg(&directory)
            .args(["--emit", "llvm", "--no-cache"])
            .args(arguments)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{arguments:?}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        definitions(&std::fs::read_to_string(&output).unwrap(), "tz.fn.$lambda.")
    };
    // `-O3` is the default; the size levels hand Clang one module too.
    for arguments in [&[][..], &["-O1"], &["-O2"], &["-O3"], &["-Os"], &["-Oz"]] {
        assert_eq!(lambdas(arguments), 1, "{arguments:?}");
    }
    // `-O0` is not optimized, and a build with debug information keeps the lines of each lambda (D3).
    for arguments in [&["-O0"][..], &["-g"], &["-g", "-O1"]] {
        assert_eq!(lambdas(arguments), 2, "{arguments:?}");
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn the_size_levels_keep_the_worker_attribute_until_after_the_merge() {
    // PB22: a lambda's worker that two calls name loses `alwaysinline` (`limit_worker_inlining`) and the one that a
    // single call names keeps it until the merge has compared them, so the two workers of equal bodies stay apart in
    // the paths whose emitter kept the attribute before PB22.
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-pb22-merge-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("Main.tz"),
        "export def run :: i64 -> i64 = \\seed ->\n    \
             let twice = \\x -> x\n    \
             let once = \\y -> y\n    \
             twice seed + twice (seed - 1) + once (seed - 2)\n",
    )
    .unwrap();
    let lambdas = |arguments: &[&str]| {
        let output = directory.join("out.ll");
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("build")
            .arg(&directory)
            .args(["--emit", "llvm", "--no-cache", "--no-kg"])
            .args(arguments)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{arguments:?}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let ir = std::fs::read_to_string(&output).unwrap();
        assert!(!ir.contains(" alwaysinline"), "{arguments:?}\n{ir}");
        definitions(&ir, "tz.fn.$lambda.")
    };
    for arguments in [
        &["--trap-info", "-Os"][..],
        &["--trap-info", "-Oz"],
        &["--trap-mode", "return", "-Os"],
        &["--trap-mode", "return", "-Oz"],
    ] {
        assert_eq!(lambdas(arguments), 2, "{arguments:?}");
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_text_read_in_pieces_is_merged_as_a_whole() {
    // PB30: the merge reads the functions of a long text in pieces, one for each worker of the build. Every module has
    // the lambda `x * 3 + 7` and 19 lambdas with constants of their own: the 40 copies of the first become one, and no
    // other lambda goes.
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-pb30-pieces-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let modules = 40;
    let constant = |module: usize, k: usize| 1_000_000 + module * 20 + k;
    for module in 0..modules {
        let lambdas: Vec<String> = std::iter::once("\\x -> x * 3i64u + 7i64u".to_owned())
            .chain((1..20).map(|k| format!("\\x -> x * 5i64u + {}i64u", constant(module, k))))
            .collect();
        std::fs::write(
            directory.join(format!("Module{module}.tz")),
            format!(
                "def run :: i64u -> i64u = \\seed ->\n    let fs = [{}]\n    let mut state = seed\n    for f in fs do\n        state = f state\n    state\n",
                lambdas.join(", ")
            ),
        )
        .unwrap();
    }
    let sum: Vec<String> = (0..modules)
        .map(|module| format!("    sum = sum + Module{module}.run seed"))
        .collect();
    std::fs::write(
        directory.join("Main.tz"),
        format!(
            "private def total :: i64u -> i64u = \\seed ->\n    let mut sum = 0i64u\n{}\n    sum\n\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (str (total 7i64u))\n    0\n",
            sum.join("\n")
        ),
    )
    .unwrap();
    let emit = |level: &str| {
        let output = directory.join("out.ll");
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("build")
            .arg(&directory)
            .args(["--emit", "llvm", "--no-cache", "--no-kg", level, "-o"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{level}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        std::fs::read_to_string(&output).unwrap()
    };
    let unmerged = emit("-O0");
    let merged = emit("-O3");
    // Two pieces or more on a machine of two cores: a piece is a quarter of a megabyte at least.
    assert!(merged.len() > 2 << 18, "{}", merged.len());
    let shared = "add i64 %v0, 7\n";
    assert_eq!(unmerged.matches(shared).count(), modules);
    assert_eq!(merged.matches(shared).count(), 1);
    assert_eq!(
        definitions(&merged, "tz.fn.$lambda."),
        definitions(&unmerged, "tz.fn.$lambda.") - (modules - 1)
    );
    for module in 0..modules {
        for k in 1..20 {
            let own = format!("add i64 %v0, {}\n", constant(module, k));
            assert_eq!(merged.matches(&own).count(), 1, "{own}");
        }
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn gb65_marker_constraints_entailed_structurally() {
    // A: calling List.indexed (requires Copy<(i64 * 'p)>) under Copy<'p>.
    accepts(
        r#"record Ranking<'p> { names: [|'p|] }
instance (Copy<'p>, Display<'p>) => Display<Ranking<'p>> {
    fn display r =
        let mut out = ""
        for (i, name) in List.indexed r.names do
            out = out + $"{i + 1}. {name}; "
        out
}
def main :: unit -> i32 = \() ->
    do! IO.puts $"{Ranking { names: [|10, 20|] }}"
    0
"#,
    );

    // B: superclass Copy / Send / Sync on records and tuples.
    let token_copy = "class Copy<'t> => Token<'t> { def weight :: ref 't -> i64 }\n";
    let token_send = "class Send<'t> => Token<'t> { def weight :: ref 't -> i64 }\n";
    let token_sync = "class Sync<'t> => Token<'t> { def weight :: ref 't -> i64 }\n";
    analyze_modules(&[
        ("Token.tt", token_copy),
        (
            "Main.tz",
            "record Span<'p> { first: 'p, last: 'p }\ninstance Copy<'p> => Token.Token<Span<'p>> { fn weight _s = 2 }\n",
        ),
    ])
    .unwrap();
    analyze_modules(&[
        ("Token.tt", token_copy),
        (
            "Main.tz",
            "instance Copy<'p> => Token.Token<('p * 'p)> { fn weight _s = 2 }\n",
        ),
    ])
    .unwrap();
    analyze_modules(&[
        ("Token.tt", token_send),
        (
            "Main.tz",
            "record Span<'p> { first: 'p, last: 'p }\ninstance Send<'p> => Token.Token<Span<'p>> { fn weight _s = 2 }\n",
        ),
    ])
    .unwrap();
    analyze_modules(&[
        ("Token.tt", token_sync),
        (
            "Main.tz",
            "record Span<'p> { first: 'p, last: 'p }\ninstance Sync<'p> => Token.Token<Span<'p>> { fn weight _s = 2 }\n",
        ),
    ])
    .unwrap();

    // Operator instance and default method.
    accepts(
        r#"record Path<'p> { stops: [|'p|] }
instance Copy<'p> => Mul<Path<'p>, i64, i64> {
    fn mul p _n =
        let mut total = 0i64
        for _pair in List.pairwise p.stops do
            total = total + 1
        total
}
"#,
    );
    analyze_modules(&[
        (
            "Pairs.tt",
            r#"class Copy<'t> => Pairs<'t> {
    def count :: ref 't -> i64
    fn count x =
        let mut n = 0i64
        for _p in List.pairwise [|deref x|] do
            n = n + 1
        n
}
"#,
        ),
        ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
    ])
    .unwrap();

    // Calling std helper requiring Copy on private entry type (`PriorityQueue.grow_mut`).
    accepts(
        r#"record QWrap<'p> { tag: i64, dummy: 'p }
instance Copy<'p> => Display<QWrap<'p>> {
    fn display _w =
        let mut q: PriorityQueue<'p, i64> = PriorityQueue.empty()
        PriorityQueue.grow_mut 4 (ref mut q)
        "q"
}
"#,
    );

    // Constraint propagation in mutually recursive generic functions stops at Copy<'p>.
    accepts(
        r#"record Nest<'p> { inner: 'p, tag: bool }
def rec depth<'p, const N: i64> :: Copy<'p> => own 'p -> i64 = \x ->
    if N == 0 then 0 else 1 + deeper::<'p, N> x
and deeper<'p, const N: i64> :: Copy<'p> => own 'p -> i64 = \x ->
    depth::<Nest<'p>, (N - 1)> (Nest { inner: x, tag: true })
def main :: unit -> i32 = \() ->
    do! IO.puts (depth::<bool, 3> true)
    0
"#,
    );

    // Send distinguishes Send<'p> vs (Send<'p>, Sync<'p>) for Arc, rejects Rc, accepts recursive Tree.
    analyze_modules(&[
        ("Token.tt", token_send),
        (
            "Main.tz",
            "record Hold<'p> { v: Arc<'p> }\ninstance (Send<'p>, Sync<'p>) => Token.Token<Hold<'p>> { fn weight _h = 1 }\n",
        ),
    ])
    .unwrap();
    let err = analyze_modules(&[
        ("Token.tt", token_send),
        (
            "Main.tz",
            "record Hold<'p> { v: Arc<'p> }\ninstance Send<'p> => Token.Token<Hold<'p>> { fn weight _h = 1 }\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(err.code, "E1027", "{}", err.message);
    for ctx in ["(Send<'p>, Sync<'p>)", "Send<'p>"] {
        let err = analyze_modules(&[
            ("Token.tt", token_send),
            (
                "Main.tz",
                &format!(
                    "record Hold<'p> {{ v: Rc<'p> }}\ninstance {ctx} => Token.Token<Hold<'p>> {{ fn weight _h = 1 }}\n"
                ),
            ),
        ])
        .unwrap_err();
        assert_eq!(err.code, "E1027", "{ctx}: {}", err.message);
    }
    analyze_modules(&[
        ("Token.tt", token_send),
        (
            "Main.tz",
            "union Tree<'p> = Leaf | Node of 'p * Tree<'p>\ninstance Send<'p> => Token.Token<Tree<'p>> { fn weight _t = 1 }\n",
        ),
    ])
    .unwrap();

    // Non-Copy types and missing constraints remain E1027.
    for (label, body) in [
        (
            "vec",
            "record Hold<'p> { v: Vec<'p> }\ninstance Copy<'p> => Token.Token<Hold<'p>> { fn weight _h = 1 }\n",
        ),
        (
            "drop",
            "record Hold<'p> { v: 'p }\ninstance Drop<Hold<'p>> { fn drop _h = () }\ninstance Copy<'p> => Token.Token<Hold<'p>> { fn weight _h = 1 }\n",
        ),
        (
            "recursive",
            "union Tree<'p> = Leaf | Node of 'p * Tree<'p>\ninstance Copy<'p> => Token.Token<Tree<'p>> { fn weight _t = 1 }\n",
        ),
        (
            "missing_q",
            "record Hold<'p, 'q> { v: 'p, w: 'q }\ninstance Copy<'p> => Token.Token<Hold<'p, 'q>> { fn weight _h = 1 }\n",
        ),
        (
            "no_context",
            "record Span<'p> { first: 'p, last: 'p }\ninstance Token.Token<Span<'p>> { fn weight _s = 2 }\n",
        ),
    ] {
        let err = analyze_modules(&[("Token.tt", token_copy), ("Main.tz", body)]).unwrap_err();
        assert_eq!(err.code, "E1027", "{label}: {}", err.message);
    }
}

#[test]
fn gc37_std_functions_in_user_instance_cycles_do_not_require_rec() {
    // Reproducers: Palette (Array.contains) and recursive Tree (Array.equal).
    accepts(
        r#"record Palette { colours: [i64] }
instance Eq<Palette> {
    fn rec eq left right = Array.contains left.colours[0] (ref right.colours)
    fn rec ne left right = not (Eq.eq left right)
}
def main :: unit -> i32 = \() ->
    let a = Palette { colours: [1, 2] }
    do! IO.puts $"{a == a}"
    0
"#,
    );
    accepts(
        r#"union Tree = Leaf of i64 | Node of [Tree]
instance Eq<Tree> {
    fn rec eq left right =
        match (left, right) with
        | (Leaf a, Leaf b) -> a == b
        | (Node a, Node b) -> Array.equal a b
        | _ -> false
    fn rec ne left right = not (Eq.eq left right)
}
def main :: unit -> i32 = \() ->
    let a = Node [Leaf 1, Node [Leaf 2]]
    do! IO.puts $"{a == a}"
    0
"#,
    );

    // Every std function in the GC37 table called from a `fn rec` instance.
    for (label, body) in [
        (
            "Array.contains",
            "Array.contains left.v (ref [left.v, right.v])",
        ),
        (
            "Array.index_of",
            "match Array.index_of (ref left.v) (ref [right.v]) with | Some _ -> true | None -> false",
        ),
        ("Array.equal", "Array.equal (ref [left.v]) (ref [right.v])"),
        (
            "Array.distinct",
            "(Array.distinct (ref [left.v, right.v])).length == 1",
        ),
        ("List.contains", "List.contains left.v (ref [|right.v|])"),
        (
            "Vec.contains",
            "let v = Vec.of_array [right.v]\n        Vec.contains left.v (ref v)",
        ),
        (
            "Set.contains",
            "let s = Set.singleton right.v\n        Set.contains left.v (ref s)",
        ),
        (
            "Map.has",
            "let m = Map.singleton right.v 1i64\n        Map.has left.v (ref m)",
        ),
        (
            "HashSet.contains",
            "let s = HashSet.insert right.v (HashSet.empty())\n        HashSet.contains left.v (ref s)",
        ),
        (
            "HashMap.has",
            "let m = HashMap.insert right.v 1i64 (HashMap.empty())\n        HashMap.has left.v (ref m)",
        ),
    ] {
        let src = format!(
            "record Item {{ v: i64 }} deriving (Ord, Hash)\n\
             instance Eq<Item> {{\n\
                 fn rec eq left right =\n\
                     {body}\n\
                 fn rec ne left right = not (Eq.eq left right)\n\
             }}\n\
             def main :: unit -> i32 = \\() -> 0\n"
        );
        accepts(&src);
        let _ = label;
    }

    for (label, src) in [
        (
            "Ord.lt/Array.sort",
            r#"record Key { v: i64 } deriving (Eq)
instance Ord<Key> {
    fn rec lt left right = (Array.sort (ref [deref left, deref right])).length == 2
    fn rec le left right = left.v <= right.v
    fn rec gt left right = left.v > right.v
    fn rec ge left right = left.v >= right.v
}
"#,
        ),
        (
            "Ord.gt/Array.max",
            r#"record Key { v: i64 } deriving (Eq)
instance Ord<Key> {
    fn rec lt left right = left.v < right.v
    fn rec le left right = left.v <= right.v
    fn rec gt left right = (Array.max (ref [deref left, deref right])).v > 0
    fn rec ge left right = left.v >= right.v
}
"#,
        ),
        (
            "Ord/Set.contains",
            r#"record Key { v: i64 } deriving (Eq)
instance Ord<Key> {
    fn rec lt left right =
        let s = Set.singleton (deref right)
        Set.contains (deref left) (ref s)
    fn rec le left right = left.v <= right.v
    fn rec gt left right = left.v > right.v
    fn rec ge left right = left.v >= right.v
}
"#,
        ),
        (
            "Hash/Array.distinct",
            r#"record Tag { v: i64 } deriving (Eq)
instance Hash<Tag> {
    fn rec hash x = (Array.distinct (ref [deref x])).length as i64u
}
"#,
        ),
        (
            "Hash/HashSet.contains",
            r#"record Tag { v: i64 } deriving (Eq)
instance Hash<Tag> {
    fn rec hash x =
        let s = HashSet.insert (deref x) (HashSet.empty())
        if HashSet.contains (deref x) (ref s) then 1i64u else 0i64u
}
"#,
        ),
        (
            "Display/Debug.print",
            r#"record Note { v: i64 }
instance Display<Note> {
    fn rec display x =
        Debug.print x
        "n"
}
"#,
        ),
        (
            "Display/Debug.trace",
            r#"record Note { v: i64 }
instance Display<Note> {
    fn rec display x =
        let _y = Debug.trace (deref x)
        "n"
}
"#,
        ),
        (
            "Display/IO.puts",
            r#"record Note { v: i64 }
instance Display<Note> {
    fn rec display x =
        let _ = IO.puts (deref x)
        "n"
}
"#,
        ),
    ] {
        let result = analyze_modules(&[("Main.tz", src)]);
        assert!(result.is_ok(), "{label}: {:?}", result.err());
    }

    // Missing `rec` on user instance still reports E1019 pointing at Main.tz.
    let err = analyze_modules(&[(
        "Main.tz",
        r#"record Palette { colours: [i64] }
instance Eq<Palette> {
    fn eq left right = Array.contains left.colours[0] (ref right.colours)
    fn ne left right = not (Eq.eq left right)
}
def main :: unit -> i32 = \() -> 0
"#,
    )])
    .unwrap_err();
    assert_eq!(err.code, "E1019", "{}", err.message);
    assert!(
        !err.message.contains("Array."),
        "expected user instance error, got {}",
        err.message
    );

    // A user helper with a class constraint called from an instance without `rec` still reports E1019.
    let err = analyze_modules(&[(
        "Main.tz",
        r#"def user_has :: Eq<'a> => ref 'a -> ref 'a -> bool = \a b -> Eq.eq a b
record Wrap { v: i64 }
instance Eq<Wrap> {
    fn rec eq left right = user_has left right
    fn rec ne left right = not (Eq.eq left right)
}
def main :: unit -> i32 = \() -> 0
"#,
    )])
    .unwrap_err();
    assert_eq!(err.code, "E1019", "{}", err.message);
    assert!(err.message.contains("user_has"), "{}", err.message);
}
