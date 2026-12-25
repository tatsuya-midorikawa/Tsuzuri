//! A native executable built from codegen units (PB07). `llvm::split` cuts the final IR text into units; the objects
//! that the unit cache holds are read, the rest are compiled by Clang in parallel and stored, and the caller links
//! every object in the order of the units.
//!
//! The phases of `TSUZURI_TIME_PASSES` are `split` (the cut, on this thread), `units` (keys, cache reads and writes,
//! the files, on this thread's workers) and the wait for Clang as `tool.<clang>`. A worker never touches the
//! timings, so the phases are wall-clock time and do not overlap.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread;

use super::{
    Backend, BuildOptions, CODEGEN_UNITS_VARIABLE, Emit, OptLevel, Platform, Profile, Target,
    collect_message, driver_error_of, io_error, run_tool_untimed,
};
use crate::cache::{self, BuildCache, ToolIdentity};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::llvm::split::{SplitInput, SplitOptions, Unit, split_with_reachability};

/// `TSUZURI_CODEGEN_UNITS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The compiler decides: an eligible build of [`AUTO_MIN_BYTES`] of IR or more is split.
    Auto,
    /// Never: one module, as before PB07. This is the default.
    Single,
    /// Every eligible build, however small.
    Split,
}

/// What an `auto` build needs to be cut into units: the IR text of at least this many bytes. A unit costs a Clang
/// job of about 8 ms of CPU time and about as much for the declarations that it repeats, so the units spend about
/// three times the CPU time of one module, and a first build writes thousands of small files besides. On the machine
/// of the measurements (10 cores shared with other work, `docs/benchmarks.md`) the first build of 400 synthetic
/// modules (16.6 MB of IR) took 13% (without the cache) to 43% (with it) longer from units, and a rebuild after the
/// edit of one module took 31% less, so that the units pay back within two rebuilds; below that size they take more.
pub(super) const AUTO_MIN_BYTES: usize = 16_000_000;

pub(crate) fn mode() -> Result<Mode, Diagnostic> {
    mode_of(env::var_os(CODEGEN_UNITS_VARIABLE).as_deref())
}

/// The mode that a value of the variable names; unset and empty are the default, one module.
pub(super) fn mode_of(value: Option<&OsStr>) -> Result<Mode, Diagnostic> {
    match value {
        None => Ok(Mode::Single),
        Some(value) => match value.to_str() {
            Some("" | "single") => Ok(Mode::Single),
            Some("auto") => Ok(Mode::Auto),
            Some("split") => Ok(Mode::Split),
            _ => Err(driver_error_of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!(
                    "invalid {CODEGEN_UNITS_VARIABLE} value '{}'; use 'auto', 'single' or 'split'",
                    value.to_string_lossy()
                ),
            )),
        },
    }
}

/// What a build knows about itself beyond its options when it decides whether to cut its module.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Facts {
    /// `--trap-info` numbered its sites so that an edit leaves the other files' numbers alone
    /// (`llvm::TrapNumbering::Stable`); a build that asks for trap information and has no such numbering is not cut.
    pub stable_trap_sites: bool,
    /// The wasm32 build checks its stack on entry, which `emit_wasm_build` makes.
    pub stack_checks: bool,
    /// The machine has a tool that makes symbols local (`localizer`), which an object that is made of units needs.
    pub can_localize: bool,
}

/// Whether a build can be cut into units at all (the table of PB07): a native executable or relocatable object, or a
/// wasm32 module that `wasm-ld` links, at `-O0`, that Clang builds on a machine with POSIX linking (for WebAssembly,
/// any host that is not Windows), for the machine it runs on. Everything else is built from one module. A macOS
/// object with debug information is one module as well: the relocatable link keeps a debug map of the unit objects
/// and drops their DWARF.
pub(super) fn eligible(
    options: BuildOptions,
    platform: Platform,
    profile: &Profile,
    facts: Facts,
) -> bool {
    let host_target = platform.triple().is_none() && !platform.cross();
    let native_exe = host_target && (platform.unix() || platform.windows());
    let native_obj = host_target && platform.unix() && !platform.windows();
    let kind = match (options.target, options.emit) {
        (Target::Native, Emit::Executable) => native_exe,
        (Target::Native, Emit::Object) => {
            native_obj && facts.can_localize && !(platform.mach_o() && options.debug_info)
        }
        (Target::Wasm32, Emit::Wasm) => !facts.stack_checks,
        _ => false,
    };
    kind && options.optimization == OptLevel::O0
        && (options.backend == Backend::Llvm
            || (options.backend == Backend::Fast && cfg!(feature = "fast-backend")))
        && (!options.trap_info || facts.stable_trap_sites)
        && !options.trap_return
        && !options.freestanding
        && !options.wasm_threads
        && matches!(profile, Profile::None)
}

/// Default maximum module hash buckets for `--lto thin` (PB13 D2): large projects hash
/// deterministically into up to 64 module buckets.
pub(crate) const THINLTO_MODULE_BUCKETS: u64 = 64;

/// Minimum pruned LLVM IR byte size at which `-O2`/`-O3` builds without an explicit `--lto` flag
/// automatically switch from single-module compilation to parallel ThinLTO (PB43). Strictly
/// IR-size-based (never host CPU count, S2) so small programs (`hello`) avoid multi-unit startup
/// while multi-module builds parallelize across cores and populate `<cache>/units/` + `<cache>/thinlto/`.
pub(crate) const AUTO_THINLTO_MIN_BYTES: usize = 192 * 1024;

/// Deterministic IR-size adaptive `(max_module_buckets, generic_buckets)` for `--lto thin` (PB37).
/// Depends strictly on total IR byte size (never host CPU count, S2) so unit keys and artifacts
/// are bit-identical across hosts and thread settings while cutting per-unit `clang -cc1` / ThinLTO
/// overhead on small builds and preserving `<cache>/units/` cache locality across edits.
pub(crate) fn thinlto_buckets(ir_bytes: usize) -> (u64, u64) {
    if ir_bytes < 2_000_000 {
        (8, 4)
    } else if ir_bytes < 4_000_000 {
        (16, 8)
    } else {
        (THINLTO_MODULE_BUCKETS, crate::llvm::split::BUCKETS)
    }
}

/// Whether a `--lto thin` build can split into ThinLTO bitcode units (PB13, PR19).
pub(super) fn thinlto_eligible(
    options: BuildOptions,
    _platform: Platform,
    _profile: &Profile,
    facts: Facts,
) -> bool {
    let kind = match (options.target, options.emit) {
        (Target::Native, Emit::Executable) => true,
        (Target::Wasm32, Emit::Wasm) => !facts.stack_checks,
        _ => false,
    };
    kind && options.lto == super::LtoMode::Thin
        && options.optimization != OptLevel::O0
        && options.backend == Backend::Llvm
        && (!options.trap_info || facts.stable_trap_sites)
        && !options.trap_return
        && !options.freestanding
        && !options.wasm_threads
}

/// Whether `mode` cuts an eligible build whose IR text has `bytes` bytes.
pub(crate) fn wanted(mode: Mode, bytes: usize) -> bool {
    match mode {
        Mode::Single => false,
        Mode::Split => true,
        Mode::Auto => bytes >= AUTO_MIN_BYTES,
    }
}

/// Which backend compiles missed codegen units into relocatable `.o` files (PB07 / PB09 / PB12).
pub(crate) enum CompileBackend<'a> {
    Clang {
        clang: OsString,
        /// `-x ir -Wno-override-module -O0 ...`: everything but `-c` and the inputs.
        args: Vec<OsString>,
        hint: String,
        /// The identity of the Clang when the unit cache is enabled.
        identity: Option<&'a ToolIdentity>,
        /// Active PGO profile when compiling `--lto thin` units with `--profile-generate`/`--profile-use` (PR19).
        profile: Option<&'a super::profile::PreparedProfile>,
    },
    #[cfg_attr(not(feature = "fast-backend"), allow(dead_code))]
    Fast {
        platform: Platform,
        wasm_multivalue: Option<bool>,
        cache_enabled: bool,
    },
}

pub(crate) fn jobs() -> usize {
    match crate::parallel::thread_setting(env::var_os(crate::parallel::THREADS_VARIABLE).as_deref())
    {
        Ok(Some(threads)) => threads,
        _ => thread::available_parallelism().map_or(1, usize::from),
    }
}

/// Shared concurrency budget bounding simultaneous runtime Clang jobs and codegen-unit
/// workers (Clang or fast-backend translation threads) to [`jobs()`] (PB47 D2).
pub(crate) struct SlotPool {
    state: Mutex<usize>,
    ready: Condvar,
}

pub(crate) struct SlotGuard<'a> {
    pool: &'a SlotPool,
    count: usize,
}

impl SlotPool {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(capacity.max(1)),
            ready: Condvar::new(),
        }
    }

    /// Waits until at least 1 slot is free and claims 1 slot.
    pub(crate) fn acquire(&self) -> SlotGuard<'_> {
        self.acquire_up_to(1)
    }

    /// Waits until at least 1 slot is free and claims between `1` and `max.max(1)` slots.
    pub(crate) fn acquire_up_to(&self, max: usize) -> SlotGuard<'_> {
        let max = max.max(1);
        let mut available = self.state.lock().expect("job slot pool poisoned");
        while *available == 0 {
            available = self.ready.wait(available).expect("job slot pool poisoned");
        }
        let taken = (*available).min(max);
        *available -= taken;
        SlotGuard {
            pool: self,
            count: taken,
        }
    }
}

impl SlotGuard<'_> {
    pub(crate) fn count(&self) -> usize {
        self.count
    }
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        let mut available = self.pool.state.lock().expect("job slot pool poisoned");
        *available += self.count;
        if self.count > 1 {
            self.pool.ready.notify_all();
        } else {
            self.pool.ready.notify_one();
        }
    }
}

/// `work` over `items` on up to `jobs` threads; the results come back in the order of the items.
fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    parallel_with_slots(items, None, work)
}

/// Like [`parallel`], but each active invocation holds 1 permit from `slots` when provided.
fn parallel_with_slots<T: Sync, R: Send>(
    items: &[T],
    slots: Option<&SlotPool>,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = jobs().min(items.len());
    if threads <= 1 {
        return items
            .iter()
            .map(|item| {
                let _permit = slots.map(SlotPool::acquire);
                work(item)
            })
            .collect();
    }
    let next = AtomicUsize::new(0);
    let work = &work;
    let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        if next.load(Ordering::Relaxed) >= items.len() {
                            return done;
                        }
                        let permit = slots.map(SlotPool::acquire);
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= items.len() {
                            return done;
                        }
                        let result = work(&items[index]);
                        drop(permit);
                        done.push((index, result));
                    }
                })
            })
            .collect();
        for worker in workers {
            for (index, result) in worker.join().expect("a unit worker does not panic") {
                results[index] = Some(result);
            }
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("every item is done"))
        .collect()
}

fn object_name(index: usize) -> String {
    format!("u{index:05}.o")
}

/// What the unit cache says about one unit.
#[derive(Default)]
struct Lookup {
    key: Option<String>,
    /// The cached object, until it is written for the linker.
    object: Option<Vec<u8>>,
    /// The unit is in the cache and its object is written for the linker.
    hit: bool,
    /// The metadata of the entry when its time of use is to be written.
    touch: Option<serde_json::Value>,
    /// The cache holds the object of the unit: it was read from there, or this build stored it.
    kept: bool,
    message: Option<String>,
}

/// Deletes the files that a build left in `directory` on several threads: thousands of small files take seconds to
/// delete one after another on macOS. The directory itself goes with the temporary directory that holds it.
pub(crate) fn remove_files(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let paths: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    parallel(&paths, |path| {
        let _ = fs::remove_file(path);
    });
}

fn push_response_path(text: &mut String, path: &Path, windows_separators: bool) {
    text.push('"');
    for character in path.to_string_lossy().chars() {
        if windows_separators && character == '\\' {
            text.push('/');
        } else {
            if matches!(character, '\\' | '"') {
                text.push('\\');
            }
            text.push(character);
        }
    }
    text.push_str("\"\n");
}

/// Response file with paths relative to `directory` (`"units/u00000.o"`), returning `@objects.rsp`
/// for a link command invoked with `current_dir(directory)` so LLVM's `computeLTOCacheKey` sees
/// stable module identifiers across distinct staging directories (PB13 Phase 2).
pub(crate) fn relative_response_file(
    objects: &[PathBuf],
    directory: &Path,
) -> Result<OsString, Diagnostic> {
    let mut text = String::new();
    for object in objects {
        let rel = object.strip_prefix(directory).unwrap_or(object.as_path());
        push_response_path(&mut text, rel, cfg!(windows));
    }
    let path = directory.join("objects.rsp");
    fs::write(&path, text).map_err(|error| io_error("write the object list", &path, error))?;
    Ok(OsString::from("@objects.rsp"))
}

/// The response file that names the objects to link, one quoted path per line (a link of thousands of objects does not
/// fit on a command line everywhere), as the argument `@<file>`.
pub(crate) fn response_file(objects: &[PathBuf], directory: &Path) -> Result<OsString, Diagnostic> {
    let mut text = String::new();
    for object in objects {
        let resolved = cache::real_path(object).unwrap_or_else(|_| object.clone());
        push_response_path(&mut text, &resolved, cfg!(windows));
    }
    let path = directory.join("objects.rsp");
    fs::write(&path, text).map_err(|error| io_error("write the object list", &path, error))?;
    let rsp_path = cache::real_path(&path).unwrap_or(path);
    let mut argument = OsString::from("@");
    argument.push(&rsp_path);
    Ok(argument)
}

fn source_name(index: usize) -> String {
    format!("u{index:05}.ll")
}

/// Which bundle of the compile each unit belongs to: the largest units first, each to the bundle with the least text
/// so far, so that the processes end together. The order inside a bundle is the order of the units.
fn bundles(units: &[Unit], misses: &[usize], count: usize) -> Vec<Vec<usize>> {
    let count = count.min(misses.len()).max(1);
    let mut order: Vec<usize> = misses.to_vec();
    order.sort_by_key(|index| (std::cmp::Reverse(units[*index].text.len()), *index));
    let mut loads = vec![0usize; count];
    let mut bundles = vec![Vec::new(); count];
    for index in order {
        let lightest = (0..count)
            .min_by_key(|bundle| (loads[*bundle], *bundle))
            .expect("there is a bundle");
        loads[lightest] += units[index].text.len().max(1);
        bundles[lightest].push(index);
    }
    for bundle in &mut bundles {
        bundle.sort_unstable();
    }
    bundles.retain(|bundle| !bundle.is_empty());
    bundles
}

/// The objects of the units, in the order of the units, and the symbols that a relocatable object made of them makes local.
pub(crate) struct Built {
    pub objects: Vec<PathBuf>,
    pub localize: Vec<String>,
    /// The same objects where the unit cache keeps them (`<cache>/units/<key>/artifact`), when it holds every one
    /// at the end of the build: files that outlive the build, which a macOS debug map can name (PB23).
    pub cached: Option<Vec<PathBuf>>,
}

/// `program` as a child that starts in another directory finds it. A name with a directory part (`./clang`,
/// `toolchain/bin/clang`) is relative to the directory of this process, and a command that has a `current_dir` looks
/// for it there; a bare name is searched in `PATH`, which the directory of the child does not change.
pub(crate) fn anchored(program: &OsStr) -> OsString {
    let path = Path::new(program);
    if path.is_absolute() || path.components().count() < 2 {
        return program.to_owned();
    }
    match env::current_dir() {
        Ok(directory) => directory.join(path).into_os_string(),
        Err(_) => program.to_owned(),
    }
}

pub(crate) fn build_with_backend(
    text: &str,
    modules: &[&str],
    parent_directory: &Path,
    backend: CompileBackend<'_>,
    reachability: Option<&BTreeMap<String, u8>>,
    messages: &mut Vec<String>,
) -> Result<Option<Built>, Diagnostic> {
    build_with_options(
        text,
        modules,
        parent_directory,
        backend,
        None,
        reachability,
        None,
        messages,
    )
}

pub(crate) fn build_sections_with_backend(
    sections: &[&str],
    modules: &[&str],
    parent_directory: &Path,
    backend: CompileBackend<'_>,
    bucket_caps: Option<(u64, u64)>,
    slots: Option<&SlotPool>,
    messages: &mut Vec<String>,
) -> Result<Option<Built>, Diagnostic> {
    let is_fast = matches!(backend, CompileBackend::Fast { .. });
    let split_time = crate::timings::Phase::start("split");
    let units = match crate::llvm::split::split_sections(
        &crate::llvm::split::SplitSections { sections, modules },
        SplitOptions {
            mark_tail: is_fast,
            max_module_buckets: bucket_caps.map(|(m, _)| m),
            generic_buckets: bucket_caps.map(|(_, g)| g),
            promote_dominant_modules: bucket_caps.is_some(),
            literal_structs: bucket_caps.is_some(),
        },
    ) {
        Ok(units) => units,
        Err(_) => return Ok(None),
    };
    drop(split_time);
    compile_split_units(units, parent_directory, backend, slots, messages)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_with_options(
    text: &str,
    modules: &[&str],
    parent_directory: &Path,
    backend: CompileBackend<'_>,
    bucket_caps: Option<(u64, u64)>,
    reachability: Option<&BTreeMap<String, u8>>,
    slots: Option<&SlotPool>,
    messages: &mut Vec<String>,
) -> Result<Option<Built>, Diagnostic> {
    let is_fast = matches!(backend, CompileBackend::Fast { .. });
    let split_time = crate::timings::Phase::start("split");
    let had_coff_comdats = text.contains(" = comdat any\n");
    let stripped = crate::llvm::strip_coff_comdats(text);
    let split_input = SplitInput {
        ir: &stripped,
        modules,
    };
    let mut units = match split_with_reachability(
        &split_input,
        SplitOptions {
            mark_tail: is_fast,
            max_module_buckets: bucket_caps.map(|(m, _)| m),
            generic_buckets: bucket_caps.map(|(_, g)| g),
            promote_dominant_modules: bucket_caps.is_some(),
            literal_structs: bucket_caps.is_some(),
        },
        reachability,
    ) {
        Ok(units) => units,
        Err(_) => return Ok(None),
    };
    if had_coff_comdats && !is_fast {
        for unit in &mut units {
            unit.text = crate::llvm::with_coff_comdats(&unit.text);
        }
    }
    drop(split_time);
    compile_split_units(units, parent_directory, backend, slots, messages)
}

fn compile_split_units(
    units: Vec<Unit>,
    parent_directory: &Path,
    backend: CompileBackend<'_>,
    slots: Option<&SlotPool>,
    messages: &mut Vec<String>,
) -> Result<Option<Built>, Diagnostic> {
    let is_fast = matches!(backend, CompileBackend::Fast { .. });
    let directory = parent_directory.join("units");
    fs::create_dir_all(&directory)
        .map_err(|error| io_error("create the unit directory", &directory, error))?;
    let objects: Vec<PathBuf> = (0..units.len())
        .map(|index| directory.join(object_name(index)))
        .collect();

    let units_time = crate::timings::Phase::start("units");
    let clang_profile = match &backend {
        CompileBackend::Clang { profile, .. } => *profile,
        CompileBackend::Fast { .. } => None,
    };
    let prefix_opt = match &backend {
        CompileBackend::Clang {
            args,
            identity,
            profile,
            ..
        } => identity
            .and_then(|id| cache::unit_key_prefix(args, id, profile.map(|p| p.cache_field()))),
        CompileBackend::Fast {
            platform,
            wasm_multivalue,
            cache_enabled,
        } => (*cache_enabled)
            .then(|| cache::fast_unit_key_prefix(*platform, *wasm_multivalue))
            .flatten(),
    };
    let cache = prefix_opt.and_then(|prefix| {
        let root = cache::default_root()?;
        match BuildCache::open(&root).and_then(|_| BuildCache::open(&root.join("units"))) {
            Ok(unit_cache) => Some((unit_cache.for_units(), prefix)),
            Err(error) => {
                messages.push(format!("unit cache disabled: {error}"));
                None
            }
        }
    });

    // The keys and the cache reads come first and the files are written after them: on macOS the opens of a process
    // are an order of magnitude slower while its other threads create files, so reading and writing in one pass cost
    // more than compiling the units.
    let indices: Vec<usize> = (0..units.len()).collect();
    let mut lookups = parallel(&indices, |&index| {
        let Some((unit_cache, prefix)) = &cache else {
            return Lookup::default();
        };
        let key = cache::unit_key(prefix, &units[index].text, &units[index].reachability);
        match unit_cache.read(&key) {
            Ok(Some((mut artifact, due))) if artifact.files.len() == 1 => Lookup {
                object: artifact.files.remove("artifact").map(|file| file.bytes),
                touch: due,
                key: Some(key),
                ..Lookup::default()
            },
            Ok(_) => Lookup {
                key: Some(key),
                ..Lookup::default()
            },
            Err(error) => Lookup {
                key: Some(key),
                message: Some(format!("unit cache read failed; rebuilding: {error}")),
                ..Lookup::default()
            },
        }
    });
    // The objects of the hits, for the linker.
    let hits: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|index| lookups[*index].object.is_some())
        .collect();
    let restored = parallel(&hits, |&index| {
        fs::write(
            &objects[index],
            lookups[index].object.as_deref().unwrap_or_default(),
        )
    });
    for (index, result) in hits.into_iter().zip(restored) {
        let lookup = &mut lookups[index];
        lookup.object = None;
        match result {
            Ok(()) => (lookup.hit, lookup.kept) = (true, true),
            Err(error) => {
                lookup.touch = None;
                lookup.message = Some(format!("unit cache read failed; rebuilding: {error}"));
            }
        }
    }
    if let Some(message) = lookups.iter().find_map(|lookup| lookup.message.clone()) {
        messages.push(message);
    }
    let misses: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|index| !lookups[*index].hit)
        .collect();

    if !is_fast {
        // The files that Clang reads (the fast backend translates in memory without writing `.ll` files).
        let written = parallel(&misses, |&index| {
            let path = directory.join(source_name(index));
            fs::write(&path, &units[index].text).map_err(|error| (path, error))
        });
        if let Some(Err((path, error))) = written.into_iter().find(Result::is_err) {
            return Err(io_error("write a unit of LLVM IR", &path, error));
        }
    }
    drop(units_time);

    let mut compiled: Vec<(Vec<usize>, String)> = Vec::new();
    if !misses.is_empty() {
        match &backend {
            CompileBackend::Clang {
                clang, args, hint, ..
            } => {
                let bundles = bundles(&units, &misses, jobs());
                let working = cache::real_path(&directory)
                    .map_err(|error| io_error("resolve the unit directory", &directory, error))?;
                // The Clang runs in the unit directory, from where a relative path to it would not lead to it.
                let clang_cmd = anchored(clang);
                let started = crate::timings::start();
                let outcomes: Vec<Result<String, Diagnostic>> =
                    parallel_with_slots(&bundles, slots, |bundle| {
                        let mut command = Command::new(&clang_cmd);
                        command.current_dir(&working).args(args).arg("-c");
                        for index in bundle {
                            command.arg(source_name(*index));
                        }
                        run_tool_untimed(&mut command, hint)
                    });
                if started.is_some() {
                    let stem = Path::new(clang)
                        .file_stem()
                        .unwrap_or(clang.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    crate::timings::finish(&format!("tool.{stem}"), started);
                }
                for (bundle, outcome) in bundles.into_iter().zip(outcomes) {
                    let message = outcome.map_err(|error| match clang_profile {
                        Some(profile) => profile.clang_error(error),
                        None => error,
                    })?;
                    compiled.push((bundle, message));
                }
                let expects_bitcode = args.iter().any(|arg| arg == "-flto=thin");
                for (bundle, _) in &compiled {
                    for index in bundle {
                        if !objects[*index].is_file() {
                            return Err(driver_error_of(
                                DiagnosticKind::ExternalToolFailed,
                                format!(
                                    "Clang wrote no object for a unit of LLVM IR ({})",
                                    units[*index].name
                                ),
                            ));
                        }
                        if expects_bitcode {
                            super::lto::check_bitcode(&objects[*index], clang)?;
                        }
                    }
                }
            }
            CompileBackend::Fast {
                platform,
                wasm_multivalue,
                ..
            } => {
                #[cfg(not(feature = "fast-backend"))]
                {
                    let _ = (platform, wasm_multivalue);
                    return Ok(None);
                }
                #[cfg(feature = "fast-backend")]
                {
                    let started = crate::timings::start();
                    let translated: Vec<Result<Vec<u8>, Diagnostic>> =
                        parallel_with_slots(&misses, slots, |&index| {
                            crate::timings::without_timings(|| {
                                let ir_text = &units[index].text;
                                match wasm_multivalue {
                                    Some(mv) => crate::backend::compile_wasm(ir_text, 1, *mv),
                                    None => crate::backend::compile(
                                        ir_text,
                                        &crate::backend::Options {
                                            platform: *platform,
                                            threads: 1,
                                            verify: cfg!(debug_assertions),
                                        },
                                    ),
                                }
                            })
                        });
                    crate::timings::finish("backend.fast", started);
                    let mut pairs = Vec::with_capacity(misses.len());
                    for (&index, res) in misses.iter().zip(translated) {
                        let Ok(bytes) = res else {
                            // Fall back to single-module translation, which preserves exact E2002 diagnostics
                            // or handles constructs that only cross-unit splitting rejected.
                            remove_files(&directory);
                            return Ok(None);
                        };
                        pairs.push((index, bytes));
                    }
                    let units_write = crate::timings::Phase::start("units");
                    let written = parallel(&pairs, |(index, bytes)| {
                        fs::write(&objects[*index], bytes).map_err(|err| (&objects[*index], err))
                    });
                    if let Some(Err((path, err))) = written.into_iter().find(Result::is_err) {
                        return Err(io_error("write fast codegen unit object", path, err));
                    }
                    if let Some((unit_cache, _)) = &cache {
                        let stored = parallel(&pairs, |(index, bytes)| {
                            let Some(key) = &lookups[*index].key else {
                                return Ok(false);
                            };
                            let files = BTreeMap::from([(
                                "artifact".to_owned(),
                                cache::CachedFile {
                                    bytes: bytes.clone(),
                                    mode: 0o644,
                                },
                            )]);
                            unit_cache.store_files(key, &files, &[])
                        });
                        for ((index, _), result) in pairs.iter().zip(&stored) {
                            lookups[*index].kept = matches!(result, Ok(true));
                        }
                        let stored_any = stored.iter().any(|r| matches!(r, Ok(true)));
                        if let Some(Err(error)) = stored.into_iter().find(Result::is_err) {
                            messages.push(format!("unit cache write failed: {error}"));
                        }
                        if stored_any
                            && let Err(error) =
                                unit_cache.evict_if_due(cache::UNIT_EVICT_INTERVAL_MS)
                        {
                            messages.push(format!("unit cache cleanup failed: {error}"));
                        }
                    }
                    drop(units_write);
                }
            }
        }
        // Store Clang-compiled objects in cache (Fast already stored its in-memory bytes above without re-reading).
        if !compiled.is_empty() {
            let units_time = crate::timings::Phase::start("units");
            let mut stores: Vec<usize> = Vec::new();
            for (bundle, message) in &compiled {
                if message.trim().is_empty() {
                    stores.extend(bundle.iter().copied());
                }
            }
            stores.sort_unstable();
            if let Some((unit_cache, _)) = &cache {
                // As with the reads of the cache, every object is read before the first entry is written.
                let read = parallel(&stores, |&index| {
                    cache::read_files(&BTreeMap::from([(
                        "artifact".to_owned(),
                        objects[index].clone(),
                    )]))
                });
                let prepared: Vec<_> = stores.iter().copied().zip(read).collect();
                let results = parallel(&prepared, |(index, files)| {
                    let Some(key) = &lookups[*index].key else {
                        return Ok(false);
                    };
                    match files {
                        Ok(files) => unit_cache.store_files(key, files, &[]),
                        Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
                    }
                });
                for ((index, _), result) in prepared.iter().zip(&results) {
                    lookups[*index].kept = matches!(result, Ok(true));
                }
                let stored_any = results.iter().any(|result| matches!(result, Ok(true)));
                if let Some(Err(error)) = results.into_iter().find(Result::is_err) {
                    messages.push(format!("unit cache write failed: {error}"));
                }
                if stored_any
                    && let Err(error) = unit_cache.evict_if_due(cache::UNIT_EVICT_INTERVAL_MS)
                {
                    messages.push(format!("unit cache cleanup failed: {error}"));
                }
            }
            drop(units_time);
        }
    }
    // The time of use of the entries that were read, written once all the reads are done. A failure only leaves the
    // entry looking older than it is.
    if let Some((unit_cache, _)) = &cache {
        let touches: Vec<_> = lookups
            .iter()
            .filter(|lookup| lookup.hit)
            .filter_map(|lookup| Some((lookup.key.as_ref()?, lookup.touch.as_ref()?)))
            .collect();
        if !touches.is_empty() {
            let units_time = crate::timings::Phase::start("units");
            parallel(&touches, |(key, metadata)| {
                unit_cache.touch(key, (*metadata).clone())
            });
            drop(units_time);
        }
    }
    if let Some(profile) = clang_profile {
        let mut combined = String::new();
        for (_, message) in compiled {
            if !message.is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&message);
            }
        }
        collect_message(messages, profile.clang_output(combined));
    } else {
        for (_, message) in compiled {
            collect_message(messages, message);
        }
    }
    let mut localize: Vec<String> = units
        .iter()
        .flat_map(|unit| unit.localize.iter().cloned())
        .collect();
    localize.sort_unstable();
    localize.dedup();
    // The cleanup after the stores of this build runs before the time of use of the entries that were read is
    // written, so it may have taken an entry that this build read: the files are looked at once more.
    let cached = cache.as_ref().and_then(|(unit_cache, _)| {
        lookups
            .iter()
            .map(|lookup| {
                lookup
                    .kept
                    .then(|| Some(unit_cache.artifact_path(lookup.key.as_deref()?)))
                    .flatten()
                    .filter(|path| path.is_file())
            })
            .collect()
    });
    Ok(Some(Built {
        objects,
        localize,
        cached,
    }))
}

/// The program that makes global symbols local in a relocatable object: Xcode's `nmedit` on macOS, an `objcopy` (GNU
/// or LLVM) elsewhere; `None` when the machine has none, and then an object is built from one unit.
pub(super) fn localizer(platform: Platform) -> Option<OsString> {
    let candidates: Vec<OsString> = if platform.mach_o() {
        vec![super::tool("TSUZURI_NMEDIT", "nmedit")]
    } else if let Some(tool) = env::var_os("TSUZURI_OBJCOPY") {
        vec![tool]
    } else {
        vec!["llvm-objcopy".into(), "objcopy".into()]
    };
    candidates.into_iter().find(|tool| {
        Command::new(tool)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok()
    })
}

/// Makes `names` local in the relocatable object `object`. The units define what was `internal` as `hidden`, which the
/// link inside the object needs; left global, such a name would clash with the same name in another object of another
/// program that the host links with this one. Weak and other hidden symbols, which the runtime merges across objects on
/// purpose, are not touched.
pub(super) fn localize(
    tool: &OsStr,
    platform: Platform,
    names: &[String],
    object: &Path,
    directory: &Path,
    hint: &str,
    messages: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    let mut list = String::new();
    for name in names {
        // A Mach-O symbol has the underscore that the C name does not.
        if platform.mach_o() {
            list.push('_');
        }
        list.push_str(name);
        list.push('\n');
    }
    let path = directory.join("localize.txt");
    fs::write(&path, list).map_err(|error| io_error("write the symbol list", &path, error))?;
    let edited = directory.join("localized.o");
    let mut command = Command::new(tool);
    if platform.mach_o() {
        command
            .arg("-R")
            .arg(&path)
            .arg(object)
            .arg("-o")
            .arg(&edited);
    } else {
        let mut option = OsString::from("--localize-symbols=");
        option.push(&path);
        command.arg(option).arg(object).arg(&edited);
    }
    collect_message(messages, super::run_tool(&mut command, hint)?);
    fs::rename(&edited, object).map_err(|error| io_error("replace the object", object, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Cpu, Triple};

    #[test]
    fn codegen_units_mode_accepts_auto_single_split_and_rejects_others() {
        // The default is one module: unset and empty.
        assert_eq!(mode_of(None).unwrap(), Mode::Single);
        assert_eq!(mode_of(Some(OsStr::new(""))).unwrap(), Mode::Single);
        assert_eq!(mode_of(Some(OsStr::new("auto"))).unwrap(), Mode::Auto);
        assert_eq!(mode_of(Some(OsStr::new("single"))).unwrap(), Mode::Single);
        assert_eq!(mode_of(Some(OsStr::new("split"))).unwrap(), Mode::Split);
        let error = mode_of(Some(OsStr::new("x"))).unwrap_err();
        assert_eq!(error.code, "E2000");
        assert_eq!(
            error.message,
            "invalid TSUZURI_CODEGEN_UNITS value 'x'; use 'auto', 'single' or 'split'"
        );
        assert_eq!(
            mode_of(Some(OsStr::new("Single"))).unwrap_err().code,
            "E2000"
        );
    }

    #[test]
    fn remove_files_empties_a_directory_and_tolerates_a_missing_one() {
        let directory = crate::driver::TemporaryDirectory::new(&env::temp_dir()).unwrap();
        for index in 0..40 {
            fs::write(directory.path.join(format!("u{index:05}.o")), b"x").unwrap();
        }
        remove_files(&directory.path);
        assert_eq!(fs::read_dir(&directory.path).unwrap().count(), 0);
        remove_files(&directory.path.join("missing"));
        directory.close().unwrap();
    }

    #[test]
    fn auto_waits_for_enough_text() {
        assert!(!wanted(Mode::Single, usize::MAX));
        assert!(wanted(Mode::Split, 0));
        assert!(!wanted(Mode::Auto, AUTO_MIN_BYTES - 1));
        assert!(wanted(Mode::Auto, AUTO_MIN_BYTES));
    }

    #[test]
    fn thinlto_buckets_scale_deterministically_with_ir_bytes() {
        assert_eq!(thinlto_buckets(0), (8, 4));
        assert_eq!(thinlto_buckets(737_450), (8, 4));
        assert_eq!(thinlto_buckets(2_500_000), (16, 8));
        assert_eq!(thinlto_buckets(5_336_249), (64, 16));
        assert_eq!(thinlto_buckets(26_548_624), (64, 16));
    }

    #[test]
    fn split_eligible_matches_the_table() {
        use crate::llvm::Allocator;
        let base = BuildOptions {
            optimization: OptLevel::O0,
            ..BuildOptions::default()
        };
        let host = Platform::new(None);
        let ok = |options, platform: Platform, profile: &Profile| {
            eligible(options, platform, profile, Facts::default())
        };
        assert!(ok(base, host, &Profile::None));
        // Options that only change the compile or the link are no reason not to cut.
        for options in [
            BuildOptions {
                strip: true,
                ..base
            },
            BuildOptions {
                cpu: Cpu::Native,
                ..base
            },
            BuildOptions {
                cache: false,
                ..base
            },
            BuildOptions {
                allocator: Allocator::Small,
                ..base
            },
            BuildOptions {
                debug_info: true,
                ..base
            },
        ] {
            assert!(ok(options, host, &Profile::None), "{options:?}");
        }
        assert_eq!(
            ok(
                BuildOptions {
                    backend: Backend::Fast,
                    ..base
                },
                host,
                &Profile::None,
            ),
            cfg!(feature = "fast-backend"),
        );
        // Each row of the table, made false by itself.
        let ineligible = [
            (
                "-O1",
                BuildOptions {
                    optimization: OptLevel::O1,
                    ..base
                },
            ),
            (
                "-O2",
                BuildOptions {
                    optimization: OptLevel::O2,
                    ..base
                },
            ),
            (
                "-O3",
                BuildOptions {
                    optimization: OptLevel::O3,
                    ..base
                },
            ),
            (
                "-Os",
                BuildOptions {
                    optimization: OptLevel::Os,
                    ..base
                },
            ),
            (
                "--emit object without a localizer",
                BuildOptions {
                    emit: Emit::Object,
                    ..base
                },
            ),
            (
                "--emit llvm",
                BuildOptions {
                    emit: Emit::Llvm,
                    ..base
                },
            ),
            (
                "--emit shared",
                BuildOptions {
                    emit: Emit::Shared,
                    ..base
                },
            ),
            (
                "--emit bitcode",
                BuildOptions {
                    emit: Emit::Bitcode,
                    ..base
                },
            ),
            (
                "--emit header",
                BuildOptions {
                    emit: Emit::Header,
                    ..base
                },
            ),
            (
                "--trap-mode return",
                BuildOptions {
                    trap_return: true,
                    ..base
                },
            ),
            (
                "--freestanding",
                BuildOptions {
                    freestanding: true,
                    ..base
                },
            ),
        ];
        for (name, options) in ineligible {
            assert!(!ok(options, host, &Profile::None), "{name}");
        }
        // `--trap-info` is cut only when its sites have the numbering that keeps them stable.
        let traps = BuildOptions {
            trap_info: true,
            ..base
        };
        assert!(
            !ok(traps, host, &Profile::None),
            "--trap-info with dense sites"
        );
        assert!(
            eligible(
                traps,
                host,
                &Profile::None,
                Facts {
                    stable_trap_sites: true,
                    ..Facts::default()
                }
            ),
            "--trap-info with stable sites"
        );
        // A wasm32 module that wasm-ld links is cut; the builds that `emit_wasm_build` makes, wasm64, threads and a
        // module that is not linked are not.
        let wasm = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..base
        };
        assert!(ok(wasm, host, &Profile::None), "wasm32");
        // The tail-call feature only adds a flag to the compile of every unit (PM09), which the units share with the module.
        assert!(
            ok(
                BuildOptions {
                    wasm_tail_call: true,
                    ..wasm
                },
                host,
                &Profile::None
            ),
            "wasm32 with tail-call"
        );
        assert!(
            ok(
                BuildOptions {
                    wasm_simd: true,
                    ..wasm
                },
                host,
                &Profile::None
            ),
            "wasm32 with simd128"
        );
        assert!(
            !eligible(
                wasm,
                host,
                &Profile::None,
                Facts {
                    stack_checks: true,
                    ..Facts::default()
                }
            ),
            "wasm32 with stack checks"
        );
        // A native object is cut when the machine can make symbols local again, and a macOS object with debug
        // information is not.
        let object = BuildOptions {
            emit: Emit::Object,
            ..base
        };
        let localizing = Facts {
            can_localize: true,
            ..Facts::default()
        };
        assert!(
            !ok(object, host, &Profile::None),
            "object without a localizer"
        );
        assert_eq!(
            eligible(object, host, &Profile::None, localizing),
            !host.windows(),
            "object"
        );
        let debug_object = BuildOptions {
            debug_info: true,
            ..object
        };
        assert_eq!(
            eligible(debug_object, host, &Profile::None, localizing),
            !host.mach_o() && !host.windows(),
            "object with debug information"
        );
        assert!(
            !eligible(
                BuildOptions {
                    emit: Emit::Shared,
                    ..base
                },
                host,
                &Profile::None,
                localizing
            ),
            "shared library"
        );
        for (name, options) in [
            (
                "wasm32 threads",
                BuildOptions {
                    wasm_threads: true,
                    ..wasm
                },
            ),
            (
                "wasm64",
                BuildOptions {
                    target: Target::Wasm64,
                    ..wasm
                },
            ),
            (
                "wasm32 object",
                BuildOptions {
                    emit: Emit::Object,
                    ..wasm
                },
            ),
            (
                "wasm32 -O3",
                BuildOptions {
                    optimization: OptLevel::O3,
                    ..wasm
                },
            ),
        ] {
            assert!(!ok(options, host, &Profile::None), "{name}");
        }
        assert_eq!(
            ok(
                BuildOptions {
                    backend: Backend::Fast,
                    ..wasm
                },
                host,
                &Profile::None,
            ),
            cfg!(feature = "fast-backend"),
        );
        assert!(!ok(wasm, host, &Profile::Generate("profiles".into())));
        assert!(!ok(base, host, &Profile::Generate("profiles".into())));
        assert!(!ok(base, host, &Profile::Use("merged.profdata".into())));
        // A named target is built from one module, even the machine's own.
        let named = Platform::new(Triple::parse("x86_64-pc-windows-msvc"));
        assert!(!ok(base, named, &Profile::None));
        // PR19: `--lto thin` stays eligible with PGO on native executables and wasm32 modules.
        let thin_native = BuildOptions {
            optimization: OptLevel::O3,
            lto: super::super::LtoMode::Thin,
            ..BuildOptions::default()
        };
        let thin_wasm = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..thin_native
        };
        for opts in [thin_native, thin_wasm] {
            for profile in [
                Profile::None,
                Profile::Generate("profiles".into()),
                Profile::Use("merged.profdata".into()),
            ] {
                assert!(
                    thinlto_eligible(opts, host, &profile, Facts::default()),
                    "{opts:?} {profile:?}"
                );
            }
        }
    }

    #[test]
    fn bundles_balance_the_text_and_keep_unit_order() {
        let unit = |size: usize| Unit {
            name: String::new(),
            text: "x".repeat(size),
            localize: Vec::new(),
            reachability: Vec::new(),
        };
        let units = vec![unit(10), unit(100), unit(1), unit(50), unit(60), unit(5)];
        let misses = [0, 1, 2, 3, 4, 5];
        let bundles = bundles(&units, &misses, 2);
        assert_eq!(bundles.len(), 2);
        let mut all: Vec<usize> = bundles.iter().flatten().copied().collect();
        all.sort_unstable();
        assert_eq!(all, misses);
        for bundle in &bundles {
            assert!(bundle.windows(2).all(|pair| pair[0] < pair[1]));
        }
        // The same input gives the same bundles.
        assert_eq!(bundles, super::bundles(&units, &misses, 2));
        // No more bundles than units, and none empty.
        assert_eq!(super::bundles(&units, &[3], 8), [[3]]);
    }

    #[test]
    fn parallel_returns_results_in_item_order() {
        let items: Vec<usize> = (0..257).collect();
        let doubled = parallel(&items, |item| item * 2);
        assert_eq!(
            doubled,
            items.iter().map(|item| item * 2).collect::<Vec<_>>()
        );
        assert!(parallel::<usize, usize>(&[], |item| *item).is_empty());
    }

    /// The Clang of a unit runs in the unit directory, so a path to it with a directory part (`TSUZURI_CLANG=./clang`)
    /// must not be left relative to the directory of the compiler; a bare name and an absolute path are as they are.
    #[test]
    fn a_tool_path_with_a_directory_is_anchored_to_the_directory_of_the_compiler() {
        let here = env::current_dir().unwrap();
        for relative in ["./clang-rel", "toolchain/bin/clang", "../clang"] {
            let anchored = anchored(OsStr::new(relative));
            assert_eq!(anchored, here.join(relative).into_os_string(), "{relative}");
            assert!(Path::new(&anchored).is_absolute(), "{relative}");
        }
        for unchanged in ["clang", "clang-21", ""] {
            assert_eq!(anchored(OsStr::new(unchanged)), OsString::from(unchanged));
        }
        let absolute = here.join("tools").join("clang");
        assert_eq!(anchored(absolute.as_os_str()), absolute.into_os_string());
    }

    #[test]
    fn push_response_path_normalizes_separators_only_on_windows() {
        let mut win = String::new();
        push_response_path(&mut win, Path::new(r#"dir\sub"q.o"#), true);
        assert_eq!(win, "\"dir/sub\\\"q.o\"\n");

        let mut unix = String::new();
        push_response_path(&mut unix, Path::new(r#"dir\sub"q.o"#), false);
        assert_eq!(unix, "\"dir\\\\sub\\\"q.o\"\n");
    }
}
