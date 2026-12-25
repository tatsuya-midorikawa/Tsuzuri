//! Owned aggregates keep their slot inside a function (PR63).
//!
//! An aggregate SSA value of an owned record, tuple, union or fixed-length array is copied whole
//! wherever it goes, and LLVM takes such a value apart only while it goes through an `alloca`: the
//! `phi` in which branches or the rounds of a self tail call meet stays a `phi` of all of it. A value
//! of more than 32 bytes that needs a drop (`facts::stays_in_slot`) therefore moves without one:
//!
//! - **A new local takes over the slot of the local that it takes its value from** (`free_slot`,
//!   `leave_in_slot`): `let b = a`, `let b = { a with f = x }`, an element of a tuple that a pattern
//!   takes apart at once, and what a pattern takes out of the subject of its `match`.
//! - **Branches meet in a slot** (`store`): every branch writes its value there. Where one of them
//!   only passes on a local that has moved in all of them, the slot is the one of that local, and this
//!   branch has nothing to write.
//! - **A parameter of a self tail call has one slot for all rounds** (`homes`): the entry block
//!   writes it once, and a round writes it only if the next one gets another value.
//!
//! # Why the slot is free
//!
//! The drop plan (PR62) knows where a local has moved on every path and whether anything uses its
//! slot after that (`DropPlan::dead_after`). Only such a local gives its slot away. Both locals then
//! have the slot in their scopes, and at each exit the plan says which of them still has the value.
//! That leaves the giver without the zero store that a dynamic local needs. So where the emitter finds
//! that the plan does not hold for a giver after all (`make_dynamic`), it writes the body again without
//! any of this (`FunctionEmitter::emit`).
//!
//! A slot in which branches meet gets its value when the whole value of the branch has been
//! evaluated, since the local that had the slot is in use until then, and no other local takes the slot
//! over inside the branches (`meeting_slots`).
//!
//! The local that takes a slot over is static too (`slot_to_take`), so nobody zeroes a slot that has
//! changed hands, or looks into it to find out what there is to drop.
//!
//! With debug information every binding keeps a slot of its own (G16 D7), and the modes `off` and
//! `audit` of the drop plan write what they wrote before: nothing here applies to them.

use super::control::Arms;
use super::drop_plan::{DropPlanMode, Owned};
use super::inplace::Held;
use super::*;
use crate::check::{PatternStep, TypedMatchArm};

/// A slot that takes a value.
#[derive(Clone, Debug)]
pub(super) struct Slot {
    pub(super) name: String,
    /// Whether it is the slot of a local that one of the branches moves.
    pub(super) given: bool,
}

impl Slot {
    pub(super) fn new(name: String) -> Self {
        Self { name, given: false }
    }
}

/// Where the value of an expression goes.
#[derive(Debug)]
pub(super) enum Storage {
    Whole(Slot),
    /// A slot for each element of a tuple; `None` where the only expression that writes the tuple
    /// still has to choose it.
    Parts(Vec<Option<Slot>>),
}

/// The expressions that the value of `expression` comes from, through blocks and branches.
fn sources<'e>(expression: &'e TypedExpr, found: &mut Vec<&'e TypedExpr>) {
    match &expression.kind {
        TypedExprKind::Block { result, .. } => sources(result, found),
        TypedExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            sources(then_branch, found);
            sources(else_branch, found);
        }
        TypedExprKind::Match(m) => m.arms.iter().for_each(|arm| sources(&arm.body, found)),
        _ => found.push(expression),
    }
}

/// Whether branches meet in the value of `expression`.
fn branches(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Block { result, .. } => branches(result),
        TypedExprKind::If { .. } | TypedExprKind::Match(_) => true,
        _ => false,
    }
}

/// Whether `expression` names the local `id` only through the fields of its value.
fn takes_fields(expression: &TypedExpr, id: usize) -> bool {
    match &expression.kind {
        TypedExprKind::Local(local) => *local != id,
        TypedExprKind::Field(value, _) if matches!(value.kind, TypedExprKind::Local(_)) => true,
        _ => expression
            .children()
            .into_iter()
            .all(|child| takes_fields(child, id)),
    }
}

/// What `FunctionEmitter::specialized` has set, to write a body for a second time.
pub(super) struct Again {
    symbol: String,
    borrowed_worker: bool,
    borrowed_locals: BTreeSet<usize>,
    known_closures: BTreeMap<usize, ClosureTarget>,
    known_field_closures: BTreeMap<(usize, Vec<usize>), ClosureTarget>,
    borrowed_field_paths: BTreeMap<usize, Vec<Vec<usize>>>,
    owned_callback_captures: BTreeMap<(usize, Vec<usize>), (ClosureTarget, Vec<usize>)>,
    refusals_len: usize,
}

impl Again {
    pub(super) fn new(emitter: &FunctionEmitter<'_, '_>) -> Self {
        Self {
            symbol: emitter.symbol.clone(),
            borrowed_worker: emitter.borrowed_worker,
            borrowed_locals: emitter.borrowed_locals.clone(),
            known_closures: emitter.known_closures.clone(),
            known_field_closures: emitter.known_field_closures.clone(),
            borrowed_field_paths: emitter.borrowed_field_paths.clone(),
            owned_callback_captures: emitter.owned_callback_captures.clone(),
            refusals_len: emitter.specializations.refusals.len(),
        }
    }

    /// Whether the body that `emitter` has written is wrong: a local whose slot another one has needs
    /// a drop of its own after all.
    pub(super) fn needed(emitter: &FunctionEmitter<'_, '_>) -> bool {
        #[cfg(test)]
        if tests::FAILS.get() && emitter.hands_over {
            return true;
        }
        emitter.plan_failed
    }

    /// The body of `emitter`, in which every local keeps a slot of its own.
    pub(super) fn emit(self, emitter: FunctionEmitter<'_, '_>) -> String {
        emitter.specializations.refusals.truncate(self.refusals_len);
        let mut again = FunctionEmitter::new(
            emitter.module,
            emitter.function,
            emitter.function_id,
            emitter.builtins,
            emitter.intrinsics,
            emitter.globals,
            emitter.specializations,
        );
        again.hands_over = false;
        again.symbol = self.symbol;
        again.borrowed_worker = self.borrowed_worker;
        again.borrowed_locals = self.borrowed_locals;
        again.known_closures = self.known_closures;
        again.known_field_closures = self.known_field_closures;
        again.borrowed_field_paths = self.borrowed_field_paths;
        again.owned_callback_captures = self.owned_callback_captures;
        again.emit()
    }
}

/// Which parameter each local may hold the value of, in the slot of the parameter.
#[derive(Clone)]
struct Origins(BTreeMap<usize, usize>);

impl Origins {
    fn bind(&mut self, local: usize, origin: Option<usize>) {
        if let Some(origin) = origin {
            self.0.insert(local, origin);
        }
    }
}

impl FunctionEmitter<'_, '_> {
    /// The read that takes the value of `expression` out of a local, if the value is that of the local,
    /// an update of it, or what a call leaves in the storage of it (PR64).
    pub(super) fn taken_read<'e>(&self, expression: &'e TypedExpr) -> &'e TypedExpr {
        match &expression.kind {
            TypedExprKind::RecordUpdate { base, .. } => self.taken_read(base),
            TypedExprKind::Call(..) | TypedExprKind::Binary(BinaryOp::Pipe, ..) => self
                .updated_argument(expression, None)
                .map_or(expression, |argument| self.taken_read(argument)),
            _ => expression,
        }
    }

    /// The parameter whose value `expression` may pass on or update.
    fn origin(&self, expression: &TypedExpr, origins: &Origins) -> Option<usize> {
        let mut found = Vec::new();
        sources(expression, &mut found);
        found
            .into_iter()
            .find_map(|source| match self.taken_read(source).kind {
                TypedExprKind::Local(id) => origins.0.get(&id).copied(),
                _ => None,
            })
    }

    /// The parameters whose value a round of a self tail call may pass on to the next one where it is.
    /// A parameter that gets a value from elsewhere in every round would only be copied twice if it had
    /// a slot of its own.
    pub(super) fn parameters_passed_on(&self) -> BTreeSet<usize> {
        let parameters = self.function.parameters.iter().enumerate();
        let origins: BTreeMap<_, _> = parameters
            .filter(|(_, parameter)| self.stays_in_slot(&parameter.ty))
            .map(|(index, parameter)| (parameter.id, index))
            .collect();
        let mut passed_on = BTreeSet::new();
        if self.has_loop_prologue && !origins.is_empty() {
            self.passes_parameters(&self.function.body, Origins(origins), &mut passed_on);
        }
        passed_on
    }

    /// Follows the tail position `expression` to the self tail calls in it.
    fn passes_parameters(
        &self,
        expression: &TypedExpr,
        mut origins: Origins,
        passed_on: &mut BTreeSet<usize>,
    ) {
        let mut pass = |arguments: &[TypedExpr], origins: &Origins| {
            passed_on.extend(
                (0..arguments.len())
                    .filter(|&index| self.origin(&arguments[index], origins) == Some(index)),
            );
        };
        match &expression.kind {
            TypedExprKind::Block { bindings, result } => {
                for (local, value) in bindings {
                    origins.bind(local.id, self.origin(value, &origins));
                }
                self.passes_parameters(result, origins, passed_on);
            }
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.passes_parameters(then_branch, origins.clone(), passed_on);
                self.passes_parameters(else_branch, origins, passed_on);
            }
            TypedExprKind::Match(m) => {
                let mut subjects = Vec::new();
                sources(&m.value, &mut subjects);
                for arm in &m.arms {
                    let mut origins = origins.clone();
                    for (binding, projection) in &arm.alternatives[0].bindings {
                        let TypedExprKind::Field(value, index) = &projection.kind else {
                            continue;
                        };
                        if matches!(value.kind, TypedExprKind::Local(id) if id == m.local.id) {
                            let origin = subjects.iter().find_map(|subject| {
                                let part = match &subject.kind {
                                    TypedExprKind::Tuple(elements) => &elements[*index],
                                    _ => self.updated_argument(subject, Some(*index))?,
                                };
                                self.origin(part, &origins)
                            });
                            origins.bind(binding.id, origin);
                        }
                    }
                    self.passes_parameters(&arm.body, origins, passed_on);
                }
            }
            TypedExprKind::Call(..) | TypedExprKind::Binary(BinaryOp::Pipe, ..)
                if self.is_self_expr(expression) =>
            {
                let arguments = match &expression.kind {
                    TypedExprKind::Call(_, arguments) => arguments.as_slice(),
                    TypedExprKind::Binary(BinaryOp::Pipe, argument, _) => {
                        std::slice::from_ref(argument.as_ref())
                    }
                    _ => unreachable!(),
                };
                pass(arguments, &origins);
            }
            _ => {}
        }
    }

    /// Whether this body keeps owned aggregates in their slots.
    pub(super) fn keeps_slots(&self) -> bool {
        self.hands_over
            && self.globals.drop_plan == DropPlanMode::Static
            && self.debug_scope.is_none()
    }

    pub(super) fn stays_in_slot(&self, ty: &Type) -> bool {
        self.keeps_slots() && facts::stays_in_slot(ty, self.module)
    }

    /// The slot of the local whose value `expression` moves or updates, if nothing uses the slot
    /// after that. An exception leaves no such slot alone, so there is none inside a `try`.
    pub(super) fn free_slot(&self, expression: &TypedExpr) -> Option<String> {
        if !self.keeps_slots()
            || !self.try_targets.is_empty()
            || self.packed_layout(&expression.ty).is_some()
        {
            return None;
        }
        match &expression.kind {
            TypedExprKind::Local(_) if self.drop_plan.dead_after(expression) => {
                self.movable_local_slot(expression)
            }
            // The fields are evaluated before a local moves, but after any other base.
            TypedExprKind::RecordUpdate { base, fields }
                if matches!(base.kind, TypedExprKind::Local(_))
                    || !fields
                        .iter()
                        .any(|(_, field)| Self::expr_contains_jump(field)) =>
            {
                self.free_slot(base)
            }
            TypedExprKind::Call(..) | TypedExprKind::Binary(BinaryOp::Pipe, ..) => {
                self.slot_given_back(expression, None)
            }
            _ => None,
        }
    }

    /// `free_slot` for the local `taker`, or for a value that no local gets; the slot in which the
    /// branches meet is for neither. Only a static local takes a slot over. A dynamic one zeroes its
    /// slot and drops what it finds there, and LLVM sees that this is nothing only in a slot that it
    /// takes apart, which the slot that a call has written is not.
    fn slot_to_take(&self, expression: &TypedExpr, taker: Option<usize>) -> Option<String> {
        self.free_slot(expression).filter(|slot| {
            !self.meeting_slots.contains(slot)
                && taker.is_none_or(|taker| self.drop_plan.is_static(taker))
        })
    }

    /// Leaves the value of `expression` in `slot`, its `free_slot`, for whoever owns the slot next.
    pub(super) fn leave_in_slot(&mut self, expression: &TypedExpr, slot: &str) {
        if let Some((call, convention)) = self.call_by_convention(expression) {
            let place = Slot::new(slot.to_owned());
            self.call_for_parts(&call, &convention, &[Some(place)]);
            return;
        }
        let mut read = expression;
        if let TypedExprKind::RecordUpdate { base, fields } = &expression.kind {
            read = base;
            if !matches!(base.kind, TypedExprKind::Local(_)) {
                self.leave_in_slot(base, slot);
            }
            self.update_record_slot_in_place(expression, base, slot, fields);
            if !matches!(base.kind, TypedExprKind::Local(_)) {
                return;
            }
        }
        self.note_moved(read, self.lines.len());
        self.give_away(read);
        self.moved_slots.remove(slot);
    }

    /// Notes that the slot of the local `read` goes to another one, on the paths that the plan says.
    fn give_away(&mut self, read: &TypedExpr) {
        let TypedExprKind::Local(id) = read.kind else {
            unreachable!("only a local has a slot to give")
        };
        self.giver(id);
    }

    /// `give_away` for a field of a local.
    pub(super) fn give_away_part(&mut self, read: &TypedExpr) {
        let (root, _) = call_specialization::field_root(read).expect("a field of a local moves");
        self.giver(root);
    }

    /// Notes that the slot of the local `id` goes to another one after `moves`, the bits of those that
    /// the plan names.
    pub(super) fn giver_after(&mut self, id: usize, moves: u64) {
        self.giver(id);
        self.plan_failed |= !self.has_written(id, moves);
    }

    fn giver(&mut self, id: usize) {
        self.givers.insert(id);
        self.plan_failed |= !self.drop_plan.is_static(id);
    }

    /// The slot that holds the value of `expression` for the new local `taker`, and the stack parts
    /// that the value may have; `None` if the value is better made as an SSA value. `at_end` if the
    /// block of the local is at the end of the body.
    pub(super) fn value_in_slot(
        &mut self,
        expression: &TypedExpr,
        taker: usize,
        at_end: bool,
    ) -> Option<(String, Vec<Frame>)> {
        if !self.stays_in_slot(&expression.ty) {
            return None;
        }
        if let Some(slot) = self.slot_to_take(expression, Some(taker)) {
            self.leave_in_slot(expression, &slot);
            return Some((slot, Vec::new()));
        }
        if let Some((call, convention)) = self.call_by_convention(expression) {
            let slot = self.new_slot(&expression.ty);
            self.call_into(&call, &convention, &slot);
            return Some((slot.name, Vec::new()));
        }
        if at_end && let Some(home) = self.value_in_vacant_storage(expression, taker) {
            return Some((home, Vec::new()));
        }
        branches(expression).then(|| {
            let framed = self.reserve_frame(expression);
            self.meet_in_slot(expression, framed, Some(taker))
        })
    }

    /// Evaluates `expression`, in whose value branches meet, through a slot for the local `taker`, if
    /// one gets the value. `framed` values may have parts in this frame.
    pub(super) fn meet_in_slot(
        &mut self,
        expression: &TypedExpr,
        framed: bool,
        taker: Option<usize>,
    ) -> (String, Vec<Frame>) {
        let mut storage = Storage::Whole(self.meeting_slot(expression, taker));
        let frames = self.store(expression, &mut storage, framed);
        let Storage::Whole(slot) = storage else {
            unreachable!()
        };
        self.meeting_slots.remove(&slot.name);
        (slot.name, frames)
    }

    /// A slot for the whole value of `expression`, which the branches write.
    fn meeting_slot(&mut self, expression: &TypedExpr, taker: Option<usize>) -> Slot {
        let mut found = Vec::new();
        sources(expression, &mut found);
        self.given_slot(found.into_iter(), taker)
            .unwrap_or_else(|| self.new_slot(&expression.ty))
    }

    /// The slot that one of `values`, what the branches give, can leave its value in, and which no
    /// other local takes over until the branches meet.
    fn given_slot<'e>(
        &mut self,
        mut values: impl Iterator<Item = &'e TypedExpr>,
        taker: Option<usize>,
    ) -> Option<Slot> {
        let (value, name) =
            values.find_map(|value| Some((value, self.slot_to_take(value, taker)?)))?;
        self.give_away(self.taken_read(value));
        self.meeting_slots.insert(name.clone());
        Some(Slot { name, given: true })
    }

    fn new_slot(&mut self, ty: &Type) -> Slot {
        let align = storage_layout(ty, self.module).1;
        Slot::new(self.slot_aligned(ty, align))
    }

    /// A slot of its own that has the value `held`: the one where it is, or a new one.
    fn adopt(&mut self, ty: &Type, held: Held) -> Slot {
        if let Held::Slot { name, .. } = held {
            return Slot::new(name);
        }
        let slot = self.new_slot(ty);
        self.store_held(ty, held, &slot.name);
        slot
    }

    /// Evaluates `expression` into `storage`, which owns the value from then on, and returns the stack
    /// parts that the value may have.
    pub(super) fn store(
        &mut self,
        expression: &TypedExpr,
        storage: &mut Storage,
        framed: bool,
    ) -> Vec<Frame> {
        let previous = std::mem::replace(&mut self.current_span, expression.span);
        let base = self.temporaries.len();
        let frames = match &expression.kind {
            TypedExprKind::Block { bindings, result } if self.stays_in_slot(&expression.ty) => {
                self.scopes.push(Vec::new());
                let created_virtual = self.bind_with_next(bindings, Some(result));
                let frames = self.store(result, storage, framed);
                for id in created_virtual {
                    self.virtual_concats.remove(&id);
                }
                let scope = self.scopes.pop().unwrap();
                self.drop_scope(&scope);
                frames
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } if self.stays_in_slot(&expression.ty) => {
                let alternatives = usize::from(framed);
                let [(mut frames, _), (others, _)] =
                    self.meet_branches(condition, then_branch, else_branch, |this, branch| {
                        this.unmarked_frames += alternatives;
                        let frames = this.store(branch, storage, framed);
                        this.unmarked_frames -= alternatives;
                        frames
                    });
                frames.extend(others);
                frames
            }
            TypedExprKind::Match(m) if self.stays_in_slot(&expression.ty) => {
                let mut frames = Vec::new();
                self.match_expression(
                    &m.local,
                    &m.value,
                    &m.arms,
                    &expression.ty,
                    Arms::Store {
                        storage,
                        framed,
                        frames: &mut frames,
                    },
                );
                frames
            }
            _ => match storage {
                Storage::Whole(slot) => {
                    let slot = slot.clone();
                    self.store_whole(expression, &slot, framed)
                }
                Storage::Parts(parts) => self.store_parts(expression, parts, framed),
            },
        };
        self.temporaries.truncate(base);
        self.current_span = previous;
        frames
    }

    /// The value of `expression` as an SSA value.
    fn evaluate(&mut self, expression: &TypedExpr, framed: bool) -> (String, Vec<Frame>) {
        if framed {
            self.frame_inner(expression)
        } else {
            (self.expression(expression), Vec::new())
        }
    }

    fn store_value(&mut self, ty: &Type, value: &str, slot: &str) {
        self.instruction(format!("store {} {value}, ptr {slot}", self.ty(ty)));
        self.forget_temporary(value);
        self.moved_slots.remove(slot);
    }

    /// Whether `expression` is a record or a tuple whose fields can go to their places one by one: no
    /// jump leaves some of them behind without an owner.
    pub(super) fn stored_by_field(&self, expression: &TypedExpr) -> bool {
        self.try_targets.is_empty()
            && match &expression.kind {
                TypedExprKind::Record(fields) => {
                    self.packed_layout(&expression.ty).is_none()
                        && !fields
                            .iter()
                            .any(|(_, field)| Self::expr_contains_jump(field))
                }
                TypedExprKind::Tuple(elements) => !elements.iter().any(Self::expr_contains_jump),
                _ => false,
            }
    }

    /// Evaluates `expression`, which has no branches, into `slot`.
    fn store_whole(&mut self, expression: &TypedExpr, slot: &Slot, framed: bool) -> Vec<Frame> {
        let ty = &expression.ty;
        if let Some(source) = self.free_slot(expression)
            && (source == slot.name || self.stays_in_slot(ty))
        {
            self.leave_in_slot(expression, &source);
            if source != slot.name {
                self.copy_slot_bytes(ty, &slot.name, &source);
                self.moved_slots.remove(&slot.name);
            }
            return Vec::new();
        }
        if let Some((call, convention)) = self.call_by_convention(expression) {
            self.call_into(&call, &convention, slot);
            return Vec::new();
        }
        // The local that gave the slot may be in use until the value has been evaluated.
        if !slot.given {
            if self.stores_call(expression) {
                self.emit_expr_into_sret(expression, &slot.name);
                return Vec::new();
            }
            if self.stays_in_slot(ty) {
                if self.move_bytes(expression, &slot.name) {
                    return Vec::new();
                }
                if self.stored_by_field(expression) {
                    return self.store_fields(expression, &slot.name, framed);
                }
                if let Some((case_id, payload)) = self.stored_payload(expression) {
                    let area = self.payload_pointer_for_case(ty, &slot.name, case_id);
                    self.store(payload, &mut Storage::Whole(Slot::new(area)), false);
                    self.store_tag(ty, case_id, &slot.name);
                    self.moved_slots.remove(&slot.name);
                    return Vec::new();
                }
            }
        }
        let (value, frames) = self.evaluate(expression, framed);
        self.store_value(ty, &value, &slot.name);
        frames
    }

    /// Moves the value of the place `expression`, a local or a field of one, to `dest` without an SSA
    /// value. `false` if a read of it does more than move what it finds there.
    fn move_bytes(&mut self, expression: &TypedExpr, dest: &str) -> bool {
        let Some((root, _)) = call_specialization::field_root(expression) else {
            return false;
        };
        let source = if matches!(expression.kind, TypedExprKind::Local(_)) {
            self.movable_local_slot(expression)
        } else if self.moves_bytes(expression, root) {
            Some(self.place(expression))
        } else {
            None
        };
        let Some(source) = source else {
            return false;
        };
        self.copy_slot_bytes(&expression.ty, dest, &source);
        let zeroed = self.lines.len();
        self.zero_slot_fields(&expression.ty, &source);
        self.note_moved(expression, zeroed);
        if self.try_targets.is_empty() && matches!(expression.kind, TypedExprKind::Local(_)) {
            self.moved_slots.insert(source);
        }
        self.moved_slots.remove(dest);
        true
    }

    /// Whether taking the value of `expression`, a field in the local `root`, moves its bytes.
    pub(super) fn moves_bytes(&self, expression: &TypedExpr, root: usize) -> bool {
        self.is_place(expression)
            && self.locals.contains_key(&root)
            && !self.borrowed_locals.contains(&root)
            && !self.borrowed_field_paths.contains_key(&root)
            && !self.clones_on_take(expression)
            && self.frame_of_place(expression).is_empty()
    }

    /// The case and the payload of the union that `expression` constructs, if the payload goes to its
    /// place in the union directly.
    pub(super) fn stored_payload<'e>(
        &self,
        expression: &'e TypedExpr,
    ) -> Option<(usize, &'e TypedExpr)> {
        match &expression.kind {
            TypedExprKind::Construct {
                case_id,
                payload: Some(payload),
                ..
            } if self.stays_in_slot(&expression.ty)
                && self.stays_in_slot(&payload.ty)
                && drop_flag(&expression.ty, self.module).is_none() =>
            {
                Some((*case_id, payload))
            }
            _ => None,
        }
    }

    /// Whether `expression` is a call that writes its result where its caller wants it (PR57).
    pub(super) fn stores_call(&self, expression: &TypedExpr) -> bool {
        call_specialization::as_saturated_direct_call(expression, self.module)
            .is_some_and(|call| self.can_direct_sret_call(&call))
    }

    /// Evaluates the fields of the record or tuple `expression` where they stay.
    fn store_fields(&mut self, expression: &TypedExpr, slot: &str, framed: bool) -> Vec<Frame> {
        let fields: Vec<(usize, &TypedExpr)> = match &expression.kind {
            TypedExprKind::Record(fields) => fields
                .iter()
                .map(|(index, field)| (*index, field))
                .collect(),
            TypedExprKind::Tuple(elements) => elements.iter().enumerate().collect(),
            _ => unreachable!("only a record or a tuple is stored by field"),
        };
        let ty = self.ty(&expression.ty);
        let mut frames = BTreeMap::new();
        for (index, field) in fields {
            let position = self.field_slot(&expression.ty, index);
            let pointer = self.value(format!(
                "getelementptr inbounds {ty}, ptr {slot}, i32 0, i32 {position}"
            ));
            let field_frames = self.store(field, &mut Storage::Whole(Slot::new(pointer)), framed);
            if !field_frames.is_empty() {
                frames.insert(index, field_frames);
            }
        }
        self.store_live_flag(&expression.ty, slot);
        aggregate_frames(frames)
    }

    /// Marks the record of type `ty` in `slot` as live, if its storage has a flag for that (B07).
    pub(super) fn store_live_flag(&mut self, ty: &Type, slot: &str) {
        if let Some(flag) = drop_flag(ty, self.module) {
            let record = self.ty(ty);
            let pointer = self.value(format!(
                "getelementptr inbounds {record}, ptr {slot}, i32 0, i32 {flag}"
            ));
            self.instruction(format!("store i8 1, ptr {pointer}"));
        }
    }

    /// Evaluates the tuple `expression`, which has no branches, into a slot for each element.
    fn store_parts(
        &mut self,
        expression: &TypedExpr,
        parts: &mut [Option<Slot>],
        framed: bool,
    ) -> Vec<Frame> {
        let Type::Tuple(types) = &expression.ty else {
            unreachable!("only a tuple has parts")
        };
        if let TypedExprKind::Tuple(elements) = &expression.kind
            && self.stored_by_field(expression)
        {
            return self.store_elements(elements, parts, framed);
        }
        if let Some((call, convention)) = self.call_by_convention(expression)
            && convention.gives_elements()
        {
            let held = self.call_for_parts(&call, &convention, parts);
            for ((part, ty), held) in parts.iter_mut().zip(types).zip(held) {
                if part.is_none() {
                    *part = Some(self.adopt(ty, held));
                }
            }
            return Vec::new();
        }
        for (part, ty) in parts.iter_mut().zip(types) {
            if part.is_none() {
                *part = Some(self.new_slot(ty));
            }
        }
        let parts = parts.iter().flatten();
        if self.stores_call(expression) {
            let slot = self.new_slot(&expression.ty).name;
            self.emit_lifetime_start_unsized(&slot);
            self.emit_expr_into_sret(expression, &slot);
            let tuple = self.ty(&expression.ty);
            for (index, (part, ty)) in parts.zip(types).enumerate() {
                let pointer = self.value(format!(
                    "getelementptr inbounds {tuple}, ptr {slot}, i32 0, i32 {index}"
                ));
                if self.stays_in_slot(ty) {
                    self.copy_slot_bytes(ty, &part.name, &pointer);
                    self.moved_slots.remove(&part.name);
                } else {
                    let value = self.value(format!("load {}, ptr {pointer}", self.ty(ty)));
                    self.store_value(ty, &value, &part.name);
                }
            }
            self.emit_lifetime_end_unsized(&slot);
            return Vec::new();
        }
        let (value, frames) = self.evaluate(expression, framed);
        let tuple = self.ty(&expression.ty);
        for (index, (part, ty)) in parts.zip(types).enumerate() {
            let element = self.value(format!("extractvalue {tuple} {value}, {index}"));
            self.store_value(ty, &element, &part.name);
        }
        self.forget_temporary(&value);
        frames
    }

    /// Evaluates the elements of a tuple literal into their slots. An element whose slot another
    /// local has given is written when all of them have been evaluated.
    fn store_elements(
        &mut self,
        elements: &[TypedExpr],
        parts: &mut [Option<Slot>],
        framed: bool,
    ) -> Vec<Frame> {
        let mut late = Vec::new();
        let mut frames = BTreeMap::new();
        for (index, element) in elements.iter().enumerate() {
            let part = match &parts[index] {
                Some(part) => part.clone(),
                None => {
                    let part = match self.slot_to_take(element, None) {
                        Some(name) => Slot { name, given: true },
                        None => self.new_slot(&element.ty),
                    };
                    parts[index].insert(part).clone()
                }
            };
            let element_frames =
                if part.given && self.free_slot(element).as_ref() != Some(&part.name) {
                    let (value, frames) = self.evaluate(element, framed);
                    late.push((&element.ty, value, part.name));
                    frames
                } else {
                    self.store(element, &mut Storage::Whole(part), framed)
                };
            if !element_frames.is_empty() {
                frames.insert(index, element_frames);
            }
        }
        for (ty, value, slot) in late {
            self.store_value(ty, &value, &slot);
        }
        aggregate_frames(frames)
    }

    /// Binds the subject `local` of a `match` to slots that the value `matched` goes to directly:
    /// one for each element of a tuple that the patterns take apart, or one for all of it, where
    /// branches meet or a call writes its result. `false` if an SSA value serves as well.
    pub(super) fn store_subject(
        &mut self,
        local: &Local,
        matched: &TypedExpr,
        arms: &[TypedMatchArm],
    ) -> bool {
        if !self.stays_in_slot(&local.ty) {
            return false;
        }
        let mut found = Vec::new();
        sources(matched, &mut found);
        let gives_parts = |source: &TypedExpr| {
            self.call_by_convention(source)
                .is_some_and(|(_, convention)| convention.gives_elements())
        };
        let calls = found
            .iter()
            .filter(|source| self.stores_call(source) && !gives_parts(source))
            .count();
        let mut storage = None;
        if let Type::Tuple(types) = &local.ty
            && calls < found.len()
            && self.taken_apart(local, types, arms)
        {
            let mut given = found.iter().any(|source| gives_parts(source));
            let parts: Vec<_> = (0..types.len())
                .map(|index| {
                    let elements = found.iter().filter_map(|source| match &source.kind {
                        TypedExprKind::Tuple(elements) if self.stored_by_field(source) => {
                            Some(&elements[index])
                        }
                        TypedExprKind::Tuple(_) => None,
                        _ => self.lent_argument(source, Some(index)),
                    });
                    let elements: Vec<_> = elements.collect();
                    let part = (found.len() > 1)
                        .then(|| self.given_slot(elements.into_iter(), Some(local.id)))
                        .flatten();
                    given |= part.is_some();
                    part
                })
                .collect();
            if given || calls == 0 {
                let parts = parts
                    .into_iter()
                    .zip(types)
                    .map(|(part, ty)| match part {
                        None if found.len() > 1 || !self.drop_plan.is_static(local.id) => {
                            Some(self.new_slot(ty))
                        }
                        part => part,
                    })
                    .collect();
                storage = Some(Storage::Parts(parts));
            }
        }
        let mut storage = match storage {
            Some(storage) => storage,
            None if calls > 0 || branches(matched) => {
                Storage::Whole(self.meeting_slot(matched, Some(local.id)))
            }
            None => return false,
        };
        let framed = self.reserve_frame(matched);
        let frames = self.store(matched, &mut storage, framed);
        match storage {
            Storage::Whole(Slot { name, .. }) => {
                self.meeting_slots.remove(&name);
                self.bind_storage(local.id, name.clone());
                self.own_slot_staged(
                    local.id,
                    name,
                    &local.ty,
                    local.is_pipe_temp().then_some(self.temporaries.len()),
                );
                self.bind_frames(local, frames);
            }
            Storage::Parts(parts) => self.own_parts(local, parts, frames),
        }
        true
    }

    /// Whether the patterns of `arms` name the tuple `local` only through its elements. A recursive
    /// union among them stays in the tuple, where `try_reuse_recursive_cell` looks for its cell (PM21).
    fn taken_apart(&self, local: &Local, types: &[Type], arms: &[TypedMatchArm]) -> bool {
        let known = self.module.types();
        !types.iter().any(|ty| known.recursive(ty))
            && arms
                .iter()
                .flat_map(|arm| &arm.alternatives)
                .all(|alternative| {
                    alternative.steps.iter().all(|step| match step {
                        PatternStep::Test(value) | PatternStep::Bind(_, value) => {
                            takes_fields(value, local.id)
                        }
                    }) && alternative
                        .bindings
                        .iter()
                        .all(|(_, projection)| takes_fields(projection, local.id))
                })
    }

    /// Gives the innermost scope the slots `parts` of the elements of `local`.
    fn own_parts(&mut self, local: &Local, parts: Vec<Option<Slot>>, frames: Vec<Frame>) {
        let Type::Tuple(types) = &local.ty else {
            unreachable!("only a tuple has parts")
        };
        let slots: Vec<String> = parts.into_iter().flatten().map(|part| part.name).collect();
        debug_assert_eq!(slots.len(), types.len());
        // A tuple drops its first element first, and a scope its last entry.
        for (index, (slot, ty)) in slots.iter().zip(types).enumerate().rev() {
            self.meeting_slots.remove(slot);
            self.moved_slots.remove(slot);
            if ty.needs_drop(&self.module.types()) {
                self.scopes.last_mut().unwrap().push(Owned {
                    slot: slot.clone(),
                    ty: ty.clone(),
                    of: Some((local.id, vec![index])),
                    staged: local.is_pipe_temp().then_some(self.temporaries.len()),
                });
            }
        }
        if !frames.is_empty() {
            for (index, frames) in Self::field_frames(&frames) {
                self.frame_slots.insert(slots[index].clone(), frames);
            }
            // As in `bind_frames`, a drop tests the slots for the storage of the frame.
            self.make_dynamic(local.id);
            self.frame_locals.insert(local.id, frames);
        }
        self.part_slots.insert(local.id, slots);
    }

    /// Moves the part of a local that `read`, the first read of `binding`, takes out of it, without an
    /// SSA value: the storage of the part becomes the slot of the binding, or the binding gets a copy
    /// of it. `false` if the value is better off as an SSA value.
    pub(super) fn take_part(&mut self, subject: usize, binding: &Local, read: &TypedExpr) -> bool {
        // A dynamic local needs a slot of its own for the reason that `slot_to_take` gives.
        if !self.keeps_slots()
            || !self.try_targets.is_empty()
            || !binding.ty.needs_drop(&self.module.types())
            || !self.drop_plan.is_static(binding.id)
            || self.clones_on_take(read)
            || self.frame_locals.contains_key(&binding.id)
        {
            return false;
        }
        let Some((root, path)) = self.drop_plan.part_taken(binding.id) else {
            return false;
        };
        // LLVM takes a slot apart only if no part of it has its address taken, so a small value gets
        // a slot of its own unless it already has one.
        let parts = self.part_slots.get(&root);
        let alone = root == subject && path.len() == 1 && parts.is_some();
        if !alone && !facts::stays_in_slot(&binding.ty, self.module) {
            return false;
        }
        let base = match (parts, path.first()) {
            (Some(parts), Some(&first)) => Some(&parts[first]),
            _ => self.locals.get(&root),
        };
        // A slot in which branches meet gets its value before the locals inside them drop theirs,
        // so refuse any part whose underlying spot overlaps a meeting slot.
        let Some(base) = base.cloned() else {
            return false;
        };
        let mut spot = self.spot(&base);
        let outer = usize::from(root == subject && self.part_slots.contains_key(&root));
        spot.path.extend(&path[outer..]);
        if self
            .meeting_slots
            .iter()
            .any(|meeting| spot.overlaps(&self.spot(meeting)))
        {
            return false;
        }
        let slot = self.locals[&binding.id].clone();
        if base != slot {
            self.part_spots.insert(slot.clone(), spot);
        }
        self.note_moved(read, self.lines.len());
        self.giver(root);
        if binding.mutable {
            self.mutable_locals.insert(binding.id);
        }
        self.borrowed_locals.remove(&binding.id);
        self.bind_storage(binding.id, slot.clone());
        self.own_slot(binding.id, slot, &binding.ty);
        true
    }

    /// Gives parameter `index`, one of `parameters_passed_on`, one slot for all rounds of a self tail
    /// call. `false` if the parameter goes through the `phi` at the start of a round.
    pub(super) fn bind_home(&mut self, parameter: &Local, index: usize) -> bool {
        if self.borrowed_locals.contains(&parameter.id)
            || self.borrowed_field_paths.contains_key(&parameter.id)
        {
            return false;
        }
        let home = self.new_slot(&parameter.ty).name;
        self.entry_lines.push(format!(
            "store {} %arg{index}, ptr {home}",
            self.ty(&parameter.ty)
        ));
        if parameter.mutable {
            self.mutable_locals.insert(parameter.id);
        }
        self.bind_storage(parameter.id, home.clone());
        self.own_slot(parameter.id, home.clone(), &parameter.ty);
        self.homes.insert(index, home);
        true
    }

    /// The parameter whose storage holds the value of `expression` without a copy: `expression` is the
    /// parameter, a local that took its slot over, or an update of one of them, which
    /// `leave_in_slot` writes there. The answer is for the point where the value moves. A self tail
    /// call passes such an argument on by leaving it alone. The storage is that of the round: a
    /// parameter that gets another value in a round (a `phi`, or the `self_tail_slots` of one) is not
    /// where the caller lent the storage of a parameter that comes back (PR64), which is why a
    /// return writes by the number of the parameter (`lent_storage`) and not by this answer.
    pub(super) fn parameter_holding(&self, expression: &TypedExpr) -> Option<usize> {
        let slot = self.free_slot(expression)?;
        (0..self.function.parameters.len()).find(|&index| {
            self.homes
                .get(&index)
                .map_or_else(|| self.param_name(index) == slot, |home| *home == slot)
        })
    }
}

fn aggregate_frames(frames: BTreeMap<usize, Vec<Frame>>) -> Vec<Frame> {
    if frames.is_empty() {
        Vec::new()
    } else {
        vec![Frame::Aggregate(frames)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Whether every body is written again, as if its plan had failed.
        pub(super) static FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[test]
    fn a_body_whose_plan_fails_is_written_again_with_a_slot_for_every_local() {
        let module = crate::analyze(
            "\
record Bag { left: Vec<i64>, right: Vec<i64>, size: i64 }
@inline(never)
def sink :: own Bag -> i64 = \\taken -> Vec.len (ref taken.left)
def f :: own Bag -> i64 = \\x ->
    let y = x
    let z = { y with size = 1 }
    sink z
0
",
        )
        .unwrap();
        let emit = |fails: bool| {
            FAILS.set(fails);
            let ir = emit_target(&module, Entry::Library, false).unwrap();
            FAILS.set(false);
            ir
        };
        let [kept, again] = [false, true].map(emit);
        assert_eq!((&kept, &again), (&emit(false), &emit(true)));
        let slots = |ir: &str| {
            let start = ir.find(" @tz.fn.Main.f(").unwrap();
            let body = &ir[start..start + ir[start..].find("\n}\n").unwrap()];
            body.matches(" = alloca %tz.record.Main.Bag,").count()
        };
        assert_eq!([&kept, &again].map(|ir| slots(ir)), [1, 3], "{again}");
        assert_eq!(
            [&kept, &again].map(|ir| ir.matches("\ndefine ").count()),
            [kept.matches("\ndefine ").count(); 2]
        );
    }
}
