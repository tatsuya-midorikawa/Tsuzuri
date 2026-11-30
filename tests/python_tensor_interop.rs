use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::json;
use tsuzuri::{bindings, check::CheckedModule, driver::Project, llvm};

fn temp_project(tag: &str, main_tz: &str) -> (std::path::PathBuf, Project) {
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri-py-tensor-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let main_path = dir.join("Main.tz");
    fs::write(&main_path, main_tz).unwrap();
    let project = Project::load(&main_path).unwrap();
    (dir, project)
}

fn check_ok(tag: &str, main_tz: &str) -> (std::path::PathBuf, CheckedModule) {
    let (dir, project) = temp_project(tag, main_tz);
    let module = project
        .analyze()
        .expect("expected valid tensor export module");
    (dir, module)
}

fn module_uses_tensor(module: &CheckedModule) -> bool {
    let types = module.types();
    module.functions.iter().any(|f| {
        f.exported
            && tsuzuri::abi::uses_tensor_abi(&f.signature.parameters, &f.signature.result, &types)
    })
}

#[test]
fn all_thirteen_tensor_element_types_emit_deterministic_headers_ir_and_python_bindings() {
    let src = r#"
export def roundtrip_i8 :: ref Tensor.View<i8> -> Tensor<i8>
fn roundtrip_i8 v = Tensor.to_tensor v

export def roundtrip_i16 :: ref Tensor.View<i16> -> Tensor<i16>
fn roundtrip_i16 v = Tensor.to_tensor v

export def roundtrip_i32 :: ref Tensor.View<i32> -> Tensor<i32>
fn roundtrip_i32 v = Tensor.to_tensor v

export def roundtrip_i64 :: ref Tensor.View<i64> -> Tensor<i64>
fn roundtrip_i64 v = Tensor.to_tensor v

export def roundtrip_ubyte :: ref Tensor.View<ubyte> -> Tensor<ubyte>
fn roundtrip_ubyte v = Tensor.to_tensor v

export def roundtrip_i16u :: ref Tensor.View<i16u> -> Tensor<i16u>
fn roundtrip_i16u v = Tensor.to_tensor v

export def roundtrip_i32u :: ref Tensor.View<i32u> -> Tensor<i32u>
fn roundtrip_i32u v = Tensor.to_tensor v

export def roundtrip_i64u :: ref Tensor.View<i64u> -> Tensor<i64u>
fn roundtrip_i64u v = Tensor.to_tensor v

export def roundtrip_f32 :: ref Tensor.View<f32> -> Tensor<f32>
fn roundtrip_f32 v = Tensor.to_tensor v

export def roundtrip_f64 :: ref Tensor.View<f64> -> Tensor<f64>
fn roundtrip_f64 v = Tensor.to_tensor v

export def roundtrip_bool :: ref Tensor.View<bool> -> Tensor<bool>
fn roundtrip_bool v = Tensor.to_tensor v

export def roundtrip_c32 :: ref Tensor.View<Complex<f32>> -> Tensor<Complex<f32>>
fn roundtrip_c32 v = Tensor.to_tensor v

export def roundtrip_c64 :: ref Tensor.View<Complex<f64>> -> Tensor<Complex<f64>>
fn roundtrip_c64 v = Tensor.to_tensor v
"#;
    let (dir, module) = check_ok("all13", src);
    assert!(module_uses_tensor(&module));

    let header1 = llvm::header(&module);
    let header2 = llvm::header(&module);
    assert_eq!(header1, header2, "C header emission must be deterministic");

    let ir1 = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    let ir2 = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(ir1, ir2, "LLVM IR emission must be deterministic");

    let py1 = bindings::python(&module, "tensorlib", false);
    let py2 = bindings::python(&module, "tensorlib", false);
    assert_eq!(py1, py2, "Python bindings emission must be deterministic");

    let py_trap = bindings::python(&module, "tensorlib", true);
    assert!(py_trap.contains("tsuzuri_try_roundtrip_f64"));
    assert!(py1.contains("def from_dlpack("));
    assert!(py1.contains("def __dlpack__("));
    assert!(py1.contains("PyObject_GetBuffer"));

    for suffix in [
        "i8",
        "i16",
        "i32",
        "i64",
        "ubyte",
        "i16u",
        "i32u",
        "i64u",
        "f32",
        "f64",
        "bool",
        "complex_f32",
        "complex_f64",
    ] {
        assert!(
            header1.contains(&format!("typedef struct tsuzuri_tensor_view_{suffix}")),
            "missing view struct for {suffix}"
        );
        assert!(
            header1.contains(&format!("typedef struct tsuzuri_tensor_buffer_{suffix}")),
            "missing buffer struct for {suffix}"
        );
        assert!(
            header1.contains(&format!(
                "void tsuzuri_free_tensor_{suffix}(tsuzuri_tensor_buffer_{suffix} *buffer);"
            )),
            "missing free function declaration for {suffix}"
        );
        assert!(
            ir1.contains(&format!("define weak void @tsuzuri_free_tensor_{suffix}(")),
            "missing free function IR definition for {suffix}"
        );
    }

    let table = bindings::table(&module);
    let find_export = |name: &str| {
        table["exports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry[0] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        find_export("roundtrip_f64"),
        json!(["roundtrip_f64", ["tensor_view:f64"], "tensor:f64"])
    );
    assert_eq!(
        find_export("roundtrip_c64"),
        json!([
            "roundtrip_c64",
            ["tensor_view:complex_f64"],
            "tensor:complex_f64"
        ])
    );

    // WASM rejects tensor exports with E1008 AbiNativeOnly.
    let wasm_err = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err.code, "E1008");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn non_tensor_modules_omit_all_tensor_declarations_and_helpers() {
    let fixture = Project::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bindings/Main.tz"),
    )
    .unwrap()
    .analyze()
    .unwrap();
    assert!(!module_uses_tensor(&fixture));
    let header = llvm::header(&fixture);
    assert!(!header.contains("tsuzuri_tensor_"));
    assert!(!header.contains("tsuzuri_free_tensor_"));
    let py = bindings::python(&fixture, "native", false);
    assert!(!py.contains("TensorBuffer"));
    assert!(!py.contains("from_dlpack"));
}

#[test]
fn unsupported_tensor_element_and_direction_combinations_report_e1008() {
    let cases = [
        (
            "string_view",
            "export def bad :: ref Tensor.View<string> -> i64\nfn bad v = v.offset\n",
        ),
        (
            "string_owned",
            "export def bad :: i64 -> Tensor<string>\nfn bad _ = Tensor.of_array [1] [\"a\"]\n",
        ),
        (
            "owned_param",
            "export def bad :: Tensor<f64> -> i64\nfn bad t = Array.length (Tensor.as_array (ref t))\n",
        ),
        (
            "ref_owned_param",
            "export def bad :: ref Tensor<f64> -> i64\nfn bad t = Array.length (Tensor.as_array t)\n",
        ),
        (
            "view_return",
            "export def bad { r } :: ref { r } [f64] -> Tensor.View<f64> { r }\nfn bad xs = Tensor.borrow [xs.length] xs\n",
        ),
        (
            "extern_tensor",
            "extern \"c_fn\" def c_fn :: ref Tensor.View<f64> -> i64\nexport def entry :: i64 -> i64\nfn entry x = x\n",
        ),
    ];
    for (name, src) in cases {
        let (dir, project) = temp_project(name, src);
        let err = project
            .analyze()
            .err()
            .unwrap_or_else(|| panic!("case {name} should fail with E1008"));
        assert_eq!(err.code, "E1008", "case {name} expected E1008, got {err:?}");
        let _ = fs::remove_dir_all(dir);
    }
}
