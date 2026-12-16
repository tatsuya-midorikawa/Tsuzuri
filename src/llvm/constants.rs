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
/// syntax for 8-bit integers, and `[T v0, T v1, ...]` for every other element type. Also returns
/// whether the initializer carries a symbol pointer (relocation), which on Mach-O selects
/// `__DATA_CONST,__const` (GA15).
fn static_array_contents(
    element: &Type,
    elements: &[TypedExpr],
    module: &CheckedModule,
    id: usize,
    section: &str,
    sub_index: &mut usize,
    sub_defs: &mut Vec<String>,
) -> (String, bool) {
    if matches!(element, Type::Integer(8, _)) {
        let bytes: String = elements
            .iter()
            .map(|item| match item.kind {
                TypedExprKind::Int(number) => format!("\\{:02X}", number as u8),
                _ => unreachable!("a byte array holds integers"),
            })
            .collect();
        return (format!("c\"{bytes}\""), false);
    }
    let elem_ty = llvm_type(element, module);
    let mut has_reloc = false;
    let formatted: Vec<String> = elements
        .iter()
        .map(|item| {
            let (text, reloc) = static_constant(item, module, id, section, sub_index, sub_defs);
            has_reloc |= reloc;
            format!("{elem_ty} {text}")
        })
        .collect();
    (format!("[{}]", formatted.join(", ")), has_reloc)
}

/// The LLVM constant of a literal tree of static-eligible data, spelled without its type
/// (D11 Phase 2, D26), together with whether the formatted initializer contains a symbol pointer.
/// Any non-empty nested `[T]` emits its backing elements global into `sub_defs` under
/// `@tz.static.<id>.sub.<k>.data` and yields its `%tz.array` header constant.
fn static_constant(
    value: &TypedExpr,
    module: &CheckedModule,
    id: usize,
    section: &str,
    sub_index: &mut usize,
    sub_defs: &mut Vec<String>,
) -> (String, bool) {
    let mut typed = |element: &TypedExpr| {
        let (text, reloc) = static_constant(element, module, id, section, sub_index, sub_defs);
        (format!("{} {text}", llvm_type(&element.ty, module)), reloc)
    };
    match &value.kind {
        TypedExprKind::Int(number) => (number.to_string(), false),
        TypedExprKind::Float(text) => (text.clone(), false),
        TypedExprKind::Rational(pair) => {
            let Type::Rational(bits) = value.ty else {
                unreachable!("a rational literal has a rational type");
            };
            (
                format!("{{ i{bits} {}, i{bits} {} }}", pair.0, pair.1),
                false,
            )
        }
        TypedExprKind::Bool(flag) => (u8::from(*flag).to_string(), false),
        TypedExprKind::Unit => ("0".into(), false),
        TypedExprKind::Tuple(elements) if elements.is_empty() => ("zeroinitializer".into(), false),
        // A fixed-length array literal is a tuple-like aggregate of the array type.
        TypedExprKind::Tuple(elements) if matches!(value.ty, Type::FixedArray(..)) => {
            let mut has_reloc = false;
            let items: Vec<String> = elements
                .iter()
                .map(|element| {
                    let (text, reloc) = typed(element);
                    has_reloc |= reloc;
                    text
                })
                .collect();
            (format!("[{}]", items.join(", ")), has_reloc)
        }
        TypedExprKind::Tuple(elements) => {
            let mut has_reloc = false;
            let items: Vec<String> = elements
                .iter()
                .map(|element| {
                    let (text, reloc) = typed(element);
                    has_reloc |= reloc;
                    text
                })
                .collect();
            (format!("{{ {} }}", items.join(", ")), has_reloc)
        }
        TypedExprKind::Record(fields) if fields.is_empty() => ("zeroinitializer".into(), false),
        TypedExprKind::Record(fields) => {
            let Type::Record(record_id, arguments) = &value.ty else {
                unreachable!("a record literal has a record type")
            };
            if let Some(packed) = &module.records[*record_id].packed {
                return (
                    packed
                        .pack_fields(fields.iter().map(|(idx, field)| (*idx, field)))
                        .expect("static packed record holds scalar constants")
                        .to_string(),
                    false,
                );
            }
            // The fields stand in the order of the LLVM type of the record.
            let mut ordered: Vec<_> = fields.iter().collect();
            ordered.sort_by_key(|(index, _)| {
                layout::field_slot(*record_id, arguments, module, *index)
            });
            let mut has_reloc = false;
            let items: Vec<String> = ordered
                .into_iter()
                .map(|(_, field)| {
                    let (text, reloc) = typed(field);
                    has_reloc |= reloc;
                    text
                })
                .collect();
            (format!("{{ {} }}", items.join(", ")), has_reloc)
        }
        TypedExprKind::Array(elements) if elements.is_empty() => ("zeroinitializer".into(), false),
        TypedExprKind::Array(elements) => {
            let Type::Array(element) = &value.ty else {
                unreachable!("an array literal has an array type")
            };
            let slot = *sub_index;
            *sub_index += 1;
            let (contents, inner_has_reloc) =
                static_array_contents(element, elements, module, id, section, sub_index, sub_defs);
            let data_name = format!("@tz.static.{id}.sub.{slot}.data");
            let inner_section = if inner_has_reloc { section } else { "" };
            sub_defs.push(format!(
                "{data_name} = private unnamed_addr constant [{} x {}] {contents}{inner_section}, align 16",
                elements.len(),
                llvm_type(element, module)
            ));
            (
                format!("{{ ptr {data_name}, i64 {} }}", elements.len()),
                true,
            )
        }
        TypedExprKind::Construct {
            case_id, payload, ..
        } => {
            let Type::Union(union_id, arguments) = &value.ty else {
                unreachable!("a union case builds a union")
            };
            match union_layout(*union_id, arguments, module) {
                UnionLayout::Enum => (case_id.to_string(), false),
                UnionLayout::Common(common) => {
                    let (payload_text, has_reloc) = match payload {
                        Some(payload) => typed(payload),
                        None => (
                            format!("{} zeroinitializer", llvm_type(&common, module)),
                            false,
                        ),
                    };
                    (
                        format!(
                            "{{ {} {case_id}, {payload_text} }}",
                            tag_type(&value.ty, module)
                        ),
                        has_reloc,
                    )
                }
                UnionLayout::Niche {
                    niche,
                    payload: payload_ty,
                    some,
                    nullary,
                } => {
                    if *case_id == some {
                        let inner = payload.as_deref().expect("niche payload case has payload");
                        if niche.needs_widened_type() {
                            static_constant_widened_bool(
                                inner,
                                &niche.field_path,
                                module,
                                id,
                                section,
                                sub_index,
                                sub_defs,
                            )
                        } else {
                            static_constant(inner, module, id, section, sub_index, sub_defs)
                        }
                    } else {
                        let slot = nullary
                            .iter()
                            .position(|&(c, _)| c == *case_id)
                            .expect("case belongs to niche union");
                        (
                            layout::niche_nullary_constant(&payload_ty, &niche, slot, module),
                            false,
                        )
                    }
                }
                UnionLayout::TagInPadding {
                    flat_payload: Some((payload_ty, tag_field)),
                    ..
                } => {
                    let fields = layout::flat_payload_field_types(&payload_ty, module);
                    let tag_ty = tag_type(&value.ty, module);
                    let mut has_reloc = false;
                    let payload_items: Vec<String> = match payload.as_deref() {
                        Some(inner) => match &inner.kind {
                            TypedExprKind::Tuple(elements) => elements
                                .iter()
                                .map(|el| {
                                    let (t, r) = typed(el);
                                    has_reloc |= r;
                                    t
                                })
                                .collect(),
                            TypedExprKind::Record(rec_fields) => {
                                let Type::Record(record_id, rec_args) = &inner.ty else {
                                    unreachable!("a record literal has a record type")
                                };
                                let mut ordered: Vec<_> = rec_fields.iter().collect();
                                ordered.sort_by_key(|(index, _)| {
                                    layout::field_slot(*record_id, rec_args, module, *index)
                                });
                                ordered
                                    .into_iter()
                                    .map(|(_, f)| {
                                        let (t, r) = typed(f);
                                        has_reloc |= r;
                                        t
                                    })
                                    .collect()
                            }
                            _ => unreachable!("static flat_payload is a tuple or record literal"),
                        },
                        None => fields
                            .iter()
                            .map(|f| format!("{} zeroinitializer", llvm_type(f, module)))
                            .collect(),
                    };
                    let mut items = Vec::with_capacity(payload_items.len() + 1);
                    for (index, item) in payload_items.into_iter().enumerate() {
                        if index == tag_field {
                            items.push(format!("{tag_ty} {case_id}"));
                        }
                        items.push(item);
                    }
                    if tag_field == fields.len() {
                        items.push(format!("{tag_ty} {case_id}"));
                    }
                    (format!("{{ {} }}", items.join(", ")), has_reloc)
                }
                UnionLayout::General { .. }
                | UnionLayout::TagInPadding {
                    flat_payload: None, ..
                } => {
                    unreachable!(
                        "static unions use enum, common, flat tag-in-padding, or niche layout"
                    )
                }
            }
        }
        _ => unreachable!("a static constant holds only static-eligible data"),
    }
}

/// Formats a static constant for a `Tuple`/`Record` literal whose `i1` leaf along `path` is widened
/// to `i8` inside a `UnionLayout::Niche` type (PM28 Phase 1).
fn static_constant_widened_bool(
    value: &TypedExpr,
    path: &[usize],
    module: &CheckedModule,
    id: usize,
    section: &str,
    sub_index: &mut usize,
    sub_defs: &mut Vec<String>,
) -> (String, bool) {
    if path.is_empty() {
        let TypedExprKind::Bool(flag) = value.kind else {
            unreachable!("widened bool leaf is a bool literal")
        };
        return (u8::from(flag).to_string(), false);
    }
    let (first, rest) = (path[0], &path[1..]);
    let mut format_child = |idx: usize, elem: &TypedExpr, has_reloc: &mut bool| {
        if idx == first {
            let (text, reloc) =
                static_constant_widened_bool(elem, rest, module, id, section, sub_index, sub_defs);
            *has_reloc |= reloc;
            let ty_str = layout::widened_bool_llvm_type(&elem.ty, rest, module);
            format!("{ty_str} {text}")
        } else {
            let (text, reloc) = static_constant(elem, module, id, section, sub_index, sub_defs);
            *has_reloc |= reloc;
            format!("{} {text}", llvm_type(&elem.ty, module))
        }
    };
    match &value.kind {
        TypedExprKind::Tuple(elements) => {
            let mut has_reloc = false;
            let items: Vec<String> = elements
                .iter()
                .enumerate()
                .map(|(idx, el)| format_child(idx, el, &mut has_reloc))
                .collect();
            (format!("{{ {} }}", items.join(", ")), has_reloc)
        }
        TypedExprKind::Record(fields) => {
            let Type::Record(record_id, arguments) = &value.ty else {
                unreachable!("a record literal has a record type")
            };
            let mut ordered: Vec<_> = fields.iter().collect();
            ordered.sort_by_key(|(index, _)| {
                layout::field_slot(*record_id, arguments, module, *index)
            });
            let mut has_reloc = false;
            let items: Vec<String> = ordered
                .into_iter()
                .enumerate()
                .map(|(slot, (_, field))| format_child(slot, field, &mut has_reloc))
                .collect();
            (format!("{{ {} }}", items.join(", ")), has_reloc)
        }
        _ => unreachable!("widened bool path traverses tuples and records"),
    }
}

/// The global(s) that hold the static data of a constant (D11 Phase 2, D26). A top-level heap
/// array keeps its elements in `@tz.static.N.data`, which its header points at, and has no global
/// when it is empty; any other value is `@tz.static.N` itself, preceded by `@tz.static.N.sub.K.data`
/// backing globals for any nested non-empty `[T]`. All globals are private, unnamed, and constant;
/// on Mach-O, any global whose initializer contains a pointer carries `section "__DATA_CONST,__const"`
/// (GA15).
pub(super) fn static_definition(
    id: usize,
    value: &TypedExpr,
    module: &CheckedModule,
    wasm: bool,
) -> Option<String> {
    let section = macho_relocated_const_section(wasm);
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
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}{section}"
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
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}{section}"
        ));
    }
    let mut sub_index = 0usize;
    let mut sub_defs = Vec::new();
    let (Type::Array(element), TypedExprKind::Array(elements)) = (&value.ty, &value.kind) else {
        let (body, has_reloc) =
            static_constant(value, module, id, section, &mut sub_index, &mut sub_defs);
        let top_section = if has_reloc { section } else { "" };
        sub_defs.push(format!(
            "@tz.static.{id} = private unnamed_addr constant {} {body}{top_section}",
            llvm_type(&value.ty, module),
        ));
        return Some(sub_defs.join("\n"));
    };
    if elements.is_empty() {
        return None;
    }
    let (contents, has_reloc) = static_array_contents(
        element,
        elements,
        module,
        id,
        section,
        &mut sub_index,
        &mut sub_defs,
    );
    let top_section = if has_reloc { section } else { "" };
    sub_defs.push(format!(
        "@tz.static.{id}.data = private unnamed_addr constant [{} x {}] {contents}{top_section}, align 16",
        elements.len(),
        llvm_type(element, module)
    ));
    Some(sub_defs.join("\n"))
}
