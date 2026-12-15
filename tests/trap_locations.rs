use tsuzuri::{
    diagnostic::Span,
    trap::{TrapKind, TrapSite, TrapSource, side_table},
};

#[test]
fn emitted_guards_record_source_sites_without_success_path_reports() {
    let source = "export def divide :: i64 -> i64 -> i64\nfn divide left right = left / right\nexport def bound :: i64 -> i64\nfn bound index = { let values = [1, 2]; values[index] }\nexport def verify :: bool -> unit\nfn verify flag = assert flag";
    let module = tsuzuri::analyze(source).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let options = tsuzuri::llvm::EmitOptions {
            entry: tsuzuri::llvm::Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        };
        let ordinary = tsuzuri::llvm::emit_with_options(&module, options).unwrap();
        assert_eq!(
            ordinary,
            tsuzuri::llvm::emit_target(&module, options.entry, wasm).unwrap()
        );
        let first = tsuzuri::llvm::emit_with_trap_info(&module, options, &sources).unwrap();
        let second = tsuzuri::llvm::emit_with_trap_info(&module, options, &sources).unwrap();
        assert_eq!(first.ir, second.ir);
        assert_eq!(first.trap_sites, second.trap_sites);
        for kind in [
            TrapKind::Assert,
            TrapKind::IntegerDivisionByZero,
            TrapKind::IntegerDivisionOverflow,
            TrapKind::BoundsCheck,
        ] {
            assert!(
                first.trap_sites.iter().any(|site| site.kind == kind),
                "{kind:?}"
            );
        }
        assert!(first.ir.contains("@tz.trap.report"));
        assert!(!first.ir.contains("!tz.site"));
        assert!(!ordinary.contains("@tz.trap.report"));
        if wasm {
            assert!(first.ir.contains("@tsuzuri_trap_site"));
        }

        let text =
            "def observe :: string -> i64\nfn observe value = (str (\n  value + \"xyz\"\n)).length";
        let module = tsuzuri::analyze(text).unwrap();
        fn concatenation(expression: &tsuzuri::check::TypedExpr) -> Option<Span> {
            if matches!(
                expression.kind,
                tsuzuri::check::TypedExprKind::Binary(tsuzuri::syntax::BinaryOp::Add, ..)
            ) {
                return Some(expression.span);
            }
            expression.children().into_iter().find_map(concatenation)
        }
        let span = concatenation(
            &module
                .functions
                .iter()
                .find(|function| function.name == "observe")
                .unwrap()
                .body,
        )
        .unwrap();
        let emitted = tsuzuri::llvm::emit_with_trap_info(
            &module,
            options,
            &[TrapSource {
                path: "Main.tz",
                text,
            }],
        )
        .unwrap();
        for kind in [TrapKind::StringConcatOverflow, TrapKind::AllocationSize] {
            let sites: Vec<_> = emitted
                .trap_sites
                .iter()
                .filter(|site| site.kind == kind)
                .collect();
            assert!(!sites.is_empty(), "{kind:?}");
            assert!(
                sites.iter().all(|site| site.span == span),
                "{kind:?}: {sites:?}, expected {span:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn run_reports_stack_overflow() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-stack-cli-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    // The multiplication keeps the recursion non-tail, so LLVM cannot turn it into a loop.
    fs::write(
        root.join("Main.tz"),
        "def rec depth :: i64 -> i64\nfn rec depth n = if n == 0 then 0 else depth (n - 1) * 3 + n\n\nexport def deep :: i64 -> i64\nfn deep n = depth n\n\ndeep 100000000\n",
    )
    .unwrap();
    for optimization in ["-O0", "-O3"] {
        for json in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
            command.arg("run").arg(&root);
            if json {
                command.arg("--json");
            }
            let result = command.arg(optimization).output().unwrap();
            assert_eq!(result.status.code(), Some(1));
            let stderr = String::from_utf8(result.stderr).unwrap();
            assert!(stderr.contains("E2005"), "{stderr}");
            // The executable reports the overflow itself (E14 Phase 3), where the driver used to infer it
            // from the signal alone; --json carries that report in the diagnostic.
            assert!(stderr.contains("trap: stack overflow"), "{stderr}");
            if !json {
                assert!(
                    stderr.contains("stack overflow: the stack was exhausted by deep recursion"),
                    "{stderr}"
                );
            }
            assert!(!stderr.contains("probably"), "{stderr}");
            assert!(!stderr.contains("may have trapped"), "{stderr}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn trap_table_is_deterministic_and_uses_the_source_map() {
    let sources = [
        TrapSource {
            path: "Main.tz",
            text: "42",
        },
        TrapSource {
            path: "quoted\"file.tz",
            text: "let value = 1\nassert false",
        },
    ];
    let sites = [TrapSite {
        id: 1,
        kind: TrapKind::Assert,
        span: Span::new(14, 26).in_source(1),
    }];
    let table = side_table(&sites, &sources).unwrap();
    assert_eq!(table, side_table(&sites, &sources).unwrap());
    assert!(table.contains("\"kind\":\"assertion failed\""));
    assert!(table.contains("\"path\":\"quoted\\\"file.tz\""));
    assert!(table.contains("\"line\":2,\"column\":1"));
    assert_eq!(
        sites[0].message(&sources).unwrap(),
        "trap: assertion failed at quoted\"file.tz:2:1"
    );
    assert!(side_table(&sites, &[]).is_err());
}

#[test]
fn typed_builtins_keep_guard_kinds_and_user_call_sites() {
    let source = "export def replace :: i64 -> i64\nfn replace index = { let values = Array.__set index 3 [1, 2]; values.length }\nexport def reserve :: i64 -> i64\nfn reserve count = { let values: Vec<i64> = Vec.with_cap count; Vec.len (ref values) }\nexport def decode :: i64 -> i64\nfn decode index = { let text = u8\"text\"; match Utf8String.decode_at index (ref text) with | (_, next) -> next }\nexport def units :: i64\nfn units = (String.of_u16 [1i16u]).length";
    let module = tsuzuri::analyze(source).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let output = tsuzuri::llvm::emit_with_trap_info(
        &module,
        tsuzuri::llvm::EmitOptions {
            entry: tsuzuri::llvm::Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        },
        &sources,
    )
    .unwrap();
    for (kind, expression) in [
        (TrapKind::BoundsCheck, "Array.__set index 3 [1, 2]"),
        (TrapKind::AllocationSize, "Vec.with_cap count"),
        (
            TrapKind::BoundsCheck,
            "Utf8String.decode_at index (ref text)",
        ),
        (TrapKind::AllocationSize, "String.of_u16 [1i16u]"),
    ] {
        assert!(
            output.trap_sites.iter().any(|site| site.kind == kind
                && source[site.span.start..site.span.end].contains(expression)),
            "{kind:?}: {:?}",
            output.trap_sites
        );
    }
}

#[test]
fn cli_reports_json_locations_and_preserves_failed_build_artifacts() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-trap-cli-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let source = root.join("Main.tz");
    fs::write(
        &source,
        "let message = \"before failure\"\nDebug.print message\nassert false",
    )
    .unwrap();
    for optimization in ["-O0", "-O3"] {
        let result = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("run")
            .arg(&source)
            .args(["--json", optimization])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(stderr.contains("\"code\":\"E2005\""), "{stderr}");
        assert!(
            stderr.contains("trap: assertion failed at") && stderr.contains("Main.tz:3:1"),
            "{stderr}"
        );
        assert!(stderr.contains("before failure"));
    }
    fs::write(
        &source,
        "export def answer :: i64 -> i64\nfn answer value = 42 / value",
    )
    .unwrap();
    let output = root.join("module.wasm");
    let table = tsuzuri::driver::trap_sidecar_path(&output);
    let compile = |enabled: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .arg("build")
            .arg(&source)
            .args(["--target", "wasm32", "-o"])
            .arg(&output);
        if enabled {
            command.arg("--trap-info");
        }
        command.output().unwrap()
    };
    assert!(compile(false).status.success());
    assert!(!table.exists());
    let enabled = compile(true);
    assert!(
        enabled.status.success(),
        "{}",
        String::from_utf8_lossy(&enabled.stderr)
    );
    let original_output = fs::read(&output).unwrap();
    let original_table = fs::read(&table).unwrap();
    assert!(compile(true).status.success());
    assert_eq!(fs::read(&table).unwrap(), original_table);
    fs::write(&source, "export def answer :: i64\nfn answer = true").unwrap();
    assert!(!compile(true).status.success());
    assert_eq!(fs::read(&output).unwrap(), original_output);
    assert_eq!(fs::read(&table).unwrap(), original_table);
    fs::write(&source, "export def answer :: i64\nfn answer = 42").unwrap();
    fs::remove_file(&table).unwrap();
    fs::hard_link(&source, &table).unwrap();
    let result = compile(true);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("E2003"));
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "export def answer :: i64\nfn answer = 42"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn trap_context_preserves_collections_closures_and_parallel_abis() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-trap-runtime-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let input = root.join("Main.tz");
    let source = "export def stress :: i64\nfn stress =\n    let source = [3, 1, 2]\n    let sorted = Array.sort (ref source)\n    let linked = Array.to_list (ref sorted)\n    let mapped = List.map (\\value -> value + 1) (ref linked)\n    let values = Vec.push_owned 4 (Vec.of_array sorted)\n    let results = Parallel.init 4 (\\index -> index + 1)\n    assert (source[0] == 3)\n    List.fold (\\total value -> total + value) 0 (ref mapped) + Vec.len (ref values) + Array.sum (ref results)\n\
        export def assert_failure :: i64 -> unit\nfn assert_failure x = assert (x > 0)\n\
        export def step_failure :: i64 -> unit\nfn step_failure step = for _value in 0 .. step ..= 10 do ()\n\
        export def vec_failure :: i64 -> i64\nfn vec_failure index = { let values = Vec.push_owned 1 Vec.empty(); deref (Vec.at index (ref values)) }\n\
        stress()";
    fs::write(
        root.join("Tsuzuri.toml"),
        "[package]\nname = \"traps\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(&input, source).unwrap();
    let project = tsuzuri::driver::Project::load(&input).unwrap();
    let module = project.analyze().unwrap();
    for optimization in [0, 3] {
        let native = root.join(format!("stress-{optimization}"));
        tsuzuri::driver::build(
            &module,
            &project,
            &native,
            tsuzuri::driver::BuildOptions {
                trap_info: true,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new(&native).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "23\n");
        let wasm = root.join(format!("stress-{optimization}.wasm"));
        tsuzuri::driver::build(
            &module,
            &project,
            &wasm,
            tsuzuri::driver::BuildOptions {
                target: tsuzuri::driver::Target::Wasm32,
                emit: tsuzuri::driver::Emit::Wasm,
                trap_info: true,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let script = root.join("check.mjs");
        fs::write(&script, "import assert from 'node:assert/strict'; import {readFileSync} from 'node:fs'; const module = new WebAssembly.Module(readFileSync(process.argv[2])); assert.deepEqual(WebAssembly.Module.imports(module), []); const sites=JSON.parse(readFileSync(process.argv[2]+'.trap.json')).sites; const fresh=()=>new WebAssembly.Instance(module).exports; assert.equal(fresh().tz_stress(),23n); for(const [name,args,kind] of [['assert_failure',[0n],'assertion failed'],['step_failure',[0n],'range step is zero'],['vec_failure',[2n],'index out of bounds']]) { const api=fresh(); assert.throws(()=>api['tz_'+name](...args),WebAssembly.RuntimeError); const site=sites.find(site=>site.id===api.tsuzuri_trap_site()); assert.ok(site,name); assert.equal(site.kind,kind,name); }\n").unwrap();
        let output = Command::new("node")
            .arg(&script)
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn parallel_callbacks_report_their_source_traps() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-parallel-traps-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let input = root.join("Main.tz");
    fs::write(&input, "export def fail :: i64\nfn fail = (Parallel.init 8193 (\\index -> { assert (index != 4096); index })).length\nfail()").unwrap();
    let project = tsuzuri::driver::Project::load(&input).unwrap();
    let module = project.analyze().unwrap();
    for optimization in [0, 3] {
        let executable = root.join(format!("native-{optimization}"));
        tsuzuri::driver::build(
            &module,
            &project,
            &executable,
            tsuzuri::driver::BuildOptions {
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                trap_info: true,
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new(&executable).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("trap: assertion failed at"));
        let wasm = root.join(format!("parallel-{optimization}.wasm"));
        tsuzuri::driver::build(
            &module,
            &project,
            &wasm,
            tsuzuri::driver::BuildOptions {
                target: tsuzuri::driver::Target::Wasm32,
                emit: tsuzuri::driver::Emit::Wasm,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                trap_info: true,
                ..Default::default()
            },
        )
        .unwrap();
        let script = "const fs=require('node:fs'),assert=require('node:assert/strict');const module=new WebAssembly.Module(fs.readFileSync(process.argv[1]));assert.deepEqual(WebAssembly.Module.imports(module),[]);const api=new WebAssembly.Instance(module).exports;assert.throws(()=>api.tz_fail(),WebAssembly.RuntimeError);const sites=JSON.parse(fs.readFileSync(process.argv[1]+'.trap.json')).sites;assert.equal(sites.find(site=>site.id===api.tsuzuri_trap_site()).kind,'assertion failed');";
        let output = Command::new("node")
            .args(["-e", script])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn trap_aware_ir_executes_on_native_and_wasm_at_both_levels() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let source = "export def divide :: i64 -> i64 -> i64\nfn divide left right = left / right\n\
        export def bound :: i64 -> i64\nfn bound index = { let values = [1, 2]; values[index] }\n\
        export def verify :: bool -> unit\nfn verify flag = assert flag\n\
        export def indirect :: bool -> unit\nfn indirect flag = { let check = assert; check flag }\n\
        export def allocate :: i64 -> i64\nfn allocate length = { let values = new [i64](length, index -> index); values.length }\n\
        export def soft :: i64 -> i64\nfn soft number = { let text = str (number as d128); let parsed: Maybe<d128> = Parse.parse (ref text); Maybe.get parsed as i64 }\n\
        export def closure :: i64 -> i64\nfn closure number = { let values = new [number, number + 1]; let read = index -> values[index]; let copied = read; copied 0 + read 1 }";
    let module = tsuzuri::analyze(source).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-traps-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{command:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    let host = root.join("host.c");
    fs::write(&host, "#include <assert.h>\n#include <stdint.h>\n#include <stdbool.h>\nextern int64_t tz_divide(int64_t,int64_t), tz_bound(int64_t), tz_allocate(int64_t), tz_soft(int64_t), tz_closure(int64_t);\nextern void tz_verify(bool), tz_indirect(bool);\nint main(int argc,char **argv) { if(argc==1) { assert(tz_divide(84,2)==42); assert(tz_bound(1)==2); tz_verify(true); tz_indirect(true); assert(tz_allocate(2)==2); assert(tz_soft(42)==42); assert(tz_closure(20)==41); return 0; } switch(argv[1][0]) { case '0': tz_verify(false); break; case '1': tz_divide(1,0); break; case '2': tz_divide(INT64_MIN,-1); break; case '3': tz_bound(2); break; case '4': tz_allocate(-1); break; case '5': tz_indirect(false); break; } return 9; }").unwrap();
    let native_ir = root.join("native.ll");
    let native = tsuzuri::llvm::emit_with_trap_info(
        &module,
        tsuzuri::llvm::EmitOptions {
            entry: tsuzuri::llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        },
        &sources,
    )
    .unwrap()
    .ir;
    // MSVC has no compiler-rt for the 128-bit division that `d128` needs (`__udivti3`, `__umodti3`), so a
    // Windows build appends the same helpers that `windows_abi` does.
    let native = if cfg!(windows) {
        format!(
            "{native}\n{}",
            tsuzuri::llvm::windows_i128_helpers(cfg!(target_arch = "aarch64"))
        )
    } else {
        native
    };
    fs::write(&native_ir, native).unwrap();
    let wasm_ir = root.join("wasm.ll");
    let emitted = tsuzuri::llvm::emit_with_trap_info(
        &module,
        tsuzuri::llvm::EmitOptions {
            entry: tsuzuri::llvm::Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: tsuzuri::llvm::Allocator::System,
            f16: tsuzuri::llvm::F16Path::Soft,
        },
        &sources,
    )
    .unwrap();
    fs::write(
        &wasm_ir,
        format!("{}\n{}", emitted.ir, include_str!("../src/runtime/wasm.ll")),
    )
    .unwrap();
    fs::write(
        root.join("sites.json"),
        side_table(&emitted.trap_sites, &sources).unwrap(),
    )
    .unwrap();
    let script = root.join("check.mjs");
    fs::write(&script, "import assert from 'node:assert/strict'; import {readFileSync} from 'node:fs';\nconst module = new WebAssembly.Module(readFileSync(process.argv[2])); assert.deepEqual(WebAssembly.Module.imports(module), []); const sites=JSON.parse(readFileSync(process.argv[3])).sites; const fresh=()=>new WebAssembly.Instance(module).exports; const api=fresh(); assert.equal(api.tz_divide(84n,2n),42n); assert.equal(api.tz_soft(42n),42n); assert.equal(api.tz_closure(20n),41n); api.tz_indirect(1); for(const [name,args,kind] of [['verify',[0],'assertion failed'],['divide',[1n,0n],'integer division by zero'],['divide',[-9223372036854775808n,-1n],'integer division overflow'],['divide',[-9223372036854775808n,0n],'integer division by zero'],['bound',[2n],'index out of bounds'],['allocate',[-1n],'allocation size overflow'],['allocate',[3000000n],'allocation failed'],['indirect',[0],'assertion failed']]) { const api=fresh(); assert.throws(()=>api['tz_'+name](...args),WebAssembly.RuntimeError,name); const site=sites.find(site=>site.id===api.tsuzuri_trap_site()); assert.ok(site,name); assert.equal(site.kind,kind,name); assert.equal(site.path,'Main.tz'); }\n").unwrap();
    for optimization in ["-O0", "-O3"] {
        let native = root.join(format!(
            "native{optimization}{}",
            std::env::consts::EXE_SUFFIX
        ));
        run(Command::new(&clang)
            .args([optimization, "-Wno-override-module"])
            .arg(&native_ir)
            .arg(&host)
            .args(if cfg!(windows) {
                &["-o"][..]
            } else {
                &["-lm", "-o"][..]
            })
            .arg(&native));
        run(&mut Command::new(&native));
        for (index, kind) in [
            TrapKind::Assert,
            TrapKind::IntegerDivisionByZero,
            TrapKind::IntegerDivisionOverflow,
            TrapKind::BoundsCheck,
            TrapKind::AllocationSize,
            TrapKind::Assert,
        ]
        .into_iter()
        .enumerate()
        {
            let output = Command::new(&native)
                .arg(index.to_string())
                .output()
                .unwrap();
            assert!(!output.status.success());
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(
                stderr.contains(&format!("trap: {} at Main.tz:", kind.description())),
                "{index}: {stderr}"
            );
        }
        let object = root.join("wasm.o");
        let wasm = root.join("module.wasm");
        run(Command::new(&clang)
            .args([
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                optimization,
                "-Wno-override-module",
                "-c",
            ])
            .arg(&wasm_ir)
            .arg("-o")
            .arg(&object));
        let linker = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
        run(Command::new(linker)
            .args([
                "--no-entry",
                "--stack-first",
                "-z",
                "stack-size=1048576",
                "--max-memory=16777216",
                "--export=tz_divide",
                "--export=tz_bound",
                "--export=tz_verify",
                "--export=tz_indirect",
                "--export=tz_allocate",
                "--export=tz_soft",
                "--export=tz_closure",
                "--export=tsuzuri_trap_site",
            ])
            .arg(&object)
            .arg("-o")
            .arg(&wasm));
        run(Command::new("node")
            .arg(&script)
            .arg(&wasm)
            .arg(root.join("sites.json")));
    }
    fs::remove_dir_all(root).unwrap();
}

// M19: only an executable for an Apple target asks where its reports go (unified logging when standard error is
// closed or /dev/null). The IR that `--emit llvm` writes is for a host that owns its standard error, so on every
// target its writer is the one it was (the loop of `write(2, ...)` on the POSIX targets), and it never names the
// report runtime.
#[test]
fn emitted_ir_keeps_the_plain_report_writer_on_every_target() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-trap-writer-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let source = root.join("Main.tz");
    fs::write(
        &source,
        "def divide :: i64 -> i64 = \\x -> 10 / x\n\ndef main :: Array<string> -> i32 = \\args ->\n    (divide args.length) as i32\n",
    )
    .unwrap();
    let writer = "define internal void @tz.trap.write(ptr %data, i64 %length) cold nounwind {\nentry:\n  br label %loop\nloop:\n";
    for target in [
        None,
        Some("aarch64-apple-darwin"),
        Some("x86_64-unknown-linux-gnu"),
        Some("x86_64-pc-windows-msvc"),
        Some("wasm32"),
    ] {
        for optimization in ["-O0", "-O3"] {
            let output = root.join("module.ll");
            let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
            command
                .arg("build")
                .arg(&source)
                .args(["--emit", "llvm", "--trap-info", optimization, "-o"])
                .arg(&output);
            if let Some(target) = target {
                command.args(["--target", target]);
            }
            let result = command.output().unwrap();
            assert!(
                result.status.success(),
                "{target:?} {optimization}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            let ir = fs::read_to_string(&output).unwrap();
            assert!(!ir.contains("tsuzuri_report_"), "{target:?} {optimization}");
            // The POSIX targets write through `write`; Windows has its own writer (W04) and WebAssembly a getter.
            let posix = match target {
                None => cfg!(unix),
                Some(target) => !target.contains("windows") && target != "wasm32",
            };
            assert_eq!(ir.contains(writer), posix, "{target:?} {optimization}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn direct_io_output_lowers_call_and_pipe_identically_and_preserves_bytes_and_traps() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-pm24-direct-io-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();

    // 1. IR checks: direct call and pipeline both lower to `@tz.io.write_integer.*` -> `@tsuzuri_io_write`,
    // declare `@tsuzuri_io_write` exactly once, and leave non-direct IO action values on the general path.
    let ir_source = "\
def main :: own unit -> i32 = \\() ->
    let x = 42i64
    do! IO.puts x
    do! (x |> IO.puts)
    do! IO.print \"\"
    let! _ = x |> IO.try_puts
    0
";
    let ir_module = tsuzuri::analyze(ir_source).unwrap();
    for wasm in [false, true] {
        let ir =
            tsuzuri::llvm::emit_target(&ir_module, tsuzuri::llvm::Entry::Console, wasm).unwrap();
        let main_start = ir
            .find("define internal fastcc i32 @tz.fn.Main.main(")
            .expect("Main.main emitted");
        let main_end = ir[main_start..].find("\n}\n").unwrap() + main_start + 3;
        let main_body = &ir[main_start..main_end];
        assert!(
            !main_body.contains("@tz.fn.IO.puts") && !main_body.contains("@tz.fn.IO.run"),
            "direct Main.main should not call IO.puts or IO.run (wasm={wasm}):\n{main_body}"
        );
        assert_eq!(
            main_body.matches("@tz.io.write_integer.64s.ln(").count(),
            3,
            "call, pipe, and try_puts pipe all lower to @tz.io.write_integer.64s.ln (wasm={wasm}):\n{main_body}"
        );
        assert!(
            main_body.contains("call i32 @tsuzuri_io_write(i32 1, ptr null, i64 0)"),
            "empty IO.print still calls tsuzuri_io_write with length 0 (wasm={wasm}):\n{main_body}"
        );
        assert_eq!(
            ir.matches("define internal i32 @tz.io.write_integer.64s.ln(")
                .count(),
            1,
            "integer write helper defined once (wasm={wasm})"
        );
        assert_eq!(
            ir.matches("declare i32 @tsuzuri_io_write(").count(),
            1,
            "tsuzuri_io_write declared once (wasm={wasm})"
        );
        if wasm {
            assert!(
                ir.contains(
                    "declare i32 @tsuzuri_io_write(i32, ptr, i64) \"wasm-import-module\"=\"tsuzuri_io\" \"wasm-import-name\"=\"write\""
                ),
                "wasm declaration keeps exact WASI-rewritable import attributes"
            );
        }
    }

    // Non-direct IO action value (`let action = IO.puts x; do! action`) stays on the general path.
    let deferred_source = "\
def main :: own unit -> i32 = \\() ->
    let action = IO.puts 42i64
    do! action
    0
";
    let deferred_ir = tsuzuri::llvm::emit_target(
        &tsuzuri::analyze(deferred_source).unwrap(),
        tsuzuri::llvm::Entry::Console,
        false,
    )
    .unwrap();
    let deferred_main_start = deferred_ir
        .find("define internal fastcc i32 @tz.fn.Main.main(")
        .unwrap();
    let deferred_main_end =
        deferred_ir[deferred_main_start..].find("\n}\n").unwrap() + deferred_main_start + 3;
    let deferred_main = &deferred_ir[deferred_main_start..deferred_main_end];
    assert!(
        deferred_main.contains("@tz.fn.IO.puts") && deferred_main.contains("@tz.fn.IO.run"),
        "non-direct action variable must remain on general path:\n{deferred_main}"
    );
    assert!(
        !deferred_ir.contains("@tz.io.write_integer."),
        "non-direct action variable should not emit direct integer write helper"
    );

    // 2. Exact bytes for integer boundaries (i128 min, u128 max, i64 min, i8 min, u8 max),
    // bool, pipeline, and `IO.print ""` across native (-O0 fast, -O0 llvm, -O3) and wasm32 (-O0, -O3).
    let boundaries_dir = root.join("boundaries");
    fs::create_dir(&boundaries_dir).unwrap();
    let boundaries_path = boundaries_dir.join("Main.tz");
    let boundaries_source = "\
def pick_bool :: i64 -> bool = \\n -> n > 0
def main :: own unit -> i32 = \\() ->
    let min128 = -170141183460469231731687303715884105728i128
    let max128 = 340282366920938463463374607431768211455i128u
    let min64 = -9223372036854775808i64
    let min8 = -128i8
    let max8 = 255i8u
    do! IO.print \"\"
    do! IO.print min128
    do! IO.puts min128
    do! IO.print max128
    do! (max128 |> IO.puts)
    do! IO.print min64
    do! IO.puts min64
    do! IO.puts min8
    do! IO.puts max8
    do! IO.print (pick_bool 1)
    do! IO.puts (pick_bool 0)
    do! IO.puts \"こんにちは😀\"
    0
";
    fs::write(&boundaries_path, boundaries_source).unwrap();
    let expected = concat!(
        "-170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105728\n",
        "340282366920938463463374607431768211455",
        "340282366920938463463374607431768211455\n",
        "-9223372036854775808",
        "-9223372036854775808\n",
        "-128\n",
        "255\n",
        "truefalse\n",
        "こんにちは😀\n",
    );
    let boundaries_project = tsuzuri::driver::Project::load(&boundaries_path).unwrap();
    let boundaries_module = boundaries_project.analyze().unwrap();
    let native_configs = [
        ("o0-fast", 0u8, tsuzuri::driver::Backend::Fast),
        ("o0-llvm", 0u8, tsuzuri::driver::Backend::Llvm),
        ("o3-llvm", 3u8, tsuzuri::driver::Backend::Llvm),
    ];
    for (label, level, backend) in native_configs {
        let exe = root.join(format!(
            "boundaries-{label}{}",
            std::env::consts::EXE_SUFFIX
        ));
        tsuzuri::driver::build(
            &boundaries_module,
            &boundaries_project,
            &exe,
            tsuzuri::driver::BuildOptions {
                optimization: tsuzuri::driver::OptLevel::from_speed_level(level).unwrap(),
                backend,
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new(&exe).output().unwrap();
        assert!(
            output.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            expected.as_bytes(),
            "{label} exact bytes mismatch"
        );
    }
    let wasm_script = "\
const fs = require('node:fs');
const assert = require('node:assert/strict');
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[1]));
const chunks = [];
const instance = new WebAssembly.Instance(mod, {
  tsuzuri_io: {
    write(dest, ptr, len) {
      assert.equal(dest, 1);
      chunks.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, ptr, Number(len))));
      return 0;
    },
  },
});
assert.equal(instance.exports.tsuzuri_main(), 0);
assert.equal(chunks.length, 12, 'including empty IO.print \"\" write');
assert.equal(chunks[0].length, 0, 'first write is length-0 IO.print \"\"');
process.stdout.write(Buffer.concat(chunks));
";
    for level in [0u8, 3u8] {
        let wasm = root.join(format!("boundaries-o{level}.wasm"));
        tsuzuri::driver::build(
            &boundaries_module,
            &boundaries_project,
            &wasm,
            tsuzuri::driver::BuildOptions {
                target: tsuzuri::driver::Target::Wasm32,
                emit: tsuzuri::driver::Emit::Wasm,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(level).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new("node")
            .args(["-e", wasm_script])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "wasm32 -O{level}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            expected.as_bytes(),
            "wasm32 -O{level} exact bytes mismatch"
        );
    }

    // 3. Closed stdout + `--trap-info` matches general path exit status and 1-line trap report (Unix).
    #[cfg(unix)]
    {
        let direct_dir = root.join("trap-direct");
        let general_dir = root.join("trap-general");
        fs::create_dir(&direct_dir).unwrap();
        fs::create_dir(&general_dir).unwrap();
        let direct_path = direct_dir.join("Main.tz");
        let general_path = general_dir.join("Main.tz");
        fs::write(
            &direct_path,
            "def main :: own unit -> i32 = \\() ->\n    do! IO.puts 5050\n    0\n",
        )
        .unwrap();
        fs::write(
            &general_path,
            "def main :: own unit -> i32 = \\() ->\n    let action = IO.puts 5050\n    do! action\n    0\n",
        )
        .unwrap();
        let direct_project = tsuzuri::driver::Project::load(&direct_path).unwrap();
        let direct_module = direct_project.analyze().unwrap();
        let general_project = tsuzuri::driver::Project::load(&general_path).unwrap();
        let general_module = general_project.analyze().unwrap();
        for level in [0u8, 3u8] {
            let direct_exe = root.join(format!("trap-direct-o{level}"));
            let general_exe = root.join(format!("trap-general-o{level}"));
            for (module, project, exe) in [
                (&direct_module, &direct_project, &direct_exe),
                (&general_module, &general_project, &general_exe),
            ] {
                tsuzuri::driver::build(
                    module,
                    project,
                    exe,
                    tsuzuri::driver::BuildOptions {
                        optimization: tsuzuri::driver::OptLevel::from_speed_level(level).unwrap(),
                        trap_info: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            }
            let direct_out = Command::new("sh")
                .args(["-c", "exec \"$1\" >&-", "sh"])
                .arg(&direct_exe)
                .output()
                .unwrap();
            let general_out = Command::new("sh")
                .args(["-c", "exec \"$1\" >&-", "sh"])
                .arg(&general_exe)
                .output()
                .unwrap();
            assert!(!direct_out.status.success(), "-O{level} direct must trap");
            assert_eq!(
                direct_out.status.code(),
                general_out.status.code(),
                "-O{level} exit status matches general path"
            );
            let direct_err = String::from_utf8(direct_out.stderr).unwrap();
            let general_err = String::from_utf8(general_out.stderr).unwrap();
            assert_eq!(
                direct_err.trim(),
                format!(
                    "trap: non-exhaustive match at {}:2:9",
                    direct_path.display()
                ),
                "-O{level} direct trap report"
            );
            assert_eq!(
                general_err.trim(),
                format!(
                    "trap: non-exhaustive match at {}:3:9",
                    general_path.display()
                ),
                "-O{level} general trap report"
            );
        }
    }

    fs::remove_dir_all(root).unwrap();
}
