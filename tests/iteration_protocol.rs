use tsuzuri::{analyze, llvm};

#[test]
fn sequences_are_opaque_linear_values_with_owned_or_borrowed_elements() {
    for source in [
        "let sequence = Seq.once 42\nmatch Seq.next sequence with | (rest, Maybe.Some value) -> value | (_, Maybe.None) -> 0",
        "let sequence: Seq<i64> = Seq.empty()\nmatch Seq.next sequence with | (_, value) -> Maybe.is_none (&value)",
        "let text = \"borrowed\"\nlet sequence = Seq.once (ref text)\nmatch Seq.next sequence with | (_, Maybe.Some value) -> value.length | (_, Maybe.None) -> 0",
        "let sequence = Seq.once (Owned.function (\\() -> 42))\nmatch Seq.next sequence with | (_, Maybe.Some value) -> Owned.call (ref value) () | (_, Maybe.None) -> 0",
        "let sequence = Seq.defer (\\() -> (Seq.empty(), Maybe.Some 42))\nmatch Seq.next sequence with | (_, value) -> Maybe.get value",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for (source, code) in [
        (
            "let sequence = Seq.once 42\nlet first = Seq.next sequence\nSeq.next sequence",
            "E1012",
        ),
        ("let sequence = Seq.once 42\nsequence.head", "E1022"),
        (
            "fn bad() -> Seq<ref string> { let value = \"x\"; Seq.once (ref value) }",
            "E1013",
        ),
        (
            "let value = 1\nlet sequence = Seq.once (ref value)\ntzroutine { let _next = Seq.next sequence }\n0",
            "E1013",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn sequence_loops_consume_state_and_preserve_existing_control_rules() {
    for source in [
        "let mut total = 0\nfor value in Seq.once 42 do total = total + value\ntotal",
        "let mut total = 0\nlet sequence: Seq<i64> = Seq.empty()\nfor value in sequence do total = total + value\ntotal",
        "let mut total = 0\nfor (text, value) in Seq.once (\"owned\", 37) do total = total + text.length + value\ntotal",
        "let text = \"borrowed\"\nlet mut total = 0\nfor value in Seq.once (ref text) do { total = total + value.length; continue }\ntotal",
        "for value in Seq.once \"owned\" do { assert (value.length == 5); break }",
        "let sequence = Seq.once 42\nlet Seq = 0\nlet mut total = Seq\nfor value in sequence do total = total + value\ntotal",
        // A local union named `Maybe` leaves the loop's generated `Maybe` patterns alone.
        "union Maybe = Some of i64\nlet mut total = 0\nfor value in Seq.once 42 do total = total + value\ntotal",
        "union Maybe = None\nlet mut total = 0\nfor value in Seq.once 42 do total = total + value\ntotal",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for (source, code) in [
        (
            "let sequence = Seq.once 1\nfor value in sequence do ()\nSeq.next sequence",
            "E1012",
        ),
        (
            "let text = \"outer\"\nlet mut value = ref text\nfor item in Seq.once \"inner\" do value = ref item\nvalue.length",
            "E1013",
        ),
        (
            "record Counter { finish: i64 }\nlet counter = Counter { finish: 1 }\nfor value in counter do ()",
            "E1005",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
    let direct =
        analyze("let mut total = 0\nfor value in [1, 2] do total = total + value\ntotal").unwrap();
    assert!(
        !llvm::emit(&direct, llvm::Entry::Console)
            .unwrap()
            .contains("@tz.fn.Seq.next")
    );
}

#[test]
fn lazy_combinators_and_explicit_iterators_preserve_loans() {
    for source in [
        "let sequence = Seq.unfold (\\value -> if value < 4 then Maybe.Some (value, value + 1) else Maybe.None) 0\nlet mapped = Seq.map (\\value -> value * 2) sequence\nlet filtered = Seq.filter (\\value -> deref value > 2) mapped\nlet values = Seq.to_array filtered\nArray.sum (&values)",
        "let strings = [\"a\", \"bc\"]\nlet mut total = 0\nfor value in Array.to_seqr (&strings) do total = total + value.length\ntotal",
        "let strings = [|\"a\", \"bc\"|]\nlet mut total = 0\nfor value in List.to_seqr (&strings) do total = total + value.length\ntotal",
        "let values = Vec.push \"owned\" (Vec.empty())\nlet mut total = 0\nfor value in Vec.iter (&values) do total = total + value.length\ntotal",
        "let map = Map.singleton \"key\" \"value\"\nlet mut total = 0\nfor (key, value) in Map.iter (&map) do total = total + key.length + value.length\ntotal",
        "let set = Set.singleton \"key\"\nlet mut total = 0\nfor key in Set.iter (&set) do total = total + key.length\ntotal",
        "let sequence = Seq.filter (\\value -> value.length > 0) (Seq.once \"value\")\nlet values = Seq.to_array sequence\nvalues[0].length",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
    for source in [
        "fn bad() -> Seq<ref string> { let values = [\"x\"]; Array.to_seqr (&values) }",
        "let values = [1]\nlet sequence = Array.to_seqr (&values)\ntzroutine { let _values = Seq.to_array sequence }\n0",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1013", "{source}");
    }
}

#[test]
fn bounds_expanded_sequence_loop_nesting() {
    let mut source = "()".to_owned();
    for _ in 0..24 {
        source = format!("for _value in Seq.once 1 do {{ {source} }}");
    }
    assert_eq!(analyze(&source).unwrap_err().code, "E1017");
}

#[test]
fn sequence_next_validates_custom_standard_library_layout() {
    let error = tsuzuri::analyze_modules_with_std(
        &[("Main.tz", "fn use_sequence(sequence: Seq<i64>) -> i64 { let _step = Seq.next sequence; 0 }")],
        &[
            ("std/Maybe.tc", "union Maybe<'a> = None | Some of ['a]\ndef Return :: 'a -> 'a\nfn Return value = value"),
            ("std/Seq.tz", "record Seq<'a> { head: Maybe<'a>, step: Maybe<unit -> (Seq<'a> * Maybe<'a>)> }"),
        ],
    ).unwrap_err();
    assert_eq!(error.code, "E1005");
}

#[test]
fn c19_value_iterators_run_native_and_wasm_with_zero_allocations() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"record Counter {
    current: i64,
    finish: i64,
    step: i64
}

instance Iterator<Counter, i64> {
    fn next self =
        if self.current >= self.finish then Maybe.None
        else
            let v = self.current
            self.current = v + self.step
            Maybe.Some v
}

union Token { r } =
    | Word of ref { r } [ubyte]
    | Number of i64
    | Separator

record Lexer { r } {
    bytes: ref { r } [ubyte],
    pos: i64
}

instance Iterator<Lexer, Token> {
    fn next self =
        let bytes = self.bytes
        let n = bytes.length
        let mut p = self.pos
        while p < n && bytes[p] == 32ubyte do p += 1
        if p >= n then
            self.pos = n
            Maybe.None
        elif bytes[p] == 58ubyte then
            self.pos = p + 1
            Maybe.Some Token.Separator
        elif bytes[p] >= 48ubyte && bytes[p] <= 57ubyte then
            let mut v = 0
            while p < n && bytes[p] >= 48ubyte && bytes[p] <= 57ubyte do
                v = v * 10 + ((bytes[p] - 48ubyte) as i64)
                p += 1
            self.pos = p
            Maybe.Some (Token.Number v)
        else
            let start = p
            while p < n && bytes[p] != 32ubyte && bytes[p] != 58ubyte do p += 1
            self.pos = p
            if start >= 0 && p >= start && p <= n then
                Maybe.Some (Token.Word (ref bytes[start ..< p]))
            else Maybe.None
}

record DropCounter {
    remaining: i64,
    log: Arc<Atomic<i64>>
}

instance Drop<DropCounter> {
    fn drop self =
        let cell = Arc.get (ref self.log)
        let _ = Atomic.fetch_add cell 1
        ()
}

instance Iterator<DropCounter, i64> {
    fn next self =
        if self.remaining <= 0 then Maybe.None
        else
            let v = self.remaining
            self.remaining = v - 1
            Maybe.Some v
}

@no_alloc
def sum_counter :: own i64 -> own i64 -> i64
fn sum_counter finish step =
    let mut acc = 0
    for x in (Counter { current: 0, finish, step }) do
        acc = acc + x * (x + 1)
    acc

@no_alloc
def sum_while_ref :: own i64 -> own i64 -> i64
fn sum_while_ref finish step =
    let mut acc = 0
    let mut cur = 0
    while cur < finish do
        acc = acc + cur * (cur + 1)
        cur += step
    acc

@no_alloc
def scan_tokens_zero_alloc :: ref [ubyte] -> i64
fn scan_tokens_zero_alloc input =
    let mut word_bytes = 0
    let mut num_sum = 0
    let mut seps = 0
    for tok in (Lexer { bytes: input, pos: 0 }) do
        match tok with
        | Token.Word slice -> word_bytes += slice.length
        | Token.Number n -> num_sum += n
        | Token.Separator -> seps += 1
    word_bytes * 1000 + num_sum * 10 + seps

def sum_generic :: Iterator<'it, i64> => own 'it -> i64
fn sum_generic iter =
    let mut total = 0
    for v in iter do total += v
    total

test "1a: user Counter zero alloc" =
    let mark = Alloc.snapshot ()
    let got = sum_counter 250 3
    let want = sum_while_ref 250 3
    let used = Alloc.since mark
    Test.is_true (got == want && used.allocs == 0 && used.bytes == 0)

test "1b: A46 zero-copy Token Lexer zero alloc" =
    let raw = "host: 8080 path: 42 end"B
    let mark = Alloc.snapshot ()
    let lex_score = scan_tokens_zero_alloc (ref raw)
    let used = Alloc.since mark
    Test.is_true (lex_score == 92222 && used.allocs == 0 && used.bytes == 0)

@no_alloc
def sum_value_pipeline :: own i64 -> i64
fn sum_value_pipeline n =
    let mut total = 0
    let chained = Iter.chain (Iter.range 0 20) (Iter.range 20 n)
    let skipped = Iter.skip 2 chained
    let stepped = Iter.step_by 2 skipped
    let taken = Iter.take 6 stepped
    let zipped = Iter.zip (Iter.repeat_n 6 2) taken
    for (scale, v) in zipped do
        total += scale * v
    total

test "1c: value combinators pass @no_alloc and closure combinators allocate zero at runtime" =
    let mark0 = Alloc.snapshot ()
    let vp = sum_value_pipeline 40
    let used0 = Alloc.since mark0

    let mark1 = Alloc.snapshot ()
    let filtered = Iter.filter (\x -> deref x % 3 != 0) (Iter.step_by 2 (Iter.skip 2 (Iter.range 0 40)))
    let mapped = Iter.map (\x -> x * 5) filtered
    let direct_fn_sum = sum_generic (Iter.take 6 mapped)
    let used1 = Alloc.since mark1

    Test.is_true (
        vp == (2 + 4 + 6 + 8 + 10 + 12) * 2
            && used0.allocs == 0
            && used0.bytes == 0
            && direct_fn_sum == (2 + 4 + 8 + 10 + 14 + 16) * 5
            && used1.allocs == 0
            && used1.bytes == 0
    )

test "1d: enumerate + lines_bytes zero alloc" =
    let raw = "host: 8080 path: 42 end"B
    let mark = Alloc.snapshot ()
    let mut line_checksum = 0
    for (idx, line) in Iter.enumerate (Iter.lines_bytes (ref raw)) do
        line_checksum += (idx + 1) * line.length
    let used = Alloc.since mark
    Test.is_true (line_checksum == raw.length && used.allocs == 0 && used.bytes == 0)

test "extracted non-borrowed A46 union case from iterator does not retain buffer borrow" =
    let mut buf = [49ubyte, 50ubyte, 51ubyte]
    let mut extracted = 0
    for tok in (Lexer { bytes: ref buf, pos: 0 }) do
        match tok with
        | Token.Number n -> extracted = n
        | _ -> ()
    // Buffer can be mutated and replaced immediately after the loop ends.
    buf = [0ubyte]
    Test.is_true (extracted == 123 && buf.length == 1)

test "ref mut iterator partial consumption, break, continue, and single Drop on exit" =
    let http = "GET / HTTP/1.1\r\nHost: example.com\r\n\r\nbody-1\nbody-2\n"B
    let mark = Alloc.snapshot ()
    let mut lines = Iter.lines_bytes (ref http)
    let mut header_count = 0
    for line in ref mut lines do
        if line.length == 0 then break
        header_count += 1
    let mut body_bytes = 0
    for line in ref mut lines do
        body_bytes += line.length
    let used = Alloc.since mark

    let log = Arc.new (Atomic.create 0)
    let mut seen = 0
    for v in (DropCounter { remaining: 5, log: Arc.share (ref log) }) do
        if v == 4 then continue
        seen += v
        if v == 2 then break
    let drops_after_break = Atomic.load (Arc.get (ref log))
    for _ in (DropCounter { remaining: 2, log: Arc.share (ref log) }) do ()
    let drops_after_full = Atomic.load (Arc.get (ref log))

    // Non-Copy owned string elements with continue and break drop cleanly without leaks.
    let mut words = Vec.of_array ["alpha", "skip", "beta", "stop", "unused"]
    let mut joined = ""
    for w in Iter.drain_back (ref mut words) do
        if w == "unused" then continue
        if w == "skip" then break
        joined = joined + w

    Test.is_true (
        header_count == 2
            && body_bytes == 12
            && used.allocs == 0
            && used.bytes == 0
            && seen == 5 + 3 + 2
            && drops_after_break == 1
            && drops_after_full == 2
            && joined == "stopbeta"
            && Vec.len (ref words) == 1
    )

test "Iter text/byte boundary cases and Regex.*_iter zero-allocation parity" =
    let empty_b: [ubyte] = []
    let lf_only = "\n"B
    let crlf_multi = "a\r\n\r\nbc\r\n"B
    let c0 = Iter.count (Iter.lines_bytes (ref empty_b))
    let c1 = Iter.count (Iter.lines_bytes (ref lf_only))
    let mut lens: Vec<i64> = Vec.with_cap 4
    for l in Iter.lines_bytes (ref crlf_multi) do Vec.push_mut l.length (ref mut lens)

    let jp = u8"吾輩は猫である。名前はまだ無い。"
    let scalar_count = Iter.count (Iter.chars_utf8 (ref jp))

    let re = Regex.compile "\\bHolmes\\b" |> Result.get
    let hay = "Sherlock Holmes met Mycroft Holmes and Holmes again."B
    let expected = Regex.find_all_bytes (ref re) (ref hay)

    let mark = Alloc.snapshot ()
    let mut iter_count = 0
    let mut span_checksum = 0
    for (a, b) in Regex.find_bytes_iter (ref re) (ref hay) do
        let (ea, eb) = expected[iter_count]
        assert (a == ea && b == eb)
        iter_count += 1
        span_checksum += a * 100 + b
    let used = Alloc.since mark

    let re_jp = Regex.compile "猫|名前" |> Result.get
    let jp_all = Regex.find_all_utf8 (ref re_jp) (ref jp)
    let jp_iter = Iter.to_array (Regex.find_utf8_iter (ref re_jp) (ref jp))

    let re_empty = Regex.compile "a*" |> Result.get
    let s_empty = "aba"
    let u16_all = Regex.find_all (ref re_empty) (ref s_empty)
    let u16_iter = Iter.to_array (Regex.find_iter (ref re_empty) (ref s_empty))

    Test.is_true (
        c0 == 0
            && c1 == 1
            && Vec.to_array lens == [1, 0, 2]
            && scalar_count == Utf8String.count_chars (ref jp)
            && iter_count == expected.length
            && span_checksum > 0
            && used.allocs == 0
            && used.bytes == 0
            && jp_all == jp_iter
            && u16_all == u16_iter
    )
"#;

    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|error| panic!("{error:?}"));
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
        assert_eq!(report.results.len(), 7);
        for res in &report.results {
            assert!(
                res.failure.is_none(),
                "{target:?} -O{optimization} '{}': {:?}\n{}",
                res.case.name,
                res.failure,
                res.output
            );
        }
    }
}

#[test]
fn c19_direct_calls_ir_determinism_shadowing_and_unchanged_builtin_for_ir() {
    // 1. Direct monomorphized instance call, zero closures, zero allocations, entry-only allocas, deterministic IR.
    let iter_src = r#"record Counter { current: i64, finish: i64 }
instance Iterator<Counter, i64> {
    fn next self =
        if self.current >= self.finish then Maybe.None
        else
            let v = self.current
            deref self = Counter { current: v + 1, finish: self.finish }
            Maybe.Some v
}
@no_alloc
export def total :: i64 -> i64
fn total n =
    let mut s = 0
    for x in (Counter { current: 0, finish: n }) do s += x
    s
"#;
    let iter_mod = analyze(iter_src).unwrap_or_else(|error| panic!("{error:?}"));
    for wasm in [false, true] {
        let ir1 = llvm::emit_target(&iter_mod, llvm::Entry::Library, wasm).unwrap();
        let ir2 = llvm::emit_target(&iter_mod, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(ir1, ir2, "IR must be deterministic (wasm={wasm})");
        assert!(
            ir1.contains(".next("),
            "expected direct monomorphized next call in IR:\n{ir1}"
        );
        assert!(
            !ir1.contains("@tz.fn.Seq.next") && !ir1.contains("@tz.alloc"),
            "value iterator loop must not call Seq.next or allocate:\n{ir1}"
        );
    }

    // 2. Built-in array, list, string, range, and Seq `for` loops emit 100% identical IR even when Iterator instances exist.
    let builtin_loops = r#"export def run :: ref [i64] -> ref string -> i64
fn run xs s =
    let mut acc = 0
    let ls = [|1, 2, 3|]
    for x in xs do acc += x
    for y in ls do acc += y
    for c in s do acc += c as i64
    for i in 0 ..< 10 do acc += i
    for z in Seq.once 5 do acc += z
    acc
"#;
    let mod_plain = tsuzuri::analyze_modules(&[("Main.tz", builtin_loops)]).unwrap();
    assert!(
        tsuzuri::stdlib::sources_for([builtin_loops])
            .iter()
            .all(|(path, _)| *path != "std/Iter.tz")
    );
    for wasm in [false, true] {
        let ir_plain = llvm::emit_target(&mod_plain, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir_plain,
            llvm::emit_target(&mod_plain, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(!ir_plain.contains("$iterator_"));
        assert!(!ir_plain.contains("Iter."));
        assert!(ir_plain.contains("tz.record.Seq.Seq"));
    }

    // 3. Local shadowing of `Iterator` or `Maybe` does not interfere with `for ... in` expansion, and `@` constraint line syntax works.
    for source in [
        "record C { n: i64 }\ninstance Iterator<C, i64> { fn next self = if self.n <= 0 then Maybe.None else { deref self = C { n: self.n - 1 }; Maybe.Some self.n } }\nlet Iterator = 10\nlet mut s = Iterator\nfor v in (C { n: 3 }) do s += v\ns",
        "union Maybe = Some of i64 | None\nlet mut s = 0\nfor v in Iter.range 0 4 do s += v\ns",
        "record C { n: i64 }\ninstance Iterator<C, i64> { fn next self = if self.n <= 0 then Maybe.None else { deref self = C { n: self.n - 1 }; Maybe.Some self.n } }\ndef count_via_line :: 'it -> i64\n    @'it : Iterator<i64>\nfn count_via_line it = { let mut c = 0; for x in it do c += x; c }\ncount_via_line (C { n: 4 })",
    ] {
        let m = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            llvm::emit_target(&m, llvm::Entry::Library, wasm).unwrap();
        }
    }
}

#[test]
fn c19_rejects_invalid_iterator_instances_constraints_and_effects() {
    for (source, code) in [
        // Built-in / collection / Seq / bare variable / reference overrides are E1016.
        (
            "instance Iterator<[i64], i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "instance Iterator<Vec<i64>, i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "instance Iterator<Seq<i64>, i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "instance Iterator<string, i16u> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "instance Iterator<i64, i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "instance Iterator<'a, 'a> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "record C { n: i64 }\ninstance Iterator<ref mut C, i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        // Overlapping `Self` heads with different `Item` types are E1016.
        (
            "record C { n: i64 }\ninstance Iterator<C, i64> { fn next _s = Maybe.None }\ninstance Iterator<C, bool> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        (
            "record W<'a> { v: 'a }\ninstance Iterator<W<'a>, i64> { fn next _s = Maybe.None }\ninstance Iterator<W<i64>, bool> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        // Orphan instance on std type is E1016.
        (
            "instance Iterator<Maybe<i64>, i64> { fn next _s = Maybe.None }\n0",
            "E1016",
        ),
        // Missing or unknown method is E1016.
        (
            "record C { n: i64 }\ninstance Iterator<C, i64> {}\n0",
            "E1016",
        ),
        (
            "record C { n: i64 }\ninstance Iterator<C, i64> { fn step _s = Maybe.None }\n0",
            "E1016",
        ),
        // Wrong type-argument count on instance or constraint is E0002 (parser syntax diagnostic).
        (
            "record C { n: i64 }\ninstance Iterator<C> { fn next _s = Maybe.None }\n0",
            "E0002",
        ),
        (
            "record C { n: i64 }\ninstance Iterator<C, i64, bool> { fn next _s = Maybe.None }\n0",
            "E0002",
        ),
        (
            "def f :: Iterator<'it> => 'it -> i64 = \\_ -> 0\n0",
            "E0002",
        ),
        // Undetermined item variable in instance is E1027; absent iterator variable in function signature is E1015.
        (
            "record C { n: i64 }\ninstance Iterator<C, 'a> { fn next _s = Maybe.None }\n0",
            "E1027",
        ),
        (
            "def bad :: Iterator<'it, 'a> => i64 -> i64 = \\x -> x\n0",
            "E1015",
        ),
        // `dyn Iterator` is rejected with E1028.
        ("def bad :: dyn Iterator -> i64 = \\_ -> 0\n0", "E1028"),
        // Shared reference `ref C` cannot be iterated in `for ... in` (E1005).
        (
            "record C { n: i64 }\ninstance Iterator<C, i64> { fn next _s = Maybe.None }\nlet c = C { n: 1 }\nfor _x in ref c do ()",
            "E1005",
        ),
        // Unconstrained type variable in `for ... in` or `Iterator.next` is E1005.
        (
            "def bad :: own 'it -> i64\nfn bad it = { for _x in it do (); 0 }\n0",
            "E1005",
        ),
        (
            "def bad :: ref mut 'it -> i64\nfn bad it = { let _ = Iterator.next it; 0 }\n0",
            "E1005",
        ),
    ] {
        let err = analyze(source).expect_err(source);
        assert_eq!(err.code, code, "{source}\n{}: {}", err.code, err.message);
    }

    // A20 `diverge` effect: an arbitrary user `Iterator` loop may be infinite, so `@terminates` rejects it.
    let diverge_src = "record Inf { v: i64 }\ninstance Iterator<Inf, i64> { fn next s = Maybe.Some s.v }\n@terminates\ndef bad :: unit -> i64 = \\() -> { for _ in (Inf { v: 1 }) do (); 0 }\n0";
    assert!(
        analyze(diverge_src).is_err(),
        "@terminates must reject unbounded Iterator loop"
    );
}

#[test]
fn pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let ir_source = r#"
def pipeline :: ref [i64] -> [i64] -> i64 -> i64 -> i64
fn pipeline xs big bias limit =
    let total =
        Iter.slice xs
        |> Iter.map (\(x: ref i64) -> (deref x) + big[0] + bias)
        |> Iter.filter_map (\x -> if x > limit + big[1] then Maybe.Some (x * 2) else Maybe.None)
        |> Iter.fold (\acc x -> acc + x + big[2]) 0
    total + big.length
"#;
    let ir_module = analyze(ir_source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ir_module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&ir_module, llvm::Entry::Library, wasm).unwrap(),
            "deterministic IR (wasm={wasm})"
        );
        let mut visited = std::collections::BTreeSet::new();
        let mut pending = vec!["tz.fn.Main.pipeline".to_owned()];
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            let Some(block) = ir.split("\n\n").find(|blk| {
                blk.starts_with("define ")
                    && blk.lines().next().unwrap().contains(&format!("@{name}("))
            }) else {
                continue;
            };
            for line in block.lines().filter(|line| line.contains("call ")) {
                let (_, call) = line.split_once("call ").unwrap();
                let callee = call.split_once('(').map_or(call, |(c, _)| c);
                let (_, target) = callee
                    .split_once('@')
                    .unwrap_or_else(|| panic!("wasm={wasm} {name}: indirect call: {line}"));
                assert_ne!(target, "tz.alloc", "wasm={wasm} {name}: {line}");
                assert_ne!(target, "tz.closure.clone", "wasm={wasm} {name}: {line}");
                assert!(
                    !target.starts_with("tz.apply."),
                    "wasm={wasm} {name}: {line}"
                );
                if target.starts_with("tz.") && target != "tz.closure.drop" {
                    pending.push(target.to_owned());
                }
            }
        }
    }

    let exec_source = r#"
record OwnedCount {
    label: string,
    remaining: i64
}

instance Iterator<OwnedCount, i64> {
    fn next self =
        if self.remaining <= 0 then Maybe.None
        else
            let n = self.label.length
            let next_rem = self.remaining - 1
            let copy = String.repeat 1 (ref self.label)
            deref self = OwnedCount { label: copy, remaining: next_rem }
            Maybe.Some n
}

test "iter slice map filter_map fold pipeline produces exact result" =
    let xs = [1, 2, 3, 4, 5]
    let big = [10, 12, 100]
    let total =
        Iter.slice (ref xs)
        |> Iter.map (\(x: ref i64) -> (deref x) + big[0] + 1)
        |> Iter.filter_map (\x -> if x > 2 + big[1] then Maybe.Some (x * 2) else Maybe.None)
        |> Iter.fold (\acc x -> acc + x + big[2]) 0
    // mapped: 12, 13, 14, 15, 16; >14 => 15, 16 => doubled: 30, 32 => +100 each => 262
    assert (total == 262)
    assert (big[0] == 10 && big[1] == 12 && big[2] == 100)

test "iter map over owned-element iterator preserves drops" =
    let label = "hel" + "lo"
    let bias = [1, 2, 3]
    let total =
        OwnedCount { label, remaining: 2 }
        |> Iter.map (\(n: i64) -> n + bias[2])
        |> Iter.fold (\acc n -> acc + n + bias[0]) 0
    // 2 iterations of (5 + 3 + 1) = 18
    assert (total == 18)
    assert (bias[0] == 1)
"#;
    let exec_module = analyze(exec_source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &exec_module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 2, "{target:?} -O{optimization}");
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

/// PR60: `Iter.split_byte` covers empty, no-delimiter, leading/trailing/consecutive delimiters,
/// and SIMD 15/16/17/31/32/33/64-byte boundaries with zero heap allocations through `Iter.fold`.
#[test]
fn pr60_iter_split_byte_boundaries_and_zero_alloc_fold() {
    let source = r#"private def field_lens :: own ubyte -> ref [ubyte] -> [i64]
fn field_lens sep raw =
    Iter.split_byte sep raw
    |> Iter.fold (\acc part -> Vec.push_owned (Array.len part) acc) (Vec.empty())
    |> Vec.to_array

test "Iter.split_byte handles empty no-delim leading trailing and consecutive delimiters" =
    let empty: [ubyte] = []
    let nodelim = "abcdef"B
    let leading = ",abc"B
    let trailing = "abc,"B
    let both = ",a,"B
    let consec = "a,,b,,,c"B
    let only_seps = ",,,"B
    Test.is_true (
        field_lens ','B (ref empty) == [0]
        && field_lens ','B (ref nodelim) == [6]
        && field_lens ','B (ref leading) == [0, 3]
        && field_lens ','B (ref trailing) == [3, 0]
        && field_lens ','B (ref both) == [0, 1, 0]
        && field_lens ','B (ref consec) == [1, 0, 1, 0, 0, 1]
        && field_lens ','B (ref only_seps) == [0, 0, 0, 0]
    )

@no_alloc
private def split_byte_stats :: own ubyte -> ref [ubyte] -> (i64 * i64 * i64 * i64)
fn split_byte_stats sep raw =
    let mut c = 0
    let mut tot = 0
    let mut l0 = -1
    let mut l1 = -1
    for part in Iter.split_byte sep raw do
        let plen = Array.len part
        if c == 0 then l0 = plen
        elif c == 1 then l1 = plen
        c += 1
        tot += plen
    (c, tot, l0, l1)

test "Iter.split_byte handles SIMD 15 16 17 31 32 33 64 byte boundaries with 0 alloc and Iter.fold parity" =
    let mut ok = true
    for n in [15, 16, 17, 31, 32, 33, 64] do
        for pos in [0, n / 2, n - 1] do
            let buf = new [ubyte](n, \i -> if i == pos then ','B else 'x'B)
            let snap = Alloc.snapshot ()
            let (cnt, total_bytes, first_len, second_len) = split_byte_stats ','B (ref buf)
            let used = Alloc.since snap
            let (fcnt, ftot, fl0, fl1) =
                Iter.split_byte ','B (ref buf)
                |> Iter.fold (\st part ->
                    let (c, tot, l0, l1) = st
                    let plen = Array.len part
                    let nl0 = if c == 0 then plen else l0
                    let nl1 = if c == 1 then plen else l1
                    (c + 1, tot + plen, nl0, nl1)) (0, 0, -1, -1)
            ok = ok
                && used.allocs == 0 && used.reallocs == 0 && used.frees == 0
                && cnt == 2
                && total_bytes == n - 1
                && first_len == pos
                && second_len == n - 1 - pos
                && fcnt == cnt && ftot == total_bytes && fl0 == first_len && fl1 == second_len
    Test.is_true ok
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for target in [
        tsuzuri::driver::Target::Native,
        tsuzuri::driver::Target::Wasm32,
    ] {
        for optimization in [0, 3] {
            let report = tsuzuri::driver::run_tests(
                &module,
                &tsuzuri::driver::TestOptions {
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

/// Runs every `test` of `source` natively and on wasm32 at `-O0` and `-O3`, and expects `count` of
/// them, all passing.
fn run_native_and_wasm(source: &str, count: usize) {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
        assert_eq!(report.results.len(), count, "{target:?} -O{optimization}");
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} '{}': {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

/// GA27 Phase 1: `Iter.filter` and `Iter.filter_map` keep no element across the next step, so they
/// run over iterators that lend references (`Iter.slice`, lines) and over lending iterators. The
/// expected values are computed by hand.
#[test]
fn ga27_filter_over_reference_items_runs_native_and_wasm() {
    let source = r#"record Lend {
    buf: [i64; 2],
    count: i64
}

instance Iterator<Lend, ref i64> {
    fn next self =
        if self.count <= 0 then Maybe.None
        else
            self.count -= 1
            self.buf[0] = self.buf[0] + 100
            Maybe.Some (ref self.buf[0])
}

record Tracked {
    value: i64,
    log: Arc<Atomic<i64>>
}

// Each drop of the element with value v adds 8^(v - 1): every octal digit counts the drops of one element.
instance Drop<Tracked> {
    fn drop self =
        let cell = Arc.get (ref self.log)
        let _ = Atomic.fetch_add cell (1 <<< (3 * (self.value - 1)))
        ()
}

record TrackedIter {
    remaining: i64,
    log: Arc<Atomic<i64>>
}

instance Iterator<TrackedIter, Tracked> {
    fn next self =
        if self.remaining <= 0 then Maybe.None
        else
            let v = self.remaining
            self.remaining = v - 1
            Maybe.Some (Tracked { value: v, log: Arc.share (ref self.log) })
}

def word_step :: ref mut i64 -> Maybe<string> = \k ->
    let n = deref k
    if n > 6 then Maybe.None
    else
        deref k = n + 1
        Maybe.Some (if n % 2 == 0 then $"n{n}0" else $"n{n}1")

test "filter over slice items: count, fold and for" =
    let xs = [1, 2, 3, 4]
    let counted = Iter.count (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)))
    let evens = Iter.fold (\acc v -> acc + deref v) 0 (Iter.filter (\v -> ((deref (deref v)) & 1) == 0) (Iter.slice (ref xs)))
    let mut total = 0
    for x in Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)) do total += deref x
    let all = Iter.count (Iter.filter (\_v -> true) (Iter.slice (ref xs)))
    Test.is_true (counted == 3 && evens == 6 && total == 9 && all == 4)

test "filter_map returning references, and map to values after filter" =
    let xs = [1, 2, 3, 4]
    let counted = Iter.count (Iter.filter_map (\v -> if deref v > 1 then Maybe.Some v else Maybe.None) (Iter.slice (ref xs)))
    let summed = Iter.fold (\acc v -> acc + deref v) 0 (Iter.filter_map (\v -> if deref v > 1 then Maybe.Some v else Maybe.None) (Iter.slice (ref xs)))
    let tens = Iter.to_array (Iter.map (\v -> deref v * 10) (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs))))
    Test.is_true (counted == 3 && summed == 9 && tens == [20, 30, 40])

test "filter over lines, stacked filters, and filter between skip and take" =
    let hay = "a\nbb\nccc"B
    let long_lines = Iter.fold (\acc l -> acc + l.length) 0 (Iter.filter (\l -> (deref l).length > 1) (Iter.lines_bytes (ref hay)))
    let ys = [1, 2, 3, 4, 5, 6]
    let stacked = Iter.fold (\acc v -> acc + deref v) 0 (Iter.filter (\v -> (deref (deref v)) % 2 == 0) (Iter.filter (\v -> deref (deref v) > 2) (Iter.slice (ref ys))))
    let windowed = Iter.fold (\acc v -> acc + deref v) 0 (Iter.take 2 (Iter.filter (\v -> (deref (deref v)) % 2 == 0) (Iter.skip 1 (Iter.slice (ref ys)))))
    Test.is_true (long_lines == 5 && stacked == 10 && windowed == 6)

test "filter that selects nothing" =
    let empty: [i64] = []
    let odd = [1, 3, 5]
    let none_empty = Iter.count (Iter.filter (\v -> (deref (deref v)) % 2 == 0) (Iter.slice (ref empty)))
    let none_odd = Iter.count (Iter.filter (\v -> (deref (deref v)) % 2 == 0) (Iter.slice (ref odd)))
    Test.is_true (none_empty == 0 && none_odd == 0)

test "filter over a lending iterator" =
    let counted = Iter.count (Iter.filter (\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend { buf: [1, 0], count: 3 }))
    let mut total = 0
    for v in Iter.filter (\(v: ref (ref i64)) -> deref (deref v) > 150) (Lend { buf: [1, 0], count: 3 }) do total += deref v
    Test.is_true (counted == 2 && total == 502)

test "filter over owned strings" =
    let kept = Iter.to_array (Iter.filter (\(w: ref string) -> String.has_sfx "0" w) (Iter.unfold word_step 1))
    Test.is_true (kept == ["n20", "n40", "n60"])

test "filter drops every element once" =
    let log = Arc.new (Atomic.create 0)
    let source = TrackedIter { remaining: 6, log: Arc.share (ref log) }
    let kept = Iter.count (Iter.filter (\(t: ref Tracked) -> t.value % 2 == 0) source)
    let drops = Atomic.load (Arc.get (ref log))
    Test.is_true (kept == 3 && drops == 1 + 8 + 64 + 512 + 4096 + 32768)

test "filter over slice items allocates nothing" =
    let xs = [1, 2, 3, 4]
    let mark = Alloc.snapshot ()
    let summed = Iter.fold (\acc v -> acc + deref v) 0 (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)))
    let used = Alloc.since mark
    Test.is_true (summed == 9 && used.allocs == 0 && used.bytes == 0)
"#;
    run_native_and_wasm(source, 8);
}

/// GA27 Phase 2: the result of `next` under the region contract `{ a r }`, called through a reference
/// parameter (the `self.inner` of an adapter, the parameter of `Iter.next` or of a generic function),
/// holds the borrows of the iterator's source, not the exclusive reborrow of the iterator. The
/// expected values are computed by hand (`xs` is `[1, 2, 3, 4]`).
#[test]
fn ga27_adapters_over_borrowing_iterators_keep_reference_items() {
    let source = r#"record Wrap<'it> {
    inner: 'it
}

def two_w :: Iterator<'it, 'a> => ref mut Wrap<'it> -> Maybe<('a * 'a)> = \w ->
    let a = Iterator.next (ref mut w.inner)
    let b = Iterator.next (ref mut w.inner)
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> Maybe.Some (x, y)
    | _ -> Maybe.None

test "last keeps the slice element through take, skip, chain, map, filter and step_by" =
    let xs = [1, 2, 3, 4]
    let took = match Iter.last (Iter.take 3 (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let skipped = match Iter.last (Iter.skip 1 (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let chained = match Iter.last (Iter.chain (Iter.slice (ref xs)) (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let mapped = match Iter.last (Iter.map (\v -> v) (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let filtered = match Iter.last (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let stepped = match Iter.last (Iter.step_by 2 (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    Test.is_true (took == 3 && skipped == 4 && chained == 4 && mapped == 4 && filtered == 4 && stepped == 3)

test "last of enumerate and of a let-bound zip" =
    let xs = [1, 2, 3, 4]
    let (index, item) = match Iter.last (Iter.enumerate (Iter.slice (ref xs))) with | Maybe.Some (i, v) -> (i, deref v) | Maybe.None -> (-1, 0)
    let z = Iter.zip (Iter.slice (ref xs)) (Iter.range 0 3)
    let (zipped, position) = match Iter.last z with | Maybe.Some (v, i) -> (deref v, i) | Maybe.None -> (0, -1)
    Test.is_true (index == 3 && item == 4 && zipped == 3 && position == 2)

test "find, nth, to_vec, to_array and a reference accumulator over adapters" =
    let xs = [1, 2, 3, 4]
    let found = match Iter.find (\v -> deref (deref v) > 2) (Iter.take 4 (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let second = match Iter.nth 1 (Iter.take 4 (Iter.slice (ref xs))) with | Maybe.Some v -> deref v | Maybe.None -> 0
    let collected = Iter.to_vec (Iter.take 3 (Iter.slice (ref xs)))
    let mut collected_sum = 0
    for r in Vec.iter (ref collected) do collected_sum += deref (deref r)
    let kept = Iter.to_array (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)))
    let largest = Iter.fold (\acc v -> if deref v > deref acc then v else acc) (ref xs[0]) (Iter.take 3 (Iter.slice (ref xs)))
    Test.is_true (
        found == 3
            && second == 2
            && Vec.len (ref collected) == 3
            && collected_sum == 6
            && kept.length == 3
            && deref kept[0] == 2
            && deref kept[1] == 3
            && deref kept[2] == 4
            && deref largest == 3
    )

test "two elements from Iter.next and from a generic function are alive at once" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let a = Iter.next (ref mut it)
    let b = Iter.next (ref mut it)
    let pair = match (a, b) with | (Maybe.Some x, Maybe.Some y) -> deref x + deref y | _ -> 0
    let mut w = Wrap { inner: Iter.slice (ref xs) }
    let generic = match two_w (ref mut w) with | Maybe.Some (x, y) -> deref x + deref y | Maybe.None -> 0
    let hay = "a\nb\nc"B
    let mut lines = Iter.lines_bytes (ref hay)
    let first_line = Iter.next (ref mut lines)
    let second_line = Iter.next (ref mut lines)
    let lengths = match (first_line, second_line) with | (Maybe.Some l, Maybe.Some m) -> l.length + m.length | _ -> 0
    Test.is_true (pair == 3 && generic == 3 && lengths == 2)

test "collect_into stores slice elements behind the output reference" =
    let xs = [1, 2, 3, 4]
    let mut out: Vec<ref i64> = Vec.empty()
    Iter.collect_into (Iter.slice (ref xs)) (ref mut out)
    Iter.collect_into (Iter.take 3 (Iter.slice (ref xs))) (ref mut out)
    let mut total = 0
    for r in Vec.iter (ref out) do total += deref (deref r)
    Test.is_true (Vec.len (ref out) == 7 && total == 16)
"#;
    run_native_and_wasm(source, 5);
}

/// GA35: before specialization, a call of `Iterator.next` whose receiver type determines the
/// instance, and the step of a `for` over such a value, use the instance's contract and facts, so
/// two reference items are alive at once and a `for` keeps its item in an outer variable. The
/// expected values are computed by hand (`xs` is `[1, 2, 3, 4]`, `hay` holds the lines "a", "bb"
/// and "ccc").
#[test]
fn ga35_direct_iterator_next_keeps_reference_items_native_and_wasm() {
    let source = r#"def f :: ref i64 -> i64 = \x ->
    let mut it = Iter.repeat_n 3 x
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q
    | _ -> 0

record TakeSlice { r } {
    inner: Iter.SliceIter<i64> { r },
    left: i64
}

instance Iterator<TakeSlice, ref i64> {
    fn next self =
        if self.left <= 0 then Maybe.None
        else
            self.left -= 1
            Iterator.next (ref mut self.inner)
}

test "two items of repeat_n over a reference" =
    Test.is_true (f (ref 5) == 10)

test "two items of a slice, of adapters over it and of lines" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    let pair = match (a, b) with | (Maybe.Some x, Maybe.Some y) -> deref x + deref y | _ -> 0
    let mut adapted = Iter.take 3 (Iter.skip 1 (Iter.slice (ref xs)))
    let c = Iterator.next (ref mut adapted)
    let d = Iterator.next (ref mut adapted)
    let adapted_pair = match (c, d) with | (Maybe.Some x, Maybe.Some y) -> deref x + deref y | _ -> 0
    let hay = "a\nbb\nccc"B
    let mut lines = Iter.lines_bytes (ref hay)
    let e = Iterator.next (ref mut lines)
    let g = Iterator.next (ref mut lines)
    let lengths = match (e, g) with | (Maybe.Some l, Maybe.Some m) -> l.length + m.length | _ -> 0
    Test.is_true (pair == 3 && adapted_pair == 5 && lengths == 3)

test "for keeps its item in an outer variable" =
    let empty = ""B
    let hay = "a\nbb\nccc"B
    let mut kept: ref [ubyte] = ref empty
    for line in Iter.lines_bytes (ref hay) do kept = line
    let xs = [1, 2, 3, 4]
    let mut best = ref xs[0]
    for v in Iter.slice (ref xs) do
        if deref v > deref best then best = v
    Test.is_true (kept.length == 3 && deref best == 4)

test "an adapter with a region delegates to the inner Iterator.next" =
    let xs = [1, 2, 3, 4]
    let mut it = TakeSlice { inner: Iter.slice (ref xs), left: 3 }
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    let pair = match (a, b) with | (Maybe.Some x, Maybe.Some y) -> deref x + deref y | _ -> 0
    let mut total = 0
    for v in (TakeSlice { inner: Iter.slice (ref xs), left: 3 }) do total += deref v
    Test.is_true (pair == 3 && total == 6)
"#;
    run_native_and_wasm(source, 4);
}

#[test]
fn pr71_step_adapters_match_next_and_reject_user_step() {
    let source = r#"record StepCount { cur: i64, end_at: i64 }

instance Iterator<StepCount, i64> {
    fn next self =
        if self.cur >= self.end_at then Maybe.None
        else
            let v = self.cur
            self.cur = v + 1
            Maybe.Some v
}

def collect_next :: Iterator<'it, i64> => own 'it -> [i64] = \iter ->
    let mut it = iter
    let mut out: Vec<i64> = Vec.empty()
    while true do
        match Iterator.next (ref mut it) with
        | Maybe.Some v -> Vec.push_mut v (ref mut out)
        | Maybe.None -> break
    Vec.to_array out

def same_i64_array :: ref [i64] -> ref [i64] -> bool = \a b ->
    if a.length != b.length then false
    else
        let mut ok = true
        for i in 0 ..< a.length do
            if a[i] != b[i] then ok = false
        ok

test "all Iter adapters match manual Iterator.next and user iterators work" =
    let xs: [i64] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    let f1 = Iter.slice (ref xs)
        |> Iter.filter (\v -> deref (deref v) % 2 == 0)
        |> Iter.map (\v -> deref v * 3 + 1)
        |> Iter.to_array
    let f1_ref = Iter.slice (ref xs)
        |> Iter.filter (\v -> deref (deref v) % 2 == 0)
        |> Iter.map (\v -> deref v * 3 + 1)
        |> collect_next
    let fm1 = Iter.range 0 12
        |> Iter.filter_map (\x -> if x % 3 == 0 then Maybe.Some (x + 10) else Maybe.None)
        |> Iter.skip 1
        |> Iter.step_by 2
        |> Iter.take 2
        |> Iter.to_array
    let fm1_ref = Iter.range 0 12
        |> Iter.filter_map (\x -> if x % 3 == 0 then Maybe.Some (x + 10) else Maybe.None)
        |> Iter.skip 1
        |> Iter.step_by 2
        |> Iter.take 2
        |> collect_next
    let cz = Iter.chain (Iter.range 0 3) (Iter.range 10 13)
        |> Iter.filter (\x -> deref x != 1 && deref x != 11)
        |> Iter.enumerate
        |> Iter.zip (Iter.range 100 110)
        |> Iter.map (\(w, (i, v)) -> i * 1000 + v * 10 + w)
        |> Iter.to_array
    let cz_ref = Iter.chain (Iter.range 0 3) (Iter.range 10 13)
        |> Iter.filter (\x -> deref x != 1 && deref x != 11)
        |> Iter.enumerate
        |> Iter.zip (Iter.range 100 110)
        |> Iter.map (\(w, (i, v)) -> i * 1000 + v * 10 + w)
        |> collect_next
    let expected_u: [i64] = [2, 6, 10, 14]
    let u = StepCount { cur: 1, end_at: 8 }
        |> Iter.filter (\x -> deref x % 2 == 1)
        |> Iter.map (\x -> x * 2)
        |> Iter.to_array
    let u_sum = StepCount { cur: 1, end_at: 8 }
        |> Iter.filter (\x -> deref x % 2 == 1)
        |> Iter.fold (\acc x -> acc + x) 0
    let u_nth = StepCount { cur: 1, end_at: 8 }
        |> Iter.nth 3
        |> Maybe.or (-1)
    let u_any = StepCount { cur: 1, end_at: 8 } |> Iter.any (\x -> deref x == 5)
    let u_all = StepCount { cur: 1, end_at: 8 } |> Iter.all (\x -> deref x > 0)
    let u_find = StepCount { cur: 1, end_at: 8 } |> Iter.find (\x -> deref x > 4) |> Maybe.or (-1)
    let u_last = StepCount { cur: 1, end_at: 8 } |> Iter.last |> Maybe.or (-1)
    let u_cnt = StepCount { cur: 1, end_at: 8 } |> Iter.filter (\x -> deref x > 3) |> Iter.count
    Test.is_true (
        same_i64_array (ref f1) (ref f1_ref)
        && same_i64_array (ref fm1) (ref fm1_ref)
        && same_i64_array (ref cz) (ref cz_ref)
        && same_i64_array (ref u) (ref expected_u)
        && u_sum == 16 && u_nth == 4 && u_any && u_all && u_find == 5 && u_last == 7 && u_cnt == 4
    )
"#;
    run_native_and_wasm(source, 1);

    let define_step = r#"record BadIter { n: i64 }
instance Iterator<BadIter, i64> {
    fn next _self = Maybe.None
    fn __step _self = Maybe.None
}
0
"#;
    let err = tsuzuri::analyze_with_edition(define_step, tsuzuri::syntax::Edition::LATEST)
        .expect_err("user module must not define Iterator.__step");
    assert_eq!(err.code, "E1022", "{}: {}", err.code, err.message);

    let call_step = r#"let mut it = Iter.range 0 3
let _ = Iterator.__step (ref mut it)
0
"#;
    let err = tsuzuri::analyze_with_edition(call_step, tsuzuri::syntax::Edition::LATEST)
        .expect_err("user module must not call Iterator.__step");
    assert_eq!(err.code, "E1022", "{}: {}", err.code, err.message);
}

#[test]
fn pr71_phase4_state_machine_seq_constant_allocs_and_collection_iterators() {
    let source = r#"def seq_pipeline_stats :: i64 -> (i64 * i64) = \n ->
    let mark = Alloc.snapshot ()
    let seq =
        Seq.unfold (\i -> if i < n then Maybe.Some (i, i + 1) else Maybe.None) 0
        |> Seq.map (\x -> x * 2)
        |> Seq.filter (\x -> (deref x) % 4 == 0)
    let mut sum = 0
    for v in seq do sum += v
    let used = Alloc.since mark
    (sum, used.allocs)

def seq_early_break_strings :: i64 -> i64 = \n ->
    let seq =
        Seq.unfold (\i -> if i < n then Maybe.Some ($"item-{i}", i + 1) else Maybe.None) 0
        |> Seq.map (\s -> s + "!")
        |> Seq.filter (\s -> s.length > 6)
    let mut taken = 0
    for s in seq do
        taken += s.length
        if taken >= 15 then break
    taken

test "seq pipeline allocates constant boxes independent of length" =
    let (sum10, allocs10) = seq_pipeline_stats 10
    let (sum200, allocs200) = seq_pipeline_stats 200
    // sum of 0, 4, 8, 12, 16 = 40; sum of 0, 4, ..., 396 = 100 * 198 = 19800.
    Test.is_true (sum10 == 40 && sum200 == 19800 && allocs10 == allocs200 && allocs10 <= 4)

test "seq early break drops owned string state cleanly" =
    let mark = Alloc.snapshot ()
    let total = seq_early_break_strings 50
    let used = Alloc.since mark
    // "item-0!" (7) + "item-1!" (7) + "item-2!" (7) = 21
    Test.is_true (total == 21 && used.allocs == used.frees)

test "Seq.of_iter adapts collection iterators and Iter.range" =
    let v = Vec.of_array [1, 2, 3]
    let m = Map.empty() |> Map.insert "a" 10 |> Map.insert "b" 20
    let s = Set.empty() |> Set.insert 4 |> Set.insert 5
    let hm = HashMap.empty() |> HashMap.insert "x" 7 |> HashMap.insert "y" 8
    let hs = HashSet.empty() |> HashSet.insert 9 |> HashSet.insert 11
    let sv: SmallVec<i64, 4> = SmallVec.of_array [2, 3]
    let mut ar: Arena<i64> = Arena.empty()
    let _h1 = Arena.insert 6 (ref mut ar)
    let pq = PriorityQueue.of_array [("k", 12)]

    let mut total = 0
    for x in Seq.of_iter (Vec.iter v) do total += deref x
    for (_k, val) in Seq.of_iter (Map.iter m) do total += deref val
    for k in Seq.of_iter (Set.iter s) do total += deref k
    for (_k, val) in Seq.of_iter (HashMap.iter hm) do total += deref val
    for k in Seq.of_iter (HashSet.iter hs) do total += deref k
    for x in Seq.of_iter (SmallVec.iter sv) do total += deref x
    for (_h, val) in Seq.of_iter (Arena.iter ar) do total += deref val
    for (_e, p) in Seq.of_iter (PriorityQueue.iter pq) do total += deref p
    for i in Seq.of_iter (Iter.range 1 4) do total += i
    // 6 + 30 + 9 + 15 + 20 + 5 + 6 + 12 + 6 = 109
    Test.is_true (total == 109)

test "for over collection iterators allocates zero heap memory" =
    let v = Vec.of_array [1, 2, 3, 4, 5]
    let m = Map.empty() |> Map.insert 1 10 |> Map.insert 2 20
    let s = Set.empty() |> Set.insert 3 |> Set.insert 4
    let hm = HashMap.empty() |> HashMap.insert 5 50
    let hs = HashSet.empty() |> HashSet.insert 6
    let sv: SmallVec<i64, 4> = SmallVec.of_array [7, 8]
    let mut ar: Arena<i64> = Arena.empty()
    let _h = Arena.insert 9 (ref mut ar)
    let pq = PriorityQueue.of_array [("p", 10)]
    let mark = Alloc.snapshot ()
    let mut total = 0
    for x in Vec.iter v do total += deref x
    for (_k, val) in Map.iter m do total += deref val
    for k in Set.iter s do total += deref k
    for (_k, val) in HashMap.iter hm do total += deref val
    for k in HashSet.iter hs do total += deref k
    for x in SmallVec.iter sv do total += deref x
    for (_h, val) in Arena.iter ar do total += deref val
    for (_e, p) in PriorityQueue.iter pq do total += deref p
    let used = Alloc.since mark
    // 15 + 30 + 7 + 50 + 6 + 15 + 9 + 10 = 142
    Test.is_true (total == 142 && used.allocs == 0 && used.bytes == 0)
"#;
    run_native_and_wasm(source, 4);

    let ir_mod = analyze(
        "let s = Seq.unfold (\\i -> if i < 10 then Maybe.Some (i, i + 1) else Maybe.None) 0\n\
         Seq.to_array (Seq.filter (\\x -> deref x % 2 == 0) (Seq.map (\\x -> x * 2) s))",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir1 = llvm::emit_target(&ir_mod, llvm::Entry::Library, wasm).unwrap();
        let ir2 = llvm::emit_target(&ir_mod, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(ir1, ir2, "deterministic Seq.__state IR (wasm={wasm})");
        assert!(
            ir1.contains("@tz.desc.seq_state."),
            "missing state desc:\n{ir1}"
        );
    }

    let err = tsuzuri::analyze_with_edition(
        "Seq.__state (\\x -> Maybe.Some (x, x)) 0",
        tsuzuri::syntax::Edition::LATEST,
    )
    .expect_err("user module must not call Seq.__state");
    assert_eq!(err.code, "E1022", "{}: {}", err.code, err.message);
}

#[test]
fn gc79_seq_hidden_state_capture_check() {
    let race_rc = r#"def owners :: ref Rc<i64> -> i64 -> Seq<i64> = \cell count ->
    Seq.unfold (\state ->
        match state with
        | (mine, held, left) ->
            if left == 0 then Maybe.None
            else
                let next = Vec.push_owned (Rc.share (ref mine)) held
                Maybe.Some (1, (mine, next, left - 1))) (Rc.share cell, Vec.empty(), count)

def total :: own Seq<i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += x
    sum

export def race :: i64 -> i64 = \count ->
    let cell = Rc.new 7
    let mine = owners (ref cell) count
    let theirs = owners (ref cell) count
    let done = Channel.make 1
    let sender = Channel.share (ref done)
    tzroutine { Channel.send (ref sender) (total theirs) }
    let first = total mine
    let second = Channel.recv (ref done) |> Maybe.or 0
    if first == second then Rc.strong_count (ref cell) else -1

def main :: unit -> i32 = \() ->
    do! IO.puts $"owners {race 400000}"
    0"#;

    let rejected = [
        ("race_rc", race_rc, "capture_rc_in_function_value"),
        (
            "unfold_rc",
            "let seq = Seq.unfold (\\state -> match state with | (cell, left) -> if left == 0 then Maybe.None else Maybe.Some (Rc.strong_count (ref cell), (cell, left - 1))) (Rc.new 7, 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_rc_in_function_value",
        ),
        (
            "unfold_vec_rc",
            "let seq = Seq.unfold (\\state -> match state with | (items, left) -> if left == 0 then Maybe.None else Maybe.Some (Vec.len (ref items), (items, left - 1))) (Vec.of_array [Rc.new 7], 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_rc_in_function_value",
        ),
        (
            "of_iter_rc",
            "record RcIter { cell: Rc<i64>, left: i64 }\ninstance Iterator<RcIter, i64> {\n    fn next self =\n        if self.left == 0 then Maybe.None\n        else\n            self.left = self.left - 1\n            Maybe.Some (Rc.strong_count (ref self.cell))\n}\nlet seq = Seq.of_iter (RcIter { cell: Rc.new 7, left: 1 })\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_rc_in_function_value",
        ),
        (
            "map_rc",
            "let seq = Seq.map (\\cell -> Rc.strong_count (ref cell)) (Seq.once (Rc.new 7))\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_rc_in_function_value",
        ),
        (
            "filter_rc",
            "let seq = Seq.filter (\\cell -> Rc.strong_count (ref (deref cell)) > 0) (Seq.once (Rc.new 7))\nlet mut sum = 0\nfor x in seq do sum += Rc.strong_count (ref x)\nsum",
            "capture_rc_in_function_value",
        ),
        (
            "unfold_drop_record",
            "record Token { id: i64 }\ninstance Drop<Token> {\n    fn drop _self = ()\n}\nlet token = Token { id: 1 }\nlet seq = Seq.unfold (\\state -> match state with | (tok, left) -> if left == 0 then Maybe.None else Maybe.Some (tok.id, (tok, left - 1))) (token, 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_exclusive_in_reusable_function",
        ),
        (
            "unfold_owned_fn",
            "let g = \\() -> 1\nlet seq = Seq.unfold (\\state -> match state with | (f, left) -> if left == 0 then Maybe.None else Maybe.Some (Owned.call (ref f) (), (f, left - 1))) (Owned.function g, 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_exclusive_in_reusable_function",
        ),
        (
            "unfold_mutex",
            "let seq = Seq.unfold (\\state -> match state with | (m, left) -> if left == 0 then Maybe.None else Maybe.Some (Mutex.with_lock (ref m) (\\x -> deref x), (m, left - 1))) (Mutex.create 1, 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_sync_primitive_in_function_value",
        ),
        (
            "unfold_atomic",
            "let seq = Seq.unfold (\\state -> match state with | (a, left) -> if left == 0 then Maybe.None else Maybe.Some (Atomic.load (ref a), (a, left - 1))) (Atomic.create 1, 1)\nlet mut sum = 0\nfor x in seq do sum += x\nsum",
            "capture_sync_primitive_in_function_value",
        ),
    ];

    for (name, source, expected_kind) in rejected {
        let error = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::LATEST)
            .expect_err(&format!(
                "{name} must be rejected with E1005 ({expected_kind})"
            ));
        assert_eq!(
            error.code, "E1005",
            "{name}: {}: {}",
            error.code, error.message
        );
        assert_eq!(
            error.kind,
            Some(expected_kind),
            "{name}: {}: {}",
            error.code,
            error.message
        );
    }

    let accepted_portable = r#"test "unfold with i64, string, and Arc states are accepted" =
    let s_int = Seq.unfold (\n -> if n < 4 then Maybe.Some (n, n + 1) else Maybe.None) 0
    let mut sum = 0
    for x in s_int do sum += x

    let s_str = Seq.unfold (\s -> if s.length < 3 then Maybe.Some (s.length, s + "a") else Maybe.None) ""
    let mut len_sum = 0
    for x in s_str do len_sum += x

    let cell = Arc.new 42
    let s_arc = Seq.unfold (\state ->
        match state with
        | (a, left) ->
            if left == 0 then Maybe.None
            else Maybe.Some (Arc.strong_count (ref a), (a, left - 1))) (Arc.share (ref cell), 2)
    let mut arc_sum = 0
    for x in s_arc do arc_sum += x

    Test.is_true (sum == 6 && len_sum == 3 && arc_sum == 4 && Arc.strong_count (ref cell) == 1)

test "Seq.of_iter over Vec.iter (ref v) is accepted" =
    let v = Vec.of_array [3, 4, 5]
    let mut sum = 0
    for x in Seq.of_iter (Vec.iter (ref v)) do sum += deref x
    Test.is_true (sum == 12)
"#;
    run_native_and_wasm(accepted_portable, 2);

    let accepted_tzroutine = r#"def owners_arc :: ref Arc<i64> -> i64 -> Seq<i64> = \cell count ->
    Seq.unfold (\state ->
        match state with
        | (mine, held, left) ->
            if left == 0 then Maybe.None
            else
                let next = Vec.push_owned (Arc.share (ref mine)) held
                Maybe.Some (1, (mine, next, left - 1))) (Arc.share cell, Vec.empty(), count)

def total :: own Seq<i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += x
    sum

def race_arc :: i64 -> i64 = \count ->
    let cell = Arc.new 7
    let mine = owners_arc (ref cell) count
    let theirs = owners_arc (ref cell) count
    let done = Channel.make 1
    let sender = Channel.share (ref done)
    tzroutine { Channel.send (ref sender) (total theirs) }
    let first = total mine
    let second = Channel.recv (ref done) |> Maybe.or 0
    if first == second then Arc.strong_count (ref cell) else -1

test "Seq.unfold and Seq.map over i64 move into tzroutine" =
    let seq =
        Seq.unfold (\n -> if n < 5 then Maybe.Some (n, n + 1) else Maybe.None) 0
        |> Seq.map (\n -> n * 10)
    let done = Channel.make 1
    let sender = Channel.share (ref done)
    tzroutine { Channel.send (ref sender) (total seq) }
    Test.is_true ((Channel.recv (ref done) |> Maybe.or (-1)) == 100)

test "Arc race equivalent always leaves strong_count 1" =
    for _i in 0 .. 3 do
        Test.is_true (race_arc 500 == 1)
"#;
    let module =
        tsuzuri::analyze_with_edition(accepted_tzroutine, tsuzuri::syntax::Edition::LATEST)
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for optimization in [0, 3] {
        let report = tsuzuri::driver::run_tests(
            &module,
            &tsuzuri::driver::TestOptions {
                target: tsuzuri::driver::Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!("Native -O{optimization}: {}: {}", error.code, error.message)
        });
        assert_eq!(report.results.len(), 2, "Native -O{optimization}");
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "Native -O{optimization} '{}': {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

#[test]
fn gc77_captured_seq_closure_clone_and_stack_bound() {
    let source = r#"def total :: own Seq<i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += x
    sum

def total_ref :: own Seq<ref i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += deref x
    sum

def total_str :: own Seq<string> -> i64 = \items ->
    let mut sum = 0
    for s in items do sum += s.length
    sum

def add_total :: own Seq<i64> -> i64 -> i64 = \items extra ->
    total items + extra

record Runner { run: unit -> i64 }

test "captured seq from all 8 state constructors survives two calls" =
    let arr = [1, 2, 3]
    let lst = [|4, 5, 6|]

    let s_unfold = Seq.unfold (\n -> if n < 4 then Maybe.Some (n, n + 1) else Maybe.None) 1
    let f_unfold = \k -> total s_unfold * k

    let s_map = Seq.map (\n -> n * 2) (Seq.once 21)
    let f_map = \k -> total s_map * k

    let s_filter = Seq.filter (\n -> deref n > 0) (Seq.once 7)
    let f_filter = \k -> total s_filter * k

    let s_of_iter = Seq.of_iter (Iter.range 1 4)
    let f_of_iter = \k -> total s_of_iter * k

    let s_arr = Array.to_seq (ref arr)
    let f_arr = \k -> total s_arr * k

    let s_arr_r = Array.to_seqr (ref arr)
    let f_arr_r = \k -> total_ref s_arr_r * k

    let s_list = List.to_seq (ref lst)
    let f_list = \k -> total s_list * k

    let s_list_r = List.to_seqr (ref lst)
    let f_list_r = \k -> total_ref s_list_r * k

    Test.is_true (
        f_unfold 1 == 6 && f_unfold 10 == 60
        && f_map 1 == 42 && f_map 10 == 420
        && f_filter 1 == 7 && f_filter 3 == 21
        && f_of_iter 1 == 6 && f_of_iter 5 == 30
        && f_arr 1 == 6 && f_arr 2 == 12
        && f_arr_r 1 == 6 && f_arr_r 4 == 24
        && f_list 1 == 15 && f_list 2 == 30
        && f_list_r 1 == 15 && f_list_r 3 == 45
    )

def make_items :: unit -> Seq<i64> = \() ->
    Seq.unfold (\n -> if n < 4 then Maybe.Some (n, n + 1) else Maybe.None) 1

test "captured seq works across clone, record, callback, partial, loop, and array" =
    // 1. Clone without calling.
    let items1 = make_items ()
    let f = \() -> total items1
    let g = f
    let pair = (f, g)
    let pair_sum = match pair with | (a, b) -> a () + b ()

    // 2. Clone a record holding the closure.
    let items2 = make_items ()
    let r1 = Runner { run: \() -> total items2 }
    let r2 = r1
    let rec_sum = r1.run () + r2.run ()

    // 3. Library callback.
    let items3 = make_items ()
    let mapped = Array.map (\x -> total items3 * x) [1, 2, 3]
    let cb_sum = mapped[0] + mapped[1] + mapped[2]

    // 4. Partial application called twice.
    let add = add_total (make_items ())
    let part_sum = add 1 + add 10

    // 5. Called once per iteration in a loop.
    let items5 = make_items ()
    let h = \() -> total items5
    let mut loop_sum = 0
    for _i in 0 .. 2 do loop_sum += h ()

    // 6. Stored in an array and called once each.
    let items6 = make_items ()
    let k = \() -> total items6
    let fs = [k, k]
    let mut arr_sum = 0
    for cb in fs do arr_sum += cb ()

    // 12, 12, 36, 23, 18, 12
    Test.is_true (
        pair_sum == 12
        && rec_sum == 12
        && cb_sum == 36
        && part_sum == 23
        && loop_sum == 18
        && arr_sum == 12
    )

def nested_string_counts :: unit -> (i64 * i64) = \() ->
    let s =
        Seq.unfold (\n -> if n < 3 then Maybe.Some ($"x{n}", n + 1) else Maybe.None) 0
        |> Seq.map (\t -> t + "!")
        |> Seq.map (\t -> t + "?")
    let count = \() -> total_str s
    let first = count ()
    let second = count ()
    (first, second)

test "nested string Seq.map captured and called twice balances allocs and frees" =
    let mark = Alloc.snapshot ()
    let (first, second) = nested_string_counts ()
    let used = Alloc.since mark
    // 3 items * len("x0!?") = 12 each
    Test.is_true (first == 12 && second == 12 && used.allocs == used.frees)

test "single-call captured seq alongside Arc and Channel succeeds" =
    let show = \items ->
        let sum = total items
        let ch = Channel.make 1
        Channel.send (ref ch) sum
        Channel.recv (ref ch) |> Maybe.or (-1)
    let items = Seq.unfold (\n -> if n < 4 then Maybe.Some (n, n + 1) else Maybe.None) 0
    let read = \() -> show items
    let cell = Arc.new 1
    Test.is_true (read () == 6 && Arc.strong_count (ref cell) == 1)
"#;
    run_native_and_wasm(source, 4);

    // Every `@tz.desc.seq_state.*` descriptor must populate a non-null `@tz.seq.clone.*` slot.
    let ir_mod = analyze(
        "let s = Seq.unfold (\\i -> if i < 4 then Maybe.Some (i, i + 1) else Maybe.None) 0\n\
         let f = \\() -> Seq.to_array (Seq.map (\\x -> x * 2) s)\n\
         (f ()).length + (f ()).length",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ir_mod, llvm::Entry::Library, wasm).unwrap();
        let desc_lines: Vec<&str> = ir
            .lines()
            .filter(|line| line.starts_with("@tz.desc.seq_state."))
            .collect();
        assert!(
            !desc_lines.is_empty(),
            "missing seq_state descriptor (wasm={wasm})"
        );
        for line in desc_lines {
            assert!(
                line.contains("ptr @tz.seq.clone.") && !line.contains("ptr null"),
                "seq_state descriptor must have non-null clone slot (wasm={wasm}):\n{line}"
            );
        }
    }

    // Nested Seq.map drop inside tzroutine must keep default stack (`@tsuzuri_tz_go`).
    let nested_source = r#"def nested :: i64 -> Seq<i64> = \depth ->
    let mut items = Seq.once 1i64
    for _ in 0 ..< depth do items = Seq.map (\x -> x + 1) items
    items

def drop_it :: own Seq<i64> -> unit = \_ -> ()

def main :: Array<string> -> i32 = \args ->
    tzroutine { drop_it (nested (3000 + args.length)) }
    0"#;
    let nested_mod = tsuzuri::analyze_with_edition(nested_source, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let nested_ir = llvm::emit_target(&nested_mod, llvm::Entry::Library, false).unwrap();
    assert!(
        nested_ir.contains("call void @tsuzuri_tz_go("),
        "nested seq drop tzroutine must use @tsuzuri_tz_go:\n{nested_ir}"
    );
    assert!(
        !nested_ir.contains("@tsuzuri_tz_spawn_sized"),
        "nested seq drop tzroutine must not use @tsuzuri_tz_spawn_sized:\n{nested_ir}"
    );
}

#[test]
fn pr83_unfold_and_disjoint_field_calls_borrow_step_closure() {
    let source = r#"
record WalkIter { state: i64, step: ref mut i64 -> Maybe<i64> }

instance Iterator<WalkIter, i64> {
    fn next self = self.step (ref mut self.state)
}

record Walk { state: i64, step: ref mut i64 -> i64 }
record Node { n: i64, step: ref mut Node -> i64 }

def unfold_sum :: i64 -> i64 -> i64 = \steps size ->
    let table = Array.init size (\i -> i * 3)
    Iter.unfold (\i ->
        if deref i >= steps then Maybe.None
        else
            deref i = deref i + 1
            Maybe.Some table[deref i % table.length]) 0
    |> Iter.fold (\a b -> a + b) 0

def walk_sum :: i64 -> i64 -> i64 = \steps size ->
    let table = Array.init size (\i -> i * 3)
    let iter = WalkIter { state: 0, step: \i ->
        if deref i >= steps then Maybe.None
        else
            deref i = deref i + 1
            Maybe.Some table[deref i % table.length] }
    Iter.fold (\a b -> a + b) 0 iter

def replaced :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 10)
    let mut w = Walk { state: 1, step: \i -> table[deref i] }
    let before = w.step ({ w.step = \i -> 0 - deref i; ref mut w.state })
    let after = w.step (ref mut w.state)
    before * 100 + after

def whole :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 10)
    let mut node = Node { n: 1, step: \(current: ref mut Node) ->
        current.step = \(other: ref mut Node) -> 0 - other.n
        table[current.n] }
    let before = node.step (ref mut node)
    let after = node.step (ref mut node)
    before * 100 + after

test "pr83 unfold and walk allocation count does not grow with steps" =
    let s1 = Alloc.snapshot ()
    let sum_u100 = unfold_sum 100 16
    let u100 = Alloc.since s1
    let s2 = Alloc.snapshot ()
    let sum_u1000 = unfold_sum 1000 16
    let u1000 = Alloc.since s2
    let s3 = Alloc.snapshot ()
    let sum_w100 = walk_sum 100 16
    let w100 = Alloc.since s3
    let s4 = Alloc.snapshot ()
    let sum_w1000 = walk_sum 1000 16
    let w1000 = Alloc.since s4
    Test.is_true (u100.allocs == u1000.allocs && u1000.allocs <= 2)
    Test.is_true (w100.allocs == w1000.allocs && w1000.allocs <= 2)
    Test.is_true (sum_u100 == sum_w100 && sum_u1000 == sum_w1000)

test "pr83 mutating arguments still clone callee before evaluation" =
    Test.is_true (replaced 3 == 999 && whole 3 == 999)
"#;
    run_native_and_wasm(source, 2);
}
