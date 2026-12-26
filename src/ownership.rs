use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use crate::check::{
    CallbackContract, CheckedModule, Local, MAX_RECORD_REGIONS, RegionMask, RegionSlots,
    RegionSources, Type, TypedExpr, TypedExprKind as E,
};
use crate::copies::{CopyKind, CopyRead};
use crate::diagnostic::{
    Diagnostic, DiagnosticKind, Diagnostics, MAX_UNIQUE_DIAGNOSTICS, RelatedRole, Span,
};
use crate::parallel::{Parallelism, ordered_for_each};
use crate::syntax::BinaryOp;

#[path = "ownership_control.rs"]
mod control;

/// What the checker does to a variable at a place (G26 phase 5): the knowledge graph reads these
/// events from the abstract bodies. Collecting them changes no check and no diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnershipEvent {
    pub(crate) var: String,
    pub(crate) kind: EventKind,
    /// The function that receives the value or the borrow, for an argument of a call.
    pub(crate) to: Option<EventTarget>,
    pub(crate) span: Span,
    /// The type of a moved value: a move of a type variable that the body turns out to need as
    /// Copy is a copy, not a move.
    moved: Option<Type>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum EventKind {
    Move,
    Borrow,
    BorrowMut,
    Reborrow,
    Drop,
}

impl EventKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Borrow => "borrow",
            Self::BorrowMut => "borrow_mut",
            Self::Reborrow => "reborrow",
            Self::Drop => "drop",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EventTarget {
    User(usize),
    Builtin(crate::check::Builtin),
    Method(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    root: usize,
    fields: Vec<usize>,
    /// A field or payload step starts at a value whose type implements Drop. The types along
    /// `root` and `fields` decide it, so equal places always agree.
    through_drop: bool,
    /// A39 / A51: whether any step after any leading region-slot marker is neither a
    /// `Type::Record` field nor an array/slice/fixed-array element (`PAYLOAD`, list/Vec element,
    /// `ListTail`, or a `Type::Tuple` component).
    non_record_step: bool,
    /// A42 / A51: whether any step after any leading region-slot marker is a list/Vec element,
    /// `for` iteration view, or list tail (`ELEMENT` on a non-array source), which can never be
    /// borrowed exclusively.
    element_step: bool,
}

/// Collection elements are conservatively one place.
const ELEMENT: usize = usize::MAX;
/// Every case payload of a union shares the storage after the tag.
const PAYLOAD: usize = usize::MAX - 1;
/// A12: the first field of a parameter's external loan for one region slot, `REGION_SLOT - slot`.
const REGION_SLOT: usize = usize::MAX - 2;
/// D11 Phase 2: the static data `id` is the place `STATIC_ROOT + 1 + id`, far from the local ids
/// and from the parameters' roots, `usize::MAX - id`. Nobody writes, moves, or drops it. The root
/// `STATIC_ROOT` itself stands for any static data, as the loan of a call's result that holds
/// only borrows of static data.
const STATIC_ROOT: usize = usize::MAX / 2;
const STATIC_ROOTS: usize = 1 << 24;

fn is_static_root(root: usize) -> bool {
    root.wrapping_sub(STATIC_ROOT) < STATIC_ROOTS
}

fn region_field(slot: usize) -> usize {
    REGION_SLOT - slot
}

/// The region slot of an external loan's place; 0 without a slot marker.
fn place_slot(place: &Place) -> usize {
    match place.fields.first() {
        Some(field) if is_region_field(*field) => REGION_SLOT - field,
        _ => 0,
    }
}

fn is_region_field(field: usize) -> bool {
    (REGION_SLOT + 1 - MAX_RECORD_REGIONS..=REGION_SLOT).contains(&field)
}

/// The fields of `place` after the slot marker of an external loan's place (A13).
fn unmarked_fields(place: &Place) -> &[usize] {
    match place.fields.split_first() {
        Some((field, rest)) if is_region_field(*field) => rest,
        _ => &place.fields,
    }
}

fn mask_slots(mask: RegionMask) -> impl Iterator<Item = usize> {
    (0..MAX_RECORD_REGIONS).filter(move |slot| mask & (1 << slot) != 0)
}

/// Empty slots for the result of a direct call whose named result has several regions.
#[inline(never)]
fn call_slots(sources: &RegionSources) -> Option<Box<[BTreeSet<usize>]>> {
    (sources.len() >= 2).then(|| vec![BTreeSet::new(); sources.len()].into_boxed_slice())
}

/// Joins the result of one match or `if` branch into the result of the others.
#[inline(never)]
fn join(result: &mut Value, value: Value) {
    if result.loans.is_empty() && result.regions.is_none() {
        result.regions = value.regions.clone();
    } else if let (Some(slots), Some(other)) = (result.regions.as_mut(), value.regions.as_ref())
        && slots.len() == other.len()
    {
        for (slot, other) in slots.iter_mut().zip(other) {
            slot.extend(other);
        }
    } else if !value.loans.is_empty() {
        result.regions = None;
    }
    result.non_direct_share |= value.non_direct_share;
    result.absorb(&value);
}

const MOVE_OUT_OF_DROP: &str = "cannot move a field or payload out of a value whose type implements Drop; borrow it with 'ref' instead";

impl Place {
    fn overlaps(&self, other: &Self) -> bool {
        self.root == other.root && self.fields.iter().zip(&other.fields).all(|(a, b)| a == b)
    }
}

#[derive(Clone, PartialEq)]
struct Value {
    loans: BTreeSet<usize>,
    /// A12: the loans of each region slot of a record with several regions; `None` lets every
    /// loan belong to every slot. Read only through `Checker::slots`, which validates it.
    regions: Option<Box<[BTreeSet<usize>]>>,
    closed_result: [bool; 3],
    /// A31: the loans of `loans` that the value holds only as what it read through a reference
    /// parameter (`read_places`): they stand for the borrows inside the parameter's target, not
    /// for the reference itself (`Part::Contents`). A loan is in it only when every way the value
    /// got the loan was such a read; a site that does not keep it leaves the loan out, which
    /// counts the loan as held itself (`Part::Value`), the conservative choice.
    through: BTreeSet<usize>,
    /// GD63 (A): subset of `through` held only as borrows stored into cells reached through a
    /// reference (`store_hidden_except`). `Checker::place` skips only `stored` loans when at
    /// least one non-`stored` loan exists, keeping `read_places` loans as dereference targets.
    stored: BTreeSet<usize>,
    /// GD63 (D): true unless every reachable path producing this value is a direct `Rc.share` /
    /// `Arc.share` (or `returns_direct_share` call) with a non-empty share loan. Defaults to true
    /// so loanless fresh values (`Rc.new ...`) disqualify `direct_share_returns` across joins.
    non_direct_share: bool,
}

impl Default for Value {
    fn default() -> Self {
        Self {
            loans: BTreeSet::new(),
            regions: None,
            closed_result: [false; 3],
            through: BTreeSet::new(),
            stored: BTreeSet::new(),
            non_direct_share: true,
        }
    }
}

impl Value {
    /// Empty accumulator for joining reachable branch results (`eval_function_body`, `eval_if`,
    /// `eval_match`, `eval_try`, and block early returns).
    fn empty_join() -> Self {
        Self {
            non_direct_share: false,
            ..Self::default()
        }
    }

    /// Adds `loans` as loans that the value holds itself.
    fn hold(&mut self, loans: impl IntoIterator<Item = usize>) {
        for loan in loans {
            self.loans.insert(loan);
            self.through.remove(&loan);
            self.stored.remove(&loan);
        }
    }

    /// Adds what `other` holds: a loan stays read through (or cell-stored) only when both values
    /// hold it so, or only one holds it and holds it so.
    fn absorb(&mut self, other: &Value) {
        // One loan of `other` at a time, so that adding a few loans to a value that holds many
        // costs as many steps as the few (`Checker::store_hidden` adds to every local).
        if !self.through.is_empty() {
            let loans = &self.loans;
            self.through.retain(|loan| loans.contains(loan));
        }
        if !self.stored.is_empty() {
            let loans = &self.loans;
            self.stored.retain(|loan| loans.contains(loan));
        }
        for &loan in &other.loans {
            let through = other.through.contains(&loan);
            let stored = other.stored.contains(&loan);
            if self.loans.insert(loan) {
                if through {
                    self.through.insert(loan);
                }
                if stored {
                    self.stored.insert(loan);
                }
            } else {
                if !through {
                    self.through.remove(&loan);
                }
                if !stored {
                    self.stored.remove(&loan);
                }
            }
        }
    }

    /// Drops every loan.
    fn clear_loans(&mut self) {
        self.loans.clear();
        self.through.clear();
        self.stored.clear();
        self.non_direct_share = true;
    }
}

#[derive(Clone)]
struct Loan {
    place: Place,
    mutable: bool,
    parents: BTreeSet<usize>,
    /// The type of the pattern view that holds this loan. Such a view would be
    /// a copy if the type were Copy, so while inferring constraints a conflict
    /// with the loan requires Copy instead of rejecting the access.
    view: Option<Type>,
    /// The expression that created the loan, for the diagnostics that name it.
    span: Span,
    /// A31: the loan stands for a share of the block that the `Rc` or `Arc` owner at its place
    /// owns: the result of `Rc.share (ref owner)` and its kin holds it in place of what the block
    /// holds when the check does not read through (A28). It is no pointer to the owner's storage.
    share: bool,
}

#[derive(Clone, Default)]
struct State<'a> {
    locals: BTreeMap<usize, (&'a Local, Value)>,
    aliases: BTreeMap<usize, Vec<(Place, BTreeSet<usize>)>>,
    /// The places that were moved, with the span of the move that the diagnostics point at.
    /// After a join of paths it holds the places moved on any of them.
    moved: BTreeMap<Place, Span>,
    generic_moves: BTreeMap<Place, Type>,
    /// A31: the locals moved away whole on every path that reaches this point (a join keeps the
    /// locals that both paths moved), a subset of the whole places of `moved`. Only these are
    /// not dropped where their scopes end: a local that one path moves is dropped on the other.
    moved_always: BTreeSet<usize>,
    /// A31: loans that stay live until the body ends, held by no local: borrows of the target of
    /// a parameter through which the body may write, which the body stored where the caller's
    /// data or a hidden environment reaches (`store_external`, `store_hidden_except`). A later
    /// access through the parameter that conflicts with one is `E1014`, as with a live local
    /// borrow; a disjoint one (another field) is not.
    kept: BTreeSet<usize>,
    /// A31: the loans of `kept` that the body stored somewhere other than the target of the
    /// parameter that they borrow (another parameter's target, a hidden environment). A whole
    /// replacement of that target (`deref p = v`) drops the old value with the borrows of its own
    /// parts that it keeps, but not these (`Checker::replaced_target`).
    kept_elsewhere: BTreeSet<usize>,
    /// A31/A34 (`replcopy`): per external parameter root, the subset of `kept` loans of that root
    /// that were live at the moment the target's cell contents were copied elsewhere (another
    /// parameter's target, a hidden environment). Only those copied loans survive a whole
    /// replacement (`deref p = v`); loans written after the copy or never copied out end cleanly
    /// (`Checker::replaced_target`).
    contents_elsewhere: BTreeMap<usize, BTreeSet<usize>>,
    /// A31: the locals whose value was, when they were bound or assigned last, a share of the
    /// block of local owners (`Rc.share (ref rc)`, `Loan::share`), with those owners. A borrow of
    /// the contents of the block through such a local points into the same block as one through
    /// the owner (`Checker::same_block_loan`), which outlives the local while the owner holds it. A
    /// join keeps what both paths agree on.
    block_shares: BTreeMap<usize, BTreeSet<usize>>,
    /// GD42 B: locals whose non-empty loans were cleared by `retain_live_loans` because they were
    /// dead. Reading through one of these still reports `E1013`, distinguishing a liveness bug from
    /// an empty reference extracted from `None` / `Error` / an empty collection.
    cleared: BTreeSet<usize>,
}

impl State<'_> {
    /// Whether the two states hold the same locals with the same values, aliases and moves, and
    /// the same A31 facts of the path (the locals moved on every path, the kept loans, what was
    /// stored elsewhere, the shares of blocks): a later check from either gives the same results.
    fn same(&self, other: &Self) -> bool {
        self.locals.len() == other.locals.len()
            && self
                .locals
                .iter()
                .zip(&other.locals)
                .all(|((a, (x, u)), (b, (y, v)))| a == b && x.id == y.id && u == v)
            && self.aliases == other.aliases
            && self.moved == other.moved
            && self.generic_moves == other.generic_moves
            && self.moved_always == other.moved_always
            && self.kept == other.kept
            && self.kept_elsewhere == other.kept_elsewhere
            && self.contents_elsewhere == other.contents_elsewhere
            && self.block_shares == other.block_shares
            && self.cleared == other.cleared
    }
}

#[derive(Clone, Copy)]
enum ProjectionStep {
    Field(usize),
    Case(usize),
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Consume,
    Read,
    Borrow,
    MutBorrow,
    Write,
}

pub fn check(module: &CheckedModule) -> Result<(), Diagnostic> {
    check_all(module).into_iter().next().map_or(Ok(()), Err)
}

pub fn check_all(module: &CheckedModule) -> Vec<Diagnostic> {
    check_all_with(module, Parallelism::library())
}

pub(crate) fn check_all_with(module: &CheckedModule, parallelism: Parallelism) -> Vec<Diagnostic> {
    check_all_with_facts(module, parallelism).0
}

/// The call facts of a checked module that `check_all_with` computed, which `copy_reads_of_users`
/// reuses (PB08 O4(b)). They describe the functions of the module as it was then: only
/// `copies::EditorModule` keeps them, with its module read only, and only when nothing rewrote the
/// bodies after the check.
#[derive(Clone)]
pub(crate) struct CopyFacts(std::sync::Arc<CallFacts>);

/// Maps function id -> binding ids of consuming list match arms (PR68 Phase 2).
pub(crate) type ConsumingListMap = BTreeMap<usize, BTreeSet<usize>>;
type SubsetCopyConstraints = Vec<(usize, BTreeSet<String>)>;

/// `check_all_with`, the call facts that it computed, and the bindings of consuming list match
/// arms (PR68 Phase 2) whose `borrowed` mark should be cleared before lowering.
pub(crate) fn check_all_with_facts(
    module: &CheckedModule,
    parallelism: Parallelism,
) -> (Vec<Diagnostic>, CopyFacts, ConsumingListMap) {
    let facts = std::sync::Arc::new(call_facts(module, false));
    match check_functions_precomputed_with_list_moves(module, false, &facts, &[], parallelism) {
        Ok((_, consuming)) => (Vec::new(), CopyFacts(facts), consuming),
        Err(errors) => (errors, CopyFacts(facts), BTreeMap::new()),
    }
}

/// Checks whether replacing `old_fn` with `new_fn` at `id` preserves `facts` for all other
/// functions in `module` (PB11 Phase 2, extended in PB40 for span/local-name-only updates even
/// when another module in the project sets `facts.seeded` / `sinks` / `escapes`).
pub(crate) fn is_fact_neutral_pair(
    module: &CheckedModule,
    id: usize,
    old_fn: &crate::check::CheckedFunction,
    new_fn: &crate::check::CheckedFunction,
    new_compounds: &crate::check::CompoundOwnershipMeta,
    facts: &CopyFacts,
) -> bool {
    // An edit that changes only source spans or user-written local/parameter names (such as
    // `W1001` prefixing or functions shifted below an edit) is invisible to every `CallFacts`
    // pass, including store/sink/escape analyses in unrelated modules.
    if same_ownership_shape(old_fn, new_fn, &module.compound_assigns, new_compounds) {
        return true;
    }
    if facts.0.seeded || facts.0.drops_write || facts.0.sinks || facts.0.escapes {
        return false;
    }
    if module.user_drops.values().any(|&drop_id| drop_id == id) {
        return false;
    }
    let types = module.types();
    let mut cache = BTreeMap::new();
    owned(&old_fn.body.ty, module)
        && owned(&new_fn.body.ty, module)
        && !retention_applies(&old_fn.signature.result, &types)
        && !retention_applies(&new_fn.signature.result, &types)
        && calls_read_through(module, &old_fn.body) == calls_read_through(module, &new_fn.body)
        && lends_mutable(&old_fn.body, &types, false) == lends_mutable(&new_fn.body, &types, false)
        && lends_mutable(&old_fn.body, &types, true) == lends_mutable(&new_fn.body, &types, true)
        && opaque_calls(&old_fn.body, module, &mut cache)
            == opaque_calls(&new_fn.body, module, &mut cache)
        && closure_targets(&old_fn.body) == closure_targets(&new_fn.body)
        && old_fn
            .parameters
            .iter()
            .all(|p| !matches!(p.ty, Type::Function(..) | Type::Reference(_, false)))
        && new_fn
            .parameters
            .iter()
            .all(|p| !matches!(p.ty, Type::Function(..) | Type::Reference(_, false)))
        && !has_loan_seed_or_retention_call(module, &old_fn.body, &types)
        && !has_loan_seed_or_retention_call(module, &new_fn.body, &types)
}

fn same_local_shape(a: &Local, b: &Local) -> bool {
    a.id == b.id
        && a.ty == b.ty
        && a.mutable == b.mutable
        && a.provenance == b.provenance
        && a.is_temp_index_base() == b.is_temp_index_base()
        && a.retags_payload() == b.retags_payload()
        && a.hides_narrowed() == b.hides_narrowed()
}

fn same_ownership_shape(
    a: &crate::check::CheckedFunction,
    b: &crate::check::CheckedFunction,
    old_compounds: &crate::check::CompoundOwnershipMeta,
    new_compounds: &crate::check::CompoundOwnershipMeta,
) -> bool {
    a.module == b.module
        && a.name == b.name
        && a.exported == b.exported
        && a.signature == b.signature
        && a.read_by_default == b.read_by_default
        && a.region_sources == b.region_sources
        && a.callback_contracts == b.callback_contracts
        && a.region_slots == b.region_slots
        && a.origin.index_method == b.origin.index_method
        && a.origin.arithmetic_method == b.origin.arithmetic_method
        && a.capture_count == b.capture_count
        && a.is_once == b.is_once
        && a.owned_captures == b.owned_captures
        && a.contracts.requires == 0
        && b.contracts.requires == 0
        && a.contracts.ensures == 0
        && b.contracts.ensures == 0
        && a.parameters.len() == b.parameters.len()
        && a.parameters
            .iter()
            .zip(&b.parameters)
            .all(|(left, right)| same_local_shape(left, right))
        && same_expr_shape(&a.body, &b.body, old_compounds, new_compounds)
}

fn same_expr_list(
    a: &[TypedExpr],
    b: &[TypedExpr],
    old_c: &crate::check::CompoundOwnershipMeta,
    new_c: &crate::check::CompoundOwnershipMeta,
) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| same_expr_shape(x, y, old_c, new_c))
}

fn same_expr_opt(
    a: Option<&TypedExpr>,
    b: Option<&TypedExpr>,
    old_c: &crate::check::CompoundOwnershipMeta,
    new_c: &crate::check::CompoundOwnershipMeta,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => same_expr_shape(x, y, old_c, new_c),
        _ => false,
    }
}

fn same_expr_shape(
    a: &TypedExpr,
    b: &TypedExpr,
    old_c: &crate::check::CompoundOwnershipMeta,
    new_c: &crate::check::CompoundOwnershipMeta,
) -> bool {
    if a.ty != b.ty {
        return false;
    }
    match (&a.kind, &b.kind) {
        (E::Error, E::Error)
        | (E::Unit, E::Unit)
        | (E::Break, E::Break)
        | (E::Continue, E::Continue)
        | (E::RaisedException, E::RaisedException)
        | (E::Reraise, E::Reraise) => true,
        (E::Int(x), E::Int(y)) => x == y,
        (E::Float(x), E::Float(y)) => x == y,
        (E::Rational(x), E::Rational(y)) => x == y,
        (E::String(x), E::String(y)) => x == y,
        (E::ByteString(x), E::ByteString(y)) => x == y,
        (E::Bool(x), E::Bool(y)) => x == y,
        (E::Local(x), E::Local(y)) | (E::Static(x), E::Static(y)) => x == y,
        (E::Function(x), E::Function(y)) => x == y,
        (E::GenericFunction(xi, xt), E::GenericFunction(yi, yt)) => xi == yi && xt == yt,
        (E::Method(x), E::Method(y)) => x == y,
        (E::ConstParam(x), E::ConstParam(y)) => x == y,
        (E::Unary(xo, xv), E::Unary(yo, yv)) => xo == yo && same_expr_shape(xv, yv, old_c, new_c),
        (E::Binary(xo, xl, xr), E::Binary(yo, yl, yr)) => {
            xo == yo
                && same_expr_shape(xl, yl, old_c, new_c)
                && same_expr_shape(xr, yr, old_c, new_c)
        }
        (E::Call(xf, xa), E::Call(yf, ya)) => {
            same_expr_shape(xf, yf, old_c, new_c) && same_expr_list(xa, ya, old_c, new_c)
        }
        (E::Closure(xi, xc), E::Closure(yi, yc)) => {
            xi == yi && same_expr_list(xc, yc, old_c, new_c)
        }
        (E::Return(x), E::Return(y))
        | (E::RoutineGo(x), E::RoutineGo(y))
        | (E::NewLiteral(x), E::NewLiteral(y))
        | (E::Length(x), E::Length(y))
        | (E::StringLength(x), E::StringLength(y))
        | (E::BorrowOperand(x), E::BorrowOperand(y))
        | (E::Dereference(x), E::Dereference(y))
        | (E::ReferenceOperand(x), E::ReferenceOperand(y))
        | (E::Cast(x), E::Cast(y))
        | (E::SaturatingIndex(x), E::SaturatingIndex(y))
        | (E::UnionTag(x), E::UnionTag(y))
        | (E::Checked(x), E::Checked(y)) => same_expr_shape(x, y, old_c, new_c),
        (E::Borrow(xo, xm), E::Borrow(yo, ym)) => {
            if xm != ym {
                return false;
            }
            if !*xm {
                let explicit =
                    |expr: &TypedExpr, op: &TypedExpr, c: &crate::check::CompoundOwnershipMeta| {
                        expr.span != op.span
                            && c.explicit_rvalue_borrows.contains(&(
                                expr.span.source,
                                expr.span.start,
                                expr.span.end,
                            ))
                    };
                if explicit(a, xo, old_c) != explicit(b, yo, new_c) {
                    return false;
                }
            }
            same_expr_shape(xo, yo, old_c, new_c)
        }
        (E::Assign(xl, xr), E::Assign(yl, yr))
        | (E::Index(xl, xr), E::Index(yl, yr))
        | (E::NewArray(xl, xr), E::NewArray(yl, yr))
        | (E::NewList(xl, xr), E::NewList(yl, yr)) => {
            same_expr_shape(xl, yl, old_c, new_c) && same_expr_shape(xr, yr, old_c, new_c)
        }
        (E::Field(xe, xf), E::Field(ye, yf)) | (E::ListTail(xe, xf), E::ListTail(ye, yf)) => {
            xf == yf && same_expr_shape(xe, ye, old_c, new_c)
        }
        (
            E::If {
                condition: xc,
                then_branch: xt,
                else_branch: xe,
            },
            E::If {
                condition: yc,
                then_branch: yt,
                else_branch: ye,
            },
        ) => {
            same_expr_shape(xc, yc, old_c, new_c)
                && same_expr_shape(xt, yt, old_c, new_c)
                && same_expr_shape(xe, ye, old_c, new_c)
        }
        (
            E::While {
                condition: xc,
                body: xb,
            },
            E::While {
                condition: yc,
                body: yb,
            },
        ) => same_expr_shape(xc, yc, old_c, new_c) && same_expr_shape(xb, yb, old_c, new_c),
        (E::ForRange(x), E::ForRange(y)) => {
            same_local_shape(&x.local, &y.local)
                && x.descending == y.descending
                && x.exclusive == y.exclusive
                && x.start_open == y.start_open
                && same_expr_shape(&x.start, &y.start, old_c, new_c)
                && same_expr_shape(&x.step, &y.step, old_c, new_c)
                && same_expr_shape(&x.finish, &y.finish, old_c, new_c)
                && same_expr_shape(&x.body, &y.body, old_c, new_c)
        }
        (E::ForEach(x), E::ForEach(y)) => {
            same_local_shape(&x.owner, &y.owner)
                && same_local_shape(&x.local, &y.local)
                && same_expr_shape(&x.source, &y.source, old_c, new_c)
                && same_expr_shape(&x.body, &y.body, old_c, new_c)
        }
        (
            E::Block {
                bindings: xb,
                result: xr,
            },
            E::Block {
                bindings: yb,
                result: yr,
            },
        ) => {
            xb.len() == yb.len()
                && xb.iter().zip(yb).all(|((xl, xe), (yl, ye))| {
                    same_local_shape(xl, yl) && same_expr_shape(xe, ye, old_c, new_c)
                })
                && same_expr_shape(xr, yr, old_c, new_c)
        }
        (E::Match(x), E::Match(y)) => {
            same_local_shape(&x.local, &y.local)
                && same_expr_shape(&x.value, &y.value, old_c, new_c)
                && x.arms.len() == y.arms.len()
                && x.arms.iter().zip(&y.arms).all(|(xa, ya)| {
                    xa.borrowed == ya.borrowed
                        && xa.alternatives.len() == ya.alternatives.len()
                        && xa
                            .alternatives
                            .iter()
                            .zip(&ya.alternatives)
                            .all(|(xalt, yalt)| {
                                xalt.steps.len() == yalt.steps.len()
                                    && xalt.steps.iter().zip(&yalt.steps).all(|(xs, ys)| {
                                        match (xs, ys) {
                                            (
                                                crate::check::PatternStep::Test(xe),
                                                crate::check::PatternStep::Test(ye),
                                            ) => same_expr_shape(xe, ye, old_c, new_c),
                                            (
                                                crate::check::PatternStep::Bind(xl, xe),
                                                crate::check::PatternStep::Bind(yl, ye),
                                            ) => {
                                                same_local_shape(xl, yl)
                                                    && same_expr_shape(xe, ye, old_c, new_c)
                                            }
                                            _ => false,
                                        }
                                    })
                                    && xalt.bindings.len() == yalt.bindings.len()
                                    && xalt.bindings.iter().zip(&yalt.bindings).all(
                                        |((xl, xe), (yl, ye))| {
                                            same_local_shape(xl, yl)
                                                && same_expr_shape(xe, ye, old_c, new_c)
                                        },
                                    )
                            })
                        && same_expr_opt(xa.guard.as_ref(), ya.guard.as_ref(), old_c, new_c)
                        && same_expr_shape(&xa.body, &ya.body, old_c, new_c)
                })
        }
        (E::Record(x), E::Record(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((xf, xe), (yf, ye))| xf == yf && same_expr_shape(xe, ye, old_c, new_c))
        }
        (
            E::RecordUpdate {
                base: xb,
                fields: xf,
            },
            E::RecordUpdate {
                base: yb,
                fields: yf,
            },
        ) => {
            same_expr_shape(xb, yb, old_c, new_c)
                && xf.len() == yf.len()
                && xf
                    .iter()
                    .zip(yf)
                    .all(|((xk, xe), (yk, ye))| xk == yk && same_expr_shape(xe, ye, old_c, new_c))
        }
        (E::Array(x), E::Array(y)) | (E::List(x), E::List(y)) | (E::Tuple(x), E::Tuple(y)) => {
            same_expr_list(x, y, old_c, new_c)
        }
        (
            E::Slice {
                value: xv,
                start: xs,
                end: xe,
            },
            E::Slice {
                value: yv,
                start: ys,
                end: ye,
            },
        ) => {
            same_expr_shape(xv, yv, old_c, new_c)
                && same_expr_opt(xs.as_deref(), ys.as_deref(), old_c, new_c)
                && same_expr_opt(xe.as_deref(), ye.as_deref(), old_c, new_c)
        }
        (
            E::FromEnd {
                offset: xo,
                after: xa,
            },
            E::FromEnd {
                offset: yo,
                after: ya,
            },
        ) => xa == ya && same_expr_shape(xo, yo, old_c, new_c),
        (
            E::Construct {
                union_id: xu,
                case_id: xc,
                payload: xp,
            },
            E::Construct {
                union_id: yu,
                case_id: yc,
                payload: yp,
            },
        ) => xu == yu && xc == yc && same_expr_opt(xp.as_deref(), yp.as_deref(), old_c, new_c),
        (
            E::UnionPayload {
                value: xv,
                case_id: xc,
            },
            E::UnionPayload {
                value: yv,
                case_id: yc,
            },
        ) => xc == yc && same_expr_shape(xv, yv, old_c, new_c),
        (E::StructuralCompare(xo, xa), E::StructuralCompare(yo, ya)) => {
            xo == yo && same_expr_list(xa, ya, old_c, new_c)
        }
        (E::StructuralHash(x), E::StructuralHash(y))
        | (E::StructuralDisplay(x), E::StructuralDisplay(y)) => same_expr_list(x, y, old_c, new_c),
        (E::Parallel(xb, xa), E::Parallel(yb, ya)) => {
            xb == yb && same_expr_list(xa, ya, old_c, new_c)
        }
        (E::Try(x), E::Try(y)) => {
            same_expr_shape(&x.body, &y.body, old_c, new_c)
                && same_expr_shape(&x.handler, &y.handler, old_c, new_c)
                && same_expr_opt(x.finally.as_ref(), y.finally.as_ref(), old_c, new_c)
        }
        (
            E::DynDispatch {
                slot: xs,
                slots: xt,
            },
            E::DynDispatch {
                slot: ys,
                slots: yt,
            },
        ) => xs == ys && xt == yt,
        _ => false,
    }
}

fn closure_targets(body: &TypedExpr) -> Vec<usize> {
    let mut targets = Vec::new();
    let mut pending = vec![body];
    while let Some(expr) = pending.pop() {
        if let E::Closure(cid, _) = &expr.kind {
            targets.push(*cid);
        }
        expr.try_for_each_child(&mut |child| {
            pending.push(child);
            Ok(())
        })
        .expect("infallible child scan");
    }
    targets.sort_unstable();
    targets.dedup();
    targets
}

fn has_loan_seed_or_retention_call(
    module: &CheckedModule,
    body: &TypedExpr,
    types: &crate::check::TypeContext<'_>,
) -> bool {
    let mut pending = vec![body];
    while let Some(expr) = pending.pop() {
        match &expr.kind {
            E::Function(crate::check::FunctionRef::Builtin(inst)) => {
                let stores = match &expr.ty {
                    Type::Function(parameters, _) => {
                        store_seed(inst.builtin).is_some_and(|(stored, part, _)| {
                            parameters.get(stored).is_none_or(|t| {
                                let t = seed_stored_type(t, part);
                                t.carries_loans(types) || t.contains_unknown()
                            })
                        })
                    }
                    _ => store_seed(inst.builtin).is_some(),
                };
                if stores {
                    return true;
                }
            }
            E::Call(callee, args) => {
                if let E::Function(crate::check::FunctionRef::User(cid))
                | E::GenericFunction(cid, _) = &callee.kind
                    && retention_eligible(module, *cid)
                    && args.len() >= module.functions[*cid].parameters.len()
                    && (retention_applies(&expr.ty, types)
                        || retention_applies(
                            &callee
                                .ty
                                .after_arguments(module.functions[*cid].parameters.len()),
                            types,
                        ))
                {
                    return true;
                }
            }
            E::Binary(BinaryOp::Pipe, _, right) => {
                let (callee, args) = piped_application(right);
                if let E::Function(crate::check::FunctionRef::User(cid))
                | E::GenericFunction(cid, _) = &callee.kind
                    && retention_eligible(module, *cid)
                    && args.len() + 1 >= module.functions[*cid].parameters.len()
                    && (retention_applies(&expr.ty, types)
                        || retention_applies(
                            &callee
                                .ty
                                .after_arguments(module.functions[*cid].parameters.len()),
                            types,
                        ))
                {
                    return true;
                }
            }
            _ => {}
        }
        expr.try_for_each_child(&mut |child| {
            pending.push(child);
            Ok(())
        })
        .expect("infallible child scan");
    }
    false
}

pub(crate) fn infer_facts_for_snapshot(module: &CheckedModule) -> CopyFacts {
    CopyFacts(std::sync::Arc::new(call_facts(module, true)))
}

/// Returns whether `module`'s `drop_environments` fact matches `facts` (GD18).
pub(crate) fn drop_environments_match(module: &CheckedModule, facts: &CopyFacts) -> bool {
    module.user_drops.is_empty() || drop_environments(module) == facts.0.drop_environments
}

pub(crate) fn check_subset_with_facts(
    module: &CheckedModule,
    ids: &[usize],
    infer: bool,
    facts: &CopyFacts,
) -> Result<(SubsetCopyConstraints, ConsumingListMap), Vec<Diagnostic>> {
    let mut out = Vec::with_capacity(ids.len());
    let mut consuming_list = BTreeMap::new();
    let mut errors = Vec::new();
    for &id in ids {
        let function = &module.functions[id];
        let mut recovered = Vec::new();
        let mut checked = check_body_with_list_moves(
            module,
            function.parameters.iter(),
            &function.body,
            infer,
            &facts.0,
            function.is_once,
            module.user_drops.values().any(|&drop_id| drop_id == id),
            facts.0.contract(module, id),
            &mut recovered,
            None,
            None,
            None,
        );
        if !infer {
            for error in recovered.iter_mut().chain(checked.as_mut().err()) {
                instance_call_site(module, id, error);
            }
        }
        errors.extend(recovered);
        match checked {
            Ok((required, consuming)) => {
                if !consuming.is_empty() {
                    consuming_list.insert(id, consuming);
                }
                out.push((id, required));
            }
            Err(err) => errors.push(err),
        }
    }
    if errors.is_empty() {
        Ok((out, consuming_list))
    } else {
        Err(errors)
    }
}

pub(crate) fn infer_copy_all_with_precomputed(
    module: &CheckedModule,
    precomputed: &[Option<BTreeSet<String>>],
    parallelism: Parallelism,
) -> Result<Vec<BTreeSet<String>>, Vec<Diagnostic>> {
    if precomputed.len() == module.functions.len() && precomputed.iter().all(Option::is_some) {
        return Ok(precomputed
            .iter()
            .map(|entry| entry.clone().expect("checked above"))
            .collect());
    }
    check_functions_precomputed(
        module,
        true,
        &call_facts(module, true),
        precomputed,
        parallelism,
    )
}

// ponytail: access errors only while types are broken; Error stubs lack loans, so lifetimes wait.
pub(crate) fn check_recovered(module: &CheckedModule) -> Vec<Diagnostic> {
    let facts = call_facts(module, true);
    let mut recovered = Vec::new();
    for (id, function) in module.functions.iter().enumerate() {
        let _ = check_body(
            module,
            function.parameters.iter(),
            &function.body,
            true,
            &facts,
            function.is_once,
            false,
            facts.contract(module, id),
            &mut recovered,
            None,
            None,
        );
    }
    recovered
}

/// A35: the four stop limits of `LoanGrowth` in `ownership_control.rs`, so that
/// `tests/loop_growth.rs` tracks them without duplicating constants.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopGrowthLimits {
    pub faster: usize,
    pub growing: usize,
    pub growing_large_iterations: usize,
    pub growing_large_loans: usize,
    pub state: usize,
}

/// A35: where a settled loop growth metric reached its maximum in a `CheckedModule`.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopGrowthSite {
    pub function_id: usize,
    pub function_name: String,
    pub body_span: Span,
    pub iteration_loans: Vec<usize>,
}

/// A35: one settled loop growth statistic and the first loop check that reached it.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoopGrowthMetric {
    pub value: usize,
    pub site: Option<LoopGrowthSite>,
}

impl LoopGrowthMetric {
    fn record(&mut self, value: usize, make_site: impl FnOnce() -> LoopGrowthSite) {
        if self.site.is_none() || value > self.value {
            self.value = value;
            self.site = Some(make_site());
        }
    }
}

/// A35: the largest growth of the loans of the loops that settled in the ownership check of a
/// `CheckedModule` (`LoanGrowth`), with where each statistic was reached.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettledLoopGrowth {
    pub faster: LoopGrowthMetric,
    pub growing: LoopGrowthMetric,
    pub growing_large: LoopGrowthMetric,
    pub state: LoopGrowthMetric,
    pub iterations: LoopGrowthMetric,
}

/// A35: the limits of the `LoanGrowth` stops, so that `tests/loop_growth.rs` follows them.
#[doc(hidden)]
pub fn loop_growth_limits() -> LoopGrowthLimits {
    LoopGrowthLimits {
        faster: control::LOOP_FASTER_ITERATIONS,
        growing: control::LOOP_GROWING_ITERATIONS,
        growing_large_iterations: control::LOOP_GROWING_LARGE.0,
        growing_large_loans: control::LOOP_GROWING_LARGE.1,
        state: control::LOOP_STATE_ITERATIONS,
    }
}

/// A35: the largest growth of the loans of the loops that settled in the ownership check of
/// `module` (`LoanGrowth`), with where it was reached. Read by `tests/loop_growth.rs` only.
#[doc(hidden)]
pub fn settled_loop_growth(module: &CheckedModule) -> SettledLoopGrowth {
    let stats = std::cell::RefCell::new(SettledLoopGrowth::default());
    let facts = call_facts_with_growth(module, false, Some(&stats));
    for (id, function) in module.functions.iter().enumerate() {
        let _ = check_body_with_growth(
            module,
            function.parameters.iter(),
            &function.body,
            false,
            &facts,
            function.is_once,
            module.user_drops.values().any(|drop| *drop == id),
            facts.contract(module, id),
            &mut Vec::new(),
            None,
            None,
            Some((id, &stats)),
        );
    }
    stats.into_inner()
}

/// The consuming reads of Copy values that need a drop, per function of a checked module (A15).
pub(crate) fn copy_reads(module: &CheckedModule) -> Vec<Vec<CopyRead>> {
    copy_reads_where(module, &call_facts(module, false), |_| true)
}

/// `copy_reads` of the functions of user modules, and none of the others, from `facts` when the
/// module's check kept them: `copies::costly_sites` reports only those (PB08 O4).
pub(crate) fn copy_reads_of_users(
    module: &CheckedModule,
    facts: Option<&CopyFacts>,
) -> Vec<Vec<CopyRead>> {
    let user = |function: &crate::check::CheckedFunction| {
        function.origin.module == crate::check::ModuleOrigin::User
    };
    match facts {
        Some(CopyFacts(facts)) => copy_reads_where(module, facts, user),
        None => copy_reads_where(module, &call_facts(module, false), user),
    }
}

/// The consuming reads of the functions that `keep` accepts; the others have none.
fn copy_reads_where(
    module: &CheckedModule,
    facts: &CallFacts,
    keep: impl Fn(&crate::check::CheckedFunction) -> bool,
) -> Vec<Vec<CopyRead>> {
    let mut reads = Vec::with_capacity(module.functions.len());
    for (id, function) in module.functions.iter().enumerate() {
        let mut copies = Vec::new();
        if !keep(function) {
            reads.push(copies);
            continue;
        }
        let _ = check_body(
            module,
            function.parameters.iter(),
            &function.body,
            false,
            facts,
            function.is_once,
            module.user_drops.values().any(|drop| *drop == id),
            facts.contract(module, id),
            &mut Vec::new(),
            Some(&mut copies),
            None,
        );
        reads.push(copies);
    }
    reads
}

/// The functions that one worker checks before a check uses another thread, and how many a worker
/// takes at a time.
const FUNCTIONS_PER_WORKER: usize = 64;
const FUNCTION_CHUNK: usize = 8;

fn check_functions_precomputed(
    module: &CheckedModule,
    infer: bool,
    facts: &CallFacts,
    precomputed: &[Option<BTreeSet<String>>],
    parallelism: Parallelism,
) -> Result<Vec<BTreeSet<String>>, Vec<Diagnostic>> {
    check_functions_precomputed_with_list_moves(module, infer, facts, precomputed, parallelism)
        .map(|(constraints, _)| constraints)
}

fn check_functions_precomputed_with_list_moves(
    module: &CheckedModule,
    infer: bool,
    facts: &CallFacts,
    precomputed: &[Option<BTreeSet<String>>],
    parallelism: Parallelism,
) -> Result<(Vec<BTreeSet<String>>, ConsumingListMap), Vec<Diagnostic>> {
    let mut constraints = Vec::new();
    let mut consuming_list = BTreeMap::new();
    let mut diagnostics = Diagnostics::new(0);
    let count = module.functions.len();
    ordered_for_each(
        count,
        parallelism.workers(count, FUNCTIONS_PER_WORKER),
        FUNCTION_CHUNK,
        None,
        |id| {
            if let Some(Some(cached)) = precomputed.get(id) {
                return Some((Vec::new(), Ok((cached.clone(), BTreeSet::new()))));
            }
            let function = &module.functions[id];
            let scalar = !infer && ownership_free(&function.body);
            if scalar && !cfg!(debug_assertions) {
                return None;
            }
            let mut recovered = Vec::new();
            let checked = check_body_with_list_moves(
                module,
                function.parameters.iter(),
                &function.body,
                infer,
                facts,
                function.is_once,
                module.user_drops.values().any(|drop| *drop == id),
                facts.contract(module, id),
                &mut recovered,
                None,
                None,
                None,
            );
            if scalar {
                debug_assert!(recovered.is_empty());
                debug_assert!(
                    matches!(&checked, Ok((required, consuming)) if required.is_empty() && consuming.is_empty())
                );
            }
            for error in &mut recovered {
                if !infer {
                    instance_call_site(module, id, error);
                }
                default_parameter_hint(module, function, error);
            }
            let checked = checked.map_err(|mut error| {
                if !infer {
                    instance_call_site(module, id, &mut error);
                }
                default_parameter_hint(module, function, &mut error);
                error
            });
            Some((recovered, checked))
        },
        |id, outcome| {
            if diagnostics.is_full() {
                return ControlFlow::Break(());
            }
            let Some((recovered, checked)) = outcome.get() else {
                constraints.push(BTreeSet::new());
                return ControlFlow::Continue(());
            };
            diagnostics.extend(recovered);
            match checked {
                Ok((required, consuming)) => {
                    if !consuming.is_empty() {
                        consuming_list.insert(id, consuming);
                    }
                    constraints.push(required);
                }
                Err(error) => diagnostics.push(error),
            }
            ControlFlow::Continue(())
        },
    );
    if diagnostics.is_empty() {
        debug_assert!(
            facts.failed.iter().all(|&failed| !failed),
            "ownership check succeeded while call facts marked a function failed: {:?}",
            facts.failed
        );
        Ok((constraints, consuming_list))
    } else {
        Err(diagnostics.into_vec())
    }
}

fn is_lifted_lambda(function: &crate::check::CheckedFunction) -> bool {
    matches!(function.module.as_str(), "$lambda" | "$once")
}

/// The first function outside `lambda` that builds it with `E::Closure`.
fn enclosing_closure_owner(module: &CheckedModule, lambda: usize) -> Option<usize> {
    module
        .functions
        .iter()
        .enumerate()
        .filter(|(owner, _)| *owner != lambda)
        .find_map(|(owner, function)| {
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                if matches!(expression.kind, E::Closure(id, _) if id == lambda) {
                    return Some(owner);
                }
                pending.extend(expression.children());
            }
            None
        })
}

/// GA27 (S4): where an ownership error that the check of a specialized body found is reported.
/// One inside a std function moves to the call in the user's code that uses the function with
/// these types, found by walking up callers that are std functions (at most 16 steps); the std
/// place stays as a note, and the help, which names std locals, gives way to one about the call.
/// One inside an instance of a user generic function keeps its place and notes the call that
/// uses these types. Nothing changes when no such call is found. The calls are searched only for
/// an error, so a program that checks pays nothing (D7).
fn instance_call_site(module: &CheckedModule, id: usize, error: &mut Diagnostic) {
    // GC67: unwind lifted lambdas (`$lambda` / `$once`) to their enclosing named function first,
    // so the std/monomorphization check, caller walk, and note name/signature use that function.
    let mut id = id;
    for _ in 0..16 {
        if !is_lifted_lambda(&module.functions[id]) {
            break;
        }
        let Some(owner) = enclosing_closure_owner(module, id) else {
            return;
        };
        id = owner;
    }
    if is_lifted_lambda(&module.functions[id]) {
        return;
    }
    let function = &module.functions[id];
    let std = function.origin.module == crate::check::ModuleOrigin::Std;
    if !std && !function.name.contains(".$mono.") {
        return;
    }
    let mut callee = id;
    for _ in 0..16 {
        let Some((caller, call)) = first_call(module, callee) else {
            return;
        };
        if !std {
            error.add_related(
                RelatedRole::ViaCall,
                "used with these types by this call",
                call,
            );
            return;
        }
        if module.functions[caller].origin.module != crate::check::ModuleOrigin::Std {
            let name = function.qualified_name();
            let name = name.split(".$mono.").next().unwrap_or(&name);
            let signature = function.signature.as_type().display(&module.types());
            let place = std::mem::replace(&mut error.span, call);
            error.add_related(
                RelatedRole::Note,
                format!("reported inside '{name}', which this call uses as '{signature}'"),
                place,
            );
            error.help = Some("the standard library function cannot be used with these types here; call it with other types or write the loop at this call".into());
            return;
        }
        callee = caller;
    }
}

/// The first direct call of function `callee` outside its own body, in function order and then
/// in source order: the calling function and the span of the call. A pipeline application
/// (`lend |> Iter.last`, `xs |> f a`) counts with the span of the whole pipeline.
fn first_call(module: &CheckedModule, callee: usize) -> Option<(usize, Span)> {
    module
        .functions
        .iter()
        .enumerate()
        .filter(|(caller, _)| *caller != callee)
        .find_map(|(caller, function)| {
            let mut first: Option<Span> = None;
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                let target = match &expression.kind {
                    E::Call(target, _) => Some(&**target),
                    E::Binary(BinaryOp::Pipe, _, right) => Some(piped_application(right).0),
                    _ => None,
                };
                if let Some(target) = target
                    && matches!(target.kind, E::Function(crate::check::FunctionRef::User(id)) if id == callee)
                    && first.is_none_or(|span| expression.span.start < span.start)
                {
                    first = Some(expression.span);
                }
                pending.extend(expression.children());
            }
            first.map(|span| (caller, span))
        })
}

fn default_parameter_hint(
    module: &CheckedModule,
    function: &crate::check::CheckedFunction,
    error: &mut Diagnostic,
) {
    if error.code != "E1012"
        || error.message != "cannot move a non-Copy value out of a reference"
        || !function.read_by_default.iter().any(|read| *read)
    {
        return;
    }
    let mut pending = vec![&function.body];
    while let Some(expression) = pending.pop() {
        if expression.span == error.span {
            let mut root = expression;
            loop {
                match &root.kind {
                    E::Field(value, _) | E::Dereference(value) => root = value,
                    E::RecordUpdate { base, .. } => root = base,
                    _ => break,
                }
            }
            if let E::Local(id) = root.kind
                && let Some((index, parameter)) = function
                    .parameters
                    .iter()
                    .enumerate()
                    .find(|(_, parameter)| parameter.id == id)
                && function.read_by_default.get(index) == Some(&true)
                && let Type::Reference(inner, _) = &parameter.ty
            {
                crate::check::read_only_hint(
                    error,
                    &parameter.name,
                    &inner.display(&module.types()),
                    function.origin.pure,
                );
                return;
            }
        }
        pending.extend(expression.children());
    }
}

/// These expressions cannot move ownership, create a loan, or observe a borrowed
/// environment. Type changes and generated call ids alone are not such a proof.
fn ownership_free(body: &TypedExpr) -> bool {
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        if !matches!(
            expression.ty,
            Type::Integer(..)
                | Type::Binary(_)
                | Type::Decimal(_)
                | Type::FixedPoint(..)
                | Type::Rational(_)
                | Type::Simd(_)
                | Type::Bool
                | Type::Unit
                | Type::Char
                | Type::Utf8Char
        ) || !matches!(
            expression.kind,
            E::Int(_)
                | E::Float(_)
                | E::Bool(_)
                | E::Unit
                | E::Local(_)
                | E::Unary(..)
                | E::Cast(_)
                | E::SaturatingIndex(_)
                | E::FromEnd { .. }
                | E::Binary(..)
                | E::If { .. }
        ) {
            return false;
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("classifying scalar ownership cannot fail");
    }
    true
}

/// The region contracts that a checked body proves (its result) and relies on (its callbacks and
/// the regions of its parameters' slots).
#[derive(Clone, Copy, Default)]
struct Contract<'a> {
    result: Option<&'a RegionSources>,
    callbacks: &'a [CallbackContract],
    slots: Option<&'a RegionSlots>,
    /// The body is the generated function that applies a builtin to its own parameters
    /// (`src/closures.rs`, module `$builtin`), whose callers are checked instead.
    builtin_wrapper: bool,
    /// Whether the body, or one that it is lifted from or that is lifted from it, lends a way to
    /// write (an exclusive reference or a mutable cell) to other code (A28, `lending_bodies`);
    /// `None` asks the body alone when a read through needs it.
    lends_mutable: Option<bool>,
    /// A31: how many of the first parameters are the captures of a lifted lambda (or the
    /// captures and the functions of the `let rec` group of a lambda that is not lifted).
    captures: usize,
    /// A34 (`fvdrop`): edition-2027 read-by-default parameter flags of the function.
    read_by_default: &'a [bool],
    /// A39: whether this body uses edition 2027+ record-field exclusive borrow rules.
    field_borrows: bool,
    /// GA27 / GD62: whether this body belongs to the standard library.
    in_std: bool,
}

impl<'a> Contract<'a> {
    fn of(function: &'a crate::check::CheckedFunction) -> Self {
        Self {
            result: function.region_sources.as_ref(),
            callbacks: &function.callback_contracts,
            slots: function.region_slots.as_ref(),
            builtin_wrapper: function.module == "$builtin",
            lends_mutable: None,
            captures: function.capture_count,
            read_by_default: &function.read_by_default,
            field_borrows: function.origin.field_borrows,
            in_std: function.origin.module == crate::check::ModuleOrigin::Std,
        }
    }
}

/// A13 Phase 2: what a region slot of a parameter stands for, by its external root and slot.
#[derive(Default)]
struct ExternalSlot {
    /// The declared region that the slot names.
    region: Option<usize>,
    /// The loans that stand for the borrows inside the targets of the slot's references, when
    /// the parameter's type names their region apart from the references' own.
    target: BTreeSet<usize>,
    /// The declared regions of those borrows; storing through the slot's references needs them.
    target_regions: BTreeSet<usize>,
}

#[allow(clippy::too_many_arguments)]
fn check_body<'a>(
    module: &'a CheckedModule,
    parameters: impl Clone + Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
    infer: bool,
    facts: &CallFacts,
    task: bool,
    user_drop: bool,
    contract: Contract<'a>,
    recovered: &mut Vec<Diagnostic>,
    copies: Option<&mut Vec<CopyRead>>,
    events: Option<&mut Vec<OwnershipEvent>>,
) -> Result<BTreeSet<String>, Diagnostic> {
    check_body_with_growth(
        module, parameters, body, infer, facts, task, user_drop, contract, recovered, copies,
        events, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn check_body_with_growth<'a>(
    module: &'a CheckedModule,
    parameters: impl Clone + Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
    infer: bool,
    facts: &CallFacts,
    task: bool,
    user_drop: bool,
    contract: Contract<'a>,
    recovered: &mut Vec<Diagnostic>,
    copies: Option<&mut Vec<CopyRead>>,
    events: Option<&mut Vec<OwnershipEvent>>,
    growth_stats: Option<(usize, &std::cell::RefCell<SettledLoopGrowth>)>,
) -> Result<BTreeSet<String>, Diagnostic> {
    check_body_with_list_moves(
        module,
        parameters,
        body,
        infer,
        facts,
        task,
        user_drop,
        contract,
        recovered,
        copies,
        events,
        growth_stats,
    )
    .map(|(required, _)| required)
}

/// Retries checking a body when an `E1012` asks to turn list-match arms into consuming arms
/// (`Checker::retry_consuming_list`), so `check_body_with_list_moves`, `check_facts`, and
/// `drops_stop_reads` share the same retry rule (GD62).
fn check_with_list_moves<T>(
    mut attempt: impl FnMut(&BTreeSet<usize>) -> (Result<T, Diagnostic>, BTreeSet<usize>),
) -> (Result<T, Diagnostic>, BTreeSet<usize>) {
    let mut forced = BTreeSet::new();
    loop {
        let (result, retry) = attempt(&forced);
        match result {
            Err(err) if err.code == "E1012" && !retry.is_empty() => {
                let before = forced.len();
                forced.extend(retry);
                if forced.len() == before {
                    return (Err(err), forced);
                }
            }
            other => return (other, forced),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_body_with_list_moves<'a>(
    module: &'a CheckedModule,
    parameters: impl Clone + Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
    infer: bool,
    facts: &CallFacts,
    task: bool,
    user_drop: bool,
    contract: Contract<'a>,
    recovered: &mut Vec<Diagnostic>,
    mut copies: Option<&mut Vec<CopyRead>>,
    mut events: Option<&mut Vec<OwnershipEvent>>,
    growth_stats: Option<(usize, &std::cell::RefCell<SettledLoopGrowth>)>,
) -> Result<(BTreeSet<String>, BTreeSet<usize>), Diagnostic> {
    let params: Vec<&Local> = parameters.collect();
    let drops_stop = drops_stop_reads(
        module,
        params.iter().copied(),
        body,
        infer,
        facts,
        task,
        user_drop,
        contract,
        growth_stats,
    );
    let rvalue_temps = collect_rvalue_borrow_locals(module, params.iter().copied(), body);
    let saved_recovered = recovered.len();
    let saved_copies = copies.as_deref().map(Vec::len);
    let saved_events = events.as_deref().map(Vec::len);
    let (result, forced_consuming) = check_with_list_moves(|forced_consuming| {
        if !forced_consuming.is_empty() {
            recovered.truncate(saved_recovered);
            if let (Some(copies), Some(len)) = (copies.as_deref_mut(), saved_copies) {
                copies.truncate(len);
            }
            if let (Some(events), Some(len)) = (events.as_deref_mut(), saved_events) {
                events.truncate(len);
            }
        }
        let mut checker = start_checker(
            module,
            params.iter().copied(),
            body,
            &rvalue_temps,
            infer,
            facts,
            task,
            user_drop,
            contract,
            recovered,
            copies.as_deref_mut(),
            events.as_deref_mut(),
        );
        checker.forced_consuming_list = forced_consuming.clone();
        checker.drops_stop_reads = drops_stop;
        checker.growth_stats = growth_stats;
        let run = (|| -> Result<BTreeSet<String>, Diagnostic> {
            let (result, early_returns) = checker.eval_function_body(body)?;
            if let Some(deferred) = checker.deferred.first() {
                return Err(deferred.clone());
            }
            if checker.reachable {
                checker.check_parameter_drop_order(params.iter().copied(), body.span)?;
            }
            if checker.events.is_some() {
                let end = Span {
                    start: body.span.end,
                    ..body.span
                };
                let ids: Vec<usize> = params.iter().map(|parameter| parameter.id).collect();
                checker.drop_events(&ids, end);
            }
            for (early_val, early_span) in &early_returns {
                let early_site = TypedExpr {
                    kind: E::Unit,
                    ty: body.ty.clone(),
                    span: *early_span,
                };
                checker.check_result(
                    params.iter().copied(),
                    &early_site,
                    task,
                    contract,
                    early_val.clone(),
                )?;
            }
            checker.check_result(params.iter().copied(), body, task, contract, result)?;
            if let Some(events) = checker.events.take() {
                // With the Copy variables that the whole body needs, a move of a type that is Copy
                // (a type variable, or an array, tuple, record or union of such) is a copy.
                events.retain(|event| !event.moved.as_ref().is_some_and(|ty| checker.is_copy(ty)));
                events.sort_by_key(|event| (event.span.start, event.span.end, event.kind));
                events.dedup();
            }
            Ok(std::mem::take(&mut checker.copy_variables))
        })();
        let retry = std::mem::take(&mut checker.retry_consuming_list);
        (run, retry)
    });
    result.map(|required| (required, forced_consuming))
}

/// A checker for `body` whose parameters hold the loans that stand for their callers' borrows.
#[allow(clippy::too_many_arguments)]
fn start_checker<'a, 'run>(
    module: &'a CheckedModule,
    parameters: impl Clone + Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
    rvalue_temps: &'a [(usize, Local)],
    infer: bool,
    facts: &'run CallFacts,
    task: bool,
    user_drop: bool,
    contract: Contract<'a>,
    recovered: &'run mut Vec<Diagnostic>,
    copies: Option<&'run mut Vec<CopyRead>>,
    events: Option<&'run mut Vec<OwnershipEvent>>,
) -> Checker<'a, 'run> {
    let param_ids: BTreeSet<usize> = parameters.clone().map(|local| local.id).collect();
    let mut declarations: BTreeMap<_, _> =
        parameters.clone().map(|local| (local.id, local)).collect();
    collect_declarations(body, &mut declarations);
    let mut rvalue_temp_map = BTreeMap::new();
    for (expr_ptr, local) in rvalue_temps {
        declarations.insert(local.id, local);
        rvalue_temp_map.insert(*expr_ptr, local.id);
    }
    let mut checker = Checker {
        module,
        body,
        declarations,
        state: State::default(),
        loans: Vec::new(),
        held: Vec::new(),
        loop_flows: Vec::new(),
        try_flows: Vec::new(),
        return_flow: control::ReturnFlow {
            locals: param_ids,
            exits: Vec::new(),
        },
        reachable: true,
        external: BTreeSet::new(),
        slots: BTreeMap::new(),
        infer,
        copy_variables: BTreeSet::new(),
        facts,
        recovered,
        copies,
        events,
        reported: BTreeSet::new(),
        callbacks: contract
            .callbacks
            .iter()
            .map(|callback| {
                (
                    parameters.clone().nth(callback.parameter).unwrap().id,
                    callback,
                )
            })
            .collect(),
        // `Drop.drop` borrows the dropped value through its only parameter.
        drop_root: user_drop.then(|| usize::MAX - parameters.clone().next().unwrap().id),
        later_use_budget: LATER_USE_NODES,
        compound_guard_help: BTreeMap::new(),
        tuple_assign_stack: Vec::new(),
        builtin_wrapper: contract.builtin_wrapper,
        field_borrows: contract.field_borrows,
        in_std: contract.in_std,
        lends_mutable: contract.lends_mutable,
        dropped: None,
        drop_types: BTreeMap::new(),
        read_through_used: false,
        drops_stop_reads: false,
        stores: None,
        deferred: Vec::new(),
        parameter_roots: parameters
            .clone()
            .enumerate()
            .map(|(index, parameter)| (usize::MAX - parameter.id, index))
            .collect(),
        path_copies: BTreeMap::new(),
        capture_roots: parameters
            .clone()
            .take(contract.captures)
            .map(|parameter| usize::MAX - parameter.id)
            .collect(),
        cell_types: BTreeMap::new(),
        shared_cell_types: BTreeMap::new(),
        hidden_types: BTreeMap::new(),
        shared_targets: BTreeMap::new(),
        argument_types: BTreeMap::new(),
        known: BTreeMap::new(),
        known_parts: BTreeMap::new(),
        bound: BTreeMap::new(),
        projections: BTreeMap::new(),
        store_memo: None,
        store_changes: 0,
        hidden_log: Vec::new(),
        drop_site: None,
        bound_next: false,
        tail_bound: false,
        dropping: BTreeSet::new(),
        read_by_default: contract.read_by_default,
        local_param_parts: BTreeMap::new(),
        fresh_locals: BTreeSet::new(),
        replaced_root: None,
        owner_scan: None,
        drop_hidden_types: BTreeMap::new(),
        drop_hiding: false,
        unseen_depth: 0,
        exports: Vec::new(),
        exported: BTreeSet::new(),
        export_walks: BTreeMap::new(),
        hidden_walks: BTreeMap::new(),
        exporting: false,
        views: BTreeSet::new(),
        pattern_locals: BTreeSet::new(),
        drop_read_types: BTreeMap::new(),
        drop_read_locals: BTreeMap::new(),
        binding_order: BTreeMap::new(),
        next_binding: 0,
        handed: BTreeSet::new(),
        shared_copies: BTreeMap::new(),
        ordered_copies: BTreeMap::new(),
        ordered_loans: BTreeSet::new(),
        direct_shares: BTreeSet::new(),
        exact_loans: BTreeSet::new(),
        holding_loans: BTreeSet::new(),
        kept_copies: BTreeMap::new(),
        pointing: BTreeMap::new(),
        borrow_loans: BTreeMap::new(),
        inexact_borrows: BTreeSet::new(),
        captured_loans: BTreeMap::new(),
        inexact_captures: BTreeSet::new(),
        parameter_paths: std::cell::RefCell::new(BTreeMap::new()),
        parameter_path_steps: std::cell::Cell::new(0),
        matched_by: None,
        injections: BTreeSet::new(),
        checking_contents: false,
        last_deref_all_through: false,
        last_read_via: BTreeSet::new(),
        last_read_places: Vec::new(),
        operand_guards: Vec::new(),
        operand_guard_depth: 0,
        in_pattern_borrow: false,
        rvalue_temps: rvalue_temp_map,
        stmt_temps: Vec::new(),
        reserved_loans: BTreeSet::new(),
        reserving_mut_arg: false,
        reserving_borrow: false,
        just_reserved: Vec::new(),
        approved_exclusive_callback: None,
        piped_call_arg: false,
        call_has_piped: false,
        growth_stats: None,
        forced_consuming_list: BTreeSet::new(),
        list_view_loans: BTreeMap::new(),
        retry_consuming_list: BTreeSet::new(),
    };
    if !infer && facts.seeded {
        known_functions(
            module,
            body,
            &mut checker.known,
            &mut checker.known_parts,
            &mut checker.bound,
            &mut checker.projections,
        );
    }
    for (index, parameter) in parameters.clone().enumerate() {
        let mut value = Value::default();
        // An `Owned.Function` holds no borrow: `Owned.function` rejects an argument that holds one
        // (A30), and its representation is opaque, so nothing else makes one. A parameter of that
        // type, or of a record, tuple, container or union that can hold borrows only in owned
        // functions, or a capture of one, lends the caller's nothing; an owned lambda or a
        // tzroutine body may then capture it, as `ErrGroup.start` does.
        let types = module.types();
        if !task && parameter.ty.carries_loans_beside_owned_functions(&types) {
            checker.external_loans(parameter, index, contract.slots, &mut value);
        }
        // A31: an immutable reference parameter points at its target, the place of its loan.
        if matches!(parameter.ty, Type::Reference(..))
            && !parameter.mutable
            && !value.loans.is_empty()
        {
            checker.pointing.insert(parameter.id, value.loans.clone());
        }
        checker
            .state
            .locals
            .insert(parameter.id, (parameter, value));
    }
    checker
}

/// The ownership events of the abstract bodies of `functions` (G26 phase 5): each body is
/// checked once more, as the inference does, with an event sink.
pub(crate) fn events_abstract(
    module: &CheckedModule,
    functions: &[usize],
) -> BTreeMap<usize, Vec<OwnershipEvent>> {
    let facts = call_facts(module, true);
    let mut result = BTreeMap::new();
    for &id in functions {
        let Some(function) = module.functions.get(id) else {
            continue;
        };
        let mut events = Vec::new();
        let checked = check_body(
            module,
            function.parameters.iter(),
            &function.body,
            true,
            &facts,
            function.is_once,
            module.user_drops.values().any(|drop| *drop == id),
            facts.contract(module, id),
            &mut Vec::new(),
            None,
            Some(&mut events),
        );
        if checked.is_ok() {
            result.insert(id, events);
        }
    }
    result
}

// Unknown results retain their input loans. Only proven closed snapshots can end a curried stage's loans.
pub(crate) fn owned(ty: &Type, module: &CheckedModule) -> bool {
    module
        .types()
        .remembered(ty, crate::check::recursive::TypeFact::Owned, || {
            if module.types().recursive(ty) {
                return !ty.carries_loans(&module.types());
            }
            match ty {
                Type::Variable(_) | Type::Infer(_) | Type::Reference(..) | Type::Function(..) => {
                    false
                }
                // `dyn C {r}` holds the borrows that it was built from (A14 Phase 2).
                Type::Dyn(dyn_type) => !dyn_type.borrowed,
                Type::Array(element)
                | Type::List(element)
                | Type::Vec(element)
                | Type::FixedArray(element, _)
                | Type::Shared(element, _) => owned(element, module),
                Type::Tuple(elements) => elements.iter().all(|ty| owned(ty, module)),
                Type::Record(id, arguments) => {
                    module
                        .types()
                        .record_fields_all(*id, arguments, |ty| owned(ty, module))
                }
                Type::Union(id, arguments) => {
                    module
                        .types()
                        .union_payloads_all(*id, arguments, |ty| owned(ty, module))
                }
                _ => true,
            }
        })
}
fn closed(
    expression: &TypedExpr,
    module: &CheckedModule,
    known: &[bool],
    locals: &BTreeMap<usize, bool>,
) -> bool {
    if owned(&expression.ty, module) {
        return true;
    }
    match &expression.kind {
        E::Function(_)
        | E::GenericFunction(..)
        | E::CaseConstructor { .. }
        | E::Method(..)
        | E::TypeFunction(..)
        | E::RoutineGo(_)
        | E::SelectWait(_)
        | E::Parallel(..) => true,
        E::Local(id) => locals.get(id).copied().unwrap_or(false),
        E::Construct { payload, .. } => payload
            .as_ref()
            .is_none_or(|value| closed(value, module, known, locals)),
        E::Lambda(lam) => lam
            .captures
            .iter()
            .all(|local| owned(&local.ty, module) || locals.get(&local.id) == Some(&true)),
        E::Closure(_, captures) | E::Array(captures) | E::List(captures) | E::Tuple(captures) => {
            captures
                .iter()
                .all(|value| closed(value, module, known, locals))
        }
        E::NewArray(_, initializer) | E::NewList(_, initializer) | E::NewLiteral(initializer) => {
            closed(initializer, module, known, locals)
        }
        E::Record(_) | E::RecordUpdate { .. } => expression
            .children()
            .into_iter()
            .all(|value| closed(value, module, known, locals)),
        E::If {
            then_branch,
            else_branch,
            ..
        } => {
            closed(then_branch, module, known, locals) && closed(else_branch, module, known, locals)
        }
        E::Block { bindings, result } => {
            let mut locals = locals.clone();
            for (local, value) in bindings {
                let value = !local.mutable && closed(value, module, known, &locals);
                locals.insert(local.id, value);
            }
            closed(result, module, known, &locals)
        }
        E::Call(callee, arguments) => {
            let complete_closed = match callee.kind {
                E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                    arguments.len() == module.functions[id].parameters.len() && known[id]
                }
                _ => false,
            };
            complete_closed
                || (closed(callee, module, known, locals)
                    && arguments
                        .iter()
                        .all(|value| closed(value, module, known, locals)))
        }
        E::Field(value, _) | E::Index(value, _) | E::UnionPayload { value, .. } => {
            closed(value, module, known, locals)
        }
        _ => false,
    }
}
fn all_early_returns_closed(
    expression: &TypedExpr,
    module: &CheckedModule,
    known: &[bool],
    locals: &BTreeMap<usize, bool>,
) -> bool {
    match &expression.kind {
        E::Lambda(..) => true,
        E::Return(value) => {
            closed(value, module, known, locals)
                && all_early_returns_closed(value, module, known, locals)
        }
        E::Block { bindings, result } => {
            let mut locals = locals.clone();
            for (local, value) in bindings {
                if !all_early_returns_closed(value, module, known, &locals) {
                    return false;
                }
                let ok = !local.mutable && closed(value, module, known, &locals);
                locals.insert(local.id, ok);
            }
            all_early_returns_closed(result, module, known, &locals)
        }
        _ => expression
            .children()
            .into_iter()
            .all(|child| all_early_returns_closed(child, module, known, locals)),
    }
}

fn closed_returns(module: &CheckedModule) -> Vec<bool> {
    let mut known = vec![false; module.functions.len()];
    loop {
        let mut changed = false;
        for (id, function) in module.functions.iter().enumerate() {
            if !known[id]
                && closed(&function.body, module, &known, &BTreeMap::new())
                && all_early_returns_closed(&function.body, module, &known, &BTreeMap::new())
            {
                known[id] = true;
                changed = true;
            }
        }
        if !changed {
            return known;
        }
    }
}

/// A31: which loans of an argument a store fact stores: those of the argument's value itself, or
/// those of the borrows inside the target of the reference that it is (`Value::through`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Value,
    Contents,
}

/// A31: where a storage is dropped, for the drop-order rule (`Checker::borrow_dropped_first`).
/// The ranks of one kind compare storages that one check sees together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropSlot {
    /// A local of scopes that end together, by the order of its binding: the locals of a block
    /// where it ends, the parameters of a body where it ends (after its locals), the pattern
    /// variables and pattern temporaries of a match arm where it ends, the locals of the scopes
    /// that a `break`, `continue` or a raise leaves. They are dropped in the reverse order of
    /// their bindings: a larger rank is dropped first.
    Scoped(usize),
    /// A temporary that a call borrows, by the source position where it is made: the lowering
    /// drops the borrowed temporaries of a call right after it returns (`release_operands`), in
    /// the order in which they were made (the operands from left to right, the left side of a
    /// pipeline first), before the locals that are in scope there. A `break`, `continue` or raise
    /// that leaves while they are pending drops them in the reverse order (`emit_loop_jump`,
    /// `raise`), but it can only happen while the call's arguments are evaluated, before the
    /// call: no store of the call has kept a borrow of one in another yet, so only the order
    /// after the call counts.
    Temporary(usize),
    /// A storage whose drop position the check does not know: a value that a callee passed on
    /// (a part of a temporary, or a value that the callee made).
    Unknown,
}

impl DropSlot {
    /// Whether this storage may be dropped before `holder` (or at the same time): an unknown
    /// position counts.
    fn dropped_before(self, holder: DropSlot) -> bool {
        match (self, holder) {
            (DropSlot::Scoped(source), DropSlot::Scoped(holder)) => source > holder,
            (DropSlot::Temporary(source), DropSlot::Temporary(holder)) => source <= holder,
            // A local that is in scope where the call returns outlives its temporaries.
            (DropSlot::Scoped(_), DropSlot::Temporary(_)) => false,
            (DropSlot::Temporary(_), DropSlot::Scoped(_))
            | (DropSlot::Unknown, _)
            | (_, DropSlot::Unknown) => true,
        }
    }
}

/// A31: what a holder keeps a borrow of, for the drop-order rule (`Checker::borrow_dropped_first`):
/// a part of itself (at `fields`; with `proven`, a callee showed the order of the parts inside
/// it, `StoreFacts::ordered`), or another storage.
#[derive(Clone, Copy, Debug)]
enum Borrowed<'f> {
    Part { fields: &'f [usize], proven: bool },
    Other(DropSlot),
}

/// A31: where an argument of a call of a function-valued parameter comes from: the parameters
/// (or the contents of their targets) whose loans it holds, whether it holds a loan of a local
/// value of the body, and whether it is a borrowed temporary (`Arg::temporary`, `Arg::dying`).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Source {
    parameters: BTreeSet<(usize, Part)>,
    local: bool,
    /// The argument holds a borrow of the target of a parameter through which the body writes
    /// after the call, which may free what the borrow points at (`Checker::overwrite_handed`):
    /// the function value that runs must not keep it beyond the call, as with a borrow of a
    /// local value (`local`).
    overwritten: bool,
    temporary: bool,
    /// The argument is a reference to a temporary of the body (`Arg::dying`).
    dying: bool,
    /// The argument is a reference itself (`Arg::lent`).
    lent: bool,
    /// The argument's type may hold a function value that owns the cell that it writes, or
    /// reaches a cell (`Arg::hides`).
    hides: bool,
    /// The argument's type may be a place that a store reaches through it other than by running
    /// the code of a function value that it holds (`Arg::target`, `may_reach_store_beside_code`).
    target: bool,
    /// The argument holds the borrow of a lock's contents that the lock lends to its callback
    /// (`Arg::locked`).
    locked: bool,
    /// The parameters of `parameters` whose `Part::Value` loans in the argument are all shared
    /// borrows of what an exclusive reference parameter points at (`ref r.name`), as for
    /// `StoreFacts::shared_only`: a caller that passes a fresh exclusive borrow there passes on a
    /// shared borrow of the same place (`Checker::shared_copy`).
    shared: BTreeSet<usize>,
    /// The type of the value passed, as the body sees it (`Arg::ty`, `Checker::value_type`): a
    /// borrowed temporary is a shared reference to it. The specialized bodies, which decide, have
    /// concrete types.
    ty: Option<Type>,
    /// The argument is the parameter with this index itself, passed on unchanged (`f p`, or a
    /// value that a callee passed on from such an argument): the caller's argument for it is the
    /// value passed, so the drop-order rule knows its expression (`Arg::origin`).
    passed: Option<usize>,
    /// For a reference parameter of `parameters` (`Part::Value`) all of whose loans in the
    /// argument are shared borrows of parts of its target (`f (ref p.h) (ref p.s)`), the parts
    /// (`Checker::self_path`, bounded as `StoreFacts::self_paths` is): the caller passes shared
    /// borrows of those parts of its argument's place (`Checker::path_copy`), so that a function
    /// value that keeps one in another part of the same value keeps a borrow of that part only,
    /// which the drop order of the value's parts decides. Without an entry, the whole target.
    paths: BTreeMap<usize, BTreeSet<Vec<usize>>>,
    /// For a reference parameter of `parameters` without `paths` all of whose loans in the
    /// argument are shared borrows of parts of its target at places that also step into elements
    /// (`f (ref values[index])`, which `Array.iterr` passes on), the parts. They decide no drop
    /// order between two arguments (an element place stands for every element), so only a caller
    /// whose argument points at its place (`Checker::argument_points`) passes shared borrows of
    /// those parts of it (`Checker::path_copy`), which `pointing` then says point at their places.
    element_paths: BTreeMap<usize, BTreeSet<Vec<usize>>>,
    /// The parameters whose `paths` or `element_paths` stand for larger parts than the places of
    /// some loans (`add_place_path`: a place of more than `SELF_PATH_FIELDS` fields, or one inside
    /// another recorded place, `if k > 0 then ref x.a.e[0] else ref x.a`): a path then names a
    /// part that holds the borrowed place, of which the caller makes a copy that is not exact
    /// (`Checker::path_copy`), and the argument points at no recorded place (`pointing`).
    coarse: BTreeSet<usize>,
    /// The argument is a reference that points at the place of one of its loans
    /// (`Checker::argument_points`), each of them a whole target of `parameters` (`Part::Value`)
    /// or a part of one at `paths` or `element_paths` that is not `coarse`: the caller's value for
    /// it points so when its arguments for those parameters do (`Arg::pointing`).
    pointing: bool,
    /// GD23: whether a write through this argument may reach a local variable of the body (a
    /// mutable reference or cell local, a closure whose facts write into its environment or pass
    /// an argument to another function value, or an unseen function value).
    keeps: bool,
    /// GD21: parameter indices reachable by following loans through local variables from this
    /// argument's store-target loans (as `Checker::apply_store_within` does).
    reaches: BTreeSet<usize>,
    /// GB17: for a reference argument, the provenance of what it points at (`Part::Contents`),
    /// or `None` when unknown (including when the referent holds a local or overwritten borrow).
    /// Replaces GD22's boolean `contents_from_outer` so callers both avoid false `E1013` errors
    /// on `Part::Contents` stores and still propagate the referent's actual loans.
    contents: Option<BTreeSet<(usize, Part)>>,
}

/// A31: a call of the function-valued parameter `callee` of a body with `arguments`; with a
/// `path`, of the function value at those tuple or record fields (or union payloads, `PAYLOAD`,
/// whatever the case, as for places: the cases that an OR pattern binds agree) of the parameter's
/// value (`\(use, z) -> use x`, `p.handler x`), through shared references
/// (`Checker::parameter_path`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct HigherOrderCall {
    callee: usize,
    path: Vec<usize>,
    arguments: Vec<Source>,
}

/// A31: what a call of a function may store, from its body (`store_facts`): `(from, part, to)`
/// stores the loans of argument `from` (`Part`) where the target of argument `to` reaches; a call
/// in `calls` runs a function-valued argument, whose own facts the caller substitutes; `top` may
/// store any argument that may hold loans wherever any argument reaches (a body that does not
/// check, or one that the budget did not settle).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StoreFacts {
    stores: BTreeSet<(usize, Part, usize)>,
    /// The entries of `stores` that only the drop of a value made (`Checker::drop_stores`): the
    /// drop of a value that the body got from argument `from`, judged by its type. A caller applies
    /// one only when its argument may run code when it is dropped (`value_runs_drop_code`): a
    /// record literal of a reference and a lambda that captured one runs none.
    drop_only: BTreeSet<(usize, Part, usize)>,
    /// The entries of `stores` whose argument `from` is an exclusive reference (`ref mut`) and
    /// whose stores were all of shared borrows of what it points at (`ref r.name`), never of the
    /// exclusive reference itself (`Checker::store_external`). A caller that passes a fresh
    /// exclusive borrow (`ref mut v0`) there keeps a shared borrow of the same place, not the
    /// exclusive one, which ends with the call (`Checker::shared_copy`): it may read `v0` while the
    /// place that took the borrow lives, as it may after storing `ref v0.name` itself.
    shared_only: BTreeSet<(usize, Part, usize)>,
    /// The entries of `stores` some of whose stores were of shared borrows of what the exclusive
    /// reference parameter `from` points at (a superset of `shared_only`). For an entry
    /// `(p, Part::Value, p)`, the body kept such a borrow in the value that `p` points at itself
    /// (`ref p.s` written into the cell of `p.h`): the caller's value then keeps a shared borrow of
    /// itself, whatever reference it passed (`Checker::apply_facts_once`), and code that the check
    /// does not see may do the same with a value of that type (`CallFacts::self_borrow_types`).
    shared_some: BTreeSet<(usize, Part, usize)>,
    /// The entries `(p, Part::Value, p)` of `stores` whose stores were all of borrows of a part of
    /// what the reference parameter `p` points at, kept in that same value, where the borrowed
    /// part is dropped after every part of the value whose drop may read borrows
    /// (`Checker::self_borrow_dropped_first`): `keep (ref pair)` that puts a borrow of `pair.s`
    /// into the cell of `pair.h`, declared before `s`. The drop order of the value's own parts
    /// keeps such a borrow valid, so a caller checks only the levels of its own value above the
    /// argument's place (`Checker::ordered_copy`).
    ordered: BTreeSet<(usize, Part, usize)>,
    /// For a reference parameter `p` with an entry `(p, Part::Value, p)`: the places, as fields
    /// from what `p` points at, of the borrows of its own target that the body kept in it (`[s]`
    /// for `ref p.s` written into the cell of `p.h`; `[]`, the whole target, when the place does
    /// not show, `self_path`). A caller keeps borrows of those parts of its argument's place
    /// (`Checker::path_copy`), so that a later write of another part (`p0.n = 9`) does not
    /// conflict with them. A path covers the longer paths that start with it (`add_self_path`).
    self_paths: BTreeMap<usize, BTreeSet<Vec<usize>>>,
    /// For an entry `(p, Part::Value, q)` with `p != q` and a reference parameter `p`: the places,
    /// as fields from what `p` points at, of the borrows of `p`'s target that the body stored where
    /// `q` reaches, as `self_paths` keeps them for the value itself (`[s]` for `ref b.s` written
    /// into the cell of `a.h`); the whole target (`[]`) for a borrow whose place is not the part
    /// that it borrows (`Checker::exact_loan`: `ref w.p.s` through a reference that the target
    /// holds). A caller that passes a shared reference there stores borrows of those parts of its
    /// argument's place (`Checker::kept_copy`): a borrow of a part that holds nothing (a string)
    /// is no place that a later store reaches through (`Checker::store_target`), and when the two
    /// arguments point at one value (`cross (ref p) (ref p)`), the drop order of the borrowed part
    /// decides the borrow that the value keeps of itself. An entry without paths stands for the
    /// whole target.
    kept_paths: BTreeMap<(usize, usize), BTreeSet<Vec<usize>>>,
    calls: BTreeSet<HigherOrderCall>,
    /// The loans of these arguments may be stored in an environment that the check cannot name
    /// (`Checker::store_hidden`): every value of the caller that may share one holds them.
    hidden: BTreeSet<(usize, Part)>,
    /// The entries of `hidden` that are shared borrows of what an exclusive reference parameter
    /// points at, as for `shared_only`.
    hidden_shared: BTreeSet<(usize, Part)>,
    top: bool,
}
#[path = "ownership/call_facts.rs"]
mod call_facts;
#[cfg(test)]
pub(crate) use call_facts::CALL_FACTS;
use call_facts::*;

fn error(kind: DiagnosticKind, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::of(kind, message, span)
}

/// The `E1012` for a use of the local `name` after its value (`whole`) or a part of it moved.
/// A name that the compiler generated (`$…`) is not shown, since nobody can write it.
///
/// The hidden parameter that a lambda, or a `def` through it, gets for a pattern (`$lambda12` for
/// `\((c as d): ref mut Counter) -> …`) cannot be named in the body. Only two things use it: the
/// pattern, and the function clauses that may follow the arrow (`\(s: string) -> | t -> …`), which
/// match the parameter itself again (`guarded_definition`). `rematched` is the span of those
/// clauses when the moved value is read as their subject; the error then points at them. Any other
/// second use is the pattern binding a value that is not Copy to a second name (`as`, `&`).
#[cold]
#[inline(never)]
fn use_after_move(name: &str, whole: bool, span: Span, rematched: Option<Span>) -> Diagnostic {
    let pattern_parameter = name
        .strip_prefix("$lambda")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
    if pattern_parameter && let Some(clauses) = rematched {
        return Diagnostic::of(
            DiagnosticKind::UseAfterMove,
            "use of moved or partially moved value: these clauses match the parameter again after its pattern moved the value",
            clauses,
        )
        .with_help(
            "a value that is not Copy, such as an owned value or a 'ref mut' reference, moves into the names of the parameter's pattern, so the clauses after '->' cannot match the parameter again; match those names with 'match' in the body instead, or write clauses that only test conditions on them, as in '| x > 0 -> …'",
        );
    }
    // The pipeline topic `$` (A57) is the one generated name that the source spells.
    let (message, help) = if !name.starts_with('$') || name == crate::parser::PIPE_TOPIC {
        (
            format!("use of moved or partially moved value '{name}'"),
            if whole {
                format!("borrow the value with 'ref {name}' or move it last")
            } else {
                format!(
                    "borrow the field with 'ref' instead of moving it out of '{name}', or move it last"
                )
            },
        )
    } else if pattern_parameter {
        (
            "use of moved or partially moved value: this parameter's pattern binds the value, or a part of it, to more than one name".to_owned(),
            "a value that is not Copy, such as an owned value or a 'ref mut' reference, moves into the first name that binds it, and an 'as' or '&' pattern cannot bind it again; keep only one of the names".to_owned(),
        )
    } else {
        (
            "use of moved or partially moved value".to_owned(),
            if whole {
                "borrow the value with 'ref' or move it last"
            } else {
                "borrow the field with 'ref' instead of moving it, or move it last"
            }
            .to_owned(),
        )
    };
    Diagnostic::of(DiagnosticKind::UseAfterMove, message, span).with_help(help)
}

/// Whether `callee` is `Dyn.of` building a dyn value without a region, which owns all it holds (A14).
fn owned_dyn_of(callee: &TypedExpr) -> bool {
    matches!(&callee.kind, E::Function(crate::check::FunctionRef::Builtin(instance))
        if instance.builtin == crate::check::Builtin::DynOf
            && matches!(instance.types.get(1), Some(Type::Dyn(dyn_type)) if !dyn_type.borrowed))
}

/// The builtin that `callee` is, or that the generated function it names calls on its own
/// parameters after lowering (every builtin is called through one).
fn builtin_called(module: &CheckedModule, mut callee: &TypedExpr) -> Option<crate::check::Builtin> {
    while let E::Cast(inner) = &callee.kind {
        callee = inner;
    }
    let E::Function(function) = &callee.kind else {
        return None;
    };
    match function {
        crate::check::FunctionRef::Builtin(instance) => Some(instance.builtin),
        crate::check::FunctionRef::User(id) => {
            let wrapper = &module.functions[*id];
            match &wrapper.body.kind {
                E::Call(inner, _) if wrapper.module == "$builtin" => match &inner.kind {
                    E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                        Some(instance.builtin)
                    }
                    _ => None,
                },
                _ => None,
            }
        }
    }
}

/// A28: whether `callee` is `share`, `downgrade` or `upgrade` of `Rc` or `Arc`, whose result the
/// check may read through the borrow of its owner (`Checker::reads_through`).
fn reads_through(module: &CheckedModule, callee: &TypedExpr) -> bool {
    use crate::check::Builtin::{
        ArcDowngrade, ArcShare, ArcUpgrade, RcDowngrade, RcShare, RcUpgrade,
    };
    matches!(
        builtin_called(module, callee),
        Some(RcShare | ArcShare | RcDowngrade | ArcDowngrade | RcUpgrade | ArcUpgrade)
    )
}

/// Whether `body` calls a function whose result the check may read through (`reads_through`),
/// directly or as the right side of a pipeline, in the body or in a lambda in it.
fn calls_read_through(module: &CheckedModule, body: &TypedExpr) -> bool {
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        let found = match &expression.kind {
            E::Call(callee, _) => reads_through(module, callee),
            E::Binary(BinaryOp::Pipe, _, right) => reads_through(module, right),
            _ => false,
        };
        if found {
            return true;
        }
        pending.extend(expression.children());
    }
    false
}

/// A28, implicit drops: whether the body of a check drops a value that holds loans and whose type
/// may run code when it is dropped (`drop_runs_code`), under the read-through: a `Drop.drop` that
/// it runs may then store what the value holds in a cell inside the value, and that cell may be in
/// a block that the body reads through (`Rc.share (ref owner)`), whose loans miss the store. Only a
/// body that reads something through (`calls_read_through`) is checked for it, once without the
/// guard; retries consuming list-match arms like `check_body_with_list_moves`, and a body whose
/// check still fails keeps the read-through, since the check with it fails as well.
#[allow(clippy::too_many_arguments)]
fn drops_stop_reads<'a>(
    module: &'a CheckedModule,
    parameters: impl Clone + Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
    infer: bool,
    facts: &CallFacts,
    task: bool,
    user_drop: bool,
    contract: Contract<'a>,
    growth_stats: Option<(usize, &std::cell::RefCell<SettledLoopGrowth>)>,
) -> bool {
    if !facts.lending.drops_store
        || contract.lends_mutable == Some(true)
        || !calls_read_through(module, body)
    {
        return false;
    }
    let params: Vec<&Local> = parameters.collect();
    let mut recovered = Vec::new();
    let rvalue_temps = collect_rvalue_borrow_locals(module, params.iter().copied(), body);
    let (result, _) = check_with_list_moves(|forced_consuming| {
        recovered.clear();
        let mut checker = start_checker(
            module,
            params.iter().copied(),
            body,
            &rvalue_temps,
            infer,
            facts,
            task,
            user_drop,
            contract,
            &mut recovered,
            None,
            None,
        );
        checker.forced_consuming_list = forced_consuming.clone();
        checker.growth_stats = growth_stats;
        checker.collect_drops();
        let run = checker.eval_root(body).map(|_| {
            checker.read_through_used
                && checker
                    .dropped
                    .as_ref()
                    .is_some_and(|dropped| !dropped.is_empty())
        });
        let retry = std::mem::take(&mut checker.retry_consuming_list);
        (run, retry)
    });
    result.unwrap_or(false)
}

type TupleAssignScope = (BTreeSet<crate::check::CompoundSpanKey>, Vec<(Place, Span)>);

struct Checker<'a, 'run> {
    module: &'a CheckedModule,
    /// The body that is checked, searched for the later uses of a borrow when a diagnostic names them.
    body: &'a TypedExpr,
    declarations: BTreeMap<usize, &'a Local>,
    state: State<'a>,
    loans: Vec<Loan>,
    held: Vec<Value>,
    loop_flows: Vec<control::LoopFlow<'a>>,
    try_flows: Vec<control::TryFlow<'a>>,
    return_flow: control::ReturnFlow<'a>,
    reachable: bool,
    external: BTreeSet<usize>,
    /// A13 Phase 2: the region slots of the parameters, by external root and slot.
    slots: BTreeMap<(usize, usize), ExternalSlot>,
    infer: bool,
    copy_variables: BTreeSet<String>,
    /// What the bodies of the callees prove about their results (`call_facts`).
    facts: &'run CallFacts,
    recovered: &'run mut Vec<Diagnostic>,
    /// Collects the copied consuming reads for `copies::sites`; the checks stay the same.
    copies: Option<&'run mut Vec<CopyRead>>,
    /// Collects the ownership events for the knowledge graph (G26); the checks stay the same.
    events: Option<&'run mut Vec<OwnershipEvent>>,
    reported: BTreeSet<usize>,
    /// Parameters with region-quantified function types, by local id (A12 Phase 2).
    callbacks: BTreeMap<usize, &'a CallbackContract>,
    /// The root of the value that the checked `Drop.drop` body drops.
    drop_root: Option<usize>,
    /// How many more steps the diagnostics may take in this function to find where a moved value
    /// or a borrow came from (`Flow`).
    later_use_budget: usize,
    /// NC20: custom help text for guard loans protecting a compound-assignment target during RHS evaluation.
    compound_guard_help: BTreeMap<usize, String>,
    /// B14: active tuple-assignment leaf spans and already-assigned places in the arm.
    tuple_assign_stack: Vec<TupleAssignScope>,
    /// The body is a generated function that applies a builtin to its own parameters (A30).
    builtin_wrapper: bool,
    /// A39: whether edition 2027+ record-field exclusive borrows are enabled for this body.
    field_borrows: bool,
    /// GA27 / GD62: whether the checked body belongs to the standard library.
    in_std: bool,
    /// Whether the body, or one that it is lifted from or that is lifted from it, lends a way to
    /// write (`lending_bodies`); the body alone is asked when the contract does not say.
    lends_mutable: Option<bool>,
    /// A28, implicit drops: the loans of the values that the body gets or makes whose types may
    /// run code when they are dropped (`drop_runs_code`), when the caller asks for them
    /// (`retained_parameters`, `drops_stop_reads`).
    dropped: Option<BTreeSet<usize>>,
    /// `drop_runs_code` by type, for `dropped`, and the answer of the A31 drop hooks
    /// (`drop_code`).
    drop_types: BTreeMap<Type, (bool, bool)>,
    /// Whether the check read something through the borrow of an owner (`read_through`).
    read_through_used: bool,
    /// Nothing is read through: the body drops a value that holds loans and may run code when it
    /// is dropped (`drops_stop_reads`).
    drops_stop_reads: bool,
    /// A31: the store facts of the body, when the caller asks for them (`store_facts`).
    stores: Option<StoreFacts>,
    /// A31: the errors that the check finds where the body stores a borrow of its own local
    /// value where its caller's data reaches; `check_body` returns the first one after the
    /// body's evaluation, so the errors that the evaluation finds come first.
    deferred: Vec<Diagnostic>,
    /// A31: the index of each parameter, by its external root.
    parameter_roots: BTreeMap<usize, usize>,
    /// A31: the copy of a loan at a path of its place (`path_copy`), by loan, path, whether the
    /// copy is exact (`exact_loans`) and whether its place holds the borrowed part (no parent).
    path_copies: BTreeMap<(usize, Vec<usize>, bool, bool), usize>,
    /// A31: the external roots of the parameters that are captures of a lifted lambda
    /// (`Contract::captures`). The function value's environment owns them, not a call: each call
    /// gets a copy of them in its own frame, and the environment, which outlives the call, drops
    /// them. So a cell that a capture stores is the caller's data, as one behind a reference
    /// parameter is, and a borrow of a capture is one of the call's frame, as one of a local is.
    capture_roots: BTreeSet<usize>,
    /// A31: whether a type reaches a mutable cell whose contents may hold a loan, by type.
    cell_types: BTreeMap<Type, bool>,
    /// A31: whether a type reaches such a cell behind a reference or a shared pointer, by type
    /// (`reaches_shared_cell`).
    shared_cell_types: BTreeMap<Type, bool>,
    /// A31: whether a type reaches a value that hides an environment (`hides_environment`), and
    /// whether a place of the type can hold a stored loan (`holds_stored`), by type.
    hidden_types: BTreeMap<Type, (bool, bool, bool)>,
    /// A31: whether a store through a shared borrow of a place of a type that hides an
    /// environment reaches what the place holds (`store_target`), by type.
    shared_targets: BTreeMap<Type, bool>,
    /// A31: whether a value of a type may be a place that a store reaches through it other than
    /// by running the code of a function value that it holds (`may_reach_store_beside_code`), and
    /// whether it may hold a function value of one of the types that own the cell that they
    /// write, or reach a cell (`argument_hides`), by type.
    argument_types: BTreeMap<Type, (bool, bool)>,
    /// A31: the immutable locals of the body that are bound to a function value whose code the
    /// body shows (a lambda, a named function, a partial application of one, an `Owned.function`
    /// of one, or a choice between such), with those expressions (`known_functions`): a call of
    /// such a local substitutes their facts.
    known: BTreeMap<usize, Vec<&'a TypedExpr>>,
    /// A31: the elements (`(local, None)`) and fields (`(local, Some(field))`) of the immutable
    /// locals bound to an array or record literal of such values (`known_functions`).
    known_parts: BTreeMap<(usize, Option<usize>), Vec<&'a TypedExpr>>,
    /// A31: the value that each immutable local of the body is bound to (`known_functions`), for
    /// what dropping it runs (`value_runs_drop_code`).
    bound: BTreeMap<usize, &'a TypedExpr>,
    /// A31: the expressions that give the value of the subject of each `match` and of each
    /// immutable local that a pattern binds (`known_functions`), for the parameter whose function
    /// value a call runs (`parameter_path`).
    projections: BTreeMap<usize, Vec<&'a TypedExpr>>,
    /// A31: the applications of store facts that the current pass over a call has made
    /// (`settle`); one made again in the same pass changes nothing.
    store_memo: Option<BTreeSet<StoreKey>>,
    /// GD22: current recursion depth inside `Checker::unseen_calls` (capped at 2).
    unseen_depth: usize,
    /// A31: how many times a store changed what a place holds or what the body's facts say.
    store_changes: usize,
    /// A31: what was stored in environments that the check cannot name (`store_hidden`), in the
    /// order of the stores: a value that is bound afterwards may be a copy made before the store,
    /// so a binding absorbs what was stored while its value was evaluated.
    hidden_log: Vec<Value>,
    /// A31: the span that reports what the drop of a temporary stores (`drop_stores`): the
    /// declaration or the call that the temporary is evaluated for.
    drop_site: Option<Span>,
    /// A31: the next value that `eval` gives is bound to a local, whose binding applies the drop
    /// hook itself (`eval_block`).
    bound_next: bool,
    /// A31: `bound_next` of the expression that `eval` is evaluating, for the block or `if` that
    /// passes it on to its result.
    tail_bound: bool,
    /// A31: the provenance of the values of the body that may share a hidden environment
    /// (`OwnerScan`), made at the first question (`may_own`).
    owner_scan: Option<OwnerScan<'a, 'run>>,
    /// A31/A34 (`fvdrop`): parameter indices whose parts compose the dropped value currently being
    /// analyzed (`drop_stores`, `parameter_parts`): store facts from those parameters are marked
    /// drop-only (`StoreFacts::drop_only`).
    dropping: BTreeSet<usize>,
    /// A34 (`fvdrop`): edition-2027 read-by-default flags of the current function's parameters.
    read_by_default: &'a [bool],
    /// A34 (`fvdrop`): immutable locals whose initializers are composed exclusively of parameter
    /// parts (and drop-inert values), mapped to those parameter indices.
    local_param_parts: BTreeMap<usize, BTreeSet<usize>>,
    /// A34 (`sharetype`): immutable locals whose initializers construct fresh values that cannot
    /// share any pre-existing `Rc`/`Arc` block with another local (`store_exported`).
    fresh_locals: BTreeSet<usize>,
    /// A31: the local whose old value a whole assignment drops now (`drop_stores` of the old
    /// value): a loan of that local that the old value holds points into the dropped value (a
    /// borrow of a part of it kept in its own cell), which reaches no place that outlives it, and
    /// not into the new value of the local (`apply_store_within` leaves such targets out).
    replaced_root: Option<usize>,
    /// A31: what dropping a value of a type may store in hidden environments (`drop_hidden`), by
    /// type.
    drop_hidden_types: BTreeMap<Type, DropHidden>,
    /// A31: a store of a drop's hidden facts is being made (`drop_hides_owner`): the owners that it
    /// reaches hold what is stored there already, so their own drops add nothing.
    drop_hiding: bool,
    /// A31: the blocks with a cell that a share of a local `Rc` or `Arc` owner of the body took to
    /// the caller's data or to a hidden environment (`export_block`), by the type of their strong
    /// owner (`block_owner_type`), with where they went: a later store into a local that may own
    /// such a block goes there too (`store_exported`).
    exports: Vec<(Type, ExportTarget)>,
    /// A31: the entries of `exports`, for the test of whether one is there.
    exported: BTreeSet<(Type, ExportTarget)>,
    /// A31: the types of the blocks that an owner of each type may share (`export_block`).
    export_walks: BTreeMap<Type, Vec<Type>>,
    /// A31: `walk_hides_blocks` of each type that the exports asked about.
    hidden_walks: BTreeMap<Type, bool>,
    /// A31: `store_exported` is making its stores, which do not lead to it again.
    exporting: bool,
    /// A31: the pattern variables of the body bound as read-only views of the matched storage
    /// (`view`): a borrow of one points into that storage (`expand_views`).
    views: BTreeSet<usize>,
    pattern_locals: BTreeSet<usize>,
    /// A31: whether dropping a value of a type may run a user `Drop.drop` (`drop_reads`), by type,
    /// and by local (`local_drop_reads`).
    drop_read_types: BTreeMap<Type, bool>,
    drop_read_locals: BTreeMap<usize, bool>,
    /// A31: when each local of the body was bound last (`note_binding`): the locals that a jump
    /// leaves were bound in the order of their declarations (`check_exit_drop_order`).
    binding_order: BTreeMap<usize, usize>,
    next_binding: usize,
    /// A31: borrows of the target of a parameter through which the body may write, which the body
    /// handed to a call of a function-valued parameter (`record_higher`): the place, the call
    /// recorded in the body's facts, and the argument that holds the borrow. A later write through
    /// the parameter that may reach the place (`overwrite_handed`) records the call again with that
    /// argument as one that must not outlive the call (`Source::overwritten`): the caller rejects a
    /// function value that keeps it.
    handed: BTreeSet<(Place, HigherOrderCall, usize)>,
    /// A31: the shared copy of each exclusive loan that `shared_copy` made.
    shared_copies: BTreeMap<usize, usize>,
    /// A31: the copy of each loan that `ordered_copy` made, and the set of those copies: borrows
    /// that a callee stored into the value that they borrow (`StoreFacts::ordered`).
    ordered_copies: BTreeMap<usize, usize>,
    ordered_loans: BTreeSet<usize>,
    /// GD63 (D): `Loan::share` loans created from an `Rc.share`/`Arc.share` (or a
    /// `returns_direct_share` callee) whose argument directly `points_at` the shared owner itself.
    direct_shares: BTreeSet<usize>,
    /// A31: the loans with fields whose places are the parts that they borrow (`exact_place`):
    /// the borrows of a chain of fields and elements of a local value, or of what a reference
    /// local points at (`pointing`), and the copies of such a loan (`shared_copy`,
    /// `ordered_copy`), or of a loan of a value that points at its place (`kept_copy`,
    /// `path_copy`). A borrow through a reference that a value holds (`ref w.p.s`, whose place is
    /// `w`'s external root with the fields of `p`'s target), that a call returned (`ref (geth
    /// q).n`, `let q = child b; ref q.s`) names fields of another value than its root's, and is
    /// none.
    exact_loans: BTreeSet<usize>,
    /// A31: the copies whose places hold the parts that they borrow without being them: the copies
    /// that `path_copy` makes at a path that stands for a larger part than a borrowed place
    /// (`Source::coarse`) of a loan of a value that points at its place, and the copies of such a
    /// copy (`shared_copy`, `ordered_copy`). They are not exact, but a body that passes one on to
    /// a function value records its place as a coarse path (`Checker::holding_path`), so that a
    /// function that passes its parameters on unchanged keeps the caller's part as a direct call
    /// does.
    holding_loans: BTreeSet<usize>,
    /// A31: the copy of each loan and path that `kept_copy` made.
    kept_copies: BTreeMap<(usize, Vec<usize>), usize>,
    /// A31: the immutable locals whose value is a reference that points at the place of one of
    /// its loans, not at a part of what that place reaches (`points_at`): a reference parameter,
    /// whose loan is its target, and a local bound to a borrow of an exact place (`ref p.s`), to
    /// such a local, or to a choice of them (`if c then ref a else ref b`), each with the loans
    /// that it held when it was bound. A local bound to the result of a call (`let q = child b`,
    /// whose loan is `b`'s while it points at a value that `b` reaches) is none.
    pointing: BTreeMap<usize, BTreeSet<usize>>,
    /// A31: the loans that each borrow expression made (by the address of the expression) where
    /// its place was exact (`exact_place`), for the arguments that a partial application bound
    /// and the captures of a lambda (`bound_value`).
    borrow_loans: BTreeMap<usize, BTreeSet<usize>>,
    /// A31: the borrow expressions (by address) that made a loan where their place was not exact.
    inexact_borrows: BTreeSet<usize>,
    /// A31: the loans that each capture of a lambda that is a local (by the address of the
    /// expression) held where the local pointed at their places when the lambda was made
    /// (`pointing_local`), for the captures that `bound_value` narrows.
    captured_loans: BTreeMap<usize, BTreeSet<usize>>,
    /// A31: the captures (by address) of a local that did not point so when a lambda was made.
    inexact_captures: BTreeSet<usize>,
    /// A31: the answers of `parameter_path` for the locals that patterns bind, with the depth that
    /// each needed (`parameter_path_at`).
    parameter_paths: std::cell::RefCell<BTreeMap<usize, (Option<ParameterPath>, usize)>>,
    /// A31: the steps that `parameter_path_at` took, for the test of its cost.
    parameter_path_steps: std::cell::Cell<usize>,
    /// The span of the `match` whose subject the check is reading (`eval_match`), for the `E1012`
    /// of function clauses that match a parameter again after its pattern moved the value
    /// (`use_after_move`).
    matched_by: Option<Span>,
    /// The spans of the values that moved into an anonymous union when they were injected (A24),
    /// for the help of a later use: a borrow cannot be injected.
    injections: BTreeSet<(Option<usize>, usize, usize)>,
    checking_contents: bool,
    last_deref_all_through: bool,
    /// G88: outer reference loans traversed while reading a stored reference place (`(deref h).f`).
    last_read_via: BTreeSet<usize>,
    /// G88: resolved `(place, via)` pairs from the outermost `read_place(..., Use::Read)`.
    last_read_places: Vec<(Place, BTreeSet<usize>)>,
    /// G88: shared holder loans kept active while evaluating subsequent call/binary operands.
    operand_guards: Vec<usize>,
    operand_guard_depth: usize,
    /// A42: true while materializing a `ref mut` pattern binding of a `ref mut` union `match`.
    in_pattern_borrow: bool,
    /// A48: explicit `ref <rvalue>` borrow expressions (by address) -> synthetic temporary local id.
    rvalue_temps: BTreeMap<usize, usize>,
    /// A48: stack of synthetic temporary local ids created within the active statement/branch frame.
    stmt_temps: Vec<Vec<usize>>,
    /// A47: exclusive call-argument loan ids currently in the two-phase `Reserved` phase.
    reserved_loans: BTreeSet<usize>,
    /// A47: set before evaluating a direct call argument eligible for two-phase reservation.
    reserving_mut_arg: bool,
    /// A47: consumed by the outermost `E::Borrow(_, true)` of that argument.
    reserving_borrow: bool,
    /// A47: `(loan_id, via)` pairs created by that outermost reserved `E::Borrow(_, true)`.
    just_reserved: Vec<(usize, BTreeSet<usize>)>,
    /// A52: set right before evaluating an argument in a proven synchronous serial callback slot.
    approved_exclusive_callback: Option<usize>,
    /// A52: set right before evaluating `right` of `left |> right` when `right` is a `Call`.
    piped_call_arg: bool,
    /// A52: consumed by `eval_call` when evaluating `right` of `left |> right`.
    call_has_piped: bool,
    /// A35: collects settled loop growth statistics for `settled_loop_growth`, with the checked
    /// function's id; `None` during normal compilation.
    growth_stats: Option<(usize, &'run std::cell::RefCell<SettledLoopGrowth>)>,
    /// PR68 Phase 2: bindings of owned whole-list match arms promoted to consuming moves.
    forced_consuming_list: BTreeSet<usize>,
    /// PR68 Phase 2: view loan id -> all binding ids of its eligible whole-list arm.
    list_view_loans: BTreeMap<usize, Vec<usize>>,
    /// PR68 Phase 2: arm binding ids to promote when `MoveOutOfReferenceBinding` hits a list view.
    retry_consuming_list: BTreeSet<usize>,
}

/// A31: the parameter of a body and the path of tuple or record fields (or union payloads) in its
/// value that a value is (`Checker::parameter_path`).
type ParameterPath = (usize, Vec<usize>);

/// A31: where a share of a block took it (`Checker::exports`): to the target of the parameter or
/// capture with this external root (`store_external`), to the environments that the check
/// cannot name (`store_hidden`), or to a local whose drop may run a user `Drop.drop` and that the
/// rest of the body does not use (`Checker::keep_for_drop`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ExportTarget {
    External(usize),
    Hidden,
    Local(usize),
}

/// A31: what the `Drop.drop` that dropping a value of a type may run stores in the environments
/// that the check cannot name (`StoreFacts::hidden` of its body, or anything for `top`):
/// `contents`, what the dropped value holds (its fields, the contents of its cells); `itself`, a
/// borrow of the dropped value (`let nm = ref s.name` kept in a function that it hands to
/// `s.out`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DropHidden {
    contents: bool,
    itself: bool,
}

/// A31: one argument of a call application in `Checker::store_memo`, covering every field of
/// `Arg` and `Value` (`expression`, `origin`, and `part`'s expression by address).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct StoreValueKey {
    loans: Vec<usize>,
    through: Vec<usize>,
    stored: Vec<usize>,
    regions: Option<Box<[BTreeSet<usize>]>>,
    closed_result: [bool; 3],
    non_direct_share: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct StoreArgKey {
    expression: usize,
    loans: Vec<usize>,
    through: Vec<usize>,
    stored: Vec<usize>,
    regions: Option<Box<[BTreeSet<usize>]>>,
    closed_result: [bool; 3],
    reference: Option<Vec<usize>>,
    ty: Option<Type>,
    origin: usize,
    part: Option<(usize, Vec<usize>)>,
    level: usize,
    keeps: Option<usize>,
    reach: Vec<usize>,
    contents: Option<StoreValueKey>,
    flags: u16,
}

/// A31: one application of the store facts of a function to arguments, for `Checker::store_memo`:
/// the function and each argument's `StoreArgKey`.
type StoreKey = (usize, Vec<StoreArgKey>);

/// A31: an argument of a call whose store facts are applied: its expression when the call has
/// one, its value, and, for an argument of a call of a function-valued parameter that a callee's
/// facts substitute, whether it holds a loan of a local value of that callee (`local`) and whether
/// it comes from the callee's parameters (`external`).
///
/// `temporary`: the argument is a borrowed temporary (`E::BorrowOperand`: the implicit borrow of a
/// value that a read parameter of edition 2027 gets, `put (\() -> ...) (ref mut arr)` with
/// `put :: (unit -> i64) -> ...`), whose value is what the temporary holds, not a borrow of a
/// place: those loans are already the contents of the reference that the parameter gets, so a
/// fact that stores the contents (`Part::Contents`) stores them (`Checker::argument_part`). The
/// captures of a lambda and the arguments of a partial application that `apply_higher` binds
/// count as temporaries too: their value is that of the whole function value, or the part of it
/// that a reference to an exact place made (`Checker::bound_value`).
///
/// A fact that stores the reference itself (`Part::Value`) of a borrowed operand stores a borrow
/// of the operand: `reference` holds its loans when the operand is a place (`a == b` lends both
/// operands to a user `Eq.eq`, `Checker::argument`), and `dying` says that it is a temporary,
/// which is dropped right after the call returns, so that nothing may keep the reference.
///
/// `environment`: the argument is a capture of the function value that is called (or an argument
/// that a partial application bound), so a store into it goes into that value's environment.
#[derive(Clone)]
struct Arg<'e> {
    expression: Option<&'e TypedExpr>,
    value: Value,
    local: bool,
    external: bool,
    temporary: bool,
    dying: bool,
    reference: Option<BTreeSet<usize>>,
    environment: bool,
    /// The argument is a reference itself (its expression has a reference type, or a builtin
    /// lends it to a callback), not a value that holds one: `sink_flags` asks which function
    /// hands a value that holds a shared reference parameter to a function value.
    lent: bool,
    /// Without an expression: whether the value's type may hold a function value of one of the
    /// types that own the cell that they write, or reach a cell (`Checker::argument_hides`), as
    /// the callee that passed it on saw it. With one, its type says.
    hides: bool,
    /// Without an expression: whether the value's type may be a place that a store reaches
    /// through it other than by running the code of a function value that it holds
    /// (`may_reach_store_beside_code`), as the callee that passed it on saw it. With one, its type
    /// says.
    target: bool,
    /// `local` holds only because the argument is a borrow that the callee overwrites after the
    /// call (`Source::overwritten`), for the error that says so.
    overwritten: bool,
    /// The argument is the borrow of a lock's contents that `Mutex.with_lock`, `RwMutex.with_read`,
    /// `RwMutex.with_write` or `Cond.wait_with` lends to its callback (its `Part::Value`; what
    /// the contents hold is `Part::Contents`), or a value that a callee made from it. The borrow
    /// is valid only while the callback runs, under the lock: once it is released, a write under
    /// the lock through any shared reference to it may replace and free what the borrow points at.
    /// So no code may keep it beyond the call, as no result of the callback may hold it (F10).
    locked: bool,
    /// Without an expression: the type of the value, as the callee that passed it on saw it
    /// (`Source::ty`; a borrowed temporary is a reference to it), or `None` when unknown. The
    /// drop-order rule asks it what a drop of the value may read (`Checker::temporary_type`).
    /// With an expression, the expression's type says.
    ty: Option<Type>,
    /// Without an expression: the expression of the argument of an outer call whose value this
    /// one is, unchanged (`Source::passed`): the temporary that it may be, made where that
    /// expression is (`Checker::temporary_slot`), whose type says what its drop may read.
    origin: Option<&'e TypedExpr>,
    /// Without an expression: the value is a shared borrow of the part at these fields of what the
    /// argument of an outer call (the expression) points at (`Source::paths`: a callee that got
    /// `ref (mkpo ())` passed `ref p.s` to a function value). Two such values of one outer
    /// argument are parts of one value, whose drop order decides a borrow of one kept in the
    /// other (`Checker::temporary_dropped_first`).
    part: Option<(&'e TypedExpr, Vec<usize>)>,
    /// With an expression, the value is that of a whole function value that holds it (an argument
    /// that a pipeline's right side applies, `Checker::pipe_stores`), not its own.
    approximate: bool,
    /// Without an expression, or with one whose value is not its own (`environment`,
    /// `approximate`): whether the value is a reference that points at the place of one of the
    /// loans that it holds itself (`Checker::argument_points`): a value that a callee's facts made
    /// of such arguments (`Source::pointing`), or the value that `Checker::bound_value` found.
    pointing: bool,
    /// GD23: depth of the innermost body owning a local, overwritten, or locked borrow in this
    /// argument (0 for the checked body, 1 for its callee, 2 for a nested callee, ...).
    level: usize,
    /// GD23: depth of the outermost body whose local variable a write through this argument may
    /// reach (`None` when it cannot reach any substituted callee's local variable).
    keeps: Option<usize>,
    /// GD21: caller loans reachable through local variables in a substituted callee
    /// (`Source::reaches`); used only as store targets, never as stored values. Only `loans` is
    /// populated (via `hold`).
    reach: Value,
    /// GB17: substituted provenance value of what a reference argument points at
    /// (`Source::contents`), returned by `argument_part` for `Part::Contents`.
    contents: Option<Value>,
}

impl<'e> Arg<'e> {
    fn of(expression: Option<&'e TypedExpr>, value: Value) -> Self {
        let operand = expression.and_then(|expression| match &expression.kind {
            E::BorrowOperand(inner) => Some(&**inner),
            _ => None,
        });
        Self {
            expression,
            value,
            local: false,
            external: false,
            temporary: operand.is_some(),
            dying: operand.is_some_and(|inner| !Checker::is_place(inner)),
            reference: None,
            environment: false,
            lent: expression.is_some_and(|e| matches!(e.ty, Type::Reference(..))),
            hides: true,
            target: true,
            overwritten: false,
            locked: false,
            ty: None,
            origin: None,
            part: None,
            approximate: false,
            pointing: false,
            level: 0,
            keeps: None,
            reach: Value::default(),
            contents: None,
        }
    }
}

/// A31: how many passes `Checker::settle` makes over the facts of one call before it takes the
/// call for one of code that the check does not see.
const STORE_PASSES: usize = 16;

/// A31: the entry of `Checker::exports` for the blocks that a value may own where the walk by types
/// does not see them (`walk_hides_blocks`), which may be of any type: a store into a value whose
/// type hides blocks or reaches a block with a cell goes where this entry went
/// (`store_exported_into`). No value has the type `Error` when the ownership check runs, so no
/// block type is this one.
const HIDDEN_BLOCK: Type = Type::Error;

/// A31: whether a value of type `ty` may own a block that `Checker::export_walk` does not list,
/// behind a value that can hand out a place inside what it holds: it reaches a dyn value (whose
/// methods get a reference to its data and may return a reference into it) or a value of a type
/// that the check does not know (a type parameter, whose class methods may do the same).
fn walk_hides_blocks(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    types.reaches(ty, |part| {
        matches!(
            part,
            Type::Dyn(_)
                | Type::Variable(_)
                | Type::Infer(_)
                | Type::Partial(_)
                | Type::Application(..)
                | Type::Error
        )
    })
}

/// A31: whether a value of type `ty` reaches (through stored values, references and shared
/// pointers) a value whose type does not show what it holds or reaches: a function value (its
/// captures), a dyn value (the value that it stores) or an `Owned.Function`.
fn hides_environment(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    types.reaches(ty, |part| {
        matches!(part, Type::Function(..) | Type::Dyn(_)) || part.is_owned_function(types)
    })
}

/// A31: whether a value of type `ty` may be a place that a store reaches through it: it reaches a
/// mutable cell whose contents may hold a loan, an exclusive reference, or a value whose type
/// hides an environment (a function value, a dyn value, an `Owned.Function`). Code that gets a
/// value of any other type (an `i64`, a `ref string`, a `[i64]`) cannot store into what it reaches.
fn may_reach_store(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    let plain = without_views(ty);
    hides_environment(&plain, types)
        || types.reaches(&plain, |part| {
            part.is_mutable_cell(types) || matches!(part, Type::Reference(_, true))
        })
}

/// A31: whether a store may reach through a value of type `ty` other than by running the code of
/// a function value that the value holds (`may_reach_store` without the function values): it
/// reaches a mutable cell whose contents may hold a loan, an exclusive reference, a dyn value (its
/// methods are the vtable's) or an `Owned.Function`. Code that gets a function value stores into
/// what the value's environment reaches only by calling it, and then the value's own code stores
/// there: that code is a site of its own (`sink_flags`), and a function value that holds it
/// reaches what it reaches (the holders). So a lambda that hands a captured function value to a
/// call of another (`\() -> h g`) is no sink for that call (`Source::target`).
fn may_reach_store_beside_code(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    types.reaches(&without_views(ty), |part| {
        part.is_mutable_cell(types)
            || matches!(part, Type::Reference(_, true) | Type::Dyn(_))
            || part.is_owned_function(types)
    })
}

/// A31 / PM10: `ty` with the target `[T..]` of each exclusive slice (C08) written as the array `[T]`:
/// the walks of `TypeContext::reaches` and `Type::carries_loans` do not look inside a view type,
/// and what a view can hold is what its elements can.
pub(crate) fn without_views(ty: &Type) -> Type {
    match ty {
        Type::ArrayView(element) | Type::Array(element) => {
            Type::Array(Box::new(without_views(element)))
        }
        Type::Reference(target, mutable) => {
            Type::Reference(Box::new(without_views(target)), *mutable)
        }
        Type::List(element) => Type::List(Box::new(without_views(element))),
        Type::Vec(element) => Type::Vec(Box::new(without_views(element))),
        Type::Shared(element, kind) => Type::Shared(Box::new(without_views(element)), *kind),
        Type::Tuple(elements) => Type::Tuple(elements.iter().map(without_views).collect()),
        _ => ty.clone(),
    }
}

/// A31 / PM10: whether a value of `ty` may hold a loan, hide an environment, or reach a mutable
/// cell whose contents may hold a loan (the `holds` bit of `hidden_type`, reading only types).
pub(crate) fn type_holds_loan(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    let plain = without_views(ty);
    hides_environment(&plain, types)
        || plain.carries_loans(types)
        || types.reaches(&plain, |part| part.is_mutable_cell(types))
}

/// How deep the substitution of the facts of function-valued arguments goes before it treats the
/// call as one of code that the analysis does not see.
const STORE_SUBSTITUTION_DEPTH: usize = 16;

/// A31: how many fields and payloads a `HigherOrderCall::path` may take before the call is taken
/// for one of code that the analysis does not see (`apply_part`): the paths stay finite, so the
/// facts settle.
const HIGHER_ORDER_PATH: usize = 6;

/// How many expressions the diagnostics of one function may look at, in all, to find where a
/// borrow is used later; past it they leave `BorrowUsedHere` out.
const LATER_USE_NODES: usize = 1 << 20;

/// Whether each result slot of `actual` borrows only from inputs that `required` allows, once
/// the caller has bound the first `offset` inputs (A12 Phase 2).
fn implies(actual: &RegionSources, required: &RegionSources, offset: usize) -> bool {
    actual.len() == required.len()
        && actual.iter().zip(required).all(|(actual, required)| {
            actual
                .iter()
                .all(|&(input, slot)| input >= offset && required.contains(&(input - offset, slot)))
        })
}

/// Whether a named function, after `offset` bound arguments, keeps the region contract `callback`.
fn named_satisfies(
    function: &crate::check::CheckedFunction,
    callback: &CallbackContract,
    offset: usize,
) -> bool {
    function.parameters.len() == offset + callback.arity
        && match &function.region_sources {
            Some(sources) => implies(sources, &callback.sources, offset),
            None => callback.sources.is_empty(),
        }
}

impl<'a> Checker<'a, '_> {
    /// A call's callee function, the region contract that selects the loans of its result, and
    /// whether the callee is a region-quantified parameter. Checks first that the call passes only
    /// functions that keep the contracts of its region-quantified parameters (A12 Phase 2).
    #[inline(never)]
    fn call_contract(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
    ) -> Result<(Option<usize>, Option<&'a RegionSources>, bool), Diagnostic> {
        let module = self.module;
        match callee.kind {
            // GA35: a class method whose instance the abstract body already determines is called
            // as that instance's function, with its region contract (C19's `next {a r}`) and the
            // facts of its body (`returns_contents`); any other method call holds every argument.
            E::Function(crate::check::FunctionRef::User(_))
            | E::GenericFunction(..)
            | E::Method(_) => {
                let Some(id) = known_callee(module, callee) else {
                    return Ok((None, None, false));
                };
                let function = &module.functions[id];
                if !self.infer {
                    for callback in &function.callback_contracts {
                        if let Some(argument) = arguments.get(callback.parameter)
                            && let Some(message) = self.unsatisfied(argument, callback)
                        {
                            return Err(error(
                                DiagnosticKind::CallbackContractUnsatisfied,
                                message,
                                argument.span,
                            ));
                        }
                    }
                }
                let sources = (arguments.len() == function.parameters.len())
                    .then_some(function.region_sources.as_ref())
                    .flatten();
                Ok((Some(id), sources, false))
            }
            E::Local(id) => {
                let callback = self
                    .callbacks
                    .get(&id)
                    .copied()
                    .filter(|callback| callback.arity == arguments.len());
                Ok((
                    None,
                    callback.map(|callback| &callback.sources),
                    callback.is_some(),
                ))
            }
            _ => Ok((None, None, false)),
        }
    }

    /// Why `argument` cannot be passed where `callback` is expected, or `None` when it can.
    fn unsatisfied(
        &self,
        argument: &TypedExpr,
        callback: &CallbackContract,
    ) -> Option<&'static str> {
        const UNSUPPORTED: &str = "pass a named function with matching named regions, a lambda, or a parameter with the same region-quantified type here";
        let module = self.module;
        let satisfied = match &argument.kind {
            E::Local(id) => {
                let Some(own) = self.callbacks.get(id) else {
                    return Some(UNSUPPORTED);
                };
                own.arity == callback.arity && implies(&own.sources, &callback.sources, 0)
            }
            E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                named_satisfies(&module.functions[*id], callback, 0)
            }
            E::Call(target, bound) => match target.kind {
                E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _)
                    if bound.len() < module.functions[id].parameters.len() =>
                {
                    named_satisfies(&module.functions[id], callback, bound.len())
                }
                _ => return Some(UNSUPPORTED),
            },
            E::Closure(id, captures) => {
                // A lambda's own body proves the contract; its captures are not inputs.
                let function = &module.functions[*id];
                let shifted: RegionSources = callback
                    .sources
                    .iter()
                    .map(|slot| {
                        slot.iter()
                            .map(|&(input, slot)| (input + captures.len(), slot))
                            .collect()
                    })
                    .collect();
                function.parameters.len() == captures.len() + callback.arity
                    && check_body_with_growth(
                        module,
                        function.parameters.iter(),
                        &function.body,
                        false,
                        self.facts,
                        function.is_once,
                        false,
                        Contract {
                            result: Some(&shifted),
                            callbacks: &[],
                            slots: None,
                            builtin_wrapper: function.module == "$builtin",
                            lends_mutable: Some(self.facts.lending.no_reads(*id)),
                            captures: captures.len(),
                            read_by_default: &function.read_by_default,
                            field_borrows: function.origin.field_borrows,
                            in_std: function.origin.module == crate::check::ModuleOrigin::Std,
                        },
                        &mut Vec::new(),
                        None,
                        None,
                        self.growth_stats.map(|(_, stats)| (*id, stats)),
                    )
                    .is_ok()
            }
            _ => return Some(UNSUPPORTED),
        };
        (!satisfied).then_some(
            "this function does not keep the region-quantified parameter type; its result may borrow from an input or a capture that the type does not name",
        )
    }
}

#[path = "ownership/checker_body.rs"]
mod checker_body;

fn read_kind(expression: &TypedExpr) -> CopyKind {
    match expression.kind {
        E::Local(_) => CopyKind::Local,
        E::Field(..) => CopyKind::Field,
        E::Index(..) => CopyKind::Element,
        E::ListTail(..) => CopyKind::Tail,
        E::UnionPayload { .. } => CopyKind::Payload,
        _ => CopyKind::Dereference,
    }
}

fn count_uses(expression: &TypedExpr, counts: &mut BTreeMap<usize, usize>) {
    match &expression.kind {
        E::Local(id) => {
            *counts.entry(*id).or_default() += 1;
        }
        E::Lambda(lam) => {
            for capture in &lam.captures {
                *counts.entry(capture.id).or_default() += 1;
            }
        }
        _ => {
            expression
                .try_for_each_child(&mut |child| {
                    count_uses(child, counts);
                    Ok(())
                })
                .expect("counting uses cannot fail");
        }
    }
}

/// The control flow of a function body, built when a diagnostic explains where a moved value or
/// a borrow came from. Every expression has an entry and an exit node; the edges follow the
/// evaluation order, the arms of `if` and `match` (a failing pattern or guard falls through to the
/// next arm), `&&` and `||`, loops (an edge back to the loop's head is a back edge), `break`,
/// `continue`, re-raises, and the exceptions that a `try` body may raise to its handler.
struct Flow {
    /// The successors of each node, and the loop (an index of `loops`) whose head an edge goes
    /// back to.
    edges: Vec<Vec<(usize, Option<usize>)>>,
    /// The local that each node stores a value in (`local = ...`, `let local = ...`), and the
    /// local whose value it copies, when the value is just a local.
    stores: Vec<Option<(usize, Option<usize>)>>,
    /// The nodes that read each local: the exit of the local, or of a lambda that captures it.
    readers: BTreeMap<usize, Vec<usize>>,
    /// The spans of the nodes that read, for the diagnostics.
    spans: Vec<Span>,
    /// The entries and exits of the expressions with each span: one per copy (a `finally` has
    /// two) and per expression that shares the span.
    by_span: BTreeMap<SpanKey, Vec<(usize, usize)>>,
    /// Where a slice reported at a span reaches its source: before its bounds, and (for an
    /// exclusive slice, `true`) again after them.
    accesses: BTreeMap<SpanKey, Vec<(usize, usize, bool)>>,
    /// The spans of the loops.
    loops: Vec<Span>,
}

/// A span as a map key: its source, start, and end.
type SpanKey = (Option<usize>, usize, usize);

/// Where control goes from inside an expression: the targets of `break` and `continue`, and the
/// handler that an exception reaches.
#[derive(Clone, Copy, Default)]
struct Targets {
    break_to: Option<usize>,
    /// The head of the loop that `continue` repeats, and the loop.
    continue_to: Option<(usize, usize)>,
    handler: Option<usize>,
    return_to: Option<usize>,
}

/// Takes `cost` from `budget`; `None` once it runs out.
fn spend(budget: &mut usize, cost: usize) -> Option<()> {
    *budget = budget.checked_sub(cost)?;
    Some(())
}

impl Flow {
    fn node(&mut self, span: Span) -> usize {
        self.edges.push(Vec::new());
        self.stores.push(None);
        self.spans.push(span);
        self.edges.len() - 1
    }

    fn edge(&mut self, from: usize, to: usize) {
        self.edges[from].push((to, None));
    }

    /// Entries and exits for `parts`, run one after another from `from` to `to`.
    fn sequence<'e>(
        &mut self,
        parts: Vec<&'e TypedExpr>,
        from: usize,
        to: usize,
    ) -> Vec<(&'e TypedExpr, usize, usize)> {
        let mut at = from;
        let mut items = Vec::new();
        for part in parts {
            let (part_entry, part_exit) = (self.node(part.span), self.node(part.span));
            self.edge(at, part_entry);
            items.push((part, part_entry, part_exit));
            at = part_exit;
        }
        self.edge(at, to);
        items
    }

    /// Builds the flow of `body`; the reads and stores of the `tracked` locals are recorded.
    /// `None` when it would take more than `*budget` steps.
    fn build(body: &TypedExpr, tracked: &BTreeSet<usize>, budget: &mut usize) -> Option<Self> {
        let mut flow = Flow {
            edges: Vec::new(),
            stores: Vec::new(),
            readers: BTreeMap::new(),
            spans: Vec::new(),
            by_span: BTreeMap::new(),
            accesses: BTreeMap::new(),
            loops: Vec::new(),
        };
        let (entry, exit) = (flow.node(body.span), flow.node(body.span));
        let mut pending = vec![(
            body,
            entry,
            exit,
            Targets {
                return_to: Some(exit),
                ..Targets::default()
            },
        )];
        while let Some((expression, entry, exit, targets)) = pending.pop() {
            spend(budget, 1)?;
            let span = expression.span;
            flow.by_span
                .entry((span.source, span.start, span.end))
                .or_default()
                .push((entry, exit));
            // Children are added in evaluation order: each gets an entry and an exit first.
            let child =
                |flow: &mut Flow, part: &TypedExpr| (flow.node(part.span), flow.node(part.span));
            let sequence = Flow::sequence;
            let mut items: Vec<(&TypedExpr, usize, usize, Targets)> = Vec::new();
            match &expression.kind {
                E::Local(id) if tracked.contains(id) => {
                    flow.edge(entry, exit);
                    flow.readers.entry(*id).or_default().push(exit);
                }
                E::Lambda(lam) => {
                    // The body runs when the function is called; only the captures are read here.
                    flow.edge(entry, exit);
                    for local in lam
                        .captures
                        .iter()
                        .filter(|local| tracked.contains(&local.id))
                    {
                        flow.readers.entry(local.id).or_default().push(exit);
                    }
                }
                E::Slice { value, start, end } => {
                    let parts = std::iter::once(&**value)
                        .chain(start.as_deref())
                        .chain(end.as_deref())
                        .collect();
                    let parts = sequence(&mut flow, parts, entry, exit);
                    flow.accesses
                        .entry((span.source, span.start, span.end))
                        .or_default()
                        .push((parts[0].2, exit, expression.ty.is_view()));
                    for (part, part_entry, part_exit) in parts {
                        items.push((part, part_entry, part_exit, targets));
                    }
                }
                E::Checked(value) => {
                    // Checked arithmetic raises after its operands, to the `try` around it.
                    for (part, part_entry, part_exit) in
                        sequence(&mut flow, vec![value], entry, exit)
                    {
                        if let Some(handler) = targets.handler {
                            flow.edge(part_exit, handler);
                        }
                        items.push((part, part_entry, part_exit, targets));
                    }
                }
                E::Break => {
                    if let Some(to) = targets.break_to {
                        flow.edge(entry, to);
                    }
                }
                E::Continue => {
                    if let Some((to, repeated)) = targets.continue_to {
                        flow.edges[entry].push((to, Some(repeated)));
                    }
                }
                E::Reraise => {
                    if let Some(to) = targets.handler {
                        flow.edge(entry, to);
                    }
                }
                E::Return(value) => {
                    let (v_entry, v_exit) = child(&mut flow, value);
                    flow.edge(entry, v_entry);
                    if let Some(to) = targets.return_to {
                        flow.edge(v_exit, to);
                    }
                    items.push((&**value, v_entry, v_exit, targets));
                }
                E::Assign(place, value) => {
                    if let E::Local(stored) = place.kind
                        && tracked.contains(&stored)
                    {
                        // The value is evaluated, then stored; the target is not read.
                        for (part, part_entry, part_exit) in
                            sequence(&mut flow, vec![value], entry, exit)
                        {
                            items.push((part, part_entry, part_exit, targets));
                        }
                        flow.stores[exit] = Some((stored, copied(value, tracked)));
                    } else {
                        for (part, part_entry, part_exit) in
                            sequence(&mut flow, vec![value, place], entry, exit)
                        {
                            items.push((part, part_entry, part_exit, targets));
                        }
                    }
                }
                E::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    let (c_entry, c_exit) = child(&mut flow, condition);
                    let (t_entry, t_exit) = child(&mut flow, then_branch);
                    let (e_entry, e_exit) = child(&mut flow, else_branch);
                    flow.edge(entry, c_entry);
                    flow.edge(c_exit, t_entry);
                    flow.edge(c_exit, e_entry);
                    flow.edge(t_exit, exit);
                    flow.edge(e_exit, exit);
                    items.extend([
                        (&**condition, c_entry, c_exit, targets),
                        (&**then_branch, t_entry, t_exit, targets),
                        (&**else_branch, e_entry, e_exit, targets),
                    ]);
                }
                E::Match(m) => {
                    let (local, value, arms) = (&m.local, &m.value, &m.arms);
                    let (v_entry, v_exit) = child(&mut flow, value);
                    flow.edge(entry, v_entry);
                    items.push((value, v_entry, v_exit, targets));
                    // The subject is stored in the match's local.
                    let subject = flow.node(value.span);
                    flow.edge(v_exit, subject);
                    if tracked.contains(&local.id) {
                        flow.stores[subject] = Some((local.id, copied(value, tracked)));
                    }
                    // Where control goes when the previous arm does not match.
                    let mut failing = vec![subject];
                    for arm in arms {
                        let arm_entry = flow.node(arm.body.span);
                        for from in failing {
                            flow.edge(from, arm_entry);
                        }
                        failing = Vec::new();
                        let (b_entry, b_exit) = child(&mut flow, &arm.body);
                        let guard = arm
                            .guard
                            .as_ref()
                            .map(|guard| (guard, child(&mut flow, guard)));
                        let success = guard.map_or(b_entry, |(_, (g_entry, _))| g_entry);
                        // Each alternative starts where the previous one failed; a test that fails
                        // goes on to the next alternative, or to the next arm after the last one.
                        let mut start = arm_entry;
                        for (index, alternative) in arm.alternatives.iter().enumerate() {
                            let next = (index + 1 < arm.alternatives.len())
                                .then(|| flow.node(arm.body.span));
                            let mut at = start;
                            // A test may fail; a binding stores its projection in its local.
                            let parts = alternative
                                .steps
                                .iter()
                                .map(|step| match step {
                                    crate::check::PatternStep::Test(test) => (test, true, None),
                                    crate::check::PatternStep::Bind(local, value) => {
                                        (value, false, Some(local.id))
                                    }
                                })
                                .chain(
                                    alternative
                                        .bindings
                                        .iter()
                                        .map(|(local, value)| (value, false, Some(local.id))),
                                );
                            for (part, fallible, bound) in parts {
                                let (part_entry, part_exit) = child(&mut flow, part);
                                flow.edge(at, part_entry);
                                if fallible {
                                    match next {
                                        Some(next) => flow.edge(part_exit, next),
                                        None => failing.push(part_exit),
                                    }
                                }
                                items.push((part, part_entry, part_exit, targets));
                                at = part_exit;
                                if let Some(bound) = bound.filter(|bound| tracked.contains(bound)) {
                                    let store = flow.node(part.span);
                                    flow.edge(at, store);
                                    flow.stores[store] = Some((bound, copied(part, tracked)));
                                    at = store;
                                }
                            }
                            flow.edge(at, success);
                            match next {
                                Some(next) => start = next,
                                None => break,
                            }
                        }
                        // A false guard goes on to the next arm.
                        if let Some((guard, (g_entry, g_exit))) = guard {
                            flow.edge(g_exit, b_entry);
                            failing.push(g_exit);
                            items.push((guard, g_entry, g_exit, targets));
                        }
                        flow.edge(b_exit, exit);
                        items.push((&arm.body, b_entry, b_exit, targets));
                    }
                }
                E::While { condition, body } => {
                    flow.loops.push(span);
                    let repeated = flow.loops.len() - 1;
                    let (c_entry, c_exit) = child(&mut flow, condition);
                    let (b_entry, b_exit) = child(&mut flow, body);
                    flow.edge(entry, c_entry);
                    flow.edge(c_exit, b_entry);
                    flow.edge(c_exit, exit);
                    flow.edges[b_exit].push((c_entry, Some(repeated)));
                    let inner = Targets {
                        break_to: Some(exit),
                        continue_to: Some((c_entry, repeated)),
                        handler: targets.handler,
                        return_to: targets.return_to,
                    };
                    // A `break` or `continue` in the condition belongs to the loop around this one.
                    items.extend([
                        (&**condition, c_entry, c_exit, targets),
                        (&**body, b_entry, b_exit, inner),
                    ]);
                }
                E::ForRange(fr) => {
                    let (start, step, finish, body) = (&fr.start, &fr.step, &fr.finish, &fr.body);
                    flow.loops.push(span);
                    let repeated = flow.loops.len() - 1;
                    let head = flow.node(body.span);
                    for (part, part_entry, part_exit) in
                        sequence(&mut flow, vec![start, step, finish], entry, head)
                    {
                        items.push((part, part_entry, part_exit, targets));
                    }
                    let (b_entry, b_exit) = child(&mut flow, body);
                    flow.edge(head, b_entry);
                    flow.edge(head, exit);
                    flow.edges[b_exit].push((head, Some(repeated)));
                    let inner = Targets {
                        break_to: Some(exit),
                        continue_to: Some((head, repeated)),
                        handler: targets.handler,
                        return_to: targets.return_to,
                    };
                    items.push((body, b_entry, b_exit, inner));
                }
                E::ForEach(fe) => {
                    let (source, body) = (&fe.source, &fe.body);
                    flow.loops.push(span);
                    let repeated = flow.loops.len() - 1;
                    let head = flow.node(body.span);
                    for (part, part_entry, part_exit) in
                        sequence(&mut flow, vec![source], entry, head)
                    {
                        items.push((part, part_entry, part_exit, targets));
                    }
                    let (b_entry, b_exit) = child(&mut flow, body);
                    flow.edge(head, b_entry);
                    flow.edge(head, exit);
                    flow.edges[b_exit].push((head, Some(repeated)));
                    let inner = Targets {
                        break_to: Some(exit),
                        continue_to: Some((head, repeated)),
                        handler: targets.handler,
                        return_to: targets.return_to,
                    };
                    items.push((&**body, b_entry, b_exit, inner));
                }
                E::Binary(BinaryOp::And | BinaryOp::Or, left, right) => {
                    let (l_entry, l_exit) = child(&mut flow, left);
                    let (r_entry, r_exit) = child(&mut flow, right);
                    flow.edge(entry, l_entry);
                    flow.edge(l_exit, r_entry);
                    flow.edge(l_exit, exit);
                    flow.edge(r_exit, exit);
                    items.extend([
                        (&**left, l_entry, l_exit, targets),
                        (&**right, r_entry, r_exit, targets),
                    ]);
                }
                E::Try(handled) => {
                    let (b_entry, b_exit) = child(&mut flow, &handled.body);
                    let (h_entry, h_exit) = child(&mut flow, &handled.handler);
                    flow.edge(entry, b_entry);
                    let mut handler_targets = targets;
                    let after = match &handled.finally {
                        Some(finally) => {
                            // `finally` runs on the normal exit, and before an exception that
                            // leaves the handler reaches the next `try`: two copies of its flow.
                            let (f_entry, f_exit) = child(&mut flow, finally);
                            flow.edge(f_exit, exit);
                            items.push((finally, f_entry, f_exit, targets));
                            let (e_entry, e_exit) = child(&mut flow, finally);
                            if let Some(outer) = targets.handler {
                                flow.edge(e_exit, outer);
                            }
                            items.push((finally, e_entry, e_exit, targets));
                            handler_targets.handler = Some(e_entry);
                            f_entry
                        }
                        None => exit,
                    };
                    flow.edge(b_exit, after);
                    flow.edge(h_exit, after);
                    items.push((
                        &handled.body,
                        b_entry,
                        b_exit,
                        Targets {
                            handler: Some(h_entry),
                            ..targets
                        },
                    ));
                    items.push((&handled.handler, h_entry, h_exit, handler_targets));
                }
                E::Block { bindings, result } => {
                    // Each binding stores its value in its local after evaluating it.
                    let mut at = entry;
                    for (local, value) in bindings {
                        let (v_entry, v_exit) = child(&mut flow, value);
                        flow.edge(at, v_entry);
                        let bind = flow.node(value.span);
                        flow.edge(v_exit, bind);
                        if tracked.contains(&local.id) {
                            flow.stores[bind] = Some((local.id, copied(value, tracked)));
                        }
                        let val_targets = if local.name == "$contract.result"
                            && local.provenance == crate::syntax::Provenance::Generated
                        {
                            Targets {
                                return_to: Some(v_exit),
                                ..targets
                            }
                        } else {
                            targets
                        };
                        items.push((value, v_entry, v_exit, val_targets));
                        at = bind;
                    }
                    let (r_entry, r_exit) = child(&mut flow, result);
                    flow.edge(at, r_entry);
                    flow.edge(r_exit, exit);
                    items.push((&**result, r_entry, r_exit, targets));
                }
                E::RecordUpdate { base, fields } if base.is_place() => {
                    let mut parts: Vec<&TypedExpr> =
                        fields.iter().map(|(_, value)| value).collect();
                    parts.push(base);
                    for (part, part_entry, part_exit) in sequence(&mut flow, parts, entry, exit) {
                        items.push((part, part_entry, part_exit, targets));
                    }
                }
                _ => {
                    let mut parts = Vec::new();
                    expression
                        .try_for_each_child(&mut |part| {
                            parts.push(part);
                            Ok(())
                        })
                        .expect("collecting parts cannot fail");
                    for (part, part_entry, part_exit) in sequence(&mut flow, parts, entry, exit) {
                        items.push((part, part_entry, part_exit, targets));
                    }
                }
            }
            pending.extend(items.into_iter().rev());
        }
        Some(flow)
    }

    /// The nodes reachable from `from`, each with whether a path to it crosses no back edge of
    /// the loops in `counting` and whether one crosses such a back edge. The back edges of the
    /// other loops are ordinary edges.
    fn reach(
        &self,
        from: &[usize],
        counting: &[bool],
        budget: &mut usize,
    ) -> Option<Vec<[bool; 2]>> {
        spend(budget, self.edges.len() + from.len())?;
        let mut seen = vec![[false; 2]; self.edges.len()];
        let mut pending = std::collections::VecDeque::new();
        for &node in from {
            seen[node][0] = true;
            pending.push_back((node, false));
        }
        while let Some((node, crossed)) = pending.pop_front() {
            spend(budget, 1 + self.edges[node].len())?;
            for &(next, back) in &self.edges[node] {
                let crossed = crossed || back.is_some_and(|repeated| counting[repeated]);
                if !seen[next][usize::from(crossed)] {
                    seen[next][usize::from(crossed)] = true;
                    pending.push_back((next, crossed));
                }
            }
        }
        Some(seen)
    }

    /// Which loops hold both spans: only their back edges lead to a next iteration in which the
    /// second runs after the first (the back edges of a loop that holds one of them only leave it).
    fn around_both(&self, a: Span, b: Span, budget: &mut usize) -> Option<Vec<bool>> {
        spend(budget, self.loops.len())?;
        let within = |outer: &Span, inner: Span| {
            outer.source == inner.source && outer.start <= inner.start && inner.end <= outer.end
        };
        Some(
            self.loops
                .iter()
                .map(|outer| within(outer, a) && within(outer, b))
                .collect(),
        )
    }

    /// Where the loan holds a value: the states `(node, slot)` reachable from `start`, each with
    /// whether a path crosses no back edge of the loops in `counting` and whether one does. Slot 0
    /// is the value of the loan before a local holds it, created at `created`: the store whose
    /// value holds that span puts it in a local. Slot `i + 1` is the local `locals[i]`: a store
    /// into the local replaces the loan, unless it copies a local that holds the loan here, which
    /// hands it over (`x = y`). The result is indexed by `node * (locals.len() + 1) + slot`.
    fn holds(
        &self,
        start: &[(usize, usize)],
        locals: &[usize],
        created: Span,
        counting: &[bool],
        budget: &mut usize,
    ) -> Option<Vec<[bool; 2]>> {
        let width = locals.len() + 1;
        spend(budget, self.edges.len() * width + start.len())?;
        // `locals` is sorted.
        let slot = |local: usize| locals.binary_search(&local).ok().map(|i| i + 1);
        let contains = |outer: Span| {
            outer.source == created.source
                && outer.start <= created.start
                && created.end <= outer.end
        };
        let mut seen = vec![[false; 2]; self.edges.len() * width];
        let mut pending = std::collections::VecDeque::new();
        for &(node, at) in start {
            seen[node * width + at][0] = true;
            pending.push_back((node, at, false));
        }
        while let Some((node, at, crossed)) = pending.pop_front() {
            spend(budget, 1 + self.edges[node].len())?;
            for &(next, back) in &self.edges[node] {
                let crossed = crossed || back.is_some_and(|repeated| counting[repeated]);
                // What the loan's holder is after `next` runs, and the local it hands it to.
                let (kept, handed) = match self.stores[next] {
                    Some((stored, from)) => {
                        let (target, source) = (slot(stored), from.and_then(slot));
                        if at == 0 && contains(self.spans[next]) {
                            (target, None)
                        } else if target == Some(at) {
                            // `x = x` keeps what `x` holds; any other store replaces it.
                            (source.filter(|source| *source == at), None)
                        } else {
                            let handed = source.filter(|source| *source == at);
                            (Some(at), handed.and(target))
                        }
                    }
                    None => (Some(at), None),
                };
                for at in kept.into_iter().chain(handed) {
                    let index = next * width + at;
                    if !seen[index][usize::from(crossed)] {
                        seen[index][usize::from(crossed)] = true;
                        pending.push_back((next, at, crossed));
                    }
                }
            }
        }
        Some(seen)
    }

    /// The nodes of `nodes` that control can reach from the start of the body: a copy of a
    /// `finally` that no exception reaches never runs.
    fn live(&self, nodes: Vec<usize>, budget: &mut usize) -> Option<Vec<usize>> {
        // The entry of the body is the first node.
        let reached = self.reach(&[0], &vec![false; self.loops.len()], budget)?;
        Some(
            nodes
                .into_iter()
                .filter(|node| reached[*node] != [false; 2])
                .collect(),
        )
    }
}

/// Where a local that holds a borrow uses it after an access at `after`, so that the borrow is
/// still alive there, and the local: a read of a local that holds the loan at that point, which
/// control reaches from the access. Which locals hold the loan where follows its value from the
/// span where it was `created`, through stores and copies (`Flow::holds`), over the `holders` and
/// the locals they were copied from. The access is searched from where the ownership check makes
/// it: the end of the expression, except that a slice reaches its source before its bounds (an
/// exclusive slice also after them, which is where a shared loan conflicts, when not `mutable`),
/// in the copies (of a `finally`) where a holder holds the loan. A use is in the next iteration
/// of a loop (`true`) when every path to it goes back to the head of a loop that holds both; such
/// a use is not named when `held` (an argument held by a call keeps the borrow alive instead).
/// One reached without a back edge is preferred, then the first in the source. Looks at no more
/// than `*budget` steps, and `None` once it runs out or does not find the access.
fn find_later_use(
    body: &TypedExpr,
    holders: &BTreeSet<usize>,
    after: Span,
    (created, mutable): (Span, bool),
    held: bool,
    budget: &mut usize,
) -> Option<(Span, bool, usize)> {
    if holders.is_empty() {
        return None;
    }
    let tracked = carriers(body, holders, budget)?;
    let flow = Flow::build(body, &tracked, budget)?;
    let key = (after.source, after.start, after.end);
    // Every copy of the access (a `finally` has two), where the access happens in it.
    let access: Vec<usize> = match flow.accesses.get(&key) {
        Some(points) => points
            .iter()
            .map(|&(before, end, exclusive)| if exclusive && !mutable { end } else { before })
            .collect(),
        None => flow
            .by_span
            .get(&key)?
            .iter()
            .map(|(_, exit)| *exit)
            .collect(),
    };
    let access = flow.live(access, budget)?;
    let locals: Vec<usize> = tracked.iter().copied().collect();
    let width = locals.len() + 1;
    let none = vec![false; flow.loops.len()];
    // Where the holders hold the loan at the access: from where it was created, or (for a loan
    // that a parameter brings, created outside the body) at every copy of the access.
    let holding = match flow
        .by_span
        .get(&(created.source, created.start, created.end))
    {
        Some(copies) => {
            let creation: Vec<(usize, usize)> = copies.iter().map(|(_, exit)| (*exit, 0)).collect();
            Some(flow.holds(&creation, &locals, created, &none, budget)?)
        }
        None => None,
    };
    let mut seeds = Vec::new();
    for &node in &access {
        for (index, local) in locals.iter().enumerate() {
            spend(budget, 1)?;
            if holders.contains(local)
                && holding
                    .as_ref()
                    .is_none_or(|holding| holding[node * width + index + 1] != [false; 2])
            {
                seeds.push((node, index + 1));
            }
        }
    }
    if seeds.is_empty() {
        return None;
    }
    // One search per set of loops that hold both the access and a use (a chain of the loops
    // around the access, so no more searches than its depth).
    let mut searches: BTreeMap<Vec<bool>, Vec<[bool; 2]>> = BTreeMap::new();
    let mut best: Option<(bool, usize, usize, Span)> = None;
    for (index, local) in locals.iter().enumerate() {
        for &node in flow.readers.get(local).into_iter().flatten() {
            spend(budget, 1)?;
            let span = flow.spans[node];
            if span.source != after.source || span.end <= span.start {
                continue;
            }
            let counting = flow.around_both(after, span, budget)?;
            if !searches.contains_key(&counting) {
                let reached = flow.holds(&seeds, &locals, created, &counting, budget)?;
                searches.insert(counting.clone(), reached);
            }
            // Only across a back edge of a loop around both is the use in its next iteration.
            let [direct, repeated] = searches[&counting][node * width + index + 1];
            if !direct && !repeated {
                continue;
            }
            let repeated = !direct;
            if repeated && held {
                continue;
            }
            let key = (repeated, span.start, *local, span);
            if best.is_none_or(|kept| (key.0, key.1, key.2) < (kept.0, kept.1, kept.2)) {
                best = Some(key);
            }
        }
    }
    best.map(|(repeated, _, local, span)| (span, repeated, local))
}

/// The `tracked` local whose loan a value carries on (`source_local`).
fn copied(value: &TypedExpr, tracked: &BTreeSet<usize>) -> Option<usize> {
    source_local(value).filter(|id| tracked.contains(id))
}

/// The local whose loan a value carries on: the local itself, or a borrow of a place in it (a
/// reborrow such as `ref (deref r)`, whose loan has the local's loan as its parent). A value read
/// out of a place (`deref r`) is a copy that carries no loan.
fn source_local(value: &TypedExpr) -> Option<usize> {
    let mut place = match &value.kind {
        E::Local(id) => return Some(*id),
        E::Borrow(place, _) | E::BorrowOperand(place) => place,
        _ => return None,
    };
    loop {
        match &place.kind {
            E::Local(id) => return Some(*id),
            E::Dereference(inner) | E::Field(inner, _) | E::Index(inner, _) | E::Cast(inner) => {
                place = inner;
            }
            _ => return None,
        }
    }
}

/// The locals that may hold the loan of `holders`: the holders, and the locals that one of them
/// was assigned or bound from (`holder = other`, `let holder = other`, a `match` subject or a
/// pattern variable bound from a local, or a reborrow of a place in a local), transitively.
fn carriers(
    body: &TypedExpr,
    holders: &BTreeSet<usize>,
    budget: &mut usize,
) -> Option<BTreeSet<usize>> {
    let mut copies: Vec<(usize, usize)> = Vec::new();
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        spend(budget, 1)?;
        match &expression.kind {
            E::Assign(place, value) => {
                if let E::Local(to) = place.kind
                    && let Some(from) = source_local(value)
                {
                    copies.push((to, from));
                }
            }
            E::Block { bindings, .. } => {
                for (local, value) in bindings {
                    if let Some(from) = source_local(value) {
                        copies.push((local.id, from));
                    }
                }
            }
            // The subject of a `match` is copied into its local, and a pattern binds projections.
            E::Match(m) => {
                if let Some(from) = source_local(&m.value) {
                    copies.push((m.local.id, from));
                }
                for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                    let steps = alternative.steps.iter().filter_map(|step| match step {
                        crate::check::PatternStep::Bind(local, value) => Some((local, value)),
                        crate::check::PatternStep::Test(_) => None,
                    });
                    let bindings = alternative
                        .bindings
                        .iter()
                        .map(|(local, value)| (local, value));
                    for (local, value) in steps.chain(bindings) {
                        if let Some(from) = source_local(value) {
                            copies.push((local.id, from));
                        }
                    }
                }
            }
            _ => {}
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting copies cannot fail");
    }
    let mut carriers = holders.clone();
    loop {
        spend(budget, copies.len())?;
        let before = carriers.len();
        for (to, from) in &copies {
            if carriers.contains(to) {
                carriers.insert(*from);
            }
        }
        if carriers.len() == before {
            return Some(carriers);
        }
    }
}

/// The anonymous union that a widening (A25, `Checker::retag`) at `origin` makes, and the value
/// that it widens, when the move at `origin` is the one of its generated binding: the payload of
/// the widened value moves through a binding `$retag..` whose projection has the span of the
/// widened expression.
fn widened_at(body: &TypedExpr, origin: Span) -> Option<(Type, &TypedExpr)> {
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        if let E::Match(m) = &expression.kind
            && m.arms.iter().any(|arm| {
                arm.alternatives.iter().any(|alternative| {
                    alternative.bindings.iter().any(|(binding, projection)| {
                        binding.provenance == crate::syntax::Provenance::Generated
                            && binding.name.starts_with("$retag")
                            && projection.span == origin
                    })
                })
            })
        {
            return Some((expression.ty.clone(), &m.value));
        }
        let _ = expression.try_for_each_child(&mut |child| {
            pending.push(child);
            Ok(())
        });
    }
    None
}

/// Whether the use at `used` reads a value that the move at `moved` took in the previous
/// iteration of a loop: the use is reachable from the move only across a back edge. `None` when
/// it is not reachable, or the search runs out of `*budget`.
fn moved_in_previous_iteration(
    body: &TypedExpr,
    moved: Span,
    used: Span,
    budget: &mut usize,
) -> Option<bool> {
    let flow = Flow::build(body, &BTreeSet::new(), budget)?;
    let from: Vec<usize> = flow
        .by_span
        .get(&(moved.source, moved.start, moved.end))?
        .iter()
        .map(|(_, exit)| *exit)
        .collect();
    let from = flow.live(from, budget)?;
    // Only the back edges of a loop that holds both lead to the use in a next iteration.
    let counting = flow.around_both(moved, used, budget)?;
    let reached = flow.reach(&from, &counting, budget)?;
    let (mut direct, mut crossed) = (false, false);
    for (entry, _) in flow.by_span.get(&(used.source, used.start, used.end))? {
        direct |= reached[*entry][0];
        crossed |= reached[*entry][1];
    }
    (direct || crossed).then_some(!direct)
}

fn uses(expression: &TypedExpr, ids: &mut BTreeSet<usize>) {
    match &expression.kind {
        E::Local(id) => {
            ids.insert(*id);
        }
        E::Lambda(lam) => ids.extend(lam.captures.iter().map(|local| local.id)),
        _ => expression
            .try_for_each_child(&mut |child| {
                uses(child, ids);
                Ok(())
            })
            .expect("collecting uses cannot fail"),
    }
}

/// GD42 A: updates `live` (locals live after `expression`) to locals live before `expression`,
/// walking sub-expressions in reverse evaluation order. Whole-local assignments remove the target
/// before walking the RHS; loops and `try` conservatively union all uses without killing targets.
fn live_before(module: &CheckedModule, expression: &TypedExpr, live: &mut BTreeSet<usize>) {
    match &expression.kind {
        E::Local(id) => {
            live.insert(*id);
        }
        E::Lambda(lam) => {
            live.extend(lam.captures.iter().map(|local| local.id));
        }
        E::Assign(place, value) => {
            if let E::Local(id) = place.kind {
                live.remove(&id);
            } else {
                live_before(module, place, live);
            }
            live_before(module, value, live);
        }
        E::Block { bindings, result } => {
            live_before(module, result, live);
            for (local, value) in bindings.iter().rev() {
                live.remove(&local.id);
                live_before(module, value, live);
            }
        }
        E::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let mut then_live = live.clone();
            live_before(module, then_branch, &mut then_live);
            live_before(module, else_branch, live);
            live.extend(then_live);
            live_before(module, condition, live);
        }
        E::Match(m) => {
            live_before_match_arms(module, m.local.id, &m.arms, live);
            live_before(module, &m.value, live);
        }
        E::Binary(BinaryOp::And | BinaryOp::Or, left, right) => {
            let mut right_live = live.clone();
            live_before(module, right, &mut right_live);
            live.extend(right_live);
            live_before(module, left, live);
        }
        E::Binary(_, left, right) | E::Index(left, right) => {
            live_before(module, right, live);
            live_before(module, left, live);
        }
        E::Call(callee, arguments) => {
            for argument in arguments.iter().rev() {
                live_before(module, argument, live);
            }
            // A38 / NC20: `index_base_guard` reads the base argument before evaluating argument 0,
            // so keep locals referenced by the base alive across key/RHS assignments.
            if let Some(id) = known_callee(module, callee)
                && let Some(index_method) = module.functions[id].origin.index_method
                && arguments.len() > index_method.base_param_index()
            {
                uses(&arguments[index_method.base_param_index()], live);
            }
            live_before(module, callee, live);
        }
        E::Record(fields) => {
            for (_, field) in fields.iter().rev() {
                live_before(module, field, live);
            }
        }
        E::RecordUpdate { base, fields } => {
            if !Checker::is_place(base) {
                for (_, field) in fields.iter().rev() {
                    live_before(module, field, live);
                }
                live_before(module, base, live);
            } else {
                uses(base, live);
                for (_, field) in fields.iter().rev() {
                    live_before(module, field, live);
                }
            }
        }
        E::Closure(_, elements)
        | E::Array(elements)
        | E::List(elements)
        | E::Tuple(elements)
        | E::HostCall(_, elements)
        | E::StructuralCompare(_, elements)
        | E::StructuralHash(elements)
        | E::StructuralDisplay(elements)
        | E::Parallel(_, elements) => {
            for element in elements.iter().rev() {
                live_before(module, element, live);
            }
        }
        E::Interpolated(interpolation) => {
            for hole in interpolation.holes.iter().rev() {
                live_before(module, &hole.operand, live);
            }
        }
        E::NewArray(length, initializer) | E::NewList(length, initializer) => {
            live_before(module, initializer, live);
            live_before(module, length, live);
        }
        E::Slice { value, start, end } => {
            for bound in start.iter().chain(end).rev() {
                live_before(module, bound, live);
            }
            live_before(module, value, live);
        }
        E::ForRange(fr) => {
            uses(&fr.body, live);
            live.remove(&fr.local.id);
            live_before(module, &fr.finish, live);
            live_before(module, &fr.step, live);
            live_before(module, &fr.start, live);
        }
        E::ForEach(fe) => {
            uses(&fe.body, live);
            live.remove(&fe.local.id);
            live.remove(&fe.owner.id);
            live_before(module, &fe.source, live);
        }
        // Loops and `try` bodies keep every local used anywhere inside them live conservatively.
        E::While { .. } | E::Try(_) | E::SelectWait(_) => {
            uses(expression, live);
        }
        _ => {
            let mut children = Vec::new();
            expression
                .try_for_each_child(&mut |child| {
                    children.push(child);
                    Ok(())
                })
                .expect("collecting children cannot fail");
            for child in children.into_iter().rev() {
                live_before(module, child, live);
            }
        }
    }
}

fn live_before_match_arms(
    module: &CheckedModule,
    subject_id: usize,
    arms: &[crate::check::TypedMatchArm],
    live: &mut BTreeSet<usize>,
) {
    let mut branch_live = BTreeSet::new();
    for arm in arms {
        let mut arm_live = live.clone();
        live_before(module, &arm.body, &mut arm_live);
        if let Some(guard) = &arm.guard {
            let mut guard_live = live.clone();
            guard_live.extend(arm_live.iter().copied());
            live_before(module, guard, &mut guard_live);
            arm_live = guard_live;
        }
        let body_and_guard = arm_live;
        if arm.alternatives.is_empty() {
            branch_live.extend(body_and_guard);
        } else {
            for alternative in &arm.alternatives {
                let mut alt_live = body_and_guard.clone();
                for (local, projection) in alternative.bindings.iter().rev() {
                    alt_live.remove(&local.id);
                    uses(projection, &mut alt_live);
                }
                for step in alternative.steps.iter().rev() {
                    match step {
                        crate::check::PatternStep::Bind(local, expr) => {
                            alt_live.remove(&local.id);
                            live_before(module, expr, &mut alt_live);
                        }
                        crate::check::PatternStep::Test(cond) => {
                            live_before(module, cond, &mut alt_live)
                        }
                    }
                }
                branch_live.extend(alt_live);
            }
        }
    }
    branch_live.remove(&subject_id);
    *live = branch_live;
}

/// Computes `(before_part[i], after_part[i])` for parts evaluated left to right with `live`
/// surviving after the final part.
fn part_liveness<'e>(
    module: &CheckedModule,
    parts: impl DoubleEndedIterator<Item = &'e TypedExpr> + ExactSizeIterator,
    live: &BTreeSet<usize>,
) -> Vec<(BTreeSet<usize>, BTreeSet<usize>)> {
    let mut result = vec![(BTreeSet::new(), BTreeSet::new()); parts.len()];
    let mut cursor = live.clone();
    for (index, part) in parts.enumerate().rev() {
        let after = cursor.clone();
        live_before(module, part, &mut cursor);
        result[index] = (cursor.clone(), after);
    }
    result
}

/// Collects locals that appear as the whole-local LHS of `E::Assign(E::Local(id), _)` outside
/// loops, `try`, and nested lambdas.
fn collect_whole_assigns(expression: &TypedExpr, out: &mut BTreeSet<usize>) {
    match &expression.kind {
        E::Assign(place, value) => {
            if let E::Local(id) = place.kind {
                out.insert(id);
            }
            collect_whole_assigns(place, out);
            collect_whole_assigns(value, out);
        }
        E::While { .. }
        | E::ForRange(_)
        | E::ForEach(_)
        | E::Try(_)
        | E::Lambda(_)
        | E::Closure(..)
        | E::SelectWait(_) => {}
        _ => expression
            .try_for_each_child(&mut |child| {
                collect_whole_assigns(child, out);
                Ok(())
            })
            .expect("collecting assignments cannot fail"),
    }
}

fn place_root(expr: &TypedExpr) -> Option<usize> {
    let mut cur = expr;
    loop {
        match &cur.kind {
            E::Local(id) => return Some(*id),
            E::Field(inner, _)
            | E::UnionPayload { value: inner, .. }
            | E::Index(inner, _)
            | E::ListTail(inner, _)
            | E::Dereference(inner)
            | E::ReferenceOperand(inner) => cur = inner,
            _ => return None,
        }
    }
}

#[cfg(test)]
#[path = "ownership/tests.rs"]
mod unit_tests;
