use super::*;
use std::process::Stdio;
use std::sync::{Mutex, atomic::AtomicUsize};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct TestOptions {
    pub target: Target,
    pub optimization: u8,
    pub filter: Option<String>,
    pub indices: Vec<usize>,
    /// `None` selects [`DEFAULT_WASM_MAX_MEMORY`]; only valid for WASM targets.
    pub wasm_max_memory: Option<u64>,
    /// `None` selects [`DEFAULT_WASM_STACK_SIZE`]; only valid for WASM targets.
    pub wasm_stack_size: Option<u64>,
    /// Count the regions of the user's code that passing tests run (`--coverage`, native only).
    pub coverage: bool,
    /// The property-test seed (`--seed`) instead of `llvm::DEFAULT_PROPERTY_SEED`.
    pub seed: Option<u64>,
    /// A named native target (`--target TRIPLE`); `None` is the machine the compiler runs on and
    /// every non-native target. A target this machine cannot run needs `TSUZURI_RUNNER`.
    pub triple: Option<Triple>,
    /// Who turns the runner's IR into an object: Clang, or the fast backend (PB05).
    pub backend: Backend,
    /// Force the counting heap even for tests that do not use `Alloc`.
    pub allocator: llvm::Allocator,
    /// A21: the sources (path, text) whose trap locations a native runner reports, so that a test
    /// that breaks a contract line names it. Empty: no trap locations (the default).
    pub trap_sources: Vec<(String, String)>,
    /// A23: report the integer arithmetic of the tests that wraps; `None` (the default) does not.
    /// `tsuzuri test` reports it and fails the tests that wrap, unless `--allow-overflow`.
    pub overflow: Option<OverflowTests>,
    /// M17: `[macos] min_version` from the root manifest, if set.
    pub macos_min_version: Option<crate::target::MacosVersion>,
    /// W30 Phase 1: `--cet-compat`.
    pub cet_compat: Option<bool>,
    /// W30 Phase 2: `--cf-guard`.
    pub cf_guard: Option<CfGuard>,
}

/// The integer overflow report of a test run (A23).
#[derive(Clone, Debug)]
pub struct OverflowTests {
    /// Whether a test whose arithmetic wraps fails; `tsuzuri test --allow-overflow` clears it.
    pub fail: bool,
    /// The sources of the report, as `Project::overflow_sources` gives them.
    pub sources: Vec<crate::overflow::Source>,
}

impl Default for TestOptions {
    fn default() -> Self {
        Self {
            target: Target::Native,
            optimization: 0,
            filter: None,
            indices: Vec::new(),
            wasm_max_memory: None,
            wasm_stack_size: None,
            coverage: false,
            seed: None,
            triple: None,
            backend: Backend::Llvm,
            allocator: llvm::Allocator::System,
            trap_sources: Vec::new(),
            overflow: None,
            macos_min_version: None,
            cet_compat: None,
            cf_guard: None,
        }
    }
}

impl TestOptions {
    pub fn includes(&self, test: &crate::check::CheckedTest) -> bool {
        (self.indices.is_empty() || self.indices.contains(&test.index))
            && self
                .filter
                .as_ref()
                .is_none_or(|filter| format!("{}.{}", test.module, test.name).contains(filter))
    }

    /// Where the tests run: the named target, or the machine the compiler runs on.
    pub fn platform(&self) -> Platform {
        Platform::new(self.triple)
    }
}

#[derive(Debug)]
pub struct TestResult {
    pub case: crate::check::CheckedTest,
    pub failure: Option<String>,
    /// The end of the standard error of a failed test, such as a property's counterexample.
    pub output: String,
    /// A23: the overflow reports of the test, without `warning: `, whether it failed or not.
    pub overflow: Vec<String>,
    pub duration_ms: u128,
}

#[derive(Debug)]
pub struct TestReport {
    pub results: Vec<TestResult>,
    pub ignored: usize,
    pub duration_ms: u128,
    pub messages: Vec<String>,
    /// The merged counters of the passing tests, with `TestOptions::coverage`.
    pub coverage: Option<CoverageRun>,
}

/// What `tsuzuri test --coverage` counted: one counter per region of `plan`.
#[derive(Debug)]
pub struct CoverageRun {
    pub plan: crate::coverage::CoveragePlan,
    pub counts: Vec<u64>,
    /// The failed tests, whose counts are left out because they end before writing them.
    pub excluded_failed: usize,
}

pub fn run_tests(module: &CheckedModule, options: &TestOptions) -> Result<TestReport, Diagnostic> {
    run_tests_linked(module, options, &LinkInputs::default())
}

/// Like [`run_tests`], linking the host `links` into the native test executable.
pub fn run_tests_linked(
    module: &CheckedModule,
    options: &TestOptions,
    links: &LinkInputs,
) -> Result<TestReport, Diagnostic> {
    run_with_timeout(module, options, links, Duration::from_secs(30))
}

fn run_with_timeout(
    module: &CheckedModule,
    options: &TestOptions,
    links: &LinkInputs,
    timeout: Duration,
) -> Result<TestReport, Diagnostic> {
    if options.optimization > 3 {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "test optimization must be between 0 and 3",
        ));
    }
    if !links.is_empty() {
        if options.target.is_wasm() {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                links.requires_build_message(),
            ));
        }
        links.check_shape()?;
        if links.has_macos_inputs() && !options.platform().mach_o() {
            return Err(driver_error_of(
                DiagnosticKind::OptionUnsupportedPlatform,
                "--framework, -F and --rpath apply only to macOS targets; build for aarch64-apple-darwin or on a Mac, or remove them",
            ));
        }
        links.check_readable()?;
    }
    if !options.target.is_wasm()
        && (options.wasm_max_memory.is_some() || options.wasm_stack_size.is_some())
    {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "--wasm-max-memory and --wasm-stack-size require --target wasm32 or wasm64",
        ));
    }
    if options.coverage && options.target.is_wasm() {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "test coverage supports only the native target",
        ));
    }
    if options.backend == Backend::Fast && options.target.is_wasm() {
        return Err(driver_error_of(
            DiagnosticKind::FastBackendUnsupportedOption,
            "--backend fast tests only the native target; use --backend llvm to test a WebAssembly target",
        ));
    }
    if options.backend == Backend::Fast
        && (options.cet_compat.is_some() || options.cf_guard.is_some())
    {
        return Err(driver_error_of(
            DiagnosticKind::FastBackendUnsupportedOption,
            "--backend fast does not support --cet-compat or --cf-guard; remove it or use --backend llvm",
        ));
    }
    let platform = options.platform();
    validate_windows_hardening(
        platform,
        options.target,
        if options.target.is_wasm() {
            Emit::Wasm
        } else {
            Emit::Executable
        },
        options.cet_compat,
        options.cf_guard,
    )?;
    if let Some(triple) = options.triple {
        if options.target != Target::Native {
            return Err(driver_error_of(
                DiagnosticKind::OptionInvalidValue,
                format!(
                    "--target {} names a native target, not WebAssembly",
                    triple.name()
                ),
            ));
        }
        if options.coverage && platform.cross() {
            return Err(driver_error_of(
                DiagnosticKind::OptionRequiresBuild,
                format!(
                    "test coverage needs a target this machine runs; run 'tsuzuri test --coverage' on a {} machine",
                    triple.name()
                ),
            ));
        }
    }
    // The tests of a target this machine cannot run go through the user's runner, and a missing
    // one is no reason to build first.
    let prefix = foreign_runner(platform, "tests", "'tsuzuri test'")?;
    wasm_memory_limits(
        options.target,
        options.wasm_max_memory,
        options.wasm_stack_size,
    )?;
    let started = Instant::now();
    if options.target.is_wasm() {
        run_tool(
            Command::new("node").arg("--version"),
            "WASM tests require Node.js on PATH",
        )?;
    }
    if options.target == Target::Wasm64 {
        // Validates an empty module with one 64-bit memory.
        run_tool(
            Command::new("node").args([
                "-e",
                "process.exit(WebAssembly.validate(new Uint8Array([0,97,115,109,1,0,0,0,5,3,1,4,0])) ? 0 : 1)",
            ]),
            "WASM64 tests require Node.js with memory64 support (Node.js 24 or newer)",
        )?;
    }
    let selected: Vec<_> = module
        .tests
        .iter()
        .filter(|test| options.includes(test))
        .cloned()
        .collect();
    let ignored = module.tests.len() - selected.len();
    let plan = options.coverage.then(|| crate::coverage::plan(module));
    if selected.is_empty() {
        return Ok(TestReport {
            results: Vec::new(),
            ignored,
            duration_ms: started.elapsed().as_millis(),
            messages: Vec::new(),
            coverage: plan.map(|plan| CoverageRun {
                counts: vec![0; plan.len()],
                plan,
                excluded_failed: 0,
            }),
        });
    }
    let temporary = TemporaryDirectory::new(&env::temp_dir())?;
    let mut messages = Vec::new();
    let mut runner = build_runner(
        module,
        &selected.iter().map(|test| test.index).collect::<Vec<_>>(),
        options,
        links,
        plan.as_ref(),
        &temporary.path,
        &mut messages,
    )?;
    if let Some(prefix) = prefix {
        let mut arguments = prefix.arguments;
        arguments.push(std::mem::take(&mut runner.program));
        arguments.append(&mut runner.arguments);
        runner.program = prefix.program;
        runner.arguments = arguments;
        runner.foreign = true;
    }
    let cursor = AtomicUsize::new(0);
    let results = Mutex::new(Vec::with_capacity(selected.len()));
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(32)
        .min(selected.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(case) = selected.get(index) else {
                        break;
                    };
                    let started = Instant::now();
                    let result =
                        execute_test(&runner, index, timeout).map(|(failure, output, overflow)| {
                            TestResult {
                                case: case.clone(),
                                output: if failure.is_some() {
                                    output
                                } else {
                                    String::new()
                                },
                                failure,
                                overflow,
                                duration_ms: started.elapsed().as_millis(),
                            }
                        });
                    results.lock().unwrap().push((case.index, result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(index, _)| *index);
    let results: Vec<TestResult> = results
        .into_iter()
        .map(|(_, result)| result)
        .collect::<Result<_, _>>()?;
    let coverage = match plan {
        Some(plan) => Some(merge_coverage(plan, &results, &runner)?),
        None => None,
    };
    temporary.close()?;
    Ok(TestReport {
        results,
        ignored,
        duration_ms: started.elapsed().as_millis(),
        messages,
        coverage,
    })
}

/// Adds up the counter files that the passing tests wrote (D12: failed tests write none).
fn merge_coverage(
    plan: crate::coverage::CoveragePlan,
    results: &[TestResult],
    runner: &Runner,
) -> Result<CoverageRun, Diagnostic> {
    let directory = runner
        .coverage
        .as_ref()
        .expect("a covered runner writes counter files");
    let mut counts = vec![0; plan.len()];
    let mut excluded_failed = 0;
    for (position, result) in results.iter().enumerate() {
        if result.failure.is_some() {
            excluded_failed += 1;
            continue;
        }
        let path = coverage_file(directory, position);
        let bytes =
            fs::read(&path).map_err(|error| io_error("read coverage counters", &path, error))?;
        crate::coverage::merge(&mut counts, &bytes).map_err(|message| {
            driver_error_of(
                DiagnosticKind::InvalidCoverageCounters,
                format!(
                    "invalid coverage counters in '{}': {message}",
                    path.display()
                ),
            )
        })?;
    }
    Ok(CoverageRun {
        plan,
        counts,
        excluded_failed,
    })
}

/// The counter file of the selected test at `position`.
fn coverage_file(directory: &Path, position: usize) -> PathBuf {
    directory.join(format!("coverage-{position}.bin"))
}

/// Refuses a `--coverage` output that would overwrite one of the project's sources (E2003).
pub fn check_coverage_output(project: &Project, output: &Path) -> Result<(), Diagnostic> {
    protect_sources(project, output)
}

/// Writes the lcov report of `coverage` for the project's user sources to `output` and
/// returns its files.
pub fn write_coverage(
    project: &Project,
    coverage: &CoverageRun,
    output: &Path,
) -> Result<Vec<crate::coverage::FileCoverage>, Diagnostic> {
    protect_sources(project, output)?;
    let paths: Vec<Option<String>> = project
        .sources
        .iter()
        .map(|source| {
            (source.origin == ModuleOrigin::User).then(|| {
                crate::cache::real_path(&source.path)
                    .unwrap_or_else(|_| source.path.clone())
                    .to_string_lossy()
                    .into_owned()
            })
        })
        .collect();
    let sources: Vec<Option<crate::coverage::CoverageSource<'_>>> = paths
        .iter()
        .zip(&project.sources)
        .map(|(path, source)| {
            path.as_deref().map(|path| crate::coverage::CoverageSource {
                path,
                text: &source.text,
            })
        })
        .collect();
    let files = crate::coverage::files(&coverage.plan, &coverage.counts, &sources);
    fs::write(output, crate::coverage::render_lcov(&files))
        .map_err(|error| io_error("write coverage report", output, error))?;
    Ok(files)
}

struct Runner {
    program: OsString,
    arguments: Vec<OsString>,
    /// The directory of the counter files of a covered native runner.
    coverage: Option<PathBuf>,
    /// Whether `program` is the command of `TSUZURI_RUNNER`, which starts the test executable.
    foreign: bool,
    /// A23: whether a test that reports an integer overflow fails.
    overflow_fails: bool,
}

/// A native test runner with debug information that runs one test when a debugger starts
/// `program` with `arguments` (G16 Phase 2).
#[derive(Debug)]
pub struct DebugRunner {
    pub case: crate::check::CheckedTest,
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub messages: Vec<String>,
}

/// Builds, without running it, the native runner of the one test that `options.indices`
/// selects, with debug information, at `output`; on macOS the DWARF goes to `<output>.dwarf`, as
/// for `build -g`. The runner holds only that test, so its argument is `0`. Like the C runtime,
/// the runner's entry has no debug information, so stepping stays in Tsuzuri code.
///
/// With `debug_map` (`--debug-map`, PB26) a macOS `-O0` runner is built from codegen units and,
/// when the unit cache keeps every object, linked from there, as `build --debug-map` does (PB23):
/// its debug map names the objects, no dsymutil runs, and no `<output>.dwarf` is written.
pub fn build_debug_runner(
    module: &CheckedModule,
    project: &Project,
    options: &TestOptions,
    links: &LinkInputs,
    output: &Path,
    debug_map: bool,
) -> Result<DebugRunner, Diagnostic> {
    let [index] = options.indices[..] else {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "debugging a test needs exactly one --index",
        ));
    };
    let Some(case) = module.tests.get(index).cloned() else {
        return Err(driver_error_of(
            DiagnosticKind::IndexOutOfRange,
            "test index is out of range; refresh the test list",
        ));
    };
    if options.target != Target::Native {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "debugging a test requires the native target",
        ));
    }
    let platform = options.platform();
    if platform.cross() {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "debugging a test needs a target this machine runs; use 'tsuzuri test --index N -g -o PATH' on a machine of that target",
        ));
    }
    if options.optimization > 3 {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "test optimization must be between 0 and 3",
        ));
    }
    validate_windows_hardening(
        platform,
        options.target,
        Emit::Executable,
        options.cet_compat,
        options.cf_guard,
    )?;
    if !links.is_empty() {
        links.check_shape()?;
        links.check_readable()?;
    }
    let dwarf = platform.mach_o().then(|| {
        let mut path = output.as_os_str().to_owned();
        path.push(".dwarf");
        PathBuf::from(path)
    });
    let pdb = msvc_linker_for(platform).then(|| pdb_path(output));
    for path in std::iter::once(output)
        .chain(dwarf.as_deref())
        .chain(pdb.as_deref())
    {
        protect_sources(project, path)?;
        protect_links(links, path)?;
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create output directory", parent, error))?;
    let mut temporary = TemporaryDirectory::new(parent)?;
    let _platform_scope = PlatformScope::enter(platform);
    let mut text = project.with_trap_sources(|sources| {
        llvm::emit_test_runner_with(
            module,
            &[index],
            llvm::TestRunnerOptions {
                seed: options.seed,
                allocator: options.allocator,
                debug: Some((sources, options.optimization != 0)),
                f16: f16_path_for(options.backend, platform, options.target, Cpu::Generic),
                ..llvm::TestRunnerOptions::default()
            },
        )
    })?;
    let specialization_refusals = llvm::take_specialization_refusals();
    if platform.windows() {
        text = llvm::windows_abi(text, module, true);
    }
    if pdb.is_some() {
        text = llvm::with_codeview(text);
    }
    let effective_cf = if platform.windows() && options.backend != Backend::Fast {
        effective_cf_guard_for(
            platform,
            options.target,
            Emit::Executable,
            options.cf_guard,
            cfg!(windows),
            &tool("TSUZURI_CLANG", "clang"),
        )
    } else {
        CfGuard::Off
    };
    if effective_cf != CfGuard::Off {
        text = llvm::with_cfguard(text, effective_cf == CfGuard::Checks);
    }
    let mut sys_libraries = crate::driver::system_libraries(module, &text, links);
    crate::driver::add_objc_libraries(&mut sys_libraries, &text, platform, links);
    crate::driver::add_com_libraries(&mut sys_libraries, &text, platform, links)?;
    let sys_frameworks = crate::driver::system_frameworks(module, &text, links);
    let sdk_link_args = crate::driver::prepare_link_extras(
        platform,
        &tool("TSUZURI_CLANG", "clang"),
        links,
        &sys_frameworks,
        &sys_libraries,
    )?;
    let link_extras = crate::driver::LinkExtras {
        system_libraries: &sys_libraries,
        system_frameworks: &sys_frameworks,
        sdk: &sdk_link_args,
    };
    let os_version_runtime = text.contains("declare i64 @tsuzuri_os_version(");
    let executable_path_runtime = text.contains("declare i64 @tsuzuri_os_executable_path(");
    let map_runtime = text.contains("declare i64 @tsuzuri_os_map(")
        || text.contains("declare i64 @tsuzuri_os_unmap(");
    // M10: the scheduler of an Objective-C image runs each tzroutine inside an autorelease pool.
    let objc_pools = crate::driver::objc_pools_runtime(&text, platform);
    let macos_choice = crate::driver::effective_macos_version(platform, options.macos_min_version)?;
    let sources = native_runtime_sources(&text, platform)?;
    let ir = temporary.path.join("tests.ll");
    let object = temporary.path.join("tests.o");
    let artifact = temporary.path.join(if platform.windows() {
        "tests.exe"
    } else {
        "tests"
    });
    let mut messages = Vec::new();
    if specialization_refusals > 0 {
        messages.push(llvm::specialization_refusal_notice(specialization_refusals));
    }
    let optimization = format!("-O{}", options.optimization);
    let debug_clang_id = crate::cache::default_root()
        .and_then(|_| crate::cache::tool_identity("TSUZURI_CLANG", "clang", Cpu::Generic).ok());
    // PB26: the objects of codegen units, as `build --debug-map` links them (PB23). The units of a runner that the
    // unit cache keeps (`cached`) are linked from there, and its debug map names them; others are linked from the
    // temporary directory, and dsymutil writes the `.dwarf`. A runner with failure domains is one module, as a
    // build with them is, and a link input may hold DWARF of its own that nothing keeps.
    let units = if debug_map
        && platform.mach_o()
        && options.optimization == 0
        && options.backend == Backend::Llvm
        && links.is_empty()
        && !text.contains(TRAP_RUNTIME_DECLARATION)
    {
        let names: std::collections::BTreeSet<&str> = module
            .functions
            .iter()
            .map(|function| function.module.as_str())
            .filter(|name| !name.starts_with('$'))
            .collect();
        let names: Vec<&str> = names.into_iter().collect();
        let mut args: Vec<OsString> = ["-x", "ir", "-Wno-override-module", "-g", "-O0"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.push(crate::driver::UNROLL_REPORT_OFF.into());
        args.extend(compile_args(platform, macos_choice));
        args.extend(
            crate::driver::selector_args(platform, false)
                .iter()
                .map(OsString::from),
        );
        args.extend(no_sdk_args(platform));
        let reachability = llvm::concurrency_reachability_flags(
            module,
            llvm::Entry::TestRunner,
            false,
            false,
            &text,
        );
        let reachability = (!reachability.is_empty()).then_some(&reachability);
        crate::driver::units::build_with_backend(
            &text,
            &names,
            &temporary.path,
            crate::driver::units::CompileBackend::Clang {
                clang: tool("TSUZURI_CLANG", "clang"),
                args,
                hint: cross_hint(platform, "tests require LLVM/Clang 17+ or TSUZURI_CLANG"),
                identity: debug_clang_id.as_ref(),
                profile: None,
            },
            reachability,
            &mut messages,
        )?
    } else {
        None
    };
    // The objects of the unit cache are linked through their `.o` hard links, as `build --debug-map` links them, for a
    // linker that tells an object by its extension; without the links the runner is linked from the temporary
    // directory and writes the `.dwarf`.
    let cached = units
        .as_ref()
        .and_then(|built| built.cached.as_deref())
        .and_then(debug_map::linkable);
    let linked_from_cache = cached.is_some();
    let module_input = if let Some(built) = &units {
        let objects = cached.as_ref().unwrap_or(&built.objects);
        crate::driver::units::response_file(objects, &temporary.path)?
    } else if options.backend == Backend::Fast {
        // The runner's IR is translated in memory; only the C runtimes and the link run Clang.
        crate::driver::translate_fast(&text, platform, &object)?;
        object.clone().into_os_string()
    } else {
        fs::write(&ir, text).map_err(|error| io_error("write test IR", &ir, error))?;
        let mut compile = Command::new(tool("TSUZURI_CLANG", "clang"));
        compile
            .args(["-x", "ir", "-Wno-override-module", "-g", "-c"])
            .arg(crate::driver::UNROLL_REPORT_OFF)
            .arg(&optimization)
            .args(compile_args(platform, macos_choice))
            .args(crate::driver::selector_args(
                platform,
                optimization != "-O0",
            ))
            .args(no_sdk_args(platform))
            .arg(&ir)
            .arg("-o")
            .arg(&object);
        collect_message(
            &mut messages,
            run_tool(
                &mut compile,
                &cross_hint(platform, "tests require LLVM/Clang 17+ or TSUZURI_CLANG"),
            )?,
        );
        object.clone().into_os_string()
    };
    // The entry and the runtime have no debug information; `-g` only makes the link keep the
    // program's (and on Windows write the PDB).
    let mut link = Command::new(tool("TSUZURI_CLANG", "clang"));
    link.args(["-g", &optimization])
        .args(compile_args(platform, macos_choice))
        .args(sdk_args(platform)?)
        .args(link_args(platform))
        .args(windows_hardening_link_args(
            platform,
            options.target,
            Emit::Executable,
            options.cet_compat,
            options.cf_guard,
        ));
    let has_os = sources.iter().any(|(name, _)| *name == "os.c");
    let has_net = sources.iter().any(|(name, _)| *name == "net.c");
    let has_gpu = sources.iter().any(|(name, _)| *name == "gpu.c");
    for (name, source) in sources {
        let stem = name.strip_suffix(".c").unwrap_or(name);
        let mut c_args: Vec<OsString> = ["-x", "c", "-std=c11", &optimization]
            .into_iter()
            .map(OsString::from)
            .collect();
        c_args.extend(compile_args(platform, macos_choice));
        c_args.extend(sdk_args(platform)?);
        c_args.extend(
            windows_c_cfguard_args(effective_cf)
                .iter()
                .map(OsString::from),
        );
        if name == "os.c" && os_version_runtime {
            c_args.push("-DTZ_OS_VERSION".into());
        }
        if name == "os.c" && executable_path_runtime {
            c_args.push("-DTZ_OS_EXECUTABLE_PATH".into());
        }
        if name == "os.c" && map_runtime {
            c_args.push("-DTZ_OS_MAP".into());
        }
        if name == "tzroutine.c" && objc_pools {
            c_args.push(crate::driver::OBJC_POOLS_DEFINE.into());
        }
        if !platform.windows() {
            c_args.push("-pthread".into());
        }
        let runtime = crate::driver::compile_runtime_object(
            &format!("debug-runner-{stem}"),
            &source,
            name,
            &c_args,
            &temporary.path,
            debug_clang_id.as_ref(),
            &cross_hint(platform, "tests require LLVM/Clang 17+ or TSUZURI_CLANG"),
            &mut messages,
        )?;
        link.arg(runtime);
    }
    link.arg(&module_input).arg("-o").arg(&artifact);
    if !platform.windows() {
        link.args(["-lm", "-pthread"]);
        // gpu.c loads a WebGPU or Vulkan library with dlopen, which older glibc keeps in libdl.
        if has_gpu && platform.linux() {
            link.arg("-ldl");
        }
    } else {
        if has_net {
            link.arg("-lws2_32");
        }
        if has_os {
            link.arg("-lbcrypt");
        }
    }
    links.add_to(&mut link, link_extras)?;
    let staged_pdb = temporary.path.join("tests.pdb");
    if let Some(pdb) = &pdb {
        link.args(pdb_link_args(&staged_pdb, pdb, &temporary.path)?);
    }
    collect_message(
        &mut messages,
        run_tool(
            &mut link,
            &cross_hint(platform, "tests require LLVM/Clang 17+ or TSUZURI_CLANG"),
        )?,
    );
    let staged = temporary.path.join("tests.dwarf");
    // PB26: the debug map of a runner linked from the unit cache names the objects that hold its DWARF.
    let dwarf_published = dwarf.as_ref().filter(|_| !linked_from_cache);
    if dwarf_published.is_some() {
        let mut symbols = Command::new(tool("TSUZURI_DSYMUTIL", "dsymutil"));
        symbols.arg("--flat").arg(&artifact).arg("-o").arg(&staged);
        collect_message(
            &mut messages,
            run_tool(
                &mut symbols,
                "macOS debug executables require dsymutil; set TSUZURI_DSYMUTIL",
            )?,
        );
    }
    let sidecars: Vec<_> = dwarf_published
        .iter()
        .map(|path| (&staged, *path))
        .chain(pdb.iter().map(|path| (&staged_pdb, path)))
        .collect();
    match &dwarf {
        // A `.dwarf` of an earlier runner at the same path describes another executable.
        Some(stale) if linked_from_cache => {
            debug_map::publish_without_sidecar(stale, &mut temporary, |temporary| {
                publish_outputs(project, &artifact, output, &sidecars, temporary)
            })?;
        }
        _ => publish_outputs(project, &artifact, output, &sidecars, &mut temporary)?,
    }
    crate::driver::units::remove_files(&temporary.path.join("units"));
    temporary.close()?;
    let program = crate::cache::real_path(output)
        .map_err(|error| io_error("resolve test runner", output, error))?;
    Ok(DebugRunner {
        case,
        program,
        arguments: vec!["0".into()],
        messages,
    })
}

/// TZ02: the tzroutine runtime switches stacks on aarch64 and x86-64 under POSIX and Windows.
fn tzroutine_platform(platform: Platform) -> Result<(), Diagnostic> {
    if platform.threads() && matches!(platform.arch_name(), "aarch64" | "x86_64") {
        Ok(())
    } else {
        Err(driver_error_of(
            DiagnosticKind::ToolchainMissingFeature,
            "tzroutine requires a POSIX or Windows toolchain on aarch64 or x86-64",
        ))
    }
}

/// M09: `MainThread` needs the main dispatch queue, which only an Apple target has.
fn main_thread_platform(platform: Platform, text: &str) -> Result<(), Diagnostic> {
    if platform.mach_o() {
        Ok(())
    } else {
        Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            crate::driver::main_thread_messages(text).0,
        ))
    }
}

/// The C sources of a native test runner for its IR `text`: the entry and the runtimes that the
/// IR declares. A test may build IO actions without running them; their primitives still need
/// the runtime.
fn native_runtime_sources(
    text: &str,
    platform: Platform,
) -> Result<Vec<(&'static str, String)>, Diagnostic> {
    let mut sources = vec![("main.c", include_str!("runtime/test-runner.c").to_owned())];
    // B10, W35 Phase 2: the failure domains of `Domain.run` and the tracked heap they free.
    if text.contains(TRAP_RUNTIME_DECLARATION) {
        if !platform.unix() && !platform.windows() {
            return Err(driver_error_of(
                DiagnosticKind::DomainTargetUnsupported,
                "'Domain.run' needs a native POSIX or Windows build with the system allocator",
            ));
        }
        sources.push(("trap.c", include_str!("runtime/trap.c").to_owned()));
    }
    // A native DataChannel waits on the scheduler too (TZ12).
    if text.contains("@tsuzuri_tz_") || text.contains("@tsuzuri_channel_") {
        tzroutine_platform(platform)?;
        sources.push((
            "tzroutine.c",
            crate::driver::tzroutine_runtime_source_for(platform),
        ));
    }
    // M09: the main dispatch queue of an Apple target.
    if text.contains("@tsuzuri_mainthread_") {
        main_thread_platform(platform, text)?;
        sources.push((
            "mainthread.c",
            crate::driver::MAIN_THREAD_RUNTIME.to_owned(),
        ));
    }
    if text.contains("declare i64 @tsuzuri_os_") {
        if !platform.os_apis() {
            return Err(driver_error_of(
                DiagnosticKind::PlatformUnsupportedApi,
                crate::driver::os_message(platform),
            ));
        }
        sources.push(("os.c", crate::driver::os_runtime_source_for(platform)));
    }
    if llvm::uses_net(text) {
        if !platform.net() {
            return Err(driver_error_of(
                DiagnosticKind::PlatformUnsupportedApi,
                crate::driver::net_message(platform),
            ));
        }
        sources.push(("net.c", include_str!("runtime/net.c").to_owned()));
    }
    if text.contains("declare i32 @tsuzuri_io_") {
        sources.push(("io.c", include_str!("runtime/io.c").to_owned()));
    }
    if llvm::declares_gpu_runtime(text) {
        sources.push(("gpu.c", llvm::gpu_runtime_source(text)));
    }
    Ok(sources)
}

/// Runs selected test `index`: why it failed, if it did, the end of its stderr, and its overflow
/// reports. A test that ends well but reports an overflow fails with its first report (A23).
fn execute_test(
    runner: &Runner,
    index: usize,
    timeout: Duration,
) -> Result<(Option<String>, String, Vec<String>), Diagnostic> {
    let mut command = Command::new(&runner.program);
    command.args(&runner.arguments).arg(index.to_string());
    if let Some(directory) = &runner.coverage {
        command.env("TSUZURI_COVERAGE_FILE", coverage_file(directory, index));
    }
    let finished = run_captured(&mut command, timeout, false, "test", runner.foreign)?;
    let mut failure = match finished.status {
        Some(status) => (!status.success()).then(|| termination_reason(&status)),
        None => Some(format!("timed out after {}ms", timeout.as_millis())),
    };
    if failure.is_none() && runner.overflow_fails {
        failure = finished.overflow.first().cloned();
    }
    Ok((failure, finished.stderr, finished.overflow))
}

fn termination_reason(status: &std::process::ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("trapped or exited with code {code}");
    }
    #[cfg(unix)]
    if probable_stack_exhaustion(status) {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!(
                "terminated by signal {signal}; the stack was probably exhausted by deep recursion"
            );
        }
    }
    "trapped or terminated by signal".into()
}

fn build_runner(
    module: &CheckedModule,
    selected: &[usize],
    options: &TestOptions,
    links: &LinkInputs,
    coverage: Option<&crate::coverage::CoveragePlan>,
    directory: &Path,
    messages: &mut Vec<String>,
) -> Result<Runner, Diagnostic> {
    let wasm = options.target.is_wasm();
    let memory64 = options.target == Target::Wasm64;
    let _platform_scope = PlatformScope::enter(options.platform());
    let (max_memory, stack_size) = wasm_memory_limits(
        options.target,
        options.wasm_max_memory,
        options.wasm_stack_size,
    )?;
    // A property test reports its counterexample with Debug.print, so a WASM runner of a program
    // that uses Gen imports the write; other programs keep no imports.
    let debug_output = module
        .functions
        .iter()
        .any(|function| function.module == "Gen");
    // A23: the emission instruments the arithmetic of the report, and numbers its sites.
    let overflow = options
        .overflow
        .as_ref()
        .map(|tests| crate::overflow::Scope::enter(tests.sources.clone()));
    let overflow_fails = options.overflow.as_ref().is_some_and(|tests| tests.fail);
    // A21: a native runner of a program with contract lines reports where a trap happened.
    let trap_sources: Vec<crate::trap::TrapSource<'_>> = options
        .trap_sources
        .iter()
        .filter(|_| !wasm)
        .map(|(path, text)| crate::trap::TrapSource { path, text })
        .collect();
    let simplify_mode = llvm::SimplifyMode::from_environment()?;
    let mut text = llvm::emit_test_runner_with(
        module,
        selected,
        llvm::TestRunnerOptions {
            wasm,
            allocator: options.allocator,
            memory64,
            coverage,
            seed: options.seed,
            debug_output,
            debug: None,
            f16: f16_path_for(
                options.backend,
                options.platform(),
                options.target,
                Cpu::Generic,
            ),
            trap_sources: (!trap_sources.is_empty()).then_some(trap_sources.as_slice()),
            simplify: simplify_mode == llvm::SimplifyMode::On
                && options.optimization >= 1
                && coverage.is_none()
                && overflow.is_none(),
        },
    )?;
    let specialization_refusals = llvm::take_specialization_refusals();
    if !wasm {
        let artifact = compile_native_runner(
            module,
            text,
            &NativeRunner {
                stem: "tests",
                kind: "test",
                tools_hint: "tests require LLVM/Clang 17+ or TSUZURI_CLANG",
                entry: include_str!("runtime/test-runner.c"),
                defines: if coverage.is_some() {
                    &["-DTSUZURI_COVERAGE"]
                } else {
                    &[]
                },
                optimization: options.optimization,
                platform: options.platform(),
                backend: options.backend,
                macos_min_version: options.macos_min_version,
                cet_compat: options.cet_compat,
                cf_guard: options.cf_guard,
            },
            links,
            directory,
            messages,
        )?;
        if specialization_refusals > 0 {
            messages.push(llvm::specialization_refusal_notice(specialization_refusals));
        }
        return Ok(Runner {
            program: artifact.into_os_string(),
            arguments: Vec::new(),
            coverage: coverage.map(|_| directory.to_owned()),
            foreign: false,
            overflow_fails,
        });
    }
    // The tzroutines of WebAssembly suspend through JSPI (TZ09), which only the JavaScript glue of a
    // `tsuzuri build --wasm-feature jspi` drives; this runner calls the tests without it (D6). A test
    // program that only uses a `Channel` links the channels built for one thread (TZ03, `TZR_SINGLE`).
    // M09: WebAssembly has no main dispatch queue.
    if text.contains("@tsuzuri_mainthread_") {
        return Err(driver_error_of(
            DiagnosticKind::WasmMainThreadUnsupported,
            crate::driver::main_thread_messages(&text).1,
        ));
    }
    let tzroutine_single = text.contains("@tsuzuri_tz_");
    if tzroutine_single && llvm::spawns(module) {
        return Err(driver_error_of(
            DiagnosticKind::OptionConflict,
            "the WebAssembly test runner cannot run tzroutines: they suspend with --wasm-feature jspi, which only build takes; run the tests natively, or build the module with --target wasm32 --wasm-feature jspi --emit bindings-js and call its exports",
        ));
    }
    // WebAssembly cannot write the report: the Node runner reads the hits and writes the lines of
    // the side table.
    let overflow_table = match (&overflow, &options.overflow) {
        (Some(scope), Some(tests)) => {
            let path = directory.join("overflow.json");
            fs::write(
                &path,
                crate::overflow::side_table(&scope.sites(), &tests.sources),
            )
            .map_err(|error| io_error("write overflow side table", &path, error))?;
            Some(path)
        }
        _ => None,
    };
    drop(overflow);
    let stack_checks = crate::driver::wasm_stack_checks(options.target, false, max_memory);
    text = llvm::with_wasm_heap_limit(text, max_memory);
    if stack_checks {
        text = llvm::with_stack_checks(text, llvm::StackBounds::Main);
    }
    text = llvm::with_wasm_gpu_host(text, false);
    text.push_str(include_str!("runtime/wasm.ll"));
    if text.contains("declare i64 @tsuzuri_os_") {
        return Err(driver_error_of(
            DiagnosticKind::WasmOsApiNeedsOptIn,
            crate::driver::OS_WASM_MESSAGE,
        ));
    }
    if llvm::uses_net(&text) {
        return Err(driver_error_of(
            DiagnosticKind::WasmNetNeedsOptIn,
            crate::driver::NET_WASM_MESSAGE,
        ));
    }
    let cg_mode = crate::driver::units::mode()?;
    let ir = directory.join("tests.ll");
    let object = directory.join("tests.o");
    let artifact = directory.join("tests.wasm");
    let cache_root = crate::cache::default_root();
    let clang_id = cache_root
        .as_ref()
        .and_then(|_| crate::cache::tool_identity("TSUZURI_CLANG", "clang", Cpu::Generic).ok());
    let wld_id = cache_root
        .as_ref()
        .and_then(|_| crate::cache::tool_identity("TSUZURI_WASM_LD", "wasm-ld", Cpu::Generic).ok());
    let wasm_summary = format!(
        "wasm:{memory64}:opt={}:backend={:?}:max={max_memory}:stack={stack_size}:dbg={debug_output}:ovf={}",
        options.optimization,
        options.backend,
        overflow_table.is_some()
    );
    let wasm_cache = match (&cache_root, &clang_id, &wld_id) {
        (Some(root), Some(cid), Some(wid)) => crate::cache::runner_build_key(
            "test-runner-wasm",
            &text,
            &wasm_summary,
            &LinkInputs::default(),
            cid,
            Some(wid),
        )
        .and_then(|key| crate::cache::BuildCache::open(root).ok().map(|c| (c, key))),
        _ => None,
    };
    let mut wasm_hit = false;
    if let Some((cache, key)) = &wasm_cache
        && let Ok(Some(mut cached)) = cache.load(key)
        && let Some(file) = cached.files.remove("artifact")
    {
        fs::write(&artifact, file.bytes)
            .map_err(|error| io_error("restore cached WASM test runner", &artifact, error))?;
        messages.extend(cached.messages);
        wasm_hit = true;
    }
    if !wasm_hit && specialization_refusals > 0 {
        messages.push(llvm::specialization_refusal_notice(specialization_refusals));
    }
    if !wasm_hit {
        let mut unit_objects = None;
        if options.optimization == 0
            && !memory64
            && !stack_checks
            && crate::driver::units::wanted(cg_mode, text.len())
        {
            let names: std::collections::BTreeSet<&str> = module
                .functions
                .iter()
                .map(|f| f.module.as_str())
                .filter(|n| !n.starts_with('$'))
                .collect();
            let names: Vec<&str> = names.into_iter().collect();
            let backend = if options.backend == Backend::Fast && cfg!(feature = "fast-backend") {
                crate::driver::units::CompileBackend::Fast {
                    platform: Platform::HOST,
                    wasm_multivalue: Some(false),
                    cache_enabled: cache_root.is_some(),
                }
            } else {
                crate::driver::units::CompileBackend::Clang {
                    clang: tool("TSUZURI_CLANG", "clang"),
                    args: [
                        "-x",
                        "ir",
                        "-Wno-override-module",
                        "-O0",
                        "--target=wasm32-unknown-unknown",
                        "-mbulk-memory",
                    ]
                    .into_iter()
                    .map(OsString::from)
                    .collect(),
                    hint: "tests require LLVM/Clang 17+ or TSUZURI_CLANG".into(),
                    identity: clang_id.as_ref(),
                    profile: None,
                }
            };
            let reachability = llvm::concurrency_reachability_flags(
                module,
                llvm::Entry::TestRunner,
                true,
                false,
                &text,
            );
            let reachability = (!reachability.is_empty()).then_some(&reachability);
            if let Some(built) = crate::driver::units::build_with_backend(
                &text,
                &names,
                directory,
                backend,
                reachability,
                messages,
            )? {
                unit_objects = Some(built.objects);
            }
        }
        let module_input = if let Some(objs) = &unit_objects {
            crate::driver::units::response_file(objs, directory)?
        } else if options.backend == Backend::Fast && !memory64 {
            crate::driver::translate_fast_wasm(&text, false, &object)?;
            object.clone().into_os_string()
        } else {
            fs::write(&ir, &text).map_err(|error| io_error("write test IR", &ir, error))?;
            let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
            clang
                .args(["-x", "ir", "-Wno-override-module"])
                .arg(crate::driver::UNROLL_REPORT_OFF)
                .arg(format!("-O{}", options.optimization))
                .arg(&ir)
                .arg(if memory64 {
                    "--target=wasm64-unknown-unknown"
                } else {
                    "--target=wasm32-unknown-unknown"
                })
                .args(["-mbulk-memory", "-c"])
                .arg("-o")
                .arg(&object);
            collect_message(
                messages,
                run_tool(&mut clang, "tests require LLVM/Clang 17+ or TSUZURI_CLANG")?,
            );
            object.clone().into_os_string()
        };
        let mut linker = Command::new(tool("TSUZURI_WASM_LD", "wasm-ld"));
        linker
            .args([
                "--no-entry",
                "--strip-all",
                "--stack-first",
                "-z",
                &format!("stack-size={stack_size}"),
                &format!("--max-memory={max_memory}"),
                "--export=tsuzuri_test_count",
                "--export=tsuzuri_test_run",
            ])
            .args(
                overflow_table
                    .is_some()
                    .then_some([
                        "--export=tsuzuri_overflow_count",
                        "--export=tsuzuri_overflow_hit",
                    ])
                    .into_iter()
                    .flatten(),
            )
            .args(debug_output.then_some("--export-memory"))
            .args(memory64.then_some("-mwasm64"))
            .arg(&module_input);
        if tzroutine_single {
            let single_args: Vec<OsString> = [
                if memory64 {
                    "--target=wasm64-unknown-unknown"
                } else {
                    "--target=wasm32-unknown-unknown"
                },
                "-x",
                "c",
                "-std=c11",
                "-ffreestanding",
                "-fno-stack-protector",
                "-mbulk-memory",
                "-DTZR_SINGLE",
            ]
            .into_iter()
            .map(OsString::from)
            .chain(std::iter::once(
                format!("-O{}", options.optimization).into(),
            ))
            .collect();
            let single = crate::driver::compile_runtime_object(
                "wasm-runner-tzroutine-single",
                include_str!("runtime/tzroutine.c"),
                "tzroutine-single.c",
                &single_args,
                directory,
                clang_id.as_ref(),
                "tests require LLVM/Clang 17+ or TSUZURI_CLANG",
                messages,
            )?;
            linker.arg(&single);
        }
        linker.arg("-o").arg(&artifact);
        collect_message(
            messages,
            run_tool(
                &mut linker,
                &wasm_link_hint(
                    "WASM tests require wasm-ld or TSUZURI_WASM_LD",
                    options.wasm_max_memory,
                    options.wasm_stack_size,
                ),
            )?,
        );
        crate::driver::units::remove_files(&directory.join("units"));
        if let Some((cache, key)) = &wasm_cache {
            let paths =
                std::collections::BTreeMap::from([("artifact".to_owned(), artifact.clone())]);
            let _ = cache.store(key, &paths, messages);
        }
    }
    let script = directory.join("run.mjs");
    fs::write(&script, include_str!("runtime/test-runner.mjs"))
        .map_err(|error| io_error("write Node test runner", &script, error))?;
    let mut arguments = vec![script.into_os_string(), artifact.into_os_string()];
    arguments.extend(overflow_table.map(PathBuf::into_os_string));
    Ok(Runner {
        program: "node".into(),
        arguments,
        coverage: None,
        foreign: false,
        overflow_fails,
    })
}

/// The C entry and file names of a native runner executable.
struct NativeRunner<'a> {
    /// The file stem of its IR and executable in the temporary directory.
    stem: &'a str,
    /// `test` or `bench`, for I/O error messages.
    kind: &'a str,
    tools_hint: &'a str,
    entry: &'a str,
    defines: &'a [&'a str],
    optimization: u8,
    /// Where the runner executable runs.
    platform: Platform,
    /// Who turns the IR into an object: Clang, or the fast backend (PB05).
    backend: Backend,
    macos_min_version: Option<crate::target::MacosVersion>,
    cet_compat: Option<bool>,
    cf_guard: Option<CfGuard>,
}

/// Compiles the runner IR `text` with its C entry, the runtimes the IR declares, and the host
/// link inputs into an executable in `directory`.
fn compile_native_runner(
    module: &CheckedModule,
    mut text: String,
    runner: &NativeRunner<'_>,
    links: &LinkInputs,
    directory: &Path,
    messages: &mut Vec<String>,
) -> Result<PathBuf, Diagnostic> {
    let platform = runner.platform;
    let effective_cf = if platform.windows() && runner.backend != Backend::Fast {
        effective_cf_guard_for(
            platform,
            Target::Native,
            Emit::Executable,
            runner.cf_guard,
            cfg!(windows),
            &tool("TSUZURI_CLANG", "clang"),
        )
    } else {
        CfGuard::Off
    };
    if platform.windows() {
        text = llvm::windows_abi(text, module, true);
        if effective_cf != CfGuard::Off {
            text = llvm::with_cfguard(text, effective_cf == CfGuard::Checks);
        }
    }
    let mut sys_libraries = crate::driver::system_libraries(module, &text, links);
    crate::driver::add_objc_libraries(&mut sys_libraries, &text, platform, links);
    crate::driver::add_com_libraries(&mut sys_libraries, &text, platform, links)?;
    let sys_frameworks = crate::driver::system_frameworks(module, &text, links);
    let sdk_link_args = crate::driver::prepare_link_extras(
        platform,
        &tool("TSUZURI_CLANG", "clang"),
        links,
        &sys_frameworks,
        &sys_libraries,
    )?;
    let link_extras = crate::driver::LinkExtras {
        system_libraries: &sys_libraries,
        system_frameworks: &sys_frameworks,
        sdk: &sdk_link_args,
    };
    // TZ02: a test that spawns waits for its tzroutines in the scheduler of src/runtime/tzroutine.c,
    // which a native DataChannel waits on too (TZ12).
    let tzroutine_runtime = text.contains("@tsuzuri_tz_") || text.contains("@tsuzuri_channel_");
    if tzroutine_runtime {
        tzroutine_platform(platform)?;
    }
    // M09: a test or a bench that posts to the main thread, which is the runner's own thread.
    let main_thread_runtime = text.contains("@tsuzuri_mainthread_");
    if main_thread_runtime {
        main_thread_platform(platform, &text)?;
    }
    // A test may build IO actions without running them; their primitives still need the runtime.
    let os_runtime = text.contains("declare i64 @tsuzuri_os_");
    let net_runtime = llvm::uses_net(&text);
    let io_runtime = text.contains("declare i32 @tsuzuri_io_");
    let gpu_runtime = llvm::declares_gpu_runtime(&text);
    let trap_runtime = text.contains(TRAP_RUNTIME_DECLARATION);
    if trap_runtime && !platform.unix() && !platform.windows() {
        return Err(driver_error_of(
            DiagnosticKind::DomainTargetUnsupported,
            "'Domain.run' needs a native POSIX or Windows build with the system allocator",
        ));
    }
    let gpu_source = if gpu_runtime {
        llvm::gpu_runtime_source(&text)
    } else {
        String::new()
    };
    if os_runtime && !platform.os_apis() {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            crate::driver::os_message(platform),
        ));
    }
    if net_runtime && !platform.net() {
        return Err(driver_error_of(
            DiagnosticKind::PlatformUnsupportedApi,
            crate::driver::net_message(platform),
        ));
    }
    let kind = runner.kind;
    let cg_mode = crate::driver::units::mode()?;
    let ir = directory.join(format!("{}.ll", runner.stem));
    let artifact = directory.join(if platform.windows() {
        format!("{}.exe", runner.stem)
    } else {
        runner.stem.to_owned()
    });
    let fast = runner.backend == Backend::Fast;
    let os_version_runtime = text.contains("declare i64 @tsuzuri_os_version(");
    let executable_path_runtime = text.contains("declare i64 @tsuzuri_os_executable_path(");
    let map_runtime = text.contains("declare i64 @tsuzuri_os_map(")
        || text.contains("declare i64 @tsuzuri_os_unmap(");
    let macos_choice = crate::driver::effective_macos_version(platform, runner.macos_min_version)?;
    let objc_pools = tzroutine_runtime && crate::driver::objc_pools_runtime(&text, platform);

    // PB12 Phase 2a: whole-build runner executable cache.
    let cache_root = crate::cache::default_root();
    let clang_id = cache_root
        .as_ref()
        .and_then(|_| crate::cache::tool_identity("TSUZURI_CLANG", "clang", Cpu::Generic).ok());
    let native_summary = format!(
        "native:{}:{:?}:opt={}:backend={:?}:defs={:?}:macos={:?}:cet={:?}:cf={:?}:{effective_cf:?}:pools={objc_pools}",
        runner.kind,
        platform,
        runner.optimization,
        runner.backend,
        runner.defines,
        runner.macos_min_version,
        runner.cet_compat,
        runner.cf_guard,
    );
    let runner_cache = match (&cache_root, &clang_id) {
        (Some(root), Some(cid)) if links.is_cacheable() => crate::cache::runner_build_key(
            &format!("{}-runner-native", runner.kind),
            &text,
            &native_summary,
            links,
            cid,
            None,
        )
        .and_then(|key| crate::cache::BuildCache::open(root).ok().map(|c| (c, key))),
        _ => None,
    };
    if let Some((cache, key)) = &runner_cache
        && let Ok(Some(mut cached)) = cache.load(key)
        && let Some(file) = cached.files.remove("artifact")
    {
        fs::write(&artifact, file.bytes).map_err(|error| {
            io_error(&format!("restore cached {kind} runner"), &artifact, error)
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&artifact, fs::Permissions::from_mode(file.mode))
                .map_err(|error| io_error("restore cached runner file mode", &artifact, error))?;
        }
        messages.extend(cached.messages);
        return Ok(artifact);
    }

    // PB12 Phase 2b: `-O0` runner IR codegen unit splitting (Clang or `--backend fast`).
    let mut unit_objects = None;
    if runner.optimization == 0
        && runner.defines.is_empty()
        && !trap_runtime
        && (platform.unix() || platform.windows())
        && !platform.cross()
        && crate::driver::units::wanted(cg_mode, text.len())
    {
        let names: std::collections::BTreeSet<&str> = module
            .functions
            .iter()
            .map(|f| f.module.as_str())
            .filter(|n| !n.starts_with('$'))
            .collect();
        let names: Vec<&str> = names.into_iter().collect();
        let backend = if fast && cfg!(feature = "fast-backend") {
            crate::driver::units::CompileBackend::Fast {
                platform,
                wasm_multivalue: None,
                cache_enabled: cache_root.is_some(),
            }
        } else {
            let mut u_args: Vec<OsString> = ["-x", "ir", "-Wno-override-module", "-O0"]
                .into_iter()
                .map(OsString::from)
                .collect();
            u_args.extend(compile_args(platform, macos_choice));
            u_args.extend(
                crate::driver::selector_args(platform, false)
                    .iter()
                    .map(OsString::from),
            );
            if !platform.mach_o() {
                u_args.extend(["-ffunction-sections", "-fdata-sections"].map(OsString::from));
            }
            u_args.extend(crate::driver::no_sdk_args(platform));
            crate::driver::units::CompileBackend::Clang {
                clang: tool("TSUZURI_CLANG", "clang"),
                args: u_args,
                hint: cross_hint(platform, runner.tools_hint),
                identity: clang_id.as_ref(),
                profile: None,
            }
        };
        let entry = if runner.kind == "bench" {
            llvm::Entry::BenchRunner
        } else {
            llvm::Entry::TestRunner
        };
        let reachability = llvm::concurrency_reachability_flags(module, entry, false, false, &text);
        let reachability = (!reachability.is_empty()).then_some(&reachability);
        if let Some(built) = crate::driver::units::build_with_backend(
            &text,
            &names,
            directory,
            backend,
            reachability,
            messages,
        )? {
            unit_objects = Some(built.objects);
        }
    }

    let object = directory.join(format!("{}.o", runner.stem));
    if unit_objects.is_none() {
        if fast {
            crate::driver::translate_fast(&text, platform, &object)?;
        } else {
            fs::write(&ir, &text)
                .map_err(|error| io_error(&format!("write {kind} IR"), &ir, error))?;
        }
    }

    // PB12 Phase 1: precompile and cache C entry + C runtime objects in `<cache>/runtime/`.
    let mut base_c_args: Vec<OsString> = ["-x", "c", "-std=c11"]
        .into_iter()
        .map(OsString::from)
        .collect();
    base_c_args.push(format!("-O{}", runner.optimization).into());
    base_c_args.extend(compile_args(platform, macos_choice));
    base_c_args.extend(sdk_args(platform)?);
    base_c_args.extend(
        windows_c_cfguard_args(effective_cf)
            .iter()
            .map(OsString::from),
    );
    if !platform.windows()
        && (net_runtime || gpu_runtime || trap_runtime || tzroutine_runtime || main_thread_runtime)
    {
        base_c_args.push("-pthread".into());
    }
    let hint_text = cross_hint(platform, runner.tools_hint);
    let mut entry_args = base_c_args.clone();
    entry_args.extend(runner.defines.iter().map(OsString::from));
    let entry_unit = if runner.defines.is_empty() {
        format!("runner-entry-{}", runner.kind)
    } else {
        format!("runner-entry-{}-cov", runner.kind)
    };
    let entry_obj = crate::driver::compile_runtime_object(
        &entry_unit,
        runner.entry,
        "main.c",
        &entry_args,
        directory,
        clang_id.as_ref(),
        &hint_text,
        messages,
    )?;

    let mut runtime_objs = vec![entry_obj];
    let os_source = if os_runtime {
        crate::driver::os_runtime_source_for(platform)
    } else {
        String::new()
    };
    for (needed, unit_name, file_name, source) in [
        (os_runtime, "runner-os", "os.c", os_source.as_str()),
        (
            net_runtime,
            "runner-net",
            "net.c",
            include_str!("runtime/net.c"),
        ),
        (
            io_runtime,
            "runner-io",
            "io.c",
            include_str!("runtime/io.c"),
        ),
        (gpu_runtime, "runner-gpu", "gpu.c", gpu_source.as_str()),
        (
            trap_runtime,
            "runner-trap",
            "trap.c",
            include_str!("runtime/trap.c"),
        ),
    ] {
        if needed {
            let mut r_args = base_c_args.clone();
            if file_name == "os.c" {
                if os_version_runtime {
                    r_args.push("-DTZ_OS_VERSION".into());
                }
                if executable_path_runtime {
                    r_args.push("-DTZ_OS_EXECUTABLE_PATH".into());
                }
                if map_runtime {
                    r_args.push("-DTZ_OS_MAP".into());
                }
            }
            runtime_objs.push(crate::driver::compile_runtime_object(
                unit_name,
                source,
                file_name,
                &r_args,
                directory,
                clang_id.as_ref(),
                &hint_text,
                messages,
            )?);
        }
    }
    if tzroutine_runtime {
        let mut tz_args = base_c_args.clone();
        if objc_pools {
            tz_args.push(crate::driver::OBJC_POOLS_DEFINE.into());
        }
        runtime_objs.push(crate::driver::compile_runtime_object(
            "runner-tzroutine",
            &crate::driver::tzroutine_runtime_source_for(platform),
            "tzroutine.c",
            &tz_args,
            directory,
            clang_id.as_ref(),
            &hint_text,
            messages,
        )?);
    }
    if main_thread_runtime {
        runtime_objs.push(crate::driver::compile_runtime_object(
            "runner-mainthread",
            crate::driver::MAIN_THREAD_RUNTIME,
            "mainthread.c",
            &base_c_args,
            directory,
            clang_id.as_ref(),
            &hint_text,
            messages,
        )?);
    }

    let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
    if let Some(objs) = &unit_objects {
        let rsp = crate::driver::units::response_file(objs, directory)?;
        clang.arg(format!("-O{}", runner.optimization)).arg(rsp);
    } else if fast {
        clang.arg(format!("-O{}", runner.optimization)).arg(&object);
    } else {
        clang
            .args(["-x", "ir", "-Wno-override-module"])
            .arg(crate::driver::UNROLL_REPORT_OFF)
            .arg(format!("-O{}", runner.optimization))
            .args(crate::driver::selector_args(
                platform,
                runner.optimization != 0,
            ))
            .arg(&ir)
            .arg("-x")
            .arg("none");
    }
    clang
        .args(compile_args(platform, macos_choice))
        .args(sdk_args(platform)?)
        .args(link_args(platform))
        .args(windows_hardening_link_args(
            platform,
            Target::Native,
            Emit::Executable,
            runner.cet_compat,
            runner.cf_guard,
        ));
    for r_obj in &runtime_objs {
        clang.arg(r_obj);
    }
    clang.arg("-o").arg(&artifact);
    if !platform.windows() {
        clang.arg("-lm");
    }
    if (net_runtime || gpu_runtime || trap_runtime || tzroutine_runtime || main_thread_runtime)
        && !platform.windows()
    {
        clang.arg("-pthread");
    }
    if gpu_runtime && platform.linux() {
        clang.arg("-ldl");
    }
    if net_runtime && platform.windows() {
        clang.arg("-lws2_32");
    }
    if os_runtime && platform.windows() {
        clang.arg("-lbcrypt");
    }
    links.add_to(&mut clang, link_extras)?;
    collect_message(messages, run_tool(&mut clang, &hint_text)?);
    crate::driver::units::remove_files(&directory.join("units"));
    if let Some((cache, key)) = &runner_cache {
        let paths = std::collections::BTreeMap::from([("artifact".to_owned(), artifact.clone())]);
        let _ = cache.store(key, &paths, messages);
    }
    Ok(artifact)
}

/// What the IR of a runner of a program with failure domains declares (B10): the report of every trap raises it to
/// the innermost domain first. A runner always has it, even when the selected tests or benches reach no call of
/// `Domain.run` and its `@tsuzuri_domain_run` is pruned with the call, and it needs src/runtime/trap.c then too
/// (the raise and the tracked heap).
const TRAP_RUNTIME_DECLARATION: &str = "declare void @tsuzuri_trap_raise(";

/// The time that one bench sample aims for: the runner doubles the iteration count up to it.
pub const BENCH_SAMPLE_NS: u64 = 10_000_000;
/// The longest one bench process may run.
pub const BENCH_TIMEOUT: Duration = Duration::from_secs(300);
/// The samples per bench without `--samples`.
pub const DEFAULT_BENCH_SAMPLES: usize = 11;
/// The most iterations per sample.
pub const MAX_BENCH_ITERATIONS: u64 = 1 << 30;

/// What `tsuzuri bench` measures (G18 Phase 1).
#[derive(Clone, Debug)]
pub struct BenchOptions {
    pub target: Target,
    pub optimization: u8,
    pub filter: Option<String>,
    pub indices: Vec<usize>,
    /// Between 1 and 1000.
    pub samples: usize,
    /// Count per-iteration allocations with a separate runner after timing.
    pub allocs: bool,
    /// A named native target (`--target TRIPLE`) that this machine runs; a benchmark measures the
    /// machine it runs on, so no runner serves a foreign one.
    pub triple: Option<Triple>,
    pub macos_min_version: Option<crate::target::MacosVersion>,
    pub cet_compat: Option<bool>,
    pub cf_guard: Option<CfGuard>,
}

impl Default for BenchOptions {
    fn default() -> Self {
        Self {
            target: Target::Native,
            optimization: 3,
            filter: None,
            indices: Vec::new(),
            samples: DEFAULT_BENCH_SAMPLES,
            allocs: false,
            triple: None,
            macos_min_version: None,
            cet_compat: None,
            cf_guard: None,
        }
    }
}

impl BenchOptions {
    pub fn includes(&self, bench: &crate::check::CheckedBench) -> bool {
        (self.indices.is_empty() || self.indices.contains(&bench.index))
            && self
                .filter
                .as_ref()
                .is_none_or(|filter| format!("{}.{}", bench.module, bench.name).contains(filter))
    }
}

/// One measured bench: the iteration count of every sample and the time per iteration of
/// each sample in milliseconds, or why it failed.
#[derive(Debug)]
pub struct BenchResult {
    pub case: crate::check::CheckedBench,
    pub failure: Option<String>,
    /// The end of the standard error of a failed bench.
    pub output: String,
    pub iterations: u64,
    pub samples_ms: Vec<f64>,
    pub alloc_calls: Option<u64>,
    pub alloc_bytes: Option<u64>,
}

impl BenchResult {
    /// The median (of the two middle samples for an even count), minimum, and maximum
    /// milliseconds per iteration; `None` for a failed bench.
    pub fn statistics(&self) -> Option<(f64, f64, f64)> {
        if self.failure.is_some() || self.samples_ms.is_empty() {
            return None;
        }
        let mut sorted = self.samples_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let middle = sorted.len() / 2;
        let median = if sorted.len() % 2 == 1 {
            sorted[middle]
        } else {
            (sorted[middle - 1] + sorted[middle]) / 2.0
        };
        Some((median, sorted[0], sorted[sorted.len() - 1]))
    }
}

#[derive(Debug)]
pub struct BenchReport {
    pub results: Vec<BenchResult>,
    pub ignored: usize,
    pub messages: Vec<String>,
}

pub fn run_benches(
    module: &CheckedModule,
    options: &BenchOptions,
) -> Result<BenchReport, Diagnostic> {
    run_benches_linked(module, options, &LinkInputs::default())
}

/// Measures the selected benches one at a time, each in its own process, so that they do not
/// disturb one another. The report has no pass or fail threshold.
pub fn run_benches_linked(
    module: &CheckedModule,
    options: &BenchOptions,
    links: &LinkInputs,
) -> Result<BenchReport, Diagnostic> {
    if options.target.is_wasm() {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            "tsuzuri bench supports only the native target",
        ));
    }
    let platform = Platform::new(options.triple);
    if let Some(triple) = options.triple.filter(|_| platform.cross()) {
        return Err(driver_error_of(
            DiagnosticKind::OptionRequiresBuild,
            format!(
                "tsuzuri bench measures the machine it runs on and cannot run {0} benchmarks here; run 'tsuzuri bench' on a {0} machine",
                triple.name()
            ),
        ));
    }
    if options.optimization > 3 {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "bench optimization must be between 0 and 3",
        ));
    }
    validate_windows_hardening(
        platform,
        options.target,
        Emit::Executable,
        options.cet_compat,
        options.cf_guard,
    )?;
    if !(1..=1000).contains(&options.samples) {
        return Err(driver_error_of(
            DiagnosticKind::OptionInvalidValue,
            "bench samples must be an integer between 1 and 1000",
        ));
    }
    if options
        .indices
        .iter()
        .any(|index| *index >= module.benches.len())
    {
        return Err(driver_error_of(
            DiagnosticKind::IndexOutOfRange,
            "bench index is out of range; refresh the bench list",
        ));
    }
    if !links.is_empty() {
        links.check_shape()?;
        links.check_readable()?;
    }
    let selected: Vec<_> = module
        .benches
        .iter()
        .filter(|bench| options.includes(bench))
        .cloned()
        .collect();
    let ignored = module.benches.len() - selected.len();
    let mut messages = Vec::new();
    if selected.is_empty() {
        return Ok(BenchReport {
            results: Vec::new(),
            ignored,
            messages,
        });
    }
    let temporary = TemporaryDirectory::new(&env::temp_dir())?;
    let _platform_scope = PlatformScope::enter(platform);
    let indices: Vec<_> = selected.iter().map(|bench| bench.index).collect();
    let f16 = platform_f16_path(platform, Target::Native, Cpu::Generic);
    let text = llvm::emit_bench_runner_with(module, &indices, f16)?;
    let artifact = compile_native_runner(
        module,
        text,
        &NativeRunner {
            stem: "benches",
            kind: "bench",
            tools_hint: "benchmarks require LLVM/Clang 17+ or TSUZURI_CLANG",
            entry: include_str!("runtime/bench-runner.c"),
            defines: &[],
            optimization: options.optimization,
            platform,
            backend: Backend::Llvm,
            macos_min_version: options.macos_min_version,
            cet_compat: options.cet_compat,
            cf_guard: options.cf_guard,
        },
        links,
        &temporary.path,
        &mut messages,
    )?;
    let mut results = Vec::with_capacity(selected.len());
    for (position, case) in selected.into_iter().enumerate() {
        let (outcome, output) = execute_bench(&artifact, position, options.samples, BENCH_TIMEOUT)?;
        results.push(match outcome {
            Ok((iterations, samples)) => BenchResult {
                case,
                failure: None,
                output: String::new(),
                iterations,
                alloc_calls: None,
                alloc_bytes: None,
                samples_ms: samples
                    .iter()
                    .map(|nanoseconds| *nanoseconds as f64 / iterations as f64 / 1e6)
                    .collect(),
            },
            Err(reason) => BenchResult {
                case,
                failure: Some(reason),
                output,
                iterations: 0,
                samples_ms: Vec::new(),
                alloc_calls: None,
                alloc_bytes: None,
            },
        });
    }
    if options.allocs {
        let text = llvm::emit_bench_allocation_runner(module, &indices, f16)?;
        let artifact = compile_native_runner(
            module,
            text,
            &NativeRunner {
                stem: "bench-allocs",
                kind: "bench",
                tools_hint: "benchmarks require LLVM/Clang 17+ or TSUZURI_CLANG",
                entry: include_str!("runtime/bench-runner.c"),
                defines: &["-DTSUZURI_BENCH_ALLOCS"],
                optimization: options.optimization,
                platform,
                backend: Backend::Llvm,
                macos_min_version: options.macos_min_version,
                cet_compat: options.cet_compat,
                cf_guard: options.cf_guard,
            },
            links,
            &temporary.path,
            &mut messages,
        )?;
        for (position, result) in results.iter_mut().enumerate() {
            if result.failure.is_some() {
                continue;
            }
            let (outcome, output) = execute_bench_allocations(&artifact, position, BENCH_TIMEOUT)?;
            match outcome {
                Ok((calls, bytes)) => {
                    result.alloc_calls = Some(calls);
                    result.alloc_bytes = Some(bytes);
                }
                Err(reason) => {
                    result.failure = Some(format!("allocation run: {reason}"));
                    result.output = output;
                    result.iterations = 0;
                    result.samples_ms.clear();
                }
            }
        }
    }
    temporary.close()?;
    Ok(BenchReport {
        results,
        ignored,
        messages,
    })
}

/// The iteration count and the nanoseconds of each sample, or why the bench failed.
type BenchOutcome = Result<(u64, Vec<u64>), String>;
type BenchAllocationOutcome = Result<(u64, u64), String>;

fn execute_bench_allocations(
    runner: &Path,
    position: usize,
    timeout: Duration,
) -> Result<(BenchAllocationOutcome, String), Diagnostic> {
    let mut command = Command::new(runner);
    command.arg(position.to_string());
    let finished = run_captured(&mut command, timeout, true, "bench", false)?;
    let outcome = match finished.status {
        None => Err(format!("timed out after {}ms", timeout.as_millis())),
        Some(status) if status.code() == Some(3) => Err("returned a negative duration".into()),
        Some(status) if status.code() == Some(5) => {
            Err("returned a negative allocation count".into())
        }
        Some(status) if !status.success() => Err(termination_reason(&status)),
        Some(_) => parse_bench_allocations(&finished.stdout),
    };
    Ok((outcome, finished.stderr))
}

fn parse_bench_allocations(output: &str) -> Result<(u64, u64), String> {
    let malformed = || "malformed allocation output".to_owned();
    let mut lines = output.lines();
    let mut number = |prefix| {
        lines
            .next()
            .and_then(|line| line.strip_prefix(prefix))
            .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|text| text.parse::<u64>().ok())
            .ok_or_else(malformed)
    };
    let calls = number("alloc_calls ")?;
    let bytes = number("alloc_bytes ")?;
    if lines.next().is_some() {
        return Err(malformed());
    }
    Ok((calls, bytes))
}

/// Runs bench `position` of a bench runner; returns its outcome and the end of its stderr.
fn execute_bench(
    runner: &Path,
    position: usize,
    samples: usize,
    timeout: Duration,
) -> Result<(BenchOutcome, String), Diagnostic> {
    let mut command = Command::new(runner);
    command.args([
        position.to_string(),
        samples.to_string(),
        BENCH_SAMPLE_NS.to_string(),
    ]);
    let finished = run_captured(&mut command, timeout, true, "bench", false)?;
    let outcome = match finished.status {
        None => Err(format!("timed out after {}ms", timeout.as_millis())),
        Some(status) if status.code() == Some(3) => Err("returned a negative duration".into()),
        Some(status) if !status.success() => Err(termination_reason(&status)),
        Some(_) => parse_bench_output(&finished.stdout, samples),
    };
    Ok((outcome, finished.stderr))
}

/// Parses `iterations N` and `samples` lines `sample NS` exactly.
fn parse_bench_output(output: &str, samples: usize) -> Result<(u64, Vec<u64>), String> {
    let malformed = || "produced malformed output".to_owned();
    let number = |text: &str| -> Option<u64> {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let mut lines = output.lines();
    let iterations = lines
        .next()
        .and_then(|line| line.strip_prefix("iterations "))
        .and_then(number)
        .filter(|count| count.is_power_of_two() && *count <= MAX_BENCH_ITERATIONS)
        .ok_or_else(malformed)?;
    let values = lines
        .map(|line| line.strip_prefix("sample ").and_then(number))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(malformed)?;
    if values.len() != samples {
        return Err(malformed());
    }
    Ok((iterations, values))
}

/// How a child ended: `None` after a timeout, which kills it.
struct Captured {
    status: Option<std::process::ExitStatus>,
    stdout: String,
    stderr: String,
    /// The overflow reports of its standard error, without `warning: ` (A23).
    overflow: Vec<String>,
}

/// The most bytes of a child's standard error that a report keeps (the last ones).
const CAPTURED_STDERR: usize = 64 * 1024;
/// The most overflow report lines that a test keeps: one per site up to the 100 that a program
/// writes, and the line that stops the report (A23).
const CAPTURED_OVERFLOW_LINES: usize = crate::overflow::MAX_PRINTED as usize + 1;
/// The most bytes at the end of one line of standard error in which a test looks for an overflow
/// report.
const CAPTURED_LINE: usize = 4096;

/// GA55: retries `ExecutableFileBusy` (`ETXTBSY`) when spawning a local runner, since a parallel
/// child fork on Linux can inherit a write fd to the freshly written executable until `exec`.
const SPAWN_BUSY_RETRIES: usize = 100;
const SPAWN_BUSY_DELAY: Duration = Duration::from_millis(10);

fn spawn_captured_with_retry<T, F>(
    foreign: bool,
    max_retries: usize,
    delay: Duration,
    mut spawn: F,
) -> std::io::Result<T>
where
    F: FnMut() -> std::io::Result<T>,
{
    let mut attempts = 0;
    loop {
        match spawn() {
            Err(error)
                if !foreign
                    && error.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && attempts < max_retries =>
            {
                attempts += 1;
                std::thread::sleep(delay);
            }
            result => return result,
        }
    }
}

/// Runs `command` with null stdin, waiting at most `timeout`. Readers drain the pipes while the
/// child runs, so a full pipe never blocks it; stdout is kept only with `stdout`. `kind` is
/// `test` or `bench`, for the messages.
/// Starts `command` and collects the tail of its stderr. When `foreign`, the command is the
/// runner of `TSUZURI_RUNNER`, so that a failure to start is that runner's.
fn run_captured(
    command: &mut Command,
    timeout: Duration,
    stdout: bool,
    kind: &str,
    foreign: bool,
) -> Result<Captured, Diagnostic> {
    command
        .stdin(Stdio::null())
        .stdout(if stdout {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    let program = command.get_program().to_owned();
    let mut child =
        spawn_captured_with_retry(foreign, SPAWN_BUSY_RETRIES, SPAWN_BUSY_DELAY, || {
            command.spawn()
        })
        .map_err(|error| {
            if foreign {
                driver_error_of(
                    DiagnosticKind::ForeignRunnerNotStartable,
                    format!(
                        "cannot start the runner of {} '{}': {error}",
                        crate::target::RUNNER_VARIABLE,
                        Path::new(&program).display()
                    ),
                )
            } else {
                driver_error_of(
                    DiagnosticKind::ExternalToolNotRunnable,
                    format!("cannot start {kind} runner: {error}"),
                )
            }
        })?;
    let out = child.stdout.take().map(|pipe| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = std::io::Read::read_to_end(&mut { pipe }, &mut text);
            text
        })
    });
    let error_pipe = child.stderr.take().expect("stderr is piped");
    let err = std::thread::spawn(move || read_tail(error_pipe, CAPTURED_STDERR));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(driver_error_of(
                    DiagnosticKind::ExternalToolWaitFailed,
                    format!("cannot wait for {kind} runner: {error}"),
                ));
            }
        }
        if started.elapsed() >= timeout {
            let stopped = child.kill();
            let collected = child.wait();
            collected.map_err(|error| {
                driver_error_of(
                    DiagnosticKind::ExternalToolWaitFailed,
                    format!("cannot collect timed-out {kind}: {error}"),
                )
            })?;
            stopped.map_err(|error| {
                driver_error_of(
                    DiagnosticKind::ExternalToolWaitFailed,
                    format!("cannot stop timed-out {kind}: {error}"),
                )
            })?;
            break None;
        }
        std::thread::park_timeout(
            Duration::from_millis(5).min(timeout.saturating_sub(started.elapsed())),
        );
    };
    let stdout = out
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default();
    let (stderr, overflow) = err.join().unwrap_or_default();
    Ok(Captured {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr,
        overflow,
    })
}

/// Reads `reader` to its end and keeps its last `limit` bytes, noting what it left out, and the
/// overflow report lines wherever they are, so that a long output cannot push them out (A23).
fn read_tail(mut reader: impl std::io::Read, limit: usize) -> (String, Vec<String>) {
    let mut kept: std::collections::VecDeque<u8> = std::collections::VecDeque::new();
    let mut omitted = 0usize;
    let mut buffer = [0u8; 8192];
    let mut reports = Vec::new();
    let mut line = Vec::new();
    let finish = |line: &mut Vec<u8>, reports: &mut Vec<String>| {
        let mut content = &line[line.len().saturating_sub(CAPTURED_LINE)..];
        while let Some(rest) = content.strip_suffix(b"\r") {
            content = rest;
        }
        if reports.len() < CAPTURED_OVERFLOW_LINES
            && let Some(start) = crate::overflow::report_bytes(content)
        {
            let text = String::from_utf8_lossy(&content[start + "warning: ".len()..]);
            reports.push(text.into_owned());
        }
        line.clear();
    };
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                for &byte in &buffer[..count] {
                    if byte == b'\n' {
                        finish(&mut line, &mut reports);
                    } else {
                        line.push(byte);
                        // A report ends its line, which may start with the program's own output:
                        // a long line keeps its last bytes.
                        if line.len() >= 2 * CAPTURED_LINE {
                            line.drain(..line.len() - CAPTURED_LINE);
                        }
                    }
                }
                kept.extend(&buffer[..count]);
                while kept.len() > limit {
                    kept.pop_front();
                    omitted += 1;
                }
            }
        }
    }
    finish(&mut line, &mut reports);
    let text = String::from_utf8_lossy(kept.make_contiguous()).into_owned();
    let text = if omitted == 0 {
        text
    } else {
        format!("[{omitted} earlier bytes omitted]\n{text}")
    };
    (text, reports)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review 3 of #67: a report that follows the program's own output on the same line is found,
    /// also after a fragment longer than the bytes of a line that a test looks at.
    #[test]
    fn reports_after_unterminated_output_are_found() {
        let report = "warning: integer overflow wrapped at ./Main.tz:1:40 (i8 add)";
        let long = "x".repeat(3 * CAPTURED_LINE);
        let stderr = format!("prefix{report}\r\n{long}{report}\nplain\n\u{fffd}{report}");
        let (text, reports) = read_tail(stderr.as_bytes(), CAPTURED_STDERR);
        assert_eq!(text, stderr);
        assert_eq!(reports, [&report["warning: ".len()..]; 3]);
        let (_, reports) = read_tail(b"no report\n".as_slice(), CAPTURED_STDERR);
        assert!(reports.is_empty());
    }

    #[test]
    fn runner_rejects_malformed_indices_and_reaps_timed_out_children() {
        let module =
            crate::analyze("test \"passes\" = ()\ntest \"loops\" = while true do ()").unwrap();
        let temporary = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let runner = build_runner(
            &module,
            &[0, 1],
            &TestOptions::default(),
            &LinkInputs::default(),
            None,
            &temporary.path,
            &mut Vec::new(),
        )
        .unwrap();
        for arguments in [
            vec![],
            vec!["0", "1"],
            vec![""],
            vec!["-1"],
            vec!["+0"],
            vec![" 0"],
            vec!["0x"],
            vec!["18446744073709551616"],
            vec!["2"],
        ] {
            assert_eq!(
                Command::new(&runner.program)
                    .args(arguments)
                    .status()
                    .unwrap()
                    .code(),
                Some(2)
            );
        }
        assert!(
            execute_test(&runner, 0, Duration::from_secs(1))
                .unwrap()
                .0
                .is_none()
        );
        assert_eq!(
            execute_test(&runner, 1, Duration::from_millis(30))
                .unwrap()
                .0
                .as_deref(),
            Some("timed out after 30ms")
        );
        assert!(
            execute_test(&runner, 0, Duration::from_secs(1))
                .unwrap()
                .0
                .is_none()
        );
        temporary.close().unwrap();
    }

    fn bench_result(samples_ms: Vec<f64>) -> BenchResult {
        BenchResult {
            case: crate::check::CheckedBench {
                module: "Main".into(),
                name: "b".into(),
                index: 0,
                function: 0,
                span: Span::default(),
            },
            failure: None,
            output: String::new(),
            iterations: 1,
            samples_ms,
            alloc_calls: None,
            alloc_bytes: None,
        }
    }

    #[test]
    fn bench_statistics_use_median_min_max() {
        assert_eq!(
            bench_result(vec![3.0, 1.0, 2.0]).statistics(),
            Some((2.0, 1.0, 3.0))
        );
        assert_eq!(
            bench_result(vec![4.0, 1.0, 3.0, 2.0]).statistics(),
            Some((2.5, 1.0, 4.0))
        );
        assert_eq!(bench_result(vec![5.0]).statistics(), Some((5.0, 5.0, 5.0)));
        let mut failed = bench_result(vec![1.0]);
        failed.failure = Some("timed out after 1ms".into());
        assert_eq!(failed.statistics(), None);
        assert_eq!(bench_result(Vec::new()).statistics(), None);
    }

    #[test]
    fn bench_allocation_output_parsing_is_strict() {
        for output in [
            "alloc_calls 2\nalloc_bytes 96\n",
            "alloc_calls 2\r\nalloc_bytes 96\r\n",
        ] {
            assert_eq!(parse_bench_allocations(output), Ok((2, 96)));
        }
        for output in [
            "",
            "alloc_calls 2\n",
            "alloc_bytes 96\nalloc_calls 2\n",
            "alloc_calls +2\nalloc_bytes 96\n",
            "alloc_calls -1\nalloc_bytes 96\n",
            "alloc_calls 2\nalloc_bytes 96 \n",
            "alloc_calls 2\nalloc_bytes 96\nextra\n",
            "alloc_calls 2\nalloc_bytes 18446744073709551616\n",
        ] {
            assert_eq!(
                parse_bench_allocations(output),
                Err("malformed allocation output".into()),
                "{output:?}"
            );
        }
    }

    #[test]
    fn bench_output_parsing_is_strict() {
        assert_eq!(
            parse_bench_output("iterations 8\nsample 10\nsample 0\n", 2),
            Ok((8, vec![10, 0]))
        );
        for (output, samples) in [
            ("sample 10\n", 1),
            ("iterations 8\nsample 10\n", 2),
            ("iterations 8\nsample 10\nsample 11\n", 1),
            ("iterations 8\nsample ten\n", 1),
            ("iterations 8\nsample -1\n", 1),
            ("iterations 8\nsample +1\n", 1),
            ("iterations 6\nsample 1\n", 1),
            ("iterations 0\nsample 1\n", 1),
            ("iterations 2147483648\nsample 1\n", 1),
            ("iterations 8\nsample 1\nextra\n", 1),
            ("", 1),
        ] {
            assert_eq!(
                parse_bench_output(output, samples),
                Err("produced malformed output".into()),
                "{output:?}"
            );
        }
    }

    #[test]
    fn bench_runner_rejects_malformed_arguments() {
        let module = crate::analyze("bench \"twice\" = \\n -> n * 2").unwrap();
        let temporary = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let runner = compile_native_runner(
            &module,
            llvm::emit_bench_runner(&module, &[0]).unwrap(),
            &NativeRunner {
                stem: "benches",
                kind: "bench",
                tools_hint: "benchmarks require LLVM/Clang 17+ or TSUZURI_CLANG",
                entry: include_str!("runtime/bench-runner.c"),
                defines: &[],
                optimization: 0,
                platform: Platform::HOST,
                backend: Backend::Llvm,
                macos_min_version: None,
                cet_compat: None,
                cf_guard: None,
            },
            &LinkInputs::default(),
            &temporary.path,
            &mut Vec::new(),
        )
        .unwrap();
        for arguments in [
            vec![],
            vec!["0", "1"],
            vec!["0", "1", "1", "1"],
            vec!["1", "1", "1"],
            vec!["-0", "1", "1"],
            vec!["0", "0", "1"],
            vec!["0", "1001", "1"],
            vec!["0", "+1", "1"],
            vec!["0", "1", "0"],
            vec!["0", "1", "x"],
            vec!["0", "1", "99999999999999999999"],
        ] {
            assert_eq!(
                Command::new(&runner)
                    .args(&arguments)
                    .status()
                    .unwrap()
                    .code(),
                Some(2),
                "{arguments:?}"
            );
        }
        // A one-nanosecond target stops at the first iteration count: the body returns 2n.
        let output = Command::new(&runner)
            .args(["0", "2", "1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        // The C runtime writes text-mode newlines (CRLF) on Windows, and `parse_bench_output` reads lines.
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n"),
            "iterations 1\nsample 2\nsample 2\n"
        );
        temporary.close().unwrap();
    }

    #[test]
    fn spawn_captured_retries_executable_file_busy_only_for_local_runners() {
        let mut calls = 0;
        let value = spawn_captured_with_retry(false, 3, Duration::ZERO, || {
            calls += 1;
            if calls < 3 {
                Err(std::io::Error::from(std::io::ErrorKind::ExecutableFileBusy))
            } else {
                Ok("started")
            }
        })
        .unwrap();
        assert_eq!(value, "started");
        assert_eq!(calls, 3);

        calls = 0;
        let exhausted = spawn_captured_with_retry::<(), _>(false, 2, Duration::ZERO, || {
            calls += 1;
            Err(std::io::Error::from(std::io::ErrorKind::ExecutableFileBusy))
        })
        .unwrap_err();
        assert_eq!(exhausted.kind(), std::io::ErrorKind::ExecutableFileBusy);
        assert_eq!(calls, 3);

        calls = 0;
        let foreign_err = spawn_captured_with_retry::<(), _>(true, 5, Duration::ZERO, || {
            calls += 1;
            Err(std::io::Error::from(std::io::ErrorKind::ExecutableFileBusy))
        })
        .unwrap_err();
        assert_eq!(foreign_err.kind(), std::io::ErrorKind::ExecutableFileBusy);
        assert_eq!(calls, 1);
    }

    #[test]
    fn run_captured_preserves_missing_runner_diagnostics() {
        let missing = env::temp_dir().join("tsuzuri-ga55-missing-runner-does-not-exist");
        let foreign = run_captured(
            &mut Command::new(&missing),
            Duration::from_secs(5),
            false,
            "test",
            true,
        )
        .err()
        .unwrap();
        assert_eq!(foreign.code, "E2001");
        assert_eq!(
            foreign.kind,
            Some(DiagnosticKind::ForeignRunnerNotStartable.id())
        );

        let local = run_captured(
            &mut Command::new(&missing),
            Duration::from_secs(5),
            false,
            "test",
            false,
        )
        .err()
        .unwrap();
        assert_eq!(local.code, "E2002");
        assert_eq!(
            local.kind,
            Some(DiagnosticKind::ExternalToolNotRunnable.id())
        );
        assert!(
            local.message.starts_with("cannot start test runner: "),
            "{}",
            local.message
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn run_captured_retries_executable_held_open_for_writing() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let path = temporary.path.join("runner.sh");
        fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(writer);
        });
        let captured = run_captured(
            &mut Command::new(&path),
            Duration::from_secs(5),
            false,
            "test",
            false,
        )
        .unwrap();
        releaser.join().unwrap();
        assert!(captured.status.unwrap().success());
        temporary.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn execute_test_names_stack_exhaustion_signals() {
        for (script, expected) in [
            (
                "kill -SEGV $$",
                "terminated by signal 11; the stack was probably exhausted by deep recursion",
            ),
            ("kill -TRAP $$", "trapped or terminated by signal"),
            ("exit 1", "trapped or exited with code 1"),
        ] {
            let runner = Runner {
                program: "/bin/sh".into(),
                arguments: vec!["-c".into(), script.into()],
                coverage: None,
                foreign: false,
                overflow_fails: false,
            };
            assert_eq!(
                execute_test(&runner, 0, Duration::from_secs(5))
                    .unwrap()
                    .0
                    .as_deref(),
                Some(expected),
                "{script}"
            );
        }
    }
}
