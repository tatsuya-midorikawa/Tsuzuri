//! A20 Phase 4: the `trap` rule of the effect summary and `@no_trap`. The corpus tests check
//! that every logical trap that the IR keeps has a `trap` site of the rule, as a source or as an
//! exemption with its reason (appendix F.3).

use crate::common;

use std::collections::BTreeSet;
use std::path::Path;

use common::ir_scan;
use tsuzuri::analyze;
use tsuzuri::check::effects::{self, Effect, EffectSet, Options, Scope};
use tsuzuri::driver::Project;
use tsuzuri::llvm;

/// The `TrapKind` descriptions of the program's logic (D-53): the others are resources running
/// out or unreachable guards.
const LOGICAL: &[&str] = &[
    "assertion failed",
    "integer division by zero",
    "integer division overflow",
    "index out of bounds",
    "range step is zero",
    "non-exhaustive match",
    "numeric runtime trap",
    "invalid Unicode encoding",
    "unhandled OverflowException: arithmetic operation resulted in an overflow",
];

/// The `TrapKind` discriminants of `LOGICAL`.
const LOGICAL_KINDS: &[u64] = &[0, 1, 2, 3, 6, 7, 10, 12, 15];

fn scratch(name: &str) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!("tsuzuri-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// What the comparison of the rule with the trap sites of the IR found in some programs of the corpus.
#[derive(Default)]
struct Coverage {
    /// The logical trap sites that the IR keeps.
    sites: usize,
    /// The functions whose inherited trap context names a logical kind.
    functions_checked: usize,
    /// The traps of both kinds that have no `trap` site of the rule.
    missing: Vec<String>,
}

impl Coverage {
    /// Compares the `trap` sites of the program in `directory` with the IR that it emits.
    fn add(&mut self, directory: &Path, scratch: &Path) {
        let Coverage {
            sites,
            functions_checked,
            missing,
        } = self;
        let (ir, table) = ir_scan::emit(directory, scratch);
        let project = Project::load_for_tests(directory).unwrap();
        let module = project.analyze().unwrap();
        let summary = effects::summarize(
            &module,
            Options {
                sites: true,
                ..Options::new(Scope::All, EffectSet::ALL)
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", directory.display(), error.message));
        let functions = ir_scan::parse(&ir);
        // (a) The trap sites of the program's own functions, by position (`--trap-info`).
        let real: BTreeSet<u64> = functions
            .iter()
            .filter(|(symbol, _)| ir_scan::user_level(symbol))
            .flat_map(|(_, function)| function.reports.iter().copied())
            .collect();
        let mut exact = BTreeSet::new();
        let mut starts = BTreeSet::new();
        for id in 0..module.functions.len() {
            for site in summary
                .sites(id)
                .iter()
                .filter(|site| site.effect == Effect::Trap)
            {
                let path = project
                    .source_for_span(site.span)
                    .path
                    .display()
                    .to_string();
                exact.insert((path.clone(), site.span.start, site.span.end));
                starts.insert((path, site.span.start));
            }
        }
        let table: serde_json::Value = serde_json::from_str(&table).unwrap_or_default();
        for site in table["sites"].as_array().into_iter().flatten() {
            let id = site["id"].as_u64().unwrap();
            let kind = site["kind"].as_str().unwrap();
            if !real.contains(&id) || !LOGICAL.contains(&kind) {
                continue;
            }
            *sites += 1;
            let path = site["path"].as_str().unwrap().to_owned();
            let start = site["span"]["start"].as_u64().unwrap() as usize;
            let end = site["span"]["end"].as_u64().unwrap() as usize;
            if !exact.contains(&(path.clone(), start, end))
                && !starts.contains(&(path.clone(), start))
            {
                missing.push(format!(
                    "{}: {kind} at {path}:{start}..{end}",
                    directory.display()
                ));
            }
        }
        // (b) The functions whose inherited trap context names a logical kind: the program's
        // build and its tests and benches.
        let mut emitted = vec![functions];
        for (runner, entry) in [
            (!module.tests.is_empty(), llvm::Entry::TestRunner),
            (!module.benches.is_empty(), llvm::Entry::BenchRunner),
        ] {
            if runner {
                let ir = llvm::emit(&module, entry)
                    .unwrap_or_else(|error| panic!("{}: {}", directory.display(), error.message));
                emitted.push(ir_scan::parse(&ir));
            }
        }
        for (id, function) in module.functions.iter().enumerate() {
            let symbol = format!("@tz.fn.{}", function.qualified_name());
            let logical = emitted.iter().any(|functions| {
                functions.get(&symbol).is_some_and(|emitted| {
                    emitted
                        .context_kinds
                        .iter()
                        .any(|kind| LOGICAL_KINDS.contains(kind))
                })
            });
            if !logical {
                continue;
            }
            *functions_checked += 1;
            if !summary
                .sites(id)
                .iter()
                .any(|site| site.effect == Effect::Trap)
            {
                missing.push(format!(
                    "{}: {symbol} inherits a logical trap kind without a 'trap' site",
                    directory.display()
                ));
            }
        }
    }
}

common::slices!(ir_trap_sites_are_covered_by_the_rule, 6:
    1 => ir_trap_sites_are_covered_by_the_rule_1_of_6,
    2 => ir_trap_sites_are_covered_by_the_rule_2_of_6,
    3 => ir_trap_sites_are_covered_by_the_rule_3_of_6,
    4 => ir_trap_sites_are_covered_by_the_rule_4_of_6,
    5 => ir_trap_sites_are_covered_by_the_rule_5_of_6,
    6 => ir_trap_sites_are_covered_by_the_rule_6_of_6,
);

/// Slice `slice` of `slices` of the corpus. That the corpus has logical trap sites and functions at all is
/// `ir_trap_sites_are_covered_by_the_rule_and_the_corpus_has_some`.
fn ir_trap_sites_are_covered_by_the_rule(slice: usize, slices: usize) {
    // `cargo test` runs the slices as threads of one process: each has its own directory.
    let scratch = scratch(&format!("effects-trap-{}-of-{slices}", slice + 1));
    let projects = ir_scan::corpus();
    assert!(
        projects.len() >= 100,
        "found only {} projects",
        projects.len()
    );
    let mut coverage = Coverage::default();
    for directory in common::slice(&projects, slice, slices) {
        coverage.add(directory, &scratch);
    }
    let _ = std::fs::remove_dir_all(&scratch);
    let Coverage {
        sites,
        functions_checked,
        missing,
    } = coverage;
    println!(
        "slice {} of {slices}: logical trap sites checked: {sites}; functions with logical trap kinds: {functions_checked}",
        slice + 1
    );
    assert!(
        missing.is_empty(),
        "{} logical traps have no 'trap' site of the rule:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

/// The slices check something: the corpus has a logical trap site and a function with a logical trap kind. The
/// programs are read in the order of the corpus until both have been seen.
#[test]
fn ir_trap_sites_are_covered_by_the_rule_and_the_corpus_has_some() {
    let scratch = scratch("effects-trap-some");
    let mut coverage = Coverage::default();
    let mut programs = 0;
    for directory in &ir_scan::corpus() {
        if coverage.sites > 0 && coverage.functions_checked > 0 {
            break;
        }
        coverage.add(directory, &scratch);
        programs += 1;
    }
    let _ = std::fs::remove_dir_all(&scratch);
    let Coverage {
        sites,
        functions_checked,
        ..
    } = coverage;
    println!(
        "{programs} programs: logical trap sites checked: {sites}; functions with logical trap kinds: {functions_checked}"
    );
    assert!(sites > 0 && functions_checked > 0);
}

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";

fn verdict(function: &str) -> Result<(), String> {
    let source = format!("@no_trap\n{function}\n{MAIN}");
    match analyze(&source) {
        Ok(_) => Ok(()),
        Err(error) => {
            assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
            assert_eq!(
                error.kind,
                Some("effect_trap_in_no_trap"),
                "{}",
                error.message
            );
            Err(error.message.clone())
        }
    }
}

fn no_trap(function: &str) {
    if let Err(message) = verdict(function) {
        panic!("expected no trap: {function}\n{message}");
    }
}

fn trap(function: &str, what: &str) {
    match verdict(function) {
        Ok(()) => panic!("expected a trap: {function}"),
        Err(message) => assert!(message.contains(what), "{function}\n{message}"),
    }
}

#[test]
fn integer_division_needs_a_safe_literal_divisor() {
    trap(
        "def f :: i64 -> i64 -> i64 = \\a b -> a / b",
        "divides by a value that may be zero",
    );
    trap(
        "def f :: i64 -> i64 -> i64 = \\a b -> a % b",
        "divides by a value that may be zero",
    );
    no_trap("def f :: i64 -> i64 = \\a -> a / 7 + a % 3");
    // `i64::MIN / -1` overflows; an unsigned all-ones divisor cannot.
    trap("def f :: i64 -> i64 = \\a -> a / -1", "divides by a value");
    no_trap("def f :: i64u -> i64u = \\a -> a / 18446744073709551615i64u");
    no_trap("def f :: f64 -> f64 -> f64 = \\a b -> a / b");
}

#[test]
fn signed_power_needs_a_literal_exponent() {
    trap(
        "def f :: i64 -> i64 -> i64 = \\a b -> a ** b",
        "may be negative or zero",
    );
    no_trap("def f :: i64 -> i64 = \\a -> a ** 3");
    no_trap("def f :: i64u -> i64u -> i64u = \\a b -> a ** b");
}

#[test]
fn indexes_need_a_proof() {
    trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> xs[i]",
        "indexes without a proof",
    );
    no_trap(
        "def f :: ref [i64] -> i64 = \\xs ->\n    let mut sum = 0\n    for i in 0 .. xs.length - 1 do\n        sum = sum + xs[i]\n    sum",
    );
    no_trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> if i >= 0 && i < xs.length then xs[i] else 0",
    );
    no_trap("def f :: i64 -> i64 = \\n ->\n    let xs = [1, 2, 3]\n    xs[2] + n");
    trap(
        "def f :: ref [i64] -> i64 = \\xs -> xs[0]",
        "indexes without a proof",
    );
}

#[test]
fn masks_lengths_and_array_fields_prove_indices() {
    // PR10: the effect summary reads the verdicts of the emitter's proofs.
    no_trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs h -> if xs.length >= 16 then xs[h & 15] else 0",
    );
    no_trap(
        "def f :: ref [i64] -> ubyte -> i64 = \\xs b -> if xs.length > 255 then xs[b as i64] else 0",
    );
    trap(
        "def f :: ref [i64] -> ubyte -> i64 = \\xs b -> if xs.length > 254 then xs[b as i64] else 0",
        "indexes without a proof",
    );
    no_trap("def f :: i64 -> i64 = \\h ->\n    let xs = [1, 2, 3, 4]\n    xs[h & 3]");
    trap(
        "def f :: i64 -> i64 = \\h ->\n    let xs = [1, 2, 3, 4]\n    xs[h & 4]",
        "indexes without a proof",
    );
    no_trap(
        "def f :: ref [i64] -> i64 -> i64 -> i64 = \\xs m h -> if m >= 0 && m < xs.length then xs[h & m] else 0",
    );
    trap(
        "def f :: ref [i64] -> i64 -> i64 -> i64 = \\xs m h -> if m < xs.length then xs[h & m] else 0",
        "indexes without a proof",
    );
    let field = |guard: &str| {
        analyze(&format!(
            "record Table {{ slots: [i64] }}\n@no_trap\ndef f :: ref Table -> i64 -> i64 = \\t h -> if {guard} then t.slots[h & 7] else 0\n{MAIN}"
        ))
        .map(|_| ())
        .map_err(|error| error.code)
    };
    assert_eq!(field("t.slots.length >= 8"), Ok(()));
    assert_eq!(field("t.slots.length >= 7"), Err("E1031"));
}

#[test]
fn guard_with_or_proves_the_else_branch() {
    no_trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> if i < 0 || i >= xs.length then 0 else xs[i]",
    );
    trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> if i < 0 || i > xs.length then 0 else xs[i]",
        "indexes without a proof",
    );
    trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> if i < 0 || i >= xs.length then xs[i] else 0",
        "indexes without a proof",
    );
}

#[test]
fn array_try_item_is_trap_free() {
    no_trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i ->\n    match Array.try_item i xs with\n    | Some x -> x\n    | None -> 0",
    );
    no_trap("def f :: ref [i64] -> i64 = \\xs -> Array.len xs");
    trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs i -> Array.get i xs",
        "this call reaches 'Array.get', which indexes without a proof",
    );
}

#[test]
fn slices_ranges_and_lengths() {
    trap(
        "def f :: ref [i64] -> i64 -> i64 = \\xs n -> (ref xs[0..n]).length",
        "slices without a proof",
    );
    // The whole exclusive slice that `ref mut values` becomes where one is expected cannot be out
    // of range (F17); an explicit bound still needs a proof.
    no_trap(
        "def f :: ref mut [i64] -> ref mut [i64..] -> i64 = \\r s -> g r + g s + g (ref mut r)\ndef g :: ref mut [i64..] -> i64 = \\v -> v.length",
    );
    trap(
        "def f :: ref mut [i64] -> i64 = \\r -> g (ref mut r[1..])\ndef g :: ref mut [i64..] -> i64 = \\v -> v.length",
        "slices without a proof",
    );
    no_trap(
        "def f :: i64 -> i64 = \\n ->\n    let mut sum = 0\n    for i in 0 .. 2 .. n do\n        sum = sum + i\n    sum",
    );
    trap(
        "def f :: i64 -> i64 -> i64 = \\n step ->\n    let mut sum = 0\n    for i in 0 .. step .. n do\n        sum = sum + i\n    sum",
        "may be negative or zero",
    );
    trap(
        "def f :: i64 -> i64 = \\n -> (new [i64](n, \\i -> i)).length",
        "may be negative or zero",
    );
    trap(
        "def rows_between :: i64 -> i64 -> i64 = \\first last ->\n    let rows = Parallel.init (last - first) (\\row -> row + first)\n    rows.length",
        "may be negative or zero",
    );
    trap(
        "def f :: i64 -> i64 = \\n -> (Parallel.init_with (n - 10) (ref 0i64) (\\b i -> i + b)).length",
        "may be negative or zero",
    );
    trap(
        "def f :: i64 -> i64 = \\n -> (Parallel.init_with_worker (n - 10) (ref 0i64) (\\() -> 0i64) (\\b _worker i -> i + b)).length",
        "may be negative or zero",
    );
    trap(
        "def f :: unit -> i64 = \\() -> (Parallel.init (-1) (\\i -> i)).length",
        "may be negative or zero",
    );
    trap(
        "def f :: i64 -> i64 = \\n ->\n    let mut k = if n > 0 then n else 0\n    k = k - 9\n    (Parallel.init k (\\i -> i)).length",
        "may be negative or zero",
    );
    no_trap(
        r#"def rows_between :: i64 -> i64 -> i64 = \first last ->
    let count = last - first
    let rows = Parallel.init (if count > 0 then count else 0) (\row -> row + first)
    rows.length"#,
    );
    no_trap(
        r#"def checked :: i64 -> i64 = \n ->
    if n >= 0 then (Parallel.init n (\i -> i)).length else -1"#,
    );
    no_trap(
        r#"def doubled :: ref [i64] -> i64 = \xs ->
    let ys = Parallel.init xs.length (\i -> i * 2)
    let zs = Parallel.map (\y -> y + 1) (ref ys)
    Parallel.reduce 0 (\a b -> a + b) (ref zs)"#,
    );
    no_trap(
        r#"def shared :: i64 -> i64 = \base ->
    let xs = Parallel.init_with 8 (ref base) (\b i -> i + b)
    let ys = Parallel.init_with_worker 8 (ref base) (\() -> 0i64) (\b _worker i -> i + b)
    xs.length + ys.length"#,
    );
    no_trap(
        r#"def proven_counts :: ref [i64] -> i64 -> i64 = \xs n ->
    let a = Parallel.init (xs.length / 2) (\i -> i)
    let b = Parallel.init (n & 255) (\i -> i)
    let mut sum = a.length + b.length
    for i in 0 ..< n do
        let c = Parallel.init i (\j -> j)
        sum = sum + c.length
    sum"#,
    );
    let alloc_err = tsuzuri::analyze_current(
        "@no_alloc\ndef f :: unit -> i64 = \\() -> (Parallel.init 8 (\\i -> i)).length\ndef main :: unit -> i32 = \\() -> 0\n",
    )
    .unwrap_err();
    assert_eq!(alloc_err.code, "E1031", "{}", alloc_err.message);
    assert_eq!(alloc_err.kind, Some("effect_alloc_in_no_alloc"));
}

#[test]
fn vec_capacity_requires_non_negative_proof() {
    let trap_current = |source: &str| {
        let error = tsuzuri::analyze_current(&format!(
            "@no_trap\n{source}\ndef main :: unit -> i32 = \\() -> 0\n"
        ))
        .expect_err(&format!("expected E1031:\n{source}"));
        assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
        assert_eq!(
            error.kind,
            Some("effect_trap_in_no_trap"),
            "{source}\n{}",
            error.message
        );
    };
    let no_trap_current = |source: &str| {
        tsuzuri::analyze_current(&format!("{source}\ndef main :: unit -> i32 = \\() -> 0\n"))
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    };

    for source in [
        "def room :: i64 -> i64 = \\n ->\n    let v: Vec<i32> = Vec.with_cap (n - 10)\n    Vec.cap (ref v)",
        "def room :: i64 -> i64 = \\n ->\n    let v: Vec<i32> = Vec.empty() |> Vec.reserve (n - 10)\n    Vec.cap (ref v)",
        "def room :: i64 -> i64 = \\n ->\n    let mut v: Vec<i32> = Vec.empty()\n    Vec.reserve_mut (n - 10) (ref mut v)\n    Vec.cap (ref v)",
        "def room :: i64 -> i64 = \\n ->\n    let q: PriorityQueue<i64, i64> = PriorityQueue.with_cap (n - 10)\n    PriorityQueue.len (ref q)",
        "def room :: i64 -> i64 = \\n ->\n    let a: Arena<i64> = Arena.with_cap (n - 10)\n    Arena.len (ref a)",
        "def room :: i64 -> i64 = \\n ->\n    let v: Vec<i32> = (n - 10) |> Vec.with_cap\n    Vec.cap (ref v)",
        "def room :: unit -> i64 = \\() ->\n    let v: Vec<i32> = Vec.with_cap (-1)\n    Vec.cap (ref v)",
        "def room :: ref [|i64|] -> i64 = \\sizes ->\n    let vs: [|Vec<i32>|] = sizes |> List.map Vec.with_cap\n    vs.length",
        "def room :: i64 -> i64 = \\n ->\n    let mut k = n\n    let mut v: Vec<i32> = Vec.empty()\n    Vec.reserve_mut k ({ k = 0; ref mut v })\n    Vec.cap (ref v)",
    ] {
        trap_current(source);
    }
    let zst_err = tsuzuri::analyze_current(
        "record Empty { }\n@no_trap\ndef room :: ref [Empty] -> i64 = \\xs ->\n    let v: Vec<i32> = Vec.with_cap (xs.length + 1)\n    Vec.cap (ref v)\ndef main :: unit -> i32 = \\() -> 0\n",
    )
    .expect_err("expected E1031 for ZST length sum");
    assert_eq!(zst_err.code, "E1031", "{}", zst_err.message);
    assert_eq!(
        zst_err.kind,
        Some("effect_trap_in_no_trap"),
        "{}",
        zst_err.message
    );

    // Proven non-negative capacities, std helpers, and non-capacity growing ops stay accepted.
    no_trap_current(
        r#"@no_trap
def of_length :: ref [i64] -> i64 = \xs ->
    let v: Vec<i64> = Vec.with_cap (xs.length + 1)
    Vec.cap (ref v)

@no_trap
def guarded :: i64 -> i64 = \n ->
    let size = if n > 10 then n - 10 else 0
    let v: Vec<i32> = Vec.empty() |> Vec.reserve size
    Vec.cap (ref v)

@no_trap
def checked :: i64 -> i64 = \n ->
    if n >= 0 then
        let v: Vec<i32> = Vec.with_cap n
        Vec.cap (ref v)
    else 0

@no_trap
def cut :: ref [|i64|] -> [|i64|] = \xs -> xs |> List.truncate 2

@no_trap
def small :: ref [|i64|] -> [|i64|] = \xs -> xs |> List.take_while (\x -> x < 3)

@no_trap
def literals_and_sums :: ref [i64] -> ref [i64] -> ref Vec<i64> -> i64 = \a b v ->
    let mut out: Vec<i64> = Vec.with_cap (a.length + b.length)
    Vec.reserve_mut 8 (ref mut out)
    let p: Vec<i64> = a.length |> Vec.with_cap
    let q: Vec<i64> = Vec.with_cap (Vec.len v + 1)
    Vec.cap (ref out) + Vec.cap (ref p) + Vec.cap (ref q)

@no_trap
def empty_handles :: unit -> i64 = \() ->
    let q: PriorityQueue<i64, i64> = PriorityQueue.empty()
    let a: Arena<i64> = Arena.empty()
    PriorityQueue.len (ref q) + Arena.len (ref a)

@no_trap
def std_and_push :: ref [|i64|] -> ref Vec<i64> -> i64 = \xs v ->
    let mut out: Vec<i64> = Vec.clone v
    Vec.push_mut 1 (ref mut out)
    let mapped = xs |> List.map (\x -> x + 1)
    mapped.length + Vec.len (ref out)
"#,
    );

    // `@no_alloc` still rejects `Vec.with_cap 8`.
    let alloc_err = tsuzuri::analyze_current(
        "@no_alloc\ndef room :: unit -> i64 = \\() ->\n    let v: Vec<i32> = Vec.with_cap 8\n    Vec.cap (ref v)\ndef main :: unit -> i32 = \\() -> 0\n",
    )
    .unwrap_err();
    assert_eq!(alloc_err.code, "E1031", "{}", alloc_err.message);
    assert_eq!(alloc_err.kind, Some("effect_alloc_in_no_alloc"));
}

#[test]
fn checked_arithmetic_and_assertions_trap() {
    trap(
        "def f :: i64 -> i64 -> i64 = \\a b -> @checked (a + b)",
        "OverflowException",
    );
    trap(
        "def f :: i64 -> i64 = \\a ->\n    assert (a > 0)\n    a",
        "can trap",
    );
}

#[test]
fn matches_do_not_trap() {
    no_trap(
        "def f :: Maybe<i64> -> i64 = \\m ->\n    match m with\n    | Some x -> x\n    | None -> 0",
    );
    // GC86 A: array-rest patterns check length >= prefix + suffix before extracting elements/rest.
    let no_trap_current = |source: &str| {
        tsuzuri::analyze_current(&format!("{source}\ndef main :: unit -> i32 = \\() -> 0\n"))
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    };
    let trap_current = |source: &str| {
        let error =
            tsuzuri::analyze_current(&format!("{source}\ndef main :: unit -> i32 = \\() -> 0\n"))
                .expect_err(&format!("expected E1031:\n{source}"));
        assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
        assert_eq!(
            error.kind,
            Some("effect_trap_in_no_trap"),
            "{source}\n{}",
            error.message
        );
    };
    no_trap_current(
        r#"def (|Above|_|) :: i64 -> i64 -> bool = \limit value -> value > limit

record BoxArr { items: [i64] }

@no_trap
def last_or :: i64 -> ref [i64] -> i64 = \fallback xs ->
    match xs with
    | [] -> fallback
    | [.., last] -> last

@no_trap
def shapes :: ref [i64] -> ref [[ubyte]] -> ref [string] -> ref [f64] -> ref [|i64|] -> i64 =
    \xs bs ss fs ls ->
        let a = match xs with
            | [head, ..rest] -> head + rest.length
            | _ -> 0
        let b = match xs with
            | [..init, last] -> init.length + last
            | _ -> 0
        let c = match xs with
            | [first, .., last] -> first + last
            | _ -> 0
        let d = match xs with
            | [first, ..mid, last] -> first + mid.length + last
            | _ -> 0
        let e = match xs with
            | [.., 0] -> 1
            | [.., Above 3] -> 2
            | [Above 3, ..] -> 3
            | [x, y] -> x + y
            | [head, ..] -> head
            | _ -> 0
        let f = match bs with
            | ["GET"B, ..] -> 1
            | [.., "X"B] -> 2
            | _ -> 0
        let g = match ss with
            | ["a", ..] -> 1
            | _ -> 0
        let h = match fs with
            | [1.5, ..] -> 1
            | _ -> 0
        let i = match ls with
            | [|x, y|] -> x + y
            | head :: rest -> head + rest.length
            | [||] -> 0
        let j = match xs with
            | ([head, ..rest] as all) -> head + rest.length + all.length
            | _ -> 0
        let k = match Some xs with
            | Some [head, ..rest] | Some [..rest, head] -> head + rest.length
            | _ -> 0
        let l = match xs with
            | [head, ..rest] -> head + rest.length
            | _ -> 0
        let m = match BoxArr { items: [1, 2, 3] } with
            | BoxArr { items: [head, ..rest] } -> head + rest.length
            | _ -> 0
        let [head0, ..rest0] = xs else return 0
        a + b + c + d + e + f + g + h + i + j + k + l + m + head0 + rest0.length

@no_trap
def proven_active_arg :: ref [i64] -> i64 -> i64 = \xs score ->
    match score with
    | Above (if xs.length > 5 then xs[5] else 0) -> 1
    | _ -> 0
"#,
    );
    // GC86 B: user-supplied arguments to active pattern recognizers are not pattern projections.
    for source in [
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\limits score ->\n    match score with\n    | Above (limits[1] * 10) -> 2\n    | _ -> 0",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | Above (if v > 3 then xs[5] else 0) -> 1\n    | _ -> 0",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | Above (0 + (match v with | 3 -> xs[5] | _ -> 0)) -> 1\n    | _ -> 0",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\ndef id2 :: i64 -> i64 = \\x -> x\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | Above (id2 xs[5]) -> 1\n    | _ -> 0",
        "def (|MaybeGt|_|) :: i64 -> i64 -> Maybe<i64> = \\limit value -> if value > limit then Some value else None\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | MaybeGt (xs[0]) x -> x\n    | _ -> 0",
        "def (|Split|) :: i64 -> i64 -> (i64 * i64) = \\d v -> (d, v)\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | Split (xs[0]) (a, b) -> a + b",
        "def (|GenGt|_|) :: Ord<'a> => 'a -> 'a -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | GenGt (xs[0]) -> 1\n    | _ -> 0",
        "def (|Split|) :: i64 -> i64 -> (i64 * i64) = \\d v -> (d, v)\n@no_trap\ndef grade :: ref [i64] -> ref [i64] -> i64 = \\xs ys ->\n    let mut total = 0\n    for Split (xs[0]) (a, b) in ys do\n        total = total + a + b\n    total",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    let Above (xs[0]) = v else return 0\n    1",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | Above (xs[0]) | Above (xs[1]) -> 1\n    | _ -> 0",
        "def (|Above|_|) :: i64 -> i64 -> bool = \\limit value -> value > limit\n@no_trap\ndef grade :: ref [i64] -> i64 -> i64 = \\xs v ->\n    match v with\n    | (Above (xs[0]) & Above (xs[1])) -> 1\n    | _ -> 0",
    ] {
        trap_current(source);
    }
}

#[test]
fn simd_accesses_in_windows_are_trap_free() {
    // F19: the emitter writes these accesses without their check.
    no_trap(
        "def f :: ref [ubyte] -> i64 = \\data ->\n    let mut count = 0\n    let mut hits = 0\n    while count <= data.length - 32 do\n        let low: i8ux16 = Simd.load data count\n        let high: i8ux16 = Simd.load data (count + 16)\n        if Simd.any (Simd.eq low high) then hits = hits + 1\n        count = count + 32\n    hits",
    );
    trap(
        "def f :: ref [ubyte] -> i64 = \\data ->\n    let mut count = 0\n    let mut hits = 0\n    while count <= data.length - 16 do\n        let low: i8ux16 = Simd.load data count\n        let high: i8ux16 = Simd.load data (count + 16)\n        if Simd.any (Simd.eq low high) then hits = hits + 1\n        count = count + 32\n    hits",
        "Simd.load",
    );
}

#[test]
fn reads_after_a_condition_that_moves_the_position_can_trap() {
    // PR15 D12: a window of a condition that assigns the position would describe its old value.
    trap(
        "def f :: ref [ubyte] -> i64 -> i64 = \\data start ->\n    let mut pos = start\n    if pos >= 0 && pos <= data.length - 16 && { pos = pos + 16; true } then (data[pos] as i64) + (Bytes.load_u64_le pos data) as i64 + (ref data[pos ..< pos + 4]).length else -1",
        "indexes without a proof",
    );
    trap(
        "def f :: ref [i64] -> i64 = \\xs ->\n    let mut i = 0\n    let mut total = 0\n    while i < xs.length do\n        if i < xs.length && { i = i + 1; true } then total = total + xs[i] else ()\n    total",
        "indexes without a proof",
    );
}

#[test]
fn reads_in_slack_windows_are_trap_free() {
    // PR15: the emitter writes the index, the word and the slice at a moving position without their
    // check, from the window of the loop's condition until the position moves.
    let scan = |reads: &str| {
        format!(
            "def f :: ref [ubyte] -> i64 = \\data ->\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 16 do\n        total = total + {reads}\n        pos = pos + 1 + ((data[pos] as i64) & 7)\n    total"
        )
    };
    no_trap(&scan(
        "(data[pos + 15] as i64) + (Bytes.load_u64_le (pos + 8) data) as i64 + (ref data[pos ..< pos + 16]).length",
    ));
    trap(&scan("(data[pos + 16] as i64)"), "indexes without a proof");
    trap(
        &scan("(Bytes.load_u64_le (pos + 9) data) as i64"),
        "Bytes.load_u64_le",
    );
    trap(
        &scan("(ref data[pos ..< pos + 17]).length"),
        "slices without a proof",
    );
}
