//! PR71 Phase 2: Single-law producer-consumer stream fusion on typed AST.
//!
//! Eliminates intermediate collections when a producer `P` is consumed by a single matching loop
//! or comprehension `C` in the same function:
//! - `P1` (builder): `let mut b = Vec.with_cap n` (bounded) or `Vec.empty()` (growing), used only
//!   via `Vec.__push_within` (bounded) or `Vec.push_mut` / `Vec.__push_mut` (growing), finished by
//!   `Vec.to_array`, `Vec.__into_array`, `Array.to_list (Vec.to_array|Vec.__into_array)`, or `b`.
//! - `P2` (comprehension): `NewArray(n, init)` or `NewList(n, init)`.
//! - `C1`: `for x in t do K` (`TypedExprKind::ForEach`).
//! - `C2`: `for i in 0 ..< t.length do K` (`ForRange`) where `t` is used only as `t[i]`.
//! - `C3`: `new [U](t.length, \i -> e)` where `t` is used only as `t[i]`.
//!
//! Side conditions E1-E7 (single use, non-drop element type, `FUSION_FORBIDDEN_FOLD` /
//! `FUSION_FORBIDDEN_MAP`, early-exit safety, write/read disjointness, and WASM limited-heap
//! preservation via `Builtin::WasmHeapFits`) are enforced before rewriting. No std function names
//! are matched: producers and consumers are recognized solely by builtin enums and AST shapes.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::check::effects::{
    Effect, EffectSet, FUSION_FORBIDDEN_FOLD, FUSION_FORBIDDEN_MAP, FusionEffects,
};
use crate::check::{
    Builtin, BuiltinInstance, CheckedFunction, CheckedModule, FunctionRef, Local, ModuleOrigin,
    Type, TypeContext, TypedExpr, TypedExprKind, TypedForRange,
};
use crate::diagnostic::Span;
use crate::syntax::{BinaryOp, InlineHint, Provenance};

use super::{call_specialization, ce_inline, escape, simplify};

const MAX_FORWARD_DEPTH: usize = 3;
const DUPLICATE_BODY_NODES: usize = 64;
const MAX_PASSES_PER_FN: usize = 8;

type Binding = (Local, TypedExpr);
type IndexFnBody = (Local, TypedExpr, Vec<Binding>);

/// Runs single-law fusion across all eligible functions in `module`.
/// Returns `Cow::Borrowed(module)` without computing `FusionEffects` when no candidate is found.
pub(super) fn run(module: &CheckedModule, options: simplify::Options) -> Cow<'_, CheckedModule> {
    if module.functions.is_empty() {
        return Cow::Borrowed(module);
    }
    let mut recursive: Option<Vec<bool>> = None;
    let mut effects: Option<FusionEffects> = None;
    let mut next_local: Option<usize> = None;
    let mut new_bodies: Vec<Option<TypedExpr>> = Vec::with_capacity(module.functions.len());
    let mut changed = false;

    for id in 0..module.functions.len() {
        let func = &module.functions[id];
        if !has_fusion_candidate(func, module) {
            new_bodies.push(None);
            continue;
        }
        let rec = recursive.get_or_insert_with(|| escape::recursive_functions(module));
        let next_id = next_local
            .get_or_insert_with(|| ce_inline::max_local_id_in_module(module).saturating_add(1));
        let mut ctx = FusionCtx {
            module,
            recursive: rec,
            effects: &mut effects,
            options,
            next_local: next_id,
            fn_params: func.parameters.iter().map(|p| p.id).collect(),
            fn_mutated: call_specialization::mutated_locals(func),
        };
        let mut body = func.body.clone();
        let mut fn_changed = false;
        for _ in 0..MAX_PASSES_PER_FN {
            let Some(next) = ctx.rewrite_expr(body.clone(), &BTreeMap::new(), false) else {
                break;
            };
            body = next;
            fn_changed = true;
            ctx.fn_mutated = collect_mutated(&body);
        }
        if fn_changed {
            changed = true;
            new_bodies.push(Some(body));
        } else {
            new_bodies.push(None);
        }
    }

    if !changed {
        return Cow::Borrowed(module);
    }
    let mut cloned = module.clone();
    for (id, body) in new_bodies.into_iter().enumerate() {
        if let Some(body) = body {
            cloned.functions[id].body = body;
        }
    }
    Cow::Owned(cloned)
}

struct FusionCtx<'a> {
    module: &'a CheckedModule,
    recursive: &'a [bool],
    effects: &'a mut Option<FusionEffects>,
    options: simplify::Options,
    next_local: &'a mut usize,
    fn_params: BTreeSet<usize>,
    fn_mutated: BTreeSet<usize>,
}

impl<'a> FusionCtx<'a> {
    fn types(&self) -> TypeContext<'_> {
        self.module.types()
    }

    fn fresh_local_id(&mut self) -> usize {
        let id = *self.next_local;
        *self.next_local = self.next_local.saturating_add(1);
        id
    }

    fn fresh_local(&mut self, name: &str, ty: Type, mutable: bool, span: Span) -> Local {
        Local {
            id: self.fresh_local_id(),
            ty,
            name: name.to_string(),
            mutable,
            span,
            provenance: Provenance::Generated,
        }
    }

    /// Binds an inlined parameter to `init`. When `init` borrows (via `Borrow` or an unwrapped
    /// `BorrowOperand`) an owned non-place temporary that needs dropping (e.g. `ref (p ())`),
    /// materializes an owning local first so lexical scope drop frees the temporary at the end of
    /// the enclosing block instead of leaking it.
    fn push_param_binding(
        &mut self,
        out: &mut Vec<(Local, TypedExpr)>,
        fresh: Local,
        init: TypedExpr,
        moved_by_call: bool,
    ) -> Option<TypedExpr> {
        let borrow_needs_owner = if let TypedExprKind::Borrow(inner, _) = &init.kind {
            !inner.is_place() && inner.ty.needs_drop(&self.types())
        } else {
            false
        };
        if borrow_needs_owner && let TypedExprKind::Borrow(inner, mutable) = init.kind {
            let owner = self.fresh_local("$fuse_own", inner.ty.clone(), false, init.span);
            let borrow = TypedExpr {
                kind: TypedExprKind::Borrow(
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Local(owner.id),
                        ty: inner.ty.clone(),
                        span: init.span,
                    }),
                    mutable,
                ),
                ty: init.ty.clone(),
                span: init.span,
            };
            out.push((owner, *inner));
            out.push((fresh, borrow.clone()));
            return Some(borrow);
        }
        if let Type::Reference(_, is_mut) = fresh.ty
            && !matches!(init.ty, Type::Reference(..))
        {
            let needs_owner =
                (moved_by_call || !init.is_place()) && init.ty.needs_drop(&self.types());
            let borrow = if needs_owner {
                let owner = self.fresh_local("$fuse_own", init.ty.clone(), false, init.span);
                let owner_ref = TypedExpr {
                    kind: TypedExprKind::Local(owner.id),
                    ty: init.ty.clone(),
                    span: init.span,
                };
                out.push((owner, init));
                TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(owner_ref), is_mut),
                    ty: fresh.ty.clone(),
                    span: fresh.span,
                }
            } else {
                let span = init.span;
                TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(init), is_mut),
                    ty: fresh.ty.clone(),
                    span,
                }
            };
            out.push((fresh, borrow.clone()));
            return Some(borrow);
        }
        out.push((fresh, init));
        None
    }

    fn delayed_drop_allowed(
        &mut self,
        timing: DropTiming,
        tail_bindings: &[Binding],
        result: Option<&TypedExpr>,
        extra_alloc: bool,
        alias_refs: &BTreeMap<usize, &TypedExpr>,
        span: Span,
    ) -> bool {
        let has_tail = !tail_bindings.is_empty()
            || result.is_some_and(|r| !matches!(r.kind, TypedExprKind::Unit));
        match timing {
            DropTiming::Unaffected => true,
            DropTiming::Observable => false,
            DropTiming::MemoryOnly => {
                if (!has_tail && !extra_alloc) || !self.options.wasm_limited_heap {
                    return true;
                }
                if extra_alloc {
                    return false;
                }
                let tail_expr = TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: tail_bindings.to_vec(),
                        result: Box::new(result.cloned().unwrap_or(TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: Type::Unit,
                            span,
                        })),
                    },
                    ty: Type::Unit,
                    span,
                };
                let fe = self.fusion_effects().clone();
                fe.expr_disjoint_from(
                    self.module,
                    &tail_expr,
                    EffectSet::of(&[Effect::Alloc]),
                    alias_refs,
                )
            }
        }
    }

    fn fusion_effects(&mut self) -> &FusionEffects {
        let module = self.module;
        let wasm_limited_heap = self.options.wasm_limited_heap;
        let wasm32 = self.options.wasm && !self.options.memory64;
        self.effects
            .get_or_insert_with(|| FusionEffects::of_target(module, wasm_limited_heap, wasm32))
    }

    fn can_expand_fn(&self, id: usize) -> bool {
        if self.recursive.get(id).copied().unwrap_or(true) {
            return false;
        }
        let Some(f) = self.module.functions.get(id) else {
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
            || f.is_once
            || f.owned_captures
        {
            return false;
        }
        if self.options.traps && inherits_trap_span(f) {
            return false;
        }
        if matches!(
            f.body.kind,
            TypedExprKind::HostCall(..) | TypedExprKind::DynDispatch { .. } | TypedExprKind::Error
        ) {
            return false;
        }
        !body_blocks_expansion(&f.body)
    }

    fn rewrite_expr(
        &mut self,
        expr: TypedExpr,
        aliases: &BTreeMap<usize, TypedExpr>,
        in_loop: bool,
    ) -> Option<TypedExpr> {
        // First try rewriting this node directly (consumer over producer).
        if let Some(fused) = self.try_fuse_node(&expr, aliases, in_loop) {
            return Some(fused);
        }

        // Otherwise recurse into subexpressions (outer-to-inner, stopping on first rewrite per pass
        // so the caller loops and exposes newly fused stages cleanly).
        let span = expr.span;
        let ty = expr.ty.clone();
        match expr.kind {
            TypedExprKind::Block { bindings, result } => {
                let mut inner_aliases = aliases.clone();
                let mut out_bindings = bindings;
                let mut changed = false;
                for (local, init) in &mut out_bindings {
                    if let Some(new_init) = self.rewrite_expr(init.clone(), &inner_aliases, in_loop)
                    {
                        *init = new_init;
                        changed = true;
                        break;
                    }
                    if !local.mutable && !self.fn_mutated.contains(&local.id) {
                        inner_aliases.insert(local.id, init.clone());
                    }
                }
                let out_result = if !changed {
                    match self.rewrite_expr(*result.clone(), &inner_aliases, in_loop) {
                        Some(r) => {
                            changed = true;
                            Box::new(r)
                        }
                        None => result,
                    }
                } else {
                    result
                };
                changed.then_some(TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: out_bindings,
                        result: out_result,
                    },
                    ty,
                    span,
                })
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if let Some(c) = self.rewrite_expr(*condition.clone(), aliases, in_loop) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::If {
                            condition: Box::new(c),
                            then_branch,
                            else_branch,
                        },
                        ty,
                        span,
                    });
                }
                if let Some(t) = self.rewrite_expr(*then_branch.clone(), aliases, in_loop) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::If {
                            condition,
                            then_branch: Box::new(t),
                            else_branch,
                        },
                        ty,
                        span,
                    });
                }
                self.rewrite_expr(*else_branch, aliases, in_loop)
                    .map(|e| TypedExpr {
                        kind: TypedExprKind::If {
                            condition,
                            then_branch,
                            else_branch: Box::new(e),
                        },
                        ty,
                        span,
                    })
            }
            TypedExprKind::While { condition, body } => {
                if let Some(c) = self.rewrite_expr(*condition.clone(), aliases, true) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::While {
                            condition: Box::new(c),
                            body,
                        },
                        ty,
                        span,
                    });
                }
                self.rewrite_expr(*body, aliases, true).map(|b| TypedExpr {
                    kind: TypedExprKind::While {
                        condition,
                        body: Box::new(b),
                    },
                    ty,
                    span,
                })
            }
            TypedExprKind::ForEach(mut fe) => {
                if let Some(s) = self.rewrite_expr(*fe.source.clone(), aliases, in_loop) {
                    fe.source = Box::new(s);
                    return Some(TypedExpr {
                        kind: TypedExprKind::ForEach(fe),
                        ty,
                        span,
                    });
                }
                let body = (*fe.body).clone();
                self.rewrite_expr(body, aliases, true).map(|b| {
                    fe.body = Box::new(b);
                    TypedExpr {
                        kind: TypedExprKind::ForEach(fe),
                        ty,
                        span,
                    }
                })
            }
            TypedExprKind::ForRange(mut fr) => {
                if let Some(b) = self.rewrite_expr(*fr.body, aliases, true) {
                    fr.body = Box::new(b);
                    return Some(TypedExpr {
                        kind: TypedExprKind::ForRange(fr),
                        ty,
                        span,
                    });
                }
                None
            }
            TypedExprKind::Match(mut m) => {
                if let Some(v) = self.rewrite_expr(*m.value.clone(), aliases, in_loop) {
                    m.value = Box::new(v);
                    return Some(TypedExpr {
                        kind: TypedExprKind::Match(m),
                        ty,
                        span,
                    });
                }
                for arm in &mut m.arms {
                    if let Some(b) = self.rewrite_expr(arm.body.clone(), aliases, in_loop) {
                        arm.body = b;
                        return Some(TypedExpr {
                            kind: TypedExprKind::Match(m),
                            ty,
                            span,
                        });
                    }
                }
                None
            }
            TypedExprKind::Call(callee, mut args) => {
                for i in 0..args.len() {
                    if let Some(a) = self.rewrite_expr(args[i].clone(), aliases, in_loop) {
                        args[i] = a;
                        return Some(TypedExpr {
                            kind: TypedExprKind::Call(callee, args),
                            ty,
                            span,
                        });
                    }
                }
                self.rewrite_expr(*callee, aliases, in_loop)
                    .map(|c| TypedExpr {
                        kind: TypedExprKind::Call(Box::new(c), args),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Binary(op, lhs, rhs) => {
                if let Some(l) = self.rewrite_expr(*lhs.clone(), aliases, in_loop) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::Binary(op, Box::new(l), rhs),
                        ty,
                        span,
                    });
                }
                self.rewrite_expr(*rhs, aliases, in_loop)
                    .map(|r| TypedExpr {
                        kind: TypedExprKind::Binary(op, lhs, Box::new(r)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Unary(op, inner) => {
                self.rewrite_expr(*inner, aliases, in_loop)
                    .map(|i| TypedExpr {
                        kind: TypedExprKind::Unary(op, Box::new(i)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Assign(place, value) => {
                self.rewrite_expr(*value, aliases, in_loop)
                    .map(|v| TypedExpr {
                        kind: TypedExprKind::Assign(place, Box::new(v)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Borrow(inner, mutable) => self
                .rewrite_expr(*inner, aliases, in_loop)
                .map(|i| TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(i), mutable),
                    ty,
                    span,
                }),
            TypedExprKind::BorrowOperand(inner) => {
                self.rewrite_expr(*inner, aliases, in_loop)
                    .map(|i| TypedExpr {
                        kind: TypedExprKind::BorrowOperand(Box::new(i)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Dereference(inner) => {
                self.rewrite_expr(*inner, aliases, in_loop)
                    .map(|i| TypedExpr {
                        kind: TypedExprKind::Dereference(Box::new(i)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Cast(inner) => {
                self.rewrite_expr(*inner, aliases, in_loop)
                    .map(|i| TypedExpr {
                        kind: TypedExprKind::Cast(Box::new(i)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Return(inner) => {
                self.rewrite_expr(*inner, aliases, in_loop)
                    .map(|i| TypedExpr {
                        kind: TypedExprKind::Return(Box::new(i)),
                        ty,
                        span,
                    })
            }
            TypedExprKind::Tuple(mut items) => {
                for i in 0..items.len() {
                    if let Some(v) = self.rewrite_expr(items[i].clone(), aliases, in_loop) {
                        items[i] = v;
                        return Some(TypedExpr {
                            kind: TypedExprKind::Tuple(items),
                            ty,
                            span,
                        });
                    }
                }
                None
            }
            TypedExprKind::Record(mut fields) => {
                for i in 0..fields.len() {
                    if let Some(v) = self.rewrite_expr(fields[i].1.clone(), aliases, in_loop) {
                        fields[i].1 = v;
                        return Some(TypedExpr {
                            kind: TypedExprKind::Record(fields),
                            ty,
                            span,
                        });
                    }
                }
                None
            }
            TypedExprKind::Construct {
                union_id,
                case_id,
                payload: Some(p),
            } => self.rewrite_expr(*p, aliases, in_loop).map(|np| TypedExpr {
                kind: TypedExprKind::Construct {
                    union_id,
                    case_id,
                    payload: Some(Box::new(np)),
                },
                ty,
                span,
            }),
            TypedExprKind::Array(mut items) => {
                for i in 0..items.len() {
                    if let Some(v) = self.rewrite_expr(items[i].clone(), aliases, in_loop) {
                        items[i] = v;
                        return Some(TypedExpr {
                            kind: TypedExprKind::Array(items),
                            ty,
                            span,
                        });
                    }
                }
                None
            }
            TypedExprKind::List(mut items) => {
                for i in 0..items.len() {
                    if let Some(v) = self.rewrite_expr(items[i].clone(), aliases, in_loop) {
                        items[i] = v;
                        return Some(TypedExpr {
                            kind: TypedExprKind::List(items),
                            ty,
                            span,
                        });
                    }
                }
                None
            }
            TypedExprKind::NewArray(n, init) => {
                if let Some(nn) = self.rewrite_expr(*n.clone(), aliases, in_loop) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::NewArray(Box::new(nn), init),
                        ty,
                        span,
                    });
                }
                None
            }
            TypedExprKind::NewList(n, init) => {
                if let Some(nn) = self.rewrite_expr(*n.clone(), aliases, in_loop) {
                    return Some(TypedExpr {
                        kind: TypedExprKind::NewList(Box::new(nn), init),
                        ty,
                        span,
                    });
                }
                None
            }
            _ => None,
        }
    }

    fn try_fuse_node(
        &mut self,
        expr: &TypedExpr,
        aliases: &BTreeMap<usize, TypedExpr>,
        _in_loop: bool,
    ) -> Option<TypedExpr> {
        match &expr.kind {
            TypedExprKind::Block { bindings, result } => {
                self.try_fuse_in_block(bindings, result, &expr.ty, expr.span, aliases)
            }
            TypedExprKind::Call(callee, args) => {
                self.try_fuse_consumer_call(callee, args, false, &expr.ty, expr.span, aliases)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                if let Some((callee, partial)) = pipe_call_parts(rhs) {
                    let mut args = partial.to_vec();
                    args.push((**lhs).clone());
                    self.try_fuse_consumer_call(callee, &args, true, &expr.ty, expr.span, aliases)
                } else {
                    None
                }
            }
            TypedExprKind::ForEach(_)
            | TypedExprKind::ForRange(_)
            | TypedExprKind::NewArray(..) => None,
            _ => None,
        }
    }

    /// Form 1: in a `Block`, locate a binding `let t = P` whose sole use is a consumer `C`
    /// (direct `C1`/`C2`/`C3` or a consumer function call taking `t`!).
    fn try_fuse_in_block(
        &mut self,
        bindings: &[(Local, TypedExpr)],
        result: &TypedExpr,
        block_ty: &Type,
        block_span: Span,
        outer_aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<TypedExpr> {
        // Walk from the last binding backward so the outermost consumer fuses first.
        for p_idx in (0..bindings.len()).rev() {
            let (t_local, p_init) = &bindings[p_idx];
            if t_local.mutable || self.fn_mutated.contains(&t_local.id) {
                continue;
            }
            let Some(elem_ty) = collection_elem_type(&t_local.ty) else {
                continue;
            };
            if elem_ty.needs_drop(&self.types()) {
                continue;
            }

            // Build alias map visible at this point.
            let mut local_aliases = outer_aliases.clone();
            for (l, init) in &bindings[..p_idx] {
                if !l.mutable && !self.fn_mutated.contains(&l.id) {
                    local_aliases.insert(l.id, init.clone());
                }
            }

            // Match either a self-contained P1/P2 expression or a flat P1 builder ending at `p_idx`.
            let pulled_outer: Vec<(Local, TypedExpr)>;
            let (outer_prefix, producer, flat_b_id) =
                if let Some(p) = self.match_producer(p_init, &elem_ty, &local_aliases) {
                    (&bindings[..p_idx], p, None)
                } else if let Some((b_idx, pulled, b_id, p)) =
                    self.match_flat_p1(&bindings[..p_idx], p_init, &elem_ty)
                {
                    let used_after = bindings[p_idx + 1..]
                        .iter()
                        .any(|(_, e)| expr_mentions_local(e, b_id))
                        || expr_mentions_local(result, b_id);
                    if used_after {
                        continue;
                    }
                    if pulled.is_empty() {
                        (&bindings[..b_idx], p, Some(b_id))
                    } else {
                        let mut prefix = bindings[..b_idx].to_vec();
                        prefix.extend(pulled);
                        pulled_outer = prefix;
                        (pulled_outer.as_slice(), p, Some(b_id))
                    }
                } else {
                    continue;
                };
            let _ = flat_b_id;

            // Find the consumer statement or result that consumes `t_local.id` (directly, inside a
            // nested `Block` result left by `simplify::run`, or via a consumer function call).
            let (after_vec, after_res) =
                inline_aliases_of(t_local.id, &bindings[p_idx + 1..], result, &self.fn_mutated);
            let after_bindings = after_vec.as_slice();
            let (flat_after, flat_result): (Vec<(Local, TypedExpr)>, TypedExpr) =
                if let TypedExprKind::Block {
                    bindings: inner_b,
                    result: inner_r,
                } = &after_res.kind
                {
                    let mut combined = after_bindings.to_vec();
                    combined.extend(inner_b.iter().cloned());
                    inline_aliases_of(t_local.id, &combined, inner_r, &self.fn_mutated)
                } else {
                    (after_bindings.to_vec(), after_res.clone())
                };
            let Some(plan) = self
                .find_single_consumer(
                    t_local.id,
                    &producer,
                    after_bindings,
                    &after_res,
                    &local_aliases,
                )
                .or_else(|| {
                    self.find_single_consumer_call(
                        t_local.id,
                        &t_local.ty,
                        &producer,
                        after_bindings,
                        &after_res,
                        &local_aliases,
                    )
                })
                .or_else(|| {
                    matches!(after_res.kind, TypedExprKind::Block { .. })
                        .then(|| {
                            self.find_single_consumer(
                                t_local.id,
                                &producer,
                                &flat_after,
                                &flat_result,
                                &local_aliases,
                            )
                            .or_else(|| {
                                self.find_single_consumer_call(
                                    t_local.id,
                                    &t_local.ty,
                                    &producer,
                                    &flat_after,
                                    &flat_result,
                                    &local_aliases,
                                )
                            })
                        })
                        .flatten()
                })
            else {
                continue;
            };

            // Apply E1-E7 and build the fused block!
            if let Some(fused) = self.try_execute_fusion(
                outer_prefix,
                t_local,
                producer,
                plan,
                block_ty,
                block_span,
                &local_aliases,
            ) {
                return Some(fused);
            }
        }
        None
    }

    /// Form 2: direct `consumer(..., P, ...)` or `P |> consumer ...`.
    fn try_fuse_consumer_call(
        &mut self,
        callee: &TypedExpr,
        args: &[TypedExpr],
        is_pipe: bool,
        result_ty: &Type,
        call_span: Span,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<TypedExpr> {
        let TypedExprKind::Function(FunctionRef::User(fn_id)) = callee.kind else {
            return None;
        };
        if !self.can_expand_fn(fn_id) {
            return None;
        }
        let func = &self.module.functions[fn_id];
        if args.len() != func.parameters.len() {
            return None;
        }
        // Only consider arguments that are collections whose element type has no drop.
        for param_idx in (0..args.len()).rev() {
            let arg_expr = peel_shared_ref(&args[param_idx]);
            let Some(elem_ty) = collection_elem_type(&arg_expr.ty) else {
                continue;
            };
            if elem_ty.needs_drop(&self.types()) {
                continue;
            }
            let Some(producer) = self.match_producer(arg_expr, &elem_ty, aliases) else {
                continue;
            };
            let types = self.types();
            if args.iter().enumerate().any(|(i, arg)| {
                i != param_idx && arg_lends_inner_temporary(self.module, arg, &types)
            }) {
                continue;
            }

            // Expand consumer body (peeling trivial forwarding wrappers).
            let orig_moved: Vec<bool> = self.module.functions[fn_id]
                .parameters
                .iter()
                .map(|p| !matches!(p.ty, Type::Reference(..)))
                .collect();
            let Some((c_body, c_params)) = self.expand_fn_for_fusion(fn_id, 0) else {
                continue;
            };
            if c_params.len() != args.len() {
                continue;
            }
            // Wait: if `c_body` contains `t` only inside a single consumer site, proceed!
            let t_param = &c_params[param_idx];
            let mut setup_bindings: Vec<(Local, TypedExpr)> = Vec::new();
            let mut local_aliases = aliases.clone();
            let mut param_map: BTreeMap<usize, usize> = BTreeMap::new();
            let mut mutated = BTreeSet::new();

            // Create fresh local IDs for all consumer parameters.
            let mut prod_start = 0usize;
            let mut last_start = 0usize;
            let mut last_len = 0usize;
            let mut prod_wrapped = false;
            for (i, param) in c_params.iter().enumerate() {
                let iter_start = setup_bindings.len();
                let fresh =
                    self.fresh_local(&param.name, param.ty.clone(), param.mutable, param.span);
                param_map.insert(param.id, fresh.id);
                if param.mutable {
                    mutated.insert(fresh.id);
                }
                if i == param_idx {
                    prod_start = iter_start;
                    let t_val = match (&param.ty, &arg_expr.ty) {
                        (Type::Reference(_, false), ty) if !matches!(ty, Type::Reference(..)) => {
                            let val_local = self.fresh_local(
                                &format!("$fuse_t_{}", param.name),
                                ty.clone(),
                                false,
                                param.span,
                            );
                            let borrow = TypedExpr {
                                kind: TypedExprKind::Borrow(
                                    Box::new(TypedExpr {
                                        kind: TypedExprKind::Local(val_local.id),
                                        ty: ty.clone(),
                                        span: param.span,
                                    }),
                                    false,
                                ),
                                ty: param.ty.clone(),
                                span: param.span,
                            };
                            setup_bindings.push((val_local, arg_expr.clone()));
                            setup_bindings.push((fresh, borrow));
                            prod_wrapped = true;
                            None
                        }
                        _ => Some(fresh),
                    };
                    if let Some(t_local) = t_val {
                        setup_bindings.push((t_local, arg_expr.clone()));
                    }
                } else {
                    let arg = args[i].clone();
                    let is_mut = fresh.mutable;
                    let fresh_id = fresh.id;
                    let alias = self.push_param_binding(
                        &mut setup_bindings,
                        fresh,
                        unborrow_operand(arg.clone()),
                        orig_moved[i],
                    );
                    if !is_mut {
                        local_aliases.insert(fresh_id, alias.unwrap_or(arg));
                    }
                }
                if i + 1 == c_params.len() {
                    last_start = iter_start;
                    last_len = setup_bindings.len() - iter_start;
                }
            }

            // Order setup bindings cleanly: for `Call`, left-to-right; for `Pipe`, last argument
            // (`lhs`) first, then partial arguments in left-to-right order.
            let t_setup_idx = if is_pipe && last_start > 0 && last_len > 0 {
                setup_bindings.rotate_left(last_start);
                if prod_start == last_start {
                    0
                } else {
                    prod_start + last_len
                }
            } else {
                prod_start
            };

            let mut remapped_body = c_body;
            ce_inline::remap_expr(
                &mut remapped_body,
                &mut param_map,
                self.next_local,
                &mut mutated,
            );

            // Split the remapped consumer body into bindings + result.
            let (mut c_bindings, c_result) = match remapped_body.kind {
                TypedExprKind::Block { bindings, result } => (bindings, *result),
                _ => (Vec::new(), remapped_body),
            };

            // Determine the exact `t_local` bound to the producer (unwrap the `ref` alias if any).
            let (prod_local_id, extra_ref_alias) = if prod_wrapped {
                let prod_id = setup_bindings[t_setup_idx].0.id;
                let ref_id = setup_bindings[t_setup_idx + 1].0.id;
                (prod_id, Some(ref_id))
            } else {
                (setup_bindings[t_setup_idx].0.id, None)
            };
            if let Some(ref_id) = extra_ref_alias {
                // Substitute `ref_id` uses with `Borrow(Local(prod_local_id), false)` so E1 sees
                // a single `t` directly!
                let borrow_prod = TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(prod_local_id),
                            ty: arg_expr.ty.clone(),
                            span: call_span,
                        }),
                        false,
                    ),
                    ty: t_param.ty.clone(),
                    span: call_span,
                };
                for (_, init) in &mut c_bindings {
                    substitute_local(init, ref_id, &borrow_prod);
                }
                let mut c_res = c_result;
                substitute_local(&mut c_res, ref_id, &borrow_prod);
                setup_bindings.remove(t_setup_idx + 1);
                let prefix = &setup_bindings[..t_setup_idx];
                let prod_local = &setup_bindings[t_setup_idx].0;
                let mut after = setup_bindings[t_setup_idx + 1..].to_vec();
                after.extend(c_bindings);
                let Some(plan) = self.find_single_consumer(
                    prod_local_id,
                    &producer,
                    &after,
                    &c_res,
                    &local_aliases,
                ) else {
                    continue;
                };
                if let Some(fused) = self.try_execute_fusion(
                    prefix,
                    prod_local,
                    producer,
                    plan,
                    result_ty,
                    call_span,
                    &local_aliases,
                ) {
                    return Some(fused);
                }
            } else {
                let prefix = &setup_bindings[..t_setup_idx];
                let prod_local = &setup_bindings[t_setup_idx].0;
                let mut after = setup_bindings[t_setup_idx + 1..].to_vec();
                after.extend(c_bindings);
                let Some(plan) = self.find_single_consumer(
                    prod_local_id,
                    &producer,
                    &after,
                    &c_result,
                    &local_aliases,
                ) else {
                    continue;
                };
                if let Some(fused) = self.try_execute_fusion(
                    prefix,
                    prod_local,
                    producer,
                    plan,
                    result_ty,
                    call_span,
                    &local_aliases,
                ) {
                    return Some(fused);
                }
            }
        }
        None
    }

    fn expand_fn_for_fusion(
        &self,
        mut fn_id: usize,
        depth: usize,
    ) -> Option<(TypedExpr, Vec<Local>)> {
        if depth > MAX_FORWARD_DEPTH || !self.can_expand_fn(fn_id) {
            return None;
        }
        let func = &self.module.functions[fn_id];
        // Peel trivial forwarding wrappers like `Array.filter p v = Array.where p v`.
        let mut cur_params = func.parameters.clone();
        let mut cur_body = func.body.clone();
        for _ in 0..MAX_FORWARD_DEPTH {
            let TypedExprKind::Call(callee, call_args) = &cur_body.kind else {
                break;
            };
            let TypedExprKind::Function(FunctionRef::User(next_id)) = callee.kind else {
                break;
            };
            if next_id == fn_id || !self.can_expand_fn(next_id) {
                break;
            }
            let next_fn = &self.module.functions[next_id];
            if call_args.len() != next_fn.parameters.len() || call_args.len() != cur_params.len() {
                break;
            }
            let all_params = call_args
                .iter()
                .zip(cur_params.iter())
                .zip(next_fn.parameters.iter())
                .all(|((arg, param), next_param)| {
                    matches!(peel_shared_ref(arg).kind, TypedExprKind::Local(id) if id == param.id)
                        && (next_param.ty == param.ty
                            || (!matches!(param.ty, Type::Reference(..))
                                && matches!(
                                    &next_param.ty,
                                    Type::Reference(inner, false) if inner.as_ref() == &param.ty
                                )))
                });
            if !all_params {
                break;
            }
            fn_id = next_id;
            cur_params = next_fn.parameters.clone();
            cur_body = next_fn.body.clone();
        }
        Some((cur_body, cur_params))
    }

    fn match_producer(
        &mut self,
        expr: &TypedExpr,
        elem_ty: &Type,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<Producer> {
        let expr = peel_shared_ref(expr);
        // 1. Direct P2: `NewArray` / `NewList`.
        if let Some(p) = self.match_p2(expr, elem_ty, aliases) {
            return Some(p);
        }
        // 2. Direct P1: builder `Block`.
        if let Some(p) = self.match_p1(expr, elem_ty, aliases) {
            return Some(p);
        }
        // 3. Call to a producer-returning function (e.g. `Array.map`, `Array.filter`, `Array.scan`).
        if let TypedExprKind::Call(callee, args) = &expr.kind
            && let TypedExprKind::Function(FunctionRef::User(fn_id)) = callee.kind
        {
            return self.match_producer_call(fn_id, args, elem_ty, expr.span, aliases, false);
        }
        if let TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) = &expr.kind
            && let Some((callee, partial)) = pipe_call_parts(rhs)
            && let TypedExprKind::Function(FunctionRef::User(fn_id)) = callee.kind
        {
            let mut args = partial.to_vec();
            args.push((**lhs).clone());
            return self.match_producer_call(fn_id, &args, elem_ty, expr.span, aliases, true);
        }
        None
    }

    fn match_producer_call(
        &mut self,
        fn_id: usize,
        args: &[TypedExpr],
        elem_ty: &Type,
        span: Span,
        aliases: &BTreeMap<usize, TypedExpr>,
        is_pipe: bool,
    ) -> Option<Producer> {
        let types = self.types();
        if args
            .iter()
            .any(|arg| arg_lends_inner_temporary(self.module, arg, &types))
        {
            return None;
        }
        let orig_moved: Vec<bool> = self
            .module
            .functions
            .get(fn_id)?
            .parameters
            .iter()
            .map(|p| !matches!(p.ty, Type::Reference(..)))
            .collect();
        let (body, params) = self.expand_fn_for_fusion(fn_id, 0)?;
        if params.len() != args.len() || orig_moved.len() != args.len() {
            return None;
        }
        // Instantiate body with fresh locals and bind arguments in a temporary prefix block.
        // Substitute trivial immutable `Local` / shared `Borrow(Local)` arguments directly so
        // downstream fusion passes see `t.length` and `t[i]` without an intervening alias binding.
        let body_mutated = collect_mutated(&body);
        let mut param_map: BTreeMap<usize, usize> = BTreeMap::new();
        let mut mutated = BTreeSet::new();
        let mut arg_bindings: Vec<(Local, TypedExpr)> = Vec::new();
        let mut inline_subs: Vec<(usize, TypedExpr)> = Vec::new();
        let mut local_aliases = aliases.clone();
        let mut last_start = 0usize;
        let mut inline_drop = DropTiming::Unaffected;
        let types = self.module.types();
        for (i, (param, arg)) in params.iter().zip(args.iter()).enumerate() {
            if i + 1 == args.len() {
                last_start = arg_bindings.len();
            }
            let fresh = self.fresh_local(&param.name, param.ty.clone(), param.mutable, param.span);
            param_map.insert(param.id, fresh.id);
            if param.mutable {
                mutated.insert(fresh.id);
            } else {
                local_aliases.insert(fresh.id, arg.clone());
            }
            let moved_by_call = orig_moved[i];
            let peeled_own_to_ref = moved_by_call && matches!(param.ty, Type::Reference(_, false));
            let unb = unborrow_operand(arg.clone());
            if !peeled_own_to_ref
                && !param.mutable
                && !body_mutated.contains(&param.id)
                && is_trivial_local_or_shared_ref(&unb, &self.fn_mutated)
            {
                if moved_by_call {
                    inline_drop = inline_drop.max(expr_drop_timing(
                        &unb,
                        aliases,
                        &types,
                        &mut BTreeSet::new(),
                    ));
                }
                inline_subs.push((fresh.id, unb));
            } else {
                let is_mut = fresh.mutable;
                let fresh_id = fresh.id;
                if let Some(alias) =
                    self.push_param_binding(&mut arg_bindings, fresh, unb, moved_by_call)
                    && !is_mut
                {
                    local_aliases.insert(fresh_id, alias);
                }
            }
        }
        if is_pipe && last_start > 0 && last_start < arg_bindings.len() {
            arg_bindings.rotate_left(last_start);
        }
        let arg_drop = inline_drop.max(bindings_drop_timing(&arg_bindings, aliases, &types));
        let mut body = body;
        ce_inline::remap_expr(&mut body, &mut param_map, self.next_local, &mut mutated);
        for (fresh_id, replacement) in inline_subs {
            substitute_local(&mut body, fresh_id, &replacement);
        }
        let mut prod = self
            .match_p2(&body, elem_ty, &local_aliases)
            .or_else(|| self.match_p1(&body, elem_ty, &local_aliases))?;
        match &mut prod {
            Producer::Builder {
                prefix_bindings,
                delayed_drop,
                ..
            } => {
                arg_bindings.extend(std::mem::take(prefix_bindings));
                *prefix_bindings = arg_bindings;
                *delayed_drop = (*delayed_drop).max(arg_drop);
            }
            Producer::Comprehension {
                prefix_bindings,
                delayed_drop,
                ..
            } => {
                arg_bindings.extend(std::mem::take(prefix_bindings));
                *prefix_bindings = arg_bindings;
                *delayed_drop = (*delayed_drop).max(arg_drop);
            }
        }
        let _ = span;
        Some(prod)
    }

    fn match_p2(
        &mut self,
        expr: &TypedExpr,
        elem_ty: &Type,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<Producer> {
        let mut leading_bindings = Vec::new();
        let mut inner = expr;
        while let TypedExprKind::Block { bindings, result } = &inner.kind {
            leading_bindings.extend(bindings.iter().cloned());
            inner = result.as_ref();
        }
        let (count, init_fn, is_list) = match &inner.kind {
            TypedExprKind::NewArray(n, f) => (n.as_ref(), f.as_ref(), false),
            TypedExprKind::NewList(n, f) => (n.as_ref(), f.as_ref(), true),
            _ => return None,
        };
        let (idx_local, elem_body, cap_bindings) = self.instantiate_index_fn(init_fn)?;
        let types = self.module.types();
        let mut p2_aliases = aliases.clone();
        let mut delayed_drop = bindings_drop_timing(&leading_bindings, aliases, &types);
        for (l, e) in &leading_bindings {
            if !l.mutable {
                p2_aliases.insert(l.id, e.clone());
            }
        }
        delayed_drop = delayed_drop.max(bindings_drop_timing(&cap_bindings, &p2_aliases, &types));
        Some(Producer::Comprehension {
            prefix_bindings: leading_bindings,
            capture_bindings: cap_bindings,
            count: count.clone(),
            idx_local,
            elem_body,
            elem_ty: elem_ty.clone(),
            is_list,
            delayed_drop,
            span: inner.span,
        })
    }

    fn match_p1(
        &mut self,
        expr: &TypedExpr,
        elem_ty: &Type,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<Producer> {
        let mut outer_prefix = Vec::new();
        let mut cur = expr;
        let (bindings, result) = loop {
            let TypedExprKind::Block { bindings, result } = &cur.kind else {
                return None;
            };
            if bindings.iter().any(|(_, init)| {
                matches!(
                    match_builtin_call(init, self.module),
                    Some((
                        Builtin::VecWithCapacity | Builtin::VecTryCapacity | Builtin::VecEmpty,
                        _,
                        _
                    ))
                )
            }) {
                break (bindings, result);
            }
            outer_prefix.extend(bindings.iter().cloned());
            cur = result.as_ref();
        };
        if bindings.is_empty() {
            return None;
        }
        // Locate builder init `let mut b = Vec.with_cap n` or `Vec.empty()`.
        let mut found = None;
        for (idx, (local, init)) in bindings.iter().enumerate() {
            let Some((builtin, types, args)) = match_builtin_call(init, self.module) else {
                continue;
            };
            let (cap, prior_try_elem) = match (builtin, args) {
                (Builtin::VecWithCapacity, [n]) => (Some((n.clone(), init.span)), None),
                (Builtin::VecTryCapacity, [n]) => {
                    (Some((n.clone(), init.span)), types.get(1).cloned())
                }
                (Builtin::VecEmpty, []) => (None, None),
                _ => continue,
            };
            found = Some((idx, local.id, cap, prior_try_elem));
            break;
        }
        let (b_idx, b_id, cap, prior_try_elem) = found?;
        let bounded = cap.is_some();

        // Check `result` is a valid finish over `b_id` (allow a single-use trailing alias).
        let (body_end, finish_is_list) =
            if let Some(is_list) = match_builder_finish(result, b_id, self.module) {
                (bindings.len(), is_list)
            } else if let TypedExprKind::Local(res_id) = result.kind
                && let Some((last_local, last_init)) = bindings.last()
                && last_local.id == res_id
                && !last_local.mutable
                && let Some(is_list) = match_builder_finish(last_init, b_id, self.module)
                && bindings.len() - 1 > b_idx
            {
                (bindings.len() - 1, is_list)
            } else {
                return None;
            };

        let mut prefix_bindings = outer_prefix;
        prefix_bindings.extend(bindings[..b_idx].iter().cloned());
        if prefix_bindings
            .iter()
            .any(|(_, e)| expr_mentions_local(e, b_id))
            || cap
                .as_ref()
                .is_some_and(|(c, _)| expr_mentions_local(c, b_id))
        {
            return None;
        }

        let body_bindings = bindings[b_idx + 1..body_end].to_vec();
        if body_bindings.is_empty() {
            return None;
        }

        // Verify every mention of `b_id` in `body_bindings` is strictly a matching push.
        // User code cannot call std-only `Vec.__push_within`, so a `Vec.with_cap` builder using
        // `Vec.push_mut` is accepted too, treated as growing (`cap = None`) for E7 / C3 safety.
        let mut push_count = 0usize;
        let mut saw_growing_push = false;
        let mut has_prior_heap_check = false;
        for (_, e) in &prefix_bindings {
            if is_wasm_heap_fits_call(e, self.module) {
                has_prior_heap_check = true;
            }
        }
        for (_, e) in &body_bindings {
            if is_wasm_heap_fits_call(e, self.module) {
                has_prior_heap_check = true;
            }
            if !validate_builder_uses(e, b_id, self.module, &mut push_count, &mut saw_growing_push)
            {
                return None;
            }
        }
        if push_count == 0 {
            return None;
        }
        let cap_span = cap.as_ref().map(|(_, s)| *s);
        let effective_cap = if bounded && !saw_growing_push {
            cap.map(|(c, _)| c)
        } else {
            if let Some((cap_expr, init_span)) = cap {
                let cap_span = cap_expr.span;
                let cap_local = self.fresh_local("$fuse_cap", Type::I64, false, cap_span);
                let cap_ref = TypedExpr {
                    kind: TypedExprKind::Local(cap_local.id),
                    ty: Type::I64,
                    span: cap_span,
                };
                let check = make_wasm_heap_fits_call(elem_ty.clone(), cap_ref, init_span);
                let check_local = self.fresh_local("$fuse_cap_chk", Type::Unit, false, init_span);
                prefix_bindings.push((cap_local, cap_expr));
                prefix_bindings.push((check_local, check));
            }
            None
        };

        let types = self.module.types();
        let mut p1_aliases = aliases.clone();
        let mut delayed_drop = bindings_drop_timing(&prefix_bindings, aliases, &types);
        for (l, e) in &prefix_bindings {
            if !l.mutable {
                p1_aliases.insert(l.id, e.clone());
            }
        }
        delayed_drop = delayed_drop.max(bindings_drop_timing(&body_bindings, &p1_aliases, &types));
        Some(Producer::Builder {
            prefix_bindings,
            builder_id: b_id,
            cap: effective_cap,
            prior_try_elem,
            cap_span,
            body_bindings,
            elem_ty: elem_ty.clone(),
            is_list: finish_is_list,
            push_count,
            has_prior_heap_check,
            delayed_drop,
            span: expr.span,
        })
    }

    /// Matches a flat P1 builder whose `Vec.with_cap` / `Vec.empty`, pushes, and finish (`finish_expr`)
    /// are sibling bindings inside the same `Block`.
    fn match_flat_p1(
        &mut self,
        preceding: &[(Local, TypedExpr)],
        finish_expr: &TypedExpr,
        elem_ty: &Type,
    ) -> Option<(usize, Vec<Binding>, usize, Producer)> {
        if preceding.is_empty() {
            return None;
        }
        let mut found = None;
        for (idx, (local, init)) in preceding.iter().enumerate() {
            let Some((builtin, types, args)) = match_builtin_call(init, self.module) else {
                continue;
            };
            let (cap, prior_try_elem) = match (builtin, args) {
                (Builtin::VecWithCapacity, [n]) => (Some((n.clone(), init.span)), None),
                (Builtin::VecTryCapacity, [n]) => {
                    (Some((n.clone(), init.span)), types.get(1).cloned())
                }
                (Builtin::VecEmpty, []) => (None, None),
                _ => continue,
            };
            if let Some(is_list) = match_builder_finish(finish_expr, local.id, self.module) {
                found = Some((idx, local.id, cap, prior_try_elem, is_list));
                break;
            }
        }
        let (b_idx, b_id, cap, prior_try_elem, finish_is_list) = found?;
        let bounded = cap.is_some();
        if cap
            .as_ref()
            .is_some_and(|(c, _)| expr_mentions_local(c, b_id))
        {
            return None;
        }
        let mut body_bindings = preceding[b_idx + 1..].to_vec();
        if body_bindings.is_empty() {
            return None;
        }
        let mut pulled_prefix = Vec::new();
        if !bounded {
            let mut split = 0usize;
            for (_, e) in &body_bindings {
                if expr_mentions_local(e, b_id)
                    || contains_builder_push(e, self.module)
                    || is_wasm_heap_fits_call(e, self.module)
                {
                    break;
                }
                split += 1;
            }
            if split > 0 {
                pulled_prefix = body_bindings.drain(..split).collect();
            }
        }
        if body_bindings.is_empty() {
            return None;
        }
        let mut push_count = 0usize;
        let mut saw_growing_push = false;
        let mut has_prior_heap_check = false;
        for (_, e) in &body_bindings {
            if is_wasm_heap_fits_call(e, self.module) {
                has_prior_heap_check = true;
            }
            if !validate_builder_uses(e, b_id, self.module, &mut push_count, &mut saw_growing_push)
            {
                return None;
            }
        }
        if push_count == 0 {
            return None;
        }
        let cap_span = cap.as_ref().map(|(_, s)| *s);
        let mut prefix_bindings = Vec::new();
        let effective_cap = if bounded && !saw_growing_push {
            cap.map(|(c, _)| c)
        } else {
            if let Some((cap_expr, init_span)) = cap {
                let cap_span = cap_expr.span;
                let cap_local = self.fresh_local("$fuse_cap", Type::I64, false, cap_span);
                let cap_ref = TypedExpr {
                    kind: TypedExprKind::Local(cap_local.id),
                    ty: Type::I64,
                    span: cap_span,
                };
                let check = make_wasm_heap_fits_call(elem_ty.clone(), cap_ref, init_span);
                let check_local = self.fresh_local("$fuse_cap_chk", Type::Unit, false, init_span);
                prefix_bindings.push((cap_local, cap_expr));
                prefix_bindings.push((check_local, check));
            }
            None
        };

        Some((
            b_idx,
            pulled_prefix,
            b_id,
            Producer::Builder {
                prefix_bindings,
                builder_id: b_id,
                cap: effective_cap,
                prior_try_elem,
                cap_span,
                body_bindings,
                elem_ty: elem_ty.clone(),
                is_list: finish_is_list,
                push_count,
                has_prior_heap_check,
                delayed_drop: DropTiming::Unaffected,
                span: finish_expr.span,
            },
        ))
    }

    fn instantiate_index_fn(&mut self, init_fn: &TypedExpr) -> Option<IndexFnBody> {
        match &init_fn.peel_callable_cast().kind {
            TypedExprKind::Closure(fn_id, captures) => {
                if !self.can_expand_fn(*fn_id) {
                    return None;
                }
                let func = &self.module.functions[*fn_id];
                let expected = captures.len() + 1;
                if func.parameters.len() != expected {
                    return None;
                }
                let mut map = BTreeMap::new();
                let mut mutated = BTreeSet::new();
                let mut cap_bindings = Vec::new();
                for (param, cap) in func.parameters[..captures.len()]
                    .iter()
                    .zip(captures.iter())
                {
                    let fresh =
                        self.fresh_local(&param.name, param.ty.clone(), param.mutable, param.span);
                    map.insert(param.id, fresh.id);
                    if param.mutable {
                        mutated.insert(fresh.id);
                    }
                    self.push_param_binding(
                        &mut cap_bindings,
                        fresh,
                        unborrow_operand(cap.clone()),
                        false,
                    );
                }
                let idx_param = &func.parameters[captures.len()];
                let idx_local = self.fresh_local(
                    &idx_param.name,
                    idx_param.ty.clone(),
                    idx_param.mutable,
                    idx_param.span,
                );
                map.insert(idx_param.id, idx_local.id);
                let mut body = func.body.clone();
                ce_inline::remap_expr(&mut body, &mut map, self.next_local, &mut mutated);
                Some((idx_local, body, cap_bindings))
            }
            TypedExprKind::Function(FunctionRef::User(fn_id)) => {
                if !self.can_expand_fn(*fn_id) {
                    return None;
                }
                let func = &self.module.functions[*fn_id];
                if func.parameters.len() != 1 {
                    return None;
                }
                let idx_param = &func.parameters[0];
                let idx_local = self.fresh_local(
                    &idx_param.name,
                    idx_param.ty.clone(),
                    idx_param.mutable,
                    idx_param.span,
                );
                let mut map = BTreeMap::new();
                map.insert(idx_param.id, idx_local.id);
                let mut mutated = BTreeSet::new();
                let mut body = func.body.clone();
                ce_inline::remap_expr(&mut body, &mut map, self.next_local, &mut mutated);
                Some((idx_local, body, Vec::new()))
            }
            _ => None,
        }
    }

    fn find_single_consumer(
        &mut self,
        t_id: usize,
        producer: &Producer,
        after_bindings: &[(Local, TypedExpr)],
        result: &TypedExpr,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<ConsumerPlan> {
        let allow_len = matches!(producer, Producer::Comprehension { .. });

        // Count mentions of `t_id` in each binding and in `result`.
        let mut consumer_idx: Option<usize> = None;
        let mut consumer_in_block: Option<ConsumerPlan> = None;
        let mut in_result = false;
        let mut other_len_only = true;
        let mut len_aliases: BTreeSet<usize> = BTreeSet::new();

        for (i, (local, init)) in after_bindings.iter().enumerate() {
            if local.id == t_id {
                return None;
            }
            let mentions = count_mentions(init, t_id);
            if mentions == 0 {
                continue;
            }
            if consumer_idx.is_none() && !in_result {
                if self
                    .match_consumer(init, t_id, allow_len, &len_aliases)
                    .is_some()
                {
                    consumer_idx = Some(i);
                    continue;
                }
                if let TypedExprKind::Block {
                    bindings: inner_b,
                    result: inner_r,
                } = &init.kind
                {
                    let mut block_aliases = aliases.clone();
                    for (l, e) in &after_bindings[..i] {
                        if !l.mutable {
                            block_aliases.insert(l.id, e.clone());
                        }
                    }
                    if let Some(inner_plan) =
                        self.find_single_consumer(t_id, producer, inner_b, inner_r, &block_aliases)
                    {
                        consumer_idx = Some(i);
                        consumer_in_block = Some(inner_plan);
                        continue;
                    }
                }
            }
            if allow_len && mentions_only_length(init, t_id) {
                if !local.mutable && is_length_of(init, t_id) {
                    len_aliases.insert(local.id);
                }
                continue;
            } else {
                other_len_only = false;
                break;
            }
        }
        let res_mentions = count_mentions(result, t_id);
        if res_mentions > 0 {
            if consumer_idx.is_none()
                && self
                    .match_consumer(result, t_id, allow_len, &len_aliases)
                    .is_some()
            {
                in_result = true;
            } else if allow_len && mentions_only_length(result, t_id) {
                // Allowed: `t.length` replaced with `n`.
            } else {
                other_len_only = false;
            }
        }
        if !other_len_only || (consumer_idx.is_none() && !in_result) {
            return None;
        }
        let types = self.module.types();
        if let (Some(i), Some(mut inner_plan)) = (consumer_idx, consumer_in_block) {
            let mut outer_aliases = aliases.clone();
            for (l, e) in &after_bindings[..i] {
                if !l.mutable {
                    outer_aliases.insert(l.id, e.clone());
                }
            }
            let TypedExprKind::Block {
                bindings: inner_b, ..
            } = &after_bindings[i].1.kind
            else {
                unreachable!();
            };
            let inner_timing =
                inner_plan
                    .delayed_drop
                    .max(bindings_drop_timing(inner_b, &outer_aliases, &types));
            let outer_tail = &after_bindings[i + 1..];
            let alias_refs: BTreeMap<usize, &TypedExpr> =
                outer_aliases.iter().map(|(k, v)| (*k, v)).collect();
            if !self.delayed_drop_allowed(
                inner_timing,
                outer_tail,
                Some(result),
                false,
                &alias_refs,
                result.span,
            ) {
                return None;
            }
            let between_end = i;
            let mut between = after_bindings[..between_end].to_vec();
            between.extend(inner_plan.between_bindings);
            inner_plan.between_bindings = between;
            let outer_local = after_bindings[i].0.clone();
            if let Some(inner_res) = inner_plan.result.take() {
                let mut tail = inner_plan.tail_bindings;
                tail.push((outer_local, inner_res));
                tail.extend(after_bindings[i + 1..].iter().cloned());
                inner_plan.tail_bindings = tail;
            } else {
                inner_plan.consumer_binding_local = Some(outer_local);
                let mut tail = inner_plan.tail_bindings;
                tail.extend(after_bindings[i + 1..].iter().cloned());
                inner_plan.tail_bindings = tail;
            }
            inner_plan.result = Some(result.clone());
            inner_plan.delayed_drop = inner_timing;
            return Some(inner_plan);
        }
        let target_expr = match consumer_idx {
            Some(i) => &after_bindings[i].1,
            None => result,
        };
        let consumer = self.match_consumer(target_expr, t_id, allow_len, &len_aliases)?;
        let between_end = consumer_idx.unwrap_or(after_bindings.len());
        let after_start = consumer_idx.map_or(after_bindings.len(), |i| i + 1);
        let mut cap_aliases = aliases.clone();
        for (l, e) in &after_bindings[..between_end] {
            if !l.mutable {
                cap_aliases.insert(l.id, e.clone());
            }
        }
        let cap_timing = match &consumer {
            Consumer::NewArray { cap_bindings, .. } => {
                bindings_drop_timing(cap_bindings, &cap_aliases, &types)
            }
            Consumer::ForEach { .. } | Consumer::ForRange { .. } => DropTiming::Unaffected,
        };
        let tail_bindings = after_bindings[after_start..].to_vec();
        let outer_result = if in_result { None } else { Some(result) };
        let alias_refs: BTreeMap<usize, &TypedExpr> =
            cap_aliases.iter().map(|(k, v)| (*k, v)).collect();
        if !self.delayed_drop_allowed(
            cap_timing,
            &tail_bindings,
            outer_result,
            false,
            &alias_refs,
            result.span,
        ) {
            return None;
        }
        Some(ConsumerPlan {
            between_bindings: after_bindings[..between_end].to_vec(),
            consumer,
            consumer_binding_local: consumer_idx.map(|i| after_bindings[i].0.clone()),
            tail_bindings,
            result: outer_result.cloned(),
            delayed_drop: cap_timing,
        })
    }

    /// Form 1b: when `t_id`'s sole use in `after_bindings` / `result` is as an argument to a
    /// consumer function call (e.g. `let t = Array.map f xs; Array.sum t`), expand that consumer
    /// call temporarily and extract its single `C1`/`C2`/`C3` plan.
    fn find_single_consumer_call(
        &mut self,
        t_id: usize,
        t_ty: &Type,
        producer: &Producer,
        after_bindings: &[(Local, TypedExpr)],
        result: &TypedExpr,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<ConsumerPlan> {
        let allow_len = matches!(producer, Producer::Comprehension { .. });
        let mut consumer_idx: Option<usize> = None;
        let mut in_result = false;
        for (i, (local, init)) in after_bindings.iter().enumerate() {
            if local.id == t_id {
                return None;
            }
            if count_mentions(init, t_id) == 0 {
                continue;
            }
            if consumer_idx.is_none()
                && !in_result
                && Self::extract_consumer_call(init, t_id).is_some()
            {
                consumer_idx = Some(i);
            } else if allow_len && mentions_only_length(init, t_id) {
                continue;
            } else {
                return None;
            }
        }
        if count_mentions(result, t_id) > 0 {
            if consumer_idx.is_none() && Self::extract_consumer_call(result, t_id).is_some() {
                in_result = true;
            } else if allow_len && mentions_only_length(result, t_id) {
                // Allowed: replaced with `n`.
            } else {
                return None;
            }
        }
        let target_expr = match consumer_idx {
            Some(i) => &after_bindings[i].1,
            None if in_result => result,
            None => return None,
        };
        let (fn_id, args, param_idx, is_pipe) = Self::extract_consumer_call(target_expr, t_id)?;
        let types = self.types();
        if args
            .iter()
            .enumerate()
            .any(|(i, arg)| i != param_idx && arg_lends_inner_temporary(self.module, arg, &types))
        {
            return None;
        }
        let orig_moved: Vec<bool> = self
            .module
            .functions
            .get(fn_id)?
            .parameters
            .iter()
            .map(|p| !matches!(p.ty, Type::Reference(..)))
            .collect();
        let (c_body, c_params) = self.expand_fn_for_fusion(fn_id, 0)?;
        if c_params.len() != args.len() || orig_moved.len() != args.len() {
            return None;
        }
        let mut param_map = BTreeMap::new();
        let mut mutated = BTreeSet::new();
        let mut arg_bindings: Vec<(Local, TypedExpr)> = Vec::new();
        let mut outer_aliases = aliases.clone();
        let between_end = consumer_idx.unwrap_or(after_bindings.len());
        for (l, e) in &after_bindings[..between_end] {
            if !l.mutable {
                outer_aliases.insert(l.id, e.clone());
            }
        }
        let mut local_aliases = outer_aliases.clone();
        let mut t_replacement: Option<TypedExpr> = None;
        let mut last_start = 0usize;
        for (i, (param, arg)) in c_params.iter().zip(args.iter()).enumerate() {
            if i + 1 == args.len() {
                last_start = arg_bindings.len();
            }
            if i == param_idx {
                let rep = match (&param.ty, t_ty) {
                    (Type::Reference(_, false), ty) if !matches!(ty, Type::Reference(..)) => {
                        TypedExpr {
                            kind: TypedExprKind::Borrow(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Local(t_id),
                                    ty: ty.clone(),
                                    span: param.span,
                                }),
                                false,
                            ),
                            ty: param.ty.clone(),
                            span: param.span,
                        }
                    }
                    _ => TypedExpr {
                        kind: TypedExprKind::Local(t_id),
                        ty: t_ty.clone(),
                        span: param.span,
                    },
                };
                t_replacement = Some((param.id, rep).1);
                param_map.insert(param.id, t_id);
            } else {
                let fresh =
                    self.fresh_local(&param.name, param.ty.clone(), param.mutable, param.span);
                param_map.insert(param.id, fresh.id);
                if param.mutable {
                    mutated.insert(fresh.id);
                } else {
                    local_aliases.insert(fresh.id, arg.clone());
                }
                let is_mut = fresh.mutable;
                let fresh_id = fresh.id;
                let alias = self.push_param_binding(
                    &mut arg_bindings,
                    fresh,
                    unborrow_operand(arg.clone()),
                    orig_moved[i],
                );
                if !is_mut && let Some(alias) = alias {
                    local_aliases.insert(fresh_id, alias);
                }
            }
        }
        if is_pipe && last_start > 0 && last_start < arg_bindings.len() {
            arg_bindings.rotate_left(last_start);
        }
        let mut remapped = c_body;
        ce_inline::remap_expr(&mut remapped, &mut param_map, self.next_local, &mut mutated);
        if let Some(rep) = t_replacement {
            // Ensure borrow wrapper is applied whenever the parameter expects `ref`.
            if matches!(rep.kind, TypedExprKind::Borrow(..)) {
                substitute_local(&mut remapped, t_id, &rep);
            }
        }
        let (c_bindings, c_result) = match remapped.kind {
            TypedExprKind::Block { bindings, result } => (bindings, *result),
            _ => (Vec::new(), remapped),
        };
        let mut inner_plan =
            self.find_single_consumer(t_id, producer, &c_bindings, &c_result, &local_aliases)?;
        let types = self.module.types();
        let call_timing = inner_plan
            .delayed_drop
            .max(bindings_drop_timing(&arg_bindings, &outer_aliases, &types))
            .max(bindings_drop_timing(&c_bindings, &local_aliases, &types));
        let (outer_tail, outer_res) = match consumer_idx {
            Some(i) => (&after_bindings[i + 1..], Some(result)),
            None => (&[][..], None),
        };
        let alias_refs: BTreeMap<usize, &TypedExpr> =
            outer_aliases.iter().map(|(k, v)| (*k, v)).collect();
        if !self.delayed_drop_allowed(
            call_timing,
            outer_tail,
            outer_res,
            false,
            &alias_refs,
            result.span,
        ) {
            return None;
        }
        inner_plan.delayed_drop = call_timing;
        let mut between = after_bindings[..between_end].to_vec();
        between.extend(arg_bindings);
        between.extend(inner_plan.between_bindings);
        inner_plan.between_bindings = between;
        if let Some(i) = consumer_idx {
            // Preserve the binding `let r = consumer_result` before the outer tail.
            let outer_local = after_bindings[i].0.clone();
            if let Some(inner_res) = inner_plan.result.take() {
                let mut tail = inner_plan.tail_bindings;
                tail.push((outer_local, inner_res));
                tail.extend(after_bindings[i + 1..].iter().cloned());
                inner_plan.tail_bindings = tail;
            } else {
                inner_plan.consumer_binding_local = Some(outer_local);
                let mut tail = inner_plan.tail_bindings;
                tail.extend(after_bindings[i + 1..].iter().cloned());
                inner_plan.tail_bindings = tail;
            }
            inner_plan.result = Some(result.clone());
        }
        Some(inner_plan)
    }

    fn extract_consumer_call(
        expr: &TypedExpr,
        t_id: usize,
    ) -> Option<(usize, Vec<TypedExpr>, usize, bool)> {
        let (callee, args, is_pipe) = match &expr.kind {
            TypedExprKind::Call(callee, args) => (callee.as_ref(), args.clone(), false),
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                let (callee, partial) = pipe_call_parts(rhs)?;
                let mut args = partial.to_vec();
                args.push((**lhs).clone());
                (callee, args, true)
            }
            _ => return None,
        };
        let TypedExprKind::Function(FunctionRef::User(fn_id)) = callee.kind else {
            return None;
        };
        let mut found = None;
        for (i, arg) in args.iter().enumerate() {
            let mentions = count_mentions(arg, t_id);
            if mentions == 0 {
                continue;
            }
            if found.is_none() && mentions == 1 && is_local_ref(arg, t_id) {
                found = Some(i);
            } else {
                return None;
            }
        }
        Some((fn_id, args, found?, is_pipe))
    }

    fn match_consumer(
        &mut self,
        expr: &TypedExpr,
        t_id: usize,
        allow_len: bool,
        len_aliases: &BTreeSet<usize>,
    ) -> Option<Consumer> {
        match &expr.kind {
            TypedExprKind::ForEach(fe)
                if is_local_ref(&fe.source, t_id)
                    && !expr_mentions_local(&fe.body, t_id)
                    && fe.local.id != t_id
                    && !borrow_may_escape_iteration(&fe.body, Some(fe.local.id), self.module) =>
            {
                Some(Consumer::ForEach {
                    elem_local: fe.local.clone(),
                    body: (*fe.body).clone(),
                })
            }
            TypedExprKind::ForRange(fr)
                if !fr.descending
                    && fr.exclusive
                    && !fr.start_open
                    && is_int_lit(&fr.start, 0)
                    && is_int_lit(&fr.step, 1)
                    && is_length_of_or_alias(&fr.finish, t_id, len_aliases) =>
            {
                let idx_id = fr.local.id;
                let mut only_indexed = true;
                let mut idx_outside_t = false;
                inspect_indexed_uses(
                    &fr.body,
                    t_id,
                    idx_id,
                    &mut only_indexed,
                    &mut idx_outside_t,
                );
                if !only_indexed || borrow_may_escape_iteration(&fr.body, None, self.module) {
                    return None;
                }
                let _ = allow_len;
                Some(Consumer::ForRange {
                    idx_local: fr.local.clone(),
                    body: (*fr.body).clone(),
                    uses_index: idx_outside_t,
                })
            }
            TypedExprKind::NewArray(count, init_fn)
                if is_length_of_or_alias(count, t_id, len_aliases) =>
            {
                let (idx_local, mut body, cap_bindings) = self.instantiate_index_fn(init_fn)?;
                // `cap_bindings` must not mention `t_id` other than via `t_id` as the array read
                // inside `body` (remember `Closure` captures `values`!).
                let mut only_indexed = true;
                let mut idx_outside_t = false;
                // Substitute any immutable capture holding `t_id` directly into `body`.
                let mut kept_caps = Vec::new();
                for (cap_l, cap_e) in cap_bindings {
                    if is_local_ref(&cap_e, t_id) {
                        substitute_local(&mut body, cap_l.id, &cap_e);
                    } else if expr_mentions_local(&cap_e, t_id) {
                        return None;
                    } else {
                        kept_caps.push((cap_l, cap_e));
                    }
                }
                inspect_indexed_uses(
                    &body,
                    t_id,
                    idx_local.id,
                    &mut only_indexed,
                    &mut idx_outside_t,
                );
                if !only_indexed || borrow_may_escape_iteration(&body, None, self.module) {
                    return None;
                }
                let Some(Type::Array(out_elem_ty)) = Some(&expr.ty) else {
                    return None;
                };
                if out_elem_ty.carries_loans(&self.types()) {
                    return None;
                }
                Some(Consumer::NewArray {
                    cap_bindings: kept_caps,
                    idx_local,
                    elem_body: body,
                    out_elem_ty: out_elem_ty.as_ref().clone(),
                    uses_index: idx_outside_t,
                    span: expr.span,
                })
            }
            _ => None,
        }
    }

    /// Inspects `between_bindings` for values whose drop may execute a user `Drop` before `P`
    /// traps (GC35 D2). Moves unconditional Copy-local drops or whole statements unused by `K` and
    /// later intervening bindings to `deferred_drops` (emitted immediately after the fused loop);
    /// returns `None` when a hazard cannot be safely moved.
    #[allow(clippy::too_many_arguments)]
    fn rescue_between_drops(
        &mut self,
        between_bindings: &mut Vec<(Local, TypedExpr)>,
        k_body: &TypedExpr,
        tail_bindings: &[(Local, TypedExpr)],
        result: Option<&TypedExpr>,
        alias_refs: &BTreeMap<usize, &TypedExpr>,
        allow_move: bool,
    ) -> Option<Vec<(Local, TypedExpr)>> {
        if between_bindings.is_empty() {
            return Some(Vec::new());
        }
        let module = self.module;
        let types = module.types();
        let mut known_pure = BTreeSet::new();
        let mut changed = true;
        while changed {
            changed = false;
            for (&id, &init) in alias_refs {
                if !known_pure.contains(&id) && is_known_drop_free(init, &known_pure, &types) {
                    known_pure.insert(id);
                    changed = true;
                }
            }
        }
        let mut k_reads = BTreeSet::new();
        collect_locals(k_body, &mut k_reads);
        let k_mutated = collect_mutated(k_body);
        let mut tail_reads = BTreeSet::new();
        for (_, e) in tail_bindings {
            collect_locals(e, &mut tail_reads);
        }
        if let Some(res) = result {
            collect_locals(res, &mut tail_reads);
        }

        let original = std::mem::take(between_bindings);
        let per_reads: Vec<BTreeSet<usize>> = original
            .iter()
            .map(|(_, e)| {
                let mut r = BTreeSet::new();
                collect_locals(e, &mut r);
                r
            })
            .collect();
        let per_mutated: Vec<BTreeSet<usize>> =
            original.iter().map(|(_, e)| collect_mutated(e)).collect();
        let mut later_between_read_counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut later_between_mut_counts: BTreeMap<usize, usize> = BTreeMap::new();
        for reads in &per_reads {
            for &id in reads {
                *later_between_read_counts.entry(id).or_insert(0) += 1;
            }
        }
        for mutated in &per_mutated {
            for &id in mutated {
                *later_between_mut_counts.entry(id).or_insert(0) += 1;
            }
        }
        let mut kept: Vec<(Local, TypedExpr)> = Vec::with_capacity(original.len());
        let mut deferred: Vec<(Local, TypedExpr)> = Vec::new();
        for idx in 0..original.len() {
            for &id in &per_reads[idx] {
                if let Some(count) = later_between_read_counts.get_mut(&id) {
                    *count -= 1;
                    if *count == 0 {
                        later_between_read_counts.remove(&id);
                    }
                }
            }
            for &id in &per_mutated[idx] {
                if let Some(count) = later_between_mut_counts.get_mut(&id) {
                    *count -= 1;
                    if *count == 0 {
                        later_between_mut_counts.remove(&id);
                    }
                }
            }

            let (local, mut expr) = original[idx].clone();
            let mut hazard = DropScan {
                module,
                types: &types,
                known_pure: &known_pure,
                k_reads: &k_reads,
                tail_reads: &tail_reads,
                later_between_reads: &later_between_read_counts,
                k_mutated: &k_mutated,
                later_between_mutated: &later_between_mut_counts,
                inner_bound: BTreeSet::new(),
                copy_locals: Vec::new(),
                unmovable: false,
            };
            hazard.visit(&expr, DropDest::Keep, false);
            if hazard.copy_locals.is_empty() && !hazard.unmovable {
                if !local.mutable && is_known_drop_free(&expr, &known_pure, &types) {
                    known_pure.insert(local.id);
                }
                kept.push((local, expr));
                continue;
            }
            if !allow_move {
                return None;
            }
            let mut moved_whole = false;
            if !hazard.unmovable && !hazard.copy_locals.is_empty() {
                // Rescue 1: copy locals dropped unconditionally. When the statement is a `Block`
                // containing unused `let _held = vid` bindings, lift those bindings directly so no
                // extra clone is introduced; otherwise append a zero-length-span read after the
                // fused loop so `last_use.rs` treats the earlier read as a refcount-bumping clone.
                let mut moved_ids: BTreeSet<usize> = BTreeSet::new();
                if let TypedExprKind::Block { bindings, result } = &mut expr.kind {
                    let mut used_in_block = vec![false; bindings.len()];
                    let mut seen_locals = BTreeSet::new();
                    collect_locals(result, &mut seen_locals);
                    for bind_idx in (0..bindings.len()).rev() {
                        used_in_block[bind_idx] = seen_locals.contains(&bindings[bind_idx].0.id);
                        collect_locals(&bindings[bind_idx].1, &mut seen_locals);
                    }
                    let mut remaining = Vec::with_capacity(bindings.len());
                    for bind_idx in 0..bindings.len() {
                        let (bl, binit) = &bindings[bind_idx];
                        if !used_in_block[bind_idx]
                            && let TypedExprKind::Local(vid) = binit.kind
                            && hazard.copy_locals.iter().any(|&(cid, _, _)| cid == vid)
                        {
                            let zspan = Span {
                                start: binit.span.start,
                                end: binit.span.start,
                                source: binit.span.source,
                            };
                            deferred.push((
                                bl.clone(),
                                TypedExpr {
                                    kind: TypedExprKind::Local(vid),
                                    ty: binit.ty.clone(),
                                    span: zspan,
                                },
                            ));
                            moved_ids.insert(vid);
                            continue;
                        }
                        remaining.push((bl.clone(), binit.clone()));
                    }
                    *bindings = remaining;
                    if bindings.is_empty() {
                        let unwrapped = (**result).clone();
                        expr = unwrapped;
                    }
                }
                let mut seen_extra = BTreeSet::new();
                for (vid, vty, vspan) in hazard.copy_locals {
                    if !moved_ids.contains(&vid) && seen_extra.insert(vid) {
                        let zspan = Span {
                            start: vspan.start,
                            end: vspan.start,
                            source: vspan.source,
                        };
                        let drop_local = self.fresh_local("$fuse_drop", vty.clone(), false, zspan);
                        deferred.push((
                            drop_local,
                            TypedExpr {
                                kind: TypedExprKind::Local(vid),
                                ty: vty,
                                span: zspan,
                            },
                        ));
                    }
                }
                if !local.mutable && is_known_drop_free(&expr, &known_pure, &types) {
                    known_pure.insert(local.id);
                }
                kept.push((local, expr));
                continue;
            }
            // Rescue 2: whole statement unused by `K` and later intervening bindings, with no
            // read/write conflict against them.
            let expr_reads = &per_reads[idx];
            let expr_mutated = &per_mutated[idx];
            let k_or_later_reads =
                |id: usize| k_reads.contains(&id) || later_between_read_counts.contains_key(&id);
            let k_or_later_mutated =
                |id: usize| k_mutated.contains(&id) || later_between_mut_counts.contains_key(&id);
            let conflicts = k_or_later_reads(local.id)
                || expr_reads.iter().any(|&id| k_or_later_mutated(id))
                || expr_mutated.iter().any(|&id| k_or_later_reads(id));
            if !conflicts {
                deferred.push((local, expr));
                moved_whole = true;
            }
            if !moved_whole {
                return None;
            }
        }
        *between_bindings = kept;
        Some(deferred)
    }

    #[allow(clippy::too_many_arguments)]
    fn try_execute_fusion(
        &mut self,
        outer_prefix: &[(Local, TypedExpr)],
        t_local: &Local,
        producer: Producer,
        mut plan: ConsumerPlan,
        block_ty: &Type,
        block_span: Span,
        aliases: &BTreeMap<usize, TypedExpr>,
    ) -> Option<TypedExpr> {
        let t_id = t_local.id;

        // E7: WASM limited heap refuses to eliminate growing builders.
        if self.options.wasm_limited_heap
            && matches!(&producer, Producer::Builder { cap: None, .. })
        {
            return None;
        }

        // E5 duplication limit for multi-push builders.
        let k_body_nodes = plan.consumer.body_nodes();
        if let Producer::Builder { push_count, .. } = &producer
            && *push_count > 1
            && k_body_nodes > DUPLICATE_BODY_NODES
        {
            return None;
        }

        let mut alias_refs: BTreeMap<usize, &TypedExpr> =
            aliases.iter().map(|(k, v)| (*k, v)).collect();
        for (l, e) in outer_prefix {
            if !l.mutable {
                alias_refs.insert(l.id, e);
            }
        }
        match &producer {
            Producer::Builder {
                prefix_bindings, ..
            } => {
                for (l, e) in prefix_bindings {
                    if !l.mutable {
                        alias_refs.insert(l.id, e);
                    }
                }
            }
            Producer::Comprehension {
                prefix_bindings,
                capture_bindings,
                ..
            } => {
                for (l, e) in prefix_bindings.iter().chain(capture_bindings.iter()) {
                    if !l.mutable {
                        alias_refs.insert(l.id, e);
                    }
                }
            }
        }
        for (l, e) in &plan.between_bindings {
            if !l.mutable {
                alias_refs.insert(l.id, e);
            }
        }
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer {
            for (l, e) in cap_bindings {
                if !l.mutable {
                    alias_refs.insert(l.id, e);
                }
            }
        }
        // E4 (drop timing): locals lifted out of a producer call/block must not delay observable
        // drops (or memory-only drops before an allocation under wasm_limited_heap) past
        // `plan.tail_bindings`, `plan.result`, or `C3`'s output array allocation.
        if !self.delayed_drop_allowed(
            producer.delayed_drop(),
            &plan.tail_bindings,
            plan.result.as_ref(),
            matches!(plan.consumer, Consumer::NewArray { .. }),
            &alias_refs,
            block_span,
        ) {
            return None;
        }
        let has_early_exit = plan.consumer.has_outer_break_or_return();
        let has_continue = plan.consumer.has_outer_continue();

        // E5 (GA73): intervening statements must not exit early before P finishes running.
        let has_outer_exit = |e: &TypedExpr| {
            expr_has_outer_break_or_return(e, false) || expr_has_outer_continue(e, false)
        };
        if plan.between_bindings.iter().any(|(_, e)| has_outer_exit(e)) {
            return None;
        }
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer
            && cap_bindings.iter().any(|(_, e)| has_outer_exit(e))
        {
            return None;
        }

        // E5: for early exit, P must not itself exit early, all pushes must lie inside the
        // single outermost loop with no trailing statements after that loop, and P must not
        // assign any local outside P or any local read after the consumer loop (GA73).
        if has_early_exit {
            match &producer {
                Producer::Builder { body_bindings, .. } => {
                    if body_bindings.iter().any(|(_, e)| has_outer_exit(e))
                        || !builder_allows_early_exit(body_bindings, self.module)
                    {
                        return None;
                    }
                }
                Producer::Comprehension { elem_body, .. } => {
                    if has_outer_exit(elem_body) {
                        return None;
                    }
                }
            }
            let mut tail_reads = BTreeSet::new();
            for (_, e) in &plan.tail_bindings {
                collect_locals(e, &mut tail_reads);
            }
            if let Some(res) = &plan.result {
                collect_locals(res, &mut tail_reads);
            }
            if producer.assigns_outside_or_read_in_tail(&tail_reads) {
                return None;
            }
        }
        // E5: for `continue`, every push must sit in tail position of its loop body.
        if has_continue
            && let Producer::Builder { body_bindings, .. } = &producer
            && !builder_allows_continue(body_bindings, self.module)
        {
            return None;
        }

        // E6 (structural): K and between_bindings must not write through `ref mut`, and must not
        // assign any local read by P.
        let p_reads = producer.read_locals();
        if !plan
            .between_bindings
            .iter()
            .all(|(_, e)| !writes_through_ref_mut(e) && !assigns_any(e, &p_reads))
        {
            return None;
        }
        if writes_through_ref_mut(plan.consumer.body_expr())
            || assigns_any(plan.consumer.body_expr(), &p_reads)
        {
            return None;
        }
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer
            && !cap_bindings
                .iter()
                .all(|(_, e)| !writes_through_ref_mut(e) && !assigns_any(e, &p_reads))
        {
            return None;
        }
        // E6 (ownership): between_bindings and C3 cap_bindings must not consume any owned local
        // read by P (directly or through aliases). When P reads a loan-carrying local that is not
        // declared inside P, has no initializer in `alias_refs`, and is not an unmutated function
        // parameter, its owner is unknown so every `needs_drop` local is treated as an owner.
        let types = self.module.types();
        let mut p_local_types = BTreeMap::new();
        producer.collect_local_types(&mut p_local_types);
        let p_inner = producer.declared_locals();
        let mut visited_p = BTreeSet::new();
        let mut queue: Vec<usize> = p_reads.iter().copied().collect();
        let mut owners = BTreeSet::new();
        let mut unknown_owners = false;
        while let Some(id) = queue.pop() {
            if !visited_p.insert(id) {
                continue;
            }
            if let Some(ty) = p_local_types.get(&id) {
                if ty.needs_drop(&types) {
                    owners.insert(id);
                }
                if let Some(init) = alias_refs.get(&id) {
                    collect_local_types(init, &mut p_local_types);
                    let mut next = BTreeSet::new();
                    collect_locals(init, &mut next);
                    for n_id in next {
                        if !visited_p.contains(&n_id) {
                            queue.push(n_id);
                        }
                    }
                } else if ty.carries_loans(&types)
                    && !p_inner.contains(&id)
                    && !(self.fn_params.contains(&id) && !self.fn_mutated.contains(&id))
                {
                    unknown_owners = true;
                }
            }
        }
        let consumes_p_owner = |e: &TypedExpr| -> bool {
            if unknown_owners {
                let mut e_types = BTreeMap::new();
                collect_local_types(e, &mut e_types);
                e_types
                    .iter()
                    .any(|(&id, ty)| ty.needs_drop(&types) && e.consuming_use(id, &types).is_some())
            } else {
                owners
                    .iter()
                    .any(|&id| e.consuming_use(id, &types).is_some())
            }
        };
        if plan
            .between_bindings
            .iter()
            .any(|(_, e)| consumes_p_owner(e))
        {
            return None;
        }
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer
            && cap_bindings.iter().any(|(_, e)| consumes_p_owner(e))
        {
            return None;
        }
        // E6 (reverse): P's body must not write through `ref mut` (outside its own builder) or
        // assign any local read by `between_bindings`, `cap_bindings`, or `K`.
        let mut c_reads = BTreeSet::new();
        for (_, e) in &plan.between_bindings {
            collect_locals(e, &mut c_reads);
        }
        collect_locals(plan.consumer.body_expr(), &mut c_reads);
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer {
            for (_, e) in cap_bindings {
                collect_locals(e, &mut c_reads);
            }
        }
        if let Producer::Builder { body_bindings, .. } = &producer
            && body_bindings.iter().any(|(l, _)| c_reads.contains(&l.id))
        {
            return None;
        }
        if producer.writes_to_any_or_ref_mut(&c_reads) {
            return None;
        }

        // E3 & E4 & E5 (effects). Check producer silence first (GB89): pre-push `WasmHeapFits`
        // checks run once before any push or consumer statement and are stripped for the silence
        // test, while checks in/after the first push remain active.
        let fe = self.fusion_effects().clone();
        let p_check_block = match &producer {
            Producer::Comprehension {
                prefix_bindings,
                capture_bindings,
                count,
                idx_local,
                elem_body,
                ..
            } => {
                let mut checked_elem = elem_body.clone();
                if let TypedExprKind::Length(base) = &peel_shared_ref(count).kind
                    && let TypedExprKind::Local(base_id) = peel_shared_ref(base).kind
                {
                    let dummy = TypedExpr {
                        kind: TypedExprKind::Local(usize::MAX - 1),
                        ty: collection_elem_type(&peel_shared_ref(base).ty)
                            .unwrap_or_else(|| elem_body.ty.clone()),
                        span: block_span,
                    };
                    let mut base_ids = vec![base_id];
                    for (pl, pe) in prefix_bindings.iter().chain(capture_bindings.iter()) {
                        if !pl.mutable
                            && let TypedExprKind::Local(pid) = peel_shared_ref(pe).kind
                            && base_ids.contains(&pid)
                        {
                            base_ids.push(pl.id);
                        }
                    }
                    for bid in base_ids {
                        replace_indexed_access(&mut checked_elem, bid, idx_local.id, &dummy);
                    }
                }
                let p_check_bindings: Vec<(Local, TypedExpr)> = prefix_bindings
                    .iter()
                    .chain(capture_bindings.iter())
                    .filter(|(l, _)| l.mutable || l.ty != Type::Unit)
                    .map(|(l, e)| {
                        let init = if l.mutable {
                            TypedExpr {
                                kind: TypedExprKind::Local(usize::MAX - 2),
                                ty: l.ty.clone(),
                                span: e.span,
                            }
                        } else {
                            let mut init = e.clone();
                            strip_heap_checks(&mut init, self.module);
                            init
                        };
                        (l.clone(), init)
                    })
                    .collect();
                TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: p_check_bindings,
                        result: Box::new(checked_elem),
                    },
                    ty: Type::Unit,
                    span: block_span,
                }
            }
            Producer::Builder {
                prefix_bindings,
                body_bindings,
                ..
            } => {
                let mut p_check_bindings: Vec<(Local, TypedExpr)> = outer_prefix
                    .iter()
                    .filter(|(l, _)| l.mutable)
                    .map(|(l, _)| {
                        (
                            l.clone(),
                            TypedExpr {
                                kind: TypedExprKind::Local(usize::MAX - 2),
                                ty: l.ty.clone(),
                                span: block_span,
                            },
                        )
                    })
                    .collect();
                // Keep immutable non-collection bindings (e.g. predicate closures) so
                // `FusionEffects` can resolve calls in `body_bindings`, while dummy-declaring
                // mutable locals and collection prefixes that stay before the fused loop (D4).
                for (l, e) in prefix_bindings {
                    if l.mutable || collection_elem_type(&l.ty).is_some() || l.ty == Type::Unit {
                        p_check_bindings.push((
                            l.clone(),
                            TypedExpr {
                                kind: TypedExprKind::Local(usize::MAX - 2),
                                ty: l.ty.clone(),
                                span: e.span,
                            },
                        ));
                    } else {
                        let mut init = e.clone();
                        strip_heap_checks(&mut init, self.module);
                        p_check_bindings.push((l.clone(), init));
                    }
                }
                let mut saw_push = false;
                for (l, e) in body_bindings {
                    let mut stripped = e.clone();
                    if contains_builder_push(e, self.module) {
                        saw_push = true;
                    } else if !saw_push {
                        strip_heap_checks(&mut stripped, self.module);
                    }
                    strip_builder_ops(&mut stripped, self.module);
                    p_check_bindings.push((l.clone(), stripped));
                }
                TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: p_check_bindings,
                        result: Box::new(TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: Type::Unit,
                            span: block_span,
                        }),
                    },
                    ty: Type::Unit,
                    span: block_span,
                }
            }
        };
        let p_is_silent = fe.expr_disjoint_from(
            self.module,
            &p_check_block,
            FUSION_FORBIDDEN_FOLD,
            &alias_refs,
        );
        if !p_is_silent
            && (has_early_exit
                || !fe.expr_disjoint_from(
                    self.module,
                    &p_check_block,
                    FUSION_FORBIDDEN_MAP,
                    &alias_refs,
                ))
        {
            return None;
        }

        // E3: wrap `between_bindings` + `K` (and `cap_bindings`) into a single `Block` so
        // `FusionEffects` sees `local_decls` for consumer-owned accumulators (e.g.
        // `let mut total = 0; total = total + v`). Replace `t[i]` in C2/C3 with a dummy local
        // because the fused loop reads the pushed element directly without bounds indexing.
        // When P is silent, residual `WasmHeapFits` checks in `between_bindings`/K are stripped
        // before E3 because they cannot overtake a trap or early exit in P (GB89).
        // When P is not silent, direct `WasmHeapFits` checks in `between_bindings` are deferred
        // past the fused loop (GD14), so only their count expression is checked here.
        let mut c_check_bindings: Vec<(Local, TypedExpr)> = if p_is_silent {
            plan.between_bindings.clone()
        } else {
            plan.between_bindings
                .iter()
                .map(|(l, e)| {
                    if let Some((Builtin::WasmHeapFits, _, [cap_arg])) =
                        match_builtin_call(e, self.module)
                    {
                        (l.clone(), cap_arg.clone())
                    } else {
                        (l.clone(), e.clone())
                    }
                })
                .collect()
        };
        let mut c_check_body = plan.consumer.body_expr().clone();
        match &plan.consumer {
            Consumer::ForRange { idx_local, .. } | Consumer::NewArray { idx_local, .. } => {
                let dummy = TypedExpr {
                    kind: TypedExprKind::Local(usize::MAX),
                    ty: producer.elem_ty().clone(),
                    span: block_span,
                };
                replace_indexed_access(&mut c_check_body, t_id, idx_local.id, &dummy);
            }
            Consumer::ForEach { .. } => {}
        }
        if let Consumer::NewArray { cap_bindings, .. } = &plan.consumer {
            c_check_bindings.extend(cap_bindings.clone());
        }
        let mut c_check_block = TypedExpr {
            kind: TypedExprKind::Block {
                bindings: c_check_bindings,
                result: Box::new(c_check_body),
            },
            ty: Type::Unit,
            span: block_span,
        };
        if p_is_silent {
            strip_heap_checks(&mut c_check_block, self.module);
        }
        if !fe.expr_disjoint_from(
            self.module,
            &c_check_block,
            FUSION_FORBIDDEN_FOLD,
            &alias_refs,
        ) {
            return None;
        }

        // GC35 D2: when P may trap and the program has user `Drop` implementations, ensure
        // intervening statements cannot run a `Drop` before P's trap by rescuing movable drops
        // to just after the fused loop (or aborting fusion when unmovable).
        let mut deferred_drops: Vec<(Local, TypedExpr)> = Vec::new();
        if !p_is_silent && !self.module.user_drops.is_empty() {
            let has_heap_fits = plan
                .between_bindings
                .iter()
                .any(|(_, e)| contains_heap_fits(e, self.module));
            let allow_move = !has_heap_fits && !matches!(plan.consumer, Consumer::NewArray { .. });
            let mut between_for_rescue = plan.between_bindings.clone();
            deferred_drops = self.rescue_between_drops(
                &mut between_for_rescue,
                plan.consumer.body_expr(),
                &plan.tail_bindings,
                plan.result.as_ref(),
                &alias_refs,
                allow_move,
            )?;
            plan.between_bindings = between_for_rescue;
        }

        // All checks passed! Construct the fused expression.
        let mut out_bindings: Vec<(Local, TypedExpr)> = outer_prefix.to_vec();
        let mut trailing_heap_checks: Vec<TypedExpr> = Vec::new();
        let mut deferred_between_checks: Vec<TypedExpr> = Vec::new();

        // For P2, replace any other `t.length` references in between/tail/result with `n`.
        let n_expr_for_replace = match &producer {
            Producer::Comprehension { count, .. } => {
                if is_simple_atom(count, &self.fn_mutated) {
                    Some(count.clone())
                } else {
                    None
                }
            }
            Producer::Builder { .. } => None,
        };

        let fused_expr = match producer {
            Producer::Comprehension {
                prefix_bindings,
                capture_bindings,
                count,
                idx_local,
                elem_body,
                elem_ty,
                is_list: _,
                delayed_drop: _,
                span: p_span,
            } => {
                out_bindings.extend(prefix_bindings);
                let n_local = if is_simple_atom(&count, &self.fn_mutated) {
                    None
                } else {
                    let l = self.fresh_local("$fuse_n", Type::I64, false, p_span);
                    out_bindings.push((l.clone(), count.clone()));
                    Some(l)
                };
                out_bindings.extend(capture_bindings);
                let n_ref = n_local.as_ref().map_or(count.clone(), |l| TypedExpr {
                    kind: TypedExprKind::Local(l.id),
                    ty: Type::I64,
                    span: p_span,
                });
                let len_replacement = n_expr_for_replace.unwrap_or_else(|| n_ref.clone());
                for (_, e) in &mut plan.between_bindings {
                    replace_length_of(e, t_id, &len_replacement);
                }
                for (_, e) in &mut deferred_drops {
                    replace_length_of(e, t_id, &len_replacement);
                }
                for (_, e) in &mut plan.tail_bindings {
                    replace_length_of(e, t_id, &len_replacement);
                }
                if let Some(res) = &mut plan.result {
                    replace_length_of(res, t_id, &len_replacement);
                }

                // E7 & native AllocationSize: validate length/byte-size before `between_bindings`
                // and the fused loop so P's allocation check precedes intervening statements (GB89).
                let check = make_wasm_heap_fits_call(elem_ty.clone(), n_ref.clone(), p_span);
                let u = self.fresh_local("$fuse_wf", Type::Unit, false, p_span);
                out_bindings.push((u, check));

                // Move `between_bindings` before the fused loop, deferring direct `WasmHeapFits`
                // checks past the loop when P is not silent (GD14).
                if p_is_silent {
                    out_bindings.extend(plan.between_bindings);
                } else {
                    self.emit_between_deferring_heap_fits(
                        plan.between_bindings,
                        &mut out_bindings,
                        &mut deferred_between_checks,
                    );
                }

                match plan.consumer {
                    Consumer::NewArray {
                        cap_bindings,
                        idx_local: c_idx,
                        elem_body: mut c_body,
                        out_elem_ty,
                        uses_index: _,
                        span: c_span,
                    } => {
                        out_bindings.extend(cap_bindings);
                        // Compose P2 + C3 directly into `NewArray(n, \i -> c_body[t[i] := p_elem])`!
                        let mut elem_p = elem_body;
                        let c_idx_expr = TypedExpr {
                            kind: TypedExprKind::Local(c_idx.id),
                            ty: Type::I64,
                            span: c_span,
                        };
                        substitute_local(&mut elem_p, idx_local.id, &c_idx_expr);
                        // Bind the producer element once, unconditionally, before `c_body` so
                        // producer traps run even on skipped branches and reads are not duplicated.
                        let p_val = self.fresh_local("$fuse_p", elem_ty.clone(), false, p_span);
                        let p_ref = TypedExpr {
                            kind: TypedExprKind::Local(p_val.id),
                            ty: elem_ty.clone(),
                            span: p_span,
                        };
                        replace_indexed_access(&mut c_body, t_id, c_idx.id, &p_ref);
                        // Package as a single-arg closure-free `NewArray`? Wait: `NewArray` takes a
                        // function expression (`Closure`/`Function`). Emit a bounded builder loop
                        // with `Vec.with_cap n` / `Vec.__push_within` / `Vec.__into_array` so we
                        // never need to synthesize a new `CheckedFunction`!
                        let b_local = self.fresh_local(
                            "$fuse_out",
                            Type::Vec(Box::new(out_elem_ty.clone())),
                            true,
                            c_span,
                        );
                        let out_cap = if out_elem_ty == elem_ty {
                            make_vec_with_cap(out_elem_ty.clone(), n_ref.clone(), p_span)
                        } else if p_is_silent {
                            make_vec_with_cap(out_elem_ty.clone(), n_ref.clone(), c_span)
                        } else {
                            make_vec_try_cap(
                                out_elem_ty.clone(),
                                elem_ty.clone(),
                                n_ref.clone(),
                                c_span,
                            )
                        };
                        out_bindings.push((b_local.clone(), out_cap));
                        let elem_tmp =
                            self.fresh_local("$fuse_v", out_elem_ty.clone(), false, c_span);
                        let push_call = make_vec_push_within(
                            out_elem_ty.clone(),
                            TypedExpr {
                                kind: TypedExprKind::Local(elem_tmp.id),
                                ty: out_elem_ty.clone(),
                                span: c_span,
                            },
                            &b_local,
                            c_span,
                        );
                        let loop_body = TypedExpr {
                            kind: TypedExprKind::Block {
                                bindings: vec![(p_val, elem_p), (elem_tmp, c_body)],
                                result: Box::new(push_call),
                            },
                            ty: Type::Unit,
                            span: c_span,
                        };
                        let fr = TypedExpr {
                            kind: TypedExprKind::ForRange(Box::new(TypedForRange {
                                local: c_idx,
                                start: Box::new(int_lit(0, c_span)),
                                step: Box::new(int_lit(1, c_span)),
                                finish: Box::new(n_ref),
                                body: Box::new(loop_body),
                                descending: false,
                                exclusive: true,
                                start_open: false,
                            })),
                            ty: Type::Unit,
                            span: c_span,
                        };
                        let u = self.fresh_local("$fuse_loop", Type::Unit, false, c_span);
                        out_bindings.push((u, fr));
                        make_vec_into_array(out_elem_ty, &b_local, c_span)
                    }
                    Consumer::ForEach { elem_local, body } => {
                        let mut k_body = body;
                        let mut pre_bind = Vec::new();
                        let val_local =
                            self.fresh_local(&elem_local.name, elem_ty.clone(), false, p_span);
                        pre_bind.push((val_local.clone(), elem_body));
                        let replacement = TypedExpr {
                            kind: TypedExprKind::Local(val_local.id),
                            ty: elem_ty.clone(),
                            span: p_span,
                        };
                        substitute_local(&mut k_body, elem_local.id, &replacement);
                        let loop_body = TypedExpr {
                            kind: TypedExprKind::Block {
                                bindings: pre_bind,
                                result: Box::new(k_body),
                            },
                            ty: Type::Unit,
                            span: p_span,
                        };
                        TypedExpr {
                            kind: TypedExprKind::ForRange(Box::new(TypedForRange {
                                local: idx_local,
                                start: Box::new(int_lit(0, p_span)),
                                step: Box::new(int_lit(1, p_span)),
                                finish: Box::new(n_ref),
                                body: Box::new(loop_body),
                                descending: false,
                                exclusive: true,
                                start_open: false,
                            })),
                            ty: Type::Unit,
                            span: p_span,
                        }
                    }
                    Consumer::ForRange {
                        idx_local: c_idx,
                        mut body,
                        uses_index: _,
                    } => {
                        let elem_tmp = self.fresh_local("$fuse_v", elem_ty.clone(), false, p_span);
                        let mut p_elem = elem_body;
                        let c_idx_expr = TypedExpr {
                            kind: TypedExprKind::Local(c_idx.id),
                            ty: Type::I64,
                            span: p_span,
                        };
                        substitute_local(&mut p_elem, idx_local.id, &c_idx_expr);
                        replace_indexed_access(
                            &mut body,
                            t_id,
                            c_idx.id,
                            &TypedExpr {
                                kind: TypedExprKind::Local(elem_tmp.id),
                                ty: elem_ty.clone(),
                                span: p_span,
                            },
                        );
                        let loop_body = TypedExpr {
                            kind: TypedExprKind::Block {
                                bindings: vec![(elem_tmp, p_elem)],
                                result: Box::new(body),
                            },
                            ty: Type::Unit,
                            span: p_span,
                        };
                        TypedExpr {
                            kind: TypedExprKind::ForRange(Box::new(TypedForRange {
                                local: c_idx,
                                start: Box::new(int_lit(0, p_span)),
                                step: Box::new(int_lit(1, p_span)),
                                finish: Box::new(n_ref),
                                body: Box::new(loop_body),
                                descending: false,
                                exclusive: true,
                                start_open: false,
                            })),
                            ty: Type::Unit,
                            span: p_span,
                        }
                    }
                }
            }
            Producer::Builder {
                prefix_bindings,
                builder_id,
                cap,
                prior_try_elem,
                cap_span,
                mut body_bindings,
                elem_ty,
                is_list: _,
                push_count: _,
                has_prior_heap_check,
                delayed_drop: _,
                span: p_span,
            } => {
                out_bindings.extend(prefix_bindings);

                // E7 & native AllocationSize: validate bounded builder capacity before
                // `between_bindings` (first check, or 2nd+ when P is silent); defer only when P
                // may trap/diverge (GB89).
                if let Some(cap_expr) = cap.clone() {
                    let check = make_wasm_heap_fits_call(elem_ty.clone(), cap_expr, p_span);
                    if has_prior_heap_check && !p_is_silent {
                        trailing_heap_checks.push(check);
                    } else {
                        let u = self.fresh_local("$fuse_wf", Type::Unit, false, p_span);
                        out_bindings.push((u, check));
                    }
                }

                if p_is_silent {
                    out_bindings.extend(plan.between_bindings);
                } else {
                    self.emit_between_deferring_heap_fits(
                        plan.between_bindings,
                        &mut out_bindings,
                        &mut deferred_between_checks,
                    );
                }

                // For C3 over P1, allocate the rebuilt output builder right before P1's loop.
                let out_builder = if let Consumer::NewArray {
                    cap_bindings,
                    out_elem_ty,
                    span: c_span,
                    ..
                } = &plan.consumer
                {
                    out_bindings.extend(cap_bindings.clone());
                    let ob = self.fresh_local(
                        "$fuse_out",
                        Type::Vec(Box::new(out_elem_ty.clone())),
                        true,
                        *c_span,
                    );
                    let first_elem = prior_try_elem.as_ref().unwrap_or(&elem_ty);
                    let first_span = cap_span.unwrap_or(p_span);
                    let init = match &cap {
                        Some(n) => {
                            if out_elem_ty == first_elem {
                                make_vec_with_cap(out_elem_ty.clone(), n.clone(), first_span)
                            } else if p_is_silent {
                                make_vec_with_cap(out_elem_ty.clone(), n.clone(), *c_span)
                            } else {
                                make_vec_try_cap(
                                    out_elem_ty.clone(),
                                    first_elem.clone(),
                                    n.clone(),
                                    *c_span,
                                )
                            }
                        }
                        None => make_vec_empty(out_elem_ty.clone(), *c_span),
                    };
                    out_bindings.push((ob.clone(), init));
                    Some((ob, out_elem_ty.clone(), cap.is_some()))
                } else {
                    None
                };

                // For C2/C3 with `uses_index`, add a 0-based counter incremented per emitted item.
                let out_idx_local = match &plan.consumer {
                    Consumer::ForRange {
                        uses_index: true, ..
                    }
                    | Consumer::NewArray {
                        uses_index: true, ..
                    } => {
                        let l = self.fresh_local("$fuse_oi", Type::I64, true, p_span);
                        out_bindings.push((l.clone(), int_lit(0, p_span)));
                        Some(l)
                    }
                    _ => None,
                };

                // Replace every push to `builder_id` in `body_bindings` with consumer step `K`.
                for (_, init) in &mut body_bindings {
                    self.replace_builder_pushes(
                        init,
                        builder_id,
                        &elem_ty,
                        t_id,
                        &plan.consumer,
                        out_builder.as_ref(),
                        out_idx_local.as_ref(),
                    );
                }
                out_bindings.extend(body_bindings);

                if let Some((ob, out_elem_ty, bounded)) = out_builder {
                    if bounded {
                        make_vec_into_array(out_elem_ty, &ob, p_span)
                    } else {
                        make_vec_to_array(out_elem_ty, &ob, p_span)
                    }
                } else {
                    TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span: p_span,
                    }
                }
            }
        };

        trailing_heap_checks.extend(deferred_between_checks);
        if !deferred_drops.is_empty() || !trailing_heap_checks.is_empty() {
            if let Some(c_local) = plan.consumer_binding_local {
                out_bindings.push((c_local, fused_expr));
                out_bindings.extend(deferred_drops);
                for check in trailing_heap_checks {
                    let u = self.fresh_local("$fuse_wf2", Type::Unit, false, block_span);
                    out_bindings.push((u, check));
                }
                out_bindings.extend(plan.tail_bindings);
                let result = plan.result.unwrap_or(TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Unit,
                    span: block_span,
                });
                return Some(TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: out_bindings,
                        result: Box::new(result),
                    },
                    ty: block_ty.clone(),
                    span: block_span,
                });
            } else {
                let res_local =
                    self.fresh_local("$fuse_res", fused_expr.ty.clone(), false, block_span);
                out_bindings.push((res_local.clone(), fused_expr));
                out_bindings.extend(deferred_drops);
                for check in trailing_heap_checks {
                    let u = self.fresh_local("$fuse_wf2", Type::Unit, false, block_span);
                    out_bindings.push((u, check));
                }
                return Some(TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: out_bindings,
                        result: Box::new(TypedExpr {
                            kind: TypedExprKind::Local(res_local.id),
                            ty: res_local.ty,
                            span: block_span,
                        }),
                    },
                    ty: block_ty.clone(),
                    span: block_span,
                });
            }
        }

        if let Some(c_local) = plan.consumer_binding_local {
            out_bindings.push((c_local, fused_expr));
            out_bindings.extend(plan.tail_bindings);
            let result = plan.result.unwrap_or(TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: block_span,
            });
            Some(TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: out_bindings,
                    result: Box::new(result),
                },
                ty: block_ty.clone(),
                span: block_span,
            })
        } else if out_bindings.is_empty() {
            Some(fused_expr)
        } else {
            Some(TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: out_bindings,
                    result: Box::new(fused_expr),
                },
                ty: block_ty.clone(),
                span: block_span,
            })
        }
    }

    fn emit_between_deferring_heap_fits(
        &mut self,
        between: Vec<(Local, TypedExpr)>,
        out_bindings: &mut Vec<(Local, TypedExpr)>,
        deferred: &mut Vec<TypedExpr>,
    ) {
        for (local, init) in between {
            if let Some((Builtin::WasmHeapFits, types, [cap_arg])) =
                match_builtin_call(&init, self.module)
                && let Some(elem_ty) = types.first().cloned()
            {
                let cap_span = cap_arg.span;
                let cap_expr = cap_arg.clone();
                let check_span = init.span;
                let cap_local = self.fresh_local("$fuse_wf_cap", Type::I64, false, cap_span);
                let cap_ref = TypedExpr {
                    kind: TypedExprKind::Local(cap_local.id),
                    ty: Type::I64,
                    span: cap_span,
                };
                out_bindings.push((cap_local, cap_expr));
                out_bindings.push((
                    local,
                    TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span: check_span,
                    },
                ));
                deferred.push(make_wasm_heap_fits_call(elem_ty, cap_ref, check_span));
            } else {
                out_bindings.push((local, init));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn replace_builder_pushes(
        &mut self,
        expr: &mut TypedExpr,
        builder_id: usize,
        elem_ty: &Type,
        t_id: usize,
        consumer: &Consumer,
        out_builder: Option<&(Local, Type, bool)>,
        out_idx_local: Option<&Local>,
    ) {
        if let Some((builtin, _types, args)) = match_builtin_call(expr, self.module)
            && matches!(
                builtin,
                Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
            )
            && let [val_arg, ref_arg] = args
            && is_mut_local_ref(ref_arg, builder_id)
        {
            let span = expr.span;
            let val_expr = val_arg.clone();
            *expr = self.instantiate_consumer_step(
                val_expr,
                elem_ty,
                t_id,
                consumer,
                out_builder,
                out_idx_local,
                span,
            );
            return;
        }
        let _ = expr.try_for_each_child_mut(&mut |child| {
            self.replace_builder_pushes(
                child,
                builder_id,
                elem_ty,
                t_id,
                consumer,
                out_builder,
                out_idx_local,
            );
            Ok(())
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn instantiate_consumer_step(
        &mut self,
        val_expr: TypedExpr,
        elem_ty: &Type,
        t_id: usize,
        consumer: &Consumer,
        out_builder: Option<&(Local, Type, bool)>,
        out_idx_local: Option<&Local>,
        span: Span,
    ) -> TypedExpr {
        let mut bindings = Vec::new();
        let val_local = self.fresh_local("$fuse_v", elem_ty.clone(), false, span);
        bindings.push((val_local.clone(), val_expr));

        // If a filtered output index counter is active, capture & advance it before `K` so even
        // `continue` inside `K` leaves the counter incremented.
        let cur_idx_expr = out_idx_local.map(|oi| {
            let cur = self.fresh_local("$fuse_ci", Type::I64, false, span);
            bindings.push((
                cur.clone(),
                TypedExpr {
                    kind: TypedExprKind::Local(oi.id),
                    ty: Type::I64,
                    span,
                },
            ));
            let inc = TypedExpr {
                kind: TypedExprKind::Assign(
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Local(oi.id),
                        ty: Type::I64,
                        span,
                    }),
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Binary(
                            BinaryOp::Add,
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Local(oi.id),
                                ty: Type::I64,
                                span,
                            }),
                            Box::new(int_lit(1, span)),
                        ),
                        ty: Type::I64,
                        span,
                    }),
                ),
                ty: Type::Unit,
                span,
            };
            let u = self.fresh_local("$fuse_inc", Type::Unit, false, span);
            bindings.push((u, inc));
            TypedExpr {
                kind: TypedExprKind::Local(cur.id),
                ty: Type::I64,
                span,
            }
        });

        let result = match consumer {
            Consumer::ForEach { elem_local, body } => {
                let mut k = body.clone();
                let mut map = BTreeMap::new();
                let mut mutated = BTreeSet::new();
                let replacement = TypedExpr {
                    kind: TypedExprKind::Local(val_local.id),
                    ty: elem_ty.clone(),
                    span,
                };
                ce_inline::remap_expr(&mut k, &mut map, self.next_local, &mut mutated);
                substitute_local(&mut k, elem_local.id, &replacement);
                k
            }
            Consumer::ForRange {
                idx_local, body, ..
            } => {
                let mut k = body.clone();
                let mut map = BTreeMap::new();
                let mut mutated = BTreeSet::new();
                ce_inline::remap_expr(&mut k, &mut map, self.next_local, &mut mutated);
                replace_indexed_access(
                    &mut k,
                    t_id,
                    idx_local.id,
                    &TypedExpr {
                        kind: TypedExprKind::Local(val_local.id),
                        ty: elem_ty.clone(),
                        span,
                    },
                );
                if let Some(ci) = cur_idx_expr {
                    substitute_local(&mut k, idx_local.id, &ci);
                }
                k
            }
            Consumer::NewArray {
                idx_local,
                elem_body,
                ..
            } => {
                let (ob, out_elem_ty, bounded) = out_builder.expect("C3 has rebuilt builder");
                let mut k = elem_body.clone();
                let mut map = BTreeMap::new();
                let mut mutated = BTreeSet::new();
                ce_inline::remap_expr(&mut k, &mut map, self.next_local, &mut mutated);
                replace_indexed_access(
                    &mut k,
                    t_id,
                    idx_local.id,
                    &TypedExpr {
                        kind: TypedExprKind::Local(val_local.id),
                        ty: elem_ty.clone(),
                        span,
                    },
                );
                if let Some(ci) = cur_idx_expr {
                    substitute_local(&mut k, idx_local.id, &ci);
                }
                if *bounded {
                    make_vec_push_within(out_elem_ty.clone(), k, ob, span)
                } else {
                    make_vec_push_mut(out_elem_ty.clone(), k, ob, span)
                }
            }
        };

        TypedExpr {
            kind: TypedExprKind::Block {
                bindings,
                result: Box::new(result),
            },
            ty: Type::Unit,
            span,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum DropTiming {
    #[default]
    Unaffected,
    MemoryOnly,
    Observable,
}

fn type_drop_timing(ty: &Type, types: &TypeContext<'_>) -> DropTiming {
    if !ty.needs_drop(types) {
        return DropTiming::Unaffected;
    }
    if ty.stores_some(types, |part| {
        part.runs_on_drop(types)
            || matches!(part, Type::Shared(..))
            || part.is_objc_object()
            || part.is_objc_block(types)
            || part.is_com_interface()
    }) {
        DropTiming::Observable
    } else {
        DropTiming::MemoryOnly
    }
}

fn expr_drop_timing(
    expr: &TypedExpr,
    aliases: &BTreeMap<usize, TypedExpr>,
    types: &TypeContext<'_>,
    visited: &mut BTreeSet<usize>,
) -> DropTiming {
    if !expr.ty.needs_drop(types) {
        return DropTiming::Unaffected;
    }
    if !matches!(expr.ty, Type::Function(..)) {
        return type_drop_timing(&expr.ty, types);
    }
    match &expr.kind {
        TypedExprKind::Function(_) => DropTiming::Unaffected,
        TypedExprKind::Closure(_, captures) => {
            let mut worst = DropTiming::Unaffected;
            for cap in captures {
                worst = worst.max(expr_drop_timing(cap, aliases, types, visited));
                if worst == DropTiming::Observable {
                    break;
                }
            }
            worst
        }
        TypedExprKind::Local(id) => {
            if !visited.insert(*id) {
                return DropTiming::Observable;
            }
            let timing = match aliases.get(id) {
                Some(init) => expr_drop_timing(init, aliases, types, visited),
                None => DropTiming::Observable,
            };
            visited.remove(id);
            timing
        }
        TypedExprKind::Borrow(inner, _)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::Dereference(inner)
        | TypedExprKind::ReferenceOperand(inner)
        | TypedExprKind::Cast(inner) => expr_drop_timing(inner, aliases, types, visited),
        TypedExprKind::Block { bindings, result } => {
            let mut block_aliases = aliases.clone();
            for (l, e) in bindings {
                if !l.mutable {
                    block_aliases.insert(l.id, e.clone());
                }
            }
            expr_drop_timing(result, &block_aliases, types, visited)
        }
        _ => DropTiming::Observable,
    }
}

fn bindings_drop_timing(
    bindings: &[Binding],
    aliases: &BTreeMap<usize, TypedExpr>,
    types: &TypeContext<'_>,
) -> DropTiming {
    let mut local_aliases = aliases.clone();
    let mut worst = DropTiming::Unaffected;
    for (local, init) in bindings {
        let timing = expr_drop_timing(init, &local_aliases, types, &mut BTreeSet::new());
        worst = worst.max(timing);
        if !local.mutable {
            local_aliases.insert(local.id, init.clone());
        }
        if worst == DropTiming::Observable {
            break;
        }
    }
    worst
}

enum Producer {
    Builder {
        prefix_bindings: Vec<(Local, TypedExpr)>,
        builder_id: usize,
        cap: Option<TypedExpr>,
        prior_try_elem: Option<Type>,
        cap_span: Option<Span>,
        body_bindings: Vec<(Local, TypedExpr)>,
        elem_ty: Type,
        #[allow(dead_code)]
        is_list: bool,
        push_count: usize,
        has_prior_heap_check: bool,
        delayed_drop: DropTiming,
        span: Span,
    },
    Comprehension {
        prefix_bindings: Vec<(Local, TypedExpr)>,
        capture_bindings: Vec<(Local, TypedExpr)>,
        count: TypedExpr,
        idx_local: Local,
        elem_body: TypedExpr,
        elem_ty: Type,
        #[allow(dead_code)]
        is_list: bool,
        delayed_drop: DropTiming,
        span: Span,
    },
}

impl Producer {
    fn delayed_drop(&self) -> DropTiming {
        match self {
            Producer::Builder { delayed_drop, .. }
            | Producer::Comprehension { delayed_drop, .. } => *delayed_drop,
        }
    }

    fn elem_ty(&self) -> &Type {
        match self {
            Producer::Builder { elem_ty, .. } | Producer::Comprehension { elem_ty, .. } => elem_ty,
        }
    }

    fn read_locals(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        match self {
            Producer::Builder {
                prefix_bindings,
                cap,
                body_bindings,
                ..
            } => {
                for (_, e) in prefix_bindings {
                    collect_locals(e, &mut out);
                }
                if let Some(c) = cap {
                    collect_locals(c, &mut out);
                }
                for (_, e) in body_bindings {
                    collect_locals(e, &mut out);
                }
            }
            Producer::Comprehension {
                prefix_bindings,
                capture_bindings,
                count,
                elem_body,
                ..
            } => {
                for (_, e) in prefix_bindings.iter().chain(capture_bindings.iter()) {
                    collect_locals(e, &mut out);
                }
                collect_locals(count, &mut out);
                collect_locals(elem_body, &mut out);
            }
        }
        out
    }

    fn collect_local_types(&self, out: &mut BTreeMap<usize, Type>) {
        match self {
            Producer::Builder {
                prefix_bindings,
                cap,
                body_bindings,
                ..
            } => {
                for (_, e) in prefix_bindings {
                    collect_local_types(e, out);
                }
                if let Some(c) = cap {
                    collect_local_types(c, out);
                }
                for (_, e) in body_bindings {
                    collect_local_types(e, out);
                }
            }
            Producer::Comprehension {
                prefix_bindings,
                capture_bindings,
                count,
                elem_body,
                ..
            } => {
                for (_, e) in prefix_bindings.iter().chain(capture_bindings.iter()) {
                    collect_local_types(e, out);
                }
                collect_local_types(count, out);
                collect_local_types(elem_body, out);
            }
        }
    }

    fn declared_locals(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        match self {
            Producer::Builder {
                builder_id,
                body_bindings,
                ..
            } => {
                out.insert(*builder_id);
                for (l, e) in body_bindings {
                    out.insert(l.id);
                    collect_inner_decls(e, &mut out);
                }
            }
            Producer::Comprehension {
                idx_local,
                elem_body,
                ..
            } => {
                out.insert(idx_local.id);
                collect_inner_decls(elem_body, &mut out);
            }
        }
        out
    }

    fn assigns_outside_or_read_in_tail(&self, tail_reads: &BTreeSet<usize>) -> bool {
        match self {
            Producer::Builder {
                builder_id,
                prefix_bindings,
                body_bindings,
                ..
            } => {
                let mut inner = BTreeSet::new();
                inner.insert(*builder_id);
                for (l, e) in prefix_bindings.iter().chain(body_bindings.iter()) {
                    inner.insert(l.id);
                    collect_inner_decls(e, &mut inner);
                }
                body_bindings
                    .iter()
                    .any(|(_, e)| assigns_outside_or_in(e, &inner, tail_reads))
            }
            Producer::Comprehension {
                idx_local,
                elem_body,
                ..
            } => {
                let mut inner = BTreeSet::new();
                inner.insert(idx_local.id);
                collect_inner_decls(elem_body, &mut inner);
                assigns_outside_or_in(elem_body, &inner, tail_reads)
            }
        }
    }

    fn writes_to_any_or_ref_mut(&self, reads: &BTreeSet<usize>) -> bool {
        match self {
            Producer::Builder {
                builder_id,
                body_bindings,
                ..
            } => {
                let mut inner = BTreeSet::new();
                inner.insert(*builder_id);
                for (l, e) in body_bindings {
                    inner.insert(l.id);
                    collect_inner_decls(e, &mut inner);
                }
                body_bindings.iter().any(|(_, e)| {
                    writes_through_ref_mut_except(e, Some(*builder_id))
                        || assigns_outer_in(e, reads, &inner)
                })
            }
            Producer::Comprehension {
                idx_local,
                elem_body,
                ..
            } => {
                let mut inner = BTreeSet::new();
                inner.insert(idx_local.id);
                collect_inner_decls(elem_body, &mut inner);
                writes_through_ref_mut_except(elem_body, None)
                    || assigns_outer_in(elem_body, reads, &inner)
            }
        }
    }
}

enum Consumer {
    ForEach {
        elem_local: Local,
        body: TypedExpr,
    },
    ForRange {
        idx_local: Local,
        body: TypedExpr,
        uses_index: bool,
    },
    NewArray {
        cap_bindings: Vec<(Local, TypedExpr)>,
        idx_local: Local,
        elem_body: TypedExpr,
        out_elem_ty: Type,
        uses_index: bool,
        span: Span,
    },
}

impl Consumer {
    fn body_expr(&self) -> &TypedExpr {
        match self {
            Consumer::ForEach { body, .. } | Consumer::ForRange { body, .. } => body,
            Consumer::NewArray { elem_body, .. } => elem_body,
        }
    }

    fn body_nodes(&self) -> usize {
        count_nodes(self.body_expr())
    }

    fn has_outer_break_or_return(&self) -> bool {
        matches!(self, Consumer::ForEach { .. } | Consumer::ForRange { .. })
            && expr_has_outer_break_or_return(self.body_expr(), false)
    }

    fn has_outer_continue(&self) -> bool {
        matches!(self, Consumer::ForEach { .. } | Consumer::ForRange { .. })
            && expr_has_outer_continue(self.body_expr(), false)
    }
}

struct ConsumerPlan {
    between_bindings: Vec<(Local, TypedExpr)>,
    consumer: Consumer,
    consumer_binding_local: Option<Local>,
    tail_bindings: Vec<(Local, TypedExpr)>,
    result: Option<TypedExpr>,
    delayed_drop: DropTiming,
}

fn has_fusion_candidate(func: &CheckedFunction, module: &CheckedModule) -> bool {
    fn scan(expr: &TypedExpr, module: &CheckedModule) -> bool {
        match &expr.kind {
            TypedExprKind::ForEach(_)
            | TypedExprKind::ForRange(_)
            | TypedExprKind::NewArray(..)
            | TypedExprKind::NewList(..) => return true,
            TypedExprKind::Call(callee, args) => {
                if let Some((b, _, _)) = match_builtin_call(expr, module)
                    && matches!(
                        b,
                        Builtin::VecWithCapacity | Builtin::VecTryCapacity | Builtin::VecEmpty
                    )
                {
                    return true;
                }
                if args
                    .iter()
                    .any(|a| collection_elem_type(&peel_shared_ref(a).ty).is_some())
                    && matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(_)))
                {
                    return true;
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs)
                if collection_elem_type(&peel_shared_ref(lhs).ty).is_some()
                    && pipe_call_parts(rhs).is_some() =>
            {
                return true;
            }
            _ => {}
        }
        expr.children().into_iter().any(|c| scan(c, module))
    }
    scan(&func.body, module)
}

fn pipe_call_parts(rhs: &TypedExpr) -> Option<(&TypedExpr, &[TypedExpr])> {
    match &rhs.kind {
        TypedExprKind::Call(callee, partial) => Some((callee.as_ref(), partial.as_slice())),
        TypedExprKind::Function(_) => Some((rhs, &[])),
        _ => None,
    }
}

fn collection_elem_type(ty: &Type) -> Option<Type> {
    match ty {
        Type::Array(elem) | Type::List(elem) | Type::Vec(elem) => Some(elem.as_ref().clone()),
        Type::Reference(inner, false) => collection_elem_type(inner),
        _ => None,
    }
}

fn match_builtin_call<'e>(
    expr: &'e TypedExpr,
    module: &'e CheckedModule,
) -> Option<(Builtin, &'e [Type], &'e [TypedExpr])> {
    let TypedExprKind::Call(callee, args) = &expr.kind else {
        return None;
    };
    match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(inst)) => {
            Some((inst.builtin, &inst.types, args.as_slice()))
        }
        TypedExprKind::Function(FunctionRef::User(id)) => {
            let func = module.functions.get(*id)?;
            let inst = call_specialization::builtin_wrapper(func)?;
            if args.len() == inst.builtin.scheme().parameters.len() {
                Some((inst.builtin, &inst.types, args.as_slice()))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_wasm_heap_fits_call(expr: &TypedExpr, module: &CheckedModule) -> bool {
    matches!(
        match_builtin_call(expr, module),
        Some((Builtin::WasmHeapFits, _, _))
    )
}

fn match_builder_finish(
    expr: &TypedExpr,
    builder_id: usize,
    module: &CheckedModule,
) -> Option<bool> {
    let expr = peel_shared_ref(expr);
    if matches!(expr.kind, TypedExprKind::Local(id) if id == builder_id) {
        return Some(false);
    }
    let (builtin, _, args) = match_builtin_call(expr, module)?;
    match (builtin, args) {
        (Builtin::VecToArray | Builtin::VecIntoArray, [arg]) if matches!(peel_shared_ref(arg).kind, TypedExprKind::Local(id) if id == builder_id) => {
            Some(false)
        }
        (Builtin::ArrayToList, [inner]) => {
            let (inner_b, _, inner_args) = match_builtin_call(peel_shared_ref(inner), module)?;
            if matches!(inner_b, Builtin::VecToArray | Builtin::VecIntoArray)
                && matches!(inner_args, [arg] if matches!(peel_shared_ref(arg).kind, TypedExprKind::Local(id) if id == builder_id))
            {
                Some(true)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn validate_builder_uses(
    expr: &TypedExpr,
    b_id: usize,
    module: &CheckedModule,
    push_count: &mut usize,
    saw_growing_push: &mut bool,
) -> bool {
    if let Some((builtin, _, args)) = match_builtin_call(expr, module) {
        let is_push = matches!(
            builtin,
            Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
        );
        if is_push
            && let [val_arg, ref_arg] = args
            && is_mut_local_ref(ref_arg, b_id)
        {
            if expr_mentions_local(val_arg, b_id) {
                return false;
            }
            if matches!(builtin, Builtin::VecPushMut | Builtin::VecPushMutStd) {
                *saw_growing_push = true;
            }
            *push_count += 1;
            return true;
        }
    }
    match &expr.kind {
        TypedExprKind::Local(id) => *id != b_id,
        TypedExprKind::Closure(_, caps) => caps.iter().all(|c| !expr_mentions_local(c, b_id)),
        TypedExprKind::Lambda(lam) => {
            !lam.captures.iter().any(|c| c.id == b_id) && !expr_mentions_local(&lam.body, b_id)
        }
        TypedExprKind::Match(m) => {
            validate_builder_uses(&m.value, b_id, module, push_count, saw_growing_push)
                && m.arms.iter().all(|arm| {
                    arm.alternatives.iter().all(|alt| {
                        alt.steps
                            .iter()
                            .all(|step| !expr_mentions_local(step.expression(), b_id))
                            && alt
                                .bindings
                                .iter()
                                .all(|(_, v)| !expr_mentions_local(v, b_id))
                    }) && arm
                        .guard
                        .as_ref()
                        .is_none_or(|g| !expr_mentions_local(g, b_id))
                        && validate_builder_uses(
                            &arm.body,
                            b_id,
                            module,
                            push_count,
                            saw_growing_push,
                        )
                })
        }
        _ => expr
            .children()
            .into_iter()
            .all(|c| validate_builder_uses(c, b_id, module, push_count, saw_growing_push)),
    }
}

fn pushing_loop_body<'a>(expr: &'a TypedExpr, module: &CheckedModule) -> Option<&'a TypedExpr> {
    match &expr.kind {
        TypedExprKind::ForEach(fe) => {
            (!contains_builder_push(&fe.source, module)).then_some(&fe.body)
        }
        TypedExprKind::ForRange(fr) => (!contains_builder_push(&fr.start, module)
            && !contains_builder_push(&fr.step, module)
            && !contains_builder_push(&fr.finish, module))
        .then_some(&fr.body),
        TypedExprKind::While { condition, body } => {
            (!contains_builder_push(condition, module)).then_some(body)
        }
        _ => None,
    }
}

fn builder_allows_early_exit(body_bindings: &[(Local, TypedExpr)], module: &CheckedModule) -> bool {
    // Allow zero or more non-push bindings before a single outermost loop; no pushes outside the
    // loop, no pushes in loop headers or nested loops, and no bindings after that loop (GD68).
    let mut loop_idx = None;
    for (i, (_, e)) in body_bindings.iter().enumerate() {
        let is_loop = matches!(
            e.kind,
            TypedExprKind::ForEach(_) | TypedExprKind::ForRange(_) | TypedExprKind::While { .. }
        );
        if is_loop {
            if loop_idx.is_some() {
                return false;
            }
            loop_idx = Some(i);
            if i != body_bindings.len() - 1 {
                return false;
            }
        } else if contains_builder_push(e, module) {
            return false;
        }
    }
    let Some(i) = loop_idx else {
        return false;
    };
    let Some(loop_body) = pushing_loop_body(&body_bindings[i].1, module) else {
        return false;
    };
    !contains_push_in_nested_loop(loop_body, false, module)
}

fn contains_builder_push(expr: &TypedExpr, module: &CheckedModule) -> bool {
    if let Some((b, _, _)) = match_builtin_call(expr, module)
        && matches!(
            b,
            Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
        )
    {
        return true;
    }
    expr.children()
        .into_iter()
        .any(|c| contains_builder_push(c, module))
}

fn contains_push_in_nested_loop(expr: &TypedExpr, nested: bool, module: &CheckedModule) -> bool {
    if nested && contains_builder_push(expr, module) {
        return true;
    }
    match &expr.kind {
        TypedExprKind::ForEach(fe) => {
            contains_push_in_nested_loop(&fe.source, nested, module)
                || contains_push_in_nested_loop(&fe.body, true, module)
        }
        TypedExprKind::ForRange(fr) => {
            contains_push_in_nested_loop(&fr.start, nested, module)
                || contains_push_in_nested_loop(&fr.step, nested, module)
                || contains_push_in_nested_loop(&fr.finish, nested, module)
                || contains_push_in_nested_loop(&fr.body, true, module)
        }
        TypedExprKind::While { condition, body } => {
            contains_push_in_nested_loop(condition, nested, module)
                || contains_push_in_nested_loop(body, true, module)
        }
        _ => expr
            .children()
            .into_iter()
            .any(|c| contains_push_in_nested_loop(c, nested, module)),
    }
}

fn builder_allows_continue(body_bindings: &[(Local, TypedExpr)], module: &CheckedModule) -> bool {
    // Every push must sit in tail position of a builder-owned loop body whose header has no push,
    // so `continue` cannot leave the loop or skip code after the emitted consumer step.
    body_bindings
        .iter()
        .all(|(_, e)| expr_allows_continue(e, module))
}

fn expr_allows_continue(expr: &TypedExpr, module: &CheckedModule) -> bool {
    if !contains_builder_push(expr, module) {
        return true;
    }
    match &expr.kind {
        TypedExprKind::ForEach(_) | TypedExprKind::ForRange(_) | TypedExprKind::While { .. } => {
            pushing_loop_body(expr, module).is_some_and(|body| pushes_only_at_tail(body, module))
        }
        TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            !contains_builder_push(condition, module)
                && expr_allows_continue(then_branch, module)
                && expr_allows_continue(else_branch, module)
        }
        TypedExprKind::Match(m) => {
            !contains_builder_push(&m.value, module)
                && m.arms.iter().all(|arm| {
                    arm.alternatives.iter().all(|alt| {
                        alt.steps
                            .iter()
                            .all(|step| !contains_builder_push(step.expression(), module))
                            && alt
                                .bindings
                                .iter()
                                .all(|(_, v)| !contains_builder_push(v, module))
                    }) && arm
                        .guard
                        .as_ref()
                        .is_none_or(|g| !contains_builder_push(g, module))
                        && expr_allows_continue(&arm.body, module)
                })
        }
        TypedExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .all(|(_, e)| expr_allows_continue(e, module))
                && expr_allows_continue(result, module)
        }
        _ => false,
    }
}

fn pushes_only_at_tail(expr: &TypedExpr, module: &CheckedModule) -> bool {
    if let Some((b, _, _)) = match_builtin_call(expr, module)
        && matches!(
            b,
            Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
        )
    {
        return true;
    }
    if !contains_builder_push(expr, module) {
        return true;
    }
    match &expr.kind {
        TypedExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .all(|(_, e)| !contains_builder_push(e, module))
                && pushes_only_at_tail(result, module)
        }
        TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            !contains_builder_push(condition, module)
                && pushes_only_at_tail(then_branch, module)
                && pushes_only_at_tail(else_branch, module)
        }
        TypedExprKind::Match(m) => {
            !contains_builder_push(&m.value, module)
                && m.arms
                    .iter()
                    .all(|arm| pushes_only_at_tail(&arm.body, module))
        }
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropDest {
    Read,
    Keep,
    Drop,
}

fn is_known_drop_free(
    expr: &TypedExpr,
    known_pure: &BTreeSet<usize>,
    types: &TypeContext<'_>,
) -> bool {
    if !crate::check::effects::has_hidden_or_user_drop(&expr.ty, types) {
        return true;
    }
    match &expr.kind {
        TypedExprKind::Function(_) | TypedExprKind::Lambda(_) => true,
        TypedExprKind::Closure(_, captures) => captures
            .iter()
            .all(|capture| is_known_drop_free(capture, known_pure, types)),
        TypedExprKind::Record(fields) => fields
            .iter()
            .all(|(_, value)| is_known_drop_free(value, known_pure, types)),
        TypedExprKind::Tuple(items) | TypedExprKind::Array(items) | TypedExprKind::List(items) => {
            items
                .iter()
                .all(|item| is_known_drop_free(item, known_pure, types))
        }
        TypedExprKind::Construct { payload, .. } => payload
            .as_deref()
            .is_none_or(|item| is_known_drop_free(item, known_pure, types)),
        TypedExprKind::Local(id) => known_pure.contains(id),
        TypedExprKind::Cast(inner)
        | TypedExprKind::Borrow(inner, _)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::ReferenceOperand(inner) => is_known_drop_free(inner, known_pure, types),
        _ => false,
    }
}

struct DropScan<'a> {
    module: &'a CheckedModule,
    types: &'a TypeContext<'a>,
    known_pure: &'a BTreeSet<usize>,
    k_reads: &'a BTreeSet<usize>,
    tail_reads: &'a BTreeSet<usize>,
    later_between_reads: &'a BTreeMap<usize, usize>,
    k_mutated: &'a BTreeSet<usize>,
    later_between_mutated: &'a BTreeMap<usize, usize>,
    inner_bound: BTreeSet<usize>,
    copy_locals: Vec<(usize, Type, Span)>,
    unmovable: bool,
}

impl DropScan<'_> {
    fn visit(&mut self, expr: &TypedExpr, dest: DropDest, in_branch: bool) {
        use TypedExprKind as K;
        if self.unmovable {
            return;
        }
        // Check leaf/dropped value hazards at `DropDest::Drop`.
        if dest == DropDest::Drop
            && crate::check::effects::has_hidden_or_user_drop(&expr.ty, self.types)
            && !is_known_drop_free(expr, self.known_pure, self.types)
        {
            match &expr.kind {
                K::Block { bindings, result } => {
                    for (local, init) in bindings {
                        self.visit(init, DropDest::Drop, in_branch);
                        self.inner_bound.insert(local.id);
                    }
                    self.visit(result, DropDest::Drop, in_branch);
                    return;
                }
                K::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    self.visit(condition, DropDest::Read, in_branch);
                    self.visit(then_branch, DropDest::Drop, true);
                    self.visit(else_branch, DropDest::Drop, true);
                    return;
                }
                K::Match(m) => {
                    self.visit(&m.value, DropDest::Drop, in_branch);
                    for arm in &m.arms {
                        for alt in &arm.alternatives {
                            for (_, init) in &alt.bindings {
                                self.visit(init, DropDest::Drop, true);
                            }
                        }
                        if let Some(guard) = &arm.guard {
                            self.visit(guard, DropDest::Read, true);
                        }
                        self.visit(&arm.body, DropDest::Drop, true);
                    }
                    return;
                }
                K::Field(..) | K::Index(..) if expr.ty.is_copy(self.types) => {
                    // Reading a Copy field or element produces a copy, not the last owner.
                    let _ = expr.try_for_each_child(&mut |child| {
                        self.visit(child, DropDest::Read, in_branch);
                        Ok(())
                    });
                    return;
                }
                K::Local(id) if expr.ty.is_copy(self.types) => {
                    if self.k_reads.contains(id)
                        || self.later_between_reads.contains_key(id)
                        || self.tail_reads.contains(id)
                    {
                        return;
                    }
                    if !in_branch
                        && !self.inner_bound.contains(id)
                        && !self.k_mutated.contains(id)
                        && !self.later_between_mutated.contains_key(id)
                    {
                        self.copy_locals.push((*id, expr.ty.clone(), expr.span));
                    } else {
                        self.unmovable = true;
                    }
                    return;
                }
                _ => {
                    self.unmovable = true;
                    return;
                }
            }
        }
        match &expr.kind {
            K::Block { bindings, result } => {
                for (local, init) in bindings {
                    self.visit(init, DropDest::Drop, in_branch);
                    self.inner_bound.insert(local.id);
                }
                self.visit(result, dest, in_branch);
            }
            K::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.visit(condition, DropDest::Read, in_branch);
                self.visit(then_branch, dest, true);
                self.visit(else_branch, dest, true);
            }
            K::Match(m) => {
                self.visit(&m.value, DropDest::Drop, in_branch);
                for arm in &m.arms {
                    for alt in &arm.alternatives {
                        for step in &alt.steps {
                            self.visit(step.expression(), DropDest::Read, true);
                        }
                        for (_, init) in &alt.bindings {
                            self.visit(init, DropDest::Drop, true);
                        }
                    }
                    if let Some(guard) = &arm.guard {
                        self.visit(guard, DropDest::Read, true);
                    }
                    self.visit(&arm.body, dest, true);
                }
            }
            K::Call(callee, args) => {
                if let Some((builtin, types, _)) = match_builtin_call(expr, self.module)
                    && matches!(
                        builtin,
                        Builtin::VecClearMut
                            | Builtin::VecTruncateMut
                            | Builtin::VecSetUnchecked
                            | Builtin::ArrayWrite
                            | Builtin::AnchorRead
                            | Builtin::AnchorReadShared
                            | Builtin::AnchorReleaseShared
                    )
                    && (builtin == Builtin::AnchorReleaseShared
                        || types.first().is_some_and(|elem| {
                            crate::check::effects::has_hidden_or_user_drop(elem, self.types)
                        }))
                {
                    self.unmovable = true;
                    return;
                }
                self.visit(callee, DropDest::Read, in_branch);
                for arg in args {
                    let arg_dest = if matches!(arg.ty, Type::Reference(..)) {
                        DropDest::Read
                    } else {
                        DropDest::Drop
                    };
                    self.visit(arg, arg_dest, in_branch);
                }
            }
            K::Binary(BinaryOp::Pipe, left, right) => {
                let left_dest = if matches!(left.ty, Type::Reference(..)) {
                    DropDest::Read
                } else {
                    DropDest::Drop
                };
                self.visit(left, left_dest, in_branch);
                self.visit(right, DropDest::Read, in_branch);
            }
            K::Assign(place, value) => {
                if !matches!(place.kind, K::Local(_))
                    && crate::check::effects::has_hidden_or_user_drop(&place.ty, self.types)
                {
                    self.unmovable = true;
                    return;
                }
                let val_dest = if matches!(place.kind, K::Local(_)) {
                    DropDest::Keep
                } else {
                    DropDest::Drop
                };
                self.visit(place, DropDest::Read, in_branch);
                self.visit(value, val_dest, in_branch);
            }
            K::Borrow(inner, _)
            | K::BorrowOperand(inner)
            | K::ReferenceOperand(inner)
            | K::Dereference(inner)
            | K::Field(inner, _)
            | K::Length(inner)
            | K::StringLength(inner)
            | K::Cast(inner)
            | K::Unary(_, inner) => {
                self.visit(inner, DropDest::Read, in_branch);
            }
            K::Index(array, index) => {
                self.visit(array, DropDest::Read, in_branch);
                self.visit(index, DropDest::Read, in_branch);
            }
            K::Record(fields) => {
                for (_, value) in fields {
                    self.visit(value, dest, in_branch);
                }
            }
            K::Tuple(items) | K::Array(items) | K::List(items) => {
                for item in items {
                    self.visit(item, dest, in_branch);
                }
            }
            K::Construct {
                payload: Some(item),
                ..
            } => {
                self.visit(item, dest, in_branch);
            }
            K::Closure(_, captures) => {
                for capture in captures {
                    self.visit(capture, dest, in_branch);
                }
            }
            K::SelectWait(_) => {
                self.unmovable = true;
            }
            K::Local(_) | K::Lambda(_) | K::Function(_) => {}
            _ => {
                let _ = expr.try_for_each_child(&mut |child| {
                    self.visit(child, DropDest::Drop, true);
                    Ok(())
                });
            }
        }
    }
}

fn contains_heap_fits(expr: &TypedExpr, module: &CheckedModule) -> bool {
    if matches!(
        match_builtin_call(expr, module),
        Some((Builtin::WasmHeapFits, _, _))
    ) {
        return true;
    }
    let mut found = false;
    let _ = expr.try_for_each_child(&mut |child| {
        if contains_heap_fits(child, module) {
            found = true;
        }
        Ok(())
    });
    found
}

fn strip_heap_checks(expr: &mut TypedExpr, module: &CheckedModule) {
    if let Some((Builtin::WasmHeapFits, _, args)) = match_builtin_call(expr, module) {
        let mut replacement = match args {
            [cap_arg] => cap_arg.clone(),
            _ => TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: expr.span,
            },
        };
        strip_heap_checks(&mut replacement, module);
        *expr = replacement;
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        strip_heap_checks(child, module);
        Ok(())
    });
}

fn strip_builder_ops(expr: &mut TypedExpr, module: &CheckedModule) {
    if let Some((b, _, args)) = match_builtin_call(expr, module)
        && matches!(
            b,
            Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
        )
    {
        let mut replacement = match args {
            [val_arg, _ref_arg] => val_arg.clone(),
            _ => TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: expr.span,
            },
        };
        strip_builder_ops(&mut replacement, module);
        *expr = replacement;
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        strip_builder_ops(child, module);
        Ok(())
    });
}

fn arg_lends_inner_temporary(
    module: &CheckedModule,
    arg: &TypedExpr,
    types: &TypeContext<'_>,
) -> bool {
    let expr = match &arg.kind {
        TypedExprKind::BorrowOperand(inner) => inner.as_ref(),
        _ => arg,
    };
    let check = match &expr.kind {
        TypedExprKind::Borrow(inner, false) => inner.as_ref(),
        _ => expr,
    };
    super::simplify::lends_temporary(module, check, types)
}

fn unborrow_operand(mut expr: TypedExpr) -> TypedExpr {
    while let TypedExprKind::BorrowOperand(inner) = expr.kind {
        expr = *inner;
    }
    expr
}

fn peel_shared_ref(mut expr: &TypedExpr) -> &TypedExpr {
    loop {
        match &expr.kind {
            TypedExprKind::Borrow(inner, false)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ReferenceOperand(inner) => expr = inner,
            _ => return expr,
        }
    }
}

fn is_local_ref(expr: &TypedExpr, target: usize) -> bool {
    matches!(peel_shared_ref(expr).kind, TypedExprKind::Local(id) if id == target)
}

fn is_mut_local_ref(expr: &TypedExpr, target: usize) -> bool {
    match &expr.kind {
        TypedExprKind::Borrow(inner, true) => {
            matches!(inner.kind, TypedExprKind::Local(id) if id == target)
        }
        TypedExprKind::BorrowOperand(inner) => is_mut_local_ref(inner, target),
        TypedExprKind::Local(id) => *id == target,
        _ => false,
    }
}

fn is_length_of(expr: &TypedExpr, target: usize) -> bool {
    matches!(&peel_shared_ref(expr).kind, TypedExprKind::Length(inner) if is_local_ref(inner, target))
}

fn is_length_of_or_alias(expr: &TypedExpr, target: usize, len_aliases: &BTreeSet<usize>) -> bool {
    is_length_of(expr, target)
        || matches!(peel_shared_ref(expr).kind, TypedExprKind::Local(id) if len_aliases.contains(&id))
}

fn is_int_lit(expr: &TypedExpr, expected: u128) -> bool {
    matches!(peel_shared_ref(expr).kind, TypedExprKind::Int(v) if v == expected)
}

fn is_simple_atom(expr: &TypedExpr, fn_mutated: &BTreeSet<usize>) -> bool {
    match expr.kind {
        TypedExprKind::Int(_) => true,
        TypedExprKind::Local(id) => !fn_mutated.contains(&id),
        _ => false,
    }
}

fn is_trivial_local_or_shared_ref(expr: &TypedExpr, fn_mutated: &BTreeSet<usize>) -> bool {
    match &expr.kind {
        TypedExprKind::Local(id) => !fn_mutated.contains(id),
        TypedExprKind::Borrow(inner, false) => {
            matches!(inner.kind, TypedExprKind::Local(id) if !fn_mutated.contains(&id))
        }
        _ => false,
    }
}

/// Drops immutable copy/shared-borrow aliases of `t_id` (e.g. `let values = t; ...`) by
/// substituting their uses with the underlying `Local(t_id)` / `Borrow(Local(t_id), false)`.
fn inline_aliases_of(
    t_id: usize,
    after: &[(Local, TypedExpr)],
    result: &TypedExpr,
    fn_mutated: &BTreeSet<usize>,
) -> (Vec<(Local, TypedExpr)>, TypedExpr) {
    let mut subs: BTreeMap<usize, TypedExpr> = BTreeMap::new();
    let mut out: Vec<(Local, TypedExpr)> = Vec::with_capacity(after.len());
    for (local, init) in after {
        let mut expr = init.clone();
        for (&alias_id, rep) in &subs {
            substitute_local(&mut expr, alias_id, rep);
        }
        if !local.mutable
            && !fn_mutated.contains(&local.id)
            && is_trivial_local_or_shared_ref(&expr, fn_mutated)
            && is_local_ref(&expr, t_id)
        {
            subs.insert(local.id, expr);
        } else {
            out.push((local.clone(), expr));
        }
    }
    let mut out_res = result.clone();
    for (&alias_id, rep) in &subs {
        substitute_local(&mut out_res, alias_id, rep);
    }
    (out, out_res)
}

fn count_mentions(expr: &TypedExpr, target: usize) -> usize {
    let here = usize::from(matches!(expr.kind, TypedExprKind::Local(id) if id == target));
    here + expr
        .children()
        .into_iter()
        .map(|c| count_mentions(c, target))
        .sum::<usize>()
}

fn expr_mentions_local(expr: &TypedExpr, target: usize) -> bool {
    count_mentions(expr, target) > 0
}

fn mentions_only_length(expr: &TypedExpr, target: usize) -> bool {
    if let TypedExprKind::Length(inner) = &expr.kind
        && is_local_ref(inner, target)
    {
        return true;
    }
    match &expr.kind {
        TypedExprKind::Local(id) => *id != target,
        _ => expr
            .children()
            .into_iter()
            .all(|c| mentions_only_length(c, target)),
    }
}

fn inspect_indexed_uses(
    expr: &TypedExpr,
    t_id: usize,
    idx_id: usize,
    only_indexed: &mut bool,
    idx_outside_t: &mut bool,
) {
    if !*only_indexed {
        return;
    }
    if let TypedExprKind::Index(base, idx) = &expr.kind
        && is_local_ref(base, t_id)
        && is_local_ref(idx, idx_id)
    {
        return;
    }
    match &expr.kind {
        TypedExprKind::Local(id) => {
            if *id == t_id {
                *only_indexed = false;
            } else if *id == idx_id {
                *idx_outside_t = true;
            }
        }
        TypedExprKind::Assign(place, value) => {
            if expr_mentions_local(place, t_id) || expr_mentions_local(place, idx_id) {
                *only_indexed = false;
                return;
            }
            inspect_indexed_uses(value, t_id, idx_id, only_indexed, idx_outside_t);
        }
        TypedExprKind::Closure(_, caps) => {
            if caps.iter().any(|c| expr_mentions_local(c, t_id)) {
                *only_indexed = false;
                return;
            }
            if caps.iter().any(|c| expr_mentions_local(c, idx_id)) {
                *idx_outside_t = true;
            }
        }
        TypedExprKind::Lambda(lam) => {
            if lam.captures.iter().any(|c| c.id == t_id) || expr_mentions_local(&lam.body, t_id) {
                *only_indexed = false;
                return;
            }
            if lam.captures.iter().any(|c| c.id == idx_id) || expr_mentions_local(&lam.body, idx_id)
            {
                *idx_outside_t = true;
            }
        }
        _ => {
            for child in expr.children() {
                inspect_indexed_uses(child, t_id, idx_id, only_indexed, idx_outside_t);
            }
        }
    }
}

fn replace_indexed_access(
    expr: &mut TypedExpr,
    t_id: usize,
    idx_id: usize,
    replacement: &TypedExpr,
) {
    if let TypedExprKind::Index(base, idx) = &expr.kind
        && is_local_ref(base, t_id)
        && is_local_ref(idx, idx_id)
    {
        *expr = replacement.clone();
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        replace_indexed_access(child, t_id, idx_id, replacement);
        Ok(())
    });
}

fn replace_length_of(expr: &mut TypedExpr, t_id: usize, replacement: &TypedExpr) {
    if matches!(&expr.kind, TypedExprKind::Length(base) if is_local_ref(base, t_id)) {
        *expr = replacement.clone();
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        replace_length_of(child, t_id, replacement);
        Ok(())
    });
}

fn substitute_local(expr: &mut TypedExpr, target: usize, replacement: &TypedExpr) {
    if matches!(expr.kind, TypedExprKind::Local(id) if id == target) {
        *expr = replacement.clone();
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        substitute_local(child, target, replacement);
        Ok(())
    });
}

fn collect_locals(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    if let TypedExprKind::Local(id) = expr.kind {
        out.insert(id);
    }
    for child in expr.children() {
        collect_locals(child, out);
    }
}

fn collect_local_types(expr: &TypedExpr, out: &mut BTreeMap<usize, Type>) {
    if let TypedExprKind::Local(id) = expr.kind {
        out.entry(id).or_insert_with(|| expr.ty.clone());
    }
    for child in expr.children() {
        collect_local_types(child, out);
    }
}

fn place_root_id(mut place: &TypedExpr) -> Option<usize> {
    loop {
        match &place.kind {
            TypedExprKind::Local(id) => return Some(*id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::Dereference(inner) => place = inner,
            _ => return None,
        }
    }
}

fn collect_mutated(expr: &TypedExpr) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    fn visit(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
        match &expr.kind {
            TypedExprKind::Assign(place, val) => {
                if let Some(id) = place_root_id(place) {
                    out.insert(id);
                }
                visit(place, out);
                visit(val, out);
            }
            TypedExprKind::Borrow(inner, true) => {
                if let Some(id) = place_root_id(inner) {
                    out.insert(id);
                }
                visit(inner, out);
            }
            _ => {
                for child in expr.children() {
                    visit(child, out);
                }
            }
        }
    }
    visit(expr, &mut out);
    out
}

fn writes_through_ref_mut(expr: &TypedExpr) -> bool {
    writes_through_ref_mut_except(expr, None)
}

fn writes_through_ref_mut_except(expr: &TypedExpr, allowed_local: Option<usize>) -> bool {
    match &expr.kind {
        TypedExprKind::Borrow(inner, true) => {
            if let (Some(allowed), TypedExprKind::Local(id)) = (allowed_local, &inner.kind)
                && *id == allowed
            {
                return false;
            }
            true
        }
        TypedExprKind::Assign(place, val) => {
            !matches!(place.kind, TypedExprKind::Local(_))
                || writes_through_ref_mut_except(val, allowed_local)
        }
        _ => expr
            .children()
            .into_iter()
            .any(|c| writes_through_ref_mut_except(c, allowed_local)),
    }
}

fn collect_inner_decls(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    match &expr.kind {
        TypedExprKind::Block { bindings, result } => {
            for (l, e) in bindings {
                out.insert(l.id);
                collect_inner_decls(e, out);
            }
            collect_inner_decls(result, out);
        }
        TypedExprKind::ForRange(fr) => {
            out.insert(fr.local.id);
            collect_inner_decls(&fr.body, out);
        }
        TypedExprKind::ForEach(fe) => {
            out.insert(fe.owner.id);
            out.insert(fe.local.id);
            collect_inner_decls(&fe.body, out);
        }
        TypedExprKind::Match(m) => {
            out.insert(m.local.id);
            for arm in &m.arms {
                for alt in &arm.alternatives {
                    for (l, _) in &alt.bindings {
                        out.insert(l.id);
                    }
                }
                if let Some(g) = &arm.guard {
                    collect_inner_decls(g, out);
                }
                collect_inner_decls(&arm.body, out);
            }
        }
        _ => {
            for c in expr.children() {
                collect_inner_decls(c, out);
            }
        }
    }
}

fn assigns_outside_or_in(
    expr: &TypedExpr,
    inner: &BTreeSet<usize>,
    tail_reads: &BTreeSet<usize>,
) -> bool {
    match &expr.kind {
        TypedExprKind::Assign(place, val) => {
            let mut target = place.as_ref();
            loop {
                match &target.kind {
                    TypedExprKind::Local(id) => {
                        if !inner.contains(id) || tail_reads.contains(id) {
                            return true;
                        }
                        break;
                    }
                    TypedExprKind::Field(inner_p, _)
                    | TypedExprKind::Index(inner_p, _)
                    | TypedExprKind::Dereference(inner_p) => target = inner_p,
                    _ => break,
                }
            }
            assigns_outside_or_in(val, inner, tail_reads)
        }
        _ => expr
            .children()
            .into_iter()
            .any(|c| assigns_outside_or_in(c, inner, tail_reads)),
    }
}

fn assigns_outer_in(expr: &TypedExpr, reads: &BTreeSet<usize>, inner: &BTreeSet<usize>) -> bool {
    match &expr.kind {
        TypedExprKind::Assign(place, val) => {
            let mut target = place.as_ref();
            loop {
                match &target.kind {
                    TypedExprKind::Local(id) => {
                        if !inner.contains(id) && reads.contains(id) {
                            return true;
                        }
                        break;
                    }
                    TypedExprKind::Field(inner_p, _)
                    | TypedExprKind::Index(inner_p, _)
                    | TypedExprKind::Dereference(inner_p) => target = inner_p,
                    _ => break,
                }
            }
            assigns_outer_in(val, reads, inner)
        }
        _ => expr
            .children()
            .into_iter()
            .any(|c| assigns_outer_in(c, reads, inner)),
    }
}

fn borrow_may_escape_iteration(
    expr: &TypedExpr,
    elem_id: Option<usize>,
    module: &CheckedModule,
) -> bool {
    let types = module.types();
    let mut inner = BTreeSet::new();
    if let Some(id) = elem_id {
        inner.insert(id);
    }
    collect_inner_decls(expr, &mut inner);
    fn walk(
        expr: &TypedExpr,
        inner: &BTreeSet<usize>,
        elem_id: Option<usize>,
        types: &crate::check::TypeContext<'_>,
    ) -> bool {
        match &expr.kind {
            TypedExprKind::Assign(place, val) => {
                let mut root = place.as_ref();
                loop {
                    match &root.kind {
                        TypedExprKind::Local(id) => {
                            if !inner.contains(id) && place.ty.carries_loans(types) {
                                return true;
                            }
                            break;
                        }
                        TypedExprKind::Field(p, _)
                        | TypedExprKind::Index(p, _)
                        | TypedExprKind::Dereference(p) => root = p,
                        _ => break,
                    }
                }
                walk(val, inner, elem_id, types)
            }
            TypedExprKind::Closure(_, captures) => captures.iter().any(|c| {
                c.ty.carries_loans(types) || elem_id.is_some_and(|id| expr_mentions_local(c, id))
            }),
            TypedExprKind::Return(val) if val.ty.carries_loans(types) => true,
            _ => expr
                .children()
                .into_iter()
                .any(|c| walk(c, inner, elem_id, types)),
        }
    }
    walk(expr, &inner, elem_id, &types)
}

fn assigns_any(expr: &TypedExpr, reads: &BTreeSet<usize>) -> bool {
    match &expr.kind {
        TypedExprKind::Assign(place, val) => {
            let mut target = place.as_ref();
            loop {
                match &target.kind {
                    TypedExprKind::Local(id) => {
                        if reads.contains(id) {
                            return true;
                        }
                        break;
                    }
                    TypedExprKind::Field(inner, _)
                    | TypedExprKind::Index(inner, _)
                    | TypedExprKind::Dereference(inner) => target = inner,
                    _ => break,
                }
            }
            assigns_any(val, reads)
        }
        _ => expr.children().into_iter().any(|c| assigns_any(c, reads)),
    }
}

fn expr_has_outer_break_or_return(expr: &TypedExpr, in_nested_loop: bool) -> bool {
    match &expr.kind {
        TypedExprKind::Return(_) => true,
        TypedExprKind::Break => !in_nested_loop,
        TypedExprKind::ForEach(fe) => {
            expr_has_outer_break_or_return(&fe.source, in_nested_loop)
                || expr_has_outer_break_or_return(&fe.body, true)
        }
        TypedExprKind::ForRange(fr) => {
            expr_has_outer_break_or_return(&fr.start, in_nested_loop)
                || expr_has_outer_break_or_return(&fr.finish, in_nested_loop)
                || expr_has_outer_break_or_return(&fr.step, in_nested_loop)
                || expr_has_outer_break_or_return(&fr.body, true)
        }
        TypedExprKind::While { condition, body } => {
            expr_has_outer_break_or_return(condition, in_nested_loop)
                || expr_has_outer_break_or_return(body, true)
        }
        TypedExprKind::Lambda(_) => false,
        _ => expr
            .children()
            .into_iter()
            .any(|c| expr_has_outer_break_or_return(c, in_nested_loop)),
    }
}

fn expr_has_outer_continue(expr: &TypedExpr, in_nested_loop: bool) -> bool {
    match &expr.kind {
        TypedExprKind::Continue => !in_nested_loop,
        TypedExprKind::ForEach(fe) => {
            expr_has_outer_continue(&fe.source, in_nested_loop)
                || expr_has_outer_continue(&fe.body, true)
        }
        TypedExprKind::ForRange(fr) => {
            expr_has_outer_continue(&fr.start, in_nested_loop)
                || expr_has_outer_continue(&fr.finish, in_nested_loop)
                || expr_has_outer_continue(&fr.step, in_nested_loop)
                || expr_has_outer_continue(&fr.body, true)
        }
        TypedExprKind::While { condition, body } => {
            expr_has_outer_continue(condition, in_nested_loop)
                || expr_has_outer_continue(body, true)
        }
        TypedExprKind::Lambda(_) => false,
        _ => expr
            .children()
            .into_iter()
            .any(|c| expr_has_outer_continue(c, in_nested_loop)),
    }
}

fn inherits_trap_span(func: &CheckedFunction) -> bool {
    func.origin.module == ModuleOrigin::Std
        || matches!(
            func.module.as_str(),
            "$builtin" | "$intrinsic" | "$to_string" | "$case"
        )
}

// GB31: if fusion is later extended inside `try` bodies, it must also check `TypedExprKind::Checked` like `llvm_ce_inline::raises`.
fn body_blocks_expansion(expr: &TypedExpr) -> bool {
    matches!(
        expr.kind,
        TypedExprKind::Return(_)
            | TypedExprKind::Try(_)
            | TypedExprKind::Reraise
            | TypedExprKind::RaisedException
            | TypedExprKind::RoutineGo(_)
            | TypedExprKind::SelectWait(_)
    ) || expr.children().into_iter().any(body_blocks_expansion)
}

fn count_nodes(expr: &TypedExpr) -> usize {
    1 + expr.children().into_iter().map(count_nodes).sum::<usize>()
}

fn int_lit(val: u128, span: Span) -> TypedExpr {
    TypedExpr {
        kind: TypedExprKind::Int(val),
        ty: Type::I64,
        span,
    }
}

/// Builtins synthesized directly by `fusion_law` (covered by `emit_typed_builtin`'s fallback).
pub(super) const SYNTHESIZED_BUILTINS: &[Builtin] = &[
    Builtin::VecWithCapacity,
    Builtin::VecTryCapacity,
    Builtin::VecCapMissing,
    Builtin::VecCapFailed,
    Builtin::VecPushWithinStd,
    Builtin::VecIntoArray,
    Builtin::VecEmpty,
    Builtin::VecPushMut,
    Builtin::VecToArray,
];

fn make_builtin_call(
    builtin: Builtin,
    types: Vec<Type>,
    params: Vec<Type>,
    result: Type,
    args: Vec<TypedExpr>,
    span: Span,
) -> TypedExpr {
    debug_assert!(
        builtin == Builtin::WasmHeapFits || SYNTHESIZED_BUILTINS.contains(&builtin),
        "fusion_law synthesized builtin {builtin:?} missing from SYNTHESIZED_BUILTINS"
    );
    let fn_ty = Type::function(params, result.clone());
    TypedExpr {
        kind: TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                    builtin,
                    types,
                })),
                ty: fn_ty,
                span,
            }),
            args,
        ),
        ty: result,
        span,
    }
}

fn make_wasm_heap_fits_call(elem_ty: Type, count: TypedExpr, span: Span) -> TypedExpr {
    make_builtin_call(
        Builtin::WasmHeapFits,
        vec![elem_ty],
        vec![Type::I64],
        Type::Unit,
        vec![count],
        span,
    )
}

fn make_vec_with_cap(elem_ty: Type, cap: TypedExpr, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    make_builtin_call(
        Builtin::VecWithCapacity,
        vec![elem_ty],
        vec![Type::I64],
        vec_ty,
        vec![cap],
        span,
    )
}

fn make_vec_try_cap(elem_ty: Type, first_elem_ty: Type, cap: TypedExpr, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    make_builtin_call(
        Builtin::VecTryCapacity,
        vec![elem_ty, first_elem_ty],
        vec![Type::I64],
        vec_ty,
        vec![cap],
        span,
    )
}

fn make_vec_cap_missing(
    elem_ty: Type,
    first_elem_ty: Type,
    vec_local: &Local,
    span: Span,
) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    let ref_ty = Type::Reference(Box::new(vec_ty.clone()), false);
    let borrow = TypedExpr {
        kind: TypedExprKind::Borrow(
            Box::new(TypedExpr {
                kind: TypedExprKind::Local(vec_local.id),
                ty: vec_ty,
                span,
            }),
            false,
        ),
        ty: ref_ty.clone(),
        span,
    };
    make_builtin_call(
        Builtin::VecCapMissing,
        vec![elem_ty, first_elem_ty],
        vec![ref_ty],
        Type::Bool,
        vec![borrow],
        span,
    )
}

fn make_vec_cap_failed(elem_ty: Type, cap: TypedExpr, span: Span) -> TypedExpr {
    make_builtin_call(
        Builtin::VecCapFailed,
        vec![elem_ty],
        vec![Type::I64],
        Type::Unit,
        vec![cap],
        span,
    )
}

/// GD14: inserts `if Vec.__cap_missing (ref out) then <push-free cloned loop>; <trailing
/// WasmHeapFits>; Vec.__cap_failed n` immediately after each surviving `Vec.__try_cap` binding so
/// traps in the producer loop fire before a deferred output allocation failure.
pub(super) fn recover_allocations(module: Cow<'_, CheckedModule>) -> Cow<'_, CheckedModule> {
    if !module
        .functions
        .iter()
        .any(|f| expr_has_try_cap(&f.body, &module))
    {
        return module;
    }
    let mut next_local = ce_inline::max_local_id_in_module(&module).saturating_add(1);
    let mut owned = module.into_owned();
    let snapshot = owned.clone();
    for func in &mut owned.functions {
        if expr_has_try_cap(&func.body, &snapshot) {
            recover_expr(&mut func.body, &[], &snapshot, &mut next_local);
        }
    }
    Cow::Owned(owned)
}

fn expr_has_try_cap(expr: &TypedExpr, module: &CheckedModule) -> bool {
    if matches!(
        match_builtin_call(expr, module),
        Some((Builtin::VecTryCapacity, _, _))
    ) {
        return true;
    }
    expr.children()
        .into_iter()
        .any(|c| expr_has_try_cap(c, module))
}

fn fresh_recovery_local(
    next_local: &mut usize,
    name: &str,
    ty: Type,
    mutable: bool,
    span: Span,
) -> Local {
    let id = *next_local;
    *next_local = next_local.saturating_add(1);
    Local {
        id,
        ty,
        name: name.to_string(),
        mutable,
        span,
        provenance: Provenance::Generated,
    }
}

fn recover_expr(
    expr: &mut TypedExpr,
    trailing_checks: &[TypedExpr],
    module: &CheckedModule,
    next_local: &mut usize,
) {
    if let TypedExprKind::Block { bindings, result } = &mut expr.kind {
        let old = std::mem::take(bindings);
        let mut out: Vec<(Local, TypedExpr)> = Vec::with_capacity(old.len() + 2);
        let mut i = 0;
        while i < old.len() {
            let (local, mut init) = old[i].clone();
            if let Some((Builtin::VecTryCapacity, types, args)) = match_builtin_call(&init, module)
                && types.len() == 2
                && args.len() == 1
            {
                let out_elem = types[0].clone();
                let first_elem = types[1].clone();
                let call_span = init.span;
                let cap_expr = args[0].clone();
                let cap_ref = if matches!(
                    cap_expr.kind,
                    TypedExprKind::Local(_) | TypedExprKind::Int(_)
                ) {
                    cap_expr
                } else {
                    let cap_span = cap_expr.span;
                    let cap_local =
                        fresh_recovery_local(next_local, "$fuse_rcap", Type::I64, false, cap_span);
                    let r = TypedExpr {
                        kind: TypedExprKind::Local(cap_local.id),
                        ty: Type::I64,
                        span: cap_span,
                    };
                    if let TypedExprKind::Call(_, call_args) = &mut init.kind {
                        call_args[0] = r.clone();
                    }
                    out.push((cap_local, cap_expr));
                    r
                };
                // Collect bindings through the last reference to `local.id`, plus any immediately
                // following `WasmHeapFits` checks inside this block.
                let mut last_use = i;
                for (j, (_, bj)) in old.iter().enumerate().skip(i + 1) {
                    if expr_mentions_local(bj, local.id) {
                        last_use = j;
                    }
                }
                let mut extra_checks: Vec<TypedExpr> = Vec::new();
                let mut k = last_use + 1;
                while k < old.len() && is_wasm_heap_fits_call(&old[k].1, module) {
                    extra_checks.push(old[k].1.clone());
                    k += 1;
                }
                let mut cloned: Vec<(Local, TypedExpr)> = old[i + 1..=last_use]
                    .iter()
                    .map(|(l, e)| {
                        let mut stripped = e.clone();
                        strip_builder_pushes_for(&mut stripped, local.id, module, next_local);
                        (l.clone(), stripped)
                    })
                    .collect();
                let mut remap = BTreeMap::new();
                for (l, e) in &mut cloned {
                    freshen_expr(e, &mut remap, next_local);
                    let new_id = *next_local;
                    *next_local = next_local.saturating_add(1);
                    remap.insert(l.id, new_id);
                    l.id = new_id;
                }
                for check in extra_checks
                    .into_iter()
                    .chain(trailing_checks.iter().cloned())
                {
                    let mut check = check;
                    freshen_expr(&mut check, &mut remap, next_local);
                    let u = fresh_recovery_local(
                        next_local,
                        "$fuse_rwf",
                        Type::Unit,
                        false,
                        check.span,
                    );
                    cloned.push((u, check));
                }
                let failed = make_vec_cap_failed(out_elem.clone(), cap_ref, call_span);
                let then_branch = TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: cloned,
                        result: Box::new(failed),
                    },
                    ty: Type::Unit,
                    span: call_span,
                };
                let cond = make_vec_cap_missing(out_elem, first_elem, &local, call_span);
                let chk_local =
                    fresh_recovery_local(next_local, "$fuse_rchk", Type::Unit, false, call_span);
                let recovery = TypedExpr {
                    kind: TypedExprKind::If {
                        condition: Box::new(cond),
                        then_branch: Box::new(then_branch),
                        else_branch: Box::new(TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: Type::Unit,
                            span: call_span,
                        }),
                    },
                    ty: Type::Unit,
                    span: call_span,
                };
                out.push((local, init));
                out.push((chk_local, recovery));
                i += 1;
                continue;
            }
            // If `init` wraps a `Vec.__try_cap` block, pass any immediately following
            // `WasmHeapFits` bindings down so they also run before `Vec.__cap_failed`.
            let mut sub_checks = Vec::new();
            if expr_has_try_cap(&init, module) {
                let mut k = i + 1;
                while k < old.len() && is_wasm_heap_fits_call(&old[k].1, module) {
                    sub_checks.push(old[k].1.clone());
                    k += 1;
                }
                if k == old.len() {
                    sub_checks.extend(trailing_checks.iter().cloned());
                }
            }
            recover_expr(&mut init, &sub_checks, module, next_local);
            out.push((local, init));
            i += 1;
        }
        *bindings = out;
        recover_expr(result, trailing_checks, module, next_local);
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        recover_expr(child, &[], module, next_local);
        Ok(())
    });
}

fn strip_builder_pushes_for(
    expr: &mut TypedExpr,
    target_id: usize,
    module: &CheckedModule,
    next_local: &mut usize,
) {
    if let Some((b, _, args)) = match_builtin_call(expr, module)
        && matches!(
            b,
            Builtin::VecPushWithinStd | Builtin::VecPushMut | Builtin::VecPushMutStd
        )
        && let [val_arg, ref_arg] = args
        && matches!(
            &ref_arg.kind,
            TypedExprKind::Borrow(inner, true)
                if matches!(inner.kind, TypedExprKind::Local(id) if id == target_id)
        )
    {
        let mut val = val_arg.clone();
        strip_builder_pushes_for(&mut val, target_id, module, next_local);
        let span = expr.span;
        if val.ty == Type::Unit {
            *expr = val;
        } else {
            let tmp = fresh_recovery_local(next_local, "$fuse_drop", val.ty.clone(), false, span);
            *expr = TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: vec![(tmp, val)],
                    result: Box::new(TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span,
                    }),
                },
                ty: Type::Unit,
                span,
            };
        }
        return;
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        strip_builder_pushes_for(child, target_id, module, next_local);
        Ok(())
    });
}

fn freshen_expr(expr: &mut TypedExpr, remap: &mut BTreeMap<usize, usize>, next_local: &mut usize) {
    let fresh = |id: &mut usize, remap: &mut BTreeMap<usize, usize>, next_local: &mut usize| {
        let new_id = *next_local;
        *next_local = next_local.saturating_add(1);
        remap.insert(*id, new_id);
        *id = new_id;
    };
    match &mut expr.kind {
        TypedExprKind::Local(id) => {
            if let Some(&mapped) = remap.get(id) {
                *id = mapped;
            }
        }
        TypedExprKind::Block { bindings, result } => {
            let mut saved = Vec::new();
            for (local, init) in bindings.iter_mut() {
                freshen_expr(init, remap, next_local);
                let prev = remap.get(&local.id).copied();
                saved.push((local.id, prev));
                fresh(&mut local.id, remap, next_local);
            }
            freshen_expr(result, remap, next_local);
            for (orig, prev) in saved.into_iter().rev() {
                match prev {
                    Some(p) => {
                        remap.insert(orig, p);
                    }
                    None => {
                        remap.remove(&orig);
                    }
                }
            }
        }
        TypedExprKind::ForRange(fr) => {
            freshen_expr(&mut fr.start, remap, next_local);
            freshen_expr(&mut fr.step, remap, next_local);
            freshen_expr(&mut fr.finish, remap, next_local);
            let orig = fr.local.id;
            let prev = remap.get(&orig).copied();
            fresh(&mut fr.local.id, remap, next_local);
            freshen_expr(&mut fr.body, remap, next_local);
            match prev {
                Some(p) => {
                    remap.insert(orig, p);
                }
                None => {
                    remap.remove(&orig);
                }
            }
        }
        TypedExprKind::ForEach(fe) => {
            freshen_expr(&mut fe.source, remap, next_local);
            let orig_owner = fe.owner.id;
            let prev_owner = remap.get(&orig_owner).copied();
            fresh(&mut fe.owner.id, remap, next_local);
            let orig_local = fe.local.id;
            let prev_local = remap.get(&orig_local).copied();
            fresh(&mut fe.local.id, remap, next_local);
            freshen_expr(&mut fe.body, remap, next_local);
            match prev_local {
                Some(p) => {
                    remap.insert(orig_local, p);
                }
                None => {
                    remap.remove(&orig_local);
                }
            }
            match prev_owner {
                Some(p) => {
                    remap.insert(orig_owner, p);
                }
                None => {
                    remap.remove(&orig_owner);
                }
            }
        }
        TypedExprKind::Match(m) => {
            freshen_expr(&mut m.value, remap, next_local);
            let orig_m = m.local.id;
            let prev_m = remap.get(&orig_m).copied();
            fresh(&mut m.local.id, remap, next_local);
            for arm in &mut m.arms {
                let mut saved = Vec::new();
                let mut arm_bound: BTreeMap<usize, usize> = BTreeMap::new();
                for alt in &mut arm.alternatives {
                    for step in &mut alt.steps {
                        match step {
                            crate::check::PatternStep::Test(e) => {
                                freshen_expr(e, remap, next_local)
                            }
                            crate::check::PatternStep::Bind(l, e) => {
                                freshen_expr(e, remap, next_local);
                                let new_id = *arm_bound.entry(l.id).or_insert_with(|| {
                                    let id = *next_local;
                                    *next_local = next_local.saturating_add(1);
                                    saved.push((l.id, remap.insert(l.id, id)));
                                    id
                                });
                                l.id = new_id;
                            }
                        }
                    }
                    for (l, e) in &mut alt.bindings {
                        freshen_expr(e, remap, next_local);
                        let new_id = *arm_bound.entry(l.id).or_insert_with(|| {
                            let id = *next_local;
                            *next_local = next_local.saturating_add(1);
                            saved.push((l.id, remap.insert(l.id, id)));
                            id
                        });
                        l.id = new_id;
                    }
                }
                arm.borrowed = arm
                    .borrowed
                    .iter()
                    .map(|id| remap.get(id).copied().unwrap_or(*id))
                    .collect();
                if let Some(g) = &mut arm.guard {
                    freshen_expr(g, remap, next_local);
                }
                freshen_expr(&mut arm.body, remap, next_local);
                for (orig, prev) in saved.into_iter().rev() {
                    match prev {
                        Some(p) => {
                            remap.insert(orig, p);
                        }
                        None => {
                            remap.remove(&orig);
                        }
                    }
                }
            }
            match prev_m {
                Some(p) => {
                    remap.insert(orig_m, p);
                }
                None => {
                    remap.remove(&orig_m);
                }
            }
        }
        _ => {
            let _ = expr.try_for_each_child_mut(&mut |child| {
                freshen_expr(child, remap, next_local);
                Ok(())
            });
        }
    }
}

fn make_vec_empty(elem_ty: Type, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    make_builtin_call(
        Builtin::VecEmpty,
        vec![elem_ty],
        vec![],
        vec_ty,
        vec![],
        span,
    )
}

fn make_vec_push_within(
    elem_ty: Type,
    value: TypedExpr,
    vec_local: &Local,
    span: Span,
) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    let ref_ty = Type::Reference(Box::new(vec_ty.clone()), true);
    let ref_arg = TypedExpr {
        kind: TypedExprKind::Borrow(
            Box::new(TypedExpr {
                kind: TypedExprKind::Local(vec_local.id),
                ty: vec_ty,
                span,
            }),
            true,
        ),
        ty: ref_ty.clone(),
        span,
    };
    make_builtin_call(
        Builtin::VecPushWithinStd,
        vec![elem_ty.clone()],
        vec![elem_ty, ref_ty],
        Type::Unit,
        vec![value, ref_arg],
        span,
    )
}

fn make_vec_push_mut(elem_ty: Type, value: TypedExpr, vec_local: &Local, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    let ref_ty = Type::Reference(Box::new(vec_ty.clone()), true);
    let ref_arg = TypedExpr {
        kind: TypedExprKind::Borrow(
            Box::new(TypedExpr {
                kind: TypedExprKind::Local(vec_local.id),
                ty: vec_ty,
                span,
            }),
            true,
        ),
        ty: ref_ty.clone(),
        span,
    };
    make_builtin_call(
        Builtin::VecPushMut,
        vec![elem_ty.clone()],
        vec![elem_ty, ref_ty],
        Type::Unit,
        vec![value, ref_arg],
        span,
    )
}

fn make_vec_into_array(elem_ty: Type, vec_local: &Local, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    let arr_ty = Type::Array(Box::new(elem_ty.clone()));
    make_builtin_call(
        Builtin::VecIntoArray,
        vec![elem_ty],
        vec![vec_ty.clone()],
        arr_ty,
        vec![TypedExpr {
            kind: TypedExprKind::Local(vec_local.id),
            ty: vec_ty,
            span,
        }],
        span,
    )
}

fn make_vec_to_array(elem_ty: Type, vec_local: &Local, span: Span) -> TypedExpr {
    let vec_ty = Type::Vec(Box::new(elem_ty.clone()));
    let arr_ty = Type::Array(Box::new(elem_ty.clone()));
    make_builtin_call(
        Builtin::VecToArray,
        vec![elem_ty],
        vec![vec_ty.clone()],
        arr_ty,
        vec![TypedExpr {
            kind: TypedExprKind::Local(vec_local.id),
            ty: vec_ty,
            span,
        }],
        span,
    )
}
