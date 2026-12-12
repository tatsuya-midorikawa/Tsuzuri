//! What a `const def` may take, return and contain (D11).
//!
//! Every `Type` and every `TypedExprKind` is named in the matches below, without a wildcard, so a
//! new variant has to be judged here and in the evaluator (`const_machine.rs`).

use super::*;

/// Whether the compile-time evaluator builds values of `ty` as final constants or `const def`
/// signature parameters/results: plain data held in a literal tree.
/// A record or union with a user `Drop` instance is out, because the evaluator never runs drops.
pub(super) fn value_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    types.stored_all(ty, |ty| value_part(ty, types, false))
}

/// Whether an intermediate expression inside a `const def` body may have type `ty`:
/// everything allowed by [`value_type`], plus local mutable `Vec<T>` buffers (D26) that must be
/// frozen (e.g. via `Vec.to_array`) before returning from the `const def` or `const`.
pub(super) fn body_value_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    types.stored_all(ty, |ty| value_part(ty, types, true))
}

fn value_part(ty: &Type, types: &TypeContext<'_>, allow_vec: bool) -> bool {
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
        Type::Vec(_) => allow_vec,
        Type::FixedArray(_, length) => matches!(**length, Type::Length(_)),
        Type::FixedPoint(_, scale) => matches!(**scale, Type::Length(_)),
        Type::Record(id, _) => {
            !types.records[*id].user_drop
                && !types.records[*id].opaque()
                && types.records[*id].soa_for.is_none()
        }
        Type::Union(id, _) => !types.unions[*id].user_drop,
        // A vector is built by instructions, not written as a literal.
        Type::Simd(_)
        // Collections of other shapes, handles, and values with behavior have no literal form.
        | Type::List(_)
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
pub(super) enum Position {
    /// A value that the evaluator computes.
    Value,
    /// The base of a field, element, length, tag, or borrowed read: a shared borrow of a place is read through.
    Place,
    /// An exclusive borrow (`ref mut <local-place>`) passed to a local mutating `Vec` builtin.
    MutPlace,
    /// The right-hand side of `left |> right`, which supplies one final argument to `right`.
    PipeCallee,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConstStdOp {
    StringLength,
    StringSlice,
    StringSub,
    StringDecodeAt,
    StringCharCount,
    StringChars,
    Utf8StringLength,
    Utf8StringSlice,
    Utf8StringSub,
    Utf8StringCharCount,
    Utf8StringChars,
    Utf8StringValidUpTo,
    UnicodePropertyRanges,
}

impl ConstStdOp {
    pub(super) fn arity(self) -> usize {
        match self {
            Self::StringLength
            | Self::StringCharCount
            | Self::StringChars
            | Self::Utf8StringLength
            | Self::Utf8StringCharCount
            | Self::Utf8StringChars
            | Self::Utf8StringValidUpTo
            | Self::UnicodePropertyRanges => 1,
            Self::StringDecodeAt => 2,
            Self::StringSlice | Self::StringSub | Self::Utf8StringSlice | Self::Utf8StringSub => 3,
        }
    }
}

pub(super) fn const_std_op(function: &CheckedFunction) -> Option<ConstStdOp> {
    if function.origin.module != ModuleOrigin::Std {
        return None;
    }
    match (function.module.as_str(), function.name.as_str()) {
        ("String", "length") => Some(ConstStdOp::StringLength),
        ("String", "slice") => Some(ConstStdOp::StringSlice),
        ("String", "sub") => Some(ConstStdOp::StringSub),
        ("String", "decode_at") => Some(ConstStdOp::StringDecodeAt),
        ("String", "char_count") => Some(ConstStdOp::StringCharCount),
        ("String", "chars") => Some(ConstStdOp::StringChars),
        ("Utf8String", "length") => Some(ConstStdOp::Utf8StringLength),
        ("Utf8String", "slice") => Some(ConstStdOp::Utf8StringSlice),
        ("Utf8String", "sub") => Some(ConstStdOp::Utf8StringSub),
        ("Utf8String", "char_count") => Some(ConstStdOp::Utf8StringCharCount),
        ("Utf8String", "chars") => Some(ConstStdOp::Utf8StringChars),
        ("Utf8String", "valid_up_to") => Some(ConstStdOp::Utf8StringValidUpTo),
        ("Unicode", "property_ranges") => Some(ConstStdOp::UnicodePropertyRanges),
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
            | Builtin::IntSelect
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
            // D26: character, string, Unicode table, and local Vec builtins.
            | Builtin::CharToU16
            | Builtin::CharOfU16
            | Builtin::Utf8CharToU32
            | Builtin::Utf8CharOfU32
            | Builtin::Utf8CharOfU32Unchecked
            | Builtin::CloneString
            | Builtin::CloneUtf8String
            | Builtin::StringFromUtf8
            | Builtin::Utf8StringFromString
            | Builtin::StringIsWellFormed
            | Builtin::StringToWellFormed
            | Builtin::StringToCodeUnits
            | Builtin::StringFromCodeUnits
            | Builtin::StringCompare
            | Builtin::StringFindFrom
            | Builtin::StringRfind
            | Builtin::StringSplitSingle
            | Builtin::StringReplaceSingle
            | Builtin::Utf8StringToBytes
            | Builtin::Utf8StringFromBytes
            | Builtin::Utf8StringAsBytes
            | Builtin::Utf8StringIsValid
            | Builtin::Utf8StringFromSlice
            | Builtin::Utf8StringFromSliceLossy
            | Builtin::StringFromUtf8Lossy
            | Builtin::Utf8StringValidateDetail
            | Builtin::Utf8StringFromValidSlice
            | Builtin::Utf8StringFromValidBytes
            | Builtin::StringTryFromUtf8Slice
            | Builtin::Utf8StringDecodeAt
            | Builtin::Utf8StringCompare
            | Builtin::UnicodeTableLength
            | Builtin::UnicodeTableEntry
            | Builtin::VecEmpty
            | Builtin::VecWithCapacity
            | Builtin::VecLength
            | Builtin::VecCapacity
            | Builtin::VecIsEmpty
            | Builtin::VecPush
            | Builtin::VecPushMut
            | Builtin::VecPop
            | Builtin::VecReserve
            | Builtin::VecTruncate
            | Builtin::VecClear
            | Builtin::VecSet
            | Builtin::VecSwap
            | Builtin::VecGet
            | Builtin::VecClone
            | Builtin::VecOfArray
            | Builtin::VecToArray
            | Builtin::VecIntoArray
            | Builtin::VecSetCapacity
            | Builtin::VecInsert
            | Builtin::VecSplice
            | Builtin::VecExtendSlice
            | Builtin::VecInsertSlice
            | Builtin::VecAsSlice
    )
}

pub(super) fn builtin_arg_position(builtin: Builtin, index: usize) -> Position {
    use Builtin::*;
    match (builtin, index) {
        (VecPushMut, 1) | (VecExtendSlice, 1) | (VecInsertSlice, 2) => Position::MutPlace,
        (
            VecLength
            | VecCapacity
            | VecIsEmpty
            | VecClone
            | VecAsSlice
            | VecExtendSlice
            | CloneString
            | CloneUtf8String
            | StringFromUtf8
            | Utf8StringFromString
            | StringIsWellFormed
            | StringToWellFormed
            | Utf8StringAsBytes
            | Utf8StringIsValid
            | Utf8StringFromSlice
            | Utf8StringFromSliceLossy
            | StringFromUtf8Lossy
            | StringTryFromUtf8Slice
            | StringCompare
            | StringRfind
            | StringSplitSingle
            | StringReplaceSingle
            | Utf8StringCompare,
            0,
        )
        | (
            VecGet | VecInsertSlice | Utf8StringDecodeAt | StringCompare | StringFindFrom
            | StringRfind | StringSplitSingle | StringReplaceSingle | Utf8StringCompare,
            1,
        )
        | (
            Utf8StringFromValidSlice
            | Utf8StringValidateDetail
            | StringFindFrom
            | StringReplaceSingle,
            2,
        ) => Position::Place,
        _ => Position::Value,
    }
}

pub(super) fn is_mutating_vec_builtin(builtin: Builtin) -> bool {
    matches!(
        builtin,
        Builtin::VecPushMut | Builtin::VecExtendSlice | Builtin::VecInsertSlice
    )
}

pub(super) fn is_borrowed_vec_read_builtin(builtin: Builtin) -> bool {
    matches!(
        builtin,
        Builtin::VecLength
            | Builtin::VecCapacity
            | Builtin::VecIsEmpty
            | Builtin::VecGet
            | Builtin::VecClone
            | Builtin::VecAsSlice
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
        K::Lambda(lam) if !lam.owned && lam.parameters.len() == 1 => {
            pending.push((&lam.body, Position::Value))
        }
        K::Function(FunctionRef::User(callee))
            if const_functions.contains(callee) && functions[*callee].parameters.len() == 1 => {}
        K::Function(FunctionRef::Builtin(instance))
            if is_const_builtin(instance.builtin)
                && instance.builtin != Builtin::FixedArrayInit
                && instance.builtin.scheme().parameters.len() == 1
                && builtin_arg_position(instance.builtin, 0) == Position::Value => {}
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

fn pipe_left_position(right: &TypedExpr, functions: &[CheckedFunction]) -> Position {
    use TypedExprKind as K;
    match &right.kind {
        K::Function(FunctionRef::User(callee_id)) => {
            if let Some(op) = const_std_op(&functions[*callee_id])
                && op.arity() == 1
            {
                return Position::Place;
            }
        }
        K::Function(FunctionRef::Builtin(instance)) => {
            if is_const_builtin(instance.builtin) && instance.builtin.scheme().parameters.len() == 1
            {
                return builtin_arg_position(instance.builtin, 0);
            }
        }
        K::Call(callee, pre_args) => match &callee.kind {
            K::Function(FunctionRef::User(callee_id))
                if const_std_op(&functions[*callee_id])
                    .is_some_and(|op| pre_args.len() + 1 == op.arity()) =>
            {
                return Position::Place;
            }
            K::Function(FunctionRef::Builtin(instance))
                if is_const_builtin(instance.builtin)
                    && pre_args.len() + 1 == instance.builtin.scheme().parameters.len() =>
            {
                return builtin_arg_position(instance.builtin, pre_args.len());
            }
            _ => {}
        },
        _ => {}
    }
    Position::Value
}

fn validate_local_place_chain<'a>(
    target: &'a TypedExpr,
    pending: &mut Vec<(&'a TypedExpr, Position)>,
) -> Result<(), Diagnostic> {
    use TypedExprKind as K;
    let mut current = target;
    let mut indices = Vec::new();
    loop {
        match &current.kind {
            K::Local(_) => break,
            K::Field(base, _) if matches!(base.ty, Type::Record(..) | Type::Tuple(_)) => {
                current = base;
            }
            K::Index(base, index)
                if matches!(
                    base.ty,
                    Type::Array(_) | Type::FixedArray(..) | Type::Vec(_)
                ) =>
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
    for index in indices {
        pending.push((index, Position::Value));
    }
    pending.push((current, Position::Value));
    Ok(())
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
        if position == Position::MutPlace {
            if let K::Borrow(place, true) = &expression.kind {
                validate_local_place_chain(place, &mut pending)?;
                continue;
            }
            return Err(failure(
                DiagnosticKind::ConstAssignmentTarget,
                span,
                "a const def mutates only a 'let mut' variable or its fields and elements",
            ));
        }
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
                    if const_std_op(&functions[*callee_id]).is_some() =>
                {
                    let op = const_std_op(&functions[*callee_id]).unwrap();
                    if op.arity() != 1 {
                        return Err(partial(span));
                    }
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
                        if const_std_op(&functions[*callee_id]).is_some() =>
                    {
                        let op = const_std_op(&functions[*callee_id]).unwrap();
                        if pre_args.len() + 1 != op.arity() {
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
                        for (index, argument) in pre_args.iter().enumerate().rev() {
                            pending.push((argument, builtin_arg_position(instance.builtin, index)));
                        }
                    }
                    K::Method(..) => {
                        return Err(failure(
                            DiagnosticKind::ConstCalleeNotConst,
                            span,
                            "a type class method is not a const def; compute the value at runtime",
                        ));
                    }
                    _ => {
                        return Err(failure(
                            DiagnosticKind::ConstCalleeNotConst,
                            span,
                            "only a const def can be called in a const def; mark the callee 'const def' or compute the value at runtime",
                        ));
                    }
                },
                K::Method(..) => {
                    return Err(failure(
                        DiagnosticKind::ConstCalleeNotConst,
                        span,
                        "a type class method is not a const def; compute the value at runtime",
                    ));
                }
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
            | K::ConstParam(_)
            | K::String(_)
            | K::ByteString(_)
            | K::Bool(_)
            | K::Unit
            | K::Local(_) => {}
            K::Break | K::Continue => {}
            K::Return(value) => pending.push((value, Position::Value)),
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
                let packed_cast = match (&value.ty, &expression.ty) {
                    (Type::Record(id, _), u) | (u, Type::Record(id, _)) => types.records[*id]
                        .packed
                        .as_ref()
                        .is_some_and(|packed| packed.backing_type() == *u),
                    _ => false,
                };
                if value.ty != expression.ty
                    && !packed_cast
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
            K::Dereference(value) if value.ty.is_descriptor_ref() && !value.ty.is_view() => {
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
                    let left_pos = pipe_left_position(right, functions);
                    pending.push((right, Position::PipeCallee));
                    pending.push((left, left_pos));
                }
            }
            K::Binary(op, left, right) => {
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
                    Type::Array(ref elem)
                        if **elem == Type::Integer(8, false)
                            && matches!(op, BinaryOp::Equal | BinaryOp::NotEqual)
                            && (matches!(left.kind, K::ByteString(_))
                                || matches!(right.kind, K::ByteString(_))) => {}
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
            K::ForRange(fr) => {
                for child in [&fr.body, &fr.finish, &fr.step, &fr.start] {
                    pending.push((child, Position::Value));
                }
            }
            K::ForEach(fe) => {
                let (source, body) = (&fe.source, &fe.body);
                if !matches!(
                    source.ty,
                    Type::Array(_) | Type::Vec(_) | Type::String | Type::Utf8String
                ) {
                    return Err(failure(
                        DiagnosticKind::ConstForLoopForm,
                        source.span,
                        "a for loop in a const def enumerates an array, a Vec, a string, or a utf8string, or counts a range; move other loops to a runtime def",
                    ));
                }
                pending.push((body, Position::Value));
                pending.push((source, Position::Value));
            }
            K::Assign(target, value) => {
                pending.push((value, Position::Value));
                validate_local_place_chain(target, &mut pending)?;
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
                    if const_std_op(&functions[*callee_id]).is_some() =>
                {
                    let op = const_std_op(&functions[*callee_id]).unwrap();
                    if arguments.len() != op.arity() {
                        return Err(partial(span));
                    }
                    let last = arguments.len() - 1;
                    pending.push((&arguments[last], Position::Place));
                    for argument in arguments[..last].iter().rev() {
                        pending.push((argument, Position::Value));
                    }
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
                    } else if instance.builtin == Builtin::VecEmpty {
                        if !arguments.is_empty() {
                            return Err(partial(span));
                        }
                    } else {
                        if arguments.len() != instance.builtin.scheme().parameters.len() {
                            return Err(partial(span));
                        }
                        for (index, argument) in arguments.iter().enumerate().rev() {
                            pending.push((argument, builtin_arg_position(instance.builtin, index)));
                        }
                    }
                }
                K::Method(..) => {
                    return Err(failure(
                        DiagnosticKind::ConstCalleeNotConst,
                        span,
                        "a type class method is not a const def; compute the value at runtime",
                    ));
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
        // What every accepted expression yields is plain data or a local `Vec<T>` (which must be
        // frozen before returning from the `const def`). A borrow of a place or a shared slice is
        // read through, so its reference type is not a standalone value.
        let shared_slice = !expression.ty.is_view()
            && (expression
                .ty
                .slice_element()
                .is_some_and(|element| value_type(element, types))
                || matches!(
                    &expression.ty,
                    Type::Reference(inner, false) if **inner == Type::Utf8String
                ));
        let read_through = matches!(
            expression.kind,
            K::Borrow(..) | K::BorrowOperand(_) | K::Dereference(_) | K::ReferenceOperand(_)
        ) || (shared_slice
            && matches!(
                expression.kind,
                K::Slice { .. } | K::Local(_) | K::Call(..) | K::Binary(BinaryOp::Pipe, ..)
            ));
        if !read_through
            && !*cache
                .entry(&expression.ty)
                .or_insert_with(|| body_value_type(&expression.ty, types))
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
