//! PR66: runs an `IO` value that `let!`, `do!`, `return!` or `match!` makes and runs at once
//! without making it.
//!
//! `IO.run (f a b)`, where the body of `f` is exactly `IO.thunk` of a closure over parameters of
//! `f`, becomes a direct call of the closure's lifted body with `a` and `b` in place of the
//! captures. No environment is allocated, cloned or dropped, and nothing is called through a
//! descriptor. Where the call ends the lifted body itself (`return! f ...` in `f`), it is then a
//! self tail call like any other, which the emitter turns into a jump to the body's loop (PM09).
//! `f` stays for every other use of its value, and shares the lifted body with the direct calls.
//!
//! The rewrite runs on the checked module, after the ownership and capture checks, and only where
//! no program can see the difference. `IO.run` keeps the captured values until the body has
//! returned, and the body works on copies of those that it consumes. A direct call moves them
//! into the body instead, and a jump drops what the body still owns before the next round runs.
//! Only a reference count, a `Drop` instance or the release of a foreign object shows that, so a
//! call that could change the time of one of these is left as it is.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    CheckedFunction, CheckedModule, FunctionRef, Local, ModuleOrigin, PatternStep, Type,
    TypeContext, TypedExpr, TypedExprKind, TypedMatch,
};
use crate::syntax::BinaryOp;

/// A function whose body is exactly `IO.thunk` of a closure over its own parameters.
struct Direct {
    /// The lifted body of the closure, which takes the captures and then the unit argument.
    lambda: usize,
    callee: Type,
    arity: usize,
    /// The parameter of the function that each capture reads, in increasing order.
    sources: Vec<usize>,
    /// The captures as the lifted body declares them.
    captures: Vec<Local>,
}

struct Plan {
    runs: BTreeSet<usize>,
    direct: BTreeMap<usize, Direct>,
    /// Whether the program has a value whose drop or reference count it can see (`watched`).
    watches: bool,
}

pub(super) fn run_direct_io(module: Cow<'_, CheckedModule>) -> Cow<'_, CheckedModule> {
    let Some(plan) = Plan::of(&module) else {
        return module;
    };
    let mut module = module.into_owned();
    let CheckedModule {
        records,
        unions,
        functions,
        ..
    } = &mut module;
    let types = TypeContext { records, unions };
    for (id, function) in functions.iter_mut().enumerate() {
        let jumps = !plan.watches
            || !plan.ends_in_run(&function.body, &types)
            || plan.drops_unseen(function, &types);
        plan.rewrite(&mut function.body, id, true, jumps, &types);
    }
    Cow::Owned(module)
}

impl Plan {
    fn of(module: &CheckedModule) -> Option<Self> {
        let runs = io_operation(module, "run");
        let thunks = io_operation(module, "thunk");
        if runs.is_empty() || thunks.is_empty() {
            return None;
        }
        let direct: BTreeMap<_, _> = module
            .functions
            .iter()
            .enumerate()
            .filter_map(|(id, function)| Some((id, direct(function, &thunks, module)?)))
            .collect();
        let mut plan = Self {
            runs,
            direct,
            watches: false,
        };
        let types = module.types();
        if !module
            .functions
            .iter()
            .any(|function| plan.contains_run(&function.body, &types))
        {
            return None;
        }
        plan.watches = watches(module);
        if plan.watches {
            plan.direct.retain(|_, direct| {
                !direct
                    .captures
                    .iter()
                    .any(|capture| seen_to_drop(&capture.ty, &types))
            });
        }
        (!plan.direct.is_empty()).then_some(plan)
    }

    /// The function whose `IO` value `expression` makes and runs, when its body can be called
    /// instead: `IO.run (f a1 ... an)`, where an argument that the closure does not capture can be
    /// left out.
    fn run(&self, expression: &TypedExpr, types: &TypeContext<'_>) -> Option<&Direct> {
        let (run, [action]) = user_call(expression)? else {
            return None;
        };
        let (function, arguments) = user_call(action)?;
        let direct = self
            .direct
            .get(&function)
            .filter(|_| self.runs.contains(&run))?;
        (arguments.len() == direct.arity
            && arguments.iter().enumerate().all(|(index, argument)| {
                direct.sources.contains(&index) || is_idle(argument, types)
            }))
        .then_some(direct)
    }

    fn contains_run(&self, expression: &TypedExpr, types: &TypeContext<'_>) -> bool {
        self.run(expression, types).is_some()
            || expression
                .children()
                .into_iter()
                .any(|child| self.contains_run(child, types))
    }

    /// Whether a call that the rewrite makes could be the last thing that a function body does,
    /// where the emitter may jump to it or make it a guaranteed tail call (`FunctionEmitter::tail`).
    fn ends_in_run(&self, expression: &TypedExpr, types: &TypeContext<'_>) -> bool {
        match &expression.kind {
            TypedExprKind::Block { result, .. } => self.ends_in_run(result, types),
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            } => self.ends_in_run(then_branch, types) || self.ends_in_run(else_branch, types),
            TypedExprKind::Match(m) => m.arms.iter().any(|arm| self.ends_in_run(&arm.body, types)),
            _ => self.run(expression, types).is_some(),
        }
    }

    /// Whether the program cannot see when anything that `function` owns is dropped, so that a tail
    /// call may drop it before the callee runs instead of after the callee has returned.
    fn drops_unseen(&self, function: &CheckedFunction, types: &TypeContext<'_>) -> bool {
        !function
            .parameters
            .iter()
            .any(|parameter| seen_to_drop(&parameter.ty, types))
            && self.unseen(&function.body, types)
    }

    fn unseen(&self, expression: &TypedExpr, types: &TypeContext<'_>) -> bool {
        let seen = |ty: &Type| seen_to_drop(ty, types);
        // The `IO` value that the rewrite does not make is no value of the function. What the run
        // gives is, also where the function does not name it again.
        if self.run(expression, types).is_some()
            && let Some((_, [action])) = user_call(expression)
            && let Some((_, arguments)) = user_call(action)
        {
            return !seen(&expression.ty)
                && arguments
                    .iter()
                    .all(|argument| self.unseen(argument, types));
        }
        let own = match &expression.kind {
            // A function has no environment, and what a closure captures is a child.
            TypedExprKind::Function(_) | TypedExprKind::Closure(..) => false,
            TypedExprKind::ForEach(each) => {
                seen(&each.local.ty) || seen(&each.owner.ty) || seen(&expression.ty)
            }
            _ => seen(&expression.ty),
        };
        !own && expression
            .children()
            .into_iter()
            .all(|child| self.unseen(child, types))
    }

    /// Replaces the calls in `expression`, part of the body of `function`. A call at the end of the
    /// body (`tail`) is replaced only where it may jump (`jumps`).
    fn rewrite(
        &self,
        expression: &mut TypedExpr,
        function: usize,
        tail: bool,
        jumps: bool,
        types: &TypeContext<'_>,
    ) {
        match &mut expression.kind {
            TypedExprKind::Block { bindings, result } => {
                for (_, value) in bindings {
                    self.rewrite(value, function, false, jumps, types);
                }
                self.rewrite(result, function, tail, jumps, types);
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.rewrite(condition, function, false, jumps, types);
                self.rewrite(then_branch, function, tail, jumps, types);
                self.rewrite(else_branch, function, tail, jumps, types);
            }
            TypedExprKind::Match(m) => {
                self.rewrite(&mut m.value, function, false, jumps, types);
                // The steps and bindings of a pattern only take the matched value apart.
                for arm in &mut m.arms {
                    if let Some(guard) = &mut arm.guard {
                        self.rewrite(guard, function, false, jumps, types);
                    }
                    self.rewrite(&mut arm.body, function, tail, jumps, types);
                }
            }
            _ => {
                let _ = expression.try_for_each_child_mut(&mut |child| {
                    self.rewrite(child, function, false, jumps, types);
                    Ok(())
                });
            }
        }
        if tail && !jumps {
            return;
        }
        let Some(direct) = self.run(expression, types) else {
            return;
        };
        let jumping = tail && direct.lambda == function;
        let TypedExprKind::Call(_, action) =
            std::mem::replace(&mut expression.kind, TypedExprKind::Unit)
        else {
            unreachable!("`run` matched a call")
        };
        let Some(TypedExpr {
            kind: TypedExprKind::Call(callee, arguments),
            ..
        }) = action.into_iter().next()
        else {
            unreachable!("`run` matched the call of a function")
        };
        let mut arguments: Vec<_> = arguments.into_iter().map(Some).collect();
        let mut passed = Vec::with_capacity(direct.captures.len() + 1);
        for (&source, capture) in direct.sources.iter().zip(&direct.captures) {
            let mut argument = arguments[source]
                .take()
                .expect("each capture reads another parameter");
            // `ref p` of the body's own `ref` capture `p` is `p`, which the jump keeps (`self_tail`).
            if jumping
                && crate::self_tail::forwards_shared_borrow(&capture.ty, &argument, capture, types)
            {
                argument = TypedExpr {
                    kind: TypedExprKind::Local(capture.id),
                    ..argument
                };
            }
            passed.push(argument);
        }
        passed.push(TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::Unit,
            span: expression.span,
        });
        expression.kind = TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: TypedExprKind::Function(FunctionRef::User(direct.lambda)),
                ty: direct.callee.clone(),
                span: callee.span,
            }),
            passed,
        );
    }
}

/// The instances of `name` in the standard library's `IO`, whatever the program calls `IO`.
fn io_operation(module: &CheckedModule, name: &str) -> BTreeSet<usize> {
    module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.origin.module == ModuleOrigin::Std
                && function.module == "IO"
                && function.name.split(".$mono.").next() == Some(name)
        })
        .map(|(id, _)| id)
        .collect()
}

fn user_call(expression: &TypedExpr) -> Option<(usize, &[TypedExpr])> {
    match &expression.kind {
        TypedExprKind::Call(callee, arguments) => match callee.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => Some((id, arguments)),
            _ => None,
        },
        _ => None,
    }
}

fn direct(
    function: &CheckedFunction,
    thunks: &BTreeSet<usize>,
    module: &CheckedModule,
) -> Option<Direct> {
    let (thunk, [work]) = user_call(made(&function.body))? else {
        return None;
    };
    if !thunks.contains(&thunk) {
        return None;
    }
    let (lambda, captured) = match &work.kind {
        TypedExprKind::Closure(id, captured) => (*id, captured.as_slice()),
        TypedExprKind::Function(FunctionRef::User(id)) => (*id, &[][..]),
        _ => return None,
    };
    let body = &module.functions[lambda];
    if body.module != "$lambda"
        || body.is_once
        || body.owned_captures
        || body.capture_count != captured.len()
        || body.parameters.len() != captured.len() + 1
        || body.parameters[captured.len()].ty != Type::Unit
    {
        return None;
    }
    let mut sources = Vec::with_capacity(captured.len());
    for (value, capture) in captured.iter().zip(&body.parameters) {
        let TypedExprKind::Local(id) = value.kind else {
            return None;
        };
        let source = function
            .parameters
            .iter()
            .position(|parameter| parameter.id == id)?;
        // The arguments are evaluated in the order of the captures, which has to be their own.
        if sources.last().is_some_and(|&last| source <= last)
            || function.parameters[source].ty != capture.ty
        {
            return None;
        }
        sources.push(source);
    }
    Some(Direct {
        lambda,
        callee: body.signature.as_type(),
        arity: function.parameters.len(),
        sources,
        captures: body.parameters[..captured.len()].to_vec(),
    })
}

/// What a function body makes: the body without the blocks that bind nothing and the match of `()`
/// that `\() -> ...` turns into.
fn made(body: &TypedExpr) -> &TypedExpr {
    match &body.kind {
        TypedExprKind::Block { bindings, result } if bindings.is_empty() => made(result),
        TypedExprKind::Match(m) if is_unit_match(m) => made(&m.arms[0].body),
        _ => body,
    }
}

fn is_unit_match(m: &TypedMatch) -> bool {
    let [arm] = m.arms.as_slice() else {
        return false;
    };
    let [alternative] = arm.alternatives.as_slice() else {
        return false;
    };
    matches!(m.value.kind, TypedExprKind::Local(_) | TypedExprKind::Unit)
        && m.value.ty == Type::Unit
        && arm.guard.is_none()
        && alternative.bindings.is_empty()
        && alternative.steps.iter().all(|step| {
            matches!(step, PatternStep::Test(TypedExpr { kind: TypedExprKind::Binary(BinaryOp::Equal, left, right), .. })
                if matches!(left.kind, TypedExprKind::Local(_)) && matches!(right.kind, TypedExprKind::Unit))
        })
}

/// Whether leaving out the evaluation of `argument` changes nothing: it has no effect, and dropping
/// its value does nothing.
fn is_idle(argument: &TypedExpr, types: &TypeContext<'_>) -> bool {
    matches!(
        argument.kind,
        TypedExprKind::Unit
            | TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Local(_)
            | TypedExprKind::Static(_)
    ) && !argument.ty.needs_drop(types)
}

/// Whether the program can see when a value of type `ty` is dropped, or that it is held: a
/// reference count, a user `Drop` instance, or the release of a foreign object.
fn watched(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::Shared(..))
        || ty.has_user_drop(types)
        || ty.is_objc_object()
        || ty.is_com_interface()
        || ty.objc_weak_target(types).is_some()
        || ty.is_objc_block(types)
}

/// `watched` for a value of type `ty` and what it owns, in a program that has such a value
/// somewhere: the environment of a function value may hold one.
fn seen_to_drop(ty: &Type, types: &TypeContext<'_>) -> bool {
    ty.stores_some(types, |part| {
        watched(part, types) || part.runs_on_drop(types)
    })
}

/// Whether some value of the program is `watched`. Where none is, only the counters of the heap tell
/// when a value is dropped and whether a body works on a copy of it: a call may then consume a
/// function value too (PR65).
pub(super) fn watches(module: &CheckedModule) -> bool {
    fn walk<'a>(
        expression: &'a TypedExpr,
        types: &TypeContext<'_>,
        known: &mut BTreeSet<&'a Type>,
    ) -> bool {
        let stores = |ty: &'a Type, known: &mut BTreeSet<&'a Type>| {
            known.insert(ty) && ty.stores_some(types, |part| watched(part, types))
        };
        stores(&expression.ty, known)
            || matches!(&expression.kind, TypedExprKind::ForEach(each)
                if stores(&each.local.ty, known) || stores(&each.owner.ty, known))
            || expression
                .children()
                .into_iter()
                .any(|child| walk(child, types, known))
    }
    let types = module.types();
    let mut known = BTreeSet::new();
    !module.user_drops.is_empty()
        || module.functions.iter().any(|function| {
            function.parameters.iter().any(|parameter| {
                known.insert(&parameter.ty)
                    && parameter
                        .ty
                        .stores_some(&types, |part| watched(part, &types))
            }) || walk(&function.body, &types, &mut known)
        })
}
