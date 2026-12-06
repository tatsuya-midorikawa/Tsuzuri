//! The rows of the dependency packages in a project's knowledge graph, kept from one analysis to
//! the next (PB27).
//!
//! A `check` that writes the graph after an edit of the root package analyzes the program
//! without the functions of the dependencies that the summary leaves out (`package_summary`,
//! PB20), so it has no facts of those functions. The graph of the last full analysis recorded
//! the rows whose position is in a source of a dependency (`DependencyRows`): the nodes and the
//! edges by the source of their span, and the facts and the layouts by their module. The reduced
//! analysis gives the rows of the root package, and the two are written as one graph
//! (`KgModel::splice`). The rows of the tests and benchmarks are not recorded: the reduced
//! analysis leaves none out, and their indices count over the whole program, so a test that the
//! root package adds before them moves them.
//!
//! The recorded rows are those of the full analysis of the edited program when they do not
//! depend on the bodies of the root package:
//!
//! - The key of the summary holds the text of every dependency source, and the summary the
//!   interfaces of the root package (`root_world`). Names in a dependency resolve as they did.
//! - A declaration view row (a node, an edge, an ownership event, the recursion and the loops of
//!   a function) is read from the declarations and the abstract body of its own source.
//! - An instance view row (the effects and the sites of a function, the number of its
//!   specializations, the layout of a type) collects every instance of a declaration. A function
//!   that is not generic has one instance, whose facts follow from its body and the instances it
//!   calls, in turn. A generic function has the instances that its callers ask for, so a body of
//!   the root package must not be able to ask for one, neither in the recorded analysis nor in
//!   the reduced one: no text of the root package may name a generic function of a dependency,
//!   no member constraint may have its name, no generic function of a dependency is called by
//!   syntax that does not spell its name (a builder operation, an operator, an active
//!   recognizer), and the dependencies declare no generic type, no generic instance and no class
//!   with default methods (`generics`, `Summary::root_names`). Otherwise nothing is recorded, or
//!   the recorded rows are not used, and the whole program is analyzed.
//! - No function of a dependency may reach a body of the root package: a function that stays in
//!   the reduced analysis because its text spells a name of the root (`Plan::reaches_root`, PB27
//!   Phase 3) can call a function of the root or build a value of one of its types, and its facts
//!   follow those bodies. The recorded rows are then not used.
//! - The traversals of the graph that share one budget of nodes over all functions
//!   (`VIEW_NODES`) stop at the same node only when the budget does not run out: the nodes that
//!   the recorded analysis and the reduced analysis visited must stay under it together
//!   (`DependencyGraph::visited`, `KgModel::overflows`).

use std::collections::BTreeMap;

use crate::SourceInput;
use crate::cache::Sha256;
use crate::check::{CheckedModule, ModuleOrigin};
use crate::syntax::{Program, TypeExpr, TypeExprKind};

/// The version of the encoding. Bump it whenever the encoding or a row of the graph changes.
pub(crate) const GRAPH_FORMAT: u32 = 2;
const MAGIC: &[u8; 8] = b"TZDEPG\0\0";
const HEADER_BYTES: usize = 8 + 4 + 32 + 32;
const CHECKSUM_BYTES: usize = 32;
/// The largest file that is read or written.
pub(crate) const MAX_GRAPH_BYTES: u64 = 256 * 1024 * 1024;

fn contract_mode_byte(mode: crate::check::contracts::ContractMode) -> u8 {
    use crate::check::contracts::ContractMode;
    match mode {
        ContractMode::Off => 0,
        ContractMode::Check => 1,
        ContractMode::Test => 2,
        ContractMode::Prove => 3,
    }
}

/// The key of an edge, in the order of `edges.jsonl`: `rel`, `from`, `to`, and the path, start and
/// end of its span.
pub(crate) type EdgeKey = (String, String, String, String, usize, usize);

/// The rows of the sources of the dependency packages, as the graph's files hold them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DependencyRows {
    /// The ID and the line of each node, by ID.
    pub(crate) nodes: Vec<(String, String)>,
    /// The key and the line of each edge, in the order of the file.
    pub(crate) edges: Vec<(EdgeKey, String)>,
    /// The facts file of each module that has one, by module key.
    pub(crate) facts: BTreeMap<String, Vec<u8>>,
    /// The layout file of each module that has one, by module key.
    pub(crate) layouts: BTreeMap<String, Vec<u8>>,
}

/// What the graph of a full analysis recorded for the dependency sources of a project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DependencyGraph {
    /// The generic functions of the dependency sources: the last segment of the name of their
    /// module, and their name.
    pub(crate) generics: Vec<(String, String)>,
    /// The nodes that the traversals with a budget over the whole graph visited: the calls of
    /// the declaration view, the effects and the sites of the instance view.
    pub(crate) visited: [u64; 3],
    pub(crate) rows: DependencyRows,
}

/// Where the graph of a full analysis records the rows of the dependency sources.
#[derive(Clone, Debug)]
pub(crate) struct Ticket {
    pub(crate) path: std::path::PathBuf,
    pub(crate) identity: [u8; 32],
    pub(crate) key: [u8; 32],
    pub(crate) root_world: [u8; 32],
    pub(crate) contracts: crate::check::contracts::ContractMode,
    pub(crate) generics: Vec<(String, String)>,
}

/// Whether `ty` has a type variable.
fn open(ty: &TypeExpr) -> bool {
    match &ty.kind {
        TypeExprKind::Variable(_) => true,
        TypeExprKind::Named(_) | TypeExprKind::Length(_) | TypeExprKind::Dyn(_) => false,
        TypeExprKind::Apply(_, arguments) | TypeExprKind::AnonymousUnion(arguments) => {
            arguments.iter().any(open)
        }
        TypeExprKind::Tuple(elements) => elements.iter().any(open),
        TypeExprKind::Function(parameters, result) => parameters.iter().any(open) || open(result),
        TypeExprKind::FixedArray(element, length) => open(element) || open(length),
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => open(inner),
    }
}

/// Whether `program` declares no generic type, no generic instance, no class with default
/// methods and no generic active recognizer. A recognizer is a generated function (so it is not
/// among the generic declarations of the checked module) that a pattern calls by the names of
/// its cases.
fn closed(program: &Program) -> bool {
    program
        .records
        .iter()
        .all(|record| record.parameters.is_empty() && record.regions.is_empty())
        && program
            .unions
            .iter()
            .all(|union| union.parameters.is_empty())
        && program
            .classes
            .iter()
            .all(|class| class.defaults.is_empty())
        && program.instances.iter().all(|instance| {
            instance.constraints.is_empty()
                && !open(&instance.ty)
                && !instance.extra_args.iter().any(open)
        })
        && program.functions.iter().all(|function| {
            !program
                .active_patterns
                .iter()
                .any(|active| active.function == function.name.text)
                || !(function
                    .parameters
                    .iter()
                    .any(|parameter| open(&parameter.ty))
                    || open(&function.result))
        })
}

/// The generic functions of the dependency sources of an analysis that passed, by the last
/// segment of their module's name and their name: `programs` holds the module name and the
/// program of each input, and `module` is the checked program. `None` when the rows of the
/// dependency sources could depend on the root package in a way that the names of functions do
/// not show: a dependency declares a generic type (the layouts of its instances follow the types
/// that the root package builds), a generic instance or a class with default methods (their
/// methods are reached by dispatch), a generic active recognizer (a pattern calls it), a generic
/// function that syntax calls without spelling its name (an operation of a computation builder,
/// an operator), or a generic declaration that is not a function of its module.
pub(crate) fn generics<'p>(
    inputs: &[SourceInput<'_>],
    programs: impl IntoIterator<Item = (&'p str, &'p Program)>,
    module: &CheckedModule,
) -> Option<Vec<(String, String)>> {
    let dependency =
        |input: &SourceInput<'_>| input.origin == ModuleOrigin::User && input.package.is_some();
    // The functions that each dependency module declares, by the name of the module.
    let mut declared: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (input, (name, program)) in inputs.iter().zip(programs) {
        if !dependency(input) {
            continue;
        }
        if !closed(program) {
            return None;
        }
        declared.entry(name).or_default().extend(
            program
                .functions
                .iter()
                .map(|function| function.name.text.as_str()),
        );
    }
    let mut found = Vec::new();
    for generic in &module.generic_declarations {
        let input = generic.span.source.and_then(|source| inputs.get(source))?;
        if !dependency(input) {
            continue;
        }
        // `module.name`: the name of a function has no `.`.
        let (owner, name) = generic.qualified_name.rsplit_once('.')?;
        // The operations of a computation builder (`Return`, `Bind`...) are called by the
        // syntax of a block, through the name of the builder, an alias or an inferred builder,
        // and an operator by its symbol: no text spells such a name (`Summary::root_names`).
        if !crate::package_summary::plain_name(name) {
            return None;
        }
        if !declared
            .get(owner)
            .is_some_and(|functions| functions.contains(&name))
        {
            return None;
        }
        let stem = owner.rsplit('.').next().unwrap_or(owner);
        found.push((stem.to_owned(), name.to_owned()));
    }
    found.sort();
    found.dedup();
    Some(found)
}

fn number(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&(value as u64).to_le_bytes());
}

fn text(out: &mut Vec<u8>, value: &[u8]) {
    number(out, value.len());
    out.extend_from_slice(value);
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

    fn number(&mut self) -> Option<usize> {
        usize::try_from(u64::from_le_bytes(self.take(8)?.try_into().ok()?)).ok()
    }

    /// A count of items that each take at least `least` bytes, so that a count that the rest of
    /// the file cannot hold is rejected before anything is reserved for it.
    fn count(&mut self, least: usize) -> Option<usize> {
        let count = self.number()?;
        (count.checked_mul(least)? <= self.bytes.len()).then_some(count)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = self.number()?;
        self.take(length)
    }

    fn text(&mut self) -> Option<String> {
        Some(std::str::from_utf8(self.bytes()?).ok()?.to_owned())
    }

    fn pairs(&mut self) -> Option<Vec<(String, String)>> {
        let count = self.count(16)?;
        (0..count)
            .map(|_| Some((self.text()?, self.text()?)))
            .collect()
    }

    fn files(&mut self) -> Option<BTreeMap<String, Vec<u8>>> {
        let count = self.count(16)?;
        (0..count)
            .map(|_| Some((self.text()?, self.bytes()?.to_vec())))
            .collect()
    }
}

fn pairs(out: &mut Vec<u8>, values: &[(String, String)]) {
    number(out, values.len());
    for (first, second) in values {
        text(out, first.as_bytes());
        text(out, second.as_bytes());
    }
}

fn files(out: &mut Vec<u8>, values: &BTreeMap<String, Vec<u8>>) {
    number(out, values.len());
    for (name, bytes) in values {
        text(out, name.as_bytes());
        text(out, bytes);
    }
}

impl DependencyGraph {
    /// The file of the graph for the summary `key` with the root interfaces `root_world` and
    /// `contracts`, written by the compiler `identity`.
    pub(crate) fn encode(
        &self,
        identity: &[u8; 32],
        key: &[u8; 32],
        root_world: &[u8; 32],
        contracts: crate::check::contracts::ContractMode,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&GRAPH_FORMAT.to_le_bytes());
        out.extend_from_slice(identity);
        out.extend_from_slice(key);
        out.extend_from_slice(root_world);
        out.push(contract_mode_byte(contracts));
        for visited in &self.visited {
            out.extend_from_slice(&visited.to_le_bytes());
        }
        pairs(&mut out, &self.generics);
        pairs(&mut out, &self.rows.nodes);
        number(&mut out, self.rows.edges.len());
        for ((rel, from, to, path, start, end), line) in &self.rows.edges {
            for part in [rel, from, to, path, line] {
                text(&mut out, part.as_bytes());
            }
            number(&mut out, *start);
            number(&mut out, *end);
        }
        files(&mut out, &self.rows.facts);
        files(&mut out, &self.rows.layouts);
        let mut hash = Sha256::new();
        hash.update(&out);
        out.extend_from_slice(&hash.finalize());
        out
    }

    /// Reads a file that `encode` wrote for `identity`, `key`, `root_world` and `contracts`.
    /// `None` for any other bytes.
    pub(crate) fn decode(
        bytes: &[u8],
        identity: &[u8; 32],
        key: &[u8; 32],
        root_world: &[u8; 32],
        contracts: crate::check::contracts::ContractMode,
    ) -> Option<Self> {
        if bytes.len() < HEADER_BYTES + 33 + CHECKSUM_BYTES || bytes.len() as u64 > MAX_GRAPH_BYTES
        {
            return None;
        }
        let (body, checksum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
        if &body[..8] != MAGIC
            || body[8..12] != GRAPH_FORMAT.to_le_bytes()
            || &body[12..44] != identity
            || &body[44..76] != key
            || &body[76..108] != root_world
            || body[108] != contract_mode_byte(contracts)
        {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(body);
        if hash.finalize()[..] != *checksum {
            return None;
        }
        let mut reader = Reader {
            bytes: &body[HEADER_BYTES + 33..],
        };
        let mut visited = [0u64; 3];
        for count in &mut visited {
            *count = u64::from_le_bytes(reader.take(8)?.try_into().ok()?);
        }
        let generics = reader.pairs()?;
        let nodes = reader.pairs()?;
        let edge_count = reader.count(56)?;
        let mut edges = Vec::with_capacity(edge_count);
        for _ in 0..edge_count {
            let (rel, from, to, path, line) = (
                reader.text()?,
                reader.text()?,
                reader.text()?,
                reader.text()?,
                reader.text()?,
            );
            edges.push((
                (rel, from, to, path, reader.number()?, reader.number()?),
                line,
            ));
        }
        let facts = reader.files()?;
        let layouts = reader.files()?;
        reader.bytes.is_empty().then_some(Self {
            generics,
            visited,
            rows: DependencyRows {
                nodes,
                edges,
                facts,
                layouts,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> DependencyGraph {
        DependencyGraph {
            generics: vec![("Shapes".into(), "twice".into())],
            visited: [3, 5, 8],
            rows: DependencyRows {
                nodes: vec![("Sdk::A.f".into(), "{\"id\":\"Sdk::A.f\"}".into())],
                edges: vec![(
                    (
                        "calls".into(),
                        "Sdk::A.f".into(),
                        "Sdk::A.g".into(),
                        "../sdk/A.tz".into(),
                        4,
                        9,
                    ),
                    "{\"rel\":\"calls\"}".into(),
                )],
                facts: BTreeMap::from([("Sdk.A".to_owned(), b"{}\n".to_vec())]),
                layouts: BTreeMap::from([("Sdk.A".to_owned(), Vec::new())]),
            },
        }
    }

    #[test]
    fn the_encoding_round_trips_and_rejects_other_bytes() {
        use crate::check::contracts::ContractMode;
        let graph = graph();
        let (identity, key, world) = ([1; 32], [2; 32], [3; 32]);
        let bytes = graph.encode(&identity, &key, &world, ContractMode::Check);
        assert_eq!(
            DependencyGraph::decode(&bytes, &identity, &key, &world, ContractMode::Check),
            Some(graph)
        );
        assert_eq!(
            DependencyGraph::decode(&bytes, &identity, &key, &world, ContractMode::Off),
            None
        );
        assert_eq!(
            DependencyGraph::decode(&bytes, &[9; 32], &key, &world, ContractMode::Check),
            None
        );
        assert_eq!(
            DependencyGraph::decode(&bytes, &identity, &[9; 32], &world, ContractMode::Check),
            None
        );
        assert_eq!(
            DependencyGraph::decode(&bytes, &identity, &key, &[9; 32], ContractMode::Check),
            None
        );
        for cut in [0, 10, HEADER_BYTES + 33, bytes.len() - 1] {
            assert_eq!(
                DependencyGraph::decode(
                    &bytes[..cut],
                    &identity,
                    &key,
                    &world,
                    ContractMode::Check
                ),
                None,
                "{cut}"
            );
        }
        for at in [0, 9, 108, 120, bytes.len() / 2, bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert_eq!(
                DependencyGraph::decode(&changed, &identity, &key, &world, ContractMode::Check),
                None,
                "{at}"
            );
        }
    }

    #[test]
    fn a_program_with_a_generic_type_or_instance_is_not_closed() {
        let parse = |text: &str| {
            crate::parser::parse_with_source_all(text, 0, crate::syntax::Edition::LATEST).unwrap()
        };
        for text in [
            "record Pair { left: i64 }\n\nunion Tone = Low | High of i64\n",
            "record Pair { left: i64 }\n\ninstance Display<Pair> {\n    fn display pair = \"p\"\n}\n",
            "def twice :: Add<'a> -> 'a = \\value -> value + value\n",
            "def (|Even|_|) :: i64 -> bool = \\value -> value % 2 == 0\n",
        ] {
            assert!(closed(&parse(text)), "{text}");
        }
        for text in [
            "def (|Present|_|) :: 'a -> Maybe<'a> = \\value -> Some value\n",
            "record Crate<'a> { value: 'a }\n",
            "union Choice<'a> = Nothing | Just of 'a\n",
            "instance Eq<'a> => Eq<Maybe<'a>> {\n    fn eq left right = true\n}\n",
            "instance Display<['a]> {\n    fn display values = \"list\"\n}\n",
        ] {
            assert!(!closed(&parse(text)), "{text}");
        }
    }

    #[test]
    fn a_type_with_a_variable_is_open() {
        let parse = |text: &str| {
            let source = format!("def f :: {text} -> i64 = \\x -> 0\n");
            let program =
                crate::parser::parse_with_source_all(&source, 0, crate::syntax::Edition::LATEST)
                    .unwrap();
            program.functions[0].parameters[0].ty.clone()
        };
        for text in [
            "'a",
            "['a]",
            "Maybe<'a>",
            "i64 * 'a",
            "ref 'a",
            "('a -> i64)",
        ] {
            assert!(open(&parse(text)), "{text}");
        }
        for text in ["i64", "[i64]", "Maybe<string>", "i64 * bool", "ref string"] {
            assert!(!open(&parse(text)), "{text}");
        }
    }
}
