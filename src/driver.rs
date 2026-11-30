use std::collections::BTreeSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::check::contracts::ContractMode;
use crate::check::{CheckedModule, ModuleOrigin};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::llvm::{self, Entry};
use crate::syntax::{Edition, MAX_SOURCE_BYTES, SourceKind};
use crate::target::{ForeignRunner, PlatformScope};
pub use crate::target::{Platform, Triple};

#[path = "test_runner.rs"]
mod test_runner;
pub use test_runner::{
    BENCH_SAMPLE_NS, BENCH_TIMEOUT, BenchOptions, BenchReport, BenchResult, CoverageRun,
    DEFAULT_BENCH_SAMPLES, DebugRunner, MAX_BENCH_ITERATIONS, OverflowTests, TestOptions,
    TestReport, TestResult, build_debug_runner, check_coverage_output, run_benches,
    run_benches_linked, run_tests, run_tests_linked, write_coverage,
};

#[path = "bindgen_driver.rs"]
mod bindgen_driver;
pub use bindgen_driver::bindgen;

#[path = "profile.rs"]
mod profile;
pub use profile::Profile;

/// The target attributes and the checks of `--emit bitcode` (PR08).
pub mod lto;

/// Native executables built from codegen units (PB07).
mod units;

/// The environment variable that chooses between one module and codegen units for a native `-O0` executable (PB07).
pub(crate) const CODEGEN_UNITS_VARIABLE: &str = "TSUZURI_CODEGEN_UNITS";

/// The most link inputs the command line and the manifest may give together.
pub const MAX_LINK_INPUTS: usize = 256;

/// Host objects, libraries, macOS frameworks, search directories and rpaths linked into a native executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkInputs {
    /// Object files and static libraries, linked in this order.
    pub paths: Vec<PathBuf>,
    /// System library names for `-l`, without the `lib` prefix or extension.
    pub libraries: Vec<String>,
    /// Directories the linker searches for `libraries`.
    pub search: Vec<PathBuf>,
    /// macOS framework names for `-framework`, without `.framework` or paths (M20).
    pub frameworks: Vec<String>,
    /// Directories the linker searches for `frameworks` (`-F`, M20).
    pub framework_search: Vec<PathBuf>,
    /// Runtime library search paths (`-Wl,-rpath,PATH`, M20).
    pub rpaths: Vec<String>,
}

/// Extra link inputs collected from `@link` attributes and bundled macOS SDK lookup (W17 / M20).
#[derive(Clone, Copy, Default)]
pub(crate) struct LinkExtras<'a> {
    pub system_libraries: &'a [String],
    pub system_frameworks: &'a [String],
    pub sdk: &'a [OsString],
}

/// Why `name` cannot follow `-l`, if it cannot.
pub fn library_name_error(name: &str) -> Option<String> {
    const EXTENSIONS: [&str; 8] = [".a", ".so", ".dylib", ".lib", ".dll", ".o", ".obj", ".tbd"];
    let valid = name
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'.' | b'-'))
        && !(name.starts_with("lib") && name.len() > 3)
        && !EXTENSIONS.iter().any(|extension| name.ends_with(extension));
    (!valid).then(|| {
        format!(
            "invalid library name '{name}'; pass the name without the 'lib' prefix or extension, for example -l sqlite3"
        )
    })
}

/// Why `name` cannot follow `--framework` (M20 Spec 3), if it cannot.
pub fn framework_name_error(name: &str) -> Option<String> {
    let valid = name
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'.' | b'-'))
        && !name.ends_with(".framework");
    (!valid).then(|| {
        format!(
            "invalid framework name '{name}'; pass the name without a path or the '.framework' suffix, for example --framework AppKit"
        )
    })
}

/// Why `value` cannot follow `--rpath` (M20 Spec 4), if it cannot.
pub fn rpath_error(value: &str) -> Option<String> {
    let anchored = value.starts_with('/')
        || value == "@executable_path"
        || value.starts_with("@executable_path/")
        || value == "@loader_path"
        || value.starts_with("@loader_path/");
    let valid = !value.is_empty()
        && !value.contains(',')
        && !value.bytes().any(|byte| byte.is_ascii_control())
        && anchored;
    (!valid).then(|| {
        format!(
            "invalid rpath '{value}'; write an absolute path or a path that starts with @executable_path/ or @loader_path/, without commas"
        )
    })
}

impl LinkInputs {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
            && self.libraries.is_empty()
            && self.search.is_empty()
            && self.frameworks.is_empty()
            && self.framework_search.is_empty()
            && self.rpaths.is_empty()
    }

    pub fn has_macos_inputs(&self) -> bool {
        !self.frameworks.is_empty() || !self.framework_search.is_empty() || !self.rpaths.is_empty()
    }

    pub fn without_macos_inputs(mut self) -> Self {
        self.frameworks.clear();
        self.framework_search.clear();
        self.rpaths.clear();
        self
    }

    pub fn requires_build_message(&self) -> &'static str {
        if self.has_macos_inputs() {
            "link inputs require a native executable; remove --link, -l, -L, --framework, -F and --rpath or build the native target with --emit exe"
        } else {
            "link inputs require a native executable; remove --link, -l and -L or build the native target with --emit exe"
        }
    }

    /// These inputs followed by `later` ones: the manifest's, then the command line's.
    pub fn followed_by(mut self, later: &LinkInputs) -> Self {
        self.paths.extend(later.paths.iter().cloned());
        self.libraries.extend(later.libraries.iter().cloned());
        self.search.extend(later.search.iter().cloned());
        self.frameworks.extend(later.frameworks.iter().cloned());
        self.framework_search
            .extend(later.framework_search.iter().cloned());
        self.rpaths.extend(later.rpaths.iter().cloned());
        self
    }

    /// The inputs as a whole: their number, repeats, library/framework names and rpaths. Does not touch the file system.
    pub fn check_shape(&self) -> Result<(), Diagnostic> {
        let total = self.paths.len()
            + self.libraries.len()
            + self.search.len()
            + self.frameworks.len()
            + self.framework_search.len()
            + self.rpaths.len();
        if total > MAX_LINK_INPUTS {
            return Err(driver_error_of(
                DiagnosticKind::LinkInputLimit,
                format!("too many link inputs; at most {MAX_LINK_INPUTS} are supported"),
            ));
        }
        for name in &self.libraries {
            if let Some(message) = library_name_error(name) {
                return Err(driver_error_of(DiagnosticKind::InvalidLibraryName, message));
            }
        }
        for name in &self.frameworks {
            if let Some(message) = framework_name_error(name) {
                return Err(driver_error_of(
                    DiagnosticKind::InvalidFrameworkName,
                    message,
                ));
            }
        }
        for value in &self.rpaths {
            if let Some(message) = rpath_error(value) {
                return Err(driver_error_of(DiagnosticKind::InvalidRpath, message));
            }
        }
        let repeated = |seen: &mut BTreeSet<String>, input: String| {
            if seen.insert(input.clone()) {
                Ok(())
            } else {
                Err(driver_error_of(
                    DiagnosticKind::DuplicateLinkInput,
                    format!("link input '{input}' specified more than once"),
                ))
            }
        };
        let mut seen = BTreeSet::new();
        for path in &self.paths {
            repeated(&mut seen, path.display().to_string())?;
        }
        let mut seen = BTreeSet::new();
        for path in &self.search {
            repeated(&mut seen, path.display().to_string())?;
        }
        let mut seen = BTreeSet::new();
        for name in &self.libraries {
            repeated(&mut seen, name.clone())?;
        }
        let mut seen = BTreeSet::new();
        for path in &self.framework_search {
            repeated(&mut seen, path.display().to_string())?;
        }
        let mut seen = BTreeSet::new();
        for name in &self.frameworks {
            repeated(&mut seen, name.clone())?;
        }
        let mut seen = BTreeSet::new();
        for value in &self.rpaths {
            repeated(&mut seen, value.clone())?;
        }
        Ok(())
    }

    /// That every object or library path is a file and every search path a directory.
    pub fn check_readable(&self) -> Result<(), Diagnostic> {
        let check = |path: &Path, directory: bool| match fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() == directory => Ok(()),
            Ok(_) => Err(driver_error_of(
                DiagnosticKind::LinkInputUnreadable,
                format!(
                    "cannot read link input '{}': not a {}",
                    path.display(),
                    if directory { "directory" } else { "file" }
                ),
            )),
            Err(error) => Err(io_error("read link input", path, error)),
        };
        for path in &self.paths {
            check(path, false)?;
        }
        for path in &self.search {
            check(path, true)?;
        }
        for path in &self.framework_search {
            check(path, true)?;
        }
        Ok(())
    }

    /// Adds the inputs to a clang link line in M20 Spec 5 order:
    /// `-L` -> `-F` -> bundled SDK `-F`/`-L` -> `-x none` paths -> `-l` -> `@link` `-l` ->
    /// `-framework` -> `@link(framework = ...)` `-framework` -> `-Wl,-rpath,...`.
    fn add_to(&self, clang: &mut Command, extras: LinkExtras<'_>) -> Result<(), Diagnostic> {
        let total = self.paths.len()
            + self.libraries.len()
            + self.search.len()
            + self.frameworks.len()
            + self.framework_search.len()
            + self.rpaths.len()
            + extras.system_libraries.len()
            + extras.system_frameworks.len();
        if total > MAX_LINK_INPUTS {
            return Err(driver_error_of(
                DiagnosticKind::LinkInputLimit,
                format!("too many link inputs; at most {MAX_LINK_INPUTS} are supported"),
            ));
        }
        for directory in &self.search {
            let mut option = OsString::from("-L");
            option.push(directory);
            clang.arg(option);
        }
        for directory in &self.framework_search {
            let mut option = OsString::from("-F");
            option.push(directory);
            clang.arg(option);
        }
        clang.args(extras.sdk);
        if !self.paths.is_empty() {
            // An earlier `-x ir` or `-x c` would otherwise apply to the host objects.
            clang.args(["-x", "none"]).args(&self.paths);
        }
        for name in &self.libraries {
            clang.arg(format!("-l{name}"));
        }
        for name in extras.system_libraries {
            clang.arg(format!("-l{name}"));
        }
        for name in &self.frameworks {
            clang.args(["-framework", name.as_str()]);
        }
        for name in extras.system_frameworks {
            clang.args(["-framework", name.as_str()]);
        }
        for rpath in &self.rpaths {
            clang.arg(format!("-Wl,-rpath,{rpath}"));
        }
        Ok(())
    }
}

/// W17: system libraries requested by `@link("name")` on extern symbols referenced in `ir`,
/// sorted and excluding libraries already listed in `links.libraries`.
pub fn system_libraries(module: &CheckedModule, ir: &str, links: &LinkInputs) -> Vec<String> {
    if module.link_libraries.is_empty() {
        return Vec::new();
    }
    let symbols = crate::runtime_cache::RuntimeSymbols::collect(ir);
    system_libraries_from_symbols(module, &symbols, links)
}

pub(crate) fn system_libraries_from_symbols(
    module: &CheckedModule,
    symbols: &crate::runtime_cache::RuntimeSymbols,
    links: &LinkInputs,
) -> Vec<String> {
    if module.link_libraries.is_empty() {
        return Vec::new();
    }
    let mut found = BTreeSet::new();
    for (symbol, libs) in &module.link_libraries {
        if symbols.contains(symbol) {
            for lib in libs {
                if !links.libraries.iter().any(|existing| existing == lib) {
                    found.insert(lib.clone());
                }
            }
        }
    }
    found.into_iter().collect()
}

/// M01 D11: the libraries that the IR of an Objective-C image needs at link time. The compiler
/// calls libobjc (`objc_retain`, `objc_release`, ...) for a program that holds Objective-C
/// objects, so a Mach-O link of such IR names `objc`; any other IR and any other platform get
/// nothing.
pub fn objc_link_libraries(ir: &str, platform: crate::target::Platform) -> Vec<String> {
    if platform.mach_o() && llvm::uses_objc(ir) {
        vec!["objc".to_owned()]
    } else {
        Vec::new()
    }
}

/// M10: whether the tzroutine runtime that is linked with `ir` runs an autorelease pool around
/// each run of a tzroutine: the IR is an Objective-C image of an Apple target. Every build that
/// compiles `tzroutine.c` for a native program asks this (the driver, and the runners of `test`
/// and `bench`), so that a tzroutine releases what it autoreleased wherever it runs.
pub(crate) fn objc_pools_runtime(ir: &str, platform: crate::target::Platform) -> bool {
    platform.mach_o() && llvm::uses_objc(ir)
}

/// The macro that builds `src/runtime/tzroutine.c` with the pools of `objc_pools_runtime`.
pub(crate) const OBJC_POOLS_DEFINE: &str = "-DTZR_OBJC_POOLS";

/// Appends the libraries of `objc_link_libraries` to the system libraries of a link, after the
/// `@link` libraries, unless the command line or an `@link` names them already.
pub(crate) fn add_objc_libraries(
    system_libraries: &mut Vec<String>,
    ir: &str,
    platform: crate::target::Platform,
    links: &LinkInputs,
) {
    for library in objc_link_libraries(ir, platform) {
        if !links.libraries.contains(&library) && !system_libraries.contains(&library) {
            system_libraries.push(library);
        }
    }
}

/// W25: appends `ole32` on Windows when compiler-emitted COM helpers (`Com.create` or
/// `Result<ZString, i32>`) appear in `ir`, and rejects non-Windows native builds with `E2002`.
pub(crate) fn add_com_libraries(
    system_libraries: &mut Vec<String>,
    ir: &str,
    platform: crate::target::Platform,
    links: &LinkInputs,
) -> Result<(), Diagnostic> {
    if !llvm::uses_com_ole32(ir) {
        return Ok(());
    }
    if !platform.windows() {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            "Com.create and COM out-strings need Windows (ole32); declare the platform's own functions with extern instead",
        ));
    }
    if !links
        .libraries
        .iter()
        .any(|l| l.eq_ignore_ascii_case("ole32"))
        && !system_libraries
            .iter()
            .any(|l| l.eq_ignore_ascii_case("ole32"))
    {
        system_libraries.push("ole32".to_owned());
    }
    Ok(())
}

/// M20 Phase 2: macOS frameworks requested by `@link(framework = "name")` on extern symbols referenced in `ir`,
/// sorted and excluding frameworks already listed in `links.frameworks`.
pub fn system_frameworks(module: &CheckedModule, ir: &str, links: &LinkInputs) -> Vec<String> {
    if module.link_frameworks.is_empty() {
        return Vec::new();
    }
    let symbols = crate::runtime_cache::RuntimeSymbols::collect(ir);
    system_frameworks_from_symbols(module, &symbols, links)
}

pub(crate) fn system_frameworks_from_symbols(
    module: &CheckedModule,
    symbols: &crate::runtime_cache::RuntimeSymbols,
    links: &LinkInputs,
) -> Vec<String> {
    if module.link_frameworks.is_empty() {
        return Vec::new();
    }
    let mut found = BTreeSet::new();
    for (symbol, fws) in &module.link_frameworks {
        if symbols.contains(symbol) {
            for fw in fws {
                if !links.frameworks.iter().any(|existing| existing == fw) {
                    found.insert(fw.clone());
                }
            }
        }
    }
    found.into_iter().collect()
}

/// Validates `@link(framework = ...)` target compatibility and resolves bundled macOS SDK `-F`/`-L` flags when needed (M20).
pub(crate) fn prepare_link_extras(
    platform: crate::target::Platform,
    clang: &OsStr,
    links: &LinkInputs,
    system_frameworks: &[String],
    system_libraries: &[String],
) -> Result<Vec<OsString>, Diagnostic> {
    if !system_frameworks.is_empty() && !platform.mach_o() {
        return Err(driver_error_of(
            DiagnosticKind::LinkFrameworkTarget,
            format!(
                "'@link(framework = \"{}\")' requires a macOS target; build for aarch64-apple-darwin or on a Mac",
                system_frameworks[0]
            ),
        ));
    }
    macos_sdk_link_args(
        platform,
        clang,
        sdk_dependent_input(links, system_frameworks, system_libraries),
    )
}

/// The link input that makes a Mach-O link need the SDK's search paths with the bundled linker:
/// the first framework by name, or libobjc (M01) when no framework is linked. libobjc counts
/// wherever it is named: the driver adds it for Objective-C IR, an `@link("objc")` requests it,
/// and `-l objc` on the command line takes it out of `system_libraries` but not out of the link.
fn sdk_dependent_input<'a>(
    links: &'a LinkInputs,
    system_frameworks: &'a [String],
    system_libraries: &'a [String],
) -> Option<&'a str> {
    let first_framework = links
        .frameworks
        .iter()
        .chain(system_frameworks.iter())
        .min()
        .map(String::as_str);
    // The bundled linker searches no system path for libobjc: it comes from the SDK too.
    let sdk_library = links
        .libraries
        .iter()
        .chain(system_libraries.iter())
        .any(|library| library == "objc")
        .then_some(OBJC_SDK_LIBRARY);
    first_framework.or(sdk_library)
}

/// What `prepare_link_extras` names in place of a framework when only libobjc needs the SDK.
const OBJC_SDK_LIBRARY: &str = "libobjc";

pub(crate) fn macos_sdk_link_args(
    platform: crate::target::Platform,
    clang: &OsStr,
    first_framework: Option<&str>,
) -> Result<Vec<OsString>, Diagnostic> {
    static SDK_PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let Some(name) = first_framework else {
        return Ok(Vec::new());
    };
    if !platform.mach_o() || !bundled_launcher(clang) {
        return Ok(Vec::new());
    }
    // Only cache when using the default system `xcrun` without a custom `PATH` override in tests;
    // querying `xcrun --show-sdk-path` via `query_xcrun_sdk` takes ~3ms on macOS, while caching when
    // found avoids repeated spawns across multi-test runs.
    if let Some(Some(sdk)) = SDK_PATH.get() {
        return Ok(sdk_flags(sdk));
    }
    let flags = macos_sdk_link_args_with(platform, clang, OsStr::new("xcrun"), Some(name))?;
    if let Some(sdk) = query_xcrun_sdk(OsStr::new("xcrun")) {
        let _ = SDK_PATH.set(Some(sdk));
    }
    Ok(flags)
}

fn macos_sdk_link_args_with(
    platform: crate::target::Platform,
    clang: &OsStr,
    xcrun: &OsStr,
    first_framework: Option<&str>,
) -> Result<Vec<OsString>, Diagnostic> {
    let Some(name) = first_framework else {
        return Ok(Vec::new());
    };
    if !platform.mach_o() || !bundled_launcher(clang) {
        return Ok(Vec::new());
    }
    match query_xcrun_sdk(xcrun) {
        Some(sdk) => Ok(sdk_flags(&sdk)),
        None => Err(macos_sdk_error(name)),
    }
}

fn query_xcrun_sdk(xcrun: &OsStr) -> Option<PathBuf> {
    let output = Command::new(xcrun).arg("--show-sdk-path").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    let sdk = PathBuf::from(text);
    (sdk.join("System/Library/Frameworks").is_dir() && sdk.join("usr/lib").is_dir()).then_some(sdk)
}

fn sdk_flags(sdk: &Path) -> Vec<OsString> {
    let mut fw = OsString::from("-F");
    fw.push(sdk.join("System/Library/Frameworks"));
    let mut lib = OsString::from("-L");
    lib.push(sdk.join("usr/lib"));
    vec![fw, lib]
}

fn macos_sdk_error(framework_name: &str) -> Diagnostic {
    let needed = if framework_name == OBJC_SDK_LIBRARY {
        "linking libobjc for an Objective-C program".to_owned()
    } else {
        format!("linking the macOS framework '{framework_name}'")
    };
    driver_error_of(
        DiagnosticKind::MacosSdkNotFound,
        format!(
            "{needed} with the bundled toolchain needs the macOS SDK, which 'xcrun --show-sdk-path' did not find; install the Xcode Command Line Tools (xcode-select --install), or set TSUZURI_CLANG to Apple's clang"
        ),
    )
}

/// Refuses an output that would replace a `[windows]` resource input file (W10).
fn protect_windows_resources(project: &Project, output: &Path) -> Result<(), Diagnostic> {
    if !project.windows.has_resources() {
        return Ok(());
    }
    let Ok(metadata) = fs::symlink_metadata(output) else {
        return Ok(());
    };
    let root_raw = project
        .root_package
        .as_ref()
        .map_or_else(|| Path::new("."), |package| package.root.as_path());
    let root = crate::cache::real_path(root_raw).unwrap_or_else(|_| root_raw.to_path_buf());
    for relative in project
        .windows
        .manifest
        .iter()
        .chain(project.windows.icon.iter())
        .chain(project.windows.resources.iter())
    {
        let input = root.join(relative);
        let same = fs::canonicalize(&input).ok() == fs::canonicalize(output).ok()
            || same_file(&input, output, &metadata).unwrap_or(false);
        if same {
            return Err(driver_error_of(
                DiagnosticKind::OutputOverwritesLinkInput,
                format!(
                    "output '{}' would overwrite Windows resource '{}'; choose a different -o path",
                    output.display(),
                    relative.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Refuses an output that would replace a link input.
pub(crate) fn protect_links(links: &LinkInputs, output: &Path) -> Result<(), Diagnostic> {
    let Ok(metadata) = fs::symlink_metadata(output) else {
        return Ok(());
    };
    for input in &links.paths {
        let same = fs::canonicalize(input).ok() == fs::canonicalize(output).ok()
            || same_file(input, output, &metadata).unwrap_or(false);
        if same {
            return Err(driver_error_of(
                DiagnosticKind::OutputOverwritesLinkInput,
                format!(
                    "output '{}' would overwrite a link input; choose a different -o path",
                    output.display()
                ),
            ));
        }
    }
    Ok(())
}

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

/// Why wasm output cannot reach the operating-system primitives of E08.
pub(crate) const OS_WASM_MESSAGE: &str = "wasm output cannot use the File, Dir, Env, Time, Random, or Process operating-system APIs because the default wasm target has no host imports; build for the native target, use --wasm-host wasi, or keep to Path and Random.Pcg, which need no host";
/// Why a build for another host cannot reach the operating-system APIs (`src/runtime/os.c`, which
/// `Platform::os_apis` says has an implementation: POSIX on macOS and Linux, Win32 on Windows).
pub(crate) const OS_NATIVE_MESSAGE: &str = "the File, Dir, Env, Time, Random, and Process operating-system APIs are only available on macOS, Linux, and Windows; build on one of them";
/// Why wasm output cannot reach the sockets of the standard Net module (E09).
pub(crate) const NET_WASM_MESSAGE: &str = "wasm32 output cannot use the Net socket API because the default wasm32 target has no host imports; build for the native target, build with --wasm-feature jspi --wasm-feature net and load the module with the generated JavaScript bindings on Node.js, or keep to Net address parsing, which needs no host";
/// Why a build for another host cannot reach the Net sockets (`src/runtime/net.c`, which
/// `Platform::net` says has an implementation: POSIX sockets on macOS and Linux, Winsock on Windows).
pub(crate) const NET_NATIVE_MESSAGE: &str =
    "the Net socket API is only available on macOS, Linux, and Windows; build on one of them";

/// Why the operating-system APIs are missing: the host message, or the one that names a target.
pub(crate) fn os_message(platform: Platform) -> String {
    match platform.triple() {
        Some(triple) => format!(
            "the File, Dir, Env, Time, Random, and Process operating-system APIs are not available for {}: src/runtime/os.c is written for macOS, Linux, and Windows",
            triple.name()
        ),
        None => OS_NATIVE_MESSAGE.to_owned(),
    }
}

/// Why the Net sockets are missing: the host message, or the one that names a target.
pub(crate) fn net_message(platform: Platform) -> String {
    match platform.triple() {
        None => NET_NATIVE_MESSAGE.to_owned(),
        Some(triple) => format!(
            "the Net socket API is only available for macOS, Linux, and Windows targets; {} has no implementation of it",
            triple.name()
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cpu {
    Generic,
    Native,
}

/// The host a wasm32 module expects (E08 stage C). Without one, wasm output has no imports beyond
/// `tsuzuri_io`, `tsuzuri_debug`, and the program's own `extern` imports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmHost {
    /// WASI preview1: the standard IO and the operating-system APIs use `wasi_snapshot_preview1`.
    Wasi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emit {
    Executable,
    Object,
    Llvm,
    Header,
    Wasm,
    Wgsl,
    /// `--emit wgsl-relaxed` (F09): the WGSL of a kernel whose floating-point operations follow
    /// WGSL's freedoms. Its first line names the contract; `Emit::Wgsl` stays strict.
    WgslRelaxed,
    /// `--emit spirv` (F09 Phase 3): the Vulkan compute module, a SPIR-V binary, of the one exported
    /// kernel with the CPU reference's strict semantics. `Gpu.map` on a Vulkan device runs this module.
    Spirv,
    /// `--emit spirv-relaxed` (F09 Phase 3): the module of a `Gpu.map_relaxed` kernel, whose
    /// floating-point operations follow the device's own rules.
    SpirvRelaxed,
    /// `--emit bindings-js` (E13): a JavaScript module with TypeScript declarations for a wasm32
    /// module of the same sources.
    BindingsJs,
    /// `--emit shared` (E13 Phase 2): a native shared library that exports the public C ABI.
    Shared,
    /// `--emit bitcode` (PR08): one ThinLTO bitcode file of the program and the runtime it needs, which a
    /// host links with `-flto=thin` so that its calls into the program can inline.
    Bitcode,
    /// `--emit bindings-cs` (E13 Phase 2): C# `LibraryImport` bindings of the shared library.
    BindingsCs,
    /// `--emit bindings-py` (E13 Phase 2): a Python `ctypes` module for the shared library.
    BindingsPy,
    /// `--emit bindings-cpp` (E13 Phase 2): a header-only C++20 wrapper over the C header.
    BindingsCpp,
    /// `--emit bindings-swift` (M11): Swift wrappers over the C header of the same sources.
    BindingsSwift,
    /// `--emit app` (M15): a macOS application bundle `Name.app` around the native executable, signed
    /// ad hoc. [`crate::app_bundle::build_app`] builds the executable with `Emit::Executable` options,
    /// so `build_complete` never sees this kind.
    App,
}

impl Emit {
    /// WGSL output, strict or relaxed (F09).
    pub fn is_wgsl(self) -> bool {
        matches!(self, Self::Wgsl | Self::WgslRelaxed)
    }

    /// SPIR-V output, strict or relaxed (F09 Phase 3).
    pub fn is_spirv(self) -> bool {
        matches!(self, Self::Spirv | Self::SpirvRelaxed)
    }

    /// The kernel of the one exported function as WGSL or SPIR-V, which needs no target, CPU, or
    /// tool options.
    pub fn is_kernel(self) -> bool {
        self.is_wgsl() || self.is_spirv()
    }

    /// The host bindings that come from the sources alone, without LLVM (E13).
    pub fn is_bindings(self) -> bool {
        matches!(
            self,
            Self::BindingsJs
                | Self::BindingsCs
                | Self::BindingsPy
                | Self::BindingsCpp
                | Self::BindingsSwift
        )
    }

    /// The `--emit` spelling of the bindings, and the extension of their output.
    fn bindings(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::BindingsJs => Some(("bindings-js", "mjs")),
            Self::BindingsCs => Some(("bindings-cs", "cs")),
            Self::BindingsPy => Some(("bindings-py", "py")),
            Self::BindingsCpp => Some(("bindings-cpp", "hpp")),
            Self::BindingsSwift => Some(("bindings-swift", "swift")),
            _ => None,
        }
    }
}

pub const DEFAULT_WASM_MAX_MEMORY: u64 = 16 * 1024 * 1024;
pub const DEFAULT_WASM_STACK_SIZE: u64 = 1024 * 1024;
/// The wasm32 heap's `%ceil = add i32 %end, 65535` must not wrap.
pub const MAX_WASM32_MEMORY: u64 = (1 << 32) - 65536;
/// wasm-ld's limit for 64-bit memories.
pub const MAX_WASM64_MEMORY: u64 = 1 << 34;

/// The LLVM optimization level of a build: `-O0` to `-O3` and the size levels `-Os` and `-Oz`.
/// None of them enables fast-math or any other change of the language's meaning. The size levels
/// change what Clang does with the IR, and `-O0`, `-Os` and `-Oz` leave out the one attribute that
/// forces the inlining of known closures on native targets (`llvm::without_closure_inlining`);
/// `build` and `run` accept them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptLevel {
    O0,
    O1,
    O2,
    O3,
    Os,
    Oz,
}

impl OptLevel {
    /// The Clang option of this level.
    pub fn flag(self) -> &'static str {
        match self {
            Self::O0 => "-O0",
            Self::O1 => "-O1",
            Self::O2 => "-O2",
            Self::O3 => "-O3",
            Self::Os => "-Os",
            Self::Oz => "-Oz",
        }
    }

    /// The level of a `-O0` to `-O3`, `-Os` or `-Oz` argument.
    pub fn from_flag(flag: &str) -> Option<Self> {
        [Self::O0, Self::O1, Self::O2, Self::O3, Self::Os, Self::Oz]
            .into_iter()
            .find(|level| level.flag() == flag)
    }

    /// The level as the number `test` and `bench` take; the size levels have none.
    pub fn speed_level(self) -> Option<u8> {
        match self {
            Self::O0 => Some(0),
            Self::O1 => Some(1),
            Self::O2 => Some(2),
            Self::O3 => Some(3),
            Self::Os | Self::Oz => None,
        }
    }

    /// The level of `-O<digit>`, for a digit from 0 to 3.
    pub fn from_speed_level(level: u8) -> Option<Self> {
        match level {
            0 => Some(Self::O0),
            1 => Some(Self::O1),
            2 => Some(Self::O2),
            3 => Some(Self::O3),
            _ => None,
        }
    }
}

/// The code generator of a native build (`--backend`, PB05): Clang over the module's LLVM IR, or the
/// built-in Cranelift translator of the `-O0` IR for a fast edit-build-run loop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Llvm,
    Fast,
}

/// The PE subsystem of a Windows executable (W09). `None` in `BuildOptions` is the console default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subsystem {
    Console,
    Windows,
}

/// Control Flow Guard mode on Windows MSVC targets (W30 Phase 2).
/// `None` in `BuildOptions` selects `Tables` where available and `Off` elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CfGuard {
    Off,
    Tables,
    Checks,
}

#[derive(Clone, Copy, Debug)]
pub struct BuildOptions {
    pub target: Target,
    pub emit: Emit,
    pub optimization: OptLevel,
    /// `--backend`: part of the build cache key through the `Debug` text of the options.
    pub backend: Backend,
    pub cpu: Cpu,
    pub debug_output: bool,
    pub trap_info: bool,
    pub debug_info: bool,
    pub wasm_simd: bool,
    pub wasm_threads: bool,
    /// `--wasm-feature jspi`: the module suspends through JavaScript Promise Integration while it
    /// waits, and its exports return promises (the sockets of `--wasm-feature net`, tzroutines).
    pub wasm_jspi: bool,
    /// `--wasm-feature webgpu`: `Gpu.request Gpu.WebGpu` and the kernels on that device call the
    /// JSPI imports `tsuzuri_gpu.open` and `tsuzuri_gpu.run` (F09 Phase 2).
    pub wasm_webgpu: bool,
    /// `--wasm-feature net`: the Net sockets are imports of `tsuzuri_net`, which the generated
    /// JavaScript bindings implement on Node.js (E09 Phase 3).
    pub wasm_net: bool,
    /// `--wasm-feature tail-call`: the calls that the language guarantees to be tail calls are
    /// WebAssembly `return_call` instructions, so a recursion of several functions runs in the
    /// stack of one call (PM09). Part of the build cache key through the `Debug` text.
    pub wasm_tail_call: bool,
    /// `--wasm-host`: lowers the standard IO and the operating-system APIs to the named host.
    pub wasm_host: Option<WasmHost>,
    /// `None` selects [`DEFAULT_WASM_MAX_MEMORY`].
    pub wasm_max_memory: Option<u64>,
    /// `None` selects [`DEFAULT_WASM_STACK_SIZE`].
    pub wasm_stack_size: Option<u64>,
    pub cache: bool,
    /// `--trap-mode return`: native exports also come as `tsuzuri_try_<name>` (E14 Phase 2).
    pub trap_return: bool,
    /// `--allocator`: the heap runtime (F13).
    pub allocator: llvm::Allocator,
    /// `--freestanding`: a native object that needs no C library (F13 Phase 3).
    pub freestanding: bool,
    /// `--strip`: a native executable without local symbols (PM08).
    pub strip: bool,
    /// `--wasm-opt`: run Binaryen's `wasm-opt -Oz` over the linked `.wasm` (PM08). The tool is never
    /// looked for unless this is set.
    pub wasm_opt: bool,
    /// A named native target (`--target TRIPLE`); `None` is the machine the compiler runs on and
    /// every non-native target.
    pub triple: Option<Triple>,
    /// `--overflow-report`: report the integer arithmetic that wraps (A23).
    pub overflow_report: bool,
    /// `--subsystem` or `[windows] subsystem` (W09): the PE subsystem of a Windows executable.
    pub subsystem: Option<Subsystem>,
    /// `--cet-compat` (W30 Phase 1): Windows x64 MSVC CET shadow-stack compatibility (`None` enables where supported).
    pub cet_compat: Option<bool>,
    /// `--cf-guard` (W30 Phase 2): Windows MSVC Control Flow Guard (`None` selects `Tables` where supported).
    pub cf_guard: Option<CfGuard>,
    /// `[macos] min_version` (M17): minimum macOS version for Mach-O compilation and linking.
    pub macos_min_version: Option<crate::target::MacosVersion>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            target: Target::Native,
            emit: Emit::Executable,
            optimization: OptLevel::O3,
            backend: Backend::Llvm,
            cpu: Cpu::Generic,
            debug_output: false,
            trap_info: false,
            debug_info: false,
            wasm_simd: false,
            wasm_threads: false,
            wasm_jspi: false,
            wasm_webgpu: false,
            wasm_net: false,
            wasm_tail_call: false,
            wasm_host: None,
            wasm_max_memory: None,
            wasm_stack_size: None,
            cache: true,
            trap_return: false,
            allocator: llvm::Allocator::System,
            freestanding: false,
            strip: false,
            wasm_opt: false,
            triple: None,
            overflow_report: false,
            subsystem: None,
            cet_compat: None,
            cf_guard: None,
            macos_min_version: None,
        }
    }
}

impl BuildOptions {
    /// Where the output runs: the named target, or the machine the compiler runs on.
    pub fn platform(self) -> Platform {
        Platform::new(self.triple)
    }

    /// An `--emit` that its `--target` cannot give, with any backend and on any host: `exe`,
    /// `shared` and the bindings of a library need the native target, `wasm` and `bindings-js` a
    /// WebAssembly one. These are the first checks of the validation of each of them.
    fn emit_needs_another_target(self) -> bool {
        match self.emit {
            Emit::Executable
            | Emit::Shared
            | Emit::BindingsCs
            | Emit::BindingsPy
            | Emit::BindingsCpp
            | Emit::BindingsSwift => self.target != Target::Native,
            Emit::Wasm => !self.target.is_wasm(),
            Emit::BindingsJs => self.target != Target::Wasm32,
            _ => false,
        }
    }

    pub fn validate(self) -> Result<(), Diagnostic> {
        if self.emit == Emit::App {
            self.validate_app(cfg!(target_os = "macos"))?;
            // Every other rule is the rule of the executable inside the bundle.
            return self.bundle_executable().validate();
        }
        if self.backend == Backend::Fast {
            // The advice of the fast backend's errors is `--backend llvm`, which would give the error
            // of a combination that no backend builds, so that error is the one reported.
            if self.emit_needs_another_target() {
                Self {
                    backend: Backend::Llvm,
                    ..self
                }
                .validate()?;
            }
            self.validate_fast()?;
        }
        if self.emit.is_kernel()
            && (self.target != Target::Native
                || self.triple.is_some()
                || self.cpu != Cpu::Generic
                || self.debug_info
                || self.debug_output
                || self.trap_info
                || self.wasm_simd
                || self.wasm_threads
                || self.wasm_jspi
                || self.wasm_webgpu
                || self.wasm_net
                || self.wasm_tail_call)
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                if self.emit.is_spirv() {
                    "SPIR-V output does not use target, CPU, debug, or WASM feature options"
                } else {
                    "WGSL output does not use target, CPU, debug, or WASM feature options"
                },
            ));
        }
        if self.emit.is_bindings() {
            self.validate_bindings()?;
        }
        if let Some(triple) = self.triple {
            self.validate_triple(triple)?;
        }
        if self.emit == Emit::Shared {
            self.validate_shared()?;
        }
        if self.emit == Emit::Bitcode {
            self.validate_bitcode()?;
        }
        if self.wasm_threads
            && (self.target != Target::Wasm32
                || !matches!(self.emit, Emit::Wasm | Emit::Object | Emit::BindingsJs))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature threads requires wasm32 object or WASM output",
            ));
        }
        if self.wasm_jspi
            && (!self.target.is_wasm()
                || !matches!(
                    self.emit,
                    Emit::Wasm | Emit::Object | Emit::Llvm | Emit::BindingsJs
                ))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature jspi requires wasm32 or wasm64 object, LLVM IR, WASM, or JavaScript bindings output",
            ));
        }
        if self.wasm_jspi && (self.wasm_threads || self.wasm_host.is_some()) {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--wasm-feature jspi cannot be combined with --wasm-feature threads or --wasm-host",
            ));
        }
        if self.wasm_webgpu
            && (self.target != Target::Wasm32
                || !matches!(self.emit, Emit::Wasm | Emit::Object | Emit::Llvm))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature webgpu requires wasm32 object, LLVM IR, or WASM output; the JavaScript bindings do not provide the WebGPU imports, so instantiate the module with createGpuImports of src/runtime/webgpu.mjs",
            ));
        }
        if self.wasm_webgpu && (self.wasm_threads || self.wasm_host.is_some()) {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--wasm-feature webgpu cannot be combined with --wasm-feature threads or --wasm-host: its imports suspend the WebAssembly stack with JavaScript Promise Integration",
            ));
        }
        if self.wasm_net
            && (self.target != Target::Wasm32
                || !matches!(
                    self.emit,
                    Emit::Wasm | Emit::Object | Emit::Llvm | Emit::BindingsJs
                ))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature net requires wasm32 object, LLVM IR, WASM, or JavaScript bindings output",
            ));
        }
        if self.wasm_net && !self.wasm_jspi {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresOption,
                "--wasm-feature net requires --wasm-feature jspi: a blocking socket call suspends the WebAssembly stack with JavaScript Promise Integration while the host works",
            ));
        }
        if self.wasm_net && (self.wasm_threads || self.wasm_host.is_some()) {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--wasm-feature net cannot be combined with --wasm-feature threads or --wasm-host",
            ));
        }
        if self.wasm_simd && (!self.target.is_wasm() || self.emit == Emit::Header) {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature simd128 requires wasm32 or wasm64 object, LLVM IR, or WASM output",
            ));
        }
        if self.wasm_tail_call
            && (!self.target.is_wasm()
                || !matches!(self.emit, Emit::Wasm | Emit::Object | Emit::Llvm))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-feature tail-call requires wasm32 or wasm64 object, LLVM IR, or WASM output",
            ));
        }
        if self.wasm_host.is_some()
            && (self.target != Target::Wasm32 || !matches!(self.emit, Emit::Object | Emit::Wasm))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-host wasi requires wasm32 object or WASM output",
            ));
        }
        if self.wasm_host.is_some() && self.wasm_threads {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--wasm-host wasi cannot be combined with --wasm-feature threads",
            ));
        }
        if self.debug_info && self.emit == Emit::Header {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--debug-info is not valid for header output",
            ));
        }
        if self.trap_info && self.emit == Emit::Header {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--trap-info is not valid for header output",
            ));
        }
        if self.overflow_report
            && (self.emit == Emit::Header || self.emit.is_kernel() || self.emit.is_bindings())
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--overflow-report is not valid for header, kernel, or bindings output",
            ));
        }
        if self.overflow_report && self.freestanding {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--overflow-report cannot be combined with --freestanding: the report is written through the C library",
            ));
        }
        if self.debug_output && self.emit == Emit::Header {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--debug-output is not valid for header output",
            ));
        }
        if self.trap_return
            && (self.target != Target::Native
                || !matches!(
                    self.emit,
                    Emit::Object
                        | Emit::Llvm
                        | Emit::Header
                        | Emit::Shared
                        | Emit::Bitcode
                        | Emit::BindingsCs
                        | Emit::BindingsPy
                        | Emit::BindingsCpp
                        | Emit::BindingsSwift
                ))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--trap-mode return is only valid for native object, llvm or header output",
            ));
        }
        self.validate_allocator()?;
        if self.strip {
            if self.target.is_wasm() {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--strip requires a native executable; WASM output is already stripped unless --debug-info is used",
                ));
            }
            if self.emit != Emit::Executable {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--strip requires native executable output (--emit exe)",
                ));
            }
            if self.debug_info {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--strip cannot be combined with --debug-info: a debugger needs the symbols",
                ));
            }
        }
        if self.subsystem.is_some() {
            if self.target != Target::Native || self.emit != Emit::Executable {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--subsystem requires native executable output (--emit exe)",
                ));
            }
            if !self.platform().windows() {
                return Err(driver_error_of(
                    DiagnosticKind::OptionUnsupportedPlatform,
                    "--subsystem applies only to Windows targets; build for *-pc-windows-msvc or *-pc-windows-gnu, or remove it",
                ));
            }
        }
        validate_windows_hardening(
            self.platform(),
            self.target,
            self.emit,
            self.cet_compat,
            self.cf_guard,
        )?;
        if self.wasm_opt {
            if self.target != Target::Wasm32 || self.emit != Emit::Wasm {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--wasm-opt requires WASM output (--target wasm32, --emit wasm)",
                ));
            }
            if self.wasm_threads {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--wasm-opt cannot be combined with --wasm-feature threads",
                ));
            }
            if self.debug_info {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--wasm-opt cannot be combined with --debug-info: the optimizer rewrites the code the names and debug information describe",
                ));
            }
        }
        if (self.emit == Emit::Executable && self.target != Target::Native)
            || (self.emit == Emit::Wasm && !self.target.is_wasm())
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "'--emit exe' requires '--target native'; '--emit wasm' requires '--target wasm32' or '--target wasm64'",
            ));
        }
        if self.cpu == Cpu::Native {
            if self.target != Target::Native
                || matches!(self.emit, Emit::Llvm | Emit::Header)
                || self.emit.is_bindings()
            {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "'--cpu native' requires native executable or object output",
                ));
            }
            if let Some(triple) = self.triple.filter(|_| self.platform().cross()) {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    format!(
                        "'--cpu native' requires the host target; use '--cpu generic' when cross-compiling to {}",
                        triple.name()
                    ),
                ));
            }
            native_cpu_flag(self.platform().arch_name())?;
        }
        if self.wasm_max_memory.is_some()
            && (!self.target.is_wasm()
                || !matches!(
                    self.emit,
                    Emit::Object | Emit::Llvm | Emit::Wasm | Emit::Bitcode
                ))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-max-memory requires wasm32 or wasm64 object, LLVM IR, bitcode, or WASM output",
            ));
        }
        if self.wasm_stack_size.is_some() && (!self.target.is_wasm() || self.emit != Emit::Wasm) {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size",
            ));
        }
        wasm_memory_limits(self.target, self.wasm_max_memory, self.wasm_stack_size)?;
        Ok(())
    }

    /// What `--backend fast` accepts (PB05): `-O0` executables and objects of the machine the compiler
    /// runs on, and `-O0` `wasm32` modules and objects, with the options that do not change the code
    /// the translator sees. It names every field and has no `..`, so that an option added later does
    /// not compile until someone decides whether the fast backend supports it. The checks that
    /// depend on the build of `tsuzuri` and on the host come last, so that the option errors do not
    /// depend on them.
    fn validate_fast(self) -> Result<(), Diagnostic> {
        let Self {
            target,
            emit,
            optimization,
            backend: _,
            cpu,
            debug_output: _,
            trap_info: _,
            debug_info,
            wasm_simd,
            wasm_threads,
            wasm_jspi,
            wasm_webgpu,
            wasm_net,
            wasm_tail_call,
            wasm_host,
            wasm_max_memory: _,
            wasm_stack_size: _,
            cache: _,
            trap_return: _,
            allocator: _,
            freestanding: _,
            strip: _,
            wasm_opt,
            triple,
            overflow_report: _,
            subsystem: _,
            cet_compat,
            cf_guard,
            macos_min_version: _,
        } = self;
        if cet_compat.is_some() {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --cet-compat; remove it or use --backend llvm",
            ));
        }
        if cf_guard.is_some() {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --cf-guard; remove it or use --backend llvm",
            ));
        }
        if optimization != OptLevel::O0 {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                format!(
                    "--backend fast supports only -O0; remove {} or use --backend llvm",
                    optimization.flag()
                ),
            ));
        }
        // The name of the output kind as the command line spells it.
        let output_kind = || {
            emit.bindings().map_or_else(
                || match emit {
                    Emit::Executable => "exe".to_owned(),
                    Emit::WgslRelaxed => "wgsl-relaxed".to_owned(),
                    Emit::SpirvRelaxed => "spirv-relaxed".to_owned(),
                    other => format!("{other:?}").to_ascii_lowercase(),
                },
                |(kind, _)| kind.to_owned(),
            )
        };
        if target == Target::Wasm64 || triple.is_some() {
            let other = match (target, triple) {
                (_, Some(triple)) => format!("--target {}", triple.name()),
                _ => "wasm64".to_owned(),
            };
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                format!(
                    "--backend fast supports only the native target and wasm32; use --backend llvm for {other}"
                ),
            ));
        }
        if target == Target::Wasm32 {
            // Nothing else of a WebAssembly build changes the IR or the objects that the translator
            // sees, apart from what the line table of `-g` would need. The translator makes an
            // ordinary call of a `musttail` call, so it cannot give the tail-call feature its
            // guarantee, and the request is an error and not a silent downgrade (PM09).
            let unsupported = [
                (wasm_simd, "--wasm-feature simd128"),
                (wasm_threads, "--wasm-feature threads"),
                (wasm_jspi, "--wasm-feature jspi"),
                (wasm_webgpu, "--wasm-feature webgpu"),
                (wasm_net, "--wasm-feature net"),
                (wasm_tail_call, "--wasm-feature tail-call"),
                (wasm_host.is_some(), "--wasm-host"),
                (wasm_opt, "--wasm-opt"),
                (debug_info, "-g"),
            ]
            .into_iter()
            .find_map(|(set, option)| set.then_some(option));
            if let Some(option) = unsupported {
                return Err(driver_error_of(
                    DiagnosticKind::FastBackendUnsupportedOption,
                    format!(
                        "--backend fast does not support {option} for wasm32; remove it or use --backend llvm"
                    ),
                ));
            }
            if !matches!(emit, Emit::Wasm | Emit::Object) {
                return Err(driver_error_of(
                    DiagnosticKind::FastBackendUnsupportedOption,
                    format!(
                        "--backend fast produces only wasm and object outputs for wasm32; use --backend llvm for --emit {}",
                        output_kind()
                    ),
                ));
            }
        } else if !matches!(emit, Emit::Executable | Emit::Object) {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                format!(
                    "--backend fast produces only exe and object outputs; use --backend llvm for --emit {}",
                    output_kind()
                ),
            ));
        }
        if cpu != Cpu::Generic {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --cpu native yet; remove it or use --backend llvm",
            ));
        }
        if !cfg!(all(
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "aarch64", target_arch = "x86_64")
        )) {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnavailable,
                format!(
                    "--backend fast is not available on {}-{}; use --backend llvm",
                    env::consts::OS,
                    env::consts::ARCH
                ),
            ));
        }
        if !cfg!(feature = "fast-backend") {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnavailable,
                "this tsuzuri was built without the fast backend; rebuild with cargo build --release --features fast-backend or use --backend llvm",
            ));
        }
        Ok(())
    }

    /// The options of the bindings (E13). They come from the sources alone, so the options that
    /// shape the `.wasm` or the shared library belong to the build of that artifact.
    fn validate_bindings(self) -> Result<(), Diagnostic> {
        if self.emit != Emit::BindingsJs {
            if self.target != Target::Native {
                let (kind, _) = self.emit.bindings().expect("bindings output");
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    format!("'--emit {kind}' requires '--target native'"),
                ));
            }
            for (set, option) in [
                (self.trap_info, "--trap-info"),
                (self.debug_info, "--debug-info"),
                (self.debug_output, "--debug-output"),
                (self.allocator != llvm::Allocator::System, "--allocator"),
                (self.freestanding, "--freestanding"),
                (self.cet_compat.is_some(), "--cet-compat"),
                (self.cf_guard.is_some(), "--cf-guard"),
            ] {
                if set {
                    return Err(driver_error_of(
                        DiagnosticKind::OptionRequiresBuild,
                        format!(
                            "{option} is not valid for bindings output; pass it when building the shared library"
                        ),
                    ));
                }
            }
            return Ok(());
        }
        if self.target != Target::Wasm32 {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "'--emit bindings-js' requires '--target wasm32'",
            ));
        }
        for (set, option) in [
            (self.trap_info, "--trap-info"),
            (self.debug_info, "--debug-info"),
            (self.debug_output, "--debug-output"),
            // `threads` selects the glue of a thread pool and `jspi` the Promise-returning glue;
            // SIMD and tail calls do not change the glue.
            (self.wasm_simd || self.wasm_tail_call, "--wasm-feature"),
            (self.allocator != llvm::Allocator::System, "--allocator"),
            (self.cet_compat.is_some(), "--cet-compat"),
            (self.cf_guard.is_some(), "--cf-guard"),
        ] {
            if set {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    format!(
                        "{option} is not valid for bindings output; pass it when building the .wasm"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The options of `--emit shared` (E13 Phase 2, W05, W35): a native library that hosts load at run time.
    fn validate_shared(self) -> Result<(), Diagnostic> {
        if self.target != Target::Native {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "'--emit shared' requires '--target native'",
            ));
        }
        if self.allocator == llvm::Allocator::Host {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--allocator host cannot be combined with --emit shared: a shared library resolves its symbols when it is linked; link the object into the host that defines tsuzuri_host_alloc, tsuzuri_host_free, and tsuzuri_host_realloc",
            ));
        }
        Ok(())
    }

    /// The options of `--emit bitcode` (PR08): bitcode that a host's LTO link reads, from a native
    /// target or from wasm32. The other options of an object apply to it unchanged.
    fn validate_bitcode(self) -> Result<(), Diagnostic> {
        if !matches!(self.target, Target::Native | Target::Wasm32) {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "'--emit bitcode' requires '--target native' or '--target wasm32'; wasm64 bitcode is not supported",
            ));
        }
        if self.target == Target::Native && self.platform().windows() {
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally",
            ));
        }
        Ok(())
    }

    /// The options of a named native target (`--target TRIPLE`): what its operating system and
    /// the tools of the machine the compiler runs on can produce.
    fn validate_triple(self, triple: Triple) -> Result<(), Diagnostic> {
        let name = triple.name();
        if self.target != Target::Native {
            return Err(driver_error_of(
                DiagnosticKind::OptionInvalidValue,
                format!("--target {name} names a native target, not WebAssembly"),
            ));
        }
        // A sysroot that the target cannot read is refused when the build starts, not only at a link.
        sdk_args(self.platform())?;
        // The debug information of these outputs comes from a tool that only its own kind of host has.
        let platform = self.platform();
        if self.debug_info {
            let (needed, tool) = if platform.mach_o()
                && !cfg!(target_os = "macos")
                && matches!(self.emit, Emit::Executable | Emit::Shared)
            {
                ("macOS", "its dSYM comes from dsymutil")
            } else if platform.msvc()
                && !cfg!(windows)
                && matches!(self.emit, Emit::Executable | Emit::Shared)
            {
                ("Windows", "its PDB comes from the MSVC linker")
            } else {
                return Ok(());
            };
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                format!("--debug-info for {name} needs a {needed} host: {tool}"),
            ));
        }
        Ok(())
    }

    /// The combinations of `--allocator` and `--freestanding` (F13): the target first, then the output.
    fn validate_allocator(self) -> Result<(), Diagnostic> {
        if self.allocator == llvm::Allocator::Host && self.wasm_threads {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--allocator host cannot be combined with --wasm-feature threads; WASM threads keep their locked internal allocator",
            ));
        }
        if self.allocator == llvm::Allocator::Host
            && (self.emit.is_kernel() || self.emit == Emit::Executable)
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--allocator host requires object, LLVM IR, header, or WebAssembly output; link the object into a host that defines tsuzuri_host_alloc, tsuzuri_host_free, and tsuzuri_host_realloc",
            ));
        }
        if self.allocator == llvm::Allocator::Counting && self.emit.is_kernel() {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--allocator counting requires executable, object, shared library, LLVM IR, header, or WebAssembly output",
            ));
        }
        if self.allocator != llvm::Allocator::System && self.trap_return {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "--trap-mode return keeps its own tracked allocator; remove --allocator",
            ));
        }
        if self.allocator == llvm::Allocator::Small && self.target != Target::Native {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--allocator small requires a native target; WebAssembly modules keep their own heap",
            ));
        }
        if self.allocator == llvm::Allocator::Small && self.emit.is_kernel() {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                "--allocator small requires executable, object, shared library, LLVM IR, or header output",
            ));
        }
        if self.freestanding {
            if self.target != Target::Native {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--freestanding requires a native target",
                ));
            }
            if !matches!(self.emit, Emit::Object | Emit::Llvm | Emit::Header) {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--freestanding requires object, LLVM IR, or header output",
                ));
            }
            if self.allocator != llvm::Allocator::Host {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresOption,
                    "--freestanding requires --allocator host: without the C library the host provides the heap",
                ));
            }
            if self.trap_info || self.debug_output {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--freestanding cannot be combined with --trap-info or --debug-output: they write through the C library",
                ));
            }
        }
        Ok(())
    }

    /// Fills options the command line left unset from the root manifest's
    /// `[wasm]`, for the outputs where each option applies.
    pub fn with_manifest_wasm(mut self, wasm: crate::package::WasmSettings) -> Self {
        if self.target.is_wasm()
            && matches!(
                self.emit,
                Emit::Object | Emit::Llvm | Emit::Wasm | Emit::Bitcode
            )
        {
            self.wasm_max_memory = self.wasm_max_memory.or(wasm.max_memory);
        }
        if self.target.is_wasm() && self.emit == Emit::Wasm {
            self.wasm_stack_size = self.wasm_stack_size.or(wasm.stack_size);
        }
        self
    }

    /// Fills options the command line left unset from the root manifest's
    /// `[windows]`, for Windows native executable builds and runs (W09).
    pub fn with_manifest_windows(mut self, windows: &crate::package::WindowsSettings) -> Self {
        if self.target == Target::Native
            && self.emit == Emit::Executable
            && self.platform().windows()
        {
            self.subsystem = self.subsystem.or(windows.subsystem);
        }
        self
    }

    /// Fills `macos_min_version` from the root manifest's `[macos]` when building for a Mach-O target (M17).
    pub fn with_manifest_macos(mut self, macos: &crate::package::MacosSettings) -> Self {
        if self.target == Target::Native && self.platform().mach_o() {
            self.macos_min_version = self
                .macos_min_version
                .or(macos.min_version.map(|(ver, _)| ver));
        }
        self
    }

    pub fn output_path(self, input: &Path) -> PathBuf {
        let platform = self.platform();
        input.with_extension(match self.emit {
            Emit::Executable => platform.executable_extension(),
            Emit::Object => platform.object_extension(),
            Emit::Llvm => "ll",
            Emit::Header => "h",
            Emit::Wasm => "wasm",
            Emit::Wgsl | Emit::WgslRelaxed => "wgsl",
            Emit::Spirv | Emit::SpirvRelaxed => "spv",
            Emit::Shared => platform.shared_extension(),
            Emit::Bitcode => "bc",
            Emit::BindingsJs => "mjs",
            Emit::BindingsCs => "cs",
            Emit::BindingsPy => "py",
            Emit::BindingsCpp => "hpp",
            Emit::BindingsSwift => "swift",
            Emit::App => "app",
        })
    }

    /// The options of the executable inside the bundle of `--emit app` (M15): the same options with
    /// `--emit exe`, so that the executable shares its cache entry with that build. Other options are
    /// returned as they are.
    pub fn bundle_executable(self) -> Self {
        if self.emit == Emit::App {
            Self {
                emit: Emit::Executable,
                ..self
            }
        } else {
            self
        }
    }

    /// The host and the target of `--emit app` (M15): the bundle is signed with `codesign`, which only
    /// macOS has, and it holds a Mach-O executable. `macos_host` is whether the compiler runs on macOS.
    pub fn validate_app(self, macos_host: bool) -> Result<(), Diagnostic> {
        if !macos_host {
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                "'--emit app' needs a macOS host: the bundle is signed with codesign",
            ));
        }
        if self.target != Target::Native || !self.platform().mach_o() {
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                "'--emit app' builds a macOS application; build for aarch64-apple-darwin or remove it",
            ));
        }
        Ok(())
    }
}

/// The error for an output path that `--emit app` cannot use (M15): the bundle is a directory `Name.app`,
/// and `Name` names its executable (`Contents/MacOS/Name` and `CFBundleExecutable`).
pub fn app_output_error(emit: Emit, output: &Path) -> Option<Diagnostic> {
    if emit != Emit::App || app_executable_name(output).is_some() {
        return None;
    }
    Some(driver_error_of(
        DiagnosticKind::OutputExtensionInvalid,
        "app output must end with '.app'; its file name, without the extension, names the executable",
    ))
}

/// `Name` of a bundle path `…/Name.app`.
pub fn app_executable_name(output: &Path) -> Option<&str> {
    let stem = output.file_stem().and_then(OsStr::to_str)?;
    (output.extension() == Some(OsStr::new("app")) && !stem.is_empty()).then_some(stem)
}

/// The error for an output path that bindings cannot use. The JavaScript module must be a `.mjs`
/// file, because TypeScript reads the declarations of `<name>.mjs` only from `<name>.d.mts`; the
/// others keep the extension of their language, and their file stem names the library.
pub fn bindings_output_error(emit: Emit, output: &Path) -> Option<Diagnostic> {
    let (_, extension) = emit.bindings()?;
    let stem = output.file_stem().and_then(OsStr::to_str);
    if output.extension() == Some(OsStr::new(extension))
        && stem.is_some_and(|stem| !stem.is_empty())
    {
        return None;
    }
    Some(driver_error_of(
        DiagnosticKind::OutputExtensionInvalid,
        if emit == Emit::BindingsJs {
            "bindings output must end with '.mjs'; declarations are written next to it as '<name>.d.mts'".to_owned()
        } else {
            format!(
                "bindings output must end with '.{extension}'; its file name, without the extension, names the shared library"
            )
        },
    ))
}

/// The TypeScript declarations next to the JavaScript bindings `output`: `<name>.d.mts`.
pub fn bindings_sidecar_path(output: &Path) -> PathBuf {
    output.with_extension("d.mts")
}

/// W05: the error for an output path that a Windows shared library cannot use. Its import library
/// is written next to it as `<stem>.lib`, and the native bindings look for `<stem>.dll`.
pub fn shared_output_error(options: BuildOptions, output: &Path) -> Option<Diagnostic> {
    if options.emit != Emit::Shared
        || options.target != Target::Native
        || !options.platform().windows()
    {
        return None;
    }
    let stem = output.file_stem().and_then(OsStr::to_str);
    let is_dll = output
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
    if is_dll && stem.is_some_and(|stem| !stem.is_empty()) {
        return None;
    }
    Some(driver_error_of(
        DiagnosticKind::OutputExtensionInvalid,
        "a Windows shared library must end with '.dll'; its import library is written next to it as '<stem>.lib'",
    ))
}

/// Stacks wrap below address 0, which is always out of bounds on wasm64 and on
/// single-threaded wasm32 up to 2 GiB; only other builds need entry checks.
pub(crate) fn wasm_stack_checks(target: Target, threads: bool, max_memory: u64) -> bool {
    target == Target::Wasm32 && (threads || max_memory > 1 << 31)
}

/// Returns the effective (maximum memory, stack size) in bytes.
pub fn wasm_memory_limits(
    target: Target,
    max: Option<u64>,
    stack: Option<u64>,
) -> Result<(u64, u64), Diagnostic> {
    let stack = stack.unwrap_or(DEFAULT_WASM_STACK_SIZE);
    let max = max.unwrap_or(DEFAULT_WASM_MAX_MEMORY);
    if stack % 16 != 0 || stack < 65536 {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "--wasm-stack-size must be a multiple of 16 bytes and at least 64 KiB",
        ));
    }
    let (ceiling, message) = if target == Target::Wasm64 {
        (
            MAX_WASM64_MEMORY,
            "--wasm-max-memory must be a multiple of 64 KiB and at most 16 GiB on wasm64",
        )
    } else {
        (
            MAX_WASM32_MEMORY,
            "--wasm-max-memory must be a multiple of 64 KiB and at most 4 GiB - 64 KiB on wasm32",
        )
    };
    if max % 65536 != 0 || max > ceiling {
        return Err(driver_error_of(DiagnosticKind::OptionInvalidValue, message));
    }
    if max < stack.saturating_add(65536) {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "--wasm-max-memory must be at least the stack size plus 64 KiB; raise the memory limit or lower --wasm-stack-size",
        ));
    }
    Ok((max, stack))
}

/// Explicit memory options can make static data exceed the limit at link time.
fn wasm_link_hint(hint: &str, max: Option<u64>, stack: Option<u64>) -> String {
    if max.is_some() || stack.is_some() {
        format!(
            "{hint}; if the memory limit is too small, raise --wasm-max-memory or lower --wasm-stack-size"
        )
    } else {
        hint.to_owned()
    }
}

fn native_cpu_flag(architecture: &str) -> Result<&'static str, Diagnostic> {
    match architecture {
        "x86" | "x86_64" => Ok("-march=native"),
        "arm" | "aarch64" => Ok("-mcpu=native"),
        _ => Err(driver_error_of(
            DiagnosticKind::OptionUnsupportedPlatform,
            format!("'--cpu native' is not supported on {architecture}; use '--cpu generic'"),
        )),
    }
}

/// The CPU features that the f16 lowering reads (D10). A `--cpu native` build runs on the machine
/// that runs the compiler, so only such a build may use [`CpuFeatures::detect`]; a build for
/// another machine passes `CpuFeatures::default()`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CpuFeatures {
    /// x86-64 F16C: `vcvtph2ps` and `vcvtps2ph` convert between binary16 and binary32.
    pub f16c: bool,
    /// x86-64 AVX512-FP16: binary16 arithmetic and conversions in single instructions.
    pub avx512fp16: bool,
    /// x86-64 FMA3: `vfmadd*` computes single-rounding `Math.fma` on `f32` and `f64` (NC13 Phase 1).
    pub fma: bool,
    /// AArch64 FEAT_FP16: binary16 arithmetic in single instructions.
    pub fp16: bool,
}

impl CpuFeatures {
    /// What the CPU that runs the compiler reports.
    #[cfg(target_arch = "x86_64")]
    pub(crate) fn detect() -> Self {
        Self {
            f16c: std::arch::is_x86_feature_detected!("f16c"),
            avx512fp16: std::arch::is_x86_feature_detected!("avx512fp16"),
            fma: std::arch::is_x86_feature_detected!("fma"),
            fp16: false,
        }
    }

    #[cfg(target_arch = "aarch64")]
    pub(crate) fn detect() -> Self {
        Self {
            fma: true,
            fp16: std::arch::is_aarch64_feature_detected!("fp16"),
            ..Self::default()
        }
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub(crate) fn detect() -> Self {
        Self::default()
    }
}

/// Whether an AArch64 target without a guaranteed FEAT_FP16 computes f16 as `half` too (D10).
/// There LLVM lowers each `half` operation to conversions to binary32, one binary32 operation,
/// and a conversion back, which are base Armv8-A instructions and round once. `false` keeps the
/// `half` path to macOS, whose CPUs all have FEAT_FP16, and to a `--cpu native` build on a host
/// that reports it.
const AARCH64_HALF_WITHOUT_FP16: bool = true;

/// How a native build computes f16 (D10), from the machine its code runs on: the operating system
/// and architecture in the spelling of `std::env::consts`, and the CPU features, which count only
/// for `--cpu native` (the machine running the compiler). Without a capability the build falls
/// back to `Soft`, the bundled integer runtime, which every target has:
///
/// | Target | `--cpu generic` | `--cpu native` |
/// | --- | --- | --- |
/// | WASM | `Soft` | n/a |
/// | AArch64 | `Hardware` (see [`AARCH64_HALF_WITHOUT_FP16`]) | `Hardware` |
/// | x86-64 | `Soft` (F16C is not in the baseline) | `Hardware` with AVX512-FP16, `Conversions` with F16C, else `Soft` |
/// | other | `Soft` | `Soft` |
pub(crate) fn f16_path(
    wasm: bool,
    os: &str,
    arch: &str,
    cpu: Cpu,
    host: CpuFeatures,
) -> llvm::F16Path {
    f16_path_with(AARCH64_HALF_WITHOUT_FP16, wasm, os, arch, cpu, host)
}

/// [`f16_path`] with the setting of [`AARCH64_HALF_WITHOUT_FP16`] as a parameter, so that a test
/// covers both.
fn f16_path_with(
    aarch64_without_fp16: bool,
    wasm: bool,
    os: &str,
    arch: &str,
    cpu: Cpu,
    host: CpuFeatures,
) -> llvm::F16Path {
    use llvm::F16Path::{Conversions, Hardware, Soft};
    if wasm {
        return Soft;
    }
    let native = cpu == Cpu::Native;
    match arch {
        "aarch64" if aarch64_without_fp16 || os == "macos" || (native && host.fp16) => Hardware,
        "x86_64" if native && host.avx512fp16 => Hardware,
        "x86_64" if native && host.f16c => Conversions,
        _ => Soft,
    }
}

/// [`f16_path`] for a build for `platform`. The CPU features are the ones of the machine that runs
/// the compiler, which a build for another machine cannot use.
pub(crate) fn platform_f16_path(platform: Platform, target: Target, cpu: Cpu) -> llvm::F16Path {
    f16_path(
        target.is_wasm(),
        platform.os_name(),
        platform.arch_name(),
        cpu,
        if platform.cross() {
            CpuFeatures::default()
        } else {
            CpuFeatures::detect()
        },
    )
}

/// [`platform_f16_path`] for a build by `backend`. The fast backend has no `half`: it computes f16
/// with the bit-exact integer routines of the runtime (`Soft`), whatever the machine could do. Every
/// emission of IR that the backend translates takes its path from here (the build, and the runners of
/// `test`), so that none of them hands it a `half` operation (PB05).
pub(crate) fn f16_path_for(
    backend: Backend,
    platform: Platform,
    target: Target,
    cpu: Cpu,
) -> llvm::F16Path {
    if backend == Backend::Fast {
        llvm::F16Path::Soft
    } else {
        platform_f16_path(platform, target, cpu)
    }
}

/// Whether a build emits `@llvm.fma` directly for `Math.fma` (`f32`/`f64`) without `@cpu`
/// multiversioning (NC13 Phase 1): always on AArch64, and on x86-64 `--cpu native` with LLVM
/// when the host CPU reports FMA3.
pub(crate) fn fma_with(wasm: bool, arch: &str, cpu: Cpu, host: CpuFeatures) -> bool {
    if wasm {
        return false;
    }
    match arch {
        "aarch64" => true,
        "x86_64" => cpu == Cpu::Native && host.fma,
        _ => false,
    }
}

pub(crate) fn fma_for(backend: Backend, platform: Platform, target: Target, cpu: Cpu) -> bool {
    if backend == Backend::Fast && platform.arch_name() == "x86_64" {
        return false;
    }
    let host = if platform.cross() {
        CpuFeatures::default()
    } else {
        CpuFeatures::detect()
    };
    fma_with(target.is_wasm(), platform.arch_name(), cpu, host)
}

/// The Clang options that give `path` its instructions in a `--cpu native` build. `-march=native`
/// lets Clang detect the CPU itself, and these make it use the instructions that the compiler
/// detected, so a `half` operation never becomes a libcall (`__extendhfsf2`, `__truncsfhf2`,
/// `__truncdfhf2`) because the two detections differ. AArch64 needs none: `half` lowers to base
/// instructions there.
fn f16_cpu_flags(arch: &str, path: llvm::F16Path) -> &'static [&'static str] {
    match (arch, path) {
        ("x86_64", llvm::F16Path::Hardware) => &["-mavx512fp16", "-mf16c"],
        ("x86_64", llvm::F16Path::Conversions) => &["-mf16c"],
        _ => &[],
    }
}

/// The Clang options of the IR of a `--cpu native` build: the CPU, its f16 path, and FMA3.
fn native_ir_cpu_args(
    arch: &str,
    f16: llvm::F16Path,
    fma: bool,
) -> Result<Vec<&'static str>, Diagnostic> {
    let mut args = vec![native_cpu_flag(arch)?];
    args.extend_from_slice(f16_cpu_flags(arch, f16));
    if arch == "x86_64" && fma {
        args.push("-mfma");
    }
    Ok(args)
}

/// The feature macros of src/runtime/tzroutine.c (and os.c), for the head of a runtime unit that
/// holds the scheduler.
const TZROUTINE_FEATURES: &str = "#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)\n#define _DARWIN_C_SOURCE\n#endif\n#if defined(__linux__) && !defined(_GNU_SOURCE)\n#define _GNU_SOURCE\n#endif\n";

/// The tzroutine runtime built for `--wasm-feature jspi` (TZ09, `TZR_JSPI`), with its WebAssembly
/// half inlined: the temporary directory has no `tzroutine-jspi.h` for a quoted include.
pub(crate) fn tzroutine_jspi_source() -> String {
    include_str!("runtime/tzroutine.c").replacen(
        "#include \"tzroutine-jspi.h\"",
        include_str!("runtime/tzroutine-jspi.h"),
        1,
    )
}

/// The operating-system runtime (E08, W11) with its Win32 half and shared argument splitter
/// inlined for a Windows target: the temporary directory has no `os-windows.h` or
/// `arguments-split.h` for quoted includes.
pub(crate) fn os_runtime_source_for(platform: Platform) -> String {
    let source = include_str!("runtime/os.c");
    if platform.windows() {
        source
            .replacen(
                "#include \"os-windows.h\"",
                include_str!("runtime/os-windows.h"),
                1,
            )
            .replacen(
                "#include \"arguments-split.h\"",
                include_str!("runtime/arguments-split.h"),
                1,
            )
    } else {
        source.to_owned()
    }
}

/// The command-line argument reader with `arguments-split.h` inlined for a Windows target.
pub(crate) fn arguments_runtime_source_for(platform: Platform) -> String {
    let source = include_str!("runtime/arguments.c");
    if platform.windows() {
        source.replacen(
            "#include \"arguments-split.h\"",
            include_str!("runtime/arguments-split.h"),
            1,
        )
    } else {
        source.to_owned()
    }
}

/// The main-thread runtime of `MainThread` (M09), which only an Apple target has.
pub(crate) const MAIN_THREAD_RUNTIME: &str = include_str!("runtime/mainthread-darwin.c");
/// Why a native target that is not Apple's cannot build a program that uses `MainThread`.
const MAIN_THREAD_NATIVE_MESSAGE: &str =
    "MainThread is available only on macOS targets; build for aarch64-apple-darwin or on a Mac";
/// Why WebAssembly cannot build a program that uses `MainThread`.
const MAIN_THREAD_WASM_MESSAGE: &str =
    "MainThread is not available on WebAssembly; build for a macOS target";

/// The same two for a program whose only use of the runtime is the check of the calling thread at
/// an entry whose body uses a main-thread extern type (M09 Phase 2).
const MAIN_HANDLE_NATIVE_MESSAGE: &str = "an export, a callback, a test or a library entry that uses a main-thread extern type checks that the main thread calls it, which only macOS targets support; build for aarch64-apple-darwin or on a Mac, or keep the code that uses the type in 'main'";
const MAIN_HANDLE_WASM_MESSAGE: &str = "an export, a callback, a test or a library entry that uses a main-thread extern type checks that the main thread calls it, which WebAssembly does not support; build for a macOS target, or keep the code that uses the type in 'main'";

/// Why the IR `text`, which names the main-thread runtime, does not build for another native
/// target and for WebAssembly: it posts with `MainThread`, or it only checks its entries.
pub(crate) fn main_thread_messages(text: &str) -> (&'static str, &'static str) {
    if text.contains("@tz.main_thread.check(") && !text.contains("@tsuzuri_mainthread_post(") {
        (MAIN_HANDLE_NATIVE_MESSAGE, MAIN_HANDLE_WASM_MESSAGE)
    } else {
        (MAIN_THREAD_NATIVE_MESSAGE, MAIN_THREAD_WASM_MESSAGE)
    }
}

/// The tzroutine runtime (TZ01) with its Win32 half inlined for a Windows target: Clang cannot
/// resolve quoted includes next to verbatim (`\\?\`) source paths, and canonical temporary paths are
/// verbatim. A Windows target needs it on any host: the temporary directory has no
/// `tzroutine-windows.h` for a quoted include.
pub(crate) fn tzroutine_runtime_source_for(platform: Platform) -> String {
    let source = include_str!("runtime/tzroutine.c");
    if platform.windows() {
        source.replacen(
            "#include \"tzroutine-windows.h\"",
            include_str!("runtime/tzroutine-windows.h"),
            1,
        )
    } else {
        source.to_owned()
    }
}

fn native_compile_args(windows: bool, architecture: &str) -> &'static [&'static str] {
    if windows {
        if architecture == "aarch64" {
            &["--target=aarch64-pc-windows-msvc"]
        } else {
            &["--target=x86_64-pc-windows-msvc"]
        }
    } else {
        &["-fPIC"]
    }
}

/// Resolved macOS deployment version choice for one native build (M17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacosChoice {
    None,
    Explicit(crate::target::MacosVersion),
    FromEnvironment(Option<crate::target::MacosVersion>),
    Default,
}

pub fn effective_macos_version(
    platform: Platform,
    min_version: Option<crate::target::MacosVersion>,
) -> Result<MacosChoice, Diagnostic> {
    let env_val = env::var_os("MACOSX_DEPLOYMENT_TARGET");
    effective_macos_version_with(platform, min_version, env_val.as_deref())
}

pub fn effective_macos_version_with(
    platform: Platform,
    min_version: Option<crate::target::MacosVersion>,
    env_target: Option<&OsStr>,
) -> Result<MacosChoice, Diagnostic> {
    if !platform.mach_o() {
        return Ok(MacosChoice::None);
    }
    if let Some(ver) = min_version {
        return Ok(MacosChoice::Explicit(ver));
    }
    if let Some(raw) = env_target.filter(|v| !v.is_empty()) {
        if platform.triple().is_some() {
            let parsed = raw.to_str().and_then(crate::target::MacosVersion::parse);
            let Some(ver) = parsed else {
                return Err(driver_error_of(
                    DiagnosticKind::InvalidMacosDeploymentTarget,
                    format!(
                        "MACOSX_DEPLOYMENT_TARGET='{}' must be a macOS version 12.0 or later for --target aarch64-apple-darwin",
                        raw.to_string_lossy()
                    ),
                ));
            };
            return Ok(MacosChoice::FromEnvironment(Some(ver)));
        }
        return Ok(MacosChoice::FromEnvironment(None));
    }
    Ok(MacosChoice::Default)
}

/// The Clang arguments of every run that is for `platform`, and of the IR compile in them.
/// Without a named target they are the arguments of the machine the compiler runs on; a named
/// target also passes its Clang target, even when it is the host's own, so that the output does not
/// depend on the defaults of the Clang that is found (the deployment target of an Apple SDK).
fn compile_args(platform: Platform, macos: MacosChoice) -> Vec<OsString> {
    let Some(triple) = platform.triple() else {
        let mut arguments: Vec<OsString> =
            native_compile_args(platform.windows(), platform.arch_name())
                .iter()
                .map(OsString::from)
                .collect();
        arguments.extend(target_args(platform, macos));
        return arguments;
    };
    let mut arguments = target_args(platform, macos);
    arguments.extend(triple.clang_arguments().iter().map(OsString::from));
    // Clang rejects position-independent code for the Windows targets.
    if !platform.windows() {
        arguments.push("-fPIC".into());
    }
    arguments
}

/// The Clang arguments that choose the WebAssembly target and its features for the body of a module or of a unit of
/// IR, shared by the compile of one module and of the units (a feature that is added here reaches both). The runtime
/// objects are compiled with arguments of their own (and prebuilt ones are matched by exactly those), so a feature
/// that only the IR of the program needs, as `musttail` needs tail calls, stays out of them.
fn wasm_target_args(options: &BuildOptions) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec![
        if options.target == Target::Wasm64 {
            "--target=wasm64-unknown-unknown"
        } else {
            "--target=wasm32-unknown-unknown"
        }
        .into(),
        "-mbulk-memory".into(),
    ];
    if options.wasm_threads {
        arguments.push("-matomics".into());
    }
    arguments.push(
        if options.wasm_simd {
            "-msimd128"
        } else {
            "-mno-simd128"
        }
        .into(),
    );
    // The default is explicit, so that a Clang whose generic WebAssembly CPU has the feature still makes the same
    // code (PM09). The runtime objects have no `musttail` and link with either.
    arguments.push(
        if options.wasm_tail_call {
            "-mtail-call"
        } else {
            "-mno-tail-call"
        }
        .into(),
    );
    arguments
}

/// The Clang target or minimum macOS deployment flag of `platform`: a link that is not a compile passes it too.
fn target_args(platform: Platform, macos: MacosChoice) -> Vec<OsString> {
    if let Some(triple) = platform.triple() {
        let target = if triple == Triple::Aarch64AppleDarwin {
            let ver = match macos {
                MacosChoice::Explicit(v) | MacosChoice::FromEnvironment(Some(v)) => v,
                _ => crate::target::MacosVersion::DEFAULT,
            };
            ver.clang_triple()
        } else {
            triple.clang_target().to_owned()
        };
        return vec![format!("--target={target}").into()];
    }
    if platform.mach_o() {
        match macos {
            MacosChoice::Explicit(v) => vec![format!("-mmacosx-version-min={v}").into()],
            MacosChoice::Default => {
                vec![
                    format!(
                        "-mmacosx-version-min={}",
                        crate::target::MacosVersion::DEFAULT
                    )
                    .into(),
                ]
            }
            MacosChoice::FromEnvironment(_) | MacosChoice::None => Vec::new(),
        }
    } else {
        Vec::new()
    }
}

/// The environment variable that names the sysroot of a named target: its C headers and libraries.
pub const SYSROOT_VARIABLE: &str = "TSUZURI_SYSROOT";
/// The Binaryen `wasm-opt` that `--wasm-opt` runs (PM08): the variable, then a distribution, then `PATH`.
pub(crate) const WASM_OPT_VARIABLE: &str = "TSUZURI_WASM_OPT";

/// The Clang arguments of the runs that read the headers and libraries of a named target: the
/// runtime's C compile and the link. A build for the machine the compiler runs on does not use
/// `TSUZURI_SYSROOT`.
fn sdk_args(platform: Platform) -> Result<Vec<OsString>, Diagnostic> {
    sdk_args_for(
        platform,
        env::var_os(SYSROOT_VARIABLE).filter(|value| !value.is_empty()),
    )
}

/// [`sdk_args`] with the value of `TSUZURI_SYSROOT`, if it is set to something.
fn sdk_args_for(
    platform: Platform,
    sysroot: Option<OsString>,
) -> Result<Vec<OsString>, Diagnostic> {
    let Some(triple) = platform.triple() else {
        return Ok(Vec::new());
    };
    let mut arguments = Vec::new();
    if platform.mach_o() {
        // Without an SDK for the target, Apple's Clang falls back to the macOS one with a warning
        // and links the wrong system library.
        arguments.push("-Werror=incompatible-sysroot".into());
        if let Some(sysroot) = sysroot {
            arguments.extend(["-isysroot".into(), sysroot]);
        }
    } else if let Some(sysroot) = sysroot {
        if triple.is_msvc() {
            return Err(driver_error_of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!(
                    "{SYSROOT_VARIABLE} does not apply to {}: the MSVC linker reads the Windows SDK and CRT from the INCLUDE and LIB environment variables",
                    triple.name(),
                ),
            ));
        }
        let mut argument = OsString::from("--sysroot=");
        argument.push(sysroot);
        arguments.push(argument);
    }
    Ok(arguments)
}

/// Makes Clang link with LLD where the linker of the machine that the compiler runs on cannot write
/// the target's format: ld64 links only Apple targets, and the others need an ELF or COFF linker.
fn link_args(platform: Platform) -> Vec<OsString> {
    if platform.cross() && !(platform.mach_o() && cfg!(target_os = "macos")) {
        vec!["-fuse-ld=lld".into()]
    } else {
        Vec::new()
    }
}

/// The variable that chooses the linker of a native executable or shared library (PB03 D6).
pub(crate) const LINKER_VARIABLE: &str = "TSUZURI_LINKER";

/// The arguments of the final link of a native executable or shared library: those of `link_args`, and LLD
/// when `TSUZURI_LINKER=lld` asks for it. A relocatable `-r` link keeps `link_args`: `ld64.lld` cannot do it.
fn final_link_args(platform: Platform) -> Result<Vec<OsString>, Diagnostic> {
    final_link_args_for(platform, env::var_os(LINKER_VARIABLE).as_deref())
}

/// [`final_link_args`] for the value of `TSUZURI_LINKER`: unset, empty or `default` leave the choice to Clang.
/// The bundled launcher links with LLD whatever it is told, so `lld` changes nothing there.
fn final_link_args_for(
    platform: Platform,
    linker: Option<&OsStr>,
) -> Result<Vec<OsString>, Diagnostic> {
    let mut arguments = link_args(platform);
    match linker.and_then(OsStr::to_str) {
        None if linker.is_some() => {
            return Err(driver_error_of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!("{LINKER_VARIABLE} must be 'default' or 'lld'"),
            ));
        }
        None | Some("" | "default") => {}
        Some("lld") if platform.windows() => {
            return Err(driver_error_of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!("{LINKER_VARIABLE}=lld is not supported for Windows targets; unset it"),
            ));
        }
        Some("lld") => {
            let lld = OsString::from("-fuse-ld=lld");
            if !arguments.contains(&lld) {
                arguments.push(lld);
            }
        }
        Some(other) => {
            return Err(driver_error_of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!("{LINKER_VARIABLE} must be 'default' or 'lld', not '{other}'"),
            ));
        }
    }
    Ok(arguments)
}

/// `TSUZURI_LINKER=lld` with `-Os` or `-Oz` on a Mach-O target: the final link shares the compile's Clang run, and
/// Apple's Clang hands the size level to `ld64.lld`, which rejects it, so the combination fails before any work.
fn check_linker_with_optimization(
    platform: Platform,
    linker: Option<&OsStr>,
    optimization: OptLevel,
) -> Result<(), Diagnostic> {
    if platform.mach_o()
        && matches!(optimization, OptLevel::Os | OptLevel::Oz)
        && linker.is_some_and(|value| value == "lld")
    {
        return Err(driver_error_of(
            DiagnosticKind::EnvironmentSettingInvalid,
            format!(
                "{LINKER_VARIABLE}=lld cannot be combined with {} for a Mach-O target (Clang passes the size level to ld64.lld, which rejects it); use -O2 or unset {LINKER_VARIABLE}",
                optimization.flag()
            ),
        ));
    }
    Ok(())
}

/// What a failing final link tells the user: `hint`, and that LLD is needed when `TSUZURI_LINKER=lld` asked for it.
fn linker_hint(hint: String) -> String {
    if env::var_os(LINKER_VARIABLE).is_some_and(|value| value == "lld") {
        format!(
            "{hint}; {LINKER_VARIABLE}=lld needs LLD (ld.lld on Linux, ld64.lld on macOS) next to Clang or on PATH, or unset it"
        )
    } else {
        hint
    }
}

/// The Clang arguments of the runs that read no SDK: the compile of IR to an object, and the
/// relocatable link of objects. Apple's Clang would still look for an SDK and warn that the one it
/// found, the macOS one, is not the target's; there is nothing for that SDK to get wrong.
fn no_sdk_args(platform: Platform) -> Vec<OsString> {
    if platform.triple().is_some() && platform.mach_o() {
        vec!["-Wno-incompatible-sysroot".into()]
    } else {
        Vec::new()
    }
}

/// Why a Clang run for a named target failed, where it could be missing the target's tools.
fn cross_hint(platform: Platform, hint: &str) -> String {
    let Some(triple) = platform.triple().filter(|_| platform.cross()) else {
        return hint.to_owned();
    };
    let name = triple.name();
    let needs = if platform.mach_o() {
        format!("the SDK for {name}: set {SYSROOT_VARIABLE} to it")
    } else if triple.is_msvc() {
        "the Windows SDK and CRT: set the INCLUDE and LIB environment variables to them, or build the MinGW target with the bundled toolchain".to_owned()
    } else {
        format!("a sysroot for {name}: use the bundled toolchain, or set {SYSROOT_VARIABLE} to one")
    };
    // LLD, only where `link_args` asks for it: Apple's own linker writes Mach-O on a Mac.
    let linker = if link_args(platform).is_empty() {
        " and"
    } else {
        ", LLD, and"
    };
    format!(
        "cross-compiling to {name} needs a Clang with the {} backend{linker} {needs}; {hint}",
        triple.arch_name()
    )
}

#[derive(Debug)]
pub struct SourceFile {
    /// A file path, or a virtual `std/Name.tz` path for std sources.
    pub path: PathBuf,
    pub relative_path: PathBuf,
    pub name: String,
    pub text: String,
    pub origin: ModuleOrigin,
    pub package: Option<crate::package::PackageId>,
    /// The namespace that `relative_path` is relative to: the root package's
    /// default namespace for its files, and empty for dependency files, whose
    /// relative paths start with their package namespace, and for std files.
    pub namespace: String,
    /// The edition that the text is read with: its package manifest's `edition`, and the latest
    /// for std and for sources without a manifest (G19). A manifest or lockfile entry carries
    /// the edition of the package it belongs to.
    pub edition: Edition,
}

#[derive(Debug)]
pub struct Project {
    pub sources: Vec<SourceFile>,
    pub manifests: Vec<SourceFile>,
    pub root: usize,
    /// The package whose manifest is in the root directory, `None` for a project without one.
    pub root_package: Option<crate::package::PackageId>,
    /// The root package's `[wasm]` section.
    pub wasm: crate::package::WasmSettings,
    /// The `[native]` link inputs of the root package and of the dependencies it marks `native = true`,
    /// each resolved against its package root.
    pub native: LinkInputs,
    /// The capabilities that the manifests allow each package (E15); `None` without a root manifest.
    pub capabilities: Option<crate::capabilities::Policy>,
    /// The root package's `[windows]` section (W09).
    pub windows: crate::package::WindowsSettings,
    /// The root package's `[macos]` section (M17).
    pub macos: crate::package::MacosSettings,
}

#[derive(Debug)]
pub struct SourceError {
    pub path: PathBuf,
    pub diagnostic: Diagnostic,
}

impl SourceError {
    pub(crate) fn new(path: &Path, diagnostic: Diagnostic) -> Self {
        Self {
            path: path.to_owned(),
            diagnostic,
        }
    }

    /// The text that the diagnostic's span is in, for its line and column: the file at `path`,
    /// read again, when the span covers anything (a manifest, a lockfile, or a source), and
    /// empty for a diagnostic without a position or a file that cannot be read.
    pub fn located_text(&self) -> String {
        if self.diagnostic.span.end == 0 {
            return String::new();
        }
        read_source_text(&self.path).unwrap_or_default()
    }
}

impl SourceFile {
    fn read(path: &Path, edition: Edition) -> Result<Self, SourceError> {
        let text = read_source(path).map_err(|error| SourceError::new(path, error))?;
        let name = path.file_stem().and_then(OsStr::to_str).ok_or_else(|| {
            SourceError::new(
                path,
                driver_error_of(
                    DiagnosticKind::InvalidModuleFilename,
                    "the module filename must be an ASCII identifier",
                ),
            )
        })?;
        Ok(Self {
            path: path.to_owned(),
            relative_path: path.file_name().map(PathBuf::from).unwrap_or_default(),
            name: name.to_owned(),
            text,
            origin: ModuleOrigin::User,
            package: None,
            namespace: String::new(),
            edition,
        })
    }
}

pub(crate) fn collect_sources(
    root: &Path,
    package_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, SourceError> {
    let mut pending = vec![(root.to_owned(), 0)];
    let mut directories = 0;
    let mut paths = Vec::new();
    while let Some((directory, depth)) = pending.pop() {
        directories += 1;
        if directories > 1024 || depth >= 16 {
            return Err(SourceError::new(
                &directory,
                driver_error_of(
                    DiagnosticKind::ModuleDiscoveryLimit,
                    "module discovery exceeds 1024 directories or 16 path segments",
                ),
            ));
        }
        for entry in fs::read_dir(&directory).map_err(|error| {
            SourceError::new(
                &directory,
                io_error("list module directory", &directory, error),
            )
        })? {
            let entry = entry.map_err(|error| {
                SourceError::new(
                    &directory,
                    io_error("list module directory", &directory, error),
                )
            })?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| {
                SourceError::new(&path, io_error("inspect module path", &path, error))
            })?;
            if kind.is_symlink() {
                let target = fs::metadata(&path);
                if source_kind(&path).is_some()
                    || target.as_ref().is_ok_and(|metadata| metadata.is_dir())
                    || target.is_err()
                {
                    return Err(SourceError::new(
                        &path,
                        driver_error_of(
                            DiagnosticKind::SymlinkNotFollowed,
                            "module discovery does not follow source or directory symbolic links",
                        ),
                    ));
                }
            } else if kind.is_dir() {
                // A knowledge graph's directory (G27) is generated output, never sources.
                let graph = fs::symlink_metadata(path.join(crate::kg::write::MARKER))
                    .is_ok_and(|metadata| metadata.is_file());
                if !package_roots.contains(&path) && !graph {
                    pending.push((path, depth + 1));
                }
            } else if source_kind(&path).is_some() {
                if !kind.is_file() {
                    return Err(SourceError::new(
                        &path,
                        driver_error_of(
                            DiagnosticKind::ModuleSourceNotRegularFile,
                            "module sources must be regular files",
                        ),
                    ));
                }
                paths.push(path);
                if paths.len() > 4096 {
                    return Err(SourceError::new(
                        root,
                        driver_error_of(
                            DiagnosticKind::ModuleDiscoveryLimit,
                            "module discovery exceeds 4096 source files",
                        ),
                    ));
                }
            }
        }
    }
    paths.sort_by_cached_key(|path| path.to_string_lossy().replace('\\', "/"));
    Ok(paths)
}

pub(crate) struct LoadedPackage {
    pub(crate) id: crate::package::PackageId,
    pub(crate) manifest: crate::package::Manifest,
    pub(crate) text: String,
    /// The content hash that `Tsuzuri.lock` records for a git or registry package.
    pub(crate) sha256: Option<String>,
    /// The selected version of a registry package.
    pub(crate) version: Option<crate::package::Version>,
    /// The packages that the manifest's dependencies resolved to: each entry's name and the
    /// dependency's root (E15). An entry that resolved to nothing is not here.
    pub(crate) dependency_roots: Vec<(String, PathBuf)>,
}

impl LoadedPackage {
    /// How diagnostics name a fetched package.
    fn kind(&self) -> &'static str {
        if self.version.is_some() {
            "registry dependency"
        } else {
            "git dependency"
        }
    }
}

/// A git or registry dependency of the package graph. `tsuzuri fetch` downloads
/// it; every other command finds it through `Tsuzuri.lock` in the package store.
pub(crate) struct PackageRequest<'a> {
    pub(crate) name: &'a str,
    /// A `Git` or `Registry` source.
    pub(crate) source: &'a crate::package::DependencySource,
    /// The name of the declaring package, and its url when it is a git package.
    pub(crate) parent: &'a str,
    pub(crate) parent_url: Option<&'a str>,
    /// The declaring manifest and the dependency's line in it.
    pub(crate) manifest: &'a Path,
    pub(crate) span: Span,
}

/// Where a git or registry dependency is: its package root, content hash, and
/// for a registry package the selected version.
pub(crate) struct Resolution {
    pub(crate) root: PathBuf,
    pub(crate) sha256: String,
    pub(crate) version: Option<crate::package::Version>,
}

/// Resolves a git or registry dependency. `None` leaves the dependency out of the
/// walk; `tsuzuri fetch` does that for registry dependencies until it has selected
/// their versions.
pub(crate) type PackageResolver<'a> =
    dyn FnMut(&PackageRequest<'_>) -> Result<Option<Resolution>, SourceError> + 'a;

/// The default namespace of a root folder without a manifest: a kebab-case
/// folder name in PascalCase as for package names, another valid namespace
/// as written, and otherwise the global namespace. A project without a manifest
/// is read with the latest edition.
fn folder_namespace(directory: &Path) -> String {
    let name = fs::canonicalize(directory)
        .ok()
        .and_then(|path| path.file_name().and_then(OsStr::to_str).map(str::to_owned))
        .unwrap_or_default();
    let valid = |namespace: &str| crate::package::valid_namespace(namespace, Edition::LATEST);
    crate::package::namespace(&name, Span::default())
        .ok()
        .filter(|namespace| valid(namespace))
        .or_else(|| valid(&name).then(|| name.replace("::", ".")))
        .unwrap_or_default()
}

/// How the graph walk reached a package.
#[derive(Clone)]
enum Origin {
    /// The root package or a path dependency.
    Local,
    Git {
        url: String,
        sha256: String,
    },
    Registry {
        version: crate::package::Version,
        sha256: String,
    },
}

/// Reads and parses the `Tsuzuri.toml` at `path`, which must be a regular file and not a
/// symbolic link. Returns its text and the manifest.
pub(crate) fn read_manifest(
    path: &Path,
) -> Result<(String, crate::package::Manifest), SourceError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        SourceError::new(path, io_error("inspect package manifest", path, error))
    })?;
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(SourceError::new(
            path,
            driver_error_of(
                DiagnosticKind::ManifestNotRegularFile,
                "package manifests must be regular files, not symbolic links",
            ),
        ));
    }
    let text = read_source_text(path).map_err(|error| SourceError::new(path, error))?;
    let manifest =
        crate::package::parse_manifest(&text, 0).map_err(|error| SourceError::new(path, error))?;
    Ok((text, manifest))
}

/// Walks the package graph of the manifest in `directory`. `resolve` turns each
/// git or registry dependency into a package root: `tsuzuri fetch` downloads it,
/// and the other commands look it up offline, so both share these rules.
pub(crate) fn load_packages(
    directory: &Path,
    resolve: &mut PackageResolver<'_>,
) -> Result<Vec<LoadedPackage>, SourceError> {
    use crate::package::DependencySource;
    use std::collections::{BTreeMap, BTreeSet};
    let manifest_path = directory.join("Tsuzuri.toml");
    match fs::symlink_metadata(&manifest_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(SourceError::new(
                &manifest_path,
                io_error("inspect manifest", &manifest_path, error),
            ));
        }
        Ok(_) => {}
    }
    let root = fs::canonicalize(directory).map_err(|error| {
        SourceError::new(
            directory,
            io_error("resolve package root", directory, error),
        )
    })?;
    // Each entry: the package root, the dependency that names it, whether the walk
    // leaves it, and how the walk reached it.
    let mut pending = vec![(root, None::<(String, PathBuf, Span)>, false, Origin::Local)];
    let mut active = BTreeSet::new();
    let mut loaded = BTreeMap::<PathBuf, LoadedPackage>::new();
    let mut namespaces = BTreeMap::new();
    // A package name has one source: paths (several roots may share a name if their
    // namespaces differ), one git url and rev, or the registry (one selected version).
    #[derive(PartialEq)]
    enum Source {
        Path,
        Git(String, String),
        Registry,
    }
    let mut sources = BTreeMap::<String, Source>::new();
    while let Some((root, expected, leaving, origin)) = pending.pop() {
        if leaving {
            active.remove(&root);
            continue;
        }
        let path = root.join("Tsuzuri.toml");
        if active.contains(&root) {
            return Err(SourceError::new(
                &path,
                driver_error_of(
                    DiagnosticKind::CyclicPackageDependency,
                    "cyclic package dependency",
                ),
            ));
        }
        if !loaded.contains_key(&root) {
            if loaded.len() >= 1024 || active.len() >= 128 {
                return Err(SourceError::new(
                    &path,
                    driver_error_of(
                        DiagnosticKind::PackageGraphLimit,
                        "package graph exceeds 1024 packages or depth 128",
                    ),
                ));
            }
            let (text, manifest) = read_manifest(&path)?;
            if manifest.namespace.split('.').next().is_some_and(|first| {
                first == crate::stdlib::NAMESPACE || crate::stdlib::is_reserved_module(first)
            }) {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::ReservedPackageNamespace,
                        "package namespace is reserved by the standard library",
                        manifest.spans.namespace,
                    ),
                ));
            }
            if namespaces
                .insert(manifest.namespace.clone(), root.clone())
                .is_some()
            {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::AmbiguousPackageRoot,
                        "package name or namespace resolves to multiple roots",
                        manifest.spans.namespace,
                    ),
                ));
            }
            if let Origin::Registry { version, .. } = &origin
                && manifest.version != version.to_string()
            {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::LockfileVersionMismatch,
                        format!(
                            "registry package '{}' declares version {} but Tsuzuri.lock records {version}; run tsuzuri fetch",
                            manifest.name, manifest.version
                        ),
                        manifest.spans.version,
                    ),
                ));
            }
            // The root package's name is taken by a path, so no fetched package may reuse it.
            if loaded.is_empty() {
                sources.insert(manifest.name.clone(), Source::Path);
            }
            active.insert(root.clone());
            pending.push((root.clone(), None, true, Origin::Local));
            let mut dependencies = Vec::new();
            let mut dependency_roots = Vec::new();
            for (name, dependency) in &manifest.dependencies {
                let source = match &dependency.source {
                    DependencySource::Path(_) => Source::Path,
                    DependencySource::Git { url, rev } => Source::Git(url.clone(), rev.clone()),
                    DependencySource::Registry(_) => Source::Registry,
                };
                let error = |kind: DiagnosticKind, message: String| {
                    SourceError::new(&path, Diagnostic::of(kind, message, dependency.span))
                };
                if sources
                    .get(name)
                    .is_some_and(|existing| *existing != source)
                {
                    return Err(error(
                        DiagnosticKind::ConflictingDependencySource,
                        format!(
                            "package '{name}' is required from different sources; a package name has one source: paths, one git url and rev, or registry versions"
                        ),
                    ));
                }
                sources.insert(name.clone(), source);
                let (dependency_root, dependency_origin) = match (&dependency.source, &origin) {
                    (
                        DependencySource::Path(_) | DependencySource::Git { .. },
                        Origin::Registry { .. },
                    ) => {
                        return Err(error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            "registry packages can depend only on registry packages; use a version requirement".to_owned(),
                        ));
                    }
                    (DependencySource::Path(_), Origin::Git { .. }) => {
                        return Err(error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            "git packages cannot have path dependencies; use a git dependency"
                                .to_owned(),
                        ));
                    }
                    (DependencySource::Path(relative), Origin::Local) => (
                        dependency_directory(&root, relative, &path, dependency.span)?,
                        Origin::Local,
                    ),
                    (DependencySource::Git { .. } | DependencySource::Registry(_), _) => {
                        let Some(resolution) = resolve(&PackageRequest {
                            name,
                            source: &dependency.source,
                            parent: &manifest.name,
                            parent_url: match &origin {
                                Origin::Git { url, .. } => Some(url.as_str()),
                                _ => None,
                            },
                            manifest: &path,
                            span: dependency.span,
                        })?
                        else {
                            continue;
                        };
                        let package_root = fs::canonicalize(&resolution.root).map_err(|error| {
                            SourceError::new(
                                &path,
                                io_error("resolve fetched package root", &resolution.root, error),
                            )
                        })?;
                        let dependency_origin = match (&dependency.source, resolution.version) {
                            (DependencySource::Git { url, .. }, _) => Origin::Git {
                                url: url.clone(),
                                sha256: resolution.sha256,
                            },
                            (_, version) => Origin::Registry {
                                version: version.expect("registry resolutions have a version"),
                                sha256: resolution.sha256,
                            },
                        };
                        (package_root, dependency_origin)
                    }
                };
                dependency_roots.push((name.clone(), dependency_root.clone()));
                dependencies.push((
                    dependency_root,
                    Some((name.clone(), path.clone(), dependency.span)),
                    false,
                    dependency_origin,
                ));
            }
            pending.extend(dependencies.into_iter().rev());
            let (sha256, version) = match origin {
                Origin::Local => (None, None),
                Origin::Git { sha256, .. } => (Some(sha256), None),
                Origin::Registry { version, sha256 } => (Some(sha256), Some(version)),
            };
            loaded.insert(
                root.clone(),
                LoadedPackage {
                    id: crate::package::PackageId {
                        name: manifest.name.clone(),
                        root: root.clone(),
                    },
                    manifest,
                    text,
                    sha256,
                    version,
                    dependency_roots,
                },
            );
        }
        if let Some((name, path, span)) = expected
            && loaded[&root].manifest.name != name
        {
            return Err(SourceError::new(
                &path,
                Diagnostic::of(
                    DiagnosticKind::DependencyNameMismatch,
                    "dependency key must match the dependency package name",
                    span,
                ),
            ));
        }
    }
    let mut packages: Vec<_> = loaded.into_values().collect();
    packages.sort_by(|left, right| left.manifest.namespace.cmp(&right.manifest.namespace));
    Ok(packages)
}

/// The directory that a path dependency names, checked component by component so
/// that it never passes through a symbolic link.
fn dependency_directory(
    root: &Path,
    relative: &Path,
    manifest: &Path,
    span: Span,
) -> Result<PathBuf, SourceError> {
    let mut directory = root.to_owned();
    for component in relative.components() {
        match component {
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                directory.pop();
            }
            std::path::Component::Normal(part) => directory.push(part),
            _ => {
                return Err(SourceError::new(
                    manifest,
                    Diagnostic::of(
                        DiagnosticKind::DependencyPathNotRelative,
                        "dependency paths must be relative",
                        span,
                    ),
                ));
            }
        }
        let metadata = fs::symlink_metadata(&directory).map_err(|error| {
            let mut diagnostic = io_error("inspect dependency directory", &directory, error);
            diagnostic.span = span;
            SourceError::new(manifest, diagnostic)
        })?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(SourceError::new(
                manifest,
                Diagnostic::of(
                    DiagnosticKind::SymlinkNotFollowed,
                    "dependency paths must traverse real directories, not symbolic links",
                    span,
                ),
            ));
        }
    }
    Ok(directory)
}

/// The root package's `Tsuzuri.lock`.
pub(crate) struct Lockfile {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
    pub(crate) entries: std::collections::BTreeMap<String, crate::package::LockEntry>,
}

/// Reads and validates `Tsuzuri.lock` next to the manifest in `directory`, if both exist.
pub(crate) fn read_lockfile(directory: &Path) -> Result<Option<Lockfile>, SourceError> {
    if fs::symlink_metadata(directory.join("Tsuzuri.toml")).is_err() {
        return Ok(None);
    }
    let path = directory.join("Tsuzuri.lock");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(SourceError::new(
                &path,
                io_error("inspect lockfile", &path, error),
            ));
        }
    };
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(SourceError::new(
            &path,
            driver_error_of(
                DiagnosticKind::LockfileNotRegularFile,
                "Tsuzuri.lock must be a regular file, not a symbolic link or directory",
            ),
        ));
    }
    if metadata.len() > crate::package::MAX_PACKAGE_FILE_BYTES as u64 {
        return Err(SourceError::new(
            &path,
            driver_error_of(
                DiagnosticKind::LockfileTooLarge,
                "Tsuzuri.lock exceeds 1 MiB",
            ),
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|file| {
            file.take(crate::package::MAX_PACKAGE_FILE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| SourceError::new(&path, io_error("read lockfile", &path, error)))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        SourceError::new(
            &path,
            driver_error_of(DiagnosticKind::InvalidLockfile,
                "Tsuzuri.lock is not a valid lockfile (it is not UTF-8); restore it from version control or delete it and run tsuzuri fetch",
            ),
        )
    })?;
    let entries =
        crate::package::parse_lock(&text, 0).map_err(|error| SourceError::new(&path, error))?;
    Ok(Some(Lockfile {
        path,
        text,
        entries,
    }))
}

/// Finds a git or registry dependency in `Tsuzuri.lock` and the package store
/// without running git or touching the network.
fn offline_package(
    lock: Option<&Lockfile>,
    request: &PackageRequest<'_>,
) -> Result<Option<Resolution>, SourceError> {
    use crate::package::DependencySource;
    let error = |kind: DiagnosticKind, message: String| {
        SourceError::new(
            request.manifest,
            Diagnostic::of(kind, message, request.span),
        )
    };
    let lock = lock.ok_or_else(|| {
        error(DiagnosticKind::LockfileMissing, "Tsuzuri.lock is missing; run tsuzuri fetch to download git dependencies and record them".to_owned())
    })?;
    let (entry, kind) = match request.source {
        DependencySource::Git { url, rev } => (
            lock.entries
                .get(request.name)
                .filter(|entry| entry.git == *url && entry.rev == *rev && entry.version.is_none())
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record git dependency '{}' at this url and rev; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            "git dependency",
        ),
        DependencySource::Registry(requirement) => (
            lock.entries
                .get(request.name)
                .filter(|entry| {
                    entry
                        .version
                        .is_some_and(|version| version.satisfies(*requirement))
                })
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record a version of '{}' that satisfies {requirement}; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            "registry dependency",
        ),
        DependencySource::Path(_) => unreachable!("the walk resolves path dependencies itself"),
    };
    let store = crate::cache::package_store().ok_or_else(|| {
        error(
            DiagnosticKind::PackageStoreUnavailable,
            "no package store is available; set TSUZURI_CACHE_DIR and run tsuzuri fetch".to_owned(),
        )
    })?;
    // Check for a symbolic link before the walk canonicalizes the root.
    let root = store.join("git").join(&entry.sha256);
    if !fs::symlink_metadata(&root)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.is_symlink())
    {
        return Err(error(
            DiagnosticKind::PackageNotDownloaded,
            format!(
                "{kind} '{}' is not downloaded; run tsuzuri fetch",
                request.name
            ),
        ));
    }
    Ok(Some(Resolution {
        root,
        sha256: entry.sha256.clone(),
        version: entry.version,
    }))
}

/// `check --report parallel` reads the sources and shows their paths as the diagnostics do (F15).
impl crate::parallel_report::Sources for Project {
    fn text(&self, span: Span) -> &str {
        &self.source_for_span(span).text
    }

    fn path(&self, span: Span) -> String {
        self.source_for_span(span)
            .path
            .to_string_lossy()
            .into_owned()
    }

    fn user_module(&self, name: &str) -> bool {
        self.sources.iter().any(|source| {
            source.origin == ModuleOrigin::User
                && source
                    .relative_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    == Some(name)
        })
    }
}

impl Project {
    /// The package at `input` with the open buffers `overlays` in place of their files. Every std
    /// module is loaded, the opt-in ones too (D-40): a caller that has no index of the opt-in
    /// modules still finds them all in `sources`.
    pub fn load_with_overlays(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
    ) -> Result<Self, SourceError> {
        Self::load_overlaid(input, overlays, true)
    }

    /// `load_with_overlays` for the language server (PB08 O6): only the opt-in std modules that the
    /// sources, the open buffers included, name are loaded (`stdlib::sources_for`), as for `check`.
    /// The language server answers for the others from its index of every std module.
    pub(crate) fn load_for_editor(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
    ) -> Result<Self, SourceError> {
        Self::load_overlaid(input, overlays, false)
    }

    fn load_overlaid(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
    ) -> Result<Self, SourceError> {
        let directory = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let directory = fs::canonicalize(directory).map_err(|error| {
            SourceError::new(
                directory,
                io_error("resolve module directory", directory, error),
            )
        })?;
        let mut normalized = std::collections::BTreeMap::new();
        for (path, text) in overlays {
            if source_kind(path).is_some()
                && let Some(parent) = path
                    .parent()
                    .and_then(|parent| fs::canonicalize(parent).ok())
            {
                if text.len() > MAX_SOURCE_BYTES {
                    return Err(SourceError::new(
                        path,
                        driver_error_of(
                            DiagnosticKind::SourceTooLarge,
                            format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit"),
                        ),
                    ));
                }
                let path = parent.join(path.file_name().ok_or_else(|| {
                    SourceError::new(
                        path,
                        driver_error_of(
                            DiagnosticKind::SourceWithoutFilename,
                            "a source file needs a filename",
                        ),
                    )
                })?);
                if path.strip_prefix(&directory).is_ok_and(|relative| {
                    relative
                        .components()
                        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
                }) {
                    continue;
                }
                normalized.insert(path, text.clone());
            }
        }
        Self::load_from_root(&directory, None, &normalized, all_std, true)
    }

    /// The package at `input` with its `Main.tz` replaced by `text`, or added when it has none
    /// (G34): a doc example runs as the entry of its package. Only the opt-in std modules that the
    /// sources name are loaded, as for `run`.
    pub fn for_doc_example(input: &Path, text: &str) -> Result<Self, SourceError> {
        let directory = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let directory = fs::canonicalize(directory).map_err(|error| {
            SourceError::new(
                directory,
                io_error("resolve module directory", directory, error),
            )
        })?;
        let overlays =
            std::collections::BTreeMap::from([(directory.join("Main.tz"), text.to_owned())]);
        Self::load_from_root(&directory, None, &overlays, false, true)
    }

    /// Loads the package graph at `directory`. With `all_std` false, it loads only the
    /// opt-in std modules that the user sources name (`stdlib::sources_for`). With
    /// `dependencies` false, git and registry dependencies and `Tsuzuri.lock` are not read, so
    /// the graph lacks those packages: `tsuzuri api-diff` needs only the package's own sources.
    fn load_from_root(
        directory: &Path,
        selected: Option<&Path>,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
        dependencies: bool,
    ) -> Result<Self, SourceError> {
        let lock = if dependencies {
            read_lockfile(directory)?
        } else {
            None
        };
        let packages = load_packages(directory, &mut |request| {
            if dependencies {
                offline_package(lock.as_ref(), request)
            } else {
                Ok(None)
            }
        })?;
        let canonical;
        let directory = if packages.is_empty() {
            directory
        } else {
            canonical = fs::canonicalize(directory).map_err(|error| {
                SourceError::new(
                    directory,
                    io_error("resolve project root", directory, error),
                )
            })?;
            &canonical
        };
        let mut roots: Vec<_> = packages
            .iter()
            .map(|package| package.id.root.clone())
            .collect();
        if roots.is_empty() {
            roots.push(directory.to_owned());
        }
        let root_namespace = packages
            .iter()
            .find(|package| package.id.root == directory)
            .map_or_else(
                || folder_namespace(directory),
                |package| package.manifest.namespace.clone(),
            );
        let mut sources = Vec::new();
        // The sources of each git package by `/`-separated path, for its content hash.
        let mut fetched =
            std::collections::BTreeMap::<&Path, std::collections::BTreeMap<String, usize>>::new();
        for root in &roots {
            let package = packages.iter().find(|package| package.id.root == *root);
            // A source is read with its own package's edition; without a manifest, the latest.
            let edition = package.map_or(Edition::LATEST, |package| package.manifest.edition);
            let mut paths: std::collections::BTreeMap<_, _> = collect_sources(root, &roots)?
                .into_iter()
                .map(|path| (path, None))
                .collect();
            for (path, text) in overlays {
                if path.starts_with(root)
                    && !roots.iter().any(|other| {
                        other != root && other.starts_with(root) && path.starts_with(other)
                    })
                {
                    paths.insert(path.clone(), Some(text));
                }
            }
            for (path, overlay) in paths {
                let relative = path.strip_prefix(root).map_err(|_| {
                    SourceError::new(
                        &path,
                        driver_error_of(
                            DiagnosticKind::SourceOutsidePackageRoot,
                            "source is outside its package root",
                        ),
                    )
                })?;
                if relative
                    .components()
                    .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
                {
                    continue;
                }
                let hash_key = package
                    .filter(|package| package.sha256.is_some())
                    .map(|package| {
                        let key = relative
                            .components()
                            .map(|part| part.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/");
                        (package, key)
                    });
                let relative_path = if root != directory {
                    package
                        .unwrap()
                        .manifest
                        .namespace
                        .split('.')
                        .collect::<PathBuf>()
                        .join(relative)
                } else {
                    let module = crate::module_name_from_relative(relative).unwrap_or_default();
                    if packages.iter().any(|package| {
                        let namespace = &package.manifest.namespace;
                        package.id.root != directory
                            && module
                                .strip_prefix(namespace.as_str())
                                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                    }) {
                        return Err(SourceError::new(
                            &path,
                            driver_error_of(
                                DiagnosticKind::ModuleNamespaceCollision,
                                "root module collides with a dependency namespace",
                            ),
                        ));
                    }
                    relative.to_owned()
                };
                let name = crate::module_name_from_relative(&relative_path)
                    .map_err(|error| SourceError::new(&path, error))?;
                let mut source = if let Some(text) = overlay {
                    SourceFile {
                        path,
                        relative_path: relative_path.clone(),
                        name: name.clone(),
                        text: text.clone(),
                        origin: ModuleOrigin::User,
                        package: None,
                        namespace: String::new(),
                        edition,
                    }
                } else {
                    SourceFile::read(&path, edition)?
                };
                source.relative_path = relative_path;
                source.name = name;
                source.package = package.map(|package| package.id.clone());
                if root == directory {
                    source.namespace = root_namespace.clone();
                }
                if let Some((package, key)) = hash_key {
                    fetched
                        .entry(&package.id.root)
                        .or_default()
                        .insert(key, sources.len());
                }
                sources.push(source);
                if sources.len() > 4096 {
                    return Err(SourceError::new(
                        directory,
                        driver_error_of(
                            DiagnosticKind::PackageGraphLimit,
                            "package graph exceeds 4096 source files",
                        ),
                    ));
                }
            }
        }
        // A git package must still have the content that `Tsuzuri.lock` records.
        for package in &packages {
            let Some(sha256) = &package.sha256 else {
                continue;
            };
            let mut files: std::collections::BTreeMap<String, &[u8]> = fetched
                .get(package.id.root.as_path())
                .into_iter()
                .flatten()
                .map(|(path, index)| (path.clone(), sources[*index].text.as_bytes()))
                .collect();
            files.insert("Tsuzuri.toml".to_owned(), package.text.as_bytes());
            if crate::package::content_sha256(&files) != *sha256 {
                let lock = lock
                    .as_ref()
                    .map_or_else(|| directory.join("Tsuzuri.lock"), |lock| lock.path.clone());
                return Err(SourceError::new(
                    &lock,
                    driver_error_of(
                        DiagnosticKind::LockfileChecksumMismatch,
                        format!(
                            "{} '{}' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
                            package.kind(),
                            package.manifest.name
                        ),
                    ),
                ));
            }
        }
        sources
            .sort_by_cached_key(|source| source.relative_path.to_string_lossy().replace('\\', "/"));
        let root = if let Some(selected) = selected {
            sources.iter().position(|source| source.relative_path == selected).ok_or_else(|| SourceError::new(&directory.join(selected), driver_error_of(DiagnosticKind::SourceFilenameCaseMismatch, "source filename must match its directory entry exactly, including case")))?
        } else {
            sources
                .iter()
                .position(|source| source.name == "Main")
                .unwrap_or(0)
        };
        let std_sources = if all_std {
            crate::stdlib::SOURCES.to_vec()
        } else {
            crate::stdlib::sources_for(sources.iter().map(|source| source.text.as_str()))
        };
        sources.extend(std_sources.iter().map(|(path, text)| {
            SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: (*text).to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }
        }));
        let wasm = packages
            .iter()
            .find(|package| package.id.root == directory)
            .map_or_else(Default::default, |package| package.manifest.wasm);
        // A dependency links host code only where the root package names it with `native = true`.
        let trusted: BTreeSet<PathBuf> = packages
            .iter()
            .find(|package| package.id.root == directory)
            .into_iter()
            .flat_map(|root| root.manifest.dependencies.values())
            .filter(|dependency| dependency.native)
            .filter_map(|dependency| match &dependency.source {
                crate::package::DependencySource::Path(path) => {
                    fs::canonicalize(directory.join(path)).ok()
                }
                crate::package::DependencySource::Git { .. }
                | crate::package::DependencySource::Registry(_) => None,
            })
            .collect();
        let mut native = LinkInputs::default();
        // The root's inputs come first, then each trusted dependency's in package order.
        let mut ordered: Vec<_> = packages.iter().collect();
        ordered.sort_by_key(|package| package.id.root != directory);
        for package in ordered {
            let Some((inputs, span)) = &package.manifest.native else {
                continue;
            };
            if package.sha256.is_some() {
                return Err(SourceError::new(
                    &package.id.root.join("Tsuzuri.toml"),
                    Diagnostic::of(
                        DiagnosticKind::NativeLinkSettingNotAllowed,
                        "git and registry packages cannot declare [native] link settings; move them to the application manifest",
                        *span,
                    ),
                ));
            }
            if package.id.root != directory && !trusted.contains(&package.id.root) {
                return Err(SourceError::new(
                    &package.id.root.join("Tsuzuri.toml"),
                    Diagnostic::of(
                        DiagnosticKind::NativeLinkSettingNotAllowed,
                        "only the root package and dependencies it marks with native = true may declare [native] link settings; move them to the application manifest or mark the dependency",
                        *span,
                    ),
                ));
            }
            // The canonical root is verbatim (`\\?\`) on Windows; the linker should see `C:\...`.
            let base = crate::cache::real_path(&package.id.root)
                .unwrap_or_else(|_| package.id.root.clone());
            let resolve = |paths: &[PathBuf]| -> Vec<PathBuf> {
                paths.iter().map(|path| base.join(path)).collect()
            };
            native = native.followed_by(&LinkInputs {
                paths: resolve(&inputs.paths),
                libraries: inputs.libraries.clone(),
                search: resolve(&inputs.search),
                frameworks: inputs.frameworks.clone(),
                framework_search: resolve(&inputs.framework_search),
                rpaths: inputs.rpaths.clone(),
            });
        }
        let capabilities = crate::capabilities::Policy::build(directory, &packages);
        let root_package = packages.iter().find(|package| package.id.root == directory);
        let root_id = root_package.map(|package| package.id.clone());
        let windows = root_package
            .map(|package| package.manifest.windows.clone())
            .unwrap_or_default();
        let macos = root_package
            .map(|package| package.manifest.macos.clone())
            .unwrap_or_default();
        // A lockfile belongs to the root manifest, which is there whenever the lockfile is.
        let root_edition = root_package.map_or(Edition::MANIFEST_DEFAULT, |package| {
            package.manifest.edition
        });
        let mut manifests: Vec<_> = packages
            .into_iter()
            .map(|package| SourceFile {
                path: package.id.root.join("Tsuzuri.toml"),
                relative_path: PathBuf::from("Tsuzuri.toml"),
                name: package.manifest.namespace,
                text: package.text,
                origin: ModuleOrigin::User,
                package: Some(package.id),
                namespace: String::new(),
                edition: package.manifest.edition,
            })
            .collect();
        // The lockfile, too, is protected from outputs and keys the build cache.
        if let Some(lock) = lock {
            manifests.push(SourceFile {
                path: directory.join("Tsuzuri.lock"),
                relative_path: PathBuf::from("Tsuzuri.lock"),
                name: "Tsuzuri.lock".to_owned(),
                text: lock.text,
                origin: ModuleOrigin::User,
                package: root_id.clone(),
                namespace: String::new(),
                edition: root_edition,
            });
        }
        Ok(Self {
            sources,
            manifests,
            root,
            root_package: root_id,
            wasm,
            native,
            capabilities,
            windows,
            macos,
        })
    }

    pub fn load_for_tests(input: &Path) -> Result<Self, SourceError> {
        Self::load_without_entry(input, true)
    }

    pub fn load_for_docs(input: &Path) -> Result<Self, SourceError> {
        let mut project = Self::load_without_entry(input, true)?;
        let directory = if input.is_dir() {
            input
        } else {
            input.parent().unwrap_or(Path::new("."))
        };
        let user_sources: Vec<_> = project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::User)
            .collect();
        let standard_library = directory.file_name() == Some(OsStr::new("std"))
            && user_sources.len() == crate::stdlib::SOURCES.len()
            && user_sources.iter().all(|source| {
                crate::stdlib::SOURCES.iter().any(|(path, _)| {
                    Path::new(path)
                        .strip_prefix("std")
                        .is_ok_and(|path| path == source.relative_path)
                })
            });
        if standard_library {
            project
                .sources
                .retain(|source| source.origin == ModuleOrigin::User);
            for source in &mut project.sources {
                source.origin = ModuleOrigin::Std;
                // Std analysis inputs use virtual slash-separated paths on every host.
                source.relative_path =
                    PathBuf::from(format!("std/{}", source.relative_path.display()));
                source.namespace.clear();
            }
        }
        Ok(project)
    }

    fn load_without_entry(input: &Path, dependencies: bool) -> Result<Self, SourceError> {
        let metadata = fs::symlink_metadata(input)
            .map_err(|error| SourceError::new(input, io_error("inspect input", input, error)))?;
        if !metadata.is_dir() {
            return Self::load_with(input, dependencies);
        }
        let project = Self::load_from_root(
            input,
            None,
            &std::collections::BTreeMap::new(),
            false,
            dependencies,
        )?;
        if !project
            .sources
            .iter()
            .any(|source| source.origin == ModuleOrigin::User)
        {
            return Err(SourceError::new(
                input,
                driver_error_of(
                    DiagnosticKind::NoSourcesFound,
                    "input directory has no .tz, .tt, or .tc sources",
                ),
            ));
        }
        Ok(project)
    }

    /// Loads `input` for `tsuzuri api-diff`: its sources as for documentation, but without
    /// reading git and registry dependencies or `Tsuzuri.lock`, which a package's own API does
    /// not depend on (G19). The root package is `Project::root_package`.
    pub fn load_for_api(input: &Path) -> Result<Self, SourceError> {
        Self::load_without_entry(input, false)
    }

    pub fn load(input: &Path) -> Result<Self, SourceError> {
        Self::load_with(input, true)
    }

    fn load_with(input: &Path, dependencies: bool) -> Result<Self, SourceError> {
        let metadata = fs::symlink_metadata(input)
            .map_err(|error| SourceError::new(input, io_error("inspect source", input, error)))?;
        if metadata.is_symlink() {
            return Err(SourceError::new(
                input,
                driver_error_of(
                    DiagnosticKind::SymlinkNotFollowed,
                    "source inputs must not be symbolic links",
                ),
            ));
        }
        let input = if metadata.is_dir() {
            input.join("Main.tz")
        } else {
            input.to_owned()
        };
        read_source(&input).map_err(|error| SourceError::new(&input, error))?;
        let parent = input
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self::load_from_root(
            parent,
            input.file_name().map(Path::new),
            &std::collections::BTreeMap::new(),
            false,
            dependencies,
        )
    }

    /// The project of `tsuzuri script`: the file at `path`, whatever its name, as the
    /// application's `Main.tz` and nothing else (see [`Project::single_main`]). A symbolic
    /// link is followed, since a script on PATH often is one.
    pub fn load_script(path: &Path) -> Result<Self, SourceError> {
        if matches!(
            source_kind(path),
            Some(SourceKind::TypeClass | SourceKind::Computation)
        ) {
            return Err(SourceError::new(
                path,
                driver_error_of(
                    DiagnosticKind::ScriptWrongFileKind,
                    "a script is a .tz program; .tt and .tc files are type class and builder modules",
                ),
            ));
        }
        let text = read_source_text(path).map_err(|error| SourceError::new(path, error))?;
        Ok(Self::single_main(path.to_owned(), text))
    }

    /// A project whose only user source is `text`, the application's `Main.tz`, shown at
    /// `path`. It reads no file, manifest, or lockfile, so the program sees no other module
    /// and no dependency; like [`Project::load`], it adds only the std modules that `text`
    /// names (D-40). The REPL passes a generated program and `tsuzuri script` a file.
    pub fn single_main(path: PathBuf, text: String) -> Self {
        let std_sources = crate::stdlib::sources_for([text.as_str()]);
        let mut sources = vec![SourceFile {
            path,
            relative_path: PathBuf::from("Main.tz"),
            name: "Main".to_owned(),
            text,
            origin: ModuleOrigin::User,
            package: None,
            namespace: String::new(),
            edition: Edition::LATEST,
        }];
        sources.extend(std_sources.iter().map(|(path, text)| {
            SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: (*text).to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }
        }));
        Self {
            sources,
            manifests: Vec::new(),
            root: 0,
            root_package: None,
            wasm: Default::default(),
            native: LinkInputs::default(),
            capabilities: None,
            windows: Default::default(),
            macos: Default::default(),
        }
    }

    pub fn input(&self) -> &Path {
        &self.sources[self.root].path
    }

    fn with_trap_sources<Output>(
        &self,
        operation: impl FnOnce(&[crate::trap::TrapSource<'_>]) -> Output,
    ) -> Output {
        let paths: Vec<_> = self
            .sources
            .iter()
            .map(|source| source.path.to_string_lossy())
            .collect();
        let sources: Vec<_> = paths
            .iter()
            .zip(&self.sources)
            .map(|(path, source)| crate::trap::TrapSource {
                path,
                text: &source.text,
            })
            .collect();
        operation(&sources)
    }

    pub fn source_for(&self, error: &Diagnostic) -> &SourceFile {
        self.source_for_span(error.span)
    }

    /// The file that `span` points into: the root source for a span without a source.
    pub fn source_for_span(&self, span: Span) -> &SourceFile {
        let index = span.source.unwrap_or(self.root);
        self.sources
            .get(index)
            .unwrap_or_else(|| &self.manifests[index - self.sources.len()])
    }

    pub fn analyze(&self) -> Result<CheckedModule, Diagnostic> {
        self.analyze_all().map_err(crate::first_error)
    }

    /// Adds the std modules that analysis in `contracts` mode uses whether the sources name them
    /// or not: the property tests of `test` mode generate their inputs with `Gen` (A21). They join
    /// the project's sources, so the spans of the module, the diagnostics and the trap sources
    /// index them as they index any other source. The analyses in a contract mode call it.
    pub fn prepare_contracts(&mut self, contracts: ContractMode) {
        if contracts == ContractMode::Test {
            self.require_std("Gen");
        }
    }

    /// Adds the opt-in std module `module` (and the modules it uses) when the sources did not
    /// name it.
    fn require_std(&mut self, module: &str) {
        self.add_std(crate::stdlib::sources_for([module]));
    }

    /// Adds the opt-in std modules that the user sources name now but did not when the project
    /// was loaded: a fix that writes `DataChannel.bounded` names `DataChannel` (TZ03).
    pub fn require_named_std(&mut self) {
        let named = crate::stdlib::sources_for(
            self.sources
                .iter()
                .filter(|source| source.origin != ModuleOrigin::Std)
                .map(|source| source.text.as_str()),
        );
        self.add_std(named);
    }

    /// Adds the std sources of `wanted` that the project does not have.
    fn add_std(&mut self, wanted: Vec<(&'static str, &'static str)>) {
        let present: std::collections::BTreeSet<PathBuf> = self
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::Std)
            .map(|source| source.path.clone())
            .collect();
        let added: Vec<SourceFile> = wanted
            .into_iter()
            .filter(|(path, _)| !present.contains(Path::new(path)))
            .map(|(path, text)| SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: text.to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: crate::syntax::Edition::LATEST,
            })
            .collect();
        // Manifests follow the sources in the indices of spans, so they keep their place after.
        self.sources.extend(added);
    }

    pub fn analyze_all(&self) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        crate::analyze_inputs_all(&self.inputs())
    }

    /// Analyzes the project like `analyze_all`, reusing parsed sources from the frontend cache
    /// under `cache::default_root()` when `cache` is set and the cache opens (G17). The result
    /// and the diagnostics do not depend on the cache.
    pub fn analyze_cached(
        &self,
        cache: bool,
        kind: AnalysisKind,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        self.analyze_cached_core(cache, kind, None, ContractMode::Check)
    }

    /// `analyze_cached` in a command's contract mode (A21), after `prepare_contracts`.
    pub fn analyze_cached_with_contracts(
        &mut self,
        cache: bool,
        kind: AnalysisKind,
        contracts: ContractMode,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        self.prepare_contracts(contracts);
        self.analyze_cached_core(cache, kind, None, contracts)
    }

    /// `analyze_cached` that also fills `capture`, the declaration view of the knowledge graph
    /// (G26, G27). The result and the diagnostics are those of `analyze_cached`. A caller in
    /// `test` mode calls `prepare_contracts` first (`kg::build::analyze`).
    pub(crate) fn analyze_cached_captured(
        &self,
        cache: bool,
        kind: AnalysisKind,
        capture: &mut crate::check::kg_capture::Capture,
        contracts: ContractMode,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        let result = self.analyze_cached_core(cache, kind, Some(&mut *capture), contracts);
        let inputs = self.inputs();
        let texts: Vec<_> = inputs.iter().map(|input| input.text).collect();
        if let Some(index) = capture.semantic.as_mut() {
            index.retain_spelled(&texts);
        }
        result
    }

    fn analyze_cached_core(
        &self,
        cache: bool,
        kind: AnalysisKind,
        capture: Option<&mut crate::check::kg_capture::Capture>,
        contracts: ContractMode,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        let inputs = self.inputs();
        let cache_time = crate::timings::Phase::start("cache");
        let frontend = cache
            .then(|| {
                let project =
                    crate::frontend_cache::ProjectKey::new(&self.root_directory()?, kind.name())?;
                crate::frontend_cache::FrontendCache::open(&crate::cache::default_root()?, project)
            })
            .flatten();
        drop(cache_time);
        // The commands of the command line use the available cores unless `TSUZURI_THREADS` says otherwise.
        let parallelism = crate::parallel::Parallelism::command_line();
        match frontend {
            Some(mut cache) => crate::analyze_inputs_core(
                &inputs,
                None,
                Some(&mut cache),
                parallelism,
                capture,
                contracts,
            ),
            None => {
                crate::analyze_inputs_core(&inputs, None, None, parallelism, capture, contracts)
            }
        }
    }

    pub(crate) fn inputs(&self) -> Vec<crate::SourceInput<'_>> {
        self.sources
            .iter()
            .map(|source| crate::SourceInput {
                path: source.relative_path.to_str().unwrap(),
                text: &source.text,
                origin: source.origin,
                namespace: &source.namespace,
                edition: source.edition,
                package: self.dependency_package(source),
            })
            .collect()
    }

    /// The project with its own sources read with `edition` (A22 `--edition`). A project with a
    /// manifest names its edition there, so `--edition` is an error for it.
    pub fn with_edition(mut self, edition: crate::syntax::Edition) -> Result<Self, SourceError> {
        if let Some(package) = &self.root_package {
            return Err(SourceError::new(
                &package.root.join("Tsuzuri.toml"),
                driver_error_of(
                    DiagnosticKind::EditionOptionWithManifest,
                    "--edition cannot be used in a project that has a Tsuzuri.toml; set 'edition' there",
                ),
            ));
        }
        for source in &mut self.sources {
            if source.origin == ModuleOrigin::User {
                source.edition = edition;
            }
        }
        Ok(self)
    }

    /// Each source as the capability analysis sees it (E15), in the order of `Span::source`.
    /// The sources of the overflow report (A23), by the index that spans use: the path as the
    /// build received it, and whether the file is one of the root package's own sources.
    pub fn overflow_sources(&self) -> Vec<crate::overflow::Source> {
        self.sources
            .iter()
            .map(|source| crate::overflow::Source {
                path: source.path.to_string_lossy().into_owned(),
                text: source.text.clone(),
                reported: source.origin == ModuleOrigin::User
                    && self.dependency_package(source).is_none(),
            })
            .collect()
    }

    pub fn source_infos(&self) -> Vec<crate::capabilities::SourceInfo> {
        self.sources
            .iter()
            .map(|source| {
                let within = source
                    .package
                    .as_ref()
                    .and_then(|package| source.path.strip_prefix(&package.root).ok())
                    .unwrap_or(&source.relative_path);
                crate::capabilities::SourceInfo {
                    name: source
                        .name
                        .rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    std: source.origin == ModuleOrigin::Std,
                    package: self.dependency_package(source).cloned(),
                    path: within
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                }
            })
            .collect()
    }

    /// `E1036` for each use that the project's `[capabilities]` policy does not allow (E15).
    /// Without an enforced policy nothing is analyzed.
    pub fn check_capabilities(
        &self,
        module: &CheckedModule,
    ) -> Result<Vec<Diagnostic>, Diagnostic> {
        let Some(policy) = self.capabilities.as_ref().filter(|policy| policy.enforced) else {
            return Ok(Vec::new());
        };
        let analysis = crate::capabilities::analyze(module, &self.source_infos())?;
        Ok(crate::capabilities::denied(&analysis, policy))
    }

    /// The `tsuzuri audit` report of the analyzed project (E15) and its diagnostics: `E1036`
    /// under an enforced policy and `W1010` for every package. `name` names a root package
    /// without a manifest.
    pub fn audit(
        &self,
        module: &CheckedModule,
        name: &str,
    ) -> Result<(crate::capabilities::Report, Vec<Diagnostic>), Diagnostic> {
        let sources = self.source_infos();
        let analysis = crate::capabilities::analyze(module, &sources)?;
        let texts: Vec<&str> = self
            .sources
            .iter()
            .map(|source| source.text.as_str())
            .collect();
        let report = crate::capabilities::Report::new(
            self.capabilities.as_ref(),
            name,
            &analysis,
            &sources,
            &texts,
        );
        let mut diagnostics = match &self.capabilities {
            Some(policy) if policy.enforced => crate::capabilities::denied(&analysis, policy),
            _ => Vec::new(),
        };
        diagnostics.extend(crate::capabilities::untrusted_externs(&analysis, false));
        Ok((report, diagnostics))
    }

    /// `W1010` for the extern functions that the root package declares and uses without
    /// `@trusted` (E15, `--warn untrusted-extern`).
    pub fn untrusted_extern_warnings(
        &self,
        module: &CheckedModule,
    ) -> Result<Vec<Diagnostic>, Diagnostic> {
        let analysis = crate::capabilities::analyze(module, &self.source_infos())?;
        Ok(crate::capabilities::untrusted_externs(&analysis, true))
    }

    /// The dependency package that owns `source`: `None` for a source of the root package,
    /// which nothing depends on, and for one that no manifest governs.
    pub fn dependency_package<'a>(
        &self,
        source: &'a SourceFile,
    ) -> Option<&'a crate::package::PackageId> {
        source
            .package
            .as_ref()
            .filter(|package| self.root_package.as_ref() != Some(*package))
    }

    /// The directory of the project itself: its root package's when it has a manifest (the root
    /// source of a library without `Main.tz` may be a dependency's), else that of the root source.
    pub fn project_directory(&self) -> Option<PathBuf> {
        match &self.root_package {
            Some(package) => Some(package.root.clone()),
            None => self.root_directory(),
        }
    }

    /// The directory that the root source's relative path starts from.
    pub fn root_directory(&self) -> Option<PathBuf> {
        let source = self.sources.get(self.root)?;
        let directory = source
            .path
            .ancestors()
            .nth(source.relative_path.components().count())?;
        Some(if directory.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            directory.to_owned()
        })
    }
}

/// What a command analyzes a project for; each has its own frontend cache manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisKind {
    /// `Project::load`: check, build and run.
    Program,
    /// `Project::load_for_tests`: test.
    Tests,
    /// `Project::load_for_docs`: doc.
    Docs,
}

impl AnalysisKind {
    fn name(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Tests => "tests",
            Self::Docs => "docs",
        }
    }
}

pub fn document(project: &Project, output: &Path) -> Result<Vec<String>, Diagnostic> {
    let pages = crate::docgen::render_project(project)?;
    let name = output.file_name().ok_or_else(|| {
        driver_error_of(
            DiagnosticKind::DocOutputInvalid,
            "documentation output needs a directory name",
        )
    })?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create documentation parent", parent, error))?;
    let parent = fs::canonicalize(parent)
        .map_err(|error| io_error("resolve documentation parent", parent, error))?;
    let output = parent.join(name);
    let previous = protect_documentation(project, &output)?;
    let mut temporary = TemporaryDirectory::new(&parent)?;
    let staged = temporary.path.join("next");
    fs::create_dir(&staged)
        .map_err(|error| io_error("create documentation stage", &staged, error))?;
    for (name, text) in pages {
        let path = staged.join(name);
        fs::write(&path, text).map_err(|error| io_error("write documentation", &path, error))?;
    }
    let marker = staged.join(".tsuzuri-docs");
    fs::write(&marker, "generated by tsuzuri doc\n")
        .map_err(|error| io_error("write documentation marker", &marker, error))?;
    if protect_documentation(project, &output)? != previous {
        return Err(driver_error_of(
            DiagnosticKind::DocOutputChanged,
            "documentation output changed during generation",
        ));
    }
    let backup = temporary.path.join("previous");
    if previous {
        fs::rename(&output, &backup)
            .map_err(|error| io_error("back up documentation", &output, error))?;
    }
    if let Err(error) = fs::rename(&staged, &output) {
        if previous && let Err(restore) = fs::rename(&backup, &output) {
            temporary.removed = true;
            return Err(driver_error_of(
                DiagnosticKind::DocPublicationFailed,
                format!(
                    "documentation publication failed ({error}) and restore failed ({restore}); recovery files remain in '{}'",
                    temporary.path.display()
                ),
            ));
        }
        return Err(io_error("publish documentation", &output, error));
    }
    temporary.close()?;
    Ok(Vec::new())
}

fn protect_documentation(project: &Project, output: &Path) -> Result<bool, Diagnostic> {
    let metadata = match fs::symlink_metadata(output) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(io_error("inspect documentation output", output, error)),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(driver_error_of(
            DiagnosticKind::DocOutputInvalid,
            "documentation output must be a regular directory, not a symlink",
        ));
    }
    let marker = output.join(".tsuzuri-docs");
    let valid_marker = fs::symlink_metadata(&marker).is_ok_and(|metadata| {
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 4096
    });
    if !valid_marker {
        return Err(driver_error_of(
            DiagnosticKind::DocOutputNotOwned,
            "existing documentation output needs a regular .tsuzuri-docs marker",
        ));
    }
    let mut text = String::new();
    fs::File::open(&marker)
        .and_then(|file| file.take(4097).read_to_string(&mut text))
        .map_err(|error| io_error("read documentation marker", &marker, error))?;
    if text.len() > 4096 || !text.contains("generated by tsuzuri doc") {
        return Err(driver_error_of(
            DiagnosticKind::DocOutputNotOwned,
            "documentation marker does not identify tsuzuri doc output",
        ));
    }
    let destination = fs::canonicalize(output)
        .map_err(|error| io_error("resolve documentation output", output, error))?;
    if project
        .sources
        .iter()
        .chain(&project.manifests)
        .any(|source| {
            fs::canonicalize(&source.path).is_ok_and(|source| source.starts_with(&destination))
        })
    {
        return Err(driver_error_of(
            DiagnosticKind::DocOutputContainsSources,
            "documentation output must not contain project sources",
        ));
    }
    Ok(true)
}

pub fn read_source(path: &Path) -> Result<String, Diagnostic> {
    if source_kind(path).is_none() {
        return Err(driver_error_of(
            DiagnosticKind::InputExtensionInvalid,
            "input files must use '.tz' (code), '.tt' (type classes), or '.tc' (computation builder); rename old '.tzr' code files to '.tz'",
        ));
    }
    read_source_text(path)
}

pub(crate) fn read_source_text(path: &Path) -> Result<String, Diagnostic> {
    // A resident process remembers a text while the stamp of its file is the same, and then does not open the file.
    let started = crate::resident::clock();
    let metadata = fs::metadata(path).map_err(|error| io_error("inspect source", path, error))?;
    if !metadata.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the source must be a regular file",
        ));
    }
    if started.is_some()
        && let Some(text) = crate::resident::cached_source(path, &metadata)
    {
        return Ok(text);
    }
    let file = fs::File::open(path).map_err(|error| io_error("read source", path, error))?;
    let opened = file
        .metadata()
        .map_err(|error| io_error("inspect source", path, error))?;
    if !opened.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the source must be a regular file",
        ));
    }
    if opened.len() > MAX_SOURCE_BYTES as u64 {
        return Err(driver_error_of(
            DiagnosticKind::SourceTooLarge,
            format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit"),
        ));
    }
    let mut source = String::new();
    file.take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_string(&mut source)
        .map_err(|error| io_error("read UTF-8 source", path, error))?;
    if let Some(started) = started {
        crate::resident::remember_source(path, &metadata, started, &source);
    }
    Ok(source)
}

/// The edition that `tsuzuri fmt` reads `input` with: the `edition` of the `Tsuzuri.toml` in
/// the input directory, or in the parent directory of an input file, and the latest edition
/// without one. It does not search upward, as the root of a file input is its parent.
fn format_edition(input: &Path, directory_input: bool) -> Result<Edition, SourceError> {
    let directory = if directory_input {
        input
    } else {
        input
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    };
    let manifest = directory.join("Tsuzuri.toml");
    match fs::symlink_metadata(&manifest) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Edition::LATEST),
        Err(error) => Err(SourceError::new(
            &manifest,
            io_error("inspect package manifest", &manifest, error),
        )),
        Ok(_) => read_manifest(&manifest).map(|(_, manifest)| manifest.edition),
    }
}

pub fn format_sources(input: &Path, check_only: bool) -> Result<Vec<PathBuf>, SourceError> {
    let metadata = fs::symlink_metadata(input).map_err(|error| {
        SourceError::new(input, io_error("inspect formatting input", input, error))
    })?;
    let edition = format_edition(input, metadata.is_dir())?;
    let mut paths = if metadata.is_dir() {
        fs::read_dir(input)
            .map_err(|error| {
                SourceError::new(input, io_error("list formatting input", input, error))
            })?
            .map(|entry| {
                entry.map(|entry| entry.path()).map_err(|error| {
                    SourceError::new(input, io_error("list formatting input", input, error))
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|path| source_kind(path).is_some())
            .collect::<Vec<_>>()
    } else {
        vec![input.to_owned()]
    };
    paths.sort();
    let mut updates = Vec::new();
    for path in paths {
        let update = (|| {
            require_regular_source(&path)?;
            let kind = source_kind(&path).ok_or_else(|| {
                driver_error_of(
                    DiagnosticKind::InputExtensionInvalid,
                    "fmt accepts .tz, .tt, or .tc files",
                )
            })?;
            let source = read_source(&path)?;
            let result = crate::formatter::format_source_with_edition(
                &path.to_string_lossy(),
                &source,
                kind,
                edition,
            )?;
            Ok::<_, Diagnostic>((source, result))
        })()
        .map_err(|error| SourceError::new(&path, error))?;
        if update.1.changed {
            updates.push((path, update.0, update.1.formatted));
        }
    }
    if !check_only {
        for (path, original, formatted) in &updates {
            replace_source_atomically(path, original, formatted)
                .map_err(|error| SourceError::new(path, error))?;
        }
    }
    Ok(updates.into_iter().map(|(path, _, _)| path).collect())
}

fn require_regular_source(path: &Path) -> Result<fs::Metadata, Diagnostic> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| io_error("inspect source", path, error))?;
    if !metadata.file_type().is_file() {
        return Err(driver_error_of(
            DiagnosticKind::FormatTargetNotRegularFile,
            "fmt refuses symlinks, directories, and special files",
        ));
    }
    Ok(metadata)
}

pub(crate) fn replace_source_atomically(
    path: &Path,
    original: &str,
    formatted: &str,
) -> Result<(), Diagnostic> {
    let metadata = require_regular_source(path)?;
    if read_source_text(path)? != original {
        return Err(driver_error_of(
            DiagnosticKind::SourceChangedDuringFormatting,
            "source changed during formatting; no replacement made",
        ));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = TemporaryDirectory::new(parent)?;
    let staged = temporary.path.join("formatted");
    let mut file = fs::File::create_new(&staged)
        .map_err(|error| io_error("create formatted source", &staged, error))?;
    file.write_all(formatted.as_bytes())
        .map_err(|error| io_error("write formatted source", &staged, error))?;
    file.set_permissions(metadata.permissions())
        .map_err(|error| io_error("preserve source permissions", &staged, error))?;
    file.sync_all()
        .map_err(|error| io_error("flush formatted source", &staged, error))?;
    drop(file);
    require_regular_source(path)?;
    if read_source_text(path)? != original {
        return Err(driver_error_of(
            DiagnosticKind::SourceChangedDuringFormatting,
            "source changed during formatting; no replacement made",
        ));
    }
    fs::rename(&staged, path).map_err(|error| io_error("replace source", path, error))?;
    Ok(())
}

/// One file that `replace_files` replaces: its text when it was read and its new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileUpdate {
    pub path: PathBuf,
    pub original: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaceFailure {
    /// The file no longer has the text it had when it was read.
    Changed { path: PathBuf },
    /// The file is not a regular file, or an I/O operation failed.
    Failed { path: PathBuf, detail: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceError {
    pub failure: ReplaceFailure,
    /// How many earlier replacements were restored.
    pub restored: usize,
    /// The earlier replacements that could not be restored.
    pub unrestored: Vec<PathBuf>,
}

/// Replaces each file of `updates`, in order, with the protections of `tsuzuri fmt`: only a
/// regular file, only while it still has its original text, through a staged file renamed over
/// it with the original permissions. When one fails, the earlier ones are restored in reverse.
pub fn replace_files(updates: &[FileUpdate]) -> Result<(), ReplaceError> {
    for (index, update) in updates.iter().enumerate() {
        if let Err(failure) = replace_file(&update.path, &update.original, &update.replacement) {
            let mut restored = 0;
            let mut unrestored = Vec::new();
            for earlier in updates[..index].iter().rev() {
                match replace_file(&earlier.path, &earlier.replacement, &earlier.original) {
                    Ok(()) => restored += 1,
                    Err(_) => unrestored.push(earlier.path.clone()),
                }
            }
            return Err(ReplaceError {
                failure,
                restored,
                unrestored,
            });
        }
    }
    Ok(())
}

fn replace_file(path: &Path, original: &str, replacement: &str) -> Result<(), ReplaceFailure> {
    let failed = |detail: String| ReplaceFailure::Failed {
        path: path.to_owned(),
        detail,
    };
    let regular = || {
        let metadata = fs::symlink_metadata(path).map_err(|error| failed(error.to_string()))?;
        if !metadata.file_type().is_file() {
            return Err(failed(
                "refusing symlinks, directories, and special files".to_owned(),
            ));
        }
        match read_source_text(path) {
            Ok(text) if text == original => Ok(metadata),
            Ok(_) => Err(ReplaceFailure::Changed {
                path: path.to_owned(),
            }),
            Err(error) => Err(failed(error.message.clone())),
        }
    };
    let metadata = regular()?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary =
        TemporaryDirectory::new(parent).map_err(|error| failed(error.message.clone()))?;
    let staged = temporary.path.join("fixed");
    let write = || -> io::Result<()> {
        let mut file = fs::File::create_new(&staged)?;
        file.write_all(replacement.as_bytes())?;
        file.set_permissions(metadata.permissions())?;
        file.sync_all()
    };
    write().map_err(|error| failed(error.to_string()))?;
    regular()?;
    fs::rename(&staged, path).map_err(|error| failed(error.to_string()))
}

pub(crate) fn source_kind(path: &Path) -> Option<SourceKind> {
    path.extension()
        .and_then(OsStr::to_str)
        .and_then(SourceKind::from_extension)
}

pub fn build(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
) -> Result<Vec<String>, Diagnostic> {
    build_linked(module, project, output, options, &LinkInputs::default())
}

/// Like [`build`], linking the host `links` into a native executable.
pub fn build_linked(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
) -> Result<Vec<String>, Diagnostic> {
    build_profiled(module, project, output, options, links, &Profile::None)
}

/// Like [`build_linked`], instrumenting the program or optimizing it with a profile (PR07).
pub fn build_profiled(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    profile: &Profile,
) -> Result<Vec<String>, Diagnostic> {
    if options.emit == Emit::App {
        return crate::app_bundle::build_app(module, project, output, options, links, profile);
    }
    build_complete(module, project, output, options, links, "build", profile)
        .map(|(messages, _, _)| messages)
}

/// The executable of an application bundle (M15): a `build` of `options`, which are those of `--emit exe`,
/// to `output` in the staging directory. `final_output` is where the executable will be in the bundle; the
/// cache key of a `-g` build records that path instead of the staging path, which differs in every build.
pub(crate) fn build_bundle_executable(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    final_output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    profile: &Profile,
) -> Result<Vec<String>, Diagnostic> {
    debug_assert_eq!(options.emit, Emit::Executable);
    build_complete_keyed(
        module,
        project,
        output,
        final_output,
        options,
        links,
        "build",
        profile,
    )
    .map(|(messages, _, _)| messages)
}

/// What a build reports besides its outputs: the tool messages, the trap sites, and the sites of
/// the overflow report (A23).
type Built = (
    Vec<String>,
    Vec<crate::trap::TrapSite>,
    Vec<crate::overflow::Site>,
);

fn build_complete(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    action: &str,
    profile: &Profile,
) -> Result<Built, Diagnostic> {
    build_complete_keyed(
        module, project, output, output, options, links, action, profile,
    )
}

/// [`build_complete`] whose cache key records `key_output` as the output path (see `cache::build_key`):
/// the same path as `output` for every build but the executable of an application bundle.
#[allow(clippy::too_many_arguments)]
fn build_complete_keyed(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    key_output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    action: &str,
    profile: &Profile,
) -> Result<Built, Diagnostic> {
    options.validate()?;
    profile.validate(options)?;
    profile.require_llvm_clang()?;
    // A bad TSUZURI_CODEGEN_UNITS fails before any work, like a bad TSUZURI_LINKER below.
    let codegen_mode = units::mode()?;
    let platform = options.platform();
    let fma = fma_for(options.backend, platform, options.target, options.cpu);
    // The IR of a native build follows the target, not the machine the compiler runs on.
    let _platform_scope = PlatformScope::enter(platform);
    let _fma_scope = crate::target::NativeFmaScope::enter(fma);
    // A23: the overflow report instruments the emission below; the sites come back from the scope.
    let overflow = options
        .overflow_report
        .then(|| crate::overflow::Scope::enter(project.overflow_sources()));
    // A bad TSUZURI_LINKER fails before any work, not when the link starts.
    if options.target == Target::Native && matches!(options.emit, Emit::Executable | Emit::Shared) {
        final_link_args(platform)?;
        check_linker_with_optimization(
            platform,
            env::var_os(LINKER_VARIABLE).as_deref(),
            options.optimization,
        )?;
    }
    if !links.is_empty() {
        if options.target != Target::Native
            || !matches!(options.emit, Emit::Executable | Emit::Shared)
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                links.requires_build_message(),
            ));
        }
        links.check_shape()?;
        if links.has_macos_inputs() && !platform.mach_o() {
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                "--framework, -F and --rpath apply only to macOS targets; build for aarch64-apple-darwin or on a Mac, or remove them",
            ));
        }
        links.check_readable()?;
    }
    // M09: the main thread runs a posted function long after the call that posted it returned.
    if options.trap_return && llvm::uses_main_thread(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with MainThread: a posted function runs outside the call that posted it",
        ));
    }
    // M10: a trap that returns to the host skips the pop (and the unlock of the thread), and the
    // pool would stay on the host's thread with what it holds.
    if options.trap_return && llvm::uses_autorelease_pool(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with ObjC.with_autorelease_pool: a trap would leave the pool and its objects on the host's thread; put the host's own autorelease pool around the call instead",
        ));
    }
    // M23: a trap that returns to the host frees the tracked box of a weak reference without
    // `objc_destroyWeak`, and libobjc would later write through a location in freed memory.
    if options.trap_return && llvm::uses_weak_references(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with ObjC.weak or ObjC.copy_weak: a trap would free the box of a weak reference that libobjc still knows; keep weak references in the host, or build without --trap-mode return",
        ));
    }
    if options.trap_return && llvm::uses_objc_blocks(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with ObjC.Block: a trap would skip _Block_release or unwind across a Block boundary; build without --trap-mode return",
        ));
    }
    // A trap in a tzroutine happens on a scheduler thread, far from the call that spawned it (TZ02).
    if options.trap_return && llvm::spawns(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with tzroutine: a trap in one tzroutine cannot be returned from the call that spawned it",
        ));
    }
    // TZ03: a trap that returns to the host skips the ends of the waits that the tzroutine runtime
    // keeps for a Channel, and the boundary of trap.c cannot undo them; TZ06: nor the locks and the
    // Once states of the sync types.
    if options.trap_return && llvm::uses_anchor(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with Anchor: a trap would leave active borrows and the anchor table behind",
        ));
    }
    if options.trap_return && llvm::uses_tzroutine(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with Channel, Time.sleep or the sync types of the tzroutine runtime (WaitGroup, Once, OnceValue, RwMutex, Cond, Semaphore, SyncMap): a trap would leave the runtime's state of the call behind",
        ));
    }
    if options.emit.is_bindings() {
        return build_bindings(module, project, output, options)
            .map(|()| (Vec::new(), Vec::new(), Vec::new()));
    }
    if let Some(error) = shared_output_error(options, output) {
        return Err(error);
    }
    // B10: a program that calls `Domain.run` runs on the tracked heap of src/runtime/trap.c, whose
    // frames contain its traps; a build that cannot hold them is rejected at the first call.
    let domain = !crate::check::domain_calls(module).is_empty();
    if domain {
        let why = if options.target.is_wasm() {
            Some("WebAssembly cannot return from a trap into the module")
        } else if options.freestanding {
            Some("--freestanding has no trap runtime")
        } else if options.allocator != llvm::Allocator::System {
            Some("the allocator is not the system allocator")
        } else if options.emit == Emit::Llvm && !options.trap_return {
            Some("--emit llvm needs --trap-mode return")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(llvm::domain_unsupported(module, why));
        }
    }
    let (max_memory, stack_size) = wasm_memory_limits(
        options.target,
        options.wasm_max_memory,
        options.wasm_stack_size,
    )?;
    // The entry module, which `tsuzuri script` reads from a file of any name.
    if options.emit == Emit::Executable
        && project.sources[project.root].relative_path != Path::new("Main.tz")
    {
        return Err(driver_error_of(
            DiagnosticKind::EntryPointMissing,
            "an application must start from Main.tz; pass Main.tz or its directory, or use '--emit object' for a library",
        ));
    }
    if options.emit == Emit::Wasm
        && !llvm::io_entry(module)
        && !llvm::main_entry(module)
        && !module.functions.iter().any(|function| function.exported)
    {
        return Err(driver_error_of(
            DiagnosticKind::EntryPointMissing,
            "a WebAssembly module needs 'def main', top-level IO<T> entry-point code, or at least one 'export def' entry point",
        ));
    }
    if options.emit == Emit::Shared && !module.functions.iter().any(|function| function.exported) {
        return Err(driver_error_of(
            DiagnosticKind::EntryPointMissing,
            "a shared library needs at least one 'export def' entry point",
        ));
    }
    let mut trap_sites = Vec::new();
    // Whether the sites of the IR have the numbering that a build from codegen units needs.
    let mut stable_traps = false;
    // TZ09: a wasm32 module that spawns runs its tzroutines on stacks of 64 KiB in linear memory,
    // each of which its functions check against, as the workers of `--wasm-feature threads` do.
    let spawning = llvm::spawns(module);
    let stack_checks = options.emit != Emit::Header
        && (wasm_stack_checks(options.target, options.wasm_threads, max_memory)
            || (options.target == Target::Wasm32 && spawning));
    // The tzroutines of `--wasm-feature jspi` (TZ09): the runtime suspends a G through JSPI, the IR
    // gets the stack switch of src/runtime/tzroutine-jspi.ll, and src/runtime/tzroutine.c is built
    // with TZR_JSPI.
    let jspi_tzroutines = options.target == Target::Wasm32
        && options.wasm_jspi
        && !options.wasm_threads
        && options.emit != Emit::Header
        && spawning;
    // A relocatable object that is made of units needs a tool that makes symbols local; the probe is for builds that
    // may be cut.
    let can_localize = options.emit == Emit::Object
        && codegen_mode != units::Mode::Single
        && units::localizer(platform).is_some();
    let facts = units::Facts {
        stable_trap_sites: stable_traps,
        stack_checks,
        can_localize,
    };
    // The sites of a build from codegen units keep their numbers when another file is edited.
    let numbering = |bytes: usize| {
        if units::eligible(
            options,
            platform,
            profile,
            units::Facts {
                stable_trap_sites: true,
                ..facts
            },
        ) && units::wanted(codegen_mode, bytes)
        {
            llvm::TrapNumbering::Stable
        } else {
            llvm::TrapNumbering::Dense
        }
    };
    // How the native code computes f16 (D10); the IR and the Clang options of this build agree on it.
    let fast = options.backend == Backend::Fast;
    let f16 = f16_path_for(options.backend, platform, options.target, options.cpu);
    let runtime_objects = options.cache
        && !domain
        && !options.debug_info
        && !options.trap_info
        && !options.trap_return
        && !options.wasm_threads
        && !stack_checks
        && matches!(
            (options.target, options.emit),
            (Target::Native, Emit::Executable) | (Target::Wasm32, Emit::Wasm)
        );
    // PM08 D10: a native executable without -g links with the linker's garbage collection even when
    // the runtime is embedded in the module (--no-cache, --trap-info, ...), as it does with runtime
    // objects. Every function and datum gets a section of its own, so that an ELF or COFF linker can
    // drop the unused ones; Mach-O subsections already allow it.
    let gc_sections =
        options.emit == Emit::Executable && options.target == Target::Native && !options.debug_info;
    // The bytes of a SPIR-V module, which have no text form for `text` to carry (F09 Phase 3).
    let mut spirv = None;
    let emit_time = crate::timings::Phase::start("emit");
    let mut text = if options.emit == Emit::Header {
        if options.trap_return {
            llvm::header_with(module, true)
        } else {
            llvm::header_with_allocator(module, options.allocator)
        }
    } else if options.emit.is_kernel() {
        let exports: Vec<_> = module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, function)| function.exported)
            .map(|(id, _)| id)
            .collect();
        if exports.len() != 1 {
            return Err(driver_error_of(
                DiagnosticKind::SpirvKernelCount,
                if options.emit.is_spirv() {
                    "SPIR-V output requires exactly one exported scalar kernel; use a dedicated source project"
                } else {
                    "WGSL output requires exactly one exported scalar kernel; use a dedicated source project"
                },
            ));
        }
        let kernel = crate::gpu::extract_kernel(module, exports[0])?;
        match options.emit {
            Emit::WgslRelaxed => kernel.wgsl_relaxed()?,
            Emit::Spirv => {
                spirv = Some(kernel.spirv()?.bytes());
                String::new()
            }
            Emit::SpirvRelaxed => {
                spirv = Some(kernel.spirv_relaxed()?.bytes());
                String::new()
            }
            _ => kernel.wgsl()?,
        }
    } else {
        let emission = llvm::EmitOptions {
            runtime_objects,
            wasm_simd128: options.wasm_simd,
            entry: if options.emit == Emit::Executable {
                Entry::Console
            } else {
                Entry::Library
            },
            wasm: options.target.is_wasm(),
            debug_output: options.debug_output,
            allocator: options.allocator,
            f16,
        };
        if options.trap_return {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_trap_return(
                    module,
                    emission,
                    sources,
                    options
                        .debug_info
                        .then_some(options.optimization != OptLevel::O0),
                    matches!(options.emit, Emit::Object | Emit::Shared | Emit::Bitcode),
                )
            })?;
            if output.ir.contains("@tz.callback.")
                || output.ir.contains("@tz.objc.register_classes")
            {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--trap-mode return cannot be combined with extern callbacks or FnPtr values: a trap would unwind through the host's frames",
                ));
            }
            trap_sites = output.trap_sites;
            output.ir
        } else if options.target == Target::Native
            && matches!(
                options.emit,
                Emit::Executable | Emit::Object | Emit::Shared | Emit::Bitcode
            )
            // A freestanding object has no CPU dispatch: its runtime reads the CPU through the C library.
            && !options.freestanding
        {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_native_build_numbered(
                    module,
                    emission,
                    sources,
                    options
                        .debug_info
                        .then_some(options.optimization != OptLevel::O0),
                    options.trap_info,
                    &numbering,
                )
            })?;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            output.ir
        } else if options.wasm_threads
            || options.target == Target::Wasm64
            || stack_checks
            || options.wasm_tail_call
        {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_wasm_build(
                    module,
                    emission,
                    sources,
                    options
                        .debug_info
                        .then_some(options.optimization != OptLevel::O0),
                    options.trap_info,
                    options.wasm_threads,
                    options.target == Target::Wasm64,
                    stack_checks,
                    options.wasm_tail_call,
                    &numbering,
                )
            })?;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            output.ir
        } else if options.debug_info {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_with_debug_info_numbered(
                    module,
                    emission,
                    sources,
                    options.optimization != OptLevel::O0,
                    options.trap_info,
                    &numbering,
                )
            })?;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            output.ir
        } else if options.trap_info {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_with_trap_info_numbered(module, emission, sources, &numbering)
            })?;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            output.ir
        } else {
            llvm::emit_with_options(module, emission)?
        }
    };
    let overflow_sites = overflow
        .as_ref()
        .map(crate::overflow::Scope::sites)
        .unwrap_or_default();
    drop(overflow);
    // The attribute that forces known closures to inline (PM02) is for `-O1` to `-O3`; the other levels
    // leave the inlining to the compiler.
    if options.target == Target::Native
        && !(options.emit == Emit::Header || options.emit.is_kernel())
        && !matches!(
            options.optimization,
            OptLevel::O1 | OptLevel::O2 | OptLevel::O3
        )
    {
        text = llvm::without_closure_inlining(text);
    }
    if platform.windows()
        && options.target == Target::Native
        && !(options.emit == Emit::Header || options.emit.is_kernel())
    {
        if options.emit == Emit::Shared {
            text = llvm::with_exported_allocator(text);
        }
        text = llvm::windows_abi(text, module, options.emit == Emit::Executable);
        let clang_tool = tool("TSUZURI_CLANG", "clang");
        if options.debug_info && codeview_for(platform, &clang_tool) {
            text = llvm::with_codeview(text);
        }
        let cf = effective_cf_guard_for(
            platform,
            options.target,
            options.emit,
            options.cf_guard,
            cfg!(windows),
            &clang_tool,
        );
        if cf != CfGuard::Off {
            text = llvm::with_cfguard(text, cf == CfGuard::Checks);
        }
    }
    // M19: an executable for an Apple target sends its reports to unified logging when its standard error is
    // closed or /dev/null (a process started from Finder, the Dock, `open` or launchd). Objects, shared
    // libraries and the IR that `--emit llvm` writes are left alone: their host owns its standard error.
    let report_to_os_log =
        platform.mach_o() && options.target == Target::Native && options.emit == Emit::Executable;
    if report_to_os_log {
        text = llvm::darwin_report(text);
    }
    if options.target.is_wasm() && options.emit != Emit::Header {
        text = llvm::with_wasm_heap_limit(text, max_memory);
        if options.wasm_host == Some(WasmHost::Wasi) {
            text = llvm::with_wasi_host(&text);
        }
        if options.wasm_net {
            text = if jspi_tzroutines {
                llvm::with_switching_net_imports(&text)
            } else {
                llvm::with_net_imports(&text)
            };
        }
        // The notes tell whoever compiles the IR by hand which flags its instructions need.
        if options.wasm_tail_call {
            text.insert_str(
                0,
                "; wasm-feature: tail-call; compile this IR with -mtail-call\n",
            );
        }
        if options.wasm_simd {
            text.insert_str(
                0,
                "; wasm-feature: simd128; compile this IR with -msimd128\n",
            );
        }
        // The GPU runtime functions are JSPI imports under `--wasm-feature webgpu` and report
        // "unavailable" without it, so the default module has no import (F09 Phase 2).
        text = llvm::with_wasm_gpu_host(text, options.wasm_webgpu);
        text.push_str(include_str!("runtime/wasm.ll"));
        if jspi_tzroutines {
            text.push_str(include_str!("runtime/tzroutine-jspi.ll"));
        }
    }
    // `llvm::emit_*` keeps one `declare` per symbol, so a repeat here comes from a pass above (D12).
    debug_assert!(
        options.emit == Emit::Header
            || options.emit.is_kernel()
            || llvm::duplicate_declarations(&text).is_empty(),
        "the IR declares {:?} more than once",
        llvm::duplicate_declarations(&text)
    );
    let runtime_symbols = crate::runtime_cache::RuntimeSymbols::collect(&text);
    let os_version_runtime = runtime_symbols.contains("tsuzuri_os_version");
    // M15 D13: the part of the runtime behind `Env.executable_path` is compiled only into the programs that reach it.
    let executable_path_runtime = runtime_symbols.contains("tsuzuri_os_executable_path");
    // NC11: the mappings behind `TensorIO.open_mmap_npy` are compiled only into the programs that reach them.
    let map_runtime =
        runtime_symbols.contains("tsuzuri_os_map") || runtime_symbols.contains("tsuzuri_os_unmap");
    let macos_choice = if options.target == Target::Native
        && !matches!(options.emit, Emit::Llvm | Emit::Header)
        && !options.emit.is_kernel()
        && !options.emit.is_bindings()
    {
        effective_macos_version(platform, options.macos_min_version)?
    } else {
        MacosChoice::None
    };
    let mut sys_libraries = system_libraries_from_symbols(module, &runtime_symbols, links);
    if options.target == Target::Native {
        add_objc_libraries(&mut sys_libraries, &text, platform, links);
        if options.emit != Emit::Llvm {
            add_com_libraries(&mut sys_libraries, &text, platform, links)?;
        }
    }
    let sys_frameworks = system_frameworks_from_symbols(module, &runtime_symbols, links);
    let sdk_link_args = if options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
    {
        prepare_link_extras(
            platform,
            &tool("TSUZURI_CLANG", "clang"),
            links,
            &sys_frameworks,
            &sys_libraries,
        )?
    } else {
        if !sys_frameworks.is_empty() && options.target == Target::Native && !platform.mach_o() {
            return Err(driver_error_of(
                DiagnosticKind::LinkFrameworkTarget,
                format!(
                    "'@link(framework = \"{}\")' requires a macOS target; build for aarch64-apple-darwin or on a Mac",
                    sys_frameworks[0]
                ),
            ));
        }
        Vec::new()
    };
    let link_extras = LinkExtras {
        system_libraries: &sys_libraries,
        system_frameworks: &sys_frameworks,
        sdk: &sdk_link_args,
    };
    // tzroutine (TZ02): src/runtime/tzroutine.c is linked when the IR names one of its symbols. A
    // native DataChannel waits on its scheduler too (TZ12).
    let tzroutine_symbols = runtime_symbols.prefix("tsuzuri_tz_");
    let tzroutine_runtime = options.target == Target::Native
        && (tzroutine_symbols || runtime_symbols.prefix("tsuzuri_channel_"));
    // TZ03: on the default WebAssembly target, a program that uses a `Channel` (or asks `Routine`)
    // without spawning links the channels of the same file built for one thread (`TZR_SINGLE`).
    let tzroutine_single =
        options.target.is_wasm() && !options.wasm_threads && tzroutine_symbols && !spawning;
    // TZ09: a wasm32 program of `--wasm-feature jspi` that spawns links the runtime built for JSPI.
    let tzroutine_jspi = jspi_tzroutines && tzroutine_symbols && !options.wasm_webgpu;
    // A kernel call or a multiversioned function's stub declares a `tsuzuri_cpu_` function (F08).
    let cpu_runtime = options.target == Target::Native && runtime_symbols.prefix("tsuzuri_cpu_");
    let io_runtime = runtime_symbols.prefix("tsuzuri_io_");
    let os_runtime = runtime_symbols.prefix("tsuzuri_os_");
    // The sockets of the standard Net module are src/runtime/net.c (E09).
    let net_runtime = runtime_symbols.prefix("tsuzuri_net_");
    // `MainThread` queues on the main dispatch queue in src/runtime/mainthread-darwin.c (M09).
    let main_thread_runtime = runtime_symbols.prefix("tsuzuri_mainthread_");
    // `Gpu.request Gpu.WebGpu` loads a WebGPU library at run time in src/runtime/gpu.c, and `Gpu.Vulkan` and
    // `Gpu.Auto` add the Vulkan backend of src/runtime/gpu-vulkan.c to it (F09 Phases 2 and 3).
    let gpu_runtime = options.target == Target::Native && runtime_symbols.prefix("tsuzuri_gpu_");
    let gpu_source = if gpu_runtime {
        llvm::gpu_runtime_source(&text)
    } else {
        String::new()
    };
    // A `def main :: Array<string> -> i32` reads its arguments in src/runtime/arguments.c.
    let arguments_runtime = runtime_symbols.contains("tsuzuri_arguments");
    if options.freestanding {
        // A header holds no IR, so it is checked against the IR the object of the same build holds.
        let library;
        let ir = if options.emit == Emit::Header {
            library = llvm::emit_with_options(
                module,
                llvm::EmitOptions {
                    runtime_objects: false,
                    wasm_simd128: false,
                    entry: Entry::Library,
                    wasm: false,
                    debug_output: options.debug_output,
                    allocator: options.allocator,
                    f16,
                },
            )?;
            library.as_str()
        } else {
            text.as_str()
        };
        if let Some((_, feature)) = [
            (
                "@tsuzuri_mainthread_",
                "MainThread or the entry check of a main-thread extern type",
            ),
            ("declare i32 @tsuzuri_channel_send(", "DataChannel"),
            ("@tsuzuri_tz_anchor_", "Anchor"),
            ("@tsuzuri_tz_", "tzroutine"),
            ("declare i32 @tsuzuri_io_", "the standard IO"),
            ("declare i64 @tsuzuri_os_", "the operating-system APIs"),
            ("@tsuzuri_net_", "the Net socket API"),
            ("declare i32 @tsuzuri_gpu_", "GPU devices"),
            ("@tsuzuri_arguments(", "program arguments"),
            ("declare i64 @write(", "Debug output"),
            ("declare i32 @putchar(", "Debug output"),
        ]
        .into_iter()
        .find(|(marker, _)| ir.contains(marker))
        {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                format!(
                    "--freestanding cannot use {feature}: its runtime needs the C library; keep it in the host and pass the results to the exports"
                ),
            ));
        }
    }
    drop(emit_time);
    // Only a WASM module of a `def main` or an IO entry is a WASI command; objects leave `_start` to the embedder.
    let wasi_command =
        options.emit == Emit::Wasm && (llvm::io_entry(module) || llvm::main_entry(module));
    // With `--wasm-host wasi` the standard IO, the OS APIs, and a command's `_start` come from
    // src/runtime/os-wasi.c.
    let wasi_runtime = options.wasm_host == Some(WasmHost::Wasi)
        && (io_runtime || os_runtime || arguments_runtime || wasi_command);
    // Only objects, libraries and bitcode embed it: a host that links the LLVM output provides src/runtime/trap.c itself.
    // B10: so do the executables, objects and libraries of a program with failure domains.
    let trap_runtime = ((options.trap_return
        && matches!(options.emit, Emit::Object | Emit::Shared | Emit::Bitcode))
        || (domain
            && options.target == Target::Native
            && matches!(
                options.emit,
                Emit::Executable | Emit::Object | Emit::Shared | Emit::Bitcode
            )))
        && [
            "tsuzuri_trap_raise",
            "tsuzuri_boundary_run",
            "tsuzuri_tracked_",
        ]
        .iter()
        .any(|symbol| runtime_symbols.prefix(symbol));
    let other_native_runtime = tzroutine_runtime
        || cpu_runtime
        || gpu_runtime
        || (options.target == Target::Native
            && (io_runtime
                || os_runtime
                || net_runtime
                || arguments_runtime
                || main_thread_runtime));
    let native_runtime = trap_runtime || other_native_runtime;
    let windows_trap_object = windows_trap_only_object(
        platform.windows(),
        options.emit,
        trap_runtime,
        other_native_runtime,
    );
    // Native executables of programs that can recurse report a stack overflow themselves (E14 Phase 3);
    // objects leave the host's signals alone, and a program without recursion cannot exhaust its stack.
    // A tzroutine's stack is smaller than a thread's, so a program with tzroutines reports its
    // overflows too (TZ02).
    let stack_runtime = options.target == Target::Native
        && options.emit == Emit::Executable
        && platform.unix()
        && (llvm::has_recursion(&text) || tzroutine_runtime);
    // TZ10 Phase 2: an executable that spawns stops a tzroutine that runs generated code without a
    // check with SIGURG (macOS and Linux). The generated code goes into its own section, which tells
    // the signal handler where it may stop a thread; the runtime is built with the handler. Objects
    // and libraries leave the host's signals alone (as stack.c does), and the fast backend cannot place
    // a function in a section: both keep the checks of Phase 1 only.
    let async_preempt = stack_runtime && tzroutine_runtime && !fast && llvm::spawns(module);
    // M10: the scheduler of an Objective-C image runs each tzroutine inside an autorelease pool of
    // the thread that runs it. Only the compiler writes the module flag that `uses_objc` reads, so
    // the runtime of every other program is the object that it was.
    let objc_pools = tzroutine_runtime
        && options.target == Target::Native
        && objc_pools_runtime(&text, platform);
    // M19: src/runtime/oslog-darwin.c decides where the reports of an Apple executable go. It is linked when
    // the IR's own writer asks it (`@tz.trap.write`) or when a C runtime that reports is linked; those C
    // runtimes are then built with TZ_REPORT_OSLOG, so that they ask it too.
    let report_runtime = report_to_os_log
        && (runtime_symbols.prefix("tsuzuri_report_")
            || tzroutine_runtime
            || stack_runtime
            || cpu_runtime
            || main_thread_runtime);
    if async_preempt {
        text = llvm::preempt::with_generated_section(
            text,
            platform.mach_o(),
            &llvm::tzroutine_exports(module),
        );
    }
    // B10: the report of an executable built with --trap-info writes the chain of frames when
    // TSUZURI_TRAP_REPORT names a file (src/runtime/backtrace.c); only the executable's IR asks for it.
    let backtrace_runtime = options.emit == Emit::Executable
        && text.contains(&format!("{}\n", llvm::BACKTRACE_DECLARATION));
    let debug_import = options.target.is_wasm() && runtime_symbols.contains("tsuzuri_debug_write");
    // A callback's address is a table index the host resolves through the exported table.
    let callback_table = options.target.is_wasm() && runtime_symbols.prefix("tz.callback.");
    // M09: only an Apple target has the main dispatch queue. These come before the checks of the
    // tzroutine runtime, which a program that posts from a tzroutine would meet first.
    if main_thread_runtime && options.target.is_wasm() {
        return Err(driver_error_of(
            DiagnosticKind::WasmMainThreadUnsupported,
            main_thread_messages(&text).1,
        ));
    }
    if main_thread_runtime
        && !platform.mach_o()
        && options.target == Target::Native
        && options.emit != Emit::Llvm
    {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            main_thread_messages(&text).0,
        ));
    }
    // TZ02: the tzroutine runtime switches stacks on aarch64 and x86-64 under POSIX and Windows.
    // On wasm32 it suspends through JSPI (TZ09).
    if (tzroutine_symbols || tzroutine_runtime)
        && !matches!(options.emit, Emit::Llvm | Emit::Header)
    {
        if tzroutine_symbols && options.target.is_wasm() && options.wasm_threads {
            return Err(if runtime_symbols.prefix("tsuzuri_tz_anchor_") {
                driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "Anchor cannot be combined with --wasm-feature threads: Anchor uses the single-thread or JSPI tzroutine runtime",
                )
            } else if runtime_symbols.prefix("tsuzuri_tz_chan_") {
                driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "Channel cannot be used with --wasm-feature threads; use DataChannel, which runs on the threads backend",
                )
            } else {
                driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "tzroutine cannot be combined with --wasm-feature threads: the tzroutine runtime has no WebAssembly threads backend",
                )
            });
        }
        if tzroutine_symbols && options.target.is_wasm() && !tzroutine_single && !tzroutine_jspi {
            return Err(if !options.wasm_jspi {
                driver_error_of(
                    DiagnosticKind::OptionRequiresOption,
                    "tzroutine on WebAssembly needs --wasm-feature jspi",
                )
            } else if options.target == Target::Wasm64 {
                driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "tzroutine with --wasm-feature jspi requires --target wasm32: the JavaScript glue that runs the tzroutines loads wasm32 modules only",
                )
            } else {
                driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "tzroutine cannot be combined with --wasm-feature webgpu: the WebGPU imports come from webgpu.mjs, whose host does not run tzroutines; use the JavaScript bindings of --emit bindings-js without webgpu",
                )
            });
        }
        if options.target == Target::Native
            && (!platform.threads() || !matches!(platform.arch_name(), "aarch64" | "x86_64"))
        {
            return Err(driver_error_of(
                DiagnosticKind::ToolchainMissingFeature,
                "tzroutine requires a POSIX or Windows toolchain on aarch64 or x86-64",
            ));
        }
    }
    // The OS-API errors come first: `os_runtime` is part of `native_runtime`, and the generic message below
    // would send a Windows user to link a POSIX runtime that cannot be linked there.
    if os_runtime && options.target.is_wasm() && options.wasm_host.is_none() {
        return Err(driver_error_of(
            DiagnosticKind::WasmOsApiNeedsOptIn,
            OS_WASM_MESSAGE,
        ));
    }
    if net_runtime && options.target.is_wasm() && !options.wasm_net {
        return Err(driver_error_of(
            DiagnosticKind::WasmNetNeedsOptIn,
            NET_WASM_MESSAGE,
        ));
    }
    if net_runtime
        && !platform.net()
        && options.target == Target::Native
        && options.emit != Emit::Llvm
    {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            net_message(platform),
        ));
    }
    if os_runtime
        && !platform.os_apis()
        && options.target == Target::Native
        && options.emit != Emit::Llvm
    {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            os_message(platform),
        ));
    }
    if platform.windows() && native_runtime && !windows_trap_object && options.emit == Emit::Object
    {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            "Windows COFF objects with embedded tzroutine, CPU, IO, Net, or operating-system runtime are not supported; emit LLVM and link the runtime once, or build an executable",
        ));
    }
    let windows_resources_apply = matches!(action, "build" | "run")
        && options.target == Target::Native
        && options.emit == Emit::Executable
        && platform.windows();
    protect_sources(project, output)?;
    protect_links(links, output)?;
    if windows_resources_apply {
        protect_windows_resources(project, output)?;
    }
    let sidecar = options.trap_info.then(|| trap_sidecar_path(output));
    // A23: WebAssembly cannot write the report, so its sites are described next to the module.
    let overflow_sidecar = (options.overflow_report && options.target.is_wasm())
        .then(|| overflow_sidecar_path(output));
    // An instrumented WebAssembly module comes with the writer that its host runs to save the counters.
    let profile_writer = (options.target.is_wasm() && matches!(profile, Profile::Generate(_)))
        .then(|| profile::wasm_writer_path(output));
    let dwarf_sidecar = (platform.mach_o()
        && options.debug_info
        && matches!(options.emit, Emit::Executable | Emit::Shared))
    .then(|| {
        let mut path = output.as_os_str().to_owned();
        path.push(".dwarf");
        PathBuf::from(path)
    });
    if let Some(sidecar) = &sidecar {
        protect_sources(project, sidecar)?;
        protect_links(links, sidecar)?;
        if windows_resources_apply {
            protect_windows_resources(project, sidecar)?;
        }
    }
    if let Some(sidecar) = &overflow_sidecar {
        protect_sources(project, sidecar)?;
        protect_links(links, sidecar)?;
    }
    if let Some(sidecar) = &profile_writer {
        protect_sources(project, sidecar)?;
        protect_links(links, sidecar)?;
    }
    if let Some(sidecar) = &dwarf_sidecar {
        protect_sources(project, sidecar)?;
        protect_links(links, sidecar)?;
    }
    let import_library =
        (platform.windows() && options.emit == Emit::Shared).then(|| output.with_extension("lib"));
    if let Some(import_library) = &import_library {
        protect_sources(project, import_library)?;
        protect_links(links, import_library)?;
    }
    let pdb = (options.debug_info
        && options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && msvc_linker_for(platform))
    .then(|| pdb_path(output));
    if let Some(pdb) = &pdb {
        protect_sources(project, pdb)?;
        protect_links(links, pdb)?;
        if windows_resources_apply {
            protect_windows_resources(project, pdb)?;
        }
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create output directory", parent, error))?;
    let mut temporary = TemporaryDirectory::new(parent)?;
    let shared_staging = temporary.path.join("shared");
    if platform.windows() && options.emit == Emit::Shared {
        fs::create_dir_all(&shared_staging)
            .map_err(|error| io_error("create shared staging directory", &shared_staging, error))?;
    }
    let artifact = if platform.windows() && options.emit == Emit::Shared {
        shared_staging.join(
            output
                .file_name()
                .unwrap_or_else(|| OsStr::new("artifact.dll")),
        )
    } else if options.emit == Emit::Executable && platform.windows() {
        temporary.path.join("artifact.exe")
    } else {
        temporary.path.join("artifact")
    };
    let staged_import = shared_staging.join(
        import_library
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_else(|| OsStr::new("artifact.lib")),
    );
    let mut messages = Vec::new();
    // The merge of a profile comes first: the cache key records the bytes that Clang will read.
    let staged_profile = profile::prepare_profile(
        profile,
        options.target.is_wasm(),
        &temporary.path,
        &mut messages,
    )?;
    let staged_sidecar = temporary.path.join("sites.json");
    let staged_overflow = temporary.path.join("overflow.json");
    let staged_dwarf = temporary.path.join("symbols.dwarf");
    let staged_pdb = temporary.path.join("artifact.pdb");
    let staged_writer = temporary.path.join("profile.mjs");
    if let (Profile::Generate(directory), Some(_)) = (profile, &profile_writer) {
        fs::write(&staged_writer, profile::wasm_writer(directory))
            .map_err(|error| io_error("write profile writer", &staged_writer, error))?;
    }
    if sidecar.is_some() {
        let table =
            project.with_trap_sources(|sources| crate::trap::side_table(&trap_sites, sources))?;
        fs::write(&staged_sidecar, table)
            .map_err(|error| io_error("write trap side table", &staged_sidecar, error))?;
    }
    if overflow_sidecar.is_some() {
        let table = crate::overflow::side_table(&overflow_sites, &project.overflow_sources());
        fs::write(&staged_overflow, table)
            .map_err(|error| io_error("write overflow side table", &staged_overflow, error))?;
    }
    let mut cache_paths =
        std::collections::BTreeMap::from([("artifact".to_owned(), artifact.clone())]);
    if sidecar.is_some() {
        cache_paths.insert("traps".into(), staged_sidecar.clone());
    }
    if overflow_sidecar.is_some() {
        cache_paths.insert("overflow".into(), staged_overflow.clone());
    }
    if profile_writer.is_some() {
        cache_paths.insert("profile".into(), staged_writer.clone());
    }
    if dwarf_sidecar.is_some() {
        cache_paths.insert("dwarf".into(), staged_dwarf.clone());
    }
    if import_library.is_some() {
        cache_paths.insert("import".into(), staged_import.clone());
    }
    if pdb.is_some() {
        cache_paths.insert("pdb".into(), staged_pdb.clone());
    }
    // The cache key does not cover the contents of link inputs, so a build with them is never cached. A
    // SPIR-V module is never cached either: no tool runs for it, and its bytes are not in the key's text.
    let staged_resources = if windows_resources_apply {
        windows_resources(project, &temporary.path)?
    } else {
        None
    };
    // Bitcode is not cached (PR08 D7): it runs `llvm-link`, whose identity the key does not hold, and its
    // C runtime is merged as IR, which the runtime object cache does not hold.
    let cache_time = crate::timings::Phase::start("cache");
    let clang_identity = if options.cache
        && !matches!(options.emit, Emit::Llvm | Emit::Header | Emit::Bitcode)
        && !options.emit.is_kernel()
    {
        match crate::cache::tool_identity("TSUZURI_CLANG", "clang", options.cpu) {
            Ok(identity) => Some(identity),
            Err(error) => {
                messages.push(format!("runtime object cache disabled: {error}"));
                None
            }
        }
    } else {
        None
    };
    let cache = if options.cache
        && !matches!(options.emit, Emit::Header | Emit::Bitcode)
        && !options.emit.is_spirv()
        && links.is_empty()
    {
        let prepared = (|| -> io::Result<_> {
            let root = crate::cache::default_root()
                .ok_or_else(|| io::Error::other("no cache directory is configured"))?;
            let key = crate::cache::build_key(
                project,
                options,
                action,
                &text,
                key_output,
                clang_identity.as_ref(),
                staged_profile
                    .as_ref()
                    .map(profile::PreparedProfile::cache_field),
                staged_resources.as_ref().map(|(_, bytes)| bytes.as_slice()),
            )?;
            let cache = crate::cache::BuildCache::open(&root)?;
            Ok((cache, key))
        })();
        match prepared {
            Ok(value) => Some(value),
            Err(error) => {
                messages.push(format!("build cache disabled: {error}"));
                None
            }
        }
    } else {
        None
    };
    let mut cached = None;
    if let Some((cache, key)) = &cache {
        match cache.load(key) {
            Ok(Some(artifact)) if artifact.files.keys().eq(cache_paths.keys()) => {
                cached = Some(artifact)
            }
            Ok(_) => {}
            Err(error) => messages.push(format!("build cache read failed; rebuilding: {error}")),
        }
    }
    let cache_hit = cached.is_some();
    drop(cache_time);
    if let Some(cached) = cached {
        let _cache_time = crate::timings::Phase::start("cache");
        for (name, file) in cached.files {
            let path = &cache_paths[&name];
            fs::write(path, file.bytes)
                .map_err(|error| io_error("restore cached artifact", path, error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(file.mode))
                    .map_err(|error| io_error("restore cached file mode", path, error))?;
            }
            #[cfg(not(unix))]
            debug_assert_eq!(file.mode, 0);
        }
        messages.extend(cached.messages);
        if let Some((cache, _)) = &cache
            && let Err(error) = cache.evict()
        {
            messages.push(format!("build cache cleanup failed: {error}"));
        }
    } else if matches!(options.emit, Emit::Llvm | Emit::Header) || options.emit.is_wgsl() {
        fs::write(&artifact, text).map_err(|error| io_error("write output", &artifact, error))?;
    } else if let Some(module) = spirv {
        fs::write(&artifact, module).map_err(|error| io_error("write output", &artifact, error))?;
    } else {
        // The C names that a shared library exports, read from the IR before it is written.
        let shared_symbols = (options.emit == Emit::Shared)
            .then(|| shared_exports(&text, module, options.trap_return));
        let mut ir = temporary.path.join("module.ll");
        let mut numeric_objects = Vec::new();
        if runtime_objects {
            let mut args: Vec<OsString> = ["-x", "ir", "-Wno-override-module"]
                .into_iter()
                .map(OsString::from)
                .collect();
            args.push(options.optimization.flag().into());
            if options.target.is_wasm() {
                args.extend(
                    [
                        "--target=wasm32-unknown-unknown",
                        "-mbulk-memory",
                        if options.wasm_simd {
                            "-msimd128"
                        } else {
                            "-mno-simd128"
                        },
                    ]
                    .into_iter()
                    .map(OsString::from),
                );
            } else {
                args.extend(compile_args(platform, macos_choice));
                args.extend(no_sdk_args(platform));
                if options.cpu == Cpu::Native {
                    args.extend(
                        native_ir_cpu_args(platform.arch_name(), f16, fma)?
                            .into_iter()
                            .map(OsString::from),
                    );
                }
            }
            args.extend(
                ["-ffunction-sections", "-fdata-sections"]
                    .into_iter()
                    .map(OsString::from),
            );
            for (unit, source, prefixes) in [
                (
                    "numeric",
                    include_str!("runtime/numeric.ll"),
                    &["tz_soft_", "tz_bid", "tz_fix", "tz_rat"][..],
                ),
                (
                    "math",
                    crate::runtime_cache::math_source(),
                    &["tz_math_"][..],
                ),
            ] {
                if prefixes.iter().any(|prefix| runtime_symbols.prefix(prefix)) {
                    numeric_objects.push(compile_runtime_object(
                        unit,
                        source,
                        &format!("{unit}.ll"),
                        &args,
                        &temporary.path,
                        clang_identity.as_ref(),
                        RUNTIME_OBJECT_HINT,
                        &mut messages,
                    )?);
                }
            }
        }
        // The attributes make a host's inliner accept the functions, and for `+simd128` keep the SIMD of a function
        // through the link. A WebAssembly function without SIMD carries none: it inlines without them.
        if options.emit == Emit::Bitcode && (options.target == Target::Native || options.wasm_simd)
        {
            text = bitcode_ir(
                &text,
                options,
                platform,
                macos_choice,
                f16,
                fma,
                &temporary.path,
            )?;
        }
        // The merge of the C runtime hides every symbol that only the runtime defines, so the ones a host calls are
        // named to keep (PR08 D5).
        let kept_exports = if options.emit == Emit::Bitcode && native_runtime {
            let exports = shared_exports(&text, module, options.trap_return);
            lto::keep_runtime_exports(&mut text, &exports)?
        } else {
            Vec::new()
        };
        let text = match &staged_profile {
            Some(staged) if staged.instruments_wasm() => profile::wasm_instrumented_ir(text),
            _ => text,
        };
        let object = temporary.path.join("module.o");
        // A native `-O0` executable or object, or a wasm32 module, is built from codegen units (PB07), unless the text
        // has a form that a unit cannot hold.
        let mut unit_objects: Option<Vec<PathBuf>> = None;
        // What a relocatable object of the units makes local again.
        let mut unit_symbols: Vec<String> = Vec::new();
        if fast && options.target == Target::Wasm32 {
            // The runtime objects that Clang built decide how a 128-bit result is returned, and the
            // routines of the runtime that this IR defines must agree with them.
            let multivalue = wasm_multivalue(&numeric_objects)?;
            translate_fast_wasm(&text, multivalue, &object)?;
        } else if fast {
            // The IR is translated in memory and never written.
            translate_fast(&text, platform, &object)?;
        } else {
            // A program with failure domains is instrumented like `--trap-mode return`, which is one module.
            if !domain
                && units::eligible(
                    options,
                    platform,
                    profile,
                    units::Facts {
                        stable_trap_sites: stable_traps,
                        ..facts
                    },
                )
                && units::wanted(codegen_mode, text.len())
            {
                let mut args: Vec<OsString> = ["-x", "ir", "-Wno-override-module"]
                    .into_iter()
                    .map(OsString::from)
                    .collect();
                args.push(options.optimization.flag().into());
                if options.debug_info {
                    args.push("-g".into());
                }
                if options.target.is_wasm() {
                    args.extend(wasm_target_args(&options));
                } else {
                    args.extend(compile_args(platform, macos_choice));
                    if options.cpu == Cpu::Native {
                        args.extend(
                            native_ir_cpu_args(platform.arch_name(), f16, fma)?
                                .into_iter()
                                .map(OsString::from),
                        );
                    }
                    if gc_sections && !platform.mach_o() {
                        args.extend(["-ffunction-sections", "-fdata-sections"].map(OsString::from));
                    }
                    args.extend(no_sdk_args(platform));
                }
                let names: BTreeSet<&str> = module
                    .functions
                    .iter()
                    .map(|function| function.module.as_str())
                    .filter(|name| !name.starts_with('$'))
                    .collect();
                let names: Vec<&str> = names.into_iter().collect();
                let built = units::build(
                    &text,
                    &names,
                    &units::Config {
                        clang: tool("TSUZURI_CLANG", "clang"),
                        args,
                        hint: cross_hint(
                            platform,
                            "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable",
                        ),
                        directory: &temporary.path,
                        identity: clang_identity.as_ref(),
                    },
                    &mut messages,
                )?;
                if let Some(built) = built {
                    unit_symbols = built.localize;
                    unit_objects = Some(built.objects);
                }
            }
            if unit_objects.is_none() {
                fs::write(&ir, &text).map_err(|error| io_error("write LLVM IR", &ir, error))?;
            }
        }
        let runtime_object = temporary.path.join(if windows_trap_object {
            "runtime.bc"
        } else {
            "runtime.o"
        });
        // The Clang run that links the units reads their objects; a debug build on macOS links in a step of its own,
        // after which dsymutil reads the objects again, so the objects stay where they are until the end of the build.
        let units_linked_by_clang =
            unit_objects.is_some() && options.emit == Emit::Executable && dwarf_sidecar.is_none();
        let module_input: OsString = match &unit_objects {
            Some(objects) => units::response_file(objects, &temporary.path)?,
            None => object.clone().into_os_string(),
        };
        // The fast backend writes no IR to merge: its object joins the C runtime in the relocatable link below,
        // which on macOS leaves a debug map in place of the DWARF.
        if fast
            && platform.mach_o()
            && options.debug_info
            && native_runtime
            && options.emit == Emit::Object
        {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedConstruct,
                "--backend fast cannot put the C runtime that this program needs into a macOS debug object, because the relocatable link drops the DWARF; build an executable, drop -g, or use --backend llvm",
            ));
        }
        let merge_debug_ir = platform.mach_o()
            && options.debug_info
            && native_runtime
            && options.emit == Emit::Object;
        // Bitcode is one file, so its C runtime is merged as IR too (PR08 D4).
        let merge_runtime_ir = merge_debug_ir || options.emit == Emit::Bitcode;
        if native_runtime {
            let runtime_source = temporary.path.join("runtime.c");
            let os_source = if os_runtime && options.target == Target::Native {
                os_runtime_source_for(platform)
            } else {
                String::new()
            };
            let arguments_source = if arguments_runtime {
                arguments_runtime_source_for(platform)
            } else {
                String::new()
            };
            let mut source = format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
                // The feature macros of os.c and net.c are the same and must precede every include, so
                // they come first.
                os_source,
                if net_runtime && options.target == Target::Native {
                    include_str!("runtime/net.c")
                } else {
                    ""
                },
                // The third part was the reactor of the removed async computations (async.c, TZ13): it
                // stays empty for the prebuilt runtimes, as the sixth does.
                String::new(),
                gpu_source,
                if trap_runtime {
                    include_str!("runtime/trap.c")
                } else {
                    ""
                },
                // The sixth part was the task pool (task.c), which TZ12 removed: the parts keep their
                // places, so that the text of a unit matches the prebuilt runtimes.
                String::new(),
                if cpu_runtime {
                    include_str!("runtime/cpu.c")
                } else {
                    ""
                },
                if io_runtime {
                    include_str!("runtime/io.c")
                } else {
                    ""
                },
                arguments_source
            );
            // After the nine parts, and only when used: the prebuilt runtimes are matched by the text
            // of the other programs' units (TZ02). The scheduler's feature macros go before every
            // include of the unit, as glibc fixes its features at the first header.
            if tzroutine_runtime {
                source.insert_str(0, TZROUTINE_FEATURES);
                source.push('\n');
                source.push_str(&tzroutine_runtime_source_for(platform));
            }
            // M09: after everything else, and only when used, for the same reason.
            if main_thread_runtime {
                source.push('\n');
                source.push_str(MAIN_THREAD_RUNTIME);
            }
            fs::write(&runtime_source, &source)
                .map_err(|error| io_error("write C runtime", &runtime_source, error))?;
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            // `-S -emit-llvm` writes the IR; `-c` beside it is an unused argument that Clang warns about.
            runtime.arg("-std=c11");
            if !merge_runtime_ir {
                runtime.arg("-c");
            }
            runtime
                .args(compile_args(platform, macos_choice))
                .args(sdk_args(platform)?)
                .arg(options.optimization.flag());
            if (tzroutine_runtime
                || trap_runtime
                || net_runtime
                || gpu_runtime
                || main_thread_runtime)
                && !platform.windows()
            {
                runtime.arg("-pthread");
            }
            if trap_runtime {
                runtime.arg("-DTZ_TRAP_BOUNDARY");
            }
            if stack_runtime {
                runtime.arg("-DTZ_STACK_GUARD");
            }
            // M19: only a unit with a C runtime that reports (tzroutine.c, cpu.c, mainthread-darwin.c). A unit
            // of io.c alone keeps its arguments, which are the ones of the prebuilt object.
            if report_runtime && (tzroutine_runtime || cpu_runtime || main_thread_runtime) {
                runtime.arg("-DTZ_REPORT_OSLOG");
            }
            if async_preempt {
                runtime.arg("-DTZ_ASYNC_PREEMPT");
            }
            if objc_pools {
                runtime.arg(OBJC_POOLS_DEFINE);
            }
            if os_version_runtime {
                runtime.arg("-DTZ_OS_VERSION");
            }
            if executable_path_runtime {
                runtime.arg("-DTZ_OS_EXECUTABLE_PATH");
            }
            if map_runtime {
                runtime.arg("-DTZ_OS_MAP");
            }
            if platform.windows() {
                let cf = effective_cf_guard_for(
                    platform,
                    options.target,
                    options.emit,
                    options.cf_guard,
                    cfg!(windows),
                    &tool("TSUZURI_CLANG", "clang"),
                );
                runtime.args(windows_c_cfguard_args(cf));
            }
            // The runtime has no debug information, like the stack guard below: stepping never
            // stops in it, and the program's DWARF is the compiler's unit alone, whose version a
            // runtime unit at Clang's default (DWARF 5) would otherwise raise when merged (G16).
            if merge_runtime_ir {
                // `zig cc` adds its own `-c` to a `-S` compile, and then reports it as unused.
                runtime.args(["-S", "-emit-llvm", "-Wno-unused-command-line-argument"]);
            } else if windows_trap_object {
                // `zig cc` enables `-fsanitize=undefined` at `-O0`, whose runtime symbols an `-O1`/`-O3`
                // or MSVC host link does not carry; a shipped trap-return object stays self-contained.
                runtime.args(["-emit-llvm", "-fno-sanitize=undefined"]);
            }
            if options.cpu == Cpu::Native {
                runtime.arg(native_cpu_flag(platform.arch_name())?);
            }
            if gc_sections {
                runtime.args(["-ffunction-sections", "-fdata-sections"]);
            }
            if options.cache && !merge_runtime_ir {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                let cached = compile_runtime_object(
                    "native-c",
                    &source,
                    "runtime.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    RUNTIME_OBJECT_HINT,
                    &mut messages,
                )?;
                stage_runtime_object(&cached, &runtime_object, "stage native runtime")?;
            } else {
                runtime.arg(&runtime_source).arg("-o").arg(&runtime_object);
                collect_message(
                    &mut messages,
                    run_tool(
                        &mut runtime,
                        &cross_hint(
                            platform,
                            "native runtime requires Clang and the platform C/OS SDK headers",
                        ),
                    )?,
                );
            }
            if merge_runtime_ir {
                let combined = temporary.path.join("combined.ll");
                let bitcode = options.emit == Emit::Bitcode;
                let mut linker = Command::new(if bitcode {
                    lto::llvm_link_tool()
                } else {
                    tool("TSUZURI_LLVM_LINK", "llvm-link")
                });
                // The program's own file comes first: `--internalize` leaves its symbols alone and hides
                // the runtime's, so only the program's public ABI stays visible to a host.
                linker.arg(&ir).arg(&runtime_object);
                if bitcode {
                    linker.arg("--internalize");
                }
                linker.arg("-S").arg("-o").arg(&combined);
                collect_message(
                    &mut messages,
                    run_tool(
                        &mut linker,
                        if bitcode {
                            "bitcode with the C runtime requires llvm-link matching Clang; set TSUZURI_LLVM_LINK, or put llvm-link next to Clang"
                        } else {
                            "macOS debug objects with the C runtime require llvm-link matching Clang; set TSUZURI_LLVM_LINK"
                        },
                    )?,
                );
                lto::check_kept_exports(&combined, &kept_exports)?;
                ir = combined;
            }
        }
        let stack_source = temporary.path.join("stack.c");
        let mut stack_object = temporary.path.join("stack.o");
        if stack_runtime {
            fs::write(&stack_source, include_str!("runtime/stack.c"))
                .map_err(|error| io_error("write stack runtime", &stack_source, error))?;
        }
        let backtrace_source = temporary.path.join("backtrace.c");
        let mut backtrace_object = temporary.path.join("backtrace.o");
        if backtrace_runtime {
            fs::write(&backtrace_source, include_str!("runtime/backtrace.c"))
                .map_err(|error| io_error("write backtrace runtime", &backtrace_source, error))?;
        }
        if backtrace_runtime && options.debug_info {
            // Its own object without debug information, like the stack guard's below.
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .args(["-std=c11", "-c", "-O1"])
                .args(compile_args(platform, macos_choice))
                .args(sdk_args(platform)?);
            let hint = cross_hint(
                platform,
                "native runtime requires Clang and the platform C/OS SDK headers",
            );
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                backtrace_object = compile_runtime_object(
                    "backtrace-debug",
                    include_str!("runtime/backtrace.c"),
                    "backtrace.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    &hint,
                    &mut messages,
                )?;
            } else {
                runtime
                    .arg(&backtrace_source)
                    .arg("-o")
                    .arg(&backtrace_object);
                collect_message(&mut messages, run_tool(&mut runtime, &hint)?);
            }
        }
        if stack_runtime && options.debug_info {
            // Its own object, without debug information: the guard is not source a debugger should show.
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .args(["-std=c11", "-c", "-O1"])
                .args(compile_args(platform, macos_choice))
                .args(sdk_args(platform)?);
            if report_runtime {
                runtime.arg("-DTZ_REPORT_OSLOG");
            }
            let hint = cross_hint(
                platform,
                "native runtime requires Clang and the platform C/OS SDK headers",
            );
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                stack_object = compile_runtime_object(
                    "stack-debug",
                    include_str!("runtime/stack.c"),
                    "stack.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    &hint,
                    &mut messages,
                )?;
            } else {
                runtime.arg(&stack_source).arg("-o").arg(&stack_object);
                collect_message(&mut messages, run_tool(&mut runtime, &hint)?);
            }
        }
        // M19: the report destination of an Apple executable is an object of its own in every build, so that
        // the runtime cache (or a distribution's prebuilt object) saves the compile of <os/log.h>.
        let mut report_object = temporary.path.join(format!("{REPORT_UNIT}.o"));
        if report_runtime {
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .args(["-std=c11", "-c", "-O1"])
                .args(compile_args(platform, macos_choice))
                .args(sdk_args(platform)?);
            let hint = cross_hint(
                platform,
                "native runtime requires Clang and the platform C/OS SDK headers",
            );
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                report_object = compile_runtime_object(
                    REPORT_UNIT,
                    include_str!("runtime/oslog-darwin.c"),
                    "oslog-darwin.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    &hint,
                    &mut messages,
                )?;
            } else {
                let report_source = temporary.path.join("oslog-darwin.c");
                fs::write(&report_source, include_str!("runtime/oslog-darwin.c"))
                    .map_err(|error| io_error("write report runtime", &report_source, error))?;
                runtime.arg(&report_source).arg("-o").arg(&report_object);
                collect_message(&mut messages, run_tool(&mut runtime, &hint)?);
            }
        }
        let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
        let wasi_object = temporary.path.join("wasi.o");
        if wasi_runtime {
            let source = temporary.path.join("wasi.c");
            let text = if arguments_runtime {
                format!(
                    "{}\n{}",
                    include_str!("runtime/os-wasi.c"),
                    include_str!("runtime/arguments.c")
                )
            } else {
                include_str!("runtime/os-wasi.c").to_owned()
            };
            fs::write(&source, &text)
                .map_err(|error| io_error("write WASI runtime", &source, error))?;
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime.args([
                "--target=wasm32-unknown-unknown",
                "-std=c11",
                "-ffreestanding",
                "-fno-builtin",
                "-fno-stack-protector",
                "-mbulk-memory",
                "-c",
            ]);
            if wasi_command {
                runtime.arg("-DTZ_WASI_START");
                if llvm::exit_code_entry(module) {
                    runtime.arg("-DTZ_WASI_EXIT_CODE");
                }
            }
            if os_version_runtime {
                runtime.arg("-DTZ_OS_VERSION");
            }
            if executable_path_runtime {
                runtime.arg("-DTZ_OS_EXECUTABLE_PATH");
            }
            if map_runtime {
                runtime.arg("-DTZ_OS_MAP");
            }
            runtime.arg(options.optimization.flag());
            let hint = "the WASI host needs Clang with WebAssembly support";
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                let cached = compile_runtime_object(
                    "wasi",
                    &text,
                    "wasi.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    hint,
                    &mut messages,
                )?;
                stage_runtime_object(&cached, &wasi_object, "stage WASI runtime")?;
            } else {
                runtime.arg(&source).arg("-o").arg(&wasi_object);
                collect_message(&mut messages, run_tool(&mut runtime, hint)?);
            }
        }
        let single_object = temporary.path.join("tzroutine-single.o");
        if tzroutine_single {
            let source = temporary.path.join("tzroutine-single.c");
            fs::write(&source, include_str!("runtime/tzroutine.c")).map_err(|error| {
                io_error("write the one-thread tzroutine runtime", &source, error)
            })?;
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .arg(if options.target == Target::Wasm64 {
                    "--target=wasm64-unknown-unknown"
                } else {
                    "--target=wasm32-unknown-unknown"
                })
                .args([
                    "-std=c11",
                    "-ffreestanding",
                    "-fno-stack-protector",
                    "-mbulk-memory",
                    "-DTZR_SINGLE",
                    "-c",
                ])
                .arg(options.optimization.flag());
            let hint =
                "Channel on WebAssembly needs Clang with WebAssembly and bulk-memory support";
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                let cached = compile_runtime_object(
                    "wasm-tzroutine-single",
                    include_str!("runtime/tzroutine.c"),
                    "tzroutine-single.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    hint,
                    &mut messages,
                )?;
                stage_runtime_object(
                    &cached,
                    &single_object,
                    "stage the one-thread tzroutine runtime",
                )?;
            } else {
                runtime.arg(&source).arg("-o").arg(&single_object);
                collect_message(&mut messages, run_tool(&mut runtime, hint)?);
            }
        }
        let jspi_object = temporary.path.join("tzroutine-jspi.o");
        if tzroutine_jspi {
            let text = tzroutine_jspi_source();
            let source = temporary.path.join("tzroutine-jspi.c");
            fs::write(&source, &text)
                .map_err(|error| io_error("write the tzroutine runtime of JSPI", &source, error))?;
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .args([
                    "--target=wasm32-unknown-unknown",
                    "-std=c11",
                    "-ffreestanding",
                    "-fno-stack-protector",
                    "-mbulk-memory",
                    "-DTZR_JSPI",
                    "-c",
                ])
                .arg(options.optimization.flag());
            let hint =
                "tzroutine on WebAssembly needs Clang with WebAssembly and bulk-memory support";
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                let cached = compile_runtime_object(
                    "wasm-tzroutine-jspi",
                    &text,
                    "tzroutine-jspi.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    hint,
                    &mut messages,
                )?;
                stage_runtime_object(&cached, &jspi_object, "stage the tzroutine runtime of JSPI")?;
            } else {
                runtime.arg(&source).arg("-o").arg(&jspi_object);
                collect_message(&mut messages, run_tool(&mut runtime, hint)?);
            }
        }
        let threads_object = temporary.path.join("threads.o");
        if options.wasm_threads {
            let source = temporary.path.join("threads.c");
            fs::write(&source, include_str!("runtime/task-wasm-threads.c"))
                .map_err(|error| io_error("write WASM thread runtime", &source, error))?;
            let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
            runtime
                .args([
                    "--target=wasm32-unknown-unknown",
                    "-std=c11",
                    "-ffreestanding",
                    "-fno-stack-protector",
                    "-matomics",
                    "-mbulk-memory",
                    "-c",
                ])
                .arg(options.optimization.flag());
            let hint = "WASM threads require Clang atomics and bulk-memory support";
            if options.cache {
                let args: Vec<_> = runtime.get_args().map(OsStr::to_owned).collect();
                let cached = compile_runtime_object(
                    "wasm-threads",
                    include_str!("runtime/task-wasm-threads.c"),
                    "threads.c",
                    &args,
                    &temporary.path,
                    clang_identity.as_ref(),
                    hint,
                    &mut messages,
                )?;
                stage_runtime_object(&cached, &threads_object, "stage WASM thread runtime")?;
            } else {
                runtime.arg(&source).arg("-o").arg(&threads_object);
                collect_message(&mut messages, run_tool(&mut runtime, hint)?);
            }
        }
        if unit_objects.is_some() {
            // The units are compiled already: the link reads their objects, and the compile options that no object
            // needs stay out of it.
            clang.arg(options.optimization.flag());
        } else if !fast {
            clang
                .arg("-x")
                .arg("ir")
                .arg("-Wno-override-module")
                .arg(options.optimization.flag());
        }
        if let Some(staged) = &staged_profile {
            clang.args(staged.args());
        }
        if options.debug_info {
            clang.arg("-g");
        }
        if options.target.is_wasm() {
            clang.args(wasm_target_args(&options));
        } else {
            clang.args(compile_args(platform, macos_choice));
            if options.cpu == Cpu::Native {
                clang.args(native_ir_cpu_args(platform.arch_name(), f16, fma)?);
            }
            if gc_sections && !platform.mach_o() {
                clang.args(["-ffunction-sections", "-fdata-sections"]);
            }
            // The run that links reads the target's libraries; a compile of IR alone reads none.
            if options.emit == Emit::Executable && dwarf_sidecar.is_none() {
                clang
                    .args(sdk_args(platform)?)
                    .args(final_link_args(platform)?)
                    .args(subsystem_link_args(
                        options.subsystem,
                        msvc_linker_for(platform),
                    ))
                    .args(windows_hardening_link_args(
                        platform,
                        options.target,
                        options.emit,
                        options.cet_compat,
                        options.cf_guard,
                    ));
            } else {
                clang.args(no_sdk_args(platform));
            }
        }
        if options.emit != Emit::Executable || dwarf_sidecar.is_some() {
            clang.arg("-c");
        }
        if windows_trap_object {
            clang.args(llvm::LINK_BITCODE).arg(&runtime_object);
        }
        // The bitcode carries the summary that a host's ThinLTO link imports from (PR08 D2).
        if options.emit == Emit::Bitcode {
            clang.arg("-flto=thin");
        }
        if unit_objects.is_some() {
            clang.arg(&module_input);
        } else {
            clang.arg(if fast { &object } else { &ir });
        }
        clang.arg("-o").arg(
            if matches!(options.emit, Emit::Wasm | Emit::Shared)
                || dwarf_sidecar.is_some()
                || ((options.wasm_threads || wasi_runtime || tzroutine_single || tzroutine_jspi)
                    && options.emit == Emit::Object)
                || (native_runtime
                    && options.emit == Emit::Object
                    && !merge_debug_ir
                    && !windows_trap_object)
            {
                &object
            } else {
                &artifact
            },
        );
        if options.emit == Emit::Executable && !platform.windows() && dwarf_sidecar.is_none() {
            clang.arg("-lm");
        }
        // `-x` drops the local symbols and keeps the global ones; Windows links are left as they are.
        if options.strip && options.emit == Emit::Executable && !platform.windows() {
            clang.arg("-Wl,-x");
        }
        if gc_sections {
            clang.args(dead_strip_args(platform));
            for function in module.functions.iter().filter(|function| function.exported) {
                if platform.mach_o() {
                    clang.arg(format!("-Wl,-u,_tz_{}", function.name));
                } else if !platform.windows() {
                    clang.arg(format!("-Wl,-u,tz_{}", function.name));
                }
            }
        }
        if options.emit == Emit::Executable && runtime_objects && !numeric_objects.is_empty() {
            clang.args(["-x", "none"]).args(&numeric_objects);
        }
        if native_runtime && options.emit == Emit::Executable && dwarf_sidecar.is_none() {
            clang.args(["-x", "none"]).arg(&runtime_object);
            if (tzroutine_runtime || net_runtime || trap_runtime) && !platform.windows() {
                clang.arg("-pthread");
            }
            // gpu.c loads a WebGPU library with dlopen, which older glibc keeps in libdl.
            if gpu_runtime && platform.linux() {
                clang.args(["-pthread", "-ldl"]);
            }
            // The runtime also asks for it with a default-library request, which not every linker honors.
            if net_runtime && platform.windows() {
                clang.arg("-lws2_32");
            }
            if os_runtime && platform.windows() {
                clang.arg("-lbcrypt");
            }
        }
        if stack_runtime && dwarf_sidecar.is_none() {
            if options.debug_info {
                clang.args(["-x", "none"]).arg(&stack_object);
            } else {
                // The same Clang run compiles the guard, which costs far less than a process of its own.
                clang.args(["-x", "c", "-std=c11"]).arg(&stack_source);
                // M19: the overflow report of an Apple executable asks oslog-darwin.c where it goes.
                if report_runtime {
                    clang.arg("-DTZ_REPORT_OSLOG");
                }
            }
            clang.arg("-pthread");
        }
        if backtrace_runtime && dwarf_sidecar.is_none() {
            if options.debug_info {
                clang.args(["-x", "none"]).arg(&backtrace_object);
            } else {
                clang.args(["-x", "c", "-std=c11"]).arg(&backtrace_source);
            }
        }
        if report_runtime && dwarf_sidecar.is_none() {
            clang.args(["-x", "none"]).arg(&report_object);
        }
        if options.emit == Emit::Executable && dwarf_sidecar.is_none() {
            links.add_to(&mut clang, link_extras)?;
            if let Some((res_path, _)) = &staged_resources {
                clang.args(["-x", "none"]).arg(res_path);
            }
        }
        if options.emit == Emit::Executable
            && let Some(pdb) = &pdb
        {
            clang.args(pdb_link_args(&staged_pdb, pdb, &temporary.path)?);
        }
        if fast
            && (options.emit == Emit::Object || options.target.is_wasm() || dwarf_sidecar.is_some())
        {
            // The translated object is the output, and with the C runtime it is merged below; or it is
            // what the debug link below or the link of the module reads, so that no compile of it remains.
            if options.emit == Emit::Object && !native_runtime {
                fs::rename(&object, &artifact)
                    .map_err(|error| io_error("write object", &artifact, error))?;
            }
        } else if unit_objects.is_some() && !units_linked_by_clang {
            // The units are compiled; the step that follows links their objects.
        } else {
            let mut clang_hint = linker_hint(cross_hint(
                platform,
                "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable",
            ));
            if native_runtime && options.emit == Emit::Bitcode {
                // A Clang that cannot read the IR that llvm-link wrote belongs to another LLVM than llvm-link does.
                clang_hint.push_str("; the IR was merged by llvm-link, which must come from the same LLVM as Clang: set TSUZURI_LLVM_LINK");
            }
            let clang_hint = match &staged_profile {
                Some(staged) => staged.hint(clang_hint),
                None => clang_hint,
            };
            let clang_output =
                run_tool(&mut clang, &clang_hint).map_err(|error| match &staged_profile {
                    Some(staged) => staged.clang_error(error),
                    None => error,
                })?;
            collect_message(
                &mut messages,
                match &staged_profile {
                    Some(staged) => staged.clang_output(clang_output),
                    None => clang_output,
                },
            );
            if options.emit == Emit::Bitcode {
                lto::check_bitcode(&artifact, &tool("TSUZURI_CLANG", "clang"))?;
            }
        }
        if let Some(symbols) = &shared_symbols {
            link_shared(
                symbols,
                options,
                macos_choice,
                links,
                link_extras,
                (
                    &object,
                    native_runtime.then_some(runtime_object.as_path()),
                    net_runtime,
                    os_runtime,
                ),
                (
                    &artifact,
                    output,
                    &staged_import,
                    pdb.as_deref()
                        .map(|published| (staged_pdb.as_path(), published)),
                ),
                &temporary.path,
                &mut messages,
            )?;
        }
        if dwarf_sidecar.is_some() && options.emit == Emit::Shared {
            let mut symbols = Command::new(tool("TSUZURI_DSYMUTIL", "dsymutil"));
            symbols
                .arg("--flat")
                .arg(&artifact)
                .arg("-o")
                .arg(&staged_dwarf);
            collect_message(
                &mut messages,
                run_tool(
                    &mut symbols,
                    "macOS debug shared libraries require dsymutil; set TSUZURI_DSYMUTIL",
                )?,
            );
        } else if dwarf_sidecar.is_some() {
            let mut linker = Command::new(tool("TSUZURI_CLANG", "clang"));
            linker
                .args(target_args(platform, macos_choice))
                .args(sdk_args(platform)?)
                .args(final_link_args(platform)?)
                .arg(&module_input)
                .args(["-g", "-lm"]);
            // The link of an instrumented program reads Clang's profile runtime, which the compile did not.
            if let Some(staged) = staged_profile
                .as_ref()
                .filter(|staged| staged.instruments())
            {
                linker.arg(staged.flag());
            }
            if native_runtime {
                linker.arg(&runtime_object);
                if tzroutine_runtime || net_runtime || trap_runtime {
                    linker.arg("-pthread");
                }
                if gpu_runtime && platform.linux() {
                    linker.args(["-pthread", "-ldl"]);
                }
            }
            if stack_runtime {
                linker.arg(&stack_object).arg("-pthread");
            }
            if backtrace_runtime {
                linker.arg(&backtrace_object);
            }
            if report_runtime {
                linker.arg(&report_object);
            }
            links.add_to(&mut linker, link_extras)?;
            linker.arg("-o").arg(&artifact);
            let linked = run_tool(
                &mut linker,
                &linker_hint(cross_hint(
                    platform,
                    "native debug executables require the Clang linker",
                )),
            )?;
            // The link of an instrumented program is where Apple's linker notes the alignment of the profile sections.
            collect_message(
                &mut messages,
                match &staged_profile {
                    Some(staged) => staged.clang_output(linked),
                    None => linked,
                },
            );
            let mut symbols = Command::new(tool("TSUZURI_DSYMUTIL", "dsymutil"));
            symbols
                .arg("--flat")
                .arg(&artifact)
                .arg("-o")
                .arg(&staged_dwarf);
            collect_message(
                &mut messages,
                run_tool(
                    &mut symbols,
                    "macOS debug executables require dsymutil; set TSUZURI_DSYMUTIL",
                )?,
            );
        }
        if (native_runtime || unit_objects.is_some())
            && options.emit == Emit::Object
            && !merge_debug_ir
            && !windows_trap_object
        {
            let mut linker = Command::new(tool("TSUZURI_CLANG", "clang"));
            linker
                .args(target_args(platform, macos_choice))
                .args(no_sdk_args(platform))
                .args(link_args(platform))
                .args(["-r", "-nostdlib"]);
            if platform.mach_o() {
                linker.arg("-Wl,-keep_private_externs");
            }
            if platform.linux_kernel() {
                linker.arg("-no-pie");
            }
            linker.arg(&module_input);
            if native_runtime {
                linker.arg(&runtime_object);
            }
            linker.arg("-o").arg(&artifact);
            collect_message(
                &mut messages,
                run_tool(
                    &mut linker,
                    &cross_hint(
                        platform,
                        "the native linker must support relocatable object linking for the C runtime",
                    ),
                )?,
            );
            // What was `internal` is `hidden` in the units, and `hidden` is for the link inside this object.
            if unit_objects.is_some() {
                let localizer = units::localizer(platform).ok_or_else(|| {
                    driver_error_of(DiagnosticKind::ToolchainMissingFeature,
                        "an object built from codegen units needs nmedit (macOS) or objcopy; set TSUZURI_NMEDIT or TSUZURI_OBJCOPY, or TSUZURI_CODEGEN_UNITS=single",
                    )
                })?;
                units::localize(
                    &localizer,
                    platform,
                    &unit_symbols,
                    &artifact,
                    &temporary.path,
                    "making the symbols of the units local needs nmedit (macOS) or objcopy; set TSUZURI_NMEDIT or TSUZURI_OBJCOPY",
                    &mut messages,
                )?;
            }
        }
        if (options.wasm_threads || wasi_runtime || tzroutine_single || tzroutine_jspi)
            && options.emit == Emit::Object
        {
            let mut linker = Command::new(tool("TSUZURI_WASM_LD", "wasm-ld"));
            linker.arg("-r").arg(&object);
            if options.target == Target::Wasm64 {
                linker.arg("-mwasm64");
            }
            if options.wasm_threads {
                linker.arg(&threads_object);
            }
            if tzroutine_single {
                linker.arg(&single_object);
            }
            if tzroutine_jspi {
                linker.arg(&jspi_object);
            }
            if wasi_runtime {
                linker.arg(&wasi_object);
            }
            linker.arg("-o").arg(&artifact);
            collect_message(
                &mut messages,
                run_tool(
                    &mut linker,
                    "WASM threads, the WASI host and the tzroutine runtimes require wasm-ld relocatable linking",
                )?,
            );
        }
        if options.emit == Emit::Wasm {
            let mut linker = Command::new(tool("TSUZURI_WASM_LD", "wasm-ld"));
            linker.args(&numeric_objects);
            linker
                .arg("--no-entry")
                .arg("--stack-first")
                .arg("-z")
                .arg(format!("stack-size={stack_size}"))
                .arg(format!("--max-memory={max_memory}"));
            if options.target == Target::Wasm64 {
                linker.arg("-mwasm64");
            }
            if options.wasm_threads {
                linker
                    .args([
                        "--shared-memory",
                        "--import-memory",
                        "--export-memory",
                        "--export=__stack_pointer",
                        "--export=tsuzuri_thread_stack_alloc",
                        "--export=tsuzuri_thread_stack_size",
                        "--export=tsuzuri_thread_stack_probe",
                        "--export=tsuzuri_thread_heap_live_bytes",
                        "--export=tsuzuri_thread_entry",
                        "--export=tsuzuri_threads_init",
                        "--export=tsuzuri_threads_control",
                    ])
                    .arg(&threads_object);
            }
            if stack_checks && options.wasm_threads {
                linker.args(["--export=tsuzuri_stack_base", "--export=tsuzuri_stack_top"]);
            }
            if tzroutine_single {
                linker.arg(&single_object);
            }
            // TZ09: the glue starts a G with tsuzuri_tz_entry and fires the timers with tsuzuri_tz_fire.
            if tzroutine_jspi {
                linker
                    .arg(&jspi_object)
                    .args(["--export=tsuzuri_tz_entry", "--export=tsuzuri_tz_fire"]);
            }
            if !options.debug_info {
                linker.arg("--strip-all");
            }
            if debug_import {
                linker.arg("--export-memory");
            }
            if callback_table {
                linker.arg("--export-table");
            }
            if llvm::uses_host_abi(module)
                || io_runtime
                || os_runtime
                || (options.wasm_net && net_runtime)
                || options.allocator == llvm::Allocator::Counting
            {
                linker.args([
                    "--export=tsuzuri_alloc",
                    "--export=tsuzuri_free",
                    "--export-memory",
                ]);
            }
            // F13: a counting module reports its counts; a host allocator manages the memory
            // above `__heap_base`.
            if options.allocator == llvm::Allocator::Counting {
                linker.arg("--export=tsuzuri_alloc_stats");
            }
            if options.allocator == llvm::Allocator::Host {
                linker.args(["--export=__heap_base", "--export-memory"]);
            }
            if wasi_runtime {
                linker.arg(&wasi_object);
            }
            if llvm::io_entry(module) || llvm::main_entry(module) {
                linker.arg("--export=tsuzuri_main");
            }
            if options.trap_info {
                linker.arg("--export=tsuzuri_trap_site");
            }
            if options.overflow_report {
                linker.args([
                    "--export=tsuzuri_overflow_count",
                    "--export=tsuzuri_overflow_hit",
                ]);
            }
            for function in &module.functions {
                if function.exported {
                    linker.arg(format!("--export=tz_{}", function.name));
                }
            }
            if staged_profile
                .as_ref()
                .is_some_and(profile::PreparedProfile::instruments_wasm)
            {
                linker.args(profile::WASM_LINK_ARGS);
            }
            linker.arg(&module_input).arg("-o").arg(&artifact);
            collect_message(
                &mut messages,
                run_tool(
                    &mut linker,
                    &wasm_link_hint(
                        "install LLVM LLD or set TSUZURI_WASM_LD to the wasm-ld executable",
                        options.wasm_max_memory,
                        options.wasm_stack_size,
                    ),
                )?,
            );
            if options.wasm_opt {
                run_wasm_opt(
                    &artifact,
                    &temporary.path,
                    options.wasm_simd,
                    options.wasm_tail_call,
                    &mut messages,
                )?;
            }
        }
    }
    let sidecars: Vec<_> = sidecar
        .as_ref()
        .map(|path| (&staged_sidecar, path))
        .into_iter()
        .chain(
            overflow_sidecar
                .as_ref()
                .map(|path| (&staged_overflow, path)),
        )
        .chain(dwarf_sidecar.as_ref().map(|path| (&staged_dwarf, path)))
        .chain(import_library.as_ref().map(|path| (&staged_import, path)))
        .chain(pdb.as_ref().map(|path| (&staged_pdb, path)))
        .chain(profile_writer.as_ref().map(|path| (&staged_writer, path)))
        .collect();
    if !cache_hit && let Some((cache, key)) = &cache {
        let _cache_time = crate::timings::Phase::start("cache");
        if let Err(error) = cache.store(key, &cache_paths, &messages) {
            messages.push(format!("build cache write failed: {error}"));
        }
    }
    publish_outputs(project, &artifact, output, &sidecars, &mut temporary)?;
    units::remove_files(&temporary.path.join("units"));
    temporary.close()?;
    Ok((messages, trap_sites, overflow_sites))
}

/// W35: whether a Windows `Emit::Object` build embeds `src/runtime/trap.c` alone, merged as bitcode.
fn windows_trap_only_object(
    windows: bool,
    emit: Emit,
    trap_runtime: bool,
    other_native_runtime: bool,
) -> bool {
    windows && emit == Emit::Object && trap_runtime && !other_native_runtime
}

/// The C names a shared library exports: the header's entry points that the IR defines.
pub(crate) fn shared_exports(ir: &str, module: &CheckedModule, trap_return: bool) -> Vec<String> {
    let defined = |symbol: &str| {
        let call = format!("@{symbol}(");
        ir.lines().any(|line| {
            line.starts_with("define ")
                && line.contains(&call)
                && !line.contains(" internal ")
                && !line.contains(" hidden ")
        })
    };
    let mut symbols: Vec<String> = module
        .functions
        .iter()
        .filter(|function| function.exported)
        .flat_map(|function| {
            let mut names = vec![format!("tz_{}", function.name)];
            if trap_return {
                names.push(format!("tsuzuri_try_{}", function.name));
            }
            names
        })
        .collect();
    for symbol in [
        "tsuzuri_alloc",
        "tsuzuri_alloc_stats",
        "tsuzuri_free",
        "tsuzuri_main",
    ] {
        if defined(symbol) {
            symbols.push(symbol.to_owned());
        }
    }
    for elem in crate::abi::TensorElement::ALL {
        let symbol = format!("tsuzuri_free_tensor_{}", elem.name());
        if defined(&symbol) {
            symbols.push(symbol);
        }
    }
    symbols.sort();
    symbols
}

/// W05: the module-definition file of a Windows DLL: its file name, so that the import library
/// names the DLL that is published, and the exports of `shared_exports`.
fn module_definition(library: &str, symbols: &[String]) -> String {
    let mut text = format!("LIBRARY \"{library}\"\nEXPORTS\n");
    for symbol in symbols {
        text.push_str(&format!("    {symbol}\n"));
    }
    text
}

/// Links the object of `--emit shared` (E13 Phase 2, W05) into a shared library that exports only the
/// public C ABI and resolves every symbol at link time, like an executable.
#[allow(clippy::too_many_arguments)]
fn link_shared(
    symbols: &[String],
    options: BuildOptions,
    macos_choice: MacosChoice,
    links: &LinkInputs,
    link_extras: LinkExtras<'_>,
    (object, runtime, net_runtime, os_runtime): (&Path, Option<&Path>, bool, bool),
    (artifact, output, staged_import, pdb): (&Path, &Path, &Path, Option<(&Path, &Path)>),
    temporary: &Path,
    messages: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    let file_name = output
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("library");
    let platform = options.platform();
    let clang_program = tool("TSUZURI_CLANG", "clang");
    let mut linker = Command::new(&clang_program);
    if platform.windows() {
        linker.args(compile_args(platform, macos_choice));
    } else {
        linker.args(target_args(platform, macos_choice));
    }
    linker
        .args(sdk_args(platform)?)
        .args(final_link_args(platform)?)
        .args(windows_hardening_link_args_for(
            platform,
            options.target,
            options.emit,
            options.cet_compat,
            options.cf_guard,
            cfg!(windows),
            &clang_program,
        ));
    if platform.windows() {
        let def_path = temporary.join("exports.def");
        fs::write(&def_path, module_definition(file_name, symbols))
            .map_err(|error| io_error("write module definition", &def_path, error))?;
        let msvc_style = platform.msvc() && !bundled_launcher(&clang_program);
        linker.arg("-shared");
        if options.debug_info {
            linker.arg("-g");
        }
        if msvc_style {
            let mut def_arg = OsString::from("/DEF:");
            def_arg.push(&def_path);
            let mut implib_arg = OsString::from("/IMPLIB:");
            implib_arg.push(staged_import);
            linker
                .arg("-Xlinker")
                .arg(def_arg)
                .arg("-Xlinker")
                .arg(implib_arg);
            if let Some((staged_pdb, published_pdb)) = pdb {
                linker.args(pdb_link_args(staged_pdb, published_pdb, temporary)?);
            }
        } else {
            let mut implib_arg = OsString::from("--out-implib=");
            implib_arg.push(staged_import);
            linker.arg("-Xlinker").arg(implib_arg);
        }
        linker.args(["-x", "none"]).arg(object);
        if !msvc_style {
            linker.arg(&def_path);
        }
        if let Some(runtime) = runtime {
            linker.arg(runtime);
            if net_runtime {
                linker.arg("-lws2_32");
            }
            if os_runtime {
                linker.arg("-lbcrypt");
            }
        }
    } else {
        let list = temporary.join("exports.txt");
        if platform.mach_o() {
            let text: String = symbols
                .iter()
                .map(|symbol| format!("_{symbol}\n"))
                .collect();
            fs::write(&list, text).map_err(|error| io_error("write export list", &list, error))?;
            let mut exported = OsString::from("-Wl,-exported_symbols_list,");
            exported.push(&list);
            linker
                .arg("-dynamiclib")
                .arg(exported)
                .arg(format!("-Wl,-install_name,@rpath/{file_name}"));
        } else {
            let text = format!(
                "{{\n  global:\n{}  local: *;\n}};\n",
                symbols
                    .iter()
                    .map(|symbol| format!("    {symbol};\n"))
                    .collect::<String>()
            );
            fs::write(&list, text).map_err(|error| io_error("write export list", &list, error))?;
            let mut script = OsString::from("-Wl,--version-script=");
            script.push(&list);
            linker
                .arg("-shared")
                .arg(script)
                .arg(format!("-Wl,-soname,{file_name}"))
                .arg("-Wl,--no-undefined");
        }
        if options.debug_info {
            linker.arg("-g");
        }
        linker.args(["-x", "none"]).arg(object);
        if let Some(runtime) = runtime {
            linker.arg(runtime).arg("-pthread");
            // The runtime may load a WebGPU library with dlopen, which older glibc keeps in libdl.
            if platform.linux() {
                linker.arg("-ldl");
            }
        }
        linker.arg("-lm");
    }
    links.add_to(&mut linker, link_extras)?;
    linker.arg("-o").arg(artifact);
    collect_message(
        messages,
        run_tool(
            &mut linker,
            &linker_hint(cross_hint(
                platform,
                "shared libraries require the Clang linker; unresolved extern symbols need --link, -l or -L",
            )),
        )?,
    );
    Ok(())
}

/// Writes the bindings of `--emit bindings-js` (E13) and their declarations without LLVM.
fn build_bindings(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
) -> Result<(), Diagnostic> {
    if let Some(error) = bindings_output_error(options.emit, output) {
        return Err(error);
    }
    if !module.functions.iter().any(|function| function.exported) {
        return Err(driver_error_of(
            DiagnosticKind::EntryPointMissing,
            "bindings need at least one 'export def' entry point",
        ));
    }
    let declarations = (options.emit == Emit::BindingsJs).then(|| bindings_sidecar_path(output));
    protect_sources(project, output)?;
    if let Some(declarations) = &declarations {
        protect_sources(project, declarations)?;
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create output directory", parent, error))?;
    let mut temporary = TemporaryDirectory::new(parent)?;
    let artifact = temporary.path.join("artifact");
    let staged = temporary.path.join("declarations");
    let flavor = if options.wasm_threads {
        crate::bindings::JsFlavor::Threads
    } else if options.wasm_jspi {
        crate::bindings::JsFlavor::Jspi
    } else {
        crate::bindings::JsFlavor::Single
    };
    if options.emit == Emit::BindingsJs {
        crate::bindings::validate_wasm_imports(module)?;
    }
    // TZ09: the glue of a module that spawns runs its tzroutines with JSPI, as the module's build does.
    if options.emit == Emit::BindingsJs && llvm::spawns(module) {
        if options.wasm_threads {
            return Err(driver_error_of(
                DiagnosticKind::OptionConflict,
                "tzroutine cannot be combined with --wasm-feature threads: the tzroutine runtime has no WebAssembly threads backend",
            ));
        }
        if !options.wasm_jspi {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresOption,
                "tzroutine on WebAssembly needs --wasm-feature jspi",
            ));
        }
    }
    // The file stem names the shared library of the native bindings, and the C++ header includes
    // the C header of the same stem.
    let stem = output
        .file_stem()
        .and_then(OsStr::to_str)
        .expect("bindings_output_error checked the file name");
    if matches!(
        options.emit,
        Emit::BindingsCs | Emit::BindingsCpp | Emit::BindingsSwift
    ) {
        let types = module.types();
        if let Some(function) = module.functions.iter().find(|function| {
            function.exported
                && crate::abi::uses_tensor_abi(
                    &function.signature.parameters,
                    &function.signature.result,
                    &types,
                )
        }) {
            return Err(Diagnostic::of(
                DiagnosticKind::UnsupportedExportSignature,
                "Tensor and Tensor.View exports are supported by '--emit header' and '--emit bindings-py'; other host binding generators do not wrap strided tensors",
                function.span,
            ));
        }
    }
    let text = match options.emit {
        Emit::BindingsCs => crate::bindings::csharp(module, stem, options.trap_return),
        Emit::BindingsPy => crate::bindings::python(module, stem, options.trap_return),
        Emit::BindingsCpp => crate::bindings::cpp(module, stem, options.trap_return),
        Emit::BindingsSwift => crate::bindings::swift(module, stem, options.trap_return),
        // A module that reaches no socket has no `tsuzuri_net` import and exports no allocator for one, so it gets the glue
        // of `--wasm-feature jspi` alone, which needs no Node.js modules.
        _ if options.wasm_net && crate::llvm::reaches_net(module) => {
            crate::bindings::javascript_with_net(module)
        }
        _ => crate::bindings::javascript_for(module, flavor),
    };
    fs::write(&artifact, text).map_err(|error| io_error("write output", &artifact, error))?;
    let mut sidecars = Vec::new();
    if let Some(declarations) = &declarations {
        fs::write(&staged, crate::bindings::declarations_for(module, flavor))
            .map_err(|error| io_error("write bindings declarations", &staged, error))?;
        sidecars.push((&staged, declarations));
    }
    publish_outputs(project, &artifact, output, &sidecars, &mut temporary)?;
    temporary.close()
}

fn publish_outputs(
    project: &Project,
    artifact: &Path,
    output: &Path,
    sidecars: &[(&PathBuf, &PathBuf)],
    temporary: &mut TemporaryDirectory,
) -> Result<(), Diagnostic> {
    protect_sources(project, output)?;
    let mut published = Vec::new();
    let result = (|| {
        for (index, (staged, sidecar)) in sidecars.iter().enumerate() {
            protect_sources(project, sidecar)?;
            let backup = temporary.path.join(format!("previous-sidecar-{index}"));
            let previous = match fs::symlink_metadata(sidecar) {
                Ok(_) => {
                    fs::hard_link(sidecar, &backup)
                        .map_err(|error| io_error("back up output sidecar", sidecar, error))?;
                    true
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(io_error("inspect output sidecar", sidecar, error)),
            };
            fs::rename(staged, sidecar)
                .map_err(|error| io_error("publish output sidecar", sidecar, error))?;
            published.push((*sidecar, backup, previous));
        }
        fs::rename(artifact, output).map_err(|error| io_error("publish output", output, error))
    })();
    if let Err(error) = result {
        for (sidecar, backup, previous) in published.into_iter().rev() {
            let restored = if previous {
                fs::rename(backup, sidecar)
            } else {
                fs::remove_file(sidecar)
            };
            if let Err(restore_error) = restored {
                temporary.removed = true;
                return Err(driver_error_of(
                    DiagnosticKind::OutputPublicationFailed,
                    format!(
                        "output publication failed ({}) and a sidecar could not be restored ({restore_error}); recovery files remain in '{}'",
                        error.message,
                        temporary.path.display()
                    ),
                ));
            }
        }
        return Err(error);
    }
    Ok(())
}

/// Whether the native executables of this machine link with the MSVC linker (`link.exe`, or
/// `lld-link` with `-fuse-ld=lld`): Windows with any Clang but the bundled launcher, which links
/// with MinGW's `ld.lld` and keeps DWARF only (G14). Their `-g` builds also carry CodeView and get
/// a PDB. The file name is enough: every other Clang, a MinGW distribution's included, gets
/// `--target=<arch>-pc-windows-msvc` from `native_compile_args`, and Clang's MSVC driver links
/// only with `link.exe` or `lld-link`; the launcher alone drops that target for `windows-gnu`.
pub(crate) fn msvc_linker() -> bool {
    cfg!(windows) && !bundled_launcher(&tool("TSUZURI_CLANG", "clang"))
}

/// Whether `clang` is the bundled launcher, which links MinGW and so never an MSVC target.
fn bundled_launcher(clang: &OsStr) -> bool {
    Path::new(clang)
        .file_stem()
        .is_some_and(|stem| stem == "tsuzuri-clang")
}

/// Whether the `-g` output for `platform` also carries CodeView: for an MSVC target on whichever
/// machine builds it, unless the Clang is the launcher, whose targets keep DWARF only.
fn codeview_for(platform: Platform, clang: &OsStr) -> bool {
    platform.msvc() && !bundled_launcher(clang)
}

/// [`msvc_linker`] for a build for `platform`: a MinGW target never links with the MSVC linker.
pub(crate) fn msvc_linker_for(platform: Platform) -> bool {
    platform.msvc() && msvc_linker()
}

/// W09: Clang linker flags selecting the Windows PE subsystem while keeping C `main` as entry.
fn subsystem_link_args(subsystem: Option<Subsystem>, msvc: bool) -> Vec<OsString> {
    match subsystem {
        None | Some(Subsystem::Console) => Vec::new(),
        Some(Subsystem::Windows) if msvc => [
            "-Xlinker",
            "/subsystem:windows",
            "-Xlinker",
            "/entry:mainCRTStartup",
        ]
        .into_iter()
        .map(OsString::from)
        .collect(),
        Some(Subsystem::Windows) => vec![OsString::from("-Wl,--subsystem,windows")],
    }
}

/// W30: whether CET shadow-stack compatibility (`/CETCOMPAT`) can be stamped onto this build.
pub(crate) fn cet_compat_available_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    host_windows: bool,
    clang: &OsStr,
) -> bool {
    target == Target::Native
        && matches!(emit, Emit::Executable | Emit::Shared)
        && host_windows
        && platform.msvc()
        && platform.arch_name() == "x86_64"
        && !bundled_launcher(clang)
}

/// W30: whether Control Flow Guard can be applied to this build.
pub(crate) fn cf_guard_available_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    host_windows: bool,
    clang: &OsStr,
) -> bool {
    if target != Target::Native || !platform.msvc() || bundled_launcher(clang) {
        return false;
    }
    match emit {
        Emit::Executable | Emit::Shared => host_windows,
        Emit::Object | Emit::Llvm => true,
        _ => false,
    }
}

/// W30: validates explicit `--cet-compat` and `--cf-guard` requests (`E2000` `windows_hardening_unavailable`).
pub(crate) fn validate_windows_hardening(
    platform: Platform,
    target: Target,
    emit: Emit,
    cet_compat: Option<bool>,
    cf_guard: Option<CfGuard>,
) -> Result<(), Diagnostic> {
    validate_windows_hardening_for(
        platform,
        target,
        emit,
        cet_compat,
        cf_guard,
        cfg!(windows),
        &tool("TSUZURI_CLANG", "clang"),
    )
}

pub(crate) fn validate_windows_hardening_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    cet_compat: Option<bool>,
    cf_guard: Option<CfGuard>,
    host_windows: bool,
    clang: &OsStr,
) -> Result<(), Diagnostic> {
    if cet_compat == Some(true)
        && !cet_compat_available_for(platform, target, emit, host_windows, clang)
    {
        let message = if target != Target::Native
            || !matches!(emit, Emit::Executable | Emit::Shared)
        {
            "--cet-compat on requires native executable or shared library output (--emit exe or --emit shared)"
        } else if !platform.windows() {
            "--cet-compat on applies only to Windows x86_64 MSVC targets"
        } else if platform.arch_name() != "x86_64" {
            "--cet-compat on requires an x86_64 Windows target; ARM64 Windows does not use /CETCOMPAT"
        } else {
            "--cet-compat on requires the MSVC linker (link.exe or lld-link); the MinGW or bundled toolchain does not support /CETCOMPAT"
        };
        return Err(driver_error_of(
            DiagnosticKind::WindowsHardeningUnavailable,
            message,
        ));
    }
    if matches!(cf_guard, Some(CfGuard::Tables | CfGuard::Checks))
        && !cf_guard_available_for(platform, target, emit, host_windows, clang)
    {
        let mode = if cf_guard == Some(CfGuard::Checks) {
            "checks"
        } else {
            "tables"
        };
        let message = if target != Target::Native
            || !matches!(
                emit,
                Emit::Executable | Emit::Shared | Emit::Object | Emit::Llvm
            ) {
            format!(
                "--cf-guard {mode} requires native executable, shared library, object, or llvm output"
            )
        } else if !platform.windows() {
            format!("--cf-guard {mode} applies only to Windows MSVC targets")
        } else {
            format!(
                "--cf-guard {mode} requires the Windows MSVC toolchain; the MinGW or bundled toolchain does not support Control Flow Guard"
            )
        };
        return Err(driver_error_of(
            DiagnosticKind::WindowsHardeningUnavailable,
            message,
        ));
    }
    Ok(())
}

pub(crate) fn effective_cet_compat_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    cet_compat: Option<bool>,
    host_windows: bool,
    clang: &OsStr,
) -> bool {
    match cet_compat {
        Some(false) => false,
        Some(true) | None => cet_compat_available_for(platform, target, emit, host_windows, clang),
    }
}

pub(crate) fn effective_cf_guard_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    cf_guard: Option<CfGuard>,
    host_windows: bool,
    clang: &OsStr,
) -> CfGuard {
    if !cf_guard_available_for(platform, target, emit, host_windows, clang) {
        return CfGuard::Off;
    }
    cf_guard.unwrap_or(CfGuard::Tables)
}

pub(crate) fn windows_c_cfguard_args(cf_guard: CfGuard) -> &'static [&'static str] {
    match cf_guard {
        CfGuard::Off => &[],
        CfGuard::Tables => &["-Xclang", "-cfguard-no-checks"],
        CfGuard::Checks => &["-Xclang", "-cfguard"],
    }
}

pub(crate) fn windows_hardening_link_args(
    platform: Platform,
    target: Target,
    emit: Emit,
    cet_compat: Option<bool>,
    cf_guard: Option<CfGuard>,
) -> Vec<OsString> {
    windows_hardening_link_args_for(
        platform,
        target,
        emit,
        cet_compat,
        cf_guard,
        cfg!(windows),
        &tool("TSUZURI_CLANG", "clang"),
    )
}

pub(crate) fn windows_hardening_link_args_for(
    platform: Platform,
    target: Target,
    emit: Emit,
    cet_compat: Option<bool>,
    cf_guard: Option<CfGuard>,
    host_windows: bool,
    clang: &OsStr,
) -> Vec<OsString> {
    let mut args = Vec::new();
    if effective_cet_compat_for(platform, target, emit, cet_compat, host_windows, clang) {
        args.extend([OsString::from("-Xlinker"), OsString::from("/CETCOMPAT")]);
    }
    if matches!(emit, Emit::Executable | Emit::Shared)
        && effective_cf_guard_for(platform, target, emit, cf_guard, host_windows, clang)
            != CfGuard::Off
    {
        args.extend([OsString::from("-Xlinker"), OsString::from("/guard:cf")]);
    }
    args
}

/// Reads at most `limit` bytes from `full`, rejecting regular files larger than `limit` before
/// allocating or reading them into memory.
fn read_bounded_resource(
    full: &Path,
    relative: &Path,
    limit: usize,
    over_limit: &str,
    compiled_rc: bool,
) -> Result<Vec<u8>, Diagnostic> {
    let io_fail = |error: io::Error| {
        if compiled_rc {
            io_error("read compiled .res", full, error)
        } else {
            driver_error_of(
                DiagnosticKind::IoFailure,
                format!(
                    "cannot read windows resource '{}': {error}",
                    relative.display()
                ),
            )
        }
    };
    let too_large = || {
        driver_error_of(
            DiagnosticKind::WindowsResourceInvalid,
            format!("'{}' is {over_limit}", relative.display()),
        )
    };
    let file = fs::File::open(full).map_err(io_fail)?;
    let metadata = file.metadata().map_err(io_fail)?;
    if !metadata.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::IoFailure,
            format!(
                "cannot read windows resource '{}': not a regular file",
                relative.display()
            ),
        ));
    }
    if metadata.len() > limit as u64 {
        return Err(too_large());
    }
    let cap = usize::try_from(metadata.len())
        .unwrap_or(limit)
        .min(limit)
        .saturating_add(1);
    let mut bytes = Vec::with_capacity(cap);
    io::Read::take(file, (limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_fail)?;
    if bytes.len() > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

fn push_resource_batch(
    inputs: &mut Vec<(String, Vec<crate::winres::Resource>)>,
    remaining_bytes: &mut usize,
    remaining_records: &mut usize,
    label: String,
    resources: Vec<crate::winres::Resource>,
) -> Result<(), Diagnostic> {
    if resources.len() > *remaining_records {
        return Err(driver_error_of(
            DiagnosticKind::WindowsResourceInvalid,
            format!(
                "merged Windows resources exceed {} entries at {label}",
                crate::winres::MAX_RESOURCE_RECORDS
            ),
        ));
    }
    let mut batch_bytes = 0usize;
    for res in &resources {
        batch_bytes = batch_bytes.saturating_add(res.data.len());
        if batch_bytes > *remaining_bytes {
            return Err(driver_error_of(
                DiagnosticKind::WindowsResourceInvalid,
                format!("merged Windows resources exceed the 64 MiB limit at {label}"),
            ));
        }
    }
    *remaining_records -= resources.len();
    *remaining_bytes -= batch_bytes;
    inputs.push((label, resources));
    Ok(())
}
fn windows_resources(
    project: &Project,
    directory: &Path,
) -> Result<Option<(PathBuf, Vec<u8>)>, Diagnostic> {
    let settings = &project.windows;
    if !settings.has_resources() {
        return Ok(None);
    }
    let root_raw = project
        .root_package
        .as_ref()
        .map_or_else(|| Path::new("."), |package| package.root.as_path());
    let root = crate::cache::real_path(root_raw).unwrap_or_else(|_| root_raw.to_path_buf());
    let invalid = |relative: &Path, detail: String| -> Diagnostic {
        driver_error_of(
            DiagnosticKind::WindowsResourceInvalid,
            format!("'{}' is {detail}", relative.display()),
        )
    };

    let mut inputs = Vec::new();
    let mut remaining_bytes = crate::winres::MAX_INPUT_BYTES;
    let mut remaining_records = crate::winres::MAX_RESOURCE_RECORDS;

    if let Some(manifest_rel) = &settings.manifest {
        let bytes = read_bounded_resource(
            &root.join(manifest_rel),
            manifest_rel,
            crate::winres::MAX_MANIFEST_BYTES.min(remaining_bytes),
            "not a valid manifest: exceeds the 1 MiB limit",
            false,
        )?;
        let res = crate::winres::manifest(&bytes).map_err(|err| invalid(manifest_rel, err))?;
        drop(bytes);
        push_resource_batch(
            &mut inputs,
            &mut remaining_bytes,
            &mut remaining_records,
            "[windows] manifest".to_owned(),
            vec![res],
        )?;
    }
    if let Some(icon_rel) = &settings.icon {
        let bytes = read_bounded_resource(
            &root.join(icon_rel),
            icon_rel,
            remaining_bytes,
            "not an icon file: exceeds the 64 MiB resource budget",
            false,
        )?;
        let res = crate::winres::icon(&bytes).map_err(|err| invalid(icon_rel, err))?;
        drop(bytes);
        push_resource_batch(
            &mut inputs,
            &mut remaining_bytes,
            &mut remaining_records,
            "[windows] icon".to_owned(),
            res,
        )?;
    }
    if let Some((version_text, parts)) = &settings.version {
        let res = crate::winres::version_info(version_text, *parts);
        push_resource_batch(
            &mut inputs,
            &mut remaining_bytes,
            &mut remaining_records,
            "[windows] version".to_owned(),
            vec![res],
        )?;
    }
    for (index, relative) in settings.resources.iter().enumerate() {
        let full = root.join(relative);
        let metadata = fs::metadata(&full).map_err(|error| {
            driver_error_of(
                DiagnosticKind::IoFailure,
                format!(
                    "cannot read windows resource '{}': {error}",
                    relative.display()
                ),
            )
        })?;
        if !metadata.is_file() {
            return Err(driver_error_of(
                DiagnosticKind::IoFailure,
                format!(
                    "cannot read windows resource '{}': not a regular file",
                    relative.display()
                ),
            ));
        }
        let is_rc = relative
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rc"));
        let res_bytes = if is_rc {
            let (program, prefix_args) = resource_compiler(&relative.display().to_string())?;
            let staged_res = directory.join(format!("rc-{index}.res"));
            let abs_rc = crate::cache::real_path(&full).unwrap_or(full);
            let rc_cwd = abs_rc
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(&root);
            let mut cmd = Command::new(&program);
            cmd.current_dir(rc_cwd)
                .args(&prefix_args)
                .args(["/nologo", "/fo"])
                .arg(&staged_res)
                .arg(&abs_rc);
            run_tool(
                &mut cmd,
                "compiling a .rc resource needs llvm-rc, rc.exe, or zig rc; set TSUZURI_RC or use the bundled toolchain",
            )?;
            let out = read_bounded_resource(
                &staged_res,
                relative,
                remaining_bytes,
                "not a 32-bit .res file: exceeds the remaining 64 MiB resource budget",
                true,
            )?;
            let _ = fs::remove_file(&staged_res);
            out
        } else {
            read_bounded_resource(
                &full,
                relative,
                remaining_bytes,
                "not a 32-bit .res file: exceeds the remaining 64 MiB resource budget",
                false,
            )?
        };
        let parsed = crate::winres::read(&res_bytes).map_err(|err| invalid(relative, err))?;
        drop(res_bytes);
        push_resource_batch(
            &mut inputs,
            &mut remaining_bytes,
            &mut remaining_records,
            format!("'{}'", relative.display()),
            parsed,
        )?;
    }

    let merged = crate::winres::merge(inputs).map_err(|message| {
        let kind = if message.contains("is defined by both") {
            DiagnosticKind::WindowsResourceConflict
        } else {
            DiagnosticKind::WindowsResourceInvalid
        };
        driver_error_of(kind, message)
    })?;
    let bytes = crate::winres::write(&merged);
    let res_path = directory.join("resources.res");
    fs::write(&res_path, &bytes)
        .map_err(|error| io_error("write Windows resources", &res_path, error))?;
    Ok(Some((res_path, bytes)))
}

/// W10: resolves the resource compiler for `.rc` inputs (`TSUZURI_RC` -> bundled `zig rc` ->
/// `llvm-rc` beside Clang or on `PATH` -> `rc.exe` on `PATH`).
fn resource_compiler(rc_name: &str) -> Result<(OsString, Vec<OsString>), Diagnostic> {
    resource_compiler_from(
        rc_name,
        env::var_os("TSUZURI_RC"),
        &tool("TSUZURI_CLANG", "clang"),
        env::var_os("TSUZURI_ZIG"),
        distribution_root().as_deref(),
        env::var_os("PATH").as_deref(),
    )
}

fn resource_compiler_from(
    rc_name: &str,
    rc_env: Option<OsString>,
    clang: &OsStr,
    zig_env: Option<OsString>,
    dist_root: Option<&Path>,
    path_env: Option<&OsStr>,
) -> Result<(OsString, Vec<OsString>), Diagnostic> {
    let missing = || {
        driver_error_of(
            DiagnosticKind::ResourceCompilerMissing,
            format!(
                "compiling '{rc_name}' needs a resource compiler; set TSUZURI_RC to llvm-rc or rc.exe, or use the bundled toolchain"
            ),
        )
    };
    if let Some(rc) = rc_env {
        if rc.is_empty() {
            return Err(missing());
        }
        return Ok((rc, Vec::new()));
    }
    if bundled_launcher(clang) {
        if let Some(zig) = zig_env.filter(|value| !value.is_empty()) {
            if Path::new(&zig).is_file() {
                return Ok((zig, vec![OsString::from("rc")]));
            }
        } else {
            let clang_root = Path::new(clang).parent().and_then(Path::parent);
            for root in [clang_root, dist_root].into_iter().flatten() {
                for name in [
                    format!("zig{}", env::consts::EXE_SUFFIX),
                    "zig.exe".to_owned(),
                    "zig".to_owned(),
                ] {
                    let candidate = root.join("zig").join(name);
                    if candidate.is_file() {
                        return Ok((candidate.into_os_string(), vec![OsString::from("rc")]));
                    }
                }
            }
        }
    }
    if let Some(beside_clang) = beside_clang_executable(clang, "llvm-rc", path_env) {
        return Ok((beside_clang.into_os_string(), Vec::new()));
    }
    if let Some(on_path) = find_tool_on_path(
        &[
            &format!("llvm-rc{}", env::consts::EXE_SUFFIX),
            "llvm-rc.exe",
            "llvm-rc",
        ],
        path_env,
    ) {
        return Ok((on_path.into_os_string(), Vec::new()));
    }
    if let Some(rc_exe) = find_tool_on_path(&["rc.exe"], path_env) {
        return Ok((rc_exe.into_os_string(), Vec::new()));
    }
    Err(missing())
}

fn beside_clang_executable(clang: &OsStr, name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let invoked = if Path::new(clang).components().count() > 1 {
        Some(PathBuf::from(clang))
    } else {
        find_tool_on_path(
            &[
                &format!("{}{}", clang.to_string_lossy(), env::consts::EXE_SUFFIX),
                &clang.to_string_lossy(),
            ],
            path_env,
        )
    }?;
    let resolved = crate::cache::real_path(&invoked).ok();
    for candidate_clang in [resolved.as_deref(), Some(invoked.as_path())]
        .into_iter()
        .flatten()
    {
        let Some(directory) = candidate_clang.parent() else {
            continue;
        };
        for file_name in [
            format!("{name}{}", env::consts::EXE_SUFFIX),
            format!("{name}.exe"),
            name.to_owned(),
        ] {
            let tool_path = directory.join(file_name);
            if tool_path.is_file() {
                return Some(tool_path);
            }
        }
    }
    None
}

fn find_tool_on_path(names: &[&str], path_env: Option<&OsStr>) -> Option<PathBuf> {
    let paths = path_env?;
    for directory in env::split_paths(paths) {
        for name in names {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The PDB of the `-g` executable `output` on Windows: `<output>` with the extension `.pdb`.
pub fn pdb_path(output: &Path) -> PathBuf {
    output.with_extension("pdb")
}

/// The Clang arguments with which the MSVC linker writes the PDB to `staged` in `directory` and
/// embeds the Tsuzuri natvis views (G16 Phase 3). The executable names the PDB by the file name of
/// `published`, where the build publishes it, so debuggers find it beside the executable.
fn pdb_link_args(
    staged: &Path,
    published: &Path,
    directory: &Path,
) -> Result<Vec<OsString>, Diagnostic> {
    let natvis = directory.join("tsuzuri.natvis");
    fs::write(&natvis, include_str!("runtime/tsuzuri.natvis"))
        .map_err(|error| io_error("write natvis", &natvis, error))?;
    let name = published
        .file_name()
        .map_or_else(|| OsString::from("artifact.pdb"), OsString::from);
    let mut arguments = Vec::new();
    for (option, value) in [
        ("/PDB:", staged.as_os_str()),
        ("/PDBALTPATH:", name.as_os_str()),
        ("/NATVIS:", natvis.as_os_str()),
    ] {
        let mut argument = OsString::from(option);
        argument.push(value);
        // `-Xlinker` passes the argument whole; `-Wl,` would split a path at its commas.
        arguments.extend([OsString::from("-Xlinker"), argument]);
    }
    Ok(arguments)
}

pub fn trap_sidecar_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_owned();
    name.push(".trap.json");
    PathBuf::from(name)
}

/// The side table of the overflow report of a WebAssembly build: `Main.wasm.overflow.json` (A23).
pub fn overflow_sidecar_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_owned();
    name.push(".overflow.json");
    PathBuf::from(name)
}

/// What a native executable writes to stderr when its stack overflows (`src/runtime/stack.c`).
pub(crate) const STACK_OVERFLOW_REPORT: &str = "trap: stack overflow";

/// Whether a child died of an invalid memory access, which unbounded recursion causes without a trap report.
#[cfg(unix)]
pub(crate) fn probable_stack_exhaustion(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    const SIGSEGV: i32 = 11;
    #[cfg(target_os = "linux")]
    const SIGBUS: Option<i32> = Some(7);
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    const SIGBUS: Option<i32> = Some(10);
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    const SIGBUS: Option<i32> = None;
    status
        .signal()
        .is_some_and(|signal| signal == SIGSEGV || Some(signal) == SIGBUS)
}

#[cfg(not(unix))]
pub(crate) fn probable_stack_exhaustion(status: &std::process::ExitStatus) -> bool {
    status.code() == Some(0xC000_00FDu32 as i32)
}

/// The exit code that an `IO<i32>` entry returned, when the program ended with one: a non-zero
/// code of such an entry is its value, not a trap, unless the program reported a trap site
/// (Windows ends a trap with an exception code, not a signal).
fn returned_code(
    status: &std::process::ExitStatus,
    trapped: bool,
    exit_code_entry: bool,
) -> Option<i32> {
    status
        .code()
        .filter(|code| *code != 0 && exit_code_entry && !trapped)
}

pub fn run(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
) -> Result<Vec<String>, Diagnostic> {
    run_with_diagnostics(module, project, options, &LinkInputs::default(), false)
}

pub fn run_with_diagnostics(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    json: bool,
) -> Result<Vec<String>, Diagnostic> {
    run_with_arguments(module, project, options, links, json, &[])
}

/// [`run_with_diagnostics`] that passes `arguments` to the program, after its own path:
/// `tsuzuri script FILE [arguments...]`.
pub fn run_with_arguments(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    json: bool,
    arguments: &[OsString],
) -> Result<Vec<String>, Diagnostic> {
    run_profiled(
        module,
        project,
        options,
        links,
        json,
        arguments,
        &Profile::None,
    )
}

/// [`run_with_arguments`] with a profile (PR07): `--profile-generate` runs the instrumented
/// program, which writes its raw profile when it exits, and `--profile-use` runs the program
/// that the profile optimized. `run` builds with `--trap-info`, so a profile of a `run` matches
/// a `build --trap-info` best.
pub fn run_profiled(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    json: bool,
    arguments: &[OsString],
    profile: &Profile,
) -> Result<Vec<String>, Diagnostic> {
    run_process(
        module,
        project,
        options,
        links,
        RunStdio::Inherit { json, arguments },
        profile,
    )
    .map(|(messages, _)| messages)
}

/// The most standard output that [`run_captured`] collects before it stops the program.
pub const MAX_CAPTURED_OUTPUT: usize = 16 * 1024 * 1024;

/// Builds and runs the program like `tsuzuri run`, but with an empty standard input and its
/// standard output collected and returned; its standard error is relayed as `run` relays it.
/// A program that runs longer than `timeout` or writes more than [`MAX_CAPTURED_OUTPUT`]
/// bytes is killed and reported as `E2005` without a source position. The REPL uses it.
pub fn run_captured(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    timeout: Option<std::time::Duration>,
) -> Result<(Vec<String>, Vec<u8>), Diagnostic> {
    run_process(
        module,
        project,
        options,
        &LinkInputs::default(),
        RunStdio::Capture {
            timeout,
            limit: MAX_CAPTURED_OUTPUT,
            echo: true,
        },
        &Profile::None,
    )
}

/// Like [`run_captured`], linking `links` and keeping the program's standard error to itself:
/// doc examples run in parallel, and only a failure is reported (G34).
pub fn run_captured_quiet(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    timeout: Option<std::time::Duration>,
) -> Result<(Vec<String>, Vec<u8>), Diagnostic> {
    run_process(
        module,
        project,
        options,
        links,
        RunStdio::Capture {
            timeout,
            limit: MAX_CAPTURED_OUTPUT,
            echo: false,
        },
        &Profile::None,
    )
}

/// How [`run_process`] connects the program's standard streams.
enum RunStdio<'a> {
    /// `tsuzuri run` and `script`: the program gets `arguments` and shares the compiler's stdin
    /// and stdout, and its stderr is relayed, or with `json` collected and reported after it ends.
    Inherit {
        json: bool,
        arguments: &'a [OsString],
    },
    /// [`run_captured`]: stdin is empty, stdout is collected up to `limit` bytes, and stderr is
    /// collected and, with `echo`, relayed; the program is killed past `timeout` or `limit`.
    Capture {
        timeout: Option<std::time::Duration>,
        limit: usize,
        echo: bool,
    },
}

/// Builds the program into a temporary directory, runs it, and returns the build messages and
/// the collected stdout (empty unless captured).
fn run_process(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    stdio: RunStdio<'_>,
    profile: &Profile,
) -> Result<(Vec<String>, Vec<u8>), Diagnostic> {
    if options.target != Target::Native || options.emit != Emit::Executable {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "run requires native executable output",
        ));
    }
    let platform = options.platform();
    // A target this machine cannot run needs the user's runner, and a missing one is no reason to build first.
    options.validate()?;
    let runner = foreign_runner(platform, "programs", "the program")?;
    let temporary = TemporaryDirectory::new(&env::temp_dir())?;
    let output = temporary.path.join(if platform.windows() {
        "program.exe"
    } else {
        "program"
    });
    let (mut messages, sites, overflow_sites) = build_complete(
        module,
        project,
        &output,
        BuildOptions {
            trap_info: true,
            ..options
        },
        links,
        "run",
        profile,
    )?;
    let started = std::time::SystemTime::now();
    let json = matches!(stdio, RunStdio::Inherit { json: true, .. });
    // B10: the program appends the chain of frames of a trap to this file (src/runtime/backtrace.c).
    let report = temporary.path.join("trap-report");
    let (status, stderr, stdout) = match stdio {
        RunStdio::Inherit { json, arguments } => {
            let mut child = program_command(runner.as_ref(), &output)
                .env(TRAP_REPORT_VARIABLE, &report)
                .args(arguments)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| spawn_error(runner.as_ref(), &output, error))?;
            let mut stderr = Vec::new();
            let stream = child.stderr.take().expect("stderr is piped");
            if let Err(error) = relay(stream, &mut stderr, !json) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io_error("relay program stderr", &output, error));
            }
            let status = child
                .wait()
                .map_err(|error| io_error("wait for executable", &output, error))?;
            (status, stderr, Vec::new())
        }
        RunStdio::Capture {
            timeout,
            limit,
            echo,
        } => capture(runner.as_ref(), &output, &report, timeout, limit, echo)?,
    };
    // The first line is the program's own: a child process that inherited the variable writes after it.
    let raw = (!status.success())
        .then(|| fs::read_to_string(&report).ok())
        .flatten()
        .and_then(|text| text.lines().find_map(crate::trap::parse_report_line));
    let symbolized = raw.as_ref().map(|raw| {
        let mut binary = output.clone().into_os_string();
        if platform.mach_o() && options.debug_info {
            binary.push(".dwarf");
        }
        symbolize(Path::new(&binary), raw, module)
    });
    temporary.close()?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let found = project.with_trap_sources(|sources| {
            sites.iter().find(|site| {
                site.message(sources)
                    .is_ok_and(|message| stderr.contains(&message))
            })
        });
        let trap = trap_report(found, raw.as_ref(), symbolized.flatten(), &sites, &stderr);
        let site = found.map(|site| (site.span, site.kind));
        if let Some(code) = returned_code(&status, site.is_some(), llvm::exit_code_entry(module)) {
            let message = if json && !stderr.trim().is_empty() {
                format!("program exited with code {code}:\n{}", stderr.trim_end())
            } else {
                format!("program exited with code {code}")
            };
            return Err(driver_error_of(
                DiagnosticKind::ProgramExitedNonzero,
                message,
            ));
        }
        // A21: a contract line's trap is reported with its own kind.
        let kind = site
            .and_then(|(_, kind)| kind.diagnostic_kind())
            .unwrap_or(DiagnosticKind::ProgramTerminated);
        let site = site.map(|(span, _)| span);
        let message = if !json || stderr.trim().is_empty() {
            if site.is_none() && stderr.contains(STACK_OVERFLOW_REPORT) {
                format!(
                    "program terminated with {status}; stack overflow: the stack was exhausted by deep recursion; reduce the recursion depth or use a loop"
                )
            } else if site.is_none() && probable_stack_exhaustion(&status) {
                format!(
                    "program terminated with {status}; the stack was probably exhausted by deep recursion; reduce the recursion depth or use a loop"
                )
            } else {
                format!(
                    "program terminated with {status}; integer division, indexing, assert, a contract, or allocation may have trapped"
                )
            }
        } else {
            format!("program terminated with {}:\n{}", status, stderr.trim_end())
        };
        let diagnostic = Diagnostic::of(kind, message, site.unwrap_or_default());
        return Err(match trap {
            Some(trap) => diagnostic.with_trap(trap),
            None => diagnostic,
        });
    }
    if json {
        // A23: the report lines of a program that succeeded become `W2001` warnings.
        let stderr = if options.overflow_report {
            crate::overflow::json_lines(&stderr, &overflow_sites, &project.overflow_sources())
        } else {
            stderr
        };
        io::stderr()
            .write_all(&stderr)
            .map_err(|error| io_error("relay program stderr", &output, error))?;
    }
    if let Profile::Generate(directory) = profile
        && let Some(message) = profile::unwritten_profile(directory, started)
    {
        messages.push(message);
    }
    Ok((messages, stdout))
}

/// The variable that names the file a native executable built with `--trap-info` appends the chain of frames of a
/// trap to (B10, `src/runtime/backtrace.c`); `tsuzuri run` sets it for the program.
pub(crate) const TRAP_REPORT_VARIABLE: &str = "TSUZURI_TRAP_REPORT";

/// The `trap` object of the `E2005` of a program that failed (B10): the site that its stderr names, or else the one
/// of its crash report, or else a stack overflow; and the frames of the report, named by `symbolized` when a
/// symbolizer ran. `None` when nothing says that the program trapped.
fn trap_report(
    found: Option<&crate::trap::TrapSite>,
    raw: Option<&crate::trap::RawTrapReport>,
    symbolized: Option<Vec<crate::trap::TrapFrame>>,
    sites: &[crate::trap::TrapSite],
    stderr: &str,
) -> Option<crate::trap::TrapReport> {
    use crate::trap::{MAX_TRAP_FRAMES, TrapFrame, TrapKind, TrapReport};
    let (kind, site) = if let Some(site) = found {
        (site.kind.description(), site.id)
    } else if let Some(raw) = raw.filter(|raw| raw.site != 0) {
        let kind = sites
            .iter()
            .find(|site| site.id == raw.site)
            .map(|site| site.kind)
            .unwrap_or(TrapKind::ALL[((raw.site - 1) % TrapKind::ALL.len() as u32) as usize]);
        (kind.description(), raw.site)
    } else if stderr.contains(STACK_OVERFLOW_REPORT) {
        (TrapKind::StackOverflow.description(), 0)
    } else {
        return None;
    };
    let mut truncated = raw.is_some_and(|raw| raw.truncated);
    let resolved = symbolized.is_some();
    let mut frames = match (symbolized, raw) {
        (Some(frames), _) => frames,
        (None, Some(raw)) => raw
            .addresses
            .iter()
            .map(|address| TrapFrame {
                function: None,
                path: None,
                line: None,
                column: None,
                address: address.wrapping_sub(raw.slide),
            })
            .collect(),
        (None, None) => Vec::new(),
    };
    // Inlined functions can make more frames than addresses.
    if frames.len() > MAX_TRAP_FRAMES {
        frames.truncate(MAX_TRAP_FRAMES);
        truncated = true;
    }
    Some(TrapReport {
        kind,
        site,
        frames,
        resolved,
        truncated,
    })
}

/// Names the frames of a crash report with `llvm-symbolizer` (`TSUZURI_LLVM_SYMBOLIZER`), run once for all of them;
/// `None` when it cannot run or says something else than the JSON it writes.
fn symbolize(
    binary: &Path,
    raw: &crate::trap::RawTrapReport,
    module: &CheckedModule,
) -> Option<Vec<crate::trap::TrapFrame>> {
    if raw.addresses.is_empty() {
        return Some(Vec::new());
    }
    let mut object = OsString::from("--obj=");
    object.push(binary);
    let mut command = Command::new(tool("TSUZURI_LLVM_SYMBOLIZER", "llvm-symbolizer"));
    command
        .arg(object)
        .args(["--output-style=JSON", "--inlining", "--functions=linkage"])
        // A return address is the instruction after the call; the one before it is in the call's line.
        .args(
            raw.addresses
                .iter()
                .map(|address| format!("0x{:x}", address.wrapping_sub(raw.slide).wrapping_sub(1))),
        )
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let exports: BTreeSet<&str> = module
        .functions
        .iter()
        .filter(|function| function.exported)
        .map(|function| function.name.as_str())
        .collect();
    crate::trap::frames_from_symbolizer(&String::from_utf8_lossy(&output.stdout), raw, &|name| {
        exports.contains(name)
    })
}

/// Copies `stream` into `collected` until it ends, also writing it to stderr when `echo`.
fn relay(mut stream: impl Read, collected: &mut Vec<u8>, echo: bool) -> io::Result<()> {
    let mut buffer = [0; 8192];
    loop {
        let count = match stream.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            return Ok(());
        }
        collected.extend_from_slice(&buffer[..count]);
        if echo {
            io::stderr().write_all(&buffer[..count])?;
        }
    }
}

/// How a captured stream of the program ended.
enum StreamEnd {
    Closed,
    /// The program wrote more stdout than the limit.
    Overflow,
    Failed(io::Error),
}

/// Runs `output` for [`run_captured`], through the runner of a foreign target. The streams are
/// read on their own threads, so neither pipe can fill up while the other is read.
fn capture(
    runner: Option<&ForeignRunner>,
    output: &Path,
    report: &Path,
    timeout: Option<std::time::Duration>,
    limit: usize,
    echo: bool,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), Diagnostic> {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::{Duration, Instant};
    let mut child = program_command(runner, output)
        .env(TRAP_REPORT_VARIABLE, report)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| spawn_error(runner, output, error))?;
    let deadline = timeout.map(|timeout| Instant::now() + timeout);
    let (sender, receiver) = channel();
    let stdout = child.stdout.take().expect("stdout is piped");
    let stdout_sender = sender.clone();
    let stdout_reader = std::thread::spawn(move || {
        let mut collected = Vec::new();
        let mut stream = stdout;
        let mut buffer = [0; 8192];
        let end = loop {
            let count = match stream.read(&mut buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => break StreamEnd::Failed(error),
                Ok(count) => count,
            };
            if count == 0 {
                break StreamEnd::Closed;
            }
            if collected.len() + count > limit {
                break StreamEnd::Overflow;
            }
            collected.extend_from_slice(&buffer[..count]);
        };
        let _ = stdout_sender.send(end);
        collected
    });
    let stderr = child.stderr.take().expect("stderr is piped");
    let stderr_reader = std::thread::spawn(move || {
        let mut collected = Vec::new();
        let end = match relay(stderr, &mut collected, echo) {
            Ok(()) => StreamEnd::Closed,
            Err(error) => StreamEnd::Failed(error),
        };
        let _ = sender.send(end);
        collected
    });
    let next = |deadline: Option<Instant>| match deadline {
        Some(deadline) => receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    let exceeded = || {
        format!(
            "evaluation exceeded the {}-second limit and was stopped; use --timeout to change it",
            timeout.unwrap_or_default().as_secs()
        )
    };
    let mut open = 2;
    let mut stopped = None;
    while open > 0 && stopped.is_none() {
        match next(deadline) {
            Ok(StreamEnd::Closed) => open -= 1,
            Ok(StreamEnd::Overflow) => {
                open -= 1;
                stopped = Some(format!(
                    "program output exceeded {} MiB and the program was stopped",
                    limit >> 20
                ));
            }
            Ok(StreamEnd::Failed(error)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io_error("read program output", output, error));
            }
            Err(RecvTimeoutError::Timeout) => stopped = Some(exceeded()),
            Err(RecvTimeoutError::Disconnected) => open = 0,
        }
    }
    let status = if stopped.is_none() {
        // Both streams are closed, so the program has exited unless it closed them itself.
        // ponytail: 1–10 ms try_wait polling for that rare case; use a blocking wait with a timeout if std gains one
        let mut pause = Duration::from_millis(1);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if deadline.is_some_and(|deadline| Instant::now() >= deadline) => {
                    stopped = Some(exceeded());
                    break None;
                }
                Ok(None) if deadline.is_none() => {
                    break Some(
                        child
                            .wait()
                            .map_err(|error| io_error("wait for executable", output, error))?,
                    );
                }
                Ok(None) => {
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(Duration::from_millis(10));
                }
                Err(error) => return Err(io_error("wait for executable", output, error)),
            }
        }
    } else {
        None
    };
    if let Some(message) = stopped {
        let _ = child.kill();
        let _ = child.wait();
        // Let the relay finish the program's last stderr before the diagnostic follows it; a
        // process the program started may hold the pipes open, so this waits only briefly.
        let grace = Instant::now() + Duration::from_millis(500);
        while open > 0 && next(Some(grace)).is_ok() {
            open -= 1;
        }
        return Err(Diagnostic::of(
            DiagnosticKind::ProgramTimeLimitExceeded,
            message,
            Span::default(),
        ));
    }
    let stdout = stdout_reader
        .join()
        .expect("the stdout reader does not panic");
    let stderr = stderr_reader
        .join()
        .expect("the stderr reader does not panic");
    Ok((
        status.expect("a program that was not stopped has a status"),
        stderr,
        stdout,
    ))
}

/// The runner of the executables of `platform`: none for a target this machine can run, the
/// command of `TSUZURI_RUNNER` for another one, and an error when that is not set. `what` names
/// the executables in the error and `them` what the user could run elsewhere.
pub(crate) fn foreign_runner(
    platform: Platform,
    what: &str,
    them: &str,
) -> Result<Option<ForeignRunner>, Diagnostic> {
    let Some(triple) = platform.triple().filter(|_| platform.cross()) else {
        return Ok(None);
    };
    let name = triple.name();
    ForeignRunner::from_environment().map(Some).ok_or_else(|| {
        driver_error_of(DiagnosticKind::ForeignTargetNotRunnable,
            format!(
                "cannot run {name} {what} on this machine; run {them} on a {name} machine, set {} to a command that runs {name} executables (such as qemu-user, Wine, or an emulator wrapper), or use 'tsuzuri build --target {name}'",
                crate::target::RUNNER_VARIABLE
            ),
        )
    })
}

/// The command that starts `executable`: itself, or through the runner of a foreign target.
pub(crate) fn program_command(runner: Option<&ForeignRunner>, executable: &Path) -> Command {
    match runner {
        Some(runner) => {
            let mut command = Command::new(&runner.program);
            command.args(&runner.arguments).arg(executable);
            command
        }
        None => Command::new(executable),
    }
}

/// The error for a [`program_command`] that did not start: the runner, if there is one, is the
/// program that could not be found or run.
fn spawn_error(runner: Option<&ForeignRunner>, executable: &Path, error: io::Error) -> Diagnostic {
    match runner {
        Some(runner) => io_error(
            &format!("start the runner of {}", crate::target::RUNNER_VARIABLE),
            Path::new(&runner.program),
            error,
        ),
        None => io_error("run executable", executable, error),
    }
}

/// Where a compiler tool was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolSource {
    Env,
    Bundled,
    Path,
}

/// The distribution root two levels above the compiler, marked by `manifest.json`.
pub fn distribution_root() -> Option<PathBuf> {
    let executable = crate::cache::real_path(&env::current_exe().ok()?).ok()?;
    let root = executable.parent()?.parent()?;
    root.join("manifest.json")
        .is_file()
        .then(|| root.to_path_buf())
}

fn dead_strip_args(platform: Platform) -> Vec<OsString> {
    if platform.mach_o() {
        vec!["-Wl,-dead_strip".into()]
    } else if platform.windows()
        && !bundled_launcher(&tool("TSUZURI_CLANG", "clang"))
        && platform.msvc()
    {
        vec!["-Wl,/OPT:REF".into()]
    } else {
        vec!["-Wl,--gc-sections".into()]
    }
}

/// What a failing compile of a runtime object tells the user to check, unless its caller knows more.
const RUNTIME_OBJECT_HINT: &str =
    "runtime objects require Clang with support for the selected target";

/// The runtime cache's name of the object of `src/runtime/oslog-darwin.c` (M19); `scripts/toolchain/runtime.mjs`
/// prebuilds the same unit for a macOS distribution.
const REPORT_UNIT: &str = "report-darwin";

/// Translates the module's IR with the fast backend and writes the object (PB05).
#[cfg(feature = "fast-backend")]
fn translate_fast(text: &str, platform: Platform, object: &Path) -> Result<(), Diagnostic> {
    let bytes = crate::backend::translate(
        text,
        platform,
        crate::parallel::Parallelism::command_line(),
        cfg!(debug_assertions),
    )?;
    fs::write(object, bytes).map_err(|error| io_error("write object", object, error))
}

#[cfg(not(feature = "fast-backend"))]
fn translate_fast(_: &str, _: Platform, _: &Path) -> Result<(), Diagnostic> {
    Err(driver_error_of(
        DiagnosticKind::FastBackendUnavailable,
        "this tsuzuri was built without the fast backend; rebuild with cargo build --release --features fast-backend or use --backend llvm",
    ))
}

/// Translates the module's IR with the fast backend to a `wasm32` object (PB05, D13).
#[cfg(feature = "fast-backend")]
fn translate_fast_wasm(text: &str, multivalue: bool, object: &Path) -> Result<(), Diagnostic> {
    let bytes = crate::backend::translate_wasm(
        text,
        crate::parallel::Parallelism::command_line(),
        multivalue,
    )?;
    fs::write(object, bytes).map_err(|error| io_error("write object", object, error))
}

#[cfg(not(feature = "fast-backend"))]
fn translate_fast_wasm(_: &str, _: bool, _: &Path) -> Result<(), Diagnostic> {
    Err(driver_error_of(
        DiagnosticKind::FastBackendUnavailable,
        "this tsuzuri was built without the fast backend; rebuild with cargo build --release --features fast-backend or use --backend llvm",
    ))
}

/// Whether a 128-bit result is returned as two WebAssembly results, as the runtime objects that are
/// already compiled say (see `backend::wasm_multivalue`).
#[cfg(feature = "fast-backend")]
fn wasm_multivalue(objects: &[PathBuf]) -> Result<bool, Diagnostic> {
    let mut contents = Vec::with_capacity(objects.len());
    for path in objects {
        contents
            .push(fs::read(path).map_err(|error| io_error("read runtime object", path, error))?);
    }
    Ok(crate::backend::wasm_multivalue(
        contents.iter().map(Vec::as_slice),
    ))
}

#[cfg(not(feature = "fast-backend"))]
fn wasm_multivalue(_: &[PathBuf]) -> Result<bool, Diagnostic> {
    Ok(false)
}

/// The IR of a `--emit bitcode` build with the target attributes that a C function compiled with the same flags has
/// (PR08 D3): the CPU and its tuning, and for `--cpu native` the features too. A WebAssembly function keeps its
/// features as well, because `+simd128` is what lets the link's code generator use SIMD for it.
fn bitcode_ir(
    ir: &str,
    options: BuildOptions,
    platform: Platform,
    macos_choice: MacosChoice,
    f16: llvm::F16Path,
    fma: bool,
    directory: &Path,
) -> Result<String, Diagnostic> {
    let wasm = options.target.is_wasm();
    let mut flags = if wasm {
        [
            "--target=wasm32-unknown-unknown",
            "-mbulk-memory",
            "-msimd128",
        ]
        .map(OsString::from)
        .to_vec()
    } else {
        let mut flags = compile_args(platform, macos_choice);
        flags.extend(no_sdk_args(platform));
        flags
    };
    if options.cpu == Cpu::Native {
        flags.extend(
            native_ir_cpu_args(platform.arch_name(), f16, fma)?
                .into_iter()
                .map(OsString::from),
        );
    }
    let attributes =
        lto::probe_target_attributes(&tool("TSUZURI_CLANG", "clang"), &flags, directory)?;
    let attributes = if wasm || options.cpu == Cpu::Native {
        attributes
    } else {
        attributes.without_features()
    };
    lto::stamp_target_attributes(ir, &attributes)
}

/// The object of `source`, compiled with `args` for `unit`: the bundled one, the one in the runtime cache, or a
/// fresh compile of `input` in `directory` (which a failure reports with `hint`) that is then stored.
#[allow(clippy::too_many_arguments)]
fn compile_runtime_object(
    unit: &str,
    source: &str,
    input: &str,
    args: &[OsString],
    directory: &Path,
    identity: Option<&crate::cache::ToolIdentity>,
    hint: &str,
    messages: &mut Vec<String>,
) -> Result<PathBuf, Diagnostic> {
    let output = directory.join(format!("{unit}.o"));
    match crate::runtime_cache::prebuilt(unit, source, args, identity) {
        Ok(Some(bytes)) => {
            fs::write(&output, bytes)
                .map_err(|error| io_error("stage bundled runtime", &output, error))?;
            return Ok(output);
        }
        Ok(None) => {}
        Err(error) => messages.push(format!(
            "bundled runtime object unavailable; rebuilding: {error}"
        )),
    }
    let cache = identity.and_then(|identity| {
        let root = crate::cache::default_root()?;
        let key = crate::cache::runtime_key(unit, source.as_bytes(), args, identity)?;
        match crate::cache::BuildCache::open(&root)
            .and_then(|_| crate::cache::BuildCache::open(&root.join("runtime")))
        {
            Ok(cache) => Some((cache, key)),
            Err(error) => {
                messages.push(format!("runtime object cache disabled: {error}"));
                None
            }
        }
    });
    if let Some((cache, key)) = &cache {
        match cache.load(key) {
            Ok(Some(mut artifact)) if artifact.files.len() == 1 => {
                let bytes = artifact
                    .files
                    .remove("artifact")
                    .expect("cache artifact")
                    .bytes;
                fs::write(&output, bytes)
                    .map_err(|error| io_error("restore runtime object", &output, error))?;
                messages.extend(artifact.messages);
                return Ok(output);
            }
            Ok(_) => {}
            Err(error) => messages.push(format!(
                "runtime object cache read failed; rebuilding: {error}"
            )),
        }
    }
    let directory = crate::cache::real_path(directory)
        .map_err(|error| io_error("resolve runtime directory", directory, error))?;
    fs::write(directory.join(input), source)
        .map_err(|error| io_error("write runtime source", &directory.join(input), error))?;
    let mut command = Command::new(tool("TSUZURI_CLANG", "clang"));
    command
        .current_dir(&directory)
        .args(args)
        .args(["-c", input, "-o"])
        .arg(format!("{unit}.o"));
    let message = run_tool(&mut command, hint)?;
    collect_message(messages, message.clone());
    if let Some((cache, key)) = cache {
        let paths = std::collections::BTreeMap::from([("artifact".to_owned(), output.clone())]);
        let diagnostics = if message.is_empty() {
            Vec::new()
        } else {
            vec![message]
        };
        if let Err(error) = cache.store(&key, &paths, &diagnostics) {
            messages.push(format!("runtime object cache write failed: {error}"));
        }
    }
    Ok(output)
}

/// Moves the object of a runtime unit to where the link looks for it. A unit that is named like its
/// staging file (`wasi` and `wasi.o`) is there already, and renaming a file onto itself is not
/// defined on every platform.
fn stage_runtime_object(object: &Path, staged: &Path, what: &str) -> Result<(), Diagnostic> {
    if object == staged {
        return Ok(());
    }
    fs::rename(object, staged).map_err(|error| io_error(what, staged, error))
}

/// Resolves a tool from its variable (even when empty), the distribution, then `PATH`.
pub fn resolve_tool(variable: &str, fallback: &str) -> (ToolSource, OsString) {
    if let Some(value) = env::var_os(variable) {
        return (ToolSource::Env, value);
    }
    let name = if variable == "TSUZURI_CLANG" {
        "tsuzuri-clang"
    } else {
        fallback
    };
    if let Some(root) = distribution_root() {
        let path = root
            .join("bin")
            .join(format!("{name}{}", env::consts::EXE_SUFFIX));
        if path.is_file() {
            return (ToolSource::Bundled, path.into_os_string());
        }
    }
    (ToolSource::Path, fallback.into())
}

fn tool(variable: &str, fallback: &str) -> OsString {
    resolve_tool(variable, fallback).1
}

pub(crate) fn run_tool(command: &mut Command, hint: &str) -> Result<String, Diagnostic> {
    let name = command.get_program().to_string_lossy().into_owned();
    let started = crate::timings::start();
    let output = command.output();
    if started.is_some() {
        let tool = Path::new(&name)
            .file_stem()
            .unwrap_or_else(|| command.get_program())
            .to_string_lossy();
        crate::timings::finish(&format!("tool.{tool}"), started);
    }
    tool_output(&name, output, hint)
}

/// [`run_tool`] that records no phase: the runs of codegen units go on worker threads, which never touch the
/// timings, and the caller measures the wait for all of them (`units::build`).
fn run_tool_untimed(command: &mut Command, hint: &str) -> Result<String, Diagnostic> {
    let name = command.get_program().to_string_lossy().into_owned();
    tool_output(&name, command.output(), hint)
}

fn is_wasm_ld_name(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if base.is_empty() {
        return false;
    }
    let lower = base.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    stem == "wasm-ld" || stem.starts_with("wasm-ld-")
}

/// W03: the symbols that a failed link reports as undefined, in the order the linker printed them,
/// each once. Empty when the output shows another failure.
fn undefined_symbols(output: &str) -> Vec<String> {
    let mut symbols = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |raw: &str, strip_macho_underscore: bool| {
        let trimmed = raw.trim().trim_end_matches('\r');
        let unquoted = [("\"", "\""), ("'", "'"), ("`", "'"), ("‘", "’")]
            .into_iter()
            .find_map(|(open, close)| {
                trimmed
                    .strip_prefix(open)
                    .and_then(|rest| rest.strip_suffix(close))
            })
            .unwrap_or(trimmed);
        let name = if strip_macho_underscore {
            unquoted.strip_prefix('_').unwrap_or(unquoted)
        } else {
            unquoted
        };
        if !name.is_empty() && seen.insert(name.to_owned()) {
            symbols.push(name.to_owned());
        }
    };
    let mut in_ld64 = false;
    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed
            .split_once(": ")
            .is_some_and(|(tool_prefix, _)| is_wasm_ld_name(tool_prefix.trim()))
        {
            continue;
        }
        if trimmed.starts_with("Undefined symbols for architecture ") {
            in_ld64 = true;
            continue;
        }
        if in_ld64 {
            if let Some(rest) = trimmed.strip_prefix('"')
                && let Some((name, after)) = rest.split_once('"')
                && after.starts_with(", referenced from:")
            {
                push(name, true);
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('\t') {
                in_ld64 = false;
            }
        }
        if let Some((_, rest)) = line.split_once("undefined symbol: ") {
            let symbol = rest
                .trim()
                .strip_prefix("__declspec(dllimport) ")
                .unwrap_or_else(|| rest.trim());
            push(symbol, trimmed.starts_with("ld64.lld:"));
            continue;
        }
        if (line.contains("error LNK2001:") || line.contains("error LNK2019:"))
            && let Some((_, rest)) = line.split_once("unresolved external symbol ")
        {
            let before_ref = rest
                .split_once(" referenced in function ")
                .map_or(rest, |(sym, _)| sym)
                .trim();
            let unquoted = before_ref
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(before_ref);
            let symbol = unquoted
                .strip_prefix("__declspec(dllimport) ")
                .unwrap_or(unquoted);
            push(symbol, false);
            continue;
        }
        for open in [
            "undefined reference to `",
            "undefined reference to '",
            "undefined reference to ‘",
        ] {
            if let Some((_, rest)) = line.split_once(open)
                && let Some(end) = rest.find(['\'', '’'])
            {
                push(&rest[..end], false);
                break;
            }
        }
    }
    symbols
}

fn unresolved_symbols_hint(symbols: &[String]) -> String {
    let listed = symbols[..symbols.len().min(8)].join(", ");
    let more = if symbols.len() > 8 {
        format!(", and {} more", symbols.len() - 8)
    } else {
        String::new()
    };
    // NC12: the symbols of `std/Blas.tz` and `std/Lapack.tz`. The backends are explicit: nothing
    // falls back to the portable `Linalg`, so the error says which library the program lacks.
    let numeric = if symbols
        .iter()
        .any(|symbol| is_blas_or_lapack_symbol(symbol))
    {
        "; 'Blas' and 'Lapack' call a BLAS and LAPACK library that the program links: add '--framework Accelerate' on macOS or '-l openblas' (or 'frameworks' or 'libraries' under [native]), or use the portable 'Linalg'"
    } else {
        ""
    };
    format!(
        "unresolved symbols: {listed}{more}; link the objects or libraries that define them with --link PATH, -l NAME and -L DIR, or list them under [native] in Tsuzuri.toml (an 'extern def' without a link name is the host function tsuzuri_host_<Module>_<name>){numeric}"
    )
}

/// NC12: whether `symbol` is one that `std/Blas.tz` or `std/Lapack.tz` declares.
fn is_blas_or_lapack_symbol(symbol: &str) -> bool {
    matches!(
        symbol,
        "cblas_sgemm"
            | "cblas_dgemm"
            | "cblas_cgemm"
            | "cblas_zgemm"
            | "dgesv_"
            | "dpotrf_"
            | "dgesdd_"
            | "dsyevd_"
    )
}

fn tool_output(
    name: &str,
    output: io::Result<std::process::Output>,
    hint: &str,
) -> Result<String, Diagnostic> {
    let output = output.map_err(|error| {
        driver_error_of(
            DiagnosticKind::ExternalToolNotRunnable,
            format!("cannot execute '{name}': {error}; {hint}"),
        )
    })?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        let unresolved = if is_wasm_ld_name(name) {
            Vec::new()
        } else {
            undefined_symbols(&text)
        };
        let effective_hint;
        let shown_hint = if unresolved.is_empty() {
            hint
        } else {
            effective_hint = unresolved_symbols_hint(&unresolved);
            &effective_hint
        };
        return Err(driver_error_of(
            DiagnosticKind::ExternalToolFailed,
            format!(
                "'{name}' failed ({}):\n{}\n{shown_hint}",
                output.status,
                text.trim()
            ),
        ));
    }
    Ok(text)
}

fn collect_message(messages: &mut Vec<String>, message: String) {
    if !message.trim().is_empty() {
        messages.push(message);
    }
}

/// Runs Binaryen's `wasm-opt -Oz` over the linked module and replaces it with the result (PM08).
/// The tool comes from `TSUZURI_WASM_OPT`, a distribution, or `PATH`, and only because `--wasm-opt`
/// asked: a missing or failing tool is E2002 with an install hint, never a silent skip. The features
/// are the ones this compiler's modules use; `simd` only for `--wasm-feature simd128`.
fn run_wasm_opt(
    artifact: &Path,
    directory: &Path,
    simd: bool,
    tail_call: bool,
    messages: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    let optimized = directory.join("optimized.wasm");
    let mut command = Command::new(tool(WASM_OPT_VARIABLE, "wasm-opt"));
    command.arg(artifact).arg("-o").arg(&optimized).arg("-Oz");
    for feature in [
        "bulk-memory",
        "sign-ext",
        "nontrapping-float-to-int",
        "mutable-globals",
        "multivalue",
        "reference-types",
    ] {
        command.arg(format!("--enable-{feature}"));
    }
    if simd {
        command.arg("--enable-simd");
    }
    // A module with `return_call` does not validate in Binaryen without the feature.
    if tail_call {
        command.arg("--enable-tail-call");
    }
    collect_message(
        messages,
        run_tool(
            &mut command,
            "--wasm-opt runs Binaryen's wasm-opt: install Binaryen or set TSUZURI_WASM_OPT to the wasm-opt executable",
        )?,
    );
    fs::rename(&optimized, artifact).map_err(|error| {
        io_error(
            "replace the WASM output with the optimized module",
            artifact,
            error,
        )
    })
}

pub(crate) fn protect_sources(project: &Project, output: &Path) -> Result<(), Diagnostic> {
    for source in project.sources.iter().chain(&project.manifests) {
        // Std sources are embedded, so no output can overwrite them.
        if source.origin == ModuleOrigin::User {
            protect_source(&source.path, output)?;
        }
    }
    Ok(())
}

fn protect_source(input: &Path, output: &Path) -> Result<(), Diagnostic> {
    if source_kind(output).is_some() {
        return Err(driver_error_of(
            DiagnosticKind::OutputHasSourceExtension,
            "an output must not have a '.tz', '.tt', or '.tc' source extension",
        ));
    }
    match fs::symlink_metadata(output) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(driver_error_of(
                    DiagnosticKind::OutputNotRegularFile,
                    "the output must not be a symlink, directory, or special file",
                ));
            }
            let source = fs::canonicalize(input)
                .map_err(|error| io_error("resolve source", input, error))?;
            let destination = fs::canonicalize(output)
                .map_err(|error| io_error("resolve output", output, error))?;
            if source == destination || same_file(input, output, &metadata)? {
                return Err(driver_error_of(
                    DiagnosticKind::OutputOverwritesInput,
                    "refusing to overwrite the input source",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error("inspect output", output, error)),
    }
    Ok(())
}

#[cfg(unix)]
fn same_file(input: &Path, _output_path: &Path, output: &fs::Metadata) -> Result<bool, Diagnostic> {
    use std::os::unix::fs::MetadataExt;
    let input_metadata =
        fs::metadata(input).map_err(|error| io_error("inspect source", input, error))?;
    Ok(input_metadata.dev() == output.dev() && input_metadata.ino() == output.ino())
}

#[cfg(windows)]
fn same_file(input: &Path, output: &Path, _metadata: &fs::Metadata) -> Result<bool, Diagnostic> {
    same_file::is_same_file(input, output)
        .map_err(|error| io_error("compare file identity", output, error))
}

#[cfg(not(any(unix, windows)))]
fn same_file(
    _input: &Path,
    _output_path: &Path,
    _output: &fs::Metadata,
) -> Result<bool, Diagnostic> {
    // Atomic replacement never modifies the contents of other hard links.
    Ok(false)
}

pub(crate) fn driver_error_of(kind: DiagnosticKind, message: impl Into<String>) -> Diagnostic {
    Diagnostic::of(kind, message, Span::default())
}

pub(crate) fn io_error(action: &str, path: &Path, error: io::Error) -> Diagnostic {
    driver_error_of(
        DiagnosticKind::IoFailure,
        format!("cannot {action} '{}': {error}", path.display()),
    )
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct TemporaryDirectory {
    pub(crate) path: PathBuf,
    removed: bool,
}

impl TemporaryDirectory {
    pub(crate) fn new(parent: &Path) -> Result<Self, Diagnostic> {
        let parent = fs::canonicalize(parent)
            .map_err(|error| io_error("resolve temporary directory parent", parent, error))?;
        for _ in 0..128 {
            let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".tsuzuri-{}-{id}", std::process::id()));
            let builder = fs::DirBuilder::new();
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = builder;
                builder.mode(0o700);
                builder
            };
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        removed: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error("create temporary directory", &path, error)),
            }
        }
        Err(driver_error_of(
            DiagnosticKind::TempDirectoryFailed,
            "could not create a unique temporary directory",
        ))
    }

    /// Leaves the directory in place when the value is dropped: it holds files that a failed
    /// publication could not put back, and the error names it.
    pub(crate) fn keep(&mut self) {
        self.removed = true;
    }

    pub(crate) fn close(mut self) -> Result<(), Diagnostic> {
        let result = remove_dir_all_retrying(&self.path);
        self.removed = true;
        result.map_err(|error| io_error("remove temporary directory", &self.path, error))
    }
}

fn remove_dir_all_retrying(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        for delay_ms in [5u64, 10, 20, 40, 80, 160, 320] {
            match fs::remove_dir_all(path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 145)) => {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                Err(error) => return Err(error),
            }
        }
    }
    fs::remove_dir_all(path)
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if !self.removed {
            if let Err(error) = remove_dir_all_retrying(&self.path) {
                if error.kind() != io::ErrorKind::NotFound {
                    crate::resident::warn(&format!(
                        "warning: cannot remove '{}': {error}",
                        self.path.display()
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(sources: &[(&str, &str)], input: &str) -> (TemporaryDirectory, Project) {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        for (name, text) in sources {
            fs::write(directory.path.join(name), text).unwrap();
        }
        let project = Project::load(&directory.path.join(input)).unwrap();
        (directory, project)
    }

    fn std_sources(project: &Project) -> usize {
        project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::Std)
            .count()
    }

    #[test]
    fn for_doc_example_replaces_main_and_keeps_the_other_modules() {
        let (directory, _) = project(
            &[
                ("Main.tz", "def main :: unit -> i32 = \\_ -> 0\n"),
                ("Lib.tz", "def one :: i64 = 1\n"),
            ],
            "Main.tz",
        );
        let example = Project::for_doc_example(&directory.path, "Lib.one()\n").unwrap();
        let main = example
            .sources
            .iter()
            .find(|source| source.relative_path == Path::new("Main.tz"))
            .unwrap();
        assert_eq!(main.text, "Lib.one()\n");
        assert!(example.sources.iter().any(|source| source.name == "Lib"));
        assert_eq!(
            example.sources[example.root].relative_path,
            Path::new("Main.tz")
        );
    }

    #[test]
    fn for_doc_example_adds_main_to_a_library() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        fs::write(directory.path.join("Lib.tz"), "def one :: i64 = 1\n").unwrap();
        let example = Project::for_doc_example(&directory.path, "Lib.one()\n").unwrap();
        assert!(!directory.path.join("Main.tz").exists());
        assert!(
            example
                .sources
                .iter()
                .any(|source| source.relative_path == Path::new("Main.tz")
                    && source.text == "Lib.one()\n")
        );
    }

    #[test]
    fn for_doc_example_loads_only_the_std_modules_it_names() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        fs::write(directory.path.join("Lib.tz"), "def one :: i64 = 1\n").unwrap();
        let plain = Project::for_doc_example(&directory.path, "Lib.one()\n").unwrap();
        let json =
            Project::for_doc_example(&directory.path, "let _v = Json.Null\nLib.one()\n").unwrap();
        assert!(std_sources(&json) > std_sources(&plain));
    }

    #[test]
    fn validate_rejects_the_overflow_report_with_freestanding_and_header_output() {
        let report = BuildOptions {
            overflow_report: true,
            ..BuildOptions::default()
        };
        assert!(report.validate().is_ok());
        for (options, message) in [
            (
                BuildOptions {
                    emit: Emit::Object,
                    freestanding: true,
                    ..report
                },
                "--overflow-report cannot be combined with --freestanding: the report is written through the C library",
            ),
            (
                BuildOptions {
                    emit: Emit::Header,
                    ..report
                },
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
            (
                BuildOptions {
                    emit: Emit::Wgsl,
                    ..report
                },
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!((error.code, error.message.as_str()), ("E2000", message));
        }
        for target in [Target::Wasm32, Target::Wasm64] {
            for emit in [Emit::Wasm, Emit::Object, Emit::Llvm] {
                let options = BuildOptions {
                    target,
                    emit,
                    ..report
                };
                assert!(options.validate().is_ok(), "{target:?} {emit:?}");
            }
        }
    }

    #[test]
    fn overflow_sidecar_path_follows_the_trap_sidecar() {
        let output = Path::new("out/Main.wasm");
        assert_eq!(
            overflow_sidecar_path(output),
            Path::new("out/Main.wasm.overflow.json")
        );
        assert_eq!(
            trap_sidecar_path(output),
            Path::new("out/Main.wasm.trap.json")
        );
    }

    #[test]
    fn overflow_sources_report_the_root_package_only() {
        let (_directory, project) = project(
            &[
                (
                    "Main.tz",
                    "def main :: unit -> i32 = \\_ -> Helper.one ()\n",
                ),
                ("Helper.tz", "def one :: unit -> i32 = \\_ -> 1\n"),
            ],
            "Main.tz",
        );
        let sources = project.overflow_sources();
        assert_eq!(sources.len(), project.sources.len());
        for (source, file) in sources.iter().zip(&project.sources) {
            assert_eq!(source.path, file.path.to_string_lossy());
            assert_eq!(source.text, file.text);
            assert_eq!(source.reported, file.origin == ModuleOrigin::User);
        }
        assert!(sources.iter().filter(|source| source.reported).count() >= 2);
    }

    #[test]
    fn script_projects_read_one_file_of_any_name() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let script = directory.path.join("greet");
        fs::write(
            &script,
            "#!/usr/bin/env tsuzuri script\nlet value = Json.Null\n0\n",
        )
        .unwrap();
        fs::write(directory.path.join("Broken.tz"), "def broken :: i64 = (\n").unwrap();
        let project = Project::load_script(&script).unwrap();
        assert_eq!(project.input(), script);
        assert_eq!(
            project.sources[project.root].relative_path,
            Path::new("Main.tz")
        );
        let names: Vec<_> = project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::User)
            .map(|source| source.name.as_str())
            .collect();
        assert_eq!(names, ["Main"]);
        assert!(project.sources.iter().any(|source| source.name == "Json"));
        assert!(project.analyze_all().is_ok());
        #[cfg(unix)]
        {
            let link = directory.path.join("linked");
            std::os::unix::fs::symlink(&script, &link).unwrap();
            assert_eq!(Project::load_script(&link).unwrap().input(), link);
        }
        let module = Project::load_script(&directory.path.join("Traits.tt")).unwrap_err();
        assert_eq!(module.diagnostic.code, "E2000");
        for missing in [directory.path.join("missing.tz"), directory.path.clone()] {
            assert_eq!(
                Project::load_script(&missing).unwrap_err().diagnostic.code,
                "E2001"
            );
        }
    }

    /// An `IO<i32>` entry's non-zero code is its value, unless the program reported a trap site:
    /// on Windows a trap ends the process with an exit code (`0xC000001D`), not a signal.
    #[cfg(unix)]
    #[test]
    fn a_reported_trap_is_not_an_exit_code() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        let code = ExitStatus::from_raw(3 << 8);
        assert_eq!(returned_code(&code, false, true), Some(3));
        assert_eq!(returned_code(&code, true, true), None);
        assert_eq!(returned_code(&code, false, false), None);
        assert_eq!(returned_code(&ExitStatus::from_raw(0), false, true), None);
        // A signal has no code (SIGTRAP).
        assert_eq!(returned_code(&ExitStatus::from_raw(5), false, true), None);
    }

    #[cfg(unix)]
    #[test]
    fn probable_stack_exhaustion_matches_segv_and_bus() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        assert!(probable_stack_exhaustion(&ExitStatus::from_raw(11)));
        #[cfg(target_os = "linux")]
        assert!(probable_stack_exhaustion(&ExitStatus::from_raw(7)));
        // 7 is SIGEMT on macOS, and SIGBUS is 10 there.
        #[cfg(target_os = "macos")]
        {
            assert!(probable_stack_exhaustion(&ExitStatus::from_raw(10)));
            assert!(!probable_stack_exhaustion(&ExitStatus::from_raw(7)));
        }
        // SIGILL, SIGTRAP, SIGABRT, a normal exit and exit code 1.
        for raw in [4, 5, 6, 0, 1 << 8] {
            assert!(
                !probable_stack_exhaustion(&ExitStatus::from_raw(raw)),
                "{raw}"
            );
        }
    }

    #[test]
    fn docs_publish_protects_unowned_directories_and_sources() {
        let (directory, project) = project(
            &[(
                "Library.tz",
                "/// Answer.\ndef answer :: i64\nfn answer = 42",
            )],
            "Library.tz",
        );
        project.analyze().unwrap();
        let output = directory.path.join("docs");
        fs::create_dir(&output).unwrap();
        fs::write(output.join("keep.txt"), "user data").unwrap();
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        assert_eq!(
            fs::read_to_string(output.join("keep.txt")).unwrap(),
            "user data"
        );
        fs::write(output.join(".tsuzuri-docs"), "not a generator marker").unwrap();
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        let generated = directory.path.join("generated");
        document(&project, &generated).unwrap();
        let before = fs::read(generated.join("Library.md")).unwrap();
        fs::write(generated.join("stale.md"), "old generated page").unwrap();
        document(&project, &generated).unwrap();
        assert_eq!(fs::read(generated.join("Library.md")).unwrap(), before);
        assert!(!generated.join("stale.md").exists());
        fs::write(
            directory.path.join(".tsuzuri-docs"),
            "generated by tsuzuri doc",
        )
        .unwrap();
        assert_eq!(
            document(&project, &directory.path).unwrap_err().code,
            "E2003"
        );
        assert!(project.input().exists());
        assert!(fs::read_dir(&directory.path).unwrap().all(|entry| {
            let entry = entry.unwrap();
            !entry.file_type().unwrap().is_dir()
                || !entry.file_name().to_string_lossy().starts_with(".tsuzuri-")
        }));
    }

    #[test]
    fn docs_loads_libraries_without_main_and_rejects_page_collisions() {
        let (directory, _) = project(
            &[("Index.tz", "def answer :: i64\nfn answer = 42")],
            "Index.tz",
        );
        let project = Project::load_for_docs(&directory.path).unwrap();
        project.analyze().unwrap();
        let output = directory.path.join("generated");
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        assert!(!output.exists());
    }

    #[test]
    #[cfg(unix)]
    fn docs_refuses_output_and_marker_symlinks() {
        use std::os::unix::fs::symlink;
        let (directory, project) = project(
            &[("Library.tz", "def answer :: i64\nfn answer = 42")],
            "Library.tz",
        );
        let owned = directory.path.join("owned");
        document(&project, &owned).unwrap();
        let linked = directory.path.join("linked");
        symlink(&owned, &linked).unwrap();
        assert_eq!(document(&project, &linked).unwrap_err().code, "E2003");
        let other = directory.path.join("other");
        fs::create_dir(&other).unwrap();
        symlink(owned.join(".tsuzuri-docs"), other.join(".tsuzuri-docs")).unwrap();
        assert_eq!(document(&project, &other).unwrap_err().code, "E2003");
        assert!(owned.join("Library.md").exists());
    }

    #[test]
    fn publishes_text_atomically_and_protects_source() {
        let source = "export fn f() -> i64 { 42 }";
        let (directory, project) = project(&[("Example.tz", source)], "Example.tz");
        let input = project.input();
        let module = project.analyze().unwrap();
        let options = BuildOptions {
            emit: Emit::Llvm,
            ..BuildOptions::default()
        };
        let output = directory.path.join("example.ll");
        fs::write(&output, "old output").unwrap();
        build(&module, &project, &output, options).unwrap();
        assert!(fs::read_to_string(&output).unwrap().contains("@tz_f"));
        assert!(build(&module, &project, input, options).is_err());
        assert_eq!(fs::read_to_string(input).unwrap(), source);
        let error = build(&module, &project, &output, BuildOptions::default()).unwrap_err();
        assert_eq!(error.code, "E2004");
        assert!(fs::read_to_string(&output).unwrap().contains("@tz_f"));
        directory.close().unwrap();
    }

    #[test]
    fn refuses_invalid_options_and_empty_wasm_modules() {
        let (directory, project) = project(&[("F.tz", "fn f() -> i64 { 1 }")], "F.tz");
        let module = project.analyze().unwrap();
        let options = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_eq!(
            build(&module, &project, &directory.path.join("f.wasm"), options)
                .unwrap_err()
                .code,
            "E2004"
        );
        // A level above 3 has no `OptLevel`; `parse` rejects it before a `BuildOptions` exists.
        assert_eq!(OptLevel::from_speed_level(4), None);
        let bindings = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::BindingsJs,
            ..BuildOptions::default()
        };
        let error = build(&module, &project, &directory.path.join("f.mjs"), bindings).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                "E2004",
                "bindings need at least one 'export def' entry point"
            )
        );
        let error = build(&module, &project, &directory.path.join("f.js"), bindings).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                "E2000",
                "bindings output must end with '.mjs'; declarations are written next to it as '<name>.d.mts'"
            )
        );
        for (options, message) in [
            (
                BuildOptions {
                    target: Target::Native,
                    ..bindings
                },
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                BuildOptions {
                    target: Target::Wasm64,
                    ..bindings
                },
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                BuildOptions {
                    trap_info: true,
                    ..bindings
                },
                "--trap-info is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    debug_info: true,
                    ..bindings
                },
                "--debug-info is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    debug_output: true,
                    ..bindings
                },
                "--debug-output is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    wasm_simd: true,
                    ..bindings
                },
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    wasm_tail_call: true,
                    ..bindings
                },
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    allocator: llvm::Allocator::Counting,
                    ..bindings
                },
                "--allocator is not valid for bindings output; pass it when building the .wasm",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!((error.code, error.message.as_str()), ("E2000", message));
        }
        assert!(bindings.validate().is_ok());
        // `--wasm-feature threads` selects the glue of a thread pool.
        assert!(
            BuildOptions {
                wasm_threads: true,
                ..bindings
            }
            .validate()
            .is_ok()
        );
        assert_eq!(
            bindings_sidecar_path(Path::new("out/api.v1.mjs")),
            Path::new("out/api.v1.d.mts")
        );
        assert!(bindings_output_error(Emit::BindingsJs, Path::new(".mjs")).is_some());
        assert!(bindings_output_error(Emit::Wasm, Path::new("f.js")).is_none());
        directory.close().unwrap();
    }

    #[test]
    fn validates_the_tail_call_feature_for_the_outputs_with_webassembly_instructions() {
        let tail = |target, emit| BuildOptions {
            target,
            emit,
            wasm_tail_call: true,
            ..BuildOptions::default()
        };
        assert!(!BuildOptions::default().wasm_tail_call);
        for (target, emit) in [
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm32, Emit::Llvm),
            (Target::Wasm64, Emit::Wasm),
            (Target::Wasm64, Emit::Object),
            (Target::Wasm64, Emit::Llvm),
        ] {
            let result = tail(target, emit).validate();
            assert!(result.is_ok(), "{target:?} {emit:?}: {result:?}");
        }
        for (target, emit) in [
            (Target::Native, Emit::Executable),
            (Target::Native, Emit::Llvm),
            (Target::Wasm32, Emit::Header),
        ] {
            assert_eq!(
                tail(target, emit).validate().unwrap_err().message,
                "--wasm-feature tail-call requires wasm32 or wasm64 object, LLVM IR, or WASM output",
                "{target:?} {emit:?}"
            );
        }
        // The option is part of the text that the build cache hashes.
        let text = |options: BuildOptions| format!("{options:?}");
        let off = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_ne!(text(off), text(tail(Target::Wasm32, Emit::Wasm)));
    }

    /// The compile of one module and the compile of a unit of it get the same WebAssembly flags from one function, with
    /// the tail-call flag spelled out either way (PM09), so that the units are what the module would have been.
    #[test]
    fn webassembly_compiles_get_the_target_and_feature_flags_of_one_function() {
        let flags = |options: BuildOptions| -> Vec<String> {
            wasm_target_args(&options)
                .iter()
                .map(|flag| flag.to_string_lossy().into_owned())
                .collect()
        };
        let wasm = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_eq!(
            flags(wasm),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-mno-simd128",
                "-mno-tail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                wasm_tail_call: true,
                ..wasm
            }),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-mno-simd128",
                "-mtail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                wasm_simd: true,
                wasm_tail_call: true,
                ..wasm
            }),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-msimd128",
                "-mtail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                target: Target::Wasm64,
                wasm_threads: true,
                ..wasm
            }),
            [
                "--target=wasm64-unknown-unknown",
                "-mbulk-memory",
                "-matomics",
                "-mno-simd128",
                "-mno-tail-call"
            ]
        );
    }

    #[test]
    fn validates_shared_libraries_and_native_bindings() {
        let shared = BuildOptions {
            emit: Emit::Shared,
            ..BuildOptions::default()
        };
        assert!(shared.validate().is_ok());
        for options in [
            BuildOptions {
                allocator: llvm::Allocator::Counting,
                ..shared
            },
            BuildOptions {
                allocator: llvm::Allocator::Small,
                ..shared
            },
            BuildOptions {
                cpu: Cpu::Native,
                ..shared
            },
        ] {
            if options.cpu == Cpu::Native && native_cpu_flag(env::consts::ARCH).is_err() {
                continue;
            }
            assert!(options.validate().is_ok(), "{options:?}");
        }
        assert!(
            BuildOptions {
                trap_return: true,
                trap_info: true,
                ..shared
            }
            .validate()
            .is_ok()
        );
        let win_shared = BuildOptions {
            triple: Some(Triple::X86_64WindowsGnu),
            ..shared
        };
        assert!(win_shared.validate().is_ok());
        assert!(
            BuildOptions {
                trap_return: true,
                ..win_shared
            }
            .validate()
            .is_ok()
        );
        assert!(
            BuildOptions {
                triple: Some(Triple::X86_64WindowsMsvc),
                trap_return: true,
                ..shared
            }
            .validate()
            .is_ok()
        );
        for valid in ["tag.dll", "TAG.DLL", "dir/my lib.dll"] {
            assert!(
                shared_output_error(win_shared, Path::new(valid)).is_none(),
                "{valid}"
            );
        }
        for invalid in ["tag.so", "tag.dylib", "tag", ".dll"] {
            let err = shared_output_error(win_shared, Path::new(invalid)).expect(invalid);
            assert_eq!(err.code, "E2000");
            assert_eq!(
                err.message,
                "a Windows shared library must end with '.dll'; its import library is written next to it as '<stem>.lib'"
            );
        }
        assert_eq!(
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..shared
            }
            .validate()
            .unwrap_err()
            .message,
            "--allocator host cannot be combined with --emit shared: a shared library resolves its symbols when it is linked; link the object into the host that defines tsuzuri_host_alloc, tsuzuri_host_free, and tsuzuri_host_realloc"
        );
        assert_eq!(
            BuildOptions {
                target: Target::Wasm32,
                ..shared
            }
            .validate()
            .unwrap_err()
            .message,
            "'--emit shared' requires '--target native'"
        );
        for (emit, kind, extension) in [
            (Emit::BindingsCs, "bindings-cs", "cs"),
            (Emit::BindingsPy, "bindings-py", "py"),
            (Emit::BindingsCpp, "bindings-cpp", "hpp"),
            (Emit::BindingsSwift, "bindings-swift", "swift"),
        ] {
            let bindings = BuildOptions {
                emit,
                ..BuildOptions::default()
            };
            assert!(bindings.validate().is_ok());
            assert!(
                BuildOptions {
                    trap_return: true,
                    ..bindings
                }
                .validate()
                .is_ok()
            );
            assert_eq!(
                BuildOptions {
                    target: Target::Wasm32,
                    ..bindings
                }
                .validate()
                .unwrap_err()
                .message,
                format!("'--emit {kind}' requires '--target native'")
            );
            for (options, option) in [
                (
                    BuildOptions {
                        trap_info: true,
                        ..bindings
                    },
                    "--trap-info",
                ),
                (
                    BuildOptions {
                        debug_info: true,
                        ..bindings
                    },
                    "--debug-info",
                ),
                (
                    BuildOptions {
                        allocator: llvm::Allocator::Counting,
                        ..bindings
                    },
                    "--allocator",
                ),
            ] {
                assert_eq!(
                    options.validate().unwrap_err().message,
                    format!(
                        "{option} is not valid for bindings output; pass it when building the shared library"
                    )
                );
            }
            assert_eq!(
                bindings.output_path(Path::new("dir/Main.tz")),
                Path::new(&format!("dir/Main.{extension}"))
            );
            assert!(bindings_output_error(emit, Path::new(&format!("lib.{extension}"))).is_none());
            assert_eq!(
                bindings_output_error(emit, Path::new("lib.txt"))
                    .unwrap()
                    .message,
                format!(
                    "bindings output must end with '.{extension}'; its file name, without the extension, names the shared library"
                )
            );
        }
    }

    #[test]
    fn validates_bitcode_output() {
        let bitcode = BuildOptions {
            emit: Emit::Bitcode,
            ..BuildOptions::default()
        };
        assert_eq!(
            bitcode.output_path(Path::new("dir/Main.tz")),
            Path::new("dir/Main.bc")
        );
        // WebAssembly: wasm32 on every host, with the options that an object of it has.
        let wasm = BuildOptions {
            target: Target::Wasm32,
            ..bitcode
        };
        for options in [
            wasm,
            BuildOptions {
                optimization: OptLevel::Oz,
                debug_info: true,
                wasm_simd: true,
                wasm_max_memory: Some(64 << 20),
                ..wasm
            },
        ] {
            assert!(options.validate().is_ok(), "{options:?}");
        }
        for (options, message) in [
            (
                BuildOptions {
                    target: Target::Wasm64,
                    ..bitcode
                },
                "'--emit bitcode' requires '--target native' or '--target wasm32'; wasm64 bitcode is not supported",
            ),
            (
                BuildOptions {
                    wasm_threads: true,
                    ..wasm
                },
                "--wasm-feature threads requires wasm32 object or WASM output",
            ),
            (
                BuildOptions {
                    wasm_jspi: true,
                    ..wasm
                },
                "--wasm-feature jspi requires wasm32 or wasm64 object, LLVM IR, WASM, or JavaScript bindings output",
            ),
            (
                BuildOptions {
                    wasm_host: Some(WasmHost::Wasi),
                    ..wasm
                },
                "--wasm-host wasi requires wasm32 object or WASM output",
            ),
            (
                BuildOptions {
                    wasm_stack_size: Some(1 << 20),
                    ..wasm
                },
                "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size",
            ),
            (
                BuildOptions {
                    trap_return: true,
                    ..wasm
                },
                "--trap-mode return is only valid for native object, llvm or header output",
            ),
        ] {
            assert_eq!(
                options.validate().unwrap_err().message,
                message,
                "{options:?}"
            );
        }
        if cfg!(windows) {
            assert_eq!(
                bitcode.validate().unwrap_err().message,
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally"
            );
            return;
        }
        assert!(bitcode.validate().is_ok());
        // The options of an object keep their meaning for bitcode.
        for options in [
            BuildOptions {
                optimization: OptLevel::Oz,
                debug_info: true,
                ..bitcode
            },
            BuildOptions {
                trap_return: true,
                trap_info: true,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Small,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Counting,
                ..bitcode
            },
            BuildOptions {
                triple: Some(Triple::X86_64LinuxGnu),
                ..bitcode
            },
        ] {
            assert!(options.validate().is_ok(), "{options:?}");
        }
        if native_cpu_flag(env::consts::ARCH).is_ok() {
            assert!(
                BuildOptions {
                    cpu: Cpu::Native,
                    ..bitcode
                }
                .validate()
                .is_ok()
            );
        }
        for (options, message) in [
            (
                BuildOptions {
                    triple: Some(Triple::X86_64WindowsMsvc),
                    ..bitcode
                },
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally",
            ),
            (
                BuildOptions {
                    strip: true,
                    ..bitcode
                },
                "--strip requires native executable output (--emit exe)",
            ),
            (
                BuildOptions {
                    freestanding: true,
                    allocator: llvm::Allocator::Host,
                    ..bitcode
                },
                "--freestanding requires object, LLVM IR, or header output",
            ),
        ] {
            assert_eq!(
                options.validate().unwrap_err().message,
                message,
                "{options:?}"
            );
        }
    }

    #[test]
    fn shared_libraries_export_the_public_entry_points_the_ir_defines() {
        let (directory, project) = project(
            &[(
                "Main.tz",
                "export def add :: i64 -> i64 -> i64\nfn add a b = a + b\nexport def copy :: ref [i64] -> [i64]\nfn copy values = Array.map (\\value -> value) values\n",
            )],
            "Main.tz",
        );
        let module = project.analyze().unwrap();
        let ir = "define i64 @tz_add(i64 %arg0) {\ndefine weak ptr @tsuzuri_alloc(i64 %size) nounwind {\ndefine weak void @tsuzuri_free(ptr %value) nounwind {\ndefine weak hidden void @tz_soft_op(ptr %0) {\ndefine internal ptr @tz.alloc(i64 %size) {\n";
        assert_eq!(
            shared_exports(ir, &module, false),
            ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_copy"]
        );
        assert_eq!(
            shared_exports(ir, &module, true),
            [
                "tsuzuri_alloc",
                "tsuzuri_free",
                "tsuzuri_try_add",
                "tsuzuri_try_copy",
                "tz_add",
                "tz_copy"
            ]
        );
        let win_ir = "define dllexport i64 @tz_add(i64 %arg0) uwtable {\ndefine dllexport ptr @tsuzuri_alloc(i64 %size) nounwind uwtable comdat {\ndefine dllexport void @tsuzuri_free(ptr %value) nounwind uwtable comdat {\ndefine weak hidden void @tz_soft_op(ptr %0) uwtable comdat {\n";
        assert_eq!(
            shared_exports(win_ir, &module, false),
            ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_copy"]
        );
        directory.close().unwrap();
    }

    #[test]
    fn windows_module_definitions_name_the_library_and_the_exports() {
        let symbols: Vec<String> = ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_make_tag"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            module_definition("tag.dll", &symbols),
            "LIBRARY \"tag.dll\"\nEXPORTS\n    tsuzuri_alloc\n    tsuzuri_free\n    tz_add\n    tz_make_tag\n"
        );
        assert_eq!(
            llvm::LINK_BITCODE,
            ["-Xclang", "-mlink-bitcode-file", "-Xclang"]
        );
        assert!(windows_trap_only_object(true, Emit::Object, true, false));
        assert!(!windows_trap_only_object(true, Emit::Object, true, true));
        assert!(!windows_trap_only_object(true, Emit::Object, false, false));
        assert!(!windows_trap_only_object(true, Emit::Object, false, true));
        assert!(!windows_trap_only_object(false, Emit::Object, true, false));
        assert!(!windows_trap_only_object(true, Emit::Shared, true, false));
        assert!(!windows_trap_only_object(
            true,
            Emit::Executable,
            true,
            false
        ));
        assert_eq!(
            module_definition("my lib.dll", &symbols[..2]),
            "LIBRARY \"my lib.dll\"\nEXPORTS\n    tsuzuri_alloc\n    tsuzuri_free\n"
        );
    }

    #[test]
    fn undefined_symbol_hints_name_the_symbols() {
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: GdiFlush\r\n>>> referenced by module.o:(main)\r\n"
            ),
            ["GdiFlush"]
        );
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: __declspec(dllimport) GdiFlush\r\n"
            ),
            ["GdiFlush"]
        );
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: int __cdecl foo(void)\r\n\
                 lld-link: error: undefined symbol: int __cdecl bar(int)\r\n"
            ),
            ["int __cdecl foo(void)", "int __cdecl bar(int)"]
        );
        assert_eq!(
            undefined_symbols(
                "host.obj : error LNK2019: unresolved external symbol \"int __cdecl foo(void)\" (?foo@@YAHXZ) referenced in function main\r\n\
                 host.obj : error LNK2001: unresolved external symbol \"int __cdecl bar(int)\" (?bar@@YAHH@Z)\r\n"
            ),
            [
                "\"int __cdecl foo(void)\" (?foo@@YAHXZ)",
                "\"int __cdecl bar(int)\" (?bar@@YAHH@Z)"
            ]
        );
        assert_eq!(
            undefined_symbols(
                "tag.obj : error LNK2019: unresolved external symbol malloc referenced in function tz.string.to_well_formed\r\n\
                 tag.obj : error LNK2019: unresolved external symbol free referenced in function tz.free\r\n\
                 tag.obj : error LNK2019: unresolved external symbol realloc referenced in function tz.realloc\r\n\
                 tag.obj : error LNK2019: unresolved external symbol malloc referenced in function other\r\n\
                 ab.exe : fatal error LNK1120: 3 unresolved externals\r\n"
            ),
            ["malloc", "free", "realloc"]
        );
        assert_eq!(
            undefined_symbols("LINK : error LNK2001: unresolved external symbol tsuzuri_alloc\r\n"),
            ["tsuzuri_alloc"]
        );
        assert_eq!(
            undefined_symbols("ld.lld: error: undefined symbol: tsuzuri_host_Main_host_value\n"),
            ["tsuzuri_host_Main_host_value"]
        );
        assert_eq!(
            undefined_symbols("ld64.lld: error: undefined symbol: _tsuzuri_host_Main_host_value\n"),
            ["tsuzuri_host_Main_host_value"]
        );
        assert_eq!(
            undefined_symbols("host.c:(.text+0x5): undefined reference to `sqlite3_open'\n"),
            ["sqlite3_open"]
        );
        assert_eq!(
            undefined_symbols("host.c:(.text+0x5): undefined reference to ‘sqlite3_close’\n"),
            ["sqlite3_close"]
        );
        assert_eq!(
            undefined_symbols(
                "Undefined symbols for architecture arm64:\n  \"_tsuzuri_host_Main_host_value\", referenced from:\n      _main in module.o\n  \"_c_helper\", referenced from:\n      _main in module.o\nld: symbol(s) not found for architecture arm64\n"
            ),
            ["tsuzuri_host_Main_host_value", "c_helper"]
        );
        let nine: String = (1..=9)
            .map(|i| format!("ld.lld: error: undefined symbol: sym_{i}\n"))
            .collect();
        let nine_syms = undefined_symbols(&nine);
        assert_eq!(nine_syms.len(), 9);
        let hint9 = unresolved_symbols_hint(&nine_syms);
        assert!(hint9.starts_with(
            "unresolved symbols: sym_1, sym_2, sym_3, sym_4, sym_5, sym_6, sym_7, sym_8, and 1 more; link the objects or libraries"
        ));
        assert!(!hint9.contains("'Blas' and 'Lapack'"));
        // NC12: the symbols of the explicit backends get the sentence that names a library, also
        // when they are past the eight that the message lists.
        let blas = undefined_symbols(
            "Undefined symbols for architecture arm64:\n  \"_cblas_dgemm\", referenced from:\n      _main in module.o\nld: symbol(s) not found for architecture arm64\n",
        );
        assert_eq!(blas, ["cblas_dgemm"]);
        assert!(unresolved_symbols_hint(&blas).ends_with(
            "; 'Blas' and 'Lapack' call a BLAS and LAPACK library that the program links: add '--framework Accelerate' on macOS or '-l openblas' (or 'frameworks' or 'libraries' under [native]), or use the portable 'Linalg'"
        ));
        let mut many = nine_syms.clone();
        many.push("dsyevd_".to_owned());
        assert!(unresolved_symbols_hint(&many).contains("'Blas' and 'Lapack'"));

        for non_undefined in [
            "module.ll:12:15: error: use of undefined value '@tz.fn.Main.shim_run'\n",
            "LINK : fatal error LNK1181: cannot open input file 'm.lib'\r\n",
            "ld.lld: error: unable to find library -lfoo\n",
            "clang: error: no such file or directory: 'missing.o'\n",
            "wasm-ld: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "wasm-ld-21: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "/usr/bin/wasm-ld-21: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "C:\\llvm\\bin\\wasm-ld-21.exe: error: module.o: undefined symbol: tsuzuri_io_write\r\n",
        ] {
            assert!(
                undefined_symbols(non_undefined).is_empty(),
                "unexpected match for: {non_undefined}"
            );
        }
        assert!(is_wasm_ld_name("wasm-ld"));
        assert!(is_wasm_ld_name("/usr/bin/wasm-ld-21"));
        assert!(is_wasm_ld_name(r"C:\llvm\bin\wasm-ld.exe"));
        assert!(!is_wasm_ld_name("clang"));
    }

    #[test]
    fn windows_hardening_defaults_and_link_flags_follow_target_and_toolchain() {
        let x64_msvc = Platform::new(Some(Triple::X86_64WindowsMsvc));
        let arm64_msvc = Platform::new(Some(Triple::Aarch64WindowsMsvc));
        let x64_gnu = Platform::new(Some(Triple::X86_64WindowsGnu));
        let linux = Platform::new(Some(Triple::X86_64LinuxGnu));
        let clang = OsStr::new("clang");
        let bundled = OsStr::new("tsuzuri-clang.exe");

        for emit in [Emit::Executable, Emit::Shared] {
            assert_eq!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                ),
                vec![
                    OsString::from("-Xlinker"),
                    OsString::from("/CETCOMPAT"),
                    OsString::from("-Xlinker"),
                    OsString::from("/guard:cf"),
                ],
            );
            assert_eq!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    Some(false),
                    Some(CfGuard::Off),
                    true,
                    clang,
                ),
                Vec::<OsString>::new(),
            );
            assert_eq!(
                windows_hardening_link_args_for(
                    arm64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                ),
                vec![OsString::from("-Xlinker"), OsString::from("/guard:cf")],
            );
            assert!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    bundled
                )
                .is_empty()
            );
            assert!(
                windows_hardening_link_args_for(
                    x64_gnu,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                )
                .is_empty()
            );
        }

        for platform in [x64_msvc, arm64_msvc] {
            for emit in [Emit::Object, Emit::Llvm] {
                assert_eq!(
                    effective_cf_guard_for(platform, Target::Native, emit, None, false, clang),
                    CfGuard::Tables,
                );
                assert_eq!(
                    effective_cf_guard_for(platform, Target::Native, emit, None, true, bundled),
                    CfGuard::Off,
                );
            }
        }
        assert_eq!(
            effective_cf_guard_for(linux, Target::Native, Emit::Llvm, None, false, clang),
            CfGuard::Off,
        );

        for (platform, emit, cet, cf, host_win, tool_name) in [
            (arm64_msvc, Emit::Executable, Some(true), None, true, clang),
            (x64_msvc, Emit::Executable, Some(true), None, true, bundled),
            (x64_gnu, Emit::Executable, Some(true), None, true, clang),
            (linux, Emit::Executable, Some(true), None, false, clang),
            (x64_msvc, Emit::Object, Some(true), None, true, clang),
            (
                x64_msvc,
                Emit::Executable,
                None,
                Some(CfGuard::Tables),
                true,
                bundled,
            ),
            (
                x64_gnu,
                Emit::Object,
                None,
                Some(CfGuard::Checks),
                true,
                clang,
            ),
            (linux, Emit::Llvm, None, Some(CfGuard::Tables), false, clang),
            (
                x64_msvc,
                Emit::Header,
                None,
                Some(CfGuard::Tables),
                true,
                clang,
            ),
        ] {
            let err = validate_windows_hardening_for(
                platform,
                Target::Native,
                emit,
                cet,
                cf,
                host_win,
                tool_name,
            )
            .unwrap_err();
            assert_eq!(err.code, "E2000");
            assert_eq!(err.kind, Some("windows_hardening_unavailable"));
        }

        let plain = "define i32 @f() {\n  ret i32 1\n}\n".to_owned();
        let tables = llvm::with_cfguard(plain.clone(), false);
        assert!(
            tables.contains("!llvm.module.flags = !{!0}\n!0 = !{i32 2, !\"cfguard\", i32 1}\n")
        );
        assert_eq!(llvm::with_cfguard(tables.clone(), true), tables);

        let dbg_ir = "define i32 @f() {\n  ret i32 1\n}\n!0 = distinct !DICompileUnit()\n!1 = !{i32 7, !\"Dwarf Version\", i32 4}\n!llvm.dbg.cu = !{!0}\n!llvm.module.flags = !{!1}\n".to_owned();
        let merged = llvm::with_cfguard(llvm::with_codeview(dbg_ir), true);
        assert_eq!(
            merged
                .lines()
                .filter(|l| l.starts_with("!llvm.module.flags = "))
                .count(),
            1,
            "{merged}"
        );
        assert!(merged.contains("!2 = !{i32 2, !\"CodeView\", i32 1}\n!3 = !{i32 2, !\"cfguard\", i32 2}\n!llvm.module.flags = !{!1, !2, !3}"), "{merged}");
    }

    #[test]
    fn wasm_memory_limits_accept_boundaries_and_reject_invalid_values() {
        let wasm32 = |max, stack| wasm_memory_limits(Target::Wasm32, max, stack);
        let wasm64 = |max, stack| wasm_memory_limits(Target::Wasm64, max, stack);
        assert_eq!(wasm32(None, None).unwrap(), (16777216, 1048576));
        assert_eq!(wasm64(None, None).unwrap(), (16777216, 1048576));
        assert_eq!(
            wasm32(Some(4294901760), None).unwrap(),
            (4294901760, 1048576)
        );
        assert_eq!(
            wasm64(Some(17179869184), Some(4294967296)).unwrap(),
            (17179869184, 4294967296)
        );
        assert_eq!(wasm32(Some(131072), Some(65536)).unwrap(), (131072, 65536));
        let memory =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 4 GiB - 64 KiB on wasm32";
        let memory64 =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 16 GiB on wasm64";
        let stack = "--wasm-stack-size must be a multiple of 16 bytes and at least 64 KiB";
        let relation = "--wasm-max-memory must be at least the stack size plus 64 KiB; raise the memory limit or lower --wasm-stack-size";
        for (target, max, size, message) in [
            (Target::Wasm32, Some(4294967296), None, memory),
            (Target::Wasm32, Some(17179869184), None, memory),
            (Target::Wasm32, Some(100000), None, memory),
            (Target::Wasm64, Some(17179934720), None, memory64),
            (Target::Wasm64, Some(100000), None, memory64),
            (Target::Wasm32, Some(0), None, relation),
            (Target::Wasm32, Some(1048576), None, relation),
            (Target::Wasm32, Some(131072), Some(65552), relation),
            (Target::Wasm32, None, Some(16777216), relation),
            (Target::Wasm64, None, Some(u64::MAX - 15), relation),
            (Target::Wasm32, None, Some(1000), stack),
            (Target::Wasm32, None, Some(32768), stack),
            (Target::Wasm64, Some(100000), Some(1000), stack),
        ] {
            let error = wasm_memory_limits(target, max, size).unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                ("E2000", message),
                "{target:?} {max:?} {size:?}"
            );
        }
    }

    #[test]
    fn stack_checks_cover_threads_and_wasm32_memory_above_2_gib() {
        for (target, threads, max, checked) in [
            (Target::Wasm32, false, DEFAULT_WASM_MAX_MEMORY, false),
            (Target::Wasm32, false, 1 << 31, false),
            (Target::Wasm32, false, (1 << 31) + 65536, true),
            (Target::Wasm32, true, DEFAULT_WASM_MAX_MEMORY, true),
            (Target::Wasm64, false, 1 << 34, false),
            (Target::Native, false, DEFAULT_WASM_MAX_MEMORY, false),
        ] {
            assert_eq!(
                wasm_stack_checks(target, threads, max),
                checked,
                "{target:?} {threads} {max}"
            );
        }
    }

    #[test]
    fn manifest_wasm_fills_only_unset_options_for_applicable_outputs() {
        let manifest = crate::package::WasmSettings {
            max_memory: Some(268435456),
            stack_size: Some(4194304),
        };
        let options = |target, emit, max| BuildOptions {
            target,
            emit,
            wasm_max_memory: max,
            ..BuildOptions::default()
        };
        for (target, emit, cli, max, stack) in [
            (
                Target::Wasm32,
                Emit::Wasm,
                None,
                Some(268435456),
                Some(4194304),
            ),
            (
                Target::Wasm64,
                Emit::Wasm,
                None,
                Some(268435456),
                Some(4194304),
            ),
            (
                Target::Wasm32,
                Emit::Wasm,
                Some(65536 * 1024),
                Some(65536 * 1024),
                Some(4194304),
            ),
            (Target::Wasm32, Emit::Object, None, Some(268435456), None),
            (Target::Wasm64, Emit::Llvm, None, Some(268435456), None),
            (Target::Wasm32, Emit::Header, None, None, None),
            (Target::Native, Emit::Executable, None, None, None),
            (Target::Native, Emit::Llvm, None, None, None),
        ] {
            let merged = options(target, emit, cli).with_manifest_wasm(manifest);
            assert_eq!(
                (merged.wasm_max_memory, merged.wasm_stack_size),
                (max, stack),
                "{target:?} {emit:?}"
            );
            merged.validate().unwrap();
        }
    }

    #[test]
    fn subsystem_link_args_follow_the_linker() {
        assert!(subsystem_link_args(None, true).is_empty());
        assert!(subsystem_link_args(None, false).is_empty());
        assert!(subsystem_link_args(Some(Subsystem::Console), true).is_empty());
        assert!(subsystem_link_args(Some(Subsystem::Console), false).is_empty());
        assert_eq!(
            subsystem_link_args(Some(Subsystem::Windows), true),
            vec![
                OsString::from("-Xlinker"),
                OsString::from("/subsystem:windows"),
                OsString::from("-Xlinker"),
                OsString::from("/entry:mainCRTStartup"),
            ]
        );
        assert_eq!(
            subsystem_link_args(Some(Subsystem::Windows), false),
            vec![OsString::from("-Wl,--subsystem,windows")]
        );
    }

    #[test]
    fn validate_limits_subsystem_to_windows_executables() {
        for triple in [Triple::X86_64WindowsGnu, Triple::Aarch64WindowsMsvc] {
            let options = BuildOptions {
                triple: Some(triple),
                subsystem: Some(Subsystem::Windows),
                ..BuildOptions::default()
            };
            options.validate().unwrap();
        }
        let non_exe = BuildOptions {
            emit: Emit::Object,
            triple: Some(Triple::X86_64WindowsMsvc),
            subsystem: Some(Subsystem::Windows),
            ..BuildOptions::default()
        };
        assert_eq!(non_exe.validate().unwrap_err().code, "E2000");

        let non_windows = BuildOptions {
            triple: Some(Triple::X86_64LinuxGnu),
            subsystem: Some(Subsystem::Windows),
            ..BuildOptions::default()
        };
        assert_eq!(non_windows.validate().unwrap_err().code, "E2000");

        let manifest = crate::package::WindowsSettings {
            subsystem: Some(Subsystem::Windows),
            ..Default::default()
        };
        assert_eq!(
            BuildOptions {
                emit: Emit::Object,
                triple: Some(Triple::X86_64WindowsMsvc),
                ..BuildOptions::default()
            }
            .with_manifest_windows(&manifest)
            .subsystem,
            None
        );
        assert_eq!(
            BuildOptions {
                triple: Some(Triple::X86_64LinuxGnu),
                ..BuildOptions::default()
            }
            .with_manifest_windows(&manifest)
            .subsystem,
            None
        );
    }

    #[test]
    fn resource_compiler_follows_the_five_step_search_order() {
        let root = env::temp_dir().join(format!(
            "tsuzuri-w10-rc-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dist = root.join("dist");
        let dist_bin = dist.join("bin");
        let dist_zig = dist.join("zig");
        let llvm_bin = root.join("llvm/bin");
        let path_llvm = root.join("path-llvm");
        let path_msvc = root.join("path-msvc");
        for dir in [&dist_bin, &dist_zig, &llvm_bin, &path_llvm, &path_msvc] {
            fs::create_dir_all(dir).unwrap();
        }
        let root = crate::cache::real_path(&root).unwrap_or(root);
        let dist = root.join("dist");
        let dist_bin = dist.join("bin");
        let dist_zig = dist.join("zig");
        let llvm_bin = root.join("llvm").join("bin");
        let path_llvm = root.join("path-llvm");
        let path_msvc = root.join("path-msvc");
        let touch = |path: &Path| {
            fs::write(path, b"stub").unwrap();
            path.to_path_buf()
        };
        let launcher = touch(&dist_bin.join("tsuzuri-clang.exe"));
        let bundled_zig = touch(&dist_zig.join("zig.exe"));
        let clang = touch(&llvm_bin.join("clang.exe"));
        let beside_rc = touch(&llvm_bin.join("llvm-rc.exe"));
        let path_llvm_rc = touch(&path_llvm.join("llvm-rc.exe"));
        let path_rc_exe = touch(&path_msvc.join("rc.exe"));
        let search_both = env::join_paths([&path_llvm, &path_msvc]).unwrap();
        let search_msvc = env::join_paths([&path_msvc]).unwrap();

        // 1. TSUZURI_RC wins over everything, and an empty value stops without falling back.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                Some(OsString::from("C:/custom/rc.exe")),
                launcher.as_os_str(),
                None,
                Some(&dist),
                Some(&search_both),
            )
            .unwrap(),
            (OsString::from("C:/custom/rc.exe"), Vec::new())
        );
        let empty_err = resource_compiler_from(
            "dialogs.rc",
            Some(OsString::new()),
            launcher.as_os_str(),
            None,
            Some(&dist),
            Some(&search_both),
        )
        .unwrap_err();
        assert_eq!(empty_err.code, "E2002");
        assert_eq!(
            empty_err.kind,
            Some(DiagnosticKind::ResourceCompilerMissing.id())
        );

        // 2. Bundled launcher with zig/zig.exe runs `zig rc`.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                launcher.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (
                bundled_zig.clone().into_os_string(),
                vec![OsString::from("rc")]
            )
        );

        // ARM64 bundled layout (no zig/zig.exe and no llvm-rc in bin/ or PATH) fails with resource_compiler_missing.
        fs::remove_file(&bundled_zig).unwrap();
        let arm_err = resource_compiler_from(
            "dialogs.rc",
            None,
            launcher.as_os_str(),
            None,
            Some(&dist),
            None,
        )
        .unwrap_err();
        assert_eq!(arm_err.code, "E2002");
        assert_eq!(
            arm_err.kind,
            Some(DiagnosticKind::ResourceCompilerMissing.id())
        );
        assert!(
            arm_err.message.contains("'dialogs.rc'"),
            "{}",
            arm_err.message
        );

        // 3. llvm-rc beside Clang wins over PATH; then llvm-rc on PATH wins over rc.exe.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (beside_rc.clone().into_os_string(), Vec::new())
        );
        fs::remove_file(&beside_rc).unwrap();
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (path_llvm_rc.into_os_string(), Vec::new())
        );

        // 4. rc.exe on PATH when llvm-rc is absent.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_msvc),
            )
            .unwrap(),
            (path_rc_exe.into_os_string(), Vec::new())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_bounded_resource_rejects_oversized_files_before_reading() {
        let root = env::temp_dir().join(format!(
            "tsuzuri-w10-bounded-read-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let big = root.join("huge.manifest");
        let file = fs::File::create(&big).unwrap();
        file.set_len((crate::winres::MAX_MANIFEST_BYTES + 1) as u64)
            .unwrap();
        drop(file);

        let err = read_bounded_resource(
            &big,
            Path::new("huge.manifest"),
            crate::winres::MAX_MANIFEST_BYTES,
            "not a valid manifest: exceeds the 1 MiB limit",
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, "E2001");
        assert_eq!(err.kind, Some(DiagnosticKind::WindowsResourceInvalid.id()));
        assert!(err.message.contains("'huge.manifest'"), "{}", err.message);

        let small = root.join("ok.manifest");
        fs::write(&small, b"<assembly/>").unwrap();
        assert_eq!(
            read_bounded_resource(
                &small,
                Path::new("ok.manifest"),
                crate::winres::MAX_MANIFEST_BYTES,
                "not a valid manifest: exceeds the 1 MiB limit",
                false,
            )
            .unwrap(),
            b"<assembly/>"
        );

        // Cumulative resource budget stops before reading or retaining beyond 64 MiB across repeated .res files.
        let chunk_res = crate::winres::write(&[crate::winres::Resource {
            kind: crate::winres::Name::Id(10),
            name: crate::winres::Name::Id(1),
            language: 0x0409,
            memory_flags: 0x0030,
            data_version: 0,
            version: 0,
            characteristics: 0,
            data: vec![0xAA; 20 * 1024 * 1024],
        }]);
        fs::write(root.join("chunk.res"), &chunk_res).unwrap();
        drop(chunk_res);
        let staging = root.join("staging");
        fs::create_dir_all(&staging).unwrap();
        let project = Project {
            sources: vec![SourceFile {
                path: root.join("Main.tz"),
                relative_path: PathBuf::from("Main.tz"),
                name: "Main".into(),
                text: "42\n".into(),
                origin: ModuleOrigin::User,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }],
            manifests: Vec::new(),
            root: 0,
            root_package: Some(crate::package::PackageId {
                name: "app".into(),
                root: root.clone(),
            }),
            wasm: Default::default(),
            native: Default::default(),
            capabilities: None,
            windows: crate::package::WindowsSettings {
                resources: (0..100).map(|_| PathBuf::from("chunk.res")).collect(),
                ..Default::default()
            },
            macos: Default::default(),
        };
        let cumulative_err = windows_resources(&project, &staging).unwrap_err();
        assert_eq!(cumulative_err.code, "E2001");
        assert_eq!(
            cumulative_err.kind,
            Some(DiagnosticKind::WindowsResourceInvalid.id())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validate_rejects_wasm_memory_options_outside_wasm_outputs() {
        let memory = Some(67108864);
        let stack = Some(2097152);
        let options = |target, emit, wasm_max_memory, wasm_stack_size, wasm_threads| BuildOptions {
            target,
            emit,
            wasm_max_memory,
            wasm_stack_size,
            wasm_threads,
            ..BuildOptions::default()
        };
        let limit =
            "--wasm-max-memory requires wasm32 or wasm64 object, LLVM IR, bitcode, or WASM output";
        let size = "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size";
        for (target, emit, max, stack, message) in [
            (Target::Native, Emit::Executable, memory, None, limit),
            (Target::Native, Emit::Object, memory, None, limit),
            (Target::Native, Emit::Llvm, memory, None, limit),
            (Target::Native, Emit::Wgsl, memory, None, limit),
            (Target::Native, Emit::WgslRelaxed, memory, None, limit),
            (Target::Native, Emit::Spirv, memory, None, limit),
            (Target::Native, Emit::SpirvRelaxed, memory, None, limit),
            (Target::Wasm32, Emit::Header, memory, None, limit),
            (Target::Wasm64, Emit::Header, memory, None, limit),
            (Target::Native, Emit::Executable, None, stack, size),
            (Target::Wasm32, Emit::Object, None, stack, size),
            (Target::Wasm32, Emit::Llvm, None, stack, size),
            (Target::Wasm64, Emit::Llvm, None, stack, size),
            (Target::Wasm32, Emit::Header, None, stack, size),
            (Target::Wasm32, Emit::Object, memory, stack, size),
        ] {
            let error = options(target, emit, max, stack, false)
                .validate()
                .unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                ("E2000", message),
                "{target:?} {emit:?}"
            );
        }
        for (emit, max, stack, threads) in [
            (Emit::Object, memory, None, false),
            (Emit::Llvm, memory, None, false),
            (Emit::Wasm, memory, stack, false),
            (Emit::Wasm, None, stack, false),
            (Emit::Wasm, memory, stack, true),
            (Emit::Object, memory, None, true),
        ] {
            options(Target::Wasm32, emit, max, stack, threads)
                .validate()
                .unwrap();
            if !threads {
                options(Target::Wasm64, emit, max, stack, threads)
                    .validate()
                    .unwrap();
            }
        }
        assert_eq!(
            options(Target::Wasm64, Emit::Wasm, None, None, true)
                .validate()
                .unwrap_err()
                .message,
            "--wasm-feature threads requires wasm32 object or WASM output"
        );
        assert_eq!(
            options(Target::Wasm32, Emit::Wasm, Some(1048576), None, false)
                .validate()
                .unwrap_err()
                .code,
            "E2000"
        );
    }

    #[test]
    fn validate_limits_trap_mode_return_to_native_object_llvm_and_header_output() {
        let options = |target, emit| BuildOptions {
            target,
            emit,
            trap_return: true,
            trap_info: emit != Emit::Header,
            ..BuildOptions::default()
        };
        for emit in [Emit::Object, Emit::Llvm, Emit::Header] {
            options(Target::Native, emit).validate().unwrap();
        }
        let message = "--trap-mode return is only valid for native object, llvm or header output";
        for (target, emit) in [
            (Target::Native, Emit::Executable),
            (Target::Native, Emit::Wgsl),
            (Target::Native, Emit::WgslRelaxed),
            (Target::Native, Emit::Spirv),
            (Target::Native, Emit::SpirvRelaxed),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm32, Emit::Llvm),
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm64, Emit::Object),
        ] {
            let error = options(target, emit).validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{target:?} {emit:?}");
            assert!(
                error.message == message || emit.is_kernel(),
                "{target:?} {emit:?}: {}",
                error.message
            );
        }
    }

    #[test]
    fn validate_fast_allows_only_native_o0_executables_and_objects() {
        let fast = BuildOptions {
            backend: Backend::Fast,
            optimization: OptLevel::O0,
            ..BuildOptions::default()
        };
        // The host and the build of `tsuzuri` decide last, after every option has passed.
        let available = cfg!(all(
            feature = "fast-backend",
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "aarch64", target_arch = "x86_64")
        ));
        for emit in [Emit::Executable, Emit::Object] {
            let result = BuildOptions { emit, ..fast }.validate();
            assert_eq!(result.is_ok(), available, "{emit:?}: {result:?}");
            if let Err(error) = result {
                assert_eq!(error.code, "E2000");
            }
            // `-g` adds the line table and the functions of the program (WP12).
            let result = BuildOptions {
                emit,
                debug_info: true,
                ..fast
            }
            .validate();
            assert_eq!(result.is_ok(), available, "{emit:?} -g: {result:?}");
        }
        // The programmatic default is -O3, which the fast backend does not translate.
        let error = BuildOptions {
            backend: Backend::Fast,
            ..BuildOptions::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast supports only -O0; remove -O3 or use --backend llvm"
        );
        for emit in [
            Emit::Llvm,
            Emit::Header,
            Emit::Wgsl,
            Emit::WgslRelaxed,
            Emit::Spirv,
            Emit::SpirvRelaxed,
            Emit::Shared,
            Emit::BindingsCs,
            Emit::BindingsPy,
            Emit::BindingsCpp,
            Emit::BindingsSwift,
        ] {
            let error = BuildOptions { emit, ..fast }.validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{emit:?}");
            assert!(
                error.message.starts_with(
                    "--backend fast produces only exe and object outputs; use --backend llvm for --emit "
                ),
                "{emit:?}: {}",
                error.message
            );
        }
        // An `--emit` that its `--target` cannot give is an error for every backend, on every host: the
        // error is the one of the LLVM backend, because `--backend llvm` is no way out.
        let emit_target = "'--emit exe' requires '--target native'; '--emit wasm' requires '--target wasm32' or '--target wasm64'";
        for (emit, target, message) in [
            (Emit::Wasm, Target::Native, emit_target),
            (Emit::Executable, Target::Wasm32, emit_target),
            (
                Emit::BindingsJs,
                Target::Native,
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                Emit::Shared,
                Target::Wasm32,
                "'--emit shared' requires '--target native'",
            ),
        ] {
            let error = BuildOptions {
                emit,
                target,
                ..fast
            }
            .validate()
            .unwrap_err();
            assert_eq!(error.message, message, "{emit:?} for {target:?}");
        }
        // The cache key hashes the `Debug` text of the options, so the backend changes the key.
        let llvm = BuildOptions {
            backend: Backend::Llvm,
            ..fast
        };
        assert_ne!(format!("{fast:?}"), format!("{llvm:?}"));
    }

    #[test]
    fn validate_fast_allows_wasm32_modules_and_objects_at_o0() {
        let wasm = BuildOptions {
            backend: Backend::Fast,
            optimization: OptLevel::O0,
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        let available = cfg!(all(
            feature = "fast-backend",
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "aarch64", target_arch = "x86_64")
        ));
        for emit in [Emit::Wasm, Emit::Object] {
            let result = BuildOptions { emit, ..wasm }.validate();
            assert_eq!(result.is_ok(), available, "{emit:?}: {result:?}");
        }
        // What only changes the link, the IR or the checks stays allowed.
        for options in [
            BuildOptions {
                wasm_max_memory: Some(64 << 20),
                wasm_stack_size: Some(128 << 10),
                ..wasm
            },
            BuildOptions {
                trap_info: true,
                allocator: llvm::Allocator::Counting,
                ..wasm
            },
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..wasm
            },
        ] {
            let result = options.validate();
            assert_eq!(result.is_ok(), available, "{options:?}: {result:?}");
        }
        for (options, option) in [
            (
                BuildOptions {
                    wasm_simd: true,
                    ..wasm
                },
                "--wasm-feature simd128",
            ),
            (
                BuildOptions {
                    wasm_threads: true,
                    ..wasm
                },
                "--wasm-feature threads",
            ),
            (
                BuildOptions {
                    wasm_jspi: true,
                    ..wasm
                },
                "--wasm-feature jspi",
            ),
            (
                BuildOptions {
                    wasm_webgpu: true,
                    ..wasm
                },
                "--wasm-feature webgpu",
            ),
            (
                BuildOptions {
                    wasm_net: true,
                    ..wasm
                },
                "--wasm-feature net",
            ),
            (
                BuildOptions {
                    wasm_tail_call: true,
                    ..wasm
                },
                "--wasm-feature tail-call",
            ),
            (
                BuildOptions {
                    wasm_host: Some(WasmHost::Wasi),
                    ..wasm
                },
                "--wasm-host",
            ),
            (
                BuildOptions {
                    wasm_opt: true,
                    ..wasm
                },
                "--wasm-opt",
            ),
            (
                BuildOptions {
                    debug_info: true,
                    ..wasm
                },
                "-g",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{option}");
            assert_eq!(
                error.message,
                format!(
                    "--backend fast does not support {option} for wasm32; remove it or use --backend llvm"
                )
            );
        }
        let error = BuildOptions {
            target: Target::Wasm64,
            ..wasm
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast supports only the native target and wasm32; use --backend llvm for wasm64"
        );
        let error = BuildOptions {
            emit: Emit::Llvm,
            ..wasm
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast produces only wasm and object outputs for wasm32; use --backend llvm for --emit llvm"
        );
    }

    #[test]
    fn link_inputs_reach_the_msvc_linker_as_libpath_and_lib_names() {
        let links = LinkInputs {
            paths: vec![PathBuf::from("host.obj")],
            libraries: vec!["sqlite3".into()],
            search: vec![PathBuf::from("libs")],
            ..Default::default()
        };
        for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
            let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
            clang.args(["-###", &format!("--target={target}"), "-o", "a.exe"]);
            links.add_to(&mut clang, LinkExtras::default()).unwrap();
            // A dry run shows the linker line without needing the Windows SDK; without Clang there is nothing to check.
            let Ok(output) = clang.output() else { return };
            let log = String::from_utf8_lossy(&output.stderr);
            if !log.contains("link.exe") && !log.contains("lld-link") {
                return;
            }
            assert!(log.contains("-libpath:libs"), "{target}: {log}");
            assert!(log.contains("\"sqlite3.lib\""), "{target}: {log}");
            assert!(log.contains("host.obj"), "{target}: {log}");
        }
    }

    #[test]
    fn link_attribute_libraries_reach_the_msvc_linker() {
        let links = LinkInputs::default();
        let sys = vec!["user32".to_owned()];
        for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
            let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
            clang.args(["-###", &format!("--target={target}"), "-o", "a.exe"]);
            links
                .add_to(
                    &mut clang,
                    LinkExtras {
                        system_libraries: &sys,
                        ..Default::default()
                    },
                )
                .unwrap();
            let Ok(output) = clang.output() else { return };
            let log = String::from_utf8_lossy(&output.stderr);
            if !log.contains("link.exe") && !log.contains("lld-link") {
                return;
            }
            assert!(log.contains("\"user32.lib\""), "{target}: {log}");
        }
    }

    #[test]
    fn framework_names_follow_the_library_rule() {
        for ok in ["AppKit", "_AppIntents_AppKit", "libxml2", "CoreServices"] {
            assert_eq!(framework_name_error(ok), None, "{ok}");
        }
        for bad in [
            "",
            "AppKit.framework",
            "../AppKit",
            "/System/Library/Frameworks/AppKit.framework",
            "-framework",
            "App Kit",
        ] {
            assert!(framework_name_error(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn rpaths_are_anchored_and_comma_free() {
        for ok in [
            "@executable_path",
            "@executable_path/../Frameworks",
            "@loader_path",
            "@loader_path/lib",
            "/opt/lib",
        ] {
            assert_eq!(rpath_error(ok), None, "{ok}");
        }
        for bad in [
            "",
            "lib",
            "./lib",
            "@rpath/x",
            "@executable_pathx",
            "@loader_pathx",
            "/a,b",
            "/a\nb",
        ] {
            assert!(rpath_error(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn link_inputs_count_frameworks_toward_the_limit() {
        let mut links = LinkInputs::default();
        for i in 0..100 {
            links.libraries.push(format!("m{i}"));
            links.frameworks.push(format!("F{i}"));
        }
        for i in 0..57 {
            links.rpaths.push(format!("/opt/r{i}"));
        }
        let err = links.check_shape().unwrap_err();
        assert_eq!(err.kind, Some(DiagnosticKind::LinkInputLimit.id()));

        let dup = LinkInputs {
            frameworks: vec!["AppKit".into(), "AppKit".into()],
            ..Default::default()
        };
        let dup_err = dup.check_shape().unwrap_err();
        assert_eq!(dup_err.kind, Some(DiagnosticKind::DuplicateLinkInput.id()));
    }

    #[test]
    fn frameworks_follow_libraries_on_the_link_line() {
        // When new fields are empty, the argument sequence is identical to pre-M20.
        let legacy = LinkInputs {
            paths: vec![PathBuf::from("a.o")],
            libraries: vec!["m".into()],
            search: vec![PathBuf::from("dir")],
            ..Default::default()
        };
        let mut cmd_legacy = Command::new("clang");
        legacy
            .add_to(&mut cmd_legacy, LinkExtras::default())
            .unwrap();
        let args_legacy: Vec<String> = cmd_legacy
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args_legacy, vec!["-Ldir", "-x", "none", "a.o", "-lm"]);

        // Full Spec 5 order: -L, -F, sdk, -x none paths, -l, @link -l, -framework, @link -framework, -Wl,-rpath.
        let full = LinkInputs {
            paths: vec![PathBuf::from("host.o")],
            libraries: vec!["z".into()],
            search: vec![PathBuf::from("ulib")],
            frameworks: vec!["AppKit".into()],
            framework_search: vec![PathBuf::from("ufw")],
            rpaths: vec!["@executable_path/../Frameworks".into()],
        };
        let sys_libs = vec!["objc".to_owned()];
        let sys_fws = vec!["Foundation".to_owned()];
        let sdk = vec![
            OsString::from("-F/sdk/System/Library/Frameworks"),
            OsString::from("-L/sdk/usr/lib"),
        ];
        let mut cmd = Command::new("clang");
        full.add_to(
            &mut cmd,
            LinkExtras {
                system_libraries: &sys_libs,
                system_frameworks: &sys_fws,
                sdk: &sdk,
            },
        )
        .unwrap();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "-Lulib",
                "-Fufw",
                "-F/sdk/System/Library/Frameworks",
                "-L/sdk/usr/lib",
                "-x",
                "none",
                "host.o",
                "-lz",
                "-lobjc",
                "-framework",
                "AppKit",
                "-framework",
                "Foundation",
                "-Wl,-rpath,@executable_path/../Frameworks",
            ]
        );
    }

    #[test]
    fn libobjc_needs_the_sdk_wherever_the_link_names_it() {
        let none = LinkInputs::default();
        let objc = vec!["objc".to_owned()];
        let z = vec!["z".to_owned()];
        let app_kit = vec!["AppKit".to_owned()];
        // The driver or an `@link("objc")` adds it to the system libraries.
        assert_eq!(
            sdk_dependent_input(&none, &[], &objc),
            Some(OBJC_SDK_LIBRARY)
        );
        // `-l objc` on the command line: the system libraries no longer list it, the link still does.
        let explicit = LinkInputs {
            libraries: objc.clone(),
            ..LinkInputs::default()
        };
        assert_eq!(
            sdk_dependent_input(&explicit, &[], &[]),
            Some(OBJC_SDK_LIBRARY)
        );
        // A framework names the SDK error; another library needs no SDK.
        assert_eq!(
            sdk_dependent_input(&explicit, &app_kit, &[]),
            Some("AppKit")
        );
        assert_eq!(sdk_dependent_input(&none, &[], &z), None);
        let other = LinkInputs {
            libraries: z.clone(),
            ..LinkInputs::default()
        };
        assert_eq!(sdk_dependent_input(&other, &[], &[]), None);
    }

    #[test]
    fn bundled_launcher_adds_the_sdk_for_frameworks() {
        let macos = crate::target::Platform::new(Some(crate::target::Triple::Aarch64AppleDarwin));
        let linux = crate::target::Platform::new(Some(crate::target::Triple::X86_64LinuxGnu));
        let root = env::temp_dir().join(format!("tsuzuri-m20-sdk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sdk_dir = root.join("MacOSX.sdk");
        fs::create_dir_all(sdk_dir.join("System/Library/Frameworks")).unwrap();
        fs::create_dir_all(sdk_dir.join("usr/lib")).unwrap();

        let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let ok_src = root.join("ok_xcrun.rs");
        let ok_bin = root.join(if cfg!(windows) {
            "ok_xcrun.exe"
        } else {
            "ok_xcrun"
        });
        fs::write(
            &ok_src,
            format!(
                "fn main() {{ println!({:?}); }}\n",
                sdk_dir.to_string_lossy()
            ),
        )
        .unwrap();
        assert!(
            Command::new(&rustc)
                .arg(&ok_src)
                .arg("-o")
                .arg(&ok_bin)
                .status()
                .unwrap()
                .success()
        );

        let fail_src = root.join("fail_xcrun.rs");
        let fail_bin = root.join(if cfg!(windows) {
            "fail_xcrun.exe"
        } else {
            "fail_xcrun"
        });
        fs::write(&fail_src, "fn main() { std::process::exit(1); }\n").unwrap();
        assert!(
            Command::new(&rustc)
                .arg(&fail_src)
                .arg("-o")
                .arg(&fail_bin)
                .status()
                .unwrap()
                .success()
        );

        // Bundled `tsuzuri-clang` on Mach-O with a framework adds `-F` and `-L` from `xcrun`.
        let flags = macos_sdk_link_args_with(
            macos,
            OsStr::new("/opt/toolchain/bin/tsuzuri-clang"),
            ok_bin.as_os_str(),
            Some("AppKit"),
        )
        .unwrap();
        assert_eq!(flags.len(), 2);
        // Apple/system `clang` adds nothing (it finds its own SDK).
        assert!(
            macos_sdk_link_args_with(
                macos,
                OsStr::new("clang"),
                fail_bin.as_os_str(),
                Some("AppKit"),
            )
            .unwrap()
            .is_empty()
        );
        // Non-Mach-O target or build without frameworks adds nothing.
        assert!(
            macos_sdk_link_args_with(
                linux,
                OsStr::new("tsuzuri-clang"),
                fail_bin.as_os_str(),
                Some("AppKit"),
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            macos_sdk_link_args_with(
                macos,
                OsStr::new("tsuzuri-clang"),
                fail_bin.as_os_str(),
                None,
            )
            .unwrap()
            .is_empty()
        );
        // Failing `xcrun` reports `macos_sdk_not_found`.
        let err = macos_sdk_link_args_with(
            macos,
            OsStr::new("tsuzuri-clang"),
            fail_bin.as_os_str(),
            Some("AppKit"),
        )
        .unwrap_err();
        assert_eq!(err.code, "E2002");
        assert_eq!(err.kind, Some(DiagnosticKind::MacosSdkNotFound.id()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stack_runtime_writes_the_report_the_driver_looks_for() {
        let source = include_str!("runtime/stack.c");
        assert!(source.contains(&format!("\"{STACK_OVERFLOW_REPORT}\\n\"")));
        assert!(source.contains("tsuzuri_stack_scheduler_thread"));
        assert!(include_str!("runtime/tzroutine.c").contains("tsuzuri_stack_scheduler_thread();"));
    }

    #[test]
    fn pdb_links_write_a_named_pdb_and_embed_the_natvis_views() {
        assert_eq!(pdb_path(Path::new("out/app.exe")), Path::new("out/app.pdb"));
        assert_eq!(
            pdb_path(Path::new("out/runner")),
            Path::new("out/runner.pdb")
        );
        let temporary = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let staged = temporary.path.join("artifact.pdb");
        let arguments =
            pdb_link_args(&staged, Path::new("a, b/my app.pdb"), &temporary.path).unwrap();
        let natvis = temporary.path.join("tsuzuri.natvis");
        let expected: Vec<OsString> = [
            "-Xlinker".into(),
            format!("/PDB:{}", staged.display()),
            "-Xlinker".into(),
            "/PDBALTPATH:my app.pdb".into(),
            "-Xlinker".into(),
            format!("/NATVIS:{}", natvis.display()),
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(arguments, expected);
        assert_eq!(
            fs::read_to_string(&natvis).unwrap(),
            include_str!("runtime/tsuzuri.natvis")
        );
        // Only Windows links with the MSVC linker.
        assert!(cfg!(windows) || !msvc_linker());
        temporary.close().unwrap();
    }

    #[test]
    fn tzroutine_runtime_source_inlines_the_win32_adapter() {
        let include = "#include \"tzroutine-windows.h\"";
        assert!(include_str!("runtime/tzroutine.c").contains(include));
        // A Windows target inlines it on every host, and no other target does.
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            let source = tzroutine_runtime_source_for(platform);
            assert_eq!(source.contains(include), !platform.windows());
            assert_eq!(source.contains("TZR_WINDOWS_H"), platform.windows());
        }
    }
    #[test]
    fn tzroutine_jspi_source_inlines_the_webassembly_half() {
        // TZ09: the runtime of JSPI has its header inlined, and the native sources skip it.
        let include = "#include \"tzroutine-jspi.h\"";
        assert_eq!(
            include_str!("runtime/tzroutine.c").matches(include).count(),
            1
        );
        let source = tzroutine_jspi_source();
        assert!(!source.contains(include));
        assert!(source.contains("#ifndef TZR_JSPI_H"));
        assert!(source.contains("TZR_JSPI_IMPORT(\"spawn\")"));
        for triple in Triple::ALL {
            let native = tzroutine_runtime_source_for(Platform::new(Some(triple)));
            assert!(native.contains(include) && !native.contains("#ifndef TZR_JSPI_H"));
        }
    }
    #[test]
    fn validates_native_cpu_tuning_and_selects_architecture_flags() {
        assert_eq!(
            native_compile_args(true, "x86_64"),
            ["--target=x86_64-pc-windows-msvc"]
        );
        assert_eq!(
            native_compile_args(true, "aarch64"),
            ["--target=aarch64-pc-windows-msvc"]
        );
        assert_eq!(native_compile_args(false, "x86_64"), ["-fPIC"]);
        assert_eq!(native_compile_args(false, "aarch64"), ["-fPIC"]);
        assert_eq!(BuildOptions::default().cpu, Cpu::Generic);
        for architecture in ["x86", "x86_64"] {
            assert_eq!(native_cpu_flag(architecture).unwrap(), "-march=native");
        }
        for architecture in ["arm", "aarch64"] {
            assert_eq!(native_cpu_flag(architecture).unwrap(), "-mcpu=native");
        }
        assert!(native_cpu_flag("unknown").is_err());
        for (target, emit) in [
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm64, Emit::Wasm),
            (Target::Native, Emit::Llvm),
            (Target::Native, Emit::Header),
        ] {
            assert!(
                BuildOptions {
                    target,
                    emit,
                    cpu: Cpu::Native,
                    ..BuildOptions::default()
                }
                .validate()
                .is_err()
            );
        }
    }

    /// A target that is not the machine the compiler runs on, which never depends on the host.
    fn foreign_triple() -> Triple {
        Triple::ALL
            .into_iter()
            .find(|triple| Some(*triple) != Triple::host())
            .unwrap()
    }

    #[test]
    fn named_targets_choose_clang_arguments_and_output_names() {
        use Triple::*;
        let args = |triple| {
            compile_args(Platform::new(Some(triple)), MacosChoice::Default)
                .iter()
                .map(|argument| argument.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            args(Aarch64AppleDarwin),
            ["--target=arm64-apple-macosx12.0.0", "-fPIC"]
        );
        assert_eq!(
            args(X86_64LinuxMusl),
            ["--target=x86_64-unknown-linux-musl", "-fPIC"]
        );
        assert_eq!(
            args(Aarch64LinuxGnu),
            ["--target=aarch64-unknown-linux-gnu", "-fPIC"]
        );
        assert_eq!(
            args(X86_64WindowsMsvc),
            [
                "--target=x86_64-pc-windows-msvc",
                "-mno-incremental-linker-compatible"
            ]
        );
        assert_eq!(
            args(Aarch64WindowsGnu),
            ["--target=aarch64-w64-windows-gnu"]
        );
        // Without a target the arguments are the machine's own, with default 12.0 on macOS (M17 D1).
        let host_macos = if Platform::HOST.mach_o() {
            MacosChoice::Default
        } else {
            MacosChoice::None
        };
        let mut expected_host: Vec<OsString> =
            native_compile_args(cfg!(windows), env::consts::ARCH)
                .iter()
                .map(OsString::from)
                .collect();
        if Platform::HOST.mach_o() {
            expected_host.push("-mmacosx-version-min=12.0".into());
        }
        assert_eq!(compile_args(Platform::HOST, host_macos), expected_host);
        if Platform::HOST.mach_o() {
            assert_eq!(
                target_args(Platform::HOST, host_macos),
                [OsString::from("-mmacosx-version-min=12.0")]
            );
        } else {
            assert!(target_args(Platform::HOST, host_macos).is_empty());
        }
        assert!(link_args(Platform::HOST).is_empty());
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            // Every named run starts with its Clang target, and only a Windows target has no -fPIC.
            assert_eq!(
                target_args(platform, MacosChoice::Default),
                [OsString::from(format!(
                    "--target={}",
                    triple.clang_target()
                ))]
            );
            assert_eq!(
                args(triple)[0],
                target_args(platform, MacosChoice::Default)[0]
                    .to_str()
                    .unwrap()
            );
            assert_eq!(
                args(triple).contains(&"-fPIC".to_owned()),
                !platform.windows()
            );
            // LLD links what the machine's own linker cannot: everything but Apple targets from macOS.
            let expected = platform.cross() && !(platform.mach_o() && cfg!(target_os = "macos"));
            assert_eq!(
                link_args(platform).is_empty(),
                !expected,
                "{}",
                triple.name()
            );
        }
        for (triple, executable, object, shared) in [
            (Aarch64AppleDarwin, "app", "app.o", "app.dylib"),
            (X86_64LinuxGnu, "app", "app.o", "app.so"),
            (Aarch64LinuxMusl, "app", "app.o", "app.so"),
            (X86_64WindowsMsvc, "app.exe", "app.obj", "app.dll"),
            (Aarch64WindowsGnu, "app.exe", "app.obj", "app.dll"),
        ] {
            let path = |emit| {
                BuildOptions {
                    emit,
                    triple: Some(triple),
                    ..BuildOptions::default()
                }
                .output_path(Path::new("app.tz"))
                .to_str()
                .unwrap()
                .to_owned()
            };
            assert_eq!(path(Emit::Executable), executable, "{}", triple.name());
            assert_eq!(path(Emit::Object), object, "{}", triple.name());
            assert_eq!(path(Emit::Shared), shared, "{}", triple.name());
            assert_eq!(path(Emit::Llvm), "app.ll");
        }
    }

    #[test]
    fn the_sysroot_reaches_the_runs_that_read_the_targets_libraries() {
        use Triple::*;
        let sysroot = || Some(OsString::from("/sdk"));
        let args = |triple: Triple, sysroot: Option<OsString>| {
            sdk_args_for(Platform::new(Some(triple)), sysroot)
                .map(|arguments| {
                    arguments
                        .iter()
                        .map(|argument| argument.to_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.into_data().message)
        };
        assert_eq!(args(X86_64LinuxGnu, None), Ok(vec![]));
        assert_eq!(
            args(X86_64LinuxGnu, sysroot()),
            Ok(vec!["--sysroot=/sdk".to_owned()])
        );
        assert_eq!(
            args(Aarch64WindowsGnu, sysroot()),
            Ok(vec!["--sysroot=/sdk".to_owned()])
        );
        // Apple's Clang takes the SDK as -isysroot, and goes on with the macOS one if it is missing.
        assert_eq!(
            args(Aarch64AppleDarwin, None),
            Ok(vec!["-Werror=incompatible-sysroot".to_owned()])
        );
        assert_eq!(
            args(Aarch64AppleDarwin, sysroot()),
            Ok(vec![
                "-Werror=incompatible-sysroot".to_owned(),
                "-isysroot".to_owned(),
                "/sdk".to_owned()
            ])
        );
        // The targets that read no sysroot say so instead of ignoring it.
        for triple in [X86_64WindowsMsvc, Aarch64WindowsMsvc] {
            let error = args(triple, sysroot()).unwrap_err();
            assert!(
                error.starts_with(&format!(
                    "TSUZURI_SYSROOT does not apply to {}",
                    triple.name()
                )),
                "{error}"
            );
            assert_eq!(args(triple, None), Ok(vec![]));
        }
        // The machine's own target, and WebAssembly, never read it.
        assert_eq!(
            sdk_args_for(Platform::HOST, sysroot()).map_err(|error| error.into_data().message),
            Ok(vec![])
        );
    }

    #[test]
    fn lld_is_refused_with_size_levels_for_mach_o_targets_only() {
        let lld = Some(OsStr::new("lld"));
        for platform in Triple::ALL
            .into_iter()
            .map(|triple| Platform::new(Some(triple)))
            .chain([Platform::HOST])
        {
            for level in [OptLevel::Os, OptLevel::Oz] {
                let result = check_linker_with_optimization(platform, lld, level);
                if platform.mach_o() {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "E2000");
                    assert!(error.message.contains(level.flag()));
                } else {
                    assert!(result.is_ok());
                }
                // Unset, `default` and the other levels are never refused.
                assert!(check_linker_with_optimization(platform, None, level).is_ok());
                assert!(
                    check_linker_with_optimization(platform, Some(OsStr::new("default")), level)
                        .is_ok()
                );
            }
            for level in [OptLevel::O0, OptLevel::O1, OptLevel::O2, OptLevel::O3] {
                assert!(check_linker_with_optimization(platform, lld, level).is_ok());
            }
        }
    }

    #[test]
    fn the_linker_choice_adds_lld_to_the_final_link_and_rejects_other_values() {
        let lld = OsString::from("-fuse-ld=lld");
        let choose = |platform, value: &str| final_link_args_for(platform, Some(OsStr::new(value)));
        for platform in Triple::ALL
            .into_iter()
            .map(|triple| Platform::new(Some(triple)))
            .chain([Platform::HOST])
        {
            // Unset, empty and `default` are the arguments that a link had before the variable existed.
            let default = final_link_args_for(platform, None).unwrap();
            assert_eq!(default, link_args(platform));
            assert_eq!(choose(platform, "").unwrap(), default);
            assert_eq!(choose(platform, "default").unwrap(), default);
            if platform.windows() {
                let error = choose(platform, "lld").unwrap_err();
                assert_eq!(error.code, "E2000");
                assert!(error.message.contains("not supported for Windows"));
            } else {
                // One flag, even where the machine's own linker could not write the target anyway.
                let chosen = choose(platform, "lld").unwrap();
                assert_eq!(
                    chosen.iter().filter(|argument| **argument == lld).count(),
                    1
                );
                assert!(default.iter().all(|argument| chosen.contains(argument)));
            }
            for bad in ["gold", "LLD", "lld ", "mold"] {
                let error = choose(platform, bad).unwrap_err();
                assert_eq!(error.code, "E2000");
                assert!(
                    error.message.contains("must be 'default' or 'lld'"),
                    "{bad}"
                );
            }
        }
    }

    #[test]
    fn a_runtime_object_that_is_staged_already_is_not_renamed_onto_itself() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        // The unit `wasi` compiles to `wasi.o`, where the WASI runtime is staged. A rename of that path onto
        // itself would fail here (the file is not there), so passing means it is skipped.
        let wasi = directory.path.join("wasi.o");
        stage_runtime_object(&wasi, &wasi, "stage WASI runtime").unwrap();
        assert!(!wasi.exists());
        // A unit with a name of its own is moved to the staging name.
        let cached = directory.path.join("native-c.o");
        let staged = directory.path.join("runtime.o");
        fs::write(&cached, b"object").unwrap();
        stage_runtime_object(&cached, &staged, "stage native runtime").unwrap();
        assert!(!cached.exists());
        assert_eq!(fs::read(&staged).unwrap(), b"object");
        // What it could not move is reported against the staged file.
        let error = stage_runtime_object(&cached, &staged, "stage native runtime").unwrap_err();
        assert!(
            error.message.contains("stage native runtime"),
            "{}",
            error.message
        );
    }

    #[test]
    fn cross_hints_name_what_the_target_needs() {
        let host = cross_hint(Platform::HOST, "install Clang");
        assert_eq!(host, "install Clang");
        let foreign = Platform::new(Some(foreign_triple()));
        let hint = cross_hint(foreign, "install Clang");
        let linker = if link_args(foreign).is_empty() {
            " and"
        } else {
            ", LLD, and"
        };
        assert!(
            hint.starts_with(&format!(
                "cross-compiling to {} needs a Clang with the {} backend{linker} ",
                foreign.triple().unwrap().name(),
                foreign.triple().unwrap().arch_name()
            )),
            "{hint}"
        );
        assert!(hint.ends_with("; install Clang"));
        // A macOS target asks for its SDK, and an MSVC one for INCLUDE and LIB, unless it is the host's own.
        assert!(
            cross_hint(Platform::new(Some(Triple::Aarch64AppleDarwin)), "x")
                .contains("set TSUZURI_SYSROOT to it")
                || Triple::host() == Some(Triple::Aarch64AppleDarwin)
        );
        assert!(
            cross_hint(Platform::new(Some(Triple::Aarch64WindowsMsvc)), "x").contains("INCLUDE")
                || Triple::host() == Some(Triple::Aarch64WindowsMsvc)
        );
        // The bundled toolchain is advised only for the targets it has a C library for, and LLD only
        // where Clang is told to link with it (Apple's linker writes Mach-O on a Mac).
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            if !platform.cross() || triple.is_msvc() || platform.mach_o() {
                continue;
            }
            let hint = cross_hint(platform, "x");
            assert!(hint.contains("use the bundled toolchain"), "{hint}");
            assert!(hint.contains(", LLD, and"), "{hint}");
        }
        let apple = Platform::new(Some(Triple::Aarch64AppleDarwin));
        assert_eq!(
            cross_hint(apple, "x").contains("LLD"),
            apple.cross() && !cfg!(target_os = "macos")
        );
    }

    #[test]
    fn codeview_follows_the_target_not_the_machine() {
        let msvc = Platform::new(Some(Triple::X86_64WindowsMsvc));
        for clang in ["clang", "/usr/bin/clang-21", "C:\\llvm\\bin\\clang.exe"] {
            assert!(codeview_for(msvc, OsStr::new(clang)), "{clang}");
        }
        for launcher in ["/opt/tsuzuri/bin/tsuzuri-clang", "tsuzuri-clang.exe"] {
            assert!(!codeview_for(msvc, OsStr::new(launcher)), "{launcher}");
        }
        for triple in [Triple::X86_64WindowsGnu, Triple::X86_64LinuxGnu] {
            assert!(!codeview_for(
                Platform::new(Some(triple)),
                OsStr::new("clang")
            ));
        }
        // Without a named target the machine decides, as the MSVC linker check did.
        assert_eq!(
            codeview_for(Platform::HOST, OsStr::new("clang")),
            cfg!(windows)
        );
    }

    #[test]
    fn cross_rejects_cpu_native_wgsl_and_unreachable_combinations() {
        let foreign = foreign_triple();
        let options = |emit, triple| BuildOptions {
            emit,
            triple: Some(triple),
            ..BuildOptions::default()
        };
        let error = BuildOptions {
            cpu: Cpu::Native,
            ..options(Emit::Executable, foreign)
        }
        .validate()
        .unwrap_err()
        .into_data();
        assert_eq!(
            (error.code, error.message),
            (
                "E2000",
                format!(
                    "'--cpu native' requires the host target; use '--cpu generic' when cross-compiling to {}",
                    foreign.name()
                )
            )
        );
        // The named machine itself may tune for its own CPU.
        if let Some(host) = Triple::host() {
            BuildOptions {
                cpu: Cpu::Native,
                ..options(Emit::Object, host)
            }
            .validate()
            .unwrap_or_else(|error| {
                // Only an architecture without a tuning flag may refuse, and then for that reason.
                assert!(
                    error.message.contains("is not supported on"),
                    "{}",
                    error.message
                );
            });
        }
        for emit in [Emit::Wgsl, Emit::Spirv] {
            assert_eq!(options(emit, foreign).validate().unwrap_err().code, "E2000");
        }
        // WebAssembly output has no named native target.
        let error = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            triple: Some(foreign),
            ..BuildOptions::default()
        }
        .validate()
        .unwrap_err();
        assert!(
            error.message.contains("names a native target"),
            "{}",
            error.message
        );
        assert!(options(Emit::Wasm, foreign).validate().is_err());
        // Debug information needs the tool of its own kind of host: dsymutil, or the MSVC linker.
        let debug = |triple| BuildOptions {
            debug_info: true,
            ..options(Emit::Executable, triple)
        };
        assert_eq!(
            debug(Triple::Aarch64AppleDarwin).validate().is_err(),
            !cfg!(target_os = "macos")
        );
        assert_eq!(
            debug(Triple::Aarch64WindowsMsvc).validate().is_err(),
            !cfg!(windows)
        );
        for triple in [Triple::X86_64LinuxMusl, Triple::X86_64WindowsGnu] {
            debug(triple).validate().unwrap();
        }
    }

    #[test]
    fn f16_path_follows_target_cpu_and_host_features() {
        use llvm::F16Path::{Conversions, Hardware, Soft};
        let none = CpuFeatures::default();
        let f16c = CpuFeatures { f16c: true, ..none };
        let sapphire = CpuFeatures {
            f16c: true,
            avx512fp16: true,
            ..none
        };
        let fp16 = CpuFeatures { fp16: true, ..none };
        let every_host = [none, f16c, sapphire, fp16];
        let path = |wasm, os, arch, cpu, host| f16_path_with(true, wasm, os, arch, cpu, host);
        // WASM computes f16 in the runtime whatever the CPU features say: there are no `half`
        // instructions, and LLVM would call `__extendhfsf2` and `__truncsfhf2`.
        for host in every_host {
            for cpu in [Cpu::Generic, Cpu::Native] {
                for arch in ["aarch64", "x86_64", "riscv64"] {
                    assert_eq!(path(true, "linux", arch, cpu, host), Soft, "{arch}");
                }
            }
        }
        // AArch64 lowers `half` with base instructions where it has no FEAT_FP16 arithmetic.
        for os in ["macos", "linux", "windows", "freebsd"] {
            for host in every_host {
                for cpu in [Cpu::Generic, Cpu::Native] {
                    assert_eq!(path(false, os, "aarch64", cpu, host), Hardware, "{os}");
                }
            }
        }
        // Narrowed, an AArch64 build needs a guarantee: macOS, or a native build that reports it.
        let narrowed = |os, cpu, host| f16_path_with(false, false, os, "aarch64", cpu, host);
        assert_eq!(narrowed("macos", Cpu::Generic, none), Hardware);
        assert_eq!(narrowed("macos", Cpu::Native, none), Hardware);
        assert_eq!(narrowed("linux", Cpu::Generic, fp16), Soft);
        assert_eq!(narrowed("windows", Cpu::Generic, none), Soft);
        assert_eq!(narrowed("linux", Cpu::Native, none), Soft);
        assert_eq!(narrowed("linux", Cpu::Native, fp16), Hardware);
        assert_eq!(narrowed("windows", Cpu::Native, fp16), Hardware);
        // x86-64: F16C is not in the baseline, so only a native build, whose CPU the host
        // detected, can use it; and a CPU with AVX512-FP16 has the arithmetic too.
        for os in ["macos", "linux", "windows"] {
            for host in every_host {
                assert_eq!(path(false, os, "x86_64", Cpu::Generic, host), Soft, "{os}");
            }
            assert_eq!(path(false, os, "x86_64", Cpu::Native, none), Soft, "{os}");
            assert_eq!(path(false, os, "x86_64", Cpu::Native, fp16), Soft, "{os}");
            assert_eq!(
                path(false, os, "x86_64", Cpu::Native, f16c),
                Conversions,
                "{os}"
            );
            assert_eq!(
                path(false, os, "x86_64", Cpu::Native, sapphire),
                Hardware,
                "{os}"
            );
        }
        // Other targets have no lowering that was inspected: the runtime, always.
        for arch in ["x86", "arm", "riscv64", "powerpc64", "s390x", "loongarch64"] {
            for host in every_host {
                for cpu in [Cpu::Generic, Cpu::Native] {
                    assert_eq!(path(false, "linux", arch, cpu, host), Soft, "{arch}");
                }
            }
        }
        // The entry point applies the setting of `AARCH64_HALF_WITHOUT_FP16`, and the entry
        // point for the host reads the host.
        assert_eq!(
            f16_path(false, "linux", "aarch64", Cpu::Generic, none),
            f16_path_with(
                AARCH64_HALF_WITHOUT_FP16,
                false,
                "linux",
                "aarch64",
                Cpu::Generic,
                none
            )
        );
        for target in [Target::Wasm32, Target::Wasm64] {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(platform_f16_path(Platform::HOST, target, cpu), Soft);
            }
        }
        if cfg!(target_arch = "x86_64") {
            assert_eq!(
                platform_f16_path(Platform::HOST, Target::Native, Cpu::Generic),
                Soft
            );
        }
        if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(
                    platform_f16_path(Platform::HOST, Target::Native, cpu),
                    Hardware
                );
            }
        }
    }

    #[test]
    fn the_fast_backend_computes_f16_in_the_runtime_whatever_the_machine_can_do() {
        use llvm::F16Path::Soft;
        // The IR that the fast backend translates has no `half`, on a machine with hardware half too.
        for target in [Target::Native, Target::Wasm32, Target::Wasm64] {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(
                    f16_path_for(Backend::Fast, Platform::HOST, target, cpu),
                    Soft,
                    "{target:?} {cpu:?}"
                );
                assert_eq!(
                    f16_path_for(Backend::Llvm, Platform::HOST, target, cpu),
                    platform_f16_path(Platform::HOST, target, cpu),
                    "{target:?} {cpu:?}"
                );
            }
        }
    }

    #[test]
    fn detected_cpu_features_are_consistent() {
        let features = CpuFeatures::detect();
        // AVX512-FP16 CPUs have F16C, and only the host's own architecture reports anything.
        assert!(!features.avx512fp16 || features.f16c);
        if cfg!(not(target_arch = "x86_64")) {
            assert!(!features.f16c && !features.avx512fp16);
        }
        if cfg!(not(target_arch = "aarch64")) {
            assert!(!features.fp16);
        }
        // Every Apple Silicon CPU has FEAT_FP16, and every AArch64 Windows and Linux CPU that
        // has it says so.
        if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
            assert!(features.fp16);
        }
    }

    #[test]
    fn f16_cpu_flags_name_the_instructions_of_the_path() {
        use llvm::F16Path::{Conversions, Hardware, Soft};
        assert_eq!(f16_cpu_flags("x86_64", Soft), &[] as &[&str]);
        assert_eq!(f16_cpu_flags("x86_64", Conversions), ["-mf16c"]);
        assert_eq!(
            f16_cpu_flags("x86_64", Hardware),
            ["-mavx512fp16", "-mf16c"]
        );
        // AArch64 needs no flag: `half` lowers to base instructions without FEAT_FP16.
        for path in [Soft, Conversions, Hardware] {
            assert_eq!(f16_cpu_flags("aarch64", path), &[] as &[&str]);
        }
        // The Clang options of the IR of a native build: the CPU first, then the instructions.
        assert_eq!(
            native_ir_cpu_args("x86_64", Conversions, false).unwrap(),
            ["-march=native", "-mf16c"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Conversions, true).unwrap(),
            ["-march=native", "-mf16c", "-mfma"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Hardware, true).unwrap(),
            ["-march=native", "-mavx512fp16", "-mf16c", "-mfma"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Soft, false).unwrap(),
            ["-march=native"]
        );
        assert_eq!(
            native_ir_cpu_args("aarch64", Hardware, true).unwrap(),
            ["-mcpu=native"]
        );
        assert!(native_ir_cpu_args("riscv64", Soft, false).is_err());
        assert!(!fma_with(
            false,
            "x86_64",
            Cpu::Generic,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(fma_with(
            false,
            "x86_64",
            Cpu::Native,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(!fma_with(
            false,
            "x86_64",
            Cpu::Native,
            CpuFeatures::default()
        ));
        assert!(!fma_with(
            true,
            "x86_64",
            Cpu::Native,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(fma_with(
            false,
            "aarch64",
            Cpu::Generic,
            CpuFeatures::default()
        ));
        // Every path that a `--cpu native` build can pick on x86-64 has the flags it needs.
        for host in [
            CpuFeatures::default(),
            CpuFeatures {
                f16c: true,
                ..CpuFeatures::default()
            },
            CpuFeatures {
                f16c: true,
                avx512fp16: true,
                ..CpuFeatures::default()
            },
        ] {
            let path = f16_path(false, "linux", "x86_64", Cpu::Native, host);
            let flags = f16_cpu_flags("x86_64", path);
            assert_eq!(flags.contains(&"-mf16c"), path != Soft);
            assert_eq!(flags.contains(&"-mavx512fp16"), path == Hardware);
        }
    }

    #[test]
    fn loads_sorted_sibling_modules_and_selects_main_for_directories() {
        let (directory, project) = project(
            &[
                ("Zebra.tz", "fn value() -> i64 { 2 }"),
                ("Main.tz", "Alpha.value() + Zebra.value()"),
                ("Alpha.tz", "fn value() -> i64 { 40 }"),
                ("ignored.txt", "not a Tsuzuri module"),
                ("ignored.tsz", "not a Tsuzuri module"),
            ],
            "",
        );
        fs::create_dir(directory.path.join(".hidden")).unwrap();
        fs::write(directory.path.join(".hidden/Hidden.tz"), "invalid").unwrap();
        assert_eq!(project.input(), directory.path.join("Main.tz"));
        assert_eq!(
            project
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::User)
                .map(|source| source.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Main", "Zebra"]
        );
        // The embedded standard library follows the user sources, so user
        // source indices and the root are unchanged.
        assert_eq!(project.root, 1);
        let std: Vec<_> = project
            .sources
            .iter()
            .skip_while(|source| source.origin == ModuleOrigin::User)
            .collect();
        // The sources name no opt-in std module, so only the others are loaded (D-40).
        assert_eq!(
            std.len(),
            crate::stdlib::SOURCES.len() - crate::stdlib::OPT_IN.len()
        );
        assert_eq!(std.len(), crate::stdlib::sources_for(["42"]).len());
        assert!(
            std.iter()
                .all(|source| source.origin == ModuleOrigin::Std && source.path.starts_with("std"))
        );
        // The public loader with open buffers loads every std module.
        let edited = Project::load_with_overlays(&directory.path, &Default::default()).unwrap();
        assert_eq!(
            edited
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::Std)
                .count(),
            crate::stdlib::SOURCES.len()
        );
        let first = llvm::emit(&project.analyze().unwrap(), Entry::Console).unwrap();
        let reloaded = Project::load(&directory.path.join("Main.tz")).unwrap();
        assert_eq!(
            first,
            llvm::emit(&reloaded.analyze().unwrap(), Entry::Console).unwrap()
        );
        let wrong_case = Project::load(&directory.path.join("MAIN.tz")).unwrap_err();
        assert!(matches!(wrong_case.diagnostic.code, "E2001" | "E1011"));
        let library = Project::load(&directory.path.join("Alpha.tz")).unwrap();
        assert_eq!(
            build(
                &library.analyze().unwrap(),
                &library,
                &directory.path.join("not-main"),
                BuildOptions::default(),
            )
            .unwrap_err()
            .code,
            "E2004"
        );
        directory.close().unwrap();
    }

    #[test]
    fn loads_all_source_kinds_and_rejects_old_extensions_and_colliding_stems() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Identity { return 42 }"),
                (
                    "Identity.tc",
                    "def Return :: own 'a -> 'a\nfn Return value = value",
                ),
                (
                    "Classes.tt",
                    "class Score<'a> { def score :: 'a -> i64 }\nclass Size<'a> { def size :: 'a -> i64 }",
                ),
                ("Ignored.tzr", "not a supported source"),
            ],
            "",
        );
        assert_eq!(
            project
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::User)
                .map(|source| source.name.as_str())
                .collect::<Vec<_>>(),
            ["Classes", "Identity", "Main"]
        );
        let ir = llvm::emit(&project.analyze().unwrap(), Entry::Console).unwrap();
        assert!(ir.contains("@tz.fn.Identity.Return"));
        for name in ["Classes.tt", "Identity.tc"] {
            let library = Project::load(&directory.path.join(name)).unwrap();
            let module = library.analyze().unwrap();
            assert_eq!(ir, llvm::emit(&module, Entry::Console).unwrap());
            for extension in ["tz", "tt", "tc"] {
                let output = directory.path.join(format!("Output.{extension}"));
                let options = BuildOptions {
                    emit: Emit::Llvm,
                    ..BuildOptions::default()
                };
                assert_eq!(
                    build(&module, &library, &output, options).unwrap_err().code,
                    "E2003"
                );
                assert!(!output.exists());
            }
            assert_eq!(
                build(
                    &module,
                    &library,
                    &directory.path.join("not-main"),
                    BuildOptions::default(),
                )
                .unwrap_err()
                .code,
                "E2004"
            );
        }
        let old = Project::load(&directory.path.join("Ignored.tzr")).unwrap_err();
        assert_eq!(old.diagnostic.code, "E2000");
        assert!(old.diagnostic.message.contains("rename"));
        fs::write(directory.path.join("Identity.tz"), "").unwrap();
        let collision = Project::load(&directory.path)
            .unwrap()
            .analyze()
            .unwrap_err();
        assert_eq!(collision.code, "E1011");
        directory.close().unwrap();
    }

    #[test]
    fn reports_errors_in_type_class_and_computation_files() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Identity { return 42 }"),
                (
                    "Identity.tc",
                    "def Return :: i64 -> i64\nfn Return value = false",
                ),
            ],
            "",
        );
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Identity.tc")
        );
        fs::write(
            directory.path.join("Identity.tc"),
            "def Return :: i64 -> i64\nfn Return value = value",
        )
        .unwrap();
        fs::write(
            directory.path.join("Classes.tt"),
            "class Wrong<'a> { def value :: 'b -> 'b }",
        )
        .unwrap();
        let project = Project::load(&directory.path).unwrap();
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1016");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Classes.tt")
        );
        directory.close().unwrap();
    }

    #[test]
    fn reports_the_source_file_for_module_errors() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Other.value()"),
                ("Other.tz", "// other module\nfn value() -> i64 { false }"),
            ],
            "Main.tz",
        );
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Other.tz")
        );
        fs::write(directory.path.join("Other.tz"), [0xff]).unwrap();
        let error = Project::load(&directory.path).unwrap_err();
        assert_eq!(error.diagnostic.code, "E2001");
        assert_eq!(error.path, directory.path.join("Other.tz"));
        fs::remove_file(directory.path.join("Main.tz")).unwrap();
        let error = Project::load(&directory.path).unwrap_err();
        assert_eq!(error.path, directory.path.join("Main.tz"));
        directory.close().unwrap();
        assert!(
            BuildOptions {
                target: Target::Wasm32,
                ..BuildOptions::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn reports_std_errors_at_their_virtual_path() {
        let (directory, mut project) = project(&[("Main.tz", "0")], "Main.tz");
        project.sources.push(SourceFile {
            path: PathBuf::from("std/Broken.tz"),
            relative_path: PathBuf::from("std/Broken.tz"),
            name: "Broken".to_owned(),
            text: "def broken :: i64\nfn broken = false".to_owned(),
            origin: ModuleOrigin::Std,
            package: None,
            namespace: String::new(),
            edition: Edition::LATEST,
        });
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(project.source_for(&error).path, Path::new("std/Broken.tz"));
        assert_eq!(project.input(), directory.path.join("Main.tz"));
        directory.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_hardlinks_and_symlinks() {
        use std::os::unix::fs::symlink;
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let input = directory.path.join("Source.tz");
        let output = directory.path.join("alias.ll");
        let link = directory.path.join("symlink.ll");
        fs::write(&input, "source").unwrap();
        fs::hard_link(&input, &output).unwrap();
        symlink(&input, &link).unwrap();
        assert!(protect_source(&input, &output).is_err());
        assert!(protect_source(&input, &link).is_err());
        directory.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn protects_every_module_from_output_aliases() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Other.value()"),
                ("Other.tz", "fn value() -> i64 { 42 }"),
                ("Traits.tt", "class Score<'a> { def score :: 'a -> i64 }"),
                (
                    "Builder.tc",
                    "def Return :: 'a -> 'a\nfn Return value = value",
                ),
            ],
            "Main.tz",
        );
        let module = project.analyze().unwrap();
        let other = directory.path.join("Other.tz");
        let options = BuildOptions {
            emit: Emit::Llvm,
            ..BuildOptions::default()
        };
        for name in ["Other.tz", "Traits.tt", "Builder.tc"] {
            let input = directory.path.join(name);
            let alias = directory.path.join(format!("{name}.ll"));
            fs::hard_link(&input, &alias).unwrap();
            for output in [&input, &alias] {
                assert_eq!(
                    build(&module, &project, output, options).unwrap_err().code,
                    "E2003"
                );
            }
        }
        assert_eq!(
            fs::read_to_string(other).unwrap(),
            "fn value() -> i64 { 42 }"
        );
        directory.close().unwrap();
    }
}
