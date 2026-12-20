//! The native targets that `--target` can name, and what a build needs to know about them.
//!
//! A [`Triple`] names Windows x64/Arm64, Linux x64/Arm64, or macOS Arm64, spelled as Rust spells
//! them, with the supported C runtime variants. A [`Platform`] answers the questions the driver asks where it used to ask `cfg!(windows)`
//! and friends: without a triple it describes the machine the compiler runs on and answers with
//! the same `cfg!` as before, with a triple it answers from the table below. 32-bit targets are not
//! in the list: native code generation assumes 64-bit pointers.

use std::cell::Cell;
use std::env;
use std::ffi::{OsStr, OsString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Native,
    Wasm32,
    Wasm64,
}

impl Target {
    pub fn is_wasm(self) -> bool {
        matches!(self, Self::Wasm32 | Self::Wasm64)
    }
}

/// A macOS deployment target version (`12.0` or later, M17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MacosVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl MacosVersion {
    pub const DEFAULT: Self = Self {
        major: 12,
        minor: 0,
        patch: 0,
    };

    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let mut parts = text.split('.');
        let parse_part = |part: &str| -> Option<u16> {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())?
        };
        let major = parse_part(parts.next()?)?;
        let minor = match parts.next() {
            Some(part) => parse_part(part)?,
            None => 0,
        };
        let patch = match parts.next() {
            Some(part) => parse_part(part)?,
            None => 0,
        };
        if parts.next().is_some() || major < 12 {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    pub fn clang_triple(self) -> String {
        format!(
            "arm64-apple-macosx{}.{}.{}",
            self.major, self.minor, self.patch
        )
    }
}

impl std::fmt::Display for MacosVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.patch == 0 {
            write!(f, "{}.{}", self.major, self.minor)
        } else {
            write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

/// The operating system of a native target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
    Windows,
}

/// The instruction set of a native target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    Aarch64,
    X86_64,
}

/// A target that `--target` names for native output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Triple {
    Aarch64AppleDarwin,
    Aarch64LinuxGnu,
    X86_64LinuxGnu,
    Aarch64WindowsMsvc,
    X86_64WindowsMsvc,
    Aarch64LinuxMusl,
    X86_64LinuxMusl,
    Aarch64WindowsGnu,
    X86_64WindowsGnu,
}

/// One row of the target table.
#[derive(Clone, Copy)]
struct Spec {
    /// The `--target` spelling.
    name: &'static str,
    /// The Clang `--target` value. The Apple triple carries the oldest OS version the
    /// runtime is built for, so that the result does not depend on the SDK that happens to be found.
    clang: &'static str,
    /// Further Clang arguments the target needs for code generation.
    arguments: &'static [&'static str],
    os: Os,
    arch: Arch,
    /// A Windows target that links against the MSVC runtime (the others use MinGW).
    msvc: bool,
}

const fn spec(
    name: &'static str,
    clang: &'static str,
    os: Os,
    arch: Arch,
    arguments: &'static [&'static str],
) -> Spec {
    Spec {
        name,
        clang,
        arguments,
        os,
        arch,
        msvc: false,
    }
}

const fn msvc(name: &'static str, clang: &'static str, arch: Arch) -> Spec {
    Spec {
        name,
        clang,
        // Clang stamps a COFF object with the time it was made unless it is told not to.
        arguments: &["-mno-incremental-linker-compatible"],
        os: Os::Windows,
        arch,
        msvc: true,
    }
}

impl Triple {
    /// Every target, in the order of the diagnostics.
    pub const ALL: [Triple; 9] = [
        Self::Aarch64AppleDarwin,
        Self::Aarch64LinuxGnu,
        Self::X86_64LinuxGnu,
        Self::Aarch64WindowsMsvc,
        Self::X86_64WindowsMsvc,
        Self::Aarch64LinuxMusl,
        Self::X86_64LinuxMusl,
        Self::Aarch64WindowsGnu,
        Self::X86_64WindowsGnu,
    ];

    const fn spec(self) -> Spec {
        use Arch::{Aarch64, X86_64};
        match self {
            Self::Aarch64AppleDarwin => spec(
                "aarch64-apple-darwin",
                "arm64-apple-macosx12.0.0",
                Os::MacOs,
                Aarch64,
                &[],
            ),
            Self::Aarch64LinuxGnu => spec(
                "aarch64-unknown-linux-gnu",
                "aarch64-unknown-linux-gnu",
                Os::Linux,
                Aarch64,
                &[],
            ),
            Self::X86_64LinuxGnu => spec(
                "x86_64-unknown-linux-gnu",
                "x86_64-unknown-linux-gnu",
                Os::Linux,
                X86_64,
                &[],
            ),
            Self::Aarch64WindowsMsvc => msvc(
                "aarch64-pc-windows-msvc",
                "aarch64-pc-windows-msvc",
                Aarch64,
            ),
            Self::X86_64WindowsMsvc => {
                msvc("x86_64-pc-windows-msvc", "x86_64-pc-windows-msvc", X86_64)
            }
            Self::Aarch64LinuxMusl => spec(
                "aarch64-unknown-linux-musl",
                "aarch64-unknown-linux-musl",
                Os::Linux,
                Aarch64,
                &[],
            ),
            Self::X86_64LinuxMusl => spec(
                "x86_64-unknown-linux-musl",
                "x86_64-unknown-linux-musl",
                Os::Linux,
                X86_64,
                &[],
            ),
            Self::Aarch64WindowsGnu => spec(
                "aarch64-pc-windows-gnu",
                "aarch64-w64-windows-gnu",
                Os::Windows,
                Aarch64,
                &[],
            ),
            Self::X86_64WindowsGnu => spec(
                "x86_64-pc-windows-gnu",
                "x86_64-w64-windows-gnu",
                Os::Windows,
                X86_64,
                &[],
            ),
        }
    }

    /// The `--target` spelling. It is Rust's name for the target; Clang's differs for some.
    pub const fn name(self) -> &'static str {
        self.spec().name
    }

    /// The target by its `--target` spelling. There are no aliases and the case matters.
    pub fn parse(text: &str) -> Option<Triple> {
        Self::ALL.into_iter().find(|triple| triple.name() == text)
    }

    /// Every spelling of `--target`, separated by commas, for diagnostics.
    pub fn names() -> String {
        Self::ALL
            .iter()
            .map(|triple| triple.name())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The Clang `--target` value.
    pub const fn clang_target(self) -> &'static str {
        self.spec().clang
    }

    /// The Clang arguments that go with [`Triple::clang_target`] in every Clang run.
    pub const fn clang_arguments(self) -> &'static [&'static str] {
        self.spec().arguments
    }

    pub const fn os(self) -> Os {
        self.spec().os
    }

    pub const fn arch(self) -> Arch {
        self.spec().arch
    }

    /// The architecture as `std::env::consts::ARCH` spells it.
    pub const fn arch_name(self) -> &'static str {
        match self.spec().arch {
            Arch::Aarch64 => "aarch64",
            Arch::X86_64 => "x86_64",
        }
    }

    /// A Windows target that uses the MSVC runtime. The other Windows targets use MinGW.
    pub const fn is_msvc(self) -> bool {
        self.spec().msvc
    }

    /// The target of the machine the compiler runs on, if it is one of these.
    pub fn host() -> Option<Triple> {
        let arm = cfg!(target_arch = "aarch64");
        let x64 = cfg!(target_arch = "x86_64");
        let pick = |on_arm: Triple, on_x64: Triple| arm.then_some(on_arm).or(x64.then_some(on_x64));
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Self::Aarch64AppleDarwin)
        } else if cfg!(all(target_os = "linux", target_env = "gnu")) {
            pick(Self::Aarch64LinuxGnu, Self::X86_64LinuxGnu)
        } else if cfg!(all(target_os = "linux", target_env = "musl")) {
            pick(Self::Aarch64LinuxMusl, Self::X86_64LinuxMusl)
        } else if cfg!(all(windows, target_env = "msvc")) {
            pick(Self::Aarch64WindowsMsvc, Self::X86_64WindowsMsvc)
        } else if cfg!(all(windows, target_env = "gnu")) {
            pick(Self::Aarch64WindowsGnu, Self::X86_64WindowsGnu)
        } else {
            None
        }
    }
}

/// The message for a `--target` value that names no target.
pub fn unknown_target_message(value: &str) -> String {
    let arch = value.split('-').next().unwrap_or_default();
    let narrow = matches!(
        arch,
        "arm" | "i386" | "i486" | "i586" | "i686" | "mips" | "mipsel" | "powerpc" | "sparc"
    ) || arch.starts_with("armv")
        || arch.starts_with("thumb")
        || arch.starts_with("riscv32");
    format!(
        "unknown target '{value}'; {}use native, wasm32, wasm64, or one of {}",
        if narrow {
            "32-bit native targets are not supported because native code generation assumes 64-bit pointers; "
        } else {
            ""
        },
        Triple::names()
    )
}

/// What `--target` selected: the code generator, and for native output the named target.
pub fn parse_target(value: &str) -> Result<(Target, Option<Triple>), String> {
    match value {
        "native" => Ok((Target::Native, None)),
        "wasm32" | "wasm32-unknown-unknown" => Ok((Target::Wasm32, None)),
        "wasm64" | "wasm64-unknown-unknown" => Ok((Target::Wasm64, None)),
        _ => Triple::parse(value)
            .map(|triple| (Target::Native, Some(triple)))
            .ok_or_else(|| unknown_target_message(value)),
    }
}

/// How `@last_error` clears and reads the thread-local OS error on a native target (W16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastErrorAccess {
    /// Win32 `SetLastError(0)` and `GetLastError()`.
    Win32,
    /// POSIX `int *sym(void)` (`__errno_location` on Linux, `__error` on macOS).
    Errno(&'static str),
}

/// The questions a native build asks about where its output runs.
///
/// Without a triple the answers describe the machine the compiler runs on, exactly as the
/// `cfg!` checks they replace; with a triple they come from the target table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform(Option<Triple>);

impl Platform {
    /// The machine the compiler runs on: `--target native`.
    pub const HOST: Platform = Platform(None);

    pub const fn new(triple: Option<Triple>) -> Self {
        Self(triple)
    }

    pub const fn triple(self) -> Option<Triple> {
        self.0
    }

    /// Whether this is a named target other than the one of the machine the compiler runs on.
    pub fn cross(self) -> bool {
        self.0.is_some_and(|triple| Some(triple) != Triple::host())
    }

    /// COFF output: `.exe`, `.obj` and `.dll`, no C math library, the Win32 adapter of the tzroutine runtime.
    pub const fn windows(self) -> bool {
        match self.0 {
            Some(triple) => matches!(triple.os(), Os::Windows),
            None => cfg!(windows),
        }
    }

    /// Windows output that uses the MSVC runtime.
    pub const fn msvc(self) -> bool {
        match self.0 {
            Some(triple) => triple.is_msvc(),
            None => cfg!(windows),
        }
    }

    /// Mach-O output, whose debug information a dSYM file carries.
    pub const fn mach_o(self) -> bool {
        match self.0 {
            Some(triple) => matches!(triple.os(), Os::MacOs),
            None => cfg!(target_os = "macos"),
        }
    }

    /// Linux with glibc or musl: the C library whose `dlopen` older glibc keeps in `libdl`.
    pub const fn linux(self) -> bool {
        match self.0 {
            Some(triple) => matches!(triple.os(), Os::Linux),
            None => cfg!(target_os = "linux"),
        }
    }

    /// How `@last_error` clears and reads the thread-local OS error (W16).
    pub const fn last_error_access(self) -> LastErrorAccess {
        if self.windows() {
            LastErrorAccess::Win32
        } else if self.mach_o() {
            LastErrorAccess::Errno("__error")
        } else {
            LastErrorAccess::Errno("__errno_location")
        }
    }

    /// A Linux kernel, with or without its usual C library.
    pub const fn linux_kernel(self) -> bool {
        self.linux()
    }

    /// POSIX: the signal handlers and threads of the runtime.
    pub const fn unix(self) -> bool {
        match self.0 {
            Some(triple) => !matches!(triple.os(), Os::Windows),
            None => cfg!(unix),
        }
    }

    /// The architecture as `std::env::consts::ARCH` spells it.
    pub const fn arch_name(self) -> &'static str {
        match self.0 {
            Some(triple) => triple.arch_name(),
            None => env::consts::ARCH,
        }
    }

    /// The operating system as `std::env::consts::OS` spells it.
    pub const fn os_name(self) -> &'static str {
        match self.0 {
            Some(triple) => match triple.os() {
                Os::MacOs => "macos",
                Os::Linux => "linux",
                Os::Windows => "windows",
            },
            None => env::consts::OS,
        }
    }

    pub const fn aarch64(self) -> bool {
        match self.0 {
            Some(triple) => matches!(triple.arch(), Arch::Aarch64),
            None => cfg!(target_arch = "aarch64"),
        }
    }

    /// The CPU levels of `syntax::CPU_TARGETS` (bit `L` for level `L`) that `src/runtime/cpu.c`
    /// detects: x86-64 (Linux and Windows), and AArch64 on a Linux kernel. Elsewhere a `@cpu`
    /// function keeps only its portable version.
    pub const fn cpu_levels(self) -> u8 {
        match self.0 {
            Some(triple) => match (triple.arch(), triple.os()) {
                (Arch::X86_64, _) => 0b1110,
                (Arch::Aarch64, Os::Linux) => 0b11_0000,
                _ => 0,
            },
            None => {
                if cfg!(target_arch = "x86_64") {
                    0b1110
                } else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
                    0b11_0000
                } else {
                    0
                }
            }
        }
    }

    /// `Math.fma` is the fused instruction, which every AArch64 CPU has. Everywhere else it is the
    /// exactly rounded software routine, because `llvm.fma` may become a call to a C library
    /// function of unknown accuracy.
    pub const fn hardware_fma(self) -> bool {
        self.aarch64()
    }

    /// Whether `src/runtime/os.c` has an implementation for the target: POSIX on macOS/Linux and
    /// Win32 (`src/runtime/os-windows.h`, W11) on Windows.
    pub const fn os_apis(self) -> bool {
        match self.0 {
            Some(_) => true,
            None => cfg!(any(target_os = "macos", target_os = "linux", windows)),
        }
    }

    /// Whether `src/runtime/net.c` has an implementation for the target.
    pub const fn net(self) -> bool {
        match self.0 {
            Some(_) => true,
            None => cfg!(any(target_os = "macos", target_os = "linux", windows)),
        }
    }

    /// Whether the target has threads for the tzroutine scheduler.
    pub const fn threads(self) -> bool {
        match self.0 {
            Some(_) => true,
            None => cfg!(any(unix, windows)),
        }
    }

    /// The extension of an executable, which is empty off Windows.
    pub const fn executable_extension(self) -> &'static str {
        if self.windows() { "exe" } else { "" }
    }

    pub const fn object_extension(self) -> &'static str {
        if self.windows() { "obj" } else { "o" }
    }

    pub const fn shared_extension(self) -> &'static str {
        if self.windows() {
            "dll"
        } else if self.mach_o() {
            "dylib"
        } else {
            "so"
        }
    }
}

/// What a target is to the sources of a program (E31): the operating system, the architecture
/// and the family that the `[sources]` keys of `Tsuzuri.toml` name. A build, a test and a check
/// select the sources of one profile; the native target without a triple is the machine the
/// compiler runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetProfile {
    os: Option<&'static str>,
    arch: &'static str,
    family: &'static str,
}

impl TargetProfile {
    /// Every distinct target profile, in canonical order.
    pub const ALL: [TargetProfile; 7] = [
        Self::from_target(Target::Native, Some(Triple::Aarch64AppleDarwin)),
        Self::from_target(Target::Native, Some(Triple::Aarch64LinuxGnu)),
        Self::from_target(Target::Native, Some(Triple::X86_64LinuxGnu)),
        Self::from_target(Target::Native, Some(Triple::Aarch64WindowsMsvc)),
        Self::from_target(Target::Native, Some(Triple::X86_64WindowsMsvc)),
        Self::from_target(Target::Wasm32, None),
        Self::from_target(Target::Wasm64, None),
    ];

    /// Looks up a target profile by its `cache_key` string.
    pub fn from_cache_key(key: &str) -> Option<TargetProfile> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.cache_key() == key)
    }

    /// The profile of what `--target` selected ([`parse_target`]).
    pub const fn from_target(target: Target, triple: Option<Triple>) -> Self {
        let (os, arch, family) = match target {
            Target::Wasm32 => (None, "wasm32", "wasm"),
            Target::Wasm64 => (None, "wasm64", "wasm"),
            Target::Native => {
                let platform = Platform::new(triple);
                let (os, family) = if platform.windows() {
                    (Some("windows"), "windows")
                } else if platform.mach_o() {
                    (Some("macos"), "unix")
                } else if platform.linux() {
                    (Some("linux"), "unix")
                } else {
                    // Another POSIX machine that the compiler was built for.
                    (None, "unix")
                };
                (os, platform.arch_name(), family)
            }
        };
        Self { os, arch, family }
    }

    /// The machine the compiler runs on: `--target native`, and a command without `--target`.
    pub fn host() -> Self {
        Self::from_target(Target::Native, None)
    }

    /// `macos`, `linux` or `windows`; `None` for WebAssembly.
    pub const fn os(self) -> Option<&'static str> {
        self.os
    }

    /// `aarch64`, `x86_64`, `wasm32` or `wasm64`.
    pub const fn arch(self) -> &'static str {
        self.arch
    }

    /// `unix` (macOS and Linux), `windows` or `wasm`.
    pub const fn family(self) -> &'static str {
        self.family
    }

    /// Whether the `[sources]` key `key` names this target: `macos`, `windows` and `linux` name
    /// an operating system, `unix` and `wasm` a family.
    pub fn matches_source_key(self, key: &str) -> bool {
        match key {
            "macos" | "windows" | "linux" => self.os == Some(key),
            "unix" | "wasm" => self.family == key,
            _ => false,
        }
    }

    /// The name of the profile in the key of a cache whose content depends on the target:
    /// `macos-aarch64`, `linux-x86_64`, `windows-aarch64`, `wasm32`, and so on.
    pub fn cache_key(self) -> &'static str {
        match (self.os, self.arch) {
            (Some("macos"), "aarch64") => "macos-aarch64",
            (Some("macos"), "x86_64") => "macos-x86_64",
            (Some("linux"), "aarch64") => "linux-aarch64",
            (Some("linux"), "x86_64") => "linux-x86_64",
            (Some("windows"), "aarch64") => "windows-aarch64",
            (Some("windows"), "x86_64") => "windows-x86_64",
            // WebAssembly, and a machine that is none of the above, which has one native profile.
            (_, arch) => arch,
        }
    }
}

thread_local! {
    static CURRENT: Cell<Platform> = const { Cell::new(Platform::HOST) };
    static NATIVE_FMA: Cell<bool> = const { Cell::new(false) };
    static NATIVE_X86_SIMD: Cell<u8> = const { Cell::new(0) };
}

/// The platform whose native IR the current thread is emitting: [`Platform::HOST`] unless a
/// [`PlatformScope`] is alive.
pub fn current_platform() -> Platform {
    CURRENT.with(Cell::get)
}

/// Whether `Math.fma` on `f32`/`f64` lowers to `@llvm.fma` on the current thread: always on
/// AArch64, and on x86-64 `--cpu native` when [`NativeFmaScope`] enables host FMA3 (NC13 Phase 1).
pub fn hardware_fma_enabled() -> bool {
    current_platform().hardware_fma() || NATIVE_FMA.with(Cell::get)
}

/// Host x86-64 SIMD shuffle level enabled by `--cpu native` on the current thread (`0` = baseline
/// SSE2, `1` = SSSE3 `pshufb`, `2` = AVX2 `vpshufb`). Always `0` on non-x86-64 targets.
pub fn native_x86_simd() -> u8 {
    if current_platform().aarch64() {
        0
    } else {
        NATIVE_X86_SIMD.with(Cell::get)
    }
}

/// Enables or disables host FMA3 lowering for `--cpu native` builds on this thread until dropped.
#[must_use = "the FMA setting applies only while the scope is alive"]
pub struct NativeFmaScope {
    previous: bool,
}

impl NativeFmaScope {
    pub fn enter(enabled: bool) -> Self {
        Self {
            previous: NATIVE_FMA.with(|flag| flag.replace(enabled)),
        }
    }
}

impl Drop for NativeFmaScope {
    fn drop(&mut self) {
        NATIVE_FMA.with(|flag| flag.set(self.previous));
    }
}

/// Sets the host x86-64 SIMD shuffle level (`0` = SSE2, `1` = SSSE3, `2` = AVX2) for `--cpu native`
/// builds on this thread until dropped.
#[must_use = "the x86 SIMD setting applies only while the scope is alive"]
pub struct NativeX86SimdScope {
    previous: u8,
}

impl NativeX86SimdScope {
    pub fn enter(level: u8) -> Self {
        Self {
            previous: NATIVE_X86_SIMD.with(|current| current.replace(level)),
        }
    }
}

impl Drop for NativeX86SimdScope {
    fn drop(&mut self) {
        NATIVE_X86_SIMD.with(|current| current.set(self.previous));
    }
}

/// Makes native IR emission on this thread follow `platform` until it is dropped, for the parts
/// of the IR that depend on the target: the allocator of COFF targets, the CPU levels of `@cpu`
/// functions, and the fused multiply-add of `Math.fma`.
#[must_use = "the platform applies only while the scope is alive"]
pub struct PlatformScope {
    previous: Platform,
}

impl PlatformScope {
    pub fn enter(platform: Platform) -> Self {
        Self {
            previous: CURRENT.with(|current| current.replace(platform)),
        }
    }
}

impl Drop for PlatformScope {
    fn drop(&mut self) {
        CURRENT.with(|current| current.set(self.previous));
    }
}

/// The command that runs the executables of a target this machine cannot run: `qemu-user`,
/// Wine, or a wrapper that starts an emulator or a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignRunner {
    pub program: OsString,
    /// The arguments before the executable's path.
    pub arguments: Vec<OsString>,
}

/// The variable that names the [`ForeignRunner`].
pub const RUNNER_VARIABLE: &str = "TSUZURI_RUNNER";

impl ForeignRunner {
    /// Splits `text` at white space into the program and its leading arguments, without quoting or
    /// expansion. A blank text is no runner. A value that is not UTF-8 is the program alone.
    pub fn parse(text: &OsStr) -> Option<ForeignRunner> {
        let Some(words) = text.to_str() else {
            return Some(ForeignRunner {
                program: text.to_owned(),
                arguments: Vec::new(),
            });
        };
        let mut words = words.split_whitespace();
        let program = words.next()?;
        Some(ForeignRunner {
            program: program.into(),
            arguments: words.map(OsString::from).collect(),
        })
    }

    /// The runner that `TSUZURI_RUNNER` names, if it is set to something.
    pub fn from_environment() -> Option<ForeignRunner> {
        Self::parse(&env::var_os(RUNNER_VARIABLE)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_are_unique() {
        assert_eq!(
            Triple::ALL.map(Triple::name),
            [
                "aarch64-apple-darwin",
                "aarch64-unknown-linux-gnu",
                "x86_64-unknown-linux-gnu",
                "aarch64-pc-windows-msvc",
                "x86_64-pc-windows-msvc",
                "aarch64-unknown-linux-musl",
                "x86_64-unknown-linux-musl",
                "aarch64-pc-windows-gnu",
                "x86_64-pc-windows-gnu",
            ]
        );
        let mut seen = std::collections::BTreeSet::new();
        for triple in Triple::ALL {
            assert_eq!(Triple::parse(triple.name()), Some(triple));
            assert!(seen.insert(triple.name()), "{}", triple.name());
        }
        assert_eq!(seen.len(), Triple::ALL.len());
        for alias in [
            "",
            "native",
            "wasm32",
            "arm64-apple-darwin",
            "x86_64-linux-gnu",
            "AARCH64-apple-darwin",
            "x86_64-unknown-linux-gnu ",
            "i686-pc-windows-msvc",
        ] {
            assert_eq!(Triple::parse(alias), None, "{alias:?}");
        }
    }

    #[test]
    fn every_target_has_64_bit_clang_arguments() {
        for triple in Triple::ALL {
            let clang = triple.clang_target();
            let spellings: &[&str] = match triple.arch() {
                Arch::Aarch64 => &["aarch64-", "arm64-"],
                Arch::X86_64 => &["x86_64-"],
            };
            assert!(
                spellings.iter().any(|prefix| clang.starts_with(prefix)),
                "{clang}"
            );
            assert_eq!(triple.is_msvc(), clang.ends_with("-windows-msvc"));
            for argument in triple.clang_arguments() {
                assert!(argument.starts_with("-m"), "{argument}");
            }
        }
        // A COFF object made for MSVC would otherwise differ by its time stamp from run to run.
        for triple in [Triple::Aarch64WindowsMsvc, Triple::X86_64WindowsMsvc] {
            assert_eq!(
                triple.clang_arguments(),
                ["-mno-incremental-linker-compatible"]
            );
        }
    }

    #[test]
    fn parses_native_wasm_and_unknown_targets() {
        assert_eq!(parse_target("native"), Ok((Target::Native, None)));
        for (text, target) in [
            ("wasm32", Target::Wasm32),
            ("wasm32-unknown-unknown", Target::Wasm32),
            ("wasm64", Target::Wasm64),
            ("wasm64-unknown-unknown", Target::Wasm64),
        ] {
            assert_eq!(parse_target(text), Ok((target, None)));
        }
        assert_eq!(
            parse_target("x86_64-unknown-linux-gnu"),
            Ok((Target::Native, Some(Triple::X86_64LinuxGnu)))
        );
        let list = Triple::names();
        assert_eq!(
            parse_target("x86_64-unknown-haiku").unwrap_err(),
            format!(
                "unknown target 'x86_64-unknown-haiku'; use native, wasm32, wasm64, or one of {list}"
            )
        );
        for narrow in [
            "i686-pc-windows-msvc",
            "armv7-unknown-linux-gnueabihf",
            "arm",
            "riscv32imac-unknown-none-elf",
        ] {
            let message = parse_target(narrow).unwrap_err();
            assert!(message.contains("64-bit pointers"), "{message}");
            assert!(message.ends_with(&list));
        }
        for wide in [
            "arm64-apple-darwin",
            "aarch64-unknown-haiku",
            "x86_64-linux-gnu",
            "x86_64-apple-darwin",
            "riscv64gc-unknown-linux-gnu",
            "riscv64gc-unknown-linux-musl",
            "aarch64-unknown-freebsd",
            "x86_64-unknown-freebsd",
            "aarch64-linux-android",
            "x86_64-linux-android",
            "aarch64-apple-ios",
            "aarch64-apple-ios-sim",
            "x86_64-apple-ios",
            "aarch64-unknown-none",
            "x86_64-unknown-none",
            "riscv64gc-unknown-none-elf",
        ] {
            let message = parse_target(wide).unwrap_err();
            assert!(!message.contains("64-bit pointers"), "{message}");
        }
    }

    #[test]
    fn the_host_triple_agrees_with_the_host_checks() {
        let Some(host) = Triple::host() else {
            return;
        };
        let named = Platform::new(Some(host));
        assert!(!named.cross());
        assert_eq!(named.arch_name(), Platform::HOST.arch_name());
        assert_eq!(named.windows(), Platform::HOST.windows());
        assert_eq!(named.mach_o(), Platform::HOST.mach_o());
        assert_eq!(named.linux(), Platform::HOST.linux());
        assert_eq!(named.linux_kernel(), Platform::HOST.linux_kernel());
        assert_eq!(named.unix(), Platform::HOST.unix());
        assert_eq!(named.aarch64(), Platform::HOST.aarch64());
        assert_eq!(named.cpu_levels(), Platform::HOST.cpu_levels());
        assert_eq!(named.net(), Platform::HOST.net());
        assert_eq!(named.os_apis(), Platform::HOST.os_apis());
        assert_eq!(named.threads(), Platform::HOST.threads());
        // A Windows host asks Clang for the MSVC runtime even when the compiler itself is built for MinGW.
        if host.os() != Os::Windows || host.is_msvc() {
            assert_eq!(named.msvc(), Platform::HOST.msvc());
        }
    }

    #[test]
    fn platform_properties_follow_the_target_table() {
        use Triple::*;
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            assert_eq!(platform.triple(), Some(triple));
            assert_eq!(platform.windows(), triple.os() == Os::Windows);
            assert_eq!(
                platform.executable_extension(),
                if platform.windows() { "exe" } else { "" }
            );
            assert_eq!(
                platform.object_extension(),
                if platform.windows() { "obj" } else { "o" }
            );
            assert_eq!(platform.unix(), triple.os() != Os::Windows);
            assert_eq!(platform.hardware_fma(), triple.arch() == Arch::Aarch64);
            assert!(platform.threads());
        }
        for (triple, extension) in [
            (Aarch64AppleDarwin, "dylib"),
            (X86_64LinuxMusl, "so"),
            (X86_64WindowsGnu, "dll"),
        ] {
            assert_eq!(Platform::new(Some(triple)).shared_extension(), extension);
        }
        // What `src/runtime/cpu.c` detects: CPUID on x86-64, hwcap on a Linux AArch64.
        for (triple, levels) in [
            (X86_64LinuxGnu, 0b1110),
            (X86_64WindowsMsvc, 0b1110),
            (X86_64WindowsGnu, 0b1110),
            (Aarch64LinuxGnu, 0b11_0000),
            (Aarch64LinuxMusl, 0b11_0000),
            (Aarch64AppleDarwin, 0),
            (Aarch64WindowsMsvc, 0),
        ] {
            assert_eq!(
                Platform::new(Some(triple)).cpu_levels(),
                levels,
                "{}",
                triple.name()
            );
        }
        // Both the socket runtime and the operating-system runtime are written for macOS, Linux,
        // and Windows (W11).
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            assert_eq!(
                platform.net(),
                matches!(triple.os(), Os::MacOs | Os::Linux | Os::Windows),
                "{}",
                triple.name()
            );
            assert_eq!(
                platform.os_apis(),
                matches!(triple.os(), Os::MacOs | Os::Linux | Os::Windows),
                "{}",
                triple.name()
            );
        }
    }

    /// E31: the profile of each target, spelled out here and not read from the target table.
    #[test]
    fn target_profiles_name_the_os_the_architecture_and_the_family() {
        use Triple::*;
        const KEYS: [&str; 5] = ["macos", "windows", "linux", "unix", "wasm"];
        let matched = |profile: TargetProfile| -> Vec<&str> {
            KEYS.into_iter()
                .filter(|key| profile.matches_source_key(key))
                .collect()
        };
        for (triple, os, arch, family, key) in [
            (
                Aarch64AppleDarwin,
                "macos",
                "aarch64",
                "unix",
                "macos-aarch64",
            ),
            (Aarch64LinuxGnu, "linux", "aarch64", "unix", "linux-aarch64"),
            (X86_64LinuxGnu, "linux", "x86_64", "unix", "linux-x86_64"),
            (
                Aarch64WindowsMsvc,
                "windows",
                "aarch64",
                "windows",
                "windows-aarch64",
            ),
            (
                X86_64WindowsMsvc,
                "windows",
                "x86_64",
                "windows",
                "windows-x86_64",
            ),
            (
                Aarch64LinuxMusl,
                "linux",
                "aarch64",
                "unix",
                "linux-aarch64",
            ),
            (X86_64LinuxMusl, "linux", "x86_64", "unix", "linux-x86_64"),
            (
                Aarch64WindowsGnu,
                "windows",
                "aarch64",
                "windows",
                "windows-aarch64",
            ),
            (
                X86_64WindowsGnu,
                "windows",
                "x86_64",
                "windows",
                "windows-x86_64",
            ),
        ] {
            let profile = TargetProfile::from_target(Target::Native, Some(triple));
            assert_eq!(
                (profile.os(), profile.arch(), profile.family()),
                (Some(os), arch, family),
                "{}",
                triple.name()
            );
            assert_eq!(profile.cache_key(), key, "{}", triple.name());
            // An operating system key, and `unix` for macOS and Linux.
            let keys = if family == "unix" {
                vec![os, "unix"]
            } else {
                vec![os]
            };
            assert_eq!(matched(profile), keys, "{}", triple.name());
        }
        for (target, arch) in [(Target::Wasm32, "wasm32"), (Target::Wasm64, "wasm64")] {
            let profile = TargetProfile::from_target(target, None);
            assert_eq!(
                (profile.os(), profile.arch(), profile.family()),
                (None, arch, "wasm")
            );
            assert_eq!(profile.cache_key(), arch);
            assert_eq!(matched(profile), ["wasm"]);
        }
        for other in ["", "common", "excludes", "MacOS", "wasm32", "aarch64"] {
            for triple in Triple::ALL {
                let profile = TargetProfile::from_target(Target::Native, Some(triple));
                assert!(!profile.matches_source_key(other), "{other}");
            }
        }
        // The native target without a triple is this machine, whose triple gives the same profile.
        let host = TargetProfile::host();
        assert_eq!(host, TargetProfile::from_target(Target::Native, None));
        if let Some(triple) = Triple::host() {
            assert_eq!(
                host,
                TargetProfile::from_target(Target::Native, Some(triple))
            );
        }
        assert_eq!(host.os() == Some("windows"), cfg!(windows));
        assert_eq!(host.os() == Some("macos"), cfg!(target_os = "macos"));
        assert_eq!(host.os() == Some("linux"), cfg!(target_os = "linux"));
    }

    #[test]
    fn a_platform_scope_nests_and_restores() {
        assert_eq!(current_platform(), Platform::HOST);
        let linux = Platform::new(Some(Triple::X86_64LinuxGnu));
        let windows = Platform::new(Some(Triple::X86_64WindowsGnu));
        {
            let _outer = PlatformScope::enter(linux);
            assert_eq!(current_platform(), linux);
            {
                let _inner = PlatformScope::enter(windows);
                assert_eq!(current_platform(), windows);
            }
            assert_eq!(current_platform(), linux);
        }
        assert_eq!(current_platform(), Platform::HOST);
        let panicked = std::panic::catch_unwind(|| {
            let _scope = PlatformScope::enter(linux);
            panic!("unwinds through the scope");
        });
        assert!(panicked.is_err());
        assert_eq!(current_platform(), Platform::HOST);

        {
            let _x86 = PlatformScope::enter(linux);
            assert!(!hardware_fma_enabled());
            {
                let _fma = NativeFmaScope::enter(true);
                assert!(hardware_fma_enabled());
            }
            assert!(!hardware_fma_enabled());
        }
    }

    #[test]
    fn a_runner_splits_at_white_space_only() {
        let runner =
            ForeignRunner::parse(OsStr::new("  qemu-aarch64   -L /usr/aarch64-linux-gnu "))
                .unwrap();
        assert_eq!(runner.program, OsString::from("qemu-aarch64"));
        assert_eq!(
            runner.arguments,
            ["-L", "/usr/aarch64-linux-gnu"].map(OsString::from)
        );
        let single = ForeignRunner::parse(OsStr::new("wine")).unwrap();
        assert_eq!(
            (single.program, single.arguments),
            ("wine".into(), Vec::new())
        );
        assert_eq!(ForeignRunner::parse(OsStr::new("")), None);
        assert_eq!(ForeignRunner::parse(OsStr::new(" \t\n")), None);
        // No quoting: a path with spaces needs a wrapper script.
        let quoted = ForeignRunner::parse(OsStr::new("'a b' c")).unwrap();
        assert_eq!(quoted.program, OsString::from("'a"));
    }
}
