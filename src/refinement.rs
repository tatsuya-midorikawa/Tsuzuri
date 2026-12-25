//! Built-in deterministic refinement solver and static entry facts (A60).
//!
//! Solves the decidable pure refinement fragment without spawning any external SMT process:
//! - Bit-width-aware integer and fixed-point intervals (strictly respecting two's-complement wrap)
//! - Difference-bound (zone) constraints `u - v <= c` for array indices, lengths, and windows
//! - Non-zero / excluded-value sets and constant modulus / power-of-two alignment facts
//! - IEEE 754 floating-point classification (`!Math.is_nan`, `Math.is_finite`, finite intervals)
//!
//! All maps and sets use `BTreeMap` / `BTreeSet` for deterministic IR and diagnostics.

use std::collections::{BTreeMap, BTreeSet};

use crate::check::{Builtin, CheckedModule, Type, TypedExpr, TypedExprKind};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::interval::{Int, Interval};
use crate::syntax::{BinaryOp, Expr, ExprKind, UnaryOp};

/// Maximum expression nesting depth allowed inside a refinement predicate or static contract.
pub(crate) const MAX_PREDICATE_DEPTH: usize = 64;

/// Maximum tracked variables inside one function's zone / difference-bound solver.
pub(crate) const MAX_SOLVER_VARS: usize = 256;

/// Integer niche derived from a refined `@newtype`'s excluded values (A60 Phase 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct IntNiche {
    pub bits: u16,
    pub signed: bool,
    /// First invalid integer value encoded as a nullary sentinel (stored as its signed bit value).
    pub sentinel_start: i128,
    /// Number of consecutive valid sentinel slots starting at `sentinel_start` (capped at 255).
    pub sentinel_count: u64,
    /// True when bit pattern `0` falls inside `[sentinel_start, sentinel_start + sentinel_count)`.
    pub uses_zero: bool,
}

impl IntNiche {
    pub(crate) fn capacity(self) -> usize {
        self.sentinel_count.min(255) as usize
    }

    pub(crate) fn sentinel_value(self, slot: usize) -> i128 {
        self.sentinel_start + slot as i128
    }
}

/// Variable identity inside the refinement solver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum VarKey {
    /// Subject value `{ v: T | P }`.
    SelfVal,
    /// Checked local / parameter ID.
    Local(usize),
    /// `.length` of a checked local / parameter ID.
    Len(usize),
    /// Function parameter index (0-based) for signature / `@refines` / `@returns` storage.
    Param(usize),
    /// `.length` of function parameter index (0-based).
    ParamLen(usize),
    /// Return value binder `\r -> ...` of `@returns`.
    ResultVal,
    /// `.length` of return value binder `\r -> ...` of `@returns`.
    ResultLen,
    /// `const` generic type parameter (0-based index into `type_parameters`).
    ConstParam(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    pub(crate) fn from_binary(op: BinaryOp) -> Option<Self> {
        Some(match op {
            BinaryOp::Equal => Self::Eq,
            BinaryOp::NotEqual => Self::Ne,
            BinaryOp::Less => Self::Lt,
            BinaryOp::LessEqual => Self::Le,
            BinaryOp::Greater => Self::Gt,
            BinaryOp::GreaterEqual => Self::Ge,
            _ => return None,
        })
    }

    pub(crate) fn negate(self) -> Self {
        match self {
            Self::Eq => Self::Ne,
            Self::Ne => Self::Eq,
            Self::Lt => Self::Ge,
            Self::Le => Self::Gt,
            Self::Gt => Self::Le,
            Self::Ge => Self::Lt,
        }
    }

    pub(crate) fn flip(self) -> Self {
        match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
        }
    }
}

/// Normalized integer / fixed-point raw expression in the decidable fragment.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RefIntExpr {
    Const(i128),
    Var(VarKey),
    Add(Box<RefIntExpr>, Box<RefIntExpr>),
    Sub(Box<RefIntExpr>, Box<RefIntExpr>),
    Neg(Box<RefIntExpr>),
    MulConst(Box<RefIntExpr>, i128),
    DivConst(Box<RefIntExpr>, i128),
    RemConst(Box<RefIntExpr>, i128),
    BitAndConst(Box<RefIntExpr>, i128),
    /// Arithmetic right shift (`>>>`) with optional operand `(bits, signed)` for shift-count masking.
    AshrConst(Box<RefIntExpr>, u32, Option<(u16, bool)>),
    /// Logical right shift (`>>>>`) with optional operand `(bits, signed)` for zero-fill & masking.
    LshrConst(Box<RefIntExpr>, u32, Option<(u16, bool)>),
    Min(Box<RefIntExpr>, Box<RefIntExpr>),
    Max(Box<RefIntExpr>, Box<RefIntExpr>),
    Abs(Box<RefIntExpr>),
}

impl RefIntExpr {
    pub(crate) fn map_vars<F>(&self, f: &mut F) -> RefIntExpr
    where
        F: FnMut(VarKey) -> RefIntExpr,
    {
        match self {
            Self::Const(c) => Self::Const(*c),
            Self::Var(v) => f(*v),
            Self::Add(a, b) => Self::Add(Box::new(a.map_vars(f)), Box::new(b.map_vars(f))),
            Self::Sub(a, b) => Self::Sub(Box::new(a.map_vars(f)), Box::new(b.map_vars(f))),
            Self::Neg(a) => Self::Neg(Box::new(a.map_vars(f))),
            Self::MulConst(a, c) => Self::MulConst(Box::new(a.map_vars(f)), *c),
            Self::DivConst(a, c) => Self::DivConst(Box::new(a.map_vars(f)), *c),
            Self::RemConst(a, c) => Self::RemConst(Box::new(a.map_vars(f)), *c),
            Self::BitAndConst(a, m) => Self::BitAndConst(Box::new(a.map_vars(f)), *m),
            Self::AshrConst(a, s, sh) => Self::AshrConst(Box::new(a.map_vars(f)), *s, *sh),
            Self::LshrConst(a, s, sh) => Self::LshrConst(Box::new(a.map_vars(f)), *s, *sh),
            Self::Min(a, b) => Self::Min(Box::new(a.map_vars(f)), Box::new(b.map_vars(f))),
            Self::Max(a, b) => Self::Max(Box::new(a.map_vars(f)), Box::new(b.map_vars(f))),
            Self::Abs(a) => Self::Abs(Box::new(a.map_vars(f))),
        }
    }

    pub(crate) fn collect_vars(&self, out: &mut BTreeSet<VarKey>) {
        match self {
            Self::Const(_) => {}
            Self::Var(v) => {
                out.insert(*v);
            }
            Self::Add(a, b) | Self::Sub(a, b) | Self::Min(a, b) | Self::Max(a, b) => {
                a.collect_vars(out);
                b.collect_vars(out);
            }
            Self::Neg(a)
            | Self::MulConst(a, _)
            | Self::DivConst(a, _)
            | Self::RemConst(a, _)
            | Self::BitAndConst(a, _)
            | Self::AshrConst(a, _, _)
            | Self::LshrConst(a, _, _)
            | Self::Abs(a) => a.collect_vars(out),
        }
    }

    /// Evaluates a closed constant expression if no free variables remain.
    pub(crate) fn eval_const(&self) -> Option<i128> {
        match self {
            Self::Const(c) => Some(*c),
            Self::Var(_) => None,
            Self::Add(a, b) => a.eval_const()?.checked_add(b.eval_const()?),
            Self::Sub(a, b) => a.eval_const()?.checked_sub(b.eval_const()?),
            Self::Neg(a) => a.eval_const()?.checked_neg(),
            Self::MulConst(a, c) => a.eval_const()?.checked_mul(*c),
            Self::DivConst(a, c) if *c != 0 => a.eval_const()?.checked_div(*c),
            Self::DivConst(..) => None,
            Self::RemConst(a, c) if *c != 0 => a.eval_const()?.checked_rem(*c),
            Self::RemConst(..) => None,
            Self::BitAndConst(a, m) => Some(a.eval_const()? & *m),
            Self::AshrConst(a, s, Some((bits, signed))) if *bits > 0 && *bits <= 128 => {
                let v = a.eval_const()?;
                let k = *s & ((*bits as u32) - 1);
                if *signed {
                    Some(wrap_int_i128(v, *bits, true) >> k)
                } else {
                    let u = (v as u128) & bit_mask(*bits);
                    i128::try_from(u >> k).ok()
                }
            }
            Self::LshrConst(a, s, Some((bits, signed))) if *bits > 0 && *bits <= 128 => {
                let v = a.eval_const()?;
                let k = *s & ((*bits as u32) - 1);
                let u = ((v as u128) & bit_mask(*bits)) >> k;
                if *signed {
                    Some(wrap_int_i128(u as i128, *bits, true))
                } else {
                    i128::try_from(u).ok()
                }
            }
            Self::AshrConst(..) | Self::LshrConst(..) => None,
            Self::Min(a, b) => Some(a.eval_const()?.min(b.eval_const()?)),
            Self::Max(a, b) => Some(a.eval_const()?.max(b.eval_const()?)),
            Self::Abs(a) => a.eval_const()?.checked_abs(),
        }
    }
}

/// Normalized predicate in the decidable pure refinement fragment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RefPred {
    True,
    False,
    And(Vec<RefPred>),
    Or(Vec<RefPred>),
    Not(Box<RefPred>),
    IntCmp {
        op: CmpOp,
        lhs: RefIntExpr,
        rhs: RefIntExpr,
    },
    /// IEEE 754 comparison against a finite float constant: `var <op> constant`.
    FloatCmp {
        op: CmpOp,
        var: VarKey,
        value: f64,
    },
    FloatIsFinite(VarKey),
    FloatIsNan(VarKey),
    BoolVar(VarKey),
}

impl RefPred {
    pub(crate) fn and_all(items: Vec<RefPred>) -> RefPred {
        let mut flat = Vec::new();
        for item in items {
            match item {
                RefPred::True => {}
                RefPred::False => return RefPred::False,
                RefPred::And(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => RefPred::True,
            1 => flat.pop().unwrap(),
            _ => RefPred::And(flat),
        }
    }

    pub(crate) fn or_all(items: Vec<RefPred>) -> RefPred {
        let mut flat = Vec::new();
        for item in items {
            match item {
                RefPred::False => {}
                RefPred::True => return RefPred::True,
                RefPred::Or(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => RefPred::False,
            1 => flat.pop().unwrap(),
            _ => RefPred::Or(flat),
        }
    }

    /// Logical negation respecting IEEE 754 semantics for floating-point predicates.
    pub(crate) fn negate(&self) -> RefPred {
        match self {
            RefPred::True => RefPred::False,
            RefPred::False => RefPred::True,
            RefPred::And(items) => RefPred::or_all(items.iter().map(RefPred::negate).collect()),
            RefPred::Or(items) => RefPred::and_all(items.iter().map(RefPred::negate).collect()),
            RefPred::Not(inner) => (**inner).clone(),
            RefPred::IntCmp { op, lhs, rhs } => RefPred::IntCmp {
                op: op.negate(),
                lhs: lhs.clone(),
                rhs: rhs.clone(),
            },
            // IEEE 754: `!(x < c)` is true for NaN too, so keep explicit `Not` unless equality.
            RefPred::FloatCmp { .. }
            | RefPred::FloatIsFinite(_)
            | RefPred::FloatIsNan(_)
            | RefPred::BoolVar(_) => RefPred::Not(Box::new(self.clone())),
        }
    }

    pub(crate) fn map_vars<F>(&self, f: &mut F) -> RefPred
    where
        F: FnMut(VarKey) -> RefIntExpr,
    {
        let map_key = |k: VarKey, f: &mut F| match f(k) {
            RefIntExpr::Var(new_k) => Some(new_k),
            _ => None,
        };
        match self {
            RefPred::True => RefPred::True,
            RefPred::False => RefPred::False,
            RefPred::And(items) => RefPred::and_all(items.iter().map(|p| p.map_vars(f)).collect()),
            RefPred::Or(items) => RefPred::or_all(items.iter().map(|p| p.map_vars(f)).collect()),
            RefPred::Not(inner) => RefPred::Not(Box::new(inner.map_vars(f))),
            RefPred::IntCmp { op, lhs, rhs } => RefPred::IntCmp {
                op: *op,
                lhs: lhs.map_vars(f),
                rhs: rhs.map_vars(f),
            },
            RefPred::FloatCmp { op, var, value } => match map_key(*var, f) {
                Some(new_var) => RefPred::FloatCmp {
                    op: *op,
                    var: new_var,
                    value: *value,
                },
                None => RefPred::FloatCmp {
                    op: *op,
                    var: *var,
                    value: *value,
                },
            },
            RefPred::FloatIsFinite(var) => RefPred::FloatIsFinite(map_key(*var, f).unwrap_or(*var)),
            RefPred::FloatIsNan(var) => RefPred::FloatIsNan(map_key(*var, f).unwrap_or(*var)),
            RefPred::BoolVar(var) => RefPred::BoolVar(map_key(*var, f).unwrap_or(*var)),
        }
    }

    pub(crate) fn collect_vars(&self, out: &mut BTreeSet<VarKey>) {
        match self {
            RefPred::True | RefPred::False => {}
            RefPred::And(items) | RefPred::Or(items) => {
                for item in items {
                    item.collect_vars(out);
                }
            }
            RefPred::Not(inner) => inner.collect_vars(out),
            RefPred::IntCmp { lhs, rhs, .. } => {
                lhs.collect_vars(out);
                rhs.collect_vars(out);
            }
            RefPred::FloatCmp { var, .. }
            | RefPred::FloatIsFinite(var)
            | RefPred::FloatIsNan(var)
            | RefPred::BoolVar(var) => {
                out.insert(*var);
            }
        }
    }

    /// Substitutes `SelfVal` with `replacement` (and `Len(SelfVal)` is not separate: see `instantiate_self`).
    pub(crate) fn substitute_self(
        &self,
        replacement: RefIntExpr,
        len_var: Option<VarKey>,
    ) -> RefPred {
        self.map_vars(&mut |k| match k {
            VarKey::SelfVal => replacement.clone(),
            VarKey::Len(usize::MAX) => len_var.map_or(RefIntExpr::Var(k), RefIntExpr::Var),
            other => RefIntExpr::Var(other),
        })
    }

    /// Evaluates a predicate on a constant integer value (for `Default` / literal checks).
    pub(crate) fn eval_const_int(&self, value: i128) -> Option<bool> {
        match self {
            RefPred::True => Some(true),
            RefPred::False => Some(false),
            RefPred::And(items) => {
                let mut all = true;
                for item in items {
                    match item.eval_const_int(value) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => all = false,
                    }
                }
                all.then_some(true)
            }
            RefPred::Or(items) => {
                let mut all_false = true;
                for item in items {
                    match item.eval_const_int(value) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => all_false = false,
                    }
                }
                all_false.then_some(false)
            }
            RefPred::Not(inner) => inner.eval_const_int(value).map(|b| !b),
            RefPred::IntCmp { op, lhs, rhs } => {
                let l = lhs
                    .map_vars(&mut |k| match k {
                        VarKey::SelfVal => RefIntExpr::Const(value),
                        other => RefIntExpr::Var(other),
                    })
                    .eval_const()?;
                let r = rhs
                    .map_vars(&mut |k| match k {
                        VarKey::SelfVal => RefIntExpr::Const(value),
                        other => RefIntExpr::Var(other),
                    })
                    .eval_const()?;
                Some(eval_cmp_i128(*op, l, r))
            }
            _ => None,
        }
    }

    /// Evaluates a predicate on a constant float value (strict IEEE 754 semantics).
    pub(crate) fn eval_const_float(&self, value: f64) -> Option<bool> {
        match self {
            RefPred::True => Some(true),
            RefPred::False => Some(false),
            RefPred::And(items) => {
                let mut all = true;
                for item in items {
                    match item.eval_const_float(value) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => all = false,
                    }
                }
                all.then_some(true)
            }
            RefPred::Or(items) => {
                let mut all_false = true;
                for item in items {
                    match item.eval_const_float(value) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => all_false = false,
                    }
                }
                all_false.then_some(false)
            }
            RefPred::Not(inner) => inner.eval_const_float(value).map(|b| !b),
            RefPred::FloatCmp {
                op,
                var: VarKey::SelfVal,
                value: rhs,
            } => Some(eval_cmp_f64(*op, value, *rhs)),
            RefPred::FloatIsFinite(VarKey::SelfVal) => Some(value.is_finite()),
            RefPred::FloatIsNan(VarKey::SelfVal) => Some(value.is_nan()),
            _ => None,
        }
    }

    /// Evaluates a predicate on a constant collection length (for empty `Default` arrays/strings).
    pub(crate) fn eval_const_len(&self, length: i128) -> Option<bool> {
        match self {
            RefPred::True => Some(true),
            RefPred::False => Some(false),
            RefPred::And(items) => {
                let mut all = true;
                for item in items {
                    match item.eval_const_len(length) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => all = false,
                    }
                }
                all.then_some(true)
            }
            RefPred::Or(items) => {
                let mut all_false = true;
                for item in items {
                    match item.eval_const_len(length) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => all_false = false,
                    }
                }
                all_false.then_some(false)
            }
            RefPred::Not(inner) => inner.eval_const_len(length).map(|b| !b),
            RefPred::IntCmp { op, lhs, rhs } => {
                let l = lhs
                    .map_vars(&mut |k| match k {
                        VarKey::Len(usize::MAX) => RefIntExpr::Const(length),
                        other => RefIntExpr::Var(other),
                    })
                    .eval_const()?;
                let r = rhs
                    .map_vars(&mut |k| match k {
                        VarKey::Len(usize::MAX) => RefIntExpr::Const(length),
                        other => RefIntExpr::Var(other),
                    })
                    .eval_const()?;
                Some(eval_cmp_i128(*op, l, r))
            }
            _ => None,
        }
    }
}

/// Sentinel key representing `v.length` for `{ v: [T] | v.length >= 1 }`.
pub(crate) const SELF_LEN_KEY: VarKey = VarKey::Len(usize::MAX);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RefinedSpec {
    pub binder: String,
    pub pred: RefPred,
    pub base_ty: Type,
    pub span: Span,
}

/// Structural refinement mirror of a `TypeExpr` (avoids bloating `check::Type`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum RefinementShape {
    #[default]
    None,
    Leaf(RefinedSpec),
    /// Refinement on elements of `[T]`, `[T..]`, `[T; N]`, `Vec<T>`, `[|T|]`, or `ref`/`ref mut` thereof.
    Elem {
        outer: Option<RefinedSpec>,
        elem: Box<RefinementShape>,
    },
    Tuple(Vec<RefinementShape>),
    Record {
        record_id: usize,
        args: Vec<RefinementShape>,
    },
    Union {
        union_id: usize,
        args: Vec<RefinementShape>,
    },
    Func {
        params: Vec<RefinementShape>,
        ret: Box<RefinementShape>,
    },
}

impl RefinementShape {
    pub(crate) fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub(crate) fn leaf(&self) -> Option<&RefinedSpec> {
        match self {
            Self::Leaf(spec) => Some(spec),
            Self::Elem { outer, .. } => outer.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn elem_leaf(&self) -> Option<&RefinedSpec> {
        match self {
            Self::Elem { elem, .. } => elem.leaf(),
            _ => None,
        }
    }
}

/// Static facts proven at a function's entry from refined parameter types and `@refines`.
/// Consumed by `effects.rs` (`@no_trap`), `ranges.rs`, and `llvm*.rs` after erasure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StaticEntryFacts {
    /// Parameter index -> inclusive integer interval (for `<= 64`-bit integers and `fix64<S>`).
    pub intervals: BTreeMap<usize, Interval>,
    /// Parameter indices proven `!= 0` (covers non-convex `v != 0` too).
    pub non_zero: BTreeSet<usize>,
    /// Signed parameter indices proven `!= -1` (prevents `MIN / -1` overflow trap).
    pub not_minus_one: BTreeSet<usize>,
    /// `(index_param, collection_param)` proven `0 <= param[i] < len(param[xs])`.
    pub in_bounds: BTreeSet<(usize, usize)>,
    /// `(index_param, collection_param)` proven `param[i] <= len(param[xs])`.
    pub upper_bounds: BTreeSet<(usize, usize)>,
    /// `collection_param` -> guaranteed minimum length (`>= 1`).
    pub min_lengths: BTreeMap<usize, u64>,
    /// `(xs_param, ys_param)` proven `len(param[xs]) == len(param[ys])`.
    pub eq_lengths: BTreeSet<(usize, usize)>,
    /// `(offset_param, collection_param, width)` proven `0 <= offset && offset + width <= len(xs)`.
    pub windows: Vec<(usize, usize, u64)>,
    /// Collection parameter index -> inclusive interval guaranteed for every element.
    pub elem_intervals: BTreeMap<usize, Interval>,
    /// Collection parameter index -> every element proven `!= 0`.
    pub elem_non_zero: BTreeSet<usize>,
    /// Immutable local ID -> proven tighter inclusive interval (from `@returns`, `get`, annotations).
    pub local_intervals: BTreeMap<usize, Interval>,
    /// Immutable local ID -> proven `!= 0`.
    pub local_non_zero: BTreeSet<usize>,
    /// Immutable local ID -> proven `!= -1` (signed).
    pub local_not_minus_one: BTreeSet<usize>,
    /// `(index_local, collection_local)` proven `0 <= local[i] < len(local[xs])`.
    pub local_in_bounds: BTreeSet<(usize, usize)>,
}

impl StaticEntryFacts {
    pub(crate) fn is_empty(&self) -> bool {
        self.intervals.is_empty()
            && self.non_zero.is_empty()
            && self.not_minus_one.is_empty()
            && self.in_bounds.is_empty()
            && self.upper_bounds.is_empty()
            && self.min_lengths.is_empty()
            && self.eq_lengths.is_empty()
            && self.windows.is_empty()
            && self.elem_intervals.is_empty()
            && self.elem_non_zero.is_empty()
            && self.local_intervals.is_empty()
            && self.local_non_zero.is_empty()
            && self.local_not_minus_one.is_empty()
            && self.local_in_bounds.is_empty()
    }
}

/// Static refinement signature metadata attached to a top-level function.
#[derive(Clone, Debug, Default)]
pub(crate) struct FunctionRefinements {
    pub param_shapes: Vec<RefinementShape>,
    pub return_shape: RefinementShape,
    /// Normalized `@refines` predicates referencing `VarKey::Param(i)` / `VarKey::ParamLen(i)`.
    pub refines: Vec<(RefPred, Span)>,
    /// Normalized `@returns` predicates referencing `VarKey::Param(i)` / `VarKey::ResultVal`.
    pub returns: Vec<(RefPred, Span)>,
    /// Whether any `@refines` / `@returns` clause relates 2+ parameters (or param + result).
    pub has_dependent_contract: bool,
    /// Pre-computed static entry facts for `effects.rs`, `ranges.rs`, and `llvm*.rs`.
    pub entry_facts: StaticEntryFacts,
}

impl FunctionRefinements {
    pub(crate) fn is_empty(&self) -> bool {
        self.param_shapes.iter().all(RefinementShape::is_none)
            && self.return_shape.is_none()
            && self.refines.is_empty()
            && self.returns.is_empty()
    }
}

/// IEEE 754 floating-point abstract facts for one variable.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FloatFact {
    pub is_nan: bool,
    pub non_nan: bool,
    pub finite: bool,
    /// Lower bound `(value, inclusive)`.
    pub lo: Option<(f64, bool)>,
    /// Upper bound `(value, inclusive)`.
    pub hi: Option<(f64, bool)>,
    /// Exact forbidden finite constants (note: `!= 0.0` does NOT set `non_nan`).
    pub non_zero: bool,
}

impl FloatFact {
    pub(crate) fn assume_cmp(&mut self, op: CmpOp, value: f64) {
        if value.is_nan() {
            return;
        }
        match op {
            CmpOp::Eq => {
                self.non_nan = true;
                if value.is_finite() {
                    self.finite = true;
                }
                self.tighten_lo(value, true);
                self.tighten_hi(value, true);
            }
            CmpOp::Ne => {
                // IEEE 754: `NaN != c` is true, so `!=` does NOT imply `non_nan`!
                if value == 0.0 {
                    self.non_zero = true;
                }
            }
            CmpOp::Gt => {
                self.non_nan = true;
                self.tighten_lo(value, false);
                if value >= 0.0 {
                    self.non_zero = true;
                }
            }
            CmpOp::Ge => {
                self.non_nan = true;
                self.tighten_lo(value, true);
                if value > 0.0 {
                    self.non_zero = true;
                }
            }
            CmpOp::Lt => {
                self.non_nan = true;
                self.tighten_hi(value, false);
                if value <= 0.0 {
                    self.non_zero = true;
                }
            }
            CmpOp::Le => {
                self.non_nan = true;
                self.tighten_hi(value, true);
                if value < 0.0 {
                    self.non_zero = true;
                }
            }
        }
        if let (Some((l, _)), Some((h, _))) = (self.lo, self.hi)
            && l.is_finite()
            && h.is_finite()
        {
            self.finite = true;
        }
    }

    fn tighten_lo(&mut self, value: f64, inclusive: bool) {
        self.lo = match self.lo {
            None => Some((value, inclusive)),
            Some((cur, cur_inc)) => {
                if value > cur || (value == cur && !inclusive && cur_inc) {
                    Some((value, inclusive))
                } else {
                    Some((cur, cur_inc))
                }
            }
        };
    }

    fn tighten_hi(&mut self, value: f64, inclusive: bool) {
        self.hi = match self.hi {
            None => Some((value, inclusive)),
            Some((cur, cur_inc)) => {
                if value < cur || (value == cur && !inclusive && cur_inc) {
                    Some((value, inclusive))
                } else {
                    Some((cur, cur_inc))
                }
            }
        };
    }

    pub(crate) fn proves_cmp(&self, op: CmpOp, value: f64) -> bool {
        if self.is_nan || value.is_nan() {
            return matches!(op, CmpOp::Ne);
        }
        match op {
            CmpOp::Eq => {
                matches!((self.lo, self.hi), (Some((l, true)), Some((h, true))) if l == value && h == value)
            }
            CmpOp::Ne => {
                if value == 0.0 && self.non_zero {
                    return true;
                }
                if let Some((l, inc)) = self.lo
                    && (l > value || (l == value && !inc))
                {
                    return true;
                }
                if let Some((h, inc)) = self.hi
                    && (h < value || (h == value && !inc))
                {
                    return true;
                }
                false
            }
            CmpOp::Gt => self
                .lo
                .is_some_and(|(l, inc)| l > value || (l == value && !inc)),
            CmpOp::Ge => self.lo.is_some_and(|(l, _)| l >= value),
            CmpOp::Lt => self
                .hi
                .is_some_and(|(h, inc)| h < value || (h == value && !inc)),
            CmpOp::Le => self.hi.is_some_and(|(h, _)| h <= value),
        }
    }

    pub(crate) fn join(a: &Self, b: &Self) -> Self {
        let lo = match (a.lo, b.lo) {
            (Some((la, ia)), Some((lb, ib))) => {
                if la < lb {
                    Some((la, ia))
                } else if lb < la {
                    Some((lb, ib))
                } else {
                    Some((la, ia || ib))
                }
            }
            _ => None,
        };
        let hi = match (a.hi, b.hi) {
            (Some((ha, ia)), Some((hb, ib))) => {
                if ha > hb {
                    Some((ha, ia))
                } else if hb > ha {
                    Some((hb, ib))
                } else {
                    Some((ha, ia || ib))
                }
            }
            _ => None,
        };
        Self {
            is_nan: a.is_nan && b.is_nan,
            non_nan: a.non_nan && b.non_nan,
            finite: a.finite && b.finite,
            lo,
            hi,
            non_zero: a.non_zero && b.non_zero,
        }
    }
}

/// Exact inclusive bounds of an integer or fixed-point backing type inside `i128`.
/// Returns `None` only for `i128u` whose `MAX` exceeds `i128::MAX`.
pub(crate) fn int_type_bounds(bits: u16, signed: bool) -> Option<(i128, i128)> {
    match (bits, signed) {
        (1..=127, true) => {
            let half = 1i128 << (bits - 1);
            Some((-half, half - 1))
        }
        (128, true) => Some((i128::MIN, i128::MAX)),
        (1..=126, false) => Some((0, (1i128 << bits) - 1)),
        (127, false) => Some((0, i128::MAX)),
        _ => None,
    }
}

fn bit_mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

fn wrap_int_i128(val: i128, bits: u16, signed: bool) -> i128 {
    if bits >= 128 {
        return val;
    }
    let mask = bit_mask(bits);
    let raw = (val as u128) & mask;
    if signed && (raw & (1u128 << (bits - 1))) != 0 {
        (raw | !mask) as i128
    } else {
        raw as i128
    }
}

fn infer_ast_int_shape(expr: &Expr, lookup: &PredLookup<'_>) -> Option<(u16, bool)> {
    match &expr.kind {
        ExprKind::Name(ident) => lookup
            .resolve_var(&ident.text)
            .and_then(|(_, ty)| type_int_shape(peel_ref(&ty))),
        ExprKind::Integer(_, Some(sfx)) => match sfx.as_str() {
            "i8" => Some((8, true)),
            "u8" | "i8u" | "ubyte" => Some((8, false)),
            "i16" => Some((16, true)),
            "u16" | "i16u" => Some((16, false)),
            "i32" => Some((32, true)),
            "u32" | "i32u" => Some((32, false)),
            "i64" => Some((64, true)),
            "u64" | "i64u" => Some((64, false)),
            "i128" => Some((128, true)),
            "u128" | "i128u" => Some((128, false)),
            _ => None,
        },
        ExprKind::Field(_, field) if field.text == "length" => Some((64, true)),
        ExprKind::Dereference(inner, _) | ExprKind::Unary(_, inner) => {
            infer_ast_int_shape(inner, lookup)
        }
        ExprKind::Binary(_, lhs, rhs) => {
            infer_ast_int_shape(lhs, lookup).or_else(|| infer_ast_int_shape(rhs, lookup))
        }
        _ => None,
    }
}

pub(crate) fn type_int_shape(ty: &Type) -> Option<(u16, bool)> {
    match ty {
        Type::Integer(bits, signed) => Some((*bits, *signed)),
        Type::FixedPoint(bits, _) => Some((*bits, true)),
        Type::Char => Some((16, false)),
        Type::Utf8Char => Some((32, false)),
        _ => None,
    }
}

/// Flow-sensitive refinement fact environment (bit-width intervals + zone DBM + mods + floats).
#[derive(Clone, Debug, Default)]
pub(crate) struct FactEnv {
    /// Inclusive bounds `lo <= var <= hi`.
    pub intervals: BTreeMap<VarKey, (i128, i128)>,
    /// Bit-width / signedness per integer variable for overflow-sound arithmetic.
    pub int_shapes: BTreeMap<VarKey, (u16, bool)>,
    /// Excluded exact values (`var != c`).
    pub excluded: BTreeMap<VarKey, BTreeSet<i128>>,
    /// Congruence facts `(k, r)` with `k > 0, 0 <= r < k`: `var % k == r` (or `(var & (k-1)) == r` for `var >= 0`).
    pub mods: BTreeMap<VarKey, BTreeSet<(i128, i128)>>,
    /// Difference-bound constraints: `(u, v) -> c` meaning `u - v <= c`.
    pub diffs: BTreeMap<(VarKey, VarKey), i128>,
    /// Half-upper bounds `2 * u <= v + c` (for `for i in 0 .. (n / 2) - 1` proofs).
    pub scaled_upper: BTreeMap<(VarKey, VarKey), (i128, i128)>,
    /// IEEE 754 float facts.
    pub floats: BTreeMap<VarKey, FloatFact>,
    /// Known boolean variable values.
    pub bools: BTreeMap<VarKey, bool>,
    /// Local ID -> refinement spec guaranteed for every element of that collection.
    pub elem_specs: BTreeMap<usize, RefinedSpec>,
    /// Local ID -> refinement spec that a mutable local must preserve on every assignment.
    pub local_invariants: BTreeMap<usize, RefinedSpec>,
    /// Local ID -> structural shape (for `ref mut` invariance and nested array/tuple propagation).
    pub local_shapes: BTreeMap<usize, RefinementShape>,
    /// Tracks whether the solver hit contradiction (`false` assumed in unreachable branch).
    pub unreachable: bool,
    /// Distinct variable count tracked for `MAX_SOLVER_VARS` resource limit.
    pub vars: BTreeSet<VarKey>,
}

impl FactEnv {
    pub(crate) fn check_limit(&self, span: Span) -> Result<(), Diagnostic> {
        if self.vars.len() > MAX_SOLVER_VARS {
            return Err(Diagnostic::of(
                DiagnosticKind::RefinementSolverLimit,
                format!(
                    "refinement solver exceeded the limit of {MAX_SOLVER_VARS} tracked variables in one function; split the function"
                ),
                span,
            ));
        }
        Ok(())
    }

    pub(crate) fn declare_var(&mut self, var: VarKey, ty: &Type) {
        self.vars.insert(var);
        if let Some((bits, signed)) = type_int_shape(ty) {
            self.int_shapes.insert(var, (bits, signed));
            if let Some((lo, hi)) = int_type_bounds(bits, signed) {
                self.tighten_interval(var, lo, hi);
            }
        }
        if matches!(
            var,
            VarKey::Len(_) | VarKey::ParamLen(_) | VarKey::ResultLen
        ) {
            self.int_shapes.insert(var, (64, true));
            self.tighten_interval(var, 0, i64::MAX as i128);
        }
        // Arrays / slices / strings / Vecs always have `0 <= length <= i64::MAX`.
        if is_length_bearing_type(ty) {
            let len_var = match var {
                VarKey::Local(id) => Some(VarKey::Len(id)),
                VarKey::Param(i) => Some(VarKey::ParamLen(i)),
                VarKey::ResultVal => Some(VarKey::ResultLen),
                VarKey::SelfVal => Some(SELF_LEN_KEY),
                _ => None,
            };
            if let Some(lv) = len_var {
                self.vars.insert(lv);
                self.int_shapes.insert(lv, (64, true));
                self.tighten_interval(lv, 0, i64::MAX as i128);
            }
        }
    }

    pub(crate) fn tighten_interval(&mut self, var: VarKey, lo: i128, hi: i128) {
        self.vars.insert(var);
        let entry = self.intervals.entry(var).or_insert((lo, hi));
        entry.0 = entry.0.max(lo);
        entry.1 = entry.1.min(hi);
        if entry.0 > entry.1 {
            self.unreachable = true;
        }
    }

    pub(crate) fn add_excluded(&mut self, var: VarKey, value: i128) {
        self.vars.insert(var);
        self.excluded.entry(var).or_default().insert(value);
        if let Some((lo, hi)) = self.intervals.get_mut(&var) {
            if *lo == value {
                *lo = lo.saturating_add(1);
            }
            if *hi == value {
                *hi = hi.saturating_sub(1);
            }
            if *lo > *hi {
                self.unreachable = true;
            }
        }
    }

    pub(crate) fn add_diff(&mut self, u: VarKey, v: VarKey, c: i128) {
        self.vars.insert(u);
        self.vars.insert(v);
        if u == v {
            if c < 0 {
                self.unreachable = true;
            }
            return;
        }
        let changed = match self.diffs.get_mut(&(u, v)) {
            Some(cur) if *cur <= c => false,
            Some(cur) => {
                *cur = c;
                true
            }
            None => {
                self.diffs.insert((u, v), c);
                true
            }
        };
        if !changed {
            return;
        }
        // Incremental transitive closure bounded by `MAX_SOLVER_VARS`.
        let mut updates: Vec<((VarKey, VarKey), i128)> = Vec::new();
        for (&(a, b), &ab) in &self.diffs {
            if b == u && a != v {
                let ac = ab.saturating_add(c);
                if self.diffs.get(&(a, v)).is_none_or(|&old| ac < old) {
                    updates.push(((a, v), ac));
                }
            }
            if a == v && b != u {
                let ub = c.saturating_add(ab);
                if self.diffs.get(&(u, b)).is_none_or(|&old| ub < old) {
                    updates.push(((u, b), ub));
                }
            }
        }
        for ((a, b), val) in updates {
            if a == b {
                if val < 0 {
                    self.unreachable = true;
                }
            } else {
                let slot = self.diffs.entry((a, b)).or_insert(val);
                if val < *slot {
                    *slot = val;
                }
            }
        }
        // Propagate bounds between `u` and `v`: `u <= v + c` and `v >= u - c`.
        if let Some(&(v_lo, v_hi)) = self.intervals.get(&v) {
            self.tighten_interval(u, i128::MIN, v_hi.saturating_add(c));
            let _ = v_lo;
        }
        if let Some(&(u_lo, _)) = self.intervals.get(&u) {
            self.tighten_interval(v, u_lo.saturating_sub(c), i128::MAX);
        }
    }

    pub(crate) fn add_equal(&mut self, u: VarKey, v: VarKey) {
        self.add_diff(u, v, 0);
        self.add_diff(v, u, 0);
        if let Some(&(lo, hi)) = self.intervals.get(&u) {
            self.tighten_interval(v, lo, hi);
        }
        if let Some(&(lo, hi)) = self.intervals.get(&v) {
            self.tighten_interval(u, lo, hi);
        }
    }

    /// Snapshots all known facts (shape, interval, zone equalities, exclusions, modulus, float,
    /// bool, and scaled upper bounds) from `src` onto a fresh snapshot variable `dst` so later
    /// mutations of `src` leave `dst` intact (A60 left-to-right call argument evaluation).
    pub(crate) fn snapshot_var(&mut self, dst: VarKey, src: VarKey) {
        self.vars.insert(dst);
        if let Some(&sh) = self.int_shapes.get(&src) {
            self.int_shapes.insert(dst, sh);
        }
        if let Some(&iv) = self.intervals.get(&src) {
            self.intervals.insert(dst, iv);
        }
        self.add_equal(dst, src);
        if let Some(ex) = self.excluded.get(&src).cloned() {
            self.excluded.entry(dst).or_default().extend(ex);
        }
        if let Some(ms) = self.mods.get(&src).cloned() {
            self.mods.entry(dst).or_default().extend(ms);
        }
        if let Some(&ff) = self.floats.get(&src) {
            self.floats.insert(dst, ff);
        }
        if let Some(&b) = self.bools.get(&src) {
            self.bools.insert(dst, b);
        }
        let extra_scaled: Vec<((VarKey, VarKey), (i128, i128))> = self
            .scaled_upper
            .iter()
            .filter_map(|(&(u, v), &val)| {
                if u == src {
                    Some(((dst, v), val))
                } else if v == src {
                    Some(((u, dst), val))
                } else {
                    None
                }
            })
            .collect();
        for (pair, val) in extra_scaled {
            self.scaled_upper.insert(pair, val);
        }
    }

    pub(crate) fn kill_var(&mut self, target: VarKey) {
        self.intervals.remove(&target);
        self.excluded.remove(&target);
        self.mods.remove(&target);
        self.floats.remove(&target);
        self.bools.remove(&target);
        self.diffs.retain(|&(u, v), _| u != target && v != target);
        self.scaled_upper
            .retain(|&(u, v), _| u != target && v != target);
        // Re-seed type bounds for the killed variable if known.
        if let Some(&(bits, signed)) = self.int_shapes.get(&target)
            && let Some((lo, hi)) = int_type_bounds(bits, signed)
        {
            self.intervals.insert(target, (lo, hi));
        }
        if matches!(
            target,
            VarKey::Len(_) | VarKey::ParamLen(_) | VarKey::ResultLen
        ) {
            self.intervals.insert(target, (0, i64::MAX as i128));
        }
    }

    pub(crate) fn kill_local(&mut self, local_id: usize, kill_len: bool) {
        self.kill_var(VarKey::Local(local_id));
        if kill_len {
            self.kill_var(VarKey::Len(local_id));
        }
    }

    /// Joins two branch environments at a merge point (intersection of facts).
    pub(crate) fn join(a: &Self, b: &Self) -> Self {
        if a.unreachable {
            return b.clone();
        }
        if b.unreachable {
            return a.clone();
        }
        let mut out = Self {
            int_shapes: a.int_shapes.clone(),
            local_invariants: a.local_invariants.clone(),
            local_shapes: a.local_shapes.clone(),
            ..Self::default()
        };
        for (&k, &v) in &b.int_shapes {
            out.int_shapes.entry(k).or_insert(v);
        }
        for (&k, &(alo, ahi)) in &a.intervals {
            if let Some(&(blo, bhi)) = b.intervals.get(&k) {
                out.intervals.insert(k, (alo.min(blo), ahi.max(bhi)));
                out.vars.insert(k);
            }
        }
        for (k, aset) in &a.excluded {
            if let Some(bset) = b.excluded.get(k) {
                let inter: BTreeSet<i128> = aset.intersection(bset).copied().collect();
                if !inter.is_empty() {
                    out.excluded.insert(*k, inter);
                    out.vars.insert(*k);
                }
            }
        }
        for (k, aset) in &a.mods {
            if let Some(bset) = b.mods.get(k) {
                let inter: BTreeSet<(i128, i128)> = aset.intersection(bset).copied().collect();
                if !inter.is_empty() {
                    out.mods.insert(*k, inter);
                    out.vars.insert(*k);
                }
            }
        }
        for (&pair, &ac) in &a.diffs {
            if let Some(&bc) = b.diffs.get(&pair) {
                out.diffs.insert(pair, ac.max(bc));
                out.vars.insert(pair.0);
                out.vars.insert(pair.1);
            }
        }
        for (&k, af) in &a.floats {
            if let Some(bf) = b.floats.get(&k) {
                let joined = FloatFact::join(af, bf);
                if joined != FloatFact::default() {
                    out.floats.insert(k, joined);
                    out.vars.insert(k);
                }
            }
        }
        for (&k, &av) in &a.bools {
            if b.bools.get(&k) == Some(&av) {
                out.bools.insert(k, av);
                out.vars.insert(k);
            }
        }
        for (&id, spec) in &a.elem_specs {
            if b.elem_specs.get(&id) == Some(spec) {
                out.elem_specs.insert(id, spec.clone());
            }
        }
        out
    }

    pub(crate) fn assume_pred(&mut self, pred: &RefPred) {
        if self.unreachable {
            return;
        }
        match pred {
            RefPred::True => {}
            RefPred::False => self.unreachable = true,
            RefPred::And(items) => {
                for item in items {
                    self.assume_pred(item);
                }
            }
            RefPred::Or(items) => {
                // Sound hull of disjuncts: e.g. `(v >= 1 && v <= 5) || (v >= 10 && v <= 20)`.
                if items.is_empty() {
                    self.unreachable = true;
                    return;
                }
                let mut joined: Option<FactEnv> = None;
                for item in items {
                    let mut branch = self.clone();
                    branch.assume_pred(item);
                    joined = Some(match joined {
                        None => branch,
                        Some(acc) => FactEnv::join(&acc, &branch),
                    });
                }
                if let Some(j) = joined {
                    *self = j;
                }
            }
            RefPred::Not(inner) => match inner.as_ref() {
                RefPred::FloatIsNan(var) => {
                    self.vars.insert(*var);
                    let f = self.floats.entry(*var).or_default();
                    if f.is_nan {
                        self.unreachable = true;
                    } else {
                        f.non_nan = true;
                    }
                }
                RefPred::BoolVar(var) => {
                    self.vars.insert(*var);
                    self.bools.insert(*var, false);
                }
                RefPred::IntCmp { op, lhs, rhs } => {
                    self.assume_int_cmp(op.negate(), lhs, rhs);
                }
                RefPred::And(items) => {
                    let negated = RefPred::or_all(items.iter().map(RefPred::negate).collect());
                    self.assume_pred(&negated);
                }
                RefPred::Or(items) => {
                    let negated = RefPred::and_all(items.iter().map(RefPred::negate).collect());
                    self.assume_pred(&negated);
                }
                RefPred::Not(double) => self.assume_pred(double),
                _ => {}
            },
            RefPred::IntCmp { op, lhs, rhs } => self.assume_int_cmp(*op, lhs, rhs),
            RefPred::FloatCmp { op, var, value } => {
                self.vars.insert(*var);
                let f = self.floats.entry(*var).or_default();
                if f.is_nan && !matches!(op, CmpOp::Ne) {
                    self.unreachable = true;
                } else {
                    f.assume_cmp(*op, *value);
                    if f.is_nan && f.non_nan {
                        self.unreachable = true;
                    }
                }
            }
            RefPred::FloatIsFinite(var) => {
                self.vars.insert(*var);
                let f = self.floats.entry(*var).or_default();
                if f.is_nan {
                    self.unreachable = true;
                } else {
                    f.non_nan = true;
                    f.finite = true;
                }
            }
            RefPred::FloatIsNan(var) => {
                self.vars.insert(*var);
                let f = self.floats.entry(*var).or_default();
                if f.non_nan {
                    self.unreachable = true;
                } else {
                    f.is_nan = true;
                    f.non_zero = true;
                }
            }
            RefPred::BoolVar(var) => {
                self.vars.insert(*var);
                self.bools.insert(*var, true);
            }
        }
    }

    fn assume_int_cmp(&mut self, op: CmpOp, lhs: &RefIntExpr, rhs: &RefIntExpr) {
        // General interval tightening for `v <op> expr` (handles 3+ variable sums like `tmp == a + b`
        // and non-linear operations like shifts/bitand/div/min/max/abs with bit-width wrap soundness).
        let tighten_var_from_expr = |env: &mut Self, v: VarKey, cmp: CmpOp, other: &RefIntExpr| {
            let sh = env
                .int_shapes
                .get(&v)
                .copied()
                .or_else(|| env.expr_int_shape(other));
            if let Some((lo, hi)) = env.eval_interval(other, sh) {
                match cmp {
                    CmpOp::Eq => env.tighten_interval(v, lo, hi),
                    CmpOp::Le => env.tighten_interval(v, i128::MIN, hi),
                    CmpOp::Lt => env.tighten_interval(v, i128::MIN, hi.saturating_sub(1)),
                    CmpOp::Ge => env.tighten_interval(v, lo, i128::MAX),
                    CmpOp::Gt => env.tighten_interval(v, lo.saturating_add(1), i128::MAX),
                    CmpOp::Ne if lo == hi => env.add_excluded(v, lo),
                    CmpOp::Ne => {}
                }
            }
        };
        if let RefIntExpr::Var(v) = lhs {
            tighten_var_from_expr(self, *v, op, rhs);
        }
        if let RefIntExpr::Var(v) = rhs {
            tighten_var_from_expr(self, *v, op.flip(), lhs);
        }

        // Soundness (A60): never linearize or derive algebraic consequences from integer
        // arithmetic expressions that are not proven free of two's-complement wrap at their
        // operand bit width (e.g. `{ v: i8 | v + 127 <= 0 }` or `{ v: i8 | v == (127i8 + 1i8) }`).
        let cmp_shape = self
            .expr_int_shape(lhs)
            .or_else(|| self.expr_int_shape(rhs));
        if !self.expr_proven_no_wrap_in(lhs, cmp_shape)
            || !self.expr_proven_no_wrap_in(rhs, cmp_shape)
        {
            return;
        }

        // Recognize congruence / alignment patterns: `(v % k) == r` or `(v & mask) == r`.
        if op == CmpOp::Eq {
            self.try_assume_mod_or_mask(lhs, rhs);
            self.try_assume_mod_or_mask(rhs, lhs);
            // Recognize `x == y / c` or `x <= y / c - k` for scaled bounds.
            self.try_assume_div_bound(CmpOp::Eq, lhs, rhs);
            self.try_assume_div_bound(CmpOp::Eq, rhs, lhs);
        } else {
            self.try_assume_div_bound(op, lhs, rhs);
            self.try_assume_div_bound(op.flip(), rhs, lhs);
        }

        // Convert `lhs - rhs` to linear form: `const_part + sum(coeff * var)`.
        let Some((c, terms)) = linear_diff(lhs, rhs) else {
            return;
        };
        if terms.is_empty() {
            if !eval_cmp_i128(op, c, 0) {
                self.unreachable = true;
            }
            return;
        }
        // Single variable `a * v + c <op> 0`.
        if terms.len() == 1 {
            let (&v, &a) = terms.iter().next().unwrap();
            if a == 1 {
                if let Some(nc) = c.checked_neg() {
                    self.assume_var_vs_const(v, op, nc);
                }
            } else if a == -1 {
                self.assume_var_vs_const(v, op.flip(), c);
            } else if a > 0 {
                let Some(nc) = c.checked_neg() else {
                    return;
                };
                match op {
                    CmpOp::Le => {
                        if let Some(hi) = div_floor(nc, a) {
                            self.tighten_interval(v, i128::MIN, hi);
                        }
                    }
                    CmpOp::Lt => {
                        if let Some(hi) = nc.checked_sub(1).and_then(|n| div_floor(n, a)) {
                            self.tighten_interval(v, i128::MIN, hi);
                        }
                    }
                    CmpOp::Ge => {
                        if let Some(lo) = div_ceil(nc, a) {
                            self.tighten_interval(v, lo, i128::MAX);
                        }
                    }
                    CmpOp::Gt => {
                        if let Some(lo) = nc.checked_add(1).and_then(|n| div_ceil(n, a)) {
                            self.tighten_interval(v, lo, i128::MAX);
                        }
                    }
                    CmpOp::Eq => {
                        if let (Some(rem), Some(val)) = (nc.checked_rem(a), nc.checked_div(a)) {
                            if rem == 0 {
                                self.tighten_interval(v, val, val);
                            } else {
                                self.unreachable = true;
                            }
                        }
                    }
                    CmpOp::Ne => {
                        if let (Some(rem), Some(val)) = (nc.checked_rem(a), nc.checked_div(a))
                            && rem == 0
                        {
                            self.add_excluded(v, val);
                        }
                    }
                }
            } else if a < 0 {
                let Some(pa) = a.checked_neg() else {
                    return;
                };
                match op {
                    CmpOp::Le => {
                        if let Some(lo) = div_ceil(c, pa) {
                            self.tighten_interval(v, lo, i128::MAX);
                        }
                    }
                    CmpOp::Lt => {
                        if let Some(lo) = c.checked_add(1).and_then(|n| div_ceil(n, pa)) {
                            self.tighten_interval(v, lo, i128::MAX);
                        }
                    }
                    CmpOp::Ge => {
                        if let Some(hi) = div_floor(c, pa) {
                            self.tighten_interval(v, i128::MIN, hi);
                        }
                    }
                    CmpOp::Gt => {
                        if let Some(hi) = c.checked_sub(1).and_then(|n| div_floor(n, pa)) {
                            self.tighten_interval(v, i128::MIN, hi);
                        }
                    }
                    CmpOp::Eq => {
                        if let (Some(rem), Some(val)) = (c.checked_rem(pa), c.checked_div(pa)) {
                            if rem == 0 {
                                self.tighten_interval(v, val, val);
                            } else {
                                self.unreachable = true;
                            }
                        }
                    }
                    CmpOp::Ne => {
                        if let (Some(rem), Some(val)) = (c.checked_rem(pa), c.checked_div(pa))
                            && rem == 0
                        {
                            self.add_excluded(v, val);
                        }
                    }
                }
            }
            return;
        }
        // Two variables `u - v + c <op> 0`.
        if terms.len() == 2 {
            let mut iter = terms.iter();
            let (&v1, &a1) = iter.next().unwrap();
            let (&v2, &a2) = iter.next().unwrap();
            let Some(nc) = c.checked_neg() else {
                return;
            };
            if a1 == 1 && a2 == -1 {
                self.assume_diff_cmp(v1, v2, op, nc);
            } else if a1 == -1 && a2 == 1 {
                self.assume_diff_cmp(v2, v1, op, nc);
            } else if a1 == 1 && a2 == 1 {
                // `v1 + v2 + c <op> 0` -> tighten individual intervals using the other variable.
                self.tighten_sum_bound(v1, v2, op, nc);
            }
        }
    }

    fn assume_var_vs_const(&mut self, v: VarKey, op: CmpOp, k: i128) {
        match op {
            CmpOp::Eq => self.tighten_interval(v, k, k),
            CmpOp::Ne => self.add_excluded(v, k),
            CmpOp::Lt => match k.checked_sub(1) {
                Some(hi) => self.tighten_interval(v, i128::MIN, hi),
                None => self.unreachable = true,
            },
            CmpOp::Le => self.tighten_interval(v, i128::MIN, k),
            CmpOp::Gt => match k.checked_add(1) {
                Some(lo) => self.tighten_interval(v, lo, i128::MAX),
                None => self.unreachable = true,
            },
            CmpOp::Ge => self.tighten_interval(v, k, i128::MAX),
        }
    }

    fn assume_diff_cmp(&mut self, u: VarKey, v: VarKey, op: CmpOp, k: i128) {
        // `u - v <op> k`
        match op {
            CmpOp::Eq => {
                self.add_diff(u, v, k);
                if let Some(nk) = k.checked_neg() {
                    self.add_diff(v, u, nk);
                }
            }
            CmpOp::Le => self.add_diff(u, v, k),
            CmpOp::Lt => {
                if let Some(b) = k.checked_sub(1) {
                    self.add_diff(u, v, b);
                }
            }
            CmpOp::Ge => {
                if let Some(nk) = k.checked_neg() {
                    self.add_diff(v, u, nk);
                }
            }
            CmpOp::Gt => {
                if let Some(b) = k.checked_neg().and_then(|nk| nk.checked_sub(1)) {
                    self.add_diff(v, u, b);
                }
            }
            CmpOp::Ne => {}
        }
    }

    fn tighten_sum_bound(&mut self, a: VarKey, b: VarKey, op: CmpOp, k: i128) {
        let ia = self.intervals.get(&a).copied();
        let ib = self.intervals.get(&b).copied();
        if let Some((blo, bhi)) = ib {
            match op {
                CmpOp::Le => self.tighten_interval(a, i128::MIN, k.saturating_sub(blo)),
                CmpOp::Lt => {
                    self.tighten_interval(a, i128::MIN, k.saturating_sub(blo).saturating_sub(1))
                }
                CmpOp::Ge => self.tighten_interval(a, k.saturating_sub(bhi), i128::MAX),
                CmpOp::Gt => {
                    self.tighten_interval(a, k.saturating_sub(bhi).saturating_add(1), i128::MAX)
                }
                CmpOp::Eq => {
                    self.tighten_interval(a, k.saturating_sub(bhi), k.saturating_sub(blo));
                }
                CmpOp::Ne => {}
            }
        }
        if let Some((alo, ahi)) = ia {
            match op {
                CmpOp::Le => self.tighten_interval(b, i128::MIN, k.saturating_sub(alo)),
                CmpOp::Lt => {
                    self.tighten_interval(b, i128::MIN, k.saturating_sub(alo).saturating_sub(1))
                }
                CmpOp::Ge => self.tighten_interval(b, k.saturating_sub(ahi), i128::MAX),
                CmpOp::Gt => {
                    self.tighten_interval(b, k.saturating_sub(ahi).saturating_add(1), i128::MAX)
                }
                CmpOp::Eq => {
                    self.tighten_interval(b, k.saturating_sub(ahi), k.saturating_sub(alo));
                }
                CmpOp::Ne => {}
            }
        }
    }

    fn try_assume_mod_or_mask(&mut self, lhs: &RefIntExpr, rhs: &RefIntExpr) {
        let Some(r) = rhs.eval_const() else {
            return;
        };
        match lhs {
            RefIntExpr::RemConst(inner, k) if *k > 0 => {
                // Truncated remainder `v % k` lies strictly within `(-k, k)`.
                if r >= *k || k.checked_neg().is_some_and(|nk| r <= nk) {
                    self.unreachable = true;
                    return;
                }
                if let RefIntExpr::Var(v) = inner.as_ref() {
                    let rem = r.rem_euclid(*k);
                    self.vars.insert(*v);
                    self.mods.entry(*v).or_default().insert((*k, rem));
                    if r > 0 {
                        self.tighten_interval(*v, 0, i128::MAX);
                        self.add_excluded(*v, 0);
                    } else if r < 0 {
                        self.tighten_interval(*v, i128::MIN, 0);
                        self.add_excluded(*v, 0);
                    }
                }
            }
            RefIntExpr::BitAndConst(inner, mask) if *mask >= 0 => {
                if r < 0 || r > *mask {
                    self.unreachable = true;
                    return;
                }
                if let Some(k) = mask.checked_add(1)
                    && k > 0
                    && (k & (k - 1)) == 0
                    && r < k
                    && let RefIntExpr::Var(v) = inner.as_ref()
                {
                    self.vars.insert(*v);
                    self.mods.entry(*v).or_default().insert((k, r));
                    if r != 0 {
                        self.add_excluded(*v, 0);
                    }
                }
            }
            _ => {}
        }
    }

    /// Recognizes `i <= n / k + offset` (for `k >= 2`, e.g. `i <= n / 2 - 1` with `n >= 0`),
    /// deriving `i < n` (`i - n <= -1`) cleanly for loop bounds like `reverse_mut`.
    fn try_assume_div_bound(&mut self, op: CmpOp, lhs: &RefIntExpr, rhs: &RefIntExpr) {
        let RefIntExpr::Var(u) = lhs else {
            return;
        };
        let (v, k, offset) = match rhs {
            RefIntExpr::DivConst(inner, k) if *k >= 2 => {
                let RefIntExpr::Var(v) = inner.as_ref() else {
                    return;
                };
                (*v, *k, 0i128)
            }
            RefIntExpr::Sub(a, b) => {
                let (RefIntExpr::DivConst(inner, k), Some(c)) = (a.as_ref(), b.eval_const()) else {
                    return;
                };
                let RefIntExpr::Var(v) = inner.as_ref() else {
                    return;
                };
                if *k < 2 {
                    return;
                }
                let Some(nc) = c.checked_neg() else {
                    return;
                };
                (*v, *k, nc)
            }
            RefIntExpr::Add(a, b) => {
                let (RefIntExpr::DivConst(inner, k), Some(c)) = (a.as_ref(), b.eval_const()) else {
                    return;
                };
                let RefIntExpr::Var(v) = inner.as_ref() else {
                    return;
                };
                if *k < 2 {
                    return;
                }
                (*v, *k, c)
            }
            _ => return,
        };
        let upper_offset = match op {
            CmpOp::Le | CmpOp::Eq => offset,
            CmpOp::Lt => offset.saturating_sub(1),
            _ => return,
        };
        // Record `k * u <= v + k * upper_offset + (k - 1)`.
        // And whenever `v >= 0`, `v / k <= v`, so `u <= v + upper_offset`!
        self.scaled_upper.insert((*u, v), (k, upper_offset));
        if self.intervals.get(&v).is_some_and(|&(vlo, _)| vlo >= 0) {
            self.add_diff(*u, v, upper_offset);
        }
    }

    /// Infers the operand integer bit-width `(bits, signed)` for `expr` from declared variable
    /// shapes or explicit shift widths.
    pub(crate) fn expr_int_shape(&self, expr: &RefIntExpr) -> Option<(u16, bool)> {
        match expr {
            RefIntExpr::Const(_) => None,
            RefIntExpr::Var(v) => self.int_shapes.get(v).copied().or_else(|| {
                matches!(
                    v,
                    VarKey::Len(_)
                        | VarKey::ParamLen(_)
                        | VarKey::ResultLen
                        | VarKey::ConstParam(_)
                )
                .then_some((64, true))
            }),
            RefIntExpr::Add(a, b)
            | RefIntExpr::Sub(a, b)
            | RefIntExpr::Min(a, b)
            | RefIntExpr::Max(a, b) => self.expr_int_shape(a).or_else(|| self.expr_int_shape(b)),
            RefIntExpr::Neg(a)
            | RefIntExpr::MulConst(a, _)
            | RefIntExpr::DivConst(a, _)
            | RefIntExpr::RemConst(a, _)
            | RefIntExpr::BitAndConst(a, _)
            | RefIntExpr::Abs(a) => self.expr_int_shape(a),
            RefIntExpr::AshrConst(a, _, sh) | RefIntExpr::LshrConst(a, _, sh) => {
                (*sh).or_else(|| self.expr_int_shape(a))
            }
        }
    }

    /// Evaluates mathematical (unwrapped) inclusive bounds for `expr`, using zone bounds when
    /// `expr` is linear so differences like `n - 1 - i` stay sharp.
    fn eval_raw_interval(&self, expr: &RefIntExpr) -> Option<(i128, i128)> {
        if let Some((c, terms)) = linear_diff(expr, &RefIntExpr::Const(0))
            && let Some(iv) = self.eval_linear_interval(c, &terms)
        {
            return Some(iv);
        }
        match expr {
            RefIntExpr::Const(c) => Some((*c, *c)),
            RefIntExpr::Var(v) => self.intervals.get(v).copied(),
            RefIntExpr::Add(a, b) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let (bl, bh) = self.eval_raw_interval(b)?;
                Some((al.checked_add(bl)?, ah.checked_add(bh)?))
            }
            RefIntExpr::Sub(a, b) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let (bl, bh) = self.eval_raw_interval(b)?;
                Some((al.checked_sub(bh)?, ah.checked_sub(bl)?))
            }
            RefIntExpr::Neg(a) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                Some((ah.checked_neg()?, al.checked_neg()?))
            }
            RefIntExpr::MulConst(a, c) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let p1 = al.checked_mul(*c)?;
                let p2 = ah.checked_mul(*c)?;
                Some((p1.min(p2), p1.max(p2)))
            }
            RefIntExpr::DivConst(a, c) if *c != 0 => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let q1 = al.checked_div(*c)?;
                let q2 = ah.checked_div(*c)?;
                Some((q1.min(q2), q1.max(q2)))
            }
            RefIntExpr::DivConst(..) => None,
            RefIntExpr::RemConst(a, c) if *c != 0 => {
                let (al, ah) = self.eval_raw_interval(a)?;
                if al == ah {
                    let r = al.checked_rem(*c)?;
                    Some((r, r))
                } else {
                    let m = c.checked_abs()?.checked_sub(1)?;
                    let lo = if al >= 0 { 0 } else { -m };
                    let hi = if ah <= 0 { 0 } else { m };
                    Some((lo, hi))
                }
            }
            RefIntExpr::RemConst(..) => None,
            RefIntExpr::BitAndConst(a, mask) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                if al == ah {
                    let v = al & *mask;
                    Some((v, v))
                } else if *mask >= 0 {
                    Some((0, *mask))
                } else {
                    None
                }
            }
            RefIntExpr::AshrConst(..) | RefIntExpr::LshrConst(..) => self.eval_interval(expr, None),
            RefIntExpr::Min(a, b) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let (bl, bh) = self.eval_raw_interval(b)?;
                Some((al.min(bl), ah.min(bh)))
            }
            RefIntExpr::Max(a, b) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                let (bl, bh) = self.eval_raw_interval(b)?;
                Some((al.max(bl), ah.max(bh)))
            }
            RefIntExpr::Abs(a) => {
                let (al, ah) = self.eval_raw_interval(a)?;
                if al >= 0 {
                    Some((al, ah))
                } else if ah <= 0 {
                    Some((ah.checked_neg()?, al.checked_neg()?))
                } else {
                    Some((0, al.checked_neg()?.max(ah)))
                }
            }
        }
    }

    /// Returns `true` when every arithmetic operation inside `expr` is proven not to overflow or
    /// wrap its integer bit width in `self` (using `ctx_shape` when `expr` contains only literals).
    pub(crate) fn expr_proven_no_wrap_in(
        &self,
        expr: &RefIntExpr,
        ctx_shape: Option<(u16, bool)>,
    ) -> bool {
        match expr {
            RefIntExpr::Const(_) | RefIntExpr::Var(_) => true,
            RefIntExpr::BitAndConst(a, _)
            | RefIntExpr::AshrConst(a, _, _)
            | RefIntExpr::LshrConst(a, _, _) => self.expr_proven_no_wrap_in(a, ctx_shape),
            RefIntExpr::Min(a, b) | RefIntExpr::Max(a, b) => {
                self.expr_proven_no_wrap_in(a, ctx_shape)
                    && self.expr_proven_no_wrap_in(b, ctx_shape)
            }
            RefIntExpr::Add(a, b) | RefIntExpr::Sub(a, b) => {
                if !self.expr_proven_no_wrap_in(a, ctx_shape)
                    || !self.expr_proven_no_wrap_in(b, ctx_shape)
                {
                    return false;
                }
                let Some((lo, hi)) = self.eval_raw_interval(expr) else {
                    return false;
                };
                match self.expr_int_shape(expr).or(ctx_shape) {
                    Some((bits, signed)) => int_type_bounds(bits, signed)
                        .is_some_and(|(tlo, thi)| lo >= tlo && hi <= thi),
                    None => true,
                }
            }
            RefIntExpr::Neg(a)
            | RefIntExpr::Abs(a)
            | RefIntExpr::MulConst(a, _)
            | RefIntExpr::DivConst(a, _)
            | RefIntExpr::RemConst(a, _) => {
                if !self.expr_proven_no_wrap_in(a, ctx_shape) {
                    return false;
                }
                let eff_shape = self.expr_int_shape(expr).or(ctx_shape);
                if let RefIntExpr::DivConst(_, -1) | RefIntExpr::RemConst(_, -1) = expr
                    && let Some((bits, true)) = eff_shape
                    && let Some((tlo, _)) = int_type_bounds(bits, true)
                    && !self.eval_raw_interval(a).is_some_and(|(alo, _)| alo > tlo)
                {
                    return false;
                }
                let Some((lo, hi)) = self.eval_raw_interval(expr) else {
                    return false;
                };
                match eff_shape {
                    Some((bits, signed)) => int_type_bounds(bits, signed)
                        .is_some_and(|(tlo, thi)| lo >= tlo && hi <= thi),
                    None => true,
                }
            }
        }
    }

    /// Evaluates a conservative inclusive interval `[lo, hi]` for `expr`,
    /// respecting integer bit-width wrap and masked shift counts.
    pub(crate) fn eval_interval(
        &self,
        expr: &RefIntExpr,
        type_shape: Option<(u16, bool)>,
    ) -> Option<(i128, i128)> {
        let eff_shape = type_shape.or_else(|| self.expr_int_shape(expr));
        let raw = match expr {
            RefIntExpr::Const(c) => (*c, *c),
            RefIntExpr::Var(v) => *self.intervals.get(v)?,
            RefIntExpr::Add(a, b) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let (bl, bh) = self.eval_interval(b, eff_shape)?;
                (al.checked_add(bl)?, ah.checked_add(bh)?)
            }
            RefIntExpr::Sub(a, b) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let (bl, bh) = self.eval_interval(b, eff_shape)?;
                (al.checked_sub(bh)?, ah.checked_sub(bl)?)
            }
            RefIntExpr::Neg(a) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                (ah.checked_neg()?, al.checked_neg()?)
            }
            RefIntExpr::MulConst(a, c) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let p1 = al.checked_mul(*c)?;
                let p2 = ah.checked_mul(*c)?;
                (p1.min(p2), p1.max(p2))
            }
            RefIntExpr::DivConst(a, c) if *c != 0 => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let q1 = al.checked_div(*c)?;
                let q2 = ah.checked_div(*c)?;
                (q1.min(q2), q1.max(q2))
            }
            RefIntExpr::DivConst(..) => return None,
            RefIntExpr::RemConst(a, c) if *c != 0 => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                if al == ah {
                    let r = al.checked_rem(*c)?;
                    (r, r)
                } else {
                    let m = c.checked_abs()?.checked_sub(1)?;
                    let lo = if al >= 0 { 0 } else { -m };
                    let hi = if ah <= 0 { 0 } else { m };
                    (lo, hi)
                }
            }
            RefIntExpr::RemConst(..) => return None,
            RefIntExpr::BitAndConst(a, mask) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                if al == ah {
                    let v = al & *mask;
                    (v, v)
                } else if *mask >= 0 {
                    (0, *mask)
                } else {
                    return None;
                }
            }
            RefIntExpr::AshrConst(a, s, sh) => {
                let (bits, signed) = (*sh).or(eff_shape)?;
                if bits == 0 || bits > 128 {
                    return None;
                }
                let k = *s & ((bits as u32) - 1);
                let (al, ah) = self.eval_interval(a, Some((bits, signed)))?;
                if signed {
                    (al >> k, ah >> k)
                } else {
                    let mask = bit_mask(bits);
                    let ulo = ((al as u128) & mask) >> k;
                    let uhi = ((ah as u128) & mask) >> k;
                    (i128::try_from(ulo).ok()?, i128::try_from(uhi).ok()?)
                }
            }
            RefIntExpr::LshrConst(a, s, sh) => {
                let (bits, signed) = (*sh).or(eff_shape)?;
                if bits == 0 || bits > 128 {
                    return None;
                }
                let k = *s & ((bits as u32) - 1);
                let (al, ah) = self.eval_interval(a, Some((bits, signed)))?;
                if k == 0 {
                    (al, ah)
                } else if al >= 0 {
                    (al >> k, ah >> k)
                } else if ah < 0 {
                    // Negative signed values map monotonically to high unsigned values.
                    let mask = bit_mask(bits);
                    let ulo = ((al as u128) & mask) >> k;
                    let uhi = ((ah as u128) & mask) >> k;
                    (i128::try_from(ulo).ok()?, i128::try_from(uhi).ok()?)
                } else {
                    let max_shifted = bit_mask(bits) >> k;
                    (0, i128::try_from(max_shifted).ok()?)
                }
            }
            RefIntExpr::Min(a, b) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let (bl, bh) = self.eval_interval(b, eff_shape)?;
                (al.min(bl), ah.min(bh))
            }
            RefIntExpr::Max(a, b) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                let (bl, bh) = self.eval_interval(b, eff_shape)?;
                (al.max(bl), ah.max(bh))
            }
            RefIntExpr::Abs(a) => {
                let (al, ah) = self.eval_interval(a, eff_shape)?;
                if al >= 0 {
                    (al, ah)
                } else if ah <= 0 {
                    (ah.checked_neg()?, al.checked_neg()?)
                } else {
                    (0, al.checked_neg()?.max(ah))
                }
            }
        };
        // If a fixed bit-width shape is specified and exact bounds exceed it, wrap exact singletons
        // or fall back to full width (preserving two's-complement wrap soundness!).
        if let Some((bits, signed)) = eff_shape {
            let (tlo, thi) = int_type_bounds(bits, signed)?;
            if raw.0 < tlo || raw.1 > thi {
                if raw.0 == raw.1 && bits <= 64 {
                    let wrapped = wrap_int_i128(raw.0, bits, signed);
                    return Some((wrapped, wrapped));
                }
                return Some((tlo, thi));
            }
        }
        Some(raw)
    }

    /// Queries whether `u - v <= bound` is provable from zone diffs or intervals.
    pub(crate) fn proves_diff_le(&self, u: VarKey, v: VarKey, bound: i128) -> bool {
        if self.unreachable {
            return true;
        }
        if u == v {
            return 0 <= bound;
        }
        if self.diffs.get(&(u, v)).is_some_and(|&c| c <= bound) {
            return true;
        }
        if let Some(&(k, offset)) = self.scaled_upper.get(&(u, v))
            && k >= 2
            && self.intervals.get(&v).is_some_and(|&(vlo, _)| vlo >= 0)
            && offset <= bound
        {
            return true;
        }
        if let (Some(&(_, uhi)), Some(&(vlo, _))) = (self.intervals.get(&u), self.intervals.get(&v))
            && let Some(diff) = uhi.checked_sub(vlo)
            && diff <= bound
        {
            return true;
        }
        false
    }

    pub(crate) fn proves_pred(&self, pred: &RefPred) -> bool {
        if self.unreachable {
            return true;
        }
        match pred {
            RefPred::True => true,
            RefPred::False => false,
            RefPred::And(items) => items.iter().all(|p| self.proves_pred(p)),
            RefPred::Or(items) => {
                if items.iter().any(|p| self.proves_pred(p)) {
                    return true;
                }
                // Check tautology `p || !p` via refutation: assume negation of all branches.
                let mut refuted = self.clone();
                for item in items {
                    refuted.assume_pred(&item.negate());
                    if refuted.unreachable {
                        return true;
                    }
                }
                false
            }
            RefPred::Not(inner) => match inner.as_ref() {
                RefPred::FloatIsNan(var) => self.floats.get(var).is_some_and(|f| f.non_nan),
                RefPred::BoolVar(var) => self.bools.get(var) == Some(&false),
                RefPred::IntCmp { op, lhs, rhs } => self.proves_int_cmp(op.negate(), lhs, rhs),
                RefPred::And(items) => self.proves_pred(&RefPred::or_all(
                    items.iter().map(RefPred::negate).collect(),
                )),
                RefPred::Or(items) => self.proves_pred(&RefPred::and_all(
                    items.iter().map(RefPred::negate).collect(),
                )),
                RefPred::Not(double) => self.proves_pred(double),
                _ => false,
            },
            RefPred::IntCmp { op, lhs, rhs } => self.proves_int_cmp(*op, lhs, rhs),
            RefPred::FloatCmp { op, var, value } => self
                .floats
                .get(var)
                .is_some_and(|f| f.proves_cmp(*op, *value)),
            RefPred::FloatIsFinite(var) => self.floats.get(var).is_some_and(|f| f.finite),
            RefPred::FloatIsNan(var) => self.floats.get(var).is_some_and(|f| f.is_nan),
            RefPred::BoolVar(var) => self.bools.get(var) == Some(&true),
        }
    }

    fn proves_int_cmp(&self, op: CmpOp, lhs: &RefIntExpr, rhs: &RefIntExpr) -> bool {
        let cmp_shape = self
            .expr_int_shape(lhs)
            .or_else(|| self.expr_int_shape(rhs));
        let no_wrap = self.expr_proven_no_wrap_in(lhs, cmp_shape)
            && self.expr_proven_no_wrap_in(rhs, cmp_shape);

        // 1. Check congruence / bitmask facts (`v % k == r` or `(v & mask) == r`).
        if no_wrap
            && op == CmpOp::Eq
            && (self.proves_mod_or_mask(lhs, rhs) || self.proves_mod_or_mask(rhs, lhs))
        {
            return true;
        }

        // 2. Linear form `c + sum(a_i * v_i) <op> 0` (only when operands cannot wrap).
        if no_wrap && let Some((c, terms)) = linear_diff(lhs, rhs) {
            if terms.is_empty() {
                return eval_cmp_i128(op, c, 0);
            }
            // Two-variable difference `u - v + c <op> 0`.
            if terms.len() == 2
                && let Some(nc) = c.checked_neg()
            {
                let mut iter = terms.iter();
                let (&v1, &a1) = iter.next().unwrap();
                let (&v2, &a2) = iter.next().unwrap();
                if a1 == 1 && a2 == -1 && self.proves_diff_cmp(v1, v2, op, nc) {
                    return true;
                }
                if a1 == -1 && a2 == 1 && self.proves_diff_cmp(v2, v1, op, nc) {
                    return true;
                }
            }
            // Single variable `v + c <op> 0` (also checks `excluded` and `mods`).
            if terms.len() == 1 {
                let (&v, &a) = terms.iter().next().unwrap();
                if a == 1
                    && op == CmpOp::Ne
                    && let Some(nc) = c.checked_neg()
                    && self.proves_var_ne_const(v, nc)
                {
                    return true;
                }
                if a == -1 && op == CmpOp::Ne && self.proves_var_ne_const(v, c) {
                    return true;
                }
            }
            // Linear interval evaluation of `c + sum(a_i * v_i)` against 0.
            if let Some((lo, hi)) = self.eval_linear_interval(c, &terms) {
                if eval_interval_cmp(op, lo, hi, 0, 0) {
                    return true;
                }
            }
        }

        // 3. Direct bit-width-aware interval evaluation of `lhs` and `rhs`.
        if let (Some((ll, lh)), Some((rl, rh))) = (
            self.eval_interval(lhs, cmp_shape),
            self.eval_interval(rhs, cmp_shape),
        ) && eval_interval_cmp(op, ll, lh, rl, rh)
        {
            return true;
        }

        // 4. Refutation check via single-step `assume_pred(negated)` on a clone (catches indirect
        //    combinations like `0 <= i && i <= n/2 - 1 => n - 1 - i < n`).
        if no_wrap {
            let mut refuted = self.clone();
            refuted.assume_int_cmp(op.negate(), lhs, rhs);
            return refuted.unreachable;
        }
        false
    }

    fn proves_diff_cmp(&self, u: VarKey, v: VarKey, op: CmpOp, k: i128) -> bool {
        // `u - v <op> k`
        match op {
            CmpOp::Le => self.proves_diff_le(u, v, k),
            CmpOp::Lt => k
                .checked_sub(1)
                .is_some_and(|b| self.proves_diff_le(u, v, b)),
            CmpOp::Ge => k
                .checked_neg()
                .is_some_and(|b| self.proves_diff_le(v, u, b)),
            CmpOp::Gt => k
                .checked_neg()
                .and_then(|b| b.checked_sub(1))
                .is_some_and(|b| self.proves_diff_le(v, u, b)),
            CmpOp::Eq => {
                self.proves_diff_le(u, v, k)
                    && k.checked_neg()
                        .is_some_and(|b| self.proves_diff_le(v, u, b))
            }
            CmpOp::Ne => {
                k.checked_sub(1)
                    .is_some_and(|b| self.proves_diff_le(u, v, b))
                    || k.checked_neg()
                        .and_then(|b| b.checked_sub(1))
                        .is_some_and(|b| self.proves_diff_le(v, u, b))
            }
        }
    }

    fn proves_var_ne_const(&self, var: VarKey, k: i128) -> bool {
        if self.excluded.get(&var).is_some_and(|set| set.contains(&k)) {
            return true;
        }
        if let Some(&(lo, hi)) = self.intervals.get(&var)
            && (k < lo || k > hi)
        {
            return true;
        }
        if let Some(mods) = self.mods.get(&var) {
            for &(m, r) in mods {
                if k.rem_euclid(m) != r {
                    return true;
                }
            }
        }
        false
    }

    fn proves_mod_or_mask(&self, lhs: &RefIntExpr, rhs: &RefIntExpr) -> bool {
        let Some(r) = rhs.eval_const() else {
            return false;
        };
        match lhs {
            RefIntExpr::RemConst(inner, k) if *k > 0 => {
                // Truncated remainder `v % k` is strictly within `(-k, k)`.
                if r >= *k || k.checked_neg().is_some_and(|nk| r <= nk) {
                    return false;
                }
                if let RefIntExpr::Var(v) = inner.as_ref() {
                    let sign_ok = if r == 0 {
                        true
                    } else if r > 0 {
                        self.intervals.get(v).is_some_and(|&(lo, _)| lo >= 0)
                    } else {
                        self.intervals.get(v).is_some_and(|&(_, hi)| hi <= 0)
                    };
                    if !sign_ok {
                        return false;
                    }
                    let target = r.rem_euclid(*k);
                    if let Some(mods) = self.mods.get(v) {
                        for &(m, mr) in mods {
                            if m % *k == 0 && mr % *k == target {
                                return true;
                            }
                        }
                    }
                }
                false
            }
            RefIntExpr::BitAndConst(inner, mask) if *mask >= 0 => {
                if r < 0 || r > *mask {
                    return false;
                }
                if let Some(k) = mask.checked_add(1)
                    && k > 0
                    && (k & (k - 1)) == 0
                    && r < k
                    && let RefIntExpr::Var(v) = inner.as_ref()
                    && let Some(mods) = self.mods.get(v)
                {
                    for &(m, mr) in mods {
                        if m % k == 0 && mr % k == r {
                            return true;
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn eval_linear_interval(
        &self,
        c: i128,
        terms: &BTreeMap<VarKey, i128>,
    ) -> Option<(i128, i128)> {
        let mut lo = c;
        let mut hi = c;
        let mut rem = terms.clone();

        // Pass 1: cancel exact equalities `u == v` (`diffs[(u, v)] <= 0 && diffs[(v, u)] <= 0`)
        // with opposite signs so `n - 1 - i < xs.length` cancels `n - xs.length` cleanly.
        let vars: Vec<VarKey> = rem.keys().copied().collect();
        for &u in &vars {
            let au = rem.get(&u).copied().unwrap_or(0);
            if au <= 0 {
                continue;
            }
            for &v in &vars {
                if u == v {
                    continue;
                }
                let av = rem.get(&v).copied().unwrap_or(0);
                if av >= 0 {
                    continue;
                }
                if self.proves_diff_le(u, v, 0) && self.proves_diff_le(v, u, 0) {
                    let cur_au = rem.get(&u).copied().unwrap_or(0);
                    let cur_av = rem.get(&v).copied().unwrap_or(0);
                    let m = cur_au.min(-cur_av);
                    if m > 0 {
                        *rem.get_mut(&u).unwrap() -= m;
                        *rem.get_mut(&v).unwrap() += m;
                    }
                }
            }
        }

        // Pass 2: peel bounded opposite-sign pairs `(u, v)` using zone bounds `d_lo <= u - v <= d_hi`.
        for &u in &vars {
            let au = rem.get(&u).copied().unwrap_or(0);
            if au <= 0 {
                continue;
            }
            for &v in &vars {
                if u == v {
                    continue;
                }
                let av = rem.get(&v).copied().unwrap_or(0);
                if av >= 0 {
                    continue;
                }
                let d_hi_zone = self.diffs.get(&(u, v)).copied().or_else(|| {
                    self.scaled_upper.get(&(u, v)).and_then(|&(k, off)| {
                        (k >= 2 && self.intervals.get(&v).is_some_and(|&(vlo, _)| vlo >= 0))
                            .then_some(off)
                    })
                });
                let d_lo_zone = self.diffs.get(&(v, u)).and_then(|c| c.checked_neg());
                if d_hi_zone.is_none() && d_lo_zone.is_none() {
                    continue;
                }
                let fallback = self.intervals.get(&u).zip(self.intervals.get(&v)).and_then(
                    |(&(ulo, uhi), &(vlo, vhi))| {
                        Some((ulo.checked_sub(vhi)?, uhi.checked_sub(vlo)?))
                    },
                );
                let d_lo = match (d_lo_zone, fallback) {
                    (Some(z), Some((f, _))) => z.max(f),
                    (Some(z), None) => z,
                    (None, Some((f, _))) => f,
                    (None, None) => continue,
                };
                let d_hi = match (d_hi_zone, fallback) {
                    (Some(z), Some((_, f))) => z.min(f),
                    (Some(z), None) => z,
                    (None, Some((_, f))) => f,
                    (None, None) => continue,
                };
                let cur_au = rem.get(&u).copied().unwrap_or(0);
                let cur_av = rem.get(&v).copied().unwrap_or(0);
                let m = cur_au.min(-cur_av);
                if m > 0 {
                    lo = lo.checked_add(m.checked_mul(d_lo)?)?;
                    hi = hi.checked_add(m.checked_mul(d_hi)?)?;
                    *rem.get_mut(&u).unwrap() -= m;
                    *rem.get_mut(&v).unwrap() += m;
                }
            }
        }

        for (&v, &a) in &rem {
            if a == 0 {
                continue;
            }
            let &(vlo, vhi) = self.intervals.get(&v)?;
            let p1 = a.checked_mul(vlo)?;
            let p2 = a.checked_mul(vhi)?;
            lo = lo.checked_add(p1.min(p2))?;
            hi = hi.checked_add(p1.max(p2))?;
        }
        Some((lo, hi))
    }

    /// Queries whether `var != 0` is proven.
    pub(crate) fn proves_non_zero(&self, var: VarKey) -> bool {
        self.proves_var_ne_const(var, 0)
    }

    /// Queries whether `var != -1` is proven.
    pub(crate) fn proves_not_minus_one(&self, var: VarKey) -> bool {
        self.proves_var_ne_const(var, -1)
    }
}

/// Computes an `IntNiche` from a refined `@newtype`'s base integer type and predicate (Phase 4).
/// Prefers non-zero sentinel ranges so sibling `Drop` partial-move zeroing cannot forge `None`.
pub(crate) fn compute_int_niche(bits: u16, signed: bool, pred: &RefPred) -> Option<IntNiche> {
    if !matches!(bits, 8 | 16 | 32 | 64) {
        return None;
    }
    let (min, max) = int_type_bounds(bits, signed)?;
    let mut env = FactEnv::default();
    env.declare_var(VarKey::SelfVal, &Type::Integer(bits, signed));
    env.assume_pred(pred);
    if env.unreachable {
        return None;
    }
    let (lo, hi) = env
        .intervals
        .get(&VarKey::SelfVal)
        .copied()
        .unwrap_or((min, max));

    // Candidate 1: upper invalid range `[hi + 1, max]` not containing 0.
    if hi < max {
        let start = hi + 1;
        let count = (max - start + 1).min(255) as u64;
        if start > 0 || start + (count as i128) <= 0 {
            return Some(IntNiche {
                bits,
                signed,
                sentinel_start: start,
                sentinel_count: count,
                uses_zero: false,
            });
        }
        // If `0` is inside `[hi + 1, max]`, try positive subrange `[1, max]` first.
        if max >= 1 && start <= 0 {
            let pos_count = (max).min(255) as u64;
            return Some(IntNiche {
                bits,
                signed,
                sentinel_start: 1,
                sentinel_count: pos_count,
                uses_zero: false,
            });
        }
    }

    // Candidate 2: lower invalid range `[min, lo - 1]` avoiding 0.
    if lo > min {
        // Prefer negative range `[max(min, lo - 255), min(-1, lo - 1)]` when `lo > min`.
        let neg_hi = (lo - 1).min(-1);
        if min <= neg_hi {
            let count = (neg_hi - min + 1).min(255) as u64;
            let start = neg_hi - (count as i128) + 1;
            return Some(IntNiche {
                bits,
                signed,
                sentinel_start: start,
                sentinel_count: count,
                uses_zero: false,
            });
        }
    }

    // Candidate 3: non-zero excluded point (e.g. `v != -1`).
    if let Some(excl) = env.excluded.get(&VarKey::SelfVal) {
        if let Some(&val) = excl.iter().find(|&&v| v != 0 && v >= min && v <= max) {
            return Some(IntNiche {
                bits,
                signed,
                sentinel_start: val,
                sentinel_count: 1,
                uses_zero: false,
            });
        }
    }

    // Candidate 4: zero sentinel (e.g. `NonZeroI32` `v != 0` or `ubyte` `v >= 1`).
    if env.proves_non_zero(VarKey::SelfVal) && min <= 0 && max >= 0 {
        return Some(IntNiche {
            bits,
            signed,
            sentinel_start: 0,
            sentinel_count: 1,
            uses_zero: true,
        });
    }

    None
}

/// Extracts `StaticEntryFacts` for a function from its refined parameter shapes, `@newtype`
/// parameters/elements, and `@refines` clauses.
pub(crate) fn extract_static_entry_facts(
    param_types: &[Type],
    param_shapes: &[RefinementShape],
    refines: &[(RefPred, Span)],
    records: &[crate::check::CheckedRecord],
) -> StaticEntryFacts {
    let mut facts = StaticEntryFacts::default();
    let mut env = FactEnv::default();

    let resolve_nt_spec = |ty: &Type| -> Option<&RefinedSpec> {
        if let Type::Record(rid, _) = peel_ref(ty)
            && let Some(rec) = records.get(*rid)
            && let Some(nt) = &rec.newtype
        {
            return nt.refinement.as_ref();
        }
        None
    };

    for (idx, ty) in param_types.iter().enumerate() {
        let base_ty = peel_ref(ty);
        // Unwrap `@newtype` to its underlying scalar/length-bearing type for fact extraction.
        let eff_ty = if let Type::Record(rid, _) = base_ty
            && let Some(rec) = records.get(*rid)
            && rec.newtype.is_some()
            && let Some((_, inner)) = rec.fields.first()
        {
            inner
        } else {
            base_ty
        };
        env.declare_var(VarKey::Param(idx), eff_ty);
        if let Some(nt_spec) = resolve_nt_spec(ty) {
            let inst = nt_spec.pred.substitute_self(
                RefIntExpr::Var(VarKey::Param(idx)),
                Some(VarKey::ParamLen(idx)),
            );
            env.assume_pred(&inst);
        }
        // Check array/vec/fixed-array element `@newtype` refinement.
        let coll_elem = match base_ty {
            Type::Array(e) | Type::ArrayView(e) | Type::Vec(e) | Type::FixedArray(e, _) => {
                Some(e.as_ref())
            }
            _ => None,
        };
        if let Some(elem_ty) = coll_elem
            && let Some(nt_spec) = resolve_nt_spec(elem_ty)
        {
            record_elem_spec(idx, nt_spec, &mut facts);
        }
        if let Some(shape) = param_shapes.get(idx) {
            if let Some(leaf) = shape.leaf() {
                let inst = leaf.pred.substitute_self(
                    RefIntExpr::Var(VarKey::Param(idx)),
                    Some(VarKey::ParamLen(idx)),
                );
                env.assume_pred(&inst);
            }
            if let Some(elem_spec) = shape.elem_leaf() {
                record_elem_spec(idx, elem_spec, &mut facts);
            }
        }
    }
    for (pred, _) in refines {
        env.assume_pred(pred);
    }
    if env.unreachable {
        return facts;
    }

    // 1. Scalar parameter intervals & non-zero / not-minus-one facts.
    for (idx, ty) in param_types.iter().enumerate() {
        let base_ty = peel_ref(ty);
        let eff_ty = if let Type::Record(rid, _) = base_ty
            && let Some(rec) = records.get(*rid)
            && rec.newtype.is_some()
            && let Some((_, inner)) = rec.fields.first()
        {
            inner
        } else {
            base_ty
        };
        if let Some((bits, signed)) = type_int_shape(eff_ty) {
            if bits <= 64
                && let Some(int) = Int::new(bits, signed)
            {
                let full = int.full();
                if let Some(&(lo, hi)) = env.intervals.get(&VarKey::Param(idx))
                    && (lo > full.low || hi < full.high)
                {
                    facts.intervals.insert(idx, Interval::new(lo, hi));
                }
            }
            if env.proves_non_zero(VarKey::Param(idx)) {
                facts.non_zero.insert(idx);
            }
            if signed && env.proves_not_minus_one(VarKey::Param(idx)) {
                facts.not_minus_one.insert(idx);
            }
        } else if matches!(eff_ty, Type::Rational(_) | Type::Decimal(_))
            && env
                .floats
                .get(&VarKey::Param(idx))
                .is_some_and(|f| f.non_zero)
        {
            facts.non_zero.insert(idx);
        }
    }

    // 2. Collection lengths, in-bounds pairs, upper bounds, equal lengths, and windows.
    let collections: Vec<usize> = param_types
        .iter()
        .enumerate()
        .filter_map(|(idx, ty)| is_length_bearing_type(peel_ref(ty)).then_some(idx))
        .collect();
    let i64_params: Vec<usize> = param_types
        .iter()
        .enumerate()
        .filter_map(|(idx, ty)| matches!(peel_ref(ty), Type::Integer(64, true)).then_some(idx))
        .collect();

    for &c in &collections {
        if let Some(&(lo, _)) = env.intervals.get(&VarKey::ParamLen(c))
            && lo >= 1
        {
            facts.min_lengths.insert(c, lo as u64);
        }
        for &c2 in &collections {
            if c < c2
                && env.proves_diff_le(VarKey::ParamLen(c), VarKey::ParamLen(c2), 0)
                && env.proves_diff_le(VarKey::ParamLen(c2), VarKey::ParamLen(c), 0)
            {
                facts.eq_lengths.insert((c, c2));
            }
        }
        for &p in &i64_params {
            let non_neg = env
                .intervals
                .get(&VarKey::Param(p))
                .is_some_and(|&(lo, _)| lo >= 0);
            if non_neg
                && let Some(&slack_neg) = env.diffs.get(&(VarKey::Param(p), VarKey::ParamLen(c)))
                && slack_neg <= -1
            {
                let slack = (-slack_neg) as u64;
                facts.in_bounds.insert((p, c));
                if slack > 1 {
                    facts.windows.push((p, c, slack));
                }
            }
            if env.proves_diff_le(VarKey::Param(p), VarKey::ParamLen(c), 0) {
                facts.upper_bounds.insert((p, c));
            }
        }
    }

    facts
}

fn record_elem_spec(idx: usize, elem_spec: &RefinedSpec, facts: &mut StaticEntryFacts) {
    let mut elem_env = FactEnv::default();
    elem_env.declare_var(VarKey::SelfVal, &elem_spec.base_ty);
    elem_env.assume_pred(&elem_spec.pred);
    if let Some((bits, signed)) = type_int_shape(&elem_spec.base_ty) {
        if bits <= 64
            && let Some(&(lo, hi)) = elem_env.intervals.get(&VarKey::SelfVal)
            && let Some(int) = Int::new(bits, signed)
        {
            let full = int.full();
            if lo > full.low || hi < full.high {
                facts.elem_intervals.insert(idx, Interval::new(lo, hi));
            }
        }
        if elem_env.proves_non_zero(VarKey::SelfVal) {
            facts.elem_non_zero.insert(idx);
        }
    } else if matches!(
        peel_ref(&elem_spec.base_ty),
        Type::Rational(_) | Type::Decimal(_)
    ) && elem_env
        .floats
        .get(&VarKey::SelfVal)
        .is_some_and(|f| f.non_zero)
    {
        facts.elem_non_zero.insert(idx);
    }
}

/// Resolves a variable name (or `name.length`) to a `VarKey` during predicate parsing.
pub(crate) struct PredLookup<'a> {
    pub self_binder: Option<(&'a str, &'a Type)>,
    pub params: &'a [(String, Type)],
    pub result_binder: Option<(&'a str, &'a Type)>,
    pub const_ints: &'a BTreeMap<String, i128>,
    pub const_floats: &'a BTreeMap<String, f64>,
    /// `const` generic type parameter names `(name_without_hash, const_param_index)`.
    pub const_params: &'a [(String, usize)],
    /// Optional local variable lookup `(name -> (local_id, Type))` for expression-level checking.
    pub locals: Option<&'a BTreeMap<String, (usize, Type)>>,
}

impl PredLookup<'_> {
    fn resolve_var(&self, name: &str) -> Option<(VarKey, Type)> {
        if let Some((binder, ty)) = self.result_binder
            && binder == name
        {
            return Some((VarKey::ResultVal, ty.clone()));
        }
        if let Some((binder, ty)) = self.self_binder
            && binder == name
        {
            return Some((VarKey::SelfVal, ty.clone()));
        }
        if let Some(locals) = self.locals
            && let Some((id, ty)) = locals.get(name)
        {
            return Some((VarKey::Local(*id), ty.clone()));
        }
        for (idx, (pname, ty)) in self.params.iter().enumerate() {
            if pname == name {
                return Some((VarKey::Param(idx), ty.clone()));
            }
        }
        for (cname, cidx) in self.const_params {
            if cname == name {
                return Some((VarKey::ConstParam(*cidx), Type::I64));
            }
        }
        None
    }

    fn resolve_len_var(&self, name: &str) -> Option<VarKey> {
        let (key, ty) = self.resolve_var(name)?;
        if !is_length_bearing_type(peel_ref(&ty)) {
            return None;
        }
        match key {
            VarKey::SelfVal => Some(SELF_LEN_KEY),
            VarKey::Local(id) => Some(VarKey::Len(id)),
            VarKey::Param(idx) => Some(VarKey::ParamLen(idx)),
            VarKey::ResultVal => Some(VarKey::ResultLen),
            _ => None,
        }
    }
}

/// Parses an AST predicate expression into the decidable `RefPred` fragment (A60 §4).
/// Rejects unsupported expressions with `E1033` `refinement_predicate_unsupported`
/// and depth overflow with `E1017` `refinement_solver_limit`.
pub(crate) fn parse_ast_pred(
    expr: &Expr,
    lookup: &PredLookup<'_>,
    depth: usize,
) -> Result<RefPred, Diagnostic> {
    if depth > MAX_PREDICATE_DEPTH {
        return Err(Diagnostic::of(
            DiagnosticKind::RefinementSolverLimit,
            format!("refinement predicate exceeds maximum nesting depth of {MAX_PREDICATE_DEPTH}"),
            expr.span,
        ));
    }
    match &expr.kind {
        ExprKind::Bool(true) => Ok(RefPred::True),
        ExprKind::Bool(false) => Ok(RefPred::False),
        ExprKind::Name(ident) => {
            if let Some((key, ty)) = lookup.resolve_var(&ident.text)
                && matches!(peel_ref(&ty), Type::Bool)
            {
                return Ok(RefPred::BoolVar(key));
            }
            Err(unsupported_pred(expr.span))
        }
        ExprKind::Unary(UnaryOp::Not, inner) => {
            let p = parse_ast_pred(inner, lookup, depth + 1)?;
            Ok(RefPred::Not(Box::new(p)))
        }
        ExprKind::Binary(BinaryOp::And, lhs, rhs) => {
            let l = parse_ast_pred(lhs, lookup, depth + 1)?;
            let r = parse_ast_pred(rhs, lookup, depth + 1)?;
            Ok(RefPred::and_all(vec![l, r]))
        }
        ExprKind::Binary(BinaryOp::Or, lhs, rhs) => {
            let l = parse_ast_pred(lhs, lookup, depth + 1)?;
            let r = parse_ast_pred(rhs, lookup, depth + 1)?;
            Ok(RefPred::or_all(vec![l, r]))
        }
        ExprKind::Binary(op, lhs, rhs) if CmpOp::from_binary(*op).is_some() => {
            let cmp = CmpOp::from_binary(*op).unwrap();
            // Check float comparison first if either side is a float variable or float literal.
            if let Some(pred) = try_parse_float_cmp(cmp, lhs, rhs, lookup) {
                return Ok(pred);
            }
            // Fixed-point scale inference when comparing a `fixW<S>` variable with a literal.
            let fixed_ctx =
                infer_fixed_point_ctx(lhs, lookup).or_else(|| infer_fixed_point_ctx(rhs, lookup));
            let int_ctx_shape = fixed_ctx
                .map(|(bits, _)| (bits, true))
                .or_else(|| infer_ast_int_shape(lhs, lookup))
                .or_else(|| infer_ast_int_shape(rhs, lookup));
            let l = fold_const_expr_in_shape(
                parse_ast_int_expr(lhs, lookup, fixed_ctx, depth + 1)?,
                int_ctx_shape,
            );
            let r = fold_const_expr_in_shape(
                parse_ast_int_expr(rhs, lookup, fixed_ctx, depth + 1)?,
                int_ctx_shape,
            );
            Ok(RefPred::IntCmp {
                op: cmp,
                lhs: l,
                rhs: r,
            })
        }
        ExprKind::Call(callee, args) if args.len() == 1 => {
            let fn_name = qualified_expr_name(callee);
            if matches!(
                fn_name.as_deref(),
                Some("Math.is_finite" | "std::Math.is_finite")
            ) && let Some((key, ty)) = resolve_var_expr(&args[0], lookup)
                && matches!(peel_ref(&ty), Type::Binary(_))
            {
                return Ok(RefPred::FloatIsFinite(key));
            }
            if matches!(fn_name.as_deref(), Some("Math.is_nan" | "std::Math.is_nan"))
                && let Some((key, ty)) = resolve_var_expr(&args[0], lookup)
                && matches!(peel_ref(&ty), Type::Binary(_))
            {
                return Ok(RefPred::FloatIsNan(key));
            }
            Err(unsupported_pred(expr.span))
        }
        _ => Err(unsupported_pred(expr.span)),
    }
}

fn unsupported_pred(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::RefinementPredicateUnsupported,
        "this expression is outside the decidable pure refinement fragment",
        span,
    )
    .with_help("use comparisons, linear integer/fixed-point arithmetic, '.length', or 'Math.is_finite'/'Math.is_nan'; for general pure checks use '@requires'/'@ensures'")
}

fn infer_fixed_point_ctx(expr: &Expr, lookup: &PredLookup<'_>) -> Option<(u16, u64)> {
    let (_, ty) = resolve_var_expr(expr, lookup)?;
    match peel_ref(&ty) {
        Type::FixedPoint(bits, scale) => {
            let s = crate::check::const_type_expr_concrete_i64(scale)?;
            (s >= 0).then_some((*bits, s as u64))
        }
        _ => None,
    }
}

fn resolve_var_expr(expr: &Expr, lookup: &PredLookup<'_>) -> Option<(VarKey, Type)> {
    match &expr.kind {
        ExprKind::Name(ident) => lookup.resolve_var(&ident.text),
        ExprKind::Dereference(inner, _) => resolve_var_expr(inner, lookup),
        _ => None,
    }
}

fn try_parse_float_cmp(
    op: CmpOp,
    lhs: &Expr,
    rhs: &Expr,
    lookup: &PredLookup<'_>,
) -> Option<RefPred> {
    let is_float_like = |ty: &Type| {
        matches!(
            peel_ref(ty),
            Type::Binary(_) | Type::Decimal(_) | Type::Rational(_)
        )
    };
    if let Some((var, ty)) = resolve_var_expr(lhs, lookup)
        && is_float_like(&ty)
        && let Some(val) = parse_const_float_for_type(rhs, peel_ref(&ty), lookup)
    {
        return Some(RefPred::FloatCmp {
            op,
            var,
            value: val,
        });
    }
    if let Some((var, ty)) = resolve_var_expr(rhs, lookup)
        && is_float_like(&ty)
        && let Some(val) = parse_const_float_for_type(lhs, peel_ref(&ty), lookup)
    {
        return Some(RefPred::FloatCmp {
            op: op.flip(),
            var,
            value: val,
        });
    }
    None
}

fn is_exact_zero_float_text(text: &str) -> bool {
    let clean = text.replace('_', "");
    let mantissa = clean.split(['e', 'E']).next().unwrap_or("");
    let digits = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
    let mut saw_digit = false;
    for ch in digits.chars() {
        match ch {
            '0' => saw_digit = true,
            '.' => {}
            _ => return false,
        }
    }
    saw_digit
}

fn f16_bits_to_f64(bits: u16) -> Option<f64> {
    let sign = if (bits & 0x8000) != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1F) as i32;
    let frac = (bits & 0x03FF) as u32;
    if exp == 0x1F {
        return if frac == 0 {
            Some(sign * f64::INFINITY)
        } else {
            None
        };
    }
    if exp == 0 {
        if frac == 0 {
            return Some(if sign < 0.0 { -0.0 } else { 0.0 });
        }
        return Some(sign * f64::from(frac) * 2.0_f64.powi(-24));
    }
    Some(sign * f64::from(1024 + frac) * 2.0_f64.powi(exp - 25))
}

fn decimal_bits_is_zero(raw: u128, bits: u16) -> bool {
    let (_, _, _, coeff_bits) = crate::numeric::decimal_format(bits);
    let combination = (raw >> (bits - 3)) & 3;
    if combination == 3 {
        return false;
    }
    let coeff = raw & ((1u128 << coeff_bits) - 1);
    coeff == 0
}

fn parse_float_text_for_type(text: &str, ty: &Type) -> Option<f64> {
    let clean = text.replace('_', "");
    match ty {
        Type::Binary(16 | 32 | 64) => {
            let encoded = crate::numeric::float_literal(&clean, ty, Span::default()).ok()?;
            decode_typed_float(&encoded, ty)
        }
        Type::Binary(128) | Type::Decimal(_) | Type::Rational(_) => {
            // `f64` cannot represent arbitrary `f128` / `d32` / `d64` / `d128` / `r64` / `r128`
            // values without collapsing distinct bounds; model only exact `0.0` soundly.
            is_exact_zero_float_text(&clean).then_some(0.0)
        }
        _ => None,
    }
}

fn parse_const_float_for_type(expr: &Expr, ty: &Type, lookup: &PredLookup<'_>) -> Option<f64> {
    match &expr.kind {
        ExprKind::Float(text, _) => parse_float_text_for_type(text, ty),
        ExprKind::Integer(v, _) => match ty {
            Type::Binary(16 | 32 | 64) => {
                crate::numeric::ensure_exact_integer_in_float(*v, false, ty, Span::default())
                    .ok()?;
                parse_float_text_for_type(&v.to_string(), ty)
            }
            Type::Binary(128) | Type::Decimal(_) | Type::Rational(_) => (*v == 0).then_some(0.0),
            _ => None,
        },
        ExprKind::Unary(UnaryOp::Negate, inner) => {
            parse_const_float_for_type(inner, ty, lookup).map(|v| -v)
        }
        ExprKind::Unary(UnaryOp::Plus, inner) => parse_const_float_for_type(inner, ty, lookup),
        ExprKind::Name(ident) => match ty {
            Type::Binary(64) => lookup.const_floats.get(&ident.text).copied(),
            Type::Binary(32) => lookup
                .const_floats
                .get(&ident.text)
                .map(|&v| f64::from(v as f32)),
            Type::Binary(128) | Type::Decimal(_) | Type::Rational(_) => lookup
                .const_floats
                .get(&ident.text)
                .copied()
                .filter(|&v| v == 0.0),
            _ => None,
        },
        _ => None,
    }
}

/// Folds closed literal-only integer arithmetic subexpressions using two's-complement wrapping at
/// `shape`, so e.g. `127i8 + 1i8` evaluates to `-128` rather than linearizing as unwrapped `128`.
fn fold_const_expr_in_shape(expr: RefIntExpr, shape: Option<(u16, bool)>) -> RefIntExpr {
    let Some((bits, signed)) = shape else {
        return expr;
    };
    if let Some(v) = eval_wrapped_const(&expr, bits, signed) {
        return RefIntExpr::Const(v);
    }
    match expr {
        RefIntExpr::Add(a, b) => RefIntExpr::Add(
            Box::new(fold_const_expr_in_shape(*a, shape)),
            Box::new(fold_const_expr_in_shape(*b, shape)),
        ),
        RefIntExpr::Sub(a, b) => RefIntExpr::Sub(
            Box::new(fold_const_expr_in_shape(*a, shape)),
            Box::new(fold_const_expr_in_shape(*b, shape)),
        ),
        RefIntExpr::Neg(a) => RefIntExpr::Neg(Box::new(fold_const_expr_in_shape(*a, shape))),
        RefIntExpr::MulConst(a, c) => {
            RefIntExpr::MulConst(Box::new(fold_const_expr_in_shape(*a, shape)), c)
        }
        RefIntExpr::DivConst(a, c) => {
            RefIntExpr::DivConst(Box::new(fold_const_expr_in_shape(*a, shape)), c)
        }
        RefIntExpr::RemConst(a, c) => {
            RefIntExpr::RemConst(Box::new(fold_const_expr_in_shape(*a, shape)), c)
        }
        RefIntExpr::BitAndConst(a, m) => {
            RefIntExpr::BitAndConst(Box::new(fold_const_expr_in_shape(*a, shape)), m)
        }
        RefIntExpr::AshrConst(a, s, sh) => {
            RefIntExpr::AshrConst(Box::new(fold_const_expr_in_shape(*a, shape)), s, sh)
        }
        RefIntExpr::LshrConst(a, s, sh) => {
            RefIntExpr::LshrConst(Box::new(fold_const_expr_in_shape(*a, shape)), s, sh)
        }
        RefIntExpr::Min(a, b) => RefIntExpr::Min(
            Box::new(fold_const_expr_in_shape(*a, shape)),
            Box::new(fold_const_expr_in_shape(*b, shape)),
        ),
        RefIntExpr::Max(a, b) => RefIntExpr::Max(
            Box::new(fold_const_expr_in_shape(*a, shape)),
            Box::new(fold_const_expr_in_shape(*b, shape)),
        ),
        RefIntExpr::Abs(a) => RefIntExpr::Abs(Box::new(fold_const_expr_in_shape(*a, shape))),
        other => other,
    }
}

fn wrap_u128_in_shape(raw: u128, bits: u16, signed: bool) -> Option<i128> {
    if bits == 128 {
        if signed {
            Some(raw as i128)
        } else {
            i128::try_from(raw).ok()
        }
    } else if bits > 0 && bits < 128 {
        Some(wrap_int_i128(raw as i128, bits, signed))
    } else {
        None
    }
}

fn eval_wrapped_const(expr: &RefIntExpr, bits: u16, signed: bool) -> Option<i128> {
    match expr {
        RefIntExpr::Const(c) => Some(*c),
        RefIntExpr::Var(_) => None,
        RefIntExpr::Add(a, b) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            let bv = eval_wrapped_const(b, bits, signed)?;
            wrap_u128_in_shape((av as u128).wrapping_add(bv as u128), bits, signed)
        }
        RefIntExpr::Sub(a, b) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            let bv = eval_wrapped_const(b, bits, signed)?;
            wrap_u128_in_shape((av as u128).wrapping_sub(bv as u128), bits, signed)
        }
        RefIntExpr::Neg(a) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            wrap_u128_in_shape((av as u128).wrapping_neg(), bits, signed)
        }
        RefIntExpr::MulConst(a, c) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            wrap_u128_in_shape((av as u128).wrapping_mul(*c as u128), bits, signed)
        }
        RefIntExpr::DivConst(a, c) if *c != 0 => {
            let av = eval_wrapped_const(a, bits, signed)?;
            if signed && *c == -1 && int_type_bounds(bits, true).is_some_and(|(tlo, _)| av == tlo) {
                return None;
            }
            av.checked_div(*c)
        }
        RefIntExpr::RemConst(a, c) if *c != 0 => {
            let av = eval_wrapped_const(a, bits, signed)?;
            if signed && *c == -1 && int_type_bounds(bits, true).is_some_and(|(tlo, _)| av == tlo) {
                return None;
            }
            av.checked_rem(*c)
        }
        RefIntExpr::DivConst(..) | RefIntExpr::RemConst(..) => None,
        RefIntExpr::BitAndConst(a, m) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            wrap_u128_in_shape((av as u128) & (*m as u128), bits, signed)
        }
        RefIntExpr::AshrConst(a, s, sh) => {
            let (b, sg) = (*sh).unwrap_or((bits, signed));
            if b == 0 || b > 128 {
                return None;
            }
            let av = eval_wrapped_const(a, b, sg)?;
            let k = *s & ((b as u32) - 1);
            if sg {
                Some(wrap_u128_in_shape(av as u128, b, true)? >> k)
            } else {
                let u = (av as u128) & bit_mask(b);
                i128::try_from(u >> k).ok()
            }
        }
        RefIntExpr::LshrConst(a, s, sh) => {
            let (b, sg) = (*sh).unwrap_or((bits, signed));
            if b == 0 || b > 128 {
                return None;
            }
            let av = eval_wrapped_const(a, b, sg)?;
            let k = *s & ((b as u32) - 1);
            let u = ((av as u128) & bit_mask(b)) >> k;
            wrap_u128_in_shape(u, b, sg)
        }
        RefIntExpr::Min(a, b) => {
            Some(eval_wrapped_const(a, bits, signed)?.min(eval_wrapped_const(b, bits, signed)?))
        }
        RefIntExpr::Max(a, b) => {
            Some(eval_wrapped_const(a, bits, signed)?.max(eval_wrapped_const(b, bits, signed)?))
        }
        RefIntExpr::Abs(a) => {
            let av = eval_wrapped_const(a, bits, signed)?;
            if av < 0 {
                wrap_u128_in_shape((av as u128).wrapping_neg(), bits, signed)
            } else {
                Some(av)
            }
        }
    }
}

fn parse_ast_int_expr(
    expr: &Expr,
    lookup: &PredLookup<'_>,
    fixed_ctx: Option<(u16, u64)>,
    depth: usize,
) -> Result<RefIntExpr, Diagnostic> {
    if depth > MAX_PREDICATE_DEPTH {
        return Err(Diagnostic::of(
            DiagnosticKind::RefinementSolverLimit,
            format!("refinement predicate exceeds maximum nesting depth of {MAX_PREDICATE_DEPTH}"),
            expr.span,
        ));
    }
    match &expr.kind {
        ExprKind::Integer(value, suffix) => {
            if let Some((bits, scale)) = fixed_ctx {
                let raw = crate::numeric::fixed_point_literal(
                    &value.to_string(),
                    bits,
                    scale,
                    false,
                    expr.span,
                )?;
                return i128::try_from(raw)
                    .map(RefIntExpr::Const)
                    .map_err(|_| unsupported_pred(expr.span));
            }
            if let Some(sfx) = suffix
                && let Some(raw) = parse_fixed_suffix_int(*value, sfx, false, expr.span)?
            {
                return Ok(RefIntExpr::Const(raw));
            }
            i128::try_from(*value)
                .map(RefIntExpr::Const)
                .map_err(|_| unsupported_pred(expr.span))
        }
        ExprKind::Float(text, suffix) => {
            if let Some((bits, scale)) = fixed_ctx {
                let raw = crate::numeric::fixed_point_literal(text, bits, scale, false, expr.span)?;
                return i128::try_from(raw)
                    .map(RefIntExpr::Const)
                    .map_err(|_| unsupported_pred(expr.span));
            }
            if let Some(sfx) = suffix
                && let Some(raw) = parse_fixed_suffix_float(text, sfx, false, expr.span)?
            {
                return Ok(RefIntExpr::Const(raw));
            }
            Err(unsupported_pred(expr.span))
        }
        ExprKind::Char(c) => Ok(RefIntExpr::Const(i128::from(*c))),
        ExprKind::Utf8Char(c) => Ok(RefIntExpr::Const(i128::from(*c))),
        ExprKind::Name(ident) => {
            if let Some((key, ty)) = lookup.resolve_var(&ident.text)
                && type_int_shape(peel_ref(&ty)).is_some()
            {
                return Ok(RefIntExpr::Var(key));
            }
            if let Some(&c) = lookup.const_ints.get(&ident.text) {
                return Ok(RefIntExpr::Const(c));
            }
            Err(unsupported_pred(expr.span))
        }
        ExprKind::Dereference(inner, _) => parse_ast_int_expr(inner, lookup, fixed_ctx, depth + 1),
        ExprKind::Field(base, field) if field.text == "length" => {
            let base_name = match &base.kind {
                ExprKind::Name(ident) => Some(ident.text.as_str()),
                ExprKind::Dereference(inner, _) => match &inner.kind {
                    ExprKind::Name(ident) => Some(ident.text.as_str()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(name) = base_name
                && let Some(len_key) = lookup.resolve_len_var(name)
            {
                return Ok(RefIntExpr::Var(len_key));
            }
            Err(unsupported_pred(expr.span))
        }
        ExprKind::Unary(UnaryOp::Plus, inner) => {
            parse_ast_int_expr(inner, lookup, fixed_ctx, depth + 1)
        }
        ExprKind::Unary(UnaryOp::Negate, inner) => {
            // Handle negative integer/fixed literals directly so `i64::MIN` / `-1.0fx4` work cleanly.
            match &inner.kind {
                ExprKind::Integer(value, suffix) => {
                    if let Some((bits, scale)) = fixed_ctx {
                        let raw = crate::numeric::fixed_point_literal(
                            &value.to_string(),
                            bits,
                            scale,
                            true,
                            expr.span,
                        )?;
                        let signed_val = if bits == 64 {
                            (raw as i64) as i128
                        } else {
                            raw as i128
                        };
                        return Ok(RefIntExpr::Const(signed_val));
                    }
                    if let Some(sfx) = suffix
                        && let Some(raw) = parse_fixed_suffix_int(*value, sfx, true, expr.span)?
                    {
                        return Ok(RefIntExpr::Const(raw));
                    }
                    if *value == (1u128 << 127) {
                        return Ok(RefIntExpr::Const(i128::MIN));
                    }
                    if let Ok(v) = i128::try_from(*value) {
                        return Ok(RefIntExpr::Const(-v));
                    }
                    return Err(unsupported_pred(expr.span));
                }
                ExprKind::Float(text, suffix) => {
                    if let Some((bits, scale)) = fixed_ctx {
                        let raw = crate::numeric::fixed_point_literal(
                            text, bits, scale, true, expr.span,
                        )?;
                        let signed_val = if bits == 64 {
                            (raw as i64) as i128
                        } else {
                            raw as i128
                        };
                        return Ok(RefIntExpr::Const(signed_val));
                    }
                    if let Some(sfx) = suffix
                        && let Some(raw) = parse_fixed_suffix_float(text, sfx, true, expr.span)?
                    {
                        return Ok(RefIntExpr::Const(raw));
                    }
                }
                _ => {}
            }
            let e = parse_ast_int_expr(inner, lookup, fixed_ctx, depth + 1)?;
            Ok(RefIntExpr::Neg(Box::new(e)))
        }
        ExprKind::Binary(op, lhs, rhs) => {
            // Fixed-point `*`, `/`, `%`, and bitwise/shift ops rescale and apply ties-to-even
            // rounding; decline modeling them as raw integer operations in predicates.
            if fixed_ctx.is_some() && !matches!(op, BinaryOp::Add | BinaryOp::Subtract) {
                return Err(unsupported_pred(expr.span));
            }
            let l = parse_ast_int_expr(lhs, lookup, fixed_ctx, depth + 1)?;
            let r = parse_ast_int_expr(rhs, lookup, fixed_ctx, depth + 1)?;
            match op {
                BinaryOp::Add => Ok(RefIntExpr::Add(Box::new(l), Box::new(r))),
                BinaryOp::Subtract => Ok(RefIntExpr::Sub(Box::new(l), Box::new(r))),
                BinaryOp::Multiply => {
                    if let Some(c) = r.eval_const() {
                        Ok(RefIntExpr::MulConst(Box::new(l), c))
                    } else if let Some(c) = l.eval_const() {
                        Ok(RefIntExpr::MulConst(Box::new(r), c))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                BinaryOp::Divide => {
                    if let Some(c) = r.eval_const()
                        && c != 0
                    {
                        Ok(RefIntExpr::DivConst(Box::new(l), c))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                BinaryOp::Remainder => {
                    if let Some(c) = r.eval_const()
                        && c != 0
                    {
                        Ok(RefIntExpr::RemConst(Box::new(l), c))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                BinaryOp::BitAnd => {
                    if let Some(m) = r.eval_const() {
                        Ok(RefIntExpr::BitAndConst(Box::new(l), m))
                    } else if let Some(m) = l.eval_const() {
                        Ok(RefIntExpr::BitAndConst(Box::new(r), m))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                BinaryOp::ShiftRight => {
                    if let Some(s) = r.eval_const() {
                        let sh = infer_ast_int_shape(lhs, lookup);
                        Ok(RefIntExpr::AshrConst(Box::new(l), s as u32, sh))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                BinaryOp::ShiftRightUnsigned => {
                    if let Some(s) = r.eval_const() {
                        let sh = infer_ast_int_shape(lhs, lookup);
                        Ok(RefIntExpr::LshrConst(Box::new(l), s as u32, sh))
                    } else {
                        Err(unsupported_pred(expr.span))
                    }
                }
                _ => Err(unsupported_pred(expr.span)),
            }
        }
        ExprKind::Call(callee, args) => {
            let fn_name = qualified_expr_name(callee);
            match (fn_name.as_deref(), args.as_slice()) {
                (Some("Int.min" | "std::Int.min"), [a, b]) => {
                    let la = parse_ast_int_expr(a, lookup, fixed_ctx, depth + 1)?;
                    let lb = parse_ast_int_expr(b, lookup, fixed_ctx, depth + 1)?;
                    Ok(RefIntExpr::Min(Box::new(la), Box::new(lb)))
                }
                (Some("Int.max" | "std::Int.max"), [a, b]) => {
                    let la = parse_ast_int_expr(a, lookup, fixed_ctx, depth + 1)?;
                    let lb = parse_ast_int_expr(b, lookup, fixed_ctx, depth + 1)?;
                    Ok(RefIntExpr::Max(Box::new(la), Box::new(lb)))
                }
                (Some("Int.abs" | "std::Int.abs"), [a]) => {
                    let la = parse_ast_int_expr(a, lookup, fixed_ctx, depth + 1)?;
                    Ok(RefIntExpr::Abs(Box::new(la)))
                }
                _ => Err(unsupported_pred(expr.span)),
            }
        }
        _ => Err(unsupported_pred(expr.span)),
    }
}

fn parse_fixed_suffix_int(
    value: u128,
    suffix: &str,
    negative: bool,
    span: Span,
) -> Result<Option<i128>, Diagnostic> {
    let Some((bits, explicit_scale)) = parse_fx_suffix(suffix) else {
        return Ok(None);
    };
    let scale = explicit_scale.unwrap_or(0);
    let raw = crate::numeric::fixed_point_literal(&value.to_string(), bits, scale, negative, span)?;
    let signed_val = if bits == 64 {
        (raw as i64) as i128
    } else {
        raw as i128
    };
    Ok(Some(signed_val))
}

fn parse_fixed_suffix_float(
    text: &str,
    suffix: &str,
    negative: bool,
    span: Span,
) -> Result<Option<i128>, Diagnostic> {
    let Some((bits, explicit_scale)) = parse_fx_suffix(suffix) else {
        return Ok(None);
    };
    let scale = explicit_scale.unwrap_or_else(|| infer_decimal_scale(text));
    let raw = crate::numeric::fixed_point_literal(text, bits, scale, negative, span)?;
    let signed_val = if bits == 64 {
        (raw as i64) as i128
    } else {
        raw as i128
    };
    Ok(Some(signed_val))
}

fn parse_fx_suffix(suffix: &str) -> Option<(u16, Option<u64>)> {
    if let Some(rest) = suffix.strip_prefix("qfx") {
        if rest.is_empty() {
            Some((128, None))
        } else {
            rest.parse::<u64>().ok().map(|s| (128, Some(s)))
        }
    } else if let Some(rest) = suffix.strip_prefix("fx") {
        if rest.is_empty() {
            Some((64, None))
        } else {
            rest.parse::<u64>().ok().map(|s| (64, Some(s)))
        }
    } else {
        None
    }
}

fn infer_decimal_scale(text: &str) -> u64 {
    let clean = text.replace('_', "");
    let (mantissa, exp) = match clean.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i64>().unwrap_or(0)),
        None => (clean.as_str(), 0),
    };
    let frac = mantissa
        .split_once('.')
        .map_or(0i64, |(_, f)| f.len() as i64);
    (frac - exp).max(0) as u64
}

fn qualified_expr_name(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(ident) => Some(ident.text.clone()),
        ExprKind::Field(base, field) => {
            Some(format!("{}.{}", qualified_expr_name(base)?, field.text))
        }
        _ => None,
    }
}

/// Translates a checked `TypedExpr` into a `RefIntExpr` for flow-sensitive proof obligations.
pub(crate) fn typed_expr_to_int(
    expr: &TypedExpr,
    module: Option<&CheckedModule>,
) -> Option<RefIntExpr> {
    match &expr.kind {
        TypedExprKind::Int(bits_val) => match expr.ty {
            Type::Integer(bits, signed) => Some(RefIntExpr::Const(decode_typed_int(
                *bits_val, bits, signed,
            )?)),
            Type::FixedPoint(bits, _) => {
                Some(RefIntExpr::Const(decode_typed_int(*bits_val, bits, true)?))
            }
            Type::Char => Some(RefIntExpr::Const(i128::from(*bits_val as u16))),
            Type::Utf8Char => Some(RefIntExpr::Const(i128::from(*bits_val as u32))),
            _ => None,
        },
        TypedExprKind::GenericInteger(mag, negative) => {
            if *negative {
                if *mag == (1u128 << 127) {
                    Some(RefIntExpr::Const(i128::MIN))
                } else {
                    i128::try_from(*mag).ok().map(|v| RefIntExpr::Const(-v))
                }
            } else {
                i128::try_from(*mag).ok().map(RefIntExpr::Const)
            }
        }
        TypedExprKind::Local(id) => Some(RefIntExpr::Var(VarKey::Local(*id))),
        TypedExprKind::Dereference(inner) => typed_expr_to_int(inner, module),
        TypedExprKind::Borrow(inner, _) => typed_expr_to_int(inner, module),
        TypedExprKind::Field(base, 0) => {
            // Transparent `@newtype` single-field extraction preserves inner value.
            if let (Some(m), Type::Record(id, _)) = (module, peel_ref(&base.ty))
                && m.records.get(*id).is_some_and(|r| r.newtype.is_some())
            {
                return typed_expr_to_int(base, module);
            }
            None
        }
        TypedExprKind::Record(fields) if fields.len() == 1 => {
            if let (Some(m), Type::Record(id, _)) = (module, &expr.ty)
                && m.records.get(*id).is_some_and(|r| r.newtype.is_some())
            {
                return typed_expr_to_int(&fields[0].1, module);
            }
            None
        }
        TypedExprKind::Length(base) | TypedExprKind::StringLength(base) => {
            let base = unwrap_ref_place(base);
            if let TypedExprKind::Local(id) = base.kind {
                return Some(RefIntExpr::Var(VarKey::Len(id)));
            }
            if let TypedExprKind::Array(elems) = &base.kind {
                return Some(RefIntExpr::Const(elems.len() as i128));
            }
            if let Type::FixedArray(_, len) = peel_ref(&base.ty)
                && let Some(n) = crate::check::const_type_expr_concrete_i64(len)
            {
                return Some(RefIntExpr::Const(i128::from(n)));
            }
            None
        }
        TypedExprKind::Call(callee, args) => {
            if let TypedExprKind::Function(crate::check::FunctionRef::Builtin(inst)) = &callee.kind
            {
                match (inst.builtin, args.as_slice()) {
                    (Builtin::VecLength, [base]) => {
                        let base = unwrap_ref_place(base);
                        if let TypedExprKind::Local(id) = base.kind {
                            return Some(RefIntExpr::Var(VarKey::Len(id)));
                        }
                    }
                    (Builtin::IntMin, [a, b]) => {
                        return Some(RefIntExpr::Min(
                            Box::new(typed_expr_to_int(a, module)?),
                            Box::new(typed_expr_to_int(b, module)?),
                        ));
                    }
                    (Builtin::IntMax, [a, b]) => {
                        return Some(RefIntExpr::Max(
                            Box::new(typed_expr_to_int(a, module)?),
                            Box::new(typed_expr_to_int(b, module)?),
                        ));
                    }
                    (Builtin::IntAbs, [a]) => {
                        return Some(RefIntExpr::Abs(Box::new(typed_expr_to_int(a, module)?)));
                    }
                    _ => {}
                }
            }
            None
        }
        TypedExprKind::Unary(UnaryOp::Plus, inner) => typed_expr_to_int(inner, module),
        TypedExprKind::Unary(UnaryOp::Negate, inner) => {
            Some(RefIntExpr::Neg(Box::new(typed_expr_to_int(inner, module)?)))
        }
        TypedExprKind::Binary(op, lhs, rhs) => {
            // Fixed-point `*`, `/`, `%`, and bitwise ops rescale/round rather than operating on
            // raw unscaled integers; only `+` and `-` are exact on raw fixed-point storage.
            if matches!(peel_ref(&expr.ty), Type::FixedPoint(..))
                && !matches!(op, BinaryOp::Add | BinaryOp::Subtract)
            {
                return None;
            }
            let l = typed_expr_to_int(lhs, module)?;
            let r = typed_expr_to_int(rhs, module)?;
            match op {
                BinaryOp::Add => Some(RefIntExpr::Add(Box::new(l), Box::new(r))),
                BinaryOp::Subtract => Some(RefIntExpr::Sub(Box::new(l), Box::new(r))),
                BinaryOp::Multiply => {
                    if let Some(c) = r.eval_const() {
                        Some(RefIntExpr::MulConst(Box::new(l), c))
                    } else {
                        l.eval_const().map(|c| RefIntExpr::MulConst(Box::new(r), c))
                    }
                }
                BinaryOp::Divide => {
                    let c = r.eval_const()?;
                    (c != 0).then(|| RefIntExpr::DivConst(Box::new(l), c))
                }
                BinaryOp::Remainder => {
                    let c = r.eval_const()?;
                    (c != 0).then(|| RefIntExpr::RemConst(Box::new(l), c))
                }
                BinaryOp::BitAnd => {
                    if let Some(m) = r.eval_const() {
                        Some(RefIntExpr::BitAndConst(Box::new(l), m))
                    } else {
                        l.eval_const()
                            .map(|m| RefIntExpr::BitAndConst(Box::new(r), m))
                    }
                }
                BinaryOp::ShiftRight => {
                    let s = r.eval_const()?;
                    let sh = type_int_shape(peel_ref(&expr.ty));
                    Some(RefIntExpr::AshrConst(Box::new(l), s as u32, sh))
                }
                BinaryOp::ShiftRightUnsigned => {
                    let s = r.eval_const()?;
                    let sh = type_int_shape(peel_ref(&expr.ty));
                    Some(RefIntExpr::LshrConst(Box::new(l), s as u32, sh))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Translates a checked boolean `TypedExpr` (e.g. `if` condition, `when` guard, `assert`)
/// into an exact `RefPred` that is safe to both assume and negate.
pub(crate) fn typed_expr_to_pred(
    expr: &TypedExpr,
    module: Option<&CheckedModule>,
) -> Option<RefPred> {
    match &expr.kind {
        TypedExprKind::Bool(true) => Some(RefPred::True),
        TypedExprKind::Bool(false) => Some(RefPred::False),
        TypedExprKind::Local(id) if matches!(expr.ty, Type::Bool) => {
            Some(RefPred::BoolVar(VarKey::Local(*id)))
        }
        TypedExprKind::Unary(UnaryOp::Not, inner) => {
            Some(RefPred::Not(Box::new(typed_expr_to_pred(inner, module)?)))
        }
        TypedExprKind::Binary(BinaryOp::And, lhs, rhs) => {
            let l = typed_expr_to_pred(lhs, module)?;
            let r = typed_expr_to_pred(rhs, module)?;
            Some(RefPred::and_all(vec![l, r]))
        }
        TypedExprKind::Binary(BinaryOp::Or, lhs, rhs) => {
            let l = typed_expr_to_pred(lhs, module)?;
            let r = typed_expr_to_pred(rhs, module)?;
            Some(RefPred::or_all(vec![l, r]))
        }
        TypedExprKind::Binary(op, lhs, rhs) if CmpOp::from_binary(*op).is_some() => {
            let cmp = CmpOp::from_binary(*op).unwrap();
            // Float / decimal / rational comparison
            if matches!(
                peel_ref(&lhs.ty),
                Type::Binary(_) | Type::Decimal(_) | Type::Rational(_)
            ) {
                if let (Some(var), Some(val)) = (typed_float_var(lhs), typed_float_const(rhs)) {
                    return Some(RefPred::FloatCmp {
                        op: cmp,
                        var,
                        value: val,
                    });
                }
                if let (Some(val), Some(var)) = (typed_float_const(lhs), typed_float_var(rhs)) {
                    return Some(RefPred::FloatCmp {
                        op: cmp.flip(),
                        var,
                        value: val,
                    });
                }
                return None;
            }
            let l = typed_expr_to_int(lhs, module)?;
            let r = typed_expr_to_int(rhs, module)?;
            Some(RefPred::IntCmp {
                op: cmp,
                lhs: l,
                rhs: r,
            })
        }
        TypedExprKind::Call(callee, args) if args.len() == 1 => {
            if let TypedExprKind::Function(crate::check::FunctionRef::Builtin(inst)) = &callee.kind
            {
                let var = typed_float_var(&args[0])?;
                match inst.builtin {
                    Builtin::MathIsFinite => return Some(RefPred::FloatIsFinite(var)),
                    Builtin::MathIsNan => return Some(RefPred::FloatIsNan(var)),
                    _ => {}
                }
            }
            None
        }
        _ => None,
    }
}

pub(crate) fn typed_float_var(expr: &TypedExpr) -> Option<VarKey> {
    let inner = unwrap_ref_place(expr);
    if let TypedExprKind::Local(id) = inner.kind
        && matches!(
            peel_ref(&inner.ty),
            Type::Binary(_) | Type::Decimal(_) | Type::Rational(_)
        )
    {
        return Some(VarKey::Local(id));
    }
    None
}

fn decode_typed_float(text: &str, ty: &Type) -> Option<f64> {
    match ty {
        Type::Binary(32 | 64) => {
            if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                let bits = u64::from_str_radix(hex, 16).ok()?;
                Some(f64::from_bits(bits))
            } else if matches!(ty, Type::Binary(32)) {
                text.parse::<f32>().ok().map(f64::from)
            } else {
                text.parse::<f64>().ok()
            }
        }
        Type::Binary(16) => {
            let bits = text.parse::<u16>().ok()?;
            f16_bits_to_f64(bits)
        }
        Type::Binary(128) => {
            let bits = text.parse::<u128>().ok()?;
            let sign_mask = 1u128 << 127;
            if (bits & !sign_mask) == 0 {
                Some(if (bits & sign_mask) != 0 { -0.0 } else { 0.0 })
            } else {
                None
            }
        }
        Type::Decimal(bits) => {
            let raw = text.parse::<u128>().ok()?;
            decimal_bits_is_zero(raw, *bits).then_some(0.0)
        }
        _ => None,
    }
}

pub(crate) fn typed_float_const(expr: &TypedExpr) -> Option<f64> {
    match &expr.kind {
        TypedExprKind::Float(text) => decode_typed_float(text, peel_ref(&expr.ty)),
        TypedExprKind::GenericFloat(text) => parse_float_text_for_type(text, peel_ref(&expr.ty)),
        TypedExprKind::Rational(pair) => (pair.0 == 0 && pair.1 != 0).then_some(0.0),
        TypedExprKind::Unary(UnaryOp::Negate, inner) => typed_float_const(inner).map(|v| -v),
        TypedExprKind::Unary(UnaryOp::Plus, inner) => typed_float_const(inner),
        _ => None,
    }
}

pub(crate) fn unwrap_ref_place(mut expr: &TypedExpr) -> &TypedExpr {
    loop {
        match &expr.kind {
            TypedExprKind::Dereference(inner) | TypedExprKind::Borrow(inner, _) => expr = inner,
            _ => return expr,
        }
    }
}

pub(crate) fn peel_ref(mut ty: &Type) -> &Type {
    while let Type::Reference(inner, _) = ty {
        ty = inner;
    }
    ty
}

pub(crate) fn is_length_bearing_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Array(_)
            | Type::ArrayView(_)
            | Type::FixedArray(..)
            | Type::Vec(_)
            | Type::String
            | Type::Utf8String
    )
}

pub(crate) fn decode_typed_int(bits_val: u128, bits: u16, signed: bool) -> Option<i128> {
    if signed {
        match bits {
            8 => Some(i128::from(bits_val as u8 as i8)),
            16 => Some(i128::from(bits_val as u16 as i16)),
            32 => Some(i128::from(bits_val as u32 as i32)),
            64 => Some(i128::from(bits_val as u64 as i64)),
            128 => Some(bits_val as i128),
            _ => None,
        }
    } else {
        let masked = if bits == 128 {
            bits_val
        } else {
            bits_val & ((1u128 << bits) - 1)
        };
        i128::try_from(masked).ok()
    }
}

/// Evaluates `lhs - rhs` as `const_offset + sum(coeff * var)` when strictly linear.
fn linear_diff(lhs: &RefIntExpr, rhs: &RefIntExpr) -> Option<(i128, BTreeMap<VarKey, i128>)> {
    let mut c = 0i128;
    let mut terms = BTreeMap::new();
    accum_linear(lhs, 1, &mut c, &mut terms)?;
    accum_linear(rhs, -1, &mut c, &mut terms)?;
    terms.retain(|_, coeff| *coeff != 0);
    Some((c, terms))
}

fn accum_linear(
    expr: &RefIntExpr,
    scale: i128,
    c: &mut i128,
    terms: &mut BTreeMap<VarKey, i128>,
) -> Option<()> {
    match expr {
        RefIntExpr::Const(k) => {
            *c = c.checked_add(k.checked_mul(scale)?)?;
            Some(())
        }
        RefIntExpr::Var(v) => {
            let slot = terms.entry(*v).or_insert(0);
            *slot = slot.checked_add(scale)?;
            Some(())
        }
        RefIntExpr::Add(a, b) => {
            accum_linear(a, scale, c, terms)?;
            accum_linear(b, scale, c, terms)
        }
        RefIntExpr::Sub(a, b) => {
            accum_linear(a, scale, c, terms)?;
            accum_linear(b, scale.checked_neg()?, c, terms)
        }
        RefIntExpr::Neg(a) => accum_linear(a, scale.checked_neg()?, c, terms),
        RefIntExpr::MulConst(a, k) => accum_linear(a, scale.checked_mul(*k)?, c, terms),
        _ => None,
    }
}

fn eval_cmp_i128(op: CmpOp, l: i128, r: i128) -> bool {
    match op {
        CmpOp::Eq => l == r,
        CmpOp::Ne => l != r,
        CmpOp::Lt => l < r,
        CmpOp::Le => l <= r,
        CmpOp::Gt => l > r,
        CmpOp::Ge => l >= r,
    }
}

fn eval_cmp_f64(op: CmpOp, l: f64, r: f64) -> bool {
    match op {
        CmpOp::Eq => l == r,
        CmpOp::Ne => l != r,
        CmpOp::Lt => l < r,
        CmpOp::Le => l <= r,
        CmpOp::Gt => l > r,
        CmpOp::Ge => l >= r,
    }
}

fn eval_interval_cmp(op: CmpOp, ll: i128, lh: i128, rl: i128, rh: i128) -> bool {
    match op {
        CmpOp::Eq => ll == lh && rl == rh && ll == rl,
        CmpOp::Ne => lh < rl || ll > rh,
        CmpOp::Lt => lh < rl,
        CmpOp::Le => lh <= rl,
        CmpOp::Gt => ll > rh,
        CmpOp::Ge => ll >= rh,
    }
}

fn div_floor(a: i128, b: i128) -> Option<i128> {
    if b <= 0 {
        return None;
    }
    let q = a.checked_div(b)?;
    let r = a.checked_rem(b)?;
    if r < 0 { q.checked_sub(1) } else { Some(q) }
}

fn div_ceil(a: i128, b: i128) -> Option<i128> {
    if b <= 0 {
        return None;
    }
    let q = a.checked_div(b)?;
    let r = a.checked_rem(b)?;
    if r > 0 { q.checked_add(1) } else { Some(q) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_proves_reverse_index_and_equal_length() {
        let mut env = FactEnv::default();
        let n = VarKey::Local(1);
        let i = VarKey::Local(2);
        let xs_len = VarKey::Len(3);
        let ys_len = VarKey::Len(4);
        env.declare_var(n, &Type::I64);
        env.declare_var(i, &Type::I64);
        env.declare_var(xs_len, &Type::I64);
        env.declare_var(ys_len, &Type::I64);
        // n == xs.length, xs.length == ys.length, 0 <= i <= n / 2 - 1
        env.add_equal(n, xs_len);
        env.add_equal(xs_len, ys_len);
        env.assume_pred(&RefPred::IntCmp {
            op: CmpOp::Ge,
            lhs: RefIntExpr::Var(i),
            rhs: RefIntExpr::Const(0),
        });
        env.assume_pred(&RefPred::IntCmp {
            op: CmpOp::Le,
            lhs: RefIntExpr::Var(i),
            rhs: RefIntExpr::Sub(
                Box::new(RefIntExpr::DivConst(Box::new(RefIntExpr::Var(n)), 2)),
                Box::new(RefIntExpr::Const(1)),
            ),
        });
        // i < ys.length
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Lt,
            lhs: RefIntExpr::Var(i),
            rhs: RefIntExpr::Var(ys_len),
        }));
        // 0 <= n - 1 - i && n - 1 - i < xs.length
        let mirror = RefIntExpr::Sub(
            Box::new(RefIntExpr::Sub(
                Box::new(RefIntExpr::Var(n)),
                Box::new(RefIntExpr::Const(1)),
            )),
            Box::new(RefIntExpr::Var(i)),
        );
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Ge,
            lhs: mirror.clone(),
            rhs: RefIntExpr::Const(0),
        }));
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Lt,
            lhs: mirror,
            rhs: RefIntExpr::Var(xs_len),
        }));
    }

    #[test]
    fn ieee754_not_equal_zero_does_not_imply_non_nan() {
        let mut env = FactEnv::default();
        env.assume_pred(&RefPred::FloatCmp {
            op: CmpOp::Ne,
            var: VarKey::SelfVal,
            value: 0.0,
        });
        assert!(!env.proves_pred(&RefPred::Not(Box::new(RefPred::FloatIsNan(
            VarKey::SelfVal
        )))));
        assert!(!env.proves_pred(&RefPred::FloatIsFinite(VarKey::SelfVal)));

        let mut bounded = FactEnv::default();
        bounded.assume_pred(&RefPred::and_all(vec![
            RefPred::FloatCmp {
                op: CmpOp::Ge,
                var: VarKey::SelfVal,
                value: 0.0,
            },
            RefPred::FloatCmp {
                op: CmpOp::Le,
                var: VarKey::SelfVal,
                value: 1.0,
            },
        ]));
        assert!(
            bounded.proves_pred(&RefPred::Not(Box::new(RefPred::FloatIsNan(
                VarKey::SelfVal
            ))))
        );
        assert!(bounded.proves_pred(&RefPred::FloatIsFinite(VarKey::SelfVal)));
    }

    #[test]
    fn compute_int_niche_prefers_non_zero_sentinel_for_port() {
        let port_pred = RefPred::and_all(vec![
            RefPred::IntCmp {
                op: CmpOp::Ge,
                lhs: RefIntExpr::Var(VarKey::SelfVal),
                rhs: RefIntExpr::Const(1),
            },
            RefPred::IntCmp {
                op: CmpOp::Le,
                lhs: RefIntExpr::Var(VarKey::SelfVal),
                rhs: RefIntExpr::Const(65535),
            },
        ]);
        let niche = compute_int_niche(32, true, &port_pred).expect("port niche");
        assert!(!niche.uses_zero);
        assert_eq!(niche.sentinel_start, 65536);
        assert_eq!(niche.capacity(), 255);

        let nz_pred = RefPred::IntCmp {
            op: CmpOp::Ne,
            lhs: RefIntExpr::Var(VarKey::SelfVal),
            rhs: RefIntExpr::Const(0),
        };
        let nz_niche = compute_int_niche(32, true, &nz_pred).expect("nonzero niche");
        assert!(nz_niche.uses_zero);
        assert_eq!(nz_niche.sentinel_start, 0);
        assert_eq!(nz_niche.capacity(), 1);
    }

    #[test]
    fn shift_masking_and_logical_vs_arithmetic_right_shift() {
        let mut env = FactEnv::default();
        env.declare_var(VarKey::Local(0), &Type::I32);
        env.assume_pred(&RefPred::IntCmp {
            op: CmpOp::Lt,
            lhs: RefIntExpr::Var(VarKey::Local(0)),
            rhs: RefIntExpr::Const(0),
        });
        let ashr32 = RefIntExpr::AshrConst(
            Box::new(RefIntExpr::Var(VarKey::Local(0))),
            32,
            Some((32, true)),
        );
        assert!(!env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Eq,
            lhs: ashr32,
            rhs: RefIntExpr::Const(-1),
        }));
        let ashr31 = RefIntExpr::AshrConst(
            Box::new(RefIntExpr::Var(VarKey::Local(0))),
            31,
            Some((32, true)),
        );
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Eq,
            lhs: ashr31,
            rhs: RefIntExpr::Const(-1),
        }));
        let lshr1 = RefIntExpr::LshrConst(
            Box::new(RefIntExpr::Var(VarKey::Local(0))),
            1,
            Some((32, true)),
        );
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Gt,
            lhs: lshr1,
            rhs: RefIntExpr::Const(0),
        }));
        let lshr32 = RefIntExpr::LshrConst(
            Box::new(RefIntExpr::Var(VarKey::Local(0))),
            32,
            Some((32, true)),
        );
        assert!(env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Lt,
            lhs: lshr32,
            rhs: RefIntExpr::Const(0),
        }));
    }
}
