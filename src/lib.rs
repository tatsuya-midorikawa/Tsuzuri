#[cfg(not(any(
    all(
        any(target_os = "windows", target_os = "linux"),
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "macos", target_arch = "aarch64")
)))]
compile_error!("Tsuzuri supports only Windows x64/Arm64, Linux x64/Arm64, and macOS Arm64 hosts");

pub mod abi;
pub mod api_diff;
pub mod app_bundle;
#[cfg(feature = "fast-backend")]
pub mod backend;
pub mod bindgen;
pub mod bindgen_objc;
pub mod bindgen_objc_input;
pub mod bindgen_winmd;
pub mod bindings;
mod bundle_identity;
pub mod cache;
pub mod canonical;
pub mod capabilities;
pub mod check;
pub mod com;
pub mod copies;
pub mod coverage;
pub mod diagnostic;
pub mod diagnostic_kinds;
pub mod diagram;
pub mod diff;
pub mod docgen;
pub mod doctest;
pub mod driver;
pub mod explain;
pub mod fetch;
pub mod fix;
pub mod formatter;
pub(crate) mod frontend_cache;
pub mod gpu;
pub mod gpu_devices;
pub mod guide;
mod guide_std;
pub mod hints;
mod interval;
pub mod kg;
pub mod lexer;
pub mod llvm;
pub mod lsp;
pub mod mcp;
pub mod notarize;
pub mod numeric;
pub mod objc;
pub(crate) mod objc_encoding;
pub mod overflow;
pub mod ownership;
pub mod package;
pub(crate) mod package_summary;
#[doc(hidden)]
pub mod parallel;
pub mod parallel_report;
pub mod parser;
pub mod plist;
pub mod prove;
mod ranges;
pub(crate) mod refinement;
pub mod repl;
pub mod resident;
mod runtime_cache;
mod self_tail;
pub mod server;
pub mod simd;
pub mod specialization_report;
pub mod stdlib;
pub mod syntax;
pub(crate) mod syntax_codec;
pub mod target;
pub mod timings;
pub mod trap;
pub mod tzlib;
pub mod watch;
pub mod winmd;
#[doc(hidden)]
pub mod winres;

use check::{ModuleInput, ModuleOrigin};
use diagnostic::{Diagnostic, DiagnosticKind, DiagnosticSet, Diagnostics, Span};
use std::ops::ControlFlow;

/// Whether an analysis may omit unreferenced functions of dependency packages using a verified
/// project summary (`package_summary`, PB20 / PB27 / PB28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnalysisReduction {
    /// Analyze every source in full.
    #[default]
    None,
    /// Diagnostics and knowledge graph only (`check`, PB20 / PB27).
    Check,
    /// Code-generating commands whose emission prunes to explicit roots (`build` executable or
    /// standalone WASM, `run`, `test`, PB28). Requires build-level program traits to match.
    Build,
}

/// One program source: a user file named `Name` or `Name.ext`, or a standard
/// library file at a virtual path such as `std/Math.tz`.
#[derive(Clone, Copy, Debug)]
pub struct SourceInput<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub origin: ModuleOrigin,
    /// The namespace that `path` is relative to: the root package's default
    /// namespace for its files, and empty for dependency and std files, whose
    /// paths already start with their namespace.
    pub namespace: &'a str,
    /// The edition that `text` is read with (G19): the edition of its package's manifest, and
    /// `Edition::LATEST` for a source that no manifest governs.
    pub edition: syntax::Edition,
    /// The dependency package that owns the source. `None` for the root package, which no
    /// package depends on, for sources without a manifest, and for std. W1005 reports a use of
    /// a deprecated declaration only when it is in another package, and only a declaration of
    /// a dependency can be used by another package.
    pub package: Option<&'a package::PackageId>,
    /// What the code of the source may name (E30): the scope of its package, the root package
    /// included, and `None` for a source that no manifest governs and for std, which name every
    /// module of their kind.
    pub scope: Option<&'a package::PackageScope>,
    /// The target that the program is analyzed for (E32): the declarations of the source whose
    /// `@cfg` does not hold for it are left out after the parse. The target of a project, and the
    /// machine the compiler runs on for the entry points of the library.
    pub target: target::TargetProfile,
    /// E35: whether `validate_orphan_instance` treats the root package as a dependency package
    /// (`build --emit tzlib`, `publish`, and `.tzlib` inputs of `check` and `audit`). Does not
    /// affect exports, `W1005`, `package_summary::is_root`, or capabilities.
    pub orphan_as_dependency: bool,
}

/// Checks a source with the stable 2026 convention. Use [`analyze_with_edition`] to select a
/// newer convention; CLI projects select their edition independently.
pub fn analyze(source: &str) -> Result<check::CheckedModule, Diagnostic> {
    analyze_all(source).map_err(first_error)
}

pub fn analyze_all(source: &str) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_modules_all(&[("Main", source)])
}

/// Checks one source with the current unified language specification (`Edition::LATEST`).
pub fn analyze_current(source: &str) -> Result<check::CheckedModule, Diagnostic> {
    analyze_with_edition(source, syntax::Edition::LATEST)
}

/// Checks source-only modules with the current unified language specification (`Edition::LATEST`).
pub fn analyze_modules_current(
    sources: &[(&str, &str)],
) -> Result<check::CheckedModule, Diagnostic> {
    analyze_modules_with_edition(sources, syntax::Edition::LATEST)
}

/// Checks one source in the requested edition with the embedded library.
pub fn analyze_with_edition(
    source: &str,
    edition: syntax::Edition,
) -> Result<check::CheckedModule, Diagnostic> {
    analyze_modules_with_edition(&[("Main", source)], edition)
}

/// Checks source-only modules in the requested edition with the embedded library.
pub fn analyze_modules_with_edition(
    sources: &[(&str, &str)],
    edition: syntax::Edition,
) -> Result<check::CheckedModule, Diagnostic> {
    let std_sources = stdlib::sources_for(sources.iter().map(|(_, text)| *text));
    analyze_modules_in_edition(sources, &std_sources, edition).map_err(first_error)
}

/// Checks user sources together with the embedded standard library.
pub fn analyze_modules(sources: &[(&str, &str)]) -> Result<check::CheckedModule, Diagnostic> {
    analyze_modules_all(sources).map_err(first_error)
}

pub fn analyze_modules_all(
    sources: &[(&str, &str)],
) -> Result<check::CheckedModule, DiagnosticSet> {
    let std_sources = stdlib::sources_for(sources.iter().map(|(_, text)| *text));
    analyze_modules_with_std_all(sources, &std_sources)
}

/// Checks user sources with `std_sources`, given as `("std/Name.tz", text)`,
/// in place of the embedded standard library; an empty slice is an empty
/// custom library.
pub fn analyze_modules_with_std(
    sources: &[(&str, &str)],
    std_sources: &[(&str, &str)],
) -> Result<check::CheckedModule, Diagnostic> {
    analyze_modules_with_std_all(sources, std_sources).map_err(first_error)
}

/// The compatibility entry points without an edition read every source, user and custom std,
/// with 2026 conventions. No source belongs to a package.
pub fn analyze_modules_with_std_all(
    sources: &[(&str, &str)],
    std_sources: &[(&str, &str)],
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_modules_in_edition(sources, std_sources, syntax::Edition::E2026)
}

/// `analyze_modules_all` with the contract mode of a command (A21): `Off` strips the woven
/// contract lines before specialization, after checking them as `Check` does.
pub fn analyze_modules_with_contracts(
    sources: &[(&str, &str)],
    mode: check::contracts::ContractMode,
) -> Result<check::CheckedModule, DiagnosticSet> {
    // The property tests of `test` mode use `Gen` whether the sources name it or not, as
    // `tsuzuri test --contracts test` loads it.
    let generated = (mode == check::contracts::ContractMode::Test).then_some("Gen");
    let std_sources = stdlib::sources_for(sources.iter().map(|(_, text)| *text).chain(generated));
    let inputs: Vec<_> = sources
        .iter()
        .map(|(path, text)| SourceInput {
            path,
            text,
            origin: ModuleOrigin::User,
            namespace: "",
            edition: syntax::Edition::E2026,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        })
        .chain(std_sources.iter().map(|(path, text)| SourceInput {
            path,
            text,
            origin: ModuleOrigin::Std,
            namespace: "",
            edition: syntax::Edition::LATEST,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        }))
        .collect();
    analyze_inputs_with_contracts(&inputs, None, None, parallel::Parallelism::library(), mode)
}

fn analyze_modules_in_edition(
    sources: &[(&str, &str)],
    std_sources: &[(&str, &str)],
    edition: syntax::Edition,
) -> Result<check::CheckedModule, DiagnosticSet> {
    let inputs: Vec<_> = sources
        .iter()
        .map(|(path, text)| SourceInput {
            path,
            text,
            origin: ModuleOrigin::User,
            namespace: "",
            edition,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        })
        .chain(std_sources.iter().map(|(path, text)| {
            let std_edition = if stdlib::is_embedded_source(path, text) {
                syntax::Edition::LATEST
            } else {
                edition
            };
            SourceInput {
                path,
                text,
                origin: ModuleOrigin::Std,
                namespace: "",
                edition: std_edition,
                package: None,
                scope: None,
                target: target::TargetProfile::host(),
                orphan_as_dependency: false,
            }
        }))
        .collect();
    analyze_inputs_all(&inputs)
}

pub(crate) fn first_error(errors: DiagnosticSet) -> Diagnostic {
    errors.first().expect("a failed analysis has a diagnostic")
}

/// The single parse entry point. Sources are parsed in the given order, so a
/// diagnostic's `Span::source` indexes `inputs`.
pub fn analyze_inputs_all(
    inputs: &[SourceInput<'_>],
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_indexed_all(inputs, None)
}

pub(crate) fn analyze_inputs_indexed_all(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_with(inputs, semantic, None, parallel::Parallelism::library())
}

/// Reports an invalid `TSUZURI_THREADS`, the bound on the threads that the compiler itself uses
/// to analyze a program. The commands of the command line call it before they analyze anything;
/// the analyses that a library user starts use one thread unless the variable asks for more.
pub fn validate_thread_setting() -> Result<(), Diagnostic> {
    parallel::Parallelism::validate_environment()
}

/// A module of the program: its name, namespace and whether it is the entry, the program that
/// was parsed, and the hashes that the frontend cache records.
type ParsedInput = (
    (String, String, bool),
    syntax::Program,
    Option<([u8; 32], [u8; 32])>,
);

/// The work of one source: its module identity and its program, looked up in `cache` when there
/// is one. Nothing shared changes, so the sources can be parsed in any order and on any thread.
/// The lookup is for `FrontendCache::commit`; there is none when the source is not looked up.
type ResidentParseUpdate = (usize, syntax::Edition, [u8; 32], std::sync::Arc<[u8]>);

fn parse_input(
    id: usize,
    input: &SourceInput<'_>,
    cache: Option<&frontend_cache::FrontendCache>,
    resident_map: Option<&resident::ParsedProgramMap>,
) -> (
    Result<ParsedInput, Vec<Diagnostic>>,
    Option<frontend_cache::Lookup>,
    Option<ResidentParseUpdate>,
    syntax::CfgDiagnostics,
) {
    let (name, extension) = match input.origin {
        ModuleOrigin::User => input
            .path
            .rsplit_once('.')
            .filter(|(_, extension)| syntax::SourceKind::from_extension(extension).is_some())
            .map_or((input.path, None), |(name, extension)| {
                (name, Some(extension))
            }),
        ModuleOrigin::Std => {
            let Some(name) = stdlib::module_name(input.path) else {
                let error = Diagnostic::of(
                    DiagnosticKind::InvalidStdPath,
                    format!(
                        "invalid standard library path '{}'; std sources are flat files such as 'std/Math.tz'",
                        input.path
                    ),
                    Span::default().in_source(id),
                );
                return (
                    Err(vec![error]),
                    None,
                    None,
                    syntax::CfgDiagnostics::default(),
                );
            };
            (
                name,
                input.path.rsplit_once('.').map(|(_, extension)| extension),
            )
        }
    };
    let name = if input.origin == ModuleOrigin::User {
        None
    } else {
        Some(name.to_owned())
    };
    let (parsed, lookup, resident_update) = match cache {
        Some(cache) => {
            let (parsed, lookup) = cache.lookup(input.text, id, input.edition);
            let parsed =
                parsed.map(|parsed| (parsed.program, Some((parsed.key, parsed.interface))));
            (parsed, Some(lookup), None)
        }
        None => {
            if let Some(map) = resident_map {
                if input.origin == ModuleOrigin::Std
                    && input.edition == syntax::Edition::LATEST
                    && let Some(index) = stdlib::embedded_index(input.path, input.text)
                    && let Some(program) = stdlib::cached_program(index, id)
                {
                    (Ok((program, None)), None, None)
                } else {
                    let mut hash = cache::Sha256::new();
                    hash.field("source", input.text.as_bytes());
                    let text_hash = hash.finalize();
                    if let Some((saved_hash, bytes)) = map.get(&(id, input.edition.0))
                        && saved_hash == &text_hash
                        && let Ok(program) = syntax_codec::decode(bytes, id)
                    {
                        (Ok((program, None)), None, None)
                    } else {
                        match parser::parse_with_source_all(input.text, id, input.edition) {
                            Ok(program) => {
                                let update =
                                    syntax_codec::encode(&program, id, syntax_codec::Mode::Full)
                                        .ok()
                                        .map(|bytes| {
                                            (
                                                id,
                                                input.edition,
                                                text_hash,
                                                std::sync::Arc::<[u8]>::from(bytes),
                                            )
                                        });
                                (Ok((program, None)), None, update)
                            }
                            Err(errors) => (Err(errors), None, None),
                        }
                    }
                }
            } else {
                (
                    parser::parse_with_source_all(input.text, id, input.edition)
                        .map(|program| (program, None)),
                    None,
                    None,
                )
            }
        }
    };
    let mut cfg_diagnostics = syntax::CfgDiagnostics::default();
    let parsed = parsed.and_then(|(mut program, hashes)| {
        program.source_kind = extension.and_then(syntax::SourceKind::from_extension);
        // E32 / E37: the parse and its cache entry hold every declaration; the analysis sees the
        // target's declarations and diagnostics-only `@cfg` metadata.
        cfg_diagnostics = program.filter_cfg_with_diagnostics(input.target).1;
        let identity = match name {
            Some(name) => (name, stdlib::NAMESPACE.to_owned(), false),
            None => {
                let declared = program.namespace.as_ref().map(|namespace| &namespace.path);
                let instance = input.scope.map_or("", |scope| scope.instance.as_str());
                let (key, namespace) =
                    module_identity(input.path, declared, input.namespace, instance).map_err(
                        |mut error| {
                            error.span.source = Some(id);
                            vec![error]
                        },
                    )?;
                let entry = module_name_from_relative(std::path::Path::new(input.path))
                    .is_ok_and(|relative| relative == "Main");
                (key, namespace, entry)
            }
        };
        Ok((identity, program, hashes))
    });
    (parsed, lookup, resident_update, cfg_diagnostics)
}

/// The text that one worker takes before the parse stage uses another thread, and the least
/// number of sources a worker takes.
const PARSE_BYTES_PER_WORKER: usize = 32 << 10;
const PARSE_SOURCES_PER_WORKER: usize = 2;

/// How many workers parse `inputs`, and the order in which they take the sources: the largest
/// first, so that the last source taken is a small one. Sources are claimed one at a time.
fn parse_plan(
    inputs: &[SourceInput<'_>],
    parallelism: parallel::Parallelism,
) -> (usize, Option<Vec<usize>>) {
    let bytes: usize = inputs.iter().map(|input| input.text.len()).sum();
    let workers = parallelism
        .workers(bytes, PARSE_BYTES_PER_WORKER)
        .min(parallelism.workers(inputs.len(), PARSE_SOURCES_PER_WORKER));
    if workers < 2 {
        return (workers, None);
    }
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    order.sort_by_key(|&id| std::cmp::Reverse(inputs[id].text.len()));
    (workers, Some(order))
}

/// Parses `inputs` in order, through a project's frontend cache when `cache` is given, and
/// checks them. The cache changes neither the programs nor the diagnostics: parsing stops
/// and reports in the same order, and the manifest is recorded only after every parse succeeds.
/// `parallelism` bounds the threads of the stages that run in parallel; it changes neither the
/// result nor the order and content of the diagnostics.
pub(crate) fn analyze_inputs_with(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
    cache: Option<&mut frontend_cache::FrontendCache>,
    parallelism: parallel::Parallelism,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_with_contracts(
        inputs,
        semantic,
        cache,
        parallelism,
        check::contracts::ContractMode::Check,
    )
}

/// `analyze_inputs_with` in a command's contract mode (A21).
pub(crate) fn analyze_inputs_with_contracts(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
    cache: Option<&mut frontend_cache::FrontendCache>,
    parallelism: parallel::Parallelism,
    contracts: check::contracts::ContractMode,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_core(inputs, semantic, cache, parallelism, None, contracts)
}

/// `analyze_inputs_with` that also fills `capture`, the declaration view of the knowledge graph
/// (G26). With a capture the semantic index is the capture's, so `semantic` must be `None` then.
/// The capture changes neither the result nor the diagnostics.
pub(crate) fn analyze_inputs_core(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
    cache: Option<&mut frontend_cache::FrontendCache>,
    parallelism: parallel::Parallelism,
    capture: Option<&mut check::kg_capture::Capture>,
    contracts: check::contracts::ContractMode,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_core_reduced(
        inputs,
        semantic,
        cache,
        parallelism,
        capture,
        contracts,
        AnalysisReduction::None,
    )
}

/// `analyze_inputs_core` with an explicit dependency-summary reduction mode (PB28).
pub(crate) fn analyze_inputs_core_reduced(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
    cache: Option<&mut frontend_cache::FrontendCache>,
    parallelism: parallel::Parallelism,
    capture: Option<&mut check::kg_capture::Capture>,
    contracts: check::contracts::ContractMode,
    reduction: AnalysisReduction,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_unannotated(
        inputs,
        semantic,
        cache,
        parallelism,
        capture,
        contracts,
        None,
        reduction,
    )
    .map_err(|mut set| {
        hints::annotate(&mut set, inputs);
        set
    })
}

/// Cached dependency summary + semantic slice for in-memory editor reduced analysis (PB29 Phase 3).
pub(crate) struct CachedEditorDep {
    pub(crate) dep_key: [u8; 32],
    pub(crate) root_world: [u8; 32],
    pub(crate) summary: package_summary::Summary,
    pub(crate) semantic: check::semantic::DependencySemantic,
}

/// The language server's analysis (PB08): `analyze_inputs_semantic` with `parallelism`, whose
/// module keeps the call facts of its ownership check for `copies::EditorModule::costly_sites`,
/// and whose unresolved names also find the opt-in std modules that `inputs` do not hold (O6).
pub(crate) fn analyze_inputs_for_editor(
    inputs: &[SourceInput<'_>],
    index: &mut check::semantic::SemanticIndex,
    parallelism: parallel::Parallelism,
) -> Result<copies::EditorModule, DiagnosticSet> {
    let mut editor = check::EditorCheck {
        copy_facts: None,
        opt_in_candidates: true,
        want_copy_facts: true,
    };
    let checked = analyze_inputs_unannotated(
        inputs,
        Some(&mut *index),
        None,
        parallelism,
        None,
        check::contracts::ContractMode::Check,
        Some(&mut editor),
        AnalysisReduction::None,
    )
    .map_err(|mut set| {
        hints::annotate(&mut set, inputs);
        set
    });
    let texts: Vec<_> = inputs.iter().map(|input| input.text).collect();
    index.retain_spelled(&texts);
    checked.map(|module| copies::EditorModule::new(module, editor.copy_facts))
}

/// Diagnostics-only editor analysis (PB40): verifies a candidate quick-fix or `source.fixAll`
/// edit without building a `SemanticIndex`, `CopyFacts`, or cloning `CheckedModule`, reusing
/// `ResidentSnapshot` directly from source text hashes (parsing only modified files) and falling
/// back to `StdCheckedTemplate`-accelerated full checking when needed.
pub(crate) fn analyze_inputs_for_editor_diagnostics(
    inputs: &[SourceInput<'_>],
    parallelism: parallel::Parallelism,
) -> Result<Vec<Diagnostic>, DiagnosticSet> {
    let embedded_std_from = embedded_std_start(inputs);
    if let Some(fast) =
        check::try_editor_diagnostics_resident(inputs, embedded_std_from, |id, input| {
            let (parsed, _, _, _) = parse_input(id, input, None, None);
            parsed.map(|(identity, program, _)| (identity, program))
        })
    {
        return fast;
    }
    let _check_only = resident::CheckOnlyScope::enter(true);
    let mut editor = check::EditorCheck {
        copy_facts: None,
        opt_in_candidates: true,
        want_copy_facts: false,
    };
    analyze_inputs_unannotated(
        inputs,
        None,
        None,
        parallelism,
        None,
        check::contracts::ContractMode::Check,
        Some(&mut editor),
        AnalysisReduction::None,
    )
    .map(|module| module.warnings)
    .map_err(|mut set| {
        hints::annotate(&mut set, inputs);
        set
    })
}

/// `analyze_inputs_for_editor` with in-memory dependency summary reduction and `DependencySemantic`
/// merging when no dependency-package source file is open (`allow_reduced`, PB29 Phase 3).
pub(crate) fn analyze_inputs_for_editor_cached(
    inputs: &[SourceInput<'_>],
    index: &mut check::semantic::SemanticIndex,
    parallelism: parallel::Parallelism,
    allow_reduced: bool,
    dep_cache: &mut Vec<CachedEditorDep>,
    add_heads: impl Fn(&mut check::semantic::SemanticIndex, Option<&[bool]>),
) -> Result<copies::EditorModule, DiagnosticSet> {
    const EDITOR_IDENTITY: [u8; 32] = [0xED; 32];
    let texts: Vec<_> = inputs.iter().map(|input| input.text).collect();
    let is_dep: Vec<bool> = inputs
        .iter()
        .map(|input| input.origin == ModuleOrigin::User && input.package.is_some())
        .collect();
    let has_deps = package_summary::applies(inputs);
    // The language server loads every project for the machine that it runs on (E31).
    let dep_key = has_deps.then(|| package_summary::dependency_key(&EDITOR_IDENTITY, None, inputs));
    if allow_reduced
        && let Some(dep_key) = dep_key
        && dep_cache.iter().any(|entry| entry.dep_key == dep_key)
    {
        let resident_snapshot = resident::snapshot_parsed_programs();
        let mut root_updates = Vec::new();
        let roots: Option<Vec<_>> = inputs
            .iter()
            .enumerate()
            .filter(|(_, input)| package_summary::is_root(input))
            .map(|(id, input)| {
                let (parsed, _, update, cfg_diag) =
                    parse_input(id, input, None, resident_snapshot.as_ref());
                root_updates.extend(update);
                let parsed = parsed.ok()?;
                let iface = frontend_cache::interface_hash(&EDITOR_IDENTITY, &parsed.1, id).ok()?;
                Some((id, parsed, iface, cfg_diag))
            })
            .collect();
        if let Some(roots) = roots {
            for (id, edition, text_hash, encoded) in root_updates {
                resident::commit_parsed_program(id, edition, text_hash, encoded);
            }
            let mut interfaces = vec![None; inputs.len()];
            for &(id, _, iface, _) in &roots {
                interfaces[id] = Some(iface);
            }
            if let Some(world) = package_summary::root_world(inputs, interfaces)
                && let Some(cached_pos) = dep_cache
                    .iter()
                    .position(|e| e.dep_key == dep_key && e.root_world == world)
                && !dep_cache[cached_pos].summary.at_a_limit()
                && let Some(plan) = dep_cache[cached_pos].summary.plan(
                    inputs,
                    roots
                        .iter()
                        .map(|(_, ((name, _, _), program, _), _, _)| (name.as_str(), program)),
                )
                && !plan.removed.iter().flatten().all(Vec::is_empty)
            {
                let entry = dep_cache.remove(cached_pos);
                dep_cache.push(entry);
                let cached = dep_cache.last().expect("just pushed");
                let mut parsed_roots: Vec<_> = inputs.iter().map(|_| None).collect();
                for (id, parsed, _, cfg_diag) in roots {
                    parsed_roots[id] = Some(std::sync::Mutex::new(Some((parsed, cfg_diag))));
                }
                let mut programs = Vec::with_capacity(inputs.len());
                let mut cfg_diagnostics = Vec::with_capacity(inputs.len());
                let mut updates = Vec::new();
                let (workers, claim) = parse_plan(inputs, parallelism);
                parallel::ordered_for_each(
                    inputs.len(),
                    workers,
                    1,
                    claim.as_deref(),
                    |id| {
                        if let Some(root) = &parsed_roots[id] {
                            let taken = root.lock().ok().and_then(|mut slot| slot.take());
                            return match taken {
                                Some((parsed, cfg_diag)) => (Some(parsed), cfg_diag, None),
                                None => (None, syntax::CfgDiagnostics::default(), None),
                            };
                        }
                        let (parsed, _, update, cfg_diag) =
                            parse_input(id, &inputs[id], None, resident_snapshot.as_ref());
                        let parsed =
                            parsed
                                .ok()
                                .and_then(|mut parsed| match plan.removed[id].as_deref() {
                                    Some(removed) => package_summary::elide(&mut parsed.1, removed)
                                        .then_some(parsed),
                                    None => Some(parsed),
                                });
                        (parsed, cfg_diag, update)
                    },
                    |_, outcome| {
                        let (parsed, cfg_diag, update) = outcome.get();
                        updates.extend(update);
                        match parsed {
                            Some(prog) => {
                                programs.push(prog);
                                cfg_diagnostics.push(cfg_diag);
                                ControlFlow::Continue(())
                            }
                            None => ControlFlow::Break(()),
                        }
                    },
                );
                for (id, edition, text_hash, encoded) in updates {
                    resident::commit_parsed_program(id, edition, text_hash, encoded);
                }
                if programs.len() == inputs.len() {
                    let modules = module_inputs(&programs, inputs);
                    let embedded_std_from = embedded_std_start(inputs);
                    let mut editor = check::EditorCheck {
                        copy_facts: None,
                        opt_in_candidates: true,
                        want_copy_facts: true,
                    };
                    package_summary::reset_counts();
                    let _plan_scope = package_summary::PlanScope::enter(&plan);
                    let checked = check::check_modules_with_capture_std(
                        &modules,
                        Some(&mut *index),
                        None,
                        parallelism,
                        check::contracts::ContractMode::Check,
                        Some(&mut editor),
                        embedded_std_from,
                        Some(inputs),
                        Some(&cfg_diagnostics),
                    );
                    drop(_plan_scope);
                    let counts = package_summary::counts();
                    match checked {
                        Ok(mut module) => {
                            if let Some(warnings) = cached.summary.accept(
                                inputs,
                                std::mem::take(&mut module.warnings),
                                &counts,
                                None,
                            ) {
                                module.warnings = warnings;
                                index.retain_spelled_subset(&texts, Some(&is_dep));
                                add_heads(index, Some(&is_dep));
                                check::semantic::merge_dependency_semantic(
                                    index,
                                    &cached.semantic,
                                    &is_dep,
                                );
                                return Ok(copies::EditorModule::new(module, editor.copy_facts));
                            }
                        }
                        Err(mut errors) => {
                            if cached.summary.accept_errors(inputs, &errors, &counts) {
                                hints::annotate(&mut errors, inputs);
                                return Err(errors);
                            }
                        }
                    }
                    *index = check::semantic::SemanticIndex::default();
                }
            }
        }
    }
    // Full editor analysis path: runs every source and records `(Summary, DependencySemantic)`.
    package_summary::reset_counts();
    let mut programs = Vec::new();
    let mut cfg_diagnostics = Vec::with_capacity(inputs.len());
    let mut diagnostics = Diagnostics::new(0);
    let resident_snapshot = resident::snapshot_parsed_programs();
    let mut resident_updates = Vec::new();
    let (workers, claim) = parse_plan(inputs, parallelism);
    parallel::ordered_for_each(
        inputs.len(),
        workers,
        1,
        claim.as_deref(),
        |id| parse_input(id, &inputs[id], None, resident_snapshot.as_ref()),
        |_, outcome| {
            if diagnostics.is_full() {
                return ControlFlow::Break(());
            }
            let (parsed, _, update, cfg_diag) = outcome.get();
            resident_updates.extend(update);
            match parsed {
                Ok(program) => {
                    programs.push(program);
                    cfg_diagnostics.push(cfg_diag);
                }
                Err(errors) => diagnostics.extend(errors),
            }
            ControlFlow::Continue(())
        },
    );
    for (id, edition, text_hash, encoded) in resident_updates {
        resident::commit_parsed_program(id, edition, text_hash, encoded);
    }
    if !diagnostics.is_empty() {
        let mut set = diagnostics.finish();
        hints::annotate(&mut set, inputs);
        return Err(set);
    }
    let embedded_std_from = embedded_std_start(inputs);
    let modules = module_inputs(&programs, inputs);
    let mut editor = check::EditorCheck {
        copy_facts: None,
        opt_in_candidates: true,
        want_copy_facts: true,
    };
    let checked = check::check_modules_with_capture_std(
        &modules,
        Some(&mut *index),
        None,
        parallelism,
        check::contracts::ContractMode::Check,
        Some(&mut editor),
        embedded_std_from,
        Some(inputs),
        Some(&cfg_diagnostics),
    )
    .map_err(|mut set| {
        hints::annotate(&mut set, inputs);
        set
    });
    index.retain_spelled(&texts);
    if let Ok(ref module) = checked {
        add_heads(index, None);
        if let Some(dep_key) = dep_key {
            let counts = package_summary::counts();
            let interfaces = programs.iter().enumerate().map(|(id, (_, prog, _))| {
                if package_summary::is_root(&inputs[id]) {
                    frontend_cache::interface_hash(&EDITOR_IDENTITY, prog, id).ok()
                } else {
                    None
                }
            });
            if let Some(world) = package_summary::root_world(inputs, interfaces)
                && let Some(summary) = package_summary::Summary::build(
                    inputs,
                    programs
                        .iter()
                        .map(|((name, _, _), prog, _)| (name.as_str(), prog)),
                    &module.warnings,
                    world,
                    counts,
                    None,
                )
            {
                let dep_sem = check::semantic::extract_dependency_semantic(index, &is_dep);
                dep_cache.retain(|e| !(e.dep_key == dep_key && e.root_world == world));
                if dep_cache.len() >= 2 {
                    dep_cache.remove(0);
                }
                dep_cache.push(CachedEditorDep {
                    dep_key,
                    root_world: world,
                    summary,
                    semantic: dep_sem,
                });
            }
        }
    }
    checked.map(|module| copies::EditorModule::new(module, editor.copy_facts))
}

/// Checks `inputs` once and fills `capture` (G26), keeping only references of the semantic index
/// that the sources spell, as `analyze_inputs_semantic` does.
pub(crate) fn analyze_inputs_captured(
    inputs: &[SourceInput<'_>],
    capture: &mut check::kg_capture::Capture,
    parallelism: parallel::Parallelism,
) -> Result<check::CheckedModule, DiagnosticSet> {
    analyze_inputs_core(
        inputs,
        None,
        None,
        parallelism,
        Some(&mut *capture),
        check::contracts::ContractMode::Check,
    )
}

/// `analyze_inputs_with` without the hints of the failed analysis, doing what `editor` asks
/// (`check::EditorCheck`, PB08).
#[allow(clippy::too_many_arguments)]
fn analyze_inputs_unannotated(
    inputs: &[SourceInput<'_>],
    semantic: Option<&mut check::semantic::SemanticIndex>,
    mut cache: Option<&mut frontend_cache::FrontendCache>,
    parallelism: parallel::Parallelism,
    capture: Option<&mut check::kg_capture::Capture>,
    contracts: check::contracts::ContractMode,
    editor: Option<&mut check::EditorCheck>,
    reduction: AnalysisReduction,
) -> Result<check::CheckedModule, DiagnosticSet> {
    // PB20 / PB27 / PB28: `check` (with or without knowledge graph) and root-pruned codegen
    // commands (`build` executable/standalone WASM, `run`, `test`) analyze the program without the
    // dependency functions that the project's summary lets them leave out, and record the summary
    // after a full analysis that passed.
    let mut capture = capture;
    let reduction = match (&capture, reduction) {
        (Some(capture), _) => capture.reduction,
        (None, AnalysisReduction::None) if resident::is_check_only() => AnalysisReduction::Check,
        (None, mode) => mode,
    };
    let mut recording = None;
    let mut deferred_resident = false;
    let std_slice = embedded_std_start(inputs).filter(|&first_std| first_std > 0);
    let std_reduction_allowed = semantic.is_none()
        && editor.is_none()
        && matches!(
            contracts,
            check::contracts::ContractMode::Check | check::contracts::ContractMode::Off
        )
        && reduction != AnalysisReduction::None
        && !capture.as_ref().is_some_and(|c| c.include_std);
    let mut std_summary_state: Option<(usize, [u8; 32], Option<package_summary::StdSummary>)> =
        if std_reduction_allowed
            && let Some(first_std) = std_slice
            && let Some(cache) = cache.as_deref()
        {
            let std_key = package_summary::std_summary_key(cache.identity(), &inputs[first_std..]);
            let loaded = cache.read_std_summary(&std_key).and_then(|bytes| {
                package_summary::StdSummary::decode(&bytes, cache.identity(), &std_key)
            });
            Some((first_std, std_key, loaded))
        } else {
            None
        };
    if let Some(cache) = cache.as_deref_mut().filter(|_| {
        semantic.is_none()
            && editor.is_none()
            && matches!(
                contracts,
                check::contracts::ContractMode::Check | check::contracts::ContractMode::Off
            )
            && reduction != AnalysisReduction::None
            && package_summary::applies(inputs)
    }) {
        // The phase of a summary that was found begins with its key and its decoding.
        let started = timings::start();
        let key = package_summary::dependency_key(cache.identity(), cache.target(), inputs);
        let stored = cache.read_summary();
        let summary = stored
            .as_deref()
            .and_then(|bytes| package_summary::Summary::decode(bytes, cache.identity(), &key));
        let std_for_dep = std_summary_state
            .as_ref()
            .and_then(|(first_std, _, summary)| summary.as_ref().map(|s| (*first_std, s)));
        let reduced = summary.map(|summary| {
            let plan_time = PlanTime(started);
            let graph = capture.is_some();
            let reduced = parse_reduced(
                inputs,
                cache,
                &key,
                &summary,
                std_for_dep,
                graph,
                contracts,
                parallelism,
            )
            .and_then(|mut parsed| {
                drop(plan_time);
                let judged = judge_reduced(
                    inputs,
                    &mut parsed.programs,
                    &parsed.cfg_diagnostics,
                    &parsed.plan,
                    &summary,
                    capture.as_deref_mut(),
                    parsed.recorded,
                    contracts,
                    reduction,
                    parsed.std_elided,
                    parallelism,
                )?;
                // The sources parsed, so the cache records them as after a full
                // analysis, whether the check passed or not.
                for lookup in parsed.lookups {
                    cache.commit(lookup);
                }
                {
                    let _cache_time = timings::Phase::start("cache");
                    cache.finish(&module_records(&parsed.programs, inputs));
                }
                Ok(judged)
            });
            reduced.unwrap_or_else(|unused| unused)
        });
        match reduced {
            Some(Reduced::Passed(module)) => return Ok(*module),
            Some(Reduced::Errors(errors)) => return Err(*errors),
            // The summary is the one that a full analysis would record again; if the process
            // holds a full snapshot, let `check_modules_resident` answer before cold check.
            Some(Reduced::NoPlan) => {
                deferred_resident = resident::holds_analysis_snapshot()
                    && contracts == check::contracts::ContractMode::Check;
            }
            // A summary that was tried is compared with the next one, so that an equal one is
            // not written again; other bytes are not kept through the analysis.
            tried => {
                package_summary::reset_counts();
                deferred_resident = tried.is_none()
                    && resident::holds_analysis_snapshot()
                    && contracts == check::contracts::ContractMode::Check;
                recording = Some((key, stored.filter(|_| tried.is_some())));
            }
        }
    }
    // PB36: standalone embedded-std body skipping when no PB20 dependency summary is recording
    // and no resident full snapshot is ready to answer immediately.
    if recording.is_none()
        && !deferred_resident
        && let Some((first_std, _, Some(ref std_summary))) = std_summary_state
        && let Some(cache) = cache.as_deref_mut()
    {
        let plan_time = timings::Phase::start("std-summary-plan");
        let plan = std_summary.plan(inputs, first_std).filter(|plan| {
            !plan.removed[first_std..]
                .iter()
                .flatten()
                .all(Vec::is_empty)
        });
        drop(plan_time);
        if let Some(plan) = plan {
            match run_std_reduced(
                inputs,
                first_std,
                cache,
                &plan,
                std_summary,
                capture.as_deref_mut(),
                contracts,
                parallelism,
            ) {
                StdReduced::Passed(module) => return Ok(*module),
                StdReduced::Errors(errors) => return Err(*errors),
                StdReduced::Fallback => {}
            }
        }
    }
    let record_std = std_summary_state
        .take()
        .and_then(|(first_std, std_key, loaded)| loaded.is_none().then_some((first_std, std_key)));
    let mut programs = Vec::new();
    let mut diagnostics = Diagnostics::new(0);
    let mut cfg_diagnostics = Vec::with_capacity(inputs.len());
    let mut lookups = Vec::new();
    let parse_time = timings::Phase::start("parse");
    // The sources are parsed in parallel and read in order: the first source after `diagnostics`
    // is full is not read (a stage on one thread does not even parse it), and the cache records
    // the sources that were read, in their order, after the stage.
    let shared = cache.as_deref();
    let resident_snapshot = if shared.is_none() {
        resident::snapshot_parsed_programs()
    } else {
        None
    };
    let mut resident_updates = Vec::new();
    let (workers, claim) = parse_plan(inputs, parallelism);
    parallel::ordered_for_each(
        inputs.len(),
        workers,
        1,
        claim.as_deref(),
        |id| parse_input(id, &inputs[id], shared, resident_snapshot.as_ref()),
        |_, outcome| {
            if diagnostics.is_full() {
                return ControlFlow::Break(());
            }
            let (parsed, lookup, resident_update, cfg_diag) = outcome.get();
            lookups.extend(lookup);
            resident_updates.extend(resident_update);
            match parsed {
                Ok(program) => {
                    programs.push(program);
                    cfg_diagnostics.push(cfg_diag);
                }
                Err(errors) => diagnostics.extend(errors),
            }
            ControlFlow::Continue(())
        },
    );
    if let Some(cache) = cache.as_deref_mut() {
        for lookup in lookups {
            cache.commit(lookup);
        }
    }
    for (id, edition, text_hash, encoded) in resident_updates {
        resident::commit_parsed_program(id, edition, text_hash, encoded);
    }
    drop(parse_time);
    if !diagnostics.is_empty() {
        return Err(diagnostics.finish());
    }
    if let Some(cache) = cache.as_deref_mut() {
        let _cache_time = timings::Phase::start("cache");
        cache.finish(&module_records(&programs, inputs));
    }
    // A21 Phase 3: `--contracts test` turns the contract lines of the user's functions into
    // property tests.
    let mut skipped = Vec::new();
    if contracts == check::contracts::ContractMode::Test {
        for (((name, _, _), program, _), input) in programs.iter_mut().zip(inputs) {
            if input.origin == ModuleOrigin::User {
                skipped.extend(check::contracts::generate_tests(program, name));
            }
        }
    }
    let embedded_std_from =
        embedded_std_start(inputs).filter(|_| contracts != check::contracts::ContractMode::Test);
    // A21: `off` emits no contract checks, but checks the woven lines once first, so that the
    // checks after specialization (ownership, purity, effects) do not depend on the mode.
    if contracts == check::contracts::ContractMode::Off
        && programs.iter().zip(inputs).any(|((_, program, _), input)| {
            input.origin == ModuleOrigin::User
                && program
                    .functions
                    .iter()
                    .any(|function| function.contracts.iter().any(|c| !c.kind.is_static()))
        })
    {
        let modules = module_inputs(&programs, inputs);
        check::check_modules_with_capture_std(
            &modules,
            None,
            None,
            parallelism,
            check::contracts::ContractMode::Check,
            None,
            embedded_std_from,
            Some(inputs),
            Some(&cfg_diagnostics),
        )?;
    }
    // When no reduced plan applied, try any full resident snapshot before cold check.
    let answered = if deferred_resident {
        let modules = module_inputs(&programs, inputs);
        check::check_modules_resident(
            &modules,
            capture.as_deref_mut(),
            parallelism,
            embedded_std_from,
        )
        .map(Ok)
    } else {
        None
    };
    if answered.is_some() {
        recording = None;
    }
    let checked = match answered {
        Some(answer) => answer,
        None => {
            // PB39 Phase 1: move untyped function bodies out of `programs` into `check` so we
            // never hold two full AST copies simultaneously and free them before specialization.
            let owned_functions =
                (!resident::is_active()).then(|| take_function_declarations(&mut programs));
            let modules = module_inputs(&programs, inputs);
            check::check_modules_with_capture_std_owned(
                &modules,
                owned_functions,
                if capture.is_some() { None } else { semantic },
                capture.as_deref_mut(),
                parallelism,
                contracts,
                editor,
                embedded_std_from,
                Some(inputs),
                Some(&cfg_diagnostics),
            )
        }
    };
    if let (Some((key, stored)), Some(cache), Ok(module)) = (recording, cache.as_deref(), &checked)
        && let Some(world) = package_summary::root_world(
            inputs,
            programs
                .iter()
                .map(|(_, _, hashes)| hashes.map(|(_, interface)| interface)),
        )
    {
        let _summary_time = timings::Phase::start("summary-record");
        let named = || {
            programs
                .iter()
                .map(|((name, _, _), program, _)| (name.as_str(), program))
        };
        let build_flags = (!(resident::is_active() && resident::is_check_only()))
            .then(|| llvm::program_build_flags(module));
        let summary = package_summary::Summary::build(
            inputs,
            named(),
            &module.warnings,
            world,
            package_summary::counts(),
            build_flags,
        );
        if let Some(bytes) = summary
            .as_ref()
            .map(|summary| summary.encode(cache.identity(), &key))
            && stored.as_deref() != Some(bytes.as_slice())
        {
            cache.write_summary(&bytes);
        }
        // PB27 / PB29 Phase 2: record the dependency rows and `S_dep` specialization facts when
        // `Summary::reaching_names` applies and no up-to-date `.tzg` exists yet.
        let roots = programs
            .iter()
            .zip(inputs)
            .filter(|(_, input)| package_summary::is_root(input))
            .map(|(((name, _, _), program, _), _)| (name.as_str(), program));
        if let (Some(summary), Some(capture)) = (&summary, capture)
            && let Some(reaching) = summary.reaching_names(inputs, roots)
            && !cache.read_graph(contracts).is_some_and(|bytes| {
                kg::dependency::DependencyGraph::decode(
                    &bytes,
                    cache.identity(),
                    &key,
                    &world,
                    contracts,
                )
                .is_some()
            })
        {
            capture.record = Some(Box::new(kg::dependency::Ticket {
                path: cache.graph_path(contracts),
                identity: *cache.identity(),
                key,
                root_world: world,
                contracts,
                reaching,
            }));
        }
    }
    if let (Some((first_std, std_key)), Some(cache), Ok(_)) =
        (record_std, cache.as_deref(), &checked)
    {
        let _summary_time = timings::Phase::start("std-summary-record");
        let summary = package_summary::StdSummary::build(
            &inputs[first_std..],
            programs[first_std..]
                .iter()
                .map(|((name, _, _), program, _)| (name.as_str(), program)),
        );
        let bytes = summary.encode(cache.identity(), &std_key);
        cache.write_std_summary(&std_key, &bytes);
    }
    drop(programs);
    checked.map(|mut module| {
        module.warnings.extend(skipped);
        module
    })
}

/// Moves every function's body AST out of `programs` into a flat declaration list, leaving a
/// zero-allocation `Unit` placeholder with the original `body.span` in `programs` so downstream
/// metadata passes (`Summary::build`, `StdSummary::build`, `kg_capture`) remain intact (PB39).
fn take_function_declarations(programs: &mut [ParsedInput]) -> Vec<(String, syntax::FunctionDecl)> {
    let total: usize = programs
        .iter()
        .map(|(_, program, _)| program.functions.len())
        .sum();
    let mut out = Vec::with_capacity(total);
    for ((name, _, _), program, _) in programs.iter_mut() {
        for function in &mut program.functions {
            let body_span = function.body.span;
            let body = std::mem::replace(
                &mut function.body,
                syntax::Expr {
                    kind: syntax::ExprKind::Unit,
                    span: body_span,
                    depth: 0,
                },
            );
            let mut decl = function.clone();
            decl.body = body;
            out.push((name.clone(), decl));
        }
    }
    out
}

/// The modules that the checker reads, from the parsed programs of `inputs`.
fn module_inputs<'a>(
    programs: &'a [ParsedInput],
    inputs: &'a [SourceInput<'a>],
) -> Vec<ModuleInput<'a>> {
    programs
        .iter()
        .zip(inputs)
        .map(
            |(((name, namespace, entry), program, _), input)| ModuleInput {
                name,
                program,
                origin: input.origin,
                namespace,
                entry: *entry,
                edition: input.edition,
                package: input.package,
                scope: input.scope,
                orphan_as_dependency: input.orphan_as_dependency,
            },
        )
        .collect()
}

/// What the frontend cache records of the parsed programs of `inputs`.
fn module_records<'a>(
    programs: &'a [ParsedInput],
    inputs: &'a [SourceInput<'a>],
) -> Vec<frontend_cache::ModuleRecord<'a>> {
    programs
        .iter()
        .zip(inputs)
        .filter_map(|(((name, namespace, entry), program, hashes), input)| {
            let (source, interface) = (*hashes)?;
            Some(frontend_cache::ModuleRecord {
                name,
                path: input.path,
                origin: input.origin,
                kind: program.source_kind,
                namespace,
                entry: *entry,
                source,
                interface,
            })
        })
        .collect()
}

/// Where the embedded standard library starts in `inputs`, when the sources after the user's are
/// exactly embedded std sources: the checker then takes them from its checked template (PB11).
fn embedded_std_start(inputs: &[SourceInput<'_>]) -> Option<usize> {
    let start = inputs
        .iter()
        .position(|input| input.origin == ModuleOrigin::Std)?;
    (inputs[..start]
        .iter()
        .all(|input| input.origin == ModuleOrigin::User)
        && inputs[start..].iter().all(|input| {
            input.origin == ModuleOrigin::Std
                && input.edition == syntax::Edition::LATEST
                && input.namespace.is_empty()
                && input.package.is_none()
                && stdlib::is_embedded_source(input.path, input.text)
        }))
    .then_some(start)
}

/// What the analysis without the functions that a summary leaves out came to.
enum Reduced {
    /// It stands for the full analysis.
    Passed(Box<check::CheckedModule>),
    /// It failed with the errors of the full analysis (`Summary::accept_errors`, PB27 Phase 4).
    Errors(Box<DiagnosticSet>),
    /// The summary is the one of these sources, and it leaves nothing out of them, or nothing
    /// that this kind of analysis can leave out: the whole program is analyzed, and nothing is
    /// recorded.
    NoPlan,
    /// The whole program must be analyzed, and a full analysis that passes records a summary.
    Failed,
}

/// The phase `summary-plan`, from its start until it is dropped.
struct PlanTime(Option<std::time::Instant>);

impl Drop for PlanTime {
    fn drop(&mut self) {
        timings::finish("summary-plan", self.0);
    }
}

/// What `summary` lets an analysis of `inputs` leave out, given the programs and the interface
/// hashes of the sources of the root package (`None` for other sources), and, for an analysis
/// that writes the knowledge graph (`graph`), the rows that the project recorded for the
/// dependency sources (PB27). `Err` with what the caller does instead: the summary is not the
/// one of these root interfaces, a full analysis would be at a limit, nothing is left out, the
/// rows of the dependency sources could follow the bodies of the root (`NoPlan` for these
/// interfaces), or the graph has no recorded rows that stand for these sources.
#[allow(clippy::too_many_arguments)]
fn plan_reduced<'p>(
    inputs: &[SourceInput<'_>],
    roots: impl IntoIterator<Item = (&'p str, &'p syntax::Program)>,
    interfaces: impl IntoIterator<Item = Option<[u8; 32]>>,
    cache: &frontend_cache::FrontendCache,
    key: &[u8; 32],
    summary: &package_summary::Summary,
    graph: bool,
    contracts: check::contracts::ContractMode,
) -> Result<
    (
        package_summary::Plan,
        Option<Box<kg::dependency::DependencyGraph>>,
    ),
    Reduced,
> {
    let world = package_summary::root_world(inputs, interfaces)
        .filter(|world| summary.matches_root(world))
        .ok_or(Reduced::Failed)?;
    if summary.at_a_limit() {
        return Err(Reduced::Failed);
    }
    let plan = summary.plan(inputs, roots).ok_or(Reduced::NoPlan)?;
    if plan.removed.iter().flatten().all(Vec::is_empty) {
        return Err(Reduced::NoPlan);
    }
    if !graph {
        return Ok((plan, None));
    }
    let recorded = cache
        .read_graph(contracts)
        .and_then(|bytes| {
            kg::dependency::DependencyGraph::decode(
                &bytes,
                cache.identity(),
                key,
                &world,
                contracts,
            )
        })
        .ok_or(Reduced::Failed)?;
    Ok((plan, Some(Box::new(recorded))))
}

/// The sources of `inputs` parsed without the functions that `summary` lets an analysis leave
/// out (PB20), and optionally without unreachable embedded `std` functions (PB36), with what the
/// frontend cache records of them and the recorded rows of the dependency sources for the
/// knowledge graph (`plan_reduced`). The cache is not changed.
struct ReducedParse {
    programs: Vec<ParsedInput>,
    cfg_diagnostics: Vec<syntax::CfgDiagnostics>,
    lookups: Vec<frontend_cache::Lookup>,
    plan: package_summary::Plan,
    recorded: Option<Box<kg::dependency::DependencyGraph>>,
    std_elided: bool,
}

#[allow(clippy::too_many_arguments)]
fn parse_reduced(
    inputs: &[SourceInput<'_>],
    cache: &frontend_cache::FrontendCache,
    key: &[u8; 32],
    summary: &package_summary::Summary,
    std_summary: Option<(usize, &package_summary::StdSummary)>,
    graph: bool,
    contracts: check::contracts::ContractMode,
    parallelism: parallel::Parallelism,
) -> Result<ReducedParse, Reduced> {
    // The root sources first: they decide whether the summary applies and what stays.
    let roots = inputs
        .iter()
        .enumerate()
        .filter(|(_, input)| package_summary::is_root(input))
        .map(|(id, input)| {
            let (parsed, lookup, _, cfg_diag) = parse_input(id, input, Some(cache), None);
            Some((id, parsed.ok()?, lookup, cfg_diag))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(Reduced::Failed)?;
    let mut interfaces = vec![None; inputs.len()];
    for (id, (_, _, hashes), _, _) in &roots {
        interfaces[*id] = hashes.map(|(_, interface)| interface);
    }
    let (mut plan, recorded) = plan_reduced(
        inputs,
        roots
            .iter()
            .map(|(_, ((name, _, _), program, _), _, _)| (name.as_str(), program)),
        interfaces,
        cache,
        key,
        summary,
        graph,
        contracts,
    )?;
    let std_elided = std_summary.is_some_and(|(first_std, std_sum)| {
        std_sum.extend_dep_plan(&mut plan, inputs, first_std, summary)
    });
    // Every other source, as the full analysis parses them; a worker drops the functions that
    // the plan leaves out of its source, so that they are never all in memory.
    let mut parsed_roots: Vec<_> = inputs.iter().map(|_| None).collect();
    for (id, parsed, lookup, cfg_diag) in roots {
        parsed_roots[id] = Some(std::sync::Mutex::new(Some((parsed, lookup, cfg_diag))));
    }
    let mut programs = Vec::with_capacity(inputs.len());
    let mut cfg_diagnostics = Vec::with_capacity(inputs.len());
    let mut lookups = Vec::with_capacity(inputs.len());
    let (workers, claim) = parse_plan(inputs, parallelism);
    parallel::ordered_for_each(
        inputs.len(),
        workers,
        1,
        claim.as_deref(),
        |id| {
            if let Some(root) = &parsed_roots[id] {
                let taken = root.lock().ok().and_then(|mut root| root.take());
                return match taken {
                    Some((parsed, lookup, cfg_diag)) => (Some(parsed), lookup, cfg_diag),
                    None => (None, None, syntax::CfgDiagnostics::default()),
                };
            }
            let (parsed, lookup, _, cfg_diag) = parse_input(id, &inputs[id], Some(cache), None);
            let parsed = parsed
                .ok()
                .and_then(|mut parsed| match plan.removed[id].as_deref() {
                    Some(removed) => {
                        package_summary::elide(&mut parsed.1, removed).then_some(parsed)
                    }
                    None => Some(parsed),
                });
            (parsed, lookup, cfg_diag)
        },
        |_, outcome| {
            let (parsed, lookup, cfg_diag) = outcome.get();
            lookups.extend(lookup);
            match parsed {
                Some(program) => {
                    programs.push(program);
                    cfg_diagnostics.push(cfg_diag);
                    ControlFlow::Continue(())
                }
                None => ControlFlow::Break(()),
            }
        },
    );
    if programs.len() != inputs.len() {
        return Err(Reduced::Failed);
    }
    Ok(ReducedParse {
        programs,
        cfg_diagnostics,
        lookups,
        plan,
        recorded,
        std_elided,
    })
}

/// Outcome of a standalone `StdSummary`-reduced analysis (PB36).
enum StdReduced {
    Passed(Box<check::CheckedModule>),
    Errors(Box<DiagnosticSet>),
    Fallback,
}

/// Parses `inputs` while eliding unreachable embedded `std` function bodies according to `plan`,
/// checks the reduced module, and validates that the outcome stands for a full analysis (PB36).
#[allow(clippy::too_many_arguments)]
fn run_std_reduced(
    inputs: &[SourceInput<'_>],
    first_std: usize,
    cache: &mut frontend_cache::FrontendCache,
    plan: &package_summary::Plan,
    std_summary: &package_summary::StdSummary,
    mut capture: Option<&mut check::kg_capture::Capture>,
    contracts: check::contracts::ContractMode,
    parallelism: parallel::Parallelism,
) -> StdReduced {
    let mut programs = Vec::with_capacity(inputs.len());
    let mut cfg_diagnostics = Vec::with_capacity(inputs.len());
    let mut diagnostics = Diagnostics::new(0);
    let mut lookups = Vec::with_capacity(inputs.len());
    let mut elide_failed = false;
    let parse_time = timings::Phase::start("parse");
    let shared: &frontend_cache::FrontendCache = &*cache;
    let (workers, claim) = parse_plan(inputs, parallelism);
    parallel::ordered_for_each(
        inputs.len(),
        workers,
        1,
        claim.as_deref(),
        |id| {
            let (parsed, lookup, _, cfg_diag) = parse_input(id, &inputs[id], Some(shared), None);
            let parsed = match parsed {
                Ok(mut parsed) => match plan.removed[id].as_deref() {
                    Some(removed) => {
                        if package_summary::elide(&mut parsed.1, removed) {
                            Ok(Some(parsed))
                        } else {
                            Ok(None)
                        }
                    }
                    None => Ok(Some(parsed)),
                },
                Err(errors) => Err(errors),
            };
            (parsed, lookup, cfg_diag)
        },
        |_, outcome| {
            if diagnostics.is_full() || elide_failed {
                return ControlFlow::Break(());
            }
            let (parsed, lookup, cfg_diag) = outcome.get();
            lookups.extend(lookup);
            match parsed {
                Ok(Some(program)) => {
                    programs.push(program);
                    cfg_diagnostics.push(cfg_diag);
                }
                Ok(None) => {
                    elide_failed = true;
                    return ControlFlow::Break(());
                }
                Err(errors) => diagnostics.extend(errors),
            }
            ControlFlow::Continue(())
        },
    );
    drop(parse_time);
    if !diagnostics.is_empty() {
        return StdReduced::Errors(Box::new(diagnostics.finish()));
    }
    if elide_failed || programs.len() != inputs.len() {
        return StdReduced::Fallback;
    }
    package_summary::reset_counts();
    let parked = resident::parked();
    let precheck = if contracts == check::contracts::ContractMode::Off
        && programs.iter().zip(inputs).any(|((_, program, _), input)| {
            input.origin == ModuleOrigin::User
                && program
                    .functions
                    .iter()
                    .any(|function| function.contracts.iter().any(|c| !c.kind.is_static()))
        }) {
        let modules = module_inputs(&programs, inputs);
        let _precheck_scope = resident::ReducedScope::enter();
        check::check_modules_with_capture_std(
            &modules,
            None,
            None,
            parallelism,
            check::contracts::ContractMode::Check,
            None,
            None,
            Some(inputs),
            Some(&cfg_diagnostics),
        )
        .map(|_| ())
    } else {
        Ok(())
    };
    let checked = precheck.and_then(|()| {
        let owned_functions =
            (!resident::is_active()).then(|| take_function_declarations(&mut programs));
        let modules = module_inputs(&programs, inputs);
        let _plan_scope = package_summary::PlanScope::enter(plan);
        check::check_modules_with_capture_std_owned(
            &modules,
            owned_functions,
            None,
            capture.as_deref_mut(),
            parallelism,
            contracts,
            None,
            None,
            Some(inputs),
            Some(&cfg_diagnostics),
        )
    });
    let counts = package_summary::counts();
    let accepted = match checked {
        Ok(module) => std_summary
            .accept(first_std, &module.warnings, &counts)
            .then(|| StdReduced::Passed(Box::new(module))),
        Err(errors) => std_summary
            .accept_errors(first_std, &errors, &counts)
            .then(|| StdReduced::Errors(Box::new(errors))),
    };
    match accepted {
        Some(outcome) => {
            timings::finish("std-summary-reduced", timings::start());
            for lookup in lookups {
                cache.commit(lookup);
            }
            {
                let _cache_time = timings::Phase::start("cache");
                cache.finish(&module_records(&programs, inputs));
            }
            outcome
        }
        None => {
            if let Some(capture) = capture {
                *capture = check::kg_capture::Capture {
                    reduction: capture.reduction,
                    include_std: capture.include_std,
                    ..Default::default()
                };
            }
            resident::drop_parked_after(parked);
            StdReduced::Fallback
        }
    }
}

/// The analysis of `programs`, the sources of `inputs` without the functions that `summary` lets
/// it leave out (PB20). It stands for the full analysis when it passed with the warnings and
/// counts that `Summary::accept` takes, or failed with errors that `Summary::accept_errors`
/// takes (PB27). `PlanScope` keys PB11 resident snapshots by `plan` so resident processes reuse
/// reduced snapshots across monomorphic body edits (PB29 Phase 4).
#[allow(clippy::too_many_arguments)]
fn judge_reduced(
    inputs: &[SourceInput<'_>],
    programs: &mut [ParsedInput],
    cfg_diagnostics: &[syntax::CfgDiagnostics],
    plan: &package_summary::Plan,
    summary: &package_summary::Summary,
    mut capture: Option<&mut check::kg_capture::Capture>,
    recorded: Option<Box<kg::dependency::DependencyGraph>>,
    contracts: check::contracts::ContractMode,
    reduction: AnalysisReduction,
    std_elided: bool,
    parallelism: parallel::Parallelism,
) -> Result<Reduced, Reduced> {
    package_summary::reset_counts();
    let parked = resident::parked();
    let embedded_std_from = (!std_elided).then(|| embedded_std_start(inputs)).flatten();
    let precheck = if contracts == check::contracts::ContractMode::Off
        && programs.iter().zip(inputs).any(|((_, program, _), input)| {
            input.origin == ModuleOrigin::User
                && program
                    .functions
                    .iter()
                    .any(|function| function.contracts.iter().any(|c| !c.kind.is_static()))
        }) {
        let modules = module_inputs(programs, inputs);
        let _precheck_scope = resident::ReducedScope::enter();
        check::check_modules_with_capture_std(
            &modules,
            None,
            None,
            parallelism,
            check::contracts::ContractMode::Check,
            None,
            embedded_std_from,
            Some(inputs),
            Some(cfg_diagnostics),
        )
        .map(|_| ())
    } else {
        Ok(())
    };
    let checked = precheck.and_then(|()| {
        let owned_functions =
            (!resident::is_active()).then(|| take_function_declarations(programs));
        let modules = module_inputs(programs, inputs);
        let _plan_scope = package_summary::PlanScope::enter(plan);
        check::check_modules_with_capture_std_owned(
            &modules,
            owned_functions,
            None,
            capture.as_deref_mut(),
            parallelism,
            contracts,
            None,
            embedded_std_from,
            Some(inputs),
            Some(cfg_diagnostics),
        )
    });
    let counts = package_summary::counts();
    let accepted = match checked {
        Ok(mut module) => {
            let build_flags =
                (reduction == AnalysisReduction::Build).then(|| llvm::program_build_flags(&module));
            summary
                .accept(
                    inputs,
                    std::mem::take(&mut module.warnings),
                    &counts,
                    build_flags,
                )
                .map(|warnings| {
                    module.warnings = warnings;
                    Reduced::Passed(Box::new(module))
                })
        }
        Err(errors) => summary
            .accept_errors(inputs, &errors, &counts)
            .then(|| Reduced::Errors(Box::new(errors))),
    };
    match (accepted, capture) {
        (Some(accepted), capture) => {
            if let (Reduced::Passed(_), Some(capture)) = (&accepted, capture) {
                capture.spliced = recorded;
            }
            Ok(accepted)
        }
        (None, capture) => {
            // The capture of an attempt that is not used is not the one of the full analysis.
            if let Some(capture) = capture {
                *capture = check::kg_capture::Capture {
                    reduction: capture.reduction,
                    include_std: capture.include_std,
                    ..Default::default()
                };
            }
            resident::drop_parked_after(parked);
            Err(Reduced::Failed)
        }
    }
}

/// Checks `inputs` and fills `index`, keeping only references spelled in the sources.
pub(crate) fn analyze_inputs_semantic(
    inputs: &[SourceInput<'_>],
    index: &mut check::semantic::SemanticIndex,
) -> Result<check::CheckedModule, DiagnosticSet> {
    let checked = analyze_inputs_indexed_all(inputs, Some(&mut *index));
    let texts: Vec<_> = inputs.iter().map(|input| input.text).collect();
    index.retain_spelled(&texts);
    checked
}

/// Checks source-only compatibility inputs using 2026 conventions and includes editor data.
pub fn analyze_modules_with_semantics(
    sources: &[(&str, &str)],
) -> Result<(check::CheckedModule, check::semantic::SemanticIndex), DiagnosticSet> {
    let inputs: Vec<_> = sources
        .iter()
        .map(|(path, text)| SourceInput {
            path,
            text,
            origin: ModuleOrigin::User,
            namespace: "",
            edition: syntax::Edition::E2026,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        })
        .chain(stdlib::SOURCES.iter().map(|(path, text)| SourceInput {
            path,
            text,
            origin: ModuleOrigin::Std,
            namespace: "",
            edition: syntax::Edition::LATEST,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        }))
        .collect();
    let mut index = check::semantic::SemanticIndex::default();
    let module = analyze_inputs_semantic(&inputs, &mut index)?;
    Ok((module, index))
}

pub(crate) fn module_name_from_relative(path: &std::path::Path) -> Result<String, Diagnostic> {
    use std::path::Component;
    let invalid = || {
        Diagnostic::of(
            DiagnosticKind::InvalidSourcePath,
            "source paths must be relative ASCII module segments without traversal or dots",
            Span::default(),
        )
    };
    let mut segments = Vec::new();
    let components: Vec<_> = path.components().collect();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(value) = component else {
            return Err(invalid());
        };
        let value = value.to_str().ok_or_else(invalid)?;
        let value = if index + 1 == components.len() {
            value
                .rsplit_once('.')
                .filter(|(_, extension)| syntax::SourceKind::from_extension(extension).is_some())
                .map_or(value, |(stem, _)| stem)
        } else {
            value
        };
        if value.contains('.') {
            return Err(invalid());
        }
        segments.push(value);
    }
    if segments.is_empty() {
        return Err(invalid());
    }
    Ok(segments.join("."))
}

/// The key and namespace of the user module at `path`. A declared namespace
/// (`A::B`) and the file stem form the module's full name; without a
/// declaration, the namespace is `root_namespace` followed by the directories
/// of `path`. Both stay dotted inside the compiler, which names a module by
/// its key: the full name without a leading `root_namespace`, so files
/// without a declaration keep their path names.
///
/// `instance` is the instance segment of the module's package (E30,
/// `PackageScope::instance`), which starts `path` when it is not empty: it starts the key
/// too, whatever the file declares, and is no part of the namespace, which stays the one
/// that the sources of the package write.
pub(crate) fn module_identity(
    path: &str,
    declared: Option<&syntax::Ident>,
    root_namespace: &str,
    instance: &str,
) -> Result<(String, String), Diagnostic> {
    let relative = module_name_from_relative(std::path::Path::new(path))?;
    let written = if instance.is_empty() {
        relative.as_str()
    } else {
        &relative[instance.len() + 1..]
    };
    let (directories, stem) = written.rsplit_once('.').unwrap_or(("", written));
    let Some(declared) = declared else {
        let namespace = match (root_namespace.is_empty(), directories.is_empty()) {
            (true, _) => directories.to_owned(),
            (false, true) => root_namespace.to_owned(),
            (false, false) => format!("{root_namespace}.{directories}"),
        };
        return Ok((relative.clone(), namespace));
    };
    let declared = declared.text.replace("::", ".");
    let inner = (!root_namespace.is_empty())
        .then(|| declared.strip_prefix(root_namespace))
        .flatten();
    let key = match inner {
        Some("") => stem.to_owned(),
        Some(rest) if rest.starts_with('.') => format!("{}.{stem}", &rest[1..]),
        _ => format!("{declared}.{stem}"),
    };
    if instance.is_empty() {
        Ok((key, declared))
    } else {
        Ok((format!("{instance}.{key}"), declared))
    }
}

fn read_header_path(
    text: &str,
    rest: &mut &[syntax::Token],
    keyword: &str,
) -> Option<syntax::Ident> {
    use syntax::TokenKind;
    let [first, second, tail @ ..] = *rest else {
        return None;
    };
    let (TokenKind::Ident(word), TokenKind::Ident(name)) = (&first.kind, &second.kind) else {
        return None;
    };
    if word != keyword || text[first.span.end..second.span.start].contains(['\n', '\r']) {
        return None;
    }
    let mut path = syntax::Ident {
        text: name.clone(),
        span: second.span,
        provenance: syntax::Provenance::User,
    };
    *rest = tail;
    while let [separator, segment, tail @ ..] = *rest
        && separator.kind == TokenKind::PathSep
        && let TokenKind::Ident(segment_text) = &segment.kind
    {
        path.text.push_str("::");
        path.text.push_str(segment_text);
        path.span = path.span.through(segment.span);
        *rest = tail;
    }
    Some(path)
}

/// The `namespace` path at the top of `text`, read from only its leading tokens (E33).
pub(crate) fn declared_namespace(text: &str, edition: syntax::Edition) -> Option<syntax::Ident> {
    let tokens = lexer::lex_header(text, edition, false);
    read_header_path(text, &mut tokens.as_slice(), "namespace")
}

/// The `namespace` and `using` paths at the top of `text`, read from its
/// leading tokens so that later syntax errors do not hide them. A `using` under `@cfg(...)`
/// counts when its conditions hold for `target`, as the parser and the filter of `parse_input`
/// read it (E32); one that they leave out is skipped, and the `using` lines after it still count.
pub(crate) fn declared_header(
    text: &str,
    edition: syntax::Edition,
    target: target::TargetProfile,
) -> (Option<syntax::Ident>, Vec<syntax::Ident>) {
    use syntax::TokenKind;
    let tokens = lexer::lex_header(text, edition, true);
    // Each `@cfg(...)` at the start of `rest`, read by the parser: whether all of them hold for
    // `target`, or `None` where one does not read as a condition.
    let conditions = |rest: &mut &[syntax::Token]| {
        let mut holds = true;
        while let [at, word, open, ..] = *rest
            && at.kind == TokenKind::At
            && matches!(&word.kind, TokenKind::Ident(name) if name == "cfg")
            && open.kind == TokenKind::LeftParen
        {
            let mut depth = 0usize;
            let close = rest.iter().position(|token| {
                match token.kind {
                    TokenKind::LeftParen => depth += 1,
                    TokenKind::RightParen => depth -= 1,
                    _ => {}
                }
                depth == 0 && token.kind == TokenKind::RightParen
            })?;
            let attribute = &text[at.span.start..rest[close].span.end];
            let probe = format!("{attribute}\ndef probe :: i64 = 0\n");
            let program = parser::parse_with_source(&probe, 0, edition).ok()?;
            let [condition] = program.cfg_attributes.as_slice() else {
                return None;
            };
            holds &= condition
                .predicates
                .iter()
                .all(|predicate| predicate.eval(target));
            *rest = &rest[close + 1..];
        }
        Some(holds)
    };
    let mut rest = tokens.as_slice();
    let namespace = read_header_path(text, &mut rest, "namespace");
    let mut usings = Vec::new();
    // The header ends at the first line that is no `using`, with its conditions.
    while let Some(holds) = conditions(&mut rest)
        && let Some(using) = read_header_path(text, &mut rest, "using")
    {
        if holds {
            usings.push(using);
        }
    }
    (namespace, usings)
}

#[cfg(test)]
mod tests {
    use super::parallel::{PARALLEL_STAGES, Parallelism};
    use super::*;

    /// E30: the instance segment of a package starts the keys of its modules, whatever a file
    /// declares, and stays out of their namespaces.
    #[test]
    fn module_identity_keeps_the_instance_segment_out_of_the_namespace() {
        let declared = |text: &str| syntax::Ident {
            text: text.to_owned(),
            span: Span::default(),
            provenance: syntax::Provenance::User,
        };
        let identity = |path: &str, namespace: Option<&str>, instance: &str| {
            let namespace = namespace.map(declared);
            module_identity(path, namespace.as_ref(), "", instance).unwrap()
        };
        let pair = |key: &str, namespace: &str| (key.to_owned(), namespace.to_owned());
        assert_eq!(
            identity("1_2_0_common/Acme/Common/Token.tz", None, "1_2_0_common"),
            pair("1_2_0_common.Acme.Common.Token", "Acme.Common")
        );
        assert_eq!(
            identity(
                "1_2_0_common/Acme/Common/Token.tz",
                Some("Other::Place"),
                "1_2_0_common"
            ),
            pair("1_2_0_common.Other.Place.Token", "Other.Place")
        );
        // Without an instance segment nothing changes.
        assert_eq!(
            identity("Acme/Common/Token.tz", None, ""),
            pair("Acme.Common.Token", "Acme.Common")
        );
        assert_eq!(
            identity("Acme/Common/Token.tz", Some("Other::Place"), ""),
            pair("Other.Place.Token", "Other.Place")
        );
    }

    /// Analyzes the user sources with the std modules that they reach, with at most `threads` threads.
    fn analyze_on(
        threads: usize,
        sources: &[(String, String)],
    ) -> Result<check::CheckedModule, DiagnosticSet> {
        analyze_indexed_on(threads, sources, None)
    }

    fn analyze_indexed_on(
        threads: usize,
        sources: &[(String, String)],
        index: Option<&mut check::semantic::SemanticIndex>,
    ) -> Result<check::CheckedModule, DiagnosticSet> {
        with_inputs(sources, |inputs| {
            analyze_inputs_with(inputs, index, None, Parallelism::fixed(threads))
        })
    }

    /// Runs `run` on the inputs of the user `sources` and of the std modules that they reach.
    fn with_inputs<T>(
        sources: &[(String, String)],
        run: impl FnOnce(&[SourceInput<'_>]) -> T,
    ) -> T {
        let std_sources = stdlib::sources_for(sources.iter().map(|(_, text)| text.as_str()));
        let inputs: Vec<_> = sources
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str(), ModuleOrigin::User))
            .chain(
                std_sources
                    .iter()
                    .map(|(path, text)| (*path, *text, ModuleOrigin::Std)),
            )
            .map(|(path, text, origin)| SourceInput {
                path,
                text,
                origin,
                namespace: "",
                edition: syntax::Edition::LATEST,
                package: None,
                scope: None,
                target: target::TargetProfile::host(),
                orphan_as_dependency: false,
            })
            .collect();
        run(&inputs)
    }

    /// The stages that started workers while `run` ran on this thread.
    fn parallel_stages<T>(run: impl FnOnce() -> T) -> (T, usize) {
        let before = PARALLEL_STAGES.get();
        let result = run();
        (result, PARALLEL_STAGES.get() - before)
    }

    /// A module whose functions each use a value after it moved: one E1012 per function.
    fn moved_value_module(index: usize, functions: usize) -> (String, String) {
        let mut text = format!("record Owned{index} {{ text: string, count: i64 }}\n");
        for function in 0..functions {
            text += &format!(
                "\ndef broken{function} :: i64 -> i64 = \\x ->\n    let value = Owned{index} {{ text: \"text\", count: x + {function} }}\n    let other = {{ value with count = x + 1 }}\n    value.text.length\n"
            );
        }
        (format!("Module{index}.tz"), text)
    }

    /// A module whose functions each add a number and a string: one error in each body.
    fn type_error_module(index: usize, functions: usize) -> (String, String) {
        let mut text = String::new();
        for function in 0..functions {
            text += &format!("def bad{function} :: i64 -> i64 = \\x -> x + \"{index}\"\n\n");
        }
        (format!("Module{index}.tz"), text)
    }

    /// A module whose function has a type error and, after it, a value that is used after it moved:
    /// the recovery pass reports the second error because the body is only partly typed.
    fn recovered_module(index: usize) -> (String, String) {
        (
            format!("Module{index}.tz"),
            format!(
                "record Owned{index} {{ text: string, count: i64 }}\n\ndef mixed :: i64 -> i64 = \\x ->\n    let value = Owned{index} {{ text: \"text\", count: x }}\n    let other = {{ value with count = 1 }}\n    let bad = x + \"{index}\"\n    value.text.length\n"
            ),
        )
    }

    /// A module with a syntax error, padded so that a thousand of them are enough text for the
    /// parse stage to use workers.
    fn syntax_error_module(index: usize) -> (String, String) {
        (
            format!("Module{index}.tz"),
            format!("// {}\ndef broken{index} :: = \n", "padding ".repeat(30)),
        )
    }

    /// A valid module of the size of `syntax_error_module`.
    fn padded_module(index: usize) -> (String, String) {
        (
            format!("Module{index}.tz"),
            format!(
                "// {}\ndef value{index} :: i64 = {index}\n",
                "padding ".repeat(30)
            ),
        )
    }

    /// A module whose path is not a module path (a dot in a directory): E1011 after it parsed.
    fn misplaced_module(index: usize) -> (String, String) {
        let (_, text) = padded_module(index);
        (format!("bad.directory/Module{index}.tz"), text)
    }

    /// A module whose only function does not cover the case `Blue`: E1021 when the function is finished.
    fn incomplete_match_module(index: usize) -> (String, String) {
        (
            format!("Module{index}.tz"),
            format!(
                "union Color{index} = Red | Green | Blue\n\ndef pick :: Color{index} -> i64 = \\color ->\n    match color with\n    | Red -> 1\n    | Green -> 2\n"
            ),
        )
    }

    /// A module whose functions each leave a local unused (W1001) and call a neighbour.
    fn unused_local_module(index: usize) -> (String, String) {
        let mut text = String::new();
        for function in 0..24 {
            text += &format!(
                "def f{function} :: i64 -> i64 = \\x ->\n    let unused{function} = x + {index}\n    x * {function}\n\n"
            );
        }
        (format!("Module{index}.tz"), text)
    }

    /// A module of the shapes that the synthetic build benchmark uses (benchmarks/build/generate.mjs).
    fn clean_module(index: usize) -> (String, String) {
        let mut text = String::from(
            "private record Pair { left: i64u, right: i64u }\n\nprivate union Shape =\n    | Dot of i64u\n    | Span of i64u * i64u\n    | Empty\n\nprivate def twice :: Add<'a> -> 'a = \\value -> value + value\n\nprivate def rec count :: i64u -> i64u -> i64u = \\n acc -> if n == 0 then acc else count (n - 1) (acc + n)\n",
        );
        for function in 0..20 {
            let c = index * 20 + function + 3;
            let body = match function % 10 {
                0 => format!(
                    "\n    let mut total = x\n    let mut index = 0i64u\n    while index < 8 do\n        total = total * 6364136223846793005 + index + {c}\n        index = index + 1\n    total"
                ),
                1 => format!(
                    "\n    let mut total = x\n    for i in 0 ..= 7 do\n        total = total * 31 + (i as i64u) + {c}\n    total"
                ),
                2 => format!(
                    "\n    match x % 4 with\n    | 0 -> x + {c}\n    | 1 -> x * 3\n    | 2 -> x + {}\n    | _ -> x / 2",
                    c + 4
                ),
                3 => format!(
                    "\n    let pair = Pair {{ left: x, right: x + {c} }}\n    pair.left * pair.right"
                ),
                4 => format!(
                    "\n    let shape = if x % 3 == 0 then Dot x else (if x % 3 == 1 then Span (x, x + {c}) else Empty)\n    match shape with\n    | Dot value -> value\n    | Span (left, right) -> left * right\n    | Empty -> x + {}",
                    c + 2
                ),
                5 => format!(" twice x + twice {c}i64u"),
                6 => format!(
                    "\n    let offset = x % {c}\n    let add = \\value -> value + offset\n    add (add x)"
                ),
                7 => format!(
                    "\n    let text = \"m{index}-\" + str x\n    x + (String.len text as i64u)"
                ),
                8 => format!(
                    "\n    let values = new [i64u](8, \\i -> (i as i64u) * x + {c})\n    let mut total = 0i64u\n    for value in values do\n        total = total + value\n    total"
                ),
                _ => String::from(" count (x % 16) x"),
            };
            text += &format!("private def f{function} :: i64u -> i64u = \\x ->{body}\n\n");
        }
        text += "def run :: i64u -> i64u = \\seed ->\n    let mut state = seed\n";
        for function in 0..20 {
            text += &format!("    state = f{function} state\n");
        }
        text += "    state\n";
        (format!("Module{index}.tz"), text)
    }

    #[test]
    fn ownership_errors_replay_the_diagnostic_cap_on_every_thread_count() {
        // 1,200 functions with one error each: the cap of 1,000 unique diagnostics is reached in
        // the first stage that reports ownership errors, and the first 50 sort by source.
        let sources: Vec<_> = (0..1200)
            .map(|index| moved_value_module(index, 1))
            .collect();
        let (sequential, stages) = parallel_stages(|| analyze_on(1, &sources).unwrap_err());
        assert_eq!(
            stages, 0,
            "one thread runs every stage on the calling thread"
        );
        assert_eq!(sequential.diagnostics.len(), 50);
        assert_eq!(sequential.omitted, 950);
        assert!(sequential.omitted_is_lower_bound);
        for (index, diagnostic) in sequential.diagnostics.iter().enumerate() {
            assert_eq!(diagnostic.code, "E1012", "{diagnostic:?}");
            assert_eq!(diagnostic.span.source, Some(index));
        }
        for threads in [2, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert!(
                stages > 0,
                "{threads} threads checked ownership in parallel"
            );
            assert_eq!(parallel, sequential, "{threads} threads");
        }
    }

    #[test]
    fn ownership_errors_below_the_cap_keep_every_diagnostic_in_order() {
        let sources: Vec<_> = (0..80).map(|index| moved_value_module(index, 3)).collect();
        let sequential = analyze_on(1, &sources).unwrap_err();
        assert_eq!(sequential.diagnostics.len(), 50);
        assert_eq!(sequential.omitted, 190);
        assert!(!sequential.omitted_is_lower_bound);
        let mut previous = (0, 0);
        for (index, diagnostic) in sequential.diagnostics.iter().enumerate() {
            let at = (diagnostic.span.source.unwrap(), diagnostic.span.start);
            assert_eq!(at.0, index / 3, "three errors per module, in source order");
            assert!(index == 0 || previous < at, "{previous:?} {at:?}");
            previous = at;
        }
        for threads in [2, 3, 8] {
            assert_eq!(
                analyze_on(threads, &sources).unwrap_err(),
                sequential,
                "{threads}"
            );
        }
    }

    #[test]
    fn a_clean_project_has_the_same_typed_module_on_every_thread_count() {
        let sources: Vec<_> = (0..30).map(clean_module).collect();
        let (sequential, _) = parallel_stages(|| format!("{:?}", analyze_on(1, &sources)));
        assert!(
            sequential.starts_with("Ok(CheckedModule"),
            "{}",
            &sequential[..300]
        );
        for threads in [2, 3, 8] {
            let (parallel, stages) =
                parallel_stages(|| format!("{:?}", analyze_on(threads, &sources)));
            assert!(stages > 0, "{threads} threads");
            assert!(parallel == sequential, "{threads} threads");
        }
    }

    #[test]
    fn syntax_errors_replay_the_diagnostic_cap_on_every_thread_count() {
        // 1,100 broken modules: the 1,000th unique diagnostic fills the set, so the parse of the
        // modules after it never matters, and the first 50 are those of the first modules.
        let sources: Vec<_> = (0..1100).map(syntax_error_module).collect();
        let (sequential, stages) = parallel_stages(|| analyze_on(1, &sources).unwrap_err());
        assert_eq!(stages, 0);
        assert_eq!(sequential.diagnostics.len(), 50);
        assert_eq!(sequential.omitted, 950);
        assert!(sequential.omitted_is_lower_bound);
        for (index, diagnostic) in sequential.diagnostics.iter().enumerate() {
            assert_eq!(diagnostic.span.source, Some(index), "{diagnostic:?}");
        }
        for threads in [2, 3, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert_eq!(
                stages, 1,
                "{threads} threads parse in parallel and stop there"
            );
            assert_eq!(parallel, sequential, "{threads} threads");
        }
    }

    #[test]
    fn syntax_and_path_errors_below_the_cap_keep_the_order_of_the_modules() {
        // Every third module is broken, every third has a path that is not a module path.
        let sources: Vec<_> = (0..600)
            .map(|index| match index % 3 {
                0 => syntax_error_module(index),
                1 => misplaced_module(index),
                _ => padded_module(index),
            })
            .collect();
        let (sequential, _) = parallel_stages(|| analyze_on(1, &sources).unwrap_err());
        assert_eq!(sequential.diagnostics.len(), 50);
        assert!(!sequential.omitted_is_lower_bound);
        assert_eq!(sequential.omitted, 400 - 50);
        let codes: std::collections::BTreeSet<_> = sequential
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect();
        assert!(codes.contains("E1011") && codes.len() == 2, "{codes:?}");
        for (index, diagnostic) in sequential.diagnostics.iter().enumerate() {
            // Modules 0, 1, 3, 4, 6, 7, ... report.
            assert_eq!(diagnostic.span.source, Some(3 * (index / 2) + index % 2));
        }
        for threads in [2, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert_eq!(stages, 1, "{threads} threads");
            assert_eq!(parallel, sequential, "{threads} threads");
        }
    }

    #[test]
    fn the_frontend_cache_holds_the_same_bytes_and_counts_on_every_thread_count() {
        let sources: Vec<_> = (0..30)
            .map(clean_module)
            .chain((30..180).map(padded_module))
            .collect();
        let expected = format!("{:?}", analyze_on(1, &sources));
        assert!(expected.starts_with("Ok(CheckedModule"));
        let temporary = driver::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let project = frontend_cache::ProjectKey::new(&temporary.path, "program", None).unwrap();
        let mut outcomes = Vec::new();
        for threads in [1, 2, 8] {
            let _ = std::fs::remove_dir_all(root.join("frontend"));
            let mut runs = Vec::new();
            // The first run is cold (every source is a miss), the second warm (every one a hit).
            for run in 0..2 {
                let mut cache = frontend_cache::FrontendCache::open(&root, project).unwrap();
                let (result, stages) = parallel_stages(|| {
                    with_inputs(&sources, |inputs| {
                        analyze_inputs_with(
                            inputs,
                            None,
                            Some(&mut cache),
                            Parallelism::fixed(threads),
                        )
                    })
                });
                // Parse, bodies, finish and the two ownership stages, or none on one thread.
                assert!(
                    if threads == 1 {
                        stages == 0
                    } else {
                        stages >= 4
                    },
                    "{threads} threads, run {run}: {stages} stages"
                );
                assert_eq!(
                    format!("{result:?}"),
                    expected,
                    "{threads} threads, run {run}"
                );
                let mut files: Vec<_> = std::fs::read_dir(root.join("frontend"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .map(|path| {
                        (
                            path.file_name().unwrap().to_owned(),
                            std::fs::read(path).unwrap(),
                        )
                    })
                    .collect();
                files.sort();
                assert_eq!(files.len(), 2, "a pack and a manifest");
                runs.push((format!("{:?}", cache.stats), files));
            }
            outcomes.push(runs);
        }
        let inputs = with_inputs(&sources, |inputs| inputs.len());
        assert_eq!(
            outcomes[0][0].0,
            format!("FrontendStats {{ hits: 0, misses: {inputs}, rejected: 0 }}")
        );
        assert_eq!(
            outcomes[0][1].0,
            format!("FrontendStats {{ hits: {inputs}, misses: 0, rejected: 0 }}")
        );
        for threads in 1..outcomes.len() {
            assert!(outcomes[threads] == outcomes[0], "threads index {threads}");
        }
    }

    #[test]
    fn parse_plan_follows_the_amount_of_text() {
        // The plan of eight threads, and of one, for sources of the given lengths.
        let plan = |lengths: &[usize]| {
            let texts: Vec<String> = lengths.iter().map(|&length| "x".repeat(length)).collect();
            let inputs: Vec<_> = texts
                .iter()
                .map(|text| SourceInput {
                    path: "Module.tz",
                    text,
                    origin: ModuleOrigin::User,
                    namespace: "",
                    edition: syntax::Edition::LATEST,
                    package: None,
                    scope: None,
                    target: target::TargetProfile::host(),
                    orphan_as_dependency: false,
                })
                .collect();
            (
                parse_plan(&inputs, Parallelism::fixed(8)),
                parse_plan(&inputs, Parallelism::SEQUENTIAL),
            )
        };
        // One large source cannot be shared; a few small ones are not worth a thread.
        let (eight, _) = plan(&[4 << 20]);
        assert_eq!(eight, (0, None));
        let (eight, _) = plan(&[100, 100, 100]);
        assert_eq!(eight, (0, None));
        // 100 KiB in 100 sources: one worker per 32 KiB, in the order of the sources.
        let (eight, one) = plan(&[1024; 100]);
        assert_eq!(eight, (3, Some((0..100).collect())));
        assert_eq!(one, (1, None));
        // The largest source is taken first, equal ones in the order of the sources; a worker
        // takes at least two sources.
        let kib = [10, 40, 10, 60, 40, 10, 40, 10, 60, 40].map(|kib| kib << 10);
        let (eight, _) = plan(&kib);
        assert_eq!(eight, (5, Some(vec![3, 8, 1, 4, 6, 9, 0, 2, 5, 7])));
        // Never more workers than threads.
        let (eight, _) = plan(&[1 << 20; 64]);
        assert_eq!(eight.0, 8);
    }

    #[test]
    fn body_errors_replay_the_diagnostic_cap_on_every_thread_count() {
        // 1,600 errors in 400 modules: the cap of 1,000 is reached while the bodies are checked, in
        // the middle of the stage, and a later body never adds to the diagnostics.
        let sources: Vec<_> = (0..400).map(|index| type_error_module(index, 4)).collect();
        let sequential = analyze_on(1, &sources).unwrap_err();
        assert_eq!(sequential.diagnostics.len(), 50);
        assert_eq!(sequential.omitted, 950);
        assert!(sequential.omitted_is_lower_bound);
        let code = sequential.diagnostics[0].code;
        assert!(
            sequential
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code == code)
        );
        for threads in [2, 3, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert!(stages > 0, "{threads} threads");
            assert_eq!(parallel, sequential, "{threads} threads");
        }
    }

    #[test]
    fn body_errors_below_the_cap_and_the_recovery_pass_do_not_depend_on_the_thread_count() {
        let mut sources: Vec<_> = (0..120).map(|index| type_error_module(index, 3)).collect();
        sources.extend((120..400).map(recovered_module));
        let sequential = analyze_on(1, &sources).unwrap_err();
        assert!(!sequential.omitted_is_lower_bound, "{}", sequential.omitted);
        assert_eq!(sequential.diagnostics.len(), 50);
        assert!(sequential.omitted > 0);
        for threads in [2, 3, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert!(stages > 0, "{threads} threads");
            assert_eq!(parallel, sequential, "{threads} threads");
        }
        // Only the recovered modules: every error of the recovery pass is reported, in module order.
        let recovered: Vec<_> = (0..300).map(recovered_module).collect();
        let sequential = analyze_on(1, &recovered).unwrap_err();
        for threads in [2, 8] {
            assert_eq!(analyze_on(threads, &recovered).unwrap_err(), sequential);
        }
    }

    #[test]
    fn finish_errors_replay_the_diagnostic_cap_on_every_thread_count() {
        // The match of each module fails when its function is finished, after every body checked:
        // 1,100 errors reach the cap of 1,000 in function order.
        let sources: Vec<_> = (0..1100).map(incomplete_match_module).collect();
        let sequential = analyze_on(1, &sources).unwrap_err();
        assert_eq!(sequential.diagnostics.len(), 50);
        assert_eq!(sequential.omitted, 950);
        assert!(sequential.omitted_is_lower_bound);
        for (index, diagnostic) in sequential.diagnostics.iter().enumerate() {
            assert_eq!(diagnostic.code, "E1021", "{diagnostic:?}");
            assert_eq!(diagnostic.span.source, Some(index));
        }
        for threads in [2, 8] {
            let (parallel, stages) = parallel_stages(|| analyze_on(threads, &sources).unwrap_err());
            assert!(stages > 0, "{threads} threads");
            assert_eq!(parallel, sequential, "{threads} threads");
        }
    }

    #[test]
    fn warnings_and_the_semantic_index_do_not_depend_on_the_thread_count() {
        let sources: Vec<_> = (0..30).map(unused_local_module).collect();
        let mut sequential_index = check::semantic::SemanticIndex::default();
        let sequential = analyze_indexed_on(1, &sources, Some(&mut sequential_index)).unwrap();
        assert!(
            sequential.warnings.len() >= 30 * 24,
            "{}",
            sequential.warnings.len()
        );
        assert!(
            sequential
                .warnings
                .iter()
                .all(|warning| warning.code == "W1001")
        );
        let sequential = format!("{sequential:?}");
        let sequential_index = format!("{sequential_index:?}");
        for threads in [2, 3, 8] {
            let mut index = check::semantic::SemanticIndex::default();
            let (parallel, stages) = parallel_stages(|| {
                analyze_indexed_on(threads, &sources, Some(&mut index)).unwrap()
            });
            assert!(stages >= 4, "{threads} threads: {stages} parallel stages");
            assert!(format!("{parallel:?}") == sequential, "{threads} threads");
            assert!(
                format!("{index:?}") == sequential_index,
                "{threads} threads"
            );
        }
    }

    /// PB08 O5: the language server analyzes with up to 8 threads; its module, index and costly
    /// sites (from the call facts of the check) are those of one thread.
    #[test]
    fn the_editor_analysis_does_not_depend_on_the_thread_count() {
        let sources: Vec<_> = (0..30)
            .map(|index| {
                let mut text = String::new();
                for function in 0..12 {
                    text += &format!(
                        "def f{function} :: i64 -> i64 = \\x ->\n    let unused{function} = x + {index}\n    let kept = [x, {function}]\n    let copy = kept\n    Array.len (ref kept) + Array.len (ref copy)\n\n"
                    );
                }
                (format!("Module{index}.tz"), text)
            })
            .collect();
        let analyze = |threads| {
            with_inputs(&sources, |inputs| {
                let mut index = check::semantic::SemanticIndex::default();
                let module =
                    analyze_inputs_for_editor(inputs, &mut index, Parallelism::fixed(threads))
                        .unwrap();
                let sites = module.costly_sites();
                (
                    format!("{:?}", module.module()),
                    format!("{index:?}"),
                    sites,
                )
            })
        };
        let sequential = analyze(1);
        assert_eq!(sequential.2.len(), 30 * 12);
        for threads in [2, 8] {
            let (parallel, stages) = parallel_stages(|| analyze(threads));
            assert!(stages >= 4, "{threads} threads: {stages} parallel stages");
            assert!(parallel == sequential, "{threads} threads");
        }
    }

    /// PB08 O6: the language server's analysis loads only the opt-in std modules that the sources
    /// name, and its diagnostics (with their candidates, help and fixes) are those of the same
    /// analysis with every std module, as the language server's were before: misspelt names of
    /// every opt-in module, every identifier of the opt-in sources as an unknown value (which the
    /// public functions, constants and cases match by their last part), and unknown functions of
    /// reserved modules without a source. The same probes are also types (in a signature, and the
    /// capitalized ones in a record literal and a record pattern), whose candidates include the
    /// opt-in types that a user module names bare (`Tensor`, `WaitGroup`), and case patterns.
    /// The misspelt names are also checked in projects whose user modules are named like opt-in
    /// modules (`Sample::Tensor`), where the module path of a bare name may reach the user module
    /// before the std one (the first Copilot review of PR #122).
    #[test]
    fn editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module() {
        let names: std::collections::BTreeSet<&str> = stdlib::OPT_IN
            .iter()
            .flat_map(|module| module.names.iter().copied())
            .collect();
        let parses = |line: &str| parser::parse(&format!("{line}\n0\n")).is_ok();
        let mut probes: Vec<String> = Vec::new();
        for module in stdlib::OPT_IN {
            let name = module.module;
            let last = if name.ends_with('x') { 'q' } else { 'x' };
            probes.push(format!("{}{last}", &name[..name.len() - 1]));
        }
        let misspelt = probes.clone();
        let mut words = std::collections::BTreeSet::new();
        for (path, text) in stdlib::SOURCES {
            if !stdlib::module_name(path).is_some_and(stdlib::is_opt_in) {
                continue;
            }
            let (tokens, _) = lexer::lex_all(text, syntax::Edition::LATEST);
            for token in tokens {
                if let syntax::TokenKind::Ident(word) = token.kind
                    && !names.contains(word.as_str())
                {
                    words.insert(word);
                }
            }
        }
        probes.extend(words);
        probes.extend(["Rc.parse", "Int.Null", "Routine.init"].map(str::to_owned));
        let probes: Vec<String> = probes
            .into_iter()
            .filter(|probe| parses(&format!("let probe = {probe}")))
            .collect();
        assert!(probes.len() > 1000, "{}", probes.len());
        // Each kind of position has texts of its own, so that the errors of one stage of the check
        // do not hide those of another: a value (`value_pool`, `function_pool`), a type in a
        // signature, a record literal and a record pattern (`type_pool`), and a case pattern
        // (`pattern_pool`). Types and cases are capitalized; a lowercase word before `{` would be
        // a computation expression.
        type Line = fn(usize, &str) -> String;
        let kinds: [(Line, bool); 5] = [
            (
                |index, probe| format!("def probe{index} :: i64 = {probe}\n"),
                false,
            ),
            (
                |index, probe| format!("def probe{index} :: ref {probe} -> i64 = \\_x -> 0\n"),
                false,
            ),
            (
                |index, probe| {
                    format!(
                        "def probe{index} :: own i64 -> i64 = \\_v -> {{ let _r = {probe} {{ count: 1 }}; 0 }}\n"
                    )
                },
                true,
            ),
            (
                |index, probe| {
                    format!(
                        "def probe{index} :: own i64 -> i64 = \\v -> match v with\n    | {probe} {{ count = c }} -> c\n"
                    )
                },
                true,
            ),
            (
                |index, probe| {
                    format!(
                        "def probe{index} :: own Maybe<i64> -> i64 = \\v -> match v with\n    | {probe} _ -> 0\n    | _ -> 1\n"
                    )
                },
                true,
            ),
        ];
        // The probe lines of each kind of position, in texts of at most 40 lines (a text reports at
        // most 50 errors).
        let chunks = |probes: &[String], kind: usize| -> Vec<String> {
            let (line, capitalized) = kinds[kind];
            let probes: Vec<&String> = probes
                .iter()
                .filter(|probe| {
                    (kind == 0 || parses(&line(0, probe)))
                        && (!capitalized || probe.starts_with(|c: char| c.is_ascii_uppercase()))
                })
                .collect();
            probes
                .chunks(40)
                .map(|chunk| {
                    chunk
                        .iter()
                        .enumerate()
                        .map(|(index, probe)| line(index, probe))
                        .collect::<String>()
                        + "0\n"
                })
                .collect()
        };
        // Each text is a project: its user sources, `Main.tz` first.
        let mut texts: Vec<(usize, Vec<(String, String)>)> = Vec::new();
        for kind in 0..kinds.len() {
            let chunks = chunks(&probes, kind);
            assert!(chunks.len() > 5, "{kind}: {}", chunks.len());
            texts.extend(
                chunks
                    .into_iter()
                    .map(|text| (kind, vec![("Main.tz".to_owned(), text)])),
            );
        }
        let base = texts.len();
        // Shadowing (the first Copilot review of PR #122): user modules in the namespace `Sample`
        // named like opt-in modules, which declare a value only, a type named after the module
        // only, both, or neither (only a module that does not write its name leaves the std module
        // unloaded: a value only, or neither), and a namespace `Sample::Gen`. The module path of a
        // bare name (`type_choice`) reaches `Sample::Tensor` from the namespace `Sample`, from the
        // enclosed `Sample::Inner` and through `using Sample`, and neither it nor `std::Tensor`
        // through `using Sample` and `using std` together; from `Other` and from the root without a
        // `using` it reaches the std module. A namespace `Matrix` is reserved. The positions are a
        // value, a type in a signature and a record literal: a record pattern looks its type up as
        // a record literal does, and a case pattern follows no module path.
        let mut shadowing = misspelt;
        shadowing.extend(
            [
                "Tensr",
                "Matrx",
                "Jsn",
                "Tickr",
                "Null",
                "parse",
                "Matrx.init",
                "Tensr.zeros",
            ]
            .map(str::to_owned),
        );
        let declarations = |kind: usize, module: &str| match kind {
            0 => "def shadow_value :: i64 = 1\n".to_owned(),
            1 => format!("record {module} {{ count: i64 }}\n"),
            2 => format!("record {module} {{ count: i64 }}\ndef shadow_value :: i64 = 1\n"),
            _ => String::new(),
        };
        let requesters = [
            "namespace Sample\n",
            "namespace Sample::Inner\n",
            "using Sample\n",
            "using Sample\nusing std\n",
            "namespace Other\n",
            "",
        ];
        let mut projects: Vec<(&str, Vec<(String, String)>)> = Vec::new();
        for rotation in 0..4 {
            let modules: Vec<(String, String)> = ["Tensor", "Json", "Matrix", "Ticker"]
                .iter()
                .enumerate()
                .map(|(index, module)| {
                    (
                        format!("{module}.tz"),
                        format!(
                            "namespace Sample\n{}",
                            declarations((index + rotation) % 4, module)
                        ),
                    )
                })
                .chain([(
                    "Deep.tz".to_owned(),
                    "namespace Sample::Gen\ndef deep :: i64 = 2\n".to_owned(),
                )])
                .collect();
            for requester in &requesters[..if rotation == 0 { 6 } else { 3 }] {
                projects.push((requester, modules.clone()));
            }
        }
        projects.push((
            "",
            vec![(
                "Shadow.tz".to_owned(),
                "namespace Matrix\ndef shadow_value :: i64 = 1\n".to_owned(),
            )],
        ));
        for (requester, modules) in &projects {
            for kind in 0..3 {
                for text in chunks(&shadowing, kind) {
                    let main = ("Main.tz".to_owned(), format!("{requester}{text}"));
                    texts.push((
                        kind,
                        std::iter::once(main)
                            .chain(modules.iter().cloned())
                            .collect(),
                    ));
                }
            }
        }
        let analyze = |users: &[(String, String)], std: &[(&'static str, &'static str)]| {
            let inputs: Vec<_> = users
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str(), ModuleOrigin::User))
                .chain(
                    std.iter()
                        .map(|(path, text)| (*path, *text, ModuleOrigin::Std)),
                )
                .map(|(path, text, origin)| SourceInput {
                    path,
                    text,
                    origin,
                    namespace: "",
                    edition: syntax::Edition::LATEST,
                    package: None,
                    scope: None,
                    target: target::TargetProfile::host(),
                    orphan_as_dependency: false,
                })
                .collect();
            let mut index = check::semantic::SemanticIndex::default();
            match analyze_inputs_for_editor(&inputs, &mut index, Parallelism::fixed(1)) {
                Ok(mut module) => module.take_warnings(),
                Err(errors) => errors.diagnostics,
            }
        };
        // Diagnostics, those with candidates, and those whose candidates hold an opt-in type, of
        // the texts without and with shadowing; and whether the `Tensor` type is a candidate of
        // the misspelt `Tensox` in a signature, by requester, with `Sample::Tensor` a value only.
        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get().clamp(2, 8))
            .min(texts.len().max(1));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let evaluated: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let next = &next;
                    let texts = &texts;
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let mut local = Vec::new();
                            loop {
                                let number =
                                    next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if number >= texts.len() {
                                    break;
                                }
                                let (_, users) = &texts[number];
                                let named = stdlib::sources_for(
                                    users.iter().map(|(_, text)| text.as_str()),
                                );
                                assert!(
                                    named.len() < stdlib::SOURCES.len(),
                                    "the probes load every std module"
                                );
                                local.push((
                                    number,
                                    analyze(users, &named),
                                    analyze(users, stdlib::SOURCES),
                                ));
                            }
                            local
                        })
                        .expect("spawn editor diagnostic worker")
                })
                .collect();
            let mut merged: Vec<_> = handles
                .into_iter()
                .flat_map(|handle| handle.join().expect("editor diagnostic worker panicked"))
                .collect();
            merged.sort_by_key(|(number, _, _)| *number);
            merged
        });

        let mut compared = [(0, 0, 0); 2];
        let mut tensor = std::collections::BTreeMap::new();
        for (number, with_named, with_all) in evaluated {
            let (kind, users) = &texts[number];
            let compared = &mut compared[usize::from(number >= base)];
            compared.0 += with_all.len();
            compared.1 += with_all
                .iter()
                .filter(|diagnostic| !diagnostic.detail.candidates.is_empty())
                .count();
            compared.2 += with_all
                .iter()
                .filter(|diagnostic| {
                    *kind > 0
                        && diagnostic.detail.candidates.iter().any(|candidate| {
                            candidate.signature == "type" && stdlib::is_opt_in(&candidate.name)
                        })
                })
                .count();
            if *kind == 1
                && users.iter().any(|(path, text)| {
                    path == "Tensor.tz" && text == "namespace Sample\ndef shadow_value :: i64 = 1\n"
                })
            {
                let main = &users[0].1;
                let requester = &main[..main.find("def probe").expect("a probe")];
                let offered = with_all.iter().any(|diagnostic| {
                    diagnostic.message.contains("'Tensox'")
                        && diagnostic
                            .detail
                            .candidates
                            .iter()
                            .any(|candidate| candidate.name == "Tensor")
                });
                *tensor.entry(requester.to_owned()).or_insert(false) |= offered;
            }
            let sources: String = users
                .iter()
                .map(|(path, text)| format!("// {path}\n{text}"))
                .collect();
            assert_eq!(
                format!("{with_named:#?}"),
                format!("{with_all:#?}"),
                "{sources}"
            );
        }
        eprintln!(
            "{} texts ({base} without shadowing), {compared:?}",
            texts.len()
        );
        let [without, with] = compared;
        assert!(
            without.0 > 3000 && without.1 > 500 && without.2 > 60,
            "{without:?}"
        );
        assert!(with.0 > 1500 && with.1 > 1000 && with.2 > 500, "{with:?}");
        // The reference: every std module loaded, `Sample::Tensor` hides the std `Tensor` from the
        // requesters whose module path reaches it, and `using std` beside `using Sample` makes the
        // bare name reach neither.
        let expected: std::collections::BTreeMap<String, bool> = [
            ("", true),
            ("namespace Other\n", true),
            ("namespace Sample\n", false),
            ("namespace Sample::Inner\n", false),
            ("using Sample\n", false),
            ("using Sample\nusing std\n", false),
        ]
        .into_iter()
        .map(|(requester, offered)| (requester.to_owned(), offered))
        .collect();
        assert_eq!(tensor, expected);
    }

    /// Analyzes `sources` as the user modules and compares the whole result at 1, 2 and 8 threads.
    fn assert_same_on_every_thread_count(sources: &[(String, String)]) -> String {
        let sequential = format!("{:?}", analyze_on(1, sources));
        for threads in [2, 8] {
            let (parallel, stages) =
                parallel_stages(|| format!("{:?}", analyze_on(threads, sources)));
            assert!(stages > 0, "{threads} threads");
            assert!(parallel == sequential, "{threads} threads");
        }
        sequential
    }

    /// The modules that make the stages of the check run on workers.
    fn large_project() -> Vec<(String, String)> {
        (0..30).map(clean_module).collect()
    }

    #[test]
    fn limit_and_cycle_errors_do_not_depend_on_the_thread_count() {
        for (main, code) in [
            // F is specialized without end (E1017).
            (
                "def rec f :: own 'a -> unit\nfn rec f x = f [x]\nf 1\n",
                "E1017",
            ),
            ("record A { b: B }\nrecord B { a: A }\n", "E1010"),
        ] {
            let mut sources = large_project();
            sources.push(("Main.tz".to_owned(), main.to_owned()));
            let dump = assert_same_on_every_thread_count(&sources);
            assert!(dump.contains(&format!("\"{code}\"")), "{code}: {dump}");
        }
    }

    #[test]
    fn the_deepest_accepted_nesting_is_checked_the_same_on_workers() {
        // The deepest nesting that the parser accepts inside `\x -> let _ = ...`, in a function
        // that a worker of each stage checks among many others. Lists and `if` chains use more
        // stack per level, which a debug build of the tests (4 MiB threads) cannot take that deep.
        let depth = syntax::MAX_NESTING - 3;
        let shallow = 40;
        let shapes = [
            format!("{}1{}", "(".repeat(depth), ")".repeat(depth)),
            format!("{}1", "1 + ".repeat(depth)),
            format!("{}0{}", "[".repeat(shallow), "]".repeat(shallow)),
            format!("{}1", "if true then 0 else ".repeat(shallow)),
        ];
        let mut sources = large_project();
        for (index, shape) in shapes.iter().enumerate() {
            sources.push((
                format!("Deep{index}.tz"),
                format!("def deep :: i64 -> i64 = \\x ->\n    let _value = {shape}\n    x\n"),
            ));
        }
        let dump = assert_same_on_every_thread_count(&sources);
        assert!(
            dump.starts_with("Ok(CheckedModule"),
            "{}",
            &dump[..300.min(dump.len())]
        );
        // One more level is a syntax error on every thread count.
        let mut too_deep = large_project();
        too_deep.push((
            "Deep.tz".to_owned(),
            format!(
                "def deep :: i64 -> i64 = \\x ->\n    let _value = {}1{}\n    x\n",
                "(".repeat(depth + 1),
                ")".repeat(depth + 1)
            ),
        ));
        let dump = assert_same_on_every_thread_count(&too_deep);
        assert!(dump.contains("syntax nesting exceeds 128"), "{dump}");
    }

    #[test]
    fn examples_and_fixtures_analyze_identically_on_every_thread_count_1_of_2() {
        examples_and_fixtures_analyze_identically_on_every_thread_count(0, 2);
    }

    #[test]
    fn examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2() {
        examples_and_fixtures_analyze_identically_on_every_thread_count(1, 2);
    }

    /// Slice `slice` of `slices` of the examples and fixtures, the projects whose index is `slice` modulo `slices`.
    fn examples_and_fixtures_analyze_identically_on_every_thread_count(
        slice: usize,
        slices: usize,
    ) {
        // Every stage of every project runs on workers (`eager`), however small the project is.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut projects = Vec::new();
        for directory in ["examples", "tests/fixtures"] {
            for entry in std::fs::read_dir(root.join(directory)).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    projects.push(entry.path());
                }
            }
        }
        projects.sort();
        let (mut analyzed, mut accepted) = (0, 0);
        for path in projects.iter().skip(slice).step_by(slices) {
            let Ok(project) = driver::Project::load(path) else {
                continue;
            };
            let inputs = project.inputs();
            let analyze = |parallelism| {
                parallel_stages(|| {
                    format!(
                        "{:?}",
                        analyze_inputs_with(&inputs, None, None, parallelism)
                    )
                })
            };
            let (sequential, stages) = analyze(Parallelism::SEQUENTIAL);
            assert_eq!(stages, 0);
            let (parallel, stages) = analyze(Parallelism::eager(8));
            assert!(parallel == sequential, "{}", path.display());
            assert!(stages >= 4, "{}: {stages} parallel stages", path.display());
            analyzed += 1;
            accepted += usize::from(sequential.starts_with("Ok("));
        }
        // The whole corpus must have at least 90 projects that analyze and 90 that are accepted, and every project adds
        // one to each. Each slice checks its share (1/N) of these floors: together the slices imply them, and a slice
        // below its share either lost projects or was dealt fewer of the projects that load.
        assert!(
            analyzed * slices >= 90 && accepted * slices >= 90,
            "slice {} of {slices}: {analyzed} projects analyzed and {accepted} accepted, below the slice's share of the corpus floor of 90 of each (90 / {slices} = {:.1})",
            slice + 1,
            90.0 / slices as f64
        );
    }

    #[test]
    fn a_program_with_little_to_do_stays_on_the_calling_thread() {
        // One tiny module and no standard library: no stage has enough work for a second thread.
        let input = SourceInput {
            path: "Main.tz",
            text: "let x = 1\nx + 1\n",
            origin: ModuleOrigin::User,
            namespace: "",
            edition: syntax::Edition::LATEST,
            package: None,
            scope: None,
            target: target::TargetProfile::host(),
            orphan_as_dependency: false,
        };
        let (result, stages) =
            parallel_stages(|| analyze_inputs_with(&[input], None, None, Parallelism::fixed(8)));
        assert!(result.is_ok());
        assert_eq!(stages, 0);
    }

    #[test]
    fn hello_with_the_standard_library_uses_workers_for_its_declarations() {
        // The standard library's text and declarations are what make even `1 + 1` worth parallel
        // stages: its parse and the check of its functions. One thread never starts a worker.
        let sources = [("Main.tz".to_owned(), "let x = 1\nx + 1\n".to_owned())];
        let (sequential, stages) = parallel_stages(|| format!("{:?}", analyze_on(1, &sources)));
        assert_eq!(stages, 0);
        let (parallel, stages) = parallel_stages(|| format!("{:?}", analyze_on(8, &sources)));
        assert!(stages >= 2, "{stages} parallel stages");
        assert!(parallel == sequential);
    }

    #[test]
    fn editor_cached_analysis_preserves_cfg_diagnostics() {
        let target = target::TargetProfile::from_target(
            target::Target::Native,
            Some(target::Triple::X86_64LinuxGnu),
        );
        let lib =
            "def used :: i64 -> i64 = \\x -> x + 1\ndef unused :: i64 -> i64 = \\x -> x + 2\n";
        let main_ok = "\
@cfg(os = \"windows\")
record WinRect { w: i64 }
def main :: unit -> i32 = \\() -> (Lib.used 1) as i32
";
        let main_err = "\
@cfg(os = \"windows\")
record WinRect { w: i64 }
def main :: unit -> i32 = \\() -> {
    let _f: WinRect -> i64 = \\r -> 0;
    (Lib.used 1) as i32
}
";
        let sdk = package::PackageId {
            name: "sdk".to_owned(),
            root: std::path::PathBuf::from("sdk"),
        };
        let make_inputs = |main_text: &'static str| {
            vec![
                SourceInput {
                    path: "Lib.tz",
                    text: lib,
                    origin: ModuleOrigin::User,
                    namespace: "",
                    edition: syntax::Edition::LATEST,
                    package: Some(&sdk),
                    scope: None,
                    target,
                    orphan_as_dependency: false,
                },
                SourceInput {
                    path: "Main.tz",
                    text: main_text,
                    origin: ModuleOrigin::User,
                    namespace: "",
                    edition: syntax::Edition::LATEST,
                    package: None,
                    scope: None,
                    target,
                    orphan_as_dependency: false,
                },
            ]
        };
        let mut dep_cache = Vec::new();
        let mut index = check::semantic::SemanticIndex::default();
        let ok = analyze_inputs_for_editor_cached(
            &make_inputs(main_ok),
            &mut index,
            Parallelism::SEQUENTIAL,
            true,
            &mut dep_cache,
            |_, _| {},
        );
        assert!(ok.is_ok(), "{:?}", ok.err());
        assert_eq!(dep_cache.len(), 1, "expected dependency summary to warm");

        let mut index = check::semantic::SemanticIndex::default();
        let errors = analyze_inputs_for_editor_cached(
            &make_inputs(main_err),
            &mut index,
            Parallelism::SEQUENTIAL,
            true,
            &mut dep_cache,
            |_, _| {},
        )
        .err()
        .expect("expected E1004");
        let ty_err = errors
            .diagnostics
            .iter()
            .find(|d| d.code == "E1004" && d.message.contains("WinRect"))
            .unwrap_or_else(|| panic!("{errors:?}"));
        assert!(
            ty_err.help.as_deref().is_some_and(|h| h.contains(
                "'WinRect' is declared under @cfg(os = \"windows\"), which does not hold for linux-x86_64"
            )),
            "{ty_err:?}"
        );
        assert!(
            ty_err
                .related
                .iter()
                .any(|r| r.role == diagnostic::RelatedRole::DeclaredHere),
            "{ty_err:?}"
        );
    }
}
