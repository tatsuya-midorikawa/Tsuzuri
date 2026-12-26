use super::*;

/// any type argument (also one that no field stores, as `Anchor<ObjC.Weak<i64>>`), in the fields
/// and payloads of a generic record or union at its type arguments (`Holder<i64>` of
/// `record Holder<'a> { weak: Maybe<ObjC.Weak<'a>> }`), and in elements, references and function
/// types. A type variable is judged where it is substituted. Nothing to walk for a program that
/// does not load `std/ObjC.tz`. Every type that the walk takes up is first bounded like a
/// substituted field (`polymorph::bounded_type`: a recursive type that grows its arguments through
/// a function field, which the layout check does not see, is `E1017` before it can grow further);
/// a walk of more distinct types than `MAX_TYPES` is the `E1017` of a recursive expansion, never
/// an incomplete check.
pub(in crate::check) fn objc_weak_misuse(
    ty: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<Option<Type>, Diagnostic> {
    pub(in crate::check) const MAX_TYPES: usize = 1 << 16;
    if !types
        .records
        .iter()
        .rev()
        .any(|record| record.origin == ModuleOrigin::Std && record.name == "ObjC.Weak")
    {
        return Ok(None);
    }
    let mut seen: BTreeSet<Type> = BTreeSet::new();
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        polymorph::bounded_type(&ty, span)?;
        if seen.contains(&ty) {
            continue;
        }
        if seen.len() >= MAX_TYPES {
            return Err(Diagnostic::of(
                DiagnosticKind::RecursiveTypeExpansionLimit,
                format!(
                    "checking the class of every ObjC.Weak in this type reaches more than {MAX_TYPES} types; simplify the type"
                ),
                span,
            ));
        }
        seen.insert(ty.clone());
        if let Some(target) = ty.objc_weak_target(types)
            && !target.is_objc_object()
            && !target.contains_unknown()
        {
            return Ok(Some(target.clone()));
        }
        match &ty {
            Type::Record(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.record_fields(*id, arguments));
            }
            Type::Union(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten());
            }
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _)
            | Type::Shared(inner, _)
            | Type::Once(inner)
            | Type::FnPtr(inner)
            | Type::Reference(inner, _) => pending.push((**inner).clone()),
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Function(parameters, result) => {
                pending.extend(parameters.iter().cloned());
                pending.push((**result).clone());
            }
            _ => {}
        }
    }
    Ok(None)
}

/// M23: `E1005` `objc_target_not_class` for `ObjC.Weak<T>` with a `T` that is not an Objective-C
/// object type. `validate_size` reports it for every type that it validates (signatures, record
/// fields and every expression type after substitution).
pub(in crate::check) fn objc_weak_target_error(
    target: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ObjcTargetNotClass,
        format!(
            "'ObjC.Weak' is a weak reference to an Objective-C object: its type argument is an extern class or 'ObjC.Object'; {} is not one",
            target.display(types)
        ),
        span,
    )
}

pub(in crate::check) fn objc_block_not_function_error(
    target: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ObjcBlockNotFunction,
        format!(
            "'ObjC.Block' requires a function signature '(P1 -> ... -> Pn -> R)' or '(unit -> R)'; {} is not a function type",
            target.display(types)
        ),
        span,
    )
}

pub(in crate::check) fn objc_block_type_error(
    target: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ObjcBlockType,
        format!(
            "'ObjC.Block' signature '{}' is not supported; Block parameters are scalars, 'bool', 'ObjC.Sel', 'ObjC.Class', extern handles, borrowed Objective-C objects/protocols/Blocks, or mutable scalar borrows, and Block results are 'unit', scalars, or 'bool'",
            target.display(types)
        ),
        span,
    )
}

/// M04: validates every `ObjC.Block<T>` occurring in `ty` (`objc_block_not_function` and
/// `objc_block_type`), bounded identically to `objc_weak_misuse`.
pub(in crate::check) fn objc_block_misuse(
    ty: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<Option<Diagnostic>, Diagnostic> {
    pub(in crate::check) const MAX_TYPES: usize = 1 << 16;
    if !types
        .records
        .iter()
        .rev()
        .any(|record| record.origin == ModuleOrigin::Std && record.name == "ObjC.Block")
    {
        return Ok(None);
    }
    let mut seen: BTreeSet<Type> = BTreeSet::new();
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        polymorph::bounded_type(&ty, span)?;
        if seen.contains(&ty) {
            continue;
        }
        if seen.len() >= MAX_TYPES {
            return Err(Diagnostic::of(
                DiagnosticKind::RecursiveTypeExpansionLimit,
                format!(
                    "checking every ObjC.Block in this type reaches more than {MAX_TYPES} types; simplify the type"
                ),
                span,
            ));
        }
        seen.insert(ty.clone());
        if let Some(sig) = ty.objc_block_signature(types)
            && !sig.contains_unknown()
        {
            match sig {
                Type::Function(params, ret) => {
                    if !crate::abi::objc_block_signature(params, ret, types) {
                        return Ok(Some(objc_block_type_error(sig, types, span)));
                    }
                }
                other => return Ok(Some(objc_block_not_function_error(other, types, span))),
            }
        }
        match &ty {
            Type::Record(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.record_fields(*id, arguments));
            }
            Type::Union(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten());
            }
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _)
            | Type::Shared(inner, _)
            | Type::Once(inner)
            | Type::FnPtr(inner)
            | Type::Reference(inner, _) => pending.push((**inner).clone()),
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Function(parameters, result) => {
                pending.extend(parameters.iter().cloned());
                pending.push((**result).clone());
            }
            _ => {}
        }
    }
    Ok(None)
}

/// The text of `expr` when it is a string literal or a `const` string that the compiler folded
/// (M01). A string with unpaired surrogates has no text.
pub(crate) fn constant_string(
    expr: &TypedExpr,
    statics: &BTreeMap<usize, StaticData>,
) -> Option<String> {
    let mut expr = expr;
    loop {
        match &expr.kind {
            TypedExprKind::String(StringLiteral::Utf16(units)) => {
                return String::from_utf16(units).ok();
            }
            TypedExprKind::String(StringLiteral::Utf8(text)) => return Some(text.clone()),
            TypedExprKind::Static(id) => expr = &statics.get(id)?.value,
            _ => return None,
        }
    }
}

/// W17, M20, M24: `E1008` `link_invalid_name` when the name of `attribute` is not a library or
/// framework name that the native linker takes.
pub(in crate::check) fn link_name_error(
    attribute: &crate::syntax::LinkAttribute,
) -> Option<Diagnostic> {
    let message = match attribute.kind {
        crate::syntax::LinkKind::Library => {
            crate::driver::library_name_error(&attribute.library)?;
            format!(
                "invalid library name '{}' in '@link'; write the name without a path, the 'lib' prefix or an extension, for example @link(\"user32\")",
                attribute.library
            )
        }
        crate::syntax::LinkKind::Framework => {
            crate::driver::framework_name_error(&attribute.library)?;
            format!(
                "invalid framework name '{}' in '@link'; write the name without a path or the '.framework' suffix, for example @link(framework = \"AppKit\")",
                attribute.library
            )
        }
    };
    Some(Diagnostic::of(
        DiagnosticKind::LinkInvalidName,
        message,
        attribute.name_span,
    ))
}

/// M01: `E1008` `objc_object_position` at `span`.
pub(in crate::check) fn objc_position(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ObjcObjectPosition,
        "an Objective-C type cannot be here: an extern function takes an object as 'ref C' or 'Maybe<ref C>' or as the out-parameter 'ref mut Maybe<C>' and returns 'C' or 'Maybe<C>', and 'ObjC.Class' and 'ObjC.Sel' are also arguments of a static callback; exports, '@c_layout' fields, FnPtr, callbacks, extern views, other 'ref mut' forms and buffers take none",
        span,
    )
}

/// M23: `E1008` `objc_inout_object` at `span`: `ref mut C` in an extern function or a member.
pub(in crate::check) fn objc_inout_object(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ObjcInoutObject,
        "an Objective-C object out-parameter is 'ref mut Maybe<C>': the callee may leave it nil or write nil, and an in-out '__strong' parameter is not supported",
        span,
    )
}

/// M01, M02: `E1008` `objc_invalid_selector` or `E1017` `objc_class_limit` unless `selector` is
/// an Objective-C selector of at most `MAX_SELECTOR_BYTES` bytes.
pub(in crate::check) fn objc_selector(selector: &str, span: Span) -> Result<(), Diagnostic> {
    if selector.len() > crate::objc::MAX_SELECTOR_BYTES {
        return Err(Diagnostic::of(
            DiagnosticKind::ObjcClassLimit,
            format!(
                "an Objective-C selector has at most {} bytes; this one has {}",
                crate::objc::MAX_SELECTOR_BYTES,
                selector.len()
            ),
            span,
        ));
    }
    if !crate::objc::valid_selector(selector) {
        return Err(Diagnostic::of(
            DiagnosticKind::ObjcInvalidSelector,
            format!(
                "'{selector}' is not an Objective-C selector; write one identifier, as in \"length\", or identifiers that each end in ':', as in \"setTitle:\" or \"initWithBytes:length:encoding:\""
            ),
            span,
        ));
    }
    Ok(())
}

/// W20: rewrites validated `ZString.literal "..."` calls into `Borrow(Static(id), false)` backed by
/// deduplicated UTF-16+NUL static arrays.
pub(in crate::check) fn lower_zstring_literals(
    functions: &mut [CheckedFunction],
    zstring_record_id: usize,
    statics: &mut BTreeMap<usize, StaticData>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    pub(in crate::check) fn rewrite(
        expr: &mut TypedExpr,
        zstring_record_id: usize,
        statics: &mut BTreeMap<usize, StaticData>,
        dedup: &mut BTreeMap<Vec<u16>, usize>,
        next_id: &mut usize,
        total_bytes: &mut usize,
    ) -> Result<(), Diagnostic> {
        if let TypedExprKind::Call(callee, arguments) = &expr.kind
            && matches!(
                &callee.kind,
                TypedExprKind::Function(FunctionRef::Builtin(instance))
                    if instance.builtin == Builtin::ZStringLiteral
            )
            && let [argument] = arguments.as_slice()
            && let TypedExprKind::String(StringLiteral::Utf16(units)) = &argument.kind
        {
            let mut with_nul = Vec::with_capacity(units.len() + 1);
            with_nul.extend_from_slice(units);
            with_nul.push(0);
            let id = constants::intern_zstring(
                statics,
                dedup,
                next_id,
                total_bytes,
                zstring_record_id,
                with_nul,
                expr.span,
            )?;
            let zstr_ty = Type::Record(zstring_record_id, Box::default());
            let static_expr = TypedExpr {
                kind: TypedExprKind::Static(id),
                ty: zstr_ty.clone(),
                span: expr.span,
            };
            expr.kind = TypedExprKind::Borrow(Box::new(static_expr), false);
            expr.ty = Type::Reference(Box::new(zstr_ty), false);
            return Ok(());
        }
        expr.try_for_each_child_mut(&mut |child| {
            rewrite(
                child,
                zstring_record_id,
                statics,
                dedup,
                next_id,
                total_bytes,
            )
        })
    }

    let mut next_id = functions
        .len()
        .max(statics.keys().next_back().map_or(0, |last| last + 1));
    let mut total_bytes = constants::total_static_bytes(statics, types);
    let before = total_bytes;
    let mut dedup: BTreeMap<Vec<u16>, usize> = BTreeMap::new();
    for function in functions.iter_mut() {
        rewrite(
            &mut function.body,
            zstring_record_id,
            statics,
            &mut dedup,
            &mut next_id,
            &mut total_bytes,
        )?;
    }
    // PB20: the literals of the bodies of the whole program share the ceiling of the static data.
    crate::package_summary::note(
        crate::package_summary::Counter::StaticBytes,
        total_bytes - before,
    );
    Ok(())
}

/// M06 Phase 2: validates every `ZUtf8String.literal` occurrence before constant folding, rejecting
/// dynamic strings, interpolations, function values, unpaired UTF-16 surrogates, and interior U+0000.
pub(in crate::check) fn validate_zutf8string_literals(
    functions: &[CheckedFunction],
) -> Result<(), Diagnostic> {
    let is_zutf8_lit = |expr: &TypedExpr| {
        matches!(
            &expr.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ZUtf8StringLiteral
        )
    };
    for function in functions {
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && is_zutf8_lit(callee)
            {
                let [argument] = arguments.as_slice() else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::Zutf8stringLiteralArgument,
                        "'ZUtf8String.literal' must be called directly with one string literal argument",
                        expr.span,
                    ));
                };
                let TypedExprKind::String(StringLiteral::Utf16(units)) = &argument.kind else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::Zutf8stringLiteralArgument,
                        "'ZUtf8String.literal' requires a plain string literal without interpolation; use 'ZUtf8String.of' for dynamic UTF-8 strings",
                        argument.span,
                    ));
                };
                let Ok(text) = String::from_utf16(units) else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::Zutf8stringLiteralArgument,
                        "ZUtf8String.literal needs text that is valid UTF-8; the literal has an unpaired surrogate",
                        argument.span,
                    ));
                };
                if text.as_bytes().contains(&0) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::Zutf8stringLiteralInteriorNul,
                        "string literal passed to 'ZUtf8String.literal' contains U+0000, which cannot appear inside a NUL-terminated string",
                        argument.span,
                    ));
                }
                continue;
            }
            if is_zutf8_lit(expr) {
                return Err(Diagnostic::of(
                    DiagnosticKind::Zutf8stringLiteralArgument,
                    "'ZUtf8String.literal' must be called directly with a string literal argument and cannot be used as a function value",
                    expr.span,
                ));
            }
            expr.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// M06 Phase 2: rewrites validated `ZUtf8String.literal "..."` calls into `Borrow(Static(id), false)`
/// backed by deduplicated UTF-8+NUL static byte arrays.
pub(in crate::check) fn lower_zutf8string_literals(
    functions: &mut [CheckedFunction],
    zutf8string_record_id: usize,
    statics: &mut BTreeMap<usize, StaticData>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    pub(in crate::check) fn rewrite(
        expr: &mut TypedExpr,
        zutf8string_record_id: usize,
        statics: &mut BTreeMap<usize, StaticData>,
        dedup: &mut BTreeMap<Vec<u8>, usize>,
        next_id: &mut usize,
        total_bytes: &mut usize,
    ) -> Result<(), Diagnostic> {
        if let TypedExprKind::Call(callee, arguments) = &expr.kind
            && matches!(
                &callee.kind,
                TypedExprKind::Function(FunctionRef::Builtin(instance))
                    if instance.builtin == Builtin::ZUtf8StringLiteral
            )
            && let [argument] = arguments.as_slice()
            && let TypedExprKind::String(StringLiteral::Utf16(units)) = &argument.kind
        {
            let text = String::from_utf16(units).expect("validated UTF-8 literal");
            let mut with_nul = Vec::with_capacity(text.len() + 1);
            with_nul.extend_from_slice(text.as_bytes());
            with_nul.push(0);
            let id = constants::intern_zutf8string(
                statics,
                dedup,
                next_id,
                total_bytes,
                zutf8string_record_id,
                with_nul,
                expr.span,
            )?;
            let zutf8_ty = Type::Record(zutf8string_record_id, Box::default());
            let static_expr = TypedExpr {
                kind: TypedExprKind::Static(id),
                ty: zutf8_ty.clone(),
                span: expr.span,
            };
            expr.kind = TypedExprKind::Borrow(Box::new(static_expr), false);
            expr.ty = Type::Reference(Box::new(zutf8_ty), false);
            return Ok(());
        }
        expr.try_for_each_child_mut(&mut |child| {
            rewrite(
                child,
                zutf8string_record_id,
                statics,
                dedup,
                next_id,
                total_bytes,
            )
        })
    }

    let mut next_id = functions
        .len()
        .max(statics.keys().next_back().map_or(0, |last| last + 1));
    let mut total_bytes = constants::total_static_bytes(statics, types);
    let before = total_bytes;
    let mut dedup: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    for function in functions.iter_mut() {
        rewrite(
            &mut function.body,
            zutf8string_record_id,
            statics,
            &mut dedup,
            &mut next_id,
            &mut total_bytes,
        )?;
    }
    // PB20: the literals of the bodies of the whole program share the ceiling of the static data.
    crate::package_summary::note(
        crate::package_summary::Counter::StaticBytes,
        total_bytes - before,
    );
    Ok(())
}

pub(in crate::check) fn validate_callbacks(module: &CheckedModule) -> Result<(), Diagnostic> {
    let is_callback_extern = |id: usize| matches!(&module.functions[id].body.kind, TypedExprKind::HostCall(import, _) if import.callbacks);
    let is_view_extern = |id: usize| matches!(&module.functions[id].body.kind, TypedExprKind::HostCall(import, _) if import.lowers_inline());
    let callback_extern = |expression: &TypedExpr| match &expression.kind {
        TypedExprKind::Function(FunctionRef::User(id)) if is_callback_extern(*id) => Some(*id),
        _ => None,
    };
    let view_extern = |expression: &TypedExpr| match &expression.kind {
        TypedExprKind::Function(FunctionRef::User(id)) if is_view_extern(*id) => Some(*id),
        _ => None,
    };
    let is_fnptr_of = |expression: &TypedExpr| {
        matches!(
            &expression.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::FnPtrOf
        )
    };
    let direct_only = |id: usize, span: Span| {
        Diagnostic::of(
            DiagnosticKind::ExternCallbackCallForm,
            format!(
                "extern '{}' takes a callback and must be called directly with all arguments",
                module.functions[id].name
            ),
            span,
        )
    };
    let view_direct_only = |id: usize, span: Span| {
        let is_data = matches!(
            &module.functions[id].body.kind,
            TypedExprKind::HostCall(import, _) if import.data.is_some()
        );
        if let TypedExprKind::HostCall(import, _) = &module.functions[id].body.kind
            && let Some(send) = &import.objc
        {
            return Diagnostic::of(
                DiagnosticKind::ObjcMethodNotCalled,
                format!(
                    "'{}' sends a message and must be called directly with all its arguments; it cannot be a function value or be applied in part",
                    send.display
                ),
                span,
            );
        }
        if let TypedExprKind::HostCall(import, _) = &module.functions[id].body.kind
            && let Some(com) = &import.com
        {
            return Diagnostic::of(
                DiagnosticKind::ComMethodNotCalled,
                format!(
                    "'{}' calls a COM vtable slot and must be called directly with all its arguments; it cannot be a function value or be applied in part",
                    com.display
                ),
                span,
            );
        }
        Diagnostic::of(
            DiagnosticKind::ExternViewCallForm,
            if is_data {
                format!(
                    "data symbol '{}' must be called directly with '()'",
                    module.functions[id].name
                )
            } else {
                format!(
                    "extern view '{}' must be called directly with all its arguments",
                    module.functions[id].name
                )
            },
            span,
        )
    };
    let fnptr_direct_only = |span: Span| {
        Diagnostic::of(
            DiagnosticKind::FnptrCallForm,
            "FnPtr.of must be called directly with one top-level function argument",
            span,
        )
    };
    let plain_function = |mut argument: &TypedExpr| {
        while let TypedExprKind::Cast(inner) = &argument.kind {
            argument = inner;
        }
        match &argument.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => {
                let function = &module.functions[*id];
                function.origin.module == ModuleOrigin::User
                    && function.origin.provenance == Provenance::User
                    && function.origin.parent.is_none()
                    && function.origin.test.is_none()
                    && function.type_parameters.is_empty()
                    && !matches!(function.body.kind, TypedExprKind::HostCall(..))
            }
            _ => false,
        }
    };
    let types = module.types();
    for function in &module.functions {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && is_fnptr_of(callee)
            {
                if arguments.len() != 1 {
                    return Err(fnptr_direct_only(expression.span));
                }
                let argument = &arguments[0];
                if !plain_function(argument) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FnptrArgument,
                        "FnPtr.of requires a concrete top-level user function without captures; move the logic into a 'def' and pass its name",
                        argument.span,
                    ));
                }
                // M01: a function pointer value carries no Objective-C type.
                if crate::abi::reaches_objc(&expression.ty, &types) {
                    return Err(objc_position(expression.span));
                }
                if crate::abi::reaches_com(&expression.ty, &types)
                    && !crate::abi::fnptr(&expression.ty, &types)
                {
                    return Err(com_position(expression.span));
                }
                if !crate::abi::fnptr(&expression.ty, &types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FnptrSignature,
                        "FnPtr requires a C-callable function signature over scalar, unit, and extern handle types; buffers, records, pure, and nested functions are not supported",
                        expression.span,
                    ));
                }
                continue;
            }
            if is_fnptr_of(expression) {
                return Err(fnptr_direct_only(expression.span));
            }
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && matches!(
                    &callee.kind,
                    TypedExprKind::Function(FunctionRef::Builtin(instance))
                        if instance.builtin == Builtin::ObjcBlock
                )
            {
                let [fn_arg, key_arg] = arguments.as_slice() else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ObjcBuiltinNotCalled,
                        "'ObjC.block' must be called directly with two arguments: a top-level function and an i64 Anchor token",
                        expression.span,
                    ));
                };
                if !plain_function(fn_arg) || {
                    let mut inner = fn_arg;
                    while let TypedExprKind::Cast(sub) = &inner.kind {
                        inner = sub;
                    }
                    matches!(
                        &inner.kind,
                        TypedExprKind::Function(FunctionRef::User(id))
                            if matches!(module.functions[*id].signature.result, Type::Function(..))
                    )
                } {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FnptrArgument,
                        "'ObjC.block' requires a concrete top-level user function without captures; move the logic into a 'def' taking all parameters directly and pass its name",
                        fn_arg.span,
                    ));
                }
                pending.push(key_arg);
                continue;
            }
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && let Some(id) = callback_extern(callee)
            {
                let target = &module.functions[id];
                if arguments.len() != target.parameters.len() {
                    return Err(direct_only(id, expression.span));
                }
                for (parameter, argument) in target.signature.parameters.iter().zip(arguments) {
                    if matches!(parameter, Type::Function(..)) && !plain_function(argument) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExternCallbackArgument,
                            "callback arguments must name a top-level user function without captures; move the logic into a 'def' and pass its name",
                            argument.span,
                        ));
                    }
                }
                // The callee is the extern itself; only the arguments can hold other uses.
                pending.extend(arguments.iter());
                continue;
            }
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && let Some(id) = view_extern(callee)
            {
                let target = &module.functions[id];
                if arguments.len() != target.parameters.len() {
                    return Err(view_direct_only(id, expression.span));
                }
                pending.extend(arguments.iter());
                continue;
            }
            if let Some(id) = view_extern(expression) {
                return Err(view_direct_only(id, expression.span));
            }
            if let Some(id) = callback_extern(expression) {
                return Err(direct_only(id, expression.span));
            }
            expression.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Top-level code prints a number, bool, character, or string and runs an
/// `IO` action. Any other value prints through its `Display` instance, or is
/// dropped when it has none, as `safe_add 2147483647 1` drops its `Result`.
pub(in crate::check) fn entry_result(
    body: &mut TypedExpr,
    names: &Names,
    classes: &polymorph::Classes,
    types: &TypeContext<'_>,
) {
    let ty = body.ty.clone();
    let io = names.records.get("IO.IO").map(|info| info.id);
    if ty.is_scalar()
        || matches!(
            ty,
            Type::Unit | Type::String | Type::Utf8String | Type::Error
        )
        || matches!(ty, Type::Record(id, _) if Some(id) == io)
    {
        return;
    }
    let (builtin, result) = if classes.holds("Display", &ty, types) {
        (Builtin::ToString, Type::String)
    } else {
        (Builtin::Ignore, Type::Unit)
    };
    let span = body.span;
    let callee = TypedExpr {
        kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
            builtin,
            types: vec![ty.clone()],
        })),
        ty: Type::function(vec![ty], result.clone()),
        span,
    };
    let value = std::mem::replace(body, TypedExpr::error(span));
    *body = TypedExpr {
        kind: TypedExprKind::Call(Box::new(callee), vec![value]),
        ty: result,
        span,
    };
}

/// The error type that a `try ... with` function leaves open. In a result
/// `Result<'T, 'E>` whose `'E` no parameter mentions, `'E` is the caught
/// `Exception` when it is constrained by `Err` or the body is a `try`.
pub(in crate::check) fn try_errors(
    function: &FunctionDecl,
    parameters: &[Type],
    result: &Type,
    module: &str,
    names: &Names,
    classes: &polymorph::Classes,
    kinds: &BTreeMap<String, usize>,
) -> Result<BTreeMap<String, Type>, Diagnostic> {
    let result_union = names.unions.get("Result.Result").map(|info| info.id);
    let Type::Union(id, arguments) = result else {
        return Ok(BTreeMap::new());
    };
    let (Some(true), [_, Type::Variable(variable)]) =
        (result_union.map(|union| union == *id), arguments.as_ref())
    else {
        return Ok(BTreeMap::new());
    };
    if parameters
        .iter()
        .any(|ty| polymorph::variables(ty).contains(variable))
    {
        return Ok(BTreeMap::new());
    }
    pub(in crate::check) fn ends_in_try(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::Try(_) => true,
            ExprKind::Block { result, .. } => ends_in_try(result),
            _ => false,
        }
    }
    let mut constrained = false;
    for constraint in &function.constraints {
        if let ConstraintName::Class(name) = &constraint.name
            && name.text == "Err"
            && matches!(classes.constraint_type(constraint, module, names, kinds)?,
                Type::Variable(other) if other == *variable)
        {
            constrained = true;
        }
    }
    if !constrained && !ends_in_try(&function.body) {
        return Ok(BTreeMap::new());
    }
    let exception = names.std_type("Exception", "Exception", Box::new([]), function.name.span)?;
    Ok(BTreeMap::from([(variable.clone(), exception)]))
}

// The ownership checker indexes functions by declaration ID.
pub(in crate::check) fn recovery_module(
    records: Vec<CheckedRecord>,
    unions: Vec<CheckedUnion>,
    declarations: &[(String, FunctionDecl)],
    checked: impl Iterator<Item = (usize, CheckedFunction)>,
) -> CheckedModule {
    let mut functions: Vec<_> = declarations
        .iter()
        .map(|(module, declaration)| CheckedFunction {
            module: module.clone(),
            read_by_default: Vec::new(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: FunctionOrigin::source(ModuleOrigin::User),
            name: declaration.name.text.clone(),
            visibility: declaration.visibility,
            exported: false,
            parameters: Vec::new(),
            signature: Signature {
                parameters: Vec::new(),
                result: Type::Error,
            },
            body: TypedExpr::error(declaration.body.span),
            span: declaration.name.span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            declared_captures: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        })
        .collect();
    for (id, function) in checked {
        if id == functions.len() {
            functions.push(function);
        } else {
            functions[id] = function;
        }
    }
    CheckedModule {
        records,
        unions,
        functions,
        entry: None,
        tests: Vec::new(),
        benches: Vec::new(),
        warnings: Vec::new(),
        user_drops: BTreeMap::new(),
        bench_drops: BTreeSet::new(),
        vtables: BTreeMap::new(),
        dyn_layouts: BTreeMap::new(),
        uses_dyn: false,
        thread_bound: false,
        main_bound: false,
        gpu: Default::default(),
        statics: BTreeMap::new(),
        effects: None,
        noncanonical: Vec::new(),
        unchecked_unwraps: Vec::new(),
        generic_declarations: Vec::new(),
        extern_abis: BTreeMap::new(),
        link_libraries: BTreeMap::new(),
        link_frameworks: BTreeMap::new(),
        weak_symbols: BTreeSet::new(),
        compound_assigns: CompoundOwnershipMeta::default(),
        method_instances: BTreeMap::new(),
        objc: Default::default(),
        com: Default::default(),
        generic_recursive_children: std::sync::OnceLock::new(),
        refinement_entries: BTreeMap::new(),
    }
}

/// A22: the noncanonical spellings of the root package's own sources (D10), where a symbolic
/// borrow whose operand the type check found to be a reference keeps no rewrite.
pub(in crate::check) fn root_noncanonical(
    modules: &[ModuleInput<'_>],
    reference_borrows: &[Span],
) -> Vec<crate::syntax::Noncanonical> {
    // Each span runs from the start of a borrow of a reference to its operand, so it holds the
    // `&` whatever parentheses surround the borrow. The spans do not overlap: the last one that
    // starts at or before a finding is the only one that can hold it.
    let references: BTreeSet<(Option<usize>, usize, usize)> = reference_borrows
        .iter()
        .map(|span| (span.source, span.start, span.end))
        .collect();
    let borrows_a_reference = |span: Span| {
        references
            .range(..=(span.source, span.start, usize::MAX))
            .next_back()
            .is_some_and(|&(source, start, end)| {
                source == span.source && start <= span.start && span.start < end
            })
    };
    let mut found: Vec<_> = modules
        .iter()
        .filter(|input| input.origin == ModuleOrigin::User && input.package.is_none())
        .flat_map(|input| input.program.noncanonical.iter().cloned())
        .map(|mut finding| {
            if finding.kind == crate::syntax::NoncanonicalKind::SymbolicBorrow
                && borrows_a_reference(finding.span)
            {
                finding.level = crate::syntax::FixLevel::Unavailable;
                finding.edits.clear();
            }
            finding
        })
        .collect();
    found.sort_by_key(|finding| (finding.span.source, finding.span.start));
    found
}

/// The result type of a multi-case active pattern whose declared result is `'T`: its body
/// checked against the union of its cases with fresh arguments. The body is checked with recovery,
/// like the body of any function (G44), so one analysis reports every error that checking its
/// expressions finds; with an error, `finish` (format specs and the other deferred checks) is
/// skipped, the caller poisons the signature and the body is not checked again.
#[allow(clippy::too_many_arguments)]
pub(in crate::check) fn infer_active_result(
    module: &str,
    function: &FunctionDecl,
    names: &Names,
    types: TypeContext<'_>,
    signatures: &[Scheme],
    classes: &Classes,
    active: &crate::syntax::ActivePattern,
    reads: &[bool],
) -> Result<Option<Type>, Vec<Diagnostic>> {
    let id = names.local_function(module, &function.name.text).unwrap();
    let scheme = &signatures[id];
    if scheme.variables.iter().any(|name| name == "T") {
        return Err(vec![Diagnostic::of(
            DiagnosticKind::ReservedActiveResultVariable,
            "'T is reserved for the implicit active-pattern result, not an input type variable",
            function.result.span,
        )]);
    }
    let Type::Union(union_id, arguments) = &scheme.signature.result else {
        return Ok(None);
    };
    if arguments.is_empty() {
        return Ok(None);
    }
    let mut checker = Checker::new(module, names, types, signatures, classes);
    checker.type_parameters = scheme.variables.clone();
    checker.kinds = classes
        .constraint_kinds(&function.constraints, module, names)
        .map_err(|error| vec![error])?;
    checker.members = scheme.members.clone();
    // The parameters as the function's body sees them, with the reads of edition 2027 (A36).
    checker.bind_function_parameters(function, scheme, reads);
    let result = Type::Union(
        *union_id,
        arguments
            .iter()
            .map(|_| checker.inference.fresh())
            .collect(),
    );
    checker.use_active_result(&result, active);
    let mut source = function.body.clone();
    computation::expand(&mut source, names, module).map_err(|error| vec![error])?;
    checker.recovering = true;
    let body = checker.expression(&source, Some(&result));
    let mut errors = std::mem::take(&mut checker.recovered);
    let mut body = match body {
        Ok(body) if errors.is_empty() => body,
        Ok(_) => return Err(errors),
        Err(error) => {
            errors.push(error);
            return Err(errors);
        }
    };
    checker.finish(&mut body).map_err(|error| vec![error])?;
    let result = checker.inference.resolve(&result);
    validate_size(&result, &types, function.result.span).map_err(|error| vec![error])?;
    Ok(Some(result))
}

/// The spans of the positions that an expected type is passed down to: the expression, and the
/// result of a block, the branches of an `if`, and the arms of a `match` in it, recursively. An
/// operator is left out: it checks its operands against types of its own and reports them at its
/// own span (`!`, `&&`), so a mismatch there is not explained by the declaration.
pub(in crate::check) fn tail_spans(expression: &Expr) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        if !matches!(
            expression.kind,
            ExprKind::Unary(..)
                | ExprKind::Binary(..)
                | ExprKind::Range { .. }
                | ExprKind::Cast(..)
                | ExprKind::Interpolated(_)
                | ExprKind::Assign(..)
                | ExprKind::CompoundAssign { .. }
        ) {
            spans.push(expression.span);
        }
        match &expression.kind {
            ExprKind::Block { result, .. } => pending.push(result),
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => pending.extend([&**then_branch, &**else_branch]),
            ExprKind::IfLet(if_let) => {
                pending.extend([&if_let.then_branch, &if_let.else_branch]);
            }
            ExprKind::Match { arms, .. } => pending.extend(arms.iter().map(|arm| &arm.body)),
            _ => {}
        }
    }
    spans
}

/// `duplicate` with the first declaration of the name, when it is known.
pub(in crate::check) fn duplicate_of(name: &Ident, first: Option<Span>) -> Diagnostic {
    let error = duplicate(name);
    match first {
        Some(first) => error.related(RelatedRole::FirstDefinedHere, "first defined here", first),
        None => error,
    }
}

/// `help` of an unknown field: the fields that the record has, at most 16.
pub(in crate::check) fn field_names_help(record: &str, fields: &[(String, Type)]) -> String {
    let shown: Vec<&str> = fields
        .iter()
        .take(16)
        .map(|(name, _)| name.as_str())
        .collect();
    let more = if fields.len() > 16 { ", ..." } else { "" };
    format!(
        "the fields of '{}'{} are: {}{more}",
        crate::package::without_instance(record),
        crate::package::package_note(record),
        shown.join(", ")
    )
}

/// M01: resolves the base of every `extern class` and checks the chains once: the base is a
/// class, no chain has a cycle or more than `MAX_CLASS_DEPTH` classes, a class with a `sync` base
/// is `sync`, and the runtime name is a C identifier. Fills `names.objc.classes`; a program
/// without an `extern class` leaves it empty.
pub(in crate::check) fn resolve_objc_classes(
    modules: &[ModuleInput<'_>],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) {
    use crate::objc::{MAX_CLASS_DEPTH, ObjcClassInfo, ObjcProtocolInfo};
    let reserved_member = |member: &crate::objc::ObjcMemberInfo| {
        Diagnostic::of(
            DiagnosticKind::ObjcMemberReserved,
            "'Super' is reserved on Objective-C types for calling base-class methods ('Class.Super.member'); choose another member name",
            member.span,
        )
    };
    let duplicate_member = |member: &crate::objc::ObjcMemberInfo, owner: &str| {
        Diagnostic::of(
            DiagnosticKind::DuplicateObjcMember,
            format!(
                "'{}' is declared more than once for '{}' (its bases included); a selector may have several names, but a name stands for one member, so rename one",
                member.name,
                type_display(owner)
            ),
            member.span,
        )
    };
    // M03: collect declared protocol names first so protocol inheritance and class `with` lists
    // can distinguish protocols from classes and other handles.
    let mut declared_protocols: BTreeSet<String> = BTreeSet::new();
    for module in modules {
        for protocol in &module.program.extern_protocols {
            let qualified = format!("{}.{}", module.name, protocol.name.text);
            if names
                .handles
                .get(&qualified)
                .is_some_and(|info| names.handle_kinds[info.id].objc())
            {
                declared_protocols.insert(qualified);
            }
        }
    }
    let mut protocols: BTreeMap<String, ObjcProtocolInfo> = BTreeMap::new();
    for module in modules {
        for protocol in &module.program.extern_protocols {
            if diagnostics.is_full() {
                return;
            }
            let qualified = format!("{}.{}", module.name, protocol.name.text);
            if protocols.contains_key(&qualified) || !declared_protocols.contains(&qualified) {
                continue;
            }
            let runtime_name = protocol.runtime_name().to_owned();
            if !crate::objc::valid_class_name(&runtime_name) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::InvalidObjcClassName,
                    format!(
                        "'{runtime_name}' cannot be an Objective-C protocol name; the runtime name is a C identifier of at most {} bytes",
                        crate::objc::MAX_CLASS_NAME_BYTES
                    ),
                    protocol
                        .runtime_name
                        .as_ref()
                        .map_or(protocol.name.span, |(_, span)| *span),
                ));
                continue;
            }
            let mut bases = Vec::new();
            let mut valid_bases = true;
            for base_expr in &protocol.bases {
                let TypeExprKind::Named(base_name) = &base_expr.kind else {
                    unreachable!("the parser reads protocol bases as names")
                };
                match names.named_type(module.name, base_name, base_expr.span) {
                    Ok(NamedType::Handle(info)) if declared_protocols.contains(&info.name) => {
                        if let Err(error) =
                            info.require_visible("extern protocol", module.name, base_expr.span)
                        {
                            diagnostics.push(error);
                            valid_bases = false;
                            break;
                        }
                        if !bases.contains(&info.name) {
                            bases.push(info.name.clone());
                        }
                    }
                    Ok(_) => {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::ObjcProtocolNotProtocol,
                            format!(
                                "the base of an extern protocol must be another extern protocol; '{base_name}' is not one"
                            ),
                            base_expr.span,
                        ));
                        valid_bases = false;
                        break;
                    }
                    Err(error) => {
                        diagnostics.push(error);
                        valid_bases = false;
                        break;
                    }
                }
            }
            if !valid_bases {
                continue;
            }
            let members = objc_member_infos(&protocol.members, module.name);
            for member in &members {
                if member.name == "Super" {
                    diagnostics.push(reserved_member(member));
                }
            }
            protocols.insert(
                qualified.clone(),
                ObjcProtocolInfo {
                    name: qualified,
                    runtime_name,
                    bases,
                    trusted: protocol.trusted.is_some(),
                    depth: 0,
                    public: protocol.visibility == Visibility::Public,
                    span: protocol.name.span,
                    members,
                },
            );
        }
    }
    let protocol_names: Vec<String> = protocols.keys().cloned().collect();
    let mut rejected_protocols = BTreeSet::new();
    for name in &protocol_names {
        fn protocol_depth(
            current: &str,
            origin: &str,
            protocols: &BTreeMap<String, ObjcProtocolInfo>,
            visiting: &mut BTreeSet<String>,
            memo: &mut BTreeMap<String, usize>,
        ) -> Result<usize, bool> {
            if let Some(&d) = memo.get(current) {
                return Ok(d);
            }
            if !visiting.insert(current.to_owned()) {
                return Err(current == origin);
            }
            let mut max_base = 0usize;
            if let Some(info) = protocols.get(current) {
                for base in &info.bases {
                    let d = protocol_depth(base, origin, protocols, visiting, memo)?;
                    max_base = max_base.max(d);
                }
            }
            visiting.remove(current);
            let total = max_base + 1;
            memo.insert(current.to_owned(), total);
            Ok(total)
        }
        let mut visiting = BTreeSet::new();
        let mut memo = BTreeMap::new();
        match protocol_depth(name, name, &protocols, &mut visiting, &mut memo) {
            Err(true) => {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcProtocolBaseCycle,
                    format!(
                        "the base protocols of '{}' lead back to itself",
                        type_display(name)
                    ),
                    protocols[name].span,
                ));
                rejected_protocols.insert(name.clone());
            }
            Err(false) => {
                rejected_protocols.insert(name.clone());
            }
            Ok(depth) if depth > MAX_CLASS_DEPTH => {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcClassLimit,
                    format!(
                        "extern protocol '{}' has depth {depth} in its base protocol hierarchy; the limit is {MAX_CLASS_DEPTH}",
                        type_display(name)
                    ),
                    protocols[name].span,
                ));
                rejected_protocols.insert(name.clone());
            }
            Ok(depth) => {
                protocols.get_mut(name).unwrap().depth = depth;
            }
        }
    }
    for name in rejected_protocols {
        protocols.remove(&name);
    }
    names.objc.protocols = protocols;
    for name in &protocol_names {
        let Some(info) = names.objc.protocols.get(name) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        for anc in names.objc.protocol_ancestors(name).into_iter().skip(1) {
            seen.extend(anc.members.iter().map(|m| m.name.as_str()));
        }
        for member in &info.members {
            if diagnostics.is_full() {
                break;
            }
            if !seen.insert(member.name.as_str()) {
                diagnostics.push(duplicate_member(member, name));
            }
        }
    }

    let mut classes: BTreeMap<String, ObjcClassInfo> = BTreeMap::new();
    let mut seen_export_runtimes: BTreeMap<String, Span> = BTreeMap::new();
    let mut seen_any_runtimes: BTreeMap<String, (Span, bool)> = BTreeMap::new();
    for module in modules {
        // M24: the module's `@link` attributes by the start of the name they precede; bindgen
        // writes one before each class, so each class finds its own without a scan.
        let links: BTreeMap<usize, &crate::syntax::LinkAttribute> = module
            .program
            .links
            .iter()
            .map(|attribute| (attribute.target.span.start, attribute))
            .collect();
        for class in &module.program.extern_classes {
            if diagnostics.is_full() {
                return;
            }
            let qualified = format!("{}.{}", module.name, class.name.text);
            // A duplicate name was reported at its registration; the first declaration stands.
            if classes.contains_key(&qualified)
                || declared_protocols.contains(&qualified)
                || !names
                    .handles
                    .get(&qualified)
                    .is_some_and(|info| names.handle_kinds[info.id].objc())
            {
                continue;
            }
            let runtime_name = class.runtime_name().to_owned();
            if !crate::objc::valid_class_name(&runtime_name) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::InvalidObjcClassName,
                    format!(
                        "'{runtime_name}' cannot be an Objective-C class name; the runtime name is a C identifier of at most {} bytes, as in extern \"NSWindow\" class Window : NSResponder",
                        crate::objc::MAX_CLASS_NAME_BYTES
                    ),
                    class
                        .runtime_name
                        .as_ref()
                        .map_or(class.name.span, |(_, span)| *span),
                ));
                continue;
            }
            let is_export = class.export.is_some();
            let runtime_span = class
                .runtime_name
                .as_ref()
                .map_or(class.name.span, |(_, span)| *span);
            if is_export {
                if let Some(&first_span) = seen_export_runtimes
                    .get(&runtime_name)
                    .or_else(|| seen_any_runtimes.get(&runtime_name).map(|(s, _)| s))
                {
                    diagnostics.push(
                        Diagnostic::of(
                            DiagnosticKind::DuplicateObjcRuntimeName,
                            format!(
                                "Objective-C runtime class name '{runtime_name}' is already declared in this build; give the 'extern class export' a unique runtime name"
                            ),
                            runtime_span,
                        )
                        .related(RelatedRole::FirstDefinedHere, "first declared here", first_span),
                    );
                    continue;
                }
                seen_export_runtimes.insert(runtime_name.clone(), runtime_span);
            } else if let Some(&first_span) = seen_export_runtimes.get(&runtime_name) {
                diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::DuplicateObjcRuntimeName,
                        format!(
                            "Objective-C runtime class name '{runtime_name}' is already exported by an 'extern class export' in this build"
                        ),
                        runtime_span,
                    )
                    .related(RelatedRole::FirstDefinedHere, "first declared here", first_span),
                );
                continue;
            }
            seen_any_runtimes
                .entry(runtime_name.clone())
                .or_insert((runtime_span, is_export));

            let TypeExprKind::Named(base_name) = &class.base.kind else {
                unreachable!("the parser reads the base of an extern class as a name")
            };
            let base = if base_name == crate::syntax::OBJC_OBJECT {
                if is_export {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ObjcClassBaseNotClass,
                        "the base of an 'extern class export' must be a declared extern class such as 'NSObject'; 'ObjC.Object' is 'id', not a concrete runtime superclass",
                        class.base.span,
                    ));
                    continue;
                }
                None
            } else if base_name == crate::syntax::OBJC_CLASS || base_name == crate::syntax::OBJC_SEL
            {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcClassBaseNotClass,
                    format!(
                        "the base of an extern class is 'ObjC.Object' or another extern class; '{base_name}' is not an object type"
                    ),
                    class.base.span,
                ));
                continue;
            } else if base_name == crate::syntax::OBJC_EXCEPTION {
                // M05: the object that a boundary caught has no class of the runtime.
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcClassBaseNotClass,
                    "the base of an extern class is 'ObjC.Object' or another extern class; 'ObjC.Exception' is the object that an exception boundary caught, not a class (declare NSException as an extern class to derive from it)",
                    class.base.span,
                ));
                continue;
            } else {
                match names.named_type(module.name, base_name, class.base.span) {
                    Ok(NamedType::Handle(info))
                        if names.handle_kinds[info.id].objc()
                            && !declared_protocols.contains(&info.name) =>
                    {
                        if let Err(error) =
                            info.require_visible("extern class", module.name, class.base.span)
                        {
                            diagnostics.push(error);
                            continue;
                        }
                        Some(info.name.clone())
                    }
                    Ok(NamedType::Handle(info)) if declared_protocols.contains(&info.name) => {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::ObjcClassBaseNotClass,
                            format!(
                                "the base of an extern class is 'ObjC.Object' or another extern class; '{base_name}' is an extern protocol (list protocols after 'with')"
                            ),
                            class.base.span,
                        ));
                        continue;
                    }
                    Ok(other) => {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::ObjcClassBaseNotClass,
                            format!(
                                "the base of an extern class is 'ObjC.Object' or another extern class; '{base_name}' is {}",
                                match other.kind() {
                                    "extern type" => "an extern type".to_owned(),
                                    kind => format!("a {kind}"),
                                }
                            ),
                            class.base.span,
                        ));
                        continue;
                    }
                    Err(error) => {
                        diagnostics.push(error);
                        continue;
                    }
                }
            };
            let mut class_protocols = Vec::new();
            let mut valid_protocols = true;
            for proto_expr in &class.protocols {
                let TypeExprKind::Named(proto_name) = &proto_expr.kind else {
                    unreachable!("the parser reads protocols after 'with' as names")
                };
                match names.named_type(module.name, proto_name, proto_expr.span) {
                    Ok(NamedType::Handle(info))
                        if names.objc.protocols.contains_key(&info.name) =>
                    {
                        if let Err(error) =
                            info.require_visible("extern protocol", module.name, proto_expr.span)
                        {
                            diagnostics.push(error);
                            valid_protocols = false;
                            break;
                        }
                        if !class_protocols.contains(&info.name) {
                            class_protocols.push(info.name.clone());
                        }
                    }
                    Ok(_) => {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::ObjcProtocolNotProtocol,
                            format!(
                                "'with' on an extern class names extern protocols; '{proto_name}' is not an extern protocol"
                            ),
                            proto_expr.span,
                        ));
                        valid_protocols = false;
                        break;
                    }
                    Err(error) => {
                        diagnostics.push(error);
                        valid_protocols = false;
                        break;
                    }
                }
            }
            if !valid_protocols {
                continue;
            }
            // M24: the parser keeps `@link` only before a plain `extern class`.
            let link = links
                .get(&class.name.span.start)
                .copied()
                .filter(|attribute| attribute.target.text == class.name.text);
            if let Some(error) = link.and_then(link_name_error) {
                diagnostics.push(error);
                continue;
            }
            let linked = |kind| {
                link.filter(|attribute| attribute.kind == kind)
                    .map(|attribute| attribute.library.clone())
            };
            let members = objc_member_infos(&class.members, module.name);
            for member in &members {
                if member.name == "Super" {
                    diagnostics.push(reserved_member(member));
                }
            }
            if is_export {
                let mut selectors: BTreeMap<&str, Span> = BTreeMap::new();
                for member in &members {
                    let sel_span = member
                        .declaration
                        .selector
                        .as_ref()
                        .map_or(member.span, |(_, s)| *s);
                    if let Some(&first_span) = selectors.get(member.selector.as_str()) {
                        diagnostics.push(
                            Diagnostic::of(
                                DiagnosticKind::DuplicateObjcSelector,
                                format!(
                                    "selector '{}' is declared more than once on '{}'",
                                    member.selector,
                                    type_display(&qualified)
                                ),
                                sel_span,
                            )
                            .related(
                                RelatedRole::FirstDefinedHere,
                                "first declared here",
                                first_span,
                            ),
                        );
                    } else {
                        selectors.insert(&member.selector, sel_span);
                    }
                }
            }
            classes.insert(
                qualified.clone(),
                ObjcClassInfo {
                    name: qualified,
                    runtime_name,
                    export: is_export,
                    base,
                    protocols: class_protocols,
                    sync: class.sync.is_some(),
                    main: class.main.is_some(),
                    trusted: class.trusted.is_some(),
                    weak: class.weak.is_some(),
                    library: linked(crate::syntax::LinkKind::Library),
                    framework: linked(crate::syntax::LinkKind::Framework),
                    depth: 0,
                    public: class.visibility == Visibility::Public,
                    span: class.name.span,
                    members,
                },
            );
        }
    }
    // The depth of each chain. A walk that does not reach the root within the limit either runs
    // in a cycle or is too deep; a class whose base failed above ends its chain there.
    let names_in_order: Vec<String> = classes.keys().cloned().collect();
    let mut rejected = BTreeSet::new();
    for name in &names_in_order {
        let mut depth = 1;
        let mut current = classes[name].base.clone();
        let mut cycle = false;
        while let Some(base) = current {
            if base == *name {
                cycle = true;
                break;
            }
            depth += 1;
            if depth > 2 * (MAX_CLASS_DEPTH + 1) {
                break;
            }
            current = classes.get(&base).and_then(|info| info.base.clone());
        }
        let info = &classes[name];
        if cycle {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::ObjcClassBaseCycle,
                format!(
                    "the bases of extern class '{}' lead back to itself; every chain ends at 'ObjC.Object'",
                    type_display(name)
                ),
                info.span,
            ));
            rejected.insert(name.clone());
        } else if depth > 2 * (MAX_CLASS_DEPTH + 1) {
            // The chain runs into a cycle that this class is not part of; the classes of the
            // cycle report it.
            rejected.insert(name.clone());
        } else if depth > MAX_CLASS_DEPTH {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::ObjcClassLimit,
                format!(
                    "extern class '{}' has {depth} classes in its chain of bases; the limit is {MAX_CLASS_DEPTH}; name a base nearer to the root, since a declared chain may skip classes of the host's hierarchy",
                    type_display(name)
                ),
                info.span,
            ));
            rejected.insert(name.clone());
        } else {
            classes.get_mut(name).expect("listed above").depth = depth;
        }
    }
    for name in &names_in_order {
        let info = &classes[name];
        if !info.sync
            && let Some(base) = &info.base
            && classes.get(base).is_some_and(|base| base.sync)
        {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::ObjcClassSyncBase,
                format!(
                    "extern class '{}' has the 'sync' base '{}', so it must be 'sync' too: 'ObjC.upcast' would let another thread use it; write 'extern class sync {}'",
                    type_display(name),
                    type_display(base),
                    name.rsplit('.').next().unwrap_or(name)
                ),
                info.span,
            ));
        }
    }
    // M09: an object of a class is an object of its base. A class with a `main` base that is not
    // `main` itself would let another thread use what only the main thread may.
    for name in &names_in_order {
        let info = &classes[name];
        if !info.main
            && let Some(base) = &info.base
            && classes.get(base).is_some_and(|base| base.main)
        {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::ObjcClassMainBase,
                format!(
                    "extern class '{}' has the 'main' base '{}', so it must be 'main' too: its objects are objects of that class, which only the main thread may use; write 'extern class main {}'",
                    type_display(name),
                    type_display(base),
                    name.rsplit('.').next().unwrap_or(name)
                ),
                info.span,
            ));
        }
    }
    for name in rejected {
        classes.remove(&name);
    }
    for name in &names_in_order {
        let Some(info) = classes.get(name) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        let mut base = info.base.as_deref();
        while let Some(current) = base.and_then(|base| classes.get(base)) {
            seen.extend(
                current
                    .members
                    .iter()
                    .filter(|member| {
                        // On an exported class, re-declaring an ancestor's instance selector is
                        // governed by the `override` rule (`validate_objc_exports`), not duplicate-member.
                        !(info.export
                            && !member.class_method
                            && info.members.iter().any(|m| m.selector == member.selector))
                    })
                    .map(|member| member.name.as_str()),
            );
            base = current.base.as_deref();
        }
        for member in &info.members {
            if diagnostics.is_full() {
                break;
            }
            if !seen.insert(member.name.as_str()) {
                diagnostics.push(duplicate_member(member, name));
            }
        }
    }
    names.objc.classes = classes;
    // M02: the categories. A category is a namespace of members, not a type; its name shares the
    // module's type names so that `Name.member` stays unambiguous.
    for module in modules {
        for category in &module.program.extern_categories {
            if diagnostics.is_full() {
                return;
            }
            let qualified = format!("{}.{}", module.name, category.name.text);
            if reserved_type_name(&category.name.text)
                || names.records.contains_key(&qualified)
                || names.unions.contains_key(&qualified)
                || names.handles.contains_key(&qualified)
                || names.type_aliases.contains_key(&qualified)
                || names.objc.categories.contains_key(&qualified)
            {
                diagnostics.push(names.duplicate_decl(&qualified, &category.name));
                continue;
            }
            names
                .decl_spans
                .insert(qualified.clone(), category.name.span);
            let TypeExprKind::Named(class_name) = &category.class.kind else {
                unreachable!("the parser reads the class of an extern category as a name")
            };
            let class = match names.named_type(module.name, class_name, category.class.span) {
                Ok(NamedType::Handle(info))
                    if names.handle_kinds[info.id].objc()
                        && names.objc.classes.contains_key(&info.name) =>
                {
                    if let Err(error) =
                        info.require_visible("extern class", module.name, category.class.span)
                    {
                        diagnostics.push(error);
                        continue;
                    }
                    info.name.clone()
                }
                Ok(_) => {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ObjcClassBaseNotClass,
                        format!(
                            "an extern category adds members to an extern class; '{class_name}' is not one"
                        ),
                        category.class.span,
                    ));
                    continue;
                }
                Err(error) => {
                    diagnostics.push(error);
                    continue;
                }
            };
            let members = objc_member_infos(&category.members, module.name);
            let mut seen = BTreeSet::new();
            for member in &members {
                if member.name == "Super" {
                    diagnostics.push(reserved_member(member));
                }
                if !seen.insert(member.name.as_str()) {
                    diagnostics.push(duplicate_member(member, &qualified));
                }
            }
            names.objc.categories.insert(
                qualified.clone(),
                crate::objc::ObjcCategoryInfo {
                    name: qualified,
                    class,
                    trusted: category.trusted.is_some(),
                    public: category.visibility == Visibility::Public,
                    span: category.name.span,
                    members,
                },
            );
        }
    }
}

/// M02: what the checker still has to validate of a member, by the id of the function that
/// stands for it on the class or category that declares it.
pub(in crate::check) struct ObjcMemberCheck {
    /// The span of the written selector, or of the name.
    pub(in crate::check) selector_span: Span,
    /// Whether the selector is written; a member with arguments must write it.
    pub(in crate::check) written: bool,
    /// The span of `@returns_retained` or `@returns_not_retained`.
    pub(in crate::check) returns: Option<Span>,
    /// Whether the function takes the receiver as its first parameter.
    pub(in crate::check) receiver: bool,
    /// Whether the declaring owner is an `extern class export` (M03).
    pub(in crate::check) export: bool,
}

fn qualify_objc_type_from(
    expression: &mut TypeExpr,
    from_module: &str,
    to_module: &str,
    names: &Names,
) {
    match &mut expression.kind {
        TypeExprKind::Named(name) => {
            if !name.starts_with(KEY_PATH)
                && crate::numeric::primitive(name).is_none()
                && crate::numeric::fixed_point_bits(name).is_none()
                && let Some(named) = names.quiet_named_type(from_module, name, expression.span)
                && named.info().visible_from(to_module)
            {
                *name = key_path(&named.info().name);
            }
        }
        TypeExprKind::Apply(head, args) => {
            if !head.text.starts_with(KEY_PATH)
                && !builtin_type_head(&head.text)
                && !head.text.starts_with('\'')
                && crate::numeric::primitive(&head.text).is_none()
                && crate::numeric::fixed_point_bits(&head.text).is_none()
                && let Ok(TypeHead::Type(named)) = names.type_head(from_module, head)
                && named.info().visible_from(to_module)
            {
                head.text = key_path(&named.info().name);
            }
            for arg in args.iter_mut() {
                qualify_objc_type_from(arg, from_module, to_module, names);
            }
        }
        TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => {}
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::FixedArray(inner, _)
        | TypeExprKind::List(inner) => qualify_objc_type_from(inner, from_module, to_module, names),
        TypeExprKind::Refined(refined) => {
            qualify_objc_type_from(&mut refined.base, from_module, to_module, names)
        }
        TypeExprKind::Tuple(items) => {
            for item in items.iter_mut() {
                qualify_objc_type_from(item, from_module, to_module, names);
            }
        }
        TypeExprKind::AnonymousUnion(items) => {
            for item in items.iter_mut() {
                qualify_objc_type_from(item, from_module, to_module, names);
            }
        }
        TypeExprKind::Function(params, ret) => {
            for param in params.iter_mut() {
                qualify_objc_type_from(param, from_module, to_module, names);
            }
            qualify_objc_type_from(ret, from_module, to_module, names);
        }
    }
}

/// M02: declares the functions that stand for message sends. A member `m` of the class `D` is
/// called as `C.m` for `D` and every class `C` that derives from it, with `Self` and the receiver
/// typed as `C`; each pair `(C, m)` is one function whose body is a `HostCall` that lowers to
/// `objc_msgSend` where it is called. Every member gets the function of its own class (or
/// category), which also carries the validation of the declaration; a pair of a derived class
/// and an inherited member is declared only when some expression of the program spells it.
/// Returns the checks of the declared members by function id. Without members nothing changes.
pub(in crate::check) fn declare_objc_sends(
    names: &mut Names,
    types: TypeContext<'_>,
    function_declarations: &mut Vec<(String, FunctionDecl)>,
    external_functions: &mut BTreeMap<usize, HostImport>,
    trusted_by_id: &mut BTreeMap<usize, u8>,
) -> BTreeMap<usize, ObjcMemberCheck> {
    let mut checks = BTreeMap::new();
    let member_names: BTreeSet<&str> = names
        .objc
        .classes
        .values()
        .flat_map(|class| class.members.iter())
        .chain(
            names
                .objc
                .categories
                .values()
                .flat_map(|category| category.members.iter()),
        )
        .chain(
            names
                .objc
                .protocols
                .values()
                .flat_map(|protocol| protocol.members.iter()),
        )
        .map(|member| member.name.as_str())
        .collect();
    if member_names.is_empty() {
        return checks;
    }
    // The pairs of an owner (the qualified name of a class, category or protocol) and a member name.
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let mut super_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for (qualified, class) in &names.objc.classes {
        for member in &class.members {
            pairs.insert((qualified.clone(), member.name.clone()));
        }
    }
    for (qualified, category) in &names.objc.categories {
        for member in &category.members {
            pairs.insert((qualified.clone(), member.name.clone()));
        }
    }
    for (qualified, protocol) in &names.objc.protocols {
        for member in &protocol.members {
            pairs.insert((qualified.clone(), member.name.clone()));
        }
    }
    // The inherited members and `Super` sends that the program names in some body.
    for (module, function) in function_declarations.iter() {
        let mut visit = |expression: &Expr| {
            let ExprKind::Field(_, field) = &expression.kind else {
                return;
            };
            if !member_names.contains(field.text.as_str()) {
                return;
            }
            let Some((path, _)) = expression_path(expression) else {
                return;
            };
            let Some((owner, member)) = path.rsplit_once('.') else {
                return;
            };
            if let Some((class_path, "Super")) = owner.rsplit_once('.')
                && let Some(class) = names.objc_class(module, class_path, expression.span)
                && names.objc.classes.get(&class).is_some_and(|c| c.export)
                && names
                    .objc
                    .base_instance_member_by_name(&class, member)
                    .is_some()
            {
                super_pairs.insert((class, member.to_owned()));
                return;
            }
            if let Some(owner_name) = names.objc_class(module, owner, expression.span) {
                if names.objc.member(&owner_name, member).is_some()
                    || names.objc.protocol_member(&owner_name, member).is_some()
                {
                    pairs.insert((owner_name, member.to_owned()));
                }
            }
        };
        function.body.visit(&mut visit);
        for contract in &function.contracts {
            contract.condition.visit(&mut visit);
        }
    }
    let named = |name: String, span: Span| TypeExpr {
        kind: TypeExprKind::Named(name),
        span,
    };
    let mut emit_send = |names: &mut Names,
                         owner: String,
                         receiver_type: String,
                         member: crate::objc::ObjcMemberInfo,
                         declaring: String,
                         trusted: bool,
                         own: bool,
                         public: bool,
                         class_method_runtime: Option<String>,
                         super_class: Option<String>,
                         main_thread: bool| {
        let declaration = &member.declaration;
        let span = declaration.name.span;
        let decl_module = if public {
            member.module.clone()
        } else {
            owner
                .rsplit_once('.')
                .map_or_else(|| member.module.clone(), |(module, _)| module.to_owned())
        };
        let this = |span: Span| named(key_path(&receiver_type), span);
        let instancetype = |result: &TypeExpr| match &result.kind {
            TypeExprKind::Named(word) if word == "Self" => this(result.span),
            TypeExprKind::Apply(head, arguments)
                if matches!(
                    arguments.as_ref(),
                    [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "Self"
                ) =>
            {
                TypeExpr {
                    kind: TypeExprKind::Apply(
                        head.clone(),
                        vec![this(arguments[0].span)].into_boxed_slice(),
                    ),
                    span: result.span,
                }
            }
            _ => result.clone(),
        };
        let mut result = match &declaration.result.kind {
            TypeExprKind::Apply(head, arguments)
                if arguments.len() == 2
                    && (head.text == "Result"
                        || head
                            .text
                            .strip_prefix(crate::stdlib::NAMESPACE)
                            .and_then(|rest| rest.strip_prefix(KEY_PATH))
                            == Some("Result")) =>
            {
                TypeExpr {
                    kind: TypeExprKind::Apply(
                        head.clone(),
                        vec![instancetype(&arguments[0]), arguments[1].clone()].into_boxed_slice(),
                    ),
                    span: declaration.result.span,
                }
            }
            _ => instancetype(&declaration.result),
        };
        if decl_module != member.module {
            qualify_objc_type_from(&mut result, &member.module, &decl_module, names);
        }
        // Clang's `ObjCMethodDecl::getMethodFamily` requires `isObjCObjectPointerType()`, which
        // excludes `BlockPointerType`: `alloc`/`new`/`copy`/`mutableCopy` methods returning a
        // Block pointer return `+0` autoreleased under `-fobjc-arc` unless `NS_RETURNS_RETAINED`
        // (`@returns_retained`) is written explicitly.
        let result_object = resolve_type(&result, &decl_module, names).is_ok_and(|ty| {
            let payload = crate::abi::objc_boundary_payload(&ty, &types).unwrap_or(&ty);
            crate::abi::objc_object_result(payload, &types)
        });
        let family = crate::objc::method_family(&member.selector).filter(|family| {
            result_object && (*family != crate::objc::Family::Init || !member.class_method)
        });
        let retained = match declaration.returns {
            Some((retained, _)) => retained,
            None => family.is_some(),
        };
        let mut parameters = Vec::new();
        if !member.class_method {
            let receiver = this(span);
            parameters.push(if family == Some(crate::objc::Family::Init) {
                TypeExpr {
                    span,
                    kind: TypeExprKind::Own(Box::new(receiver)),
                }
            } else {
                TypeExpr {
                    span,
                    kind: TypeExprKind::Reference(Box::new(receiver), false),
                }
            });
        }
        let takes_nothing = matches!(
            declaration.parameters.as_slice(),
            [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "unit"
        );
        if member.class_method || !takes_nothing {
            for mut param in declaration.parameters.iter().cloned() {
                if decl_module != member.module {
                    qualify_objc_type_from(&mut param, &member.module, &decl_module, names);
                }
                parameters.push(param);
            }
        }
        let id = function_declarations.len();
        let short = |qualified: &str| qualified.rsplit('.').next().unwrap_or(qualified).to_owned();
        let is_super = super_class.is_some();
        let display = if is_super {
            format!("{}.Super.{}", short(&owner), member.name)
        } else {
            format!("{}.{}", short(&owner), member.name)
        };
        let native_symbol = if is_super {
            "objc_msgSendSuper2"
        } else {
            "objc_msgSend"
        };
        external_functions.insert(
            id,
            HostImport {
                native_symbol: native_symbol.to_owned(),
                wasm_module: "tsuzuri".to_owned(),
                wasm_name: native_symbol.to_owned(),
                explicit: false,
                callbacks: false,
                counts: Vec::new(),
                view: None,
                data: None,
                library: None,
                framework: None,
                weak: false,
                last_error: false,
                returns_retained: retained,
                objc: Some(Box::new(crate::objc::ObjcSend {
                    selector: member.selector.clone(),
                    class: class_method_runtime,
                    super_class,
                    retained,
                    display,
                    owner: owner.clone(),
                    declaring,
                    main_thread,
                })),
                objc_boundary: false,
                com: None,
                com_out: None,
            },
        );
        if trusted {
            trusted_by_id.insert(id, 0);
        }
        if own {
            let is_export_owner = names
                .objc
                .classes
                .get(&owner)
                .is_some_and(|info| info.export);
            checks.insert(
                id,
                ObjcMemberCheck {
                    selector_span: declaration
                        .selector
                        .as_ref()
                        .map_or(span, |(_, span)| *span),
                    written: declaration.selector.is_some(),
                    returns: declaration.returns.map(|(_, span)| span),
                    receiver: !member.class_method,
                    export: is_export_owner,
                },
            );
        }
        let fn_name = if is_super {
            names
                .objc_super_sends
                .insert((owner.clone(), member.name.clone()), id);
            format!("$objc_super${}${}", owner.replace('.', "$"), member.name)
        } else {
            names
                .objc_sends
                .insert((owner.clone(), member.name.clone()), id);
            format!("$objc${}${}", owner.replace('.', "$"), member.name)
        };
        function_declarations.push((
            decl_module,
            FunctionDecl {
                doc: None,
                name: Ident {
                    text: fn_name,
                    span,
                    provenance: Provenance::Generated,
                },
                type_parameters: Vec::new(),
                regions: Vec::new(),
                recursion: None,
                visibility: if public {
                    Visibility::Public
                } else {
                    Visibility::Private
                },
                exported: false,
                constant: false,
                pure: false,
                parameters: parameters
                    .into_iter()
                    .enumerate()
                    .map(|(index, ty)| Parameter {
                        name: Ident {
                            text: format!("$host_arg{index}"),
                            span: ty.span,
                            provenance: Provenance::Generated,
                        },
                        mutable: false,
                        ty,
                        json: None,
                        bits: None,
                    })
                    .collect(),
                result,
                constraints: Vec::new(),
                body: Expr {
                    kind: ExprKind::Unit,
                    span,
                    depth: 1,
                },
                contracts: Vec::new(),
            },
        ));
    };
    for (owner, member_name) in pairs {
        if let Some(category) = names.objc.categories.get(&owner).cloned() {
            let Some(member) = category
                .members
                .iter()
                .find(|member| member.name == member_name)
                .cloned()
            else {
                continue;
            };
            let Some(runtime_name) = names.objc.runtime_name(&category.class).map(str::to_owned)
            else {
                continue;
            };
            let main_thread = names
                .objc
                .classes
                .get(&category.class)
                .is_some_and(|info| info.main);
            let public = category.public
                && names
                    .objc
                    .classes
                    .get(&category.class)
                    .is_none_or(|info| info.public);
            emit_send(
                names,
                owner.clone(),
                category.class,
                member.clone(),
                owner,
                category.trusted,
                true,
                public,
                member.class_method.then_some(runtime_name),
                None,
                main_thread,
            );
        } else if names.objc.protocols.contains_key(&owner) {
            let Some((declaring_proto, member)) = names
                .objc
                .protocol_member(&owner, &member_name)
                .map(|(p, m)| (p.clone(), m.clone()))
            else {
                continue;
            };
            let own = declaring_proto.name == owner;
            // A protocol has no runtime `Class` object for `+classMethod`; validate own class
            // members via a dummy runtime name, and only instance members are callable via `P.m`.
            if member.class_method && !own {
                continue;
            }
            let public = names
                .objc
                .protocols
                .get(&owner)
                .is_some_and(|info| info.public);
            emit_send(
                names,
                owner.clone(),
                owner,
                member.clone(),
                declaring_proto.name,
                declaring_proto.trusted,
                own,
                public,
                member
                    .class_method
                    .then(|| declaring_proto.runtime_name.clone()),
                None,
                false,
            );
        } else {
            let Some((declaring_class, member)) =
                names.objc.chain(&owner).into_iter().find_map(|class| {
                    class
                        .members
                        .iter()
                        .find(|m| m.name == member_name)
                        .map(|m| (class.clone(), m.clone()))
                })
            else {
                continue;
            };
            let own = declaring_class.name == owner;
            let Some(runtime_name) = names.objc.runtime_name(&owner).map(str::to_owned) else {
                continue;
            };
            let main_thread = names.objc.classes.get(&owner).is_some_and(|info| info.main);
            let public = names
                .objc
                .classes
                .get(&owner)
                .is_some_and(|info| info.public);
            emit_send(
                names,
                owner.clone(),
                owner,
                member.clone(),
                declaring_class.name,
                declaring_class.trusted,
                own,
                public,
                member.class_method.then_some(runtime_name),
                None,
                main_thread,
            );
        }
    }
    for (export_class, member_name) in super_pairs {
        let Some((declaring_base, member)) = names
            .objc
            .base_instance_member_by_name(&export_class, &member_name)
            .map(|(b, m)| (b.clone(), m.clone()))
        else {
            continue;
        };
        let Some(runtime_name) = names.objc.runtime_name(&export_class).map(str::to_owned) else {
            continue;
        };
        let main_thread = names
            .objc
            .classes
            .get(&export_class)
            .is_some_and(|info| info.main);
        let trusted = names
            .objc
            .classes
            .get(&export_class)
            .is_some_and(|info| info.trusted)
            && declaring_base.trusted;
        let public = names
            .objc
            .classes
            .get(&export_class)
            .is_some_and(|info| info.public);
        emit_send(
            names,
            export_class.clone(),
            export_class,
            member,
            declaring_base.name,
            trusted,
            false,
            public,
            None,
            Some(runtime_name),
            main_thread,
        );
    }
    checks
}

/// Resolves `(explicit_parameters, result)` of `member` when viewed on `self_type` (`Self` -> `self_type`).
pub(in crate::check) fn resolve_objc_member_types(
    member: &crate::objc::ObjcMemberInfo,
    self_type: &str,
    names: &Names,
) -> Result<(Vec<Type>, Type), Diagnostic> {
    // `Self` becomes `self_type` after resolution, not through a name that the member's module
    // looks up: that module need not see `self_type` (a private class that conforms to a protocol
    // of another module, G63). The placeholder is no identifier, so no written variable shares it.
    const SELF_PLACEHOLDER: &str = "<Self>";
    let this = |span: Span| TypeExpr {
        kind: TypeExprKind::Variable(SELF_PLACEHOLDER.to_owned()),
        span,
    };
    let instancetype = |result: &TypeExpr| match &result.kind {
        TypeExprKind::Named(word) if word == "Self" => this(result.span),
        TypeExprKind::Apply(head, arguments)
            if matches!(
                arguments.as_ref(),
                [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "Self"
            ) =>
        {
            TypeExpr {
                kind: TypeExprKind::Apply(
                    head.clone(),
                    vec![this(arguments[0].span)].into_boxed_slice(),
                ),
                span: result.span,
            }
        }
        _ => result.clone(),
    };
    let decl = &member.declaration;
    let result_expr = match &decl.result.kind {
        TypeExprKind::Apply(head, arguments)
            if arguments.len() == 2
                && (head.text == "Result"
                    || head
                        .text
                        .strip_prefix(crate::stdlib::NAMESPACE)
                        .and_then(|rest| rest.strip_prefix(KEY_PATH))
                        == Some("Result")) =>
        {
            TypeExpr {
                kind: TypeExprKind::Apply(
                    head.clone(),
                    vec![instancetype(&arguments[0]), arguments[1].clone()].into_boxed_slice(),
                ),
                span: decl.result.span,
            }
        }
        _ => instancetype(&decl.result),
    };
    let takes_nothing = !member.class_method
        && matches!(
            decl.parameters.as_slice(),
            [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "unit"
        );
    let mut params = Vec::new();
    if !takes_nothing {
        for p in &decl.parameters {
            params.push(resolve_type(p, &member.module, names)?);
        }
    }
    let result = resolve_type(&result_expr, &member.module, names)?;
    let this_type = Type::Handle(
        self_type.into(),
        names.handle_kinds[names.handles[self_type].id],
    );
    let result = crate::check::substitute_type_parameters(
        &result,
        &BTreeMap::from([(SELF_PLACEHOLDER.to_owned(), this_type)]),
    );
    Ok((params, result))
}

pub(in crate::check) fn format_objc_member_sig(
    params: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> String {
    if params.is_empty() {
        format!("unit -> {}", result.display(types))
    } else {
        let mut s = String::new();
        for p in params {
            s.push_str(&p.display(types));
            s.push_str(" -> ");
        }
        s.push_str(&result.display(types));
        s
    }
}

/// M03 specs 2 and 3: validates `extern class export` members (`override`, method families,
/// `= impl` function bindings and signatures, and required protocol members).
#[allow(clippy::too_many_arguments)]
pub(in crate::check) fn validate_objc_exports(
    names: &mut Names,
    function_declarations: &[(String, FunctionDecl)],
    external_functions: &BTreeMap<usize, HostImport>,
    default_reads: &BTreeMap<usize, Vec<bool>>,
    signatures: &[Scheme],
    types: &TypeContext<'_>,
    diagnostics: &mut Diagnostics,
) {
    let exported_names: Vec<String> = names
        .objc
        .classes
        .iter()
        .filter_map(|(name, info)| info.export.then_some(name.clone()))
        .collect();
    if exported_names.is_empty() {
        return;
    }
    let mut resolved_impls: Vec<(String, usize, usize)> = Vec::new();
    for class_name in &exported_names {
        if diagnostics.is_full() {
            return;
        }
        let Some(class_info) = names.objc.classes.get(class_name).cloned() else {
            continue;
        };
        let class_handle_kind = names.handle_kinds[names.handles[class_name].id];
        let self_ref = Type::Reference(
            Box::new(Type::Handle(class_name.as_str().into(), class_handle_kind)),
            false,
        );
        for (member_idx, member) in class_info.members.iter().enumerate() {
            if diagnostics.is_full() {
                return;
            }
            let Some(&send_id) = names
                .objc_sends
                .get(&(class_name.clone(), member.name.clone()))
            else {
                continue;
            };
            if signatures[send_id].is_poisoned() {
                continue;
            }
            if member.selector == "dealloc"
                || crate::objc::method_family(&member.selector).is_some()
            {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcExportFamilyUnsupported,
                    format!(
                        "member '{}' ('{}') of '{}' belongs to an ownership family or 'dealloc', which 'extern class export' does not support",
                        member.name,
                        member.selector,
                        type_display(class_name)
                    ),
                    member.span,
                ));
                continue;
            }
            let m_params = &signatures[send_id].signature.parameters[1..];
            let m_result = &signatures[send_id].signature.result;

            if let Some((base_class, base_member)) = names
                .objc
                .base_instance_member_by_selector(class_name, &member.selector)
            {
                if base_member.declaration.returns.is_some() {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ObjcExportFamilyUnsupported,
                        format!(
                            "member '{}' overrides '{}' of '{}', which carries an explicit '@returns_retained' or '@returns_not_retained' ownership contract",
                            member.name,
                            base_member.name,
                            type_display(&base_class.name)
                        ),
                        member.span,
                    ));
                    continue;
                }
                if !member.override_member {
                    diagnostics.push(
                        Diagnostic::of(
                            DiagnosticKind::ObjcMissingOverride,
                            format!(
                                "member '{}' ('{}') overrides '{}' of base class '{}'; write 'override' before the member",
                                member.name,
                                member.selector,
                                base_member.name,
                                type_display(&base_class.name)
                            ),
                            member.span,
                        )
                        .related(
                            RelatedRole::FirstDefinedHere,
                            "inherited member declared here",
                            base_member.span,
                        ),
                    );
                } else if let Ok((base_params, base_result)) =
                    resolve_objc_member_types(base_member, class_name, names)
                    && (m_params != base_params.as_slice() || m_result != &base_result)
                {
                    diagnostics.push(
                        Diagnostic::of(
                            DiagnosticKind::ObjcOverrideMismatch,
                            format!(
                                "override '{}' has type '{}', but base class '{}' declares selector '{}' as '{}'",
                                member.name,
                                format_objc_member_sig(m_params, m_result, types),
                                type_display(&base_class.name),
                                member.selector,
                                format_objc_member_sig(&base_params, &base_result, types)
                            ),
                            member.span,
                        )
                        .related(
                            RelatedRole::FirstDefinedHere,
                            "inherited member declared here",
                            base_member.span,
                        ),
                    );
                }
            } else if let Some(ovr_span) = member.declaration.override_span {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcOverrideWithoutBase,
                    format!(
                        "member '{}' ('{}') is marked 'override', but no declared base class of '{}' has an instance member with selector '{}'",
                        member.name,
                        member.selector,
                        type_display(class_name),
                        member.selector
                    ),
                    ovr_span,
                ));
            }

            if let Some(bad_param) = m_params
                .iter()
                .find(|p| !crate::abi::objc_imp_parameter(p, types))
            {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcImplType,
                    format!(
                        "exported Objective-C method '{}' cannot receive parameter of type {}; exported methods take scalars, 'bool', 'ObjC.Sel', 'ObjC.Class', borrowed objects/protocols/Blocks, mutable scalar borrows, or '@c_layout' records by value",
                        member.name,
                        bad_param.display(types)
                    ),
                    member.span,
                ));
                continue;
            }
            if !crate::abi::objc_imp_result(m_result, types) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcImplType,
                    format!(
                        "exported Objective-C method '{}' cannot return {}; exported methods return 'unit', scalars, 'bool', 'ObjC.Sel', 'ObjC.Class', Objective-C objects (or 'Maybe' of one), or '@c_layout' records by value",
                        member.name,
                        m_result.display(types)
                    ),
                    member.span,
                ));
                continue;
            }

            let Some(imp_ident) = &member.declaration.implementation else {
                continue;
            };
            let is_builtin = Builtin::ALL.iter().any(|b| b.name() == imp_ident.text)
                || qualified_builtin(&imp_ident.text).is_some()
                || names
                    .declaration_key(&member.module, &imp_ident.text)
                    .is_some_and(|c| qualified_builtin(&c).is_some());
            if is_builtin {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::FnptrArgument,
                    "an Objective-C method implementation requires a concrete top-level user function; built-in functions cannot be bound directly",
                    imp_ident.span,
                ));
                continue;
            }
            let imp_lookup = if imp_ident.text.contains('.') || imp_ident.text.contains(':') {
                if let Err(err) = names.check_path(&member.module, &imp_ident.text, imp_ident.span)
                {
                    diagnostics.push(err);
                    continue;
                }
                match names.declaration_key(&member.module, &imp_ident.text) {
                    Some(canonical) => names.function(&member.module, &canonical, imp_ident.span),
                    None => Ok(None),
                }
            } else {
                Ok(names.local_function(&member.module, &imp_ident.text))
            };
            let imp_id = match imp_lookup {
                Ok(Some(id)) => id,
                Ok(None) => {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::UnknownFunction,
                        format!("unknown function '{}'", imp_ident.text),
                        imp_ident.span,
                    ));
                    continue;
                }
                Err(error) => {
                    diagnostics.push(error);
                    continue;
                }
            };
            if names.constants.contains(&imp_id) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::FnptrArgument,
                    "an Objective-C method implementation requires a concrete top-level user function, not a constant",
                    imp_ident.span,
                ));
                continue;
            }
            let (imp_mod, imp_decl) = &function_declarations[imp_id];
            let plain_user_fn = names.origin(imp_mod) == ModuleOrigin::User
                && imp_decl.name.provenance == Provenance::User
                && !external_functions.contains_key(&imp_id)
                && signatures[imp_id].variables.is_empty()
                && imp_decl.constraints.is_empty()
                && imp_decl.regions.is_empty();
            if !plain_user_fn {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::FnptrArgument,
                    "an Objective-C method implementation requires a concrete top-level user function without type parameters, constraints, regions, or 'extern'",
                    imp_ident.span,
                ));
                continue;
            }
            if signatures[imp_id].is_poisoned() {
                continue;
            }
            let mut expected_params = vec![self_ref.clone(), Type::Integer(64, true)];
            expected_params.extend_from_slice(m_params);
            let actual_params: Vec<Type> = signatures[imp_id]
                .signature
                .parameters
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    if imp_decl.pure
                        && default_reads.get(&imp_id).and_then(|r| r.get(idx)).copied()
                            == Some(true)
                        && let Type::Reference(inner, false) = p
                        && crate::abi::c_layout_record(inner, types)
                    {
                        (**inner).clone()
                    } else {
                        p.clone()
                    }
                })
                .collect();
            let actual_result = &signatures[imp_id].signature.result;
            if actual_params != expected_params || actual_result != m_result {
                let expected_ty = Type::function(expected_params, m_result.clone());
                let found_ty = Type::function(actual_params, actual_result.clone());
                diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::ObjcImplType,
                        format!(
                            "implementation '{}' for '{}.{}' has type {}, expected {}",
                            imp_ident.text,
                            type_display(class_name),
                            member.name,
                            found_ty.display(types),
                            expected_ty.display(types)
                        ),
                        imp_ident.span,
                    )
                    .expected_found(expected_ty.display(types), found_ty.display(types)),
                );
                continue;
            }
            resolved_impls.push((class_name.clone(), member_idx, imp_id));
            names
                .objc_impl_classes
                .entry(imp_id)
                .or_default()
                .insert(class_name.clone());
        }

        check_objc_protocol_conformance(class_name, &class_info, true, names, types, diagnostics);
    }
    for (class_name, member_idx, imp_id) in resolved_impls {
        if let Some(info) = names.objc.classes.get_mut(&class_name) {
            info.members[member_idx].implementation = Some(imp_id);
        }
    }
}

/// G63: checks that a class with `with P, Q` declares, on itself or a superclass, every required
/// member of those protocols and of their base protocols, with the protocol's types (`E1008`
/// `objc_protocol_member_missing`, `E1003` `objc_protocol_member_mismatch`). `export` adds the
/// `extern class export` rule that a protocol member the class implements itself carries no
/// ownership contract.
fn check_objc_protocol_conformance(
    class_name: &str,
    class_info: &crate::objc::ObjcClassInfo,
    export: bool,
    names: &Names,
    types: &TypeContext<'_>,
    diagnostics: &mut Diagnostics,
) {
    let mut required_protocols = Vec::new();
    let mut seen_protos = BTreeSet::new();
    for proto_name in &class_info.protocols {
        for anc in names.objc.protocol_ancestors(proto_name) {
            if seen_protos.insert(anc.name.clone()) {
                required_protocols.push(anc.clone());
            }
        }
    }
    for proto in &required_protocols {
        for pm in &proto.members {
            if diagnostics.is_full() {
                return;
            }
            if pm.optional {
                continue;
            }
            let found = names.objc.chain(class_name).into_iter().find_map(|cls| {
                cls.members
                    .iter()
                    .find(|cm| cm.class_method == pm.class_method && cm.selector == pm.selector)
                    .map(|cm| (cls.name.clone(), cm.clone()))
            });
            let Some((declaring_cls, cm)) = found else {
                let message = if export {
                    format!(
                        "extern class export '{}' conforms to '{}' but has no implementation for required selector '{}' ('{}')",
                        type_display(class_name),
                        type_display(&proto.name),
                        pm.selector,
                        pm.name
                    )
                } else {
                    format!(
                        "extern class '{}' conforms to '{}' but neither it nor a superclass declares required selector '{}' ('{}')",
                        type_display(class_name),
                        type_display(&proto.name),
                        pm.selector,
                        pm.name
                    )
                };
                diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::ObjcProtocolMemberMissing,
                        message,
                        class_info.span,
                    )
                    .related(
                        RelatedRole::DeclaredHere,
                        "required by protocol here",
                        pm.span,
                    ),
                );
                continue;
            };
            if export && declaring_cls == class_name && pm.declaration.returns.is_some() {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ObjcExportFamilyUnsupported,
                    format!(
                        "protocol member '{}' ('{}') of '{}' carries an explicit '@returns_retained' or '@returns_not_retained' ownership contract, which 'extern class export' does not support",
                        pm.name,
                        pm.selector,
                        type_display(&proto.name)
                    ),
                    cm.span,
                ));
                continue;
            }
            if let (Ok((pm_params, pm_result)), Ok((cm_params, cm_result))) = (
                resolve_objc_member_types(pm, class_name, names),
                resolve_objc_member_types(&cm, class_name, names),
            ) && !conforming_member(&cm_params, &cm_result, &pm_params, &pm_result, types)
            {
                let report_span = if declaring_cls == class_name {
                    cm.span
                } else {
                    class_info.span
                };
                diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::ObjcProtocolMemberMismatch,
                        format!(
                            "member '{}' ('{}') has type '{}', but protocol '{}' requires '{}'",
                            cm.name,
                            pm.selector,
                            format_objc_member_sig(&cm_params, &cm_result, types),
                            type_display(&proto.name),
                            format_objc_member_sig(&pm_params, &pm_result, types)
                        ),
                        report_span,
                    )
                    .related(
                        RelatedRole::DeclaredHere,
                        "required by protocol here",
                        pm.span,
                    ),
                );
            }
        }
    }
}

/// G63: whether a class member with `found` types implements a protocol member with `required`
/// types. An exception boundary (`Result<R, ObjC.Exception>`, M05) only changes how a call is
/// lowered, so the results compare without it. As Clang allows in an override, the class may
/// promise more than the protocol: a result `T` for the protocol's `Maybe<T>`, and a parameter
/// `Maybe<T>` for the protocol's `T`. A member carries `Maybe` only of an object, class,
/// selector or Block, which a message passes as one pointer either way.
fn conforming_member(
    found_params: &[Type],
    found_result: &Type,
    required_params: &[Type],
    required_result: &Type,
    types: &TypeContext<'_>,
) -> bool {
    let nullable = |maybe: &Type, plain: &Type| {
        crate::abi::std_maybe_payload(maybe, types).is_some_and(|payload| payload == plain)
    };
    let method_result = |result| crate::abi::objc_boundary_payload(result, types).unwrap_or(result);
    let (found_result, required_result) =
        (method_result(found_result), method_result(required_result));
    found_params.len() == required_params.len()
        && found_params
            .iter()
            .zip(required_params)
            .all(|(found, required)| found == required || nullable(found, required))
        && (found_result == required_result || nullable(required_result, found_result))
}

/// G63: the protocol conformance of plain `extern class` declarations; `validate_objc_exports`
/// checks the `extern class export` ones.
pub(in crate::check) fn validate_objc_conformance(
    names: &Names,
    types: &TypeContext<'_>,
    diagnostics: &mut Diagnostics,
) {
    for (class_name, class_info) in &names.objc.classes {
        if diagnostics.is_full() {
            return;
        }
        if class_info.export || class_info.protocols.is_empty() {
            continue;
        }
        check_objc_protocol_conformance(class_name, class_info, false, names, types, diagnostics);
    }
}

/// M02 specs 2 and 5: checks the declaration of a member with its resolved types: the selector's
/// shape and length, that its colons count the C arguments, the types that a message carries,
/// and that an ownership attribute stands before an object result.
pub(in crate::check) fn validate_objc_member(
    function: &FunctionDecl,
    signature: &Signature,
    check: &ObjcMemberCheck,
    send: &crate::objc::ObjcSend,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    let span = function.name.span;
    objc_selector(&send.selector, check.selector_span)?;
    let parameters = &signature.parameters[usize::from(check.receiver)..];
    let arguments = parameters
        .iter()
        .filter(|parameter| **parameter != Type::Unit)
        .count();
    if !check.written && arguments > 0 {
        return Err(Diagnostic::of(
            DiagnosticKind::ObjcSelectorArity,
            format!(
                "member '{}' takes arguments, so it writes its selector before the name, as in \"setTitle:\" set_title :: ref NSString -> unit",
                send.display
            ),
            span,
        ));
    }
    if check.export {
        if let Some(bad_param) = parameters
            .iter()
            .find(|p| **p != Type::Unit && !crate::abi::objc_imp_parameter(p, types))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcImplType,
                format!(
                    "exported Objective-C method '{}' cannot receive parameter of type {}; exported methods take scalars, 'bool', 'ObjC.Sel', 'ObjC.Class', borrowed objects/protocols/Blocks, mutable scalar borrows, or '@c_layout' records by value",
                    send.display,
                    bad_param.display(types)
                ),
                span,
            ));
        }
        if !crate::abi::objc_imp_result(&signature.result, types) {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcImplType,
                format!(
                    "exported Objective-C method '{}' cannot return {}; exported methods return 'unit', scalars, 'bool', 'ObjC.Sel', 'ObjC.Class', Objective-C objects (or 'Maybe' of one), or '@c_layout' records by value",
                    send.display,
                    signature.result.display(types)
                ),
                span,
            ));
        }
    }
    // M05: a boundary's message returns `R` of `Result<R, ObjC.Exception>`.
    let result =
        crate::abi::objc_boundary_payload(&signature.result, types).unwrap_or(&signature.result);
    match crate::abi::objc_member_types(parameters, result, types) {
        Ok(()) => {}
        Err(crate::abi::ObjcMemberError::OwnedArgument) => {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcOwnedObjectArgument,
                "a message borrows its Objective-C arguments; write the parameter as 'ref C' or 'Maybe<ref C>'",
                span,
            ));
        }
        Err(crate::abi::ObjcMemberError::InoutObject) => return Err(objc_inout_object(span)),
        Err(crate::abi::ObjcMemberError::Position) => return Err(objc_position(span)),
        Err(crate::abi::ObjcMemberError::Type) => {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcMemberType,
                format!(
                    "member '{}' has a type that a message cannot carry; parameters are scalars, objects as 'ref C', handles, 'ref' and 'ref mut' records and scalars, buffers, callbacks and '@c_layout' records by value, and results are scalars, unit, objects, handles and '@c_layout' records; a record without '@c_layout' and a buffer result are not passed as hidden pointers",
                    send.display
                ),
                span,
            ));
        }
    }
    let colons = crate::objc::selector_arity(&send.selector);
    let lowered = crate::abi::objc_c_arguments(parameters, types);
    if lowered != colons {
        if arguments > colons {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcVariadicMethod,
                format!(
                    "member '{}' takes {arguments} arguments, but its selector '{}' has {colons} colon(s); arguments beyond the colons would be variadic, which a member cannot declare",
                    send.display, send.selector
                ),
                check.selector_span,
            ));
        }
        let buffers = parameters.iter().any(|parameter| {
            crate::abi::extern_buffer_parameter(parameter, types).is_some()
                || crate::abi::c_layout_array_buffer(parameter, types).is_some()
        });
        return Err(Diagnostic::of(
            DiagnosticKind::ObjcSelectorArity,
            format!(
                "the selector '{}' of member '{}' has {colons} colon(s), but the member passes {lowered} C argument(s){}; write one colon for each",
                send.selector,
                send.display,
                if buffers {
                    " (a buffer passes two: its pointer and its length)"
                } else {
                    ""
                }
            ),
            check.selector_span,
        ));
    }
    if let Some(attribute) = check.returns
        && !crate::abi::objc_object_result(result, types)
        && !crate::abi::objc_block_result(result, types)
    {
        return Err(Diagnostic::of(
            DiagnosticKind::ObjcReturnsRetainedNotObject,
            "'@returns_retained' and '@returns_not_retained' say who owns an Objective-C object result; this member returns no extern class value, so remove the attribute",
            attribute,
        ));
    }
    Ok(())
}

/// M02: the members of an `extern class` or `extern category` of `module`, as declared.
pub(in crate::check) fn objc_member_infos(
    members: &[crate::syntax::ObjcMember],
    module: &str,
) -> Vec<crate::objc::ObjcMemberInfo> {
    members
        .iter()
        .map(|member| crate::objc::ObjcMemberInfo {
            name: member.name.text.clone(),
            selector: member.selector().to_owned(),
            class_method: member.class_method.is_some(),
            optional: member.optional_span.is_some(),
            override_member: member.override_span.is_some(),
            implementation: None,
            module: module.to_owned(),
            span: member.name.span,
            declaration: member.clone(),
        })
        .collect()
}

pub(in crate::check) fn com_position(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ComInterfacePosition,
        "COM interface types and 'Com.Iid' are valid only as 'ref I' or 'Maybe<ref I>' parameters, 'Com.Iid<I>' parameters, or 'Result<I, i32>' / 'Result<Maybe<I>, i32>' results of 'extern' functions and 'extern interface' methods",
        span,
    )
}

pub(in crate::check) fn com_misuse_error(misuse: crate::abi::ComMisuse, span: Span) -> Diagnostic {
    match misuse {
        crate::abi::ComMisuse::OwnedArgument => Diagnostic::of(
            DiagnosticKind::ComOwnedInterfaceArgument,
            "COM functions and methods do not consume `[in]` interface pointers; write the parameter as 'ref I' or 'Maybe<ref I>'",
            span,
        ),
        crate::abi::ComMisuse::DirectResult => Diagnostic::of(
            DiagnosticKind::ComInterfaceResult,
            "COM interface results pass through an `[out]` pointer with an HRESULT; declare the result as 'Result<I, i32>' or 'Result<Maybe<I>, i32>'",
            span,
        ),
        crate::abi::ComMisuse::TargetNotInterface => Diagnostic::of(
            DiagnosticKind::ComTargetNotInterface,
            "'Com.Iid' requires a COM interface ('extern interface' or 'Com.IUnknown')",
            span,
        ),
        crate::abi::ComMisuse::IidMismatch => Diagnostic::of(
            DiagnosticKind::ComIidMismatch,
            "a 'Com.Iid<I>' parameter must be passed by value to an 'extern' function or COM method whose result is 'Result<I, i32>' or 'Result<Maybe<I>, i32>' for the same interface 'I'",
            span,
        ),
        crate::abi::ComMisuse::Position => com_position(span),
    }
}

/// W25 Phase 2: returns the first non-interface `T` inside `Com.Iid<T>` anywhere in `root`.
pub(in crate::check) fn com_iid_misuse(
    root: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<Option<Type>, Diagnostic> {
    if !types
        .records
        .iter()
        .rev()
        .any(|record| record.origin == ModuleOrigin::Std && record.name == "Com.Iid")
    {
        return Ok(None);
    }
    pub(in crate::check) const MAX_TYPES: usize = 65_536;
    let mut seen = BTreeSet::new();
    let mut pending = vec![root.clone()];
    while let Some(ty) = pending.pop() {
        if seen.contains(&ty) {
            continue;
        }
        if seen.len() >= MAX_TYPES {
            return Err(Diagnostic::of(
                DiagnosticKind::RecursiveTypeExpansionLimit,
                format!(
                    "checking 'Com.Iid' type arguments reaches more than {MAX_TYPES} types; simplify the type"
                ),
                span,
            ));
        }
        seen.insert(ty.clone());
        if let Some(target) = ty.com_iid_target(types)
            && !target.is_com_interface()
            && !target.contains_unknown()
        {
            return Ok(Some(target.clone()));
        }
        match &ty {
            Type::Record(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.record_fields(*id, arguments));
            }
            Type::Union(id, arguments) if !arguments.is_empty() => {
                pending.extend(arguments.iter().cloned());
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten());
            }
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _)
            | Type::Shared(inner, _)
            | Type::Once(inner)
            | Type::FnPtr(inner)
            | Type::Reference(inner, _) => pending.push((**inner).clone()),
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Function(parameters, result) => {
                pending.extend(parameters.iter().cloned());
                pending.push((**result).clone());
            }
            _ => {}
        }
    }
    Ok(None)
}

/// W25/W26: validates `Com.clone`, `Com.cast`, `Com.create`, `Com.iid`, and `Com.object` call sites
/// and type arguments.
pub(in crate::check) fn validate_com_builtins(
    functions: &[CheckedFunction],
    com: &crate::com::ComInterfaces,
    statics: &BTreeMap<usize, StaticData>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    let com_builtin = |expr: &TypedExpr| match &expr.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin.is_com() && instance.builtin != Builtin::ComAnchorError =>
        {
            Some(instance.clone())
        }
        _ => None,
    };
    let iface_of = |ty: &Type, builtin: Builtin, span: Span| -> Result<(), Diagnostic> {
        if ty.contains_unknown() || ty.is_com_interface() {
            Ok(())
        } else {
            Err(Diagnostic::of(
                DiagnosticKind::ComTargetNotInterface,
                format!(
                    "'{}' works on COM interfaces ('extern interface' or 'Com.IUnknown'); {} is not one",
                    builtin.name(),
                    ty.display(types)
                ),
                span,
            ))
        }
    };
    let methods_record_iface = |ty: &Type, span: Span| -> Result<String, Diagnostic> {
        match ty {
            Type::Record(id, args) if args.is_empty() => {
                if let Some(iface) = &types.records[*id].com_methods_for {
                    return Ok(iface.clone());
                }
            }
            _ => {}
        }
        Err(Diagnostic::of(
            DiagnosticKind::ComTargetNotInterface,
            format!(
                "'Com.object' requires an 'I.Methods' table (or a tuple of 2 to {} 'I.Methods' tables); {} is not one",
                crate::com::MAX_COM_OBJECT_INTERFACES,
                ty.display(types)
            ),
            span,
        ))
    };
    for function in functions {
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && let Some(instance) = com_builtin(callee)
            {
                let builtin = instance.builtin;
                let expected_arity = builtin.scheme().parameters.len();
                if arguments.len() != expected_arity {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ComBuiltinNotCalled,
                        format!(
                            "'{}' must be called directly with all its arguments; it cannot be used as a function value or applied in part",
                            builtin.name()
                        ),
                        expr.span,
                    ));
                }
                match builtin {
                    Builtin::ComClone => {
                        iface_of(&instance.types[0], builtin, arguments[0].span)?;
                        pending.push(&arguments[0]);
                    }
                    Builtin::ComCast => {
                        iface_of(&instance.types[0], builtin, arguments[0].span)?;
                        iface_of(&instance.types[1], builtin, expr.span)?;
                        pending.push(&arguments[0]);
                    }
                    Builtin::ComCreate => {
                        iface_of(&instance.types[0], builtin, expr.span)?;
                        let Some(clsid) = constant_string(&arguments[0], statics) else {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ComClsidNotConstant,
                                "'Com.create' requires a compile-time CLSID string literal without interpolation or a 'const' string",
                                arguments[0].span,
                            ));
                        };
                        if crate::com::parse_uuid(&clsid).is_none() {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ComInvalidClsid,
                                format!(
                                    "invalid CLSID '{clsid}' in 'Com.create'; expected 'xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx' without braces"
                                ),
                                arguments[0].span,
                            ));
                        }
                        pending.push(&arguments[1]);
                    }
                    Builtin::ComIid => {
                        iface_of(&instance.types[0], builtin, expr.span)?;
                    }
                    Builtin::ComObject => {
                        let methods_ty = &instance.types[0];
                        let result_ty = &instance.types[1];
                        if !methods_ty.contains_unknown() && !result_ty.contains_unknown() {
                            let mut ifaces: Vec<String> = Vec::new();
                            let mut method_records: Vec<usize> = Vec::new();
                            match methods_ty {
                                Type::Tuple(elems) => {
                                    if elems.len() > crate::com::MAX_COM_OBJECT_INTERFACES {
                                        return Err(Diagnostic::of(
                                            DiagnosticKind::InterfaceLimit,
                                            format!(
                                                "'Com.object' supports at most {} interfaces, found {}",
                                                crate::com::MAX_COM_OBJECT_INTERFACES,
                                                elems.len()
                                            ),
                                            arguments[1].span,
                                        ));
                                    }
                                    if elems.len() < 2 {
                                        let _ =
                                            methods_record_iface(methods_ty, arguments[1].span)?;
                                    }
                                    for elem in elems {
                                        let iface = methods_record_iface(elem, arguments[1].span)?;
                                        let Type::Record(id, _) = elem else {
                                            unreachable!()
                                        };
                                        ifaces.push(iface);
                                        method_records.push(*id);
                                    }
                                }
                                _ => {
                                    let iface =
                                        methods_record_iface(methods_ty, arguments[1].span)?;
                                    let Type::Record(id, _) = methods_ty else {
                                        unreachable!()
                                    };
                                    ifaces.push(iface);
                                    method_records.push(*id);
                                }
                            }
                            let mut seen = BTreeSet::new();
                            for iface in &ifaces {
                                if !seen.insert(iface.as_str()) {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::ComDuplicateInterface,
                                        format!("duplicate interface '{iface}' in 'Com.object'"),
                                        arguments[1].span,
                                    ));
                                }
                            }
                            for (i, left) in ifaces.iter().enumerate() {
                                let ancestors = com.ancestors(left);
                                for (j, right) in ifaces.iter().enumerate() {
                                    if i != j && ancestors.iter().any(|anc| anc == right) {
                                        return Err(Diagnostic::of(
                                            DiagnosticKind::ComRedundantInterface,
                                            format!(
                                                "redundant interface '{right}' in 'Com.object': '{left}' already inherits from '{right}'"
                                            ),
                                            arguments[1].span,
                                        ));
                                    }
                                }
                            }
                            iface_of(result_ty, builtin, expr.span)?;
                            let expected_iface = Type::Handle(
                                ifaces[0].clone().into(),
                                crate::syntax::HandleKind::Interface,
                            );
                            if *result_ty != expected_iface {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TypeMismatch,
                                    format!(
                                        "'Com.object' result type '{}' does not match first methods table interface '{}'",
                                        result_ty.display(types),
                                        expected_iface.display(types)
                                    ),
                                    expr.span,
                                ));
                            }
                            for rec_id in method_records {
                                for (field_name, field_ty) in &types.records[rec_id].fields {
                                    if !crate::abi::fnptr(field_ty, types) {
                                        return Err(Diagnostic::of(
                                            DiagnosticKind::FnptrSignature,
                                            format!(
                                                "method '{field_name}' of '{}' has signature {}, which cannot be implemented as a C callback",
                                                types.records[rec_id].name,
                                                field_ty.display(types)
                                            ),
                                            arguments[1].span,
                                        ));
                                    }
                                }
                            }
                        }
                        pending.push(&arguments[0]);
                        pending.push(&arguments[1]);
                    }
                    _ => unreachable!("is_com lists the built-ins of Com"),
                }
                continue;
            }
            if let Some(instance) = com_builtin(expr) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ComBuiltinNotCalled,
                    format!(
                        "'{}' must be called directly with all its arguments; it cannot be used as a function value or applied in part",
                        instance.builtin.name()
                    ),
                    expr.span,
                ));
            }
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
                && instance.builtin == Builtin::SimdAlignr
                && let [Type::Simd(vector), Type::Length(offset)] = instance.types.as_slice()
                && *offset > u64::from(vector.lanes())
            {
                let span = arguments.get(2).map_or(expr.span, |arg| arg.span);
                return Err(Diagnostic::of(
                    DiagnosticKind::SimdLaneCountMismatch,
                    format!(
                        "'Simd.alignr' offset {offset} is out of range 0..={} for {}",
                        vector.lanes(),
                        vector.name()
                    ),
                    span,
                ));
            }
            expr.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// W26: reserves record IDs and `names.records` entries for each `extern interface`'s synthesized
/// `I.Methods` record type so declarations can name `I.Methods` in type positions.
pub(in crate::check) fn register_com_methods_names(base_record_count: usize, names: &mut Names) {
    if names.com.is_empty() {
        return;
    }
    let entries: Vec<(String, String, Visibility)> = names
        .com
        .interfaces
        .iter()
        .map(|(qualified, info)| {
            let module = qualified.rsplit_once('.').map_or("", |(m, _)| m).to_owned();
            let visibility = if info.public {
                Visibility::Public
            } else {
                Visibility::Private
            };
            (qualified.clone(), module, visibility)
        })
        .collect();
    for (offset, (qualified, module, visibility)) in entries.into_iter().enumerate() {
        let methods_name = format!("{qualified}.Methods");
        let id = base_record_count + offset;
        names.records.insert(
            methods_name.clone(),
            NameInfo {
                id,
                name: methods_name.clone(),
                module,
                visibility,
            },
        );
        names.record_arities.push(0);
        names.record_names.push(methods_name);
        names.record_lengths.push(Box::default());
    }
}

/// W26: resolves every `InterfaceSlot`'s parameter/result types and synthesizes each `I.Methods`
/// `CheckedRecord` in exact `BTreeMap` order matching `register_com_methods_names`.
pub(in crate::check) fn synthesize_com_methods_records(
    names: &mut Names,
    records: &mut Vec<CheckedRecord>,
    unions: &[CheckedUnion],
) {
    if names.com.is_empty() {
        return;
    }
    let keys: Vec<String> = names.com.interfaces.keys().cloned().collect();
    // Pass 1: push every synthesized `I.Methods` record shell first so `records.len()` matches
    // `names.record_names.len()` before Pass 2 inspects method result types (e.g. `Result<I.Methods, i32>`).
    let mut rec_ids: Vec<(String, usize)> = Vec::with_capacity(keys.len());
    for qualified in &keys {
        let info = &names.com.interfaces[qualified];
        let module = qualified.rsplit_once('.').map_or("", |(m, _)| m);
        let visibility = if info.public {
            Visibility::Public
        } else {
            Visibility::Private
        };
        let origin = names.origin(module);
        let rec_id = records.len();
        records.push(CheckedRecord {
            name: format!("{qualified}.Methods"),
            visibility,
            origin,
            parameters: Vec::new(),
            fields: Vec::new(),
            span: info.span,
            user_drop: false,
            c_layout: None,
            packed: None,
            has_soa: false,
            soa_for: None,
            newtype: None,
            com_methods_for: Some(qualified.clone()),
            region_count: 0,
            field_regions: Vec::new(),
            exclusive_regions: 0,
            region_targets: Vec::new(),
            field_targets: Vec::new(),
            size: None,
            recursive: Default::default(),
            facts: Default::default(),
        });
        rec_ids.push((qualified.clone(), rec_id));
    }
    // Pass 2: resolve slot signatures and populate each synthesized `I.Methods` record's fields.
    for (qualified, rec_id) in rec_ids {
        let info = names.com.interfaces[&qualified].clone();
        let self_ref = Type::Reference(
            Box::new(Type::Handle(
                qualified.clone().into(),
                crate::syntax::HandleKind::Interface,
            )),
            false,
        );
        let mut fields = Vec::with_capacity(info.slots.len());
        let mut resolved_slots = info.slots.clone();
        {
            let types = TypeContext { records, unions };
            for slot in &mut resolved_slots {
                let takes_nothing = slot.declaration.parameters.len() == 1
                    && matches!(
                        slot.declaration.parameters[0].kind,
                        TypeExprKind::Named(ref name) if name == "unit"
                    );
                let param_types: Vec<Type> = if takes_nothing {
                    Vec::new()
                } else {
                    slot.declaration
                        .parameters
                        .iter()
                        .map(|p| resolve_type(p, &slot.module, names).unwrap_or(Type::Error))
                        .collect()
                };
                let result_type = resolve_type(&slot.declaration.result, &slot.module, names)
                    .unwrap_or(Type::Error);
                let com_out = crate::abi::com_out_result(&result_type, &types).map(|(k, _)| k);
                let mut counts: Vec<(usize, CountLength)> = slot
                    .declaration
                    .counts
                    .iter()
                    .filter_map(|&(pos, len, _)| {
                        let idx = pos as usize;
                        (idx >= 1 && idx <= param_types.len()).then_some((idx, len))
                    })
                    .collect();
                counts.sort_by_key(|&(idx, _)| idx);
                let mut fn_params = Vec::with_capacity(2 + param_types.len());
                fn_params.push(self_ref.clone());
                fn_params.push(Type::I64);
                fn_params.extend(param_types.iter().cloned());
                let fn_ty =
                    Type::normalize_fnptr_inner(Type::function(fn_params, result_type.clone()));
                fields.push((slot.name.clone(), Type::FnPtr(Box::new(fn_ty))));
                slot.param_types = param_types;
                slot.result_type = result_type;
                slot.takes_nothing = takes_nothing;
                slot.com_out = com_out;
                slot.counts = counts;
            }
        }
        names.com.interfaces.get_mut(&qualified).unwrap().slots = resolved_slots;
        records[rec_id].fields = fields;
    }
}

/// W25: resolves `extern interface` declarations, checking base chains, cycles, depth/method
/// limits, duplicate method names across each chain, and flattened vtable slot indices (starting at 3).
pub(in crate::check) fn resolve_com_interfaces(
    modules: &[ModuleInput<'_>],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) {
    let mut raw: BTreeMap<String, (&str, &crate::syntax::ExternInterfaceDecl, Option<String>)> =
        BTreeMap::new();
    for module in modules {
        for iface in &module.program.extern_interfaces {
            if diagnostics.is_full() {
                return;
            }
            let qualified = format!("{}.{}", module.name, iface.name.text);
            if raw.contains_key(&qualified)
                || !names
                    .handles
                    .get(&qualified)
                    .is_some_and(|info| names.handle_kinds[info.id].interface())
            {
                continue;
            }
            if iface.visibility == Visibility::Public
                && let Err(error) = validate_public_type(
                    &iface.base,
                    module.name,
                    ("extern interface", &iface.name.text),
                    names,
                )
            {
                diagnostics.push(error);
                continue;
            }
            let TypeExprKind::Named(base_name) = &iface.base.kind else {
                unreachable!("parser reads extern interface base as a Named TypeExpr")
            };
            let bare_base = base_name.strip_prefix(KEY_PATH).unwrap_or(base_name);
            let base = if bare_base == crate::syntax::COM_IUNKNOWN {
                None
            } else {
                match names.named_type(module.name, base_name, iface.base.span) {
                    Ok(NamedType::Handle(info))
                        if names.handle_kinds[info.id].interface()
                            && info.name != crate::syntax::COM_IUNKNOWN =>
                    {
                        if let Err(error) =
                            info.require_visible("extern interface", module.name, iface.base.span)
                        {
                            diagnostics.push(error);
                            continue;
                        }
                        Some(info.name.clone())
                    }
                    Ok(NamedType::Handle(info)) if info.name == crate::syntax::COM_IUNKNOWN => None,
                    Ok(other) => {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::InterfaceBaseNotInterface,
                            format!(
                                "the base of an 'extern interface' must be 'Com.IUnknown' or another extern interface; '{base_name}' is {}",
                                match other.kind() {
                                    "extern type" => "an extern type".to_owned(),
                                    kind => format!("a {kind}"),
                                }
                            ),
                            iface.base.span,
                        ));
                        continue;
                    }
                    Err(error) => {
                        diagnostics.push(error);
                        continue;
                    }
                }
            };
            raw.insert(qualified, (module.name, iface, base));
        }
    }
    if raw.is_empty() {
        return;
    }

    let keys: Vec<String> = raw.keys().cloned().collect();
    for qualified in keys {
        if diagnostics.is_full() {
            return;
        }
        let &(_mod_name, iface, ref direct_base) = &raw[&qualified];
        let mut chain: Vec<String> = vec![qualified.clone()];
        let mut visited: BTreeSet<String> = BTreeSet::from([qualified.clone()]);
        let mut current = direct_base.clone();
        let mut bad = false;
        while let Some(parent) = current {
            if !visited.insert(parent.clone()) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ComInterfaceBaseCycle,
                    format!(
                        "extern interface '{}' inherits from itself in a base cycle",
                        iface.name.text
                    ),
                    iface.base.span,
                ));
                bad = true;
                break;
            }
            let Some((_, _, next_base)) = raw.get(&parent) else {
                bad = true;
                break;
            };
            chain.push(parent);
            if chain.len() > crate::com::MAX_INTERFACE_DEPTH {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::InterfaceLimit,
                    format!(
                        "extern interface '{}' exceeds the maximum inheritance depth of {}",
                        iface.name.text,
                        crate::com::MAX_INTERFACE_DEPTH
                    ),
                    iface.base.span,
                ));
                bad = true;
                break;
            }
            current = next_base.clone();
        }
        if bad {
            continue;
        }
        chain.reverse();
        let mut seen_methods: BTreeMap<String, Span> = BTreeMap::new();
        let mut slots = Vec::new();
        let mut own_methods = Vec::new();
        let mut next_slot = 3u32;
        for ancestor in &chain {
            let &(anc_mod, anc_decl, _) = &raw[ancestor];
            let is_self = ancestor == &qualified;
            for method in &anc_decl.methods {
                if method.name.text == "Methods" {
                    if is_self {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::InterfaceMemberReserved,
                            format!(
                                "method name 'Methods' in extern interface '{}' is reserved for the generated '{}.Methods' table",
                                iface.name.text, iface.name.text
                            ),
                            method.name.span,
                        ));
                    }
                    bad = true;
                    continue;
                }
                if let Some(&first_span) = seen_methods.get(&method.name.text) {
                    if is_self {
                        diagnostics.push(
                            Diagnostic::of(
                                DiagnosticKind::DuplicateInterfaceMethod,
                                format!(
                                    "duplicate method '{}' in extern interface '{}'",
                                    method.name.text, iface.name.text
                                ),
                                method.name.span,
                            )
                            .related(
                                RelatedRole::FirstDefinedHere,
                                "first declared here",
                                first_span,
                            ),
                        );
                    }
                    bad = true;
                    continue;
                }
                seen_methods.insert(method.name.text.clone(), method.name.span);
                let slot = crate::com::InterfaceSlot {
                    name: method.name.text.clone(),
                    index: next_slot,
                    declared_in: ancestor.clone(),
                    module: anc_mod.to_owned(),
                    span: method.name.span,
                    declaration: method.clone(),
                    param_types: Vec::new(),
                    result_type: Type::Unit,
                    takes_nothing: false,
                    com_out: None,
                    counts: Vec::new(),
                };
                next_slot += 1;
                if is_self {
                    own_methods.push(slot.clone());
                }
                slots.push(slot);
            }
        }
        if bad {
            continue;
        }
        if slots.len() > crate::com::MAX_INTERFACE_METHODS {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::InterfaceLimit,
                format!(
                    "extern interface '{}' has {} methods across its inheritance chain, exceeding the limit of {}",
                    iface.name.text,
                    slots.len(),
                    crate::com::MAX_INTERFACE_METHODS
                ),
                iface.name.span,
            ));
            continue;
        }
        names.com.interfaces.insert(
            qualified.clone(),
            crate::com::InterfaceInfo {
                name: qualified,
                base: direct_base.clone(),
                iid: iface.iid.0,
                trusted: iface.trusted.is_some(),
                public: iface.visibility == Visibility::Public,
                depth: chain.len(),
                span: iface.name.span,
                own_methods,
                slots,
            },
        );
    }
}

pub(in crate::check) struct ComMethodCheck {
    pub(in crate::check) counts: Vec<(u32, CountLength, Span)>,
    pub(in crate::check) takes_nothing: bool,
}

/// W25: synthesizes one inline `HostImport` function `$com$<owner>$<method>` for every own method
/// of a declared `extern interface` and for every inherited method named in the program.
pub(in crate::check) fn declare_com_methods(
    names: &mut Names,
    function_declarations: &mut Vec<(String, FunctionDecl)>,
    external_functions: &mut BTreeMap<usize, HostImport>,
    trusted_by_id: &mut BTreeMap<usize, u8>,
) -> BTreeMap<usize, ComMethodCheck> {
    let mut checks = BTreeMap::new();
    if names.com.is_empty() {
        return checks;
    }
    let mut method_names = BTreeSet::new();
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for (qualified, info) in &names.com.interfaces {
        for slot in &info.slots {
            method_names.insert(slot.name.clone());
        }
        for slot in &info.own_methods {
            pairs.insert((qualified.clone(), slot.name.clone()));
        }
    }
    for (module, function) in function_declarations.iter() {
        let mut visit = |expression: &Expr| {
            let ExprKind::Field(_, field) = &expression.kind else {
                return;
            };
            if !method_names.contains(field.text.as_str()) {
                return;
            };
            let Some((path, _)) = expression_path(expression) else {
                return;
            };
            let Some((owner, member)) = path.rsplit_once('.') else {
                return;
            };
            if let Some(owner_name) = names.com_interface(module, owner, expression.span)
                && names.com.slot(&owner_name, member).is_some()
            {
                pairs.insert((owner_name, member.to_owned()));
            }
        };
        function.body.visit(&mut visit);
        for contract in &function.contracts {
            contract.condition.visit(&mut visit);
        }
    }
    for (owner, method_name) in pairs {
        let Some(slot) = names.com.slot(&owner, &method_name).cloned() else {
            continue;
        };
        let span = slot.span;
        let receiver_ty = TypeExpr {
            span,
            kind: TypeExprKind::Reference(
                Box::new(TypeExpr {
                    span,
                    kind: TypeExprKind::Named(key_path(&owner)),
                }),
                false,
            ),
        };
        let takes_nothing = matches!(
            slot.declaration.parameters.as_slice(),
            [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "unit"
        );
        let mut parameters = vec![receiver_ty];
        if !takes_nothing {
            parameters.extend(slot.declaration.parameters.iter().cloned());
        }
        let id = function_declarations.len();
        let short = owner.rsplit('.').next().unwrap_or(&owner);
        let display = format!("{short}.{}", slot.name);
        let native_symbol = format!("$com_slot_{}", slot.index);
        let own = slot.declared_in == owner;
        let trusted = names
            .com
            .interfaces
            .get(&owner)
            .is_some_and(|info| info.trusted)
            && names
                .com
                .interfaces
                .get(&slot.declared_in)
                .is_some_and(|info| info.trusted);
        if trusted {
            trusted_by_id.insert(id, 0);
        }
        external_functions.insert(
            id,
            HostImport {
                native_symbol: native_symbol.clone(),
                wasm_module: "tsuzuri".to_owned(),
                wasm_name: native_symbol,
                explicit: false,
                callbacks: false,
                counts: Vec::new(),
                view: None,
                data: None,
                library: None,
                framework: None,
                weak: false,
                last_error: false,
                returns_retained: false,
                objc: None,
                objc_boundary: false,
                com: Some(Box::new(crate::com::ComSlotCall {
                    slot: slot.index,
                    display,
                    owner: owner.clone(),
                    declaring: slot.declared_in.clone(),
                })),
                com_out: None,
            },
        );
        if own {
            checks.insert(
                id,
                ComMethodCheck {
                    counts: slot.declaration.counts.clone(),
                    takes_nothing,
                },
            );
        }
        let fn_name = format!("$com${}${}", owner.replace('.', "$"), slot.name);
        names.com_calls.insert((owner, slot.name), id);
        function_declarations.push((
            slot.module,
            FunctionDecl {
                doc: None,
                name: Ident {
                    text: fn_name,
                    span,
                    provenance: Provenance::Generated,
                },
                type_parameters: Vec::new(),
                regions: Vec::new(),
                recursion: None,
                visibility: Visibility::Public,
                exported: false,
                constant: false,
                pure: false,
                parameters: parameters
                    .into_iter()
                    .enumerate()
                    .map(|(index, ty)| Parameter {
                        name: Ident {
                            text: format!("$host_arg{index}"),
                            span: ty.span,
                            provenance: Provenance::Generated,
                        },
                        mutable: false,
                        ty,
                        json: None,
                        bits: None,
                    })
                    .collect(),
                result: slot.declaration.result,
                constraints: Vec::new(),
                body: Expr {
                    kind: ExprKind::Unit,
                    span,
                    depth: 1,
                },
                contracts: Vec::new(),
            },
        ));
    }
    checks
}

/// W25: validates the declared types and `@count` attributes of one `extern interface` method.
pub(in crate::check) fn validate_com_method(
    function: &FunctionDecl,
    signature: &Signature,
    check: &ComMethodCheck,
    call: &crate::com::ComSlotCall,
    types: &TypeContext<'_>,
) -> Result<Vec<(usize, CountLength)>, Diagnostic> {
    let span = function.name.span;
    let declared_params: &[Type] = if check.takes_nothing {
        &[Type::Unit]
    } else {
        &signature.parameters[1..]
    };
    match crate::abi::com_method_types(declared_params, &signature.result, types) {
        Ok(_) => {}
        Err(crate::abi::ComMethodError::Com(misuse)) => return Err(com_misuse_error(misuse, span)),
        Err(crate::abi::ComMethodError::Objc(crate::abi::ObjcMisuse::OwnedArgument)) => {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcOwnedObjectArgument,
                "a COM method borrows Objective-C arguments; write 'ref C' or 'Maybe<ref C>'",
                span,
            ));
        }
        Err(crate::abi::ComMethodError::Objc(crate::abi::ObjcMisuse::InoutObject)) => {
            return Err(objc_inout_object(span));
        }
        Err(crate::abi::ComMethodError::Objc(crate::abi::ObjcMisuse::Position)) => {
            return Err(objc_position(span));
        }
        Err(crate::abi::ComMethodError::RecordOrBufferResult) => {
            return Err(Diagnostic::of(
                DiagnosticKind::ComRecordResult,
                format!(
                    "COM method '{}' cannot return '{}'; COM methods return scalars, 'unit', 'Result<I, i32>', 'Result<Maybe<I>, i32>', 'Result<ZString, i32>', or a '@c_layout' record without input-only fields",
                    call.display,
                    signature.result.display(types)
                ),
                span,
            ));
        }
        Err(crate::abi::ComMethodError::Unsupported) => {
            return Err(Diagnostic::of(
                DiagnosticKind::UnsupportedExternSignature,
                format!(
                    "COM method '{}' uses an unsupported parameter or result type",
                    call.display
                ),
                span,
            ));
        }
    }
    for ty in declared_params
        .iter()
        .chain(std::iter::once(&signature.result))
    {
        if let Some((outer, fname, inner)) = crate::abi::plain_record_contains_c_layout(ty, types) {
            return Err(Diagnostic::of(
                DiagnosticKind::CLayoutInPlainRecord,
                format!(
                    "record '{outer}' has the '@c_layout' record '{inner}' as field '{fname}'; add '@c_layout' to '{outer}' to pass it to the host"
                ),
                span,
            ));
        }
    }
    let mut validated = Vec::new();
    for &(pos, len, attr_span) in &check.counts {
        let p = pos as usize;
        if p == 0 || p > declared_params.len() {
            return Err(Diagnostic::of(
                DiagnosticKind::CountPositionOutOfRange,
                format!(
                    "'@count' position {pos} is out of range for COM method '{}' with {} parameter(s); positions are 1-based",
                    call.display,
                    declared_params.len()
                ),
                attr_span,
            ));
        }
        let param_ty = &declared_params[p - 1];
        if crate::abi::extern_buffer_parameter(param_ty, types).is_none()
            && crate::abi::c_layout_array_buffer(param_ty, types).is_none()
        {
            return Err(Diagnostic::of(
                DiagnosticKind::CountNotBuffer,
                format!(
                    "'@count' parameter {pos} of COM method '{}' has type '{}', which is not an ABI buffer; '@count' applies only to shared or mutable slice/string buffers",
                    call.display,
                    param_ty.display(types)
                ),
                attr_span,
            ));
        }
        // `signature.parameters[0]` is `ref Self`, so 1-based method parameter `p` is index `p`.
        if validated.iter().any(|&(seen, _)| seen == p) {
            return Err(Diagnostic::of(
                DiagnosticKind::CountRepeated,
                format!(
                    "'@count' is specified more than once for parameter {pos} of COM method '{}'",
                    call.display
                ),
                attr_span,
            ));
        }
        validated.push((p, len));
    }
    validated.sort_by_key(|&(idx, _)| idx);
    Ok(validated)
}

pub(in crate::check) fn duplicate(name: &Ident) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::DuplicateName,
        format!("duplicate or reserved name '{}'", written_name(name)),
        name.span,
    )
}

/// `name` as the source writes it: the function of an active pattern (`$active.Even.Odd.total`)
/// and the union of its cases (`Active$active$Even$Odd$total$result`) are `(|Even|Odd|)`, which
/// two declarations of one target under `@cfg` can repeat (E32).
fn written_name(name: &Ident) -> String {
    let text = name.text.as_str();
    let parts: Option<Vec<&str>> = if name.provenance != Provenance::Generated {
        None
    } else if let Some(rest) = text.strip_prefix("$active.") {
        Some(rest.split('.').collect())
    } else {
        text.strip_prefix("Active$active$")
            .and_then(|rest| rest.strip_suffix("$result"))
            .map(|rest| rest.split('$').collect())
    };
    match parts.as_deref() {
        Some([cases @ .., "partial"]) => format!("(|{}|_|)", cases.join("|")),
        Some([cases @ .., "total"]) => format!("(|{}|)", cases.join("|")),
        _ => name.text.clone(),
    }
}

/// How many bindings the `let rec` group at the start of `bindings` has: the `let rec` binding and
/// the `and` bindings that follow it (B09).
pub(in crate::check) fn recursive_group_len(bindings: &[Binding]) -> usize {
    1 + bindings[1..]
        .iter()
        .take_while(|binding| binding.recursion == Recursion::And)
        .count()
}
