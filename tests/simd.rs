use tsuzuri::{analyze, check::Type, llvm, numeric};

#[test]
fn simd_types_are_copy_values_but_not_public_abi() {
    for name in [
        "f16x8",
        "f32x4",
        "f64x2",
        "i32x4",
        "i64x2",
        "i16x8",
        "i8x16",
        "i32ux4",
        "i64ux2",
        "i16ux8",
        "i8ux16",
        "mask32x4",
        "mask64x2",
        "mask16x8",
        "mask8x16",
        "f16x16",
        "f32x8",
        "f64x4",
        "i32x8",
        "i64x4",
        "i16x16",
        "i8x32",
        "i32ux8",
        "i64ux4",
        "i16ux16",
        "i8ux32",
        "mask32x8",
        "mask64x4",
        "mask16x16",
        "mask8x32",
    ] {
        let ty = numeric::primitive(name).unwrap();
        assert!(matches!(ty, Type::Simd(_)));
        let source = format!("fn identity(value: {name}) -> {name} {{ value }}");
        let module = analyze(&source).unwrap();
        assert!(ty.is_copy(&module.types()));
        assert!(!ty.needs_drop(&module.types()));
        assert_eq!(ty.display(&module.types()), name);
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
        assert_eq!(
            analyze(&format!("export {source}")).unwrap_err().code,
            "E1008"
        );
    }
    for name in [
        "i8x8", "mask4x32", "f16x4", "f16x32", "f32x16", "f64x8", "i64x8", "i8x64", "mask8x8",
        "i32x08",
    ] {
        assert!(numeric::primitive(name).is_none(), "{name}");
    }
}

#[test]
fn simd_operations_use_vectors_masks_and_guarded_access() {
    for (name, scalar, literal) in [
        ("i32x4", "i32", "1i32"),
        ("f16x8", "f16", "1.0f16"),
        ("f16x16", "f16", "1.0f16"),
        ("f32x4", "f32", "1.0f32"),
        ("i8ux16", "ubyte", "1ubyte"),
        ("f64x2", "f64", "1.0"),
    ] {
        let source = format!(
            "fn add(left: {name}, right: {name}) -> {name} {{ left + right }}\nlet first: {name} = Simd.splat {literal}\nlet second = Simd.replace first 0 {literal}\nlet mask = Simd.eq first second\nassert (Simd.all mask)\nlet result = Simd.select mask (add first second) first\nlet lane: {scalar} = Simd.extract result 0\nlet total: {scalar} = Simd.sum_lanes result\n(lane, total)"
        );
        let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();
            assert!(
                ir.contains("insertelement")
                    && ir.contains("extractelement")
                    && ir.contains("select <")
            );
            assert!(!ir.contains("fadd fast") && !ir.contains("add nsw <"));
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap()
            );
        }
    }
    analyze("let data = [1i64, 2]\nlet value: i64x2 = Simd.load (&data) 0\nSimd.extract value 1")
        .unwrap();
    analyze(
        "let value: i32x4 = Simd.of_lanes4 1i32 2i32 3i32 4i32\nSimd.sum_lanes ((~value) <<< value)",
    )
    .unwrap();
    analyze("let mut data = [1i64, 2, 3]\nlet value: i64x2 = Simd.splat 4\nSimd.store (ref mut data[1..]) 0 value\ndata[2]")
        .unwrap();
    for source in [
        "let value: i32x4 = Simd.of_lanes2 1i32 2i32\nvalue",
        "let value: i32x4 = Simd.splat 1i32\nvalue / value",
        "let value: f32x4 = Simd.splat 1.0f32\nvalue == value",
        "let value: mask32x4 = Simd.splat true\nSimd.sum_lanes value",
        "let value: i8x32 = Simd.of_lanes16 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8 1i8\nvalue",
        "let mut data = [true, false]\nlet value: i32x4 = Simd.splat 1i32\nSimd.store (ref mut data) 0 (Simd.eq value value)\n0",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1005", "{source}");
    }
    for source in [
        "let data = [1i32, 2i32, 3i32, 4i32]\nlet value: i32x4 = Simd.splat 1i32\nSimd.store (ref data) 0 value\n0",
        "let mut data = [1i64, 2, 3, 4]\nlet value: i32x4 = Simd.splat 1i32\nSimd.store (ref mut data) 0 value\n0",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1003", "{source}");
    }
}

#[test]
fn wide_vectors_access_storage_at_most_16_byte_aligned() {
    let source = r"record Pair { tag: i64, lanes: i32x8 }
union Shape = Small of i32x4 | Wide of f64x4 | Empty
let bytes: i8x32 = Simd.of_lanes32 1i8 2i8 3i8 4i8 5i8 6i8 7i8 8i8 9i8 10i8 11i8 12i8 13i8 14i8 15i8 16i8 17i8 18i8 19i8 20i8 21i8 22i8 23i8 24i8 25i8 26i8 27i8 28i8 29i8 30i8 31i8 32i8
let source = [1i32, 2i32, 3i32, 4i32, 5i32, 6i32, 7i32, 8i32]
let values: i32x8 = Simd.load (ref source) 0
let mut out: [i32] = [0i32, 0i32, 0i32, 0i32, 0i32, 0i32, 0i32, 0i32, 0i32]
Simd.store (ref mut out[1..]) 0 (values + values)
let pairs = [Pair { tag: 1, lanes: values }]
let shapes = [Wide (Simd.splat 1.0), Small (Simd.splat 1i32), Empty]
let read = \() -> Simd.sum_lanes values
let singles: f32x8 = Simd.splat 0.5f32
let halves: i16ux16 = Simd.splat 1i16u
let longs: i64x4 = Simd.splat 2
let mask = Simd.gt bytes (Simd.splat 0i8)
assert (Simd.all mask && Simd.sum_lanes singles == 4.0f32 && Simd.sum_lanes halves == 16i16u)
(read ()) as i64 + pairs[0].tag + Simd.sum_lanes longs + shapes.length";
    let module = analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
    let wide = [
        "<32 x i8>",
        "<16 x i16>",
        "<8 x i32>",
        "<4 x i64>",
        "<8 x float>",
        "<4 x double>",
        "%tz.record.Main.Pair",
    ];
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for ty in wide.iter().chain(&["<32 x i1>"]) {
            assert!(ir.contains(ty), "{ty}");
        }
        let mut accesses = 0;
        for line in ir.lines().map(str::trim) {
            let accessed = wide.iter().any(|ty| {
                line.starts_with(&format!("store {ty} "))
                    || line.contains(&format!(" = load {ty}, "))
            });
            if accessed {
                accesses += 1;
                let alignment = line
                    .rsplit_once(", align ")
                    .and_then(|(_, suffix)| suffix.split(',').next()?.trim().parse::<u32>().ok());
                assert!(
                    alignment.is_some_and(|value| value.is_power_of_two() && value <= 16),
                    "{line}"
                );
            }
        }

        assert!(accesses > 4, "{accesses}");
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn utf16_vector_copies_preserve_code_unit_alignment() {
    let source = "export def widen :: ref utf8string -> string\nfn widen text = String.from_utf8 text\nexport def narrow :: ref string -> utf8string\nfn narrow text = Utf8String.of_str text";
    let module = analyze(source).unwrap();
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let ir = llvm::emit_with_options(&module, options).unwrap();
    assert!(ir.contains("load <16 x i16>, ptr %vp, align 2"));
    assert!(ir.contains("store <16 x i16> %units, ptr %destination, align 2"));
}

#[test]
fn f16_simd_lowers_cleanly_on_all_paths_and_matches_scalar_bits() {
    use std::process::Command;
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    let source = r#"
def same_f16 :: f16 -> f16 -> bool
fn same_f16 x y =
    if Math.is_nan x then
        Math.is_nan y && Math.signbit x == Math.signbit y
    else
        x == y && Math.signbit x == Math.signbit y

def run8 :: ref [f16] -> ref [f16] -> unit
fn run8 xs ys =
    let a: f16x8 = Simd.load xs 0
    let b: f16x8 = Simd.load ys 0
    let mut out_add = Array.init 8 (\_ -> 0.0f16)
    let mut out_sub = Array.init 8 (\_ -> 0.0f16)
    let mut out_mul = Array.init 8 (\_ -> 0.0f16)
    let mut out_div = Array.init 8 (\_ -> 0.0f16)
    let mut out_neg = Array.init 8 (\_ -> 0.0f16)
    let mut out_sel = Array.init 8 (\_ -> 0.0f16)
    Simd.store (ref mut out_add) 0 (a + b)
    Simd.store (ref mut out_sub) 0 (a - b)
    Simd.store (ref mut out_mul) 0 (a * b)
    Simd.store (ref mut out_div) 0 (a / b)
    Simd.store (ref mut out_neg) 0 (-a)
    let m: mask16x8 = Simd.lt a b
    Simd.store (ref mut out_sel) 0 (Simd.select m a b)
    let mut acc = xs[0]
    for i in 0 ..< 8 do
        assert (same_f16 out_add[i] (xs[i] + ys[i]))
        assert (same_f16 out_sub[i] (xs[i] - ys[i]))
        assert (same_f16 out_mul[i] (xs[i] * ys[i]))
        assert (same_f16 out_div[i] (xs[i] / ys[i]))
        assert (same_f16 out_neg[i] (-xs[i]))
        let expected_sel = if xs[i] < ys[i] then xs[i] else ys[i]
        assert (same_f16 out_sel[i] expected_sel)
        if i > 0 then acc = acc + xs[i]
    assert (same_f16 (Simd.sum_lanes a) acc)
    let eq_m = Simd.eq a b
    let ne_m = Simd.ne a b
    let le_m = Simd.le a b
    let gt_m = Simd.gt a b
    let ge_m = Simd.ge a b
    let one8: f16x8 = Simd.splat 1.0f16
    let z8: f16x8 = Simd.splat 0.0f16
    let mut flags = Array.init 8 (\_ -> 0.0f16)
    Simd.store (ref mut flags) 0 (Simd.select eq_m one8 z8)
    for i in 0 ..< 8 do
        assert ((flags[i] == 1.0f16) == (xs[i] == ys[i]))
    Simd.store (ref mut flags) 0 (Simd.select ne_m one8 z8)
    for i in 0 ..< 8 do
        assert ((flags[i] == 1.0f16) == (xs[i] != ys[i]))
    Simd.store (ref mut flags) 0 (Simd.select le_m one8 z8)
    for i in 0 ..< 8 do
        assert ((flags[i] == 1.0f16) == (xs[i] <= ys[i]))
    Simd.store (ref mut flags) 0 (Simd.select gt_m one8 z8)
    for i in 0 ..< 8 do
        assert ((flags[i] == 1.0f16) == (xs[i] > ys[i]))
    Simd.store (ref mut flags) 0 (Simd.select ge_m one8 z8)
    for i in 0 ..< 8 do
        assert ((flags[i] == 1.0f16) == (xs[i] >= ys[i]))

let pos_inf = 1.0f16 / 0.0f16
let neg_inf = -pos_inf
let pos_nan = 0.0f16 / 0.0f16
let neg_nan = -pos_nan
let min_sub = 5.9604645e-8f16
let min_norm = 6.103515625e-5f16
let max_norm = 65504.0f16
let fa: [f16] = [
    0.0f16, -0.0f16, min_sub, min_sub * 1023.0f16,
    min_norm, 1.0f16, max_norm, pos_inf,
    neg_inf, pos_nan, neg_nan, 0.33325f16,
    -0.33325f16, 65472.0f16, min_sub * 19.0f16, -2.5f16
]
let fb: [f16] = [
    -0.0f16, 0.0f16, min_sub * 2.0f16, min_sub,
    1.0f16, -2.0f16, 1.0f16, neg_inf,
    0.0f16, 1.0f16, -0.0f16, max_norm,
    0.4f16, 0.33325f16, 2.0f16, max_norm
]
run8 (ref fa[0 ..< 8]) (ref fb[0 ..< 8])
run8 (ref fa[8 ..< 16]) (ref fb[8 ..< 16])
let v16a: f16x16 = Simd.load (ref fa) 0
let v16b: f16x16 = Simd.load (ref fb) 0
let mut out16 = Array.init 16 (\_ -> 0.0f16)
Simd.store (ref mut out16) 0 ((v16a * v16b) + (-v16a))
for i in 0 ..< 16 do
    assert (same_f16 out16[i] ((fa[i] * fb[i]) + (-fa[i])))
0
"#;
    let module = analyze(source).unwrap_or_else(|err| panic!("{err:?}"));

    let soft_ir = llvm::emit_with_options(
        &module,
        EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        },
    )
    .unwrap();
    // F16Path::Soft and WASM must never mention LLVM `half` so --backend fast and WASM work.
    assert!(
        !soft_ir
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == "half")
    );
    let wasm_ir = llvm::emit_target(&module, Entry::Library, true).unwrap();
    assert!(
        !wasm_ir
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == "half")
    );

    let hw_ir = llvm::emit_with_options(
        &module,
        EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Hardware,
        },
    )
    .unwrap();
    assert!(hw_ir.contains("<8 x half>") && hw_ir.contains("<16 x half>"));
    // Direct SIMD comparisons lower inline, avoiding `<8 x i1>` call returns that hit
    // an LLVM 21 x86-64 AVX-512 FastISel physreg copy crash at `-O0`.
    assert!(!hw_ir.contains("call <8 x i1>"));

    let conv_ir = llvm::emit_with_options(
        &module,
        EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Conversions,
        },
    )
    .unwrap();
    assert!(conv_ir.contains("fpext <8 x half>") && conv_ir.contains("fptrunc <8 x float>"));

    // Execute Soft and (on macOS/AArch64 or F16C / AVX-512 FP16 x86-64 hosts) Hardware/Conversions at -O0 and -O3.
    let mut runnable: Vec<(&str, &String, &[&str])> = vec![("soft", &soft_ir, &[])];
    #[cfg(target_arch = "aarch64")]
    {
        if cfg!(target_os = "macos") || std::arch::is_aarch64_feature_detected!("fp16") {
            runnable.push(("hardware", &hw_ir, &["-march=armv8.2-a+fp16"]));
        }
        runnable.push(("conversions", &conv_ir, &[]));
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("f16c") {
            runnable.push(("conversions", &conv_ir, &["-mf16c"]));
        }
        if std::arch::is_x86_feature_detected!("avx512fp16")
            && std::arch::is_x86_feature_detected!("avx512vl")
        {
            runnable.push(("hardware", &hw_ir, &["-mavx512fp16", "-mavx512vl"]));
        }
    }
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for (label, ir, extra_flags) in runnable {
        for opt in ["-O0", "-O3"] {
            let dir = std::env::temp_dir().join(format!(
                "tsuzuri-f16-simd-{label}-{opt}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let ll = dir.join("prog.ll");
            let exe = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
            std::fs::write(&ll, ir).unwrap();
            let mut cmd = Command::new(&clang);
            cmd.args(["-Wno-override-module", opt])
                .args(extra_flags)
                .arg(&ll);
            if cfg!(windows) {
                cmd.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/src/runtime/wasm.ll"));
            } else {
                cmd.arg("-lm");
            }
            cmd.arg("-o").arg(&exe);
            let build = cmd.output().unwrap();
            assert!(
                build.status.success(),
                "{label} {opt} clang failed: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let run = Command::new(&exe).output().unwrap();
            assert!(
                run.status.success(),
                "{label} {opt} execution failed: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// The IR of the generated function `symbol`.
fn function_body<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let start = ir
        .match_indices("\ndefine ")
        .map(|(at, _)| at + 1)
        .find(|&at| {
            ir[at..]
                .lines()
                .next()
                .unwrap()
                .contains(&format!(" {symbol}("))
        })
        .unwrap_or_else(|| panic!("no {symbol}"));
    let end = start + ir[start..].find("\n}").unwrap();
    &ir[start..end]
}

#[test]
fn mask_bits_and_reductions_lower_to_one_operation() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    // F19: every mask type, lane i to bit i, zero above the lanes; `any`/`all` are one reduction.
    let masks = [
        ("mask64x2", "i64x2", 2),
        ("mask32x4", "f32x4", 4),
        ("mask64x4", "i64x4", 4),
        ("mask16x8", "i16x8", 8),
        ("mask32x8", "i32ux8", 8),
        ("mask8x16", "i8x16", 16),
        ("mask16x16", "f16x16", 16),
        ("mask8x32", "i8ux32", 32),
    ];
    let mut source = String::new();
    for (mask, vector, _) in masks {
        source.push_str(&format!(
            "@no_alloc\n@no_copy\n@no_trap\n@terminates\npure def bits_{mask} :: {vector} -> {vector} -> i64\nfn bits_{mask} left right =\n    let mask: {mask} = Simd.lt left right\n    let bits: i32u = Simd.to_bitmask mask\n    (bits as i64) + (if Simd.any mask then 1 else 0) + (if Simd.all mask then 2 else 0)\n"
        ));
    }
    source.push('0');
    let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let options = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
        let ir = llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap()
        );
        for (mask, _, lanes) in masks {
            let ty = format!("<{lanes} x i1>");
            if lanes == 32 && wasm_simd128 {
                // G73: each 16-lane half uses `@llvm.wasm.{anytrue,alltrue}.v16i8` directly instead of
                // `@llvm.vector.reduce.{or,and}.v32i1` so LLVM 21-22's 256-bit bitcast combine cannot run.
                for operation in ["and", "or"] {
                    let declaration =
                        format!("declare i1 @llvm.vector.reduce.{operation}.v{lanes}i1({ty})");
                    assert_eq!(ir.matches(&declaration).count(), 0, "{declaration}");
                }
                for (builtin, intrinsic, combine) in [
                    ("Simd.any", "@llvm.wasm.anytrue.v16i8", "or"),
                    ("Simd.all", "@llvm.wasm.alltrue.v16i8", "and"),
                ] {
                    let body = function_body(&ir, &format!("@tz.builtin.{builtin}.{mask}"));
                    assert!(body.contains("sext <32 x i1> %arg0 to <32 x i8>"), "{body}");
                    assert_eq!(
                        body.matches(&format!("call i32 {intrinsic}(")).count(),
                        2,
                        "{body}"
                    );
                    assert!(body.contains(&format!("{combine} i32 ")), "{body}");
                    assert!(
                        body.contains("icmp ne i32 ") && body.contains(", 0"),
                        "{body}"
                    );
                    assert!(
                        !body.contains("@llvm.vector.reduce.") && !body.contains("extractelement"),
                        "{body}"
                    );
                }
            } else {
                for operation in ["and", "or"] {
                    let declaration =
                        format!("declare i1 @llvm.vector.reduce.{operation}.v{lanes}i1({ty})");
                    assert_eq!(ir.matches(&declaration).count(), 1, "{declaration}");
                }
                for builtin in ["Simd.any", "Simd.all"] {
                    let body = function_body(&ir, &format!("@tz.builtin.{builtin}.{mask}"));
                    assert!(
                        body.contains("@llvm.vector.reduce.")
                            && !body.contains("extractelement")
                            && !body.contains("@llvm.wasm."),
                        "{body}"
                    );
                }
            }
            let body = function_body(&ir, &format!("@tz.builtin.Simd.to_bitmask.{mask}"));
            assert!(body.lines().next().unwrap().contains(" i32 @"), "{body}");
            if lanes == 32 && wasm_simd128 {
                // Each half is one `i8x16.bitmask`, lanes 0..15 in the low bits.
                assert_eq!(
                    body.matches("call i32 @llvm.wasm.bitmask.v16i8(").count(),
                    2,
                    "{body}"
                );
                assert!(body.contains("shl i32 ") && body.contains(", 16"), "{body}");
                assert!(!body.contains("bitcast"), "{body}");
            } else {
                assert!(
                    body.contains(&format!("bitcast {ty} %arg0 to i{lanes}")),
                    "{body}"
                );
                assert_eq!(
                    body.contains(&format!("zext i{lanes} ")),
                    lanes < 32,
                    "{body}"
                );
                assert!(!body.contains("@llvm.wasm."), "{body}");
            }
        }
        for intrinsic in [
            "@llvm.wasm.bitmask.v16i8",
            "@llvm.wasm.anytrue.v16i8",
            "@llvm.wasm.alltrue.v16i8",
        ] {
            assert_eq!(
                ir.matches(&format!("declare i32 {intrinsic}(<16 x i8>)"))
                    .count(),
                usize::from(wasm_simd128),
                "{intrinsic}"
            );
        }
    }
    for source in [
        "let value: i32x4 = Simd.splat 1i32\nSimd.to_bitmask value",
        "let value: mask32x4 = Simd.splat true\nlet bits: i64 = Simd.to_bitmask value\nbits",
    ] {
        assert!(analyze(source).is_err(), "{source}");
    }
    assert_eq!(
        analyze("let value: i32x4 = Simd.splat 1i32\nSimd.to_bitmask value")
            .unwrap_err()
            .code,
        "E1005"
    );
}

/// Whether `body` adds the lanes of `%arg0` in one chain from lane 0 upward: `((v0 + v1) + v2) + ...`.
fn adds_lanes_in_order(body: &str, ty: &str, scalar: &str, opcode: &str, lanes: u16) -> bool {
    let (mut total, mut next, mut lane) = (None, None, 0);
    for (value, operation) in body
        .lines()
        .filter_map(|line| line.trim().split_once(" = "))
    {
        if let Some(index) = operation.strip_prefix(&format!("extractelement {ty} %arg0, i32 ")) {
            if index != lane.to_string() {
                return false;
            }
            lane += 1;
            if total.is_none() {
                total = Some(value);
            } else if next.replace(value).is_some() {
                return false;
            }
        } else if let (Some(operands), Some(left), Some(right)) = (
            operation.strip_prefix(&format!("{opcode} {scalar} ")),
            total,
            next.take(),
        ) {
            if operands != format!("{left}, {right}") {
                return false;
            }
            total = Some(value);
        } else {
            return false;
        }
    }
    lane == lanes && next.is_none()
}

#[test]
fn integer_lane_sums_of_8_lanes_or_more_reduce_once_on_native_targets() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    // PR22: an integer vector of 8 lanes or more sums in one `@llvm.vector.reduce.add` natively, which signed and
    // unsigned vectors of a shape share. Floats, integer vectors of 2 or 4 lanes and every vector on WebAssembly add
    // the lanes in one chain from lane 0 upward. The rows are the vector, its lane type, lanes and LLVM lane type.
    let vectors = [
        ("i8x16", "i8", 16, "i8"),
        ("i8ux16", "ubyte", 16, "i8"),
        ("i8x32", "i8", 32, "i8"),
        ("i8ux32", "ubyte", 32, "i8"),
        ("i16x8", "i16", 8, "i16"),
        ("i16ux8", "i16u", 8, "i16"),
        ("i16x16", "i16", 16, "i16"),
        ("i16ux16", "i16u", 16, "i16"),
        ("i32x4", "i32", 4, "i32"),
        ("i32ux4", "i32u", 4, "i32"),
        ("i32x8", "i32", 8, "i32"),
        ("i32ux8", "i32u", 8, "i32"),
        ("i64x2", "i64", 2, "i64"),
        ("i64ux2", "i64u", 2, "i64"),
        ("i64x4", "i64", 4, "i64"),
        ("i64ux4", "i64u", 4, "i64"),
        ("f32x4", "f32", 4, "float"),
        ("f32x8", "f32", 8, "float"),
        ("f64x2", "f64", 2, "double"),
        ("f64x4", "f64", 4, "double"),
    ];
    let mut source = String::new();
    for (vector, lane, ..) in vectors {
        source.push_str(&format!(
            "def total_{vector} :: {vector} -> {lane}\nfn total_{vector} values = Simd.sum_lanes values\n"
        ));
    }
    source.push('0');
    let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let options = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
        let ir = llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap()
        );
        for (vector, _, lanes, scalar) in vectors {
            let ty = format!("<{lanes} x {scalar}>");
            let body = function_body(&ir, &format!("@tz.builtin.Simd.sum_lanes.{vector}"));
            let reduction = format!("@llvm.vector.reduce.add.v{lanes}{scalar}");
            let declaration = format!("declare {scalar} {reduction}({ty})");
            let integer = scalar.starts_with('i');
            if integer && lanes >= 8 && !wasm {
                assert!(
                    body.contains(&format!("call {scalar} {reduction}({ty} %arg0)"))
                        && !body.contains("extractelement"),
                    "{body}"
                );
                assert_eq!(ir.matches(&declaration).count(), 1, "{declaration}");
            } else {
                let opcode = if integer { "add" } else { "fadd" };
                assert!(
                    adds_lanes_in_order(body, &ty, scalar, opcode, lanes),
                    "{body}"
                );
                assert!(!integer || !ir.contains(&declaration), "{declaration}");
            }
        }
    }
    // The check rejects a tree, which adds the same lanes in another order.
    let tree = "  %v0 = extractelement <4 x float> %arg0, i32 0\n  %v1 = extractelement <4 x float> %arg0, i32 1\n  %v2 = fadd float %v0, %v1\n  %v3 = extractelement <4 x float> %arg0, i32 2\n  %v4 = extractelement <4 x float> %arg0, i32 3\n  %v5 = fadd float %v3, %v4\n  %v6 = fadd float %v2, %v5\n";
    assert!(!adds_lanes_in_order(
        tree,
        "<4 x float>",
        "float",
        "fadd",
        4
    ));
}

#[test]
fn integer_saturating_minmax_and_swizzle_lower_deterministically_across_targets() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};
    use tsuzuri::target::{NativeX86SimdScope, Platform, PlatformScope, Triple};
    use tsuzuri::trap::TrapSource;

    let vectors = [
        ("i8x16", "i8", 16, "i8", "s"),
        ("i8ux16", "ubyte", 16, "i8", "u"),
        ("i8x32", "i8", 32, "i8", "s"),
        ("i8ux32", "ubyte", 32, "i8", "u"),
        ("i16x8", "i16", 8, "i16", "s"),
        ("i16ux8", "i16u", 8, "i16", "u"),
        ("i16x16", "i16", 16, "i16", "s"),
        ("i16ux16", "i16u", 16, "i16", "u"),
        ("i32x4", "i32", 4, "i32", "s"),
        ("i32ux4", "i32u", 4, "i32", "u"),
        ("i32x8", "i32", 8, "i32", "s"),
        ("i32ux8", "i32u", 8, "i32", "u"),
        ("i64x2", "i64", 2, "i64", "s"),
        ("i64ux2", "i64u", 2, "i64", "u"),
        ("i64x4", "i64", 4, "i64", "s"),
        ("i64ux4", "i64u", 4, "i64", "u"),
    ];
    let mut source = String::from(
        "@no_alloc\n@no_copy\n@no_trap\n@terminates\npure def poly_clamp :: SimdInt<'v> => 'v -> 'v -> 'v\nfn poly_clamp a b = Simd.min (Simd.saturating_add a b) (Simd.max a (Simd.saturating_sub a b))\n\
         @no_alloc\n@no_copy\n@no_trap\n@terminates\npure def swz16 :: i8ux16 -> i8ux16 -> i8ux16\nfn swz16 table indices = Simd.swizzle table indices\n\
         @cpu [\"sse4.2\", \"avx2\", \"avx512\"]\nexport def cpu_swz :: ref [ubyte] -> ref [ubyte] -> ubyte\nfn cpu_swz table indices =\n    let t: i8ux16 = Simd.load table 0\n    let i: i8ux16 = Simd.load indices 0\n    Simd.reduce_max (Simd.swizzle t i)\n",
    );
    for (vector, lane, ..) in vectors {
        source.push_str(&format!(
            "@no_alloc\n@no_copy\n@no_trap\n@terminates\npure def ops_{vector} :: {vector} -> {vector} -> ({vector} * {lane})\n\
             fn ops_{vector} a b =\n    let v = poly_clamp a b\n    let lo = Simd.reduce_min v\n    let hi = Simd.reduce_max v\n    (v, Int.wrapping_add lo hi)\n"
        ));
    }
    source.push('0');
    let module = analyze(&source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let options = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };

    for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
        let ir = llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap()
        );
        for (vector, _, lanes, scalar, order) in vectors {
            let ty = format!("<{lanes} x {scalar}>");
            for (builtin, intrinsic_op) in [
                ("saturating_add", "add.sat"),
                ("saturating_sub", "sub.sat"),
                ("min", "min"),
                ("max", "max"),
            ] {
                let intrinsic = format!("@llvm.{order}{intrinsic_op}.v{lanes}{scalar}");
                let declaration = format!("declare {ty} {intrinsic}({ty}, {ty})");
                assert_eq!(ir.matches(&declaration).count(), 1, "{declaration}");
                let body = function_body(&ir, &format!("@tz.builtin.Simd.{builtin}.{vector}"));
                assert!(
                    body.contains(&format!("call {ty} {intrinsic}({ty} %arg0, {ty} %arg1)")),
                    "{body}"
                );
            }
            for (builtin, intrinsic_op) in [("reduce_min", "min"), ("reduce_max", "max")] {
                let intrinsic =
                    format!("@llvm.vector.reduce.{order}{intrinsic_op}.v{lanes}{scalar}");
                let declaration = format!("declare {scalar} {intrinsic}({ty})");
                assert_eq!(ir.matches(&declaration).count(), 1, "{declaration}");
                let body = function_body(&ir, &format!("@tz.builtin.Simd.{builtin}.{vector}"));
                assert!(
                    body.contains(&format!("call {scalar} {intrinsic}({ty} %arg0)")),
                    "{body}"
                );
            }
        }
        if wasm && wasm_simd128 {
            let swz = function_body(&ir, "@tz.builtin.Simd.swizzle");
            assert!(
                swz.contains("call <16 x i8> @llvm.wasm.swizzle(<16 x i8> %arg0, <16 x i8> %arg1)"),
                "{swz}"
            );
            assert_eq!(
                ir.matches("declare <16 x i8> @llvm.wasm.swizzle(<16 x i8>, <16 x i8>)")
                    .count(),
                1
            );
        } else if wasm {
            let swz = function_body(&ir, "@tz.builtin.Simd.swizzle");
            assert!(
                swz.contains("icmp ult <16 x i8> %arg1") && swz.contains("select <16 x i1>"),
                "{swz}"
            );
            assert!(!swz.contains("@llvm.wasm.swizzle"), "{swz}");
        }
    }

    // Check AArch64 vs x86-64 (generic SSE2 vs --cpu native SSSE3 vs @cpu multiversioning).
    {
        let _arm = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
        let swz = function_body(&ir, "@tz.builtin.Simd.swizzle");
        assert!(
            swz.contains(
                "call <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(<16 x i8> %arg0, <16 x i8> %arg1)"
            ),
            "{swz}"
        );
        assert_eq!(
            ir.matches("declare <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(<16 x i8>, <16 x i8>)")
                .count(),
            1
        );
    }
    {
        let _x64 = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
        {
            let _sse2 = NativeX86SimdScope::enter(0);
            let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
            let swz = function_body(&ir, "@tz.builtin.Simd.swizzle");
            assert!(
                swz.contains("icmp ult <16 x i8> %arg1") && !swz.contains("@llvm.x86."),
                "{swz}"
            );
            let trap_sources = [TrapSource {
                path: "Main.tz",
                text: &source,
            }];
            let mv = llvm::emit_native_build_for(
                &module,
                options(false, false),
                &trap_sources,
                None,
                false,
                0b1110,
            )
            .unwrap()
            .ir;
            for level in ["sse4.2", "avx2", "avx512"] {
                let clone =
                    function_body(&mv, &format!("@\"tz.builtin.Simd.swizzle.cpu.{level}\""));
                assert!(
                    clone.contains("@llvm.uadd.sat.v16i8")
                        && clone.contains("@llvm.x86.ssse3.pshuf.b.128"),
                    "{clone}"
                );
            }
            assert_eq!(
                mv.matches("declare <16 x i8> @llvm.x86.ssse3.pshuf.b.128(<16 x i8>, <16 x i8>)")
                    .count(),
                1
            );
            assert_eq!(
                mv.matches("declare <16 x i8> @llvm.uadd.sat.v16i8(<16 x i8>, <16 x i8>)")
                    .count(),
                1
            );
        }
        {
            let _ssse3 = NativeX86SimdScope::enter(1);
            let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
            let swz = function_body(&ir, "@tz.builtin.Simd.swizzle");
            assert!(
                swz.contains("@llvm.uadd.sat.v16i8") && swz.contains("@llvm.x86.ssse3.pshuf.b.128"),
                "{swz}"
            );
        }
    }

    // Float and mask vectors are rejected by `SimdInt`, and non-`i8ux16` vectors by `Simd.swizzle`.
    for invalid in [
        "let v: f32x4 = Simd.splat 1.0f32\nSimd.saturating_add v v",
        "let v: f32x4 = Simd.splat 1.0f32\nSimd.min v v",
        "let v: f16x8 = Simd.splat 1.0f16\nSimd.max v v",
        "let v: f64x2 = Simd.splat 1.0\nSimd.reduce_min v",
        "let m: mask32x4 = Simd.splat true\nSimd.min m m",
    ] {
        assert_eq!(analyze(invalid).unwrap_err().code, "E1005", "{invalid}");
    }
    for mismatch in [
        "let v: i8x16 = Simd.splat 1i8\nSimd.swizzle v v",
        "let v: i8ux32 = Simd.splat 1ubyte\nSimd.swizzle v v",
    ] {
        assert_eq!(analyze(mismatch).unwrap_err().code, "E1003", "{mismatch}");
    }
}

#[test]
fn alignr_and_swizzle_lanes16_lower_and_validate_across_targets() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};
    use tsuzuri::target::{NativeX86SimdScope, Platform, PlatformScope, Triple};
    use tsuzuri::trap::TrapSource;

    let source = r#"
const STEP_SEVEN: i64 = 3 + 4

@no_alloc
@no_copy
@no_trap
@terminates
pure def align_all :: i8ux16 -> i8ux16 -> i8ux16
fn align_all prev curr =
    let a0 = Simd.alignr prev curr 0
    let a1 = Simd.alignr prev curr (9223372036854775807 * 2 + 3)
    let a2 = Simd.alignr prev curr ((8 / 2) - (5 % 3))
    let a4 = Simd.alignr prev curr ((1 <<< 2) ||| (0i32 as i64))
    let a7 = Simd.alignr prev curr STEP_SEVEN
    let a15 = ((31 >>> 1) &&& 15) |> Simd.alignr prev curr
    let a16 = Simd.alignr prev curr 16
    a0 ^^^ a1 ^^^ a2 ^^^ a4 ^^^ a7 ^^^ a15 ^^^ a16

@no_alloc
@no_copy
@no_trap
@terminates
pure def align_lanes :: i16x8 -> i32x4 -> f32x4 -> i64x2 -> i64
fn align_lanes h w f d =
    let h1 = Simd.alignr h h 3
    let w1 = Simd.alignr w w 2
    let f1 = Simd.alignr f f 1
    let d1 = Simd.alignr d d 1
    (Simd.sum_lanes h1 as i64) + (Simd.sum_lanes w1 as i64) + (if Simd.sum_lanes f1 > 0.0f32 then 1 else 0) + Simd.sum_lanes d1

@no_alloc
@no_copy
@no_trap
@terminates
pure def swz32_pure :: i8ux32 -> i8ux32 -> i8ux32
fn swz32_pure table indices = Simd.swizzle_lanes16 table indices

def swz_helper :: ref [ubyte] -> ref [ubyte] -> ubyte
fn swz_helper table indices =
    let t: i8ux32 = Simd.load table 0
    let i: i8ux32 = Simd.load indices 0
    Simd.reduce_max (Simd.swizzle_lanes16 t i)

@cpu ["sse4.2", "avx2", "avx512"]
export def fat_swz :: ref [ubyte] -> ref [ubyte] -> ubyte
fn fat_swz table indices = swz_helper table indices

0
"#;
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let options = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };

    for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
        let ir = llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap();
        assert_eq!(
            ir,
            llvm::emit_with_options(&module, options(wasm, wasm_simd128)).unwrap()
        );
        let b0 = function_body(&ir, "@tz.builtin.Simd.alignr.i8ux16$C0");
        assert!(
            b0.contains("ret <16 x i8> %arg0") && !b0.contains("shufflevector"),
            "{b0}"
        );
        let b16 = function_body(&ir, "@tz.builtin.Simd.alignr.i8ux16$C16");
        assert!(
            b16.contains("ret <16 x i8> %arg1") && !b16.contains("shufflevector"),
            "{b16}"
        );
        for k in [1usize, 2, 7, 15] {
            let body = function_body(&ir, &format!("@tz.builtin.Simd.alignr.i8ux16$C{k}"));
            let mask = (k..k + 16)
                .map(|lane| format!("i32 {lane}"))
                .collect::<Vec<_>>()
                .join(", ");
            assert!(
                body.contains(&format!(
                    "shufflevector <16 x i8> %arg0, <16 x i8> %arg1, <16 x i32> <{mask}>"
                )),
                "{body}"
            );
        }
        if wasm && wasm_simd128 {
            let swz32 = function_body(&ir, "@tz.builtin.Simd.swizzle_lanes16");
            assert_eq!(
                swz32.matches("call <16 x i8> @llvm.wasm.swizzle(").count(),
                2,
                "{swz32}"
            );
            assert_eq!(
                ir.matches("declare <16 x i8> @llvm.wasm.swizzle(<16 x i8>, <16 x i8>)")
                    .count(),
                1
            );
        } else if wasm {
            let swz32 = function_body(&ir, "@tz.builtin.Simd.swizzle_lanes16");
            assert_eq!(swz32.matches("select <16 x i1>").count(), 2, "{swz32}");
            assert!(!swz32.contains("@llvm.wasm.swizzle"), "{swz32}");
        }
    }

    // AArch64 uses two `tbl1` instructions; x86-64 AVX2 uses a single 256-bit `vpshufb`.
    {
        let _arm = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
        let swz32 = function_body(&ir, "@tz.builtin.Simd.swizzle_lanes16");
        assert_eq!(
            swz32
                .matches("call <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(")
                .count(),
            2,
            "{swz32}"
        );
        assert_eq!(
            ir.matches("declare <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(<16 x i8>, <16 x i8>)")
                .count(),
            1
        );
    }
    {
        let _x64 = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
        {
            let _sse2 = NativeX86SimdScope::enter(0);
            let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
            let swz32 = function_body(&ir, "@tz.builtin.Simd.swizzle_lanes16");
            assert!(!swz32.contains("@llvm.x86."), "{swz32}");

            let trap_sources = [TrapSource {
                path: "Main.tz",
                text: source,
            }];
            let mv = llvm::emit_native_build_for(
                &module,
                options(false, false),
                &trap_sources,
                None,
                false,
                0b1110,
            )
            .unwrap()
            .ir;
            let sse42 = function_body(&mv, "@\"tz.builtin.Simd.swizzle_lanes16.cpu.sse4.2\"");
            assert_eq!(
                sse42
                    .matches("call <16 x i8> @llvm.x86.ssse3.pshuf.b.128(")
                    .count(),
                2,
                "{sse42}"
            );
            for level in ["sse4.2", "avx2", "avx512"] {
                assert!(
                    mv.contains(&format!(
                        ".swz_helper.cpu.{level}\"({{ ptr, i64 }} %arg0, {{ ptr, i64 }} %arg1)"
                    )) || mv.contains(&format!("swz_helper.cpu.{level}\"")),
                    "{mv}"
                );
            }
            for level in ["avx2", "avx512"] {
                let clone = function_body(
                    &mv,
                    &format!("@\"tz.builtin.Simd.swizzle_lanes16.cpu.{level}\""),
                );
                assert!(
                    clone.contains("@llvm.uadd.sat.v32i8")
                        && clone.contains("@llvm.x86.avx2.pshuf.b"),
                    "{clone}"
                );
            }
            assert_eq!(
                mv.matches("declare <32 x i8> @llvm.x86.avx2.pshuf.b(<32 x i8>, <32 x i8>)")
                    .count(),
                1
            );
            assert_eq!(
                mv.matches("declare <32 x i8> @llvm.uadd.sat.v32i8(<32 x i8>, <32 x i8>)")
                    .count(),
                1
            );
        }
        {
            let _avx2 = NativeX86SimdScope::enter(2);
            let ir = llvm::emit_with_options(&module, options(false, false)).unwrap();
            let swz32 = function_body(&ir, "@tz.builtin.Simd.swizzle_lanes16");
            assert!(
                swz32.contains("@llvm.uadd.sat.v32i8") && swz32.contains("@llvm.x86.avx2.pshuf.b"),
                "{swz32}"
            );
        }
    }

    // Out-of-range offsets, non-constant offsets, partial applications, 256-bit vectors, and masks are rejected.
    for invalid in [
        "let v: i8ux16 = Simd.splat 1ubyte\nSimd.alignr v v (-1)",
        "let v: i8ux16 = Simd.splat 1ubyte\nSimd.alignr v v 17",
        "let v: i32x4 = Simd.splat 1i32\nSimd.alignr v v 5",
        "def bad :: SimdNumeric128<'v> => 'v -> 'v -> 'v\nfn bad a b = Simd.alignr a b 17\n0",
        "def bad5 :: SimdNumeric128<'v> => 'v -> 'v -> 'v\nfn bad5 a b = Simd.alignr a b 5\nlet v: i32x4 = Simd.splat 1i32\nbad5 v v",
        "def dyn_off :: i8ux16 -> i8ux16 -> i64 -> i8ux16\nfn dyn_off a b k = Simd.alignr a b k\n0",
        "let f: i8ux16 -> i8ux16 -> i64 -> i8ux16 = Simd.alignr\n0",
        "let v: i8ux16 = Simd.splat 1ubyte\nlet f = Simd.alignr v v\n0",
        "let v: i8ux32 = Simd.splat 1ubyte\nSimd.alignr v v 1",
        "let m: mask8x16 = Simd.splat true\nSimd.alignr m m 1",
    ] {
        assert_eq!(analyze(invalid).unwrap_err().code, "E1005", "{invalid}");
    }
    for mismatch in [
        "let v: i8ux16 = Simd.splat 1ubyte\nSimd.swizzle_lanes16 v v",
        "let v: i8x32 = Simd.splat 1i8\nSimd.swizzle_lanes16 v v",
    ] {
        assert_eq!(analyze(mismatch).unwrap_err().code, "E1003", "{mismatch}");
    }
}

#[test]
fn narrow_lane_logical_right_shifts_lower_only_on_wasm_simd128() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

    // GD84 (D-77): lane-varying 8-/16-bit logical right shifts (`>>>` on unsigned vectors and
    // `Bits.ushr` on signed vectors) lower to `@llvm.wasm.swizzle` + widening multiply on
    // `wasm_simd128`. Native, scalar WASM, scalar shift counts, `i32ux4`, masks, `<<<`, and
    // arithmetic `>>>` keep their existing IR unchanged.
    let source = r#"
def lshr_i8ux16 :: i8ux16 -> i8ux16 -> i8ux16
fn lshr_i8ux16 x c = x >>> c
def lshr_i8ux32 :: i8ux32 -> i8ux32 -> i8ux32
fn lshr_i8ux32 x c = x >>> c
def lshr_i16ux8 :: i16ux8 -> i16ux8 -> i16ux8
fn lshr_i16ux8 x c = x >>> c
def lshr_i16ux16 :: i16ux16 -> i16ux16 -> i16ux16
fn lshr_i16ux16 x c = x >>> c
def ushr_i8x16 :: i8x16 -> i8x16 -> i8x16
fn ushr_i8x16 x c = Bits.ushr x c
def ushr_i16x8 :: i16x8 -> i16x8 -> i16x8
fn ushr_i16x8 x c = Bits.ushr x c
def scalar_i8ux16 :: i8ux16 -> i64 -> i8ux16
fn scalar_i8ux16 x n = x >>> n
def lshr_i32ux4 :: i32ux4 -> i32ux4 -> i32ux4
fn lshr_i32ux4 x c = x >>> c
def lshr_mask8x16 :: mask8x16 -> mask8x16 -> mask8x16
fn lshr_mask8x16 x c = x >>> c
def shl_i8ux16 :: i8ux16 -> i8ux16 -> i8ux16
fn shl_i8ux16 x c = x <<< c
def ashr_i8x16 :: i8x16 -> i8x16 -> i8x16
fn ashr_i8x16 x c = x >>> c
0
"#;
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let options = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    let native = llvm::emit_with_options(&module, options(false, false)).unwrap();
    let wasm_scalar = llvm::emit_with_options(&module, options(true, false)).unwrap();
    let wasm_simd = llvm::emit_with_options(&module, options(true, true)).unwrap();
    assert_eq!(
        wasm_simd,
        llvm::emit_with_options(&module, options(true, true)).unwrap()
    );

    let narrow_fns = [
        ("@tz.fn.Main.lshr_i8ux16", "<16 x i8>"),
        ("@tz.fn.Main.lshr_i8ux32", "<32 x i8>"),
        ("@tz.fn.Main.lshr_i16ux8", "<8 x i16>"),
        ("@tz.fn.Main.lshr_i16ux16", "<16 x i16>"),
        ("@tz.fn.Main.ushr_i8x16", "<16 x i8>"),
        ("@tz.fn.Main.ushr_i16x8", "<8 x i16>"),
    ];
    fn resolve_body<'a>(ir: &'a str, symbol: &str) -> &'a str {
        let body = function_body(ir, symbol);
        if let Some(at) = body.find("@tz.fn.$intrinsic.Bits.ushr.") {
            let end = body[at..].find('(').unwrap() + at;
            function_body(ir, &body[at..end])
        } else {
            body
        }
    }
    for (symbol, vec_ty) in narrow_fns {
        let simd_body = resolve_body(&wasm_simd, symbol);
        assert!(
            simd_body.contains("@llvm.wasm.swizzle("),
            "{symbol}:\n{simd_body}"
        );
        assert!(
            !simd_body.lines().any(|line| {
                let t = line.trim();
                t.contains(&format!(" = lshr {vec_ty} "))
                    && !t.contains("<i8 ")
                    && !t.contains("<i16 ")
            }),
            "{symbol}:\n{simd_body}"
        );
        for (label, ir) in [("native", &native), ("wasm_scalar", &wasm_scalar)] {
            let body = resolve_body(ir, symbol);
            assert!(
                !body.contains("@llvm.wasm.swizzle("),
                "{label} {symbol}:\n{body}"
            );
            assert!(
                body.contains(&format!("lshr {vec_ty} ")),
                "{label} {symbol}:\n{body}"
            );
        }
    }

    assert_eq!(
        wasm_simd
            .matches("declare <16 x i8> @llvm.wasm.swizzle(<16 x i8>, <16 x i8>)")
            .count(),
        1
    );
    assert_eq!(
        wasm_simd
            .matches(
                "declare <16 x i8> @llvm.wasm.narrow.unsigned.v16i8.v8i16(<8 x i16>, <8 x i16>)"
            )
            .count(),
        1
    );
    assert_eq!(
        wasm_simd
            .matches(
                "declare <8 x i16> @llvm.wasm.narrow.unsigned.v8i16.v4i32(<4 x i32>, <4 x i32>)"
            )
            .count(),
        1
    );

    for unchanged in [
        "@tz.fn.Main.scalar_i8ux16",
        "@tz.fn.Main.lshr_i32ux4",
        "@tz.fn.Main.lshr_mask8x16",
        "@tz.fn.Main.shl_i8ux16",
        "@tz.fn.Main.ashr_i8x16",
    ] {
        let simd_body = function_body(&wasm_simd, unchanged);
        let scalar_body = function_body(&wasm_scalar, unchanged);
        assert_eq!(simd_body, scalar_body, "{unchanged}");
        assert!(!simd_body.contains("@llvm.wasm.swizzle("), "{unchanged}");
    }
}
