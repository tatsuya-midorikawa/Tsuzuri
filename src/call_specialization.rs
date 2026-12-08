use super::*;

const MAX_SPECIALIZATIONS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ClosureTarget {
    pub function: usize,
    pub bound: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Specialization {
    pub function: usize,
    pub callbacks: Vec<(usize, ClosureTarget)>,
    pub borrowed: usize,
}

/// The order in which the requested workers are emitted. A program that stays within the budget is
/// always emitted `InRequestOrder`. One that runs out of the budget is emitted again `DepthFirst`,
/// so that the workers of one function are complete before the next function asks for its own:
/// in request order, a budget that is too small for every chain cuts all of them part-way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Drain {
    InRequestOrder,
    DepthFirst,
}

pub(super) struct Specializations {
    pub eligible: std::sync::Arc<Vec<BTreeSet<usize>>>,
    pub requests: Vec<Specialization>,
    keys: BTreeMap<Specialization, usize>,
    readable: BTreeMap<ClosureTarget, bool>,
    /// A request found the budget spent.
    refused: bool,
    /// `InRequestOrder`: the next request to emit.
    next: usize,
    /// `DepthFirst`: the requests that wait for emission, the next one last, and how many requests
    /// have been put there.
    pending: Vec<usize>,
    scheduled: usize,
}

impl Specializations {
    pub fn new(module: &CheckedModule) -> Self {
        let mut eligible: Vec<BTreeSet<_>> = module
            .functions
            .iter()
            .map(|function| {
                let once_value_get = builtin_wrapper(function)
                    .is_some_and(|instance| instance.builtin == Builtin::OnceValueGet);
                function
                    .parameters
                    .iter()
                    .enumerate()
                    .filter(|(index, parameter)| {
                        matches!(parameter.ty, Type::Function(..))
                            && (!function.signature.result.carries_loans(&module.types())
                                || (once_value_get && *index == 1)
                                || !callback_may_leak_loan(&parameter.ty, module))
                    })
                    .map(|(index, _)| index)
                    .collect()
            })
            .collect();
        loop {
            let mut rejected = Vec::new();
            for (id, function) in module.functions.iter().enumerate() {
                for &index in &eligible[id] {
                    if !non_escaping(
                        &function.body,
                        function.parameters[index].id,
                        &eligible,
                        module,
                    ) {
                        rejected.push((id, index));
                    }
                }
            }
            if rejected.is_empty() {
                break;
            }
            for (id, index) in rejected {
                eligible[id].remove(&index);
            }
        }
        Self {
            eligible: std::sync::Arc::new(eligible),
            requests: Vec::new(),
            keys: BTreeMap::new(),
            readable: BTreeMap::new(),
            refused: false,
            next: 0,
            pending: Vec::new(),
            scheduled: 0,
        }
    }

    pub fn worker_clone(&self) -> Self {
        Self {
            eligible: std::sync::Arc::clone(&self.eligible),
            requests: Vec::new(),
            keys: BTreeMap::new(),
            readable: BTreeMap::new(),
            refused: false,
            next: 0,
            pending: Vec::new(),
            scheduled: 0,
        }
    }

    pub fn can_borrow(&mut self, target: ClosureTarget, module: &CheckedModule) -> bool {
        *self.readable.entry(target).or_insert_with(|| {
            let function = &module.functions[target.function];
            !function.is_once
                && !function.owned_captures
                && target.bound <= function.parameters.len()
                && !function.signature.result.carries_loans(&module.types())
                && function.parameters[..target.bound].iter().all(|parameter| {
                    parameter.ty.can_capture_in_env(&module.types())
                        && (!parameter.ty.needs_drop(&module.types())
                            || function
                                .body
                                .consuming_use(parameter.id, &module.types())
                                .is_none())
                })
        })
    }

    pub fn request(&mut self, key: Specialization) -> Option<usize> {
        if let Some(id) = self.keys.get(&key) {
            return Some(*id);
        }
        if self.requests.len() == MAX_SPECIALIZATIONS {
            // This is an optimization budget, not a limit on valid source programs.
            self.refused = true;
            return None;
        }
        let id = self.requests.len();
        self.requests.push(key.clone());
        self.keys.insert(key, id);
        Some(id)
    }

    /// Whether a request found the budget spent, so that some call keeps its generic path.
    pub fn exhausted(&self) -> bool {
        self.refused
    }

    pub fn request_symbol(&mut self, globals: &mut Globals, key: Specialization) -> Option<String> {
        if let Some(deferred) = &mut globals.deferred {
            let slot = deferred.push(DeferredOp::Specialization(key));
            return Some(format!("@tz.specialized.\x1f{slot}\x1f"));
        }
        self.request(key).map(|id| format!("@tz.specialized.{id}"))
    }

    /// The next requested worker to emit, with its id.
    fn next_worker(&mut self, drain: Drain) -> Option<(usize, Specialization)> {
        let id = match drain {
            Drain::InRequestOrder => {
                let id = self.next;
                if id == self.requests.len() {
                    return None;
                }
                self.next += 1;
                id
            }
            Drain::DepthFirst => {
                // The requests that the last emission made, the first of them on top.
                self.pending
                    .extend((self.scheduled..self.requests.len()).rev());
                self.scheduled = self.requests.len();
                self.pending.pop()?
            }
        };
        Some((id, self.requests[id].clone()))
    }
}

/// The order in which `DepthFirst` emits the functions: each one is followed by the functions it
/// names, so that the lifted closures of a chain come right after the function that builds it.
pub(super) fn reference_order(
    module: &CheckedModule,
    visit_order: &[usize],
    order_pos: &[usize],
) -> Vec<usize> {
    let graph = escape::references(module);
    let mut seen = vec![false; graph.len()];
    let mut order = Vec::with_capacity(visit_order.len());
    for &root in visit_order {
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if !std::mem::replace(&mut seen[id], true) {
                order.push(id);
                let mut children: Vec<usize> = graph[id]
                    .iter()
                    .copied()
                    .filter(|&callee| order_pos[callee] != usize::MAX)
                    .collect();
                children.sort_unstable_by_key(|&callee| order_pos[callee]);
                pending.extend(children.into_iter().rev());
            }
        }
    }
    order
}

/// Emits the workers that have been requested and not yet emitted, and those that their emission requests.
pub(super) fn emit_workers(
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    drain: Drain,
    output: &mut String,
) {
    while let Some((id, key)) = specializations.next_worker(drain) {
        let start = output.len();
        let emitter = FunctionEmitter::new(
            module,
            &module.functions[key.function],
            key.function,
            builtins,
            intrinsics,
            globals,
            specializations,
        )
        .specialized(id, &key);
        output.push_str(&emitter.emit());
        if let Some(marks) = &mut globals.traps {
            marks.source(&output[start..], &module.functions[key.function]);
        }
    }
}

pub(super) fn target(
    expression: &TypedExpr,
    known: &BTreeMap<usize, ClosureTarget>,
    module: &CheckedModule,
) -> Option<ClosureTarget> {
    let expression = transparent(expression, module);
    match &expression.kind {
        TypedExprKind::Local(id) => known.get(id).copied(),
        TypedExprKind::Function(FunctionRef::User(function)) => Some(ClosureTarget {
            function: *function,
            bound: 0,
        }),
        TypedExprKind::Closure(function, values) => Some(ClosureTarget {
            function: *function,
            bound: values.len(),
        }),
        TypedExprKind::Call(callee, arguments) => match callee.kind {
            TypedExprKind::Function(FunctionRef::User(function))
                if arguments.len() < module.functions[function].parameters.len() =>
            {
                Some(ClosureTarget {
                    function,
                    bound: arguments.len(),
                })
            }
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn transparent<'a>(expression: &'a TypedExpr, module: &CheckedModule) -> &'a TypedExpr {
    transparent_calls(expression, module, |_| {})
}

/// `transparent`, passing `skipped` each identity function that it looks through.
pub(super) fn transparent_calls<'a>(
    mut expression: &'a TypedExpr,
    module: &CheckedModule,
    mut skipped: impl FnMut(usize),
) -> &'a TypedExpr {
    loop {
        if let TypedExprKind::Cast(value) = &expression.kind
            && let (Type::Function(from, from_result), Type::Function(to, to_result)) =
                (&value.ty, &expression.ty)
            && from.types == to.types
            && from_result == to_result
            && (0..from.len()).all(|index| from.convention(index) == to.convention(index))
        {
            expression = value;
            continue;
        }
        let TypedExprKind::Call(callee, arguments) = &expression.kind else {
            break;
        };
        let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
            break;
        };
        let function = &module.functions[id];
        if arguments.len() != 1 || !is_identity(function) {
            break;
        }
        skipped(id);
        expression = &arguments[0];
    }
    expression
}

pub(super) fn is_identity(function: &CheckedFunction) -> bool {
    function.parameters.len() == 1
        && matches!(function.body.kind, TypedExprKind::Local(id) if id == function.parameters[0].id)
}

/// `left op right`, written directly or as a call of a two-parameter user function whose body is
/// `x op y`; the last element is that function, which the caller does not call.
pub(super) fn binary_operation<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
) -> Option<(BinaryOp, &'a TypedExpr, &'a TypedExpr, Option<usize>)> {
    fn unwrapped(mut expression: &TypedExpr) -> &TypedExpr {
        while let TypedExprKind::Block { bindings, result } = &expression.kind {
            if !bindings.is_empty() {
                break;
            }
            expression = result;
        }
        expression
    }
    match &unwrapped(expression).kind {
        TypedExprKind::Binary(operator, left, right) => Some((*operator, left, right, None)),
        TypedExprKind::Call(callee, arguments) if arguments.len() == 2 => {
            let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
                return None;
            };
            let function = &module.functions[id];
            if function.parameters.len() != 2 {
                return None;
            }
            let TypedExprKind::Binary(operator, left, right) = &unwrapped(&function.body).kind
            else {
                return None;
            };
            if !matches!(left.kind, TypedExprKind::Local(id) if id == function.parameters[0].id)
                || !matches!(right.kind, TypedExprKind::Local(id) if id == function.parameters[1].id)
            {
                return None;
            }
            Some((*operator, &arguments[0], &arguments[1], Some(id)))
        }
        _ => None,
    }
}

/// The operator of a compiler-generated method `Add.add`, `Sub.sub` or `Mul.mul` of a scalar number,
/// whose body is `x op y` of its two parameters (PR02 D10). A direct call of it is the operator
/// itself, so the emitter writes `x op y` instead of calling it: the builtin and the operator form
/// then take the same path. A function written in source code never qualifies, and neither does a
/// string, whose `+` takes its operands.
pub(super) fn intrinsic_operation(function: &CheckedFunction) -> Option<BinaryOp> {
    if function.module != "$intrinsic" || function.parameters.len() != 2 {
        return None;
    }
    let TypedExprKind::Binary(
        operator @ (BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply),
        left,
        right,
    ) = &function.body.kind
    else {
        return None;
    };
    let operand = |expression: &TypedExpr, index: usize| matches!(expression.kind, TypedExprKind::Local(id) if id == function.parameters[index].id);
    let scalar = |ty: &Type| {
        matches!(
            ty,
            Type::Integer(..)
                | Type::Binary(_)
                | Type::Decimal(_)
                | Type::FixedPoint(..)
                | Type::Rational(_)
        )
    };
    (operand(left, 0)
        && operand(right, 1)
        && function
            .parameters
            .iter()
            .all(|parameter| scalar(&parameter.ty))
        && scalar(&function.signature.result))
    .then_some(*operator)
}

/// The builtin instance that a generated `$builtin` wrapper forwards all of its parameters to in
/// order.
pub(crate) fn builtin_wrapper(function: &CheckedFunction) -> Option<&BuiltinInstance> {
    if function.module != "$builtin" {
        return None;
    }
    let TypedExprKind::Call(callee, arguments) = &function.body.kind else {
        return None;
    };
    let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
        return None;
    };
    (arguments.len() == function.parameters.len()
        && arguments.iter().zip(&function.parameters).all(|(argument, parameter)| {
            matches!(argument.kind, TypedExprKind::Local(id) if id == parameter.id)
        }))
    .then_some(instance)
}

/// Callback parameter positions of synchronous higher-order builtins whose callbacks never escape
/// the call and do not require dropping before an inner boundary (such as an autorelease pool pop).
pub(super) fn builtin_callback_params(builtin: Builtin) -> &'static [usize] {
    match builtin {
        Builtin::ArrayUpdate
        | Builtin::MutexWith
        | Builtin::RwMutexWithRead
        | Builtin::RwMutexWithWrite
        | Builtin::OnceValueGet => &[1],
        Builtin::AnchorRead
        | Builtin::AnchorReadShared
        | Builtin::AnchorUpdate
        | Builtin::RoutineWithLockedThread
        | Builtin::DomainRun => &[0],
        Builtin::CondWaitWith => &[2, 3],
        _ => &[],
    }
}

/// Callback parameter positions of higher-order builtins that `FunctionEmitter` lowers inline at
/// full call sites (including `ObjC.with_autorelease_pool`, which drops captures before pool pop).
pub(super) fn inline_builtin_callback_params(builtin: Builtin) -> &'static [usize] {
    match builtin {
        Builtin::ObjcWithAutoreleasePool => &[0],
        _ => builtin_callback_params(builtin),
    }
}

pub(crate) fn is_inline_higher_order_builtin(builtin: Builtin) -> bool {
    !inline_builtin_callback_params(builtin).is_empty()
}

/// Whether `function` is `std/Domain.tz`'s `Domain.run` wrapper over `Domain.__run`.
pub(super) fn is_domain_run_wrapper(function: &CheckedFunction) -> bool {
    function.module == "Domain"
        && (function.name == "run" || function.name.starts_with("run.$mono."))
        && function.parameters.len() == 1
        && matches!(function.parameters[0].ty, Type::Function(..))
}

/// The `Int.wrapping_*` builtin that a `$builtin` wrapper applies to its parameters in order
/// (A23 D8). Every use of a builtin calls such a wrapper, so a direct call of it is the builtin's
/// one instruction, which the emitter writes instead of the call, as for `Add.add`.
pub(super) fn wrapping_builtin(function: &CheckedFunction) -> Option<Builtin> {
    let instance = builtin_wrapper(function)?;
    matches!(
        instance.builtin,
        Builtin::IntWrappingAdd
            | Builtin::IntWrappingSub
            | Builtin::IntWrappingMul
            | Builtin::IntWrappingNeg
            | Builtin::IntSelect
            | Builtin::BoolLikely
            | Builtin::BoolUnlikely
    )
    .then_some(instance.builtin)
}

pub(crate) fn field_root(mut expression: &TypedExpr) -> Option<(usize, &Type)> {
    loop {
        match &expression.kind {
            TypedExprKind::Local(id) => return Some((*id, &expression.ty)),
            TypedExprKind::Field(value, _) => expression = value,
            _ => return None,
        }
    }
}

pub(crate) fn single_use_locals(expression: &TypedExpr) -> BTreeSet<usize> {
    fn count(expression: &TypedExpr, uses: &mut BTreeMap<usize, usize>) {
        if let TypedExprKind::Local(id) = expression.kind {
            *uses.entry(id).or_default() += 1;
        }
        all_children(expression, &mut |child| {
            count(child, uses);
            true
        });
        if matches!(
            expression.kind,
            TypedExprKind::While { .. }
                | TypedExprKind::ForRange { .. }
                | TypedExprKind::ForEach { .. }
        ) {
            for count in uses.values_mut() {
                *count = (*count).max(2);
            }
        }
    }
    let mut uses = BTreeMap::new();
    count(expression, &mut uses);
    uses.into_iter()
        .filter_map(|(id, count)| (count == 1).then_some(id))
        .collect()
}

fn has_mutable_reference(ty: &Type, module: &CheckedModule) -> bool {
    match ty {
        Type::Reference(_, true) => true,
        Type::Array(ty)
        | Type::List(ty)
        | Type::Vec(ty)
        | Type::FixedArray(ty, _)
        | Type::Shared(ty, _)
        | Type::Reference(ty, false) => has_mutable_reference(ty, module),
        Type::Record(id, arguments) => module
            .types()
            .record_fields(*id, arguments)
            .iter()
            .any(|ty| has_mutable_reference(ty, module)),
        Type::Tuple(elements) => elements.iter().any(|ty| has_mutable_reference(ty, module)),
        Type::Union(..) => ty.carries_loans(&module.types()),
        _ => false,
    }
}

/// Whether calling a callback of type `ty` could return a loan or write one into a `ref mut`
/// parameter. A callback that neither takes a `ref mut` nor returns loans (such as a sort
/// comparator returning `i64`) can safely borrow a caller's stack closure even when the outer
/// function returns borrowed elements (for example `[ref i64]`).
fn callback_may_leak_loan(ty: &Type, module: &CheckedModule) -> bool {
    match ty {
        Type::Function(parameters, result) => {
            result.carries_loans(&module.types())
                || parameters
                    .types
                    .iter()
                    .any(|param| has_mutable_reference(param, module))
        }
        _ => true,
    }
}

pub(super) fn may_mutate(expression: &TypedExpr, module: &CheckedModule) -> bool {
    matches!(
        expression.kind,
        TypedExprKind::Assign(..)
            | TypedExprKind::HostCall(..)
            | TypedExprKind::Borrow(_, true)
            | TypedExprKind::StructuralCompare(..)
            | TypedExprKind::StructuralHash(_)
            | TypedExprKind::StructuralDisplay(_)
            | TypedExprKind::Interpolated(_)
    ) || has_mutable_reference(&expression.ty, module)
        || !all_children(expression, &mut |child| !may_mutate(child, module))
}

fn place_root(mut expression: &TypedExpr) -> Option<usize> {
    loop {
        match &expression.kind {
            TypedExprKind::Local(id) => return Some(*id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::UnionPayload { value: inner, .. } => expression = inner,
            _ => return None,
        }
    }
}

/// Locals of `function` that are declared mutable, assigned to, or mutably borrowed. Any other
/// local has immutable storage for its whole lifetime in this function.
pub(super) fn mutated_locals(function: &CheckedFunction) -> BTreeSet<usize> {
    fn visit(expression: &TypedExpr, mutated: &mut BTreeSet<usize>) {
        match &expression.kind {
            TypedExprKind::Block { bindings, .. } => {
                for (local, _) in bindings {
                    if local.mutable {
                        mutated.insert(local.id);
                    }
                }
            }
            TypedExprKind::Assign(place, _) | TypedExprKind::Borrow(place, true) => {
                if let Some(id) = place_root(place) {
                    mutated.insert(id);
                }
            }
            _ => {}
        }
        all_children(expression, &mut |child| {
            visit(child, mutated);
            true
        });
    }
    let mut mutated = BTreeSet::new();
    for parameter in &function.parameters {
        if parameter.mutable {
            mutated.insert(parameter.id);
        }
    }
    visit(&function.body, &mut mutated);
    mutated
}

pub(super) fn mentions_local(expression: &TypedExpr, local: usize) -> bool {
    matches!(expression.kind, TypedExprKind::Local(id) if id == local)
        || !all_children(expression, &mut |child| !mentions_local(child, local))
}

fn non_escaping(
    expression: &TypedExpr,
    local: usize,
    eligible: &[BTreeSet<usize>],
    module: &CheckedModule,
) -> bool {
    use TypedExprKind::*;
    match &expression.kind {
        Local(id) => *id != local,
        Call(callee, arguments) if matches!(callee.kind, Local(id) if id == local) => {
            matches!(&callee.ty, Type::Function(parameters, _) if parameters.len() == arguments.len())
                && arguments
                    .iter()
                    .all(|argument| non_escaping(argument, local, eligible, module))
        }
        Binary(BinaryOp::Pipe, argument, callee) if matches!(callee.kind, Local(id) if id == local) => {
            matches!(&callee.ty, Type::Function(parameters, _) if parameters.len() == 1)
                && non_escaping(argument, local, eligible, module)
        }
        Binary(BinaryOp::Pipe, argument, callee) if matches!(argument.kind, Local(id) if id == local) => {
            match &callee.kind {
                Function(FunctionRef::User(id)) => {
                    module.functions[*id].parameters.len() == 1 && eligible[*id].contains(&0)
                }
                Call(inner, partial) => matches!(inner.kind, Function(FunctionRef::User(id))
                    if partial.len() + 1 == module.functions[id].parameters.len()
                        && eligible[id].contains(&partial.len())
                        && partial.iter().all(|item| non_escaping(item, local, eligible, module))),
                _ => false,
            }
        }
        Binary(BinaryOp::Pipe, argument, callee)
            if matches!(
                &callee.kind,
                Call(inner, partial)
                    if matches!(inner.kind, Function(FunctionRef::User(id))
                        if partial.len() + 1 == module.functions[id].parameters.len())
            ) =>
        {
            let Call(inner, partial) = &callee.kind else {
                unreachable!()
            };
            let Function(FunctionRef::User(id)) = inner.kind else {
                unreachable!()
            };
            non_escaping(argument, local, eligible, module)
                && partial.iter().enumerate().all(|(index, item)| {
                    if matches!(item.kind, Local(id) if id == local) {
                        eligible[id].contains(&index)
                    } else {
                        non_escaping(item, local, eligible, module)
                    }
                })
        }
        NewArray(length, initializer) | NewList(length, initializer) if matches!(initializer.kind, Local(id) if id == local) => {
            non_escaping(length, local, eligible, module)
        }
        Call(callee, arguments) => {
            non_escaping(callee, local, eligible, module)
                && arguments.iter().enumerate().all(|(index, argument)| {
                    if matches!(argument.kind, Local(id) if id == local) {
                        match &callee.kind {
                            Function(FunctionRef::User(id)) => {
                                arguments.len() == module.functions[*id].parameters.len()
                                    && eligible[*id].contains(&index)
                            }
                            Function(FunctionRef::Builtin(instance)) => {
                                arguments.len() == instance.builtin.scheme().parameters.len()
                                    && (builtin_callback_params(instance.builtin).contains(&index)
                                        || (matches!(
                                            instance.builtin,
                                            Builtin::ArraySortBy | Builtin::ArraySortWith
                                        ) && index == 0))
                            }
                            _ => false,
                        }
                    } else {
                        non_escaping(argument, local, eligible, module)
                    }
                })
        }
        _ => all_children(expression, &mut |child| {
            non_escaping(child, local, eligible, module)
        }),
    }
}

fn all_children(expression: &TypedExpr, visit: &mut impl FnMut(&TypedExpr) -> bool) -> bool {
    expression.children().into_iter().all(visit)
}
