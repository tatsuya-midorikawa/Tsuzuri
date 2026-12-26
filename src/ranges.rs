//! Proofs that an array index is in range, computed on the typed IR before LLVM emission (F12).

use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    Builtin, CheckedFunction, CheckedModule, FunctionRef, Local, ModuleOrigin, PatternStep, Type,
    TypedExpr, TypedExprKind,
};
use crate::interval::Interval;
use crate::syntax::{BinaryOp, UnaryOp};

#[path = "ranges_entry.rs"]
mod entry;
#[path = "ranges_flow.rs"]
mod flow;
#[path = "ranges_intervals.rs"]
mod intervals;

pub(crate) use entry::{EntryFacts, EntryTable, entry_table};

/// A function with more typed nodes than this gets no facts, so every check stays.
pub(crate) const NODE_BUDGET: usize = 65_536;

/// `-1` as a 64-bit step literal.
const MINUS_ONE: u128 = u128::MAX >> 64;
/// Integer literals below this are non-negative `i64` values.
const SIGNED_LIMIT: u128 = 1 << 63;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Local(usize),
    Static(usize),
}

/// A collection that an index reads: a local or top-level `const` static (`Static`), or a
/// collection field of the record that it holds or references, named by the fields from the root
/// to it (PR10, PR14, PR24).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    root: Root,
    fields: Vec<usize>,
}

/// `0 <= base` and `base + slack <= len(array)`, from a condition (F19): the `width` elements at
/// `base + c` (the lanes of a vector, the bytes of a `Bytes` word, one element) are in range when
/// `c + width <= slack`. A window of a local that can change (`RangeFacts::tracked`) loses `c` of
/// its slack at `base = base + c` and dies at any other assignment of the local, and at the start
/// of a loop (`live`, PR15).
#[derive(Clone, Debug)]
struct Window {
    base: usize,
    array: Target,
    slack: u64,
    live: bool,
    /// Whether `0 <= base` holds only because the base is a counter (F19), so that a proof from
    /// the window keeps the counter (PR15).
    counted: bool,
}

/// An upper bound of an immutable `i64` local (`fixed`): `scale * local + extra <= target`
/// (`scale >= 1`, `extra >= 0`, PR24, PR33). Ordinary `local <= target` has `(1, 0)` and
/// `local < target` has `(1, 1)`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BoundTarget {
    Length(Target),
    Local(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UpperBound {
    local: usize,
    target: BoundTarget,
    scale: u64,
    extra: u64,
}

/// `base >= min`, from an enclosing condition or earlier `assert` (PR33). For a non-`fixed` tracked
/// local, it dies at any assignment of `base`, at the start of a loop, and across branches where
/// any arm kills it (just like `Window` in PR15).
#[derive(Clone, Debug)]
struct Floor {
    base: usize,
    min: i64,
    live: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RangeFacts {
    /// Loop local -> array; the local lies in `[0, len(array) - 1]` (R1, R2).
    below_length: BTreeMap<usize, Target>,
    /// Loop local -> inclusive constant interval (R3).
    constant: BTreeMap<usize, (u64, u64)>,
    /// Collection target (local, `const` static, or record field) -> statically known length
    /// (R4, PR14, PR24).
    lengths: BTreeMap<Target, u64>,
    /// Locals declared once and never assigned or mutably borrowed as a whole. A write into an
    /// element or a field leaves a local here (PR10): no array changes its length that way, and
    /// `replaced` names the fields that are written as a whole.
    stable: BTreeSet<usize>,
    /// Stable local -> its fields that are assigned or mutably borrowed as a whole, as the fields
    /// from the local (PR10). The arrays in and below such a field can change their length.
    replaced: BTreeMap<usize, Vec<Vec<usize>>>,
    /// The stable locals that are not declared `mut`: what is known of their values (PR02) holds
    /// wherever they are read.
    fixed: BTreeSet<usize>,
    /// `(index local, array)` pairs from enclosing `if` conditions (R5) and earlier `assert`s of
    /// the block (PR10), innermost last.
    guards: Vec<(usize, Target)>,
    /// `(array, n)`: `len(array) >= n`, from enclosing `if` conditions and earlier `assert`s of
    /// the block (PR10), innermost last.
    min_lengths: Vec<(Target, u64)>,
    /// The index expressions, by address, that the walk of `flow` proves in range (PR10). It
    /// walks the body that the facts are asked about, so the emitter, the effect summary and the
    /// knowledge graph find the same expressions here. The offset arguments of the `Simd.load` and
    /// `Simd.store` calls that it proves in range are here too (F19), and the position arguments
    /// of the `Bytes` word accesses and the slices that it proves (PR15).
    proven: BTreeSet<usize>,
    /// The windows of the enclosing conditions and earlier `assert`s, innermost last (F19).
    windows: Vec<Window>,
    /// Upper bounds on `fixed` `i64` locals from conditions, `assert`s, `let` bindings and `min`
    /// expressions, innermost last (PR33).
    upper_bounds: Vec<UpperBound>,
    /// Flow-sensitive lower bounds `base >= min` on tracked `i64` locals, innermost last (PR33).
    floors: Vec<Floor>,
    /// `(local, array)` pairs for mutable tracked `i64` locals whose active scope inductively
    /// maintains `0 <= local < len(array)` (PR33, populated only inside `flow::prove`).
    bounded: Vec<(usize, Target)>,
    /// The `let mut` integer locals that start at a literal `>= 0` and change only by `i = i + c`
    /// with a literal `c >= 0`, and that nothing borrows mutably (F19). The walk of `flow` proves
    /// that each `i = i + c` runs inside a window of `i` with `slack >= c`, so that `i` stays in
    /// `[0, len]`; a counter for which it cannot loses every proof that relied on it
    /// (`Window::counted`).
    counters: BTreeSet<usize>,
    /// The `i64` locals declared once that nothing borrows mutably (PR15): the walk of `flow` sees
    /// every assignment of one (a lambda cannot assign a captured local), so a window of it holds
    /// until the next one. The `fixed` locals and the `counters` are among them.
    tracked: BTreeSet<usize>,
    /// The values of immutable integer locals: loop counters, `let` values and what the enclosing
    /// `if` conditions prove (PR02). A local without an entry can have any value of its type.
    values: BTreeMap<usize, Interval>,
    /// What `values` held before each narrowing, innermost last, to put back when its scope ends.
    undo: Vec<(usize, Option<Interval>)>,
    /// How many expression nodes the interval proofs of this function may still visit.
    steps: usize,
    /// Whether `flow::prove` is running (so `enter_else_condition` may also refine `values`
    /// without altering PR02 overflow-flag intervals during emission).
    in_flow: bool,
    /// Carried signed integer parameters (`(param_index, local_id, bits)`) proven `>= 0` across
    /// all external calls and jumping self-tail back-edges (PR69 Phase 2).
    loop_non_negative: Vec<(usize, usize, u16)>,
    /// Entry facts actually validated and applied to this function (PR72, read by audit mode).
    applied_entry: EntryFacts,
    /// Static refinement entry facts applied to this function (A60, read by audit mode).
    applied_static: crate::refinement::StaticEntryFacts,
    /// Fixed locals proven `!= 0` by static refinements (A60 Phase 4).
    non_zero_locals: BTreeSet<usize>,
    /// Fixed signed locals proven `!= -1` by static refinements (A60 Phase 4).
    not_minus_one_locals: BTreeSet<usize>,
    /// Collection pairs `(a, b)` proven `len(a) == len(b)` by `@refines` (A60 Phase 3).
    eq_length_targets: Vec<(Target, Target)>,
    /// Stable collections whose elements have a statically proven integer interval (A60).
    elem_intervals: BTreeMap<Target, Interval>,
    /// Stable collections whose elements are statically proven `!= 0` (A60 Phase 4).
    elem_non_zero_targets: BTreeSet<Target>,
    /// Immutable locals whose static refinement interval must survive `bind` (A60).
    static_local_intervals: BTreeMap<usize, Interval>,
    /// Generated `$contract.result` locals whose value contains an early `return` outside lambdas
    /// (GD80).
    returning: BTreeSet<usize>,
}

/// Whether `body` contains a `TypedExprKind::Return` outside lambda bodies.
pub(crate) fn body_has_early_return(body: &TypedExpr) -> bool {
    let mut stack = vec![body];
    while let Some(expr) = stack.pop() {
        match &expr.kind {
            TypedExprKind::Return(_) => return true,
            TypedExprKind::Lambda(..) => continue,
            _ => {
                let _ = expr.try_for_each_child(&mut |child| {
                    stack.push(child);
                    Ok(())
                });
            }
        }
    }
    false
}

/// What `enter_condition` pushed, for `leave_condition` to remove again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entered {
    guards: usize,
    narrowed: usize,
    lengths: usize,
    windows: usize,
    upper_bounds: usize,
    floors: usize,
    bounded: usize,
}

/// The facts of `function`. The integer intervals (PR02) are tracked only when `intervals` is set,
/// which is when the emitter writes or checks overflow flags, so that the default mode does none of
/// that work.
pub(crate) fn analyze(
    module: &CheckedModule,
    function: &CheckedFunction,
    intervals: bool,
) -> RangeFacts {
    analyze_within(module, function, NODE_BUDGET, intervals)
}

/// Like `analyze`, plus `entry` facts proven across all call/construction sites of `function`
/// (PR72, replacing PR69's `analyze_with_initial`).
#[allow(dead_code)]
pub(crate) fn analyze_with_entry(
    module: &CheckedModule,
    function: &CheckedFunction,
    intervals: bool,
    self_tail: Option<&crate::self_tail::Plan>,
    entry: Option<&EntryFacts>,
) -> RangeFacts {
    analyze_within_entry(
        module,
        function,
        NODE_BUDGET,
        intervals,
        self_tail,
        entry,
        None,
        None,
    )
}

/// Like `analyze_with_entry`, also seeding A60 static refinement facts (`StaticEntryFacts`) that
/// are valid across public function boundaries, `@no_trap`, and division/`@checked` elision.
pub(crate) fn analyze_with_static_entry(
    module: &CheckedModule,
    function: &CheckedFunction,
    intervals: bool,
    self_tail: Option<&crate::self_tail::Plan>,
    entry: Option<&EntryFacts>,
    static_entry: Option<&crate::refinement::StaticEntryFacts>,
) -> RangeFacts {
    analyze_within_entry(
        module,
        function,
        NODE_BUDGET,
        intervals,
        self_tail,
        entry,
        static_entry,
        None,
    )
}

fn analyze_within(
    module: &CheckedModule,
    function: &CheckedFunction,
    budget: usize,
    intervals: bool,
) -> RangeFacts {
    analyze_within_entry(module, function, budget, intervals, None, None, None, None)
}

fn count_nodes_within(body: &TypedExpr, budget: usize) -> Option<usize> {
    let mut work = vec![body];
    let mut nodes = 0usize;
    while let Some(expression) = work.pop() {
        nodes += 1;
        if nodes > budget {
            return None;
        }
        work.extend(expression.children());
    }
    Some(nodes)
}

#[allow(clippy::too_many_arguments)]
fn analyze_within_entry(
    module: &CheckedModule,
    function: &CheckedFunction,
    budget: usize,
    intervals: bool,
    self_tail: Option<&crate::self_tail::Plan>,
    entry: Option<&EntryFacts>,
    static_entry: Option<&crate::refinement::StaticEntryFacts>,
    site_recorder: Option<&mut entry::SiteRecorder>,
) -> RangeFacts {
    let mut scan = Scan::default();
    for parameter in &function.parameters {
        scan.declare_local(parameter);
    }
    let mut work = vec![&function.body];
    let mut nodes = 0;
    while let Some(expression) = work.pop() {
        nodes += 1;
        if nodes > budget {
            return RangeFacts::default();
        }
        scan.visit(module, expression);
        work.extend(expression.children());
    }
    let indexes = scan.indexes;
    let mut facts = scan.finish(intervals);
    let initial: Vec<usize> =
        entry.map_or_else(Vec::new, |e| e.loop_candidates.iter().copied().collect());
    if indexes || (self_tail.is_some() && !initial.is_empty()) || site_recorder.is_some() {
        flow::prove(
            module,
            function,
            &mut facts,
            self_tail,
            &initial,
            entry,
            static_entry,
            site_recorder,
        );
    } else {
        if let Some(entry) = entry {
            apply_entry_facts(function, &mut facts, entry);
        }
        if let Some(static_entry) = static_entry {
            apply_static_entry_facts(function, &mut facts, static_entry);
        }
    }
    facts
}

/// Validates and installs `entry` facts into `facts`, recording the subset actually applied so
/// audit mode checks exactly the assumptions the proofs relied on (PR72 D1/D5).
fn apply_entry_facts(function: &CheckedFunction, facts: &mut RangeFacts, entry: &EntryFacts) {
    facts.applied_entry = EntryFacts::default();
    for (&param_idx, &iv) in &entry.intervals {
        let Some(param) = function.parameters.get(param_idx) else {
            continue;
        };
        if !facts.fixed.contains(&param.id) {
            continue;
        }
        let Type::Integer(bits, signed) = param.ty else {
            continue;
        };
        let Some(int_ty) = crate::interval::Int::new(bits, signed) else {
            continue;
        };
        let Some(clamped) = iv.meet(int_ty.full()) else {
            continue;
        };
        if clamped == int_ty.full() {
            continue;
        }
        let merged = match facts.values.get(&param.id).copied() {
            Some(existing) => existing.meet(clamped).unwrap_or(clamped),
            None => clamped,
        };
        facts.values.insert(param.id, merged);
        facts.applied_entry.intervals.insert(param_idx, clamped);
    }
    for &(p_idx, k_idx) in &entry.in_bounds {
        let (Some(param_p), Some(param_k)) = (
            function.parameters.get(p_idx),
            function.parameters.get(k_idx),
        ) else {
            continue;
        };
        if param_p.ty != Type::I64
            || !facts.fixed.contains(&param_p.id)
            || !is_tracked_collection(&param_k.ty)
        {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.guards.push((param_p.id, target_k));
        facts.applied_entry.in_bounds.insert((p_idx, k_idx));
    }
    for &(p_idx, k_idx) in &entry.upper_bounds {
        let (Some(param_p), Some(param_k)) = (
            function.parameters.get(p_idx),
            function.parameters.get(k_idx),
        ) else {
            continue;
        };
        if param_p.ty != Type::I64
            || !facts.fixed.contains(&param_p.id)
            || !is_tracked_collection(&param_k.ty)
        {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.upper_bounds.push(UpperBound {
            local: param_p.id,
            target: BoundTarget::Length(target_k),
            scale: 1,
            extra: 0,
        });
        facts.applied_entry.upper_bounds.insert((p_idx, k_idx));
    }
    for (&k_idx, &len) in &entry.min_lengths {
        if len == 0 {
            continue;
        }
        let Some(param_k) = function.parameters.get(k_idx) else {
            continue;
        };
        if !is_tracked_collection(&param_k.ty) {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.min_lengths.push((target_k, len));
        facts.applied_entry.min_lengths.insert(k_idx, len);
    }
}

/// Validates and installs A60 static refinement facts into `facts`, recording applied facts for
/// `TSUZURI_RANGE_FLAGS=audit`.
pub(super) fn apply_static_entry_facts(
    function: &CheckedFunction,
    facts: &mut RangeFacts,
    se: &crate::refinement::StaticEntryFacts,
) {
    facts.applied_static = crate::refinement::StaticEntryFacts::default();
    facts.non_zero_locals.clear();
    facts.not_minus_one_locals.clear();
    facts.eq_length_targets.clear();
    facts.elem_intervals.clear();
    facts.elem_non_zero_targets.clear();
    facts.static_local_intervals.clear();

    for (&param_idx, &iv) in &se.intervals {
        let Some(param) = function.parameters.get(param_idx) else {
            continue;
        };
        if !facts.fixed.contains(&param.id) {
            continue;
        }
        let Some(int_ty) = integer_or_fixed(&param.ty) else {
            continue;
        };
        let Some(clamped) = iv.meet(int_ty.full()) else {
            continue;
        };
        if clamped == int_ty.full() {
            continue;
        }
        let merged = match facts.values.get(&param.id).copied() {
            Some(existing) => existing.meet(clamped).unwrap_or(clamped),
            None => clamped,
        };
        facts.values.insert(param.id, merged);
        facts.applied_entry.intervals.insert(param_idx, clamped);
        facts.applied_static.intervals.insert(param_idx, clamped);
    }
    for &param_idx in &se.non_zero {
        if let Some(param) = function.parameters.get(param_idx)
            && facts.fixed.contains(&param.id)
        {
            facts.non_zero_locals.insert(param.id);
            facts.applied_static.non_zero.insert(param_idx);
        }
    }
    for &param_idx in &se.not_minus_one {
        if let Some(param) = function.parameters.get(param_idx)
            && facts.fixed.contains(&param.id)
        {
            facts.not_minus_one_locals.insert(param.id);
            facts.applied_static.not_minus_one.insert(param_idx);
        }
    }
    for &(p_idx, k_idx) in &se.in_bounds {
        let (Some(param_p), Some(param_k)) = (
            function.parameters.get(p_idx),
            function.parameters.get(k_idx),
        ) else {
            continue;
        };
        if param_p.ty != Type::I64
            || !facts.fixed.contains(&param_p.id)
            || !is_tracked_collection(&param_k.ty)
        {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.guards.push((param_p.id, target_k.clone()));
        facts.upper_bounds.push(UpperBound {
            local: param_p.id,
            target: BoundTarget::Length(target_k),
            scale: 1,
            extra: 1,
        });
        let non_neg = Interval::new(0, i128::from(i64::MAX));
        let merged = match facts.values.get(&param_p.id).copied() {
            Some(existing) => existing.meet(non_neg).unwrap_or(non_neg),
            None => non_neg,
        };
        facts.values.insert(param_p.id, merged);
        facts.applied_entry.in_bounds.insert((p_idx, k_idx));
        facts.applied_static.in_bounds.insert((p_idx, k_idx));
    }
    for &(p_idx, k_idx) in &se.upper_bounds {
        let (Some(param_p), Some(param_k)) = (
            function.parameters.get(p_idx),
            function.parameters.get(k_idx),
        ) else {
            continue;
        };
        if param_p.ty != Type::I64
            || !facts.fixed.contains(&param_p.id)
            || !is_tracked_collection(&param_k.ty)
        {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.upper_bounds.push(UpperBound {
            local: param_p.id,
            target: BoundTarget::Length(target_k),
            scale: 1,
            extra: 0,
        });
        facts.applied_entry.upper_bounds.insert((p_idx, k_idx));
        facts.applied_static.upper_bounds.insert((p_idx, k_idx));
    }
    for (&k_idx, &len) in &se.min_lengths {
        if len == 0 {
            continue;
        }
        let Some(param_k) = function.parameters.get(k_idx) else {
            continue;
        };
        if !is_tracked_collection(&param_k.ty) {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.min_lengths.push((target_k, len));
        facts.applied_entry.min_lengths.insert(k_idx, len);
        facts.applied_static.min_lengths.insert(k_idx, len);
    }
    for &(a_idx, b_idx) in &se.eq_lengths {
        let (Some(param_a), Some(param_b)) = (
            function.parameters.get(a_idx),
            function.parameters.get(b_idx),
        ) else {
            continue;
        };
        if !is_tracked_collection(&param_a.ty) || !is_tracked_collection(&param_b.ty) {
            continue;
        }
        let target_a = Target {
            root: Root::Local(param_a.id),
            fields: Vec::new(),
        };
        let target_b = Target {
            root: Root::Local(param_b.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_a) || !facts.length_stable(&target_b) {
            continue;
        }
        facts.eq_length_targets.push((target_a, target_b));
        facts.applied_static.eq_lengths.insert((a_idx, b_idx));
    }
    for &(p_idx, k_idx, width) in &se.windows {
        let (Some(param_p), Some(param_k)) = (
            function.parameters.get(p_idx),
            function.parameters.get(k_idx),
        ) else {
            continue;
        };
        if param_p.ty != Type::I64
            || !facts.fixed.contains(&param_p.id)
            || !is_tracked_collection(&param_k.ty)
        {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.windows.push(Window {
            base: param_p.id,
            array: target_k,
            slack: width,
            live: true,
            counted: false,
        });
        facts.applied_static.windows.push((p_idx, k_idx, width));
    }
    for (&k_idx, &iv) in &se.elem_intervals {
        let Some(param_k) = function.parameters.get(k_idx) else {
            continue;
        };
        if !is_tracked_collection(&param_k.ty) {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.elem_intervals.insert(target_k, iv);
        facts.applied_static.elem_intervals.insert(k_idx, iv);
    }
    for &k_idx in &se.elem_non_zero {
        let Some(param_k) = function.parameters.get(k_idx) else {
            continue;
        };
        if !is_tracked_collection(&param_k.ty) {
            continue;
        }
        let target_k = Target {
            root: Root::Local(param_k.id),
            fields: Vec::new(),
        };
        if !facts.length_stable(&target_k) {
            continue;
        }
        facts.elem_non_zero_targets.insert(target_k);
        facts.applied_static.elem_non_zero.insert(k_idx);
    }
    for (&lid, &iv) in &se.local_intervals {
        if facts.fixed.contains(&lid) {
            let merged = match facts.values.get(&lid).copied() {
                Some(existing) => existing.meet(iv).unwrap_or(iv),
                None => iv,
            };
            facts.values.insert(lid, merged);
            facts.static_local_intervals.insert(lid, merged);
        }
    }
    for &lid in &se.local_non_zero {
        if facts.fixed.contains(&lid) {
            facts.non_zero_locals.insert(lid);
        }
    }
    for &lid in &se.local_not_minus_one {
        if facts.fixed.contains(&lid) {
            facts.not_minus_one_locals.insert(lid);
        }
    }
    for &(idx_lid, coll_lid) in &se.local_in_bounds {
        if !facts.fixed.contains(&idx_lid) {
            continue;
        }
        let target_c = Target {
            root: Root::Local(coll_lid),
            fields: Vec::new(),
        };
        if facts.length_stable(&target_c) {
            facts.guards.push((idx_lid, target_c));
        }
    }
}

fn integer_or_fixed(ty: &Type) -> Option<crate::interval::Int> {
    match ty {
        Type::Integer(bits, signed) if *bits <= 64 => crate::interval::Int::new(*bits, *signed),
        Type::FixedPoint(bits, _) if *bits <= 64 => crate::interval::Int::new(*bits, true),
        Type::Char => crate::interval::Int::new(16, false),
        Type::Utf8Char => crate::interval::Int::new(32, false),
        _ => None,
    }
}

impl RangeFacts {
    /// Static refinement facts validated and applied to this function (A60).
    pub(crate) fn applied_static(&self) -> &crate::refinement::StaticEntryFacts {
        &self.applied_static
    }

    /// Whether `a` and `b` denote the same collection target or equal-length `@refines` peers.
    fn same_length(&self, a: &Target, b: &Target) -> bool {
        a == b
            || self
                .eq_length_targets
                .iter()
                .any(|(x, y)| (x == a && y == b) || (x == b && y == a))
    }

    /// Queries whether `left / right` or `left % right` is statically proven free of
    /// `(division_by_zero, signed_min_div_minus_one)` traps (A60 Phase 3/4).
    pub(crate) fn division_safe(
        &mut self,
        module: &CheckedModule,
        left: &TypedExpr,
        right: &TypedExpr,
        ty: &Type,
    ) -> (bool, bool) {
        let mut non_zero = false;
        let mut no_min_neg1 = !matches!(ty, Type::Integer(_, true) | Type::FixedPoint(..));

        // 1. Literal divisor.
        match (&right.kind, &right.ty) {
            (TypedExprKind::Int(v), Type::Integer(bits, signed)) => {
                if *v != 0 {
                    non_zero = true;
                }
                if !*signed || *v != (u128::MAX >> (128 - u32::from(*bits))) {
                    no_min_neg1 = true;
                }
            }
            (TypedExprKind::Int(v), Type::FixedPoint(bits, _)) => {
                if *v != 0 {
                    non_zero = true;
                }
                if *v != (u128::MAX >> (128 - u32::from(*bits))) {
                    no_min_neg1 = true;
                }
            }
            _ => {}
        }

        // 2. Tracked local facts (`non_zero_locals` / `not_minus_one_locals`).
        let right_place = crate::refinement::unwrap_ref_place(right);
        if let TypedExprKind::Local(id) = right_place.kind {
            if self.non_zero_locals.contains(&id) {
                non_zero = true;
            }
            if self.not_minus_one_locals.contains(&id) {
                no_min_neg1 = true;
            }
        }

        // 3. Array/Vec element facts (`[PosI32]` / `[NonZeroI32]`).
        if let TypedExprKind::Index(arr, _) = &right_place.kind
            && let Some(t) = self.collection_target(arr)
        {
            if self.elem_non_zero_targets.contains(&t) {
                non_zero = true;
            }
            if let Some(&iv) = self.elem_intervals.get(&t) {
                if iv.low > 0 || iv.high < 0 {
                    non_zero = true;
                }
                if iv.low > -1 || iv.high < -1 {
                    no_min_neg1 = true;
                }
            }
        }

        // 4. Interval proof on `right` and `left` (covers `if d > 0`, `Port.get`, etc.).
        if let Some(int_ty) = integer_or_fixed(ty) {
            if let Some(riv) = self.interval_or_fixed(module, right, int_ty) {
                if riv.low > 0 || riv.high < 0 {
                    non_zero = true;
                }
                if riv.low > -1 || riv.high < -1 {
                    no_min_neg1 = true;
                }
            }
            if !no_min_neg1
                && let Some(liv) = self.interval_or_fixed(module, left, int_ty)
                && liv.low > int_ty.min()
            {
                no_min_neg1 = true;
            }
        }

        (non_zero, no_min_neg1)
    }

    fn interval_or_fixed(
        &mut self,
        module: &CheckedModule,
        expr: &TypedExpr,
        int_ty: crate::interval::Int,
    ) -> Option<Interval> {
        if matches!(expr.ty, Type::Integer(..)) {
            return self.interval(module, expr);
        }
        let place = crate::refinement::unwrap_ref_place(expr);
        if let TypedExprKind::Local(id) = place.kind
            && let Some(&iv) = self.values.get(&id)
        {
            return Some(iv);
        }
        if let TypedExprKind::Int(raw) = place.kind {
            let signed_val = if int_ty.bits == 64 {
                i128::from(raw as i64)
            } else {
                raw as i128
            };
            return Some(Interval::point(signed_val));
        }
        None
    }

    /// Queries whether `@checked` integer arithmetic expression `expr` is proven not to overflow
    /// (A60 Phase 4).
    pub(crate) fn checked_arithmetic_safe(
        &mut self,
        module: &CheckedModule,
        expr: &TypedExpr,
    ) -> bool {
        let Type::Integer(_, signed) = expr.ty else {
            return false;
        };
        match &expr.kind {
            TypedExprKind::Binary(
                op @ (BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply),
                left,
                right,
            ) => {
                let flags = self.integer_flags(module, *op, left, right);
                if signed { flags.nsw } else { flags.nuw }
            }
            TypedExprKind::Unary(UnaryOp::Negate, operand) => {
                let flags = self.negation_flags(module, operand);
                if signed { flags.nsw } else { flags.nuw }
            }
            _ => false,
        }
    }

    /// Queries whether an `i64` expression is statically proven `>= 0`.
    pub(crate) fn non_negative_expr(&mut self, module: &CheckedModule, expr: &TypedExpr) -> bool {
        self.interval(module, expr).is_some_and(|iv| iv.low >= 0)
    }
    /// Entry facts that passed validation and were applied to this function (PR72 D5).
    pub(crate) fn applied_entry(&self) -> &EntryFacts {
        &self.applied_entry
    }
    /// Carried signed integer parameters `(param_index, local_id, bits)` proven `>= 0` across
    /// entry and every jumping self-tail back-edge (PR69 Phase 2).
    pub(crate) fn loop_non_negative(&self) -> &[(usize, usize, u16)] {
        &self.loop_non_negative
    }

    /// Whether `array[index]` is provably within the array's length.
    pub(crate) fn index_in_bounds(&self, array: &TypedExpr, index: &TypedExpr) -> bool {
        self.proven.contains(&address(index)) || self.local_proof(array, index)
    }

    /// Whether the `Simd.load` or `Simd.store` call whose offset argument is `offset` (F19), or the
    /// `Bytes` word load or store whose position argument it is (PR15), reads or writes only
    /// elements of its slice: `0 <= offset` and `offset + width <= len`.
    pub(crate) fn access_in_bounds(&self, offset: &TypedExpr) -> bool {
        self.proven.contains(&address(offset))
    }

    /// Whether the bounds of the slice expression `slice` lie in order inside its array (PR15).
    pub(crate) fn slice_in_bounds(&self, slice: &TypedExpr) -> bool {
        self.proven.contains(&address(slice))
    }

    /// Whether the capacity argument `capacity` of `Vec.with_cap`, `Vec.reserve`, or
    /// `Vec.reserve_mut` is proven non-negative at its evaluation point (GB90).
    pub(crate) fn capacity_non_negative(&self, capacity: &TypedExpr) -> bool {
        self.proven.contains(&address(capacity))
    }

    /// The array that the slice argument of `Simd.load`/`Simd.store` lends whole, when its length
    /// cannot change here: a shared borrow of an array, a reference or an exclusive slice local, or
    /// the whole exclusive slice that `ref mut xs` makes of one (F19).
    fn view_target(&self, argument: &TypedExpr) -> Option<Target> {
        argument.ty.slice_element()?;
        let place = match &argument.kind {
            TypedExprKind::Slice {
                value,
                start: None,
                end: None,
            } => value.as_ref(),
            _ => argument,
        };
        target(place).filter(|target| self.length_stable(target))
    }

    /// What the loop, literal and guard facts prove of `array[index]` here, where the index is
    /// a local or a literal (F12, PR14).
    fn local_proof(&self, array: &TypedExpr, index: &TypedExpr) -> bool {
        if let Some(array) = self.array_target(array) {
            let literal = self.literal_length(&array);
            return match &index.kind {
                TypedExprKind::Local(local) if index.ty == Type::I64 => {
                    self.below_length
                        .get(local)
                        .is_some_and(|t| self.same_length(t, &array))
                        || self.guarded(*local, &array)
                        || matches!(
                            (self.constant.get(local), literal),
                            (Some((_, high)), Some(length)) if *high < length
                        )
                }
                TypedExprKind::Int(value) => {
                    literal.is_some_and(|length| *value < u128::from(length))
                }
                _ => false,
            };
        }
        let Some(length) = direct_literal_length(array) else {
            return false;
        };
        match &index.kind {
            TypedExprKind::Local(local) if index.ty == Type::I64 => self
                .constant
                .get(local)
                .is_some_and(|(_, high)| *high < length),
            TypedExprKind::Int(value) => *value < u128::from(length),
            _ => false,
        }
    }

    /// The sliceable array that `array` names, when its length cannot change here.
    fn slice_target(&self, array: &TypedExpr) -> Option<Target> {
        if !matches!(array.ty, Type::Array(_)) {
            return None;
        }
        target(array).filter(|target| self.length_stable(target))
    }

    /// The collection (`[T]`, `Vec<T>`, `string` or `utf8string`) that `array` names, when its
    /// length cannot change here (F12, PR24).
    fn array_target(&self, array: &TypedExpr) -> Option<Target> {
        if !matches!(
            array.ty,
            Type::Array(_) | Type::Vec(_) | Type::String | Type::Utf8String
        ) {
            return None;
        }
        target(array).filter(|target| self.length_stable(target))
    }

    /// The tracked collection (`[T]`, `Vec<T>`, `string`, `utf8string`, refs to them, or slices)
    /// that `argument` names, when its length cannot change here (PR72).
    fn collection_target(&self, argument: &TypedExpr) -> Option<Target> {
        target(argument).filter(|target| self.length_stable(target))
    }

    /// The `Vec<T>` that a `ref Vec<T>` argument of `Vec.at` names, when its length cannot change
    /// here (PR24).
    fn vec_ref_target(&self, argument: &TypedExpr) -> Option<Target> {
        if !matches!(
            &argument.ty,
            Type::Reference(inner, false) if matches!(inner.as_ref(), Type::Vec(_))
        ) {
            return None;
        }
        target(argument).filter(|target| self.length_stable(target))
    }

    /// Whether no assignment or mutable borrow of the function can replace the collection `target`
    /// or a record or reference that holds it (PR10, PR14).
    fn length_stable(&self, target: &Target) -> bool {
        match target.root {
            Root::Static(_) => true,
            Root::Local(local) => {
                self.stable.contains(&local)
                    && self.replaced.get(&local).is_none_or(|paths| {
                        !paths.iter().any(|path| target.fields.starts_with(path))
                    })
            }
        }
    }

    fn literal_length(&self, array: &Target) -> Option<u64> {
        self.lengths.get(array).copied()
    }

    /// The length that `array` has at least, here: its literal length or what the enclosing
    /// conditions and `assert`s prove.
    fn min_length(&self, array: &Target) -> u64 {
        self.min_lengths
            .iter()
            .filter(|(target, _)| self.same_length(target, array))
            .map(|(_, length)| *length)
            .chain(self.literal_length(array))
            .max()
            .unwrap_or(0)
    }

    /// Whether a guard proves `0 <= local < len(array)` here.
    fn guarded(&self, local: usize, array: &Target) -> bool {
        self.guards
            .iter()
            .any(|(index, target)| *index == local && self.same_length(target, array))
    }

    /// Whether an active inductive scope proves `0 <= local < len(array)` for a mutable tracked
    /// local (PR33).
    fn bounded_mut(&self, local: usize, array: &Target) -> bool {
        self.bounded
            .iter()
            .any(|(index, target)| *index == local && self.same_length(target, array))
    }

    /// Whether a live `Floor` proves `local >= min` here (PR33).
    fn floor_at(&self, local: usize, min: i64) -> bool {
        self.floors
            .iter()
            .any(|floor| floor.live && floor.base == local && floor.min >= min)
    }

    /// Whether `local >= 0` is already established here (PR33).
    fn non_negative_local(&self, local: usize) -> bool {
        self.values
            .get(&local)
            .is_some_and(|values| values.low >= 0)
            || self.floor_at(local, 0)
            || self.below_length.contains_key(&local)
            || self.guards.iter().any(|(index, _)| *index == local)
            || self.bounded.iter().any(|(index, _)| *index == local)
            || self
                .windows
                .iter()
                .any(|window| window.live && window.base == local && !window.counted)
    }

    /// Every length-stable array `arr` such that `start_local <= len(arr)` (or `< len(arr)` when
    /// `strict_required` is true), following `upper_bounds`, `guards` and `below_length`
    /// transitively (PR33).
    fn upper_bound_arrays(&self, start_local: usize, strict_required: bool) -> Vec<Target> {
        let mut arrays = BTreeSet::new();
        let mut best: BTreeMap<usize, bool> = BTreeMap::new();
        let mut queue = vec![(start_local, false)];
        best.insert(start_local, false);
        while let Some((current, strict_so_far)) = queue.pop() {
            if let Some(arr) = self.below_length.get(&current) {
                arrays.insert(arr.clone());
            }
            for (guarded, arr) in &self.guards {
                if *guarded == current {
                    arrays.insert(arr.clone());
                }
            }
            for bound in &self.upper_bounds {
                if bound.local != current || bound.scale != 1 {
                    continue;
                }
                let next_strict = strict_so_far || bound.extra >= 1;
                match &bound.target {
                    BoundTarget::Length(arr) => {
                        if !strict_required || next_strict {
                            arrays.insert(arr.clone());
                        }
                    }
                    BoundTarget::Local(other) => {
                        let improves = match best.get(other) {
                            None => true,
                            Some(&prev) => next_strict && !prev,
                        };
                        if improves && best.len() < 64 {
                            best.insert(*other, next_strict);
                            queue.push((*other, next_strict));
                        }
                    }
                }
            }
        }
        arrays.into_iter().collect()
    }

    /// Whether `upper_bounds` (and `guards`/`below_length`) prove `local <= len(array)` (or
    /// `< len(array)` when `strict_required` is true) (PR33).
    fn has_upper_bound(&self, local: usize, array: &Target, strict_required: bool) -> bool {
        self.upper_bound_arrays(local, strict_required)
            .iter()
            .any(|t| self.same_length(t, array))
    }

    /// Whether `upper_bounds` (and `guards`/`below_length`) transitively prove
    /// `needed_scale * start_local + needed_extra <= len(array)` for a non-negative `start_local`
    /// (`start_local >= 0`, PR24).
    fn has_scaled_upper_bound(
        &self,
        start_local: usize,
        array: &Target,
        needed_scale: u64,
        needed_extra: u64,
    ) -> bool {
        if needed_scale == 0 {
            return false;
        }
        let mut visited: Vec<(usize, u64, u64)> = vec![(start_local, 1, 0)];
        let mut cursor = 0;
        while cursor < visited.len() {
            let (current, scale_so_far, extra_so_far) = visited[cursor];
            cursor += 1;
            let direct_guard = self
                .below_length
                .get(&current)
                .is_some_and(|t| self.same_length(t, array))
                || self
                    .guards
                    .iter()
                    .any(|(guarded, arr)| *guarded == current && self.same_length(arr, array));
            if direct_guard
                && scale_so_far >= needed_scale
                && extra_so_far.saturating_add(1) >= needed_extra
            {
                return true;
            }
            for bound in &self.upper_bounds {
                if bound.local != current {
                    continue;
                }
                let Some(next_scale) = scale_so_far.checked_mul(bound.scale) else {
                    continue;
                };
                let Some(scaled_extra) = extra_so_far.checked_mul(bound.scale) else {
                    continue;
                };
                let Some(next_extra) = scaled_extra.checked_add(bound.extra) else {
                    continue;
                };
                match &bound.target {
                    BoundTarget::Length(arr) if self.same_length(arr, array) => {
                        if next_scale >= needed_scale && next_extra >= needed_extra {
                            return true;
                        }
                    }
                    BoundTarget::Length(_) => {}
                    BoundTarget::Local(other) => {
                        let dominated = visited
                            .iter()
                            .any(|&(id, s, e)| id == *other && s >= next_scale && e >= next_extra);
                        if !dominated && visited.len() < 64 {
                            visited.push((*other, next_scale, next_extra));
                        }
                    }
                }
            }
        }
        false
    }

    /// Decomposes `expr` (`Type::I64`) into `(local, scale, offset)` representing the exact
    /// mathematical integer `scale * local + offset` (`scale >= 1`, `local` in `fixed`), only when
    /// every sub-operation is proved free of 64-bit signed overflow at the current point (PR24).
    fn affine_local_form(
        &mut self,
        module: &CheckedModule,
        expr: &TypedExpr,
        depth: u32,
    ) -> Option<(usize, u64, i128)> {
        if depth >= 16 || expr.ty != Type::I64 {
            return None;
        }
        let i64_ty = crate::interval::Int::new(64, true)?;
        match &expr.kind {
            TypedExprKind::Local(id) if self.fixed.contains(id) => Some((*id, 1, 0)),
            TypedExprKind::Binary(BinaryOp::Add, left, right) => {
                let l_iv = self.interval(module, left)?;
                let r_iv = self.interval(module, right)?;
                if !crate::interval::arithmetic(crate::interval::Operation::Add, i64_ty, l_iv, r_iv)
                    .flags
                    .nsw
                {
                    return None;
                }
                if r_iv.low == r_iv.high {
                    let (id, scale, off) = self.affine_local_form(module, left, depth + 1)?;
                    Some((id, scale, off.checked_add(r_iv.low)?))
                } else if l_iv.low == l_iv.high {
                    let (id, scale, off) = self.affine_local_form(module, right, depth + 1)?;
                    Some((id, scale, off.checked_add(l_iv.low)?))
                } else {
                    None
                }
            }
            TypedExprKind::Binary(BinaryOp::Subtract, left, right) => {
                let l_iv = self.interval(module, left)?;
                let r_iv = self.interval(module, right)?;
                if !crate::interval::arithmetic(
                    crate::interval::Operation::Subtract,
                    i64_ty,
                    l_iv,
                    r_iv,
                )
                .flags
                .nsw
                {
                    return None;
                }
                if r_iv.low == r_iv.high {
                    let (id, scale, off) = self.affine_local_form(module, left, depth + 1)?;
                    Some((id, scale, off.checked_sub(r_iv.low)?))
                } else {
                    None
                }
            }
            TypedExprKind::Binary(BinaryOp::Multiply, left, right) => {
                let l_iv = self.interval(module, left)?;
                let r_iv = self.interval(module, right)?;
                if !crate::interval::arithmetic(
                    crate::interval::Operation::Multiply,
                    i64_ty,
                    l_iv,
                    r_iv,
                )
                .flags
                .nsw
                {
                    return None;
                }
                if r_iv.low == r_iv.high && r_iv.low >= 1 {
                    let c = u64::try_from(r_iv.low).ok()?;
                    let (id, scale, off) = self.affine_local_form(module, left, depth + 1)?;
                    Some((id, scale.checked_mul(c)?, off.checked_mul(r_iv.low)?))
                } else if l_iv.low == l_iv.high && l_iv.low >= 1 {
                    let c = u64::try_from(l_iv.low).ok()?;
                    let (id, scale, off) = self.affine_local_form(module, right, depth + 1)?;
                    Some((id, scale.checked_mul(c)?, off.checked_mul(l_iv.low)?))
                } else {
                    None
                }
            }
            TypedExprKind::Binary(BinaryOp::ShiftLeft, left, right) => {
                let TypedExprKind::Int(count) = right.kind else {
                    return None;
                };
                let shift = (count & 63) as u32;
                if shift >= 63 {
                    return None;
                }
                let l_iv = self.interval(module, left)?;
                let shifted_low = l_iv.low << shift;
                let shifted_high = l_iv.high << shift;
                if shifted_low < i128::from(i64::MIN) || shifted_high > i128::from(i64::MAX) {
                    return None;
                }
                let factor = 1_u64 << shift;
                let (id, scale, off) = self.affine_local_form(module, left, depth + 1)?;
                Some((
                    id,
                    scale.checked_mul(factor)?,
                    off.checked_mul(i128::from(factor))?,
                ))
            }
            TypedExprKind::Binary(BinaryOp::BitOr | BinaryOp::BitXor, left, right) => {
                if let TypedExprKind::Binary(BinaryOp::ShiftLeft, _, shift_rhs) = &left.kind
                    && let TypedExprKind::Int(count) = shift_rhs.kind
                {
                    let shift = (count & 63) as u32;
                    if (1..63).contains(&shift) {
                        let r_iv = self.interval(module, right)?;
                        if r_iv.low == r_iv.high && r_iv.low >= 0 && r_iv.high < (1_i128 << shift) {
                            let (id, scale, off) =
                                self.affine_local_form(module, left, depth + 1)?;
                            return Some((id, scale, off.checked_add(r_iv.low)?));
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Records what `condition` proves inside the `then` branch and returns what it pushed.
    pub(crate) fn enter_condition(
        &mut self,
        module: &CheckedModule,
        condition: &TypedExpr,
    ) -> Entered {
        self.enter_condition_with(module, condition, true, true)
    }

    /// Records what the `else` branch of `if condition` knows: `not (a || b)` is `not a && not b`
    /// (A20, PR24). Also narrows intervals during emission because `negate_comparison` is exact
    /// (PR69 D6).
    pub(crate) fn enter_else_condition(
        &mut self,
        module: &CheckedModule,
        condition: &TypedExpr,
    ) -> Entered {
        self.enter_condition_with(module, condition, false, true)
    }

    fn enter_condition_with(
        &mut self,
        module: &CheckedModule,
        condition: &TypedExpr,
        positive: bool,
        refine_intervals: bool,
    ) -> Entered {
        let comparisons = extract_condition_comparisons(condition, positive);
        let mut non_negative = BTreeSet::new();
        let mut below = Vec::new();
        let mut bounds = Vec::new();
        let mut windows = Vec::new();
        for &(operator, left, right) in &comparisons {
            non_negative.extend(lower_term(operator, left, right));
            below.extend(upper_term(module, operator, left, right));
            bounds.extend(length_term(module, operator, left, right));
            windows.extend(window_term(module, operator, left, right));
        }
        // F19: `b + k` must not wrap, which the interval of `b` before this condition shows.
        let mut unwrapped = Vec::with_capacity(windows.len());
        for (base, expression, array, slack, sum) in windows {
            if !sum
                || self.interval(module, expression).is_some_and(|values| {
                    values.low >= 0 && values.high + i128::from(slack) <= i128::from(i64::MAX)
                })
            {
                unwrapped.push((base, array, slack));
            }
        }
        // The intervals first: an index that an earlier `assert` or this condition proves not
        // negative needs no `i >= 0` of its own (PR10).
        let narrowed = if refine_intervals {
            self.refine_comparisons(module, &comparisons, 0)
        } else {
            0
        };
        let before = self.guards.len();
        let lengths = self.min_lengths.len();
        let upper_before = self.upper_bounds.len();
        let floors_before = self.floors.len();
        let open = self.windows.len();
        // Each term compares a local when it runs, so a local that the condition itself assigns
        // can have another value where the condition ends: it gets no window or floor from it
        // (PR15 D12, PR24, PR33).
        let assigned = if unwrapped.is_empty() && comparisons.is_empty() {
            BTreeSet::new()
        } else {
            assigned_locals(condition)
        };
        for (index, array) in below {
            let positive_idx = non_negative.contains(&index)
                || self
                    .values
                    .get(&index)
                    .is_some_and(|values| values.low >= 0);
            if positive_idx && self.stable.contains(&index) && self.length_stable(&array) {
                self.guards.push((index, array));
            }
        }
        for (array, strict, other) in bounds {
            if !self.length_stable(&array) {
                continue;
            }
            if let Some(values) = self.interval(module, other) {
                let least = values.low + i128::from(strict);
                if let Ok(least @ 1..) = u64::try_from(least) {
                    self.min_lengths.push((array.clone(), least));
                }
            }
            if !matches!(other.kind, TypedExprKind::Local(_))
                && let Some((local, scale, offset)) = self.affine_local_form(module, other, 0)
                && let Ok(extra) = u64::try_from(offset + i128::from(strict))
            {
                self.upper_bounds.push(UpperBound {
                    local,
                    target: BoundTarget::Length(array),
                    scale,
                    extra,
                });
            }
        }
        let mut nonzero = Vec::new();
        for &(operator, left, right) in &comparisons {
            if operator == BinaryOp::NotEqual {
                if matches!(right.kind, TypedExprKind::Int(0))
                    && let Some(id) = index_local(left)
                {
                    nonzero.push(id);
                } else if matches!(left.kind, TypedExprKind::Int(0))
                    && let Some(id) = index_local(right)
                {
                    nonzero.push(id);
                }
                continue;
            }
            let pairs: [Option<(&TypedExpr, &TypedExpr, bool)>; 2] = match operator {
                BinaryOp::Less => [Some((left, right, true)), None],
                BinaryOp::LessEqual => [Some((left, right, false)), None],
                BinaryOp::Greater => [Some((right, left, true)), None],
                BinaryOp::GreaterEqual => [Some((right, left, false)), None],
                BinaryOp::Equal => [Some((left, right, false)), Some((right, left, false))],
                _ => [None, None],
            };
            for (small, large, strict) in pairs.into_iter().flatten() {
                // Upper bounds on fixed `i64` locals (PR33).
                if let Some(x) = index_local(small)
                    && self.fixed.contains(&x)
                {
                    if let Some(array) = length_root(module, large)
                        && self.length_stable(&array)
                    {
                        self.upper_bounds.push(UpperBound {
                            local: x,
                            target: BoundTarget::Length(array),
                            scale: 1,
                            extra: u64::from(strict),
                        });
                    } else if let Some(array) = last_index_root(module, large)
                        && self.length_stable(&array)
                    {
                        self.upper_bounds.push(UpperBound {
                            local: x,
                            target: BoundTarget::Length(array),
                            scale: 1,
                            extra: 1,
                        });
                    } else if let Some(y) = index_local(large)
                        && self.fixed.contains(&y)
                        && y != x
                    {
                        self.upper_bounds.push(UpperBound {
                            local: x,
                            target: BoundTarget::Local(y),
                            scale: 1,
                            extra: u64::from(strict),
                        });
                    }
                }
                // Flow-sensitive lower bounds `large >= min` on tracked `i64` locals (PR33).
                if let Some(base) = index_local(large)
                    && self.tracked.contains(&base)
                    && !assigned.contains(&base)
                    && let Some(values) = self.interval(module, small)
                {
                    let min = values.low.saturating_add(i128::from(strict));
                    if let Ok(min @ 0..) = i64::try_from(min) {
                        self.floors.push(Floor {
                            base,
                            min,
                            live: true,
                        });
                    }
                }
            }
        }
        for base in nonzero {
            if self.tracked.contains(&base)
                && !assigned.contains(&base)
                && self.non_negative_local(base)
            {
                self.floors.push(Floor {
                    base,
                    min: 1,
                    live: true,
                });
            }
        }
        // PR45: a positive floor on a `fixed` local `x <= len(arr)` implies `len(arr) >= min`.
        let fixed_floors: Vec<(usize, u64)> = self.floors[floors_before..]
            .iter()
            .filter(|floor| self.fixed.contains(&floor.base))
            .filter_map(|floor| {
                u64::try_from(floor.min)
                    .ok()
                    .filter(|&m| m >= 1)
                    .map(|m| (floor.base, m))
            })
            .collect();
        for (local, min) in fixed_floors {
            for array in self.upper_bound_arrays(local, false) {
                let extra = u64::from(self.has_upper_bound(local, &array, true));
                if let Some(least) = min.checked_add(extra) {
                    self.min_lengths.push((array, least));
                }
            }
        }
        for (base, array, slack) in unwrapped {
            if assigned.contains(&base) {
                continue;
            }
            // A fixed local keeps its value; any other tracked local keeps the window until it
            // changes (PR15). `0 <= b` comes from the condition, the interval, or a live window of
            // `b` that says so now; else a counter is not negative while the walk of `flow` finds
            // every change of it in a window (F19).
            let known = non_negative.contains(&base)
                || self.values.get(&base).is_some_and(|values| values.low >= 0)
                || self
                    .windows
                    .iter()
                    .any(|window| window.live && window.base == base && !window.counted);
            let counted = !known && self.counters.contains(&base);
            if (known || counted) && self.tracked.contains(&base) && self.length_stable(&array) {
                self.windows.push(Window {
                    base,
                    array,
                    slack,
                    live: true,
                    counted,
                });
            }
        }
        Entered {
            guards: self.guards.len() - before,
            narrowed,
            lengths: self.min_lengths.len() - lengths,
            windows: self.windows.len() - open,
            upper_bounds: self.upper_bounds.len() - upper_before,
            floors: self.floors.len() - floors_before,
            bounded: 0,
        }
    }

    pub(crate) fn leave_condition(&mut self, entered: Entered) {
        self.guards.truncate(self.guards.len() - entered.guards);
        self.restore(self.undo.len() - entered.narrowed);
        self.min_lengths
            .truncate(self.min_lengths.len() - entered.lengths);
        self.windows.truncate(self.windows.len() - entered.windows);
        self.upper_bounds
            .truncate(self.upper_bounds.len() - entered.upper_bounds);
        self.floors.truncate(self.floors.len() - entered.floors);
        self.bounded.truncate(self.bounded.len() - entered.bounded);
    }
}

/// The locals that `expression` assigns as a whole, outside the bodies of its lambdas, which
/// cannot assign the locals that they capture (PR15 D12).
fn assigned_locals(expression: &TypedExpr) -> BTreeSet<usize> {
    let mut assigned = BTreeSet::new();
    let mut work = vec![expression];
    while let Some(expression) = work.pop() {
        match &expression.kind {
            TypedExprKind::Lambda(..) => continue,
            TypedExprKind::Assign(target, _) => {
                if let TypedExprKind::Local(id) = target.kind {
                    assigned.insert(id);
                }
            }
            _ => {}
        }
        work.extend(expression.children());
    }
    assigned
}

/// The address that identifies an index expression of the body in `RangeFacts::proven`.
fn address(expression: &TypedExpr) -> usize {
    std::ptr::from_ref(expression).addr()
}

/// Extracts conjunction comparisons `(operator, left, right)` that hold when `condition` is
/// `positive` (`true` for `then`, `false` for `else`, applying De Morgan across `&&`, `||`, `!`).
fn extract_condition_comparisons(
    condition: &TypedExpr,
    positive: bool,
) -> Vec<(BinaryOp, &TypedExpr, &TypedExpr)> {
    let mut comparisons = Vec::new();
    let mut terms = vec![(condition, positive)];
    while let Some((term, pos)) = terms.pop() {
        match &term.kind {
            TypedExprKind::Unary(UnaryOp::Not, inner) => {
                terms.push((inner, !pos));
            }
            TypedExprKind::Binary(BinaryOp::And, left, right) if pos => {
                terms.push((right, true));
                terms.push((left, true));
            }
            TypedExprKind::Binary(BinaryOp::Or, left, right) if !pos => {
                terms.push((right, false));
                terms.push((left, false));
            }
            TypedExprKind::Binary(operator, left, right) if pos => {
                comparisons.push((*operator, left.as_ref(), right.as_ref()));
            }
            TypedExprKind::Binary(operator, left, right) => {
                if let Some(negated) = negate_comparison(*operator, &left.ty, &right.ty) {
                    comparisons.push((negated, left.as_ref(), right.as_ref()));
                }
            }
            _ => {}
        }
    }
    comparisons
}

/// The integer comparison that holds when `operator` does not (total order on integers; never used
/// on floating-point operands where `NaN` is unordered).
fn negate_comparison(operator: BinaryOp, left_ty: &Type, right_ty: &Type) -> Option<BinaryOp> {
    if !matches!(left_ty, Type::Integer(..)) || left_ty != right_ty {
        return None;
    }
    match operator {
        BinaryOp::Less => Some(BinaryOp::GreaterEqual),
        BinaryOp::LessEqual => Some(BinaryOp::Greater),
        BinaryOp::Greater => Some(BinaryOp::LessEqual),
        BinaryOp::GreaterEqual => Some(BinaryOp::Less),
        BinaryOp::Equal => Some(BinaryOp::NotEqual),
        BinaryOp::NotEqual => Some(BinaryOp::Equal),
        _ => None,
    }
}

enum Loop {
    BelowLength(Target),
    Constant(u64, u64),
}

#[derive(Default)]
struct Scan {
    declared: BTreeSet<usize>,
    /// The locals declared `mut`.
    mutable: BTreeSet<usize>,
    /// Ids declared more than once cannot carry facts.
    duplicated: BTreeSet<usize>,
    /// The locals assigned or mutably borrowed as a whole.
    unstable: BTreeSet<usize>,
    /// The fields of locals assigned or mutably borrowed as a whole (PR10).
    replaced: BTreeMap<usize, Vec<Vec<usize>>>,
    loops: Vec<(usize, Loop)>,
    literals: Vec<(Target, u64)>,
    seen_statics: BTreeSet<usize>,
    /// Whether the function indexes an array, calls `Simd.load`/`Simd.store` or a `Bytes` word
    /// access, or slices an array between two bounds, the only cases where `flow` can prove
    /// anything.
    indexes: bool,
    /// The `let mut` `i64` locals bound to a literal `>= 0`, and those of them that something
    /// other than `i = i + c` assigns (F19).
    counter_starts: BTreeSet<usize>,
    counter_breaks: BTreeSet<usize>,
    /// The `i64` locals, and the locals that a mutable borrow lends (PR15).
    integers: BTreeSet<usize>,
    lent: BTreeSet<usize>,
    /// Generated `$contract.result` locals whose value contains an early `return` (GD80).
    returning: BTreeSet<usize>,
}

impl Scan {
    fn declare(&mut self, id: usize) {
        if !self.declared.insert(id) {
            self.duplicated.insert(id);
        }
    }

    fn declare_local(&mut self, local: &Local) {
        self.declare(local.id);
        if local.mutable {
            self.mutable.insert(local.id);
        }
        if local.ty == Type::I64 {
            self.integers.insert(local.id);
        }
    }

    /// Marks what an assignment or mutable borrow of `target` can replace: the local, or the
    /// field of it that the place is. A place inside an element (of an array, a list or a union
    /// payload) replaces nothing that has a length here: an element write keeps every length
    /// (PR10).
    fn mutate(&mut self, target: &TypedExpr) {
        let mut place = target;
        let mut fields = Vec::new();
        let mut element = false;
        loop {
            match &place.kind {
                TypedExprKind::Local(id) => {
                    if !element && fields.is_empty() {
                        self.unstable.insert(*id);
                    } else if !element {
                        fields.reverse();
                        self.replaced.entry(*id).or_default().push(fields);
                    }
                    return;
                }
                TypedExprKind::Field(inner, field) => {
                    fields.push(*field);
                    place = inner.as_ref();
                }
                TypedExprKind::Index(inner, _)
                | TypedExprKind::ListTail(inner, _)
                | TypedExprKind::UnionPayload { value: inner, .. } => {
                    element = true;
                    place = inner.as_ref();
                }
                TypedExprKind::Dereference(inner)
                | TypedExprKind::Borrow(inner, _)
                | TypedExprKind::BorrowOperand(inner) => place = inner.as_ref(),
                _ => return,
            }
        }
    }

    fn visit(&mut self, module: &CheckedModule, expression: &TypedExpr) {
        match &expression.kind {
            TypedExprKind::Static(id) => {
                if self.seen_statics.insert(*id)
                    && let Some(data) = module.statics.get(id)
                {
                    collect_value_lengths(
                        &data.value,
                        Root::Static(*id),
                        &mut Vec::new(),
                        &mut self.literals,
                    );
                }
            }
            TypedExprKind::Assign(target, value) => {
                self.mutate(target);
                if let TypedExprKind::Local(id) = target.kind
                    && increment(id, value).is_none()
                {
                    self.counter_breaks.insert(id);
                }
            }
            TypedExprKind::Borrow(target, true) => {
                self.mutate(target);
                self.lend(target);
            }
            TypedExprKind::BorrowOperand(target)
                if matches!(expression.ty, Type::Reference(_, true)) =>
            {
                self.mutate(target);
                self.lend(target);
            }
            TypedExprKind::Index(collection, _)
                if matches!(
                    collection.ty,
                    Type::Array(_) | Type::Vec(_) | Type::String | Type::Utf8String
                ) =>
            {
                self.indexes = true;
            }
            TypedExprKind::Call(callee, arguments) => {
                if simd_access(module, callee, arguments.len()).is_some()
                    || bytes_access(module, callee, arguments.len()).is_some()
                    || vec_at_access(module, callee, arguments.len()).is_some()
                    || vec_capacity_call(module, callee, arguments.len()).is_some()
                {
                    self.indexes = true;
                }
                for argument in arguments {
                    if matches!(argument.kind, TypedExprKind::Local(_))
                        && matches!(argument.ty, Type::Reference(_, true))
                        && !argument.ty.is_view()
                    {
                        self.mutate(argument);
                        self.lend(argument);
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                if vec_capacity_call(module, callee, 1) == Some(Builtin::VecWithCapacity) {
                    self.indexes = true;
                }
                if matches!(argument.kind, TypedExprKind::Local(_))
                    && matches!(argument.ty, Type::Reference(_, true))
                    && !argument.ty.is_view()
                {
                    self.mutate(argument);
                    self.lend(argument);
                }
            }
            TypedExprKind::Slice { start, end, .. } if start.is_some() || end.is_some() => {
                self.indexes = true;
            }
            TypedExprKind::Parallel(
                Builtin::ParallelInit | Builtin::ParallelInitWith | Builtin::ParallelInitWithWorker,
                _,
            ) => {
                self.indexes = true;
            }
            TypedExprKind::Block { bindings, .. } => {
                for (local, value) in bindings {
                    self.declare_local(local);
                    if local.name == "$contract.result"
                        && local.provenance == crate::syntax::Provenance::Generated
                        && body_has_early_return(value)
                    {
                        self.returning.insert(local.id);
                    } else if let Some(length) = literal_length(module, value) {
                        self.literals.push((
                            Target {
                                root: Root::Local(local.id),
                                fields: Vec::new(),
                            },
                            length,
                        ));
                    } else if let Some(resolved) = resolve_static_subexpr(module, value) {
                        collect_value_lengths(
                            resolved,
                            Root::Local(local.id),
                            &mut Vec::new(),
                            &mut self.literals,
                        );
                    } else if matches!(value.ty, Type::Record(..)) {
                        collect_value_lengths(
                            value,
                            Root::Local(local.id),
                            &mut Vec::new(),
                            &mut self.literals,
                        );
                    }
                    if local.mutable && local.ty == Type::I64 && offset_literal(value).is_some() {
                        self.counter_starts.insert(local.id);
                    }
                }
            }
            TypedExprKind::ForRange(fr) => {
                self.declare_local(&fr.local);
                let kind = if fr.exclusive {
                    half_open_loop_kind(module, &fr.local, &fr.start, &fr.step, &fr.finish)
                } else {
                    loop_kind(
                        module,
                        &fr.local,
                        &fr.start,
                        &fr.step,
                        &fr.finish,
                        fr.descending,
                    )
                };
                if let Some(kind) = kind {
                    self.loops.push((fr.local.id, kind));
                }
            }
            TypedExprKind::ForEach(fe) => {
                self.declare_local(&fe.owner);
                self.declare_local(&fe.local);
            }
            TypedExprKind::Match(m) => {
                self.declare_local(&m.local);
                for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                    for (binding, _) in &alternative.bindings {
                        self.declare_local(binding);
                    }
                    for step in &alternative.steps {
                        if let PatternStep::Bind(binding, _) = step {
                            self.declare_local(binding);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// A local that a mutable borrow lends can change where the walk does not see it.
    fn lend(&mut self, target: &TypedExpr) {
        if let TypedExprKind::Local(id) = target.kind {
            self.lent.insert(id);
        }
    }

    fn finish(self, intervals: bool) -> RangeFacts {
        let tracked: BTreeSet<usize> = self
            .integers
            .iter()
            .filter(|id| !self.lent.contains(id) && !self.duplicated.contains(id))
            .copied()
            .collect();
        let counters = self
            .counter_starts
            .iter()
            .filter(|id| !self.counter_breaks.contains(id) && tracked.contains(id))
            .copied()
            .collect();
        let stable: BTreeSet<usize> = self
            .declared
            .into_iter()
            .filter(|id| !self.unstable.contains(id) && !self.duplicated.contains(id))
            .collect();
        let fixed = stable.difference(&self.mutable).copied().collect();
        let mut facts = RangeFacts {
            stable,
            replaced: self.replaced,
            counters,
            tracked,
            fixed,
            steps: if intervals { intervals::STEP_BUDGET } else { 0 },
            returning: self.returning,
            ..RangeFacts::default()
        };
        for (local, kind) in self.loops {
            if !facts.stable.contains(&local) {
                continue;
            }
            match kind {
                Loop::BelowLength(array) if facts.length_stable(&array) => {
                    facts.below_length.insert(local, array);
                }
                Loop::Constant(low, high) => {
                    facts.constant.insert(local, (low, high));
                }
                Loop::BelowLength(_) => {}
            }
        }
        for (target, length) in self.literals {
            if facts.length_stable(&target) {
                facts.lengths.insert(target, length);
            }
        }
        facts
    }
}

/// Records known element counts of `value` (and any immutable record fields inside it) under
/// `root` (PR14).
fn collect_value_lengths(
    value: &TypedExpr,
    root: Root,
    prefix: &mut Vec<usize>,
    out: &mut Vec<(Target, u64)>,
) {
    match (&value.ty, &value.kind) {
        (Type::Array(_), TypedExprKind::Array(elements)) => {
            if let Ok(len) = u64::try_from(elements.len()) {
                out.push((
                    Target {
                        root,
                        fields: prefix.clone(),
                    },
                    len,
                ));
            }
        }
        (Type::Array(_), TypedExprKind::NewLiteral(literal)) => {
            if let TypedExprKind::Array(elements) = &literal.kind
                && let Ok(len) = u64::try_from(elements.len())
            {
                out.push((
                    Target {
                        root,
                        fields: prefix.clone(),
                    },
                    len,
                ));
            }
        }
        (Type::String | Type::Utf8String, TypedExprKind::String(text)) => {
            if let Ok(len) = u64::try_from(text.len()) {
                out.push((
                    Target {
                        root,
                        fields: prefix.clone(),
                    },
                    len,
                ));
            }
        }
        (Type::Array(_), TypedExprKind::ByteString(bytes)) => {
            if let Ok(len) = u64::try_from(bytes.len()) {
                out.push((
                    Target {
                        root,
                        fields: prefix.clone(),
                    },
                    len,
                ));
            }
        }
        (Type::Record(..), TypedExprKind::Record(fields)) => {
            for (field, inner) in fields {
                prefix.push(*field);
                collect_value_lengths(inner, root, prefix, out);
                prefix.pop();
            }
        }
        _ => {}
    }
}

/// Resolves a shared borrow / field projection of a `Static(id)` constant to its evaluated
/// sub-expression in `module.statics` (PR14).
fn resolve_static_subexpr<'a>(
    module: &'a CheckedModule,
    expression: &'a TypedExpr,
) -> Option<&'a TypedExpr> {
    let mut place = expression;
    let mut fields = Vec::new();
    let static_id = loop {
        match &place.kind {
            TypedExprKind::Borrow(inner, false) | TypedExprKind::BorrowOperand(inner) => {
                place = inner.as_ref();
            }
            TypedExprKind::Dereference(inner) if matches!(inner.ty, Type::Reference(..)) => {
                place = inner.as_ref();
            }
            TypedExprKind::Field(record, field) if matches!(record.ty, Type::Record(..)) => {
                fields.push(*field);
                place = record.as_ref();
            }
            TypedExprKind::Static(id) => break *id,
            _ => return None,
        }
    };
    let mut current = &module.statics.get(&static_id)?.value;
    for &field in fields.iter().rev() {
        let TypedExprKind::Record(entries) = &current.kind else {
            return None;
        };
        current = entries
            .iter()
            .find_map(|(idx, val)| (*idx == field).then_some(val))?;
    }
    Some(current)
}

/// Whether `ty` is a collection type whose length `ranges.rs` tracks (PR10, PR24).
fn is_tracked_collection(ty: &Type) -> bool {
    let inner = match ty {
        Type::Reference(inner, _) => inner.as_ref(),
        other => other,
    };
    matches!(
        inner,
        Type::Array(_) | Type::Vec(_) | Type::String | Type::Utf8String
    ) || ty.slice_element().is_some()
}

/// The collection that `collection` names, looking through shared borrows and dereferences of
/// references: a collection local, a reference to one, or a collection field of a record that a
/// local holds or references (PR10, PR24).
fn target(collection: &TypedExpr) -> Option<Target> {
    if !is_tracked_collection(&collection.ty) {
        return None;
    }
    let mut place = collection;
    let mut fields = Vec::new();
    loop {
        match &place.kind {
            TypedExprKind::Borrow(inner, false) | TypedExprKind::BorrowOperand(inner) => {
                place = inner.as_ref();
            }
            TypedExprKind::Dereference(inner) if matches!(inner.ty, Type::Reference(..)) => {
                place = inner.as_ref();
            }
            TypedExprKind::Field(record, field) if matches!(record.ty, Type::Record(..)) => {
                fields.push(*field);
                place = record.as_ref();
            }
            TypedExprKind::Local(id) => {
                let referent = match &place.ty {
                    Type::Reference(inner, _) => inner.as_ref(),
                    ty => ty,
                };
                let named = if fields.is_empty() {
                    is_tracked_collection(&place.ty)
                } else {
                    matches!(referent, Type::Record(..))
                };
                fields.reverse();
                return named.then_some(Target {
                    root: Root::Local(*id),
                    fields,
                });
            }
            TypedExprKind::Static(id) => {
                let named = if fields.is_empty() {
                    is_tracked_collection(&place.ty)
                } else {
                    matches!(place.ty, Type::Record(..))
                };
                fields.reverse();
                return named.then_some(Target {
                    root: Root::Static(*id),
                    fields,
                });
            }
            _ => return None,
        }
    }
}

fn is_collection_length_callee(module: &CheckedModule, callee: &TypedExpr) -> bool {
    if crate::kg::sites::called_builtin(module, callee) == Some(Builtin::VecLength) {
        return true;
    }
    let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
        return false;
    };
    let function = &module.functions[id];
    function.origin.module == ModuleOrigin::Std
        && matches!(function.module.as_str(), "Array" | "String" | "Utf8String")
        && function.parameters.len() == 1
        && function.name.split(".$mono.").next() == Some("len")
}

/// `.length` or `Array.len` / `String.len` / `Utf8String.len` / `Vec.len`, returning
/// the collection target (F12, PR24).
fn length_root(module: &CheckedModule, expression: &TypedExpr) -> Option<Target> {
    match &expression.kind {
        TypedExprKind::Length(collection) | TypedExprKind::StringLength(collection) => {
            target(collection)
        }
        TypedExprKind::Call(callee, arguments) if arguments.len() == 1 => {
            is_collection_length_callee(module, callee).then(|| target(&arguments[0]))?
        }
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
            is_collection_length_callee(module, callee).then(|| target(argument))?
        }
        _ => None,
    }
}

/// `len(array) - 1`, returning the array.
fn last_index_root(module: &CheckedModule, expression: &TypedExpr) -> Option<Target> {
    let TypedExprKind::Binary(BinaryOp::Subtract, length, one) = &expression.kind else {
        return None;
    };
    if !matches!(one.kind, TypedExprKind::Int(1)) {
        return None;
    }
    length_root(module, length)
}

/// Known length of an inline array or string literal expression (including inlined `const` strings
/// and non-plain `const` arrays, PR14).
fn direct_literal_length(mut value: &TypedExpr) -> Option<u64> {
    while let TypedExprKind::Borrow(inner, false)
    | TypedExprKind::BorrowOperand(inner)
    | TypedExprKind::Dereference(inner) = &value.kind
    {
        value = inner;
    }
    match (&value.ty, &value.kind) {
        (Type::Array(_), TypedExprKind::Array(elements)) => u64::try_from(elements.len()).ok(),
        (Type::Array(_), TypedExprKind::NewLiteral(literal)) => match &literal.kind {
            TypedExprKind::Array(elements) => u64::try_from(elements.len()).ok(),
            _ => None,
        },
        (Type::String | Type::Utf8String, TypedExprKind::String(text)) => {
            u64::try_from(text.len()).ok()
        }
        (Type::Array(_), TypedExprKind::ByteString(bytes)) => u64::try_from(bytes.len()).ok(),
        _ => None,
    }
}

fn literal_length(module: &CheckedModule, value: &TypedExpr) -> Option<u64> {
    if let Some(len) = direct_literal_length(value) {
        return Some(len);
    }
    if let Some(resolved) = resolve_static_subexpr(module, value)
        && let Some(len) = direct_literal_length(resolved)
    {
        return Some(len);
    }
    match (&value.ty, &value.kind) {
        (Type::Array(_), TypedExprKind::NewArray(length, _)) => match length.kind {
            TypedExprKind::Int(count) if count < SIGNED_LIMIT => u64::try_from(count).ok(),
            _ => None,
        },
        (Type::Vec(_), TypedExprKind::Call(callee, arguments)) => {
            match crate::kg::sites::called_builtin(module, callee) {
                Some(Builtin::VecEmpty) if arguments.is_empty() => Some(0),
                Some(Builtin::VecOfArray) if arguments.len() == 1 => {
                    let mut arg = &arguments[0];
                    while let TypedExprKind::Borrow(inner, false)
                    | TypedExprKind::BorrowOperand(inner) = &arg.kind
                    {
                        arg = inner;
                    }
                    literal_length(module, arg)
                }
                _ => None,
            }
        }
        (Type::Vec(_), TypedExprKind::Binary(BinaryOp::Pipe, argument, callee))
            if crate::kg::sites::called_builtin(module, callee) == Some(Builtin::VecOfArray) =>
        {
            let mut arg = argument.as_ref();
            while let TypedExprKind::Borrow(inner, false) | TypedExprKind::BorrowOperand(inner) =
                &arg.kind
            {
                arg = inner;
            }
            literal_length(module, arg)
        }
        _ => None,
    }
}

fn loop_kind(
    module: &CheckedModule,
    local: &Local,
    start: &TypedExpr,
    step: &TypedExpr,
    finish: &TypedExpr,
    descending: bool,
) -> Option<Loop> {
    use TypedExprKind::Int;
    if local.ty != Type::I64 {
        return None;
    }
    // `downto` counts down by its step `1`; a range counts down by the step `-1`.
    let up = !descending && matches!(step.kind, Int(1));
    let down = matches!(step.kind, Int(MINUS_ONE)) || descending && matches!(step.kind, Int(1));
    if up
        && matches!(start.kind, Int(0))
        && let Some(array) = last_index_root(module, finish)
    {
        return Some(Loop::BelowLength(array));
    }
    if down
        && matches!(finish.kind, Int(0))
        && let Some(array) = last_index_root(module, start)
    {
        return Some(Loop::BelowLength(array));
    }
    if let (Int(first), Int(last)) = (&start.kind, &finish.kind)
        && *first < SIGNED_LIMIT
        && *last < SIGNED_LIMIT
        && (up || down)
    {
        return Some(Loop::Constant(
            (*first).min(*last) as u64,
            (*first).max(*last) as u64,
        ));
    }
    None
}

/// A22: the counter of `start ..< finish` stays below `finish`: `0 ..< xs.length` indexes `xs`,
/// and a constant range ends one before its end. Anything else proves nothing (conservative).
fn half_open_loop_kind(
    module: &CheckedModule,
    local: &Local,
    start: &TypedExpr,
    step: &TypedExpr,
    finish: &TypedExpr,
) -> Option<Loop> {
    use TypedExprKind::Int;
    if local.ty != Type::I64 {
        return None;
    }
    let up = matches!(step.kind, Int(1));
    let down = matches!(step.kind, Int(MINUS_ONE));
    if up
        && matches!(start.kind, Int(0))
        && let Some(array) = length_root(module, finish)
    {
        return Some(Loop::BelowLength(array));
    }
    if let (Int(first), Int(last)) = (&start.kind, &finish.kind)
        && *first < SIGNED_LIMIT
        && *last < SIGNED_LIMIT
    {
        if up && first < last {
            return Some(Loop::Constant(*first as u64, (*last - 1) as u64));
        }
        if down && first > last {
            return Some(Loop::Constant((*last + 1) as u64, *first as u64));
        }
    }
    None
}

fn index_local(expression: &TypedExpr) -> Option<usize> {
    match expression.kind {
        TypedExprKind::Local(id) if expression.ty == Type::I64 => Some(id),
        _ => None,
    }
}

/// `i >= 0` or `0 <= i`, returning the local.
fn lower_term(operator: BinaryOp, left: &TypedExpr, right: &TypedExpr) -> Option<usize> {
    let (local, zero) = match operator {
        BinaryOp::GreaterEqual => (left, right),
        BinaryOp::LessEqual => (right, left),
        _ => return None,
    };
    if matches!(zero.kind, TypedExprKind::Int(0)) {
        index_local(local)
    } else {
        None
    }
}

/// `i < len(v)`, `len(v) > i` or `i <= len(v) - 1`, returning the local and the array.
fn upper_term(
    module: &CheckedModule,
    operator: BinaryOp,
    left: &TypedExpr,
    right: &TypedExpr,
) -> Option<(usize, Target)> {
    match operator {
        BinaryOp::Less => Some((index_local(left)?, length_root(module, right)?)),
        BinaryOp::Greater => Some((index_local(right)?, length_root(module, left)?)),
        BinaryOp::LessEqual => Some((index_local(left)?, last_index_root(module, right)?)),
        _ => None,
    }
}

/// `len(v) >= n`, `len(v) == n`, `len(v) > n`, `len(v) != 0` and their mirrors (PR10, PR45): the
/// array, whether the bound is strict, and `n`.
fn length_term<'a>(
    module: &CheckedModule,
    operator: BinaryOp,
    left: &'a TypedExpr,
    right: &'a TypedExpr,
) -> Option<(Target, bool, &'a TypedExpr)> {
    let (length, strict, other) = match operator {
        BinaryOp::GreaterEqual | BinaryOp::Greater => (left, operator == BinaryOp::Greater, right),
        BinaryOp::LessEqual | BinaryOp::Less => (right, operator == BinaryOp::Less, left),
        BinaryOp::Equal => match length_root(module, left) {
            Some(array) => return Some((array, false, right)),
            None => (right, false, left),
        },
        BinaryOp::NotEqual => {
            if matches!(right.kind, TypedExprKind::Int(0)) {
                (left, true, right)
            } else if matches!(left.kind, TypedExprKind::Int(0)) {
                (right, true, left)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some((length_root(module, length)?, strict, other))
}

/// `b <= len(v)`, `b <= len(v) - k`, `k <= len(v) - b` and `b + k <= len(v)`, with `<` for a slack
/// of `k + 1` (or 1), and their mirrors (F19): the local `b` and its expression, the array, the slack, and whether the
/// bound is the sum `b + k`, which may wrap. For `b >= 0`, `len(v) - k` and `len(v) - b` cannot
/// wrap, as `len(v) >= 0` and `k` is a literal `>= 0`.
fn window_term<'a>(
    module: &CheckedModule,
    operator: BinaryOp,
    left: &'a TypedExpr,
    right: &'a TypedExpr,
) -> Option<(usize, &'a TypedExpr, Target, u64, bool)> {
    let (small, large, strict) = match operator {
        BinaryOp::LessEqual => (left, right, false),
        BinaryOp::Less => (left, right, true),
        BinaryOp::GreaterEqual => (right, left, false),
        BinaryOp::Greater => (right, left, true),
        _ => return None,
    };
    let slack = |k: u64| k.checked_add(u64::from(strict));
    // `b < len(v)` bounds the step `b = b + 1` of a scalar tail loop.
    if let (Some(base), Some(array)) = (index_local(small), length_root(module, large)) {
        return Some((base, small, array, u64::from(strict), false));
    }
    if let TypedExprKind::Binary(BinaryOp::Subtract, length, subtrahend) = &large.kind {
        let array = length_root(module, length)?;
        if let (Some(base), Some(k)) = (index_local(small), offset_literal(subtrahend)) {
            return Some((base, small, array, slack(k)?, false));
        }
        let (Some(base), Some(k)) = (index_local(subtrahend), offset_literal(small)) else {
            return None;
        };
        return Some((base, subtrahend, array, slack(k)?, false));
    }
    let TypedExprKind::Binary(BinaryOp::Add, first, second) = &small.kind else {
        return None;
    };
    let array = length_root(module, large)?;
    let (base, k) = match offset_literal(second) {
        Some(k) => (first.as_ref(), k),
        None => (second.as_ref(), offset_literal(first)?),
    };
    Some((index_local(base)?, base, array, slack(k)?, true))
}

/// An `i64` literal `>= 0`.
fn offset_literal(expression: &TypedExpr) -> Option<u64> {
    match expression.kind {
        TypedExprKind::Int(value) if expression.ty == Type::I64 && value < SIGNED_LIMIT => {
            u64::try_from(value).ok()
        }
        _ => None,
    }
}

/// `i + c` or `c + i` with an `i64` literal `c >= 0`: `c` (F19).
fn increment(local: usize, value: &TypedExpr) -> Option<u64> {
    let TypedExprKind::Binary(BinaryOp::Add, first, second) = &value.kind else {
        return None;
    };
    match (&first.kind, &second.kind) {
        (TypedExprKind::Local(id), _) if *id == local => offset_literal(second),
        (_, TypedExprKind::Local(id)) if *id == local => offset_literal(first),
        _ => None,
    }
}

/// An `i64` local `b`, or `b + c` and `c + b` with an `i64` literal `c >= 0`, also nested (the
/// inclusive end `e` of a slice is `e + 1`): `b` and the sum of the literals (F19, PR15).
fn based(expression: &TypedExpr) -> Option<(usize, u64)> {
    let mut expression = expression;
    let mut sum = 0_u64;
    loop {
        match &expression.kind {
            TypedExprKind::Local(id) => return index_local(expression).map(|_| (*id, sum)),
            TypedExprKind::Binary(BinaryOp::Add, first, second) => {
                let (rest, literal) = match offset_literal(second) {
                    Some(literal) => (first, literal),
                    None => (second, offset_literal(first)?),
                };
                sum = sum.checked_add(literal)?;
                expression = rest;
            }
            _ => return None,
        }
    }
}

/// The built-in and the vector type of a full call of `Simd.load` (2 arguments) or `Simd.store`
/// (3), directly or through its generated `$builtin` wrapper (F19).
pub(crate) fn simd_access(
    module: &CheckedModule,
    callee: &TypedExpr,
    count: usize,
) -> Option<(Builtin, crate::simd::SimdType)> {
    let instance = match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => instance,
        TypedExprKind::Function(FunctionRef::User(id))
            if module.functions.get(*id)?.module == "$builtin" =>
        {
            let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind else {
                return None;
            };
            let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &inner.kind else {
                return None;
            };
            instance
        }
        _ => return None,
    };
    let arity = match instance.builtin {
        Builtin::SimdLoad => 2,
        Builtin::SimdStore => 3,
        _ => return None,
    };
    match instance.types.first() {
        Some(Type::Simd(vector)) if count == arity => Some((instance.builtin, *vector)),
        _ => None,
    }
}

/// The built-in and the width in bytes of a full call of a `Bytes` word load (2 arguments, the
/// position and the bytes) or store (3, the word between them), directly or through its generated
/// `$builtin` wrapper (PR15).
pub(crate) fn bytes_access(
    module: &CheckedModule,
    callee: &TypedExpr,
    count: usize,
) -> Option<(Builtin, u64)> {
    let builtin = crate::kg::sites::called_builtin(module, callee)?;
    let (bits, _, store) = builtin.bytes_word()?;
    (count == 2 + usize::from(store)).then_some((builtin, u64::from(bits / 8)))
}

/// The element type of a full call of `Vec.at` (2 arguments: index and `ref Vec<T>`), directly or
/// through its generated `$builtin` wrapper (PR24).
pub(crate) fn vec_at_access<'a>(
    module: &'a CheckedModule,
    callee: &'a TypedExpr,
    count: usize,
) -> Option<&'a Type> {
    if count != 2 {
        return None;
    }
    let instance = match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => instance,
        TypedExprKind::Function(FunctionRef::User(id))
            if module.functions.get(*id)?.module == "$builtin" =>
        {
            let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind else {
                return None;
            };
            let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &inner.kind else {
                return None;
            };
            instance
        }
        _ => return None,
    };
    (instance.builtin == Builtin::VecAt)
        .then(|| instance.types.first())
        .flatten()
}

/// Whether `callee` with `count` supplied arguments calls `Vec.with_cap`, `Vec.reserve`,
/// `Vec.__reserve_mut`, or std `Vec.reserve_mut` (including partial application of the two-argument
/// forms), returning the corresponding `Builtin` (GB90).
pub(crate) fn vec_capacity_call(
    module: &CheckedModule,
    callee: &TypedExpr,
    count: usize,
) -> Option<Builtin> {
    if let Some(builtin) = crate::kg::sites::called_builtin(module, callee) {
        return match builtin {
            Builtin::VecWithCapacity if count == 1 => Some(builtin),
            Builtin::VecReserve | Builtin::VecReserveMut if matches!(count, 1 | 2) => Some(builtin),
            _ => None,
        };
    }
    if matches!(count, 1 | 2)
        && let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind
        && let Some(function) = module.functions.get(id)
        && function.origin.module == ModuleOrigin::Std
        && function.module == "Vec"
        && function.parameters.len() == 2
        && function.name.split(".$mono.").next() == Some("reserve_mut")
    {
        return Some(Builtin::VecReserveMut);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function<'a>(module: &'a CheckedModule, name: &str) -> &'a CheckedFunction {
        module
            .functions
            .iter()
            .find(|function| function.module == "Main" && function.name == name)
            .unwrap_or_else(|| panic!("no function {name}"))
    }

    /// Verdicts for every array index of `expression`, applying `if` facts the way the emitter does.
    fn walk(
        module: &CheckedModule,
        facts: &mut RangeFacts,
        expression: &TypedExpr,
        verdicts: &mut Vec<bool>,
    ) {
        if let TypedExprKind::Index(array, index) = &expression.kind {
            verdicts.push(facts.index_in_bounds(array, index));
        }
        if let TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } = &expression.kind
        {
            walk(module, facts, condition, verdicts);
            let pushed = facts.enter_condition(module, condition);
            walk(module, facts, then_branch, verdicts);
            facts.leave_condition(pushed);
            let pushed = facts.enter_else_condition(module, condition);
            walk(module, facts, else_branch, verdicts);
            facts.leave_condition(pushed);
            return;
        }
        for child in expression.children() {
            walk(module, facts, child, verdicts);
        }
    }

    fn verdicts_with(
        module: &CheckedModule,
        function: &CheckedFunction,
        facts: RangeFacts,
    ) -> Vec<bool> {
        let mut facts = facts;
        let mut verdicts = Vec::new();
        walk(module, &mut facts, &function.body, &mut verdicts);
        assert!(facts.guards.is_empty(), "every condition is left again");
        verdicts
    }

    fn verdicts(source: &str, name: &str) -> Vec<bool> {
        let module = crate::analyze(source).unwrap_or_else(|error| {
            panic!("{source}\n{}: {}", error.code, error.message);
        });
        let function = function(&module, name);
        verdicts_with(&module, function, analyze(&module, function, true))
    }

    /// `verdicts` in edition 2028, where record fields and array elements are assigned, in both
    /// modes of the emitter: the walk of `flow` proves the same with intervals or without.
    fn verdicts_2028(source: &str, name: &str) -> Vec<bool> {
        let module = crate::analyze_with_edition(source, crate::syntax::Edition::E2028)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        let function = function(&module, name);
        let with = verdicts_with(&module, function, analyze(&module, function, true));
        let without = verdicts_with(&module, function, analyze(&module, function, false));
        assert_eq!(with, without, "{name}: the same in both modes");
        with
    }

    /// One `verdicts_2028` row per function of `source`, by name.
    fn expect_verdicts(source: &str, rows: &[(&str, &[bool])]) {
        for (name, expected) in rows {
            assert_eq!(verdicts_2028(source, name), *expected, "{name}");
        }
    }

    #[test]
    fn asserts_prove_the_rest_of_their_block() {
        let source = "def both :: ref [i64] -> i64 -> i64\n\
            fn both values i =\n    assert (i >= 0 && i < values.length)\n    values[i] + values[i]\n\
            def split :: ref [i64] -> i64 -> i64\n\
            fn split values i =\n    assert (i >= 0)\n    assert (i < values.length)\n    values[i]\n\
            def before :: ref [i64] -> i64 -> i64\n\
            fn before values i =\n    let first = values[i]\n    assert (i >= 0 && i < values.length)\n    first + values[i]\n\
            def inner :: ref [i64] -> i64 -> bool -> i64\n\
            fn inner values i flag =\n    let first = if flag then { assert (i >= 0 && i < values.length); values[i] } else 0\n    first + values[i]\n\
            def upper :: ref [i64] -> i64 -> i64\n\
            fn upper values i =\n    assert (i < values.length)\n    values[i]\n\
            def other :: ref [i64] -> ref [i64] -> i64 -> i64\n\
            fn other values others i =\n    assert (i >= 0 && i < others.length)\n    values[i]\n\
            def moved :: ref [i64] -> i64 -> i64\n\
            fn moved values start =\n    let mut i = start\n    assert (i >= 0 && i < values.length)\n    i = i + 1\n    values[i]\n\
            def replaced :: i64 -> i64 -> i64\n\
            fn replaced count i =\n    let mut values = new [i64](count, \\k -> k)\n    assert (i >= 0 && i < values.length)\n    values = [0]\n    values[i]\n\
            def required :: ref [i64] -> i64 -> i64\n\
            fn required values i =\n    assert (i >= 0 && i < values.length)\n    if i > 0 then values[i - 1] else values[i]\n\
            def required_zero :: ref [i64] -> i64 -> i64\n\
            fn required_zero values i =\n    assert (i >= 0 && i < values.length)\n    if i >= 0 then values[i - 1] else values[i]";
        expect_verdicts(
            source,
            &[
                ("both", &[true, true]),
                ("split", &[true]),
                // An index before the `assert` and after the block that holds it keeps its check.
                ("before", &[false, true]),
                ("inner", &[true, false]),
                ("upper", &[false]),
                ("other", &[false]),
                ("moved", &[false]),
                ("replaced", &[false]),
                // PR33: `0 <= i < len` and `i > 0` (`i >= 1`) prove `0 <= i - 1 < len`; `i >= 0` does not.
                ("required", &[true, true]),
                ("required_zero", &[false, true]),
            ],
        );
    }

    #[test]
    fn masks_and_narrow_casts_prove_indices_below_a_known_length() {
        let source = "def literal :: i64 -> i64\n\
            fn literal h =\n    let table = new [i64](16, \\k -> k)\n    table[h & 15] + table[h & 16] + table[h & 31] + table[h % 16]\n\
            def asserted :: ref [i64] -> i64 -> i64\n\
            fn asserted table h =\n    assert (table.length >= 65536)\n    table[h & 0xFFFF] + table[h & 0x1FFFF]\n\
            def short :: ref [i64] -> i64 -> i64\n\
            fn short table h =\n    assert (table.length >= 65535)\n    table[h & 0xFFFF]\n\
            def byte :: ref [i64] -> ubyte -> i64\n\
            fn byte table b =\n    assert (256 <= table.length)\n    let i = b as i64\n    table[b as i64] + table[i]\n\
            def byte_short :: ref [i64] -> ubyte -> i64\n\
            fn byte_short table b =\n    assert (table.length > 254)\n    table[b as i64]\n\
            def shifted :: ref [i64] -> i64 -> i64\n\
            fn shifted table h =\n    assert (table.length >= 65535)\n    let slot = (h & 0x7FFF) <<< 1\n    table[slot] + table[slot + 1]\n\
            def condition :: ref [i64] -> ubyte -> i64\n\
            fn condition table b =\n    if table.length > 255 then table[b as i64] else 0\n\
            def equal :: ref [i64] -> i64 -> i64\n\
            fn equal table h =\n    if table.length == 8 then table[h & 7] else table[h & 7]\n\
            def unsigned :: ref [i64] -> i32u -> i64\n\
            fn unsigned table seq =\n    assert (table.length >= 256)\n    table[(seq &&& 255i32u) as i64]";
        expect_verdicts(
            source,
            &[
                ("literal", &[true, false, false, false]),
                ("asserted", &[true, false]),
                ("short", &[false]),
                ("byte", &[true, true]),
                ("byte_short", &[false]),
                // `slot + 1` can be 65535, one past the length that the `assert` proves.
                ("shifted", &[true, false]),
                ("condition", &[true]),
                ("equal", &[true, false]),
                ("unsigned", &[true]),
            ],
        );
    }

    #[test]
    fn a_guarded_mask_bounds_what_it_masks() {
        let source = "def direct :: ref [i64] -> i64 -> i64 -> i64\n\
            fn direct table mask bits =\n    assert (mask >= 0 && mask < table.length)\n    table[bits & mask] + table[mask & bits]\n\
            def unsigned :: ref [i64] -> i64 -> i64u -> i64\n\
            fn unsigned table mask bits =\n    assert (mask >= 0 && mask < table.length)\n    let wide = mask as i64u\n    table[(bits & wide) as i64] + table[(bits & (mask as i64u)) as i64]\n\
            def narrow :: ref [i64] -> i64 -> i64 -> i64\n\
            fn narrow table mask bits =\n    assert (mask >= 0 && mask < table.length)\n    table[((bits & mask) as i32) as i64]\n\
            def negative :: ref [i64] -> i64 -> i64 -> i64\n\
            fn negative table mask bits =\n    assert (mask < table.length)\n    table[bits & mask]\n\
            def either :: ref [i64] -> i64 -> i64 -> i64\n\
            fn either table mask bits =\n    assert (mask >= 0 && mask < table.length)\n    table[bits ||| mask]\n\
            def changed :: ref [i64] -> i64 -> i64 -> i64\n\
            fn changed table start bits =\n    let mut mask = start\n    assert (mask >= 0 && mask < table.length)\n    mask = mask + 1\n    table[bits & mask]";
        expect_verdicts(
            source,
            &[
                ("direct", &[true, true]),
                ("unsigned", &[true, true]),
                ("narrow", &[false]),
                ("negative", &[false]),
                ("either", &[false]),
                ("changed", &[false]),
            ],
        );
    }

    #[test]
    fn array_fields_keep_their_length_until_replaced() {
        let source = "record State { table: [i64], count: i64 }\n\
            record Outer { inner: State, tag: i64 }\n\
            def touch :: ref mut State -> unit\n\
            fn touch state = { state.count = 1; }\n\
            def written :: ref mut State -> i64 -> i64\n\
            fn written state h =\n    assert (state.table.length >= 16)\n    state.table[h & 15] = 3\n    state.count = state.count + 1\n    Array.write 0 5 state.table\n    state.table[h & 15]\n\
            def lent :: ref mut State -> i64 -> i64\n\
            fn lent state h =\n    assert (state.table.length >= 16)\n    touch state\n    state.table[h & 15]\n\
            def replaced :: ref mut State -> i64 -> i64\n\
            fn replaced state h =\n    assert (state.table.length >= 16)\n    state.table = [1]\n    state.table[h & 15]\n\
            def nested :: ref mut Outer -> i64 -> i64\n\
            fn nested outer h =\n    assert (outer.inner.table.length >= 16)\n    outer.tag = 2\n    outer.inner.count = 3\n    outer.inner.table[h & 15]\n\
            def nested_replaced :: ref mut Outer -> i64 -> i64\n\
            fn nested_replaced outer h =\n    assert (outer.inner.table.length >= 16)\n    outer.inner = State { table: [1], count: 0 }\n    outer.inner.table[h & 15]\n\
            def shared :: ref State -> i64\n\
            fn shared state =\n    let mut total = 0\n    for i in 0 ..< state.table.length do\n        total = total + state.table[i]\n    total\n\
            def local :: i64 -> i64\n\
            fn local h =\n    let mut state = State { table: new [i64](32, \\k -> k), count: 0 }\n    assert (state.table.length >= 32)\n    state.count = 5\n    state.table[h & 31]";
        expect_verdicts(
            source,
            &[
                ("written", &[true, true]),
                ("lent", &[false]),
                ("replaced", &[false]),
                ("nested", &[true]),
                ("nested_replaced", &[false]),
                ("shared", &[true]),
                ("local", &[true]),
            ],
        );
    }

    #[test]
    fn element_writes_keep_an_array_length() {
        let source = "def counted :: i64 -> i64\n\
            fn counted count =\n    let mut freqs = new [i64](count, \\_ -> 0)\n    for i in 0 ..< freqs.length do\n        freqs[i] = freqs[i] + 1\n    freqs.length\n\
            def through :: ref mut [i64] -> i64 -> i64\n\
            fn through values h =\n    assert (values.length >= 8)\n    values[h & 7] = 1\n    Array.write 0 2 values\n    values[h & 7]\n\
            def touch :: ref mut [i64] -> unit\n\
            fn touch values = { deref values = [0]; }\n\
            def lent :: ref mut [i64] -> i64 -> i64\n\
            fn lent values h =\n    assert (values.length >= 8)\n    touch values\n    values[h & 7]\n\
            def whole :: i64 -> i64\n\
            fn whole h =\n    let mut values = new [i64](8, \\k -> k)\n    values[h & 7] = 1\n    values = [0]\n    values[h & 7]\n\
            def view :: ref mut [i64..] -> i64 -> i64\n\
            fn view values h =\n    assert (values.length >= 8)\n    values[h & 7] = 1\n    Array.write 0 2 values\n    values[h & 7]";
        expect_verdicts(
            source,
            &[
                ("counted", &[true, true]),
                ("through", &[true, true]),
                ("lent", &[false]),
                ("whole", &[false, false]),
                ("view", &[true, true]),
            ],
        );
    }

    #[test]
    fn slack_windows_prove_reads_until_the_position_moves() {
        let source = "def stream :: ref [i64] -> i64 -> i64\n\
            fn stream data step =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 16 do\n        total = total + data[pos] + data[pos + 15] + data[pos + 16]\n        pos = pos + step\n    total\n\
            def unsure :: ref [i64] -> i64 -> i64\n\
            fn unsure data start =\n    let mut pos = start\n    let mut total = 0\n    while pos <= data.length - 16 do\n        total = total + data[pos]\n        pos = pos + 16\n    total\n\
            def stepped :: ref [i64] -> i64\n\
            fn stepped data =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 16 do\n        total = total + data[pos]\n        pos += 8\n        total = total + data[pos + 7] + data[pos + 8]\n        pos = pos + 8\n    total\n\
            def varied :: ref [i64] -> i64 -> i64\n\
            fn varied data step =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 4 do\n        total = total + data[pos]\n        pos = pos + step\n        total = total + data[pos]\n    total\n\
            def nested :: ref [i64] -> i64 -> i64\n\
            fn nested data step =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 16 do\n        for k in 0 ..< 2 do\n            total = total + data[pos] + k\n            pos = pos + step\n        total = total + data[pos]\n    total\n\
            def inner :: ref [i64] -> i64 -> i64\n\
            fn inner data step =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 16 do\n        for k in 0 ..< 2 do\n            total = total + data[pos] + k\n        pos = pos + step\n    total\n\
            def advance :: ref mut i64 -> unit\n\
            fn advance pos = { deref pos = deref pos + 1; }\n\
            def lent :: ref [i64] -> i64\n\
            fn lent data =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 4 do\n        total = total + data[pos]\n        advance (ref mut pos)\n    total\n\
            def outer :: ref [i64] -> i64 -> i64\n\
            fn outer data step =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos < data.length do\n        if pos <= data.length - 4 then total = total + data[pos + 3]\n        total = total + data[pos]\n        pos = pos + step\n    total\n\
            def before :: ref [i64] -> i64 -> i64\n\
            fn before data start =\n    let mut pos = start\n    pos = pos + 1\n    if pos >= 0 && pos <= data.length - 2 then data[pos] + data[pos + 1] else 0\n\
            def value_first :: ref mut [i64..] -> i64 -> i64\n\
            fn value_first data start =\n    let mut pos = start\n    if pos >= 0 && pos <= data.length - 2 then\n        data[pos] = { pos = pos + 100; 1 }\n    pos\n\
            def branches :: ref [i64] -> i64\n\
            fn branches data =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos < data.length do\n        if data[pos] == 0 && pos <= data.length - 3 then\n            total = total + data[pos + 1] + data[pos + 2]\n            pos = pos + 3\n        else\n            pos = pos + 1\n    total\n\
            def branches_counter :: ref [i64] -> i64\n\
            fn branches_counter data =\n    let mut pos = 0\n    let mut total = 0\n    while pos < data.length do\n        if data[pos] == 0 && pos <= data.length - 3 then\n            total = total + data[pos + 1] + data[pos + 2]\n            pos = pos + 3\n        else\n            pos = pos + 1\n    total\n\
            def dispatch :: ref [i64] -> i64\n\
            fn dispatch data =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 9 do\n        let tag = data[pos] & 3\n        if tag == 0 then\n            total = total + data[pos + 2]\n            pos = pos + 3\n        elif tag == 1 then\n            total = total + data[pos + 4]\n            pos = pos + 5\n        else\n            total = total + data[pos + 8]\n            pos = pos + 9\n        total = total + data[pos]\n    total\n\
            def dispatch_match :: ref [i64] -> i64\n\
            fn dispatch_match data =\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 9 do\n        match data[pos] & 3 with\n        | 0 -> { total = total + data[pos + 2]; pos = pos + 3; }\n        | 1 -> { total = total + data[pos + 4]; pos = pos + 5; }\n        | _ -> { total = total + data[pos + 8]; pos = pos + 9; }\n        total = total + data[pos]\n    total";
        expect_verdicts(
            source,
            &[
                // `pos + 16` reaches one past the slack of 16.
                ("stream", &[true, true, false]),
                // Without `pos >= 0`, a negative `pos` meets `pos <= data.length - 16`.
                ("unsure", &[false]),
                // `pos += 8` leaves a slack of 8: `pos + 7` is in it, `pos + 8` is not.
                ("stepped", &[true, true, false]),
                ("varied", &[true, false]),
                // A loop ends the windows of the locals that can change, written in it or not.
                ("nested", &[false, false]),
                ("inner", &[false]),
                ("lent", &[false]),
                ("outer", &[true, true]),
                ("before", &[true, true]),
                // The value is computed first, so the place reads `pos` after it moved.
                ("value_first", &[false]),
                // Each branch starts from the windows before the `if`: the `else` branch's
                // `pos = pos + 1` is inside the window of the loop, so `pos` stays a counter.
                ("branches", &[true, true, true]),
                ("branches_counter", &[true, true, true]),
                // After the branches, the window keeps the least slack that they leave (`9 - 9`).
                ("dispatch", &[true, true, true, true, false]),
                ("dispatch_match", &[true, true, true, true, false]),
            ],
        );
    }

    #[test]
    fn a_condition_that_assigns_a_position_opens_no_window_for_it() {
        // Each term compares `pos` when it runs; an assignment later in the same condition leaves
        // the then branch, the `while` body or the rest of the block with another value.
        let source = "def jump :: ref [i64] -> i64 -> i64\n\
            fn jump data start =\n    let mut pos = start\n    if pos >= 0 && pos <= data.length - 1 && { pos = pos + 100000000; true } then data[pos] else -1\n\
            def lexer :: ref [i64] -> i64 -> i64\n\
            fn lexer data start =\n    let mut pos = start\n    if pos >= 0 && pos <= data.length - 2 && (if data[pos] == 0 then { pos = pos + 1; true } else false) then data[pos + 1] else -1\n\
            def counter :: ref [i64] -> i64\n\
            fn counter xs =\n    let mut i = 0\n    let mut total = 0\n    while i < xs.length do\n        if i < xs.length && { i = i + 1; true } then total = total + xs[i] else ()\n    total\n\
            def between :: ref [i64] -> i64 -> i64\n\
            fn between data start =\n    let mut pos = start\n    if pos >= 0 && { pos = pos - 5; true } && pos <= data.length - 1 then data[pos] else -1\n\
            def looped :: ref [i64] -> i64 -> i64\n\
            fn looped data start =\n    let mut pos = start\n    let mut total = 0\n    while pos >= 0 && pos < data.length && { pos = pos + 1; true } do\n        total = total + data[pos]\n    total\n\
            def asserted :: ref [i64] -> i64 -> i64\n\
            fn asserted data start =\n    let mut pos = start\n    assert (pos >= 0 && pos <= data.length - 1 && { pos = pos + 3; true })\n    data[pos]\n\
            def first :: ref [i64] -> i64 -> i64\n\
            fn first data start =\n    let mut pos = start\n    if { pos = pos + 1; true } && pos >= 0 && pos <= data.length - 1 then data[pos] else -1";
        expect_verdicts(
            source,
            &[
                ("jump", &[false]),
                // `data[pos]` in the condition runs before any window; `data[pos + 1]` after it moved.
                ("lexer", &[false, false]),
                // The increment lies in the loop's window, so `i` stays a counter, but the window of
                // the `if` would describe `i` before it.
                ("counter", &[false]),
                ("between", &[false]),
                ("looped", &[false]),
                ("asserted", &[false]),
                // Even an assignment before every term opens no window (the rule is the simplest).
                ("first", &[false]),
            ],
        );
    }

    #[test]
    fn mutable_local_facts_use_the_state_when_each_operand_was_read() {
        let source = "def index_band :: i64 -> i64\n\
            fn index_band start =\n    let values = [10, 20, 30]\n    let mut x = start\n    values[x &&& { x = 0; -1 }]\n\
            def index_shift :: i64 -> i64\n\
            fn index_shift start =\n    let values = [10, 20, 30]\n    let mut x = start\n    values[x >>> { x = 0; 0 }]\n\
            def index_div :: i64 -> i64\n\
            fn index_div start =\n    let values = [10, 20, 30]\n    let mut x = start\n    values[x / { x = 0; 1 }]\n\
            def let_guard :: i64 -> i64\n\
            fn let_guard start =\n    let values = [10, 20, 30]\n    let mut x = start\n    let j = x &&& { x = 0; -1 }\n    values[j]\n\
            def assigned_state :: i64 -> i64\n\
            fn assigned_state start =\n    let values = [10, 20, 30]\n    let mut y = start\n    let mut m = 0\n    m = y &&& { y = 0; -1 }\n    values[m]\n\
            def condition_bound :: i64 -> i64 -> i64\n\
            fn condition_bound start limit =\n    let values = [10, 20, 30]\n    let mut m = start\n    let mut y = limit\n    if m >= 0 && m < (y >>> { y = 0; 0 }) then values[m] else -1\n\
            def nested_condition :: i64 -> i64 -> i64\n\
            fn nested_condition start limit =\n    let values = [10, 20, 30]\n    let mut m = start\n    let mut y = limit\n    if m >= 0 then (if m < (y >>> { y = 0; 0 }) then values[m] else -1) else -1\n\
            def range_finish :: i64 -> i64\n\
            fn range_finish limit =\n    let values = [10, 20, 30]\n    let mut y = limit\n    let mut total = 0\n    for i in 0 ..< (y >>> { y = 0; 0 }) do\n        total = total + values[i]\n    total\n\
            def range_start :: i64 -> i64\n\
            fn range_start first =\n    let values = [10, 20, 30]\n    let mut x = first\n    let mut total = 0\n    for i in x ..< ({ x = 0; 3 }) do\n        total = total + values[i]\n    total\n\
            def branch :: i64 -> i64\n\
            fn branch n =\n    let xs = [10, 20, 30]\n    let mut i = 1\n    xs[if i >= 0 && i < xs.length then (({ i = n; -1 }) &&& i) else 0]\n\
            def other_branch :: i64 -> i64\n\
            fn other_branch n =\n    let xs = [10, 20, 30]\n    let mut i = 1\n    xs[if i < 0 || i >= xs.length then 0 else (({ i = n; -1 }) &&& i)]\n\
            def condition :: i64 -> i64\n\
            fn condition n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    let mut cap = 1000000\n    if i >= 0 && i < cap && { cap = xs.length; true } then xs[i] else 7\n\
            def down :: i64 -> i64\n\
            fn down n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    let mut total = 0\n    for k in i .. -1 ..= { i = 0; 0 } do total = total + xs[k]\n    total\n\
            def first :: i64 -> i64\n\
            fn first n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    let mut cap = 1000000\n    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0\n\
            def after_stmt :: i64 -> i64\n\
            fn after_stmt start =\n    let values = [10, 20, 30]\n    let mut x = start\n    x = 0\n    values[x &&& -1]\n\
            def reads_after :: i64 -> i64\n\
            fn reads_after n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    xs[({ i = 0; -1 }) &&& i]\n\
            def reads_new :: i64 -> i64\n\
            fn reads_new n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    xs[if i >= 0 && i < xs.length then (({ i = 2; -1 }) &&& i) else 0]\n\
            def reads_old :: i64 -> i64\n\
            fn reads_old n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    xs[if i >= 0 && i < xs.length then (i &&& { i = 9; -1 }) else 0]\n\
            def counted :: i64 -> i64\n\
            fn counted k =\n    let xs = [10, 20, 30]\n    let mut count = 0\n    xs[if k >= 0 && k < xs.length then (k &&& { count = count + 1; -1 }) else 0] + count\n\
            def chosen :: i64 -> i64\n\
            fn chosen n =\n    let xs = [10, 20, 30]\n    let mut i = n\n    if n > 5 then i = 0 else i = 2\n    xs[i]\n\
            def if_sub :: i64 -> i64\n\
            fn if_sub start =\n    let values = [10, 20, 30]\n    let mut x = start\n    if x >= 100 then values[{ x = x - 100; x }] else -1";
        expect_verdicts(
            source,
            &[
                ("index_band", &[false]),
                ("index_shift", &[false]),
                ("index_div", &[false]),
                ("let_guard", &[false]),
                ("assigned_state", &[false]),
                ("condition_bound", &[false]),
                ("nested_condition", &[false]),
                ("range_finish", &[false]),
                ("range_start", &[false]),
                ("branch", &[false]),
                ("other_branch", &[false]),
                ("condition", &[false]),
                ("down", &[false]),
                ("first", &[false]),
                ("after_stmt", &[true]),
                ("reads_after", &[true]),
                ("reads_new", &[true]),
                ("reads_old", &[true]),
                ("counted", &[true]),
                ("chosen", &[true]),
                ("if_sub", &[false]),
            ],
        );
    }

    #[test]
    fn ensures_after_early_return_joins_returned_paths() {
        let source = "def choose :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> [7, 8, 9, 11][out] == 7\n\
                \x20   if n > 50 then return n\n\
                \x20   0\n\
            def at :: [i64] -> i64 -> i64 = \\xs mut i ->\n\
                \x20   @requires xs.length >= 3\n\
                \x20   @ensures \\_ -> xs[i] != 123456\n\
                \x20   if i > 100 then return 0\n\
                \x20   i = 0\n\
                \x20   xs[i]\n\
            def v1 :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> [7, 8, 9, 11][out] >= 7\n\
                \x20   if n > 50 then return 3\n\
                \x20   0\n\
            def v2 :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> [7, 8, 9, 11][out] >= 7\n\
                \x20   if n >= 0 && n < 4 then return n\n\
                \x20   0\n\
            def v3 :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> if out >= 0 && out < 4 then [7, 8, 9, 11][out] >= 7 else true\n\
                \x20   if n > 50 then return n\n\
                \x20   0\n\
            def v4 :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> [7, 8, 9, 11][out] >= 7\n\
                \x20   let clamp = \\x -> if x > 3 then return 3 else x\n\
                \x20   (clamp n) &&& 3\n\
            def v5 :: [i64] -> i64 -> i64 = \\xs mut i ->\n\
                \x20   @requires xs.length >= 3\n\
                \x20   @ensures \\_ -> xs[i] >= 0\n\
                \x20   if i > 100 then\n\
                \x20       i = 1\n\
                \x20       return 0\n\
                \x20   i = 0\n\
                \x20   xs[i]\n\
            def v6 :: i64 -> i64 = \\n ->\n\
                \x20   @ensures \\out -> [7, 8, 9, 11][out] >= 7\n\
                \x20   n &&& 3";
        expect_verdicts(
            source,
            &[
                ("choose", &[false]),
                ("at", &[true, false]),
                ("v1", &[true]),
                ("v2", &[true]),
                ("v3", &[true]),
                ("v4", &[true]),
                ("v5", &[true, true]),
                ("v6", &[true]),
            ],
        );
    }

    /// `walk`, and the facts of the `else` branch too, as the effect summary applies them (A20).
    fn walk_else(
        module: &CheckedModule,
        facts: &mut RangeFacts,
        expression: &TypedExpr,
        verdicts: &mut Vec<bool>,
    ) {
        if let TypedExprKind::Index(array, index) = &expression.kind {
            verdicts.push(facts.index_in_bounds(array, index));
        }
        if let TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } = &expression.kind
        {
            walk_else(module, facts, condition, verdicts);
            let pushed = facts.enter_condition(module, condition);
            walk_else(module, facts, then_branch, verdicts);
            facts.leave_condition(pushed);
            let pushed = facts.enter_else_condition(module, condition);
            walk_else(module, facts, else_branch, verdicts);
            facts.leave_condition(pushed);
            return;
        }
        for child in expression.children() {
            walk_else(module, facts, child, verdicts);
        }
    }

    fn else_verdicts(source: &str, name: &str) -> Vec<bool> {
        let module = crate::analyze(source).unwrap_or_else(|error| {
            panic!("{source}\n{}: {}", error.code, error.message);
        });
        let function = function(&module, name);
        let mut facts = analyze(&module, function, false);
        let mut verdicts = Vec::new();
        walk_else(&module, &mut facts, &function.body, &mut verdicts);
        assert!(facts.guards.is_empty(), "every condition is left again");
        verdicts
    }

    #[test]
    fn else_branch_of_or_proves_the_index() {
        let source = "def guard :: ref [i64] -> i64 -> i64\n\
            fn guard values i = if i < 0 || i >= values.length then 0 else values[i]\n\
            def flipped :: ref [i64] -> i64 -> i64\n\
            fn flipped values i = if values.length <= i || 0 > i then 0 else values[i]";
        assert_eq!(else_verdicts(source, "guard"), [true]);
        assert_eq!(else_verdicts(source, "flipped"), [true]);
        // PR24: both `flow::prove` and the emitter's walk apply `enter_else_condition`.
        assert_eq!(verdicts(source, "guard"), [true]);
        assert_eq!(verdicts(source, "flipped"), [true]);
    }

    #[test]
    fn else_branch_keeps_weak_conditions_unproven() {
        let source = "def weak :: ref [i64] -> i64 -> i64\n\
            fn weak values i = if i < 0 || i > values.length then 0 else values[i]\n\
            def half :: ref [i64] -> i64 -> i64\n\
            fn half values i = if i >= values.length then 0 else values[i]\n\
            def both :: ref [i64] -> i64 -> i64\n\
            fn both values i = if i < 0 && i >= values.length then 0 else values[i]\n\
            def then_side :: ref [i64] -> i64 -> i64\n\
            fn then_side values i = if i < 0 || i >= values.length then values[i] else 0";
        for name in ["weak", "half", "both", "then_side"] {
            assert_eq!(else_verdicts(source, name), [false], "{name}");
        }
    }

    #[test]
    fn forward_and_backward_length_loops_prove_their_indices() {
        let source = "def forward :: ref [i64] -> i64\n\
            fn forward values =\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        total = total + values[i]\n    total\n\
            def backward :: ref [i64] -> i64\n\
            fn backward values =\n    let mut total = 0\n    for i in values.length - 1 .. -1 .. 0 do\n        total = total + values[i]\n    total\n\
            def standard :: ref [i64] -> i64\n\
            fn standard values =\n    let mut total = 0\n    for i in 0 .. Array.len values - 1 do\n        total = total + values[i]\n    total\n\
            def owned :: i64 -> i64\n\
            fn owned count =\n    let values = new [i64](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        total = total + values[i]\n    total\n\
            def counted :: ref [i64] -> i64\n\
            fn counted values =\n    let mut total = 0\n    for i = 0 to values.length - 1 do\n        total = total + values[i]\n    total\n\
            def counted_down :: ref [i64] -> i64\n\
            fn counted_down values =\n    let mut total = 0\n    for i = values.length - 1 downto 0 do\n        total = total + values[i]\n    total";
        for name in [
            "forward",
            "backward",
            "standard",
            "owned",
            "counted",
            "counted_down",
        ] {
            assert_eq!(verdicts(source, name), [true], "{name}");
        }
    }

    #[test]
    fn constant_loops_and_literal_lengths_prove_constant_indices() {
        let source = "def literal :: i64 -> i64\n\
            fn literal seed =\n    let values = [10, 20, 30]\n    values[0] + values[2] + seed\n\
            def past :: i64 -> i64\n\
            fn past seed =\n    let values = [10, 20, 30]\n    values[3] + seed\n\
            def negative :: i64 -> i64\n\
            fn negative seed =\n    let values = [10, 20, 30]\n    values[-1] + seed\n\
            def created :: i64 -> i64\n\
            fn created seed =\n    let values = new [i64](3, \\i -> i)\n    values[2] + seed\n\
            def literal_new :: i64 -> i64\n\
            fn literal_new seed =\n    let values = new [10, 20]\n    values[1] + values[2] + seed\n\
            def up :: i64 -> i64\n\
            fn up seed =\n    let values = [10, 20, 30]\n    let mut total = seed\n    for i in 0 .. 2 do\n        total = total + values[i]\n    total\n\
            def down :: i64 -> i64\n\
            fn down seed =\n    let values = [10, 20, 30]\n    let mut total = seed\n    for i in 2 .. -1 .. 0 do\n        total = total + values[i]\n    total\n\
            def beyond :: i64 -> i64\n\
            fn beyond seed =\n    let values = [10, 20, 30]\n    let mut total = seed\n    for i in 0 .. 3 do\n        total = total + values[i]\n    total\n\
            def counted_down :: i64 -> i64\n\
            fn counted_down seed =\n    let values = [10, 20, 30]\n    let mut total = seed\n    for i = 2 downto 0 do\n        total = total + values[i]\n    total\n\
            def counted_beyond :: i64 -> i64\n\
            fn counted_beyond seed =\n    let values = [10, 20, 30]\n    let mut total = seed\n    for i = 3 downto 0 do\n        total = total + values[i]\n    total";
        assert_eq!(verdicts(source, "literal"), [true, true]);
        assert_eq!(verdicts(source, "past"), [false]);
        assert_eq!(verdicts(source, "negative"), [false]);
        assert_eq!(verdicts(source, "created"), [true]);
        assert_eq!(verdicts(source, "literal_new"), [true, false]);
        assert_eq!(verdicts(source, "up"), [true]);
        assert_eq!(verdicts(source, "down"), [true]);
        assert_eq!(verdicts(source, "beyond"), [false]);
        assert_eq!(verdicts(source, "counted_down"), [true]);
        assert_eq!(verdicts(source, "counted_beyond"), [false]);
    }

    #[test]
    fn assignments_and_mutable_borrows_make_arrays_unstable() {
        let source = "def replaced :: i64 -> i64\n\
            fn replaced count =\n    let mut values = new [i64](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        values = [0]\n        total = total + values[i]\n    total\n\
            def touch :: ref mut [i64] -> unit\n\
            fn touch values = ()\n\
            def borrowed :: i64 -> i64\n\
            fn borrowed seed =\n    let mut values = [10, 20, 30]\n    touch (ref mut values)\n    values[2] + seed\n\
            def untouched :: i64 -> i64\n\
            fn untouched seed =\n    let mut values = [10, 20, 30]\n    values[2] + seed";
        assert_eq!(verdicts(source, "replaced"), [false]);
        assert_eq!(verdicts(source, "borrowed"), [false]);
        assert_eq!(verdicts(source, "untouched"), [true]);
    }

    #[test]
    fn unmatched_shapes_keep_their_checks() {
        let source = "def inclusive :: i64 -> i64\n\
            fn inclusive count =\n    let values = new [i64](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. values.length do\n        total = total + values[i]\n    total\n\
            def other :: i64 -> i64\n\
            fn other count =\n    let a = new [i64](count, \\i -> i)\n    let b = new [i64](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. a.length - 1 do\n        total = total + b[i]\n    total\n\
            def counted :: i64 -> i64\n\
            fn counted count =\n    let values = new [i64](count, \\i -> i)\n    let mut total = 0\n    let mut i = 0\n    while i < values.length do\n        total = total + values[i]\n        i = i + 1\n    total\n\
            def folded :: i64 -> i64\n\
            fn folded count =\n    let values = new [i64](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. values.length - 1 + 0 do\n        total = total + values[i]\n    total\n\
            def linked :: i64 -> i64\n\
            fn linked count =\n    let values = new [|i64|](count, \\i -> i)\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        total = total + values[i]\n    total\n\
            def nested :: i64 -> i64\n\
            fn nested count =\n    let rows = new [[i64]](count, \\i -> new [i64](count, \\j -> j))\n    let mut total = 0\n    for i in 0 .. rows.length - 1 do\n        total = total + rows[i][0]\n    total";
        for name in ["inclusive", "other", "folded", "linked"] {
            assert_eq!(verdicts(source, name), [false], "{name}");
        }
        // PR15: the window of `i < values.length` proves the counter `i` (F19's induction).
        assert_eq!(verdicts(source, "counted"), [true]);
        // The outer index (`[0]`) comes first in traversal order and indexes a temporary.
        assert_eq!(verdicts(source, "nested"), [false, true]);
    }

    #[test]
    fn lambda_bodies_get_no_facts() {
        let source = "def with_closure :: ref [i64] -> i64\n\
            fn with_closure values =\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        let read = \\unused -> values[i]\n        total = total + read 0\n    total";
        let module = crate::analyze(source).unwrap();
        let mut checked = 0;
        for function in module
            .functions
            .iter()
            .filter(|function| matches!(function.module.as_str(), "Main" | "$lambda"))
        {
            let verdicts = verdicts_with(&module, function, analyze(&module, function, true));
            assert!(!verdicts.contains(&true), "{}: {verdicts:?}", function.name);
            checked += verdicts.len();
        }
        assert_eq!(checked, 1, "the closure body indexes once");
    }

    #[test]
    fn dominating_conjunction_proves_the_then_branch_only() {
        let source = "def guarded :: i64 -> i64\n\
            fn guarded index =\n    let values = [10, 20, 30]\n    let first = if index >= 0 && index < values.length then values[index] else 0\n    let second = if index >= 0 then values[index] else 0\n    let third = if index < values.length && 0 <= index then values[index] else values[index]\n    first + second + third + values[index]\n\
            def forms :: i64 -> i64\n\
            fn forms index =\n    let values = [10, 20, 30]\n    let a = if values.length > index && index >= 0 then values[index] else 0\n    let b = if 0 <= index && index <= values.length - 1 then values[index] else 0\n    a + b\n\
            def upper_only :: i64 -> i64\n\
            fn upper_only index =\n    let values = [10, 20, 30]\n    if index < values.length then values[index] else 0\n\
            def disjunction :: i64 -> i64\n\
            fn disjunction index =\n    let values = [10, 20, 30]\n    if index >= 0 || index < values.length then values[index] else 0\n\
            def reassigned :: i64 -> i64\n\
            fn reassigned seed =\n    let values = [10, 20, 30]\n    let mut index = seed\n    index = index + 1\n    if index >= 0 && index < values.length then values[index] else 0\n\
            def rec walk :: i64 -> i64 -> i64\n\
            fn rec walk i total =\n    let values = [10, 20, 30]\n    if i >= 0 && i < values.length then walk (i + 1) (total + values[i]) else total";
        assert_eq!(
            verdicts(source, "guarded"),
            [true, false, true, false, false]
        );
        assert_eq!(verdicts(source, "forms"), [true, true]);
        assert_eq!(verdicts(source, "upper_only"), [false]);
        assert_eq!(verdicts(source, "disjunction"), [false]);
        // PR15: the condition proves the value that the mutable local has there.
        assert_eq!(verdicts(source, "reassigned"), [true]);
        // Parameters change at a self tail call, but the guard only covers the same iteration.
        assert_eq!(verdicts(source, "walk"), [true]);
    }

    #[test]
    fn node_budget_falls_back_to_no_facts() {
        let source = "def forward :: ref [i64] -> i64\n\
            fn forward values =\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        total = total + values[i]\n    total";
        let module = crate::analyze(source).unwrap();
        let function = function(&module, "forward");
        assert_eq!(
            verdicts_with(
                &module,
                function,
                analyze_within(&module, function, NODE_BUDGET, true)
            ),
            [true]
        );
        assert_eq!(
            verdicts_with(
                &module,
                function,
                analyze_within(&module, function, 8, true)
            ),
            [false]
        );
    }

    /// The flags that the engine proves for every integer `+ - *` of an expression, in the order the
    /// emitter reaches them, applying `bind`, `enter_counter` and `enter_condition` where it does.
    fn flag_walk(
        module: &CheckedModule,
        facts: &mut RangeFacts,
        expression: &TypedExpr,
        flags: &mut Vec<String>,
    ) {
        match &expression.kind {
            TypedExprKind::Block { bindings, result } => {
                for (local, value) in bindings {
                    flag_walk(module, facts, value, flags);
                    facts.bind(module, local, value);
                }
                flag_walk(module, facts, result, flags);
            }
            TypedExprKind::ForRange(fr) => {
                for part in [&fr.start, &fr.step, &fr.finish] {
                    flag_walk(module, facts, part, flags);
                }
                facts.enter_counter(
                    module,
                    &fr.local,
                    &fr.start,
                    &fr.step,
                    &fr.finish,
                    fr.descending,
                );
                flag_walk(module, facts, &fr.body, flags);
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                flag_walk(module, facts, condition, flags);
                let entered = facts.enter_condition(module, condition);
                flag_walk(module, facts, then_branch, flags);
                facts.leave_condition(entered);
                flag_walk(module, facts, else_branch, flags);
            }
            TypedExprKind::Binary(operator, left, right) => {
                flag_walk(module, facts, left, flags);
                flag_walk(module, facts, right, flags);
                let symbol = match operator {
                    BinaryOp::Add => "+",
                    BinaryOp::Subtract => "-",
                    BinaryOp::Multiply => "*",
                    _ => return,
                };
                if matches!(left.ty, Type::Integer(bits, _) if bits <= 64) {
                    let proven = facts.integer_flags(module, *operator, left, right);
                    flags.push(format!("{symbol} {}", proven.text()).trim().to_owned());
                }
            }
            _ => {
                for child in expression.children() {
                    flag_walk(module, facts, child, flags);
                }
            }
        }
    }

    fn flags_with(
        module: &CheckedModule,
        function: &CheckedFunction,
        facts: RangeFacts,
    ) -> Vec<String> {
        let mut facts = facts;
        let mut flags = Vec::new();
        flag_walk(module, &mut facts, &function.body, &mut flags);
        assert!(facts.undo.is_empty(), "every narrowing is undone again");
        flags
    }

    fn flags(source: &str, name: &str) -> Vec<String> {
        let module = crate::analyze(source).unwrap_or_else(|error| {
            panic!("{source}\n{}: {}", error.code, error.message);
        });
        let function = function(&module, name);
        flags_with(&module, function, analyze(&module, function, true))
    }

    /// One function per row: its source after `fn`, and the flags of its `+ - *` in order.
    fn expect_flags(rows: &[(&str, &[&str])]) {
        for (index, (definition, expected)) in rows.iter().enumerate() {
            let source = format!("def f :: {definition}");
            assert_eq!(flags(&source, "f"), *expected, "row {index}: {definition}");
        }
    }

    #[test]
    fn types_casts_masks_and_remainders_prove_flags_without_any_flow() {
        expect_flags(&[
            // A narrow value widened keeps its range: 255 * 3 + 1 fits an i32 either way.
            (
                "i8u -> i32\nfn f x = (x as i32) * 3 + 1",
                &["* nuw nsw", "+ nuw nsw"],
            ),
            // As an unsigned number an i8 is not below 128, so only the signed reading proves it.
            ("i8 -> i32\nfn f x = (x as i32) * 3", &["* nsw"]),
            ("i32 -> i32 -> i32\nfn f a b = a + b", &["+"]),
            ("i8 -> i8\nfn f x = x + 1", &["+"]),
            ("i64 -> i64\nfn f x = (x & 255) + 1", &["+ nuw nsw"]),
            ("i64 -> i64\nfn f x = (x & 255) * (x & 255)", &["* nuw nsw"]),
            ("i64 -> i64\nfn f x = x % 10 + 1", &["+ nsw"]),
            ("i64u -> i64u\nfn f x = x % 10 + 48", &["+ nuw nsw"]),
            ("i64u -> i64u\nfn f x = (x >>> 56) + 1", &["+ nuw nsw"]),
            ("i64 -> i64\nfn f x = (x <<< 3) + 1", &["+"]),
            ("i64 -> i64\nfn f x = (x / 4) + 1", &["+ nsw"]),
            // A mask with the sign bit set, a variable shift and an `or` prove nothing.
            ("i64 -> i64\nfn f x = (x & -2) + 1", &["+"]),
            ("i64 -> i64 -> i64\nfn f x n = (x >>> n) + 1", &["+"]),
            ("i64 -> i64 -> i64\nfn f x y = (x | y) + 1", &["+"]),
            // A cast that wraps can be any value of the narrower type.
            ("i64 -> i8\nfn f x = (x as i8) + 1", &["+"]),
            ("i64 -> i8\nfn f x = ((x & 127) as i8) + 1", &["+ nuw"]),
            ("i64 -> i64\nfn f x = (-(x & 255)) + 255", &["+ nsw"]),
            ("i64 -> i64\nfn f x = (~(x & 255)) + 256", &["+ nsw"]),
            (
                "bool -> i64\nfn f c = (if c then 3 else 9) + 1",
                &["+ nuw nsw"],
            ),
            // `length` is not negative and below 2^63.
            (
                "ref [i64] -> i64\nfn f values = values.length + 1",
                &["+ nuw"],
            ),
            (
                "ref [i64] -> i64\nfn f values = values.length - 1",
                &["- nsw"],
            ),
            (
                "ref [i64] -> i64\nfn f values = Array.len values - 1",
                &["- nsw"],
            ),
            ("ref string -> i64\nfn f text = text.length * 2", &["* nuw"]),
        ]);
    }

    #[test]
    fn let_values_and_loop_counters_carry_their_ranges() {
        expect_flags(&[
            (
                "i64 -> i64\nfn f x =\n    let y = x & 15\n    y * 4 + 1",
                &["* nuw nsw", "+ nuw nsw"],
            ),
            // A mutable local can change, so it proves nothing.
            (
                "i64 -> i64\nfn f x =\n    let mut y = x & 15\n    y * 4",
                &["*"],
            ),
            (
                "i64 -> i64\nfn f x =\n    let y = x & 15\n    let z = y + 3\n    z * z",
                &["+ nuw nsw", "* nuw nsw"],
            ),
            (
                "i64 -> i64\nfn f n =\n    let mut total = 0\n    for i in 0 .. 99 do total = total + i * 2\n    total",
                &["* nuw nsw", "+"],
            ),
            (
                "i64 -> i64\nfn f n =\n    let mut total = 0\n    for i in 100 .. -1 .. 1 do total = total + (i - 1)\n    total",
                &["- nuw nsw", "+"],
            ),
            // The counter of a loop to an unknown bound is not negative, and can be the maximum.
            (
                "i64 -> i64\nfn f n =\n    let mut total = 0\n    for i in 0 .. n do total = total + (i + 1)\n    total",
                &["+ nuw", "+"],
            ),
            // Down to an unknown bound the counter stays below its start.
            (
                "i64 -> i64\nfn f n =\n    let mut total = 0\n    for i in 9 .. -1 .. n do total = total + (i + 1)\n    total",
                &["+ nsw", "+"],
            ),
            // A step of unknown sign keeps the counter between the bounds, both of them.
            (
                "i64 -> i64 -> i64\nfn f n s =\n    let mut total = 0\n    for i in 0 .. s .. 9 do total = total + (i + 1)\n    total",
                &["+ nuw nsw", "+"],
            ),
            // A counter of an unsigned type counts up whatever the step.
            (
                "i8u -> i64\nfn f n =\n    let mut total = 0\n    for i in 0i8u .. n do total = total + ((i as i64) + 1)\n    total",
                &["+ nuw nsw", "+"],
            ),
            // `downto` counts down, an unsigned counter too: it stays between the end and the start.
            (
                "i64 -> i64\nfn f n =\n    let mut total = 0\n    for i = 100 downto 1 do total = total + (i - 1)\n    total",
                &["- nuw nsw", "+"],
            ),
            (
                "i64u -> i64u\nfn f n =\n    let mut total = 0i64u\n    for i = n downto 1i64u do total = total + (i - 1i64u)\n    total",
                &["- nuw", "+"],
            ),
            (
                "ref [i64] -> i64\nfn f values =\n    let mut total = 0\n    for i in 0 .. values.length - 1 do total = total + (i + 1)\n    total",
                &["- nsw", "+ nuw nsw", "+"],
            ),
        ]);
    }

    #[test]
    fn conditions_narrow_their_locals_in_the_then_branch_only() {
        expect_flags(&[
            (
                "i64 -> i64\nfn f x = if x < 100 && x >= 0 then x + 1 else 0",
                &["+ nuw nsw"],
            ),
            (
                "i64 -> i64\nfn f x = if x > 0 then x - 1 else 0",
                &["- nuw nsw"],
            ),
            (
                "i64u -> i64u\nfn f x = if x != 0 then x - 1 else 0",
                &["- nuw"],
            ),
            (
                "i64u -> i64u\nfn f x = if x > 0 then x - 1 else 0",
                &["- nuw"],
            ),
            (
                "i64 -> i64\nfn f x = if 0 < x && x <= 9 then x * x else 0",
                &["* nuw nsw"],
            ),
            (
                "i64 -> i64 -> i64\nfn f x y = if x == y && y == 7 then x * 100 else 0",
                &["* nuw nsw"],
            ),
            // The else branch, a disjunction, and a condition on a mutable local prove nothing.
            ("i64 -> i64\nfn f x = if x < 10 then 0 else x + 1", &["+"]),
            ("i64 -> i64\nfn f x = (if x < 10 then 0 else x) + 1", &["+"]),
            (
                "i64 -> i64\nfn f x = if x < 0 || x > 10 then x + 1 else 0",
                &["+"],
            ),
            (
                "i64 -> i64\nfn f x =\n    let mut y = x\n    if y < 10 then y + 1 else 0",
                &["+"],
            ),
            // A bound that is itself an unknown number still bounds the local by its type.
            (
                "i64 -> i64 -> i64\nfn f x n = if x < n then x + 1 else 0",
                &["+ nsw"],
            ),
            (
                "i64 -> i64 -> i64\nfn f x n = if n > x then x + 1 else 0",
                &["+ nsw"],
            ),
            (
                "i8 -> i8\nfn f x = if x < 127 then x + 1 else 0",
                &["+ nsw"],
            ),
            ("i8 -> i8\nfn f x = if x <= 127 then x + 1 else 0", &["+"]),
            // The values of the then branch are those of the condition's operand, wherever it is used.
            (
                "i64 -> i64\nfn f x =\n    let y = if x >= 0 && x < 50 then x else 0\n    y * 2",
                &["* nuw nsw"],
            ),
        ]);
    }

    #[test]
    fn nesting_beyond_the_depth_limit_proves_nothing_and_flags_stay_sound() {
        // `((x & 1) + 1) + 1 ...`: after k additions the value is in [k, k + 1], so an i8 add is
        // provably free of signed overflow up to k = 126.
        let additions = 100;
        let sum = (0..additions).fold("(x & 1)".to_owned(), |sum, _| format!("({sum} + 1)"));
        let source = format!("def f :: i8 -> i8\nfn f x = {sum}");
        let proven = flags(&source, "f");
        assert_eq!(proven.len(), additions);
        let free = |flags: &str| flags == "+ nuw nsw";
        assert!(proven[..20].iter().all(|flags| free(flags)), "{proven:?}");
        assert!(proven[60..].iter().all(|flags| flags == "+"), "{proven:?}");
        // Nothing is flagged that can overflow: the k-th addition (counting from 1) produces at
        // most k + 1, which exceeds 127 only after k = 126.
        assert!(proven.iter().all(|flags| flags == "+" || free(flags)));
    }

    #[test]
    fn a_function_beyond_the_node_budget_or_without_intervals_gets_no_flags() {
        let source = "def f :: i64 -> i64\nfn f x = (x & 255) + 1";
        let module = crate::analyze(source).unwrap();
        let function = function(&module, "f");
        assert_eq!(
            flags_with(&module, function, analyze(&module, function, true)),
            ["+ nuw nsw"]
        );
        assert_eq!(
            flags_with(
                &module,
                function,
                analyze_within(&module, function, 2, true)
            ),
            ["+"]
        );
        // The default mode of the emitter asks for no intervals at all.
        assert_eq!(
            flags_with(&module, function, analyze(&module, function, false)),
            ["+"]
        );
    }

    #[test]
    fn intervals_follow_the_typed_expression() {
        let source = "def f :: i64 -> i64\nfn f x =\n    let y = (x & 15) + 1\n    y * 3";
        let module = crate::analyze(source).unwrap();
        let function = function(&module, "f");
        let mut facts = analyze(&module, function, true);
        let TypedExprKind::Block { bindings, result } = &function.body.kind else {
            panic!("{:?}", function.body.kind);
        };
        let (local, value) = &bindings[0];
        assert_eq!(
            facts.interval(&module, value),
            Some(Interval::new(1, 16)),
            "{value:?}"
        );
        facts.bind(&module, local, value);
        assert_eq!(facts.interval(&module, result), Some(Interval::new(3, 48)));
        assert_eq!(
            facts.interval(&module, &function.body),
            Some(Interval::new(3, 48))
        );
    }

    #[test]
    fn indirect_for_range_and_min_clamp_prove_indices() {
        let source = "def csr :: ref [i64] -> i64 -> i64 -> i64\n\
            fn csr edges beg fin =\n    assert (beg >= 0 && fin <= edges.length)\n    let mut total = 0\n    for idx in beg ..< fin do\n        total = total + edges[idx]\n    total\n\
            def csr_closed :: ref [i64] -> i64 -> i64 -> i64\n\
            fn csr_closed edges beg fin =\n    assert (beg >= 0 && fin < edges.length)\n    let mut total = 0\n    for idx in beg ..= fin do\n        total = total + edges[idx]\n    total\n\
            def csr_step :: ref [i64] -> i64 -> i64 -> i64\n\
            fn csr_step edges beg fin =\n    assert (beg >= 0 && fin <= edges.length)\n    let mut total = 0\n    for idx in beg .. 2 ..< fin do\n        total = total + edges[idx]\n    total\n\
            def csr_min :: ref [i64] -> i64 -> i64 -> i64\n\
            fn csr_min edges beg raw =\n    assert (beg >= 0)\n    let fin = if raw < edges.length then raw else edges.length\n    let mut total = 0\n    for idx in beg ..< fin do\n        total = total + edges[idx]\n    total\n\
            def min_transitive :: ref [i64] -> i64 -> i64 -> i64\n\
            fn min_transitive data c0 n =\n    assert (n >= 0 && n <= data.length && c0 >= 0 && c0 < n)\n    let c_end = if c0 + 4 < n then c0 + 4 else n\n    let mut total = 0\n    for c in c0 + 1 ..< c_end do\n        total = total + data[c]\n    total\n\
            def csr_if :: ref [i64] -> i64 -> i64 -> i64\n\
            fn csr_if edges beg fin =\n    let mut total = 0\n    if beg >= 0 && fin <= edges.length then\n        for idx in beg ..< fin do\n            total = total + edges[idx]\n    total\n\
            def csr_u32 :: ref [i32u] -> ref [i64] -> i64 -> i64\n\
            fn csr_u32 head edges u =\n    assert (u >= 0 && u < head.length - 1)\n    let beg = head[u] as i64\n    let fin = head[u + 1] as i64\n    assert (fin <= edges.length)\n    let mut total = 0\n    for idx in beg ..< fin do\n        total = total + edges[idx]\n    total\n\
            def neg_start :: ref [i64] -> i64 -> i64 -> i64\n\
            fn neg_start edges beg fin =\n    assert (fin <= edges.length)\n    let mut total = 0\n    for idx in beg ..< fin do\n        total = total + edges[idx]\n    total\n\
            def closed_off_by_one :: ref [i64] -> i64 -> i64 -> i64\n\
            fn closed_off_by_one edges beg fin =\n    assert (beg >= 0 && fin <= edges.length)\n    let mut total = 0\n    for idx in beg ..= fin do\n        total = total + edges[idx]\n    total\n\
            def wrap_c0_plus_1 :: ref [i64] -> i64 -> i64 -> i64\n\
            fn wrap_c0_plus_1 data c0 n =\n    assert (c0 >= 0 && n <= data.length)\n    let c_end = if c0 + 4 < n then c0 + 4 else n\n    let mut total = 0\n    for c in c0 + 1 ..< c_end do\n        total = total + data[c]\n    total\n\
            def max_not_min :: ref [i64] -> i64 -> i64 -> i64 -> i64\n\
            fn max_not_min data beg raw n =\n    assert (beg >= 0 && n <= data.length)\n    let c_end = if raw < n then n else raw\n    let mut total = 0\n    for c in beg ..< c_end do\n        total = total + data[c]\n    total\n\
            def var_step :: ref [i64] -> i64 -> i64 -> i64 -> i64\n\
            fn var_step edges beg fin step =\n    assert (beg >= 0 && fin <= edges.length)\n    let mut total = 0\n    for idx in beg .. step ..< fin do\n        total = total + edges[idx]\n    total\n\
            def other_array :: ref [i64] -> ref [i64] -> i64 -> i64 -> i64\n\
            fn other_array a b beg fin =\n    assert (beg >= 0 && fin <= a.length)\n    let mut total = 0\n    for idx in beg ..< fin do\n        total = total + b[idx]\n    total";
        expect_verdicts(
            source,
            &[
                ("csr", &[true]),
                ("csr_closed", &[true]),
                ("csr_step", &[true]),
                ("csr_min", &[true]),
                ("min_transitive", &[true]),
                ("csr_if", &[true]),
                // PR15 proves `head[u]` and `head[u + 1]` from `u < head.length - 1`, and PR33 proves `edges[idx]`.
                ("csr_u32", &[true, true, true]),
                ("neg_start", &[false]),
                ("closed_off_by_one", &[false]),
                // Without `c0 < n`, `c0 = i64::MAX` wraps `c0 + 1` to `i64::MIN` and `c0 + 4` to negative `< n`.
                ("wrap_c0_plus_1", &[false]),
                ("max_not_min", &[false]),
                ("var_step", &[false]),
                ("other_array", &[false]),
            ],
        );
    }

    #[test]
    fn monotone_shrinking_and_inductive_loops_prove_indices() {
        let source = "def sift_up :: ref mut [i64u..] -> own i64 -> own i64u -> unit\n\
            fn sift_up data start_i v =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    while i > 0 do\n        let p = (i - 1) >>> 2\n        let pv = data[p]\n        if pv <= v then break\n        data[i] = pv\n        i = p\n    data[i] = v\n\
            def sift_up_div :: ref mut [i64..] -> own i64 -> own i64 -> unit\n\
            fn sift_up_div data start_i v =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    while i > 0 do\n        let p = (i - 1) / 4\n        let pv = data[p]\n        if pv <= v then break\n        data[i] = pv\n        i = p\n    data[i] = v\n\
            def sift_up_nonzero :: ref mut [i64..] -> own i64 -> own i64 -> unit\n\
            fn sift_up_nonzero data start_i v =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    while i != 0 do\n        let p = (i - 1) >>> 1\n        let pv = data[p]\n        if pv <= v then break\n        data[i] = pv\n        i = p\n    data[i] = v\n\
            def shrink_shift :: ref [i64] -> i64 -> i64\n\
            fn shrink_shift data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        total = total + data[i]\n        i = i >>> 1\n    total + data[i]\n\
            def shrink_div :: ref [i64] -> i64 -> i64\n\
            fn shrink_div data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        total = total + data[i]\n        i = i / 2\n    total + data[i]\n\
            def sift_down :: ref mut [i64..] -> own i64 -> own i64 -> unit\n\
            fn sift_down data n start_i =\n    assert (n >= 0 && n <= data.length)\n    assert (start_i >= 0 && start_i < n)\n    let mut i = start_i\n    let mut going = true\n    while going do\n        let c0 = (i <<< 2) + 1\n        if c0 >= 0 && c0 < n then\n            let c_end = if c0 + 4 < n then c0 + 4 else n\n            let mut best = c0\n            for c in c0 + 1 ..< c_end do\n                if data[c] < data[best] then best = c\n            if data[best] < data[i] then\n                let tmp = data[i]\n                data[i] = data[best]\n                data[best] = tmp\n                i = best\n            else\n                going = false\n        else\n            going = false\n\
            def assert_after_mut :: ref [i64] -> i64 -> i64\n\
            fn assert_after_mut data start_i =\n    let mut i = start_i\n    assert (i >= 0 && i < data.length)\n    let mut total = 0\n    while i > 0 do\n        let p = (i - 1) >>> 2\n        total = total + data[p] + data[i]\n        i = p\n    total + data[i]\n\
            def while_ge_zero :: ref [i64] -> i64 -> i64\n\
            fn while_ge_zero data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i >= 0 do\n        let p = (i - 1) >>> 2\n        total = total + data[p]\n        i = p\n    total\n\
            def upward_mix :: ref mut [i64..] -> own i64 -> own i64 -> unit\n\
            fn upward_mix data start_i v =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    while i > 0 do\n        let p = (i - 1) >>> 2\n        let pv = data[p]\n        data[i] = pv\n        if pv == 0 then i = i + 1 else i = p\n    data[i] = v\n\
            def refutation_chain :: ref [i64] -> i64 -> i64\n\
            fn refutation_chain data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut a = start_i\n    let mut b = a\n    let mut total = 0\n    while a > 0 do\n        a = b\n        b = b + 1\n        total = total + data[a]\n    total\n\
            def stale_floor :: ref [i64] -> i64 -> i64\n\
            fn stale_floor data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        i = (i - 1) >>> 2\n        let q = (i - 1) >>> 2\n        total = total + data[q]\n    total\n\
            def temporal_def_alias :: ref [i64] -> i64 -> i64 -> i64\n\
            fn temporal_def_alias data start_i other =\n    assert (start_i >= 0 && start_i < data.length && other >= 0 && other < data.length)\n    let mut i = start_i\n    let q = (i - 1) >>> 2\n    i = other\n    if i > 0 then data[q] else 0\n\
            def temporal_mask_alias :: ref [i64] -> i64 -> i64\n\
            fn temporal_mask_alias data bits =\n    let mut x = -1\n    let m = x\n    x = 0\n    if x >= 0 && x < data.length then data[bits & m] else 0\n\
            def div_unknown :: ref [i64] -> i64 -> i64 -> i64\n\
            fn div_unknown data start_i d =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        total = total + data[i]\n        i = i / d\n    total\n\
            def div_negative :: ref [i64] -> i64 -> i64\n\
            fn div_negative data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        total = total + data[i]\n        i = i / (-2)\n    total\n\
            def signed_shift_neg :: ref [i64] -> i64 -> i64\n\
            fn signed_shift_neg data raw =\n    assert (raw < data.length)\n    let p = raw >>> 2\n    data[p]\n\
            def nested_loop_floor :: ref [i64] -> i64 -> i64\n\
            fn nested_loop_floor data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        for k in 0 ..< 2 do\n            let p = (i - 1) >>> 2\n            total = total + data[p] + k\n            i = p\n    total\n\
            def branch_kills_floor :: ref [i64] -> i64 -> bool -> i64\n\
            fn branch_kills_floor data start_i flag =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        if flag then i = (i - 1) >>> 2 else ()\n        let q = (i - 1) >>> 2\n        total = total + data[q]\n    total\n\
            def bump :: ref mut i64 -> unit\n\
            fn bump p = { deref p = deref p + 1; }\n\
            def lent_mut :: ref [i64] -> i64 -> i64\n\
            fn lent_mut data start_i =\n    assert (start_i >= 0 && start_i < data.length)\n    let mut i = start_i\n    let mut total = 0\n    while i > 0 do\n        bump (ref mut i)\n        total = total + data[i]\n        i = (i - 1) >>> 2\n    total";
        expect_verdicts(
            source,
            &[
                ("sift_up", &[true, true, true]),
                ("sift_up_div", &[true, true, true]),
                ("sift_up_nonzero", &[true, true, true]),
                ("shrink_shift", &[true, true]),
                ("shrink_div", &[true, true]),
                (
                    "sift_down",
                    &[true, true, true, true, true, true, true, true],
                ),
                ("assert_after_mut", &[true, true, true]),
                ("while_ge_zero", &[false]),
                ("upward_mix", &[false, false, false]),
                ("refutation_chain", &[false]),
                ("stale_floor", &[false]),
                ("temporal_def_alias", &[false]),
                ("temporal_mask_alias", &[false]),
                ("div_unknown", &[false]),
                ("div_negative", &[false]),
                ("signed_shift_neg", &[false]),
                ("nested_loop_floor", &[false]),
                ("branch_kills_floor", &[false]),
                ("lent_mut", &[false]),
            ],
        );
    }

    #[test]
    fn prefix_and_suffix_slices_are_proven_when_bounded() {
        let source = "\
@no_trap
def bounded :: ref [ubyte] -> own i64 -> i64
fn bounded xs n =
    let a = if n >= 0 && n <= xs.length then (ref xs[0 ..< n]).length + (ref xs[n ..]).length else 0
    let b = if n >= 0 && n < xs.length then (ref xs[0 ..< n]).length + (ref xs[n + 1 ..]).length else 0
    let c = (ref xs[0 ..< 0]).length
    a + b + c";
        crate::analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        for bad in [
            "@no_trap\ndef f :: ref [ubyte] -> own i64 -> i64\nfn f xs n = if n >= 0 && n <= xs.length then (ref xs[n + 1 ..]).length else 0",
            "@no_trap\ndef f :: ref [ubyte] -> own i64 -> i64\nfn f xs n = if n <= xs.length then (ref xs[0 ..< n]).length else 0",
            "@no_trap\ndef f :: ref [ubyte] -> i64\nfn f xs = (ref xs[^1 ..]).length",
            "@no_trap\ndef f :: ref [ubyte] -> i64\nfn f xs = (ref xs[1 ..]).length",
        ] {
            let err =
                crate::analyze_with_edition(bad, crate::syntax::Edition::LATEST).expect_err(bad);
            assert_eq!(err.code, "E1031", "{bad}\n{}", err.message);
        }
    }

    #[test]
    fn dynamic_scaled_masks_else_branches_and_string_vec_indices_are_proven() {
        let source = "\
def dfa_ok :: ref [i16u] -> i64 -> i64 -> ubyte -> i64
fn dfa_ok tab state_mask s b =
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64

def dfa_quotient :: ref [i16u] -> i64 -> ubyte -> i64
fn dfa_quotient tab s b =
    assert (tab.length >= 128)
    let state_mask = (tab.length >>> 7) - 1
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64

def dfa_short :: ref [i16u] -> i64 -> i64 -> ubyte -> i64
fn dfa_short tab state_mask s b =
    assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128 - 1)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64

def dfa_unbounded_wrap :: ref [i16u] -> i64 -> i64 -> ubyte -> i64
fn dfa_unbounded_wrap tab state_mask s b =
    assert (state_mask >= 0 && tab.length >= (state_mask + 1) * 128)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64

def dfa_neg_mask :: ref [i16u] -> i64 -> i64 -> ubyte -> i64
fn dfa_neg_mask tab state_mask s b =
    assert (state_mask >= -1 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128)
    tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)] as i64

def else_str :: ref string -> i64 -> i16u
fn else_str s i = if i < 0 || i >= s.length then 0i16u else s[i]

def else_u8 :: ref utf8string -> i64 -> ubyte
fn else_u8 s i = if i < 0 || i >= Utf8String.len s then 0ubyte else s[i]

def else_vec :: ref Vec<i64> -> i64 -> i64
fn else_vec v i = if i < 0 || i >= Vec.len v then -1 else v[i]

def else_bad_and :: ref string -> i64 -> i16u
fn else_bad_and s i = if i < 0 && i >= s.length then 0i16u else s[i]

def else_mut_cond :: ref string -> i64 -> i16u
fn else_mut_cond s start =
    let mut pos = start
    if pos < 0 || pos >= s.length || { pos = pos + 100; false } then 0i16u else s[pos]

def vec_loop :: ref Vec<i64> -> i64
fn vec_loop v =
    let mut total = 0
    for i in 0 ..< Vec.len v do
        total = total + v[i]
    total

def vec_truncated :: i64 -> i64
fn vec_truncated n =
    let mut v = Vec.of_array [10, 20, 30]
    let mut total = 0
    for i in 0 ..< Vec.len (ref v) do
        v = Vec.truncate n v
        total = total + v[i]
    total

def vec_clear_mut :: ref mut Vec<i64> -> i64 -> i64
fn vec_clear_mut v i =
    if i >= 0 && i < Vec.len v then
        Vec.clear_mut v
        v[i]
    else 0";
        expect_verdicts(
            source,
            &[
                ("dfa_ok", &[true]),
                ("dfa_quotient", &[true]),
                ("dfa_short", &[false]),
                ("dfa_unbounded_wrap", &[false]),
                ("dfa_neg_mask", &[false]),
                ("else_str", &[true]),
                ("else_u8", &[true]),
                ("else_vec", &[true]),
                ("else_bad_and", &[false]),
                ("else_mut_cond", &[false]),
                ("vec_loop", &[true]),
                ("vec_truncated", &[false]),
                ("vec_clear_mut", &[false]),
            ],
        );
    }

    #[test]
    fn monobound_binary_search_proves_mid_and_rejects_unsafe_mutations() {
        let source = "\
def locate_style :: ref [i64] -> i64 -> i64
fn locate_style slice key =
    let size = slice.length
    if size == 0 then -1
    else
        let mut base = 0
        let mut rem = size
        while rem > 1 do
            let half = rem >>> 1
            let mid = base + half
            if !(key < slice[mid]) then base = mid
            rem = rem - half
        if slice[base] < key then -1 - (base + 1)
        elif base == 0 && key < slice[0] then -1
        else base

def div_two_and_select :: ref [i64] -> i64 -> i64
fn div_two_and_select slice key =
    if slice.length != 0 then
        let mut base = 0
        let mut rem = slice.length
        while rem >= 2 do
            let half = rem / 2
            let mid = half + base
            base = if slice[mid] <= key then mid else base
            rem = rem - half
        slice[base]
    else 0

def vec_monobound :: ref Vec<i64> -> i64 -> i64
fn vec_monobound v key =
    let size = Vec.len v
    if size > 0 then
        let mut base = 0
        let mut rem = size
        while rem > 1 do
            let half = rem >>> 1
            let mid = base + half
            if v[mid] <= key then base = mid
            rem = rem - half
        v[base]
    else 0

def unguarded_empty :: ref [i64] -> i64 -> i64
fn unguarded_empty slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem - half
    slice[base]

def mutated_after_loop :: ref [i64] -> i64 -> i64
fn mutated_after_loop slice key =
    if slice.length > 0 then
        let mut base = 0
        let mut rem = slice.length
        while rem > 1 do
            let half = rem >>> 1
            let mid = base + half
            if slice[mid] <= key then base = mid
            rem = rem - half
        let ok = slice[base]
        base = base + 1
        ok + slice[base]
    else 0

def bad_base_start :: ref [i64] -> i64 -> i64
fn bad_base_start slice key =
    if slice.length > 1 then
        let mut base = 1
        let mut rem = slice.length
        while rem > 1 do
            let half = rem >>> 1
            let mid = base + half
            if slice[mid] <= key then base = mid
            rem = rem - half
        slice[base]
    else 0

def bad_rem_start :: ref [i64] -> i64 -> i64
fn bad_rem_start slice key =
    let mut base = 0
    let mut rem = slice.length + 1
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem - half
    0

def bad_cond_gt_zero :: ref [i64] -> i64 -> i64
fn bad_cond_gt_zero slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 0 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem - half
    0

def bad_shift_zero :: ref [i64] -> i64 -> i64
fn bad_shift_zero slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 0
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem - half
    0

def bad_base_plus_one :: ref [i64] -> i64 -> i64
fn bad_base_plus_one slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid + 1
        rem = rem - half
    0

def bad_base_else :: ref [i64] -> i64 -> i64
fn bad_base_else slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid else base = base + 1
        rem = rem - half
    0

def bad_base_before_mid :: ref [i64] -> i64 -> i64
fn bad_base_before_mid slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        base = base + half
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem - half
    0

def bad_rem_twice :: ref [i64] -> i64 -> i64
fn bad_rem_twice slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then base = mid
        rem = rem + 1
        rem = rem - half
    0

def bad_continue_skips_rem :: ref [i64] -> i64 -> i64
fn bad_continue_skips_rem slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if slice[mid] <= key then
            base = mid
            continue
        rem = rem - half
    0

def touch :: ref mut i64 -> unit
fn touch p = { deref p = deref p + 1; }

def bad_lent_base :: ref [i64] -> i64 -> i64
fn bad_lent_base slice key =
    let mut base = 0
    let mut rem = slice.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        touch (ref mut base)
        if slice[mid] <= key then base = mid
        rem = rem - half
    0

def bad_mutated_vec :: ref mut Vec<i64> -> i64 -> i64
fn bad_mutated_vec v key =
    let mut base = 0
    let mut rem = Vec.len v
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        Vec.clear_mut v
        if v[mid] <= key then base = mid
        rem = rem - half
    0

def bad_other_slice :: ref [i64] -> ref [i64] -> i64 -> i64
fn bad_other_slice a b key =
    let mut base = 0
    let mut rem = a.length
    while rem > 1 do
        let half = rem >>> 1
        let mid = base + half
        if b[mid] <= key then base = mid
        rem = rem - half
    0";
        expect_verdicts(
            source,
            &[
                ("locate_style", &[true, true, true]),
                ("div_two_and_select", &[true, true]),
                ("vec_monobound", &[true, true]),
                ("unguarded_empty", &[true, false]),
                ("mutated_after_loop", &[true, true, false]),
                ("bad_base_start", &[false, false]),
                ("bad_rem_start", &[false]),
                ("bad_cond_gt_zero", &[false]),
                ("bad_shift_zero", &[false]),
                ("bad_base_plus_one", &[false]),
                ("bad_base_else", &[false]),
                ("bad_base_before_mid", &[false]),
                ("bad_rem_twice", &[false]),
                ("bad_continue_skips_rem", &[false]),
                ("bad_lent_base", &[false]),
                ("bad_mutated_vec", &[false]),
                ("bad_other_slice", &[false]),
            ],
        );
    }

    #[test]
    fn pr72_entry_facts_prove_all_four_kinds_and_respect_mutability() {
        let source = "def by_interval :: i64 -> i64\n\
            fn by_interval x =\n    let a = [10, 20, 30]\n    a[x]\n\
            def by_in_bounds :: ref [i64] -> i64 -> i64\n\
            fn by_in_bounds xs i = xs[i]\n\
            def by_upper :: ref [i64] -> i64 -> i64\n\
            fn by_upper xs i =\n    let mut total = 0\n    for j in 0 ..< i do\n        total = total + xs[j]\n    total\n\
            def by_min_len :: ref [i64] -> i64 -> i64\n\
            fn by_min_len xs h = xs[h & 3]\n\
            def mutated_index :: ref [i64] -> i64 -> i64\n\
            fn mutated_index xs mut i =\n    i = i + 1\n    xs[i]\n\
            def shrink :: ref mut [i64] -> unit\n\
            fn shrink _a = ()\n\
            def lent_array :: ref mut [i64] -> i64 -> i64\n\
            fn lent_array xs i =\n    shrink xs\n    xs[i]";
        let module = crate::analyze_with_edition(source, crate::syntax::Edition::E2028)
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

        let check = |name: &str, entry: EntryFacts, expected_empty: bool, expected: &[bool]| {
            let f = function(&module, name);
            let mut facts = analyze_with_entry(&module, f, true, None, Some(&entry));
            assert_eq!(facts.applied_entry().is_empty(), expected_empty, "{name}");
            let mut verdicts = Vec::new();
            walk(&module, &mut facts, &f.body, &mut verdicts);
            assert_eq!(verdicts, expected, "{name}");
        };

        let mut interval_entry = EntryFacts::default();
        interval_entry.intervals.insert(0, Interval::new(0, 2));
        check("by_interval", interval_entry, false, &[true]);

        let mut in_bounds_entry = EntryFacts::default();
        in_bounds_entry.in_bounds.insert((1, 0));
        check("by_in_bounds", in_bounds_entry, false, &[true]);

        let mut upper_entry = EntryFacts::default();
        upper_entry.upper_bounds.insert((1, 0));
        check("by_upper", upper_entry, false, &[true]);

        let mut min_len_entry = EntryFacts::default();
        min_len_entry.min_lengths.insert(0, 4);
        check("by_min_len", min_len_entry, false, &[true]);

        let mut mut_idx_entry = EntryFacts::default();
        mut_idx_entry.in_bounds.insert((1, 0));
        check("mutated_index", mut_idx_entry, true, &[false]);

        let mut lent_entry = EntryFacts::default();
        lent_entry.in_bounds.insert((1, 0));
        check("lent_array", lent_entry, true, &[false]);
    }

    #[test]
    fn pr72_lambda_bodies_get_capture_facts_with_entry_table() {
        let source = "def with_closure :: ref [i64] -> i64\n\
            fn with_closure values =\n    let mut total = 0\n    for i in 0 .. values.length - 1 do\n        let read = \\unused -> values[i]\n        total = total + read 0\n    total";
        let module = crate::analyze(source).unwrap();
        let table = entry_table(&module);
        assert!(table.len() >= 1, "expected entry facts for lifted lambda");
        let mut checked = 0;
        for (id, func) in module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.module == "$lambda")
        {
            let mut facts = analyze_with_entry(&module, func, true, None, table.get(id));
            let mut verdicts = Vec::new();
            walk(&module, &mut facts, &func.body, &mut verdicts);
            if !verdicts.is_empty() {
                assert_eq!(verdicts, [true], "{}: {verdicts:?}", func.name);
                checked += verdicts.len();
            }
        }
        assert_eq!(checked, 1, "the closure body indexes once");
    }

    #[test]
    fn pr72_when_guard_proves_arm_body_only() {
        let source = "def guarded :: ref [i64] -> i64 -> i64\n\
            fn guarded xs i =\n    match i with\n    | k when k >= 0 && k < xs.length -> xs[k]\n    | k -> xs[k]\n\
            def multi :: ref [i64] -> i64 -> i64\n\
            fn multi xs i =\n    match i with\n    | k when k >= 0 && k < xs.length -> xs[k]\n    | k when k >= 0 -> xs[k]\n    | _ -> 0";
        let module = crate::analyze(source).unwrap();
        for (name, expected) in [("guarded", &[true, false][..]), ("multi", &[true, false])] {
            let f = function(&module, name);
            let mut facts = analyze(&module, f, true);
            let mut verdicts = Vec::new();
            walk(&module, &mut facts, &f.body, &mut verdicts);
            assert_eq!(verdicts, expected, "{name}");
        }
    }
}
