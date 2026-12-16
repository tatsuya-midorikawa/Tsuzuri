use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_modules, analyze_with_edition, llvm};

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
fn hash_containers_are_opaque_noncopy_owned_values() {
    accepts(
        "let map: HashMap<i64, string> = HashMap.empty()\nlet set = HashSet.insert \"key\" (HashSet.empty())\nHashMap.len (&map) + HashSet.len (&set)",
    );
    for source in [
        "let map: HashMap<i64, i64> = HashMap { entries: Vec.empty(), slots: Vec.empty() }\n0",
        "let map = HashMap.insert 1 2 (HashMap.empty())\nmap.entries.length",
        "let map = HashMap.insert 1 2 (HashMap.empty())\nlet other = { map with slots = Vec.empty() }\nHashMap.len (&other)",
        "let map = HashMap.insert 1 2 (HashMap.empty())\nmatch map with | HashMap { entries = storage } -> Vec.len (&storage)",
        "let set = HashSet.insert 1 (HashSet.empty())\nmatch set with | { map = inner } -> HashMap.len (&inner)",
        "let entry = HashMap.Entry { hash: 0, key: 1, value: 2 }\n0",
        "let map: HashMap<i64, i64> = HashMap.with_seed 7i64u\nmap.key0",
        "let map: HashMap<i64, i64> = HashMap.with_seed 7i64u\nmap.keyed",
        "let map: HashMap<i64, i64> = HashMap { entries: Vec.empty(), slots: Vec.empty(), key0: 0i64u, key1: 0i64u, keyed: false }\n0",
    ] {
        rejects(source, "E1022");
    }
    rejects(
        "let map = HashMap.insert 1 2 (HashMap.empty())\nlet other = map\nHashMap.len (&map) + HashMap.len (&other)",
        "E1012",
    );
    rejects(
        "export def bad :: HashMap<i64, i64>\nfn bad = HashMap.empty()",
        "E1008",
    );
    rejects(
        "export def bad :: HashSet<i64>\nfn bad = HashSet.empty()",
        "E1008",
    );
}

#[test]
fn hash_module_names_are_reserved() {
    for name in ["HashMap", "HashSet"] {
        let error = analyze_modules(&[(name, "")]).unwrap_err();
        assert_eq!(error.code, "E1011", "{name}: {}", error.message);
        assert!(error.message.contains("reserved"), "{}", error.message);
    }
}

#[test]
fn hash_lookup_and_updates_use_only_required_constraints() {
    for source in [
        "let map = HashMap.insert \"a\" 1 (HashMap.insert \"b\" 2 (HashMap.empty()))\nlet value = HashMap.at \"b\" (&map)\nassert (deref value == 2)\nHashMap.fold (\\total key value -> total + key.length + deref value) 0 (&map)",
        "let map = HashMap.insert 2 \"new\" (HashMap.insert 2 \"old\" (HashMap.empty()))\nlet value = HashMap.at 2 (&map)\nvalue.length",
        "let map = HashMap.insert 1 10 (HashMap.insert 2 20 (HashMap.empty()))\nlet keys = HashMap.keys (&map)\nlet values = HashMap.values (&map)\nlet pairs = HashMap.to_array (&map)\nlet map = HashMap.remove 2 map\nassert (Maybe.get (HashMap.get 1 (&map)) == 10)\nkeys[0] + values[0] + pairs.length",
        "record Key { name: string } deriving (Eq, Hash)\nlet map = HashMap.insert (Key { name: \"x\" }) 42 (HashMap.empty())\nHashMap.get (Key { name: \"x\" }) (&map)",
        "let map = HashMap.remove 1 (HashMap.insert 1 2 (HashMap.empty()))\nHashMap.has 1 (&map)",
        "let empty: HashMap<i64, string> = HashMap.with_cap 0\nlet sized: HashMap<i64, string> = HashMap.with_cap 10\nHashMap.len (&empty) + HashMap.len (&sized)",
    ] {
        accepts(source);
    }
    for source in [
        "let set = HashSet.remove \"a\" (HashSet.insert \"b\" (HashSet.insert \"a\" (HashSet.empty())))\nHashSet.fold (\\total key -> total + key.length) 0 (&set)",
        "let set = HashSet.insert 7 (HashSet.empty())\nlet values = HashSet.to_array (&set)\nlet mut total = 0\nfor key in HashSet.iter (&set) do total = total + deref key\ntotal + values[0] + (if HashSet.contains 7 (&set) then 1 else 0) + (if HashSet.is_empty (&set) then 1 else 0)",
        "let text = \"borrowed\"\nlet map = HashMap.insert 1 (ref text) (HashMap.empty())\nlet value = HashMap.at 1 (&map)\nvalue.length",
        "record Pending { id: i64 }\ninstance Drop<Pending> { fn drop _value = () }\nlet map = HashMap.insert 1 (Pending { id: 42 }) (HashMap.empty())\nlet map = HashMap.remove 1 map\nHashMap.len (&map)",
        "let map = HashMap.insert 1 2 (HashMap.empty())\nlet total = HashMap.fold (\\sum key value -> sum + deref key + deref value) 0 (&map)\nlet mut count = 0\nfor pair in HashMap.iter (&map) do count = count + 1\ntotal + count",
    ] {
        accepts(source);
    }
    for (source, code) in [
        (
            "record Key { name: string } deriving (Eq)\nlet map = HashMap.insert (Key { name: \"x\" }) 1 (HashMap.empty())\nHashMap.len (&map)",
            "E1005",
        ),
        (
            "record Key { name: string } deriving (Hash)\nlet map = HashMap.insert (Key { name: \"x\" }) 1 (HashMap.empty())\nHashMap.len (&map)",
            "E1005",
        ),
        (
            "let map = HashMap.insert 1 \"x\" (HashMap.empty())\nHashMap.get 1 (&map)",
            "E1005",
        ),
        (
            "let map = HashMap.insert \"x\" 1 (HashMap.empty())\nHashMap.keys (&map)",
            "E1005",
        ),
        (
            "let set = HashSet.insert \"x\" (HashSet.empty())\nHashSet.to_array (&set)",
            "E1005",
        ),
        (
            "let map = HashMap.insert 1 \"x\" (HashMap.empty())\nlet value = HashMap.at 1 (&map)\nlet next = HashMap.remove 1 map\nvalue.length",
            "E1014",
        ),
        (
            "fn bad() -> &string { let map = HashMap.insert 1 \"x\" (HashMap.empty()); HashMap.at 1 (&map) }",
            "E1013",
        ),
        (
            "let mut value = 1\nlet map = HashMap.insert 0 (ref mut value) (HashMap.empty())\nHashMap.len (&map)",
            "E1013",
        ),
        (
            "record Wrapped { map: HashMap<i64, ref mut string> }",
            "E1013",
        ),
    ] {
        rejects(source, code);
    }
}

fn rejects_with_kind(source: &str, code: &str, kind: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
}

/// A28: the key that `HashMap.remove` borrows reaches only `hash_of` and `probe`, which return
/// integers, so the result holds no borrow of it, whatever the values are.
#[test]
fn removing_from_a_map_of_functions_does_not_borrow_the_key() {
    for source in [
        "let map = HashMap.insert 1 (\\() -> 42) (HashMap.empty())\nlet map = HashMap.remove 1 map\nHashMap.len (&map)",
        "let map = HashMap.insert 2 (\\() -> 2) (HashMap.insert 1 (\\() -> 42) (HashMap.empty()))\nlet map = HashMap.remove 2 map\n(deref (HashMap.at 1 (&map))) () + HashMap.len (&map)",
        "let map = HashMap.insert 1 (Owned.function (\\() -> 42)) (HashMap.empty())\nlet map = HashMap.remove 1 map\nHashMap.len (&map)",
        "let f: i64 -> i64 = \\x -> x + 1\nlet map = HashMap.insert 1 (Maybe.Some f) (HashMap.empty())\nlet map = HashMap.remove 1 map\nHashMap.len (&map)",
        "record Callback { run: unit -> i64 }\nlet map = HashMap.insert 1 (Callback { run: \\() -> 42 }) (HashMap.empty())\nlet map = HashMap.remove 1 map\nHashMap.len (&map)",
        "let map = HashMap.insert \"a\" (\\() -> 42) (HashMap.empty())\nlet key = \"a\"\nlet map = HashMap.remove_ref (&key) map\nlet moved = key\nHashMap.len (&map) + moved.length",
        "let map = HashMap.insert 1 (\\() -> 42) (HashMap.empty())\nlet key = 1\nlet map = HashMap.remove_ref (&key) map\ntzroutine {\n    let _n = HashMap.len (ref map)\n}\n0",
        // A function that borrows `text` stays in a map that `text` outlives.
        "let text = \"abc\"\nlet borrowed = ref text\nlet map = HashMap.remove 2 (HashMap.insert 1 (\\() -> String.len borrowed) (HashMap.empty()))\n(deref (HashMap.at 1 (&map))) ()",
        "let set = HashSet.insert \"a\" (HashSet.empty())\nlet key = \"a\"\nlet set = HashSet.remove_ref (&key) set\nlet moved = key\nHashSet.len (&set) + moved.length",
    ] {
        accepts(source);
    }
    // The map still holds the borrows of the functions in it.
    rejects_with_kind(
        "def make :: unit -> HashMap<i64, unit -> i64>\nfn make _unit =\n    let text = \"abc\"\n    let borrowed = ref text\n    HashMap.remove 2 (HashMap.insert 1 (\\() -> String.len borrowed) (HashMap.empty()))\nlet map = make ()\nHashMap.len (&map)",
        "E1013",
        "borrow_outlives_block",
    );
    rejects_with_kind(
        "let text = \"abc\"\nlet borrowed = ref text\nlet map = HashMap.remove 2 (HashMap.insert 1 (\\() -> String.len borrowed) (HashMap.empty()))\ntzroutine {\n    let _n = HashMap.len (ref map)\n}\n0",
        "E1013",
        "task_capture_retains_borrow",
    );
    rejects_with_kind(
        "let text = \"abc\"\nlet borrowed = ref text\nlet map = HashMap.remove 2 (HashMap.insert 1 (\\() -> String.len borrowed) (HashMap.empty()))\nlet moved = text\nHashMap.len (&map) + moved.length",
        "E1014",
        "borrow_conflict",
    );
}

#[test]
fn seeded_hash_containers_and_borrowed_keys_type_check() {
    for source in [
        "let map: HashMap<i64, i64> = HashMap.with_seed 7i64u\nlet map = HashMap.insert 1 2 map\nHashMap.len (&map) + HashMap.longest_probe (&map)",
        "let map: HashMap<i64, i64> = HashMap.with_cap_seed 10 3i64u\nlet map = HashMap.insert 1 2 map\nHashMap.len (&map)",
        "let map: HashMap<string, i64> = HashMap.with_seed 1i64u\nlet map = HashMap.insert \"k\" 1 map\nlet key = \"k\"\nlet found = HashMap.has_ref (&key) (&map)\nlet value = HashMap.get_ref (&key) (&map)\nlet stored = deref (HashMap.at_ref (&key) (&map))\nlet map = HashMap.remove_ref (&key) map\nHashMap.len (&map) + stored + Maybe.get value + (if found then 1 else 0) + key.length",
        "let set: HashSet<string> = HashSet.with_seed 1i64u\nlet set = HashSet.insert \"a\" set\nlet key = \"a\"\nlet present = HashSet.contains_ref (&key) (&set)\nlet set = HashSet.remove_ref (&key) set\nHashSet.longest_probe (&set) + HashSet.len (&set) + (if present then 1 else 0)",
        "let set: HashSet<i64> = HashSet.with_cap_seed 4 2i64u\nHashSet.len (&set)",
        "let word: i64u = HashMap.sip13 1i64u 2i64u 3i64u\nword",
        "def lookup {r} :: ref {r} HashMap<string, string> -> string -> ref {r} string\nfn lookup map key = HashMap.at key map\nlet map = HashMap.insert \"k\" \"v\" (HashMap.empty())\n(lookup (&map) \"k\").length",
    ] {
        accepts(source);
    }
    for (source, code) in [
        (
            "let map = HashMap.insert \"k\" \"v\" (HashMap.empty())\nlet key = \"k\"\nlet value = HashMap.at_ref (&key) (&map)\nlet next = HashMap.remove_ref (&key) map\nvalue.length",
            "E1014",
        ),
        (
            "let seed: i64 = 7\nlet map: HashMap<i64, i64> = HashMap.with_seed seed\nHashMap.len (&map)",
            "E1003",
        ),
        (
            "record Key { name: string } deriving (Eq)\nlet set: HashSet<Key> = HashSet.with_seed 1i64u\nlet key = Key { name: \"x\" }\nHashSet.contains_ref (&key) (&set)",
            "E1005",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn unused_hash_containers_emit_no_code() {
    let baseline = "let mut map: Map<i64, i64> = Map.empty()\nmap = Map.insert 2 20 map\nmap = Map.insert 1 10 map\nMap.fold (\\total key value -> total * 100 + deref key + deref value) 0 (&map)";
    let module = analyze(baseline).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("HashMap") && !ir.contains("HashSet"), "{ir}");
    }
    let used =
        analyze("let map = HashMap.insert 1 2 (HashMap.empty())\nHashMap.len (&map)").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&used, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("@tz.fn.HashMap.insert"), "{ir}");
        assert!(!ir.contains("@tz.fn.HashSet."), "{ir}");
    }
}

const COMPACT_SLOTS_BEHAVIOR: &str = r#"
private def eq :: Eq<'a> => own 'a -> own 'a -> unit
fn eq actual expected = Test.equal (ref actual) (ref expected)

record Tracked { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop value =
        let _prev = Atomic.fetch_add (Arc.get (ref value.drops)) 1
        ()
}

private def tracked :: own i64 -> ref Arc<Atomic<i64>> -> Tracked
fn tracked id counter = Tracked { id: id, drops: Arc.share counter }

test "B1 boundary (64 entries) and B1->B2 promotion (65 entries) preserve values order and relink" =
    let mut map: HashMap<i64, i64> = HashMap.empty()
    // Fill to exact B1 maximum (64 entries, size = 128, max index = 63).
    for k in 0 ..< 64 do
        map = HashMap.insert k (k * 10) map
    eq (HashMap.len (ref map)) 64
    let order64 = HashMap.keys (ref map)
    for k in 0 ..< 64 do
        eq order64[k] k
        eq (Maybe.get (HashMap.get k (ref map))) (k * 10)
    // Remove key 0 inside B1: relinks entry index 63 -> 0 and shifts probe cluster.
    map = HashMap.remove 0 map
    eq (HashMap.len (ref map)) 63
    eq (HashMap.has 0 (ref map)) false
    eq (Maybe.get (HashMap.get 63 (ref map))) 630
    // Re-insert 0 and insert 64 to trigger B1 -> B2 promotion (count 65, size 256).
    map = HashMap.insert 0 0 map
    map = HashMap.insert 64 640 map
    eq (HashMap.len (ref map)) 65
    for k in 0 ..< 65 do
        eq (Maybe.get (HashMap.get k (ref map))) (k * 10)
    assert (HashMap.longest_probe (ref map) >= 0)
    // Update existing key in B2 preserves insertion order.
    let before_keys = HashMap.keys (ref map)
    map = HashMap.insert 32 9999 map
    eq (HashMap.keys (ref map)) before_keys
    eq (Maybe.get (HashMap.get 32 (ref map))) 9999

test "B2 boundary (16384 entries) and B2->B4 promotion (16385 entries) with remove and relink" =
    let mut map: HashMap<i32, i32> = HashMap.with_cap 16384
    for k in 0i32 ..< 16384i32 do
        map = HashMap.insert k (k * 3i32 + 1i32) map
    eq (HashMap.len (ref map)) 16384
    // Spot-check boundaries including max B2 index 16383.
    eq (Maybe.get (HashMap.get 0i32 (ref map))) 1i32
    eq (Maybe.get (HashMap.get 63i32 (ref map))) 190i32
    eq (Maybe.get (HashMap.get 64i32 (ref map))) 193i32
    eq (Maybe.get (HashMap.get 16382i32 (ref map))) 49147i32
    eq (Maybe.get (HashMap.get 16383i32 (ref map))) 49150i32
    // Remove key 17 at exact B2 max: relinks index 16383 -> 17 inside [i16].
    map = HashMap.remove 17i32 map
    eq (HashMap.len (ref map)) 16383
    eq (HashMap.has 17i32 (ref map)) false
    eq (Maybe.get (HashMap.get 16383i32 (ref map))) 49150i32
    // Re-insert 17 and promote B2 -> B4 at 16385 entries (size = 65536, [i32]).
    map = HashMap.insert 17i32 52i32 map
    map = HashMap.insert 16384i32 49153i32 map
    eq (HashMap.len (ref map)) 16385
    eq (Maybe.get (HashMap.get 16384i32 (ref map))) 49153i32
    eq (Maybe.get (HashMap.get 16383i32 (ref map))) 49150i32
    // Remove inside B4 and verify relink of index 16384.
    map = HashMap.remove 100i32 map
    eq (HashMap.len (ref map)) 16384
    eq (HashMap.has 100i32 (ref map)) false
    eq (Maybe.get (HashMap.get 16384i32 (ref map))) 49153i32
    // Verify a dense sweep of keys still present.
    let mut sum = 0i64
    for k in 0i32 ..< 16385i32 do
        if k != 100i32 then
            sum = sum + (Maybe.get (HashMap.get k (ref map)) as i64)
    eq (sum > 0i64) true

test "with_seed HashSet and Json encoding order stay intact across B1->B2" =
    let mut seeded: HashMap<string, i64> = HashMap.with_seed 20261207i64u
    let mut set: HashSet<i64> = HashSet.with_seed 99i64u
    for i in 0 ..< 80 do
        seeded = HashMap.insert ("k" + str i) i seeded
        set = HashSet.insert i set
    eq (HashMap.len (ref seeded)) 80
    eq (HashSet.len (ref set)) 80
    for i in 0 ..< 80 do
        let key = "k" + str i
        eq (Maybe.get (HashMap.get_ref (ref key) (ref seeded))) i
        eq (HashSet.contains i (ref set)) true
    // Remove half from HashSet and verify remaining.
    for i in 0 ..< 40 do
        set = HashSet.remove (i * 2) set
    eq (HashSet.len (ref set)) 40
    for i in 0 ..< 80 do
        eq (HashSet.contains i (ref set)) (i % 2 == 1)

    // Deterministic JSON object key order matches insertion order.
    let mut obj: HashMap<string, i64> = HashMap.empty()
    obj = HashMap.insert "zeta" 1 obj
    obj = HashMap.insert "alpha" 2 obj
    obj = HashMap.insert "mid" 3 obj
    let encoded = Result.get (Json.serialize (ref obj))
    eq encoded u8"{\"zeta\":1,\"alpha\":2,\"mid\":3}"

private def run_drop_map :: ref Arc<Atomic<i64>> -> unit
fn run_drop_map counter =
    let mut map: HashMap<i64, Tracked> = HashMap.empty()
    for i in 0 ..< 70 do
        map = HashMap.insert i (tracked i counter) map
    eq (Atomic.load (Arc.get counter)) 0
    // Overwrite 5 entries -> drops 5 old values.
    for i in 0 ..< 5 do
        map = HashMap.insert i (tracked (100 + i) counter) map
    eq (Atomic.load (Arc.get counter)) 5
    // Remove 10 entries -> drops 10 values.
    for i in 10 ..< 20 do
        map = HashMap.remove i map
    eq (Atomic.load (Arc.get counter)) 15

test "non-Copy Drop values drop exactly once across B1->B2 growth overwrite and remove" =
    let counter = Arc.new (Atomic.create 0)
    run_drop_map (ref counter)
    eq (Atomic.load (Arc.get (ref counter))) 75
"#;

const COMPACT_SLOTS_ALLOCS: &str = r#"
test "empty allocates 0, pre-sized insert and remove never copy slots, and B1/B2/B4 shrink slot bytes" =
    // 1. Empty map allocates 0 times.
    let before_empty = Alloc.snapshot ()
    let empty_map: HashMap<i32, i32> = HashMap.empty()
    let after_empty = Alloc.since before_empty
    Test.equal (ref after_empty.allocs) (ref 0i64)
    Test.equal (ref (HashMap.len (ref empty_map))) (ref 0i64)

    // 2. Pre-sized map (B2, capacity 500): inserting and removing 500 keys performs ZERO allocations (no slot array copy!).
    let mut presized: HashMap<i64, i64> = HashMap.with_cap 500
    let before_ops = Alloc.snapshot ()
    for k in 0 ..< 500 do
        presized = HashMap.insert k (k + 1) presized
    for k in 0 ..< 500 do
        presized = HashMap.remove k presized
    let after_ops = Alloc.since before_ops
    Test.equal (ref after_ops.allocs) (ref 0i64)
    Test.equal (ref (HashMap.len (ref presized))) (ref 0i64)

    // 3. Slot memory compression check via Alloc.bytes on HashMap<i32, i32> (Entry = 16 B):
    //    - count 64  (size 128):    B1 slots = 128 B + entries 1024 B = 1152 B (old slots alone were 1024 B -> 2048 B total!)
    //    - count 65  (size 256):    B2 slots = 512 B + entries 1040 B = 1552 B (old slots alone were 2048 B!)
    //    - count 16384 (size 32768): B2 slots = 65536 B + entries 262144 B = 327680 B (old slots alone were 262144 B -> 524288 B total!)
    //    - count 16385 (size 65536): B4 slots = 262144 B + entries 262160 B = 524304 B (old slots alone were 524288 B -> 786448 B total!)
    let b64 = Alloc.snapshot ()
    let m64: HashMap<i32, i32> = HashMap.with_cap 64
    let a64 = Alloc.since b64
    assert (a64.bytes <= 1280)
    assert (HashMap.len (ref m64) == 0)

    let b16k = Alloc.snapshot ()
    let m16k: HashMap<i32, i32> = HashMap.with_cap 16384
    let a16k = Alloc.since b16k
    assert (a16k.bytes <= 360000)
    assert (HashMap.len (ref m16k) == 0)

    let b16k1 = Alloc.snapshot ()
    let m16k1: HashMap<i32, i32> = HashMap.with_cap 16385
    let a16k1 = Alloc.since b16k1
    assert (a16k1.bytes <= 560000)
    assert (HashMap.len (ref m16k1) == 0)
"#;

#[test]
fn compact_slots_boundaries_pass_on_native_and_wasm_o0_and_o3() {
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let module = analyze(COMPACT_SLOTS_BEHAVIOR)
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
            assert_eq!(outcome.results.len(), 4);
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
fn compact_slots_verify_zero_copy_and_memory_compression() {
    let module = analyze(COMPACT_SLOTS_ALLOCS)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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

/// C23: A31 stored-borrow soundness for `HashMap.insert_mut`, `HashMap.get_or_insert_mut`,
/// `HashMap.get_or_insert_with_mut`, `HashMap.get_or_insert_with_ref_mut`, `HashMap.remove_mut`,
/// and `HashSet.insert_mut`.
#[test]
fn hash_mut_apis_enforce_a31_stored_borrow_soundness() {
    for source in [
        // Storing a short-lived local borrow into an outer HashMap via `insert_mut` must fail E1013.
        r#"def bad :: unit -> i64
fn bad _u =
    let mut map: HashMap<i64, ref i64> = HashMap.empty()
    let _ = { let local = 42; let _ = HashMap.insert_mut 1 (ref local) (ref mut map); 0 }
    deref (deref (HashMap.at 1 (ref map)))
bad ()"#,
        // Storing a short-lived local borrow via `get_or_insert_mut` must fail E1013.
        r#"def bad :: unit -> i64
fn bad _u =
    let mut map: HashMap<i64, ref i64> = HashMap.empty()
    let _ = { let local = 42; let _ = HashMap.get_or_insert_mut 1 (ref local) (ref mut map); 0 }
    deref (deref (HashMap.at 1 (ref map)))
bad ()"#,
        // Storing a short-lived local borrow via `get_or_insert_with_mut` must fail E1013.
        r#"def bad :: unit -> i64
fn bad _u =
    let mut map: HashMap<i64, ref i64> = HashMap.empty()
    let _ = { let local = 42; let _ = HashMap.get_or_insert_with_mut 1 (\() -> ref local) (ref mut map); 0 }
    deref (deref (HashMap.at 1 (ref map)))
bad ()"#,
        // Storing a short-lived local borrow into an outer HashSet via `insert_mut` must fail E1013.
        r#"record BorrowedKey { id: i64, ptr: ref i64 }
instance Eq<BorrowedKey> {
    fn eq a b = a.id == b.id
    fn ne a b = a.id != b.id
}
instance Hash<BorrowedKey> { fn hash k = Hash.hash (ref k.id) }
def bad :: unit -> i64
fn bad _u =
    let mut set: HashSet<BorrowedKey> = HashSet.empty()
    let _ = { let local = 42; let _ = HashSet.insert_mut (BorrowedKey { id: 1, ptr: ref local }) (ref mut set); 0 }
    HashSet.len (ref set)
bad ()"#,
        // Replaced value returned by `insert_mut` retains its referent loan: cannot escape referent.
        r#"def bad :: unit -> i64
fn bad _u =
    let outer = 99
    let escaped = { let local = 1; let mut map: HashMap<i64, ref i64> = HashMap.empty(); let _ = HashMap.insert_mut 1 (ref local) (ref mut map); HashMap.insert_mut 1 (ref outer) (ref mut map) }
    match escaped with
    | Maybe.Some r -> deref r
    | Maybe.None -> 0
bad ()"#,
    ] {
        rejects(source, "E1013");
    }

    // Live reference from `get_or_insert_with_ref_mut` blocks conflicting mutation (`E1014`).
    rejects(
        r#"let mut map: HashMap<i64, string> = HashMap.empty()
let r = HashMap.get_or_insert_with_ref_mut 1 (\() -> "one") (ref mut map)
let _ = HashMap.insert_mut 2 "two" (ref mut map)
r.length"#,
        "E1014",
    );

    // Valid: long-lived borrows stored via `insert_mut`, and replaced value used while map is
    // mutated further.
    accepts(
        r#"def ok :: unit -> i64
fn ok _u =
    let a = 10
    let b = 20
    let mut map: HashMap<i64, ref i64> = HashMap.empty()
    let _ = HashMap.insert_mut 1 (ref a) (ref mut map)
    let old = HashMap.insert_mut 1 (ref b) (ref mut map)
    let _ = HashMap.insert_mut 2 (ref a) (ref mut map)
    match old with
    | Maybe.Some r -> deref r + deref (deref (HashMap.at 1 (ref map)))
    | Maybe.None -> 0
ok ()"#,
    );
}

/// C23: end-to-end runtime verification of `HashMap` / `HashSet` `ref mut` mutation APIs and
/// single-probe `get_or_insert*` (callback count = 0 on hit, 1 on miss; growth boundaries
/// 0 -> 8 -> 16 -> 32; `clear_mut` capacity reuse with 0 reallocs; exact `Drop` counts) on native
/// and WebAssembly at -O0 and -O3.
#[test]
fn hash_mut_and_single_probe_get_or_insert_runtime() {
    let source = r#"record Tracked { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop item =
        let _ = Atomic.fetch_add (Arc.get (ref item.drops)) 1
}

record GraphState {
    id2idx: HashMap<i64, i64>,
    seen: HashSet<i64>,
    buckets: HashMap<string, Vec<i64>>,
    tracked: HashMap<i64, Tracked>,
}

def update_graph :: ref mut GraphState -> ref Atomic<i64> -> bool
fn update_graph g calls =
    // Single-probe `get_or_insert_with_mut` across table growth boundaries (0 -> 8 -> 16 -> 32 -> 64).
    let mut ok = true
    for round in 0 ..= 2 do
        for k in 0 ..= 29 do
            let id = HashMap.get_or_insert_with_mut k (\() -> Atomic.fetch_add calls 1) (ref mut g.id2idx)
            ok = ok && id == k
    let call_count = Atomic.load calls
    ok = ok && call_count == 30 && HashMap.len (ref g.id2idx) == 30 && HashMap.longest_probe (ref g.id2idx) < 30

    // `get_or_insert_mut` hits existing key and inserts missing key.
    let existing = HashMap.get_or_insert_mut 5 999 (ref mut g.id2idx)
    let inserted = HashMap.get_or_insert_mut 100 777 (ref mut g.id2idx)
    ok = ok && existing == 5 && inserted == 777 && HashMap.len (ref g.id2idx) == 31

    // `clear_mut` keeps capacity so re-inserting 30 keys allocates/reallocates 0 times!
    HashMap.clear_mut (ref mut g.id2idx)
    ok = ok && HashMap.is_empty (ref g.id2idx)
    let start = Alloc.snapshot ()
    for k in 0 ..= 29 do
        let _ = HashMap.insert_mut k (k * 2) (ref mut g.id2idx)
    let used = Alloc.since start
    ok = ok && used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && deref (HashMap.at 29 (ref g.id2idx)) == 58

    // `HashSet` `reserve_mut`, `insert_mut`, `remove_mut`, `clear_mut` inside `ref mut GraphState`.
    HashSet.reserve_mut 32 (ref mut g.seen)
    let set_start = Alloc.snapshot ()
    let ins1 = HashSet.insert_mut 10 (ref mut g.seen)
    let ins2 = HashSet.insert_mut 10 (ref mut g.seen)
    let ins3 = HashSet.insert_mut 20 (ref mut g.seen)
    let k10 = 10
    let k99 = 99
    let rem1 = HashSet.remove_mut (ref k10) (ref mut g.seen)
    let rem2 = HashSet.remove_mut (ref k99) (ref mut g.seen)
    let set_used = Alloc.since set_start
    HashSet.clear_mut (ref mut g.seen)
    ok = ok && ins1 && !ins2 && ins3 && rem1 && !rem2
        && HashSet.is_empty (ref g.seen)
        && set_used.allocs == 0 && set_used.reallocs == 0 && set_used.frees == 0

    // Non-Copy values with `get_or_insert_with_ref_mut` and `insert_mut` / `remove_mut`.
    let r1 = HashMap.get_or_insert_with_ref_mut "alpha" (\() -> Vec.of_array [1, 2, 3]) (ref mut g.buckets)
    let len1 = Vec.len r1
    let r2 = HashMap.get_or_insert_with_ref_mut "alpha" (\() -> Vec.of_array [9]) (ref mut g.buckets)
    let len2 = Vec.len r2
    let bk = "alpha"
    let removed_vec = HashMap.remove_mut (ref bk) (ref mut g.buckets)
    let removed_len = match removed_vec with | Maybe.Some v -> Vec.len (ref v) | Maybe.None -> -1
    ok = ok && len1 == 3 && len2 == 3 && removed_len == 3 && HashMap.is_empty (ref g.buckets)
    ok

test "ref mut GraphState HashMap and HashSet ops" =
    let calls = Atomic.create 0
    let mut state = GraphState {
        id2idx: HashMap.empty(),
        seen: HashSet.empty(),
        buckets: HashMap.empty(),
        tracked: HashMap.empty(),
    }
    Test.is_true (update_graph (ref mut state) (ref calls))

test "HashMap insert_mut remove_mut clear_mut exact Drop counts" =
    let drops = Arc.new (Atomic.create 0)
    let mut map: HashMap<i64, Tracked> = HashMap.empty()
    let _ = HashMap.insert_mut 1 (Tracked { id: 1, drops: Arc.share (ref drops) }) (ref mut map)
    let _ = HashMap.insert_mut 2 (Tracked { id: 2, drops: Arc.share (ref drops) }) (ref mut map)
    let _ = HashMap.insert_mut 3 (Tracked { id: 3, drops: Arc.share (ref drops) }) (ref mut map)
    let d0 = Atomic.load (Arc.get (ref drops))
    // Replacing key 2 returns old value (drops once when returned Maybe drops).
    let mut replaced_id = -1
    let _ = { let old = HashMap.insert_mut 2 (Tracked { id: 20, drops: Arc.share (ref drops) }) (ref mut map); match old with | Maybe.Some t -> replaced_id = t.id | Maybe.None -> (); 0 }
    let d1 = Atomic.load (Arc.get (ref drops))
    // Removing key 1 returns old value (drops once when returned Maybe drops).
    let mut removed_id = -1
    let _ = { let k1 = 1; let old = HashMap.remove_mut (ref k1) (ref mut map); match old with | Maybe.Some t -> removed_id = t.id | Maybe.None -> (); 0 }
    let d2 = Atomic.load (Arc.get (ref drops))
    // clear_mut drops remaining 2 entries (keys 2 and 3).
    HashMap.clear_mut (ref mut map)
    let d3 = Atomic.load (Arc.get (ref drops))
    Test.is_true (d0 == 0 && replaced_id == 2 && d1 == 1 && removed_id == 1 && d2 == 2 && d3 == 4 && HashMap.is_empty (ref map))

test "owned get_or_insert and get_or_insert_with pipelines" =
    let (m1, v1) = HashMap.empty() |> HashMap.get_or_insert "k" 10
    let (m2, v2) = HashMap.get_or_insert "k" 99 m1
    let (m3, v3) = HashMap.get_or_insert_with "other" (\() -> 42) m2
    let (m4, v4) = HashMap.get_or_insert_with "other" (\() -> 0) m3
    Test.is_true (v1 == 10 && v2 == 10 && v3 == 42 && v4 == 42 && HashMap.len (ref m4) == 2)

record CollideKey { id: i64 } deriving (Eq)
instance Hash<CollideKey> {
    fn hash _k = 0x1234i64u
}

test "HashMap try_insert handles empty existing new resize and collisions" =
    // Empty -> new -> existing hit.
    let (m1, v1, added1) = HashMap.empty() |> HashMap.try_insert "alpha" 10
    let (m2, v2, added2) = HashMap.try_insert "alpha" 99 m1
    let (m3, v3, added3) = HashMap.try_insert "beta" 20 m2
    let mut ok = v1 == 10 && added1 && v2 == 10 && !added2 && v3 == 20 && added3 && HashMap.len (ref m3) == 2

    // Resize boundaries (0 -> 8 -> 16 -> 32 -> 64) + repeated hits.
    let mut intern: HashMap<i64, i64> = HashMap.empty()
    for k in 0 ..< 40 do
        let (next, val, added) = HashMap.try_insert k (k * 3) intern
        intern = next
        ok = ok && val == k * 3 && added
    for k in 0 ..< 40 do
        let (next, val, added) = HashMap.try_insert k 9999 intern
        intern = next
        ok = ok && val == k * 3 && !added
    ok = ok && HashMap.len (ref intern) == 40

    // Deliberate hash collisions.
    let mut cmap: HashMap<CollideKey, i64> = HashMap.empty()
    for k in 0 ..< 16 do
        let (next, val, added) = HashMap.try_insert (CollideKey { id: k }) (k + 100) cmap
        cmap = next
        ok = ok && val == k + 100 && added
    for k in 0 ..< 16 do
        let (next, val, added) = HashMap.try_insert (CollideKey { id: k }) (-1) cmap
        cmap = next
        ok = ok && val == k + 100 && !added
    ok = ok && HashMap.len (ref cmap) == 16 && HashMap.longest_probe (ref cmap) >= 15
    Test.is_true ok
"#;
    let module = analyze_with_edition(source, Edition::LATEST)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 4);
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }
}
