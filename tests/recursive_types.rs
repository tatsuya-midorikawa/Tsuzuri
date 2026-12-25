use tsuzuri::{analyze, check::Type};

#[test]
fn recursive_runtime_fixture_typechecks() {
    tsuzuri::analyze_modules(&[("Main.tz", include_str!("fixtures/recursive_types/Main.tz"))])
        .unwrap();
}

#[test]
fn recursive_patterns_and_loans_keep_existing_safety_rules() {
    let prefix = "union Chain<'a> = End | Link of 'a * Chain<'a>\n";
    for source in [
        "def read :: ref Chain<i64> -> i64\nfn read tree = match tree with | End -> 0 | Link (value, _) -> value",
        "let number = 42\nlet tree = Link (ref number, End)\nmatch ref tree with | End -> 0 | Link (value, _) -> deref value",
    ] {
        analyze(&format!("{prefix}{source}")).unwrap();
    }
    for (source, code) in [
        (
            "def escape :: i64 -> Chain<ref i64>\nfn escape number = Link (ref number, End)",
            "E1013",
        ),
        (
            "def send :: ref i64 -> unit\nfn send number = tzroutine { let _tree = Link (number, End) }",
            "E1013",
        ),
        (
            "def send :: ref i64 -> unit\nfn send number = { let callback = value -> value + deref number; let tree = Link (callback, End); tzroutine { let _moved = tree } }",
            "E1013",
        ),
        ("record Holder { tree: Chain<ref mut i64> }", "E1013"),
        (
            "let tree = Link (1, End)\nmatch tree with | Link (_, tail) as whole -> { let moved = tail; match whole with | End -> 0 | Link _ -> 1 } | End -> 0",
            "E1012",
        ),
        (
            "def read :: Chain<i64> -> i64\nfn read tree = match tree with | Link (_, End) -> 0",
            "E1021",
        ),
        (
            "export def expose :: Chain<i64> -> i64\nfn expose _tree = 0",
            "E1008",
        ),
    ] {
        let error = analyze(&format!("{prefix}{source}")).unwrap_err();
        assert_eq!(error.code, code, "{source}\n{error:?}");
    }
    let module = analyze(&format!("{prefix}def read :: Chain<i64> -> i64\nfn read tree = match tree with | End -> 0 | Link _ -> 1 | End -> 2")).unwrap();
    assert!(
        module
            .warnings
            .iter()
            .any(|warning| warning.code == "W1003")
    );
}

#[test]
fn recursive_layout_and_workers_are_instance_sensitive() {
    let source = "record Link { next: Maybe<Link> }\ndef make :: Link\nfn make = Link { next: Some (Link { next: None }) }\ndef ordinary :: Maybe<i64>\nfn ordinary = Some 42\ndef captured :: i64 -> i64\nfn captured number = { let tree = make(); let callback = value -> match ref tree.next with | Some child -> number + value + (if Maybe.is_none (ref child.next) then 1 else 0) | None -> 0; let second = callback; second 1 + callback 2 }";
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap()
        );
        // PM18: single self-recursive 2-case Maybe<Link> is headerless and tagless.
        assert!(
            ir.contains("%\"tz.rec.node.Maybe.Maybe[Main.Link]\" = type { %tz.record.Main.Link }")
        );
        assert!(ir.contains("%\"tz.union.Maybe.Maybe[i64]\" = type { i8, i64 }"));
        assert!(ir.contains("define internal void @\"tz.drop.rec.Maybe.Maybe[Main.Link]\"(ptr"));
        assert!(ir.contains("define internal ptr @\"tz.clone.rec.Maybe.Maybe[Main.Link]\"(ptr"));
        assert!(!ir.contains("@tz.rec.drop") && !ir.contains("@tz.rec.clone"));
        assert!(!ir.contains("boxed["));
        for body in ir.split("define internal void @\"tz.drop.rec.").skip(1) {
            assert!(!body.split("\n}").next().unwrap().contains("@tz.alloc"));
        }
    }

    // Mutually recursive unions retain the generic header and `@tz.rec.drop` / `@tz.rec.clone`.
    let mutual = "union Ping = PEnd | ToPong of Pong\nunion Pong = QEnd | ToPing of Ping\ndef captured :: i64 -> i64\nfn captured n = { let p = ToPong (ToPing PEnd); let f = x -> x + n + (match ref p with | ToPong _ -> 1 | PEnd -> 0); let g = f; g 1 + f 2 }";
    let mutual_mod = analyze(mutual).unwrap();
    for wasm in [false, true] {
        let ir =
            tsuzuri::llvm::emit_target(&mutual_mod, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("%\"tz.rec.node.Main.Ping\" = type { ptr, ptr, ptr, i32, ptr }"));
        assert!(ir.contains("%\"tz.rec.node.Main.Pong\" = type { ptr, ptr, ptr, i32, ptr }"));
        assert!(ir.contains("@tz.rec.drop") && ir.contains("@tz.rec.clone"));
    }
}

#[test]
fn pm18_headerless_node_layouts_match_expected_shapes() {
    let source = r#"union Tree = Leaf | Node of Tree * Tree
union Expr = Lit of i64u | Add of Expr * Expr | Mul of Expr * Expr | Neg of Expr
union Rose = Branch of [Rose]
union Tri = TLeaf | TNode of Tri * Tri * Tri
export def touch :: i64
fn touch =
    let _t = Node (Leaf, Leaf)
    let _e = Add (Lit 1i64u, Neg (Lit 2i64u))
    let _r = Branch []
    let _q = TNode (TLeaf, TLeaf, TLeaf)
    0
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        assert!(
            ir.contains("%\"tz.rec.node.Main.Tree\" = type { { ptr, ptr } }"),
            "{ir}"
        );
        assert!(
            ir.contains("%\"tz.rec.node.Main.Expr\" = type { i32, [2 x i64] }"),
            "{ir}"
        );
        assert!(
            ir.contains("%\"tz.rec.node.Main.Tri\" = type { { ptr, ptr, ptr } }"),
            "{ir}"
        );
        // Dynamic-length recursive collection keeps generic header for per-child pending links.
        assert!(
            ir.contains("%\"tz.rec.node.Main.Rose\" = type { ptr, ptr, ptr, i32, %tz.array }"),
            "{ir}"
        );
        for body in ir.split("define internal void @\"tz.drop.rec.").skip(1) {
            assert!(!body.split("\n}").next().unwrap().contains("@tz.alloc"));
        }
    }
}

#[test]
fn pm18_deep_skewed_and_multibranch_drop_and_clone_with_zero_leak() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Exercises headerless tagless binary (`Tree`, 16B/8B), headerless tagged (`Expr`, 24B),
    // multi-branch (`Tri`, M=3, overflowing inline stack into 3-ptr dead-parent spill with both
    // full 3-child and mixed 2-child nodes), and mutual recursion (`Even`/`Odd`).
    let suite = |deep_n: i64, comb_n: i64, tree_bytes: i64, expr_bytes: i64| {
        format!(
            r#"union Tree = Leaf | Node of Tree * Tree
union Expr = Lit of i64u | Add of Expr * Expr | Mul of Expr * Expr | Neg of Expr
union Tri = TLeaf | TNode of Tri * Tri * Tri
union Even = EZero | ESucc of Odd
union Odd = OSucc of Even

def build_left :: own i64 -> Tree
fn build_left n =
    let mut t = Leaf
    for _i in 1i64 ..= n do t = Node (t, Leaf)
    t

def build_right :: own i64 -> Tree
fn build_right n =
    let mut t = Leaf
    for _i in 1i64 ..= n do t = Node (Leaf, t)
    t

// Forces the [64 x ptr] inline stack to overflow into dead-parent spill cells on both Drop & Clone.
def build_comb :: own i64 -> Tree
fn build_comb n =
    let mut t = Leaf
    for _i in 1i64 ..= n do t = Node (Node (Leaf, Leaf), t)
    t

def build_tri_comb :: own i64 -> Tri
fn build_tri_comb n =
    let mut t = TLeaf
    for i in 1i64 ..= n do
        if i % 3 == 0 then
            t = TNode (TNode (TLeaf, TLeaf, TLeaf), TLeaf, t)
        else
            t = TNode (TNode (TLeaf, TLeaf, TLeaf), TNode (TLeaf, TLeaf, TLeaf), t)
    t

def count_tree_iter :: ref Tree -> i64
fn count_tree_iter root =
    match root with
    | Leaf -> 0
    | Node (l, r) ->
        let lc = match ref l with | Leaf -> 0 | Node _ -> 1
        let rc = match ref r with | Leaf -> 0 | Node _ -> 1
        1 + lc + rc

def sum_expr_root :: ref Expr -> i64u
fn sum_expr_root e =
    match e with
    | Lit v -> v
    | Neg _ -> 1
    | Add _ -> 2
    | Mul _ -> 3

def run_right :: own i64 -> i64
fn run_right n =
    let r = build_right n
    let peek = \x -> count_tree_iter (ref r) + x
    let peek2 = peek
    peek 0 + peek2 0

def run_left :: own i64 -> i64
fn run_left n =
    let l = build_left n
    let peek = \x -> count_tree_iter (ref l) + x
    let peek2 = peek
    peek 0 + peek2 0

def run_comb :: own i64 -> i64
fn run_comb n =
    let t = build_comb n
    let peek = \x -> count_tree_iter (ref t) + x
    let peek2 = peek
    peek 1 + peek2 2

def run_tri_comb :: own i64 -> i64
fn run_tri_comb n =
    let q = build_tri_comb n
    let peek = \x -> (match ref q with | TLeaf -> 0 | TNode _ -> 1) + x
    let peek2 = peek
    peek 1 + peek2 2

def run_expr_comb :: own i64 -> i64u
fn run_expr_comb n =
    let mut e = Lit 7i64u
    for i in 1i64 ..= n do e = Add (Lit (i as i64u), e)
    let peek = \x -> sum_expr_root (ref e) + x
    let peek2 = peek
    peek 1i64u + peek2 2i64u

def run_mutual :: own i64 -> i64
fn run_mutual n =
    let mut e = EZero
    for _i in 1i64 ..= n do e = ESucc (OSucc e)
    let peek = \x -> (match ref e with | EZero -> 0 | ESucc _ -> 1) + x
    let peek2 = peek
    peek 1 + peek2 2

test "right-skewed and left-skewed deep drop and clone with exact node size and 0 leak" =
    let start = Alloc.snapshot ()
    let r_ok = run_right {deep_n}
    let l_ok = run_left {deep_n}
    let used = Alloc.since start
    Test.is_true (
        r_ok == 4
            && l_ok == 4
            && used.allocs == used.frees
            && used.bytes >= 4 * {deep_n} * {tree_bytes}
            && used.bytes <= 4 * {deep_n} * {tree_bytes} + 128
    )

test "binary comb and ternary multi-branch overflow inline stack into dead-parent spill with 0 leak" =
    let start = Alloc.snapshot ()
    let b_ok = run_comb {comb_n}
    let t_ok = run_tri_comb {comb_n}
    let e_ok = run_expr_comb {comb_n}
    let m_ok = run_mutual {comb_n}
    let used = Alloc.since start
    Test.is_true (
        b_ok == 9
            && t_ok == 5
            && e_ok == 7i64u
            && m_ok == 5
            && used.allocs == used.frees
    )

def drop_small_tree :: unit -> i64
fn drop_small_tree _unit =
    let _t = Node (Node (Leaf, Leaf), Node (Leaf, Leaf))
    0

def drop_small_expr :: unit -> i64
fn drop_small_expr _unit =
    let _e = Add (Lit 1i64u, Neg (Lit 2i64u))
    0

test "exact headerless node byte sizes for Tree and Expr" =
    let s1 = Alloc.snapshot ()
    let _ = drop_small_tree ()
    let u1 = Alloc.since s1
    let s2 = Alloc.snapshot ()
    let _ = drop_small_expr ()
    let u2 = Alloc.since s2
    Test.is_true (
        u1.allocs == 3
            && u1.frees == 3
            && u1.bytes == 3 * {tree_bytes}
            && u2.allocs == 4
            && u2.frees == 4
            && u2.bytes == 4 * {expr_bytes}
    )
"#
        )
    };

    // Native: depth 1,000,000 skewed (at -O3; 100,000 at -O0 for fast CI) and depth 500 comb spill.
    for (optimization, deep_n) in [(0, 100_000), (3, 1_000_000)] {
        let module = analyze(&suite(deep_n, 500, 16, 24)).unwrap();
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 3);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "Native -O{optimization} {}: {:?}",
                result.case.name,
                result.failure
            );
        }
    }

    // Wasm32 (16 MiB default heap): depth 50,000 skewed and depth 500 comb spill.
    // On wasm32, `Tree` is `{ { ptr, ptr } }` = 8 B and `Expr` is `{ i32, [2 x i64] }` = 24 B.
    for optimization in [0, 3] {
        let module = analyze(&suite(50_000, 500, 8, 24)).unwrap();
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Wasm32,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 3);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "Wasm32 -O{optimization} {}: {:?}",
                result.case.name,
                result.failure
            );
        }
    }
}

#[test]
fn pm18_headerless_user_drop_preserves_parent_before_children_order() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // B07 D8: user Drop runs once per node BEFORE children are dropped, and moved-out null skips it.
    let source = r#"union DropTree = DLeaf of i64 | DNode of DropTree * i64 * DropTree

instance Drop<DropTree> {
    fn drop value =
        match value with
        | DLeaf _ -> ()
        | DNode (_, _, _) -> ()
}

record Log { counter: Arc<Atomic<i64>> }
union Tracked = TEnd of Log * i64 | TBranch of Tracked * Log * i64 * Tracked

instance Drop<Tracked> {
    fn drop value =
        match value with
        | TEnd (log, id) ->
            let prev = Atomic.load (Arc.get (ref log.counter))
            Atomic.store (Arc.get (ref log.counter)) (prev * 10 + id)
        | TBranch (_, log, id, _) ->
            let prev = Atomic.load (Arc.get (ref log.counter))
            Atomic.store (Arc.get (ref log.counter)) (prev * 10 + id)
}

def drop_moved :: ref Arc<Atomic<i64>> -> i64
fn drop_moved counter =
    let log = \() -> Log { counter: Arc.share counter }
    let moved = TEnd (log (), 9)
    let consumed = moved
    match ref consumed with | TEnd (_, id) -> id | TBranch (_, _, id, _) -> id

def drop_binary :: ref Arc<Atomic<i64>> -> i64
fn drop_binary counter =
    let log = \() -> Log { counter: Arc.share counter }
    let _tree = TBranch (TEnd (log (), 2), log (), 1, TEnd (log (), 3))
    0

test "user drop runs parent before children and skips moved-out null" =
    let counter = Arc.new (Atomic.create 0)
    let start = Alloc.snapshot ()
    let _ = drop_moved (ref counter)
    let moved_order = Atomic.load (Arc.get (ref counter))
    // Reset before testing binary tree drop order:
    // root(1) -> left(2), right(3). Parent 1 MUST drop first; LIFO visits right(3) then left(2).
    Atomic.store (Arc.get (ref counter)) 0
    let _ = drop_binary (ref counter)
    let used = Alloc.since start
    let order = Atomic.load (Arc.get (ref counter))
    Test.is_true (moved_order == 9 && order == 132 && used.allocs == used.frees)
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
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization}: {:?}",
            report.results[0].failure
        );
    }
}

#[test]
fn pm18_overflow_depth_binary_and_ternary_user_drop_preserves_lifo_order() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Verifies strict deepest-first LIFO drop order across the 64-entry inline stack / dead-parent
    // spill boundary for both binary (M=2) and ternary/mixed (M=3) headerless Drop unions,
    // including nested subtrees dropped while spilled cells remain live on `spill_slot`.
    let source = r#"record DropLog { idx: Atomic<i64>, entries: [Atomic<i64>] }
record Handle { log: Arc<DropLog> }

def record_drop :: ref Handle -> i64 -> unit
fn record_drop h id =
    let log = Arc.get (ref h.log)
    let pos = Atomic.fetch_add (ref log.idx) 1
    Atomic.store (ref log.entries[pos]) id

union BinDrop = BLeaf of Handle * i64 | BNode of BinDrop * Handle * i64 * BinDrop
instance Drop<BinDrop> {
    fn drop value =
        match value with
        | BLeaf (h, id) -> record_drop h id
        | BNode (_, h, id, _) -> record_drop h id
}

union TriDrop =
    | TLeaf of Handle * i64
    | TPair of TriDrop * TriDrop * Handle * i64
    | TTri of TriDrop * TriDrop * TriDrop * Handle * i64

instance Drop<TriDrop> {
    fn drop value =
        match value with
        | TLeaf (h, id) -> record_drop h id
        | TPair (_, _, h, id) -> record_drop h id
        | TTri (_, _, _, h, id) -> record_drop h id
}

def make_log :: own i64 -> Arc<DropLog>
fn make_log cap =
    Arc.new (DropLog { idx: Atomic.create 0, entries: new [Atomic<i64>](cap, \_ -> Atomic.create (-1)) })

def run_binary_overflow :: ref Arc<DropLog> -> i64
fn run_binary_overflow log =
    let h = \() -> Handle { log: Arc.share log }
    // Right-comb of depth 80 (> 64 spill boundary): root=1 .. node=80 -> right leaf=9999.
    // Level 70 (spilled!) holds a nested 2-child subtree (1070 -> left 2070, right 3070).
    let mut tree = BLeaf (h (), 9999)
    for k in 0i64 ..< 80 do
        let level = 80 - k
        let left =
            if level == 70 then
                BNode (BLeaf (h (), 2070), h (), 1070, BLeaf (h (), 3070))
            else
                BLeaf (h (), 1000 + level)
        tree = BNode (left, h (), level, tree)
    match ref tree with | BNode (_, _, id, _) -> id | BLeaf (_, id) -> id

def run_ternary_overflow :: ref Arc<DropLog> -> i64
fn run_ternary_overflow log =
    let h = \() -> Handle { log: Arc.share log }
    // Depth 50 ternary/mixed right-comb (> 90 pending children past the 64-entry spill boundary):
    // - level % 4 == 0: TPair (left, next, level) -> d = 1 deferred child
    // - otherwise:      TTri (left, mid, next, level) -> d = 2 deferred children
    // - level == 40 (spilled! d = 2 on spill cell): mid is itself a nested TTri
    //   (40000 -> left 40001, mid 40002, right 40003) that pushes ON TOP of dead_40
    //   while dead_40 still holds left (10040)!
    let mut tree = TLeaf (h (), 99999)
    for k in 0i64 ..< 50 do
        let level = 50 - k
        if level % 4 == 0 && level != 40 then
            tree = TPair (TLeaf (h (), 10000 + level), tree, h (), level)
        else
            let mid =
                if level == 40 then
                    TTri (TLeaf (h (), 40001), TLeaf (h (), 40002), TLeaf (h (), 40003), h (), 40000)
                else
                    TLeaf (h (), 20000 + level)
            tree = TTri (TLeaf (h (), 10000 + level), mid, tree, h (), level)
    match ref tree with
    | TLeaf (_, id) -> id
    | TPair (_, _, _, id) -> id
    | TTri (_, _, _, _, id) -> id

test "binary overflow-depth user drop matches exact deepest-first LIFO order" =
    let log = make_log 256
    let start = Alloc.snapshot ()
    let root_id = run_binary_overflow (ref log)
    let used = Alloc.since start
    let inner = Arc.get (ref log)
    let count = Atomic.load (ref inner.idx)
    // Expected LIFO: spine 1..=80, tail 9999, then leaves 80 down to 1 (with 70 -> 1070, 3070, 2070)
    let mut expected: Vec<i64> = Vec.empty()
    for level in 1i64 ..= 80 do expected = Vec.push_owned level expected
    expected = Vec.push_owned 9999 expected
    for k in 0i64 ..< 80 do
        let level = 80 - k
        if level == 70 then
            expected = Vec.push_owned 1070 expected
            expected = Vec.push_owned 3070 expected
            expected = Vec.push_owned 2070 expected
        else
            expected = Vec.push_owned (1000 + level) expected
    let mut ok = root_id == 1 && count == Vec.len (ref expected) && used.allocs == used.frees
    if ok then
        for i in 0i64 ..< count do
            if Atomic.load (ref inner.entries[i]) != expected[i] then ok = false
    Test.is_true ok

test "ternary/mixed overflow-depth user drop matches exact deepest-first LIFO order" =
    let log = make_log 256
    let start = Alloc.snapshot ()
    let root_id = run_ternary_overflow (ref log)
    let used = Alloc.since start
    let inner = Arc.get (ref log)
    let count = Atomic.load (ref inner.idx)
    // Expected LIFO: spine 1..=50, tail 99999, then for level 50 down to 1:
    //   if TPair: left(10000+level)
    //   if TTri:  mid (for 40: 40000, 40003, 40002, 40001; else 20000+level), then left(10000+level)
    let mut expected: Vec<i64> = Vec.empty()
    for level in 1i64 ..= 50 do expected = Vec.push_owned level expected
    expected = Vec.push_owned 99999 expected
    for k in 0i64 ..< 50 do
        let level = 50 - k
        if level % 4 == 0 && level != 40 then
            expected = Vec.push_owned (10000 + level) expected
        else
            if level == 40 then
                expected = Vec.push_owned 40000 expected
                expected = Vec.push_owned 40003 expected
                expected = Vec.push_owned 40002 expected
                expected = Vec.push_owned 40001 expected
            else
                expected = Vec.push_owned (20000 + level) expected
            expected = Vec.push_owned (10000 + level) expected
    let mut ok = root_id == 1 && count == Vec.len (ref expected) && used.allocs == used.frees
    if ok then
        for i in 0i64 ..< count do
            if Atomic.load (ref inner.entries[i]) != expected[i] then ok = false
    Test.is_true ok
"#;

    let module = analyze(source).unwrap();
    // Confirm both BinDrop and TriDrop are headerless tagged (not generic fallback).
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    assert!(
        ir.contains("%\"tz.rec.node.Main.BinDrop\" = type { i32, "),
        "{ir}"
    );
    assert!(
        ir.contains("%\"tz.rec.node.Main.TriDrop\" = type { i32, "),
        "{ir}"
    );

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
fn pm18_deep_clone_verifies_every_payload_and_branch_beyond_spill_boundary() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Iteratively traverses BOTH original and cloned trees beyond the 64-entry inline stack spill
    // boundary, checking every distinct payload and asymmetric branch position for tagless binary,
    // headerless tagged multi-case, and tagless ternary recursive unions.
    let source = r#"union BinVal = BLeaf | BNode of BinVal * i64 * BinVal
union ExprVal = EVal of i64 | ENeg of ExprVal | EAdd of ExprVal * ExprVal | EMul of ExprVal * ExprVal
union TriVal = TEmpty | TBranch of TriVal * TriVal * TriVal * i64

def build_asym_bin :: own i64 -> BinVal
fn build_asym_bin depth =
    let mut t = BLeaf
    for i in 1i64 ..= depth do
        if i % 3 == 0 then
            t = BNode (t, i * 100 + 1, BNode (BLeaf, i * 100 + 2, BLeaf))
        else
            t = BNode (BNode (BLeaf, i * 100 + 3, BLeaf), i * 100 + 4, t)
    t

def is_bin_leaf_val :: ref BinVal -> own i64 -> bool
fn is_bin_leaf_val node expected =
    match node with
    | BNode (BLeaf, v, BLeaf) -> v == expected
    | _ -> false

def rec verify_asym_bin :: ref BinVal -> own i64 -> bool
fn rec verify_asym_bin node i =
    if i == 0 then
        match node with | BLeaf -> true | BNode _ -> false
    else
        match node with
        | BLeaf -> false
        | BNode (left, v, right) ->
            if i % 3 == 0 then
                if v != i * 100 + 1 || !is_bin_leaf_val (ref right) (i * 100 + 2) then false
                else verify_asym_bin (ref left) (i - 1)
            else
                if v != i * 100 + 4 || !is_bin_leaf_val (ref left) (i * 100 + 3) then false
                else verify_asym_bin (ref right) (i - 1)

def build_asym_expr :: own i64 -> ExprVal
fn build_asym_expr depth =
    let mut e = EVal 777
    for i in 1i64 ..= depth do
        match i % 4 with
        | 0 -> e = EAdd (EVal (i * 10 + 1), e)
        | 1 -> e = EMul (e, EVal (i * 10 + 2))
        | 2 -> e = ENeg (EAdd (EVal (i * 10 + 3), e))
        | _ -> e = EMul (EVal (i * 10 + 4), e)
    e

def rec verify_asym_expr :: ref ExprVal -> own i64 -> bool
fn rec verify_asym_expr node i =
    if i == 0 then
        match node with | EVal v -> v == 777 | _ -> false
    else
        let m = i % 4
        if m == 0 then
            match node with
            | EAdd (EVal v, rest) ->
                if v != i * 10 + 1 then false
                else verify_asym_expr (ref rest) (i - 1)
            | _ -> false
        elif m == 1 then
            match node with
            | EMul (rest, EVal v) ->
                if v != i * 10 + 2 then false
                else verify_asym_expr (ref rest) (i - 1)
            | _ -> false
        elif m == 2 then
            match node with
            | ENeg (EAdd (EVal v, rest)) ->
                if v != i * 10 + 3 then false
                else verify_asym_expr (ref rest) (i - 1)
            | _ -> false
        else
            match node with
            | EMul (EVal v, rest) ->
                if v != i * 10 + 4 then false
                else verify_asym_expr (ref rest) (i - 1)
            | _ -> false

def build_asym_tri :: own i64 -> TriVal
fn build_asym_tri depth =
    let mut t = TEmpty
    for i in 1i64 ..= depth do
        match i % 3 with
        | 0 -> t = TBranch (TBranch (TEmpty, TEmpty, TEmpty, i * 10 + 1), TEmpty, t, i * 10 + 9)
        | 1 -> t = TBranch (TBranch (TEmpty, TEmpty, TEmpty, i * 10 + 2), TBranch (TEmpty, TEmpty, TEmpty, i * 10 + 3), t, i * 10 + 9)
        | _ -> t = TBranch (TBranch (TEmpty, TEmpty, TEmpty, i * 10 + 4), t, TBranch (TEmpty, TEmpty, TEmpty, i * 10 + 5), i * 10 + 9)
    t

def is_tri_leaf_val :: ref TriVal -> own i64 -> bool
fn is_tri_leaf_val node expected =
    match node with
    | TBranch (TEmpty, TEmpty, TEmpty, v) -> v == expected
    | _ -> false

def rec verify_asym_tri :: ref TriVal -> own i64 -> bool
fn rec verify_asym_tri node i =
    if i == 0 then
        match node with | TEmpty -> true | TBranch _ -> false
    else
        match node with
        | TEmpty -> false
        | TBranch (l, m, r, v) ->
            if v != i * 10 + 9 then false
            else
                match i % 3 with
                | 0 ->
                    let m_empty = match ref m with | TEmpty -> true | TBranch _ -> false
                    if !is_tri_leaf_val (ref l) (i * 10 + 1) || !m_empty then false
                    else verify_asym_tri (ref r) (i - 1)
                | 1 ->
                    if !is_tri_leaf_val (ref l) (i * 10 + 2) || !is_tri_leaf_val (ref m) (i * 10 + 3) then false
                    else verify_asym_tri (ref r) (i - 1)
                | _ ->
                    if !is_tri_leaf_val (ref l) (i * 10 + 4) || !is_tri_leaf_val (ref r) (i * 10 + 5) then false
                    else verify_asym_tri (ref m) (i - 1)

def clone_and_verify_bin :: own i64 -> bool
fn clone_and_verify_bin depth =
    let orig = build_asym_bin depth
    let check = \_k -> verify_asym_bin (ref orig) depth
    let check2 = check
    check 0 && check2 1

def clone_and_verify_expr :: own i64 -> bool
fn clone_and_verify_expr depth =
    let orig = build_asym_expr depth
    let check = \_k -> verify_asym_expr (ref orig) depth
    let check2 = check
    check 0 && check2 1

def clone_and_verify_tri :: own i64 -> bool
fn clone_and_verify_tri depth =
    let orig = build_asym_tri depth
    let check = \_k -> verify_asym_tri (ref orig) depth
    let check2 = check
    check 0 && check2 1

test "deep clone preserves every payload and branch beyond spill boundary for tagless, tagged, and ternary trees" =
    let start = Alloc.snapshot ()
    let ok_bin = clone_and_verify_bin 300
    let ok_expr = clone_and_verify_expr 300
    let ok_tri = clone_and_verify_tri 200
    let used = Alloc.since start
    Test.is_true (ok_bin && ok_expr && ok_tri && used.allocs == used.frees)
"#;

    let module = analyze(source).unwrap();
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    for name in ["Main.BinVal", "Main.ExprVal", "Main.TriVal"] {
        assert!(
            ir.contains(&format!("@\"tz.clone.rec.{name}\"")),
            "expected headerless clone helper for {name}"
        );
    }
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
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization}: {:?}",
            report.results[0].failure
        );
    }
}

#[test]
fn pm18_mixed_layout_interacting_recursive_unions_preserve_drop_order() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // Regression: when recursive union `A` (or generic `RList<B>`) stores another recursive union
    // `B`, both `A` and `B` must share `NodeLayout::Generic` and `DropPending::Generic` so LIFO
    // destructor ordering (`1, 3, 2` for `ANode (BEnd 2, 1, AEnd 3)`) is preserved identically,
    // while an unrelated single recursive union `Solo` in the same module remains headerless.
    let source = r#"record DropLog { idx: Atomic<i64>, entries: [Atomic<i64>] }
record Handle { log: Arc<DropLog> }

def record_drop :: ref Handle -> i64 -> unit
fn record_drop h id =
    let log = Arc.get (ref h.log)
    let pos = Atomic.fetch_add (ref log.idx) 1
    Atomic.store (ref log.entries[pos]) id

union B = BEnd of Handle * i64 | BNext of B * Handle * i64
instance Drop<B> {
    fn drop value =
        match value with
        | BEnd (h, id) -> record_drop h id
        | BNext (_, h, id) -> record_drop h id
}

union A = AEnd of Handle * i64 | ANode of B * Handle * i64 * A
instance Drop<A> {
    fn drop value =
        match value with
        | AEnd (h, id) -> record_drop h id
        | ANode (_, h, id, _) -> record_drop h id
}

union RList<'a> = RNil | RCons of 'a * RList<'a>
union Solo = SLeaf | SNode of Solo * Solo

def make_log :: own i64 -> Arc<DropLog>
fn make_log cap =
    Arc.new (DropLog { idx: Atomic.create 0, entries: new [Atomic<i64>](cap, \_ -> Atomic.create (-1)) })

def check_log :: ref Arc<DropLog> -> ref [i64] -> bool
fn check_log log expected =
    let inner = Arc.get log
    let count = Atomic.load (ref inner.idx)
    if count != expected.length then false
    else
        let mut ok = true
        for i in 0i64 ..< count do
            if Atomic.load (ref inner.entries[i]) != expected[i] then ok = false
        ok

def drop_nested_simple :: ref Arc<DropLog> -> i64
fn drop_nested_simple log =
    let h = \() -> Handle { log: Arc.share log }
    let a = ANode (BEnd (h (), 2), h (), 1, AEnd (h (), 3))
    match ref a with | ANode (_, _, id, _) -> id | AEnd (_, id) -> id

def drop_nested_deep :: ref Arc<DropLog> -> i64
fn drop_nested_deep log =
    let h = \() -> Handle { log: Arc.share log }
    let a = ANode (
        BNext (BEnd (h (), 20), h (), 2),
        h (),
        1,
        ANode (BEnd (h (), 4), h (), 3, AEnd (h (), 5))
    )
    match ref a with | ANode (_, _, id, _) -> id | AEnd (_, id) -> id

def drop_generic_outer :: ref Arc<DropLog> -> i64
fn drop_generic_outer log =
    let h = \() -> Handle { log: Arc.share log }
    let xs: RList<B> = RCons (BEnd (h (), 10), RCons (BEnd (h (), 20), RNil))
    match ref xs with | RCons _ -> 1 | RNil -> 0

def use_solo :: unit -> i64
fn use_solo _u =
    let s = SNode (SLeaf, SNode (SLeaf, SLeaf))
    match ref s with | SNode _ -> 1 | SLeaf -> 0

test "interacting recursive unions A/B and generic RList<B> preserve exact LIFO drop order" =
    let l1 = make_log 8
    let l2 = make_log 16
    let l3 = make_log 8
    let start = Alloc.snapshot ()
    let r1 = drop_nested_simple (ref l1)
    let r2 = drop_nested_deep (ref l2)
    let r3 = drop_generic_outer (ref l3)
    let rs = use_solo ()
    let used = Alloc.since start
    Test.is_true (
        r1 == 1
            && r2 == 1
            && r3 == 1
            && rs == 1
            && check_log (ref l1) (ref [1i64, 3, 2])
            && check_log (ref l2) (ref [1i64, 3, 5, 4, 2, 20])
            && check_log (ref l3) (ref [20i64, 10])
            && used.allocs == used.frees
    )
"#;

    let module = analyze(source).unwrap();
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    assert!(
        ir.contains("%\"tz.rec.node.Main.A\" = type { ptr, ptr, ptr, i32, "),
        "{ir}"
    );
    assert!(
        ir.contains("%\"tz.rec.node.Main.B\" = type { ptr, ptr, ptr, i32, "),
        "{ir}"
    );
    assert!(
        ir.contains("%\"tz.rec.node.Main.Solo\" = type { { ptr, ptr } }"),
        "{ir}"
    );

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
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization}: {:?}",
            report.results[0].failure
        );
    }
}

#[test]
fn recursive_unions_have_finite_values_without_implicit_copy() {
    for source in [
        "union Tree<'a> = Leaf | Node of Tree<'a> * 'a * Tree<'a>\nlet tree = Node (Leaf, 1, Leaf)\nmatch tree with | Leaf -> 0 | Node (_, value, _) -> value",
        "record Branch<'a> { left: Tree<'a>, value: 'a, right: Tree<'a> }\nunion Tree<'a> = Leaf | Node of Branch<'a>\nlet tree = Node (Branch { left: Leaf, value: 1, right: Leaf })\nmatch tree with | Leaf -> 0 | Node branch -> branch.value",
        "union Rose = Node of [Rose]\nlet tree = Node []\n()",
        "record Link { next: Maybe<Link> }\nlet last = Link { next: None }\nlet first = Link { next: Some last }\n()",
        // A union instance that only contains a recursive type may meet other instances of its
        // declaration; that is not polymorphic recursion.
        "record Node { value: i64, children: Maybe<[Node]> }\nlet nodes: Maybe<Vec<Node>> = Maybe.None\n()",
    ] {
        analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    }
    let module = analyze("union Chain = End | Link of Chain\nlet value = Link End\n()").unwrap();
    let id = module
        .unions
        .iter()
        .position(|union| union.name == "Main.Chain")
        .unwrap();
    assert!(!Type::Union(id, Box::default()).is_copy(&module.types()));
    for (source, code) in [
        ("record Bad { next: Bad }", "E1010"),
        ("record Bad { next: [Bad] }", "E1010"),
        ("union Bad = Loop of Bad", "E1010"),
        ("union Bad<'a> = End | Loop of Bad<['a]>", "E1017"),
        ("union Swap<'a, 'b> = End | Loop of Swap<'b, 'a>", "E1017"),
        ("union Pairs<'a> = End | Loop of Pairs<('a * 'a)>", "E1017"),
        ("record Grow<'a> { next: Vec<Grow<['a]>> }", "E1017"),
        (
            "union Ping<'a> = PingEnd | ToPong of Pong<'a>\nunion Pong<'a> = PongEnd | ToPing of Ping<['a]>",
            "E1017",
        ),
        // Another declaration that reaches a generic declaration first does not hide it.
        (
            "record First<'a, 'b> { swap: Maybe<Swap<'a, 'b>> }\nunion Swap<'a, 'b> = End | Loop of Swap<'b, 'a>",
            "E1017",
        ),
        (
            "record First<'a> { pair: Maybe<Rc<Pair<'a>>> }\nrecord Pair<'a> { value: 'a, other: Maybe<Rc<Pair<i64>>> }",
            "E1017",
        ),
        (
            "union Chain = End | Link of Chain\nlet value = Link End\nlet moved = value\nmatch value with | End -> 0 | Link _ -> 1",
            "E1012",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn pm21_headerless_fbip_cell_reuse_eliminates_allocs_with_zero_leak() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"union Expr = Lit of i64 | Add of Expr * Expr | Mul of Expr * Expr | Neg of Expr
union Tree = Leaf | Node of Tree * Tree
union StrTree = SLeaf of string | SBranch of StrTree * StrTree

def hash_step :: own i64 -> i64
fn hash_step key =
    ((key * 1103515245 + 12345) >>> 16) & 32767

def rec build_expr :: own i64 -> own i64 -> Expr
fn rec build_expr depth key =
    let value = hash_step key
    if depth == 0 then Lit (value & 15) else
        match value & 3 with
        | 0 -> Neg (build_expr (depth - 1) (key * 2 + 1))
        | 1 ->
            let left = build_expr (depth - 1) (key * 2 + 1)
            let right = build_expr (depth - 1) (key * 2 + 2)
            Mul (left, right)
        | _ ->
            let left = build_expr (depth - 1) (key * 2 + 1)
            let right = build_expr (depth - 1) (key * 2 + 2)
            Add (left, right)

def rec simplify :: own Expr -> Expr
fn rec simplify expression =
    match expression with
    | Lit value -> Lit value
    | Neg child ->
        match simplify child with
        | Neg nested -> nested
        | Lit value -> Lit (0 - value)
        | other -> Neg other
    | Add (left, right) ->
        let first = simplify left
        let second = simplify right
        match (first, second) with
        | (Lit a, Lit b) -> Lit (a + b)
        | (a, b) -> Add (a, b)
    | Mul (left, right) ->
        let first = simplify left
        let second = simplify right
        Mul (first, second)

def rec eval :: ref Expr -> i64
fn rec eval expression =
    match expression with
    | Lit value -> value
    | Neg child -> 0 - eval (ref child)
    | Add (left, right) -> eval (ref left) + eval (ref right)
    | Mul (left, right) -> eval (ref left) * eval (ref right)

def rec mirror :: own Tree -> Tree
fn rec mirror tree =
    match tree with
    | Leaf -> Leaf
    | Node (left, right) -> Node (mirror right, mirror left)

def rec tree_count :: ref Tree -> i64
fn rec tree_count tree =
    match tree with
    | Leaf -> 0
    | Node (left, right) -> 1 + tree_count (ref left) + tree_count (ref right)

def rec map_str_tree :: own StrTree -> StrTree
fn rec map_str_tree t =
    match t with
    | SLeaf s -> SLeaf (s + "!")
    | SBranch (l, r) -> SBranch (map_str_tree r, map_str_tree l)

def partial_wildcard :: own StrTree -> StrTree
fn partial_wildcard t =
    match t with
    | SLeaf _ -> SLeaf "fresh_heap_string_payload_value"
    | SBranch (l, _) -> l

def is_zero_expr :: own Expr -> bool
fn is_zero_expr e =
    eval (ref e) == 0

def guarded_and_live_scrutinee :: own Expr -> i64
fn guarded_and_live_scrutinee e =
    let cur = Lit 10
    let pair = match cur with
        | Lit v ->
            let tmp = Lit (v + 1)
            let orig = match ref cur with | Lit w -> w | _ -> 0
            eval (ref tmp) * 100 + orig
        | _ -> 0
    let guarded = match e with
        | Lit v when is_zero_expr (Lit v) -> Lit (v + 99)
        | Lit w -> Lit (w + 2)
        | other -> other
    pair + eval (ref guarded)

def conditional_branch_reuse :: own bool -> own Expr -> Expr
fn conditional_branch_reuse flag e =
    match e with
    | Lit v ->
        let first = if flag then Lit (v + 1) else Neg (Lit v)
        Add (first, Lit 5)
    | other -> other

def loop_outer_scrutinee :: unit -> i64
fn loop_outer_scrutinee _u =
    let outer = Lit 10
    let mut sum = 0
    for i in 1i64 ..= 4i64 do
        let next = match ref outer with
            | Lit v -> Lit (v + i)
            | _ -> Lit 0
        sum = sum + eval (ref next)
    sum

def run_simplify_and_mirror :: unit -> bool
fn run_simplify_and_mirror _u =
    let raw = build_expr 6 42
    let expected = eval (ref raw)
    let mid = Alloc.snapshot ()
    let simplified = simplify raw
    let step = Alloc.since mid
    let actual = eval (ref simplified)

    let t0 = Node (Node (Leaf, Node (Leaf, Leaf)), Node (Leaf, Leaf))
    let m_start = Alloc.snapshot ()
    let t1 = mirror t0
    let m_step = Alloc.since m_start
    let n_nodes = tree_count (ref t1)

    actual == expected
        && step.allocs == 0
        && step.frees > 0
        && m_step.allocs == 0
        && m_step.frees == 0
        && n_nodes == 4

def run_soundness_cases :: unit -> bool
fn run_soundness_cases _u =
    let st = SBranch (
        SLeaf "alpha_long_string_on_heap_1",
        SBranch (SLeaf "beta_long_string_on_heap_2", SLeaf "gamma_long_string_on_heap_3")
    )
    let st2 = map_str_tree st
    let st3 = partial_wildcard st2
    let st4 = partial_wildcard st3
    let st5 = partial_wildcard st4
    let check_str = match st5 with | SLeaf s -> s == "fresh_heap_string_payload_value" | SBranch _ -> false
    let gl1 = guarded_and_live_scrutinee (Lit 7)
    let gl2 = guarded_and_live_scrutinee (Lit 0)
    let cb1 = eval (ref (conditional_branch_reuse true (Lit 10)))
    let cb2 = eval (ref (conditional_branch_reuse false (Lit 10)))
    let lp = loop_outer_scrutinee ()
    check_str
        && gl1 == 1110 + 9
        && gl2 == 1110 + 99
        && cb1 == 16
        && cb2 == -5
        && lp == 50

test "simplify and mirror reuse headerless cells in place with 0 allocations and 0 leaks" =
    let start = Alloc.snapshot ()
    let ok = run_simplify_and_mirror ()
    let total = Alloc.since start
    Test.is_true (ok && total.allocs == total.frees)

test "non-copy payloads, wildcards, guards, live scrutinees, and conditional branches stay sound with 0 leaks" =
    let start = Alloc.snapshot ()
    let ok = run_soundness_cases ()
    let used = Alloc.since start
    Test.is_true (ok && used.allocs == used.frees)
"#;

    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        for fn_name in ["@tz.fn.Main.simplify(", "@tz.fn.Main.mirror("] {
            let start = ir.find(fn_name).expect(fn_name);
            let body = ir[start..].split("\n}\n").next().unwrap();
            assert!(
                !body.contains("@tz.alloc("),
                "expected zero @tz.alloc in {fn_name} (wasm={wasm}):\n{body}"
            );
        }
    }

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
fn gc60_cell_reuse_respects_bound_values_and_keeps_dead_cell_reuse() {
    use tsuzuri::trap::TrapSource;
    let source = "\
union Expr =
    | Num of i64
    | Neg of Expr
    | Add of Expr * Expr

def sign :: own Expr -> Expr = \\e -> match e with
    | Num 1 | Num 5 as small -> Neg small
    | other -> other

def negate :: own Expr -> Expr = \\e -> match e with
    | Num 0 -> Num 0
    | Neg inner -> inner
    | Add (a, b) -> Add (a, b)
    | Num _ as atom -> Neg atom

def next :: own Expr -> Expr = \\e -> match e with
    | Num n -> Num (n + 1)
    | Neg a -> Neg a
    | Add (a, b) -> Add (b, a)

def after_guard :: own Expr -> i64 -> Expr = \\e n -> match e with
    | Num 1 | Num 5 as small when n > 9 -> Neg small
    | Num n -> Num (n + 1)
    | other -> other
";
    let module = analyze(source).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let options = tsuzuri::llvm::EmitOptions {
        entry: tsuzuri::llvm::Entry::Library,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: tsuzuri::llvm::Allocator::System,
        f16: tsuzuri::llvm::F16Path::Soft,
    };
    let plain = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    let debug = tsuzuri::llvm::emit_with_debug_info(&module, options, &sources, false, false)
        .unwrap()
        .ir;
    for (mode, ir) in [("plain", &plain), ("debug", &debug)] {
        for (name, expected_allocs) in [("sign", 1), ("negate", 1), ("after_guard", 1), ("next", 0)]
        {
            let needle = format!("@tz.fn.Main.{name}(");
            let start = ir
                .find(&needle)
                .unwrap_or_else(|| panic!("{mode} {needle}"));
            let body = ir[start..].split("\n}\n").next().unwrap();
            let count = body.matches("@tz.alloc(").count();
            assert_eq!(
                count, expected_allocs,
                "{mode} {name} expected {expected_allocs} @tz.alloc calls:\n{body}"
            );
        }
    }
}

#[test]
fn gc64_or_pattern_different_depths_drops_remaining_payload_and_keeps_same_leaf_reuse() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"record Drops { count: Atomic<i64> }
record Job { drops: Arc<Drops>, id: i64 }
instance Drop<Job> {
    fn drop = \job ->
        ignore (Atomic.fetch_add (ref (Arc.get (ref job.drops)).count) 1)
}
union Jobs =
    | Done
    | Next of Job * Jobs

def pick :: bool -> own Jobs -> i64 = \second jobs -> match (second, jobs) with
    | (false, Next (job, _rest)) | (true, Next (_, Next (job, _rest))) -> job.id
    | _ -> 0

def run_pick :: bool -> i64 = \second ->
    let drops = Arc.new (Drops { count: Atomic.create 0 })
    let j1 = Job { drops: Arc.share (ref drops), id: 1 }
    let j2 = Job { drops: Arc.share (ref drops), id: 2 }
    let id = pick second (Next (j1, Next (j2, Done)))
    id * 10 + Atomic.load (ref (Arc.get (ref drops)).count)

test "gc64 pick drops both jobs" =
    assert (run_pick false == 12)
    assert (run_pick true == 22)
    let before = Alloc.snapshot ()
    assert (run_pick true == 22)
    let diff = Alloc.since before
    assert (diff.allocs == diff.frees)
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
        .unwrap_or_else(|e| {
            panic!(
                "gc64 {target:?} -O{optimization}: {}: {}",
                e.code, e.message
            )
        });
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "gc64 {target:?} -O{optimization}: {:?}",
            report.results[0].failure
        );
    }

    // Same leaf bound in every alternative must preserve cell reuse (`0` `@tz.alloc` calls).
    let retag_src = r#"union Chars =
    | End
    | Char of i64 * Chars

def retag :: own Chars -> Chars = \text -> match text with
    | Char (10, rest) | Char (13, rest) -> Char (32, rest)
    | other -> other

export def run_retag :: i64 -> i64 = \n -> match retag (Char (n, End)) with
    | Char (c, _) -> c
    | End -> 0
"#;
    let module = analyze(retag_src).unwrap();
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    let start = ir.find("@tz.fn.Main.retag(").unwrap();
    let body = ir[start..].split("\n}\n").next().unwrap();
    assert_eq!(
        body.matches("@tz.alloc(").count(),
        0,
        "retag should reuse cell without @tz.alloc:\n{body}"
    );
}
