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
            .and_then(|word| definitions.get(word)?.strip_prefix("extractvalue "))
            .is_some_and(|extract| {
                extract.ends_with(", 1") && DESCRIPTORS.iter().any(|ty| extract.starts_with(ty))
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
    if pos >= 0 && pos <= Vec.length data - 4 then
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
        // A descriptor parameter has its fact once, before the body, on the phi of the parameter.
        for name in ["slice4", "slice8", "owned4", "short4"] {
            let body = function(&ir, &format!("@tz.fn.Main.{name}("));
            let lines: Vec<&str> = body.lines().map(str::trim).collect();
            let head = lines
                .iter()
                .position(|line| line.starts_with("%p1 = phi"))
                .unwrap();
            let (word, _) = lines[head + 1].split_once(" = ").unwrap();
            assert_eq!(
                lines[head + 1],
                format!("{word} = extractvalue %tz.array %p0, 1"),
                "{name}"
            );
            let (fact, _) = lines[head + 2].split_once(" = ").unwrap();
            assert_eq!(lines[head + 2], format!("{fact} = icmp sge i64 {word}, 0"));
            assert_eq!(
                lines[head + 3],
                format!("call void @llvm.assume(i1 {fact})")
            );
        }
        // A reference to a string or a `Vec` is a pointer: the read of its length has the fact.
        for symbol in ["@tz.fn.Main.text2(", "@tz.builtin.Vec.length."] {
            assert!(
                function(&ir, symbol).contains("call void @llvm.assume("),
                "{symbol}"
            );
        }
        // The public wrapper has no fact: its unsigned check rejects a negative host length.
        let wrapper = function(&ir, "@tz_total(");
        assert!(!wrapper.contains("llvm.assume"), "{wrapper}");
        assert!(wrapper.contains("icmp ule i64 %arg0_len, "), "{wrapper}");
    }
}

/// `ir` compiled by Clang at `-O3` with `arguments`, after each reader of `READERS` became
/// `noinline` so that no caller's facts reach it.
fn optimized(ir: &str, wasm: bool, arguments: &[&str], name: &str) -> String {
    let isolated: String = ir
        .lines()
        .map(|line| {
            let reader = line.starts_with("define internal ")
                && READERS
                    .iter()
                    .any(|(reader, _)| line.contains(&format!("@tz.fn.Main.{reader}(")));
            if reader {
                format!(
                    "{}\n",
                    line.replacen(") nounwind", ") nounwind noinline", 1)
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
    let text = std::fs::read_to_string(&output).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    text
}

#[test]
fn llvm_removes_the_checks_that_a_guarded_length_covers() {
    // Before PR09 each reader kept one check per read at `-O3` (slice8: 8), as a reader still does
    // when its guard does not cover every read. WebAssembly keeps the checks of `vec4`: its
    // descriptor has padding after the pointer, so Clang does not split the reload of the `Vec`
    // that the reads make, and the length that the guard reads is a different load.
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
            if covered && !(wasm && name == "vec4") {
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
const SHORT_ASSERT: &str = r"def lookup :: ref [i64] -> i64 -> i64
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
const UNSIGNED_GUARD: &str = r"def decode :: ref [i64] -> i64 -> i64 -> i64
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

/// The calls of the checked `Simd.load`/`Simd.store` wrappers in the functions of `Main`. A proved
/// access is written in place without its check; the unused wrapper (and the closure thunk of every
/// function) stays in the text until LLVM removes it.
fn checked_simd_calls(ir: &str) -> usize {
    let mut user = false;
    ir.lines()
        .filter(|line| {
            if line.starts_with("define ") {
                user = line.contains("@tz.fn.Main.");
            }
            user && line.contains(" call ")
                && (line.contains("$builtin.Simd.load") || line.contains("$builtin.Simd.store"))
        })
        .count()
}

#[test]
fn simd_accesses_in_windows_emit_no_bounds_guard() {
    for (name, source) in SIMD_PROVEN {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, None).ir;
            assert_eq!(checked_simd_calls(&ir), 0, "{name}\n{ir}");
            assert!(ir.contains(", align 1"), "{name}");
        }
    }
    for (name, source) in SIMD_RETAINED {
        for wasm in [false, true] {
            let ir = emitted(source, wasm, None).ir;
            assert!(checked_simd_calls(&ir) > 0, "{name} keeps its check");
        }
    }
}
