//! What a `const def` may take, return and contain (D11).
//!
//! Every `Type` and every `TypedExprKind` is named in the matches below, without a wildcard, so a
//! new variant has to be judged here and in the evaluator (`const_machine.rs`).

use super::*;

/// Whether the compile-time evaluator builds values of `ty`: plain data held in a literal tree.
/// A record or union with a user `Drop` instance is out, because the evaluator never runs drops.
pub(super) fn value_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    types.stored_all(ty, |ty| value_part(ty, types))
}

fn value_part(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Integer(..)
        | Type::Binary(_)
        | Type::Decimal(_)
        | Type::Rational(_)
        | Type::Bool
        | Type::Unit
        | Type::Char
        | Type::Utf8Char
        | Type::String
        | Type::Utf8String
        | Type::Array(_)
        | Type::Tuple(_) => true,
        Type::FixedArray(_, length) => matches!(**length, Type::Length(_)),
        Type::FixedPoint(_, scale) => matches!(**scale, Type::Length(_)),
        Type::Record(id, _) => !types.records[*id].user_drop && !types.records[*id].opaque(),
        Type::Union(id, _) => !types.unions[*id].user_drop,
        // A vector is built by instructions, not written as a literal.
        Type::Simd(_)
        // Collections of other shapes, handles, and values with behavior have no literal form.
        | Type::List(_)
        | Type::Vec(_)
        | Type::Once(_)
        | Type::Handle(..)
        | Type::FnPtr(_)
        | Type::Function(..)
        | Type::Reference(..)
        | Type::Dyn(_)
        | Type::Shared(..)
        // Never the type of a value, or not settled in a concrete signature.
        | Type::ArrayView(_)
        | Type::Length(_)
        | Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => false,
    }
}

/// A `const def` has a concrete signature of plain values.
pub(in super::super) fn check_signature(
    function: &FunctionDecl,
    signature: &Signature,
    variables: &[String],
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    if !variables.is_empty() || !function.constraints.is_empty() {
        return Err(failure(
            DiagnosticKind::ConstSignatureInvalid,
            function.name.span,
            "a const def must have a concrete signature; remove type variables and constraints",
        ));
    }
    if let Some(ty) = signature
        .parameters
        .iter()
        .chain([&signature.result])
        .find(|ty| !value_type(ty, types))
    {
        return Err(failure(
            DiagnosticKind::ConstSignatureInvalid,
            function.name.span,
            format!(
                "const def parameters and results must be plain values; '{}' is not one, so remove functions, references, lists, and std collections",
                ty.display(types)
            ),
        ));
    }
    Ok(())
}

/// The part of an expression that decides how its children are judged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    /// A value that the evaluator computes.
    Value,
    /// The base of a field, element, length, or tag read: a borrow of a place is read through.
    Place,
    /// The right-hand side of `left |> right`, which supplies one final argument to `right`.
    PipeCallee,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConstStdStringOp {
    StringSlice,
    StringSub,
    Utf8StringSlice,
    Utf8StringSub,
}

pub(super) fn const_std_string_op(function: &CheckedFunction) -> Option<ConstStdStringOp> {
    if function.origin.module != ModuleOrigin::Std {
        return None;
    }
    match (function.module.as_str(), function.name.as_str()) {
        ("String", "slice") => Some(ConstStdStringOp::StringSlice),
        ("String", "sub") => Some(ConstStdStringOp::StringSub),
        ("Utf8String", "slice") => Some(ConstStdStringOp::Utf8StringSlice),
        ("Utf8String", "sub") => Some(ConstStdStringOp::Utf8StringSub),
        _ => None,
    }
}

pub(super) fn is_const_builtin(builtin: Builtin) -> bool {
    matches!(
        builtin,
        Builtin::Not
            | Builtin::BoolLikely
            | Builtin::BoolUnlikely
            | Builtin::FixedArrayInit
            | Builtin::IntMin
            | Builtin::IntMax
            | Builtin::IntClamp
            | Builtin::IntAbs
            | Builtin::IntUnsignedAbs
            | Builtin::IntAbsDiff
            | Builtin::IntCountOnes
            | Builtin::IntLeadingZeros
            | Builtin::IntTrailingZeros
            | Builtin::IntRotateLeft
            | Builtin::IntRotateRight
            | Builtin::IntSwapBytes
            | Builtin::IntReverseBits
            | Builtin::IntIsPowerOfTwo
            | Builtin::IntCheckedAdd
            | Builtin::IntCheckedSub
            | Builtin::IntCheckedMul
            | Builtin::IntCheckedDiv
            | Builtin::IntCheckedRem
            | Builtin::IntCheckedNeg
            | Builtin::IntSaturatingAdd
            | Builtin::IntSaturatingSub
            | Builtin::IntSaturatingMul
            | Builtin::IntWrappingPow
            | Builtin::IntWrappingAdd
            | Builtin::IntWrappingSub
            | Builtin::IntWrappingMul
            | Builtin::IntWrappingNeg
            | Builtin::IntCheckedPow
            | Builtin::IntWideningMul
            | Builtin::IntGcd
            | Builtin::IntLcm
            | Builtin::IntCheckedGcd
            | Builtin::IntCheckedLcm
            | Builtin::IntDivFloor
            | Builtin::IntRemFloor
    )
}

pub(super) fn peel_callable_cast(mut expression: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Cast(inner) = &expression.kind
        && inner.ty.function_purity().is_some()
    {
        expression = inner;
    }
    expression
}

fn rejected(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstOperationNotAllowed,
        span,
        "this operation is not allowed in a const def; move it to a runtime def",
    )
}

pub(super) fn not_const_def(span: Span, name: &str) -> Diagnostic {
    failure(
        DiagnosticKind::ConstCalleeNotConst,
        span,
        format!("'{name}' is not a const def; mark it 'const def' or compute the value at runtime"),
    )
}

fn partial(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstPartialApplication,
        span,
        "a const def must be fully applied in const evaluation; pass all arguments",
    )
}

fn operator_on_aggregate(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstAggregateOperator,
        span,
        "an operator on a record, tuple, array, or union is not allowed in a const def; apply it to their fields",
    )
}

fn validate_initializer<'a>(
    initializer: &'a TypedExpr,
    form: &str,
    functions: &'a [CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
    pending: &mut Vec<(&'a TypedExpr, Position)>,
) -> Result<(), Diagnostic> {
    use TypedExprKind as K;
    let peeled = peel_callable_cast(initializer);
    match &peeled.kind {
        K::Lambda {
            parameters,
            owned: false,
            body,
            ..
        } if parameters.len() == 1 => pending.push((body, Position::Value)),
        K::Function(FunctionRef::User(callee))
            if const_functions.contains(callee) && functions[*callee].parameters.len() == 1 => {}
        K::Function(FunctionRef::Builtin(instance))
            if is_const_builtin(instance.builtin)
                && instance.builtin != Builtin::FixedArrayInit
                && instance.builtin.scheme().parameters.len() == 1 => {}
        K::Function(FunctionRef::User(callee)) if !constants.contains(callee) => {
            return Err(if const_functions.contains(callee) {
                partial(initializer.span)
            } else {
                not_const_def(initializer.span, &functions[*callee].name)
            });
        }
        K::Function(FunctionRef::Builtin(instance)) => {
            return Err(if is_const_builtin(instance.builtin) {
                partial(initializer.span)
            } else {
                not_const_def(initializer.span, instance.builtin.name())
            });
        }
        _ => {
            return Err(failure(
                DiagnosticKind::ConstNewCollectionForm,
                initializer.span,
                format!("{form} in a const def takes a lambda or a const def of one parameter"),
            ));
        }
    }
    Ok(())
}

fn is_fixed_array_init_callee(expression: &TypedExpr) -> bool {
    matches!(
        &peel_callable_cast(expression).kind,
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::FixedArrayInit
    )
}

fn pipe_takes_borrowed_text(right: &TypedExpr, functions: &[CheckedFunction]) -> bool {
    if let TypedExprKind::Call(callee, pre_args) = &right.kind
        && pre_args.len() == 2
        && let TypedExprKind::Function(FunctionRef::User(callee_id)) = callee.kind
    {
        return const_std_string_op(&functions[callee_id]).is_some();
    }
    false
}

/// Checks the body of the `const def` `id` before anything is evaluated, so that a function that
/// no constant calls is judged too. The first rejected expression in source order is reported.
pub(super) fn validate_function(
    id: usize,
    functions: &[CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    validate_expr(
        &functions[id].body,
        functions,
        constants,
        const_functions,
        types,
    )
}

pub(super) fn validate_expr(
    root: &TypedExpr,
    functions: &[CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    use TypedExprKind as K;
    let mut cache: BTreeMap<&Type, bool> = BTreeMap::new();
    let mut pending = vec![(root, Position::Value)];
    while let Some((expression, position)) = pending.pop() {
        let span = expression.span;
        if position == Position::PipeCallee {
            match &expression.kind {
                K::CaseConstructor { .. } => {}
                K::Function(FunctionRef::User(callee_id))
                    if const_functions.contains(callee_id) =>
                {
                    if functions[*callee_id].parameters.len() != 1 {
                        return Err(partial(span));
                    }
                }
                K::Function(FunctionRef::User(callee_id))
                    if const_std_string_op(&functions[*callee_id]).is_some() =>
                {
                    return Err(partial(span));
                }
                K::Function(FunctionRef::User(callee_id)) | K::GenericFunction(callee_id, _) => {
                    return Err(not_const_def(span, &functions[*callee_id].name));
                }
                K::Function(FunctionRef::Builtin(instance)) => {
                    if !is_const_builtin(instance.builtin) {
                        return Err(not_const_def(span, instance.builtin.name()));
                    }
                    if instance.builtin.scheme().parameters.len() != 1 {
                        return Err(partial(span));
                    }
                }
                K::Call(callee, pre_args) => match &callee.kind {
                    K::Function(FunctionRef::User(callee_id))
                        if const_functions.contains(callee_id) =>
                    {
                        if pre_args.len() + 1 != functions[*callee_id].parameters.len() {
                            return Err(partial(span));
                        }
                        for argument in pre_args.iter().rev() {
                            pending.push((argument, Position::Value));
                        }
                    }
                    K::Function(FunctionRef::User(callee_id))
                        if const_std_string_op(&functions[*callee_id]).is_some() =>
                    {
                        if pre_args.len() + 1 != 3 {
                            return Err(partial(span));
                        }
                        for argument in pre_args.iter().rev() {
                            pending.push((argument, Position::Value));
                        }
                    }
                    K::Function(FunctionRef::User(callee_id))
                    | K::GenericFunction(callee_id, _) => {
                        return Err(not_const_def(span, &functions[*callee_id].name));
                    }
                    K::Function(FunctionRef::Builtin(instance)) => {
                        if !is_const_builtin(instance.builtin) {
                            return Err(not_const_def(span, instance.builtin.name()));
                        }
                        if instance.builtin == Builtin::FixedArrayInit
                            || pre_args.len() + 1 != instance.builtin.scheme().parameters.len()
                        {
                            return Err(partial(span));
                        }
                        for argument in pre_args.iter().rev() {
                            pending.push((argument, Position::Value));
                        }
                    }
                    _ => {
                        return Err(failure(
                            DiagnosticKind::ConstCalleeNotConst,
                            span,
                            "only a const def can be called in a const def; mark the callee 'const def' or compute the value at runtime",
                        ));
                    }
                },
                _ => {
                    return Err(failure(
                        DiagnosticKind::ConstCalleeNotConst,
                        span,
                        "only a const def can be called in a const def; mark the callee 'const def' or compute the value at runtime",
                    ));
                }
            }
            continue;
        }
        let reading = position == Position::Place;
        match &expression.kind {
            K::Int(_)
            | K::Float(_)
            | K::Rational(_)
            | K::GenericInteger(..)
            | K::GenericFloat(_)
            | K::String(_)
            | K::Bool(_)
            | K::Unit
            | K::Local(_) => {}
            K::Break | K::Continue => {}
            K::NewLiteral(value)
            | K::Construct {
                payload: Some(value),
                ..
            } => pending.push((value, Position::Value)),
            K::Unary(_, value) => {
                if !matches!(
                    value.ty,
                    Type::Integer(..)
                        | Type::Binary(_)
                        | Type::Decimal(_)
                        | Type::FixedPoint(..)
                        | Type::Rational(_)
                        | Type::Bool
                ) {
                    return Err(operator_on_aggregate(span));
                }
                pending.push((value, Position::Value));
            }
            K::SaturatingIndex(value) => pending.push((value, Position::Value)),
            K::Cast(value) => {
                let float_or_int = |ty: &Type| matches!(ty, Type::Integer(..) | Type::Binary(_));
                let fixed_or_int =
                    |ty: &Type| matches!(ty, Type::Integer(..) | Type::FixedPoint(..));
                let rat_or_int = |ty: &Type| {
                    matches!(
                        ty,
                        Type::Integer(..) | Type::FixedPoint(..) | Type::Rational(_)
                    )
                };
                if value.ty != expression.ty
                    && !((float_or_int(&value.ty) && float_or_int(&expression.ty))
                        || (fixed_or_int(&value.ty) && fixed_or_int(&expression.ty))
                        || (rat_or_int(&value.ty) && rat_or_int(&expression.ty)))
                {
                    return Err(failure(
                        DiagnosticKind::ConstUnsupportedOperation,
                        span,
                        "this const cast is unsupported; keep the conversion in runtime code",
                    ));
                }
                pending.push((value, Position::Value));
            }
            K::Construct { payload: None, .. } => {}
            K::Field(value, _)
            | K::Length(value)
            | K::StringLength(value)
            | K::UnionTag(value)
            | K::UnionPayload { value, .. }
            | K::BorrowOperand(value)
            | K::ReferenceOperand(value) => pending.push((value, Position::Place)),
            K::Dereference(value) if value.ty.slice_element().is_some() && !value.ty.is_view() => {
                pending.push((value, Position::Place));
            }
            K::Borrow(value, false) | K::Dereference(value) => {
                if !reading {
                    return Err(failure(
                        DiagnosticKind::ConstBorrowNotAllowed,
                        span,
                        "a borrow is not allowed in a const def; read the value directly",
                    ));
                }
                pending.push((value, Position::Place));
            }
            K::Slice { value, start, end } => {
                let Some(element) = expression.ty.slice_element() else {
                    return Err(rejected(span));
                };
                if expression.ty.is_view() || !value_type(element, types) {
                    return Err(rejected(span));
                }
                if let Some(end) = end {
                    pending.push((end, Position::Value));
                }
                if let Some(start) = start {
                    pending.push((start, Position::Value));
                }
                pending.push((value, Position::Place));
            }
            K::Index(value, index) => {
                pending.push((index, Position::Value));
                pending.push((value, Position::Place));
            }
            K::Binary(BinaryOp::Pipe, left, right) => {
                if is_fixed_array_init_callee(right) {
                    validate_initializer(
                        left,
                        "FixedArray.init",
                        functions,
                        constants,
                        const_functions,
                        &mut pending,
                    )?;
                } else {
                    let left_pos = if pipe_takes_borrowed_text(right, functions) {
                        Position::Place
                    } else {
                        Position::Value
                    };
                    pending.push((right, Position::PipeCallee));
                    pending.push((left, left_pos));
                }
            }
            K::Binary(_, left, right) => {
                match left.ty {
                    Type::Decimal(_) => {
                        return Err(failure(
                            DiagnosticKind::ConstUnsupportedOperation,
                            span,
                            "this const arithmetic is unsupported; keep decimal arithmetic and overloaded operations in runtime code",
                        ));
                    }
                    Type::Integer(..)
                    | Type::Binary(_)
                    | Type::FixedPoint(..)
                    | Type::Rational(_)
                    | Type::Bool
                    | Type::Unit
                    | Type::Char
                    | Type::Utf8Char
                    | Type::String
                    | Type::Utf8String => {}
                    _ => return Err(operator_on_aggregate(span)),
                }
                pending.push((right, Position::Value));
                pending.push((left, Position::Value));
            }
            K::Block { .. }
            | K::Match { .. }
            | K::If { .. }
            | K::While { .. }
            | K::Record(_)
            | K::RecordUpdate { .. }
            | K::Tuple(_)
            | K::Array(_) => {
                for child in expression.children().into_iter().rev() {
                    pending.push((child, Position::Value));
                }
            }
            K::ForRange {
                start,
                step,
                finish,
                body,
                ..
            } => {
                for child in [body, finish, step, start] {
                    pending.push((child, Position::Value));
                }
            }
            K::ForEach { source, body, .. } => {
                if !matches!(source.ty, Type::Array(_) | Type::String | Type::Utf8String) {
                    return Err(failure(
                        DiagnosticKind::ConstForLoopForm,
                        source.span,
                        "a for loop in a const def enumerates an array, a string, or a utf8string, or counts a range; move other loops to a runtime def",
                    ));
                }
                pending.push((body, Position::Value));
                pending.push((source, Position::Value));
            }
            K::Assign(target, value) => {
                let mut current = target.as_ref();
                let mut indices = Vec::new();
                loop {
                    match &current.kind {
                        K::Local(_) => break,
                        K::Field(base, _)
                            if matches!(base.ty, Type::Record(..) | Type::Tuple(_)) =>
                        {
                            current = base;
                        }
                        K::Index(base, index)
                            if matches!(base.ty, Type::Array(_) | Type::FixedArray(..)) =>
                        {
                            indices.push(index.as_ref());
                            current = base;
                        }
                        _ => {
                            return Err(failure(
                                DiagnosticKind::ConstAssignmentTarget,
                                target.span,
                                "a const def assigns only to a 'let mut' variable or its fields and elements",
                            ));
                        }
                    }
                }
                pending.push((value, Position::Value));
                for index in indices {
                    pending.push((index, Position::Value));
                }
                pending.push((current, Position::Value));
            }
            K::NewArray(length, initializer) => {
                validate_initializer(
                    initializer,
                    "new [T](n, f)",
                    functions,
                    constants,
                    const_functions,
                    &mut pending,
                )?;
                pending.push((length, Position::Value));
            }
            K::Call(callee, arguments) => match &callee.kind {
                K::Function(FunctionRef::User(callee_id)) if constants.contains(callee_id) => {}
                K::Function(FunctionRef::User(callee_id))
                    if const_functions.contains(callee_id) =>
                {
                    if arguments.len() != functions[*callee_id].parameters.len() {
                        return Err(partial(span));
                    }
                    for argument in arguments.iter().rev() {
                        pending.push((argument, Position::Value));
                    }
                }
                K::Function(FunctionRef::User(callee_id))
                    if const_std_string_op(&functions[*callee_id]).is_some() =>
                {
                    if arguments.len() != 3 {
                        return Err(partial(span));
                    }
                    pending.push((&arguments[2], Position::Place));
                    pending.push((&arguments[1], Position::Value));
                    pending.push((&arguments[0], Position::Value));
                }
                K::Function(FunctionRef::User(callee_id)) | K::GenericFunction(callee_id, _) => {
                    return Err(not_const_def(span, &functions[*callee_id].name));
                }
                K::Function(FunctionRef::Builtin(instance)) => {
                    if !is_const_builtin(instance.builtin) {
                        return Err(not_const_def(span, instance.builtin.name()));
                    }
                    if instance.builtin == Builtin::FixedArrayInit {
                        if arguments.len() != 1 {
                            return Err(partial(span));
                        }
                        validate_initializer(
                            &arguments[0],
                            "FixedArray.init",
                            functions,
                            constants,
                            const_functions,
                            &mut pending,
                        )?;
                    } else {
                        if arguments.len() != instance.builtin.scheme().parameters.len() {
                            return Err(partial(span));
                        }
                        for argument in arguments.iter().rev() {
                            pending.push((argument, Position::Value));
                        }
                    }
                }
                _ => {
                    return Err(failure(
                        DiagnosticKind::ConstCalleeNotConst,
                        span,
                        "only a const def can be called in a const def; mark the callee 'const def' or compute the value at runtime",
                    ));
                }
            },
            K::Function(_) => return Err(partial(span)),
            K::Lambda { .. } | K::Closure(..) => {
                return Err(failure(
                    DiagnosticKind::ConstFunctionValue,
                    span,
                    "a function value is not allowed in a const def; only new [T](n, f) and FixedArray.init take one",
                ));
            }
            K::Checked(_) => {
                return Err(failure(
                    DiagnosticKind::ConstCheckedOperation,
                    span,
                    "an '@checked' operation raises an exception that has no compile-time form; use wrapping arithmetic in a const def",
                ));
            }
            K::StructuralCompare(..) => {
                return Err(failure(
                    DiagnosticKind::ConstAggregateOperator,
                    span,
                    "comparing records, tuples, and arrays as a whole is not allowed in a const def; compare their fields",
                ));
            }
            K::Error
            | K::GenericFunction(..)
            | K::Method(..)
            | K::TypeFunction { .. }
            | K::HostCall(..)
            | K::RoutineGo(_)
            | K::SelectWait(_)
            | K::Parallel(..)
            | K::StructuralHash(_)
            | K::StructuralDisplay(_)
            | K::Interpolated(_)
            | K::List(_)
            | K::ListTail(..)
            | K::NewList(..)
            | K::FromEnd { .. }
            | K::Borrow(_, true)
            | K::CaseConstructor { .. }
            | K::Try(_)
            | K::RaisedException
            | K::Reraise
            | K::DynDispatch { .. }
            | K::Static(_) => return Err(rejected(span)),
        }
        // What every accepted expression yields is plain data. A borrow of a place or a shared
        // slice is read through, so its reference type is not a standalone value.
        let shared_slice = !expression.ty.is_view()
            && expression
                .ty
                .slice_element()
                .is_some_and(|element| value_type(element, types));
        let read_through = matches!(
            expression.kind,
            K::Borrow(..) | K::BorrowOperand(_) | K::Dereference(_) | K::ReferenceOperand(_)
        ) || (shared_slice
            && matches!(expression.kind, K::Slice { .. } | K::Local(_)));
        if !read_through
            && !*cache
                .entry(&expression.ty)
                .or_insert_with(|| value_type(&expression.ty, types))
        {
            return Err(failure(
                DiagnosticKind::ConstUnbuildableType,
                span,
                format!(
                    "a value of type '{}' cannot be built in a const def; use plain values",
                    expression.ty.display(types)
                ),
            ));
        }
    }
    Ok(())
}
