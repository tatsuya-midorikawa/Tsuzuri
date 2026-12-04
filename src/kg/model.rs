//! The rows of the knowledge graph (G26, D-60) and their JSON Lines. A row's keys are written in a
//! fixed order; rows are sorted (nodes, tests, facts and layouts by `id`, edges by `rel`, `from`,
//! `to`, then position), equal rows are written once, and a row whose position is not in a source
//! is not written.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use super::dependency::{DependencyGraph, DependencyRows, EdgeKey};
use super::json::{self, Object};
use crate::SourceInput;
use crate::check::CheckedModule;
use crate::check::kg_capture::Capture;
use crate::diagnostic::Span;

/// The facts keys that this build writes, in their order (`KgModel::fact_keys`).
pub const FACT_KEYS: [&str; 14] = [
    "id",
    "effects",
    "effect_sites",
    "effects_complete",
    "copy_sites",
    "alloc_sites",
    "alloc_complete",
    "trap_sites",
    "ownership",
    "recursion",
    "loops",
    "specializations",
    "parallel",
    "truncated",
];

/// A position in a source: the path relative to the project root with `/` separators, the UTF-8
/// byte range, and the line and column (in characters) of its start, both from 1.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
}

impl Location {
    pub(crate) fn json(&self) -> String {
        Object::new()
            .string("path", &self.path)
            .uint("start", self.start)
            .uint("end", self.end)
            .uint("line", self.line)
            .uint("column", self.column)
            .finish()
    }
}

/// The line starts of every source, to turn spans into locations.
pub(crate) struct SpanTable<'a> {
    sources: Vec<(String, &'a str, Vec<usize>)>,
}

impl<'a> SpanTable<'a> {
    pub(crate) fn new(inputs: &[SourceInput<'a>]) -> Self {
        Self {
            sources: inputs
                .iter()
                .map(|input| {
                    let starts = std::iter::once(0)
                        .chain(
                            input
                                .text
                                .bytes()
                                .enumerate()
                                .filter(|(_, byte)| *byte == b'\n')
                                .map(|(at, _)| at + 1),
                        )
                        .collect();
                    (input.path.replace('\\', "/"), input.text, starts)
                })
                .collect(),
        }
    }

    /// The location of `span`, or `None` when it names no source or lies outside its text.
    pub(crate) fn locate(&self, span: Span) -> Option<Location> {
        let (path, text, starts) = self.sources.get(span.source?)?;
        if span.start > span.end || span.end > text.len() {
            return None;
        }
        let mut offset = span.start;
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = starts.partition_point(|&start| start <= offset);
        let column = text[starts[line - 1]..offset].chars().count() + 1;
        Some(Location {
            path: path.clone(),
            start: span.start,
            end: span.end,
            line,
            column,
        })
    }

    /// The text of `span`.
    pub(crate) fn text(&self, span: Span) -> Option<&'a str> {
        let (_, text, _) = self.sources.get(span.source?)?;
        text.get(span.start..span.end)
    }

    /// The path and the whole text of the source that `span` points into.
    pub(crate) fn source(&self, span: Span) -> Option<(&str, &'a str)> {
        let (path, text, _) = self.sources.get(span.source?)?;
        Some((path.as_str(), *text))
    }
}

/// A module of the graph: its ID, its key (the name of its facts and layout files), where it comes
/// from (`project`, `dependency:<package>` or `std`) and the index of its source in the inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleInfo {
    pub id: String,
    pub key: String,
    pub origin: String,
    pub source: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamRow {
    pub name: String,
    pub ty: String,
    pub conv: &'static str,
}

/// A node: one declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRow {
    pub id: String,
    pub kind: &'static str,
    pub module: String,
    pub name: String,
    pub signature: String,
    pub params: Vec<ParamRow>,
    pub result: Option<String>,
    pub public: bool,
    pub export: bool,
    pub pure: bool,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub origin: String,
    pub span: Location,
}

impl NodeRow {
    pub fn json(&self) -> String {
        let params = json::array(self.params.iter().map(|param| {
            Object::new()
                .string("name", &param.name)
                .string("type", &param.ty)
                .string("conv", param.conv)
                .finish()
        }));
        Object::new()
            .string("id", &self.id)
            .string("kind", self.kind)
            .string("module", &self.module)
            .string("name", &self.name)
            .string("signature", &self.signature)
            .raw("params", &params)
            .optional("result", self.result.as_deref())
            .boolean("public", self.public)
            .boolean("export", self.export)
            .boolean("pure", self.pure)
            .optional("doc", self.doc.as_deref())
            .optional("deprecated", self.deprecated.as_deref())
            .string("origin", &self.origin)
            .raw("span", &self.span.json())
            .finish()
    }
}

/// An edge: a typed relation from a node to a node or an external endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeRow {
    pub rel: &'static str,
    pub from: String,
    pub to: String,
    /// The convention of each argument of a `calls` edge (empty for a function used as a value).
    pub args: Option<Vec<&'static str>>,
    pub span: Location,
}

impl EdgeRow {
    pub fn json(&self) -> String {
        let object = Object::new()
            .string("rel", self.rel)
            .string("from", &self.from)
            .string("to", &self.to);
        let object = match &self.args {
            Some(args) => object.strings("args", args),
            None => object,
        };
        object.raw("span", &self.span.json()).finish()
    }

    fn key(&self) -> (&str, &str, &str, &str, usize, usize) {
        (
            self.rel,
            &self.from,
            &self.to,
            &self.span.path,
            self.span.start,
            self.span.end,
        )
    }

    fn owned_key(&self) -> EdgeKey {
        (
            self.rel.to_owned(),
            self.from.clone(),
            self.to.clone(),
            self.span.path.clone(),
            self.span.start,
            self.span.end,
        )
    }
}

/// A test or bench with the index that `tsuzuri test --index` and `bench --index` take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRow {
    pub id: String,
    pub kind: &'static str,
    pub module: String,
    pub name: String,
    pub index: usize,
    pub span: Location,
}

impl TestRow {
    pub fn json(&self) -> String {
        Object::new()
            .string("id", &self.id)
            .string("kind", self.kind)
            .string("module", &self.module)
            .string("name", &self.name)
            .uint("index", self.index)
            .raw("span", &self.span.json())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EffectSite {
    pub effect: String,
    pub span: Location,
    pub via: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CopySiteRow {
    pub span: Location,
    pub ty: String,
    pub kind: &'static str,
    pub cost: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AllocSite {
    pub span: Location,
    pub kind: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TrapSite {
    pub span: Location,
    pub kind: &'static str,
    pub proven: bool,
}

/// An ownership event (G26 phase 5): `move`, `borrow`, `borrow_mut`, `reborrow`, `drop` or `copy`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnershipRow {
    pub span: Location,
    pub event: &'static str,
    pub var: String,
    pub to: Option<String>,
}

impl OwnershipRow {
    fn rank(&self) -> usize {
        ["move", "borrow", "borrow_mut", "reborrow", "drop", "copy"]
            .iter()
            .position(|event| *event == self.event)
            .unwrap_or(6)
    }
}

impl Ord for OwnershipRow {
    /// Source order, and at one position the order of the event list.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            &self.span.path,
            self.span.start,
            self.span.end,
            self.rank(),
            &self.var,
            &self.to,
        )
            .cmp(&(
                &other.span.path,
                other.span.start,
                other.span.end,
                other.rank(),
                &other.var,
                &other.to,
            ))
    }
}

impl PartialOrd for OwnershipRow {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LoopRow {
    pub span: Location,
    pub kind: &'static str,
}

/// An entry of `check --report parallel` (F15) in the function that holds the call: a suggestion
/// (`span` is the name of the call) or a `Parallel` call (`span` is the whole call).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParallelRow {
    pub span: Location,
    pub kind: &'static str,
    pub call: &'static str,
    pub parallel_safe: bool,
    pub reason: Option<String>,
}

impl Ord for ParallelRow {
    /// The order of the report: source order, a suggestion before a site at one position.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            &self.span.path,
            self.span.start,
            self.span.end,
            self.kind != "suggestion",
            self.call,
            self.parallel_safe,
            &self.reason,
        )
            .cmp(&(
                &other.span.path,
                other.span.start,
                other.span.end,
                other.kind != "suggestion",
                other.call,
                other.parallel_safe,
                &other.reason,
            ))
    }
}

impl PartialOrd for ParallelRow {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The facts of one function-like node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactsRow {
    pub id: String,
    pub effects: Vec<String>,
    pub effect_sites: Vec<EffectSite>,
    pub effects_complete: bool,
    pub copy_sites: Vec<CopySiteRow>,
    pub alloc_sites: Vec<AllocSite>,
    pub alloc_complete: bool,
    pub trap_sites: Vec<TrapSite>,
    pub ownership: Vec<OwnershipRow>,
    pub recursion: &'static str,
    pub loops: Vec<LoopRow>,
    pub specializations: usize,
    /// F15: the entries of `check --report parallel` in the node's functions.
    pub parallel: Vec<ParallelRow>,
    pub truncated: BTreeMap<String, usize>,
}

impl FactsRow {
    pub fn json(&self) -> String {
        let effect_sites = json::array(self.effect_sites.iter().map(|site| {
            Object::new()
                .string("effect", &site.effect)
                .raw("span", &site.span.json())
                .strings("via", &site.via)
                .finish()
        }));
        let copy_sites = json::array(self.copy_sites.iter().map(|site| {
            Object::new()
                .raw("span", &site.span.json())
                .string("type", &site.ty)
                .string("kind", site.kind)
                .string("cost", site.cost)
                .finish()
        }));
        let alloc_sites = json::array(self.alloc_sites.iter().map(|site| {
            Object::new()
                .raw("span", &site.span.json())
                .string("kind", site.kind)
                .finish()
        }));
        let trap_sites = json::array(self.trap_sites.iter().map(|site| {
            Object::new()
                .raw("span", &site.span.json())
                .string("kind", site.kind)
                .boolean("proven", site.proven)
                .finish()
        }));
        let ownership = json::array(self.ownership.iter().map(|event| {
            let object = Object::new()
                .string("var", &event.var)
                .string("event", event.event);
            let object = match &event.to {
                Some(to) => object.string("to", to),
                None => object,
            };
            object.raw("span", &event.span.json()).finish()
        }));
        let loops = json::array(self.loops.iter().map(|row| {
            Object::new()
                .string("kind", row.kind)
                .raw("span", &row.span.json())
                .finish()
        }));
        let parallel = json::array(self.parallel.iter().map(|row| {
            let object = Object::new()
                .string("call", row.call)
                .string("kind", row.kind)
                .boolean("parallel_safe", row.parallel_safe);
            let object = match &row.reason {
                Some(reason) => object.string("reason", reason),
                None => object,
            };
            object.raw("span", &row.span.json()).finish()
        }));
        let truncated = self
            .truncated
            .iter()
            .fold(Object::new(), |object, (key, count)| {
                object.uint(key, *count)
            })
            .finish();
        Object::new()
            .string("id", &self.id)
            .strings("effects", &self.effects)
            .raw("effect_sites", &effect_sites)
            .boolean("effects_complete", self.effects_complete)
            .raw("copy_sites", &copy_sites)
            .raw("alloc_sites", &alloc_sites)
            .boolean("alloc_complete", self.alloc_complete)
            .raw("trap_sites", &trap_sites)
            .raw("ownership", &ownership)
            .string("recursion", self.recursion)
            .raw("loops", &loops)
            .uint("specializations", self.specializations)
            .raw("parallel", &parallel)
            .raw("truncated", &truncated)
            .finish()
    }
}

/// The layout of one record or union type (G26 phase 6): native, 64-bit bounds, not measurements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutRow {
    pub id: String,
    pub kind: &'static str,
    pub ty: String,
    pub size: (usize, usize),
    pub align: (usize, usize),
    pub shape: LayoutShape,
    pub drop_flag: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutShape {
    Record {
        /// Name, type and slot of each field in declaration order.
        fields: Vec<(String, String, usize)>,
        reordered: bool,
    },
    Union {
        layout: &'static str,
        tag_bytes: Option<usize>,
        niche: Option<&'static str>,
        cases: Vec<(String, Option<String>)>,
    },
}

impl LayoutRow {
    pub fn json(&self) -> String {
        let pair = |(low, high): (usize, usize)| format!("[{low},{high}]");
        let object = Object::new()
            .string("id", &self.id)
            .string("kind", self.kind)
            .string("type", &self.ty)
            .raw("size", &pair(self.size))
            .raw("align", &pair(self.align));
        let object = match &self.shape {
            LayoutShape::Record { fields, reordered } => object
                .raw(
                    "fields",
                    &json::array(fields.iter().map(|(name, ty, slot)| {
                        Object::new()
                            .string("name", name)
                            .string("type", ty)
                            .uint("slot", *slot)
                            .finish()
                    })),
                )
                .boolean("reordered", *reordered),
            LayoutShape::Union {
                layout,
                tag_bytes,
                niche,
                cases,
            } => {
                let object = object.string("layout", layout);
                let object = match tag_bytes {
                    Some(bytes) => object.uint("tag_bytes", *bytes),
                    None => object.null("tag_bytes"),
                };
                object.optional("niche", *niche).raw(
                    "cases",
                    &json::array(cases.iter().map(|(name, payload)| {
                        Object::new()
                            .string("name", name)
                            .optional("payload", payload.as_deref())
                            .finish()
                    })),
                )
            }
        };
        object.boolean("drop_flag", self.drop_flag).finish()
    }
}

/// The knowledge graph of one analysis: its nodes and edges, and the property tables of tests,
/// facts and layouts.
#[derive(Clone, Debug, Default)]
pub struct KgModel {
    modules: Vec<ModuleInfo>,
    nodes: Vec<NodeRow>,
    edges: Vec<EdgeRow>,
    tests: Vec<TestRow>,
    facts: BTreeMap<String, Vec<FactsRow>>,
    layouts: BTreeMap<String, Vec<LayoutRow>>,
    /// The paths of the sources of the dependency packages, as the spans of the rows write them.
    dependency_paths: BTreeSet<String>,
    /// The nodes that the traversals with a budget over the whole graph visited
    /// (`DependencyGraph::visited`).
    visited: [u64; 3],
    /// PB27: the rows of the dependency sources that a full analysis recorded, when the analysis
    /// of this graph left functions of the dependencies out. The typed rows above are then those
    /// of the other sources only, and the files hold both.
    dependency: Option<DependencyRows>,
    /// Whether a traversal with a budget could stop elsewhere in the graph of the whole program
    /// than it did in the two analyses that `dependency` joins.
    overflows: bool,
}

fn write_lines(
    out: &mut impl Write,
    lines: impl IntoIterator<Item = String>,
) -> std::io::Result<()> {
    for line in lines {
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

/// Writes the lines of two sequences that are each in the order of their keys, in that order.
fn write_merged<'a, K: Ord>(
    out: &mut impl Write,
    first: impl IntoIterator<Item = (K, &'a str)>,
    second: impl IntoIterator<Item = (K, &'a str)>,
) -> std::io::Result<()> {
    let (mut first, mut second) = (first.into_iter().peekable(), second.into_iter().peekable());
    loop {
        let next = match (first.peek(), second.peek()) {
            (Some((left, _)), Some((right, _))) if right < left => second.next(),
            (Some(_), _) => first.next(),
            (None, _) => second.next(),
        };
        let Some((_, line)) = next else {
            return Ok(());
        };
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")?;
    }
}

impl KgModel {
    /// The graph of the analysis whose final module is `module` and whose declaration view the
    /// checker captured in `capture`, with locations from `inputs`.
    pub(crate) fn build(
        inputs: &[SourceInput<'_>],
        module: &CheckedModule,
        mut capture: Capture,
    ) -> Self {
        let recorded = capture.spliced.take();
        let table = SpanTable::new(inputs);
        let mut modules: Vec<ModuleInfo> = capture
            .modules
            .iter()
            .map(|module| ModuleInfo {
                id: module.id.clone(),
                key: module.key.clone(),
                origin: module.origin.clone(),
                source: module.source,
            })
            .collect();
        modules.sort_by(|a, b| a.id.cmp(&b.id));
        let mut nodes: Vec<NodeRow> = capture
            .nodes
            .iter()
            .filter_map(|node| {
                Some(NodeRow {
                    id: node.id.clone(),
                    kind: node.kind,
                    module: node.module.clone(),
                    name: node.name.clone(),
                    signature: node.signature.clone(),
                    params: node
                        .params
                        .iter()
                        .map(|param| ParamRow {
                            name: param.name.clone(),
                            ty: param.ty.clone(),
                            conv: param.conv,
                        })
                        .collect(),
                    result: node.result.clone(),
                    public: node.public,
                    export: node.export,
                    pure: node.pure,
                    doc: node.doc.clone(),
                    deprecated: node.deprecated.clone(),
                    origin: node.origin.clone(),
                    span: table.locate(node.span)?,
                })
            })
            .collect();
        nodes.sort_by(|a, b| a.id.cmp(&b.id));
        nodes.dedup();
        let mut edges: Vec<EdgeRow> = capture
            .edges
            .iter()
            .filter_map(|edge| {
                Some(EdgeRow {
                    rel: edge.rel,
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    args: edge.args.clone(),
                    span: table.locate(edge.span)?,
                })
            })
            .collect();
        edges.sort_by(|a, b| a.key().cmp(&b.key()).then_with(|| a.json().cmp(&b.json())));
        edges.dedup();
        let mut tests: Vec<TestRow> = capture
            .tests
            .iter()
            .filter_map(|test| {
                Some(TestRow {
                    id: test.id.clone(),
                    kind: test.kind,
                    module: test.module.clone(),
                    name: test.name.clone(),
                    index: test.index,
                    span: table.locate(test.span)?,
                })
            })
            .collect();
        tests.sort_by(|a, b| a.id.cmp(&b.id));
        let keys: BTreeMap<&str, &str> = modules
            .iter()
            .map(|module| (module.id.as_str(), module.key.as_str()))
            .collect();
        let mut facts: BTreeMap<String, Vec<FactsRow>> = BTreeMap::new();
        let module_of: BTreeMap<&str, &str> = capture
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node.module.as_str()))
            .collect();
        let (rows, scanned) = super::facts::build(module, &capture, &table);
        for (id, row) in rows {
            if let Some(key) = module_of
                .get(id.as_str())
                .and_then(|module| keys.get(module))
            {
                facts.entry((*key).to_owned()).or_default().push(row);
            }
        }
        let layouts = super::layout::build(module, &capture);
        let dependency_paths = modules
            .iter()
            .filter(|module| module.origin.starts_with("dependency:"))
            .filter_map(|module| inputs.get(module.source))
            .map(|input| input.path.replace('\\', "/"))
            .collect();
        let mut model = Self {
            modules,
            nodes,
            edges,
            tests,
            facts,
            layouts,
            dependency_paths,
            visited: [capture.visited as u64, scanned[0], scanned[1]],
            dependency: None,
            overflows: false,
        };
        if let Some(recorded) = recorded {
            model.splice(*recorded);
        }
        model
    }

    /// The keys of the modules of the dependency packages.
    fn dependency_modules(&self) -> impl Iterator<Item = &str> {
        self.modules
            .iter()
            .filter(|module| module.origin.starts_with("dependency:"))
            .map(|module| module.key.as_str())
    }

    /// The rows of the dependency sources of this graph, which must be the graph of a full
    /// analysis (PB27): the nodes, edges and tests whose span is in such a source, and the facts
    /// and layouts of the modules of the dependencies.
    pub(crate) fn dependency_graph(&self, generics: Vec<(String, String)>) -> DependencyGraph {
        debug_assert!(self.dependency.is_none());
        let owned = |span: &Location| self.dependency_paths.contains(&span.path);
        let file = |write: &dyn Fn(&mut Vec<u8>) -> std::io::Result<()>| {
            let mut bytes = Vec::new();
            // Writing to a vector does not fail.
            let _ = write(&mut bytes);
            bytes
        };
        let mut rows = DependencyRows {
            nodes: self
                .nodes
                .iter()
                .filter(|node| owned(&node.span))
                .map(|node| (node.id.clone(), node.json()))
                .collect(),
            edges: self
                .edges
                .iter()
                .filter(|edge| owned(&edge.span))
                .map(|edge| (edge.owned_key(), edge.json()))
                .collect(),
            tests: self
                .tests
                .iter()
                .filter(|test| owned(&test.span))
                .map(|test| (test.id.clone(), test.json()))
                .collect(),
            ..DependencyRows::default()
        };
        for key in self.dependency_modules() {
            if !self.facts(key).is_empty() {
                rows.facts
                    .insert(key.to_owned(), file(&|out| self.write_facts(key, out)));
            }
            if !self.layouts(key).is_empty() {
                rows.layouts
                    .insert(key.to_owned(), file(&|out| self.write_layout(key, out)));
            }
        }
        DependencyGraph {
            generics,
            visited: self.visited,
            rows,
        }
    }

    /// Replaces the rows of the dependency sources, which the analysis of this graph did not
    /// compute for the functions that it left out, with the ones that a full analysis recorded.
    fn splice(&mut self, recorded: DependencyGraph) {
        let limit = crate::check::kg_capture::VIEW_NODES as u64;
        self.overflows = self
            .visited
            .iter()
            .zip(&recorded.visited)
            .any(|(own, full)| own.saturating_add(*full) >= limit);
        let paths = &self.dependency_paths;
        self.nodes.retain(|node| !paths.contains(&node.span.path));
        self.edges.retain(|edge| !paths.contains(&edge.span.path));
        self.tests.retain(|test| !paths.contains(&test.span.path));
        let keys: BTreeSet<String> = self.dependency_modules().map(str::to_owned).collect();
        self.facts.retain(|key, _| !keys.contains(key));
        self.layouts.retain(|key, _| !keys.contains(key));
        self.dependency = Some(recorded.rows);
    }

    /// Whether the graph joins two analyses whose traversals could have run out of their budget
    /// over the whole program: its rows may then differ from those of one full analysis.
    pub(crate) fn overflows(&self) -> bool {
        self.overflows
    }

    /// The modules of the graph by ID.
    pub fn modules(&self) -> &[ModuleInfo] {
        &self.modules
    }

    pub fn nodes(&self) -> &[NodeRow] {
        &self.nodes
    }

    pub fn edges(&self) -> &[EdgeRow] {
        &self.edges
    }

    pub fn tests(&self) -> &[TestRow] {
        &self.tests
    }

    /// The facts rows of the module with this key, by ID.
    pub fn facts(&self, module: &str) -> &[FactsRow] {
        self.facts.get(module).map_or(&[], Vec::as_slice)
    }

    pub fn layouts(&self, module: &str) -> &[LayoutRow] {
        self.layouts.get(module).map_or(&[], Vec::as_slice)
    }

    pub fn write_nodes(&self, out: &mut impl Write) -> std::io::Result<()> {
        let Some(recorded) = &self.dependency else {
            return write_lines(out, self.nodes.iter().map(NodeRow::json));
        };
        let lines: Vec<String> = self.nodes.iter().map(NodeRow::json).collect();
        write_merged(
            out,
            self.nodes
                .iter()
                .zip(&lines)
                .map(|(node, line)| (node.id.as_str(), line.as_str())),
            recorded
                .nodes
                .iter()
                .map(|(id, line)| (id.as_str(), line.as_str())),
        )
    }

    pub fn write_edges(&self, out: &mut impl Write) -> std::io::Result<()> {
        let Some(recorded) = &self.dependency else {
            return write_lines(out, self.edges.iter().map(EdgeRow::json));
        };
        let lines: Vec<String> = self.edges.iter().map(EdgeRow::json).collect();
        write_merged(
            out,
            self.edges
                .iter()
                .zip(&lines)
                .map(|(edge, line)| ((edge.key(), line.as_str()), line.as_str())),
            recorded.edges.iter().map(|(key, line)| {
                let (rel, from, to, path, start, end) = key;
                let key = (
                    rel.as_str(),
                    from.as_str(),
                    to.as_str(),
                    path.as_str(),
                    *start,
                    *end,
                );
                ((key, line.as_str()), line.as_str())
            }),
        )
    }

    pub fn write_tests(&self, out: &mut impl Write) -> std::io::Result<()> {
        let Some(recorded) = &self.dependency else {
            return write_lines(out, self.tests.iter().map(TestRow::json));
        };
        let lines: Vec<String> = self.tests.iter().map(TestRow::json).collect();
        write_merged(
            out,
            self.tests
                .iter()
                .zip(&lines)
                .map(|(test, line)| (test.id.as_str(), line.as_str())),
            recorded
                .tests
                .iter()
                .map(|(id, line)| (id.as_str(), line.as_str())),
        )
    }

    /// The keys of the modules that have facts rows, ascending.
    pub fn fact_modules(&self) -> Vec<&str> {
        let recorded = self.dependency.iter().flat_map(|rows| rows.facts.keys());
        let mut keys: Vec<&str> = self
            .facts
            .iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(key, _)| key)
            .chain(recorded)
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    pub fn write_facts(&self, module: &str, out: &mut impl Write) -> std::io::Result<()> {
        match self
            .dependency
            .as_ref()
            .and_then(|rows| rows.facts.get(module))
        {
            Some(recorded) => out.write_all(recorded),
            None => write_lines(out, self.facts(module).iter().map(FactsRow::json)),
        }
    }

    /// The keys of the modules that have layout rows, ascending.
    pub fn layout_modules(&self) -> Vec<&str> {
        let recorded = self.dependency.iter().flat_map(|rows| rows.layouts.keys());
        let mut keys: Vec<&str> = self
            .layouts
            .iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(key, _)| key)
            .chain(recorded)
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    pub fn write_layout(&self, module: &str, out: &mut impl Write) -> std::io::Result<()> {
        match self
            .dependency
            .as_ref()
            .and_then(|rows| rows.layouts.get(module))
        {
            Some(recorded) => out.write_all(recorded),
            None => write_lines(out, self.layouts(module).iter().map(LayoutRow::json)),
        }
    }

    /// The keys of the facts rows that this build writes, in their order.
    pub fn fact_keys(&self) -> &'static [&'static str] {
        &FACT_KEYS
    }

    /// The IDs of every node, for the structural checks of the graph.
    pub fn node_ids(&self) -> BTreeSet<&str> {
        self.nodes.iter().map(|node| node.id.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_lines_are_in_the_order_of_their_keys() {
        let mut out = Vec::new();
        write_merged(
            &mut out,
            [("a", "1"), ("c", "3"), ("c", "4")],
            [("b", "2"), ("c", "5"), ("d", "6")],
        )
        .unwrap();
        // At equal keys the lines of the first sequence come first.
        assert_eq!(String::from_utf8(out).unwrap(), "1\n2\n3\n4\n5\n6\n");
    }

    #[test]
    fn a_spliced_graph_overflows_when_the_two_analyses_reach_a_budget() {
        let limit = crate::check::kg_capture::VIEW_NODES as u64;
        let spliced = |recorded: [u64; 3]| {
            let mut model = crate::kg::collect_sources(&[(
                "Main.tz",
                "def main :: unit -> i32 = \\() ->\n    do! IO.writeln \"text\"\n    0\n",
            )])
            .unwrap();
            model.splice(DependencyGraph {
                visited: recorded,
                ..DependencyGraph::default()
            });
            model
        };
        let visited = spliced([0; 3]).visited;
        assert!(!spliced([0; 3]).overflows());
        for slot in 0..3 {
            assert!(visited[slot] > 0, "{visited:?}");
            let mut recorded = [0; 3];
            recorded[slot] = limit - visited[slot];
            assert!(spliced(recorded).overflows(), "{slot}");
            recorded[slot] -= 1;
            assert!(!spliced(recorded).overflows(), "{slot}");
        }
    }
}
