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
