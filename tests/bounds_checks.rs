use tsuzuri::llvm::{
    EmitOptions, EmitOutput, Entry, RangeFlags, emit_with_options, emit_with_range_flags,
    emit_with_trap_info,
};
use tsuzuri::syntax::Edition;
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
    for i in 0 .. Array.len values - 1 do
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

// PR15 proves the counter of `while i < values.length` (`COUNTER_WHILE`); `i <= values.length`
// leaves the window no room for the read, and the read at `i == values.length` traps.
const WHILE: &str = r"export def shape :: i64 -> i64
fn shape count =
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    let mut i = 0
    while i <= values.length do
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

fn emitted(source: &str, wasm: bool, edition: Option<Edition>) -> EmitOutput {
    let module = match edition {
        None => tsuzuri::analyze(source),
        Some(edition) => tsuzuri::analyze_with_edition(source, edition),
    }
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
    sites_in(source, kind, None)
}

/// `sites` of `source` checked in `edition` (`tsuzuri::analyze`, edition 2026, when `None`).
fn sites_in(source: &str, kind: TrapKind, edition: Option<Edition>) -> Vec<String> {
    let mut targets = [false, true].map(|wasm| {
        let mut texts: Vec<_> = emitted(source, wasm, edition)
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

/// The `llvm.assume` lines of `ir` that are not a length fact of PR09, which is the call
/// `call void @llvm.assume(i1 %c)` with `%c = icmp sge i64 %w, 0` of the length word
/// `%w = extractvalue %tz.<descriptor> <value>, 1` of an array, list, `Vec` or string.
fn assumes_beyond_lengths(ir: &str) -> Vec<String> {
    const DESCRIPTORS: [&str; 5] = [
        "%tz.array ",
        "%tz.list ",
        "%tz.vec ",
        "%tz.string ",
        "%tz.utf8string ",
    ];
    let mut definitions = std::collections::BTreeMap::new();
    let mut foreign = Vec::new();
    for line in ir.lines() {
        if line.starts_with("define ") {
            definitions.clear();
        }
        let line = line.trim();
        if let Some((name, value)) = line.split_once(" = ") {
            definitions.insert(name, value);
        }
        if !line.contains("llvm.assume") || line == "declare void @llvm.assume(i1)" {
            continue;
        }
        let length = line
            .strip_prefix("call void @llvm.assume(i1 ")
            .and_then(|fact| definitions.get(fact.strip_suffix(')')?))
            .and_then(|compare| compare.strip_prefix("icmp sge i64 ")?.strip_suffix(", 0"))
            .and_then(|word| definitions.get(word).copied())
            .is_some_and(|word_def| {
                if let Some(extract) = word_def.strip_prefix("extractvalue ") {
                    return extract.ends_with(", 1")
                        && DESCRIPTORS.iter().any(|ty| extract.starts_with(ty));
                }
                word_def
                    .strip_prefix("load i64, ptr ")
                    .map(|address| address.split(',').next().unwrap_or(""))
                    .and_then(|address| definitions.get(address))
                    .is_some_and(|gep| {
                        gep.starts_with("getelementptr inbounds %tz.vec, ptr ")
                            && gep.ends_with(", i32 0, i32 1")
                    })
            });
        if !length {
            foreign.push(line.to_owned());
        }
    }
    foreign
}

#[test]
fn range_proofs_add_no_llvm_facts() {
    // F12 removes checks; it adds no `llvm.assume` or `!range` of its own, in any flag mode. The
    // only assumptions are PR09's: a length word is not negative, with or without a proof. The
    // overflow flags belong to PR02: none without a proof (off, and audit, which traps instead),
    // and in proven mode only on integer `add`, `sub` and `mul`.
    for (name, source) in PROVEN {
        for flags in [RangeFlags::Off, RangeFlags::Proven, RangeFlags::Audit] {
            let ir = emit_flags(source, flags);
            assert!(!ir.contains("!range"), "{name} {flags:?}: !range");
            assert_eq!(
                assumes_beyond_lengths(&ir),
                Vec::<String>::new(),
                "{name} {flags:?}"
            );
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

/// PR09: guards that only hold because a length is not negative. Each function reads the bytes
/// (or units) at `pos` and after it under `pos >= 0 && pos <= length - n`, with no `assert` on the
/// length; `short4` is the control, whose guard leaves `pos + 3` unchecked. `total` is a public
/// entry, whose wrapper checks the host's length before any fact holds.
const LENGTH_GUARDED: &str = r#"def slice4 :: ref [ubyte] -> i64 -> i64
fn slice4 data pos =
    if pos >= 0 && pos <= data.length - 4 then
        (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
    else
        -1

def slice8 :: ref [ubyte] -> i64 -> i64
fn slice8 data pos =
    if pos >= 0 && pos <= data.length - 8 then
        (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24) ||| ((data[pos + 4] as i64) <<< 32) ||| ((data[pos + 5] as i64) <<< 40) ||| ((data[pos + 6] as i64) <<< 48) ||| ((data[pos + 7] as i64) <<< 56)
    else
        -1

def owned4 :: [ubyte] -> i64 -> i64
fn owned4 data pos =
    if pos >= 0 && pos <= data.length - 4 then
        (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
    else
        -1

def vec4 :: ref Vec<ubyte> -> i64 -> i64
fn vec4 data pos =
    if pos >= 0 && pos <= Vec.len data - 4 then
        (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
    else
        -1

def text2 :: ref string -> i64 -> i64
fn text2 text pos =
    if pos >= 0 && pos <= text.length - 2 then
        (text[pos] as i64) ||| ((text[pos + 1] as i64) <<< 16)
    else
        -1

def short4 :: ref [ubyte] -> i64 -> i64
fn short4 data pos =
    if pos >= 0 && pos <= data.length - 3 then
        (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
    else
        -1

export def total :: ref [i64] -> i64
fn total values =
    let mut sum = 0
    for i in 0 ..< values.length do
        sum = sum + values[i]
    sum

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let bytes = new [ubyte](count, \i -> (i & 255) as ubyte)
    let mut vector: Vec<ubyte> = Vec.empty()
    vector = Vec.push_owned 1ubyte vector
    let text = $"{count}"
    let read = slice4 (ref bytes) count + slice8 (ref bytes) count + vec4 (ref vector) count
    read + text2 (ref text) count + short4 (ref bytes) count + owned4 bytes count
"#;

/// The functions of `LENGTH_GUARDED` that only read, with whether their guard covers every read.
const READERS: [(&str, bool); 6] = [
    ("slice4", true),
    ("slice8", true),
    ("owned4", true),
    ("vec4", true),
    ("text2", true),
    ("short4", false),
];

fn library_ir(source: &str, wasm: bool) -> String {
    let module = tsuzuri::analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let options = EmitOptions {
        entry: Entry::Library,
        wasm,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: tsuzuri::llvm::Allocator::System,
        f16: tsuzuri::llvm::F16Path::Soft,
    };
    let ir = emit_with_options(&module, options).unwrap();
    assert_eq!(
        ir,
        emit_with_options(&module, options).unwrap(),
        "IR is deterministic"
    );
    ir
}

/// The text of the function whose name contains `symbol`, from its `define` line to its `}`.
fn function<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let start = ir
        .match_indices("define ")
        .map(|(start, _)| start)
        .find(|&start| ir[start..].lines().next().unwrap().contains(symbol))
        .unwrap_or_else(|| panic!("no {symbol}"));
    let end = start + ir[start..].find("\n}\n").unwrap();
    &ir[start..end]
}

#[test]
fn lengths_are_assumed_not_negative_after_the_public_checks() {
    for wasm in [false, true] {
        let ir = library_ir(LENGTH_GUARDED, wasm);
        assert_eq!(assumes_beyond_lengths(&ir), Vec::<String>::new());
        assert_eq!(ir.matches("declare void @llvm.assume(i1)").count(), 1);
        // A descriptor parameter has its fact once, before the body, on the parameter.
        for name in ["slice4", "slice8", "owned4", "short4"] {
            let body = function(&ir, &format!("@tz.fn.Main.{name}("));
            let lines: Vec<&str> = body.lines().map(str::trim).collect();
            let head = lines
                .iter()
                .position(|line| line.ends_with("= extractvalue %tz.array %arg0, 1"))
                .unwrap_or_else(|| panic!("{name}\n{body}"));
            let (word, _) = lines[head].split_once(" = ").unwrap();
            let (fact, _) = lines[head + 1].split_once(" = ").unwrap();
            assert_eq!(lines[head + 1], format!("{fact} = icmp sge i64 {word}, 0"));
            assert_eq!(
                lines[head + 2],
                format!("call void @llvm.assume(i1 {fact})")
            );
        }
        // A reference to a string or a `Vec` is a pointer: the read of its length has the fact,
        // both when `Vec.len` lowers inline (`vec4`) and when lifted as a function value.
        for symbol in ["@tz.fn.Main.text2(", "@tz.fn.Main.vec4("] {
            assert!(
                function(&ir, symbol).contains("call void @llvm.assume("),
                "{symbol}"
            );
        }
        let lifted = library_ir(
            "export def apply_len :: i64\nfn apply_len =\n    let v: Vec<i64> = Vec.empty()\n    let f = Vec.len\n    f (ref v)\n",
            wasm,
        );
        assert_eq!(assumes_beyond_lengths(&lifted), Vec::<String>::new());
        assert!(
            function(&lifted, "@tz.builtin.Vec.len.").contains("call void @llvm.assume("),
            "{lifted}"
        );
        // The public wrapper has no fact: its unsigned check rejects a negative host length.
        let wrapper = function(&ir, "@tz_total(");
        assert!(!wrapper.contains("llvm.assume"), "{wrapper}");
        assert!(wrapper.contains("icmp ule i64 %arg0_len, "), "{wrapper}");
    }
}

/// `ir` compiled by Clang at `-O3` with `arguments`, after each function in `symbols` became
/// `noinline` external so that no caller's facts or argument promotion reach it.
fn optimized_symbols(
    ir: &str,
    wasm: bool,
    symbols: &[&str],
    arguments: &[&str],
    name: &str,
) -> String {
    let isolated: String = ir
        .lines()
        .map(|line| {
            let reader = line.starts_with("define internal ")
                && symbols
                    .iter()
                    .any(|symbol| line.contains(&format!("@tz.fn.Main.{symbol}(")));
            if reader {
                format!(
                    "{}\n",
                    line.replacen("define internal ", "define ", 1).replacen(
                        ") nounwind",
                        ") nounwind noinline",
                        1
                    )
                )
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-bounds-{}-{name}-{wasm}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let input = directory.join("input.ll");
    let output = directory.join("output.s");
    std::fs::write(&input, isolated).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let mut command = std::process::Command::new(clang);
    if wasm {
        command.arg("--target=wasm32-unknown-unknown");
    }
    let result = command
        .args(["-O3", "-S", "-Wno-override-module", "-x", "ir"])
        .args(arguments)
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .output()
        .expect("clang runs");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    // On Windows the line endings of `-S` depend on the Clang version (21: LF in a file, 22: CRLF);
    // `function` and the checks match `\n`, so they read LF (GA03).
    let text = std::fs::read_to_string(&output)
        .unwrap()
        .replace("\r\n", "\n");
    std::fs::remove_dir_all(&directory).unwrap();
    text
}

fn optimized(ir: &str, wasm: bool, arguments: &[&str], name: &str) -> String {
    let symbols: Vec<&str> = READERS.iter().map(|(reader, _)| *reader).collect();
    optimized_symbols(ir, wasm, &symbols, arguments, name)
}

#[test]
fn llvm_removes_the_checks_that_a_guarded_length_covers() {
    // Before PR09 each reader kept one check per read at `-O3` (slice8: 8), as a reader still does
    // when its guard does not cover every read. PR24 proves `else`-guarded `Vec` and string reads
    // at the frontend too, so WebAssembly removes the checks of `vec4` and combines its four loads
    // just like native.
    for wasm in [false, true] {
        let ir = optimized(
            &library_ir(LENGTH_GUARDED, wasm),
            wasm,
            &["-emit-llvm"],
            "ir",
        );
        for (name, covered) in READERS {
            let body = function(&ir, &format!("@tz.fn.Main.{name}("));
            let checks = body.matches("call void @llvm.trap()").count();
            if covered {
                assert_eq!(checks, 0, "{name} wasm={wasm}\n{body}");
            } else {
                assert!(checks > 0, "{name} wasm={wasm}\n{body}");
            }
        }
    }
    // Without the checks the bytes are one load (LoadCombine), here in the WebAssembly assembly,
    // which every host's Clang writes alike. The `i32` loads of `owned4` free its array.
    let assembly = optimized(&library_ir(LENGTH_GUARDED, true), true, &[], "assembly");
    let reads = |name: &str| {
        let start = assembly.find(&format!("\ntz.fn.Main.{name}:")).unwrap();
        let end = start + assembly[start..].find("end_function").unwrap();
        assembly[start..end]
            .split_whitespace()
            .filter(|word| word.starts_with("i64.load"))
            .collect::<Vec<_>>()
    };
    assert_eq!(reads("slice4"), ["i64.load32_u"]);
    assert_eq!(reads("slice8"), ["i64.load"]);
    assert_eq!(reads("owned4"), ["i64.load32_u"]);
    // `vec4` takes `ref Vec<ubyte>` (pointer to `%tz.vec`), so it loads the length (`i64.load`)
    // and then LoadCombines the four unchecked byte reads into one `i64.load32_u`.
    assert_eq!(reads("vec4"), ["i64.load", "i64.load32_u"]);
}

/// PR31: `ref Vec<ubyte>`, `ref mut Vec<ubyte>`, and `ref Packet` (`Vec<ubyte>` and `[ubyte]`
/// fields) whose length guard goes through a local binding or mutable reference so `ranges.rs`
/// keeps all four bounds checks in frontend IR; LLVM `-O3` must unify the descriptor length loads
/// on both native and `wasm32` (where `%tz.vec` and `%tz.array` carry 4 bytes of pointer padding)
/// and LoadCombine the four byte reads into a single 32-bit load.
const PR31_UNPROVEN_VEC_AND_RECORD: &str = r#"record Packet { bytes: [ubyte], buf: Vec<ubyte> }

def vec_let4 :: ref Vec<ubyte> -> i64 -> i64
fn vec_let4 data pos =
    if pos >= 0 then
        let count = Vec.len data
        if pos <= count - 4 then
            (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

def vec_prop4 :: ref Vec<ubyte> -> i64 -> i64
fn vec_prop4 data pos =
    if pos >= 0 then
        let count = data.length
        if pos <= count - 4 then
            (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

def vec_mut4 :: ref mut Vec<ubyte> -> i64 -> i64
fn vec_mut4 data pos =
    if pos >= 0 then
        let count = Vec.len (ref data)
        if pos <= count - 4 then
            (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

def record_vec4 :: ref Packet -> i64 -> i64
fn record_vec4 pkt pos =
    if pos >= 0 then
        let count = Vec.len (ref pkt.buf)
        if pos <= count - 4 then
            (pkt.buf[pos] as i64) ||| ((pkt.buf[pos + 1] as i64) <<< 8) ||| ((pkt.buf[pos + 2] as i64) <<< 16) ||| ((pkt.buf[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

def record_arr4 :: ref Packet -> i64 -> i64
fn record_arr4 pkt pos =
    if pos >= 0 then
        let count = Array.len (ref pkt.bytes)
        if pos <= count - 4 then
            (pkt.bytes[pos] as i64) ||| ((pkt.bytes[pos + 1] as i64) <<< 8) ||| ((pkt.bytes[pos + 2] as i64) <<< 16) ||| ((pkt.bytes[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

def vec_short4 :: ref Vec<ubyte> -> i64 -> i64
fn vec_short4 data pos =
    if pos >= 0 then
        let count = Vec.len data
        if pos <= count - 3 then
            (data[pos] as i64) ||| ((data[pos + 1] as i64) <<< 8) ||| ((data[pos + 2] as i64) <<< 16) ||| ((data[pos + 3] as i64) <<< 24)
        else
            -1
    else
        -1

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let bytes = new [ubyte](count, \i -> (i & 255) as ubyte)
    let mut vector = Vec.of_array (Array.copy (ref bytes))
    let pkt = Packet { bytes: bytes, buf: Vec.clone (ref vector) }
    let a = vec_let4 (ref vector) count + vec_prop4 (ref vector) count + vec_mut4 (ref mut vector) count
    a + record_vec4 (ref pkt) count + record_arr4 (ref pkt) count + vec_short4 (ref vector) count

test "PR31 scalar Vec and record-field descriptor loads agree across boundaries" =
    let empty: Vec<ubyte> = Vec.empty()
    let empty_pkt = Packet { bytes: [], buf: Vec.empty() }
    Test.is_true (vec_let4 (ref empty) 0 == -1 && vec_prop4 (ref empty) 0 == -1)
    Test.is_true (record_vec4 (ref empty_pkt) 0 == -1 && record_arr4 (ref empty_pkt) 0 == -1)

    let raw: [ubyte] = [0x11, 0x22, 0x33, 0x44, 0x55]
    let mut vec = Vec.of_array (Array.copy (ref raw))
    let pkt = Packet { bytes: raw, buf: Vec.clone (ref vec) }
    let w0 = 0x44332211
    let w1 = 0x55443322
    Test.is_true (vec_let4 (ref vec) (-1) == -1 && vec_let4 (ref vec) 0 == w0 && vec_let4 (ref vec) 1 == w1 && vec_let4 (ref vec) 2 == -1)
    Test.is_true (vec_prop4 (ref vec) 0 == w0 && vec_prop4 (ref vec) 1 == w1 && vec_prop4 (ref vec) 2 == -1)
    Test.is_true (vec_mut4 (ref mut vec) 0 == w0 && vec_mut4 (ref mut vec) 1 == w1 && vec_mut4 (ref mut vec) 2 == -1)
    Test.is_true (record_vec4 (ref pkt) 0 == w0 && record_vec4 (ref pkt) 1 == w1 && record_vec4 (ref pkt) 2 == -1)
    Test.is_true (record_arr4 (ref pkt) 0 == w0 && record_arr4 (ref pkt) 1 == w1 && record_arr4 (ref pkt) 2 == -1)
"#;

#[test]
fn wasm32_unifies_scalar_vec_and_record_field_descriptor_loads() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};

    const COVERED: &[(&str, bool)] = &[
        ("vec_let4", true),
        ("vec_prop4", true),
        ("vec_mut4", true),
        ("record_vec4", true),
        ("record_arr4", true),
        ("vec_short4", false),
    ];
    let symbols: Vec<&str> = COVERED.iter().map(|(name, _)| *name).collect();

    for wasm in [false, true] {
        let raw_ir = library_ir(PR31_UNPROVEN_VEC_AND_RECORD, wasm);
        assert_eq!(assumes_beyond_lengths(&raw_ir), Vec::<String>::new());
        // None of these six shapes is proven at the frontend: each keeps all four bounds traps in
        // unoptimized IR, and none emits a padded aggregate `load %tz.vec, ptr` reload.
        for &(name, _) in COVERED {
            let body = function(&raw_ir, &format!("@tz.fn.Main.{name}("));
            assert_eq!(
                body.matches("call void @llvm.trap()").count(),
                4,
                "frontend IR must retain 4 checks in {name} wasm={wasm}\n{body}"
            );
            assert!(
                !body.contains("load %tz.vec, ptr"),
                "{name} wasm={wasm} still emits aggregate `%tz.vec` load:\n{body}"
            );
        }

        let opt_ir = optimized_symbols(&raw_ir, wasm, &symbols, &["-emit-llvm"], "pr31-ir");
        for &(name, covered) in COVERED {
            let body = function(&opt_ir, &format!("@tz.fn.Main.{name}("));
            let checks = body.matches("call void @llvm.trap()").count();
            if covered {
                assert_eq!(checks, 0, "{name} wasm={wasm}\n{body}");
            } else {
                assert!(checks > 0, "{name} wasm={wasm}\n{body}");
            }
        }
    }

    let assembly = optimized_symbols(
        &library_ir(PR31_UNPROVEN_VEC_AND_RECORD, true),
        true,
        &symbols,
        &[],
        "pr31-asm",
    );
    let reads = |name: &str| {
        let start = assembly.find(&format!("\ntz.fn.Main.{name}:")).unwrap();
        let end = start + assembly[start..].find("end_function").unwrap();
        assembly[start..end]
            .split_whitespace()
            .filter(|word| word.starts_with("i64.load"))
            .collect::<Vec<_>>()
    };
    for name in [
        "vec_let4",
        "vec_prop4",
        "vec_mut4",
        "record_vec4",
        "record_arr4",
    ] {
        assert_eq!(reads(name), ["i64.load", "i64.load32_u"], "{name}");
    }

    let module =
        tsuzuri::analyze_with_edition(PR31_UNPROVEN_VEC_AND_RECORD, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    backend: Backend::Llvm,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

/// PR10: a hash table probe after `assert (table.length >= 65536)`, each read masked to 16 bits.
const ASSERTED_MASK: &str = r"def lookup :: ref [i64] -> i64 -> i64
fn lookup table h =
    assert (table.length >= 65536)
    table[h & 0xFFFF] + table[(h >>> 16) & 0xFFFF]

export def shape :: i64 -> i64
fn shape h =
    let table = new [i64](65536, \i -> i * 3)
    lookup table h
";

/// PR10: a byte histogram; the counts are written in place, which keeps their length.
const BYTE_TABLE: &str = r"def histogram :: ref [ubyte] -> i64
fn histogram data =
    let mut counts = new [i64](256, \_ -> 0)
    for i in 0 ..< data.length do
        let b = data[i] as i64
        counts[b] = counts[b] + 1
    counts[0] + counts[255]

export def shape :: i64 -> i64
fn shape count =
    let data = new [ubyte](count, \i -> (i * 7) as ubyte)
    histogram data
";

/// PR10: the array field of a `ref mut` record, written in place across the calls of a loop that
/// do not lend the record; the shifted mask and the slot after it stay below the asserted length.
const FIELD_TABLE: &str = r"record Slots { slots: [i64], used: i64 }

def mix :: i64 -> i64
fn mix h = h * 40503 + (h >>> 7)

def fill :: ref mut Slots -> i64 -> i64
fn fill table count =
    assert (table.slots.length >= 65536)
    for i in 0 ..< count do
        let slot = (mix i & 0x7FFF) <<< 1
        table.slots[slot] = table.slots[slot] + i
        table.slots[slot + 1] = table.used
        table.used = table.used + 1
    table.used

export def shape :: i64 -> i64
fn shape count =
    let mut table = Slots { slots: new [i64](65536, \_ -> 0), used: 0 }
    fill (ref mut table) count
";

/// PR10: the Huffman decode shape, a mask that a guard bounds by the table's length.
const GUARDED_MASK: &str = r"def decode :: ref [i64] -> i64 -> i64u -> i64
fn decode table mask bits =
    assert (mask >= 0 && mask < table.length)
    let wide = mask as i64u
    table[(bits & wide) as i64]

export def shape :: i64 -> i64
fn shape bits =
    let table = new [i64](512, \i -> i * 2 + 1)
    decode table 511 (bits as i64u)
";

/// PR10, kept: the asserted length is one short of what the mask reaches.
const SHORT_ASSERT: &str = r"export def lookup :: ref [i64] -> i64 -> i64
fn lookup table h =
    assert (table.length >= 65535)
    table[h & 0xFFFF]

export def shape :: i64 -> i64
fn shape h =
    let table = new [i64](65536, \i -> i * 3)
    lookup table h
";

/// PR10, kept: a byte indexes a table of 255 counts.
const SHORT_BYTE_TABLE: &str = r"export def shape :: i64 -> i64
fn shape value =
    let mut counts = new [i64](255, \_ -> 0)
    let b = (value as ubyte) as i64
    counts[b] = counts[b] + 1
    counts[b]
";

/// PR10, kept: a call that borrows the record mutably can replace its array field.
const LENT_FIELD: &str = r"record Slots { slots: [i64], used: i64 }

def shrink :: ref mut Slots -> unit
fn shrink table = { table.slots = new [i64](1, \_ -> 0); }

def refill :: ref mut Slots -> i64 -> i64
fn refill table h =
    assert (table.slots.length >= 65536)
    shrink table
    table.slots[h & 0xFFFF]

export def shape :: i64 -> i64
fn shape h =
    let mut table = Slots { slots: new [i64](65536, \i -> i), used: 0 }
    refill (ref mut table) h
";

/// PR10, kept: the field itself is replaced after the `assert`.
const REPLACED_FIELD: &str = r"record Slots { slots: [i64], used: i64 }

def refill :: ref mut Slots -> i64 -> i64
fn refill table h =
    assert (table.slots.length >= 65536)
    table.slots = new [i64](1, \_ -> 0)
    table.slots[h & 0xFFFF]

export def shape :: i64 -> i64
fn shape h =
    let mut table = Slots { slots: new [i64](65536, \i -> i), used: 0 }
    refill (ref mut table) h
";

/// PR10, kept: the array is replaced after the `assert`.
const REPLACED_AFTER_ASSERT: &str = r"export def shape :: i64 -> i64
fn shape h =
    let mut values = new [i64](65536, \i -> i)
    assert (values.length >= 65536)
    values = new [i64](2, \i -> i + 5)
    values[h & 0xFFFF]
";

/// PR10, kept: without `mask >= 0` a negative mask keeps any value of `bits`.
const UNSIGNED_GUARD: &str = r"export def decode :: ref [i64] -> i64 -> i64 -> i64
fn decode table mask bits =
    assert (mask < table.length)
    table[bits & mask]

export def shape :: i64 -> i64
fn shape bits =
    let table = new [i64](512, \i -> i)
    decode table 511 bits
";

const PR10_PROVEN: [(&str, &str); 4] = [
    ("asserted mask", ASSERTED_MASK),
    ("byte table", BYTE_TABLE),
    ("field table", FIELD_TABLE),
    ("guarded mask", GUARDED_MASK),
];

const PR10_RETAINED: [(&str, &str, &str); 6] = [
    ("short assert", SHORT_ASSERT, "table[h & 0xFFFF]"),
    ("short byte table", SHORT_BYTE_TABLE, "counts[b]"),
    ("lent field", LENT_FIELD, "table.slots[h & 0xFFFF]"),
    ("replaced field", REPLACED_FIELD, "table.slots[h & 0xFFFF]"),
    (
        "replaced after assert",
        REPLACED_AFTER_ASSERT,
        "values[h & 0xFFFF]",
    ),
    ("unsigned guard", UNSIGNED_GUARD, "table[bits & mask]"),
];

#[test]
fn asserts_masks_and_array_fields_prove_their_indices() {
    for (name, source) in PR10_PROVEN {
        assert_eq!(
            sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028)),
            Vec::<String>::new(),
            "{name}"
        );
        // The `assert`s stay: each is a trap of its own, before the reads that it proves.
        let asserts = sites_in(source, TrapKind::Assert, Some(Edition::E2028));
        assert_eq!(
            asserts.iter().any(|site| site.starts_with("assert (")),
            source.contains("assert ("),
            "{name}: {asserts:?}"
        );
    }
}

#[test]
fn unproven_masks_and_replaced_arrays_keep_their_checks() {
    for (name, source, read) in PR10_RETAINED {
        let sites = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }
}

#[test]
fn pr10_proofs_add_no_llvm_facts() {
    // As F12: the removed checks leave no `llvm.assume` or `!range` of their own behind.
    for (name, source) in PR10_PROVEN {
        let module = tsuzuri::analyze_with_edition(source, Edition::E2028).unwrap();
        for flags in [RangeFlags::Off, RangeFlags::Proven] {
            let options = EmitOptions {
                entry: Entry::Library,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: tsuzuri::llvm::Allocator::System,
                f16: tsuzuri::llvm::F16Path::Soft,
            };
            let ir = emit_with_range_flags(&module, options, flags).unwrap();
            assert!(!ir.contains("!range"), "{name} {flags:?}: !range");
            assert_eq!(
                assumes_beyond_lengths(&ir),
                Vec::<String>::new(),
                "{name} {flags:?}"
            );
        }
    }
}

// F19: `Simd.load`/`Simd.store` whose whole vector a window of a condition, an `assert`ed length
// or a literal length proves in range.
const SIMD_PROVEN: [(&str, &str); 8] = [
    (
        "unrolled counter",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let newline: i8ux16 = Simd.splat 10ubyte
    let mut count = 0
    let mut hits = 0
    while count <= data.length - 64 do
        let a: i8ux16 = Simd.load data count
        let b: i8ux16 = Simd.load data (count + 16)
        let c: i8ux16 = Simd.load data (32 + count)
        let d: i8ux16 = Simd.load data (count + 48)
        if Simd.any (Simd.eq a newline ||| Simd.eq b newline ||| Simd.eq c newline ||| Simd.eq d newline) then hits = hits + 1
        count = count + 64
    hits
",
    ),
    (
        "guarded parameter",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    if start >= 0 && start <= data.length - 4 then
        let v: i64x2 = Simd.load data start
        let w: i64x2 = Simd.load data (start + 2)
        Simd.sum_lanes (v + w)
    else
        0
",
    ),
    (
        "remaining length",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    if data.length - start > 3 && 0 <= start then
        let v: i64x4 = Simd.load (ref data) start
        Simd.sum_lanes v
    else
        0
",
    ),
    (
        "asserted length",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    assert (data.length >= 32)
    let low: i8ux16 = Simd.load data 0
    let high: i8ux16 = Simd.load data 16
    (Simd.to_bitmask (Simd.eq low high)) as i64
",
    ),
    (
        "literal length",
        r"export def shape :: i64 -> i64
fn shape seed =
    let data = [seed, 2, 3, 4, 5, 6, 7, 8]
    let low: i64x4 = Simd.load (ref data) 0
    let high: i64x4 = Simd.load (ref data) 4
    Simd.sum_lanes (low + high)
",
    ),
    (
        "bounded counter of a for loop",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total = 0
    for i in 0 ..< 100 do
        if i + 2 <= data.length then
            let lanes: i64x2 = Simd.load data i
            total = total + Simd.sum_lanes lanes
    total
",
    ),
    (
        "store counter",
        r"def fill :: ref mut [i32..] -> unit
fn fill out =
    let seven: i32x4 = Simd.splat 7i32
    let mut index = 0
    while index < out.length - 3 do
        Simd.store out index seven
        index = index + 4

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let mut values = Array.init count (\_ -> 0i32)
    fill (ref mut values)
    let mut index = 0
    let ones: i32x8 = Simd.splat 1i32
    while index <= values.length - 8 do
        Simd.store (ref mut values) index ones
        index = index + 8
    values.length
",
    ),
    (
        "two counters",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total: i64x2 = Simd.splat 0
    let mut index = 0
    let mut other = 0
    while index <= data.length - 2 && other <= data.length - 4 do
        total = total + Simd.load data index + Simd.load data (other + 2)
        index = index + 2
        other = other + 1
    Simd.sum_lanes total
",
    ),
];

// The same accesses where the vector can leave the slice: each keeps its check.
const SIMD_RETAINED: [(&str, &str); 10] = [
    (
        "sum that may wrap",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    if start >= 0 && start + 4 <= data.length then
        let lanes: i64x4 = Simd.load data start
        Simd.sum_lanes lanes
    else
        0
",
    ),
    (
        "may be negative",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    if start <= data.length - 4 then
        let lanes: i64x4 = Simd.load data start
        Simd.sum_lanes lanes
    else
        0
",
    ),
    (
        "one lane short",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut count = 0
    let mut total = 0
    while count <= data.length - 15 do
        let lanes: i8ux16 = Simd.load data count
        total = total + (Simd.to_bitmask (Simd.eq lanes (Simd.splat 0ubyte))) as i64
        count = count + 15
    total
",
    ),
    (
        "offset past the window",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut count = 0
    let mut total = 0
    while count <= data.length - 16 do
        let lanes: i8ux16 = Simd.load data (count + 8)
        total = total + (Simd.to_bitmask (Simd.eq lanes (Simd.splat 0ubyte))) as i64
        count = count + 16
    total
",
    ),
    (
        "step beyond the window",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total: i64x2 = Simd.splat 0
    let mut index = 0
    while index <= data.length - 2 do
        total = total + Simd.load data index
        index = index + 3
    Simd.sum_lanes total
",
    ),
    (
        "read after the step",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total: i64x2 = Simd.splat 0
    let mut index = 0
    while index <= data.length - 2 do
        index = index + 2
        total = total + Simd.load data index
    Simd.sum_lanes total
",
    ),
    (
        "nested loop",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total: i64x2 = Simd.splat 0
    let mut index = 0
    while index <= data.length - 2 do
        for _ in 0 ..< 2 do
            total = total + Simd.load data index
            index = index + 2
    Simd.sum_lanes total
",
    ),
    (
        "counter that doubles",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut total: i64x2 = Simd.splat 0
    let mut index = 1
    while index <= data.length - 2 do
        total = total + Simd.load data index
        index = index * 2
    Simd.sum_lanes total
",
    ),
    (
        "replaced array",
        r"export def shape :: i64 -> i64
fn shape count =
    let mut data = [1, 2, 3, 4]
    let mut total: i64x2 = Simd.splat 0
    let mut index = 0
    while index <= data.length - 2 do
        total = total + Simd.load (ref data) index
        data = [5]
        index = index + 2
    Simd.sum_lanes total + count
",
    ),
    (
        "asserted length too short",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    assert (data.length >= 31)
    let high: i8ux16 = Simd.load data 16
    (Simd.to_bitmask (Simd.eq high high)) as i64
",
    ),
];

/// The calls of the checked wrappers whose names contain one of `wrappers` in the functions of
/// `Main`. A proved access is written in place without its check; the unused wrapper (and the
/// closure thunk of every function) stays in the text until LLVM removes it.
fn checked_calls(ir: &str, wrappers: &[&str]) -> usize {
    let mut user = false;
    ir.lines()
        .filter(|line| {
            if line.starts_with("define ") {
                user = line.contains("@tz.fn.Main.");
            }
            user && line.contains(" call ") && wrappers.iter().any(|name| line.contains(name))
        })
        .count()
}

const SIMD_WRAPPERS: [&str; 2] = ["$builtin.Simd.load", "$builtin.Simd.store"];

#[test]
fn simd_accesses_in_windows_emit_no_bounds_guard() {
    for (name, source) in SIMD_PROVEN {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, None).ir;
            assert_eq!(checked_calls(&ir, &SIMD_WRAPPERS), 0, "{name}\n{ir}");
            assert!(ir.contains(", align 1"), "{name}");
        }
    }
    for (name, source) in SIMD_RETAINED {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, None).ir;
            assert!(
                checked_calls(&ir, &SIMD_WRAPPERS) > 0,
                "{name} keeps its check"
            );
        }
    }
}

// PR15: the window `0 <= pos` and `pos <= len - k` (or `pos < len - k`, `len - pos >= k`) of a
// condition proves the reads at `pos + c` with `c + width <= k` until `pos` moves; `pos = pos + c`
// leaves `k - c`. The position here moves by a step that the data decides.
const COUNTER_WHILE: &str = r"export def shape :: i64 -> i64
fn shape count =
    let values = new [i64](count, \i -> i * 3 + 1)
    let mut total = 0
    let mut i = 0
    while i < values.length do
        total = total + values[i]
        i = i + 1
    total
";

const SUM: &str = r"def sum :: ref [i64] -> i64
fn sum part =
    let mut total = 0
    for i in 0 ..< part.length do
        total = total + part[i]
    total
";

const PR15_PROVEN: [(&str, &str); 6] = [
    (
        "variable step",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        total = total + data[pos] + data[pos + 15]
        pos = pos + 1 + (data[pos + 7] & 7)
    total
",
    ),
    ("counter while", COUNTER_WHILE),
    (
        "literal steps",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        total = total + data[pos]
        pos += 8
        total = total + data[pos + 7]
        pos += 8
    total
",
    ),
    (
        "slices",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 8 do
        total = total + sum (ref data[pos + 2 ..< pos + 6]) + sum (ref data[pos ..= pos + 7])
        pos = pos + 1 + (data[pos] & 3)
    total
",
    ),
    (
        "outer window",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos < data.length do
        if data[pos] == 0 && pos <= data.length - 3 then
            total = total + data[pos + 1] + data[pos + 2]
            pos = pos + 3
        else
            pos = pos + 1
    total
",
    ),
    (
        "guarded parameter",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data pos =
    if pos >= 0 && pos <= data.length - 4 then data[pos] + data[pos + 1] + data[pos + 2] + data[pos + 3] else 0
",
    ),
];

// The same reads where the window does not cover them: each keeps its check.
const PR15_RETAINED: [(&str, &str, &str); 7] = [
    (
        "past the slack",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        total = total + data[pos + 16]
        pos = pos + 1 + (data[pos] & 7)
    total
",
        "data[pos + 16]",
    ),
    (
        "may be negative",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    let mut pos = start
    let mut total = 0
    while pos <= data.length - 16 do
        total = total + data[pos]
        pos = pos + 16
    total
",
        "data[pos]",
    ),
    (
        "after the step",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        total = total + data[pos]
        pos += 8
        total = total + data[pos + 12]
        pos += 8
    total
",
        "data[pos + 12]",
    ),
    (
        "inner loop",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        for _ in 0 ..< 4 do
            total = total + data[pos]
            pos = pos + 6
    total
",
        "data[pos]",
    ),
    (
        "slice past the slack",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 8 do
        total = total + sum (ref data[pos ..< pos + 9])
        pos = pos + 1 + (data[pos] & 3)
    total
",
        "(ref data[pos ..< pos + 9])",
    ),
    (
        "reversed slice",
        r"export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 8 do
        total = total + sum (ref data[pos + 4 ..< pos + 2])
        pos = pos + 1 + (data[pos] & 3)
    total
",
        "(ref data[pos + 4 ..< pos + 2])",
    ),
    (
        "lent position",
        r"def advance :: ref mut i64 -> unit
fn advance pos = { deref pos = deref pos + 1; }

export def shape :: ref [i64] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 4 do
        total = total + data[pos]
        advance (ref mut pos)
    total
",
        "data[pos]",
    ),
];

#[test]
fn slack_windows_prove_reads_until_the_position_moves() {
    for (name, source) in PR15_PROVEN {
        let source = format!("{SUM}\n{source}");
        // The public entry checks the array that the host passes, a site named `shape`.
        let sites: Vec<String> = sites_in(&source, TrapKind::BoundsCheck, Some(Edition::E2028))
            .into_iter()
            .filter(|site| site != "shape")
            .collect();
        assert_eq!(sites, Vec::<String>::new(), "{name}");
    }
    for (name, source, read) in PR15_RETAINED {
        let source = format!("{SUM}\n{source}");
        let sites = sites_in(&source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }
}

const BYTES_WRAPPERS: [&str; 1] = ["$builtin.Bytes."];

// PR15: the `Bytes` word accesses and `Simd.load` in the windows of a moving position.
const PR15_ACCESSES: [(&str, &str); 4] = [
    (
        "vector at a variable step",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        let lanes: i8ux16 = Simd.load data pos
        total = total + (Simd.to_bitmask (Simd.eq lanes (Simd.splat 0ubyte))) as i64
        pos = pos + 1 + ((data[pos] as i64) & 15)
    total
",
    ),
    (
        "words at a variable step",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        let word = Bytes.load_u64_le pos data
        let half = Bytes.load_u32_be (pos + 8) data
        let last = Bytes.load_u16_le (pos + 14) data
        total = total + (word as i64) + (half as i64) + (last as i64)
        pos = pos + 1 + ((data[pos] as i64) & 15)
    total
",
    ),
    (
        "stored words",
        r"def fill :: ref mut [ubyte..] -> unit
fn fill out =
    let mut at = 0
    while at >= 0 && at <= out.length - 8 do
        Bytes.store_u64_be at 258i64u out
        Bytes.store_u16_le (at + 6) 513i16u out
        at = at + 8

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let mut bytes = new [ubyte](count, \_ -> 0ubyte)
    fill (ref mut bytes)
    bytes.length
",
    ),
    (
        "word in an outer window",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos < data.length do
        if data[pos] == 0ubyte && pos <= data.length - 5 then
            total = total + (Bytes.load_u32_le (pos + 1) data) as i64
            pos = pos + 5
        else
            pos = pos + 1
    total
",
    ),
];

// The same accesses where the window does not cover the word: each keeps its check.
const PR15_ACCESSES_RETAINED: [(&str, &str); 3] = [
    (
        "word past the slack",
        r"export def shape :: ref [ubyte] -> i64
fn shape data =
    let mut pos = 0
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 do
        total = total + (Bytes.load_u64_le (pos + 9) data) as i64
        pos = pos + 1 + ((data[pos] as i64) & 15)
    total
",
    ),
    (
        "word that may be negative",
        r"export def shape :: ref [ubyte] -> i64 -> i64
fn shape data start =
    let mut pos = start
    let mut total = 0
    while pos <= data.length - 8 do
        total = total + (Bytes.load_u64_le pos data) as i64
        pos = pos + 8
    total
",
    ),
    (
        "store after the step",
        r"def fill :: ref mut [ubyte..] -> unit
fn fill out =
    let mut at = 0
    while at >= 0 && at <= out.length - 8 do
        at = at + 4
        Bytes.store_u64_le at 1i64u out

export def shape :: i64 -> i64
fn shape count =
    assert (count >= 0)
    let mut bytes = new [ubyte](count, \_ -> 0ubyte)
    fill (ref mut bytes)
    bytes.length
",
    ),
];

#[test]
fn byte_words_and_vectors_in_slack_windows_emit_no_bounds_guard() {
    let wrappers = [SIMD_WRAPPERS.as_slice(), BYTES_WRAPPERS.as_slice()].concat();
    for (name, source) in PR15_ACCESSES {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, Some(Edition::E2028)).ir;
            assert_eq!(checked_calls(&ir, &wrappers), 0, "{name}\n{ir}");
            assert!(ir.contains(", align 1"), "{name}");
        }
    }
    for (name, source) in PR15_ACCESSES_RETAINED {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, Some(Edition::E2028)).ir;
            assert!(
                checked_calls(&ir, &BYTES_WRAPPERS) > 0,
                "{name} keeps its check"
            );
        }
    }
}

#[test]
fn pr15_proofs_add_no_llvm_facts() {
    // As F12: the removed checks leave no `llvm.assume` or `!range` of their own behind.
    let sources = PR15_PROVEN
        .iter()
        .map(|(name, source)| (*name, format!("{SUM}\n{source}")))
        .chain(
            PR15_ACCESSES
                .iter()
                .map(|(name, source)| (*name, (*source).to_owned())),
        );
    for (name, source) in sources {
        let module = tsuzuri::analyze_with_edition(&source, Edition::E2028).unwrap();
        for flags in [RangeFlags::Off, RangeFlags::Proven] {
            let options = EmitOptions {
                entry: Entry::Library,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: tsuzuri::llvm::Allocator::System,
                f16: tsuzuri::llvm::F16Path::Soft,
            };
            let ir = emit_with_range_flags(&module, options, flags).unwrap();
            assert!(!ir.contains("!range"), "{name} {flags:?}: !range");
            assert_eq!(
                assumes_beyond_lengths(&ir),
                Vec::<String>::new(),
                "{name} {flags:?}"
            );
        }
    }
}

// PR15: a condition that assigns the position after the terms that compare it describes the old
// value, so it opens no window: every access below keeps its check (D12). The four accesses are the
// arms of one `match`, each of which a window of slack 16 would cover.
const ACCESSES: &str = "match kind with
            | 0 -> (data[pos] as i64)
            | 1 -> (Bytes.load_u32_le pos data) as i64
            | 2 -> (ref data[pos ..< pos + 4]).length
            | _ -> { let lanes: i8ux16 = Simd.load data pos; (Simd.to_bitmask (Simd.eq lanes lanes)) as i64 }";

/// The shapes of `if`, `while` and `assert` whose condition moves `pos` by 16, with `pos >= 0` in
/// the condition or with `pos` a counter whose step lies in the window of an enclosing loop.
fn condition_assigns() -> [(&'static str, String); 6] {
    [
        (
            "if with pos >= 0",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64 -> i64
fn shape data start kind =
    let mut pos = start
    if pos >= 0 && pos <= data.length - 16 && {{ pos = pos + 16; true }} then
        {ACCESSES}
    else
        -1
"
            ),
        ),
        (
            "if of a counter",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64
fn shape data kind =
    let mut pos = 0
    let mut total = 0
    while pos <= data.length - 16 do
        if pos <= data.length - 16 && {{ pos = pos + 16; true }} then
            total = total + {ACCESSES}
    total
"
            ),
        ),
        (
            "while with pos >= 0",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64 -> i64
fn shape data start kind =
    let mut pos = start
    let mut total = 0
    while pos >= 0 && pos <= data.length - 16 && {{ pos = pos + 16; true }} do
        total = total + {ACCESSES}
    total
"
            ),
        ),
        (
            "while of a counter",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64
fn shape data kind =
    let mut pos = 0
    let mut total = 0
    while pos <= data.length - 16 && {{ pos = pos + 16; true }} do
        total = total + {ACCESSES}
    total
"
            ),
        ),
        (
            "assert with pos >= 0",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64 -> i64
fn shape data start kind =
    let mut pos = start
    assert (pos >= 0 && pos <= data.length - 16 && {{ pos = pos + 16; true }})
    {ACCESSES}
"
            ),
        ),
        (
            "assert of a counter",
            format!(
                "export def shape :: ref [ubyte] -> i64 -> i64
fn shape data kind =
    let mut pos = 0
    let mut total = 0
    while pos <= data.length - 16 do
        assert (pos <= data.length - 16 && {{ pos = pos + 16; true }})
        total = total + {ACCESSES}
    total
"
            ),
        ),
    ]
}

/// The programs of the review that read past the end before D12: a far jump, a lexer step, and a
/// counter stepped inside the condition of an `if`.
const CONDITION_ASSIGNS_PROGRAMS: [(&str, &str, &str); 3] = [
    (
        "jump",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    let mut pos = start
    if pos >= 0 && pos <= data.length - 1 && { pos = pos + 100000000; true } then data[pos] else -1
",
        "data[pos]",
    ),
    (
        "lexer",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start =
    let mut pos = start
    if pos >= 0 && pos <= data.length - 2 && (if data[pos] == 0 then { pos = pos + 1; true } else false) then data[pos + 1] else -1
",
        "data[pos + 1]",
    ),
    (
        "counter",
        r"export def shape :: ref [i64] -> i64
fn shape xs =
    let mut i = 0
    let mut total = 0
    while i < xs.length do
        if i < xs.length && { i = i + 1; true } then total = total + xs[i] else ()
    total
",
        "xs[i]",
    ),
];

#[test]
fn a_condition_that_assigns_the_position_keeps_every_check() {
    for (name, source) in condition_assigns() {
        let sites = sites_in(&source, TrapKind::BoundsCheck, Some(Edition::E2028));
        for read in ["data[pos]", "(ref data[pos ..< pos + 4])"] {
            assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
        }
        for wasm in [false, true] {
            let ir = emitted(&source, wasm, Some(Edition::E2028)).ir;
            assert!(checked_calls(&ir, &BYTES_WRAPPERS) > 0, "{name}: Bytes");
            assert!(
                checked_calls(&ir, &["$builtin.Simd.load"]) > 0,
                "{name}: Simd.load"
            );
        }
    }
    for (name, source, read) in CONDITION_ASSIGNS_PROGRAMS {
        let sites = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }
}

#[test]
fn assignments_inside_an_operand_do_not_prove_earlier_reads() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "index_band",
            r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }]
",
            "values[x &&& { x = 0; -1 }]",
        ),
        (
            "index_shift",
            r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut x = start
    values[x >>> { x = 0; 0 }]
",
            "values[x >>> { x = 0; 0 }]",
        ),
        (
            "index_div",
            r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut x = start
    values[x / { x = 0; 1 }]
",
            "values[x / { x = 0; 1 }]",
        ),
        (
            "let_guard",
            r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut x = start
    let j = x &&& { x = 0; -1 }
    values[j]
",
            "values[j]",
        ),
        (
            "assigned_state",
            r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut y = start
    let mut m = 0
    m = y &&& { y = 0; -1 }
    values[m]
",
            "values[m]",
        ),
        (
            "condition_bound",
            r"export def shape :: i64 -> i64 -> i64
fn shape start limit =
    let values = [10, 20, 30]
    let mut m = start
    let mut y = limit
    if m >= 0 && m < (y >>> { y = 0; 0 }) then values[m] else -1
",
            "values[m]",
        ),
        (
            "nested_condition",
            r"export def shape :: i64 -> i64 -> i64
fn shape start limit =
    let values = [10, 20, 30]
    let mut m = start
    let mut y = limit
    if m >= 0 then (if m < (y >>> { y = 0; 0 }) then values[m] else -1) else -1
",
            "values[m]",
        ),
        (
            "range_finish",
            r"export def shape :: i64 -> i64
fn shape limit =
    let values = [10, 20, 30]
    let mut y = limit
    let mut total = 0
    for i in 0 ..< (y >>> { y = 0; 0 }) do
        total = total + values[i]
    total
",
            "values[i]",
        ),
        (
            "range_start",
            r"export def shape :: i64 -> i64
fn shape first =
    let values = [10, 20, 30]
    let mut x = first
    let mut total = 0
    for i in x ..< ({ x = 0; 3 }) do
        total = total + values[i]
    total
",
            "values[i]",
        ),
        (
            "vec_at",
            r"export def shape :: i64 -> i64
fn shape start =
    let v = Vec.of_array [10, 20, 30]
    let mut x = start
    deref (Vec.at (x &&& { x = 0; -1 }) (ref v))
",
            "(Vec.at (x &&& { x = 0; -1 }) (ref v))",
        ),
        (
            "self_tail",
            r"@inline(never)
def opaque :: i64 -> i64
fn opaque x = x
def rec walk :: i64 -> i64 -> ref [i64] -> i64
fn rec walk p acc xs =
    if acc > 3 then (if p < xs.length then xs[p] else -1)
    else
        let mut x = opaque (-5)
        walk x ({ x = 0; acc + 10 }) xs
export def shape :: i64 -> i64
fn shape seed =
    let values = [10, 20, 30]
    walk 0 seed (ref values)
",
            "xs[p]",
        ),
        (
            "write_band",
            r"export def shape :: i64 -> i64
fn shape start =
    let mut values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }] = 99
    values[0] + values[1] + values[2]
",
            "values[x &&& { x = 0; -1 }]",
        ),
        (
            "branch",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = 1
    xs[if i >= 0 && i < xs.length then (({ i = n; -1 }) & i) else 0]
",
            "xs[if i >= 0 && i < xs.length then (({ i = n; -1 }) & i) else 0]",
        ),
        (
            "other_branch",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = 1
    xs[if i < 0 || i >= xs.length then 0 else (({ i = n; -1 }) & i)]
",
            "xs[if i < 0 || i >= xs.length then 0 else (({ i = n; -1 }) & i)]",
        ),
        (
            "condition",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut cap = 1000000
    if i >= 0 && i < cap && { cap = xs.length; true } then xs[i] else 7
",
            "xs[i]",
        ),
        (
            "down",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut total = 0
    for k in i .. -1 ..= { i = 0; 0 } do total = total + xs[k]
    total
",
            "xs[k]",
        ),
        (
            "assert_cond",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut cap = 1000000
    assert (i >= 0 && i < cap && { cap = xs.length; true })
    xs[i]
",
            "xs[i]",
        ),
        (
            "guard_cond",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut cap = 1000000
    match n with
    | _ when i >= 0 && i < cap && { cap = xs.length; true } -> xs[i]
    | _ -> 7
",
            "xs[i]",
        ),
        (
            "or_else_cond",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut cap = 1000000
    if i < 0 || i >= cap || { cap = xs.length; false } then 7 else xs[i]
",
            "xs[i]",
        ),
        (
            "text_band",
            r#"export def shape :: i64 -> i64
fn shape n =
    let text = "abc"
    let mut i = n
    text[i & { i = 0; -1 }] as i64
"#,
            "text[i & { i = 0; -1 }]",
        ),
        (
            "entry_band",
            r"def inner :: ref [i64] -> i64 -> i64
fn inner xs j = xs[j]
export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let k = i & { i = 0; -1 }
    inner (ref xs) k
",
            "xs[j]",
        ),
        (
            "first",
            r"export def shape :: i64 -> i64
fn shape n =
    let xs = [10, 20, 30]
    let mut i = n
    let mut cap = 1000000
    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0
",
            "xs[i]",
        ),
    ];
    for &(name, source, read) in cases {
        let sites = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }

    let band_ir = emitted(cases[0].1, false, Some(Edition::E2028)).ir;
    assert!(band_ir.contains("icmp ult"), "{band_ir}");
    assert!(band_ir.contains("call void @llvm.trap()"), "{band_ir}");

    let after_stmt = r"export def shape :: i64 -> i64
fn shape start =
    let values = [10, 20, 30]
    let mut x = start
    x = 0
    values[x &&& -1]
";
    let after_ir = emitted(after_stmt, false, Some(Edition::E2028)).ir;
    assert!(!after_ir.contains("icmp ult"), "{after_ir}");

    let rejected: &[(&str, &str)] = &[
        (
            "index_band",
            r"@no_trap
export def index_band :: i64 -> i64 = \start ->
    let values = [10i64, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }]
",
        ),
        (
            "branch",
            r"@no_trap
export def branch :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    xs[if i >= 0 && i < xs.length then (({ i = n; -1 }) & i) else 0]
",
        ),
    ];
    for &(name, source) in rejected {
        let error = tsuzuri::analyze_with_edition(source, Edition::E2028)
            .expect_err(&format!("{name} must be rejected under @no_trap"));
        assert_eq!(error.code, "E1031", "{name}: {}", error.message);
    }

    let accepted = r"@no_trap
export def reads_after :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[({ i = 0; -1 }) & i]

@no_trap
export def reads_new :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[if i >= 0 && i < xs.length then (({ i = 2; -1 }) & i) else 0]

@no_trap
export def reads_old :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[if i >= 0 && i < xs.length then (i & { i = 9; -1 }) else 0]

@no_trap
export def counted :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut count = 0i64
    xs[if k >= 0 && k < xs.length then (k & { count = count + 1; -1 }) else 0] + count

@no_trap
export def chosen :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    if n > 5 then i = 0 else i = 2
    xs[i]
";
    tsuzuri::analyze_with_edition(accepted, Edition::E2028)
        .unwrap_or_else(|error| panic!("@no_trap failed: {}: {}", error.code, error.message));
}

// PR33: indirect `for idx in beg ..< fin` (CSR traversal, `min` clamp) and monotone shrinking /
// inductively bounded mutable indices (`sift_up`, `sift_down`, shift/division shrinking).
const PR33_PROVEN: [(&str, &str); 7] = [
    (
        "csr indirect half-open",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape edges beg fin =
    assert (beg >= 0 && fin <= edges.length)
    let mut total = 0
    for idx in beg ..< fin do
        total = total + edges[idx]
    total
",
    ),
    (
        "min clamped child range",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape data c0 n =
    assert (n >= 0 && n <= data.length && c0 >= 0 && c0 < n)
    let c_end = if c0 + 4 < n then c0 + 4 else n
    let mut total = 0
    for c in c0 + 1 ..< c_end do
        total = total + data[c]
    total
",
    ),
    (
        "4-ary heap sift_up",
        r"def sift_up :: ref mut [i64u..] -> own i64 -> own i64u -> unit
fn sift_up data start_i v =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    while i > 0 do
        let p = (i - 1) >>> 2
        let pv = data[p]
        if pv <= v then break
        data[i] = pv
        i = p
    data[i] = v

export def shape :: i64 -> i64
fn shape count =
    assert (count > 0)
    let mut heap = new [i64u](count, \k -> ((count - k) * 10) as i64u)
    sift_up (ref mut heap) (count - 1) 1i64u
    heap.length
",
    ),
    (
        "4-ary heap sift_down",
        r"def sift_down :: ref mut [i64..] -> own i64 -> own i64 -> unit
fn sift_down data n start_i =
    assert (n >= 0 && n <= data.length)
    assert (start_i >= 0 && start_i < n)
    let mut i = start_i
    let mut going = true
    while going do
        let c0 = (i <<< 2) + 1
        if c0 >= 0 && c0 < n then
            let c_end = if c0 + 4 < n then c0 + 4 else n
            let mut best = c0
            for c in c0 + 1 ..< c_end do
                if data[c] < data[best] then best = c
            if data[best] < data[i] then
                let tmp = data[i]
                data[i] = data[best]
                data[best] = tmp
                i = best
            else
                going = false
        else
            going = false

export def shape :: i64 -> i64
fn shape count =
    assert (count > 0)
    let mut heap = new [i64](count, \k -> count - k)
    sift_down (ref mut heap) count 0
    heap.length
",
    ),
    (
        "4-ary heap 2-stage tournament sift_down",
        r"def sift_down_hole :: ref mut [i64..] -> own i64 -> own i64 -> own i64 -> unit
fn sift_down_hole view start count moved =
    if count > 0 && count <= view.length && start >= 0 && start < count then
        let mut hole = start
        let mut going = true
        while going do
            let first = (hole <<< 2) + 1
            if first >= 0 && first < count then
                let mut best = first
                let c3 = first + 3
                if c3 >= 3 && c3 < count then
                    let c1 = c3 - 2
                    let c2 = c3 - 1
                    let best01 = if view[c1] < view[first] then c1 else first
                    let best23 = if view[c3] < view[c2] then c3 else c2
                    best = if view[best23] < view[best01] then best23 else best01
                else
                    for child in first + 1 ..< count do
                        if view[child] < view[best] then best = child
                if view[best] < moved then
                    view[hole] = view[best]
                    hole = best
                else
                    going = false
            else
                going = false
        view[hole] = moved

export def shape :: i64 -> i64
fn shape count =
    assert (count > 0)
    let mut heap = new [i64](count, \k -> count - k)
    sift_down_hole (ref mut heap) 0 count 999
    heap.length
",
    ),
    (
        "division shrinking",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        let p = (i - 1) / 4
        total = total + data[p] + data[i]
        i = p
    total + data[i]
",
    ),
    (
        "shift shrinking",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        total = total + data[i]
        i = i >>> 1
    total + data[i]
",
    ),
];

const PR33_RETAINED: [(&str, &str, &str); 9] = [
    (
        "negative start unguarded",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape edges beg fin =
    assert (fin <= edges.length)
    let mut total = 0
    for idx in beg ..< fin do
        total = total + edges[idx]
    total
",
        "edges[idx]",
    ),
    (
        "closed range off by one",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape edges beg fin =
    assert (beg >= 0 && fin <= edges.length)
    let mut total = 0
    for idx in beg ..= fin do
        total = total + edges[idx]
    total
",
        "edges[idx]",
    ),
    (
        "c0 plus 1 may wrap without c0 < n",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape data c0 n =
    assert (c0 >= 0 && n <= data.length)
    let c_end = if c0 + 4 < n then c0 + 4 else n
    let mut total = 0
    for c in c0 + 1 ..< c_end do
        total = total + data[c]
    total
",
        "data[c]",
    ),
    (
        "while i >= 0 yields -1 on shift",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i >= 0 do
        let p = (i - 1) >>> 2
        total = total + data[p]
        i = p
    total
",
        "data[p]",
    ),
    (
        "upward mutation breaks induction",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        let p = (i - 1) >>> 2
        total = total + data[p] + data[i]
        if data[p] == 0 then i = i + 1 else i = p
    total + data[i]
",
        "data[i]",
    ),
    (
        "refutation chain propagates",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut a = start_i
    let mut b = a
    let mut total = 0
    while a > 0 do
        a = b
        b = b + 1
        total = total + data[a]
    total
",
        "data[a]",
    ),
    (
        "stale floor after reassignment",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        i = (i - 1) >>> 2
        let q = (i - 1) >>> 2
        total = total + data[q]
    total
",
        "data[q]",
    ),
    (
        "temporal def alias across mutation",
        r"export def shape :: ref [i64] -> i64 -> i64 -> i64
fn shape data start_i other =
    assert (start_i >= 0 && start_i < data.length && other >= 0 && other < data.length)
    let mut i = start_i
    let q = (i - 1) >>> 2
    i = other
    if i > 0 then data[q] else 0
",
        "data[q]",
    ),
    (
        "division by negative divisor",
        r"export def shape :: ref [i64] -> i64 -> i64
fn shape data start_i =
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        total = total + data[i]
        i = i / (-2)
    total
",
        "data[i]",
    ),
];

#[test]
fn indirect_for_range_and_shrinking_loops_emit_no_bounds_guard() {
    for (name, source) in PR33_PROVEN {
        let sites: Vec<String> = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028))
            .into_iter()
            .filter(|site| site != "shape" && site != "(ref mut heap)")
            .collect();
        assert_eq!(sites, Vec::<String>::new(), "{name}");
        // PR33 adds no `llvm.assume` or `!range` beyond PR09's length facts, in any flag mode.
        let module = tsuzuri::analyze_with_edition(source, Edition::E2028).unwrap();
        for flags in [RangeFlags::Off, RangeFlags::Proven] {
            let options = EmitOptions {
                entry: Entry::Library,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: tsuzuri::llvm::Allocator::System,
                f16: tsuzuri::llvm::F16Path::Soft,
            };
            let ir = emit_with_range_flags(&module, options, flags).unwrap();
            assert!(!ir.contains("!range"), "{name} {flags:?}: !range");
            assert_eq!(
                assumes_beyond_lengths(&ir),
                Vec::<String>::new(),
                "{name} {flags:?}"
            );
        }
    }
    // `@no_trap` reads the same `RangeFacts::proven` verdicts.
    const NO_TRAP: &str = r"@no_trap
def csr_sum :: ref [i64] -> i64 -> i64 -> i64
fn csr_sum edges beg fin =
    let mut total = 0
    if beg >= 0 && fin <= edges.length then
        for idx in beg ..< fin do
            total = total + edges[idx]
    total

@no_trap
def heap_up :: ref mut [i64..] -> own i64 -> own i64 -> unit
fn heap_up data start_i v =
    if start_i >= 0 && start_i < data.length then
        let mut i = start_i
        while i > 0 do
            let p = (i - 1) >>> 2
            let pv = data[p]
            if pv <= v then break
            data[i] = pv
            i = p
        data[i] = v

0
";
    tsuzuri::analyze_with_edition(NO_TRAP, Edition::E2028)
        .unwrap_or_else(|error| panic!("@no_trap failed: {}: {}", error.code, error.message));
}

#[test]
fn unsound_indirect_ranges_and_shrinking_loops_keep_bounds_guards() {
    for (name, source, read) in PR33_RETAINED {
        let sites = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }
}

#[test]
fn pr33_runtime_values_and_traps_agree_on_native_and_wasm_at_o0_and_o3() {
    use std::process::Command;

    const PROG: &str = r"export def csr_ok :: own i64 -> own i64 -> i64
fn csr_ok beg fin =
    let edges = [10, 20, 30, 40, 50]
    assert (beg >= 0 && fin <= edges.length)
    let mut total = 0
    for idx in beg ..< fin do
        total = total + edges[idx]
    total

export def sift_ok :: own i64 -> own i64 -> i64
fn sift_ok count val =
    assert (count > 0)
    let mut heap = new [i64](count, \k -> (k + 1) * 10)
    let mut i = count - 1
    while i > 0 do
        let p = (i - 1) >>> 2
        let pv = heap[p]
        if pv <= val then break
        heap[i] = pv
        i = p
    heap[i] = val
    heap[0] * 1000 + heap[count - 1]

export def neg_start_trap :: own i64 -> own i64 -> i64
fn neg_start_trap beg fin =
    let edges = [10, 20, 30]
    assert (fin <= edges.length)
    let mut total = 0
    for idx in beg ..< fin do
        total = total + edges[idx]
    total

export def closed_oob_trap :: own i64 -> own i64 -> i64
fn closed_oob_trap beg fin =
    let edges = [10, 20, 30]
    assert (beg >= 0 && fin <= edges.length)
    let mut total = 0
    for idx in beg ..= fin do
        total = total + edges[idx]
    total

export def ge_zero_trap :: own i64 -> i64
fn ge_zero_trap start_i =
    let data = [10, 20, 30]
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i >= 0 do
        let p = (i - 1) >>> 2
        total = total + data[p]
        i = p
    total

export def wrap_c0_trap :: own i64 -> own i64 -> i64
fn wrap_c0_trap c0 n =
    let data = [10, 20, 30]
    assert (c0 >= 0 && n <= data.length)
    let c_end = if c0 + 4 < n then c0 + 4 else n
    let mut total = 0
    for c in c0 + 1 ..< c_end do
        total = total + data[c]
    total

export def upward_trap :: own i64 -> i64
fn upward_trap start_i =
    let data = [0, 0, 0]
    assert (start_i >= 0 && start_i < data.length)
    let mut i = start_i
    let mut total = 0
    while i > 0 do
        let p = (i - 1) >>> 2
        total = total + data[p] + data[i]
        if data[p] == 0 then i = i + 1 else i = p
    total + data[i]
";

    let root = std::env::temp_dir().join(format!("tsuzuri-pr33-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let wasm_dir = root.join("wasm");
    let native_dir = root.join("native");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::create_dir_all(&native_dir).unwrap();
    let cache = root.join("cache");
    let lib_src = wasm_dir.join("Main.tz");
    std::fs::write(&lib_src, PROG).unwrap();

    // 1. WebAssembly execution at -O0 and -O3 via Node.js.
    let wasm_runner = r#"
const fs = require("node:fs");
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const exp = new WebAssembly.Instance(mod).exports;
assert.equal(exp.tz_csr_ok(1n, 4n), 90n);
assert.equal(exp.tz_csr_ok(3n, 3n), 0n);
assert.equal(exp.tz_sift_ok(6n, 5n), 5020n);
assert.throws(() => exp.tz_neg_start_trap(-1n, 1n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_closed_oob_trap(0n, 3n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_ge_zero_trap(0n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_wrap_c0_trap(9223372036854775807n, 1n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_upward_trap(1n), WebAssembly.RuntimeError);
"#;
    let runner_path = root.join("run_wasm.cjs");
    std::fs::write(&runner_path, wasm_runner).unwrap();
    for opt in ["-O0", "-O3"] {
        let wasm_out = root.join(format!("pr33{opt}.wasm"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&lib_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .arg(&runner_path)
            .arg(&wasm_out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }

    // 2. Native executables at -O0 and -O3: verify values and retained bounds traps.
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let native_prog = format!(
        "{}\ndef main :: own [string] -> i32\nfn main args =\n    let k = args.length - 1\n    let out =\n        if args[k] == \"ok\" then csr_ok 1 4 + sift_ok 6 5\n        elif args[k] == \"neg_start\" then neg_start_trap (-1) 1\n        elif args[k] == \"closed_oob\" then closed_oob_trap 0 3\n        elif args[k] == \"ge_zero\" then ge_zero_trap 0\n        elif args[k] == \"wrap_c0\" then wrap_c0_trap 9223372036854775807 1\n        else upward_trap 1\n    if out == 5110 then 0i32 else 2i32\n",
        PROG.replace("export def ", "def ")
    );
    let native_src = native_dir.join("Main.tz");
    std::fs::write(&native_src, native_prog).unwrap();
    for opt in ["-O0", "-O3"] {
        let bin = root.join(format!("pr33{opt}{exe_suffix}"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "-o"])
            .arg(&bin)
            .arg(&native_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&bin).arg("ok").output().unwrap();
        assert_eq!(run.status.code(), Some(0), "native ok {opt} failed");
        for mode in ["neg_start", "closed_oob", "ge_zero", "wrap_c0", "upward"] {
            let run = Command::new(&bin).arg(mode).output().unwrap();
            assert!(
                !run.status.success() && run.status.code() != Some(2),
                "native trap {mode} {opt} did NOT trap (status={:?})",
                run.status
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

// PR24: dynamic bitmasks + scaled shift/or DFA transitions, `else`-branch negated guards, and
// `string` / `utf8string` / length-stable `Vec` indexing.
const PR24_PROVEN: [(&str, &str); 6] = [
    (
        "dynamic bitmask probe",
        r"def probe :: ref [i64] -> i64 -> i64 -> i64
fn probe tab mask hash =
    assert (mask >= 0 && mask < tab.length)
    tab[hash &&& mask]

export def shape :: i64 -> i64
fn shape hash =
    let tab = [10, 20, 30, 40]
    probe (ref tab) 3 hash
",
    ),
    (
        "dynamic dfa shift or transition",
        r"def dfa_step :: ref [i16u] -> i64 -> ref [ubyte] -> i64
fn dfa_step tab state_mask input =
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128)
    let mut s = 0
    for i in 0 ..< input.length do
        let b = input[i]
        s = tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64
    s

export def shape :: i64 -> i64
fn shape n =
    assert (n >= 128)
    let tab = new [i16u](n, \k -> (k &&& 15) as i16u)
    let input = [65ubyte, 66ubyte, 67ubyte]
    dfa_step (ref tab) 0 (ref input)
",
    ),
    (
        "else branch guards on array string utf8string and vec",
        r#"def at_arr :: ref [i64] -> i64 -> i64
fn at_arr xs i = if i < 0 || i >= xs.length then -1 else xs[i]

def at_str :: ref string -> i64 -> i64
fn at_str s i = if i < 0 || i >= String.len s then -1 else s[i] as i64

def at_u8 :: ref utf8string -> i64 -> i64
fn at_u8 s i = if i < 0 || i >= Utf8String.len s then -1 else s[i] as i64

def at_vec :: ref Vec<i64> -> i64 -> i64
fn at_vec v i = if i < 0 || i >= Vec.len v then -1 else v[i] + deref (Vec.at i v)

export def shape :: i64 -> i64
fn shape i =
    let xs = [10, 20, 30]
    let v = Vec.of_array [40, 50, 60]
    let s = "abc"
    let u = u8"xyz"
    at_arr (ref xs) i + at_str (ref s) i + at_u8 (ref u) i + at_vec (ref v) i
"#,
    ),
    (
        "string and utf8string scan loops",
        r#"def sum_units :: ref string -> ref utf8string -> i64
fn sum_units text raw =
    let mut total = 0
    for i in 0 ..< text.length do
        total = total + (text[i] as i64)
    for j in 0 ..< raw.length do
        total = total + (raw[j] as i64)
    total

export def shape :: i64 -> i64
fn shape seed =
    let s = "Tsuzuri"
    let u = u8"Tsuzuri"
    seed + sum_units (ref s) (ref u)
"#,
    ),
    (
        "vec for loop and literal length",
        r"def sum_vec :: ref Vec<i64> -> i64
fn sum_vec values =
    let mut total = 0
    for i in 0 ..< Vec.len values do
        total = total + values[i] + deref (Vec.at i values)
    total

export def shape :: i64 -> i64
fn shape seed =
    let v = Vec.of_array [1, 2, 3, 4]
    seed + v[0] + v[3] + sum_vec (ref v)
",
    ),
    (
        "else branch negated conjunction",
        r"def read_unless_invalid :: ref [i64] -> i64 -> i64
fn read_unless_invalid xs i =
    if !(i >= 0 && i < xs.length) then 0 else xs[i]

export def shape :: i64 -> i64
fn shape i =
    let xs = [7, 8, 9]
    read_unless_invalid (ref xs) i
",
    ),
];

const PR24_RETAINED: [(&str, &str, &str); 6] = [
    (
        "dynamic mask without non-negative proof",
        r"export def shape :: i64 -> i64 -> i64
fn shape mask hash =
    let tab = [10, 20, 30, 40]
    assert (mask < tab.length)
    tab[hash &&& mask]
",
        "tab[hash &&& mask]",
    ),
    (
        "dfa table one element too short",
        r"export def shape :: i64 -> i64 -> ubyte -> i64
fn shape state_mask s b =
    let tab = new [i16u](127, \_ -> 0i16u)
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128 - 1)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64
",
        "tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)]",
    ),
    (
        "dfa table without overflow cap on state_mask",
        r"export def shape :: i64 -> i64 -> ubyte -> i64
fn shape state_mask s b =
    let tab = [0i16u]
    assert (state_mask >= 0 && tab.length >= (state_mask + 1) * 128)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64
",
        "tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)]",
    ),
    (
        "else branch with wrong && operator",
        r#"export def shape :: i64 -> i64
fn shape i =
    let s = "abc"
    if i < 0 && i >= s.length then 0 else s[i] as i64
"#,
        "s[i]",
    ),
    (
        "mutated vec via truncate",
        r"export def shape :: i64 -> i64
fn shape n =
    let mut v = Vec.of_array [10, 20, 30]
    let mut total = 0
    for i in 0 ..< Vec.len (ref v) do
        v = Vec.truncate n v
        total = total + v[i]
    total
",
        "v[i]",
    ),
    (
        "condition mutates index in ||",
        r#"export def shape :: i64 -> i64
fn shape start =
    let s = "abc"
    let mut pos = start
    if pos < 0 || pos >= s.length || { pos = pos + 100; false } then 0 else s[pos] as i64
"#,
        "s[pos]",
    ),
];

#[test]
fn pr24_dynamic_masks_else_branches_and_string_vec_emit_no_bounds_guard() {
    for (name, source) in PR24_PROVEN {
        let sites: Vec<String> = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028))
            .into_iter()
            .filter(|site| site != "shape")
            .collect();
        assert_eq!(sites, Vec::<String>::new(), "{name}");
        for wasm in [false, true] {
            let ir = emitted(source, wasm, Some(Edition::E2028)).ir;
            assert_eq!(
                checked_calls(&ir, &["$builtin.Vec.at"]),
                0,
                "{name} wasm={wasm}: Vec.at inlined without check"
            );
        }
        let module = tsuzuri::analyze_with_edition(source, Edition::E2028).unwrap();
        for flags in [RangeFlags::Off, RangeFlags::Proven] {
            let options = EmitOptions {
                entry: Entry::Library,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: tsuzuri::llvm::Allocator::System,
                f16: tsuzuri::llvm::F16Path::Soft,
            };
            let ir = emit_with_range_flags(&module, options, flags).unwrap();
            assert!(!ir.contains("!range"), "{name} {flags:?}: !range");
            assert_eq!(
                assumes_beyond_lengths(&ir),
                Vec::<String>::new(),
                "{name} {flags:?}"
            );
        }
    }

    for (name, source, read) in PR24_RETAINED {
        let sites = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(sites.iter().any(|site| site == read), "{name}: {sites:?}");
    }

    // `@no_trap` agrees with `RangeFacts` on all three PR24 extensions.
    const NO_TRAP: &str = r#"@no_trap
def dfa_lookup :: ref [i16u] -> i64 -> i64 -> ubyte -> i16u
fn dfa_lookup tab state_mask s b =
    if state_mask < 0 || state_mask > 4095 || tab.length < (state_mask + 1) * 128 then 0i16u
    else tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)]

@no_trap
def else_str_u8_vec :: ref string -> ref utf8string -> ref Vec<i64> -> i64 -> i64
fn else_str_u8_vec s u v i =
    let a = if i < 0 || i >= String.len s then 0 else s[i] as i64
    let b = if i < 0 || i >= Utf8String.len u then 0 else u[i] as i64
    let c = if i < 0 || i >= Vec.len v then 0 else v[i]
    a + b + c

0
"#;
    tsuzuri::analyze_with_edition(NO_TRAP, Edition::E2028)
        .unwrap_or_else(|error| panic!("@no_trap failed: {}: {}", error.code, error.message));
}

#[test]
fn pr24_runtime_values_and_traps_agree_on_native_and_wasm_at_o0_and_o3() {
    use std::path::PathBuf;
    use std::process::Command;

    const PROG: &str = r#"export def ok_all :: own i64 -> i64
fn ok_all idx =
    let tab = new [i16u](256, \k -> (k + 1) as i16u)
    let state_mask = 1
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128)
    let dfa = tab[((idx &&& state_mask) <<< 7) ||| ((65ubyte as i64) &&& 127)] as i64
    let s_latin = "Abc"
    let s_utf16 = "Abc😀"
    let u = u8"XYZ"
    let v = Vec.of_array [100, 200, 300]
    let cs1 = if idx < 0 || idx >= s_latin.length then 3 else s_latin[idx] as i64
    let cs2 = if idx < 0 || idx >= s_utf16.length then 4 else s_utf16[idx] as i64
    let cu = if idx < 0 || idx >= u.length then 9 else u[idx] as i64
    let cv = if idx < 0 || idx >= Vec.len (ref v) then 11 else v[idx] + deref (Vec.at idx (ref v))
    dfa + cs1 + cs2 + cu + cv

export def neg_mask_trap :: own i64 -> i64
fn neg_mask_trap mask =
    let tab = [10, 20, 30, 40]
    assert (mask < tab.length)
    tab[(-1) &&& mask]

export def dfa_short_trap :: own i64 -> i64
fn dfa_short_trap b =
    let tab = new [i16u](127, \_ -> 1i16u)
    let state_mask = 0
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128 - 1)
    tab[((0 &&& state_mask) <<< 7) ||| (b &&& 127)] as i64

export def bad_and_trap :: own i64 -> i64
fn bad_and_trap i =
    let s = "abc"
    if i < 0 && i >= s.length then 0 else s[i] as i64

export def vec_trunc_trap :: own i64 -> i64
fn vec_trunc_trap n =
    let mut v = Vec.of_array [10, 20, 30]
    let mut total = 0
    for i in 0 ..< Vec.len (ref v) do
        v = Vec.truncate n v
        total = total + v[i]
    total
"#;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("pr24-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let wasm_dir = root.join("wasm");
    let native_dir = root.join("native");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::create_dir_all(&native_dir).unwrap();
    let cache = root.join("cache");
    let lib_src = wasm_dir.join("Main.tz");
    std::fs::write(&lib_src, PROG).unwrap();

    // 1. WebAssembly execution at -O0 and -O3 (both utf16 and compact strings) via Node.js.
    let wasm_runner = r#"
const fs = require("node:fs");
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const exp = new WebAssembly.Instance(mod).exports;
// idx = 1: dfa = 194, cs1 = 98, cs2 = 98, cu = 89, cv = 400 => 879
assert.equal(exp.tz_ok_all(1n), 879n);
// idx = -5: dfa = 194, cs1 = 3, cs2 = 4, cu = 9, cv = 11 => 221
assert.equal(exp.tz_ok_all(-5n), 221n);
assert.throws(() => exp.tz_neg_mask_trap(-1n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_dfa_short_trap(127n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_bad_and_trap(-1n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_bad_and_trap(3n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_vec_trunc_trap(1n), WebAssembly.RuntimeError);
"#;
    let runner_path = root.join("run_wasm.cjs");
    std::fs::write(&runner_path, wasm_runner).unwrap();
    for opt in ["-O0", "-O3"] {
        let wasm_out = root.join(format!("pr24{opt}.wasm"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&lib_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .arg(&runner_path)
            .arg(&wasm_out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }

    // 2. Native executables at -O0 and -O3.
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let native_prog = format!(
        "{}\ndef main :: own [string] -> i32\nfn main args =\n    let k = args.length - 1\n    let out =\n        if args[k] == \"ok\" then ok_all 1 + ok_all (-5)\n        elif args[k] == \"neg_mask\" then neg_mask_trap (-1)\n        elif args[k] == \"dfa_short\" then dfa_short_trap 127\n        elif args[k] == \"bad_and\" then bad_and_trap (-1)\n        else vec_trunc_trap 1\n    if out == 1100 then 0i32 else 2i32\n",
        PROG.replace("export def ", "def ")
    );
    let native_src = native_dir.join("Main.tz");
    std::fs::write(&native_src, native_prog).unwrap();
    for opt in ["-O0", "-O3"] {
        let bin = root.join(format!("pr24{opt}{exe_suffix}"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "-o"])
            .arg(&bin)
            .arg(&native_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&bin).arg("ok").output().unwrap();
        assert_eq!(run.status.code(), Some(0), "native ok {opt} failed");
        for mode in ["neg_mask", "dfa_short", "bad_and", "vec_trunc"] {
            let run = Command::new(&bin).arg(mode).output().unwrap();
            assert!(
                !run.status.success() && run.status.code() != Some(2),
                "native trap {mode} {opt} did NOT trap (status={:?})",
                run.status
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pr14_const_array_bounds_traps_and_pb07_incremental_cache_stay_sound() {
    use std::path::PathBuf;
    use std::process::Command;

    // 1. Retained negative cases on a 256-element `const` table (`Table[256]`, `Table[x &&& 511]`)
    // keep `TrapKind::BoundsCheck` sites and emit direct `icmp ult i64 %idx, 256` without
    // `%tz.array` `extractvalue`.
    const OOB_CONST: &str = r"const def make256 :: [ubyte]
fn make256 = new [ubyte](256, \i -> (i &&& 255) as ubyte)

const Table: [ubyte] = make256()

export def at_256 :: own i64 -> i64
fn at_256 seed = seed + (Table[256] as i64)

export def mask_511 :: own i64 -> i64
fn mask_511 x = Table[x &&& 511] as i64

export def mask_255 :: own i64 -> i64
fn mask_255 x = Table[x &&& 255] as i64
";

    let sites = sites_in(OOB_CONST, TrapKind::BoundsCheck, Some(Edition::E2028));
    assert!(sites.iter().any(|s| s == "Table[256]"), "{sites:?}");
    assert!(sites.iter().any(|s| s == "Table[x &&& 511]"), "{sites:?}");
    assert!(!sites.iter().any(|s| s == "Table[x &&& 255]"), "{sites:?}");

    for wasm in [false, true] {
        let ir = emitted(OOB_CONST, wasm, Some(Edition::E2028)).ir;
        let f_ok = function(&ir, "@tz.fn.Main.mask_255(");
        assert!(!f_ok.contains("extractvalue %tz.array"), "{f_ok}");
        assert!(!f_ok.contains("icmp ult i64"), "{f_ok}");
        let f_bad = function(&ir, "@tz.fn.Main.mask_511(");
        assert!(!f_bad.contains("extractvalue %tz.array"), "{f_bad}");
        assert!(f_bad.contains("icmp ult i64 "), "{f_bad}");
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("pr14-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let wasm_dir = root.join("wasm");
    let pb07_dir = root.join("pb07");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::create_dir_all(&pb07_dir).unwrap();
    let cache = root.join("cache");

    // 2. WASM -O0 / -O3 execution & trap verification.
    let wasm_src = wasm_dir.join("Main.tz");
    std::fs::write(&wasm_src, OOB_CONST).unwrap();
    let wasm_runner = r#"
const fs = require("node:fs");
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const exp = new WebAssembly.Instance(mod).exports;
assert.equal(exp.tz_mask_255(300n), 44n);
assert.equal(exp.tz_mask_511(200n), 200n);
assert.throws(() => exp.tz_at_256(0n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_mask_511(256n), WebAssembly.RuntimeError);
assert.throws(() => exp.tz_mask_511(511n), WebAssembly.RuntimeError);
"#;
    let runner_path = root.join("run_wasm.cjs");
    std::fs::write(&runner_path, wasm_runner).unwrap();
    for opt in ["-O0", "-O3"] {
        let wasm_out = root.join(format!("pr14{opt}.wasm"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&wasm_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .arg(&runner_path)
            .arg(&wasm_out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    // 3. PB07 split codegen units (`-O0` native executable with shared `TSUZURI_CACHE_DIR`):
    // shrinking `Tables.SlotTab` from 256 to 128 elements recompiles `Main` so `Tables.SlotTab[x &&& 255]`
    // regains its bounds check and traps on `x = 200` without stale cached object reuse.
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let tables_256 = "const def build :: [ubyte]\nfn build = new [ubyte](256, \\i -> ((i + 10) &&& 255) as ubyte)\nconst SlotTab: [ubyte] = build()\n";
    let tables_128 = "const def build :: [ubyte]\nfn build = new [ubyte](128, \\i -> ((i + 20) &&& 255) as ubyte)\nconst SlotTab: [ubyte] = build()\n";
    let helper_mod = "def bonus :: i64 -> i64\nfn bonus x = x + 1\n";
    let main_mod = "\
def lookup :: i64 -> i64
fn lookup x = (Tables.SlotTab[x &&& 255] as i64) + Helper.bonus 0

def main :: own [string] -> i32
fn main args =
    let k = args.length - 1
    let idx = if args[k] == \"high\" then 200 else 44
    (lookup idx) as i32
";
    std::fs::write(pb07_dir.join("Tables.tz"), tables_256).unwrap();
    std::fs::write(pb07_dir.join("Helper.tz"), helper_mod).unwrap();
    std::fs::write(pb07_dir.join("Main.tz"), main_mod).unwrap();

    let exe = root.join(format!("pb07_app{exe_suffix}"));
    let build1 = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O0", "-o"])
        .arg(&exe)
        .arg(pb07_dir.join("Main.tz"))
        .env("TSUZURI_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(
        build1.status.success(),
        "{}",
        String::from_utf8_lossy(&build1.stderr)
    );
    assert_eq!(
        Command::new(&exe)
            .arg("high")
            .output()
            .unwrap()
            .status
            .code(),
        Some(211)
    );
    assert_eq!(
        Command::new(&exe)
            .arg("low")
            .output()
            .unwrap()
            .status
            .code(),
        Some(55)
    );

    // Shrink `Tables.SlotTab` to 128 elements and rebuild with the same warm PB07 cache.
    std::fs::write(pb07_dir.join("Tables.tz"), tables_128).unwrap();
    for opt in ["-O0", "-O3"] {
        let build2 = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "-o"])
            .arg(&exe)
            .arg(pb07_dir.join("Main.tz"))
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build2.status.success(),
            "{opt}: {}",
            String::from_utf8_lossy(&build2.stderr)
        );
        assert_eq!(
            Command::new(&exe)
                .arg("low")
                .output()
                .unwrap()
                .status
                .code(),
            Some(65),
            "{opt} updated element value"
        );
        let high = Command::new(&exe).arg("high").output().unwrap();
        assert!(
            !high.status.success() && high.status.code() != Some(211),
            "{opt} must trap on index 200 >= 128 after shrinking const table: {:?}",
            high.status
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pr69_closed_self_tail_recursion_proves_non_negative_index() {
    // Table rows 2, 3, 5: closed self-tail loops starting at 0 prove `0 <= i < xs.length`.
    let else_branch = r"def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i >= xs.length then acc else go xs (i + 1) (acc + xs[i])
export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    go (ref xs) 0 0
";
    let then_branch = r"def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i < xs.length then go xs (i + 1) (acc + xs[i]) else acc
export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    go (ref xs) 0 0
";
    let local_rec = r"export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    let rec go = \i acc -> if i >= xs.length then acc else go (i + 1) (acc + xs[i])
    go 0 0
";
    for (label, source) in [
        ("else_branch", else_branch),
        ("then_branch", then_branch),
        ("local_rec", local_rec),
    ] {
        assert!(
            sites(source, TrapKind::BoundsCheck).is_empty(),
            "{label}: {:?}",
            sites(source, TrapKind::BoundsCheck)
        );
    }

    // Negative cases must retain the bounds check on `xs[i]`.
    let unknown_start = r"def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i >= xs.length then acc else go xs (i + 1) (acc + xs[i])
export def run :: i64 -> i64 -> i64
fn run count start =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    go (ref xs) start 0
";
    let exported = r"export def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i >= xs.length then acc else go xs (i + 1) (acc + xs[i])
export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    go (ref xs) 0 0
";
    let escaping = r"def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i >= xs.length then acc else go xs (i + 1) (acc + xs[i])
def apply :: (ref [i64] -> i64 -> i64 -> i64) -> ref [i64] -> i64
fn apply f xs = f xs 0 0
export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    apply go (ref xs)
";
    let decrement_unproven = r"def rec go :: ref [i64] -> i64 -> i64 -> i64
fn rec go xs i acc = if i < -5 || i >= xs.length then acc else go xs (i - 1) (acc + xs[i])
export def run :: i64 -> i64
fn run count =
    assert (count >= 0)
    let xs = new [i64](count, \i -> i)
    go (ref xs) 0 0
";
    for (label, source) in [
        ("unknown_start", unknown_start),
        ("exported", exported),
        ("escaping", escaping),
        ("decrement_unproven", decrement_unproven),
    ] {
        let found = sites(source, TrapKind::BoundsCheck);
        assert!(
            found.iter().any(|site| site.contains("xs[i]")),
            "{label} must retain BoundsCheck on xs[i], got {found:?}"
        );
    }
}

#[test]
fn pr72_lambda_captures_closed_helpers_and_when_guards_prove_bounds() {
    let captured_index = r"export def run :: ref [i64] -> i64 -> i64
fn run xs k =
    if k >= 0 && k < xs.length then
        Array.fold (\acc v -> acc + v + xs[k]) 0 xs
    else 0
";
    let captured_table = r"export def run :: ref [i64] -> i64
fn run xs =
    let table = [3, 5, 7, 11]
    Array.fold (\acc v -> acc + table[v & 3]) 0 xs
";
    let closed_helper_never = r"@inline(never)
def at_never :: ref [i64] -> i64 -> i64
fn at_never xs i = xs[i]
export def run :: ref [i64] -> i64
fn run xs =
    let mut total = 0
    for i in 0 ..< xs.length do
        total = total + at_never xs i
    total
";
    let when_guard = r"export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    match i with
    | k when k >= 0 && k < xs.length -> xs[k]
    | _ -> 0
";
    let alpha_closure = r"export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    let read: ref [i64] -> i64 -> i64 = \arr j -> arr[j]
    if i >= 0 && i < xs.length then read xs i + read xs i else 0
";
    let beta_interval = r"def apply_two :: (i64 -> i64) -> i64
fn apply_two f = f 2
export def run :: i64
fn run =
    let table = [10, 20, 30]
    apply_two (\i -> table[i])
";
    for (label, source, uses_match) in [
        ("captured_index", captured_index, false),
        ("captured_table", captured_table, false),
        ("closed_helper_never", closed_helper_never, false),
        ("when_guard", when_guard, true),
        ("alpha_closure", alpha_closure, false),
        ("beta_interval", beta_interval, false),
    ] {
        // Runtime helpers record a fallback `BoundsCheck` site pointing at the entry function
        // name (`run`), so assert no index expression appears in `BoundsCheck` sites and (outside
        // `match`, which retains an unreachable `PatternMismatch` trap block) that every emitted
        // user/lambda/specialized function body contains zero `@llvm.trap`.
        let found = sites(source, TrapKind::BoundsCheck);
        assert!(
            found.iter().all(|site| !site.contains('[')),
            "{label}: expected no index BoundsCheck, got {found:?}"
        );
        if uses_match {
            continue;
        }
        let module = tsuzuri::analyze(source).unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        };
        let ir = emit_with_options(&module, options).unwrap();
        let mut inside_user = false;
        let mut current = String::new();
        for line in ir.lines() {
            if line.starts_with("define ") {
                inside_user = line.contains("@tz.fn.Main.")
                    || line.contains("@tz.fn.$lambda.")
                    || line.contains("@tz.specialized.");
                current.clear();
            }
            if inside_user {
                current.push_str(line);
                current.push('\n');
                if line == "}" {
                    assert!(
                        !current.contains("@llvm.trap"),
                        "{label}: unexpected @llvm.trap in:\n{current}"
                    );
                    inside_user = false;
                }
            }
        }
    }

    // Determinism: emitting twice produces identical IR.
    let module = tsuzuri::analyze(closed_helper_never).unwrap();
    let options = EmitOptions {
        entry: Entry::Library,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: tsuzuri::llvm::Allocator::System,
        f16: tsuzuri::llvm::F16Path::Soft,
    };
    let ir1 = emit_with_options(&module, options).unwrap();
    let ir2 = emit_with_options(&module, options).unwrap();
    assert_eq!(ir1, ir2, "PR72 IR must be deterministic");

    // Cases that MUST retain bounds checks.
    let maybe_oob = r"def at :: ref [i64] -> i64 -> i64
fn at xs i = xs[i]
export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    let ok = if i >= 0 && i < xs.length then at xs i else 0
    ok + at xs i
";
    let exported_helper = r"export def at :: ref [i64] -> i64 -> i64
fn at xs i = xs[i]
export def run :: ref [i64] -> i64
fn run xs =
    let mut total = 0
    for i in 0 ..< xs.length do
        total = total + at xs i
    total
";
    let escaping_helper = r"def at :: ref [i64] -> i64 -> i64
fn at xs i = xs[i]
def call_it :: (ref [i64] -> i64 -> i64) -> ref [i64] -> i64 -> i64
fn call_it f xs i = f xs i
export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    if i >= 0 && i < xs.length then call_it at xs i else 0
";
    let array_init_row3 = r"export def run :: ref [i64] -> [i64]
fn run xs = Array.init xs.length (\i -> xs[i] * 3 + i)
";
    let two_closure_sites = r"export def run :: ref [i64] -> i64 -> i64
fn run xs k =
    let a = if k >= 0 && k < xs.length then Array.fold (\acc v -> acc + v + xs[k]) 0 xs else 0
    let b = Array.fold (\acc v -> acc + v + xs[k]) 0 xs
    a + b
";
    let when_fallthrough = r"export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    match i with
    | k when k >= 0 && k < xs.length -> 1
    | k -> xs[k]
";
    let rec_different_arg = r"def rec step :: ref [i64] -> i64 -> i64
fn rec step xs i = if i == 0 then xs[i] else step xs (i - 1)
export def run :: ref [i64] -> i64 -> i64
fn run xs i = if i >= 0 && i < xs.length then step xs i else 0
";
    let mut many_calls = String::from(
        "@inline(never)\ndef at :: ref [i64] -> i64 -> i64\nfn at xs i = xs[i]\nexport def run :: ref [i64] -> i64\nfn run xs =\n    if xs.length > 0 then\n        let mut total = 0\n",
    );
    for _ in 0..1025 {
        many_calls.push_str("        total = total + at xs 0\n");
    }
    many_calls.push_str("        total\n    else 0\n");

    for (label, source) in [
        ("maybe_oob", maybe_oob),
        ("exported_helper", exported_helper),
        ("escaping_helper", escaping_helper),
        ("array_init_row3", array_init_row3),
        ("two_closure_sites", two_closure_sites),
        ("when_fallthrough", when_fallthrough),
        ("rec_different_arg", rec_different_arg),
        ("site_limit_1025", many_calls.as_str()),
    ] {
        let found = sites(source, TrapKind::BoundsCheck);
        assert!(
            found.iter().any(|site| site.contains('[')),
            "{label} must retain index BoundsCheck, got {found:?}"
        );
    }
}

#[test]
fn ga62_cfg_soundness_retains_bounds_checks_and_entry_facts() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "route1_short_and",
            r"@inline(never)
def read_short_and :: bool -> [i64] -> i64
fn read_short_and flag xs =
    let mut pos = 100
    let _ = flag && { pos = 0; true }
    xs[pos]
export def run :: bool -> i64
fn run flag =
    let xs = new [i64](10, \i -> i + 1000)
    read_short_and flag xs
",
            "xs[pos]",
        ),
        (
            "route1_short_or",
            r"@inline(never)
def read_short_or :: bool -> [i64] -> i64
fn read_short_or flag xs =
    let mut pos = 100
    let _ = flag || { pos = 0; false }
    xs[pos]
export def run :: bool -> i64
fn run flag =
    let xs = new [i64](10, \i -> i + 1000)
    read_short_or flag xs
",
            "xs[pos]",
        ),
        (
            "route2_match_guard",
            r"@inline(never)
def read_match_guard :: i64 -> [i64] -> i64
fn read_match_guard tag xs =
    let mut pos = 100
    match tag with
    | 0 when { pos = 0; false } -> 0
    | _ -> xs[pos]
export def run :: i64 -> i64
fn run tag =
    let xs = new [i64](10, \i -> i + 1000)
    read_match_guard tag xs
",
            "xs[pos]",
        ),
        (
            "route3_try",
            r"@inline(never)
def read_try :: [i64] -> i64
fn read_try xs =
    let mut pos = 100
    let mut out = -1
    let _ = try {
        let _ = @checked (125i8 + 10i8);
        pos = 0;
        0
    } with
    | e is OverflowException -> { out = xs[pos]; e }
    out
export def run :: i64
fn run =
    let xs = new [i64](10, \i -> i + 1000)
    read_try xs
",
            "xs[pos]",
        ),
        (
            "route4_select",
            r"@inline(never)
def read_select :: bool -> Channel<i64> -> [i64] -> i64
fn read_select flag ch xs =
    let mut pos = 100
    select
    | send { pos = 0; 1 } to ch when flag -> ()
    | default -> ()
    xs[pos]
export def run :: bool -> i64
fn run flag =
    let ch = Channel.make 1
    let xs = new [i64](10, \i -> i + 1000)
    read_select flag ch xs
",
            "xs[pos]",
        ),
        (
            "between",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
export def between :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    match k with
    | Is (3 + { i = n; 0 }) & Is (4 + { i = 0; 0 }) -> 0
    | _ -> xs[i]
",
            "xs[i]",
        ),
        (
            "either",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
export def either :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    match k with
    | 1 | Is (2 + { i = 0; 0 }) -> xs[i]
    | _ -> 0
",
            "xs[i]",
        ),
        (
            "in_handler",
            r"export def in_handler :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let mut seen = 0i64
    let _ = try { i = n; let t = @checked (k + 1i64); i = 0; t } with | e -> { seen = xs[i]; e }
    seen
",
            "xs[i]",
        ),
        (
            "handler_finally",
            r"export def handler_finally :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let mut seen = 0i64
    let _ = try { let t = @checked (k + 1i64); t } with | e -> { i = n; let _ = @checked (k + 1i64); i = 0; e } finally { seen = xs[i] }
    seen
",
            "xs[i]",
        ),
        (
            "try_inside_condition",
            r"export def try_cond :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut seen = 0i64
    if i >= 0 && i < xs.length then
        let _ = try { i = n + 100; let t = @checked (k + 1i64); t } with | e -> { seen = xs[i]; e }
    seen
",
            "xs[i]",
        ),
        (
            "first",
            r"export def first :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut cap = 1000000i64
    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0
",
            "xs[i]",
        ),
        (
            "try_body_assert_after_throw",
            r"export def try_assert :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut seen = 0i64
    let _ = try { let t = @checked (k + 1i64); assert (i >= 0 && i < xs.length); t } with | e -> { seen = xs[i]; e }
    seen
",
            "xs[i]",
        ),
        (
            "or_pattern_assert_in_second_alt",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
export def or_assert :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    match k with
    | 1 | Is (2 + { assert (i >= 0 && i < xs.length); 0 }) -> xs[i]
    | _ -> 0
",
            "xs[i]",
        ),
        (
            "or_active_pattern_side_effect_in_first_alt",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
export def or_active_effect :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    match 5i64 with
    | Is (3 + { i = n; 0 }) | Is (0 + xs[i]) -> 1
    | _ -> 0
",
            "xs[i]",
        ),
        (
            "and_slice",
            r"export def run :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    let j = i
    (ref xs[j..]).length
",
            "(ref xs[j..])",
        ),
        (
            "and_lambda",
            r"export def run :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    let j = i
    let f = \() -> xs[j]
    f ()
",
            "xs[j]",
        ),
        (
            "and_inner_fn",
            r"@inline(never)
def inner :: ref [i64] -> i64 -> i64 = \xs j -> xs[j]
export def run :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    inner (ref xs) i
",
            "xs[j]",
        ),
        (
            "and_for_range",
            r"export def run :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut m = 9i64
    let _ = k > 0 && { m = xs.length; true }
    let mut total = 0i64
    for j in 0 ..< m do total = total + xs[j]
    total
",
            "xs[j]",
        ),
    ];

    for &(name, source, read) in cases {
        let found = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(
            found.iter().any(|site| site == read),
            "{name}: expected {read:?} in {found:?}"
        );
    }

    let rejected: &[(&str, &str)] = &[
        (
            "route1_short_and",
            r"@no_trap
export def read_short_and :: bool -> i64 = \flag ->
    let xs = [10i64, 20, 30]
    let mut pos = 100i64
    let _ = flag && { pos = 0; true }
    xs[pos]
",
        ),
        (
            "route2_match_guard",
            r"@no_trap
export def read_match_guard :: i64 -> i64 = \tag ->
    let xs = [10i64, 20, 30]
    let mut pos = 100i64
    match tag with
    | 0 when { pos = 0; false } -> 0
    | _ -> xs[pos]
",
        ),
        (
            "between",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
@no_trap
export def between :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    match k with
    | Is (3 + { i = n; 0 }) & Is (4 + { i = 0; 0 }) -> 0
    | _ -> xs[i]
",
        ),
        (
            "either",
            r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v
@no_trap
export def either :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    match k with
    | 1 | Is (2 + { i = 0; 0 }) -> xs[i]
    | _ -> 0
",
        ),
    ];
    for &(name, source) in rejected {
        let error = tsuzuri::analyze_with_edition(source, Edition::E2028)
            .expect_err(&format!("{name} must be rejected under @no_trap"));
        assert_eq!(error.code, "E1031", "{name}: {}", error.message);
    }

    let accepted = r"@no_trap
export def if_assign :: bool -> i64 = \go ->
    let xs = [10i64, 20, 30]
    let mut i = 100i64
    if go then i = 0 else i = 2
    xs[i]

@no_trap
export def guard_body :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 100i64
    match k with
    | 1 when { i = 0; true } -> xs[i]
    | _ -> 0

@no_trap
export def and_left :: bool -> i64 = \go ->
    let xs = [10i64, 20, 30]
    let mut i = 100i64
    let _ = { i = 1; true } && go
    xs[i]

@no_trap
export def and_preserved :: bool -> i64 = \go ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let _ = go && { i = 0; true }
    xs[i]
";
    tsuzuri::analyze_with_edition(accepted, Edition::E2028)
        .unwrap_or_else(|error| panic!("@no_trap failed: {}: {}", error.code, error.message));

    // Runtime verification at -O0 and -O3 on native and wasm32 (routes 1-3 + addendum cases).
    use std::process::Command;
    let prog = r"def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v

@inline(never)
def read_short_and :: bool -> [i64] -> i64
fn read_short_and flag xs =
    let mut pos = 100
    let _ = flag && { pos = 0; true }
    xs[pos]

@inline(never)
def read_match_guard :: i64 -> [i64] -> i64
fn read_match_guard tag xs =
    let mut pos = 100
    match tag with
    | 0 when { pos = 0; false } -> 0
    | _ -> xs[pos]

@inline(never)
def read_try :: [i64] -> i64
fn read_try xs =
    let mut pos = 100
    let mut out = -1
    let _ = try {
        let _ = @checked (125i8 + 10i8);
        pos = 0;
        0
    } with
    | e is OverflowException -> { out = xs[pos]; e }
    out

export def route1 :: bool -> i64 = \flag -> read_short_and flag (new [i64](10, \i -> i + 1000))
export def route2 :: i64 -> i64 = \tag -> read_match_guard tag (new [i64](10, \i -> i + 1000))
export def route3 :: i64 -> i64 = \_ -> read_try (new [i64](10, \i -> i + 1000))

export def between :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    match k with
    | Is (3 + { i = n; 0 }) & Is (4 + { i = 0; 0 }) -> 0
    | _ -> xs[i]

export def either :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    match k with
    | 1 | Is (2 + { i = 0; 0 }) -> xs[i]
    | _ -> 0

export def in_handler :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let mut seen = 0i64
    let _ = try { i = n; let t = @checked (k + 1i64); i = 0; t } with | e -> { seen = xs[i]; e }
    seen

export def handler_finally :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let mut seen = 0i64
    let _ = try { let t = @checked (k + 1i64); t } with | e -> { i = n; let _ = @checked (k + 1i64); i = 0; e } finally { seen = xs[i] }
    seen

export def first :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut cap = 1000000i64
    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0

export def and_slice :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    let j = i
    (ref xs[j..]).length

export def and_lambda :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    let j = i
    let f = \() -> xs[j]
    f ()

@inline(never)
def inner :: ref [i64] -> i64 -> i64 = \xs j -> xs[j]
export def and_inner :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut i = 9i64
    let _ = k > 0 && { i = 0; true }
    inner (ref xs) i
";
    let root = std::env::temp_dir().join(format!("tsuzuri-ga62-{}", std::process::id()));
    let lib_dir = root.join("lib");
    let native_dir = root.join("native");
    let cache = root.join("cache");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&native_dir).unwrap();
    let lib_src = lib_dir.join("Main.tz");
    std::fs::write(&lib_src, prog).unwrap();
    let wasm_runner = r#"
const fs = require("node:fs");
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const exp = new WebAssembly.Instance(mod).exports;
assert.equal(exp.tz_route1(1), 1000n);
assert.equal(exp.tz_between(1n, 5n), 20n);
assert.equal(exp.tz_either(1n, 1n), 20n);
assert.equal(exp.tz_in_handler(1n, 9223372036854775807n), 20n);
assert.equal(exp.tz_first(1n), 1n);
assert.equal(exp.tz_and_slice(1n), 3n);
assert.equal(exp.tz_and_lambda(1n), 10n);
assert.equal(exp.tz_and_inner(1n), 10n);
for (const [name, fn] of [
  ["route1", () => exp.tz_route1(0)],
  ["route2", () => exp.tz_route2(1n)],
  ["route3", () => exp.tz_route3(0n)],
  ["between", () => exp.tz_between(100000n, 5n)],
  ["either", () => exp.tz_either(100000n, 1n)],
  ["in_handler", () => exp.tz_in_handler(100000n, 9223372036854775807n)],
  ["handler_finally", () => exp.tz_handler_finally(100000n, 9223372036854775807n)],
  ["first_9", () => exp.tz_first(9n)],
  ["first_big", () => exp.tz_first(100000n)],
  ["and_slice", () => exp.tz_and_slice(0n)],
  ["and_lambda", () => exp.tz_and_lambda(0n)],
  ["and_inner", () => exp.tz_and_inner(0n)],
]) {
  assert.throws(fn, WebAssembly.RuntimeError, name);
}
"#;
    let runner_path = root.join("run_wasm.cjs");
    std::fs::write(&runner_path, wasm_runner).unwrap();
    for opt in ["-O0", "-O3"] {
        let wasm_out = root.join(format!("ga62{opt}.wasm"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&lib_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .arg(&runner_path)
            .arg(&wasm_out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }

    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let native_prog = format!(
        "{}\n@inline(never)\ndef read_select :: bool -> Channel<i64> -> [i64] -> i64\nfn read_select flag ch xs =\n    let mut pos = 100\n    select\n    | send {{ pos = 0; 1 }} to ch when flag -> ()\n    | default -> ()\n    xs[pos]\ndef route4 :: bool -> i64 = \\flag -> read_select flag (Channel.make 1) (new [i64](10, \\i -> i + 1000))\ndef main :: own [string] -> i32\nfn main args =\n    let k = args.length - 1\n    let m = ref args[k]\n    let out =\n        if m == \"ok\" then between 1 5 + either 1 1 + in_handler 1 9223372036854775807 + first 1\n        elif m == \"route1\" then route1 false\n        elif m == \"route2\" then route2 1\n        elif m == \"route3\" then route3 0\n        elif m == \"route4\" then route4 false\n        elif m == \"between\" then between 100000 5\n        elif m == \"either\" then either 100000 1\n        elif m == \"in_handler\" then in_handler 100000 9223372036854775807\n        elif m == \"handler_finally\" then handler_finally 100000 9223372036854775807\n        elif m == \"first9\" then first 9\n        elif m == \"first_big\" then first 100000\n        elif m == \"and_slice\" then and_slice 0\n        elif m == \"and_lambda\" then and_lambda 0\n        else and_inner 0\n    if out == 61 then 0i32 else 2i32\n",
        prog.replace("export def ", "def ")
    );
    let native_src = native_dir.join("Main.tz");
    std::fs::write(&native_src, native_prog).unwrap();
    for opt in ["-O0", "-O3"] {
        let bin = root.join(format!("ga62{opt}{exe_suffix}"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "--trap-info", "-o"])
            .arg(&bin)
            .arg(&native_src)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build {opt} failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&bin).arg("ok").output().unwrap();
        assert_eq!(run.status.code(), Some(0), "native ok {opt} failed");
        for mode in [
            "route1",
            "route2",
            "route3",
            "route4",
            "between",
            "either",
            "in_handler",
            "handler_finally",
            "first9",
            "first_big",
            "and_slice",
            "and_lambda",
            "and_inner",
        ] {
            let run = Command::new(&bin).arg(mode).output().unwrap();
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(
                !run.status.success()
                    && run.status.code() != Some(2)
                    && stderr.contains("trap: index out of bounds at"),
                "native trap {mode} {opt} did NOT hit bounds-check trap (status={:?}, stderr={stderr:?})",
                run.status
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn gd80_ensures_after_early_return_keeps_bounds_checks() {
    let route1 = r"export def choose :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] == 7
    if n > 50 then return n
    0
";
    let route2 = r"export def at :: [i64] -> i64 -> i64 = \xs mut i ->
    @requires xs.length >= 3
    @ensures \_ -> xs[i] != 123456
    if i > 100 then return 0
    i = 0
    xs[i]
";
    let route3 = r"@inline(never)
def read :: i64 -> i32
fn read k = [7, 8, 9, 11][k]

export def choose :: i64 -> i64 = \n ->
    @ensures \out -> read out == 7
    if n > 50 then return n
    0
";
    for (name, source, expected) in [
        ("route1", route1, "[7, 8, 9, 11][out]"),
        ("route2", route2, "xs[i]"),
        ("route3", route3, "[7, 8, 9, 11][k]"),
    ] {
        let found = sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028));
        assert!(
            found.iter().any(|site| site == expected),
            "{name}: expected {expected:?} in {found:?}"
        );
    }
}
