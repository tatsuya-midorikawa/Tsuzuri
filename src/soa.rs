use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::*;

pub(super) const RESERVED_SOA_METHODS: &[&str] = &[
    "empty",
    "with_capacity",
    "length",
    "capacity",
    "is_empty",
    "reserve_mut",
    "push_mut",
    "get",
    "set_mut",
    "pop_mut",
    "clear_mut",
];

#[derive(Clone, Debug)]
pub(super) struct SoaRegistration {
    pub base_id: usize,
    pub soa_id: usize,
    pub module: String,
    pub base_short: String,
    pub soa_short: String,
    pub soa_qualified: String,
    pub span: Span,
}

pub(super) fn register_soa_names(
    record_declarations: &[(&str, &RecordDecl)],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) -> Vec<SoaRegistration> {
    let mut registrations = Vec::new();
    for (base_id, (module, record)) in record_declarations.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        let Some(soa_span) = record.soa else {
            continue;
        };
        let base_qualified = format!("{module}.{}", record.name.text);
        if !names.records.contains_key(&base_qualified) {
            continue;
        }
        let soa_short = format!("{}Soa", record.name.text);
        let soa_qualified = format!("{module}.{soa_short}");
        let soa_id = names.record_names.len();
        let info = NameInfo {
            id: soa_id,
            name: soa_qualified.clone(),
            module: (*module).to_owned(),
            visibility: record.visibility,
        };
        if reserved_type_name(&soa_short)
            || names.records.insert(soa_qualified.clone(), info).is_some()
        {
            let first = record_declarations
                .iter()
                .find(|(other_module, other)| {
                    other_module == module
                        && other.name.text == soa_short
                        && other.name.span != record.name.span
                })
                .map(|(_, other)| other.name.span);
            let dup_ident = Ident {
                text: soa_short,
                span: soa_span,
                provenance: Provenance::User,
            };
            diagnostics.push(duplicate_of(&dup_ident, first));
            continue;
        }
        names.record_names.push(soa_qualified.clone());
        names
            .record_aliases
            .entry(soa_short.clone())
            .or_default()
            .push(soa_qualified.clone());
        names.record_arities.push(record.parameters.len());
        names.record_lengths.push(
            record
                .parameters
                .iter()
                .map(|parameter| parameter.text.starts_with('#'))
                .collect(),
        );
        names.soa_containers.insert(soa_qualified.clone());
        registrations.push(SoaRegistration {
            base_id,
            soa_id,
            module: (*module).to_owned(),
            base_short: record.name.text.clone(),
            soa_short,
            soa_qualified,
            span: record.name.span,
        });
    }
    registrations
}

pub(super) fn synthesize_soa_records(
    registrations: &[SoaRegistration],
    records: &mut Vec<CheckedRecord>,
) {
    for reg in registrations {
        let base = records[reg.base_id].clone();
        debug_assert_eq!(records.len(), reg.soa_id);
        let mut fields = Vec::with_capacity(2 + base.fields.len());
        fields.push(("len".to_owned(), Type::I64));
        fields.push(("cap".to_owned(), Type::I64));
        for (index, (_, field_ty)) in base.fields.iter().enumerate() {
            fields.push((
                format!("col_{index}"),
                Type::Vec(Box::new(field_ty.clone())),
            ));
        }
        records.push(CheckedRecord {
            name: reg.soa_qualified.clone(),
            visibility: base.visibility,
            origin: base.origin,
            parameters: base.parameters,
            fields,
            span: base.span,
            user_drop: false,
            c_layout: None,
            packed: None,
            has_soa: false,
            soa_for: Some(reg.base_id),
            newtype: None,
            com_methods_for: None,
            region_count: 0,
            field_regions: Vec::new(),
            exclusive_regions: 0,
            region_targets: Vec::new(),
            field_targets: Vec::new(),
            size: None,
            recursive: Default::default(),
            facts: Default::default(),
        });
    }
}

pub(super) fn validate_soa_records(
    registrations: &[SoaRegistration],
    declarations: &[(&str, &RecordDecl)],
    records: &[CheckedRecord],
    unions: &[CheckedUnion],
    diagnostics: &mut Diagnostics,
) {
    if registrations.is_empty() {
        return;
    }
    let types = TypeContext { records, unions };
    for reg in registrations {
        if diagnostics.is_full() {
            break;
        }
        let Some(base) = types.records.get(reg.base_id) else {
            continue;
        };
        let (_, decl) = declarations[reg.base_id];
        for (index, (field_name, field_ty)) in base.fields.iter().enumerate() {
            if field_ty.contains_stored_reference(&types) {
                let field_span = decl
                    .fields
                    .get(index)
                    .map_or(reg.span, |field| field.ty.span);
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ExpectedToken,
                    format!(
                        "field '{field_name}' of '@soa' record '{}' holds a borrowed reference; 'Vec' columns require owned elements",
                        reg.base_short
                    ),
                    field_span,
                ));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn declare_soa_methods(
    registrations: &[SoaRegistration],
    declarations: &[(&str, &RecordDecl)],
    names: &mut Names,
    types: TypeContext<'_>,
    function_declarations: &mut Vec<(String, FunctionDecl)>,
    inline_by_decl: &mut BTreeMap<usize, InlineHint>,
    cold_by_decl: &mut BTreeSet<usize>,
    asserts_by_decl: &mut BTreeMap<usize, Asserts>,
    diagnostics: &mut Diagnostics,
) {
    if registrations.is_empty() {
        return;
    }
    let maybe_id = names.unions.get("Maybe.Maybe").map(|info| info.id);
    for reg in registrations {
        if diagnostics.is_full() {
            break;
        }
        let (_, decl) = declarations[reg.base_id];
        let base = &types.records[reg.base_id];
        let built = (|| -> Result<(), Diagnostic> {
            let builder = SoaAst {
                span: reg.span,
                nodes: Cell::new(0),
            };
            let type_args: Box<[Type]> = base
                .parameters
                .iter()
                .cloned()
                .map(Type::Variable)
                .collect();
            let node_ty = Type::Record(reg.base_id, type_args.clone());
            let soa_ty = Type::Record(reg.soa_id, type_args.clone());
            let ref_soa = Type::Reference(Box::new(soa_ty.clone()), false);
            let mut_soa = Type::Reference(Box::new(soa_ty.clone()), true);
            let node_key = key_path(&base.name);
            let soa_key = key_path(&reg.soa_qualified);

            let mut pure_asserts = Asserts::default();
            pure_asserts.insert(EffectKind::NoAlloc);
            pure_asserts.insert(EffectKind::NoCopy);
            pure_asserts.insert(EffectKind::NoTrap);
            pure_asserts.insert(EffectKind::Terminates);

            let mut push_fn = |fn_name: String,
                               visibility: Visibility,
                               params: Vec<(&str, Type, bool)>,
                               result: Type,
                               constraints: Vec<ConstraintExpr>,
                               body: Expr,
                               inline: Option<InlineHint>,
                               cold: bool,
                               pure_fx: bool|
             -> usize {
                let id = function_declarations.len();
                names.soa_generated_fns.insert(id);
                if let Some(hint) = inline {
                    inline_by_decl.insert(id, hint);
                }
                if cold {
                    cold_by_decl.insert(id);
                }
                if pure_fx {
                    asserts_by_decl.insert(id, pure_asserts);
                }
                let parameters = params
                    .into_iter()
                    .map(|(pname, pty, own_wrap)| {
                        let base_expr = polymorph::type_expression(&pty, &types, reg.span);
                        let ty = if own_wrap {
                            TypeExpr {
                                kind: TypeExprKind::Own(Box::new(base_expr)),
                                span: reg.span,
                            }
                        } else {
                            base_expr
                        };
                        Parameter {
                            name: builder.ident(pname),
                            mutable: false,
                            ty,
                            json: None,
                            bits: None,
                        }
                    })
                    .collect();
                function_declarations.push((
                    reg.module.clone(),
                    FunctionDecl {
                        doc: None,
                        name: builder.ident(fn_name),
                        type_parameters: decl.parameters.clone(),
                        regions: Vec::new(),
                        recursion: None,
                        visibility,
                        exported: false,
                        constant: false,
                        pure: false,
                        parameters,
                        result: polymorph::type_expression(&result, &types, reg.span),
                        constraints,
                        body,
                        contracts: Vec::new(),
                    },
                ));
                id
            };

            // 0. Private cold slow-path helper `$soa$<SoaShort>$__grow_one`.
            let grow_fn_name = format!("$soa${}$__grow_one", reg.soa_short);
            let grow_qualified = format!("{}.{grow_fn_name}", reg.module);
            {
                builder.reset();
                let mut bindings = Vec::with_capacity(base.fields.len());
                for index in 0..base.fields.len() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let call = builder.builtin("Vec.__grow_one_mut", vec![col_mut])?;
                    if index == 0 {
                        bindings.push(builder.bind("$next_cap", call));
                    } else {
                        bindings.push(builder.stmt(call));
                    }
                }
                let set_cap = builder.assign_field("$soa", "cap", builder.name("$next_cap")?)?;
                let body = builder.block(bindings, set_cap)?;
                push_fn(
                    grow_fn_name,
                    Visibility::Private,
                    vec![("$soa", mut_soa.clone(), false)],
                    Type::Unit,
                    Vec::new(),
                    body,
                    Some(InlineHint::Never),
                    true,
                    false,
                );
            }

            // 1. `empty :: unit -> <Name>Soa<...>`
            {
                builder.reset();
                let body = builder.empty_soa_literal(&soa_key, base.fields.len())?;
                let id = push_fn(
                    format!("$soa${}$empty", reg.soa_short),
                    base.visibility,
                    vec![("$_unit", Type::Unit, true)],
                    soa_ty.clone(),
                    Vec::new(),
                    body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                names.soa_empty_fns.insert(id);
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "empty".to_owned()), id);
            }

            // 2. `with_capacity :: own i64 -> <Name>Soa<...>`
            {
                builder.reset();
                let non_neg = builder.binary(
                    BinaryOp::GreaterEqual,
                    builder.name("$cap")?,
                    builder.i64_lit(0)?,
                )?;
                let check = builder.builtin("assert", vec![non_neg])?;
                let is_zero =
                    builder.binary(BinaryOp::Equal, builder.name("$cap")?, builder.i64_lit(0)?)?;
                let empty_branch = builder.empty_soa_literal(&soa_key, base.fields.len())?;
                let mut alloc_fields = Vec::with_capacity(2 + base.fields.len());
                alloc_fields.push(builder.record_field("len", builder.i64_lit(0)?));
                alloc_fields.push(builder.record_field("cap", builder.name("$cap")?));
                for index in 0..base.fields.len() {
                    let col = builder.builtin("Vec.with_cap", vec![builder.name("$cap")?])?;
                    alloc_fields.push(builder.record_field(&format!("col_{index}"), col));
                }
                let alloc_branch = builder.record_lit(&soa_key, alloc_fields)?;
                let cond = builder.conditional(is_zero, empty_branch, alloc_branch)?;
                let body = builder.block(vec![builder.stmt(check)], cond)?;
                let id = push_fn(
                    format!("$soa${}$with_capacity", reg.soa_short),
                    base.visibility,
                    vec![("$cap", Type::I64, true)],
                    soa_ty.clone(),
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "with_capacity".to_owned()), id);
            }

            // 3. `length :: ref <Name>Soa<...> -> i64`
            {
                builder.reset();
                let body = builder.field("$soa", "len")?;
                let id = push_fn(
                    format!("$soa${}$length", reg.soa_short),
                    base.visibility,
                    vec![("$soa", ref_soa.clone(), false)],
                    Type::I64,
                    Vec::new(),
                    body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "length".to_owned()), id);
            }

            // 4. `capacity :: ref <Name>Soa<...> -> i64`
            {
                builder.reset();
                let body = builder.field("$soa", "cap")?;
                let id = push_fn(
                    format!("$soa${}$capacity", reg.soa_short),
                    base.visibility,
                    vec![("$soa", ref_soa.clone(), false)],
                    Type::I64,
                    Vec::new(),
                    body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "capacity".to_owned()), id);
            }

            // 5. `is_empty :: ref <Name>Soa<...> -> bool`
            {
                builder.reset();
                let len = builder.field("$soa", "len")?;
                let body = builder.binary(BinaryOp::Equal, len, builder.i64_lit(0)?)?;
                let id = push_fn(
                    format!("$soa${}$is_empty", reg.soa_short),
                    base.visibility,
                    vec![("$soa", ref_soa.clone(), false)],
                    Type::Bool,
                    Vec::new(),
                    body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "is_empty".to_owned()), id);
            }

            // 6. `reserve_mut :: own i64 -> ref mut <Name>Soa<...> -> unit`
            {
                builder.reset();
                let add_u = builder.as_i64u(builder.name("$additional")?)?;
                let avail = builder.binary(
                    BinaryOp::Subtract,
                    builder.i64_lit(i64::MAX)?,
                    builder.field("$soa", "len")?,
                )?;
                let avail_u = builder.as_i64u(avail)?;
                let valid = builder.binary(BinaryOp::LessEqual, add_u, avail_u)?;
                let check = builder.builtin("assert", vec![valid])?;
                let required_expr = builder.binary(
                    BinaryOp::Add,
                    builder.field("$soa", "len")?,
                    builder.name("$additional")?,
                )?;
                let need_grow = builder.binary(
                    BinaryOp::Greater,
                    builder.name("$required")?,
                    builder.field("$soa", "cap")?,
                )?;
                let cap_zero = builder.binary(
                    BinaryOp::Equal,
                    builder.field("$soa", "cap")?,
                    builder.i64_lit(0)?,
                )?;
                let init_cap = builder.conditional(
                    cap_zero,
                    builder.i64_lit(4)?,
                    builder.field("$soa", "cap")?,
                )?;
                let loop_cond = builder.binary(
                    BinaryOp::Less,
                    builder.name("$next_cap")?,
                    builder.name("$required")?,
                )?;
                let fits_half = builder.binary(
                    BinaryOp::LessEqual,
                    builder.name("$next_cap")?,
                    builder.i64_lit(4_611_686_018_427_387_903)?,
                )?;
                let check_half = builder.builtin("assert", vec![fits_half])?;
                let doubled = builder.binary(
                    BinaryOp::Multiply,
                    builder.name("$next_cap")?,
                    builder.i64_lit(2)?,
                )?;
                let update_next = builder.make(ExprKind::Assign(
                    Box::new(builder.name("$next_cap")?),
                    Box::new(doubled),
                ))?;
                let loop_body = builder.block(vec![builder.stmt(check_half)], update_next)?;
                let grow_loop = builder.make(ExprKind::While {
                    condition: Box::new(loop_cond),
                    body: Box::new(loop_body),
                })?;
                let mut grow_stmts = Vec::with_capacity(2 + base.fields.len());
                grow_stmts.push(builder.mut_bind("$next_cap", init_cap));
                grow_stmts.push(builder.stmt(grow_loop));
                for index in 0..base.fields.len() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let set_col = builder.builtin(
                        "Vec.__set_capacity_mut",
                        vec![builder.name("$next_cap")?, col_mut],
                    )?;
                    grow_stmts.push(builder.stmt(set_col));
                }
                let set_soa_cap =
                    builder.assign_field("$soa", "cap", builder.name("$next_cap")?)?;
                let grow_block = builder.block(grow_stmts, set_soa_cap)?;
                let branch = builder.conditional(need_grow, grow_block, builder.unit()?)?;
                let body = builder.block(
                    vec![
                        builder.stmt(check),
                        builder.bind("$required", required_expr),
                    ],
                    branch,
                )?;
                let id = push_fn(
                    format!("$soa${}$reserve_mut", reg.soa_short),
                    base.visibility,
                    vec![
                        ("$additional", Type::I64, true),
                        ("$soa", mut_soa.clone(), false),
                    ],
                    Type::Unit,
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "reserve_mut".to_owned()), id);
            }

            // 7. `push_mut :: own Node<...> -> ref mut <Name>Soa<...> -> i64`
            {
                builder.reset();
                let has_room = builder.binary(
                    BinaryOp::Less,
                    builder.field("$soa", "len")?,
                    builder.field("$soa", "cap")?,
                )?;
                let likely_room = builder.builtin("Bool.likely", vec![has_room])?;
                let reborrow_soa = builder.borrow_expr(builder.name("$soa")?, true)?;
                let grow_call = builder.call_qualified(&grow_qualified, vec![reborrow_soa])?;
                let ensure_room = builder.conditional(likely_room, builder.unit()?, grow_call)?;
                let mut inner_stmts = Vec::with_capacity(base.fields.len() + 1);
                for index in 0..base.fields.len() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let push = builder.builtin(
                        "Vec.__push_unchecked",
                        vec![
                            builder.name("$idx")?,
                            builder.name(&format!("$v{index}"))?,
                            col_mut,
                        ],
                    )?;
                    inner_stmts.push(builder.stmt(push));
                }
                let next_len =
                    builder.binary(BinaryOp::Add, builder.name("$idx")?, builder.i64_lit(1)?)?;
                let set_len = builder.assign_field("$soa", "len", next_len)?;
                inner_stmts.push(builder.stmt(set_len));
                let arm_body = builder.block(inner_stmts, builder.name("$idx")?)?;
                let destructured =
                    builder.destructure_record("$item", &node_key, &base.fields, arm_body)?;
                let body = builder.block(
                    vec![
                        builder.stmt(ensure_room),
                        builder.bind("$idx", builder.field("$soa", "len")?),
                    ],
                    destructured,
                )?;
                let id = push_fn(
                    format!("$soa${}$push_mut", reg.soa_short),
                    base.visibility,
                    vec![
                        ("$item", node_ty.clone(), true),
                        ("$soa", mut_soa.clone(), false),
                    ],
                    Type::I64,
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "push_mut".to_owned()), id);
            }

            // 8. `get :: [Copy<...> =>] own i64 -> ref <Name>Soa<...> -> Node<...>`
            {
                let mut non_copy_field = None;
                for (fname, fty) in &base.fields {
                    let optimistic = polymorph::map_type(fty, &mut |part| match part {
                        Type::Variable(v) if v.starts_with('#') => Type::Length(1),
                        Type::Variable(_) => Type::I64,
                        _ => part.clone(),
                    });
                    if !optimistic.is_copy(&types) {
                        non_copy_field = Some((fname.clone(), fty.display(&types)));
                        break;
                    }
                }
                if let Some(reason) = non_copy_field {
                    names
                        .soa_noncopy_get
                        .insert(reg.soa_qualified.clone(), reason);
                } else {
                    builder.reset();
                    let constraints: Vec<ConstraintExpr> = base
                        .fields
                        .iter()
                        .map(|(_, fty)| fty)
                        .filter(|fty| !fty.is_copy(&types))
                        .cloned()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .map(|fty| ConstraintExpr {
                            name: ConstraintName::Class(builder.ident("Copy")),
                            ty: polymorph::type_expression(&fty, &types, reg.span),
                            extra_args: Vec::new(),
                        })
                        .collect();
                    let in_bounds = builder.bounds_check("$idx", "$soa")?;
                    let mut rec_fields = Vec::with_capacity(base.fields.len());
                    for (index, (fname, _)) in base.fields.iter().enumerate() {
                        let col_ref =
                            builder.borrow_field("$soa", &format!("col_{index}"), false)?;
                        let elem = builder
                            .builtin("Vec.__at_unchecked", vec![builder.name("$idx")?, col_ref])?;
                        rec_fields.push(builder.record_field(fname, elem));
                    }
                    let constructed = builder.record_lit(&node_key, rec_fields)?;
                    let body = builder.block(vec![builder.stmt(in_bounds)], constructed)?;
                    let id = push_fn(
                        format!("$soa${}$get", reg.soa_short),
                        base.visibility,
                        vec![("$idx", Type::I64, true), ("$soa", ref_soa.clone(), false)],
                        node_ty.clone(),
                        constraints,
                        body,
                        None,
                        false,
                        false,
                    );
                    names
                        .soa_calls
                        .insert((reg.soa_qualified.clone(), "get".to_owned()), id);
                }
            }

            // 9. `set_mut :: own i64 -> own Node<...> -> ref mut <Name>Soa<...> -> unit`
            {
                builder.reset();
                let in_bounds = builder.bounds_check("$idx", "$soa")?;
                let mut inner_stmts = Vec::with_capacity(base.fields.len());
                for index in 0..base.fields.len() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let set_col = builder.builtin(
                        "Vec.__set_unchecked",
                        vec![
                            builder.name("$idx")?,
                            builder.name(&format!("$v{index}"))?,
                            col_mut,
                        ],
                    )?;
                    inner_stmts.push(builder.stmt(set_col));
                }
                let arm_body = builder.block(inner_stmts, builder.unit()?)?;
                let destructured =
                    builder.destructure_record("$item", &node_key, &base.fields, arm_body)?;
                let body = builder.block(vec![builder.stmt(in_bounds)], destructured)?;
                let id = push_fn(
                    format!("$soa${}$set_mut", reg.soa_short),
                    base.visibility,
                    vec![
                        ("$idx", Type::I64, true),
                        ("$item", node_ty.clone(), true),
                        ("$soa", mut_soa.clone(), false),
                    ],
                    Type::Unit,
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "set_mut".to_owned()), id);
            }

            // 10. `pop_mut :: ref mut <Name>Soa<...> -> Maybe<Node<...>>`
            if let Some(maybe_union_id) = maybe_id {
                builder.reset();
                let maybe_node_ty =
                    Type::Union(maybe_union_id, vec![node_ty.clone()].into_boxed_slice());
                let is_zero = builder.binary(
                    BinaryOp::Equal,
                    builder.field("$soa", "len")?,
                    builder.i64_lit(0)?,
                )?;
                let none_expr = builder.union_case("Maybe.Maybe", "None", None)?;
                let idx_expr = builder.binary(
                    BinaryOp::Subtract,
                    builder.field("$soa", "len")?,
                    builder.i64_lit(1)?,
                )?;
                let set_len = builder.assign_field("$soa", "len", builder.name("$idx")?)?;
                let mut pop_bindings = Vec::with_capacity(2 + base.fields.len());
                pop_bindings.push(builder.bind("$idx", idx_expr));
                pop_bindings.push(builder.stmt(set_len));
                let mut rec_fields = Vec::with_capacity(base.fields.len());
                for (index, (fname, _)) in base.fields.iter().enumerate() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let popped = builder
                        .builtin("Vec.__pop_unchecked", vec![builder.name("$idx")?, col_mut])?;
                    let vname = format!("$v{index}");
                    pop_bindings.push(builder.bind(vname.clone(), popped));
                    rec_fields.push(builder.record_field(fname, builder.name(&vname)?));
                }
                let node_val = builder.record_lit(&node_key, rec_fields)?;
                let some_expr = builder.union_case("Maybe.Maybe", "Some", Some(node_val))?;
                let pop_branch = builder.block(pop_bindings, some_expr)?;
                let body = builder.conditional(is_zero, none_expr, pop_branch)?;
                let id = push_fn(
                    format!("$soa${}$pop_mut", reg.soa_short),
                    base.visibility,
                    vec![("$soa", mut_soa.clone(), false)],
                    maybe_node_ty,
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "pop_mut".to_owned()), id);
            }

            // 11. `clear_mut :: ref mut <Name>Soa<...> -> unit`
            {
                builder.reset();
                let mut stmts = Vec::with_capacity(base.fields.len());
                for index in 0..base.fields.len() {
                    let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                    let cleared = builder.builtin("Vec.__clear_mut", vec![col_mut])?;
                    stmts.push(builder.stmt(cleared));
                }
                let set_zero = builder.assign_field("$soa", "len", builder.i64_lit(0)?)?;
                let body = builder.block(stmts, set_zero)?;
                let id = push_fn(
                    format!("$soa${}$clear_mut", reg.soa_short),
                    base.visibility,
                    vec![("$soa", mut_soa.clone(), false)],
                    Type::Unit,
                    Vec::new(),
                    body,
                    None,
                    false,
                    false,
                );
                names
                    .soa_calls
                    .insert((reg.soa_qualified.clone(), "clear_mut".to_owned()), id);
            }

            // 12. Zero-copy column slice accessors (`<f>`, `<f>_mut`, `col_<f>`, `col_<f>_mut`).
            let mut shared_ids = Vec::with_capacity(base.fields.len());
            let mut mut_ids = Vec::with_capacity(base.fields.len());
            for (index, (fname, fty)) in base.fields.iter().enumerate() {
                builder.reset();
                let shared_slice_ty =
                    Type::Reference(Box::new(Type::Array(Box::new(fty.clone()))), false);
                let col_ref = builder.borrow_field("$soa", &format!("col_{index}"), false)?;
                let slice_call =
                    builder.builtin("Vec.__slice_with_len", vec![builder.name("$n")?, col_ref])?;
                let shared_body = builder.block(
                    vec![builder.bind("$n", builder.field("$soa", "len")?)],
                    slice_call,
                )?;
                let shared_id = push_fn(
                    format!("$soa${}$col${fname}", reg.soa_short),
                    base.visibility,
                    vec![("$soa", ref_soa.clone(), false)],
                    shared_slice_ty,
                    Vec::new(),
                    shared_body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                shared_ids.push(shared_id);

                builder.reset();
                let mut_slice_ty =
                    Type::Reference(Box::new(Type::ArrayView(Box::new(fty.clone()))), true);
                let col_mut = builder.borrow_field("$soa", &format!("col_{index}"), true)?;
                let mut_slice_call = builder.builtin(
                    "Vec.__mut_slice_with_len",
                    vec![builder.name("$n")?, col_mut],
                )?;
                let mut_body = builder.block(
                    vec![builder.bind("$n", builder.field("$soa", "len")?)],
                    mut_slice_call,
                )?;
                let mut_id = push_fn(
                    format!("$soa${}$col_mut${fname}", reg.soa_short),
                    base.visibility,
                    vec![("$soa", mut_soa.clone(), false)],
                    mut_slice_ty,
                    Vec::new(),
                    mut_body,
                    Some(InlineHint::Always),
                    false,
                    true,
                );
                mut_ids.push(mut_id);
            }
            for index in 0..base.fields.len() {
                let field_span = decl
                    .fields
                    .get(index)
                    .map_or(reg.span, |field| field.name.span);
                function_declarations[shared_ids[index]].1.name.span = field_span;
                function_declarations[mut_ids[index]].1.name.span = field_span;
            }

            // Detect any generated column-accessor collision across distinct fields before registering.
            let mut claimed: BTreeMap<String, (usize, String)> = BTreeMap::new();
            for (index, (fname, _)) in base.fields.iter().enumerate() {
                let mut_name = format!("{fname}_mut");
                let col_name = format!("col_{fname}");
                let col_mut_name = format!("col_{fname}_mut");
                for (candidate, fn_id) in [
                    (fname.clone(), shared_ids[index]),
                    (mut_name, mut_ids[index]),
                    (col_name, shared_ids[index]),
                    (col_mut_name, mut_ids[index]),
                ] {
                    if RESERVED_SOA_METHODS.contains(&candidate.as_str()) {
                        continue;
                    }
                    if let Some((other_index, other_fname)) = claimed.get(&candidate) {
                        if *other_index != index {
                            let field_span = decl
                                .fields
                                .get(index)
                                .map_or(reg.span, |field| field.name.span);
                            return Err(Diagnostic::of(
                                DiagnosticKind::DuplicateName,
                                format!(
                                    "'@soa' record '{}' generates conflicting column accessor '{candidate}' for fields '{other_fname}' and '{fname}'; rename one of the fields",
                                    reg.base_short
                                ),
                                field_span,
                            ));
                        }
                        continue;
                    }
                    claimed.insert(candidate.clone(), (index, fname.clone()));
                    let key = (reg.soa_qualified.clone(), candidate);
                    names.soa_calls.insert(key.clone(), fn_id);
                    names.soa_field_calls.insert(key, index);
                }
            }
            Ok(())
        })();
        if let Err(error) = built {
            diagnostics.push(error);
        }
    }
}

struct SoaAst {
    span: Span,
    nodes: Cell<usize>,
}

impl SoaAst {
    fn reset(&self) {
        self.nodes.set(0);
    }

    fn ident(&self, text: impl Into<String>) -> Ident {
        Ident {
            text: text.into(),
            span: self.span,
            provenance: Provenance::Generated,
        }
    }

    fn make(&self, kind: ExprKind) -> Result<Expr, Diagnostic> {
        use ExprKind::*;
        let sub = match &kind {
            Name(_) | QualifiedFunction(_) | Integer(..) | Bool(_) | Unit => 0,
            Field(value, _)
            | Borrow(value, ..)
            | Dereference(value, _)
            | Cast(value, _)
            | Unary(_, value) => value.depth,
            Binary(_, left, right) | Assign(left, right) => left.depth.max(right.depth),
            Call(callee, arguments) => arguments
                .iter()
                .map(|value| value.depth)
                .max()
                .unwrap_or(0)
                .max(callee.depth),
            If {
                condition,
                then_branch,
                else_branch,
            } => condition
                .depth
                .max(then_branch.depth)
                .max(else_branch.depth),
            While { condition, body } => condition.depth.max(body.depth),
            Block { bindings, result } => bindings
                .iter()
                .map(|binding| binding.value.depth)
                .max()
                .unwrap_or(0)
                .max(result.depth),
            Match { value, arms, .. } => arms
                .iter()
                .map(|arm| arm.body.depth.max(arm.pattern.depth))
                .max()
                .unwrap_or(0)
                .max(value.depth),
            Record { fields, .. } => fields
                .iter()
                .map(|field| field.value.depth)
                .max()
                .unwrap_or(0),
            _ => 1,
        };
        let depth = sub + 1;
        self.nodes.set(self.nodes.get() + 1);
        if depth > MAX_NESTING || self.nodes.get() > 32_768 {
            return Err(Diagnostic::of(
                DiagnosticKind::DerivingExpressionLimit,
                "'@soa' container synthesis exceeds the expression depth or node limit",
                self.span,
            ));
        }
        Ok(Expr {
            kind,
            span: self.span,
            depth,
        })
    }

    fn name(&self, text: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Name(self.ident(text)))
    }

    fn unit(&self) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Unit)
    }

    fn i64_lit(&self, value: i64) -> Result<Expr, Diagnostic> {
        debug_assert!(value >= 0);
        self.make(ExprKind::Integer(value as u128, Some("i64".into())))
    }

    fn as_i64u(&self, value: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Cast(
            Box::new(value),
            TypeExpr {
                kind: TypeExprKind::Named("i64u".into()),
                span: self.span,
            },
        ))
    }

    fn field(&self, owner: &str, field: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Field(
            Box::new(self.name(owner)?),
            self.ident(field),
        ))
    }

    fn borrow_expr(&self, value: Expr, mutable: bool) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Borrow(
            Box::new(value),
            mutable,
            Notation::Keyword,
        ))
    }

    fn borrow_field(&self, owner: &str, field: &str, mutable: bool) -> Result<Expr, Diagnostic> {
        let access = self.field(owner, field)?;
        self.borrow_expr(access, mutable)
    }

    fn assign_field(&self, owner: &str, field: &str, value: Expr) -> Result<Expr, Diagnostic> {
        let target = self.field(owner, field)?;
        self.make(ExprKind::Assign(Box::new(target), Box::new(value)))
    }

    fn binary(&self, op: BinaryOp, left: Expr, right: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Binary(op, Box::new(left), Box::new(right)))
    }

    fn conditional(
        &self,
        condition: Expr,
        then_branch: Expr,
        else_branch: Expr,
    ) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::If {
            condition: Box::new(condition),
            then_branch: Box::new(then_branch),
            else_branch: Box::new(else_branch),
        })
    }

    fn builtin(&self, name: &str, arguments: Vec<Expr>) -> Result<Expr, Diagnostic> {
        let callee = self.make(ExprKind::QualifiedFunction(self.ident(name)))?;
        self.make(ExprKind::Call(Box::new(callee), arguments))
    }

    fn call_qualified(&self, qualified: &str, arguments: Vec<Expr>) -> Result<Expr, Diagnostic> {
        let callee = self.make(ExprKind::QualifiedFunction(self.ident(qualified)))?;
        self.make(ExprKind::Call(Box::new(callee), arguments))
    }

    fn bounds_check(&self, idx_var: &str, soa_var: &str) -> Result<Expr, Diagnostic> {
        let idx_u = self.as_i64u(self.name(idx_var)?)?;
        let len_u = self.as_i64u(self.field(soa_var, "len")?)?;
        let ok = self.binary(BinaryOp::Less, idx_u, len_u)?;
        self.builtin("assert", vec![ok])
    }

    fn record_field(&self, name: &str, value: Expr) -> RecordField {
        RecordField {
            name: self.ident(name),
            value,
            shorthand: false,
        }
    }

    fn record_lit(&self, key_name: &str, fields: Vec<RecordField>) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Record {
            name: Box::new(self.ident(key_name)),
            fields,
        })
    }

    fn empty_soa_literal(&self, soa_key: &str, col_count: usize) -> Result<Expr, Diagnostic> {
        let mut fields = Vec::with_capacity(2 + col_count);
        fields.push(self.record_field("len", self.i64_lit(0)?));
        fields.push(self.record_field("cap", self.i64_lit(0)?));
        for index in 0..col_count {
            let empty_vec = self.builtin("Vec.empty", Vec::new())?;
            fields.push(self.record_field(&format!("col_{index}"), empty_vec));
        }
        self.record_lit(soa_key, fields)
    }

    fn union_case(
        &self,
        union_qualified: &str,
        case_name: &str,
        payload: Option<Expr>,
    ) -> Result<Expr, Diagnostic> {
        let case_expr = self.make(ExprKind::Field(
            Box::new(self.name(&key_path(union_qualified))?),
            self.ident(case_name),
        ))?;
        match payload {
            Some(value) => self.make(ExprKind::Call(Box::new(case_expr), vec![value])),
            None => Ok(case_expr),
        }
    }

    fn bind(&self, name: impl Into<String>, value: Expr) -> Binding {
        Binding {
            name: self.ident(name),
            pattern: None,
            mutable: false,
            using: false,
            recursion: Recursion::None,
            annotation: None,
            value,
            else_branch: None,
        }
    }

    fn mut_bind(&self, name: impl Into<String>, value: Expr) -> Binding {
        Binding {
            name: self.ident(name),
            pattern: None,
            mutable: true,
            using: false,
            recursion: Recursion::None,
            annotation: None,
            value,
            else_branch: None,
        }
    }

    fn stmt(&self, value: Expr) -> Binding {
        self.bind("_", value)
    }

    fn block(&self, bindings: Vec<Binding>, result: Expr) -> Result<Expr, Diagnostic> {
        if bindings.is_empty() {
            return Ok(result);
        }
        self.make(ExprKind::Block {
            bindings,
            result: Box::new(result),
        })
    }

    fn destructure_record(
        &self,
        scrutinee: &str,
        node_key: &str,
        fields: &[(String, Type)],
        body: Expr,
    ) -> Result<Expr, Diagnostic> {
        let field_patterns: Vec<RecordPatternField> = fields
            .iter()
            .enumerate()
            .map(|(index, (fname, _))| RecordPatternField {
                name: self.ident(fname),
                pattern: Pattern {
                    kind: PatternKind::Binding(self.ident(format!("$v{index}"))),
                    span: self.span,
                    depth: 1,
                },
                shorthand: false,
            })
            .collect();
        let pattern = Pattern {
            kind: PatternKind::Record(Some(self.ident(node_key)), field_patterns),
            span: self.span,
            depth: 2,
        };
        let arm = MatchArm {
            pattern,
            guard: None,
            body,
            span: self.span,
        };
        self.make(ExprKind::Match {
            value: Box::new(self.name(scrutinee)?),
            arms: vec![arm],
            origin: MatchOrigin::Explicit,
        })
    }
}
