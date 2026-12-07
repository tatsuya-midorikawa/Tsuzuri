//! The rows of the dependency packages in a project's knowledge graph, kept from one analysis to
//! the next (PB27, PB29 Phase 2).
//!
//! A `check` that writes the graph after an edit of the root package analyzes the program
//! without the functions of the dependencies that the summary leaves out (`package_summary`,
//! PB20), so it has no facts of those functions. The graph of the last full analysis recorded
//! the rows of the dependency sources that do not depend on root function bodies (`DependencyRows`):
//! declaration-view nodes, edges and declaration facts for non-reaching declarations, and
//! per-specialization instance facts (`InstanceFacts`) plus concrete type layouts (`layout_rows`)
//! reachable from dependency-only roots (`S_dep`). The reduced analysis supplies the root rows,
//! any retained `reaching`/`test`/`bench` dependency rows, and the specializations/layouts
//! requested from kept functions; `KgModel::splice` merges them deterministically without
//! relying on sequential function numbering.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::facts::{DeclFacts, InstanceEffect, InstanceFacts};
use super::model::{
    AllocSite, CopySiteRow, Location, LoopRow, OwnershipRow, ParallelRow, TrapSite,
};
use crate::cache::Sha256;

/// The version of the encoding. Bump it whenever the encoding or a row of the graph changes.
pub(crate) const GRAPH_FORMAT: u32 = 3;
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

/// The rows and pre-merged specialization facts of the dependency packages (PB27, PB29 Phase 2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DependencyRows {
    /// Node IDs of dependency functions whose texts can reach declarations of the root package
    /// (`Summary::reaching`); checked fresh by the reduced analysis rather than taken from here.
    pub(crate) reaching_nodes: BTreeSet<String>,
    /// The ID and the line of each recorded dependency node, by ID.
    pub(crate) nodes: Vec<(String, String)>,
    /// The key and the line of each recorded dependency edge, in the order of the file.
    pub(crate) edges: Vec<(EdgeKey, String)>,
    /// Pre-rendered `facts/<key>.jsonl` for dependency modules without `test`/`bench`/`reaching`
    /// nodes, reused directly when the reduced analysis adds no specializations in `key`.
    pub(crate) base_facts: BTreeMap<String, Vec<u8>>,
    /// Per dependency module `key`: `(node_id, DeclFacts)` for recorded function-like nodes.
    pub(crate) decls: BTreeMap<String, Vec<(String, DeclFacts)>>,
    /// Per dependency module `key`: `node_id -> spec_sig_key -> InstanceFacts` reachable from
    /// dependency-only roots (`S_dep`).
    pub(crate) instances: BTreeMap<String, BTreeMap<String, BTreeMap<String, InstanceFacts>>>,
    /// Pre-rendered `layout/<key>.jsonl` for dependency modules from `S_dep` + non-generic types.
    pub(crate) base_layouts: BTreeMap<String, Vec<u8>>,
    /// Per dependency module `key`: `layout_id -> json_line` for merging root-instantiated generic
    /// dependency types.
    pub(crate) layout_rows: BTreeMap<String, BTreeMap<String, String>>,
}

/// What the graph of a full analysis recorded for the dependency sources of a project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DependencyGraph {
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
    /// `(input_index, function_name)` of dependency functions that can reach root declarations.
    pub(crate) reaching: Vec<(usize, String)>,
}

#[derive(Default)]
struct StringTable {
    ids: HashMap<String, u32>,
    words: Vec<String>,
}

impl StringTable {
    fn intern(&mut self, value: &str) -> u32 {
        if let Some(&id) = self.ids.get(value) {
            return id;
        }
        let id = self.words.len() as u32;
        self.words.push(value.to_owned());
        self.ids.insert(value.to_owned(), id);
        id
    }
}

struct Writer {
    table: StringTable,
    body: Vec<u8>,
}

impl Writer {
    fn u32(&mut self, value: u32) {
        self.body.extend_from_slice(&value.to_le_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.body.extend_from_slice(&(value as u64).to_le_bytes());
    }

    fn bool(&mut self, value: bool) {
        self.body.push(u8::from(value));
    }

    fn str_id(&mut self, value: &str) {
        let id = self.table.intern(value);
        self.u32(id);
    }

    fn raw_bytes(&mut self, bytes: &[u8]) {
        self.usize(bytes.len());
        self.body.extend_from_slice(bytes);
    }

    fn raw_str(&mut self, value: &str) {
        self.raw_bytes(value.as_bytes());
    }

    fn opt_str(&mut self, value: Option<&str>) {
        match value {
            Some(text) => {
                self.bool(true);
                self.str_id(text);
            }
            None => self.bool(false),
        }
    }

    fn location(&mut self, loc: &Location) {
        self.str_id(&loc.path);
        self.usize(loc.start);
        self.usize(loc.end);
        self.usize(loc.line);
        self.usize(loc.column);
    }

    fn decl_facts(&mut self, decl: &DeclFacts) {
        self.usize(decl.events.len());
        for ev in &decl.events {
            self.location(&ev.span);
            self.str_id(&ev.event);
            self.str_id(&ev.var);
            self.opt_str(ev.to.as_deref());
        }
        self.str_id(&decl.recursion);
        self.usize(decl.loops.len());
        for lp in &decl.loops {
            self.location(&lp.span);
            self.str_id(&lp.kind);
        }
        self.bool(decl.truncated);
    }

    fn instance_facts(&mut self, inst: &InstanceFacts) {
        self.bool(inst.is_mono);
        self.usize(inst.effects.len());
        for (effect, eff) in &inst.effects {
            self.str_id(effect);
            self.usize(eff.order.0);
            self.usize(eff.order.1);
            self.usize(eff.order.2);
            self.location(&eff.span);
            self.usize(eff.length);
            self.usize(eff.via.len());
            for hop in &eff.via {
                self.str_id(hop);
            }
            self.usize(eff.left_out);
        }
        self.usize(inst.traps.len());
        for trap in &inst.traps {
            self.location(&trap.span);
            self.str_id(&trap.kind);
            self.bool(trap.proven);
        }
        self.usize(inst.allocations.len());
        for alloc in &inst.allocations {
            self.location(&alloc.span);
            self.str_id(&alloc.kind);
        }
        self.usize(inst.copies.len());
        for (site, var) in &inst.copies {
            self.location(&site.span);
            self.str_id(&site.ty);
            self.str_id(&site.kind);
            self.str_id(&site.cost);
            self.str_id(var);
        }
        self.usize(inst.parallel.len());
        for row in &inst.parallel {
            self.location(&row.span);
            self.str_id(&row.kind);
            self.str_id(&row.call);
            self.bool(row.parallel_safe);
            self.opt_str(row.reason.as_deref());
        }
        self.bool(inst.truncated);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    words: Vec<String>,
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

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn usize(&mut self) -> Option<usize> {
        usize::try_from(u64::from_le_bytes(self.take(8)?.try_into().ok()?)).ok()
    }

    fn bool(&mut self) -> Option<bool> {
        match *self.take(1)?.first()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn count(&mut self, least: usize) -> Option<usize> {
        let count = self.usize()?;
        (count.checked_mul(least)? <= self.bytes.len()).then_some(count)
    }

    fn raw_bytes(&mut self) -> Option<&'a [u8]> {
        let length = self.usize()?;
        self.take(length)
    }

    fn raw_str(&mut self) -> Option<String> {
        Some(std::str::from_utf8(self.raw_bytes()?).ok()?.to_owned())
    }

    fn str_id(&mut self) -> Option<String> {
        let id = self.u32()? as usize;
        self.words.get(id).cloned()
    }

    fn cow_id(&mut self) -> Option<Cow<'static, str>> {
        self.str_id().map(Cow::Owned)
    }

    fn opt_str(&mut self) -> Option<Option<String>> {
        if self.bool()? {
            self.str_id().map(Some)
        } else {
            Some(None)
        }
    }

    fn location(&mut self) -> Option<Location> {
        Some(Location {
            path: self.str_id()?,
            start: self.usize()?,
            end: self.usize()?,
            line: self.usize()?,
            column: self.usize()?,
        })
    }

    fn files(&mut self) -> Option<BTreeMap<String, Vec<u8>>> {
        let count = self.count(12)?;
        (0..count)
            .map(|_| Some((self.str_id()?, self.raw_bytes()?.to_vec())))
            .collect()
    }

    fn decl_facts(&mut self) -> Option<DeclFacts> {
        let ev_count = self.count(45)?;
        let mut events = Vec::with_capacity(ev_count);
        for _ in 0..ev_count {
            events.push(OwnershipRow {
                span: self.location()?,
                event: self.cow_id()?,
                var: self.str_id()?,
                to: self.opt_str()?,
            });
        }
        let recursion = self.cow_id()?;
        let loop_count = self.count(40)?;
        let mut loops = Vec::with_capacity(loop_count);
        for _ in 0..loop_count {
            loops.push(LoopRow {
                span: self.location()?,
                kind: self.cow_id()?,
            });
        }
        let truncated = self.bool()?;
        Some(DeclFacts {
            events,
            recursion,
            loops,
            truncated,
        })
    }

    fn instance_facts(&mut self) -> Option<InstanceFacts> {
        let is_mono = self.bool()?;
        let eff_count = self.count(84)?;
        let mut effects = BTreeMap::new();
        for _ in 0..eff_count {
            let name = self.str_id()?;
            let order = (self.usize()?, self.usize()?, self.usize()?);
            let span = self.location()?;
            let length = self.usize()?;
            let via_count = self.count(4)?;
            let mut via = Vec::with_capacity(via_count);
            for _ in 0..via_count {
                via.push(self.str_id()?);
            }
            let left_out = self.usize()?;
            effects.insert(
                name,
                InstanceEffect {
                    order,
                    span,
                    length,
                    via,
                    left_out,
                },
            );
        }
        let trap_count = self.count(41)?;
        let mut traps = Vec::with_capacity(trap_count);
        for _ in 0..trap_count {
            traps.push(TrapSite {
                span: self.location()?,
                kind: self.cow_id()?,
                proven: self.bool()?,
            });
        }
        let alloc_count = self.count(40)?;
        let mut allocations = Vec::with_capacity(alloc_count);
        for _ in 0..alloc_count {
            allocations.push(AllocSite {
                span: self.location()?,
                kind: self.cow_id()?,
            });
        }
        let copy_count = self.count(52)?;
        let mut copies = Vec::with_capacity(copy_count);
        for _ in 0..copy_count {
            copies.push((
                CopySiteRow {
                    span: self.location()?,
                    ty: self.str_id()?,
                    kind: self.cow_id()?,
                    cost: self.cow_id()?,
                },
                self.str_id()?,
            ));
        }
        let par_count = self.count(46)?;
        let mut parallel = Vec::with_capacity(par_count);
        for _ in 0..par_count {
            parallel.push(ParallelRow {
                span: self.location()?,
                kind: self.cow_id()?,
                call: self.cow_id()?,
                parallel_safe: self.bool()?,
                reason: self.opt_str()?,
            });
        }
        let truncated = self.bool()?;
        Some(InstanceFacts {
            is_mono,
            effects,
            traps,
            allocations,
            copies,
            parallel,
            truncated,
        })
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
        let mut writer = Writer {
            table: StringTable::default(),
            body: Vec::new(),
        };
        for visited in &self.visited {
            writer.body.extend_from_slice(&visited.to_le_bytes());
        }
        writer.usize(self.rows.reaching_nodes.len());
        for node in &self.rows.reaching_nodes {
            writer.str_id(node);
        }
        writer.usize(self.rows.nodes.len());
        for (id, line) in &self.rows.nodes {
            writer.str_id(id);
            writer.raw_str(line);
        }
        writer.usize(self.rows.edges.len());
        for ((rel, from, to, path, start, end), line) in &self.rows.edges {
            writer.str_id(rel);
            writer.str_id(from);
            writer.str_id(to);
            writer.str_id(path);
            writer.usize(*start);
            writer.usize(*end);
            writer.raw_str(line);
        }
        writer.usize(self.rows.base_facts.len());
        for (module, bytes) in &self.rows.base_facts {
            writer.str_id(module);
            writer.raw_bytes(bytes);
        }
        writer.usize(self.rows.decls.len());
        for (module, list) in &self.rows.decls {
            writer.str_id(module);
            writer.usize(list.len());
            for (node_id, decl) in list {
                writer.str_id(node_id);
                writer.decl_facts(decl);
            }
        }
        writer.usize(self.rows.instances.len());
        for (module, nodes) in &self.rows.instances {
            writer.str_id(module);
            writer.usize(nodes.len());
            for (node_id, specs) in nodes {
                writer.str_id(node_id);
                writer.usize(specs.len());
                for (sig_key, inst) in specs {
                    writer.str_id(sig_key);
                    writer.instance_facts(inst);
                }
            }
        }
        writer.usize(self.rows.base_layouts.len());
        for (module, bytes) in &self.rows.base_layouts {
            writer.str_id(module);
            writer.raw_bytes(bytes);
        }
        writer.usize(self.rows.layout_rows.len());
        for (module, map) in &self.rows.layout_rows {
            writer.str_id(module);
            writer.usize(map.len());
            for (id, line) in map {
                writer.str_id(id);
                writer.raw_str(line);
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&GRAPH_FORMAT.to_le_bytes());
        out.extend_from_slice(identity);
        out.extend_from_slice(key);
        out.extend_from_slice(root_world);
        out.push(contract_mode_byte(contracts));
        out.extend_from_slice(&(writer.table.words.len() as u64).to_le_bytes());
        for word in &writer.table.words {
            out.extend_from_slice(&(word.len() as u64).to_le_bytes());
            out.extend_from_slice(word.as_bytes());
        }
        out.extend_from_slice(&writer.body);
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
        if bytes.len() < HEADER_BYTES + 41 + CHECKSUM_BYTES || bytes.len() as u64 > MAX_GRAPH_BYTES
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
            words: Vec::new(),
        };
        let word_count = reader.count(8)?;
        let mut words = Vec::with_capacity(word_count);
        for _ in 0..word_count {
            words.push(reader.raw_str()?);
        }
        reader.words = words;
        let mut visited = [0u64; 3];
        for count in &mut visited {
            *count = u64::from_le_bytes(reader.take(8)?.try_into().ok()?);
        }
        let reach_count = reader.count(4)?;
        let mut reaching_nodes = BTreeSet::new();
        for _ in 0..reach_count {
            reaching_nodes.insert(reader.str_id()?);
        }
        let node_count = reader.count(12)?;
        let mut nodes = Vec::with_capacity(node_count);
        for _ in 0..node_count {
            nodes.push((reader.str_id()?, reader.raw_str()?));
        }
        let edge_count = reader.count(40)?;
        let mut edges = Vec::with_capacity(edge_count);
        for _ in 0..edge_count {
            let (rel, from, to, path) = (
                reader.str_id()?,
                reader.str_id()?,
                reader.str_id()?,
                reader.str_id()?,
            );
            let (start, end, line) = (reader.usize()?, reader.usize()?, reader.raw_str()?);
            edges.push(((rel, from, to, path, start, end), line));
        }
        let base_facts = reader.files()?;
        let decl_mod_count = reader.count(12)?;
        let mut decls = BTreeMap::new();
        for _ in 0..decl_mod_count {
            let module = reader.str_id()?;
            let item_count = reader.count(21)?;
            let mut list = Vec::with_capacity(item_count);
            for _ in 0..item_count {
                list.push((reader.str_id()?, reader.decl_facts()?));
            }
            decls.insert(module, list);
        }
        let inst_mod_count = reader.count(12)?;
        let mut instances = BTreeMap::new();
        for _ in 0..inst_mod_count {
            let module = reader.str_id()?;
            let node_map_count = reader.count(12)?;
            let mut node_map = BTreeMap::new();
            for _ in 0..node_map_count {
                let node_id = reader.str_id()?;
                let spec_count = reader.count(46)?;
                let mut spec_map = BTreeMap::new();
                for _ in 0..spec_count {
                    spec_map.insert(reader.str_id()?, reader.instance_facts()?);
                }
                node_map.insert(node_id, spec_map);
            }
            instances.insert(module, node_map);
        }
        let base_layouts = reader.files()?;
        let layout_mod_count = reader.count(12)?;
        let mut layout_rows = BTreeMap::new();
        for _ in 0..layout_mod_count {
            let module = reader.str_id()?;
            let item_count = reader.count(12)?;
            let mut map = BTreeMap::new();
            for _ in 0..item_count {
                map.insert(reader.str_id()?, reader.raw_str()?);
            }
            layout_rows.insert(module, map);
        }
        reader.bytes.is_empty().then_some(Self {
            visited,
            rows: DependencyRows {
                reaching_nodes,
                nodes,
                edges,
                base_facts,
                decls,
                instances,
                base_layouts,
                layout_rows,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> DependencyGraph {
        let loc = Location {
            path: "../sdk/A.tz".into(),
            start: 4,
            end: 9,
            line: 1,
            column: 5,
        };
        let mut effects = BTreeMap::new();
        effects.insert(
            "io".to_owned(),
            InstanceEffect {
                order: (1, 4, 9),
                span: loc.clone(),
                length: 1,
                via: vec!["IO.writeln".into()],
                left_out: 0,
            },
        );
        let inst = InstanceFacts {
            is_mono: true,
            effects,
            traps: vec![TrapSite {
                span: loc.clone(),
                kind: Cow::Borrowed("bounds_check"),
                proven: false,
            }],
            allocations: vec![AllocSite {
                span: loc.clone(),
                kind: Cow::Borrowed("array"),
            }],
            copies: vec![(
                CopySiteRow {
                    span: loc.clone(),
                    ty: "[i64]".into(),
                    kind: Cow::Borrowed("local"),
                    cost: Cow::Borrowed("length"),
                },
                "xs".into(),
            )],
            parallel: Vec::new(),
            truncated: false,
        };
        let decl = DeclFacts {
            events: vec![OwnershipRow {
                span: loc,
                event: Cow::Borrowed("move"),
                var: "x".into(),
                to: Some("Sdk::A.g".into()),
            }],
            recursion: Cow::Borrowed("none"),
            loops: Vec::new(),
            truncated: false,
        };
        DependencyGraph {
            visited: [3, 5, 8],
            rows: DependencyRows {
                reaching_nodes: BTreeSet::from(["Sdk::A.bridge".to_owned()]),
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
                base_facts: BTreeMap::from([("Sdk.A".to_owned(), b"{}\n".to_vec())]),
                decls: BTreeMap::from([("Sdk.A".to_owned(), vec![("Sdk::A.f".into(), decl)])]),
                instances: BTreeMap::from([(
                    "Sdk.A".to_owned(),
                    BTreeMap::from([(
                        "Sdk::A.f".to_owned(),
                        BTreeMap::from([("(i64)=>i64".to_owned(), inst)]),
                    )]),
                )]),
                base_layouts: BTreeMap::from([("Sdk.A".to_owned(), b"{}\n".to_vec())]),
                layout_rows: BTreeMap::from([(
                    "Sdk.A".to_owned(),
                    BTreeMap::from([("Sdk::A.Pair".to_owned(), "{\"id\":\"Sdk::A.Pair\"}".into())]),
                )]),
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
        for cut in [0, 10, HEADER_BYTES + 41, bytes.len() - 1] {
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
}
