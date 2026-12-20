use super::*;

fn failure(kind: DiagnosticKind, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::of(kind, message, span)
}

fn children(expression: &TypeExpr) -> Vec<&TypeExpr> {
    match &expression.kind {
        TypeExprKind::Apply(_, arguments) => arguments.iter().collect(),
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner) => vec![inner],
        TypeExprKind::FixedArray(element, _) => vec![element],
        TypeExprKind::Tuple(elements) => elements.iter().collect(),
        TypeExprKind::AnonymousUnion(elements) => elements.iter().collect(),
        TypeExprKind::Function(parameters, result) => parameters
            .iter()
            .chain(std::iter::once(result.as_ref()))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn has_regions(expression: &TypeExpr) -> bool {
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        if matches!(
            expression.kind,
            TypeExprKind::Regions(..) | TypeExprKind::Quantified(..)
        ) {
            return true;
        }
        pending.extend(children(expression));
    }
    false
}

/// `children` stops at quantified function types, whose regions are their own.
fn has_quantifier(expression: &TypeExpr) -> bool {
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        if matches!(expression.kind, TypeExprKind::Quantified(..)) {
            return true;
        }
        pending.extend(children(expression));
    }
    false
}

fn misplaced_quantifier(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::MisplacedRegionQuantifier,
        span,
        "region-quantified function types are only supported as whole parameter types of a named function",
    )
}

#[derive(Clone, Copy)]
enum RegionSite {
    Signature,
    Field,
    Case,
}

pub(super) fn reject_local(expression: &TypeExpr) -> Result<(), Diagnostic> {
    if has_regions(expression) {
        Err(failure(
            DiagnosticKind::NamedRegionInLocal,
            expression.span,
            "named regions belong in function signatures, record declarations, or union declarations; let local borrows be inferred",
        ))
    } else {
        Ok(())
    }
}

fn labels(
    expression: &TypeExpr,
    declared: &BTreeSet<String>,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
    site: RegionSite,
) -> Result<BTreeSet<String>, Diagnostic> {
    let mut labels = BTreeSet::new();
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        if matches!(expression.kind, TypeExprKind::Function(..)) && has_regions(expression) {
            return Err(failure(
                DiagnosticKind::NamedRegionInFunctionType,
                expression.span,
                "named regions inside higher-order function types are not supported; use a named function with all parameters bound",
            ));
        }
        if let TypeExprKind::Regions(inner, regions) = &expression.kind {
            // `slot_labels` takes a whole record or union with several regions; nested ones would mix regions.
            if let Some((kind, count)) = aggregate_regions(inner, module, names, types)
                && count >= 2
            {
                return Err(if regions.len() == count {
                    mixing(expression.span, site)
                } else {
                    region_count_mismatch(expression.span, kind, count)
                });
            }
            if regions.len() != 1 {
                return Err(failure(
                    DiagnosticKind::MultipleRegionsOnValue,
                    expression.span,
                    "each borrowed value has one named region; split values with independent regions",
                ));
            }
            let ty = resolve_type(inner, module, names)?;
            if !ty.carries_loans(&types) || matches!(ty, Type::Function(..) | Type::Once(_)) {
                return Err(failure(
                    DiagnosticKind::RegionOnNonBorrow,
                    expression.span,
                    "a named region requires a reference or an aggregate carrying borrows",
                ));
            }
            for region in regions {
                if !declared.contains(&region.text) {
                    return Err(undeclared(region));
                }
                labels.insert(region.text.clone());
            }
        }
        pending.extend(children(expression));
    }
    if labels.len() > 1 {
        return Err(mixing(expression.span, site));
    }
    Ok(labels)
}

fn undeclared(region: &Ident) -> Diagnostic {
    failure(
        DiagnosticKind::UndeclaredRegion,
        region.span,
        format!(
            "undeclared region '{}'; add it after the declaration name",
            region.text
        ),
    )
}

fn mixing(span: Span, site: RegionSite) -> Diagnostic {
    failure(
        DiagnosticKind::FieldMixesRegions,
        span,
        match site {
            RegionSite::Field => {
                "one field cannot mix distinct named regions; give each field one region or use a record type with several regions"
            }
            RegionSite::Case => {
                "one case cannot mix distinct named regions; give each case one region or use a record or union type with several regions"
            }
            RegionSite::Signature => {
                "one parameter or result cannot mix distinct named regions; use separate parameters"
            }
        },
    )
}

fn region_count_mismatch(span: Span, kind: &str, count: usize) -> Diagnostic {
    failure(
        DiagnosticKind::RegionCountMismatch,
        span,
        format!(
            "the {kind} declares {count} regions; write exactly {count} region names in declaration order"
        ),
    )
}

/// The kind and region count of the record or named union that `expression` names, if any.
fn aggregate_regions(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
) -> Option<(&'static str, usize)> {
    match resolve_type(expression, module, names) {
        Ok(Type::Record(id, _)) => Some(("record", types.records[id].region_count)),
        Ok(Type::Union(id, _)) if !types.unions[id].is_anonymous() => {
            Some(("union", types.unions[id].region_count))
        }
        _ => None,
    }
}

/// A13 Phase 2: `ref {r} T {s}` (or `ref mut`) names the region `s` of the borrows inside the
/// data behind the reference apart from the reference's own region `r`. Returns `r` and `T {s}`.
/// With `s` equal to `r` the type has one region, as in A09.
fn target_form(expression: &TypeExpr) -> Option<(&Ident, &TypeExpr)> {
    let TypeExprKind::Regions(reference, regions) = &expression.kind else {
        return None;
    };
    let [region] = &**regions else {
        return None;
    };
    let TypeExprKind::Reference(target, _) = &reference.kind else {
        return None;
    };
    match &target.kind {
        TypeExprKind::Regions(_, inner) if matches!(&**inner, [name] if name.text != region.text) => {
            Some((region, target))
        }
        _ => None,
    }
}

/// The region names of each region slot of a value of the type: one slot per region of a
/// record or union with several regions applied directly, otherwise one slot. With `targets`, a
/// reference with a named target region has a second slot for the target's borrows (A13).
fn slot_labels(
    expression: &TypeExpr,
    declared: &BTreeSet<String>,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
    site: RegionSite,
    targets: bool,
) -> Result<Vec<BTreeSet<String>>, Diagnostic> {
    if let TypeExprKind::Regions(inner, regions) = &expression.kind
        && regions.len() >= 2
        && aggregate_regions(inner, module, names, types)
            .is_some_and(|(_, count)| regions.len() == count)
    {
        if has_regions(inner) {
            return Err(mixing(expression.span, site));
        }
        return regions
            .iter()
            .map(|region| {
                if declared.contains(&region.text) {
                    Ok(BTreeSet::from([region.text.clone()]))
                } else {
                    Err(undeclared(region))
                }
            })
            .collect();
    }
    if targets && let Some((region, target)) = target_form(expression) {
        return target_labels(region, target, declared, module, names, types, site);
    }
    Ok(vec![labels(
        expression, declared, module, names, types, site,
    )?])
}

/// The slots of `ref {region} T {s}`: the reference's region, then the region of the target's borrows.
#[inline(never)]
fn target_labels(
    region: &Ident,
    target: &TypeExpr,
    declared: &BTreeSet<String>,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
    site: RegionSite,
) -> Result<Vec<BTreeSet<String>>, Diagnostic> {
    if !declared.contains(&region.text) {
        return Err(undeclared(region));
    }
    let inner = labels(target, declared, module, names, types, site)?;
    if resolve_type(target, module, names)?.reaches_exclusive(&types) {
        return Err(failure(
            DiagnosticKind::ExclusiveBorrowBehindRegion,
            target.span,
            "the data behind a reference with its own target region cannot hold exclusive borrows; use one region, as in 'ref mut {r} T'",
        ));
    }
    Ok(vec![BTreeSet::from([region.text.clone()]), inner])
}

/// The region layout of a record or union declaration (A12, A13, A46).
pub(super) struct RecordRegions {
    pub count: usize,
    /// With several regions, the region mask of each slot of each field or case.
    pub fields: Vec<Vec<RegionMask>>,
    /// With several regions, the region of the target's borrows of each field or case written
    /// `ref {r} T {s}`, and 0 for the others.
    pub targets: Vec<RegionMask>,
}

fn member_region_masks(
    ty: &TypeExpr,
    all: RegionMask,
    bit: impl Fn(&str) -> RegionMask,
    target: &mut RegionMask,
) -> Vec<RegionMask> {
    if let TypeExprKind::Regions(_, names) = &ty.kind
        && names.len() >= 2
    {
        return names.iter().map(|name| bit(&name.text)).collect();
    }
    if let Some((region, inner)) = target_form(ty) {
        if let TypeExprKind::Regions(_, names) = &inner.kind {
            *target = names.iter().fold(0, |mask, name| mask | bit(&name.text));
        }
        return vec![bit(&region.text)];
    }
    let mut mask = 0;
    let mut pending = vec![ty];
    while let Some(expression) = pending.pop() {
        if let TypeExprKind::Regions(_, names) = &expression.kind {
            mask = names.iter().fold(mask, |mask, name| mask | bit(&name.text));
        }
        pending.extend(children(expression));
    }
    vec![if mask == 0 { all } else { mask }]
}

/// The region count of a record and, with several regions, the region mask of each slot of
/// each field (A12). Undeclared names count as every region; `validate_modules` reports them.
/// A field written `ref {r} T {s}` holds loans of `r` only; `s` belongs to its target (A13).
pub(super) fn field_regions(record: &RecordDecl) -> Result<RecordRegions, Diagnostic> {
    let count = record.regions.len();
    if count > MAX_RECORD_REGIONS {
        return Err(Diagnostic::of(
            DiagnosticKind::TooManyRecordRegions,
            format!(
                "too many regions in record '{}'; declare at most {MAX_RECORD_REGIONS} and share one region among borrows with the same lifetime",
                record.name.text
            ),
            record.regions[MAX_RECORD_REGIONS].span,
        ));
    }
    if count < 2 {
        return Ok(RecordRegions {
            count,
            fields: Vec::new(),
            targets: Vec::new(),
        });
    }
    let all = ((1u32 << count) - 1) as RegionMask;
    let bit = |name: &str| {
        record
            .regions
            .iter()
            .position(|region| region.text == name)
            .map_or(all, |index| 1 << index)
    };
    let mut targets = vec![0; record.fields.len()];
    let fields = record
        .fields
        .iter()
        .zip(&mut targets)
        .map(|(field, target)| member_region_masks(&field.ty, all, bit, target))
        .collect();
    Ok(RecordRegions {
        count,
        fields,
        targets,
    })
}

/// The region count of a union and, with several regions, the region mask of each slot of
/// each case payload (A46). Payloadless cases have an empty mask list.
pub(super) fn union_regions(union: &UnionDecl) -> Result<RecordRegions, Diagnostic> {
    let count = union.regions.len();
    if count > MAX_RECORD_REGIONS {
        return Err(Diagnostic::of(
            DiagnosticKind::TooManyRecordRegions,
            format!(
                "too many regions in union '{}'; declare at most {MAX_RECORD_REGIONS} and share one region among borrows with the same lifetime",
                union.name.text
            ),
            union.regions[MAX_RECORD_REGIONS].span,
        ));
    }
    if count < 2 {
        return Ok(RecordRegions {
            count,
            fields: Vec::new(),
            targets: Vec::new(),
        });
    }
    let all = ((1u32 << count) - 1) as RegionMask;
    let bit = |name: &str| {
        union
            .regions
            .iter()
            .position(|region| region.text == name)
            .map_or(all, |index| 1 << index)
    };
    let mut targets = vec![0; union.cases.len()];
    let fields = union
        .cases
        .iter()
        .zip(&mut targets)
        .map(|(case, target)| match &case.payload {
            Some(ty) => member_region_masks(ty, all, bit, target),
            None => Vec::new(),
        })
        .collect();
    Ok(RecordRegions {
        count,
        fields,
        targets,
    })
}

fn check_used(regions: &[Ident], used: &BTreeSet<String>) -> Result<(), Diagnostic> {
    if let Some(region) = regions.iter().find(|region| !used.contains(&region.text)) {
        return Err(failure(
            DiagnosticKind::UnusedRegion,
            region.span,
            format!(
                "unused region '{}'; remove it or use it in a borrowed type",
                region.text
            ),
        ));
    }
    Ok(())
}

const EXAMPLE_REGION_NAMES: [&str; MAX_RECORD_REGIONS] = [
    "r", "s", "t", "u", "v", "w", "x", "y", "z", "a", "b", "c", "d", "e", "f", "g",
];

/// A13 / A46: an exclusive borrow field and a field of a record or union with exclusive regions name their regions.
fn exclusive_field_regions(
    field: &Parameter,
    ty: &Type,
    types: TypeContext<'_>,
) -> Result<(), Diagnostic> {
    if matches!(field.ty.kind, TypeExprKind::Regions(..)) {
        return Ok(());
    }
    let name = &field.name.text;
    match ty {
        Type::Reference(_, true) => Err(failure(
            DiagnosticKind::ExclusiveFieldWithoutRegion,
            field.ty.span,
            format!(
                "exclusive borrow field '{name}' needs a named region; declare one after the record name and write 'ref mut {{r}} T'"
            ),
        )),
        Type::Record(id, _) if types.records[*id].exclusive_regions != 0 => {
            let inner = &types.records[*id];
            let record = inner.name.rsplit('.').next().unwrap_or(&inner.name);
            Err(failure(
                DiagnosticKind::ExclusiveFieldRegionsMissing,
                field.ty.span,
                format!(
                    "field '{name}' stores an exclusive borrow inside record '{record}'; apply its regions, for example '{record} {{{}}}'",
                    EXAMPLE_REGION_NAMES[..inner.region_count.max(1)].join(" ")
                ),
            ))
        }
        Type::Union(id, _) if types.unions[*id].exclusive_regions != 0 => {
            let inner = &types.unions[*id];
            let union = inner.name.rsplit('.').next().unwrap_or(&inner.name);
            Err(failure(
                DiagnosticKind::ExclusiveFieldRegionsMissing,
                field.ty.span,
                format!(
                    "field '{name}' stores an exclusive borrow inside union '{union}'; apply its regions, for example '{union} {{{}}}'",
                    EXAMPLE_REGION_NAMES[..inner.region_count.max(1)].join(" ")
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// A46: an exclusive borrow case payload and a payload of a record or union with exclusive regions name their regions.
fn exclusive_case_regions(
    case: &UnionCaseDecl,
    payload: &TypeExpr,
    ty: &Type,
    types: TypeContext<'_>,
) -> Result<(), Diagnostic> {
    if matches!(payload.kind, TypeExprKind::Regions(..)) {
        return Ok(());
    }
    let name = &case.name.text;
    match ty {
        Type::Reference(_, true) => Err(failure(
            DiagnosticKind::ExclusiveFieldWithoutRegion,
            payload.span,
            format!(
                "exclusive borrow payload of case '{name}' needs a named region; declare one after the union name and write 'ref mut {{r}} T'"
            ),
        )),
        Type::Record(id, _) if types.records[*id].exclusive_regions != 0 => {
            let inner = &types.records[*id];
            let record = inner.name.rsplit('.').next().unwrap_or(&inner.name);
            Err(failure(
                DiagnosticKind::ExclusiveFieldRegionsMissing,
                payload.span,
                format!(
                    "case '{name}' stores an exclusive borrow inside record '{record}'; apply its regions, for example '{record} {{{}}}'",
                    EXAMPLE_REGION_NAMES[..inner.region_count.max(1)].join(" ")
                ),
            ))
        }
        Type::Union(id, _) if types.unions[*id].exclusive_regions != 0 => {
            let inner = &types.unions[*id];
            let union = inner.name.rsplit('.').next().unwrap_or(&inner.name);
            Err(failure(
                DiagnosticKind::ExclusiveFieldRegionsMissing,
                payload.span,
                format!(
                    "case '{name}' stores an exclusive borrow inside union '{union}'; apply its regions, for example '{union} {{{}}}'",
                    EXAMPLE_REGION_NAMES[..inner.region_count.max(1)].join(" ")
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// A13: one field position uses each exclusive region. In a record with one region, a field that
/// stores a borrow without naming the region still belongs to it (A09).
fn exclusive_positions(
    record: &RecordDecl,
    checked: &CheckedRecord,
    types: TypeContext<'_>,
) -> Result<(), Diagnostic> {
    if checked.exclusive_regions == 0 {
        return Ok(());
    }
    let mut seen: RegionMask = 0;
    for (field, (_, ty)) in record.fields.iter().zip(&checked.fields) {
        let mut regions = Vec::new();
        let mut pending = vec![&field.ty];
        while let Some(expression) = pending.pop() {
            if let TypeExprKind::Regions(_, names) = &expression.kind {
                regions.extend(names.iter().filter_map(|name| {
                    record
                        .regions
                        .iter()
                        .position(|region| region.text == name.text)
                }));
            }
            pending.extend(children(expression));
        }
        if regions.is_empty() && record.regions.len() == 1 && ty.contains_stored_reference(&types) {
            regions.push(0);
        }
        for region in regions {
            let bit: RegionMask = 1 << region;
            if checked.exclusive_regions & bit == 0 {
                continue;
            }
            if seen & bit != 0 {
                return Err(failure(
                    DiagnosticKind::ExclusiveRegionReused,
                    field.ty.span,
                    format!(
                        "region '{}' belongs to an exclusive borrow, so only one field position may use it; give field '{}' its own region",
                        record.regions[region].text, field.name.text
                    ),
                ));
            }
            seen |= bit;
        }
    }
    Ok(())
}

/// A46: within any single union case, each exclusive region of the union may appear at most once;
/// distinct cases are mutually exclusive alternatives and may share an exclusive region.
fn exclusive_case_positions(union: &UnionDecl, checked: &CheckedUnion) -> Result<(), Diagnostic> {
    if checked.exclusive_regions == 0 {
        return Ok(());
    }
    for case in &union.cases {
        let Some(payload) = &case.payload else {
            continue;
        };
        let mut seen: RegionMask = 0;
        let mut regions = Vec::new();
        let mut pending = vec![payload];
        while let Some(expression) = pending.pop() {
            if let TypeExprKind::Regions(_, names) = &expression.kind {
                regions.extend(names.iter().filter_map(|name| {
                    union
                        .regions
                        .iter()
                        .position(|region| region.text == name.text)
                }));
            }
            pending.extend(children(expression));
        }
        for region in regions {
            let bit: RegionMask = 1 << region;
            if checked.exclusive_regions & bit == 0 {
                continue;
            }
            if seen & bit != 0 {
                return Err(failure(
                    DiagnosticKind::ExclusiveRegionReused,
                    payload.span,
                    format!(
                        "region '{}' belongs to an exclusive borrow, so only one position in case '{}' may use it; declare a separate region",
                        union.regions[region].text, case.name.text
                    ),
                ));
            }
            seen |= bit;
        }
    }
    Ok(())
}

pub(super) fn validate_modules(
    modules: &[ModuleInput<'_>],
    names: &Names,
    types: TypeContext<'_>,
) -> Result<(), Diagnostic> {
    // Records and user unions follow the declaration order of `modules`, as `check_modules_collect` built them.
    let mut checked = types.records.iter();
    let mut checked_unions = types.unions.iter();
    for module in modules {
        for record in &module.program.records {
            let checked = checked.next().expect("one checked record per declaration");
            let declared = record
                .regions
                .iter()
                .map(|region| region.text.clone())
                .collect();
            let mut used = BTreeSet::new();
            for (field, (_, ty)) in record.fields.iter().zip(&checked.fields) {
                exclusive_field_regions(field, ty, types)?;
                if has_quantifier(&field.ty) {
                    return Err(misplaced_quantifier(field.ty.span));
                }
                let found: BTreeSet<_> = slot_labels(
                    &field.ty,
                    &declared,
                    module.name,
                    names,
                    types,
                    RegionSite::Field,
                    true,
                )?
                .into_iter()
                .flatten()
                .collect();
                if record.regions.len() >= 2
                    && found.is_empty()
                    && resolve_type(&field.ty, module.name, names)?
                        .contains_stored_reference(&types)
                {
                    return Err(failure(
                        DiagnosticKind::BorrowFieldWithoutRegion,
                        field.ty.span,
                        format!(
                            "field '{}' stores a borrow without a region; name one of the record's regions in its type, for example 'ref {{r}} T'",
                            field.name.text
                        ),
                    ));
                }
                used.extend(found);
            }
            check_used(&record.regions, &used)?;
            exclusive_positions(record, checked, types)?;
        }
        for alias in &module.program.type_aliases {
            reject_local(&alias.target)?;
        }
        for constant in &module.program.constants {
            reject_local(&constant.ty)?;
        }
        for union in &module.program.unions {
            let checked = checked_unions
                .next()
                .expect("one checked union per declaration");
            let declared = union
                .regions
                .iter()
                .map(|region| region.text.clone())
                .collect();
            let mut used = BTreeSet::new();
            for (case, (_, ty)) in union.cases.iter().zip(&checked.cases) {
                let Some(payload) = &case.payload else {
                    continue;
                };
                let ty = ty.as_ref().expect("case with payload has a type");
                exclusive_case_regions(case, payload, ty, types)?;
                if has_quantifier(payload) {
                    return Err(misplaced_quantifier(payload.span));
                }
                let found: BTreeSet<_> = slot_labels(
                    payload,
                    &declared,
                    module.name,
                    names,
                    types,
                    RegionSite::Case,
                    true,
                )?
                .into_iter()
                .flatten()
                .collect();
                if union.regions.len() >= 2
                    && found.is_empty()
                    && resolve_type(payload, module.name, names)?.contains_stored_reference(&types)
                {
                    return Err(failure(
                        DiagnosticKind::BorrowFieldWithoutRegion,
                        payload.span,
                        format!(
                            "case '{}' stores a borrow without a region; name one of the union's regions in its payload type, for example 'ref {{r}} T'",
                            case.name.text
                        ),
                    ));
                }
                used.extend(found);
            }
            check_used(&union.regions, &used)?;
            exclusive_case_positions(union, checked)?;
        }
        for class in &module.program.classes {
            for method in &class.methods {
                for parameter in &method.parameters {
                    reject_local(parameter)?;
                }
                reject_local(&method.result)?;
            }
        }
    }
    Ok(())
}

/// The region contracts of a named function: its named result's sources and its parameters with
/// region-quantified function types (A12), and the regions of its parameters' slots (A13).
pub(super) struct Contracts {
    pub result: Option<RegionSources>,
    pub callbacks: Vec<CallbackContract>,
    pub slots: Option<RegionSlots>,
}

pub(super) fn contract(
    function: &FunctionDecl,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
) -> Result<Contracts, Diagnostic> {
    contract_parts(
        &function.regions,
        &function.parameters,
        &function.result,
        module,
        names,
        types,
    )
}

pub(super) fn contract_parts(
    regions: &[Ident],
    parameters: &[Parameter],
    result_expr: &TypeExpr,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
) -> Result<Contracts, Diagnostic> {
    let declared: BTreeSet<_> = regions.iter().map(|region| region.text.clone()).collect();
    let mut used = BTreeSet::new();
    let mut inputs = Vec::new();
    let mut callbacks = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        if let TypeExprKind::Quantified(regions, inner) = &parameter.ty.kind {
            if parameter.mutable {
                return Err(failure(
                    DiagnosticKind::MutableRegionQuantifiedParameter,
                    parameter.name.span,
                    "a parameter with a region-quantified function type cannot be mutable",
                ));
            }
            callbacks.push(callback_contract(
                index, regions, inner, &declared, module, names, types,
            )?);
            inputs.push(vec![BTreeSet::new()]);
            continue;
        }
        if has_quantifier(&parameter.ty) {
            return Err(misplaced_quantifier(parameter.ty.span));
        }
        let input = slot_labels(
            &parameter.ty,
            &declared,
            module,
            names,
            types,
            RegionSite::Signature,
            true,
        )?;
        used.extend(input.iter().flatten().cloned());
        inputs.push(input);
    }
    if has_quantifier(result_expr) {
        return Err(misplaced_quantifier(result_expr.span));
    }
    let result = slot_labels(
        result_expr,
        &declared,
        module,
        names,
        types,
        RegionSite::Signature,
        true,
    )?;
    used.extend(result.iter().flatten().cloned());
    check_used(regions, &used)?;
    let slots = (!regions.is_empty())
        .then(|| {
            region_slots(
                regions,
                parameters,
                result_expr,
                module,
                names,
                types,
                &inputs,
            )
        })
        .transpose()?;
    Ok(Contracts {
        result: result_sources(result_expr, module, names, types, &inputs, &result)?,
        callbacks,
        slots,
    })
}

/// The declared region of each slot of each parameter, and which parameters are references with
/// a named target region (A13 Phase 2).
#[inline(never)]
fn region_slots(
    regions: &[Ident],
    function_parameters: &[Parameter],
    result_expr: &TypeExpr,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
    inputs: &[Vec<BTreeSet<String>>],
) -> Result<RegionSlots, Diagnostic> {
    let region = |labels: &BTreeSet<String>| {
        labels
            .first()
            .and_then(|name| regions.iter().position(|region| region.text == *name))
    };
    let parameters: Vec<Vec<Option<usize>>> = inputs
        .iter()
        .map(|slots| slots.iter().map(region).collect())
        .collect();
    let targets: Vec<bool> = function_parameters
        .iter()
        .map(|parameter| target_form(&parameter.ty).is_some())
        .collect();
    let mut slots = RegionSlots {
        parameters,
        targets,
        result_target: target_form(result_expr).is_some(),
        writes: false,
    };
    // A call may store any input with a written target's region in that target.
    for (index, parameter) in function_parameters.iter().enumerate() {
        if matches!(parameter.ty.kind, TypeExprKind::Quantified(..)) {
            continue;
        }
        let ty = resolve_type(&parameter.ty, module, names)?;
        for (_, contents) in slots.written_targets(index, &ty, types) {
            slots.writes |= slots.parameters.iter().enumerate().any(|(input, regions)| {
                regions.iter().enumerate().any(|(slot, region)| {
                    region.is_some_and(|region| contents.contains(&region))
                        && !(input == index && slots.targets[index] && slot == 1)
                })
            });
        }
    }
    Ok(slots)
}

/// Whether every borrow-capable part of `expression` is covered by an explicit `Regions`
/// annotation, allowing composite result types such as `Maybe<(RespView {r} * i64)>` or
/// `Result<RespView {r}, DecodeError>` when every non-annotated leaf is borrow-free and concrete.
fn wholly_annotated(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
) -> Result<bool, Diagnostic> {
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            TypeExprKind::Regions(..) => continue,
            TypeExprKind::Tuple(elements) => pending.extend(elements),
            TypeExprKind::Array(inner)
            | TypeExprKind::List(inner)
            | TypeExprKind::FixedArray(inner, _) => pending.push(inner),
            TypeExprKind::Apply(_, arguments) => {
                let ty = resolve_type(expression, module, names)?;
                let direct = |resolved: &[Type]| {
                    resolved.len() == arguments.len()
                        && arguments
                            .iter()
                            .zip(resolved)
                            .all(|(arg, res)| resolve_type(arg, module, names).as_ref() == Ok(res))
                };
                let shell_clean = match &ty {
                    Type::Vec(inner) | Type::Shared(inner, _) => {
                        arguments.len() == 1
                            && resolve_type(&arguments[0], module, names).as_ref()
                                == Ok(inner.as_ref())
                    }
                    Type::Record(id, resolved) => {
                        let count = types.records[*id].parameters.len();
                        let field_free_phantom = count == arguments.len()
                            && direct(resolved)
                            && types.record_fields(*id, resolved).iter().all(|field| {
                                !field.carries_loans(&types)
                                    && polymorph::variables(field).is_empty()
                            });
                        if field_free_phantom {
                            continue;
                        }
                        count == arguments.len()
                            && direct(resolved)
                            && !Type::Record(*id, vec![Type::Unit; count].into())
                                .carries_loans(&types)
                    }
                    Type::Union(id, resolved) if !types.unions[*id].is_anonymous() => {
                        let count = types.unions[*id].parameters.len();
                        count == arguments.len()
                            && direct(resolved)
                            && !Type::Union(*id, vec![Type::Unit; count].into())
                                .carries_loans(&types)
                    }
                    _ => false,
                };
                if !shell_clean {
                    return Ok(false);
                }
                pending.extend(arguments);
            }
            _ => {
                let ty = resolve_type(expression, module, names)?;
                if ty.carries_loans(&types) || !polymorph::variables(&ty).is_empty() {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The input slots that each slot of a wholly annotated borrowed result may borrow from.
fn result_sources(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
    inputs: &[Vec<BTreeSet<String>>],
    result: &[BTreeSet<String>],
) -> Result<Option<RegionSources>, Diagnostic> {
    if result.iter().all(BTreeSet::is_empty) {
        return Ok(None);
    }
    if !wholly_annotated(expression, module, names, types)? {
        return Err(failure(
            DiagnosticKind::ResultRegionMissing,
            expression.span,
            "annotate the whole borrowed result with one region, for example 'View {r}' or 'ref {r} T'",
        ));
    }
    let mut sources = Vec::new();
    for slot in result {
        let region = slot
            .first()
            .expect("each slot of a wholly annotated result names one region");
        let pairs: BTreeSet<_> = inputs
            .iter()
            .enumerate()
            .flat_map(|(index, input)| {
                input
                    .iter()
                    .enumerate()
                    .filter(|(_, labels)| labels.contains(region))
                    .map(move |(slot, _)| (index, slot))
            })
            .collect();
        if pairs.is_empty() {
            return Err(failure(
                DiagnosticKind::ResultRegionWithoutInput,
                expression.span,
                format!(
                    "result region '{region}' has no matching input; bind all function parameters and name an input region"
                ),
            ));
        }
        sources.push(pairs);
    }
    Ok(Some(sources))
}

/// The contract of the parameter `parameter` with the type `{regions} inner` (A12 Phase 2).
fn callback_contract(
    parameter: usize,
    regions: &[Ident],
    inner: &TypeExpr,
    outer: &BTreeSet<String>,
    module: &str,
    names: &Names,
    types: TypeContext<'_>,
) -> Result<CallbackContract, Diagnostic> {
    let TypeExprKind::Function(parameters, result) = &inner.kind else {
        return Err(failure(
            DiagnosticKind::RegionQuantifierTarget,
            inner.span,
            "a region quantifier applies to a function type, as in '{r} ref {r} T -> ref {r} T'",
        ));
    };
    if let Some(region) = regions.iter().find(|region| outer.contains(&region.text)) {
        return Err(failure(
            DiagnosticKind::RegionAlreadyDeclared,
            region.span,
            format!(
                "region '{}' is already declared by the function; give the quantified region another name",
                region.text
            ),
        ));
    }
    let mut pending = vec![inner];
    while let Some(expression) = pending.pop() {
        if let TypeExprKind::Regions(_, labels) = &expression.kind
            && let Some(region) = labels.iter().find(|region| outer.contains(&region.text))
        {
            return Err(failure(
                DiagnosticKind::RegionBelongsToFunction,
                region.span,
                format!(
                    "region '{}' belongs to the function, not to the quantified function type; quantify a region of its own",
                    region.text
                ),
            ));
        }
        pending.extend(children(expression));
    }
    let declared: BTreeSet<_> = regions.iter().map(|region| region.text.clone()).collect();
    let mut used = BTreeSet::new();
    let mut inputs = Vec::new();
    for input in parameters.iter().chain([result.as_ref()]) {
        if has_quantifier(input) {
            return Err(misplaced_quantifier(input.span));
        }
    }
    for input in parameters {
        let labels = slot_labels(
            input,
            &declared,
            module,
            names,
            types,
            RegionSite::Signature,
            false,
        )?;
        used.extend(labels.iter().flatten().cloned());
        inputs.push(labels);
    }
    let output = slot_labels(
        result,
        &declared,
        module,
        names,
        types,
        RegionSite::Signature,
        false,
    )?;
    used.extend(output.iter().flatten().cloned());
    check_used(regions, &used)?;
    let sources = match result_sources(result, module, names, types, &inputs, &output)? {
        Some(sources) => sources,
        None if resolve_type(result, module, names)?.carries_loans(&types) => {
            return Err(failure(
                DiagnosticKind::ResultRegionMissing,
                result.span,
                "annotate the whole borrowed result with one region, for example 'View {r}' or 'ref {r} T'",
            ));
        }
        None => Vec::new(),
    };
    Ok(CallbackContract {
        parameter,
        arity: parameters.len(),
        sources,
    })
}

/// The name of `function` as the program writes it: an instance of a generic function is
/// `leak.$mono.2`, and the function that an instance of a polymorphic builtin becomes is
/// `Vec.push_mut.3`; both show the declared name.
fn written_name(function: &CheckedFunction) -> &str {
    let name = function
        .name
        .split(".$mono.")
        .next()
        .unwrap_or(&function.name);
    match name.rsplit_once('.') {
        Some((declared, number))
            if function.module == "$builtin"
                && !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            declared
        }
        _ => name,
    }
}

/// A function whose parameters have region-quantified types runs only in direct calls with
/// every parameter, so each callback argument is checked against its contract. So does a
/// function that may store an input through an exclusive reference (A13 Phase 2): its callers
/// keep the stored loans, which a function value would lose.
pub(super) fn validate_contract_calls(module: &CheckedModule) -> Result<(), Diagnostic> {
    let writes = |id: usize| {
        module.functions[id]
            .region_slots
            .as_ref()
            .is_some_and(|slots| slots.writes)
    };
    let contracted = |id: usize| !module.functions[id].callback_contracts.is_empty() || writes(id);
    if !(0..module.functions.len()).any(contracted) {
        return Ok(());
    }
    let target = |expression: &TypedExpr| match expression.kind {
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::GenericFunction(id, _)
            if contracted(id) =>
        {
            Some(id)
        }
        _ => None,
    };
    let direct_only = |id: usize, span: Span| {
        let name = written_name(&module.functions[id]);
        failure(
            DiagnosticKind::RegionCallbackStoresExclusiveInput,
            span,
            if module.functions[id].callback_contracts.is_empty() {
                format!(
                    "'{name}' may store an input through an exclusive reference, so call it directly with all of its arguments"
                )
            } else {
                format!(
                    "'{name}' takes a function with a region-quantified type, so call it directly with all of its arguments"
                )
            },
        )
    };
    for function in &module.functions {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && let Some(id) = target(callee)
            {
                if arguments.len() < module.functions[id].parameters.len() {
                    return Err(direct_only(id, expression.span));
                }
                pending.extend(arguments);
                continue;
            }
            if let Some(id) = target(expression) {
                return Err(direct_only(id, expression.span));
            }
            pending.extend(expression.children());
        }
    }
    Ok(())
}
