//! The facts of the function-like nodes (G26 phases 3 to 6): effects, sites, ownership events,
//! recursion, loops and specializations. The instance view (the final, specialized module) gives
//! what needs concrete types; each final function belongs to the declaration it came from (its
//! root, appendix C2), and a declaration collects the facts of all its instances.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::effects;
use super::model::{
    AllocSite, CopySiteRow, EffectSite, FactsRow, Location, LoopRow, OwnershipRow, ParallelRow,
    SpanTable, TrapSite,
};
use super::sites;
use crate::check::kg_capture::{Capture, FUNCTION_NODES, VIEW_NODES};
use crate::check::{
    Builtin, CheckedFunction, CheckedModule, FunctionRef, ModuleOrigin, Signature, Type,
    TypeContext, TypedExprKind,
};
use crate::copies::{CopyCost, CopyKind};
use crate::diagnostic::Span;

/// Every array of a facts row keeps at most this many elements (G26 rule 6).
pub(crate) const ARRAY_LIMIT: usize = 100;

/// The specialized user function (`at` in `module.functions`) that `index` belongs to after
/// unwinding lifted `$lambda` and `$once` closures; `None` for std functions and generated helpers.
fn owner_instance(module: &CheckedModule, index: usize) -> Option<usize> {
    let mut at = index;
    for _ in 0..module.functions.len() {
        let function = &module.functions[at];
        if matches!(function.module.as_str(), "$lambda" | "$once") {
            match function.origin.parent {
                Some(parent) if parent != at => {
                    at = parent;
                    continue;
                }
                _ => return None,
            }
        }
        if function.module.starts_with('$') || function.origin.module == ModuleOrigin::Std {
            return None;
        }
        return Some(at);
    }
    None
}

/// Structural specialization identity of a concrete `Type`, independent of sequential IDs (PB29).
fn canonical_type_key(
    ty: &Type,
    types: &TypeContext<'_>,
    modules: &BTreeMap<String, String>,
) -> String {
    match ty {
        Type::Function(parameters, result) => format!(
            "{}fn[{}]({})->{}",
            if parameters.pure { "pure " } else { "" },
            parameters.len(),
            parameters
                .iter()
                .map(|param| canonical_type_key(param, types, modules))
                .collect::<Vec<_>>()
                .join(","),
            canonical_type_key(result, types, modules)
        ),
        Type::Tuple(elements) => format!(
            "tuple[{}]({})",
            elements.len(),
            elements
                .iter()
                .map(|elem| canonical_type_key(elem, types, modules))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Type::Reference(inner, mutable) => format!(
            "ref{}({})",
            if *mutable { "_mut" } else { "" },
            canonical_type_key(inner, types, modules)
        ),
        Type::Record(id, args) => {
            let head = super::ids::type_id_text(&Type::Record(*id, Box::new([])), types, modules);
            if args.is_empty() {
                head
            } else {
                format!(
                    "{head}<{}>",
                    args.iter()
                        .map(|arg| canonical_type_key(arg, types, modules))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        }
        Type::Union(id, args) if !types.unions[*id].is_anonymous() => {
            let head = super::ids::type_id_text(&Type::Union(*id, Box::new([])), types, modules);
            if args.is_empty() {
                head
            } else {
                format!(
                    "{head}<{}>",
                    args.iter()
                        .map(|arg| canonical_type_key(arg, types, modules))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        }
        _ => super::ids::type_id_text(ty, types, modules),
    }
}

fn signature_key(
    signature: &Signature,
    types: &TypeContext<'_>,
    modules: &BTreeMap<String, String>,
) -> String {
    format!(
        "({})=>{}",
        signature
            .parameters
            .iter()
            .map(|param| canonical_type_key(param, types, modules))
            .collect::<Vec<_>>()
            .join(","),
        canonical_type_key(&signature.result, types, modules)
    )
}

struct Reachability<'a> {
    children: Vec<Vec<usize>>,
    has_drops: bool,
    types: TypeContext<'a>,
}

impl<'a> Reachability<'a> {
    fn new(module: &'a CheckedModule) -> Self {
        let count = module.functions.len();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (id, function) in module.functions.iter().enumerate() {
            if matches!(function.module.as_str(), "$lambda" | "$once")
                && let Some(parent) = function.origin.parent
                && parent < count
            {
                children[parent].push(id);
            }
        }
        Self {
            children,
            has_drops: !module.user_drops.is_empty(),
            types: module.types(),
        }
    }

    fn note_type(
        &self,
        module: &CheckedModule,
        ty: &Type,
        seen_drop_types: &mut BTreeSet<Type>,
        out: &mut Vec<usize>,
    ) {
        if !self.has_drops {
            return;
        }
        let mut stack = vec![ty.clone()];
        while let Some(current) = stack.pop() {
            if !seen_drop_types.insert(current.clone()) {
                continue;
            }
            if let Some(&drop_fn) = module.user_drops.get(&current) {
                out.push(drop_fn);
            }
            match &current {
                Type::Record(id, args) => {
                    stack.extend(args.iter().cloned());
                    stack.extend(self.types.record_fields(*id, args));
                }
                Type::Union(id, args) => {
                    stack.extend(args.iter().cloned());
                    stack.extend(self.types.union_payloads(*id, args).into_iter().flatten());
                }
                Type::Array(inner)
                | Type::ArrayView(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::Once(inner)
                | Type::Reference(inner, _)
                | Type::Shared(inner, _) => stack.push((**inner).clone()),
                Type::FixedArray(element, _) => stack.push((**element).clone()),
                Type::Tuple(elements) => stack.extend(elements.iter().cloned()),
                _ => {}
            }
        }
    }

    /// Direct callees of `id` in the specialized module: calls, closures, implicit `Drop`
    /// instances, and `Dyn.of` vtable slots (shared by `dependency_reachable` and `tested_by_edges`).
    fn outgoing(
        &self,
        module: &CheckedModule,
        id: usize,
        seen_drop_types: &mut BTreeSet<Type>,
        packed_dyn: &mut BTreeSet<(crate::check::DynType, Type)>,
        out: &mut Vec<usize>,
    ) {
        let function = &module.functions[id];
        for ty in function
            .signature
            .parameters
            .iter()
            .chain([&function.signature.result])
            .chain(function.parameters.iter().map(|local| &local.ty))
        {
            self.note_type(module, ty, seen_drop_types, out);
        }
        let mut exprs = vec![&function.body];
        while let Some(expr) = exprs.pop() {
            self.note_type(module, &expr.ty, seen_drop_types, out);
            match &expr.kind {
                TypedExprKind::Function(FunctionRef::User(callee))
                | TypedExprKind::Closure(callee, _) => {
                    out.push(*callee);
                }
                TypedExprKind::Function(FunctionRef::Builtin(instance))
                    if instance.builtin == Builtin::DynOf =>
                {
                    if let [value, Type::Dyn(target)] = instance.types.as_slice()
                        && !matches!(value, Type::Dyn(_))
                    {
                        let mut keys = vec![target.vtable_key()];
                        while let Some(key) = keys.pop() {
                            if !packed_dyn.insert((key.clone(), value.clone())) {
                                continue;
                            }
                            if let Some(slots) = module.vtables.get(&(key.clone(), value.clone())) {
                                out.extend(slots.iter().copied());
                            }
                            if let Some(layout) = module.dyn_layouts.get(&key) {
                                keys.extend(layout.upcasts.iter().cloned());
                            }
                        }
                    }
                }
                _ => {}
            }
            exprs.extend(expr.children());
        }
    }
}

/// Reachability in `module.functions` starting from `seeds`, following calls, closures, lifted
/// lambdas, implicit `Drop` instances and `Dyn.of` vtable slots (PB29 Phase 2).
pub(crate) fn dependency_reachable(module: &CheckedModule, seeds: &[usize]) -> Vec<bool> {
    let count = module.functions.len();
    let reach = Reachability::new(module);
    let mut visited = vec![false; count];
    let mut pending = Vec::new();
    let mut seen_drop_types = BTreeSet::new();
    let mut packed_dyn = BTreeSet::new();
    let mut out = Vec::new();
    let enqueue = |id: usize, visited: &mut [bool], pending: &mut Vec<usize>| {
        if id < count && !std::mem::replace(&mut visited[id], true) {
            pending.push(id);
        }
    };
    for &seed in seeds {
        enqueue(seed, &mut visited, &mut pending);
    }
    while let Some(id) = pending.pop() {
        for &child in &reach.children[id] {
            enqueue(child, &mut visited, &mut pending);
        }
        out.clear();
        reach.outgoing(module, id, &mut seen_drop_types, &mut packed_dyn, &mut out);
        for &callee in &out {
            enqueue(callee, &mut visited, &mut pending);
        }
    }
    visited
}

fn tested_by_target<'a>(function: &CheckedFunction, capture: &'a Capture) -> Option<&'a str> {
    if function.module.starts_with('$') {
        return None;
    }
    let base = function
        .name
        .split(".$mono.")
        .next()
        .unwrap_or(&function.name);
    let key = (function.module.clone(), base.to_owned());
    capture
        .function_ids
        .get(&key)
        .or_else(|| capture.default_function_ids.get(&key))
        .map(String::as_str)
}

/// `tested_by` (GC88): built from the specialized `CheckedModule` so tuple/option `Eq`, `Drop`,
/// default class methods, constrained member calls, and `Dyn.of` vtables are exact per test.
pub(crate) fn tested_by_edges(
    module: &CheckedModule,
    capture: &Capture,
    table: &SpanTable,
) -> Vec<super::model::EdgeRow> {
    use crate::check::kg_capture::{TESTED_BY_DEPTH, TESTED_BY_LIMIT};
    use std::collections::VecDeque;

    let count = module.functions.len();
    let reach = Reachability::new(module);
    let callable_ids: BTreeSet<&str> = capture
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, "def" | "method" | "extern") && node.name != "$entry")
        .map(|node| node.id.as_str())
        .collect();
    let test_ids: BTreeSet<&str> = capture
        .nodes
        .iter()
        .filter(|node| node.kind == "test")
        .map(|node| node.id.as_str())
        .collect();
    let mut test_fns: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (id, function) in module.functions.iter().enumerate() {
        if let Some(node_id) = tested_by_target(function, capture)
            && test_ids.contains(node_id)
        {
            test_fns.entry(node_id).or_default().push(id);
        }
    }
    let mut edges = Vec::new();
    let mut buf = Vec::new();
    for test in capture.nodes.iter().filter(|node| node.kind == "test") {
        let Some(seeds) = test_fns.get(test.id.as_str()) else {
            continue;
        };
        let Some(span) = table.locate(test.span) else {
            continue;
        };
        let mut visited_depth = vec![usize::MAX; count];
        let mut queue = VecDeque::new();
        for &seed in seeds {
            if seed < count && visited_depth[seed] == usize::MAX {
                visited_depth[seed] = 0;
                queue.push_back((seed, 0usize));
            }
        }
        let mut seen_drop_types = BTreeSet::new();
        let mut packed_dyn = BTreeSet::new();
        let mut emitted = BTreeSet::new();
        while let Some((id, depth)) = queue.pop_front() {
            if depth > visited_depth[id] {
                continue;
            }
            if depth > 0
                && let Some(node_id) = tested_by_target(&module.functions[id], capture)
                && callable_ids.contains(node_id)
                && emitted.insert(node_id)
            {
                edges.push(super::model::EdgeRow {
                    rel: "tested_by",
                    from: node_id.to_owned(),
                    to: test.id.clone(),
                    args: None,
                    span: span.clone(),
                });
                if emitted.len() == TESTED_BY_LIMIT {
                    break;
                }
            }
            for &child in &reach.children[id] {
                if depth < visited_depth[child] {
                    visited_depth[child] = depth;
                    queue.push_front((child, depth));
                }
            }
            if depth < TESTED_BY_DEPTH {
                buf.clear();
                reach.outgoing(module, id, &mut seen_drop_types, &mut packed_dyn, &mut buf);
                for &next in &buf {
                    if next < count && depth + 1 < visited_depth[next] {
                        visited_depth[next] = depth + 1;
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
    }
    edges
}

/// The name of each final function in the chains of `effect_sites`: a node's ID, or an std
/// function's `Module.name`; lifted lambdas and generated helpers have none.
fn chain_names(module: &CheckedModule, capture: &Capture) -> Vec<Option<String>> {
    module
        .functions
        .iter()
        .map(|function| {
            if function.module.starts_with('$') {
                return None;
            }
            let base = function
                .name
                .split(".$mono.")
                .next()
                .unwrap_or(&function.name);
            if function.origin.module == ModuleOrigin::Std {
                return (!base.starts_with('$')).then(|| format!("{}.{base}", function.module));
            }
            capture
                .function_ids
                .get(&(function.module.clone(), base.to_owned()))
                .cloned()
        })
        .collect()
}

fn copy_kind(kind: CopyKind) -> &'static str {
    match kind {
        CopyKind::Local => "local",
        CopyKind::Field => "field",
        CopyKind::Element => "element",
        CopyKind::Tail => "tail",
        CopyKind::Payload => "payload",
        CopyKind::Dereference => "dereference",
        CopyKind::Temporary => "temporary",
    }
}

fn copy_cost(cost: CopyCost) -> &'static str {
    match cost {
        CopyCost::Length => "length",
        CopyCost::Environment => "environment",
    }
}

/// One effect site candidate collected from a specialization instance (PB29 Phase 2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstanceEffect {
    pub(crate) order: (usize, usize, usize),
    pub(crate) span: Location,
    pub(crate) length: usize,
    pub(crate) via: Vec<String>,
    pub(crate) left_out: usize,
}

/// Facts collected for one specialization `(node_id, spec_sig_key)` before merging into a row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstanceFacts {
    pub(crate) is_mono: bool,
    pub(crate) effects: BTreeMap<String, InstanceEffect>,
    pub(crate) traps: Vec<TrapSite>,
    pub(crate) allocations: Vec<AllocSite>,
    pub(crate) copies: Vec<(CopySiteRow, String)>,
    pub(crate) parallel: Vec<ParallelRow>,
    pub(crate) truncated: bool,
}

/// Declaration-view facts of one function-like node, independent of its specializations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeclFacts {
    pub(crate) events: Vec<OwnershipRow>,
    pub(crate) recursion: Cow<'static, str>,
    pub(crate) loops: Vec<LoopRow>,
    pub(crate) truncated: bool,
}

/// Pre-row facts of an analysis, split into declaration facts and per-specialization instance facts.
#[derive(Default)]
pub(crate) struct CollectedFacts {
    pub(crate) decls: BTreeMap<String, DeclFacts>,
    pub(crate) instances: BTreeMap<String, BTreeMap<String, InstanceFacts>>,
    pub(crate) dep_only_instances: Option<BTreeMap<String, BTreeMap<String, InstanceFacts>>>,
    pub(crate) dep_reachable_fns: Option<Vec<bool>>,
}

/// The sources of `check --report parallel` as the graph sees them: paths relative to the root.
struct ReportSources<'t, 'a>(&'t SpanTable<'a>);

impl crate::parallel_report::Sources for ReportSources<'_, '_> {
    fn text(&self, span: Span) -> &str {
        self.0.source(span).map_or("", |(_, text)| text)
    }

    fn path(&self, span: Span) -> String {
        self.0
            .source(span)
            .map_or_else(String::new, |(path, _)| path.to_owned())
    }
}

/// Sorts, removes duplicates and keeps at most `ARRAY_LIMIT` elements, counting the dropped ones
/// under `key` in `truncated`.
fn limit<T: Ord>(mut values: Vec<T>, key: &str, truncated: &mut BTreeMap<String, usize>) -> Vec<T> {
    values.sort();
    values.dedup();
    if values.len() > ARRAY_LIMIT {
        truncated.insert(key.to_owned(), values.len() - ARRAY_LIMIT);
        values.truncate(ARRAY_LIMIT);
    }
    values
}

/// Builds one `FactsRow` from its declaration facts and its merged specialization instances.
/// Tie-breaking across specializations uses `(order, length, via, spec_key)`, independent of
/// sequential function numbering (PB29 Phase 2).
pub(crate) fn row_from_parts(
    id: &str,
    decl: &DeclFacts,
    instances: Option<&BTreeMap<String, InstanceFacts>>,
) -> FactsRow {
    let mut best_effects: BTreeMap<&str, (&str, &InstanceEffect)> = BTreeMap::new();
    let mut copied: Vec<(CopySiteRow, String)> = Vec::new();
    let mut alloc_sites: Vec<AllocSite> = Vec::new();
    let mut traps: BTreeMap<(Location, Cow<'static, str>), bool> = BTreeMap::new();
    let mut parallel: Vec<ParallelRow> = Vec::new();
    let mut specializations = 0usize;
    let mut any_truncated = decl.truncated;
    if let Some(instances) = instances {
        for (spec_key, inst) in instances {
            if inst.is_mono {
                specializations += 1;
            }
            any_truncated |= inst.truncated;
            for (effect, candidate) in &inst.effects {
                let replace = match best_effects.get(effect.as_str()) {
                    Some(&(best_key, best)) => {
                        (
                            candidate.order,
                            candidate.length,
                            &candidate.via,
                            spec_key.as_str(),
                        ) < (best.order, best.length, &best.via, best_key)
                    }
                    None => true,
                };
                if replace {
                    best_effects.insert(effect.as_str(), (spec_key.as_str(), candidate));
                }
            }
            copied.extend(inst.copies.iter().cloned());
            alloc_sites.extend(inst.allocations.iter().cloned());
            for site in &inst.traps {
                let proven = traps
                    .entry((site.span.clone(), site.kind.clone()))
                    .or_insert(true);
                *proven &= site.proven;
            }
            parallel.extend(inst.parallel.iter().cloned());
        }
    }
    let mut truncated = BTreeMap::new();
    if any_truncated {
        truncated.insert("nodes".to_owned(), 1);
    }
    let effect_names: Vec<String> = best_effects.keys().map(|e| (*e).to_owned()).collect();
    let effect_sites: Vec<EffectSite> = best_effects
        .into_iter()
        .map(|(effect, (_, chosen))| {
            if chosen.left_out > 0 {
                *truncated.entry("via".to_owned()).or_default() += chosen.left_out;
            }
            EffectSite {
                effect: effect.to_owned(),
                span: chosen.span.clone(),
                via: chosen.via.clone(),
            }
        })
        .collect();
    // One site per position: the copies of the instances of a generic function coincide.
    copied.sort();
    copied.dedup_by(|a, b| a.0.span == b.0.span);
    let copy_events: Vec<OwnershipRow> = copied
        .iter()
        .map(|(site, var)| OwnershipRow {
            span: site.span.clone(),
            event: Cow::Borrowed("copy"),
            var: var.clone(),
            to: None,
        })
        .collect();
    let copy_sites = limit(
        copied.into_iter().map(|(site, _)| site).collect(),
        "copy_sites",
        &mut truncated,
    );
    let trap_sites = traps
        .into_iter()
        .map(|((span, kind), proven)| TrapSite { span, kind, proven })
        .collect();
    let mut ownership = decl.events.clone();
    ownership.extend(copy_events);
    FactsRow {
        id: id.to_owned(),
        effects: effect_names,
        effect_sites,
        effects_complete: false,
        copy_sites,
        alloc_sites: limit(alloc_sites, "alloc_sites", &mut truncated),
        alloc_complete: false,
        trap_sites: limit(trap_sites, "trap_sites", &mut truncated),
        ownership: limit(ownership, "ownership", &mut truncated),
        recursion: decl.recursion.clone(),
        loops: limit(decl.loops.clone(), "loops", &mut truncated),
        specializations,
        parallel: limit(parallel, "parallel", &mut truncated),
        truncated,
    }
}

/// Collects the facts rows of the function-like nodes, by node ID, the nodes that the scan of the
/// effects and the scan of the sites visited, and the per-declaration / per-specialization facts
/// (`dep_seed_nodes` computes the dependency-only specialization subset `S_dep`, PB29 Phase 2).
pub(crate) fn collect(
    module: &CheckedModule,
    capture: &Capture,
    table: &SpanTable,
    dep_seed_nodes: Option<&BTreeSet<String>>,
    keep_parts: bool,
) -> (BTreeMap<String, FactsRow>, [u64; 2], CollectedFacts) {
    let types = module.types();
    let count = module.functions.len();
    let names = chain_names(module, capture);
    // Per `at` in `0..count`, compute `(node_id, spec_sig_key, is_mono)` once.
    let mut owner_keys: Vec<Option<(String, String, bool)>> = vec![None; count];
    let mut seen_mono_keys: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (at, slot) in owner_keys.iter_mut().enumerate() {
        if owner_instance(module, at) != Some(at) {
            continue;
        }
        let function = &module.functions[at];
        let base = function
            .name
            .split(".$mono.")
            .next()
            .unwrap_or(&function.name);
        let Some(node_id) = capture
            .function_ids
            .get(&(function.module.clone(), base.to_owned()))
            .cloned()
        else {
            continue;
        };
        let is_mono = function.name.contains(".$mono.");
        let mut sig_key = if is_mono {
            signature_key(&function.signature, &types, &capture.module_ids)
        } else {
            String::new()
        };
        if is_mono {
            let count_entry = seen_mono_keys
                .entry((node_id.clone(), sig_key.clone()))
                .or_insert(0);
            *count_entry += 1;
            if *count_entry > 1 {
                sig_key = format!("{sig_key}#{}", *count_entry);
            }
        }
        *slot = Some((node_id, sig_key, is_mono));
    }
    drop(seen_mono_keys);
    let fn_owners: Vec<Option<usize>> = (0..count).map(|i| owner_instance(module, i)).collect();
    let mut budget = VIEW_NODES;
    let (truncated_scans, summary) = {
        let sig_strings: Vec<String> = (0..count)
            .map(|i| {
                fn_owners[i]
                    .and_then(|at| owner_keys[at].as_ref())
                    .map(|(_, sig, _)| sig.clone())
                    .unwrap_or_else(|| {
                        signature_key(&module.functions[i].signature, &types, &capture.module_ids)
                    })
            })
            .collect();
        let tie_keys: Vec<(&str, &str)> = (0..count)
            .map(|i| (names[i].as_deref().unwrap_or(""), sig_strings[i].as_str()))
            .collect();
        let mut drops = BTreeMap::new();
        let scans: Vec<_> = (0..count)
            .map(|function| {
                effects::scan(module, function, FUNCTION_NODES, &mut budget, &mut drops)
            })
            .collect();
        let truncated_scans: Vec<bool> = scans.iter().map(|scan| scan.truncated).collect();
        let summary = effects::summarize(&scans, &names, &tie_keys);
        (truncated_scans, summary)
    };
    let mut site_budget = VIEW_NODES;
    let per_fn_sites: Vec<_> = (0..count)
        .map(|function| {
            if fn_owners[function]
                .and_then(|at| owner_keys[at].as_ref())
                .is_some()
            {
                sites::sites(module, function, FUNCTION_NODES, &mut site_budget)
            } else {
                (Vec::new(), Vec::new(), false)
            }
        })
        .collect();
    let mut per_fn_copies: Vec<Vec<(CopySiteRow, String)>> = vec![Vec::new(); count];
    for site in crate::copies::sites(module) {
        if fn_owners
            .get(site.function)
            .copied()
            .flatten()
            .and_then(|at| owner_keys[at].as_ref())
            .is_some()
            && let Some(loc) = table.locate(site.span)
        {
            let var = table
                .text(site.span)
                .filter(|text| {
                    !text.is_empty()
                        && text
                            .chars()
                            .all(|character| character.is_alphanumeric() || character == '_')
                })
                .unwrap_or("$value")
                .to_owned();
            per_fn_copies[site.function].push((
                CopySiteRow {
                    span: loc,
                    ty: site.ty.display(&types),
                    kind: Cow::Borrowed(copy_kind(site.kind)),
                    cost: Cow::Borrowed(copy_cost(site.cost)),
                },
                var,
            ));
        }
    }
    let mut per_fn_parallel: Vec<Vec<ParallelRow>> = vec![Vec::new(); count];
    for entry in crate::parallel_report::entries(module, &ReportSources(table)) {
        if fn_owners
            .get(entry.function)
            .copied()
            .flatten()
            .and_then(|at| owner_keys[at].as_ref())
            .is_some()
            && let Some(span) = table.locate(entry.span)
        {
            per_fn_parallel[entry.function].push(ParallelRow {
                span,
                kind: Cow::Borrowed(match entry.kind {
                    crate::parallel_report::EntryKind::Suggestion => "suggestion",
                    crate::parallel_report::EntryKind::Site => "site",
                }),
                call: Cow::Borrowed(entry.call),
                parallel_safe: entry.parallel_safe,
                reason: entry.reason,
            });
        }
    }
    let gather_instances =
        |mask: Option<&[bool]>| -> BTreeMap<String, BTreeMap<String, InstanceFacts>> {
            let mut map: BTreeMap<String, BTreeMap<String, InstanceFacts>> = BTreeMap::new();
            for function in 0..count {
                if mask.is_some_and(|m| !m[function]) {
                    continue;
                }
                let Some(at) = fn_owners[function] else {
                    continue;
                };
                let Some((node_id, sig_key, is_mono)) = &owner_keys[at] else {
                    continue;
                };
                let entry = map
                    .entry(node_id.clone())
                    .or_default()
                    .entry(sig_key.clone())
                    .or_default();
                if function == at {
                    entry.is_mono = *is_mono;
                }
                for (&effect, evidence) in &summary[function] {
                    let Some(span) = table.locate(evidence.span) else {
                        continue;
                    };
                    let (via, left_out) =
                        effects::via(&summary, &names, effect, evidence, ARRAY_LIMIT);
                    let candidate = InstanceEffect {
                        order: effects::order(evidence.span),
                        span,
                        length: evidence.length,
                        via,
                        left_out,
                    };
                    let better = match entry.effects.get(effect) {
                        Some(best) => {
                            (candidate.order, candidate.length, &candidate.via)
                                < (best.order, best.length, &best.via)
                        }
                        None => true,
                    };
                    if better {
                        entry.effects.insert(effect.to_owned(), candidate);
                    }
                }
                let (ref traps, ref allocations, stopped) = per_fn_sites[function];
                entry.traps.extend(traps.iter().filter_map(|trap| {
                    Some(TrapSite {
                        span: table.locate(trap.span)?,
                        kind: Cow::Borrowed(trap.kind),
                        proven: trap.proven,
                    })
                }));
                entry
                    .allocations
                    .extend(allocations.iter().filter_map(|(span, kind)| {
                        Some(AllocSite {
                            span: table.locate(*span)?,
                            kind: Cow::Borrowed(kind),
                        })
                    }));
                entry.copies.extend(per_fn_copies[function].iter().cloned());
                entry
                    .parallel
                    .extend(per_fn_parallel[function].iter().cloned());
                entry.truncated |= stopped || truncated_scans[function];
            }
            map
        };
    let mut instances = gather_instances(None);
    let (dep_only_instances, dep_reachable_fns) = match dep_seed_nodes {
        Some(seed_nodes) => {
            let seeds: Vec<usize> = (0..count)
                .filter(|&at| {
                    owner_keys[at]
                        .as_ref()
                        .is_some_and(|(node_id, _, is_mono)| {
                            !*is_mono && seed_nodes.contains(node_id)
                        })
                })
                .collect();
            let mask = dependency_reachable(module, &seeds);
            let sub = gather_instances(Some(&mask));
            (Some(sub), Some(mask))
        }
        None => (None, None),
    };
    drop(per_fn_parallel);
    drop(per_fn_copies);
    drop(per_fn_sites);
    drop(summary);
    drop(truncated_scans);
    drop(fn_owners);
    drop(owner_keys);
    drop(names);
    let mut decls = BTreeMap::new();
    let mut rows = BTreeMap::new();
    for node in &capture.nodes {
        if node.function.is_none()
            || !matches!(node.kind, "def" | "extern" | "test" | "bench" | "method")
        {
            continue;
        }
        let events = capture
            .events
            .get(&node.id)
            .into_iter()
            .flatten()
            .filter_map(|event| {
                Some(OwnershipRow {
                    span: table.locate(event.span)?,
                    event: Cow::Borrowed(event.event),
                    var: event.var.clone(),
                    to: event.to.clone(),
                })
            })
            .collect();
        let loops = capture
            .loops
            .get(&node.id)
            .into_iter()
            .flatten()
            .filter_map(|(kind, span)| {
                Some(LoopRow {
                    span: table.locate(*span)?,
                    kind: Cow::Borrowed(kind),
                })
            })
            .collect();
        let decl = DeclFacts {
            events,
            recursion: Cow::Borrowed(capture.recursion.get(&node.id).copied().unwrap_or("none")),
            loops,
            truncated: capture.truncated.contains(&node.id),
        };
        let row = if keep_parts {
            let row = row_from_parts(&node.id, &decl, instances.get(&node.id));
            decls.insert(node.id.clone(), decl);
            row
        } else {
            let owned_instances = instances.remove(&node.id);
            row_from_parts(&node.id, &decl, owned_instances.as_ref())
        };
        rows.insert(node.id.clone(), row);
    }
    let scanned = [VIEW_NODES - budget, VIEW_NODES - site_budget];
    (
        rows,
        scanned.map(|nodes| nodes as u64),
        CollectedFacts {
            decls,
            instances,
            dep_only_instances,
            dep_reachable_fns,
        },
    )
}
