//! PR70: Generic typed-AST simplification pass (Phase 1: Rules A-F, Phase 2: Rules G-H).
//!
//! Runs after `ce_inline::inline_std_sync_ces` and `io_direct::run_direct_io`, before reachability
//! and emission tables are built. Rewrites existing `TypedExpr` trees in place without introducing
//! any new intermediate representation:
//! - Rule A: records immutable known function values, field paths of record/tuple literals, and
//!   immutable `!needs_drop` known union constructors.
//! - Rule B: propagates known function values out of blocks (hoisting `!needs_drop` bindings when
//!   allowed).
//! - Rule C: resolves saturated, partial, chained, piped, and over-applied calls to known functions.
//! - Rule D: inlines non-recursive `$lambda` calls, calls receiving known function arguments,
//!   immediately applied calls returning function values, and small union-match scrutinees/bodies,
//!   preserving evaluation and drop order.
//! - Rule E: embeds known function captures into cloned `$lambda` functions.
//! - Rule F: drops unused pure immutable bindings, folds trivial wrapper blocks, and forwards a
//!   trailing immutable `!needs_drop` binding directly into a following `match` scrutinee.
//! - Rule G: eliminates or narrows `match` over a known union constructor or constructor local.
//! - Rule H: pushes a union-tag `match` into the tails of an `if`/`match` scrutinee when safe.
//!
//! Skipped for `-g`, `--coverage`, and `--overflow-report`. With `--trap-info`, functions that
//! inherit the caller's trap span are not inlined.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    CheckedFunction, CheckedModule, FunctionParameters, FunctionRef, Local, ModuleOrigin,
    PatternStep, Signature, Type, TypeContext, TypedExpr, TypedExprKind, TypedMatch, TypedMatchArm,
};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::syntax::{BinaryOp, InlineHint, Provenance, Visibility};

use super::{FunctionEmitter, call_specialization, ce_inline, cpu_kernel, escape};

fn expr_may_jump(expr: &TypedExpr, caught: bool) -> bool {
    FunctionEmitter::expr_contains_jump(expr) || (caught && ce_inline::raises(expr))
}

/// Environment variable selecting whether typed-AST simplification runs in driver builds.
pub const ENVIRONMENT_VARIABLE: &str = "TSUZURI_SIMPLIFY";

/// Driver mode for [`ENVIRONMENT_VARIABLE`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimplifyMode {
    Off,
    #[default]
    On,
}

impl SimplifyMode {
    pub const DEFAULT: Self = Self::On;

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Off, Self::On]
            .into_iter()
            .find(|mode| mode.name() == text)
    }

    /// Reads `TSUZURI_SIMPLIFY`; unset or empty defaults to `on`. Any other value is an error.
    pub fn from_environment() -> Result<Self, Diagnostic> {
        let invalid = |value: &str| {
            Diagnostic::of(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!("{ENVIRONMENT_VARIABLE} must be off or on, not '{value}'"),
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

/// Target and instrumentation flags supplied to [`run`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Options {
    pub traps: bool,
    pub wasm: bool,
    pub wasm_limited_heap: bool,
    pub memory64: bool,
}

const INLINE_BODY_NODES: usize = 256;
const SMALL_BODY_NODES: usize = 64;
const DUPLICATE_ARM_NODES: usize = 32;
const MAX_DEPTH: usize = 32;
const MAX_NEW_LAMBDAS: usize = 4_096;
const MIN_ADDED_NODES_BUDGET: usize = 1_024;

#[derive(Clone, Debug)]
enum Atom {
    Int(u128, Type, Span),
    Float(String, Type, Span),
    Bool(bool, Span),
    Unit(Span),
    Local(usize, Type, Span),
}

impl Atom {
    fn to_expr(&self) -> TypedExpr {
        match self {
            Atom::Int(v, ty, span) => TypedExpr {
                kind: TypedExprKind::Int(*v),
                ty: ty.clone(),
                span: *span,
            },
            Atom::Float(v, ty, span) => TypedExpr {
                kind: TypedExprKind::Float(v.clone()),
                ty: ty.clone(),
                span: *span,
            },
            Atom::Bool(v, span) => TypedExpr {
                kind: TypedExprKind::Bool(*v),
                ty: Type::Bool,
                span: *span,
            },
            Atom::Unit(span) => TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: *span,
            },
            Atom::Local(id, ty, span) => TypedExpr {
                kind: TypedExprKind::Local(*id),
                ty: ty.clone(),
                span: *span,
            },
        }
    }

    fn local_id(&self) -> Option<usize> {
        match self {
            Atom::Local(id, _, _) => Some(*id),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
enum KnownArg {
    Atom(Atom),
    Known(Known),
}

impl KnownArg {
    fn collect_local_leaves(&self, out: &mut Vec<(usize, Type, Span)>) {
        match self {
            KnownArg::Atom(Atom::Local(id, ty, span)) => out.push((*id, ty.clone(), *span)),
            KnownArg::Atom(_) => {}
            KnownArg::Known(k) => k.collect_local_leaves(out),
        }
    }

    fn replace_local_leaves(&mut self, map: &BTreeMap<usize, usize>) {
        match self {
            KnownArg::Atom(Atom::Local(id, _, _)) => {
                if let Some(&mapped) = map.get(id) {
                    *id = mapped;
                }
            }
            KnownArg::Atom(_) => {}
            KnownArg::Known(k) => k.replace_local_leaves(map),
        }
    }

    fn mentions_any(&self, locals: &BTreeSet<usize>) -> bool {
        match self {
            KnownArg::Atom(atom) => atom.local_id().is_some_and(|id| locals.contains(&id)),
            KnownArg::Known(k) => k.mentions_any(locals),
        }
    }
}

#[derive(Clone, Debug)]
struct Known {
    function: usize,
    bound: Vec<KnownArg>,
    borrowed: bool,
    ty: Type,
    span: Span,
}

impl Known {
    fn collect_local_leaves(&self, out: &mut Vec<(usize, Type, Span)>) {
        for arg in &self.bound {
            arg.collect_local_leaves(out);
        }
    }

    fn replace_local_leaves(&mut self, map: &BTreeMap<usize, usize>) {
        for arg in &mut self.bound {
            arg.replace_local_leaves(map);
        }
    }

    fn mentions_any(&self, locals: &BTreeSet<usize>) -> bool {
        self.bound.iter().any(|arg| arg.mentions_any(locals))
    }

    fn with_outer_ty(mut self, ty: Type, span: Span, borrowed: bool) -> Self {
        self.ty = ty;
        self.span = span;
        self.borrowed = borrowed;
        self
    }
}

/// Simplifies `module` when any rule applies; returns `Cow::Borrowed(module)` otherwise.
pub(super) fn run<'a>(
    module: &'a CheckedModule,
    options: Options,
    tail_groups: &[usize],
) -> Cow<'a, CheckedModule> {
    if module.functions.is_empty() {
        return Cow::Borrowed(module);
    }
    debug_assert_eq!(tail_groups.len(), module.functions.len());
    let mut simplifier = Simplifier::new(module, options, tail_groups);
    let mut new_bodies: Vec<Option<TypedExpr>> = Vec::with_capacity(module.functions.len());
    for id in 0..module.functions.len() {
        let rewritten = simplifier.simplify_function(id);
        new_bodies.push(rewritten);
    }
    if !simplifier.changed && simplifier.new_lambdas.is_empty() {
        return Cow::Borrowed(module);
    }
    let mut cloned = module.clone();
    for (id, body) in new_bodies.into_iter().enumerate() {
        if let Some(body) = body {
            cloned.functions[id].body = body;
        }
    }
    cloned.functions.extend(simplifier.new_lambdas);
    Cow::Owned(cloned)
}

type FieldPath = (usize, Vec<usize>);
type SavedFieldEntry = (FieldPath, Option<Known>);

struct FnState {
    mutated: BTreeSet<usize>,
    env_known: BTreeMap<usize, Known>,
    env_ctors: BTreeMap<usize, usize>,
    env_ctor_tails: BTreeSet<usize>,
    env_fields: BTreeMap<(usize, Vec<usize>), Known>,
    used_fields: BTreeSet<(usize, Vec<usize>)>,
    disable_field_tracking: bool,
    env_subst: BTreeMap<usize, TypedExpr>,
    /// Tracks Rule D kind-1 parameters and Rule E embedded captures whose binding was omitted.
    /// The flag is set to `true` if the local appears in a value position with non-empty `bound`.
    pending_mat: BTreeMap<usize, (Known, bool)>,
    in_match_scrutinee: bool,
    caught: bool,
    depth: usize,
    added_nodes: usize,
    max_added_nodes: usize,
    budget_exhausted: bool,
    changed: bool,
}

impl FnState {
    fn new(mutated: BTreeSet<usize>, base_nodes: usize, disable_field_tracking: bool) -> Self {
        Self {
            mutated,
            env_known: BTreeMap::new(),
            env_ctors: BTreeMap::new(),
            env_ctor_tails: BTreeSet::new(),
            env_fields: BTreeMap::new(),
            used_fields: BTreeSet::new(),
            disable_field_tracking,
            env_subst: BTreeMap::new(),
            pending_mat: BTreeMap::new(),
            in_match_scrutinee: false,
            caught: false,
            depth: 0,
            added_nodes: 0,
            max_added_nodes: base_nodes.saturating_mul(4).max(MIN_ADDED_NODES_BUDGET),
            budget_exhausted: false,
            changed: false,
        }
    }

    fn can_add_nodes(&mut self, delta: usize) -> bool {
        if self.budget_exhausted {
            return false;
        }
        if self.added_nodes.saturating_add(delta) > self.max_added_nodes {
            self.budget_exhausted = true;
            return false;
        }
        true
    }

    fn charge_nodes(&mut self, delta: usize) {
        self.added_nodes = self.added_nodes.saturating_add(delta);
    }

    fn depth_limit_reached(&self) -> bool {
        self.depth >= MAX_DEPTH || self.depth >= crate::syntax::MAX_NESTING
    }
}

pub(super) struct Simplifier<'a, 'g> {
    module: &'a CheckedModule,
    original_len: usize,
    new_lambdas: Vec<CheckedFunction>,
    recursive: Vec<bool>,
    tail_groups: &'g [usize],
    current_fn: usize,
    body_nodes: Vec<usize>,
    options: Options,
    next_local: usize,
    changed: bool,
}

impl<'a, 'g> Simplifier<'a, 'g> {
    fn new(module: &'a CheckedModule, options: Options, tail_groups: &'g [usize]) -> Self {
        let original_len = module.functions.len();
        let recursive = escape::recursive_functions(module);
        let body_nodes = module
            .functions
            .iter()
            .map(|f| count_nodes(&f.body))
            .collect();
        let next_local = ce_inline::max_local_id_in_module(module).saturating_add(1);
        Self {
            module,
            original_len,
            new_lambdas: Vec::new(),
            recursive,
            tail_groups,
            current_fn: 0,
            body_nodes,
            options,
            next_local,
            changed: false,
        }
    }

    fn types(&self) -> TypeContext<'_> {
        self.module.types()
    }

    fn fresh_local_id(&mut self) -> usize {
        let id = self.next_local;
        self.next_local = self.next_local.saturating_add(1);
        id
    }

    fn func(&self, id: usize) -> Option<&CheckedFunction> {
        if id < self.original_len {
            self.module.functions.get(id)
        } else {
            self.new_lambdas.get(id - self.original_len)
        }
    }

    fn is_recursive(&self, id: usize) -> bool {
        self.recursive.get(id).copied().unwrap_or(false)
    }

    fn tail_group(&self, id: usize) -> usize {
        self.tail_groups.get(id).copied().unwrap_or(id)
    }

    fn func_nodes(&self, id: usize) -> usize {
        if id < self.original_len {
            self.body_nodes[id]
        } else {
            self.new_lambdas
                .get(id - self.original_len)
                .map_or(usize::MAX, |f| count_nodes(&f.body))
        }
    }

    fn simplify_function(&mut self, id: usize) -> Option<TypedExpr> {
        self.current_fn = id;
        let func = &self.module.functions[id];
        let base_nodes = self.body_nodes[id];
        let saved_lambdas = self.new_lambdas.len();
        let base_mutated = call_specialization::mutated_locals(func);
        let mut state = FnState::new(base_mutated.clone(), base_nodes, false);
        let body = self.rewrite(func.body.clone(), &mut state);
        if !state.used_fields.is_empty() && has_field_violation(&body, &state.used_fields) {
            // Discard this function's rewrite and retry once without field path tracking.
            self.new_lambdas.truncate(saved_lambdas);
            let mut retry_state = FnState::new(base_mutated, base_nodes, true);
            let retried = self.rewrite(func.body.clone(), &mut retry_state);
            if retry_state.changed {
                self.changed = true;
                return Some(retried);
            }
            return None;
        }
        if state.changed {
            self.changed = true;
            Some(body)
        } else {
            None
        }
    }

    fn is_known_fn_allowed(&self, id: usize) -> bool {
        if self.tail_group(id) == self.tail_group(self.current_fn) {
            return false;
        }
        let Some(f) = self.func(id) else {
            return false;
        };
        !f.is_once && !f.owned_captures
    }

    fn can_inline_function(&self, id: usize, max_nodes: usize) -> bool {
        if self.is_recursive(id) {
            return false;
        }
        let Some(f) = self.func(id) else {
            return false;
        };
        if f.module.starts_with('$') && f.module != "$lambda" {
            return false;
        }
        if f.origin.inline == Some(InlineHint::Never) || f.origin.cold || f.origin.cpu != 0 {
            return false;
        }
        if !f.contracts.is_empty()
            || f.region_sources.is_some()
            || f.region_slots.is_some()
            || !f.callback_contracts.is_empty()
        {
            return false;
        }
        if f.is_once || f.owned_captures {
            return false;
        }
        if self.options.traps && inherits_trap_span(f) {
            return false;
        }
        if f.origin.module == ModuleOrigin::Std && is_emitter_recognised(f) {
            return false;
        }
        if cpu_kernel(f).is_some() {
            return false;
        }
        if matches!(
            f.body.kind,
            TypedExprKind::HostCall(..) | TypedExprKind::DynDispatch { .. } | TypedExprKind::Error
        ) {
            return false;
        }
        if body_blocks_inline(&f.body) {
            return false;
        }
        self.func_nodes(id) <= max_nodes
    }

    fn is_atom(&self, expr: &TypedExpr, state: &FnState) -> Option<Atom> {
        let types = self.types();
        if expr.ty.needs_drop(&types) {
            return None;
        }
        match &expr.kind {
            TypedExprKind::Int(v) => Some(Atom::Int(*v, expr.ty.clone(), expr.span)),
            TypedExprKind::Float(v) => Some(Atom::Float(v.clone(), expr.ty.clone(), expr.span)),
            TypedExprKind::Bool(v) => Some(Atom::Bool(*v, expr.span)),
            TypedExprKind::Unit => Some(Atom::Unit(expr.span)),
            TypedExprKind::Local(id) if !state.mutated.contains(id) => {
                Some(Atom::Local(*id, expr.ty.clone(), expr.span))
            }
            _ => None,
        }
    }

    fn is_pure_binding_init(&self, expr: &TypedExpr, state: &FnState) -> bool {
        let types = self.types();
        match &expr.kind {
            TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Unit
            | TypedExprKind::Function(FunctionRef::User(_)) => true,
            TypedExprKind::Local(id) => {
                !state.mutated.contains(id)
                    && (!expr.ty.needs_drop(&types) || state.env_known.contains_key(id))
            }
            TypedExprKind::Closure(id, caps) => {
                self.is_known_fn_allowed(*id)
                    && caps.iter().all(|c| self.is_pure_binding_init(c, state))
            }
            TypedExprKind::Borrow(inner, false)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::Cast(inner) => self.is_pure_binding_init(inner, state),
            TypedExprKind::Record(fields) => {
                !expr.ty.needs_drop(&types)
                    && fields
                        .iter()
                        .all(|(_, e)| self.is_pure_binding_init(e, state))
            }
            TypedExprKind::Tuple(items) => {
                !expr.ty.needs_drop(&types)
                    && items.iter().all(|e| self.is_pure_binding_init(e, state))
            }
            TypedExprKind::Call(callee, args) => {
                if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind
                    && let Some(f) = self.func(id)
                    && args.len() < f.parameters.len()
                    && self.is_known_fn_allowed(id)
                {
                    return args.iter().all(|a| self.is_pure_binding_init(a, state));
                }
                false
            }
            TypedExprKind::Block { bindings, result } => {
                bindings
                    .iter()
                    .all(|(l, e)| !l.mutable && self.is_pure_binding_init(e, state))
                    && self.is_pure_binding_init(result, state)
            }
            _ => false,
        }
    }

    fn peel_known_wrappers<'e>(
        &self,
        mut expr: &'e TypedExpr,
    ) -> (&'e TypedExpr, bool, Type, Span) {
        let outer_ty = expr.ty.clone();
        let outer_span = expr.span;
        let borrowed = matches!(outer_ty, Type::Reference(_, false));
        loop {
            match &expr.kind {
                TypedExprKind::Borrow(inner, false)
                | TypedExprKind::BorrowOperand(inner)
                | TypedExprKind::ReferenceOperand(inner) => {
                    expr = inner;
                }
                TypedExprKind::Dereference(inner) => {
                    expr = inner;
                }
                TypedExprKind::Cast(value) => {
                    if let (Type::Function(from, from_res), Type::Function(to, to_res)) =
                        (&value.ty, &expr.ty)
                        && from.types == to.types
                        && from_res == to_res
                        && (0..from.len()).all(|i| from.convention(i) == to.convention(i))
                    {
                        expr = value;
                    } else {
                        break;
                    }
                }
                TypedExprKind::Call(callee, args) if args.len() == 1 => {
                    if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind
                        && id < self.original_len
                        && call_specialization::is_identity(&self.module.functions[id])
                    {
                        expr = &args[0];
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        (expr, borrowed, outer_ty, outer_span)
    }

    fn extract_known(&self, expr: &TypedExpr, state: &mut FnState) -> Option<Known> {
        let (inner, borrowed, outer_ty, outer_span) = self.peel_known_wrappers(expr);
        if !is_fn_or_ref_fn(&outer_ty) {
            return None;
        }
        match &inner.kind {
            TypedExprKind::Local(id) => {
                let known = state.env_known.get(id)?.clone();
                Some(known.with_outer_ty(outer_ty, outer_span, borrowed))
            }
            TypedExprKind::Function(FunctionRef::User(id)) => {
                if !self.is_known_fn_allowed(*id) {
                    return None;
                }
                Some(Known {
                    function: *id,
                    bound: Vec::new(),
                    borrowed,
                    ty: outer_ty,
                    span: outer_span,
                })
            }
            TypedExprKind::Closure(id, caps) => {
                if !self.is_known_fn_allowed(*id) {
                    return None;
                }
                let f = self.func(*id)?;
                if caps.len() != f.capture_count || caps.len() > f.parameters.len() {
                    return None;
                }
                let mut bound = Vec::with_capacity(caps.len());
                for (param, cap) in f.parameters[..caps.len()].iter().zip(caps) {
                    bound.push(self.extract_known_arg(param, cap, state)?);
                }
                Some(Known {
                    function: *id,
                    bound,
                    borrowed,
                    ty: outer_ty,
                    span: outer_span,
                })
            }
            TypedExprKind::Call(callee, args) => {
                let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
                    return None;
                };
                if !self.is_known_fn_allowed(id) {
                    return None;
                }
                let f = self.func(id)?;
                if args.len() >= f.parameters.len() {
                    return None;
                }
                let mut bound = Vec::with_capacity(args.len());
                for (param, arg) in f.parameters[..args.len()].iter().zip(args) {
                    bound.push(self.extract_known_arg(param, arg, state)?);
                }
                Some(Known {
                    function: id,
                    bound,
                    borrowed,
                    ty: outer_ty,
                    span: outer_span,
                })
            }
            _ => {
                if !state.disable_field_tracking
                    && let Some((id, path)) = field_place_path(inner)
                    && !path.is_empty()
                    && let Some(known) = state.env_fields.get(&(id, path.clone())).cloned()
                {
                    state.used_fields.insert((id, path));
                    return Some(known.with_outer_ty(outer_ty, outer_span, borrowed));
                }
                None
            }
        }
    }

    fn extract_known_arg(
        &self,
        param: &Local,
        arg: &TypedExpr,
        state: &mut FnState,
    ) -> Option<KnownArg> {
        if param.mutable {
            return None;
        }
        let types = self.types();
        if is_fn_or_ref_fn(&param.ty)
            && let Some(k) = self.extract_known(arg, state)
            && !k.borrowed
        {
            return Some(KnownArg::Known(k));
        }
        if !param.ty.needs_drop(&types)
            && let Some(atom) = self.is_atom(arg, state)
        {
            return Some(KnownArg::Atom(atom));
        }
        None
    }

    /// Rule B: extracts a `Known` from `expr`, peeking through a `Block` when either:
    /// - its bindings are all pure and no leaf references them (so Rule F can drop them), or
    /// - its bindings are all `!needs_drop` and `allow_hoist` is true, returning the bindings to
    ///   hoist into the caller's binding list in exact evaluation order.
    fn extract_known_with_block(
        &self,
        expr: &TypedExpr,
        state: &mut FnState,
        allow_hoist: bool,
    ) -> Option<(Vec<(Local, TypedExpr)>, Known)> {
        if let Some(k) = self.extract_known(expr, state) {
            return Some((Vec::new(), k));
        }
        let TypedExprKind::Block { bindings, result } = &expr.kind else {
            return None;
        };
        let types = self.types();
        let all_non_drop = bindings.iter().all(|(l, _)| !l.ty.needs_drop(&types));
        let all_pure = bindings
            .iter()
            .all(|(l, init)| !l.mutable && self.is_pure_binding_init(init, state));
        let mut local_ids = BTreeSet::new();
        let mut saved_known = Vec::new();
        let mut saved_mut = Vec::new();
        let mut ok = true;
        for (local, init) in bindings {
            local_ids.insert(local.id);
            if local.mutable && state.mutated.insert(local.id) {
                saved_mut.push(local.id);
            }
            if !local.mutable && !state.mutated.contains(&local.id) {
                if let Some(k) = self.extract_known(init, state) {
                    let prev = state.env_known.insert(local.id, k);
                    saved_known.push((local.id, prev));
                }
            } else if !all_hoistable_check(all_non_drop, allow_hoist) {
                ok = false;
                break;
            }
        }
        let extracted = if ok {
            self.extract_known_with_block(result, state, allow_hoist && all_non_drop)
        } else {
            None
        };
        for (id, prev) in saved_known.into_iter().rev() {
            match prev {
                Some(k) => {
                    state.env_known.insert(id, k);
                }
                None => {
                    state.env_known.remove(&id);
                }
            }
        }
        for id in saved_mut {
            state.mutated.remove(&id);
        }
        let (mut inner_hoist, known) = extracted?;
        let mentions_block_local = known.mentions_any(&local_ids);
        if !mentions_block_local && all_pure && inner_hoist.is_empty() {
            return Some((Vec::new(), known));
        }
        if allow_hoist && all_non_drop {
            let mut hoisted = Vec::with_capacity(bindings.len() + inner_hoist.len());
            hoisted.extend(bindings.iter().cloned());
            hoisted.append(&mut inner_hoist);
            return Some((hoisted, known));
        }
        None
    }

    fn materialize_unborrowed(&self, known: &Known) -> TypedExpr {
        self.materialize(&Known {
            borrowed: false,
            ty: match &known.ty {
                Type::Reference(inner, false) => (**inner).clone(),
                other => other.clone(),
            },
            ..known.clone()
        })
    }

    fn materialize(&self, known: &Known) -> TypedExpr {
        debug_assert_eq!(
            known.borrowed,
            matches!(known.ty, Type::Reference(_, false)),
            "Known::borrowed must match Known::ty"
        );
        let f = self
            .func(known.function)
            .expect("known function must exist");
        let inner_ty = if known.borrowed {
            match &known.ty {
                Type::Reference(inner, false) => (**inner).clone(),
                _ => fn_type_after(f, known.bound.len()),
            }
        } else {
            known.ty.clone()
        };
        let inner_expr = if known.bound.is_empty() {
            if f.module == "$lambda" && f.capture_count == 0 {
                TypedExpr {
                    kind: TypedExprKind::Closure(known.function, Vec::new()),
                    ty: inner_ty,
                    span: known.span,
                }
            } else {
                TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::User(known.function)),
                    ty: inner_ty,
                    span: known.span,
                }
            }
        } else {
            let args: Vec<TypedExpr> = known
                .bound
                .iter()
                .map(|arg| match arg {
                    KnownArg::Atom(atom) => atom.to_expr(),
                    KnownArg::Known(k) => self.materialize(k),
                })
                .collect();
            if f.module == "$lambda" {
                let cc = f.capture_count;
                if args.len() == cc {
                    TypedExpr {
                        kind: TypedExprKind::Closure(known.function, args),
                        ty: inner_ty,
                        span: known.span,
                    }
                } else {
                    let cap_args = args[..cc].to_vec();
                    let rest_args = args[cc..].to_vec();
                    let closure_ty = fn_type_after(f, cc);
                    let closure = TypedExpr {
                        kind: TypedExprKind::Closure(known.function, cap_args),
                        ty: closure_ty,
                        span: known.span,
                    };
                    TypedExpr {
                        kind: TypedExprKind::Call(Box::new(closure), rest_args),
                        ty: inner_ty,
                        span: known.span,
                    }
                }
            } else {
                let callee_ty = fn_type_after(f, 0);
                let callee = TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::User(known.function)),
                    ty: callee_ty,
                    span: known.span,
                };
                TypedExpr {
                    kind: TypedExprKind::Call(Box::new(callee), args),
                    ty: inner_ty,
                    span: known.span,
                }
            }
        };
        if known.borrowed {
            TypedExpr {
                kind: TypedExprKind::BorrowOperand(Box::new(inner_expr)),
                ty: known.ty.clone(),
                span: known.span,
            }
        } else {
            inner_expr
        }
    }

    fn rewrite(&mut self, expr: TypedExpr, state: &mut FnState) -> TypedExpr {
        let in_scrutinee = std::mem::replace(&mut state.in_match_scrutinee, false);
        if state.budget_exhausted || state.depth_limit_reached() {
            return if state.env_subst.is_empty() {
                expr
            } else {
                apply_subst_only(expr, &state.env_subst)
            };
        }
        match expr.kind {
            TypedExprKind::Local(id) => self.rewrite_local(id, expr.ty, expr.span, state),
            TypedExprKind::Dereference(inner) => {
                let rewritten_inner = self.rewrite(*inner, state);
                // Rule D kind 3/5: Dereference(Borrow(place, _)) -> place.
                if let TypedExprKind::Borrow(ref place, _) = rewritten_inner.kind
                    && place.ty == expr.ty
                    && place.is_place()
                {
                    state.changed = true;
                    return (**place).clone();
                }
                TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(rewritten_inner)),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Assign(place, value) => {
                let rewritten_place = self.rewrite_place(*place, state);
                let rewritten_value = self.rewrite(*value, state);
                TypedExpr {
                    kind: TypedExprKind::Assign(
                        Box::new(rewritten_place),
                        Box::new(rewritten_value),
                    ),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Borrow(place, is_mut) => {
                let rewritten_place = self.rewrite_place(*place, state);
                TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(rewritten_place), is_mut),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Block { bindings, result } => {
                self.rewrite_block(bindings, *result, expr.ty, expr.span, in_scrutinee, state)
            }
            TypedExprKind::Match(matched) => {
                self.rewrite_match(*matched, expr.ty, expr.span, state)
            }
            TypedExprKind::Closure(id, caps) => {
                self.rewrite_closure(id, caps, expr.ty, expr.span, state)
            }
            TypedExprKind::Call(callee, args) => {
                self.rewrite_call(*callee, args, expr.ty, expr.span, in_scrutinee, state)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                self.rewrite_pipe(*lhs, *rhs, expr.ty, expr.span, in_scrutinee, state)
            }
            TypedExprKind::Try(mut handled) => {
                let outer = state.caught;
                state.depth += 1;
                state.caught = true;
                handled.body = self.rewrite(handled.body, state);
                state.caught = if handled.finally.is_some() {
                    true
                } else {
                    outer
                };
                handled.handler = self.rewrite(handled.handler, state);
                if let Some(finally) = handled.finally.take() {
                    state.caught = outer;
                    handled.finally = Some(self.rewrite(finally, state));
                }
                state.depth -= 1;
                state.caught = outer;
                TypedExpr {
                    kind: TypedExprKind::Try(handled),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            _ => {
                let mut rebuilt = TypedExpr {
                    kind: expr.kind,
                    ty: expr.ty,
                    span: expr.span,
                };
                if !state.disable_field_tracking
                    && let Some((id, path)) = field_place_path(&rebuilt)
                    && !path.is_empty()
                    && let Some(known) = state.env_fields.get(&(id, path.clone())).cloned()
                {
                    state.used_fields.insert((id, path));
                    if known.bound.is_empty()
                        && !known.borrowed
                        && !matches!(known.ty, Type::Reference(_, false))
                        && !matches!(rebuilt.ty, Type::Reference(_, false))
                    {
                        state.changed = true;
                        return self.materialize(&known.with_outer_ty(
                            rebuilt.ty,
                            rebuilt.span,
                            false,
                        ));
                    }
                }
                let _ = rebuilt.try_for_each_child_mut(&mut |child| {
                    let placeholder = TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span: child.span,
                    };
                    let taken = std::mem::replace(child, placeholder);
                    state.depth += 1;
                    *child = self.rewrite(taken, state);
                    state.depth -= 1;
                    Ok(())
                });
                rebuilt
            }
        }
    }

    fn rewrite_place(&mut self, expr: TypedExpr, state: &mut FnState) -> TypedExpr {
        if state.budget_exhausted || state.depth_limit_reached() {
            return if state.env_subst.is_empty() {
                expr
            } else {
                apply_subst_only(expr, &state.env_subst)
            };
        }
        match expr.kind {
            TypedExprKind::Local(id) => {
                if let Some(subst) = state.env_subst.get(&id)
                    && matches!(subst.kind, TypedExprKind::Local(_))
                {
                    state.changed = true;
                    return TypedExpr {
                        span: expr.span,
                        ..subst.clone()
                    };
                }
                if let Some(entry) = state.pending_mat.get_mut(&id) {
                    entry.1 = true;
                }
                TypedExpr {
                    kind: TypedExprKind::Local(id),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Dereference(inner) => {
                if let TypedExprKind::Local(id) = inner.kind
                    && let Some(TypedExpr {
                        kind: TypedExprKind::Borrow(place, _),
                        ..
                    }) = state.env_subst.get(&id)
                    && place.ty == expr.ty
                    && place.is_place()
                {
                    state.changed = true;
                    return (**place).clone();
                }
                state.depth += 1;
                let rewritten_inner = self.rewrite(*inner, state);
                state.depth -= 1;
                if let TypedExprKind::Borrow(ref place, _) = rewritten_inner.kind
                    && place.ty == expr.ty
                    && place.is_place()
                {
                    state.changed = true;
                    return (**place).clone();
                }
                TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(rewritten_inner)),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Field(base, idx) => {
                state.depth += 1;
                let rewritten_base = self.rewrite_place(*base, state);
                state.depth -= 1;
                TypedExpr {
                    kind: TypedExprKind::Field(Box::new(rewritten_base), idx),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::Index(base, idx) => {
                state.depth += 1;
                let rewritten_base = self.rewrite_place(*base, state);
                let rewritten_idx = self.rewrite(*idx, state);
                state.depth -= 1;
                TypedExpr {
                    kind: TypedExprKind::Index(Box::new(rewritten_base), Box::new(rewritten_idx)),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::ReferenceOperand(inner) => {
                state.depth += 1;
                let rewritten_inner = self.rewrite_place(*inner, state);
                state.depth -= 1;
                TypedExpr {
                    kind: TypedExprKind::ReferenceOperand(Box::new(rewritten_inner)),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::UnionPayload { value, case_id } => {
                state.depth += 1;
                let rewritten_value = self.rewrite_place(*value, state);
                state.depth -= 1;
                TypedExpr {
                    kind: TypedExprKind::UnionPayload {
                        value: Box::new(rewritten_value),
                        case_id,
                    },
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            TypedExprKind::ListTail(inner, offset) => {
                state.depth += 1;
                let rewritten_inner = self.rewrite_place(*inner, state);
                state.depth -= 1;
                TypedExpr {
                    kind: TypedExprKind::ListTail(Box::new(rewritten_inner), offset),
                    ty: expr.ty,
                    span: expr.span,
                }
            }
            _ => self.rewrite(expr, state),
        }
    }

    fn rewrite_local(&mut self, id: usize, ty: Type, span: Span, state: &mut FnState) -> TypedExpr {
        if let Some(subst) = state.env_subst.get(&id).cloned() {
            state.changed = true;
            return TypedExpr { span, ..subst };
        }
        if let Some(known) = state.env_known.get(&id).cloned() {
            if known.bound.is_empty()
                && !known.borrowed
                && !matches!(known.ty, Type::Reference(_, false))
                && !matches!(ty, Type::Reference(_, false))
            {
                state.changed = true;
                return self.materialize(&known.with_outer_ty(ty, span, false));
            }
            if let Some(entry) = state.pending_mat.get_mut(&id) {
                entry.1 = true;
            }
        }
        TypedExpr {
            kind: TypedExprKind::Local(id),
            ty,
            span,
        }
    }

    fn rewrite_block(
        &mut self,
        bindings: Vec<(Local, TypedExpr)>,
        result: TypedExpr,
        ty: Type,
        span: Span,
        in_scrutinee: bool,
        state: &mut FnState,
    ) -> TypedExpr {
        let mut saved_known: Vec<(usize, Option<Known>)> = Vec::new();
        let mut saved_ctors: Vec<(usize, Option<usize>)> = Vec::new();
        let mut saved_ctor_tails: Vec<(usize, bool)> = Vec::new();
        let mut saved_fields: Vec<SavedFieldEntry> = Vec::new();
        let mut saved_mut: Vec<usize> = Vec::new();
        let mut new_bindings: Vec<(Local, TypedExpr)> = Vec::with_capacity(bindings.len());

        for (local, init) in bindings {
            let mut rewritten_init = self.rewrite(init, state);
            if local.mutable && state.mutated.insert(local.id) {
                saved_mut.push(local.id);
            }
            if !local.mutable && !state.mutated.contains(&local.id) {
                let allow_hoist = !(local.provenance == crate::syntax::Provenance::Generated
                    && local.name == "$contract.result"
                    && ce_inline::expr_contains_return(&rewritten_init));
                if let Some((hoisted, known)) =
                    self.extract_known_with_block(&rewritten_init, state, allow_hoist)
                {
                    if !hoisted.is_empty() && !known.borrowed {
                        state.changed = true;
                        for (h_local, h_init) in hoisted {
                            if h_local.mutable && state.mutated.insert(h_local.id) {
                                saved_mut.push(h_local.id);
                            }
                            if !h_local.mutable
                                && !state.mutated.contains(&h_local.id)
                                && let Some(hk) = self.extract_known(&h_init, state)
                            {
                                let prev = state.env_known.insert(h_local.id, hk);
                                saved_known.push((h_local.id, prev));
                            }
                            new_bindings.push((h_local, h_init));
                        }
                        rewritten_init = self.materialize(&known);
                    }
                    let prev = state.env_known.insert(local.id, known);
                    saved_known.push((local.id, prev));
                }
                if !local.ty.needs_drop(&self.module.types()) {
                    let init_inner = unwrap_empty_block(&rewritten_init);
                    if let TypedExprKind::Construct { case_id, .. } = init_inner.kind {
                        let prev = state.env_ctors.insert(local.id, case_id);
                        saved_ctors.push((local.id, prev));
                    } else {
                        let mut tail = init_inner;
                        while let TypedExprKind::Block { result, .. } = &tail.kind {
                            tail = unwrap_empty_block(result);
                        }
                        if matches!(
                            tail.kind,
                            TypedExprKind::If { .. } | TypedExprKind::Match(_)
                        ) && self.all_tails_are_construct_or_trigger4(tail)
                        {
                            let existed = !state.env_ctor_tails.insert(local.id);
                            saved_ctor_tails.push((local.id, existed));
                        }
                    }
                }
            }
            if !state.disable_field_tracking {
                self.record_field_knowns(local.id, &rewritten_init, state, &mut saved_fields);
            }
            new_bindings.push((local, rewritten_init));
        }

        state.in_match_scrutinee = in_scrutinee;
        let mut rewritten_result = self.rewrite(result, state);

        // Restore block-local environments AFTER Rule F cleanup so `is_pure_binding_init` sees them.
        let had_bindings = !new_bindings.is_empty();
        let mut live = BTreeSet::new();
        collect_locals(&rewritten_result, &mut live);
        let mut kept_rev: Vec<(Local, TypedExpr)> = Vec::with_capacity(new_bindings.len());
        for (local, init) in new_bindings.into_iter().rev() {
            if !local.mutable
                && !live.contains(&local.id)
                && self.is_pure_binding_init(&init, state)
            {
                state.changed = true;
                continue;
            }
            collect_locals(&init, &mut live);
            kept_rev.push((local, init));
        }
        kept_rev.reverse();
        let mut kept = kept_rev;

        // Phase 2 Rule F: forward a trailing immutable `!needs_drop` binding directly into a
        // following `match` scrutinee when unused elsewhere, then retry Rules G/H (and trigger 4).
        rewritten_result = self.fold_rule_f_block_match(&mut kept, rewritten_result, state);

        for (id, existed) in saved_ctor_tails.into_iter().rev() {
            if !existed {
                state.env_ctor_tails.remove(&id);
            }
        }
        for (id, prev) in saved_ctors.into_iter().rev() {
            match prev {
                Some(c) => {
                    state.env_ctors.insert(id, c);
                }
                None => {
                    state.env_ctors.remove(&id);
                }
            }
        }
        for (id, prev) in saved_known.into_iter().rev() {
            match prev {
                Some(k) => {
                    state.env_known.insert(id, k);
                }
                None => {
                    state.env_known.remove(&id);
                }
            }
        }
        for (key, prev) in saved_fields.into_iter().rev() {
            match prev {
                Some(k) => {
                    state.env_fields.insert(key, k);
                }
                None => {
                    state.env_fields.remove(&key);
                }
            }
        }
        for id in saved_mut {
            state.mutated.remove(&id);
        }

        if kept.is_empty() {
            if self.is_live_place(&rewritten_result, state)
                || self.owns_statement_temporary(&rewritten_result)
            {
                if had_bindings {
                    state.changed = true;
                }
                return TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: kept,
                        result: Box::new(rewritten_result),
                    },
                    ty,
                    span,
                };
            }
            state.changed = true;
            return rewritten_result;
        }
        if kept.len() == 1
            && !kept[0].0.mutable
            && matches!(rewritten_result.kind, TypedExprKind::Local(id) if id == kept[0].0.id)
        {
            state.changed = true;
            return self.as_value(kept.pop().unwrap().1, state);
        }

        TypedExpr {
            kind: TypedExprKind::Block {
                bindings: kept,
                result: Box::new(rewritten_result),
            },
            ty,
            span,
        }
    }

    /// Whether placing `expr` in a position that distinguishes places from values
    /// would observe the underlying storage instead of the extracted/copied value.
    fn is_live_place(&self, expr: &TypedExpr, state: &FnState) -> bool {
        match field_place_path(expr) {
            Some((root, _)) => {
                state.mutated.contains(&root) || expr.ty.needs_drop(&self.module.types())
            }
            None => expr.is_place(),
        }
    }

    fn as_value(&self, expr: TypedExpr, state: &FnState) -> TypedExpr {
        if self.is_live_place(&expr, state) || self.owns_statement_temporary(&expr) {
            let ty = expr.ty.clone();
            let span = expr.span;
            TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: Vec::new(),
                    result: Box::new(expr),
                },
                ty,
                span,
            }
        } else {
            expr
        }
    }

    fn is_guardless_non_drop_match(&self, matched: &TypedMatch) -> bool {
        !matched.value.ty.needs_drop(&self.module.types())
            && matched.arms.iter().all(|arm| {
                arm.guard.is_none()
                    && arm.alternatives.iter().all(|alt| {
                        alt.steps
                            .iter()
                            .all(|step| is_effect_free_pattern_expr(step.expression()))
                            && alt
                                .bindings
                                .iter()
                                .all(|(_, expr)| is_effect_free_pattern_expr(expr))
                    })
            })
    }

    fn fold_rule_f_block_match(
        &mut self,
        kept: &mut Vec<(Local, TypedExpr)>,
        rewritten_result: TypedExpr,
        state: &mut FnState,
    ) -> TypedExpr {
        let Some((last_local, last_init)) = kept.last() else {
            return rewritten_result;
        };
        let last_id = last_local.id;
        if last_local.mutable || last_local.ty.needs_drop(&self.module.types()) {
            return rewritten_result;
        }
        let init_is_live_place = self.is_live_place(last_init, state);
        let init_lends_temp = self.owns_statement_temporary(last_init);
        let direct_match = matches!(
            &rewritten_result.kind,
            TypedExprKind::Match(m)
                if matches!(m.value.kind, TypedExprKind::Local(id) if id == last_id)
                    && !match_arms_mention_local(&m.arms, last_id)
                    && m.local.id != last_id
                    && !init_lends_temp
                    && (!init_is_live_place || self.is_guardless_non_drop_match(m))
        );
        if direct_match {
            let (_, last_init) = kept.pop().unwrap();
            let TypedExprKind::Match(mut m) = rewritten_result.kind else {
                unreachable!()
            };
            state.changed = true;
            let forwarded_call = is_call_or_pipe_tail(&last_init);
            *m.value = if forwarded_call && is_union_tag_match_shape(&m) {
                state.in_match_scrutinee = true;
                self.rewrite(last_init, state)
            } else {
                last_init
            };
            return self.rewrite_match_after_value(
                *m,
                rewritten_result.ty,
                rewritten_result.span,
                state,
            );
        }
        if let TypedExprKind::Binary(op, lhs, rhs) = &rewritten_result.kind
            && !matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe)
            && self
                .is_atom(lhs, state)
                .is_some_and(|a| a.local_id() != Some(last_id))
            && matches!(
                &rhs.kind,
                TypedExprKind::Match(m)
                    if matches!(m.value.kind, TypedExprKind::Local(id) if id == last_id)
                        && !match_arms_mention_local(&m.arms, last_id)
                        && m.local.id != last_id
                        && !init_lends_temp
                        && (!init_is_live_place || self.is_guardless_non_drop_match(m))
            )
        {
            let (_, last_init) = kept.pop().unwrap();
            let TypedExprKind::Binary(op, lhs, rhs) = rewritten_result.kind else {
                unreachable!()
            };
            let TypedExprKind::Match(mut m) = rhs.kind else {
                unreachable!()
            };
            state.changed = true;
            let forwarded_call = is_call_or_pipe_tail(&last_init);
            *m.value = if forwarded_call && is_union_tag_match_shape(&m) {
                state.in_match_scrutinee = true;
                self.rewrite(last_init, state)
            } else {
                last_init
            };
            let new_rhs = self.rewrite_match_after_value(*m, rhs.ty, rhs.span, state);
            return TypedExpr {
                kind: TypedExprKind::Binary(op, lhs, Box::new(new_rhs)),
                ty: rewritten_result.ty,
                span: rewritten_result.span,
            };
        }
        rewritten_result
    }

    fn rewrite_match(
        &mut self,
        mut matched: TypedMatch,
        ty: Type,
        span: Span,
        state: &mut FnState,
    ) -> TypedExpr {
        let union_tag_match = is_union_tag_match_shape(&matched);
        state.in_match_scrutinee = union_tag_match;
        state.depth += 1;
        *matched.value = self.rewrite(*matched.value, state);
        state.depth -= 1;
        self.rewrite_match_after_value(matched, ty, span, state)
    }

    fn rewrite_match_after_value(
        &mut self,
        mut matched: TypedMatch,
        ty: Type,
        span: Span,
        state: &mut FnState,
    ) -> TypedExpr {
        // Rule G: if the scrutinee is a Block whose bindings are all `!needs_drop`, hoist them out.
        if let TypedExprKind::Block { bindings, result } = matched.value.kind.clone()
            && bindings
                .iter()
                .all(|(l, _)| !l.ty.needs_drop(&self.module.types()))
            && !self.owns_statement_temporary(&result)
            && (!self.is_live_place(&result, state) || self.is_guardless_non_drop_match(&matched))
        {
            state.changed = true;
            let mut saved_known: Vec<(usize, Option<Known>)> = Vec::new();
            let mut saved_ctors: Vec<(usize, Option<usize>)> = Vec::new();
            let mut saved_mut: Vec<usize> = Vec::new();
            for (local, init) in &bindings {
                if local.mutable && state.mutated.insert(local.id) {
                    saved_mut.push(local.id);
                }
                if !local.mutable && !state.mutated.contains(&local.id) {
                    if let Some(k) = self.extract_known(init, state) {
                        saved_known.push((local.id, state.env_known.insert(local.id, k)));
                    }
                    if !local.ty.needs_drop(&self.module.types())
                        && let TypedExprKind::Construct { case_id, .. } =
                            unwrap_empty_block(init).kind
                    {
                        saved_ctors.push((local.id, state.env_ctors.insert(local.id, case_id)));
                    }
                }
            }
            *matched.value = *result;
            let inner = self.rewrite_match_after_value(matched, ty, span, state);
            for (id, prev) in saved_ctors.into_iter().rev() {
                match prev {
                    Some(c) => {
                        state.env_ctors.insert(id, c);
                    }
                    None => {
                        state.env_ctors.remove(&id);
                    }
                }
            }
            for (id, prev) in saved_known.into_iter().rev() {
                match prev {
                    Some(k) => {
                        state.env_known.insert(id, k);
                    }
                    None => {
                        state.env_known.remove(&id);
                    }
                }
            }
            for id in saved_mut {
                state.mutated.remove(&id);
            }
            return wrap_bindings(bindings, inner, span);
        }

        // Rule G: known constructor literal in scrutinee position.
        if let Some(simplified) = self.try_rule_g_construct(&matched, &ty, span, state) {
            return simplified;
        }

        // Rule G: known constructor local (`!needs_drop`) in scrutinee position.
        if let TypedExprKind::Local(id) = matched.value.kind
            && let Some(&case_id) = state.env_ctors.get(&id)
            && let Some(selected_idx) =
                select_simple_union_arm(matched.local.id, &matched.arms, case_id)
            && matched.arms.len() > 1
        {
            state.changed = true;
            let mut arm = matched.arms.swap_remove(selected_idx);
            self.rewrite_match_arm(&mut arm, state);
            matched.arms = vec![arm];
            return TypedExpr {
                kind: TypedExprKind::Match(Box::new(matched)),
                ty,
                span,
            };
        }

        // Rule H: push union-tag match into tails of an `If` / `Match` scrutinee.
        if let Some(pushed) = self.try_rule_h(&matched, &ty, span, state) {
            return pushed;
        }

        for arm in &mut matched.arms {
            self.rewrite_match_arm(arm, state);
        }
        TypedExpr {
            kind: TypedExprKind::Match(Box::new(matched)),
            ty,
            span,
        }
    }

    fn rewrite_match_arm(&mut self, arm: &mut TypedMatchArm, state: &mut FnState) {
        for alt in &mut arm.alternatives {
            for step in &mut alt.steps {
                let expr = step.expression_mut();
                let placeholder = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Unit,
                    span: expr.span,
                };
                let taken = std::mem::replace(expr, placeholder);
                state.depth += 1;
                *expr = self.rewrite(taken, state);
                state.depth -= 1;
            }
            for (_, proj) in &mut alt.bindings {
                let placeholder = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Unit,
                    span: proj.span,
                };
                let taken = std::mem::replace(proj, placeholder);
                state.depth += 1;
                *proj = self.rewrite(taken, state);
                state.depth -= 1;
            }
        }
        if let Some(guard) = &mut arm.guard {
            let placeholder = TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: guard.span,
            };
            let taken = std::mem::replace(guard, placeholder);
            state.depth += 1;
            *guard = self.rewrite(taken, state);
            state.depth -= 1;
        }
        let placeholder = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::Unit,
            span: arm.body.span,
        };
        let taken = std::mem::replace(&mut arm.body, placeholder);
        state.depth += 1;
        arm.body = self.rewrite(taken, state);
        state.depth -= 1;
    }

    /// Whether `expr` creates a shared-borrow temporary whose lifetime belongs to the enclosing
    /// statement and therefore must not move into a shorter `let` binding, escape its evaluation
    /// unit, or be reordered.
    fn owns_statement_temporary(&self, expr: &TypedExpr) -> bool {
        lends_temporary(self.module, expr, &self.module.types())
    }

    fn try_rule_g_construct(
        &mut self,
        matched: &TypedMatch,
        ty: &Type,
        span: Span,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let TypedExprKind::Construct {
            case_id, payload, ..
        } = &matched.value.kind
        else {
            return None;
        };
        if matched.value.ty.has_user_drop(&self.module.types()) {
            return None;
        }
        let selected_idx = select_simple_union_arm(matched.local.id, &matched.arms, *case_id)?;
        let arm = &matched.arms[selected_idx];
        let alt = &arm.alternatives[0];
        let m_id = matched.local.id;
        let body_mentions_m = expr_mentions_local(&arm.body, m_id);
        let leaves = arm.body.ty != *ty;
        let payload_owns_temp = payload
            .as_deref()
            .is_some_and(|p| self.owns_statement_temporary(p));

        if !leaves && !payload_owns_temp && alt.bindings.is_empty() && !body_mentions_m {
            let types = self.module.types();
            // GB91 (B1): a recursive union drops non-child fields in declaration order and
            // children in reverse order, whereas a `$payload` tuple drops fields in declaration
            // order. Keep the match when the payload's drop can execute user-visible code.
            if types.recursive(&matched.value.ty)
                && payload
                    .as_deref()
                    .is_some_and(|p| p.ty.drop_runs_code(&types))
            {
                return None;
            }
            state.changed = true;
            let mut body = arm.body.clone();
            state.depth += 1;
            body = self.rewrite(body, state);
            state.depth -= 1;
            let Some(payload_expr) = payload else {
                let mut res = self.as_value(body, state);
                res.ty = ty.clone();
                return Some(res);
            };
            let p_ty = payload_expr.ty.clone();
            let p_span = payload_expr.span;
            if !p_ty.needs_drop(&self.module.types())
                && self.is_pure_binding_init(payload_expr, state)
            {
                let mut res = self.as_value(body, state);
                res.ty = ty.clone();
                return Some(res);
            }
            let fresh = self.fresh_local_id();
            let tmp = Local {
                id: fresh,
                ty: p_ty,
                name: format!("$payload_{fresh}"),
                mutable: false,
                span: p_span,
                provenance: Provenance::Generated,
            };
            return Some(TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: vec![(tmp, (**payload_expr).clone())],
                    result: Box::new(body),
                },
                ty: ty.clone(),
                span,
            });
        }

        if !leaves
            && !payload_owns_temp
            && alt.bindings.len() == 1
            && !body_mentions_m
            && let Some(payload_expr) = payload
            && let (binding, proj) = &alt.bindings[0]
            && matches!(
                &proj.kind,
                TypedExprKind::UnionPayload { value, case_id: pc }
                    if *pc == *case_id && matches!(value.kind, TypedExprKind::Local(id) if id == m_id)
            )
        {
            state.changed = true;
            let mut saved_known = None;
            let mut saved_ctor = None;
            let mut saved_mut = false;
            if binding.mutable && state.mutated.insert(binding.id) {
                saved_mut = true;
            }
            if !binding.mutable && !state.mutated.contains(&binding.id) {
                if let Some(k) = self.extract_known(payload_expr, state) {
                    saved_known = Some((binding.id, state.env_known.insert(binding.id, k)));
                }
                if !binding.ty.needs_drop(&self.module.types())
                    && let TypedExprKind::Construct {
                        case_id: inner_c, ..
                    } = unwrap_empty_block(payload_expr).kind
                {
                    saved_ctor = Some((binding.id, state.env_ctors.insert(binding.id, inner_c)));
                }
            }
            state.depth += 1;
            let body = self.rewrite(arm.body.clone(), state);
            state.depth -= 1;
            let unused_pure = !binding.mutable
                && !expr_mentions_local(&body, binding.id)
                && self.is_pure_binding_init(payload_expr, state);
            if let Some((id, prev)) = saved_ctor {
                match prev {
                    Some(c) => {
                        state.env_ctors.insert(id, c);
                    }
                    None => {
                        state.env_ctors.remove(&id);
                    }
                }
            }
            if let Some((id, prev)) = saved_known {
                match prev {
                    Some(k) => {
                        state.env_known.insert(id, k);
                    }
                    None => {
                        state.env_known.remove(&id);
                    }
                }
            }
            if saved_mut {
                state.mutated.remove(&binding.id);
            }
            if unused_pure {
                let mut res = self.as_value(body, state);
                res.ty = ty.clone();
                return Some(res);
            }
            return Some(TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: vec![(binding.clone(), (**payload_expr).clone())],
                    result: Box::new(body),
                },
                ty: ty.clone(),
                span,
            });
        }

        if leaves || matched.arms.len() > 1 {
            state.changed = true;
            let mut kept_arm = arm.clone();
            self.rewrite_match_arm(&mut kept_arm, state);
            return Some(TypedExpr {
                kind: TypedExprKind::Match(Box::new(TypedMatch {
                    local: matched.local.clone(),
                    value: matched.value.clone(),
                    arms: vec![kept_arm],
                })),
                ty: ty.clone(),
                span,
            });
        }
        None
    }

    fn try_rule_h(
        &mut self,
        matched: &TypedMatch,
        ty: &Type,
        span: Span,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        if state.budget_exhausted || state.depth_limit_reached() {
            return None;
        }
        let inner = unwrap_empty_block(&matched.value);
        if !matches!(
            inner.kind,
            TypedExprKind::If { .. } | TypedExprKind::Match(_)
        ) {
            return None;
        }
        if !matched
            .arms
            .iter()
            .all(|arm| is_simple_union_arm(matched.local.id, arm))
        {
            return None;
        }
        let types = self.module.types();
        let mut ctor_tails: Vec<usize> = Vec::new();
        let mut other_tails: usize = 0;
        if !inspect_rule_h_tails(
            self.module,
            &matched.value,
            &types,
            &mut ctor_tails,
            &mut other_tails,
        ) {
            return None;
        }
        if other_tails > 1 || ctor_tails.is_empty() {
            return None;
        }
        let mut arm_counts = vec![0usize; matched.arms.len()];
        for &c in &ctor_tails {
            let idx = select_simple_union_arm(matched.local.id, &matched.arms, c)?;
            arm_counts[idx] += 1;
        }
        if other_tails == 1 {
            for count in &mut arm_counts {
                *count += 1;
            }
        }
        let mut added = 0usize;
        for (idx, &count) in arm_counts.iter().enumerate() {
            if count >= 2 {
                let arm_nodes = count_nodes(&matched.arms[idx].body);
                if arm_nodes > DUPLICATE_ARM_NODES {
                    return None;
                }
                added = added.saturating_add(arm_nodes.saturating_mul(count - 1));
            }
        }
        if added > 0 && !state.can_add_nodes(added) {
            return None;
        }
        state.charge_nodes(added);
        state.changed = true;
        let mut used_arm = vec![false; matched.arms.len()];
        let rewritten = self.push_match_into_tails(
            (*matched.value).clone(),
            matched,
            ty,
            span,
            &mut used_arm,
            state,
        );
        Some(rewritten)
    }

    fn push_match_into_tails(
        &mut self,
        expr: TypedExpr,
        outer: &TypedMatch,
        outer_ty: &Type,
        outer_span: Span,
        used_arm: &mut [bool],
        state: &mut FnState,
    ) -> TypedExpr {
        match expr.kind {
            TypedExprKind::Block { bindings, result } => {
                let new_res = self
                    .push_match_into_tails(*result, outer, outer_ty, outer_span, used_arm, state);
                TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings,
                        result: Box::new(new_res),
                    },
                    ty: outer_ty.clone(),
                    span: expr.span,
                }
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let new_then = self.push_match_into_tails(
                    *then_branch,
                    outer,
                    outer_ty,
                    outer_span,
                    used_arm,
                    state,
                );
                let new_else = self.push_match_into_tails(
                    *else_branch,
                    outer,
                    outer_ty,
                    outer_span,
                    used_arm,
                    state,
                );
                TypedExpr {
                    kind: TypedExprKind::If {
                        condition,
                        then_branch: Box::new(new_then),
                        else_branch: Box::new(new_else),
                    },
                    ty: outer_ty.clone(),
                    span: expr.span,
                }
            }
            TypedExprKind::Match(mut inner_match) => {
                for arm in &mut inner_match.arms {
                    let placeholder = TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span: arm.body.span,
                    };
                    let taken = std::mem::replace(&mut arm.body, placeholder);
                    arm.body = self
                        .push_match_into_tails(taken, outer, outer_ty, outer_span, used_arm, state);
                }
                TypedExpr {
                    kind: TypedExprKind::Match(inner_match),
                    ty: outer_ty.clone(),
                    span: expr.span,
                }
            }
            TypedExprKind::Construct { case_id, .. } => {
                let idx = select_simple_union_arm(outer.local.id, &outer.arms, case_id)
                    .expect("validated by inspect_rule_h_tails");
                let mut m = if used_arm[idx] {
                    self.remap_outer_match(outer, expr, outer_ty, outer_span, state)
                } else {
                    TypedMatch {
                        local: outer.local.clone(),
                        value: Box::new(expr),
                        arms: outer.arms.clone(),
                    }
                };
                used_arm[idx] = true;
                let kept_arm = m.arms[idx].clone();
                m.arms = vec![kept_arm];
                if let Some(simplified) = self.try_rule_g_construct(&m, outer_ty, outer_span, state)
                {
                    return simplified;
                }
                self.rewrite_match_arm(&mut m.arms[0], state);
                TypedExpr {
                    kind: TypedExprKind::Match(Box::new(m)),
                    ty: outer_ty.clone(),
                    span: outer_span,
                }
            }
            _ => {
                let expr = self.as_value(expr, state);
                let any_used = used_arm.iter().any(|&u| u);
                let m = if any_used {
                    self.remap_outer_match(outer, expr, outer_ty, outer_span, state)
                } else {
                    TypedMatch {
                        local: outer.local.clone(),
                        value: Box::new(expr),
                        arms: outer.arms.clone(),
                    }
                };
                for u in used_arm.iter_mut() {
                    *u = true;
                }
                state.depth += 1;
                let res = if is_call_or_pipe_tail(&m.value) && is_union_tag_match_shape(&m) {
                    self.rewrite_match(m, outer_ty.clone(), outer_span, state)
                } else {
                    self.rewrite_match_after_value(m, outer_ty.clone(), outer_span, state)
                };
                state.depth -= 1;
                res
            }
        }
    }

    fn remap_outer_match(
        &mut self,
        outer: &TypedMatch,
        new_value: TypedExpr,
        outer_ty: &Type,
        outer_span: Span,
        state: &mut FnState,
    ) -> TypedMatch {
        // Remap `outer.local` and all locals bound inside `outer.arms`, without touching `new_value`.
        let placeholder = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: new_value.ty.clone(),
            span: new_value.span,
        };
        let mut wrapper = TypedExpr {
            kind: TypedExprKind::Match(Box::new(TypedMatch {
                local: outer.local.clone(),
                value: Box::new(placeholder),
                arms: outer.arms.clone(),
            })),
            ty: outer_ty.clone(),
            span: outer_span,
        };
        let mut remap = BTreeMap::new();
        ce_inline::remap_expr(
            &mut wrapper,
            &mut remap,
            &mut self.next_local,
            &mut state.mutated,
        );
        let TypedExprKind::Match(mut remapped) = wrapper.kind else {
            unreachable!()
        };
        *remapped.value = new_value;
        *remapped
    }

    fn record_field_knowns(
        &self,
        root_local: usize,
        init: &TypedExpr,
        state: &mut FnState,
        saved_fields: &mut Vec<SavedFieldEntry>,
    ) {
        fn walk(
            simplifier: &Simplifier<'_, '_>,
            root_local: usize,
            expr: &TypedExpr,
            path: &mut Vec<usize>,
            state: &mut FnState,
            saved_fields: &mut Vec<SavedFieldEntry>,
        ) {
            let expr = unwrap_empty_block(expr);
            match &expr.kind {
                TypedExprKind::Record(fields) => {
                    for (idx, field_expr) in fields {
                        path.push(*idx);
                        walk(
                            simplifier,
                            root_local,
                            field_expr,
                            path,
                            state,
                            saved_fields,
                        );
                        path.pop();
                    }
                }
                TypedExprKind::Tuple(items) => {
                    for (idx, item_expr) in items.iter().enumerate() {
                        path.push(idx);
                        walk(simplifier, root_local, item_expr, path, state, saved_fields);
                        path.pop();
                    }
                }
                _ if !path.is_empty() && is_fn_or_ref_fn(&expr.ty) => {
                    if let Some(known) = simplifier.extract_known(expr, state) {
                        let key = (root_local, path.clone());
                        let prev = state.env_fields.insert(key.clone(), known);
                        saved_fields.push((key, prev));
                    }
                }
                _ => {}
            }
        }
        let mut path = Vec::new();
        walk(self, root_local, init, &mut path, state, saved_fields);
    }

    /// Rule E: embeds known function captures into a cloned `$lambda` function.
    fn rewrite_closure(
        &mut self,
        lambda_id: usize,
        caps: Vec<TypedExpr>,
        ty: Type,
        span: Span,
        state: &mut FnState,
    ) -> TypedExpr {
        let mut rewritten_caps = Vec::with_capacity(caps.len());
        let mut hoisted_bindings = Vec::new();
        for cap in caps {
            let r = self.rewrite(cap, state);
            if let Some((hoisted, known)) = self.extract_known_with_block(&r, state, true)
                && !hoisted.is_empty()
                && !known.borrowed
                && hoisted
                    .iter()
                    .all(|(l, _)| !l.ty.needs_drop(&self.module.types()))
            {
                hoisted_bindings.extend(hoisted);
                rewritten_caps.push(self.materialize(&known));
            } else {
                rewritten_caps.push(r);
            }
        }
        let result = self.try_embed_closure_captures(lambda_id, rewritten_caps, ty, span, state);
        wrap_bindings(hoisted_bindings, result, span)
    }

    fn try_embed_closure_captures(
        &mut self,
        lambda_id: usize,
        caps: Vec<TypedExpr>,
        ty: Type,
        span: Span,
        state: &mut FnState,
    ) -> TypedExpr {
        if self.new_lambdas.len() >= MAX_NEW_LAMBDAS
            || state.budget_exhausted
            || state.depth_limit_reached()
            || !self.can_inline_function(lambda_id, INLINE_BODY_NODES)
        {
            return TypedExpr {
                kind: TypedExprKind::Closure(lambda_id, caps),
                ty,
                span,
            };
        }
        let Some(orig_lambda) = self.func(lambda_id).cloned() else {
            return TypedExpr {
                kind: TypedExprKind::Closure(lambda_id, caps),
                ty,
                span,
            };
        };
        if orig_lambda.module != "$lambda"
            || orig_lambda.capture_count != caps.len()
            || orig_lambda.parameters.len() < caps.len()
        {
            return TypedExpr {
                kind: TypedExprKind::Closure(lambda_id, caps),
                ty,
                span,
            };
        }
        let mut embedded: Vec<(usize, Known)> = Vec::new();
        let mut kept_caps: Vec<(Local, TypedExpr)> = Vec::new();
        for (param, cap) in orig_lambda.parameters[..caps.len()].iter().zip(&caps) {
            if !param.mutable
                && is_fn_or_ref_fn(&param.ty)
                && let Some(known) = self.extract_known(cap, state)
                && param.ty == known.ty
            {
                embedded.push((param.id, known));
            } else {
                kept_caps.push((param.clone(), cap.clone()));
            }
        }
        if embedded.is_empty() {
            return TypedExpr {
                kind: TypedExprKind::Closure(lambda_id, caps),
                ty,
                span,
            };
        }

        // Collect leaf locals from all embedded known captures in deterministic first-seen order.
        let mut leaf_order: Vec<(usize, Type, Span)> = Vec::new();
        let mut leaf_seen: BTreeMap<usize, usize> = BTreeMap::new();
        for (_, known) in &embedded {
            let mut leaves = Vec::new();
            known.collect_local_leaves(&mut leaves);
            for (leaf_id, leaf_ty, leaf_span) in leaves {
                if let std::collections::btree_map::Entry::Vacant(e) = leaf_seen.entry(leaf_id) {
                    let fresh_cap = self.fresh_local_id();
                    e.insert(fresh_cap);
                    leaf_order.push((leaf_id, leaf_ty, leaf_span));
                }
            }
        }

        // Build cloned lambda parameters: remaining captures + new leaf captures + original args.
        let mut remap = BTreeMap::new();
        let mut new_params = Vec::with_capacity(
            kept_caps.len() + leaf_order.len() + (orig_lambda.parameters.len() - caps.len()),
        );
        let mut new_cap_exprs = Vec::with_capacity(kept_caps.len() + leaf_order.len());
        let mut new_mutated = BTreeSet::new();

        for (param, cap_expr) in kept_caps {
            let fresh = self.fresh_local_id();
            if param.mutable {
                new_mutated.insert(fresh);
            }
            remap.insert(param.id, fresh);
            let mut p = param;
            p.id = fresh;
            new_params.push(p);
            new_cap_exprs.push(cap_expr);
        }
        for (leaf_id, leaf_ty, leaf_span) in &leaf_order {
            let fresh = leaf_seen[leaf_id];
            new_params.push(Local {
                id: fresh,
                ty: leaf_ty.clone(),
                name: format!("$cap_{fresh}"),
                mutable: false,
                span: *leaf_span,
                provenance: Provenance::Generated,
            });
            new_cap_exprs.push(TypedExpr {
                kind: TypedExprKind::Local(*leaf_id),
                ty: leaf_ty.clone(),
                span: *leaf_span,
            });
        }
        for param in &orig_lambda.parameters[caps.len()..] {
            let fresh = self.fresh_local_id();
            if param.mutable {
                new_mutated.insert(fresh);
            }
            remap.insert(param.id, fresh);
            let mut p = param.clone();
            p.id = fresh;
            new_params.push(p);
        }

        let mut embedded_entries: Vec<(Local, Known)> = Vec::with_capacity(embedded.len());
        for (orig_id, mut known) in embedded {
            known.replace_local_leaves(&leaf_seen);
            let fresh = self.fresh_local_id();
            remap.insert(orig_id, fresh);
            let orig_param = orig_lambda
                .parameters
                .iter()
                .find(|p| p.id == orig_id)
                .unwrap();
            embedded_entries.push((
                Local {
                    id: fresh,
                    ty: orig_param.ty.clone(),
                    name: orig_param.name.clone(),
                    mutable: false,
                    span: orig_param.span,
                    provenance: Provenance::Generated,
                },
                known,
            ));
        }

        let mut body = orig_lambda.body.clone();
        ce_inline::remap_expr(
            &mut body,
            &mut remap,
            &mut self.next_local,
            &mut new_mutated,
        );
        add_mutated_roots(&body, &mut new_mutated);

        let body_nodes = count_nodes(&body);
        let saved_lambdas = self.new_lambdas.len();
        let mut lambda_state = FnState::new(new_mutated, body_nodes, false);
        lambda_state.depth = state.depth + 1;
        for (local, known) in &embedded_entries {
            lambda_state.env_known.insert(local.id, known.clone());
            lambda_state
                .pending_mat
                .insert(local.id, (known.clone(), false));
        }
        let rewritten_body = self.rewrite(body, &mut lambda_state);

        // If any embedded capture with non-empty `bound` ended up materialized as a value inside
        // the new lambda, abort embedding so we never move a closure allocation into repeated calls.
        let mut body_locals = BTreeSet::new();
        collect_locals(&rewritten_body, &mut body_locals);
        let aborted = embedded_entries.iter().any(|(l, _)| {
            lambda_state.pending_mat.get(&l.id).is_some_and(|(_, u)| *u)
                || body_locals.contains(&l.id)
        });
        if aborted
            || (!lambda_state.used_fields.is_empty()
                && has_field_violation(&rewritten_body, &lambda_state.used_fields))
            || self.new_lambdas.len() >= MAX_NEW_LAMBDAS
        {
            self.new_lambdas.truncate(saved_lambdas);
            return TypedExpr {
                kind: TypedExprKind::Closure(lambda_id, caps),
                ty,
                span,
            };
        }

        let new_id = self.original_len + self.new_lambdas.len();
        let mut new_func = orig_lambda;
        new_func.module = "$lambda".into();
        new_func.read_by_default = Vec::new();
        new_func.region_sources = None;
        new_func.callback_contracts = Vec::new();
        new_func.region_slots = None;
        new_func.name = new_id.to_string();
        new_func.visibility = Visibility::Public;
        new_func.exported = false;
        new_func.signature = Signature {
            parameters: new_params.iter().map(|p| p.ty.clone()).collect(),
            result: new_func.signature.result,
        };
        new_func.capture_count = new_cap_exprs.len();
        new_func.parameters = new_params;
        new_func.body = rewritten_body;
        new_func.is_once = false;
        new_func.owned_captures = false;
        new_func.contracts = Default::default();
        self.new_lambdas.push(new_func);
        state.changed = true;
        TypedExpr {
            kind: TypedExprKind::Closure(new_id, new_cap_exprs),
            ty,
            span,
        }
    }

    fn rewrite_call(
        &mut self,
        callee: TypedExpr,
        args: Vec<TypedExpr>,
        ty: Type,
        span: Span,
        in_scrutinee: bool,
        state: &mut FnState,
    ) -> TypedExpr {
        // Flatten chained calls `((head a0) a1)` while preserving exact call structure for fallback.
        let mut groups: Vec<(Vec<TypedExpr>, Type, Span)> = vec![(args, ty, span)];
        let mut head = callee;
        while let TypedExprKind::Call(inner_callee, inner_args) = head.kind {
            groups.push((inner_args, head.ty, head.span));
            head = *inner_callee;
        }
        groups.reverse();

        let rewritten_head = self.rewrite_callee_head(head, state);
        if let Some((head_hoist, known)) =
            self.extract_known_with_block(&rewritten_head, state, true)
        {
            let mut flat_args: Vec<TypedExpr> = Vec::new();
            let mut group_types = Vec::with_capacity(groups.len());
            for (g_args, g_ty, g_span) in &groups {
                flat_args.extend(g_args.iter().cloned());
                group_types.push((g_args.len(), g_ty.clone(), *g_span));
            }
            if let Some(applied) = self.apply_known_call(
                known,
                flat_args,
                false,
                in_scrutinee,
                &group_types,
                head_hoist,
                state,
            ) {
                return applied;
            }
        }

        // Fallback: finish materializing callee head if `rewrite_callee_head` deferred it, then
        // rebuild original nested `Call` chain with rewritten arguments.
        let mut current = self.finish_callee_head(rewritten_head, state);
        for (g_args, g_ty, g_span) in groups {
            let rewritten_args: Vec<TypedExpr> =
                g_args.into_iter().map(|a| self.rewrite(a, state)).collect();
            current = TypedExpr {
                kind: TypedExprKind::Call(Box::new(current), rewritten_args),
                ty: g_ty,
                span: g_span,
            };
        }
        current
    }

    fn rewrite_pipe(
        &mut self,
        lhs: TypedExpr,
        rhs: TypedExpr,
        ty: Type,
        span: Span,
        in_scrutinee: bool,
        state: &mut FnState,
    ) -> TypedExpr {
        // Source evaluation order for `lhs |> f a0 ..`: `lhs` FIRST, then `f`, then `a0 ..`.
        let rewritten_lhs = self.rewrite(lhs, state);

        let (head, prefix_groups) = match rhs.kind {
            TypedExprKind::Call(inner_callee, inner_args) => {
                let mut groups = vec![(inner_args, rhs.ty, rhs.span)];
                let mut h = *inner_callee;
                while let TypedExprKind::Call(c, a) = h.kind {
                    groups.push((a, h.ty, h.span));
                    h = *c;
                }
                groups.reverse();
                (h, groups)
            }
            _ => (rhs, Vec::new()),
        };

        let rewritten_head = self.rewrite_callee_head(head, state);
        let lhs_needs_drop = match &rewritten_lhs.kind {
            TypedExprKind::BorrowOperand(inner) => inner.ty.needs_drop(&self.module.types()),
            TypedExprKind::Borrow(inner, _) if !inner.is_place() => {
                inner.ty.needs_drop(&self.module.types())
            }
            _ => rewritten_lhs.ty.needs_drop(&self.module.types()),
        };
        let rhs_may_jump = lhs_needs_drop
            && (expr_may_jump(&rewritten_head, state.caught)
                || prefix_groups
                    .iter()
                    .any(|(args, _, _)| args.iter().any(|a| expr_may_jump(a, state.caught))));
        if !rhs_may_jump
            && let Some((head_hoist, known)) =
                self.extract_known_with_block(&rewritten_head, state, true)
        {
            let arity = self.func(known.function).map_or(0, |f| f.parameters.len());
            let mut prefix_args: Vec<TypedExpr> = Vec::new();
            for (g_args, _, _) in &prefix_groups {
                prefix_args.extend(g_args.iter().cloned());
            }
            let total_args = known.bound.len() + prefix_args.len() + 1;
            if total_args >= arity {
                let mut all_args = prefix_args;
                all_args.push(rewritten_lhs.clone());
                let group_types = vec![(all_args.len(), ty.clone(), span)];
                if let Some(applied) = self.apply_known_call(
                    known,
                    all_args,
                    true,
                    in_scrutinee,
                    &group_types,
                    head_hoist,
                    state,
                ) {
                    return applied;
                }
            }
        }

        // Fallback: finish materializing callee head and rebuild original `Pipe` shape.
        let mut rebuilt_rhs = self.finish_callee_head(rewritten_head, state);
        for (g_args, g_ty, g_span) in prefix_groups {
            let rewritten_args: Vec<TypedExpr> =
                g_args.into_iter().map(|a| self.rewrite(a, state)).collect();
            rebuilt_rhs = TypedExpr {
                kind: TypedExprKind::Call(Box::new(rebuilt_rhs), rewritten_args),
                ty: g_ty,
                span: g_span,
            };
        }
        TypedExpr {
            kind: TypedExprKind::Binary(
                BinaryOp::Pipe,
                Box::new(rewritten_lhs),
                Box::new(rebuilt_rhs),
            ),
            ty,
            span,
        }
    }

    fn finish_callee_head(&mut self, head: TypedExpr, state: &mut FnState) -> TypedExpr {
        if let TypedExprKind::Local(id) = head.kind {
            return self.rewrite_local(id, head.ty, head.span, state);
        }
        head
    }

    /// Rewrites a call head without prematurely materializing a `Known` local (Rule C needs it).
    fn rewrite_callee_head(&mut self, head: TypedExpr, state: &mut FnState) -> TypedExpr {
        if let TypedExprKind::Local(id) = head.kind {
            if let Some(subst) = state.env_subst.get(&id).cloned() {
                state.changed = true;
                return TypedExpr {
                    span: head.span,
                    ..subst
                };
            }
            if state.env_known.contains_key(&id) {
                return head;
            }
        }
        self.rewrite(head, state)
    }

    /// Rule C: applies `raw_args` (already rewritten ONLY if `is_pipe` for the last element) to
    /// `known`. Returns `None` if Rule D declines and no over-application/partial simplification
    /// applies (caller rebuilds original shape after rewriting any remaining unrewritten args).
    #[allow(clippy::too_many_arguments)]
    fn apply_known_call(
        &mut self,
        known: Known,
        raw_args: Vec<TypedExpr>,
        is_pipe: bool,
        in_scrutinee: bool,
        group_types: &[(usize, Type, Span)],
        mut head_hoist: Vec<(Local, TypedExpr)>,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let func = self.func(known.function)?.clone();
        let arity = func.parameters.len();
        let bound_len = known.bound.len();
        if bound_len > arity {
            return None;
        }
        let total = bound_len + raw_args.len();
        let (_, outer_ty, outer_span) = group_types.last()?.clone();

        if total < arity {
            // Partial application: rewrite args and return materialized call with hoisted bindings.
            let rewritten_args: Vec<TypedExpr> = raw_args
                .into_iter()
                .map(|a| self.rewrite(a, state))
                .collect();
            let callee = self.materialize_unborrowed(&known);
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), rewritten_args),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        }

        let sat_count = arity - bound_len;
        let is_over_applied = total > arity;

        if (is_over_applied || !head_hoist.is_empty())
            && raw_args
                .iter()
                .any(|arg| self.owns_statement_temporary(arg))
        {
            return None;
        }

        if is_over_applied {
            // Over-application: split into saturated call + remaining args.
            let mut raw_iter = raw_args;
            let rest_raw = raw_iter.split_off(sat_count);
            let sat_raw = raw_iter;

            // For a pipe (`lhs |> f a0 ..`), `lhs` is the last element of `rest_raw` and was
            // ALREADY evaluated first; stage it before `head_hoist` and `sat_raw` if needed.
            let mut pipe_pre = Vec::new();
            let rest_prepared: Vec<TypedExpr> = if is_pipe {
                let mut r = rest_raw;
                let piped = r.pop()?;
                if matches!(piped.kind, TypedExprKind::BorrowOperand(_)) {
                    return None;
                }
                let staged_piped = if self.is_atom(&piped, state).is_some()
                    || self.extract_known(&piped, state).is_some()
                {
                    piped
                } else {
                    let id = self.fresh_local_id();
                    let p_ty = piped.ty.clone();
                    let p_span = piped.span;
                    pipe_pre.push((
                        Local {
                            id,
                            ty: p_ty.clone(),
                            name: format!("$pipe_{id}"),
                            mutable: false,
                            span: p_span,
                            provenance: Provenance::Generated,
                        },
                        piped,
                    ));
                    TypedExpr {
                        kind: TypedExprKind::Local(id),
                        ty: p_ty,
                        span: p_span,
                    }
                };
                let mut rewritten_rest: Vec<TypedExpr> =
                    r.into_iter().map(|a| self.rewrite(a, state)).collect();
                rewritten_rest.push(staged_piped);
                rewritten_rest
            } else {
                rest_raw
            };

            let sat_ty = fn_type_after(&func, arity);
            let sat_args: Vec<TypedExpr> = sat_raw
                .into_iter()
                .map(|a| self.rewrite(a, state))
                .collect();
            let sat_eval_order: Vec<usize> = (0..sat_args.len()).collect();

            let mut pre = pipe_pre;
            pre.append(&mut head_hoist);

            let sat_result = if self.can_inline_with_triggers(
                known.function,
                &func,
                &known,
                &sat_args,
                true,
                false,
                state,
            ) {
                self.inline_call(
                    known.function,
                    &func,
                    known,
                    sat_args,
                    &sat_eval_order,
                    false,
                    sat_ty.clone(),
                    outer_span,
                    state,
                )
            } else {
                let callee = self.materialize_unborrowed(&known);
                Some(TypedExpr {
                    kind: TypedExprKind::Call(Box::new(callee), sat_args),
                    ty: sat_ty,
                    span: outer_span,
                })
            }?;

            let rewritten_rest: Vec<TypedExpr> = if is_pipe {
                rest_prepared
            } else {
                rest_prepared
                    .into_iter()
                    .map(|a| self.rewrite(a, state))
                    .collect()
            };

            if let Some((sat_hoist, next_known)) =
                self.extract_known_with_block(&sat_result, state, true)
            {
                pre.extend(sat_hoist);
                let rest_groups = vec![(rewritten_rest.len(), outer_ty.clone(), outer_span)];
                if let Some(applied) = self.apply_already_rewritten(
                    next_known,
                    rewritten_rest.clone(),
                    false,
                    in_scrutinee,
                    &rest_groups,
                    pre.clone(),
                    state,
                ) {
                    return Some(applied);
                }
            }
            if let Some(inlined) = self.try_inline_partial_over_app(
                &sat_result,
                &rewritten_rest,
                in_scrutinee,
                &outer_ty,
                outer_span,
                state,
            ) {
                return Some(wrap_bindings(pre, inlined, outer_span));
            }
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(sat_result), rewritten_rest),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(pre, call, outer_span));
        }

        // Saturated call (`total == arity`).
        let mut head_hoist = head_hoist;
        let sat_args: Vec<TypedExpr> = if is_pipe {
            let mut raw = raw_args;
            let piped = raw.pop()?;
            let piped = if !head_hoist.is_empty() {
                self.stage_piped_before_hoist(piped, &mut head_hoist, state)?
            } else {
                piped
            };
            let mut out: Vec<TypedExpr> = raw.into_iter().map(|a| self.rewrite(a, state)).collect();
            out.push(piped);
            out
        } else {
            raw_args
                .into_iter()
                .map(|a| self.rewrite(a, state))
                .collect()
        };
        let eval_order: Vec<usize> = if is_pipe {
            let last = sat_args.len() - 1;
            let mut order = Vec::with_capacity(sat_args.len());
            order.push(last);
            order.extend(0..last);
            order
        } else {
            (0..sat_args.len()).collect()
        };

        let inlined = if self.can_inline_with_triggers(
            known.function,
            &func,
            &known,
            &sat_args,
            false,
            in_scrutinee,
            state,
        ) {
            self.inline_call(
                known.function,
                &func,
                known.clone(),
                sat_args.clone(),
                &eval_order,
                is_pipe,
                outer_ty.clone(),
                outer_span,
                state,
            )
        } else {
            None
        };
        let Some(inlined) = inlined else {
            // `sat_args` were already rewritten; rebuild directly without rewriting them again.
            let callee = self.materialize_unborrowed(&known);
            let call = if is_pipe {
                let mut args_rev = sat_args;
                let piped = args_rev.pop()?;
                let rhs = if args_rev.is_empty() {
                    callee
                } else {
                    TypedExpr {
                        kind: TypedExprKind::Call(Box::new(callee), args_rev),
                        ty: fn_type_after(&func, arity - 1),
                        span: outer_span,
                    }
                };
                TypedExpr {
                    kind: TypedExprKind::Binary(BinaryOp::Pipe, Box::new(piped), Box::new(rhs)),
                    ty: outer_ty,
                    span: outer_span,
                }
            } else {
                TypedExpr {
                    kind: TypedExprKind::Call(Box::new(callee), sat_args),
                    ty: outer_ty,
                    span: outer_span,
                }
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        };
        Some(wrap_bindings(head_hoist, inlined, outer_span))
    }

    /// Stages a piped operand into a temporary placed before `head_hoist` so callee initialization
    /// never runs before the piped operand. Preserves borrows of places by staging the reference
    /// itself, and leaves explicit rvalue-borrow temporaries untouched.
    fn stage_piped_before_hoist(
        &mut self,
        piped: TypedExpr,
        head_hoist: &mut Vec<(Local, TypedExpr)>,
        state: &FnState,
    ) -> Option<TypedExpr> {
        if self.is_atom(&piped, state).is_some() && !matches!(piped.kind, TypedExprKind::Local(_)) {
            return Some(piped);
        }
        let span = piped.span;
        let ty = piped.ty.clone();
        match piped.kind {
            TypedExprKind::BorrowOperand(inner) => {
                let staged = self.stage_piped_before_hoist(*inner, head_hoist, state)?;
                Some(TypedExpr {
                    kind: TypedExprKind::BorrowOperand(Box::new(staged)),
                    ty,
                    span,
                })
            }
            TypedExprKind::Borrow(inner, mutable) => {
                let borrow = TypedExpr {
                    kind: TypedExprKind::Borrow(inner, mutable),
                    ty: ty.clone(),
                    span,
                };
                if self.owns_statement_temporary(&borrow) {
                    return None;
                }
                let TypedExprKind::Borrow(inner, mutable) = borrow.kind else {
                    unreachable!()
                };
                if let TypedExprKind::Local(id) = inner.kind
                    && !mutable
                    && !state.mutated.contains(&id)
                {
                    return Some(TypedExpr {
                        kind: TypedExprKind::Borrow(inner, false),
                        ty,
                        span,
                    });
                }
                if inner.is_place() {
                    let tmp_id = self.fresh_local_id();
                    let tmp_local = Local {
                        id: tmp_id,
                        ty: ty.clone(),
                        name: format!("$pipe_{tmp_id}"),
                        mutable: false,
                        span,
                        provenance: Provenance::Generated,
                    };
                    head_hoist.insert(
                        0,
                        (
                            tmp_local,
                            TypedExpr {
                                kind: TypedExprKind::Borrow(inner, mutable),
                                ty: ty.clone(),
                                span,
                            },
                        ),
                    );
                    return Some(TypedExpr {
                        kind: TypedExprKind::Local(tmp_id),
                        ty,
                        span,
                    });
                }
                let inner_ty = inner.ty.clone();
                let inner_span = inner.span;
                let tmp_id = self.fresh_local_id();
                let tmp_local = Local {
                    id: tmp_id,
                    ty: inner_ty.clone(),
                    name: format!("$pipe_{tmp_id}"),
                    mutable,
                    span: inner_span,
                    provenance: Provenance::Generated,
                };
                head_hoist.insert(0, (tmp_local, *inner));
                Some(TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(tmp_id),
                            ty: inner_ty,
                            span: inner_span,
                        }),
                        mutable,
                    ),
                    ty,
                    span,
                })
            }
            other => {
                let tmp_id = self.fresh_local_id();
                let tmp_local = Local {
                    id: tmp_id,
                    ty: ty.clone(),
                    name: format!("$pipe_{tmp_id}"),
                    mutable: false,
                    span,
                    provenance: Provenance::Generated,
                };
                head_hoist.insert(
                    0,
                    (
                        tmp_local,
                        TypedExpr {
                            kind: other,
                            ty: ty.clone(),
                            span,
                        },
                    ),
                );
                Some(TypedExpr {
                    kind: TypedExprKind::Local(tmp_id),
                    ty,
                    span,
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_already_rewritten(
        &mut self,
        known: Known,
        sat_args: Vec<TypedExpr>,
        is_pipe: bool,
        in_scrutinee: bool,
        group_types: &[(usize, Type, Span)],
        head_hoist: Vec<(Local, TypedExpr)>,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let func = self.func(known.function)?.clone();
        let arity = func.parameters.len();
        let bound_len = known.bound.len();
        let (_, outer_ty, outer_span) = group_types.last()?.clone();
        let mut head_hoist = head_hoist;
        let mut sat_args = sat_args;
        if bound_len + sat_args.len() == arity {
            if is_pipe && !head_hoist.is_empty() {
                let piped = sat_args.pop()?;
                let staged = self.stage_piped_before_hoist(piped, &mut head_hoist, state)?;
                sat_args.push(staged);
            }
            let eval_order: Vec<usize> = if is_pipe {
                let last = sat_args.len() - 1;
                let mut order = Vec::with_capacity(sat_args.len());
                order.push(last);
                order.extend(0..last);
                order
            } else {
                (0..sat_args.len()).collect()
            };
            if self.can_inline_with_triggers(
                known.function,
                &func,
                &known,
                &sat_args,
                false,
                in_scrutinee,
                state,
            ) && let Some(inlined) = self.inline_call(
                known.function,
                &func,
                known.clone(),
                sat_args.clone(),
                &eval_order,
                is_pipe,
                outer_ty.clone(),
                outer_span,
                state,
            ) {
                return Some(wrap_bindings(head_hoist, inlined, outer_span));
            }
            let callee = self.materialize_unborrowed(&known);
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), sat_args),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        }
        if bound_len + sat_args.len() < arity {
            let callee = self.materialize_unborrowed(&known);
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), sat_args),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        }
        // Further over-application: split again.
        let sat_count = arity - bound_len;
        let mut rest = sat_args;
        let remaining = rest.split_off(sat_count);
        let sat_ty = fn_type_after(&func, arity);
        let sat_eval_order: Vec<usize> = (0..rest.len()).collect();
        let sat_result = if self.can_inline_with_triggers(
            known.function,
            &func,
            &known,
            &rest,
            true,
            false,
            state,
        ) {
            match self.inline_call(
                known.function,
                &func,
                known.clone(),
                rest.clone(),
                &sat_eval_order,
                false,
                sat_ty.clone(),
                outer_span,
                state,
            ) {
                Some(inlined) => inlined,
                None => {
                    let callee = self.materialize_unborrowed(&known);
                    TypedExpr {
                        kind: TypedExprKind::Call(Box::new(callee), rest),
                        ty: sat_ty,
                        span: outer_span,
                    }
                }
            }
        } else {
            let callee = self.materialize_unborrowed(&known);
            TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), rest),
                ty: sat_ty,
                span: outer_span,
            }
        };
        let mut pre = head_hoist;
        if let Some((sat_hoist, next_known)) =
            self.extract_known_with_block(&sat_result, state, true)
        {
            pre.extend(sat_hoist);
            let rest_groups = vec![(remaining.len(), outer_ty, outer_span)];
            return self.apply_already_rewritten(
                next_known,
                remaining,
                false,
                in_scrutinee,
                &rest_groups,
                pre,
                state,
            );
        }
        if let Some(inlined) = self.try_inline_partial_over_app(
            &sat_result,
            &remaining,
            in_scrutinee,
            &outer_ty,
            outer_span,
            state,
        ) {
            return Some(wrap_bindings(pre, inlined, outer_span));
        }
        let call = TypedExpr {
            kind: TypedExprKind::Call(Box::new(sat_result), remaining),
            ty: outer_ty,
            span: outer_span,
        };
        Some(wrap_bindings(pre, call, outer_span))
    }

    /// Attempts to inline a saturated application formed when an over-application produces a
    /// partial `Call(Function(User(id)), partial_args)` whose arguments are not all atoms
    /// (for example `State.Bind (put (s * 31 + v)) k` immediately applied to `s1`).
    fn try_inline_partial_over_app(
        &mut self,
        sat_result: &TypedExpr,
        remaining: &[TypedExpr],
        in_scrutinee: bool,
        outer_ty: &Type,
        outer_span: Span,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let mut inner = sat_result;
        let mut hoisted: Vec<&[(Local, TypedExpr)]> = Vec::new();
        while let TypedExprKind::Block { bindings, result } = &inner.kind {
            if bindings
                .iter()
                .any(|(l, _)| l.ty.needs_drop(&self.module.types()))
            {
                return None;
            }
            hoisted.push(bindings);
            inner = result;
        }
        let TypedExprKind::Call(callee, partial_args) = &inner.kind else {
            return None;
        };
        let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
            return None;
        };
        if !self.is_known_fn_allowed(id) {
            return None;
        }
        let func = self.func(id)?.clone();
        let arity = func.parameters.len();
        if partial_args.len() + remaining.len() != arity {
            return None;
        }
        let mut all_args = Vec::with_capacity(arity);
        all_args.extend(partial_args.iter().cloned());
        all_args.extend(remaining.iter().cloned());
        let known = Known {
            function: id,
            bound: Vec::new(),
            borrowed: false,
            ty: callee.ty.clone(),
            span: callee.span,
        };
        if !self.can_inline_with_triggers(id, &func, &known, &all_args, false, in_scrutinee, state)
        {
            return None;
        }
        let eval_order: Vec<usize> = (0..arity).collect();
        let inlined = self.inline_call(
            id,
            &func,
            known,
            all_args,
            &eval_order,
            false,
            outer_ty.clone(),
            outer_span,
            state,
        )?;
        let mut pre = Vec::new();
        for group in hoisted {
            pre.extend(group.iter().cloned());
        }
        Some(wrap_bindings(pre, inlined, outer_span))
    }

    #[allow(clippy::too_many_arguments)]
    fn can_inline_with_triggers(
        &self,
        func_id: usize,
        func: &CheckedFunction,
        known: &Known,
        args: &[TypedExpr],
        immediately_applied: bool,
        in_scrutinee: bool,
        state: &mut FnState,
    ) -> bool {
        if state.budget_exhausted
            || state.depth_limit_reached()
            || (state.caught && ce_inline::raises(&func.body))
        {
            return false;
        }
        // Trigger (1): callee is a `$lambda`.
        let trigger_lambda = func.module == "$lambda";
        // Trigger (2): at least one function-typed parameter receives a known function value.
        let bound_fn = func.parameters[..known.bound.len()]
            .iter()
            .zip(&known.bound)
            .any(|(p, b)| is_fn_or_ref_fn(&p.ty) && matches!(b, KnownArg::Known(_)));
        let arg_fn = func.parameters[known.bound.len()..]
            .iter()
            .zip(args)
            .any(|(p, a)| {
                !p.mutable
                    && is_fn_or_ref_fn(&p.ty)
                    && (self.extract_known(a, state).is_some()
                        || matches!(&a.kind, TypedExprKind::Block { result, .. } if self.extract_known(result, state).is_some()))
            });
        // Trigger (3): returns a function and result is immediately applied.
        let trigger_over = immediately_applied && is_fn_or_ref_fn(&func.signature.result);

        let large_trigger = trigger_lambda || bound_fn || arg_fn || trigger_over;
        if large_trigger && self.can_inline_function(func_id, INLINE_BODY_NODES) {
            return state.can_add_nodes(self.func_nodes(func_id));
        }

        // Phase 2 triggers (4) & (5): require smaller body cap (`SMALL_BODY_NODES`).
        let trigger_4 = in_scrutinee;
        let trigger_5 = if let TypedExprKind::Match(ref m) = unwrap_empty_block(&func.body).kind
            && is_union_tag_match_shape(m)
            && let TypedExprKind::Local(param_id) = m.value.kind
        {
            func.parameters[known.bound.len()..]
                .iter()
                .zip(args)
                .any(|(p, a)| {
                    p.id == param_id
                        && matches!(p.ty, Type::Union(..))
                        && self.is_trigger5_arg(a, state)
                })
        } else {
            false
        };
        if (trigger_4 || trigger_5) && self.can_inline_function(func_id, SMALL_BODY_NODES) {
            return state.can_add_nodes(self.func_nodes(func_id));
        }
        false
    }

    fn is_trigger5_arg(&self, expr: &TypedExpr, state: &FnState) -> bool {
        let inner = unwrap_empty_block(expr);
        match &inner.kind {
            TypedExprKind::Construct { .. } => true,
            TypedExprKind::Local(id) => {
                state.env_ctors.contains_key(id) || state.env_ctor_tails.contains(id)
            }
            TypedExprKind::Block { result, .. } => self.is_trigger5_arg(result, state),
            TypedExprKind::If { .. } | TypedExprKind::Match(_) => {
                self.all_tails_are_construct_or_trigger4(inner)
            }
            _ => self.is_trigger4_call(inner),
        }
    }

    fn is_trigger4_call(&self, expr: &TypedExpr) -> bool {
        match &unwrap_empty_block(expr).kind {
            TypedExprKind::Call(callee, _) => {
                if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind {
                    self.can_inline_function(id, SMALL_BODY_NODES)
                } else {
                    false
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, _, rhs) => {
                let mut h = rhs.as_ref();
                while let TypedExprKind::Call(inner_c, _) = &h.kind {
                    h = inner_c;
                }
                if let TypedExprKind::Function(FunctionRef::User(id)) = h.kind {
                    self.can_inline_function(id, SMALL_BODY_NODES)
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn all_tails_are_construct_or_trigger4(&self, expr: &TypedExpr) -> bool {
        let mut trigger4_count = 0usize;
        let ok = self.check_tails(expr, &mut trigger4_count);
        ok && trigger4_count <= 1
    }

    fn try_forward_closure_call_arg(
        &self,
        local_id: usize,
        mat: &TypedExpr,
        body: &mut TypedExpr,
        state: &FnState,
    ) -> bool {
        let TypedExprKind::Closure(_, caps) = &mat.kind else {
            return false;
        };
        let types = self.module.types();
        let caps_safe = caps.iter().all(|cap| match &cap.kind {
            TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Unit => true,
            TypedExprKind::Local(id) => !cap.ty.needs_drop(&types) && !state.mutated.contains(id),
            _ => false,
        });
        if !caps_safe || count_local_uses(body, local_id) != 1 {
            return false;
        }
        replace_single_call_arg(body, local_id, mat)
    }

    fn check_tails(&self, expr: &TypedExpr, trigger4_count: &mut usize) -> bool {
        match &expr.kind {
            TypedExprKind::Construct { .. } => true,
            TypedExprKind::Block { result, .. } => self.check_tails(result, trigger4_count),
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.check_tails(then_branch, trigger4_count)
                    && self.check_tails(else_branch, trigger4_count)
            }
            TypedExprKind::Match(m) => {
                !m.arms.is_empty()
                    && m.arms
                        .iter()
                        .all(|a| self.check_tails(&a.body, trigger4_count))
            }
            _ if self.is_trigger4_call(expr) => {
                *trigger4_count += 1;
                true
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn inline_call(
        &mut self,
        func_id: usize,
        func: &CheckedFunction,
        known: Known,
        args: Vec<TypedExpr>,
        eval_order: &[usize],
        is_pipe: bool,
        result_ty: Type,
        call_span: Span,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let bound_len = known.bound.len();
        let mut remap: BTreeMap<usize, usize> = BTreeMap::new();
        let mut pre_slots: Vec<Option<(Local, TypedExpr)>> = Vec::new();
        let mut kind1_entries: Vec<(usize, Local, Known, Option<TypedExpr>)> = Vec::new();
        let mut subst_entries: Vec<(usize, TypedExpr)> = Vec::new();
        let mut drop_binding_count: usize = 0;
        let mut kind5_drop_count: usize = 0;
        let mut saw_kind6 = false;
        let mut drop_order_unsafe = false;
        let mut added_mutated: Vec<usize> = Vec::new();

        // Bind already-bound arguments from `known.bound` (all `!needs_drop` or `Known`).
        for (param, b_arg) in func.parameters[..bound_len].iter().zip(known.bound) {
            let fresh = self.fresh_local_id();
            remap.insert(param.id, fresh);
            match b_arg {
                KnownArg::Known(k) if !param.mutable && is_fn_or_ref_fn(&param.ty) => {
                    let local = Local {
                        id: fresh,
                        ty: param.ty.clone(),
                        name: param.name.clone(),
                        mutable: false,
                        span: param.span,
                        provenance: Provenance::Generated,
                    };
                    kind1_entries.push((pre_slots.len(), local, k, None));
                    pre_slots.push(None);
                }
                KnownArg::Atom(atom)
                    if !param.mutable
                        && (matches!(atom, Atom::Local(..))
                            || !param_is_directly_borrowed(&func.body, param.id)) =>
                {
                    subst_entries.push((fresh, atom.to_expr()));
                }
                KnownArg::Atom(atom) => {
                    let local = Local {
                        id: fresh,
                        ty: param.ty.clone(),
                        name: param.name.clone(),
                        mutable: param.mutable,
                        span: param.span,
                        provenance: Provenance::Generated,
                    };
                    if param.mutable {
                        added_mutated.push(fresh);
                    }
                    pre_slots.push(Some((local, atom.to_expr())));
                }
                KnownArg::Known(k) => {
                    let mat = self.materialize(&k);
                    let local = Local {
                        id: fresh,
                        ty: param.ty.clone(),
                        name: param.name.clone(),
                        mutable: param.mutable,
                        span: param.span,
                        provenance: Provenance::Generated,
                    };
                    if param.mutable {
                        added_mutated.push(fresh);
                    }
                    if param.ty.needs_drop(&self.module.types()) {
                        drop_binding_count += 1;
                        saw_kind6 = true;
                    }
                    pre_slots.push(Some((local, mat)));
                }
            }
        }

        // Bind call arguments in exact evaluation order (Rules D 1-6).
        let mut arg_opts: Vec<Option<TypedExpr>> = args.into_iter().map(Some).collect();
        for &arg_idx in eval_order {
            let param = &func.parameters[bound_len + arg_idx];
            let arg = arg_opts[arg_idx].take()?;
            if drop_binding_count > 0 && expr_may_jump(&arg, state.caught) {
                return None;
            }
            let temp_check = match &arg.kind {
                TypedExprKind::BorrowOperand(inner) => inner.as_ref(),
                _ => &arg,
            };
            if self.owns_statement_temporary(temp_check) {
                return None;
            }
            let fresh = self.fresh_local_id();
            remap.insert(param.id, fresh);

            // Kind 1: known function value into immutable function / shared-ref-to-function param.
            if !param.mutable
                && is_fn_or_ref_fn(&param.ty)
                && let Some((hoisted, k)) = self.extract_known_with_block(&arg, state, true)
                && hoisted
                    .iter()
                    .all(|(l, _)| !l.ty.needs_drop(&self.module.types()))
            {
                // Avoid inlining when a non-borrowed capturing closure would be bound in
                // `pre_slots` solely to forward it to multiple non-callee uses (losing
                // `stack_closure` promotion on backends where `staying` is empty, e.g. Windows).
                if !k.borrowed
                    && !k.bound.is_empty()
                    && count_local_uses(&func.body, param.id) >= 2
                    && !has_callee_use(&func.body, param.id)
                {
                    return None;
                }
                let orig_arg = if matches!(arg.kind, TypedExprKind::Block { .. }) {
                    let mut skipped = BTreeSet::new();
                    let mut cur = &arg;
                    while let TypedExprKind::Block { bindings, result } = &cur.kind {
                        for (l, _) in bindings {
                            skipped.insert(l.id);
                        }
                        cur = result;
                    }
                    for (hl, _) in &hoisted {
                        skipped.remove(&hl.id);
                    }
                    (!skipped.iter().any(|&id| expr_mentions_local(cur, id))).then(|| cur.clone())
                } else {
                    Some(arg.clone())
                };
                for (hl, hi) in hoisted {
                    if hl.mutable {
                        added_mutated.push(hl.id);
                    }
                    pre_slots.push(Some((hl, hi)));
                }
                let local = Local {
                    id: fresh,
                    ty: param.ty.clone(),
                    name: param.name.clone(),
                    mutable: false,
                    span: param.span,
                    provenance: Provenance::Generated,
                };
                kind1_entries.push((pre_slots.len(), local, k, orig_arg));
                pre_slots.push(None);
                continue;
            }

            // Kind 2: atom into immutable param.
            if !param.mutable
                && let Some(atom) = self.is_atom(&arg, state)
                && (matches!(atom, Atom::Local(..))
                    || !param_is_directly_borrowed(&func.body, param.id))
            {
                subst_entries.push((fresh, atom.to_expr()));
                continue;
            }

            // Kind 3: `Borrow(field-only place, _)` (or `BorrowOperand(field-only place)`) into
            // immutable param, provided the param is not itself directly re-borrowed.
            if !param.mutable
                && let Some(borrow_expr) = match &arg.kind {
                    TypedExprKind::Borrow(place, is_mut) if is_field_only_place(place) => {
                        Some(TypedExpr {
                            kind: TypedExprKind::Borrow(place.clone(), *is_mut),
                            ty: arg.ty.clone(),
                            span: arg.span,
                        })
                    }
                    TypedExprKind::BorrowOperand(inner)
                        if is_field_only_place(inner)
                            && matches!(&arg.ty, Type::Reference(r, false) if **r == inner.ty)
                            && param.ty == arg.ty =>
                    {
                        Some(TypedExpr {
                            kind: TypedExprKind::Borrow(inner.clone(), false),
                            ty: arg.ty.clone(),
                            span: arg.span,
                        })
                    }
                    _ => None,
                }
                && !param_is_directly_borrowed(&func.body, param.id)
            {
                subst_entries.push((fresh, borrow_expr));
                continue;
            }

            // Kind 5: `BorrowOperand(e)` (temporary) -> `let t = e` + substitute `Borrow(Local(t), false)`.
            if !param.mutable
                && matches!(
                    &arg.kind,
                    TypedExprKind::BorrowOperand(inner)
                        if matches!(&arg.ty, Type::Reference(r, false) if **r == inner.ty)
                )
                && param.ty == arg.ty
                && !param_is_directly_borrowed(&func.body, param.id)
            {
                let TypedExprKind::BorrowOperand(inner) = arg.kind else {
                    unreachable!()
                };
                if saw_kind6 && inner.ty.needs_drop(&self.module.types()) {
                    drop_order_unsafe = true;
                }
                if inner.ty.needs_drop(&self.module.types()) {
                    kind5_drop_count += 1;
                    drop_binding_count += 1;
                }
                let t_id = self.fresh_local_id();
                let t_ty = inner.ty.clone();
                let t_local = Local {
                    id: t_id,
                    ty: t_ty.clone(),
                    name: format!("$tmp_{t_id}"),
                    mutable: false,
                    span: inner.span,
                    provenance: Provenance::Generated,
                };
                pre_slots.push(Some((t_local, *inner)));
                subst_entries.push((
                    fresh,
                    TypedExpr {
                        kind: TypedExprKind::Borrow(
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Local(t_id),
                                ty: t_ty,
                                span: arg.span,
                            }),
                            false,
                        ),
                        ty: arg.ty,
                        span: arg.span,
                    },
                ));
                continue;
            }

            // Never bind an unlowered `BorrowOperand` as a value (Kind 6).
            if matches!(arg.kind, TypedExprKind::BorrowOperand(_)) {
                return None;
            }

            // Kind 4 (`Borrow` with complex place or mutable param) and Kind 6 (by-value binding).
            // Never place `BorrowOperand` inside a `Block` binding (only valid in call-arg slots).
            if matches!(arg.kind, TypedExprKind::BorrowOperand(_)) {
                return None;
            }
            let is_kind4 = matches!(arg.kind, TypedExprKind::Borrow(..));
            if !is_kind4 && param.ty.needs_drop(&self.module.types()) {
                drop_binding_count += 1;
                saw_kind6 = true;
            }
            if param.mutable {
                added_mutated.push(fresh);
            }
            let local = Local {
                id: fresh,
                ty: param.ty.clone(),
                name: param.name.clone(),
                mutable: param.mutable,
                span: param.span,
                provenance: Provenance::Generated,
            };
            pre_slots.push(Some((local, arg)));
        }

        // Preserve drop order: reject >= 2 needs_drop kind-5 temporaries, or >= 2 needs_drop
        // bindings (kind 5/6) for pipes or kind-6-before-kind-5.
        if kind5_drop_count >= 2 || (drop_binding_count >= 2 && (is_pipe || drop_order_unsafe)) {
            return None;
        }

        let body_nodes = self.func_nodes(func_id);
        state.charge_nodes(body_nodes);
        state.changed = true;

        let mut body = func.body.clone();
        for id in &added_mutated {
            state.mutated.insert(*id);
        }
        ce_inline::remap_expr(
            &mut body,
            &mut remap,
            &mut self.next_local,
            &mut state.mutated,
        );
        add_mutated_roots(&body, &mut state.mutated);

        // Save/restore outer env entries that collide (fresh IDs never collide, but restore cleanly).
        let mut saved_known = Vec::new();
        let mut saved_pending = Vec::new();
        for (_, local, known, _) in &kind1_entries {
            saved_known.push((local.id, state.env_known.insert(local.id, known.clone())));
            saved_pending.push((
                local.id,
                state.pending_mat.insert(local.id, (known.clone(), false)),
            ));
        }
        let mut saved_subst = Vec::new();
        for (id, expr) in subst_entries {
            saved_subst.push((id, state.env_subst.insert(id, expr)));
        }

        state.depth += 1;
        let mut rewritten_body = self.rewrite(body, state);
        state.depth -= 1;

        for &(id, _) in &saved_subst {
            debug_assert!(
                !expr_mentions_local(&rewritten_body, id),
                "inline_call({}) left unsubstituted param local {id}",
                func.name
            );
        }

        for (id, prev) in saved_subst.into_iter().rev() {
            match prev {
                Some(e) => {
                    state.env_subst.insert(id, e);
                }
                None => {
                    state.env_subst.remove(&id);
                }
            }
        }
        let mut body_locals = BTreeSet::new();
        if !kind1_entries.is_empty() {
            collect_locals(&rewritten_body, &mut body_locals);
        }
        // Process from highest `slot_idx` to lowest so inserting a staged temporary for a
        // borrowed callback never shifts the saved index of an unprocessed entry.
        for (slot_idx, local, known, orig_arg) in kind1_entries.into_iter().rev() {
            let used = state.pending_mat.get(&local.id).is_some_and(|(_, u)| *u)
                || body_locals.contains(&local.id);
            if used {
                if known.borrowed {
                    let reuse_place = orig_arg.filter(|orig| match &orig.kind {
                        TypedExprKind::Local(_) => true,
                        TypedExprKind::Borrow(place, false) => place.is_place(),
                        _ => false,
                    });
                    if let Some(orig) = reuse_place {
                        pre_slots[slot_idx] = Some((local, orig));
                        continue;
                    }
                    // Stage inner value so the borrowed ref outlives the entire inlined block.
                    let inner_expr = self.materialize(&Known {
                        borrowed: false,
                        ty: match &known.ty {
                            Type::Reference(inner, false) => (**inner).clone(),
                            other => other.clone(),
                        },
                        ..known.clone()
                    });
                    let tmp_id = self.fresh_local_id();
                    let tmp_ty = inner_expr.ty.clone();
                    let tmp_local = Local {
                        id: tmp_id,
                        ty: tmp_ty.clone(),
                        name: format!("$fn_{tmp_id}"),
                        mutable: false,
                        span: known.span,
                        provenance: Provenance::Generated,
                    };
                    let borrow_expr = TypedExpr {
                        kind: TypedExprKind::Borrow(
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Local(tmp_id),
                                ty: tmp_ty,
                                span: known.span,
                            }),
                            false,
                        ),
                        ty: known.ty.clone(),
                        span: known.span,
                    };
                    pre_slots[slot_idx] = Some((local, borrow_expr));
                    pre_slots.insert(slot_idx, Some((tmp_local, inner_expr)));
                } else {
                    let mat = self.materialize(&known);
                    // Keep single-use immutable closures directly in call-arg slots so backends
                    // that disable `staying` (Windows MSVC) still emit `stack_closure` (alloca).
                    if !self.try_forward_closure_call_arg(
                        local.id,
                        &mat,
                        &mut rewritten_body,
                        state,
                    ) {
                        pre_slots[slot_idx] = Some((local, mat));
                    }
                }
            }
        }
        for (id, prev) in saved_pending.into_iter().rev() {
            match prev {
                Some(p) => {
                    state.pending_mat.insert(id, p);
                }
                None => {
                    state.pending_mat.remove(&id);
                }
            }
        }
        for (id, prev) in saved_known.into_iter().rev() {
            match prev {
                Some(k) => {
                    state.env_known.insert(id, k);
                }
                None => {
                    state.env_known.remove(&id);
                }
            }
        }

        let bindings: Vec<(Local, TypedExpr)> = pre_slots.into_iter().flatten().collect();
        // Rule F cleanup on the newly formed block bindings.
        let mut live = BTreeSet::new();
        collect_locals(&rewritten_body, &mut live);
        let mut kept_rev = Vec::with_capacity(bindings.len());
        for (local, init) in bindings.into_iter().rev() {
            if !local.mutable
                && !live.contains(&local.id)
                && self.is_pure_binding_init(&init, state)
            {
                continue;
            }
            collect_locals(&init, &mut live);
            kept_rev.push((local, init));
        }
        kept_rev.reverse();
        let rewritten_body = self.fold_rule_f_block_match(&mut kept_rev, rewritten_body, state);
        if kept_rev.is_empty() {
            let mut res = self.as_value(rewritten_body, state);
            res.ty = result_ty;
            return Some(res);
        }
        if kept_rev.len() == 1
            && !kept_rev[0].0.mutable
            && matches!(rewritten_body.kind, TypedExprKind::Local(id) if id == kept_rev[0].0.id)
        {
            let mut res = self.as_value(kept_rev.pop().unwrap().1, state);
            res.ty = result_ty;
            return Some(res);
        }
        Some(TypedExpr {
            kind: TypedExprKind::Block {
                bindings: kept_rev,
                result: Box::new(rewritten_body),
            },
            ty: result_ty,
            span: call_span,
        })
    }
}

fn all_hoistable_check(all_non_drop: bool, allow_hoist: bool) -> bool {
    all_non_drop && allow_hoist
}

fn is_fn_or_ref_fn(ty: &Type) -> bool {
    match ty {
        Type::Function(..) => true,
        Type::Reference(inner, false) => matches!(inner.as_ref(), Type::Function(..)),
        _ => false,
    }
}

fn fn_type_after(func: &CheckedFunction, bound: usize) -> Type {
    let remaining = &func.signature.parameters[bound..];
    if remaining.is_empty() {
        func.signature.result.clone()
    } else {
        Type::Function(
            std::sync::Arc::new(FunctionParameters {
                types: remaining.to_vec(),
                conventions: Box::default(),
                pure: false,
            }),
            std::sync::Arc::new(func.signature.result.clone()),
        )
    }
}

fn wrap_bindings(bindings: Vec<(Local, TypedExpr)>, body: TypedExpr, span: Span) -> TypedExpr {
    if bindings.is_empty() {
        body
    } else {
        let ty = body.ty.clone();
        TypedExpr {
            kind: TypedExprKind::Block {
                bindings,
                result: Box::new(body),
            },
            ty,
            span,
        }
    }
}

fn unwrap_empty_block(mut expr: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Block { bindings, result } = &expr.kind {
        if !bindings.is_empty() {
            break;
        }
        expr = result;
    }
    expr
}

fn is_field_only_place(mut expr: &TypedExpr) -> bool {
    loop {
        match &expr.kind {
            TypedExprKind::Local(_) => return true,
            TypedExprKind::Field(inner, _) => expr = inner,
            _ => return false,
        }
    }
}

fn field_place_path(mut expr: &TypedExpr) -> Option<(usize, Vec<usize>)> {
    let mut rev = Vec::new();
    loop {
        match &expr.kind {
            TypedExprKind::Local(id) => {
                rev.reverse();
                return Some((*id, rev));
            }
            TypedExprKind::Field(inner, field) => {
                rev.push(*field);
                expr = inner;
            }
            _ => return None,
        }
    }
}

fn place_root_is_local(mut expr: &TypedExpr, param_id: usize) -> bool {
    loop {
        match &expr.kind {
            TypedExprKind::Local(id) => return *id == param_id,
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::ListTail(inner, _)
            | TypedExprKind::UnionPayload { value: inner, .. } => expr = inner,
            _ => return false,
        }
    }
}

fn param_is_directly_borrowed(expr: &TypedExpr, param_id: usize) -> bool {
    match &expr.kind {
        TypedExprKind::Borrow(place, _) | TypedExprKind::BorrowOperand(place) => {
            if place_root_is_local(place, param_id) {
                return true;
            }
            param_is_directly_borrowed(place, param_id)
        }
        TypedExprKind::Closure(_, caps) => caps
            .iter()
            .any(|c| matches!(c.kind, TypedExprKind::Local(id) if id == param_id)),
        _ => expr
            .children()
            .into_iter()
            .any(|c| param_is_directly_borrowed(c, param_id)),
    }
}

fn inherits_trap_span(function: &CheckedFunction) -> bool {
    function.origin.module == ModuleOrigin::Std
        || matches!(
            function.module.as_str(),
            "$builtin" | "$intrinsic" | "$to_string" | "$case"
        )
}

/// Std functions recognised directly by codegen (mirrors `Performance` entries in
/// `tests/std_name_ledger.rs`, excluding `cpu_kernel`, which is checked separately).
fn is_emitter_recognised(function: &CheckedFunction) -> bool {
    let base = function
        .name
        .split(".$mono.")
        .next()
        .unwrap_or(&function.name);
    match function.module.as_str() {
        "Array" => matches!(
            base,
            "len" | "create" | "init" | "replicate" | "zero_create"
        ),
        "String" => {
            matches!(base, "len" | "split")
                || super::strings::compact_replacement(function).is_some()
        }
        "Utf8String" => base == "len",
        "Domain" => base == "run",
        "Result" => matches!(
            base,
            "get"
                | "Bind"
                | "Bind2"
                | "BindReturn"
                | "Combine"
                | "Delay"
                | "Return"
                | "ReturnFrom"
                | "Run"
                | "Zero"
        ),
        "Maybe" => matches!(
            base,
            "Bind"
                | "Bind2"
                | "BindReturn"
                | "Combine"
                | "Delay"
                | "Return"
                | "ReturnFrom"
                | "Run"
                | "Zero"
        ),
        "IO" => true,
        _ => false,
    }
}

fn body_blocks_inline(expr: &TypedExpr) -> bool {
    matches!(
        expr.kind,
        TypedExprKind::Return(_)
            | TypedExprKind::Try(_)
            | TypedExprKind::Reraise
            | TypedExprKind::RaisedException
            | TypedExprKind::RoutineGo(_)
            | TypedExprKind::SelectWait(_)
    ) || expr.children().into_iter().any(body_blocks_inline)
}

fn count_local_uses(expr: &TypedExpr, target: usize) -> usize {
    if let TypedExprKind::Local(id) = expr.kind {
        return usize::from(id == target);
    }
    let mut total = 0usize;
    for child in expr.children() {
        total += count_local_uses(child, target);
    }
    total
}

fn has_callee_use(expr: &TypedExpr, target: usize) -> bool {
    match &expr.kind {
        TypedExprKind::Call(callee, args) => {
            if matches!(callee.kind, TypedExprKind::Local(id) if id == target) {
                return true;
            }
            has_callee_use(callee, target) || args.iter().any(|a| has_callee_use(a, target))
        }
        TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
            if matches!(rhs.kind, TypedExprKind::Local(id) if id == target) {
                return true;
            }
            has_callee_use(lhs, target) || has_callee_use(rhs, target)
        }
        _ => expr
            .children()
            .into_iter()
            .any(|c| has_callee_use(c, target)),
    }
}

fn replace_single_call_arg(expr: &mut TypedExpr, target: usize, replacement: &TypedExpr) -> bool {
    match &mut expr.kind {
        TypedExprKind::Call(_, args) => {
            for arg in args.iter_mut() {
                if matches!(arg.kind, TypedExprKind::Local(id) if id == target) {
                    *arg = replacement.clone();
                    return true;
                }
            }
            false
        }
        TypedExprKind::Block { bindings, result } => {
            for (_, init) in bindings.iter_mut() {
                if replace_single_call_arg(init, target, replacement) {
                    return true;
                }
            }
            replace_single_call_arg(result, target, replacement)
        }
        TypedExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            replace_single_call_arg(then_branch, target, replacement)
                || replace_single_call_arg(else_branch, target, replacement)
        }
        TypedExprKind::Match(matched) => matched
            .arms
            .iter_mut()
            .any(|arm| replace_single_call_arg(&mut arm.body, target, replacement)),
        _ => false,
    }
}

fn count_nodes(expr: &TypedExpr) -> usize {
    1 + expr.children().into_iter().map(count_nodes).sum::<usize>()
}

fn collect_locals(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    if let TypedExprKind::Local(id) = expr.kind {
        out.insert(id);
    }
    for child in expr.children() {
        collect_locals(child, out);
    }
}

/// Applies mandatory inline-parameter substitutions even after hitting depth/node budgets.
fn apply_subst_only(mut expr: TypedExpr, env_subst: &BTreeMap<usize, TypedExpr>) -> TypedExpr {
    if let TypedExprKind::Local(id) = expr.kind
        && let Some(rep) = env_subst.get(&id)
    {
        return rep.clone();
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        let taken = std::mem::replace(
            child,
            TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: child.span,
            },
        );
        *child = apply_subst_only(taken, env_subst);
        Ok(())
    });
    expr
}

fn expr_mentions_local(expr: &TypedExpr, target: usize) -> bool {
    matches!(expr.kind, TypedExprKind::Local(id) if id == target)
        || expr
            .children()
            .into_iter()
            .any(|c| expr_mentions_local(c, target))
}

fn is_effect_free_pattern_expr(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Int(_)
        | TypedExprKind::Float(_)
        | TypedExprKind::Rational(_)
        | TypedExprKind::String(_)
        | TypedExprKind::ByteString(_)
        | TypedExprKind::Bool(_)
        | TypedExprKind::Unit
        | TypedExprKind::Local(_)
        | TypedExprKind::Static(_)
        | TypedExprKind::Function(_)
        | TypedExprKind::GenericFunction(..)
        | TypedExprKind::Method(_)
        | TypedExprKind::GenericInteger(..)
        | TypedExprKind::GenericFloat(_)
        | TypedExprKind::ConstParam(_) => true,
        TypedExprKind::Borrow(inner, false)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::ReferenceOperand(inner)
        | TypedExprKind::Cast(inner)
        | TypedExprKind::Dereference(inner)
        | TypedExprKind::Field(inner, _)
        | TypedExprKind::Length(inner)
        | TypedExprKind::StringLength(inner)
        | TypedExprKind::UnionTag(inner)
        | TypedExprKind::UnionPayload { value: inner, .. }
        | TypedExprKind::Unary(_, inner)
        | TypedExprKind::SaturatingIndex(inner) => is_effect_free_pattern_expr(inner),
        TypedExprKind::Index(base, idx) => {
            is_effect_free_pattern_expr(base) && is_effect_free_pattern_expr(idx)
        }
        TypedExprKind::Binary(op, lhs, rhs) if *op != BinaryOp::Pipe => {
            is_effect_free_pattern_expr(lhs) && is_effect_free_pattern_expr(rhs)
        }
        TypedExprKind::Slice { value, start, end } => {
            is_effect_free_pattern_expr(value)
                && start.as_deref().is_none_or(is_effect_free_pattern_expr)
                && end.as_deref().is_none_or(is_effect_free_pattern_expr)
        }
        _ => false,
    }
}

fn match_arms_mention_local(arms: &[TypedMatchArm], target: usize) -> bool {
    arms.iter().any(|arm| {
        arm.alternatives.iter().any(|alt| {
            alt.steps
                .iter()
                .any(|step| expr_mentions_local(step.expression(), target))
                || alt
                    .bindings
                    .iter()
                    .any(|(_, proj)| expr_mentions_local(proj, target))
        }) || arm
            .guard
            .as_ref()
            .is_some_and(|g| expr_mentions_local(g, target))
            || expr_mentions_local(&arm.body, target)
    })
}

fn is_call_or_pipe_tail(expr: &TypedExpr) -> bool {
    match &unwrap_empty_block(expr).kind {
        TypedExprKind::Call(..) | TypedExprKind::Binary(BinaryOp::Pipe, ..) => true,
        TypedExprKind::Block { result, .. } => is_call_or_pipe_tail(result),
        _ => false,
    }
}

fn union_tag_test_case(step: &PatternStep, match_local: usize) -> Option<usize> {
    let PatternStep::Test(test) = step else {
        return None;
    };
    let TypedExprKind::Binary(BinaryOp::Equal, lhs, rhs) = &test.kind else {
        return None;
    };
    let TypedExprKind::UnionTag(inner) = &lhs.kind else {
        return None;
    };
    if !matches!(inner.kind, TypedExprKind::Local(id) if id == match_local) {
        return None;
    }
    let TypedExprKind::Int(k) = rhs.kind else {
        return None;
    };
    usize::try_from(k).ok()
}

fn is_simple_union_arm(match_local: usize, arm: &TypedMatchArm) -> bool {
    arm.guard.is_none()
        && arm.alternatives.len() == 1
        && arm.alternatives[0]
            .steps
            .iter()
            .all(|s| union_tag_test_case(s, match_local).is_some())
}

fn is_union_tag_match_shape(matched: &TypedMatch) -> bool {
    matches!(matched.value.ty, Type::Union(..))
        && matched
            .arms
            .iter()
            .any(|arm| is_simple_union_arm(matched.local.id, arm))
}

fn select_simple_union_arm(
    match_local: usize,
    arms: &[TypedMatchArm],
    case_id: usize,
) -> Option<usize> {
    for (idx, arm) in arms.iter().enumerate() {
        if !is_simple_union_arm(match_local, arm) {
            return None;
        }
        let steps = &arm.alternatives[0].steps;
        let mut all_match = true;
        for step in steps {
            let k = union_tag_test_case(step, match_local)?;
            if k != case_id {
                all_match = false;
                break;
            }
        }
        if all_match {
            return Some(idx);
        }
    }
    None
}

/// Whether evaluating `expr` leaves a shared-borrow temporary in the enclosing evaluation unit.
pub(super) fn lends_temporary(
    module: &CheckedModule,
    expr: &TypedExpr,
    types: &TypeContext<'_>,
) -> bool {
    match &expr.kind {
        TypedExprKind::Borrow(value, false)
            if !matches!(value.kind, TypedExprKind::Static(_))
                && value.ty.needs_drop(types)
                && (module.is_explicit_rvalue_borrow(expr, value) || !value.is_place()) =>
        {
            true
        }
        TypedExprKind::Block { .. }
        | TypedExprKind::Closure(..)
        | TypedExprKind::If { .. }
        | TypedExprKind::Match(_)
        | TypedExprKind::Try(_) => false,
        TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, _, _) => false,
        TypedExprKind::ForEach(fe) => lends_temporary(module, &fe.source, types),
        _ => expr
            .children()
            .into_iter()
            .any(|child| lends_temporary(module, child, types)),
    }
}

fn inspect_rule_h_tails(
    module: &CheckedModule,
    expr: &TypedExpr,
    types: &TypeContext<'_>,
    ctor_tails: &mut Vec<usize>,
    other_tails: &mut usize,
) -> bool {
    match &expr.kind {
        TypedExprKind::Block { bindings, result } => {
            if bindings.iter().any(|(l, _)| l.ty.needs_drop(types)) {
                return false;
            }
            inspect_rule_h_tails(module, result, types, ctor_tails, other_tails)
        }
        TypedExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            inspect_rule_h_tails(module, then_branch, types, ctor_tails, other_tails)
                && inspect_rule_h_tails(module, else_branch, types, ctor_tails, other_tails)
        }
        TypedExprKind::Match(m) => {
            if lends_temporary(module, &m.value, types)
                || m.local.ty.needs_drop(types)
                || m.arms.is_empty()
                || m.arms.iter().any(|arm| arm.body.ty != expr.ty)
            {
                return false;
            }
            for arm in &m.arms {
                for alt in &arm.alternatives {
                    if alt
                        .steps
                        .iter()
                        .any(|s| matches!(s, PatternStep::Bind(l, _) if l.ty.needs_drop(types)))
                    {
                        return false;
                    }
                    if alt.bindings.iter().any(|(l, _)| l.ty.needs_drop(types)) {
                        return false;
                    }
                }
                if !inspect_rule_h_tails(module, &arm.body, types, ctor_tails, other_tails) {
                    return false;
                }
            }
            true
        }
        _ if lends_temporary(module, expr, types) => false,
        TypedExprKind::Construct { case_id, .. } => {
            ctor_tails.push(*case_id);
            true
        }
        _ => {
            *other_tails += 1;
            true
        }
    }
}

fn add_mutated_roots(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    fn root_local(mut e: &TypedExpr) -> Option<usize> {
        loop {
            match &e.kind {
                TypedExprKind::Local(id) => return Some(*id),
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::Dereference(inner)
                | TypedExprKind::ReferenceOperand(inner)
                | TypedExprKind::UnionPayload { value: inner, .. } => e = inner,
                _ => return None,
            }
        }
    }
    match &expr.kind {
        TypedExprKind::Assign(place, _) | TypedExprKind::Borrow(place, true) => {
            if let Some(id) = root_local(place) {
                out.insert(id);
            }
        }
        TypedExprKind::Block { bindings, .. } => {
            for (l, _) in bindings {
                if l.mutable {
                    out.insert(l.id);
                }
            }
        }
        _ => {}
    }
    for child in expr.children() {
        add_mutated_roots(child, out);
    }
}

fn paths_overlap(a: &[usize], b: &[usize]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn has_field_violation(expr: &TypedExpr, used: &BTreeSet<(usize, Vec<usize>)>) -> bool {
    fn place_violation(place: &TypedExpr, used: &BTreeSet<(usize, Vec<usize>)>) -> bool {
        if let Some((id, path)) = field_place_path(place) {
            return used
                .iter()
                .any(|(ux, uq)| *ux == id && paths_overlap(&path, uq));
        }
        // Complex place (`Index`, `Dereference`, `UnionPayload`, ...): conservatively check root.
        let mut e = place;
        loop {
            match &e.kind {
                TypedExprKind::Local(id) => {
                    return used.iter().any(|(ux, _)| *ux == *id);
                }
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::Dereference(inner)
                | TypedExprKind::ReferenceOperand(inner)
                | TypedExprKind::UnionPayload { value: inner, .. }
                | TypedExprKind::ListTail(inner, _) => e = inner,
                _ => return false,
            }
        }
    }

    fn check_place_subexprs(place: &TypedExpr, used: &BTreeSet<(usize, Vec<usize>)>) -> bool {
        match &place.kind {
            TypedExprKind::Index(inner, idx) => {
                has_field_violation(idx, used) || check_place_subexprs(inner, used)
            }
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::UnionPayload { value: inner, .. }
            | TypedExprKind::ListTail(inner, _) => check_place_subexprs(inner, used),
            _ => false,
        }
    }

    match &expr.kind {
        TypedExprKind::Assign(place, val) => {
            if place_violation(place, used) || check_place_subexprs(place, used) {
                return true;
            }
            has_field_violation(val, used)
        }
        TypedExprKind::Borrow(place, true) => {
            place_violation(place, used) || check_place_subexprs(place, used)
        }
        TypedExprKind::Field(..) => {
            if field_place_path(expr).is_some() {
                return false;
            }
            expr.children()
                .into_iter()
                .any(|c| has_field_violation(c, used))
        }
        TypedExprKind::Local(id) => used.iter().any(|(ux, _)| *ux == *id),
        _ => expr
            .children()
            .into_iter()
            .any(|c| has_field_violation(c, used)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simplify_source(source: &str, options: Options) -> (CheckedModule, Cow<'_, CheckedModule>) {
        let module = crate::analyze(source).expect("source must analyze");
        let groups = escape::tail_groups(&module);
        let simplified = run(&module, options, &groups);
        // Boxed/leaked not possible; return owned copy for inspection.
        let owned_sim = Cow::Owned(simplified.into_owned());
        (module, owned_sim)
    }

    #[test]
    fn mode_parses_on_and_off() {
        assert_eq!(SimplifyMode::parse("on"), Some(SimplifyMode::On));
        assert_eq!(SimplifyMode::parse("off"), Some(SimplifyMode::Off));
        assert_eq!(SimplifyMode::parse("maybe"), None);
    }

    #[test]
    fn inlines_known_lambda_and_drops_unused_binding() {
        let source = "\
def run :: i64 -> i64 = \\x ->
    let f = \\a -> a + 1
    f x
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let f = sim.functions.iter().find(|f| f.name == "run").unwrap();
        let has_closure = has_kind(&f.body, &|k| matches!(k, TypedExprKind::Closure(..)));
        assert!(
            !has_closure,
            "expected lambda closure to be eliminated: {:?}",
            f.body
        );
    }

    #[test]
    fn respects_inline_never() {
        let source = "\
@inline(never)
def apply_fn :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x

def run :: i64 -> i64 = \\x -> apply_fn (\\a -> a + 1) x
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let f = sim.functions.iter().find(|f| f.name == "run").unwrap();
        let calls_apply = has_kind(
            &f.body,
            &|k| matches!(k, TypedExprKind::Call(callee, _) if matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id)) if sim.functions[id].name == "apply_fn")),
        );
        assert!(
            calls_apply,
            "@inline(never) function must not be inlined: {:?}",
            f.body
        );
    }

    #[test]
    fn skips_recursive_function_with_callback() {
        let source = "\
def rec walk :: i64 -> (i64 -> i64) -> i64 = \\n f ->
    if n <= 0 then 0 else walk (n - 1) f + f n

def run :: i64 -> i64 = \\x -> walk x (\\a -> a + 1)
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let f = sim.functions.iter().find(|f| f.name == "run").unwrap();
        let calls_walk = has_kind(
            &f.body,
            &|k| matches!(k, TypedExprKind::Call(callee, _) if matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id)) if sim.functions[id].name == "walk")),
        );
        assert!(
            calls_walk,
            "recursive function must not be inlined: {:?}",
            f.body
        );
    }

    #[test]
    fn skips_body_with_return() {
        let source = "\
def apply_ret :: (i64 -> i64) -> i64 -> i64 = \\f x ->
    if x < 0 then return 0
    f x

def run :: i64 -> i64 = \\x -> apply_ret (\\a -> a + 1) x
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let f = sim.functions.iter().find(|f| f.name == "run").unwrap();
        let calls_apply = has_kind(
            &f.body,
            &|k| matches!(k, TypedExprKind::Call(callee, _) if matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id)) if sim.functions[id].name == "apply_ret")),
        );
        assert!(
            calls_apply,
            "function containing return must not be inlined: {:?}",
            f.body
        );
    }

    #[test]
    fn skips_std_inline_when_traps_enabled() {
        let source = "\
def run :: i64 -> i64 = \\x ->
    match Some x with
    | Some v -> Maybe.bind (\\a -> Some (a + 1)) (Some v) |> Maybe.or 0
    | None -> 0
";
        let (_orig, sim_traps) = simplify_source(
            source,
            Options {
                traps: true,
                ..Options::default()
            },
        );
        let f = sim_traps
            .functions
            .iter()
            .find(|f| f.name == "run")
            .unwrap();
        let calls_maybe_bind = has_kind(
            &f.body,
            &|k| matches!(k, TypedExprKind::Call(callee, _) if matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id)) if sim_traps.functions[id].module == "Maybe" && sim_traps.functions[id].name.starts_with("bind"))),
        );
        assert!(
            calls_maybe_bind,
            "std function must not inline under --trap-info: {:?}",
            f.body
        );
    }

    #[test]
    fn keeps_unused_record_and_tuple_with_user_drop() {
        let source = "\
record Guard { id: i64 }
instance Drop<Guard> { fn drop _g = () }

def make_guard :: i64 -> i64 = \\x ->
    let _g = Guard { id: x }
    let _p = (x, Guard { id: x })
    x + 1
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let f = sim
            .functions
            .iter()
            .find(|f| f.name == "make_guard")
            .unwrap();
        let mut records = 0;
        let mut tuples = 0;
        fn count(expr: &TypedExpr, records: &mut usize, tuples: &mut usize) {
            match &expr.kind {
                TypedExprKind::Record(_) => *records += 1,
                TypedExprKind::Tuple(_) => *tuples += 1,
                _ => {}
            }
            for child in expr.children() {
                count(child, records, tuples);
            }
        }
        count(&f.body, &mut records, &mut tuples);
        assert_eq!(
            records, 2,
            "must preserve Guard record literals: {:?}",
            f.body
        );
        assert_eq!(tuples, 1, "must preserve tuple holding Guard: {:?}", f.body);
    }

    #[test]
    fn embeds_known_captures_and_is_deterministic() {
        let source = "\
def triple :: i64 -> i64 = \\x -> x * 3
def inc :: i64 -> i64 = \\x -> x + 1
def mk :: unit -> (i64 -> i64) = \\() -> triple >> inc
";
        let (orig, sim1) = simplify_source(source, Options::default());
        let sim2 = run(&orig, Options::default(), &escape::tail_groups(&orig));
        let mk1 = sim1.functions.iter().find(|f| f.name == "mk").unwrap();
        let mk2 = sim2.functions.iter().find(|f| f.name == "mk").unwrap();
        assert_eq!(format!("{:?}", mk1.body), format!("{:?}", mk2.body));
    }

    #[test]
    fn rule_g_eliminates_known_constructor_match() {
        let source = "\
union Opt<'a> = ONone | OSome of 'a

def some_case :: i64 -> i64 = \\x ->
    match OSome (x + 1) with
    | OSome v -> v * 2
    | ONone -> 0

def none_case :: i64 -> i64 = \\_x ->
    match ONone with
    | OSome v -> v * 2
    | ONone -> 7

def local_ctor_narrows :: i64 -> i64 = \\x ->
    let v = OSome x
    let first = match v with
        | OSome n -> n
        | ONone -> 0
    first + match v with
        | OSome n -> n + 1
        | ONone -> -1
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let some_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "some_case")
            .unwrap();
        assert!(
            !has_kind(&some_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "Rule G must remove match on Construct payload: {:?}",
            some_fn.body
        );
        let none_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "none_case")
            .unwrap();
        assert!(
            !has_kind(&none_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "Rule G must remove match on nullary Construct: {:?}",
            none_fn.body
        );
        let local_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "local_ctor_narrows")
            .unwrap();
        fn check_narrowed(expr: &TypedExpr) -> usize {
            let here = match &expr.kind {
                TypedExprKind::Match(m) => {
                    assert_eq!(m.arms.len(), 1, "Rule G must drop unselected arm");
                    1
                }
                _ => 0,
            };
            here + expr
                .children()
                .into_iter()
                .map(check_narrowed)
                .sum::<usize>()
        }
        assert_eq!(
            check_narrowed(&local_fn.body),
            2,
            "expected both matches over known ctor local to be narrowed: {:?}",
            local_fn.body
        );
    }

    #[test]
    fn rule_h_pushes_match_into_if_and_respects_drop_and_size_guards() {
        let source = "\
union Opt<'a> = ONone | OSome of 'a

def push_if :: i64 -> i64 = \\x ->
    match (if x > 0 then OSome (x * 2) else ONone) with
    | OSome v -> v + 5
    | ONone -> -1

def drop_inner_match :: i64 -> i64 = \\x ->
    let s = if x > 0 then OSome \"hi\" else ONone
    match (match s with | OSome t -> OSome t.length | ONone -> ONone) with
    | OSome n -> n + 1
    | ONone -> 0

def huge_arm_not_duplicated :: i64 -> i64 = \\x ->
    match (if x > 0 then OSome 1 elif x < 0 then OSome 2 else ONone) with
    | OSome v ->
        let a = v + 1
        let b = a + 2
        let c = b + 3
        let d = c + 4
        let e = d + 5
        let f = e + 6
        let g = f + 7
        a + b + c + d + e + f + g
    | ONone -> 0
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let push_fn = sim.functions.iter().find(|f| f.name == "push_if").unwrap();
        assert!(
            !has_kind(&push_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "Rule H + G must eliminate match over if returning constructors: {:?}",
            push_fn.body
        );
        let drop_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "drop_inner_match")
            .unwrap();
        assert!(
            has_kind(&drop_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "Rule H must keep outer match when inner match binds needs_drop local"
        );
        let huge_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "huge_arm_not_duplicated")
            .unwrap();
        let outer_is_match = matches!(huge_fn.body.kind, TypedExprKind::Match(_));
        assert!(
            outer_is_match,
            "Rule H must not duplicate arm exceeding DUPLICATE_ARM_NODES: {:?}",
            huge_fn.body
        );
    }

    #[test]
    fn triggers_4_and_5_collapse_custom_union_chain() {
        let source = "\
union Opt<'a> = ONone | OSome of 'a

def step1 :: i64 -> Opt<i64> = \\v -> if v > 0 then OSome (v * 2) else ONone
def step2 :: i64 -> Opt<i64> = \\v -> if v < 100 then OSome (v + 5) else ONone
def obind :: (i64 -> Opt<i64>) -> Opt<i64> -> Opt<i64> = \\f m ->
    match m with
    | OSome v -> f v
    | ONone -> ONone
def oor :: i64 -> Opt<i64> -> i64 = \\fallback m ->
    match m with
    | OSome v -> v
    | ONone -> fallback

def run :: i64 -> i64 = \\x ->
    step1 x |> obind step2 |> oor (-1)
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let run_fn = sim.functions.iter().find(|f| f.name == "run").unwrap();
        assert!(
            !has_kind(&run_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "triggers 4/5 + Rules G/H must collapse Opt chain: {:?}",
            run_fn.body
        );
        assert!(
            !has_kind(&run_fn.body, &|k| matches!(
                k,
                TypedExprKind::Construct { .. }
            )),
            "triggers 4/5 + Rules G/H must eliminate Opt constructors: {:?}",
            run_fn.body
        );
    }

    #[test]
    fn rule_g_preserves_user_drop_on_known_constructor() {
        let source = "\
union U = A | B
instance Drop<U> { fn drop _u = () }

def run :: unit -> i64 = \\() ->
    match A with
    | A -> 1
    | B -> 2
";
        let (_orig, sim) = simplify_source(source, Options::default());
        let run_fn = sim.functions.iter().find(|f| f.name == "run").unwrap();
        assert!(
            has_kind(&run_fn.body, &|k| matches!(k, TypedExprKind::Match(_))),
            "Rule G must preserve match when union has user Drop: {:?}",
            run_fn.body
        );
    }

    #[test]
    fn apply_subst_only_handles_unbound_params() {
        let source = "def f :: i64 -> i64 = \\x -> x + 1";
        let (orig, _) = simplify_source(source, Options::default());
        let f = orig.functions.iter().find(|f| f.name == "f").unwrap();
        let pid = f.parameters[0].id;
        let mut subst = BTreeMap::new();
        subst.insert(
            pid,
            TypedExpr {
                kind: TypedExprKind::Int(42),
                ty: Type::I64,
                span: Span::default(),
            },
        );
        let replaced = apply_subst_only(f.body.clone(), &subst);
        assert!(
            !has_kind(
                &replaced,
                &|k| matches!(k, TypedExprKind::Local(id) if *id == pid)
            ),
            "apply_subst_only must replace parameter even past limits: {:?}",
            replaced
        );
    }

    #[test]
    fn ga93_callback_through_wrappers_has_no_reference_typed_closure_or_function() {
        let source = "\
def scale :: (i64 -> i64) -> ref [i64] -> [i64] = \\f xs -> Array.map f xs
def total :: (i64 -> i64) -> ref [i64] -> i64 = \\f xs -> scale f xs |> Array.sum
def main_val :: unit -> i64 = \\() -> total (\\x -> x * 2) (ref [1, 2, 3])

def rec run_down :: (i64 -> i64) -> own i64 -> own i64 -> i64 = \\f n s -> if n == 0 then s else run_down f (n - 1) (s + f n)
@inline(never)
def keep :: (i64 -> i64) -> i64 -> i64 = \\f n -> f n + 1
def step :: (i64 -> i64) -> i64 -> i64 -> i64 = \\f s x -> s + f x
def double :: i64 -> i64 = \\x -> x * 2

def rec_inner :: (i64 -> i64) -> i64 -> i64 = \\f n -> run_down f n 0
def rec_outer :: (i64 -> i64) -> i64 -> i64 = \\f n -> rec_inner f n
def by_recursion :: i64 -> i64 = \\k -> rec_outer (\\x -> x * k) 3

def keep_inner :: (i64 -> i64) -> i64 -> i64 = \\f n -> keep f n
def keep_outer :: (i64 -> i64) -> i64 -> i64 = \\f n -> keep_inner f n
def by_never_inlined :: i64 -> i64 = \\k -> keep_outer (\\x -> x * k) 3

def fold_inner :: (i64 -> i64) -> ref [i64] -> i64 = \\f xs -> Array.fold (step f) 0 xs
def fold_outer :: (i64 -> i64) -> ref [i64] -> i64 = \\f xs -> xs |> fold_inner f
def by_partial :: i64 -> i64 = \\k -> fold_outer (\\x -> x * k) (ref [1i64, 2, 3])

def init_inner :: (i64 -> i64) -> i64 -> i64 = \\f n -> Array.init n f |> Array.sum
def init_middle :: (i64 -> i64) -> i64 -> i64 = \\f n -> init_inner f n
def init_outer :: ref (i64 -> i64) -> i64 -> i64 = \\f n -> init_middle f n
def by_three :: i64 -> i64 = \\n -> init_outer double n
";
        let (_orig, sim) = simplify_source(source, Options::default());
        for func in &sim.functions {
            assert!(
                !has_expr(&func.body, &|e| {
                    matches!(
                        e.kind,
                        TypedExprKind::Closure(..) | TypedExprKind::Function(_)
                    ) && matches!(e.ty, Type::Reference(..))
                }),
                "function {} contains reference-typed Closure/Function: {:?}",
                func.name,
                func.body
            );
        }
    }

    #[test]
    fn ga94_non_returning_let_else_arms_stay_inside_match() {
        let source = "\
def find :: i64 -> Maybe<i64> = \\id -> if id % 3 == 0 then None else Some (id * 15)
def price :: i64 -> Maybe<f64> = \\id -> if id % 3 == 0 then None else Some (id as f64 * 1.5)

def labels :: i64 -> i64 = \\n ->
    let mut text = \"\"
    for id in 1 ..= n do
        let label = { let Some p = find id else { break }; $\"<{p}\" }
        text = text + label
    text.length

def nested :: i64 -> i64 = \\n ->
    let mut sum = 0i64
    let mut skipped = 0i64
    for id in 1 ..= n do
        let cost = { let Some p = find id else { skipped = skipped + 1; if id > 5 then break else continue }; p * 2 }
        sum = sum + cost
    sum * 10 + skipped

def inside :: i64 -> f64 = \\n ->
    let mut sum = 0.0
    for id in 1 ..= n do
        let cost = match { let Some p = price id else { continue }; if p > 3.0 then Some p else None } with
            | Some v -> v
            | None -> 0.5
        sum = sum + cost
    sum

def after :: i64 -> f64 = \\n ->
    let mut sum = 0.0
    for id in 1 ..= n do
        let cost = { let Some p = price id else { continue; \"never\" }; p * 2.0 }
        sum = sum + cost
    sum
";
        fn assert_exits_guarded(expr: &TypedExpr, in_mismatched_arm: bool, fn_name: &str) {
            match &expr.kind {
                TypedExprKind::Break | TypedExprKind::Continue => {
                    assert!(
                        in_mismatched_arm,
                        "GA94: Break/Continue escaped mismatched match arm in {fn_name}: {expr:?}"
                    );
                }
                TypedExprKind::Match(m) => {
                    assert_exits_guarded(&m.value, in_mismatched_arm, fn_name);
                    for arm in &m.arms {
                        let mismatched = arm.body.ty != expr.ty;
                        if let Some(guard) = &arm.guard {
                            assert_exits_guarded(guard, in_mismatched_arm, fn_name);
                        }
                        assert_exits_guarded(&arm.body, in_mismatched_arm || mismatched, fn_name);
                    }
                }
                _ => {
                    for child in expr.children() {
                        assert_exits_guarded(child, in_mismatched_arm, fn_name);
                    }
                }
            }
        }
        let (_orig, sim) = simplify_source(source, Options::default());
        for name in ["labels", "nested", "inside", "after"] {
            let func = sim.functions.iter().find(|f| f.name == name).unwrap();
            assert_exits_guarded(&func.body, false, name);
        }
    }

    #[test]
    fn ga76_rule_h_kept_arm_and_rewrite_place_substitute_all_params() {
        let mut upd_chain = String::new();
        for i in 1..=30 {
            upd_chain.push_str(&format!("if n == {i} then {i} else "));
        }
        let rd_terms = std::iter::repeat_n("rd (ref q.x)", 30)
            .collect::<Vec<_>>()
            .join(" + ");
        let source = format!(
            "\
union U = A | B of i64 | C of (i64 * i64)
union Ud = UdA | UdB of i64 | UdC of (i64 * i64)
instance Drop<Ud> {{ fn drop _u = () }}
record P {{ x: i64, y: i64 }}

def r1a :: i64 -> Result<i64, i64> -> i64 = \\k u ->
    match u with
    | Result.Ok n ->
        match (if n > k then Result.Ok (n, k) else Result.Error n) with
        | Result.Ok (p, q) -> p - q + k
        | Result.Error e -> e
    | Result.Error _ -> k
def run1a :: unit -> i64 = \\() -> r1a 5 (Result.Ok 9) + r1a 5 (Result.Ok 2)

def r1e :: i64 -> i64 = \\n -> {{
    let g = \\k -> (match (if n > 0 then C (n, 1) else C (n, 2)) with | C (p, q) -> p + q + k | _ -> 0);
    g 5 + g 6
}}

def r1h :: i64 -> i64 = \\n -> {{
    let g = \\k -> (match (if n > 0 then UdB (n + 1) else UdB (n + 2)) with | UdB p -> p + k | _ -> 0);
    g 5 + g 6
}}

def rd :: ref i64 -> i64 = \\r -> deref r
def app2a :: (i64 -> i64) -> P -> i64 = \\g q -> g 1 + {rd_terms}
def run2a :: P -> i64 = \\p -> app2a (\\v -> v * 2) p

def upd2b :: (i64 -> i64) -> i64 -> ref mut P -> i64 = \\g n r ->
    {upd_chain} {{ r.x = g r.x; r.x }}
def run2b :: i64 -> i64 = \\n ->
    let mut p = P {{ x: n, y: 2 }}
    upd2b (\\v -> v + 1000) n (ref mut p)
"
        );
        let module = crate::analyze_current(&source).expect("ga76 source must analyze");
        let sim = run(&module, Options::default(), &escape::tail_groups(&module));
        assert!(sim.functions.iter().any(|f| f.name == "run1a"));
        assert!(sim.functions.iter().any(|f| f.name == "run2b"));
    }

    #[test]
    fn gb85_rule_h_skips_inner_match_whose_subject_lends_temporary() {
        let source = r#"
record Guard { id: i64 }
instance Drop<Guard> {
    fn drop _g = ()
}
def rec work :: ref mut i64 -> i64 -> i64 = \log v ->
    if v > 10 then work log (v - 1) else { deref log = deref log * 10 + v; 0 }
def look :: Maybe<ref Guard> -> i64 = \m ->
    match m with
    | Maybe.Some g -> g.id
    | Maybe.None -> 0
def run_case :: bool -> i64 -> i64 = \flag n ->
    let mut log = 0
    let log_ref = ref mut log
    let tag = {
        if flag then
            match Maybe.Some (ref (Guard { id: n })) with
            | Maybe.Some g -> if look (Maybe.Some g) >= 0 then Result.Ok 1 else Result.Error 1
            | Maybe.None -> Result.Error 0
        else
            Result.Error 0
    }
    let _ = match tag with
        | Result.Ok _ -> work log_ref 2
        | Result.Error _ -> 0
    log
"#;
        let module = crate::analyze_current(source).expect("gb85 match subject source");
        let sim = run(&module, Options::default(), &escape::tail_groups(&module));
        let run_fn = sim
            .functions
            .iter()
            .find(|f| f.name == "run_case")
            .expect("run_case");
        let types = module.types();
        assert!(
            has_kind(
                &run_fn.body,
                &|k| matches!(k, TypedExprKind::Match(m) if lends_temporary(&module, &m.value, &types))
            ),
            "expected inner match lending temporary Guard to remain in run_case"
        );
        assert!(
            !has_kind(
                &run_fn.body,
                &|k| matches!(k, TypedExprKind::Match(m) if lends_temporary(&module, &m.value, &types)
                && m.arms.iter().any(|arm| has_kind(&arm.body, &|inner| matches!(inner, TypedExprKind::Call(c, _) if matches!(&c.kind, TypedExprKind::Function(FunctionRef::User(id)) if module.functions[*id].name == "work")))))
            ),
            "Rule H moved work into a match whose subject lends a temporary"
        );
    }

    fn has_expr(expr: &TypedExpr, pred: &impl Fn(&TypedExpr) -> bool) -> bool {
        pred(expr) || expr.children().into_iter().any(|c| has_expr(c, pred))
    }

    fn has_kind(expr: &TypedExpr, pred: &impl Fn(&TypedExprKind) -> bool) -> bool {
        pred(&expr.kind) || expr.children().into_iter().any(|c| has_kind(c, pred))
    }
}
