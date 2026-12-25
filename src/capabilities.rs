//! Trust boundaries and capabilities (E15): the capabilities that each package of a compiled
//! program uses, the `[capabilities]` policy of its manifests, and the `tsuzuri audit` report.
//!
//! A program reaches the world only through the private std builtins (users cannot call them,
//! `E1022`) and through `extern` functions. A std function's capabilities are those of the
//! builtins its body names and of the std functions it names, transitively; a user function
//! uses the capabilities of the std functions and the `ffi` of the `extern` functions that its
//! body names. The analysis reads the typed program after specialization and closure lifting,
//! never the source text, and runs after type checking as its own step: it changes neither the
//! analysis nor the generated code. A policy is checked only when the root manifest declares
//! one; it limits static uses and is not a run-time sandbox.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use crate::check::{CheckedModule, FunctionRef, ModuleOrigin, TypedExprKind};
use crate::diagnostic::{Diagnostic, DiagnosticKind, RelatedRole, Span, json_string};
use crate::package::PackageId;

/// The most functions and expression nodes that the analysis reads (`E1017`).
pub const MAX_FUNCTIONS: usize = 65_536;
pub const MAX_NODES: usize = 16_777_216;
/// The most sites of one capability that `audit --json` lists; the rest are counted in `truncated`.
pub const MAX_SITES_SHOWN: usize = 100;
/// The most sites of one capability that the text report lists.
pub const MAX_SITES_TEXT: usize = 5;
/// The most std calls that a site's chain to the host keeps.
const MAX_VIA: usize = 8;

/// A capability (D-57). The order of the names is the order of the bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    Env,
    Ffi,
    Fs,
    Gpu,
    Net,
    Process,
    Random,
    Stdio,
    Time,
}

impl Capability {
    pub const ALL: [Capability; 9] = [
        Self::Env,
        Self::Ffi,
        Self::Fs,
        Self::Gpu,
        Self::Net,
        Self::Process,
        Self::Random,
        Self::Stdio,
        Self::Time,
    ];

    /// The names in order, as error messages list them.
    pub const NAMES: &'static str = "env, ffi, fs, gpu, net, process, random, stdio, time";

    pub fn name(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Ffi => "ffi",
            Self::Fs => "fs",
            Self::Gpu => "gpu",
            Self::Net => "net",
            Self::Process => "process",
            Self::Random => "random",
            Self::Stdio => "stdio",
            Self::Time => "time",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|capability| capability.name() == name)
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// A set of capabilities, bit `i` for `Capability::ALL[i]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CapabilitySet(u16);

impl CapabilitySet {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self((1 << Capability::ALL.len()) - 1);

    pub fn single(capability: Capability) -> Self {
        Self(capability.bit())
    }

    pub fn contains(self, capability: Capability) -> bool {
        self.0 & capability.bit() != 0
    }

    pub fn insert(&mut self, capability: Capability) {
        self.0 |= capability.bit();
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The capabilities of the set, in `Capability::ALL` order.
    pub fn iter(self) -> impl Iterator<Item = Capability> {
        Capability::ALL
            .into_iter()
            .filter(move |capability| self.contains(*capability))
    }

    fn names(self) -> Vec<&'static str> {
        self.iter().map(Capability::name).collect()
    }
}

/// A package of the graph, for reports. `owner` is `None` for the root package, as in
/// `Project::dependency_package`.
#[derive(Clone, Debug)]
pub struct PackageInfo {
    pub owner: Option<PackageId>,
    pub name: String,
    pub version: Option<String>,
    pub root: bool,
}

/// `parent` (`None`: the root) lets `child` use `granted`: the dependency entry's
/// `capabilities`, empty when the entry has none.
#[derive(Clone, Debug)]
pub struct Edge {
    pub parent: Option<PackageId>,
    pub child: PackageId,
    pub granted: CapabilitySet,
}

/// The capabilities that the manifests of a project allow each package.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The root manifest has `[capabilities]`, or one of its dependency entries has `capabilities`.
    pub enforced: bool,
    /// The root package first, then by name.
    pub packages: Vec<PackageInfo>,
    /// By child name, then parent name.
    pub edges: Vec<Edge>,
    /// The root is `None`. Every package has `ALL` when the policy is not enforced.
    pub effective: BTreeMap<Option<PackageId>, CapabilitySet>,
    /// Direct dependencies that the root manifest marked `trusted = true` (W27 Phase 3).
    pub trusted_dependencies: BTreeSet<PackageId>,
}

/// The first limit that leaves a capability out of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// The root's `allow` does not list it.
    RootAllow,
    /// The entry of `child` in the manifest of `parent` does not grant it.
    Edge { parent: String, child: String },
}

impl Policy {
    /// The policy of the packages that `driver::load_packages` read from the project `root`:
    /// `None` without a root manifest. Each package's effective capabilities are the
    /// intersection, over every edge into it, of its parent's and the edge's (D5).
    pub(crate) fn build(root: &Path, packages: &[crate::driver::LoadedPackage]) -> Option<Policy> {
        let root_package = packages.iter().find(|package| package.id.root == root)?;
        let manifest = &root_package.manifest;
        let enforced = manifest.capabilities.is_some()
            || manifest
                .dependencies
                .values()
                .any(|dependency| dependency.capabilities.is_some());
        let owner = |package: &crate::driver::LoadedPackage| {
            (package.id != root_package.id).then(|| package.id.clone())
        };
        let by_root: BTreeMap<&Path, &crate::driver::LoadedPackage> = packages
            .iter()
            .map(|package| (package.id.root.as_path(), package))
            .collect();
        let name_of = |owner: &Option<PackageId>| {
            owner
                .as_ref()
                .map_or(root_package.id.name.as_str(), |id| id.name.as_str())
                .to_owned()
        };
        let mut edges = Vec::new();
        for package in packages {
            for (name, child_root) in &package.dependency_roots {
                let Some(child) = by_root.get(child_root.as_path()) else {
                    continue;
                };
                let granted = package
                    .manifest
                    .dependencies
                    .get(name)
                    .and_then(|dependency| dependency.capabilities)
                    .unwrap_or(CapabilitySet::EMPTY);
                edges.push(Edge {
                    parent: owner(package),
                    child: child.id.clone(),
                    granted,
                });
            }
        }
        edges.sort_by(|left, right| {
            (&left.child.name, name_of(&left.parent), &left.child.root).cmp(&(
                &right.child.name,
                name_of(&right.parent),
                &right.child.root,
            ))
        });
        let mut effective = BTreeMap::new();
        let allow = if enforced {
            manifest
                .capabilities
                .map_or(CapabilitySet::ALL, |(allow, _)| allow)
        } else {
            CapabilitySet::ALL
        };
        effective.insert(None, allow);
        // Kahn's order: a package is settled once every parent that depends on it is.
        let mut incoming: BTreeMap<&PackageId, usize> = BTreeMap::new();
        for edge in &edges {
            *incoming.entry(&edge.child).or_default() += 1;
        }
        let mut ready = VecDeque::from([None::<PackageId>]);
        while let Some(parent) = ready.pop_front() {
            let parent_set = effective[&parent];
            for edge in edges.iter().filter(|edge| edge.parent == parent) {
                let candidate = if enforced {
                    parent_set.intersection(edge.granted)
                } else {
                    CapabilitySet::ALL
                };
                let child = Some(edge.child.clone());
                let set = effective
                    .get(&child)
                    .map_or(candidate, |set: &CapabilitySet| set.intersection(candidate));
                effective.insert(child.clone(), set);
                let left = incoming.get_mut(&edge.child).expect("counted above");
                *left -= 1;
                if *left == 0 {
                    ready.push_back(child);
                }
            }
        }
        let mut infos: Vec<PackageInfo> = packages
            .iter()
            .map(|package| PackageInfo {
                owner: owner(package),
                name: package.manifest.name.clone(),
                version: Some(package.manifest.version.clone()),
                root: package.id == root_package.id,
            })
            .collect();
        // E30: the versions of one package follow each other in version order.
        let version = |info: &PackageInfo| {
            let version = info.version.as_deref();
            version.and_then(crate::package::Version::parse)
        };
        infos.sort_by(|left, right| {
            (!left.root, &left.name, version(left), &left.owner).cmp(&(
                !right.root,
                &right.name,
                version(right),
                &right.owner,
            ))
        });
        let mut trusted_dependencies = BTreeSet::new();
        for (name, child_root) in &root_package.dependency_roots {
            if manifest
                .dependencies
                .get(name)
                .is_some_and(|dependency| dependency.trusted)
                && let Some(child) = by_root.get(child_root.as_path())
            {
                trusted_dependencies.insert(child.id.clone());
            }
        }
        Some(Policy {
            enforced,
            packages: infos,
            edges,
            effective,
            trusted_dependencies,
        })
    }

    /// The capabilities that `package` may use.
    pub fn allowed(&self, package: &Option<PackageId>) -> CapabilitySet {
        if !self.enforced {
            return CapabilitySet::ALL;
        }
        self.effective
            .get(package)
            .copied()
            .unwrap_or(CapabilitySet::EMPTY)
    }

    /// The first limit that leaves `capability` out of `package`: the root's allow, else the
    /// first edge into the package (by parent name) that does not grant it, or the limit of the
    /// first parent that does not have it.
    pub fn blocker(&self, package: &Option<PackageId>, capability: Capability) -> Option<Blocker> {
        self.blocker_within(package, capability, self.packages.len())
    }

    fn blocker_within(
        &self,
        package: &Option<PackageId>,
        capability: Capability,
        depth: usize,
    ) -> Option<Blocker> {
        if !self.allowed(&None).contains(capability) {
            return Some(Blocker::RootAllow);
        }
        let child = package.as_ref()?;
        for edge in self.edges.iter().filter(|edge| edge.child == *child) {
            if !edge.granted.contains(capability) {
                return Some(Blocker::Edge {
                    parent: self.name(&edge.parent),
                    child: child.name.clone(),
                });
            }
            if !self.allowed(&edge.parent).contains(capability) && depth > 0 {
                return self.blocker_within(&edge.parent, capability, depth - 1);
            }
        }
        None
    }

    /// The manifest name of a package; the root's for `None`.
    pub fn name(&self, package: &Option<PackageId>) -> String {
        match package {
            Some(id) => id.name.clone(),
            None => self
                .packages
                .iter()
                .find(|info| info.root)
                .map_or_else(String::new, |info| info.name.clone()),
        }
    }
}

/// A source file, by the index that `Span::source` uses (the order of `Project::sources`).
#[derive(Clone, Debug)]
pub struct SourceInfo {
    /// The module name: the file stem, such as `File` or `Main`.
    pub name: String,
    pub std: bool,
    /// The dependency package of the source; `None` for the root package and std.
    pub package: Option<PackageId>,
    /// The path from the package root, `/`-separated.
    pub path: String,
}

/// Whether a use belongs to the program or only to its tests and benchmarks (D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Program,
    Test,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Test => "test",
        }
    }
}

/// One std call on the way from a used function to the host.
#[derive(Clone, Debug)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub span: Span,
}

/// A reference in a package's own code to something that uses a capability.
#[derive(Clone, Debug)]
pub struct Site {
    pub capability: Capability,
    pub span: Span,
    /// The std function (`File.reads`), extern function or builtin that the code names.
    pub callee: String,
    /// The declared function that holds the reference (a generated helper's family root).
    pub function: String,
    pub scope: Scope,
    /// The std calls from `callee` to the function that names the host builtin (at most 8).
    pub via: Vec<Link>,
    /// The source of the capability: the builtin reference or the extern declaration.
    pub source_span: Option<Span>,
    /// The builtin that reaches the host; `None` for `ffi` and for an explicit capability.
    pub primitive: Option<&'static str>,
}

/// An extern function of the program and the references to it.
#[derive(Clone, Debug)]
pub struct ExternUse {
    pub function: usize,
    pub name: String,
    pub symbol: String,
    pub view: Option<crate::syntax::ViewDirection>,
    pub data: Option<crate::syntax::DataAccess>,
    pub package: Option<PackageId>,
    /// The name of the declaration.
    pub span: Span,
    /// `None` without `@trusted`; else the bits of its properties (`syntax::TRUSTED_PROPERTIES`).
    pub trusted: Option<u8>,
    /// W17: library from `@link("name")`, if any.
    pub link: Option<String>,
    /// M20: framework from `@link(framework = "name")`, if any.
    pub framework: Option<String>,
    /// M17: whether `@weak` is written on this declaration.
    pub weak: bool,
    /// The references from functions that are not extern, by source and start, without repeats.
    pub uses: Vec<Span>,
    /// M01, M02: an `extern class` or `extern category` (`function` is `usize::MAX`): `name` is
    /// the class or category and `symbol` the class object `OBJC_CLASS_$_<runtime name>`. `None`
    /// for an extern function.
    pub objc: Option<&'static str>,
    /// Declared where the analysis of the target did not look, and why. Its uses are unknown, so
    /// the audit takes it as used.
    pub inactive: Option<Inactive>,
}

/// Why the analysis of the target did not see an extern declaration (`ExternUse::inactive`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inactive {
    /// E31: its source is one that `[sources]` selects for another target.
    Source,
    /// E32: `@cfg` leaves it out for the target.
    Cfg,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    /// By package, source, start and capability; one per source, start, end and capability.
    pub sites: Vec<(Option<PackageId>, Site)>,
    pub externs: Vec<ExternUse>,
    /// References to `Os.__read` or `Os.__write` from a std file other than `File`, `Dir` and
    /// `Env`, whose capability the table does not know (appendix A.2; a test pins it at 0).
    pub multiplexed_outside: usize,
    /// The capabilities of each public std function of the program that has any, by declared
    /// name (`File.reads`), over all of its instances.
    pub std_functions: BTreeMap<String, CapabilitySet>,
    /// The functions that each package declares with a body, and their effect promises.
    pub declared: BTreeMap<Option<PackageId>, Declared>,
}

/// How many functions a package declares with a body (externs, tests and benchmarks aside), and
/// how many of them are `pure def` or carry each effect attribute (A19, A20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Declared {
    pub functions: usize,
    pub pure: usize,
    /// In `syntax::EffectKind::ALL` order: `no_alloc`, `no_copy`, `no_trap`, `terminates`.
    pub asserted: [usize; 4],
}

/// The capability that a reference to the builtin `name` from the std file `file` stands for.
/// `Os.__read` and `Os.__write` multiplex several operations, so their file decides.
pub fn primitive(name: &str, file: &str) -> Option<Capability> {
    use Capability::*;
    Some(match name {
        "Debug.__print_string" | "IO.__read_line" | "IO.__write" => Stdio,
        "Os.__read" => match file {
            "File" | "Dir" => Fs,
            "Env" => Env,
            _ => return None,
        },
        "Os.__write" => match file {
            "File" | "Dir" => Fs,
            _ => return None,
        },
        "Os.__open" | "Os.__handle" | "Os.__close" | "Os.__map" => Fs,
        "Os.__args" | "Os.__os_version" | "Os.__executable_path" => Env,
        "Os.__random" => Random,
        "Os.__clock"
        | "Os.__sleep"
        | "Bench.now"
        | "Time.sleep"
        | "Time.after"
        | "Time.tick"
        | "Time.after_func"
        | "Timer.__create"
        | "Ticker.__create"
        | "Timer.__reset"
        | "Ticker.__reset"
        | "Context.__with_timeout"
        | "Context.__with_deadline" => Time,
        "Os.__spawn" => Process,
        "Net.__resolve"
        | "Net.__open"
        | "Net.__accept"
        | "Net.__read"
        | "Net.__read_into"
        | "Net.__write"
        | "Net.__open_ctx"
        | "Net.__accept_ctx"
        | "Net.__read_ctx"
        | "Net.__read_into_ctx"
        | "Net.__write_ctx"
        | "Net.__write_vectored"
        | "Net.__write_vectored_ctx"
        | "Net.__open_unix"
        | "Net.__open_unix_ctx"
        | "Net.__accept_unix"
        | "Net.__accept_unix_ctx"
        | "Net.__send_file"
        | "Net.__close"
        | "Net.__option" => Net,
        "Gpu.__open" | "Gpu.__features" | "Gpu.__run" | "Gpu.__select" | "Gpu.__select_op"
        | "Gpu.__run_map2" | "Gpu.__run_reduce" | "Gpu.__run_matmul" | "Gpu.__last"
        | "Gpu.__surface" | "Gpu.__resize" | "Gpu.__present" => Gpu,
        _ => return None,
    })
}

/// The private builtins that touch only the CPU and memory (appendix A.2 and the ones added since).
pub const PRIVATE_WITHOUT_CAPABILITY: [&str; 118] = [
    "Net.__classify",
    // PR71 Phase 4: state-machine Seq box holds only caller-supplied closures, env, and state in memory.
    "Seq.__state",
    "Vec.__push_within",
    // M12: the drop of a surface releases what `Gpu.surface` (capability `gpu`) made, and nothing else.
    "Gpu.__surface_release",
    // NC11: releasing a mapping, copying element storage and lending mapped memory touch only memory.
    "Os.__unmap",
    // E27: direct buffer I/O operates only on an opaque `File.Handle`, whose creation already
    // required `fs` (`File.open`) or `stdio` (`File.stdin`/`stdout`/`stderr`).
    "Os.__read_into",
    "Os.__write_slice",
    "TensorCodec.__to_bytes",
    "TensorCodec.__of_bytes",
    "TensorIO.__mmap_slice",
    // D15: fixed-point integer scalar division helper touches only registers/stack.
    "Fixed.__scalar_div",
    // D16: rational integer scalar operator helper touches only registers/stack.
    "Rational.__scalar_op",
    "Unicode.__table_length",
    "Unicode.__table_entry",
    // D19 / PR30 / D32: internal UTF-8 constructors, validators, and single-pass decoders touch only memory.
    "Utf8String.__from_valid_slice",
    "Utf8String.__from_valid_bytes",
    "Utf8String.__validate_detail",
    "Utf8String.__borrow_valid_bytes",
    "String.__try_from_utf8_slice",
    "String.__try_from_utf8_owned",
    // D20: the ASCII integer writers write bytes directly into an exclusive byte slice in memory.
    "Bytes.__write_i64_ascii",
    "Bytes.__write_u64_ascii",
    "Bytes.__write_u64_hex_ascii",
    // D31: the numeric formatters write ASCII digits directly into memory buffers.
    "ByteWriter.__format_f64",
    "ByteWriter.__format_f64_fixed",
    "ByteWriter.__write_vec_i64",
    "ByteWriter.__write_vec_u64",
    "ByteWriter.__write_vec_hex",
    "ByteWriter.__write_vec_f64",
    "ByteWriter.__write_vec_f64_fixed",
    // D21: checksum update primitives read only the borrowed byte slice they receive.
    "Checksum.__crc32_update",
    "Checksum.__crc32c_update",
    "Checksum.__adler32_update",
    // D27 / PR40: SIMD substring search, split, and replace touch only the borrowed strings and heap memory.
    "String.__find_from",
    "String.__rfind",
    "String.__split_single",
    "String.__replace_single",
    "Array.__set",
    "Array.__sort_with",
    "Array.__sort_with_value",
    // PR12: the body of `Array.append` copies the two arrays it borrows into a new one.
    "Array.__append",
    // C13: the bulk paths of `Array.blit`, `fill` and `copy_within` touch only the arrays they get.
    "Array.__blit",
    "Array.__fill",
    "Array.__copy_within",
    "Vec.__view",
    "Vec.__set_capacity",
    "Vec.__insert",
    "Vec.__splice",
    "Vec.__extend_slice",
    "Vec.__insert_slice",
    "Vec.__as_slice",
    "Vec.__at_mut",
    // C16: the copy within a vector touches only that vector.
    "Vec.__extend_from_within",
    // C23: in-place vector mutations touch only that vector's storage.
    "Vec.__pop_mut",
    "Vec.__clear_mut",
    "Vec.__truncate_mut",
    "Vec.__reserve_mut",
    "Vec.__set_capacity_mut",
    "Vec.__push_mut",
    "Vec.__grow_one_mut",
    "Vec.__push_unchecked",
    "Vec.__at_unchecked",
    "Vec.__set_unchecked",
    "Vec.__pop_unchecked",
    "Vec.__slice_with_len",
    "Vec.__mut_slice_with_len",
    // PR38 / PR40: bulk chunk transfer and exact-capacity array promotion touch only memory.
    "Vec.__insert_at",
    "Vec.__remove_at",
    "Vec.__split_off",
    "Vec.__append",
    "Vec.__into_array",
    "Arena.__next_id",
    // C17: BumpArena allocates and reuses heap chunks in memory only.
    "BumpArena.__new",
    "BumpArena.__drop",
    "BumpArena.__reset",
    "BumpArena.__allocated_bytes",
    "BumpArena.__capacity",
    "BumpArena.__alloc_bytes",
    "BumpArena.__copy_slice",
    "BumpArena.__init_slice",
    "BumpArena.__fill_slice",
    "BumpArena.__alloc",
    "DataChannel.__close_sender",
    "DataChannel.__close_receiver",
    "Channel.__release",
    "SendOnly.__release",
    "ReceiveOnly.__release",
    "Timer.__channel",
    "Timer.__stop",
    "Timer.__free",
    "Ticker.__channel",
    "Ticker.__stop",
    "Ticker.__free",
    "WaitGroup.__drop",
    "Once.__begin",
    "Once.__end",
    "Once.__drop",
    "Cond.__drop",
    "Semaphore.__drop",
    "SyncMap.__replace",
    "Context.__background",
    "Context.__with_cancel",
    "Context.__cancel",
    "Context.__done",
    "Context.__err",
    "Context.__deadline",
    "Context.__share",
    "Context.__release",
    "Context.__after_func",
    "Context.__stop_after",
    "Context.__free_after",
    "Bench.consume",
    "Alloc.__counter",
    "Gen.__seed",
    "Domain.__run",
    "Domain.__message",
    "Anchor.__release",
    "Anchor.__detach",
];

fn multiplexed(name: &str) -> bool {
    matches!(name, "Os.__read" | "Os.__write")
}

/// The std functions whose capability comes from intent, not from their body (appendix A.3):
/// only a program that names another backend reroutes them to the private `Gpu` builtins, and
/// `File.stdin`/`stdout`/`stderr` return reserved standard-stream handles (E27).
fn explicit(declared: &str) -> Option<Capability> {
    match declared {
        "Gpu.request" | "Gpu.init" | "Gpu.map" | "Gpu.init_relaxed" | "Gpu.map_relaxed" => {
            Some(Capability::Gpu)
        }
        "File.stdin" | "File.stdout" | "File.stderr" => Some(Capability::Stdio),
        _ => None,
    }
}

/// The declared name of a function: an instance `f.$mono.3` is `f`.
fn declared(qualified: &str) -> &str {
    qualified.split(".$mono.").next().unwrap_or(qualified)
}

/// A declaration's name across its instances: `Main.f.$mono.2` is `Main.f`.
fn declared_name_key(function: &crate::check::CheckedFunction) -> String {
    declared(&function.qualified_name()).to_owned()
}

/// How the capability of a std function was first found.
#[derive(Clone, Copy)]
enum Step {
    Direct(Span, &'static str),
    Via(usize, Span),
    /// NC12: a std function names an `extern` function of std (`std/Blas.tz`, `std/Lapack.tz`):
    /// the declaration is the source of its `ffi`.
    Extern(usize),
    Explicit,
}

pub fn analyze(module: &CheckedModule, sources: &[SourceInfo]) -> Result<Analysis, Diagnostic> {
    analyze_with_limits(module, sources, MAX_FUNCTIONS, MAX_NODES)
}

/// `analyze` with other limits, for tests of the limits.
pub fn analyze_with_limits(
    module: &CheckedModule,
    sources: &[SourceInfo],
    max_functions: usize,
    max_nodes: usize,
) -> Result<Analysis, Diagnostic> {
    let functions = &module.functions;
    let count = functions.len();
    if count > max_functions {
        return Err(Diagnostic::of(
            DiagnosticKind::CapabilityAnalysisLimit,
            format!(
                "capability analysis supports at most {max_functions} functions; split the program"
            ),
            Span::default(),
        ));
    }
    // The family root of each function: an instance is its own root, a lifted lambda or a
    // builtin wrapper belongs to the function that holds it.
    let roots: Vec<usize> = (0..count)
        .map(|id| {
            let mut current = id;
            let mut seen = BTreeSet::from([id]);
            while let Some(parent) = functions[current].origin.parent {
                if !seen.insert(parent) {
                    break;
                }
                current = parent;
            }
            current
        })
        .collect();
    let source_of = |id: usize| {
        functions[roots[id]]
            .span
            .source
            .and_then(|source| sources.get(source))
    };
    let is_std = |id: usize| functions[id].origin.module == ModuleOrigin::Std;
    let is_extern = |id: usize| matches!(functions[id].body.kind, TypedExprKind::HostCall(..));
    let shown = |id: usize| {
        let function = if functions[id].module.starts_with('$') {
            &functions[roots[id]]
        } else {
            &functions[id]
        };
        declared(&function.qualified_name()).to_owned()
    };
    let mut edges: Vec<Vec<(usize, Span)>> = vec![Vec::new(); count];
    let mut builtins: Vec<Vec<(&'static str, Span)>> = vec![Vec::new(); count];
    // M01: the uses of Objective-C classes in each function: the class, the place, and the
    // function of `ObjC` that calls the runtime there (`None` for a use without a call).
    let mut objc_uses: Vec<Vec<(String, Span, Option<&'static str>)>> = vec![Vec::new(); count];
    let objc_class = |ty: &crate::check::Type| -> Option<String> {
        use crate::check::Type;
        let types = module.types();
        let mut ty = ty;
        while let Type::Reference(inner, _) = ty {
            ty = inner;
        }
        // M05: a boundary returns the class inside `Result<C, ObjC.Exception>`.
        let ty = crate::abi::objc_boundary_payload(ty, &types).unwrap_or(ty);
        let ty = crate::abi::std_maybe_payload(ty, &types).unwrap_or(ty);
        let ty = match ty {
            Type::Reference(inner, _) => inner.as_ref(),
            other => other,
        };
        match ty {
            Type::Handle(name, kind)
                if kind.objc()
                    && (module.objc.classes.contains_key(name.as_ref())
                        || module.objc.protocols.contains_key(name.as_ref())) =>
            {
                Some(name.to_string())
            }
            _ => None,
        }
    };
    let com_interface = |ty: &crate::check::Type| -> Option<String> {
        use crate::check::Type;
        let types = module.types();
        let mut ty = ty;
        while let Type::Reference(inner, _) = ty {
            ty = inner;
        }
        if let Some((_, Some(iface))) = crate::abi::com_out_result(ty, &types) {
            ty = iface;
        }
        if let Some(target) = ty.com_iid_target(&types) {
            ty = target;
        }
        let ty = crate::abi::std_maybe_payload(ty, &types).unwrap_or(ty);
        let ty = match ty {
            Type::Reference(inner, _) => inner.as_ref(),
            other => other,
        };
        match ty {
            Type::Handle(name, kind)
                if kind.interface() && module.com.interfaces.contains_key(name.as_ref()) =>
            {
                Some(name.to_string())
            }
            _ => None,
        }
    };
    let mut nodes = 0usize;
    for (id, function) in functions.iter().enumerate() {
        let mut stack = vec![&function.body];
        while let Some(expression) = stack.pop() {
            nodes += 1;
            if nodes > max_nodes {
                return Err(Diagnostic::of(
                    DiagnosticKind::CapabilityAnalysisLimit,
                    format!(
                        "capability analysis supports at most {max_nodes} expression nodes; split the program"
                    ),
                    Span::default(),
                ));
            }
            match &expression.kind {
                TypedExprKind::Function(FunctionRef::User(target))
                | TypedExprKind::GenericFunction(target, _)
                | TypedExprKind::Closure(target, _) => edges[id].push((*target, expression.span)),
                TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                    builtins[id].push((instance.builtin.name(), expression.span));
                    // M10: the pool calls the Objective-C runtime and names no class.
                    if instance.builtin == crate::check::Builtin::ObjcWithAutoreleasePool {
                        objc_uses[id].push((
                            crate::syntax::OBJC_OBJECT.to_owned(),
                            expression.span,
                            Some(instance.builtin.name()),
                        ));
                    }
                    // M05: the readers of a caught exception send messages to it.
                    if matches!(
                        instance.builtin,
                        crate::check::Builtin::ObjcExceptionName
                            | crate::check::Builtin::ObjcExceptionReason
                    ) {
                        objc_uses[id].push((
                            crate::syntax::OBJC_EXCEPTION.to_owned(),
                            expression.span,
                            Some(instance.builtin.name()),
                        ));
                    }
                    if instance.builtin.is_objc() {
                        // M23: the weak references call the Objective-C runtime too.
                        let calls = matches!(
                            instance.builtin,
                            crate::check::Builtin::ObjcRetain
                                | crate::check::Builtin::ObjcDowncast
                                | crate::check::Builtin::ObjcWeak
                                | crate::check::Builtin::ObjcLoadWeak
                                | crate::check::Builtin::ObjcCopyWeak
                                | crate::check::Builtin::ObjcSetState
                                | crate::check::Builtin::ObjcBlock
                                | crate::check::Builtin::ObjcCopyBlock
                                | crate::check::Builtin::ObjcCallBlock
                        )
                        .then_some(instance.builtin.name());
                        let mut named = false;
                        for ty in &instance.types {
                            if let Some(class) = objc_class(ty) {
                                objc_uses[id].push((class, expression.span, calls));
                                named = true;
                            }
                        }
                        // `ObjC.Object` is no declared class and has no audit row, but the call
                        // reaches the runtime all the same: the site stands under its name.
                        if !named && calls.is_some() {
                            objc_uses[id].push((
                                crate::syntax::OBJC_OBJECT.to_owned(),
                                expression.span,
                                calls,
                            ));
                        }
                    }
                    if instance.builtin.is_com() {
                        let calls = matches!(
                            instance.builtin,
                            crate::check::Builtin::ComClone
                                | crate::check::Builtin::ComCast
                                | crate::check::Builtin::ComCreate
                                | crate::check::Builtin::ComObject
                        )
                        .then_some(instance.builtin.name());
                        let mut named = false;
                        for ty in &instance.types {
                            if let Some(iface) = com_interface(ty) {
                                objc_uses[id].push((iface, expression.span, calls));
                                named = true;
                            }
                        }
                        if !named && calls.is_some() {
                            objc_uses[id].push((
                                crate::syntax::COM_IUNKNOWN.to_owned(),
                                expression.span,
                                calls,
                            ));
                        }
                    }
                }
                _ => {}
            }
            stack.extend(expression.children());
        }
    }
    // A builtin used as a value becomes a `$builtin` wrapper that every function using the same
    // instance shares, so a reference to one counts as a reference to its builtin from the
    // function that makes it (whose file decides `Os.__read` and `Os.__write`).
    let wrapper = |id: usize| functions[id].module == "$builtin";
    let mut direct: Vec<Vec<(Capability, Span, &'static str)>> = vec![Vec::new(); count];
    let mut multiplexed_outside = 0;
    for id in (0..count).filter(|&id| !wrapper(id)) {
        let file = source_of(id).map_or("", |source| source.name.as_str());
        let named = builtins[id].iter().copied().chain(
            edges[id]
                .iter()
                .filter(|(target, _)| wrapper(*target))
                .flat_map(|&(target, span)| {
                    builtins[target].iter().map(move |&(name, _)| (name, span))
                }),
        );
        for (name, span) in named {
            match primitive(name, file) {
                Some(capability) => direct[id].push((capability, span, name)),
                None if multiplexed(name) => multiplexed_outside += 1,
                None => {}
            }
        }
    }
    // M01: the Objective-C uses of a wrapper belong to each function that names it, at the
    // place of that reference, as its builtins do.
    let objc_uses: Vec<Vec<(String, Span, Option<&'static str>)>> = (0..count)
        .map(|id| {
            if wrapper(id) {
                return Vec::new();
            }
            let mut uses = objc_uses[id].clone();
            for &(target, span) in edges[id].iter().filter(|(target, _)| wrapper(*target)) {
                uses.extend(
                    objc_uses[target]
                        .iter()
                        .map(|(class, _, calls)| (class.clone(), span, *calls)),
                );
            }
            uses
        })
        .collect();
    for list in &mut edges {
        list.retain(|(target, _)| !wrapper(*target));
    }
    // The capabilities of the std functions: a fixed point over the references between them.
    let mut caps = vec![CapabilitySet::EMPTY; count];
    let mut first: Vec<BTreeMap<Capability, Step>> = vec![BTreeMap::new(); count];
    for id in (0..count).filter(|&id| is_std(id)) {
        for &(capability, span, name) in &direct[id] {
            caps[id].insert(capability);
            first[id]
                .entry(capability)
                .or_insert(Step::Direct(span, name));
        }
        if let Some(capability) = explicit(declared(&functions[id].qualified_name())) {
            caps[id].insert(capability);
            first[id].entry(capability).or_insert(Step::Explicit);
        }
        // NC12: std declares `extern` functions too. A std function that names one calls
        // foreign code, so it uses `ffi` as a user function that names an extern does; without
        // this a policy that denies `ffi` would let `Blas.matmul` through.
        if !is_extern(id) {
            for &(target, _) in &edges[id] {
                if is_std(target) && is_extern(target) {
                    caps[id].insert(Capability::Ffi);
                    first[id]
                        .entry(Capability::Ffi)
                        .or_insert(Step::Extern(target));
                }
            }
        }
    }
    loop {
        let mut changed = false;
        for id in (0..count).filter(|&id| is_std(id)) {
            for &(target, span) in &edges[id] {
                if !is_std(target) {
                    continue;
                }
                let added = caps[target].difference(caps[id]);
                for capability in added.iter() {
                    first[id].insert(capability, Step::Via(target, span));
                }
                if !added.is_empty() {
                    caps[id] = caps[id].union(added);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let chain = |start: usize, capability: Capability| {
        let mut via = Vec::new();
        let mut current = start;
        for _ in 0..count {
            match first[current].get(&capability) {
                Some(Step::Via(next, span)) => {
                    // A lifted lambda or a builtin wrapper shows as the function that holds it.
                    let (from, to) = (shown(current), shown(*next));
                    if from != to && via.len() < MAX_VIA {
                        via.push(Link {
                            from,
                            to,
                            span: *span,
                        });
                    }
                    current = *next;
                }
                Some(Step::Direct(span, name)) => return (via, Some(*span), Some(*name)),
                // The source of `ffi` is the declaration; no builtin reaches the host.
                Some(Step::Extern(target)) => return (via, Some(functions[*target].span), None),
                Some(Step::Explicit) | None => break,
            }
        }
        (via, None, None)
    };
    // The uses of each function outside std: its references to std, extern and builtins.
    let mut sites: BTreeMap<(Option<PackageId>, usize, usize, usize, Capability), Site> =
        BTreeMap::new();
    let mut externs: BTreeMap<usize, BTreeSet<(usize, usize, usize)>> = BTreeMap::new();
    // M01: the uses of each Objective-C class, as `externs` holds those of each extern function.
    let mut class_uses: BTreeMap<String, BTreeSet<(usize, usize, usize)>> = BTreeMap::new();
    for id in (0..count).filter(|&id| !is_std(id) && !is_extern(id)) {
        let Some(source) = source_of(id) else {
            continue;
        };
        let root = &functions[roots[id]];
        let scope = if root.origin.test.is_some() || root.origin.bench.is_some() {
            Scope::Test
        } else {
            Scope::Program
        };
        let function = declared(&root.qualified_name()).to_owned();
        let mut add = |site: Site| {
            let key = (
                source.package.clone(),
                site.span.source.unwrap_or(usize::MAX),
                site.span.start,
                site.span.end,
                site.capability,
            );
            sites.entry(key).or_insert(site);
        };
        for (class, span, calls) in &objc_uses[id] {
            if module.objc.classes.contains_key(class)
                || module.objc.protocols.contains_key(class)
                || module.com.interfaces.contains_key(class)
            {
                class_uses.entry(class.clone()).or_default().insert((
                    span.source.unwrap_or(usize::MAX),
                    span.start,
                    span.end,
                ));
            }
            // Retaining, the checked cast, and COM built-ins call external code (M01, W25).
            if let Some(callee) = calls {
                add(Site {
                    capability: Capability::Ffi,
                    span: *span,
                    callee: (*callee).to_owned(),
                    function: function.clone(),
                    scope,
                    via: Vec::new(),
                    source_span: module
                        .objc
                        .classes
                        .get(class)
                        .map(|info| info.span)
                        .or_else(|| module.objc.protocols.get(class).map(|info| info.span))
                        .or_else(|| module.com.interfaces.get(class).map(|info| info.span)),
                    primitive: None,
                });
            }
        }
        for &(target, span) in &edges[id] {
            // M02: a message send is a use of the class or category that the call names, and of
            // the base that declares an inherited member: the contract that a person confirms
            // with `@trusted` is the declaring one, so its row must not read as unused. The
            // function that stands for the send is no declaration of the program, so it has no
            // row of its own.
            if let TypedExprKind::HostCall(import, _) = &functions[target].body.kind
                && let Some(send) = &import.objc
            {
                for used in [&send.owner, &send.declaring] {
                    class_uses.entry(used.clone()).or_default().insert((
                        span.source.unwrap_or(usize::MAX),
                        span.start,
                        span.end,
                    ));
                }
                add(Site {
                    capability: Capability::Ffi,
                    span,
                    callee: send.display.clone(),
                    function: function.clone(),
                    scope,
                    via: Vec::new(),
                    source_span: Some(functions[target].span),
                    primitive: None,
                });
                continue;
            }
            if let TypedExprKind::HostCall(import, _) = &functions[target].body.kind
                && let Some(com) = &import.com
            {
                for used in [&com.owner, &com.declaring] {
                    class_uses.entry(used.clone()).or_default().insert((
                        span.source.unwrap_or(usize::MAX),
                        span.start,
                        span.end,
                    ));
                }
                add(Site {
                    capability: Capability::Ffi,
                    span,
                    callee: com.display.clone(),
                    function: function.clone(),
                    scope,
                    via: Vec::new(),
                    source_span: Some(functions[target].span),
                    primitive: None,
                });
                continue;
            }
            if is_extern(target) {
                // M01, W25: a call of an extern function that takes or returns a class or COM
                // interface uses it.
                let signature = &functions[target].signature;
                for ty in signature
                    .parameters
                    .iter()
                    .chain(std::iter::once(&signature.result))
                {
                    if let Some(class) = objc_class(ty).or_else(|| com_interface(ty)) {
                        class_uses.entry(class).or_default().insert((
                            span.source.unwrap_or(usize::MAX),
                            span.start,
                            span.end,
                        ));
                    }
                }
                externs.entry(target).or_default().insert((
                    span.source.unwrap_or(usize::MAX),
                    span.start,
                    span.end,
                ));
                add(Site {
                    capability: Capability::Ffi,
                    span,
                    callee: functions[target].name.clone(),
                    function: function.clone(),
                    scope,
                    via: Vec::new(),
                    source_span: Some(functions[target].span),
                    primitive: None,
                });
            } else if is_std(target) {
                for capability in caps[target].iter() {
                    let (via, source_span, primitive) = chain(target, capability);
                    add(Site {
                        capability,
                        span,
                        callee: shown(target),
                        function: function.clone(),
                        scope,
                        via,
                        source_span,
                        primitive,
                    });
                }
            }
        }
        for &(capability, span, name) in &direct[id] {
            add(Site {
                capability,
                span,
                callee: name.to_owned(),
                function: function.clone(),
                scope,
                via: Vec::new(),
                source_span: Some(span),
                primitive: Some(name),
            });
        }
    }
    // Top-level entry code with a printable result is written to the standard output by the entry
    // that the compiler adds, which no function of the program names.
    if let Some(entry) = module.entry
        && !crate::llvm::main_entry(module)
        && !crate::llvm::io_entry(module)
        && functions[entry].signature.result != crate::check::Type::Unit
        && let Some(source) = source_of(entry)
    {
        let function = &functions[entry];
        let span = function.body.span;
        sites
            .entry((
                source.package.clone(),
                span.source.unwrap_or(usize::MAX),
                span.start,
                span.end,
                Capability::Stdio,
            ))
            .or_insert(Site {
                capability: Capability::Stdio,
                span,
                callee: "the printed result of the top-level code".into(),
                // The top-level code belongs to its module rather than to a declared function.
                function: declared(&function.qualified_name())
                    .trim_end_matches(".$entry")
                    .to_owned(),
                scope: Scope::Program,
                via: Vec::new(),
                source_span: Some(span),
                primitive: Some("tz.console.write"),
            });
    }
    // A `def main` that takes the command-line arguments receives them from the entry that the
    // compiler adds (`tsuzuri_arguments`), as `Os.args` reads them through `Os.__args`.
    if crate::llvm::main_arguments(module)
        && let Some(entry) = module.entry
        && let Some(source) = source_of(entry)
    {
        let function = &functions[entry];
        let span = function
            .parameters
            .first()
            .map_or(function.span, |parameter| parameter.span);
        sites
            .entry((
                source.package.clone(),
                span.source.unwrap_or(usize::MAX),
                span.start,
                span.end,
                Capability::Env,
            ))
            .or_insert(Site {
                capability: Capability::Env,
                span,
                callee: "the command-line arguments of main".into(),
                function: declared(&function.qualified_name()).to_owned(),
                scope: Scope::Program,
                via: Vec::new(),
                source_span: Some(span),
                primitive: Some("tsuzuri_arguments"),
            });
    }
    // An extern `main` is called by the entry that the compiler adds, which no function of the
    // program names: the declaration is its use.
    if let Some(entry) = module.entry
        && is_extern(entry)
        && let Some(source) = source_of(entry)
    {
        let function = &functions[entry];
        let span = function.span;
        externs.entry(entry).or_default().insert((
            span.source.unwrap_or(usize::MAX),
            span.start,
            span.end,
        ));
        sites
            .entry((
                source.package.clone(),
                span.source.unwrap_or(usize::MAX),
                span.start,
                span.end,
                Capability::Ffi,
            ))
            .or_insert(Site {
                capability: Capability::Ffi,
                span,
                callee: function.name.clone(),
                function: declared(&function.qualified_name()).to_owned(),
                scope: Scope::Program,
                via: Vec::new(),
                source_span: Some(span),
                primitive: None,
            });
    }
    // M03: every `extern class export` registers itself in the Objective-C runtime at load time,
    // reaching `ffi` and using its declared base class and protocols even when no function calls it.
    for (qualified, info) in module.objc.classes.iter().filter(|(_, info)| info.export) {
        let pos = (
            info.span.source.unwrap_or(usize::MAX),
            info.span.start,
            info.span.end,
        );
        class_uses.entry(qualified.clone()).or_default().insert(pos);
        if let Some(base) = &info.base {
            class_uses.entry(base.clone()).or_default().insert(pos);
        }
        for proto in &info.protocols {
            for anc in module.objc.protocol_ancestors(proto) {
                class_uses.entry(anc.name.clone()).or_default().insert(pos);
            }
        }
        if let Some(source) = info.span.source.and_then(|s| sources.get(s)) {
            let mod_name = qualified
                .rsplit_once('.')
                .map_or(qualified.as_str(), |(m, _)| m);
            sites
                .entry((
                    source.package.clone(),
                    info.span.source.unwrap_or(usize::MAX),
                    info.span.start,
                    info.span.end,
                    Capability::Ffi,
                ))
                .or_insert(Site {
                    capability: Capability::Ffi,
                    span: info.span,
                    callee: info.runtime_name.clone(),
                    function: mod_name.to_owned(),
                    scope: Scope::Program,
                    via: Vec::new(),
                    source_span: Some(info.span),
                    primitive: None,
                });
        }
    }
    let mut sites: Vec<(Option<PackageId>, Site)> = sites
        .into_iter()
        .map(|((package, ..), site)| (package, site))
        .collect();
    sites.sort_by(|(left_package, left), (right_package, right)| {
        (
            left_package,
            left.span.source,
            left.span.start,
            left.capability,
        )
            .cmp(&(
                right_package,
                right.span.source,
                right.span.start,
                right.capability,
            ))
    });
    let mut extern_uses = Vec::new();
    for (id, function) in functions.iter().enumerate() {
        let TypedExprKind::HostCall(import, _) = &function.body.kind else {
            continue;
        };
        if import.objc.is_some() || import.com.is_some() {
            continue;
        }
        // NC12: an extern function that std declares is no declaration of a package. A program
        // that reaches one shows it as an `ffi` site of the std function that it calls.
        if is_std(id) {
            continue;
        }
        let uses = externs
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|(source, start, end)| Span {
                start,
                end,
                source: (source != usize::MAX).then_some(source),
            })
            .collect();
        extern_uses.push(ExternUse {
            function: id,
            name: function.name.clone(),
            symbol: import
                .data
                .as_ref()
                .map_or_else(|| import.native_symbol.clone(), |data| data.symbol.clone()),
            view: import.view,
            data: import.data.as_ref().map(|data| data.access),
            package: source_of(id).and_then(|source| source.package.clone()),
            span: function.span,
            trusted: function.origin.trusted,
            link: import.library.clone(),
            framework: import.framework.clone(),
            weak: import.weak,
            uses,
            objc: None,
            inactive: None,
        });
    }
    // M01: one row for each `extern class`, with the uses of the class as a type argument of
    // `ObjC.*` and in the signature of a called extern function. A drop is no use.
    for (qualified, info) in &module.objc.classes {
        let uses = class_uses
            .remove(qualified)
            .unwrap_or_default()
            .into_iter()
            .map(|(source, start, end)| Span {
                start,
                end,
                source: (source != usize::MAX).then_some(source),
            })
            .collect();
        extern_uses.push(ExternUse {
            function: usize::MAX,
            name: qualified.rsplit('.').next().unwrap_or(qualified).to_owned(),
            symbol: if info.export {
                info.runtime_name.clone()
            } else {
                crate::llvm::objc_class_symbol(&info.runtime_name)
            },
            view: None,
            data: None,
            package: info
                .span
                .source
                .and_then(|source| sources.get(source))
                .and_then(|source| source.package.clone()),
            span: info.span,
            trusted: info.trusted.then_some(0),
            link: info.library.clone(),
            framework: info.framework.clone(),
            weak: info.weak,
            uses,
            objc: Some("class"),
            inactive: None,
        });
    }
    // M03: one row for each `extern protocol`, with its runtime protocol name.
    for (qualified, info) in &module.objc.protocols {
        let uses = class_uses
            .remove(qualified)
            .unwrap_or_default()
            .into_iter()
            .map(|(source, start, end)| Span {
                start,
                end,
                source: (source != usize::MAX).then_some(source),
            })
            .collect();
        extern_uses.push(ExternUse {
            function: usize::MAX,
            name: qualified.rsplit('.').next().unwrap_or(qualified).to_owned(),
            symbol: info.runtime_name.clone(),
            view: None,
            data: None,
            package: info
                .span
                .source
                .and_then(|source| sources.get(source))
                .and_then(|source| source.package.clone()),
            span: info.span,
            trusted: info.trusted.then_some(0),
            link: None,
            framework: None,
            weak: false,
            uses,
            objc: Some("protocol"),
            inactive: None,
        });
    }
    // M02: one row for each `extern category`, with the class object of the class it extends.
    for (qualified, info) in &module.objc.categories {
        let uses = class_uses
            .remove(qualified)
            .unwrap_or_default()
            .into_iter()
            .map(|(source, start, end)| Span {
                start,
                end,
                source: (source != usize::MAX).then_some(source),
            })
            .collect();
        let Some(runtime_name) = module.objc.runtime_name(&info.class) else {
            continue;
        };
        extern_uses.push(ExternUse {
            function: usize::MAX,
            name: qualified.rsplit('.').next().unwrap_or(qualified).to_owned(),
            symbol: crate::llvm::objc_class_symbol(runtime_name),
            view: None,
            data: None,
            package: info
                .span
                .source
                .and_then(|source| sources.get(source))
                .and_then(|source| source.package.clone()),
            span: info.span,
            trusted: info.trusted.then_some(0),
            link: None,
            framework: None,
            weak: false,
            uses,
            objc: Some("category"),
            inactive: None,
        });
    }
    // W25: one row for each `extern interface`, with `{<IID>}` as its symbol and the uses of its
    // methods, `Com.*` built-ins, and `extern` functions whose signatures name it.
    for (qualified, info) in &module.com.interfaces {
        let uses = class_uses
            .remove(qualified)
            .unwrap_or_default()
            .into_iter()
            .map(|(source, start, end)| Span {
                start,
                end,
                source: (source != usize::MAX).then_some(source),
            })
            .collect();
        extern_uses.push(ExternUse {
            function: usize::MAX,
            name: qualified.rsplit('.').next().unwrap_or(qualified).to_owned(),
            symbol: format!("{{{}}}", crate::com::format_uuid(&info.iid)),
            view: None,
            data: None,
            package: info
                .span
                .source
                .and_then(|source| sources.get(source))
                .and_then(|source| source.package.clone()),
            span: info.span,
            trusted: info.trusted.then_some(0),
            link: None,
            framework: None,
            weak: false,
            uses,
            objc: Some("interface"),
            inactive: None,
        });
    }
    extern_uses.sort_by(|left, right| {
        (&left.package, left.span.source, left.span.start).cmp(&(
            &right.package,
            right.span.source,
            right.span.start,
        ))
    });
    let mut std_functions: BTreeMap<String, CapabilitySet> = BTreeMap::new();
    for (id, function) in functions.iter().enumerate() {
        if is_std(id)
            && !caps[id].is_empty()
            && !function.module.starts_with('$')
            && function.visibility == crate::syntax::Visibility::Public
        {
            let entry = std_functions
                .entry(declared(&function.qualified_name()).to_owned())
                .or_default();
            *entry = entry.union(caps[id]);
        }
    }
    // The instances of a generic function are generated; its declaration is counted once, from
    // the list that specialization keeps, even when nothing calls it.
    let written = functions
        .iter()
        .enumerate()
        .filter(|(id, function)| {
            !is_std(*id)
                && !is_extern(*id)
                && !function.module.starts_with('$')
                && function.origin.provenance == crate::syntax::Provenance::User
        })
        .map(|(id, function)| (declared_name_key(function), source_of(id), function.origin));
    let generic = module
        .generic_declarations
        .iter()
        .filter(|declaration| declaration.origin.provenance == crate::syntax::Provenance::User)
        .map(|declaration| {
            let source = declaration
                .span
                .source
                .and_then(|source| sources.get(source));
            (
                declaration.qualified_name.clone(),
                source,
                declaration.origin,
            )
        });
    let mut seen = BTreeSet::new();
    let mut declared: BTreeMap<Option<PackageId>, Declared> = BTreeMap::new();
    for (name, source, origin) in written.chain(generic) {
        if origin.test.is_some() || origin.bench.is_some() {
            continue;
        }
        let Some(source) = source else {
            continue;
        };
        if !seen.insert(name) {
            continue;
        }
        let counts = declared.entry(source.package.clone()).or_default();
        counts.functions += 1;
        counts.pure += usize::from(origin.pure);
        for (index, kind) in crate::syntax::EffectKind::ALL.into_iter().enumerate() {
            counts.asserted[index] += usize::from(origin.asserts.contains(kind));
        }
    }
    Ok(Analysis {
        sites,
        externs: extern_uses,
        multiplexed_outside,
        std_functions,
        declared,
    })
}

impl Analysis {
    /// Adds the extern declarations of `program`, a source of `package` that no analysis saw
    /// (E31: one that `[sources]` selects for another target) or what `@cfg` left out of one
    /// (E32), as `reason` says, read from its syntax. `class_of` gives the runtime name of the
    /// class that a category of `program` extends, by the class as the category writes it.
    /// `module` is the key of its module. Which code uses them is not known, so each
    /// declaration is a use of `ffi` where it stands, and one without `@trusted` counts as used.
    pub fn add_inactive_externs(
        &mut self,
        program: &crate::syntax::Program,
        class_of: &dyn Fn(&str) -> String,
        module: &str,
        package: Option<PackageId>,
        reason: Inactive,
    ) {
        use crate::syntax::{Ident, LinkKind, ViewDirection};
        // An attribute names its declaration and is matched by the place of the name too.
        let at = |target: &Ident, name: &Ident| {
            target.text == name.text && target.span.start == name.span.start
        };
        let mut add = |name: &Ident,
                       symbol: String,
                       view: Option<ViewDirection>,
                       data: Option<crate::syntax::DataAccess>,
                       trusted: Option<u8>,
                       weak: bool,
                       objc: Option<&'static str>| {
            let link = program.links.iter().find(|link| at(&link.target, name));
            let linked =
                |kind| link.and_then(|link| (link.kind == kind).then(|| link.library.clone()));
            self.sites.push((
                package.clone(),
                Site {
                    capability: Capability::Ffi,
                    span: name.span,
                    callee: name.text.clone(),
                    function: name.text.clone(),
                    scope: Scope::Program,
                    via: Vec::new(),
                    source_span: None,
                    primitive: None,
                },
            ));
            self.externs.push(ExternUse {
                function: usize::MAX,
                name: name.text.clone(),
                symbol,
                view,
                data,
                package: package.clone(),
                span: name.span,
                trusted,
                link: linked(LinkKind::Library),
                framework: linked(LinkKind::Framework),
                weak: weak || program.weaks.iter().any(|weak| at(&weak.target, name)),
                uses: Vec::new(),
                objc,
                inactive: Some(reason),
            });
        };
        for external in &program.externs {
            let trusted = program
                .trusted
                .iter()
                .find(|mark| at(&mark.target, &external.name))
                .map(|mark| mark.properties);
            // As the checker names the symbol: the link name, none for a view of a record,
            // or the host function of the module.
            let (symbol, view) = match (&external.link, external.view) {
                (Some(link), _) => (link.symbol.clone(), None),
                (None, true) => {
                    let write = external.parameters.len() == 2;
                    let direction = if write {
                        ViewDirection::Write
                    } else {
                        ViewDirection::Read
                    };
                    (String::new(), Some(direction))
                }
                (None, false) => (
                    format!(
                        "tsuzuri_host_{}_{}",
                        module.replace('.', "_"),
                        external.name.text
                    ),
                    None,
                ),
            };
            add(
                &external.name,
                symbol,
                view,
                external.data,
                trusted,
                false,
                None,
            );
        }
        let runtime_name = |class: &crate::syntax::ExternClassDecl| {
            class
                .runtime_name
                .as_ref()
                .map_or_else(|| class.name.text.clone(), |(name, _)| name.clone())
        };
        let mark = |trusted: Option<Span>| trusted.map(|_| 0);
        for class in &program.extern_classes {
            let symbol = if class.export.is_some() {
                runtime_name(class)
            } else {
                crate::llvm::objc_class_symbol(&runtime_name(class))
            };
            let weak = class.weak.is_some();
            add(
                &class.name,
                symbol,
                None,
                None,
                mark(class.trusted),
                weak,
                Some("class"),
            );
        }
        for protocol in &program.extern_protocols {
            let symbol = protocol.runtime_name().to_owned();
            add(
                &protocol.name,
                symbol,
                None,
                None,
                mark(protocol.trusted),
                false,
                Some("protocol"),
            );
        }
        for category in &program.extern_categories {
            let class = class_of(&crate::docgen::type_text(&category.class));
            add(
                &category.name,
                crate::llvm::objc_class_symbol(&class),
                None,
                None,
                mark(category.trusted),
                false,
                Some("category"),
            );
        }
        for interface in &program.extern_interfaces {
            add(
                &interface.name,
                format!("{{{}}}", crate::com::format_uuid(&interface.iid.0)),
                None,
                None,
                mark(interface.trusted),
                false,
                Some("interface"),
            );
        }
        self.sites
            .sort_by(|(left_package, left), (right_package, right)| {
                (
                    left_package,
                    left.span.source,
                    left.span.start,
                    left.capability,
                )
                    .cmp(&(
                        right_package,
                        right.span.source,
                        right.span.start,
                        right.capability,
                    ))
            });
        self.externs.sort_by(|left, right| {
            (&left.package, left.span.source, left.span.start).cmp(&(
                &right.package,
                right.span.source,
                right.span.start,
            ))
        });
    }
}

/// Where a diagnostic sorts: its source, its start and its capability.
type Position = (Option<usize>, usize, Capability);

/// `E1036` for each use of the program (not of its tests) that the policy does not allow, by
/// source, start and capability.
pub fn denied(analysis: &Analysis, policy: &Policy) -> Vec<Diagnostic> {
    let mut found: Vec<(Position, Diagnostic)> = Vec::new();
    for (package, site) in &analysis.sites {
        if site.scope != Scope::Program || policy.allowed(package).contains(site.capability) {
            continue;
        }
        let capability = site.capability.name();
        let callee = &site.callee;
        let (message, help) = match (package, policy.blocker(package, site.capability)) {
            (None, _) => (
                format!(
                    "the root package may not use capability '{capability}' ('{callee}'); add \"{capability}\" to allow in [capabilities]"
                ),
                format!("add \"{capability}\" to allow in [capabilities]"),
            ),
            (Some(id), Some(Blocker::Edge { parent, child })) => (
                format!(
                    "package '{}' may not use capability '{capability}' ('{callee}'); grant it with capabilities = [\"{capability}\"] in the entry of '{child}' in '{parent}'",
                    id.name
                ),
                format!(
                    "grant \"{capability}\" to package '{}' in Tsuzuri.toml",
                    id.name
                ),
            ),
            (Some(id), _) => (
                format!(
                    "package '{}' may not use capability '{capability}' ('{callee}'); the root [capabilities] allow does not list \"{capability}\"",
                    id.name
                ),
                format!(
                    "grant \"{capability}\" to package '{}' in Tsuzuri.toml",
                    id.name
                ),
            ),
        };
        let mut diagnostic =
            Diagnostic::of(DiagnosticKind::CapabilityDenied, message, site.span).with_help(help);
        for link in &site.via {
            diagnostic = diagnostic.related(
                RelatedRole::ViaCall,
                format!("'{}' calls '{}'", link.from, link.to),
                link.span,
            );
        }
        match (site.source_span, site.primitive) {
            (Some(span), _) if site.capability == Capability::Ffi => {
                diagnostic = diagnostic.related(
                    RelatedRole::DeclaredHere,
                    "extern function declared here",
                    span,
                );
            }
            (Some(span), Some(primitive)) => {
                let last = site
                    .via
                    .last()
                    .map_or(callee.as_str(), |link| link.to.as_str());
                diagnostic = diagnostic.related(
                    RelatedRole::Note,
                    format!("'{last}' reaches the host through '{primitive}'"),
                    span,
                );
            }
            _ => {}
        }
        found.push((
            (site.span.source, site.span.start, site.capability),
            diagnostic,
        ));
    }
    found.sort_by_key(|(position, _)| *position);
    found
        .into_iter()
        .map(|(_, diagnostic)| diagnostic)
        .collect()
}

/// `W1010` at each extern function without `@trusted` that a function which is not extern
/// names; `root_only` keeps those that the root package declares.
pub fn untrusted_externs(analysis: &Analysis, root_only: bool) -> Vec<Diagnostic> {
    untrusted_externs_with_policy(analysis, None, root_only)
}

/// Like [`untrusted_externs`], skipping `W1010` for externs owned by a direct dependency that
/// the root manifest marked `trusted = true` (W27 Phase 3).
pub fn untrusted_externs_with_policy(
    analysis: &Analysis,
    policy: Option<&Policy>,
    root_only: bool,
) -> Vec<Diagnostic> {
    analysis
        .externs
        .iter()
        .filter(|extern_use| {
            let dependency_trusted = policy.is_some_and(|policy| {
                extern_use
                    .package
                    .as_ref()
                    .is_some_and(|id| policy.trusted_dependencies.contains(id))
            });
            extern_use.trusted.is_none()
                && !dependency_trusted
                && (!extern_use.uses.is_empty() || extern_use.inactive.is_some())
                && (!root_only || extern_use.package.is_none())
        })
        .map(|extern_use| {
            let kind = extern_use.objc.unwrap_or("function");
            let name = &extern_use.name;
            let help =
                "add '@trusted' above the extern declaration once its contract is checked";
            // E31, E32: nothing tells where a declaration for another target is used.
            let Some(first) = extern_use.uses.first() else {
                let place = match extern_use.inactive {
                    Some(Inactive::Cfg) => "is left out by '@cfg' on this target",
                    Some(Inactive::Source) | None => "is in a source for another target",
                };
                return Diagnostic::of(
                    DiagnosticKind::UntrustedExtern,
                    format!(
                        "extern {kind} '{name}' {place} and not marked '@trusted'; review its contract and add '@trusted' above its declaration"
                    ),
                    extern_use.span,
                )
                .with_help(help);
            };
            Diagnostic::of(
                DiagnosticKind::UntrustedExtern,
                format!(
                    "extern {kind} '{name}' is used but not marked '@trusted'; review its contract and add '@trusted' above its declaration"
                ),
                extern_use.span,
            )
            .related(RelatedRole::Note, "first used here", *first)
            .with_help(help)
        })
        .collect()
}

/// A site as `tsuzuri audit` prints it: a path from its package root and a 1-based position.
#[derive(Clone, Debug)]
pub struct ReportSite {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub callee: String,
    pub function: String,
    pub scope: Scope,
}

#[derive(Clone, Debug)]
pub struct UsedCapability {
    pub capability: Capability,
    pub count: usize,
    /// At most `MAX_SITES_SHOWN`, in source order; `truncated` counts the rest.
    pub sites: Vec<ReportSite>,
    pub truncated: usize,
}

#[derive(Clone, Debug)]
pub struct PackageReport {
    pub info: PackageInfo,
    pub allowed: CapabilitySet,
    /// The parents' grants, by parent name; only for a dependency under an enforced policy.
    pub granted: Vec<(String, CapabilitySet)>,
    pub used: Vec<UsedCapability>,
    /// What the program (not its tests) uses beyond `allowed`.
    pub denied: CapabilitySet,
    /// What `allowed` grants and the program does not use; empty without an enforced policy.
    pub unused: CapabilitySet,
    /// The package's declared functions and their effect promises (E15 Phase 4).
    pub effects: Declared,
}

#[derive(Clone, Debug)]
pub struct ExternReport {
    /// The package that declares the function; `package` is its name, which two path
    /// packages with different namespaces may share.
    pub owner: Option<PackageId>,
    pub package: String,
    pub name: String,
    pub symbol: String,
    pub view: Option<crate::syntax::ViewDirection>,
    pub data: Option<crate::syntax::DataAccess>,
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub trusted: Option<u8>,
    /// True when the declaration has no `@trusted` attribute of its own but its owning package is
    /// a direct dependency marked `trusted = true` in the root manifest (W27 Phase 3).
    pub dependency_trusted: bool,
    pub link: Option<String>,
    pub framework: Option<String>,
    pub weak: bool,
    pub used: usize,
    /// For another target (E31, E32, `ExternUse::inactive`): `used` is not known.
    pub inactive: bool,
}

/// The `tsuzuri audit` report (E15): per package, the capabilities used, allowed, denied and
/// unused, and the trust of each extern function. It names no absolute path, time or variable.
#[derive(Clone, Debug)]
pub struct Report {
    pub policy_enforced: bool,
    pub root: String,
    pub version: Option<String>,
    pub packages: Vec<PackageReport>,
    pub externs: Vec<ExternReport>,
    /// The uses that `E1036` reports.
    pub denied: usize,
    /// The extern functions that `W1010` reports.
    pub untrusted_externs: usize,
}

impl Report {
    /// The report of `analysis`. `root` names the root package when there is no policy (no root
    /// manifest); `texts` are the sources' texts, in the order of `sources`.
    pub fn new(
        policy: Option<&Policy>,
        root: &str,
        analysis: &Analysis,
        sources: &[SourceInfo],
        texts: &[&str],
    ) -> Report {
        let enforced = policy.is_some_and(|policy| policy.enforced);
        let infos = match policy {
            Some(policy) => policy.packages.clone(),
            None => vec![PackageInfo {
                owner: None,
                name: root.to_owned(),
                version: None,
                root: true,
            }],
        };
        let place = |span: Span| {
            let source = span.source.and_then(|source| sources.get(source));
            let text = span.source.and_then(|source| texts.get(source)).copied();
            let (line, column) = text.map_or((0, 0), |text| {
                crate::diagnostic::location(text, span.start.min(text.len()))
            });
            (
                source.map_or_else(String::new, |source| source.path.clone()),
                line,
                column,
            )
        };
        let mut packages = Vec::new();
        let mut denied_sites = 0;
        for info in infos {
            let allowed = policy.map_or(CapabilitySet::ALL, |policy| policy.allowed(&info.owner));
            let granted = match (policy, &info.owner) {
                (Some(policy), Some(owner)) if enforced => policy
                    .edges
                    .iter()
                    .filter(|edge| edge.child == *owner)
                    .map(|edge| (policy.name(&edge.parent), edge.granted))
                    .collect(),
                _ => Vec::new(),
            };
            let mut by_capability: BTreeMap<Capability, Vec<&Site>> = BTreeMap::new();
            let mut program = CapabilitySet::EMPTY;
            for (package, site) in &analysis.sites {
                if *package != info.owner {
                    continue;
                }
                by_capability.entry(site.capability).or_default().push(site);
                if site.scope == Scope::Program {
                    program.insert(site.capability);
                    if enforced && !allowed.contains(site.capability) {
                        denied_sites += 1;
                    }
                }
            }
            let used = by_capability
                .into_iter()
                .map(|(capability, sites)| UsedCapability {
                    capability,
                    count: sites.len(),
                    truncated: sites.len().saturating_sub(MAX_SITES_SHOWN),
                    sites: sites
                        .into_iter()
                        .take(MAX_SITES_SHOWN)
                        .map(|site| {
                            let (path, line, column) = place(site.span);
                            ReportSite {
                                path,
                                line,
                                column,
                                callee: site.callee.clone(),
                                function: site.function.clone(),
                                scope: site.scope,
                            }
                        })
                        .collect(),
                })
                .collect();
            let denied = if enforced {
                program.difference(allowed)
            } else {
                CapabilitySet::EMPTY
            };
            let unused = if enforced {
                allowed.difference(program)
            } else {
                CapabilitySet::EMPTY
            };
            let effects = analysis
                .declared
                .get(&info.owner)
                .copied()
                .unwrap_or_default();
            packages.push(PackageReport {
                info,
                allowed,
                granted,
                used,
                denied,
                unused,
                effects,
            });
        }
        let name_of = |owner: &Option<PackageId>| match (owner, policy) {
            (Some(id), _) => id.name.clone(),
            (None, Some(policy)) => policy.name(&None),
            (None, None) => root.to_owned(),
        };
        let externs: Vec<ExternReport> = analysis
            .externs
            .iter()
            .map(|extern_use| {
                let (path, line, column) = place(extern_use.span);
                let dependency_trusted = extern_use.trusted.is_none()
                    && policy.is_some_and(|policy| {
                        extern_use
                            .package
                            .as_ref()
                            .is_some_and(|id| policy.trusted_dependencies.contains(id))
                    });
                ExternReport {
                    owner: extern_use.package.clone(),
                    package: name_of(&extern_use.package),
                    name: extern_use.name.clone(),
                    symbol: extern_use.symbol.clone(),
                    view: extern_use.view,
                    data: extern_use.data,
                    path,
                    line,
                    column,
                    trusted: extern_use.trusted,
                    dependency_trusted,
                    link: extern_use.link.clone(),
                    framework: extern_use.framework.clone(),
                    weak: extern_use.weak,
                    used: extern_use.uses.len(),
                    inactive: extern_use.inactive.is_some(),
                }
            })
            .collect();
        let untrusted_externs = externs
            .iter()
            .filter(|extern_report| {
                extern_report.trusted.is_none()
                    && !extern_report.dependency_trusted
                    && (extern_report.used > 0 || extern_report.inactive)
            })
            .count();
        let (root, version) = packages
            .first()
            .map(|package| (package.info.name.clone(), package.info.version.clone()))
            .unwrap_or_else(|| (root.to_owned(), None));
        Report {
            policy_enforced: enforced,
            root,
            version,
            packages,
            externs,
            denied: denied_sites,
            untrusted_externs,
        }
    }

    /// The exit code of `tsuzuri audit`: 1 for a denied use, or for an untrusted extern
    /// function under `--deny-warnings`.
    pub fn exit_code(&self, deny_warnings: bool) -> i32 {
        i32::from(self.denied > 0 || (deny_warnings && self.untrusted_externs > 0))
    }

    fn used(&self) -> CapabilitySet {
        let mut used = CapabilitySet::EMPTY;
        for package in &self.packages {
            for capability in &package.used {
                used.insert(capability.capability);
            }
        }
        used
    }

    pub fn render_text(&self) -> String {
        let listed = |set: CapabilitySet| {
            if set == CapabilitySet::ALL {
                "all".to_owned()
            } else {
                words(set)
            }
        };
        let mut out = String::new();
        out.push_str(&format!(
            "audit: {}\n",
            versioned(&self.root, &self.version)
        ));
        out.push_str(&format!(
            "policy: {}\npackages: {}\n\n",
            policy_name(self.policy_enforced),
            self.packages.len()
        ));
        for package in &self.packages {
            let info = &package.info;
            out.push_str(&format!(
                "package {} ({})\n",
                versioned(&info.name, &info.version),
                if info.root { "root" } else { "dependency" }
            ));
            out.push_str(&format!("  allowed: {}\n", listed(package.allowed)));
            if !package.granted.is_empty() {
                let grants: Vec<String> = package
                    .granted
                    .iter()
                    .map(|(parent, set)| format!("{parent}: {}", words(*set)))
                    .collect();
                out.push_str(&format!("  granted: {}\n", grants.join("; ")));
            }
            let mut used = CapabilitySet::EMPTY;
            for capability in &package.used {
                used.insert(capability.capability);
            }
            out.push_str(&format!("  used: {}\n", words(used)));
            for capability in &package.used {
                out.push_str(&format!(
                    "    {}: {} {}\n",
                    capability.capability.name(),
                    capability.count,
                    if capability.count == 1 {
                        "site"
                    } else {
                        "sites"
                    }
                ));
                for site in capability.sites.iter().take(MAX_SITES_TEXT) {
                    out.push_str(&format!(
                        "      {}:{}:{}  {}\n",
                        site.path, site.line, site.column, site.callee
                    ));
                }
                if capability.count > MAX_SITES_TEXT {
                    out.push_str(&format!(
                        "      ... and {} more\n",
                        capability.count - MAX_SITES_TEXT
                    ));
                }
            }
            out.push_str(&format!("  denied: {}\n", words(package.denied)));
            if self.policy_enforced {
                out.push_str(&format!("  unused: {}\n", words(package.unused)));
            }
            let externs: Vec<&ExternReport> = self
                .externs
                .iter()
                .filter(|extern_report| extern_report.owner == info.owner)
                .collect();
            if externs.is_empty() {
                out.push_str("  externs: none\n");
            } else {
                let trusted = externs
                    .iter()
                    .filter(|extern_report| {
                        extern_report.trusted.is_some() || extern_report.dependency_trusted
                    })
                    .count();
                out.push_str(&format!(
                    "  externs: {} ({trusted} trusted)\n",
                    externs.len()
                ));
                for extern_report in externs {
                    let trust = match (extern_report.trusted, extern_report.dependency_trusted) {
                        (Some(bits), _) => std::iter::once("trusted")
                            .chain(properties(bits))
                            .collect::<Vec<_>>()
                            .join(" "),
                        (None, true) => "trusted (dependency)".to_owned(),
                        (None, false) => "untrusted".to_owned(),
                    };
                    let target = match (extern_report.data, extern_report.view) {
                        (Some(access), _) => {
                            format!("\"{}\" data {}", extern_report.symbol, access.as_str())
                        }
                        (None, Some(dir)) => format!("view {}", dir.as_str()),
                        (None, None) => format!("\"{}\"", extern_report.symbol),
                    };
                    let link_suffix = match (&extern_report.link, &extern_report.framework) {
                        (Some(lib), _) => format!("  link {lib}"),
                        (None, Some(fw)) => format!("  link framework {fw}"),
                        (None, None) => String::new(),
                    };
                    let weak_suffix = if extern_report.weak { "  weak" } else { "" };
                    let inactive_suffix = if extern_report.inactive {
                        "  other target"
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        "    {} -> {target}  {}:{}:{}  {trust}{link_suffix}{weak_suffix}{inactive_suffix}\n",
                        extern_report.name,
                        extern_report.path,
                        extern_report.line,
                        extern_report.column
                    ));
                }
            }
            out.push('\n');
        }
        let used = self.used();
        out.push_str(&format!(
            "summary: used={} denied={} untrusted_externs={}\n",
            if used.is_empty() {
                "none".to_owned()
            } else {
                used.names().join(",")
            },
            self.denied,
            self.untrusted_externs
        ));
        out
    }

    /// The report as JSON Lines (`tz-audit/1`): one `audit` row, a `package` row per package,
    /// an `extern` row per extern function and a `summary` row. Keys only ever get added.
    pub fn render_json(&self, deny_warnings: bool) -> String {
        let names = |set: CapabilitySet| strings(set.names());
        let mut out = format!(
            "{{\"type\":\"audit\",\"schema\":\"tz-audit/1\",\"root\":{},\"policy\":{},\"packages\":{}}}\n",
            json_string(&self.root),
            json_string(policy_name(self.policy_enforced)),
            self.packages.len()
        );
        for package in &self.packages {
            let info = &package.info;
            let granted: Vec<String> = package
                .granted
                .iter()
                .map(|(parent, set)| {
                    format!(
                        "{{\"by\":{},\"capabilities\":{}}}",
                        json_string(parent),
                        names(*set)
                    )
                })
                .collect();
            let used: Vec<String> = package
                .used
                .iter()
                .map(|capability| {
                    let sites: Vec<String> = capability
                        .sites
                        .iter()
                        .map(|site| {
                            format!(
                                "{{\"path\":{},\"line\":{},\"column\":{},\"callee\":{},\"function\":{},\"scope\":{}}}",
                                json_string(&site.path),
                                site.line,
                                site.column,
                                json_string(&site.callee),
                                json_string(&site.function),
                                json_string(site.scope.name())
                            )
                        })
                        .collect();
                    let truncated = if capability.truncated > 0 {
                        format!(",\"truncated\":{}", capability.truncated)
                    } else {
                        String::new()
                    };
                    format!(
                        "{{\"capability\":{},\"count\":{},\"sites\":[{}]{truncated}}}",
                        json_string(capability.capability.name()),
                        capability.count,
                        sites.join(",")
                    )
                })
                .collect();
            let effects = &package.effects;
            let asserted: Vec<String> = std::iter::once(("pure", effects.pure))
                .chain(
                    crate::syntax::EffectKind::ALL
                        .into_iter()
                        .zip(effects.asserted)
                        .map(|(kind, count)| (kind.name(), count)),
                )
                .map(|(name, count)| format!("{}:{count}", json_string(name)))
                .collect();
            out.push_str(&format!(
                "{{\"type\":\"package\",\"name\":{},\"version\":{},\"root\":{},\"allowed\":{},\"granted\":[{}],\"used\":[{}],\"denied\":{},\"unused\":{},\"effects\":{{\"declared\":{},\"asserted\":{{{}}}}}}}\n",
                json_string(&info.name),
                info.version
                    .as_deref()
                    .map_or_else(|| "null".to_owned(), json_string),
                info.root,
                names(package.allowed),
                granted.join(","),
                used.join(","),
                names(package.denied),
                names(package.unused),
                effects.functions,
                asserted.join(",")
            ));
        }
        for extern_report in &self.externs {
            let symbol_and_view = match (extern_report.data, extern_report.view) {
                (Some(access), _) => format!(
                    "{},\"data\":{}",
                    json_string(&extern_report.symbol),
                    json_string(access.as_str())
                ),
                (None, Some(dir)) => format!("null,\"view\":{}", json_string(dir.as_str())),
                (None, None) => json_string(&extern_report.symbol),
            };
            let link_json = match (&extern_report.link, &extern_report.framework) {
                (Some(lib), _) => format!(",\"link\":{}", json_string(lib)),
                (None, Some(fw)) => format!(",\"framework\":{}", json_string(fw)),
                (None, None) => String::new(),
            };
            let weak_json = if extern_report.weak {
                ",\"weak\":true"
            } else {
                ""
            };
            let trusted_json = match (extern_report.trusted, extern_report.dependency_trusted) {
                (Some(_), _) => "true",
                (None, true) => "\"dependency\"",
                (None, false) => "false",
            };
            let inactive_json = if extern_report.inactive {
                ",\"inactive\":true"
            } else {
                ""
            };
            out.push_str(&format!(
                "{{\"type\":\"extern\",\"package\":{},\"name\":{},\"symbol\":{symbol_and_view},\"path\":{},\"line\":{},\"column\":{},\"trusted\":{trusted_json},\"properties\":{},\"used\":{}{link_json}{weak_json}{inactive_json}}}\n",
                json_string(&extern_report.package),
                json_string(&extern_report.name),
                json_string(&extern_report.path),
                extern_report.line,
                extern_report.column,
                strings(properties(extern_report.trusted.unwrap_or(0)).collect()),
                extern_report.used
            ));
        }
        out.push_str(&format!(
            "{{\"type\":\"summary\",\"packages\":{},\"used\":{},\"denied\":{},\"untrusted_externs\":{},\"exit\":{}}}\n",
            self.packages.len(),
            names(self.used()),
            self.denied,
            self.untrusted_externs,
            self.exit_code(deny_warnings)
        ));
        out
    }
}

fn policy_name(enforced: bool) -> &'static str {
    if enforced { "enforced" } else { "none" }
}

fn versioned(name: &str, version: &Option<String>) -> String {
    match version {
        Some(version) => format!("{name} {version}"),
        None => name.to_owned(),
    }
}

/// The names of a set separated by spaces, or `none`.
fn words(set: CapabilitySet) -> String {
    if set.is_empty() {
        "none".to_owned()
    } else {
        set.names().join(" ")
    }
}

fn strings(values: Vec<&str>) -> String {
    let quoted: Vec<String> = values.into_iter().map(json_string).collect();
    format!("[{}]", quoted.join(","))
}

/// The `@trusted` properties of `bits`, in `TRUSTED_PROPERTIES` order.
fn properties(bits: u8) -> impl Iterator<Item = &'static str> {
    crate::syntax::TRUSTED_PROPERTIES
        .into_iter()
        .enumerate()
        .filter(move |(index, _)| bits & (1 << index) != 0)
        .map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::LoadedPackage;
    use std::path::PathBuf;

    #[test]
    fn capability_names_are_sorted_and_round_trip() {
        let names: Vec<&str> = Capability::ALL
            .iter()
            .map(|capability| capability.name())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
        assert_eq!(names.join(", "), Capability::NAMES);
        for capability in Capability::ALL {
            assert_eq!(Capability::from_name(capability.name()), Some(capability));
        }
        assert_eq!(Capability::from_name("Fs"), None);
        assert_eq!(Capability::from_name("files"), None);
    }

    #[test]
    fn capability_set_operations() {
        use Capability::*;
        let mut fs_net = CapabilitySet::single(Fs);
        fs_net.insert(Net);
        let net_time = CapabilitySet::single(Net).union(CapabilitySet::single(Time));
        assert_eq!(
            fs_net.union(net_time).iter().collect::<Vec<_>>(),
            [Fs, Net, Time]
        );
        assert_eq!(
            fs_net.intersection(net_time).iter().collect::<Vec<_>>(),
            [Net]
        );
        assert_eq!(fs_net.difference(net_time).iter().collect::<Vec<_>>(), [Fs]);
        assert!(CapabilitySet::EMPTY.is_empty());
        assert_eq!(CapabilitySet::ALL.iter().count(), 9);
        assert_eq!(
            CapabilitySet::ALL.iter().collect::<Vec<_>>(),
            Capability::ALL
        );
        assert!(CapabilitySet::ALL.contains(Stdio) && !CapabilitySet::EMPTY.contains(Stdio));
    }

    #[test]
    fn every_private_builtin_is_classified() {
        let private: Vec<&str> = crate::check::Builtin::ALL
            .iter()
            .map(|builtin| builtin.name())
            .filter(|name| name.contains("__") || name.starts_with("Bench."))
            .collect();
        let mut world = 0;
        for name in &private {
            let touches = ["File", "Dir", "Env", "Main"]
                .iter()
                .any(|file| primitive(name, file).is_some());
            let quiet = PRIVATE_WITHOUT_CAPABILITY.contains(name);
            assert!(touches != quiet, "{name} must be in exactly one table");
            world += usize::from(touches);
        }
        assert!(world > 0);
        assert_eq!(private.len(), world + PRIVATE_WITHOUT_CAPABILITY.len());
        // The multiplexed builtins follow their file.
        assert_eq!(primitive("Os.__read", "Env"), Some(Capability::Env));
        assert_eq!(primitive("Os.__read", "Dir"), Some(Capability::Fs));
        assert_eq!(primitive("Os.__write", "Env"), None);
        assert_eq!(primitive("Os.__read", "Net"), None);
    }

    /// A package of a graph for `Policy::build`, from manifest text.
    fn package(name: &str, manifest: &str, dependencies: &[&str]) -> LoadedPackage {
        let text = format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n{manifest}");
        LoadedPackage {
            id: PackageId {
                name: name.to_owned(),
                root: PathBuf::from(format!("/work/{name}")),
            },
            manifest: crate::package::parse_manifest(&text, 0).unwrap(),
            text,
            sha256: None,
            version: None,
            dependency_roots: dependencies
                .iter()
                .map(|child| ((*child).to_owned(), PathBuf::from(format!("/work/{child}"))))
                .collect(),
            archive_files: Vec::new(),
            archive: None,
            tzlib: false,
            instance: String::new(),
        }
    }

    fn id(name: &str) -> Option<PackageId> {
        Some(PackageId {
            name: name.to_owned(),
            root: PathBuf::from(format!("/work/{name}")),
        })
    }

    fn set(names: &[Capability]) -> CapabilitySet {
        names.iter().fold(CapabilitySet::EMPTY, |set, capability| {
            set.union(CapabilitySet::single(*capability))
        })
    }

    #[test]
    fn effective_grants_intersect_along_every_path() {
        use Capability::*;
        let packages = [
            package(
                "root",
                "[dependencies]\na = { path = \"../a\", capabilities = [\"fs\", \"net\"] }\nb = { path = \"../b\", capabilities = [\"fs\"] }\n[capabilities]\nallow = [\"fs\", \"net\"]\n",
                &["a", "b"],
            ),
            package(
                "a",
                "[dependencies]\nc = { path = \"../c\", capabilities = [\"fs\", \"net\"] }\n",
                &["c"],
            ),
            package(
                "b",
                "[dependencies]\nc = { path = \"../c\", capabilities = [\"net\"] }\n",
                &["c"],
            ),
            package("c", "", &[]),
        ];
        let policy = Policy::build(Path::new("/work/root"), &packages).unwrap();
        assert!(policy.enforced);
        assert_eq!(policy.allowed(&None), set(&[Fs, Net]));
        assert_eq!(policy.allowed(&id("a")), set(&[Fs, Net]));
        assert_eq!(policy.allowed(&id("b")), set(&[Fs]));
        // `fs` is not granted on b -> c, and `net` is not allowed to b.
        assert_eq!(policy.allowed(&id("c")), CapabilitySet::EMPTY);
        assert_eq!(
            policy.blocker(&id("c"), Fs),
            Some(Blocker::Edge {
                parent: "b".into(),
                child: "c".into()
            })
        );
        assert_eq!(
            policy.blocker(&id("c"), Net),
            Some(Blocker::Edge {
                parent: "root".into(),
                child: "b".into()
            })
        );
        assert_eq!(policy.blocker(&id("c"), Time), Some(Blocker::RootAllow));
        let names: Vec<&str> = policy
            .packages
            .iter()
            .map(|info| info.name.as_str())
            .collect();
        assert_eq!(names, ["root", "a", "b", "c"]);
        let edges: Vec<(String, String)> = policy
            .edges
            .iter()
            .map(|edge| (edge.child.name.clone(), policy.name(&edge.parent)))
            .collect();
        assert_eq!(
            edges,
            [("a", "root"), ("b", "root"), ("c", "a"), ("c", "b")]
                .map(|(child, parent)| (child.to_owned(), parent.to_owned()))
        );
    }

    #[test]
    fn policy_is_off_without_any_capabilities_key() {
        let packages = [
            package("root", "[dependencies]\na = { path = \"../a\" }\n", &["a"]),
            package("a", "[capabilities]\nallow = []\n", &[]),
        ];
        let policy = Policy::build(Path::new("/work/root"), &packages).unwrap();
        assert!(!policy.enforced);
        assert!(
            policy
                .effective
                .values()
                .all(|set| *set == CapabilitySet::ALL)
        );
        assert_eq!(policy.allowed(&id("a")), CapabilitySet::ALL);
        // A root entry with `capabilities` alone turns the policy on; the root then allows all.
        let packages = [
            package(
                "root",
                "[dependencies]\na = { path = \"../a\", capabilities = [\"fs\"] }\n",
                &["a"],
            ),
            package("a", "", &[]),
        ];
        let policy = Policy::build(Path::new("/work/root"), &packages).unwrap();
        assert!(policy.enforced);
        assert_eq!(policy.allowed(&None), CapabilitySet::ALL);
        assert_eq!(policy.allowed(&id("a")), set(&[Capability::Fs]));
        assert!(Policy::build(Path::new("/work/elsewhere"), &packages).is_none());
    }
}
