//! Per-function self-tail-call plan shared by code generation, range analysis, and the knowledge
//! graph (PR69 D3).
//!
//! Decides once per function body, from the typed IR and signature alone, which tail-position
//! direct self-calls jump back to `%loop`, how each parameter is passed at each call, and whether
//! any other reference to the function exists inside its own body.

use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    CheckedFunction, CheckedModule, FunctionRef, Local, Type, TypeContext, TypedExpr, TypedExprKind,
};
use crate::diagnostic::Span;
use crate::syntax::BinaryOp;

/// Maximum expression nodes visited while collecting closed-function initial-value facts (PR69).
const INITIAL_NODE_BUDGET: usize = 1_000_000;

/// Address key identifying an expression node in the body of its function (same scheme as
/// `ranges::address`). Used only for membership lookup, never to order emitted IR.
pub(crate) fn address(expression: &TypedExpr) -> usize {
    std::ptr::from_ref(expression).addr()
}

/// How a single argument of a jumping self-tail call passes its corresponding parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamPass {
    /// Evaluated normally (including non-loan-carrying values and resliced views).
    Evaluated,
    /// Rule 2 (captured `let rec` parameter) or rule 3 (PR35 immutable shared borrow `ref T`,
    /// directly or through `&*` reborrows of the same type) forwarded unchanged.
    SharedBorrow,
    /// Rule 4 (PR69 Phase 4, D1): immutable function-value carrier parameter forwarded unchanged
    /// (argument evaluation skipped; kept alive in `borrowed_locals` during sibling evaluations).
    FunctionCarrier,
    /// Rule 5 (PR69 Phase 5, D8): immutable `ref mut T` parameter (where `T` carries no loans)
    /// forwarded unchanged (argument evaluation skipped).
    ExclusiveBorrow,
}

/// Whether a parameter stays unchanged across all jumping self-tail calls of its function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamRole {
    Invariant,
    Carried,
}

/// Per-call summary for a tail-position saturated self-call.
#[derive(Clone, Debug)]
pub(crate) struct CallPlan {
    span: Span,
    passes: Vec<ParamPass>,
    forwarded: Vec<bool>,
    is_jump: bool,
}

impl CallPlan {
    pub(crate) fn is_jump(&self) -> bool {
        self.is_jump
    }

    pub(crate) fn pass(&self, index: usize) -> ParamPass {
        self.passes[index]
    }

    pub(crate) fn forwards(&self, index: usize) -> bool {
        self.forwarded[index]
    }

    /// Whether a worker that borrows the parameters marked in `borrowed` from its caller can emit
    /// this call as a loop jump. A borrowed parameter whose type needs drop must be forwarded
    /// unchanged so drop responsibility does not shift between round 1 and round 2 (GA30, PR69 D2).
    pub(crate) fn worker_allows(
        &self,
        function: &CheckedFunction,
        types: &TypeContext<'_>,
        borrowed: &[bool],
    ) -> bool {
        self.is_jump
            && self.forwarded.iter().zip(borrowed).enumerate().all(
                |(index, (&forwarded, &is_borrowed))| {
                    !is_borrowed
                        || forwarded
                        || !function.signature.parameters[index].needs_drop(types)
                },
            )
    }
}

/// Self-tail-call plan for a single function body.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    calls: BTreeMap<usize, CallPlan>,
    params: Vec<ParamRole>,
    jump_count: usize,
    has_non_jump_self: bool,
}

impl Plan {
    pub(crate) fn has_jumps(&self) -> bool {
        self.jump_count > 0
    }

    pub(crate) fn has_non_jump_self(&self) -> bool {
        self.has_non_jump_self
    }

    pub(crate) fn call(&self, expression: &TypedExpr) -> Option<&CallPlan> {
        self.calls.get(&address(expression))
    }

    pub(crate) fn is_jump(&self, expression: &TypedExpr) -> bool {
        self.call(expression).is_some_and(CallPlan::is_jump)
    }

    pub(crate) fn param_role(&self, index: usize) -> ParamRole {
        self.params[index]
    }

    pub(crate) fn has_jump_for(
        &self,
        function: &CheckedFunction,
        types: &TypeContext<'_>,
        borrowed: &[bool],
    ) -> bool {
        self.calls
            .values()
            .any(|call| call.worker_allows(function, types, borrowed))
    }

    pub(crate) fn is_jump_for(
        &self,
        expression: &TypedExpr,
        function: &CheckedFunction,
        types: &TypeContext<'_>,
        borrowed: &[bool],
    ) -> bool {
        self.call(expression)
            .is_some_and(|call| call.worker_allows(function, types, borrowed))
    }

    /// Whether `span` lies within a jumping self-tail call that keeps `local_id` borrowed as a
    /// forwarded `FunctionCarrier` parameter during sibling argument evaluation (PR69 D1).
    pub(crate) fn borrows_forwarded_carrier(
        &self,
        function: &CheckedFunction,
        span: Span,
        local_id: usize,
    ) -> bool {
        self.calls.values().any(|call| {
            call.is_jump
                && call.span.source == span.source
                && call.span.start <= span.start
                && span.end <= call.span.end
                && function
                    .parameters
                    .iter()
                    .enumerate()
                    .any(|(index, param)| {
                        param.id == local_id && call.passes[index] == ParamPass::FunctionCarrier
                    })
        })
    }

    /// Whether any tail position within `expression` (including `&&` / `||` right-hand sides)
    /// jumps back to `%loop` in the unspecialized plan.
    pub(crate) fn has_jump_in(&self, expression: &TypedExpr) -> bool {
        self.walk_tail_jump(expression, |call| call.is_jump)
    }

    /// Whether any tail position within `expression` (including `&&` / `||` right-hand sides)
    /// jumps back to `%loop` for a worker borrowing `borrowed`.
    pub(crate) fn has_jump_in_for(
        &self,
        expression: &TypedExpr,
        function: &CheckedFunction,
        types: &TypeContext<'_>,
        borrowed: &[bool],
    ) -> bool {
        self.walk_tail_jump(expression, |call| {
            call.worker_allows(function, types, borrowed)
        })
    }

    fn walk_tail_jump(&self, expression: &TypedExpr, pred: impl Fn(&CallPlan) -> bool) -> bool {
        let mut stack = vec![expression];
        while let Some(expr) = stack.pop() {
            if self.call(expr).is_some_and(&pred) {
                return true;
            }
            match &expr.kind {
                TypedExprKind::Block { result, .. } => stack.push(result),
                TypedExprKind::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    stack.push(then_branch);
                    stack.push(else_branch);
                }
                TypedExprKind::Match(m) => {
                    stack.extend(m.arms.iter().map(|arm| &arm.body));
                }
                TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, _, right) => {
                    stack.push(right);
                }
                _ => {}
            }
        }
        false
    }
}

/// Builds the self-tail-call plan for `function` (identified by `function_id`) in code
/// generation and range analysis. Returns `None` when the function has no jumping self-tail call.
pub(crate) fn plan(
    function_id: usize,
    function: &CheckedFunction,
    types: &TypeContext<'_>,
) -> Option<Plan> {
    let plan = build_plan(function_id, function, types, false, None);
    plan.has_jumps().then_some(plan)
}

/// Builds the self-tail-call plan for the knowledge graph, matching unspecialized
/// `GenericFunction` self-references and honoring `node_budget`.
pub(crate) fn plan_for_kg(
    function_id: usize,
    function: &CheckedFunction,
    types: &TypeContext<'_>,
    node_budget: usize,
) -> Plan {
    build_plan(function_id, function, types, true, Some(node_budget))
}

fn is_self_callee(callee: &TypedExpr, function_id: usize, allow_generic: bool) -> bool {
    match &callee.kind {
        TypedExprKind::Function(FunctionRef::User(id)) => *id == function_id,
        TypedExprKind::GenericFunction(id, _) if allow_generic => *id == function_id,
        _ => false,
    }
}

fn build_plan(
    function_id: usize,
    function: &CheckedFunction,
    types: &TypeContext<'_>,
    allow_generic: bool,
    node_budget: Option<usize>,
) -> Plan {
    let mut calls = BTreeMap::new();
    let mut params = vec![ParamRole::Invariant; function.parameters.len()];
    let mut jump_count = 0usize;
    let mut has_non_jump_self = false;
    let mut visited = 0usize;
    let mut stack = vec![(&function.body, true)];
    while let Some((expression, tail)) = stack.pop() {
        visited += 1;
        if node_budget.is_some_and(|limit| visited > limit) {
            has_non_jump_self = true;
            break;
        }
        match &expression.kind {
            TypedExprKind::Call(callee, arguments)
                if is_self_callee(callee, function_id, allow_generic) =>
            {
                let mut recorded = false;
                if tail && arguments.len() == function.parameters.len() {
                    if let Some((passes, forwarded)) =
                        classify_arguments(function, arguments, types)
                    {
                        for (role, &fwd) in params.iter_mut().zip(&forwarded) {
                            if !fwd {
                                *role = ParamRole::Carried;
                            }
                        }
                        jump_count += 1;
                        calls.insert(
                            address(expression),
                            CallPlan {
                                span: expression.span,
                                passes,
                                forwarded,
                                is_jump: true,
                            },
                        );
                        recorded = true;
                    }
                }
                if !recorded {
                    has_non_jump_self = true;
                }
                stack.extend(arguments.iter().map(|argument| (argument, false)));
                continue;
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee)
                if is_self_callee(callee, function_id, allow_generic) =>
            {
                let arguments = std::slice::from_ref(argument.as_ref());
                let mut recorded = false;
                if tail && function.parameters.len() == 1 {
                    if let Some((passes, forwarded)) =
                        classify_arguments(function, arguments, types)
                    {
                        for (role, &fwd) in params.iter_mut().zip(&forwarded) {
                            if !fwd {
                                *role = ParamRole::Carried;
                            }
                        }
                        jump_count += 1;
                        calls.insert(
                            address(expression),
                            CallPlan {
                                span: expression.span,
                                passes,
                                forwarded,
                                is_jump: true,
                            },
                        );
                        recorded = true;
                    }
                }
                if !recorded {
                    has_non_jump_self = true;
                }
                stack.push((argument, false));
                continue;
            }
            TypedExprKind::Block { bindings, result } => {
                stack.extend(bindings.iter().map(|(_, value)| (value, false)));
                stack.push((result, tail));
                continue;
            }
            TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, left, right) => {
                stack.push((left, false));
                stack.push((right, tail));
                continue;
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                stack.push((condition, false));
                stack.push((then_branch, tail));
                stack.push((else_branch, tail));
                continue;
            }
            TypedExprKind::Match(m) => {
                stack.push((&m.value, false));
                for arm in &m.arms {
                    for alternative in &arm.alternatives {
                        stack.extend(
                            alternative
                                .steps
                                .iter()
                                .map(|step| (step.expression(), false)),
                        );
                        stack.extend(alternative.bindings.iter().map(|(_, value)| (value, false)));
                    }
                    stack.extend(arm.guard.iter().map(|guard| (guard, false)));
                    stack.push((&arm.body, tail));
                }
                continue;
            }
            _ => {}
        }
        if is_self_callee(expression, function_id, allow_generic)
            || matches!(&expression.kind, TypedExprKind::Closure(id, _) if *id == function_id)
        {
            has_non_jump_self = true;
        }
        stack.extend(
            expression
                .children()
                .into_iter()
                .map(|child| (child, false)),
        );
    }
    Plan {
        calls,
        params,
        jump_count,
        has_non_jump_self,
    }
}

/// Classifies a full tail call of `function` with `arguments`, returning `Some((passes, forwarded))`
/// when reusing the function's frame as a loop cannot let any borrow point into the reused frame:
/// - rule 1: parameters that carry no loans are always safe;
/// - rule 2: borrowed captures of a lifted `let rec` (`index < function.capture_count`) forwarded
///   unchanged point outside `function`'s frame (B09);
/// - rule 3: immutable shared-reference parameters (`!parameter.mutable` and `ref T` where `T`
///   either holds no loans/unknowns or is `is_frozen`) forwarded unchanged (directly or through
///   `&*` shared reborrows of the same type) keep the caller's borrow unchanged (PR35).
pub(crate) fn classify_arguments(
    function: &CheckedFunction,
    arguments: &[TypedExpr],
    types: &TypeContext<'_>,
) -> Option<(Vec<ParamPass>, Vec<bool>)> {
    if arguments.len() != function.parameters.len() {
        return None;
    }
    let mut passes = Vec::with_capacity(arguments.len());
    let mut forwarded = Vec::with_capacity(arguments.len());
    for (index, (ty, parameter)) in function
        .signature
        .parameters
        .iter()
        .zip(&function.parameters)
        .enumerate()
    {
        let argument = &arguments[index];
        let same_local = !parameter.mutable
            && matches!(argument.kind, TypedExprKind::Local(id) if id == parameter.id);
        if !ty.carries_loans(types) {
            passes.push(ParamPass::Evaluated);
            forwarded.push(same_local);
            continue;
        }
        if index < function.capture_count {
            if matches!(argument.kind, TypedExprKind::Local(id) if id == parameter.id) {
                passes.push(ParamPass::SharedBorrow);
                forwarded.push(true);
                continue;
            }
            return None;
        }
        if forwards_shared_borrow(ty, argument, parameter, types) {
            passes.push(ParamPass::SharedBorrow);
            forwarded.push(true);
            continue;
        }
        if forwards_function_carrier(ty, argument, parameter, types) {
            passes.push(ParamPass::FunctionCarrier);
            forwarded.push(true);
            continue;
        }
        if forwards_exclusive_borrow(ty, argument, parameter, types) {
            passes.push(ParamPass::ExclusiveBorrow);
            forwarded.push(true);
            continue;
        }
        if !parameter.mutable && is_resliced_shared_view(ty, argument, function, types) {
            // Rule 6 (PR69 Phase 5, D8): evaluate the slice expression (keeping its bounds check)
            // and treat the parameter as carried so phi/TBAA never assume entry provenance.
            passes.push(ParamPass::Evaluated);
            forwarded.push(false);
            continue;
        }
        return None;
    }
    Some((passes, forwarded))
}

/// Whether `ty` is an immutable shared reference eligible for PR35 rule 3 forwarding.
fn is_rule3_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(
        ty,
        Type::Reference(target, false)
            if (!target.carries_loans(types) && !target.contains_unknown())
                || target.is_frozen(types)
    )
}

/// Whether `argument` forwards the immutable `ref mut T` parameter `parameter` unchanged, where
/// `T` carries no loans or unknowns (PR69 Phase 5, rule 5, D8).
fn forwards_exclusive_borrow(
    ty: &Type,
    argument: &TypedExpr,
    parameter: &Local,
    types: &TypeContext<'_>,
) -> bool {
    if parameter.mutable
        || argument.ty != parameter.ty
        || !matches!(
            ty,
            Type::Reference(target, true)
                if !target.carries_loans(types) && !target.contains_unknown()
        )
    {
        return false;
    }
    let mut current = argument;
    while let TypedExprKind::Borrow(inner, true) = &current.kind {
        let (TypedExprKind::Dereference(base) | TypedExprKind::ReferenceOperand(base)) =
            &inner.kind
        else {
            return false;
        };
        if base.ty != parameter.ty {
            return false;
        }
        current = base;
    }
    matches!(current.kind, TypedExprKind::Local(id) if id == parameter.id)
}

/// Whether `argument` is a resliced shared view (`ref q[a..b]`, including `..<`, `<..`, `..`)
/// rooted in an immutable rule-3 parameter `q` of `function` (PR69 Phase 5, rule 6, D8).
fn is_resliced_shared_view(
    ty: &Type,
    argument: &TypedExpr,
    function: &CheckedFunction,
    types: &TypeContext<'_>,
) -> bool {
    if argument.ty != *ty || !is_rule3_type(ty, types) {
        return false;
    }
    let mut saw_slice = false;
    let mut current = argument;
    loop {
        match &current.kind {
            TypedExprKind::Slice { value, .. } => {
                saw_slice = true;
                current = value;
            }
            TypedExprKind::Borrow(inner, false) => {
                let (TypedExprKind::Dereference(base) | TypedExprKind::ReferenceOperand(base)) =
                    &inner.kind
                else {
                    return false;
                };
                current = base;
            }
            TypedExprKind::Dereference(base) | TypedExprKind::ReferenceOperand(base) => {
                if !is_rule3_type(&base.ty, types) {
                    return false;
                }
                current = base;
            }
            TypedExprKind::Local(id) if saw_slice => {
                return function.parameters.iter().any(|param| {
                    param.id == *id && !param.mutable && is_rule3_type(&param.ty, types)
                });
            }
            _ => return false,
        }
    }
}

/// Whether `ty` is a function-value carrier whose values cannot store a borrow of the current
/// frame through calls made inside the body (PR69 Phase 4, D1).
fn is_function_carrier(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Function(parameters, _) => parameters
            .types
            .iter()
            .all(|param| !param.carries_loans(types) && !param.contains_unknown()),
        Type::Reference(target, false) => is_function_carrier(target, types),
        Type::Tuple(elements) if !types.recursive(ty) => elements
            .iter()
            .all(|elem| !elem.carries_loans(types) || is_function_carrier(elem, types)),
        Type::FixedArray(element, _) if !types.recursive(ty) => {
            !element.carries_loans(types) || is_function_carrier(element, types)
        }
        Type::Record(id, args) if !types.recursive(ty) => {
            types.record_fields_all(*id, args, |field| {
                !field.carries_loans(types) || is_function_carrier(field, types)
            })
        }
        _ => false,
    }
}

/// Whether `argument` forwards the immutable function-value carrier parameter `parameter`
/// unchanged (PR69 Phase 4, D1). For shared references to carriers, also accepts `&*` reborrows.
fn forwards_function_carrier(
    ty: &Type,
    argument: &TypedExpr,
    parameter: &Local,
    types: &TypeContext<'_>,
) -> bool {
    if parameter.mutable || argument.ty != parameter.ty || !is_function_carrier(ty, types) {
        return false;
    }
    if matches!(ty, Type::Reference(_, false)) {
        let mut current = argument;
        while let TypedExprKind::Borrow(inner, false) = &current.kind {
            let (TypedExprKind::Dereference(base) | TypedExprKind::ReferenceOperand(base)) =
                &inner.kind
            else {
                return false;
            };
            if base.ty != parameter.ty {
                return false;
            }
            current = base;
        }
        return matches!(current.kind, TypedExprKind::Local(id) if id == parameter.id);
    }
    matches!(argument.kind, TypedExprKind::Local(id) if id == parameter.id)
}

/// Whether `argument` passes the immutable parameter `parameter` of the shared-reference type
/// `ty` on unchanged, directly or through `&*` reborrows of the same type, where no borrow of
/// this frame can have come into what it refers to (PR35).
pub(crate) fn forwards_shared_borrow(
    ty: &Type,
    argument: &TypedExpr,
    parameter: &Local,
    types: &TypeContext<'_>,
) -> bool {
    if parameter.mutable || argument.ty != parameter.ty || !is_rule3_type(ty, types) {
        return false;
    }
    let mut current = argument;
    while let TypedExprKind::Borrow(inner, false) = &current.kind {
        let (TypedExprKind::Dereference(base) | TypedExprKind::ReferenceOperand(base)) =
            &inner.kind
        else {
            return false;
        };
        if base.ty != parameter.ty {
            return false;
        }
        current = base;
    }
    matches!(current.kind, TypedExprKind::Local(id) if id == parameter.id)
}

/// Finds, for each closed self-tail-recursive function in `module`, the carried signed integer
/// parameters (<= 64 bits) whose external call sites all pass either a non-negative integer
/// literal or a collection length accepted by `ranges::is_collection_length` (PR69 Phase 2, D4/D5).
pub(crate) fn initial_non_negative(module: &CheckedModule) -> BTreeMap<usize, Vec<usize>> {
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

    let mut candidates: BTreeMap<usize, BTreeMap<usize, u16>> = BTreeMap::new();
    for (id, function) in module.functions.iter().enumerate() {
        if excluded.contains(&id)
            || function.exported
            || function.is_once
            || function.origin.test.is_some()
            || function.origin.bench.is_some()
        {
            continue;
        }
        let Some(plan) = plan(id, function, &types) else {
            continue;
        };
        if plan.has_non_jump_self() {
            continue;
        }
        let params: BTreeMap<usize, u16> = function
            .parameters
            .iter()
            .enumerate()
            .filter_map(|(index, param)| {
                if param.mutable || plan.param_role(index) != ParamRole::Carried {
                    return None;
                }
                match param.ty {
                    Type::Integer(bits, true) if bits <= 64 => Some((index, bits)),
                    _ => None,
                }
            })
            .collect();
        if !params.is_empty() {
            candidates.insert(id, params);
        }
    }
    if candidates.is_empty() {
        return BTreeMap::new();
    }

    enum WalkItem<'a> {
        Expr(&'a TypedExpr),
        RegisterClosure(usize, usize),
    }

    let mut seen_external_call = BTreeSet::new();
    let mut visited = 0usize;
    for (current_fn, function) in module.functions.iter().enumerate() {
        let mut closure_locals: BTreeMap<usize, usize> = BTreeMap::new();
        let mut stack = vec![WalkItem::Expr(&function.body)];
        while let Some(item) = stack.pop() {
            let expression = match item {
                WalkItem::RegisterClosure(local_id, lambda_id) => {
                    closure_locals.insert(local_id, lambda_id);
                    continue;
                }
                WalkItem::Expr(expression) => expression,
            };
            visited += 1;
            if visited > INITIAL_NODE_BUDGET {
                return BTreeMap::new();
            }
            if let TypedExprKind::Block { bindings, result } = &expression.kind {
                stack.push(WalkItem::Expr(result));
                for (local, value) in bindings.iter().rev() {
                    if !local.mutable
                        && let TypedExprKind::Closure(lambda_id, captures) = &value.kind
                        && *lambda_id != current_fn
                        && candidates.contains_key(lambda_id)
                    {
                        stack.push(WalkItem::RegisterClosure(local.id, *lambda_id));
                        for capture in captures.iter().rev() {
                            stack.push(WalkItem::Expr(capture));
                        }
                        continue;
                    }
                    stack.push(WalkItem::Expr(value));
                }
                continue;
            }
            if let Some((target_id, args, offset)) =
                match_saturated_call(expression, module, &closure_locals)
            {
                if target_id != current_fn
                    && let Some(params) = candidates.get_mut(&target_id)
                {
                    seen_external_call.insert(target_id);
                    params.retain(|&param_index, bits| {
                        param_index < offset
                            || is_non_negative_initial(module, args[param_index - offset], *bits)
                    });
                    if params.is_empty() {
                        candidates.remove(&target_id);
                    }
                }
                for arg in args.into_iter().rev() {
                    stack.push(WalkItem::Expr(arg));
                }
                continue;
            }
            match &expression.kind {
                TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::Closure(id, _) => {
                    if *id != current_fn {
                        candidates.remove(id);
                    }
                }
                TypedExprKind::Local(id) => {
                    if let Some(&lambda_id) = closure_locals.get(id) {
                        candidates.remove(&lambda_id);
                    }
                }
                _ => {}
            }
            for child in expression.children().into_iter().rev() {
                stack.push(WalkItem::Expr(child));
            }
        }
    }

    candidates
        .into_iter()
        .filter(|(id, params)| seen_external_call.contains(id) && !params.is_empty())
        .map(|(id, params)| (id, params.into_keys().collect()))
        .collect()
}

fn collect_chained_local_call<'a>(
    expression: &'a TypedExpr,
    closure_locals: &BTreeMap<usize, usize>,
) -> Option<(usize, Vec<&'a TypedExpr>)> {
    let mut parts = Vec::new();
    let mut current = expression;
    while let TypedExprKind::Call(callee, arguments) = &current.kind {
        parts.push(arguments);
        current = callee;
    }
    let TypedExprKind::Local(local_id) = current.kind else {
        return None;
    };
    let &lambda_id = closure_locals.get(&local_id)?;
    let mut arguments = Vec::new();
    for part in parts.into_iter().rev() {
        arguments.extend(part.iter());
    }
    Some((lambda_id, arguments))
}

fn match_saturated_call<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
    closure_locals: &BTreeMap<usize, usize>,
) -> Option<(usize, Vec<&'a TypedExpr>, usize)> {
    if let Some(sat) =
        crate::llvm::call_specialization::as_saturated_direct_call(expression, module)
    {
        return Some((sat.function, sat.arguments, 0));
    }
    match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => match &callee.kind {
            TypedExprKind::Local(local_id) => {
                let &lambda_id = closure_locals.get(local_id)?;
                let func = &module.functions[lambda_id];
                if func.capture_count + 1 == func.parameters.len() {
                    Some((lambda_id, vec![argument.as_ref()], func.capture_count))
                } else {
                    None
                }
            }
            TypedExprKind::Call(..) => {
                let (lambda_id, mut prefix) = collect_chained_local_call(callee, closure_locals)?;
                let func = &module.functions[lambda_id];
                if func.capture_count + prefix.len() + 1 == func.parameters.len() {
                    prefix.push(argument.as_ref());
                    Some((lambda_id, prefix, func.capture_count))
                } else {
                    None
                }
            }
            _ => None,
        },
        TypedExprKind::Call(..) => {
            let (lambda_id, args) = collect_chained_local_call(expression, closure_locals)?;
            let func = &module.functions[lambda_id];
            if func.capture_count + args.len() == func.parameters.len() {
                Some((lambda_id, args, func.capture_count))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_non_negative_initial(module: &CheckedModule, expr: &TypedExpr, bits: u16) -> bool {
    match expr.kind {
        TypedExprKind::Int(pattern) => bits > 0 && pattern < (1_u128 << (bits - 1)),
        _ => bits == 64 && crate::ranges::is_collection_length(module, expr),
    }
}
