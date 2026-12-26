use tsuzuri::driver::{self, Target, TestOptions};
use tsuzuri::{analyze, llvm};

fn body<'a>(ir: &'a str, name: &str) -> &'a str {
    ir.split("\n\n")
        .find(|block| {
            block.starts_with("define ")
                && block
                    .lines()
                    .next()
                    .unwrap()
                    .contains(&format!("@tz.fn.Main.{name}("))
        })
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn allocations(source: &str, name: &str, expected: usize) {
    allocations_by_target(source, name, [expected; 2]);
}

fn allocations_by_target(source: &str, name: &str, expected: [usize; 2]) {
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    for (wasm, expected) in [false, true].into_iter().zip(expected) {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            body(&ir, name)
                .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                .matches("call ptr @tz.alloc")
                .count(),
            expected,
            "{}",
            body(&ir, name)
        );
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

const PROBE: &str = r"
def branch_reads :: [i64] -> [i64] = \xs -> if xs.length > 2 then Array.__set 0 1 xs else xs
def loop_update :: [i64] -> [i64] = \xs ->
    let mut ys = xs
    for i in 0 .. 3 do
        ys = Array.__set i i ys
    ys
def read_twice :: [i64] -> i64 = \xs ->
    let ys = Array.__set 0 9 xs
    xs[0] + ys[0]
def invariant_loop :: [i64] -> i64 = \xs ->
    let mut total = 0
    for i in 0 .. 3 do
        let ys = Array.__set 0 i xs
        total = total + ys[0]
    total + xs[1]
def build_pair :: [i64] -> [i64] -> ([i64] * [i64]) = \a b ->
    let size = a.length
    if size > 1 then (a, b) else (b, a)
def match_result :: Result<[i64], string> -> i64 = \r ->
    match r with
    | Result.Ok xs -> xs[0]
    | Result.Error e -> e.length
def wrap :: [i64] -> Result<[i64], string> = \xs -> Result.Ok xs
def match_temp :: i64 -> i64 = \n ->
    match wrap (new [i64](3, \i -> i + n)) with
    | Result.Ok xs -> xs[0]
    | Result.Error _ -> 0
";

#[test]
fn appendix_b_exact_allocation_counts() {
    for (name, expected) in [
        ("branch_reads", 0),
        ("loop_update", 0),
        ("read_twice", 1),
        ("invariant_loop", 1),
        ("build_pair", 0),
        ("match_result", 0),
        ("match_temp", 1),
    ] {
        allocations(PROBE, name, expected);
    }
}

#[test]
fn moves_the_last_straight_line_read() {
    allocations(
        r"def f :: [i64] -> i64 = \xs -> { let ys = Array.__set 0 9 xs; let zs = Array.__set 0 8 xs; ys[0] + zs[0] }",
        "f",
        1,
    );
}

#[test]
fn copies_when_a_later_argument_reads_the_local() {
    allocations(
        r"def put :: [i64] -> i64 -> [i64] = \ys v -> Array.__set 0 v ys
def f :: [i64] -> [i64] = \xs -> put xs (xs[1] + 1)",
        "f",
        1,
    );
}

#[test]
fn moves_when_an_earlier_argument_reads_the_local() {
    allocations(
        r"def f :: [i64] -> [i64] = \xs -> Array.__set 0 (xs[1] + 1) xs",
        "f",
        0,
    );
}

#[test]
fn copies_a_borrowed_local() {
    allocations(
        r"def f :: [i64] -> i64 = \xs -> { let r = ref xs; let ys = Array.__set 0 9 xs; r[0] + ys[0] }",
        "f",
        1,
    );
}

#[test]
fn closure_capture_copies_and_the_later_read_moves() {
    // Native Windows keeps the documented heap fallback for local binding initializers.
    allocations_by_target(
        r"def f :: [i64] -> i64 = \xs -> { let g = \i -> xs[i]; let ys = Array.__set 0 9 xs; g 0 + ys[0] }",
        "f",
        [if cfg!(windows) { 2 } else { 1 }, 1],
    );
}

#[test]
fn moves_the_last_read_in_each_branch() {
    allocations(PROBE, "branch_reads", 0);
}

#[test]
fn recursive_array_accumulators_have_no_clone_in_the_lifted_worker() {
    let module = analyze(
        r"def fill :: i64 -> [i64] -> [i64] = \n values ->
    let rec go = \i xs -> if i == n then xs else go (i + 1) (Array.__set 0 i xs)
    go 0 values",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let functions: std::collections::BTreeMap<_, _> = ir
            .split("\n\n")
            .filter(|block| block.starts_with("define "))
            .map(|block| {
                (
                    block
                        .lines()
                        .next()
                        .unwrap()
                        .split('@')
                        .nth(1)
                        .unwrap()
                        .split('(')
                        .next()
                        .unwrap(),
                    block,
                )
            })
            .collect();
        let mut pending = vec!["tz.fn.Main.fill"];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            let function = functions[name];
            assert!(!function.contains("ptr @tz.alloc("), "{function}");
            for line in function.lines().filter(|line| line.contains("call ")) {
                let Some(target) = line
                    .split('@')
                    .nth(1)
                    .and_then(|call| call.split('(').next())
                else {
                    continue;
                };
                if target.starts_with("tz.specialized.") || target.starts_with("tz.fn.Main.") {
                    pending.push(target);
                }
            }
        }
        assert!(seen.len() >= 2);
    }
}

#[test]
fn moves_a_self_update() {
    allocations(
        r"def f :: [i64] -> [i64] = \xs -> { let mut ys = xs; ys = Array.__set 0 1 ys; ys }",
        "f",
        0,
    );
}

#[test]
fn copies_a_read_before_a_partial_assignment() {
    allocations(
        r"def f :: [i64] -> i64 = \xs -> { let mut a = xs; let b = Array.__set 0 9 a; Array.write 0 3 (ref mut a[0..]); a[0] + b[0] }",
        "f",
        1,
    );
}

#[test]
fn moves_a_self_update_in_a_loop() {
    allocations(PROBE, "loop_update", 0);
}

#[test]
fn while_and_nested_loop_fixed_points_preserve_self_updates() {
    allocations(
        r"def f :: [i64] -> i64 -> [i64] = \xs n ->
    let mut ys = xs
    let mut i = 0
    while i < n do
        i = i + 1
        for j in 0 .. 2 do
            if j == 1 then continue else ()
            ys = Array.__set 0 i ys
        if i == 2 then continue else ()
        ys = Array.__set 1 i ys
    ys",
        "f",
        0,
    );
}

#[test]
fn short_circuit_skips_or_transfers_without_losing_later_reads() {
    allocations(
        r"def consume :: [i64] -> bool = \xs -> xs.length == 0
def f :: bool -> [i64] -> bool = \c xs -> c || consume xs",
        "f",
        0,
    );
    allocations(
        r"def consume :: [i64] -> bool = \xs -> xs.length == 0
def f :: bool -> [i64] -> bool = \c xs ->
    let taken = c || consume xs
    taken && xs.length == 0",
        "f",
        1,
    );
}

#[test]
fn copies_a_loop_invariant_read() {
    allocations(PROBE, "invariant_loop", 1);
}

#[test]
fn copies_before_a_break_when_the_local_is_read_after_the_loop() {
    allocations(
        r"def f :: [i64] -> i64 = \xs ->
    let mut total = 0
    for i in 0 .. 3 do
        let ys = Array.__set 0 i xs
        total = total + ys[0]
        if i == 2 then break else ()
    total + xs[1]",
        "f",
        1,
    );
}

#[test]
fn copies_before_a_jump_in_the_condition_of_an_inner_loop() {
    // The `break` leaves the `for`, after which `xs` is read.
    allocations(
        r"def last :: own [i64] -> i64 = \xs -> xs[2]
def f :: i64 -> i64 = \stop ->
    let mut xs = new [i64](3, \i -> i)
    let mut total = 0
    for k in 0 ..< 3 do
        while { total = total + last xs; if k == stop then break; false } do break
        xs = new [i64](3, \i -> i + k)
    total + xs.length",
        "f",
        3,
    );
}

#[test]
fn moves_a_loop_local() {
    allocations(
        r"def f :: i64 -> i64 = \n ->
    let mut total = 0
    for i in 0 .. n do
        let xs = new [i64](2, \_k -> i)
        let ys = Array.__set 0 i xs
        total = total + ys[0]
    total",
        "f",
        1,
    );
}

#[test]
fn continue_keeps_the_head_live() {
    allocations(
        r"def f :: [i64] -> i64 = \xs ->
    let mut total = 0
    for i in 0 .. 3 do
        let ys = Array.__set 0 i xs
        total = total + ys[0]
        if i % 2 == 0 then continue else ()
    total",
        "f",
        1,
    );
}

#[test]
fn break_in_a_later_argument_preserves_the_old_value() {
    allocations(
        r"def put :: [i64] -> i64 -> [i64] = \ys v -> Array.__set 0 v ys
def f :: [i64] -> [i64] = \xs ->
    let mut ys = xs
    for i in 0 .. 3 do
        ys = put ys (if i == 2 then { break; i } else i)
    ys",
        "f",
        1,
    );
}

#[test]
fn break_in_an_earlier_argument_leaves_the_array_unmoved() {
    allocations(
        r"def f :: [i64] -> [i64] = \xs ->
    let mut ys = xs
    for i in 0 .. 3 do
        ys = Array.__set 0 (if i == 2 then { break; i } else i) ys
    ys",
        "f",
        0,
    );
}

#[test]
fn guard_falls_through_keeps_the_local_live() {
    allocations(
        r"def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs when xs[0] > 10 -> xs[0]
    | Maybe.Some xs -> xs[1]
    | Maybe.None -> 0",
        "f",
        0,
    );
}

#[test]
fn an_explicit_guard_read_cannot_move_the_aliased_subject() {
    // Arm 1's guard consumes `m` (copied once because `opaque` marks it non-last); once the guard
    // finishes, arm 1 moves `xs` out of `m` (PR95: 1 alloc total). Arm 2 reads `xs` in place (PR56).
    allocations(
        r"def accepts :: Maybe<[i64]> -> bool = \m ->
    match m with | Maybe.Some xs -> xs[0] >= 0 | Maybe.None -> false
def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs when accepts m -> xs[0] + xs[2]
    | Maybe.Some xs -> xs[1]
    | Maybe.None -> 0",
        "f",
        1,
    );
    // When arm 2 also consumes `xs`, only the guard's copy of `m` remains (PR95: 1 alloc total).
    allocations(
        r"def accepts :: Maybe<[i64]> -> bool = \m ->
    match m with | Maybe.Some xs -> xs[0] >= 0 | Maybe.None -> false
def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs when accepts m -> xs[0] + xs[2]
    | Maybe.Some xs -> (Array.__set 0 7 xs)[1]
    | Maybe.None -> 0",
        "f",
        1,
    );
}

#[test]
fn moves_in_each_arm() {
    allocations(
        r"def f :: i64 -> [i64] -> [i64] = \n xs ->
    match n with
    | 0 -> Array.__set 0 9 xs
    | _ -> xs",
        "f",
        0,
    );
}

#[test]
fn match_arm_reads_after_a_binding() {
    allocations(
        r"def f :: [i64] -> i64 = \xs ->
    match xs with
    | bound -> { let ys = Array.__set 0 9 xs; ys[0] + bound[0] }",
        "f",
        1,
    );
}

#[test]
fn moves_a_payload_out_of_a_temporary() {
    allocations(PROBE, "match_temp", 1);
}

#[test]
fn copies_fields_nested_inside_a_union_payload() {
    allocations(
        r"def f :: Maybe<([i64] * i64)> -> [i64] = \value ->
    match value with
    | Maybe.Some (items, _) -> items
    | Maybe.None -> []",
        "f",
        1,
    );
}

#[test]
fn moves_a_payload_out_of_a_last_use_local() {
    allocations(PROBE, "match_result", 0);
}

#[test]
fn copies_a_payload_when_the_local_is_used_after_the_match() {
    // PR56: read-only Copy payload bindings view `m` in place even when `m` is reused later.
    allocations(
        r"def f :: Maybe<[i64]> -> i64 = \m ->
    let first = match m with | Maybe.Some xs -> xs[0] | Maybe.None -> 0
    let second = match m with | Maybe.Some xs -> xs[1] | Maybe.None -> 0
    first + second",
        "f",
        0,
    );
    // Consuming the bound payload still copies while `m` is used afterwards.
    allocations(
        r"def f :: Maybe<[i64]> -> i64 = \m ->
    let first = match m with | Maybe.Some xs -> (Array.__set 0 9 xs)[0] | Maybe.None -> 0
    let second = match m with | Maybe.Some xs -> xs[1] | Maybe.None -> 0
    first + second",
        "f",
        1,
    );
}

#[test]
fn copies_overlapping_bindings() {
    // PR56: read-only overlapping bindings view the scrutinee in place (0 copies).
    allocations(
        r"def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs as whole -> xs[0] + (match whole with | Maybe.Some ys -> ys[1] | Maybe.None -> 0)
    | Maybe.None -> 0",
        "f",
        0,
    );
    // Consuming an overlapping binding still copies.
    allocations(
        r"def consume_opt :: Maybe<[i64]> -> i64 = \v -> match v with | Maybe.Some ys -> ys[1] | Maybe.None -> 0
def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs as whole -> (Array.__set 0 9 xs)[0] + consume_opt whole
    | Maybe.None -> 0",
        "f",
        2,
    );
}

#[test]
fn copies_a_payload_reached_through_an_element() {
    // PR56: reading `xs[0]` from an array element views it in place (0 copies).
    allocations(
        r"def f :: [Maybe<[i64]>] -> i64 = \rows ->
    match rows[0] with | Maybe.Some xs -> xs[0] | Maybe.None -> 0",
        "f",
        0,
    );
    // Consuming the payload reached through an element still copies.
    allocations(
        r"def f :: [Maybe<[i64]>] -> [i64] = \rows ->
    match rows[0] with | Maybe.Some xs -> xs | Maybe.None -> []",
        "f",
        1,
    );
}

#[test]
fn user_drop_can_still_observe_the_unmoved_record_and_union_payloads() {
    // PR56: read-only bindings view the payload in place without moving or copying, leaving
    // `bag` intact for `Drop.drop`.
    allocations(
        r"extern def drop_log :: i64 -> unit
record Bag { items: [i64] }
instance Drop<Bag> { fn drop value = drop_log value.items.length }
def f :: Bag -> i64 = \bag -> match bag with | { items = xs } -> xs[0]",
        "f",
        0,
    );
    allocations(
        r"extern def drop_log :: i64 -> unit
union Bag = Empty | Full of [i64]
instance Drop<Bag> { fn drop value = drop_log (match value with | Full xs -> xs.length | Empty -> 0) }
def f :: Bag -> i64 = \bag -> match bag with | Full xs -> xs[0] | Empty -> 0",
        "f",
        0,
    );
    // Consuming the payload out of a Drop value still copies so `Drop.drop` observes the original.
    allocations(
        r"extern def drop_log :: i64 -> unit
record Bag { items: [i64] }
instance Drop<Bag> { fn drop value = drop_log value.items.length }
def f :: Bag -> [i64] = \bag -> match bag with | { items = xs } -> xs",
        "f",
        1,
    );
    allocations(
        r"extern def drop_log :: i64 -> unit
union Bag = Empty | Full of [i64]
instance Drop<Bag> { fn drop value = drop_log (match value with | Full xs -> xs.length | Empty -> 0) }
def f :: Bag -> [i64] = \bag -> match bag with | Full xs -> xs | Empty -> []",
        "f",
        1,
    );
}

#[test]
fn copies_all_bindings_of_a_guarded_arm_until_the_guard_passes() {
    allocations(
        r"def f :: Maybe<[i64]> -> i64 = \m ->
    match m with
    | Maybe.Some xs when xs[0] > 100 -> xs[1]
    | Maybe.Some xs -> xs[0] + xs[1]
    | Maybe.None -> 0",
        "f",
        0,
    );
}

#[test]
fn borrowed_and_foreach_sources_are_never_transferred() {
    allocations(
        r"def f :: [[i64]] -> i64 = \rows ->
    let mut total = 0
    for row in rows do
        let kept = row
        total = total + kept[0]
    total",
        "f",
        1,
    );
}

#[test]
fn pm10_b1_b2_b3_b4_borrow_lifetimes() {
    // B1: borrow that ends at a direct call allows a later last-use move (0 copies).
    allocations(
        r"def f :: [i64] -> [i64] = \xs -> { let _n = Array.len (ref xs); xs }",
        "f",
        0,
    );
    // B1 with slice write: only the initial `new` allocates (1 allocation).
    allocations(
        r"def f :: i64 -> [i64] = \n -> { let mut out = new [i64](n, \i -> i); Array.write 0 7 (ref mut out[0..]); out }",
        "f",
        1,
    );
    // B2: consuming read in a later argument of the SAME call copies because the earlier borrow is live at the call.
    allocations(
        r"def pair_sum :: ref [i64] -> [i64] -> i64 = \r ys -> r[0] + ys[0]
def f :: [i64] -> i64 = \xs -> pair_sum (ref xs) (Array.__set 0 9 xs)",
        "f",
        1,
    );
    // B3: local window bound with `let` whose only uses are B1 calls ends before the root's final move.
    allocations(
        r"record View { r } { data: ref { r } [i64] }
def make_view { r } :: ref { r } [i64] -> View { r } = \xs -> View { data: xs }
def read_view :: ref View -> i64 = \v -> v.data[0]
def f :: [i64] -> [i64] = \xs -> { let v = make_view (ref xs); let _x = read_view (ref v); xs }",
        "f",
        0,
    );
    // B3 negative: a window with a user Drop runs at scope exit, so the root must still copy.
    allocations(
        r"extern def sink :: i64 -> unit
record Guard { r } { data: ref { r } [i64] }
instance Drop<Guard> { fn drop g = sink g.data[0] }
def make_guard { r } :: ref { r } [i64] -> Guard { r } = \xs -> Guard { data: xs }
def f :: [i64] -> [i64] = \xs -> { let _g = make_guard (ref xs); Array.__set 0 9 xs }",
        "f",
        1,
    );
    // B4 negative: stashing a borrow through an owned record holding `ref mut` or through an exclusive slice keeps the copy.
    allocations(
        r"record View { r } { data: ref { r } [i64] }
record Slot { q r } { dst: ref mut { q } View { r } }
def stash { q r } :: ref { r } [i64] -> Slot { q r } -> unit = \src slot -> *slot.dst = View { data: src }
def f :: [i64] -> i64 = \xs ->
    let fallback = [0, 0]
    let mut v = View { data: ref fallback }
    let slot = Slot { dst: ref mut v }
    stash (ref xs) slot
    let ys = Array.__set 0 9 xs
    v.data[0] + ys[0]",
        "f",
        1,
    );
    allocations(
        r"record View { r } { data: ref { r } [i64] }
def put { r } :: ref { r } [i64] -> ref mut [View { r }..] -> unit = \src views -> Array.write 0 (View { data: src }) views
def f { r } :: [i64] -> [View { r }] -> i64 = \xs init_views ->
    let mut views = init_views
    put (ref xs) (ref mut views[0..])
    let ys = Array.__set 0 9 xs
    views[0].data[0] + ys[0]",
        "f",
        1,
    );
    // Edition 2027+ A39 field exclusive borrow followed by returning the Copy record moves `b` (0 copies).
    let ed27 = tsuzuri::analyze_with_edition(
        "record Boxed { xs: [i64] }\ndef f :: own Boxed -> Boxed = \\b -> { let mut m = b; Array.write 0 7 (ref mut m.xs[0..]); m }\n0",
        tsuzuri::syntax::Edition::E2027,
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ed27, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            body(&ir, "f")
                .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                .matches("call ptr @tz.alloc")
                .count(),
            0
        );
    }
}

#[test]
fn a53_top_level_view_borrow_ends_at_last_use() {
    let accepted = [
        // Ticket reproducer: top-level exclusive slice whose result is a non-scalar array.
        "let mut values = [1, 2, 3]\nlet s = ref mut values[0..]\nArray.write 0 9 s\nvalues\n",
        // Same body with Array.swap_in and Array.set.
        "let mut values = [1, 2, 3]\nlet s = ref mut values[0..]\nArray.swap_in 0 1 s\nvalues\n",
        "let mut values = [1, 2, 3]\nlet s = ref mut values\nArray.set 0 9 s\nvalues\n",
        // Vec.at_mut exclusive reference followed by consuming Vec.to_array as top-level result.
        "let mut values = Vec.of_array [1, 2, 3]\nlet slot = Vec.at_mut 1 (ref mut values)\nderef slot = 20\nVec.to_array values\n",
        // Intermediate move before top-level non-scalar result.
        "let mut values = Vec.of_array [1, 2, 3]\nlet slot = Vec.at_mut 1 (ref mut values)\nderef slot = 20\nlet w = values\nVec.to_array w\n",
        // Equivalent block inside a call expression and match arm inside a call expression.
        "def consume :: [i64] -> i64\nfn consume xs = xs[0]\nconsume ({ let mut values = [1, 2, 3]; let s = ref mut values[0..]; Array.write 0 9 s; values })\n",
        "def consume :: [i64] -> i64\nfn consume xs = xs[0]\nlet mut values = [1, 2, 3]\nconsume (match ref mut values[0..] with\n| s ->\n    Array.write 0 9 s\n    values)\n",
    ];
    for source in accepted {
        let module =
            analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
    }

    // Same body inside a function matches top-level acceptance.
    let in_fn = "def f :: unit -> [i64]\nfn f _u =\n    let mut values = [1, 2, 3]\n    let s = ref mut values[0..]\n    Array.write 0 9 s\n    values\nf ()\n";
    let fn_module = analyze(in_fn).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(llvm::emit(&fn_module, llvm::Entry::Console).is_ok());

    // Negative cases: borrow still used later or returned must remain rejected.
    let rejected = [
        (
            "let mut values = [1, 2, 3]\nlet s = ref mut values[0..]\nlet w = values\nArray.write 0 9 s\nw\n",
            "E1014",
        ),
        (
            "let mut values = Vec.of_array [1, 2, 3]\nlet slot = Vec.at_mut 1 (ref mut values)\nlet w = values\nderef slot = 20\nVec.to_array w\n",
            "E1014",
        ),
        (
            "let mut values = [1, 2, 3]\nlet s = ref mut values[0..]\nArray.write 0 9 s\ns\n",
            "E1013",
        ),
        (
            "def consume :: [i64] -> i64\nfn consume xs = xs[0]\nlet mut values = [1, 2, 3]\nlet s = ref mut values[0..]\nlet _ = consume ({ let w = values; w })\nArray.write 0 9 s\n0\n",
            "E1014",
        ),
    ];
    for (source, code) in rejected {
        let err = analyze(source).expect_err(source);
        assert_eq!(err.code, code, "{source}\n{}", err.message);
    }
}

/// A program whose function `t` calls `many`, a function of `width` parameters, `calls` times, calls the function value
/// that its parameter holds, and gives an array away at its last read. A test block checks what `t (\x -> x + 1)`
/// returns, which is worked out here (1 for `xs[0]`, the first and the last argument of each call of `many`, 2 for `f 1`
/// and 3 for `pair_sum xs`), and that `t` allocates the array once: it gives the array away and does not copy it.
fn wide_calls(calls: usize, width: usize) -> String {
    let parameters: Vec<_> = (0..width)
        .map(|j| match j {
            0 => "a0".to_string(),
            j if j + 1 == width => format!("a{j}"),
            j => format!("_a{j}"),
        })
        .collect();
    let mut source = format!(
        "@inline(never)\ndef kept :: own [i64] -> [i64] = \\items -> items\n\
         @inline(never)\ndef pair_sum :: own [i64] -> i64 = \\xs -> xs[0] + xs[1]\n\
         @inline(never)\ndef many :: {}i64 = \\{} -> a0 + a{}\n\
         @inline(never)\ndef t :: own (i64 -> i64) -> i64 = \\f ->\n    let xs = kept [1, 2, 3]\n    let mut acc = xs[0]\n",
        "own i64 -> ".repeat(width),
        parameters.join(" "),
        width - 1
    );
    let mut expected = 1 + 2 + 3;
    for call in 0..calls {
        let arguments: Vec<_> = (0..width).map(|j| ((call + j) % 7).to_string()).collect();
        source += &format!("    acc = acc + many {}\n", arguments.join(" "));
        expected += call % 7 + (call + width - 1) % 7;
    }
    source
        + &format!(
            "    acc = acc + f 1\n    acc + pair_sum xs\n\n\
             test \"t\" =\n    let start = Alloc.snapshot ()\n    let result = t (\\x -> x + 1)\n    \
             let used = Alloc.since start\n    \
             Test.is_true (result == {expected} && used.allocs == 1 && used.frees == 1)\n"
        )
}

/// The emitter and `copies::sites` (which lists the copies that the emitter may make) analyse a body for the last uses of
/// its reads, each within `last_use::BUDGET` visits. The emitter must not give up where `copies::sites` does not: it would
/// copy `xs`, which `copies::sites` lists as moved, and a compiler built with debug assertions panics. The emitter once
/// gave up first on 20 calls of 120 arguments and on 150 calls of 40 arguments.
#[test]
fn a_function_of_wide_calls_still_gives_its_array_away_at_the_last_read() {
    for (calls, width) in [(20, 120), (150, 40)] {
        let module = analyze(&wide_calls(calls, width))
            .unwrap_or_else(|error| panic!("{calls} calls of {width}: {}", error.message));
        for target in [Target::Native, Target::Wasm32] {
            let report = driver::run_tests(
                &module,
                &TestOptions {
                    target,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{calls} calls of {width}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert_eq!(
                report.results[0].failure.as_deref(),
                None,
                "{calls} calls of {width} arguments on {target:?}\n{}",
                report.results[0].output
            );
        }
    }
}

#[test]
fn gd65_two_step_and_active_pattern_copy_view_stability() {
    let source = r#"
record Spec { title: string, args: [i64] }
record Job { spec: Spec, priority: i64 }

def priority :: own Job -> i64 = \j -> j.priority

def (|Row|_|) :: ref [Job] -> i64 -> Maybe<ref Job> = \table key ->
    if key >= 0 && key < table.length then Some (ref table[key]) else None

def (|First|) :: ref [Job] -> i64 -> ref Job = \table _ -> ref table[0]

def moved :: own Job -> i64 = \first ->
    let { spec } = ref first
    let { args } = spec
    let _ = priority first
    Array.sum args

def replaced :: own [Job] -> own Job -> i64 = \jobs next ->
    let mut table = jobs
    let { spec } = table[0]
    let { args } = spec
    table[0] = next
    Array.sum args

def active_replaced :: own [Job] -> own [Job] -> i64 = \jobs next ->
    let mut table = jobs
    match 0 with
    | Row (ref table) ({ spec }) ->
        let { args } = spec
        table = next
        Array.sum args
    | _ -> -1

def active_first :: own [Job] -> own [Job] -> i64 = \jobs next ->
    let mut table = jobs
    match 0 with
    | First (ref table) ({ spec }) ->
        let { args } = spec
        table = next
        Array.sum args

def two_lets :: own [Job] -> i64 = \jobs ->
    let { spec } = jobs[0]
    let { args } = spec
    Array.sum args + jobs.length

def recognized :: own [Job] -> i64 = \jobs ->
    match 0 with
    | Row (ref jobs) ({ spec }) ->
        let { args } = spec
        Array.sum args + jobs.length
    | _ -> 0

def other_changed :: own [Job] -> i64 -> i64 = \jobs n ->
    let mut others = [n, n]
    let { spec } = jobs[0]
    let { args } = spec
    others[0] = 7
    Array.sum args + others[0]
"#;
    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    for (name, expected) in [
        ("moved", 1),
        ("replaced", 1),
        ("active_replaced", 1),
        ("active_first", 1),
        ("two_lets", 0),
        ("recognized", 0),
        ("other_changed", 0),
    ] {
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                body(&ir, name)
                    .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                    .matches("call ptr @tz.alloc")
                    .count(),
                expected,
                "{name} wasm={wasm}\n{}",
                body(&ir, name)
            );
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

#[test]
fn gd65_chained_or_pattern_copy_view_stability_is_linear() {
    let mut source = String::from(
        r#"
record Spec { title: string, args: [i64] }
record Job { spec: Spec, priority: i64 }

def (|Join|_|) {r s} :: ref {r} [Job] -> ref {s} [Job] -> i64 -> Maybe<ref {r} [Job]> = \a _ _ -> Some a

def (|Tail|_|) :: ref [|Job|] -> i64 -> Maybe<ref [|Job|]> = \xs _ -> Some xs

def diamond :: own [Job] -> i64 = \jobs ->
    let p0 = ref jobs
"#,
    );
    let diamond_levels = 25usize;
    for i in 0..diamond_levels {
        let indent = "    ".repeat(i + 1);
        source.push_str(&format!("{indent}let a{i} = p{i}\n"));
        source.push_str(&format!("{indent}let b{i} = p{i}\n"));
        source.push_str(&format!("{indent}match 0 with\n"));
        source.push_str(&format!("{indent}| Join a{i} b{i} p{} ->\n", i + 1));
    }
    let inner = "    ".repeat(diamond_levels + 1);
    source.push_str(&format!("{inner}let {{ spec }} = p{diamond_levels}[0]\n"));
    source.push_str(&format!("{inner}let {{ args }} = spec\n"));
    source.push_str(&format!("{inner}Array.sum args + jobs.length\n"));
    for i in (0..diamond_levels).rev() {
        let indent = "    ".repeat(i + 1);
        source.push_str(&format!("{indent}| _ -> 0\n"));
    }

    let push_tail_or = |out: &mut String, header: &str, extra_mutation: &str| {
        out.push_str(header);
        let levels = 4usize;
        for i in 0..levels {
            let indent = "    ".repeat(i + 1);
            let prev = format!("(ref p{i})");
            let next = format!("(_ :: p{})", i + 1);
            out.push_str(&format!("{indent}match 0 with\n"));
            out.push_str(&format!(
                "{indent}| Tail {prev} {next} | Tail {prev} {next} ->\n"
            ));
        }
        let indent = "    ".repeat(levels + 1);
        out.push_str(&format!("{indent}match p{levels} with\n"));
        out.push_str(&format!("{indent}| head :: _ ->\n"));
        out.push_str(&format!("{indent}    let {{ spec }} = head\n"));
        out.push_str(&format!("{indent}    let {{ args }} = spec\n"));
        if !extra_mutation.is_empty() {
            out.push_str(&format!("{indent}    {extra_mutation}\n"));
        }
        out.push_str(&format!("{indent}    Array.sum args + p0.length\n"));
        out.push_str(&format!("{indent}| [||] -> 0\n"));
        for i in (0..levels).rev() {
            let indent = "    ".repeat(i + 1);
            out.push_str(&format!("{indent}| _ -> 0\n"));
        }
    };
    push_tail_or(
        &mut source,
        "\ndef chained_tail_or :: own [|Job|] -> i64 = \\p0 ->\n",
        "",
    );
    push_tail_or(
        &mut source,
        "\ndef chained_tail_or_mutated :: own [|Job|] -> own [|Job|] -> i64 = \\jobs next ->\n    let mut p0 = jobs\n",
        "p0 = next",
    );

    let module = tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    for (name, expected) in [
        ("chained_tail_or", 0),
        ("chained_tail_or_mutated", 1),
        ("diamond", 1),
    ] {
        assert_eq!(
            body(&ir, name)
                .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                .matches("call ptr @tz.alloc")
                .count(),
            expected,
            "{name}\n{}",
            body(&ir, name)
        );
    }
}

#[test]
fn pipe_moves_last_uses_and_keeps_b1_borrows() {
    let source = r"
@no_copy
def f1 :: own [i64] -> [i64] = \mut xs ->
    xs = xs |> Array.update_at 0 1
    xs

@no_copy
def f2 :: bool -> own [i64] -> [i64] = \c xs ->
    if c then xs |> Array.update_at 0 1 else xs |> Array.update_at 1 2

@no_copy
def f3 :: own [i64] -> [i64] = \mut xs ->
    for i in 0 ..< 3 do
        xs = xs |> Array.update_at i 1 |> Array.update_at i 2
    xs

@no_copy
def f4 :: own [i64] -> ([i64] -> [i64]) -> [i64] = \mut xs f ->
    for _ in 0 ..< 3 do
        xs = xs |> f
    xs

@no_copy
def f5a :: own [i64] -> [i64] = \xs ->
    let _ = xs |> Array.sum
    xs

@no_copy
def f5b :: own [i64] -> [i64] = \xs ->
    let _ = xs |> Array.contains 3
    xs

@no_copy
def f6 :: own [i64] -> ([i64] * i64) = \mut xs ->
    let mut t = 0
    for i in 0 ..< 3 do
        xs = Array.update_at i 1 xs
        t = t + (xs |> Array.sum)
    (xs, t)

@no_copy
def f7 :: own [i64] -> ([i64] * i64) = \mut xs ->
    let mut t = 0
    for i in 0 ..< 3 do
        xs = Array.update_at i 1 xs
        t = t + (ref xs[0..<2] |> Array.sum)
    (xs, t)

@no_copy
def f8 :: own [i64] -> [i64] = \mut xs ->
    ref mut xs |> Array.write 0 1
    let ys = Array.update_at 0 5 xs
    ys

def pipe_copy_operand :: [i64] -> [i64] = \xs ->
    xs |> Array.update_at 0 (xs[0] + 1)

def pipe_copy_after :: [i64] -> ([i64] * i64) = \xs ->
    let ys = xs |> Array.update_at 0 9
    (ys, xs[0])
";
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for name in ["f1", "f2", "f3", "f4", "f5a", "f5b", "f6", "f7", "f8"] {
            assert_eq!(
                body(&ir, name)
                    .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                    .matches("call ptr @tz.alloc")
                    .count(),
                0,
                "{name} (wasm={wasm})\n{}",
                body(&ir, name)
            );
        }
        for name in ["pipe_copy_operand", "pipe_copy_after"] {
            assert_eq!(
                body(&ir, name)
                    .replace("call nonnull ptr @tz.alloc", "call ptr @tz.alloc")
                    .matches("call ptr @tz.alloc")
                    .count(),
                1,
                "{name} (wasm={wasm})\n{}",
                body(&ir, name)
            );
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }

    let operand_error = analyze(
        r"
@no_copy
def operand :: own [i64] -> [i64] = \mut xs ->
    for i in 0 ..< 3 do
        xs = xs |> Array.update_at i (xs[i] + 1)
    xs
",
    )
    .expect_err("operand reads xs[i] after piping xs");
    assert_eq!(operand_error.code, "E1031", "{}", operand_error.message);

    // A pipe into a returning-function call or unsaturated call must still stay excluded by B4.
    let partial_error = analyze(
        r"
def make_reader :: i64 -> (ref [i64] -> i64) = \k ->
    if k >= 0 then \xs -> xs[k] else \xs -> 0
@no_copy
def f :: own [i64] -> [i64] = \xs ->
    let _ = ref xs |> make_reader 0
    xs
",
    )
    .expect_err("make_reader returns a closure whose loan cannot be proved scoped");
    assert_eq!(partial_error.code, "E1031", "{}", partial_error.message);
}

#[test]
fn pr95_match_bindings_move_without_extra_copies() {
    let source = r"
def make_pair :: i64 -> (i64 * [i64]) = \i -> (i, [i])
def make_some :: i64 -> Maybe<[i64]> = \i -> Maybe.Some [i]
def size_part :: ([i64] | string) -> i64 = \part ->
    match part with
    | :? [i64] as xs -> xs.length
    | :? string as s -> s.length

def pair_loop :: i64 -> [i64] = \n ->
    let mut kept: [i64] = []
    for i in 0 ..< n do
        let (_, a) = make_pair i
        kept = a
    kept

def some_loop :: i64 -> [i64] = \n ->
    let mut kept: [i64] = []
    for i in 0 ..< n do
        match make_some i with
        | Maybe.Some a -> kept = a
        | Maybe.None -> ()
    kept

def nested_maybe_pair :: own Maybe<string * [i64]> -> [i64] = \value ->
    match value with
    | Maybe.Some pair ->
        match pair with
        | (_, numbers) -> numbers
    | Maybe.None -> []

def narrowed_union :: own ([i64] | string | i64) -> i64 = \value ->
    match value with
    | :? ([i64] | string) as part -> size_part part
    | :? i64 as k -> k
";
    for (name, expected) in [
        ("pair_loop", 0),
        ("some_loop", 0),
        ("nested_maybe_pair", 0),
        ("narrowed_union", 0),
    ] {
        allocations(source, name, expected);
    }
}

#[test]
fn gd05_single_use_before_loop_moves_field() {
    let source = r"
record S { a: [i64], n: i64 }

def keep :: own [i64] -> [i64] = \a -> a

@no_copy
def after :: own S -> i64 = \s ->
    let t = keep s.a
    let mut c = 0
    for _i in 0 ..< 3 do c = c + 1
    t.length + c
";
    allocations(source, "after", 0);

    let err = analyze(
        r"
record S { a: [i64], n: i64 }

def keep :: own [i64] -> [i64] = \a -> a

@no_copy
def inside :: own S -> i64 = \s ->
    let mut c = 0
    for _i in 0 ..< 3 do
        let t = keep s.a
        c = c + t.length
    c
",
    )
    .expect_err("reading s.a inside the loop still copies");
    assert_eq!(err.code, "E1031", "{}", err.message);
}
