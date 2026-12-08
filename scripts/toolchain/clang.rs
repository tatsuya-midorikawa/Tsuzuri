use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

/// What the compiler asked for with `--target=<Clang target>`, as the two compilers need it.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub wasm: bool,
    /// Zig's target for linking and for compiling C, if Zig has one.
    pub zig: Option<String>,
    /// The target of the LLVM Clang that compiles IR.
    pub llvm: String,
}

/// The Clang targets that the compiler passes for `--target TRIPLE`, with Zig's name for each. Zig
/// ships the C library of every one of them, using MinGW for the Windows MSVC triples.
const NATIVE_TARGETS: [(&str, &str); 9] = [
    ("arm64-apple-macosx12.0.0", "aarch64-macos.12.0"),
    ("aarch64-unknown-linux-gnu", "aarch64-linux-gnu"),
    ("x86_64-unknown-linux-gnu", "x86_64-linux-gnu"),
    ("aarch64-unknown-linux-musl", "aarch64-linux-musl"),
    ("x86_64-unknown-linux-musl", "x86_64-linux-musl"),
    ("aarch64-w64-windows-gnu", "aarch64-windows-gnu"),
    ("x86_64-w64-windows-gnu", "x86_64-windows-gnu"),
    ("aarch64-pc-windows-msvc", "aarch64-windows-gnu"),
    ("x86_64-pc-windows-msvc", "x86_64-windows-gnu"),
];

fn parse_macos_version(text: &str) -> Option<(u16, u16, u16)> {
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split('.');
    let part = |s: &str| -> Option<u16> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let major = part(parts.next()?)?;
    let minor = match parts.next() {
        Some(s) => part(s)?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(s) => part(s)?,
        None => 0,
    };
    if parts.next().is_some() || major < 12 {
        return None;
    }
    Some((major, minor, patch))
}

fn zig_macos_version((major, minor, patch): (u16, u16, u16)) -> String {
    if patch == 0 {
        format!("{major}.{minor}")
    } else {
        format!("{major}.{minor}.{patch}")
    }
}

/// Maps the `--target=` value of a run, if it has one, and the machine the launcher runs on.
///
/// Without a value the machine decides: macOS 12 or later, musl Linux, and MinGW Windows. The MSVC
/// targets name the MSVC runtime, which Zig does not have: only a Windows launcher accepts them,
/// and it links MinGW for them, as it always has for the target the compiler passes there.
pub fn resolve(target: Option<&str>, os: &str, arch: &str) -> Result<Request, String> {
    resolve_with_macos(target, None, None, os, arch)
}

pub fn resolve_with_macos(
    target: Option<&str>,
    mmacosx_min: Option<&str>,
    deployment_env: Option<&str>,
    os: &str,
    arch: &str,
) -> Result<Request, String> {
    if os == "macos" && arch != "aarch64" {
        return Err("the macOS toolchain requires ARM64".to_owned());
    }
    match target {
        Some("wasm32-unknown-unknown") => Ok(Request {
            wasm: true,
            zig: Some("wasm32-freestanding".to_owned()),
            llvm: "wasm32-unknown-unknown".to_owned(),
        }),
        Some(value) => {
            if value
                .strip_prefix("x86_64-apple-")
                .is_some_and(|system| system.starts_with("darwin") || system.starts_with("macos"))
            {
                return Err("the macOS toolchain supports only ARM64 targets".to_owned());
            }
            if let Some(version_str) = value
                .strip_prefix("arm64-apple-macosx")
                .or_else(|| value.strip_prefix("aarch64-apple-macosx"))
            {
                let Some(version) = parse_macos_version(version_str) else {
                    return Err(format!(
                        "invalid macOS target version '{version_str}' in '{value}'; expected 12.0 or later"
                    ));
                };
                return Ok(Request {
                    wasm: false,
                    zig: Some(format!("aarch64-macos.{}", zig_macos_version(version))),
                    llvm: value.to_owned(),
                });
            }
            let windows_msvc = value.ends_with("-pc-windows-msvc");
            let architecture = value.split('-').next().unwrap_or_default();
            if windows_msvc && os != "windows" {
                return Err(format!(
                    "the bundled toolchain links MinGW, not the MSVC runtime of {value}; build {architecture}-pc-windows-gnu instead"
                ));
            }
            let zig = NATIVE_TARGETS
                .iter()
                .find(|(clang, _)| *clang == value)
                .map(|(_, zig)| (*zig).to_owned());
            Ok(Request {
                wasm: false,
                zig,
                llvm: if windows_msvc {
                    format!("{architecture}-w64-windows-gnu")
                } else {
                    value.to_owned()
                },
            })
        }
        None => {
            let architecture = match arch {
                "x86_64" => "x86_64",
                "aarch64" => "aarch64",
                _ => return Err("the bundled native toolchain requires x64 or ARM64".to_owned()),
            };
            let (zig_system, llvm_system) = match os {
                "macos" => {
                    let chosen = mmacosx_min
                        .or_else(|| deployment_env.filter(|s| !s.is_empty()))
                        .unwrap_or("12.0");
                    let Some(ver) = parse_macos_version(chosen) else {
                        return Err(format!(
                            "invalid macOS minimum version '{chosen}'; expected 12.0 or later"
                        ));
                    };
                    (
                        format!("macos.{}", zig_macos_version(ver)),
                        format!("apple-macosx{}.{}.{}", ver.0, ver.1, ver.2),
                    )
                }
                "linux" => ("linux-musl".to_owned(), "unknown-linux-musl".to_owned()),
                "windows" => ("windows-gnu".to_owned(), "w64-windows-gnu".to_owned()),
                _ => return Err("unsupported Tsuzuri toolchain operating system".to_owned()),
            };
            Ok(Request {
                wasm: false,
                zig: Some(format!("{architecture}-{zig_system}")),
                llvm: format!("{arch}-{llvm_system}"),
            })
        }
    }
}

/// The arguments that Zig answers with a warning: it brings its own C library, and always links
/// with LLD.
fn is_dropped(argument: &str) -> bool {
    argument == "-fuse-ld=lld" || argument == "-Werror=incompatible-sysroot"
}

/// W40: whether an argument of a `-x ir` run also goes to the compile of the IR, which reads
/// compile options only. Linker (`-Wl,`) and preprocessor (`-Wp,`) arguments go to the link run
/// alone: a compile warns that they are unused, and the link run still receives every argument.
pub fn compiles_ir(text: &str) -> bool {
    if text.starts_with("-Wl,") || text.starts_with("-Wp,") {
        return false;
    }
    text.starts_with("-O")
        || text.starts_with("-W")
        || text.starts_with("-m")
        || text == "-g"
        || text == "-fPIC"
        // `-flto=thin` makes this compile write bitcode with the ThinLTO summary (PR08).
        || text.starts_with("-flto")
        || text == "-ffunction-sections"
        || text == "-fdata-sections"
}

/// W37 / G51: the arguments that make Zig's Debug-mode UBSan trap with the same checks it has by
/// default and strip directory prefixes from the UBSan source-location strings (such as
/// `<stage>/zig/lib/include/cpuid.h` in Linux x64 `-O0` `.rodata.str1.1`).
pub const UBSAN_TRAP: [&str; 3] = [
    "-fsanitize-trap=undefined",
    "-fno-sanitize=function",
    "-fsanitize-undefined-strip-path-components=-1",
];

/// G51: the arguments that keep a compile-only (`-c`) `zig cc` run without `-g*` free of default
/// DWARF/CodeView debug info and Windows `S_OBJNAME` temporary paths, matching Clang's default so
/// bundled runtime objects are byte-for-byte reproducible across staging directories.
pub const NO_DEBUG_INFO: [&str; 2] = ["-g0", "-s"];

fn strip_response_file_prefix(argument: &OsString) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let bytes = argument.as_bytes();
        (bytes.len() > 1 && bytes[0] == b'@')
            .then(|| PathBuf::from(OsString::from_vec(bytes[1..].to_vec())))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<u16> = argument.encode_wide().collect();
        (wide.len() > 1 && wide[0] == u16::from(b'@'))
            .then(|| PathBuf::from(OsString::from_wide(&wide[1..])))
    }
    #[cfg(not(any(unix, windows)))]
    {
        argument
            .to_str()
            .and_then(|text| text.strip_prefix('@'))
            .filter(|rsp| !rsp.is_empty())
            .map(PathBuf::from)
    }
}

fn takes_separate_operand(flag: &str) -> bool {
    matches!(
        flag,
        "-o" | "-I"
            | "-isystem"
            | "-iquote"
            | "-include"
            | "-imacros"
            | "-idirafter"
            | "-MF"
            | "-MT"
            | "-MQ"
            | "-D"
            | "-U"
            | "-L"
            | "-l"
            | "-F"
            | "-framework"
            | "-x"
            | "-target"
            | "-Xclang"
            | "-Xlinker"
    )
}

#[derive(Default)]
struct CompileFlags {
    compile_c: bool,
    compile_s: bool,
    preprocess: bool,
    has_sanitizer: bool,
    has_debug: bool,
    last_opt: Option<String>,
}

fn scan_compile_args(
    arguments: &[OsString],
    base_dir: Option<&std::path::Path>,
    active: &mut Vec<PathBuf>,
    skip_next: &mut bool,
    flags: &mut CompileFlags,
) {
    for argument in arguments {
        if let Some(rsp_path) = strip_response_file_prefix(argument)
            && active.len() < 16
        {
            let resolved = if rsp_path.is_relative() {
                base_dir
                    .map(|dir| dir.join(&rsp_path))
                    .filter(|candidate| candidate.is_file())
                    .unwrap_or(rsp_path)
            } else {
                rsp_path
            };
            let canonical = fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
            if active.contains(&canonical) {
                continue;
            }
            if let Ok(contents) = fs::read_to_string(&resolved) {
                active.push(canonical);
                let tokens = parse_rsp_tokens(&contents);
                scan_compile_args(&tokens, resolved.parent(), active, skip_next, flags);
                active.pop();
                continue;
            }
        }
        if *skip_next {
            *skip_next = false;
            continue;
        }
        let Some(text) = argument.to_str() else {
            continue;
        };
        if takes_separate_operand(text) {
            *skip_next = true;
            continue;
        }
        if text.starts_with("-fsanitize") || text.starts_with("-fno-sanitize") {
            flags.has_sanitizer = true;
        } else if text.starts_with("-g") {
            flags.has_debug = true;
        } else if text == "-c" {
            flags.compile_c = true;
        } else if text == "-S" {
            flags.compile_s = true;
        } else if text == "-E" {
            flags.preprocess = true;
        } else if text.starts_with("-O") {
            flags.last_opt = Some(text.to_owned());
        }
    }
}

/// W37: whether a `zig cc` run with these arguments compiles C with the UBSan that Zig turns on at
/// its Debug level (no `-O`, or a last `-O` that is `-O0`, `-Og` or `-O`) and the command names no
/// sanitizer. Its handlers live in Zig's UBSan runtime, which only a Debug link by Zig adds, so
/// such an object fails in a release link, in wasm-ld, and in every other linker. A link run keeps
/// Zig's default: adding `UBSAN_TRAP` there stops Zig from adding the runtime that the objects of a
/// Debug link may still call.
pub fn ubsan_trap(arguments: &[OsString]) -> bool {
    let mut active = Vec::new();
    let mut skip_next = false;
    let mut flags = CompileFlags::default();
    scan_compile_args(arguments, None, &mut active, &mut skip_next, &mut flags);
    !flags.has_sanitizer
        && (flags.compile_c || flags.compile_s)
        && matches!(flags.last_opt.as_deref(), None | Some("-O0" | "-Og" | "-O"))
}

/// G51: whether a `zig cc` run with these arguments is an object compile (`-c`, not `-E` or link)
/// that did not pass any `-g*` debug flag. Unlike Clang, `zig cc` enables full DWARF/CodeView
/// debug info by default at every optimization level (embedding working-directory and toolchain
/// paths) and records a random Zig cache temporary path in Windows `S_OBJNAME`. Passing
/// `NO_DEBUG_INFO` (`-g0 -s`) matches Clang's default without affecting link runs or `-g` builds.
pub fn no_debug_info(arguments: &[OsString]) -> bool {
    let mut active = Vec::new();
    let mut skip_next = false;
    let mut flags = CompileFlags::default();
    scan_compile_args(arguments, None, &mut active, &mut skip_next, &mut flags);
    flags.compile_c && !flags.compile_s && !flags.preprocess && !flags.has_debug
}

/// Whether a WebAssembly invocation of `tsuzuri-clang` needs only Clang's freestanding headers
/// (`<stdint.h>`, `<stddef.h>`, `<stdatomic.h>`), allowing the Zig-less ARM64 Windows bundle to
/// compile freestanding WebAssembly C runtime units (`tzroutine-jspi.c`, `task-wasm-threads.c`).
pub fn wasm_freestanding_compile(arguments: &[OsString]) -> bool {
    arguments.iter().any(|argument| argument == "--version")
        || (arguments
            .iter()
            .any(|argument| argument == "-c" || argument == "-S" || argument == "-E")
            && arguments
                .iter()
                .any(|argument| argument == "-ffreestanding"))
}

fn main() -> ExitCode {
    let executable = env::current_exe().expect("cannot locate the bundled Clang launcher");
    let root = executable.parent().unwrap().parent().unwrap();
    let zig = env::var_os("TSUZURI_ZIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            root.join("zig")
                .join(if cfg!(windows) { "zig.exe" } else { "zig" })
        });
    let clang = env::var_os("TSUZURI_LLVM_CLANG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            root.join("bin")
                .join(if cfg!(windows) { "clang.exe" } else { "clang" })
        });
    let mut arguments: Vec<_> = env::args_os().skip(1).collect();
    let requested = arguments
        .iter()
        .position(|argument| {
            argument
                .to_str()
                .is_some_and(|text| text.starts_with("--target="))
        })
        .map(|position| arguments.remove(position));
    let mmacosx_min = arguments
        .iter()
        .position(|argument| {
            argument
                .to_str()
                .is_some_and(|text| text.starts_with("-mmacosx-version-min="))
        })
        .map(|position| arguments.remove(position));
    let env_deployment = env::var("MACOSX_DEPLOYMENT_TARGET").ok();
    let request = match resolve_with_macos(
        requested
            .as_ref()
            .and_then(|argument| argument.to_str())
            .and_then(|text| text.strip_prefix("--target=")),
        mmacosx_min
            .as_ref()
            .and_then(|argument| argument.to_str())
            .and_then(|text| text.strip_prefix("-mmacosx-version-min=")),
        env_deployment.as_deref(),
        env::consts::OS,
        env::consts::ARCH,
    ) {
        Ok(request) => request,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    arguments.retain(|argument| !argument.to_str().is_some_and(is_dropped));
    if arguments.iter().any(|argument| {
        argument
            .to_str()
            .is_some_and(|text| text == "-isysroot" || text.starts_with("--sysroot"))
    }) {
        eprintln!(
            "the bundled toolchain brings its own C library and cannot use a sysroot; unset TSUZURI_SYSROOT, or set TSUZURI_CLANG to a Clang that uses it"
        );
        return ExitCode::FAILURE;
    }
    if arguments.iter().any(|argument| argument == "--version")
        && !Command::new(&clang)
            .arg("--version")
            .status()
            .is_ok_and(|status| status.success())
    {
        return ExitCode::FAILURE;
    }
    let mut temporary = None;
    if let Some(language) = arguments
        .windows(2)
        .position(|pair| pair[0] == "-x" && pair[1] == "ir")
    {
        arguments.drain(language..language + 2);
        let inputs: Vec<usize> = arguments
            .iter()
            .enumerate()
            .filter_map(|(idx, argument)| {
                PathBuf::from(argument)
                    .extension()
                    .is_some_and(|extension| extension == "ll" || extension == "bc")
                    .then_some(idx)
            })
            .collect();
        if inputs.is_empty() {
            eprintln!("missing LLVM IR input");
            return ExitCode::FAILURE;
        }
        let mut compilation = Command::new(&clang);
        compilation.args(["-target", &request.llvm, "-x", "ir", "-c"]);
        let mut index = 0;
        while index < arguments.len() {
            let argument = &arguments[index];
            let text = argument.to_string_lossy();
            // W35: forward cc1 `-Xclang <arg>` pairs (`-Xclang -mlink-bitcode-file -Xclang <bc>`) intact,
            // instead of splitting `-mlink-bitcode-file` through the `-m*` rule below.
            if text == "-Xclang" {
                if let Some(next) = arguments.get(index + 1) {
                    compilation.arg("-Xclang").arg(next);
                    index += 2;
                    continue;
                }
            } else if compiles_ir(&text) {
                compilation.arg(argument);
            }
            index += 1;
        }
        if arguments.iter().any(|argument| argument == "-c") {
            for &idx in &inputs {
                compilation.arg(&arguments[idx]);
            }
            if let Some(output) = arguments.iter().position(|argument| argument == "-o") {
                compilation.arg("-o").arg(&arguments[output + 1]);
            }
            return execute(&mut compilation);
        }
        let input = inputs[0];
        compilation.arg(&arguments[input]);
        let directory = env::temp_dir().join(format!(
            "tsuzuri-clang-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        if let Err(error) = fs::create_dir(&directory) {
            eprintln!("cannot create Clang staging directory: {error}");
            return ExitCode::FAILURE;
        }
        let object = directory.join("module.o");
        compilation.arg("-o").arg(&object);
        let result = execute(&mut compilation);
        if result != ExitCode::SUCCESS {
            let _ = fs::remove_dir_all(&directory);
            return result;
        }
        arguments[input] = OsString::from(object);
        temporary = Some(directory);
    }
    let Some(zig_target) = request.zig else {
        if let Some(directory) = temporary {
            let _ = fs::remove_dir_all(directory);
        }
        eprintln!(
            "the bundled toolchain has no C library for {}; set TSUZURI_CLANG to a Clang with that target's SDK",
            request.llvm
        );
        return ExitCode::FAILURE;
    };
    let mut thinlto_temp = None;
    let is_link = !arguments
        .iter()
        .any(|argument| argument == "-c" || argument == "-S" || argument == "-E");
    if is_link && !request.wasm && arguments.iter().any(|arg| arg == "-flto=thin") {
        let lld = env::var_os("TSUZURI_LLD")
            .or_else(|| env::var_os("TSUZURI_WASM_LD"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                root.join("bin").join(if cfg!(windows) {
                    "wasm-ld.exe"
                } else {
                    "wasm-ld"
                })
            });
        match lower_distributed_thinlto(&mut arguments, &request.llvm, &clang, &lld) {
            Ok(dir) => thinlto_temp = dir,
            Err(code) => {
                if let Some(directory) = temporary {
                    let _ = fs::remove_dir_all(directory);
                }
                return code;
            }
        }
    }
    // Zig 0.16.0 crashes while linking on ARM64 Windows hosts, so that bundle ships llvm-mingw.
    let mut command = if cfg!(all(windows, target_arch = "aarch64")) {
        let sysroot = root.join("mingw");
        if request.wasm {
            if !wasm_freestanding_compile(&arguments) {
                if let Some(directory) = temporary {
                    let _ = fs::remove_dir_all(directory);
                }
                if let Some(directory) = thinlto_temp {
                    let _ = fs::remove_dir_all(directory);
                }
                eprintln!(
                    "the bundled ARM64 toolchain has no WASI C library for {}; set TSUZURI_CLANG to a Clang with wasi-libc",
                    request.llvm
                );
                return ExitCode::FAILURE;
            }
            let mut command = Command::new(&clang);
            command
                .args(["-target", &request.llvm, "--sysroot"])
                .arg(root)
                .arg("-resource-dir")
                .arg(sysroot.join("lib").join("clang").join("21"));
            command
        } else {
            if !(request.llvm.starts_with("aarch64-") && request.llvm.ends_with("-windows-gnu")) {
                if let Some(directory) = temporary {
                    let _ = fs::remove_dir_all(directory);
                }
                if let Some(directory) = thinlto_temp {
                    let _ = fs::remove_dir_all(directory);
                }
                eprintln!(
                    "the bundled ARM64 toolchain links ARM64 Windows only, not {}",
                    request.llvm
                );
                return ExitCode::FAILURE;
            }
            let mut command = Command::new(&clang);
            command
                .args(["-target", &request.llvm, "--sysroot"])
                .arg(&sysroot)
                .arg("-resource-dir")
                .arg(sysroot.join("lib").join("clang").join("21"));
            if !arguments
                .iter()
                .any(|argument| argument == "-c" || argument == "-S" || argument == "-E")
            {
                let mut linker = OsString::from("--ld-path=");
                linker.push(root.join("bin").join("ld.lld.exe"));
                command
                    .args(["-fuse-ld=lld", "-rtlib=compiler-rt", "-unwindlib=none"])
                    .arg(linker);
            }
            command
        }
    } else {
        let mut command = Command::new(zig);
        command.args(["cc", "-target", &zig_target]);
        if ubsan_trap(&arguments) {
            command.args(UBSAN_TRAP);
        }
        if no_debug_info(&arguments) {
            command.args(NO_DEBUG_INFO);
        }
        command
    };
    let result = execute(command.args(arguments));
    if let Some(directory) = temporary {
        let _ = fs::remove_dir_all(directory);
    }
    if let Some(directory) = thinlto_temp {
        let _ = fs::remove_dir_all(directory);
    }
    result
}

fn is_bitcode_file(path: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 4];
    file.read(&mut head).ok() == Some(4)
        && (head.starts_with(b"BC\xC0\xDE") || head == [0xDE, 0xC0, 0x17, 0x0B])
}

fn parse_rsp_tokens(text: &str) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        let mut item = String::new();
        let mut quote: Option<char> = None;
        while let Some(&c) = chars.peek() {
            if let Some(q) = quote {
                chars.next();
                if c == q {
                    quote = None;
                } else if c == '\\'
                    && q == '"'
                    && let Some(&next) = chars.peek()
                    && (next == '"' || next == '\\')
                {
                    item.push(chars.next().unwrap());
                } else {
                    item.push(c);
                }
            } else if c.is_whitespace() {
                break;
            } else if c == '"' || c == '\'' {
                chars.next();
                quote = Some(c);
            } else {
                item.push(chars.next().unwrap());
            }
        }
        out.push(OsString::from(item));
    }
    out
}

fn sha256_bytes(chunks: &[&[u8]]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let compress = |state: &mut [u32; 8], block: &[u8; 64]| {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    };
    let mut buf = [0u8; 64];
    let mut buf_len = 0usize;
    let mut total_bits = 0u64;
    for chunk in chunks {
        total_bits = total_bits.wrapping_add((chunk.len() as u64) * 8);
        let mut src = *chunk;
        while !src.is_empty() {
            let take = (64 - buf_len).min(src.len());
            buf[buf_len..buf_len + take].copy_from_slice(&src[..take]);
            buf_len += take;
            src = &src[take..];
            if buf_len == 64 {
                compress(&mut state, &buf);
                buf_len = 0;
            }
        }
    }
    buf[buf_len] = 0x80;
    buf_len += 1;
    if buf_len > 56 {
        buf[buf_len..64].fill(0);
        compress(&mut state, &buf);
        buf_len = 0;
    }
    buf[buf_len..56].fill(0);
    buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
    compress(&mut state, &buf);
    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn prune_distributed_thinlto_if_due(dir: &std::path::Path) {
    const PRUNE_INTERVAL_SECS: u64 = 10 * 60;
    const MAX_BYTES: u64 = 1024 * 1024 * 1024;
    const MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;
    const STALE_TMP_SECS: u64 = 60 * 60;

    let marker = dir.join(".dt-evicted");
    let due = fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|age| age.as_secs() >= PRUNE_INTERVAL_SECS);
    if !due {
        return;
    }
    let _ = fs::write(&marker, b"");
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut objects: Vec<(u64, PathBuf, u64)> = Vec::new();
    let mut total = 0u64;
    for entry in read_dir.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        if name.starts_with("dt-") && name.contains(".tmp.") {
            if now.saturating_sub(modified) > STALE_TMP_SECS {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if name.starts_with("dt-") && name.ends_with(".o") {
            let size = meta.len();
            total = total.saturating_add(size);
            objects.push((modified, path, size));
        }
    }
    if total <= MAX_BYTES
        && objects
            .iter()
            .all(|(used, _, _)| now.saturating_sub(*used) <= MAX_AGE_SECS)
    {
        return;
    }
    objects.sort_by_key(|a| a.0);
    for (used, path, size) in objects {
        if total <= MAX_BYTES && now.saturating_sub(used) <= MAX_AGE_SECS {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// Distributed ThinLTO for the bundled toolchain (PB13 Phase 2): generates `.thinlto.bc` summaries
/// and `.imports` lists via the bundled multicall LLD (`wasm-ld -flavor gnu|darwin|link`), compiles
/// each bitcode unit to a native `.o` in parallel via bundled `clang -fthinlto-index=...` (caching
/// native `.o` artifacts in `<cache>/thinlto/`), and rewrites `arguments` so `zig cc` only links
/// native `.o` files.
pub fn lower_distributed_thinlto(
    arguments: &mut Vec<OsString>,
    llvm_target: &str,
    clang: &std::path::Path,
    lld: &std::path::Path,
) -> Result<Option<PathBuf>, ExitCode> {
    let mut jobs = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(16);
    let mut cache_dir: Option<PathBuf> = None;
    let mut expanded: Vec<OsString> = Vec::with_capacity(arguments.len());
    for arg in arguments.drain(..) {
        if let Some(s) = arg.to_str() {
            if s == "-flto=thin" || s.starts_with("-Wl,--thinlto-cache-policy=") {
                continue;
            }
            if let Some(rest) = s.strip_prefix("-Wl,--thinlto-jobs=") {
                if let Ok(parsed) = rest.parse::<usize>()
                    && parsed >= 1
                {
                    jobs = parsed;
                }
                continue;
            }
            if let Some(rest) = s.strip_prefix("-Wl,--thinlto-cache-dir=") {
                if !rest.is_empty() {
                    cache_dir = Some(PathBuf::from(rest));
                }
                continue;
            }
            if let Some(rsp) = s.strip_prefix('@')
                && let Ok(text) = fs::read_to_string(rsp)
            {
                expanded.extend(parse_rsp_tokens(&text));
                continue;
            }
        }
        expanded.push(arg);
    }

    let mut bc_indices: Vec<usize> = Vec::new();
    let mut native_objs: Vec<PathBuf> = Vec::new();
    let mut skip_next = false;
    for (idx, arg) in expanded.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-o" || arg == "-L" || arg == "-l" || arg == "-F" || arg == "-framework" {
            skip_next = true;
            continue;
        }
        if arg.to_string_lossy().starts_with('-') {
            continue;
        }
        let path = PathBuf::from(arg);
        if is_bitcode_file(&path) {
            bc_indices.push(idx);
        } else if path.is_file() {
            let abs = if path.is_absolute() {
                path
            } else {
                env::current_dir().map_or_else(|_| path.clone(), |cwd| cwd.join(&path))
            };
            native_objs.push(abs);
        }
    }
    if bc_indices.is_empty() {
        *arguments = expanded;
        return Ok(None);
    }

    let mut codegen_flags: Vec<OsString> = Vec::new();
    for arg in &expanded {
        let s = arg.to_string_lossy();
        if s.starts_with("-O")
            || s.starts_with("-m")
            || s == "-g"
            || s == "-fPIC"
            || s == "-ffunction-sections"
            || s == "-fdata-sections"
        {
            codegen_flags.push(arg.clone());
        }
    }

    let dist_dir = env::temp_dir().join(format!(
        "tsuzuri-dist-thinlto-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    if let Err(error) = fs::create_dir_all(&dist_dir) {
        eprintln!("cannot create ThinLTO staging directory: {error}");
        return Err(ExitCode::FAILURE);
    }

    let unit_count = bc_indices.len();
    let mut staged_names: Vec<String> = Vec::with_capacity(unit_count);
    let mut bc_digests: Vec<[u8; 32]> = Vec::with_capacity(unit_count);
    for (unit_idx, &arg_idx) in bc_indices.iter().enumerate() {
        let name = format!("b{unit_idx:05}.bc");
        let dst = dist_dir.join(&name);
        let bytes = match fs::read(&expanded[arg_idx]) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = fs::remove_dir_all(&dist_dir);
                eprintln!("cannot read ThinLTO unit: {error}");
                return Err(ExitCode::FAILURE);
            }
        };
        bc_digests.push(sha256_bytes(&[&bytes]));
        if let Err(error) = fs::write(&dst, &bytes) {
            let _ = fs::remove_dir_all(&dist_dir);
            eprintln!("cannot stage ThinLTO unit: {error}");
            return Err(ExitCode::FAILURE);
        }
        staged_names.push(name);
    }

    let mut index_cmd = Command::new(lld);
    index_cmd.current_dir(&dist_dir);
    if llvm_target.contains("apple-macosx") {
        let ver = llvm_target
            .split("macosx")
            .nth(1)
            .unwrap_or("12.0.0")
            .split('.')
            .take(2)
            .collect::<Vec<_>>()
            .join(".");
        index_cmd.args([
            "-flavor",
            "darwin",
            "-arch",
            "arm64",
            "-platform_version",
            "macos",
            &ver,
            &ver,
            "--thinlto-index-only",
            "--thinlto-emit-imports-files",
            "-undefined",
            "dynamic_lookup",
            "-e",
            "_main",
        ]);
    } else if llvm_target.contains("windows") {
        let machine = if llvm_target.starts_with("aarch64") {
            "/machine:arm64"
        } else {
            "/machine:x64"
        };
        index_cmd.args([
            "-flavor",
            "link",
            machine,
            "/lldmingw",
            "/force:unresolved",
            "/entry:main",
            "/thinlto-index-only",
            "/thinlto-emit-imports-files",
        ]);
    } else {
        index_cmd.args([
            "-flavor",
            "gnu",
            "--thinlto-index-only",
            "--thinlto-emit-imports-files",
            "--unresolved-symbols=ignore-all",
            "-e",
            "main",
        ]);
    }
    for name in &staged_names {
        index_cmd.arg(name);
    }
    for obj in &native_objs {
        index_cmd.arg(obj);
    }
    let idx_code = execute(&mut index_cmd);
    if idx_code != ExitCode::SUCCESS {
        let _ = fs::remove_dir_all(&dist_dir);
        return Err(idx_code);
    }

    let clang_sig = fs::metadata(clang)
        .ok()
        .and_then(|m| {
            let mtime = m
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some(format!("{}:{mtime}", m.len()))
        })
        .unwrap_or_default();
    if let Some(dir) = &cache_dir {
        let _ = fs::create_dir_all(dir);
    }

    let workers = jobs.min(unit_count).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let next = &next;
            let failed = &failed;
            let staged_names = &staged_names;
            let bc_digests = &bc_digests;
            let codegen_flags = &codegen_flags;
            let dist_dir = &dist_dir;
            let cache_dir = cache_dir.as_deref();
            let clang_sig = clang_sig.as_bytes();
            scope.spawn(move || {
                loop {
                    if failed.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= unit_count {
                        break;
                    }
                    let bc_name = &staged_names[i];
                    let idx_name = format!("{bc_name}.thinlto.bc");
                    let imp_name = format!("{bc_name}.imports");
                    let obj_path = dist_dir.join(format!("b{i:05}.o"));

                    let mut cache_file: Option<PathBuf> = None;
                    if let Some(cdir) = cache_dir
                        && let Ok(idx_bytes) = fs::read(dist_dir.join(&idx_name))
                    {
                        let mut parts: Vec<Vec<u8>> = vec![
                            b"dist-thinlto-v1".to_vec(),
                            llvm_target.as_bytes().to_vec(),
                            clang_sig.to_vec(),
                            bc_digests[i].to_vec(),
                            idx_bytes,
                        ];
                        for f in codegen_flags {
                            parts.push(f.as_encoded_bytes().to_vec());
                        }
                        if let Ok(imp_text) = fs::read_to_string(dist_dir.join(&imp_name)) {
                            for line in imp_text.lines() {
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let fname = std::path::Path::new(trimmed)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(trimmed);
                                if let Some(pos) = staged_names.iter().position(|n| n == fname) {
                                    parts.push(bc_digests[pos].to_vec());
                                } else if let Ok(imp_bytes) = fs::read(dist_dir.join(trimmed)) {
                                    parts.push(sha256_bytes(&[&imp_bytes]).to_vec());
                                }
                            }
                        }
                        let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
                        let digest = sha256_bytes(&refs);
                        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                        let entry = cdir.join(format!("dt-{hex}.o"));
                        if entry.is_file() && fs::copy(&entry, &obj_path).is_ok() {
                            if let Ok(file) = fs::OpenOptions::new().write(true).open(&entry) {
                                let _ = file.set_modified(SystemTime::now());
                            }
                            continue;
                        }
                        cache_file = Some(entry);
                    }

                    let mut cc = Command::new(clang);
                    cc.current_dir(dist_dir)
                        .args(["-target", llvm_target])
                        .args(codegen_flags)
                        .args([
                            "-x",
                            "ir",
                            bc_name,
                            &format!("-fthinlto-index={idx_name}"),
                            "-Wno-unused-command-line-argument",
                            "-Wno-override-module",
                            "-c",
                            "-o",
                        ])
                        .arg(&obj_path);
                    if execute(&mut cc) != ExitCode::SUCCESS
                        || !obj_path.metadata().is_ok_and(|m| m.len() > 0)
                    {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    if let Some(entry) = cache_file {
                        let tmp = entry.with_extension(format!("tmp.{}.{i}", std::process::id()));
                        if fs::copy(&obj_path, &tmp).is_ok() {
                            let _ = fs::rename(&tmp, &entry);
                            let _ = fs::remove_file(&tmp);
                        }
                    }
                }
            });
        }
    });
    if failed.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = fs::remove_dir_all(&dist_dir);
        return Err(ExitCode::FAILURE);
    }
    if let Some(cdir) = &cache_dir {
        prune_distributed_thinlto_if_due(cdir);
    }

    if unit_count > 64 {
        let rsp_path = dist_dir.join("native-units.rsp");
        let mut rsp_text = String::new();
        for i in 0..unit_count {
            let p = dist_dir.join(format!("b{i:05}.o"));
            rsp_text.push('"');
            for ch in p.to_string_lossy().chars() {
                if cfg!(windows) && ch == '\\' {
                    rsp_text.push('/');
                } else {
                    if matches!(ch, '\\' | '"') {
                        rsp_text.push('\\');
                    }
                    rsp_text.push(ch);
                }
            }
            rsp_text.push_str("\"\n");
        }
        if let Err(error) = fs::write(&rsp_path, rsp_text) {
            let _ = fs::remove_dir_all(&dist_dir);
            eprintln!("cannot write native response file: {error}");
            return Err(ExitCode::FAILURE);
        }
        let first_bc = bc_indices[0];
        let bc_set: std::collections::HashSet<usize> = bc_indices.into_iter().collect();
        let mut rebuilt = Vec::with_capacity(expanded.len());
        for (idx, arg) in expanded.into_iter().enumerate() {
            if idx == first_bc {
                let mut at = OsString::from("@");
                at.push(&rsp_path);
                rebuilt.push(at);
            } else if !bc_set.contains(&idx) {
                rebuilt.push(arg);
            }
        }
        *arguments = rebuilt;
    } else {
        for (unit_idx, &arg_idx) in bc_indices.iter().enumerate() {
            expanded[arg_idx] = dist_dir.join(format!("b{unit_idx:05}.o")).into_os_string();
        }
        *arguments = expanded;
    }
    Ok(Some(dist_dir))
}

fn execute(command: &mut Command) -> ExitCode {
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!(
                "'{}' failed ({status})",
                command.get_program().to_string_lossy()
            );
            // Truncating a Windows NTSTATUS such as 0xC0000005 could report success.
            match status.code() {
                Some(code @ 1..=255) => ExitCode::from(code as u8),
                _ => ExitCode::FAILURE,
            }
        }
        Err(error) => {
            eprintln!("cannot start the bundled toolchain: {error}");
            ExitCode::FAILURE
        }
    }
}
