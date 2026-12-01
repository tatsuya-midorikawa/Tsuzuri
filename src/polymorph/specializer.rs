use super::*;

pub(in crate::check) struct SavedSpecializer {
    pub(in crate::check) templates: Vec<CheckedFunction>,
    pub(in crate::check) keys: BTreeMap<(usize, Vec<Type>), usize>,
    pub(in crate::check) requests: Vec<(usize, Vec<Type>)>,
    pub(in crate::check) intrinsics: BTreeMap<(usize, usize, Type), usize>,
    pub(in crate::check) arithmetic_adapters: BTreeMap<(usize, usize, Type), usize>,
    pub(in crate::check) to_strings: BTreeMap<Type, usize>,
    pub(in crate::check) quoted_displays: BTreeMap<Type, usize>,
    pub(in crate::check) vtables: Vtables,
    pub(in crate::check) upcasts: BTreeSet<(DynType, DynType)>,
    pub(in crate::check) base_count: usize,
    pub(in crate::check) requires_rec: Vec<bool>,
    pub(in crate::check) call_graph: Vec<Vec<usize>>,
}

pub(in crate::check) fn specialize_saving(
    mut module: CheckedModule,
    classes: &Classes,
    names: &Names,
    copy_constraints: Vec<BTreeSet<String>>,
    recursive_functions: &BTreeSet<usize>,
    save: Option<&mut Option<SavedSpecializer>>,
    before_specialization: impl FnOnce(&CheckedModule) -> bool,
) -> Result<CheckedModule, Diagnostic> {
    for (id, (function, copy_variables)) in module
        .functions
        .iter_mut()
        .zip(copy_constraints)
        .enumerate()
    {
        for name in copy_variables {
            function.constraints.push(Constraint {
                class: classes.names["Copy"],
                ty: Type::Variable(name),
                span: function.body.span,
            });
        }
        let mut seen = BTreeSet::new();
        let mut constraints = Vec::new();
        for constraint in std::mem::take(&mut function.constraints) {
            let normalized = classes
                .normalize(
                    &constraint,
                    &TypeContext {
                        records: &module.records,
                        unions: &module.unions,
                    },
                )
                .map_err(|error| classes.derived_error(id, error))?;
            for constraint in normalized {
                if !seen.insert((constraint.class, constraint.ty.clone())) {
                    continue;
                }
                if constraints.len() == MAX_CONSTRAINTS {
                    return Err(Diagnostic::of(
                        DiagnosticKind::PolymorphicConstraintLimit,
                        "too many distinct polymorphic constraints in one function",
                        constraint.span,
                    ));
                }
                constraints.push(constraint);
            }
        }
        function.constraints = constraints;
    }
    let mut dependencies = Vec::new();
    for function in &mut module.functions {
        let mut calls = Vec::new();
        walk(&mut function.body, &mut |expression| {
            match &expression.kind {
                TypedExprKind::GenericFunction(id, types) => {
                    calls.push((*id, types.clone(), expression.span))
                }
                TypedExprKind::Function(FunctionRef::User(id)) => {
                    calls.push((*id, Vec::new(), expression.span))
                }
                _ => {}
            }
            Ok(())
        })?;
        dependencies.push(calls);
    }
    // The first call of each function to itself at types that wrap its type parameters.
    let wrapping_calls: BTreeMap<usize, Span> = dependencies
        .iter()
        .enumerate()
        .filter_map(|(id, calls)| {
            let parameters = &module.functions[id].type_parameters;
            calls
                .iter()
                .find(|(callee, types, _)| {
                    *callee == id
                        && !parameters.is_empty()
                        && wraps_own_parameters(parameters, types)
                })
                .map(|(_, _, span)| (id, *span))
        })
        .collect();
    // Constraints travel through recursive call graphs to a fixed point, independent of declaration order.
    loop {
        let mut changed = false;
        for (id, calls) in dependencies.iter().enumerate() {
            let mut inherited = Vec::new();
            for (callee, types, span) in calls {
                let callee = &module.functions[*callee];
                let substitutions = callee
                    .type_parameters
                    .iter()
                    .cloned()
                    .zip(types.clone())
                    .collect();
                for constraint in &callee.constraints {
                    inherited.push(Constraint {
                        class: constraint.class,
                        ty: substitute(&constraint.ty, &substitutions),
                        span: *span,
                    });
                }
            }
            let function = &mut module.functions[id];
            for constraint in inherited {
                // A derived method reaches its components through std helpers such as
                // `Json.encode_field`; a component without an instance is E1025 (D08).
                let normalized = classes
                    .normalize(
                        &constraint,
                        &TypeContext {
                            records: &module.records,
                            unions: &module.unions,
                        },
                    )
                    .map_err(|error| classes.derived_error(id, error))?;
                for constraint in normalized {
                    if !function.constraints.iter().any(|existing| {
                        existing.class == constraint.class && existing.ty == constraint.ty
                    }) {
                        if function.constraints.len() >= MAX_CONSTRAINTS {
                            return Err(Diagnostic::of(
                                DiagnosticKind::PolymorphicConstraintLimit,
                                "constraint expansion exceeds the compiler limit; polymorphic recursion must not grow types",
                                constraint.span,
                            ));
                        }
                        function.constraints.push(constraint);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for function in &module.functions {
        for constraint in &function.constraints {
            classes.validate(
                constraint,
                &TypeContext {
                    records: &module.records,
                    unions: &module.unions,
                },
            )?;
        }
    }
    for (class_id, class) in classes.declarations.iter().enumerate() {
        for method in &class.methods {
            if let Some(function) = method.default {
                let context = [Constraint {
                    class: class_id,
                    ty: Type::Variable(class.variable.clone()),
                    span: module.functions[function].span,
                }];
                for required in &module.functions[function].constraints {
                    if !classes.entails(&context, required, &module.types())? {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UndeclaredDefaultConstraint,
                            "default method requires an undeclared constraint; add it as a superclass",
                            required.span,
                        ));
                    }
                }
            }
        }
    }
    for instance in &classes.instances {
        for (function, arguments) in &instance.methods {
            let function = &module.functions[*function];
            let substitutions = function
                .type_parameters
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect();
            for required in &function.constraints {
                let required = Constraint {
                    class: required.class,
                    ty: substitute(&required.ty, &substitutions),
                    span: instance.span,
                };
                for required in classes.normalize(&required, &module.types())? {
                    if !classes.entails(&instance.constraints, &required, &module.types())? {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UndeclaredInstanceConstraint,
                            "instance method requires an undeclared constraint; add it to the instance context",
                            instance.span,
                        ));
                    }
                }
            }
        }
    }
    for op_instance in &classes.operator_instances {
        let OperatorTarget::Extension { function } = op_instance.target else {
            continue;
        };
        let func = &module.functions[function];
        for required in &func.constraints {
            let required = Constraint {
                class: required.class,
                ty: required.ty.clone(),
                span: op_instance.span,
            };
            for required in classes.normalize(&required, &module.types())? {
                if !classes.entails(&op_instance.constraints, &required, &module.types())? {
                    return Err(Diagnostic::of(
                        DiagnosticKind::UndeclaredInstanceConstraint,
                        "instance method requires an undeclared constraint; add it to the instance context",
                        op_instance.span,
                    ));
                }
            }
        }
    }
    if let Some(entry) = module.entry {
        if !module.functions[entry].type_parameters.is_empty() {
            return Err(Diagnostic::of(
                DiagnosticKind::PolymorphicEntryPoint,
                "the application entry point cannot be polymorphic",
                module.functions[entry].span,
            ));
        }
    }
    let validate_concrete_purity = before_specialization(&module);
    let templates = std::mem::take(&mut module.functions);
    let generic_declarations = templates
        .iter()
        .filter(|function| {
            !function.type_parameters.is_empty()
                && function.origin.module == ModuleOrigin::User
                && function.origin.provenance == Provenance::User
                && !function.module.starts_with('$')
        })
        .map(|function| GenericDeclaration {
            qualified_name: function.qualified_name(),
            span: function.span,
            origin: function.origin,
        })
        .collect();
    let mut concrete_api_calls = Vec::new();
    if validate_concrete_purity {
        for function in &templates {
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                let target = match &expression.kind {
                    TypedExprKind::GenericFunction(id, arguments) => Some((*id, arguments.clone())),
                    _ => classes
                        .call_method(expression)
                        .and_then(|(class, method, ty)| {
                            classes.resolved_method(class, method, ty, &module.types())
                        }),
                };
                if let Some((id, arguments)) = target
                    && arguments.len() == templates[id].type_parameters.len()
                    && arguments
                        .iter()
                        .all(|ty| require_concrete(ty, expression.span).is_ok())
                {
                    concrete_api_calls.push((id, arguments, expression.span));
                }
                pending.extend(expression.children());
            }
        }
        for (span, _, _, id, arguments) in classes.instance_functions() {
            if arguments.len() == templates[id].type_parameters.len()
                && arguments
                    .iter()
                    .all(|ty| require_concrete(ty, span).is_ok())
            {
                concrete_api_calls.push((id, arguments.to_vec(), span));
            }
        }
    }
    let original_count = templates.len();
    let base_count = templates
        .iter()
        .filter(|function| {
            function.type_parameters.is_empty() && function.origin.module == ModuleOrigin::User
        })
        .count();
    let roots: Vec<_> = templates
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.type_parameters.is_empty() && function.origin.module == ModuleOrigin::User
        })
        .map(|(id, function)| (id, function.span, function.origin.bench.is_some()))
        .collect();
    let mut specializer = Specializer {
        templates,
        classes,
        names,
        types: module.types(),
        keys: BTreeMap::new(),
        requests: Vec::with_capacity(base_count),
        functions: Vec::with_capacity(base_count),
        intrinsics: BTreeMap::new(),
        arithmetic_adapters: BTreeMap::new(),
        to_strings: BTreeMap::new(),
        quoted_displays: BTreeMap::new(),
        vtables: BTreeMap::new(),
        upcasts: BTreeSet::new(),
        current: FunctionOrigin::source(ModuleOrigin::User),
        base_count,
        limits: specialization_limits(),
        lineage: Vec::new(),
        instantiating: None,
    };
    // Benches start only after everything else is specialized, so that they never renumber the
    // instances that normal and test builds emit (G18).
    let mut deferred = Vec::new();
    for (id, span, bench) in roots {
        if bench {
            deferred.push(id);
        } else {
            specializer.request(id, Vec::new(), span)?;
        }
    }
    // Effective API inspection must prove concrete calls even inside otherwise unused templates.
    for (id, arguments, span) in concrete_api_calls {
        specializer.request(id, arguments, span)?;
    }
    let entry = module.entry.map(|id| specializer.keys[&(id, Vec::new())]);
    let tests = module
        .tests
        .iter()
        .cloned()
        .map(|mut test| {
            test.function = specializer.keys[&(test.function, Vec::new())];
            test
        })
        .collect();
    let mut next = 0;
    let mut user_drops = BTreeMap::new();
    // Drop types first found after the benches start are held only by bench code.
    let mut bench_drops = BTreeSet::new();
    let mut benches_started = false;
    let drops = classes.drop_heads().next().is_some();
    let mut scanned = 0;
    let mut seen = BTreeSet::new();
    loop {
        while next < specializer.requests.len() {
            let (id, types) = specializer.requests[next].clone();
            // Every specialization of such a function would request a larger one.
            if let Some(span) = wrapping_calls.get(&id) {
                return Err(growth_error(
                    &specializer.templates[id].qualified_name(),
                    *span,
                ));
            }
            specializer.instantiating = Some(next);
            let function = specializer.instantiate(id, &types, next)?;
            specializer.instantiating = None;
            specializer.functions.push(function);
            next += 1;
        }
        let mut found = BTreeSet::new();
        if drops {
            // Drop glue calls the user drop of every Drop type that a specialized function holds;
            // the drops can hold more Drop types, so this runs to a fixed point (B07 D6).
            let types = specializer.types;
            for function in &mut specializer.functions[scanned..] {
                for parameter in &function.parameters {
                    drop_components(&parameter.ty, &types, &mut seen, &mut found);
                }
                drop_components(&function.signature.as_type(), &types, &mut seen, &mut found);
                expression_types(&mut function.body, &mut |ty, _| {
                    drop_components(ty, &types, &mut seen, &mut found);
                    Ok(())
                })?;
            }
            scanned = specializer.functions.len();
        }
        if !found.is_empty() {
            let types = specializer.types;
            let class = classes.names["Drop"];
            for ty in found {
                let (function, arguments) = classes
                    .resolved_method(class, 0, &ty, &types)
                    .expect("a Drop instance covers every instantiation of its type");
                let span = specializer.templates[function].span;
                let drop = specializer.request(function, arguments, span)?;
                if benches_started {
                    bench_drops.insert(drop);
                }
                user_drops.insert(ty, drop);
            }
        } else if !deferred.is_empty() {
            benches_started = true;
            for id in std::mem::take(&mut deferred) {
                specializer.request(id, Vec::new(), specializer.templates[id].span)?;
            }
        } else {
            break;
        }
    }
    let benches = module
        .benches
        .iter()
        .cloned()
        .map(|mut bench| {
            bench.function = specializer.keys[&(bench.function, Vec::new())];
            bench
        })
        .collect();
    let requires_rec: Vec<_> = specializer
        .requests
        .iter()
        .map(|(template, _)| *template < original_count && !recursive_functions.contains(template))
        .collect();
    let call_graph = recursion::check_specialized(&specializer.functions, &requires_rec)?;
    if let Some(slot) = save {
        *slot = Some(SavedSpecializer {
            templates: specializer.templates,
            keys: specializer.keys.clone(),
            requests: specializer.requests,
            intrinsics: specializer.intrinsics,
            arithmetic_adapters: specializer.arithmetic_adapters,
            to_strings: specializer.to_strings,
            quoted_displays: specializer.quoted_displays,
            vtables: specializer.vtables.clone(),
            upcasts: specializer.upcasts.clone(),
            base_count: specializer.base_count,
            requires_rec,
            call_graph,
        });
    }
    let (vtables, dyn_layouts) = dyn_layouts(classes, specializer.vtables, &specializer.upcasts);
    let functions = specializer.functions;
    let keys = specializer.keys;
    let mut objc = module.objc;
    for class in objc.classes.values_mut().filter(|class| class.export) {
        for member in &mut class.members {
            if let Some(imp_id) = member.implementation {
                member.implementation = keys.get(&(imp_id, Vec::new())).copied();
            }
        }
    }
    Ok(CheckedModule {
        records: module.records,
        unions: module.unions,
        functions,
        entry,
        tests,
        benches,
        warnings: module.warnings,
        user_drops,
        bench_drops,
        vtables,
        dyn_layouts,
        uses_dyn: module.uses_dyn,
        thread_bound: module.thread_bound,
        main_bound: module.main_bound,
        gpu: module.gpu,
        statics: module.statics,
        effects: None,
        noncanonical: module.noncanonical,
        unchecked_unwraps: module.unchecked_unwraps,
        generic_declarations,
        extern_abis: module.extern_abis,
        link_libraries: module.link_libraries,
        link_frameworks: module.link_frameworks,
        weak_symbols: module.weak_symbols,
        compound_assigns: module.compound_assigns,
        objc,
        com: module.com,
    })
}

/// Re-instantiates changed monomorphic functions (`decl_id` -> fresh `CheckedFunction` template)
/// in place using `saved`, returning `(spec_id, specialized_fn)` pairs when no new specialization,
/// helper wrapper, vtable, upcast, or user-drop type is introduced and the ordered list of generic
/// callees of each updated function matches `expected_generic_callees`.
#[allow(clippy::too_many_arguments)]
pub(in crate::check) fn reinstantiate_monomorphic(
    saved: &mut SavedSpecializer,
    classes: &Classes,
    names: &Names,
    records: &[CheckedRecord],
    unions: &[CheckedUnion],
    known_user_drops: &BTreeMap<Type, usize>,
    updates: &[(usize, CheckedFunction, Vec<usize>)],
) -> Option<Vec<(usize, CheckedFunction)>> {
    let types = TypeContext { records, unions };
    for &(decl_id, ref new_tpl, _) in updates {
        if !new_tpl.type_parameters.is_empty() || decl_id >= saved.templates.len() {
            return None;
        }
        if !saved.keys.contains_key(&(decl_id, Vec::new())) {
            return None;
        }
    }
    for (decl_id, new_tpl, _) in updates {
        saved.templates[*decl_id] = new_tpl.clone();
    }
    let req_len = saved.requests.len();
    let tpl_len = saved.templates.len();
    let vtables_len = saved.vtables.len();
    let upcasts_len = saved.upcasts.len();
    let mut specializer = Specializer {
        templates: std::mem::take(&mut saved.templates),
        classes,
        names,
        types,
        keys: std::mem::take(&mut saved.keys),
        requests: std::mem::take(&mut saved.requests),
        functions: Vec::new(),
        intrinsics: std::mem::take(&mut saved.intrinsics),
        arithmetic_adapters: std::mem::take(&mut saved.arithmetic_adapters),
        to_strings: std::mem::take(&mut saved.to_strings),
        quoted_displays: std::mem::take(&mut saved.quoted_displays),
        vtables: std::mem::take(&mut saved.vtables),
        upcasts: std::mem::take(&mut saved.upcasts),
        current: FunctionOrigin::source(ModuleOrigin::User),
        base_count: saved.base_count,
        limits: specialization_limits(),
        lineage: Vec::new(),
        instantiating: None,
    };
    let drops = classes.drop_heads().next().is_some();
    let mut out = Vec::with_capacity(updates.len());
    let mut ok = true;
    for (decl_id, _, expected_generic_callees) in updates {
        let Some(&spec_id) = specializer.keys.get(&(*decl_id, Vec::new())) else {
            ok = false;
            break;
        };
        specializer.instantiating = Some(spec_id);
        let Ok(mut specialized) = specializer.instantiate(*decl_id, &[], spec_id) else {
            ok = false;
            break;
        };
        specializer.instantiating = None;
        if specializer.requests.len() != req_len
            || specializer.templates.len() != tpl_len
            || specializer.vtables.len() != vtables_len
            || specializer.upcasts.len() != upcasts_len
        {
            ok = false;
            break;
        }
        if generic_callees_in_order(&specialized.body, specializer.base_count, req_len)
            != *expected_generic_callees
        {
            ok = false;
            break;
        }
        if drops {
            let mut seen = BTreeSet::new();
            let mut found = BTreeSet::new();
            for p in &specialized.parameters {
                drop_components(&p.ty, &types, &mut seen, &mut found);
            }
            drop_components(
                &specialized.signature.as_type(),
                &types,
                &mut seen,
                &mut found,
            );
            if expression_types(&mut specialized.body, &mut |ty, _| {
                drop_components(ty, &types, &mut seen, &mut found);
                Ok(())
            })
            .is_err()
                || found.iter().any(|ty| !known_user_drops.contains_key(ty))
            {
                ok = false;
                break;
            }
        }
        out.push((spec_id, specialized));
    }
    saved.templates = specializer.templates;
    saved.keys = specializer.keys;
    saved.requests = specializer.requests;
    saved.intrinsics = specializer.intrinsics;
    saved.arithmetic_adapters = specializer.arithmetic_adapters;
    saved.to_strings = specializer.to_strings;
    saved.quoted_displays = specializer.quoted_displays;
    saved.vtables = specializer.vtables;
    saved.upcasts = specializer.upcasts;
    ok.then_some(out)
}

pub(in crate::check) fn generic_callees_in_order(
    body: &TypedExpr,
    base_count: usize,
    spec_count: usize,
) -> Vec<usize> {
    let mut out = Vec::new();
    pub(in crate::check) fn visit(
        expr: &TypedExpr,
        base_count: usize,
        spec_count: usize,
        out: &mut Vec<usize>,
    ) {
        let _ = expr.try_for_each_child(&mut |child| {
            visit(child, base_count, spec_count, out);
            Ok(())
        });
        if let TypedExprKind::Function(FunctionRef::User(id)) = expr.kind
            && id >= base_count
            && id < spec_count
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    visit(body, base_count, spec_count, &mut out);
    out
}

/// The layout of each vtable key, and the vtables that upcasts reach (A14 Phase 2). A vtable of
/// an upcast's target reuses the slot functions that the source's vtable of the same stored type
/// has for the target's slots, so it needs no new specialization; it is added for every stored
/// type of the source, transitively.
pub(in crate::check) fn dyn_layouts(
    classes: &Classes,
    mut vtables: Vtables,
    upcasts: &BTreeSet<(DynType, DynType)>,
) -> (Vtables, BTreeMap<DynType, DynLayout>) {
    let mut layouts: BTreeMap<DynType, DynLayout> = BTreeMap::new();
    for (key, _) in vtables.keys() {
        layouts.entry(key.clone()).or_default();
    }
    for (source, target) in upcasts {
        layouts
            .entry(source.clone())
            .or_default()
            .upcasts
            .push(target.clone());
        layouts.entry(target.clone()).or_default();
    }
    let mut slots = BTreeMap::new();
    for (key, layout) in &mut layouts {
        let list = classes.dyn_slots(key).unwrap_or_default();
        layout.slots = list.len();
        slots.insert(key.clone(), list);
    }
    loop {
        let mut added = Vec::new();
        for ((key, ty), functions) in &vtables {
            for target in &layouts[key].upcasts {
                if vtables.contains_key(&(target.clone(), ty.clone())) {
                    continue;
                }
                let source = &slots[key];
                let reused = slots[target]
                    .iter()
                    .map(|slot| {
                        let index = source
                            .iter()
                            .position(|candidate| candidate == slot)
                            .expect("an upcast target's slots are the source's");
                        functions[index]
                    })
                    .collect();
                added.push(((target.clone(), ty.clone()), reused));
            }
        }
        if added.is_empty() {
            return (vtables, layouts);
        }
        vtables.extend(added);
    }
}

/// Adds the Drop types that a value of `ty` owns, itself included; borrows and function
/// environments own nothing that their type shows.
pub(in crate::check) fn drop_components(
    ty: &Type,
    types: &TypeContext<'_>,
    seen: &mut BTreeSet<Type>,
    found: &mut BTreeSet<Type>,
) {
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty.clone()) {
            continue;
        }
        if ty.has_user_drop(types) {
            found.insert(ty.clone());
        }
        match &ty {
            Type::Record(id, arguments) => pending.extend(types.record_fields(*id, arguments)),
            Type::Union(id, arguments) => {
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten())
            }
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Array(element)
            | Type::List(element)
            | Type::Vec(element)
            | Type::Once(element) => pending.push((**element).clone()),
            // The last strong pointer drops the shared value (C10).
            Type::Shared(element, kind) if !kind.weak() => pending.push((**element).clone()),
            _ => {}
        }
    }
}

pub(in crate::check) struct Specializer<'a> {
    pub(in crate::check) templates: Vec<CheckedFunction>,
    pub(in crate::check) classes: &'a Classes,
    pub(in crate::check) names: &'a Names,
    pub(in crate::check) types: TypeContext<'a>,
    pub(in crate::check) keys: BTreeMap<(usize, Vec<Type>), usize>,
    pub(in crate::check) requests: Vec<(usize, Vec<Type>)>,
    pub(in crate::check) functions: Vec<CheckedFunction>,
    pub(in crate::check) intrinsics: BTreeMap<(usize, usize, Type), usize>,
    pub(in crate::check) arithmetic_adapters: BTreeMap<(usize, usize, Type), usize>,
    pub(in crate::check) to_strings: BTreeMap<Type, usize>,
    /// A26: the function that shows each anonymous union inside a collection, with quoted members.
    pub(in crate::check) quoted_displays: BTreeMap<Type, usize>,
    /// A14: the slot functions of each vtable, by vtable key and stored type.
    pub(in crate::check) vtables: Vtables,
    /// A14 Phase 2: the upcasts between distinct vtable keys, as (source, target).
    pub(in crate::check) upcasts: BTreeSet<(DynType, DynType)>,
    /// The origin that helpers generated for the function being instantiated inherit.
    pub(in crate::check) current: FunctionOrigin,
    pub(in crate::check) base_count: usize,
    pub(in crate::check) limits: SpecializationLimits,
    /// For each request: the request whose instantiation made it, and the size of its types.
    pub(in crate::check) lineage: Vec<(Option<usize>, usize)>,
    /// The request being instantiated.
    pub(in crate::check) instantiating: Option<usize>,
}

impl Specializer<'_> {
    pub(in crate::check) fn request(
        &mut self,
        id: usize,
        types: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        for ty in &types {
            require_concrete(ty, span)?;
        }
        let key = (id, types);
        if let Some(id) = self.keys.get(&key) {
            return Ok(*id);
        }
        let size = key
            .1
            .iter()
            .map(|ty| type_size(ty).unwrap_or(usize::MAX))
            .fold(0, usize::saturating_add);
        // How often the instantiations that lead here hold this function at smaller types.
        let mut growth = 0;
        let mut ancestor = self.instantiating;
        for _ in 0..MAX_LINEAGE_WALK {
            let Some(index) = ancestor else {
                break;
            };
            let (parent, ancestor_size) = self.lineage[index];
            growth += usize::from(self.requests[index].0 == id && ancestor_size < size);
            ancestor = parent;
        }
        if growth > self.limits.depth {
            return Err(growth_error(&self.templates[id].qualified_name(), span));
        }
        if self.requests.len() >= self.base_count + self.limits.total {
            let advice = if growth > 0 {
                format!(
                    "'{}' keeps being specialized at larger types through its own calls, so make the recursive call use the same types",
                    self.templates[id].qualified_name()
                )
            } else {
                "call them at fewer distinct types, or use 'dyn' for values of many types"
                    .to_owned()
            };
            return Err(Diagnostic::of(
                DiagnosticKind::SpecializationLimit,
                format!(
                    "more than {} specializations of generic functions; {advice}",
                    self.limits.total
                ),
                span,
            ));
        }
        let next = self.requests.len();
        self.requests.push(key.clone());
        self.keys.insert(key, next);
        self.lineage.push((self.instantiating, size));
        Ok(next)
    }

    pub(in crate::check) fn instantiate(
        &mut self,
        id: usize,
        types: &[Type],
        instance: usize,
    ) -> Result<CheckedFunction, Diagnostic> {
        let template = &mut self.templates[id];
        let mut function = if template.type_parameters.is_empty() {
            let body = std::mem::replace(&mut template.body, TypedExpr::error(template.span));
            CheckedFunction {
                body,
                ..template.clone()
            }
        } else {
            template.clone()
        };
        let substitutions: BTreeMap<_, _> = function
            .type_parameters
            .iter()
            .cloned()
            .zip(types.iter().cloned())
            .collect();
        if !types.is_empty() {
            function.name = format!("{}.$mono.{instance}", function.name);
            // The instances of a generic `@cpu` function keep its CPU levels (F08 Phase 3).
            let cpu = function.origin.cpu;
            let pure = function.origin.pure;
            // A20: an instance is checked against the attributes of its declaration.
            let asserts = function.origin.asserts;
            let index_method = function.origin.index_method;
            function.origin = function.origin.generated(instance);
            function.origin.cpu = cpu;
            function.origin.pure = pure;
            function.origin.asserts = asserts;
            function.origin.index_method = index_method;
        }
        for constraint in &function.constraints {
            self.classes.validate(
                &Constraint {
                    class: constraint.class,
                    ty: substitute(&constraint.ty, &substitutions),
                    span: constraint.span,
                },
                &self.types,
            )?;
        }
        for member in &function.members {
            let member = member.substituted(&substitutions, member.span);
            self.member_target(&member)?;
        }
        if !substitutions.is_empty() {
            for parameter in &mut function.parameters {
                parameter.ty = substitute(&parameter.ty, &substitutions);
            }
            function.signature.parameters = function
                .signature
                .parameters
                .iter()
                .map(|ty| substitute(ty, &substitutions))
                .collect();
            function.signature.result = substitute(&function.signature.result, &substitutions);
        }
        validate_size(&function.signature.as_type(), &self.types, function.span)?;
        expression_types(&mut function.body, &mut |ty, span| {
            if !substitutions.is_empty() {
                *ty = substitute(ty, &substitutions);
            }
            require_concrete(ty, span)?;
            validate_size(ty, &self.types, span)?;
            Ok(())
        })?;
        walk(&mut function.body, &mut |expression| {
            if let TypedExprKind::TypeFunction {
                receiver,
                name,
                module,
            } = &expression.kind
            {
                let member = MemberConstraint {
                    receiver: receiver.clone(),
                    name: name.clone(),
                    module: module.clone(),
                    signature: Some(expression.ty.clone()),
                    declared: false,
                    span: expression.span,
                };
                let (id, types) = self.member_target(&member)?;
                expression.kind = TypedExprKind::GenericFunction(id, types);
            }
            Ok(())
        })?;
        for (class, ty, span) in captures(&mut function.body, self.classes, &self.types, |id| {
            self.templates[id].parameters.len()
        })? {
            self.classes.validate(
                &Constraint {
                    class: self.classes.names[class],
                    ty,
                    span,
                },
                &self.types,
            )?;
        }
        self.current = function.origin.generated(instance);
        self.lower_tree(&mut function.body)?;
        function.type_parameters.clear();
        function.constraints.clear();
        function.members.clear();
        Ok(function)
    }

    pub(in crate::check) fn member_target(
        &self,
        member: &MemberConstraint,
    ) -> Result<(usize, Vec<Type>), Diagnostic> {
        let id = self.names.member_function(
            &member.module,
            &member.receiver,
            &member.name,
            &self.types,
            member.span,
        )?;
        let Some(expected) = &member.signature else {
            return Ok((id, Vec::new()));
        };
        let target = &self.templates[id];
        let mut inference = Inference::default();
        let types: Vec<_> = target
            .type_parameters
            .iter()
            .map(|_| inference.fresh())
            .collect();
        let substitutions = target
            .type_parameters
            .iter()
            .cloned()
            .zip(types.clone())
            .collect();
        let mut actual = substitute(
            &Type::function_with_conventions(
                target.signature.parameters.clone(),
                target.signature.result.clone(),
                Vec::new(),
                target.origin.pure,
            ),
            &substitutions,
        );
        if actual.function_purity() == Some(true) && expected.function_purity() == Some(false) {
            actual.set_function_purity(false);
        }
        inference.unify(&actual, expected, &self.types, member.span)?;
        let types: Vec<_> = types.iter().map(|ty| inference.resolve(ty)).collect();
        for ty in &types {
            require_concrete(ty, member.span)?;
        }
        Ok((id, types))
    }

    pub(in crate::check) fn lower_tree(
        &mut self,
        expression: &mut TypedExpr,
    ) -> Result<(), Diagnostic> {
        // NC03 (D1-A): a direct full-argument call such as `Add.add a b` on a non-intrinsic type
        // borrows its operands directly via `operator_call`, matching `a + b` without a value
        // adapter wrapper or moving `a` and `b`.
        if let TypedExprKind::Call(callee, arguments) = &mut expression.kind
            && let TypedExprKind::Method(class, method, ty) = &callee.kind
            && borrowed_arithmetic_class(&self.classes.declarations[*class].name)
            && !self.classes.intrinsic(*class, ty, &self.types)
            && arguments.len()
                == self.classes.declarations[*class].methods[*method]
                    .signature(expression.span)?
                    .parameters
                    .len()
        {
            let class = *class;
            let method = *method;
            let ty = ty.clone();
            for argument in arguments.iter_mut() {
                self.lower_tree(argument)?;
            }
            let args = std::mem::take(arguments);
            expression.kind = self.operator_call(class, method, &ty, args, expression.span)?;
            return Ok(());
        }
        expression.try_for_each_child_mut(&mut |child| self.lower_tree(child))?;
        self.lower(expression)
    }

    pub(in crate::check) fn lower(&mut self, expression: &mut TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind::*;
        let replacement = match &expression.kind {
            Function(FunctionRef::User(id)) => Some(Function(FunctionRef::User(self.request(
                *id,
                Vec::new(),
                expression.span,
            )?))),
            GenericFunction(id, types) => Some(Function(FunctionRef::User(self.request(
                *id,
                types.clone(),
                expression.span,
            )?))),
            Method(class, method, ty) => {
                // F15: a generic function's `Monoid` method gets its concrete receiver only here.
                if self.classes.declarations[*class].name == MONOID_CLASS {
                    if ty.holds_float(&self.types) {
                        return Err(monoid_float(ty, &self.types, expression.span));
                    }
                    if let Some(diag) = monoid_inexact_product(ty, &self.types, expression.span) {
                        return Err(diag);
                    }
                }
                if let Some((function, arguments)) =
                    self.classes
                        .resolved_method(*class, *method, ty, &self.types)
                {
                    let arguments = if self.classes.declarations[*class].arity > 0 {
                        let target = &self.templates[function];
                        let mut inference = Inference::default();
                        let variables: Vec<_> = target
                            .type_parameters
                            .iter()
                            .map(|_| inference.fresh())
                            .collect();
                        let substitutions = target
                            .type_parameters
                            .iter()
                            .cloned()
                            .zip(variables.iter().cloned())
                            .collect();
                        inference.unify(
                            &substitute(&target.signature.as_type(), &substitutions),
                            &expression.ty,
                            &self.types,
                            expression.span,
                        )?;
                        variables.iter().map(|ty| inference.resolve(ty)).collect()
                    } else {
                        arguments
                    };
                    if borrowed_arithmetic_class(&self.classes.declarations[*class].name) {
                        let id = self.borrowed_arithmetic_adapter(
                            *class,
                            *method,
                            ty,
                            function,
                            arguments,
                            expression.span,
                        )?;
                        Some(Function(FunctionRef::User(id)))
                    } else {
                        Some(Function(FunctionRef::User(self.request(
                            function,
                            arguments,
                            expression.span,
                        )?)))
                    }
                } else {
                    // Intrinsic method values get ordinary monomorphic wrappers as well.
                    let id = self.intrinsic_function(*class, *method, ty, expression.span)?;
                    Some(Function(FunctionRef::User(id)))
                }
            }
            Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::DisplayQuoted
                    && !matches!(
                        instance.types[0],
                        Type::String | Type::Utf8String | Type::Char | Type::Utf8Char
                    ) =>
            {
                let class = self.classes.names["Display"];
                let function = if self.classes.anonymous_union(&instance.types[0]) {
                    // A26: the payload keeps its quotes, which `Display.display` drops.
                    let ty = instance.types[0].clone();
                    self.quoted_display_function(&ty, expression.span)?
                } else if let Some((function, arguments)) =
                    self.classes
                        .resolved_method(class, 0, &instance.types[0], &self.types)
                {
                    self.request(function, arguments, expression.span)?
                } else {
                    self.intrinsic_function(class, 0, &instance.types[0], expression.span)?
                };
                Some(Function(FunctionRef::User(function)))
            }
            Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ToString
                    && !self.classes.intrinsic(
                        self.classes.names["Display"],
                        &instance.types[0],
                        &self.types,
                    ) =>
            {
                Some(Function(FunctionRef::User(
                    self.string_function(&instance.types[0], expression.span)?,
                )))
            }
            Function(FunctionRef::Builtin(instance)) if instance.builtin == Builtin::DynOf => {
                let instance = instance.clone();
                self.dyn_of(&instance, expression.span)?;
                None
            }
            GenericInteger(value, negative) => Some(
                Checker::integer_literal(
                    *value,
                    None,
                    Some(&expression.ty),
                    *negative,
                    expression.span,
                    &self.types,
                )?
                .0,
            ),
            Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, GenericFloat(_)) && expression.ty.is_rational() =>
            {
                let GenericFloat(value) = &operand.kind else {
                    unreachable!()
                };
                let Type::Rational(bits) = expression.ty else {
                    unreachable!()
                };
                Some(Rational(Box::new(crate::numeric::rational_literal(
                    value,
                    bits,
                    true,
                    expression.span,
                )?)))
            }
            GenericFloat(value) if expression.ty.is_rational() => {
                let Type::Rational(bits) = expression.ty else {
                    unreachable!()
                };
                Some(Rational(Box::new(crate::numeric::rational_literal(
                    value,
                    bits,
                    false,
                    expression.span,
                )?)))
            }
            Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, GenericFloat(_)) && expression.ty.is_fixed_point() =>
            {
                let GenericFloat(value) = &operand.kind else {
                    unreachable!()
                };
                let (bits, scale) = expression
                    .ty
                    .fixed_point_scale()
                    .expect("specialized fixed-point has concrete scale");
                Some(Int(crate::numeric::fixed_point_literal(
                    value,
                    bits,
                    scale,
                    true,
                    expression.span,
                )?))
            }
            GenericFloat(value) if expression.ty.is_fixed_point() => {
                let (bits, scale) = expression
                    .ty
                    .fixed_point_scale()
                    .expect("specialized fixed-point has concrete scale");
                Some(Int(crate::numeric::fixed_point_literal(
                    value,
                    bits,
                    scale,
                    false,
                    expression.span,
                )?))
            }
            GenericFloat(value) => Some(Float(crate::numeric::float_literal(
                value,
                &expression.ty,
                expression.span,
            )?)),
            Binary(operator, left, right)
                if !matches!(operator, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe) =>
            {
                let (class, method) = self.classes.operation(Operation::Binary(*operator));
                if self.classes.intrinsic(class, &left.ty, &self.types) {
                    if !(*operator == BinaryOp::Add && left.ty.is_string())
                        && (matches!(left.kind, TypedExprKind::ReferenceOperand(_))
                            || matches!(right.kind, TypedExprKind::ReferenceOperand(_)))
                    {
                        let unwrap_ref_op = |op: &TypedExpr| {
                            if let TypedExprKind::ReferenceOperand(inner) = &op.kind {
                                TypedExpr {
                                    kind: TypedExprKind::Dereference(inner.clone()),
                                    ty: op.ty.clone(),
                                    span: op.span,
                                }
                            } else {
                                op.clone()
                            }
                        };
                        Some(Binary(
                            *operator,
                            Box::new(unwrap_ref_op(left)),
                            Box::new(unwrap_ref_op(right)),
                        ))
                    } else {
                        None
                    }
                } else {
                    Some(self.operator_call(
                        class,
                        method,
                        &left.ty,
                        vec![(**left).clone(), (**right).clone()],
                        expression.span,
                    )?)
                }
            }
            Unary(operator, operand) if *operator != UnaryOp::Not => {
                let (class, method) = self.classes.operation(Operation::Unary(*operator));
                if self.classes.intrinsic(class, &operand.ty, &self.types) {
                    if let TypedExprKind::ReferenceOperand(inner) = &operand.kind {
                        Some(Unary(
                            *operator,
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Dereference(inner.clone()),
                                ty: operand.ty.clone(),
                                span: operand.span,
                            }),
                        ))
                    } else {
                        None
                    }
                } else {
                    Some(self.operator_call(
                        class,
                        method,
                        &operand.ty,
                        vec![(**operand).clone()],
                        expression.span,
                    )?)
                }
            }
            _ => None,
        };
        if let Some(kind) = replacement {
            expression.kind = kind;
        }
        Ok(())
    }

    /// Requests what a `Dyn.of` needs (A14): the vtable of the stored type, or nothing but an
    /// upcast when the value is a dyn value that already dispatches every class of the target
    /// (Phase 2), which keeps its data and switches the vtable.
    #[inline(never)]
    pub(in crate::check) fn dyn_of(
        &mut self,
        instance: &BuiltinInstance,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let [value, Type::Dyn(target)] = instance.types.as_slice() else {
            unreachable!("Dyn.of stores a value in a dyn type")
        };
        let key = target.vtable_key();
        // Generic code can store a type that only now turns out to hold borrows.
        if !target.borrowed && value.carries_loans(&self.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsBorrowWithoutRegion,
                format!(
                    "a dyn value without a region cannot hold borrowed data, and {} holds borrows; store an owned value, or name a region, as in 'dyn Shapes.Shape {{r}}'",
                    value.display(&self.types)
                ),
                span,
            ));
        }
        if let Type::Dyn(source) = value
            && self.classes.upcasts(source, target)
        {
            let source = source.vtable_key();
            if source != key {
                self.upcasts.insert((source, key));
            }
            return Ok(());
        }
        if value.reaches_exclusive(&self.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsExclusiveBorrow,
                format!(
                    "a dyn value cannot hold exclusive borrows, and {} holds one; store an owned value",
                    value.display(&self.types)
                ),
                span,
            ));
        }
        if self.vtables.contains_key(&(key.clone(), value.clone())) {
            return Ok(());
        }
        let slots = self
            .classes
            .dyn_slots(&key)
            .map_err(|reason| self.classes.dyn_error(&key, &reason, span))?;
        let mut functions = Vec::with_capacity(slots.len());
        for (class, method) in slots {
            let id = match self
                .classes
                .resolved_method(class, method, value, &self.types)
            {
                Some((function, arguments)) => self.request(function, arguments, span)?,
                // Builtin implementations get ordinary wrappers, as method values do (Phase 2).
                // So do the built-in `Encode` of an anonymous union, whose method has no
                // operation (A26).
                None if self.classes.declarations[class].methods[method]
                    .operation
                    .is_some()
                    || (self.classes.anonymous_union(value)
                        && self.classes.structural(class, value)) =>
                {
                    self.intrinsic_function(class, method, value, span)?
                }
                None => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        no_instance(
                            &type_display(&self.classes.declarations[class].name),
                            value,
                            &self.types,
                        ),
                        span,
                    ));
                }
            };
            functions.push(id);
        }
        self.vtables.insert((key, value.clone()), functions);
        Ok(())
    }

    pub(in crate::check) fn operator_call(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        arguments: Vec<TypedExpr>,
        span: Span,
    ) -> Result<TypedExprKind, Diagnostic> {
        let declaration = &self.classes.declarations[class];
        let borrowed_arith = borrowed_arithmetic_class(&declaration.name)
            && !self.classes.intrinsic(class, ty, &self.types);
        let template_sig = declaration.methods[method].signature(span)?;
        let subs = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = if borrowed_arith {
            Type::function(
                template_sig
                    .parameters
                    .iter()
                    .map(|p| Type::Reference(Box::new(substitute(p, &subs)), false))
                    .collect(),
                substitute(&template_sig.result, &subs),
            )
        } else {
            substitute(&template_sig.as_type(), &subs)
        };
        let id = if self.classes.structural(class, ty) {
            self.intrinsic_function(class, method, ty, span)?
        } else {
            let (function, types) = self
                .classes
                .resolved_method(class, method, ty, &self.types)
                .ok_or_else(|| {
                    Diagnostic::of(
                        DiagnosticKind::NoInstanceForOperator,
                        "no instance for this operator",
                        span,
                    )
                })?;
            self.request(function, types, span)?
        };
        let arguments = if matches!(declaration.name.as_str(), "Eq" | "Ord") || borrowed_arith {
            arguments
                .into_iter()
                .map(|argument| {
                    let arg_ty = argument.ty.clone();
                    let arg_span = argument.span;
                    if let TypedExprKind::ReferenceOperand(inner) = argument.kind {
                        TypedExpr {
                            ty: Type::Reference(Box::new(arg_ty.clone()), false),
                            span: arg_span,
                            kind: TypedExprKind::Borrow(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Dereference(inner),
                                    ty: arg_ty,
                                    span: arg_span,
                                }),
                                false,
                            ),
                        }
                    } else {
                        TypedExpr {
                            ty: Type::Reference(Box::new(arg_ty), false),
                            span: arg_span,
                            kind: TypedExprKind::BorrowOperand(Box::new(argument)),
                        }
                    }
                })
                .collect()
        } else {
            arguments
                .into_iter()
                .map(|argument| {
                    if let TypedExprKind::ReferenceOperand(inner) = argument.kind {
                        TypedExpr {
                            kind: TypedExprKind::Dereference(inner),
                            ty: argument.ty,
                            span: argument.span,
                        }
                    } else {
                        argument
                    }
                })
                .collect()
        };
        Ok(TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: TypedExprKind::Function(FunctionRef::User(id)),
                ty: signature,
                span,
            }),
            arguments,
        ))
    }

    /// Value-taking adapter for first-class method values (`let f = Add.add`, partial applications)
    /// of a non-intrinsic borrowed arithmetic instance: receives owned values, borrows them into
    /// the instance method, and drops them on return.
    pub(in crate::check) fn borrowed_arithmetic_adapter(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(id) = self.arithmetic_adapters.get(&key) {
            return self.request(*id, Vec::new(), span);
        }
        let declaration = &self.classes.declarations[class];
        let method_decl = &declaration.methods[method];
        let template_sig = method_decl.signature(span)?;
        let subs = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = Signature {
            parameters: template_sig
                .parameters
                .iter()
                .map(|p| substitute(p, &subs))
                .collect(),
            result: substitute(&template_sig.result, &subs),
        };
        let parameters: Vec<_> = signature
            .parameters
            .iter()
            .enumerate()
            .map(|(id, p)| Local {
                id,
                ty: p.clone(),
                name: format!("arg{id}"),
                mutable: false,
                span,
                provenance: Provenance::Generated,
            })
            .collect();
        let borrowed_sig = Type::function(
            signature
                .parameters
                .iter()
                .map(|p| Type::Reference(Box::new(p.clone()), false))
                .collect(),
            signature.result.clone(),
        );
        let callee_kind = if target_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(target_template))
        } else {
            TypedExprKind::GenericFunction(target_template, target_args)
        };
        let call_args: Vec<_> = parameters
            .iter()
            .map(|local| TypedExpr {
                ty: Type::Reference(Box::new(local.ty.clone()), false),
                span,
                kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: local.ty.clone(),
                    span,
                })),
            })
            .collect();
        let pure = self.templates[target_template].origin.pure;
        let id = self.templates.len();
        let body = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: callee_kind,
                    ty: borrowed_sig,
                    span,
                }),
                call_args,
            ),
            ty: signature.result.clone(),
            span,
        };
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: FunctionOrigin {
                pure,
                ..self.current
            },
            name: format!("{}.{}.adapter.{id}", declaration.name, method_decl.name),
            visibility: Visibility::Public,
            exported: false,
            parameters,
            signature,
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.arithmetic_adapters.insert(key, id);
        self.request(id, Vec::new(), span)
    }

    pub(in crate::check) fn intrinsic_function(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(id) = self.intrinsics.get(&key) {
            return self.request(*id, Vec::new(), span);
        }
        let declaration = &self.classes.declarations[class];
        let method = &declaration.methods[method];
        let template = method.signature(span)?;
        let substitutions = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = Signature {
            parameters: template
                .parameters
                .iter()
                .map(|ty| substitute(ty, &substitutions))
                .collect(),
            result: substitute(&template.result, &substitutions),
        };
        let parameters: Vec<_> = signature
            .parameters
            .iter()
            .enumerate()
            .map(|(id, ty)| Local {
                id,
                ty: ty.clone(),
                name: format!("arg{id}"),
                mutable: false,
                span,
                provenance: Provenance::Generated,
            })
            .collect();
        let argument = |id: usize| {
            Box::new(TypedExpr {
                kind: TypedExprKind::Local(id),
                ty: parameters[id].ty.clone(),
                span,
            })
        };
        let kind = match method.operation {
            // A26 Phase 2: `Encode` and `Decode` have no operation, and only an anonymous union has
            // built-in instances of them.
            None if self.classes.anonymous_union(ty) && self.classes.structural(class, ty) => {
                let arguments: Vec<_> =
                    parameters.iter().map(|local| *argument(local.id)).collect();
                self.union_codec(class, ty, &signature.result, &arguments)?
            }
            None => unreachable!("intrinsic methods have operations"),
            Some(operation)
                if self.classes.anonymous_union(ty) && self.classes.structural(class, ty) =>
            {
                let arguments: Vec<_> =
                    parameters.iter().map(|local| *argument(local.id)).collect();
                self.union_method(class, operation, structural_elements(ty), &arguments)
            }
            Some(Operation::Builtin(Builtin::Display)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0)];
                values.extend(structural_elements(ty).iter().map(|element| TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin: Builtin::DisplayQuoted,
                        types: vec![element.clone()],
                    })),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(element.clone()), false)],
                        Type::String,
                    ),
                    span,
                }));
                TypedExprKind::StructuralDisplay(values)
            }
            Some(Operation::Builtin(Builtin::Hash)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0)];
                values.extend(structural_elements(ty).iter().map(|element| TypedExpr {
                    kind: TypedExprKind::Method(class, 0, element.clone()),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(element.clone()), false)],
                        Type::Integer(64, false),
                    ),
                    span,
                }));
                TypedExprKind::StructuralHash(values)
            }
            Some(Operation::Builtin(Builtin::Default)) if matches!(ty, Type::Tuple(_)) => {
                let Type::Tuple(elements) = ty else {
                    unreachable!()
                };
                TypedExprKind::Tuple(
                    elements
                        .iter()
                        .map(|element| TypedExpr {
                            ty: element.clone(),
                            span,
                            kind: TypedExprKind::Call(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Method(class, 0, element.clone()),
                                    ty: Type::function(Vec::new(), element.clone()),
                                    span,
                                }),
                                Vec::new(),
                            ),
                        })
                        .collect(),
                )
            }
            Some(Operation::Binary(operator)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0), *argument(1)];
                for element in structural_elements(ty) {
                    let borrowed = Type::Reference(Box::new(element.clone()), false);
                    for operation in std::iter::once(BinaryOp::Equal)
                        .chain((class == self.classes.names["Ord"]).then_some(operator))
                    {
                        let (class, method) = self.classes.operation(Operation::Binary(operation));
                        values.push(TypedExpr {
                            kind: TypedExprKind::Method(class, method, element.clone()),
                            ty: Type::function(
                                vec![borrowed.clone(), borrowed.clone()],
                                Type::Bool,
                            ),
                            span,
                        });
                    }
                }
                TypedExprKind::StructuralCompare(operator, values)
            }
            Some(Operation::Binary(operator)) => {
                let operand = |index| {
                    let value = argument(index);
                    if matches!(binary_class(operator), "Eq" | "Ord") {
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Dereference(value),
                            ty: ty.clone(),
                            span,
                        })
                    } else {
                        value
                    }
                };
                TypedExprKind::Binary(operator, operand(0), operand(1))
            }
            Some(Operation::Unary(operator)) => TypedExprKind::Unary(operator, argument(0)),
            Some(Operation::Builtin(builtin)) => TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin,
                        types: vec![ty.clone()],
                    })),
                    ty: signature.as_type(),
                    span,
                }),
                parameters.iter().map(|local| *argument(local.id)).collect(),
            ),
        };
        let id = self.templates.len();
        let body = TypedExpr {
            kind,
            ty: signature.result.clone(),
            span,
        };
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("{}.{}.{id}", declaration.name, method.name),
            visibility: Visibility::Public,
            exported: false,
            parameters,
            signature,
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.intrinsics.insert(key, id);
        self.request(id, Vec::new(), span)
    }

    /// The body of a method of the built-in instance of an anonymous union with `members` (A26,
    /// D6), for the parameters `arguments`, which are references to the union. The body is ordinary
    /// typed IR, so every later stage reads it as a function of the program:
    ///
    /// - `Display.display`: the text of the payload, by the member's `Display.display`.
    /// - `Hash.hash`: the stream of a derived union, `0x55`, the position of the member, the hash of
    ///   the payload (`derive::Build::union`).
    /// - `==` and `!=`: values of different members are different; values of one member compare by
    ///   the member's `==`.
    /// - `<`, `<=`, `>`, `>=`: values of different members compare by the positions of the members;
    ///   values of one member compare by the member's operator.
    pub(in crate::check) fn union_method(
        &self,
        class: usize,
        operation: Operation,
        members: &[Type],
        arguments: &[TypedExpr],
    ) -> TypedExprKind {
        use anonymous_union::{by_member, member_call, tag_behind};
        let span = arguments[0].span;
        let typed = |kind, ty| TypedExpr { kind, ty, span };
        let method = |class: usize, method: usize, member: &Type, arity: usize, result: Type| {
            let borrowed = Type::Reference(Box::new(member.clone()), false);
            typed(
                TypedExprKind::Method(class, method, member.clone()),
                Type::function(vec![borrowed; arity], result),
            )
        };
        let body = match operation {
            Operation::Builtin(Builtin::Display) => {
                by_member(&arguments[0], members, |case, member| {
                    let display = method(class, 0, member, 1, Type::String);
                    member_call(display, arguments, member, case)
                })
            }
            Operation::Builtin(Builtin::Hash) => {
                let word = Type::Integer(64, false);
                let mix = |state: TypedExpr, value: TypedExpr| {
                    let function = typed(
                        TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                            builtin: Builtin::HashMix,
                            types: Vec::new(),
                        })),
                        Type::function(vec![word.clone(), word.clone()], word.clone()),
                    );
                    typed(
                        TypedExprKind::Call(Box::new(function), vec![state, value]),
                        word.clone(),
                    )
                };
                let number = |value: u128| typed(TypedExprKind::Int(value), word.clone());
                by_member(&arguments[0], members, |case, member| {
                    let start = mix(
                        mix(number(HASH_OFFSET), number(UNION_HASH_TAG)),
                        number(case as u128),
                    );
                    let hash = method(class, 0, member, 1, word.clone());
                    mix(start, member_call(hash, arguments, member, case))
                })
            }
            Operation::Binary(operator) => {
                // `!=` is the negation of `==`, as it is for a tuple and for a derived instance.
                let compared = if operator == BinaryOp::NotEqual {
                    BinaryOp::Equal
                } else {
                    operator
                };
                let (member_class, member_method) =
                    self.classes.operation(Operation::Binary(compared));
                let same = by_member(&arguments[0], members, |case, member| {
                    let compare = method(member_class, member_method, member, 2, Type::Bool);
                    let result = member_call(compare, arguments, member, case);
                    if operator == BinaryOp::NotEqual {
                        typed(
                            TypedExprKind::Unary(UnaryOp::Not, Box::new(result)),
                            Type::Bool,
                        )
                    } else {
                        result
                    }
                });
                let tags = |operator| {
                    typed(
                        TypedExprKind::Binary(
                            operator,
                            Box::new(tag_behind(&arguments[0])),
                            Box::new(tag_behind(&arguments[1])),
                        ),
                        Type::Bool,
                    )
                };
                let different = match operator {
                    BinaryOp::Equal => typed(TypedExprKind::Bool(false), Type::Bool),
                    BinaryOp::NotEqual => typed(TypedExprKind::Bool(true), Type::Bool),
                    _ => tags(operator),
                };
                typed(
                    TypedExprKind::If {
                        condition: Box::new(tags(BinaryOp::Equal)),
                        then_branch: Box::new(same),
                        else_branch: Box::new(different),
                    },
                    Type::Bool,
                )
            }
            Operation::Builtin(_) | Operation::Unary(_) => {
                unreachable!(
                    "an anonymous union has structural instances of Eq, Ord, Hash and Display only"
                )
            }
        };
        body.kind
    }

    /// The body of `Encode.encode` or `Decode.decode` of the anonymous union `ty` (A26 Phase 2,
    /// D7), whose methods have no operation: typed IR like the bodies of `union_method`.
    ///
    /// - `Encode.encode`: the JSON of the payload by the member's `Encode.encode`, with no tag.
    /// - `Decode.decode`: the member that reads the kind of the JSON value
    ///   (`anonymous_union::decode_body`). The constraint `Decode<ty>` was checked for these types:
    ///   where the union is written when the kinds of its members are known there, otherwise
    ///   where its type variables are known (`Classes::settle`). The kinds are read again here;
    ///   should that ever fail, the union gets a diagnostic and never a body that picks a member.
    pub(in crate::check) fn union_codec(
        &self,
        class: usize,
        ty: &Type,
        result: &Type,
        arguments: &[TypedExpr],
    ) -> Result<TypedExprKind, Diagnostic> {
        let span = arguments[0].span;
        let members = structural_elements(ty);
        if self.classes.declarations[class].name == "Encode" {
            let body = anonymous_union::by_member(&arguments[0], members, |case, member| {
                let encode = TypedExpr {
                    kind: TypedExprKind::Method(class, 0, member.clone()),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(member.clone()), false)],
                        result.clone(),
                    ),
                    span,
                };
                anonymous_union::member_call(encode, arguments, member, case)
            });
            return Ok(body.kind);
        }
        let kinds = match self.classes.decode_members(ty, &self.types) {
            Ok(Some(kinds)) => kinds,
            Ok(None) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    no_instance("Decode", ty, &self.types),
                    span,
                ));
            }
            Err(message) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::AnonymousUnionDecodeOverlap,
                    message,
                    span,
                ));
            }
        };
        Ok(
            anonymous_union::decode_body(&arguments[0], ty, result, &kinds, class, &self.types)?
                .kind,
        )
    }

    /// The function that shows a value of the anonymous union `ty` inside a collection, a tuple or
    /// a derived instance (A26): the payload by the member's `DisplayQuoted`, so that a string
    /// member reads `"one"` there and `one` by itself (`Display.display`, `union_method`). The two
    /// functions differ, so this one has a cache of its own.
    pub(in crate::check) fn quoted_display_function(
        &mut self,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        if let Some(id) = self.quoted_displays.get(ty) {
            return self.request(*id, Vec::new(), span);
        }
        let borrowed = Type::Reference(Box::new(ty.clone()), false);
        let parameter = Local {
            id: 0,
            ty: borrowed.clone(),
            name: "arg0".into(),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        };
        let argument = TypedExpr {
            kind: TypedExprKind::Local(0),
            ty: borrowed.clone(),
            span,
        };
        let body =
            anonymous_union::by_member(&argument, structural_elements(ty), |case, member| {
                let quoted = TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin: Builtin::DisplayQuoted,
                        types: vec![member.clone()],
                    })),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(member.clone()), false)],
                        Type::String,
                    ),
                    span,
                };
                anonymous_union::member_call(quoted, std::slice::from_ref(&argument), member, case)
            });
        let id = self.templates.len();
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("Display.display_quoted.{id}"),
            visibility: Visibility::Public,
            exported: false,
            parameters: vec![parameter],
            signature: Signature {
                parameters: vec![borrowed],
                result: Type::String,
            },
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.quoted_displays.insert(ty.clone(), id);
        self.request(id, Vec::new(), span)
    }

    pub(in crate::check) fn string_function(
        &mut self,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        if let Some(id) = self.to_strings.get(ty) {
            return self.request(*id, Vec::new(), span);
        }
        let parameter = Local {
            id: 0,
            ty: ty.clone(),
            name: "value".into(),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        };
        let borrowed = Type::Reference(Box::new(ty.clone()), false);
        let body = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: TypedExprKind::Method(self.classes.names["Display"], 0, ty.clone()),
                    ty: Type::function(vec![borrowed.clone()], Type::String),
                    span,
                }),
                vec![TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(0),
                            ty: ty.clone(),
                            span,
                        }),
                        false,
                    ),
                    ty: borrowed,
                    span,
                }],
            ),
            ty: Type::String,
            span,
        };
        let id = self.templates.len();
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$builtin".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("to_string.{id}"),
            visibility: Visibility::Private,
            exported: false,
            parameters: vec![parameter],
            signature: Signature {
                parameters: vec![ty.clone()],
                result: Type::String,
            },
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.to_strings.insert(ty.clone(), id);
        self.request(id, Vec::new(), span)
    }
}

/// The start of every hash stream, the FNV-1a offset basis (`llvm_hash::OFFSET`, `derive::Build::hash_start`).
pub(in crate::check) const HASH_OFFSET: u128 = 14695981039346656037;

/// The tag of a union in the hash stream (`derive::Build::union`).
pub(in crate::check) const UNION_HASH_TAG: u128 = 0x55;

/// The types whose instances make the structural instance of `ty` (`Classes::structural`): the
/// element of an array or a list, the elements of a tuple, the members of an anonymous union.
pub(in crate::check) fn structural_elements(ty: &Type) -> &[Type] {
    match ty {
        Type::Array(element) | Type::List(element) => std::slice::from_ref(element.as_ref()),
        Type::Tuple(elements) => elements,
        Type::Union(_, members) => members,
        _ => unreachable!("only a type with a structural instance has structural elements"),
    }
}

/// Whether `ty` is an instance of the builtin class named `class` by a rule that reads the type
/// alone (`Ord`, `Float`, `Numeric`, ...). `None` for the classes whose rule needs the type
/// context (`Copy`, `Capture`, `Send`, `Sync`) and for names that are no such class. The checker
/// (`Classes::intrinsic`) and `kg find` share it.
pub(crate) fn builtin_instance_by_type(class: &str, ty: &Type) -> Option<bool> {
    Some(match class {
        "Add" => ty.is_numeric() || ty.is_string(),
        "Sub" | "Mul" | "Div" | "Numeric" => ty.is_numeric(),
        "Ord" => ty.is_numeric() || ty.is_string() || matches!(ty, Type::Char | Type::Utf8Char),
        "Rem" => ty.is_integer() || ty.is_fixed_point() || ty.is_rational(),
        "Bits" | "Integer" => ty.is_integer(),
        "Pow" => ty.is_integer() || matches!(ty, Type::Binary(32 | 64)),
        "SignedInteger" => matches!(ty, Type::Integer(_, true)),
        "UnsignedInteger" => matches!(ty, Type::Integer(_, false)),
        "Neg" => {
            ty.is_float()
                || ty.is_fixed_point()
                || ty.is_rational()
                || matches!(ty, Type::Integer(_, true))
        }
        "Float" => ty.is_float(),
        "Elementary" => matches!(ty, Type::Binary(32 | 64)),
        "Eq" => ty.is_scalar() || ty.is_string() || *ty == Type::Unit,
        "AtomicValue" => matches!(ty, Type::Integer(8 | 16 | 32 | 64, _) | Type::Bool),
        "Display" => {
            ty.is_numeric()
                || ty.is_string()
                || matches!(ty, Type::Bool | Type::Unit | Type::Char | Type::Utf8Char)
        }
        "Parse" => ty.is_numeric() || matches!(ty, Type::Bool | Type::Char | Type::Utf8Char),
        "Hash" => ty.is_scalar() || ty.is_string() || matches!(ty, Type::Unit),
        "Default" => {
            ty.is_scalar()
                || ty.is_string()
                || matches!(ty, Type::Unit | Type::Array(_) | Type::List(_))
        }
        _ => return None,
    })
}
