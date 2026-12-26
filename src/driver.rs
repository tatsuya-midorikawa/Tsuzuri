use std::borrow::Cow;
use std::collections::BTreeSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::check::contracts::ContractMode;
use crate::check::{CheckedModule, ModuleOrigin};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::llvm::{self, Entry};
use crate::syntax::{Edition, MAX_SOURCE_BYTES, SourceKind};
use crate::target::{ForeignRunner, PlatformScope};
pub use crate::target::{Platform, TargetProfile, Triple};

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
pub use bindgen_driver::{HeaderWarning, bindgen, bindgen_objc, bindgen_winmd};

#[path = "profile.rs"]
mod profile;
pub use profile::{BoltProfile, Profile};

/// The target attributes and the checks of `--emit bitcode` (PR08).
pub mod lto;

/// Native executables built from codegen units (PB07 / PB09 / PB12).
pub(crate) mod units;

/// Reachability pruning of unreferenced internal/private definitions in textual LLVM IR (PB43).
pub(crate) mod prune;

/// macOS debug executables whose DWARF stays in the cached objects of their units (`--debug-map`, PB23).
mod debug_map;

/// The environment variable that chooses between one module and codegen units for a native `-O0` executable (PB07).
pub(crate) const CODEGEN_UNITS_VARIABLE: &str = "TSUZURI_CODEGEN_UNITS";
/// F16: the Clang flag for the program's IR that drops "loop not unrolled". LLVM reports an unroll hint that it does
/// not honor, and whether it honors one depends on what it inlines into the loop, which the emitter cannot know.
pub(crate) const UNROLL_REPORT_OFF: &str = "-Wno-pass-failed";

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

    /// PB17 Phase 2: whether all link inputs are explicit regular files whose contents can be hashed
    /// directly into `build_key` and `input_build_key` without dynamic directory searches.
    pub fn is_cacheable(&self) -> bool {
        self.libraries.is_empty()
            && self.search.is_empty()
            && self.frameworks.is_empty()
            && self.framework_search.is_empty()
            && self.rpaths.is_empty()
            && self
                .paths
                .iter()
                .all(|path| fs::metadata(path).is_ok_and(|meta| meta.is_file()))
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

    fn absolutize(&self) -> Self {
        let resolve_one = |p: &Path| {
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                env::current_dir().map_or_else(|_| p.to_path_buf(), |cwd| cwd.join(p))
            }
        };
        Self {
            paths: self.paths.iter().map(|p| resolve_one(p)).collect(),
            libraries: self.libraries.clone(),
            search: self.search.iter().map(|p| resolve_one(p)).collect(),
            frameworks: self.frameworks.clone(),
            framework_search: self
                .framework_search
                .iter()
                .map(|p| resolve_one(p))
                .collect(),
            rpaths: self.rpaths.clone(),
        }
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

/// PM17 / PM22: whether this build is a standalone single-threaded native executable without
/// external or attribute link inputs, concurrent/domain runtimes, or host callbacks. Shared by
/// `single_thread_small_heap_in_place` (which additionally requires `Allocator::Small`) and
/// `single_thread_public_allocator_in_place`.
fn single_thread_standalone_executable(
    options: &BuildOptions,
    module: &CheckedModule,
    syms: &crate::runtime_cache::RuntimeSymbols,
    links: &LinkInputs,
) -> bool {
    options.target == Target::Native
        && options.emit == Emit::Executable
        && links.is_empty()
        && system_libraries_from_symbols(module, syms, links).is_empty()
        && system_frameworks_from_symbols(module, syms, links).is_empty()
        && !syms.prefix("tsuzuri_tz_")
        && !syms.prefix("tsuzuri_parallel_")
        && !syms.prefix("tsuzuri_domain_")
        && !syms.prefix("tsuzuri_channel_")
        && !syms.prefix("tsuzuri_mainthread_")
        && !syms.prefix("tsuzuri_gpu_")
        && !syms.prefix("tz.callback.")
        && !syms.prefix("tz.com.")
        && !syms.contains("tz.objc.register_classes")
        && !syms.prefix("OBJC_CLASS_$_")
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
    let output_real = fs::canonicalize(output).ok();
    for relative in project
        .windows
        .manifest
        .iter()
        .chain(project.windows.icon.iter())
        .chain(project.windows.resources.iter())
    {
        let input = root.join(relative);
        let same = (output_real.is_some() && fs::canonicalize(&input).ok() == output_real)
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
    if links.paths.is_empty() {
        return Ok(());
    }
    let Ok(metadata) = fs::symlink_metadata(output) else {
        return Ok(());
    };
    let output_real = fs::canonicalize(output).ok();
    for input in &links.paths {
        let same = (output_real.is_some() && fs::canonicalize(input).ok() == output_real)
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

pub use crate::target::Target;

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
    /// `--emit tzlib` (E28): the package as one `.tzlib` file of its manifest and sources, for any
    /// target. [`build_tzlib`] writes it once the package has passed analysis, so `build_complete`
    /// never sees this kind.
    Tzlib,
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

/// Link-time / multi-unit optimization mode for `-O1`..`-O3`, `-Os`, and `-Oz` builds (PB13).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LtoMode {
    /// Whole-program single LLVM module compilation (default).
    #[default]
    Full,
    /// Deterministic coarse codegen-unit splitting into summary bitcode + parallel ThinLTO + `<cache>/thinlto/`.
    Thin,
}

impl LtoMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Thin => "thin",
        }
    }
}

#[derive(Clone, Copy)]
pub struct BuildOptions {
    pub target: Target,
    pub emit: Emit,
    pub optimization: OptLevel,
    /// `--backend`: part of the build cache key through the `Debug` text of the options.
    pub backend: Backend,
    /// PB42: whether `--backend` was explicitly chosen (when `false` at `-O0`, eligible builds try
    /// the in-process fast backend automatically and fall back to LLVM on unsupported IR).
    pub backend_explicit: bool,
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
    /// `--allocator`: the heap runtime (F13, PM15).
    pub allocator: llvm::Allocator,
    /// PM15: whether `--allocator` was explicitly passed (suppresses automatic `Allocator::Small`
    /// selection on standalone native executables when `--allocator system` is requested).
    pub allocator_explicit: bool,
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
    /// `--lto full|thin` (PB13): omitted from `Debug` when `Full` so existing cache keys do not change.
    pub lto: LtoMode,
    /// PB43: whether `--lto` was explicitly chosen (when `false` at `-O2`/`-O3`, eligible builds
    /// with pruned IR `>= 192 KiB` and ThinLTO-capable linkers select `LtoMode::Thin` automatically).
    pub lto_explicit: bool,
    /// `--debug-map` (PB23): a macOS `-g` executable leaves its DWARF in the objects of its codegen units, which
    /// the build cache keeps, and gets no `<output>.dwarf`. Omitted from `Debug` when unset, like `lto`.
    pub debug_map: bool,
    /// `--emit-relocs` (PR19 Phase 2): pass `-Wl,--emit-relocs` when linking a Linux ELF native
    /// executable so post-link optimizers (`llvm-bolt` / `perf2bolt`) can rewrite it. Omitted from
    /// `Debug` when unset so existing cache keys stay unchanged.
    pub emit_relocs: bool,
}

impl std::fmt::Debug for BuildOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = formatter.debug_struct("BuildOptions");
        s.field("target", &self.target)
            .field("emit", &self.emit)
            .field("optimization", &self.optimization)
            .field("backend", &self.backend)
            .field("cpu", &self.cpu)
            .field("debug_output", &self.debug_output)
            .field("trap_info", &self.trap_info)
            .field("debug_info", &self.debug_info)
            .field("wasm_simd", &self.wasm_simd)
            .field("wasm_threads", &self.wasm_threads)
            .field("wasm_jspi", &self.wasm_jspi)
            .field("wasm_webgpu", &self.wasm_webgpu)
            .field("wasm_net", &self.wasm_net)
            .field("wasm_tail_call", &self.wasm_tail_call)
            .field("wasm_host", &self.wasm_host)
            .field("wasm_max_memory", &self.wasm_max_memory)
            .field("wasm_stack_size", &self.wasm_stack_size)
            .field("cache", &self.cache)
            .field("trap_return", &self.trap_return)
            .field("allocator", &self.allocator)
            .field("freestanding", &self.freestanding)
            .field("strip", &self.strip)
            .field("wasm_opt", &self.wasm_opt)
            .field("triple", &self.triple)
            .field("overflow_report", &self.overflow_report)
            .field("subsystem", &self.subsystem)
            .field("cet_compat", &self.cet_compat)
            .field("cf_guard", &self.cf_guard)
            .field("macos_min_version", &self.macos_min_version);
        if !self.backend_explicit && self.optimization == OptLevel::O0 {
            s.field("backend_explicit", &self.backend_explicit);
        }
        if self.allocator_explicit {
            s.field("allocator_explicit", &self.allocator_explicit);
        }
        if self.lto != LtoMode::Full {
            s.field("lto", &self.lto);
        }
        if !self.lto_explicit
            && !self.debug_info
            && matches!(self.optimization, OptLevel::O2 | OptLevel::O3)
        {
            s.field("lto_explicit", &self.lto_explicit);
        }
        if self.debug_map {
            s.field("debug_map", &self.debug_map);
        }
        if self.emit_relocs {
            s.field("emit_relocs", &self.emit_relocs);
        }
        s.finish()
    }
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            target: Target::Native,
            emit: Emit::Executable,
            optimization: OptLevel::O3,
            backend: Backend::Llvm,
            backend_explicit: true,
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
            allocator_explicit: false,
            freestanding: false,
            strip: false,
            wasm_opt: false,
            triple: None,
            overflow_report: false,
            subsystem: None,
            cet_compat: None,
            cf_guard: None,
            macos_min_version: None,
            lto: LtoMode::Full,
            lto_explicit: true,
            debug_map: false,
            emit_relocs: false,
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
        // PB23: before the bundle, whose dSYM is made of the `.dwarf` of the executable inside.
        if self.debug_map {
            if self.target != Target::Native
                || self.emit != Emit::Executable
                || !self.platform().mach_o()
            {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--debug-map requires a macOS executable (--emit exe); build for aarch64-apple-darwin or on a Mac, or remove it",
                ));
            }
            if !self.debug_info {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--debug-map requires --debug-info (-g)",
                ));
            }
        }
        if self.emit_relocs {
            if self.backend == Backend::Fast {
                return Err(driver_error_of(
                    DiagnosticKind::FastBackendUnsupportedOption,
                    "--backend fast does not support --emit-relocs; remove --emit-relocs or use --backend llvm",
                ));
            }
            if self.target != Target::Native || self.emit != Emit::Executable {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--emit-relocs requires Linux ELF native executable output (--emit exe); remove it for other targets or output kinds",
                ));
            }
            if !self.platform().linux() {
                return Err(driver_error_of(
                    DiagnosticKind::OptionUnsupportedPlatform,
                    "--emit-relocs is only supported for Linux ELF targets (*-unknown-linux-gnu, *-unknown-linux-musl); build for Linux or remove it",
                ));
            }
        }
        if self.emit == Emit::App {
            self.validate_app(cfg!(target_os = "macos"))?;
            // Every other rule is the rule of the executable inside the bundle.
            return self.bundle_executable().validate();
        }
        if self.emit == Emit::Tzlib {
            return self.validate_tzlib();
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
        if self.lto == LtoMode::Thin {
            if self.optimization == OptLevel::O0 {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--lto thin requires an optimized build (-O1, -O2, -O3, -Os or -Oz); for parallel -O0 builds use --backend fast or TSUZURI_CODEGEN_UNITS=split",
                ));
            }
            if !matches!(
                (self.target, self.emit),
                (Target::Native, Emit::Executable) | (Target::Wasm32, Emit::Wasm)
            ) {
                return Err(driver_error_of(
                    DiagnosticKind::OptionRequiresBuild,
                    "--lto thin applies only to native executables (--emit exe) and wasm32 modules (--target wasm32 --emit wasm); remove --lto thin or use --lto full",
                ));
            }
            if self.trap_return {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--lto thin cannot be combined with --trap-mode return; use --lto full",
                ));
            }
            if self.wasm_threads {
                return Err(driver_error_of(
                    DiagnosticKind::OptionConflict,
                    "--lto thin cannot be combined with --wasm-feature threads; use --lto full",
                ));
            }
        }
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
            backend_explicit: _,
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
            trap_return,
            allocator: _,
            allocator_explicit: _,
            freestanding: _,
            strip: _,
            wasm_opt,
            triple,
            overflow_report: _,
            subsystem: _,
            cet_compat,
            cf_guard,
            macos_min_version: _,
            lto,
            lto_explicit: _,
            debug_map: _,
            emit_relocs,
        } = self;
        if emit_relocs {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --emit-relocs; remove --emit-relocs or use --backend llvm",
            ));
        }
        if lto == LtoMode::Thin {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --lto thin; remove --lto thin or use --backend llvm",
            ));
        }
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
        if target == Target::Native && cfg!(target_os = "windows") && debug_info {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support -g on Windows; remove -g or use --backend llvm",
            ));
        }
        if target == Target::Native
            && cfg!(target_os = "windows")
            && emit == Emit::Object
            && trap_return
        {
            return Err(driver_error_of(
                DiagnosticKind::FastBackendUnsupportedOption,
                "--backend fast does not support --trap-mode return with --emit object on Windows; build an executable or use --backend llvm",
            ));
        }
        if !cfg!(all(
            any(
                target_os = "macos",
                target_os = "linux",
                target_os = "windows"
            ),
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

    /// `--emit tzlib` (E28) writes sources, which every target and every build reads: no option
    /// of code generation applies to it, and none is silently ignored. The optimization level has
    /// a default, so only the command line knows whether it was given.
    fn validate_tzlib(self) -> Result<(), Diagnostic> {
        let unused = self.target != Target::Native
            || self.triple.is_some()
            || self.cpu != Cpu::Generic
            || self.backend_explicit
            || self.lto_explicit
            || self.debug_info
            || self.debug_output
            || self.debug_map
            || self.trap_info
            || self.trap_return
            || self.overflow_report
            || self.allocator_explicit
            || self.freestanding
            || self.strip
            || self.emit_relocs
            || self.wasm_simd
            || self.wasm_threads
            || self.wasm_jspi
            || self.wasm_webgpu
            || self.wasm_net
            || self.wasm_tail_call
            || self.wasm_host.is_some()
            || self.wasm_max_memory.is_some()
            || self.wasm_stack_size.is_some()
            || self.wasm_opt
            || self.subsystem.is_some()
            || self.cet_compat.is_some()
            || self.cf_guard.is_some();
        if unused {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                TZLIB_OPTIONS,
            ));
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
            Emit::Tzlib => crate::tzlib::EXTENSION,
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

/// The message for an option that `--emit tzlib` does not use (E28).
pub const TZLIB_OPTIONS: &str = "tzlib output does not use target, optimization, CPU, backend, LTO, debug, trap, overflow, allocator, strip, subsystem, hardening, or WASM options: a .tzlib holds the sources that every target builds";

/// The error for an output path that `--emit tzlib` cannot use (E28): a dependency names a
/// `.tzlib` by its extension.
pub fn tzlib_output_error(emit: Emit, output: &Path) -> Option<Diagnostic> {
    if emit != Emit::Tzlib || crate::tzlib::has_extension(output) {
        return None;
    }
    Some(driver_error_of(
        DiagnosticKind::OutputExtensionInvalid,
        "tzlib output must end with '.tzlib'",
    ))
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
    /// x86-64 SSSE3: `pshufb` for 16-byte `Simd.swizzle` (F20).
    pub ssse3: bool,
    /// x86-64 AVX2: `vpshufb ymm` for 32-byte `Simd.swizzle_lanes16` (F23).
    pub avx2: bool,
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
            ssse3: std::arch::is_x86_feature_detected!("ssse3"),
            avx2: std::arch::is_x86_feature_detected!("avx2"),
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

pub(crate) fn fast_host_supported() -> bool {
    cfg!(all(
        feature = "fast-backend",
        any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))
}

fn is_llvm_clang_tool() -> bool {
    let (source, _) = resolve_tool("TSUZURI_CLANG", "clang");
    if source == ToolSource::Bundled {
        return false;
    }
    let Some(val) = env::var_os("TSUZURI_CLANG").filter(|v| !v.is_empty()) else {
        return true;
    };
    let path = Path::new(&val);
    let ext_ok = match path.extension().and_then(OsStr::to_str) {
        None => true,
        Some(ext) => ext.eq_ignore_ascii_case("exe"),
    };
    if !ext_ok {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    if lower == "clang" {
        return true;
    }
    lower
        .strip_prefix("clang-")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn is_standard_clang_tool() -> bool {
    let Some(val) = env::var_os("TSUZURI_CLANG").filter(|v| !v.is_empty()) else {
        return true;
    };
    let path = Path::new(&val);
    let ext_ok = match path.extension().and_then(OsStr::to_str) {
        None => true,
        Some(ext) => ext.eq_ignore_ascii_case("exe"),
    };
    if !ext_ok {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    if lower == "clang" || lower == "tsuzuri-clang" {
        return true;
    }
    lower
        .strip_prefix("clang-")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn auto_fast_eligible(
    options: BuildOptions,
    platform: Platform,
    profile: &Profile,
    bolt: &BoltProfile,
) -> bool {
    if !fast_host_supported()
        || options.backend != Backend::Llvm
        || options.backend_explicit
        || options.optimization != OptLevel::O0
        || options.debug_info
        || options.trap_return
        || options.freestanding
        || options.wasm_threads
        || options.overflow_report
        || options.emit_relocs
        || options.lto != LtoMode::Full
        || options.cet_compat.is_some()
        || options.cf_guard.is_some()
        || options.cpu != Cpu::Generic
        || options.triple.is_some()
        || platform.cross()
        || !matches!(profile, Profile::None)
        || !matches!(bolt, BoltProfile::None)
        || !is_standard_clang_tool()
    {
        return false;
    }
    match options.target {
        Target::Native => matches!(options.emit, Emit::Executable | Emit::Object),
        Target::Wasm32 => {
            matches!(options.emit, Emit::Wasm | Emit::Object)
                && !options.wasm_simd
                && !options.wasm_jspi
                && !options.wasm_webgpu
                && !options.wasm_net
                && !options.wasm_tail_call
                && options.wasm_host.is_none()
                && !options.wasm_opt
        }
        Target::Wasm64 => false,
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

pub(crate) fn x86_simd_for(backend: Backend, platform: Platform, target: Target, cpu: Cpu) -> u8 {
    if backend == Backend::Fast
        || target.is_wasm()
        || platform.arch_name() != "x86_64"
        || cpu != Cpu::Native
        || platform.cross()
    {
        return 0;
    }
    let host = CpuFeatures::detect();
    if host.avx2 {
        2
    } else if host.ssse3 {
        1
    } else {
        0
    }
}

fn x86_simd_cpu_flags(level: u8) -> &'static [&'static str] {
    match level {
        2.. => &["-mavx2"],
        1 => &["-mssse3"],
        _ => &[],
    }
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

/// The macro that keeps the UCRT from declaring `getenv` and `strcat` deprecated (G94), for the head of a Windows
/// runtime unit: the UCRT reads it at its first header, and cpu.c, gpu.c and tzroutine-windows.h, which define it, can
/// follow a part that includes a CRT header first (os.c, net.c, trap.c, io.c, arguments.c).
const WINDOWS_CRT_FEATURES: &str = "#if defined(_WIN32) && !defined(_CRT_SECURE_NO_WARNINGS)\n#define _CRT_SECURE_NO_WARNINGS\n#endif\n";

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

/// Why a native target that is not Apple's, and WebAssembly, cannot build a program that reaches
/// `Gpu.surface`, `Gpu.resize` or `Gpu.present` (M12 Phase 2): they present to a CAMetalLayer.
const GPU_SURFACE_NATIVE_MESSAGE: &str = "Gpu.surface, Gpu.resize and Gpu.present present to a CAMetalLayer, which only macOS targets have; build for aarch64-apple-darwin or on a Mac";
const GPU_SURFACE_WASM_MESSAGE: &str = "Gpu.surface, Gpu.resize and Gpu.present present to a CAMetalLayer, which WebAssembly does not have; build for a macOS target";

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

/// On AArch64 `-O0`, Clang uses GlobalISel by default and silently falls back to SelectionDAG for
/// functions it cannot lower, causing mismatched stack-argument layouts between callers and
/// callees (GA98). Pin unoptimized AArch64 IR compiles to SelectionDAG on all OSes.
pub(crate) fn selector_args(platform: Platform, optimized: bool) -> &'static [&'static str] {
    if platform.aarch64() && !optimized {
        &["-fno-global-isel"]
    } else {
        &[]
    }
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
/// The bundled launcher ignores `-fuse-ld=lld` and always uses its own linker (bundled LLD for macOS Mach-O
/// final links and Windows ARM64, Zig's linker elsewhere), so `lld` changes nothing there.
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

#[derive(Clone, Debug)]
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

#[path = "driver/project.rs"]
mod project;
pub use project::*;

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
    // E28: the sources of a `.tzlib` that is not unpacked are at paths below the file, which
    // exist nowhere: the file is what the directory must not contain.
    if project
        .input_files(|_| true)
        .any(|file| fs::canonicalize(file).is_ok_and(|file| file.starts_with(&destination)))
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
    if let Some(started) = crate::resident::clock() {
        let metadata =
            fs::metadata(path).map_err(|error| io_error("inspect source", path, error))?;
        if !metadata.is_file() {
            return Err(driver_error_of(
                DiagnosticKind::InputNotRegularFile,
                "the source must be a regular file",
            ));
        }
        if let Some(text) = crate::resident::cached_source(path, &metadata) {
            return Ok(text);
        }
        let source = read_open_source(path)?;
        crate::resident::remember_source(path, &metadata, started, &source);
        return Ok(source);
    }
    read_source_uncached(path, false).map(|(source, _)| source)
}

pub(in crate::driver) fn read_source_uncached(
    path: &Path,
    remember: bool,
) -> Result<(String, Option<(fs::Metadata, std::time::SystemTime)>), Diagnostic> {
    // Capture `started` strictly before `fs::metadata` so racily-clean checks remain sound (PB19).
    let started = remember.then(std::time::SystemTime::now);
    let metadata = fs::metadata(path).map_err(|error| io_error("inspect source", path, error))?;
    if !metadata.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the source must be a regular file",
        ));
    }
    let source = read_open_source(path)?;
    Ok((source, started.map(|started| (metadata, started))))
}

fn read_open_source(path: &Path) -> Result<String, Diagnostic> {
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
    Ok(source)
}

pub fn format_sources(input: &Path, check_only: bool) -> Result<Vec<PathBuf>, SourceError> {
    let metadata = fs::symlink_metadata(input).map_err(|error| {
        SourceError::new(input, io_error("inspect formatting input", input, error))
    })?;
    // E31: a directory whose manifest has a `[sources]` section is formatted as the package
    // that the section describes: its sources for every target, in every listed directory.
    let manifest = input.join("Tsuzuri.toml");
    let package = metadata.is_dir()
        && fs::symlink_metadata(&manifest).is_ok_and(|metadata| metadata.is_file())
        && fs::read_to_string(&manifest).is_ok_and(|text| {
            text.lines()
                .any(|line| line.trim_start().starts_with("[sources]"))
        });
    let mut paths = if package {
        let (_, manifest) = read_manifest(&manifest)?;
        validate_sources_directories(input, &manifest.sources, false)?;
        // A package that the manifest names by path (directly or transitively) has sources of
        // its own, also in a directory inside this package, which the load leaves out of this
        // one. Each directory is resolved part by part relative to the declaring package
        // (`vendor/../vendor/dep` is `vendor/dep`), stopping cycles by canonical path and touching
        // neither the lockfile nor the network (GA38).
        let mut dependencies = Vec::new();
        let mut visited = std::collections::BTreeSet::new();
        if let Ok(canonical) = fs::canonicalize(input) {
            visited.insert(canonical);
        }
        let mut pending = vec![(input.to_owned(), manifest.clone())];
        while let Some((dir, current)) = pending.pop() {
            for dependency in current.dependencies.values() {
                let crate::package::DependencySource::Path(path) = &dependency.source else {
                    continue;
                };
                let mut resolved = dir.clone();
                let mut valid = true;
                for component in path.components() {
                    match component {
                        std::path::Component::CurDir => {}
                        std::path::Component::ParentDir => {
                            resolved.pop();
                        }
                        std::path::Component::Normal(part) => resolved.push(part),
                        _ => {
                            valid = false;
                            break;
                        }
                    }
                }
                if !valid || resolved == input {
                    continue;
                }
                if crate::tzlib::is_archive(&resolved) {
                    continue;
                }
                if !dependencies.contains(&resolved) {
                    dependencies.push(resolved.clone());
                }
                let child_manifest = resolved.join("Tsuzuri.toml");
                if fs::symlink_metadata(&child_manifest).is_ok_and(|m| m.is_file())
                    && let Ok(canonical) = fs::canonicalize(&resolved)
                    && visited.insert(canonical)
                    && let Ok((_, next)) = read_manifest(&child_manifest)
                {
                    pending.push((resolved, next));
                }
            }
        }
        collect_sources(input, &dependencies, &manifest.sources)?
    } else if metadata.is_dir() {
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
                Edition::LATEST,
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
    build_with_profiles(
        module,
        project,
        output,
        options,
        links,
        profile,
        &BoltProfile::None,
    )
}

/// Like [`build_profiled`], additionally applying Linux Post-Link Optimization (`--bolt-use`, PR19 Phase 2).
pub fn build_with_profiles(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    profile: &Profile,
    bolt: &BoltProfile,
) -> Result<Vec<String>, Diagnostic> {
    if options.emit == Emit::App {
        bolt.validate(options)?;
        return crate::app_bundle::build_app(module, project, output, options, links, profile);
    }
    if options.emit == Emit::Tzlib {
        return build_tzlib(project, Some(output)).map(|()| Vec::new());
    }
    build_complete(
        module, project, output, options, links, "build", profile, bolt,
    )
    .map(|(messages, _, _)| messages)
}

/// `--emit tzlib` (E28): writes the `.tzlib` of the root package of `project`, which the caller
/// has analyzed, to `output`, or without one to `<package name>.tzlib` in the package directory
/// (the default of the command line, which [`BuildOptions::output_path`] cannot name).
pub fn build_tzlib(project: &Project, output: Option<&Path>) -> Result<(), Diagnostic> {
    let bytes = crate::tzlib::package(project)?;
    let default = project.root_package.as_ref().map(|package| {
        package
            .root
            .join(format!("{}.{}", package.name, crate::tzlib::EXTENSION))
    });
    let output = output
        .or(default.as_deref())
        .expect("a packaged project has a root package");
    if let Some(error) = tzlib_output_error(Emit::Tzlib, output) {
        return Err(error);
    }
    protect_sources(project, output)?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create output directory", parent, error))?;
    let temporary = TemporaryDirectory::new(parent)?;
    let artifact = temporary.path.join("artifact");
    fs::write(&artifact, bytes).map_err(|error| io_error("write output", &artifact, error))?;
    fs::rename(&artifact, output).map_err(|error| io_error("publish output", output, error))?;
    temporary.close()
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
        &BoltProfile::None,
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

thread_local! {
    static LAST_ARTIFACT_KEY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static LAST_PUBLISHED_DIGESTS: std::cell::RefCell<Option<std::collections::BTreeMap<PathBuf, String>>> = const { std::cell::RefCell::new(None) };
    static PRE_ANALYSIS_CLANG_IDENTITY: std::cell::RefCell<Option<(Cpu, crate::cache::ToolIdentity)>> = const { std::cell::RefCell::new(None) };
}

pub fn take_last_artifact_key() -> Option<String> {
    LAST_ARTIFACT_KEY.with(|slot| slot.borrow_mut().take())
}

fn snapshot_staged_digests(
    artifact: &Path,
    output: &Path,
    sidecars: &[(&PathBuf, &PathBuf)],
) -> Option<std::collections::BTreeMap<PathBuf, String>> {
    let mut digests = std::collections::BTreeMap::new();
    digests.insert(
        output.to_path_buf(),
        crate::cache::file_sha256_hex(artifact)?,
    );
    for (staged, dest) in sidecars {
        digests.insert((*dest).clone(), crate::cache::file_sha256_hex(staged)?);
    }
    Some(digests)
}

enum PreAnalysisPayload {
    /// All requested outputs on disk match the recorded stat memo for `artifact_key`, so
    /// `BuildCache::load`, staging write, and `rename` are skipped (PB38).
    UpToDate { messages: Vec<String> },
    /// Full artifact bytes loaded from `BuildCache`.
    Loaded(crate::cache::CachedArtifact),
}

pub struct PreAnalysisHit {
    pub warnings_text: String,
    pub warnings_json: String,
    pub has_warnings: bool,
    input_key: String,
    artifact_key: String,
    kg_fresh: Option<Vec<crate::cache::PublishedFileMemo>>,
    payload: PreAnalysisPayload,
}

impl PreAnalysisHit {
    pub fn input_key(&self) -> &str {
        &self.input_key
    }

    /// Whether `kg_dir`'s `.tsuzuri-kg` marker and `manifest.json` still match the stat
    /// fingerprints recorded when this `input_key` already confirmed a complete, fresh KG (PB38).
    pub fn kg_matches_fresh(&self, kg_dir: &Path) -> bool {
        let Some(recorded) = &self.kg_fresh else {
            return false;
        };
        if recorded.len() != 2 {
            return false;
        }
        let marker_path = kg_dir.join(crate::kg::write::MARKER);
        let manifest_path = kg_dir.join(crate::kg::write::MANIFEST);
        recorded[0].matches(&marker_path) && recorded[1].matches(&manifest_path)
    }
}

fn capture_kg_fresh(
    kg_dir: &Path,
    expected_source_hash: &str,
) -> Option<Vec<crate::cache::PublishedFileMemo>> {
    let marker_path = kg_dir.join(crate::kg::write::MARKER);
    let manifest_path = kg_dir.join(crate::kg::write::MANIFEST);
    let marker = crate::cache::PublishedFileMemo::capture(&marker_path)?;
    let manifest = crate::cache::PublishedFileMemo::capture(&manifest_path)?;
    let marker_text = crate::kg::write::read_marker(kg_dir)?;
    let expected_stamp = crate::kg::build::current_stamp().ok()?;
    if crate::kg::write::is_updating_marker(&marker_text)
        || crate::kg::manifest::inspect(kg_dir, expected_source_hash, &expected_stamp)
            != crate::kg::manifest::Freshness::Fresh
    {
        return None;
    }
    if !marker.matches(&marker_path) || !manifest.matches(&manifest_path) {
        return None;
    }
    Some(vec![marker, manifest])
}

pub enum PreAnalysisLookup {
    Hit(Box<PreAnalysisHit>),
    Miss { input_key: Option<String> },
}

pub struct FailedCachedRun {
    status: std::process::ExitStatus,
    stderr: Vec<u8>,
    raw_trap: Option<crate::trap::RawTrapReport>,
    temp: TemporaryDirectory,
    binary: PathBuf,
}

pub enum CachedRunResult {
    Succeeded(Vec<String>),
    FailedExecution(Box<FailedCachedRun>),
}

fn expected_cache_keys(
    options: BuildOptions,
    platform: Platform,
) -> std::collections::BTreeSet<&'static str> {
    let mut keys = std::collections::BTreeSet::from(["artifact"]);
    if options.trap_info {
        keys.insert("traps");
    }
    if options.overflow_report && options.target.is_wasm() {
        keys.insert("overflow");
    }
    if platform.mach_o()
        && options.debug_info
        && matches!(options.emit, Emit::Executable | Emit::Shared)
    {
        keys.insert("dwarf");
    }
    if platform.windows() && options.emit == Emit::Shared {
        keys.insert("import");
    }
    if options.debug_info
        && options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && msvc_linker_for(platform)
    {
        keys.insert("pdb");
    }
    keys
}

fn requested_output_paths(
    output: &Path,
    options: BuildOptions,
    platform: Platform,
) -> Vec<PathBuf> {
    let mut paths = vec![output.to_path_buf()];
    if options.trap_info {
        paths.push(trap_sidecar_path(output));
    }
    if options.overflow_report && options.target.is_wasm() {
        paths.push(overflow_sidecar_path(output));
    }
    if platform.mach_o()
        && options.debug_info
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && !options.debug_map
    {
        let mut path = output.as_os_str().to_owned();
        path.push(".dwarf");
        paths.push(PathBuf::from(path));
    }
    if platform.windows() && options.emit == Emit::Shared {
        paths.push(output.with_extension("lib"));
    }
    if options.debug_info
        && options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && msvc_linker_for(platform)
    {
        paths.push(pdb_path(output));
    }
    paths
}

/// PB17: looks up the first-stage `input_build_key` in `<cache>/inputs/` and verifies the referenced
/// artifact in `BuildCache` before `Project::analyze_cached` and `llvm::emit` run.
pub fn lookup_pre_analysis_cache(
    project: &Project,
    key_output: &Path,
    options: BuildOptions,
    frontend: crate::cache::InputFrontendSettings,
    action: &str,
    links: &LinkInputs,
) -> PreAnalysisLookup {
    PRE_ANALYSIS_CLANG_IDENTITY.with(|slot| *slot.borrow_mut() = None);
    if !options.cache {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    // PB51 Phase 2: avoid tool identity / compiler digest work when no cache root is configured.
    let Some(root) = crate::cache::default_root() else {
        return PreAnalysisLookup::Miss { input_key: None };
    };
    let platform = options.platform();
    let eligible_emit = matches!(
        options.emit,
        Emit::Executable
            | Emit::Object
            | Emit::Wasm
            | Emit::Wgsl
            | Emit::WgslRelaxed
            | Emit::Shared
    ) && !(platform.mach_o()
        && options.debug_info
        && options.target == Target::Native
        && options.emit == Emit::Object
        && options.backend == Backend::Llvm);
    if !eligible_emit || !links.is_cacheable() {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    if options.emit == Emit::Executable
        && !frontend.is_script
        && project
            .sources
            .get(project.root)
            .is_none_or(|source| source.relative_path != Path::new("Main.tz"))
    {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    if units::mode().is_err() {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    if options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && (final_link_args(platform).is_err()
            || check_linker_with_optimization(
                platform,
                env::var_os(LINKER_VARIABLE).as_deref(),
                options.optimization,
            )
            .is_err())
    {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    if !links.is_empty()
        && (options.target != Target::Native
            || !matches!(options.emit, Emit::Executable | Emit::Shared)
            || links.check_shape().is_err()
            || (links.has_macos_inputs() && !platform.mach_o())
            || links.check_readable().is_err())
    {
        return PreAnalysisLookup::Miss { input_key: None };
    }
    let windows_resources_apply = matches!(action, "build" | "run")
        && options.target == Target::Native
        && options.emit == Emit::Executable
        && platform.windows();
    let mut temp_for_res = None;
    let staged_res = if windows_resources_apply {
        let Ok(temp) = TemporaryDirectory::new(&env::temp_dir()) else {
            return PreAnalysisLookup::Miss { input_key: None };
        };
        let Ok(res) = windows_resources(project, &temp.path) else {
            return PreAnalysisLookup::Miss { input_key: None };
        };
        temp_for_res = Some(temp);
        res
    } else {
        None
    };
    let _cache_time = crate::timings::Phase::start("cache");
    let clang_identity = if !matches!(options.emit, Emit::Llvm | Emit::Header | Emit::Bitcode)
        && !options.emit.is_kernel()
    {
        let Ok(id) = crate::cache::tool_identity("TSUZURI_CLANG", "clang", options.cpu) else {
            drop(temp_for_res);
            return PreAnalysisLookup::Miss { input_key: None };
        };
        Some(id)
    } else {
        None
    };
    let Ok(input_key) = crate::cache::input_build_key(
        project,
        options,
        frontend,
        action,
        key_output,
        links,
        clang_identity.as_ref(),
        staged_res.as_ref().map(|(_, bytes)| bytes.as_slice()),
    ) else {
        drop(temp_for_res);
        return PreAnalysisLookup::Miss { input_key: None };
    };
    drop(temp_for_res);
    let Ok(cache) = crate::cache::BuildCache::open(&root) else {
        return PreAnalysisLookup::Miss { input_key: None };
    };
    let expected = expected_cache_keys(options, platform);
    // PB38: when all requested output and sidecar files on disk already match the recorded stat
    // memo for this `artifact_key` (and `--debug-map` does not require verifying cached `.o`
    // mtimes), skip `BuildCache::load` and let `finish_pre_analysis_build` validate source
    // protections before returning directly.
    if let Some(memo) = crate::cache::load_input_memo(&input_key) {
        if action == "build"
            && !options.debug_map
            && let Some(published) = &memo.published
            && cache.has_entry_metadata(&memo.artifact_key)
        {
            let requested = requested_output_paths(key_output, options, platform);
            if published.matches(&requested) {
                return PreAnalysisLookup::Hit(Box::new(PreAnalysisHit {
                    warnings_text: memo.warnings_text,
                    warnings_json: memo.warnings_json,
                    has_warnings: memo.has_warnings,
                    input_key,
                    artifact_key: memo.artifact_key,
                    kg_fresh: memo.kg_fresh,
                    payload: PreAnalysisPayload::UpToDate {
                        messages: published.messages.clone(),
                    },
                }));
            }
        }
        // PB23: the entry of a `--debug-map` executable counts while the objects that it names are still there.
        if let Ok(Some(cached)) = cache.load(&memo.artifact_key)
            && (cached
                .files
                .keys()
                .map(String::as_str)
                .eq(expected.iter().copied())
                || (options.debug_map && debug_map::usable(&cached, expected.iter().copied())))
        {
            return PreAnalysisLookup::Hit(Box::new(PreAnalysisHit {
                warnings_text: memo.warnings_text,
                warnings_json: memo.warnings_json,
                has_warnings: memo.has_warnings,
                input_key,
                artifact_key: memo.artifact_key,
                kg_fresh: memo.kg_fresh,
                payload: PreAnalysisPayload::Loaded(cached),
            }));
        }
    }
    if let Some(identity) = clang_identity {
        PRE_ANALYSIS_CLANG_IDENTITY.with(|slot| *slot.borrow_mut() = Some((options.cpu, identity)));
    }
    PreAnalysisLookup::Miss {
        input_key: Some(input_key),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn record_pre_analysis_cache(
    input_key: &str,
    artifact_key: &str,
    warnings_text: String,
    warnings_json: String,
    has_warnings: bool,
    published_output: Option<(&Path, BuildOptions, &[String])>,
    kg_fresh_expected: Option<(&Path, &str)>,
) {
    let expected_digests = LAST_PUBLISHED_DIGESTS.with(|slot| slot.borrow_mut().take());
    let published = published_output.and_then(|(output, options, messages)| {
        if options.debug_map {
            return None;
        }
        let expected = expected_digests.as_ref()?;
        let paths = requested_output_paths(output, options, options.platform());
        crate::cache::PublishedOutputsMemo::capture_expected(&paths, expected, messages)
    });
    let kg_fresh = kg_fresh_expected.and_then(|(dir, hash)| capture_kg_fresh(dir, hash));
    crate::cache::store_input_memo(
        input_key,
        &crate::cache::InputMemoRecord {
            artifact_key: artifact_key.to_owned(),
            warnings_text,
            warnings_json,
            has_warnings,
            published,
            kg_fresh,
        },
    );
}

/// Restores and atomically publishes `build` outputs from a validated `PreAnalysisHit`, enforcing
/// all source/link/resource overwrite protections identically to a cold build (PB17 S1).
pub fn finish_pre_analysis_build(
    hit: PreAnalysisHit,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
) -> Result<Vec<String>, Diagnostic> {
    let platform = options.platform();
    let windows_resources_apply =
        options.target == Target::Native && options.emit == Emit::Executable && platform.windows();
    protect_sources(project, output)?;
    protect_links(links, output)?;
    if windows_resources_apply {
        protect_windows_resources(project, output)?;
    }
    let sidecar = options.trap_info.then(|| trap_sidecar_path(output));
    let overflow_sidecar = (options.overflow_report && options.target.is_wasm())
        .then(|| overflow_sidecar_path(output));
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
    let cached = match hit.payload {
        PreAnalysisPayload::UpToDate { messages } => return Ok(messages),
        PreAnalysisPayload::Loaded(cached) => cached,
    };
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
    let staged_sidecar = temporary.path.join("sites.json");
    let staged_overflow = temporary.path.join("overflow.json");
    let staged_dwarf = temporary.path.join("symbols.dwarf");
    let staged_pdb = temporary.path.join("artifact.pdb");
    // PB23: a `--debug-map` executable comes with the record of its objects, which stays in the cache, and has
    // no `.dwarf`.
    let staged_objects = temporary.path.join("debug-objects.json");
    let debug_map = cached.files.contains_key(debug_map::OBJECTS);
    let mut cache_paths = std::collections::BTreeMap::from([("artifact", &artifact)]);
    if debug_map {
        cache_paths.insert(debug_map::OBJECTS, &staged_objects);
    }
    if sidecar.is_some() {
        cache_paths.insert("traps", &staged_sidecar);
    }
    if overflow_sidecar.is_some() {
        cache_paths.insert("overflow", &staged_overflow);
    }
    if dwarf_sidecar.is_some() && !debug_map {
        cache_paths.insert("dwarf", &staged_dwarf);
    }
    if import_library.is_some() {
        cache_paths.insert("import", &staged_import);
    }
    if pdb.is_some() {
        cache_paths.insert("pdb", &staged_pdb);
    }
    let mut messages = Vec::new();
    {
        let _cache_time = crate::timings::Phase::start("cache");
        for (name, file) in cached.files {
            let path = cache_paths[name.as_str()];
            fs::write(path, file.bytes)
                .map_err(|error| io_error("restore cached artifact", path, error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(file.mode))
                    .map_err(|error| io_error("restore cached file mode", path, error))?;
            }
        }
        messages.extend(cached.messages);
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
        .chain(
            dwarf_sidecar
                .as_ref()
                .filter(|_| !debug_map)
                .map(|path| (&staged_dwarf, path)),
        )
        .chain(import_library.as_ref().map(|path| (&staged_import, path)))
        .chain(pdb.as_ref().map(|path| (&staged_pdb, path)))
        .collect();
    let expected_digests = (!options.debug_map)
        .then(|| snapshot_staged_digests(&artifact, output, &sidecars))
        .flatten();
    match &dwarf_sidecar {
        // PB23: a `.dwarf` of an earlier build is no output of this one.
        Some(stale) if debug_map => {
            debug_map::publish_without_sidecar(stale, &mut temporary, |temporary| {
                publish_outputs(project, &artifact, output, &sidecars, temporary)
            })?;
        }
        _ => publish_outputs(project, &artifact, output, &sidecars, &mut temporary)?,
    }
    temporary.close()?;
    // PB38: record validated output stats so subsequent warm builds skip rewriting without
    // caching another concurrent build's replacement artifact under this key.
    if !options.debug_map {
        let published = expected_digests.as_ref().and_then(|expected| {
            crate::cache::PublishedOutputsMemo::capture_expected(
                &requested_output_paths(output, options, platform),
                expected,
                &messages,
            )
        });
        crate::cache::store_input_memo(
            &hit.input_key,
            &crate::cache::InputMemoRecord {
                artifact_key: hit.artifact_key,
                warnings_text: hit.warnings_text,
                warnings_json: hit.warnings_json,
                has_warnings: hit.has_warnings,
                published,
                kg_fresh: hit.kg_fresh,
            },
        );
    }
    Ok(messages)
}

/// Executes a cached `run` / `script` binary restored from `PreAnalysisHit` without running
/// `analyze` or `emit` when the program exits cleanly.
pub fn execute_pre_analysis_run(
    hit: PreAnalysisHit,
    options: BuildOptions,
    json: bool,
    arguments: &[OsString],
) -> Result<CachedRunResult, Diagnostic> {
    let cached = match hit.payload {
        PreAnalysisPayload::Loaded(cached) => cached,
        PreAnalysisPayload::UpToDate { .. } => {
            unreachable!("run never uses UpToDate build output stat memo")
        }
    };
    let platform = options.platform();
    let runner = foreign_runner(platform, "programs", "the program")?;
    let temporary = TemporaryDirectory::new(&env::temp_dir())?;
    let output = temporary.path.join(if platform.windows() {
        "program.exe"
    } else {
        "program"
    });
    let mut messages = Vec::new();
    {
        let _cache_time = crate::timings::Phase::start("cache");
        if let Some(file) = cached.files.get("artifact") {
            fs::write(&output, &file.bytes)
                .map_err(|error| io_error("restore cached artifact", &output, error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&output, fs::Permissions::from_mode(file.mode))
                    .map_err(|error| io_error("restore cached file mode", &output, error))?;
            }
        }
        if let Some(dwarf) = cached.files.get("dwarf") {
            let mut dwarf_path = output.clone().into_os_string();
            dwarf_path.push(".dwarf");
            let dwarf_path = PathBuf::from(dwarf_path);
            fs::write(&dwarf_path, &dwarf.bytes)
                .map_err(|error| io_error("restore cached dwarf", &dwarf_path, error))?;
        }
        messages.extend(cached.messages);
    }
    let report = temporary.path.join("trap-report");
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
    if !status.success() {
        let raw_trap = fs::read_to_string(&report)
            .ok()
            .and_then(|text| text.lines().find_map(crate::trap::parse_report_line));
        return Ok(CachedRunResult::FailedExecution(Box::new(
            FailedCachedRun {
                status,
                stderr,
                raw_trap,
                temp: temporary,
                binary: output,
            },
        )));
    }
    temporary.close()?;
    if json {
        io::stderr()
            .write_all(&stderr)
            .map_err(|error| io_error("relay program stderr", &output, error))?;
    }
    Ok(CachedRunResult::Succeeded(messages))
}

/// Formats the exact trap / exit-code diagnostic when a cached `run` binary exited nonzero,
/// analyzing `module` lazily so the user program is never executed twice.
pub fn diagnose_failed_cached_run(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    json: bool,
    failed: FailedCachedRun,
) -> Diagnostic {
    let FailedCachedRun {
        status,
        stderr,
        raw_trap: raw,
        temp,
        binary,
    } = failed;
    let platform = options.platform();
    let run_opts = BuildOptions {
        trap_info: true,
        ..options
    };
    let sites = build_complete(
        module,
        project,
        &binary,
        run_opts,
        &LinkInputs::default(),
        "run",
        &Profile::None,
        &BoltProfile::None,
    )
    .map(|(_, sites, _)| sites)
    .unwrap_or_default();
    let symbolized = raw.as_ref().map(|raw_ref| {
        let mut sym_bin = binary.as_os_str().to_owned();
        if platform.mach_o() && options.debug_info {
            sym_bin.push(".dwarf");
        }
        symbolize(Path::new(&sym_bin), raw_ref, module)
    });
    let _ = temp.close();
    let stderr_str = String::from_utf8_lossy(&stderr);
    let found = project
        .with_trap_sources(|sources| select_trap_site(&sites, sources, &stderr_str, raw.as_ref()));
    let trap = trap_report(
        found,
        raw.as_ref(),
        symbolized.flatten(),
        &sites,
        &stderr_str,
    );
    let site = found.map(|site| (site.span, site.kind));
    if let Some(code) = returned_code(&status, site.is_some(), llvm::exit_code_entry(module)) {
        let message = if json && !stderr_str.trim().is_empty() {
            format!(
                "program exited with code {code}:\n{}",
                stderr_str.trim_end()
            )
        } else {
            format!("program exited with code {code}")
        };
        return driver_error_of(DiagnosticKind::ProgramExitedNonzero, message);
    }
    let kind = site
        .and_then(|(_, kind)| kind.diagnostic_kind())
        .unwrap_or(DiagnosticKind::ProgramTerminated);
    let site = site.map(|(span, _)| span);
    let message = if !json || stderr_str.trim().is_empty() {
        if site.is_none() && stderr_str.contains(STACK_OVERFLOW_REPORT) {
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
        format!(
            "program terminated with {}:\n{}",
            status,
            stderr_str.trim_end()
        )
    };
    let diagnostic = Diagnostic::of(kind, message, site.unwrap_or_default());
    match trap {
        Some(trap) => diagnostic.with_trap(trap),
        None => diagnostic,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_complete(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    action: &str,
    profile: &Profile,
    bolt: &BoltProfile,
) -> Result<Built, Diagnostic> {
    build_complete_keyed(
        module, project, output, output, options, links, action, profile, bolt,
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
    bolt: &BoltProfile,
) -> Result<Built, Diagnostic> {
    if let Some(built) = build_complete_keyed_inner(
        module, project, output, key_output, options, links, action, profile, bolt, false,
    )? {
        return Ok(built);
    }
    build_complete_keyed_inner(
        module, project, output, key_output, options, links, action, profile, bolt, true,
    )?
    .ok_or_else(|| {
        driver_error_of(
            DiagnosticKind::ExternalToolFailed,
            "single-module WebAssembly simd128 fallback did not produce an output",
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn build_complete_keyed_inner(
    module: &CheckedModule,
    project: &Project,
    output: &Path,
    key_output: &Path,
    options: BuildOptions,
    links: &LinkInputs,
    action: &str,
    profile: &Profile,
    bolt: &BoltProfile,
    simd_single_module: bool,
) -> Result<Option<Built>, Diagnostic> {
    LAST_ARTIFACT_KEY.with(|slot| *slot.borrow_mut() = None);
    LAST_PUBLISHED_DIGESTS.with(|slot| *slot.borrow_mut() = None);
    let _ = llvm::take_specialization_refusals();
    options.validate()?;
    profile.validate(options)?;
    bolt.validate(options)?;
    profile.require_llvm_clang()?;
    // PM15 D1 / S2: default standalone native executables without `Domain` or `Alloc` to
    // `Allocator::Small` when `--allocator` was not explicitly specified; keep `Allocator::System`
    // for objects, shared libraries, LLVM IR, headers, bindings, WebAssembly, `--trap-mode return`,
    // `Domain`, and programs calling `Alloc` (so `Alloc` still reports `E1018` cleanly).
    let uses_alloc_counter = module
        .functions
        .iter()
        .any(|f| f.origin.module == crate::check::ModuleOrigin::Std && f.module == "Alloc");
    let mut options = options;
    if !options.allocator_explicit
        && options.allocator == llvm::Allocator::System
        && options.target == Target::Native
        && options.emit == Emit::Executable
        && !options.trap_return
        && !options.freestanding
        && !uses_alloc_counter
        && crate::check::domain_calls(module).is_empty()
    {
        options.allocator = llvm::Allocator::Small;
    }
    options.allocator_explicit = false;
    // A bad TSUZURI_CODEGEN_UNITS fails before any work, like a bad TSUZURI_LINKER below. PB23: `--debug-map` builds
    // from units whatever the variable says, because the objects of the units are the ones that the cache keeps.
    let codegen_mode = match units::mode()? {
        _ if options.debug_map => units::Mode::Split,
        mode => mode,
    };
    let platform = options.platform();
    let fma = fma_for(options.backend, platform, options.target, options.cpu);
    let x86_simd = x86_simd_for(options.backend, platform, options.target, options.cpu);
    // The IR of a native build follows the target, not the machine the compiler runs on.
    let _platform_scope = PlatformScope::enter(platform);
    let _fma_scope = crate::target::NativeFmaScope::enter(fma);
    let _x86_simd_scope = crate::target::NativeX86SimdScope::enter(x86_simd);
    // A23: the overflow report instruments the emission below; the sites come back from the scope.
    let overflow = options
        .overflow_report
        .then(|| crate::overflow::Scope::enter(project.overflow_sources()));
    // F16: LLVM does not unroll a hinted loop that carries the counters of a profile, and it reports a hint that it
    // cannot honor; in the linker (`--lto thin`, the host's link of a bitcode file) no Clang flag silences the report.
    let _unroll_hints = (!matches!(profile, Profile::None)
        || options.lto == LtoMode::Thin
        || options.emit == Emit::Bitcode)
        .then(llvm::NoUnrollHints::enter);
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
            "--trap-mode return cannot be combined with ObjC.pool: a trap would leave the pool and its objects on the host's thread; put the host's own autorelease pool around the call instead",
        ));
    }
    // M23: a trap that returns to the host frees the tracked box of a weak reference without
    // `objc_destroyWeak`, and libobjc would later write through a location in freed memory.
    if options.trap_return && llvm::uses_weak_references(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return cannot be combined with ObjC.weak or ObjC.dup_weak: a trap would free the box of a weak reference that libobjc still knows; keep weak references in the host, or build without --trap-mode return",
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
            .map(|()| Some((Vec::new(), Vec::new(), Vec::new())));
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
        let stable_facts = units::Facts {
            stable_trap_sites: true,
            ..facts
        };
        let auto_thin_possible = !options.lto_explicit
            && !options.debug_info
            && matches!(options.optimization, OptLevel::O2 | OptLevel::O3)
            && bytes >= units::AUTO_THINLTO_MIN_BYTES
            && is_llvm_clang_tool()
            && units::thinlto_eligible(
                BuildOptions {
                    lto: LtoMode::Thin,
                    ..options
                },
                platform,
                profile,
                stable_facts,
            );
        if (units::eligible(options, platform, profile, stable_facts)
            && units::wanted(codegen_mode, bytes))
            || units::thinlto_eligible(options, platform, profile, stable_facts)
            || auto_thin_possible
        {
            llvm::TrapNumbering::Stable
        } else {
            llvm::TrapNumbering::Dense
        }
    };
    // How the native code computes f16 (D10); the IR and the Clang options of this build agree on it.
    let explicit_fast = options.backend == Backend::Fast;
    let mut auto_fast = !explicit_fast
        && !(domain && platform.windows() && platform.aarch64())
        && auto_fast_eligible(options, platform, profile, bolt);
    let f16 = if explicit_fast || auto_fast {
        llvm::F16Path::Soft
    } else {
        f16_path_for(options.backend, platform, options.target, options.cpu)
    };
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
    // PB48 D5: partition `numeric.ll` by dependency-closed family set only for standalone native
    // executables and standalone WebAssembly modules without external `--link` / `@link` inputs
    // (a linked host object may reference any `weak hidden` numeric entry point).
    let allow_numeric_partition = matches!(
        (options.target, options.emit),
        (Target::Native, Emit::Executable) | (Target::Wasm32 | Target::Wasm64, Emit::Wasm)
    ) && links.is_empty()
        && module.link_libraries.is_empty()
        && module.link_frameworks.is_empty();
    // PB22: the emitter writes the text as the build hands it on. The attribute that forces known closures to
    // inline (PM02) is for `-O1` to `-O3`; the other levels of native code leave the inlining to the compiler. The
    // notes of a WebAssembly build tell whoever compiles the IR by hand which flags its instructions need.
    let simplify_mode = llvm::SimplifyMode::from_environment()?;
    let finish = llvm::Finish {
        suppress_closure_inlining: options.target == Target::Native
            && !(options.emit == Emit::Header || options.emit.is_kernel())
            && !matches!(
                options.optimization,
                OptLevel::O1 | OptLevel::O2 | OptLevel::O3
            ),
        notes: llvm::WasmNotes {
            simd128: options.target.is_wasm() && options.wasm_simd,
            tail_call: options.target.is_wasm() && options.wasm_tail_call,
        },
        partition_numeric_runtime: allow_numeric_partition,
        simplify: simplify_mode == llvm::SimplifyMode::On
            && !(options.emit == Emit::Header || options.emit.is_kernel())
            && matches!(
                options.optimization,
                OptLevel::O1 | OptLevel::O2 | OptLevel::O3
            )
            && !options.debug_info
            && !options.overflow_report,
    };
    // The emitter of `--trap-mode return` and `Domain.run` keeps the attribute, and the driver takes it off after the
    // passes below, as before PB22: `cpu::multiversion` copies the lambdas of a `@cpu` function under quoted names,
    // which `without_closure_inlining` leaves alone. PB15 merges the equal generated functions of a module that Clang
    // optimizes and compares the `alwaysinline` that `limit_worker_inlining` leaves on a lambda's worker, so
    // `--trap-info` outside a native executable or object keeps the attribute until after the merge there too.
    let merges_generated_functions = options.optimization != OptLevel::O0
        && !options.debug_info
        && options.lto == LtoMode::Full
        && !(options.emit == Emit::Header || options.emit.is_kernel());
    let suppress_before_merge = finish.suppress_closure_inlining && !merges_generated_functions;
    let mut closure_inlining_suppressed = finish.suppress_closure_inlining;
    let mut spirv = None;
    let mut direct_sections: Option<Vec<String>> = None;
    // The names of the text when the emitter knows them; the passes below keep them up to date or drop them (PB22).
    let mut runtime_symbols: Option<crate::runtime_cache::RuntimeSymbols> = None;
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
                llvm::emit_trap_return_with_simplify(
                    module,
                    emission,
                    sources,
                    options
                        .debug_info
                        .then_some(options.optimization != OptLevel::O0),
                    matches!(options.emit, Emit::Object | Emit::Shared | Emit::Bitcode),
                    finish.simplify,
                )
            })?;
            closure_inlining_suppressed = false;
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
            if domain {
                closure_inlining_suppressed = false;
            }
            let try_direct_sections = codegen_mode != units::Mode::Single
                && !platform.windows()
                && !(platform.mach_o() && options.emit == Emit::Executable)
                && !domain
                && !options.debug_info
                && !options.trap_info
                && !options.overflow_report
                && options.lto == LtoMode::Full
                && units::eligible(options, platform, profile, facts);
            if try_direct_sections
                && let Some((secs, syms)) = project.with_trap_sources(|sources| {
                    llvm::emit_native_sections_with_inlining(
                        module,
                        emission,
                        sources,
                        closure_inlining_suppressed,
                        allow_numeric_partition,
                        finish.simplify,
                    )
                })?
            {
                let total_len: usize = secs.iter().map(String::len).sum();
                runtime_symbols = Some(syms);
                if units::wanted(codegen_mode, total_len) {
                    direct_sections = Some(secs);
                    String::new()
                } else {
                    secs.concat()
                }
            } else {
                let output = project.with_trap_sources(|sources| {
                    llvm::emit_native_build_with_inlining(
                        module,
                        emission,
                        sources,
                        options
                            .debug_info
                            .then_some(options.optimization != OptLevel::O0),
                        options.trap_info,
                        closure_inlining_suppressed,
                        allow_numeric_partition,
                        finish.simplify,
                        &numbering,
                    )
                })?;
                let (output, symbols) = output;
                trap_sites = output.trap_sites;
                stable_traps = output.stable_sites;
                runtime_symbols = symbols;
                output.ir
            }
        } else if options.emit == Emit::Wasm
            || options.wasm_threads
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
                    options.emit == Emit::Wasm,
                    allow_numeric_partition,
                    finish.simplify,
                    &numbering,
                    finish.notes,
                )
            })?;
            let (output, symbols) = output;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            runtime_symbols = symbols;
            output.ir
        } else if options.debug_info {
            let output = project.with_trap_sources(|sources| {
                llvm::emit_with_debug_info_finished(
                    module,
                    emission,
                    sources,
                    options.optimization != OptLevel::O0,
                    options.trap_info,
                    &numbering,
                    finish,
                )
            })?;
            let (output, symbols) = output;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            runtime_symbols = symbols;
            output.ir
        } else if options.trap_info {
            closure_inlining_suppressed = suppress_before_merge;
            let finish = llvm::Finish {
                suppress_closure_inlining: suppress_before_merge,
                ..finish
            };
            let output = project.with_trap_sources(|sources| {
                llvm::emit_with_trap_info_finished(module, emission, sources, &numbering, finish)
            })?;
            trap_sites = output.trap_sites;
            stable_traps = output.stable_sites;
            output.ir
        } else {
            let (ir, symbols) = llvm::emit_finished(module, emission, finish)?;
            runtime_symbols = symbols;
            ir
        }
    };
    let overflow_sites = overflow
        .as_ref()
        .map(crate::overflow::Scope::sites)
        .unwrap_or_default();
    drop(overflow);
    let specialization_refusals = llvm::take_specialization_refusals();
    // PB15: one module that Clang optimizes holds one definition of the generated functions that are equal. A
    // build with debug information keeps every copy, so that each has the lines of its own source (D3). `-O0` is
    // not optimized, and the units of `--lto thin` (and of a `-O0` build that is cut into units) merge the copies
    // themselves.
    if merges_generated_functions && let Some(merged) = llvm::deduplicate_generated_functions(&text)
    {
        // The definitions of the copies, and their names, are gone.
        text = merged;
        runtime_symbols = None;
    }
    // Attributes only: the names stay.
    if finish.suppress_closure_inlining && !closure_inlining_suppressed {
        text = llvm::without_closure_inlining(text);
    }
    if options.target == Target::Native && options.emit == Emit::Executable && links.is_empty() {
        let syms = runtime_symbols.get_or_insert_with(|| match &direct_sections {
            Some(sections) => crate::runtime_cache::RuntimeSymbols::collect_sections(sections, ""),
            None => crate::runtime_cache::RuntimeSymbols::collect(&text),
        });
        if single_thread_standalone_executable(&options, module, syms, links) {
            let tail = direct_sections
                .as_mut()
                .and_then(|secs| secs.last_mut())
                .unwrap_or(&mut text);
            if options.allocator == llvm::Allocator::Small {
                llvm::single_thread_small_heap_in_place(tail, runtime_symbols.as_mut());
            }
            llvm::single_thread_public_allocator_in_place(tail, runtime_symbols.as_mut());
        }
    }
    if options.emit == Emit::Shared && options.target == Target::Native {
        text = llvm::with_exported_allocator(text, platform.windows());
    }
    if platform.windows()
        && options.target == Target::Native
        && !(options.emit == Emit::Header || options.emit.is_kernel())
    {
        runtime_symbols = None;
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
    // PB22: the passes below edit the declarations and the runtime parts near the end of the text in place.
    if report_to_os_log {
        llvm::darwin_report_in_place(&mut text, runtime_symbols.as_mut());
    }
    if options.target.is_wasm() && options.emit != Emit::Header {
        llvm::with_wasm_heap_limit_in_place(&mut text, max_memory);
        if options.wasm_host == Some(WasmHost::Wasi) {
            llvm::with_wasi_host_in_place(&mut text);
        }
        if options.wasm_net {
            if jspi_tzroutines {
                llvm::with_switching_net_imports_in_place(&mut text, runtime_symbols.as_mut());
            } else {
                llvm::with_net_imports_in_place(&mut text);
            }
        }
        // The GPU runtime functions are JSPI imports under `--wasm-feature webgpu` and report
        // "unavailable" without it, so the default module has no import (F09 Phase 2).
        llvm::with_wasm_gpu_host_in_place(&mut text, options.wasm_webgpu, runtime_symbols.as_mut());
        let mut append = |runtime: &str| match runtime_symbols.as_mut() {
            Some(symbols) => symbols.append(&mut text, runtime),
            None => text.push_str(runtime),
        };
        append(include_str!("runtime/wasm.ll"));
        if jspi_tzroutines {
            append(include_str!("runtime/tzroutine-jspi.ll"));
        }
    }
    // PB43: prune unreachable internal/private runtime functions, internal constants, and orphaned
    // `declare` lines on optimized non-debug standalone executables and WebAssembly modules before
    // symbol collection, cache hashing, or Clang compilation.
    if options.optimization != OptLevel::O0
        && !options.debug_info
        && direct_sections.is_none()
        && matches!(
            (options.target, options.emit),
            (Target::Native, Emit::Executable) | (Target::Wasm32 | Target::Wasm64, Emit::Wasm)
        )
    {
        let prune_small_stats = options.emit == Emit::Executable && links.is_empty();
        if let Some(pruned) = prune::prune_unreachable_internal_defs(&text, prune_small_stats) {
            text = pruned;
            runtime_symbols = None;
        }
    }
    // `llvm::emit_*` keeps one `declare` per symbol, so a repeat here comes from a pass above (D12).
    #[cfg(debug_assertions)]
    if !(options.emit == Emit::Header || options.emit.is_kernel() || direct_sections.is_some()) {
        let repeated = llvm::duplicate_declarations(&text);
        assert!(
            repeated.is_empty(),
            "the IR declares {repeated:?} more than once"
        );
    }
    let runtime_symbols = match runtime_symbols {
        Some(symbols) => {
            #[cfg(debug_assertions)]
            {
                let read = match &direct_sections {
                    Some(sections) => {
                        crate::runtime_cache::RuntimeSymbols::collect_sections(sections, "")
                    }
                    None => crate::runtime_cache::RuntimeSymbols::collect(&text),
                };
                assert_eq!(
                    symbols, read,
                    "the names that the emitter and the passes kept differ from the text's"
                );
            }
            symbols
        }
        None => crate::runtime_cache::RuntimeSymbols::collect(&text),
    };
    let os_version_runtime = runtime_symbols.contains("tsuzuri_os_version");
    // M15 D13: the part of the runtime behind `Env.exe` is compiled only into the programs that reach it.
    let executable_path_runtime = runtime_symbols.contains("tsuzuri_os_executable_path");
    // NC11: the mappings behind `TensorIO.mmap` are compiled only into the programs that reach them.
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
        let ir_probe = direct_sections
            .as_ref()
            .and_then(|secs| secs.last().map(String::as_str))
            .unwrap_or(&text);
        add_objc_libraries(&mut sys_libraries, ir_probe, platform, links);
        if options.emit != Emit::Llvm {
            add_com_libraries(&mut sys_libraries, ir_probe, platform, links)?;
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
    let io_reads = runtime_symbols.contains("tsuzuri_io_read_line");
    let os_runtime = runtime_symbols.prefix("tsuzuri_os_");
    // The sockets of the standard Net module are src/runtime/net.c (E09).
    let net_runtime = runtime_symbols.prefix("tsuzuri_net_");
    // `MainThread` queues on the main dispatch queue in src/runtime/mainthread-darwin.c (M09).
    let main_thread_runtime = runtime_symbols.prefix("tsuzuri_mainthread_");
    // `Gpu.request Gpu.WebGpu` loads a WebGPU library at run time in src/runtime/gpu.c, and `Gpu.Vulkan` and
    // `Gpu.Auto` add the Vulkan backend of src/runtime/gpu-vulkan.c to it (F09 Phases 2 and 3).
    let gpu_runtime = options.target == Target::Native && runtime_symbols.prefix("tsuzuri_gpu_");
    let gpu_source = if gpu_runtime {
        let ir_probe = direct_sections
            .as_ref()
            .and_then(|secs| secs.last().map(String::as_str))
            .unwrap_or(&text);
        llvm::gpu_runtime_source(ir_probe)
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
            ("declare void @tsuzuri_gpu_", "GPU devices"),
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
        && (match &direct_sections {
            Some(secs) => secs.iter().any(|s| llvm::has_recursion(s)),
            None => llvm::has_recursion(&text),
        } || tzroutine_runtime);
    // TZ10 Phase 2: an executable that spawns stops a tzroutine that runs generated code without a
    // check with SIGURG (macOS and Linux). The generated code goes into its own section, which tells
    // the signal handler where it may stop a thread; the runtime is built with the handler. Objects
    // and libraries leave the host's signals alone (as stack.c does), and the fast backend cannot place
    // a function in a section: both keep the checks of Phase 1 only.
    let async_preempt =
        stack_runtime && tzroutine_runtime && !explicit_fast && llvm::spawns(module);
    if async_preempt {
        auto_fast = false;
    }
    if async_preempt && let Some(secs) = direct_sections.take() {
        text = secs.concat();
    }
    // M10: the scheduler of an Objective-C image runs each tzroutine inside an autorelease pool of
    // the thread that runs it. Only the compiler writes the module flag that `uses_objc` reads, so
    // the runtime of every other program is the object that it was.
    let objc_pools = tzroutine_runtime
        && options.target == Target::Native
        && match &direct_sections {
            Some(secs) => secs.last().is_some_and(|s| objc_pools_runtime(s, platform)),
            None => objc_pools_runtime(&text, platform),
        };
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
    let backtrace_needle = format!("{}\n", llvm::BACKTRACE_DECLARATION);
    let backtrace_runtime = options.emit == Emit::Executable
        && match &direct_sections {
            Some(secs) => secs.iter().any(|s| s.contains(&backtrace_needle)),
            None => text.contains(&backtrace_needle),
        };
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
    // M12 Phase 2: only an Apple target has CAMetalLayer, as for MainThread above.
    let gpu_surface = runtime_symbols.prefix("tsuzuri_gpu_surface_");
    if gpu_surface && options.target.is_wasm() {
        return Err(driver_error_of(
            DiagnosticKind::WasmGpuSurfaceUnsupported,
            GPU_SURFACE_WASM_MESSAGE,
        ));
    }
    if gpu_surface
        && !platform.mach_o()
        && options.target == Target::Native
        && options.emit != Emit::Llvm
    {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            GPU_SURFACE_NATIVE_MESSAGE,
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
    if explicit_fast && windows_trap_object {
        return Err(driver_error_of(
            DiagnosticKind::FastBackendUnsupportedConstruct,
            "the fast backend cannot merge the Windows trap/domain C runtime into a single COFF object; build an executable or use --backend llvm",
        ));
    }
    if windows_trap_object {
        auto_fast = false;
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
    // Stage the BOLT `.fdata` profile and locate `llvm-bolt` before compiling or checking the cache.
    let staged_bolt = profile::prepare_bolt(bolt, &temporary.path)?;
    let staged_sidecar = temporary.path.join("sites.json");
    let staged_overflow = temporary.path.join("overflow.json");
    let staged_dwarf = temporary.path.join("symbols.dwarf");
    // PB23: the record of the unit objects that a `--debug-map` executable names, and whether this build is one.
    let staged_objects = temporary.path.join("debug-objects.json");
    let mut debug_map = false;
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
    let has_cache_root = crate::cache::default_root().is_some();
    let clang_identity: Option<Arc<crate::cache::ToolIdentity>> = if options.cache
        && (has_cache_root || crate::runtime_cache::prebuilt_possible())
        && !matches!(options.emit, Emit::Llvm | Emit::Header | Emit::Bitcode)
        && !options.emit.is_kernel()
    {
        let pre = PRE_ANALYSIS_CLANG_IDENTITY
            .with(|slot| slot.borrow_mut().take())
            .and_then(|(cpu, id)| (cpu == options.cpu).then_some(id));
        match pre {
            Some(identity) => Some(Arc::new(identity)),
            None => match crate::cache::tool_identity("TSUZURI_CLANG", "clang", options.cpu) {
                Ok(identity) => Some(Arc::new(identity)),
                Err(error) => {
                    messages.push(format!("runtime object cache disabled: {error}"));
                    None
                }
            },
        }
    } else {
        PRE_ANALYSIS_CLANG_IDENTITY.with(|slot| *slot.borrow_mut() = None);
        None
    };
    let cache = if options.cache
        && !matches!(options.emit, Emit::Header | Emit::Bitcode)
        && !options.emit.is_spirv()
        && links.is_cacheable()
    {
        let prepared = (|| -> io::Result<_> {
            let root = crate::cache::default_root()
                .ok_or_else(|| io::Error::other("no cache directory is configured"))?;
            let bolt_key = staged_bolt.as_ref().map(|bolt| {
                let (tag, bytes) = bolt.cache_field();
                (tag, bytes, bolt.tool())
            });
            let key = match &direct_sections {
                Some(secs) => {
                    let refs: Vec<&str> = secs.iter().map(String::as_str).collect();
                    crate::cache::build_key_chunks(
                        project,
                        options,
                        action,
                        &refs,
                        key_output,
                        links,
                        clang_identity.as_deref(),
                        staged_profile
                            .as_ref()
                            .map(profile::PreparedProfile::cache_field),
                        bolt_key,
                        staged_resources.as_ref().map(|(_, bytes)| bytes.as_slice()),
                    )?
                }
                None => crate::cache::build_key(
                    project,
                    options,
                    action,
                    &text,
                    key_output,
                    links,
                    clang_identity.as_deref(),
                    staged_profile
                        .as_ref()
                        .map(profile::PreparedProfile::cache_field),
                    bolt_key,
                    staged_resources.as_ref().map(|(_, bytes)| bytes.as_slice()),
                )?,
            };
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
            // PB23: the executable of this entry names objects of the unit cache. While they are the files that it
            // was linked from, the entry is this build; after that it is removed, so that the build stores its own.
            Ok(Some(artifact))
                if options.debug_map
                    && debug_map::holds_record(
                        &artifact,
                        cache_paths.keys().map(String::as_str),
                    ) =>
            {
                if debug_map::alive(&artifact.files[debug_map::OBJECTS].bytes) {
                    cache_paths.remove("dwarf");
                    cache_paths.insert(debug_map::OBJECTS.to_owned(), staged_objects.clone());
                    debug_map = true;
                    cached = Some(artifact);
                } else if let Err(error) = cache.remove(key) {
                    messages.push(format!("build cache cleanup failed: {error}"));
                }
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
    } else if matches!(options.emit, Emit::Llvm | Emit::Header) || options.emit.is_wgsl() {
        fs::write(&artifact, text).map_err(|error| io_error("write output", &artifact, error))?;
    } else if let Some(module) = spirv {
        fs::write(&artifact, module).map_err(|error| io_error("write output", &artifact, error))?;
    } else {
        // The C names that a shared library exports, read from the IR before it is written.
        let shared_symbols = (options.emit == Emit::Shared)
            .then(|| shared_exports(&text, module, options.trap_return));
        let merge_debug_ir = platform.mach_o()
            && options.debug_info
            && native_runtime
            && options.emit == Emit::Object;
        // Bitcode is one file, so its C runtime is merged as IR too (PR08 D4).
        let merge_runtime_ir = merge_debug_ir || options.emit == Emit::Bitcode;
        let runtime_object = temporary.path.join(if windows_trap_object {
            "runtime.bc"
        } else {
            "runtime.o"
        });
        let stack_source = temporary.path.join("stack.c");
        let stack_object = temporary.path.join(if options.cache && options.debug_info {
            "stack-debug.o"
        } else {
            "stack.o"
        });
        let backtrace_source = temporary.path.join("backtrace.c");
        let backtrace_object = temporary.path.join(if options.cache && options.debug_info {
            "backtrace-debug.o"
        } else {
            "backtrace.o"
        });
        let report_object = temporary.path.join(format!("{REPORT_UNIT}.o"));
        let wasi_object = temporary.path.join("wasi.o");
        let single_object = temporary.path.join("tzroutine-single.o");
        let jspi_object = temporary.path.join("tzroutine-jspi.o");
        let threads_object = temporary.path.join("threads.o");
        let native_c_cfg = NativeCConfig {
            options,
            platform,
            macos_choice,
            merge_runtime_ir,
            windows_trap_object,
            gc_sections,
            os_runtime,
            net_runtime,
            gpu_runtime,
            gpu_source: &gpu_source,
            trap_runtime,
            cpu_runtime,
            io_runtime,
            arguments_runtime,
            tzroutine_runtime,
            main_thread_runtime,
            stack_runtime,
            report_runtime,
            no_blocking_hooks: options.emit == Emit::Executable
                && !tzroutine_runtime
                && links.is_empty()
                && sys_libraries.is_empty()
                && sys_frameworks.is_empty()
                && (io_runtime || os_runtime || net_runtime || gpu_runtime),
            async_preempt,
            objc_pools,
            os_version_runtime,
            executable_path_runtime,
            map_runtime,
        };
        let runtime_specs = build_runtime_job_specs(
            &RuntimeJobsPlan {
                options,
                platform,
                macos_choice,
                f16,
                fma,
                x86_simd,
                runtime_objects,
                allow_numeric_partition,
                runtime_symbols: &runtime_symbols,
                native_runtime,
                merge_runtime_ir,
                native_c: &native_c_cfg,
                runtime_object: &runtime_object,
                backtrace_runtime,
                backtrace_object: &backtrace_object,
                stack_runtime,
                stack_object: &stack_object,
                report_runtime,
                report_object: &report_object,
                wasi_runtime,
                wasi_command,
                wasi_exit_code: llvm::exit_code_entry(module),
                arguments_runtime,
                os_version_runtime,
                executable_path_runtime,
                map_runtime,
                wasi_object: &wasi_object,
                tzroutine_single,
                single_object: &single_object,
                tzroutine_jspi,
                jspi_object: &jspi_object,
                threads_object: &threads_object,
            },
            &temporary.path,
        )?;
        let numeric_objects: Vec<PathBuf> = runtime_specs
            .iter()
            .filter(|spec| spec.stage == RuntimeJobStage::PreUnit)
            .map(|spec| spec.output.clone())
            .collect();
        let mut runtime_jobs = RuntimeJobs::start(
            runtime_specs,
            temporary.path.clone(),
            clang_identity.clone(),
        );
        runtime_jobs.run_pre_unit_if_serial()?;
        let mut unit_messages = Vec::new();
        let stage2 = (|| -> Result<_, Diagnostic> {
            let mut ir = temporary.path.join("module.ll");
            let mut stage2_debug_map = debug_map;
            let split_facts = units::Facts {
                stable_trap_sites: stable_traps,
                ..facts
            };
            let pre_lto_ir_len = direct_sections
                .as_ref()
                .map_or(text.len(), |secs| secs.iter().map(String::len).sum());
            let clang_for_lto = tool("TSUZURI_CLANG", "clang");
            let auto_thinlto = !simd_single_module
                && !domain
                && !explicit_fast
                && !auto_fast
                && !options.lto_explicit
                && !options.debug_info
                && options.lto == LtoMode::Full
                && matches!(options.optimization, OptLevel::O2 | OptLevel::O3)
                && pre_lto_ir_len >= units::AUTO_THINLTO_MIN_BYTES
                && is_llvm_clang_tool()
                && units::thinlto_eligible(
                    BuildOptions {
                        lto: LtoMode::Thin,
                        ..options
                    },
                    platform,
                    profile,
                    split_facts,
                )
                && linker_supports_thinlto(platform, options.target, &clang_for_lto)
                && (options.target != Target::Wasm32 || wasm_ld_supports_auto_thinlto());
            let effective_lto = if simd_single_module {
                LtoMode::Full
            } else if auto_thinlto {
                LtoMode::Thin
            } else {
                options.lto
            };
            let effective_options = BuildOptions {
                lto: effective_lto,
                ..options
            };
            if auto_thinlto {
                if let Some(secs) = direct_sections.take() {
                    text = secs.concat();
                }
                prune::strip_unroll_enable_hints_in_place(&mut text);
            }
            // The attributes make a host's inliner accept the functions, and for `+simd128` keep the SIMD of a function
            // through the link. A WebAssembly function without SIMD carries none: it inlines without them.
            if (options.emit == Emit::Bitcode || effective_lto == LtoMode::Thin)
                && (options.target == Target::Native || options.wasm_simd)
            {
                text = bitcode_ir(
                    &text,
                    effective_options,
                    platform,
                    macos_choice,
                    f16,
                    fma,
                    &temporary.path,
                    clang_identity.as_deref(),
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
            let mut text = match &staged_profile {
                Some(staged) if staged.instruments_wasm() => profile::wasm_instrumented_ir(text),
                _ => text,
            };
            let object = temporary.path.join("module.o");
            // A native `-O0` executable or object, or a wasm32 module, is built from codegen units (PB07), unless the text
            // has a form that a unit cannot hold.
            let mut unit_objects: Option<Vec<PathBuf>> = None;
            // What a relocatable object of the units makes local again.
            let mut unit_symbols: Vec<String> = Vec::new();
            let effective_ir_len = direct_sections
                .as_ref()
                .map_or(text.len(), |secs| secs.iter().map(String::len).sum());
            let can_split_units = !simd_single_module
                && !domain
                && units::eligible(options, platform, profile, split_facts)
                && units::wanted(codegen_mode, effective_ir_len);
            let can_split_thinlto = !simd_single_module
                && !domain
                && units::thinlto_eligible(effective_options, platform, profile, split_facts);
            let mut used_fast = explicit_fast;
            if explicit_fast {
                let multivalue = if options.target == Target::Wasm32 {
                    runtime_jobs.wait_pre_unit()?;
                    Some(wasm_multivalue(&numeric_objects)?)
                } else {
                    None
                };
                if can_split_units {
                    let names: BTreeSet<&str> = module
                        .functions
                        .iter()
                        .map(|function| function.module.as_str())
                        .filter(|name| !name.starts_with('$'))
                        .collect();
                    let names: Vec<&str> = names.into_iter().collect();
                    let backend = units::CompileBackend::Fast {
                        platform,
                        wasm_multivalue: multivalue,
                        cache_enabled: options.cache && has_cache_root,
                    };
                    let built = match &direct_sections {
                        Some(secs) => {
                            let refs: Vec<&str> = secs.iter().map(String::as_str).collect();
                            units::build_sections_with_backend(
                                &refs,
                                &names,
                                &temporary.path,
                                backend,
                                None,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )?
                        }
                        None => {
                            let entry = if options.emit == Emit::Executable {
                                Entry::Console
                            } else {
                                Entry::Library
                            };
                            let reachability = llvm::concurrency_reachability_flags(
                                module,
                                entry,
                                options.target.is_wasm(),
                                entry == Entry::Console,
                                &text,
                            );
                            let reachability = (!reachability.is_empty()).then_some(&reachability);
                            units::build_with_options(
                                &text,
                                &names,
                                &temporary.path,
                                backend,
                                None,
                                reachability,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )?
                        }
                    };
                    if let Some(built) = built {
                        unit_symbols = built.localize;
                        // PB23: linked from the unit cache, the objects are there when a debugger asks for them. The
                        // units of `--lto thin` are bitcode, whose native objects the linker makes and drops, and a
                        // link input may hold DWARF of its own, which nothing here keeps or watches: both builds
                        // write the `.dwarf`.
                        let linkable = built
                            .cached
                            .as_deref()
                            .filter(|_| options.debug_map && can_split_units && links.is_empty())
                            .and_then(debug_map::linkable);
                        stage2_debug_map = linkable.is_some();
                        unit_objects = Some(linkable.unwrap_or(built.objects));
                    }
                }
                if unit_objects.is_none() {
                    if let Some(secs) = direct_sections.take() {
                        text = secs.concat();
                    }
                    let max_threads =
                        crate::parallel::Parallelism::command_line().workers(usize::MAX, 1);
                    let permit = runtime_jobs.acquire_slots_up_to_timed(max_threads);
                    let parallelism = match &permit {
                        Some(guard) => crate::parallel::Parallelism::fixed(guard.count()),
                        None => crate::parallel::Parallelism::command_line(),
                    };
                    if let Some(mv) = multivalue {
                        translate_fast_wasm_with(&text, mv, &object, parallelism)?;
                    } else {
                        translate_fast_with(&text, platform, &object, parallelism)?;
                    }
                }
            } else if auto_fast {
                let multivalue = if options.target == Target::Wasm32 {
                    runtime_jobs.wait_pre_unit()?;
                    Some(wasm_multivalue(&numeric_objects)?)
                } else {
                    None
                };
                if can_split_units {
                    let names: BTreeSet<&str> = module
                        .functions
                        .iter()
                        .map(|function| function.module.as_str())
                        .filter(|name| !name.starts_with('$'))
                        .collect();
                    let names: Vec<&str> = names.into_iter().collect();
                    let backend = units::CompileBackend::Fast {
                        platform,
                        wasm_multivalue: multivalue,
                        cache_enabled: options.cache && has_cache_root,
                    };
                    let started = crate::timings::start();
                    let built = crate::timings::without_timings(|| match &direct_sections {
                        Some(secs) => {
                            let refs: Vec<&str> = secs.iter().map(String::as_str).collect();
                            units::build_sections_with_backend(
                                &refs,
                                &names,
                                &temporary.path,
                                backend,
                                None,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )
                        }
                        None => {
                            let entry = if options.emit == Emit::Executable {
                                Entry::Console
                            } else {
                                Entry::Library
                            };
                            let reachability = llvm::concurrency_reachability_flags(
                                module,
                                entry,
                                options.target.is_wasm(),
                                entry == Entry::Console,
                                &text,
                            );
                            let reachability = (!reachability.is_empty()).then_some(&reachability);
                            units::build_with_options(
                                &text,
                                &names,
                                &temporary.path,
                                backend,
                                None,
                                reachability,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )
                        }
                    });
                    if let Ok(Some(built)) = built {
                        crate::timings::finish("tool.backend.fast", started);
                        unit_symbols = built.localize;
                        unit_objects = Some(built.objects);
                        used_fast = true;
                    }
                }
                if !used_fast {
                    if let Some(secs) = direct_sections.take() {
                        text = secs.concat();
                    }
                    let max_threads =
                        crate::parallel::Parallelism::command_line().workers(usize::MAX, 1);
                    let permit = runtime_jobs.acquire_slots_up_to_timed(max_threads);
                    let parallelism = match &permit {
                        Some(guard) => crate::parallel::Parallelism::fixed(guard.count()),
                        None => crate::parallel::Parallelism::command_line(),
                    };
                    let started = crate::timings::start();
                    let translated = crate::timings::without_timings(|| {
                        if let Some(mv) = multivalue {
                            translate_fast_wasm_with(&text, mv, &object, parallelism)
                        } else {
                            translate_fast_with(&text, platform, &object, parallelism)
                        }
                    });
                    drop(permit);
                    if translated.is_ok() {
                        crate::timings::finish("tool.backend.fast", started);
                        used_fast = true;
                    } else {
                        let _ = fs::remove_file(&object);
                    }
                }
            }
            if !used_fast {
                // A program with failure domains is instrumented like `--trap-mode return`, which is one module.
                if can_split_units || can_split_thinlto {
                    let mut args: Vec<OsString> =
                        ["-x", "ir", "-Wno-override-module", UNROLL_REPORT_OFF]
                            .into_iter()
                            .map(OsString::from)
                            .collect();
                    args.push(options.optimization.flag().into());
                    if can_split_thinlto {
                        args.push("-flto=thin".into());
                    }
                    if let Some(staged) = &staged_profile {
                        args.extend(staged.args().into_iter().map(OsStr::to_owned));
                    }
                    if options.debug_info {
                        args.push("-g".into());
                    }
                    if options.target.is_wasm() {
                        args.extend(wasm_target_args(&options));
                    } else {
                        args.extend(compile_args(platform, macos_choice));
                        args.extend(
                            selector_args(platform, options.optimization != OptLevel::O0)
                                .iter()
                                .map(OsString::from),
                        );
                        if options.cpu == Cpu::Native {
                            args.extend(
                                native_ir_cpu_args(platform.arch_name(), f16, fma)?
                                    .into_iter()
                                    .chain(x86_simd_cpu_flags(x86_simd).iter().copied())
                                    .map(OsString::from),
                            );
                        }
                        if gc_sections && !platform.mach_o() {
                            args.extend(
                                ["-ffunction-sections", "-fdata-sections"].map(OsString::from),
                            );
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
                    let base_unit_hint = cross_hint(
                        platform,
                        "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable",
                    );
                    let unit_hint = match &staged_profile {
                        Some(staged) => staged.hint(base_unit_hint),
                        None => base_unit_hint,
                    };
                    let backend = units::CompileBackend::Clang {
                        clang: tool("TSUZURI_CLANG", "clang"),
                        args,
                        hint: unit_hint,
                        identity: clang_identity.as_deref(),
                        profile: staged_profile.as_ref(),
                    };
                    let bucket_caps =
                        can_split_thinlto.then(|| units::thinlto_buckets(effective_ir_len));
                    let built = match &direct_sections {
                        Some(secs) => {
                            let refs: Vec<&str> = secs.iter().map(String::as_str).collect();
                            units::build_sections_with_backend(
                                &refs,
                                &names,
                                &temporary.path,
                                backend,
                                bucket_caps,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )?
                        }
                        None => {
                            let entry = if options.emit == Emit::Executable {
                                Entry::Console
                            } else {
                                Entry::Library
                            };
                            let reachability = llvm::concurrency_reachability_flags(
                                module,
                                entry,
                                options.target.is_wasm(),
                                entry == Entry::Console,
                                &text,
                            );
                            let reachability = (!reachability.is_empty()).then_some(&reachability);
                            units::build_with_options(
                                &text,
                                &names,
                                &temporary.path,
                                backend,
                                bucket_caps,
                                reachability,
                                runtime_jobs.slots(),
                                &mut unit_messages,
                            )?
                        }
                    };
                    if let Some(built) = built {
                        unit_symbols = built.localize;
                        // PB23: linked from the unit cache, the objects are there when a debugger asks for them. The
                        // units of `--lto thin` are bitcode, whose native objects the linker makes and drops, and a
                        // link input may hold DWARF of its own, which nothing here keeps or watches: both builds
                        // write the `.dwarf`.
                        let linkable = built
                            .cached
                            .as_deref()
                            .filter(|_| options.debug_map && can_split_units && links.is_empty())
                            .and_then(debug_map::linkable);
                        stage2_debug_map = linkable.is_some();
                        unit_objects = Some(linkable.unwrap_or(built.objects));
                    }
                }
                if unit_objects.is_none() {
                    if let Some(secs) = direct_sections.take() {
                        text = secs.concat();
                    }
                    fs::write(&ir, &text).map_err(|error| io_error("write LLVM IR", &ir, error))?;
                }
            }
            // The Clang run that links the units reads their objects; a debug build on macOS links in a step of its own,
            // after which dsymutil reads the objects again, so the objects stay where they are until the end of the build.
            let units_linked_by_clang = unit_objects.is_some()
                && options.emit == Emit::Executable
                && dwarf_sidecar.is_none();
            let relative_thinlto_units = effective_lto == LtoMode::Thin && unit_objects.is_some();
            let module_input: OsString = match &unit_objects {
                Some(objects) if relative_thinlto_units => {
                    units::relative_response_file(objects, &temporary.path)?
                }
                Some(objects) => units::response_file(objects, &temporary.path)?,
                None => object.clone().into_os_string(),
            };
            // The fast backend writes no IR to merge: its object joins the C runtime in the relocatable link below,
            // which on macOS leaves a debug map in place of the DWARF.
            if used_fast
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
            if native_runtime && merge_runtime_ir {
                let runtime_source = temporary.path.join("runtime.c");
                let source = native_c_source(&native_c_cfg);
                fs::write(&runtime_source, &source)
                    .map_err(|error| io_error("write C runtime", &runtime_source, error))?;
                let mut runtime = Command::new(tool("TSUZURI_CLANG", "clang"));
                runtime
                    .args(native_c_args(&native_c_cfg)?)
                    .arg(&runtime_source)
                    .arg("-o")
                    .arg(&runtime_object);
                collect_message(
                    &mut unit_messages,
                    run_tool(
                        &mut runtime,
                        &cross_hint(
                            platform,
                            "native runtime requires Clang and the platform C/OS SDK headers",
                        ),
                    )?,
                );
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
                    &mut unit_messages,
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
            if stack_runtime && !options.debug_info {
                fs::write(&stack_source, include_str!("runtime/stack.c"))
                    .map_err(|error| io_error("write stack runtime", &stack_source, error))?;
            }
            if backtrace_runtime && !options.debug_info {
                fs::write(&backtrace_source, include_str!("runtime/backtrace.c")).map_err(
                    |error| io_error("write backtrace runtime", &backtrace_source, error),
                )?;
            }
            Ok((
                effective_lto,
                effective_options,
                ir,
                object,
                unit_objects,
                unit_symbols,
                used_fast,
                units_linked_by_clang,
                relative_thinlto_units,
                module_input,
                stage2_debug_map,
            ))
        })();
        let (
            effective_lto,
            effective_options,
            ir,
            object,
            unit_objects,
            unit_symbols,
            used_fast,
            units_linked_by_clang,
            relative_thinlto_units,
            module_input,
            stage2_debug_map,
        ) = match stage2 {
            Ok(output) => output,
            Err(error) => return Err(runtime_jobs.fail_stage2(error)),
        };
        debug_map = stage2_debug_map;
        runtime_jobs.run_post_unit_if_serial(&mut unit_messages, &mut messages)?;
        let final_clang_needs_runtime =
            (options.emit == Emit::Executable && dwarf_sidecar.is_none()) || windows_trap_object;
        // PB47 Phase 2 (D4): when a sidecar-less native single-module optimized build has pending
        // background runtime compiles, overlap `module.ll -> module.o` with those runtime compiles
        // under the shared `SlotPool`, then link `module.o` with the completed runtime objects.
        // Warm runtime builds (`!has_pending_compiles()`) keep the single combined Clang run.
        let split_single_module_compile = final_clang_needs_runtime
            && options.target == Target::Native
            && options.emit == Emit::Executable
            && dwarf_sidecar.is_none()
            && !used_fast
            && unit_objects.is_none()
            && !options.debug_info
            && options.optimization != OptLevel::O0
            && staged_profile.is_none()
            && runtime_jobs.has_pending_compiles();
        if split_single_module_compile {
            let mut compile_module = Command::new(tool("TSUZURI_CLANG", "clang"));
            compile_module
                .args(["-x", "ir", "-Wno-override-module", UNROLL_REPORT_OFF])
                .arg(options.optimization.flag())
                .args(compile_args(platform, macos_choice));
            if options.cpu == Cpu::Native {
                compile_module
                    .args(native_ir_cpu_args(platform.arch_name(), f16, fma)?)
                    .args(x86_simd_cpu_flags(x86_simd));
            }
            if gc_sections && !platform.mach_o() {
                compile_module.args(["-ffunction-sections", "-fdata-sections"]);
            }
            compile_module
                .args(no_sdk_args(platform))
                .arg("-c")
                .arg(&ir)
                .arg("-o")
                .arg(&object);
            let compile_hint = linker_hint(cross_hint(
                platform,
                "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable",
            ));
            let permit = runtime_jobs.acquire_slot_timed();
            let compile_result = run_tool(&mut compile_module, &compile_hint);
            drop(permit);
            let compile_output = runtime_jobs
                .finish(&mut unit_messages, Some(compile_result), &mut messages)?
                .expect("split single-module compile output");
            collect_message(&mut messages, compile_output);
        } else if final_clang_needs_runtime {
            runtime_jobs.finish(&mut unit_messages, None, &mut messages)?;
        }
        let raw_clang = tool("TSUZURI_CLANG", "clang");
        let mut clang = Command::new(if relative_thinlto_units {
            units::anchored(&raw_clang)
        } else {
            raw_clang
        });
        if relative_thinlto_units {
            clang.current_dir(&temporary.path);
        }
        if unit_objects.is_some() || split_single_module_compile {
            // The units (or split single-module object) are compiled already: the link reads their
            // objects, and the compile options that no object needs stay out of it.
            clang.arg(options.optimization.flag());
        } else if !used_fast {
            clang
                .arg("-x")
                .arg("ir")
                .arg("-Wno-override-module")
                .arg(UNROLL_REPORT_OFF)
                .arg(options.optimization.flag());
        }
        if let Some(staged) = &staged_profile {
            clang.args(staged.link_args(relative_thinlto_units));
        }
        if options.debug_info {
            clang.arg("-g");
        }
        if options.target.is_wasm() {
            clang.args(wasm_target_args(&options));
        } else {
            clang.args(compile_args(platform, macos_choice));
            if unit_objects.is_none() && !split_single_module_compile && !used_fast {
                clang.args(selector_args(
                    platform,
                    options.optimization != OptLevel::O0,
                ));
            }
            if options.cpu == Cpu::Native {
                clang.args(native_ir_cpu_args(platform.arch_name(), f16, fma)?);
                clang.args(x86_simd_cpu_flags(x86_simd));
            }
            if gc_sections && !platform.mach_o() {
                clang.args(["-ffunction-sections", "-fdata-sections"]);
            }
            // The run that links reads the target's libraries; a compile of IR alone reads none.
            if options.emit == Emit::Executable && dwarf_sidecar.is_none() {
                let clang_prog = tool("TSUZURI_CLANG", "clang");
                let thinlto_args = thinlto_native_link_args(
                    effective_options,
                    platform,
                    &clang_prog,
                    unit_objects.is_some(),
                    staged_profile
                        .as_ref()
                        .map(profile::PreparedProfile::cache_field),
                );
                isolate_linker_tmp(&mut clang, &temporary.path, &thinlto_args)?;
                clang
                    .args(sdk_args(platform)?)
                    .args(final_link_args(platform)?)
                    .args(&thinlto_args)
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
                // On Windows Arm64 MSVC, Microsoft link.exe inserts 3 zero padding bytes between
                // `.lprfn$A` and `.lprfn$M`, corrupting LLVM's profile runtime on exit
                // (rust-lang/rust#156675, llvm/llvm-project#243922). Prefer lld-link when present.
                if platform.msvc()
                    && platform.aarch64()
                    && staged_profile
                        .as_ref()
                        .is_some_and(profile::PreparedProfile::instruments)
                    && !thinlto_args.iter().any(|arg| arg == "-fuse-ld=lld")
                    && has_lld_link_for_msvc(&clang_prog)
                {
                    clang.arg("-fuse-ld=lld");
                }
                if platform.linux() && (options.emit_relocs || staged_bolt.is_some()) {
                    clang.arg("-Wl,--emit-relocs");
                }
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
            clang.arg(if used_fast || split_single_module_compile {
                &object
            } else {
                &ir
            });
        }
        let single_out_path = if matches!(options.emit, Emit::Wasm | Emit::Shared)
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
        };
        let single_simd_dump = if options.wasm_simd
            && options.optimization != OptLevel::O0
            && !used_fast
            && unit_objects.is_none()
            && matches!(options.emit, Emit::Wasm | Emit::Object)
        {
            let dir = temporary.path.join("narrow-shift-dump");
            fs::create_dir_all(&dir)
                .map_err(|error| io_error("create narrow-shift dump directory", &dir, error))?;
            clang.args([
                "-mllvm".into(),
                format!("-ir-dump-directory={}", dir.display()).into(),
                "-mllvm".into(),
                "-print-after=constmerge".into(),
                "-mllvm".into(),
                "-print-module-scope".into(),
            ] as [OsString; 6]);
            Some(dir)
        } else {
            None
        };
        clang.arg("-o").arg(single_out_path);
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
            if relative_thinlto_units {
                links.absolutize().add_to(&mut clang, link_extras)?;
            } else {
                links.add_to(&mut clang, link_extras)?;
            }
            if let Some((res_path, _)) = &staged_resources {
                clang.args(["-x", "none"]).arg(res_path);
            }
        }
        if options.emit == Emit::Executable
            && let Some(pdb) = &pdb
        {
            let pdb_published = if relative_thinlto_units && !pdb.is_absolute() {
                env::current_dir().map_or_else(|_| pdb.clone(), |cwd| cwd.join(pdb))
            } else {
                pdb.clone()
            };
            clang.args(pdb_link_args(&staged_pdb, &pdb_published, &temporary.path)?);
        }
        if used_fast
            && unit_objects.is_none()
            && (options.emit == Emit::Object || options.target.is_wasm() || dwarf_sidecar.is_some())
        {
            if !final_clang_needs_runtime {
                runtime_jobs.finish(&mut unit_messages, None, &mut messages)?;
            }
            // The translated object is the output, and with the C runtime it is merged below; or it is
            // what the debug link below or the link of the module reads, so that no compile of it remains.
            if options.emit == Emit::Object && !native_runtime {
                fs::rename(&object, &artifact)
                    .map_err(|error| io_error("write object", &artifact, error))?;
            }
        } else if unit_objects.is_some() && !units_linked_by_clang {
            if !final_clang_needs_runtime {
                runtime_jobs.finish(&mut unit_messages, None, &mut messages)?;
            }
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
            let clang_output = if final_clang_needs_runtime {
                run_tool(&mut clang, &clang_hint).map_err(|error| match &staged_profile {
                    Some(staged) => staged.clang_error(error),
                    None => error,
                })?
            } else {
                let permit = runtime_jobs.acquire_slot_timed();
                let clang_result =
                    run_tool(&mut clang, &clang_hint).map_err(|error| match &staged_profile {
                        Some(staged) => staged.clang_error(error),
                        None => error,
                    });
                drop(permit);
                runtime_jobs
                    .finish(&mut unit_messages, Some(clang_result), &mut messages)?
                    .expect("final clang output")
            };
            collect_message(
                &mut messages,
                match &staged_profile {
                    Some(staged) => staged.clang_output(clang_output),
                    None => clang_output,
                },
            );
            if let Some(dump_dir) = &single_simd_dump {
                rewrite_wasm_simd_single_if_needed(
                    dump_dir,
                    &temporary.path,
                    single_out_path,
                    options,
                    platform,
                    &mut messages,
                )?;
            }
            if options.emit == Emit::Bitcode {
                lto::check_bitcode(&artifact, &tool("TSUZURI_CLANG", "clang"))?;
            }
            if let Some(bolt) = &staged_bolt {
                bolt.optimize(
                    &artifact,
                    &temporary.path,
                    options.debug_info,
                    &mut messages,
                )?;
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
            // PB23: the times of the objects are read before the link. Should another build replace an object
            // meanwhile, the debug map has the later time and the record the earlier one, so the record is dead
            // and the next build links again; read after the link, the record would agree with a file that the
            // debug map does not name.
            let record = debug_map
                .then(|| debug_map::record(unit_objects.as_deref().unwrap_or_default()).ok())
                .flatten();
            let clang_prog = tool("TSUZURI_CLANG", "clang");
            let mut linker = Command::new(if relative_thinlto_units {
                units::anchored(&clang_prog)
            } else {
                clang_prog.clone()
            });
            if relative_thinlto_units {
                linker.current_dir(&temporary.path);
            }
            let thinlto_args = thinlto_native_link_args(
                effective_options,
                platform,
                &clang_prog,
                unit_objects.is_some(),
                staged_profile
                    .as_ref()
                    .map(profile::PreparedProfile::cache_field),
            );
            isolate_linker_tmp(&mut linker, &temporary.path, &thinlto_args)?;
            linker
                .args(target_args(platform, macos_choice))
                .args(sdk_args(platform)?)
                .args(final_link_args(platform)?)
                .args(&thinlto_args)
                .arg(&module_input)
                .args(["-g", "-lm"]);
            // The link of an instrumented program reads Clang's profile runtime, and ThinLTO
            // profile-use links propagate the staged profile flag to the linker.
            if let Some(staged) = staged_profile
                .as_ref()
                .filter(|staged| staged.instruments() || relative_thinlto_units)
            {
                linker.args(staged.link_args(relative_thinlto_units));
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
            if relative_thinlto_units {
                links.absolutize().add_to(&mut linker, link_extras)?;
            } else {
                links.add_to(&mut linker, link_extras)?;
            }
            linker.arg("-o").arg(&artifact);
            let base_link_hint = linker_hint(cross_hint(
                platform,
                "native debug executables require the Clang linker",
            ));
            let debug_link_hint = match &staged_profile {
                Some(staged) => staged.hint(base_link_hint),
                None => base_link_hint,
            };
            let linked =
                run_tool(&mut linker, &debug_link_hint).map_err(|error| match &staged_profile {
                    Some(staged) => staged.clang_error(error),
                    None => error,
                })?;
            // The link of an instrumented program is where Apple's linker notes the alignment of the profile sections.
            collect_message(
                &mut messages,
                match &staged_profile {
                    Some(staged) => staged.clang_output(linked),
                    None => linked,
                },
            );
            // PB23: the debug map of the executable names the objects of the units in the cache, with the times
            // that the record keeps; no dsymutil runs and no `.dwarf` is written.
            if let Some(record) = record {
                fs::write(&staged_objects, record)
                    .map_err(|error| io_error("write debug map record", &staged_objects, error))?;
                cache_paths.remove("dwarf");
                cache_paths.insert(debug_map::OBJECTS.to_owned(), staged_objects.clone());
            } else {
                debug_map = false;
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
            let raw_wld = tool("TSUZURI_WASM_LD", "wasm-ld");
            let mut base_args: Vec<OsString> = Vec::new();
            for obj in &numeric_objects {
                base_args.push(obj.as_os_str().to_owned());
            }
            base_args.extend([
                "--no-entry".into(),
                "--stack-first".into(),
                "-z".into(),
                format!("stack-size={stack_size}").into(),
                format!("--max-memory={max_memory}").into(),
            ]);
            if options.target == Target::Wasm64 {
                base_args.push("-mwasm64".into());
            }
            if options.wasm_threads {
                base_args.extend(
                    [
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
                    ]
                    .into_iter()
                    .map(OsString::from),
                );
                base_args.push(threads_object.as_os_str().to_owned());
            }
            if stack_checks && options.wasm_threads {
                base_args.extend([
                    "--export=tsuzuri_stack_base".into(),
                    "--export=tsuzuri_stack_top".into(),
                ]);
            }
            if tzroutine_single {
                base_args.push(single_object.as_os_str().to_owned());
            }
            // TZ09: the glue starts a G with tsuzuri_tz_entry and fires the timers with tsuzuri_tz_fire.
            if tzroutine_jspi {
                base_args.push(jspi_object.as_os_str().to_owned());
                base_args.extend([
                    "--export=tsuzuri_tz_entry".into(),
                    "--export=tsuzuri_tz_fire".into(),
                ]);
            }
            if !options.debug_info {
                base_args.push("--strip-all".into());
            }
            if debug_import {
                base_args.push("--export-memory".into());
            }
            if callback_table {
                base_args.push("--export-table".into());
            }
            let export_memory = llvm::uses_host_abi(module)
                || io_runtime
                || os_runtime
                || (options.wasm_net && net_runtime)
                || options.allocator == llvm::Allocator::Counting;
            // PM26: omit `tsuzuri_alloc`/`tsuzuri_free` exports on non-WASI write-only modules
            // (reaching `tsuzuri_io_write` without `tsuzuri_io_read_line` or other allocator ABI
            // reasons) while keeping IR weak definitions and explicit `--export-memory` (D2-D5).
            let export_allocator = llvm::uses_host_abi(module)
                || if options.wasm_host == Some(WasmHost::Wasi) {
                    io_runtime
                } else {
                    io_reads
                }
                || os_runtime
                || (options.wasm_net && net_runtime)
                || options.allocator == llvm::Allocator::Counting;
            if export_allocator {
                base_args.extend([
                    "--export=tsuzuri_alloc".into(),
                    "--export=tsuzuri_free".into(),
                ]);
            }
            if export_memory {
                base_args.push("--export-memory".into());
            }
            // F13: a counting module reports its counts; a host allocator manages the memory
            // above `__heap_base`.
            if options.allocator == llvm::Allocator::Counting {
                base_args.push("--export=tsuzuri_alloc_stats".into());
            }
            if options.allocator == llvm::Allocator::Host {
                base_args.extend(["--export=__heap_base".into(), "--export-memory".into()]);
            }
            if wasi_runtime {
                base_args.push(wasi_object.as_os_str().to_owned());
            }
            if llvm::io_entry(module) || llvm::main_entry(module) {
                base_args.push("--export=tsuzuri_main".into());
            }
            if options.trap_info {
                base_args.push("--export=tsuzuri_trap_site".into());
            }
            if options.overflow_report {
                base_args.extend([
                    "--export=tsuzuri_overflow_count".into(),
                    "--export=tsuzuri_overflow_hit".into(),
                ]);
            }
            for function in &module.functions {
                if function.exported {
                    base_args.push(format!("--export=tz_{}", function.name).into());
                }
            }
            if staged_profile
                .as_ref()
                .is_some_and(profile::PreparedProfile::instruments_wasm)
            {
                base_args.extend(profile::WASM_LINK_ARGS.iter().map(OsString::from));
            }
            let wasm_hint = wasm_link_hint(
                "install LLVM LLD or set TSUZURI_WASM_LD to the wasm-ld executable",
                options.wasm_max_memory,
                options.wasm_stack_size,
            );
            if effective_lto == LtoMode::Thin
                && let Some(objs) = unit_objects.as_deref()
                && options.wasm_simd
                && options.optimization != OptLevel::O0
            {
                let linked = link_wasm_simd_thinlto(
                    &raw_wld,
                    &temporary.path,
                    &artifact,
                    objs,
                    &module_input,
                    &base_args,
                    options,
                    platform,
                    staged_profile
                        .as_ref()
                        .map(profile::PreparedProfile::cache_field),
                    &wasm_hint,
                    &mut messages,
                )?;
                if !linked {
                    units::remove_files(&temporary.path.join("units"));
                    let _ = temporary.close();
                    return Ok(None);
                }
            } else {
                let mut linker = Command::new(if relative_thinlto_units {
                    units::anchored(&raw_wld)
                } else {
                    raw_wld
                });
                if relative_thinlto_units {
                    linker.current_dir(&temporary.path);
                }
                if effective_lto == LtoMode::Thin && unit_objects.is_some() {
                    linker.arg(format!("--thinlto-jobs={}", units::jobs()));
                    if options.cache
                        && let Some(cache_dir) = crate::cache::thinlto_cache_dir_for(
                            staged_profile
                                .as_ref()
                                .map(profile::PreparedProfile::cache_field),
                        )
                    {
                        linker.arg(format!("--thinlto-cache-dir={}", cache_dir.display()));
                        linker.arg(
                            "--thinlto-cache-policy=cache_size_bytes=1073741824:prune_interval=10m",
                        );
                    }
                }
                linker.args(&base_args);
                linker.arg(&module_input).arg("-o").arg(&artifact);
                collect_message(&mut messages, run_tool(&mut linker, &wasm_hint)?);
            }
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
        .chain(
            dwarf_sidecar
                .as_ref()
                .filter(|_| !debug_map)
                .map(|path| (&staged_dwarf, path)),
        )
        .chain(import_library.as_ref().map(|path| (&staged_import, path)))
        .chain(pdb.as_ref().map(|path| (&staged_pdb, path)))
        .chain(profile_writer.as_ref().map(|path| (&staged_writer, path)))
        .collect();
    let mut stored_in_cache = cache_hit;
    let mut wrote_cache_entry = false;
    if !cache_hit && specialization_refusals > 0 {
        messages.push(llvm::specialization_refusal_notice(specialization_refusals));
    }
    if !cache_hit && let Some((cache, key)) = &cache {
        let _cache_time = crate::timings::Phase::start("cache");
        match cache.store_entry(key, &cache_paths, &messages) {
            Ok(written) => {
                stored_in_cache = true;
                wrote_cache_entry = written;
            }
            Err(error) => messages.push(format!("build cache write failed: {error}")),
        }
    }
    let expected_digests = (action == "build" && stored_in_cache && !debug_map)
        .then(|| snapshot_staged_digests(&artifact, output, &sidecars))
        .flatten();
    match &dwarf_sidecar {
        // PB23: a `.dwarf` of an earlier build is no output of this one.
        Some(stale) if debug_map => {
            debug_map::publish_without_sidecar(stale, &mut temporary, |temporary| {
                publish_outputs(project, &artifact, output, &sidecars, temporary)
            })?;
        }
        _ => publish_outputs(project, &artifact, output, &sidecars, &mut temporary)?,
    }
    if wrote_cache_entry && let Some((cache, _)) = &cache {
        let _cache_time = crate::timings::Phase::start("cache");
        let _ = cache.evict_if_due(crate::cache::EVICT_INTERVAL_MS);
    }
    if stored_in_cache && let Some((_, key)) = &cache {
        LAST_ARTIFACT_KEY.with(|slot| *slot.borrow_mut() = Some(key.clone()));
        LAST_PUBLISHED_DIGESTS.with(|slot| *slot.borrow_mut() = expected_digests);
    }
    units::remove_files(&temporary.path.join("units"));
    temporary.close()?;
    Ok(Some((messages, trap_sites, overflow_sites)))
}

fn read_dumped_ir_files(dir: &Path) -> Result<Vec<(PathBuf, String)>, Diagnostic> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|error| io_error("read narrow-shift dump directory", dir, error))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ll"))
        .collect();
    entries.sort();
    let mut out = Vec::with_capacity(entries.len());
    for path in entries {
        let text = fs::read_to_string(&path)
            .map_err(|error| io_error("read dumped LLVM IR", &path, error))?;
        out.push((path, text));
    }
    Ok(out)
}

fn compile_fixed_wasm_simd_ir(
    ir_path: &Path,
    out_obj: &Path,
    options: BuildOptions,
    platform: Platform,
    messages: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
    clang
        .args([
            "-x",
            "ir",
            "-Wno-override-module",
            UNROLL_REPORT_OFF,
            "-Xclang",
            "-disable-llvm-passes",
        ])
        .arg(options.optimization.flag());
    if options.debug_info {
        clang.arg("-g");
    }
    clang
        .args(wasm_target_args(&options))
        .args(no_sdk_args(platform))
        .arg("-c")
        .arg(ir_path)
        .arg("-o")
        .arg(out_obj);
    let hint = linker_hint(cross_hint(
        platform,
        "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable",
    ));
    collect_message(messages, run_tool(&mut clang, &hint)?);
    Ok(())
}

/// GD84 (D-77) Path 2 single-module rewrite: checks Clang's `-print-after=constmerge` dump and
/// recompiles only when an affected narrow-lane shift or rotate was present.
fn rewrite_wasm_simd_single_if_needed(
    dump_dir: &Path,
    temp_dir: &Path,
    out_obj: &Path,
    options: BuildOptions,
    platform: Platform,
    messages: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    let dumped = read_dumped_ir_files(dump_dir)?;
    let rewritten = dumped
        .iter()
        .find_map(|(_, text)| llvm::narrow_shift::rewrite_ir(text));
    let _ = fs::remove_dir_all(dump_dir);
    let Some(fixed) = rewritten else {
        return Ok(());
    };
    let fixed_path = temp_dir.join("narrow-shift-fixed.ll");
    fs::write(&fixed_path, fixed)
        .map_err(|error| io_error("write rewritten LLVM IR", &fixed_path, error))?;
    compile_fixed_wasm_simd_ir(&fixed_path, out_obj, options, platform, messages)
}

fn llvmcache_entries(dir: &Path) -> std::io::Result<BTreeSet<String>> {
    let mut entries = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && name.starts_with("llvmcache-")
        {
            entries.insert(name);
        }
    }
    Ok(entries)
}

fn remove_llvmcache_entries(
    dir: &Path,
    names: impl IntoIterator<Item = String>,
) -> std::io::Result<()> {
    let mut first_error = None;
    for name in names {
        if let Err(err) = fs::remove_file(dir.join(name))
            && err.kind() != std::io::ErrorKind::NotFound
            && first_error.is_none()
        {
            first_error = Some(err);
        }
    }
    match first_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn prepare_simd_thinlto_cache(dir: &Path) -> Option<(fs::File, BTreeSet<String>, PathBuf)> {
    let lock_path = dir.join(".narrow-shift.lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .ok()?;
    #[allow(clippy::incompatible_msrv)]
    file.try_lock().ok()?;
    let marker = dir.join(".narrow-shift.checking");
    if marker.exists() {
        let stale = llvmcache_entries(dir).ok()?;
        if remove_llvmcache_entries(dir, stale).is_err() {
            // Retain the checking marker and disable the cache until cleanup can finish.
            return None;
        }
    }
    fs::write(&marker, b"").ok()?;
    let Ok(before) = llvmcache_entries(dir) else {
        // Keep the marker so the next run clears any entries we could not snapshot.
        return None;
    };
    Some((file, before, marker))
}

fn cleanup_simd_thinlto_cache(dir: &Path, before: &BTreeSet<String>, marker: &mut Option<PathBuf>) {
    let Ok(current) = llvmcache_entries(dir) else {
        return;
    };
    let added: Vec<String> = current.difference(before).cloned().collect();
    if remove_llvmcache_entries(dir, added).is_ok()
        && let Some(path) = marker.take()
    {
        let _ = fs::remove_file(path);
    }
}

/// GD84 (D-77) Path 2 ThinLTO link for WebAssembly `simd128`. Returns `Ok(false)` when `wasm-ld`
/// rejects the IR-dump flags or Clang cannot read `wasm-ld`'s `*.5.precodegen.bc` so the caller
/// falls back to the single-module Path 2 build.
#[allow(clippy::too_many_arguments)]
fn link_wasm_simd_thinlto(
    raw_wld: &OsStr,
    temp_dir: &Path,
    artifact: &Path,
    unit_objects: &[PathBuf],
    module_input: &OsStr,
    base_args: &[OsString],
    options: BuildOptions,
    platform: Platform,
    profile_key: Option<(&str, &[u8])>,
    wasm_hint: &str,
    messages: &mut Vec<String>,
) -> Result<bool, Diagnostic> {
    let cache_dir = options
        .cache
        .then(|| crate::cache::thinlto_simd128_cache_dir_for(profile_key))
        .flatten();
    let mut lock_file: Option<fs::File> = None;
    let mut locked_dir: Option<PathBuf> = None;
    let mut before_entries = BTreeSet::new();
    let mut marker_path: Option<PathBuf> = None;
    if let Some(dir) = cache_dir
        && let Some((file, before, marker)) = prepare_simd_thinlto_cache(&dir)
    {
        before_entries = before;
        marker_path = Some(marker);
        locked_dir = Some(dir);
        lock_file = Some(file);
    }

    let dump_rel = "narrow-shift-dump";
    let dump_dir = temp_dir.join(dump_rel);
    let _ = fs::remove_dir_all(&dump_dir);
    fs::create_dir_all(&dump_dir)
        .map_err(|error| io_error("create narrow-shift dump directory", &dump_dir, error))?;

    let jobs = units::jobs();
    let mut linker = Command::new(units::anchored(raw_wld));
    linker
        .current_dir(temp_dir)
        .arg(format!("--thinlto-jobs={jobs}"));
    if let Some(dir) = &locked_dir {
        linker.arg(format!("--thinlto-cache-dir={}", dir.display()));
        linker.arg("--thinlto-cache-policy=cache_size_bytes=1073741824:prune_interval=10m");
    }
    linker.args([
        format!("--mllvm=-ir-dump-directory={dump_rel}"),
        "--mllvm=-print-after=constmerge".to_owned(),
        "--mllvm=-print-module-scope".to_owned(),
    ]);
    linker.args(base_args);
    linker.arg(module_input).arg("-o").arg(artifact);

    let first_result = run_tool(&mut linker, wasm_hint);
    let first_output = match first_result {
        Ok(out) => out,
        Err(err) => {
            if let Some(dir) = &locked_dir {
                cleanup_simd_thinlto_cache(dir, &before_entries, &mut marker_path);
            }
            let _ = fs::remove_dir_all(&dump_dir);
            let msg = err.message.to_ascii_lowercase();
            if msg.contains("ir-dump-directory")
                || msg.contains("print-after")
                || msg.contains("constmerge")
                || msg.contains("print-module-scope")
                || msg.contains("unknown argument")
            {
                return Ok(false);
            }
            return Err(err);
        }
    };
    collect_message(messages, first_output);

    let dumped = read_dumped_ir_files(&dump_dir)?;
    let any_rewritten = dumped
        .iter()
        .any(|(_, text)| llvm::narrow_shift::rewrite_ir(text).is_some());
    let added: Option<Vec<String>> = locked_dir.as_ref().and_then(|dir| {
        llvmcache_entries(dir)
            .ok()
            .map(|current| current.difference(&before_entries).cloned().collect())
    });
    let _ = fs::remove_dir_all(&dump_dir);

    if !any_rewritten {
        if let Some(dir) = &locked_dir {
            let mismatch_or_unreadable = match added {
                Some(added) if dumped.len() == added.len() => false,
                Some(added) => {
                    if remove_llvmcache_entries(dir, added).is_ok()
                        && let Some(path) = marker_path.take()
                    {
                        let _ = fs::remove_file(path);
                    }
                    true
                }
                None => true,
            };
            if mismatch_or_unreadable {
                drop(lock_file);
                return Ok(false);
            }
        } else if dumped.len() != unit_objects.len() {
            return Ok(false);
        }
        if let Some(path) = marker_path.take() {
            let _ = fs::remove_file(path);
        }
        drop(lock_file);
        return Ok(true);
    }

    // Remove newly added cache entries so unverified/rewritten units never live in simd128 cache;
    // retain the checking marker if enumeration or deletion fails.
    if let Some(dir) = &locked_dir
        && let Some(added) = added
        && remove_llvmcache_entries(dir, added).is_ok()
        && let Some(path) = marker_path.take()
    {
        let _ = fs::remove_file(path);
    }
    drop(lock_file);

    // Rebuild affected units from `--save-temps` pre-codegen bitcode without touching the cache.
    let temps_dir = temp_dir.join("narrow-shift-temps");
    let _ = fs::remove_dir_all(&temps_dir);
    fs::create_dir_all(&temps_dir)
        .map_err(|error| io_error("create narrow-shift temps directory", &temps_dir, error))?;
    let mut staged_units = Vec::with_capacity(unit_objects.len());
    for (idx, obj) in unit_objects.iter().enumerate() {
        let dst = temps_dir.join(format!("u{idx}.o"));
        if fs::hard_link(obj, &dst).is_err() {
            fs::copy(obj, &dst)
                .map_err(|error| io_error("stage ThinLTO unit bitcode", &dst, error))?;
        }
        staged_units.push(dst);
    }
    let temps_rsp = units::relative_response_file(&staged_units, temp_dir)?;
    let temps_wasm = temps_dir.join("out.wasm");
    let mut save_link = Command::new(units::anchored(raw_wld));
    save_link
        .current_dir(temp_dir)
        .arg(format!("--thinlto-jobs={jobs}"))
        .arg("--save-temps")
        .args(base_args)
        .arg(&temps_rsp)
        .arg("-o")
        .arg(&temps_wasm);
    collect_message(messages, run_tool(&mut save_link, wasm_hint)?);

    let mut final_units = Vec::with_capacity(staged_units.len());
    for (idx, staged) in staged_units.iter().enumerate() {
        let bc = temps_dir.join(format!("u{idx}.o.5.precodegen.bc"));
        let lto_obj = temps_dir.join(format!("out.wasm.lto.u{idx}.o"));
        let lto_obj = if lto_obj.exists() {
            lto_obj
        } else {
            let mut found = None;
            if let Ok(read) = fs::read_dir(&temps_dir) {
                let suffix = format!(".lto.u{idx}.o");
                for entry in read.flatten() {
                    if let Ok(name) = entry.file_name().into_string()
                        && name.ends_with(&suffix)
                    {
                        found = Some(entry.path());
                        break;
                    }
                }
            }
            found.unwrap_or_else(|| staged.clone())
        };
        if bc.exists() {
            let pre_ll = temps_dir.join(format!("u{idx}.pre.ll"));
            let dis = Command::new(tool("TSUZURI_CLANG", "clang"))
                .args([
                    "-x",
                    "ir",
                    "-Wno-override-module",
                    "-O0",
                    "-Xclang",
                    "-disable-llvm-passes",
                    "-S",
                    "-emit-llvm",
                ])
                .args(wasm_target_args(&options))
                .arg(&bc)
                .arg("-o")
                .arg(&pre_ll)
                .stdin(Stdio::null())
                .output();
            match dis {
                Ok(out) if out.status.success() => {}
                _ => {
                    let _ = fs::remove_dir_all(&temps_dir);
                    return Ok(false);
                }
            }
            let text = fs::read_to_string(&pre_ll)
                .map_err(|error| io_error("read disassembled unit IR", &pre_ll, error))?;
            if let Some(fixed) = llvm::narrow_shift::rewrite_ir(&text) {
                let fixed_ll = temps_dir.join(format!("u{idx}.fixed.ll"));
                fs::write(&fixed_ll, fixed)
                    .map_err(|error| io_error("write rewritten unit IR", &fixed_ll, error))?;
                compile_fixed_wasm_simd_ir(&fixed_ll, &lto_obj, options, platform, messages)?;
            }
        }
        final_units.push(lto_obj);
    }

    let final_rsp = units::relative_response_file(&final_units, temp_dir)?;
    let mut final_link = Command::new(units::anchored(raw_wld));
    final_link
        .current_dir(temp_dir)
        .args(base_args)
        .arg(&final_rsp)
        .arg("-o")
        .arg(artifact);
    collect_message(messages, run_tool(&mut final_link, wasm_hint)?);
    let _ = fs::remove_dir_all(&temps_dir);
    Ok(true)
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
                .arg("-Wl,-Bsymbolic")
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
        .and_then(OsStr::to_str)
        .is_some_and(|stem| stem.eq_ignore_ascii_case("tsuzuri-clang"))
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
    run_with_profiles(
        module,
        project,
        options,
        links,
        json,
        arguments,
        profile,
        &BoltProfile::None,
    )
}

/// Like [`run_profiled`], additionally applying Linux Post-Link Optimization (`--bolt-use`, PR19 Phase 2).
#[allow(clippy::too_many_arguments)]
pub fn run_with_profiles(
    module: &CheckedModule,
    project: &Project,
    options: BuildOptions,
    links: &LinkInputs,
    json: bool,
    arguments: &[OsString],
    profile: &Profile,
    bolt: &BoltProfile,
) -> Result<Vec<String>, Diagnostic> {
    run_process(
        module,
        project,
        options,
        links,
        RunStdio::Inherit { json, arguments },
        profile,
        bolt,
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
        &BoltProfile::None,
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
        &BoltProfile::None,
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
    bolt: &BoltProfile,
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
    profile.validate(options)?;
    bolt.validate(options)?;
    let runner = foreign_runner(platform, "programs", "the program")?;
    let temporary = TemporaryDirectory::new(&env::temp_dir())?;
    let output = temporary.path.join(if platform.windows() {
        "program.exe"
    } else {
        "program"
    });
    // PB26: the DWARF of a macOS `-O0 -g` program stays in the objects of its codegen units, which the unit cache
    // keeps (`--debug-map`, PB23), so dsymutil runs only for the frames of a trap. A build that cannot keep every
    // object there writes the `.dwarf`, as before; above -O0 nothing is built from units, and the build is as before.
    let deferred_dwarf = platform.mach_o()
        && options.debug_info
        && options.optimization == OptLevel::O0
        && options.backend == Backend::Llvm;
    let (mut messages, sites, overflow_sites) = build_complete(
        module,
        project,
        &output,
        BuildOptions {
            trap_info: true,
            debug_map: deferred_dwarf,
            ..options
        },
        links,
        "run",
        profile,
        bolt,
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
            if deferred_dwarf && !raw.addresses.is_empty() && !Path::new(&binary).exists() {
                binary = deferred_symbols(&output, binary);
            }
        }
        symbolize(Path::new(&binary), raw, module)
    });
    temporary.close()?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let found = project
            .with_trap_sources(|sources| select_trap_site(&sites, sources, &stderr, raw.as_ref()));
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

/// Picks the trap site reported on `stderr` (GC90). A site matches when its message ends a line of
/// `stderr` (not merely appears as a substring, so `...:2:1` does not match `...:2:10`, while a
/// message appended after output without a trailing newline still matches). When several sites
/// match (e.g. `a / b / c` at the same span), prefers the one matching `raw.site`, then the first.
fn select_trap_site<'a>(
    sites: &'a [crate::trap::TrapSite],
    sources: &[crate::trap::TrapSource<'_>],
    stderr: &str,
    raw: Option<&crate::trap::RawTrapReport>,
) -> Option<&'a crate::trap::TrapSite> {
    let raw_site = raw.map(|raw| raw.site);
    let mut first = None;
    for site in sites {
        if !site
            .message(sources)
            .is_ok_and(|message| stderr.lines().any(|line| line.ends_with(&message)))
        {
            continue;
        }
        if raw_site == Some(site.id) {
            return Some(site);
        }
        if first.is_none() {
            first = Some(site);
        }
    }
    first
}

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

/// PB26: the `.dwarf` of a `run -g` program that was linked from the unit cache, made after it trapped from the objects
/// that its debug map names (`llvm-symbolizer` does not read a debug map). When dsymutil cannot make it, the
/// frames are named from the symbol table of the program, as without `-g`.
fn deferred_symbols(program: &Path, dwarf: OsString) -> OsString {
    let mut symbols = Command::new(tool("TSUZURI_DSYMUTIL", "dsymutil"));
    symbols.arg("--flat").arg(program).arg("-o").arg(&dwarf);
    match run_tool(&mut symbols, "") {
        Ok(_) if Path::new(&dwarf).is_file() => dwarf,
        _ => program.as_os_str().to_owned(),
    }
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
fn translate_fast(text: &str, platform: Platform, object: &Path) -> Result<(), Diagnostic> {
    translate_fast_with(
        text,
        platform,
        object,
        crate::parallel::Parallelism::command_line(),
    )
}

#[cfg(feature = "fast-backend")]
fn translate_fast_with(
    text: &str,
    platform: Platform,
    object: &Path,
    parallelism: crate::parallel::Parallelism,
) -> Result<(), Diagnostic> {
    let bytes = crate::backend::translate(text, platform, parallelism, cfg!(debug_assertions))?;
    fs::write(object, bytes).map_err(|error| io_error("write object", object, error))
}

#[cfg(not(feature = "fast-backend"))]
fn translate_fast_with(
    _: &str,
    _: Platform,
    _: &Path,
    _: crate::parallel::Parallelism,
) -> Result<(), Diagnostic> {
    Err(driver_error_of(
        DiagnosticKind::FastBackendUnavailable,
        "this tsuzuri was built without the fast backend; rebuild with cargo build --release --features fast-backend or use --backend llvm",
    ))
}

/// Translates the module's IR with the fast backend to a `wasm32` object (PB05, D13).
fn translate_fast_wasm(text: &str, multivalue: bool, object: &Path) -> Result<(), Diagnostic> {
    translate_fast_wasm_with(
        text,
        multivalue,
        object,
        crate::parallel::Parallelism::command_line(),
    )
}

#[cfg(feature = "fast-backend")]
fn translate_fast_wasm_with(
    text: &str,
    multivalue: bool,
    object: &Path,
    parallelism: crate::parallel::Parallelism,
) -> Result<(), Diagnostic> {
    let bytes = crate::backend::translate_wasm(text, parallelism, multivalue)?;
    fs::write(object, bytes).map_err(|error| io_error("write object", object, error))
}

#[cfg(not(feature = "fast-backend"))]
fn translate_fast_wasm_with(
    _: &str,
    _: bool,
    _: &Path,
    _: crate::parallel::Parallelism,
) -> Result<(), Diagnostic> {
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
fn has_lld_for_elf(clang: &OsStr) -> bool {
    if env::var_os(LINKER_VARIABLE).is_some_and(|v| v == "lld") {
        return true;
    }
    if let Some(parent) = Path::new(clang)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        for name in ["ld.lld", "ld.lld.exe"] {
            if parent.join(name).is_file() {
                return true;
            }
        }
    }
    static PATH_HAS_LLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PATH_HAS_LLD.get_or_init(|| {
        Command::new("ld.lld")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn has_lld_link_for_msvc(clang: &OsStr) -> bool {
    let resolved = crate::cache::executable_path(clang).ok();
    for parent in [
        resolved.as_deref().and_then(Path::parent),
        Path::new(clang)
            .parent()
            .filter(|p| !p.as_os_str().is_empty()),
    ]
    .into_iter()
    .flatten()
    {
        for name in ["lld-link.exe", "lld-link"] {
            if parent.join(name).is_file() {
                return true;
            }
        }
    }
    static PATH_HAS_LLD_LINK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PATH_HAS_LLD_LINK.get_or_init(|| {
        Command::new("lld-link")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn linker_supports_thinlto(platform: Platform, target: Target, clang: &OsStr) -> bool {
    if target == Target::Wasm32 || bundled_launcher(clang) || platform.mach_o() {
        return true;
    }
    if platform.msvc() {
        return has_lld_link_for_msvc(clang);
    }
    if platform.windows() {
        return has_lld_for_elf(clang);
    }
    if has_lld_for_elf(clang) {
        return true;
    }
    let resolved = crate::cache::executable_path(clang).ok();
    for bin_dir in [
        resolved.as_deref().and_then(Path::parent),
        Path::new(clang)
            .parent()
            .filter(|p| !p.as_os_str().is_empty()),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(prefix) = bin_dir.parent()
            && prefix.join("lib").join("LLVMgold.so").is_file()
        {
            return true;
        }
    }
    false
}

/// LLVM 21.1 `wasm-ld` crashes in `ElemSection::writeBody` (`TableSymbol::getTableNumber`) under
/// ThinLTO when indirect table slots shrink; keep automatic `wasm32` LTO on `Full` below LLD 22.
/// Explicit `--lto thin` and LLD 22+ are unaffected.
fn wasm_ld_supports_auto_thinlto() -> bool {
    let raw = tool("TSUZURI_WASM_LD", "wasm-ld");
    let Ok(output) = Command::new(&raw)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    else {
        return true;
    };
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    !matches!(parse_lld_major(&text), Some(major) if major < 22)
}

fn parse_lld_major(text: &str) -> Option<u32> {
    let rest = text.split_once("LLD ")?.1;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Routes linker scratch directories (notably Apple `ld64`'s `-object_path_lto`
/// `thinlto-XXXXXX` directory, GA56) into the build's temporary directory so
/// `TemporaryDirectory::drop` deletes them even when the link fails.
fn isolate_linker_tmp(
    command: &mut Command,
    temporary_dir: &Path,
    thinlto_args: &[OsString],
) -> Result<(), Diagnostic> {
    if thinlto_args.is_empty() {
        return Ok(());
    }
    let linker_tmp = temporary_dir.join("linker-tmp");
    fs::create_dir_all(&linker_tmp)
        .map_err(|error| io_error("create linker temporary directory", &linker_tmp, error))?;
    command.env("TMPDIR", &linker_tmp);
    Ok(())
}

/// Linker arguments for `--lto thin` native executables (PB13 Phases 1 and 2, PR19): selects LLD where the
/// system default linker cannot read LLVM bitcode (`lld-link` on Windows MSVC, `ld.lld` on ELF when
/// available), passes `--thinlto-jobs=<N>`, and wires `<cache>/thinlto/` (namespaced by profile SHA-256
/// when PGO is active) with per-linker flag syntax.
fn thinlto_native_link_args(
    options: BuildOptions,
    platform: Platform,
    clang: &OsStr,
    has_units: bool,
    profile_key: Option<(&str, &[u8])>,
) -> Vec<OsString> {
    if options.lto != LtoMode::Thin || !has_units {
        return Vec::new();
    }
    let jobs = units::jobs();
    let cache_dir = options
        .cache
        .then(|| crate::cache::thinlto_cache_dir_for(profile_key))
        .flatten();
    let mut args: Vec<OsString> = vec![options.optimization.flag().into(), "-flto=thin".into()];
    if bundled_launcher(clang) {
        args.push(format!("-Wl,--thinlto-jobs={jobs}").into());
        if let Some(dir) = cache_dir {
            args.push(format!("-Wl,--thinlto-cache-dir={}", dir.display()).into());
        }
        return args;
    }
    if platform.msvc() {
        args.push("-fuse-ld=lld".into());
        args.push(format!("-Wl,/opt:lldltojobs={jobs}").into());
        if let Some(dir) = cache_dir {
            args.push(format!("-Wl,/lldltocache:{}", dir.display()).into());
            args.push(
                "-Wl,/lldltocachepolicy:cache_size_bytes=1073741824:prune_interval=10m".into(),
            );
        }
        return args;
    }
    if platform.windows() {
        args.push("-fuse-ld=lld".into());
        args.push(format!("-Wl,--thinlto-jobs={jobs}").into());
        if let Some(dir) = cache_dir {
            args.push(format!("-Wl,--thinlto-cache-dir={}", dir.display()).into());
            args.push(
                "-Wl,--thinlto-cache-policy=cache_size_bytes=1073741824:prune_interval=10m".into(),
            );
        }
        return args;
    }
    if platform.mach_o() {
        let uses_lld = env::var_os(LINKER_VARIABLE).is_some_and(|v| v == "lld");
        if uses_lld {
            args.push(format!("-Wl,--thinlto-jobs={jobs}").into());
            if let Some(dir) = cache_dir {
                args.push(format!("-Wl,--thinlto-cache-dir={}", dir.display()).into());
                args.push(
                    "-Wl,--thinlto-cache-policy=cache_size_bytes=1073741824:prune_interval=10m"
                        .into(),
                );
            }
        } else if let Some(dir) = cache_dir {
            args.push(format!("-Wl,-cache_path_lto,{}", dir.display()).into());
        }
        return args;
    }
    if has_lld_for_elf(clang) {
        if !platform.cross() && !env::var_os(LINKER_VARIABLE).is_some_and(|v| v == "lld") {
            args.push("-fuse-ld=lld".into());
        }
        args.push(format!("-Wl,--thinlto-jobs={jobs}").into());
        if let Some(dir) = cache_dir {
            args.push(format!("-Wl,--thinlto-cache-dir={}", dir.display()).into());
            args.push(
                "-Wl,--thinlto-cache-policy=cache_size_bytes=1073741824:prune_interval=10m".into(),
            );
        }
    }
    args
}

#[allow(clippy::too_many_arguments)]
fn bitcode_ir(
    ir: &str,
    options: BuildOptions,
    platform: Platform,
    macos_choice: MacosChoice,
    f16: llvm::F16Path,
    fma: bool,
    directory: &Path,
    clang_identity: Option<&crate::cache::ToolIdentity>,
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
        let x86_simd = x86_simd_for(options.backend, platform, options.target, options.cpu);
        flags.extend(
            native_ir_cpu_args(platform.arch_name(), f16, fma)?
                .into_iter()
                .chain(x86_simd_cpu_flags(x86_simd).iter().copied())
                .map(OsString::from),
        );
    }
    let clang_prog = tool("TSUZURI_CLANG", "clang");
    let attributes = crate::cache::memoized_target_attributes(clang_identity, &flags, || {
        lto::probe_target_attributes(&clang_prog, &flags, directory)
    })?;
    let attributes = if wasm || options.cpu == Cpu::Native {
        attributes
    } else {
        attributes.without_features()
    };
    lto::stamp_target_attributes(ir, &attributes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuntimeJobStage {
    PreUnit,
    PostUnit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuntimeJobKind {
    Numeric,
    Math,
    NativeC,
    BacktraceDebug,
    StackDebug,
    ReportDarwin,
    Wasi,
    WasmTzroutineSingle,
    WasmTzroutineJspi,
    WasmThreads,
}

impl RuntimeJobKind {
    /// Longest expected compile time first (PB47 D2).
    fn priority(self) -> u8 {
        match self {
            Self::Numeric => 0,
            Self::NativeC => 1,
            Self::Math => 2,
            Self::BacktraceDebug
            | Self::StackDebug
            | Self::ReportDarwin
            | Self::Wasi
            | Self::WasmTzroutineSingle
            | Self::WasmTzroutineJspi
            | Self::WasmThreads => 3,
        }
    }
}

struct NativeCConfig<'a> {
    options: BuildOptions,
    platform: Platform,
    macos_choice: MacosChoice,
    merge_runtime_ir: bool,
    windows_trap_object: bool,
    gc_sections: bool,
    os_runtime: bool,
    net_runtime: bool,
    gpu_runtime: bool,
    gpu_source: &'a str,
    trap_runtime: bool,
    cpu_runtime: bool,
    io_runtime: bool,
    arguments_runtime: bool,
    tzroutine_runtime: bool,
    main_thread_runtime: bool,
    stack_runtime: bool,
    report_runtime: bool,
    no_blocking_hooks: bool,
    async_preempt: bool,
    objc_pools: bool,
    os_version_runtime: bool,
    executable_path_runtime: bool,
    map_runtime: bool,
}

struct RuntimeJobsPlan<'a> {
    options: BuildOptions,
    platform: Platform,
    macos_choice: MacosChoice,
    f16: llvm::F16Path,
    fma: bool,
    x86_simd: u8,
    runtime_objects: bool,
    allow_numeric_partition: bool,
    runtime_symbols: &'a crate::runtime_cache::RuntimeSymbols,
    native_runtime: bool,
    merge_runtime_ir: bool,
    native_c: &'a NativeCConfig<'a>,
    runtime_object: &'a Path,
    backtrace_runtime: bool,
    backtrace_object: &'a Path,
    stack_runtime: bool,
    stack_object: &'a Path,
    report_runtime: bool,
    report_object: &'a Path,
    wasi_runtime: bool,
    wasi_command: bool,
    wasi_exit_code: bool,
    arguments_runtime: bool,
    os_version_runtime: bool,
    executable_path_runtime: bool,
    map_runtime: bool,
    wasi_object: &'a Path,
    tzroutine_single: bool,
    single_object: &'a Path,
    tzroutine_jspi: bool,
    jspi_object: &'a Path,
    threads_object: &'a Path,
}

struct RuntimeJobSpec {
    kind: RuntimeJobKind,
    stage: RuntimeJobStage,
    unit: Cow<'static, str>,
    input: Cow<'static, str>,
    source: Cow<'static, str>,
    args: Vec<OsString>,
    output: PathBuf,
    stage_label: &'static str,
    write_label: &'static str,
    hint: String,
    cached: bool,
}

struct RuntimeJobOutcome {
    result: Result<(), Diagnostic>,
    messages: Vec<String>,
    wrote_cache: bool,
}

fn native_c_source(cfg: &NativeCConfig<'_>) -> String {
    let os_source = if cfg.os_runtime && cfg.options.target == Target::Native {
        os_runtime_source_for(cfg.platform)
    } else {
        String::new()
    };
    let arguments_source = if cfg.arguments_runtime {
        arguments_runtime_source_for(cfg.platform)
    } else {
        String::new()
    };
    let net_part = cfg.net_runtime && cfg.options.target == Target::Native;
    let mut source = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        // The feature macros of os.c and net.c are the same and must precede every include, so
        // they come first.
        os_source,
        if net_part {
            include_str!("runtime/net.c")
        } else {
            ""
        },
        // The third part was the reactor of the removed async computations (async.c, TZ13): it
        // stays empty for the prebuilt runtimes, as the sixth does.
        "",
        cfg.gpu_source,
        if cfg.trap_runtime {
            include_str!("runtime/trap.c")
        } else {
            ""
        },
        // The sixth part was the task pool (task.c), which TZ12 removed: the parts keep their
        // places, so that the text of a unit matches the prebuilt runtimes.
        "",
        if cfg.cpu_runtime {
            include_str!("runtime/cpu.c")
        } else {
            ""
        },
        if cfg.io_runtime {
            include_str!("runtime/io.c")
        } else {
            ""
        },
        arguments_source
    );
    // GD02: reserve closed standard descriptors 0..=2 before main in POSIX executables that may
    // open descriptors, keeping io.c/cpu.c-only units identical to the prebuilt runtimes.
    let reserve_std = !cfg.platform.windows()
        && cfg.options.emit == Emit::Executable
        && (!os_source.is_empty()
            || net_part
            || !cfg.gpu_source.is_empty()
            || cfg.tzroutine_runtime);
    if reserve_std {
        source.insert(0, '\n');
        source.insert_str(0, include_str!("runtime/std-reserve.c"));
    }
    // After the nine parts, and only when used: the prebuilt runtimes are matched by the text
    // of the other programs' units (TZ02). The scheduler's feature macros go before every
    // include of the unit, as glibc fixes its features at the first header.
    if cfg.tzroutine_runtime {
        source.insert_str(0, TZROUTINE_FEATURES);
        source.push('\n');
        source.push_str(&tzroutine_runtime_source_for(cfg.platform));
    }
    // M09: after everything else, and only when used, for the same reason.
    if cfg.main_thread_runtime {
        source.push('\n');
        source.push_str(MAIN_THREAD_RUNTIME);
    }
    // G94: the UCRT's macro goes before every include of a Windows unit too. A unit of cpu.c and io.c alone
    // begins with cpu.c, which defines it, and keeps the text of the bundle's prebuilt objects.
    let other_parts = !os_source.is_empty()
        || net_part
        || !cfg.gpu_source.is_empty()
        || cfg.trap_runtime
        || !arguments_source.is_empty()
        || cfg.tzroutine_runtime;
    if cfg.platform.windows() && other_parts {
        source.insert_str(0, WINDOWS_CRT_FEATURES);
    }
    source
}

fn native_c_args(cfg: &NativeCConfig<'_>) -> Result<Vec<OsString>, Diagnostic> {
    let mut args: Vec<OsString> = vec![OsString::from("-std=c11")];
    // `-S -emit-llvm` writes the IR; `-c` beside it is an unused argument that Clang warns about.
    if !cfg.merge_runtime_ir {
        args.push(OsString::from("-c"));
    }
    args.extend(compile_args(cfg.platform, cfg.macos_choice));
    args.extend(sdk_args(cfg.platform)?);
    args.push(cfg.options.optimization.flag().into());
    if (cfg.tzroutine_runtime
        || cfg.trap_runtime
        || cfg.net_runtime
        || cfg.gpu_runtime
        || cfg.main_thread_runtime)
        && !cfg.platform.windows()
    {
        args.push(OsString::from("-pthread"));
    }
    if cfg.trap_runtime {
        args.push(OsString::from("-DTZ_TRAP_BOUNDARY"));
    }
    if cfg.stack_runtime {
        args.push(OsString::from("-DTZ_STACK_GUARD"));
    }
    // M19: only a unit with a C runtime that reports (tzroutine.c, cpu.c, mainthread-darwin.c). A unit
    // of io.c alone keeps its arguments, which are the ones of the prebuilt object.
    if cfg.report_runtime && (cfg.tzroutine_runtime || cfg.cpu_runtime || cfg.main_thread_runtime) {
        args.push(OsString::from("-DTZ_REPORT_OSLOG"));
    }
    // PM17: a standalone executable without tzroutines or external/attribute link inputs
    // elides the weak blocking-call hook globals and atomic loads in io.c, os.c, net.c, and gpu.c.
    if cfg.no_blocking_hooks {
        args.push(OsString::from("-DTZ_NO_BLOCKING_HOOKS"));
    }
    if cfg.async_preempt {
        args.push(OsString::from("-DTZ_ASYNC_PREEMPT"));
    }
    if cfg.objc_pools {
        args.push(OsString::from(OBJC_POOLS_DEFINE));
    }
    if cfg.os_version_runtime {
        args.push(OsString::from("-DTZ_OS_VERSION"));
    }
    if cfg.executable_path_runtime {
        args.push(OsString::from("-DTZ_OS_EXECUTABLE_PATH"));
    }
    if cfg.map_runtime {
        args.push(OsString::from("-DTZ_OS_MAP"));
    }
    if cfg.platform.windows() {
        let cf = effective_cf_guard_for(
            cfg.platform,
            cfg.options.target,
            cfg.options.emit,
            cfg.options.cf_guard,
            cfg!(windows),
            &tool("TSUZURI_CLANG", "clang"),
        );
        args.extend(windows_c_cfguard_args(cf).iter().map(OsString::from));
    }
    // The runtime has no debug information, like the stack guard below: stepping never
    // stops in it, and the program's DWARF is the compiler's unit alone, whose version a
    // runtime unit at Clang's default (DWARF 5) would otherwise raise when merged (G16).
    if cfg.merge_runtime_ir {
        // `zig cc` adds its own `-c` to a `-S` compile, and then reports it as unused.
        args.extend(["-S", "-emit-llvm", "-Wno-unused-command-line-argument"].map(OsString::from));
    } else if cfg.windows_trap_object {
        // `zig cc` enables `-fsanitize=undefined` at `-O0`, whose runtime symbols an `-O1`/`-O3`
        // or MSVC host link does not carry; a shipped trap-return object stays self-contained.
        args.extend(["-emit-llvm", "-fno-sanitize=undefined"].map(OsString::from));
    }
    if cfg.options.cpu == Cpu::Native {
        args.push(native_cpu_flag(cfg.platform.arch_name())?.into());
    }
    if cfg.gc_sections {
        args.extend(["-ffunction-sections", "-fdata-sections"].map(OsString::from));
    }
    Ok(args)
}

fn build_runtime_job_specs(
    plan: &RuntimeJobsPlan<'_>,
    directory: &Path,
) -> Result<Vec<RuntimeJobSpec>, Diagnostic> {
    let mut specs = Vec::new();
    if plan.runtime_objects {
        let mut args: Vec<OsString> = ["-x", "ir", "-Wno-override-module"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.push(plan.options.optimization.flag().into());
        if plan.options.target.is_wasm() {
            args.extend(
                [
                    "--target=wasm32-unknown-unknown",
                    "-mbulk-memory",
                    if plan.options.wasm_simd {
                        "-msimd128"
                    } else {
                        "-mno-simd128"
                    },
                ]
                .into_iter()
                .map(OsString::from),
            );
        } else {
            args.extend(compile_args(plan.platform, plan.macos_choice));
            args.extend(no_sdk_args(plan.platform));
            if plan.options.cpu == Cpu::Native {
                args.extend(
                    native_ir_cpu_args(plan.platform.arch_name(), plan.f16, plan.fma)?
                        .into_iter()
                        .chain(x86_simd_cpu_flags(plan.x86_simd).iter().copied())
                        .map(OsString::from),
                );
            }
        }
        args.extend(["-ffunction-sections", "-fdata-sections"].map(OsString::from));
        let numeric_families = crate::runtime_cache::numeric_families_for(plan.runtime_symbols);
        if !numeric_families.is_empty() {
            // PB48 D5/D6: use the full `numeric` unit whenever external link inputs exist or the
            // active build configuration has a prebuilt object in the bundled toolchain (even if a
            // manifest check later misses due to env or corruption), and the dependency-closed
            // family slice for non-prebuilt configurations.
            let use_full_numeric = !plan.allow_numeric_partition
                || numeric_families.is_all()
                || crate::runtime_cache::prebuilt_numeric_config(
                    resolve_tool("TSUZURI_CLANG", "clang").0,
                    plan.options.target,
                    plan.platform.cross() || plan.platform.triple().is_some(),
                    plan.options.optimization,
                    plan.options.cpu,
                );
            let (unit, input, source): (Cow<'static, str>, Cow<'static, str>, &'static str) =
                if use_full_numeric {
                    (
                        Cow::Borrowed("numeric"),
                        Cow::Borrowed("numeric.ll"),
                        include_str!("runtime/numeric.ll"),
                    )
                } else {
                    let unit_name = numeric_families.unit_name();
                    let input_name = format!("{unit_name}.ll");
                    (
                        Cow::Owned(unit_name),
                        Cow::Owned(input_name),
                        crate::runtime_cache::numeric_source_for(numeric_families),
                    )
                };
            let output = directory.join(format!("{unit}.o"));
            specs.push(RuntimeJobSpec {
                kind: RuntimeJobKind::Numeric,
                stage: RuntimeJobStage::PreUnit,
                unit,
                input,
                source: Cow::Borrowed(source),
                args: args.clone(),
                output,
                stage_label: "",
                write_label: "",
                hint: RUNTIME_OBJECT_HINT.to_owned(),
                cached: true,
            });
        }
        if plan.runtime_symbols.prefix("tsuzuri_math_") {
            specs.push(RuntimeJobSpec {
                kind: RuntimeJobKind::Math,
                stage: RuntimeJobStage::PreUnit,
                unit: Cow::Borrowed("math"),
                input: Cow::Borrowed("math.ll"),
                source: Cow::Borrowed(crate::runtime_cache::math_source()),
                args: args.clone(),
                output: directory.join("math.o"),
                stage_label: "",
                write_label: "",
                hint: RUNTIME_OBJECT_HINT.to_owned(),
                cached: true,
            });
        }
    }
    let native_c_hint = cross_hint(
        plan.platform,
        "native runtime requires Clang and the platform C/OS SDK headers",
    );
    if plan.native_runtime && !plan.merge_runtime_ir {
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::NativeC,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("native-c"),
            input: Cow::Borrowed("runtime.c"),
            source: Cow::Owned(native_c_source(plan.native_c)),
            args: native_c_args(plan.native_c)?,
            output: plan.runtime_object.to_path_buf(),
            stage_label: "stage native runtime",
            write_label: "write C runtime",
            hint: if plan.options.cache {
                RUNTIME_OBJECT_HINT.to_owned()
            } else {
                native_c_hint.clone()
            },
            cached: plan.options.cache,
        });
    }
    if plan.backtrace_runtime && plan.options.debug_info {
        let mut args: Vec<OsString> = ["-std=c11", "-c", "-O1"].map(OsString::from).to_vec();
        args.extend(compile_args(plan.platform, plan.macos_choice));
        args.extend(sdk_args(plan.platform)?);
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::BacktraceDebug,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("backtrace-debug"),
            input: Cow::Borrowed("backtrace.c"),
            source: Cow::Borrowed(include_str!("runtime/backtrace.c")),
            args,
            output: plan.backtrace_object.to_path_buf(),
            stage_label: "",
            write_label: "write backtrace runtime",
            hint: native_c_hint.clone(),
            cached: plan.options.cache,
        });
    }
    if plan.stack_runtime && plan.options.debug_info {
        let mut args: Vec<OsString> = ["-std=c11", "-c", "-O1"].map(OsString::from).to_vec();
        args.extend(compile_args(plan.platform, plan.macos_choice));
        args.extend(sdk_args(plan.platform)?);
        if plan.report_runtime {
            args.push(OsString::from("-DTZ_REPORT_OSLOG"));
        }
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::StackDebug,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("stack-debug"),
            input: Cow::Borrowed("stack.c"),
            source: Cow::Borrowed(include_str!("runtime/stack.c")),
            args,
            output: plan.stack_object.to_path_buf(),
            stage_label: "",
            write_label: "write stack runtime",
            hint: native_c_hint.clone(),
            cached: plan.options.cache,
        });
    }
    if plan.report_runtime {
        let mut args: Vec<OsString> = ["-std=c11", "-c", "-O1"].map(OsString::from).to_vec();
        args.extend(compile_args(plan.platform, plan.macos_choice));
        args.extend(sdk_args(plan.platform)?);
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::ReportDarwin,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed(REPORT_UNIT),
            input: Cow::Borrowed("oslog-darwin.c"),
            source: Cow::Borrowed(include_str!("runtime/oslog-darwin.c")),
            args,
            output: plan.report_object.to_path_buf(),
            stage_label: "",
            write_label: "write report runtime",
            hint: native_c_hint,
            cached: plan.options.cache,
        });
    }
    if plan.wasi_runtime {
        let source = if plan.arguments_runtime {
            Cow::Owned(format!(
                "{}\n{}",
                include_str!("runtime/os-wasi.c"),
                include_str!("runtime/arguments.c")
            ))
        } else {
            Cow::Borrowed(include_str!("runtime/os-wasi.c"))
        };
        let mut args: Vec<OsString> = [
            "--target=wasm32-unknown-unknown",
            "-std=c11",
            "-ffreestanding",
            "-fno-builtin",
            "-fno-stack-protector",
            "-mbulk-memory",
            "-c",
        ]
        .map(OsString::from)
        .to_vec();
        if plan.wasi_command {
            args.push(OsString::from("-DTZ_WASI_START"));
            if plan.wasi_exit_code {
                args.push(OsString::from("-DTZ_WASI_EXIT_CODE"));
            }
        }
        if plan.os_version_runtime {
            args.push(OsString::from("-DTZ_OS_VERSION"));
        }
        if plan.executable_path_runtime {
            args.push(OsString::from("-DTZ_OS_EXECUTABLE_PATH"));
        }
        if plan.map_runtime {
            args.push(OsString::from("-DTZ_OS_MAP"));
        }
        args.push(plan.options.optimization.flag().into());
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::Wasi,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("wasi"),
            input: Cow::Borrowed("wasi.c"),
            source,
            args,
            output: plan.wasi_object.to_path_buf(),
            stage_label: "stage WASI runtime",
            write_label: "write WASI runtime",
            hint: "the WASI host needs Clang with WebAssembly support".to_owned(),
            cached: plan.options.cache,
        });
    }
    if plan.tzroutine_single {
        let mut args: Vec<OsString> =
            vec![OsString::from(if plan.options.target == Target::Wasm64 {
                "--target=wasm64-unknown-unknown"
            } else {
                "--target=wasm32-unknown-unknown"
            })];
        args.extend(
            [
                "-std=c11",
                "-ffreestanding",
                "-fno-stack-protector",
                "-mbulk-memory",
                "-DTZR_SINGLE",
                "-c",
            ]
            .map(OsString::from),
        );
        args.push(plan.options.optimization.flag().into());
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::WasmTzroutineSingle,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("wasm-tzroutine-single"),
            input: Cow::Borrowed("tzroutine-single.c"),
            source: Cow::Borrowed(include_str!("runtime/tzroutine.c")),
            args,
            output: plan.single_object.to_path_buf(),
            stage_label: "stage the one-thread tzroutine runtime",
            write_label: "write the one-thread tzroutine runtime",
            hint: "Channel on WebAssembly needs Clang with WebAssembly and bulk-memory support"
                .to_owned(),
            cached: plan.options.cache,
        });
    }
    if plan.tzroutine_jspi {
        let mut args: Vec<OsString> = [
            "--target=wasm32-unknown-unknown",
            "-std=c11",
            "-ffreestanding",
            "-fno-stack-protector",
            "-mbulk-memory",
            "-DTZR_JSPI",
            "-c",
        ]
        .map(OsString::from)
        .to_vec();
        args.push(plan.options.optimization.flag().into());
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::WasmTzroutineJspi,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("wasm-tzroutine-jspi"),
            input: Cow::Borrowed("tzroutine-jspi.c"),
            source: Cow::Owned(tzroutine_jspi_source()),
            args,
            output: plan.jspi_object.to_path_buf(),
            stage_label: "stage the tzroutine runtime of JSPI",
            write_label: "write the tzroutine runtime of JSPI",
            hint: "tzroutine on WebAssembly needs Clang with WebAssembly and bulk-memory support"
                .to_owned(),
            cached: plan.options.cache,
        });
    }
    if plan.options.wasm_threads {
        let mut args: Vec<OsString> = [
            "--target=wasm32-unknown-unknown",
            "-std=c11",
            "-ffreestanding",
            "-fno-stack-protector",
            "-matomics",
            "-mbulk-memory",
            "-c",
        ]
        .map(OsString::from)
        .to_vec();
        args.push(plan.options.optimization.flag().into());
        specs.push(RuntimeJobSpec {
            kind: RuntimeJobKind::WasmThreads,
            stage: RuntimeJobStage::PostUnit,
            unit: Cow::Borrowed("wasm-threads"),
            input: Cow::Borrowed("threads.c"),
            source: Cow::Borrowed(include_str!("runtime/task-wasm-threads.c")),
            args,
            output: plan.threads_object.to_path_buf(),
            stage_label: "stage WASM thread runtime",
            write_label: "write WASM thread runtime",
            hint: "WASM threads require Clang atomics and bulk-memory support".to_owned(),
            cached: plan.options.cache,
        });
    }
    Ok(specs)
}

fn run_runtime_job(
    spec: &RuntimeJobSpec,
    directory: &Path,
    identity: Option<&crate::cache::ToolIdentity>,
) -> RuntimeJobOutcome {
    let mut messages = Vec::new();
    if spec.cached {
        match compile_runtime_object_inner(
            &spec.unit,
            &spec.source,
            &spec.input,
            &spec.args,
            directory,
            identity,
            &spec.hint,
            false,
            &mut messages,
        ) {
            Ok((compiled, wrote_cache)) => {
                let result = stage_runtime_object(&compiled, &spec.output, spec.stage_label);
                RuntimeJobOutcome {
                    result,
                    messages,
                    wrote_cache,
                }
            }
            Err(error) => RuntimeJobOutcome {
                result: Err(error),
                messages,
                wrote_cache: false,
            },
        }
    } else {
        let source_path = directory.join(spec.input.as_ref());
        if let Err(error) = fs::write(&source_path, spec.source.as_ref()) {
            return RuntimeJobOutcome {
                result: Err(io_error(spec.write_label, &source_path, error)),
                messages,
                wrote_cache: false,
            };
        }
        let mut command = Command::new(tool("TSUZURI_CLANG", "clang"));
        command
            .args(&spec.args)
            .arg(&source_path)
            .arg("-o")
            .arg(&spec.output);
        let result = run_tool(&mut command, &spec.hint).map(|output| {
            collect_message(&mut messages, output);
        });
        RuntimeJobOutcome {
            result,
            messages,
            wrote_cache: false,
        }
    }
}

struct RuntimeJobTask {
    index: usize,
    cache_entry: Option<(Arc<crate::cache::BuildCache>, String)>,
    prefix_messages: Vec<String>,
}

fn compile_missed_runtime_job(
    spec: &RuntimeJobSpec,
    cache_entry: Option<&(Arc<crate::cache::BuildCache>, String)>,
    mut messages: Vec<String>,
    directory: &Path,
) -> RuntimeJobOutcome {
    if spec.cached {
        let output = directory.join(format!("{}.o", spec.unit));
        let real_dir = match crate::cache::real_path(directory) {
            Ok(dir) => dir,
            Err(error) => {
                return RuntimeJobOutcome {
                    result: Err(io_error("resolve runtime directory", directory, error)),
                    messages,
                    wrote_cache: false,
                };
            }
        };
        if let Err(error) = fs::write(real_dir.join(spec.input.as_ref()), spec.source.as_ref()) {
            return RuntimeJobOutcome {
                result: Err(io_error(
                    "write runtime source",
                    &real_dir.join(spec.input.as_ref()),
                    error,
                )),
                messages,
                wrote_cache: false,
            };
        }
        let mut command = Command::new(units::anchored(&tool("TSUZURI_CLANG", "clang")));
        command
            .current_dir(&real_dir)
            .args(&spec.args)
            .args(["-c", spec.input.as_ref(), "-o"])
            .arg(format!("{}.o", spec.unit));
        let message = match run_tool(&mut command, &spec.hint) {
            Ok(message) => message,
            Err(error) => {
                return RuntimeJobOutcome {
                    result: Err(error),
                    messages,
                    wrote_cache: false,
                };
            }
        };
        collect_message(&mut messages, message.clone());
        let mut wrote_cache = false;
        if let Some((cache, key)) = cache_entry {
            let paths = std::collections::BTreeMap::from([("artifact".to_owned(), output.clone())]);
            let diagnostics = if message.is_empty() {
                Vec::new()
            } else {
                vec![message]
            };
            match cache.store_entry(key, &paths, &diagnostics) {
                Ok(written) => wrote_cache = written,
                Err(error) => messages.push(format!("runtime object cache write failed: {error}")),
            }
        }
        let result = stage_runtime_object(&output, &spec.output, spec.stage_label);
        RuntimeJobOutcome {
            result,
            messages,
            wrote_cache,
        }
    } else {
        let source_path = directory.join(spec.input.as_ref());
        if let Err(error) = fs::write(&source_path, spec.source.as_ref()) {
            return RuntimeJobOutcome {
                result: Err(io_error(spec.write_label, &source_path, error)),
                messages,
                wrote_cache: false,
            };
        }
        let mut command = Command::new(tool("TSUZURI_CLANG", "clang"));
        command
            .args(&spec.args)
            .arg(&source_path)
            .arg("-o")
            .arg(&spec.output);
        let result = run_tool(&mut command, &spec.hint).map(|output| {
            collect_message(&mut messages, output);
        });
        RuntimeJobOutcome {
            result,
            messages,
            wrote_cache: false,
        }
    }
}

struct RuntimeJobsShared {
    specs: Vec<RuntimeJobSpec>,
    tasks: Vec<RuntimeJobTask>,
    next: AtomicUsize,
    directory: PathBuf,
    slots: Arc<units::SlotPool>,
    outcomes: Mutex<Vec<Option<RuntimeJobOutcome>>>,
    completed: Condvar,
}

/// Manages runtime object compiles overlapped with codegen-unit compilation under `units::jobs()`
/// (PB47). Preserves exact serial artifact paths, message ordering, first-error semantics, single
/// deferred `evict_if_due(EVICT_INTERVAL_MS)` cleanup, and joins all workers on `Drop`.
struct RuntimeJobs {
    clang: OsString,
    serial: Vec<RuntimeJobSpec>,
    serial_directory: PathBuf,
    serial_identity: Option<Arc<crate::cache::ToolIdentity>>,
    /// Outcomes already resolved synchronously on the main thread when every job hit prebuilt or
    /// `<cache>/runtime/` (zero worker threads spawned on warm runtime builds).
    ready_outcomes: Vec<(RuntimeJobStage, RuntimeJobOutcome)>,
    parallel: Option<Arc<RuntimeJobsShared>>,
    runtime_cache: Option<Arc<crate::cache::BuildCache>>,
    workers: Vec<std::thread::JoinHandle<()>>,
    pre_unit_done: bool,
    serial_post_done: bool,
    pre_unit_messages: Vec<String>,
    any_wrote_cache: bool,
    evicted: bool,
    finished: bool,
}

impl RuntimeJobs {
    fn start(
        specs: Vec<RuntimeJobSpec>,
        directory: PathBuf,
        identity: Option<Arc<crate::cache::ToolIdentity>>,
    ) -> Self {
        let clang = tool("TSUZURI_CLANG", "clang");
        if specs.is_empty() {
            return Self {
                clang,
                serial: Vec::new(),
                serial_directory: directory,
                serial_identity: identity,
                ready_outcomes: Vec::new(),
                parallel: None,
                runtime_cache: None,
                workers: Vec::new(),
                pre_unit_done: true,
                serial_post_done: true,
                pre_unit_messages: Vec::new(),
                any_wrote_cache: false,
                evicted: true,
                finished: false,
            };
        }
        let jobs = units::jobs();
        if jobs <= 1 {
            return Self {
                clang,
                serial: specs,
                serial_directory: directory,
                serial_identity: identity,
                ready_outcomes: Vec::new(),
                parallel: None,
                runtime_cache: None,
                workers: Vec::new(),
                pre_unit_done: false,
                serial_post_done: false,
                pre_unit_messages: Vec::new(),
                any_wrote_cache: false,
                evicted: false,
                finished: false,
            };
        }
        // Resolve fast prebuilt / `<cache>/runtime/` hits on the main thread and open the runtime
        // cache directory at most once before spawning workers, preventing concurrent
        // `BuildCache::open` races on a fresh cache and avoiding worker threads on warm builds.
        let mut outcome_slots: Vec<Option<RuntimeJobOutcome>> =
            (0..specs.len()).map(|_| None).collect();
        let mut tasks = Vec::new();
        let mut opened_cache: Option<Result<Arc<crate::cache::BuildCache>, String>> = None;
        for (index, spec) in specs.iter().enumerate() {
            if !spec.cached {
                tasks.push(RuntimeJobTask {
                    index,
                    cache_entry: None,
                    prefix_messages: Vec::new(),
                });
                continue;
            }
            let output = directory.join(format!("{}.o", spec.unit));
            let mut prefix_messages = Vec::new();
            match crate::runtime_cache::prebuilt(
                &spec.unit,
                &spec.source,
                &spec.args,
                identity.as_deref(),
            ) {
                Ok(Some(bytes)) => {
                    let result = fs::write(&output, bytes)
                        .map_err(|error| io_error("stage bundled runtime", &output, error))
                        .and_then(|()| {
                            stage_runtime_object(&output, &spec.output, spec.stage_label)
                        });
                    outcome_slots[index] = Some(RuntimeJobOutcome {
                        result,
                        messages: prefix_messages,
                        wrote_cache: false,
                    });
                    continue;
                }
                Ok(None) => {}
                Err(error) => prefix_messages.push(format!(
                    "bundled runtime object unavailable; rebuilding: {error}"
                )),
            }
            let mut cache_entry = None;
            if let Some(id) = identity.as_deref()
                && let Some(root) = crate::cache::default_root()
                && let Some(key) =
                    crate::cache::runtime_key(&spec.unit, spec.source.as_bytes(), &spec.args, id)
            {
                let cache_res = opened_cache.get_or_insert_with(|| {
                    crate::cache::BuildCache::open(&root)
                        .and_then(|_| crate::cache::BuildCache::open(&root.join("runtime")))
                        .map(Arc::new)
                        .map_err(|error| error.to_string())
                });
                match cache_res {
                    Ok(cache) => match cache.load(&key) {
                        Ok(Some(mut artifact)) if artifact.files.len() == 1 => {
                            let bytes = artifact
                                .files
                                .remove("artifact")
                                .expect("cache artifact")
                                .bytes;
                            let result = fs::write(&output, bytes)
                                .map_err(|error| io_error("restore runtime object", &output, error))
                                .and_then(|()| {
                                    stage_runtime_object(&output, &spec.output, spec.stage_label)
                                });
                            prefix_messages.extend(artifact.messages);
                            outcome_slots[index] = Some(RuntimeJobOutcome {
                                result,
                                messages: prefix_messages,
                                wrote_cache: false,
                            });
                            continue;
                        }
                        Ok(_) => cache_entry = Some((Arc::clone(cache), key)),
                        Err(error) => {
                            prefix_messages.push(format!(
                                "runtime object cache read failed; rebuilding: {error}"
                            ));
                            cache_entry = Some((Arc::clone(cache), key));
                        }
                    },
                    Err(error) => {
                        prefix_messages.push(format!("runtime object cache disabled: {error}"));
                    }
                }
            }
            tasks.push(RuntimeJobTask {
                index,
                cache_entry,
                prefix_messages,
            });
        }
        let runtime_cache = opened_cache.and_then(Result::ok);
        if tasks.is_empty() {
            let ready_outcomes: Vec<(RuntimeJobStage, RuntimeJobOutcome)> = specs
                .iter()
                .zip(outcome_slots)
                .map(|(spec, outcome)| (spec.stage, outcome.expect("all warm jobs resolved")))
                .collect();
            return Self {
                clang,
                serial: Vec::new(),
                serial_directory: PathBuf::new(),
                serial_identity: None,
                ready_outcomes,
                parallel: None,
                runtime_cache,
                workers: Vec::new(),
                pre_unit_done: false,
                serial_post_done: true,
                pre_unit_messages: Vec::new(),
                any_wrote_cache: false,
                evicted: true,
                finished: false,
            };
        }
        tasks.sort_by_key(|task| (specs[task.index].kind.priority(), task.index));
        let worker_count = tasks.len().min(jobs);
        let shared = Arc::new(RuntimeJobsShared {
            specs,
            tasks,
            next: AtomicUsize::new(0),
            directory,
            slots: Arc::new(units::SlotPool::new(jobs)),
            outcomes: Mutex::new(outcome_slots),
            completed: Condvar::new(),
        });
        let mut workers = Vec::with_capacity(worker_count);
        for worker_index in 0..worker_count {
            let shared = Arc::clone(&shared);
            workers.push(
                std::thread::Builder::new()
                    .name(format!("tsuzuri-runtime-{worker_index}"))
                    .spawn(move || {
                        crate::timings::without_timings(|| {
                            loop {
                                if shared.next.load(Ordering::Relaxed) >= shared.tasks.len() {
                                    return;
                                }
                                let permit = shared.slots.acquire();
                                let pos = shared.next.fetch_add(1, Ordering::Relaxed);
                                if pos >= shared.tasks.len() {
                                    return;
                                }
                                let task = &shared.tasks[pos];
                                let outcome = compile_missed_runtime_job(
                                    &shared.specs[task.index],
                                    task.cache_entry.as_ref(),
                                    task.prefix_messages.clone(),
                                    &shared.directory,
                                );
                                drop(permit);
                                let mut guard = shared
                                    .outcomes
                                    .lock()
                                    .expect("runtime job outcomes poisoned");
                                guard[task.index] = Some(outcome);
                                shared.completed.notify_all();
                            }
                        });
                    })
                    .expect("spawn runtime worker thread"),
            );
        }
        Self {
            clang,
            serial: Vec::new(),
            serial_directory: PathBuf::new(),
            serial_identity: None,
            ready_outcomes: Vec::new(),
            parallel: Some(shared),
            runtime_cache,
            workers,
            pre_unit_done: false,
            serial_post_done: false,
            pre_unit_messages: Vec::new(),
            any_wrote_cache: false,
            evicted: false,
            finished: false,
        }
    }

    /// True iff at least one runtime unit missed prebuilt / `<cache>/runtime/` and is compiling
    /// on background workers (`jobs > 1`).
    fn has_pending_compiles(&self) -> bool {
        self.parallel.is_some()
    }

    fn slots(&self) -> Option<&units::SlotPool> {
        self.parallel.as_deref().map(|shared| shared.slots.as_ref())
    }

    fn acquire_slot_timed(&self) -> Option<units::SlotGuard<'_>> {
        let pool = self.slots()?;
        let started = crate::timings::start();
        let guard = pool.acquire();
        finish_tool_timing(&self.clang, started);
        Some(guard)
    }

    fn acquire_slots_up_to_timed(&self, max: usize) -> Option<units::SlotGuard<'_>> {
        let pool = self.slots()?;
        let started = crate::timings::start();
        let guard = pool.acquire_up_to(max);
        finish_tool_timing(&self.clang, started);
        Some(guard)
    }

    fn run_pre_unit_if_serial(&mut self) -> Result<(), Diagnostic> {
        if self.parallel.is_some() || self.pre_unit_done || !self.ready_outcomes.is_empty() {
            return Ok(());
        }
        for spec in &self.serial {
            if spec.stage != RuntimeJobStage::PreUnit {
                continue;
            }
            let outcome = run_runtime_job(
                spec,
                &self.serial_directory,
                self.serial_identity.as_deref(),
            );
            self.any_wrote_cache |= outcome.wrote_cache;
            self.pre_unit_messages.extend(outcome.messages);
            if let Err(error) = outcome.result {
                self.evict_runtime_cache_if_needed();
                return Err(error);
            }
        }
        self.pre_unit_done = true;
        Ok(())
    }

    fn wait_pre_unit(&mut self) -> Result<(), Diagnostic> {
        if self.pre_unit_done {
            return Ok(());
        }
        if !self.ready_outcomes.is_empty() {
            let pre_err = self.ready_outcomes.iter_mut().find_map(|(stage, outcome)| {
                (*stage == RuntimeJobStage::PreUnit && outcome.result.is_err())
                    .then(|| std::mem::replace(&mut outcome.result, Ok(())).unwrap_err())
            });
            if let Some(error) = pre_err {
                self.ready_outcomes.clear();
                self.finished = true;
                return Err(error);
            }
            self.pre_unit_done = true;
            return Ok(());
        }
        let Some(shared) = self.parallel.clone() else {
            return Ok(());
        };
        let pre_indices: Vec<usize> = shared
            .specs
            .iter()
            .enumerate()
            .filter_map(|(i, spec)| (spec.stage == RuntimeJobStage::PreUnit).then_some(i))
            .collect();
        if pre_indices.is_empty() {
            self.pre_unit_done = true;
            return Ok(());
        }
        let already_done = {
            let guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            pre_indices.iter().all(|&i| guard[i].is_some())
        };
        if !already_done {
            let started = crate::timings::start();
            let mut guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            while !pre_indices.iter().all(|&i| guard[i].is_some()) {
                guard = shared
                    .completed
                    .wait(guard)
                    .expect("runtime job outcomes poisoned");
            }
            drop(guard);
            finish_tool_timing(&self.clang, started);
        }
        let pre_failed = {
            let guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            pre_indices
                .iter()
                .any(|&i| matches!(guard[i].as_ref(), Some(o) if o.result.is_err()))
        };
        if pre_failed {
            self.parallel = None;
            self.join_workers_strict();
            let mut guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            for outcome in guard.iter().flatten() {
                self.any_wrote_cache |= outcome.wrote_cache;
            }
            self.evict_runtime_cache_if_needed();
            self.finished = true;
            for &i in &pre_indices {
                if let Some(outcome) = guard[i].take()
                    && let Err(error) = outcome.result
                {
                    return Err(error);
                }
            }
        }
        self.pre_unit_done = true;
        Ok(())
    }

    fn fail_stage2(&mut self, stage2_err: Diagnostic) -> Diagnostic {
        if let Some(shared) = self.parallel.take() {
            self.join_workers_strict();
            let mut guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            for outcome in guard.iter().flatten() {
                self.any_wrote_cache |= outcome.wrote_cache;
            }
            self.evict_runtime_cache_if_needed();
            for (i, spec) in shared.specs.iter().enumerate() {
                if spec.stage == RuntimeJobStage::PreUnit
                    && let Some(outcome) = guard[i].take()
                    && let Err(error) = outcome.result
                {
                    return error;
                }
            }
        } else if !self.ready_outcomes.is_empty() {
            for (stage, outcome) in &mut self.ready_outcomes {
                if *stage == RuntimeJobStage::PreUnit && outcome.result.is_err() {
                    return std::mem::replace(&mut outcome.result, Ok(())).unwrap_err();
                }
            }
        } else {
            self.evict_runtime_cache_if_needed();
        }
        stage2_err
    }

    fn run_post_unit_if_serial(
        &mut self,
        unit_messages: &mut Vec<String>,
        messages: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        if self.parallel.is_some() || self.serial_post_done {
            return Ok(());
        }
        messages.append(&mut self.pre_unit_messages);
        messages.append(unit_messages);
        for spec in &self.serial {
            if spec.stage != RuntimeJobStage::PostUnit {
                continue;
            }
            let outcome = run_runtime_job(
                spec,
                &self.serial_directory,
                self.serial_identity.as_deref(),
            );
            self.any_wrote_cache |= outcome.wrote_cache;
            messages.extend(outcome.messages);
            if let Err(error) = outcome.result {
                self.evict_runtime_cache_if_needed();
                return Err(error);
            }
        }
        self.evict_runtime_cache_if_needed();
        self.serial_post_done = true;
        self.finished = true;
        Ok(())
    }

    fn finish(
        &mut self,
        unit_messages: &mut Vec<String>,
        final_clang: Option<Result<String, Diagnostic>>,
        messages: &mut Vec<String>,
    ) -> Result<Option<String>, Diagnostic> {
        if self.finished {
            return final_clang.transpose();
        }
        if let Some(shared) = self.parallel.take() {
            let already_done = {
                let guard = shared
                    .outcomes
                    .lock()
                    .expect("runtime job outcomes poisoned");
                guard.iter().all(Option::is_some)
            };
            let started = (!already_done).then(crate::timings::start).flatten();
            self.join_workers_strict();
            finish_tool_timing(&self.clang, started);
            let mut guard = shared
                .outcomes
                .lock()
                .expect("runtime job outcomes poisoned");
            let mut outcomes: Vec<RuntimeJobOutcome> = guard
                .drain(..)
                .map(|o| o.expect("every runtime job completed"))
                .collect();
            drop(guard);
            for outcome in &outcomes {
                self.any_wrote_cache |= outcome.wrote_cache;
            }
            self.evict_runtime_cache_if_needed();
            // Serial error precedence: PreUnit -> PostUnit -> final compile-only Clang.
            for (spec, outcome) in shared.specs.iter().zip(&mut outcomes) {
                if spec.stage == RuntimeJobStage::PreUnit && outcome.result.is_err() {
                    return Err(std::mem::replace(&mut outcome.result, Ok(())).unwrap_err());
                }
            }
            for (spec, outcome) in shared.specs.iter().zip(&mut outcomes) {
                if spec.stage == RuntimeJobStage::PostUnit && outcome.result.is_err() {
                    return Err(std::mem::replace(&mut outcome.result, Ok(())).unwrap_err());
                }
            }
            let clang_output = final_clang.transpose()?;
            // Serial message order: PreUnit -> unit_messages -> PostUnit.
            for (spec, outcome) in shared.specs.iter().zip(&mut outcomes) {
                if spec.stage == RuntimeJobStage::PreUnit {
                    messages.append(&mut outcome.messages);
                }
            }
            messages.append(unit_messages);
            for (spec, outcome) in shared.specs.iter().zip(&mut outcomes) {
                if spec.stage == RuntimeJobStage::PostUnit {
                    messages.append(&mut outcome.messages);
                }
            }
            self.finished = true;
            return Ok(clang_output);
        }
        if !self.ready_outcomes.is_empty() {
            let mut ready = std::mem::take(&mut self.ready_outcomes);
            for (stage, outcome) in &mut ready {
                if *stage == RuntimeJobStage::PreUnit && outcome.result.is_err() {
                    return Err(std::mem::replace(&mut outcome.result, Ok(())).unwrap_err());
                }
            }
            for (stage, outcome) in &mut ready {
                if *stage == RuntimeJobStage::PostUnit && outcome.result.is_err() {
                    return Err(std::mem::replace(&mut outcome.result, Ok(())).unwrap_err());
                }
            }
            let clang_output = final_clang.transpose()?;
            for (stage, outcome) in &mut ready {
                if *stage == RuntimeJobStage::PreUnit {
                    messages.append(&mut outcome.messages);
                }
            }
            messages.append(unit_messages);
            for (stage, outcome) in &mut ready {
                if *stage == RuntimeJobStage::PostUnit {
                    messages.append(&mut outcome.messages);
                }
            }
            self.finished = true;
            return Ok(clang_output);
        }
        // Empty specs case: just flush unit_messages and check final_clang.
        messages.append(&mut self.pre_unit_messages);
        messages.append(unit_messages);
        self.evict_runtime_cache_if_needed();
        self.finished = true;
        final_clang.transpose()
    }

    fn evict_runtime_cache_if_needed(&mut self) {
        if self.evicted || !self.any_wrote_cache {
            return;
        }
        self.evicted = true;
        if let Some(cache) = &self.runtime_cache {
            let _ = cache.evict_if_due(crate::cache::EVICT_INTERVAL_MS);
        } else if let Some(root) = crate::cache::default_root()
            && let Ok(cache) = crate::cache::BuildCache::open(&root.join("runtime"))
        {
            let _ = cache.evict_if_due(crate::cache::EVICT_INTERVAL_MS);
        }
    }

    fn join_workers_strict(&mut self) {
        for worker in self.workers.drain(..) {
            worker.join().expect("a runtime worker does not panic");
        }
    }
}

impl Drop for RuntimeJobs {
    fn drop(&mut self) {
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn finish_tool_timing(program: &OsStr, started: Option<std::time::Instant>) {
    if started.is_some() {
        let stem = Path::new(program)
            .file_stem()
            .unwrap_or(program)
            .to_string_lossy();
        crate::timings::finish(&format!("tool.{stem}"), started);
    }
}

/// The object of `source`, compiled with `args` for `unit`: the bundled one, the one in the runtime cache, or a
/// fresh compile of `input` in `directory` (which a failure reports with `hint`) that is then stored.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_runtime_object(
    unit: &str,
    source: &str,
    input: &str,
    args: &[OsString],
    directory: &Path,
    identity: Option<&crate::cache::ToolIdentity>,
    hint: &str,
    messages: &mut Vec<String>,
) -> Result<PathBuf, Diagnostic> {
    let (output, _) = compile_runtime_object_inner(
        unit, source, input, args, directory, identity, hint, true, messages,
    )?;
    Ok(output)
}

#[allow(clippy::too_many_arguments)]
fn compile_runtime_object_inner(
    unit: &str,
    source: &str,
    input: &str,
    args: &[OsString],
    directory: &Path,
    identity: Option<&crate::cache::ToolIdentity>,
    hint: &str,
    evict: bool,
    messages: &mut Vec<String>,
) -> Result<(PathBuf, bool), Diagnostic> {
    let output = directory.join(format!("{unit}.o"));
    match crate::runtime_cache::prebuilt(unit, source, args, identity) {
        Ok(Some(bytes)) => {
            fs::write(&output, bytes)
                .map_err(|error| io_error("stage bundled runtime", &output, error))?;
            return Ok((output, false));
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
                return Ok((output, false));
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
    let mut command = Command::new(units::anchored(&tool("TSUZURI_CLANG", "clang")));
    command
        .current_dir(&directory)
        .args(args)
        .args(["-c", input, "-o"])
        .arg(format!("{unit}.o"));
    let message = run_tool(&mut command, hint)?;
    collect_message(messages, message.clone());
    let mut wrote_cache = false;
    if let Some((cache, key)) = cache {
        let paths = std::collections::BTreeMap::from([("artifact".to_owned(), output.clone())]);
        let diagnostics = if message.is_empty() {
            Vec::new()
        } else {
            vec![message]
        };
        match cache.store_entry(&key, &paths, &diagnostics) {
            Ok(written) => {
                wrote_cache = written;
                if written && evict {
                    let _ = cache.evict_if_due(crate::cache::EVICT_INTERVAL_MS);
                }
            }
            Err(error) => messages.push(format!("runtime object cache write failed: {error}")),
        }
    }
    Ok((output, wrote_cache))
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
    let Some(metadata) = inspect_protected_output(output)? else {
        return Ok(());
    };
    let inputs = project.input_files(|source| source.origin == ModuleOrigin::User);
    protect_existing_output(inputs, output, &metadata)
}

#[cfg(all(test, unix))]
fn protect_source(input: &Path, output: &Path) -> Result<(), Diagnostic> {
    let Some(metadata) = inspect_protected_output(output)? else {
        return Ok(());
    };
    protect_existing_output(std::iter::once(input), output, &metadata)
}

fn inspect_protected_output(output: &Path) -> Result<Option<fs::Metadata>, Diagnostic> {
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
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error("inspect output", output, error)),
    }
}

/// Checks whether any input shares identity with an existing regular non-symlink `output` (PB38):
/// hoists `output` resolution once outside the loop; Unix compares `(dev, ino)` directly without
/// per-input `canonicalize`, and Windows memoizes `cache::real_path` per unique parent directory.
fn protect_existing_output<'a>(
    inputs: impl IntoIterator<Item = &'a Path>,
    output: &Path,
    metadata: &fs::Metadata,
) -> Result<(), Diagnostic> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = output;
        let (out_dev, out_ino) = (metadata.dev(), metadata.ino());
        for input in inputs {
            let input_metadata =
                fs::metadata(input).map_err(|error| io_error("inspect source", input, error))?;
            if input_metadata.dev() == out_dev && input_metadata.ino() == out_ino {
                return Err(driver_error_of(
                    DiagnosticKind::OutputOverwritesInput,
                    "refusing to overwrite the input source",
                ));
            }
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        let destination = crate::cache::real_path(output)
            .map_err(|error| io_error("resolve output", output, error))?;
        let output_handle = same_file::Handle::from_path(output)
            .map_err(|error| io_error("compare file identity", output, error))?;
        let mut parents: std::collections::HashMap<PathBuf, PathBuf> =
            std::collections::HashMap::new();
        for input in inputs {
            let input_meta = fs::symlink_metadata(input)
                .map_err(|error| io_error("resolve source", input, error))?;
            let source = if input_meta.file_type().is_symlink() {
                crate::cache::real_path(input)
                    .map_err(|error| io_error("resolve source", input, error))?
            } else if let Some(file_name) = input.file_name() {
                let parent = input
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let real_parent = match parents.get(parent) {
                    Some(cached) => cached.as_path(),
                    None => {
                        let resolved = crate::cache::real_path(parent)
                            .map_err(|error| io_error("resolve source", input, error))?;
                        parents.insert(parent.to_path_buf(), resolved);
                        parents.get(parent).unwrap().as_path()
                    }
                };
                real_parent.join(file_name)
            } else {
                crate::cache::real_path(input)
                    .map_err(|error| io_error("resolve source", input, error))?
            };
            if source == destination {
                return Err(driver_error_of(
                    DiagnosticKind::OutputOverwritesInput,
                    "refusing to overwrite the input source",
                ));
            }
            let input_handle = same_file::Handle::from_path(input)
                .map_err(|error| io_error("compare file identity", output, error))?;
            if input_handle == output_handle {
                return Err(driver_error_of(
                    DiagnosticKind::OutputOverwritesInput,
                    "refusing to overwrite the input source",
                ));
            }
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        let destination =
            fs::canonicalize(output).map_err(|error| io_error("resolve output", output, error))?;
        for input in inputs {
            let source = fs::canonicalize(input)
                .map_err(|error| io_error("resolve source", input, error))?;
            if source == destination {
                return Err(driver_error_of(
                    DiagnosticKind::OutputOverwritesInput,
                    "refusing to overwrite the input source",
                ));
            }
        }
        Ok(())
    }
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

pub struct TemporaryDirectory {
    pub path: PathBuf,
    removed: bool,
}

impl TemporaryDirectory {
    pub fn new(parent: &Path) -> Result<Self, Diagnostic> {
        let parent = crate::cache::real_path(parent)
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

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly_recursive(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_symlink() {
        return;
    }
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    if metadata.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            clear_readonly_recursive(&entry.path());
        }
    }
}

fn remove_dir_all_retrying(path: &Path) -> io::Result<()> {
    for delay_ms in [5u64, 15, 30, 60, 120, 250, 500, 1000] {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error)
                if error.kind() == io::ErrorKind::DirectoryNotEmpty
                    || (cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 145))) =>
            {
                #[cfg(windows)]
                clear_readonly_recursive(path);
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            Err(error) => return Err(error),
        }
    }
    #[cfg(windows)]
    clear_readonly_recursive(path);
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
#[path = "driver/tests.rs"]
mod unit_tests;
