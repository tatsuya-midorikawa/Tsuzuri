use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let first = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(first, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn accepts_all_requested_declarations_and_implementations() {
    for implementation in ["fn add x y = x + y", "let add = x -> y -> x + y"] {
        for signature in ["i32 -> i32 -> i32", "Add<'a> -> 'a -> 'a"] {
            accepts(&format!(
                "def add :: {signature}\n{implementation}\ndef answer :: i32\nfn answer = {{ let plus20 = add 20; plus20 22 }}"
            ));
        }
    }
    accepts(
        "def add :: Add<'a> -> 'a -> 'a\nlet add = x -> y -> x + y\ndef i :: i32\nfn i = add 20 22\ndef f :: f64\nfn f = add 1.5 2.5",
    );
    rejects("fn add :: i32 -> i32 -> i32\nfn add x y = x + y", "E0002");
}

#[test]
fn supports_nested_lambdas_and_equivalent_arrow_associations() {
    accepts(
        "def apply :: ('a -> 'b) -> 'a -> 'b
         fn apply f x = f x
         def answer :: i32
         fn answer = {
           let add: i32 -> (i32 -> i32) = x -> y -> x + y;
           let increment = add 1;
           let identity = x -> x;
           apply identity (apply increment 41)
         }",
    );
    accepts(
        "def make :: i32 -> i32 -> i32\nfn make x = { let offset: i32 = 1; y -> x + y + offset }\n(make 20) 21",
    );
    accepts("def f :: i32 -> i32 -> i32\nfn f x = y -> x + y\nf 20 22");
    accepts(
        "export def choose :: bool -> i32 -> i32\nfn choose flag = if flag { x -> x + 1 } else { x -> x - 1 }",
    );
}

#[test]
fn supports_owned_snapshots_and_function_aggregates() {
    accepts(
        "record Callback { call: i32 -> i32 }
         def answer :: i32
         fn answer = {
           let offset: i32 = 20;
           let f = x -> x + offset;
           let callback = Callback { call: f };
           let array = [f, callback.call];
           let copy = array;
           copy[0] 1 + array[1] 1
         }",
    );
    accepts(
        "def answer :: string\nfn answer = { let prefix = \"hello\"; let f: string -> string = suffix -> prefix + suffix; f \"a\" + f \"b\" }",
    );
    accepts(
        "def add :: Add<'a> -> 'a -> 'a\nfn add x y = x + y\ndef answer :: string\nfn answer = { let f = add \"prefix\"; f \"a\" + f \"b\" }",
    );
}

#[test]
fn checks_capture_lifetimes_moves_and_mutability() {
    accepts(
        "def answer :: i64\nfn answer = { let x = \"hello\"; let r = &x; let f: i64 -> i64 = n -> r.length + n; f 1 + f 2 }",
    );
    rejects(
        "def make :: fn() -> (i64 -> i64)\nfn make = { let x = \"hello\"; let r = &x; n -> r.length + n }",
        "E1013",
    );
    rejects(
        "def answer :: string\nfn answer = { let x = \"hello\"; let f: string -> string = y -> x + y; x }",
        "E1012",
    );
    rejects(
        "def answer :: i64\nfn answer = { let mut x = 1; let f: i64 -> i64 = y -> { x = x + y; x }; f 1 }",
        "E1014",
    );
    rejects(
        "def answer :: i64\nfn answer = { let mut x = 1; let r = &mut x; let f: i64 -> i64 = y -> *r + y; f 1 }",
        "E1005",
    );
    rejects(
        "def answer :: i64\nfn answer = { let mut x = 1; let r = &x; let f: i64 -> i64 = y -> *r + y; x = 2; f 0 }",
        "E1014",
    );
    rejects(
        "def apply :: ('a -> 'b) -> 'a -> 'b
         fn apply f x = f x
         def choose :: &mut i64 -> unit -> &mut i64
         fn choose r u = r
         def answer :: i64
         fn answer = { let mut x = 1; let f = apply choose (&mut x); let a = f (); *a }",
        "E1005",
    );
    rejects(
        "def keep :: 'a -> i64 -> 'a
         fn keep x = { n -> x }
         def make :: fn() -> (i64 -> &string)
         fn make = { let x = \"hello\"; keep (&x) }",
        "E1013",
    );
    rejects(
        "def answer :: unit
         fn answer = {
           let mut x = 1;
           let f: &i64 -> &i64 = r -> r;
           let r = f (&mut x);
           *r = 2;
         }",
        "E1003",
    );
    rejects(
        "def answer :: unit
         fn answer = { let x = 1; let f: &i64 -> unit = r -> { *r = 2; }; f (&x) }",
        "E1014",
    );
    rejects(
        "def make :: &'a -> (unit -> &'a)
         fn make r = { u -> r }
         def answer :: unit -> &string
         fn answer u = { let x = \"x\"; let f = make (&x); f () }",
        "E1013",
    );
}

fn rejects_with_kind(source: &str, code: &str, kind: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
}

/// A28: a call's result holds the borrows of the arguments that the callee's body can put in its
/// result. `pass` and `keep` have one signature; only `keep` puts its reference in its result.
#[test]
fn function_results_retain_only_the_arguments_that_reach_them() {
    const PASS: &str =
        "def pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn pass _key f = f\n";
    const PASS_GENERIC: &str = "def pass :: ref 'k -> own 'v -> 'v\nfn pass _key f = f\n";
    const WRAP: &str = "def wrap :: i64 -> (unit -> i64) -> (unit -> i64)\nfn wrap key f = pass (ref key) f\nlet g = wrap 1 (\\() -> 42)\ng ()";
    for source in [
        format!("{PASS}{WRAP}"),
        format!("{PASS_GENERIC}{WRAP}"),
        format!(
            "{PASS_GENERIC}def wrap :: i64 -> i64 -> i64\nfn wrap key value = pass (ref key) value\nwrap 1 42"
        ),
        // The fixed point of a recursive function and of two mutually recursive ones.
        "def rec pass_n :: i64 -> ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn rec pass_n n key f = if n == 0 then f else pass_n (n - 1) key f\ndef wrap :: i64 -> (unit -> i64) -> (unit -> i64)\nfn wrap key f = pass_n 3 (ref key) f\nlet g = wrap 1 (\\() -> 42)\ng ()".to_owned(),
        "def rec ping :: i64 -> ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn rec ping n key f = if n == 0 then f else pong (n - 1) key f\ndef rec pong :: i64 -> ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn rec pong n key f = ping n key f\ndef wrap :: i64 -> (unit -> i64) -> (unit -> i64)\nfn wrap key f = ping 3 (ref key) f\nlet g = wrap 1 (\\() -> 42)\ng ()".to_owned(),
        // The text decides which function comes back; neither holds it.
        "def pick :: ref string -> own (unit -> i64) -> own (unit -> i64) -> (unit -> i64)\nfn pick text f g = if String.len text > 2 then f else g\ndef choose :: i64 -> (unit -> i64)\nfn choose n =\n    let text = str n\n    pick (ref text) (\\() -> 1) (\\() -> 2)\nlet g = choose 100\ng ()".to_owned(),
    ] {
        accepts(&source);
    }
    const KEEP: &str =
        "def keep :: ref string -> (unit -> i64)\nfn keep text = \\() -> String.len text\n";
    for (source, code, kind) in [
        (
            format!("{KEEP}def leak :: own string -> (unit -> i64)\nfn leak text = keep (ref text)\n0"),
            "E1013",
            "task_result_retains_borrow",
        ),
        (
            format!("{KEEP}let text = \"abc\"\nlet f = keep (ref text)\ntzroutine {{\n    let _n = f ()\n}}\n0"),
            "E1013",
            "task_capture_retains_borrow",
        ),
        (
            "def make :: unit -> [unit -> i64]\nfn make _unit =\n    let texts = [\"a\", \"bc\"]\n    Array.mapr (\\text -> \\() -> String.len text) (ref texts)\nlet fs = make ()\nArray.len (ref fs)".to_owned(),
            "E1013",
            "borrow_outlives_block",
        ),
        // The fixed point raises a recursive function to retaining when one path captures.
        (
            "def rec keep_n :: i64 -> ref string -> (unit -> i64)\nfn rec keep_n n text = if n == 0 then \\() -> String.len text else keep_n (n - 1) text\ndef leak :: own string -> (unit -> i64)\nfn leak text = keep_n 3 (ref text)\n0".to_owned(),
            "E1013",
            "task_result_retains_borrow",
        ),
        (
            "def rec ping :: i64 -> ref string -> (unit -> i64)\nfn rec ping n text = if n == 0 then \\() -> 0 else pong (n - 1) text\ndef rec pong :: i64 -> ref string -> (unit -> i64)\nfn rec pong n text = if n == 0 then \\() -> String.len text else ping n text\ndef leak :: own string -> (unit -> i64)\nfn leak text = ping 3 (ref text)\n0".to_owned(),
            "E1013",
            "task_result_retains_borrow",
        ),
        // A callback that receives the reference may put it in what it returns.
        (
            "def apply_key :: ref string -> own (ref string -> unit -> i64) -> (unit -> i64)\nfn apply_key text f = f text\ndef leak :: own string -> (unit -> i64)\nfn leak text = apply_key (ref text) (\\t -> \\() -> String.len t)\n0".to_owned(),
            "E1013",
            "task_result_retains_borrow",
        ),
    ] {
        rejects_with_kind(&source, code, kind);
    }
}

/// A28: the facts are computed for each specialization; one instance of a generic function may
/// put its reference in its result through a class method while another does not.
#[test]
fn function_result_facts_follow_each_specialization() {
    const TRAITS: &str = "class Make<'value> {\n    def make :: ref string -> 'value\n}\n";
    const MAIN: &str = "record Holder { run: unit -> i64 }\ninstance Traits.Make<Holder> {\n    fn make text = Holder { run: \\() -> String.len text }\n}\nrecord Counter { run: unit -> i64 }\ninstance Traits.Make<Counter> {\n    fn make text =\n        let length = String.len text\n        Counter { run: \\() -> length }\n}\ndef pick :: ref string -> own HashMap<i64, 'v> -> HashMap<i64, 'v>\n  @'v : Traits.Make\nfn pick text map = HashMap.insert 1 (Traits.Make.make text) map\n";
    let accepted = format!(
        "{MAIN}def count :: own string -> HashMap<i64, Counter>\nfn count text = pick (ref text) (HashMap.empty())\nlet map = count \"abc\"\nHashMap.len (ref map)"
    );
    analyze_modules(&[("Main.tz", &accepted), ("Traits.tt", TRAITS)])
        .unwrap_or_else(|error| panic!("{accepted}\n{}: {}", error.code, error.message));
    for (tail, kind) in [
        (
            "def leak :: own string -> HashMap<i64, Holder>\nfn leak text = pick (ref text) (HashMap.empty())\nlet map = leak \"abc\"\nHashMap.len (ref map)",
            "task_result_retains_borrow",
        ),
        (
            "def leak :: i64 -> HashMap<i64, Holder>\nfn leak n =\n    let text = str n\n    pick (ref text) (HashMap.empty())\nlet map = leak 1\nHashMap.len (ref map)",
            "borrow_outlives_block",
        ),
    ] {
        let source = format!("{MAIN}{tail}");
        let error =
            analyze_modules(&[("Main.tz", &source), ("Traits.tt", TRAITS)]).expect_err(&source);
        assert_eq!(error.code, "E1013", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
    }
}

/// A28 review: `x |> f a` completes `f a x`, so the facts of `f` select the arguments' loans as
/// in the call.
#[test]
fn a_pipeline_that_completes_a_call_uses_its_facts() {
    const PASS: &str =
        "def pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn pass _key f = f\n";
    accepts(&format!(
        "{PASS}def wrap :: own i64 -> own (unit -> i64) -> (unit -> i64)\nfn wrap key f = f |> pass (ref key)\nlet g = wrap 1 (\\() -> 42)\ng ()"
    ));
    // The piped argument is the one that the result keeps.
    rejects_with_kind(
        "def keep :: own (unit -> i64) -> ref string -> (unit -> i64)\nfn keep f text =\n    let g = \\() -> String.len text\n    g\ndef leak :: own string -> (unit -> i64)\nfn leak text = ref text |> keep (\\() -> 1)\n0",
        "E1013",
        "task_result_retains_borrow",
    );
    rejects_with_kind(
        "def keep :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn keep text f =\n    let g = \\() -> String.len text\n    g\ndef leak :: own string -> (unit -> i64)\nfn leak text = (\\() -> 1) |> keep (ref text)\n0",
        "E1013",
        "task_result_retains_borrow",
    );
}

/// A28, Copilot's review of #100: `x |> f` into a unary `f` completes `f x` as well, so it uses
/// the facts of `f` with no argument bound before the piped one, and keeps every guard of the
/// call. Each program is checked in both forms with the same result. A31 (step 4): a program that
/// stores a function with `Array.write` keeps the facts too, since the store facts track that
/// store (A28's eighth review dropped every fact of such a program; `wrap 1` returns `\() -> 42`,
/// which borrows nothing, so `g ()` prints 42), and so does a body that lends `ref mut g` to a
/// callee that stores an owned function there (`make` returns `\() -> 2`, which borrows nothing;
/// A28 gave a body that lends a way to write no facts). A callee that stores a function over
/// `text` keeps it in `make`'s result.
#[test]
fn a_pipeline_into_a_unary_function_uses_its_facts() {
    const PASS: &str = "def pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn pass _key f = f\ndef make :: ref i64 -> (unit -> i64)\nfn make key = pass key (\\() -> 42)\n";
    let both = |source: &str, direct: &str, piped: &str| {
        assert!(source.contains(direct), "{source}");
        [source.to_owned(), source.replace(direct, piped)]
    };
    const MARK: &str =
        "def mark :: ref mut (unit -> i64) -> unit\nfn mark r = deref r = \\() -> 2\n";
    for (program, direct, piped) in [
        (
            format!(
                "{PASS}def wrap :: own i64 -> (unit -> i64)\nfn wrap key = make (ref key)\nlet g = wrap 1\ng ()"
            ),
            "make (ref key)",
            "ref key |> make",
        ),
        (
            format!(
                "{PASS}def wrap :: own i64 -> (unit -> i64)\nfn wrap key = make (ref key)\nlet mut arr = [\\() -> 0]\nArray.write 0 (\\() -> 1) (ref mut arr)\nlet g = wrap 1\ng ()"
            ),
            "make (ref key)",
            "ref key |> make",
        ),
        (
            format!(
                "{MARK}def make :: ref string -> (unit -> i64)\nfn make _text =\n    let mut g = \\() -> 0\n    mark (ref mut g)\n    g\ndef leak :: own string -> (unit -> i64)\nfn leak text = make (ref text)\nlet f = leak \"abc\"\nf ()"
            ),
            "make (ref text)",
            "ref text |> make",
        ),
    ] {
        for source in both(&program, direct, piped) {
            accepts(&source);
        }
    }
    const KEEP: &str =
        "def keep :: ref string -> (unit -> i64)\nfn keep text = \\() -> String.len text\n";
    for (source, direct, piped) in [
        // keep_leak: the result captures the reference.
        (
            format!(
                "{KEEP}def leak :: own string -> (unit -> i64)\nfn leak text = keep (ref text)\n0"
            ),
            "keep (ref text)",
            "ref text |> keep",
        ),
        // A body that lends a way to write keeps what the callee stores there (A31's store facts).
        (
            "def mark :: ref string -> ref mut [(unit -> i64)] -> unit\nfn mark text r = Array.write 0 (\\() -> String.len text) r\ndef make :: ref string -> (unit -> i64)\nfn make text =\n    let mut g = [\\() -> 0]\n    mark text (ref mut g)\n    g[0]\ndef leak :: own string -> (unit -> i64)\nfn leak text = make (ref text)\n0".to_owned(),
            "make (ref text)",
            "ref text |> make",
        ),
    ] {
        for source in both(&source, direct, piped) {
            rejects_with_kind(&source, "E1013", "task_result_retains_borrow");
        }
    }
    // A closed result serves a pipeline as it serves the direct call: here a lock callback stores
    // a closure that borrows `text` in `stash`'s own `m` with `Array.write`, so the check of
    // `stash` returns that borrow and revokes the closed result that `closed_returns` proved
    // (A31), and the pipeline keeps the borrow of `text`.
    rejects_with_kind(
        "def stash :: ref string -> (unit -> i64)\nfn stash text =\n    let m = Mutex.create [\\() -> 0]\n    Mutex.with_lock (ref m) (\\slot -> Array.write 0 (\\() -> String.len text) slot)\n    let arr = Mutex.into_inner m\n    arr[0]\ndef leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    ref text |> stash\nlet f = leak 123456789\nf ()",
        "E1013",
        "borrow_outlives_block",
    );
}

/// A31: the direct call and the pipeline of a function whose lock callback stores a borrow of
/// `text` in its own `let m` keep the borrow of `text` in the result: `stash`'s result is read out
/// of `m`, so it holds what the callback wrote there (main accepts the direct call, because
/// `closed_returns` takes `m` for a value that holds no borrow, and `f ()` reads the freed `text`).
/// Both forms are rejected at the call, where `leak` returns what borrows its `text`.
#[test]
fn a_call_of_a_lock_writer_keeps_the_written_borrow_in_both_forms() {
    let direct = "def stash :: ref string -> (unit -> i64)\nfn stash text =\n    let m = Mutex.create [\\() -> 0]\n    Mutex.with_lock (ref m) (\\slot -> Array.write 0 (\\() -> String.len text) slot)\n    let arr = Mutex.into_inner m\n    arr[0]\ndef leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    stash (ref text)\nlet f = leak 123456789\nf ()";
    assert!(direct.contains("stash (ref text)"));
    for source in [
        direct.to_owned(),
        direct.replace("stash (ref text)", "ref text |> stash"),
    ] {
        let error = analyze(&source).expect_err(&source);
        assert_eq!(
            (error.code, error.kind),
            ("E1013", Some("borrow_outlives_block")),
            "{source}\n{}",
            error.message
        );
        let before = &source[..error.span.start];
        assert_eq!(
            (
                before.matches('\n').count() + 1,
                before.len() - before.rfind('\n').map_or(0, |at| at + 1) + 1,
            ),
            (10, 5),
            "{source}\n{}",
            error.message
        );
    }
}

/// A28 review: in the abstract body of a generic function, a value of type `'v` has no loans,
/// although an instance whose `'v` is a function holds there what the argument lends. The facts
/// of the inference keep every argument of such a body, so `g` needs `Copy<'a>` as before A28:
/// the base reports `E1005` at the call, and the instance on `i64` is accepted.
#[test]
fn inferred_facts_keep_what_a_type_variable_may_hold() {
    const SNEAKY: &str = "def sneaky :: ref 'k -> own (ref 'k -> 'v) -> own ('v -> (unit -> i64)) -> (unit -> i64)\nfn sneaky x f wrap = wrap (f x)\ndef g :: own 'a -> own (ref 'a -> 'v) -> own ('v -> (unit -> i64)) -> i64\nfn g x f w =\n    let h = sneaky (ref x) f w\n    let moved = x\n    h ()\n";
    let source = format!("{SNEAKY}g \"abc\" (\\t -> \\() -> String.len t) (\\k -> k)");
    let error = analyze(&source).expect_err(&source);
    assert_eq!(error.code, "E1005", "{source}\n{}", error.message);
    assert_eq!(
        error.kind,
        Some("no_instance"),
        "{source}\n{}",
        error.message
    );
    // At the call of `g`, not at the move inside its body.
    assert_eq!(
        error.span.start,
        source.rfind("g \"abc\"").unwrap(),
        "{source}\n{}",
        error.message
    );
    accepts(&format!("{SNEAKY}g 5 (\\t -> \\() -> deref t) (\\k -> k)"));
    // The abstract body does not see what `Array.write` stores either.
    let stash = "def stash :: ref 'k -> own (ref 'k -> (unit -> i64)) -> (unit -> i64)\nfn stash x f =\n    let mut arr = [\\() -> 0]\n    Array.write 0 (f x) (ref mut arr)\n    arr[0]\ndef g :: own 'a -> own (ref 'a -> (unit -> i64)) -> i64\nfn g x f =\n    let h = stash (ref x) f\n    let moved = x\n    h ()\ng \"abc\" (\\t -> \\() -> String.len t)";
    let error = analyze(stash).expect_err(stash);
    assert_eq!(error.code, "E1005", "{stash}\n{}", error.message);
    assert_eq!(
        error.span.start,
        stash.rfind("g \"abc\"").unwrap(),
        "{stash}"
    );
}

/// A28 review: when the fixed point runs out of checks, only the functions still to check and
/// their callers keep all their arguments' loans. A ring of 201 functions with 16 references each
/// exhausts the budget; the facts of `HashMap.remove`, which does not call the ring, survive.
#[test]
fn an_exhausted_fixed_point_keeps_the_facts_that_settled() {
    let count = 201;
    let parameters: Vec<String> = (0..16).map(|index| format!("t{index}")).collect();
    let rotated: Vec<String> = (0..16)
        .map(|index| format!("t{}", (index + 1) % 16))
        .collect();
    let signature = vec!["ref string"; 16].join(" -> ");
    let mut source = String::new();
    for index in 0..count {
        let next = (index + 1) % count;
        source.push_str(&format!(
            "def rec f{index} :: {signature} -> (unit -> i64)\nfn rec f{index} {} = ",
            parameters.join(" ")
        ));
        if index == 0 {
            source.push_str(&format!(
                "if String.len t0 > 100 then f{next} {} else\n    let g = \\() -> String.len t0\n    g\n",
                rotated.join(" ")
            ));
        } else {
            source.push_str(&format!("f{next} {}\n", rotated.join(" ")));
        }
    }
    source.push_str(&format!(
        "let s = \"abc\"\nlet hr = (f0 {}) ()\nlet map = HashMap.insert 1 (\\() -> 42) (HashMap.empty())\nlet map = HashMap.remove 1 map\nhr + HashMap.len (ref map)",
        vec!["(ref s)"; 16].join(" ")
    ));
    analyze(&source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    // The ring itself keeps its arguments: `f0` captures `t0`, which must outlive the result.
    let leak = source.replace(
        "let s = \"abc\"\nlet hr = (f0",
        "def leak :: own string -> (unit -> i64)\nfn leak s = f0",
    );
    let leak = leak.replace(
        &format!("{}) ()\nlet map", vec!["(ref s)"; 16].join(" ")),
        &format!("{}\nlet hr = 0\nlet map", vec!["(ref s)"; 16].join(" ")),
    );
    rejects_with_kind(&leak, "E1013", "task_result_retains_borrow");
}

#[test]
fn borrows_dynamic_calls_without_changing_owned_capture_fallbacks() {
    for (case, captures) in [
        "let offset = seed; let transform: i64 -> i64 = if flag then \\value -> value + offset else \\value -> value - offset; transform seed",
        "let text = str seed; let transform: i64 -> i64 = if flag then \\value -> text.length + value else \\value -> text.length - value; transform seed",
        "let text = str seed; let transform: string -> string = if flag then \\value -> text + value else \\value -> value + text; (transform \"a\" + transform \"b\").length",
    ].into_iter().enumerate() {
        let module = analyze(&format!(
            "export def invoke :: bool -> i64 -> i64\nfn invoke flag seed = {{ {captures} }}"
        ))
        .unwrap();
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            // The only capture of the first case fits in the function value on a 64-bit target: there
            // is no environment, and the only call consumes the value (PR65).
            let immediate = case == 0 && !wasm && usize::BITS == 64;
            assert_eq!(ir.contains("i1 true)"), !immediate);
            assert_eq!(ir.contains("br i1 %borrow"), !immediate);
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

#[test]
fn rejects_borrowed_results_from_captured_owners_and_tracks_aggregate_loans() {
    rejects(
        "def make :: fn() -> (unit -> &string)\nfn make = { let x = \"x\"; u -> &x }",
        "E1013",
    );
    rejects(
        "record Callback { run: unit -> i64 }
         def make :: fn() -> Callback
         fn make = {
           let owner = \"x\";
           let r = &owner;
           Callback { run: u -> r.length }
         }",
        "E1013",
    );
    rejects(
        "def answer :: i64
         fn answer = {
           let mut owner = \"x\";
           let r = &owner;
           let fs: [unit -> i64] = [u -> r.length];
           let copy = fs;
           owner = \"new\";
           copy[0] ()
         }",
        "E1014",
    );
}

#[test]
fn rejects_invalid_definitions_and_bounds_lambda_nesting() {
    rejects("def f :: i32 -> i32\nlet f = 1", "E0002");
    rejects("def f :: i32 -> i32\nlet f = x -> x\nfn f x = x", "E1001");
    rejects("def f :: i32 -> i32 -> i32\nlet f = x -> x -> x", "E1001");
    rejects("def f :: Missing<'a> -> 'a\nfn f x = x", "E1004");
    rejects("def f :: Copy<'a> -> 'a\nfn f x = x\nf \"owned\"", "E1005");
    rejects("def f :: i32 -> i32\nfn f x = x\nf 1 2", "E1006");
    rejects(
        &format!(
            "def answer :: i32\nfn answer = {{ let f = {}1; 1 }}",
            "x -> ".repeat(200)
        ),
        "E0002",
    );
}

#[test]
fn curries_legacy_functions_and_checks_inline_constraints() {
    accepts("fn add(x: i32, y: i32) -> i32 { x + y }\nlet f = add 20\nf 22");
    accepts("def add :: Add<'a> -> 'a -> 'a\nfn add x y = x + y\nlet add = add 20i32\nadd 22");
    accepts(
        "def convert :: i32 -> bool -> i32 -> i32\nlet convert = x -> flag -> y -> if flag { x + y } else { x - y }\nlet next = convert 20 true\nnext 22",
    );
    rejects("def f :: Add<'a> -> 'a\nfn f x = x\nf true", "E1005");
    rejects("class C<'a> { fn f :: 'a -> i32 }", "E0002");
}

#[test]
fn curries_builtins_methods_module_functions_and_pipelines() {
    accepts("def answer :: i32\nfn answer = { let add = Add.add 20; 22 |> add }");
    accepts("def answer :: f64\nfn answer = { let f: f64 -> f64 = sqrt; 9.0 |> f }");
    accepts(
        "class Combine<'a> { def combine :: 'a -> 'a -> 'a }\ninstance Combine<i32> { fn combine x = y -> x + y }\n(Combine.combine 20i32) 22",
    );
    let module = analyze_modules(&[
        (
            "Arith",
            "def add :: Add<'a> -> 'a -> 'a\nlet add = x -> y -> x + y",
        ),
        ("Main", "let f = Arith.add 20i32\nf 22"),
    ])
    .unwrap();
    llvm::emit(&module, llvm::Entry::Console).unwrap();
}

#[test]
fn on_demand_adapters_follow_partial_application_and_higher_order_use() {
    let direct = analyze(
        "def add3 :: i32 -> i32 -> i32 -> i32\nfn add3 a b c = a + b + c\ndef answer :: i32\nfn answer = add3 1 2 3",
    )
    .unwrap();
    let direct_ir = llvm::emit(&direct, llvm::Entry::Library).unwrap();
    assert_eq!(
        direct_ir,
        llvm::emit(&direct, llvm::Entry::Library).unwrap()
    );
    assert!(!direct_ir.contains("@tz.apply.Main.add3."));
    assert!(!direct_ir.contains("@tz.desc.Main.add3."));

    let partial = analyze(
        "def add3 :: i32 -> i32 -> i32 -> i32\nfn add3 a b c = a + b + c\ndef answer :: i32\nfn answer = { let f = add3 1; f 2 3 }",
    )
    .unwrap();
    let partial_ir = llvm::emit(&partial, llvm::Entry::Library).unwrap();
    assert_eq!(
        partial_ir,
        llvm::emit(&partial, llvm::Entry::Library).unwrap()
    );
    assert!(partial_ir.contains("@tz.apply.Main.add3.1("));
    assert!(partial_ir.contains("@tz.desc.Main.add3.1 = "));
    assert!(!partial_ir.contains("@tz.apply.Main.answer."));
}

#[test]
fn pr55_pipe_and_chained_multi_arg_uncurried_application() {
    let direct = analyze(
        "def add3 :: i32 -> i32 -> i32 -> i32
         fn add3 a b c = a + b + c
         def piped :: i32 -> i32
         fn piped x = x |> add3 1 2
         def chained :: i32 -> i32
         fn chained x = ((add3 1) 2) x
         def piped_chained :: i32 -> i32
         fn piped_chained x = x |> ((add3 1) 2)",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&direct, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&direct, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(!ir.contains("@tz.apply.Main.add3."), "wasm={wasm}\n{ir}");
        assert!(!ir.contains("@tz.desc.Main.add3."), "wasm={wasm}\n{ir}");
    }
}

#[test]
fn gd43_pipe_stage_borrows_temporaries_like_direct_call() {
    let source = "\
def total :: (i64 -> i64) -> ref [i64] -> i64 = \\f xs ->
    Array.fold (\\sum x -> sum + f x) 0 xs
def double :: i64 -> i64 = \\x -> x * 2
class Tag<'a> {
    def tag :: ref string -> ref 'a -> i64
}
instance Tag.Tag<[i64]> {
    fn tag s xs = String.len s + xs.length
}
def step :: ref string -> ref [i64] -> i64 = \\s xs ->
    Debug.print s
    xs.length
def main :: unit -> i32 = \\() ->
    let words = [\"red\", \"green\"]
    let joined = words |> String.join \", \"
    let doubled = [1, 2, 3] |> total (\\x -> x * 2)
    let named = [1, 2, 3] |> total double
    let found = \"abc\" |> String.find \"b\"
    let split = \"a,b\" |> String.split \",\"
    let has = \"abc\" |> String.contains \"b\"
    let rep = \"a-b\" |> String.replace \"-\" \"_\"
    let dyn_sep = words |> String.join (str 1)
    let opt = Maybe.Some words |?> String.join \", \"
    let tagged = [1i64, 2i64] |> Tag.Tag.tag \"hi\"
    let _ordered = { Debug.print \"left\"; [1, 2] } |> step ({ Debug.print \"arg\"; \"mid\" })
    do! IO.puts $\"{joined} {doubled} {named} {Maybe.or (-1) found} {split.length} {has} {rep} {dyn_sep} {Maybe.or \"\" opt} {tagged}\"
    0
";
    let module = analyze_modules(&[
        (
            "Tag.tt",
            "class Tag<'a> {\n    def tag :: ref string -> ref 'a -> i64\n}\n",
        ),
        (
            "Main.tz",
            &source.replace(
                "class Tag<'a> {\n    def tag :: ref string -> ref 'a -> i64\n}\n",
                "",
            ),
        ),
    ])
    .unwrap_or_else(|e| panic!("{e:?}"));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap()
        );
    }

    // Partial application, composition, and returning a borrow of the temporary stay E1013.
    for bad in [
        "let g = String.join \", \"\ng [\"a\", \"b\"]",
        "let f = String.join \", \" >> String.len\nf [\"a\", \"b\"]",
        "def either :: ref string -> ref string -> ref string = \\a _b -> a\nlet text = \"ok\"\n(text |> either \"ab\").length",
        // Mutex.with_lock must keep rejecting an escaping reference even through a pipe stage.
        "let m = Mutex.create [1i64]\nlet bad = (\\r -> r) |> Mutex.with_lock (ref m)\n0",
    ] {
        rejects(bad, "E1013");
    }
}

#[test]
fn gd43_pipe_rewrite_preserves_left_temporary_drop_order() {
    let source = r#"
record Lock { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Lock> {
    fn drop self =
        let atom = Arc.get (ref self.log)
        Atomic.store atom (Atomic.load atom * 10 + self.id)
}
def make_lock :: i64 -> ref Arc<Atomic<i64>> -> Lock = \id log -> Lock { id, log: Arc.share log }
def take :: ref Lock -> own Lock -> i64 = \a b -> a.id + b.id
def take_ref :: ref Lock -> ref Lock -> i64 = \a b -> a.id + b.id
def outer :: own Lock -> i64 -> i64 = \l v -> l.id + v

def case_early :: ref Arc<Atomic<i64>> -> bool -> i64 = \log stop ->
    make_lock 1 log |> take (ref ({ let held = make_lock 2 log; if stop then return 0; held }))

def case_outer :: ref Arc<Atomic<i64>> -> bool -> i64 = \log stop ->
    outer (make_lock 0 log) (make_lock 1 log |> take (ref ({ let held = make_lock 2 log; if stop then return 0; held })))

def case_borrowed_left :: ref Arc<Atomic<i64>> -> bool -> i64 = \log stop ->
    let first = make_lock 1 log
    (ref first) |> take_ref (ref ({ let held = make_lock 2 log; if stop then return 0; held }))

def read_log :: ref Arc<Atomic<i64>> -> i64 = \log ->
    Atomic.load (Arc.get log)

def run_cases :: unit -> unit = \() ->
    let log1 = Arc.new (Atomic.create 0)
    assert (case_early (ref log1) true == 0)
    assert (read_log (ref log1) == 12)

    let log2 = Arc.new (Atomic.create 0)
    assert (case_early (ref log2) false == 3)
    assert (read_log (ref log2) == 12)

    let log3 = Arc.new (Atomic.create 0)
    assert (case_outer (ref log3) true == 0)
    assert (read_log (ref log3) == 102)

    let log4 = Arc.new (Atomic.create 0)
    assert (case_borrowed_left (ref log4) true == 0)
    assert (read_log (ref log4) == 21)

test "gd43 pipe left temp drop order" =
    let start = Alloc.snapshot ()
    run_cases ()
    let used = Alloc.since start
    assert (used.allocs == used.frees)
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
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}
