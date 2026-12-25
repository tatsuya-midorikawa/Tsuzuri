use tsuzuri::{analyze, llvm};

fn options(wasm: bool) -> llvm::EmitOptions {
    llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm,
        debug_output: false,
        runtime_objects: true,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    }
}

#[test]
fn object_runtime_emission_is_deterministic_and_preserves_intrinsic_wrappers() {
    let module = analyze(
        "export def value :: f64 -> f64 = \\x -> Math.sin x + Math.sqrt x\n\
        export def shown :: i64 = (str 4.5).length\n",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_with_options(&module, options(wasm)).unwrap();
        assert_eq!(ir, llvm::emit_with_options(&module, options(wasm)).unwrap());
        assert!(ir.contains("declare hidden i32 @tsuzuri_soft_format("));
        assert!(ir.contains("declare hidden double @tsuzuri_math_sin_f64("));
        assert!(ir.contains("define internal noundef double @tsuzuri_math_sqrt_f64("));
        assert!(!ir.contains("define weak hidden i32 @tsuzuri_soft_format("));
        assert!(!ir.contains("define internal double @tsuzuri_math_sin_f64("));
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        let embedded = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(embedded.contains("define weak hidden i32 @tsuzuri_soft_format("));
        assert!(embedded.contains("define internal double @tsuzuri_math_sin_f64("));
    }
}

#[test]
fn integer_text_needs_no_numeric_runtime_object() {
    // The integer formatter is part of the module, so the numeric object is not declared at all.
    let module = analyze("export def shown :: i64 = (str 42).length\n").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_with_options(&module, options(wasm)).unwrap();
        assert!(ir.contains("define internal i32 @tz.integer.format("));
        assert!(!ir.contains("@tsuzuri_soft_"), "{ir}");
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }
}

#[test]
fn integer_runtime_never_divides_an_i128() {
    // The integer formatter and parser work on 32-bit digits with 64-bit operations so that showing or parsing an
    // integer never calls a 128-bit division helper (`__udivti3` and its relatives).
    let source = include_str!("../src/runtime/integer.ll");
    for instruction in ["udiv i128", "urem i128", "sdiv i128", "srem i128"] {
        assert!(
            !source.contains(instruction),
            "integer.ll has `{instruction}`"
        );
    }
}

#[test]
fn object_runtimes_reject_trap_instrumentation() {
    let module = analyze("export def value :: i64 = 42\n").unwrap();
    let error = llvm::emit_with_trap_info(&module, options(false), &[]).unwrap_err();
    assert_eq!(error.code, "E2000");
    assert!(error.message.contains("external runtime objects"));
}

#[test]
fn literal_runtime_names_do_not_select_runtime_modules() {
    let module =
        analyze("export def message :: string = \"@tsuzuri_soft_op( @tsuzuri_math_sin_f64( @tz.rec.fake\"\n")
            .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_with_options(&module, options(wasm)).unwrap();
        assert!(!ir.contains("declare hidden i32 @tsuzuri_soft_format("));
        assert!(!ir.contains("declare hidden double @tsuzuri_math_sin_f64("));
        assert!(!ir.contains("define internal ptr @tz.rec."));
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }
}

#[test]
fn pb48_embedded_partition_keeps_full_numeric_for_object_emit_and_partitions_standalone() {
    use std::fs;
    use std::process::Command;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("pb48-prebuilt-rs-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts $\"{3.25:.6f}\"\n    0\n",
    )
    .unwrap();
    // `--emit llvm` is not a standalone executable/WASM (D5): embeds full numeric.ll.
    let llvm_out = dir.join("out.ll");
    let res = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O0", "--emit", "llvm", "--no-kg", "-o"])
        .arg(&llvm_out)
        .arg(&proj)
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    let ir = fs::read_to_string(&llvm_out).unwrap();
    let defines = |sym: &str| {
        let direct = format!(" @{sym}(");
        let coff = format!(" @tz.weak.{sym}(");
        ir.lines().any(|line| {
            line.starts_with("define ") && (line.contains(&direct) || line.contains(&coff))
        })
    };
    assert!(defines("tsuzuri_soft_format_fixed_small"));
    assert!(defines("tsuzuri_rat64_op"));
    fs::remove_dir_all(&dir).unwrap();
}
