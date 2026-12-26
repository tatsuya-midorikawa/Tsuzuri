//! A20 Phase 2: the effect attributes `@no_alloc`, `@no_copy`, `@no_trap` and `@terminates`:
//! where they may be written (`E1032`), the `W1008` warnings, `@no_copy` (`E1031`), generic
//! instances, and that an attribute changes no emitted IR.

use tsuzuri::check::effects::Effect;
use tsuzuri::{analyze, llvm, parser};

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";

fn accepts(source: &str) -> tsuzuri::check::CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

fn rejects(source: &str, code: &str, kind: &str) -> tsuzuri::diagnostic::Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
    error
}

#[test]
fn parses_effect_attributes_in_any_order_with_cpu() {
    let source = format!(
        "@no_copy\n@cpu [\"avx2\"]\n@no_trap\ndef f :: i64 -> i64 = \\n -> n + 1\n\
         @terminates @no_alloc\nexport pure def g :: i64 -> i64 = \\n -> n * 2\n{MAIN}"
    );
    let program = parser::parse(&source).unwrap();
    let attributes: Vec<_> = program
        .effect_attributes
        .iter()
        .map(|attribute| (attribute.function.text.as_str(), attribute.kind.name()))
        .collect();
    assert_eq!(
        attributes,
        [
            ("f", "no_copy"),
            ("f", "no_trap"),
            ("g", "terminates"),
            ("g", "no_alloc")
        ]
    );
    assert_eq!(program.cpu_attributes.len(), 1);
    let first = &program.effect_attributes[0];
    assert_eq!(&source[first.span.start..first.span.end], "@no_copy");
    accepts(&source);
}

#[test]
fn keeps_effect_attribute_names_as_identifiers() {
    let module = accepts(&format!(
        "record R {{ no_copy: i64 }}\n\
         def f :: i64 -> i64 = \\n ->\n    let no_alloc = 1\n    let terminates = 2\n    n + no_alloc + terminates\n\
         def no_trap :: R -> i64 = \\r -> r.no_copy\n{MAIN}"
    ));
    assert!(module.effects.is_none());
}

#[test]
fn rejects_misplaced_duplicate_and_extern_attributes() {
    let misplaced = "effect_attribute_misplaced";
    rejects(
        &format!("@no_alloc\nrecord R {{ x: i64 }}\n{MAIN}"),
        "E1032",
        misplaced,
    );
    rejects(
        &format!("@no_trap\nunion U = A | B\n{MAIN}"),
        "E1032",
        misplaced,
    );
    rejects(
        &format!("@no_copy\ntype T = i64\n{MAIN}"),
        "E1032",
        misplaced,
    );
    rejects(
        &format!("@no_copy\nconst limit = 4\n{MAIN}"),
        "E1032",
        misplaced,
    );
    rejects(
        &format!(
            "def f :: i64 -> i64\ndef g :: i64 -> i64 = \\n -> n\n@terminates\nfn f n = n\n{MAIN}"
        ),
        "E1032",
        misplaced,
    );
    // After a signature without a body, an attribute at the declaration's column starts the next
    // declaration instead of a constraint line.
    accepts(&format!(
        "extern \"abs\" def c_abs :: i32 -> i32\n@no_copy\ndef f :: i64 -> i64 = \\n -> n\n{MAIN}"
    ));
    rejects(
        &format!("def f :: i64 -> i64 = \\n ->\n    @no_alloc n + 1\n{MAIN}"),
        "E1032",
        misplaced,
    );
    let error = rejects(
        &format!("@no_alloc\n@no_trap\n@no_alloc\ndef f :: i64 -> i64 = \\n -> n\n{MAIN}"),
        "E1032",
        "effect_attribute_duplicate",
    );
    assert_eq!(error.span.start, "@no_alloc\n@no_trap\n".len());
    rejects(
        &format!("@no_alloc\nextern \"abs\" def c_abs :: i32 -> i32\n{MAIN}"),
        "E1032",
        "effect_attribute_on_extern",
    );
}

#[test]
fn generic_instances_keep_the_attribute() {
    let generic = "@no_copy\ndef pair :: ref 'a -> ('a * 'a) = \\x -> (deref x, deref x)\n";
    let module = accepts(&format!(
        "{generic}{MAIN}\ndef use :: i64 -> i64 = \\n ->\n    match pair (ref n) with\n    | (a, b) -> a + b\n"
    ));
    let instances: Vec<_> = module
        .functions
        .iter()
        .filter(|function| function.name.starts_with("pair"))
        .collect();
    assert!(!instances.is_empty());
    assert!(
        instances
            .iter()
            .all(|function| !function.origin.asserts.is_empty())
    );
    rejects(
        &format!(
            "{generic}def use :: ref [i64] -> i64 = \\xs ->\n    match pair xs with\n    | (a, _) -> a.length\n{MAIN}"
        ),
        "E1031",
        "effect_copy_in_no_copy",
    );
}

#[test]
fn lambdas_do_not_inherit_the_attribute() {
    let module = accepts(&format!(
        "@no_alloc\ndef twice :: i64 -> i64 = \\n ->\n    let f = \\x -> x * 2\n    f (f n)\n{MAIN}"
    ));
    for function in &module.functions {
        let attributed = !function.origin.asserts.is_empty();
        assert_eq!(
            attributed,
            function.qualified_name() == "Main.twice",
            "{}",
            function.qualified_name()
        );
    }
}

#[test]
fn no_copy_accepts_borrowing_code() {
    accepts(&format!(
        "@no_copy\ndef total :: ref [i64] -> i64 = \\xs ->\n    let mut sum = 0\n    for x in xs do\n        sum = sum + x\n    sum\n{MAIN}"
    ));
}

#[test]
fn no_copy_rejects_an_implicit_array_copy() {
    let source = format!("@no_copy\ndef copies :: ref [i64] -> [i64] = \\xs -> deref xs\n{MAIN}");
    let error = rejects(&source, "E1031", "effect_copy_in_no_copy");
    assert_eq!(&source[error.span.start..error.span.end], "deref xs");
    assert!(
        error.message.starts_with(
            "'Main.copies' is marked '@no_copy' but this expression implicitly copies every element"
        ),
        "{}",
        error.message
    );
    assert!(
        error
            .related
            .iter()
            .any(|related| related.message == "required by this attribute")
    );
}

/// A call applies its function to the first argument before it evaluates the others. Only the first
/// one therefore gets a copy of what holds the function.
#[test]
fn no_copy_rejects_the_holder_of_a_function_as_its_first_argument() {
    let source = |body: &str| {
        format!(
            "record Stage {{ one: i64 -> i64, two: i64 -> i64 -> i64, data: [i64] }}\n\
             def size :: own Stage -> i64 = \\s -> s.data.length\n\
             def count :: own [i64 -> i64 -> i64] -> i64 = \\fs -> fs.length\n\
             @no_copy\ndef f :: i64 -> i64 = \\n ->\n    \
             let s = Stage {{ one: \\x -> x + n, two: \\x y -> x + y + n, data: Array.init n (\\i -> i) }}\n    \
             let fs = [(\\(x: i64) (y: i64) -> x + y + n)]\n    \
             {body}\n{MAIN}"
        )
    };
    accepts(&source("s.two 1 (size s) + fs[0] 1 (count fs)"));
    for (body, argument) in [
        ("s.one (size s) + fs.length", "s)"),
        ("s.two (size s) 1 + fs.length", "s)"),
        ("fs[0] (count fs) 1 + s.data.length", "fs)"),
    ] {
        let source = source(body);
        let error = rejects(&source, "E1031", "effect_copy_in_no_copy");
        let at = source.rfind(argument).unwrap();
        let end = at + argument.len() - 1;
        assert_eq!(error.span.start..error.span.end, at..end, "{body}");
    }
}

#[test]
fn no_copy_follows_calls() {
    let source = format!(
        "def inner :: ref [i64] -> [i64] = \\xs -> deref xs\n\
         def middle :: ref [i64] -> i64 = \\xs -> (inner xs).length\n\
         @no_copy\ndef outer :: ref [i64] -> i64 = \\xs -> middle xs + 1\n{MAIN}"
    );
    let error = rejects(&source, "E1031", "effect_copy_in_no_copy");
    assert_eq!(&source[error.span.start..error.span.end], "middle");
    assert!(
        error.message.contains("this call reaches 'Main.middle', which implicitly copies every element (through 'Main.middle' -> 'Main.inner')"),
        "{}",
        error.message
    );
}

#[test]
fn explicit_array_copy_is_not_a_copy_effect() {
    let module = accepts(&format!(
        "@no_copy\ndef copied :: ref [i64] -> [i64] = \\xs -> Array.copy xs\n{MAIN}"
    ));
    let summaries = module.effects.as_ref().unwrap();
    let id = module
        .functions
        .iter()
        .position(|function| function.qualified_name() == "Main.copied")
        .unwrap();
    assert!(!summaries.summary(id).effects.contains(Effect::Copy));
}

#[test]
fn unchecked_generic_warns() {
    let module = accepts(&format!(
        "@no_alloc\ndef count :: ref ['a] -> i64 = \\xs -> xs.length\n{MAIN}"
    ));
    let warnings: Vec<_> = module
        .warnings
        .iter()
        .filter(|warning| warning.code == "W1008")
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, Some("effect_attribute_unchecked_generic"));
    assert_eq!(
        warnings[0].message,
        "'@no_alloc' on 'Main.count' is checked for each instantiation, and nothing instantiates it"
    );
    assert_eq!(warnings[0].span.start, 0);
}

#[test]
fn const_def_warns() {
    let module = accepts(&format!(
        "@no_trap\nconst def square :: i64 -> i64 = \\n -> n * n\nconst area: i64 = square 4\n{MAIN}"
    ));
    let warnings: Vec<_> = module
        .warnings
        .iter()
        .filter(|warning| warning.code == "W1008")
        .map(|warning| warning.kind)
        .collect();
    assert!(
        warnings.contains(&Some("effect_attribute_on_const_def")),
        "{warnings:?}"
    );
}

#[test]
fn all_four_attributes_are_available() {
    accepts(&format!(
        "@no_alloc\n@no_copy\n@no_trap\n@terminates\ndef f :: i64 -> i64 = \\n -> n * 3 + 1\n{MAIN}"
    ));
}

#[test]
fn attribute_does_not_change_ir() {
    let attributed = format!(
        "@no_alloc\n@no_trap\n@terminates\n@no_copy\ndef checksum :: ref [ubyte] -> i32u = \\bytes ->\n    let mut sum = 0i32u\n    for i in 0 .. bytes.length - 1 do\n        sum = sum * 31i32u + (bytes[i] as i32u)\n    sum\n\
         @no_trap @no_alloc\ndef safe :: ref [i64] -> i64 -> i64 = \\xs i -> if i < 0 || i >= xs.length then 0 else xs[i]\n{MAIN}"
    );
    // The same text with each attribute replaced by a comment of its length, so that every other
    // span stays where it was.
    let mut plain = attributed.clone();
    for name in ["@no_alloc", "@no_trap", "@terminates", "@no_copy"] {
        plain = plain.replace(name, &format!("//{}", " ".repeat(name.len() - 2)));
    }
    let emit = |source: &str| {
        let module = accepts(source);
        llvm::emit(&module, llvm::Entry::Library).unwrap()
    };
    let with = emit(&attributed);
    assert!(accepts(&attributed).effects.is_some());
    assert_eq!(emit(&plain), with);
    assert_eq!(with, emit(&attributed));
}

/// Review of #63: the attribute of the next declaration may follow the constraint lines of a
/// signature without a body; the constraint lines' indentation does not apply to it.
#[test]
fn an_attribute_after_constraint_lines_starts_the_next_declaration() {
    let source = "def show_it :: 'a -> string\n    @'a: Display\n@no_copy\ndef twice :: i64 -> i64 = \\x -> x * 2\nfn show_it value = str value\n";
    tsuzuri::analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    // A misindented constraint line is still refused.
    let error = tsuzuri::analyze(
        "def show_it :: 'a -> string\n    @'a: Display\n  @'a: Eq\nfn show_it value = str value\n",
    )
    .unwrap_err();
    assert_eq!(error.code, "E0002", "{}", error.message);
}

/// Review of #63: a function drops the owned parameters that its body does not move on, so
/// their destructors are among its effects even when no expression names them.
#[test]
fn unused_owned_parameters_run_their_destructors() {
    let trapping = "record R { id: i64 }\ninstance Drop<R> { fn drop r = ignore (10 / r.id) }\n";
    let error = rejects(
        &format!("{trapping}@no_trap\ndef discard :: own R -> i64 = \\_r -> 0\n{MAIN}"),
        "E1031",
        "effect_trap_in_no_trap",
    );
    assert!(
        error.message.contains("'Main.discard'"),
        "{}",
        error.message
    );
    let allocating = "record R { id: i64 }\ninstance Drop<R> { fn drop r = ignore ((Array.init r.id (\\i -> i)).length) }\n";
    rejects(
        &format!("{allocating}@no_alloc\ndef discard :: own R -> i64 = \\_r -> 0\n{MAIN}"),
        "E1031",
        "effect_alloc_in_no_alloc",
    );
    // A borrowed parameter is dropped by its owner, not here.
    accepts(&format!(
        "{trapping}@no_trap\ndef peek :: ref R -> i64 = \\_r -> 0\n{MAIN}"
    ));
}

/// GC36: reading a borrowed value or dropping a weak reference does not run the target's `Drop`;
/// values destroyed by `Anchor.read` / `Anchor.read_shared` still count their `Drop`.
#[test]
fn drops_that_never_run_are_not_counted_and_anchor_reads_count_drops() {
    let guard =
        "record Guard { level: i64 }\ninstance Drop<Guard> { fn drop g = assert (g.level >= 0) }\n";
    let alloc_guard = "record Guard { level: i64 }\ninstance Drop<Guard> { fn drop g = ignore ((Array.init g.level (\\i -> i)).length) }\n";

    // Accepted reads and weak-reference drops.
    tsuzuri::analyze_current(
        r#"record Guard { level: i64 }
instance Drop<Guard> { fn drop g = assert (g.level >= 0) }
record Holder { g: Guard, tag: i64 }
record WeakBox { w: Rc.Weak<Guard> }

@no_trap
@terminates
def level :: ref Guard -> i64 = \g -> g.level

@no_trap
def read_shapes :: ref [Guard] -> ref Maybe<Guard> -> ref Arc<Guard> -> ref Holder -> ref mut Guard -> i64 = \gs mg a h gm ->
    let mut total = gs.length
    if gs.length > 0 then total = total + gs[0].level
    for g in gs do total = total + g.level
    let mv = match mg with | Some g -> g.level | None -> 0
    gm.level = 1
    total + mv + (Arc.get a).level + h.tag

@no_trap
def forget_rc_weak :: own Rc.Weak<Guard> -> i64 = \_w -> 0

@no_trap
def forget_arc_weak :: own Arc.Weak<Guard> -> i64 = \_w -> 0

@no_trap
def forget_weak_box :: own WeakBox -> i64 = \_b -> 0

def main :: unit -> i32 = \() -> 0
"#,
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    tsuzuri::analyze_current(&format!(
        "{alloc_guard}@no_alloc\ndef level :: ref Guard -> i64 = \\g -> g.level\n{MAIN}"
    ))
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    // Rejected actual drops (including `Anchor.read_shared` even when callback ignores the value).
    for (label, source) in [
        (
            "own Guard unused",
            format!("{guard}@no_trap\ndef f :: own Guard -> i64 = \\_g -> 0\n{MAIN}"),
        ),
        (
            "own Guard read then dropped",
            format!("{guard}@no_trap\ndef f :: own Guard -> i64 = \\g -> g.level\n{MAIN}"),
        ),
        (
            "own Maybe<Guard>",
            format!("{guard}@no_trap\ndef f :: own Maybe<Guard> -> i64 = \\_m -> 0\n{MAIN}"),
        ),
        (
            "own [Guard]",
            format!("{guard}@no_trap\ndef f :: own [Guard] -> i64 = \\_gs -> 0\n{MAIN}"),
        ),
        (
            "own Rc<Guard>",
            format!("{guard}@no_trap\ndef f :: own Rc<Guard> -> i64 = \\_r -> 0\n{MAIN}"),
        ),
        (
            "local Guard created",
            format!(
                "{guard}@no_trap\ndef f :: i64 -> i64 = \\n ->\n    let g = Guard {{ level: n }}\n    g.level\n{MAIN}"
            ),
        ),
        (
            "overwrite ref mut with new Guard",
            format!(
                "{guard}@no_trap\ndef f :: ref mut Guard -> i64 -> unit = \\g n -> deref g = Guard {{ level: n }}\n{MAIN}"
            ),
        ),
        (
            "overwrite ref mut with own Guard",
            format!(
                "{guard}@no_trap\ndef f :: ref mut Guard -> own Guard -> unit = \\g next -> deref g = next\n{MAIN}"
            ),
        ),
        (
            "Vec.clear_mut",
            format!(
                "{guard}@no_trap\ndef f :: ref mut Vec<Guard> -> unit = \\v -> Vec.clear_mut v\n{MAIN}"
            ),
        ),
        (
            "ignore Vec.pop_mut",
            format!(
                "{guard}@no_trap\ndef f :: ref mut Vec<Guard> -> unit = \\v -> ignore (Vec.pop_mut v)\n{MAIN}"
            ),
        ),
        (
            "ignore Channel.try_recv",
            format!(
                "{guard}@no_trap\ndef f :: ref Channel<Guard> -> unit = \\ch -> ignore (Channel.try_recv ch)\n{MAIN}"
            ),
        ),
        (
            "discard Rc.upgrade",
            format!(
                "{guard}@no_trap\ndef f :: ref Rc.Weak<Guard> -> i64 = \\w ->\n    ignore (Rc.upgrade w)\n    0\n{MAIN}"
            ),
        ),
        (
            "Array.fold callback dropping Guard",
            format!(
                "{guard}@no_trap\ndef f :: ref [i64] -> i64 = \\xs -> Array.fold (\\acc n -> acc + (Guard {{ level: n }}).level) 0 xs\n{MAIN}"
            ),
        ),
        (
            "Anchor.read_shared reading Guard",
            format!(
                "{guard}@no_trap\ndef f :: i64 -> Result<i64, Anchor.Error> = \\key -> Anchor.read_shared (\\(g: ref Guard) -> g.level) key\n{MAIN}"
            ),
        ),
        (
            "Anchor.read_shared ignoring Guard",
            format!(
                "{guard}@no_trap\ndef f :: i64 -> Result<i64, Anchor.Error> = \\key -> Anchor.read_shared (\\(_g: ref Guard) -> 1) key\n{MAIN}"
            ),
        ),
    ] {
        let err = tsuzuri::analyze_current(&source)
            .expect_err(&format!("{label}: expected E1031\n{source}"));
        assert_eq!(err.code, "E1031", "{label}: {}", err.message);
        assert_eq!(
            err.kind,
            Some("effect_trap_in_no_trap"),
            "{label}: {}",
            err.message
        );
    }

    let alloc_err = tsuzuri::analyze_current(&format!(
        "{alloc_guard}@no_alloc\ndef f :: own Guard -> i64 = \\_g -> 0\n{MAIN}"
    ))
    .unwrap_err();
    assert_eq!(alloc_err.code, "E1031", "{}", alloc_err.message);
    assert_eq!(alloc_err.kind, Some("effect_alloc_in_no_alloc"));
}

/// GC35 A & B: dropping values whose types hide user `Drop`s (closures, `dyn`, `Owned.Function`,
/// `IO`, `Seq`, `Timer`, `Context.AfterFunc`, and runtime handles such as `Channel`/`Anchor.Shared`)
/// is rejected when the program contains a `Drop` violating the attribute, and accepted otherwise.
#[test]
fn hidden_drops_in_opaque_values_and_runtime_handles_are_checked() {
    let lease = "record Lease { taken: i64, returned: i64 }\ninstance Drop<Lease> { fn drop lease = assert (lease.taken == lease.returned) }\n";
    let alloc_lease = "record Lease { taken: i64, returned: i64 }\ninstance Drop<Lease> { fn drop lease = ignore ((Array.init lease.taken (\\i -> i)).length) }\n";
    let spin_lease = "record Lease { taken: i64, returned: i64 }\ninstance Drop<Lease> { fn drop lease = { let mut i = lease.taken; while i > 0 do i = i - 1 } }\n";
    let noop_lease = "record Lease { taken: i64, returned: i64 }\ninstance Drop<Lease> { fn drop _lease = () }\n";

    let reject = |label: &str, source: &str| {
        let err = tsuzuri::analyze_current(source)
            .expect_err(&format!("{label}: expected E1031\n{source}"));
        assert_eq!(err.code, "E1031", "{label}: {}", err.message);
    };

    // A & B under @no_trap.
    for (label, sig) in [
        (
            "Owned.Function",
            "own Owned.Function<i64, i64> -> i64 = \\_work -> 0",
        ),
        ("function value", "own (i64 -> i64) -> i64 = \\_f -> 0"),
        ("IO", "own IO<i64> -> i64 = \\_io -> 0"),
        ("Seq", "own Seq<i64> -> i64 = \\_s -> 0"),
        ("dyn Display", "own dyn Display -> i64 = \\_d -> 0"),
        ("Maybe fn", "own Maybe<i64 -> i64> -> i64 = \\_m -> 0"),
        ("Timer", "own Timer -> i64 = \\_t -> 0"),
        (
            "Context.AfterFunc",
            "own Context.AfterFunc -> i64 = \\_a -> 0",
        ),
        ("Channel", "own Channel<Lease> -> i64 = \\_ch -> 0"),
        ("SendOnly", "own SendOnly<Lease> -> i64 = \\_ch -> 0"),
        ("ReceiveOnly", "own ReceiveOnly<Lease> -> i64 = \\_ch -> 0"),
        (
            "DataChannel.Sender",
            "own DataChannel.Sender<Lease> -> i64 = \\_ch -> 0",
        ),
        (
            "DataChannel.Receiver",
            "own DataChannel.Receiver<Lease> -> i64 = \\_ch -> 0",
        ),
        ("Job", "own Job<Lease> -> i64 = \\_j -> 0"),
        ("ErrGroup", "own ErrGroup<Lease> -> i64 = \\_g -> 0"),
        (
            "Anchor.Shared",
            "own Anchor.Shared<Lease> -> i64 = \\_a -> 0",
        ),
        (
            "Arc<Channel<Lease>>",
            "own Arc<Channel<Lease>> -> i64 = \\_a -> 0",
        ),
        (
            "Anchor.release_shared",
            "i64 -> unit = \\key -> ignore (Anchor.release_shared key)",
        ),
        (
            "Vec.clear_mut fn",
            "ref mut Vec<i64 -> i64> -> unit = \\v -> Vec.clear_mut v",
        ),
    ] {
        reject(
            label,
            &format!("{lease}@no_trap\ndef skip :: {sig}\n{MAIN}"),
        );
    }

    reject(
        "record fn overwrite",
        &format!(
            "{lease}record BoxFn {{ run: i64 -> i64 }}\n@no_trap\ndef f :: ref mut BoxFn -> unit = \\b -> b.run = (\\x -> x)\n{MAIN}"
        ),
    );
    reject(
        "Array.write fn under @no_alloc",
        &format!(
            "{alloc_lease}@no_alloc\ndef f :: ref mut [i64 -> i64] -> unit = \\fs -> Array.write 0 (\\x -> x) fs\n{MAIN}"
        ),
    );
    reject(
        "index assign fn under @no_alloc",
        &format!(
            "{alloc_lease}@no_alloc\ndef f :: ref mut [i64 -> i64] -> unit = \\fs -> fs[0] = (\\x -> x)\n{MAIN}"
        ),
    );
    reject(
        "Vec.pop_mut fn under @no_alloc",
        &format!(
            "{alloc_lease}@no_alloc\ndef f :: ref mut Vec<i64 -> i64> -> i64 = \\v -> match Vec.pop_mut v with | Some _ -> 1 | None -> 0\n{MAIN}"
        ),
    );
    reject(
        "select recv _f under @no_alloc",
        &format!(
            "{alloc_lease}@no_alloc\ndef f :: ref Channel<Owned.Function<i64, i64>> -> i64 = \\ch -> select | recv _g from ch -> 1 | default -> 0\n{MAIN}"
        ),
    );
    reject(
        "for _f in ch under @no_alloc",
        &format!(
            "{alloc_lease}@no_alloc\ndef f :: ref Channel<Owned.Function<i64, i64>> -> i64 = \\ch ->\n    let mut n = 0\n    for _g in ch do n = n + 1\n    n\n{MAIN}"
        ),
    );
    reject(
        "own fn under @terminates with while Drop",
        &format!(
            "{spin_lease}@terminates\ndef skip :: own (i64 -> i64) -> i64 = \\_f -> 0\n{MAIN}"
        ),
    );
    reject(
        "own Arc<Channel<i64 -> i64>> under @terminates with while Drop",
        &format!(
            "{spin_lease}@terminates\ndef skip :: own Arc<Channel<i64 -> i64>> -> i64 = \\_ch -> 0\n{MAIN}"
        ),
    );

    // D1: accepted when Drop is a no-op or absent, and for non-dropping / closed patterns even
    // when a trapping `Lease` Drop exists in the program.
    tsuzuri::analyze_current(&format!(
        "{noop_lease}\
         @no_trap\ndef skip :: own Owned.Function<i64, i64> -> i64 = \\_work -> 0\n\
         @no_alloc\ndef apply :: own (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
         def user_apply :: i64 -> i64 = \\n -> apply (\\x -> x) n\n\
         def take :: own (i64 -> i64) -> i64 = \\g -> g 1\n\
         @no_trap\ndef run :: ((i64 -> i64) -> i64) -> i64 = \\k -> k (\\x -> x)\n\
         def user_run :: unit -> i64 = \\() -> run take\n\
         {MAIN}"
    ))
    .unwrap_or_else(|e| panic!("noop_lease: {}: {}", e.code, e.message));

    tsuzuri::analyze_current(
        r#"record Lease { taken: i64, returned: i64 }
instance Drop<Lease> { fn drop lease = assert (lease.taken == lease.returned) }
record BoxFn { n: i64, run: i64 -> i64 }

@no_trap
def borrow_fn :: ref (i64 -> i64) -> i64 = \f -> (deref f) 1

@no_trap
def fold_with_lambda :: ref [i64] -> i64 -> i64 = \xs n ->
    let _ = Int.max n
    Array.fold (\acc x -> acc + x) 0 xs

@no_trap
def chan_len :: ref Channel<Lease> -> i64 = \ch -> Channel.len ch

@no_trap
def discard_io :: i64 -> i64 = \n ->
    let _ = IO.pure n
    n

@no_trap
def drop_i64_chan :: own Channel<i64> -> i64 = \_ch -> 0

@no_trap
def share_arc_fn :: ref Arc<BoxFn> -> i64 = \a -> (Arc.get (ref (Arc.share a))).n

@no_trap
def clone_vec_fn :: ref Vec<i64 -> i64> -> i64 = \v -> Vec.len (ref (Vec.clone v))

def main :: unit -> i32 = \() -> 0
"#,
    )
    .unwrap_or_else(|e| panic!("accepted with lease: {}: {}", e.code, e.message));
}

/// Review of #63: `Os.__write` and `Os.__open` copy the path into the C heap and may wait for the
/// other end of a FIFO, so the `File` functions that reach them allocate and may not terminate.
#[test]
fn file_writes_and_opens_allocate_and_may_wait() {
    for call in [
        "File.writes \"out.txt\" \"text\"",
        "File.open \"out.txt\" File.Write",
    ] {
        let source = format!(
            "@terminates\ndef save :: unit -> i64 = \\() ->\n    let action = {call}\n    0\n{MAIN}"
        );
        let error = rejects(&source, "E1031", "effect_diverge_in_terminates");
        assert!(error.message.contains("'Main.save'"), "{}", error.message);
    }
}

#[test]
fn attributes_after_a_bodyless_signature_start_the_next_declaration() {
    let ext = "@trusted\nextern \"abs\" def c_abs :: i32 -> i32\n";
    let body_def = "def g :: i32 -> i32 = \\x -> x\n";
    let main_abs = "def main :: unit -> i32 = \\() -> c_abs (0i32 - 5i32)\n";

    // Accepted forms after a bodyless signature (b1..b5, b7, plus @c_layout feeding extern view).
    accepts(&format!(
        "{ext}@c_layout\nrecord P {{ x: i32, y: i32 }}\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@c_layout(pack = 1)\nrecord P {{ x: i32, y: i32 }}\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@c_layout\nrecord Q {{ tag: i8, x: i32 }}\n@trusted\nextern view def read_q :: ExternAddr -> Q\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@literal def K :: i64 = 3\ndef main :: unit -> i32 = \\() -> c_abs (0i32 - 5i32) + (K as i32)\n"
    ));
    accepts(&format!(
        "{ext}\n@c_layout\nrecord P {{ x: i32, y: i32 }}\n{main_abs}"
    ));
    accepts(
        "def id :: i32 -> i32\n@c_layout\nrecord P { x: i32, y: i32 }\nfn id x = x\ndef main :: unit -> i32 = \\() -> id 0i32\n",
    );
    accepts(&format!("{ext}@checked (c_abs (0i32 - 5i32) + 1i32)\n"));

    // Previously accepted forms stay accepted (a1..a5, c2).
    accepts(&format!(
        "{ext}@trusted\nextern \"labs\" def c_labs :: i64 -> i64\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@no_alloc\ndef f :: i32 -> i32 = \\x -> x\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@count(1, none)\n@trusted\nextern \"memset\" def c_memset :: ref mut [i32u] -> i32 -> i64u -> i64\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}@cpu [\"avx2\"]\ndef f :: i32 -> i32 = \\x -> x\n{main_abs}"
    ));
    accepts(&format!(
        "{ext}/// A point.\n@c_layout\nrecord P {{ x: i32, y: i32 }}\n{main_abs}"
    ));
    accepts(
        "def id :: 'a -> 'a\n    @'a : Eq\nfn id x = x\ndef main :: unit -> i32 = \\() -> id 0i32\n",
    );

    // Constraint indentation and indented '@ident' diagnostics are unchanged (c1, c3).
    rejects(
        "def id :: 'a -> 'a\n@'a : Eq\nfn id x = x\ndef main :: unit -> i32 = \\() -> id 0i32\n",
        "E0002",
        "constraint_line_indentation",
    );
    rejects(
        &format!("{ext}    @trusted\nextern \"labs\" def c_labs :: i64 -> i64\n{main_abs}"),
        "E0002",
        "expected_token",
    );

    // Rejected '@ident' at declaration column matches the diagnostic after a bodied def (b8..b11 vs r8..r11).
    for (tail, code, kind) in [
        (
            format!("@foo\n{MAIN}"),
            "E0002",
            "expected_expression_after_attribute",
        ),
        (
            format!("@requires true\n{MAIN}"),
            "E1033",
            "contract_misplaced",
        ),
        (
            format!("@alias foo\n{MAIN}"),
            "E1018",
            "alias_outside_builder_file",
        ),
        (
            format!("@c_layout\ndef f :: i32 -> i32 = \\x -> x\n{MAIN}"),
            "E0002",
            "misplaced_c_layout_attribute",
        ),
    ] {
        let s1 = format!("{ext}{tail}");
        let s2 = format!("{body_def}{tail}");
        let after_bodyless = tsuzuri::analyze_modules(&[("Main.tz", &s1)]).expect_err(&s1);
        let after_bodied = tsuzuri::analyze_modules(&[("Main.tz", &s2)]).expect_err(&s2);
        assert_eq!(
            after_bodyless.code, code,
            "{s1}\n{}",
            after_bodyless.message
        );
        assert_eq!(
            after_bodyless.kind,
            Some(kind),
            "{s1}\n{}",
            after_bodyless.message
        );
        assert_eq!(after_bodied.code, code, "{s2}\n{}", after_bodied.message);
        assert_eq!(
            after_bodied.kind,
            Some(kind),
            "{s2}\n{}",
            after_bodied.message
        );
        assert_eq!(after_bodyless.message, after_bodied.message);
    }

    // Class body method signature (k1 vs k2).
    let k1 = rejects(
        &format!(
            "class Sized<'a> {{\n    def size :: 'a -> i64\n    @trusted\n    def other :: 'a -> i64\n}}\n{MAIN}"
        ),
        "E0002",
        "expected_token",
    );
    let k2 = rejects(
        &format!(
            "class Sized<'a> {{\n    def size :: 'a -> i64\n    @c_layout\n    def other :: 'a -> i64\n}}\n{MAIN}"
        ),
        "E0002",
        "expected_token",
    );
    assert_eq!(k1.message, k2.message);
}

#[test]
fn no_copy_accepts_list_cons_tail_handoff() {
    let source = format!(
        "@no_copy\n\
         def rec by_pattern :: own [|i64|] -> own i64 -> i64 = \\xs acc ->\n\
             match xs with\n\
             | [||] -> acc\n\
             | v :: rest -> by_pattern rest (acc + v)\n\
         {MAIN}"
    );
    accepts(&source);
}

#[test]
fn no_copy_rejects_when_guard_lambda_capture_of_pattern_binding() {
    let source = format!(
        "@no_copy\n\
         def t :: own i64 -> i64 = \\n ->\n\
             match Some [n, n + 1, n * 2] with\n\
             | Some xs when (Array.fold (\\(acc: i64) (i: i64) -> (acc + xs[i]) % 1000003) 0 [0, 1, 2]) % 2 == 0 -> 7\n\
             | Some _ -> n\n\
             | None -> n\n\
         {MAIN}"
    );
    let error = rejects(&source, "E1031", "effect_copy_in_no_copy");
    let xs_start = source.find("Some xs").unwrap() + 5;
    assert_eq!(error.span.start..error.span.end, xs_start..xs_start + 2);
}

#[test]
fn gd44_diagnostics_avoid_internal_generated_and_host_names() {
    let assert_clean = |err: &tsuzuri::diagnostic::Diagnostic, label: &str| {
        assert!(
            !err.message.contains('$') && !err.message.contains("tsuzuri_host_"),
            "{label}: message leaked internal name: {}",
            err.message
        );
        for rel in &err.related {
            assert!(
                !rel.message.contains('$') && !rel.message.contains("tsuzuri_host_"),
                "{label}: related leaked internal name: {}",
                rel.message
            );
        }
    };

    // Exact reproducer B: instance Drop method in @no_trap.
    let drop_src = "\
record Ratio { by: i32 }
instance Drop<Ratio> { fn drop r = assert (100 / r.by != 1000) }
@no_trap
def dropped :: i32 -> i32 = \\n ->
    let _r = Ratio { by: n }
    n
def main :: unit -> i32 = \\() -> dropped 1
";
    let drop_err = rejects(drop_src, "E1031", "effect_trap_in_no_trap");
    assert!(
        drop_err.message.contains(
            "but this call reaches the instance method 'drop', which divides by a value that may be zero;"
        ),
        "{drop_err:?}"
    );
    assert!(
        drop_err
            .related
            .iter()
            .any(|r| r.message == "calls the instance method 'drop'"),
        "{drop_err:?}"
    );
    assert_clean(&drop_err, "drop");

    // Table shapes: instance Add, lambda, let-bound lambda, intrinsic adapter, recursive eq,
    // contract extern eq, intrinsic Div/Display, str (to_string), union case, @requires,
    // pure def Debug.print, pure def extern eq.
    let cases = [
        (
            "instance_add",
            "record Num { v: i32 }\ninstance Add<Num> { fn add a b = Num { v: 100 / (a.v + b.v) } }\ndef total :: ref Num -> ref Num -> Num = \\a b -> deref a + deref b\n@no_trap\ndef go :: ref Num -> ref Num -> Num = \\a b -> total a b\n{MAIN}",
            "E1031",
        ),
        (
            "lambda",
            "def twice :: (i32 -> i32) -> i32 -> i32 = \\f x -> f (f x)\n@no_trap\ndef go :: i32 -> i32 = \\k -> twice (\\x -> 100 / x) k\n{MAIN}",
            "E1031",
        ),
        (
            "let_lambda",
            "def twice :: (i32 -> i32) -> i32 -> i32 = \\f x -> f (f x)\n@no_trap\ndef outer :: i32 -> i32 = \\k ->\n    let g = \\x -> 100 / x\n    twice g k\n{MAIN}",
            "E1031",
        ),
        (
            "adapter_add",
            "record Num { v: i32 }\ninstance Add<Num> { fn add a b = Num { v: 100 / (a.v + b.v) } }\ndef apply2 :: (Num -> Num -> Num) -> Num -> Num = \\f x -> f x x\n@no_trap\ndef go :: Num -> Num = \\k -> apply2 Add.add k\n{MAIN}",
            "E1031",
        ),
        (
            "intrinsic_div",
            "def apply2 :: (i32 -> i32 -> i32) -> i32 -> i32 = \\f x -> f x x\n@no_trap\ndef go :: i32 -> i32 = \\k -> apply2 Div.div k\n{MAIN}",
            "E1031",
        ),
        (
            "intrinsic_display",
            "def apply1 :: (ref i32 -> string) -> ref i32 -> string = \\f x -> f x\n@no_alloc\ndef go :: ref i32 -> string = \\x -> apply1 Display.display x\n{MAIN}",
            "E1031",
        ),
        (
            "recursive_eq",
            "record Box { v: i32 }\ninstance Eq<Box> {\n    fn eq a b = deref a == deref b\n    fn ne a b = false\n}\n{MAIN}",
            "E1019",
        ),
        (
            "contract_eq_extern",
            "extern \"host_id\" def host_id :: i32 -> i32\nrecord Box { v: i32 }\ninstance Eq<Box> {\n    fn eq a b = host_id a.v == host_id b.v\n    fn ne a b = !(Eq.eq a b)\n}\ndef check_box :: ref Box -> ref Box -> i32 = \\a b ->\n    @requires (deref a == deref b)\n    a.v\n{MAIN}",
            "E1033",
        ),
        (
            "to_string",
            "record Bad { v: i32 }\ninstance Display<Bad> { fn display b = str (100 / b.v) }\n@no_trap\ndef go :: Bad -> string = \\b -> str b\n{MAIN}",
            "E1031",
        ),
        (
            "case_ctor",
            "union Tree = Leaf | Node of Tree * i32\ndef mk :: (Tree * i32 -> Tree) -> Tree = \\f -> f (Leaf, 1)\n@no_alloc\ndef go :: unit -> Tree = \\() -> mk Node\n{MAIN}",
            "E1031",
        ),
        (
            "requires_trap",
            "def half :: i32 -> i32 = \\x ->\n    @requires (x > 0)\n    x\n@no_trap\ndef go :: i32 -> i32 = \\x -> half x\n{MAIN}",
            "E1031",
        ),
        (
            "pure_debug_print",
            "pure def go :: string -> unit = \\a -> Debug.print a\n{MAIN}",
            "E1029",
        ),
        (
            "pure_eq_extern",
            "extern \"host_id\" def host_id :: i32 -> i32\nrecord Box { v: i32 }\ninstance Eq<Box> {\n    fn eq a b = host_id a.v == host_id b.v\n    fn ne a b = !(Eq.eq a b)\n}\npure def go :: ref Box -> ref Box -> bool = \\a b -> deref a == deref b\n{MAIN}",
            "E1029",
        ),
    ];
    for (label, template, code) in cases {
        let src = template.replace("{MAIN}", MAIN);
        let err = analyze(&src).expect_err(&format!("{label}: expected {code}"));
        assert_eq!(err.code, code, "{label}: {err:?}");
        assert_clean(&err, label);
    }
}

#[test]
fn gd90_self_tail_forwarded_function_carriers_are_not_copies() {
    let repro = "\
record Ops { step: i64 -> i64, table: [i64] }
@no_alloc
def rec h1 :: own (i64 -> i64) -> i64 -> i64 -> i64
fn rec h1 step acc n = if n == 0 then acc else h1 step (acc + 1) (n - 1)
@no_copy
def rec h2 :: own Ops -> i64 -> i64 -> i64
fn rec h2 ops acc n = if n == 0 then acc else h2 ops (acc + 1) (n - 1)
@no_alloc
def caller :: own (i64 -> i64) -> i64 -> i64 = \\f n -> h1 f 0 n
let base = [3, 4]
Debug.print (h1 (\\x -> x + base[0]) 0 5)
Debug.print (h2 (Ops { step: \\x -> x + base[1], table: [1, 2] }) 0 5)
";
    let with_attr = accepts(repro);
    let plain = repro
        .replace("@no_alloc", "//       ")
        .replace("@no_copy", "//      ");
    let without_attr = accepts(&plain);
    assert_eq!(
        llvm::emit(&with_attr, llvm::Entry::Library).unwrap(),
        llvm::emit(&without_attr, llvm::Entry::Library).unwrap()
    );

    // Table t1..t6, c1..c5, and unannotated local `let rec`.
    for src in [
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t1 :: own ((i64 -> i64) * i64) -> i64 -> i64 -> i64\nfn rec t1 p acc n = if n == 0 then acc else t1 p (acc + 1) (n - 1)\nDebug.print (t1 (adder 1, 7) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t2 :: own [i64 -> i64; 2] -> i64 -> i64 -> i64\nfn rec t2 fs acc n = if n == 0 then acc else t2 fs (acc + 1) (n - 1)\nDebug.print (t2 [adder 1, adder 2] 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t3 :: own (i64 -> i64) -> i64 -> bool\nfn rec t3 f n = n > 0 && t3 f (n - 1)\nDebug.print (t3 (adder 1) 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t4 :: i64 -> i64 -> own (i64 -> i64) -> i64\nfn rec t4 acc n f = if n == 0 then acc else t4 (acc + 1) (n - 1) f\nDebug.print (t4 0 5 (adder 1))\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t5 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec t5 f acc n = if n == 0 then acc else t5 f (f acc) (n - 1)\nDebug.print (t5 (adder 1) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t6 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec t6 f acc n = if n == 0 then acc else t6 f (acc + 1) (n - 1)\nDebug.print (t6 (\\x -> x + 1) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec c1 :: ref (i64 -> i64) -> i64 -> i64 -> i64\nfn rec c1 f acc n = if n == 0 then acc else c1 f (acc + 1) (n - 1)\nDebug.print (c1 (adder 1) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec c2 :: (i64 -> i64) -> i64 -> i64 -> i64\nfn rec c2 f acc n = if n == 0 then acc else c2 f (f acc) (n - 1)\nDebug.print (c2 (adder 1) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec c3 :: own (i64 -> i64) -> own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec c3 f g acc n = if n == 0 then acc else c3 g f (acc + 1) (n - 1)\nDebug.print (c3 (adder 1) (adder 2) 0 5)\n",
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec c4 :: own (i64 -> i64) -> i64 -> i64\nfn rec c4 f n = if n == 0 then 0 else 1 + c4 f (n - 1)\nDebug.print (c4 (adder 1) 5)\n",
        "@no_copy\ndef rec c5 :: own [i64] -> i64 -> i64 -> i64\nfn rec c5 xs acc n = if n == 0 then acc else c5 xs (acc + 1) (n - 1)\nDebug.print (c5 [1, 2] 0 5)\n",
        "@no_alloc\ndef local_rec :: own (i64 -> i64) -> i64 -> i64 = \\f n ->\n    let rec go = \\s acc m -> if m == 0 then acc else go s (acc + 1) (m - 1)\n    go f 0 n\nDebug.print (local_rec (\\x -> x + 1) 5)\n",
    ] {
        accepts(src);
    }

    // Explicit `return` makes t5 a normal call that really copies `f`.
    rejects(
        "def adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\n@no_alloc\ndef rec t5 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec t5 f acc n = if n == 0 then acc else return t5 f (f acc) (n - 1)\nDebug.print (t5 (adder 1) 0 5)\n",
        "E1031",
        "effect_alloc_in_no_alloc",
    );

    // s1..s3 still reject at the `consume f n` argument.
    for (src, needle) in [
        (
            "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\n@no_alloc\ndef rec s1 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec s1 f acc n = if n == 0 then acc else s1 f (acc + consume f n) (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s1 (adder 1) 0 5)\n",
            "consume f n",
        ),
        (
            "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\n@no_alloc\ndef rec s2 :: i64 -> own (i64 -> i64) -> i64 -> i64\nfn rec s2 acc f n = if n == 0 then acc else s2 (acc + consume f n) f (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s2 0 (adder 1) 5)\n",
            "consume f n",
        ),
        (
            "def consume :: own (i64 -> i64) -> i64 -> i64 = \\f n -> f n\n@no_alloc\ndef rec s3 :: own (i64 -> i64) -> i64 -> i64 -> i64\nfn rec s3 f acc n =\n    if n == 0 then acc\n    else\n        let v = consume f n\n        s3 f (acc + v) (n - 1)\ndef adder :: i64 -> (i64 -> i64) = \\k -> \\x -> x + k\nDebug.print (s3 (adder 1) 0 5)\n",
            "consume f n",
        ),
    ] {
        let error = rejects(src, "E1031", "effect_alloc_in_no_alloc");
        let at = src.find(needle).unwrap() + "consume ".len();
        assert_eq!(error.span.start, at, "{src}\n{error:?}");
    }
}
