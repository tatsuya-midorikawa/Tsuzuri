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
//!   without changing the key. A function of a dependency whose text spells a name that the root
//!   package declares for other modules (a module, a type, a class, a case, an active pattern, a
//!   builder alias) stays, and so does every function whose text can name one that stays for
//!   this reason (`Summary::reaching`, PB27). A text outside the functions that spells such a
//!   name or can name one of these functions, a member constraint with the name of one, and an
//!   instance of the root package that is not for a class or a type that the root package
//!   declares itself (`RootNames`) leave no plan.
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
use crate::syntax::{Program, SourceKind, TypeExpr, TypeExprKind};

/// The version of the key and of the encoding. Bump it whenever either changes.
pub(crate) const SUMMARY_FORMAT: u32 = 4;
const MAGIC: &[u8; 8] = b"TZDEPS\0\0";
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

/// Whether the project has sources of dependency packages, which a summary describes.
pub(crate) fn applies(inputs: &[SourceInput<'_>]) -> bool {
    inputs.iter().any(is_dependency)
}

/// The key of the summary of `inputs` for the compiler `identity`: the text of every dependency
/// source, and the path, namespace, edition and package of every source in order, so that the
/// indices of spans and the modules that names resolve to are those of the recorded analysis.
/// The text of a root source is not part of it.
pub(crate) fn dependency_key(identity: &[u8; 32], inputs: &[SourceInput<'_>]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("package-summary", &SUMMARY_FORMAT.to_le_bytes());
    hash.field("identity", identity);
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

/// The names of the root package that a text of another package could spell to reach it.
#[derive(Default)]
struct RootNames<'p> {
    /// The modules, by the last segment of their names.
    modules: BTreeSet<&'p str>,
    /// The records, unions and extern types, and the classes, that the root package declares.
    types: BTreeSet<&'p str>,
    classes: BTreeSet<&'p str>,
    /// The type aliases, which may name a type of any package.
    aliases: BTreeSet<&'p str>,
    /// The cases, active patterns, builder aliases and functions that syntax names.
    others: BTreeSet<&'p str>,
    /// The class and the type of every instance, as they are written.
    instances: Vec<(&'p str, Option<&'p str>)>,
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

impl<'p> RootNames<'p> {
    fn add(&mut self, name: &'p str, program: &'p Program) {
        self.modules.insert(last_segment(name));
        self.aliases.extend(
            program
                .type_aliases
                .iter()
                .map(|declared| declared.name.text.as_str()),
        );
        let types = program
            .extern_types
            .iter()
            .map(|declared| &declared.name)
            .chain(
                program
                    .extern_interfaces
                    .iter()
                    .map(|declared| &declared.name),
            )
            .chain(program.extern_classes.iter().map(|declared| &declared.name))
            .chain(
                program
                    .extern_categories
                    .iter()
                    .map(|declared| &declared.name),
            )
            .chain(
                program
                    .extern_protocols
                    .iter()
                    .map(|declared| &declared.name),
            )
            .chain(program.records.iter().map(|declared| &declared.name))
            .chain(program.unions.iter().map(|declared| &declared.name));
        self.types.extend(types.map(|name| name.text.as_str()));
        self.classes.extend(
            program
                .classes
                .iter()
                .map(|declared| declared.name.text.as_str()),
        );
        let cases = program
            .unions
            .iter()
            .flat_map(|declared| &declared.cases)
            .map(|case| &case.name)
            .chain(
                program
                    .active_patterns
                    .iter()
                    .flat_map(|pattern| &pattern.cases),
            )
            .chain(&program.aliases);
        self.others.extend(cases.map(|name| name.text.as_str()));
        // A plain function is named with its module, or as a member of a type of its module.
        self.others.extend(
            program
                .functions
                .iter()
                .map(|function| function.name.text.as_str())
                .filter(|name| !plain_name(name) && *name != "main"),
        );
        self.instances.extend(
            program
                .instances
                .iter()
                .map(|instance| (instance.class.text.as_str(), head(&instance.ty))),
        );
    }

    /// Whether an instance is for a class or a type that only the root package can mean. A class
    /// is one of the root when it is written with a module of the root; a type when it is written
    /// alone and no alias of the root has its name (an alias may name a type of any package, and
    /// a qualified name a type of another package with the name of one of the root). The names
    /// of the root are apart from the words of the dependencies, so a type of a dependency is
    /// never written alone with the name of one of the root.
    fn owns(&self, class: &str, ty: Option<&str>) -> bool {
        let name = last_segment(class);
        let module = class[..class.len() - name.len()].trim_end_matches(['.', ':']);
        (!module.is_empty()
            && self.modules.contains(last_segment(module))
            && self.classes.contains(name))
            || ty.is_some_and(|ty| {
                unqualified(ty) && self.types.contains(ty) && !self.aliases.contains(ty)
            })
    }

    /// The words among `words` that are names of the root package: a text that spells one of them
    /// could reach the code of the root package. `None` when a text could reach it without
    /// spelling a word (a name of the root is an operator) or by an instance of the root for a
    /// class and a type that other packages can mean.
    fn spelled(&self, words: &HashMap<&str, u32>) -> Option<BTreeSet<u32>> {
        if !self
            .instances
            .iter()
            .all(|(class, ty)| self.owns(class, *ty))
        {
            return None;
        }
        let mut spelled = BTreeSet::new();
        for name in [
            &self.modules,
            &self.types,
            &self.classes,
            &self.aliases,
            &self.others,
        ]
        .into_iter()
        .flatten()
        {
            // A name that is not a word (an operator) is not spelled by one.
            if !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                return None;
            }
            spelled.extend(words.get(name));
        }
        Some(spelled)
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
        let spelled = root.spelled(&ids)?;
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
        let spelled = root.spelled(&ids)?;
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
        let a = "def helper :: i64 -> i64 = \\x -> x\n\nconst Limit: i64 = 3\n\ndef other :: i64 -> i64 = \\x -> x\n\ninstance Display<Pair> {\n    fn display pair = to_string (helper pair.left)\n}\n\nrecord Pair { left: i64 }\n";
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
        // The name of a root module, in a comment too.
        assert!(!plans(
            &[("Main.tz", main), ("Tools.tz", B)],
            "// Tools\ndef f :: i64 -> i64 = \\x -> x\n"
        ));
        assert!(plans(&[("Main.tz", main), ("Tools.tz", B)], A));
        // A type, a case and a class of the root.
        let types = "record Shape { side: i64 }\n\nunion Tone = Low | High\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", types)], A));
        for word in ["Shape", "Low", "High", "Tone"] {
            let text = format!("// {word}\ndef f :: i64 -> i64 = \\x -> x\n");
            assert!(
                !plans(&[("Main.tz", main), ("Kinds.tz", types)], &text),
                "{word}"
            );
        }
        // An instance of the root for a type and a class that are not the root's.
        let own = "record Shape { side: i64 }\n\ninstance Format<Shape> {\n    fn format shape = \"s\"\n}\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", own)], A));
        let orphan = "instance Format<Pair> {\n    fn format pair = \"p\"\n}\n";
        assert!(!plans(&[("Main.tz", main), ("Kinds.tz", orphan)], A));
        // A class of the root is written with its module; a type of the root alone.
        let class = "class Scored<'a> {\n    def score :: 'a -> i64\n}\n";
        let scored = "instance Kinds.Scored<Sdk::A.Pair> {\n    fn score pair = 1\n}\n";
        assert!(plans(&[("Main.tz", scored), ("Kinds.tz", class)], A));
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
        // An alias of the root may name a type of the dependency: no proof, and a name to keep apart.
        let alias =
            "type Mine = Sdk::A.Pair\n\ninstance Format<Mine> {\n    fn format pair = \"p\"\n}\n";
        assert!(!plans(&[("Main.tz", main), ("Kinds.tz", alias)], A));
        let named = "type Mine = i64\n";
        assert!(plans(&[("Main.tz", main), ("Kinds.tz", named)], A));
        assert!(!plans(
            &[("Main.tz", main), ("Kinds.tz", named)],
            "// Mine\ndef f :: i64 -> i64 = \\x -> x\n"
        ));
    }

    #[test]
    fn a_function_that_spells_a_name_of_the_root_stays_with_what_can_name_it() {
        let main = "def main :: unit -> i32 = \\() -> 0\n";
        // `near` spells `Tools`, a module of the root; `caller` and `top` can name `near`, and
        // `B.cross` can name `A.caller`. `B.bare` spells `caller` without the module of it.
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
            Some(vec![vec!["far".to_owned()], vec!["bare".to_owned()]])
        );
        // A declaration outside the functions that can name one of them is reached by dispatch
        // or by a type, from functions that do not name it.
        let constant = format!("{a}\nconst Limit: string = top 1\n");
        assert_eq!(removed(main, &constant), None);
        let spelling = format!("{a}\nconst Limit: string = \"Tools\"\n");
        assert_eq!(removed(main, &spelling), None);
        // A member constraint names every function of the name.
        let member = "def total :: 'T -> string\n    @'T : #caller\nfn total value = 'T.caller value\n\ndef main :: unit -> i32 = \\() -> 0\n";
        assert_eq!(removed(member, a), None);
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
