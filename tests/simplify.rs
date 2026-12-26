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

#[test]
fn borrowed_fn_param_and_borrowed_closure_capture_do_not_panic() {
    let source = "\
def via_generic :: 'a -> (ref 'a -> i64 -> i64) -> i64 = \\x g -> (x |> g $ 1) + (x |> g $ 2)
def add_one :: ref i64 -> i64 -> i64 = \\x k -> deref x + k

def use_generic :: i64 -> i64 = \\n -> via_generic n add_one

def group_in_closure :: own i64 -> i64 = \\count ->
    let base = count * 2
    let rec early = \\k -> k + base
    let make = \\x ->
        let rec inner = \\j -> if j == 0 then early x else inner (j - 1)
        inner 2
    make 3
";
    let module = analyze(source).expect("borrowed fn / closure source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    assert!(sim.contains("@tz.fn.Main.use_generic("));
    assert!(sim.contains("@tz.fn.Main.group_in_closure("));
}

#[test]
fn state_partial_non_atom_and_bound_maybe_ce_collapse() {
    let source = "\
def s_get :: own i64 -> (i64 * i64) = \\s -> (s, s)
def s_put :: own i64 -> (i64 -> (unit * i64)) = \\v -> \\_s -> ((), v)
def s_bind :: own (i64 -> ('a * i64)) -> own ('a -> (i64 -> ('b * i64))) -> (i64 -> ('b * i64)) = \\m next -> \\s ->
    let (a, s1) = m s
    (next a) s1
def s_ret :: own 'a -> (i64 -> ('a * i64)) = \\a -> \\s -> (a, s)

def run_state_non_atom :: own i64 -> own i64 -> (i64 * i64) = \\v s0 ->
    let m = s_bind s_get (\\s -> s_bind (s_put (s * 31 + v)) (\\_ -> s_ret (s ^ v)))
    m s0

def step1 :: own i64 -> Maybe<i64> = \\v -> if (v & 1) == 0 then Maybe.Some (v + 2) else Maybe.None
def step2 :: own i64 -> Maybe<i64> = \\w -> if (w & 6) != 0 then Maybe.Some (w * 3 + 1) else Maybe.None

def run_bound_maybe_ce :: own i64 -> own i64 -> i64 = \\acc v ->
    let r = Maybe {
        let! w = step1 v
        let! q = step2 w
        return q
    }
    acc + Maybe.or 0 r
";
    let module = analyze(source).expect("state/maybe ce source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let state_body = function_body(&sim, "@tz.fn.Main.run_state_non_atom(");
    assert!(
        !state_body.contains("@tz.alloc("),
        "simplified run_state_non_atom must not allocate closures:\n{state_body}"
    );
    assert!(
        !state_body.contains("call fastcc { i64, i64 } @tz.fn.Main.s_bind"),
        "simplified run_state_non_atom must inline both s_bind calls:\n{state_body}"
    );
    let maybe_body = function_body(&sim, "@tz.fn.Main.run_bound_maybe_ce(");
    assert!(
        !maybe_body.contains("Maybe.or"),
        "simplified run_bound_maybe_ce must inline Maybe.or:\n{maybe_body}"
    );
    assert!(
        !maybe_body.contains("insertvalue %\"tz.union."),
        "simplified run_bound_maybe_ce must eliminate Maybe constructors:\n{maybe_body}"
    );
}

#[test]
fn gb84_immutable_non_drop_copy_and_run_ops_match_keep_direct_scrutinee() {
    let source = "\
union Op = Push of i64 | Add of (i64 * i64 * i64 * i64 * i64) | Mul of (i64 * i64) | Jump of i64 | Halt

@inline(never)
def run_ops :: ref [Op] -> i64 -> i64 = \\ops n ->
    let mut pc = 0
    let mut acc = 1i64
    let mut left = n
    while left > 0 do
        left -= 1
        let op = ops[pc]
        match op with
        | Push k -> { acc = acc ^^^ k; pc += 1 }
        | Add (a, b, c, d, e) -> { acc = (acc &&& 65535) + a + b + c + d + e; pc += 1 }
        | Mul (a, b) -> { acc = (acc &&& 65535) * a + b; pc += 1 }
        | Jump t -> pc = t
        | Halt -> left = 0
    acc

@inline(never)
def run_ops_direct :: ref [Op] -> i64 -> i64 = \\ops n ->
    let mut pc = 0
    let mut acc = 1i64
    let mut left = n
    while left > 0 do
        left -= 1
        match ops[pc] with
        | Push k -> { acc = acc ^^^ k; pc += 1 }
        | Add (a, b, c, d, e) -> { acc = (acc &&& 65535) + a + b + c + d + e; pc += 1 }
        | Mul (a, b) -> { acc = (acc &&& 65535) * a + b; pc += 1 }
        | Jump t -> pc = t
        | Halt -> left = 0
    acc

def match_direct :: i64 -> i64 = \\n ->
    let current = n * 2
    match current with
    | k when k > 3 -> k
    | k -> 100 + k

def match_empty_block :: i64 -> i64 = \\n ->
    let current = n * 2
    match { current } with
    | k when k > 3 -> k
    | k -> 100 + k

def match_copy_local :: i64 -> i64 = \\n ->
    let current = n * 2
    let copy = current
    match copy with
    | k when k > 3 -> k
    | k -> 100 + k
";
    let module = analyze(source).expect("gb84 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let run_ops = function_body(&sim, "@tz.fn.Main.run_ops(");
    let run_ops_direct =
        function_body(&sim, "@tz.fn.Main.run_ops_direct(").replace("run_ops_direct", "run_ops");
    assert_eq!(
        run_ops, run_ops_direct,
        "guardless non-drop match over ops[pc] must match direct scrutinee IR"
    );
    let direct = function_body(&sim, "@tz.fn.Main.match_direct(");
    let empty_block = function_body(&sim, "@tz.fn.Main.match_empty_block(")
        .replace("match_empty_block", "match_direct");
    let copy_local = function_body(&sim, "@tz.fn.Main.match_copy_local(")
        .replace("match_copy_local", "match_direct");
    assert_eq!(
        direct, empty_block,
        "unmutated !needs_drop {{ current }} match must simplify identically"
    );
    assert_eq!(
        direct, copy_local,
        "unmutated !needs_drop copy match must simplify identically"
    );
}

#[test]
fn ga70_lent_array_and_pipe_ref_temp_keep_free_after_use() {
    let source = "\
def mka :: i64 -> [i64] = \\n -> Array.init 4 (\\i -> i + n)

def run_lent_array :: i64 -> i64 = \\n ->
    let pick = \\(k: i64) (xs: ref [i64]) -> xs[k] + n
    pick 2 (ref (mka 10))

def run_pipe_ref_array :: i64 -> i64 = \\n ->
    let mk = \\(k: i64) -> \\(r: ref [i64]) -> r[1] + k
    ref (mka n) |> mk 3
";
    let module = analyze(source).expect("ga70 ir source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let lent = function_body(&sim, "@tz.fn.Main.run_lent_array(");
    if let Some(free_at) = lent.find("call void @tz.free(") {
        let after_free = &lent[free_at..];
        assert!(
            !after_free.contains("load i64,"),
            "run_lent_array must not load an element after tz.free:\n{lent}"
        );
    }
    let pipe = function_body(&sim, "@tz.fn.Main.run_pipe_ref_array(");
    let free_at = pipe
        .find("call void @tz.free(")
        .expect("run_pipe_ref_array must free the temporary array");
    let call_at = pipe
        .find("call fastcc i64")
        .or_else(|| pipe.find("call i64"))
        .expect("run_pipe_ref_array must call the returned closure");
    assert!(
        call_at < free_at,
        "run_pipe_ref_array must free after calling the closure:\n{pipe}"
    );
}

#[test]
fn ga70_non_drop_and_static_borrows_still_inline() {
    let source = "\
const TABLE: [i64] = [1, 2, 3, 4]

def sum_mix :: i64 -> i64 = \\n ->
    let mix = \\(k: i64) (a: ref i64) -> deref a * 3 + k
    let mut sum = 0
    for i in 0 ..< n do
        sum = mix sum (ref (i + 1))
    sum

def sum_table :: i64 -> i64 = \\n ->
    let pick = \\(k: i64) (xs: ref [i64]) -> xs[k] * 3 + n
    let mut sum = 0
    for i in 0 ..< 4 do
        sum = sum + pick i (ref TABLE)
    sum
";
    let module = analyze(source).expect("ga70 inline preservation source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let mix_body = function_body(&sim, "@tz.fn.Main.sum_mix(");
    assert!(
        !mix_body.contains("@tz.alloc(") && !mix_body.contains("$lambda"),
        "sum_mix must inline non-drop ref (i + 1):\n{mix_body}"
    );
    let table_body = function_body(&sim, "@tz.fn.Main.sum_table(");
    assert!(
        !table_body.contains("@tz.alloc(") && !table_body.contains("$lambda"),
        "sum_table must inline static ref TABLE:\n{table_body}"
    );
}

#[test]
fn ga71_pipe_block_borrows_place_without_copy_or_early_free() {
    let source = "\
record PipeBag { label: string, count: i64 }

def ref_mut_local :: i64 -> i64 = \\n ->
    let mut z = n
    ref mut z |> { let j = n * 2; \\(r: ref mut i64) -> deref r = deref r + j }
    z

def shared_field :: i64 -> i64 = \\n ->
    let bag = PipeBag { label: String.repeat (n + 20) \"ab\", count: n }
    let a = ref bag.label |> { let j = n * 2; \\(r: ref string) -> String.len r + j }
    a * 1000 + String.len bag.label
";
    let module = analyze(source).expect("ga71 ir source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let ref_mut = function_body(&sim, "@tz.fn.Main.ref_mut_local(");
    let allocas: Vec<&str> = ref_mut
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.contains(" = alloca i64") {
                trimmed.split_whitespace().next()
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        allocas.len(),
        1,
        "ref_mut_local must not spill a copied i64 alloca for z:\n{ref_mut}"
    );
    let shared = function_body(&sim, "@tz.fn.Main.shared_field(");
    let free_at = shared
        .find("call void @tz.free(")
        .expect("shared_field must free bag.label");
    let len_at = shared
        .rfind("call fastcc i64 @tz.fn.String.len(")
        .or_else(|| shared.rfind("extractvalue %tz.string"))
        .expect("shared_field must read bag.label length");
    assert!(
        len_at < free_at,
        "shared_field must read bag.label before tz.free:\n{shared}"
    );
}

#[test]
fn gb31_checked_lambda_inlines_outside_try_only() {
    let source = "\
def outside_try :: i64 -> i64 = \\n ->
    let double = \\x -> @checked x * 2
    double n

def inside_try :: i64 -> i64 = \\n ->
    let double = \\x -> @checked x * 2
    match try double n with | e -> e with
    | Ok v -> v
    | Error _ -> -1
";
    let module = analyze(source).expect("gb31 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let outside = function_body(&sim, "@tz.fn.Main.outside_try(");
    assert!(
        !outside.contains("@tz.fn.$lambda."),
        "outside_try must keep inlining checked lambda:\n{outside}"
    );
    let inside = function_body(&sim, "@tz.fn.Main.inside_try(");
    assert!(
        inside.contains("@tz.fn.$lambda."),
        "inside_try must not inline checked lambda into try:\n{inside}"
    );
}

fn count_trapping_lambdas(ir: &str) -> usize {
    ir.match_indices("define ")
        .filter_map(|(start, _)| {
            let end = start + ir[start..].find("\n}\n")? + 3;
            let body = &ir[start..end];
            let header = body.lines().next()?;
            (header.contains("@tz.fn.$lambda.") && body.contains("call void @llvm.trap"))
                .then_some(())
        })
        .count()
}

#[test]
fn ga91_let_rec_group_entry_facts_union_sibling_sites() {
    let pick_source = "\
def pick :: ref [i64] -> i64 -> i64 -> i64 = \\xs i n ->
    let rec read = \\k -> if k == 0 then xs[i] else skip (k - 1)
    and skip = \\k -> if k == 0 then 0 else read (k - 1)
    if i >= 0 && i < xs.length then read n else skip n
export def lent :: i64 -> i64 -> i64 = \\i n ->
    let xs = [10i64, 20, 30]
    pick (ref xs) i n
";
    let pick_module = analyze(pick_source).expect("pick source must analyze");
    let pick_ir = llvm::emit_simplified(&pick_module, options()).expect("emit_simplified pick");
    assert_eq!(
        count_trapping_lambdas(&pick_ir),
        1,
        "pick must keep bounds check trap in read lambda:\n{pick_ir}"
    );

    let both_source = "\
def both_of :: ref [i64] -> i64 -> i64 -> i64 = \\xs i n ->
    let rec read = \\k -> if k == 0 then xs[i] else skip (k - 1)
    and skip = \\k -> if k == 0 then xs[i] else read (k - 1)
    if i >= 0 && i < xs.length then (if n > 3 then read n else skip n) else 7
export def both :: i64 -> i64 -> i64 = \\i n ->
    let xs = [10i64, 20, 30]
    both_of (ref xs) i n
";
    let both_module = analyze(both_source).expect("both_of source must analyze");
    let both_ir = llvm::emit_simplified(&both_module, options()).expect("emit_simplified both_of");
    assert_eq!(
        count_trapping_lambdas(&both_ir),
        0,
        "both_of must still prove bounds checks across sibling lambdas:\n{both_ir}"
    );
}

#[test]
fn ga76_depth_sweeps_and_cell_concat_emit_simplified() {
    for count in 25..=40 {
        let terms = std::iter::repeat_n("rd (ref q.x)", count)
            .collect::<Vec<_>>()
            .join(" + ");
        let source = format!(
            "\
record P {{ x: i64, y: i64 }}
def rd :: ref i64 -> i64 = \\r -> deref r
def app :: (i64 -> i64) -> P -> i64 = \\g q -> g 1 + {terms}
export def run :: i64 -> i64 = \\v -> app (\\x -> x * 2) (P {{ x: v, y: 2 }})
"
        );
        let module = analyze(&source).unwrap_or_else(|e| panic!("2a count={count}: {e:?}"));
        llvm::emit_simplified(&module, options())
            .unwrap_or_else(|e| panic!("2a emit count={count}: {e:?}"));
    }

    for count in 25..=40 {
        let terms = std::iter::repeat_n("rd (ref q.p.x)", count)
            .collect::<Vec<_>>()
            .join(" + ");
        let source = format!(
            "\
record P {{ x: i64, y: i64 }}
record Q {{ p: P, z: i64 }}
def rd :: ref i64 -> i64 = \\r -> deref r
def app :: (i64 -> i64) -> Q -> i64 = \\g q -> g 1 + {terms}
export def run :: i64 -> i64 = \\v -> app (\\x -> x * 2) (Q {{ p: P {{ x: v, y: 2 }}, z: 3 }})
"
        );
        let module = analyze(&source).unwrap_or_else(|e| panic!("2d count={count}: {e:?}"));
        llvm::emit_simplified(&module, options())
            .unwrap_or_else(|e| panic!("2d emit count={count}: {e:?}"));
    }

    for depth in 25..=35 {
        let mut chain = String::new();
        for i in 1..=depth {
            chain.push_str(&format!("if n == {i} then {i} else "));
        }
        let source = format!(
            "\
record P {{ x: i64, y: i64 }}
def upd :: (i64 -> i64) -> i64 -> ref mut P -> i64 = \\g n r ->
    {chain} {{ r.x = g r.x; r.x }}
export def run :: i64 -> i64 = \\n ->
    let mut p = P {{ x: n, y: 2 }}
    upd (\\v -> v + 1000) n (ref mut p)
"
        );
        let module =
            tsuzuri::analyze_current(&source).unwrap_or_else(|e| panic!("2b depth={depth}: {e:?}"));
        llvm::emit_simplified(&module, options())
            .unwrap_or_else(|e| panic!("2b emit depth={depth}: {e:?}"));
    }

    for depth in 25..=35 {
        let mut chain = String::from("if n == 1 then 1\n");
        for i in 2..=depth {
            chain.push_str(&format!("    elif n == {i} then {i}\n"));
        }
        let source = format!(
            "\
record P {{ x: i64, y: i64 }}
def upd :: (i64 -> i64) -> i64 -> ref mut P -> i64 = \\g n r ->
    {chain}    else\n        r.x = g r.x\n        r.x
export def run :: i64 -> i64 = \\n ->
    let mut p = P {{ x: n, y: 2 }}
    upd (\\v -> v + 1000) n (ref mut p)
"
        );
        let module =
            tsuzuri::analyze_current(&source).unwrap_or_else(|e| panic!("2c depth={depth}: {e:?}"));
        llvm::emit_simplified(&module, options())
            .unwrap_or_else(|e| panic!("2c emit depth={depth}: {e:?}"));
    }

    for cols in 13..=24 {
        let expr = (1..=cols)
            .map(|k| format!("cell row {k}"))
            .collect::<Vec<_>>()
            .join(" + \",\" + ");
        let source = format!(
            "\
record Row {{ name: string, first: i64 }}
def label :: ref string -> i64 -> string = \\s k -> $\"{{s}}:{{k}}\"
def run_row :: Row -> i64 = \\row ->
    let cell: ref Row -> i64 -> string = \\r k -> label (ref r.name) (r.first + k)
    ({expr}).length
export def run :: i64 -> i64 = \\v -> run_row (Row {{ name: \"x\", first: v }})
"
        );
        let module = analyze(&source).unwrap_or_else(|e| panic!("cell cols={cols}: {e:?}"));
        llvm::emit_simplified(&module, options())
            .unwrap_or_else(|e| panic!("cell emit cols={cols}: {e:?}"));
    }
}

#[test]
fn gb34_preserves_tail_call_kinds_and_still_inlines_lambda_wrappers() {
    let source = "\
def digits :: unit -> i64 = \\() ->
    let rec count = \\n total ->
        if n == 0 then total
        else
            let text = $\"{n}\"
            count (n - 1) (total + text.length)
    count 10 0

def mutual_digits :: unit -> i64 = \\() ->
    let rec step_a = \\n total ->
        if n == 0 then total
        else
            let text = $\"{n}\"
            step_b (n - 1) (total + text.length)
    and step_b = \\n total ->
        if n == 0 then total
        else
            let text = $\"{n}\"
            step_a (n - 1) (total + text.length)
    step_a 10 0

def step :: (i64 -> i64) -> i64 -> i64 = \\next n -> next n

def rec walk_direct :: i64 -> i64 = \\n ->
    if n == 0 then 0 else step walk_direct (n - 1)

def rec walk_lambda :: i64 -> i64 = \\n ->
    if n == 0 then 0 else step (\\k -> walk_lambda k) (n - 1)

union Mode = Once | Again

def rec first :: i64 -> i64 = \\n -> second (n + 1)
and second :: i64 -> i64 = \\n ->
    let mode = Once
    match mode with
    | Once -> n
    | Again -> first n
";
    let module = analyze(source).expect("gb34 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");

    // Local `let rec count` compiles to a self-tail loop (`br label %loop`) with no self `call`.
    let count_calls = sim
        .split("\ndefine ")
        .filter(|body| body.starts_with("internal ") && body.contains("@tz.fn.$lambda."))
        .filter(|body| body.contains("br label %loop"))
        .count();
    assert!(
        count_calls >= 1,
        "expected lifted local `let rec count` to loop via `br label %loop`:\n{sim}"
    );
    let count_self_loop = sim
        .split("\ndefine ")
        .find(|body| body.contains("br label %loop") && body.contains("tz.string"))
        .expect("expected string-allocating `let rec count` loop");
    let count_header = count_self_loop.lines().next().unwrap();
    let count_sym = count_header
        .split_whitespace()
        .find(|tok| tok.starts_with("@tz.fn.$lambda."))
        .unwrap()
        .split('(')
        .next()
        .unwrap();
    assert!(
        !count_self_loop.contains(&format!("call fastcc i64 {count_sym}("))
            && !count_self_loop.contains(&format!("call i64 {count_sym}(")),
        "local `let rec count` must not keep a self call:\n{count_self_loop}"
    );

    // String-allocating local mutual recursion keeps `musttail call` for both directions.
    let mutual_musttail = sim
        .split("\ndefine ")
        .filter(|body| body.starts_with("internal ") && body.contains("@tz.fn.$lambda."))
        .filter(|body| body.contains("musttail call"))
        .count();
    assert_eq!(
        mutual_musttail, 2,
        "expected both local mutual-recursion functions to keep `musttail call`:\n{sim}"
    );

    // `step walk_direct` does not inline `walk_direct` into a direct self call or loop.
    let walk_direct = function_body(&sim, "@tz.fn.Main.walk_direct(");
    assert!(
        !walk_direct.contains("br label %loop"),
        "walk_direct must not turn indirect `step walk_direct` into a loop:\n{walk_direct}"
    );

    // `step (\\k -> walk_lambda k)` still inlines `step` (no call to `@tz.fn.Main.step`).
    let walk_lambda = function_body(&sim, "@tz.fn.Main.walk_lambda(");
    assert!(
        !walk_lambda.contains("@tz.fn.Main.step("),
        "walk_lambda must still inline `step`:\n{walk_lambda}"
    );

    // `first` keeps `musttail call` to `second` even after simplification drops `Again -> first n`.
    let first = function_body(&sim, "@tz.fn.Main.first(");
    assert!(
        first.contains("musttail call") && first.contains("@tz.fn.Main.second("),
        "first must keep guaranteed tail call to second:\n{first}"
    );
}

#[test]
fn gb33_keeps_calls_with_later_jump_and_inlines_non_jumping_calls() {
    let source = "\
record Part { id: i64 }
instance Drop<Part> { fn drop part = Debug.print $\"release {part.id}\" }

def plain :: i64 -> i64 = \\limit ->
    let measure = \\(part: Part) (n: i64) -> part.id * n
    measure (Part { id: 2 }) (limit + 3)

def jumping :: i64 -> i64 = \\limit ->
    let measure = \\(part: Part) (n: i64) -> part.id * n
    measure (Part { id: 2 }) ({ if limit > 10 then return 0; 3 })
";
    let module = analyze(source).expect("gb33 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let plain = function_body(&sim, "@tz.fn.Main.plain(");
    assert!(
        !plain.contains("@tz.fn.$lambda."),
        "non-jumping call must still inline:\n{plain}"
    );
    let jumping = function_body(&sim, "@tz.fn.Main.jumping(");
    assert!(
        jumping.contains("@tz.fn.$lambda."),
        "call with a jump in a later argument after a needs_drop arg must not inline:\n{jumping}"
    );
}

#[test]
fn gb91_b1_recursive_union_match_preserves_drop_order_and_keeps_string_only_inlined() {
    let source = "\
record Lock { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Lock> {
    fn drop lock =
        let log = Arc.get (ref lock.log)
        Atomic.store log (Atomic.load log * 10 + lock.id)
}
union Tree = Leaf | Node of Tree * Lock * Tree
union Small = SNone | SSome of string
union RecStr = RLeaf | RNode of RecStr * string * RecStr

def one :: ref Arc<Atomic<i64>> -> i64 -> Tree = \\log id -> Node (Leaf, Lock { id: id, log: Arc.share log }, Leaf)
def tree :: ref Arc<Atomic<i64>> -> Tree = \\log -> Node (one log 1, Lock { id: 2, log: Arc.share log }, one log 3)

def only_tested :: ref Arc<Atomic<i64>> -> i64 = \\log ->
    match tree log with
    | Leaf -> 0
    | Node _ -> 7

def match_small :: i64 -> i64 = \\n ->
    match (if n > 0 then SSome \"ab\" else SNone) with
    | SNone -> 0
    | SSome _ -> 1

def match_rec_str :: i64 -> i64 = \\n ->
    match (if n > 0 then RNode (RLeaf, \"ab\", RLeaf) else RLeaf) with
    | RLeaf -> 0
    | RNode _ -> 1
";
    let module = analyze(source).expect("gb91 b1 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    let tested = function_body(&sim, "@tz.fn.Main.only_tested(");
    assert!(
        tested.contains("switch i8") || tested.contains("call fastcc"),
        "recursive union with drop_runs_code payload must not replace match with tuple binding:\n{tested}"
    );
    let _ = function_body(&sim, "@tz.fn.Main.match_small(");
    let _ = function_body(&sim, "@tz.fn.Main.match_rec_str(");

    // Run runtime check on default / -O0 / -O0 --backend llvm / -O3.
    let dir = std::env::temp_dir().join(format!("tz-gb91-b1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run_src = r#"
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }
union Tree = Leaf | Node of Tree * Lock * Tree
def one :: i64 -> Tree = \id -> Node (Leaf, lock id, Leaf)
def tree :: unit -> Tree = \() -> Node (one 1, lock 2, one 3)
def held :: unit -> i64 = \() -> { let _t = tree (); 7 }
def main :: unit -> i32 = \() ->
    do! IO.puts "held"
    let _a = held ()
    do! IO.puts "only tested"
    let _b = match tree () with | Leaf -> 0 | Node _ -> 7
    do! IO.puts "wildcard"
    let _c = match tree () with | _ -> 7
    do! IO.puts "let else"
    let Node _ = tree () else { return 1 }
    0
"#;
    std::fs::write(dir.join("Main.tz"), run_src).unwrap();
    let expected = "held\ndrop 2\ndrop 3\ndrop 1\nonly tested\ndrop 2\ndrop 3\ndrop 1\nwildcard\ndrop 2\ndrop 3\ndrop 1\nlet else\ndrop 2\ndrop 3\ndrop 1\n";
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    for args in [
        &["run"][..],
        &["run", "-O0"],
        &["run", "-O0", "--backend", "llvm"],
        &["run", "-O3"],
    ] {
        let out = std::process::Command::new(bin)
            .args(args)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gd05_inlined_lambda_with_loop_does_not_copy_single_use_inputs() {
    let source = r#"
record Pack { items: [i64] }

@no_copy
def total :: own ([i64] * i64) -> i64 = \pair ->
    let sum = \(items: [i64]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    let (values, extra) = pair
    sum values + extra

@no_copy
def pair_sums :: own ([i64] * [i64]) -> i64 = \pair ->
    let sum = \(items: [i64]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    let (a, b) = pair
    sum a + sum b

def fn_array_sum :: own ([i64 -> i64] * i64) -> i64 = \pair ->
    let run = \(steps: [i64 -> i64]) ->
        let mut out = 0
        for step in steps do out = out + step 0
        out
    let (steps, extra) = pair
    run steps + extra

@no_copy
def list_sum :: own ([|i64|] * i64) -> i64 = \pair ->
    let sum = \(items: [|i64|]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    let (values, extra) = pair
    sum values + extra

@no_copy
def some_sum :: own Maybe<[i64]> -> i64 = \given ->
    let sum = \(items: [i64]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    match given with
    | Maybe.Some values -> sum values
    | Maybe.None -> 0

@no_copy
def pack_sum :: own Pack -> i64 = \pack ->
    let sum = \(items: [i64]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    sum pack.items
"#;
    let module = analyze(source).expect("gd05 source must analyze");
    let sim = llvm::emit_simplified(&module, options()).expect("emit_simplified must succeed");
    assert_eq!(
        sim,
        llvm::emit_simplified(&module, options()).expect("deterministic emit_simplified")
    );
    for name in [
        "total",
        "pair_sums",
        "fn_array_sum",
        "list_sum",
        "some_sum",
        "pack_sum",
    ] {
        let body = function_body(&sim, &format!("@tz.fn.Main.{name}("));
        assert!(
            !body.contains("@tz.alloc("),
            "unexpected allocation in {name}:\n{body}"
        );
    }
}
