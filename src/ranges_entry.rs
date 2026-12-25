//! Entry facts carried across lambda capture boundaries and closed internal calls (PR72).
//!
//! One preprocessing pass over the lowered typed module builds an [`EntryTable`] mapping each
//! eligible function ID to the intersection of the range facts provable at all of its call or
//! closure-construction sites. Only the LLVM emitter consumes these facts; effect summaries
//! (`@no_trap`) and the knowledge graph stay independent of distant callers (D2).
//!
//! Soundness is checked in `TSUZURI_RANGE_FLAGS=audit` mode by emitting entry guards in each
//! function with applied entry facts (D5).

use std::collections::{BTreeMap, BTreeSet};

use super::{
    CheckedModule, FunctionRef, ModuleOrigin, Type, TypedExpr, TypedExprKind, address,
    is_tracked_collection,
};
use crate::interval::{Int, Interval};
use crate::llvm::call_specialization;
use crate::self_tail::{ParamRole, Plan as SelfTailPlan};
use crate::syntax::BinaryOp;

/// Total typed AST nodes the module preprocessing walk may visit before stopping.
pub(super) const TOTAL_NODE_BUDGET: usize = 8_000_000;
/// Maximum number of sites a single function may have before its entry facts are dropped.
pub(super) const MAX_SITES: usize = 1_024;

/// Proven facts about the parameters (by parameter index) of a single function at entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EntryFacts {
    /// Parameter index -> inclusive integer interval (for `Type::Integer(bits, signed)`, `bits <= 64`).
    pub(crate) intervals: BTreeMap<usize, Interval>,
    /// `(p, k)` pairs such that `0 <= param[p] < len(param[k])` (`p` is `i64`, `k` is a collection).
    pub(crate) in_bounds: BTreeSet<(usize, usize)>,
    /// `(p, k)` pairs such that `param[p] <= len(param[k])` (`p` is `i64`, `k` is a collection).
    pub(crate) upper_bounds: BTreeSet<(usize, usize)>,
    /// Collection parameter index `k` -> guaranteed minimum length (`>= 1`).
    pub(crate) min_lengths: BTreeMap<usize, u64>,
    /// Carried signed integer parameters (`<= 64` bits) of a jumping self-tail function whose
    /// non-self sites all prove `>= 0` (PR69 Phase 2, generalized by PR72).
    pub(crate) loop_candidates: BTreeSet<usize>,
}

impl EntryFacts {
    pub(crate) fn is_empty(&self) -> bool {
        self.intervals.is_empty()
            && self.in_bounds.is_empty()
            && self.upper_bounds.is_empty()
            && self.min_lengths.is_empty()
            && self.loop_candidates.is_empty()
    }
}

/// Module-wide map of finalized entry facts keyed by function ID.
#[derive(Clone, Debug, Default)]
pub(crate) struct EntryTable {
    facts: BTreeMap<usize, EntryFacts>,
}

impl EntryTable {
    pub(crate) fn get(&self, function_id: usize) -> Option<&EntryFacts> {
        self.facts.get(&function_id)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.facts.len()
    }
}

/// How to extract the argument expressions of a recorded site node.
#[derive(Clone, Copy, Debug)]
pub(super) enum SiteMode {
    Closure,
    DirectCall,
    LocalCall { local_id: usize, arity: usize },
}

/// Which arguments of a site expression `flow::prove` should measure.
#[derive(Clone, Debug)]
pub(super) struct SiteSpec {
    pub(super) mode: SiteMode,
    pub(super) intervals: BTreeSet<usize>,
    pub(super) min_lengths: BTreeSet<usize>,
    pub(super) pairs: BTreeSet<(usize, usize)>,
}

/// Facts observed at one site expression during a converged `flow::prove` walk.
#[derive(Clone, Debug, Default)]
pub(super) struct RecordedSite {
    pub(super) intervals: BTreeMap<usize, Interval>,
    pub(super) min_lengths: BTreeMap<usize, u64>,
    pub(super) in_bounds: BTreeSet<(usize, usize)>,
    pub(super) upper_bounds: BTreeSet<(usize, usize)>,
}

/// Per-caller specification and output buffer passed into `flow::prove`.
#[derive(Debug, Default)]
pub(super) struct SiteRecorder {
    pub(super) specs: BTreeMap<usize, SiteSpec>,
    pub(super) recorded: BTreeMap<usize, RecordedSite>,
    pub(super) exhausted: bool,
}

#[derive(Clone, Copy, Debug)]
struct ResolvedSite {
    caller_id: usize,
    target_id: usize,
    site_addr: usize,
    /// `0` for direct calls and closure captures; `capture_count` for `(α)` / `(β)` own-param calls.
    param_offset: usize,
    /// Number of parameters supplied at this site (`capture_count`, `own_arity`, or total arity).
    arg_count: usize,
    /// True only for `(β)` own-param call sites (intervals only per D3).
    beta_intervals_only: bool,
    /// True when this site is a jumping self-tail call of `target_id` inside `target_id`.
    self_tail_jump: bool,
}

#[derive(Clone, Copy, Debug)]
struct ClosureOcc {
    caller_id: usize,
    target_id: usize,
    closure_addr: usize,
    capture_count: usize,
}

#[derive(Clone, Copy, Debug)]
struct DirectCallOcc {
    caller_id: usize,
    target_id: usize,
    call_addr: usize,
    arg_count: usize,
    self_tail_jump: bool,
}

#[derive(Clone, Copy, Debug)]
struct AlphaBinding {
    target_id: usize,
    local_id: usize,
    closure_addr: usize,
}

#[derive(Clone, Copy, Debug)]
struct BetaArg {
    target_id: usize,
    closure_addr: usize,
    callee_fn: usize,
    param_index: usize,
}

#[derive(Default)]
struct LocalUseQuery {
    arity: usize,
    call_addrs: Vec<usize>,
    ok: bool,
}

#[derive(Default)]
struct FunctionScan {
    declared: BTreeSet<usize>,
    mutated_or_dup: BTreeSet<usize>,
    alpha_bindings: Vec<AlphaBinding>,
    beta_args: Vec<BetaArg>,
    closures: Vec<ClosureOcc>,
    direct_calls: Vec<DirectCallOcc>,
    non_saturated_refs: BTreeSet<usize>,
}

/// Computes the entry-fact table for `module` using at most `TOTAL_NODE_BUDGET` typed nodes.
pub(crate) fn entry_table(module: &CheckedModule) -> EntryTable {
    entry_table_within(module, TOTAL_NODE_BUDGET)
}

pub(super) fn entry_table_within(module: &CheckedModule, total_budget: usize) -> EntryTable {
    let count = module.functions.len();
    if count == 0 {
        return EntryTable::default();
    }
    let types = module.types();
    let mut excluded = BTreeSet::new();
    if let Some(entry) = module.entry {
        excluded.insert(entry);
    }
    excluded.extend(module.tests.iter().map(|test| test.function));
    excluded.extend(module.benches.iter().map(|bench| bench.function));
    excluded.extend(module.user_drops.values().copied());
    excluded.extend(module.objc.exported_implementations());
    excluded.extend(module.vtables.values().flatten().copied());

    let mut eligible = vec![false; count];
    let mut self_tail_plans: BTreeMap<usize, SelfTailPlan> = BTreeMap::new();
    for (id, function) in module.functions.iter().enumerate() {
        if excluded.contains(&id)
            || function.exported
            || function.is_once
            || function.owned_captures
            || function.origin.module == ModuleOrigin::Std
            || function.origin.test.is_some()
            || function.origin.bench.is_some()
            || matches!(
                function.body.kind,
                TypedExprKind::HostCall(..) | TypedExprKind::DynDispatch { .. }
            )
        {
            continue;
        }
        eligible[id] = true;
        if let Some(plan) = crate::self_tail::plan(id, function, &types) {
            self_tail_plans.insert(id, plan);
        }
    }
    if !eligible.iter().any(|&flag| flag) {
        return EntryTable::default();
    }

    let mut total_nodes = 0usize;
    let mut scans: Vec<FunctionScan> = Vec::with_capacity(count);
    let mut non_saturated_refs = BTreeSet::new();
    let mut beta_by_callee: BTreeMap<usize, BTreeMap<usize, LocalUseQuery>> = BTreeMap::new();
    let mut beta_by_closure: BTreeMap<usize, BetaArg> = BTreeMap::new();
    let mut alpha_by_closure: BTreeMap<usize, (usize, usize)> = BTreeMap::new(); // closure_addr -> (caller_id, local_id)
    let mut alpha_calls: BTreeMap<(usize, usize), (usize, Vec<usize>, bool)> = BTreeMap::new(); // (caller_id, local_id) -> (arity, call_addrs, ok)

    for (caller_id, function) in module.functions.iter().enumerate() {
        let mut scan = FunctionScan::default();
        for parameter in &function.parameters {
            if !scan.declared.insert(parameter.id) {
                scan.mutated_or_dup.insert(parameter.id);
            }
        }
        let caller_plan = self_tail_plans.get(&caller_id);
        let ok = scan_function_body(
            module,
            caller_id,
            &function.body,
            caller_plan,
            &mut scan,
            &mut total_nodes,
            total_budget,
        );
        if !ok {
            return EntryTable::default();
        }
        non_saturated_refs.extend(scan.non_saturated_refs.iter().copied());
        for beta in &scan.beta_args {
            if !eligible[beta.target_id] || module.functions[beta.target_id].module != "$lambda" {
                continue;
            }
            let callee = &module.functions[beta.callee_fn];
            if matches!(
                callee.body.kind,
                TypedExprKind::HostCall(..) | TypedExprKind::DynDispatch { .. }
            ) {
                continue;
            }
            let Some(param) = callee.parameters.get(beta.param_index) else {
                continue;
            };
            if param.mutable {
                continue;
            }
            let target = &module.functions[beta.target_id];
            let own_arity = target.parameters.len().saturating_sub(target.capture_count);
            let Type::Function(param_types, _) = &param.ty else {
                continue;
            };
            if param_types.len() != own_arity {
                continue;
            }
            beta_by_closure.insert(beta.closure_addr, *beta);
            let entry = beta_by_callee
                .entry(beta.callee_fn)
                .or_default()
                .entry(param.id)
                .or_insert_with(|| LocalUseQuery {
                    arity: own_arity,
                    call_addrs: Vec::new(),
                    ok: true,
                });
            if entry.arity != own_arity {
                entry.ok = false;
            }
        }
        scans.push(scan);
    }

    // Verify `(α)` local closure bindings per caller.
    for (caller_id, scan) in scans.iter().enumerate() {
        let mut queries: BTreeMap<usize, LocalUseQuery> = BTreeMap::new();
        for alpha in &scan.alpha_bindings {
            if !eligible[alpha.target_id]
                || module.functions[alpha.target_id].module != "$lambda"
                || scan.mutated_or_dup.contains(&alpha.local_id)
            {
                continue;
            }
            let target = &module.functions[alpha.target_id];
            let own_arity = target.parameters.len().saturating_sub(target.capture_count);
            let entry = queries
                .entry(alpha.local_id)
                .or_insert_with(|| LocalUseQuery {
                    arity: own_arity,
                    call_addrs: Vec::new(),
                    ok: true,
                });
            if entry.arity != own_arity {
                entry.ok = false;
            } else {
                alpha_by_closure.insert(alpha.closure_addr, (caller_id, alpha.local_id));
            }
        }
        if !queries.is_empty() {
            let ok = scan_local_uses(
                &module.functions[caller_id].body,
                &mut queries,
                &mut total_nodes,
                total_budget,
            );
            if !ok {
                return EntryTable::default();
            }
            for (local_id, query) in queries {
                alpha_calls.insert(
                    (caller_id, local_id),
                    (query.arity, query.call_addrs, query.ok),
                );
            }
        }
    }

    // Verify `(β)` callback parameters inside each referenced callee `G`.
    let mut beta_calls: BTreeMap<(usize, usize), (usize, Vec<usize>, bool)> = BTreeMap::new();
    for (callee_id, mut queries) in beta_by_callee {
        let callee_scan = &scans[callee_id];
        for (param_id, query) in &mut queries {
            if callee_scan.mutated_or_dup.contains(param_id) {
                query.ok = false;
            }
        }
        if queries.values().any(|query| query.ok) {
            let ok = scan_local_uses(
                &module.functions[callee_id].body,
                &mut queries,
                &mut total_nodes,
                total_budget,
            );
            if !ok {
                return EntryTable::default();
            }
        }
        for (param_id, query) in queries {
            beta_calls.insert(
                (callee_id, param_id),
                (query.arity, query.call_addrs, query.ok),
            );
        }
    }

    // Determine which functions can receive capture facts and which can receive own-param facts.
    let mut has_closure = vec![false; count];
    for scan in &scans {
        for occ in &scan.closures {
            has_closure[occ.target_id] = true;
        }
    }

    let mut captures_ok = eligible.clone();
    let mut own_ok = eligible.clone();
    for id in 0..count {
        if !eligible[id] {
            continue;
        }
        if non_saturated_refs.contains(&id) {
            captures_ok[id] = false;
            own_ok[id] = false;
            continue;
        }
        let function = &module.functions[id];
        if has_closure[id] && function.module != "$lambda" {
            // Non-lambda function escaping as a closure value: cannot be treated as closed.
            own_ok[id] = false;
        }
    }

    // Build the resolved site list and check `(α)`/`(β)` completeness for closures.
    let mut sites_by_target: BTreeMap<usize, Vec<ResolvedSite>> = BTreeMap::new();
    let mut site_modes: BTreeMap<(usize, usize), SiteMode> = BTreeMap::new(); // (caller_id, site_addr) -> SiteMode
    let mut own_has_beta = vec![false; count];

    for scan in &scans {
        for call in &scan.direct_calls {
            if !eligible[call.target_id] {
                continue;
            }
            let target = &module.functions[call.target_id];
            if call.arg_count != target.parameters.len() {
                captures_ok[call.target_id] = false;
                own_ok[call.target_id] = false;
                continue;
            }
            if !captures_ok[call.target_id] && !own_ok[call.target_id] {
                continue;
            }
            site_modes.insert((call.caller_id, call.call_addr), SiteMode::DirectCall);
            sites_by_target
                .entry(call.target_id)
                .or_default()
                .push(ResolvedSite {
                    caller_id: call.caller_id,
                    target_id: call.target_id,
                    site_addr: call.call_addr,
                    param_offset: 0,
                    arg_count: call.arg_count,
                    beta_intervals_only: false,
                    self_tail_jump: call.self_tail_jump,
                });
        }
        for occ in &scan.closures {
            if !eligible[occ.target_id] {
                continue;
            }
            let target = &module.functions[occ.target_id];
            if occ.capture_count != target.capture_count {
                captures_ok[occ.target_id] = false;
                own_ok[occ.target_id] = false;
                continue;
            }
            if captures_ok[occ.target_id] && occ.capture_count > 0 {
                site_modes.insert((occ.caller_id, occ.closure_addr), SiteMode::Closure);
                sites_by_target
                    .entry(occ.target_id)
                    .or_default()
                    .push(ResolvedSite {
                        caller_id: occ.caller_id,
                        target_id: occ.target_id,
                        site_addr: occ.closure_addr,
                        param_offset: 0,
                        arg_count: occ.capture_count,
                        beta_intervals_only: false,
                        self_tail_jump: false,
                    });
            }
            if !own_ok[occ.target_id] {
                continue;
            }
            if target.module != "$lambda" {
                own_ok[occ.target_id] = false;
                continue;
            }
            if let Some(&(caller_id, local_id)) = alpha_by_closure.get(&occ.closure_addr)
                && let Some((arity, call_addrs, true)) = alpha_calls.get(&(caller_id, local_id))
            {
                let mode = SiteMode::LocalCall {
                    local_id,
                    arity: *arity,
                };
                for &call_addr in call_addrs {
                    site_modes.insert((caller_id, call_addr), mode);
                    sites_by_target
                        .entry(occ.target_id)
                        .or_default()
                        .push(ResolvedSite {
                            caller_id,
                            target_id: occ.target_id,
                            site_addr: call_addr,
                            param_offset: target.capture_count,
                            arg_count: *arity,
                            beta_intervals_only: false,
                            self_tail_jump: false,
                        });
                }
            } else if let Some(beta) = beta_by_closure.get(&occ.closure_addr)
                && let Some(param) = module.functions[beta.callee_fn]
                    .parameters
                    .get(beta.param_index)
                && let Some((arity, call_addrs, true)) = beta_calls.get(&(beta.callee_fn, param.id))
            {
                own_has_beta[occ.target_id] = true;
                let mode = SiteMode::LocalCall {
                    local_id: param.id,
                    arity: *arity,
                };
                for &call_addr in call_addrs {
                    site_modes.insert((beta.callee_fn, call_addr), mode);
                    sites_by_target
                        .entry(occ.target_id)
                        .or_default()
                        .push(ResolvedSite {
                            caller_id: beta.callee_fn,
                            target_id: occ.target_id,
                            site_addr: call_addr,
                            param_offset: target.capture_count,
                            arg_count: *arity,
                            beta_intervals_only: true,
                            self_tail_jump: false,
                        });
                }
            } else {
                own_ok[occ.target_id] = false;
            }
        }
    }

    // Drop functions whose total site count exceeds `MAX_SITES` or that have no usable positions.
    sites_by_target.retain(|&target_id, sites| {
        if sites.len() > MAX_SITES {
            captures_ok[target_id] = false;
            own_ok[target_id] = false;
            return false;
        }
        captures_ok[target_id] || own_ok[target_id]
    });
    if sites_by_target.is_empty() {
        return EntryTable::default();
    }

    // Build site-owner -> target graph and compute SCCs in source-before-target order.
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut sites_by_caller: BTreeMap<usize, Vec<ResolvedSite>> = BTreeMap::new();
    for (&target_id, sites) in &sites_by_target {
        let mut sources = BTreeSet::new();
        for &site in sites {
            sources.insert(site.caller_id);
            sites_by_caller
                .entry(site.caller_id)
                .or_default()
                .push(site);
        }
        for caller_id in sources {
            edges[caller_id].push(target_id);
        }
    }
    let mut sccs = tarjan_scc(&edges);
    // Tarjan emits targets before sources; reversing gives sources before targets.
    sccs.reverse();
    let mut scc_id = vec![0usize; count];
    for (idx, component) in sccs.iter_mut().enumerate() {
        component.sort_unstable();
        for &member in component.iter() {
            scc_id[member] = idx;
        }
    }

    // Collect `SiteSpec` queries per caller for sites whose target still has usable positions.
    let mut recorders: BTreeMap<usize, SiteRecorder> = BTreeMap::new();
    for (&caller_id, sites) in &sites_by_caller {
        let mut specs: BTreeMap<usize, SiteSpec> = BTreeMap::new();
        for &site in sites {
            if scc_id[site.caller_id] == scc_id[site.target_id] {
                continue;
            }
            let Some(&mode) = site_modes.get(&(caller_id, site.site_addr)) else {
                continue;
            };
            let target = &module.functions[site.target_id];
            let spec = specs.entry(site.site_addr).or_insert_with(|| SiteSpec {
                mode,
                intervals: BTreeSet::new(),
                min_lengths: BTreeSet::new(),
                pairs: BTreeSet::new(),
            });
            let mut int_args = Vec::new();
            let mut col_args = Vec::new();
            for arg_idx in 0..site.arg_count {
                let param_idx = site.param_offset + arg_idx;
                let Some(param) = target.parameters.get(param_idx) else {
                    continue;
                };
                let is_capture = param_idx < target.capture_count;
                let allowed = if is_capture {
                    captures_ok[site.target_id]
                } else {
                    own_ok[site.target_id]
                };
                if !allowed {
                    continue;
                }
                let allow_collections = is_capture || !own_has_beta[site.target_id];
                if let Type::Integer(bits, _) = param.ty
                    && (1..=64).contains(&bits)
                    && !param.mutable
                {
                    spec.intervals.insert(arg_idx);
                    if allow_collections && !site.beta_intervals_only && param.ty == Type::I64 {
                        int_args.push(arg_idx);
                    }
                } else if allow_collections
                    && !site.beta_intervals_only
                    && is_tracked_collection(&param.ty)
                {
                    spec.min_lengths.insert(arg_idx);
                    col_args.push(arg_idx);
                }
            }
            for &p in &int_args {
                for &k in &col_args {
                    spec.pairs.insert((p, k));
                }
            }
        }
        specs.retain(|_, spec| {
            !spec.intervals.is_empty() || !spec.min_lengths.is_empty() || !spec.pairs.is_empty()
        });
        if !specs.is_empty() {
            recorders.insert(
                caller_id,
                SiteRecorder {
                    specs,
                    recorded: BTreeMap::new(),
                    exhausted: false,
                },
            );
        }
    }

    // Build carry-over parameter checks in one pass per intra-SCC caller.
    let mut intra_by_caller: BTreeMap<usize, Vec<(usize, usize, SiteMode)>> = BTreeMap::new();
    for (&target_id, sites) in &sites_by_target {
        for &site in sites {
            if scc_id[site.caller_id] != scc_id[site.target_id] {
                continue;
            }
            if let Some(&mode) = site_modes.get(&(site.caller_id, site.site_addr)) {
                intra_by_caller.entry(site.caller_id).or_default().push((
                    target_id,
                    site.site_addr,
                    mode,
                ));
            }
        }
    }
    let mut carry_over_flags: BTreeMap<(usize, usize, usize), Vec<bool>> = BTreeMap::new();
    for (caller_id, items) in intra_by_caller {
        let mut by_addr: BTreeMap<usize, Vec<(usize, SiteMode)>> = BTreeMap::new();
        for (target_id, site_addr, mode) in items {
            by_addr
                .entry(site_addr)
                .or_default()
                .push((target_id, mode));
        }
        let caller = &module.functions[caller_id];
        let mut stack = vec![&caller.body];
        while let Some(expr) = stack.pop() {
            if let Some(entries) = by_addr.remove(&address(expr)) {
                for (target_id, mode) in entries {
                    let target = &module.functions[target_id];
                    let same_owner =
                        caller_id == target_id || same_lambda_owner(module, caller_id, target_id);
                    let flags = if same_owner && let Some(args) = site_arg_exprs(module, expr, mode)
                    {
                        let param_offset = if matches!(mode, SiteMode::LocalCall { .. }) {
                            target.capture_count
                        } else {
                            0
                        };
                        let caller_limit = if caller_id == target_id {
                            caller.parameters.len()
                        } else {
                            caller.capture_count
                        };
                        (0..args.len())
                            .map(|arg_idx| {
                                let param_idx = param_offset + arg_idx;
                                if caller_id != target_id && param_idx >= target.capture_count {
                                    return false;
                                }
                                let Some(param) = target.parameters.get(param_idx) else {
                                    return false;
                                };
                                matches!(args[arg_idx].kind, TypedExprKind::Local(id) if id == param.id)
                                    && caller.parameters.iter().take(caller_limit).any(|p| {
                                        p.id == param.id && !p.mutable && p.ty == param.ty
                                    })
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    carry_over_flags.insert((caller_id, target_id, address(expr)), flags);
                }
            }
            if by_addr.is_empty() {
                break;
            }
            stack.extend(expr.children().into_iter().rev());
        }
    }

    let mut table = EntryTable::default();
    let mut recorded_by_caller: BTreeMap<usize, BTreeMap<usize, RecordedSite>> = BTreeMap::new();
    let mut walked_ok = BTreeSet::new();

    for component in sccs {
        for &func_id in &component {
            // Finalize `func_id`'s entry facts from all sites targeting `func_id` and any
            // sibling `$lambda` lifted from the same parent in the same SCC (GA91).
            if let Some(own_sites) = sites_by_target.get(&func_id) {
                let mut total_sites = own_sites.len();
                let mut sibling_sites = Vec::new();
                for &member_id in &component {
                    if member_id == func_id || !same_lambda_owner(module, func_id, member_id) {
                        continue;
                    }
                    if let Some(sites) = sites_by_target.get(&member_id) {
                        total_sites = total_sites.saturating_add(sites.len());
                        if total_sites > MAX_SITES {
                            break;
                        }
                        sibling_sites.push(sites);
                    }
                }
                if total_sites <= MAX_SITES {
                    let combined;
                    let group_sites = if sibling_sites.is_empty() {
                        own_sites.as_slice()
                    } else {
                        combined = own_sites
                            .iter()
                            .chain(sibling_sites.into_iter().flat_map(|sites| sites.iter()))
                            .copied()
                            .collect::<Vec<_>>();
                        combined.as_slice()
                    };
                    let finalized = finalize_function(
                        module,
                        func_id,
                        group_sites,
                        captures_ok[func_id],
                        own_ok[func_id],
                        own_has_beta[func_id],
                        &scc_id,
                        &carry_over_flags,
                        self_tail_plans.get(&func_id),
                        &recorded_by_caller,
                        &walked_ok,
                    );
                    if !finalized.is_empty() {
                        table.facts.insert(func_id, finalized);
                    }
                }
            }

            // Walk `func_id` only if it contains outgoing sites for non-SCC targets.
            let Some(mut recorder) = recorders.remove(&func_id) else {
                continue;
            };
            let function = &module.functions[func_id];
            let entry = table.facts.get(&func_id);
            let plan = self_tail_plans.get(&func_id);
            let remaining = total_budget.saturating_sub(total_nodes);
            let limit = super::NODE_BUDGET.min(remaining);
            let Some(nodes) = super::count_nodes_within(&function.body, limit) else {
                if remaining < super::NODE_BUDGET {
                    return table;
                }
                continue;
            };
            total_nodes += nodes;
            if total_nodes > total_budget {
                return table;
            }
            let _ = super::analyze_within_entry(
                module,
                function,
                super::NODE_BUDGET,
                true,
                plan,
                entry,
                module.refinement_entries.get(&func_id),
                Some(&mut recorder),
            );
            if !recorder.exhausted {
                walked_ok.insert(func_id);
                recorded_by_caller.insert(func_id, recorder.recorded);
            }
        }
    }

    table
}

fn same_lambda_owner(module: &CheckedModule, caller_id: usize, target_id: usize) -> bool {
    let caller = &module.functions[caller_id];
    let target = &module.functions[target_id];
    caller.module == "$lambda"
        && target.module == "$lambda"
        && caller.origin.parent.is_some()
        && caller.origin.parent == target.origin.parent
}

#[allow(clippy::too_many_arguments)]
fn finalize_function(
    module: &CheckedModule,
    target_id: usize,
    sites: &[ResolvedSite],
    captures_ok: bool,
    own_ok: bool,
    own_has_beta: bool,
    scc_id: &[usize],
    carry_over_flags: &BTreeMap<(usize, usize, usize), Vec<bool>>,
    self_tail_plan: Option<&SelfTailPlan>,
    recorded_by_caller: &BTreeMap<usize, BTreeMap<usize, RecordedSite>>,
    walked_ok: &BTreeSet<usize>,
) -> EntryFacts {
    let function = &module.functions[target_id];
    let param_count = function.parameters.len();
    let capture_count = function.capture_count;
    let can_loop_nonneg = self_tail_plan.is_some_and(|plan| !plan.has_non_jump_self());

    let mut poisoned = vec![false; param_count];
    let mut self_tail_updated = vec![false; param_count];
    let mut seen = vec![false; param_count];
    let mut intervals: Vec<Option<Interval>> = vec![None; param_count];
    let mut interval_unknown = vec![false; param_count];
    let mut min_lengths: Vec<Option<u64>> = vec![None; param_count];
    let mut min_len_unknown = vec![false; param_count];
    let mut pair_seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut in_bounds: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut upper_bounds: BTreeSet<(usize, usize)> = BTreeSet::new();

    for (param_idx, slot) in poisoned.iter_mut().enumerate().take(param_count) {
        let allowed = if param_idx < capture_count {
            captures_ok
        } else {
            own_ok
        };
        if !allowed {
            *slot = true;
        }
    }

    let capture_by_local: BTreeMap<usize, usize> = function
        .parameters
        .iter()
        .enumerate()
        .take(capture_count)
        .map(|(idx, param)| (param.id, idx))
        .collect();
    let map_param = |site: &ResolvedSite, arg_idx: usize| -> Option<usize> {
        let site_param_idx = site.param_offset + arg_idx;
        if site.target_id == target_id {
            return (site_param_idx < param_count).then_some(site_param_idx);
        }
        let site_target = &module.functions[site.target_id];
        if site_param_idx >= site_target.capture_count {
            return None;
        }
        let site_param = site_target.parameters.get(site_param_idx)?;
        let &target_idx = capture_by_local.get(&site_param.id)?;
        let target_param = &function.parameters[target_idx];
        (!site_param.mutable && !target_param.mutable && site_param.ty == target_param.ty)
            .then_some(target_idx)
    };

    for &site in sites {
        if scc_id[site.caller_id] == scc_id[target_id] {
            let flags = carry_over_flags.get(&(site.caller_id, site.target_id, site.site_addr));
            for arg_idx in 0..site.arg_count {
                let Some(param_idx) = map_param(&site, arg_idx) else {
                    continue;
                };
                if flags.and_then(|f| f.get(arg_idx)).copied().unwrap_or(false) {
                    continue;
                }
                let param = &function.parameters[param_idx];
                if site.caller_id == target_id
                    && site.target_id == target_id
                    && site.self_tail_jump
                    && can_loop_nonneg
                    && !param.mutable
                    && self_tail_plan
                        .is_some_and(|plan| plan.param_role(param_idx) == ParamRole::Carried)
                    && matches!(param.ty, Type::Integer(bits, true) if bits <= 64)
                {
                    self_tail_updated[param_idx] = true;
                } else {
                    poisoned[param_idx] = true;
                }
            }
            continue;
        }

        let recorded = walked_ok
            .contains(&site.caller_id)
            .then(|| {
                recorded_by_caller
                    .get(&site.caller_id)?
                    .get(&site.site_addr)
            })
            .flatten();

        for arg_idx in 0..site.arg_count {
            let Some(param_idx) = map_param(&site, arg_idx) else {
                continue;
            };
            if poisoned[param_idx] {
                continue;
            }
            let param = &function.parameters[param_idx];
            let Some(rec) = recorded else {
                poisoned[param_idx] = true;
                continue;
            };
            seen[param_idx] = true;

            if let Type::Integer(bits, _) = param.ty
                && (1..=64).contains(&bits)
                && !param.mutable
                && !interval_unknown[param_idx]
            {
                match rec.intervals.get(&arg_idx).copied() {
                    Some(iv) => {
                        intervals[param_idx] = Some(match intervals[param_idx] {
                            Some(existing) => existing.hull(iv),
                            None => iv,
                        });
                    }
                    None => {
                        intervals[param_idx] = None;
                        interval_unknown[param_idx] = true;
                    }
                }
            }
            let is_capture = param_idx < capture_count;
            let allow_col = is_capture || (!own_has_beta && !site.beta_intervals_only);
            if allow_col && is_tracked_collection(&param.ty) && !min_len_unknown[param_idx] {
                match rec.min_lengths.get(&arg_idx).copied() {
                    Some(len) if len >= 1 => {
                        min_lengths[param_idx] = Some(match min_lengths[param_idx] {
                            Some(existing) => existing.min(len),
                            None => len,
                        });
                    }
                    _ => {
                        min_lengths[param_idx] = None;
                        min_len_unknown[param_idx] = true;
                    }
                }
            }
        }

        if let Some(rec) = recorded {
            for p_arg in 0..site.arg_count {
                let Some(p_idx) = map_param(&site, p_arg) else {
                    continue;
                };
                if poisoned[p_idx] {
                    continue;
                }
                let p_cap = p_idx < capture_count;
                let p_param = &function.parameters[p_idx];
                if p_param.ty != Type::I64 || p_param.mutable {
                    continue;
                }
                for k_arg in 0..site.arg_count {
                    let Some(k_idx) = map_param(&site, k_arg) else {
                        continue;
                    };
                    if poisoned[k_idx] {
                        continue;
                    }
                    let k_cap = k_idx < capture_count;
                    // Pairs come from the same site category (both captures or both own params).
                    if p_cap != k_cap || (!p_cap && (own_has_beta || site.beta_intervals_only)) {
                        continue;
                    }
                    let k_param = &function.parameters[k_idx];
                    if !is_tracked_collection(&k_param.ty) {
                        continue;
                    }
                    let pair = (p_idx, k_idx);
                    if pair_seen.insert(pair) {
                        if rec.in_bounds.contains(&(p_arg, k_arg)) {
                            in_bounds.insert(pair);
                        }
                        if rec.upper_bounds.contains(&(p_arg, k_arg)) {
                            upper_bounds.insert(pair);
                        }
                    } else {
                        if !rec.in_bounds.contains(&(p_arg, k_arg)) {
                            in_bounds.remove(&pair);
                        }
                        if !rec.upper_bounds.contains(&(p_arg, k_arg)) {
                            upper_bounds.remove(&pair);
                        }
                    }
                }
            }
        }
    }

    let mut out = EntryFacts::default();
    for param_idx in 0..param_count {
        if poisoned[param_idx] || !seen[param_idx] {
            continue;
        }
        let param = &function.parameters[param_idx];
        if self_tail_updated[param_idx] {
            if !interval_unknown[param_idx]
                && let Some(iv) = intervals[param_idx]
                && iv.low >= 0
                && matches!(param.ty, Type::Integer(bits, true) if bits <= 64)
            {
                out.loop_candidates.insert(param_idx);
            }
            continue;
        }
        if !interval_unknown[param_idx]
            && let Some(iv) = intervals[param_idx]
            && let Type::Integer(bits, signed) = param.ty
            && let Some(int_ty) = Int::new(bits, signed)
            && let Some(clamped) = iv.meet(int_ty.full())
            && clamped != int_ty.full()
        {
            out.intervals.insert(param_idx, clamped);
        }
        if !min_len_unknown[param_idx]
            && let Some(len) = min_lengths[param_idx]
            && len >= 1
        {
            out.min_lengths.insert(param_idx, len);
        }
    }

    for (p, k) in in_bounds {
        if !poisoned[p] && !poisoned[k] && !self_tail_updated[p] && seen[p] && seen[k] {
            out.in_bounds.insert((p, k));
        }
    }
    for (p, k) in upper_bounds {
        if !poisoned[p] && !poisoned[k] && !self_tail_updated[p] && seen[p] && seen[k] {
            out.upper_bounds.insert((p, k));
        }
    }

    out
}

pub(super) fn site_arg_exprs<'a>(
    module: &CheckedModule,
    expression: &'a TypedExpr,
    mode: SiteMode,
) -> Option<Vec<&'a TypedExpr>> {
    match mode {
        SiteMode::Closure => match &expression.kind {
            TypedExprKind::Closure(_, captures) => Some(captures.iter().collect()),
            _ => None,
        },
        SiteMode::DirectCall => call_specialization::as_saturated_direct_call(expression, module)
            .map(|sat| sat.arguments),
        SiteMode::LocalCall { local_id, arity } => {
            match_local_saturated_call(expression, local_id, arity)
        }
    }
}

fn collect_chained_local_call<'a>(
    expression: &'a TypedExpr,
    local_id: usize,
) -> Option<Vec<&'a TypedExpr>> {
    let mut groups: Vec<&'a [TypedExpr]> = Vec::new();
    let mut current = expression;
    while let TypedExprKind::Call(callee, arguments) = &current.kind {
        groups.push(arguments.as_slice());
        current = callee;
    }
    match current.kind {
        TypedExprKind::Local(id) if id == local_id => {}
        _ => return None,
    }
    let mut arguments = Vec::new();
    for group in groups.into_iter().rev() {
        arguments.extend(group.iter());
    }
    Some(arguments)
}

fn match_local_saturated_call(
    expression: &TypedExpr,
    local_id: usize,
    arity: usize,
) -> Option<Vec<&TypedExpr>> {
    match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => match &callee.kind {
            TypedExprKind::Local(id) if *id == local_id && arity == 1 => {
                Some(vec![argument.as_ref()])
            }
            TypedExprKind::Call(..) => {
                let mut prefix = collect_chained_local_call(callee, local_id)?;
                if prefix.len() + 1 != arity {
                    return None;
                }
                prefix.push(argument.as_ref());
                Some(prefix)
            }
            _ => None,
        },
        TypedExprKind::Call(..) => {
            let arguments = collect_chained_local_call(expression, local_id)?;
            (arguments.len() == arity).then_some(arguments)
        }
        _ => None,
    }
}

fn scan_function_body(
    module: &CheckedModule,
    caller_id: usize,
    body: &TypedExpr,
    caller_plan: Option<&SelfTailPlan>,
    scan: &mut FunctionScan,
    total_nodes: &mut usize,
    total_budget: usize,
) -> bool {
    let mut stack = vec![body];
    while let Some(expr) = stack.pop() {
        *total_nodes += 1;
        if *total_nodes > total_budget {
            return false;
        }
        match &expr.kind {
            TypedExprKind::Block { bindings, result } => {
                stack.push(result);
                for (local, value) in bindings.iter().rev() {
                    if !scan.declared.insert(local.id) {
                        scan.mutated_or_dup.insert(local.id);
                    }
                    if !local.mutable
                        && let TypedExprKind::Closure(target_id, _) = &value.kind
                    {
                        scan.alpha_bindings.push(AlphaBinding {
                            target_id: *target_id,
                            local_id: local.id,
                            closure_addr: address(value),
                        });
                    }
                    stack.push(value);
                }
                continue;
            }
            TypedExprKind::ForRange(fr) => {
                if !scan.declared.insert(fr.local.id) {
                    scan.mutated_or_dup.insert(fr.local.id);
                }
            }
            TypedExprKind::ForEach(fe) => {
                if !scan.declared.insert(fe.owner.id) {
                    scan.mutated_or_dup.insert(fe.owner.id);
                }
                if !scan.declared.insert(fe.local.id) {
                    scan.mutated_or_dup.insert(fe.local.id);
                }
            }
            TypedExprKind::Match(m) => {
                if !scan.declared.insert(m.local.id) {
                    scan.mutated_or_dup.insert(m.local.id);
                }
                for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                    for (binding, _) in &alternative.bindings {
                        if !scan.declared.insert(binding.id) {
                            scan.mutated_or_dup.insert(binding.id);
                        }
                    }
                    for step in &alternative.steps {
                        if let crate::check::PatternStep::Bind(binding, _) = step
                            && !scan.declared.insert(binding.id)
                        {
                            scan.mutated_or_dup.insert(binding.id);
                        }
                    }
                }
            }
            TypedExprKind::Assign(target, _) => {
                if let TypedExprKind::Local(id) = target.kind {
                    scan.mutated_or_dup.insert(id);
                }
            }
            TypedExprKind::Borrow(target, true) => {
                if let TypedExprKind::Local(id) = target.kind {
                    scan.mutated_or_dup.insert(id);
                }
            }
            TypedExprKind::BorrowOperand(target) if matches!(expr.ty, Type::Reference(_, true)) => {
                if let TypedExprKind::Local(id) = target.kind {
                    scan.mutated_or_dup.insert(id);
                }
            }
            TypedExprKind::Closure(target_id, captures) => {
                scan.closures.push(ClosureOcc {
                    caller_id,
                    target_id: *target_id,
                    closure_addr: address(expr),
                    capture_count: captures.len(),
                });
                for capture in captures.iter().rev() {
                    stack.push(capture);
                }
                continue;
            }
            TypedExprKind::Function(FunctionRef::User(target_id)) => {
                scan.non_saturated_refs.insert(*target_id);
                continue;
            }
            TypedExprKind::GenericFunction(target_id, _) => {
                scan.non_saturated_refs.insert(*target_id);
                continue;
            }
            _ => {}
        }

        if let Some(sat) = call_specialization::as_saturated_direct_call(expr, module) {
            let self_tail_jump =
                sat.function == caller_id && caller_plan.is_some_and(|plan| plan.is_jump(expr));
            scan.direct_calls.push(DirectCallOcc {
                caller_id,
                target_id: sat.function,
                call_addr: address(expr),
                arg_count: sat.arguments.len(),
                self_tail_jump,
            });
            for (s, arg) in sat.arguments.iter().enumerate() {
                if matches!(arg.kind, TypedExprKind::Local(_))
                    && matches!(arg.ty, Type::Reference(_, true))
                    && !arg.ty.is_view()
                    && let TypedExprKind::Local(id) = arg.kind
                {
                    scan.mutated_or_dup.insert(id);
                }
                if let TypedExprKind::Closure(target_id, _) = &arg.kind {
                    scan.beta_args.push(BetaArg {
                        target_id: *target_id,
                        closure_addr: address(arg),
                        callee_fn: sat.function,
                        param_index: s,
                    });
                }
            }
            for arg in sat.arguments.into_iter().rev() {
                stack.push(arg);
            }
            continue;
        }

        if let TypedExprKind::Call(_, arguments) = &expr.kind {
            for arg in arguments {
                if matches!(arg.kind, TypedExprKind::Local(_))
                    && matches!(arg.ty, Type::Reference(_, true))
                    && !arg.ty.is_view()
                    && let TypedExprKind::Local(id) = arg.kind
                {
                    scan.mutated_or_dup.insert(id);
                }
            }
        } else if let TypedExprKind::Binary(BinaryOp::Pipe, arg, _) = &expr.kind
            && matches!(arg.kind, TypedExprKind::Local(_))
            && matches!(arg.ty, Type::Reference(_, true))
            && !arg.ty.is_view()
            && let TypedExprKind::Local(id) = arg.kind
        {
            scan.mutated_or_dup.insert(id);
        }

        stack.extend(expr.children().into_iter().rev());
    }
    true
}

fn head_local_of_call(expression: &TypedExpr) -> Option<usize> {
    let mut current = match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, _, callee) => callee.as_ref(),
        TypedExprKind::Call(..) => expression,
        _ => return None,
    };
    while let TypedExprKind::Call(callee, _) = &current.kind {
        current = callee;
    }
    match current.kind {
        TypedExprKind::Local(id) => Some(id),
        _ => None,
    }
}

fn scan_local_uses(
    body: &TypedExpr,
    queries: &mut BTreeMap<usize, LocalUseQuery>,
    total_nodes: &mut usize,
    total_budget: usize,
) -> bool {
    if !queries.values().any(|q| q.ok) {
        return true;
    }
    let mut stack = vec![body];
    while let Some(expr) = stack.pop() {
        *total_nodes += 1;
        if *total_nodes > total_budget {
            return false;
        }
        if let Some(local_id) = head_local_of_call(expr)
            && let Some(query) = queries.get(&local_id)
            && let Some(args) = match_local_saturated_call(expr, local_id, query.arity)
        {
            if let Some(query) = queries.get_mut(&local_id)
                && query.ok
            {
                query.call_addrs.push(address(expr));
            }
            for arg in args.into_iter().rev() {
                stack.push(arg);
            }
            continue;
        }
        if let TypedExprKind::Local(id) = expr.kind
            && let Some(query) = queries.get_mut(&id)
        {
            query.ok = false;
        }
        stack.extend(expr.children().into_iter().rev());
    }
    true
}

/// Iterative Tarjan SCC; returns components in reverse topological order (targets before sources).
fn tarjan_scc(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let count = edges.len();
    let mut order = vec![usize::MAX; count];
    let mut low = vec![0usize; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut next = 0usize;
    let mut found = Vec::new();
    for root in 0..count {
        if order[root] != usize::MAX {
            continue;
        }
        let mut work = vec![(root, 0usize)];
        order[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (node, ref mut pos)) = work.last_mut() {
            if let Some(&target) = edges[node].get(*pos) {
                *pos += 1;
                if order[target] == usize::MAX {
                    order[target] = next;
                    low[target] = next;
                    next += 1;
                    stack.push(target);
                    on_stack[target] = true;
                    work.push((target, 0));
                } else if on_stack[target] {
                    low[node] = low[node].min(order[target]);
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == order[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                found.push(component);
            }
        }
    }
    found
}
