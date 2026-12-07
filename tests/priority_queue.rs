use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) {
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{source}");
    }
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn priority_queue_is_opaque_noncopy_and_opt_in() {
    accepts(
        "let queue: PriorityQueue<string, i64> = PriorityQueue.empty()\n\
         let queue = PriorityQueue.enqueue \"task\" 5 queue\n\
         PriorityQueue.length (ref queue)",
    );
    for source in [
        "let queue: PriorityQueue<i64, i64> = PriorityQueue { items: Vec.empty(), count: 0 }\n0",
        "let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 2\nqueue.count",
        "let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 2\nqueue.items.length",
        "let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 2\nlet other = { queue with count = 0 }\nPriorityQueue.length (ref other)",
        "let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 2\nmatch queue with | PriorityQueue { items = items, count = count } -> count",
        "let entry = PriorityQueue.Entry { element: 1, priority: 2 }\n0",
    ] {
        rejects(source, "E1022");
    }
    rejects(
        "let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 2\n\
         let other = queue\n\
         PriorityQueue.length (ref queue) + PriorityQueue.length (ref other)",
        "E1012",
    );
    rejects(
        "export def bad :: PriorityQueue<i64, i64>\nfn bad = PriorityQueue.empty()",
        "E1008",
    );
    let error = analyze_modules(&[("PriorityQueue", "")]).unwrap_err();
    assert_eq!(error.code, "E1011", "{}", error.message);
    assert!(error.message.contains("reserved"), "{}", error.message);

    // Unused opt-in module emits no IR.
    let baseline = analyze("let mut xs = Vec.of_array [3, 1, 2]\nVec.length (ref xs)").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&baseline, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("PriorityQueue"), "{ir}");
    }
}

#[test]
fn priority_queue_preserves_borrowing_and_store_safety() {
    // Borrowing an outer value inside an owned queue is accepted.
    accepts(
        "let text = \"outer\"\n\
         let queue: PriorityQueue<ref string, i64> = PriorityQueue.empty()\n\
         let queue = PriorityQueue.enqueue (ref text) 1 queue\n\
         match PriorityQueue.peek (ref queue) with\n\
         | Maybe.Some (item, _) -> item.length\n\
         | Maybe.None -> 0",
    );
    // Moving the borrowed owner while the queue still holds its reference is rejected (E1014).
    rejects(
        "let text = \"outer\"\n\
         let queue = PriorityQueue.empty() |> PriorityQueue.enqueue (ref text) 1\n\
         let moved = text\n\
         PriorityQueue.length (ref queue) + moved.length",
        "E1014",
    );
    // Storing a borrowed value through `enqueue_mut` into a longer-lived queue is rejected (A31, E1013).
    rejects(
        "let mut queue: PriorityQueue<ref string, i64> = PriorityQueue.empty()\n\
         {\n\
             let local = \"short\";\n\
             PriorityQueue.enqueue_mut (ref local) 1 (ref mut queue)\n\
         }\n\
         PriorityQueue.length (ref queue)",
        "E1013",
    );
    // `peek` borrows the queue and prevents mutation while alive.
    rejects(
        "let mut queue = PriorityQueue.of_array [(\"a\", 1), (\"b\", 2)]\n\
         let top = PriorityQueue.peek (ref queue)\n\
         PriorityQueue.enqueue_mut \"c\" 0 (ref mut queue)\n\
         match top with | Maybe.Some (item, _) -> item.length | Maybe.None -> 0",
        "E1014",
    );
    // `peek` borrow cannot outlive the queue.
    rejects(
        "let top = { let queue = PriorityQueue.of_array [(\"a\", 1)]; PriorityQueue.peek (ref queue) }\n\
         match top with | Maybe.Some (item, _) -> item.length | Maybe.None -> 0",
        "E1013",
    );
    // Priority must implement Ord.
    rejects(
        "record Unordered { x: i64 }\n\
         let queue = PriorityQueue.empty() |> PriorityQueue.enqueue 1 (Unordered { x: 1 })\n\
         PriorityQueue.length (ref queue)",
        "E1005",
    );
}

const BEHAVIOR: &str = r#"
private def eq :: Eq<'a> => own 'a -> own 'a -> unit
fn eq actual expected = Test.equal (ref actual) (ref expected)

private def is_nan :: own f64 -> bool
fn is_nan value = value != value

private def drain_priorities :: Ord<'p> => own PriorityQueue<'e, 'p> -> ['p]
fn drain_priorities queue =
    let mut current = queue
    let mut out: Vec<'p> = Vec.empty()
    while !(PriorityQueue.is_empty (ref current)) do
        match PriorityQueue.dequeue current with
        | (rest, Maybe.Some (_, priority)) ->
            current = rest
            out = Vec.push_owned priority out
        | (rest, Maybe.None) -> current = rest
    Vec.to_array out

private def drain_mut_priorities :: (Ord<'p>, Copy<'e>, Copy<'p>) => ref mut PriorityQueue<'e, 'p> -> ['p]
fn drain_mut_priorities queue =
    let mut out: Vec<'p> = Vec.empty()
    while !(PriorityQueue.is_empty (ref queue)) do
        match PriorityQueue.dequeue_mut queue with
        | Maybe.Some (_, priority) -> out = Vec.push_owned priority out
        | Maybe.None -> ()
    Vec.to_array out

test "empty and single-element queues" =
    let empty: PriorityQueue<i64, i64> = PriorityQueue.empty()
    eq (PriorityQueue.length (ref empty)) 0
    eq (PriorityQueue.capacity (ref empty)) 0
    eq (PriorityQueue.is_empty (ref empty)) true
    eq (Maybe.is_none (ref (PriorityQueue.peek (ref empty)))) true
    match PriorityQueue.dequeue empty with
    | (still_empty, popped) ->
        eq (PriorityQueue.length (ref still_empty)) 0
        eq (Maybe.is_none (ref popped)) true
    let one = PriorityQueue.empty() |> PriorityQueue.enqueue 42 7
    eq (PriorityQueue.length (ref one)) 1
    eq (PriorityQueue.is_empty (ref one)) false
    match PriorityQueue.peek (ref one) with
    | Maybe.Some (element, priority) ->
        eq (deref element) 42
        eq (deref priority) 7
    | Maybe.None -> assert false
    match PriorityQueue.dequeue one with
    | (rest, Maybe.Some (element, priority)) ->
        eq element 42
        eq priority 7
        eq (PriorityQueue.is_empty (ref rest)) true
    | _ -> assert false

test "four-ary boundaries duplicates ascending descending and Floyd of_array" =
    let sizes = [0, 1, 2, 3, 4, 5, 6, 17, 21, 22, 85, 86, 150]
    for n in sizes do
        // Descending priorities stress sift_up and sift_down across every 4-ary level.
        let pairs = new [(i64 * i64)](n, \i -> (i, n - i))
        let descending = new [i64](n, \i -> n - i)
        let expected = Array.sort (ref descending)
        let mut q1: PriorityQueue<i64, i64> = PriorityQueue.empty()
        for i in 0 ..< n do
            q1 = PriorityQueue.enqueue i (n - i) q1
        eq (drain_priorities q1) expected

        // Floyd O(n) of_array + dequeue_mut.
        let mut q2 = PriorityQueue.of_array pairs
        eq (PriorityQueue.length (ref q2)) n
        eq (drain_mut_priorities (ref mut q2)) expected

        // Duplicates: priorities with many ties.
        let mut q3: PriorityQueue<i64, i64> = PriorityQueue.empty()
        let dup_expected = new [i64](n, \i -> (i * 7 + 3) % 5)
        for i in 0 ..< n do
            PriorityQueue.enqueue_mut i ((i * 7 + 3) % 5) (ref mut q3)
        eq (drain_mut_priorities (ref mut q3)) (Array.sort (ref dup_expected))

test "of_seq builds valid heap" =
    let input = [(1, 50), (2, 10), (3, 40), (4, 20), (5, 30), (6, 10)]
    let queue = PriorityQueue.of_seq (Array.to_seq (ref input))
    eq (PriorityQueue.length (ref queue)) 6
    eq (drain_priorities queue) [10, 10, 20, 30, 40, 50]

test "dequeue_enqueue and enqueue_dequeue boundary cases" =
    // Empty queue: dequeue_enqueue enqueues and returns None.
    let e0: PriorityQueue<string, i64> = PriorityQueue.empty()
    match PriorityQueue.dequeue_enqueue "only" 10 e0 with
    | (q1, popped) ->
        eq (Maybe.is_none (ref popped)) true
        eq (PriorityQueue.length (ref q1)) 1
        // Single-element dequeue_enqueue replaces the sole node.
        match PriorityQueue.dequeue_enqueue "next" 20 q1 with
        | (q2, Maybe.Some (old_el, old_p)) ->
            eq old_el "only"
            eq old_p 10
            eq (PriorityQueue.length (ref q2)) 1
            // Multi-element: new priority smaller than children stays at root; larger sinks to leaf.
            let q3 = q2 |> PriorityQueue.enqueue "b" 30 |> PriorityQueue.enqueue "c" 40 |> PriorityQueue.enqueue "d" 50 |> PriorityQueue.enqueue "e" 60 |> PriorityQueue.enqueue "f" 70
            let cap_before = PriorityQueue.capacity (ref q3)
            match PriorityQueue.dequeue_enqueue "tiny" 5 q3 with
            | (q4, Maybe.Some (p1, k1)) ->
                eq p1 "next"
                eq k1 20
                eq (PriorityQueue.capacity (ref q4)) cap_before
                match PriorityQueue.dequeue_enqueue "huge" 999 q4 with
                | (q5, Maybe.Some (p2, k2)) ->
                    eq p2 "tiny"
                    eq k2 5
                    eq (PriorityQueue.capacity (ref q5)) cap_before
                    eq (drain_priorities q5) [30, 40, 50, 60, 70, 999]
                | _ -> assert false
            | _ -> assert false
        | _ -> assert false

    // Empty queue: enqueue_dequeue returns incoming immediately without modifying queue.
    let e1: PriorityQueue<string, i64> = PriorityQueue.empty()
    match PriorityQueue.enqueue_dequeue "fast" 1 e1 with
    | (still_empty, (el, pr)) ->
        eq el "fast"
        eq pr 1
        eq (PriorityQueue.is_empty (ref still_empty)) true

    // Non-empty enqueue_dequeue: incoming <= top takes fast path; incoming > top replaces root.
    let q = PriorityQueue.of_array [("a", 10), ("b", 20), ("c", 30), ("d", 40), ("e", 50)]
    match PriorityQueue.enqueue_dequeue "smaller" 5 q with
    | (q1, (el1, p1)) ->
        eq el1 "smaller"
        eq p1 5
        match PriorityQueue.enqueue_dequeue "equal" 10 q1 with
        | (q2, (el2, p2)) ->
            eq el2 "equal"
            eq p2 10
            match PriorityQueue.enqueue_dequeue "larger" 35 q2 with
            | (q3, (el3, p3)) ->
                eq el3 "a"
                eq p3 10
                eq (drain_priorities q3) [20, 30, 35, 40, 50]

test "in-place dequeue_enqueue_mut and Top-K streaming with enqueue_dequeue_mut" =
    let mut empty: PriorityQueue<i64, i64> = PriorityQueue.empty()
    eq (Maybe.is_none (ref (PriorityQueue.dequeue_enqueue_mut 1 10 (ref mut empty)))) true
    eq (PriorityQueue.length (ref empty)) 1
    match PriorityQueue.dequeue_enqueue_mut 2 20 (ref mut empty) with
    | Maybe.Some (el, p) ->
        eq el 1
        eq p 10
    | Maybe.None -> assert false

    // Top-5 largest out of 100 values via min-heap of size 5.
    let mut top5: PriorityQueue<i64, i64> = PriorityQueue.with_capacity 5
    for i in 0 ..< 100 do
        let value = (i * 37 + 13) % 100
        if PriorityQueue.length (ref top5) < 5 then
            PriorityQueue.enqueue_mut value value (ref mut top5)
        else
            let _discarded = PriorityQueue.enqueue_dequeue_mut value value (ref mut top5)
            ()
    eq (PriorityQueue.length (ref top5)) 5
    eq (PriorityQueue.capacity (ref top5)) 5
    eq (drain_mut_priorities (ref mut top5)) [95, 96, 97, 98, 99]

test "NaN and signed-zero f64 priorities maintain total order without looping" =
    let nan = 0.0 / 0.0
    let mut q = PriorityQueue.of_array [
        (1, 3.5),
        (2, nan),
        (3, -0.0),
        (4, 1.0 / 0.0),
        (5, -1.0 / 0.0),
        (6, 0.0),
        (7, nan),
        (8, -2.5),
    ]
    let out = drain_mut_priorities (ref mut q)
    eq out.length 8
    // Two NaNs come first, matching .NET and Vec.sort.
    eq (is_nan out[0]) true
    eq (is_nan out[1]) true
    eq out[2] (-1.0 / 0.0)
    eq out[3] (-2.5)
    eq out[4] 0.0
    eq out[5] 0.0
    eq out[6] 3.5
    eq out[7] (1.0 / 0.0)

    // enqueue_dequeue with NaN against normal priority and normal against NaN.
    let qf = PriorityQueue.of_array [(1, 1.0), (2, 2.0)]
    match PriorityQueue.enqueue_dequeue 3 nan qf with
    | (qf1, (el, pr)) ->
        eq el 3
        eq (is_nan pr) true
        let qf2 = PriorityQueue.enqueue 4 nan qf1
        match PriorityQueue.enqueue_dequeue 5 0.5 qf2 with
        | (qf3, (el2, pr2)) ->
            eq el2 4
            eq (is_nan pr2) true
            eq (drain_priorities qf3) [0.5, 1.0, 2.0]

test "capacity clear ensure_capacity trim_excess and iter" =
    let mut q: PriorityQueue<i64, i64> = PriorityQueue.with_capacity 16
    for i in 0 ..< 10 do PriorityQueue.enqueue_mut i (10 - i) (ref mut q)
    let mut sum = 0
    for (_e, p) in PriorityQueue.iter (ref q) do sum = sum + deref p
    eq sum 55
    // Owned clear keeps capacity for zero-reallocation reuse.
    q = PriorityQueue.clear q
    eq (PriorityQueue.length (ref q)) 0
    eq (PriorityQueue.capacity (ref q) >= 16) true
    for i in 0 ..< 16 do PriorityQueue.enqueue_mut i (16 - i) (ref mut q)
    eq (PriorityQueue.capacity (ref q)) 16
    // ensure_capacity_mut grows when needed and keeps existing elements.
    PriorityQueue.ensure_capacity_mut 40 (ref mut q)
    eq (PriorityQueue.capacity (ref q) >= 40) true
    eq (PriorityQueue.length (ref q)) 16
    // trim_excess shrinks when below 90% occupancy.
    q = PriorityQueue.trim_excess q
    eq (PriorityQueue.capacity (ref q)) 16
    // ensure_capacity owned.
    q = PriorityQueue.ensure_capacity 64 q
    eq (PriorityQueue.capacity (ref q) >= 64) true
    eq (drain_priorities q) [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]

record Tracked { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop value =
        let _prev = Atomic.fetch_add (Arc.get (ref value.drops)) 1
        ()
}

private def tracked :: own i64 -> ref Arc<Atomic<i64>> -> Tracked
fn tracked id counter = Tracked { id: id, drops: Arc.share counter }

private def drop_scenario_operations :: ref Arc<Atomic<i64>> -> unit
fn drop_scenario_operations counter =
    let mut q: PriorityQueue<Tracked, string> = PriorityQueue.empty()
    PriorityQueue.enqueue_mut (tracked 1 counter) "delta" (ref mut q)
    PriorityQueue.enqueue_mut (tracked 2 counter) "alpha" (ref mut q)
    PriorityQueue.enqueue_mut (tracked 3 counter) "gamma" (ref mut q)
    PriorityQueue.enqueue_mut (tracked 4 counter) "beta" (ref mut q)
    PriorityQueue.enqueue_mut (tracked 5 counter) "epsilon" (ref mut q)
    eq (Atomic.load (Arc.get counter)) 0

    q = match PriorityQueue.dequeue q with
    | (q1, Maybe.Some (t, p)) ->
        eq t.id 2
        eq p "alpha"
        q1
    | _ -> unreachable ()
    eq (Atomic.load (Arc.get counter)) 1

    q = match PriorityQueue.dequeue_enqueue (tracked 6 counter) "zeta" q with
    | (q2, Maybe.Some (t, p)) ->
        eq t.id 4
        eq p "beta"
        q2
    | _ -> unreachable ()
    eq (Atomic.load (Arc.get counter)) 2

    q = match PriorityQueue.enqueue_dequeue (tracked 7 counter) "aaa" q with
    | (q3, (t, p)) ->
        eq t.id 7
        eq p "aaa"
        q3
    eq (Atomic.load (Arc.get counter)) 3

    q = match PriorityQueue.enqueue_dequeue (tracked 8 counter) "zzz" q with
    | (q4, (t, p)) ->
        eq t.id 1
        eq p "delta"
        q4
    eq (Atomic.load (Arc.get counter)) 4

private def drop_scenario_clear_mut :: ref Arc<Atomic<i64>> -> unit
fn drop_scenario_clear_mut counter =
    let mut q: PriorityQueue<Tracked, i64> = PriorityQueue.with_capacity 8
    for i in 0 ..< 6 do
        PriorityQueue.enqueue_mut (tracked i counter) (6 - i) (ref mut q)
    eq (Atomic.load (Arc.get counter)) 0
    PriorityQueue.clear_mut (ref mut q)
    eq (PriorityQueue.length (ref q)) 0
    eq (Atomic.load (Arc.get counter)) 6
    PriorityQueue.enqueue_mut (tracked 99 counter) 1 (ref mut q)
    eq (Atomic.load (Arc.get counter)) 6

private def drop_scenario_of_array_clear :: ref Arc<Atomic<i64>> -> unit
fn drop_scenario_of_array_clear counter =
    let pairs = [
        (tracked 10 counter, 30),
        (tracked 20 counter, 10),
        (tracked 30 counter, 20),
    ]
    let mut q = PriorityQueue.of_array pairs
    eq (Atomic.load (Arc.get counter)) 0
    q = PriorityQueue.clear q
    eq (Atomic.load (Arc.get counter)) 3
    eq (PriorityQueue.capacity (ref q) >= 3) true

test "non-Copy and Drop elements are dropped exactly once without leaks or double drops" =
    let counter1 = Arc.new (Atomic.create 0)
    drop_scenario_operations (ref counter1)
    eq (Atomic.load (Arc.get (ref counter1))) 8

    let counter2 = Arc.new (Atomic.create 0)
    drop_scenario_clear_mut (ref counter2)
    eq (Atomic.load (Arc.get (ref counter2))) 7

    let counter3 = Arc.new (Atomic.create 0)
    drop_scenario_of_array_clear (ref counter3)
    eq (Atomic.load (Arc.get (ref counter3))) 3

test "property test matches Array.sort on random inputs" =
    Gen.for_all (Gen.array (Gen.range (-1000) 1000)) (\values ->
        let expected = Array.sort (ref values)
        let mut q1: PriorityQueue<i64, i64> = PriorityQueue.empty()
        for i in 0 ..< values.length do
            PriorityQueue.enqueue_mut i values[i] (ref mut q1)
        let out1 = drain_mut_priorities (ref mut q1)
        let pairs = new [(i64 * i64)](values.length, \i -> (i, values[i]))
        let q2 = PriorityQueue.of_array pairs
        let out2 = drain_priorities q2
        out1 == expected && out2 == expected)
"#;

const TRAPS: &str = r#"
test "with_capacity rejects negative" =
    let _q: PriorityQueue<i64, i64> = PriorityQueue.with_capacity (-1)
    ()

test "ensure_capacity rejects negative" =
    let q: PriorityQueue<i64, i64> = PriorityQueue.empty()
    let _q2 = PriorityQueue.ensure_capacity (-1) q
    ()

test "ensure_capacity_mut rejects negative" =
    let mut q: PriorityQueue<i64, i64> = PriorityQueue.empty()
    PriorityQueue.ensure_capacity_mut (-1) (ref mut q)
"#;

const REUSE_ALLOCS: &str = r#"
test "clear and dequeue_mut reuse backing capacity with zero allocations" =
    let mut q: PriorityQueue<i64, i64> = PriorityQueue.with_capacity 32
    let before = Alloc.snapshot ()
    for round in 0 ..< 5 do
        for i in 0 ..< 32 do
            PriorityQueue.enqueue_mut i ((i * 17 + round) % 32) (ref mut q)
        let mut prev = -1
        while !(PriorityQueue.is_empty (ref q)) do
            match PriorityQueue.dequeue_mut (ref mut q) with
            | Maybe.Some (_, p) ->
                assert (p >= prev)
                prev = p
            | Maybe.None -> assert false
    let after = Alloc.since before
    Test.equal (ref after.allocs) (ref 0i64)
"#;

#[test]
fn priority_queue_behavior_runs_on_native_and_wasm_o0_and_o3() {
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let module = analyze(BEHAVIOR)
                .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            let outcome = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(outcome.results.len(), 9);
            let failed: Vec<_> = outcome
                .results
                .iter()
                .filter_map(|result| {
                    result
                        .failure
                        .as_ref()
                        .map(|reason| format!("{}: {reason}\n{}", result.case.name, result.output))
                })
                .collect();
            assert!(
                failed.is_empty(),
                "{target:?} -O{optimization} failed: {failed:?}"
            );
        }
    }
}

#[test]
fn priority_queue_reuse_allocates_zero_times() {
    let module =
        analyze(REUSE_ALLOCS).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for optimization in [0, 3] {
        let outcome = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(outcome.results.len(), 1);
        assert!(
            outcome.results[0].failure.is_none(),
            "native -O{optimization}: {:?}",
            outcome.results[0].failure
        );
    }
}

#[test]
fn priority_queue_negative_capacities_trap() {
    let module = analyze(TRAPS).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let outcome = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(outcome.results.len(), 3);
        for result in &outcome.results {
            assert!(
                result.failure.is_some()
                    && !result
                        .failure
                        .as_deref()
                        .is_some_and(|reason| reason.starts_with("timed out")),
                "{target:?} -O{optimization} {} did not trap: {:?}",
                result.case.name,
                result.failure
            );
        }
    }
}
