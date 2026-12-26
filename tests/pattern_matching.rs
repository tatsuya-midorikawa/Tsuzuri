use std::collections::BTreeMap;
use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, llvm};

fn extract_function<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let marker = format!(" {symbol}(");
    let body = ir
        .split(&marker)
        .nth(1)
        .unwrap_or_else(|| panic!("missing function {symbol} in IR"))
        .split_once("{\n")
        .unwrap()
        .1;
    body.split("\n}\n").next().unwrap()
}

fn run_native_and_wasm(source: &str, expected_tests: usize) {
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
            .unwrap_or_else(|error| {
                panic!(
                    "{target:?} -O{optimization} {}: {}",
                    error.code, error.message
                )
            });
            assert_eq!(report.results.len(), expected_tests);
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

#[test]
fn utf8_literal_match_lowers_to_length_switch_and_word_trie_across_all_lengths() {
    let source = r#"
def route_short :: ref utf8string -> i64
fn route_short path =
    match path with
    | u8"" -> 0
    | u8"a" -> 1
    | u8"ab" -> 2
    | u8"GET" -> 3
    | u8"PUT" -> 4
    | u8"POST" -> 5
    | u8"HEAD" -> 6
    | u8"/echo" -> 7
    | u8"/ping" -> 8
    | u8"123456" -> 9
    | u8"1234567" -> 10
    | u8"/catalog" -> 11
    | u8"/metrics" -> 12
    | u8"/profile" -> 13
    | u8"123456789" -> 14
    | u8"/plaintext" -> 15
    | u8"/api/v1/aa" -> 16
    | u8"/api/v1/ab" -> 17
    | u8"/api/v1/bb" -> 18
    | u8"0123456789abcde" -> 19
    | u8"0123456789abcdef" -> 20
    | u8"0123456789abcdef0" -> 21
    | u8"0123456789abcdef0123456789abcde" -> 22
    | u8"0123456789abcdef0123456789abcdef" -> 23
    | _ -> -1

def route_long :: ref utf8string -> i64
fn route_long path =
    match path with
    | u8"0123456789abcdef0123456789abcdef0" -> 33
    | u8"0123456789abcdef0123456789abcdef1" -> 34
    | _ -> -1

test "all lengths 0..=33 match and single-byte mismatches miss" =
    Test.is_true (route_short (ref u8"") == 0)
    Test.is_true (route_short (ref u8"a") == 1)
    Test.is_true (route_short (ref u8"b") == -1)
    Test.is_true (route_short (ref u8"ab") == 2)
    Test.is_true (route_short (ref u8"xb") == -1)
    Test.is_true (route_short (ref u8"ax") == -1)
    Test.is_true (route_short (ref u8"GET") == 3)
    Test.is_true (route_short (ref u8"PUT") == 4)
    Test.is_true (route_short (ref u8"XET") == -1)
    Test.is_true (route_short (ref u8"GXT") == -1)
    Test.is_true (route_short (ref u8"GEX") == -1)
    Test.is_true (route_short (ref u8"POST") == 5)
    Test.is_true (route_short (ref u8"HEAD") == 6)
    Test.is_true (route_short (ref u8"POSX") == -1)
    Test.is_true (route_short (ref u8"/echo") == 7)
    Test.is_true (route_short (ref u8"/ping") == 8)
    Test.is_true (route_short (ref u8"Xecho") == -1)
    Test.is_true (route_short (ref u8"/eXho") == -1)
    Test.is_true (route_short (ref u8"/echX") == -1)
    Test.is_true (route_short (ref u8"123456") == 9)
    Test.is_true (route_short (ref u8"12345X") == -1)
    Test.is_true (route_short (ref u8"1234567") == 10)
    Test.is_true (route_short (ref u8"123X567") == -1)
    Test.is_true (route_short (ref u8"123456X") == -1)
    Test.is_true (route_short (ref u8"/catalog") == 11)
    Test.is_true (route_short (ref u8"/metrics") == 12)
    Test.is_true (route_short (ref u8"/profile") == 13)
    Test.is_true (route_short (ref u8"/cataloX") == -1)
    Test.is_true (route_short (ref u8"123456789") == 14)
    Test.is_true (route_short (ref u8"X23456789") == -1)
    Test.is_true (route_short (ref u8"1234X6789") == -1)
    Test.is_true (route_short (ref u8"12345678X") == -1)
    Test.is_true (route_short (ref u8"/plaintext") == 15)
    Test.is_true (route_short (ref u8"Xplaintext") == -1)
    Test.is_true (route_short (ref u8"/plaiXtext") == -1)
    Test.is_true (route_short (ref u8"/plaintexX") == -1)
    Test.is_true (route_short (ref u8"/api/v1/aa") == 16)
    Test.is_true (route_short (ref u8"/api/v1/ab") == 17)
    Test.is_true (route_short (ref u8"/api/v1/bb") == 18)
    Test.is_true (route_short (ref u8"/api/v1/ba") == -1)
    Test.is_true (route_short (ref u8"/api/v2/aa") == -1)
    Test.is_true (route_short (ref u8"0123456789abcde") == 19)
    Test.is_true (route_short (ref u8"0123456789abcdX") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdef") == 20)
    Test.is_true (route_short (ref u8"0123456789abcdeX") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdef0") == 21)
    Test.is_true (route_short (ref u8"X123456789abcdef0") == -1)
    Test.is_true (route_short (ref u8"01234567X9abcdef0") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdefX") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdef0123456789abcde") == 22)
    Test.is_true (route_short (ref u8"0123456789abcdef0123456789abcdX") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdef0123456789abcdef") == 23)
    Test.is_true (route_short (ref u8"X123456789abcdef0123456789abcdef") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdefX123456789abcdef") == -1)
    Test.is_true (route_short (ref u8"0123456789abcdef0123456789abcdeX") == -1)
    Test.is_true (route_long (ref u8"0123456789abcdef0123456789abcdef0") == 33)
    Test.is_true (route_long (ref u8"0123456789abcdef0123456789abcdef1") == 34)
    Test.is_true (route_long (ref u8"0123456789abcdef0123456789abcdef2") == -1)
    Test.is_true (route_long (ref u8"X123456789abcdef0123456789abcdef0") == -1)
    Test.is_true (route_long (ref u8"0123456789abcdefX123456789abcdef0") == -1)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "IR must be deterministic (wasm={wasm})"
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        let short_fn = extract_function(&ir, "@tz.fn.Main.route_short");
        assert!(short_fn.contains("switch i64 "), "{short_fn}");
        assert!(short_fn.contains("load i64, ptr "), "{short_fn}");
        assert!(short_fn.contains(", align 1"), "{short_fn}");
        assert!(
            !short_fn.contains("@tz.utf8string.equal") && !short_fn.contains("@memcmp"),
            "<= 32B literals must lower without calls:\n{short_fn}"
        );
        let long_fn = extract_function(&ir, "@tz.fn.Main.route_long");
        assert!(long_fn.contains("switch i64 "), "{long_fn}");
        if wasm {
            assert!(!long_fn.contains("@memcmp"), "{long_fn}");
        }
    }
    // Single 33B literal (all 33 bytes unverified) uses @memcmp on native and @tz.utf8string.equal on WASM.
    let single_long = r#"
def only_33 :: ref utf8string -> i64
fn only_33 s =
    match s with
    | u8"0123456789abcdef0123456789abcdef0" -> 1
    | _ -> 0
"#;
    let long_mod = analyze(single_long).unwrap();
    let native_long = llvm::emit_target(&long_mod, llvm::Entry::Library, false).unwrap();
    let native_body = extract_function(&native_long, "@tz.fn.Main.only_33");
    assert!(native_body.contains("call i32 @memcmp("), "{native_body}");
    let wasm_long = llvm::emit_target(&long_mod, llvm::Entry::Library, true).unwrap();
    let wasm_body = extract_function(&wasm_long, "@tz.fn.Main.only_33");
    assert!(
        wasm_body.contains("call i1 @tz.utf8string.equal("),
        "{wasm_body}"
    );
    assert!(!wasm_body.contains("@memcmp"), "{wasm_body}");

    run_native_and_wasm(source, 1);
}

#[test]
fn byte_array_and_slice_match_lowers_to_length_switch_and_word_trie() {
    let source = r#"
def classify_slice :: ref [ubyte] -> i64
fn classify_slice data =
    match data with
    | [] -> 0
    | [47ubyte] -> 1
    | [71ubyte, 69ubyte, 84ubyte] -> 2
    | [80ubyte, 85ubyte, 84ubyte] -> 3
    | [80ubyte, 79ubyte, 83ubyte, 84ubyte] -> 4
    | [72ubyte, 69ubyte, 65ubyte, 68ubyte] -> 5
    | [47ubyte, 101ubyte, 99ubyte, 104ubyte, 111ubyte] -> 6
    | [47ubyte, 99ubyte, 97ubyte, 116ubyte, 97ubyte, 108ubyte, 111ubyte, 103ubyte] -> 7
    | [47ubyte, 109ubyte, 101ubyte, 116ubyte, 114ubyte, 105ubyte, 99ubyte, 115ubyte] -> 8
    | [47ubyte, 112ubyte, 108ubyte, 97ubyte, 105ubyte, 110ubyte, 116ubyte, 101ubyte, 120ubyte, 116ubyte] -> 9
    | [65ubyte, 66ubyte | 67ubyte] -> 10
    | _ -> -1

def classify_owned :: [ubyte] -> i64
fn classify_owned data =
    match data with
    | [71ubyte, 69ubyte, 84ubyte] as whole -> whole.length + 100
    | [80ubyte, 79ubyte, 83ubyte, 84ubyte] -> 200
    | _ -> -1

test "byte arrays and ref [ubyte] slices dispatch through word trie" =
    let empty: [ubyte] = []
    let slash: [ubyte] = [47]
    let get_b: [ubyte] = [71, 69, 84]
    let put_b: [ubyte] = [80, 85, 84]
    let bad3: [ubyte] = [71, 69, 85]
    let post_b: [ubyte] = [80, 79, 83, 84]
    let head_b: [ubyte] = [72, 69, 65, 68]
    let echo_b: [ubyte] = [47, 101, 99, 104, 111]
    let cat_b: [ubyte] = [47, 99, 97, 116, 97, 108, 111, 103]
    let met_b: [ubyte] = [47, 109, 101, 116, 114, 105, 99, 115]
    let plain_b: [ubyte] = [47, 112, 108, 97, 105, 110, 116, 101, 120, 116]
    let plain_bad: [ubyte] = [47, 112, 108, 97, 105, 110, 116, 101, 120, 115]
    let ab: [ubyte] = [65, 66]
    let ac: [ubyte] = [65, 67]
    let ad: [ubyte] = [65, 68]
    Test.is_true (classify_slice (ref empty) == 0)
    Test.is_true (classify_slice (ref slash) == 1)
    Test.is_true (classify_slice (ref get_b) == 2)
    Test.is_true (classify_slice (ref put_b) == 3)
    Test.is_true (classify_slice (ref bad3) == -1)
    Test.is_true (classify_slice (ref post_b) == 4)
    Test.is_true (classify_slice (ref head_b) == 5)
    Test.is_true (classify_slice (ref echo_b) == 6)
    Test.is_true (classify_slice (ref cat_b) == 7)
    Test.is_true (classify_slice (ref met_b) == 8)
    Test.is_true (classify_slice (ref plain_b) == 9)
    Test.is_true (classify_slice (ref plain_bad) == -1)
    Test.is_true (classify_slice (ref ab) == 10)
    Test.is_true (classify_slice (ref ac) == 10)
    Test.is_true (classify_slice (ref ad) == -1)
    Test.is_true (classify_owned [71ubyte, 69ubyte, 84ubyte] == 103)
    Test.is_true (classify_owned [80ubyte, 79ubyte, 83ubyte, 84ubyte] == 200)
    Test.is_true (classify_owned [1ubyte, 2ubyte] == -1)
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let body = extract_function(&ir, "@tz.fn.Main.classify_slice");
        assert!(body.contains("switch i64 "), "{body}");
        assert!(body.contains("load i64, ptr "), "{body}");
        assert!(body.contains(", align 1"), "{body}");
        assert!(!body.contains("@memcmp"), "{body}");
        assert!(!body.contains("@tz.utf8string.equal"), "{body}");
    }
    run_native_and_wasm(source, 1);
}

#[test]
fn guard_order_duplicate_priority_or_patterns_and_mutation_preserve_semantics() {
    let source = r#"
def bump :: ref mut i64 -> bool -> bool
fn bump hits flag =
    deref hits = deref hits + 1
    flag

def test_guards :: ref utf8string -> bool -> bool -> (i64 * i64)
fn test_guards text allow1 allow2 =
    let mut hits = 0
    let result =
        match text with
        | u8"GET" | u8"HEAD" -> 10
        | u8"POST" when bump (ref mut hits) allow1 -> 20
        | u8"POST" when bump (ref mut hits) allow2 -> 21
        | u8"POST" -> 22
        | u8"PUT" -> 30
        | u8"PUT" -> 31
        | x when bump (ref mut hits) (x.length == 5) -> 40
        | u8"PATCH" -> 50
        | u8"DELETE" -> 60
        | _ -> 99
    (result, hits)

def test_as_binding_and_guarded_or :: utf8string -> bool -> i64
fn test_as_binding_and_guarded_or s allow =
    let mut hits = 0
    let result =
        match s with
        | (u8"GET" | u8"HEAD") as m when bump (ref mut hits) (allow && m.length == 3) -> m.length + 100
        | u8"GET" as owned -> owned.length + 200
        | u8"HEAD" -> 300
        | _ -> 400
    result + hits * 1000

def tail_dispatch :: ref utf8string -> i64
fn tail_dispatch s =
    match s with
    | u8"alpha" -> 1
    | u8"beta" -> 2
    | u8"gamma" -> 3
    | _ -> 0

test "guards, duplicates, OR patterns, wildcard guards, and tail matches" =
    Test.is_true (test_guards (ref u8"GET") false false == (10, 0))
    Test.is_true (test_guards (ref u8"HEAD") false false == (10, 0))
    Test.is_true (test_guards (ref u8"POST") true true == (20, 1))
    Test.is_true (test_guards (ref u8"POST") false true == (21, 2))
    Test.is_true (test_guards (ref u8"POST") false false == (22, 2))
    Test.is_true (test_guards (ref u8"PUT") false false == (30, 0))
    Test.is_true (test_guards (ref u8"PATCH") false false == (40, 1))
    Test.is_true (test_guards (ref u8"DELETE") false false == (60, 1))
    Test.is_true (test_guards (ref u8"OTHER") false false == (40, 1))
    Test.is_true (test_guards (ref u8"NOPE") false false == (99, 1))
    Test.is_true (test_as_binding_and_guarded_or u8"GET" true == 1103)
    Test.is_true (test_as_binding_and_guarded_or u8"GET" false == 1203)
    Test.is_true (test_as_binding_and_guarded_or u8"HEAD" true == 1300)
    Test.is_true (test_as_binding_and_guarded_or u8"OTHER" true == 400)
    Test.is_true (tail_dispatch (ref u8"alpha") == 1)
    Test.is_true (tail_dispatch (ref u8"beta") == 2)
    Test.is_true (tail_dispatch (ref u8"gamma") == 3)
    Test.is_true (tail_dispatch (ref u8"delta") == 0)
"#;
    let module = analyze(source).unwrap();
    // Duplicate `u8"PUT"` must still produce W1003.
    assert!(
        module.warnings.iter().any(|w| w.code == "W1003"),
        "{:?}",
        module.warnings
    );
    run_native_and_wasm(source, 1);
}

#[test]
fn sequence_match_never_overreads_past_matched_length() {
    // Emit a match with one literal of every length 0..=32 and statically verify every load
    // inside each length case has `offset + width <= length`.
    let mut arms = String::new();
    for len in 0..=32 {
        let lit: String = (0..len)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        arms.push_str(&format!("    | u8\"{lit}\" -> {len}\n"));
    }
    let source = format!(
        "def exact :: ref utf8string -> i64\nfn exact s =\n    match s with\n{arms}    | _ -> -1\n"
    );
    let module = analyze(&source).unwrap();
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    let body = extract_function(&ir, "@tz.fn.Main.exact");

    // Parse length switch cases: `i64 <len>, label %<block>`.
    let mut len_blocks: BTreeMap<String, usize> = BTreeMap::new();
    let mut in_switch = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("switch i64 ") {
            in_switch = true;
            continue;
        }
        if in_switch {
            if trimmed == "]" {
                break;
            }
            let (lhs, rhs) = trimmed.split_once(", label %").unwrap();
            let len: usize = lhs.strip_prefix("i64 ").unwrap().parse().unwrap();
            len_blocks.insert(rhs.to_owned(), len);
        }
    }
    assert_eq!(len_blocks.len(), 33, "{body}");

    // Parse each block and check every load offset + width <= block's exact length.
    let mut current_block: Option<String> = None;
    let mut gep_offsets: BTreeMap<String, usize> = BTreeMap::new();
    let mut checked_loads = 0usize;
    for line in body.lines() {
        if let Some(label) = line.strip_suffix(':') {
            current_block = Some(label.to_owned());
            gep_offsets.clear();
            continue;
        }
        let Some(block) = &current_block else {
            continue;
        };
        let Some(&len) = len_blocks.get(block) else {
            continue;
        };
        let trimmed = line.trim();
        if let Some((reg, rhs)) = trimmed.split_once(" = getelementptr inbounds i8, ptr ") {
            let offset: usize = rhs.rsplit_once(", i64 ").unwrap().1.parse().unwrap();
            gep_offsets.insert(reg.to_owned(), offset);
        } else if let Some((_, rhs)) = trimmed.split_once(" = load ") {
            let (ty, rest) = rhs.split_once(", ptr ").unwrap();
            let width = match ty {
                "i8" => 1,
                "i16" => 2,
                "i32" => 4,
                "i64" => 8,
                other => panic!("unexpected load type {other} in {block}"),
            };
            let ptr = rest.split(',').next().unwrap();
            let offset = gep_offsets.get(ptr).copied().unwrap_or(0);
            assert!(
                offset + width <= len,
                "over-read in block {block} (len={len}): load {ty} at offset {offset}"
            );
            checked_loads += 1;
        }
    }
    assert!(checked_loads >= 32, "expected loads across lengths 1..=32");
}

#[test]
fn pr56_readonly_copy_payload_views_zero_alloc_ir_and_runtime_safety() {
    let ir_source = r#"
record Pair { a: [ubyte], b: [ubyte] }
record Big { f0: i64, f1: i64, f2: i64, f3: i64, f4: i64, f5: i64 }
union U = | A of [i64] | B of Pair | C of [i64] | D of Big
union Inner = | Leaf of [i64] | Empty
union Outer = | Wrap of Inner | Nothing

def helper_len :: ref [ubyte] -> i64 = \xs -> xs.length

def inspect_u :: ref U -> i64 = \u ->
    match u with
    | A xs | C xs -> xs.length + xs[0]
    | B p -> p.a.length + (p.b[0] as i64) + helper_len (ref p.a)
    | D big -> big.f0 + big.f5

def inspect_nested :: ref Outer -> i64 = \o ->
    match o with
    | Wrap (Leaf xs) -> xs[0] + xs.length
    | _ -> 0

def inspect_let_rec :: ref U -> i64 = \u ->
    match u with
    | B p ->
        let rec go = \i acc ->
            if i >= p.a.length then acc
            else go (i + 1) (acc + (p.a[i] as i64))
        go 0 0
    | _ -> 0

def inspect_disjoint_pair :: own (string * [i64]) -> i64 = \pair ->
    match pair with
    | (s, xs) -> s.length + xs[0] + xs.length
"#;
    let module = analyze(ir_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(
        tsuzuri::copies::warnings(&module).is_empty(),
        "unexpected copy warnings: {:?}",
        tsuzuri::copies::warnings(&module)
    );
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for fn_name in [
            "@tz.fn.Main.inspect_u",
            "@tz.fn.Main.inspect_nested",
            "@tz.fn.Main.inspect_disjoint_pair",
        ] {
            let body = extract_function(&ir, fn_name);
            assert!(
                !body.contains("@tz.alloc"),
                "wasm={wasm} {fn_name} should emit 0 @tz.alloc:\n{body}"
            );
            if fn_name != "@tz.fn.Main.inspect_disjoint_pair" {
                assert!(
                    !body.contains("@tsuzuri_small_free") && !body.contains("@tz.free"),
                    "wasm={wasm} {fn_name} should emit 0 frees:\n{body}"
                );
            }
        }
        // `inspect_let_rec` views `p` (`Pair`) in place with zero payload clones on all hosts.
        // On native Windows (`self.staying` empty), the `let rec go` closure environment itself
        // uses `@tz.alloc` + `@tz.closure.drop`, while `p` still never allocates or clones.
        let body_rec = extract_function(&ir, "@tz.fn.Main.inspect_let_rec");
        assert!(
            !body_rec.contains("alloca %tz.record.Main.Pair"),
            "wasm={wasm} inspect_let_rec should view Pair in place:\n{body_rec}"
        );
        assert!(
            !body_rec.contains("@tsuzuri_small_free")
                && !body_rec.contains("@tz.free")
                && !body_rec.contains("@llvm.memcpy"),
            "wasm={wasm} inspect_let_rec should emit 0 payload clones/frees:\n{body_rec}"
        );
        if wasm || !cfg!(windows) {
            assert!(
                !body_rec.contains("@tz.alloc"),
                "wasm={wasm} @tz.fn.Main.inspect_let_rec should emit 0 @tz.alloc:\n{body_rec}"
            );
        }
        // Large non-drop Copy record (> 32B) in `D big` must stay an in-place view (no `alloca %tz.record.Main.Big`).
        let body_u = extract_function(&ir, "@tz.fn.Main.inspect_u");
        assert!(
            !body_u.contains("alloca %tz.record.Main.Big"),
            "wasm={wasm} large Copy record should not be copied to a local slot:\n{body_u}"
        );
    }

    let runtime_source = r#"
record Pair { a: [ubyte], b: [ubyte] }
record Big { f0: i64, f1: i64, f2: i64, f3: i64, f4: i64, f5: i64 }
union U = | A of [i64] | B of Pair | C of [i64] | D of Big
union Inner = | Leaf of [i64] | Empty
union Outer = | Wrap of Inner | Nothing

def make_union :: unit -> U = \() -> U.A [11, 22, 33]
def mutate_u :: ref mut U -> unit = \u -> deref u = U.A [99, 100]
def take_own :: own [i64] -> i64 = \xs -> xs[0] + xs.length

def return_payload :: ref U -> [i64] = \u ->
    match u with
    | A xs -> xs
    | _ -> []

test "pr56 shared readonly views and nested or-patterns" =
    let u1 = U.A [10, 20, 30]
    let u2 = U.B (Pair { a: [1uy, 2uy, 3uy], b: [4uy, 5uy] })
    let u3 = U.C [7, 8]
    let u4 = U.D (Big { f0: 100, f1: 2, f2: 3, f3: 4, f4: 5, f5: 23 })
    let r1 = match ref u1 with | A xs | C xs -> xs[0] + xs.length | _ -> 0
    let r2 = match ref u2 with | B p -> p.a.length + (p.b[1] as i64) | _ -> 0
    let r3 = match ref u3 with | A xs | C xs -> xs[1] + xs.length | _ -> 0
    let r4 = match ref u4 with | D b -> b.f0 + b.f5 | _ -> 0
    let o = Outer.Wrap (Inner.Leaf [41, 42])
    let r5 = match ref o with | Wrap (Leaf xs) -> xs[0] + xs[1] | _ -> 0
    Test.is_true (r1 == 13)
    Test.is_true (r2 == 8)
    Test.is_true (r3 == 10)
    Test.is_true (r4 == 123)
    Test.is_true (r5 == 83)

test "pr56 mutable scrutinee overwrite falls back to snapshot copy" =
    let mut u = U.A [1, 2, 3]
    let direct = match u with
        | U.A xs ->
            u = U.A [9]
            xs[0]
        | _ -> -1
    Test.is_true (direct == 1)
    let mut u2 = U.A [4, 5, 6]
    let via_call = match u2 with
        | U.A xs ->
            mutate_u (ref mut u2)
            xs[0]
        | _ -> -1
    Test.is_true (via_call == 4)
    let mut u3 = U.A [7, 8, 9]
    let r = ref u3
    let via_ref_alias = match deref r with
        | U.A xs ->
            u3 = U.A [99]
            xs[0]
        | _ -> -1
    Test.is_true (via_ref_alias == 7)
    let mut big_u = U.D (Big { f0: 55, f1: 1, f2: 2, f3: 3, f4: 4, f5: 66 })
    let via_big = match big_u with
        | U.D b ->
            big_u = U.D (Big { f0: 0, f1: 0, f2: 0, f3: 0, f4: 0, f5: 0 })
            b.f0 + b.f5
        | _ -> -1
    Test.is_true (via_big == 121)

test "pr56 escaping owning use and temporary rvalue scrutinee" =
    let u = U.A [10, 20, 30]
    let escaped = return_payload (ref u)
    let modified = Array.__set 0 77 escaped
    let original = match ref u with | U.A xs -> xs[0] | _ -> -1
    Test.is_true (modified[0] == 77)
    Test.is_true (original == 10)
    let owned_sum = match ref u with | U.A xs -> take_own xs | _ -> -1
    Test.is_true (owned_sum == 13)
    let temp_val = match make_union () with | U.A xs -> xs[0] + xs[2] + xs.length | _ -> -1
    Test.is_true (temp_val == 47)

test "pr56 overlapping non-copy as-pattern binding snapshots payload before moving whole" =
    let make_res = \n ->
        if n >= 0 then Result.Ok (new [i64](3, \i -> (i + 1) * n))
        else Result.Error "negative"
    let rvalue_sum = match make_res 5 with
        | Result.Ok xs as whole ->
            xs[0] + (match whole with | Result.Ok ys -> ys[2] * 10 | Result.Error _ -> 0)
        | Result.Error e -> e.length
    Test.is_true (rvalue_sum == 155)
    let local_res = make_res 4
    let local_sum = match local_res with
        | Result.Ok xs as whole ->
            xs[1] + (match whole with | Result.Ok ys -> ys[2] * 10 | Result.Error _ -> 0)
        | Result.Error e -> e.length
    Test.is_true (local_sum == 128)
"#;
    run_native_and_wasm(runtime_source, 4);
}

#[test]
fn pr97_nested_or_patterns_merge_states_and_preserve_ref_mut_semantics() {
    let mut read_body = String::new();
    let mut read_vals = Vec::new();
    let mut read_sum = Vec::new();
    let mut cont_body = String::new();
    let mut try_head = String::new();
    let mut try_tail = String::new();
    let mut when_head = String::new();
    let mut when_tail = String::new();
    let ctors = ['A', 'B', 'C', 'D'];
    for i in 0..20 {
        read_body.push_str(&format!(
            "    let A n{i} | B n{i} | C n{i} | D n{i} = ts[{i}] else return {i}\n"
        ));
        cont_body.push_str(&format!(
            "        let A n{i} | B n{i} | C n{i} | D n{i} = ts[{i}] else continue\n"
        ));
        read_vals.push(format!("{} {}", ctors[i % 4], i + 1));
        read_sum.push(format!("n{i}"));
        let indent = "    ".repeat(i + 1);
        let try_indent = "    ".repeat(i + 2);
        try_head.push_str(&format!(
            "{try_indent}match ts[{i}] with\n{try_indent}| A n{i} | B n{i} ->\n{try_indent}    let _ = @checked (n{i} + 1i64)\n"
        ));
        try_tail = format!("{try_indent}| _ -> 0\n{try_tail}");
        when_head.push_str(&format!(
            "{indent}match ts[{i}] with\n{indent}| A n{i} | B n{i} when "
        ));
        let (hit, miss) = if i == 0 {
            ("1", "0")
        } else {
            ("true", "false")
        };
        if i == 19 {
            when_head.push_str(&format!("n{i} >= 0 -> {hit}\n"));
        } else {
            when_head.push_str("(\n");
        }
        if i < 19 {
            when_tail = format!("{indent}    ) -> {hit}\n{indent}| _ -> {miss}\n{when_tail}");
        } else {
            when_tail = format!("{indent}| _ -> {miss}\n{when_tail}");
        }
    }
    let read_vals = read_vals.join(", ");
    let read_sum = read_sum.join(" + ");
    let try_sum_indent = "    ".repeat(22);
    let runtime_source = format!(
        r#"union Token = A of i64 | B of i64 | C of i64 | D of i64 | End
union Tree = Leaf of i64 | One of Tree | Left of (Tree * Tree) | Right of (Tree * Tree)

def read20 :: ref [Token] -> i64 = \ts ->
{read_body}    {read_sum}

def cont20 :: ref [Token] -> i64 = \ts ->
    let mut acc = 0
    for _ in 0..0 do
{cont_body}        acc = {read_sum}
    acc

def try20 :: ref [Token] -> i64 = \ts ->
    let outcome =
        try
{try_head}{try_sum_indent}{read_sum}
{try_tail}        with
        | e is OverflowException -> e
    match outcome with
    | Result.Ok v -> v
    | Result.Error _ -> -1

def when20 :: ref [Token] -> i64 = \ts ->
{when_head}{when_tail}

def set :: ref mut Tree -> i64 = \t ->
    deref t = Leaf 5
    1

def same :: ref mut Tree -> i64 = \t ->
    match t with
    | Left (x, _) | Right (x, _) ->
        deref x = Leaf 7
        set x
    | _ -> 0

def inside :: ref mut Tree -> i64 = \t ->
    match t with
    | One x | Left (x, _) ->
        deref x = Leaf 7
        set x
    | _ -> 0

def swapped :: ref mut Tree -> i64 = \t ->
    match t with
    | Left (x, y) | Right (y, x) ->
        let z = ref mut (deref x)
        deref y = Leaf 7
        set z
    | _ -> 0

test "pr97 20-deep or-patterns accept and compute" =
    let ts = [{read_vals}]
    Test.is_true (read20 (ref ts) == 210)
    Test.is_true (cont20 (ref ts) == 210)
    let ab = [A 1, B 2, A 3, B 4, A 5, B 6, A 7, B 8, A 9, B 10, A 11, B 12, A 13, B 14, A 15, B 16, A 17, B 18, A 19, B 20]
    Test.is_true (try20 (ref ab) == 210)
    Test.is_true (when20 (ref ab) == 1)

test "pr97 same inside swapped ref mut or-patterns" =
    let mut a = Left (Leaf 1, Leaf 2)
    let mut b = One (Leaf 1)
    let mut c = Right (Leaf 1, Leaf 2)
    Test.is_true (same (ref mut a) == 1)
    Test.is_true (inside (ref mut b) == 1)
    Test.is_true (swapped (ref mut c) == 1)
    match (a, b, c) with
    | (Left (Leaf p, _), One (Leaf q), Right (Leaf r, Leaf s)) ->
        Test.is_true (p == 5 && q == 5 && r == 7 && s == 5)
    | _ -> Test.is_true false
"#
    );
    run_native_and_wasm(&runtime_source, 2);
}

#[test]
fn ga80_nested_negative_literals_and_active_pattern_arguments() {
    let source = r#"
const MAX: i64 = 4
union Wrap = Empty | Full of i64
record P { dx: i64 }
record Cfg { divisor: i64 }
record Point { dx: i64, dy: i64 }

def (|Wrapped|_|) :: i64 -> Maybe<Wrap> = \n -> if n == 0 then Maybe.None else Maybe.Some (Full n)
def (|Divisible|_|) :: i64 -> i64 -> bool = \divisor n -> n % divisor == 0
def (|Between|_|) :: i64 -> i64 -> i64 -> bool = \lo hi n -> lo <= n && n <= hi
def (|Within|_|) :: (i64 * i64) -> i64 -> bool = \bounds n ->
    match bounds with
    | (lo, hi) -> lo <= n && n <= hi
def (|Sums|_|) :: Maybe<(i64 * i64)> -> i64 -> bool = \key n ->
    match key with
    | Maybe.Some (a, b) -> a + b == n
    | Maybe.None -> false
def (|Near|_|) :: Maybe<i64> -> i64 -> bool = \m n ->
    match m with
    | Some k -> n == k
    | None -> false
def (|Has|_|) :: ref [i64] -> i64 -> bool = \xs n -> Array.contains n xs
def (|InSet|_|) :: ref [i64] -> i64 -> bool = \set value -> Array.contains value set
def (|InList|_|) :: ref [|i64|] -> i64 -> bool = \set value -> List.contains value set
def (|By|_|) :: ref Cfg -> i64 -> bool = \cfg value -> value % cfg.divisor == 0
def (|Digits|_|) :: i64 -> i64 -> Maybe<[i64]> = \base value ->
    if value < base * base then Some [value / base, value % base] else None
def (|Moved|_|) :: i64 -> i64 -> Maybe<Point> = \by value ->
    if value > by then Some (Point { dx: value - by, dy: by }) else None

def nested_pair :: ((i64 * i64) * bool) -> i64 = \v -> match v with | ((_, -1), _) -> 1 | _ -> 0
def payload_pair :: (Maybe<(i64 * i64)> * bool) -> i64 = \v -> match v with | (Maybe.Some (1, -1), true) -> 1 | _ -> 0
def group_or :: i64 -> i64 = \v -> match v with | (1 | -1) -> 1 | _ -> 0
def group_case :: Wrap -> i64 = \v -> match v with | (Full -1) -> 1 | _ -> 0
def payload_case :: Maybe<Wrap> -> i64 = \v -> match v with | Maybe.Some (Full -1) -> 1 | _ -> 0
def recog_case :: i64 -> i64 = \v -> match v with | Wrapped (Full -1) -> 1 | _ -> 0
def some_some_neg :: Maybe<Maybe<i64>> -> i64 = \v -> match v with | Some (Some (-1)) -> 1 | _ -> 0
def some_pair_neg :: Maybe<(i64 * i64)> -> i64 = \v -> match v with | Some ((-1, 1)) -> 1 | _ -> 0
def some_rec_eq :: Maybe<P> -> i64 = \v -> match v with | Some (P { dx = -1 }) -> 1 | _ -> 0

def plus :: i64 -> i64 -> i64 = \d v -> match v with | Divisible (d + 1) -> 1 | _ -> 0
def minus :: i64 -> i64 -> i64 = \d v -> match v with | Divisible (d - 1) -> 1 | _ -> 0
def negative :: i64 -> i64 = \v -> match v with | Divisible (-1) -> 1 | _ -> 0
def negative_plus :: i64 -> i64 -> i64 = \n v -> match v with | Divisible (-1 + n) -> 1 | _ -> 0
def two_arguments :: i64 -> i64 -> i64 -> i64 = \lo hi v -> match v with | Between (lo - 1) (hi + 1) -> 1 | _ -> 0
def constant :: i64 -> i64 = \v -> match v with | Divisible (MAX - 1) -> 1 | _ -> 0
def constant_tight :: i64 -> i64 = \v -> match v with | Divisible (MAX -1) -> 1 | _ -> 0
def bit_or :: i64 -> i64 = \v -> match v with | Divisible (1 | -1) -> 1 | _ -> 0
def constructor :: i64 -> i64 = \v -> match v with | Sums (Maybe.Some (1, -1)) -> 1 | _ -> 0
def tuple_element :: i64 -> i64 -> i64 = \lo v -> match v with | Within (lo, (MAX - 1)) -> 1 | _ -> 0
def nested_tuple :: i64 -> i64 -> i64 = \lo v -> match v with | Within ((lo, -1)) -> 1 | _ -> 0

def preserved_args :: i64 -> ref [i64] -> i64 -> i64 = \k xs v ->
    match v with
    | Divisible (k & -2 as i64) -> 1
    | Divisible ((k + 1) as i64) -> 2
    | Divisible ((k + 1) | 3) -> 3
    | Divisible (xs[(k + 1)]) -> 4
    | Near (Some (k + 1)) -> 5
    | Near (Some (-1)) -> 6
    | Near (Some xs[(k + 1)]) -> 7
    | Has ([-1, k]) -> 8
    | Has ([(k + 1), 2]) -> 9
    | _ -> 0

def array_arg :: i64 -> i64 = \n -> match n with | InSet [12, 13] -> 1 | _ -> 0
def empty_arg :: i64 -> i64 = \n -> match n with | InSet [] -> 1 | _ -> 0
def list_arg :: i64 -> i64 = \n -> match n with | InList [|12, 13|] -> 1 | _ -> 0
def rec_arg :: i64 -> i64 = \n -> match n with | By Cfg { divisor: 4 } -> 1 | _ -> 0
def dynamic_array :: i64 -> i64 -> i64 = \d n ->
    match n with
    | InSet [d, 20] -> 1
    | InSet [d - 1, d + 1] -> 2
    | _ -> 0

def case_shadow :: Maybe<[i64]> -> i64 -> i64 = \m b ->
    match m with
    | Some [1, b] -> b
    | Some [2] | Some [3] -> -b
    | Some [4, n] & Some [_, 5] -> n
    | Some [6] as whole when Maybe.is_some whole -> 6
    | _ -> 0

def payload_shadow :: i64 -> i64 = \n ->
    match n with
    | Digits 10 [4, low] -> low
    | Moved 100 Point { dx: 1, dy } -> dy
    | _ -> -1

test "ga80 negative literal patterns" =
    Test.is_true (nested_pair ((7, -1), true) == 1 && nested_pair ((7, 1), true) == 0)
    Test.is_true (payload_pair (Maybe.Some (1, -1), true) == 1 && payload_pair (Maybe.Some (1, 1), true) == 0)
    Test.is_true (group_or (-1) == 1 && group_or 1 == 1 && group_or 2 == 0)
    Test.is_true (group_case (Full (-1)) == 1 && group_case (Full 1) == 0)
    Test.is_true (payload_case (Maybe.Some (Full (-1))) == 1 && payload_case (Maybe.Some (Full 1)) == 0)
    Test.is_true (recog_case (-1) == 1 && recog_case 1 == 0)
    Test.is_true (some_some_neg (Some (Some (-1))) == 1 && some_some_neg (Some (Some 1)) == 0)
    Test.is_true (some_pair_neg (Some (-1, 1)) == 1 && some_pair_neg (Some (1, 1)) == 0)
    Test.is_true (some_rec_eq (Some (P { dx: -1 })) == 1 && some_rec_eq (Some (P { dx: 1 })) == 0)

test "ga80 preserved and unparenthesized active pattern arguments" =
    Test.is_true (plus 2 9 == 1 && minus 4 9 == 1 && negative 9 == 1 && negative_plus 4 9 == 1)
    Test.is_true (two_arguments 1 5 6 == 1 && constant 9 == 1 && constant_tight 9 == 1)
    Test.is_true (bit_or 9 == 1 && constructor 0 == 1 && tuple_element 1 2 == 1 && nested_tuple (-9) (-5) == 1)
    let xs = [10, 11, 13, 17]
    Test.is_true (preserved_args 2 (ref xs) 2 == 1)
    Test.is_true (preserved_args 2 (ref xs) 17 == 4)
    Test.is_true (preserved_args 2 (ref xs) (-1) == 6)
    Test.is_true (array_arg 12 == 1 && array_arg 14 == 0 && empty_arg 12 == 0)
    Test.is_true (list_arg 12 == 1 && list_arg 14 == 0 && rec_arg 12 == 1 && rec_arg 13 == 0)
    Test.is_true (dynamic_array 12 12 == 1 && dynamic_array 12 13 == 2 && dynamic_array 12 14 == 0)
    Test.is_true (case_shadow (Some [1, 7]) 9 == 7 && case_shadow (Some [3]) 9 == -9)
    Test.is_true (case_shadow (Some [4, 5]) 9 == 5 && case_shadow (Some [6]) 9 == 6 && case_shadow None 9 == 0)
    Test.is_true (payload_shadow 43 == 3 && payload_shadow 101 == 100 && payload_shadow 7 == -1)
"#;
    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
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
            .unwrap_or_else(|error| {
                panic!(
                    "{target:?} -O{optimization} {}: {}",
                    error.code, error.message
                )
            });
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

#[test]
fn gd58_bigint_literal_and_wide_patterns_match_identically() {
    let p128 = "340282366920938463463374607431768211456";
    let source = format!(
        r#"def same :: BigInt -> BigInt -> bool = \a b -> a == b

def classify :: BigInt -> i64 = \v ->
    match v with
    | 0n -> 1
    | 5n -> 2
    | 6I -> 3
    | 0xFFn -> 4
    | -5n -> 5
    | (-6n) -> 6
    | {p128}n -> 7
    | -{p128}n -> 8
    | 10n | 11n -> 9
    | _ -> 0

def classify_unsuffixed :: BigInt -> i64 = \v ->
    match v with
    | 0 -> 1
    | 5 -> 2
    | 6 -> 3
    | 255 -> 4
    | -5 -> 5
    | (-6) -> 6
    | {p128} -> 7
    | -{p128} -> 8
    | 10 | 11 -> 9
    | _ -> 0

def containers :: Maybe<BigInt> -> i64 = \m ->
    match m with
    | Some 5n -> 1
    | Some -5n -> 2
    | Some (-6n) -> 3
    | _ -> 0

def check_guard :: BigInt -> bool = \v ->
    match v with
    | 5n -> true
    | _ -> false

def check_fn_guard :: BigInt -> bool
fn check_fn_guard v
    | same 5n v -> true
    | _ -> false

test "gd58 bigint patterns" =
    Test.is_true (classify 0n == classify_unsuffixed 0n && classify 0n == 1)
    Test.is_true (classify 5n == classify_unsuffixed 5n && classify 5n == 2)
    Test.is_true (classify 6n == classify_unsuffixed 6n && classify 6n == 3)
    Test.is_true (classify 255n == classify_unsuffixed 255n && classify 255n == 4)
    Test.is_true (classify (-5n) == classify_unsuffixed (-5n) && classify (-5n) == 5)
    Test.is_true (classify (-6n) == classify_unsuffixed (-6n) && classify (-6n) == 6)
    Test.is_true (classify {p128}n == classify_unsuffixed {p128}n && classify {p128}n == 7)
    Test.is_true (classify (-{p128}n) == classify_unsuffixed (-{p128}n) && classify (-{p128}n) == 8)
    Test.is_true (classify 11n == classify_unsuffixed 11n && classify 11n == 9)
    Test.is_true (containers (Some 5n) == 1 && containers (Some (-5n)) == 2 && containers (Some (-6n)) == 3)
    let matched_list =
        match [5n, 9n] with
        | [5n, _] -> true
        | _ -> false
    let matched_cons =
        match [|5n, 9n|] with
        | 5n :: _ -> true
        | _ -> false
    let matched_guard =
        check_guard 5n && (check_guard 6n == false) && check_fn_guard 5n && (check_fn_guard 6n == false)
    let 5n = 5n else
        return ()
    let matched_if_let =
        if let 5n = 5n then true else false
    Test.is_true (matched_list && matched_cons && matched_guard && matched_if_let)
"#
    );
    run_native_and_wasm(&source, 1);
}
