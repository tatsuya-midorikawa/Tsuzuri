//! Union tag range facts (PR67): exhaustive union `switch` defaults become `unreachable` in
//! `proven` mode, pattern-matching reads of integer-stored tags emit `llvm.assume` (`proven`) or
//! `TrapKind::PatternMismatch` checks (`audit`), and `off` leaves the IR unchanged.
use std::path::PathBuf;
use std::process::Command;

use tsuzuri::analyze_with_edition;
use tsuzuri::check::CheckedModule;
use tsuzuri::llvm::{self, TagFacts};
use tsuzuri::syntax::Edition;

const MODES: [TagFacts; 3] = [TagFacts::Off, TagFacts::Proven, TagFacts::Audit];

fn emit_mode(module: &CheckedModule, wasm: bool, mode: TagFacts) -> String {
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    llvm::emit_with_tag_facts(module, options, mode).unwrap()
}

fn compile_all(source: &str, edition: Edition, wasm: bool) -> (String, [String; 3]) {
    let module = analyze_with_edition(source, edition)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let full = MODES.map(|mode| {
        let ir = emit_mode(&module, wasm, mode);
        assert_eq!(ir, emit_mode(&module, wasm, mode), "deterministic {mode:?}");
        ir
    });
    (full[0].clone(), full)
}

fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let needle = format!("@tz.fn.Main.{name}(");
    let at = ir
        .find(&needle)
        .unwrap_or_else(|| panic!("missing function {name} in IR"));
    let start = ir[..at].rfind("define internal ").unwrap();
    let end = start + ir[start..].find("\n}\n").unwrap() + 3;
    &ir[start..end]
}

fn switch_default_block(body: &str) -> &str {
    let switch_at = body
        .find("switch i32 ")
        .unwrap_or_else(|| panic!("expected `switch i32` in:\n{body}"));
    let switch_line = &body[switch_at..body[switch_at..].find('\n').unwrap() + switch_at];
    let marker = ", label %";
    let label_at = switch_line.find(marker).unwrap() + marker.len();
    let label_end = switch_line[label_at..].find(' ').unwrap() + label_at;
    let label = &switch_line[label_at..label_end];
    let header = format!("\n{label}:\n");
    let block_start = body
        .find(&header)
        .unwrap_or_else(|| panic!("missing block {label} in:\n{body}"))
        + header.len();
    let block_end = body[block_start..]
        .find("\n}\n")
        .or_else(|| body[block_start..].find("\n\n"))
        .map_or(body.len(), |offset| block_start + offset);
    let block = &body[block_start..block_end];
    match block.find(":\n") {
        Some(next) => &block[..block[..next].rfind('\n').unwrap_or(0)],
        None => block,
    }
}

fn assume_declarations(ir: &str) -> usize {
    ir.matches("declare void @llvm.assume(i1)").count()
}

fn union_tag_fact_count(body: &str, cases: usize) -> usize {
    let suffix = format!(", {cases}");
    body.lines()
        .filter(|line| line.contains("icmp ult i32 ") && line.ends_with(&suffix))
        .count()
}

fn has_tag_fact(body: &str, cases: usize) -> bool {
    union_tag_fact_count(body, cases) > 0
}

#[test]
fn off_mode_keeps_trapping_defaults_and_emits_no_tag_facts() {
    let source = "\
union Color = Red | Green | Blue
union Maybe<'a> = None | Some of 'a
def color_code :: own Color -> i64 = \\c ->
    match c with | Red -> 1 | Green -> 2 | Blue -> 3
def unwrap_or :: own i64 -> own Maybe<i64> -> i64 = \\fallback m ->
    match m with | Some x -> x | None -> fallback
";
    for wasm in [false, true] {
        let (_, [off, _, _]) = compile_all(source, Edition::E2028, wasm);
        for (name, cases) in [("color_code", 3), ("unwrap_or", 2)] {
            let body = function_body(&off, name);
            assert!(
                !has_tag_fact(body, cases),
                "{name} wasm={wasm} should not emit tag fact in off mode:\n{body}"
            );
            let default = switch_default_block(body);
            assert!(
                default.contains("call void @llvm.trap()"),
                "{name} wasm={wasm} default should trap in off mode:\n{default}"
            );
        }
    }
}

#[test]
fn proven_marks_full_union_switch_default_unreachable_across_layouts() {
    let source = "\
union Color = Red | Green | Blue
union Common = One of i64 | Two of i64
union General = Small of i8 | Pair of (i64 * i64) | Empty
union PadTag = A of (i8 * i64) | B of (i8 * i64)
union TaggedTree = Leaf | Single of TaggedTree | Branch of (i64 * TaggedTree * TaggedTree)

def enum_case :: own Color -> i64 = \\c ->
    match c with | Red -> 1 | Green -> 2 | Blue -> 3
def common_case :: own Common -> i64 = \\c ->
    match c with | One x -> x | Two y -> y + 1
def general_case :: own General -> i64 = \\g ->
    match g with | Small s -> s as i64 | Pair (a, b) -> a + b | Empty -> 0
def pad_case :: own PadTag -> i64 = \\p ->
    match p with | A (x, y) -> (x as i64) + y | B (x, y) -> y - (x as i64)
def rec_case :: own TaggedTree -> i64 = \\t ->
    match t with | Leaf -> 0 | Single _ -> 1 | Branch (v, _, _) -> v
";
    for wasm in [false, true] {
        let (_, [off, proven, audit]) = compile_all(source, Edition::E2028, wasm);
        assert!(
            proven.contains("%\"tz.union.Main.PadTag\" = type { i64, i8, i8 }")
                || proven.contains("%\"tz.union.Main.PadTag\" = type { i8, i8, i64 }")
                || proven.contains("%\"tz.union.Main.PadTag\" = type { [2 x i64] }"),
            "unexpected PadTag layout:\n{}",
            proven
                .lines()
                .find(|line| line.contains("tz.union.Main.PadTag\" = type"))
                .unwrap_or("<missing>")
        );
        for (name, cases) in [
            ("enum_case", 3),
            ("common_case", 2),
            ("general_case", 3),
            ("pad_case", 2),
            ("rec_case", 3),
        ] {
            let off_default = switch_default_block(function_body(&off, name));
            let proven_body = function_body(&proven, name);
            let proven_default = switch_default_block(proven_body);
            let audit_body = function_body(&audit, name);
            let audit_default = switch_default_block(audit_body);

            assert!(
                off_default.contains("call void @llvm.trap()"),
                "{name} off default:\n{off_default}"
            );
            assert!(
                proven_default.trim() == "unreachable",
                "{name} wasm={wasm} proven default should be unreachable only:\n{proven_default}"
            );
            assert!(
                has_tag_fact(proven_body, cases) && proven_body.contains("call void @llvm.assume("),
                "{name} wasm={wasm} proven should assume tag < {cases}:\n{proven_body}"
            );
            assert!(
                audit_default.contains("call void @llvm.trap()"),
                "{name} wasm={wasm} audit default should keep trap:\n{audit_default}"
            );
            assert!(
                has_tag_fact(audit_body, cases)
                    && audit_body.contains("!prof")
                    && audit_body.contains("call void @llvm.trap()"),
                "{name} wasm={wasm} audit should guard tag < {cases}:\n{audit_body}"
            );
        }
        assert_eq!(assume_declarations(&proven), 1);
    }
}

#[test]
fn non_exhaustive_guarded_and_list_matches_keep_trap_in_proven() {
    let source = "\
union Maybe<'a> = None | Some of 'a
union Shape = Circle of i64 | Square of i64 | Empty

def partial_for :: own [Maybe<i64>] -> i64 = \\items ->
    let mut sum = 0
    for Some x in items do
        sum = sum + x
    sum

def guarded :: own Shape -> i64 = \\s ->
    match s with
    | Circle r when r > 7 -> r
    | Circle r -> r + 1
    | Square w -> w
    | Empty -> 0

def list_match :: own [|i64|] -> i64 = \\xs ->
    match xs with
    | [||] -> 0
    | h :: _ -> h
";
    for wasm in [false, true] {
        let (_, [_, proven, _]) = compile_all(source, Edition::E2026, wasm);
        for name in ["partial_for", "guarded", "list_match"] {
            let body = function_body(&proven, name);
            assert!(
                body.contains("call void @llvm.trap()"),
                "{name} wasm={wasm} must keep trap in proven mode:\n{body}"
            );
        }
    }
}

#[test]
fn tag_facts_cover_chains_and_refs_and_skip_niche_tagless_and_full_i8() {
    let mut variants = String::new();
    let mut arms = String::new();
    for i in 0..256 {
        if i > 0 {
            variants.push_str(" | ");
            arms.push_str(" | ");
        }
        variants.push_str(&format!("C{i}"));
        arms.push_str(&format!("C{i} -> {i}"));
    }
    let source = format!(
        "\
union Maybe<'a> = None | Some of 'a
union Shape = Circle of i64 | Square of i64 | Empty
union Chain = End | Node of (i64 * Chain)
union Full = {variants}

def is_some_ref :: ref Maybe<i64> -> bool = \\m ->
    match m with | Some _ -> true | None -> false
def guarded_shape :: own Shape -> i64 = \\s ->
    match s with | Circle r when r > 0 -> r | Circle _ -> 0 | Square w -> w | Empty -> 1
def maybe_str :: own Maybe<string> -> i64 = \\m ->
    match m with | Some s -> s.length | None -> 0
def chain_head :: own Chain -> i64 = \\c ->
    match c with | End -> 0 | Node (v, _) -> v
def full_code :: own Full -> i64 = \\f ->
    match f with | {arms}
"
    );
    for wasm in [false, true] {
        let (_, [_, proven, audit]) = compile_all(&source, Edition::E2028, wasm);
        for (name, cases) in [("is_some_ref", 2), ("guarded_shape", 3)] {
            let proven_body = function_body(&proven, name);
            assert!(
                has_tag_fact(proven_body, cases) && proven_body.contains("call void @llvm.assume("),
                "{name} wasm={wasm} proven:\n{proven_body}"
            );
            let audit_body = function_body(&audit, name);
            assert!(
                has_tag_fact(audit_body, cases)
                    && audit_body.contains("!prof")
                    && audit_body.contains("call void @llvm.trap()"),
                "{name} wasm={wasm} audit:\n{audit_body}"
            );
        }
        for (name, cases) in [("maybe_str", 2), ("chain_head", 2), ("full_code", 256)] {
            for (mode, ir) in [("proven", &proven), ("audit", &audit)] {
                let body = function_body(ir, name);
                assert!(
                    !has_tag_fact(body, cases),
                    "{name} wasm={wasm} {mode} should skip tag fact:\n{body}"
                );
            }
        }
        assert_eq!(assume_declarations(&proven), 1);
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("tsuzuri-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn environment_selects_tag_fact_mode_and_caches_per_mode() {
    let root = Scratch::new("tag-facts-mode");
    std::fs::write(
        root.0.join("Main.tz"),
        "\
union Color = Red | Green | Blue
def code :: own Color -> i64 = \\c -> match c with | Red -> 1 | Green -> 2 | Blue -> 3
code Green
",
    )
    .unwrap();
    let build = |value: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(["build", "--emit", "llvm", "-O0", "-o"])
            .arg(root.0.join("out.ll"))
            .arg(root.0.join("Main.tz"))
            .env("TSUZURI_CACHE_DIR", root.0.join("cache"))
            .env_remove("TSUZURI_TAG_FACTS");
        if let Some(value) = value {
            command.env("TSUZURI_TAG_FACTS", value);
        }
        let output = command.output().unwrap();
        let ir = std::fs::read_to_string(root.0.join("out.ll")).ok();
        let _ = std::fs::remove_file(root.0.join("out.ll"));
        (output, ir)
    };
    let [off, proven, audit] = ["off", "proven", "audit"].map(|mode| {
        let (output, ir) = build(Some(mode));
        assert!(output.status.success(), "{mode}");
        ir.unwrap()
    });
    let off_default = switch_default_block(function_body(&off, "code"));
    let proven_default = switch_default_block(function_body(&proven, "code"));
    let audit_body = function_body(&audit, "code");
    // Non-executable Windows IR rewrites `call void @llvm.trap()` to `call void @tz.trap.fail(i32 0)`
    // (`windows_abi` in `src/llvm.rs`).
    let expected_trap = if cfg!(windows) {
        "call void @tz.trap.fail(i32 0)"
    } else {
        "call void @llvm.trap()"
    };
    assert!(
        off_default.contains(expected_trap),
        "expected `{expected_trap}` in:\n{off_default}"
    );
    assert_eq!(proven_default.trim(), "unreachable");
    assert!(has_tag_fact(audit_body, 3) && audit_body.contains("!prof"));

    let expected_default = match TagFacts::DEFAULT {
        TagFacts::Off => &off,
        TagFacts::Proven => &proven,
        TagFacts::Audit => &audit,
    };
    for value in [None, Some("")] {
        assert_eq!(&build(value).1.unwrap(), expected_default, "{value:?}");
    }
    let (output, ir) = build(Some("fast"));
    assert_eq!(output.status.code(), Some(1));
    assert!(ir.is_none());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("E2000")
            && stderr.contains("TSUZURI_TAG_FACTS must be off, proven or audit, not 'fast'"),
        "{stderr}"
    );
}
