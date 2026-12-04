//! NC12: the numeric buffers of the C ABI. An `extern def` passes arrays of the 8-bit to 64-bit
//! integers, of `f32` and `f64`
//! and of `Complex<f32>` and `Complex<f64>` as the element storage, without a copy; an
//! `export def` takes shared arrays of the same ten number types on native targets.

use std::fs;
use std::process::Command;
use tsuzuri::abi::Buffer;
use tsuzuri::diagnostic::DiagnosticKind;
use tsuzuri::{analyze, llvm};

fn emit_ir(source: &str) -> String {
    let module = analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    let a = llvm::emit_target(&module, llvm::Entry::Console, false).expect("IR should emit");
    let b = llvm::emit_target(&module, llvm::Entry::Console, false).expect("IR deterministic");
    assert_eq!(a, b);
    a
}

/// The text of the definition of the function `symbol` (`@name(`), up to its closing brace.
fn function_body<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let start = ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains(symbol))
        .map(|line| line.as_ptr() as usize - ir.as_ptr() as usize)
        .unwrap_or_else(|| panic!("no definition of {symbol}\n{ir}"));
    let end = ir[start..].find("\n}\n").unwrap() + start;
    &ir[start..end]
}

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0i32\n";

#[test]
fn numeric_buffers_pass_the_element_storage_without_a_copy() {
    let source = r#"
@trusted
extern "c_f32" def take_f32 :: ref [f32] -> ref mut [f32..] -> f32

@trusted
extern "c_ints" def take_ints :: ref [i8] -> ref [i16] -> ref [i64u] -> ref mut [i8..] -> ref mut [i16] -> ref mut [i64u..] -> i64

@trusted
extern "c_c64" def take_c64 :: ref [Complex<f64>] -> ref mut [Complex<f64>..] -> f64

@trusted
extern "c_c32" def take_c32 :: ref [Complex<f32>] -> ref mut [Complex<f32>] -> f32

def main :: unit -> i32 = \() ->
    let xs: [f32] = [1.0f32, 2.0f32]
    let mut ys: [f32] = [0.0f32, 0.0f32]
    let _a = take_f32 (ref xs) (ref mut ys[0..<2])
    let a: [i8] = [1i8]
    let b: [i16] = [2i16]
    let c: [i64u] = [3i64u]
    let mut d: [i8] = [4i8]
    let mut e: [i16] = [5i16]
    let mut f: [i64u] = [6i64u]
    let _b = take_ints (ref a) (ref b) (ref c) (ref mut d[0..<1]) (ref mut e) (ref mut f[0..<1])
    let zs = [Complex { re: 1.0, im: 2.0 }]
    let mut ws = [Complex { re: 0.0, im: 0.0 }]
    let _c = take_c64 (ref zs) (ref mut ws[0..<1])
    let cs = [Complex { re: 1.0f32, im: 2.0f32 }]
    let mut ds = [Complex { re: 0.0f32, im: 0.0f32 }]
    let _d = take_c32 (ref cs) (ref mut ds)
    0i32
"#;
    let ir = emit_ir(source);
    for declaration in [
        "declare float @c_f32(ptr, i64, ptr, i64)",
        "declare i64 @c_ints(ptr, i64, ptr, i64, ptr, i64, ptr, i64, ptr, i64, ptr, i64)",
        "declare double @c_c64(ptr, i64, ptr, i64)",
        "declare float @c_c32(ptr, i64, ptr, i64)",
    ] {
        assert!(ir.contains(declaration), "{declaration}\n{ir}");
    }
    // The wrapper of each extern passes the pointer of the array: it allocates nothing and
    // copies no element.
    for name in ["take_f32", "take_ints", "take_c64", "take_c32"] {
        let body = function_body(&ir, &format!("@tz.fn.Main.{name}("));
        assert!(!body.contains("@tz.alloc"), "{body}");
        assert!(!body.contains("llvm.memcpy"), "{body}");
        // The only slots are those of the parameters: no temporary holds a copy of an element.
        assert!(
            body.lines()
                .filter(|line| line.contains("alloca"))
                .all(|line| line.contains("alloca %tz.array") || line.contains("alloca ptr")),
            "{body}"
        );
    }
}

#[test]
fn a_complex_element_is_two_adjacent_floats() {
    // std keeps the declared order of the fields of `Complex` (re, then im), and the two
    // fields have one type, so an element is the C99 `float _Complex` / `double _Complex`.
    let source = r#"
@trusted
extern "c_c64" def take_c64 :: ref [Complex<f64>] -> f64
@trusted
extern "c_c32" def take_c32 :: ref [Complex<f32>] -> f32

def main :: unit -> i32 = \() ->
    let zs = [Complex { re: 1.0, im: 2.0 }, Complex { re: 3.0, im: 4.0 }]
    let cs = [Complex { re: 1.0f32, im: 2.0f32 }, Complex { re: 3.0f32, im: 4.0f32 }]
    let _a = take_c64 (ref zs)
    let _b = take_c32 (ref cs)
    0i32
"#;
    let ir = emit_ir(source);
    assert!(
        ir.contains(r#"%"tz.record.Complex.Complex[f64]" = type { double, double }"#),
        "{ir}"
    );
    assert!(
        ir.contains(r#"%"tz.record.Complex.Complex[f32]" = type { float, float }"#),
        "{ir}"
    );
    // Sizes and alignments as C has them: 8 and 4 bytes for two floats, 16 and 8 for two doubles.
    assert_eq!(
        (
            Buffer::Complex32.width(),
            Buffer::Complex32.align(),
            Buffer::Complex32.components()
        ),
        (8, 4, 2)
    );
    assert_eq!(
        (
            Buffer::Complex64.width(),
            Buffer::Complex64.align(),
            Buffer::Complex64.components()
        ),
        (16, 8, 2)
    );
    assert_eq!(
        (Buffer::Complex32.c_element(), Buffer::Complex64.c_element()),
        ("float", "double")
    );
    for (buffer, c, width) in [
        (Buffer::I8, "int8_t", 1),
        (Buffer::I16, "int16_t", 2),
        (Buffer::I64U, "uint64_t", 8),
        (Buffer::F32, "float", 4),
    ] {
        assert_eq!(
            (buffer.c_element(), buffer.width(), buffer.align()),
            (c, width, width)
        );
        assert!(!buffer.portable());
    }
}

#[test]
fn count_none_gives_the_cblas_signatures() {
    // The prototypes of cblas.h, with `CBLAS_ORDER` and `CBLAS_TRANSPOSE` as `int`.
    let source = r#"
@trusted
@count(8, none)
@count(10, none)
@count(13, none)
extern "cblas_sgemm" def sgemm :: i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> f32 -> ref [f32] -> i32 -> ref [f32] -> i32 -> f32 -> ref mut [f32..] -> i32 -> unit

@trusted
@count(8, none)
@count(10, none)
@count(13, none)
extern "cblas_dgemm" def dgemm :: i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> f64 -> ref [f64] -> i32 -> ref [f64] -> i32 -> f64 -> ref mut [f64..] -> i32 -> unit

@trusted
@count(8, none)
@count(10, none)
@count(13, none)
extern "cblas_zgemm" def zgemm :: i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> ref Complex<f64> -> ref [Complex<f64>] -> i32 -> ref [Complex<f64>] -> i32 -> ref Complex<f64> -> ref mut [Complex<f64>..] -> i32 -> unit

def main :: unit -> i32 = \() ->
    let a: [f32] = [1.0f32]
    let mut c: [f32] = [0.0f32]
    sgemm 101i32 111i32 111i32 1i32 1i32 1i32 1.0f32 (ref a) 1i32 (ref a) 1i32 0.0f32 (ref mut c[0..<1]) 1i32
    let b = [2.0]
    let mut d = [0.0]
    dgemm 101i32 111i32 111i32 1i32 1i32 1i32 1.0 (ref b) 1i32 (ref b) 1i32 0.0 (ref mut d[0..<1]) 1i32
    let z = [Complex { re: 1.0, im: 1.0 }]
    let mut w = [Complex { re: 0.0, im: 0.0 }]
    let one = Complex { re: 1.0, im: 0.0 }
    let zero = Complex { re: 0.0, im: 0.0 }
    zgemm 101i32 111i32 111i32 1i32 1i32 1i32 (ref one) (ref z) 1i32 (ref z) 1i32 (ref zero) (ref mut w[0..<1]) 1i32
    0i32
"#;
    let ir = emit_ir(source);
    assert!(
        ir.contains(
            "declare void @cblas_sgemm(i32, i32, i32, i32, i32, i32, float, ptr, i32, ptr, i32, float, ptr, i32)"
        ),
        "{ir}"
    );
    assert!(
        ir.contains(
            "declare void @cblas_dgemm(i32, i32, i32, i32, i32, i32, double, ptr, i32, ptr, i32, double, ptr, i32)"
        ),
        "{ir}"
    );
    // `const void *alpha` and `const void *beta` are pointers to one complex number.
    assert!(
        ir.contains(
            "declare void @cblas_zgemm(i32, i32, i32, i32, i32, i32, ptr, ptr, i32, ptr, i32, ptr, ptr, i32)"
        ),
        "{ir}"
    );
    for name in ["sgemm", "dgemm"] {
        let body = function_body(&ir, &format!("@tz.fn.Main.{name}("));
        assert!(
            !body.contains("@tz.alloc") && !body.contains("llvm.memcpy"),
            "{body}"
        );
    }
    // The complex scalars go through the normalized record slots (two doubles); the arrays do not.
    let body = function_body(&ir, "@tz.fn.Main.zgemm(");
    assert!(!body.contains("@tz.alloc"), "{body}");
}

#[test]
fn rejections_keep_the_closed_set_of_elements() {
    let extern_cases = [
        // Elements with invalid bit patterns, without a C type, or wider than C numbers.
        "extern \"f\" def f :: ref [bool] -> unit\n",
        "extern \"f\" def f :: ref [char] -> unit\n",
        "extern \"f\" def f :: ref [f16] -> unit\n",
        "extern \"f\" def f :: ref mut [i128..] -> unit\n",
        "extern \"f\" def f :: ref [i128u] -> unit\n",
        "extern \"f\" def f :: ref [f128] -> unit\n",
        "extern \"f\" def f :: ref mut [d64] -> unit\n",
        "extern \"f\" def f :: ref [Complex<i64>] -> unit\n",
        "extern \"f\" def f :: ref mut [Complex<f16>..] -> unit\n",
        "extern \"f\" def f :: ref [[f32]] -> unit\n",
        // Only the standard `Complex` is the C complex number.
        "record Pair { re: f64, im: f64 }\nextern \"f\" def f :: ref [Pair] -> unit\n",
        // A buffer result stays one of the portable buffers.
        "extern \"f\" def f :: unit -> [f32]\n",
        "extern \"f\" def f :: unit -> [Complex<f64>]\n",
        // A buffer is passed by borrow.
        "extern \"f\" def f :: [f32] -> unit\n",
    ];
    for case in extern_cases {
        let source = format!("{case}{MAIN}");
        let error = analyze(&source).expect_err(&source);
        assert_eq!(error.code, "E1008", "{source}\n{}", error.message);
        assert_eq!(
            error.kind,
            Some(DiagnosticKind::UnsupportedExternSignature.id()),
            "{source}"
        );
    }
    // W26 D10 allows native numeric buffers in callbacks; non-numeric / unsupported element buffers stay refused.
    let source = format!("extern \"f\" def f :: (ref [bool] -> unit) -> unit\n{MAIN}");
    assert_eq!(analyze(&source).expect_err(&source).code, "E1008");
    let source = format!("extern \"f\" def f :: (ref [f16] -> unit) -> unit\n{MAIN}");
    assert_eq!(analyze(&source).expect_err(&source).code, "E1008");

    let export_cases = [
        "export def f :: ref [Complex<f64>] -> f64\nfn f _ = 0.0\n",
        "export def f :: ref [Complex<f32>] -> f32\nfn f _ = 0.0f32\n",
        "export def f :: ref mut [f32..] -> unit\nfn f _ = ()\n",
        "export def f :: ref [bool] -> i32\nfn f _ = 0i32\n",
        "export def f :: ref [f16] -> i32\nfn f _ = 0i32\n",
        "export def f :: ref [i128] -> i32\nfn f _ = 0i32\n",
        "export def f :: ref [f128] -> i32\nfn f _ = 0i32\n",
        "export def f :: ref [d64] -> i32\nfn f _ = 0i32\n",
        "export def f :: i32 -> [f32]\nfn f _ = [1.0f32]\n",
        "export def f :: i32 -> [i32]\nfn f _ = [1i32]\n",
        "export def f :: [f32] -> i32\nfn f _ = 0i32\n",
    ];
    for source in export_cases {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, "E1008", "{source}\n{}", error.message);
        assert_eq!(
            error.kind,
            Some(DiagnosticKind::UnsupportedExportSignature.id()),
            "{source}"
        );
    }
}

#[test]
fn wasm_rejects_reached_numeric_buffers_and_allows_unreached() {
    let dir = std::env::temp_dir().join(format!("tz-nc12-wasm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    let reached = [
        "extern \"f\" def f :: ref [f32] -> f32\nexport def run :: i32 -> i32\nfn run _v = { let _ = f (ref [1.0f32]); 0i32 }\n",
        "extern \"f\" def f :: ref [i8] -> i32\nexport def run :: i32 -> i32\nfn run _v = f (ref [1i8])\n",
        "extern \"f\" def f :: ref [i64u] -> i32\nexport def run :: i32 -> i32\nfn run _v = f (ref [1i64u])\n",
        "extern \"f\" def f :: ref [Complex<f64>] -> i32\nexport def run :: i32 -> i32\nfn run _v = f (ref [Complex { re: 1.0, im: 2.0 }])\n",
        "extern \"f\" def f :: ref mut [Complex<f32>..] -> i32\nexport def run :: i32 -> i32\nfn run _v = { let mut z = [Complex { re: 1.0f32, im: 2.0f32 }]; f (ref mut z[0..<1]) }\n",
        // An export that takes a buffer which only native targets pass.
        "export def run :: ref [f32] -> i32\nfn run xs = Array.length xs as i32\n",
        "export def run :: ref [i32] -> i32\nfn run xs = Array.length xs as i32\n",
        "export def run :: ref [i64u] -> i32\nfn run xs = Array.length xs as i32\n",
    ];
    for (idx, source) in reached.into_iter().enumerate() {
        let module =
            analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let err = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap_err();
        assert_eq!(err.code, "E1008", "{source}\n{err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::AbiNativeOnly.id()),
            "{source}"
        );
        // The refusal comes before the JavaScript descriptors, which know the portable buffers only.
        let src_path = dir.join(format!("Case{idx}.tz"));
        fs::write(&src_path, source).unwrap();
        let out_js = dir.join(format!("out{idx}.mjs"));
        let bindings = Command::new(bin)
            .args([
                "build",
                src_path.to_str().unwrap(),
                "--target",
                "wasm32",
                "--emit",
                "bindings-js",
                "--no-cache",
                "-o",
                out_js.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!bindings.status.success(), "{source}");
        let stderr = String::from_utf8_lossy(&bindings.stderr);
        assert!(stderr.contains("E1008"), "{source}\n{stderr}");
        assert!(!stderr.contains("panicked"), "{source}\n{stderr}");
    }

    // An extern that the program does not reach makes no import, so WASM accepts the program.
    let unreached = "@count(1, none)\nextern \"unused\" def unused :: ref [Complex<f64>] -> ref mut [f32..] -> i32\nexport def run :: i32 -> i32\nfn run x = x + 1i32\n";
    let module = analyze(unreached).unwrap();
    llvm::emit_target(&module, llvm::Entry::Library, true)
        .expect("an unreached native-only extern is ignored on WASM");
    // The portable buffers of an export stay on WASM.
    let portable = "export def run :: ref [f64] -> ref [i64] -> ref [ubyte] -> i32\nfn run a b c = (Array.length a + Array.length b + Array.length c) as i32\n";
    let module = analyze(portable).unwrap();
    llvm::emit_target(&module, llvm::Entry::Library, true)
        .expect("the portable export buffers stay on WASM");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn exports_take_shared_arrays_of_every_number_type() {
    let source = r#"
export def sum_f32 :: ref [f32] -> f32
fn sum_f32 xs = Array.fold (\acc x -> acc + x) 0.0f32 xs

export def count_all :: ref [i8] -> ref [i16] -> ref [i32] -> ref [i16u] -> ref [i32u] -> ref [i64u] -> i64
fn count_all a b c d e f =
    Array.length a + Array.length b + Array.length c + Array.length d + Array.length e + Array.length f
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    assert!(
        ir.contains("@tz_sum_f32(ptr %arg0_ptr, i64 %arg0_len)"),
        "{ir}"
    );
    assert!(
        ir.contains(
            "@tz_count_all(ptr %arg0_ptr, i64 %arg0_len, ptr %arg1_ptr, i64 %arg1_len, ptr %arg2_ptr, i64 %arg2_len, ptr %arg3_ptr, i64 %arg3_len, ptr %arg4_ptr, i64 %arg4_len, ptr %arg5_ptr, i64 %arg5_len)"
        ),
        "{ir}"
    );
    // The wrapper borrows the storage of the host: it checks the length and the alignment of
    // the element (4 bytes for `float`) and allocates nothing.
    let body = function_body(&ir, "@tz_sum_f32(");
    assert!(!body.contains("@tz.alloc"), "{body}");
    assert!(
        body.contains(&format!("icmp ule i64 %arg0_len, {}", i64::MAX as u64 / 4)),
        "{body}"
    );
    assert!(body.contains("mul i64 %arg0_len, 4"), "{body}");

    let header = llvm::header(&module);
    assert!(
        header.contains("float tz_sum_f32(const float *arg0_ptr, int64_t arg0_len);"),
        "{header}"
    );
    assert!(
        header.contains(
            "int64_t tz_count_all(const int8_t *arg0_ptr, int64_t arg0_len, const int16_t *arg1_ptr, int64_t arg1_len, const int32_t *arg2_ptr, int64_t arg2_len, const uint16_t *arg3_ptr, int64_t arg3_len, const uint32_t *arg4_ptr, int64_t arg4_len, const uint64_t *arg5_ptr, int64_t arg5_len);"
        ),
        "{header}"
    );
    // The shared descriptors of the header do not change: a result is still a portable buffer.
    assert!(!header.contains("tsuzuri_f32_buffer"), "{header}");
    assert!(header.contains("tsuzuri_f64_buffer"), "{header}");
}

#[test]
fn header_prototypes_name_the_c_element_types() {
    let source = r#"
@count(3, i32)
extern def host_mix :: ref [f32] -> ref mut [f32..] -> ref [i8] -> ref mut [i16] -> ref [i64u] -> f32

@count(1, none)
extern def host_complex :: ref [Complex<f32>] -> ref mut [Complex<f64>..] -> ref Complex<f64> -> unit

export def keep :: i32 -> i32
fn keep x = x
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let header = llvm::header(&module);
    assert!(
        header.contains(
            "float tsuzuri_host_Main_host_mix(const float *arg0_ptr, int64_t arg0_len, float *arg1_ptr, int64_t arg1_len, const int8_t *arg2_ptr, int32_t arg2_len, int16_t *arg3_ptr, int64_t arg3_len, const uint64_t *arg4_ptr, int64_t arg4_len);"
        ),
        "{header}"
    );
    // A complex buffer is a pointer to its first `float` or `double`; the length counts the
    // complex numbers (pairs). One complex number is the normalized record.
    assert!(
        header.contains(
            "void tsuzuri_host_Main_host_complex(const float *arg0_ptr, double *arg1_ptr, int64_t arg1_len, const tz_record_7Complex_7Complex_T3_663634 *arg2);"
        ),
        "{header}"
    );
}
