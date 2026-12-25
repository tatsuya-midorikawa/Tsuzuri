//! PM29 Phase 1: Post-typecheck, post-ownership direct `match` lowering for standard
//! `std::Maybe` and `std::Result` computation expressions.
//!
//! Running after type checking, ownership/borrowing checks, and monomorphization preserves 100%
//! of the language's CE type/capture/drop contracts (including A59 place-stage capture rules,
//! `user_drop` capture rejection, and `@no_alloc` conservative effect analysis) while lowering
//! resolved `std::Maybe` and `std::Result` `Run`/`Delay`/`Bind`/`BindReturn`/`Bind2`/`Combine`
//! continuation chains directly into flat `match` + `Construct` control flow with zero lifted
//! lambdas, zero specialization workers, zero heap closure allocations, and zero capture copies.
//! Shadowed user-defined `Maybe`/`Result` builders (`origin != ModuleOrigin::Std`) are never
//! matched.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    CheckedModule, FunctionRef, Local, ModuleOrigin, PatternAlternative, PatternStep, Type,
    TypedExpr, TypedExprKind, TypedMatch, TypedMatchArm,
};
use crate::diagnostic::Span;
use crate::syntax::{BinaryOp, Provenance};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncBuilder {
    Maybe,
    Result,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncOp {
    Run,
    Delay,
    Bind,
    BindReturn,
    Bind2,
    Combine,
    Return,
    ReturnFrom,
    Zero,
}

fn std_sync_op(module: &CheckedModule, callee: &TypedExpr) -> Option<(SyncBuilder, SyncOp)> {
    let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
        return None;
    };
    let function = module.functions.get(id)?;
    if function.origin.module != ModuleOrigin::Std {
        return None;
    }
    let builder = match function.module.as_str() {
        "Maybe" => SyncBuilder::Maybe,
        "Result" => SyncBuilder::Result,
        _ => return None,
    };
    let base = function
        .name
        .split(".$mono.")
        .next()
        .unwrap_or(&function.name);
    let op = match base {
        "Run" => SyncOp::Run,
        "Delay" => SyncOp::Delay,
        "Bind" => SyncOp::Bind,
        "BindReturn" => SyncOp::BindReturn,
        "Bind2" => SyncOp::Bind2,
        "Combine" => SyncOp::Combine,
        "Return" => SyncOp::Return,
        "ReturnFrom" => SyncOp::ReturnFrom,
        "Zero" => SyncOp::Zero,
        _ => return None,
    };
    Some((builder, op))
}

fn module_uses_std_sync_ce(module: &CheckedModule) -> bool {
    fn walk(module: &CheckedModule, expr: &TypedExpr) -> bool {
        if let TypedExprKind::Call(callee, args) = &expr.kind
            && let Some((_, op)) = std_sync_op(module, callee)
            && matches!(
                op,
                SyncOp::Run | SyncOp::Bind | SyncOp::BindReturn | SyncOp::Bind2 | SyncOp::Combine
            )
            && !args.is_empty()
        {
            return true;
        }
        expr.children().into_iter().any(|child| walk(module, child))
    }
    module.functions.iter().any(|f| {
        !(f.origin.module == ModuleOrigin::Std && matches!(f.module.as_str(), "Maybe" | "Result"))
            && walk(module, &f.body)
    })
}

pub(super) fn inline_std_sync_ces(module: &CheckedModule) -> Cow<'_, CheckedModule> {
    if !module_uses_std_sync_ce(module) {
        return Cow::Borrowed(module);
    }
    let mut cloned = module.clone();
    let max_local = max_local_id_in_module(&cloned);
    let mut next_local = max_local.saturating_add(1);
    for func in &mut cloned.functions {
        let is_std_builder = func.origin.module == ModuleOrigin::Std
            && matches!(func.module.as_str(), "Maybe" | "Result");
        if is_std_builder {
            continue;
        }
        let body = func.body.clone();
        let mut mutated = BTreeSet::new();
        for param in &func.parameters {
            if param.mutable {
                mutated.insert(param.id);
            }
        }
        collect_mutated_locals(&body, &mut mutated);
        let mut inlined_lambdas = BTreeSet::new();
        let mut ctx = InlineCtx {
            module,
            next_local: &mut next_local,
            caller_mutated: &mut mutated,
            inlined_lambdas: &mut inlined_lambdas,
            in_ce: false,
            caught: false,
            depth: 0,
        };
        func.body = ctx.rewrite(body);
    }
    Cow::Owned(cloned)
}

struct InlineCtx<'a> {
    module: &'a CheckedModule,
    next_local: &'a mut usize,
    caller_mutated: &'a mut BTreeSet<usize>,
    inlined_lambdas: &'a mut BTreeSet<usize>,
    in_ce: bool,
    caught: bool,
    depth: usize,
}

impl<'a> InlineCtx<'a> {
    fn fresh_local_id(&mut self) -> usize {
        let id = *self.next_local;
        *self.next_local += 1;
        id
    }

    fn union_cases(
        &self,
        union_ty: &Type,
        builder: SyncBuilder,
    ) -> Option<(usize, usize, usize, Type, Option<Type>)> {
        let Type::Union(union_id, type_args) = union_ty else {
            return None;
        };
        let union = self.module.unions.get(*union_id)?;
        let (ok_name, err_name) = match builder {
            SyncBuilder::Maybe => ("Some", "None"),
            SyncBuilder::Result => ("Ok", "Error"),
        };
        let ok_case = union.cases.iter().position(|(name, _)| name == ok_name)?;
        let err_case = union.cases.iter().position(|(name, _)| name == err_name)?;
        let ok_ty = type_args.first()?.clone();
        let err_ty = match builder {
            SyncBuilder::Maybe => None,
            SyncBuilder::Result => Some(type_args.get(1)?.clone()),
        };
        Some((*union_id, ok_case, err_case, ok_ty, err_ty))
    }

    fn peel_delay(&self, builder: SyncBuilder, expr: TypedExpr) -> TypedExpr {
        if let TypedExprKind::Call(callee, mut args) = expr.kind {
            if std_sync_op(self.module, &callee) == Some((builder, SyncOp::Delay))
                && args.len() == 1
            {
                return args.pop().unwrap();
            }
            return TypedExpr {
                kind: TypedExprKind::Call(callee, args),
                ..expr
            };
        }
        expr
    }

    /// Extracts an inlineable continuation closure for std `Maybe`/`Result` CEs.
    /// Per GB45 (D-75), inlining these continuations into caller control flow (so captured `Arc`
    /// owner counts do not increase, drops run at consumption/exit, and `return!` stays in tail
    /// position) is part of the language contract; only `self.caught && raises` (GB31) keeps the
    /// closure boundary so `@checked` exceptions stay isolated.
    fn extract_inlineable_closure(
        &self,
        expr: &TypedExpr,
        arity: usize,
    ) -> Option<(usize, Vec<TypedExpr>)> {
        let (lambda_id, captures) = match &expr.kind {
            TypedExprKind::Closure(id, captures) => (*id, captures.clone()),
            TypedExprKind::Function(FunctionRef::User(id)) => (*id, Vec::new()),
            _ => return None,
        };
        if self.inlined_lambdas.contains(&lambda_id) {
            return None;
        }
        let lambda = self.module.functions.get(lambda_id)?;
        if lambda.module != "$lambda"
            || lambda.capture_count != captures.len()
            || lambda.parameters.len() != captures.len() + arity
            || expr_contains_return(&lambda.body)
            || expr_mentions_function(&lambda.body, lambda_id)
            || (self.caught && raises(&lambda.body))
        {
            return None;
        }
        // Only inline when every capture expression is a pure local read or shared borrow of a local.
        if !captures.iter().all(|c| match &c.kind {
            TypedExprKind::Local(_) => true,
            TypedExprKind::Borrow(inner, false) | TypedExprKind::ReferenceOperand(inner) => {
                matches!(inner.kind, TypedExprKind::Local(_))
            }
            _ => false,
        }) {
            return None;
        }
        Some((lambda_id, captures))
    }

    fn stage_closure_captures(
        &mut self,
        lambda_id: usize,
        captures: Vec<TypedExpr>,
    ) -> (Vec<(Local, TypedExpr)>, BTreeMap<usize, usize>) {
        let lambda = &self.module.functions[lambda_id];
        let types = self.module.types();
        let mut remap = BTreeMap::new();
        let mut pre_bindings = Vec::new();
        let capture_count = captures.len();
        for (param, cap_expr) in lambda.parameters[..capture_count].iter().zip(captures) {
            // Only alias non-drop immutable captures directly to the caller's local; owned
            // `needs_drop` captures must be staged in a block scoped to the CE operation so they
            // drop immediately when the CE call returns (including skipped-continuation paths).
            if !param.mutable
                && !param.ty.needs_drop(&types)
                && let TypedExprKind::Local(outer_id) = cap_expr.kind
                && !self.caller_mutated.contains(&outer_id)
            {
                remap.insert(param.id, outer_id);
            } else {
                let fresh = self.fresh_local_id();
                if param.mutable {
                    self.caller_mutated.insert(fresh);
                }
                remap.insert(param.id, fresh);
                pre_bindings.push((
                    Local {
                        id: fresh,
                        ty: param.ty.clone(),
                        name: param.name.clone(),
                        mutable: param.mutable,
                        span: param.span,
                        provenance: Provenance::Generated,
                    },
                    cap_expr,
                ));
            }
        }
        (pre_bindings, remap)
    }

    fn inline_closure_with_remap(
        &mut self,
        lambda_id: usize,
        capture_count: usize,
        mut pre_bindings: Vec<(Local, TypedExpr)>,
        mut remap: BTreeMap<usize, usize>,
        arg_exprs: Vec<TypedExpr>,
        call_span: Span,
    ) -> TypedExpr {
        self.inlined_lambdas.insert(lambda_id);
        let lambda = &self.module.functions[lambda_id];
        for (param, arg_expr) in lambda.parameters[capture_count..].iter().zip(arg_exprs) {
            if !param.mutable
                && let TypedExprKind::Local(arg_id) = arg_expr.kind
            {
                remap.insert(param.id, arg_id);
            } else {
                let fresh = self.fresh_local_id();
                if param.mutable {
                    self.caller_mutated.insert(fresh);
                }
                remap.insert(param.id, fresh);
                pre_bindings.push((
                    Local {
                        id: fresh,
                        ty: param.ty.clone(),
                        name: param.name.clone(),
                        mutable: param.mutable,
                        span: param.span,
                        provenance: Provenance::Generated,
                    },
                    arg_expr,
                ));
            }
        }
        let mut body = lambda.body.clone();
        self.remap_expr(&mut body, &mut remap);
        let prev_in_ce = std::mem::replace(&mut self.in_ce, true);
        self.depth += 1;
        let rewritten_body = self.rewrite(body);
        self.depth -= 1;
        self.in_ce = prev_in_ce;
        if pre_bindings.is_empty() {
            rewritten_body
        } else {
            let result_ty = rewritten_body.ty.clone();
            TypedExpr {
                kind: TypedExprKind::Block {
                    bindings: pre_bindings,
                    result: Box::new(rewritten_body),
                },
                ty: result_ty,
                span: call_span,
            }
        }
    }

    fn inline_closure(
        &mut self,
        lambda_id: usize,
        captures: Vec<TypedExpr>,
        arg_exprs: Vec<TypedExpr>,
        call_span: Span,
    ) -> TypedExpr {
        let capture_count = captures.len();
        let (pre_bindings, remap) = self.stage_closure_captures(lambda_id, captures);
        self.inline_closure_with_remap(
            lambda_id,
            capture_count,
            pre_bindings,
            remap,
            arg_exprs,
            call_span,
        )
    }

    fn wrap_staged_bindings(
        mut bindings: Vec<(Local, TypedExpr)>,
        body: TypedExpr,
        span: Span,
    ) -> TypedExpr {
        if bindings.is_empty() {
            body
        } else {
            let ty = body.ty.clone();
            // Ensure bindings order is preserved (src evaluated before continuation captures).
            bindings.shrink_to_fit();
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

    fn build_bind_match(
        &mut self,
        builder: SyncBuilder,
        src: TypedExpr,
        result_ty: Type,
        ok_param_span: Span,
        call_span: Span,
        make_ok_body: impl FnOnce(&mut Self, Local) -> TypedExpr,
    ) -> Option<TypedExpr> {
        let (src_union_id, src_ok_case, src_err_case, src_ok_ty, src_err_ty) =
            self.union_cases(&src.ty, builder)?;
        let (res_union_id, _, res_err_case, _, res_err_ty) =
            self.union_cases(&result_ty, builder)?;
        let _ = src_union_id;
        let scrutinee_id = self.fresh_local_id();
        let scrutinee_local = Local {
            id: scrutinee_id,
            ty: src.ty.clone(),
            name: "$ce_match".into(),
            mutable: false,
            span: call_span,
            provenance: Provenance::Generated,
        };
        let scrutinee_ref = TypedExpr {
            kind: TypedExprKind::Local(scrutinee_id),
            ty: src.ty.clone(),
            span: call_span,
        };
        let tag_ty = Type::Integer(32, true);
        let make_tag_test = |case_id: usize| TypedExpr {
            kind: TypedExprKind::Binary(
                BinaryOp::Equal,
                Box::new(TypedExpr {
                    kind: TypedExprKind::UnionTag(Box::new(scrutinee_ref.clone())),
                    ty: tag_ty.clone(),
                    span: call_span,
                }),
                Box::new(TypedExpr {
                    kind: TypedExprKind::Int(case_id as u128),
                    ty: tag_ty.clone(),
                    span: call_span,
                }),
            ),
            ty: Type::Bool,
            span: call_span,
        };

        let ok_local_id = self.fresh_local_id();
        let ok_local = Local {
            id: ok_local_id,
            ty: src_ok_ty.clone(),
            name: "$ce_ok".into(),
            mutable: false,
            span: ok_param_span,
            provenance: Provenance::Generated,
        };
        let ok_payload = TypedExpr {
            kind: TypedExprKind::UnionPayload {
                value: Box::new(scrutinee_ref.clone()),
                case_id: src_ok_case,
            },
            ty: src_ok_ty,
            span: ok_param_span,
        };
        let ok_body = make_ok_body(self, ok_local.clone());
        let ok_arm = TypedMatchArm {
            alternatives: vec![PatternAlternative {
                steps: vec![PatternStep::Test(make_tag_test(src_ok_case))],
                bindings: vec![(ok_local, ok_payload)],
            }],
            guard: None,
            body: ok_body,
            borrowed: BTreeSet::new(),
        };

        let err_arm = match builder {
            SyncBuilder::Maybe => TypedMatchArm {
                alternatives: vec![PatternAlternative {
                    steps: vec![PatternStep::Test(make_tag_test(src_err_case))],
                    bindings: Vec::new(),
                }],
                guard: None,
                body: TypedExpr {
                    kind: TypedExprKind::Construct {
                        union_id: res_union_id,
                        case_id: res_err_case,
                        payload: None,
                    },
                    ty: result_ty.clone(),
                    span: call_span,
                },
                borrowed: BTreeSet::new(),
            },
            SyncBuilder::Result => {
                let err_ty = src_err_ty.or(res_err_ty)?;
                let err_local_id = self.fresh_local_id();
                let err_local = Local {
                    id: err_local_id,
                    ty: err_ty.clone(),
                    name: "$ce_err".into(),
                    mutable: false,
                    span: call_span,
                    provenance: Provenance::Generated,
                };
                let err_payload = TypedExpr {
                    kind: TypedExprKind::UnionPayload {
                        value: Box::new(scrutinee_ref.clone()),
                        case_id: src_err_case,
                    },
                    ty: err_ty.clone(),
                    span: call_span,
                };
                TypedMatchArm {
                    alternatives: vec![PatternAlternative {
                        steps: vec![PatternStep::Test(make_tag_test(src_err_case))],
                        bindings: vec![(err_local, err_payload)],
                    }],
                    guard: None,
                    body: TypedExpr {
                        kind: TypedExprKind::Construct {
                            union_id: res_union_id,
                            case_id: res_err_case,
                            payload: Some(Box::new(TypedExpr {
                                kind: TypedExprKind::Local(err_local_id),
                                ty: err_ty,
                                span: call_span,
                            })),
                        },
                        ty: result_ty.clone(),
                        span: call_span,
                    },
                    borrowed: BTreeSet::new(),
                }
            }
        };

        Some(TypedExpr {
            kind: TypedExprKind::Match(Box::new(TypedMatch {
                local: scrutinee_local,
                value: Box::new(src),
                arms: vec![ok_arm, err_arm],
            })),
            ty: result_ty,
            span: call_span,
        })
    }

    fn rewrite(&mut self, expr: TypedExpr) -> TypedExpr {
        if self.depth > 64 {
            return expr;
        }
        let span = expr.span;
        let ty = expr.ty.clone();
        if let TypedExprKind::Call(callee, args) = expr.kind {
            if let Some((builder, op)) = std_sync_op(self.module, &callee) {
                match op {
                    SyncOp::Run if args.len() == 1 => {
                        let inner = self.peel_delay(builder, args[0].clone());
                        if let Some((lambda_id, captures)) =
                            self.extract_inlineable_closure(&inner, 1)
                        {
                            let unit = TypedExpr {
                                kind: TypedExprKind::Unit,
                                ty: Type::Unit,
                                span,
                            };
                            return self.inline_closure(lambda_id, captures, vec![unit], span);
                        }
                    }
                    SyncOp::Return if self.in_ce && args.len() == 1 => {
                        if let Some((union_id, ok_case, _, _, _)) = self.union_cases(&ty, builder) {
                            let val = self.rewrite(args[0].clone());
                            return TypedExpr {
                                kind: TypedExprKind::Construct {
                                    union_id,
                                    case_id: ok_case,
                                    payload: Some(Box::new(val)),
                                },
                                ty,
                                span,
                            };
                        }
                    }
                    SyncOp::ReturnFrom if self.in_ce && args.len() == 1 => {
                        return self.rewrite(args[0].clone());
                    }
                    SyncOp::Zero if self.in_ce && args.is_empty() => {
                        if let Some((union_id, ok_case, _, _, _)) = self.union_cases(&ty, builder) {
                            return TypedExpr {
                                kind: TypedExprKind::Construct {
                                    union_id,
                                    case_id: ok_case,
                                    payload: Some(Box::new(TypedExpr {
                                        kind: TypedExprKind::Unit,
                                        ty: Type::Unit,
                                        span,
                                    })),
                                },
                                ty,
                                span,
                            };
                        }
                    }
                    SyncOp::Bind if args.len() == 2 => {
                        if let Some((lambda_id, captures)) =
                            self.extract_inlineable_closure(&args[1], 1)
                        {
                            let capture_count = captures.len();
                            let ok_param_span =
                                self.module.functions[lambda_id].parameters[capture_count].span;
                            let src = self.rewrite(args[0].clone());
                            let (cap_bindings, cap_remap) =
                                self.stage_closure_captures(lambda_id, captures);
                            if cap_bindings.is_empty() {
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    src,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, ok_local| {
                                        let arg = TypedExpr {
                                            kind: TypedExprKind::Local(ok_local.id),
                                            ty: ok_local.ty,
                                            span: ok_local.span,
                                        };
                                        ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![arg],
                                            span,
                                        )
                                    },
                                ) {
                                    return matched;
                                }
                            } else {
                                let src_ty = src.ty.clone();
                                let src_id = self.fresh_local_id();
                                let src_local = Local {
                                    id: src_id,
                                    ty: src_ty.clone(),
                                    name: "$ce_src".into(),
                                    mutable: false,
                                    span,
                                    provenance: Provenance::Generated,
                                };
                                let src_ref = TypedExpr {
                                    kind: TypedExprKind::Local(src_id),
                                    ty: src_ty,
                                    span,
                                };
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    src_ref,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, ok_local| {
                                        let arg = TypedExpr {
                                            kind: TypedExprKind::Local(ok_local.id),
                                            ty: ok_local.ty,
                                            span: ok_local.span,
                                        };
                                        ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![arg],
                                            span,
                                        )
                                    },
                                ) {
                                    let mut outer = Vec::with_capacity(1 + cap_bindings.len());
                                    outer.push((src_local, src));
                                    outer.extend(cap_bindings);
                                    return Self::wrap_staged_bindings(outer, matched, span);
                                }
                            }
                        }
                    }
                    SyncOp::BindReturn if args.len() == 2 => {
                        if let Some((lambda_id, captures)) =
                            self.extract_inlineable_closure(&args[1], 1)
                            && let Some((res_union_id, res_ok_case, _, _, _)) =
                                self.union_cases(&ty, builder)
                        {
                            let capture_count = captures.len();
                            let ok_param_span =
                                self.module.functions[lambda_id].parameters[capture_count].span;
                            let src = self.rewrite(args[0].clone());
                            let (cap_bindings, cap_remap) =
                                self.stage_closure_captures(lambda_id, captures);
                            if cap_bindings.is_empty() {
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    src,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, ok_local| {
                                        let arg = TypedExpr {
                                            kind: TypedExprKind::Local(ok_local.id),
                                            ty: ok_local.ty,
                                            span: ok_local.span,
                                        };
                                        let inner = ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![arg],
                                            span,
                                        );
                                        TypedExpr {
                                            kind: TypedExprKind::Construct {
                                                union_id: res_union_id,
                                                case_id: res_ok_case,
                                                payload: Some(Box::new(inner)),
                                            },
                                            ty: ty.clone(),
                                            span,
                                        }
                                    },
                                ) {
                                    return matched;
                                }
                            } else {
                                let src_ty = src.ty.clone();
                                let src_id = self.fresh_local_id();
                                let src_local = Local {
                                    id: src_id,
                                    ty: src_ty.clone(),
                                    name: "$ce_src".into(),
                                    mutable: false,
                                    span,
                                    provenance: Provenance::Generated,
                                };
                                let src_ref = TypedExpr {
                                    kind: TypedExprKind::Local(src_id),
                                    ty: src_ty,
                                    span,
                                };
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    src_ref,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, ok_local| {
                                        let arg = TypedExpr {
                                            kind: TypedExprKind::Local(ok_local.id),
                                            ty: ok_local.ty,
                                            span: ok_local.span,
                                        };
                                        let inner = ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![arg],
                                            span,
                                        );
                                        TypedExpr {
                                            kind: TypedExprKind::Construct {
                                                union_id: res_union_id,
                                                case_id: res_ok_case,
                                                payload: Some(Box::new(inner)),
                                            },
                                            ty: ty.clone(),
                                            span,
                                        }
                                    },
                                ) {
                                    let mut outer = Vec::with_capacity(1 + cap_bindings.len());
                                    outer.push((src_local, src));
                                    outer.extend(cap_bindings);
                                    return Self::wrap_staged_bindings(outer, matched, span);
                                }
                            }
                        }
                    }
                    SyncOp::Bind2 if args.len() == 3 => {
                        if let Some((lambda_id, captures)) =
                            self.extract_inlineable_closure(&args[2], 2)
                            && let Some((res_union_id, res_ok_case, _, _, _)) =
                                self.union_cases(&ty, builder)
                        {
                            let capture_count = captures.len();
                            let p0_span =
                                self.module.functions[lambda_id].parameters[capture_count].span;
                            let p1_span =
                                self.module.functions[lambda_id].parameters[capture_count + 1].span;
                            let left = self.rewrite(args[0].clone());
                            let right = self.rewrite(args[1].clone());
                            let (cap_bindings, cap_remap) =
                                self.stage_closure_captures(lambda_id, captures);
                            let right_ty = right.ty.clone();
                            let right_id = self.fresh_local_id();
                            let right_local = Local {
                                id: right_id,
                                ty: right_ty.clone(),
                                name: "$ce_rhs".into(),
                                mutable: false,
                                span,
                                provenance: Provenance::Generated,
                            };
                            let right_ref = TypedExpr {
                                kind: TypedExprKind::Local(right_id),
                                ty: right_ty,
                                span,
                            };
                            let left_ty = left.ty.clone();
                            let left_id = self.fresh_local_id();
                            let left_local = Local {
                                id: left_id,
                                ty: left_ty.clone(),
                                name: "$ce_lhs".into(),
                                mutable: false,
                                span,
                                provenance: Provenance::Generated,
                            };
                            let left_ref = TypedExpr {
                                kind: TypedExprKind::Local(left_id),
                                ty: left_ty,
                                span,
                            };
                            let right_drop_ref = right_ref.clone();
                            let inner_res = self.build_bind_match(
                                builder,
                                left_ref,
                                ty.clone(),
                                p0_span,
                                span,
                                |ctx, lhs_ok| {
                                    let lhs_arg = TypedExpr {
                                        kind: TypedExprKind::Local(lhs_ok.id),
                                        ty: lhs_ok.ty,
                                        span: lhs_ok.span,
                                    };
                                    ctx.build_bind_match(
                                        builder,
                                        right_ref,
                                        ty.clone(),
                                        p1_span,
                                        span,
                                        |ctx2, rhs_ok| {
                                            let rhs_arg = TypedExpr {
                                                kind: TypedExprKind::Local(rhs_ok.id),
                                                ty: rhs_ok.ty,
                                                span: rhs_ok.span,
                                            };
                                            let body = ctx2.inline_closure_with_remap(
                                                lambda_id,
                                                capture_count,
                                                Vec::new(),
                                                cap_remap,
                                                vec![lhs_arg, rhs_arg],
                                                span,
                                            );
                                            TypedExpr {
                                                kind: TypedExprKind::Construct {
                                                    union_id: res_union_id,
                                                    case_id: res_ok_case,
                                                    payload: Some(Box::new(body)),
                                                },
                                                ty: ty.clone(),
                                                span,
                                            }
                                        },
                                    )
                                    .unwrap()
                                },
                            );
                            if let Some(mut matched) = inner_res {
                                // On a left-hand short circuit, drop `right_local` inside the
                                // error arm before the enclosing block exits and drops
                                // `cap_bindings`, matching `MergeSources`'s source-before-capture
                                // drop order.
                                if !cap_bindings.is_empty()
                                    && let TypedExprKind::Match(ref mut m) = matched.kind
                                    && let Some(err_arm) = m.arms.get_mut(1)
                                {
                                    let drop_id = self.fresh_local_id();
                                    let drop_local = Local {
                                        id: drop_id,
                                        ty: right_drop_ref.ty.clone(),
                                        name: "$ce_drop_rhs".into(),
                                        mutable: false,
                                        span,
                                        provenance: Provenance::Generated,
                                    };
                                    let orig_body = std::mem::replace(
                                        &mut err_arm.body,
                                        TypedExpr {
                                            kind: TypedExprKind::Unit,
                                            ty: Type::Unit,
                                            span,
                                        },
                                    );
                                    let err_ty = orig_body.ty.clone();
                                    err_arm.body = TypedExpr {
                                        kind: TypedExprKind::Block {
                                            bindings: vec![(drop_local, right_drop_ref)],
                                            result: Box::new(orig_body),
                                        },
                                        ty: err_ty,
                                        span,
                                    };
                                }
                                let mut outer = Vec::with_capacity(2 + cap_bindings.len());
                                outer.push((left_local, left));
                                outer.push((right_local, right));
                                outer.extend(cap_bindings);
                                return Self::wrap_staged_bindings(outer, matched, span);
                            }
                        }
                    }
                    SyncOp::Combine if args.len() == 2 => {
                        let rest = self.peel_delay(builder, args[1].clone());
                        if let Some((lambda_id, captures)) =
                            self.extract_inlineable_closure(&rest, 1)
                        {
                            let capture_count = captures.len();
                            let ok_param_span =
                                self.module.functions[lambda_id].parameters[capture_count].span;
                            let first = self.rewrite(args[0].clone());
                            let (cap_bindings, cap_remap) =
                                self.stage_closure_captures(lambda_id, captures);
                            if cap_bindings.is_empty() {
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    first,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, _| {
                                        let unit = TypedExpr {
                                            kind: TypedExprKind::Unit,
                                            ty: Type::Unit,
                                            span,
                                        };
                                        ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![unit],
                                            span,
                                        )
                                    },
                                ) {
                                    return matched;
                                }
                            } else {
                                let first_ty = first.ty.clone();
                                let first_id = self.fresh_local_id();
                                let first_local = Local {
                                    id: first_id,
                                    ty: first_ty.clone(),
                                    name: "$ce_first".into(),
                                    mutable: false,
                                    span,
                                    provenance: Provenance::Generated,
                                };
                                let first_ref = TypedExpr {
                                    kind: TypedExprKind::Local(first_id),
                                    ty: first_ty,
                                    span,
                                };
                                if let Some(matched) = self.build_bind_match(
                                    builder,
                                    first_ref,
                                    ty.clone(),
                                    ok_param_span,
                                    span,
                                    |ctx, _| {
                                        let unit = TypedExpr {
                                            kind: TypedExprKind::Unit,
                                            ty: Type::Unit,
                                            span,
                                        };
                                        ctx.inline_closure_with_remap(
                                            lambda_id,
                                            capture_count,
                                            Vec::new(),
                                            cap_remap,
                                            vec![unit],
                                            span,
                                        )
                                    },
                                ) {
                                    let mut outer = Vec::with_capacity(1 + cap_bindings.len());
                                    outer.push((first_local, first));
                                    outer.extend(cap_bindings);
                                    return Self::wrap_staged_bindings(outer, matched, span);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let callee = Box::new(self.rewrite(*callee));
            let args = args.into_iter().map(|a| self.rewrite(a)).collect();
            return TypedExpr {
                kind: TypedExprKind::Call(callee, args),
                ty,
                span,
            };
        }
        if let TypedExprKind::Try(mut handled) = expr.kind {
            let outer = self.caught;
            self.caught = true;
            handled.body = self.rewrite(handled.body);
            self.caught = if handled.finally.is_some() {
                true
            } else {
                outer
            };
            handled.handler = self.rewrite(handled.handler);
            if let Some(finally) = handled.finally.take() {
                self.caught = outer;
                handled.finally = Some(self.rewrite(finally));
            }
            self.caught = outer;
            return TypedExpr {
                kind: TypedExprKind::Try(handled),
                ty,
                span,
            };
        }
        let mut expr = TypedExpr {
            kind: expr.kind,
            ty,
            span,
        };
        let _ = expr.try_for_each_child_mut(&mut |child| {
            let placeholder = TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span: child.span,
            };
            let taken = std::mem::replace(child, placeholder);
            *child = self.rewrite(taken);
            Ok(())
        });
        expr
    }

    fn remap_expr(&mut self, expr: &mut TypedExpr, map: &mut BTreeMap<usize, usize>) {
        remap_expr(expr, map, self.next_local, self.caller_mutated);
    }
}

pub(super) fn remap_expr(
    expr: &mut TypedExpr,
    map: &mut BTreeMap<usize, usize>,
    next_local: &mut usize,
    mutated: &mut BTreeSet<usize>,
) {
    let mut fresh_local = || {
        let id = *next_local;
        *next_local += 1;
        id
    };
    remap_expr_inner(expr, map, &mut fresh_local, mutated);
}

fn remap_expr_inner(
    expr: &mut TypedExpr,
    map: &mut BTreeMap<usize, usize>,
    fresh_local: &mut impl FnMut() -> usize,
    mutated: &mut BTreeSet<usize>,
) {
    match &mut expr.kind {
        TypedExprKind::Local(id) => {
            if let Some(&mapped) = map.get(id) {
                *id = mapped;
            }
        }
        TypedExprKind::Block { bindings, result } => {
            for (local, init) in bindings {
                remap_expr_inner(init, map, fresh_local, mutated);
                let fresh = fresh_local();
                if local.mutable {
                    mutated.insert(fresh);
                }
                map.insert(local.id, fresh);
                local.id = fresh;
            }
            remap_expr_inner(result, map, fresh_local, mutated);
        }
        TypedExprKind::ForRange(fr) => {
            remap_expr_inner(&mut fr.start, map, fresh_local, mutated);
            remap_expr_inner(&mut fr.step, map, fresh_local, mutated);
            remap_expr_inner(&mut fr.finish, map, fresh_local, mutated);
            let fresh = fresh_local();
            map.insert(fr.local.id, fresh);
            fr.local.id = fresh;
            remap_expr_inner(&mut fr.body, map, fresh_local, mutated);
        }
        TypedExprKind::ForEach(fe) => {
            remap_expr_inner(&mut fe.source, map, fresh_local, mutated);
            let fresh_owner = fresh_local();
            map.insert(fe.owner.id, fresh_owner);
            fe.owner.id = fresh_owner;
            let fresh = fresh_local();
            map.insert(fe.local.id, fresh);
            fe.local.id = fresh;
            remap_expr_inner(&mut fe.body, map, fresh_local, mutated);
        }
        TypedExprKind::Match(m) => {
            remap_expr_inner(&mut m.value, map, fresh_local, mutated);
            let fresh = fresh_local();
            map.insert(m.local.id, fresh);
            m.local.id = fresh;
            let base_map = map.clone();
            for arm in &mut m.arms {
                let mut arm_bindings = BTreeMap::new();
                for alt in &mut arm.alternatives {
                    let mut alt_map = base_map.clone();
                    for step in &mut alt.steps {
                        match step {
                            PatternStep::Test(e) => {
                                remap_expr_inner(e, &mut alt_map, fresh_local, mutated)
                            }
                            PatternStep::Bind(l, e) => {
                                remap_expr_inner(e, &mut alt_map, fresh_local, mutated);
                                let f = fresh_local();
                                alt_map.insert(l.id, f);
                                l.id = f;
                            }
                        }
                    }
                    for (binding, proj) in &mut alt.bindings {
                        remap_expr_inner(proj, &mut alt_map, fresh_local, mutated);
                        let f = *arm_bindings
                            .entry(binding.id)
                            .or_insert_with(&mut *fresh_local);
                        if binding.mutable {
                            mutated.insert(f);
                        }
                        binding.id = f;
                    }
                }
                let mut arm_map = base_map.clone();
                for (&old_id, &new_id) in &arm_bindings {
                    arm_map.insert(old_id, new_id);
                }
                let mut remapped_borrowed = BTreeSet::new();
                for &old_id in &arm.borrowed {
                    remapped_borrowed.insert(arm_map.get(&old_id).copied().unwrap_or(old_id));
                }
                arm.borrowed = remapped_borrowed;
                if let Some(guard) = &mut arm.guard {
                    remap_expr_inner(guard, &mut arm_map, fresh_local, mutated);
                }
                remap_expr_inner(&mut arm.body, &mut arm_map, fresh_local, mutated);
            }
        }
        _ => {
            let _ = expr.try_for_each_child_mut(&mut |child| {
                remap_expr_inner(child, map, fresh_local, mutated);
                Ok(())
            });
        }
    }
}

pub(super) fn max_local_id_in_module(module: &CheckedModule) -> usize {
    fn walk(expr: &TypedExpr, max: &mut usize) {
        match &expr.kind {
            TypedExprKind::Local(id) => *max = (*max).max(*id),
            TypedExprKind::Block { bindings, result } => {
                for (l, e) in bindings {
                    *max = (*max).max(l.id);
                    walk(e, max);
                }
                walk(result, max);
            }
            TypedExprKind::ForRange(fr) => {
                *max = (*max).max(fr.local.id);
                walk(&fr.start, max);
                walk(&fr.step, max);
                walk(&fr.finish, max);
                walk(&fr.body, max);
            }
            TypedExprKind::ForEach(fe) => {
                *max = (*max).max(fe.owner.id).max(fe.local.id);
                walk(&fe.source, max);
                walk(&fe.body, max);
            }
            TypedExprKind::Match(m) => {
                *max = (*max).max(m.local.id);
                walk(&m.value, max);
                for arm in &m.arms {
                    for alt in &arm.alternatives {
                        for step in &alt.steps {
                            if let PatternStep::Bind(l, e) = step {
                                *max = (*max).max(l.id);
                                walk(e, max);
                            } else {
                                walk(step.expression(), max);
                            }
                        }
                        for (b, e) in &alt.bindings {
                            *max = (*max).max(b.id);
                            walk(e, max);
                        }
                    }
                    if let Some(g) = &arm.guard {
                        walk(g, max);
                    }
                    walk(&arm.body, max);
                }
            }
            _ => {
                for child in expr.children() {
                    walk(child, max);
                }
            }
        }
    }
    let mut max = 0usize;
    for f in &module.functions {
        for p in &f.parameters {
            max = max.max(p.id);
        }
        walk(&f.body, &mut max);
    }
    max
}

fn collect_mutated_locals(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    fn root_local(mut e: &TypedExpr) -> Option<usize> {
        loop {
            match &e.kind {
                TypedExprKind::Local(id) => return Some(*id),
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::UnionPayload { value: inner, .. }
                | TypedExprKind::ListTail(inner, _) => e = inner,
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
        collect_mutated_locals(child, out);
    }
}

pub(super) fn expr_contains_return(expr: &TypedExpr) -> bool {
    matches!(expr.kind, TypedExprKind::Return(_))
        || expr.children().into_iter().any(expr_contains_return)
}

/// Whether `expr` contains a `@checked` operation whose exception could reach an enclosing `try`
/// if inlined across a lambda or function boundary (including inside a nested `try` whose handler
/// might rethrow).
pub(super) fn raises(expr: &TypedExpr) -> bool {
    matches!(expr.kind, TypedExprKind::Checked(_)) || expr.children().into_iter().any(raises)
}

fn expr_mentions_function(expr: &TypedExpr, target: usize) -> bool {
    matches!(
        expr.kind,
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::Closure(id, _)
            if id == target
    ) || expr
        .children()
        .into_iter()
        .any(|c| expr_mentions_function(c, target))
}
