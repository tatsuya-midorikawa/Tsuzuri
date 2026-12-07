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
