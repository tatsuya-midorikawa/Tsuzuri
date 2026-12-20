//! PR70 Phase 1: Typed-AST simplification IR tests (`llvm::emit_simplified`).
//!
//! Verifies that known-function propagation, lambda/higher-order inlining, capture embedding, and
//! cleanup eliminate closure allocations and indirect calls for State builders, `let`-bound
//! callbacks, and `f >> g` pipelines, while leaving imperative code unchanged and keeping bare
//! `llvm::emit_with_options` unaltered (D6).

use tsuzuri::analyze;
use tsuzuri::llvm;

fn options() -> llvm::EmitOptions {
    llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    }
}

fn function_body<'a>(ir: &'a str, needle: &str) -> &'a str {
    let at = ir
        .find(needle)
        .unwrap_or_else(|| panic!("missing function {needle} in IR"));
    let start = ir[..at].rfind("define ").unwrap();
    let end = start + ir[start..].find("\n}\n").unwrap() + 3;
    &ir[start..end]
}

#[test]
fn state_builder_eliminates_allocs_and_indirect_calls() {
    let source = "\
record StState { total: i64, count: i64 }

def st_return :: i64 -> (StState -> (i64 * StState)) = \\a -> \\s -> (a, s)
def st_bind :: (StState -> (i64 * StState)) -> (i64 -> (StState -> (i64 * StState))) -> (StState -> (i64 * StState)) = \\m next -> \\s ->
    let (a, s1) = m s
    (next a) s1
def st_get :: StState -> (StState * StState) = \\s -> (s, s)
def st_step :: i64 -> (StState -> (i64 * StState)) = \\v ->
    st_bind (\\s -> (s.total, s)) (\\t ->
        st_bind (\\s -> (s.count, s)) (\\c ->
            \\s -> (v, StState { total: t + v, count: c + 1 })))

def run_state :: ref [i64] -> i64 = \\items ->
    let mut s = StState { total: 0, count: 0 }
    for v in items do
        let (_, next) = (st_step v) s
        s = next
    s.total + s.count
";
    let module = analyze(source).expect("state builder source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let body = function_body(&sim, "@tz.fn.Main.run_state(");
    assert!(
        !body.contains("@tz.alloc("),
        "simplified run_state must not allocate closures:\n{body}"
    );
    assert!(
        !body.contains("%tz.closure"),
        "simplified run_state must not call through closure descriptors:\n{body}"
    );
}

#[test]
fn let_bound_and_composed_callbacks_fuse_without_alloc() {
    let source = "\
def triple :: i64 -> i64 = \\x -> x * 3
def inc :: i64 -> i64 = \\x -> x + 1

def run_let_cb :: ref [i64] -> i64 = \\items ->
    let keep: i64 -> bool = \\x -> x % 2 == 0
    let scale: i64 -> i64 = \\x -> x * 3 + 1
    items
        |> Array.filter keep
        |> Array.map scale
        |> Array.fold (\\acc x -> acc + x) 0

def run_compose :: ref [i64] -> i64 = \\items ->
    let f: i64 -> i64 = triple >> inc
    items
        |> Array.map f
        |> Array.fold (\\acc x -> acc + x) 0
";
    let module = analyze(source).expect("pipeline source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    for name in ["run_let_cb", "run_compose"] {
        let needle = format!("@tz.fn.Main.{name}(");
        let body = function_body(&sim, &needle);
        assert!(
            !body.contains("@tz.alloc("),
            "simplified {name} must not allocate:\n{body}"
        );
    }
}

#[test]
fn imperative_function_unchanged_and_library_emit_stable() {
    let source = "\
def sum_loop :: ref [i64] -> i64 = \\items ->
    let mut acc = 0
    let mut i = 0
    while i < Array.len items do
        acc = acc + items[i]
        i = i + 1
    acc

def with_lambda :: i64 -> i64 = \\x ->
    let f = \\a -> a + 1
    f x
";
    let module = analyze(source).expect("source must analyze");
    let base = llvm::emit_with_options(&module, options()).expect("emit_with_options");
    let sim1 = llvm::emit_simplified(&module, options()).expect("emit_simplified 1");
    let sim2 = llvm::emit_simplified(&module, options()).expect("emit_simplified 2");
    assert_eq!(sim1, sim2, "emit_simplified must be deterministic");
    assert_eq!(
        function_body(&base, "@tz.fn.Main.sum_loop("),
        function_body(&sim1, "@tz.fn.Main.sum_loop("),
        "imperative loop body must remain identical"
    );
}

#[test]
fn custom_union_chain_eliminates_union_values() {
    let source = "\
union Opt<'a> = ONone | OSome of 'a

def step1 :: i64 -> Opt<i64> = \\v -> if v > 0 then OSome (v * 2) else ONone
def step2 :: i64 -> Opt<i64> = \\v -> if v < 100 then OSome (v + 5) else ONone
def obind :: (i64 -> Opt<i64>) -> Opt<i64> -> Opt<i64> = \\f m ->
    match m with
    | OSome v -> f v
    | ONone -> ONone
def omap :: (i64 -> i64) -> Opt<i64> -> Opt<i64> = \\f m ->
    match m with
    | OSome v -> OSome (f v)
    | ONone -> ONone
def oor :: i64 -> Opt<i64> -> i64 = \\fallback m ->
    match m with
    | OSome v -> v
    | ONone -> fallback

def run_chain :: i64 -> i64 = \\x ->
    step1 x |> obind step2 |> omap (\\v -> v + 1) |> oor (-1)
";
    let module = analyze(source).expect("custom union source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let body = function_body(&sim, "@tz.fn.Main.run_chain(");
    assert!(
        !body.contains("insertvalue %\"tz.union."),
        "simplified run_chain must not construct union values:\n{body}"
    );
    assert!(
        !body.contains("switch i8"),
        "simplified run_chain must not switch on union tags:\n{body}"
    );
}

#[test]
fn std_maybe_bind_chain_eliminates_union_values() {
    let source = "\
def step1 :: i64 -> Maybe<i64> = \\v -> if v > 0 then Some (v * 2) else None
def step2 :: i64 -> Maybe<i64> = \\v -> if v < 100 then Some (v + 5) else None

def run_maybe :: i64 -> i64 = \\v ->
    step1 v |> Maybe.bind step2 |> Maybe.or 0
";
    let module = analyze(source).expect("std maybe chain source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let body = function_body(&sim, "@tz.fn.Main.run_maybe(");
    assert!(
        !body.contains("insertvalue %\"tz.union."),
        "simplified run_maybe must not construct Maybe union values:\n{body}"
    );
    assert!(
        !body.contains("switch i8"),
        "simplified run_maybe must not switch on Maybe tags:\n{body}"
    );
}
