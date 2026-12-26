use tsuzuri::check::{CheckedModule, ModuleOrigin};
use tsuzuri::copies::{CopyCost, CopyKind, CopySite};
use tsuzuri::diagnostic::{Diagnostic, Severity, Span};
use tsuzuri::llvm;

const ARRAY: &str = "implicit copy of an array allocates and copies every element; borrow it with 'ref', or call 'Array.copy' to make the copy explicit";
const LIST: &str = "implicit copy of a list allocates and copies every element; borrow it with 'ref', or call 'List.copy' to make the copy explicit";
const AGGREGATE: &str = "implicit copy of a value that contains arrays or lists copies all of them; borrow it with 'ref', or use the value only once so that it moves";

const REUSED: &str = "let a = [1, 2, 3]\nlet b = a\nArray.len (ref a) + Array.len (ref b)";
const MOVED: &str = "let a = [1, 2, 3]\nlet b = a\nArray.len (ref b)";
const MOVED_TWICE: &str = "let a = [1, 2, 3]\nlet b = a\nlet c = b\nArray.len (ref c)";
const SCALAR: &str = "let n = 5\nlet m = n\nn + m";
const SCALAR_RECORD: &str =
    "record Point { value: i64 }\nlet p = Point { value: 1 }\nlet q = p\np.value + q.value";
const FIELD: &str = "record Bag { items: [i64] }\nlet bag = Bag { items: [1, 2] }\nlet xs = bag.items\nlet ys = bag.items\nArray.len (ref xs) + Array.len (ref ys)";
const LIST_REUSED: &str = "let a = [|1, 2, 3|]\nlet b = a\nList.len (ref a) + List.len (ref b)";
const ARGUMENT_KEPT: &str = "def total :: [i64] -> i64\nfn total values = Array.len (ref values)\nlet a = [1, 2]\ntotal a + Array.len (ref a)";
const ARGUMENT_MOVED: &str =
    "def total :: [i64] -> i64\nfn total values = Array.len (ref values)\nlet a = [1, 2]\ntotal a";
const AGGREGATE_COPY: &str = "record Bag { items: [i64] }\nlet bag = Bag { items: [1] }\nlet other = bag\nArray.len (ref bag.items) + Array.len (ref other.items)";
const DEREFERENCE: &str = "def copy_array :: ref [i64] -> [i64]\nfn copy_array values = *values\nlet a = [1, 2, 3]\nlet b = copy_array (ref a)\nArray.len (ref a) + Array.len (ref b)";
const CLOSURE: &str = "let offset = 1\nlet add = x -> x + offset\nlet f = add\nf 1 + add 2";
const SPECIALIZED: &str = "def dup :: Copy<'a> => 'a -> ('a * 'a)\nfn dup value = (value, value)\nlet a = dup [1, 2]\nlet b = dup [1.5]\n0";
const EXPLICIT: &str =
    "let a = [1, 2, 3]\nlet b = Array.copy (ref a)\nArray.len (ref a) + Array.len (ref b)";
const EXPLICIT_LIST: &str =
    "let a = [|1, 2, 3|]\nlet b = List.copy (ref a)\nList.len (ref a) + List.len (ref b)";
const BINDING: &str = "let pair = ([1, 2], 3)\nlet count = match pair with\n    | (items, n) -> Array.len (ref items) + n\nlet r = ref pair\ncount";
const ELEMENT: &str = "let rows = [[1, 2], [3]]\nlet mut total = 0\nfor row in rows do\n    let kept = row\n    total = total + Array.len (ref kept)\ntotal";
const DERIVED: &str = "record Bag { items: [i64], tags: [|i64|] } deriving (Eq, Ord, Default, Hash, Display)\nlet a = Bag { items: [1, 2], tags: [|3|] }\nlet b: Bag = Default.default()\nlet same = if a == b then 1 else 0\nlet order = if a < b then 1 else 0\nlet shown = Display.display a\nsame + order + shown.length + (Hash.hash (ref a) as i64)";
const OWNED: &str = "let items = [1, 2, 3]\nlet count = Owned.function (\\extra -> { let kept = items; Array.len (ref kept) + extra })\nOwned.call (ref count) 1";

fn module(source: &str) -> CheckedModule {
    tsuzuri::analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"))
}

fn user_sites(source: &str) -> Vec<CopySite> {
    let module = module(source);
    tsuzuri::copies::sites(&module)
        .into_iter()
        .filter(|site| module.functions[site.function].origin.module == ModuleOrigin::User)
        .collect()
}

fn copy_warnings(source: &str) -> Vec<Diagnostic> {
    tsuzuri::copies::warnings(&module(source))
}

fn text(source: &str, span: Span) -> &str {
    &source[span.start..span.end]
}

fn assert_warnings(source: &str, expected: &[(&str, &str)]) -> Vec<Diagnostic> {
    let warnings = copy_warnings(source);
    assert_eq!(warnings.len(), expected.len(), "{source}\n{warnings:?}");
    for (warning, (spelled, message)) in warnings.iter().zip(expected) {
        assert_eq!(warning.code, "W1006");
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(warning.message, *message);
        assert_eq!(text(source, warning.span), *spelled, "{source}");
    }
    warnings
}

#[test]
fn reports_array_copy_when_the_source_is_used_again() {
    let sites = user_sites(REUSED);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].kind, CopyKind::Local);
    assert_eq!(sites[0].cost, CopyCost::Length);
    assert_eq!(text(REUSED, sites[0].span), "a");
    let warnings = assert_warnings(REUSED, &[("a", ARRAY)]);
    assert_eq!(warnings[0].span.start, REUSED.find("= a").unwrap() + 2);
}

#[test]
fn does_not_report_after_a_move() {
    for source in [MOVED, MOVED_TWICE] {
        assert!(user_sites(source).is_empty(), "{source}");
        assert_warnings(source, &[]);
    }
}

#[test]
fn never_reports_copy_scalars_or_scalar_records() {
    for source in [SCALAR, SCALAR_RECORD] {
        assert!(user_sites(source).is_empty(), "{source}");
        assert_warnings(source, &[]);
    }
}

#[test]
fn reports_each_take_of_an_array_field() {
    let sites = user_sites(FIELD);
    assert_eq!(sites.len(), 2, "{sites:?}");
    assert!(sites.iter().all(|site| site.kind == CopyKind::Field));
    assert_warnings(FIELD, &[("bag.items", ARRAY), ("bag.items", ARRAY)]);
}

#[test]
fn reports_list_copy_with_the_list_message() {
    assert_warnings(LIST_REUSED, &[("a", LIST)]);
}

#[test]
fn reports_argument_copy_only_when_the_caller_keeps_the_value() {
    let warnings = assert_warnings(ARGUMENT_KEPT, &[("a", ARRAY)]);
    assert_eq!(
        warnings[0].span.start,
        ARGUMENT_KEPT.find("total a").unwrap() + 6
    );
    assert_warnings(ARGUMENT_MOVED, &[]);
}

#[test]
fn reports_aggregate_copy_with_the_aggregate_message() {
    let warnings = assert_warnings(AGGREGATE_COPY, &[("bag", AGGREGATE)]);
    assert_eq!(
        warnings[0].span.start,
        AGGREGATE_COPY.find("= bag").unwrap() + 2
    );
}

#[test]
fn reports_dereference_copy() {
    let sites = user_sites(DEREFERENCE);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].kind, CopyKind::Dereference);
    assert_eq!(text(DEREFERENCE, sites[0].span), "*values");
    assert_warnings(DEREFERENCE, &[("*values", ARRAY)]);
}

#[test]
fn closure_copies_are_listed_but_not_reported() {
    let sites = user_sites(CLOSURE);
    let start = CLOSURE.find("= add").unwrap() + 2;
    assert!(
        sites.iter().any(|site| site.cost == CopyCost::Environment
            && site.span.start == start
            && text(CLOSURE, site.span) == "add"),
        "{sites:?}"
    );
    assert!(sites.iter().all(|site| site.cost == CopyCost::Environment));
    assert_warnings(CLOSURE, &[]);
}

#[test]
fn specializations_report_one_warning_per_source_position() {
    let sites = user_sites(SPECIALIZED);
    // The first tuple element copies; its final read transfers into the second element.
    assert_eq!(sites.len(), 2, "{sites:?}");
    assert!(
        sites
            .iter()
            .all(|site| text(SPECIALIZED, site.span) == "value")
    );
    let first = SPECIALIZED.find("(value").unwrap() + 1;
    let warnings = assert_warnings(SPECIALIZED, &[("value", ARRAY)]);
    assert_eq!(warnings[0].span.start, first);
}

#[test]
fn explicit_copy_api_is_listed_in_std_but_not_reported() {
    for source in [EXPLICIT, EXPLICIT_LIST] {
        assert!(user_sites(source).is_empty(), "{source}");
        assert_warnings(source, &[]);
        let module = module(source);
        assert!(
            tsuzuri::copies::sites(&module).iter().any(|site| {
                module.functions[site.function].origin.module == ModuleOrigin::Std
                    && site.kind == CopyKind::Dereference
                    && site.cost == CopyCost::Length
            }),
            "{source}"
        );
    }
}

#[test]
fn pattern_bindings_and_loop_elements_copy_at_their_names() {
    // PR56: a read-only Copy payload binding on a stable scrutinee stays an in-place view (0 copies).
    assert!(user_sites(BINDING).is_empty(), "{BINDING}");
    assert_warnings(BINDING, &[]);
    // An owning/escaping binding still copies and reports at the pattern binding's name.
    let binding_copy = "let pair = ([1, 2], 3)\nlet count = match pair with\n    | (items, n) -> { let kept = Array.__set 0 9 items; Array.len (ref kept) + n }\nlet r = ref pair\ncount";
    let sites = user_sites(binding_copy);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].kind, CopyKind::Field);
    assert_eq!(sites[0].span.start, binding_copy.find("items,").unwrap());
    assert_warnings(binding_copy, &[("items", ARRAY)]);
    // A `let mut` scrutinee read and overwritten in the arm can neither move nor view `items`,
    // so it falls back to copying and reports at the pattern binding's name.
    let binding_mut = "record Pair { items: [i64], n: i64 }\nlet mut pair = Pair { items: [1, 2], n: 3 }\nmatch pair with\n    | { items = items, n = n } -> { let k = pair.items[0]; pair = Pair { items: [9], n: 0 }; Array.len (ref items) + n + k }";
    let sites = user_sites(binding_mut);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(
        sites[0].span.start,
        binding_mut.find("= items,").unwrap() + 2
    );
    assert_warnings(binding_mut, &[("items", ARRAY)]);
    let sites = user_sites(ELEMENT);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].span.start, ELEMENT.find("= row").unwrap() + 2);
    assert_warnings(ELEMENT, &[("row", ARRAY)]);
}

#[test]
fn last_uses_and_owned_pattern_bindings_do_not_warn() {
    for source in [
        "def f :: [i64] -> [i64] = \\xs -> if xs.length > 2 then Array.__set 0 9 xs else xs\n0",
        "def f :: [i64] -> [i64] = \\xs ->\n    let mut ys = xs\n    for i in 0 .. 3 do\n        ys = Array.__set i i ys\n    ys\n0",
        "let pair = ([1, 2], 3)\nmatch pair with\n| (items, n) -> items[0] + n",
        "match Maybe.Some [1, 2] with | Maybe.Some items -> items[0] | Maybe.None -> 0",
    ] {
        assert_warnings(source, &[]);
        llvm::emit(&module(source), llvm::Entry::Library).unwrap();
    }
    assert_warnings(
        "let xs = [1, 2]\nlet ys = Array.__set 0 9 xs\nxs[0] + ys[0]",
        &[("xs", ARRAY)],
    );
}

#[test]
fn derived_instances_and_owned_functions_follow_their_bodies() {
    assert!(user_sites(DERIVED).is_empty());
    assert_warnings(DERIVED, &[]);
    let warnings = assert_warnings(OWNED, &[("items", ARRAY)]);
    assert_eq!(warnings[0].span.start, OWNED.find("= items").unwrap() + 2);
}

#[test]
fn inventory_covers_every_emitted_clone() {
    for source in [
        REUSED,
        MOVED,
        MOVED_TWICE,
        SCALAR,
        SCALAR_RECORD,
        FIELD,
        LIST_REUSED,
        ARGUMENT_KEPT,
        ARGUMENT_MOVED,
        AGGREGATE_COPY,
        DEREFERENCE,
        CLOSURE,
        SPECIALIZED,
        EXPLICIT,
        EXPLICIT_LIST,
        BINDING,
        ELEMENT,
        DERIVED,
        OWNED,
        "record Ops { step: i64 -> i64, table: [i64] }\ndef consume :: own Ops -> i64 -> i64 = \\o n -> o.table[0] + n\ndef rec h :: own Ops -> i64 -> i64 -> i64\nfn rec h ops acc n = if n == 0 then acc else h ops (acc + 1) (n - 1)\ndef rec k :: own Ops -> i64 -> i64 -> i64\nfn rec k ops acc n = if n == 0 then acc else k ops (acc + consume ops n) (n - 1)\ndef ops_of :: i64 -> Ops = \\seed -> Ops { step: \\x -> x + seed, table: [seed, 2] }\nDebug.print (h (ops_of 1) 0 5)\nDebug.print (k (ops_of 1) 0 5)\n",
        "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\ndef rec s1 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec s1 f acc n = if n == 0 then acc else s1 f (acc + consume f n) (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s1 (adder 1) 0 5)\n",
        "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\ndef rec s2 :: i64 -> own (i64 -> i64) -> i64 -> i64\nfn rec s2 acc f n = if n == 0 then acc else s2 (acc + consume f n) f (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s2 0 (adder 1) 5)\n",
        "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\ndef rec s3 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec s3 f acc n =\n    if n == 0 then acc\n    else\n        let v = consume f n\n        s3 f (acc + v) (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s3 (adder 1) 0 5)\n",
    ] {
        let module = module(source);
        // Debug builds check every emitted clone against `copies::sites` while emitting.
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
fn cli_warn_implicit_copy_is_opt_in_deniable_and_ir_neutral() {
    use std::{
        fs,
        process::{Command, Output},
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-copy-cost-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let input = root.join("Main.tz");
    fs::write(&input, REUSED).unwrap();
    let run = |action: &str, options: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg(action)
            .arg(&input)
            .args(options)
            .output()
            .unwrap()
    };
    let output = run("check", &["--json"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("W1006"));
    let output = run("check", &["--json", "--warn", "implicit-copy"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.matches("\"code\":\"W1006\"").count(), 1, "{stderr}");
    let output = run(
        "check",
        &["--json", "--warn", "implicit-copy", "--deny-warnings"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    for (action, options) in [
        ("check", vec!["--warn"]),
        ("check", vec!["--warn", "shadowing"]),
        (
            "check",
            vec!["--warn", "implicit-copy", "--warn", "implicit-copy"],
        ),
        ("fmt", vec!["--warn", "implicit-copy"]),
    ] {
        let output = run(action, &options);
        assert_eq!(output.status.code(), Some(2), "{options:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("E2000"),
            "{output:?}"
        );
    }
    let plain = root.join("plain.ll");
    let warned = root.join("warned.ll");
    for (path, warn) in [(&plain, false), (&warned, true)] {
        let mut options = vec!["--emit", "llvm", "--no-cache", "-o", path.to_str().unwrap()];
        if warn {
            options.extend(["--warn", "implicit-copy"]);
        }
        let output = run("build", &options);
        assert!(output.status.success(), "{output:?}");
    }
    assert_eq!(fs::read(&plain).unwrap(), fs::read(&warned).unwrap());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn list_tail_handoff_omits_tail_from_copy_inventory() {
    let source = r#"
def rec handoff :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> handoff rest (acc + v)

def kept :: own [|i64|] -> ([|i64|] * i64) = \xs ->
    match xs with
    | [||] -> ([||], 0)
    | _ :: rest -> (rest, xs.length)

handoff [|1, 2, 3|] 0 + (match kept [|4, 5, 6|] with | (r, n) -> r.length + n)
"#;
    let module = tsuzuri::analyze(source).unwrap();
    let sites = tsuzuri::copies::sites(&module);
    let tail_sites: Vec<_> = sites
        .iter()
        .filter(|site| site.kind == tsuzuri::copies::CopyKind::Tail)
        .collect();
    assert_eq!(tail_sites.len(), 1, "{tail_sites:?}");
    let fn_name = &module.functions[tail_sites[0].function].name;
    assert_eq!(fn_name, "kept", "{tail_sites:?}");
}

#[test]
fn ga58_when_guard_lambda_capture_copy_is_listed_and_runs() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    const REPRO: &str = "\
def total_vec :: own Vec<i64> -> i64 = \\v ->
    let mut t = 0
    for i in 0 ..< Vec.len (ref v) do t = (t * 31 + v[i]) % 1000003
    t
def eat_vec :: own i64 -> (i64 -> i64) = \\n ->
    let v = Vec.of_array [n, n + 1, n * 2]
    \\x -> total_vec (Vec.push_owned x v)

@inline(never)
def t :: own i64 -> i64 = \\n ->
    match Some (eat_vec n) with
    | Some h2 when (Array.fold (\\(x3: i64) (y4: i64) -> (h2 y4 + x3) % 1000003) 0 [1, 2]) % 2 == 0 -> 7
    | Some _ -> n
    | None -> n
def main :: unit -> i32 = \\() ->
    Debug.print $\"{t 3}\"
    0
";
    let checked = module(REPRO);
    let h2_start = REPRO.find("Some h2").unwrap() + 5;
    let h2_end = h2_start + 2;
    let sites = tsuzuri::copies::sites(&checked);
    assert!(
        sites.iter().any(|site| {
            checked.functions[site.function].qualified_name() == "Main.t"
                && site.kind == CopyKind::Local
                && site.cost == CopyCost::Environment
                && site.span.start == h2_start
                && site.span.end == h2_end
        }),
        "missing GA58 copy site at {h2_start}..{h2_end} in Main.t: {sites:?}"
    );
    // Debug builds verify every emitted clone against `copies::sites`.
    for wasm in [false, true] {
        let ir = llvm::emit_target(&checked, llvm::Entry::Console, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&checked, llvm::Entry::Console, wasm).unwrap()
        );
    }

    let test_source = REPRO.replace(
        "def main :: unit -> i32 = \\() ->\n    Debug.print $\"{t 3}\"\n    0\n",
        "test \"ga58\" = Test.equal (ref 3i64) (ref (t 3))\n",
    );
    assert_ne!(test_source, REPRO);
    let test_module = module(&test_source);
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &test_module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(report.results.len(), 1);
            let result = &report.results[0];
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization}: {result:?}"
            );
        }
    }

    // Also run the exact `Main.tz` repro with the dev compiler binary (`tsuzuri run`),
    // confirming no `check_copy_inventory` panic and `Debug.print` output `3` on stderr at `-O0` and `-O3`.
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-ga58-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("Main.tz");
    std::fs::write(&input, REPRO).unwrap();
    for opt in ["-O0", "-O3"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", opt, "--no-cache", "--backend", "llvm"])
            .arg(&input)
            .output()
            .unwrap();
        assert!(output.status.success(), "{opt}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim(),
            "3",
            "{opt}: {output:?}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ga58_when_guard_lambda_capture_of_array_reports_w1006() {
    let source = "\
@inline(never)
def t :: own i64 -> i64 = \\n ->
    match Some [n, n + 1, n * 2] with
    | Some xs when (Array.fold (\\(acc: i64) (i: i64) -> (acc + xs[i]) % 1000003) 0 [0, 1, 2]) % 2 == 0 -> 7
    | Some _ -> n
    | None -> n
t 3
";
    let warnings = assert_warnings(source, &[("xs", ARRAY)]);
    assert_eq!(warnings[0].span.start, source.find("Some xs").unwrap() + 5);
    let checked = module(source);
    for wasm in [false, true] {
        llvm::emit_target(&checked, llvm::Entry::Library, wasm).unwrap();
    }
}

#[test]
fn gd90_self_tail_forwarded_ops_reports_only_real_copy() {
    let source = "record Ops { step: i64 -> i64, table: [i64] }\n\n\
def consume :: own Ops -> i64 -> i64 = \\o n -> o.table[0] + n\n\n\
def rec h :: own Ops -> i64 -> i64 -> i64\n\
fn rec h ops acc n = if n == 0 then acc else h ops (acc + 1) (n - 1)\n\n\
def rec k :: own Ops -> i64 -> i64 -> i64\n\
fn rec k ops acc n = if n == 0 then acc else k ops (acc + consume ops n) (n - 1)\n\n\
def ops_of :: i64 -> Ops = \\seed -> Ops { step: \\x -> x + seed, table: [seed, 2] }\n\n\
Debug.print (h (ops_of 1) 0 5)\n\
Debug.print (k (ops_of 1) 0 5)\n";
    let warnings = assert_warnings(
        source,
        &[(
            "ops",
            "implicit copy of a value that contains arrays or lists copies all of them; borrow it with 'ref', or use the value only once so that it moves",
        )],
    );
    let at = source.find("consume ops n").unwrap() + "consume ".len();
    assert_eq!(warnings[0].span.start, at);
}

#[test]
fn pr95_while_let_moves_tail_and_borrowed_nested_match_warns() {
    let loop_source = "\
def by_loop :: own [|i64|] -> i64 = \\list ->
    let mut todo = list
    let mut total = 0
    while let head :: tail = todo do
        total += head
        todo = tail
    total
Debug.print (by_loop (new [|i64|] (4, \\i -> i)))
";
    assert_warnings(loop_source, &[]);

    let second_source = "\
def second :: ref Maybe<string * [i64]> -> [i64] = \\value ->
    match value with
    | Maybe.Some pair ->
        match pair with
        | (_, numbers) -> numbers
    | Maybe.None -> []
let v = Maybe.Some (\"a\", [1, 2])
Debug.print ((second (ref v)).length + (second (ref v)).length)
";
    let warnings = assert_warnings(second_source, &[("numbers", ARRAY)]);
    assert_eq!(
        warnings[0].span.start,
        second_source.find("(_, numbers)").unwrap() + 4
    );
}

#[test]
fn gd05_single_use_before_loop_has_no_w1006() {
    let source = "\
record S { a: [i64], n: i64 }
def keep :: own [i64] -> [i64] = \\a -> a
def after :: own S -> i64 = \\s ->
    let t = keep s.a
    let mut c = 0
    for _i in 0 ..< 3 do c = c + 1
    t.length + c
Debug.print (after (S { a: [1, 2, 3], n: 0 }))
";
    assert_warnings(source, &[]);
}
