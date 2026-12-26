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

C1 + C2 + Maybe.or 0 (maybe_chain (Some 4)) + Result.or 0 (result_chain (Ok 5))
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
C_SUM + Maybe.or 0 (maybe_loop c1) + Result.or 0 (result_loop c2)
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let module = analyze_with_edition(source, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(module.warnings.is_empty(), "{:?}", module.warnings);
        llvm::emit(&module, llvm::Entry::Console).unwrap();
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    }

    // GD25: custom builder `While` is invoked (not recursive `Combine`), `Combine` is not required,
    // `Delay` is required (`E1018`), owned value stays usable after loop even with shadowing `Arc`/`Atomic`,
    // and irrefutable `while let` inside `Maybe { }` still warns `W1003`.
    let loop_tc = r#"
def Zero :: i64 = 1
def Delay :: own (unit -> i64) -> (unit -> i64) = \f -> f
def Run :: own (unit -> i64) -> i64 = \f -> f ()
def Combine :: i64 -> own (unit -> i64) -> i64 = \first rest -> first + rest ()
def While :: own (unit -> bool) -> own (unit -> i64) -> i64 = \guard body ->
    let mut total = 0
    while total < 3 && guard () do
        total = total + body ()
    total
"#;
    let loop_no_combine = r#"
def Zero :: i64 = 1
def Delay :: own (unit -> i64) -> (unit -> i64) = \f -> f
def Run :: own (unit -> i64) -> i64 = \f -> f ()
def While :: own (unit -> bool) -> own (unit -> i64) -> i64 = \guard body ->
    let mut total = 0
    while total < 3 && guard () do
        total = total + body ()
    total
"#;
    let loop_no_delay = r#"
def Zero :: i64 = 1
def Run :: own (unit -> i64) -> i64 = \f -> f ()
def While :: own (unit -> bool) -> own (unit -> i64) -> i64 = \guard body ->
    let mut total = 0
    while total < 3 && guard () do
        total = total + body ()
    total
"#;
    let loop_main = r#"
def next :: ref Atomic<i64> -> Maybe<i64> = \left ->
    let n = Atomic.fetch_sub left 1
    if n > 0 then Some n else None
test "gd25 loop" =
    let cell = Atomic.create 10
    let a = ref cell
    let rounds = Loop { while Maybe.is_some (next a) do () }
    let cell2 = Atomic.create 10
    let b = ref cell2
    let rounds_let = Loop { while let Some _ = next b do () }
    assert (rounds == 3 && rounds_let == 3)
"#;
    for tc in [loop_tc, loop_no_combine] {
        let m = tsuzuri::analyze_modules(&[("Loop.tc", tc), ("Main.tz", loop_main)])
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let report =
            tsuzuri::driver::run_tests(&m, &tsuzuri::driver::TestOptions::default()).unwrap();
        assert!(report.results[0].failure.is_none());
    }
    let no_delay_err =
        tsuzuri::analyze_modules(&[("Loop.tc", loop_no_delay), ("Main.tz", loop_main)])
            .expect_err("missing Delay must fail");
    assert_eq!(no_delay_err.code, "E1018", "{}", no_delay_err.message);
    assert!(
        no_delay_err.message.contains("does not define 'Delay'"),
        "{}",
        no_delay_err.message
    );

    let shadow_main = r#"
namespace App
def next :: ref std::Arc<std::Atomic<i64>> -> Maybe<i64> = \count ->
    let n = std::Atomic.fetch_sub (std::Arc.get count) 1
    if n > 0 then Some n else None
def drain :: own std::Arc<std::Atomic<i64>> -> Result<i64, string> = \c ->
    Result {
        while let Some x = next (ref c) do
            do! if x > 0 then Ok () else Error "bad"
        return std::Atomic.load (std::Arc.get (ref c))
    }
test "gd25 shadow" =
    assert (Result.or 0 (drain (std::Arc.new (std::Atomic.create 3))) == -1)
"#;
    let shadow_mod = tsuzuri::analyze_modules(&[
        ("Arc.tz", "namespace App\ndef dummy :: i64 = 1\n"),
        ("Atomic.tz", "namespace App\ndef dummy :: i64 = 2\n"),
        ("Main.tz", shadow_main),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let shadow_report =
        tsuzuri::driver::run_tests(&shadow_mod, &tsuzuri::driver::TestOptions::default()).unwrap();
    assert!(shadow_report.results[0].failure.is_none());

    let irref_maybe = analyze(
        "def f :: i64 -> Maybe<i64> = \\m -> Maybe {\n    while let (a, b) = (m, m) do\n        let _ = a + b\n        do! Some ()\n    return 0\n}\n",
    )
    .unwrap();
    assert!(
        irref_maybe
            .warnings
            .iter()
            .any(|w| w.code == "W1003" && w.message.contains("irrefutable 'while let'")),
        "{:?}",
        irref_maybe.warnings
    );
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

#[test]
fn gd89_while_let_counts_exclusive_slice_updates() {
    // Repro, V1..V15, C1..C5, and D1..D2 produce no W1003 warnings.
    for ok_src in [
        // Repro
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 xs\n    n\n0\n",
        // V1
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.swap_in 0 1 xs\n    n\n0\n",
        // V2
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let p = Array.at_mut 0 xs\n        deref p = 9\n    n\n0\n",
        // V3
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        match Array.try_at_mut 0 xs with\n        | Some p -> deref p = 9\n        | None -> ()\n    n\n0\n",
        // V4
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let (a, _) = Array.split_at_mut 1 xs\n        Array.write 0 9 a\n    n\n0\n",
        // V5
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.sort_mut xs\n    n\n0\n",
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.fill 0 2 9 xs\n    n\n0\n",
        // V6
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        xs |> Array.write 0 9\n    n\n0\n",
        // V7
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        if n > 0 then Array.write 0 9 xs\n    n\n0\n",
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.iter (\\i -> Array.write 0 i xs) [7]\n    n\n0\n",
        // V8
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 (ref mut xs)\n    n\n0\n",
        // V9
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let w = ref mut xs[0..<1]\n        Array.write 0 9 w\n    n\n0\n",
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let s: ref mut [i64..] = ref mut xs\n        s[0] = 9\n    n\n0\n",
        // V10
        "def poke :: ref mut [i64..] -> unit = \\a -> Array.write 0 9 a\ndef f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        poke xs\n    n\n0\n",
        // V11
        "record R { xs: [i64] }\ndef f :: unit -> i64 = \\() ->\n    let mut r = R { xs: [3, 0] }\n    let mut n = 0\n    while let R { xs: [3, _] } = r do\n        n = n + 1\n        Array.write 0 9 r.xs\n    n\n0\n",
        // V12
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = ref xs do\n        n = n + 1\n        Array.write 0 9 xs\n    n\n0\n",
        // V13
        "def f :: ref mut [i64] -> i64 = \\xs ->\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 xs\n    n\n0\n",
        "def f :: ref mut [i64..] -> i64 = \\xs ->\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 xs\n    n\n0\n",
        "record R { xs: [i64] }\ndef f :: ref mut R -> i64 = \\r ->\n    let mut n = 0\n    while let R { xs: [3, _] } = r do\n        n = n + 1\n        Array.write 0 9 r.xs\n    n\n0\n",
        // V14
        "def f :: unit -> i64 = \\() ->\n    let m = Maybe.Some 1\n    let mut ys = [0, 0]\n    let mut n = 0\n    while let Some _ = m when ys[0] < 1 do\n        n = n + 1\n        Array.write 0 5 ys\n    n\n0\n",
        "def f :: unit -> i64 = \\() ->\n    let m = Maybe.Some 1\n    let mut ys: [i64; 2] = [0, 0]\n    let mut n = 0\n    while let Some _ = m when ys[0] < 1 do\n        n = n + 1\n        Array.write 0 5 ys\n    n\n0\n",
        // V15
        "def f :: unit -> IO<i64> = \\() -> IO {\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 xs\n    return n\n}\n0\n",
        // C1..C5
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        xs[0] = 9\n    n\n0\n",
        "def poke :: ref mut [i64] -> unit = \\a -> a[0] = 9\ndef f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        poke xs\n    n\n0\n",
        "def set9 :: ref mut i64 -> unit = \\p -> deref p = 9\ndef f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        set9 (ref mut xs[0])\n    n\n0\n",
        "def poke :: ref mut [i64..] -> unit = \\a -> Array.write 0 9 a\ndef f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let r = ref mut xs\n        poke r\n    n\n0\n",
        "union Holder = Boxed of [i64]\ndef f :: ref mut Holder -> i64 = \\h ->\n    let mut n = 0\n    while let Boxed ([3, _] as xs) = h do\n        n = n + 1\n        Array.write 0 9 xs\n    n\n0\n",
        // D1..D2 (treated as exclusive borrows like `xs[1] = 9`)
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 1 9 xs\n    n\n0\n",
        "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        xs[1] = 9\n    n\n0\n",
        "def look :: ref mut [i64..] -> i64 = \\a -> a[0]\ndef f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + look xs\n    n\n0\n",
    ] {
        let m = analyze_with_edition(ok_src, Edition::E2027)
            .unwrap_or_else(|e| panic!("{ok_src}\n{}: {}", e.code, e.message));
        assert!(m.warnings.is_empty(), "{ok_src}\n{:?}", m.warnings);
    }

    // N1..N5 still emit exactly one W1003 naming the unchanged local.
    for (bad_src, name) in [
        (
            "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n    n\n0\n",
            "xs",
        ),
        (
            "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Debug.print xs[0]\n    n\n0\n",
            "xs",
        ),
        (
            "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        let w = ref xs[0..<1]\n        Debug.print w[0]\n    n\n0\n",
            "xs",
        ),
        (
            "def f :: unit -> i64 = \\() ->\n    let mut xs = [3, 0]\n    let mut ys = [1, 2]\n    let mut n = 0\n    while let [3, _] = xs do\n        n = n + 1\n        Array.write 0 9 ys\n        Debug.print ys[0]\n    n\n0\n",
            "xs",
        ),
        (
            "def f :: unit -> i64 = \\() ->\n    let m = Maybe.Some 1\n    let mut ys = [0, 0]\n    let mut n = 0\n    while let Some _ = m when ys[0] < 1 do\n        n = n + 1\n        Debug.print ys[0]\n    n\n0\n",
            "m",
        ),
    ] {
        let m = analyze_with_edition(bad_src, Edition::E2027)
            .unwrap_or_else(|e| panic!("{bad_src}\n{}: {}", e.code, e.message));
        assert_eq!(m.warnings.len(), 1, "{bad_src}\n{:?}", m.warnings);
        assert_eq!(m.warnings[0].code, "W1003");
        assert!(
            m.warnings[0]
                .message
                .contains(&format!("'while let' condition '{name}' is never updated")),
            "{}",
            m.warnings[0].message
        );
    }
}

#[test]
fn b15_let_else_matches_two_arm_match_ir_and_handles_flat_chains() {
    let let_else_src = r#"union Resp = Bulk of [ubyte] | IntReply of i64 | NilReply
record Header { port: i64, host: string }

def parse_endpoint :: Maybe<Header> -> Result<Resp, i64> -> Result<i64, i64> = \hdr reply ->
    let Some Header { port, host } = hdr else return Error 10
    let Ok (Bulk [43i8u, ..payload]) = reply else
        return Error 20
    Ok (port + host.length + payload.length)

parse_endpoint (Some (Header { port: 6379, host: "db" })) (Ok (Bulk "+PONG"B))
"#;
    let manual_match_src = r#"union Resp = Bulk of [ubyte] | IntReply of i64 | NilReply
record Header { port: i64, host: string }

def parse_endpoint :: Maybe<Header> -> Result<Resp, i64> -> Result<i64, i64> = \hdr reply ->
    match hdr with
    | Some Header { port, host } ->
        match reply with
        | Ok (Bulk [43i8u, ..payload]) ->
            Ok (port + host.length + payload.length)
        | _ -> return Error 20
    | _ -> return Error 10

parse_endpoint (Some (Header { port: 6379, host: "db" })) (Ok (Bulk "+PONG"B))
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let le_mod = analyze_with_edition(let_else_src, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        let mm_mod = analyze_with_edition(manual_match_src, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(le_mod.warnings.is_empty(), "{:?}", le_mod.warnings);
        assert_eq!(
            llvm::emit(&le_mod, llvm::Entry::Library).unwrap(),
            llvm::emit(&mm_mod, llvm::Entry::Library).unwrap(),
            "{edition:?}"
        );
        assert_eq!(
            llvm::emit_target(&le_mod, llvm::Entry::Library, true).unwrap(),
            llvm::emit_target(&mm_mod, llvm::Entry::Library, true).unwrap(),
            "{edition:?}"
        );
    }

    // All diverging forms: `return`, bare `return`, `break`, `continue`, `{ log (); return ... }`,
    // `unreachable ()`, user `failwith`, `if ... then return ... else return ...`, `match`,
    // `const def`, direct-IO bodies, `IO { ... }` loops, anonymous union `:? T`, OR patterns,
    // byte-string patterns, and `else break` inside a value-producing inner block.
    let rich_forms = r#"union Step = Val of i64 | Alt of i64 | Stop

def failwith :: string -> 'a = \_msg -> unreachable ()

const def const_chain :: Maybe<i64> -> Result<i64, string> -> i64 = \m r ->
    let Some a = m else return -1
    let Ok b = r else return -2
    a * 10 + b

const C_OK: i64 = const_chain (Some 4) (Ok 2)
const C_MISS: i64 = const_chain None (Ok 2)

def unit_guard :: Maybe<i64> -> ref mut i64 -> unit = \m slot ->
    let Some v = m else return
    deref slot += v

def diverging_variants :: bool -> Maybe<i64> -> Step -> [ubyte] -> (i64 | string) -> i64 = \cond m st bs u ->
    let mut logs = 0
    let Some base: Maybe<i64> = m else {
        logs += 1
        return -10
    }
    let Val step_n | Alt step_n = st else
        if cond then return -20 else return -21
    let "OK"B = bs else
        match cond with
        | true -> unreachable ()
        | false -> failwith "unexpected bytes"
    let :? string as label = u else
        if let Some alt = m then return alt else return -30
    let mut loop_sum = 0
    for item in [Some "aa", Some "", None, Some "zzz"] do
        let word: string = {
            let Some s = item else break;
            if s.length == 0 then continue;
            $"{s}!"
        }
        loop_sum += word.length
    base + step_n + label.length + loop_sum + logs

def io_and_direct :: Maybe<i32> -> IO<i64> = \m ->
    IO {
        let mut acc = 0
        for item in [Some 3, None, Some 9] do
            let Some x = item else continue
            let! d = IO.pure 1
            acc += x + d
        while true do
            let empty: Maybe<i64> = None
            let Some _ = empty else break
        let _ = m
        return acc
    }

let mut box_slot = 0
unit_guard (Some 5) (ref mut box_slot)
unit_guard None (ref mut box_slot)
let _io = io_and_direct (Some 0i32)
C_OK + C_MISS + box_slot + diverging_variants true (Some 10) (Alt 4) "OK"B "hi"
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let m = analyze_with_edition(rich_forms, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(m.warnings.is_empty(), "{edition:?}: {:?}", m.warnings);
        llvm::emit(&m, llvm::Entry::Library).unwrap();
        llvm::emit_target(&m, llvm::Entry::Library, true).unwrap();
    }
}

#[test]
fn b15_let_else_ownership_borrows_and_errors() {
    // 1. Owned moves, shared `ref` views, and A42 `ref mut` union payload bindings.
    let ownership_ok = r#"union CellVal = Text of string | Empty

def read_shared :: ref Maybe<string> -> i64 = \m ->
    let Some s = m else
        return match m with
            | Some _ -> -1
            | None -> 0
    s.length

def edit_in_place :: ref mut Maybe<i64> -> ref mut CellVal -> i64 = \num cell ->
    let Some n = num else return -1
    deref n += 10
    let Text s = cell else return (match deref num with | Some v -> v | None -> 0)
    deref s = $"{s}!"
    s.length + (match deref num with | Some v -> v | None -> 0)

let mut n = Some 5
let mut c = Text "ab"
read_shared (ref (Some "hello")) + edit_in_place (ref mut n) (ref mut c)
"#;
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let m = analyze_with_edition(ownership_ok, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        llvm::emit(&m, llvm::Entry::Library).unwrap();
    }

    // When `m` is a local place and the pattern fails, `m` was not moved and remains usable in
    // `else` (matching two-arm `match` / `if let`); once the pattern succeeds, `m` is moved into
    // `s` so consuming `m` in `<rest>` is rejected (`E1012`).
    let keep_place_in_else = r#"def fallback_len :: own Result<string, string> -> i64 = \r ->
    match r with
    | Ok a -> a.length
    | Error e -> -e.length

def unwrap_or_handle :: own Result<string, string> -> i64 = \r ->
    let Ok s = r else return fallback_len r
    s.length
unwrap_or_handle (Error "denied")
"#;
    analyze_with_edition(keep_place_in_else, Edition::E2027).unwrap();

    let use_after_move_in_rest = r#"def consume :: own Maybe<string> -> i64 = \_m -> 0
def bad :: own Maybe<string> -> i64 = \m ->
    let Some s = m else return 0
    s.length + consume m
bad (Some "x")
"#;
    assert_eq!(
        analyze_with_edition(use_after_move_in_rest, Edition::E2027)
            .unwrap_err()
            .code,
        "E1012"
    );

    // Conflicting mutation of `ref mut` union while payload `ref mut` binding is live (`E1014`).
    let borrow_conflict = r#"def bad :: ref mut Maybe<i64> -> i64 = \slot ->
    let Some p = slot else return 0
    deref slot = None
    deref p
let mut s = Some 1
bad (ref mut s)
"#;
    assert_eq!(
        analyze_with_edition(borrow_conflict, Edition::E2027)
            .unwrap_err()
            .code,
        "E1014"
    );

    // Pattern bindings are not in scope inside `else`.
    let leaked_into_else = "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else return x\n    x\nf (Some 1)\n";
    assert_eq!(analyze(leaked_into_else).unwrap_err().code, "E1002");

    // 2. Non-diverging `else` branches are rejected with `E1003` and clear divergence message.
    for (bad_diverge, expected_found) in [
        (
            "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else 0\n    x\nf None\n",
            "found 'i32'",
        ),
        (
            "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else ()\n    x\nf None\n",
            "found 'unit'",
        ),
        (
            "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else \"no\"\n    x\nf None\n",
            "found 'string'",
        ),
        (
            "def f :: bool -> Maybe<i64> -> i64 = \\c m ->\n    let Some x = m else if c then return 1 else 2\n    x\nf true None\n",
            "found 'i32'",
        ),
        (
            "def f :: bool -> Maybe<i64> -> i64 = \\c m ->\n    let Some x = m else if c then return 1\n    x\nf true None\n",
            "found 'unit'",
        ),
        (
            "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else { while true do break }\n    x\nf None\n",
            "found 'unit'",
        ),
        (
            "def f :: bool -> Maybe<i64> -> i64 = \\c m ->\n    let Some x = m else (c && return 1)\n    x\nf false None\n",
            "found 'bool'",
        ),
    ] {
        let err = analyze_with_edition(bad_diverge, Edition::E2027).expect_err(bad_diverge);
        assert_eq!(err.code, "E1003", "{bad_diverge}\n{}", err.message);
        assert!(
            err.message.contains("must diverge") && err.message.contains(expected_found),
            "{bad_diverge}\ngot: {}",
            err.message
        );
    }

    // 3. Invalid syntactic and boundary forms (`let mut ... else`, `let rec ... else`, `use ... else`,
    // `let! ... else`, top-level `let ... else`, unindented multiline `else`, `break` outside loop,
    // `return` across computation boundary).
    for bad_syntax in [
        "def f :: i64 -> i64 = \\n ->\n    let mut x = n else return 0\n    x\n",
        "def f :: Maybe<i64> -> i64 = \\m ->\n    let mut Some x = m else return 0\n    x\n",
        "def f :: i64 -> i64 = \\n ->\n    let rec g = \\k -> k else return 0\n    g n\n",
        "record H { x: i64 }\ninstance Drop<H> { fn drop _self = () }\ndef f :: i64 -> i64 = \\n ->\n    use h = H { x: n } else return 0\n    h.x\n",
        "def f :: Maybe<i64> -> Maybe<i64> = \\m ->\n    Maybe {\n        let! Some x = m else return 0\n        return x\n    }\n",
        "let Some x = Some 1 else unreachable ()\nx\n",
        "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else\n    return 0\n    x\n",
    ] {
        let err = analyze_with_edition(bad_syntax, Edition::E2027).expect_err(bad_syntax);
        assert_eq!(err.code, "E0002", "{bad_syntax}\n{}", err.message);
    }

    for bad_jump in [
        "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else break\n    x\nf None\n",
        "def f :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else continue\n    x\nf None\n",
        "def f :: Maybe<i64> -> Result<i64, string> = \\m ->\n    Result {\n        let Some x = m else return Error \"bad\"\n        return x\n    }\nf None\n",
    ] {
        let err = analyze_with_edition(bad_jump, Edition::E2027).expect_err(bad_jump);
        assert_eq!(err.code, "E1023", "{bad_jump}\n{}", err.message);
    }
}

#[test]
fn b15_irrefutable_let_else_warns_w1003_and_preserves_unused_ir() {
    for src in [
        "def f :: (i64 * i64) -> i64 = \\pair ->\n    let (a, b) = pair else return 0\n    a + b\nf (3, 4)\n",
        "def f :: i64 -> i64 = \\n ->\n    let x = n + 1 else return 0\n    x\nf 5\n",
        "def f :: i64 -> i64 = \\n ->\n    let _ = n else return 0\n    42\nf 5\n",
        "record P { x: i64, y: i64 }\ndef f :: P -> i64 = \\p ->\n    let P { x, y } = p else return 0\n    x + y\nf (P { x: 1, y: 2 })\n",
        "union Boxed = Wrap of i64\ndef f :: Boxed -> i64 = \\w ->\n    let Wrap n = w else return 0\n    n\nf (Wrap 9)\n",
    ] {
        let m = analyze_with_edition(src, Edition::E2027).expect(src);
        assert_eq!(m.warnings.len(), 1, "{src}\n{:?}", m.warnings);
        assert_eq!(m.warnings[0].code, "W1003");
        assert!(
            m.warnings[0]
                .message
                .contains("irrefutable 'let ... else' pattern"),
            "{}",
            m.warnings[0].message
        );
    }

    // Outer `if ... then\n    let x = 1\nelse\n    2` must NOT treat outer `else` as `let ... else`.
    let outer_if_else = r#"def choose :: bool -> (i64 * i64) -> i64 = \flag pair ->
    if flag then
        let (a, b) = pair
        a + b
    else
        let x = 10
        x
choose true (3, 4)
"#;
    let m_outer = analyze_with_edition(outer_if_else, Edition::E2027).unwrap();
    assert!(m_outer.warnings.is_empty(), "{:?}", m_outer.warnings);
    assert_eq!(
        llvm::emit(&m_outer, llvm::Entry::Library).unwrap(),
        llvm::emit(
            &analyze_with_edition(outer_if_else, Edition::E2027).unwrap(),
            llvm::Entry::Library
        )
        .unwrap()
    );

    // Nested loop headers (`while` condition, `for` range bounds, `for` iterable source) evaluate
    // before entering the inner loop body, so `break` inside them exits the enclosing `while true`
    // and allows the `let ... else` fallback to fall through (`E1003`).
    for nested_header_break in [
        r#"
def bad_while_cond :: Maybe<i64> -> i64 = \m ->
    let Maybe.Some x = m else
        while true do
            while { break; false } do ()
    x
bad_while_cond (Maybe.Some 1)
"#,
        r#"
def bad_for_range :: Maybe<i64> -> i64 = \m ->
    let Maybe.Some x = m else
        while true do
            for _ in ({ break; 0 })..<1 do ()
    x
bad_for_range (Maybe.Some 1)
"#,
        r#"
def bad_for_each :: Maybe<i64> -> i64 = \m ->
    let Maybe.Some x = m else
        while true do
            for _ in { break; [1] } do ()
    x
bad_for_each (Maybe.Some 1)
"#,
        r#"
def bad_guarded_select :: ref Channel<i64> -> Maybe<i64> -> i64 = \ch m ->
    let Maybe.Some x = m else
        select
        | send { return -1; 0 } to ch when false -> ()
        | default -> ()
    x
"#,
    ] {
        let err = analyze_with_edition(nested_header_break, Edition::E2027).unwrap_err();
        assert_eq!(err.code, "E1003", "{err:?}");
    }

    // Tail-position `let ... else` whose diverging fallback has type `unit` (`while true do ()`)
    // in a non-`unit` function must emit valid LLVM IR without a mismatched `ret i8` terminator,
    // and pipeline calls to `unreachable` (`() |> unreachable`) diverge just like direct calls.
    let tail_and_pipe = r#"
def unwrap_or_spin :: Maybe<i64> -> i64 = \m ->
    let Maybe.Some x = m else while true do ()
    x

def unwrap_or_pipe :: Maybe<i64> -> i64 = \m ->
    let Maybe.Some x = m else (() |> unreachable)
    x

export def check_tail :: i64 -> i64 = \n ->
    let m = if n > 0 then Maybe.Some n else Maybe.None
    unwrap_or_spin m + unwrap_or_pipe m
"#;
    let m_tail = analyze_with_edition(tail_and_pipe, Edition::E2027).unwrap();
    let ir_tail = llvm::emit(&m_tail, llvm::Entry::Library).unwrap();
    assert!(
        !ir_tail.contains("ret i8 0\n}\n"),
        "unexpected unit ret in i64 function:\n{ir_tail}"
    );
    let temp = std::env::temp_dir().join(format!("tsuzuri-b15-tail-{}.ll", std::process::id()));
    let obj = std::env::temp_dir().join(format!("tsuzuri-b15-tail-{}.o", std::process::id()));
    std::fs::write(&temp, &ir_tail).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let status = std::process::Command::new(clang)
        .args(["-Wno-override-module", "-c"])
        .arg(&temp)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap();
    let _ = std::fs::remove_file(&temp);
    let _ = std::fs::remove_file(&obj);
    assert!(
        status.success(),
        "clang rejected emitted LLVM IR:\n{ir_tail}"
    );
}

#[test]
fn gd25_pure_builder_while_let_keeps_purity_and_rejects_user_atomic() {
    let pure_src = r#"
pure def zero_iter :: i64 -> Maybe<i64> = \m ->
    Maybe {
        while let Some x = Some m when false do
            do! Some ()
        return 0
    }

pure def count_down :: i64 -> Maybe<i64> = \m ->
    Maybe {
        while let Some cur = (if m > 0 then Some m else None) when cur < 0 do
            do! Some ()
        return m
    }

pure def generic_pure<'a> :: 'a -> i64 -> Maybe<i64> = \_ m ->
    Maybe {
        while let Some _ = Some m when false do
            do! Some ()
        return 1
    }

pure def result_pure :: i64 -> Result<i64, string> = \m ->
    Result {
        while let Some _ = Some m when false do
            do! Ok ()
        return m
    }

def checked_caller :: i64 -> Maybe<i64> = \n ->
    @ensures \r -> match zero_iter n with | Some v -> v >= 0 | None -> true
    zero_iter n

export def run :: i64 -> i64 = \n ->
    match (zero_iter n, count_down n, generic_pure n n, result_pure n, checked_caller n) with
    | (Some a, Some b, Some c, Ok d, Some e) -> a + b + c + d + e
    | _ -> -1
"#;
    let module = analyze_with_edition(pure_src, Edition::E2027)
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(
        ir.contains("tz.fn.Main.zero_iter") || ir.contains("run"),
        "{ir}"
    );

    let impure_src = r#"
pure def bad_user_atomic :: i64 -> Maybe<i64> = \m ->
    Maybe {
        let cell = Arc.new (Atomic.create 0i64)
        while let Some _ = Some m when false do
            Atomic.store (Arc.get (ref cell)) 1i64
            do! Some ()
        return 0
    }
"#;
    let err = analyze_with_edition(impure_src, Edition::E2027).unwrap_err();
    assert_eq!(err.code, "E1029", "{err:?}");
}
