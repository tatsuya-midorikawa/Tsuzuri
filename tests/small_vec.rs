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
fn small_bytes_and_small_vec_are_opaque_noncopy_send_sync_and_opt_in() {
    accepts(
        "let b = SmallBytes.of_utf8 u8\"+OK\"\n\
         let shared = Arc.new b\n\
         tzroutine { let _n = SmallBytes.length (Arc.get (ref shared)) }\n\
         let v: SmallVec<i64, 4> = SmallVec.of_array [1, 2, 3]\n\
         let shared_v = Arc.new v\n\
         tzroutine { let _m = SmallVec.length (Arc.get (ref shared_v)) }\n\
         0",
    );
    for source in [
        "let b = SmallBytes.empty()\nb.len",
        "let b = SmallBytes.empty()\nb.spilled",
        "let b = SmallBytes.empty()\nlet other = { b with len = 1 }\nSmallBytes.length (ref other)",
        "let b = SmallBytes.empty()\nmatch b with | SmallBytes { heap = h, len = l, inline = i, spilled = s } -> l",
        "let v: SmallVec<i64, 4> = SmallVec.empty()\nv.len",
        "let v: SmallVec<i64, 4> = SmallVec.empty()\nv.spilled",
        "let v: SmallVec<i64, 4> = SmallVec.empty()\nlet other = { v with len = 1 }\nSmallVec.length (ref other)",
    ] {
        rejects(source, "E1022");
    }
    for source in [
        "let b = SmallBytes.of_utf8 u8\"hi\"\nlet c = b\nSmallBytes.length (ref b) + SmallBytes.length (ref c)",
        "let v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]\nlet w = v\nSmallVec.length (ref v) + SmallVec.length (ref w)",
    ] {
        rejects(source, "E1012");
    }
    for source in [
        "export def bad :: SmallBytes\nfn bad = SmallBytes.empty()",
        "export def bad :: SmallVec<i64, 4>\nfn bad = SmallVec.empty()",
    ] {
        rejects(source, "E1008");
    }
    for name in ["SmallBytes", "SmallVec"] {
        let error = analyze_modules(&[(name, "")]).unwrap_err();
        assert_eq!(error.code, "E1011", "{name}: {}", error.message);
        assert!(error.message.contains("reserved"), "{}", error.message);
    }
    // Unused opt-in modules emit no IR.
    let baseline = analyze("let mut xs = Vec.of_array [1, 2, 3]\nVec.length (ref xs)").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&baseline, llvm::Entry::Library, wasm).unwrap();
        assert!(
            !ir.contains("SmallBytes") && !ir.contains("SmallVec"),
            "{ir}"
        );
    }
}

#[test]
fn small_bytes_and_small_vec_enforce_borrow_safety() {
    for (source, code) in [
        // Mutating or moving while `as_slice` borrow is alive -> E1014.
        (
            "let mut b = SmallBytes.of_utf8 u8\"OK\"\n\
             let s = SmallBytes.as_slice (ref b)\n\
             SmallBytes.push_mut 33ubyte (ref mut b)\n\
             s.length",
            "E1014",
        ),
        (
            "let b = SmallBytes.of_utf8 u8\"OK\"\n\
             let s = SmallBytes.as_slice (ref b)\n\
             let moved = b\n\
             s.length + SmallBytes.length (ref moved)",
            "E1014",
        ),
        (
            "let mut v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]\n\
             let s = SmallVec.as_slice (ref v)\n\
             SmallVec.push_mut 3 (ref mut v)\n\
             s.length",
            "E1014",
        ),
        (
            "let mut v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]\n\
             let elem = SmallVec.at 0 (ref v)\n\
             SmallVec.set_mut 0 9 (ref mut v)\n\
             deref elem",
            "E1014",
        ),
        // Borrow escaping the owner block -> E1013.
        (
            "let s = { let b = SmallBytes.of_utf8 u8\"OK\"; SmallBytes.as_slice (ref b) }\n\
             s.length",
            "E1013",
        ),
        (
            "let s = { let v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]; SmallVec.as_slice (ref v) }\n\
             s.length",
            "E1013",
        ),
    ] {
        rejects(source, code);
    }
}

const BEHAVIOR: &str = r#"
private def eq :: Eq<'a> => own 'a -> own 'a -> unit
fn eq actual expected = Test.equal (ref actual) (ref expected)

record Pair { a: i64, b: i64 } deriving (Eq, Ord, Hash)

record DropWrap { id: i64, payload: SmallBytes, vec: SmallVec<i64, 4>, drops: Arc<Atomic<i64>> }
instance Drop<DropWrap> {
    fn drop value =
        let _prev = Atomic.fetch_add (Arc.get (ref value.drops)) 1
        ()
}

private def make_bytes :: own i64 -> [ubyte]
fn make_bytes n = new [ubyte](n, \i -> ((i * 13 + 7) % 256) as ubyte)

private def make_wrap :: own i64 -> own i64 -> ref Arc<Atomic<i64>> -> DropWrap
fn make_wrap id byte_len counter =
    let raw = make_bytes byte_len
    let mut v: SmallVec<i64, 4> = SmallVec.empty()
    for i in 0 ..< byte_len do SmallVec.push_mut i (ref mut v)
    DropWrap { id: id, payload: SmallBytes.of_slice (ref raw), vec: v, drops: Arc.share counter }

test "SmallBytes inline and heap boundary transitions" =
    eq (SmallBytes.inline_capacity()) 30
    let e = SmallBytes.empty()
    eq (SmallBytes.length (ref e)) 0
    eq (SmallBytes.capacity (ref e)) 30
    eq (SmallBytes.is_empty (ref e)) true
    eq (SmallBytes.is_inline (ref e)) true
    eq (SmallBytes.as_slice (ref e)).length 0
    let d: SmallBytes = Default.default()
    eq (e == d) true

    for n in [0, 1, 3, 15, 29, 30, 31, 32, 60, 100] do
        let raw = make_bytes n
        let sb = SmallBytes.of_slice (ref raw)
        eq (SmallBytes.length (ref sb)) n
        eq (SmallBytes.is_inline (ref sb)) (n <= 30)
        eq (SmallBytes.capacity (ref sb) >= n) true
        let s = SmallBytes.as_slice (ref sb)
        eq s.length n
        for i in 0 ..< n do
            eq s[i] raw[i]
            eq (SmallBytes.at i (ref sb)) raw[i]
            eq (Maybe.get (SmallBytes.get i (ref sb))) raw[i]
        eq (Maybe.is_none (ref (SmallBytes.get (-1) (ref sb)))) true
        eq (Maybe.is_none (ref (SmallBytes.get n (ref sb)))) true

        let owned_sb = SmallBytes.of_bytes (Array.copy (ref raw))
        eq (SmallBytes.is_inline (ref owned_sb)) (n <= 30)
        eq (sb == owned_sb) true
        eq (Hash.hash (ref sb)) (Hash.hash (ref owned_sb))
        eq (Hash.hash (ref sb)) (Hash.hash (ref raw))
        eq (SmallBytes.to_bytes owned_sb) raw

test "SmallBytes push extend_slice pop set clear across inline-heap boundary" =
    let mut b = SmallBytes.empty()
    for i in 0 ..< 30 do
        SmallBytes.push_mut (i as ubyte) (ref mut b)
    eq (SmallBytes.length (ref b)) 30
    eq (SmallBytes.is_inline (ref b)) true
    // 31st byte triggers spill seamlessly.
    SmallBytes.push_mut 30ubyte (ref mut b)
    eq (SmallBytes.length (ref b)) 31
    eq (SmallBytes.is_inline (ref b)) false
    eq (SmallBytes.at 0 (ref b)) 0ubyte
    eq (SmallBytes.at 30 (ref b)) 30ubyte

    // Pop back below 30 and verify reuse + extend_slice on spilled buffer.
    for _k in 0 ..< 11 do
        let _p = SmallBytes.pop_mut (ref mut b)
        ()
    eq (SmallBytes.length (ref b)) 20
    eq (SmallBytes.is_inline (ref b)) false
    let extra = [100ubyte, 101ubyte, 102ubyte, 103ubyte, 104ubyte]
    SmallBytes.extend_slice (ref extra) (ref mut b)
    eq (SmallBytes.length (ref b)) 25
    eq (SmallBytes.at 20 (ref b)) 100ubyte
    eq (SmallBytes.at 24 (ref b)) 104ubyte

    SmallBytes.set_mut 2 250ubyte (ref mut b)
    eq (SmallBytes.at 2 (ref b)) 250ubyte

    // Owned pipeline forms.
    let p = SmallBytes.empty() |> SmallBytes.push 10ubyte |> SmallBytes.push 20ubyte |> SmallBytes.set 0 11ubyte
    match SmallBytes.pop p with
    | (rest, Maybe.Some last) ->
        eq last 20ubyte
        eq (SmallBytes.to_bytes rest) [11ubyte]
    | _ -> assert false

    // extend_slice staying inline, then spilling on a second call.
    let mut c = SmallBytes.of_utf8 u8"hello"
    let world = [32ubyte, 119ubyte, 111ubyte, 114ubyte, 108ubyte, 100ubyte]
    SmallBytes.extend_slice (ref world) (ref mut c)
    eq (SmallBytes.is_inline (ref c)) true
    eq (Maybe.get (SmallBytes.to_utf8 (ref c))) u8"hello world"
    let pad = new [ubyte](25, \_ -> 65ubyte)
    SmallBytes.extend_slice (ref pad) (ref mut c)
    eq (SmallBytes.is_inline (ref c)) false
    eq (SmallBytes.length (ref c)) 36

    // Binary safety: interior NUL and invalid UTF-8 bytes.
    let invalid = SmallBytes.of_bytes [0ubyte, 255ubyte, 128ubyte]
    eq (Maybe.is_none (ref (SmallBytes.to_utf8 (ref invalid)))) true
    eq (SmallBytes.at 1 (ref invalid)) 255ubyte

    SmallBytes.clear_mut (ref mut c)
    eq (SmallBytes.length (ref c)) 0
    eq (SmallBytes.is_empty (ref c)) true

test "SmallBytes Eq Ord Hash Display and HashMap key match identically across inline and spilled" =
    let inline_val = SmallBytes.of_utf8 u8"user:1001"
    eq (SmallBytes.is_inline (ref inline_val)) true
    // Force a spilled SmallBytes holding the exact same bytes.
    let mut spilled_val = SmallBytes.of_utf8 u8"user:1001"
    let filler = new [ubyte](30, \_ -> 88ubyte)
    SmallBytes.extend_slice (ref filler) (ref mut spilled_val)
    eq (SmallBytes.is_inline (ref spilled_val)) false
    for _k in 0 ..< 30 do
        let _p = SmallBytes.pop_mut (ref mut spilled_val)
        ()
    eq (SmallBytes.is_inline (ref spilled_val)) false
    eq (SmallBytes.length (ref spilled_val)) 9

    eq (inline_val == spilled_val) true
    eq (inline_val != spilled_val) false
    eq (inline_val < spilled_val) false
    eq (spilled_val < inline_val) false
    eq (inline_val <= spilled_val) true
    eq (inline_val >= spilled_val) true
    eq (Hash.hash (ref inline_val)) (Hash.hash (ref spilled_val))
    eq (Display.display (ref inline_val)) (Display.display (ref spilled_val))

    // Ord ordering check.
    let smaller = SmallBytes.of_utf8 u8"user:1000"
    let shorter = SmallBytes.of_utf8 u8"user:100"
    eq (smaller < inline_val) true
    eq (shorter < inline_val) true
    eq (inline_val > smaller) true

    // HashMap interop: insert with spilled key, lookup with inline key.
    let map = HashMap.empty() |> HashMap.insert (SmallBytes.clone (ref spilled_val)) 42
    eq (Maybe.get (HashMap.get_ref (ref inline_val) (ref map))) 42

test "SmallVec generic const N inline spill and boundary cases" =
    // N = 0 immediately spills on first push.
    let mut z: SmallVec<i64, 0> = SmallVec.empty()
    eq (SmallVec.inline_capacity (ref z)) 0
    eq (SmallVec.is_inline (ref z)) true
    eq (SmallVec.as_slice (ref z)).length 0
    SmallVec.push_mut 7 (ref mut z)
    eq (SmallVec.is_inline (ref z)) false
    eq (SmallVec.length (ref z)) 1
    eq (deref (SmallVec.at 0 (ref z))) 7

    // N = 4: inline up to 4, spill on 5.
    let mut v: SmallVec<i64, 4> = SmallVec.empty()
    for i in 1 ..= 4 do SmallVec.push_mut (i * 10) (ref mut v)
    eq (SmallVec.is_inline (ref v)) true
    eq (SmallVec.capacity (ref v)) 4
    eq (Array.sum (SmallVec.as_slice (ref v))) 100
    SmallVec.push_mut 50 (ref mut v)
    eq (SmallVec.is_inline (ref v)) false
    eq (SmallVec.length (ref v)) 5
    eq (Array.sum (SmallVec.as_slice (ref v))) 150

    // Pop back to 3 and compare with inline SmallVec<i64, 4> of [10, 20, 30].
    eq (Maybe.get (SmallVec.pop_mut (ref mut v))) 50
    eq (Maybe.get (SmallVec.pop_mut (ref mut v))) 40
    eq (SmallVec.is_inline (ref v)) false
    let inline_v: SmallVec<i64, 4> = SmallVec.of_array [10, 20, 30]
    eq (SmallVec.is_inline (ref inline_v)) true
    eq (v == inline_v) true
    eq (Hash.hash (ref v)) (Hash.hash (ref inline_v))
    eq (Display.display (ref v)) (Display.display (ref inline_v))

    // iter, set_mut, extend_slice, clear_mut, Default.
    let mut iter_sum = 0
    for x in SmallVec.iter (ref v) do iter_sum = iter_sum + deref x
    eq iter_sum 60
    SmallVec.set_mut 1 25 (ref mut v)
    eq (deref (SmallVec.at 1 (ref v))) 25
    let more = [35, 45, 55, 65]
    SmallVec.extend_slice (ref more) (ref mut v)
    eq (SmallVec.length (ref v)) 7
    eq (SmallVec.to_array (SmallVec.clone (ref v))) [10, 25, 30, 35, 45, 55, 65]
    SmallVec.clear_mut (ref mut v)
    eq (SmallVec.is_empty (ref v)) true

    // with_fill for a Copy record without Default.
    let mut pairs: SmallVec<Pair, 2> = SmallVec.with_fill (Pair { a: 0, b: 0 })
    SmallVec.push_mut (Pair { a: 1, b: 2 }) (ref mut pairs)
    SmallVec.push_mut (Pair { a: 3, b: 4 }) (ref mut pairs)
    eq (SmallVec.is_inline (ref pairs)) true
    SmallVec.push_mut (Pair { a: 5, b: 6 }) (ref mut pairs)
    eq (SmallVec.is_inline (ref pairs)) false
    eq (SmallVec.length (ref pairs)) 3
    eq (deref (SmallVec.at 2 (ref pairs))) (Pair { a: 5, b: 6 })

private def run_drop_wraps :: ref Arc<Atomic<i64>> -> unit
fn run_drop_wraps counter =
    let mut items: Vec<DropWrap> = Vec.empty()
    // Mix inline (len 3, 30) and spilled (len 31, 64) payloads inside owned Drop containers.
    Vec.push_mut (make_wrap 1 3 counter) (ref mut items)
    Vec.push_mut (make_wrap 2 30 counter) (ref mut items)
    Vec.push_mut (make_wrap 3 31 counter) (ref mut items)
    Vec.push_mut (make_wrap 4 64 counter) (ref mut items)
    eq (Atomic.load (Arc.get counter)) 0
    eq (SmallBytes.is_inline (ref items[0].payload)) true
    eq (SmallBytes.is_inline (ref items[1].payload)) true
    eq (SmallBytes.is_inline (ref items[2].payload)) false
    eq (SmallBytes.is_inline (ref items[3].payload)) false

test "Drop wrappers holding inline and spilled SmallBytes and SmallVec drop cleanly" =
    let counter = Arc.new (Atomic.create 0)
    run_drop_wraps (ref counter)
    eq (Atomic.load (Arc.get (ref counter))) 4
"#;

const ZERO_ALLOC: &str = r#"
test "SmallBytes 0..=30 bytes and SmallVec inline operations perform zero heap allocations" =
    let sample30 = new [ubyte](30, \i -> (65 + i % 26) as ubyte)
    let sample4 = new [i64](4, \i -> i + 1)
    let before = Alloc.snapshot ()

    // Every length 0..=30 via of_slice, as_slice, Eq, Ord, Hash, clone, push_mut, pop_mut, clear_mut.
    for n in 0 ..= 30 do
        let slice = ref sample30[0 ..< n]
        let a = SmallBytes.of_slice slice
        let mut b = SmallBytes.clone (ref a)
        assert (SmallBytes.is_inline (ref a))
        assert (SmallBytes.length (ref a) == n)
        assert (a == b)
        assert (!(a < b))
        let h1 = Hash.hash (ref a)
        let h2 = Hash.hash slice
        assert (h1 == h2)
        if n > 0 then
            let last = Maybe.get (SmallBytes.pop_mut (ref mut b))
            SmallBytes.push_mut last (ref mut b)
            assert (a == b)
        SmallBytes.clear_mut (ref mut b)
        SmallBytes.extend_slice slice (ref mut b)
        assert (a == b)

    // SmallVec<i64, 4> inline lifecycle: 0..=4 elements.
    for n in 0 ..= 4 do
        let slice = ref sample4[0 ..< n]
        let a: SmallVec<i64, 4> = SmallVec.of_slice slice
        let mut b = SmallVec.clone (ref a)
        assert (SmallVec.is_inline (ref a))
        assert (a == b)
        assert (Hash.hash (ref a) == Hash.hash slice)
        if n > 0 then
            let last = Maybe.get (SmallVec.pop_mut (ref mut b))
            SmallVec.push_mut last (ref mut b)
            assert (a == b)
        SmallVec.clear_mut (ref mut b)
        SmallVec.extend_slice slice (ref mut b)
        assert (a == b)

    let after = Alloc.since before
    Test.equal (ref after.allocs) (ref 0i64)
"#;

const TRAPS: &str = r#"
test "SmallBytes.at traps out of bounds" =
    let b = SmallBytes.of_utf8 u8"OK"
    let _x = SmallBytes.at 2 (ref b)
    ()

test "SmallBytes.set_mut traps negative" =
    let mut b = SmallBytes.of_utf8 u8"OK"
    SmallBytes.set_mut (-1) 0ubyte (ref mut b)

test "SmallVec.at traps out of bounds" =
    let v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]
    let _x = deref (SmallVec.at 2 (ref v))
    ()

test "SmallVec.set_mut traps out of bounds" =
    let mut v: SmallVec<i64, 4> = SmallVec.of_array [1, 2]
    SmallVec.set_mut 2 9 (ref mut v)
"#;

#[test]
fn small_bytes_and_small_vec_run_on_native_and_wasm_o0_and_o3() {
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
            assert_eq!(outcome.results.len(), 5);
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
fn small_bytes_and_small_vec_inline_allocate_zero_times() {
    let module =
        analyze(ZERO_ALLOC).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            "native -O{optimization}: {:?}\n{}",
            outcome.results[0].failure,
            outcome.results[0].output
        );
    }
}

#[test]
fn small_bytes_and_small_vec_oob_trap() {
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
        assert_eq!(outcome.results.len(), 4);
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

#[test]
fn c20_soa_validation_opacity_and_borrow_safety() {
    for (source, code) in [
        // Misplaced / duplicate / conflicting `@soa` attributes.
        ("@soa\ndef f :: i64 = 1\n0", "E0002"),
        ("@soa\nunion U = A | B\n0", "E0002"),
        ("@soa\ntype T = i64\n0", "E0002"),
        ("@soa\n@soa\nrecord R { x: i64 }\n0", "E0002"),
        ("@soa(4)\nrecord R { x: i64 }\n0", "E0002"),
        ("@soa\n@packed(i32u)\nrecord R { x: i32u }\n0", "E0002"),
        ("@packed(i32u)\n@soa\nrecord R { x: i32u }\n0", "E0002"),
        ("@soa\n@c_layout\nrecord R { x: i32 }\n0", "E0002"),
        ("@c_layout\n@soa\nrecord R { x: i32 }\n0", "E0002"),
        // Empty 0-field record or region-parameterized / reference-holding record.
        ("@soa\nrecord Empty {}\n0", "E0002"),
        ("@soa\nrecord Borrowed {r} { ptr: ref {r} i64 }\n0", "E0002"),
        ("@soa\nrecord BorrowedImplicit { ptr: ref i64 }\n0", "E0002"),
        // Disallow `Drop` directly on `@soa` record or companion `<Name>Soa`.
        (
            "@soa\nrecord Node { x: i64 }\ninstance Drop<Node> { fn drop _n = () }\n0",
            "E1016",
        ),
        (
            "@soa\nrecord Node { x: i64 }\ninstance Drop<NodeSoa> { fn drop _s = () }\n0",
            "E1016",
        ),
        // Duplicate companion name collision.
        (
            "record NodeSoa { x: i64 }\n@soa\nrecord Node { x: i64 }\n0",
            "E1001",
        ),
        (
            "@soa\nrecord Node { x: i64 }\nrecord NodeSoa { x: i64 }\n0",
            "E1001",
        ),
        // Internal `Vec.__*` primitives cannot be called directly by user code.
        (
            "let mut v = Vec.of_array [1i64]\nVec.__grow_one_mut (ref mut v)",
            "E1022",
        ),
        (
            "let mut v = Vec.with_capacity 4\nVec.__push_unchecked 0 7i64 (ref mut v)\n0",
            "E1022",
        ),
        (
            "let v = Vec.of_array [1i64]\nVec.__at_unchecked 0 (ref v)",
            "E1022",
        ),
        (
            "let mut v = Vec.of_array [1i64]\nVec.__set_unchecked 0 2i64 (ref mut v)\n0",
            "E1022",
        ),
        (
            "let mut v = Vec.of_array [1i64]\nVec.__pop_unchecked 0 (ref mut v)",
            "E1022",
        ),
        (
            "let v = Vec.of_array [1i64]\nlet s = Vec.__slice_with_len 1 (ref v)\ns.length",
            "E1022",
        ),
        (
            "let mut v = Vec.of_array [1i64]\nlet s = Vec.__mut_slice_with_len 1 (ref mut v)\ns.length",
            "E1022",
        ),
        // `<Name>Soa` internal representation is opaque even in the declaring module.
        (
            "@soa\nrecord Node { x: i64 }\nlet s = NodeSoa.empty ()\ns.len",
            "E1022",
        ),
        (
            "@soa\nrecord Node { x: i64 }\nlet s = NodeSoa.empty ()\ns.col_0.length",
            "E1022",
        ),
        (
            "@soa\nrecord Node { x: i64 }\nlet s = NodeSoa { len: 0, cap: 0, col_0: Vec.empty () }\n0",
            "E1022",
        ),
        (
            "@soa\nrecord Node { x: i64 }\nlet s = NodeSoa.empty ()\nlet s2 = { s with len = 1 }\nNodeSoa.length (ref s2)",
            "E1022",
        ),
        (
            "@soa\nrecord Node { x: i64 }\nlet s = NodeSoa.empty ()\nmatch s with | NodeSoa { len = l, cap = _, col_0 = _ } -> l",
            "E1022",
        ),
        // Non-Copy `<Name>Soa` cannot be implicitly copied, and `<Name>Soa.get` requires `Copy`.
        (
            "@soa\nrecord Node { x: i64 }\nlet a = NodeSoa.empty ()\nlet b = a\nNodeSoa.length (ref a) + NodeSoa.length (ref b)",
            "E1012",
        ),
        (
            "@soa\nrecord Entry { id: i64, name: string }\nlet mut s = EntrySoa.empty ()\nlet _ = EntrySoa.push_mut (Entry { id: 1, name: \"a\" }) (ref mut s)\nlet e = EntrySoa.get 0 (ref s)\ne.id",
            "E1005",
        ),
        (
            "@soa\nrecord Pair<'a> { left: 'a, right: i64 }\nlet mut s: PairSoa<string> = PairSoa.empty ()\nlet _ = PairSoa.push_mut (Pair { left: \"hi\", right: 1 }) (ref mut s)\nlet p = PairSoa.get 0 (ref s)\np.right",
            "E1005",
        ),
        // Borrow checker safety: mutating / moving `soa` while column slice borrow is live -> E1014.
        (
            "@soa\nrecord Node { xs: i64, ys: i64 }\nlet mut soa = NodeSoa.empty ()\nlet _ = NodeSoa.push_mut (Node { xs: 1, ys: 2 }) (ref mut soa)\nlet xs = NodeSoa.xs (ref soa)\nlet _ = NodeSoa.push_mut (Node { xs: 3, ys: 4 }) (ref mut soa)\nxs[0]",
            "E1014",
        ),
        (
            "@soa\nrecord Node { xs: i64, ys: i64 }\nlet mut soa = NodeSoa.empty ()\nlet _ = NodeSoa.push_mut (Node { xs: 1, ys: 2 }) (ref mut soa)\nlet xs = NodeSoa.xs (ref soa)\nNodeSoa.set_mut 0 (Node { xs: 9, ys: 8 }) (ref mut soa)\nxs[0]",
            "E1014",
        ),
        (
            "@soa\nrecord Node { xs: i64, ys: i64 }\nlet mut soa = NodeSoa.empty ()\nlet _ = NodeSoa.push_mut (Node { xs: 1, ys: 2 }) (ref mut soa)\nlet m = NodeSoa.xs_mut (ref mut soa)\nlet n = NodeSoa.length (ref soa)\nm[0] + n",
            "E1014",
        ),
        // Escaping column slice -> E1013.
        (
            "@soa\nrecord Node { xs: i64 }\nlet xs = { let mut soa = NodeSoa.empty (); let _ = NodeSoa.push_mut (Node { xs: 7 }) (ref mut soa); NodeSoa.xs (ref soa) }\nxs[0]",
            "E1013",
        ),
    ] {
        rejects(source, code);
    }

    // Cross-module visibility, qualified `M.NodeSoa.*`, `using` imports, effect attributes, and reserved field names.
    let arena_mod = "\
namespace Demo::Graph

@soa
record Edge<'a> {
    from_id: i32,
    to_id: i32,
    label: 'a,
}

@soa
private record Internal { secret: i64 }

def check_internal :: i64
fn check_internal =
    let mut s: InternalSoa = Default.default()
    let _ = InternalSoa.push_mut (Internal { secret: 42 }) (ref mut s)
    (InternalSoa.secret (ref s))[0]
";
    let main_ok = "\
using Demo::Graph

@soa
record Weird { length: i32, push: i64 }

@no_alloc
@no_copy
@no_trap
@terminates
def inspect_fast :: ref EdgeSoa<i64> -> i64
fn inspect_fast soa =
    if EdgeSoa.is_empty soa then EdgeSoa.capacity soa
    else EdgeSoa.length soa + (EdgeSoa.from_id soa).length + (EdgeSoa.label soa).length

let mut edges: GraphMod.EdgeSoa<i64> = GraphMod.check_internal |> \\_ -> GraphMod.EdgeSoa.with_capacity 4
let idx = EdgeSoa.push_mut (GraphMod.Edge { from_id: 1i32, to_id: 2i32, label: 99i64 }) (ref mut edges)
let mut weird = WeirdSoa.empty ()
let _ = WeirdSoa.push_mut (Weird { length: 5i32, push: 8i64 }) (ref mut weird)
Array.write 0 7i32 (WeirdSoa.length_mut (ref mut weird))
Array.write 0 11i64 (WeirdSoa.col_push_mut (ref mut weird))
idx + inspect_fast (ref edges) + ((WeirdSoa.col_length (ref weird))[0] as i64) + (WeirdSoa.push (ref weird))[0]
";
    let checked = analyze_modules(&[("Main", main_ok), ("GraphMod", arena_mod)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&checked, llvm::Entry::Library, wasm).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }

    // Private `@soa` companion is rejected outside its declaring module.
    let leak_err = analyze_modules(&[
        (
            "Main",
            "using Demo::Graph\nlet s = GraphMod.InternalSoa.empty ()\n0",
        ),
        ("GraphMod", arena_mod),
    ])
    .unwrap_err();
    assert_eq!(leak_err.code, "E1002", "{}", leak_err.message);
}

const SOA_BEHAVIOR: &str = r#"
private def eq :: Eq<'a> => own 'a -> own 'a -> unit
fn eq actual expected = Test.equal (ref actual) (ref expected)

record TrackedDrop { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<TrackedDrop> {
    fn drop v =
        let _prev = Atomic.fetch_add (Arc.get (ref v.drops)) 1
        ()
}

@soa
record Mixed {
    flag: bool,
    tag: i8u,
    code: i32,
    id: i64,
    weight: f64,
    lanes: i8ux16,
    label: string,
    guard: TrackedDrop,
}

@soa
record CopyItem {
    tag: i8u,
    a: i32,
    b: i64,
    w: f64,
} deriving (Eq)

@soa
record GenericPair<'a, 'b> {
    left: 'a,
    right: 'b,
} deriving (Eq)

private def make_mixed :: own i64 -> ref Arc<Atomic<i64>> -> Mixed
fn make_mixed i drops =
    let v: i8ux16 = Simd.splat ((i % 251) as i8u)
    Mixed {
        flag: i % 2 == 0,
        tag: (i % 256) as i8u,
        code: (i * 3 - 17) as i32,
        id: i * 1000003 + 7,
        weight: (i as f64) * 0.5 + 0.25,
        lanes: v,
        label: $"node-{i}-{i * 7}",
        guard: TrackedDrop { id: i, drops: Arc.share drops },
    }

private def early_exit_drop :: own i64 -> ref Arc<Atomic<i64>> -> i64
fn early_exit_drop limit drops =
    let mut soa = MixedSoa.with_capacity 16
    for i in 0 ..< limit do
        let _ = MixedSoa.push_mut (make_mixed i drops) (ref mut soa)
        if i == 5 then return MixedSoa.length (ref soa)
    MixedSoa.length (ref soa)

private def is_none_maybe :: ref Maybe<'a> -> bool
fn is_none_maybe m =
    match m with
    | Maybe.None -> true
    | Maybe.Some _ -> false

test "SoA empty and zero capacity allocate 0 bytes" =
    let before = Alloc.snapshot ()
    let a: MixedSoa = MixedSoa.empty ()
    let a2: MixedSoa = MixedSoa.empty()
    let b: MixedSoa = Default.default()
    let mut c: CopyItemSoa = CopyItemSoa.with_capacity 0
    CopyItemSoa.reserve_mut 0 (ref mut c)
    eq (MixedSoa.length (ref a)) 0
    eq (MixedSoa.length (ref a2)) 0
    eq (MixedSoa.capacity (ref a)) 0
    eq (MixedSoa.is_empty (ref a)) true
    eq (MixedSoa.length (ref b)) 0
    eq (CopyItemSoa.length (ref c)) 0
    eq (CopyItemSoa.capacity (ref c)) 0
    eq (CopyItemSoa.tag (ref c)).length 0
    let delta = Alloc.since before
    eq delta.allocs 0
    eq delta.bytes 0

test "SoA mixed alignments owned strings and exact user Drop across 10000 items" =
    let drops = Arc.new (Atomic.create 0i64)
    let mut created = 0i64
    if true then
        let mut soa = MixedSoa.empty ()
        for i in 0 ..< 10000 do
            let idx = MixedSoa.push_mut (make_mixed i (ref drops)) (ref mut soa)
            created = created + 1
            if i < 16 || i % 997 == 0 then eq idx i
        eq (MixedSoa.length (ref soa)) 10000
        assert (MixedSoa.capacity (ref soa) >= 10000)

        // Simultaneous shared borrows of distinct columns, including 16-byte SIMD `i8ux16` and `string`.
        let flags = MixedSoa.flag (ref soa)
        let tags = MixedSoa.tag (ref soa)
        let codes = MixedSoa.code (ref soa)
        let ids = MixedSoa.id (ref soa)
        let weights = MixedSoa.weight (ref soa)
        let lanes_col = MixedSoa.lanes (ref soa)
        let labels = MixedSoa.label (ref soa)
        for probe in [0, 1, 17, 255, 4096, 9999] do
            eq flags[probe] (probe % 2 == 0)
            eq tags[probe] ((probe % 256) as i8u)
            eq codes[probe] ((probe * 3 - 17) as i32)
            eq ids[probe] (probe * 1000003 + 7)
            assert (weights[probe] == (probe as f64) * 0.5 + 0.25)
            eq (Simd.extract lanes_col[probe] 0) ((probe % 251) as i8u)
            eq (Simd.extract lanes_col[probe] 15) ((probe % 251) as i8u)
            Test.equal (ref labels[probe]) (ref $"node-{probe}-{probe * 7}")

        // Overwrite 50 slots via `set_mut`: must drop replaced `TrackedDrop` and `string` immediately!
        let drops_before_set = Atomic.load (Arc.get (ref drops))
        for k in 0 ..< 50 do
            let pos = k * 199
            MixedSoa.set_mut pos (make_mixed (50000 + k) (ref drops)) (ref mut soa)
            created = created + 1
        eq (Atomic.load (Arc.get (ref drops)) - drops_before_set) 50
        Test.equal (ref (MixedSoa.label (ref soa))[199 * 3]) (ref $"node-50003-{50003 * 7}")

        // Pop 200 items: popped item moves out without premature drop, then drops at loop-body end.
        for step in 0 ..< 200 do
            let expected_idx = 9999 - step
            let before_pop = Atomic.load (Arc.get (ref drops))
            match MixedSoa.pop_mut (ref mut soa) with
            | Maybe.None -> assert false
            | Maybe.Some item ->
                // Moved out alive: drop count has NOT incremented yet!
                eq (Atomic.load (Arc.get (ref drops))) before_pop
                if expected_idx % 199 == 0 && expected_idx / 199 < 50 then
                    let k = expected_idx / 199
                    eq item.id ((50000 + k) * 1000003 + 7)
                else
                    eq item.id (expected_idx * 1000003 + 7)
            eq (Atomic.load (Arc.get (ref drops))) (before_pop + 1)
        eq (MixedSoa.length (ref soa)) 9800

        // `clear_mut` drops all 9800 remaining initialized slots without touching [9800 ..< cap], preserving capacity.
        let cap_before_clear = MixedSoa.capacity (ref soa)
        MixedSoa.clear_mut (ref mut soa)
        eq (MixedSoa.length (ref soa)) 0
        eq (MixedSoa.capacity (ref soa)) cap_before_clear
        eq (Atomic.load (Arc.get (ref drops))) created
        assert (is_none_maybe (ref (MixedSoa.pop_mut (ref mut soa))))

        // Refill 7 items and let scope exit drop `soa` with spare capacity!
        for i in 0 ..< 7 do
            let _ = MixedSoa.push_mut (make_mixed (90000 + i) (ref drops)) (ref mut soa)
            created = created + 1
        eq (Atomic.load (Arc.get (ref drops))) (created - 7)
    eq (Atomic.load (Arc.get (ref drops))) created

    // Early `return` inside helper drops all initialized columns cleanly without touching spare capacity.
    let got = early_exit_drop 12 (ref drops)
    created = created + 6
    eq got 6
    eq (Atomic.load (Arc.get (ref drops))) created

test "SoA Copy get reserve_mut generics and direct Simd.load / Simd.store on column slices" =
    let mut items = CopyItemSoa.empty ()
    CopyItemSoa.reserve_mut 32 (ref mut items)
    assert (CopyItemSoa.capacity (ref items) >= 32)
    for i in 0 ..< 32 do
        let _ = CopyItemSoa.push_mut (CopyItem {
            tag: (i + 1) as i8u,
            a: (i * 10) as i32,
            b: i * 100,
            w: (i as f64) * 1.5,
        }) (ref mut items)
    eq (CopyItemSoa.get 0 (ref items)) (CopyItem { tag: 1i8u, a: 0i32, b: 0i64, w: 0.0 })
    eq (CopyItemSoa.get 31 (ref items)) (CopyItem { tag: 32i8u, a: 310i32, b: 3100i64, w: 46.5 })

    // Direct `Simd.load` and `Simd.store` on column slices!
    let v_tags0: i8ux16 = Simd.load (CopyItemSoa.tag (ref items)) 0
    let v_tags1: i8ux16 = Simd.load (CopyItemSoa.tag (ref items)) 16
    let sum_vec = v_tags0 + v_tags1
    Simd.store (CopyItemSoa.tag_mut (ref mut items)) 0 sum_vec
    let v_a: i32x4 = Simd.load (CopyItemSoa.a (ref items)) 4
    let doubled_a = v_a + v_a
    Simd.store (CopyItemSoa.a_mut (ref mut items)) 4 doubled_a

    eq (CopyItemSoa.get 0 (ref items)).tag 18i8u
    eq (CopyItemSoa.get 15 (ref items)).tag 48i8u
    eq (CopyItemSoa.get 4 (ref items)).a 80i32
    eq (CopyItemSoa.get 7 (ref items)).a 140i32

    // Generic `GenericPairSoa<'a, 'b>` instantiated with both `Copy` and non-`Copy` types.
    let mut p_copy: GenericPairSoa<i32, i64> = GenericPairSoa.empty ()
    let _ = GenericPairSoa.push_mut (GenericPair { left: 7i32, right: 9i64 }) (ref mut p_copy)
    eq (GenericPairSoa.get 0 (ref p_copy)) (GenericPair { left: 7i32, right: 9i64 })

    let mut p_owned: GenericPairSoa<string, [i64]> = GenericPairSoa.empty ()
    let _ = GenericPairSoa.push_mut (GenericPair { left: "alpha", right: [1, 2, 3] }) (ref mut p_owned)
    let _ = GenericPairSoa.push_mut (GenericPair { left: "beta", right: [4, 5] }) (ref mut p_owned)
    Test.equal (ref (GenericPairSoa.left (ref p_owned))[1]) (ref "beta")
    eq (GenericPairSoa.right (ref p_owned))[0].length 3
"#;

const SOA_TRAPS: &str = r#"
@soa
record Item { a: i32, b: i64 }

test "SoA.with_capacity traps on negative" =
    let _s = ItemSoa.with_capacity (-1)
    ()

test "SoA.reserve_mut traps on negative" =
    let mut s = ItemSoa.empty ()
    ItemSoa.reserve_mut (-1) (ref mut s)

test "SoA.get traps out of bounds" =
    let mut s = ItemSoa.empty ()
    let _ = ItemSoa.push_mut (Item { a: 1i32, b: 2i64 }) (ref mut s)
    let _x = ItemSoa.get 1 (ref s)
    ()

test "SoA.set_mut traps on negative" =
    let mut s = ItemSoa.empty ()
    let _ = ItemSoa.push_mut (Item { a: 1i32, b: 2i64 }) (ref mut s)
    ItemSoa.set_mut (-1) (Item { a: 3i32, b: 4i64 }) (ref mut s)
"#;

#[test]
fn c20_soa_runs_on_native_and_wasm_o0_and_o3() {
    let module =
        analyze(SOA_BEHAVIOR).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let configs = [
        (Target::Native, 0, tsuzuri::driver::Backend::Llvm),
        (Target::Native, 3, tsuzuri::driver::Backend::Llvm),
        #[cfg(all(
            feature = "fast-backend",
            not(all(target_os = "windows", target_arch = "aarch64"))
        ))]
        (Target::Native, 0, tsuzuri::driver::Backend::Fast),
        (Target::Wasm32, 0, tsuzuri::driver::Backend::Llvm),
        (Target::Wasm32, 3, tsuzuri::driver::Backend::Llvm),
    ];
    for (target, optimization, backend) in configs {
        let outcome = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(outcome.results.len(), 3);
        for result in &outcome.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {backend:?} {} failed: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }

    let trap_mod =
        analyze(SOA_TRAPS).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let outcome = run_tests(
            &trap_mod,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(outcome.results.len(), 4);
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

#[test]
fn c20_eleven_field_node_has_single_push_branch_and_zero_guarded_traps_at_o3() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let clang = std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".to_owned());
    if Command::new(&clang).arg("--version").output().is_err() {
        return;
    }

    let source = r#"
@soa
record Node11 {
    tag: i8u,
    flags: i8u,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    min_len: i32,
    max_len: i32,
    hash: i64u,
    span_lo: i32u,
    span_hi: i32u,
}

@inline(never)
def push_one :: own i32 -> ref mut Node11Soa -> i64
fn push_one k arena =
    Node11Soa.push_mut (Node11 {
        tag: 1i8u,
        flags: 2i8u,
        a: k,
        b: k + 1i32,
        c: k + 2i32,
        d: k + 3i32,
        min_len: 0i32,
        max_len: 16i32,
        hash: (k as i64u) * 31i64u,
        span_lo: 0i32u,
        span_hi: 4i32u,
    }) arena

@inline(never)
def read_guarded :: own i64 -> ref Node11Soa -> i64
fn read_guarded idx arena =
    if idx >= 0 && idx < Node11Soa.length arena then
        ((Node11Soa.tag arena)[idx] as i64) +
        ((Node11Soa.flags arena)[idx] as i64) +
        ((Node11Soa.a arena)[idx] as i64) +
        ((Node11Soa.b arena)[idx] as i64) +
        ((Node11Soa.c arena)[idx] as i64) +
        ((Node11Soa.d arena)[idx] as i64) +
        ((Node11Soa.min_len arena)[idx] as i64) +
        ((Node11Soa.max_len arena)[idx] as i64) +
        ((Node11Soa.hash arena)[idx] as i64) +
        ((Node11Soa.span_lo arena)[idx] as i64) +
        ((Node11Soa.span_hi arena)[idx] as i64)
    else
        -1i64

let mut arena = Node11Soa.with_capacity 8
let i0 = push_one 10i32 (ref mut arena)
read_guarded i0 (ref arena)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let raw_ir = llvm::emit_target(&module, llvm::Entry::Console, false).unwrap();
    let mut child = Command::new(&clang)
        .args([
            "-x",
            "ir",
            "-O3",
            "-S",
            "-emit-llvm",
            "-Wno-override-module",
            "-",
            "-o",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(raw_ir.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let opt_ir = String::from_utf8(out.stdout).unwrap();

    let extract_fn = |ir: &str, needle: &str| -> String {
        let mut body = String::new();
        let mut inside = false;
        for line in ir.lines() {
            if !inside && line.starts_with("define ") && line.contains(needle) {
                inside = true;
            }
            if inside {
                body.push_str(line);
                body.push('\n');
                if line == "}" {
                    break;
                }
            }
        }
        assert!(!body.is_empty(), "missing function '{needle}' in:\n{ir}");
        body
    };

    // 1. `push_one` across all 11 columns has ONLY 1 conditional branch (`br i1`) on the hot path!
    let push_body = extract_fn(&opt_ir, "push_one");
    let cond_branches = push_body
        .lines()
        .filter(|line| line.trim_start().starts_with("br i1 "))
        .count();
    assert_eq!(
        cond_branches, 1,
        "expected exactly 1 capacity compare-and-branch across 11 SoA columns, got {cond_branches}:\n{push_body}"
    );
    assert!(
        push_body.contains("__grow_one"),
        "expected slow path to call outlined cold __grow_one:\n{push_body}"
    );

    // 2. `read_guarded` reading all 11 column slices under one `idx >= 0 && idx < Node11Soa.length` guard
    // eliminates 100% of `@llvm.trap()` bounds checks at `-O3`!
    let read_body = extract_fn(&opt_ir, "read_guarded");
    let traps = read_body
        .lines()
        .filter(|line| line.contains("@llvm.trap"))
        .count();
    assert_eq!(
        traps, 0,
        "expected 0 @llvm.trap calls in guarded 11-column SoA read at -O3, got {traps}:\n{read_body}"
    );
}

#[test]
fn c20_nested_companion_records_and_accessor_collision_diagnostics() {
    // 1. Nested `@soa` companion container field (`Branch { leaves: LeafSoa }`) validates, builds, and drops cleanly.
    let nested = r#"
@soa
record Leaf {
    value: i64,
    label: string,
}

@soa
record Branch {
    id: i32,
    leaves: LeafSoa,
}

@soa
record Meta {
    length: i64,
    push: i64,
    get: i32,
}

test "nested SoA companion containers" =
    let mut l0 = LeafSoa.with_capacity 2
    let _ = LeafSoa.push_mut (Leaf { value: 10, label: "a" }) (ref mut l0)
    let _ = LeafSoa.push_mut (Leaf { value: 20, label: "b" }) (ref mut l0)
    let mut branches = BranchSoa.with_capacity 2
    let _ = BranchSoa.push_mut (Branch { id: 1i32, leaves: l0 }) (ref mut branches)
    let inner = BranchSoa.leaves (ref branches)
    assert (LeafSoa.length (ref inner[0]) == 2)
    assert ((LeafSoa.value (ref inner[0]))[1] == 20)

test "reserved field names expose unambiguous fallback accessors" =
    let mut m = MetaSoa.empty ()
    let _ = MetaSoa.push_mut (Meta { length: 7, push: 9, get: 3i32 }) (ref mut m)
    Array.write 0 11 (MetaSoa.col_length_mut (ref mut m))
    Array.write 0 13 (MetaSoa.col_push_mut (ref mut m))
    assert (MetaSoa.length (ref m) == 1)
    assert ((MetaSoa.col_length (ref m))[0] == 11)
    assert ((MetaSoa.push (ref m))[0] == 13)
    assert ((MetaSoa.col_get (ref m))[0] == 3i32)
"#;
    let nested_mod =
        analyze(nested).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let outcome = run_tests(
            &nested_mod,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(outcome.results.len(), 2);
        for res in &outcome.results {
            assert!(
                res.failure.is_none(),
                "{:?}: {:?}",
                res.case.name,
                res.failure
            );
        }
    }

    // 2. Conflicting generated accessor names (`length` + `col_length`, `x` + `x_mut`, `x` + `col_x`) fail with E1001.
    for (bad_src, expected_acc) in [
        (
            "@soa\nrecord R { length: i64, col_length: bool }\n",
            "col_length",
        ),
        ("@soa\nrecord R { x: i64, x_mut: bool }\n", "x_mut"),
        ("@soa\nrecord R { x: i64, col_x: bool }\n", "col_x"),
    ] {
        let err = analyze(bad_src).expect_err(bad_src);
        assert_eq!(err.code, "E1001", "{bad_src} -> {err:?}");
        assert!(
            err.message.contains(expected_acc),
            "expected '{expected_acc}' in error message: {}",
            err.message
        );
    }

    // 3. Non-regular recursive `@soa` record (`Grow<'a>`) is rejected with E1017 without hanging.
    let err = analyze("@soa\nrecord Grow<'a> { next: Vec<Grow<['a]>> }\n").unwrap_err();
    assert_eq!(err.code, "E1017", "{err:?}");

    // 4. Generic `@soa` record or companion instantiated with a borrowed reference is rejected with E0002.
    for ref_inst in [
        "@soa\nrecord R<'a> { x: 'a }\nlet _s: RSoa<ref i64> = RSoa.empty ()\n",
        "@soa\nrecord R<'a> { x: (i64 * 'a) }\nlet _s: RSoa<ref string> = RSoa.empty ()\n",
    ] {
        let err = analyze(ref_inst).expect_err(ref_inst);
        assert_eq!(err.code, "E0002", "{ref_inst} -> {err:?}");
    }

    // 5. `RSoa.get` on a Copy heap-owning column (`[i64]`) clones the array, so `@no_alloc` / `@no_copy` reject it.
    let alloc_err = analyze(
        "@soa\nrecord ArrRec { xs: [i64] }\n@no_alloc\ndef fetch :: ref ArrRecSoa -> ArrRec = \\s -> ArrRecSoa.get 0 s\n",
    )
    .unwrap_err();
    assert_eq!(alloc_err.code, "E1031", "{alloc_err:?}");
    let copy_err = analyze(
        "@soa\nrecord ArrRec { xs: [i64] }\n@no_copy\ndef fetch :: ref ArrRecSoa -> ArrRec = \\s -> ArrRecSoa.get 0 s\n",
    )
    .unwrap_err();
    assert_eq!(copy_err.code, "E1031", "{copy_err:?}");

    // 6. `get` constrains each complete field type (`Copy<Cell<'a, 'b>>`), so phantom/contravariant non-Copy `'b` works.
    let fn_field = r#"
record Cell<'a, 'b> { value: 'a, callback: 'b -> i64 }
@soa
record Holder<'a, 'b> { cell: Cell<'a, 'b> }
let mut h: HolderSoa<i64, string> = HolderSoa.empty ()
let _ = HolderSoa.push_mut (Holder { cell: Cell { value: 42, callback: \(s: string) -> s.length } }) (ref mut h)
let got = HolderSoa.get 0 (ref h)
got.cell.value
"#;
    analyze(fn_field).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}
