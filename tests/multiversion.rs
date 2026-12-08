use std::process::Command;

use tsuzuri::{analyze, llvm, trap::TrapSource};

const X86: u8 = 0b1110;
const ARM: u8 = 0b11_0000;

const DOT: &str = "@cpu [\"avx2\", \"sse4.2\", \"avx512\", \"sve\"]
export def dot :: ref [f64] -> ref [f64] -> f64
fn dot left right =
    let mut total: f64x4 = Simd.splat 0.0
    let mut index = 0
    while index + 4 <= left.length do
        let first: f64x4 = Simd.load left index
        let second: f64x4 = Simd.load right index
        total = total + first * second
        index = index + 4
    let mut sum = Simd.sum_lanes total
    while index < left.length do
        sum = sum + left[index] * right[index]
        index = index + 1
    sum
";

fn options(entry: llvm::Entry) -> llvm::EmitOptions {
    llvm::EmitOptions {
        entry,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    }
}

fn sources(source: &str) -> Vec<TrapSource<'_>> {
    std::iter::once(TrapSource {
        path: "Main.tz",
        text: source,
    })
    .chain(
        tsuzuri::stdlib::SOURCES
            .iter()
            .map(|(path, text)| TrapSource { path, text }),
    )
    .collect()
}

fn build(source: &str, debug: Option<bool>, trap_info: bool, levels: u8) -> String {
    build_entry(source, llvm::Entry::Library, debug, trap_info, levels)
}

fn build_entry(
    source: &str,
    entry: llvm::Entry,
    debug: Option<bool>,
    trap_info: bool,
    levels: u8,
) -> String {
    let module = analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
    llvm::emit_native_build_for(
        &module,
        options(entry),
        &sources(source),
        debug,
        trap_info,
        levels,
    )
    .unwrap()
    .ir
}

/// The definition of `name` in `ir`, from its define line through its closing brace.
fn definition<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .match_indices("define ")
        .map(|(at, _)| at)
        .find(|&at| {
            ir[at..]
                .lines()
                .next()
                .is_some_and(|line| line.contains(&format!(" {name}(")))
        })
        .unwrap_or_else(|| panic!("{name} is not defined"));
    let end = start + ir[start..].find("\n}\n").unwrap() + 3;
    &ir[start..end]
}

#[test]
fn cpu_functions_get_a_version_per_detected_level_and_a_stub() {
    let ir = build(DOT, None, false, X86);
    let stub = definition(&ir, "@tz.fn.Main.dot");
    assert!(
        stub.contains("call i32 @tsuzuri_cpu_pick(i64 14)"),
        "{stub}"
    );
    for level in ["sse4.2", "avx2", "avx512"] {
        assert!(stub.contains(&format!(
            "tail call fastcc double @\"tz.fn.Main.dot.cpu.{level}\"("
        )));
    }
    assert!(stub.contains("tail call fastcc double @\"tz.fn.Main.dot.cpu.baseline\"("));
    assert!(ir.contains("@\"tz.fn.Main.dot.cpu\" = internal global i32 -1"));
    let sse42 = definition(&ir, "@\"tz.fn.Main.dot.cpu.sse4.2\"");
    assert!(
        sse42
            .lines()
            .next()
            .unwrap()
            .ends_with("nounwind \"target-features\"=\"+sse4.2,+popcnt\" {")
    );
    let avx2 = definition(&ir, "@\"tz.fn.Main.dot.cpu.avx2\"");
    const AVX2_FEATURES: &str = "+sse4.2,+popcnt,+avx,+avx2,+fma,+bmi,+bmi2,+lzcnt";
    const AVX512_FEATURES: &str = "+sse4.2,+popcnt,+avx,+avx2,+fma,+bmi,+bmi2,+lzcnt,+avx512f,+avx512bw,+avx512cd,+avx512dq,+avx512vl";
    assert!(avx2.lines().next().unwrap().ends_with(&format!(
        "nounwind \"target-features\"=\"{AVX2_FEATURES}\" {{"
    )));
    let avx512 = definition(&ir, "@\"tz.fn.Main.dot.cpu.avx512\"");
    assert!(avx512.lines().next().unwrap().ends_with(&format!(
        "nounwind \"target-features\"=\"{AVX512_FEATURES}\" {{"
    )));
    // The builtins that pass `<4 x double>` run with the same instruction set.
    assert!(avx2.contains(".cpu.avx2\"(%tz.array"), "{avx2}");
    assert!(ir.lines().any(|line| {
        line.starts_with("define internal fastcc <4 x double> @\"tz.fn.$builtin.Simd.load.")
            && line.contains(".cpu.avx2\"(")
            && line.ends_with(&format!("\"target-features\"=\"{AVX2_FEATURES}\" {{"))
    }));
    assert!(!ir.contains("cpu.sve") && !ir.contains("tz-cpu"));
    assert_eq!(
        ir.lines()
            .filter(|line| *line == "declare i32 @tsuzuri_cpu_pick(i64)")
            .count(),
        1
    );
    assert_eq!(ir, build(DOT, None, false, X86));

    let arm = build(DOT, None, false, ARM);
    assert!(arm.contains("call i32 @tsuzuri_cpu_pick(i64 16)"));
    assert!(
        arm.contains("@\"tz.fn.Main.dot.cpu.sve\"(")
            && arm.contains("\"target-features\"=\"+sve\"")
    );
    assert!(!arm.contains("avx") && !arm.contains("tz-cpu"));

    // Without a detected level the function stays as it is.
    let portable = build(DOT, None, false, 0);
    assert!(
        !portable.contains("tsuzuri_cpu_pick")
            && !portable.contains(".cpu.")
            && !portable.contains("tz-cpu")
    );
    assert!(portable.contains("define internal fastcc double @tz.fn.Main.dot("));
    let module = analyze(DOT).unwrap();
    for wasm in [false, true] {
        assert!(
            !llvm::emit_target(&module, llvm::Entry::Library, wasm)
                .unwrap()
                .contains("tz-cpu")
        );
    }
}

#[test]
fn scalar_return_facts_do_not_become_ret_instruction_attributes() {
    let source = "@cpu [\"avx2\"]\nexport def next :: i64 -> i64 = \\value -> value + 1";
    let ir = build(source, None, false, X86);
    let stub = definition(&ir, "@tz.fn.Main.next");
    assert!(stub.starts_with("define internal fastcc noundef i64 "));
    assert!(stub.contains("tail call fastcc noundef i64 "));
    assert!(stub.contains("ret i64 %tz.result"));
    assert!(!stub.contains("ret noundef ") && !stub.contains("ret fastcc "));
}

#[test]
fn cpu_versions_drop_debug_information_and_keep_trap_sites() {
    let source = "@cpu [\"avx2\"]\nexport def scale :: i64 -> i64\nfn scale value =\n    let wide: i32x8 = Simd.splat (value as i32)\n    let doubled = wide + wide\n    (Simd.sum_lanes doubled) as i64 + value / (value - 3)\n";
    let ir = build(source, Some(false), true, X86);
    let portable = definition(&ir, "@\"tz.fn.Main.scale.cpu.baseline\"");
    let subprogram = |text: &str| {
        let define = text.lines().next().unwrap();
        define[define.find(" !dbg !").unwrap()..].to_owned()
    };
    let avx2 = definition(&ir, "@\"tz.fn.Main.scale.cpu.avx2\"");
    assert!(
        !avx2.contains("!dbg") && !avx2.contains("llvm.dbg."),
        "{avx2}"
    );
    // PR22 lowers the 256-bit integer `Simd.sum_lanes` (versioned with `scale`) to an intrinsic call,
    // which is not an ABI boundary for the `@cpu` versions.
    assert!(
        ir.contains("call i32 @llvm.vector.reduce.add.v8i32("),
        "{ir}"
    );
    // The stub has a subprogram of its own and locates its calls in it.
    let stub = definition(&ir, "@tz.fn.Main.scale");
    assert_ne!(subprogram(stub), subprogram(portable));
    assert!(
        stub.lines()
            .filter(|line| line.contains("call "))
            .all(|line| line.contains(", !dbg !"))
    );
    // Both versions report the division by zero at the same sites.
    let reports = |text: &str| {
        text.lines()
            .filter_map(|line| line.trim().strip_prefix("call void @tz.trap.report("))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(!reports(avx2).is_empty());
    assert_eq!(reports(portable), reports(avx2));
}

/// Compiles `ir` for `target` and returns the assembly. LLVM must keep the debug information.
fn assembly(ir: &str, target: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-multiversion-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("module.ll");
    std::fs::write(&path, ir).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let output = Command::new(clang)
        .args([
            "-Wno-override-module",
            "-O2",
            "-S",
            "-o",
            "-",
            "-target",
            target,
        ])
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    assert!(!errors.contains("invalid debug info"), "{errors}");
    String::from_utf8(output.stdout).unwrap()
}

/// The assembly of the function labelled `name`.
fn function_assembly<'a>(assembly: &'a str, name: &str) -> &'a str {
    let begin = assembly
        .match_indices(&format!("\n{name}:"))
        .map(|(at, _)| at + 1)
        .next()
        .unwrap_or_else(|| panic!("{name} has no label"));
    let end = assembly[begin..]
        .find(".cfi_endproc")
        .map_or(assembly.len(), |end| begin + end);
    &assembly[begin..end]
}

#[test]
fn cpu_versions_compile_for_their_instruction_sets() {
    let x86 = assembly(&build(DOT, None, false, X86), "x86_64-unknown-linux-gnu");
    assert!(function_assembly(&x86, "tz.fn.Main.dot.cpu.avx2").contains("ymm"));
    assert!(function_assembly(&x86, "tz.fn.Main.dot.cpu.avx512").contains("mm"));
    assert!(function_assembly(&x86, "tz.fn.Main.dot.cpu.sse4.2").contains("xmm"));
    // The export inlines the stub and the portable version, which use no AVX register.
    assert!(!function_assembly(&x86, "tz_dot").contains("ymm"));
    let arm = assembly(&build(DOT, None, false, ARM), "aarch64-unknown-linux-gnu");
    assert!(arm.contains("\ntz.fn.Main.dot.cpu.sve:"));
    // A program with debug information and trap sites keeps both through the versions.
    let program = format!(
        "{}\nlet values = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]\n(dot (ref values) (ref values)) as i64\n",
        DOT.replace("export def", "def")
    );
    for (levels, target) in [
        (X86, "x86_64-unknown-linux-gnu"),
        (ARM, "aarch64-unknown-linux-gnu"),
    ] {
        let ir = build_entry(&program, llvm::Entry::Console, Some(true), true, levels);
        assert!(ir.contains("call i32 @tsuzuri_cpu_pick("));
        assert!(assembly(&ir, target).contains(".debug_info"));
    }
}

#[test]
fn x86_64_v3_bitops_and_windows_x64_multiversioning() {
    use tsuzuri::target::{Platform, PlatformScope, Triple};
    // F21: `@cpu ["avx2"]` / `["avx512"]` carry BMI1/BMI2/LZCNT/POPCNT on both Linux x64 and
    // Windows x64, lowering bit-mask/variable-shift/bit-count and 256-bit SIMD to single hardware
    // instructions while baseline remains pure SSE2.
    let source = "\
@cpu [\"sse4.2\", \"avx2\", \"avx512\"]
export def bit_mix :: i64u -> i64u -> ref [i32] -> ref [i32] -> i64u
fn bit_mix bitbuf n xs ys =
    let bits = n & 63i64u
    let masked = bitbuf & ((1i64u <<< bits) - 1i64u)
    let shifted = bitbuf >>> bits
    let tz = (Int.trailing_zeros bitbuf) as i64u
    let lz = (Int.leading_zeros bitbuf) as i64u
    let pop = (Int.count_ones bitbuf) as i64u
    let a: i32x8 = Simd.load xs 0
    let b: i32x8 = Simd.load ys 0
    let lane_sum = (Simd.sum_lanes (a + b)) as i64u
    masked + shifted + tz + lz + pop + lane_sum
";
    let module = analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
    for (triple, clang_target) in [
        (Triple::X86_64LinuxGnu, "x86_64-unknown-linux-gnu"),
        (Triple::X86_64WindowsMsvc, "x86_64-pc-windows-msvc"),
    ] {
        let ir = {
            let _scope = PlatformScope::enter(Platform::new(Some(triple)));
            llvm::emit_native_build(
                &module,
                options(llvm::Entry::Library),
                &sources(source),
                None,
                false,
            )
            .unwrap()
            .ir
        };
        assert!(
            ir.contains("call i32 @tsuzuri_cpu_pick(i64 14)"),
            "{}: missing dispatch stub\n{ir}",
            triple.name()
        );
        let asm = assembly(&ir, clang_target);
        let slice_fn = |name: &str| -> &str {
            let begin = asm
                .find(&format!("\n{name}:"))
                .or_else(|| asm.find(&format!("\n\"{name}\":")))
                .map(|at| at + 1)
                .unwrap_or_else(|| panic!("{}: {name} has no label\n{asm}", triple.name()));
            let end = asm[begin..]
                .find("# -- End function")
                .map_or(asm.len(), |off| begin + off);
            &asm[begin..end]
        };
        for level in ["avx2", "avx512"] {
            let body = slice_fn(&format!("tz.fn.Main.bit_mix.cpu.{level}"));
            for mnemonic in ["bzhi", "shrx", "tzcnt", "lzcnt", "popcnt", "vpaddd"] {
                assert!(
                    body.contains(mnemonic),
                    "{} {level} expected {mnemonic}:\n{body}",
                    triple.name()
                );
            }
        }
        let sse42 = slice_fn("tz.fn.Main.bit_mix.cpu.sse4.2");
        assert!(
            sse42.contains("popcnt"),
            "{} sse4.2:\n{sse42}",
            triple.name()
        );
        for forbidden in ["bzhi", "shrx", "vpaddd"] {
            assert!(
                !sse42.contains(forbidden),
                "{} sse4.2 must not use {forbidden}:\n{sse42}",
                triple.name()
            );
        }
        let baseline = slice_fn("tz_bit_mix");
        for forbidden in ["bzhi", "shrx", "tzcnt", "lzcnt", "popcnt", "vpaddd"] {
            assert!(
                !baseline.contains(forbidden),
                "{} baseline must not use {forbidden}:\n{baseline}",
                triple.name()
            );
        }
    }
}

#[test]
fn x86_64_fma_uses_hardware_in_avx2_avx512_and_native_fma_while_baseline_stays_soft() {
    use tsuzuri::target::{NativeFmaScope, Platform, PlatformScope, Triple};
    let source = "\
def step64 :: f64 -> f64 -> f64 -> f64
fn step64 a b c = Math.fma a b c

@cpu [\"sse4.2\", \"avx2\", \"avx512\"]
export def madd :: f64 -> f64 -> f64 -> f32 -> f32 -> f32 -> f64
fn madd a b c x y z = (step64 a b c) + ((Math.fma x y z) as f64)
";
    let x86_platform = Platform::new(Some(Triple::X86_64LinuxGnu));
    let generic_ir = {
        let _scope = PlatformScope::enter(x86_platform);
        build(source, None, false, X86)
    };
    let baseline = definition(&generic_ir, "@\"tz.fn.Main.madd.cpu.baseline\"");
    let sse42 = definition(&generic_ir, "@\"tz.fn.Main.madd.cpu.sse4.2\"");
    let avx2 = definition(&generic_ir, "@\"tz.fn.Main.madd.cpu.avx2\"");
    let avx512 = definition(&generic_ir, "@\"tz.fn.Main.madd.cpu.avx512\"");
    assert!(!baseline.contains(".cpu.avx2") && !sse42.contains(".cpu.avx2"));
    assert!(avx2.contains("step64.cpu.avx2"), "{avx2}");
    assert!(avx512.contains("step64.cpu.avx512"), "{avx512}");
    assert!(generic_ir.contains("call double @llvm.fma.f64("));
    assert!(generic_ir.contains("call float @llvm.fma.f32("));
    assert!(generic_ir.contains("call void @tz_soft_fma("));

    let x86_asm = assembly(&generic_ir, "x86_64-unknown-linux-gnu");
    let slice_fn = |name: &str| -> &str {
        let begin = x86_asm
            .find(&format!("\n{name}:"))
            .map(|at| at + 1)
            .unwrap_or_else(|| panic!("{name} has no label"));
        let end = x86_asm[begin..]
            .find("# -- End function")
            .map_or(x86_asm.len(), |off| begin + off);
        &x86_asm[begin..end]
    };
    for level in ["avx2", "avx512"] {
        let fn_asm = slice_fn(&format!("tz.fn.Main.madd.cpu.{level}"));
        assert!(
            fn_asm.contains("vfmadd213sd") && fn_asm.contains("vfmadd213ss"),
            "{level}:\n{fn_asm}"
        );
        assert!(!fn_asm.contains("tz_soft_fma"), "{level}:\n{fn_asm}");
        assert!(!fn_asm.contains("callq\tfma"), "{level}:\n{fn_asm}");
    }
    let sse42_asm = slice_fn("tz.fn.Main.madd.cpu.sse4.2");
    assert!(!sse42_asm.contains("vfmadd"), "sse4.2:\n{sse42_asm}");
    assert!(sse42_asm.contains("tz_soft_fma"), "sse4.2:\n{sse42_asm}");
    let stub_asm = slice_fn("tz_madd");
    assert!(!stub_asm.contains("vfmadd"), "tz_madd:\n{stub_asm}");

    // Trap-instrumented builds (`--trap-info`, `tsuzuri test --doc`) append a 4th `, i32 %tz.context`
    // argument to `@tz.builtin.Math.fma.*`; rewriting to `@llvm.fma.*` must strip it cleanly.
    let trap_ir = {
        let _scope = PlatformScope::enter(x86_platform);
        build(source, None, true, X86)
    };
    assert!(
        !trap_ir
            .lines()
            .any(|line| line.contains("@llvm.fma.") && line.contains("i32 ")),
        "intrinsic call must not retain trap-context argument:\n{trap_ir}"
    );
    let trap_asm = assembly(&trap_ir, "x86_64-unknown-linux-gnu");
    assert!(trap_asm.contains("vfmadd213sd") && trap_asm.contains("vfmadd213ss"));

    let plain_source =
        "export def fma64 :: f64 -> f64 -> f64 -> f64\nfn fma64 a b c = Math.fma a b c\n";
    let native_fma_ir = {
        let _scope = PlatformScope::enter(x86_platform);
        let _fma = NativeFmaScope::enter(true);
        build(plain_source, None, false, 0)
    };
    assert!(native_fma_ir.contains("call double @llvm.fma.f64("));
    assert!(!native_fma_ir.contains("@tz_soft_fma"));
    assert!(llvm::duplicate_declarations(&generic_ir).is_empty());
    assert!(llvm::duplicate_declarations(&native_fma_ir).is_empty());

    // An AVX2-cloned scalar FMA helper that calls a wide-vector helper must also clone the
    // wide-vector callee for AVX2 (and reject indirect wide-vector calls from that helper).
    let mixed_source = "\
def wide_sum :: f64x4 -> f64
fn wide_sum v = Simd.sum_lanes v

def fma_and_wide :: f64 -> f64 -> f64 -> f64
fn fma_and_wide a b c =
    let s = Math.fma a b c
    let v: f64x4 = Simd.splat s
    wide_sum v

@cpu [\"sse4.2\", \"avx2\"]
export def run_mixed :: f64 -> f64 -> f64 -> f64
fn run_mixed a b c = fma_and_wide a b c
";
    let mixed_ir = {
        let _scope = PlatformScope::enter(x86_platform);
        build(mixed_source, None, false, X86)
    };
    let helper_avx2 = definition(&mixed_ir, "@\"tz.fn.Main.fma_and_wide.cpu.avx2\"");
    assert!(
        helper_avx2.contains("wide_sum.cpu.avx2"),
        "AVX2 FMA helper must call the AVX2 wide-vector clone:\n{helper_avx2}"
    );
    assert!(
        !mixed_ir.contains("@\"tz.fn.Main.wide_sum.cpu.sse4.2\""),
        "sse4.2 does not clone fma_and_wide or wide_sum:\n{mixed_ir}"
    );

    let indirect_wide_via_fma = "\
def apply_wide :: (f64x4 -> f64) -> f64 -> f64
fn apply_wide f x =
    let s = Math.fma x x x
    let v: f64x4 = Simd.splat s
    f v

@cpu [\"avx2\"]
def bad_root :: (f64x4 -> f64) -> f64 -> f64
fn bad_root f x = apply_wide f x
0
";
    let module = analyze(indirect_wide_via_fma).unwrap();
    let err = {
        let _scope = PlatformScope::enter(x86_platform);
        llvm::emit_native_build_for(
            &module,
            options(llvm::Entry::Console),
            &sources(indirect_wide_via_fma),
            None,
            false,
            X86,
        )
        .unwrap_err()
    };
    assert_eq!(err.code, "E1005", "{err:?}");
}

#[test]
fn cpu_attributes_are_validated() {
    for (source, code) in [
        ("@cpu [\"avx3\"]\ndef f :: i64 -> i64\nfn f x = x", "E0002"),
        (
            "@cpu [\"avx2\", \"avx2\"]\ndef f :: i64 -> i64\nfn f x = x",
            "E0002",
        ),
        ("@cpu []\ndef f :: i64 -> i64\nfn f x = x", "E0002"),
        ("@cpu [avx2]\ndef f :: i64 -> i64\nfn f x = x", "E0002"),
        ("@cpu [\"avx2\"]\nrecord P { x: i64 }\n0", "E0002"),
        ("@cpu [\"avx2\"]\nfn f (x: i64) -> i64 { x }\n0", "E0002"),
        (
            "@cpu [\"avx2\"]\ndef f :: i32x8 -> i32\nfn f vector = Simd.sum_lanes vector",
            "E1005",
        ),
        (
            "record Wide { lanes: f64x4 }\n@cpu [\"avx2\"]\ndef f :: i64 -> Wide\nfn f x = Wide { lanes: Simd.splat (x as f64) }",
            "E1005",
        ),
        (
            "@cpu [\"avx2\"]\ndef same :: 'a -> 'a\nfn same x = x\nlet value: i32x8 = same (Simd.splat 1i32)\nSimd.sum_lanes value",
            "E1005",
        ),
        (
            "@cpu [\"avx2\"]\ndef apply :: (i32x8 -> i32x8) -> i32 -> i32\nfn apply f x = Simd.sum_lanes (f (Simd.splat x))",
            "E1005",
        ),
    ] {
        match analyze(source) {
            Ok(_) => panic!("accepted:\n{source}"),
            Err(error) => assert_eq!(error.code, code, "{source}\n{error:?}"),
        }
    }
    // A function value that passes 128-bit vectors, a generic function, and an exported
    // function with a private signature are fine.
    for source in [
        "@cpu [\"avx2\"]\ndef apply :: (i32x4 -> i32x4) -> i32 -> i32\nfn apply f x = Simd.sum_lanes (f (Simd.splat x))",
        "@cpu [\"sse4.2\", \"sve2\"]\ndef same :: 'a -> 'a\nfn same x = x\nsame 1",
        "/// Doubles.\n@cpu [\"avx2\"]\nprivate def twice :: i64 -> i64\nfn twice x = x * 2\ntwice 21",
    ] {
        analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    }
}
