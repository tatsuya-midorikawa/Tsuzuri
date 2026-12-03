use tsuzuri::llvm::{
    EmitOptions, EmitOutput, Entry, RangeFlags, emit_with_options, emit_with_range_flags,
    emit_with_trap_info,
};
use tsuzuri::trap::{TrapKind, TrapSource};

const FORWARD: &str = r"export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i in 0 .. values.length - 1 do
        total = total + values[i]
    total
";

const BACKWARD: &str = r"export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i in values.length - 1 .. -1 .. 0 do
        total = total + values[i]
    total
";

// `for i = a to b` and `downto` count in the type of their ends: here `i64`, the type of the length.
const COUNTED_FORWARD: &str = r"export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i = 0 to values.length - 1 do
        total = total + values[i]
    total
";

const COUNTED_BACKWARD: &str = r"export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i = values.length - 1 downto 0 do
        total = total + values[i]
    total
";

const STANDARD_LENGTH: &str = r"def sum_all :: ref [i64] -> i64
fn sum_all values =
    let mut total = 0
    for i in 0 .. Array.length values - 1 do
        total = total + values[i]
    total

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i * 3 + 1)
    sum_all (ref values)
";

const LITERAL: &str = r"export def shape :: i64 -> i64
fn shape seed =
    assert (seed >= 0)
    let values = [10, 20, 30]
    values[2] + values[0] + seed
";

const CONSTANT_LOOP: &str = r"export def shape :: i64 -> i64
fn shape seed =
    assert (seed >= 0)
    let values = [10, 20, 30]
    let mut total = seed
    for i in 0 .. 2 do
        total = total + values[i]
    total
";

const GUARDED: &str = r"export def shape :: i64 -> i64
fn shape index =
    assert (index != 7)
    let values = [10, 20, 30]
    let guarded = if index >= 0 && index < values.length then values[index] else 0
    values[2] + guarded
";

const TAIL_GUARD: &str = r"def rec walk :: i64 -> i64 -> i64
fn rec walk i total =
    let values = [10, 20, 30]
    if i >= 0 && i < values.length then walk (i + 1) (total + values[i]) else total

export def shape :: i64 -> i64
fn shape start =
    assert (start != 7)
    walk start 0
";

const BOUND: &str = r"export def shape :: i64 -> i64
fn shape index =
    let values = [1, 2]
    values[index]
";

const REPLACED: &str = r"export def shape :: i64 -> i64
fn shape count =
    let mut values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i in 0 .. values.length - 1 do
        values = [0]
        total = total + values[i]
    total
";

const OTHER: &str = r"export def shape :: i64 -> i64
fn shape count =
    let a = new [i64](count, \i -> i * 3 + 1)
    let b = new [i64](0, \i -> i)
    let mut total = 0
    for i in 0 .. a.length - 1 do
        total = total + b[i]
    total
";

const PAST_END: &str = r"export def shape :: i64 -> i64
fn shape count =
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    for i in 0 .. values.length do
        total = total + values[i]
    total
";

const WHILE: &str = r"export def shape :: i64 -> i64
fn shape count =
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    let mut i = 0
    while i < values.length do
        total = total + values[i]
        i = i + 1
    total
";

const LITERAL_PAST: &str = r"export def shape :: i64 -> i64
fn shape seed =
    let values = [10, 20, 30]
    values[3] + seed
";

const PROVEN: [(&str, &str); 9] = [
    ("forward", FORWARD),
    ("backward", BACKWARD),
    ("standard length", STANDARD_LENGTH),
    ("literal", LITERAL),
    ("constant loop", CONSTANT_LOOP),
    ("guarded", GUARDED),
    ("tail guard", TAIL_GUARD),
    ("counted forward", COUNTED_FORWARD),
    ("counted backward", COUNTED_BACKWARD),
];

const RETAINED: [(&str, &str); 6] = [
    ("bound", BOUND),
    ("replaced", REPLACED),
    ("other", OTHER),
    ("past end", PAST_END),
    ("while", WHILE),
    ("literal past", LITERAL_PAST),
];

fn emitted(source: &str, wasm: bool) -> EmitOutput {
    let module = tsuzuri::analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let options = EmitOptions {
        entry: Entry::Library,
        wasm,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: tsuzuri::llvm::Allocator::System,
        f16: tsuzuri::llvm::F16Path::Soft,
    };
    let first = emit_with_trap_info(&module, options, &sources).unwrap();
    let second = emit_with_trap_info(&module, options, &sources).unwrap();
    assert_eq!(first.ir, second.ir, "IR is deterministic\n{source}");
    assert_eq!(first.trap_sites, second.trap_sites);
    first
}

/// Source text of every `kind` trap site, sorted; native and WASM must agree.
fn sites(source: &str, kind: TrapKind) -> Vec<String> {
    let mut targets = [false, true].map(|wasm| {
        let mut texts: Vec<_> = emitted(source, wasm)
            .trap_sites
            .iter()
            .filter(|site| site.kind == kind)
            .map(|site| source[site.span.start..site.span.end].to_owned())
            .collect();
        texts.sort();
        texts
    });
    assert_eq!(targets[0], targets[1], "native and WASM agree\n{source}");
    std::mem::take(&mut targets[0])
}

#[test]
fn proven_indices_emit_no_bounds_guard() {
    for (name, source) in PROVEN {
        assert_eq!(
            sites(source, TrapKind::BoundsCheck),
            Vec::<String>::new(),
            "{name}"
        );
    }
}

#[test]
fn unproven_indices_keep_bounds_guards_and_sites() {
    // Site texts recorded with the compiler before F12; the function name is the call-context site.
    let expected: [&[&str]; 6] = [
        &["shape", "values[index]"],
        &["shape", "values[i]"],
        &["b[i]", "shape"],
        &["shape", "values[i]"],
        &["shape", "values[i]"],
        &["shape", "values[3]"],
    ];
    for ((name, source), expected) in RETAINED.into_iter().zip(expected) {
        assert_eq!(sites(source, TrapKind::BoundsCheck), expected, "{name}");
    }
}

#[test]
fn other_trap_kinds_are_unchanged() {
    const CREATE: &str = "new [i64](count, \\i -> i * 3 + 1)";
    // (allocation size sites, assertion sites) recorded with the compiler before F12.
    let expected: [(&[&str], &[&str]); 9] = [
        (&[CREATE, "shape"], &["assert (count >= 0)", "shape"]),
        (&[CREATE, "shape"], &["assert (count >= 0)", "shape"]),
        (&[CREATE, "shape"], &["assert (count >= 0)", "shape"]),
        (&[], &["assert (seed >= 0)", "shape"]),
        (&[], &["assert (seed >= 0)", "shape"]),
        (&[], &["assert (index != 7)", "shape"]),
        (&[], &["assert (start != 7)", "shape"]),
        (&[CREATE, "shape"], &["assert (count >= 0)", "shape"]),
        (&[CREATE, "shape"], &["assert (count >= 0)", "shape"]),
    ];
    for ((name, source), (allocation, assertion)) in PROVEN.into_iter().zip(expected) {
        assert_eq!(
            sites(source, TrapKind::AllocationSize),
            allocation,
            "{name}"
        );
        assert_eq!(sites(source, TrapKind::Assert), assertion, "{name}");
    }
}

/// The IR of `source` in one flag mode (PR02), whatever `TSUZURI_RANGE_FLAGS` says.
fn emit_flags(source: &str, flags: RangeFlags) -> String {
    let module = tsuzuri::analyze(source).unwrap();
    let options = EmitOptions {
        entry: Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: tsuzuri::llvm::Allocator::System,
        f16: tsuzuri::llvm::F16Path::Soft,
    };
    emit_with_range_flags(&module, options, flags).unwrap()
}

#[test]
fn range_proofs_add_no_llvm_facts() {
    // F12 removes checks; it adds no `llvm.assume` or `!range`, in any flag mode. The overflow
    // flags belong to PR02: none without a proof (off, and audit, which traps instead), and in
    // proven mode only on integer `add`, `sub` and `mul`.
    for (name, source) in PROVEN {
        for flags in [RangeFlags::Off, RangeFlags::Proven, RangeFlags::Audit] {
            let ir = emit_flags(source, flags);
            for fact in ["llvm.assume", "!range"] {
                assert!(!ir.contains(fact), "{name} {flags:?}: {fact}");
            }
            for line in ir.lines().filter(|line| {
                line.split(|c: char| !c.is_alphanumeric())
                    .any(|word| matches!(word, "nsw" | "nuw"))
            }) {
                let flagged = line.split_once(" = ").is_some_and(|(_, rest)| {
                    ["add ", "sub ", "mul "]
                        .iter()
                        .any(|opcode| rest.starts_with(opcode))
                });
                assert!(
                    flags == RangeFlags::Proven && flagged,
                    "{name} {flags:?}: {line}"
                );
            }
            assert!(
                ir.contains("getelementptr inbounds i64"),
                "{name}: elements are still addressed"
            );
        }
    }
}

#[test]
fn a_loop_that_reads_an_array_has_no_unroll_hint() {
    // A reduction loop without its bounds guard is vectorized best when LLVM is not asked to unroll
    // it first (F12), and LLVM cannot unroll one that keeps its guard: the trap is a second exit
    // (F16). `tests/control.rs` has the loops that get the hint.
    const LOOKUP: &str = r"def weight :: own i64 -> i64
fn weight n = match n with | 0 -> 17 | 1 -> 3 | _ -> 13

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let values = new [i64](count, \i -> i & 3)
    let mut total = 0
    for i in 0 .. values.length - 1 do
        total = total + weight values[i]
    total
";
    const HINT: &str = "llvm.loop.unroll.enable";
    let ir = |source: &str| {
        let module = tsuzuri::analyze(source).unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        };
        emit_with_options(&module, options).unwrap()
    };
    assert!(!ir(FORWARD).contains(HINT), "proven reads");
    assert!(!ir(PAST_END).contains(HINT), "guard kept");
    assert!(
        !ir(LOOKUP).contains(HINT),
        "proven reads under a table lookup"
    );
}
