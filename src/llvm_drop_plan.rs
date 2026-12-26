//! The drop plan of a body (PR62): which drops and which zero stores the emitter may leave out.
//!
//! The emitter moves a value out of a slot by loading it and zeroing the slot, and it leaves a
//! scope by dropping every slot of the scope, so that the drop of a moved value frees null. That
//! is always right, and it is all that a local needs whose state depends on the path. Most locals
//! are either live or moved whichever path led to an exit. The plan finds those before the body is
//! written, in one pass over the final typed body, after every rewrite of it (D1).
//!
//! # What the plan says
//!
//! An [`Exit`] is a place where locals drop. At each exit that the body reaches, a local is live,
//! moved (as a whole, or in some of its fields), or in doubt, when only some paths moved it.
//! A local is **static** ([`DropPlan::is_static`]) when no exit leaves it in doubt. Every other
//! local is **dynamic** and keeps the lowering above. Dynamic are also a type with a live flag in
//! its storage (a user `Drop`, B07), a local that a union payload or an element moves out of, a
//! local whose state at the start of a loop body is not the one at its end, and a binding of a step
//! of a pattern. The rest of the emitter may make a static local dynamic while it writes the body
//! ([`FunctionEmitter::make_dynamic`]): storage in the frame, fields that a caller lent.
//!
//! - [`DropPlan::moved_at`]: whether a local has moved as a whole, on every path to an exit.
//! - [`DropPlan::dead_after`]: whether a read moves a whole static local whose storage nothing
//!   reads or writes afterwards. Such a read may hand its slot over instead of copying it: no drop,
//!   no assignment and no later round of a loop touches the slot before the local is bound again.
//!   The answer is about the plan as it stands, so ask [`DropPlan::is_static`] again after anything
//!   that may have made the local dynamic. A read that the emitter does not turn into a move (a
//!   callee that borrows a capture instead) hands nothing over.
//!
//! # How the emitter uses it
//!
//! The plan and the emitter have to agree on which reads move and on where each path leads. The
//! emitter checks the first against what it has written:
//!
//! - A move zeroes the slot as before, and [`FunctionEmitter::note_moved`] notes the lines that do.
//! - A drop asks [`FunctionEmitter::moved_parts`] what the plan proves moved at this exit. The plan
//!   names the moves that may have done it; if the emitter has not written each of them as a move, or
//!   has written one that the plan puts after this exit, the local becomes dynamic and drops in full.
//! - When the body is written, [`FunctionEmitter::remove_dead_stores`] takes out the zeroes of the
//!   locals that are still static: every drop of them was decided without reading the slot.
//!
//! So a move that the plan does not model costs the old lowering, not correctness. To teach it a new
//! way to move a local, let [`Planner`] `take` the place where `read` leaves it now, by the predicate
//! that the emitter asks too, and write the move with `read_place`, which tells `note_moved`.
//! `Planner::callee` does so for a call that consumes a function value (PR65).
//!
//! The emitter does not check the second: [`Planner`] has to send every jump where the emitter sends
//! it. If it calls a local live at an exit that a path reaches after a move, the value is freed
//! twice, because the zero store of the move is gone; if it calls a live one moved, the value leaks.
//! `TSUZURI_DROP_PLAN=audit` finds both on the paths that a program takes. It writes the full
//! lowering, notes at run time which moves of a static local the body has come to, and traps at a
//! drop that `static` would leave out if the storage still owns something, and at one that `static`
//! would keep if another move than those of the plan has emptied the storage.
//!
//! # Handing a slot over
//!
//! A read with `dead_after` may give its slot to the local that takes the value (PR63,
//! `llvm_forward.rs`), in `static` mode only, because the audit expects a moved slot to be zero. The
//! emitter still calls `note_moved`, with no lines, so the giver has no lowering to fall back on:
//!
//! - Every exit asks the plan except an exception (`exit` is `None`), so no slot is handed over
//!   inside a `try` (`try_targets`), as none goes into `moved_slots` there.
//! - Both locals have the slot in their scopes, where each entry names its local ([`Owned`]): an exit
//!   on a path without the read still drops the giver.
//! - Where a giver becomes dynamic after all, its drop would take what is no longer its own.
//!   [`FunctionEmitter::make_dynamic`] then has the body written again without handing anything over.

use std::ops::Range;
use std::rc::Rc;

use super::last_use::{self, LastUses, SpanKey, key};
use super::*;
use crate::check::{PatternAlternative, PatternStep, TypeContext, TypedMatch, TypedMatchArm};

/// The environment variable that chooses the mode of the compiler's commands and test suites.
pub const ENVIRONMENT_VARIABLE: &str = "TSUZURI_DROP_PLAN";

/// What the emitter writes where the plan shows that the value of a local has moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPlanMode {
    /// The zero store of the move and the drop, as if there were no plan.
    Off,
    /// Neither.
    Static,
    /// Both, and a trap (`TrapKind::Assert`) where `Static` would lose a value or drop it twice. A
    /// test mode: a suite that passes shows that the plan is right on the paths that its inputs take.
    Audit,
}

impl DropPlanMode {
    /// The mode when nothing chooses one.
    pub const DEFAULT: Self = Self::Static;

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Static => "static",
            Self::Audit => "audit",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Off, Self::Static, Self::Audit]
            .into_iter()
            .find(|mode| mode.name() == text)
    }

    /// The mode that `TSUZURI_DROP_PLAN` names; the default when it is unset or empty. Any other
    /// value is an error: a mode that was asked for and does not exist must not fall back silently.
    pub fn from_environment() -> Result<Self, Diagnostic> {
        let invalid = |value: &str| {
            Diagnostic::of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!("{ENVIRONMENT_VARIABLE} must be off, static or audit, not '{value}'"),
                Span::default(),
            )
        };
        match std::env::var(ENVIRONMENT_VARIABLE) {
            Ok(value) if value.is_empty() => Ok(Self::DEFAULT),
            Ok(value) => Self::parse(&value).ok_or_else(|| invalid(&value)),
            Err(std::env::VarError::NotPresent) => Ok(Self::DEFAULT),
            Err(std::env::VarError::NotUnicode(value)) => Err(invalid(&value.to_string_lossy())),
        }
    }
}

impl Default for DropPlanMode {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Whether taking the value of the place `expression` copies it: a Copy value copies, except at the
/// only use of an owned local. The emitter and the plan both ask here what a read does.
pub(super) fn copies_on_take(
    expression: &TypedExpr,
    types: &TypeContext<'_>,
    single_use: &BTreeSet<usize>,
    last_uses: &LastUses,
    borrowed: &BTreeSet<usize>,
) -> bool {
    expression.ty.is_copy(types)
        && !call_specialization::field_root(expression).is_some_and(|(id, root)| {
            (single_use.contains(&id) || last_uses.moves_read(expression))
                && !borrowed.contains(&id)
                && (matches!(expression.kind, TypedExprKind::Local(_)) || root.is_copy(types))
        })
}

/// A place where locals drop. A position names the expression whose code has the drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Exit {
    /// The end of the scope that binds the local: a block, an arm, or a `match` for its subject.
    Scope(usize),
    /// `return`, `break` or `continue`.
    Jump(SpanKey),
    /// The value of a tail position: before the `ret`, the jump back of a self tail call, or a
    /// guaranteed tail call.
    Tail(SpanKey),
    /// An assignment or a record update, which drops what it writes over.
    Overwrite(SpanKey),
}

/// Record fields, tuple elements and union payloads, from a local inwards; empty for the local itself.
type Path = Vec<usize>;

/// The step of a [`Path`] into the payload of a union is this plus the number of its case.
pub(super) const PAYLOAD: usize = usize::MAX / 2;

/// The parts of a local that have moved, none inside another, each with the moves that may have
/// done it (`Move::bit`).
type Moved = BTreeMap<Path, u64>;

/// One read that moves a value out of the storage of a local.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Move {
    /// The local that owns the storage, which the read may name through a pattern binding.
    root: usize,
    path: Path,
    /// This move in the sets of moves of `root`.
    bit: u64,
    /// The place of the move among the moves and exits in the order of evaluation.
    order: u32,
    /// Whether any control-flow path reaches this move.
    reached: bool,
    dead_after: bool,
}

/// The state of the locals at an exit.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Leave {
    order: u32,
    /// Whether any path leads here. The emitter also writes code after a jump.
    reached: bool,
    /// The locals that are not live as a whole. No state is in doubt: such a local is dynamic.
    moved: BTreeMap<usize, Moved>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DropPlan {
    statics: BTreeSet<usize>,
    /// The local whose storage the subject or a binding of a `match` names.
    owners: BTreeMap<usize, usize>,
    /// The moves that a binding of a `match` makes when it takes its value out of the subject. The
    /// positions of generated bindings are no keys: the read in the arm may have the same one.
    bindings: BTreeMap<usize, Move>,
    /// Every other move, by the position of the read and the local that it names.
    moves: BTreeMap<(SpanKey, usize), Move>,
    exits: BTreeMap<Exit, Leave>,
    /// The locals that nothing is assigned to or borrows to change.
    fixed: BTreeSet<usize>,
    /// The moves of a part of a local that a record update fills again.
    refilled: BTreeMap<usize, u64>,
    /// For the binding of each local that keeps its slot, the locals that have moved as a whole when
    /// it has its value, each with the moves that may have done it.
    vacated: BTreeMap<usize, BTreeMap<usize, u64>>,
}

impl DropPlan {
    /// The plan of `function`, whose reads copy or move by `single_use` and `last_uses` and which
    /// does not own the locals of `borrowed`.
    pub(super) fn analyze(
        function: &CheckedFunction,
        module: &CheckedModule,
        single_use: &BTreeSet<usize>,
        last_uses: &LastUses,
        borrowed: &BTreeSet<usize>,
    ) -> Self {
        Self::with_budget(
            function,
            module,
            single_use,
            last_uses,
            borrowed,
            last_use::BUDGET,
        )
    }

    fn with_budget(
        function: &CheckedFunction,
        module: &CheckedModule,
        single_use: &BTreeSet<usize>,
        last_uses: &LastUses,
        borrowed: &BTreeSet<usize>,
        budget: usize,
    ) -> Self {
        let mut planner = Planner::new(module, single_use, last_uses, borrowed, budget);
        for parameter in &function.parameters {
            planner.own(parameter);
        }
        planner.tail(&function.body);
        planner.finish()
    }

    /// Whether every exit leaves the local moved or live whatever the path, so that it needs no zero
    /// store and no drop where it has moved.
    pub(super) fn is_static(&self, local: usize) -> bool {
        self.statics.contains(&local)
    }

    /// Whether the whole value of the static `local` has moved on every path to `exit`.
    #[cfg_attr(not(test), allow(dead_code))] // PR63 asks where a forwarded slot stops being the source's.
    pub(super) fn moved_at(&self, exit: Exit, local: usize) -> bool {
        self.is_static(local)
            && self.exits.get(&exit).is_some_and(|leave| {
                leave
                    .moved
                    .get(&local)
                    .is_some_and(|moved| moved.contains_key(&Path::new()))
            })
    }

    /// Whether `read` moves a whole static local and nothing reads or writes its storage after
    /// that, until the local is bound again.
    pub(super) fn dead_after(&self, read: &TypedExpr) -> bool {
        named(read)
            .and_then(|local| self.moves.get(&(key(read.span), local)))
            .is_some_and(|moved| moved.dead_after && self.is_static(moved.root))
    }

    /// The static local that `binding`, a binding of a `match`, moves its value out of, and the part
    /// that it takes, if nothing writes there after that.
    pub(super) fn part_taken(&self, binding: usize) -> Option<(usize, &[usize])> {
        self.part_left(self.bindings.get(&binding)?)
    }

    /// The part that `step` leaves in the storage of its local for whoever has the value next.
    fn part_left<'s>(&self, step: &'s Move) -> Option<(usize, &'s [usize])> {
        let refilled = self.refilled.get(&step.root).copied().unwrap_or(0);
        (self.is_static(step.root) && self.fixed.contains(&step.root) && refilled & step.bit == 0)
            .then_some((step.root, step.path.as_slice()))
    }

    /// The moves that may have emptied the static `local`, if it has moved as a whole on every path to
    /// the binding of `taker`, and nothing can read or write its storage after that. Moves of parts do
    /// not count, even where they have emptied everything that owns something: a Copy field is still
    /// there to be read, and the new value would write over it. After the move of the whole value
    /// nothing can read the local (E1012), unless it is assigned a new value, which a `fixed` local is
    /// not.
    pub(super) fn moved_before(&self, local: usize, taker: usize) -> Option<u64> {
        let moves = *self.vacated.get(&taker)?.get(&local)?;
        let steps = self.moves.values().chain(self.bindings.values());
        let whole = steps
            .filter(|step| step.root == local && step.bit & moves != 0)
            .all(|step| step.path.is_empty());
        (self.is_static(local) && self.fixed.contains(&local) && moves != 0 && whole)
            .then_some(moves)
    }

    /// The static local out of which `read` moves a field, and the way to the field, if nothing writes
    /// there after that.
    pub(super) fn field_taken(&self, read: &TypedExpr) -> Option<(usize, &[usize])> {
        let step = self.moves.get(&(key(read.span), named(read)?))?;
        (matches!(read.kind, TypedExprKind::Field(..))
            && self.part(read).is_some_and(|(root, _)| root == step.root))
        .then(|| self.part_left(step))
        .flatten()
    }

    /// Where the place `expression` is in the storage of a static local.
    fn part(&self, expression: &TypedExpr) -> Option<(usize, Path)> {
        match &expression.kind {
            TypedExprKind::Local(id) => self.is_static(*id).then(|| (*id, Path::new())),
            TypedExprKind::Field(value, index) => {
                let (root, mut path) = self.part(value)?;
                path.push(*index);
                Some((root, path))
            }
            _ => None,
        }
    }
}

/// The local that the place `expression` names, through any projection but a reference.
fn named(mut expression: &TypedExpr) -> Option<usize> {
    loop {
        match &expression.kind {
            TypedExprKind::Local(id) => return Some(*id),
            TypedExprKind::Field(value, _)
            | TypedExprKind::Index(value, _)
            | TypedExprKind::ListTail(value, _)
            | TypedExprKind::UnionPayload { value, .. } => expression = value,
            _ => return None,
        }
    }
}

/// The types of the fields that a drop of `ty` drops one by one; `None` for any other type.
fn parts(ty: &Type, module: &CheckedModule) -> Option<Vec<Type>> {
    let types = module.types();
    match ty {
        Type::Tuple(elements) => Some(elements.clone()),
        Type::Record(id, arguments)
            if module.records[*id].packed.is_none()
                && !ty.has_user_drop(&types)
                && ty.objc_weak_target(&types).is_none()
                && !ty.is_objc_block(&types) =>
        {
            Some(types.record_fields(*id, arguments))
        }
        _ => None,
    }
}

/// Whether the storage of a value of type `ty` has a live flag (B07): in the value itself or in what
/// it stores in place, not behind a pointer.
fn stores_live_flag(ty: &Type, module: &CheckedModule) -> bool {
    let types = module.types();
    if !ty.holds_user_drop(&types) {
        return false;
    }
    ty.has_user_drop(&types)
        || match ty {
            Type::Tuple(elements) => elements.iter().any(|ty| stores_live_flag(ty, module)),
            Type::FixedArray(element, _) => stores_live_flag(element, module),
            Type::Record(id, arguments) => types
                .record_fields(*id, arguments)
                .iter()
                .any(|ty| stores_live_flag(ty, module)),
            Type::Union(id, arguments) => {
                !types.recursive(ty)
                    && types
                        .union_payloads(*id, arguments)
                        .iter()
                        .flatten()
                        .any(|ty| stores_live_flag(ty, module))
            }
            _ => false,
        }
}

/// Where storage that a pattern names is: `path` from the local `root`, or somewhere in it that a
/// path does not describe (a union payload, an element).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    root: usize,
    path: Option<Path>,
}

/// The state of every local in scope that is not live as a whole: what moved, or `None` in doubt.
/// `None` for all of it where no path leads.
type Flow = Option<Rc<BTreeMap<usize, Option<Moved>>>>;

fn join(left: Flow, right: Flow) -> Flow {
    let (Some(one), Some(other)) = (&left, &right) else {
        return left.or(right);
    };
    if Rc::ptr_eq(one, other) {
        return left;
    }
    let ids: BTreeSet<usize> = one.keys().chain(other.keys()).copied().collect();
    let joined = ids
        .into_iter()
        .map(|id| (id, meet(one.get(&id), other.get(&id))))
        .collect();
    Some(Rc::new(joined))
}

/// The state that two paths leave together: only the same moved parts stay certain.
fn meet(one: Option<&Option<Moved>>, other: Option<&Option<Moved>>) -> Option<Moved> {
    let (Some(Some(one)), Some(Some(other))) = (one, other) else {
        return None;
    };
    one.keys().eq(other.keys()).then(|| {
        one.iter()
            .zip(other.values())
            .map(|((path, moves), others)| (path.clone(), moves | others))
            .collect()
    })
}

/// The paths that leave a loop body early, with the state that each leaves.
struct LoopFlows {
    /// How many locals the body owns outside the loop (`Planner::owned`).
    owned: usize,
    breaks: Flow,
    continues: Flow,
}

/// Walks a body in the order in which the emitter evaluates it.
struct Planner<'a> {
    module: &'a CheckedModule,
    single_use: &'a BTreeSet<usize>,
    last_uses: &'a LastUses,
    /// `FunctionEmitter::borrowed_locals` at this point.
    borrowed: BTreeSet<usize>,
    /// The storage that the subject and the bindings of a `match` name until a binding takes its value.
    names: BTreeMap<usize, Place>,
    /// The type of every local that this body drops.
    types: BTreeMap<usize, &'a Type>,
    /// Those that are in scope, in the order of their bindings.
    owned: Vec<usize>,
    flow: Flow,
    loops: Vec<LoopFlows>,
    /// How many locals an `@ensures` function owns outside its body, and what the early returns leave.
    returns: Option<(usize, Flow)>,
    /// The locals that a move or an assignment changed, in order.
    touched: Vec<usize>,
    dynamic: BTreeSet<usize>,
    /// How many moves each local has.
    counts: BTreeMap<usize, u32>,
    /// The moves whose local an assignment filled again.
    written_over: BTreeMap<usize, u64>,
    /// The unions in `DropPlan::fixed` locals that a pattern around this point has found in a case
    /// that owns nothing.
    empty: Vec<(usize, Path)>,
    order: u32,
    depth: usize,
    budget: usize,
    plan: DropPlan,
}

impl<'a> Planner<'a> {
    fn new(
        module: &'a CheckedModule,
        single_use: &'a BTreeSet<usize>,
        last_uses: &'a LastUses,
        borrowed: &BTreeSet<usize>,
        budget: usize,
    ) -> Self {
        Self {
            module,
            single_use,
            last_uses,
            borrowed: borrowed.clone(),
            names: BTreeMap::new(),
            types: BTreeMap::new(),
            owned: Vec::new(),
            flow: Some(Rc::default()),
            loops: Vec::new(),
            returns: None,
            touched: Vec::new(),
            dynamic: BTreeSet::new(),
            counts: BTreeMap::new(),
            written_over: BTreeMap::new(),
            empty: Vec::new(),
            order: 0,
            depth: 0,
            budget,
            plan: DropPlan::default(),
        }
    }

    fn finish(mut self) -> DropPlan {
        if self.budget == 0 {
            return DropPlan::default();
        }
        self.plan.statics = self.types.keys().copied().collect();
        self.plan.statics.retain(|id| !self.dynamic.contains(id));
        // Where several moves may have emptied a local, a Copy value may be lent at one of them
        // instead, which leaves a drop at their common exits: none of them hands its slot over.
        let types = self.module.types();
        let mut shared: BTreeMap<usize, u64> = self.written_over;
        for (id, moved) in self.plan.exits.values().flat_map(|leave| &leave.moved) {
            if let Some(moves) = moved.get(&Path::new())
                && moves.count_ones() > 1
                && self.types[id].is_copy(&types)
            {
                *shared.entry(*id).or_default() |= moves;
            }
        }
        for step in self
            .plan
            .moves
            .values_mut()
            .chain(self.plan.bindings.values_mut())
        {
            step.dead_after = step.reached
                && step.path.is_empty()
                && shared
                    .get(&step.root)
                    .is_none_or(|moves| moves & step.bit == 0);
        }
        self.plan
    }

    /// The body owns `local` from here on, if its value needs a drop.
    fn own(&mut self, local: &'a Local) {
        if self.borrowed.contains(&local.id) || !local.ty.needs_drop(&self.module.types()) {
            return;
        }
        if stores_live_flag(&local.ty, self.module)
            || self.types.insert(local.id, &local.ty).is_some()
        {
            self.dynamic.insert(local.id);
        } else if !local.mutable {
            self.plan.fixed.insert(local.id);
        }
        self.owned.push(local.id);
    }

    /// Ends the scope of all but the first `outer` locals, which drops them unless the code of the
    /// tail position in it has done that.
    fn end_scope(&mut self, outer: usize, drops: bool) {
        while self.owned.len() > outer {
            let id = self.owned.pop().unwrap();
            if drops {
                self.leave(Exit::Scope(id), [id]);
            }
            if let Some(flow) = &mut self.flow
                && flow.contains_key(&id)
            {
                Rc::make_mut(flow).remove(&id);
            }
        }
    }

    /// Records the state at `exit` of the locals that it drops.
    fn leave(&mut self, exit: Exit, dropped: impl IntoIterator<Item = usize>) {
        self.order += 1;
        let mut leave = Leave {
            order: self.order,
            reached: self.flow.is_some(),
            moved: BTreeMap::new(),
        };
        if let Some(flow) = &self.flow {
            for id in dropped {
                let mut moved = match flow.get(&id) {
                    Some(Some(moved)) => moved.clone(),
                    Some(None) => {
                        self.dynamic.insert(id);
                        continue;
                    }
                    None => Moved::new(),
                };
                for (_, path) in self.empty.iter().filter(|(root, _)| *root == id) {
                    self.mark_empty(id, &mut moved, path);
                }
                // A drop of the rest of a payload would have to find the payload first.
                if moved.keys().flatten().any(|step| *step >= PAYLOAD) {
                    self.dynamic.insert(id);
                } else if !moved.is_empty() {
                    leave.moved.insert(id, moved);
                }
            }
        }
        match self.plan.exits.entry(exit) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(leave);
            }
            // Generated expressions may share a position: only what holds at each of them does.
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let known = entry.get_mut();
                if !leave.reached {
                    return;
                }
                if !known.reached {
                    leave.order = known.order;
                    *known = leave;
                    return;
                }
                let ids: BTreeSet<usize> = known
                    .moved
                    .keys()
                    .chain(leave.moved.keys())
                    .copied()
                    .collect();
                for id in ids {
                    let one = known.moved.remove(&id).map(Some);
                    let other = leave.moved.remove(&id).map(Some);
                    match meet(one.as_ref(), other.as_ref()) {
                        Some(moved) => {
                            known.moved.insert(id, moved);
                        }
                        None => {
                            self.dynamic.insert(id);
                        }
                    }
                }
            }
        }
    }

    fn is_place(&self, expression: &TypedExpr) -> bool {
        last_use::is_llvm_place(expression, self.module)
    }

    /// The storage of the place `expression`, if a local of this body may own it.
    fn place(&self, expression: &TypedExpr) -> Option<Place> {
        match &expression.kind {
            TypedExprKind::Local(id) => Some(self.names.get(id).cloned().unwrap_or(Place {
                root: *id,
                path: Some(Path::new()),
            })),
            TypedExprKind::Field(value, index) => {
                let mut place = self.place(value)?;
                if let Some(path) = &mut place.path {
                    path.push(*index);
                }
                Some(place)
            }
            // The payload of a recursive union is in a cell of the heap that the union owns.
            TypedExprKind::UnionPayload { value, case_id }
                if !self.module.types().recursive(&value.ty) =>
            {
                let mut place = self.place(value)?;
                if let Some(path) = &mut place.path {
                    path.push(PAYLOAD + case_id);
                }
                Some(place)
            }
            TypedExprKind::UnionPayload { value, .. }
            | TypedExprKind::Index(value, _)
            | TypedExprKind::ListTail(value, _) => {
                let mut place = self.place(value)?;
                place.path = None;
                Some(place)
            }
            _ => None,
        }
    }

    /// Moves the value out of `place`; `None` if no local of this body owns the place, or if the plan
    /// does not follow the part of the local where it is.
    fn move_out(&mut self, place: Option<Place>) -> Option<Move> {
        let Place { root, path } = place.filter(|place| self.types.contains_key(&place.root))?;
        self.touched.push(root);
        let count = self.counts.entry(root).or_default();
        let (Some(path), true) = (path, *count < u64::BITS) else {
            self.dynamic.insert(root);
            return None;
        };
        let bit = 1 << *count;
        *count += 1;
        self.order += 1;
        let step = Move {
            root,
            path: path.clone(),
            bit,
            order: self.order,
            reached: self.flow.is_some(),
            dead_after: false,
        };
        self.mark_moved(root, path, bit);
        Some(step)
    }

    /// Takes `path` of `root` out of the state of this point of the body.
    fn mark_moved(&mut self, root: usize, path: Path, bit: u64) {
        let (ty, module) = (self.types[&root], self.module);
        let Some(flow) = &mut self.flow else {
            return;
        };
        let state = Rc::make_mut(flow)
            .entry(root)
            .or_insert_with(|| Some(Moved::new()));
        // What has moved cannot move again: only a body that this pass misreads gets here.
        if let Some(moved) = state
            && moved
                .keys()
                .any(|other| other.starts_with(&path) || path.starts_with(other))
        {
            self.dynamic.insert(root);
            *state = None;
        }
        let Some(moved) = state else {
            return;
        };
        moved.insert(path.clone(), bit);
        gather(ty, moved, path, module);
    }

    /// Adds the union at `path` of `root`, which owns nothing, to what has moved, unless the plan
    /// follows a move of it or of something in or around it.
    fn mark_empty(&self, root: usize, moved: &mut Moved, path: &Path) {
        if !moved
            .keys()
            .any(|other| other.starts_with(path) || path.starts_with(other))
        {
            moved.insert(path.clone(), 0);
            gather(self.types[&root], moved, path.clone(), self.module);
        }
    }

    /// The unions in fixed locals that the pattern of `arm` finds in a case that owns nothing,
    /// whichever alternative matches.
    fn empty_unions(&self, arm: &TypedMatchArm) -> Vec<(usize, Path)> {
        let types = self.module.types();
        let found = |alternative: &PatternAlternative| -> Vec<(usize, Path)> {
            let tests = alternative.steps.iter().filter_map(|step| match step {
                PatternStep::Test(condition) => Some(condition),
                PatternStep::Bind(..) => None,
            });
            tests
                .filter_map(|condition| {
                    let TypedExprKind::Binary(BinaryOp::Equal, tag, case) = &condition.kind else {
                        return None;
                    };
                    let (TypedExprKind::UnionTag(value), TypedExprKind::Int(case)) =
                        (&tag.kind, &case.kind)
                    else {
                        return None;
                    };
                    let Type::Union(id, arguments) = &value.ty else {
                        return None;
                    };
                    let place = self.place(value)?;
                    let path = place.path.filter(|_| {
                        self.plan.fixed.contains(&place.root)
                            && !types.recursive(&value.ty)
                            && types
                                .union_payload(*id, arguments, *case as usize)
                                .is_none_or(|payload| !payload.needs_drop(&types))
                    })?;
                    Some((place.root, path))
                })
                .collect()
        };
        let mut alternatives = arm.alternatives.iter().map(found);
        let mut common = alternatives.next().unwrap_or_default();
        for other in alternatives {
            common.retain(|place| other.contains(place));
        }
        common
    }

    /// The state after the arms of a `match`, each with the unions that its pattern has found empty.
    /// Where every other arm has moved such a union, it has moved in all of them.
    fn join_arms(&self, mut ends: Vec<(Flow, Vec<(usize, Path)>)>) -> Flow {
        ends.retain(|(flow, _)| flow.is_some());
        let places: BTreeSet<(usize, Path)> =
            ends.iter().flat_map(|(_, empty)| empty.clone()).collect();
        for place in places {
            let (root, path) = &place;
            let moves = |flow: &Flow| {
                flow.as_ref()
                    .and_then(|flow| flow.get(root)?.as_ref())
                    .is_some_and(|moved| moved.keys().any(|other| path.starts_with(other)))
            };
            let mut others = ends.iter().filter(|(_, empty)| !empty.contains(&place));
            if !others.clone().any(|(flow, _)| moves(flow)) || !others.all(|(flow, _)| moves(flow))
            {
                continue;
            }
            for (flow, _) in ends.iter_mut().filter(|(_, empty)| empty.contains(&place)) {
                let states = Rc::make_mut(flow.as_mut().unwrap());
                let mut state = states.remove(root).unwrap_or_else(|| Some(Moved::new()));
                if let Some(moved) = &mut state {
                    self.mark_empty(*root, moved, path);
                }
                states.insert(*root, state);
            }
        }
        ends.into_iter()
            .fold(None, |done, (flow, _)| join(done, flow))
    }

    /// A new value fills `path` of `root`.
    fn fill(&mut self, root: usize, path: &[usize]) {
        self.touched.push(root);
        let (ty, module) = (self.types[&root], self.module);
        let Some(flow) = self.flow.as_mut().filter(|flow| flow.contains_key(&root)) else {
            return;
        };
        let states = Rc::make_mut(flow);
        let state = states.get_mut(&root).unwrap();
        if path.is_empty() {
            let moves = state
                .iter()
                .flat_map(|moved| moved.values())
                .fold(0, |all, moves| all | moves);
            *self.written_over.entry(root).or_default() |= moves;
            states.remove(&root);
            return;
        }
        let refilled = self.plan.refilled.entry(root).or_default();
        let Some(moved) = state else {
            *refilled = u64::MAX;
            return;
        };
        for (other, moves) in moved.iter() {
            if other.starts_with(path) || path.starts_with(other) {
                *refilled |= moves;
            }
        }
        // An aggregate that has moved stays moved in its other parts.
        while let Some(outer) = moved
            .keys()
            .find(|other| path.starts_with(other) && other.len() < path.len())
            .cloned()
        {
            let moves = moved.remove(&outer).unwrap();
            moved.extend(
                parts_at(ty, &outer, module)
                    .into_iter()
                    .map(|part| (part, moves)),
            );
        }
        moved.retain(|other, _| !other.starts_with(path));
        if moved.is_empty() {
            states.remove(&root);
        }
    }

    /// Evaluates an expression whose parent takes its value: a place moves or copies.
    fn take(&mut self, expression: &'a TypedExpr) {
        if self.budget == 0 || self.depth > crate::syntax::MAX_NESTING {
            self.budget = 0;
            return;
        }
        self.budget -= 1;
        self.depth += 1;
        if self.is_place(expression) {
            self.inside(expression);
            let types = self.module.types();
            if expression.ty.needs_drop(&types)
                && !copies_on_take(
                    expression,
                    &types,
                    self.single_use,
                    self.last_uses,
                    &self.borrowed,
                )
                && let Some(local) = named(expression)
            {
                if let Some(step) = self.move_out(self.place(expression)) {
                    let root = step.root;
                    let read = (key(expression.span), local);
                    if self.plan.moves.insert(read, step).is_some() {
                        // Two reads of it at one position: the emitter cannot tell them apart.
                        self.dynamic.insert(root);
                    }
                }
            }
        } else {
            self.visit(expression);
        }
        self.depth -= 1;
    }

    /// Evaluates an expression whose parent only looks at its value: a place stays where it is.
    fn read(&mut self, expression: &'a TypedExpr) {
        if self.is_place(expression) {
            self.inside(expression);
        } else {
            self.take(expression);
        }
    }

    /// Evaluates the function of a call, which reads a place where it is unless it consumes the value
    /// there (`FunctionEmitter::borrows_callee`).
    fn callee(&mut self, callee: &'a TypedExpr) {
        if self.last_uses.consumes(callee) {
            self.take(callee);
        } else {
            self.read(callee);
        }
    }

    /// Evaluates the indexes and references of a place.
    fn inside(&mut self, place: &'a TypedExpr) {
        match &place.kind {
            TypedExprKind::Dereference(value) | TypedExprKind::ReferenceOperand(value) => {
                self.read(value)
            }
            TypedExprKind::Field(value, _)
            | TypedExprKind::ListTail(value, _)
            | TypedExprKind::UnionPayload { value, .. } => self.inside(value),
            TypedExprKind::Index(value, index) => {
                self.inside(value);
                self.take(index);
            }
            _ => {}
        }
    }

    /// Evaluates an expression that is not a place.
    fn visit(&mut self, expression: &'a TypedExpr) {
        use TypedExprKind::*;
        match &expression.kind {
            Length(value) | StringLength(value) | UnionTag(value) | BorrowOperand(value) => {
                self.read(value)
            }
            Borrow(value, mutable) => {
                if *mutable || !self.module.is_explicit_rvalue_borrow(expression, value) {
                    self.read(value);
                } else {
                    self.take(value);
                }
            }
            Index(value, index) => {
                self.read(value);
                self.take(index);
            }
            Slice { value, start, end } => {
                self.read(value);
                for bound in start.iter().chain(end) {
                    self.take(bound);
                }
            }
            Binary(operator, left, right) => match operator {
                BinaryOp::And | BinaryOp::Or => {
                    self.take(left);
                    let skipped = self.flow.clone();
                    self.take(right);
                    self.flow = join(skipped, self.flow.take());
                }
                BinaryOp::Pipe => {
                    self.take(left);
                    self.callee(right);
                }
                // Only a concatenation takes its strings.
                _ if left.ty.is_string() && *operator != BinaryOp::Add => {
                    self.read(left);
                    self.read(right);
                }
                _ => {
                    self.take(left);
                    self.take(right);
                }
            },
            Call(callee, arguments) => {
                self.callee(callee);
                for argument in arguments {
                    self.take(argument);
                }
            }
            Assign(place, value) => {
                self.take(value);
                self.inside(place);
                if let Some(Place { root, path }) = self.place(place)
                    && let Some(path) = path
                    && self.types.contains_key(&root)
                {
                    self.leave(Exit::Overwrite(key(expression.span)), [root]);
                    self.fill(root, &path);
                }
            }
            RecordUpdate { base, fields } => self.update(expression, base, fields),
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.take(condition);
                let other = self.flow.clone();
                self.take(then_branch);
                let then = std::mem::replace(&mut self.flow, other);
                self.take(else_branch);
                self.flow = join(then, self.flow.take());
            }
            While { condition, body } => self.repeat(Some(condition), body),
            ForRange(fr) => {
                for value in [&fr.start, &fr.step, &fr.finish] {
                    self.take(value);
                }
                self.repeat(None, &fr.body);
            }
            ForEach(fe) => {
                self.read(&fe.source);
                self.borrowed.insert(fe.local.id);
                self.repeat(None, &fe.body);
                self.borrowed.remove(&fe.local.id);
            }
            Match(m) => self.choose(m, expression, false),
            Block { bindings, result } => {
                let outer = self.owned.len();
                self.bind(bindings);
                self.take(result);
                self.end_scope(outer, true);
            }
            Break | Continue => {
                let outer = self.loops.last().map_or(0, |flows| flows.owned);
                self.leave(
                    Exit::Jump(key(expression.span)),
                    self.owned[outer..].to_vec(),
                );
                if let Some(flows) = self.loops.last_mut() {
                    let flow = outside(self.flow.take(), &self.owned[outer..]);
                    let flows = if matches!(expression.kind, Break) {
                        &mut flows.breaks
                    } else {
                        &mut flows.continues
                    };
                    *flows = join(flows.take(), flow);
                }
                self.flow = None;
            }
            Return(value) => {
                self.take(value);
                let outer = self.returns.as_ref().map_or(0, |(outer, _)| *outer);
                self.leave(
                    Exit::Jump(key(expression.span)),
                    self.owned[outer..].to_vec(),
                );
                if let Some((_, returns)) = &mut self.returns {
                    let flow = outside(self.flow.take(), &self.owned[outer..]);
                    *returns = join(returns.take(), flow);
                }
                self.flow = None;
            }
            Reraise => self.flow = None,
            Try(handled) => {
                let entry = self.flow.clone();
                let touched = self.touched.len();
                self.take(&handled.body);
                let body = self.flow.take();
                self.flow = self.doubt(entry.clone(), touched);
                self.take(&handled.handler);
                self.flow = join(body, self.flow.take());
                if let Some(finally) = &handled.finally {
                    // An exception that leaves the handler runs `finally` too.
                    self.flow = join(self.flow.take(), self.doubt(entry, touched));
                    self.take(finally);
                }
            }
            SelectWait(wait) => {
                for arm in &wait.arms {
                    let skipped = arm.guard.as_ref().map(|guard| {
                        self.take(guard);
                        self.flow.clone()
                    });
                    self.take(&arm.channel);
                    if let Some(value) = &arm.send {
                        self.take(value);
                    }
                    if let Some(skipped) = skipped {
                        self.flow = join(skipped, self.flow.take());
                    }
                }
            }
            _ => {
                for child in expression.children() {
                    self.take(child);
                }
            }
        }
    }

    /// `{ base with fields }`: a base that moves is updated where it is, or leaves its storage after
    /// the fields have their new values; what they replace drops unless a new value took it.
    fn update(
        &mut self,
        expression: &'a TypedExpr,
        base: &'a TypedExpr,
        fields: &'a [(usize, TypedExpr)],
    ) {
        if !self.is_place(base) {
            self.take(base);
        }
        for (_, field) in fields {
            self.take(field);
        }
        if !self.is_place(base) {
            return;
        }
        if let Some(Place {
            root,
            path: Some(path),
        }) = self.place(base)
            && self.types.contains_key(&root)
        {
            self.leave(Exit::Overwrite(key(expression.span)), [root]);
            for (index, _) in fields {
                let field: Path = path.iter().copied().chain([*index]).collect();
                self.fill(root, &field);
            }
        }
        self.take(base);
    }

    fn bind(&mut self, bindings: &'a [(Local, TypedExpr)]) {
        for (local, value) in bindings {
            if local.name == "$contract.result"
                && local.provenance == crate::syntax::Provenance::Generated
            {
                // An early `return` in the body of an `@ensures` function goes on after it (B11).
                let outer = self.returns.replace((self.owned.len(), None));
                self.take(value);
                let (_, returned) = std::mem::replace(&mut self.returns, outer).unwrap();
                self.flow = join(self.flow.take(), returned);
            } else {
                self.take(value);
            }
            self.note_vacated(local);
            self.own(local);
        }
    }

    fn note_vacated(&mut self, local: &Local) {
        if let Some(flow) = &self.flow
            && facts::stays_in_slot(&local.ty, self.module)
        {
            let whole = |state: &Option<Moved>| state.as_ref()?.get(&Path::new()).copied();
            let moved = flow
                .iter()
                .filter_map(|(id, state)| Some((*id, whole(state)?)))
                .collect();
            self.plan.vacated.insert(local.id, moved);
        }
    }

    /// One pass stands for every round of a loop: a local that the next round would not find as
    /// the first one did is dynamic.
    fn repeat(&mut self, condition: Option<&'a TypedExpr>, body: &'a TypedExpr) {
        let entry = self.flow.clone();
        let touched = self.touched.len();
        // A jump in the condition leaves the loop around this one.
        if let Some(condition) = condition {
            self.take(condition);
        }
        let tested = self.flow.clone();
        self.loops.push(LoopFlows {
            owned: self.owned.len(),
            breaks: None,
            continues: None,
        });
        self.take(body);
        let flows = self.loops.pop().unwrap();
        if let (Some(first), Some(next)) = (&entry, join(self.flow.take(), flows.continues)) {
            for id in &self.touched[touched..] {
                let same = match (first.get(id), next.get(id)) {
                    (None, None) => true,
                    (Some(Some(first)), Some(Some(next))) => {
                        first.keys().eq(next.keys())
                            && first
                                .values()
                                .zip(next.values())
                                .all(|(first, next)| next & !first == 0)
                    }
                    _ => false,
                };
                if !same {
                    self.dynamic.insert(*id);
                }
            }
        }
        self.flow = join(tested, flows.breaks);
    }

    /// `flow` if an exception may have left the code that touched the locals since `touched` at any
    /// point of it.
    fn doubt(&self, flow: Flow, touched: usize) -> Flow {
        flow.map(|mut flow| {
            for id in &self.touched[touched..] {
                if self.owned.contains(id) {
                    Rc::make_mut(&mut flow).insert(*id, None);
                }
            }
            flow
        })
    }

    /// The `match` `whole` (`FunctionEmitter::match_expression`).
    fn choose(&mut self, m: &'a TypedMatch, whole: &'a TypedExpr, tail: bool) {
        let outer = self.owned.len();
        let subject = m.local.id;
        // `match_expression` does not take a binding out of a subject that its caller lent.
        let lent = matches!(m.value.kind, TypedExprKind::Local(id) if self.borrowed.contains(&id));
        if self.is_place(&m.value) {
            self.inside(&m.value);
            self.name(subject, self.place(&m.value));
            self.borrowed.insert(subject);
        } else {
            self.take(&m.value);
            self.own(&m.local);
        }
        if tail {
            // A `match` that reads a table (`lookup_match`) returns without arms.
            self.leave(Exit::Tail(key(whole.span)), self.owned.clone());
        }
        let types = self.module.types();
        let mut next = self.flow.take();
        let mut ends = Vec::new();
        for arm in &m.arms {
            let outer = self.owned.len();
            let known = self.empty.len();
            let mut matched: Flow = None;
            for alternative in &arm.alternatives {
                self.flow = next.take();
                for step in &alternative.steps {
                    match step {
                        PatternStep::Test(condition) => {
                            self.take(condition);
                            next = join(next, self.flow.clone());
                        }
                        PatternStep::Bind(local, value) => {
                            self.take(value);
                            self.dynamic.insert(local.id);
                        }
                    }
                }
                matched = join(matched, self.flow.take());
            }
            self.flow = matched;
            let bindings = &arm.alternatives[0].bindings;
            let in_place = |binding: &Local| {
                arm.alternatives
                    .iter()
                    .flat_map(|alternative| &alternative.bindings)
                    .filter(|(other, _)| other.id == binding.id)
                    .all(|(_, projection)| {
                        !matches!(
                            projection.kind,
                            TypedExprKind::Borrow(_, true) | TypedExprKind::Slice { .. }
                        ) && last_use::is_llvm_place(projection, self.module)
                    })
            };
            let bindings: Vec<&'a Local> = bindings
                .iter()
                .map(|(binding, _)| binding)
                .filter(|binding| in_place(binding))
                .collect();
            for binding in &bindings {
                // Alternatives may find the value of a binding in different parts of the subject.
                let place = arm
                    .alternatives
                    .iter()
                    .flat_map(|alternative| &alternative.bindings)
                    .filter(|(other, _)| other.id == binding.id)
                    .map(|(_, projection)| self.place(projection))
                    .reduce(|one, other| match (one, other) {
                        (Some(mut one), Some(other)) if one.root == other.root => {
                            if one.path != other.path {
                                one.path = None;
                            }
                            Some(one)
                        }
                        _ => None,
                    })
                    .flatten();
                self.name(binding.id, place);
                self.borrowed.insert(binding.id);
            }
            if let Some(guard) = &arm.guard {
                self.take(guard);
                next = join(next, self.flow.clone());
            }
            let empty = self.empty_unions(arm);
            self.empty.extend(empty.iter().cloned());
            let mut views = Vec::new();
            for binding in bindings {
                if arm.views(binding, &types) || self.last_uses.views_readonly_copy(binding.id) {
                    views.push(binding.id);
                    continue;
                }
                let place = self.names.remove(&binding.id);
                if binding.ty.needs_drop(&types)
                    && (!binding.ty.is_copy(&types)
                        || !lent && self.last_uses.moves_binding(binding.span))
                {
                    if let Some(step) = self.move_out(place) {
                        self.plan.bindings.insert(binding.id, step);
                    }
                }
                self.borrowed.remove(&binding.id);
                self.own(binding);
            }
            if tail && self.same_layout(&arm.body.ty, &whole.ty) {
                self.tail(&arm.body);
            } else {
                self.take(&arm.body);
            }
            self.end_scope(outer, !tail);
            ends.push((self.flow.take(), empty));
            self.empty.truncate(known);
            for id in views {
                self.names.remove(&id);
                self.borrowed.remove(&id);
            }
        }
        self.flow = if tail { None } else { self.join_arms(ends) };
        self.names.remove(&subject);
        self.borrowed.remove(&subject);
        self.end_scope(outer, !tail);
    }

    /// Whether the emitter returns the value of an arm as that of the `match`.
    fn same_layout(&self, arm: &Type, whole: &Type) -> bool {
        arm == whole || llvm_type(arm, self.module) == llvm_type(whole, self.module)
    }

    /// The local `id` names `place` from here on.
    fn name(&mut self, id: usize, place: Option<Place>) {
        if let Some(place) = place {
            self.plan.owners.insert(id, place.root);
            self.names.insert(id, place);
        }
    }

    /// Evaluates the value of the body (`FunctionEmitter::emit_tail`), after which nothing runs.
    fn tail(&mut self, expression: &'a TypedExpr) {
        match &expression.kind {
            TypedExprKind::Match(m) => self.choose(m, expression, true),
            TypedExprKind::Block { bindings, result } => {
                let outer = self.owned.len();
                self.bind(bindings);
                self.tail(result);
                self.end_scope(outer, false);
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.take(condition);
                let other = self.flow.clone();
                self.tail(then_branch);
                self.flow = other;
                self.tail(else_branch);
            }
            _ => {
                self.take(expression);
                self.leave(Exit::Tail(key(expression.span)), self.owned.clone());
                self.flow = None;
            }
        }
    }
}

/// `flow` without the locals `inner`, whose scopes a jump leaves.
fn outside(flow: Flow, inner: &[usize]) -> Flow {
    flow.map(|mut flow| {
        for id in inner {
            if flow.contains_key(id) {
                Rc::make_mut(&mut flow).remove(id);
            }
        }
        flow
    })
}

/// Makes the aggregates around `path`, which has moved out of a value of type `ty`, parts of `moved`
/// themselves where everything that they own has moved.
fn gather(ty: &Type, moved: &mut Moved, path: Path, module: &CheckedModule) {
    let mut outer = path;
    while let Some(step) = outer.pop() {
        // A union owns nothing beside the payload of its case.
        let inner = if step >= PAYLOAD {
            vec![outer.iter().copied().chain([step]).collect()]
        } else {
            parts_at(ty, &outer, module)
        };
        if !inner.iter().all(|path| moved.contains_key(path)) {
            return;
        }
        let moves = inner
            .iter()
            .filter_map(|path| moved.remove(path))
            .fold(0, |all, moves| all | moves);
        moved.insert(outer.clone(), moves);
    }
}

/// The type of the part of a value of type `ty` at `path`.
fn part_type(ty: &Type, path: &[usize], module: &CheckedModule) -> Option<Type> {
    path.iter().try_fold(ty.clone(), |ty, &step| {
        if step < PAYLOAD {
            return parts(&ty, module)?.into_iter().nth(step);
        }
        let Type::Union(id, arguments) = &ty else {
            return None;
        };
        let types = module.types();
        types.union_payload(*id, arguments, step - PAYLOAD)
    })
}

/// The parts of the aggregate at `path` in a value of type `ty` that a drop of it drops.
fn parts_at(ty: &Type, path: &[usize], module: &CheckedModule) -> Vec<Path> {
    let types = module.types();
    part_type(ty, path, module)
        .and_then(|ty| parts(&ty, module))
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, ty)| ty.needs_drop(&types))
        .map(|(index, _)| path.iter().copied().chain([index]).collect())
        .collect()
}

/// Storage that a scope drops at its end.
#[derive(Clone, Debug)]
pub(super) struct Owned {
    pub(super) slot: String,
    pub(super) ty: Type,
    /// The local whose value the slot holds, and which part of it, where the parts have slots of
    /// their own; `None` for a temporary.
    pub(super) of: Option<(usize, Path)>,
    /// For an argument that waits in the slot until its call: the number of finished temporaries
    /// that existed when it was made. A jump drops it between them, in the order of making; a scope
    /// lists such items in that order.
    pub(super) staged: Option<usize>,
}

impl Owned {
    pub(super) fn temporary(slot: &str, ty: &Type) -> Self {
        Self {
            slot: slot.to_owned(),
            ty: ty.clone(),
            of: None,
            staged: None,
        }
    }

    pub(super) fn staged(slot: &str, ty: &Type, temporaries: usize) -> Self {
        Self {
            staged: Some(temporaries),
            ..Self::temporary(slot, ty)
        }
    }
}

/// What the emitter has written of the moves of one static local.
#[derive(Debug, Default)]
pub(super) struct WrittenMoves {
    moves: u64,
    /// The order of the last one.
    last: u32,
    /// The lines that zero the slot: after a move, and after a drop.
    zeroes: Vec<Range<usize>>,
}

impl FunctionEmitter<'_, '_> {
    /// Plans the drops of the body that `emit` is about to write.
    pub(super) fn plan_drops(&mut self) {
        if self.globals.drop_plan == DropPlanMode::Off {
            return;
        }
        self.drop_plan = DropPlan::analyze(
            self.function,
            self.module,
            &self.single_use,
            &self.last_uses,
            &self.borrowed_locals,
        );
        for id in self.borrowed_field_paths.keys() {
            self.drop_plan.statics.remove(id);
        }
    }

    /// Whether evaluating `later` may free the value in `place`, which a call reads where it is and
    /// uses after them: whether they move a local that holds the place or that leads to it. What moves
    /// on a path that leaves the call does not count.
    pub(super) fn frees_lent<'e>(&'e self, place: &'e TypedExpr, later: &[&'e TypedExpr]) -> bool {
        fn locals<'e>(expression: &'e TypedExpr, found: &mut BTreeMap<usize, &'e Type>) {
            if let TypedExprKind::Local(id) = expression.kind {
                found.insert(id, &expression.ty);
            }
            for child in expression.children() {
                locals(child, found);
            }
        }
        let mut holders = BTreeMap::new();
        locals(place, &mut holders);
        holders.retain(|id, ty| {
            ty.needs_drop(&self.module.types())
                && later
                    .iter()
                    .any(|expression| call_specialization::mentions_local(expression, *id))
        });
        if holders.is_empty() {
            return false;
        }
        let mut planner = Planner::new(
            self.module,
            &self.single_use,
            &self.last_uses,
            &self.borrowed_locals,
            last_use::BUDGET,
        );
        planner.owned.extend(holders.keys());
        planner.types.clone_from(&holders);
        for expression in later {
            planner.take(expression);
        }
        // A part of the local that does not overlap the place may move.
        let lent = planner.place(place);
        let overlaps = |id: usize, moved: &Path| {
            !matches!(&lent, Some(Place { root, path: Some(path) })
                if *root == id && !path.starts_with(moved) && !moved.starts_with(path))
        };
        planner.budget == 0
            || holders.keys().any(|id| {
                if planner.dynamic.contains(id) {
                    return true;
                }
                // The state after `later` does not show a move whose local has a new value.
                if self.mutated_locals.contains(id) {
                    let steps = planner.plan.moves.values();
                    return steps
                        .chain(planner.plan.bindings.values())
                        .any(|step| step.root == *id && overlaps(*id, &step.path));
                }
                match planner.flow.as_ref().and_then(|flow| flow.get(id)) {
                    None => false,
                    Some(None) => true,
                    Some(Some(moved)) => moved.keys().any(|path| overlaps(*id, path)),
                }
            })
    }

    /// Gives the innermost scope the slot of the local `id`, which it drops at its end.
    pub(super) fn own_slot(&mut self, id: usize, slot: String, ty: &Type) {
        self.own_slot_staged(id, slot, ty, None);
    }

    /// Like `own_slot`, optionally marking the slot as a staged expression temporary (`Owned::staged`).
    pub(super) fn own_slot_staged(
        &mut self,
        id: usize,
        slot: String,
        ty: &Type,
        staged: Option<usize>,
    ) {
        if self.globals.drop_plan == DropPlanMode::Audit && self.drop_plan.is_static(id) {
            let moves = self.slot(&Type::Integer(64, false));
            self.audited_moves.insert(id, moves);
            self.audit_filled(id);
        }
        self.scopes.last_mut().unwrap().push(Owned {
            slot,
            ty: ty.clone(),
            of: Some((id, Path::new())),
            staged,
        });
    }

    /// Gives the local `id` the lowering of a local whose state depends on the path. If another local
    /// has its slot, that lowering does not work any more, and `emit` writes the body again.
    pub(super) fn make_dynamic(&mut self, id: usize) {
        self.plan_failed |= self.givers.contains(&id);
        self.drop_plan.statics.remove(&id);
        self.written_moves.remove(&id);
    }

    /// `make_dynamic` for the local that owns `slot`, if a local does.
    pub(super) fn make_slot_dynamic(&mut self, slot: &str) {
        let mut owners = self.scopes.iter().flatten().rev();
        if let Some((id, _)) = owners
            .find(|owned| owned.slot == slot)
            .and_then(|owned| owned.of.clone())
        {
            self.make_dynamic(id);
        }
    }

    /// Notes that the emitter has moved the value of the place `read` out of its storage, which the
    /// lines from `zeroed` on have zeroed (none of them, where nothing will read it again). Every
    /// move of a value that needs a drop comes here.
    pub(super) fn note_moved(&mut self, read: &TypedExpr, zeroed: usize) {
        let Some(local) = named(read) else {
            return;
        };
        // `match_expression` lends a binding the storage of the subject until it takes the value.
        let step = if self.borrowed_locals.contains(&local) {
            self.drop_plan.bindings.get(&local)
        } else {
            self.drop_plan.moves.get(&(key(read.span), local))
        };
        if let Some(step) = step {
            let (root, bit) = (step.root, step.bit);
            if self.drop_plan.is_static(root) {
                let written = self.written_moves.entry(root).or_default();
                written.moves |= bit;
                written.last = written.last.max(step.order);
                written.zeroes.push(zeroed..self.lines.len());
                self.audit_move(root, bit);
            }
            return;
        }
        // A move that the plan does not have. A binding that still names the storage of the subject
        // leaves a hole in the subject, and any other local moves itself.
        let owner = self
            .borrowed_locals
            .contains(&local)
            .then(|| self.drop_plan.owners.get(&local).copied())
            .flatten()
            .unwrap_or(local);
        self.make_dynamic(owner);
    }

    /// Whether the emitter has written `moves` of the local `id`.
    pub(super) fn has_written(&self, id: usize, moves: u64) -> bool {
        let written = self.written_moves.get(&id);
        moves & !written.map_or(0, |written| written.moves) == 0
    }

    /// The parts of the local `id` that have moved on every path to `exit` (`None` if the plan does
    /// not know the exit). Nothing but these parts may be left out of the drop.
    fn moved_parts(&mut self, id: usize, exit: Option<Exit>) -> Vec<Path> {
        if !self.drop_plan.is_static(id) {
            return Vec::new();
        }
        let (moves, last) = self
            .written_moves
            .get(&id)
            .map_or((0, 0), |written| (written.moves, written.last));
        let Some(leave) = exit.and_then(|exit| self.drop_plan.exits.get(&exit)) else {
            if moves != 0 {
                self.make_dynamic(id);
            }
            return Vec::new();
        };
        if !leave.reached {
            return vec![Path::new()];
        }
        let moved = leave.moved.get(&id);
        let needed = moved.map_or(0, |moved| moved.values().fold(0, |all, moves| all | moves));
        if needed & !moves != 0 || last > leave.order {
            self.make_dynamic(id);
            return Vec::new();
        }
        let moved = moved.map_or_else(Vec::new, |moved| moved.keys().cloned().collect());
        self.audit_live(id, needed);
        moved
    }

    /// Drops what `exit` finds in the slot of a local or of a temporary, except the parts that the
    /// plan proves moved; `false` if the slot still needs the drop that reads all of it.
    pub(super) fn drop_planned(&mut self, owned: &Owned, exit: Option<Exit>) -> bool {
        let Owned { slot, ty, of, .. } = owned;
        let Some((id, part)) = of else {
            return false;
        };
        // What has moved of the part that this slot holds.
        let moved: Vec<Path> = self
            .moved_parts(*id, exit)
            .into_iter()
            .filter_map(|path| {
                if part.starts_with(&path) {
                    return Some(Path::new());
                }
                path.strip_prefix(part.as_slice()).map(<[usize]>::to_vec)
            })
            .collect();
        if moved.is_empty() {
            return false;
        }
        if self.globals.drop_plan == DropPlanMode::Audit {
            self.audit_moved(slot, ty, &moved);
            return false;
        }
        self.drop_slot_by_field(Some(*id), slot, ty, &moved);
        true
    }

    /// Drops the value in `slot`, the storage of `place`, which the assignment at `current_span`
    /// replaces.
    pub(super) fn drop_replaced(&mut self, place: &TypedExpr, slot: &str) {
        let exit = Some(Exit::Overwrite(key(self.current_span)));
        // Only a whole local may get a new value after a part of it has moved (E1012).
        if let Some((root, path)) = self.drop_plan.part(place)
            && !path.is_empty()
            && !self.moved_parts(root, exit).is_empty()
        {
            self.make_dynamic(root);
        }
        let owned = Owned {
            slot: slot.to_owned(),
            ty: place.ty.clone(),
            of: match place.kind {
                TypedExprKind::Local(id) => Some((id, Path::new())),
                _ => None,
            },
            staged: None,
        };
        self.drop_slot(&owned, exit);
        if let Some((root, _)) = call_specialization::field_root(place) {
            self.audit_filled(root);
        }
    }

    /// Drops the value of field `index` that the update `expression` of the record `base` replaces,
    /// which `load` reads, unless a new value of the update took it.
    pub(super) fn drop_replaced_field(
        &mut self,
        expression: &TypedExpr,
        base: &TypedExpr,
        index: usize,
        ty: &Type,
        load: impl FnOnce(&mut Self) -> String,
    ) {
        let moved = self.drop_plan.part(base).is_some_and(|(root, mut path)| {
            path.push(index);
            self.moved_whole(root, &path, Exit::Overwrite(key(expression.span)))
        });
        if let Some((root, _)) = call_specialization::field_root(base) {
            self.audit_filled(root);
        }
        if moved && self.globals.drop_plan != DropPlanMode::Audit {
            return;
        }
        let previous = load(self);
        if moved {
            self.audit_value(ty, &previous);
        }
        self.drop_value(ty, &previous);
    }

    /// Whether all of `path` of the local `root` has moved at `exit`. If only a part of it has, the
    /// local becomes dynamic, so that the drop of all of it finds the part zeroed.
    fn moved_whole(&mut self, root: usize, path: &[usize], exit: Exit) -> bool {
        let moved = self.moved_parts(root, Some(exit));
        if moved
            .iter()
            .any(|other| other.starts_with(path) && other.len() > path.len())
        {
            self.make_dynamic(root);
            return false;
        }
        moved.iter().any(|other| path.starts_with(other))
    }

    /// Zeroes the storage of `ty` at `pointer`, which belongs to `local`, after its drop.
    pub(super) fn zero_dropped(&mut self, local: Option<usize>, ty: &Type, pointer: &str) {
        let start = self.lines.len();
        self.store_preserving_padding(ty, "zeroinitializer", pointer);
        if let Some(id) = local
            && self.drop_plan.is_static(id)
        {
            let zeroes = start..self.lines.len();
            self.written_moves
                .entry(id)
                .or_default()
                .zeroes
                .push(zeroes);
        }
    }

    /// Writes `line` before the line `at`.
    pub(super) fn insert_line(&mut self, at: usize, line: String) {
        self.lines.insert(at, line);
        for zeroes in self
            .written_moves
            .values_mut()
            .flat_map(|written| &mut written.zeroes)
        {
            if zeroes.start >= at {
                *zeroes = zeroes.start + 1..zeroes.end + 1;
            }
        }
    }

    /// Takes out the stores that zero the slots of the static locals: every drop of them was decided
    /// without reading the slot. With debug information they stay, so that a debugger shows an empty
    /// value for a local that has moved.
    pub(super) fn remove_dead_stores(&mut self) {
        if self.globals.drop_plan != DropPlanMode::Static || self.debug_scope.is_some() {
            return;
        }
        let mut dead: Vec<Range<usize>> = std::mem::take(&mut self.written_moves)
            .into_values()
            .flat_map(|written| written.zeroes)
            .filter(|zeroes| !zeroes.is_empty())
            .collect();
        if dead.is_empty() {
            return;
        }
        dead.sort_unstable_by_key(|zeroes| zeroes.start);
        let mut dead = dead.into_iter().peekable();
        let mut line = 0;
        self.lines.retain(|_| {
            while dead.next_if(|zeroes| zeroes.end <= line).is_some() {}
            let keep = dead.peek().is_none_or(|zeroes| line < zeroes.start);
            line += 1;
            keep
        });
    }

    /// In the audit, the local `id` has a new value, or a new part: none of its moves counts any more.
    /// Callers find `id` from the place that they write, not through the plan, which follows only the
    /// static locals: a check that was written while the local was static reads the record again in
    /// the next round of a loop, whatever the emitter has done to the local since.
    fn audit_filled(&mut self, id: usize) {
        if let Some(moves) = self.audited_moves.get(&id).cloned() {
            self.instruction(format!("store i64 0, ptr {moves}"));
        }
    }

    /// In the audit, the body has come to the move `bit` of the local `id`.
    fn audit_move(&mut self, id: usize, bit: u64) {
        if let Some(moves) = self.audited_moves.get(&id).cloned() {
            let before = self.value(format!("load i64, ptr {moves}"));
            let after = self.value(format!("or i64 {before}, {}", bit as i64));
            self.instruction(format!("store i64 {after}, ptr {moves}"));
        }
    }

    /// Traps if the local `id` has moved otherwise than by one of the moves `known`: the plan would
    /// drop what that move has given away.
    fn audit_live(&mut self, id: usize, known: u64) {
        if let Some(moves) = self.audited_moves.get(&id).cloned() {
            let moves = self.value(format!("load i64, ptr {moves}"));
            let others = self.value(format!("and i64 {moves}, {}", !known as i64));
            let live = self.value(format!("icmp eq i64 {others}, 0"));
            self.guard(&live, TrapKind::Assert);
        }
    }

    /// Traps if one of the `moved` parts of the value in `slot` still owns something.
    fn audit_moved(&mut self, slot: &str, ty: &Type, moved: &[Path]) {
        for path in moved {
            let mut pointer = slot.to_owned();
            let mut part = ty.clone();
            for &index in path {
                let field = self.field_slot(&part, index);
                pointer = self.value(format!(
                    "getelementptr inbounds {}, ptr {pointer}, i32 0, i32 {field}",
                    self.ty(&part)
                ));
                part = parts(&part, self.module)
                    .expect("a path names the fields of records and tuples")
                    .swap_remove(index);
            }
            let value = self.value(format!("load {}, ptr {pointer}", self.ty(&part)));
            self.audit_value(&part, &value);
        }
    }

    /// Traps if `value` owns something: `drop_value` finds what it owns, and `audit_empty` takes the
    /// place of each free or release.
    fn audit_value(&mut self, ty: &Type, value: &str) {
        self.auditing = true;
        self.drop_value(ty, value);
        self.auditing = false;
    }

    /// Whether the drop of a value of type `ty` gives up the one thing that its first word points to,
    /// instead of dropping the parts of the value one by one.
    pub(super) fn owns_one_thing(&self, ty: &Type) -> bool {
        let types = self.module.types();
        match ty {
            Type::Tuple(_) | Type::FixedArray(..) => false,
            Type::Union(..) => types.recursive(ty),
            Type::Record(..) => ty.objc_weak_target(&types).is_some() || ty.is_objc_block(&types),
            _ => ty.needs_drop(&types),
        }
    }

    /// In the place of the drop of a value that `owns_one_thing`.
    pub(super) fn audit_empty(&mut self, ty: &Type, value: &str) {
        let llvm = self.ty(ty);
        let pointer = if llvm == "ptr" {
            value.to_owned()
        } else {
            self.value(format!("extractvalue {llvm} {value}, 0"))
        };
        let empty = self.value(match ty {
            // The address in an `ObjC.Weak` or an `ObjC.Block` is an integer.
            Type::Record(..) => format!("icmp eq i64 {pointer}, 0"),
            _ => format!("icmp eq ptr {pointer}, null"),
        });
        self.guard(&empty, TrapKind::Assert);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRELUDE: &str = "\
record Two { left: Vec<i64>, right: Vec<i64>, size: i64 }
def sink :: own Vec<i64> -> i64 = \\taken -> Vec.len (ref taken)
def make :: i64 -> Vec<i64> = \\n -> Vec.of_array [n]
def both :: i64 -> (Vec<i64> * Vec<i64>) = \\n -> (make n, make (n + 1))
";

    /// The plan of `f`, which `source` declares after `PRELUDE`.
    struct Case {
        source: String,
        module: CheckedModule,
        plan: DropPlan,
    }

    impl Case {
        fn new(source: &str) -> Self {
            Self::with_budget(source, last_use::BUDGET)
        }

        fn with_budget(source: &str, budget: usize) -> Self {
            let source = format!("{PRELUDE}{source}\n0\n");
            let module = crate::analyze(&source)
                .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
            let function = module.functions.iter().find(|f| f.name == "f").unwrap();
            let analyze = || {
                DropPlan::with_budget(
                    function,
                    &module,
                    &call_specialization::single_use_locals(&function.body),
                    &LastUses::analyze(function, &module, true),
                    &BTreeSet::new(),
                    budget,
                )
            };
            let plan = analyze();
            assert_eq!(plan, analyze());
            Self {
                source,
                module,
                plan,
            }
        }

        fn function(&self) -> &CheckedFunction {
            let functions = &self.module.functions;
            functions.iter().find(|f| f.name == "f").unwrap()
        }

        fn body(&self) -> &TypedExpr {
            &self.function().body
        }

        fn visit<'a>(&'a self, see: &mut dyn FnMut(&'a TypedExpr)) {
            fn walk<'a>(expression: &'a TypedExpr, see: &mut dyn FnMut(&'a TypedExpr)) {
                see(expression);
                for child in expression.children() {
                    walk(child, see);
                }
            }
            walk(self.body(), see);
        }

        /// The last local of `f` with this name.
        fn local(&self, name: &str) -> usize {
            let parameters = &self.function().parameters;
            let mut found = parameters
                .iter()
                .find(|local| local.name == name)
                .map(|local| local.id);
            self.visit(&mut |expression| {
                let mut see = |local: &Local| {
                    if local.name == name {
                        found = Some(found.unwrap_or(0).max(local.id));
                    }
                };
                match &expression.kind {
                    TypedExprKind::Block { bindings, .. } => {
                        bindings.iter().for_each(|(local, _)| see(local));
                    }
                    TypedExprKind::Match(m) => {
                        for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                            alternative
                                .bindings
                                .iter()
                                .for_each(|(local, _)| see(local));
                        }
                    }
                    _ => {}
                }
            });
            found.unwrap_or_else(|| panic!("no local {name}"))
        }

        /// The subject of the only `match` on a value that is no place.
        fn subject(&self) -> usize {
            let mut found = Vec::new();
            self.visit(&mut |expression| {
                if let TypedExprKind::Match(m) = &expression.kind
                    && !m.value.is_place()
                {
                    found.push(m.local.id);
                }
            });
            assert_eq!(found.len(), 1);
            found[0]
        }

        /// The position of the `nth` occurrence of `text`.
        fn at(&self, text: &str, nth: usize) -> SpanKey {
            let (start, _) = self
                .source
                .match_indices(text)
                .nth(nth)
                .unwrap_or_else(|| panic!("no {text} {nth}"));
            (self.body().span.source, start, start + text.len())
        }

        fn is_static(&self, name: &str) -> bool {
            self.plan.is_static(self.local(name))
        }

        fn moved_at(&self, exit: Exit, name: &str) -> bool {
            let known = self.plan.exits.keys();
            assert!(
                known.clone().any(|known| *known == exit),
                "{exit:?} {known:?}"
            );
            self.plan.moved_at(exit, self.local(name))
        }

        /// Whether the read of `name` in `context` hands over its storage.
        fn dead_after(&self, context: &str, name: &str) -> bool {
            let (_, start, _) = self.at(context, 0);
            let start = start + context.rfind(name).unwrap();
            let mut found = None;
            self.visit(&mut |expression| {
                if matches!(expression.kind, TypedExprKind::Local(_))
                    && (expression.span.start, expression.span.end) == (start, start + name.len())
                {
                    found = Some(self.plan.dead_after(expression));
                }
            });
            found.unwrap_or_else(|| panic!("no read of {name} in {context}"))
        }
    }

    #[test]
    fn a_moved_local_is_moved_at_the_exits_after_the_move() {
        let case =
            Case::new("def f :: own Vec<i64> -> i64 = \\v ->\n    let n = sink v\n    n + 1");
        assert!(case.is_static("v"));
        assert!(case.moved_at(Exit::Tail(case.at("n + 1", 1)), "v"));
        assert!(case.dead_after("n = sink v", "v"));
        let kept = Case::new("def f :: own Vec<i64> -> i64 = \\v -> Vec.len (ref v)");
        assert!(kept.is_static("v"));
        assert!(!kept.moved_at(Exit::Tail(kept.at("Vec.len (ref v)", 0)), "v"));
    }

    #[test]
    fn branches_that_agree_are_static_and_branches_that_differ_are_not() {
        let agree = Case::new(
            "def f :: bool -> own Vec<i64> -> i64 = \\c v ->\n    let n = if c then sink v else sink v + 1\n    n + 2",
        );
        assert!(agree.is_static("v"));
        assert!(agree.moved_at(Exit::Tail(agree.at("n + 2", 0)), "v"));
        assert!(agree.dead_after("then sink v", "v"));
        let differ = Case::new(
            "def f :: bool -> own Vec<i64> -> i64 = \\c v ->\n    let n = if c then sink v else 1\n    n + 2",
        );
        assert!(!differ.is_static("v"));
        assert!(!differ.dead_after("then sink v", "v"));
        // Each branch ends the body: no exit sees both.
        let tail =
            Case::new("def f :: bool -> own Vec<i64> -> i64 = \\c v -> if c then sink v else 1");
        assert!(tail.is_static("v"));
        assert!(tail.moved_at(Exit::Tail(tail.at("sink v", 0)), "v"));
        let guarded = Case::new(
            "def f :: i64 -> own Vec<i64> -> i64 = \\n v ->\n    match n with\n    | 0 -> sink v\n    | 1 -> sink v + 1\n    | _ -> 7",
        );
        assert!(guarded.is_static("v"));
    }

    #[test]
    fn a_branch_that_leaves_the_body_does_not_meet_the_other() {
        let case = Case::new(
            "def f :: bool -> own Vec<i64> -> i64 = \\c v ->\n    if c then return sink v\n    Vec.len (ref v)",
        );
        assert!(case.is_static("v"));
        assert!(case.moved_at(Exit::Jump(case.at("return sink v", 0)), "v"));
        assert!(!case.moved_at(Exit::Tail(case.at("Vec.len (ref v)", 0)), "v"));
        assert!(case.dead_after("return sink v", "v"));
    }

    #[test]
    fn a_loop_must_leave_a_local_as_it_found_it() {
        let refilled = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let mut v = make n\n    let mut total = 0\n    for i in 0 ..< n do\n        total = total + sink v\n        v = make i\n    total",
        );
        assert!(refilled.is_static("v"));
        // The next round assigns to the slot again.
        assert!(!refilled.dead_after("total + sink v", "v"));
        let stopped = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let v = make n\n    let mut total = 0\n    for i in 0 ..< n do\n        if i == 3 then\n            total = sink v\n            break\n    total",
        );
        assert!(!stopped.is_static("v"));
        let inside = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let mut total = 0\n    for i in 0 ..< n do\n        let v = make i\n        if i == 3 then continue\n        total = total + sink v\n    total",
        );
        assert!(inside.is_static("v"));
        assert!(inside.dead_after("total + sink v", "v"));
        assert!(!inside.moved_at(Exit::Jump(inside.at("continue", 0)), "v"));
        assert!(inside.moved_at(Exit::Scope(inside.local("v")), "v"));
    }

    #[test]
    fn a_loop_that_fills_a_moved_local_is_dynamic() {
        let case = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let mut v = make n\n    let mut total = sink v\n    for i in 0 ..< n do v = make i\n    total",
        );
        assert!(!case.is_static("v"));
    }

    #[test]
    fn a_jump_in_the_condition_of_a_loop_leaves_the_loop_around_it() {
        let source = |jump: &str| {
            format!(
                "def f :: i64 -> i64 = \\n ->\n    let mut v = make n\n    let mut total = 0\n    for i in 0 ..< n do\n        while {{ total = total + sink v; if i == 3 then {jump}; false }} do break\n        v = make i\n    total"
            )
        };
        // The `break` comes to the end of the body with `v` moved, the last round with `v` live.
        assert!(!Case::new(&source("break")).is_static("v"));
        // A `return` ends the body there: no exit sees both states.
        let returned = Case::new(&source("return 0"));
        assert!(returned.is_static("v"));
        assert!(returned.moved_at(Exit::Jump(returned.at("return 0", 0)), "v"));
    }

    #[test]
    fn a_jump_records_the_locals_that_it_leaves() {
        let case = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let outer = make n\n    let mut total = sink outer\n    for i in 0 ..< n do\n        let inner = make i\n        total = total + sink inner\n        if i == 3 then break\n        if i == 4 then return 0\n    total",
        );
        let moved = |jump: &str| {
            let exit = Exit::Jump(case.at(jump, 0));
            case.plan.exits[&exit]
                .moved
                .keys()
                .copied()
                .collect::<Vec<_>>()
        };
        let [outer, inner] = ["outer", "inner"].map(|name| case.local(name));
        assert_eq!(moved("break"), [inner]);
        assert_eq!(moved("return 0"), [outer, inner]);
    }

    #[test]
    fn a_local_that_a_try_moves_is_in_doubt_after_an_exception() {
        let case = Case::new(
            "def f :: i32 -> own Vec<i64> -> i64 = \\n v ->\n    let r = try sink v + (@checked n + 1i) as i64 with | e -> e\n    match r with | Result.Ok m -> m | Result.Error _ -> 0",
        );
        assert!(!case.is_static("v"));
        let outside = Case::new(
            "def f :: i32 -> own Vec<i64> -> i64 = \\n v ->\n    let m = sink v\n    let r = try (@checked n + 1i) as i64 with | e -> e\n    match r with | Result.Ok k -> m + k | Result.Error _ -> m",
        );
        assert!(outside.is_static("v"));
    }

    #[test]
    fn a_binding_that_shadows_another_is_its_own_local() {
        let case = Case::new(
            "def f :: own Vec<i64> -> i64 = \\v ->\n    let v = Vec.push_owned 1 v\n    let n = sink v\n    n",
        );
        let outer = case.function().parameters[0].id;
        assert_ne!(outer, case.local("v"));
        assert!(case.plan.is_static(outer) && case.is_static("v"));
        assert!(case.dead_after("push_owned 1 v", "v") && case.dead_after("n = sink v", "v"));
    }

    #[test]
    fn self_tail_calls_leave_with_the_parameters_that_they_passed_on() {
        let case = Case::new(
            "def rec f :: own Two -> i64 -> i64 = \\s n ->\n    if n == 0 then s.size\n    else f ({ s with left = Vec.push_owned n s.left }) (n - 1)",
        );
        let jump = "f ({ s with left = Vec.push_owned n s.left }) (n - 1)";
        assert!(case.is_static("s"));
        assert!(case.moved_at(Exit::Tail(case.at(jump, 0)), "s"));
        assert!(!case.moved_at(Exit::Tail(case.at("s.size", 0)), "s"));
        let mut update = None;
        case.visit(&mut |expression| {
            if matches!(expression.kind, TypedExprKind::RecordUpdate { .. }) {
                update = Some(Exit::Overwrite(key(expression.span)));
            }
        });
        // The new value took `left`, so the update has nothing to drop.
        assert_eq!(
            case.plan.exits[&update.unwrap()].moved[&case.local("s")]
                .keys()
                .collect::<Vec<_>>(),
            [&vec![0]]
        );
    }

    #[test]
    fn the_parts_of_a_value_move_one_by_one() {
        let case = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let (left, right) = both n\n    sink left + sink right",
        );
        let exit = Exit::Tail(case.at("sink left + sink right", 0));
        assert!(case.plan.moved_at(exit, case.subject()));
        assert!(case.moved_at(exit, "left") && case.moved_at(exit, "right"));
        let half =
            Case::new("def f :: i64 -> i64 = \\n ->\n    let (left, _) = both n\n    sink left");
        let exit = Exit::Tail(half.at("sink left", 0));
        assert!(half.plan.is_static(half.subject()));
        assert!(!half.plan.moved_at(exit, half.subject()));
        assert_eq!(
            half.plan.exits[&exit].moved[&half.subject()]
                .keys()
                .collect::<Vec<_>>(),
            [&vec![0]]
        );
        // The payload moves in one arm, and the other arm has a case that owns nothing: the union has
        // moved on every path, where the arms meet or not.
        let payload = Case::new(
            "def f :: own Maybe<Vec<i64>> -> i64 = \\m -> match m with | Maybe.Some v -> sink v | Maybe.None -> 0",
        );
        assert!(payload.is_static("m") && payload.is_static("v"));
        let joined = Case::new(
            "def f :: own Maybe<Vec<i64>> -> i64 = \\m ->\n    let n = match m with | Maybe.Some v -> sink v | Maybe.None -> 0\n    n + 1",
        );
        assert!(joined.is_static("m"));
        // Where an arm may still find the payload in it, the arms that meet do not agree on it.
        let rest = Case::new(
            "def f :: own Maybe<Vec<i64>> -> i64 = \\m ->\n    let n = match m with | Maybe.Some v -> sink v | _ -> 0\n    n + 1",
        );
        assert!(!rest.is_static("m") && rest.is_static("v"));
    }

    /// The union that a pattern takes apart in a field of a local is an owner of its payload only: a
    /// case that owns nothing leaves nothing to drop, so the parts that every other arm moves have
    /// all moved on every path.
    #[test]
    fn a_case_that_owns_nothing_has_moved_like_the_payload_that_the_other_arms_take() {
        let moved = Case::new(
            "record Holder { slot: Maybe<Vec<i64>>, rest: Vec<i64> }\ndef f :: own Holder -> i64 = \\h ->\n    match h.slot with\n    | Maybe.Some v -> sink v + sink h.rest\n    | Maybe.None -> sink h.rest",
        );
        assert!(moved.is_static("h"));
        let exit = Exit::Tail(moved.at("sink v + sink h.rest", 0));
        assert!(moved.moved_at(exit, "h"));
        let exit = Exit::Tail(moved.at("sink h.rest", 1));
        assert!(moved.moved_at(exit, "h"));
        let joined = Case::new(
            "record Holder { slot: Maybe<Vec<i64>>, rest: Vec<i64> }\ndef f :: own Holder -> i64 = \\h ->\n    let total = match h.slot with\n        | Maybe.Some v -> sink v + sink h.rest\n        | Maybe.None -> sink h.rest\n    total + 1",
        );
        assert!(joined.is_static("h"));
        let exit = Exit::Tail(joined.at("total + 1", 0));
        assert!(joined.moved_at(exit, "h"));
        // An arm that leaves the payload where it is has not moved it, and the join does not say it has.
        let kept = Case::new(
            "record Holder { slot: Maybe<Vec<i64>>, rest: Vec<i64> }\ndef f :: own Holder -> i64 = \\h ->\n    let n = match h.slot with\n        | Maybe.Some v -> sink v + sink h.rest\n        | _ -> sink h.rest\n    n + 1",
        );
        assert!(!kept.is_static("h"));
        // A payload that the arms of a union with two cases take is all there is to move.
        let both = Case::new(
            "union Either = Left of Vec<i64> | Right of Vec<i64>\ndef f :: own Either -> i64 = \\e ->\n    match e with\n    | Left v -> sink v\n    | Right v -> sink v + 1",
        );
        assert!(both.is_static("e"));
    }

    #[test]
    fn an_assignment_ends_what_a_read_handed_over() {
        let case = Case::new(
            "def f :: i64 -> i64 = \\n ->\n    let mut v = make n\n    let first = sink v\n    v = make 2\n    first + sink v",
        );
        assert!(case.is_static("v"));
        assert!(case.moved_at(Exit::Overwrite(case.at("v = make 2", 0)), "v"));
        assert!(!case.dead_after("first = sink v", "v"));
        assert!(case.dead_after("first + sink v", "v"));
    }

    #[test]
    fn copies_stay_and_live_flags_keep_their_storage() {
        let copied = Case::new(
            "def f :: own [i64] -> i64 = \\xs ->\n    let first = Array.len xs\n    let ys = xs\n    first + xs.length + ys.length",
        );
        assert!(copied.is_static("xs"));
        let tail = Exit::Tail(copied.at("first + xs.length + ys.length", 0));
        assert!(!copied.moved_at(tail, "xs"));
        let flagged = Case::new(
            "record Token { id: i64 }\ninstance Drop<Token> { fn drop _t = () }\ndef f :: own Token -> own (Token * i64) -> own Vec<Token> -> i64 = \\t pair many -> t.id",
        );
        assert!(!flagged.is_static("t") && !flagged.is_static("pair"));
        assert!(flagged.is_static("many"));
    }

    #[test]
    fn a_body_past_the_budget_or_the_depth_has_no_plan() {
        let source = "def f :: own Vec<i64> -> i64 = \\v -> sink v";
        assert!(Case::new(source).is_static("v"));
        assert_eq!(Case::with_budget(source, 1).plan, DropPlan::default());
    }

    #[test]
    fn a_call_moves_the_function_value_at_its_last_use() {
        let twice = Case::new(
            "def f :: own (i64 -> i64) -> i64 = \\g ->\n    let n = g 1\n    if n > 9 then return n\n    let m = g 2\n    n + m",
        );
        assert!(twice.is_static("g"));
        assert!(!twice.moved_at(Exit::Jump(twice.at("return n", 0)), "g"));
        assert!(twice.moved_at(Exit::Tail(twice.at("n + m", 0)), "g"));
        let repeated = Case::new(
            "def f :: own (i64 -> i64) -> i64 = \\g ->\n    let mut n = 0\n    for i in 0 ..< 3 do n = n + g i\n    n + 1",
        );
        assert!(repeated.is_static("g"));
        assert!(!repeated.moved_at(Exit::Tail(repeated.at("n + 1", 1)), "g"));
        let skipped = Case::new(
            "def f :: bool -> own (i64 -> i64) -> i64 = \\c g ->\n    let n = if c then g 1 else 2\n    n + 1",
        );
        assert!(!skipped.is_static("g"));
        // Only the called field has moved: the rest of the record drops.
        let field = Case::new(
            "record Both { g: i64 -> i64, data: [i64] }\ndef f :: own Both -> i64 = \\b ->\n    let n = b.data[0] + b.g 1\n    n + 1",
        );
        assert!(field.is_static("b"));
        let exit = Exit::Tail(field.at("n + 1", 1));
        assert!(!field.moved_at(exit, "b"));
        let moved = &field.plan.exits[&exit].moved[&field.local("b")];
        assert_eq!(moved.keys().collect::<Vec<_>>(), [&vec![0]]);
    }

    #[test]
    fn reads_and_exits_that_share_a_position_make_their_locals_dynamic() {
        let case =
            Case::new("def f :: bool -> own Vec<i64> -> i64 = \\c v -> if c then sink v else 1");
        let mut module = case.module;
        let function = module.functions.iter_mut().find(|f| f.name == "f").unwrap();
        let TypedExprKind::If {
            then_branch,
            else_branch,
            ..
        } = &mut function.body.kind
        else {
            panic!("if")
        };
        else_branch.span = then_branch.span;
        let function = module.functions.iter().find(|f| f.name == "f").unwrap();
        let plan = DropPlan::analyze(
            function,
            &module,
            &BTreeSet::new(),
            &LastUses::default(),
            &BTreeSet::new(),
        );
        assert!(!plan.is_static(function.parameters[1].id));
    }

    /// Whether the local `taker` may be made in the storage of the local `old`.
    fn vacant(case: &Case, old: &str, taker: &str) -> bool {
        let (old, taker) = (case.local(old), case.local(taker));
        case.plan.moved_before(old, taker).is_some()
    }

    #[test]
    fn a_new_value_may_take_the_storage_of_a_local_that_has_moved_as_a_whole() {
        let eat = "def eat :: own Two -> i64 = \\t -> t.size\n";
        let whole = Case::new(&format!(
            "{eat}def f :: own Two -> i64 = \\old ->\n    let n = eat old\n    let next = Two {{ left: make n, right: make n, size: n }}\n    next.size"
        ));
        assert!(vacant(&whole, "old", "next"));
        // Where only some paths move it, or only some of its parts, the storage has more in it.
        let some = Case::new(&format!(
            "{eat}def f :: bool -> own Two -> i64 = \\c old ->\n    let n = if c then eat old else 1\n    let next = Two {{ left: make n, right: make n, size: n }}\n    next.size"
        ));
        assert!(!vacant(&some, "old", "next"));
        let before = Case::new(
            "def f :: own Two -> i64 = \\old ->\n    let next = Two { left: make 1, right: make 2, size: 3 }\n    next.size + old.size",
        );
        assert!(!vacant(&before, "old", "next"));
    }

    #[test]
    fn a_new_value_may_not_take_the_storage_of_a_local_whose_copy_fields_can_be_read() {
        // Everything that `old` owns has moved, but `old.size` is there: the new value would write over it.
        let parts = Case::new(
            "def f :: own Two -> i64 = \\old ->\n    let next = Two { left: old.left, right: old.right, size: 7 }\n    old.size + next.size",
        );
        assert!(parts.is_static("old"));
        assert!(!vacant(&parts, "old", "next"));
        // The same without a read of the Copy field after it: the parts are still moved one by one.
        let unread = Case::new(
            "def f :: own Two -> i64 = \\old ->\n    let next = Two { left: old.left, right: old.right, size: old.size + 1 }\n    next.size",
        );
        assert!(!vacant(&unread, "old", "next"));
    }

    #[test]
    fn a_new_value_may_not_take_the_storage_of_a_local_that_is_assigned_later() {
        let eat = "def eat :: own Two -> i64 = \\t -> t.size\n";
        let case = Case::new(&format!(
            "{eat}def f :: own Two -> i64 = \\mut old ->\n    let n = eat old\n    let next = Two {{ left: make n, right: make n, size: n }}\n    old = Two {{ left: make 1, right: make 2, size: 3 }}\n    next.size + old.size"
        ));
        assert!(case.is_static("old"));
        assert!(!vacant(&case, "old", "next"));
    }

    #[test]
    fn unreachable_moves_do_not_hand_their_slot_over() {
        let after_continue = Case::new(
            "def f :: i64 -> own Vec<i64> -> i64 = \\n v ->\n    let mut total = 0\n    for i in 1 ..= n do\n        let w = if i == 2 then { continue; v } else Vec.empty()\n        total = total + Vec.len (ref w)\n    total + Vec.len (ref v)",
        );
        assert!(after_continue.is_static("v"));
        assert!(!after_continue.dead_after("continue; v", "v"));
        let after_wildcard = Case::new(
            "def f :: i64 -> own Vec<i64> -> i64 = \\n v ->\n    let w = match n with\n        | k -> Vec.push_owned k (Vec.empty())\n        | _ -> v\n    Vec.len (ref w) + Vec.len (ref v)",
        );
        assert!(after_wildcard.is_static("v"));
        assert!(!after_wildcard.dead_after("_ -> v", "v"));
        let reachable = Case::new(
            "def f :: bool -> own Vec<i64> -> i64 = \\c v ->\n    let w = if c then Vec.push_owned 1 v else v\n    Vec.len (ref w)",
        );
        assert!(reachable.is_static("v"));
        assert!(reachable.dead_after("else v", "v"));
    }
}
