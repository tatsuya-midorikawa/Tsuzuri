//! Verified summaries of the dependency packages of a project (PB20).
//!
//! `tsuzuri check` prints only diagnostics. Once a full analysis of a project has passed, the
//! summary records which top-level functions of the dependency packages a later `check` may
//! leave out, and which warnings the full analysis reported in the sources of the dependencies.
//! The later `check` then analyzes the program without the functions that nothing it keeps can
//! name, and its result counts only when every validation below holds; otherwise the full
//! analysis runs as before. A build always analyzes the whole program: the numbers in the names
//! of the specializations and the types that an executable defines depend on every body.
//!
//! What makes the reduced analysis equal to the full one:
//!
//! - The key holds the text of every dependency source and the identity of every other source, and
//!   the summary holds the interface hashes of the root package's modules (`root_world`). Bare type
//!   and case names resolve across all user modules, so a root declaration can change what a
//!   dependency body means; an edit that changes a root interface is a miss.
//! - Only functions are left out, and a function is kept whenever a kept text spells its name
//!   where it could mean the function: bare in its own module, or in a text that also spells the
//!   name of its module, or after `#` (a member constraint) anywhere. The words are those of the
//!   lexer (`[A-Za-z_][A-Za-z0-9_]*`), read from the raw text, comments and strings included.
//! - A function that is left out must not reach the code of the root package, whose bodies change
//!   without changing the key. Under package scoping (E30), a dependency cannot resolve any name of
//!   the root package, so matching spellings are coincidental (PB52). Only dispatch through an
//!   instance of the root package that is not guaranteed to name a root-owned class or type
//!   (`RootNames::owns`) leaves no plan.
//! - An error of the reduced analysis is reported only when every error is in a source of the
//!   root package and none is of a kind whose hints name candidates among the functions of the
//!   whole program (`Summary::accept_errors`, PB27). The full analysis runs otherwise.
//! - The warnings in dependency sources are those of the full analysis: the reduced analysis
//!   must report exactly the recorded ones (a function that holds one is never left out). An
//!   unused private declaration (`W1002`) that is not recorded is dropped: the declarations of a
//!   module that use it decide it, and the reduction left them out. Any other warning that is
//!   not recorded may follow from the edit of the root, so the full analysis runs.
//! - What an analysis counts or decides over the bodies of the whole program (`Counter`: the
//!   limits of specialization, of the purity and effect scans and of the static data, and the
//!   device backends that a body names) is checked against the sum of the reduced count and the
//!   recorded full count. A pass that adds such a count or decision must add a `Counter`.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

use crate::SourceInput;
use crate::cache::Sha256;
use crate::check::ModuleOrigin;
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::syntax::{Program, SourceKind, TypeExpr, TypeExprKind, Visibility};

/// The version of the key and of the encoding. Bump it whenever either changes.
pub(crate) const SUMMARY_FORMAT: u32 = 5;
const MAGIC: &[u8; 8] = b"TZDEPS\0\0";
/// The version of the compiler-shared embedded `std` summary (PB36).
pub(crate) const STD_SUMMARY_FORMAT: u32 = 2;
const STD_MAGIC: &[u8; 8] = b"TZSTDS\0\0";
const HEADER_BYTES: usize = 8 + 4 + 32 + 32;
const CHECKSUM_BYTES: usize = 32;
/// Sentinel stored in the summary when `build_flags` were not computed (e.g. a resident
/// check-only shell with empty function bodies).
const BUILD_FLAGS_UNKNOWN: u32 = u32::MAX;
/// The largest summary that is read or written.
pub(crate) const MAX_SUMMARY_BYTES: u64 = 256 * 1024 * 1024;

/// A count over the whole program that an analysis compares with a fixed limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Counter {
    /// The specializations of generic functions (`E1017`, `polymorph::MAX_SPECIALIZATIONS`).
    Specializations,
    /// The functions that the purity validation scans before specialization
    /// (`pure_rules::validate_templates`), and the expression nodes that it reads.
    PureTemplateFunctions,
    PureTemplateNodes,
    /// The same after specialization (`pure_rules::validate`).
    PureFunctions,
    PureNodes,
    /// The functions and the expression nodes that the effect summaries and the scan of the
    /// contract conditions read (`effects::summarize`, `effects::impurities`, `E1017`).
    EffectFunctions,
    EffectNodes,
    /// The bytes of static data of the constants and literals that bodies read in place (`E1026`).
    StaticBytes,
    /// Whether a body builds a device backend, which retargets every device call of the program
    /// (`gpu_devices::retarget_calls`). Its limit is 1: neither analysis may have one.
    DeviceBackends,
    /// The effect summaries that cover every function (`effects::Scope::All`). A program has them
    /// when a declaration or a body names a thread-bound handle, so both analyses must have them
    /// or neither (`same_summaries`); the number has no limit.
    WholeEffectSummaries,
    /// How often the analysis came to the passes after specialization that decide the summaries
    /// above (`pinned_rules`). An analysis that failed before them says nothing about them
    /// (`Summary::accept_errors`); the number has no limit.
    EffectChecks,
}

pub(crate) const COUNTERS: usize = 11;

thread_local! {
    static COUNTS: Cell<[u64; COUNTERS]> = const { Cell::new([0; COUNTERS]) };
}

/// Adds `value` to what the analysis of this thread counted for `counter`.
pub(crate) fn note(counter: Counter, value: usize) {
    COUNTS.with(|counts| {
        let mut current = counts.get();
        let slot = &mut current[counter as usize];
        *slot = slot.saturating_add(value as u64);
        counts.set(current);
    });
}

/// Clears the counts before an analysis.
pub(crate) fn reset_counts() {
    COUNTS.with(|counts| counts.set([0; COUNTERS]));
}

/// Restores saved counts from a cached resident snapshot without re-walking unchanged modules.
pub(crate) fn set_counts(saved: [u64; COUNTERS]) {
    COUNTS.with(|counts| counts.set(saved));
}

/// The counts of the analysis that ran since `reset_counts`.
pub(crate) fn counts() -> [u64; COUNTERS] {
    COUNTS.with(Cell::get)
}

/// The limit of each counter, in the order of `Counter`.
fn limits() -> [u64; COUNTERS] {
    use crate::check::pure_rules::{FUNCTION_LIMIT, NODE_LIMIT};
    let effects = crate::check::effects::Limits::DEFAULT;
    [
        crate::check::specialization_limit() as u64,
        FUNCTION_LIMIT as u64,
        NODE_LIMIT as u64,
        FUNCTION_LIMIT as u64,
        NODE_LIMIT as u64,
        effects.functions as u64,
        effects.nodes as u64,
        crate::check::static_data_limit() as u64,
        1,
        u64::MAX,
        u64::MAX,
    ]
}

/// Whether the full analysis stays under every whole-program limit when the reduced analysis
/// counted `reduced` and the recorded full analysis counted `full`: what the reduction left out
/// counts at most what the whole recorded program did.
fn under_limits(reduced: &[u64; COUNTERS], full: &[u64; COUNTERS]) -> bool {
    limits()
        .iter()
        .zip(reduced.iter().zip(full))
        .all(|(limit, (reduced, full))| reduced.saturating_add(*full) < *limit)
}

/// Whether the summaries of every function are in both analyses or in neither: a body that only
/// one of them reads can be what turns them on, and then the recorded count says nothing about
/// the functions that were left out.
fn same_summaries(reduced: &[u64; COUNTERS], full: &[u64; COUNTERS]) -> bool {
    let whole = Counter::WholeEffectSummaries as usize;
    (reduced[whole] == 0) == (full[whole] == 0)
}

/// What a reduced analysis that passed must count to stand for the full one.
fn within_limits(reduced: &[u64; COUNTERS], full: &[u64; COUNTERS]) -> bool {
    same_summaries(reduced, full) && under_limits(reduced, full)
}

/// Whether `warning` is one that leaving functions out of a module can cause: what the functions
/// used is unused. The declarations of the module decide such a warning, so the full analysis
/// reports one only when the summary records it.
fn unused_private(warning: &Diagnostic) -> bool {
    [
        DiagnosticKind::UnusedPrivateFunction,
        DiagnosticKind::UnusedPrivateType,
    ]
    .iter()
    .any(|kind| warning.kind == Some(kind.id()))
}

/// Whether `diagnostic` is of a kind that `find` gives candidates from the functions of the whole
/// program: an unresolved value, function or module member, and a typed hole. An analysis
/// without some functions finds other candidates, or none where the full analysis finds some,
/// so the kind decides, not the candidates that the diagnostic has.
pub(crate) fn searches_functions(diagnostic: &Diagnostic) -> bool {
    [
        DiagnosticKind::UnknownValue,
        DiagnosticKind::UnknownFunction,
        DiagnosticKind::UnknownModuleMember,
        DiagnosticKind::TypedHole,
    ]
    .iter()
    .any(|kind| diagnostic.kind == Some(kind.id()))
}

fn is_dependency(input: &SourceInput<'_>) -> bool {
    input.origin == ModuleOrigin::User && input.package.is_some()
}

pub(crate) fn is_root(input: &SourceInput<'_>) -> bool {
    input.origin == ModuleOrigin::User && input.package.is_none()
}

/// Whether the project has sources of dependency packages, which a summary describes. A
/// project in which two packages share a namespace has none (E30): the summary tells functions
/// and modules by the names that the sources spell, which name one declaration of each package
/// there, so the whole program is analyzed.
pub(crate) fn applies(inputs: &[SourceInput<'_>]) -> bool {
    inputs.iter().any(is_dependency)
        && !inputs
            .iter()
            .any(|input| input.scope.is_some_and(|scope| !scope.instance.is_empty()))
}

/// The key of the summary of `inputs` for the compiler `identity`: the text of every dependency
/// source, and the path, namespace, edition, package and scope of every source in order, so
/// that the indices of spans and the modules that names resolve to are those of the recorded
/// analysis. The scope holds what the manifests say about names (E30): the packages that the
/// source's package depends on and their namespaces. The text of a root source is not part
/// of it. `target` is the target of the analysis when the target decides what the analysis
/// sees (E31, `Project::cache_target`): the summary of one target is then not that of another.
pub(crate) fn dependency_key(
    identity: &[u8; 32],
    target: Option<crate::target::TargetProfile>,
    inputs: &[SourceInput<'_>],
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("package-summary", &SUMMARY_FORMAT.to_le_bytes());
    hash.field("identity", identity);
    if let Some(target) = target {
        hash.field("target", target.cache_key().as_bytes());
    }
    hash.field("sources", &(inputs.len() as u64).to_le_bytes());
    for input in inputs {
        let origin: &[u8] = match (input.origin, input.package) {
            (ModuleOrigin::Std, _) => b"std",
            (ModuleOrigin::User, Some(_)) => b"dependency",
            (ModuleOrigin::User, None) => b"root",
        };
        hash.field("origin", origin);
        hash.field("path", input.path.as_bytes());
        hash.field("namespace", input.namespace.as_bytes());
        hash.field("edition", &input.edition.0.to_le_bytes());
        if let Some(package) = input.package {
            hash.field("package", package.name.as_bytes());
        }
        if let Some(scope) = input.scope {
            scope.hash(&mut hash);
        }
        match input.origin {
            // The identity of the compiler covers the text of an embedded std source.
            ModuleOrigin::Std if crate::stdlib::is_embedded_source(input.path, input.text) => {
                hash.field("embedded", &[1]);
            }
            ModuleOrigin::Std => hash.field("text", input.text.as_bytes()),
            ModuleOrigin::User if input.package.is_some() => {
                hash.field("text", input.text.as_bytes());
            }
            ModuleOrigin::User => {}
        }
    }
    hash.finalize()
}

/// The hash of the interfaces of the root package's modules, in the order of `inputs`.
/// `interfaces` holds the interface hash of each input (`frontend_cache::interface_hash`).
pub(crate) fn root_world(
    inputs: &[SourceInput<'_>],
    interfaces: impl IntoIterator<Item = Option<[u8; 32]>>,
) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.field("root-world", &SUMMARY_FORMAT.to_le_bytes());
    for (input, interface) in inputs.iter().zip(interfaces) {
        if is_root(input) {
            hash.field("interface", &interface?);
        }
    }
    Some(hash.finalize())
}

/// The identity of a warning: every field, the indices of its spans included.
pub(crate) fn fingerprint(diagnostic: &Diagnostic) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("warning", format!("{diagnostic:?}").as_bytes());
    hash.finalize()
}

/// Calls `each` with every identifier-shaped word of `text` and whether `#` comes before it, with
/// nothing but blanks between them (`# name` is a member constraint too).
/// A word is a maximal run of ASCII letters, digits and `_` that does not start with a digit: an
/// identifier token of the lexer is always one. Comments and strings are read as code.
fn words<'t>(text: &'t str, mut each: impl FnMut(&'t str, bool)) {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if !(byte.is_ascii_alphanumeric() || byte == b'_') {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        if !byte.is_ascii_digit() {
            let before = bytes[..start]
                .iter()
                .rev()
                .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'));
            each(&text[start..at], before == Some(&b'#'));
        }
    }
}

/// Whether a function of this name may be left out: a plain lowercase identifier. `main` is the
/// entry, and other spellings (operators, capitalised builder operations) are named by syntax
/// that does not spell them.
pub(crate) fn plain_name(name: &str) -> bool {
    name != "main"
        && name != "_"
        && name
            .bytes()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The functions of `program` (a `.tz` module of a dependency, whose text is `text`) that may be
/// left out, by their index in `program.functions`, with the bytes of the declaration.
/// `warned` holds the spans of the warnings in this source: a function that holds one stays.
fn removable(
    program: &Program,
    text: &str,
    warned: &Warned,
) -> Vec<(usize, std::ops::Range<usize>)> {
    if program.source_kind != Some(SourceKind::Code) {
        return Vec::new();
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for function in &program.functions {
        *counts.entry(function.name.text.as_str()).or_default() += 1;
    }
    // A name that another declaration or an attribute of the module also carries stays.
    let mut named: BTreeSet<&str> = BTreeSet::new();
    let attributes = program
        .cpu_attributes
        .iter()
        .map(|attribute| &attribute.function)
        .chain(program.codegen_attributes.iter().map(|a| &a.function))
        .chain(program.effect_attributes.iter().map(|a| &a.function))
        .chain(program.trusted.iter().map(|a| &a.target))
        .chain(program.extern_counts.iter().map(|a| &a.target))
        .chain(program.c_layouts.iter().map(|a| &a.target))
        .chain(program.links.iter().map(|a| &a.target))
        .chain(program.weaks.iter().map(|a| &a.target))
        .chain(program.last_error.iter().map(|a| &a.target))
        .chain(program.returns_retained.iter().map(|a| &a.target))
        .chain(program.externs.iter().map(|declared| &declared.name))
        .chain(program.constants.iter().map(|declared| &declared.name));
    named.extend(attributes.map(|name| name.text.as_str()));
    named.extend(program.active_patterns.iter().map(|a| a.function.as_str()));
    let starts = &program.declaration_starts;
    let mut found = Vec::new();
    for (index, function) in program.functions.iter().enumerate() {
        let name = function.name.text.as_str();
        if !plain_name(name)
            || counts[name] != 1
            || named.contains(name)
            || function.exported
            || function.constant
            || !function.contracts.is_empty()
        {
            continue;
        }
        // From the start of the declaration (a doc comment included) to the end of the body. The
        // starts are in source order.
        let next = starts.partition_point(|start| *start <= function.name.span.start);
        let Some(&start) = next.checked_sub(1).and_then(|at| starts.get(at)) else {
            continue;
        };
        let end = function.body.span.end;
        if !(function.name.span.end <= function.body.span.start
            && function.body.span.start <= end
            && end <= text.len()
            && text.is_char_boundary(start)
            && text.is_char_boundary(end))
        {
            continue;
        }
        // `def f :: T` followed by `fn f x = ..` is two declarations; anything else between the
        // name and the body is another declaration, and the function stays.
        if starts.get(next + 1).is_some_and(|other| *other < end) {
            continue;
        }
        if warned.overlaps(start, end) {
            continue;
        }
        found.push((index, start..end));
    }
    found
}

/// The spans of the warnings in one source, for the question whether a declaration holds one.
#[derive(Default)]
struct Warned {
    /// The start of each span in ascending order, with the greatest end of the spans up to it.
    spans: Vec<(usize, usize)>,
}

impl Warned {
    fn new(mut spans: Vec<Span>) -> Self {
        spans.sort_unstable_by_key(|span| span.start);
        let mut greatest = 0;
        let spans = spans
            .iter()
            .map(|span| {
                greatest = greatest.max(span.end);
                (span.start, greatest)
            })
            .collect();
        Self { spans }
    }

    /// Whether a span starts before `end` and ends at `start` or after it.
    fn overlaps(&self, start: usize, end: usize) -> bool {
        let before = self.spans.partition_point(|(from, _)| *from < end);
        before
            .checked_sub(1)
            .is_some_and(|last| self.spans[last].1 >= start)
    }
}

/// A function that the plan leaves out, by its index in `Program::functions` and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Removed {
    pub(crate) index: u32,
    pub(crate) name: String,
}

/// The functions to leave out of each input (`None` for a source that is not a dependency's).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) removed: Vec<Option<Vec<Removed>>>,
}

impl Plan {
    /// Content digest of the removed-function set across all inputs, for keying resident
    /// incremental snapshots (`ResidentSnapshot`, PB29 Phase 4).
    pub(crate) fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.field("plan-v1", &(self.removed.len() as u64).to_le_bytes());
        for slot in &self.removed {
            match slot {
                None => hash.field("slot", &[0]),
                Some(list) => {
                    hash.field("slot", &[1]);
                    hash.field("len", &(list.len() as u64).to_le_bytes());
                    for item in list {
                        hash.field("idx", &item.index.to_le_bytes());
                        hash.field("name", item.name.as_bytes());
                    }
                }
            }
        }
        hash.finalize()
    }
}

thread_local! {
    static ACTIVE_PLAN: Cell<Option<[u8; 32]>> = const { Cell::new(None) };
}

/// Marks the active thread's analysis as using a reduced `Plan` with a specific digest, so PB11
/// resident snapshots isolate each reduction plan from full analyses and other plans (PB29 Phase 4).
pub(crate) struct PlanScope(Option<[u8; 32]>);

impl PlanScope {
    pub(crate) fn enter(plan: &Plan) -> Self {
        let digest = plan.digest();
        Self(ACTIVE_PLAN.with(|cell| cell.replace(Some(digest))))
    }
}

impl Drop for PlanScope {
    fn drop(&mut self) {
        ACTIVE_PLAN.with(|cell| cell.set(self.0));
    }
}

pub(crate) fn active_plan_digest() -> Option<[u8; 32]> {
    ACTIVE_PLAN.with(Cell::get)
}

/// Leaves the functions `removed` out of `program`. False when the program is not the one that
/// the plan was made for.
pub(crate) fn elide(program: &mut Program, removed: &[Removed]) -> bool {
    if !removed.iter().all(|function| {
        program
            .functions
            .get(function.index as usize)
            .is_some_and(|declared| declared.name.text == function.name)
    }) || !removed.is_sorted_by(|first, second| first.index < second.index)
    {
        return false;
    }
    let mut index = 0;
    let mut next = removed.iter().peekable();
    program.functions.retain(|_| {
        let leave_out = next.next_if(|removed| removed.index == index).is_some();
        index += 1;
        !leave_out
    });
    true
}

/// The last segment of a module's name or of a qualified name.
fn last_segment(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// Declarations and instances of one root module, tracked separately so own-module shadowing is
/// distinguished from cross-module lookups (PB52).
struct RootModule<'p> {
    types: BTreeSet<&'p str>,
    aliases: BTreeSet<&'p str>,
    classes: BTreeSet<&'p str>,
    instances: Vec<(&'p str, Option<&'p str>)>,
}

/// The root package's types, classes, aliases, and instances checked by `RootNames::owns`.
/// Under E30 package scoping, dependencies cannot resolve root names by spelling (PB52), so only
/// instance dispatch ownership is checked here.
#[derive(Default)]
struct RootNames<'p> {
    /// `(module_stem, class_name)` pairs declared by root modules.
    module_classes: BTreeSet<(&'p str, &'p str)>,
    /// Public non-alias types declared by root modules.
    public_types: BTreeSet<&'p str>,
    /// The type aliases, which may name a type of any package or shadow another root module's type.
    aliases: BTreeSet<&'p str>,
    /// Per-module declarations and instances.
    per_module: Vec<RootModule<'p>>,
}

/// The name at the head of an instance's type, as it is written.
fn head(ty: &TypeExpr) -> Option<&str> {
    match &ty.kind {
        TypeExprKind::Named(name) => Some(name),
        TypeExprKind::Apply(name, _) => Some(&name.text),
        TypeExprKind::Regions(inner, _) => head(inner),
        _ => None,
    }
}

/// Whether `name` has no module or namespace before it.
fn unqualified(name: &str) -> bool {
    !name.contains(['.', ':'])
}

/// The bare module names of the loaded standard library sources.
fn std_module_names<'a>(inputs: &'a [SourceInput<'_>]) -> BTreeSet<&'a str> {
    inputs
        .iter()
        .filter(|input| input.origin == ModuleOrigin::Std)
        .filter_map(|input| crate::stdlib::module_name(input.path))
        .collect()
}

impl<'p> RootNames<'p> {
    fn add(&mut self, name: &'p str, program: &'p Program) {
        let stem = last_segment(name);
        let own_aliases: BTreeSet<&'p str> = program
            .type_aliases
            .iter()
            .map(|declared| declared.name.text.as_str())
            .collect();
        self.aliases.extend(own_aliases.iter().copied());
        let mut own_types = BTreeSet::new();
        for (decl_name, visibility) in program
            .extern_types
            .iter()
            .map(|d| (d.name.text.as_str(), d.visibility))
            .chain(
                program
                    .extern_interfaces
                    .iter()
                    .map(|d| (d.name.text.as_str(), d.visibility)),
            )
            .chain(
                program
                    .extern_classes
                    .iter()
                    .map(|d| (d.name.text.as_str(), d.visibility)),
            )
            .chain(
                program
                    .extern_protocols
                    .iter()
                    .map(|d| (d.name.text.as_str(), d.visibility)),
            )
            .chain(
                program
                    .records
                    .iter()
                    .map(|d| (d.name.text.as_str(), d.visibility)),
            )
            .chain(
                program
                    .unions
                    .iter()
                    .map(|d| (d.name.text.as_str(), d.visibility)),
            )
        {
            own_types.insert(decl_name);
            if visibility == Visibility::Public {
                self.public_types.insert(decl_name);
            }
        }
        let own_classes: BTreeSet<&'p str> = program
            .classes
            .iter()
            .map(|declared| declared.name.text.as_str())
            .collect();
        for &class in &own_classes {
            self.module_classes.insert((stem, class));
        }
        let instances = program
            .instances
            .iter()
            .map(|instance| (instance.class.text.as_str(), head(&instance.ty)))
            .collect();
        self.per_module.push(RootModule {
            types: own_types,
            aliases: own_aliases,
            classes: own_classes,
            instances,
        });
    }

    /// Whether an instance in `module` is for a class or a type that only the root package can
    /// mean (PB52):
    /// 1. An unqualified non-alias type declared in the same root module always shadows.
    /// 2. An unqualified class declared in the same root module always shadows.
    /// 3. A cross-module root class (`Module.Class` or `Ns::Module.Class`) or public non-alias
    ///    type is accepted only when neither a loaded `std` module nor any dependency source
    ///    matches that module stem or type name, and a class matches its declaring module stem.
    fn owns(
        &self,
        module: &RootModule<'p>,
        class: &str,
        ty: Option<&str>,
        words: &HashMap<&str, u32>,
        std_modules: &BTreeSet<&str>,
    ) -> bool {
        if ty.is_some_and(|ty| {
            unqualified(ty) && module.types.contains(ty) && !module.aliases.contains(ty)
        }) {
            return true;
        }
        if unqualified(class) && module.classes.contains(class) {
            return true;
        }
        let name = last_segment(class);
        let class_module = class[..class.len() - name.len()].trim_end_matches(['.', ':']);
        if !class_module.is_empty() {
            let stem = last_segment(class_module);
            if self.module_classes.contains(&(stem, name))
                && !std_modules.contains(stem)
                && !words.contains_key(stem)
            {
                return true;
            }
        }
        ty.is_some_and(|ty| {
            unqualified(ty)
                && self.public_types.contains(ty)
                && !self.aliases.contains(ty)
                && !std_modules.contains(ty)
                && !words.contains_key(ty)
        })
    }

    /// Returns an empty set when every root instance is guaranteed root-owned (`owns`), or `None`
    /// when a root instance could dispatch to a dependency or `std` class and type. Under E30,
    /// name spelling alone cannot reach root declarations (PB52).
    fn spelled(
        &self,
        words: &HashMap<&str, u32>,
        std_modules: &BTreeSet<&str>,
    ) -> Option<BTreeSet<u32>> {
        self.per_module
            .iter()
            .all(|module| {
                module
                    .instances
                    .iter()
                    .all(|(class, ty)| self.owns(module, class, *ty, words, std_modules))
            })
            .then(BTreeSet::new)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FunctionSummary {
    /// The index in `Program::functions`.
    index: u32,
    name: u32,
    /// The words of the declaration, sorted.
    words: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourceSummary {
    /// The last segment of the module's name, which qualifies its functions.
    stem: u32,
    /// The words of the text outside the functions that may be left out, sorted.
    remainder: Vec<u32>,
    /// The functions that may be left out, in the order of the program.
    functions: Vec<FunctionSummary>,
}

/// What a full analysis recorded about the dependency sources of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    root_world: [u8; 32],
    counts: [u64; COUNTERS],
    /// Whole-program build traits (`llvm::program_build_flags`) of the recorded full analysis,
    /// or `None` when recorded from a resident check-only shell without function bodies (PB28).
    build_flags: Option<u32>,
    words: Vec<String>,
    /// The names after `#` in the dependency and std sources, sorted.
    globals: Vec<u32>,
    /// One for each dependency source, in the order of the inputs.
    sources: Vec<SourceSummary>,
    /// The fingerprints of the warnings in dependency sources, sorted.
    warnings: Vec<[u8; 32]>,
}

/// A text that the analysis keeps: the dependency module that holds it, if one does, and its words.
type Unit<'s> = (Option<usize>, std::borrow::Cow<'s, [u32]>);

/// Keeps a function of `summary`, whose words are then read too.
fn keep<'s>(
    summary: &'s Summary,
    source: usize,
    function: usize,
    kept: &mut [Vec<bool>],
    pending: &mut Vec<Unit<'s>>,
) {
    if !std::mem::replace(&mut kept[source][function], true) {
        pending.push((
            Some(source),
            std::borrow::Cow::Borrowed(
                summary.sources[source].functions[function].words.as_slice(),
            ),
        ));
    }
}

#[derive(Default)]
struct Interner {
    ids: HashMap<String, u32>,
    words: Vec<String>,
}

impl Interner {
    fn intern(&mut self, word: &str) -> u32 {
        if let Some(id) = self.ids.get(word) {
            return *id;
        }
        let id = self.words.len() as u32;
        self.words.push(word.to_owned());
        self.ids.insert(word.to_owned(), id);
        id
    }

    fn set(&mut self, text: &str) -> Vec<u32> {
        let mut ids = BTreeSet::new();
        words(text, |word, _| {
            ids.insert(self.intern(word));
        });
        ids.into_iter().collect()
    }
}

/// Adds every span of `diagnostic` to the spans of its source in `found`.
fn spans_by_source(diagnostic: &Diagnostic, found: &mut [Vec<Span>]) {
    let mut push = |span: Span| {
        if let Some(spans) = span.source.and_then(|source| found.get_mut(source)) {
            spans.push(span);
        }
    };
    push(diagnostic.span);
    for related in &diagnostic.related {
        push(related.span);
    }
    for fix in &diagnostic.fixes {
        for edit in &fix.edits {
            push(edit.span);
        }
    }
}

impl Summary {
    /// The summary of a full analysis that passed: `programs` holds the module name and the
    /// whole program of each input, `warnings` the warnings of the analysis, `root_world` the
    /// hash of the root interfaces, and `counts` the whole-program counts. `None` when a
    /// dependency source has a warning without a source, which no later analysis could match.
    pub(crate) fn build<'p>(
        inputs: &[SourceInput<'_>],
        programs: impl IntoIterator<Item = (&'p str, &'p Program)>,
        warnings: &[Diagnostic],
        root_world: [u8; 32],
        counts: [u64; COUNTERS],
        build_flags: Option<u32>,
    ) -> Option<Self> {
        let mut interner = Interner::default();
        let mut globals = BTreeSet::new();
        let mut sources = Vec::new();
        let dependency: Vec<bool> = inputs.iter().map(is_dependency).collect();
        let mut recorded = Vec::new();
        for warning in warnings {
            match warning.span.source {
                Some(source) if dependency.get(source).copied().unwrap_or(false) => {
                    recorded.push(fingerprint(warning));
                }
                Some(_) => {}
                // A warning without a source cannot be told from one of the reduction.
                None => return None,
            }
        }
        recorded.sort_unstable();
        let mut warned = vec![Vec::new(); inputs.len()];
        for warning in warnings {
            spans_by_source(warning, &mut warned);
        }
        let warned: Vec<Warned> = warned.into_iter().map(Warned::new).collect();
        for (source, (input, (name, program))) in inputs.iter().zip(programs).enumerate() {
            if input.origin == ModuleOrigin::Std || is_dependency(input) {
                words(input.text, |word, member| {
                    if member {
                        globals.insert(interner.intern(word));
                    }
                });
            }
            if !is_dependency(input) {
                continue;
            }
            let functions = removable(program, input.text, &warned[source]);
            let mut remainder = String::with_capacity(input.text.len());
            let mut at = 0;
            let mut summaries = Vec::with_capacity(functions.len());
            for (index, range) in functions {
                // The declarations follow one another; one that does not stays in the remainder.
                if range.start < at {
                    continue;
                }
                remainder.push_str(&input.text[at..range.start]);
                remainder.push('\n');
                at = range.end;
                summaries.push(FunctionSummary {
                    index: index as u32,
                    name: interner.intern(&program.functions[index].name.text),
                    words: interner.set(&input.text[range]),
                });
            }
            remainder.push_str(&input.text[at..]);
            sources.push(SourceSummary {
                stem: interner.intern(name.rsplit('.').next().unwrap_or(name)),
                remainder: interner.set(&remainder),
                functions: summaries,
            });
        }
        Some(Self {
            root_world,
            counts,
            build_flags,
            words: interner.words,
            globals: globals.into_iter().collect(),
            sources,
            warnings: recorded,
        })
    }

    /// Whether the recorded counts reach a limit by themselves, so that no reduced analysis can be
    /// taken. The bodies of the root are part of the counts: a full analysis counts again.
    pub(crate) fn at_a_limit(&self) -> bool {
        limits()
            .iter()
            .zip(&self.counts)
            .any(|(limit, count)| count >= limit)
    }

    /// Whether the summary was recorded with these root interfaces.
    pub(crate) fn matches_root(&self, root_world: &[u8; 32]) -> bool {
        self.root_world == *root_world
    }

    /// The functions that an analysis of `inputs` may leave out: every one that no kept text can
    /// name. `roots` holds the module name and the program of each source of the root package.
    /// `None` when the summary does not describe these inputs, or a text of a dependency could
    /// reach the code of the root package.
    pub(crate) fn plan<'p>(
        &self,
        inputs: &[SourceInput<'_>],
        roots: impl IntoIterator<Item = (&'p str, &'p Program)>,
    ) -> Option<Plan> {
        let dependencies: Vec<usize> = (0..inputs.len())
            .filter(|index| is_dependency(&inputs[*index]))
            .collect();
        if dependencies.len() != self.sources.len() {
            return None;
        }
        let ids: HashMap<&str, u32> = self
            .words
            .iter()
            .enumerate()
            .map(|(id, word)| (word.as_str(), id as u32))
            .collect();
        let mut root = RootNames::default();
        for (name, program) in roots {
            root.add(name, program);
        }
        let std_modules = std_module_names(inputs);
        let spelled = root.spelled(&ids, &std_modules)?;
        // The functions by their name alone (a member constraint names any of them), by their
        // source (a bare name is a function of its own module), and by the name of their module.
        let mut by_name: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
        let mut local: HashMap<(usize, u32), usize> = HashMap::new();
        let mut qualified: HashMap<(u32, u32), Vec<(usize, usize)>> = HashMap::new();
        for (source, summary) in self.sources.iter().enumerate() {
            for (function, entry) in summary.functions.iter().enumerate() {
                by_name
                    .entry(entry.name)
                    .or_default()
                    .push((source, function));
                local.insert((source, entry.name), function);
                qualified
                    .entry((summary.stem, entry.name))
                    .or_default()
                    .push((source, function));
            }
        }
        let stems: BTreeSet<u32> = self.sources.iter().map(|summary| summary.stem).collect();
        let mut kept: Vec<Vec<bool>> = self
            .sources
            .iter()
            .map(|summary| vec![false; summary.functions.len()])
            .collect();
        let mut pending: Vec<Unit<'_>> = Vec::new();
        let mut globals: BTreeSet<u32> = self.globals.iter().copied().collect();
        for input in inputs.iter().filter(|input| is_root(input)) {
            let mut unit = BTreeSet::new();
            words(input.text, |word, member| {
                if let Some(id) = ids.get(word) {
                    unit.insert(*id);
                    if member {
                        globals.insert(*id);
                    }
                }
            });
            pending.push((None, std::borrow::Cow::Owned(unit.into_iter().collect())));
        }
        for (source, summary) in self.sources.iter().enumerate() {
            pending.push((
                Some(source),
                std::borrow::Cow::Borrowed(summary.remainder.as_slice()),
            ));
        }
        for name in &globals {
            for &(source, function) in by_name.get(name).into_iter().flatten() {
                keep(self, source, function, &mut kept, &mut pending);
            }
        }
        let reaching = self.reaching(&spelled, &globals)?;
        let _ = reaching.is_empty();
        for (source, function) in reaching {
            keep(self, source, function, &mut kept, &mut pending);
        }
        while let Some((own, unit)) = pending.pop() {
            let spelled: Vec<u32> = unit
                .iter()
                .copied()
                .filter(|word| stems.contains(word))
                .collect();
            for word in unit.iter() {
                // Bare in its own module, or in a text that also spells the module's name.
                if let Some(own) = own
                    && let Some(&function) = local.get(&(own, *word))
                {
                    keep(self, own, function, &mut kept, &mut pending);
                }
                for stem in &spelled {
                    for &(source, function) in qualified.get(&(*stem, *word)).into_iter().flatten()
                    {
                        keep(self, source, function, &mut kept, &mut pending);
                    }
                }
            }
        }
        let mut removed = vec![None; inputs.len()];
        for ((index, summary), kept) in dependencies.into_iter().zip(&self.sources).zip(kept) {
            removed[index] = Some(
                summary
                    .functions
                    .iter()
                    .zip(kept)
                    .filter(|(_, kept)| !kept)
                    .map(|(function, _)| {
                        Some(Removed {
                            index: function.index,
                            name: self.words.get(function.name as usize)?.clone(),
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
            );
        }
        Some(Plan { removed })
    }

    /// The `(input_index, function_name)` pairs of removable dependency functions that can reach
    /// declarations of the root package (`Summary::reaching`, PB27 Phase 3 / PB29 Phase 2), or
    /// `None` when a text outside removable functions can reach the root package.
    pub(crate) fn reaching_names<'p>(
        &self,
        inputs: &[SourceInput<'_>],
        roots: impl IntoIterator<Item = (&'p str, &'p Program)>,
    ) -> Option<Vec<(usize, String)>> {
        let dependencies: Vec<usize> = (0..inputs.len())
            .filter(|index| is_dependency(&inputs[*index]))
            .collect();
        if dependencies.len() != self.sources.len() {
            return None;
        }
        let ids: HashMap<&str, u32> = self
            .words
            .iter()
            .enumerate()
            .map(|(id, word)| (word.as_str(), id as u32))
            .collect();
        let mut root = RootNames::default();
        for (name, program) in roots {
            root.add(name, program);
        }
        let std_modules = std_module_names(inputs);
        let spelled = root.spelled(&ids, &std_modules)?;
        let mut globals: BTreeSet<u32> = self.globals.iter().copied().collect();
        for input in inputs.iter().filter(|input| is_root(input)) {
            words(input.text, |word, member| {
                if member && let Some(id) = ids.get(word) {
                    globals.insert(*id);
                }
            });
        }
        let reaching = self.reaching(&spelled, &globals)?;
        reaching
            .into_iter()
            .map(|(source, function)| {
                let input_index = *dependencies.get(source)?;
                let name_id = self.sources.get(source)?.functions.get(function)?.name;
                let name = self.words.get(name_id as usize)?.clone();
                Some((input_index, name))
            })
            .collect()
    }

    /// The functions whose check could depend on the bodies of the root package, when the texts of
    /// the dependencies spell the names `spelled` of the root: a function whose text spells one,
    /// and every function whose text can name such a function, in turn (PB27 Phase 3). They stay
    /// in the analysis, so that a function that is left out reaches none of them by a name.
    /// `None` when a function could reach one without naming it: a text outside the functions
    /// that may be left out spells a name of the root or can name one of these functions (the
    /// body of an instance method or a constant is reached by dispatch or by a type), or a member
    /// constraint (`globals`) has the name of one of them.
    fn reaching(
        &self,
        spelled: &BTreeSet<u32>,
        globals: &BTreeSet<u32>,
    ) -> Option<Vec<(usize, usize)>> {
        let has = |words: &[u32], word: u32| words.binary_search(&word).is_ok();
        let touches = |words: &[u32]| spelled.iter().any(|word| has(words, *word));
        if spelled.is_empty() {
            return Some(Vec::new());
        }
        if self.sources.iter().any(|source| touches(&source.remainder)) {
            return None;
        }
        let mut reached: Vec<Vec<bool>> = self
            .sources
            .iter()
            .map(|source| vec![false; source.functions.len()])
            .collect();
        let mut found = Vec::new();
        for (source, summary) in self.sources.iter().enumerate() {
            for (function, entry) in summary.functions.iter().enumerate() {
                if touches(&entry.words) {
                    reached[source][function] = true;
                    found.push((source, function));
                }
            }
        }
        if found.is_empty() {
            return Some(found);
        }
        // The functions by the names of functions that their texts spell.
        let names: BTreeSet<u32> = self
            .sources
            .iter()
            .flat_map(|source| source.functions.iter().map(|function| function.name))
            .collect();
        let mut spellers: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
        for (source, summary) in self.sources.iter().enumerate() {
            for (function, entry) in summary.functions.iter().enumerate() {
                for word in entry.words.iter().filter(|word| names.contains(word)) {
                    spellers.entry(*word).or_default().push((source, function));
                }
            }
        }
        let mut next = 0;
        while let Some(&(source, function)) = found.get(next) {
            next += 1;
            let name = self.sources[source].functions[function].name;
            let stem = self.sources[source].stem;
            if globals.contains(&name) {
                return None;
            }
            // Bare in its own module, or in a text that also spells the module's name (`plan`).
            let names_it = |other: usize, words: &[u32]| {
                has(words, name) && (other == source || has(words, stem))
            };
            if self
                .sources
                .iter()
                .enumerate()
                .any(|(other, summary)| names_it(other, &summary.remainder))
            {
                return None;
            }
            for &(other, caller) in spellers.get(&name).into_iter().flatten() {
                if !reached[other][caller]
                    && names_it(other, &self.sources[other].functions[caller].words)
                {
                    reached[other][caller] = true;
                    found.push((other, caller));
                }
            }
        }
        Some(found)
    }

    /// The warnings of the full analysis, given those of the reduced analysis of `inputs` that
    /// counted `reduced`: the warnings in dependency sources are kept only when the summary
    /// records them. `None` when the reduced analysis cannot stand for the full one: a recorded
    /// warning is missing, a warning that is not recorded is not an unused private declaration,
    /// or the full analysis could reach a whole-program limit.
    pub(crate) fn accept(
        &self,
        inputs: &[SourceInput<'_>],
        warnings: Vec<Diagnostic>,
        reduced: &[u64; COUNTERS],
        build_flags: Option<u32>,
    ) -> Option<Vec<Diagnostic>> {
        if let Some(flags) = build_flags
            && self.build_flags != Some(flags)
        {
            return None;
        }
        if !within_limits(reduced, &self.counts) {
            return None;
        }
        let mut found = Vec::new();
        let mut kept = Vec::with_capacity(warnings.len());
        for warning in warnings {
            // A warning without a source could be one that only the reduction causes.
            let source = warning.span.source?;
            if !inputs.get(source).is_some_and(is_dependency) {
                kept.push(warning);
                continue;
            }
            let print = fingerprint(&warning);
            if self.warnings.binary_search(&print).is_ok() {
                found.push(print);
                kept.push(warning);
            } else if !unused_private(&warning) {
                // Not one that the reduction alone causes: the edit of the root may have.
                return None;
            }
        }
        found.sort_unstable();
        (found == self.warnings).then_some(kept)
    }

    /// Whether the errors of the reduced analysis of `inputs`, which counted `reduced`, are those
    /// of the full analysis (PB27 Phase 4). The functions that were left out passed the recorded
    /// analysis and do not depend on the bodies of the root, so the full analysis reports the
    /// same errors when every one of them is in a source of the root package, none of them comes
    /// with a search of the functions of the program (`searches_functions`: the reduced analysis
    /// searches fewer), all of them were collected, and the full analysis stays under the
    /// whole-program limits. The summaries of every function are compared only when the reduced
    /// analysis came to the passes that decide them (`Counter::EffectChecks`): one that failed
    /// before them stands for a full analysis that fails at the same point.
    pub(crate) fn accept_errors(
        &self,
        inputs: &[SourceInput<'_>],
        errors: &crate::diagnostic::DiagnosticSet,
        reduced: &[u64; COUNTERS],
    ) -> bool {
        !errors.omitted_is_lower_bound
            && under_limits(reduced, &self.counts)
            && (reduced[Counter::EffectChecks as usize] == 0
                || same_summaries(reduced, &self.counts))
            && errors.diagnostics.iter().all(|error| {
                !searches_functions(error)
                    && error
                        .span
                        .source
                        .and_then(|source| inputs.get(source))
                        .is_some_and(is_root)
            })
    }

    /// The file of the summary for `key` written by the compiler `identity`.
    pub(crate) fn encode(&self, identity: &[u8; 32], key: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&SUMMARY_FORMAT.to_le_bytes());
        out.extend_from_slice(identity);
        out.extend_from_slice(key);
        out.extend_from_slice(&self.root_world);
        for count in &self.counts {
            out.extend_from_slice(&count.to_le_bytes());
        }
        out.extend_from_slice(
            &self
                .build_flags
                .unwrap_or(BUILD_FLAGS_UNKNOWN)
                .to_le_bytes(),
        );
        let number = |out: &mut Vec<u8>, value: usize| {
            out.extend_from_slice(&(value as u32).to_le_bytes());
        };
        let list = |out: &mut Vec<u8>, values: &[u32]| {
            number(out, values.len());
            for value in values {
                out.extend_from_slice(&value.to_le_bytes());
            }
        };
        number(&mut out, self.words.len());
        for word in &self.words {
            number(&mut out, word.len());
            out.extend_from_slice(word.as_bytes());
        }
        list(&mut out, &self.globals);
        number(&mut out, self.sources.len());
        for source in &self.sources {
            number(&mut out, source.stem as usize);
            list(&mut out, &source.remainder);
            number(&mut out, source.functions.len());
            for function in &source.functions {
                number(&mut out, function.index as usize);
                number(&mut out, function.name as usize);
                list(&mut out, &function.words);
            }
        }
        number(&mut out, self.warnings.len());
        for warning in &self.warnings {
            out.extend_from_slice(warning);
        }
        let mut hash = Sha256::new();
        hash.update(&out);
        out.extend_from_slice(&hash.finalize());
        out
    }

    /// Reads a file that `encode` wrote for `identity` and `key`. `None` for any other bytes.
    pub(crate) fn decode(bytes: &[u8], identity: &[u8; 32], key: &[u8; 32]) -> Option<Self> {
        if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES || bytes.len() as u64 > MAX_SUMMARY_BYTES {
            return None;
        }
        let (body, checksum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
        if &body[..8] != MAGIC
            || body[8..12] != SUMMARY_FORMAT.to_le_bytes()
            || &body[12..44] != identity
            || &body[44..76] != key
        {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(body);
        if hash.finalize()[..] != *checksum {
            return None;
        }
        let mut reader = Reader {
            bytes: &body[HEADER_BYTES..],
        };
        let root_world = reader.hash()?;
        let mut counts = [0u64; COUNTERS];
        for count in &mut counts {
            *count = u64::from_le_bytes(reader.take(8)?.try_into().ok()?);
        }
        let raw_flags = reader.number()?;
        let build_flags = (raw_flags != BUILD_FLAGS_UNKNOWN).then_some(raw_flags);
        let word_count = reader.count(4)?;
        let mut words = Vec::with_capacity(word_count);
        for _ in 0..word_count {
            let length = reader.count(1)?;
            words.push(std::str::from_utf8(reader.take(length)?).ok()?.to_owned());
        }
        let word = |id: u32| ((id as usize) < words.len()).then_some(id);
        let globals = reader.list(&word)?;
        let source_count = reader.count(12)?;
        let mut sources = Vec::with_capacity(source_count);
        for _ in 0..source_count {
            let stem = word(reader.number()?)?;
            let remainder = reader.list(&word)?;
            let function_count = reader.count(12)?;
            let mut functions = Vec::with_capacity(function_count);
            for _ in 0..function_count {
                functions.push(FunctionSummary {
                    index: reader.number()?,
                    name: word(reader.number()?)?,
                    words: reader.list(&word)?,
                });
            }
            sources.push(SourceSummary {
                stem,
                remainder,
                functions,
            });
        }
        let warning_count = reader.count(32)?;
        let mut warnings = Vec::with_capacity(warning_count);
        for _ in 0..warning_count {
            warnings.push(reader.hash()?);
        }
        if !reader.bytes.is_empty() || !warnings.is_sorted() {
            return None;
        }
        Some(Self {
            root_world,
            counts,
            build_flags,
            words,
            globals,
            sources,
            warnings,
        })
    }

    /// How many functions the summary lets an analysis leave out at most.
    #[cfg(test)]
    fn candidates(&self) -> usize {
        self.sources
            .iter()
            .map(|source| source.functions.len())
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StdRefs {
    /// Bare lowercase identifiers spelled in code (same-module calls).
    locals: Vec<u32>,
    /// Qualified `(module_stem, member_name)` pairs from `Module.member` in code.
    qualified: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StdFunctionSummary {
    index: u32,
    name: u32,
    refs: StdRefs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StdSourceSummary {
    stem: u32,
    remainder: StdRefs,
    functions: Vec<StdFunctionSummary>,
}

/// Compiler-shared summary of an embedded `std` module tuple (PB36).
///
/// Embedded `std` sources never resolve user declarations (GUIDE D-07) and never emit warnings,
/// so a single cached file `<cache>/frontend/std-<key>.tzs` (keyed by compiler identity and the
/// loaded embedded `std` module paths) lets every single-shot CLI command (`check`, `build`,
/// `run`, `test`) skip type-checking and specialization of unreachable `std` function bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StdSummary {
    /// Project-independent upper bounds of the `std`-only slice on whole-program counters.
    counts: [u64; COUNTERS],
    words: Vec<String>,
    /// Names after `#` in embedded `std` sources, sorted.
    globals: Vec<u32>,
    /// One per embedded `std` source in `inputs[first_std..]`.
    sources: Vec<StdSourceSummary>,
}

/// The key of the compiler-shared embedded `std` summary for `std_inputs` (PB36).
/// `identity` already covers the compiler binary and its embedded `stdlib::SOURCES`.
pub(crate) fn std_summary_key(identity: &[u8; 32], std_inputs: &[SourceInput<'_>]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("std-summary", &STD_SUMMARY_FORMAT.to_le_bytes());
    hash.field("identity", identity);
    hash.field("sources", &(std_inputs.len() as u64).to_le_bytes());
    for input in std_inputs {
        hash.field("path", input.path.as_bytes());
    }
    hash.finalize()
}

/// `std` `.tz` functions that compiler passes (`exceptions`, `derive`, `checker_expr`, `control`,
/// `polymorph/classes`, `anonymous_union`) may synthesize calls to without user text spelling them.
fn is_std_pinned(module: &str, name: &str) -> bool {
    match module {
        "Exception" => name == "of_code",
        "BigInt" => name == "make",
        "Map" => name == "__try_at",
        "Arena" => matches!(name, "at" | "at_mut" | "get" | "reserve" | "put"),
        "Gen" => matches!(name, "constant" | "map" | "one_of" | "pair"),
        "Channel" | "ReceiveOnly" => name == "receive",
        "Json" => matches!(
            name,
            "__encode_into_default"
                | "__decode_from_default"
                | "peek_kind"
                | "reject_kind"
                | "begin_decode_object"
                | "begin_decode_union"
                | "begin_object"
                | "case_index"
                | "close_object_into"
                | "decode_field"
                | "decode_payload"
                | "decode_slot"
                | "decode_union_case"
                | "decode_union_tag"
                | "empty_object_into"
                | "encode_case"
                | "encode_field"
                | "encode_tag"
                | "end_object"
                | "expect_object"
                | "find_key_in_table"
                | "find_key_utf16"
                | "find_union_key_in_table"
                | "find_union_key_utf16"
                | "finish_slot"
                | "finish_slot_utf16"
                | "keep_error"
                | "key_equals"
                | "key_equals_utf16"
                | "next_object_key"
                | "object_error"
                | "object_failed"
                | "skip_unknown_field"
                | "union_error"
                | "union_failed"
                | "union_key_equals"
                | "union_key_equals_utf16"
                | "unknown_union_case"
                | "write_case_into"
                | "write_field_into"
                | "write_raw_into"
        ),
        _ => false,
    }
}

/// Checks the additive whole-program limits for a `std`-reduced analysis: `DeviceBackends` is
/// exempt because `gpu_devices::constructed_backends` inspects only user functions and
/// `StdSummary::plan` keeps `Gpu.*_on` whenever any non-CPU backend or `Gpu` is named.
fn under_std_limits(reduced: &[u64; COUNTERS], std_bounds: &[u64; COUNTERS]) -> bool {
    let device_slot = Counter::DeviceBackends as usize;
    limits()
        .iter()
        .enumerate()
        .zip(reduced.iter().zip(std_bounds))
        .all(|((slot, limit), (reduced, bound))| {
            slot == device_slot || reduced.saturating_add(*bound) < *limit
        })
}

/// Identifier text of a lexed token when it can name a module or member (plain `Ident` or a
/// keyword that Tsuzuri allows as a member name, such as `Set.union` or `Slice.to`).
fn token_word<'t>(token: &'t crate::syntax::Token, text: &'t str) -> Option<&'t str> {
    use crate::syntax::TokenKind;
    match &token.kind {
        TokenKind::Ident(name) => Some(name.as_str()),
        TokenKind::DocComment(_)
        | TokenKind::TypeVariable(_)
        | TokenKind::Integer(_)
        | TokenKind::BigInteger(_)
        | TokenKind::Float(_)
        | TokenKind::String(_)
        | TokenKind::ByteString(_)
        | TokenKind::ScalarString(_)
        | TokenKind::InterpolationStart(_)
        | TokenKind::InterpolationMiddle(_)
        | TokenKind::InterpolationEnd(_)
        | TokenKind::Char(_)
        | TokenKind::Utf8Char(_) => None,
        _ => {
            let slice = text.get(token.span.start..token.span.end)?;
            (!slice.is_empty()
                && !slice.as_bytes()[0].is_ascii_digit()
                && slice
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
            .then_some(slice)
        }
    }
}

/// Collects exact code-only local and qualified references from `tokens` (skipping doc comments
/// and plain string literals, while keeping identifiers inside interpolated string holes).
fn collect_std_refs(
    tokens: &[crate::syntax::Token],
    text: &str,
    interner: &mut Interner,
    globals: &mut BTreeSet<u32>,
) -> StdRefs {
    use crate::syntax::TokenKind;
    let mut locals = BTreeSet::new();
    let mut qualified = BTreeSet::new();
    for (i, token) in tokens.iter().enumerate() {
        if token.kind == TokenKind::Question
            && (tokens
                .get(i + 1)
                .is_some_and(|next| next.kind == TokenKind::LeftBracket)
                || (tokens
                    .get(i + 1)
                    .is_some_and(|next| next.kind == TokenKind::At)
                    && tokens
                        .get(i + 2)
                        .is_some_and(|next| next.kind == TokenKind::LeftBracket)))
        {
            qualified.insert((interner.intern("List"), interner.intern("try_item")));
            qualified.insert((interner.intern("HashMap"), interner.intern("__try_at")));
            continue;
        }
        let prev_is_dot = i > 0 && tokens[i - 1].kind == TokenKind::Dot;
        let prev_is_hash = i > 0 && tokens[i - 1].kind == TokenKind::Hash;
        if prev_is_hash {
            if let Some(word) = token_word(token, text) {
                globals.insert(interner.intern(word));
            }
            continue;
        }
        if let TokenKind::Ident(ident) = &token.kind {
            if ident == "HashMap" {
                qualified.insert((interner.intern("HashMap"), interner.intern("__try_at")));
            }
            if ident.as_bytes()[0].is_ascii_uppercase()
                && tokens
                    .get(i + 1)
                    .is_some_and(|next| next.kind == TokenKind::Dot)
                && let Some(member) = tokens.get(i + 2).and_then(|next| token_word(next, text))
                && (member.as_bytes()[0].is_ascii_lowercase() || member.as_bytes()[0] == b'_')
            {
                qualified.insert((interner.intern(ident), interner.intern(member)));
            } else if !prev_is_dot
                && (ident.as_bytes()[0].is_ascii_lowercase() || ident.as_bytes()[0] == b'_')
            {
                locals.insert(interner.intern(ident));
            }
        } else if !prev_is_dot
            && matches!(
                token.kind,
                TokenKind::Union
                    | TokenKind::To
                    | TokenKind::In
                    | TokenKind::New
                    | TokenKind::Yield
            )
            && let Some(word) = token_word(token, text)
        {
            locals.insert(interner.intern(word));
        }
    }
    StdRefs {
        locals: locals.into_iter().collect(),
        qualified: qualified.into_iter().collect(),
    }
}

/// Worklist item while solving `StdSummary` reachability.
enum StdWork<'s> {
    /// A non-std (user/dependency) unit: its words can match `Module.func` whenever both the
    /// module stem and the function name appear in the unit.
    External(Vec<u32>),
    /// Code-only references from a `std` source `source` (exact same-module `locals` and
    /// cross-module `qualified` pairs).
    Std(usize, &'s StdRefs),
}

/// Keeps a function of `StdSummary`, queuing its exact code references.
fn keep_std<'s>(
    summary: &'s StdSummary,
    source: usize,
    function: usize,
    kept: &mut [Vec<bool>],
    pending: &mut Vec<StdWork<'s>>,
) {
    if !std::mem::replace(&mut kept[source][function], true) {
        pending.push(StdWork::Std(
            source,
            &summary.sources[source].functions[function].refs,
        ));
    }
}

/// If the token slice of a top-level declaration is a signature-only `def` header
/// (`[private|pure|const|export]* def [rec|and]? <name> ...` with no `=` body), returns `<name>`.
fn def_header_name<'t>(tokens: &'t [crate::syntax::Token], text: &'t str) -> Option<&'t str> {
    use crate::syntax::TokenKind;
    let mut iter = tokens.iter().peekable();
    while let Some(tok) = iter.peek() {
        if matches!(
            tok.kind,
            TokenKind::Private | TokenKind::Export | TokenKind::Const
        ) || matches!(&tok.kind, TokenKind::Ident(w) if w == "pure")
        {
            iter.next();
        } else {
            break;
        }
    }
    if !matches!(iter.next().map(|t| &t.kind), Some(TokenKind::Def)) {
        return None;
    }
    if matches!(
        iter.peek().map(|t| &t.kind),
        Some(TokenKind::Rec | TokenKind::And)
    ) {
        iter.next();
    }
    let name_tok = iter.next()?;
    let name = token_word(name_tok, text)?;
    let mut saw_double_colon = false;
    for tok in iter {
        match tok.kind {
            TokenKind::DoubleColon => saw_double_colon = true,
            TokenKind::Equal => return None,
            _ => {}
        }
    }
    saw_double_colon.then_some(name)
}

impl StdSummary {
    /// Builds the compiler-shared summary for the embedded `std` suffix `std_inputs` from a
    /// passing full analysis whose checked module is `module`.
    pub(crate) fn build<'p>(
        std_inputs: &[SourceInput<'_>],
        std_programs: impl IntoIterator<Item = (&'p str, &'p Program)>,
    ) -> Self {
        let mut interner = Interner::default();
        let mut globals = BTreeSet::new();
        let mut sources = Vec::with_capacity(std_inputs.len());
        let no_warnings = Warned::default();
        let mut removable_total_fns = 0u64;
        let mut removable_total_body_bytes = 0u64;
        for (input, (name, program)) in std_inputs.iter().zip(std_programs) {
            let functions = removable(program, input.text, &no_warnings);
            let mut ranges: Vec<(usize, std::ops::Range<usize>)> =
                Vec::with_capacity(functions.len());
            let mut removable_by_name: HashMap<&str, usize> = HashMap::new();
            let mut at = 0;
            for (index, range) in functions {
                let func = &program.functions[index];
                if range.start < at || is_std_pinned(name, &func.name.text) {
                    continue;
                }
                at = range.end;
                removable_total_fns += 1;
                removable_total_body_bytes = removable_total_body_bytes
                    .saturating_add(func.body.span.end.saturating_sub(func.body.span.start) as u64);
                removable_by_name.insert(func.name.text.as_str(), ranges.len());
                ranges.push((index, range));
            }
            let (tokens, _) = crate::lexer::lex_all(input.text, crate::syntax::Edition::LATEST);
            let mut remainder_tokens = Vec::new();
            let mut fn_tokens: Vec<Vec<crate::syntax::Token>> =
                (0..ranges.len()).map(|_| Vec::new()).collect();
            let starts = &program.declaration_starts;
            let mut decl_idx = 0usize;
            let mut decl_buf: Vec<crate::syntax::Token> = Vec::new();
            let flush_decl =
                |decl_buf: &mut Vec<crate::syntax::Token>,
                 remainder_tokens: &mut Vec<crate::syntax::Token>,
                 fn_tokens: &mut [Vec<crate::syntax::Token>]| {
                    if decl_buf.is_empty() {
                        return;
                    }
                    if let Some(hdr_name) = def_header_name(decl_buf, input.text)
                        && let Some(&slot) = removable_by_name.get(hdr_name)
                    {
                        fn_tokens[slot].append(decl_buf);
                    } else {
                        remainder_tokens.append(decl_buf);
                    }
                };
            let mut cursor = 0usize;
            for token in tokens {
                if matches!(token.kind, crate::syntax::TokenKind::DocComment(_)) {
                    continue;
                }
                while cursor < ranges.len() && token.span.start >= ranges[cursor].1.end {
                    cursor += 1;
                }
                if cursor < ranges.len()
                    && token.span.start >= ranges[cursor].1.start
                    && token.span.end <= ranges[cursor].1.end
                {
                    flush_decl(&mut decl_buf, &mut remainder_tokens, &mut fn_tokens);
                    fn_tokens[cursor].push(token);
                } else {
                    while decl_idx < starts.len() && token.span.start >= starts[decl_idx] {
                        flush_decl(&mut decl_buf, &mut remainder_tokens, &mut fn_tokens);
                        decl_idx += 1;
                    }
                    decl_buf.push(token);
                }
            }
            flush_decl(&mut decl_buf, &mut remainder_tokens, &mut fn_tokens);
            let remainder =
                collect_std_refs(&remainder_tokens, input.text, &mut interner, &mut globals);
            let mut summaries = Vec::with_capacity(ranges.len());
            for ((index, _), toks) in ranges.into_iter().zip(fn_tokens) {
                let func = &program.functions[index];
                let refs = collect_std_refs(&toks, input.text, &mut interner, &mut globals);
                summaries.push(StdFunctionSummary {
                    index: index as u32,
                    name: interner.intern(&func.name.text),
                    refs,
                });
            }
            sources.push(StdSourceSummary {
                stem: interner.intern(name.rsplit('.').next().unwrap_or(name)),
                remainder,
                functions: summaries,
            });
        }
        for &(legacy, borrowing, owned) in crate::check::BORROWING_APIS {
            for entry in [legacy, borrowing, owned] {
                if let Some((module, member)) = entry.split_once('.') {
                    interner.intern(module);
                    interner.intern(member);
                }
            }
        }
        // `polymorph::specialize` roots only at `ModuleOrigin::User` functions, so elided
        // unreachable `std` functions never contribute to post-specialization counts or KG nodes.
        // Only pre-specialization `pure_rules::validate_templates` scans `std` templates.
        let mut counts = [0u64; COUNTERS];
        counts[Counter::PureTemplateFunctions as usize] = removable_total_fns;
        counts[Counter::PureTemplateNodes as usize] = removable_total_body_bytes.saturating_mul(2);
        Self {
            counts,
            words: interner.words,
            globals: globals.into_iter().collect(),
            sources,
        }
    }

    /// Computes which embedded `std` functions in `inputs[first_std..]` may be elided when only
    /// `inputs[..first_std]` are user sources (standalone PB36 path).
    pub(crate) fn plan(&self, inputs: &[SourceInput<'_>], first_std: usize) -> Option<Plan> {
        if inputs.len().checked_sub(first_std) != Some(self.sources.len()) {
            return None;
        }
        let ids: HashMap<&str, u32> = self
            .words
            .iter()
            .enumerate()
            .map(|(id, word)| (word.as_str(), id as u32))
            .collect();
        let mut pending: Vec<StdWork<'_>> = Vec::new();
        let mut globals: BTreeSet<u32> = self.globals.iter().copied().collect();
        let mut saw_opt_index = false;
        let mut saw_gpu_trigger = false;
        let mut saw_hashmap = false;
        for input in &inputs[..first_std] {
            if !saw_opt_index && Self::has_opt_index_syntax(input.text) {
                saw_opt_index = true;
            }
            let mut unit = BTreeSet::new();
            words(input.text, |word, member| {
                if !saw_gpu_trigger
                    && matches!(
                        word,
                        "Gpu" | "WebGpu" | "Vulkan" | "Cuda" | "Metal" | "Auto"
                    )
                {
                    saw_gpu_trigger = true;
                }
                if !saw_hashmap && word == "HashMap" {
                    saw_hashmap = true;
                }
                if let Some(id) = ids.get(word) {
                    unit.insert(*id);
                    if member {
                        globals.insert(*id);
                    }
                }
            });
            pending.push(StdWork::External(unit.into_iter().collect()));
        }
        let std_removed = self.solve_removed(
            &ids,
            pending,
            globals,
            saw_opt_index,
            saw_gpu_trigger,
            saw_hashmap,
        )?;
        let mut removed = vec![None; inputs.len()];
        for (slot, list) in removed[first_std..].iter_mut().zip(std_removed) {
            *slot = Some(list);
        }
        Some(Plan { removed })
    }

    fn has_opt_index_syntax(text: &str) -> bool {
        text.contains("?[") || text.contains("?@[")
    }

    /// Extends a PB20 dependency `Plan` so unreachable embedded `std` functions in
    /// `inputs[first_std..]` are elided alongside unreachable dependency functions.
    pub(crate) fn extend_dep_plan(
        &self,
        plan: &mut Plan,
        inputs: &[SourceInput<'_>],
        first_std: usize,
        dep_summary: &Summary,
    ) -> bool {
        if inputs.len().checked_sub(first_std) != Some(self.sources.len())
            || plan.removed.len() != inputs.len()
        {
            return false;
        }
        let ids: HashMap<&str, u32> = self
            .words
            .iter()
            .enumerate()
            .map(|(id, word)| (word.as_str(), id as u32))
            .collect();
        let mut pending: Vec<StdWork<'_>> = Vec::new();
        let mut globals: BTreeSet<u32> = self.globals.iter().copied().collect();
        let mut saw_opt_index = false;
        let mut saw_gpu_trigger = false;
        let mut saw_hashmap = false;
        let dep_to_std: Vec<Option<u32>> = dep_summary
            .words
            .iter()
            .map(|w| ids.get(w.as_str()).copied())
            .collect();
        for &g in &dep_summary.globals {
            if let Some(id) = dep_to_std.get(g as usize).copied().flatten() {
                globals.insert(id);
            }
        }
        let mut dep_idx = 0usize;
        for (input_id, input) in inputs[..first_std].iter().enumerate() {
            if is_dependency(input) {
                let Some(dep_source) = dep_summary.sources.get(dep_idx) else {
                    return false;
                };
                dep_idx += 1;
                if !saw_opt_index && Self::has_opt_index_syntax(input.text) {
                    saw_opt_index = true;
                }
                let removed_indices: BTreeSet<u32> = plan.removed[input_id]
                    .as_deref()
                    .into_iter()
                    .flatten()
                    .map(|r| r.index)
                    .collect();
                let mut unit = BTreeSet::new();
                let mut push_dep_words = |word_ids: &[u32]| {
                    for &wid in word_ids {
                        if let Some(word) = dep_summary.words.get(wid as usize) {
                            if !saw_gpu_trigger
                                && matches!(
                                    word.as_str(),
                                    "Gpu" | "WebGpu" | "Vulkan" | "Cuda" | "Metal" | "Auto"
                                )
                            {
                                saw_gpu_trigger = true;
                            }
                            if !saw_hashmap && word == "HashMap" {
                                saw_hashmap = true;
                            }
                        }
                        if let Some(id) = dep_to_std.get(wid as usize).copied().flatten() {
                            unit.insert(id);
                        }
                    }
                };
                push_dep_words(&dep_source.remainder);
                for func in &dep_source.functions {
                    if !removed_indices.contains(&func.index) {
                        push_dep_words(&func.words);
                    }
                }
                pending.push(StdWork::External(unit.into_iter().collect()));
            } else {
                if !saw_opt_index && Self::has_opt_index_syntax(input.text) {
                    saw_opt_index = true;
                }
                let mut unit = BTreeSet::new();
                words(input.text, |word, member| {
                    if !saw_gpu_trigger
                        && matches!(
                            word,
                            "Gpu" | "WebGpu" | "Vulkan" | "Cuda" | "Metal" | "Auto"
                        )
                    {
                        saw_gpu_trigger = true;
                    }
                    if !saw_hashmap && word == "HashMap" {
                        saw_hashmap = true;
                    }
                    if let Some(id) = ids.get(word) {
                        unit.insert(*id);
                        if member {
                            globals.insert(*id);
                        }
                    }
                });
                pending.push(StdWork::External(unit.into_iter().collect()));
            }
        }
        let Some(std_removed) = self.solve_removed(
            &ids,
            pending,
            globals,
            saw_opt_index,
            saw_gpu_trigger,
            saw_hashmap,
        ) else {
            return false;
        };
        for (slot, list) in plan.removed[first_std..].iter_mut().zip(std_removed) {
            *slot = Some(list);
        }
        true
    }

    fn solve_removed<'s>(
        &'s self,
        ids: &HashMap<&str, u32>,
        mut pending: Vec<StdWork<'s>>,
        globals: BTreeSet<u32>,
        saw_opt_index: bool,
        saw_gpu_trigger: bool,
        saw_hashmap: bool,
    ) -> Option<Vec<Vec<Removed>>> {
        let mut by_name: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
        let mut local: HashMap<(usize, u32), usize> = HashMap::new();
        let mut qualified: HashMap<(u32, u32), Vec<(usize, usize)>> = HashMap::new();
        for (source, summary) in self.sources.iter().enumerate() {
            for (function, entry) in summary.functions.iter().enumerate() {
                by_name
                    .entry(entry.name)
                    .or_default()
                    .push((source, function));
                local.insert((source, entry.name), function);
                qualified
                    .entry((summary.stem, entry.name))
                    .or_default()
                    .push((source, function));
            }
        }
        // Edition 2027+ redirects `BORROWING_APIS` (e.g. `Array.map` -> `Array.mapr`,
        // `List.fold_back` -> `List.foldr_back`, `Vec.push` -> `Vec.push_mut`), and `*_owned`
        // resolves to the legacy entry point. Keep the redirected std bodies whenever the written
        // spelling is referenced (PB36).
        for &(legacy, borrowing, owned) in crate::check::BORROWING_APIS {
            if let (Some((module, legacy_name)), Some((_, borrow_name)), Some((_, owned_name))) = (
                legacy.split_once('.'),
                borrowing.split_once('.'),
                owned.split_once('.'),
            ) && let Some(&stem) = ids.get(module)
            {
                if let Some(&borrow_id) = ids.get(borrow_name)
                    && let Some(targets) = qualified.get(&(stem, borrow_id)).cloned()
                    && let Some(&legacy_id) = ids.get(legacy_name)
                {
                    qualified
                        .entry((stem, legacy_id))
                        .or_default()
                        .extend(targets.iter().copied());
                    by_name
                        .entry(legacy_id)
                        .or_default()
                        .extend(targets.iter().copied());
                }
                if let Some(&legacy_id) = ids.get(legacy_name)
                    && let Some(targets) = qualified.get(&(stem, legacy_id)).cloned()
                    && let Some(&owned_id) = ids.get(owned_name)
                {
                    qualified
                        .entry((stem, owned_id))
                        .or_default()
                        .extend(targets.iter().copied());
                    by_name
                        .entry(owned_id)
                        .or_default()
                        .extend(targets.iter().copied());
                }
            }
        }
        let stems: BTreeSet<u32> = self.sources.iter().map(|summary| summary.stem).collect();
        let mut kept: Vec<Vec<bool>> = self
            .sources
            .iter()
            .map(|summary| vec![false; summary.functions.len()])
            .collect();
        for (source, summary) in self.sources.iter().enumerate() {
            pending.push(StdWork::Std(source, &summary.remainder));
        }
        for name in &globals {
            for &(source, function) in by_name.get(name).into_iter().flatten() {
                keep_std(self, source, function, &mut kept, &mut pending);
            }
        }
        let mut keep_named = |module: &str, func: &str| {
            if let (Some(&stem), Some(&name)) = (ids.get(module), ids.get(func)) {
                for &(source, function) in qualified.get(&(stem, name)).into_iter().flatten() {
                    keep_std(self, source, function, &mut kept, &mut pending);
                }
            }
        };
        if saw_gpu_trigger {
            for form in crate::gpu_devices::DEVICE_FORMS {
                keep_named("Gpu", form.target);
            }
        }
        if saw_opt_index {
            keep_named("List", "try_item");
            keep_named("HashMap", "__try_at");
        } else if saw_hashmap {
            keep_named("HashMap", "__try_at");
        }
        while let Some(work) = pending.pop() {
            match work {
                StdWork::External(unit) => {
                    let spelled: Vec<u32> = unit
                        .iter()
                        .copied()
                        .filter(|word| stems.contains(word))
                        .collect();
                    for stem in &spelled {
                        for &word in &unit {
                            for &(source, function) in
                                qualified.get(&(*stem, word)).into_iter().flatten()
                            {
                                keep_std(self, source, function, &mut kept, &mut pending);
                            }
                        }
                    }
                }
                StdWork::Std(own, refs) => {
                    for &word in &refs.locals {
                        if let Some(&function) = local.get(&(own, word)) {
                            keep_std(self, own, function, &mut kept, &mut pending);
                        }
                    }
                    for &(stem, member) in &refs.qualified {
                        for &(source, function) in
                            qualified.get(&(stem, member)).into_iter().flatten()
                        {
                            keep_std(self, source, function, &mut kept, &mut pending);
                        }
                    }
                }
            }
        }
        self.sources
            .iter()
            .zip(kept)
            .map(|(summary, kept)| {
                summary
                    .functions
                    .iter()
                    .zip(kept)
                    .filter(|(_, kept)| !kept)
                    .map(|(function, _)| {
                        Some(Removed {
                            index: function.index,
                            name: self.words.get(function.name as usize)?.clone(),
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect()
    }

    /// Whether a passing `std`-reduced analysis stands for the full analysis.
    pub(crate) fn accept(
        &self,
        first_std: usize,
        warnings: &[Diagnostic],
        reduced: &[u64; COUNTERS],
    ) -> bool {
        under_std_limits(reduced, &self.counts)
            && warnings
                .iter()
                .all(|warning| warning.span.source.is_some_and(|source| source < first_std))
    }

    /// Whether a failed `std`-reduced analysis stands for the full analysis: errors must all be
    /// in user sources, complete (not truncated), under limits, and not of a kind that searches
    /// whole-program functions for hints (`searches_functions`).
    pub(crate) fn accept_errors(
        &self,
        first_std: usize,
        errors: &crate::diagnostic::DiagnosticSet,
        reduced: &[u64; COUNTERS],
    ) -> bool {
        !errors.omitted_is_lower_bound
            && under_std_limits(reduced, &self.counts)
            && errors.diagnostics.iter().all(|error| {
                !searches_functions(error)
                    && error.span.source.is_some_and(|source| source < first_std)
            })
    }

    /// Serializes this `StdSummary` with magic, compiler identity, key, and trailing SHA-256.
    pub(crate) fn encode(&self, identity: &[u8; 32], key: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(STD_MAGIC);
        out.extend_from_slice(&STD_SUMMARY_FORMAT.to_le_bytes());
        out.extend_from_slice(identity);
        out.extend_from_slice(key);
        for count in &self.counts {
            out.extend_from_slice(&count.to_le_bytes());
        }
        let number = |out: &mut Vec<u8>, value: usize| {
            out.extend_from_slice(&(value as u32).to_le_bytes());
        };
        let list = |out: &mut Vec<u8>, values: &[u32]| {
            number(out, values.len());
            for value in values {
                out.extend_from_slice(&value.to_le_bytes());
            }
        };
        let refs = |out: &mut Vec<u8>, r: &StdRefs| {
            list(out, &r.locals);
            number(out, r.qualified.len());
            for &(m, f) in &r.qualified {
                out.extend_from_slice(&m.to_le_bytes());
                out.extend_from_slice(&f.to_le_bytes());
            }
        };
        number(&mut out, self.words.len());
        for word in &self.words {
            number(&mut out, word.len());
            out.extend_from_slice(word.as_bytes());
        }
        list(&mut out, &self.globals);
        number(&mut out, self.sources.len());
        for source in &self.sources {
            number(&mut out, source.stem as usize);
            refs(&mut out, &source.remainder);
            number(&mut out, source.functions.len());
            for function in &source.functions {
                number(&mut out, function.index as usize);
                number(&mut out, function.name as usize);
                refs(&mut out, &function.refs);
            }
        }
        let mut hash = Sha256::new();
        hash.update(&out);
        out.extend_from_slice(&hash.finalize());
        out
    }

    /// Reads and validates a `StdSummary` file for `identity` and `key`; any mismatch or
    /// corruption returns `None` (silent miss).
    pub(crate) fn decode(bytes: &[u8], identity: &[u8; 32], key: &[u8; 32]) -> Option<Self> {
        if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES || bytes.len() as u64 > MAX_SUMMARY_BYTES {
            return None;
        }
        let (body, checksum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
        if &body[..8] != STD_MAGIC
            || body[8..12] != STD_SUMMARY_FORMAT.to_le_bytes()
            || &body[12..44] != identity
            || &body[44..76] != key
        {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(body);
        if hash.finalize()[..] != *checksum {
            return None;
        }
        let mut reader = Reader {
            bytes: &body[HEADER_BYTES..],
        };
        let mut counts = [0u64; COUNTERS];
        for count in &mut counts {
            *count = u64::from_le_bytes(reader.take(8)?.try_into().ok()?);
        }
        let word_count = reader.count(4)?;
        let mut words = Vec::with_capacity(word_count);
        for _ in 0..word_count {
            let length = reader.count(1)?;
            words.push(std::str::from_utf8(reader.take(length)?).ok()?.to_owned());
        }
        let word = |id: u32| ((id as usize) < words.len()).then_some(id);
        let globals = reader.list(&word)?;
        let read_refs = |reader: &mut Reader<'_>| -> Option<StdRefs> {
            let locals = reader.list(&word)?;
            let qcount = reader.count(8)?;
            let mut qualified = Vec::with_capacity(qcount);
            for _ in 0..qcount {
                let m = word(reader.number()?)?;
                let f = word(reader.number()?)?;
                qualified.push((m, f));
            }
            Some(StdRefs { locals, qualified })
        };
        let source_count = reader.count(16)?;
        let mut sources = Vec::with_capacity(source_count);
        for _ in 0..source_count {
            let stem = word(reader.number()?)?;
            let remainder = read_refs(&mut reader)?;
            let function_count = reader.count(16)?;
            let mut functions = Vec::with_capacity(function_count);
            for _ in 0..function_count {
                functions.push(StdFunctionSummary {
                    index: reader.number()?,
                    name: word(reader.number()?)?,
                    refs: read_refs(&mut reader)?,
                });
            }
            sources.push(StdSourceSummary {
                stem,
                remainder,
                functions,
            });
        }
        if !reader.bytes.is_empty() {
            return None;
        }
        Some(Self {
            counts,
            words,
            globals,
            sources,
        })
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        if length > self.bytes.len() {
            return None;
        }
        let (taken, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    /// A count of items that each take at least `least` bytes, so that a count that the rest of
    /// the file cannot hold is rejected before anything is reserved for it.
    fn count(&mut self, least: usize) -> Option<usize> {
        let count = self.number()? as usize;
        (count.checked_mul(least)? <= self.bytes.len()).then_some(count)
    }

    fn hash(&mut self) -> Option<[u8; 32]> {
        self.take(32)?.try_into().ok()
    }

    fn list(&mut self, word: &impl Fn(u32) -> Option<u32>) -> Option<Vec<u32>> {
        let count = self.count(4)?;
        (0..count).map(|_| word(self.number()?)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::PackageId;
    use crate::syntax::Edition;

    fn collect(text: &str) -> Vec<(String, bool)> {
        let mut found = Vec::new();
        words(text, |word, member| found.push((word.to_owned(), member)));
        found
    }

    #[test]
    fn words_are_the_identifiers_of_the_lexer() {
        assert_eq!(
            collect("def f1 :: #size 'a -> i64 = \\x -> A.g x_1 + 0i64u // né _y \"s{z}\""),
            [
                ("def", false),
                ("f1", false),
                ("size", true),
                ("a", false),
                ("i64", false),
                ("x", false),
                ("A", false),
                ("g", false),
                ("x_1", false),
                ("n", false),
                ("_y", false),
                ("s", false),
                ("z", false),
            ]
            .map(|(word, member)| (word.to_owned(), member))
        );
    }

    #[test]
    fn a_member_constraint_may_have_blanks_after_the_mark() {
        assert_eq!(
            collect("(# distance: 'T) #\n\tscale #+ area a#b"),
            [
                ("distance", true),
                ("T", false),
                ("scale", true),
                ("area", false),
                ("a", false),
                ("b", true),
            ]
            .map(|(word, member)| (word.to_owned(), member))
        );
    }

    #[test]
    fn plain_names_are_lowercase_identifiers() {
        for name in ["f", "_f", "run_2", "x1"] {
            assert!(plain_name(name), "{name}");
        }
        for name in ["main", "_", "Bind", "", "+", "é", "f'", "1f"] {
            assert!(!plain_name(name), "{name}");
        }
    }

    struct Fixture {
        package: PackageId,
        sources: Vec<(String, String, bool)>,
    }

    impl Fixture {
        fn new(sources: &[(&str, &str, bool)]) -> Self {
            Self {
                package: PackageId {
                    name: "sdk".into(),
                    root: "/sdk".into(),
                },
                sources: sources
                    .iter()
                    .map(|(path, text, dependency)| {
                        ((*path).to_owned(), (*text).to_owned(), *dependency)
                    })
                    .collect(),
            }
        }

        fn inputs(&self) -> Vec<SourceInput<'_>> {
            self.sources
                .iter()
                .map(|(path, text, dependency)| SourceInput {
                    path,
                    text,
                    origin: ModuleOrigin::User,
                    namespace: "",
                    edition: Edition::LATEST,
                    package: dependency.then_some(&self.package),
                    scope: None,
                    target: crate::target::TargetProfile::host(),
                    orphan_as_dependency: false,
                })
                .collect()
        }

        fn programs(&self) -> Vec<(String, Program)> {
            self.sources
                .iter()
                .enumerate()
                .map(|(source, (path, text, _))| {
                    let mut program =
                        crate::parser::parse_with_source_all(text, source, Edition::LATEST)
                            .unwrap_or_else(|errors| panic!("{path}: {errors:?}"));
                    program.source_kind = Some(SourceKind::Code);
                    let name = path.trim_end_matches(".tz").replace('/', ".");
                    (name, program)
                })
                .collect()
        }

        fn summary(&self, warnings: &[Diagnostic]) -> Summary {
            let programs = self.programs();
            Summary::build(
                &self.inputs(),
                programs
                    .iter()
                    .map(|(name, program)| (name.as_str(), program)),
                warnings,
                [7; 32],
                [0; COUNTERS],
                Some(0),
            )
            .expect("summary")
        }

        fn plan(&self, summary: &Summary) -> Option<Plan> {
            let programs = self.programs();
            let inputs = self.inputs();
            summary.plan(
                &inputs,
                programs
                    .iter()
                    .zip(&inputs)
                    .filter(|(_, input)| is_root(input))
                    .map(|((name, program), _)| (name.as_str(), program)),
            )
        }

        fn removed(&self, summary: &Summary) -> Vec<Vec<String>> {
            self.plan(summary)
                .expect("plan")
                .removed
                .into_iter()
                .flatten()
                .map(|functions| {
                    functions
                        .into_iter()
                        .map(|function| function.name)
                        .collect()
                })
                .collect()
        }
    }

    const A: &str = "record Pair { left: i64, right: i64 }\n\n/// Adds one.\ndef one :: i64 -> i64 = \\x -> x + 1\n\ndef two :: i64 -> i64 = \\x -> one (one x)\n\ndef three :: i64 -> i64 = \\x -> B.twice x\n\ndef lonely :: i64 -> i64 = \\x -> x\n";
    const B: &str = "def twice :: i64 -> i64 = \\x -> x * 2\n\ndef thrice :: i64 -> i64 = \\x -> x * 3\n\ndef one :: i64 -> i64 = \\x -> 1\n";

    #[test]
    fn a_function_stays_when_a_kept_text_can_name_it() {
        let main = "def main :: unit -> i32 = \\() ->\n    A.two 1 |> ignore\n    0\n";
        let fixture = Fixture::new(&[
            ("Main.tz", main, false),
            ("Sdk/A.tz", A, true),
            ("Sdk/B.tz", B, true),
        ]);
        let summary = fixture.summary(&[]);
        assert_eq!(summary.candidates(), 7);
        // `A.two` keeps `two`, which names `one` of its own module; `B.one` is another function.
        assert_eq!(
            fixture.removed(&summary),
            [vec!["three", "lonely"], vec!["twice", "thrice", "one"]]
        );
        // `three` names `B.twice`.
        let fixture = Fixture::new(&[
            (
                "Main.tz",
                "def main :: unit -> i32 = \\() ->\n    A.three 1 |> ignore\n    0\n",
                false,
            ),
            ("Sdk/A.tz", A, true),
            ("Sdk/B.tz", B, true),
        ]);
        assert_eq!(
            fixture.removed(&fixture.summary(&[])),
            [vec!["one", "two", "lonely"], vec!["thrice", "one"]]
        );
        // The module's name and the function's name anywhere in one text keep the function.
        let fixture = Fixture::new(&[
            (
                "Main.tz",
                "// B\ndef main :: unit -> i32 = \\() ->\n    let thrice = 1\n    0\n",
                false,
            ),
            ("Sdk/A.tz", A, true),
            ("Sdk/B.tz", B, true),
        ]);
        assert_eq!(
            fixture.removed(&fixture.summary(&[])),
            [vec!["one", "two", "three", "lonely"], vec!["twice", "one"]]
        );
    }

    #[test]
    fn declarations_outside_functions_keep_what_they_name() {
        let a = "def helper :: i64 -> i64 = \\x -> x\n\nconst Limit: i64 = 3\n\ndef other :: i64 -> i64 = \\x -> x\n\ninstance Display<Pair> {\n    fn display pair = str (helper pair.left)\n}\n\nrecord Pair { left: i64 }\n";
        let fixture = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", a, true),
        ]);
        assert_eq!(fixture.removed(&fixture.summary(&[])), [vec!["other"]]);
    }

    #[test]
    fn member_constraints_keep_every_function_of_the_name() {
        let main = "def total :: 'T -> i64\n    @'T : #size\nfn total value = 'T.size value\n\ndef main :: unit -> i32 = \\() -> 0\n";
        let fixture = Fixture::new(&[
            ("Main.tz", main, false),
            (
                "Sdk/A.tz",
                "def size :: i64 -> i64 = \\x -> x\n\ndef other :: i64 -> i64 = \\x -> x\n",
                true,
            ),
        ]);
        assert_eq!(fixture.removed(&fixture.summary(&[])), [vec!["other"]]);
    }

    #[test]
    fn functions_that_syntax_names_stay() {
        let a = "export def shown :: i64 -> i64 = \\x -> x\n\nconst def folded :: i64 -> i64 = \\x -> x\n\ndef Bind :: i64 -> i64 = \\x -> x\n\ndef plain :: i64 -> i64 = \\x -> x\n";
        let fixture = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", a, true),
        ]);
        assert_eq!(fixture.removed(&fixture.summary(&[])), [vec!["plain"]]);
    }

    #[test]
    fn a_function_with_a_warning_stays_and_the_warning_is_required() {
        let fixture = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", A, true),
        ]);
        let start = A.find("lonely").unwrap();
        let unused = |span| {
            Diagnostic::of(
                crate::diagnostic::DiagnosticKind::UnusedLocal,
                "unused",
                span,
            )
        };
        let warning = unused(Span::new(start, start + 6).in_source(1));
        let root = unused(Span::new(4, 8).in_source(0));
        let summary = fixture.summary(std::slice::from_ref(&warning));
        assert_eq!(fixture.removed(&summary), [vec!["one", "two", "three"]]);
        let inputs = fixture.inputs();
        let zero = [0; COUNTERS];
        // The recorded warning and the root's warnings pass; an unused private declaration that
        // only the reduction causes is dropped.
        let private = |kind| Diagnostic::of(kind, "unused", Span::new(0, 1).in_source(1));
        for kind in [
            DiagnosticKind::UnusedPrivateFunction,
            DiagnosticKind::UnusedPrivateType,
        ] {
            assert_eq!(
                summary.accept(
                    &inputs,
                    vec![root.clone(), private(kind), warning.clone()],
                    &zero,
                    None
                ),
                Some(vec![root.clone(), warning.clone()])
            );
        }
        // Another warning that is not recorded may follow from the edit of the root.
        let other = unused(Span::new(0, 1).in_source(1));
        assert_eq!(
            summary.accept(
                &inputs,
                vec![root.clone(), other, warning.clone()],
                &zero,
                None
            ),
            None
        );
        // A recorded warning that the reduced analysis does not report rejects it.
        assert_eq!(
            summary.accept(&inputs, vec![root.clone()], &zero, None),
            None
        );
        assert_eq!(
            summary.accept(&inputs, vec![warning.clone(), warning.clone()], &zero, None),
            None
        );
        // So does a warning without a source.
        let nowhere = unused(Span::default());
        assert_eq!(
            summary.accept(&inputs, vec![warning.clone(), nowhere], &zero, None),
            None
        );
        // PB28: build-mode acceptance requires recorded build flags to match.
        assert_eq!(
            summary.accept(&inputs, vec![root.clone(), warning.clone()], &zero, Some(0)),
            Some(vec![root.clone(), warning.clone()])
        );
        assert_eq!(
            summary.accept(&inputs, vec![root, warning], &zero, Some(1)),
            None
        );
    }

    #[test]
    fn the_full_count_is_added_to_the_reduced_one() {
        let limits = limits();
        let zero = [0; COUNTERS];
        let only = |counter: Counter, count: u64| {
            let mut counts = zero;
            counts[counter as usize] = count;
            counts
        };
        assert!(within_limits(&zero, &zero));
        let half = limits[0] / 2;
        let first = Counter::Specializations;
        assert!(within_limits(&only(first, half - 1), &only(first, half)));
        assert!(!within_limits(&only(first, half), &only(first, half)));
        for counter in [
            Counter::PureTemplateNodes,
            Counter::EffectFunctions,
            Counter::EffectNodes,
            Counter::StaticBytes,
        ] {
            let limit = limits[counter as usize];
            assert!(!within_limits(&only(counter, 1), &only(counter, limit)));
            assert!(!within_limits(&only(counter, limit), &zero));
            assert!(within_limits(&only(counter, 1), &only(counter, limit - 2)));
        }
        // The summaries of every function are in both analyses or in neither.
        let whole = Counter::WholeEffectSummaries;
        assert!(within_limits(&only(whole, 3), &only(whole, 5)));
        assert!(!within_limits(&only(whole, 3), &zero));
        assert!(!within_limits(&zero, &only(whole, 5)));
        // A device backend in either analysis decides how the other checks its device calls.
        let devices = Counter::DeviceBackends;
        assert!(!within_limits(&only(devices, 1), &zero));
        assert!(!within_limits(&zero, &only(devices, 1)));
    }

    #[test]
    fn an_analysis_counts_what_the_limits_bound() {
        let text = "def twice :: Add<'a> -> 'a = \\value -> value + value\n\npure def clean :: i64 -> i64 = \\x -> twice x\n\ndef main :: unit -> i32 = \\() ->\n    clean 1 |> ignore\n    0\n";
        reset_counts();
        assert_eq!(counts(), [0; COUNTERS]);
        crate::analyze(text).unwrap();
        let once = counts();
        for counter in [
            Counter::Specializations,
            Counter::PureFunctions,
            Counter::PureNodes,
        ] {
            assert!(once[counter as usize] > 0, "{counter:?}: {once:?}");
        }
        // The counts add up until they are cleared.
        crate::analyze(text).unwrap();
        assert_eq!(counts(), once.map(|count| count * 2));
        reset_counts();
        assert_eq!(counts(), [0; COUNTERS]);
    }

    #[test]
    fn elide_removes_exactly_the_planned_functions() {
        let mut program = crate::parser::parse_with_source_all(B, 0, Edition::LATEST).unwrap();
        let removed = [
            Removed {
                index: 0,
                name: "twice".into(),
            },
            Removed {
                index: 2,
                name: "one".into(),
            },
        ];
        let names = |program: &Program| -> Vec<String> {
            program
                .functions
                .iter()
                .map(|f| f.name.text.clone())
                .collect()
        };
        assert!(elide(&mut program, &removed));
        assert_eq!(names(&program), ["thrice"]);
        // Another program is left alone.
        assert!(!elide(&mut program, &removed));
        assert_eq!(names(&program), ["thrice"]);
    }

    #[test]
    fn there_is_no_plan_when_a_dependency_could_reach_the_root() {
        let main = "def main :: unit -> i32 = \\() -> 0\n";
        let plans = |root: &[(&str, &str)], dependency: &str| {
            let mut sources: Vec<(&str, &str, bool)> = root
                .iter()
                .map(|(path, text)| (*path, *text, false))
                .collect();
            sources.push(("Sdk/A.tz", dependency, true));
            let fixture = Fixture::new(&sources);
            fixture.plan(&fixture.summary(&[])).is_some()
        };
        assert!(plans(&[("Main.tz", main)], A));
        // PB52: under E30, dependencies spelling root module, type, case, or alias names still get
        // a reduced plan because name resolution cannot cross package boundaries.
        assert!(plans(
            &[("Main.tz", main), ("Tools.tz", B)],
            "// Tools\ndef f :: i64 -> i64 = \\x -> x\n"
        ));
        assert!(plans(&[("Main.tz", main), ("Tools.tz", B)], A));
        let types = "record Shape { side: i64 }\n\nunion Tone = Low | High\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", types)], A));
        for word in ["Shape", "Low", "High", "Tone"] {
            let text = format!("// {word}\ndef f :: i64 -> i64 = \\x -> x\n");
            assert!(
                plans(&[("Main.tz", main), ("Kinds.tz", types)], &text),
                "{word}"
            );
        }
        // An instance of the root for a type and a class that are not the root's.
        let own = "record Shape { side: i64 }\n\ninstance Format<Shape> {\n    fn format shape = \"s\"\n}\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", own)], A));
        let orphan = "instance Format<Pair> {\n    fn format pair = \"p\"\n}\n";
        assert!(!plans(&[("Main.tz", main), ("Kinds.tz", orphan)], A));
        // Same-module non-alias type always shadows even when the dependency declares the same name.
        let same_pair =
            "record Pair { a: i64 }\n\ninstance Format<Pair> {\n    fn format pair = \"p\"\n}\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", same_pair)], A));
        // Cross-module root instance when another root module declares `private record Pair` and
        // the dependency also declares `record Pair` safely falls back to full analysis.
        let private_pair = "private record Pair { a: i64 }\n";
        assert!(!plans(
            &[
                ("Main.tz", &format!("{main}\n{private_pair}")),
                ("Other.tz", orphan),
            ],
            A
        ));
        // Even a public `record Pair` in another root module falls back when dependencies spell `Pair`.
        let public_pair = "record Pair { a: i64 }\n";
        assert!(!plans(
            &[
                ("Main.tz", &format!("{main}\n{public_pair}")),
                ("Other.tz", orphan),
            ],
            A
        ));
        // A cross-module public non-alias type that no dependency spells is accepted.
        let unique = "record UniqueBox { a: i64 }\n";
        let unique_inst = "instance Format<UniqueBox> {\n    fn format box = \"b\"\n}\n";
        assert!(plans(
            &[
                ("Main.tz", &format!("{main}\n{unique}")),
                ("Other.tz", unique_inst),
            ],
            A
        ));
        // A class of the root is written with its module; a type of the root alone.
        let class = "class Scored<'a> {\n    def score :: 'a -> i64\n}\n";
        let scored = "instance Kinds.Scored<Sdk::A.Pair> {\n    fn score pair = 1\n}\n";
        assert!(plans(&[("Main.tz", scored), ("Kinds.tz", class)], A));
        // When a dependency spells the class module's stem, cross-module class ownership falls back.
        assert!(!plans(
            &[("Main.tz", scored), ("Kinds.tz", class)],
            "// Kinds\ndef f :: i64 -> i64 = \\x -> x\n"
        ));
        let bare = "instance Scored<Sdk::A.Pair> {\n    fn score pair = 1\n}\n";
        assert!(!plans(&[("Main.tz", bare), ("Kinds.tz", class)], A));
        let far = "record Shape { side: i64 }\n\ninstance Format<Other::Shape> {\n    fn format shape spec = \"s\"\n}\n";
        assert!(!plans(&[("Main.tz", main), ("Kinds.tz", far)], A));
        // An alias with the name of a type of another module of the root.
        let shadow =
            "type Shape = i64\n\ninstance Format<Shape> {\n    fn format shape spec = \"s\"\n}\n";
        assert!(!plans(
            &[("Main.tz", main), ("Kinds.tz", types), ("Local.tz", shadow)],
            A
        ));
        // An alias of the root may name a type of the dependency: no proof.
        let alias =
            "type Mine = Sdk::A.Pair\n\ninstance Format<Mine> {\n    fn format pair = \"p\"\n}\n";
        assert!(!plans(&[("Main.tz", main), ("Kinds.tz", alias)], A));
        let named = "type Mine = i64\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", named)], A));
        assert!(plans(
            &[("Main.tz", main), ("Kinds.tz", named)],
            "// Mine\ndef f :: i64 -> i64 = \\x -> x\n"
        ));
        // PB52 review fixes: std-module shadowing and extern category non-types.
        let plans_with_std = |root: &[(&str, &str)], dependency: &str, std_paths: &[&str]| {
            let mut sources: Vec<(&str, &str, bool)> = root
                .iter()
                .map(|(path, text)| (*path, *text, false))
                .collect();
            sources.push(("Sdk/A.tz", dependency, true));
            let fixture = Fixture::new(&sources);
            let mut inputs = fixture.inputs();
            for path in std_paths {
                inputs.push(SourceInput {
                    path,
                    text: "",
                    origin: ModuleOrigin::Std,
                    namespace: "",
                    edition: Edition::LATEST,
                    package: None,
                    scope: None,
                    target: crate::target::TargetProfile::host(),
                    orphan_as_dependency: false,
                });
            }
            let programs = fixture.programs();
            let summary = Summary::build(
                &inputs,
                programs
                    .iter()
                    .map(|(name, program)| (name.as_str(), program)),
                &[],
                [7; 32],
                [0; COUNTERS],
                Some(0),
            )
            .expect("summary");
            summary
                .plan(
                    &inputs,
                    programs
                        .iter()
                        .filter(|(name, _)| !name.starts_with("Sdk."))
                        .map(|(name, program)| (name.as_str(), program)),
                )
                .is_some()
        };
        // Cross-module root `record Maybe<'a>` is shadowed by `std::Maybe` in `Other.tz`.
        assert!(!plans_with_std(
            &[
                ("Main.tz", "record Maybe<'a> { value: 'a }\n"),
                (
                    "Other.tz",
                    "instance Sdk::C.Format<Maybe<i64>> {\n    fn format x = \"m\"\n}\n",
                ),
            ],
            A,
            &["std/Maybe.tz"],
        ));
        // Cross-module class matching a `std` module stem (`Monoid`) falls back.
        assert!(!plans_with_std(
            &[
                ("Monoid.tz", "class Monoid<'a> {\n    def empty :: 'a\n}\n",),
                (
                    "Other.tz",
                    "instance Monoid.Monoid<Sdk::A.Pair> {\n    fn empty = Sdk::A.Pair { left: 0, right: 0 }\n}\n",
                ),
            ],
            A,
            &["std/Monoid.tt"],
        ));
        // Cross-module class where the stem and the class declaration are in different root modules.
        assert!(!plans(
            &[
                ("Holder.tz", "def marker :: i64 = 0\n"),
                ("Kinds.tz", class),
                (
                    "Other.tz",
                    "instance Holder.Scored<Sdk::A.Pair> {\n    fn score pair = 1\n}\n",
                ),
            ],
            A
        ));
        // `extern category` is not a type and must not satisfy own-type or cross-module ownership.
        assert!(!plans_with_std(
            &[(
                "Main.tz",
                "extern category Maybe : ObjC.Object {\n    ping :: unit -> i64\n}\n\ninstance Sdk::C.Format<Maybe<i64>> {\n    fn format x = \"m\"\n}\n",
            )],
            A,
            &["std/Maybe.tz"],
        ));
    }

    #[test]
    fn a_function_that_spells_a_name_of_the_root_stays_with_what_can_name_it() {
        let main = "def main :: unit -> i32 = \\() -> 0\n";
        // PB52: under E30, spelling a root type or module name in a dependency function body or
        // remainder no longer keeps the function or prevents forming a plan.
        let a = "def near :: i64 -> string = \\x ->\n    let label = \"Tools\"\n    describe (helper x) label\n\ndef caller :: i64 -> string = \\x -> near x\n\ndef top :: i64 -> string = \\x -> caller x\n\ndef helper :: i64 -> i64 = \\x -> x\n\ndef far :: i64 -> i64 = \\x -> x\n";
        let b = "def cross :: i64 -> string = \\x -> A.caller x\n\ndef bare :: i64 -> string = \\x -> caller x\n";
        let removed = |main: &str, a: &str| {
            let fixture = Fixture::new(&[
                ("Main.tz", main, false),
                ("Tools.tz", B, false),
                ("Sdk/A.tz", a, true),
                ("Sdk/B.tz", b, true),
            ]);
            fixture.plan(&fixture.summary(&[])).map(|plan| {
                plan.removed
                    .into_iter()
                    .flatten()
                    .map(|functions| {
                        functions
                            .into_iter()
                            .map(|function| function.name)
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            removed(main, a),
            Some(vec![
                vec![
                    "near".to_owned(),
                    "caller".to_owned(),
                    "top".to_owned(),
                    "helper".to_owned(),
                    "far".to_owned(),
                ],
                vec!["cross".to_owned(), "bare".to_owned()],
            ])
        );
        // A remainder spelling a root module name still yields a plan and leaves unreferenced
        // functions out.
        let spelling = format!("{a}\nconst Limit: string = \"Tools\"\n");
        assert_eq!(
            removed(main, &spelling),
            Some(vec![
                vec![
                    "near".to_owned(),
                    "caller".to_owned(),
                    "top".to_owned(),
                    "helper".to_owned(),
                    "far".to_owned(),
                ],
                vec!["cross".to_owned(), "bare".to_owned()],
            ])
        );
        // A member constraint (`#caller`) still keeps `caller` and everything it calls via globals.
        let member = "def total :: 'T -> string\n    @'T : #caller\nfn total value = 'T.caller value\n\ndef main :: unit -> i32 = \\() -> 0\n";
        assert_eq!(
            removed(member, a),
            Some(vec![
                vec!["top".to_owned(), "far".to_owned()],
                vec!["cross".to_owned(), "bare".to_owned()],
            ])
        );
    }

    #[test]
    fn the_encoding_round_trips_and_rejects_other_bytes() {
        let fixture = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", A, true),
            ("Sdk/B.tz", B, true),
        ]);
        let start = A.find("lonely").unwrap();
        let warning = Diagnostic::of(
            crate::diagnostic::DiagnosticKind::UnusedLocal,
            "unused",
            Span::new(start, start + 6).in_source(1),
        );
        let summary = fixture.summary(&[warning]);
        let (identity, key) = ([1; 32], [2; 32]);
        let bytes = summary.encode(&identity, &key);
        assert_eq!(
            Summary::decode(&bytes, &identity, &key),
            Some(summary.clone())
        );
        assert!(summary.matches_root(&[7; 32]) && !summary.matches_root(&[8; 32]));
        assert_eq!(Summary::decode(&bytes, &[3; 32], &key), None);
        assert_eq!(Summary::decode(&bytes, &identity, &[3; 32]), None);
        for cut in [0, 10, HEADER_BYTES, bytes.len() - 1] {
            assert_eq!(
                Summary::decode(&bytes[..cut], &identity, &key),
                None,
                "{cut}"
            );
        }
        for at in [0, 9, 80, bytes.len() / 2, bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert_eq!(Summary::decode(&changed, &identity, &key), None, "{at}");
        }
    }

    #[test]
    fn the_key_follows_the_dependencies_and_the_shape_of_the_root() {
        let base = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", A, true),
        ]);
        // No target: the analysis is the same for every target.
        let dependency_key = |identity: &[u8; 32], inputs: &[SourceInput<'_>]| {
            dependency_key(identity, None, inputs)
        };
        let key = dependency_key(&[1; 32], &base.inputs());
        // The text of a root source is not part of the key.
        let edited = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 1\n", false),
            ("Sdk/A.tz", A, true),
        ]);
        assert_eq!(dependency_key(&[1; 32], &edited.inputs()), key);
        let changed = Fixture::new(&[
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", B, true),
        ]);
        assert_ne!(dependency_key(&[1; 32], &changed.inputs()), key);
        let renamed = Fixture::new(&[
            ("Start.tz", "def main :: unit -> i32 = \\() -> 0\n", false),
            ("Sdk/A.tz", A, true),
        ]);
        assert_ne!(dependency_key(&[1; 32], &renamed.inputs()), key);
        assert_ne!(dependency_key(&[2; 32], &base.inputs()), key);
        let mut inputs = base.inputs();
        inputs[1].edition = Edition::E2026;
        if Edition::E2026 != Edition::LATEST {
            assert_ne!(dependency_key(&[1; 32], &inputs), key);
        }
        // E31: where the target decides what the analysis sees, the summary of one target is not
        // that of another, nor that of an analysis which no target decides.
        use crate::target::{Target, TargetProfile, Triple};
        let target = |triple| Some(TargetProfile::from_target(Target::Native, Some(triple)));
        let of = |target| super::dependency_key(&[1; 32], target, &base.inputs());
        let linux = of(target(Triple::X86_64LinuxGnu));
        for other in [
            None,
            target(Triple::Aarch64LinuxGnu),
            target(Triple::X86_64WindowsMsvc),
            target(Triple::Aarch64AppleDarwin),
            Some(TargetProfile::from_target(Target::Wasm32, None)),
        ] {
            assert_ne!(of(other), linux, "{other:?}");
        }
        assert_eq!(of(target(Triple::X86_64LinuxMusl)), linux);
        // The root interfaces are compared apart from the key.
        let world = root_world(&base.inputs(), [Some([4; 32]), Some([5; 32])]);
        assert_eq!(
            world,
            root_world(&base.inputs(), [Some([4; 32]), Some([6; 32])])
        );
        assert_ne!(
            world,
            root_world(&base.inputs(), [Some([9; 32]), Some([5; 32])])
        );
        assert_eq!(root_world(&base.inputs(), [None, Some([5; 32])]), None);
        assert!(applies(&base.inputs()) && !applies(&base.inputs()[..1]));
    }
}
