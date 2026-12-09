//! Read-only static data for compile-time constants (D11 Phase 2, D26).
//!
//! A constant whose value is Copy static-eligible data (numbers, characters, tuples, records,
//! fixed-length arrays, unions whose payloads share one type, and immutable arrays `[T]` at top
//! level or nested inside aggregates) is kept once in the binary as `.rodata`. Uses that read it
//! in place or borrow it do not rebuild the value: `fold` rewrites them to the `Static` object
//! behind a shared borrow that never drops. Taking an owned value clones any contained arrays into
//! fresh heap storage so `@tz.free` never sees a `.rodata` pointer.

use super::*;

/// The most bytes of static data that one program may keep, summed over its constants. A program
/// above it is an error, not a silent fallback to copies.
pub(in super::super) const MAX_STATIC_BYTES: usize = 4 << 20;

/// Whether the constant of type `ty` is kept as static `.rodata` where it is read in place or
/// borrowed: Copy data composed of scalars, aggregates, single-payload unions, and immutable
/// arrays `[T]` without user `Drop` or non-Copy resources (`string`/`utf8string`/`Vec`).
pub(super) fn eligible(ty: &Type, types: &TypeContext<'_>) -> bool {
    ty.is_copy(types) && !ty.has_user_drop(types) && types.stored_all(ty, |part| plain(part, types))
}

fn plain(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Integer(..)
        | Type::Binary(_)
        | Type::Decimal(_)
        | Type::Rational(_)
        | Type::Bool
        | Type::Unit
        | Type::Char
        | Type::Utf8Char
        | Type::Array(_)
        | Type::Tuple(_) => true,
        Type::FixedArray(_, length) => matches!(**length, Type::Length(_)),
        Type::FixedPoint(_, scale) => matches!(**scale, Type::Length(_)),
        Type::Record(id, _) => {
            let record = &types.records[*id];
            !record.user_drop
                && !record.opaque()
                && record.soa_for.is_none()
                && !ty.is_noncopy_record(types)
        }
        // A union is a bare tag, or a tag/niche and one payload type that every case shares.
        Type::Union(id, arguments) => {
            let mut payloads = types.union_payloads(*id, arguments).into_iter().flatten();
            let first = payloads.next();
            !types.unions[*id].user_drop
                && !types.recursive(ty)
                && payloads.all(|payload| Some(&payload) == first.as_ref())
        }
        Type::String
        | Type::Utf8String
        | Type::List(_)
        | Type::Vec(_)
        | Type::Simd(_)
        | Type::Once(_)
        | Type::Handle(..)
        | Type::FnPtr(_)
        | Type::Function(..)
        | Type::Reference(..)
        | Type::Dyn(_)
        | Type::Shared(..)
        | Type::ArrayView(_)
        | Type::Length(_)
        | Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => false,
    }
}

/// Conservative byte size of `ty` in its LLVM layout.
pub(super) fn value_bytes(ty: &Type, types: &TypeContext<'_>) -> usize {
    layout(ty, types).0
}

/// Conservative element byte-size bound for virtual `Vec` memory accounting in `const_machine`.
pub(super) fn element_size_bound(ty: &Type, types: &TypeContext<'_>) -> usize {
    layout(ty, types).0.max(1)
}

/// The size and the alignment of a type in its LLVM layout, on the targets whose `i128` is
/// 16-byte aligned; narrower alignments make the real size no larger.
fn layout(ty: &Type, types: &TypeContext<'_>) -> (usize, usize) {
    let aggregate = |fields: Vec<(usize, usize)>| {
        let (size, align) = fields
            .into_iter()
            .fold((0usize, 1usize), |(size, align), field| {
                (size.next_multiple_of(field.1) + field.0, align.max(field.1))
            });
        (size.next_multiple_of(align), align)
    };
    match ty {
        Type::Integer(bits, _)
        | Type::Binary(bits)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _) => {
            let bytes = usize::from(*bits).div_ceil(8);
            (bytes, bytes)
        }
        Type::Rational(bits) => {
            let comp = usize::from(*bits).div_ceil(8);
            (comp * 2, comp)
        }
        Type::Bool | Type::Unit => (1, 1),
        Type::Char => (2, 2),
        Type::Utf8Char => (4, 4),
        Type::Array(_) | Type::String | Type::Utf8String | Type::List(_) => (16, 8),
        Type::Vec(_) => (24, 8),
        Type::FixedArray(element, _) => {
            let (size, align) = layout(element, types);
            let length = usize::try_from(ty.fixed_length().unwrap_or(0)).unwrap_or(usize::MAX);
            (size.saturating_mul(length), align)
        }
        Type::Tuple(elements) => aggregate(elements.iter().map(|ty| layout(ty, types)).collect()),
        Type::Record(id, _) if types.records[*id].packed.is_some() => {
            let bytes = types.records[*id].packed.as_ref().unwrap().backing.bytes();
            (bytes, bytes)
        }
        Type::Record(id, arguments) => aggregate(
            types
                .record_fields(*id, arguments)
                .iter()
                .map(|ty| layout(ty, types))
                .collect(),
        ),
        Type::Union(id, arguments) => {
            let payloads = types.union_payloads(*id, arguments);
            let non_empty: Vec<_> = payloads.iter().flatten().collect();
            if payloads.len() == 2 && non_empty.len() == 1 && matches!(non_empty[0], Type::Array(_))
            {
                return (16, 8);
            }
            match non_empty.first() {
                Some(payload) => aggregate(vec![(4, 4), layout(payload, types)]),
                None => (4, 4),
            }
        }
        // A static-eligible constant holds none of these.
        Type::Simd(_)
        | Type::Once(_)
        | Type::Handle(..)
        | Type::FnPtr(_)
        | Type::Function(..)
        | Type::Reference(..)
        | Type::Dyn(_)
        | Type::Shared(..)
        | Type::ArrayView(_)
        | Type::Length(_)
        | Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => (8, 8),
    }
}

/// Sum of element backing buffer sizes for every nested `[T]` inside `value`.
fn nested_array_bytes(value: &TypedExpr, types: &TypeContext<'_>) -> usize {
    let mut total = 0usize;
    let mut stack = Vec::new();
    match &value.kind {
        TypedExprKind::Array(items) | TypedExprKind::Tuple(items) => {
            stack.extend(items.iter());
        }
        TypedExprKind::Record(fields) => {
            stack.extend(fields.iter().map(|(_, field)| field));
        }
        TypedExprKind::Construct {
            payload: Some(payload),
            ..
        } => {
            stack.push(payload.as_ref());
        }
        _ => {}
    }
    while let Some(node) = stack.pop() {
        match (&node.ty, &node.kind) {
            (Type::Array(element), TypedExprKind::Array(items)) => {
                total = total.saturating_add(layout(element, types).0.saturating_mul(items.len()));
                stack.extend(items.iter());
            }
            (_, TypedExprKind::Array(items) | TypedExprKind::Tuple(items)) => {
                stack.extend(items.iter());
            }
            (_, TypedExprKind::Record(fields)) => {
                stack.extend(fields.iter().map(|(_, field)| field));
            }
            (
                _,
                TypedExprKind::Construct {
                    payload: Some(payload),
                    ..
                },
            ) => {
                stack.push(payload.as_ref());
            }
            _ => {}
        }
    }
    total
}

/// The bytes of the static data of a constant's value, including nested array buffers.
fn bytes(value: &TypedExpr, types: &TypeContext<'_>) -> usize {
    let top = match (&value.ty, &value.kind) {
        (Type::Array(element), TypedExprKind::Array(items)) => {
            layout(element, types).0.saturating_mul(items.len())
        }
        (ty, _) => layout(ty, types).0,
    };
    top.saturating_add(nested_array_bytes(value, types))
}

/// The constant that `expression` names, when it is one of the `eligible` constants.
fn plain_constant(expression: &TypedExpr, eligible: &BTreeSet<usize>) -> Option<usize> {
    constant_id(expression).filter(|id| eligible.contains(id))
}

/// Whether `expression` is a field or index chain rooted at an eligible constant.
fn is_eligible_constant_part(expression: &TypedExpr, eligible: &BTreeSet<usize>) -> bool {
    match &expression.kind {
        TypedExprKind::Field(base, _) => {
            plain_constant(base, eligible).is_some() || is_eligible_constant_part(base, eligible)
        }
        TypedExprKind::Index(base, _) => {
            matches!(
                base.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ) && (plain_constant(base, eligible).is_some()
                || is_eligible_constant_part(base, eligible))
        }
        _ => false,
    }
}

/// Rewrites the uses of an eligible constant that read it in place or borrow it, in `body` and
/// below, and notes the constants in `used`:
///
/// * `ref C` (and `&C`, and a constant or its field/element passed to a `ref` parameter) borrows
///   `Static(C)`;
/// * `C[i]`, `C.length`, `C.field`, and `ref C[a..b]` read `*(ref Static(C))` in place.
///
/// Any other use of `C`, such as `let t = C` or passing it by value, is left for `inline`, which
/// copies the value there.
pub(super) fn mark_uses(
    body: &mut TypedExpr,
    eligible: &BTreeSet<usize>,
    large_byval: &BTreeSet<usize>,
    used: &mut BTreeSet<usize>,
) {
    use TypedExprKind as K;
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        let borrowed = match &expression.kind {
            K::Borrow(operand, false) | K::BorrowOperand(operand) => {
                plain_constant(operand, eligible)
            }
            _ => None,
        };
        if let Some(id) = borrowed {
            used.insert(id);
            let kind = std::mem::replace(&mut expression.kind, K::Error);
            let (K::Borrow(mut operand, _) | K::BorrowOperand(mut operand)) = kind else {
                unreachable!("only a borrow names a borrowed constant");
            };
            operand.kind = K::Static(id);
            expression.kind = K::Borrow(operand, false);
            continue;
        }
        if let K::BorrowOperand(operand) = &expression.kind
            && is_eligible_constant_part(operand, eligible)
        {
            let K::BorrowOperand(operand) = std::mem::replace(&mut expression.kind, K::Error)
            else {
                unreachable!("matched BorrowOperand")
            };
            expression.kind = K::Borrow(operand, false);
        }
        let shared = !expression.ty.is_view();
        if let K::Slice { .. } = &expression.kind
            && !shared
        {
            // Keep exclusive-slice sources untouched so ownership reports `exclusive_slice_source`.
            continue;
        }
        let base = match &mut expression.kind {
            K::Index(base, _) | K::Length(base) | K::Field(base, _) => Some(base),
            K::ForEach { source, .. } => Some(source),
            K::Slice { value, .. } if shared => Some(value),
            _ => None,
        };
        if let Some(base) = base
            && let Some(id) = plain_constant(base, eligible)
        {
            used.insert(id);
            let (ty, span) = (base.ty.clone(), base.span);
            let data = TypedExpr {
                kind: K::Static(id),
                ty: ty.clone(),
                span,
            };
            let reference = TypedExpr {
                kind: K::Borrow(Box::new(data), false),
                ty: Type::Reference(Box::new(ty), false),
                span,
            };
            base.kind = K::Dereference(Box::new(reference));
        } else if let Some(id) = plain_constant(expression, large_byval) {
            // A45: a large flat `Copy` aggregate constant (`> 32` bytes, no heap drop) loads or
            // passes its `.rodata` symbol directly instead of emitting thousands of `insertvalue`s.
            used.insert(id);
            expression.kind = K::Static(id);
            continue;
        }
        expression
            .try_for_each_child_mut(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("rewriting children cannot fail");
    }
}

/// The static data of the constants in `used`, with their evaluated values. `Err` names the first
/// constant whose data brings the total over `MAX_STATIC_BYTES`.
pub(super) fn collect(
    used: &BTreeSet<usize>,
    values: &BTreeMap<usize, Value>,
    types: &TypeContext<'_>,
) -> Result<BTreeMap<usize, StaticData>, usize> {
    let mut statics = BTreeMap::new();
    let mut total = 0usize;
    for &id in used {
        let value = values[&id].expr.clone();
        total = total.saturating_add(bytes(&value, types));
        if total > MAX_STATIC_BYTES {
            return Err(id);
        }
        statics.insert(id, StaticData { value });
    }
    Ok(statics)
}

/// The error for a constant whose static data is over the limit.
pub(super) fn too_big(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstStaticDataTooLarge,
        span,
        format!(
            "the constants that the program reads in place or borrows hold more than {MAX_STATIC_BYTES} bytes of static data; make them smaller or read this one through a 'let' binding of its value"
        ),
    )
}

/// W20: appends a synthetic `ZString.literal` static entry (deduplicated by `units_with_nul`) while
/// enforcing the module-wide `MAX_STATIC_BYTES` ceiling.
pub(in super::super) fn intern_zstring(
    statics: &mut BTreeMap<usize, StaticData>,
    dedup: &mut BTreeMap<Vec<u16>, usize>,
    next_id: &mut usize,
    total_bytes: &mut usize,
    zstring_record_id: usize,
    units_with_nul: Vec<u16>,
    span: Span,
) -> Result<usize, Diagnostic> {
    if let Some(&id) = dedup.get(&units_with_nul) {
        return Ok(id);
    }
    let added = units_with_nul.len().saturating_mul(2).saturating_add(16);
    *total_bytes = total_bytes.saturating_add(added);
    if *total_bytes > MAX_STATIC_BYTES {
        return Err(too_big(span));
    }
    let id = *next_id;
    *next_id += 1;
    let u16_ty = Type::Integer(16, false);
    let arr_expr = TypedExpr {
        kind: TypedExprKind::Array(
            units_with_nul
                .iter()
                .map(|&unit| TypedExpr {
                    kind: TypedExprKind::Int(u128::from(unit)),
                    ty: u16_ty.clone(),
                    span,
                })
                .collect(),
        ),
        ty: Type::Array(Box::new(u16_ty)),
        span,
    };
    let zstr_expr = TypedExpr {
        kind: TypedExprKind::Record(vec![(0, arr_expr)]),
        ty: Type::Record(zstring_record_id, Box::default()),
        span,
    };
    statics.insert(id, StaticData { value: zstr_expr });
    dedup.insert(units_with_nul, id);
    Ok(id)
}

/// M06 Phase 2: appends a synthetic `ZUtf8String.literal` static entry (deduplicated by `bytes_with_nul`)
/// while enforcing the module-wide `MAX_STATIC_BYTES` ceiling.
pub(in super::super) fn intern_zutf8string(
    statics: &mut BTreeMap<usize, StaticData>,
    dedup: &mut BTreeMap<Vec<u8>, usize>,
    next_id: &mut usize,
    total_bytes: &mut usize,
    zutf8string_record_id: usize,
    bytes_with_nul: Vec<u8>,
    span: Span,
) -> Result<usize, Diagnostic> {
    if let Some(&id) = dedup.get(&bytes_with_nul) {
        return Ok(id);
    }
    let added = bytes_with_nul.len().saturating_add(16);
    *total_bytes = total_bytes.saturating_add(added);
    if *total_bytes > MAX_STATIC_BYTES {
        return Err(too_big(span));
    }
    let id = *next_id;
    *next_id += 1;
    let u8_ty = Type::Integer(8, false);
    let arr_expr = TypedExpr {
        kind: TypedExprKind::Array(
            bytes_with_nul
                .iter()
                .map(|&byte| TypedExpr {
                    kind: TypedExprKind::Int(u128::from(byte)),
                    ty: u8_ty.clone(),
                    span,
                })
                .collect(),
        ),
        ty: Type::Array(Box::new(u8_ty)),
        span,
    };
    let zutf8_expr = TypedExpr {
        kind: TypedExprKind::Record(vec![(0, arr_expr)]),
        ty: Type::Record(zutf8string_record_id, Box::default()),
        span,
    };
    statics.insert(id, StaticData { value: zutf8_expr });
    dedup.insert(bytes_with_nul, id);
    Ok(id)
}

pub(in super::super) fn total_static_bytes(
    statics: &BTreeMap<usize, StaticData>,
    types: &TypeContext<'_>,
) -> usize {
    statics.values().fold(0usize, |acc, item| {
        acc.saturating_add(bytes(&item.value, types))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array(count: usize) -> TypedExpr {
        let span = Span::default();
        let element = Type::Integer(128, false);
        TypedExpr {
            kind: TypedExprKind::Array(
                (0..count)
                    .map(|_| TypedExpr {
                        kind: TypedExprKind::Int(1),
                        ty: element.clone(),
                        span,
                    })
                    .collect(),
            ),
            ty: Type::Array(Box::new(element)),
            span,
        }
    }

    #[test]
    fn the_total_of_static_data_is_bounded() {
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let values = |counts: &[usize]| -> BTreeMap<usize, Value> {
            counts
                .iter()
                .enumerate()
                .map(|(id, count)| (id, Value::measured(array(*count))))
                .collect()
        };
        // Sixteen-byte elements: 262144 of them are exactly 4 MiB, in one constant or in two.
        for counts in [[262_144, 0], [100_000, 162_144]] {
            let used: BTreeSet<usize> = [0, 1].into();
            let statics = collect(&used, &values(&counts), &types).unwrap();
            assert_eq!(statics.len(), 2);
        }
        let used: BTreeSet<usize> = [0, 1].into();
        assert_eq!(
            collect(&used, &values(&[262_145, 0]), &types).err(),
            Some(0)
        );
        assert_eq!(
            collect(&used, &values(&[262_144, 1]), &types).err(),
            Some(1)
        );
        // A constant that no use reads in place is not counted.
        let used: BTreeSet<usize> = [1].into();
        assert!(collect(&used, &values(&[300_000, 10]), &types).is_ok());
    }

    #[test]
    fn plain_types_are_decided_by_their_parts() {
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let element = |ty: Type| Type::Array(Box::new(ty));
        assert!(eligible(&Type::I64, &types));
        assert!(eligible(&Type::Unit, &types));
        assert!(eligible(&element(Type::I64), &types));
        assert!(eligible(
            &Type::Tuple(vec![Type::I64, Type::Bool, Type::Binary(16)]),
            &types
        ));
        assert!(eligible(
            &element(Type::Tuple(vec![Type::Char, Type::Decimal(128)])),
            &types
        ));
        // D26: nested immutable arrays and aggregates holding `[T]` are static-eligible.
        assert!(eligible(&element(element(Type::I64)), &types));
        assert!(eligible(
            &Type::Tuple(vec![element(Type::I32), Type::I64]),
            &types
        ));
        // Strings, Vec, lists, and references are not static-eligible.
        assert!(!eligible(&Type::String, &types));
        assert!(!eligible(&element(Type::String), &types));
        assert!(!eligible(&Type::Vec(Box::new(Type::I64)), &types));
        assert!(!eligible(&Type::List(Box::new(Type::I64)), &types));
        assert!(!eligible(
            &Type::Tuple(vec![Type::I64, Type::Utf8String]),
            &types
        ));
        assert!(!eligible(
            &Type::Reference(Box::new(Type::I64), false),
            &types
        ));
    }

    #[test]
    fn nested_array_static_bytes_count_inner_buffers() {
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let span = Span::default();
        let inner = array(100_000); // 1,600,000 bytes of i128u elements
        let tuple = TypedExpr {
            kind: TypedExprKind::Tuple(vec![inner.clone(), inner.clone(), inner]),
            ty: Type::Tuple(vec![
                Type::Array(Box::new(Type::Integer(128, false))),
                Type::Array(Box::new(Type::Integer(128, false))),
                Type::Array(Box::new(Type::Integer(128, false))),
            ]),
            span,
        };
        // 3 * 1,600,000 + 48 > 4 MiB, so collect rejects it.
        let mut values = BTreeMap::new();
        values.insert(0, Value::measured(tuple));
        let used: BTreeSet<usize> = [0].into();
        assert_eq!(collect(&used, &values, &types).err(), Some(0));
    }
}
