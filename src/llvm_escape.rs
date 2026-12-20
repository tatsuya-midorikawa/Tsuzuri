use super::*;

pub(crate) fn staying_locals(body: &TypedExpr) -> BTreeSet<usize> {
    staying_locals_with(body, None)
}

/// Codegen-time staying locals (PM06 + PR27 + PR55): also recognizes non-escaping closure
/// arguments passed to synchronous higher-order builtins or eligible specialized functions
/// across direct calls, nested calls, and `|>` pipelines.
pub(super) fn staying_locals_in(
    body: &TypedExpr,
    module: &CheckedModule,
    eligible: &[BTreeSet<call_specialization::CallbackSlot>],
) -> BTreeSet<usize> {
    staying_locals_with(body, Some((module, eligible)))
}

/// Returns true for pure place/slice expressions whose evaluation performs no writes or calls
/// (even when their result type is `ref mut`).
fn is_pure_place_arg(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Local(_)
        | TypedExprKind::Int(_)
        | TypedExprKind::Bool(_)
        | TypedExprKind::Unit => true,
        TypedExprKind::Length(inner)
        | TypedExprKind::StringLength(inner)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::ReferenceOperand(inner)
        | TypedExprKind::Dereference(inner)
        | TypedExprKind::Borrow(inner, _)
        | TypedExprKind::Field(inner, _)
        | TypedExprKind::Unary(_, inner)
        | TypedExprKind::Cast(inner) => is_pure_place_arg(inner),
        TypedExprKind::Slice { value, start, end } => {
            is_pure_place_arg(value)
                && start.as_deref().is_none_or(is_pure_place_arg)
                && end.as_deref().is_none_or(is_pure_place_arg)
        }
        TypedExprKind::Binary(op, left, right) if *op != BinaryOp::Pipe => {
            is_pure_place_arg(left) && is_pure_place_arg(right)
        }
        _ => false,
    }
}

fn staying_locals_with(
    body: &TypedExpr,
    context: Option<(
        &CheckedModule,
        &[BTreeSet<call_specialization::CallbackSlot>],
    )>,
) -> BTreeSet<usize> {
    let mut candidates = BTreeSet::new();
    let mut escaping = BTreeSet::new();
    let mut pending = vec![(body, false)];
    let non_escaping_callback =
        |callee_id: usize,
         index: usize,
         argument: &TypedExpr,
         later: &[usize],
         arguments: &[&TypedExpr],
         module: &CheckedModule,
         eligible: &[BTreeSet<call_specialization::CallbackSlot>]| {
            if !matches!(argument.ty, Type::Function(..)) {
                return false;
            }
            let function = &module.functions[callee_id];
            let inline_builtin =
                call_specialization::builtin_wrapper(function).is_some_and(|instance| {
                    call_specialization::inline_builtin_callback_params(instance.builtin)
                        .contains(&index)
                });
            let eligible_callback = eligible.get(callee_id).is_some_and(|slots| {
                slots.contains(&call_specialization::CallbackSlot::direct(index))
            });
            (inline_builtin || eligible_callback)
                && !later.iter().any(|&later_idx| {
                    let arg = arguments[later_idx];
                    !is_pure_place_arg(arg) && call_specialization::may_mutate(arg, module)
                })
        };
    while let Some((expression, inspected)) = pending.pop() {
        if let TypedExprKind::Local(id) = expression.kind {
            if !inspected {
                escaping.insert(id);
            }
            continue;
        }
        if let TypedExprKind::Block { bindings, .. } = &expression.kind {
            candidates.extend(
                bindings
                    .iter()
                    .filter(|(local, _)| !local.mutable)
                    .map(|(local, _)| local.id),
            );
        }
        if let Some((module, eligible)) = context
            && let Some(sat) = call_specialization::as_saturated_direct_call(expression, module)
        {
            for (step, &param_index) in sat.eval_order.iter().enumerate() {
                let argument = sat.arguments[param_index];
                let stays = non_escaping_callback(
                    sat.function,
                    param_index,
                    argument,
                    &sat.eval_order[step + 1..],
                    &sat.arguments,
                    module,
                    eligible,
                );
                pending.push((argument, stays));
            }
            continue;
        }
        match &expression.kind {
            TypedExprKind::Length(value)
            | TypedExprKind::StringLength(value)
            | TypedExprKind::ReferenceOperand(value) => pending.push((value, true)),
            TypedExprKind::BorrowOperand(value) => pending.push((value, inspected)),
            TypedExprKind::Borrow(value, false) => pending.push((value, value.is_place())),
            TypedExprKind::Index(value, index) => {
                pending.push((value, true));
                pending.push((index, false));
            }
            TypedExprKind::ForEach(fe) => {
                pending.push((&fe.source, true));
                pending.push((&fe.body, false));
            }
            TypedExprKind::Binary(_, left, right) if left.ty.is_string() => {
                pending.push((left, true));
                pending.push((right, true));
            }
            TypedExprKind::Binary(BinaryOp::Pipe, left, right) => {
                pending.push((left, false));
                pending.push((right, false));
            }
            TypedExprKind::Call(callee, arguments) => {
                pending.push((callee, true));
                pending.extend(arguments.iter().map(|argument| (argument, false)));
            }
            _ => pending.extend(
                expression
                    .children()
                    .into_iter()
                    .map(|child| (child, false)),
            ),
        }
    }
    candidates.retain(|id| !escaping.contains(id));
    candidates
}

/// Codegen-time non-escaping array locals (PM12): includes both `let` and `let mut` bindings
/// because exclusive slices (`ref mut arr[a..b]` / `ref mut arr`) mutate elements in place without
/// moving, freeing, or replacing the array descriptor. Reassignment (`arr = ...`), bare whole-array
/// mutable borrows (`ref mut arr` as `ref mut [T]`), returns, moves, and captures mark a local as
/// escaping so it keeps heap storage without wasted stack-to-heap relocation.
pub(super) fn staying_array_locals(body: &TypedExpr, module: &CheckedModule) -> BTreeSet<usize> {
    let mut candidates = BTreeSet::new();
    let mut escaping = BTreeSet::new();
    let mut pending = vec![(body, false)];
    while let Some((expression, inspected)) = pending.pop() {
        if let TypedExprKind::Local(id) = expression.kind {
            if !inspected {
                escaping.insert(id);
            }
            continue;
        }
        if let TypedExprKind::Block { bindings, .. } = &expression.kind {
            candidates.extend(bindings.iter().map(|(local, _)| local.id));
        }
        match &expression.kind {
            TypedExprKind::Length(value)
            | TypedExprKind::StringLength(value)
            | TypedExprKind::Borrow(value, false)
            | TypedExprKind::ReferenceOperand(value) => pending.push((value, true)),
            TypedExprKind::BorrowOperand(value)
                if matches!(expression.ty, Type::Reference(_, false)) =>
            {
                pending.push((value, true));
            }
            TypedExprKind::Field(value, _) if inspected => pending.push((value, true)),
            TypedExprKind::Index(value, index) => {
                pending.push((value, true));
                pending.push((index, false));
            }
            TypedExprKind::Slice { value, start, end } => {
                let source = match &value.kind {
                    TypedExprKind::Dereference(inner)
                        if matches!(inner.kind, TypedExprKind::Borrow(_, true)) =>
                    {
                        let TypedExprKind::Borrow(target, true) = &inner.kind else {
                            unreachable!()
                        };
                        target.as_ref()
                    }
                    _ => value.as_ref(),
                };
                pending.push((source, true));
                if let Some(start) = start {
                    pending.push((start, false));
                }
                if let Some(end) = end {
                    pending.push((end, false));
                }
            }
            TypedExprKind::Assign(place, value)
                if matches!(place.kind, TypedExprKind::Index(..)) =>
            {
                let TypedExprKind::Index(target, index) = &place.kind else {
                    unreachable!()
                };
                pending.push((target, true));
                pending.push((index, false));
                pending.push((value, false));
            }
            TypedExprKind::ForEach(fe) => {
                pending.push((&fe.source, true));
                pending.push((&fe.body, false));
            }
            TypedExprKind::Call(callee, arguments) => {
                pending.push((callee, true));
                let in_place_target = matches!(
                    crate::kg::sites::called_builtin(module, callee),
                    Some(Builtin::ArrayWrite | Builtin::ArraySwap | Builtin::ArraySwapIn)
                );
                let last = arguments.len().saturating_sub(1);
                for (index, argument) in arguments.iter().enumerate() {
                    if in_place_target && index == last {
                        match &argument.kind {
                            TypedExprKind::Borrow(target, true)
                            | TypedExprKind::BorrowOperand(target) => {
                                pending.push((target, true));
                                continue;
                            }
                            _ => {}
                        }
                    }
                    pending.push((argument, false));
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                let in_place_target = match &rhs.kind {
                    TypedExprKind::Call(callee, _) => matches!(
                        crate::kg::sites::called_builtin(module, callee),
                        Some(Builtin::ArrayWrite | Builtin::ArraySwap | Builtin::ArraySwapIn)
                    ),
                    _ => false,
                };
                if in_place_target {
                    match &lhs.kind {
                        TypedExprKind::Borrow(target, true)
                        | TypedExprKind::BorrowOperand(target) => {
                            pending.push((target, true));
                            pending.push((rhs, false));
                            continue;
                        }
                        _ => {}
                    }
                }
                pending.push((lhs, false));
                pending.push((rhs, false));
            }
            _ => pending.extend(
                expression
                    .children()
                    .into_iter()
                    .map(|child| (child, false)),
            ),
        }
    }
    candidates.retain(|id| !escaping.contains(id));
    candidates
}

/// PM29 Phase 2: locals of type `Vec<T>` that never escape `body`, are never whole-reassigned,
/// and only receive statically bounded `Vec.push_mut` calls at the same loop depth where the local
/// is declared (returning `id -> max_pushes`). Any loop-deeper push, move, return, capture, whole
/// assignment, or other `ref mut` borrow disqualifies the local.
pub(crate) fn staying_vec_locals(
    body: &TypedExpr,
    module: &CheckedModule,
) -> BTreeMap<usize, usize> {
    struct State<'m> {
        module: &'m CheckedModule,
        candidates: BTreeSet<usize>,
        escaping: BTreeSet<usize>,
        declared_depth: BTreeMap<usize, usize>,
        pushes: BTreeMap<usize, usize>,
    }

    fn is_vec_push_mut(module: &CheckedModule, callee: &TypedExpr) -> bool {
        matches!(
            crate::kg::sites::called_builtin(module, callee),
            Some(Builtin::VecPushMut | Builtin::VecPushMutStd | Builtin::VecPushWithinStd)
        )
    }

    fn record_push_target(target: &TypedExpr, depth: usize, state: &mut State<'_>) -> bool {
        let inner = match &target.kind {
            TypedExprKind::Borrow(inner, true) | TypedExprKind::BorrowOperand(inner) => inner,
            _ => return false,
        };
        let TypedExprKind::Local(id) = inner.kind else {
            return false;
        };
        if state.declared_depth.get(&id).copied() == Some(depth) {
            *state.pushes.entry(id).or_default() += 1;
        } else {
            state.escaping.insert(id);
        }
        true
    }

    fn visit(expression: &TypedExpr, inspected: bool, depth: usize, state: &mut State<'_>) {
        if let TypedExprKind::Local(id) = expression.kind {
            if !inspected {
                state.escaping.insert(id);
            }
            return;
        }
        match &expression.kind {
            TypedExprKind::Block { bindings, result } => {
                for (local, init) in bindings {
                    if matches!(local.ty, Type::Vec(_)) {
                        state.candidates.insert(local.id);
                        state.declared_depth.insert(local.id, depth);
                    }
                    visit(init, false, depth, state);
                }
                visit(result, false, depth, state);
            }
            TypedExprKind::Length(value)
            | TypedExprKind::StringLength(value)
            | TypedExprKind::Borrow(value, false)
            | TypedExprKind::ReferenceOperand(value) => visit(value, true, depth, state),
            TypedExprKind::BorrowOperand(value)
                if matches!(expression.ty, Type::Reference(_, false)) =>
            {
                visit(value, true, depth, state);
            }
            TypedExprKind::Index(value, index) => {
                visit(value, true, depth, state);
                visit(index, false, depth, state);
            }
            TypedExprKind::Assign(place, value)
                if matches!(place.kind, TypedExprKind::Index(..)) =>
            {
                let TypedExprKind::Index(target, index) = &place.kind else {
                    unreachable!()
                };
                visit(target, true, depth, state);
                visit(index, false, depth, state);
                visit(value, false, depth, state);
            }
            TypedExprKind::While { condition, body } => {
                visit(condition, false, depth + 1, state);
                visit(body, false, depth + 1, state);
            }
            TypedExprKind::ForRange(fr) => {
                visit(&fr.start, false, depth, state);
                visit(&fr.finish, false, depth, state);
                visit(&fr.step, false, depth, state);
                visit(&fr.body, false, depth + 1, state);
            }
            TypedExprKind::ForEach(fe) => {
                visit(&fe.source, true, depth, state);
                visit(&fe.body, false, depth + 1, state);
            }
            TypedExprKind::Call(callee, arguments) => {
                visit(callee, true, depth, state);
                if is_vec_push_mut(state.module, callee)
                    && arguments.len() == 2
                    && record_push_target(&arguments[1], depth, state)
                {
                    visit(&arguments[0], false, depth, state);
                    return;
                }
                for argument in arguments {
                    visit(argument, false, depth, state);
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                if let TypedExprKind::Call(callee, arguments) = &rhs.kind
                    && is_vec_push_mut(state.module, callee)
                    && arguments.len() == 1
                    && record_push_target(lhs, depth, state)
                {
                    visit(callee, true, depth, state);
                    visit(&arguments[0], false, depth, state);
                    return;
                }
                visit(lhs, false, depth, state);
                visit(rhs, false, depth, state);
            }
            _ => {
                for child in expression.children() {
                    visit(child, false, depth, state);
                }
            }
        }
    }

    let mut state = State {
        module,
        candidates: BTreeSet::new(),
        escaping: BTreeSet::new(),
        declared_depth: BTreeMap::new(),
        pushes: BTreeMap::new(),
    };
    visit(body, false, 0, &mut state);
    state
        .candidates
        .into_iter()
        .filter(|id| !state.escaping.contains(id))
        .map(|id| (id, state.pushes.get(&id).copied().unwrap_or(0)))
        .collect()
}

/// The locals that keep a slot whatever their type (PB16): the root of a place that `body` borrows
/// or assigns, whose storage it names, and a local that a closure captures. A capture that is
/// read from its slot in both branches of an `if` keeps LLVM from merging the two closures into
/// one select of aggregates, through which it no longer resolves the calls of their descriptors
/// (`closure_churn` of `benchmarks/control` at `-O3`).
fn place_root_local(mut place: &TypedExpr) -> Option<usize> {
    while let TypedExprKind::Field(value, _)
    | TypedExprKind::Index(value, _)
    | TypedExprKind::UnionPayload { value, .. }
    | TypedExprKind::ListTail(value, _) = &place.kind
    {
        place = value;
    }
    match place.kind {
        TypedExprKind::Local(id) => Some(id),
        _ => None,
    }
}

pub(crate) fn addressed_locals(body: &TypedExpr) -> BTreeSet<usize> {
    let mut addressed = BTreeSet::new();
    let mut match_aliases = Vec::new();
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        if let TypedExprKind::Closure(_, captures) = &expression.kind {
            addressed.extend(captures.iter().filter_map(place_root_local));
        }
        if let TypedExprKind::Borrow(place, _)
        | TypedExprKind::BorrowOperand(place)
        | TypedExprKind::Assign(place, _) = &expression.kind
            && let Some(id) = place_root_local(place)
        {
            addressed.insert(id);
        }
        if let TypedExprKind::Match(m) = &expression.kind {
            let (local, value, arms) = (&m.local, &m.value, &m.arms);
            for arm in arms.iter().filter(|arm| arm.alternatives.len() > 1) {
                for alt in &arm.alternatives {
                    for (_, projection) in &alt.bindings {
                        if !matches!(projection.kind, TypedExprKind::Slice { .. })
                            && let Some(id) = place_root_local(projection)
                        {
                            addressed.insert(id);
                        }
                    }
                }
            }
            if let Some(root_id) = place_root_local(value) {
                match_aliases.push((local.id, root_id));
            }
        }
        pending.extend(expression.children());
    }
    while match_aliases.iter().fold(false, |changed, &(alias, root)| {
        changed | (addressed.contains(&alias) && addressed.insert(root))
    }) {}
    addressed
}

/// The functions that each function names, in id order: by a call or a function value, and, if
/// `closures` is true, by a closure too.
fn edges(module: &CheckedModule, closures: bool) -> Vec<Vec<usize>> {
    module
        .functions
        .iter()
        .map(|function| {
            let mut pending = vec![&function.body];
            let mut targets = BTreeSet::new();
            while let Some(expression) = pending.pop() {
                match expression.kind {
                    TypedExprKind::Function(FunctionRef::User(id)) => {
                        targets.insert(id);
                    }
                    TypedExprKind::Closure(id, _) if closures => {
                        targets.insert(id);
                    }
                    _ => {}
                }
                pending.extend(expression.children());
            }
            targets.into_iter().collect()
        })
        .collect()
}

/// The functions that each function names, by a call or a closure, in id order.
pub(super) fn references(module: &CheckedModule) -> Vec<Vec<usize>> {
    edges(module, true)
}

/// The strongly connected components of `graph` without using the Rust stack: the smallest node of
/// the component of each node, which does not depend on the order of the search.
fn components(graph: &[Vec<usize>]) -> Vec<usize> {
    let mut reverse = vec![Vec::new(); graph.len()];
    for (caller, edges) in graph.iter().enumerate() {
        for &callee in edges {
            reverse[callee].push(caller);
        }
    }
    let mut seen = vec![false; graph.len()];
    let mut order = Vec::new();
    for root in 0..graph.len() {
        let mut pending = vec![(root, false)];
        while let Some((id, done)) = pending.pop() {
            if done {
                order.push(id);
            } else if !std::mem::replace(&mut seen[id], true) {
                pending.push((id, true));
                pending.extend(graph[id].iter().rev().map(|&next| (next, false)));
            }
        }
    }
    seen.fill(false);
    let mut head = vec![0; graph.len()];
    for root in order.into_iter().rev() {
        if std::mem::replace(&mut seen[root], true) {
            continue;
        }
        let mut component = vec![root];
        let mut cursor = 0;
        while cursor < component.len() {
            for &caller in &reverse[component[cursor]] {
                if !std::mem::replace(&mut seen[caller], true) {
                    component.push(caller);
                }
            }
            cursor += 1;
        }
        let first = component.iter().copied().min().unwrap_or(root);
        for id in component {
            head[id] = first;
        }
    }
    head
}

/// Marks cycles, including indirect recursion through lifted closures, without using the Rust stack.
pub(super) fn recursive_functions(module: &CheckedModule) -> Vec<bool> {
    let graph = references(module);
    let component = components(&graph);
    let mut size = vec![0usize; graph.len()];
    for &head in &component {
        size[head] += 1;
    }
    (0..graph.len())
        .map(|id| size[component[id]] > 1 || graph[id].contains(&id))
        .collect()
}

/// The group of each function for guaranteed tail calls (PM09): the functions that name one another
/// by a call or a function value, which is the cycle of a mutual recursion. A closure is not a
/// name here. Two functions are in a group when they have the same number, the smallest id in it.
pub(super) fn tail_groups(module: &CheckedModule) -> Vec<usize> {
    components(&edges(module, false))
}

/// Whether a call of a function that returns `ty` can be a guaranteed tail call (PM09 D1): the
/// language type is a `bool`, a character, `unit`, or a number of at most 64 bits (an integer, an
/// `f16`, `f32`, `f64`, a `d32` or a `d64`). The type decides and not its representation, so that a
/// user can tell from the type of a function whether its calls are guaranteed: a union is not, be it
/// a tag, a pointer (a recursive union) or its payload itself (a niche), and neither is an `Rc`, an
/// `Arc`, a handle, a function value, a vector, or a value that a target may return in memory.
pub(super) fn guaranteed_result(ty: &Type) -> bool {
    match ty {
        Type::Bool | Type::Unit | Type::Char | Type::Utf8Char => true,
        Type::Integer(bits, _)
        | Type::Binary(bits)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _) => *bits <= 64,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::HandleKind;

    #[test]
    fn staying_locals_accept_reads_and_reject_moves() {
        let module = crate::analyze(
            "def use :: string -> i64\nfn use text = text.length
             def f :: i64 -> i64
             fn f n = {
                 let kept = if n > 0 then \"ab\" else \"abc\";
                 let moved = if n > 0 then \"ab\" else \"abc\";
                 kept.length + use moved
             }",
        )
        .unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        let TypedExprKind::Block { bindings, .. } = &function.body.kind else {
            panic!()
        };
        let staying = staying_locals(&function.body);
        assert!(staying.contains(&bindings[0].0.id));
        assert!(!staying.contains(&bindings[1].0.id));
    }

    #[test]
    fn staying_array_locals_allow_exclusive_slices_and_reject_reassignment_or_escape() {
        let module = crate::analyze(
            "def f :: [ubyte]
             fn f = {
                 let mut sliced: [ubyte] = Array.zero_create 16;
                 Array.write 0 1ubyte (ref mut sliced[0..<16]);
                 let mut reassigned: [ubyte] = Array.zero_create 16;
                 reassigned = Array.zero_create 16;
                 let returned: [ubyte] = Array.zero_create 16;
                 let _ = sliced[0] as i64 + reassigned.length;
                 returned
             }",
        )
        .unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        let TypedExprKind::Block { bindings, .. } = &function.body.kind else {
            panic!()
        };
        let id = |name: &str| {
            bindings
                .iter()
                .find(|(local, _)| local.name == name)
                .unwrap()
                .0
                .id
        };
        let staying = staying_array_locals(&function.body, &module);
        assert!(staying.contains(&id("sliced")));
        assert!(!staying.contains(&id("reassigned")));
        assert!(!staying.contains(&id("returned")));
    }

    #[test]
    fn recursive_functions_mark_cycles_through_lambdas() {
        let module = crate::analyze(
            "def rec f :: i64 -> i64
             fn rec f n = {
                 let next = \\i -> f (i - 1);
                 if n == 0 then 0 else next n
             }",
        )
        .unwrap();
        let recursive = recursive_functions(&module);
        let id = module
            .functions
            .iter()
            .position(|function| function.name == "f")
            .unwrap();
        assert!(recursive[id]);
        assert!(recursive.iter().filter(|&&recursive| recursive).count() >= 2);
    }

    #[test]
    fn tail_groups_are_the_cycles_of_names_and_not_of_closures() {
        let module = crate::analyze(
            "def rec even :: i64 -> bool
             def and odd :: i64 -> bool
             fn rec even n = if n == 0 then true else odd (n - 1)
             and odd n = if n == 0 then false else even (n - 1)
             def asks :: i64 -> bool
             fn asks n = even n
             def rec f :: i64 -> i64
             fn rec f n = {
                 let next = \\i -> f (i - 1);
                 if n == 0 then 0 else next n
             }",
        )
        .unwrap();
        let groups = tail_groups(&module);
        let id = |name: &str| {
            module
                .functions
                .iter()
                .position(|function| function.name == name)
                .unwrap()
        };
        // The number of a group is the smallest id in it, so it does not depend on the search.
        assert_eq!(groups[id("even")], id("even").min(id("odd")));
        assert_eq!(groups[id("odd")], groups[id("even")]);
        assert_eq!(groups[id("asks")], id("asks"));
        // `f` names itself only through the lambda that it builds: a closure is not a name, so the
        // lambda that calls `f` is no member of its group, though both are recursive.
        let lambda = module
            .functions
            .iter()
            .position(|function| function.module == "$lambda")
            .unwrap();
        assert_eq!(groups[id("f")], id("f"));
        assert_eq!(groups[lambda], lambda);
        assert!(recursive_functions(&module)[lambda]);
        assert_eq!(groups, tail_groups(&module));
    }

    #[test]
    fn guaranteed_results_are_named_by_the_language_type() {
        for ty in [
            Type::Bool,
            Type::Unit,
            Type::Char,
            Type::Utf8Char,
            Type::Integer(8, true),
            Type::Integer(64, false),
            Type::Binary(16),
            Type::Binary(32),
            Type::Binary(64),
            Type::Decimal(32),
            Type::Decimal(64),
        ] {
            assert!(guaranteed_result(&ty), "{ty:?}");
        }
        for ty in [
            Type::Integer(128, true),
            Type::Binary(128),
            Type::Decimal(128),
            Type::String,
            Type::Utf8String,
            Type::Array(Box::new(Type::Bool)),
            Type::List(Box::new(Type::Bool)),
            Type::Tuple(vec![Type::Bool, Type::Bool]),
            Type::Handle("Host.Handle".into(), HandleKind::Owned),
            Type::Shared(Box::new(Type::Bool), SharedKind::Arc),
            Type::function(vec![Type::Bool], Type::Bool),
        ] {
            assert!(!guaranteed_result(&ty), "{ty:?}");
        }
    }
}
