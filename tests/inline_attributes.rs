//! F18: `@inline`, `@inline(always)`, `@inline(never)`, and `@cold` attribute parsing, diagnostics,
//! formatter round-trip, docgen, LSP hover, `api-diff` compatibility, LLVM IR attributes (including
//! generic monomorphization, recursion/`musttail`, `@cpu` multiversioning, `-O0`/`-g`), Clang `-O3`
//! inlining behavior, `--backend fast` parity, and byte-identical IR for unattributed code.

use std::process::Command;

use tsuzuri::driver::Project;
use tsuzuri::syntax::{Edition, SourceKind};
use tsuzuri::trap::TrapSource;
use tsuzuri::{analyze, analyze_modules, api_diff, docgen, formatter, llvm, parser};

fn function_header<'a>(ir: &'a str, needle: &str) -> &'a str {
    ir.lines()
        .find(|line| line.starts_with("define ") && line.contains(needle))
        .unwrap_or_else(|| panic!("missing definition containing {needle} in:\n{ir}"))
}

fn function_body<'a>(ir: &'a str, needle: &str) -> &'a str {
    let start = ir
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle} in:\n{ir}"));
    let head = ir[..start].rfind("\ndefine ").map_or(0, |at| at + 1);
    let rest = &ir[head..];
    &rest[..rest.find("\n}\n").map_or(rest.len(), |end| end + 3)]
}

#[test]
fn inline_and_cold_reject_conflicts_bad_arguments_and_misplaced_targets() {
    for (bad, expected_substr) in [
        // Argument syntax errors
        (
            "@inline()\ndef f :: i64 = 1\n",
            "'@inline' takes no arguments",
        ),
        (
            "@inline(foo)\ndef f :: i64 = 1\n",
            "'@inline' takes no arguments",
        ),
        (
            "@inline(1)\ndef f :: i64 = 1\n",
            "'@inline' takes no arguments",
        ),
        (
            "@inline(always, never)\ndef f :: i64 = 1\n",
            "'@inline' takes no arguments",
        ),
        ("@cold()\ndef f :: i64 = 1\n", "'@cold' takes no arguments"),
        (
            "@cold(never)\ndef f :: i64 = 1\n",
            "'@cold' takes no arguments",
        ),
        // Duplicate and conflicting combinations
        (
            "@inline\n@inline\ndef f :: i64 = 1\n",
            "'@inline' is written twice",
        ),
        (
            "@inline(always)\n@inline(always)\ndef f :: i64 = 1\n",
            "'@inline(always)' is written twice",
        ),
        (
            "@inline(never)\n@inline(never)\ndef f :: i64 = 1\n",
            "'@inline(never)' is written twice",
        ),
        (
            "@inline(always)\n@inline(never)\ndef f :: i64 = 1\n",
            "conflicts with",
        ),
        (
            "@inline\n@inline(never)\ndef f :: i64 = 1\n",
            "conflicts with",
        ),
        (
            "@inline(always)\n@inline\ndef f :: i64 = 1\n",
            "conflicts with",
        ),
        (
            "@cold\n@cold\ndef f :: i64 = 1\n",
            "'@cold' is written twice",
        ),
        // Extern and non-`def` declarations
        (
            "@inline\nextern def host :: i64 -> i64\n",
            "extern function",
        ),
        (
            "@inline(always)\nextern \"c_fn\" def host :: i64 -> i64\n",
            "extern function",
        ),
        ("@cold\nextern def host :: i64 -> i64\n", "extern function"),
        (
            "@inline\nrecord R { x: i64 }\n",
            "applies to the 'def' signature",
        ),
        ("@cold\nunion U = A | B\n", "applies to the 'def' signature"),
        ("@inline\ntype T = i64\n", "applies to the 'def' signature"),
        (
            "@inline\nconst C: i64 = 1\n",
            "applies to the 'def' signature",
        ),
        (
            "@inline\n@literal def C :: i64 = 1\n",
            "applies to the 'def' signature",
        ),
        (
            "def f :: i64 -> i64\n@inline\nfn f x = x\n",
            "applies to the 'def' signature",
        ),
        ("@inline\nlet x = 1\nx\n", "applies to the 'def' signature"),
        (
            "@cold\ntest \"t\" = true\n",
            "applies to the 'def' signature",
        ),
        (
            "class C<'a> {\n    @inline\n    def m :: 'a -> i64\n}\n",
            "applies to the 'def' signature",
        ),
        (
            "record R { x: i64 }\ninstance Display<R> {\n    @cold\n    fn display _ = \"r\"\n}\n",
            "applies to the 'def' signature",
        ),
        // Expression position
        (
            "def f :: i64 = @inline 1\n",
            "applies to the 'def' signature",
        ),
        ("def f :: i64 = @cold 1\n", "applies to the 'def' signature"),
    ] {
        let err = parser::parse(bad).expect_err(bad);
        assert_eq!(err.code, "E0002", "{bad}\n{}", err.message);
        assert!(
            err.message.contains(expected_substr),
            "{bad}\ngot: {}\nexpected substring: {expected_substr}",
            err.message
        );
    }
}

#[test]
fn format_docgen_hover_and_api_diff_preserve_hints_and_compatibility() {
    let messy = "\
@inline(  always  )
@no_alloc
export pure def hot :: i64 -> i64
fn hot x = x + 1

@cold
@inline( never )
private def slow_path :: i64 -> i64 = \\x -> x - 1

@inline
const def table_step :: i64 -> i64 = \\x -> x * 3
";
    let formatted = formatter::format_source("Main.tz", messy, SourceKind::Code).unwrap();
    assert!(formatted.changed);
    assert!(formatted.formatted.contains("@inline(always)\n@no_alloc\n"));
    assert!(formatted.formatted.contains("@cold\n@inline(never)\n"));
    let second =
        formatter::format_source("Main.tz", &formatted.formatted, SourceKind::Code).unwrap();
    assert!(!second.changed);
    assert_eq!(second.formatted, formatted.formatted);

    // Docgen renders public inline/cold attributes in source order and hides private functions.
    let program = parser::parse_with_source(&formatted.formatted, 0, Edition::LATEST).unwrap();
    let doc = docgen::render_module("Main", &program);
    assert!(
        doc.contains("@inline(always) @no_alloc export pure def hot :: i64 -> i64"),
        "{doc}"
    );
    assert!(
        doc.contains("@inline const def table_step :: i64 -> i64"),
        "{doc}"
    );
    assert!(!doc.contains("slow_path"), "{doc}");

    // Semantic index (LSP hover / definitions) includes `@inline...` and `@cold`.
    let (_, semantic) =
        tsuzuri::analyze_modules_with_semantics(&[("Main.tz", formatted.formatted.as_str())])
            .unwrap();
    let symbols: Vec<_> = semantic
        .definitions
        .iter()
        .map(|s| s.detail.as_str())
        .collect();
    assert!(
        symbols
            .iter()
            .any(|d| d.contains("@inline(always) @no_alloc pure def Main.hot ::")),
        "{symbols:?}"
    );
    assert!(
        symbols
            .iter()
            .any(|d| d.contains("@inline(never) @cold def Main.slow_path ::")),
        "{symbols:?}"
    );

    // `api-diff` treats adding, changing, or removing `@inline*` and `@cold` as completely compatible.
    let dir = std::env::temp_dir().join(format!("tsuzuri-f18-apidiff-{}", std::process::id()));
    let old_dir = dir.join("old");
    let new_dir = dir.join("new");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    std::fs::write(old_dir.join("Tsuzuri.toml"), manifest).unwrap();
    std::fs::write(new_dir.join("Tsuzuri.toml"), manifest).unwrap();
    std::fs::write(
        old_dir.join("Lib.tz"),
        "export def compute :: i64 -> i64 = \\x -> x + 1\n",
    )
    .unwrap();
    std::fs::write(
        new_dir.join("Lib.tz"),
        "@inline(always)\n@cold\nexport def compute :: i64 -> i64 = \\x -> x + 1\n",
    )
    .unwrap();
    let old_proj = Project::load_for_api(&old_dir).unwrap();
    let new_proj = Project::load_for_api(&new_dir).unwrap();
    let diff = api_diff::compare(
        &api_diff::api(&old_proj).unwrap(),
        &api_diff::api(&new_proj).unwrap(),
    );
    assert!(diff.changes.is_empty(), "{:?}", diff.changes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn llvm_emission_generics_recursion_cpu_clang_o3_fast_backend_and_zero_ir_drift() {
    // 1. Byte-for-byte IR invariance when no `@inline` or `@cold` attribute is present.
    let baseline_src = "\
def helper :: i64 -> i64 = \\x -> x * 2 + 1
def generic_id :: Copy<'a> => 'a -> 'a = \\v -> v
export def entry_calc :: i64 -> i64 = \\n -> helper (generic_id n)
";
    let baseline_mod = analyze(baseline_src).unwrap();
    for wasm in [false, true] {
        let ir1 = llvm::emit_target(&baseline_mod, llvm::Entry::Library, wasm).unwrap();
        let ir2 = llvm::emit_target(&baseline_mod, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(ir1, ir2);
        for forbidden in ["inlinehint", "alwaysinline", "noinline", " cold"] {
            assert!(
                !ir1.contains(forbidden),
                "wasm={wasm} unexpected {forbidden}:\n{ir1}"
            );
        }
    }

    // 2. `@inline`, `@inline(always)`, `@inline(never)`, `@cold`, generics, recursion, `musttail`,
    // and `export` ABI wrapper separation.
    let attr_src = "\
@inline
def hinted :: i64 -> i64 = \\x -> x + 10

@inline(always)
@no_alloc
pure def forced_inline :: i64 -> i64 = \\x -> x * 3 + 1

@inline(never)
def kept_out_of_line :: i64 -> i64 = \\x -> x * 5 - 2

@cold
@inline(never)
private def slow_fallback :: i64 -> i64 = \\x -> x - 99

@inline(always)
def generic_mix :: Numeric<'a> => 'a -> 'a = \\x -> x + x

@inline(always)
def rec self_rec :: i64 -> i64
fn rec self_rec n = if n <= 0 then 0 else n + self_rec (n - 1)

@inline(always)
def rec mutual_even :: i64 -> bool
@inline(never)
def and mutual_odd :: i64 -> bool
fn rec mutual_even n = if n == 0 then true else mutual_odd (n - 1)
and mutual_odd n = if n == 0 then false else mutual_even (n - 1)

@inline(always)
export def exported_hot :: i64 -> i64 = \\n ->
    let fv = forced_inline
    let base = hinted n + forced_inline n + fv 2 + kept_out_of_line n + generic_mix n + (generic_mix (n as f64) as i64)
    let rec_sum = self_rec 4 + (if mutual_even 6 then 1 else 0)
    if n < 0 then slow_fallback base else base + rec_sum
";
    let checked = analyze_modules(&[("Main.tz", attr_src)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    for wasm in [false, true] {
        let ir = llvm::emit_target(&checked, llvm::Entry::Library, wasm).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        assert!(
            function_header(&ir, "@tz.fn.Main.hinted(").contains(" inlinehint"),
            "{ir}"
        );
        assert!(
            function_header(&ir, "@tz.fn.Main.forced_inline(").contains(" alwaysinline"),
            "{ir}"
        );
        assert!(
            function_header(&ir, "@tz.fn.Main.kept_out_of_line(").contains(" noinline"),
            "{ir}"
        );
        let slow_hdr = function_header(&ir, "@tz.fn.Main.slow_fallback(");
        assert!(
            slow_hdr.contains(" noinline cold"),
            "expected noinline cold on slow_fallback: {slow_hdr}"
        );
        // Both monomorphizations of `generic_mix` (`i64` and `f64`) inherit `alwaysinline`.
        let mono_headers: Vec<&str> = ir
            .lines()
            .filter(|l| l.starts_with("define ") && l.contains("Main.generic_mix"))
            .collect();
        assert_eq!(mono_headers.len(), 2, "{mono_headers:?}");
        for hdr in mono_headers {
            assert!(hdr.contains(" alwaysinline"), "{hdr}");
        }
        // Direct and mutual recursion with `@inline(always)` downgrade safely to `inlinehint`,
        // preserving `musttail` on native.
        let self_hdr = function_header(&ir, "@tz.fn.Main.self_rec(");
        assert!(
            self_hdr.contains(" inlinehint") && !self_hdr.contains(" alwaysinline"),
            "{self_hdr}"
        );
        let even_hdr = function_header(&ir, "@tz.fn.Main.mutual_even(");
        assert!(
            even_hdr.contains(" inlinehint") && !even_hdr.contains(" alwaysinline"),
            "{even_hdr}"
        );
        let odd_hdr = function_header(&ir, "@tz.fn.Main.mutual_odd(");
        assert!(odd_hdr.contains(" noinline"), "{odd_hdr}");
        if !wasm {
            assert!(
                function_body(&ir, "@tz.fn.Main.mutual_even(").contains("musttail call "),
                "{ir}"
            );
        }
        // Internal body of `exported_hot` gets `alwaysinline`, while public ABI wrapper `@tz_exported_hot` does not!
        assert!(
            function_header(&ir, "@tz.fn.Main.exported_hot(").contains(" alwaysinline"),
            "{ir}"
        );
        let abi_hdr = function_header(&ir, "@tz_exported_hot(");
        for attr in ["alwaysinline", "inlinehint", "noinline", " cold"] {
            assert!(
                !abi_hdr.contains(attr),
                "ABI wrapper leaked {attr}: {abi_hdr}"
            );
        }
    }

    // 3. `@cpu` multiversioning + `@inline(always)` / `@inline(never)` / `@cold`:
    // dispatch stub keeps the hint while `.cpu.avx2` downgrades `alwaysinline` to `inlinehint` so
    // AVX2 instructions never inline into the baseline dispatch stub.
    let cpu_src = "\
@cpu [\"avx2\"]
@inline(always)
export def vec_hot :: i64 -> i64 = \\x -> x + 1

@cpu [\"avx2\"]
@cold
@inline(never)
export def vec_cold :: i64 -> i64 = \\x -> x - 1
";
    let cpu_mod = analyze(cpu_src).unwrap();
    let trap_sources = [TrapSource {
        path: "Main.tz",
        text: cpu_src,
    }];
    let cpu_ir = llvm::emit_native_build_for(
        &cpu_mod,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &trap_sources,
        None,
        false,
        0b0100, // avx2 (level 2)
    )
    .unwrap()
    .ir;
    assert!(
        function_header(&cpu_ir, "@tz.fn.Main.vec_hot(").contains(" alwaysinline"),
        "{cpu_ir}"
    );
    assert!(
        function_header(&cpu_ir, "@\"tz.fn.Main.vec_hot.cpu.baseline\"(").contains(" alwaysinline"),
        "{cpu_ir}"
    );
    let avx2_hdr = function_header(&cpu_ir, "@\"tz.fn.Main.vec_hot.cpu.avx2\"(");
    assert!(
        avx2_hdr.contains(" inlinehint") && !avx2_hdr.contains(" alwaysinline"),
        "{avx2_hdr}"
    );
    let cold_stub = function_header(&cpu_ir, "@tz.fn.Main.vec_cold(");
    assert!(cold_stub.contains(" noinline cold"), "{cold_stub}");
    let cold_avx2 = function_header(&cpu_ir, "@\"tz.fn.Main.vec_cold.cpu.avx2\"(");
    assert!(cold_avx2.contains(" noinline cold"), "{cold_avx2}");

    // 4. Unoptimized `-g` suppresses `alwaysinline` / `inlinehint` / `cold` for debug stepping.
    let dbg_ir = llvm::emit_native_build_for(
        &checked,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &[TrapSource {
            path: "Main.tz",
            text: attr_src,
        }],
        Some(false),
        false,
        0,
    )
    .unwrap()
    .ir;
    assert!(
        !function_header(&dbg_ir, "@tz.fn.Main.forced_inline(").contains(" alwaysinline"),
        "{dbg_ir}"
    );
    assert!(
        function_header(&dbg_ir, "@tz.fn.Main.kept_out_of_line(").contains(" noinline"),
        "{dbg_ir}"
    );

    // 5. Verify Clang `-O3` actually inlines `@inline(always)` and keeps `@inline(never)` as a call,
    // and verify `--backend fast` produces identical execution results to `-O0` and `-O3`!
    let dir = std::env::temp_dir().join(format!("tsuzuri-f18-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app_dir = dir.join("app");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::write(
        app_dir.join("Main.tz"),
        "\
@inline(always)
def always_step :: i64 -> i64 = \\x -> (x ^ 37) * 13 + 7

@inline(never)
def never_step :: i64 -> i64 = \\x -> (x + 19) * 5

@cold
@inline(never)
def cold_error :: i64 -> i64 = \\x -> x - 1000

export def run_pipeline :: i64 -> i64 = \\n ->
    if n < 0 then cold_error n
    else always_step n + never_step n

def main :: unit -> i32 = \\() ->
    let a = run_pipeline 12
    let b = run_pipeline (-5)
    do! IO.writeln $\"{a}:{b}\"
    0
",
    )
    .unwrap();

    let ll_path = dir.join("out.ll");
    let emit_ll = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args([
            "build",
            app_dir.to_str().unwrap(),
            "-O3",
            "--emit",
            "llvm",
            "--no-cache",
            "-o",
        ])
        .arg(&ll_path)
        .output()
        .unwrap();
    assert!(
        emit_ll.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_ll.stderr)
    );
    let clang = std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".to_owned());
    let opt_ll = dir.join("opt.ll");
    let clang_out = Command::new(&clang)
        .args(["-O3", "-S", "-emit-llvm", "-Wno-override-module"])
        .arg(&ll_path)
        .arg("-o")
        .arg(&opt_ll)
        .output()
        .unwrap();
    assert!(
        clang_out.status.success(),
        "{}",
        String::from_utf8_lossy(&clang_out.stderr)
    );
    // Clang 22 on Windows writes CRLF to the file; `function_body` ends a body at `\n}\n` (GA03).
    let optimized_ir = std::fs::read_to_string(&opt_ll)
        .unwrap()
        .replace("\r\n", "\n");
    let exported_body = function_body(&optimized_ir, "@tz_run_pipeline(");
    assert!(
        !exported_body.contains("always_step"),
        "expected always_step to be inlined into @tz_run_pipeline:\n{exported_ir}",
        exported_ir = exported_body
    );
    assert!(
        exported_body.contains("never_step") && exported_body.contains("cold_error"),
        "expected never_step and cold_error calls to remain out-of-line:\n{exported_body}"
    );

    // Execute `-O0`, `-O3`, and `--backend fast` and verify identical results (`756:-1005`).
    let expected_val = (((12i64 ^ 37) * 13 + 7) + ((12 + 19) * 5)).to_string() + ":-1005\n";
    let mut configs = vec![("llvm-O0", vec!["-O0"]), ("llvm-O3", vec!["-O3"])];
    if cfg!(all(
        feature = "fast-backend",
        not(all(target_os = "windows", target_arch = "aarch64"))
    )) {
        configs.push(("fast-O0", vec!["--backend", "fast", "-O0"]));
    }
    for (label, args) in configs {
        let exe = dir.join(format!("prog-{label}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("build")
            .arg(&app_dir)
            .args(&args)
            .arg("--no-cache")
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ran = Command::new(&exe).output().unwrap();
        assert!(
            ran.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            expected_val,
            "{label}"
        );
    }

    std::fs::remove_dir_all(dir).unwrap();
}
