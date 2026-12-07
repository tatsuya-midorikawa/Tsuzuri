//! A23 Phase 1: `Int.wrapping_add`, `wrapping_sub`, `wrapping_mul` and `wrapping_neg` name the
//! wrapping that the operators do silently. A full application is the operator's one instruction,
//! without `nsw` or `nuw`; a function value uses the builtin's body.

use tsuzuri::{analyze, check::Type, llvm};

const WIDTHS: [u16; 5] = [8, 16, 32, 64, 128];

#[test]
fn wrapping_functions_exist_for_every_width_and_sign() {
    for bits in WIDTHS {
        for signed in [true, false] {
            let ty = format!("i{bits}{}", if signed { "" } else { "u" });
            let mut functions = vec!["wrapping_add", "wrapping_sub", "wrapping_mul"];
            if signed {
                functions.push("wrapping_neg");
            }
            for function in functions {
                let source = if function == "wrapping_neg" {
                    format!("Int.{function} 5{ty}")
                } else {
                    format!("Int.{function} 5{ty} 6{ty}")
                };
                let module = analyze(&source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
                assert_eq!(
                    module.functions[module.entry.unwrap()].signature.result,
                    Type::Integer(bits, signed),
                    "{source}"
                );
            }
        }
    }
    // A partial application is a function value of the same type.
    analyze("let add_one = Int.wrapping_add 1i8\nadd_one 127i8").unwrap();
    analyze("def negate :: SignedInteger<'a> => 'a -> 'a = \\value -> Int.wrapping_neg value")
        .unwrap();
}

#[test]
fn wrapping_neg_rejects_unsigned_integers() {
    for source in [
        "Int.wrapping_neg 5i32u",
        "Int.wrapping_neg 0i8u",
        "def negate :: i64u -> i64u = \\value -> Int.wrapping_neg value",
    ] {
        let error = analyze(source).expect_err(source);
        assert!(
            matches!(error.code, "E1005" | "E1015"),
            "{source}\n{}: {}",
            error.code,
            error.message
        );
    }
    let error = analyze("Int.wrapping_neg 5i32u").unwrap_err();
    assert_eq!(error.code, "E1005", "{}", error.message);
    assert!(error.message.contains("SignedInteger"), "{}", error.message);
}

#[test]
fn wrapping_functions_reject_mixed_float_and_wrong_arity_arguments() {
    for (source, code) in [
        ("Int.wrapping_add 5i32 6i8", "E1003"),
        ("Int.wrapping_add 5.0 6.0", "E1005"),
        ("Int.wrapping_mul 5.0f32 6.0f32", "E1005"),
        ("Int.wrapping_neg 5.0", "E1005"),
        ("def f :: i32 -> i32 = \\a -> Int.wrapping_add a", "E1003"),
        ("Int.wrapping_sub 1i64 2i64 3i64", "E1003"),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// The text of the function `name` (without the `@`), from its `define` line to its closing brace.
fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let head = format!(" @{name}(");
    let start = ir
        .match_indices("\ndefine ")
        .map(|(at, _)| at + 1)
        .find(|at| {
            ir[*at..]
                .lines()
                .next()
                .is_some_and(|line| line.contains(&head))
        })
        .unwrap_or_else(|| panic!("no function {name}"));
    let end = start + ir[start..].find("\n}\n").expect("closing brace") + 2;
    &ir[start..end]
}

#[test]
fn wrapping_calls_are_inline_instructions() {
    for (function, instruction, unary) in [
        ("wrapping_add", "add i32 ", false),
        ("wrapping_sub", "sub i32 ", false),
        ("wrapping_mul", "mul i32 ", false),
        ("wrapping_neg", "sub i32 0, ", true),
    ] {
        let source = if unary {
            format!("export def f :: i32 -> i32 = \\a -> Int.{function} a")
        } else {
            format!("export def f :: i32 -> i32 -> i32 = \\a b -> Int.{function} a b")
        };
        let module = analyze(&source).unwrap();
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let body = function_body(&ir, "tz.fn.Main.f");
            assert!(body.contains(instruction), "{function}:\n{body}");
            assert!(!body.contains("@tz.builtin.Int."), "{function}:\n{body}");
            assert!(
                !body.contains(" nsw") && !body.contains(" nuw"),
                "{function}:\n{body}"
            );
            assert!(
                !ir.contains(&format!("@tz.builtin.Int.{function}")),
                "{function}"
            );
            assert!(llvm::duplicate_declarations(&ir).is_empty());
        }
    }
    // A function value is a `$builtin` wrapper that applies the builtin fully, so its body is
    // the same single instruction, and no call of `@tz.builtin.Int.wrapping_*` remains.
    let module = analyze(
        "export def f :: i32 -> i32 = \\a ->\n    let g = Int.wrapping_add 1i32\n    g a\n\
         export def h :: i32 -> i32 = \\a ->\n    let n = Int.wrapping_neg\n    n a\n",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for (function, instruction) in [
            ("wrapping_add", "add i32 "),
            ("wrapping_neg", "sub i32 0, "),
        ] {
            let head = format!("@tz.fn.$builtin.Int.{function}.");
            let start = ir
                .match_indices("\ndefine ")
                .map(|(at, _)| at + 1)
                .find(|at| {
                    ir[*at..]
                        .lines()
                        .next()
                        .is_some_and(|line| line.contains(&head))
                })
                .unwrap_or_else(|| panic!("no wrapper of {function}:\n{ir}"));
            let end = start + ir[start..].find("\n}\n").unwrap();
            let body = &ir[start..end];
            assert!(body.contains(instruction), "{body}");
            assert!(!body.contains(" nsw") && !body.contains(" nuw"), "{body}");
        }
        assert!(!ir.contains("@tz.builtin.Int.wrapping_"), "{ir}");
    }
}

#[test]
fn bool_hints_type_check_effects_and_reserved_module() {
    // Pure + all effect attributes accept Bool.likely / Bool.unlikely and std::Bool.* paths.
    tsuzuri::analyze(
        "@no_alloc\n@no_copy\n@no_trap\n@terminates\n\
         pure def hinted :: bool -> bool -> bool\n\
         fn hinted a b = Bool.likely a && std::Bool.unlikely b\n\
         let f: bool -> bool = Bool.likely\n\
         let g: bool -> bool = Bool.unlikely\n\
         hinted (f true) (g false)\n",
    )
    .unwrap();

    // Non-bool arguments and wrong arity are rejected.
    for (source, code) in [
        ("Bool.likely 1", "E1003"),
        ("Bool.unlikely \"yes\"", "E1003"),
        ("Bool.likely true false", "E1006"),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }

    // `Bool` is a reserved builtin module name.
    let reserved = tsuzuri::analyze_modules(&[
        ("Main.tz", "0"),
        ("Bool.tz", "def likely :: bool -> bool = \\b -> b"),
    ])
    .expect_err("Bool.tz must be rejected as reserved");
    assert_eq!(reserved.code, "E1011", "{}", reserved.message);
}

#[test]
fn bool_hints_lower_to_llvm_expect_and_keep_unused_ir_clean() {
    let source = "\
export def direct :: bool -> bool -> i64 = \\a b ->
    if Bool.likely a && Bool.unlikely b then 1 else 2
export def piped :: bool -> i64 = \\a ->
    if (a |> Bool.unlikely) then 10 else 20
export def higher :: i64 -> i64 = \\n ->
    let xs = [n == 0, n != 0]
    let mapped = Array.map Bool.likely (ref xs)
    let listed = List.map Bool.unlikely [|true, false|]
    let first = match listed with | [|h, _|] -> h | _ -> false
    if mapped[0] && first then 1 else 0
";
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "IR must be deterministic"
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        assert_eq!(
            ir.matches("declare i1 @llvm.expect.i1(i1, i1)").count(),
            1,
            "{ir}"
        );
        let direct = function_body(&ir, "tz.fn.Main.direct");
        assert!(
            direct.contains("call i1 @llvm.expect.i1(i1 ") && direct.contains(", i1 true)"),
            "{direct}"
        );
        assert!(
            direct.contains("call i1 @llvm.expect.i1(i1 ") && direct.contains(", i1 false)"),
            "{direct}"
        );
        let piped = function_body(&ir, "tz.fn.Main.piped");
        assert!(
            piped.contains("call i1 @llvm.expect.i1(i1 ") && piped.contains(", i1 false)"),
            "{piped}"
        );
        assert!(!ir.contains("@tz.builtin.Bool."), "{ir}");
    }

    // D12: combining Bool.likely with overflow-report (which also declares @llvm.expect.i1) yields 1 declaration.
    let overflow_src = "export def both :: i32 -> i32 -> i32 = \\a b -> if Bool.unlikely (a == b) then a + b else a\n";
    let overflow_mod = analyze(overflow_src).unwrap();
    let _scope = tsuzuri::overflow::Scope::enter(vec![tsuzuri::overflow::Source {
        path: "./Main.tz".into(),
        text: overflow_src.into(),
        reported: true,
    }]);
    let overflow_ir = llvm::emit_target(&overflow_mod, llvm::Entry::Library, false).unwrap();
    assert!(
        llvm::duplicate_declarations(&overflow_ir).is_empty(),
        "{overflow_ir}"
    );
    assert_eq!(
        overflow_ir
            .matches("declare i1 @llvm.expect.i1(i1, i1)")
            .count(),
        1,
        "{overflow_ir}"
    );
    drop(_scope);

    // Unused code must not declare @llvm.expect.i1.
    let plain = analyze("export def f :: bool -> i64 = \\b -> if b then 1 else 2\n").unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&plain, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("llvm.expect"), "{ir}");
    }

    // Verify LLVM's LowerExpectIntrinsic lowers @llvm.expect.i1 into branch_weights metadata.
    let opt_src = "export def branch :: bool -> i64 = \\c -> if Bool.unlikely c then 1 else 2\n";
    let opt_mod = analyze(opt_src).unwrap();
    let opt_ir = llvm::emit_target(&opt_mod, llvm::Entry::Library, false).unwrap();
    let clang = std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".to_owned());
    let opt_candidates = [
        std::path::Path::new(&clang)
            .parent()
            .map(|dir| dir.join("opt")),
        Some(std::path::PathBuf::from("opt")),
        Some(std::path::PathBuf::from("/opt/homebrew/opt/llvm/bin/opt")),
    ];
    let opt_bin = opt_candidates.into_iter().flatten().find(|candidate| {
        std::process::Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if let Some(opt_bin) = opt_bin {
        let mut child = std::process::Command::new(&opt_bin)
            .args(["-passes=function(lower-expect)", "-S"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(opt_ir.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "opt failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lowered = String::from_utf8(out.stdout).unwrap();
        assert!(
            lowered.contains("!prof") && lowered.contains("\"branch_weights\""),
            "lower-expect did not attach branch_weights:\n{lowered}"
        );
    }
}

#[test]
fn bool_hints_run_identically_on_native_and_wasm_at_o0_and_o3() {
    let source = "\
const C_T1: bool = Bool.likely true
const C_F1: bool = Bool.likely false
const C_T2: bool = Bool.unlikely true
const C_F2: bool = Bool.unlikely false
const def const_pair :: bool -> bool = \\b -> Bool.likely b || Bool.unlikely b

export def checksum :: own i64 -> i64
fn checksum seed =
    let mut acc = seed
    if Bool.likely true then acc = acc + 1 else acc = acc + 1000
    if Bool.likely false then acc = acc + 1000 else acc = acc + 2
    if Bool.unlikely true then acc = acc + 4 else acc = acc + 1000
    if Bool.unlikely false then acc = acc + 1000 else acc = acc + 8
    if (true |> Bool.likely) && not (false |> Bool.unlikely) then acc = acc + 16
    if C_T1 && not C_F1 && C_T2 && not C_F2 && const_pair true && not (const_pair false) then acc = acc + 32
    // Short-circuit must be preserved when combining with Bool.likely / Bool.unlikely:
    // the RHS divides by `seed` (0) and would trap if evaluated.
    let sc1 = Bool.likely false && (1 / seed == 0)
    let sc2 = Bool.unlikely true || (1 / seed == 0)
    if not sc1 && sc2 then acc = acc + 64
    // Higher-order positions: Array.map, List.map, composition.
    let xs = [true, false, true, false]
    let m1 = Array.map Bool.likely (ref xs)
    let m2 = List.map Bool.unlikely [|false, true|]
    let comp = Bool.likely >> Bool.unlikely
    if m1[0] && not m1[1] && m1[2] && not m1[3] && comp true && not (comp false) then acc = acc + 128
    match m2 with
    | [|false, true|] -> acc = acc + 256
    | _ -> ()
    acc

checksum 0
";
    let expected = "511";
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("scratch")
        .join(format!("f24-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Main.tz"), source).unwrap();

    let wasm_runner = "const fs = require('node:fs');\n\
        WebAssembly.instantiate(fs.readFileSync(process.argv[1]), {}).then(({ instance }) => {\n\
          console.log(String(instance.exports.tz_checksum(0n)));\n\
        }).catch((e) => { console.error(e); process.exit(1); });";

    for opt in ["-O0", "-O3"] {
        let native = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", opt, dir.to_str().unwrap()])
            .env("TSUZURI_CACHE_DIR", "")
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "native {opt} failed:\n{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).trim(),
            expected,
            "native {opt}"
        );

        let wasm_path = dir.join(format!("out{opt}.wasm"));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                opt,
                "--target",
                "wasm32-unknown-unknown",
                dir.to_str().unwrap(),
                "-o",
                wasm_path.to_str().unwrap(),
            ])
            .env("TSUZURI_CACHE_DIR", "")
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm {opt} build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let wasm_out = std::process::Command::new("node")
            .args(["-e", wasm_runner, wasm_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            wasm_out.status.success(),
            "wasm {opt} run failed:\n{}",
            String::from_utf8_lossy(&wasm_out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&wasm_out.stdout).trim(),
            expected,
            "wasm {opt}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
