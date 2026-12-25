//! Native targets named with `--target TRIPLE` (G15): the IR and the objects they produce, the
//! tools they ask for, and the runner that executes what this machine cannot.
//!
//! Nothing here runs a foreign executable. The expected values come from the object formats'
//! own specifications (ELF gABI, Apple's `<mach-o/loader.h>` and
//! `<mach/machine.h>`, Microsoft's PE/COFF) and not from the compiler's output.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::driver::{self, BuildOptions, Emit, Project};
use tsuzuri::target::{Arch, Os, Platform, PlatformScope, Triple};
use tsuzuri::{analyze, llvm, trap::TrapSource};

#[path = "../scripts/toolchain/clang.rs"]
#[allow(dead_code)]
mod shim;

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-targets-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

const ANSWER: &str = "export def answer :: i64\nfn answer = 42\n";

const DOT: &str = "@cpu [\"sse4.2\", \"avx2\", \"sve\"]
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

export def fused :: f64 -> f64 -> f64 -> f64
fn fused first second third = Math.fma first second third
";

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

/// The native IR of `source` as it is emitted for `platform`, with the CPU dispatch of a build.
fn native_ir(source: &str, platform: Platform) -> String {
    let module = analyze(source).unwrap_or_else(|error| panic!("{error:?}"));
    let _scope = PlatformScope::enter(platform);
    llvm::emit_native_build(
        &module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &sources(source),
        None,
        false,
    )
    .unwrap()
    .ir
}

#[test]
fn native_ir_follows_the_target_it_is_emitted_for() {
    let mut classes: BTreeMap<(bool, bool, u8), Vec<(Triple, String)>> = BTreeMap::new();
    for triple in Triple::ALL {
        let platform = Platform::new(Some(triple));
        let ir = native_ir(DOT, platform);
        // The fused instruction exists for AArch64; elsewhere `Math.fma` is the exact software routine.
        let hardware = triple.arch() == Arch::Aarch64;
        assert_eq!(ir.contains("@llvm.fma.f64"), hardware, "{}", triple.name());
        assert_eq!(
            ir.contains("call void @tsuzuri_soft_fma("),
            !hardware,
            "{}",
            triple.name()
        );
        let windows = triple.os() == Os::Windows;
        // GC80: every native target (including Windows COFF, lowered to COMDAT by `windows_abi`)
        // emits `@tsuzuri_trap_hooks` so ordinary objects untrack buffers from trap boundaries.
        assert!(
            ir.contains("@tsuzuri_trap_hooks = weak hidden global"),
            "{}",
            triple.name()
        );
        // `@cpu` functions get the versions that `src/runtime/cpu.c` detects on the target: SSE4.2
        // and AVX2 with CPUID on x86-64 (Linux and Windows, F21), SVE with the auxiliary vector on a Linux kernel.
        let expected: &[&str] = match (triple.arch(), triple.os()) {
            (Arch::X86_64, _) => &["sse4.2", "avx2"],
            (Arch::Aarch64, Os::Linux) => &["sve"],
            _ => &[],
        };
        for level in ["sse4.2", "avx2", "sve"] {
            assert_eq!(
                ir.contains(&format!("@\"tz.fn.Main.dot.cpu.{level}\"")),
                expected.contains(&level),
                "{} {level}",
                triple.name()
            );
        }
        if expected.is_empty() {
            assert!(!ir.contains(".cpu."), "{}", triple.name());
        }
        classes
            .entry((windows, hardware, platform.cpu_levels()))
            .or_default()
            .push((triple, ir));
    }
    // Nothing else depends on the target: the targets of one class get the same IR.
    for (class, members) in &classes {
        for (triple, ir) in members {
            assert_eq!(
                *ir,
                members[0].1,
                "{} differs from {} in {class:?}",
                triple.name(),
                members[0].0.name()
            );
        }
    }
    assert!(classes.len() > 3);
}

#[test]
fn the_host_platform_and_its_named_triple_emit_the_same_ir() {
    let Some(host) = Triple::host() else {
        return;
    };
    assert_eq!(
        native_ir(DOT, Platform::HOST),
        native_ir(DOT, Platform::new(Some(host)))
    );
}

fn load(directory: &Path, text: &str) -> (Project, tsuzuri::check::CheckedModule) {
    let path = directory.join("Answer.tz");
    fs::write(&path, text).unwrap();
    let project = Project::load(&path).unwrap();
    let module = project.analyze().unwrap();
    (project, module)
}

#[test]
fn windows_targets_rewrite_exports_on_any_host() {
    let directory = scratch("exports");
    let (project, module) = load(&directory, ANSWER);
    for triple in Triple::ALL {
        let output = directory.join(format!("{}.ll", triple.name()));
        driver::build(
            &module,
            &project,
            &output,
            BuildOptions {
                emit: Emit::Llvm,
                triple: Some(triple),
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let ir = fs::read_to_string(&output).unwrap();
        let windows = triple.os() == Os::Windows;
        assert_eq!(
            ir.contains("define dllexport i64 @tz_answer("),
            windows,
            "{}",
            triple.name()
        );
    }
    // Without a named target the rewrite is the host's, as it always was.
    let output = directory.join("host.ll");
    driver::build(
        &module,
        &project,
        &output,
        BuildOptions {
            emit: Emit::Llvm,
            cache: false,
            ..BuildOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(&output)
            .unwrap()
            .contains("define dllexport i64 @tz_answer("),
        cfg!(windows)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn msvc_targets_carry_codeview_on_any_host() {
    // The bundled launcher links MinGW and keeps DWARF only, so a run through it says nothing.
    if std::env::var("TSUZURI_CLANG").is_ok_and(|clang| clang.contains("tsuzuri-clang")) {
        return;
    }
    let directory = scratch("codeview");
    let (project, module) = load(&directory, ANSWER);
    for triple in Triple::ALL {
        let output = directory.join(format!("{}.ll", triple.name()));
        driver::build(
            &module,
            &project,
            &output,
            BuildOptions {
                emit: Emit::Llvm,
                debug_info: true,
                triple: Some(triple),
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let ir = fs::read_to_string(&output).unwrap();
        assert!(ir.contains("!llvm.dbg.cu"), "{}", triple.name());
        assert_eq!(
            ir.contains("!\"CodeView\""),
            triple.is_msvc(),
            "{}",
            triple.name()
        );
    }
    fs::remove_dir_all(directory).unwrap();
}

/// Whether `clang --print-targets` lists a code generator named `backend`.
fn has_backend(clang: &str, backend: &str) -> bool {
    Command::new(clang)
        .arg("--print-targets")
        .output()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.split_whitespace().next() == Some(backend))
        })
        .unwrap_or(false)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

/// The `LC_BUILD_VERSION` of a Mach-O object: its platform and minimum OS version.
fn mach_o_build_version(bytes: &[u8]) -> (u32, u32) {
    const LC_BUILD_VERSION: u32 = 0x32;
    let mut offset = 32;
    for _ in 0..u32_at(bytes, 16) {
        let (command, size) = (u32_at(bytes, offset), u32_at(bytes, offset + 4) as usize);
        if command == LC_BUILD_VERSION {
            return (u32_at(bytes, offset + 8), u32_at(bytes, offset + 12));
        }
        offset += size;
    }
    panic!("no LC_BUILD_VERSION");
}

#[test]
fn objects_have_the_machine_of_their_target() {
    let clang = std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".to_owned());
    let directory = scratch("objects");
    let (project, module) = load(&directory, ANSWER);
    let mut checked = Vec::new();
    for triple in Triple::ALL {
        let backend = match triple.arch() {
            Arch::Aarch64 => "aarch64",
            Arch::X86_64 => "x86-64",
        };
        if !has_backend(&clang, backend) {
            assert!(
                std::env::var_os("CI").is_none(),
                "{clang} cannot generate code for {backend}"
            );
            eprintln!(
                "skipping {}: {clang} has no {backend} backend",
                triple.name()
            );
            continue;
        }
        let output = directory.join(format!("{}.o", triple.name()));
        driver::build(
            &module,
            &project,
            &output,
            BuildOptions {
                emit: Emit::Object,
                triple: Some(triple),
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", triple.name(), error.message));
        let bytes = fs::read(&output).unwrap();
        match triple.os() {
            Os::MacOs => {
                // MH_MAGIC_64 as little-endian bytes, CPU_TYPE_ARM64, MH_OBJECT.
                assert_eq!(bytes[..4], [0xcf, 0xfa, 0xed, 0xfe], "{}", triple.name());
                assert_eq!(u32_at(&bytes, 4), 0x0100_000c, "{}", triple.name());
                assert_eq!(u32_at(&bytes, 12), 1);
                // PLATFORM_MACOS 1; `xxxx.yy.zz` nibbles.
                let (platform, minimum) = mach_o_build_version(&bytes);
                assert_eq!((platform, minimum), (1, 12 << 16), "{}", triple.name());
            }
            Os::Windows => {
                // IMAGE_FILE_MACHINE_AMD64 and IMAGE_FILE_MACHINE_ARM64: a COFF object has no DOS header.
                assert_eq!(
                    u16_at(&bytes, 0),
                    if triple.arch() == Arch::Aarch64 {
                        0xaa64
                    } else {
                        0x8664
                    },
                    "{}",
                    triple.name()
                );
            }
            Os::Linux => {
                // ELFCLASS64, ELFDATA2LSB, ET_REL, and EM_AARCH64 183, EM_X86_64 62.
                assert_eq!(bytes[..4], *b"\x7fELF", "{}", triple.name());
                assert_eq!((bytes[4], bytes[5]), (2, 1), "{}", triple.name());
                assert_eq!(u16_at(&bytes, 16), 1);
                assert_eq!(
                    u16_at(&bytes, 18),
                    match triple.arch() {
                        Arch::Aarch64 => 183,
                        Arch::X86_64 => 62,
                    },
                    "{}",
                    triple.name()
                );
                assert_eq!(bytes[7], 0, "{}", triple.name());
            }
        }
        checked.push(triple.name());
    }
    assert!(!checked.is_empty());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn the_bundled_launcher_maps_every_target_the_compiler_can_name() {
    // `resolve(target, host OS, host architecture)`.
    for triple in Triple::ALL {
        let clang = triple.clang_target();
        let linux_host = shim::resolve(Some(clang), "linux", "x86_64");
        let windows_host = shim::resolve(Some(clang), "windows", "x86_64");
        // The compiler's hints advise the bundled toolchain exactly for the targets it links.
        let request = windows_host.as_ref().unwrap();
        let zig = request.zig.as_deref().unwrap();
        assert!(!request.wasm);
        let (arch, rest) = zig.split_once('-').unwrap();
        assert_eq!(arch, triple.arch_name(), "{}", triple.name());
        let system = match triple.os() {
            Os::MacOs => "macos",
            Os::Linux => "linux",
            Os::Windows => "windows",
        };
        assert!(rest.starts_with(system), "{}: {zig}", triple.name());
        if triple.os() == Os::Linux {
            assert!(zig.ends_with(if triple.name().ends_with("musl") {
                "musl"
            } else {
                "gnu"
            }));
        }
        if triple.is_msvc() {
            assert_eq!(
                request.llvm,
                format!("{}-w64-windows-gnu", triple.arch_name())
            );
            let message = linux_host.unwrap_err();
            assert!(
                message.contains("MinGW") && message.contains("-pc-windows-gnu"),
                "{message}"
            );
        } else {
            assert_eq!(request.llvm, clang, "{}", triple.name());
            assert_eq!(linux_host.unwrap(), *request);
        }
    }
    // Without a target, the machine decides exactly as it always has.
    for (os, arch, zig, llvm) in [
        (
            "macos",
            "aarch64",
            "aarch64-macos.12.0",
            "aarch64-apple-macosx12.0.0",
        ),
        (
            "linux",
            "aarch64",
            "aarch64-linux-musl",
            "aarch64-unknown-linux-musl",
        ),
        (
            "linux",
            "x86_64",
            "x86_64-linux-musl",
            "x86_64-unknown-linux-musl",
        ),
        (
            "windows",
            "aarch64",
            "aarch64-windows-gnu",
            "aarch64-w64-windows-gnu",
        ),
        (
            "windows",
            "x86_64",
            "x86_64-windows-gnu",
            "x86_64-w64-windows-gnu",
        ),
    ] {
        let request = shim::resolve(None, os, arch).unwrap();
        assert_eq!(
            (request.wasm, request.zig.as_deref(), request.llvm.as_str()),
            (false, Some(zig), llvm)
        );
    }
    assert!(shim::resolve(None, "linux", "riscv64").is_err());
    assert!(shim::resolve(None, "freebsd", "x86_64").is_err());
    assert!(shim::resolve(None, "macos", "x86_64").is_err());
    let wasm = shim::resolve(Some("wasm32-unknown-unknown"), "macos", "aarch64").unwrap();
    assert_eq!(
        (wasm.wasm, wasm.zig.as_deref(), wasm.llvm.as_str()),
        (true, Some("wasm32-freestanding"), "wasm32-unknown-unknown")
    );
    // M17: versioned macOS triples and `-mmacosx-version-min` / `MACOSX_DEPLOYMENT_TARGET` resolution.
    let v13 = shim::resolve(Some("arm64-apple-macosx13.0.0"), "macos", "aarch64").unwrap();
    assert_eq!(
        (v13.zig.as_deref(), v13.llvm.as_str()),
        (Some("aarch64-macos.13.0"), "arm64-apple-macosx13.0.0")
    );
    let min_arg =
        shim::resolve_with_macos(None, Some("13.2"), Some("14.0"), "macos", "aarch64").unwrap();
    assert_eq!(
        (min_arg.zig.as_deref(), min_arg.llvm.as_str()),
        (Some("aarch64-macos.13.2"), "aarch64-apple-macosx13.2.0")
    );
    let from_env =
        shim::resolve_with_macos(None, None, Some("14.1.2"), "macos", "aarch64").unwrap();
    assert_eq!(
        (from_env.zig.as_deref(), from_env.llvm.as_str()),
        (Some("aarch64-macos.14.1.2"), "aarch64-apple-macosx14.1.2")
    );
    assert!(shim::resolve_with_macos(None, Some("11.0"), None, "macos", "aarch64").is_err());
}

#[test]
fn the_bundled_launcher_rejects_intel_macos_hosts_and_targets() {
    for target in [
        None,
        Some("wasm32-unknown-unknown"),
        Some("aarch64-unknown-linux-gnu"),
        Some("arm64-apple-macosx12.0.0"),
    ] {
        assert_eq!(
            shim::resolve(target, "macos", "x86_64").unwrap_err(),
            "the macOS toolchain requires ARM64",
            "{target:?}"
        );
    }
    for target in [
        "x86_64-apple-darwin",
        "x86_64-apple-darwin27.0.0",
        "x86_64-apple-macos11",
        "x86_64-apple-macosx12.0.0",
    ] {
        for (os, arch) in [
            ("macos", "aarch64"),
            ("linux", "x86_64"),
            ("windows", "aarch64"),
        ] {
            assert_eq!(
                shim::resolve(Some(target), os, arch).unwrap_err(),
                "the macOS toolchain supports only ARM64 targets",
                "{target} on {os}-{arch}"
            );
        }
    }
}

#[test]
fn the_bundled_launcher_traps_zig_debug_ubsan() {
    use std::ffi::OsString;

    assert_eq!(
        shim::UBSAN_TRAP,
        [
            "-fsanitize-trap=undefined",
            "-fno-sanitize=function",
            "-fsanitize-undefined-strip-path-components=-1",
        ]
    );

    let cases: &[(&[&str], bool)] = &[
        (&["-c", "a.c"], true),
        (&["-O0", "-c", "a.c"], true),
        (&["-Og", "-c", "a.c"], true),
        (&["-O", "-c", "a.c"], true),
        (&["-S", "-emit-llvm", "a.c"], true),
        (&["-O1", "-c", "a.c"], false),
        (&["-O2", "-c", "a.c"], false),
        (&["-O3", "-c", "a.c"], false),
        (&["-O4", "-c", "a.c"], false),
        (&["-Os", "-c", "a.c"], false),
        (&["-Oz", "-c", "a.c"], false),
        (&["-Ofast", "-c", "a.c"], false),
        (&["-O2", "-O0", "-c", "a.c"], true),
        (&["-O2", "-Og", "-c", "a.c"], true),
        (&["-O0", "-O2", "-c", "a.c"], false),
        (&["-c", "a.c", "-Wl,-O1"], true),
        (&["-O0", "a.o", "-o", "a.exe"], false),
        (&["-O0", "a.c", "-o", "a.exe"], false),
        (&["-O0", "-E", "a.c"], false),
        (&["--version"], false),
        (&["-dM", "-E", "-x", "c", "-"], false),
        (&["-O0", "-c", "a.c", "-fsanitize=address"], false),
        (&["-O0", "-c", "a.c", "-fno-sanitize=undefined"], false),
        (&["-O0", "-c", "a.c", "-fsanitize-trap=undefined"], false),
        (&["-O0", "-c", "a.c", "-fsanitize-recover=all"], false),
        (&["-O0", "-c", "a.c", "-fno-sanitize-trap=undefined"], false),
        (&["-c", "a.c", "-o", "-O2"], true),
        (&["-O2", "-c", "a.c", "-o", "-O0"], false),
        (&["-c", "a.c", "-I", "-O2"], true),
        (&["-c", "a.c", "-include", "-fsanitize=address"], true),
    ];
    for (arguments, expected) in cases {
        let os_args: Vec<OsString> = arguments.iter().map(OsString::from).collect();
        assert_eq!(shim::ubsan_trap(&os_args), *expected, "{arguments:?}");
    }

    #[cfg(unix)]
    let non_utf8 = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![b'a', 0xff, b'.', b'c'])
    };
    #[cfg(windows)]
    let non_utf8 = {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[b'a' as u16, 0xD800, b'.' as u16, b'c' as u16])
    };
    assert!(shim::ubsan_trap(&[
        OsString::from("-O0"),
        OsString::from("-c"),
        non_utf8.clone(),
    ]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        OsString::from("-o"),
        non_utf8,
        OsString::from("-O2"),
    ]));

    let rsp_dir = scratch("ubsan_rsp");
    let write_rsp = |name: &str, body: &str| {
        let path = rsp_dir.join(name);
        fs::write(&path, body).unwrap();
        let mut arg = OsString::from("@");
        arg.push(&path);
        arg
    };
    let release_rsp = write_rsp("release.rsp", "-O2\n");
    let debug_rsp = write_rsp("debug.rsp", "-O0\n");
    let san_rsp = write_rsp("san.rsp", "-fsanitize=address\n");
    let nosan_rsp = write_rsp("nosan.rsp", "-fno-sanitize=undefined\n");
    let compile_rsp = write_rsp("compile.rsp", "-c\n");
    let outflag_rsp = write_rsp("outflag.rsp", "-o\n");
    let embedded_debug_rsp = write_rsp(
        "embedded_debug.rsp",
        "-O2 -DMSG=\"hello -O0 world\" -c a.c\n",
    );
    let embedded_release_rsp = write_rsp("embedded_release.rsp", "-c a.c -DMSG=\"x -O2 y\"\n");
    let empty_operand_rsp = write_rsp("empty_operand.rsp", "-c -D \"\" -O2 a.c\n");
    let _inner_rsp = write_rsp("inner.rsp", "-O2\n");
    let outer_rsp = write_rsp("outer.rsp", "@inner.rsp\n");
    let cycle_rsp = write_rsp("cycle.rsp", "@cycle.rsp @cycle.rsp @cycle.rsp @cycle.rsp\n");

    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        release_rsp.clone(),
    ]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("-O0"),
        OsString::from("a.c"),
        release_rsp.clone(),
    ]));
    assert!(shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("-O2"),
        OsString::from("a.c"),
        debug_rsp.clone(),
    ]));
    assert!(shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        release_rsp.clone(),
        OsString::from("-O0"),
    ]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        release_rsp.clone(),
        debug_rsp,
        release_rsp,
    ]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        san_rsp,
    ]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        nosan_rsp,
    ]));
    assert!(shim::ubsan_trap(&[compile_rsp, OsString::from("a.c")]));
    assert!(shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        outflag_rsp,
        OsString::from("-O2"),
    ]));
    assert!(!shim::ubsan_trap(&[embedded_debug_rsp]));
    assert!(shim::ubsan_trap(&[embedded_release_rsp]));
    assert!(!shim::ubsan_trap(&[empty_operand_rsp]));
    assert!(!shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        outer_rsp,
    ]));
    assert!(shim::ubsan_trap(&[
        OsString::from("-c"),
        OsString::from("a.c"),
        cycle_rsp,
    ]));

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStringExt;
        let non_utf8_rsp = rsp_dir.join(OsString::from_vec(b"release-\xff.rsp".to_vec()));
        fs::write(&non_utf8_rsp, "-O2\n").unwrap();
        let mut arg = OsString::from("@");
        arg.push(&non_utf8_rsp);
        assert!(!shim::ubsan_trap(&[
            OsString::from("-c"),
            OsString::from("a.c"),
            arg,
        ]));
    }

    fs::remove_dir_all(rsp_dir).unwrap();
}

#[test]
fn the_bundled_launcher_keeps_linker_arguments_out_of_the_ir_compile() {
    let cases: &[(&str, bool)] = &[
        ("-O0", true),
        ("-O3", true),
        ("-Os", true),
        ("-Wno-override-module", true),
        ("-Wa,--noexecstack", true),
        ("-march=x86-64-v3", true),
        ("-mf16c", true),
        ("-mbulk-memory", true),
        ("-g", true),
        ("-fPIC", true),
        ("-flto=thin", true),
        ("-ffunction-sections", true),
        ("-fdata-sections", true),
        ("-fno-global-isel", true),
        ("-Wl,--gc-sections", false),
        ("-Wl,-dead_strip", false),
        ("-Wl,-u,tz_answer", false),
        ("-Wl,-x", false),
        ("-Wl,--subsystem,windows", false),
        ("-Wp,-DX", false),
        ("-c", false),
        ("-o", false),
        ("-x", false),
        ("none", false),
        ("-lws2_32", false),
        ("-pthread", false),
        ("-std=c11", false),
        ("-Xlinker", false),
        ("/PDB:a.pdb", false),
        ("a.ll", false),
    ];
    for &(argument, expected) in cases {
        assert_eq!(shim::compiles_ir(argument), expected, "{argument}");
    }
}

#[test]
fn the_bundled_launcher_omits_default_zig_debug_info() {
    use std::ffi::OsString;

    assert_eq!(shim::NO_DEBUG_INFO, ["-g0", "-s"]);

    let cases: &[(&[&str], bool)] = &[
        (&["-c", "a.c"], true),
        (&["-O0", "-c", "a.c"], true),
        (&["-O1", "-c", "a.c"], true),
        (&["-O2", "-c", "a.c"], true),
        (&["-O3", "-c", "a.c"], true),
        (&["-Os", "-c", "a.c"], true),
        (&["-Oz", "-c", "a.c"], true),
        (&["-c", "a.c", "-Wl,-g"], true),
        (&["-c", "a.c", "-o", "-g"], true),
        (&["-c", "a.c", "-I", "-g"], true),
        (&["-c", "a.c", "-DMSG=-g"], true),
        (&["-c", "-g", "a.c"], false),
        (&["-c", "-g0", "a.c"], false),
        (&["-c", "-g1", "a.c"], false),
        (&["-c", "-g2", "a.c"], false),
        (&["-c", "-g3", "a.c"], false),
        (&["-c", "-gdwarf-4", "a.c"], false),
        (&["-c", "-gcodeview", "a.c"], false),
        (&["-c", "-ggdb", "a.c"], false),
        (&["-c", "-glldb", "a.c"], false),
        (&["-c", "-gline-tables-only", "a.c"], false),
        (&["-O2", "-g", "-c", "a.c"], false),
        (&["-S", "a.c"], false),
        (&["-c", "-S", "a.c"], false),
        (&["-S", "-emit-llvm", "a.c"], false),
        (&["-E", "a.c"], false),
        (&["-c", "-E", "a.c"], false),
        (&["-dM", "-E", "-x", "c", "-"], false),
        (&["--version"], false),
        (&["-O0", "a.o", "-o", "a.exe"], false),
        (&["-O2", "a.c", "-o", "a.exe"], false),
    ];
    for (arguments, expected) in cases {
        let os_args: Vec<OsString> = arguments.iter().map(OsString::from).collect();
        assert_eq!(shim::no_debug_info(&os_args), *expected, "{arguments:?}");
    }

    let rsp_dir = scratch("debug_info_rsp");
    let write_rsp = |name: &str, body: &str| {
        let path = rsp_dir.join(name);
        fs::write(&path, body).unwrap();
        let mut arg = OsString::from("@");
        arg.push(&path);
        arg
    };
    let compile_rsp = write_rsp("compile.rsp", "-c\n");
    let debug_rsp = write_rsp("debug.rsp", "-g\n");
    let preprocess_rsp = write_rsp("preprocess.rsp", "-E\n");
    let quoted_rsp = write_rsp("quoted.rsp", "-c -DMSG=\"hello -g world\" a.c\n");
    let _inner_rsp = write_rsp("inner.rsp", "-gdwarf-4\n");
    let outer_rsp = write_rsp("outer.rsp", "@inner.rsp\n");
    let cycle_rsp = write_rsp("cycle.rsp", "@cycle.rsp @cycle.rsp\n");

    assert!(shim::no_debug_info(&[
        compile_rsp.clone(),
        OsString::from("a.c")
    ]));
    assert!(!shim::no_debug_info(&[
        compile_rsp.clone(),
        debug_rsp,
        OsString::from("a.c"),
    ]));
    assert!(!shim::no_debug_info(&[
        compile_rsp.clone(),
        preprocess_rsp,
        OsString::from("a.c"),
    ]));
    assert!(shim::no_debug_info(&[quoted_rsp]));
    assert!(!shim::no_debug_info(&[
        compile_rsp.clone(),
        outer_rsp,
        OsString::from("a.c"),
    ]));
    assert!(shim::no_debug_info(&[
        compile_rsp,
        cycle_rsp,
        OsString::from("a.c"),
    ]));

    fs::remove_dir_all(rsp_dir).unwrap();
}

#[test]
fn bundled_launcher_recognizes_freestanding_wasm_c_compiles() {
    use std::ffi::OsString;
    let args = |items: &[&str]| -> Vec<OsString> { items.iter().map(OsString::from).collect() };
    assert!(shim::wasm_freestanding_compile(&args(&[
        "-std=c11",
        "-ffreestanding",
        "-fno-stack-protector",
        "-mbulk-memory",
        "-DTZR_JSPI",
        "-c",
        "-O1",
        "tzroutine-jspi.c",
        "-o",
        "tzroutine-jspi.o",
    ])));
    assert!(shim::wasm_freestanding_compile(&args(&["--version"])));
    assert!(!shim::wasm_freestanding_compile(&args(&[
        "-std=c11",
        "-c",
        "os-wasi.c",
        "-o",
        "os-wasi.o",
    ])));
    assert!(!shim::wasm_freestanding_compile(&args(&[
        "-ffreestanding",
        "tzroutine-jspi.o",
        "-o",
        "app.wasm",
    ])));
}

#[test]
fn bundled_launcher_plans_macho_lld_final_links_and_keeps_other_paths_on_zig() {
    use std::ffi::OsString;
    let dir = scratch("macho_lld_plan");
    let darwin_dir = dir.join("darwin");
    fs::create_dir_all(&darwin_dir).unwrap();
    fs::write(
        darwin_dir.join("SDKSettings.json"),
        r#"{"MinimalDisplayName":"26.4"}"#,
    )
    .unwrap();
    let args = |items: &[&str]| -> Vec<OsString> { items.iter().map(OsString::from).collect() };

    // Executable link with -Wl, flags, SDK -F/-L, framework, libobjc, -lm/-lc/-pthread,
    // C runtime source input (`-x c -std=c11 stack.c -DTZ_REPORT_OSLOG`), and `-oso_prefix`.
    let plan = shim::plan_macho_lld_link(
        &args(&[
            "-Wno-override-module",
            "-O3",
            "-fPIC",
            "module.o",
            "-o",
            "out/app",
            "-lm",
            "-lc",
            "-Wl,-x",
            "-Wl,-dead_strip",
            "-Wl,-u,_tz_answer",
            "-x",
            "none",
            "runtime.o",
            "-x",
            "c",
            "-std=c11",
            "stack.c",
            "-DTZ_REPORT_OSLOG",
            "-pthread",
            "-x",
            "none",
            "report.o",
            "-F/sdk/System/Library/Frameworks",
            "-L/sdk/usr/lib",
            "-lobjc",
            "-framework",
            "AppKit",
            "-Wl,-rpath,@executable_path/fw",
            "-oso_prefix",
            "/build/",
        ]),
        "aarch64-macos.13.0",
        &darwin_dir,
    )
    .expect("executable link must use bundled LLD");
    let lld: Vec<String> = plan
        .lld_args
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        &lld[..12],
        &[
            "-flavor",
            "darwin",
            "-arch",
            "arm64",
            "-platform_version",
            "macos",
            "13.0",
            "26.4",
            "-syslibroot",
            darwin_dir.to_str().unwrap(),
            &format!("-L{}", darwin_dir.display()),
            "-fixup_chains",
        ]
    );
    assert!(lld.windows(2).any(|w| w == ["-o", "out/app"]));
    assert!(lld.contains(&"-x".to_owned()));
    assert!(lld.contains(&"-dead_strip".to_owned()));
    assert!(lld.windows(2).any(|w| w == ["-u", "_tz_answer"]));
    assert!(lld.contains(&"-lobjc".to_owned()));
    assert!(lld.windows(2).any(|w| w == ["-framework", "AppKit"]));
    assert!(
        lld.windows(2)
            .any(|w| w == ["-rpath", "@executable_path/fw"])
    );
    assert!(lld.windows(2).any(|w| w == ["-oso_prefix", "/build/"]));
    assert!(!lld.contains(&"-lm".to_owned()));
    assert!(!lld.contains(&"-lc".to_owned()));
    assert!(!lld.contains(&"-pthread".to_owned()));
    assert_eq!(lld.last().map(String::as_str), Some("-lSystem"));
    assert_eq!(plan.sources.len(), 1);
    assert_eq!(plan.sources[0].lang.as_deref(), Some("c"));
    assert_eq!(plan.sources[0].source, PathBuf::from("stack.c"));
    assert!(plan.c_compile_flags.contains(&OsString::from("-O3")));
    assert!(plan.c_compile_flags.contains(&OsString::from("-std=c11")));
    assert!(
        plan.c_compile_flags
            .contains(&OsString::from("-DTZ_REPORT_OSLOG"))
    );

    // Shared library (`--emit shared`) maps `-dynamiclib` to `-dylib` and keeps `@rpath/...`.
    let shared = shim::plan_macho_lld_link(
        &args(&[
            "-dynamiclib",
            "-Wl,-exported_symbols_list,/tmp/exports.txt",
            "-Wl,-install_name,@rpath/libdemo.dylib",
            "-x",
            "none",
            "demo.o",
            "-lm",
            "-o",
            "libdemo.dylib",
        ]),
        "aarch64-macos.12.0",
        &darwin_dir,
    )
    .expect("shared link must use bundled LLD");
    let shared_lld: Vec<String> = shared
        .lld_args
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert!(shared_lld.contains(&"-dylib".to_owned()));
    assert!(
        shared_lld
            .windows(2)
            .any(|w| w == ["-exported_symbols_list", "/tmp/exports.txt"])
    );
    assert!(
        shared_lld
            .windows(2)
            .any(|w| w == ["-install_name", "@rpath/libdemo.dylib"])
    );
    assert!(shared.sources.is_empty());

    // Response files expand cleanly, while `@rpath/...` operands are never misread as response files.
    let rsp = dir.join("units.rsp");
    fs::write(&rsp, "u0.o\nu1.o\n").unwrap();
    let rsp_plan = shim::plan_macho_lld_link(
        &args(&[
            &format!("@{}", rsp.display()),
            "-install_name",
            "@rpath/libx.dylib",
            "-o",
            "app",
        ]),
        "aarch64-macos.12.0",
        &darwin_dir,
    )
    .expect("response-file link must use bundled LLD");
    assert!(rsp_plan.lld_args.contains(&OsString::from("u0.o")));
    assert!(rsp_plan.lld_args.contains(&OsString::from("u1.o")));

    // Missing SDKSettings.json falls back to min_version for the SDK version field.
    let no_sdk_dir = dir.join("no-sdk");
    fs::create_dir_all(&no_sdk_dir).unwrap();
    let fallback = shim::plan_macho_lld_link(
        &args(&["a.o", "-o", "a"]),
        "aarch64-macos.14.2",
        &no_sdk_dir,
    )
    .unwrap();
    assert_eq!(fallback.lld_args[6], OsString::from("14.2"));
    assert_eq!(fallback.lld_args[7], OsString::from("14.2"));

    // Non-final links, relocatable `-r`, sanitizers, queries, and non-Mach-O targets stay on zig cc.
    for (target, case) in [
        ("aarch64-linux-musl", &["a.o", "-o", "a"][..]),
        ("x86_64-windows-gnu", &["a.o", "-o", "a.exe"]),
        ("aarch64-macos.12.0", &["-c", "a.c", "-o", "a.o"]),
        ("aarch64-macos.12.0", &["-S", "a.c", "-o", "a.s"]),
        ("aarch64-macos.12.0", &["-E", "a.c"]),
        (
            "aarch64-macos.12.0",
            &[
                "-r",
                "-nostdlib",
                "-Wl,-keep_private_externs",
                "a.o",
                "b.o",
                "-o",
                "out.o",
            ],
        ),
        ("aarch64-macos.12.0", &["-Wl,-r", "a.o", "-o", "out.o"]),
        (
            "aarch64-macos.12.0",
            &["-Xlinker", "-r", "a.o", "-o", "out.o"],
        ),
        ("aarch64-macos.12.0", &["--version"]),
        (
            "aarch64-macos.12.0",
            &["-fsanitize=address", "a.o", "-o", "a"],
        ),
        ("aarch64-macos.12.0", &["-O3"]),
    ] {
        assert!(
            shim::plan_macho_lld_link(&args(case), target, &darwin_dir).is_none(),
            "expected None for target={target} args={case:?}"
        );
    }

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bundled_launcher_distributed_thinlto_compiles_and_caches_units() {
    use std::ffi::OsString;
    let clang_bin = std::env::var_os("TSUZURI_CLANG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("clang"));
    let beside = clang_bin
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .and_then(|parent| {
            ["wasm-ld", "lld", "ld.lld"]
                .into_iter()
                .map(|name| parent.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
                .find(|p| p.is_file())
        });
    let lld_bin = beside.unwrap_or_else(|| {
        std::env::var_os("TSUZURI_WASM_LD")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("wasm-ld"))
    });
    let clang_ver = Command::new(&clang_bin)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let lld_ver = Command::new(&lld_bin)
        .args(["-flavor", "gnu", "--version"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let (Some(clang_ver), Some(lld_ver)) = (clang_ver, lld_ver) else {
        return;
    };
    let major_of = |text: &str| -> Option<u32> {
        text.split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|tok| tok.contains('.'))
            .and_then(|tok| tok.split('.').next()?.parse::<u32>().ok())
    };
    // Skip when host `clang` and `lld` come from different LLVM major releases (e.g. `llvm@21` Clang
    // paired with Homebrew `lld` 22); the bundled toolchain ships Clang and LLD of the same release.
    if clang_ver.contains("Apple clang") || major_of(&clang_ver) != major_of(&lld_ver) {
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri-launcher-dist-thinlto-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let triple = if cfg!(target_arch = "aarch64") {
        "aarch64-unknown-linux-musl"
    } else {
        "x86_64-unknown-linux-musl"
    };
    let backend = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86-64"
    };
    if !has_backend(clang_bin.to_str().unwrap_or("clang"), backend) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let a_ll = dir.join("a.ll");
    let b_ll = dir.join("b.ll");
    fs::write(
        &a_ll,
        "define hidden i32 @step(i32 %x) {\n  %r = add i32 %x, 41\n  ret i32 %r\n}\n",
    )
    .unwrap();
    fs::write(
        &b_ll,
        "declare hidden i32 @step(i32)\ndefine i32 @main() {\n  %r = call i32 @step(i32 1)\n  ret i32 %r\n}\n",
    )
    .unwrap();
    let a_bc = dir.join("a.o");
    let b_bc = dir.join("b.o");
    for (src, dst) in [(&a_ll, &a_bc), (&b_ll, &b_bc)] {
        let st = Command::new(&clang_bin)
            .args(["-target", triple, "-x", "ir", "-O3", "-flto=thin", "-c"])
            .arg(src)
            .arg("-o")
            .arg(dst)
            .status()
            .unwrap();
        assert!(st.success());
    }
    let quote_rsp = |path: &Path| {
        let mut s = String::from("\"");
        for ch in path.to_string_lossy().chars() {
            if cfg!(windows) && ch == '\\' {
                s.push('/');
            } else {
                if matches!(ch, '\\' | '"') {
                    s.push('\\');
                }
                s.push(ch);
            }
        }
        s.push_str("\"\n");
        s
    };
    let rsp = dir.join("units.rsp");
    fs::write(&rsp, format!("{}{}", quote_rsp(&a_bc), quote_rsp(&b_bc))).unwrap();
    let cache = dir.join("thinlto-cache");
    let mut args = vec![
        OsString::from("-O3"),
        OsString::from("-flto=thin"),
        OsString::from("-Wl,--thinlto-jobs=2"),
        OsString::from(format!("-Wl,--thinlto-cache-dir={}", cache.display())),
        OsString::from(format!("@{}", rsp.display())),
        OsString::from("-o"),
        dir.join("out").into_os_string(),
    ];
    let staged = shim::lower_distributed_thinlto(&mut args, triple, &clang_bin, &lld_bin)
        .expect("distributed thinlto succeeds")
        .expect("staging dir");
    assert!(!args.iter().any(|a| a == "-flto=thin"));
    let cached_entries: Vec<_> = fs::read_dir(&cache)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let s = name.to_string_lossy();
            s.starts_with("dt-") && s.ends_with(".o")
        })
        .collect();
    assert_eq!(cached_entries.len(), 2, "two cached backend objects");
    for i in 0..2 {
        let obj = fs::read(staged.join(format!("b{i:05}.o"))).unwrap();
        assert_eq!(&obj[..4], b"\x7fELF");
    }
    let _ = fs::remove_dir_all(&staged);

    // Second run hits `<cache>/thinlto/` without recompiling untouched units.
    let mut args2 = vec![
        OsString::from("-O3"),
        OsString::from("-flto=thin"),
        OsString::from("-Wl,--thinlto-jobs=2"),
        OsString::from(format!("-Wl,--thinlto-cache-dir={}", cache.display())),
        OsString::from(format!("@{}", rsp.display())),
    ];
    let staged2 = shim::lower_distributed_thinlto(&mut args2, triple, &clang_bin, &lld_bin)
        .expect("cached distributed thinlto succeeds")
        .expect("staging dir 2");
    for i in 0..2 {
        assert_eq!(
            &fs::read(staged2.join(format!("b{i:05}.o"))).unwrap()[..4],
            b"\x7fELF"
        );
    }
    let _ = fs::remove_dir_all(&staged2);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
mod fake_toolchain {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Output;

    /// A project directory and the scripts that stand in for Clang and for the runner.
    pub struct Setup {
        pub root: PathBuf,
        pub log: PathBuf,
        pub clang: PathBuf,
        pub runner: PathBuf,
    }

    fn script(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn setup(name: &str, main: &str) -> Setup {
        let root = scratch(name);
        fs::write(root.join("Main.tz"), main).unwrap();
        let log = root.join("log.txt");
        // Records one line per run and writes a program in place of the executable: it prints
        // "ran" without arguments, and fails when it is asked for test 1.
        let clang = root.join("fake-clang");
        script(
            &clang,
            r#"#!/bin/sh
for argument in "$@"; do
  if [ "$argument" = "--version" ]; then echo "fake clang version 21.0.0"; exit 0; fi
done
echo "clang $*" >> "$FAKE_LOG"
output=""
previous=""
for argument in "$@"; do
  if [ "$previous" = "-o" ]; then output="$argument"; fi
  previous="$argument"
done
cat > "$output" <<'PROGRAM'
#!/bin/sh
case "$1" in
  "") echo ran;;
  1) echo "boom" >&2; exit 1;;
esac
PROGRAM
chmod +x "$output"
"#,
        );
        // Records its arguments, drops its own leading option, and runs the executable that follows.
        let runner = root.join("fake-runner");
        script(
            &runner,
            "#!/bin/sh\necho \"runner $*\" >> \"$FAKE_LOG\"\nshift\nexec \"$@\"\n",
        );
        Setup {
            root,
            log,
            clang,
            runner,
        }
    }

    impl Setup {
        pub fn command(&self, arguments: &[&str]) -> Command {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
            command
                .args(arguments)
                .arg(&self.root)
                .env("TSUZURI_CLANG", &self.clang)
                .env("TSUZURI_CACHE_DIR", self.root.join("cache"))
                .env("FAKE_LOG", &self.log)
                .env_remove("TSUZURI_RUNNER")
                .env_remove("TSUZURI_SYSROOT");
            command
        }

        pub fn log(&self) -> String {
            fs::read_to_string(&self.log).unwrap_or_default()
        }

        pub fn runner_command(&self) -> String {
            format!("{} --marker", self.runner.display())
        }
    }

    pub fn text(output: &Output) -> (String, String) {
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

#[cfg(unix)]
fn foreign() -> Triple {
    Triple::ALL
        .into_iter()
        .find(|triple| Some(*triple) != Triple::host() && triple.os() == Os::Linux)
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_foreign_target_runs_through_the_runner_and_only_then() {
    use fake_toolchain::{setup, text};
    let setup = setup("run", "let total = 40 + 2\ntotal\n");
    let triple = foreign();
    // Without a runner the program is not even built.
    let output = setup
        .command(&["run", "--no-cache", "--target", triple.name()])
        .output()
        .unwrap();
    let (stdout, stderr) = text(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains(&format!(
            "error[E2000]: cannot run {0} programs on this machine; run the program on a {0} machine, set TSUZURI_RUNNER to a command that runs {0} executables (such as qemu-user, Wine, or an emulator wrapper), or use 'tsuzuri build --target {0}'",
            triple.name()
        )),
        "{stderr}"
    );
    assert_eq!(setup.log(), "");
    // A blank runner is no runner.
    let blank = setup
        .command(&["run", "--no-cache", "--target", triple.name()])
        .env("TSUZURI_RUNNER", "  ")
        .output()
        .unwrap();
    assert_eq!(blank.status.code(), Some(1));
    assert_eq!(setup.log(), "");
    // A runner that does not exist is named in the error, not the program it was to start.
    let missing = setup
        .command(&["run", "--no-cache", "--target", triple.name()])
        .env("TSUZURI_RUNNER", "/no/such/runner --flag")
        .output()
        .unwrap();
    let (_, stderr) = text(&missing);
    assert_eq!(missing.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("cannot start the runner of TSUZURI_RUNNER '/no/such/runner': "),
        "{stderr}"
    );
    // The program was built, and nothing was started.
    assert!(setup.log().starts_with("clang "), "{}", setup.log());
    assert!(!setup.log().contains("runner "), "{}", setup.log());
    fs::remove_file(&setup.log).unwrap();
    // With one, the program is built for the target, cross-linked, and started through the runner.
    let output = setup
        .command(&["run", "--no-cache", "--target", triple.name()])
        .env("TSUZURI_RUNNER", setup.runner_command())
        .env("TSUZURI_SYSROOT", "/fake/sysroot")
        .output()
        .unwrap();
    let (stdout, stderr) = text(&output);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(stdout, "ran\n");
    let log = setup.log();
    let compile = log.lines().next().unwrap();
    assert!(
        compile.contains(&format!("--target={}", triple.clang_target()))
            && compile.contains("--sysroot=/fake/sysroot")
            && compile.contains("-fuse-ld=lld")
            && compile.contains("-fPIC"),
        "{compile}"
    );
    let runner = log
        .lines()
        .find(|line| line.starts_with("runner "))
        .unwrap();
    assert!(runner.starts_with("runner --marker "), "{runner}");
    // The runner receives the executable and then the program's arguments, of which `run` has none.
    assert!(runner.ends_with("/program"), "{runner}");
    // The machine's own target needs no runner, and a runner is not used for it.
    if let Some(host) = Triple::host() {
        let before = setup.log();
        let output = setup
            .command(&["run", "--no-cache", "--target", host.name()])
            .env("TSUZURI_RUNNER", setup.runner_command())
            .output()
            .unwrap();
        let (stdout, stderr) = text(&output);
        assert!(output.status.success(), "{stderr}");
        assert_eq!(stdout, "ran\n");
        let added = &setup.log()[before.len()..];
        assert!(!added.contains("runner "), "{added}");
        assert!(added.contains(&format!("--target={}", host.clang_target())));
        assert!(!added.contains("-fuse-ld=lld"));
    }
    fs::remove_dir_all(setup.root).unwrap();
}

#[cfg(unix)]
#[test]
fn a_foreign_target_tests_through_the_runner_and_reports_each_test() {
    use fake_toolchain::{setup, text};
    let setup = setup(
        "test",
        "test \"first\" = assert true\ntest \"second\" = assert true\n",
    );
    let triple = foreign();
    let refused = setup
        .command(&["test", "--target", triple.name()])
        .output()
        .unwrap();
    let (_, stderr) = text(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "cannot run {0} tests on this machine; run 'tsuzuri test' on a {0} machine, set TSUZURI_RUNNER to a command that runs {0} executables",
            triple.name()
        )),
        "{stderr}"
    );
    assert_eq!(setup.log(), "");
    // A runner that does not exist is named in the error, and no test is reported as failed.
    let missing = setup
        .command(&["test", "--target", triple.name()])
        .env("TSUZURI_RUNNER", "/no/such/runner")
        .output()
        .unwrap();
    let (_, stderr) = text(&missing);
    assert_eq!(missing.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("cannot start the runner of TSUZURI_RUNNER '/no/such/runner': "),
        "{stderr}"
    );
    assert!(!stderr.contains("not ok"), "{stderr}");
    fs::remove_file(&setup.log).unwrap();
    let output = setup
        .command(&["test", "--target", triple.name(), "--json"])
        .env("TSUZURI_RUNNER", setup.runner_command())
        .output()
        .unwrap();
    let (stdout, stderr) = text(&output);
    // The fake program fails test 1 and passes test 0, so the run fails and names both.
    assert_eq!(output.status.code(), Some(1), "{stdout}\n{stderr}");
    assert!(stdout.contains("\"passed\":1,\"failed\":1"), "{stdout}");
    let log = setup.log();
    let runs: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with("runner "))
        .collect();
    assert_eq!(runs.len(), 2, "{log}");
    let mut indices = Vec::new();
    for run in &runs {
        assert!(run.starts_with("runner --marker "), "{run}");
        assert!(run.contains("/tests "), "{run}");
        indices.push(run.rsplit(' ').next().unwrap());
    }
    indices.sort_unstable();
    assert_eq!(indices, ["0", "1"]);
    // Coverage reads files that the runner's program writes, and a debug runner is a native program.
    for arguments in [
        vec![
            "test",
            "--target",
            triple.name(),
            "--coverage",
            "coverage.lcov",
        ],
        vec![
            "test",
            "--target",
            triple.name(),
            "--index",
            "0",
            "-g",
            "-o",
            "debug-runner",
        ],
    ] {
        let output = setup
            .command(&arguments)
            .env("TSUZURI_RUNNER", setup.runner_command())
            .output()
            .unwrap();
        let (_, stderr) = text(&output);
        assert_eq!(output.status.code(), Some(1), "{arguments:?}\n{stderr}");
        assert!(
            stderr.contains("needs a target this machine runs"),
            "{stderr}"
        );
    }
    // A benchmark measures the machine it runs on.
    let bench = setup
        .command(&["bench", "--target", triple.name()])
        .env("TSUZURI_RUNNER", setup.runner_command())
        .output()
        .unwrap();
    assert!(text(&bench).1.contains("cannot run"), "{}", text(&bench).1);
    fs::remove_dir_all(setup.root).unwrap();
}

#[cfg(unix)]
#[test]
fn runtimes_a_target_lacks_are_refused_before_any_tool_runs() {
    use fake_toolchain::{setup, text};
    const OS: &str = "def main :: unit -> i32 = \\() ->\n    let! home = Env.var \"HOME\"\n    0\n";
    const NET: &str = "def main :: unit -> i32 = \\() ->\n    let address = Maybe.get (Net.parse_address (ref \"127.0.0.1:9\"))\n    let! outcome = Net.connect address (Maybe.Some 100)\n    do! IO.puts (Result.is_ok (ref outcome))\n    0\n";
    for (source, name) in [(OS, "os"), (NET, "net")] {
        let setup = setup(name, source);
        for triple in Triple::ALL {
            // A Clang that does not exist: a build that passes the checks fails to start it.
            let output = setup
                .command(&["build", "--no-cache", "--json", "--target", triple.name()])
                .env("TSUZURI_CLANG", setup.root.join("missing-clang"))
                .output()
                .unwrap();
            let (_, stderr) = text(&output);
            let platform = Platform::new(Some(triple));
            let supported = if name == "os" {
                platform.os_apis()
            } else {
                platform.net()
            };
            assert_eq!(
                output.status.code(),
                Some(1),
                "{name} {}: {stderr}",
                triple.name()
            );
            if supported {
                assert!(
                    stderr.contains("cannot execute") && stderr.contains("missing-clang"),
                    "{name} {}: {stderr}",
                    triple.name()
                );
            } else {
                assert!(
                    stderr.contains("\"code\":\"E2002\""),
                    "{name} {}: {stderr}",
                    triple.name()
                );
                assert!(
                    !stderr.contains("cannot execute"),
                    "{name} {}: {stderr}",
                    triple.name()
                );
            }
        }
        // The gates read the target's table, not the machine the compiler runs on.
        fs::remove_dir_all(setup.root).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_sysroot_the_target_cannot_read_is_refused_before_any_tool_runs() {
    use fake_toolchain::{setup, text};
    let setup = setup("sysroot", "def main :: unit -> i32 = \\() -> 0\n");
    for triple in [Triple::X86_64WindowsMsvc, Triple::Aarch64WindowsMsvc] {
        let arguments = [
            "build",
            "--no-cache",
            "--json",
            "--target",
            triple.name(),
            "--emit",
            "object",
        ];
        let output = setup
            .command(&arguments)
            .env("TSUZURI_CLANG", setup.root.join("missing-clang"))
            .env("TSUZURI_SYSROOT", "/some/sysroot")
            .output()
            .unwrap();
        let (_, stderr) = text(&output);
        assert_eq!(output.status.code(), Some(2), "{}: {stderr}", triple.name());
        assert!(
            stderr.contains("\"code\":\"E2000\"")
                && stderr.contains(&format!(
                    "TSUZURI_SYSROOT does not apply to {}",
                    triple.name()
                )),
            "{}: {stderr}",
            triple.name()
        );
        assert!(!stderr.contains("cannot execute"), "{stderr}");
    }
    fs::remove_dir_all(setup.root).unwrap();
}

#[cfg(unix)]
#[test]
fn a_different_triple_or_sysroot_never_reuses_a_cached_build() {
    use fake_toolchain::{setup, text};
    // A float result keeps the numeric runtime in the build: an integer's text has no object of its own.
    let setup = setup("cache", "let total = 40.0 + 2.0\ntotal\n");
    let mut targets = Triple::ALL
        .into_iter()
        .filter(|triple| triple.os() == Os::Linux);
    let (first, second) = (targets.next().unwrap(), targets.next().unwrap());
    let build = |triple: Triple, sysroot: &str| {
        let output = setup
            .command(&["build", "--target", triple.name(), "-o", "program"])
            .current_dir(&setup.root)
            .env("TSUZURI_SYSROOT", sysroot)
            .env("TSUZURI_THREADS", "2")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output).1);
        setup
            .log()
            .lines()
            .filter(|line| line.starts_with("clang "))
            .count()
    };
    // Each cold -O3 configuration compiles its numeric object and user module in parallel, then links (PB47 Phase 2).
    assert_eq!(build(first, "/a"), 3);
    // The same build again is a cache hit: the compiler runs no Clang.
    assert_eq!(build(first, "/a"), 3);
    // Another sysroot, another target, or both make another artifact.
    assert_eq!(build(first, "/b"), 6);
    assert_eq!(build(second, "/b"), 9);
    assert_eq!(build(second, "/b"), 9);
    assert_eq!(build(first, "/a"), 9);
    fs::remove_dir_all(setup.root).unwrap();
}

#[cfg(unix)]
#[test]
fn manifest_macos_frameworks_appear_only_on_mach_o_links() {
    use fake_toolchain::{setup, text};
    let setup = setup("m20-manifest", "def main :: unit -> i32 = \\() -> 0i32\n");
    fs::write(
        setup.root.join("Tsuzuri.toml"),
        "[package]\nname = \"fwapp\"\nversion = \"0.1.0\"\n[native]\nframeworks = [\"AppKit\"]\nrpath = [\"@executable_path/../Frameworks\"]\n",
    )
    .unwrap();

    // Linux target silently ignores manifest `[native] frameworks` and `rpath`.
    let linux_out = setup
        .command(&[
            "build",
            "--no-cache",
            "--target",
            "x86_64-unknown-linux-gnu",
            "-o",
            setup.root.join("linux-bin").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(linux_out.status.success(), "{}", text(&linux_out).1);
    let linux_log = setup.log();
    assert!(!linux_log.contains("-framework"), "{linux_log}");
    assert!(!linux_log.contains("-rpath"), "{linux_log}");

    // macOS target emits `-framework AppKit` and `-Wl,-rpath,...`.
    fs::remove_file(&setup.log).unwrap();
    let mac_out = setup
        .command(&[
            "build",
            "--no-cache",
            "--target",
            "aarch64-apple-darwin",
            "-o",
            setup.root.join("mac-bin").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(mac_out.status.success(), "{}", text(&mac_out).1);
    let mac_log = setup.log();
    assert!(mac_log.contains("-framework AppKit"), "{mac_log}");
    assert!(
        mac_log.contains("-Wl,-rpath,@executable_path/../Frameworks"),
        "{mac_log}"
    );
    fs::remove_dir_all(setup.root).unwrap();
}
