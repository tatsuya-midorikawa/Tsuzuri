use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, llvm};

#[test]
fn ordered_containers_are_opaque_noncopy_owned_values() {
    let source = "let map: Map<i64, string> = Map.empty()\nlet set = Set.singleton \"key\"\nMap.len (&map) + Set.len (&set)";
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
    for source in [
        "let map: Map<i64, i64> = Map { entries: Vec.empty() }\n0",
        "let map = Map.singleton 1 2\nmap.entries.length",
        "let map = Map.singleton 1 2\nlet other = { map with entries = Vec.empty() }\nMap.len (&other)",
        "let map = Map.singleton 1 2\nmatch map with | Map { entries = storage } -> Vec.len (&storage)",
        "let set = Set.singleton 1\nmatch set with | { entries = storage } -> Vec.len (&storage)",
        "let map: Map<i64, i64> = Map { head: Vec.empty(), rest: Vec.empty(), length: 0 }\n0",
        "let map = Map.singleton 1 2\nmap.head.length",
        "let map = Map.singleton 1 2\nlet other = { map with length = 5 }\nMap.len (&other)",
        "let map = Map.singleton 1 2\nmatch map with | Map { rest = storage } -> Vec.len (&storage)",
        "let set = Set.singleton 1\nmatch set with | { head = storage } -> Vec.len (&storage)",
        "let set = Set.singleton 1\nset.rest.length",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1022", "{source}");
    }
    assert_eq!(
        analyze("let map = Map.singleton 1 2\nlet other = map\nMap.len (&map) + Map.len (&other)")
            .unwrap_err()
            .code,
        "E1012"
    );
    assert_eq!(
        analyze("export def bad :: Map<i64, i64>\nfn bad = Map.singleton 1 2")
            .unwrap_err()
            .code,
        "E1008"
    );
}

#[test]
fn ordered_lookup_updates_and_snapshots_use_only_required_constraints() {
    for source in [
        "let map = Map.insert \"a\" 1 (Map.singleton \"b\" 2)\nlet value = Map.at \"b\" (&map)\nassert (deref value == 2)\nMap.fold (\\total key value -> total + key.length + deref value) 0 (&map)",
        "let map = Map.insert 2 \"new\" (Map.singleton 2 \"old\")\nlet value = Map.at 2 (&map)\nvalue.length",
        "let map = Map.insert 1 10 (Map.singleton 2 20)\nlet keys = Map.keys (&map)\nlet values = Map.values (&map)\nlet pairs = Map.to_array (&map)\nlet map = Map.remove 2 map\nassert (Maybe.get (Map.get 1 (&map)) == 10)\nkeys[0] + values[0] + pairs.length",
        "let set = Set.remove \"a\" (Set.insert \"b\" (Set.singleton \"a\"))\nSet.fold (\\total key -> total + key.length) 0 (&set)",
        "record Key { name: string } deriving (Eq, Ord)\nlet map = Map.insert (Key { name: \"x\" }) 42 (Map.empty())\nMap.get (Key { name: \"x\" }) (&map)",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for (source, code) in [
        ("let map = Map.singleton 1 \"x\"\nMap.get 1 (&map)", "E1005"),
        ("let map = Map.singleton \"x\" 1\nMap.keys (&map)", "E1005"),
        (
            "let map = Map.singleton 1 2\nlet next = Map.insert 2 3 map\nMap.len (&map)",
            "E1012",
        ),
        (
            "let map = Map.singleton 1 \"x\"\nlet value = Map.at 1 (&map)\nlet next = Map.remove 1 map\nvalue.length",
            "E1014",
        ),
        (
            "fn bad() -> &string { let map = Map.singleton 1 \"x\"; Map.at 1 (&map) }",
            "E1013",
        ),
        (
            "record Key { value: i64 }\nlet map = Map.insert (Key { value: 1 }) 2 (Map.empty())\nMap.len (&map)",
            "E1005",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn set_algebra_and_borrowed_map_values_preserve_ownership() {
    assert_eq!(analyze("let union = 1\nunion").unwrap_err().code, "E0002");
    for source in [
        "let left = Set.insert 2 (Set.singleton 1)\nlet right = Set.insert 3 (Set.singleton 2)\nlet common = Set.intersect (&left) (&right)\nlet different = Set.difference (&left) (&right)\nlet both = Set.union left right\nSet.len (&common) + Set.len (&different) + Set.len (&both)",
        "let set = Set.union (Set.singleton \"x\") (Set.insert \"y\" (Set.singleton \"x\"))\nSet.fold (\\total key -> total + key.length) 0 (&set)",
        "let text = \"borrowed\"\nlet map = Map.singleton 1 (ref text)\nlet value = Map.at 1 (&map)\nvalue.length",
        "let map = Map.singleton 1 (Owned.function (\\() -> 42))\nlet map = Map.remove 1 map\nMap.len (&map)",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for (source, code) in [
        (
            "let left = Set.singleton \"x\"\nlet right = Set.singleton \"y\"\nSet.intersect (&left) (&right)",
            "E1005",
        ),
        (
            "fn bad() -> Map<i64, ref string> { let text = \"borrowed\"; Map.singleton 1 (ref text) }",
            "E1013",
        ),
        (
            "let mut value = 1\nlet map = Map.singleton 0 (ref mut value)\nMap.len (&map)",
            "E1013",
        ),
        ("record Wrapped { map: Map<i64, ref mut string> }", "E1013"),
        (
            "record Holder<'a> { value: 'a }\nfn bad(map: Map<i64, ref mut string>) -> Holder<Map<i64, ref mut string>> { Holder { value: map } }",
            "E1013",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

/// PR38: `Map` / `Set` in-place value replacement (`Vec.at_mut`), bulk `@llvm.memmove` /
/// `@llvm.memcpy` chunk operations (`Vec.__insert_at` / `__remove_at` / `__split_off` /
/// `__append`), and hoisted `Eq.eq` checks preserve zero leaks on owned `Map<string, Vec<string>>`,
/// chunk invariants across splits and merges, and `f64::NAN` traps on native and WebAssembly.
#[test]
fn owned_map_heavy_churn_leaks_zero_and_nan_traps_preserved() {
    let churn_source = r#"def make_vec :: own i64 -> own i64 -> Vec<string>
fn make_vec key tag =
    let mut v: Vec<string> = Vec.with_cap 2
    v = Vec.push_owned ($"k{key}_v{tag}") v
    v = Vec.push_owned ($"tail_{tag}") v
    v

def run_owned_churn :: unit -> bool
fn run_owned_churn _u =
    let mut map: Map<string, Vec<string>> = Map.empty()
    // Insert 1,324 keys in scrambled order to cross SINGLE_LIMIT (1,024) and force multi-chunk splits (3+ chunks).
    for i in 0i64 ..< 1324 do
        let k = (i * 353) % 1324
        map = Map.insert ($"key_{10000 + k}") (make_vec k 1) map
    let split_chunks = Map.chunk_count (ref map)
    let split_ok = split_chunks >= 3 && Map.len (ref map) == 1324 && Map.invariants_hold (ref map)
    // Heavy overwrite of existing owned values: old Vec<string> must drop, retained string key must stay valid.
    for i in 0i64 ..< 1324 do
        let k = (i * 197) % 1324
        map = Map.insert ($"key_{10000 + k}") (make_vec k 2) map
    let mut values_ok = Map.len (ref map) == 1324 && Map.chunk_count (ref map) == split_chunks
    for k in 0i64 ..< 1324 do
        let v = Map.at ($"key_{10000 + k}") (ref map)
        if Vec.len v != 2 || String.compare (Vec.at 0 v) (ref $"k{k}_v2") != 0 then values_ok = false
    // Remove 1,224 keys to trigger chunk merges back down to 1 single-layer chunk, then clear the rest.
    for i in 0i64 ..< 1224 do
        map = Map.remove ($"key_{10000 + i}") map
    let merged_ok = Map.len (ref map) == 100 && Map.chunk_count (ref map) == 1 && Map.invariants_hold (ref map)
    for i in 1224i64 ..< 1324 do
        map = Map.remove ($"key_{10000 + i}") map
    let empty_ok = Map.is_empty (ref map) && Map.chunk_count (ref map) == 0 && Map.invariants_hold (ref map)
    split_ok && values_ok && merged_ok && empty_ok

def run_owned_set_churn :: unit -> bool
fn run_owned_set_churn _u =
    let mut set: Set<string> = Set.empty()
    for i in 0i64 ..< 1324 do
        let k = (i * 353) % 1324
        set = Set.insert ($"s_{10000 + k}") set
    let split_ok = Set.chunk_count (ref set) >= 3 && Set.len (ref set) == 1324 && Set.invariants_hold (ref set)
    for i in 0i64 ..< 1224 do
        set = Set.remove ($"s_{10000 + i}") set
    let merged_ok = Set.chunk_count (ref set) == 1 && Set.len (ref set) == 100 && Set.invariants_hold (ref set)
    for i in 1224i64 ..< 1324 do
        set = Set.remove ($"s_{10000 + i}") set
    split_ok && merged_ok && Set.is_empty (ref set) && Set.chunk_count (ref set) == 0

test "Map<string, Vec<string>> and Set<string> churn preserves invariants with zero leaks" =
    let start = Alloc.snapshot ()
    let ok = run_owned_churn () && run_owned_set_churn ()
    let used = Alloc.since start
    Test.is_true (ok && used.allocs > 0 && used.allocs == used.frees)

test "Map overwrite allocates nothing for i64 values" =
    let mut single_map: Map<i64, i64> = Map.empty()
    for i in 0i64 ..< 900 do
        single_map = Map.insert i i single_map
    let start_single = Alloc.snapshot ()
    for i in 0i64 ..< 900 do
        single_map = Map.insert i (i * 2) single_map
    let used_single = Alloc.since start_single
    let mut multi_map: Map<i64, i64> = Map.empty()
    for i in 0i64 ..< 1200 do
        multi_map = Map.insert i i multi_map
    let start_multi = Alloc.snapshot ()
    for i in 0i64 ..< 1200 do
        multi_map = Map.insert i (i * 2) multi_map
    let used_multi = Alloc.since start_multi
    Test.is_true (
        Map.chunk_count (ref single_map) == 1 &&
        used_single.allocs == 0 && used_single.reallocs == 0 && used_single.frees == 0 &&
        Maybe.get (Map.get 899 (ref single_map)) == 1798 &&
        Map.chunk_count (ref multi_map) >= 3 &&
        used_multi.allocs == 0 && used_multi.reallocs == 0 && used_multi.frees == 0 &&
        Maybe.get (Map.get 1199 (ref multi_map)) == 2398
    )
"#;
    let module =
        analyze(churn_source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let memmove = if wasm {
            "@llvm.memmove.p0.p0.i32("
        } else {
            "@llvm.memmove.p0.p0.i64("
        };
        assert!(
            ir.contains(memmove),
            "expected {memmove} in Map/Set chunk ops (wasm={wasm})"
        );
        // `Map.replace_value` mutates the entry's value slot in place without growing or popping.
        if let Some(pos) = ir.find("define internal fastcc ") {
            for block in ir[pos..].split("define internal fastcc ").skip(1) {
                if block.contains("tz.fn.Map.replace_value.") {
                    let body = block.split("\n}\n").next().unwrap();
                    assert!(
                        !body.contains("@tz.vec.grow_one("),
                        "replace_value must not call @tz.vec.grow_one:\n{body}"
                    );
                    assert!(
                        !body.contains("tz.fn.Map.take."),
                        "replace_value must not call Map.take:\n{body}"
                    );
                }
            }
        }
    }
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
            assert_eq!(report.results.len(), 2);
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

    let nan_source = r#"test "Map.insert NaN traps" =
    let nan = 0.0 / 0.0
    let _ = Map.insert nan 1 (Map.empty())

test "Map.get NaN traps on non-empty map" =
    let nan = 0.0 / 0.0
    let m = Map.empty() |> Map.insert 1.0 1 |> Map.insert 2.0 2
    let _ = Map.get nan (ref m)

test "Map.singleton NaN traps on lookup and insert" =
    let nan = 0.0 / 0.0
    let m = Map.singleton nan 1
    let _ = Map.has 1.0 (ref m)

test "Map.singleton NaN traps on insert" =
    let nan = 0.0 / 0.0
    let _ = Map.singleton nan 1 |> Map.insert 2.0 2

test "Set.insert NaN traps" =
    let nan = 0.0 / 0.0
    let _ = Set.insert nan (Set.empty())

test "Set.singleton NaN traps on contains" =
    let nan = 0.0 / 0.0
    let s = Set.singleton nan
    let _ = Set.contains 1.0 (ref s)

test "Map.change NaN traps on empty map" =
    let nan = 0.0 / 0.0
    let empty: Map<f64, i64> = Map.empty()
    let _ = Map.change nan (\_ -> Maybe.None) empty

test "Map.singleton NaN traps on change" =
    let nan = 0.0 / 0.0
    let _ = Map.singleton nan 1 |> Map.change 2.0 (\prev -> prev)
"#;
    let nan_module =
        analyze(nan_source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &nan_module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 8);
            for result in &report.results {
                assert!(
                    result.failure.is_some(),
                    "{target:?} -O{optimization} {} should have trapped on NaN",
                    result.case.name
                );
            }
        }
    }
}

/// PR45: `Map.search_slice` and `Set.search_slice` monobound binary search loops are proved
/// bounds-check-free by `ranges.rs`, and `Map.change` performs single-lookup insert/update/remove
/// with zero allocations on existing `Copy` entries and works with borrowed values.
#[test]
fn map_change_and_branchless_binary_search_preserve_semantics_without_slice_traps() {
    let source = r#"export def probe_ir :: i64 -> i64
fn probe_ir key =
    let map = Map.empty() |> Map.change key (\prev -> Maybe.Some (Maybe.or 0 prev + 1))
    let set = Set.empty() |> Set.insert key
    Maybe.or 0 (Map.get key (ref map)) + (if Set.contains key (ref set) then 1 else 0)

test "Map.change inserts updates removes and allocates nothing on in-place update" =
    let bump = \prev -> Maybe.Some (Maybe.or 0 prev + 1)
    let mut map: Map<i64, i64> = Map.empty()
    map = Map.change 10 (\_ -> Maybe.None) map
    let empty_ok = Map.is_empty (ref map)
    for i in 0i64 ..< 600 do
        let k = (i * 353) % 600
        map = Map.change k bump map
    let start = Alloc.snapshot ()
    for i in 0i64 ..< 600 do
        let k = (i * 197) % 600
        map = Map.change k (\prev -> Maybe.Some (Maybe.or 0 prev + 10)) map
    let used = Alloc.since start
    let inplace_ok = used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Maybe.get (Map.get 599 (ref map)) == 11
    // No-op on missing keys (> max and interior) leaves length and invariants intact.
    map = Map.change 9999 (\_ -> Maybe.None) map
    map = Map.change (-5) (\_ -> Maybe.None) map
    let noop_ok = Map.len (ref map) == 600 && Map.invariants_hold (ref map)
    let mut set: Set<i64> = Set.empty()
    for i in 0i64 ..< 600 do
        set = Set.insert ((i * 251) % 600) set
    let set_ok = Set.len (ref set) == 600 && Set.contains 0 (ref set) && Set.contains 599 (ref set) && !(Set.contains 600 (ref set))
    Test.is_true (empty_ok && inplace_ok && noop_ok && set_ok)

test "Map.change works with owned string keys tuple values and signed zero keys" =
    let words = Map.empty() |> Map.change "tea" (\_ -> Maybe.Some (3, 30)) |> Map.change "tea" (\prev ->
        match prev with
        | Maybe.Some (c, s) -> Maybe.Some (c + 1, s + 10)
        | Maybe.None -> Maybe.None)
    let (cnt, sum) = Maybe.get (Map.get "tea" (ref words))
    let words_ok = cnt == 4 && sum == 40
    let z = Map.singleton (-0.0) 1 |> Map.change 0.0 (\prev -> Maybe.Some (Maybe.or 0 prev + 1))
    let keys = Map.keys (ref z)
    let sign_ok = Maybe.get (Map.get 0.0 (ref z)) == 2 && (1.0 / keys[0]) < 0.0
    Test.is_true (words_ok && sign_ok)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let mut checked_map_slice = false;
        let mut checked_set_slice = false;
        if let Some(pos) = ir.find("define internal fastcc ") {
            for block in ir[pos..].split("define internal fastcc ").skip(1) {
                let header = block.lines().next().unwrap_or("");
                let is_map = header.contains("@tz.fn.Map.search_slice.");
                let is_set = header.contains("@tz.fn.Set.search_slice.");
                if is_map || is_set {
                    let body = block.split("\n}\n").next().unwrap();
                    assert!(
                        !body.contains("@llvm.trap("),
                        "search_slice must have zero bounds-check traps (wasm={wasm}):\n{body}"
                    );
                    checked_map_slice |= is_map;
                    checked_set_slice |= is_set;
                }
            }
        }
        assert!(
            checked_map_slice && checked_set_slice,
            "expected both Map.search_slice and Set.search_slice in IR (wasm={wasm})"
        );
    }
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
            assert_eq!(report.results.len(), 2);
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

/// PR54: Dropping `Map` and `Set` values across the `SINGLE_LIMIT` (1,024) and multi-chunk boundaries
/// runs `Drop` in strictly ascending key order on both native and WebAssembly at `-O0` and `-O3`.
#[test]
fn ordered_containers_drop_in_ascending_key_order_across_single_limit_and_chunks() {
    let source = r#"record DropVal { key: i64, next: ref Atomic<i64>, ok: ref Atomic<i64> }

instance Drop<DropVal> {
    fn drop item =
        let expected = Atomic.fetch_add item.next 1
        if expected != item.key then Atomic.store item.ok 0
}

record DropKey { key: i64, next: ref Atomic<i64>, ok: ref Atomic<i64> }

instance Eq<DropKey> {
    fn eq a b = a.key == b.key
    fn ne a b = a.key != b.key
}

instance Ord<DropKey> {
    fn lt a b = a.key < b.key
    fn le a b = a.key <= b.key
    fn gt a b = a.key > b.key
    fn ge a b = a.key >= b.key
}

instance Drop<DropKey> {
    fn drop item =
        let expected = Atomic.fetch_add item.next 1
        if expected != item.key then Atomic.store item.ok 0
}

def build_and_drop_map :: i64 -> bool -> ref Atomic<i64> -> ref Atomic<i64> -> bool
fn build_and_drop_map count expect_single next ok =
    let mut map: Map<i64, DropVal> = Map.empty()
    for i in 0i64 ..< count do
        let k = (i * 353) % count
        map = Map.insert k (DropVal { key: k, next: next, ok: ok }) map
    let c = Map.chunk_count (ref map)
    (if expect_single then c == 1 else c >= 3) && Map.invariants_hold (ref map)

def check_map_drop_order :: i64 -> bool -> bool
fn check_map_drop_order count expect_single =
    let next = Atomic.create 0i64
    let ok = Atomic.create 1i64
    let chunks_ok = build_and_drop_map count expect_single (ref next) (ref ok)
    chunks_ok && Atomic.load (ref next) == count && Atomic.load (ref ok) == 1

def build_and_drop_set :: i64 -> bool -> ref Atomic<i64> -> ref Atomic<i64> -> bool
fn build_and_drop_set count expect_single next ok =
    let mut set: Set<DropKey> = Set.empty()
    for i in 0i64 ..< count do
        let k = (i * 353) % count
        set = Set.insert (DropKey { key: k, next: next, ok: ok }) set
    let c = Set.chunk_count (ref set)
    (if expect_single then c == 1 else c >= 3) && Set.invariants_hold (ref set)

def check_set_drop_order :: i64 -> bool -> bool
fn check_set_drop_order count expect_single =
    let next = Atomic.create 0i64
    let ok = Atomic.create 1i64
    let chunks_ok = build_and_drop_set count expect_single (ref next) (ref ok)
    chunks_ok && Atomic.load (ref next) == count && Atomic.load (ref ok) == 1

test "Map drops in ascending key order at SINGLE_LIMIT and across multiple chunks" =
    Test.is_true (check_map_drop_order 1024 true && check_map_drop_order 1100 false)

test "Set drops in ascending key order at SINGLE_LIMIT and across multiple chunks" =
    Test.is_true (check_set_drop_order 1024 true && check_set_drop_order 1100 false)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            assert_eq!(report.results.len(), 2);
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
