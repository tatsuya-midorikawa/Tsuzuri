//! PR70: Generic typed-AST simplification pass (Phase 1: Rules A-F).
//!
//! Runs after `ce_inline::inline_std_sync_ces` and `io_direct::run_direct_io`, before reachability
//! and emission tables are built. Rewrites existing `TypedExpr` trees in place without introducing
//! any new intermediate representation:
//! - Rule A: records immutable known function values and field paths of record/tuple literals.
//! - Rule B: propagates known function values out of blocks (hoisting `!needs_drop` bindings when
//!   allowed).
//! - Rule C: resolves saturated, partial, chained, piped, and over-applied calls to known functions.
//! - Rule D: inlines non-recursive `$lambda` calls, calls receiving known function arguments, and
//!   immediately applied calls returning function values, preserving evaluation and drop order.
//! - Rule E: embeds known function captures into cloned `$lambda` functions.
//! - Rule F: drops unused pure immutable bindings and folds trivial wrapper blocks.
//!
//! Skipped for `-g`, `--coverage`, and `--overflow-report`. With `--trap-info`, functions that
//! inherit the caller's trap span are not inlined.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    CheckedFunction, CheckedModule, FunctionParameters, FunctionRef, Local, ModuleOrigin,
    Signature, Type, TypeContext, TypedExpr, TypedExprKind,
};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::syntax::{BinaryOp, InlineHint, Provenance, Visibility};

use super::{call_specialization, ce_inline, cpu_kernel, escape};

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
    #[allow(dead_code)]
    pub wasm: bool,
    #[allow(dead_code)]
    pub wasm_limited_heap: bool,
}

const INLINE_BODY_NODES: usize = 256;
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
pub(super) fn run(module: &CheckedModule, options: Options) -> Cow<'_, CheckedModule> {
    if module.functions.is_empty() {
        return Cow::Borrowed(module);
    }
    let mut simplifier = Simplifier::new(module, options);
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
    env_fields: BTreeMap<(usize, Vec<usize>), Known>,
    used_fields: BTreeSet<(usize, Vec<usize>)>,
    disable_field_tracking: bool,
    env_subst: BTreeMap<usize, TypedExpr>,
    /// Tracks Rule D kind-1 parameters and Rule E embedded captures whose binding was omitted.
    /// The flag is set to `true` if the local appears in a value position with non-empty `bound`.
    pending_mat: BTreeMap<usize, (Known, bool)>,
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
            env_fields: BTreeMap::new(),
            used_fields: BTreeSet::new(),
            disable_field_tracking,
            env_subst: BTreeMap::new(),
            pending_mat: BTreeMap::new(),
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

pub(super) struct Simplifier<'a> {
    module: &'a CheckedModule,
    original_len: usize,
    new_lambdas: Vec<CheckedFunction>,
    recursive: Vec<bool>,
    body_nodes: Vec<usize>,
    options: Options,
    next_local: usize,
    changed: bool,
}

impl<'a> Simplifier<'a> {
    fn new(module: &'a CheckedModule, options: Options) -> Self {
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
        let mut borrowed = matches!(outer_ty, Type::Reference(_, false));
        loop {
            match &expr.kind {
                TypedExprKind::Borrow(inner, false)
                | TypedExprKind::BorrowOperand(inner)
                | TypedExprKind::ReferenceOperand(inner) => {
                    borrowed = true;
                    expr = inner;
                }
                TypedExprKind::Dereference(inner) => {
                    borrowed = false;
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

    fn materialize(&self, known: &Known) -> TypedExpr {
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
        if state.budget_exhausted || state.depth_limit_reached() {
            return expr;
        }
        match expr.kind {
            TypedExprKind::Local(id) => self.rewrite_local(id, expr.ty, expr.span, state),
            TypedExprKind::Dereference(inner) => {
                let rewritten_inner = self.rewrite(*inner, state);
                // Rule D kind 3/5: Dereference(Borrow(place, _)) -> place.
                if let TypedExprKind::Borrow(ref place, _) = rewritten_inner.kind
                    && place.ty == expr.ty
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
                self.rewrite_block(bindings, *result, expr.ty, expr.span, state)
            }
            TypedExprKind::Closure(id, caps) => {
                self.rewrite_closure(id, caps, expr.ty, expr.span, state)
            }
            TypedExprKind::Call(callee, args) => {
                self.rewrite_call(*callee, args, expr.ty, expr.span, state)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                self.rewrite_pipe(*lhs, *rhs, expr.ty, expr.span, state)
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
                    if known.bound.is_empty() {
                        state.changed = true;
                        let borrowed = matches!(known.ty, Type::Reference(_, false));
                        return self.materialize(&known.with_outer_ty(
                            rebuilt.ty,
                            rebuilt.span,
                            borrowed,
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
            return expr;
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
                {
                    state.changed = true;
                    return (**place).clone();
                }
                state.depth += 1;
                let rewritten_inner = self.rewrite(*inner, state);
                state.depth -= 1;
                if let TypedExprKind::Borrow(ref place, _) = rewritten_inner.kind
                    && place.ty == expr.ty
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
            if known.bound.is_empty() {
                state.changed = true;
                let borrowed = matches!(known.ty, Type::Reference(_, false));
                return self.materialize(&known.with_outer_ty(ty, span, borrowed));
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
        state: &mut FnState,
    ) -> TypedExpr {
        let mut saved_known: Vec<(usize, Option<Known>)> = Vec::new();
        let mut saved_fields: Vec<SavedFieldEntry> = Vec::new();
        let mut saved_mut: Vec<usize> = Vec::new();
        let mut new_bindings: Vec<(Local, TypedExpr)> = Vec::with_capacity(bindings.len());

        for (local, init) in bindings {
            let mut rewritten_init = self.rewrite(init, state);
            if local.mutable && state.mutated.insert(local.id) {
                saved_mut.push(local.id);
            }
            if !local.mutable && !state.mutated.contains(&local.id) {
                if let Some((hoisted, known)) =
                    self.extract_known_with_block(&rewritten_init, state, true)
                {
                    if !hoisted.is_empty() {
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
            }
            if !state.disable_field_tracking {
                self.record_field_knowns(local.id, &rewritten_init, state, &mut saved_fields);
            }
            new_bindings.push((local, rewritten_init));
        }

        let rewritten_result = self.rewrite(result, state);

        // Restore block-local environments AFTER Rule F cleanup so `is_pure_binding_init` sees them.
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
            state.changed = true;
            return rewritten_result;
        }
        if kept.len() == 1
            && !kept[0].0.mutable
            && matches!(rewritten_result.kind, TypedExprKind::Local(id) if id == kept[0].0.id)
        {
            state.changed = true;
            return kept.pop().unwrap().1;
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

    fn record_field_knowns(
        &self,
        root_local: usize,
        init: &TypedExpr,
        state: &mut FnState,
        saved_fields: &mut Vec<SavedFieldEntry>,
    ) {
        fn walk(
            simplifier: &Simplifier<'_>,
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
        let aborted = embedded_entries
            .iter()
            .any(|(l, _)| lambda_state.pending_mat.get(&l.id).is_some_and(|(_, u)| *u));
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
            if let Some(applied) =
                self.apply_known_call(known, flat_args, false, &group_types, head_hoist, state)
            {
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
        if let Some((head_hoist, known)) =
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
                if let Some(applied) =
                    self.apply_known_call(known, all_args, true, &group_types, head_hoist, state)
                {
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
    fn apply_known_call(
        &mut self,
        known: Known,
        raw_args: Vec<TypedExpr>,
        is_pipe: bool,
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
            let callee = self.materialize(&known);
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), rewritten_args),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        }

        let sat_count = arity - bound_len;
        let is_over_applied = total > arity;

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
                let callee = self.materialize(&known);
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
                    &rest_groups,
                    pre.clone(),
                    state,
                ) {
                    return Some(applied);
                }
            }
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(sat_result), rewritten_rest),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(pre, call, outer_span));
        }

        // Saturated call (`total == arity`).
        let sat_args: Vec<TypedExpr> = if is_pipe {
            let mut raw = raw_args;
            let piped = raw.pop()?;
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
            let callee = self.materialize(&known);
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

    fn apply_already_rewritten(
        &mut self,
        known: Known,
        sat_args: Vec<TypedExpr>,
        is_pipe: bool,
        group_types: &[(usize, Type, Span)],
        head_hoist: Vec<(Local, TypedExpr)>,
        state: &mut FnState,
    ) -> Option<TypedExpr> {
        let func = self.func(known.function)?.clone();
        let arity = func.parameters.len();
        let bound_len = known.bound.len();
        let (_, outer_ty, outer_span) = group_types.last()?.clone();
        if bound_len + sat_args.len() == arity {
            let eval_order: Vec<usize> = if is_pipe {
                let last = sat_args.len() - 1;
                let mut order = Vec::with_capacity(sat_args.len());
                order.push(last);
                order.extend(0..last);
                order
            } else {
                (0..sat_args.len()).collect()
            };
            if self.can_inline_with_triggers(known.function, &func, &known, &sat_args, false, state)
                && let Some(inlined) = self.inline_call(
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
            {
                return Some(wrap_bindings(head_hoist, inlined, outer_span));
            }
            let callee = self.materialize(&known);
            let call = TypedExpr {
                kind: TypedExprKind::Call(Box::new(callee), sat_args),
                ty: outer_ty,
                span: outer_span,
            };
            return Some(wrap_bindings(head_hoist, call, outer_span));
        }
        if bound_len + sat_args.len() < arity {
            let callee = self.materialize(&known);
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
        let sat_result =
            if self.can_inline_with_triggers(known.function, &func, &known, &rest, true, state) {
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
                        let callee = self.materialize(&known);
                        TypedExpr {
                            kind: TypedExprKind::Call(Box::new(callee), rest),
                            ty: sat_ty,
                            span: outer_span,
                        }
                    }
                }
            } else {
                let callee = self.materialize(&known);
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
                &rest_groups,
                pre,
                state,
            );
        }
        let call = TypedExpr {
            kind: TypedExprKind::Call(Box::new(sat_result), remaining),
            ty: outer_ty,
            span: outer_span,
        };
        Some(wrap_bindings(pre, call, outer_span))
    }

    fn can_inline_with_triggers(
        &self,
        func_id: usize,
        func: &CheckedFunction,
        known: &Known,
        args: &[TypedExpr],
        immediately_applied: bool,
        state: &mut FnState,
    ) -> bool {
        if state.budget_exhausted || state.depth_limit_reached() {
            return false;
        }
        if !self.can_inline_function(func_id, INLINE_BODY_NODES) {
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

        if !(trigger_lambda || bound_fn || arg_fn || trigger_over) {
            return false;
        }
        state.can_add_nodes(self.func_nodes(func_id))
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
        let mut kind1_entries: Vec<(usize, Local, Known)> = Vec::new();
        let mut subst_entries: Vec<(usize, TypedExpr)> = Vec::new();
        let mut drop_binding_count: usize = 0;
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
                    kind1_entries.push((pre_slots.len(), local, k));
                    pre_slots.push(None);
                }
                KnownArg::Atom(atom) if !param.mutable => {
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
                kind1_entries.push((pre_slots.len(), local, k));
                pre_slots.push(None);
                continue;
            }

            // Kind 2: atom into immutable param.
            if !param.mutable
                && let Some(atom) = self.is_atom(&arg, state)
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

            // Kind 4 (`Borrow` with complex place or mutable param) and Kind 6 (by-value binding).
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

        // Preserve drop order: if >= 2 needs_drop bindings (kind 5/6), reject pipe or kind-6-before-kind-5.
        if drop_binding_count >= 2 && (is_pipe || drop_order_unsafe) {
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
        for (_, local, known) in &kind1_entries {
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
        let rewritten_body = self.rewrite(body, state);
        state.depth -= 1;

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
        for (slot_idx, local, known) in kind1_entries {
            let used = state.pending_mat.get(&local.id).is_some_and(|(_, u)| *u);
            if used {
                if known.borrowed {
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
                    pre_slots[slot_idx] = Some((local, mat));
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
        if kept_rev.is_empty() {
            let mut res = rewritten_body;
            res.ty = result_ty;
            return Some(res);
        }
        if kept_rev.len() == 1
            && !kept_rev[0].0.mutable
            && matches!(rewritten_body.kind, TypedExprKind::Local(id) if id == kept_rev[0].0.id)
        {
            let mut res = kept_rev.pop().unwrap().1;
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

fn param_is_directly_borrowed(expr: &TypedExpr, param_id: usize) -> bool {
    match &expr.kind {
        TypedExprKind::Borrow(place, _) => {
            if matches!(place.kind, TypedExprKind::Local(id) if id == param_id) {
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
            "fold"
                | "fold_back"
                | "foldr"
                | "foldr_back"
                | "map"
                | "mapi"
                | "mapir"
                | "mapr"
                | "filter"
                | "where"
                | "len"
                | "create"
                | "init"
                | "replicate"
                | "zero_create"
        ),
        "String" => matches!(base, "len" | "split"),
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
        let simplified = run(&module, options);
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
        let sim2 = run(&orig, Options::default());
        let mk1 = sim1.functions.iter().find(|f| f.name == "mk").unwrap();
        let mk2 = sim2.functions.iter().find(|f| f.name == "mk").unwrap();
        assert_eq!(format!("{:?}", mk1.body), format!("{:?}", mk2.body));
    }

    fn has_kind(expr: &TypedExpr, pred: &impl Fn(&TypedExprKind) -> bool) -> bool {
        pred(&expr.kind) || expr.children().into_iter().any(|c| has_kind(c, pred))
    }
}
