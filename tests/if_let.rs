//! NS06: `if let` and `elif let` conditional pattern bindings across ordinary code,
//! computation expressions, `const def`, ownership/borrowing, `W1003`, and `tsuzuri fmt`.

use tsuzuri::formatter::format_source;
use tsuzuri::syntax::{Edition, SourceKind};
use tsuzuri::{analyze, analyze_with_edition, llvm};

#[test]
fn if_let_evaluates_and_moves_like_two_arm_match() {
    let if_let_src = r#"def greet :: own Maybe<string> -> string = \name ->
    if let Some text = name when text.length > 0 then
        $"Hello, {text}!"
    else
        "Hello!"
greet (Some "world")
"#;
    let match_src = r#"def greet :: own Maybe<string> -> string = \name ->
    match name with
    | Some text when text.length > 0 -> $"Hello, {text}!"
    | _ -> "Hello!"
greet (Some "world")
"#;
    for edition in [Edition::E2026, Edition::E2027] {
        let if_let_mod = analyze_with_edition(if_let_src, edition).unwrap();
        let match_mod = analyze_with_edition(match_src, edition).unwrap();
        let if_let_ir = llvm::emit(&if_let_mod, llvm::Entry::Library).unwrap();
        let match_ir = llvm::emit(&match_mod, llvm::Entry::Library).unwrap();
        assert_eq!(if_let_ir, match_ir, "{edition:?}");
        assert_eq!(
            llvm::emit_target(&if_let_mod, llvm::Entry::Library, true).unwrap(),
            llvm::emit_target(&match_mod, llvm::Entry::Library, true).unwrap(),
            "{edition:?}"
        );
    }

    // Shared borrow scrutinee binds read-only view; original value remains usable after, and
    // original owned value remains usable in `else` when `when` guard is false.
    let borrow_and_guard_else = r#"def inspect :: ref Maybe<string> -> i64 = \m ->
    if let Some text = deref m when text.length > 2 then
        text.length
    else
        0

def keep_on_failed_guard :: own Maybe<string> -> i64 = \m ->
    if let Some s = m when s.length > 10 then
        s.length
    else
        match m with
        | Some rest -> rest.length
        | None -> -1

let mut acc = 0
if let Some n = Some 5 then
    acc = acc + n
if let Some x = Some 7 {
    acc = acc + x
} else {
    acc = acc - 1
}
let u: (i64 | string) = "abc"
let tag_len = if let :? string as s = u then s.length else 0
let or_pat = if let Some a | Some a = Some 9 then a else 0
acc + inspect (ref (Some "hello")) + keep_on_failed_guard (Some "hi") + tag_len + or_pat
"#;
    for edition in [Edition::E2026, Edition::E2027] {
        analyze_with_edition(borrow_and_guard_else, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
    }

    // Moving a non-Copy pattern binding inside `when` guard is rejected just like `match`.
    let bad_guard_move = r#"def take :: own string -> bool = \_s -> true
def bad :: own Maybe<string> -> i64 = \m ->
    if let Some s = m when take s then s.length else 0
bad (Some "x")
"#;
    let err = analyze_with_edition(bad_guard_move, Edition::E2027).unwrap_err();
    assert!(
        matches!(err.code, "E1012" | "E1014"),
        "{}: {}",
        err.code,
        err.message
    );

    // Pattern bindings are not in scope in `else` or after `if let`.
    let leaked_in_else = "if let Some x = Some 1 then x else x\n";
    assert_eq!(analyze(leaked_in_else).unwrap_err().code, "E1002");
}

#[test]
fn elif_chains_mix_boolean_and_let_conditions() {
    let source = r#"def classify :: bool -> Maybe<i64> -> Result<string, i64> -> i64 = \flag m r ->
    let inline = if flag then 1 else if let Some z = m then z else 0
    let braced = if flag { 1 } else if let Some z = m { z } else { 0 }
    let chain =
        if flag then
            100
        elif let Some n = m when n > 0 then
            n * 10
        elif let Ok s = deref r then
            s.length
        elif let Error code = deref r then
            -code
        else
            0
    inline + braced + chain
classify false None (Ok "abcd")
"#;
    let module = analyze_with_edition(source, Edition::E2027).unwrap();
    assert!(module.warnings.is_empty(), "{:?}", module.warnings);
    llvm::emit(&module, llvm::Entry::Library).unwrap();
}

#[test]
fn if_let_works_in_computations_and_const_def() {
    let source = r#"const def unwrap_pos :: Maybe<i64> -> i64 = \m ->
    if let Some n = m when n > 0 then n * 2 else 1

const C1: i64 = unwrap_pos (Some 21)
const C2: i64 = unwrap_pos (Some (-3))

def maybe_chain :: Maybe<i64> -> Maybe<i64> = \m ->
    Maybe {
        if let Some x = m when x > 0 then
            let! y = Some (x + 1)
            return y
        else
            return 0
    }

def io_unit_chain :: Maybe<i64> -> IO<i64> = \m ->
    IO {
        if let Some x = m when x > 0 then
            do! IO.pure ()
        return 1
    }

def result_chain :: Result<i64, string> -> Result<i64, string> = \r ->
    Result {
        if let Ok v = r then
            return v + 10
        else
            return 0
    }

def io_chain :: own Maybe<string> -> IO<i64> = \m ->
    IO {
        if let Some s = m then
            do! IO.pure ()
            return s.length
        else
            return 0
    }

C1 + C2 + Maybe.default_value 0 (maybe_chain (Some 4)) + Result.default_value 0 (result_chain (Ok 5))
"#;
    for edition in [Edition::E2026, Edition::E2027] {
        let module = analyze_with_edition(source, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        llvm::emit(&module, llvm::Entry::Console).unwrap();
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }
}

#[test]
fn irrefutable_if_let_warns_w1003_and_formatter_is_idempotent() {
    let with_else = "let pair = (10, 20)\nif let (a, b) = pair then a + b else 0\n";
    let m1 = analyze_with_edition(with_else, Edition::E2027).unwrap();
    assert_eq!(m1.warnings.len(), 1, "{:?}", m1.warnings);
    assert_eq!(m1.warnings[0].code, "W1003");
    assert!(m1.warnings[0].message.contains("irrefutable 'if let'"));
    assert_eq!(m1.warnings[0].span.start, with_else.rfind("0").unwrap());

    let without_else =
        "let pair = (10, 20)\nlet mut s = 0\nif let (a, b) = pair then s = a + b\ns\n";
    let m2 = analyze_with_edition(without_else, Edition::E2027).unwrap();
    assert_eq!(m2.warnings.len(), 1, "{:?}", m2.warnings);
    assert_eq!(m2.warnings[0].code, "W1003");
    assert_eq!(
        m2.warnings[0].span.start,
        without_else.find("(a, b)").unwrap()
    );

    let formatted_sample = r#"def demo :: bool -> Maybe<i64> -> Maybe<string> -> i64 = \flag a b ->
    if flag then
        1
    elif let Some n = a when n > 0 then
        n
    elif let Some text = b then
        text.length
    else
        0
"#;
    let once = format_source("Main.tz", formatted_sample, SourceKind::Code).unwrap();
    assert!(
        once.formatted
            .contains("elif let Some n = a when n > 0 then")
    );
    assert!(once.formatted.contains("elif let Some text = b then"));
    let twice = format_source("Main.tz", &once.formatted, SourceKind::Code).unwrap();
    assert_eq!(once.formatted, twice.formatted);
}

#[test]
fn b17_while_let_matches_while_true_match_ir_and_ownership() {
    let while_let_src = r#"def drain_sum :: ref [i64] -> i64 = \xs ->
    let mut i = 0
    let mut total = 0
    let next = \idx ->
        if idx < xs.length then Some xs[idx] else None
    while let Some v = next i when v >= 0 do
        i += 1
        if v == 0 then continue
        if v > 100 then break
        total += v
    total
drain_sum (ref [3, 0, 7, 200, 9])
"#;
    let manual_src = r#"def drain_sum :: ref [i64] -> i64 = \xs ->
    let mut i = 0
    let mut total = 0
    let next = \idx ->
        if idx < xs.length then Some xs[idx] else None
    while true do
        match next i with
        | Some v when v >= 0 ->
            i += 1
            if v == 0 then continue
            if v > 100 then break
            total += v
        | _ -> break
    total
drain_sum (ref [3, 0, 7, 200, 9])
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let wl_mod = analyze_with_edition(while_let_src, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        let manual_mod = analyze_with_edition(manual_src, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(wl_mod.warnings.is_empty(), "{:?}", wl_mod.warnings);
        assert_eq!(
            llvm::emit(&wl_mod, llvm::Entry::Library).unwrap(),
            llvm::emit(&manual_mod, llvm::Entry::Library).unwrap(),
            "{edition:?}"
        );
        assert_eq!(
            llvm::emit_target(&wl_mod, llvm::Entry::Library, true).unwrap(),
            llvm::emit_target(&manual_mod, llvm::Entry::Library, true).unwrap(),
            "{edition:?}"
        );
    }

    // Brace form, OR pattern, anonymous union `: ? T as s`, closure capture, and C19 `Iter.next`.
    let combined = r#"@no_alloc
def scan_pairs :: ref [ubyte] -> i64 = \input ->
    let mut it = Iter.split_byte ','B input
    let mut acc = 0
    while let Some head = Iter.next (ref mut it) when head.length > 0 do
        let hlen = head.length
        if let Some val = Iter.next (ref mut it) then
            acc += hlen * 10 + val.length
        else
            acc += hlen
    acc

def mixed_forms :: i64 -> i64 = \seed ->
    let mut n = seed
    let mut acc = 0
    while let Some a | Some a = (if n > 0 then Some n else None) {
        acc += a
        n -= 1
    }
    let step = \k ->
        let out: (i64 | string) =
            if k == 0 then "ab"
            elif k == 1 then "cde"
            else 0
        out
    let mut pos = 0
    let mut chars = 0
    while let :? string as s = step pos do
        let f = \k -> s.length + k
        chars += f 1
        pos += 1
    acc + chars + scan_pairs [97i8u, 44i8u, 98i8u, 99i8u, 44i8u, 100i8u]
mixed_forms 4
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let m = analyze_with_edition(combined, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        llvm::emit(&m, llvm::Entry::Library).unwrap();
    }

    // Moving a non-Copy pattern binding inside `when` guard is rejected, and pattern bindings do not leak.
    let bad_guard_move = r#"def take :: own string -> bool = \_s -> true
def bad :: unit -> i64 = \() ->
    let mut done = false
    while let Some s = (if done then None else Some "hi") when take s do
        done = true
    0
bad ()
"#;
    let err = analyze_with_edition(bad_guard_move, Edition::E2027).unwrap_err();
    assert!(
        matches!(err.code, "E1012" | "E1014"),
        "{}: {}",
        err.code,
        err.message
    );
    let leaked_after = "let mut m = Some 1\nwhile let Some x = m do m = None\nx\n";
    assert_eq!(analyze(leaked_after).unwrap_err().code, "E1002");

    // Effect analysis: `@terminates` rejects `while let` with `E1031` (`diverge`).
    let terminates_err = r#"@terminates
def spin :: Maybe<i64> -> i64 = \m ->
    let mut cur = m
    while let Some x = cur do
        cur = if x > 0 then Some (x - 1) else None
    0
spin (Some 2)
"#;
    assert_eq!(
        analyze_with_edition(terminates_err, Edition::E2027)
            .unwrap_err()
            .code,
        "E1031"
    );
}

#[test]
fn b17_while_let_in_const_def_and_computations() {
    let source = r#"const def pop_weighted :: [i64] -> i64 = \items ->
    let mut idx = items.length - 1
    let mut sum = 0
    let mut weight = 1
    while let Some x = (if idx >= 0 && idx < items.length then Some items[idx] else None) when x >= 0 do
        idx -= 1
        if x == 0 then continue
        sum += x * weight
        weight += 1
        if weight > 4 then break
    sum

const C_SUM: i64 = pop_weighted [10, 20, 0, 3, 5]

def io_loop :: [i64] -> IO<i64> = \items ->
    IO {
        let mut v = Vec.of_array items
        let mut acc = 0
        while let Some x = Vec.pop_mut (ref mut v) when x > 0 do
            let! bonus = IO.pure 1
            if x == 99 then break
            acc += x + bonus
        return acc
    }

def next_step :: ref Arc<Atomic<i64>> -> Maybe<i64> = \c ->
    let prev = Atomic.fetch_add (Arc.get c) (-1)
    if prev > 0 then Some prev else None

def result_loop :: Arc<Atomic<i64>> -> Result<i64, string> = \c ->
    Result {
        while let Some x = next_step (ref c) when x >= 0 do
            let! _ = if x == 13 then Error "bad" else Ok ()
        return 7
    }

def maybe_loop :: Arc<Atomic<i64>> -> Maybe<i64> = \c ->
    Maybe {
        while let Some x = next_step (ref c) {
            let! _ = if x > 0 then Some () else None
        }
        return 3
    }

let c1 = Arc.new (Atomic.create 3i64)
let c2 = Arc.new (Atomic.create 2i64)
C_SUM + Maybe.default_value 0 (maybe_loop c1) + Result.default_value 0 (result_loop c2)
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let module = analyze_with_edition(source, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(module.warnings.is_empty(), "{:?}", module.warnings);
        llvm::emit(&module, llvm::Entry::Console).unwrap();
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }
}

#[test]
fn b17_while_let_warns_on_irrefutable_pattern_and_unchanged_local() {
    // 1. Irrefutable pattern without guard warns W1003.
    let irrefutable = "def next_pair :: ref mut i64 -> (i64 * i64) = \\n -> { deref n -= 1; (deref n, 1) }\nlet mut c = 3\nlet mut s = 0\nwhile let (a, b) = next_pair (ref mut c) do\n    if a <= 0 then break\n    s += a + b\ns\n";
    let m_irref = analyze_with_edition(irrefutable, Edition::E2027).unwrap();
    assert_eq!(m_irref.warnings.len(), 1, "{:?}", m_irref.warnings);
    assert_eq!(m_irref.warnings[0].code, "W1003");
    assert!(
        m_irref.warnings[0]
            .message
            .contains("irrefutable 'while let'"),
        "{}",
        m_irref.warnings[0].message
    );

    // Guarded irrefutable pattern can terminate via the guard -> no W1003.
    let guarded_irrefutable = "def next_pair :: ref mut i64 -> (i64 * i64) = \\n -> { deref n -= 1; (deref n, 1) }\nlet mut c = 3\nlet mut s = 0\nwhile let (a, b) = next_pair (ref mut c) when a > 0 do\n    s += a + b\ns\n";
    let m_guarded = analyze_with_edition(guarded_irrefutable, Edition::E2027).unwrap();
    assert!(m_guarded.warnings.is_empty(), "{:?}", m_guarded.warnings);

    // 2. Unchanged local condition (mistaken `while let` instead of `if let`) warns W1003.
    for bad_src in [
        "let opt = Some 1\nlet mut total = 0\nwhile let Some x = opt do\n    total += x\ntotal\n",
        "let opt = Some 1\nlet mut total = 0\nwhile let Some x = ref opt do\n    total += x\ntotal\n",
        "let opt = Some 5\nlet mut total = 0\nwhile let Some x = opt when x > 0 do\n    total += x\ntotal\n",
        "let opt = Some 1\nlet mut total = 0\nwhile let Some x = opt do\n    for _i in 0 ..< 2 do\n        break\n    total += x\ntotal\n",
    ] {
        let m = analyze_with_edition(bad_src, Edition::E2027).unwrap();
        assert_eq!(m.warnings.len(), 1, "{bad_src}\n{:?}", m.warnings);
        assert_eq!(m.warnings[0].code, "W1003");
        assert!(
            m.warnings[0]
                .message
                .contains("'while let' condition 'opt' is never updated"),
            "{}",
            m.warnings[0].message
        );
    }

    // 3. Valid loops that update the local, mutate guard state, or `break` produce zero warnings.
    for ok_src in [
        "let mut opt = Some 3\nlet mut total = 0\nwhile let Some x = opt do\n    total += x\n    opt = if x > 1 then Some (x - 1) else None\ntotal\n",
        "def step :: ref mut Maybe<i64> -> unit = \\slot -> deref slot = None\nlet mut opt = Some 3\nlet mut total = 0\nwhile let Some x = opt do\n    total += x\n    step (ref mut opt)\ntotal\n",
        "let opt = Some 3\nlet mut total = 0\nwhile let Some x = opt do\n    total += x\n    if total >= 3 then break\ntotal\n",
        "let opt = Some 4\nlet mut i = 0\nwhile let Some n = opt when i < n do\n    i += 1\ni\n",
        "record Counter { rem: i64 }\ndef dec :: ref mut Counter -> unit = \\c -> c.rem -= 1\ndef run :: ref mut Maybe<Counter> -> i64 = \\m ->\n    let mut steps = 0\n    while let Some c = m when c.rem > 0 do\n        dec c\n        steps += 1\n    steps\n0\n",
        "union Holder = Boxed of Maybe<i64>\ndef clear :: ref mut Maybe<i64> -> unit = \\s -> deref s = None\ndef take_boxed :: ref mut Holder -> i64 = \\h ->\n    let mut total = 0\n    while let Boxed (Some _ as slot) = h do\n        clear slot\n        total += 1\n    total\ndef take_and :: ref mut Holder -> i64 = \\h ->\n    let mut total = 0\n    while let Boxed (Some _ & slot) = h do\n        deref slot = None\n        total += 1\n    total\n0\n",
    ] {
        let m = analyze_with_edition(ok_src, Edition::E2027).unwrap();
        assert!(m.warnings.is_empty(), "{ok_src}\n{:?}", m.warnings);
    }
}
