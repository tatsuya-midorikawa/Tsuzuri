//! `tzroutine { }`, the `Routine` module and the waits of the boundaries (TZ02).
use std::path::Path;
use std::process::Command;

use tsuzuri::{
    analyze, analyze_modules, formatter::format_source, llvm, parser, syntax::SourceKind,
};

fn accepts(source: &str) -> tsuzuri::check::CheckedModule {
    let module = analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(
        ir,
        llvm::emit(&module, llvm::Entry::Library).unwrap(),
        "{source}: IR is deterministic"
    );
    module
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

fn entry_debug(source: &str) -> String {
    let program = parser::parse(source).unwrap_or_else(|e| panic!("{source}\n{}", e.message));
    format!("{:?}", program.entry)
}

#[test]
fn parses_tzroutine_as_a_contextual_keyword() {
    assert!(entry_debug("tzroutine {\n    ()\n}\n").contains("Routine("));
    assert!(
        entry_debug("let n = 1\ntzroutine {\n    let m = n\n    let _k = m\n}\n")
            .contains("Routine(")
    );
    for source in [
        "let tzroutine = 1\ntzroutine + 1\n",
        "def tzroutine :: i64 -> i64 = \\x -> x\ntzroutine 1\n",
        // On the next line the brace is a block of its own, not the body of a tzroutine.
        "let tzroutine = 1\nlet x = tzroutine\n{ () }\nx\n",
    ] {
        assert!(!entry_debug(source).contains("Routine("), "{source}");
        accepts(source);
    }
    assert!(
        tsuzuri::syntax::CONTEXTUAL_KEYWORDS.contains(&"tzroutine"),
        "the word is contextual, not reserved"
    );
}

#[test]
fn formats_tzroutine() {
    let source = "tzroutine {\n    do! IO.puts \"x\"\n}\n42\n";
    let formatted = format_source("Main.tz", source, SourceKind::Code).unwrap();
    assert!(
        formatted.formatted.contains("tzroutine {\n"),
        "{}",
        formatted.formatted
    );
    let again = format_source("Main.tz", &formatted.formatted, SourceKind::Code).unwrap();
    assert_eq!(formatted.formatted, again.formatted);
    assert!(!again.changed);
}

#[test]
fn checks_the_body_and_the_captures() {
    accepts("tzroutine { () }\n0\n");
    accepts("tzroutine {\n    do! IO.puts \"x\"\n}\n0\n");
    accepts("let s = \"a\"\ntzroutine {\n    let _n = String.len (ref s)\n}\n0\n");
    accepts(
        "let shared = Arc.new (Atomic.create 0i64)\nlet mine = Arc.share (ref shared)\ntzroutine {\n    let _old = Atomic.fetch_add (Arc.get (ref mine)) 1i64\n}\nAtomic.load (Arc.get (ref shared))\n",
    );
    // A Copy capture is copied, so the outside keeps it.
    accepts("let n = 5\ntzroutine {\n    let _m = n + 1\n}\nn\n");
    // Inside the body, a borrow of the body's own values is free.
    accepts(
        "tzroutine {\n    let items = [1, 2, 3]\n    let first = ref items\n    let _n = Array.len first\n}\n0\n",
    );
    // `let` ends at a newline, and tzroutines nest.
    accepts(
        "tzroutine {\n    let a = 1\n    let b = a + 1\n    tzroutine {\n        let _c = b\n    }\n}\n0\n",
    );
    rejects("tzroutine { 1 }\n0\n", "E1003");
    rejects("let x = tzroutine { () }\nx + 1\n", "E1003");
    rejects(
        "let x = 5\nlet r = ref x\ntzroutine {\n    let _y = deref r\n}\n0\n",
        "E1013",
    );
    rejects(
        "let r = Rc.new 1\ntzroutine {\n    let _x = Rc.get (ref r)\n}\n0\n",
        "E1013",
    );
    rejects(
        "let s = \"abc\"\ntzroutine {\n    let _n = String.len (ref s)\n}\nString.len (ref s)\n",
        "E1012",
    );
    rejects("let mut n = 0\ntzroutine {\n    n = 1\n}\nn\n", "E1014");
    rejects(
        "for i in 0 ..< 3 do\n    tzroutine {\n        break\n    }\n0\n",
        "E1023",
    );
    rejects(
        "pure def f :: i64 -> i64 = \\x -> {\n    tzroutine { () };\n    x\n}\nf 1\n",
        "E1029",
    );
    rejects("const C: unit = tzroutine { () }\n0\n", "E1026");
}

fn rejects_with_kind(source: &str, code: &str, kind: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
}

/// A28: a tzroutine may capture an `Arc.share` of a function, as it may one of any other value;
/// the share holds the borrows of the function's environment, not a borrow of `shared`.
#[test]
fn a_tzroutine_captures_a_share_of_a_function() {
    accepts(
        "let shared = Arc.new (\\value -> value + 1)\nlet mine = Arc.share (ref shared)\ntzroutine {\n    let _n = Arc.strong_count (ref mine)\n}\n0\n",
    );
    accepts(
        "let shared = Arc.new (\\value -> value + 1)\nlet mine = Arc.share (ref shared)\ntzroutine {\n    let _n = (deref (Arc.get (ref mine))) 41\n}\n(deref (Arc.get (ref shared))) 1\n",
    );
    accepts(
        "let shared = Arc.new (\\value -> value + 1)\nlet weak = Arc.downgrade (ref shared)\ntzroutine {\n    let _n = Arc.weak_count (ref shared)\n}\nmatch Arc.upgrade (ref weak) with\n    | Maybe.Some strong -> (deref (Arc.get (ref strong))) 1\n    | Maybe.None -> 0\n",
    );
    const BORROWING: &str = "let text = \"abc\"\nlet borrowed = ref text\nlet shared = Arc.new (\\() -> String.len borrowed)\n";
    for capture in [
        "let mine = Arc.share (ref shared)\ntzroutine {\n    let _n = Arc.strong_count (ref mine)\n}\n0\n",
        "tzroutine {\n    let _n = Arc.strong_count (ref shared)\n}\n0\n",
        "let h = deref (Arc.get (ref shared))\ntzroutine {\n    let _n = h ()\n}\n0\n",
        "let weak = Arc.downgrade (ref shared)\ntzroutine {\n    let _strong = Arc.upgrade (ref weak)\n}\n0\n",
    ] {
        rejects_with_kind(
            &format!("{BORROWING}{capture}"),
            "E1013",
            "task_capture_retains_borrow",
        );
    }
    // A28 review: a share of a borrowing function made through a borrow of the owner, and the
    // pipeline form, still hold the environment's borrow (not a move of a reborrowed value).
    for capture in [
        "let r = ref shared\nlet mine = Arc.share r\ntzroutine {\n    let _n = Arc.strong_count (ref mine)\n}\n0\n",
        "let mine = ref shared |> Arc.share\ntzroutine {\n    let _n = Arc.strong_count (ref mine)\n}\n0\n",
    ] {
        rejects_with_kind(
            &format!("{BORROWING}{capture}"),
            "E1013",
            "task_capture_retains_borrow",
        );
    }
    accepts(
        "let shared = Arc.new (\\value -> value + 1)\nlet mine = ref shared |> Arc.share\ntzroutine {\n    let _n = Arc.strong_count (ref mine)\n}\n0\n",
    );
    // A user function that copies a function value out of a reference keeps the borrow.
    rejects_with_kind(
        "def copy_out :: ref (unit -> i64) -> (unit -> i64)\nfn copy_out f = deref f\nlet text = \"abc\"\nlet borrowed = ref text\nlet g = \\() -> String.len borrowed\nlet h = copy_out (ref g)\ntzroutine {\n    let _n = h ()\n}\n0\n",
        "E1013",
        "task_capture_retains_borrow",
    );
}

#[test]
fn tzroutine_module_functions() {
    accepts("Routine.yield ()\n0\n");
    accepts(
        "let n = Routine.count ()\nlet p = Routine.max_procs ()\nlet c = Routine.cpu_count ()\nn + p + c\n",
    );
    accepts("Routine.go (Owned.function (\\() -> ()))\n0\n");
    accepts("Routine.go (Owned.function (\\() -> {\n    do! IO.puts \"go\"\n}))\n0\n");
    accepts("let f: unit -> unit = Routine.yield\nf ()\n0\n");
    accepts(
        "let spawn: Owned.Function<unit, unit> -> unit = Routine.go\nspawn (Owned.function (\\() -> ()))\n0\n",
    );
    // Routine.go takes an owned function, not a plain function value.
    rejects("Routine.go (\\() -> ())\n0\n", "E1005");
    rejects(
        "pure def f :: unit -> i64 = \\() -> Routine.count ()\nf ()\n",
        "E1029",
    );
    let error = analyze_modules(&[("Main.tz", "0\n"), ("Routine.tz", "def x :: i64 = 1\n")])
        .expect_err("Routine is a reserved module name");
    assert_eq!(error.code, "E1011", "{}", error.message);
}

/// The message of `owned_function_captures_reference` for an argument of `Owned.function` that is
/// not a lambda (A30 D2).
const HOLDS_A_BORROW: &str =
    "an owned function captures only owned values; this function value holds a borrow";

/// Asserts that `source` is rejected because `Owned.function` gets a function value that holds a
/// borrow: the code, kind and message of A30 D2, a note at the borrow and a help that names
/// `own Owned.Function<…>`.
fn rejects_a_borrowing_owned_function(source: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1013", "{source}\n{}", error.message);
    assert_eq!(
        error.kind,
        Some("owned_function_captures_reference"),
        "{source}\n{}",
        error.message
    );
    assert_eq!(error.message, HOLDS_A_BORROW, "{source}");
    assert!(!error.related.is_empty(), "{source}: a note at the borrow");
    assert!(
        error
            .help
            .as_deref()
            .is_some_and(|help| help.contains("own Owned.Function<")),
        "{source}\n{:?}",
        error.help
    );
}

/// The head of a function that borrows a string it owns and makes `g`, a function value that
/// captures the borrow (A30).
const BORROWING_G: &str = "def spawn :: i64 -> unit\nfn spawn count =\n    let text = String.repeat count (ref \"abcdefgh\")\n    let borrowed = ref text\n    let g: unit -> unit = \\() -> {\n        do! IO.puts $\"{String.len borrowed} {borrowed}\"\n    }\n";

#[test]
fn an_owned_function_from_a_function_value_holds_no_borrow() {
    // The repro of A30: the tzroutine would read `text` after `spawn` freed it.
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    Routine.go (Owned.function g)\n\nspawn 4\n0\n"
    ));
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    let group = WaitGroup.create ()\n    WaitGroup.go (ref group) (Owned.function g)\n    WaitGroup.wait (ref group)\n\nspawn 4\n0\n"
    ));
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    let root = Context.background ()\n    let ctx = Context.with_cancel root\n    let _after = Context.after_func ctx (Owned.function g)\n    ()\n\nspawn 4\n0\n"
    ));
    rejects_a_borrowing_owned_function(
        "def spawn :: i64 -> unit\nfn spawn count =\n    let text = String.repeat count (ref \"abcdefgh\")\n    let borrowed = ref text\n    let group: ErrGroup<string> = ErrGroup.create ()\n    let g: unit -> Result<unit, string> = \\() ->\n        if String.len borrowed == 3 then Result.Error \"three\" else Result.Ok ()\n    ErrGroup.go group (Owned.function g)\n\nspawn 4\n0\n",
    );
    // Made and never used: the check is where the owned function is made.
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    let _owned = Owned.function g\n    ()\n\nspawn 4\n0\n"
    ));
    // A parameter may hold a borrow of its caller's values.
    rejects_a_borrowing_owned_function(
        "def spawn :: (unit -> unit) -> unit\nfn spawn f = Routine.go (Owned.function f)\n\nspawn (\\() -> ())\n0\n",
    );
    // A partial application that keeps a reference.
    rejects_a_borrowing_owned_function(
        "def show :: ref string -> unit -> unit = \\text _u -> {\n    do! IO.puts $\"{text}\"\n}\n\ndef spawn :: i64 -> unit\nfn spawn count =\n    let text = String.repeat count (ref \"abcdefgh\")\n    Routine.go (Owned.function (show (ref text)))\n\nspawn 4\n0\n",
    );
    // Through a pipeline.
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    Routine.go (g |> Owned.function)\n\nspawn 4\n0\n"
    ));
    // Through the generated local of `do!` (Copilot's review of #94): only the parameters of the
    // generated function that applies the builtin pass on their callers' values unchecked.
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    do! IO.pure g |> Owned.function |> Routine.go\n\nspawn 4\n0\n"
    ));
    // A lambda written as the argument that captures `g`: its environment holds `g`'s borrow.
    let error = analyze(&format!(
        "{BORROWING_G}    Routine.go (Owned.function (\\() -> g ()))\n\nspawn 4\n0\n"
    ))
    .expect_err("the owned lambda captures a borrowing function value");
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert_eq!(error.kind, Some("owned_function_captures_reference"));
    assert_eq!(
        error.message,
        "an owned function captures only owned values; a captured value holds a borrow"
    );
    // `Owned.function` as a value would hide its argument from the check.
    let error = analyze(&format!(
        "{BORROWING_G}    let make = Owned.function\n    Routine.go (make g)\n\nspawn 4\n0\n"
    ))
    .expect_err("Owned.function must be applied directly");
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert_eq!(error.kind, Some("must_apply_directly"), "{}", error.message);

    // A named function, and function values that capture only owned values, stay owned.
    accepts(
        "def hello :: unit -> unit = \\() -> {\n    do! IO.puts \"hello\"\n}\nRoutine.go (Owned.function hello)\n0\n",
    );
    accepts(
        "def spawn :: i64 -> unit\nfn spawn count =\n    let text = String.repeat count (ref \"abcdefgh\")\n    let g: unit -> unit = \\() -> {\n        do! IO.puts $\"{String.len (ref text)} {text}\"\n    }\n    Routine.go (Owned.function g)\n\nspawn 4\n0\n",
    );
    accepts(
        "record Job { name: string, size: i64 }\ndef spawn :: i64 -> unit\nfn spawn size =\n    let job = Job { name: \"job\", size: size }\n    let g: unit -> unit = \\() -> {\n        do! IO.puts $\"{job.name} {job.size}\"\n    }\n    Routine.go (g |> Owned.function)\n\nspawn 4\n0\n",
    );
    // A function that makes a function from owned values.
    accepts(
        "def printer :: string -> unit -> unit = \\text _u -> {\n    do! IO.puts $\"{text}\"\n}\nRoutine.go (Owned.function (printer \"owned\"))\n0\n",
    );
    // An owned function parameter is passed on as it is (the example of routine.md).
    accepts(
        "def spawn :: own Owned.Function<unit, unit> -> unit = \\work -> Routine.go work\n\nspawn (Owned.function (\\() -> {\n    do! IO.puts \"hello from Routine.go\"\n}))\n0\n",
    );
    // An owned function holds no borrow, so an owned lambda (as in `ErrGroup.start`) or a
    // tzroutine body may capture an owned function parameter.
    accepts(
        "def twice :: own Owned.Function<unit, unit> -> unit\nfn twice work =\n    Routine.go (Owned.function (\\() -> {\n        Owned.call (ref work) ();\n        Owned.call (ref work) ()\n    }))\n\ntwice (Owned.function (\\() -> ()))\n0\n",
    );
    accepts(
        "def later :: own Owned.Function<unit, unit> -> unit\nfn later work =\n    tzroutine {\n        Owned.call (ref work) ()\n    }\n\nlater (Owned.function (\\() -> ()))\n0\n",
    );
    // A borrow of an owned function is still a borrow.
    rejects(
        "def later :: ref Owned.Function<unit, unit> -> unit\nfn later work =\n    let g: unit -> unit = \\() -> Owned.call work ()\n    Routine.go (Owned.function g)\n\nlet owned = Owned.function (\\() -> ())\nlater (ref owned)\n0\n",
        "E1013",
    );
    // A parameter that holds owned functions only in its fields, elements or payloads lends its
    // caller's nothing either (Copilot's review of #94).
    accepts(
        "record Job { name: string, work: Owned.Function<unit, unit> }\ndef start :: own Job -> unit\nfn start job =\n    Routine.go (Owned.function (\\() -> Owned.call (ref job.work) ()))\n\nstart (Job { name: \"job\", work: Owned.function (\\() -> ()) })\n0\n",
    );
    accepts(
        "def start :: own [Owned.Function<unit, unit>] -> unit\nfn start jobs =\n    Routine.go (Owned.function (\\() -> Owned.call (ref jobs[0]) ()))\n\nstart [Owned.function (\\() -> ())]\n0\n",
    );
    // A field that is a plain function value may still hold its caller's borrow.
    let error = analyze(
        "record Task { name: string, work: unit -> unit }\ndef start :: own Task -> unit\nfn start task =\n    Routine.go (Owned.function (\\() -> task.work ()))\n\nstart (Task { name: \"task\", work: \\() -> () })\n0\n",
    )
    .expect_err("a plain function field may hold the caller's borrow");
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert_eq!(error.kind, Some("owned_function_captures_reference"));
    assert_eq!(
        error.message,
        "an owned function captures only owned values; a captured value holds a borrow"
    );
}

#[test]
fn an_owned_lambda_in_a_generic_instance_reports_its_capture() {
    // A30: the lambda written as the argument is lifted before the body of `later` is checked for
    // the instance with `'t = unit -> unit`, and its capture `x` holds the caller's borrow.
    let error = analyze(&format!(
        "def later :: (Send<'t>, Copy<'t>) => own 't -> own Channel<'t> -> unit\nfn later x ch = Routine.go (Owned.function (\\() -> Channel.send ch x))\n\n{BORROWING_G}    let ch: Channel<unit -> unit> = Channel.make 1\n    later g ch\n\nspawn 4\n0\n"
    ))
    .expect_err("the owned lambda captures a borrowing function value");
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert_eq!(error.kind, Some("owned_function_captures_reference"));
    assert_eq!(
        error.message,
        "an owned function captures only owned values; a captured value holds a borrow"
    );
    // A lambda piped into `Owned.function` is an ordinary lambda, lifted the same way; the message
    // follows the source form, as it does outside a generic body.
    let piped = "def later :: (Send<'t>, Copy<'t>) => own 't -> unit\nfn later x = Routine.go ((\\() -> { let _y = x; () }) |> Owned.function)\n\n";
    let error = analyze(&format!("{piped}{BORROWING_G}    later g\n\nspawn 4\n0\n"))
        .expect_err("the piped lambda captures a borrowing function value");
    assert_eq!(error.code, "E1013", "{}", error.message);
    assert_eq!(error.kind, Some("owned_function_captures_reference"));
    assert_eq!(
        error.message,
        "an owned function captures only owned values; a captured value holds a borrow"
    );
    // The same instance with a value that holds no borrow is accepted.
    accepts(&format!("{piped}later 3\n0\n"));
    // A `let rec` function is a function value, not a lambda written in place, also when it is
    // lifted.
    rejects_a_borrowing_owned_function(&format!(
        "{BORROWING_G}    let rec h: unit -> unit = \\() -> g ()\n    Routine.go (Owned.function h)\n\nspawn 4\n0\n"
    ));
}

#[test]
fn the_result_of_owned_call_borrows_only_its_input() {
    // A30: an owned function holds no borrow and its body cannot return one of its environment, so
    // the result of `Owned.call (ref factory) ()` does not borrow `factory`.
    let factory = "def make :: own Owned.Function<unit, unit -> unit> -> unit\nfn make factory =\n    let f = Owned.call (ref factory) ()\n    Routine.go (Owned.function f)\n\ndef hello :: unit -> unit = \\() -> {\n    do! IO.puts \"hello\"\n}\n\nmake (Owned.function (\\() -> hello))\n0\n";
    accepts(factory);
    accepts(&factory.replace(
        "Owned.call (ref factory) ()",
        "() |> Owned.call (ref factory)",
    ));
    // A function that the owned function returns and that captures a copy outlives the owned
    // function.
    accepts(
        "let text = String.repeat 4 (ref \"abcdefgh\")\nlet f = Owned.function (\\() -> {\n    let n = String.len (ref text);\n    \\() -> n\n})\nlet r = Owned.call (ref f) ()\nOwned.drop f\nr ()\n",
    );
    // What the input lends still flows into the result: `f` is the caller's, so only `text` can
    // keep the result from leaving `keep`.
    rejects(
        "def keep :: ref Owned.Function<ref string, ref string> -> ref string = \\f ->\n    let text = String.repeat 4 (ref \"abcdefgh\")\n    Owned.call f (ref text)\n\nlet f = Owned.function (\\(s: ref string) -> s)\nString.len (keep (ref f))\n",
        "E1013",
    );
    accepts(
        "def keep :: ref Owned.Function<ref string, ref string> -> ref string -> ref string = \\f s ->\n    Owned.call f s\n\nlet f = Owned.function (\\(s: ref string) -> s)\nlet t = \"abc\"\nString.len (keep (ref f) (ref t))\n",
    );
    // `Owned.call (ref f)` alone is a function that borrows `f`.
    rejects(
        "def keep :: unit -> (unit -> i64) = \\() ->\n    let f = Owned.function (\\() -> 3)\n    Owned.call (ref f)\n\nkeep () ()\n",
        "E1013",
    );
    // The body of an owned function cannot return a borrow of its environment, directly, in a
    // value or through a function, nor move a capture into a function that it returns.
    for body in [
        "ref text",
        "[ref text]",
        "Maybe.Some (ref text)",
        "(ref text, 1)",
        "{\n    let b = ref text;\n    let g: unit -> i64 = \\() -> String.len b;\n    g\n}",
        "\\() -> String.len (ref text)",
    ] {
        let source = format!(
            "let text = String.repeat 4 (ref \"abcdefgh\")\nlet f = Owned.function (\\() -> {body})\nlet r = Owned.call (ref f) ()\nOwned.drop f\nr\n"
        );
        let error = analyze(&source).expect_err(&source);
        assert!(
            matches!(error.code, "E1012" | "E1013"),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
    }
}

#[test]
fn emits_a_spawn_and_declares_the_runtime_once() {
    let module = accepts(
        "let shared = Arc.new (Atomic.create 0i64)\nfor _i in 0 ..< 3 do\n    let mine = Arc.share (ref shared)\n    tzroutine {\n        let _old = Atomic.fetch_add (Arc.get (ref mine)) 1i64\n    }\nRoutine.go (Owned.function (\\() -> ()))\nRoutine.yield ()\nRoutine.count () + Routine.max_procs () + Routine.cpu_count ()\n",
    );
    assert!(llvm::spawns(&module));
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = llvm::emit(&module, entry).unwrap();
        assert!(
            ir.contains("call void @tsuzuri_tz_spawn_sized(ptr @tz.tzroutine.start.$once."),
            "{ir}"
        );
        assert!(
            ir.contains("define internal void @tz.tzroutine.start.$once."),
            "{ir}"
        );
        assert!(
            ir.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.owned, ptr"),
            "{ir}"
        );
        for declaration in [
            "declare void @tsuzuri_tz_spawn_sized(ptr, ptr, i64)",
            "declare void @tsuzuri_tz_go(ptr, ptr)",
            "declare void @tsuzuri_tz_yield()",
            "declare i64 @tsuzuri_tz_count()",
            "declare i64 @tsuzuri_tz_max_procs()",
            "declare i64 @tsuzuri_tz_cpu_count()",
        ] {
            assert_eq!(ir.matches(declaration).count(), 1, "{declaration}\n{ir}");
        }
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
    }
}

/// The definition of `@name` in the IR, from its `define` line to its closing brace.
fn definition<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .lines()
        .position(|line| line.starts_with("define ") && line.contains(&format!("@{name}(")))
        .unwrap_or_else(|| panic!("no @{name} in\n{ir}"));
    let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
    let rest = &ir[offset..];
    &rest[..rest.find("\n}\n").map_or(rest.len(), |end| end + 2)]
}

fn assert_wrapped(function: &str) {
    assert_eq!(
        function
            .matches("call ptr @tsuzuri_tz_scope_enter()")
            .count(),
        1,
        "{function}"
    );
    let returns = function
        .lines()
        .filter(|line| line.trim_start().starts_with("ret "))
        .count();
    assert!(returns > 0, "{function}");
    assert_eq!(
        function
            .matches("call void @tsuzuri_tz_boundary_leave(ptr %tz.scope)")
            .count(),
        returns,
        "{function}"
    );
}

#[test]
fn wraps_every_boundary() {
    let source = "export def f :: i64 -> i64\nfn f n =\n    tzroutine { () }\n    n + 1\n\ntest \"spawns\" =\n    tzroutine { () }\n    assert (1 == 1)\n\ntzroutine { () }\n42\n";
    let module = accepts(source);
    let library = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_wrapped(definition(&library, "tz_f"));
    let console = llvm::emit(&module, llvm::Entry::Console).unwrap();
    let main = definition(&console, "main");
    assert_wrapped(main);
    // The result is printed after the wait.
    let leave = main.find("@tsuzuri_tz_boundary_leave").unwrap();
    assert!(main.find("@tz.fn.").unwrap() < leave, "{main}");
    let tests = llvm::emit(&module, llvm::Entry::TestRunner).unwrap();
    assert_wrapped(definition(&tests, "tsuzuri_test_run"));
    // A def main and an IO entry wait too: @main waits for a def main, @tsuzuri_main for IO.
    let def_main = accepts("def main :: unit -> i32 = \\() ->\n    tzroutine { () }\n    0\n");
    assert_wrapped(definition(
        &llvm::emit(&def_main, llvm::Entry::Console).unwrap(),
        "main",
    ));
    assert_wrapped(definition(
        &llvm::emit(&def_main, llvm::Entry::Library).unwrap(),
        "tsuzuri_main",
    ));
}

#[test]
fn probes_the_stack_only_when_the_program_spawns() {
    // A frame can be larger than a tzroutine's guard: every function of a spawning program probes
    // its frame, and no other program changes.
    let spawning = accepts("tzroutine { () }\n0\n");
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = llvm::emit(&spawning, entry).unwrap();
        let defines: Vec<&str> = ir
            .lines()
            .filter(|line| line.starts_with("define "))
            .collect();
        assert!(!defines.is_empty());
        // Windows probes with __chkstk itself
        for define in defines {
            assert_eq!(
                define.contains(" \"probe-stack\"=\"inline-asm\" "),
                !cfg!(windows),
                "{define}"
            );
        }
    }
    let plain = accepts("Routine.yield ()\n0\n");
    assert!(
        !llvm::emit(&plain, llvm::Entry::Console)
            .unwrap()
            .contains("probe-stack")
    );
    // The entry block's allocas come before its calls: inlining a call would otherwise move an
    // alloca out of the entry block, and a probed dynamic alloca can be misaligned on AArch64
    // (Apple clang 21 Darwin lowering, GA25).
    let mut failed = Vec::new();
    for (name, source) in ga25_console_programs() {
        let module = accepts(source);
        let console = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(
            console,
            llvm::emit(&module, llvm::Entry::Console).unwrap(),
            "{name}: console IR is deterministic"
        );
        let main = definition(&console, "main");
        if let Err(reason) = check_entry_allocas_before_calls(name, main, true) {
            failed.push(reason);
        }
    }
    assert!(
        failed.is_empty(),
        "{} program(s) failed:\n{}",
        failed.len(),
        failed.join("\n---\n")
    );
}

fn ga25_console_programs() -> [(&'static str, &'static str); 17] {
    [
        ("tzroutine_i64", "tzroutine { () }\n42\n"),
        (
            "parallel_i64",
            "let t = Parallel.init 3 (\\i -> i)\nArray.sum t\n",
        ),
        (
            "parallel_i32",
            "let t = Parallel.init 3 (\\i -> i)\n(Array.sum t) as i32\n",
        ),
        (
            "parallel_i128",
            "let t = Parallel.init 3 (\\i -> i)\n(Array.sum t) as i128\n",
        ),
        (
            "parallel_char",
            "let t = Parallel.init 3 (\\i -> i)\nif Array.sum t > 0 then 'y' else 'n'\n",
        ),
        (
            "parallel_f64",
            "let t = Parallel.init 3 (\\i -> (i + 1) as f64)\nArray.sum t\n",
        ),
        (
            "parallel_f32",
            "let t = Parallel.init 3 (\\i -> (i + 1) as f32)\nArray.sum t\n",
        ),
        (
            "p4_unused_spawn",
            "def helper :: unit -> i64 = \\() ->\n    tzroutine { () }\n    0\n\nlet mut n = 27\nlet mut steps = 0\nwhile n != 1 do\n    n = if n % 2 == 0 then n / 2 else 3 * n + 1\n    steps = steps + 1\nsteps\n",
        ),
        (
            "p6_unused_parallel",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\nlet mut n = 27\nlet mut steps = 0\nwhile n != 1 do\n    n = if n % 2 == 0 then n / 2 else 3 * n + 1\n    steps = steps + 1\nsteps\n",
        ),
        (
            "p6_utf8char",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\nu8'y'\n",
        ),
        (
            "p6_string_sso",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\n\"abc\"\n",
        ),
        (
            "p6_d64",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\n1.5m\n",
        ),
        (
            "p6_fix64",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\n12.50fx\n",
        ),
        (
            "p6_r64",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\n0.1r\n",
        ),
        (
            "def_main_args_and_env",
            "def main :: Array<string> -> i32 = \\args ->\n    let! all = Env.args ()\n    do! IO.puts (Result.is_ok (&all))\n    args.length as i32\n",
        ),
        (
            "def_main_args_env_spawn",
            "def main :: Array<string> -> i32 = \\args ->\n    tzroutine { () }\n    let! all = Env.args ()\n    do! IO.puts (Result.is_ok (&all))\n    args.length as i32\n",
        ),
        (
            "p5_no_concurrency",
            "let mut n = 27\nlet mut steps = 0\nwhile n != 1 do\n    n = if n % 2 == 0 then n / 2 else 3 * n + 1\n    steps = steps + 1\nsteps\n",
        ),
    ]
}

fn is_constant_alloca(trimmed: &str) -> bool {
    trimmed.split_once(" = ").is_some_and(|(_, value)| {
        value.starts_with("alloca ") && !value.contains(", i32 %") && !value.contains(", i64 %")
    })
}

fn is_non_debug_call(trimmed: &str) -> bool {
    let is_call = trimmed.starts_with("call ")
        || trimmed.starts_with("tail call ")
        || trimmed.starts_with("musttail call ")
        || trimmed.starts_with("notail call ")
        || trimmed.starts_with("invoke ")
        || trimmed.contains(" = call ")
        || trimmed.contains(" = tail call ")
        || trimmed.contains(" = musttail call ")
        || trimmed.contains(" = notail call ")
        || trimmed.contains(" = invoke ");
    is_call && !trimmed.contains("@llvm.dbg.")
}

fn check_entry_allocas_before_calls(
    label: &str,
    function: &str,
    require_alloca: bool,
) -> Result<(), String> {
    let mut lines = function.lines();
    let header = lines
        .next()
        .ok_or_else(|| format!("{label}: missing header"))?;
    if !header.starts_with("define ") {
        return Err(format!("{label}: {header}"));
    }
    let mut in_entry = true;
    let mut saw_entry_body = false;
    let mut saw_call = false;
    let mut saw_alloca = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if trimmed == "}" {
            break;
        }
        let no_comment = line.split(';').next().unwrap_or_default().trim_end();
        let is_label = !no_comment.starts_with([' ', '\t']) && no_comment.ends_with(':');
        if is_label {
            if saw_entry_body {
                in_entry = false;
            } else {
                saw_entry_body = true;
            }
            continue;
        }
        saw_entry_body = true;
        if is_constant_alloca(trimmed) {
            if !in_entry {
                return Err(format!(
                    "{label}: constant alloca outside entry block: {trimmed}"
                ));
            }
            if saw_call {
                return Err(format!(
                    "{label}: constant alloca after call in entry block: {trimmed}"
                ));
            }
            saw_alloca = true;
        } else if in_entry && is_non_debug_call(trimmed) {
            saw_call = true;
        }
        if in_entry
            && ["br ", "ret", "switch ", "unreachable", "indirectbr "]
                .iter()
                .any(|end| trimmed.starts_with(end))
        {
            in_entry = false;
        }
    }
    if require_alloca {
        if !saw_alloca {
            return Err(format!("{label}: expected an alloca"));
        }
        if !saw_call {
            return Err(format!("{label}: expected a call"));
        }
    }
    Ok(())
}

fn assert_entry_allocas_before_calls(label: &str, function: &str, require_alloca: bool) {
    if let Err(err) = check_entry_allocas_before_calls(label, function, require_alloca) {
        panic!("{err}\n{function}");
    }
}

#[test]
fn every_defined_function_places_constant_allocas_before_calls_in_entry() {
    let _linux = cfg!(windows).then(|| {
        tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
            tsuzuri::target::Triple::X86_64LinuxGnu,
        )))
    });
    for (name, source) in ga25_console_programs() {
        let module = accepts(source);
        for entry in [llvm::Entry::Console, llvm::Entry::Library] {
            for debug_output in [false, true] {
                let options = llvm::EmitOptions {
                    entry,
                    wasm: false,
                    wasm_simd128: false,
                    debug_output,
                    runtime_objects: false,
                    allocator: llvm::Allocator::System,
                    f16: llvm::F16Path::Soft,
                };
                let ir = llvm::emit_with_options(&module, options).unwrap();
                if !debug_output {
                    assert_eq!(
                        ir,
                        llvm::emit_with_options(&module, options).unwrap(),
                        "{name} ({entry:?}): IR is deterministic"
                    );
                }
                let mut rest = ir.as_str();
                let mut count = 0usize;
                while let Some(pos) = rest.find("\ndefine ").or_else(|| {
                    if rest.starts_with("define ") {
                        Some(0)
                    } else {
                        None
                    }
                }) {
                    let start = if rest[pos..].starts_with('\n') {
                        pos + 1
                    } else {
                        pos
                    };
                    let slice = &rest[start..];
                    let end = slice
                        .find("\n}\n")
                        .map(|i| i + 2)
                        .or_else(|| slice.find("\n}").map(|i| i + 2))
                        .unwrap_or(slice.len());
                    let func = &slice[..end];
                    let header = func.lines().next().unwrap_or("");
                    assert_entry_allocas_before_calls(
                        &format!("{name} ({entry:?}, dbg={debug_output}): {header}"),
                        func,
                        false,
                    );
                    count += 1;
                    rest = &slice[end..];
                }
                assert!(count > 0, "{name}: expected at least one define");
            }
        }
    }
}

/// The native IR of `module`.
fn emit_native_entry(module: &tsuzuri::check::CheckedModule, entry: llvm::Entry) -> String {
    let options = llvm::EmitOptions {
        entry,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let ir = llvm::emit_with_options(module, options).unwrap();
    assert_eq!(
        ir,
        llvm::emit_with_options(module, options).unwrap(),
        "IR is deterministic"
    );
    ir
}

#[test]
fn runtime_pieces_start_on_lines_of_their_own() {
    // TZ15: the emitter joins the runtime pieces as they are. In the grammar of the IR, a function
    // ends at its closing brace, and what follows it (a `define`, a global, a comment) is a top-level
    // entity of its own; the passes that read the IR line by line take a line that starts with
    // `define ` for a function's header and a line that is `}` for its end. So no line may continue
    // after a closing brace, every header is a line that starts with `define `, and every header of
    // a spawning program probes its frame (TZ02; Windows probes with __chkstk itself). In this native
    // IR, the poll of TZ10 and the trap report are added after the probes, so they are the only
    // headers without one (a wasm32 module and a native executable add others after the probes).
    fn assert_lines(ir: &str, header: Option<&str>) {
        let continued: Vec<&str> = ir
            .lines()
            .filter(|line| line.starts_with('}') && line.len() > 1)
            .collect();
        assert!(continued.is_empty(), "{continued:#?}");
        let defines: Vec<&str> = ir.lines().filter(|line| line.contains("define ")).collect();
        assert!(!defines.is_empty());
        for define in &defines {
            assert!(define.starts_with("define "), "{define}");
            if define.contains("@tz.preempt.poll(") || define.contains("@tz.trap.") {
                continue;
            }
            assert_eq!(
                define.contains(" \"probe-stack\"=\"inline-asm\" "),
                !cfg!(windows),
                "{define}"
            );
        }
        if let Some(header) = header {
            assert!(
                defines.iter().any(|define| define.contains(header)),
                "no {header} header"
            );
        }
    }
    // A spawning program that shows a Char: `@tz.string.copy` is defined on a line of its own.
    let shown = accepts(
        "def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\ndo! IO.puts (str 'x')\ngo 41\n",
    );
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = emit_native_entry(&shown, entry);
        assert_lines(&ir, Some("@tz.string.copy("));
    }
    // A loop of a spawning program checks for preemption only when a call in it reaches a function
    // that may wait or run long (TZ10). Everything that this loop reaches is a light function of
    // the runtime or an allocation: there is no check, and so no poll at all.
    let counted = accepts(
        "def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\ndef count :: i64 -> i64\nfn count n =\n    let mut total = 0\n    for _ in 0 ..< n do\n        total = total + String.len (str 'x')\n    total\ngo (count 1000)\n",
    );
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = emit_native_entry(&counted, entry);
        assert_lines(&ir, Some("@tz.string.copy("));
        assert!(!ir.contains("@tz.preempt.poll"), "{ir}");
    }
    // The same loop over the text of integers, in a program that also prints with `Debug`.
    let debugged = accepts(
        "def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\ndef count :: i64 -> i64\nfn count n =\n    let mut total = 0\n    for i in 0 ..< n do\n        total = total + String.len (str i)\n    total\nDebug.print (ref 1)\ngo (count 1000)\n",
    );
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = emit_native_entry(&debugged, entry);
        assert_lines(&ir, None);
        assert!(!ir.contains("@tz.preempt.poll"), "{ir}");
    }
}

#[test]
fn scope_children_are_waited_for_with_their_tzroutines() {
    // TZ02 made the function that a pool worker ran (a child of Task.scope) a boundary of its own. A
    // child of Routine.scope is a tzroutine of the scope (TZ11): tsuzuri_tz_scope_run returns after
    // every child and every tzroutine that they spawned (run in tests/tzroutine.mjs), so the child's
    // function is called as it is, and the status of the wait is checked.
    let module = accepts(
        "let counter = Arc.new (Atomic.create 0i64)\nlet _seen = Routine.scope (ref counter) 4 (\\shared index -> {\n    let mine = Arc.share shared;\n    tzroutine {\n        let _n = Atomic.fetch_add (Arc.get (ref mine)) 1i64\n    };\n    index\n})\n0\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    let call = ir
        .lines()
        .find(|line| line.contains("@tsuzuri_tz_scope_run(ptr @"))
        .unwrap_or_else(|| panic!("{ir}"));
    let callback: String = call[call.find("(ptr @").unwrap() + 6..]
        .chars()
        .take_while(|c| !matches!(c, ',' | ')' | ' '))
        .collect();
    let child = definition(&ir, &callback);
    assert!(!child.contains("@tsuzuri_tz_scope_enter"), "{child}");
    assert!(!ir.contains("tsuzuri_task_parallel"), "{ir}");
}

#[test]
fn a_tzroutine_may_yield_inside_a_mutex() {
    // TZ06: a program that spawns takes the runtime's lock, which belongs to the G, so a tzroutine
    // may switch away inside Mutex.with_lock; the thread's mark of TZ02 is gone.
    let module = accepts(
        "let lock = Mutex.create 0i64\ntzroutine { () }\nMutex.with_lock (ref lock) (\\value -> {\n    Routine.yield ();\n    deref value\n})\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("call i32 @tsuzuri_tz_mutex32_lock(ptr"), "{ir}");
    assert!(
        ir.contains("call void @tsuzuri_tz_mutex32_unlock(ptr"),
        "{ir}"
    );
    assert!(
        !ir.contains("tz.mutex.locked") && !ir.contains("tz.routine.unlocked"),
        "{ir}"
    );
    // Without a spawn the lock is the same: every native program takes the runtime's lock (TZ12).
    let plain = accepts(
        "let lock = Mutex.create 0i64\nMutex.with_lock (ref lock) (\\value -> deref value)\n",
    );
    let ir = llvm::emit(&plain, llvm::Entry::Console).unwrap();
    assert!(
        ir.contains("call i32 @tsuzuri_tz_mutex32_lock(ptr") && !ir.contains("tsuzuri_mutex_"),
        "{ir}"
    );
}

/// The program of the fixture `name` of tests/fixtures, checked.
fn fixture(name: &str) -> tsuzuri::check::CheckedModule {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root.join(name)).unwrap() {
        let path = entry.unwrap().path();
        if matches!(path.extension().and_then(|e| e.to_str()), Some("tz" | "tt")) {
            let file = path.file_name().unwrap().to_str().unwrap().to_owned();
            files.push((file, std::fs::read_to_string(&path).unwrap()));
        }
    }
    files.sort();
    let sources: Vec<(&str, &str)> = files
        .iter()
        .map(|(file, text)| (file.as_str(), text.as_str()))
        .collect();
    analyze_modules(&sources).unwrap_or_else(|e| panic!("{name}: {}", e.message))
}

#[test]
fn programs_without_tzroutine_keep_their_ir() {
    // Natively a Mutex takes the scheduler's lock (TZ12): data_channel names tsuzuri_tz_ for it, and
    // waits for no tzroutine either.
    for name in ["data_channel", "control", "net_sockets"] {
        let module = fixture(name);
        assert!(!llvm::spawns(&module), "{name}");
        for entry in [
            llvm::Entry::Library,
            llvm::Entry::Console,
            llvm::Entry::TestRunner,
        ] {
            if entry == llvm::Entry::Console && module.entry.is_none() {
                continue;
            }
            let ir = llvm::emit(&module, entry).unwrap();
            if name != "data_channel" {
                assert!(!ir.contains("tsuzuri_tz_"), "{name}: {ir}");
            }
            assert!(!ir.contains("%tz.scope"), "{name}");
            assert!(!ir.contains("probe-stack"), "{name}");
        }
    }
    // Native parallel work starts helper tzroutines without a spawn of the program (TZ11, TZ12):
    // the boundaries wait for them and the frames are probed, natively only.
    let module = fixture("pure_parallel");
    assert!(!llvm::spawns(&module));
    let native = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(
        native.contains("call ptr @tsuzuri_tz_scope_enter()")
            && native.contains("probe-stack") != cfg!(windows),
        "{native}"
    );
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    assert!(
        !wasm.contains("%tz.scope") && !wasm.contains("probe-stack"),
        "{wasm}"
    );
    // A program that only yields or counts does not spawn: its boundaries do not wait.
    let module = accepts("Routine.yield ()\nRoutine.count ()\n");
    assert!(!llvm::spawns(&module));
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(!ir.contains("@tsuzuri_tz_scope_enter"), "{ir}");
}

/// The last JSON diagnostic that `tsuzuri build --json` printed.
fn build_error(directory: &Path, args: &[&str]) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("build")
        .arg(directory)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!output.status.success(), "{args:?} should fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .rfind(|line| line.starts_with('{'))
        .unwrap_or_else(|| panic!("{args:?}: no JSON diagnostic in\n{stderr}"));
    serde_json::from_str(line).unwrap()
}

#[test]
fn rejects_unsupported_targets() {
    let directory = std::env::temp_dir().join(format!("tsuzuri-tzroutine-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("Main.tz"),
        "export def f :: i64 -> i64\nfn f n =\n    tzroutine { () }\n    n\n",
    )
    .unwrap();
    let output = directory.join("out.bin");
    let output = output.to_str().unwrap();
    let glue = directory.join("out.mjs");
    let glue = glue.to_str().unwrap();
    for (args, kind) in [
        (
            vec!["--target", "wasm32", "-o", output],
            "option_requires_option",
        ),
        // TZ09: jspi runs tzroutines on wasm32 only, and not with the WebGPU imports.
        (
            vec!["--target", "wasm64", "--wasm-feature", "jspi", "-o", output],
            "option_conflict",
        ),
        (
            vec![
                "--target",
                "wasm32",
                "--wasm-feature",
                "jspi",
                "--wasm-feature",
                "webgpu",
                "-o",
                output,
            ],
            "option_conflict",
        ),
        (
            vec!["--target", "wasm32", "--emit", "bindings-js", "-o", glue],
            "option_requires_option",
        ),
        (
            vec![
                "--target",
                "wasm32",
                "--wasm-feature",
                "threads",
                "-o",
                output,
            ],
            "option_conflict",
        ),
        (
            vec![
                "--freestanding",
                "--allocator",
                "host",
                "--emit",
                "object",
                "-o",
                output,
            ],
            "option_conflict",
        ),
        (
            vec!["--trap-mode", "return", "--emit", "object", "-o", output],
            "option_conflict",
        ),
    ] {
        let error = build_error(&directory, &args);
        assert_eq!(error["code"], "E2000", "{args:?}: {error}");
        assert_eq!(error["kind"], kind, "{args:?}: {error}");
        assert!(
            error["message"].as_str().unwrap().contains("tzroutine"),
            "{args:?}: {error}"
        );
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn routine_yield_is_not_a_trap_of_the_effect_rules() {
    // TZ06: a yield inside `Mutex.with_lock` is allowed (the lock is the G's), so `@no_trap`
    // accepts one.
    accepts("@no_trap\ndef pause :: unit -> unit = \\() -> Routine.yield ()\n\n0\n");
}

#[test]
fn the_lock_list_of_the_g_replaces_the_thread_mark() {
    // TZ06: the runtime keeps the locks that a G holds, so no thread-local mark is read across a
    // yield (R2); a failure domain releases the locks that a trap left with the depth it saved.
    let module = accepts(
        "def work :: i64 -> i64\nfn work n = n + 1\nlet lock = Mutex.create 0i64\nlet held = Mutex.with_lock (ref lock) (\\value -> deref value)\nlet failed = match Domain.run (\\() -> work held) with\n    | Result.Ok n -> n\n    | Result.Error _ -> 1\ntzroutine { () }\nRoutine.yield ()\nfailed\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(!ir.contains("tz.mutex.locked"), "{ir}");
    assert!(ir.contains("call i32 @tsuzuri_tz_held_depth()"), "{ir}");
    assert!(
        ir.contains("call void @tsuzuri_tz_held_restore(i32"),
        "{ir}"
    );
}

#[test]
fn a_failure_domain_restores_the_spawn_scope_around_parallel_work() {
    // Natively parallel work runs on the scheduler (TZ12), so a tzroutine that waits for it makes no
    // blocking call; a trap in a chunk inside a failure domain skips the leaves of what the chunk
    // entered, and the domain restores the spawn scope that it was entered with.
    let module = accepts(
        "def joined :: i64 -> i64\nfn joined n =\n    let results = Parallel.init 2 (\\index -> index + n)\n    results[0]\n\ntzroutine { () }\nlet failed = match Domain.run (\\() -> joined 1) with\n    | Result.Ok value -> value\n    | Result.Error _ -> 0\nfailed\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(
        ir.contains("call i32 @tsuzuri_tz_parallel(ptr @tz.parallel.chunk."),
        "{ir}"
    );
    assert!(
        !ir.contains("@tsuzuri_tz_block_enter") && !ir.contains("tsuzuri_task_parallel"),
        "{ir}"
    );
    let run = ir.find("@tsuzuri_domain_run(ptr").expect("a domain");
    let before = &ir[..run];
    assert!(
        before[before.rfind("define ").unwrap()..].contains("call ptr @tsuzuri_tz_scope_current()")
    );
    assert!(ir[run..].contains("call void @tsuzuri_tz_scope_reset(ptr"));
}

/// The IR of `tsuzuri build --emit llvm` of a one-file project with `args`.
fn emitted_ir(name: &str, source: &str, args: &[&str]) -> String {
    emitted_ir_with(name, source, args, &[])
}

/// `emitted_ir` with the environment variables `variables` set for the compiler.
fn emitted_ir_with(name: &str, source: &str, args: &[&str], variables: &[(&str, &str)]) -> String {
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-tzroutine-ir-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("Main.tz"), source).unwrap();
    let output = directory.join("out.ll");
    let result = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("build")
        .arg(&directory)
        .args(["--emit", "llvm", "-o"])
        .arg(&output)
        .args(args)
        .envs(variables.iter().copied())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{args:?}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let ir = std::fs::read_to_string(&output).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    ir
}

const JSPI: [&str; 4] = ["--target", "wasm32", "--wasm-feature", "jspi"];

#[test]
fn jspi_modules_that_spawn_get_the_stack_switch() {
    // TZ09: a wasm32 module of --wasm-feature jspi that spawns has the stack switch, the per-G stack
    // checks, the allocator of the runtime, the scheduler's DataChannel and Time.sleep.
    let source = "export def f :: i64 -> i64\nfn f n =\n    match DataChannel.bounded 1 with\n    | (sender, receiver) ->\n        tzroutine {\n            Time.sleep Time.millisecond()\n            let _sent = DataChannel.send (ref sender) n\n        }\n        match DataChannel.recv (ref receiver) with\n        | Maybe.Some value -> value\n        | Maybe.None -> 0\n";
    let ir = emitted_ir("spawn", source, &JSPI);
    assert_eq!(
        ir,
        emitted_ir("spawn-again", source, &JSPI),
        "deterministic"
    );
    for line in [
        "define void @tsuzuri_tz_entry(i32 %g) nounwind {",
        "define void @tsuzuri_tz_fire() nounwind {",
        "define hidden void @tzr_jspi_suspend(ptr %g) noinline nounwind {",
        "declare void @tz.jspi.import.suspend(ptr) \"wasm-import-module\"=\"tsuzuri_tz\" \"wasm-import-name\"=\"suspend\"",
        "@__stack_pointer = external addrspace(1) global ptr",
        "@tsuzuri_stack_top = addrspace(1) global i32 0",
        "declare i32 @tsuzuri_channel_send(ptr, ptr)",
        "declare i32 @tsuzuri_tz_sleep(i64)",
    ] {
        assert_eq!(
            ir.lines().filter(|text| *text == line).count(),
            1,
            "{line}\n{ir}"
        );
    }
    assert!(ir.contains("define weak ptr @tsuzuri_alloc(i64 %size)"));
    assert!(ir.contains("call void @tz.stack.check()"));
    for absent in [
        "define internal i32 @tsuzuri_channel_send(",
        "@tsuzuri_mutex_wait_ok",
        "@tsuzuri_os_sleep",
        // the stack switch writes the bounds, so they are not invariant (Copilot on #90)
        "!invariant.load",
    ] {
        assert!(!ir.contains(absent), "{absent}\n{ir}");
    }
    // A module that spawns nothing keeps the IR that it has without jspi: no stack switch, no import.
    let single = "export def g :: i64 -> i64\nfn g n =\n    let values: Channel<i64> = Channel.make 1\n    Channel.send values n\n    match Channel.recv values with\n    | Maybe.Some value -> value\n    | Maybe.None -> 0\n";
    let with_jspi = emitted_ir("single-jspi", single, &JSPI);
    assert_eq!(
        with_jspi,
        emitted_ir("single", single, &["--target", "wasm32"])
    );
    for absent in [
        "tsuzuri_tz_entry",
        "tz.jspi",
        "tsuzuri_stack_top",
        "wasm-import-module",
    ] {
        assert!(!with_jspi.contains(absent), "{absent}\n{with_jspi}");
    }
}

#[test]
fn wasm_stack_checks_reach_the_function_after_each_runtime_piece() {
    // TZ15: `with_stack_checks` checks a function whose header is a line that starts with `define `
    // and ends with `{`. Before TZ15 the function after a runtime piece that ended without a newline
    // (`@tz.string.copy` after `character.ll` in the UTF-16 form) sat on the line of the closing
    // brace (`}define ...`) and got no check. Both stack bounds that the pass writes: the switched
    // stacks of a wasm32 module that spawns (TZ09) and the module's stack above 2 GiB of memory.
    const SPAWNS: &str = "def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\ndo! IO.puts (str 'x')\ngo 41\n";
    const SHOWS: &str = "do! IO.puts (str 'x')\n";
    for (name, source, args, probes) in [
        ("checked-spawn", SPAWNS, &JSPI[..], true),
        (
            "checked-memory",
            SHOWS,
            &["--target", "wasm32", "--wasm-max-memory", "3GiB"][..],
            false,
        ),
    ] {
        let ir = emitted_ir_with(name, source, args, &[]);
        let continued: Vec<&str> = ir
            .lines()
            .filter(|line| line.starts_with('}') && line.len() > 1)
            .collect();
        assert!(continued.is_empty(), "{name}: {continued:#?}");
        let lines: Vec<&str> = ir.lines().collect();
        let header = lines
            .iter()
            .position(|line| line.contains("@tz.string.copy(") && line.ends_with('{'))
            .unwrap_or_else(|| panic!("{name}: no @tz.string.copy\n{ir}"));
        assert!(
            lines[header].starts_with("define "),
            "{name}: {}",
            lines[header]
        );
        assert_eq!(
            lines[header].contains(" \"probe-stack\"=\"inline-asm\" "),
            probes,
            "{name}: {}",
            lines[header]
        );
        assert_eq!(
            lines[header + 1..header + 3],
            ["entry:", "  call void @tz.stack.check()"],
            "{name}"
        );
    }
}

#[test]
fn jspi_net_imports_keep_the_stack_pointer_of_the_g() {
    // TZ09: under --wasm-feature net a socket call is an import that suspends the G alone: its
    // wrapper keeps the G's stack pointer and bounds across the call.
    let source = "export def f :: i64 -> i64\nfn f port =\n    tzroutine { () }\n    let address = Maybe.get (Net.parse_ip port (ref \"127.0.0.1\"))\n    let! connected = Net.connect address Maybe.None\n    if Result.is_ok (ref connected) then 1 else 0\n";
    let ir = emitted_ir(
        "net",
        source,
        &[
            "--target",
            "wasm32",
            "--wasm-feature",
            "jspi",
            "--wasm-feature",
            "net",
        ],
    );
    assert!(
        ir.contains("declare i64 @tz.jspi.net.open(ptr, i32, i64, i64, i64, i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"open\""),
        "{ir}"
    );
    let wrapper = &ir[ir
        .find("define hidden i64 @tsuzuri_net_open(")
        .expect("the wrapper of open")..];
    let wrapper = &wrapper[..wrapper.find("\n}\n").unwrap()];
    assert!(wrapper.contains("noinline"), "{wrapper}");
    let order = [
        "load volatile ptr, ptr addrspace(1) @__stack_pointer",
        "call void @tz.jspi.leave(ptr %sp)",
        "call i64 @tz.jspi.net.open(",
        "store volatile ptr %sp, ptr addrspace(1) @__stack_pointer",
    ];
    let mut at = 0;
    for step in order {
        at += wrapper[at..]
            .find(step)
            .unwrap_or_else(|| panic!("{step}\n{wrapper}"));
    }
    assert!(!ir.contains("declare i64 @tsuzuri_net_open("), "{ir}");
}

#[test]
fn the_webassembly_test_runner_refuses_tzroutines() {
    // TZ09 D6: the runner of `tsuzuri test --target wasm32` does not drive JSPI.
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-tzroutine-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("Main.tz"),
        "test \"spawns\" =\n    tzroutine { () }\n    assert true\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("test")
        .arg(&directory)
        .args(["--target", "wasm32", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .rfind(|line| line.starts_with('{'))
        .unwrap_or_else(|| panic!("no JSON diagnostic in\n{stderr}"));
    let error: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(error["code"], "E2000", "{error}");
    assert_eq!(error["kind"], "option_conflict", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("the WebAssembly test runner cannot run tzroutines"),
        "{error}"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn jspi_bindings_of_a_module_that_spawns_run_its_tzroutines() {
    // TZ09: the table of the glue says so, and only for a module that spawns.
    let spawning = accepts("export def f :: i64 -> i64\nfn f n =\n    tzroutine { () }\n    n\n");
    let glue = tsuzuri::bindings::javascript_for(&spawning, tsuzuri::bindings::JsFlavor::Jspi);
    assert!(glue.contains("\"tzroutine\":true"), "{glue}");
    let single = tsuzuri::bindings::javascript_for(&spawning, tsuzuri::bindings::JsFlavor::Single);
    assert!(!single.contains("\"tzroutine\""));
    let plain = accepts("export def f :: i64 -> i64\nfn f n = n + 1\n");
    let glue = tsuzuri::bindings::javascript_for(&plain, tsuzuri::bindings::JsFlavor::Jspi);
    assert!(!glue.contains("\"tzroutine\""));
}

#[test]
fn sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern() {
    // PM13: bounded non-recursive call graphs emit `@tsuzuri_tz_spawn_sized` in Class 0 (<= 48 KiB)
    // or Class 1 (<= 128 KiB), whereas recursive SCCs, unresolved indirect calls and `extern` C
    // calls keep `@tsuzuri_tz_go` (1 MiB Class 2).
    let small_source = "\
let ch: Channel<i64> = Channel.make 1
let c = Channel.share (ref ch)
tzroutine {
    Channel.send c 42
}
match Channel.recv ch with
| Maybe.Some v -> v
| Maybe.None -> 0
";
    let small_module = accepts(small_source);
    let small_ir = llvm::emit(&small_module, llvm::Entry::Console).unwrap();
    let sized_line = small_ir
        .lines()
        .find(|line| line.contains("call void @tsuzuri_tz_spawn_sized("))
        .unwrap_or_else(|| panic!("expected @tsuzuri_tz_spawn_sized in:\n{small_ir}"));
    let small_bytes: u64 = sized_line
        .rsplit_once("i64 ")
        .unwrap()
        .1
        .trim_end_matches(')')
        .parse()
        .unwrap();
    assert!(
        small_bytes <= 48 * 1024,
        "Channel worker should select Class 0 (<= 48 KiB), got {small_bytes}\n{sized_line}"
    );
    assert!(
        !small_ir.contains("declare void @tsuzuri_tz_go(ptr, ptr)"),
        "unused unsized declaration is omitted:\n{small_ir}"
    );
    // WebAssembly JSPI keeps `@tsuzuri_tz_go`.
    let wasm_ir = llvm::emit_target(&small_module, llvm::Entry::Library, true).unwrap();
    assert!(
        wasm_ir.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.")
            && !wasm_ir.contains("@tsuzuri_tz_spawn_sized"),
        "{wasm_ir}"
    );

    // `Net.read_into` selects Class 0 (<= 48 KiB), `Net.read` (64 KiB runtime stack buffer) selects
    // Class 1 (48..=128 KiB), and `Net.resolve` (`getaddrinfo`) falls back to 1 MiB `@tsuzuri_tz_go`.
    let net_module = accepts(
        "\
export def f :: own Net.TcpStream -> own Net.TcpStream -> unit
fn f s1 s2 =
    tzroutine {
        let mut buf: [ubyte] = Array.replicate 64 0ubyte
        let _n = Net.read_into s1 (ref mut buf) Maybe.None
        let! _c = Net.close s1
        ()
    }
    tzroutine {
        let! _chunk = Net.read s2 1024 Maybe.None
        let! _c = Net.close s2
        ()
    }
    tzroutine {
        let! _addrs = Net.resolve \"localhost\" 80
        ()
    }
0
",
    );
    let net_ir = llvm::emit(&net_module, llvm::Entry::Library).unwrap();
    let sized_bytes: Vec<u64> = net_ir
        .lines()
        .filter(|line| line.contains("call void @tsuzuri_tz_spawn_sized("))
        .map(|line| {
            line.rsplit_once("i64 ")
                .unwrap()
                .1
                .trim_end_matches(')')
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(
        sized_bytes.len(),
        2,
        "expected 2 sized spawns in:\n{net_ir}"
    );
    assert!(
        sized_bytes[0] <= 48 * 1024,
        "Net.read_into handler should select Class 0 (<= 48 KiB), got {}",
        sized_bytes[0]
    );
    assert!(
        sized_bytes[1] > 48 * 1024 && sized_bytes[1] <= 128 * 1024,
        "Net.read handler should select Class 1 (48..=128 KiB), got {}",
        sized_bytes[1]
    );
    assert_eq!(
        net_ir
            .lines()
            .filter(|line| line.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once."))
            .count(),
        1,
        "Net.resolve handler must fall back to @tsuzuri_tz_go:\n{net_ir}"
    );

    // `do! IO.puts` inside `tzroutine` also resolves through `IO.map` + `IO.run` into Class 0.
    let io_module = accepts("tzroutine {\n    do! IO.puts \"hello\"\n}\n0\n");
    let io_ir = llvm::emit(&io_module, llvm::Entry::Console).unwrap();
    let io_bytes: u64 = io_ir
        .lines()
        .find(|line| line.contains("call void @tsuzuri_tz_spawn_sized("))
        .unwrap_or_else(|| panic!("expected @tsuzuri_tz_spawn_sized for IO.puts:\n{io_ir}"))
        .rsplit_once("i64 ")
        .unwrap()
        .1
        .trim_end_matches(')')
        .parse()
        .unwrap();
    assert!(
        io_bytes <= 48 * 1024,
        "IO.puts routine should select Class 0 (<= 48 KiB), got {io_bytes}"
    );

    // PM25 Phase 2 (D5): `{x:.6f}` lowers to `@tsuzuri_soft_format_fixed_small`, which stays in Class 0
    // (<= 48 KiB) both with embedded `numeric.ll` and with prebuilt runtime objects (`runtime_objects: true`).
    let fixed_module = accepts(
        "\
let ch: Channel<string> = Channel.make 1
let c = Channel.share (ref ch)
tzroutine {
    let x = 1.23456789
    Channel.send c $\"{x:.6f}\"
}
match Channel.recv ch with
| Maybe.Some s -> s.length
| Maybe.None -> 0
",
    );
    for runtime_objects in [false, true] {
        let fixed_ir = llvm::emit_with_options(
            &fixed_module,
            llvm::EmitOptions {
                entry: llvm::Entry::Console,
                wasm: false,
                wasm_simd128: false,
                debug_output: false,
                runtime_objects,
                allocator: llvm::Allocator::default(),
                f16: llvm::F16Path::Soft,
            },
        )
        .unwrap();
        let fixed_bytes: u64 = fixed_ir
            .lines()
            .find(|line| line.contains("call void @tsuzuri_tz_spawn_sized("))
            .unwrap_or_else(|| {
                panic!("expected @tsuzuri_tz_spawn_sized (runtime_objects={runtime_objects}):\n{fixed_ir}")
            })
            .rsplit_once("i64 ")
            .unwrap()
            .1
            .trim_end_matches(')')
            .parse()
            .unwrap();
        assert!(
            fixed_bytes <= 48 * 1024,
            "fixed-point small routine (runtime_objects={runtime_objects}) should select Class 0 (<= 48 KiB), got {fixed_bytes}"
        );
    }

    // Fallback cases: direct recursion, indirect function call, and `extern` C call all emit `@tsuzuri_tz_go`.
    for (label, fallback_source) in [
        (
            "recursive",
            "def rec fib :: i64 -> i64\nfn rec fib n = if n < 2 then n else fib (n - 1) + fib (n - 2)\ntzroutine {\n    let _x = fib 10\n}\n0\n",
        ),
        (
            "indirect_owned_call",
            "def run_owned :: own Owned.Function<unit, i64> -> unit\nfn run_owned work =\n    tzroutine {\n        let _x = Owned.call (ref work) ()\n    }\nrun_owned (Owned.function (\\() -> 7))\n0\n",
        ),
        (
            "extern_c",
            "extern \"foreign_work\" def foreign_work :: i32 -> i32\ntzroutine {\n    let _rc = foreign_work (-5i32)\n}\n0\n",
        ),
    ] {
        let module = accepts(fallback_source);
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert!(
            ir.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.")
                && !ir.contains("@tsuzuri_tz_spawn_sized"),
            "{label} must fall back to 1 MiB @tsuzuri_tz_go:\n{ir}"
        );
    }
}
