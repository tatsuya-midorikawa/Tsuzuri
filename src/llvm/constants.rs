//! Static `.rodata` global constant emission for compile-time constants (D11 Phase 2, D26).
//!
//! A static constant holds Copy data: scalars, fixed-length arrays, tuples, records, enums /
//! single-payload / negative-length-niche unions, and immutable arrays `[T]` (top-level or nested
//! inside aggregates). Every non-empty `[T]` keeps its elements in a `private unnamed_addr
//! constant` `.data` global (`align 16`), referenced by its `%tz.array { ptr, i64 }` header so
//! reads and shared borrows perform zero runtime allocations and never pass `.rodata` pointers to
//! `@tz.free`. Taking an owned copy clones into fresh heap storage via `clone_value`.

use super::*;

/// Formats the element initializer of a `[N x T]` static array global: compact `c"..."` byte
/// syntax for 8-bit integers, and `[T v0, T v1, ...]` for every other element type.
fn static_array_contents(
    element: &Type,
    elements: &[TypedExpr],
    module: &CheckedModule,
    id: usize,
    sub_index: &mut usize,
    sub_defs: &mut Vec<String>,
) -> String {
    if matches!(element, Type::Integer(8, _)) {
        let bytes: String = elements
            .iter()
            .map(|item| match item.kind {
                TypedExprKind::Int(number) => format!("\\{:02X}", number as u8),
                _ => unreachable!("a byte array holds integers"),
            })
            .collect();
        return format!("c\"{bytes}\"");
    }
    let elem_ty = llvm_type(element, module);
    let formatted: Vec<String> = elements
        .iter()
        .map(|item| {
            format!(
                "{elem_ty} {}",
                static_constant(item, module, id, sub_index, sub_defs)
            )
        })
        .collect();
    format!("[{}]", formatted.join(", "))
}

/// The LLVM constant of a literal tree of static-eligible data, spelled without its type
/// (D11 Phase 2, D26). Any non-empty nested `[T]` emits its backing elements global into
/// `sub_defs` under `@tz.static.<id>.sub.<k>.data` and yields its `%tz.array` header constant.
fn static_constant(
    value: &TypedExpr,
    module: &CheckedModule,
    id: usize,
    sub_index: &mut usize,
    sub_defs: &mut Vec<String>,
) -> String {
    let mut typed = |element: &TypedExpr| {
        format!(
            "{} {}",
            llvm_type(&element.ty, module),
            static_constant(element, module, id, sub_index, sub_defs)
        )
    };
    match &value.kind {
        TypedExprKind::Int(number) => number.to_string(),
        TypedExprKind::Float(text) => text.clone(),
        TypedExprKind::Rational(pair) => {
            let Type::Rational(bits) = value.ty else {
                unreachable!("a rational literal has a rational type");
            };
            format!("{{ i{bits} {}, i{bits} {} }}", pair.0, pair.1)
        }
        TypedExprKind::Bool(flag) => u8::from(*flag).to_string(),
        TypedExprKind::Unit => "0".into(),
        TypedExprKind::Tuple(elements) if elements.is_empty() => "zeroinitializer".into(),
        // A fixed-length array literal is a tuple-like aggregate of the array type.
        TypedExprKind::Tuple(elements) if matches!(value.ty, Type::FixedArray(..)) => {
            let items: Vec<String> = elements.iter().map(&mut typed).collect();
            format!("[{}]", items.join(", "))
        }
        TypedExprKind::Tuple(elements) => {
            let items: Vec<String> = elements.iter().map(&mut typed).collect();
            format!("{{ {} }}", items.join(", "))
        }
        TypedExprKind::Record(fields) if fields.is_empty() => "zeroinitializer".into(),
        TypedExprKind::Record(fields) => {
            let Type::Record(record_id, arguments) = &value.ty else {
                unreachable!("a record literal has a record type")
            };
            if let Some(packed) = &module.records[*record_id].packed {
                return packed
                    .pack_fields(fields.iter().map(|(idx, field)| (*idx, field)))
                    .expect("static packed record holds scalar constants")
                    .to_string();
            }
            // The fields stand in the order of the LLVM type of the record.
            let mut ordered: Vec<_> = fields.iter().collect();
            ordered.sort_by_key(|(index, _)| {
                layout::field_slot(*record_id, arguments, module, *index)
            });
            let items: Vec<String> = ordered.into_iter().map(|(_, field)| typed(field)).collect();
            format!("{{ {} }}", items.join(", "))
        }
        TypedExprKind::Array(elements) if elements.is_empty() => "zeroinitializer".into(),
        TypedExprKind::Array(elements) => {
            let Type::Array(element) = &value.ty else {
                unreachable!("an array literal has an array type")
            };
            let slot = *sub_index;
            *sub_index += 1;
            let contents =
                static_array_contents(element, elements, module, id, sub_index, sub_defs);
            let data_name = format!("@tz.static.{id}.sub.{slot}.data");
            sub_defs.push(format!(
                "{data_name} = private unnamed_addr constant [{} x {}] {contents}, align 16",
                elements.len(),
                llvm_type(element, module)
            ));
            format!("{{ ptr {data_name}, i64 {} }}", elements.len())
        }
        TypedExprKind::Construct {
            case_id, payload, ..
        } => {
            let Type::Union(union_id, arguments) = &value.ty else {
                unreachable!("a union case builds a union")
            };
            match union_layout(*union_id, arguments, module) {
                UnionLayout::Enum => case_id.to_string(),
                UnionLayout::Common(common) => format!(
                    "{{ {} {case_id}, {} }}",
                    tag_type(&value.ty, module),
                    match payload {
                        Some(payload) => typed(payload),
                        None => format!("{} zeroinitializer", llvm_type(&common, module)),
                    }
                ),
                UnionLayout::Niche { niche, none, .. } => match payload {
                    Some(payload) => static_constant(payload, module, id, sub_index, sub_defs),
                    None => {
                        debug_assert_eq!(*case_id, none);
                        niche.nullary().to_owned()
                    }
                },
                UnionLayout::General { .. } => {
                    unreachable!("static unions use enum, common, or niche layout")
                }
            }
        }
        _ => unreachable!("a static constant holds only static-eligible data"),
    }
}

/// The global(s) that hold the static data of a constant (D11 Phase 2, D26). A top-level heap
/// array keeps its elements in `@tz.static.N.data`, which its header points at, and has no global
/// when it is empty; any other value is `@tz.static.N` itself, preceded by `@tz.static.N.sub.K.data`
/// backing globals for any nested non-empty `[T]`. All globals are private, unnamed, and constant.
pub(super) fn static_definition(
    id: usize,
    value: &TypedExpr,
    module: &CheckedModule,
) -> Option<String> {
    if crate::abi::zstring(&value.ty, &module.types())
        && let TypedExprKind::Record(fields) = &value.kind
        && let [(_, array_expr)] = fields.as_slice()
        && let TypedExprKind::Array(elements) = &array_expr.kind
    {
        let items = elements
            .iter()
            .map(|el| match el.kind {
                TypedExprKind::Int(n) => format!("i16 {}", n as u16),
                _ => unreachable!("ZString literal elements are u16"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let len = elements.len();
        let rec_ty = llvm_type(&value.ty, module);
        return Some(format!(
            "@tz.static.{id}.data = private unnamed_addr constant [{len} x i16] [{items}], align 2\n\
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}"
        ));
    }
    if crate::abi::zutf8string(&value.ty, &module.types())
        && let TypedExprKind::Record(fields) = &value.kind
        && let [(_, array_expr)] = fields.as_slice()
        && let TypedExprKind::Array(elements) = &array_expr.kind
    {
        let mut escaped = String::new();
        for el in elements {
            let TypedExprKind::Int(n) = el.kind else {
                unreachable!("ZUtf8String literal elements are u8");
            };
            let byte = n as u8;
            if (0x20..=0x7E).contains(&byte) && byte != b'"' && byte != b'\\' {
                escaped.push(byte as char);
            } else {
                let _ = write!(escaped, "\\{byte:02X}");
            }
        }
        let len = elements.len();
        let rec_ty = llvm_type(&value.ty, module);
        return Some(format!(
            "@tz.static.{id}.data = private unnamed_addr constant [{len} x i8] c\"{escaped}\", align 1\n\
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}"
        ));
    }
    let mut sub_index = 0usize;
    let mut sub_defs = Vec::new();
    let (Type::Array(element), TypedExprKind::Array(elements)) = (&value.ty, &value.kind) else {
        let body = static_constant(value, module, id, &mut sub_index, &mut sub_defs);
        sub_defs.push(format!(
            "@tz.static.{id} = private unnamed_addr constant {} {body}",
            llvm_type(&value.ty, module),
        ));
        return Some(sub_defs.join("\n"));
    };
    if elements.is_empty() {
        return None;
    }
    let contents =
        static_array_contents(element, elements, module, id, &mut sub_index, &mut sub_defs);
    sub_defs.push(format!(
        "@tz.static.{id}.data = private unnamed_addr constant [{} x {}] {contents}, align 16",
        elements.len(),
        llvm_type(element, module)
    ));
    Some(sub_defs.join("\n"))
}
