use super::*;

pub(crate) const MAX_SPECIALIZATIONS: usize = 16_384;
pub(crate) const MAX_SPECIALIZATIONS_PER_BODY: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub per_body: usize,
    pub program: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_body: MAX_SPECIALIZATIONS_PER_BODY,
            program: MAX_SPECIALIZATIONS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefusalLimit {
    Body,
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Refusal {
    pub caller: usize,
    pub callee: usize,
    pub limit: RefusalLimit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpecializationStats {
    pub workers: usize,
    pub refusals: Vec<Refusal>,
    pub exhausted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ClosureTarget {
    pub function: usize,
    pub bound: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CallbackSlot {
    pub param: usize,
    pub path: Vec<usize>,
}

impl CallbackSlot {
    pub(super) fn direct(param: usize) -> Self {
        Self {
            param,
            path: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Specialization {
    pub function: usize,
    pub callbacks: Vec<(CallbackSlot, ClosureTarget)>,
    pub borrowed: usize,
}

/// A saturated direct call to a monomorphized user function, normalized across `Call`,
/// nested partial `Call` chains `((f a0) a1)`, and `BinaryOp::Pipe` (`lhs |> f a0 .. a_{k-2}`).
/// `arguments` are in logical parameter order `0..k`, and `eval_order` lists indices into
/// `arguments` in source evaluation order (`lhs` first for `Pipe`).
pub(crate) struct SaturatedDirectCall<'a> {
    pub function: usize,
    pub arguments: Vec<&'a TypedExpr>,
    pub eval_order: Vec<usize>,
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

#[derive(Default)]
pub(super) struct SavedBody {
    body: usize,
    body_keys: BTreeSet<Specialization>,
}

pub(super) struct Specializations {
    pub eligible: std::sync::Arc<Vec<BTreeSet<CallbackSlot>>>,
    limits: Limits,
    body: usize,
    body_keys: BTreeSet<Specialization>,
    pub requests: Vec<Specialization>,
    keys: BTreeMap<Specialization, usize>,
    readable: BTreeMap<ClosureTarget, bool>,
    pub refusals: Vec<Refusal>,
    /// A request found the program budget spent.
    refused: bool,
    /// `InRequestOrder`: the next request to emit.
    next: usize,
    /// `DepthFirst`: the requests that wait for emission, the next one last, and how many requests
    /// have been put there.
    pending: Vec<usize>,
    scheduled: usize,
}

struct SlotCollectContext<'a> {
    module: &'a CheckedModule,
    param: usize,
    result_carries_loans: bool,
    once_value_get: bool,
}

fn collect_callback_slots(
    ctx: &SlotCollectContext<'_>,
    ty: &Type,
    path: &mut Vec<usize>,
    depth: usize,
    allow_ref: bool,
    out: &mut BTreeSet<CallbackSlot>,
) {
    match ty {
        Type::Function(..) => {
            if !ctx.result_carries_loans
                || (ctx.once_value_get && ctx.param == 1 && path.is_empty())
                || !callback_may_leak_loan(ty, ctx.module)
            {
                out.insert(CallbackSlot {
                    param: ctx.param,
                    path: path.clone(),
                });
            }
        }
        Type::Reference(inner, _) if allow_ref && depth == 0 => {
            collect_callback_slots(ctx, inner, path, depth + 1, false, out);
        }
        Type::Record(id, args) if depth < 8 && !ty.has_user_drop(&ctx.module.types()) => {
            let fields = ctx.module.types().record_fields(*id, args);
            for (field_index, field_ty) in fields.iter().enumerate() {
                path.push(field_index);
                collect_callback_slots(ctx, field_ty, path, depth + 1, false, out);
                path.pop();
            }
        }
        _ => {}
    }
}

fn forwards_all_parameters(function: &crate::check::CheckedFunction) -> bool {
    matches!(function.body.kind, TypedExprKind::DynDispatch { .. })
}

impl Specializations {
    pub fn new_with_limits(module: &CheckedModule, limits: Limits) -> Self {
        let mut eligible: Vec<BTreeSet<CallbackSlot>> = module
            .functions
            .iter()
            .map(|function| {
                if forwards_all_parameters(function) {
                    return BTreeSet::new();
                }
                let once_value_get = builtin_wrapper(function)
                    .is_some_and(|instance| instance.builtin == Builtin::OnceValueGet);
                let result_carries_loans = function.signature.result.carries_loans(&module.types());
                let mut slots = BTreeSet::new();
                let mut path = Vec::new();
                for (index, parameter) in function.parameters.iter().enumerate() {
                    let ctx = SlotCollectContext {
                        module,
                        param: index,
                        result_carries_loans,
                        once_value_get,
                    };
                    collect_callback_slots(&ctx, &parameter.ty, &mut path, 0, true, &mut slots);
                }
                slots
            })
            .collect();
        loop {
            let mut rejected = Vec::new();
            for (id, function) in module.functions.iter().enumerate() {
                for slot in &eligible[id] {
                    let param_id = function.parameters[slot.param].id;
                    let single_mention =
                        slot.path.is_empty() || count_mentions(&function.body, param_id) <= 1;
                    if !non_escaping_slot(
                        &function.body,
                        param_id,
                        &slot.path,
                        &eligible,
                        module,
                        false,
                        single_mention,
                    ) {
                        rejected.push((id, slot.clone()));
                    }
                }
            }
            if rejected.is_empty() {
                break;
            }
            for (id, slot) in rejected {
                eligible[id].remove(&slot);
            }
        }
        Self {
            eligible: std::sync::Arc::new(eligible),
            limits,
            body: 0,
            body_keys: BTreeSet::new(),
            requests: Vec::new(),
            keys: BTreeMap::new(),
            readable: BTreeMap::new(),
            refusals: Vec::new(),
            refused: false,
            next: 0,
            pending: Vec::new(),
            scheduled: 0,
        }
    }

    pub fn worker_clone(&self) -> Self {
        Self {
            eligible: std::sync::Arc::clone(&self.eligible),
            limits: self.limits,
            body: 0,
            body_keys: BTreeSet::new(),
            requests: Vec::new(),
            keys: BTreeMap::new(),
            readable: BTreeMap::new(),
            refusals: Vec::new(),
            refused: false,
            next: 0,
            pending: Vec::new(),
            scheduled: 0,
        }
    }

    pub fn begin_body(&mut self, function: usize) -> SavedBody {
        SavedBody {
            body: std::mem::replace(&mut self.body, function),
            body_keys: std::mem::take(&mut self.body_keys),
        }
    }

    pub fn restore_body(&mut self, saved: SavedBody) {
        self.body = saved.body;
        self.body_keys = saved.body_keys;
    }

    pub fn can_borrow(&mut self, target: ClosureTarget, module: &CheckedModule) -> bool {
        *self.readable.entry(target).or_insert_with(|| {
            let function = &module.functions[target.function];
            let forwards = forwards_all_parameters(function);
            !function.is_once
                && !function.owned_captures
                && target.bound <= function.parameters.len()
                && !function.signature.result.carries_loans(&module.types())
                && function.parameters[..target.bound].iter().all(|parameter| {
                    parameter.ty.can_capture_in_env(&module.types())
                        && (!parameter.ty.needs_drop(&module.types())
                            || (!forwards
                                && function
                                    .body
                                    .consuming_use(parameter.id, &module.types())
                                    .is_none()))
                })
        })
    }

    pub fn request(&mut self, key: Specialization) -> Option<usize> {
        if let Some(id) = self.keys.get(&key) {
            return Some(*id);
        }
        if self.requests.len() == self.limits.program {
            // This is an optimization budget, not a limit on valid source programs.
            self.refused = true;
            return None;
        }
        let id = self.requests.len();
        self.requests.push(key.clone());
        self.keys.insert(key, id);
        Some(id)
    }

    pub fn stats(&mut self) -> SpecializationStats {
        SpecializationStats {
            workers: self.requests.len(),
            refusals: std::mem::take(&mut self.refusals),
            exhausted: self.refused,
        }
    }

    pub fn request_symbol(&mut self, globals: &mut Globals, key: Specialization) -> Option<String> {
        if !self.body_keys.contains(&key) {
            if self.body_keys.len() >= self.limits.per_body {
                self.refusals.push(Refusal {
                    caller: self.body,
                    callee: key.function,
                    limit: RefusalLimit::Body,
                });
                return None;
            }
            self.body_keys.insert(key.clone());
        }
        if let Some(deferred) = &mut globals.deferred {
            let slot = deferred.push(DeferredOp::Specialization(key));
            return Some(format!("@tz.specialized.\x1f{slot}\x1f"));
        }
        let Some(id) = self.request(key.clone()) else {
            self.refusals.push(Refusal {
                caller: self.body,
                callee: key.function,
                limit: RefusalLimit::Program,
            });
            return None;
        };
        Some(format!("@tz.specialized.{id}"))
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
/// full call sites (including `ObjC.pool`, which drops captures before pool pop).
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
    let mut seen = BTreeSet::new();
    let mut pending = vec![ty.clone()];
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        match current {
            Type::Reference(_, true) => return true,
            Type::Array(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _)
            | Type::Shared(inner, _)
            | Type::Reference(inner, false) => pending.push(*inner),
            Type::Record(id, arguments) => {
                pending.extend(module.types().record_fields(id, &arguments));
            }
            Type::Tuple(elements) => pending.extend(elements),
            Type::Union(..) if current.carries_loans(&module.types()) => return true,
            _ => {}
        }
    }
    false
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
/// local has immutable storage for its whole lifetime in this function (this describes only the
/// local's own slot, not backing storage reached through a reference or borrowed view; see GD67).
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

fn count_mentions(expression: &TypedExpr, local: usize) -> usize {
    let mut total = usize::from(matches!(expression.kind, TypedExprKind::Local(id) if id == local));
    for child in expression.children() {
        total += count_mentions(child, local);
    }
    total
}

fn unwrap_empty_block(mut expression: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Block { bindings, result } = &expression.kind {
        if !bindings.is_empty() {
            break;
        }
        expression = result;
    }
    expression
}

fn contains_try(expression: &TypedExpr) -> bool {
    matches!(
        expression.kind,
        TypedExprKind::Try(..) | TypedExprKind::Reraise | TypedExprKind::RaisedException
    ) || !all_children(expression, &mut |child| !contains_try(child))
}

/// Peels `Field`, `Dereference`, and `ReferenceOperand` around a `Local`, returning
/// `(local_id, field_path)` outermost-last (so `self.inner.transform` is `(self, [0, 1])`).
pub(super) fn place_path(mut expression: &TypedExpr) -> Option<(usize, Vec<usize>)> {
    let mut reversed = Vec::new();
    loop {
        match &expression.kind {
            TypedExprKind::Local(id) => {
                reversed.reverse();
                return Some((*id, reversed));
            }
            TypedExprKind::Field(inner, field) => {
                reversed.push(*field);
                expression = inner;
            }
            TypedExprKind::Dereference(inner) | TypedExprKind::ReferenceOperand(inner) => {
                expression = inner;
            }
            _ => return None,
        }
    }
}

fn paths_diverge(a: &[usize], b: &[usize]) -> bool {
    a.iter().zip(b.iter()).any(|(x, y)| x != y)
}

pub(super) fn target_with_fields(
    expression: &TypedExpr,
    known: &BTreeMap<usize, ClosureTarget>,
    known_fields: &BTreeMap<(usize, Vec<usize>), ClosureTarget>,
    module: &CheckedModule,
) -> Option<ClosureTarget> {
    if let Some(found) = target(expression, known, module) {
        return Some(found);
    }
    let expression = transparent(expression, module);
    let (id, path) = place_path(expression)?;
    if path.is_empty() {
        return None;
    }
    known_fields.get(&(id, path)).copied()
}

/// Unwraps nested `Call` nodes down to a `Function(FunctionRef::User(id))`, ensuring every inner
/// call is strictly unsaturated (`args_so_far < parameters.len()`) so no inner call executes `id`.
fn collect_chained_user_call<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
) -> Option<(usize, Vec<&'a TypedExpr>)> {
    let mut groups: Vec<&'a [TypedExpr]> = Vec::new();
    let mut head = expression;
    while let TypedExprKind::Call(callee, arguments) = &head.kind {
        groups.push(arguments.as_slice());
        head = callee;
    }
    if groups.is_empty() {
        return None;
    }
    let TypedExprKind::Function(FunctionRef::User(id)) = head.kind else {
        return None;
    };
    let arity = module.functions[id].parameters.len();
    let mut arguments = Vec::new();
    for (step, group) in groups.iter().rev().enumerate() {
        arguments.extend(group.iter());
        if step + 1 < groups.len() && arguments.len() >= arity {
            return None;
        }
    }
    Some((id, arguments))
}

/// Normalizes saturated direct calls across `Call`, nested partial calls `((f a0) a1)`, and
/// `BinaryOp::Pipe` (`lhs |> f a0 .. a_{k-2}`), preserving exact source evaluation order (`lhs`
/// first for `Pipe`).
pub(crate) fn as_saturated_direct_call<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
) -> Option<SaturatedDirectCall<'a>> {
    match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id))
                if module.functions[*id].parameters.len() == 1 =>
            {
                Some(SaturatedDirectCall {
                    function: *id,
                    arguments: vec![argument],
                    eval_order: vec![0],
                })
            }
            TypedExprKind::Call(..) => {
                let (id, mut prefix) = collect_chained_user_call(callee, module)?;
                if prefix.len() + 1 != module.functions[id].parameters.len() {
                    return None;
                }
                let last = prefix.len();
                prefix.push(argument);
                let mut eval_order = Vec::with_capacity(prefix.len());
                eval_order.push(last);
                eval_order.extend(0..last);
                Some(SaturatedDirectCall {
                    function: id,
                    arguments: prefix,
                    eval_order,
                })
            }
            _ => None,
        },
        TypedExprKind::Call(..) => {
            let (id, arguments) = collect_chained_user_call(expression, module)?;
            if arguments.len() != module.functions[id].parameters.len() {
                return None;
            }
            let eval_order = (0..arguments.len()).collect();
            Some(SaturatedDirectCall {
                function: id,
                arguments,
                eval_order,
            })
        }
        _ => None,
    }
}

/// Normalizes saturated direct calls from separate `(callee, arguments)` slices (used by
/// `FunctionEmitter::call` without reconstructing an enclosing `TypedExpr`).
pub(super) fn as_saturated_call_parts<'a>(
    callee: &'a TypedExpr,
    arguments: &'a [TypedExpr],
    module: &CheckedModule,
) -> Option<SaturatedDirectCall<'a>> {
    let mut groups: Vec<&'a [TypedExpr]> = vec![arguments];
    let mut head = callee;
    while let TypedExprKind::Call(inner, inner_args) = &head.kind {
        groups.push(inner_args.as_slice());
        head = inner;
    }
    let TypedExprKind::Function(FunctionRef::User(id)) = head.kind else {
        return None;
    };
    let arity = module.functions[id].parameters.len();
    let mut all = Vec::new();
    for (step, group) in groups.iter().rev().enumerate() {
        all.extend(group.iter());
        if step + 1 < groups.len() && all.len() >= arity {
            return None;
        }
    }
    if all.len() != arity {
        return None;
    }
    let eval_order = (0..all.len()).collect();
    Some(SaturatedDirectCall {
        function: id,
        arguments: all,
        eval_order,
    })
}

/// Flattens chained calls `((cb a0) a1)` from `(callee, arguments)` targeting a known closure.
#[allow(clippy::type_complexity)]
pub(super) fn chained_closure_call_parts<'a>(
    callee: &'a TypedExpr,
    arguments: &'a [TypedExpr],
    known: &BTreeMap<usize, ClosureTarget>,
    known_fields: &BTreeMap<(usize, Vec<usize>), ClosureTarget>,
    module: &CheckedModule,
) -> Option<(&'a TypedExpr, ClosureTarget, Vec<&'a TypedExpr>)> {
    let mut groups: Vec<&'a [TypedExpr]> = vec![arguments];
    let mut head = callee;
    loop {
        if let Some(target) = target_with_fields(head, known, known_fields, module)
            && (!matches!(head.kind, TypedExprKind::Function(FunctionRef::User(_)))
                || groups.len() > 1)
        {
            let arity = module.functions[target.function].parameters.len();
            let mut all = Vec::new();
            let mut valid = true;
            for (step, group) in groups.iter().rev().enumerate() {
                all.extend(group.iter());
                if step + 1 < groups.len() && target.bound + all.len() >= arity {
                    valid = false;
                    break;
                }
            }
            if valid && !all.is_empty() && target.bound + all.len() == arity {
                return Some((head, target, all));
            }
        }
        if let TypedExprKind::Call(inner, inner_args) = &head.kind {
            groups.push(inner_args.as_slice());
            head = inner;
        } else {
            return None;
        }
    }
}

/// Flattens chained calls `((cb a0) a1)` or piped calls `a1 |> cb a0` targeting a known closure
/// whose intermediate steps are all strictly unsaturated. Returns `(head, target, logical_args,
/// eval_order)` where `eval_order` indexes into `logical_args`.
#[allow(clippy::type_complexity)]
pub(super) fn chained_closure_call<'a>(
    expression: &'a TypedExpr,
    known: &BTreeMap<usize, ClosureTarget>,
    known_fields: &BTreeMap<(usize, Vec<usize>), ClosureTarget>,
    module: &CheckedModule,
) -> Option<(&'a TypedExpr, ClosureTarget, Vec<&'a TypedExpr>, Vec<usize>)> {
    let (callee_expr, piped_arg) = match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
            (callee.as_ref(), Some(argument.as_ref()))
        }
        TypedExprKind::Call(..) => (expression, None),
        _ => return None,
    };
    let mut groups: Vec<&'a [TypedExpr]> = Vec::new();
    let mut head = callee_expr;
    let mut found = None;
    loop {
        if let Some(target) = target_with_fields(head, known, known_fields, module) {
            if !matches!(head.kind, TypedExprKind::Function(FunctionRef::User(_)))
                || (piped_arg.is_none() && groups.len() > 1)
            {
                let arity = module.functions[target.function].parameters.len();
                let mut args = Vec::new();
                let mut valid = true;
                let total_groups = groups.len() + usize::from(piped_arg.is_some());
                for (step, group) in groups.iter().rev().enumerate() {
                    args.extend(group.iter());
                    if step + 1 < total_groups && target.bound + args.len() >= arity {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    let eval_order = if let Some(piped) = piped_arg {
                        let last = args.len();
                        args.push(piped);
                        let mut order = Vec::with_capacity(args.len());
                        order.push(last);
                        order.extend(0..last);
                        order
                    } else {
                        (0..args.len()).collect()
                    };
                    if !args.is_empty() && target.bound + args.len() == arity {
                        found = Some((head, target, args, eval_order));
                        break;
                    }
                }
            }
        }
        if let TypedExprKind::Call(inner, arguments) = &head.kind {
            groups.push(arguments.as_slice());
            head = inner;
        } else {
            break;
        }
    }
    found
}

fn contains_early_exit(expression: &TypedExpr) -> bool {
    if matches!(
        expression.kind,
        TypedExprKind::Return(_)
            | TypedExprKind::Break
            | TypedExprKind::Continue
            | TypedExprKind::Try(_)
    ) {
        return true;
    }
    expression.children().into_iter().any(contains_early_exit)
}

/// If `function` is a transparent record constructor (`Record(fields)` with no `try`, no early
/// exit, and no user `Drop`) that moves an immutable parameter `k` (single use) directly into
/// `field_index`, returns `Some(k)`.
pub(super) fn record_wrapper_field_param(
    function: &CheckedFunction,
    field_index: usize,
    module: &CheckedModule,
) -> Option<usize> {
    if function.signature.result.has_user_drop(&module.types())
        || contains_try(&function.body)
        || contains_early_exit(&function.body)
    {
        return None;
    }
    let TypedExprKind::Record(fields) = &unwrap_empty_block(&function.body).kind else {
        return None;
    };
    let (_, expr) = fields.iter().find(|(index, _)| *index == field_index)?;
    let TypedExprKind::Local(local_id) = expr.kind else {
        return None;
    };
    let param_index = function
        .parameters
        .iter()
        .position(|parameter| parameter.id == local_id)?;
    if function.parameters[param_index].mutable {
        return None;
    }
    let mentioned_elsewhere = fields
        .iter()
        .any(|(index, other)| *index != field_index && mentions_local(other, local_id));
    (!mentioned_elsewhere).then_some(param_index)
}

/// Extracts the callback expression at `path` within a record literal or transparent record-wrapper
/// call chain, along with all sibling expressions in that chain evaluated AFTER the callback.
pub(super) fn extract_callback_expr_at_path<'a>(
    expression: &'a TypedExpr,
    path: &[usize],
    module: &CheckedModule,
) -> Option<(&'a TypedExpr, Vec<&'a TypedExpr>)> {
    if path.is_empty() {
        return Some((expression, Vec::new()));
    }
    if let TypedExprKind::Record(fields) = &expression.kind {
        let pos = fields.iter().position(|(index, _)| *index == path[0])?;
        let (cb, mut trailing) = extract_callback_expr_at_path(&fields[pos].1, &path[1..], module)?;
        for (_, after) in &fields[pos + 1..] {
            trailing.push(after);
        }
        return Some((cb, trailing));
    }
    if let Some(sat) = as_saturated_direct_call(expression, module)
        && let Some(param_idx) =
            record_wrapper_field_param(&module.functions[sat.function], path[0], module)
    {
        let step = sat.eval_order.iter().position(|&idx| idx == param_idx)?;
        let (cb, mut trailing) =
            extract_callback_expr_at_path(sat.arguments[param_idx], &path[1..], module)?;
        for &later_idx in &sat.eval_order[step + 1..] {
            trailing.push(sat.arguments[later_idx]);
        }
        return Some((cb, trailing));
    }
    None
}

/// Recognizes a saturated call (direct, chained `((p a0) a1)`, or piped `a1 |> p a0`) whose
/// callee is `place_path == (local, path)`. Returns `(all_args, later_args_after_callee_eval)`.
#[allow(clippy::type_complexity)]
fn saturated_slot_call<'a>(
    expression: &'a TypedExpr,
    local: usize,
    path: &[usize],
) -> Option<(Vec<&'a TypedExpr>, Vec<&'a TypedExpr>)> {
    let (callee_expr, piped_arg) = match &expression.kind {
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
            (callee.as_ref(), Some(argument.as_ref()))
        }
        TypedExprKind::Call(..) => (expression, None),
        _ => return None,
    };
    let mut groups: Vec<&'a [TypedExpr]> = Vec::new();
    let mut head = callee_expr;
    while let TypedExprKind::Call(inner, arguments) = &head.kind {
        groups.push(arguments.as_slice());
        head = inner;
    }
    let (id, found_path) = place_path(head)?;
    if id != local || found_path != path {
        return None;
    }
    let Type::Function(parameters, _) = &head.ty else {
        return None;
    };
    let mut later = Vec::new();
    let mut all = Vec::new();
    let total_groups = groups.len() + usize::from(piped_arg.is_some());
    for (step, group) in groups.iter().rev().enumerate() {
        later.extend(group.iter());
        all.extend(group.iter());
        if step + 1 < total_groups && all.len() >= parameters.len() {
            return None;
        }
    }
    if let Some(piped) = piped_arg {
        all.push(piped);
    }
    (all.len() == parameters.len()).then_some((all, later))
}

fn non_escaping_slot(
    expression: &TypedExpr,
    local: usize,
    path: &[usize],
    eligible: &[BTreeSet<CallbackSlot>],
    module: &CheckedModule,
    in_loop: bool,
    single_mention: bool,
) -> bool {
    use TypedExprKind::*;
    if !mentions_local(expression, local) {
        return true;
    }
    if let Some((all_args, later_args)) = saturated_slot_call(expression, local, path) {
        let later_safe = path.is_empty() || !later_args.iter().any(|arg| may_mutate(arg, module));
        return later_safe
            && all_args.iter().all(|arg| {
                non_escaping_slot(arg, local, path, eligible, module, in_loop, single_mention)
            });
    }
    if let Some(sat) = as_saturated_direct_call(expression, module) {
        for (index, &argument) in sat.arguments.iter().enumerate() {
            if path.is_empty() {
                if matches!(argument.kind, Local(id) if id == local) {
                    if !eligible[sat.function].contains(&CallbackSlot::direct(index)) {
                        return false;
                    }
                } else if !non_escaping_slot(
                    argument,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) {
                    return false;
                }
            } else {
                let (inner, is_borrow) = match &argument.kind {
                    Borrow(inner, _) | BorrowOperand(inner) => (inner.as_ref(), true),
                    _ => (argument, false),
                };
                if let Some((id, prefix)) = place_path(inner)
                    && id == local
                {
                    if paths_diverge(&prefix, path) {
                        continue;
                    }
                    if !path.starts_with(&prefix) {
                        return false;
                    }
                    if !is_borrow {
                        // By-value forwarding must never peel a `Dereference` or `Field`
                        // projection (which would clone the record while the specialized callee
                        // skips dropping borrowed closure fields, leaking the clone).
                        if !matches!(argument.kind, Local(arg_id) if arg_id == local) {
                            return false;
                        }
                        if !matches!(argument.ty, Type::Reference(..))
                            && (in_loop || !single_mention)
                        {
                            return false;
                        }
                    }
                    let Some(step) = sat.eval_order.iter().position(|&idx| idx == index) else {
                        return false;
                    };
                    if sat.eval_order[step + 1..]
                        .iter()
                        .any(|&later| may_mutate(sat.arguments[later], module))
                    {
                        return false;
                    }
                    let suffix = path[prefix.len()..].to_vec();
                    if !eligible[sat.function].contains(&CallbackSlot {
                        param: index,
                        path: suffix,
                    }) {
                        return false;
                    }
                } else if !non_escaping_slot(
                    argument,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) {
                    return false;
                }
            }
        }
        return true;
    }
    if !path.is_empty() {
        match &expression.kind {
            Assign(place, value) => {
                if !non_escaping_slot(
                    value,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) {
                    return false;
                }
                if let Some((id, accessed)) = place_path(place)
                    && id == local
                {
                    return paths_diverge(&accessed, path);
                }
                return non_escaping_slot(
                    place,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                );
            }
            Borrow(inner, _) | BorrowOperand(inner) => {
                if let Some((id, accessed)) = place_path(inner)
                    && id == local
                {
                    return paths_diverge(&accessed, path);
                }
                return non_escaping_slot(
                    inner,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                );
            }
            Block { bindings, result } => {
                for (index, (binding, value)) in bindings.iter().enumerate() {
                    if !in_loop && single_mention && matches!(value.kind, Local(id) if id == local)
                    {
                        let alias_mentions = bindings[index + 1..]
                            .iter()
                            .map(|(_, v)| count_mentions(v, binding.id))
                            .sum::<usize>()
                            + count_mentions(result, binding.id);
                        let alias_single = alias_mentions <= 1;
                        return bindings[index + 1..].iter().all(|(_, v)| {
                            non_escaping_slot(
                                v,
                                binding.id,
                                path,
                                eligible,
                                module,
                                in_loop,
                                alias_single,
                            )
                        }) && non_escaping_slot(
                            result,
                            binding.id,
                            path,
                            eligible,
                            module,
                            in_loop,
                            alias_single,
                        );
                    }
                    if !non_escaping_slot(
                        value,
                        local,
                        path,
                        eligible,
                        module,
                        in_loop,
                        single_mention,
                    ) {
                        return false;
                    }
                }
                return non_escaping_slot(
                    result,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                );
            }
            While { condition, body } => {
                return non_escaping_slot(
                    condition,
                    local,
                    path,
                    eligible,
                    module,
                    true,
                    single_mention,
                ) && non_escaping_slot(
                    body,
                    local,
                    path,
                    eligible,
                    module,
                    true,
                    single_mention,
                );
            }
            ForRange(fr) => {
                return non_escaping_slot(
                    &fr.start,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) && non_escaping_slot(
                    &fr.step,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) && non_escaping_slot(
                    &fr.finish,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) && non_escaping_slot(
                    &fr.body,
                    local,
                    path,
                    eligible,
                    module,
                    true,
                    single_mention,
                );
            }
            ForEach(fe) => {
                return non_escaping_slot(
                    &fe.source,
                    local,
                    path,
                    eligible,
                    module,
                    in_loop,
                    single_mention,
                ) && non_escaping_slot(
                    &fe.body,
                    local,
                    path,
                    eligible,
                    module,
                    true,
                    single_mention,
                );
            }
            _ => {
                if let Some((id, accessed)) = place_path(expression)
                    && id == local
                {
                    return paths_diverge(&accessed, path);
                }
                return all_children(expression, &mut |child| {
                    non_escaping_slot(
                        child,
                        local,
                        path,
                        eligible,
                        module,
                        in_loop,
                        single_mention,
                    )
                });
            }
        }
    }
    match &expression.kind {
        Local(id) => *id != local,
        NewArray(length, initializer) | NewList(length, initializer) => {
            if !non_escaping_slot(
                length,
                local,
                path,
                eligible,
                module,
                in_loop,
                single_mention,
            ) {
                return false;
            }
            if matches!(initializer.kind, Local(id) if id == local) {
                return true;
            }
            if let Closure(fn_id, captures) = &initializer.kind
                && captures.len() + 1 == module.functions[*fn_id].parameters.len()
            {
                return captures.iter().enumerate().all(|(index, capture)| {
                    if matches!(capture.kind, Local(id) if id == local) {
                        eligible[*fn_id].contains(&CallbackSlot::direct(index))
                    } else {
                        non_escaping_slot(
                            capture,
                            local,
                            path,
                            eligible,
                            module,
                            in_loop,
                            single_mention,
                        )
                    }
                });
            }
            non_escaping_slot(
                initializer,
                local,
                path,
                eligible,
                module,
                in_loop,
                single_mention,
            )
        }
        Call(callee, arguments) => {
            non_escaping_slot(
                callee,
                local,
                path,
                eligible,
                module,
                in_loop,
                single_mention,
            ) && arguments.iter().enumerate().all(|(index, argument)| {
                if matches!(argument.kind, Local(id) if id == local) {
                    match &callee.kind {
                        Function(FunctionRef::User(id)) => {
                            arguments.len() == module.functions[*id].parameters.len()
                                && eligible[*id].contains(&CallbackSlot::direct(index))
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
                    non_escaping_slot(
                        argument,
                        local,
                        path,
                        eligible,
                        module,
                        in_loop,
                        single_mention,
                    )
                }
            })
        }
        _ => all_children(expression, &mut |child| {
            non_escaping_slot(
                child,
                local,
                path,
                eligible,
                module,
                in_loop,
                single_mention,
            )
        }),
    }
}

fn all_children(expression: &TypedExpr, visit: &mut impl FnMut(&TypedExpr) -> bool) -> bool {
    expression.children().into_iter().all(visit)
}
