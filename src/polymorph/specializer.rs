use super::*;
use crate::check::type_arena::{TypeId, TypeInterner, WorkerTypeCache};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

#[derive(Default)]
struct ThreadSpecCache {
    types: WorkerTypeCache,
    drops: HashMap<TypeId, Option<Arc<DropNode>>>,
}

impl ThreadSpecCache {
    fn sync_interner(&mut self, interner: &TypeInterner) {
        if self.types.sync_interner(interner) {
            self.drops.clear();
        }
    }

    #[inline]
    fn intern(&mut self, interner: &TypeInterner, ty: &Type) -> TypeId {
        self.types.intern(interner, ty)
    }

    fn clear_all(&mut self) {
        self.types.clear_all();
        self.drops.clear();
        self.drops.shrink_to_fit();
    }
}

thread_local! {
    static THREAD_SPEC_CACHE: RefCell<ThreadSpecCache> = RefCell::new(ThreadSpecCache::default());
}

struct ClearThreadSpecCache;

impl Drop for ClearThreadSpecCache {
    fn drop(&mut self) {
        THREAD_SPEC_CACHE.with(|cell| cell.borrow_mut().clear_all());
    }
}

/// Minimum items per worker in a specialization frontier (`workers >= 2` requires at least 32
/// pending instances unless `Parallelism::eager` is active in tests, avoiding thread overhead on
/// small programs such as `hello`: PB21 S3).
const SPECIALIZE_PER_WORKER: usize = 16;
const SPECIALIZE_CHUNK: usize = 8;
/// Maximum instances lowered per parallel sub-batch before replaying onto `Specializer`, bounding
/// peak retained bodies/events on wide frontiers and enforcing `MAX_SPECIALIZATIONS` promptly.
const MAX_PARALLEL_FRONTIER_BATCH: usize = 512;
/// High bit tagging local event placeholders emitted by parallel workers before main-thread replay.
const LOCAL_PLACEHOLDER_BIT: usize = 1usize << (usize::BITS - 1);

fn collect_template_calls(expression: &TypedExpr, calls: &mut Vec<(usize, Vec<Type>, Span)>) {
    let _ = expression.try_for_each_child(&mut |child| {
        collect_template_calls(child, calls);
        Ok(())
    });
    match &expression.kind {
        TypedExprKind::GenericFunction(id, types) => {
            calls.push((*id, types.clone(), expression.span))
        }
        TypedExprKind::Function(FunctionRef::User(id)) => {
            calls.push((*id, Vec::new(), expression.span))
        }
        _ => {}
    }
}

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

#[allow(clippy::too_many_arguments)]
pub(in crate::check) fn specialize_saving(
    mut module: CheckedModule,
    classes: &Classes,
    names: &Names,
    interner: &TypeInterner,
    copy_constraints: Vec<BTreeSet<String>>,
    recursive_functions: &BTreeSet<usize>,
    parallelism: crate::parallel::Parallelism,
    save: Option<&mut Option<SavedSpecializer>>,
    before_specialization: impl FnOnce(&CheckedModule) -> bool,
) -> Result<CheckedModule, Diagnostic> {
    let _clear_spec_cache = ClearThreadSpecCache;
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
    let dep_workers = parallelism.workers(module.functions.len().max(1), SPECIALIZE_PER_WORKER * 4);
    let mut dependencies = Vec::with_capacity(module.functions.len());
    if dep_workers >= 2 {
        let functions_ref = &module.functions;
        crate::parallel::ordered_for_each(
            functions_ref.len(),
            dep_workers,
            SPECIALIZE_CHUNK * 4,
            None,
            |id| {
                let mut calls = Vec::new();
                collect_template_calls(&functions_ref[id].body, &mut calls);
                calls
            },
            |_, item| {
                dependencies.push(item.get());
                ControlFlow::Continue(())
            },
        );
    } else {
        for function in &module.functions {
            let mut calls = Vec::new();
            collect_template_calls(&function.body, &mut calls);
            dependencies.push(calls);
        }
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
                    let types = TypeContext {
                        records: &module.records,
                        unions: &module.unions,
                    };
                    if !function.constraints.iter().any(|existing| {
                        existing.class == constraint.class && existing.ty == constraint.ty
                    }) && !(classes.marker_class(constraint.class).is_some()
                        && classes
                            .entails(&function.constraints, &constraint, &types)
                            .map_err(|error| classes.derived_error(id, error))?)
                    {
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
                let self_ty = if class.builtin && class.name == "Iterator" {
                    Type::Tuple(vec![
                        Type::Variable(class.variable.clone()),
                        Type::Variable("$item".into()),
                    ])
                } else {
                    Type::Variable(class.variable.clone())
                };
                let context = [Constraint {
                    class: class_id,
                    ty: self_ty,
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
    let mut generic_entries: Vec<(usize, GenericDeclaration)> = templates
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            !function.type_parameters.is_empty()
                && function.origin.module == ModuleOrigin::User
                && !function.module.starts_with('$')
                && (function.origin.provenance == Provenance::User
                    || (!function.contracts.is_empty() && function.origin.test.is_none()))
        })
        .map(|(id, function)| {
            (
                id,
                GenericDeclaration {
                    qualified_name: function.qualified_name(),
                    span: function.span,
                    origin: function.origin,
                    contracts: function.contracts,
                    specializations: Vec::new(),
                },
            )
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
        interner,
        types: module.types(),
        scoped_exclusive: &module.compound_assigns.scoped_exclusive_lambdas,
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
        drop_cache: RwLock::new(BTreeMap::new()),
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
    let mut emitted_drop_nodes = BTreeSet::new();
    let mut emitted_drop_types = BTreeSet::new();
    let mut call_graph: Vec<Vec<usize>> = Vec::with_capacity(base_count);
    loop {
        let mut found = BTreeSet::new();
        while next < specializer.requests.len() {
            let remaining = specializer.requests.len() - next;
            let batch_len = remaining.min(MAX_PARALLEL_FRONTIER_BATCH);
            let workers = parallelism.workers(batch_len, SPECIALIZE_PER_WORKER);
            if workers < 2 {
                let end = next + batch_len;
                while next < end {
                    let (id, types) = specializer.requests[next].clone();
                    // Every specialization of such a function would request a larger one.
                    if let Some(span) = wrapping_calls.get(&id) {
                        return Err(growth_error(
                            &specializer.templates[id].qualified_name(),
                            *span,
                        ));
                    }
                    specializer.instantiating = Some(next);
                    let template = &mut specializer.templates[id];
                    let function = if template.type_parameters.is_empty() {
                        let body =
                            std::mem::replace(&mut template.body, TypedExpr::error(template.span));
                        CheckedFunction {
                            body,
                            ..template.clone()
                        }
                    } else {
                        template.clone()
                    };
                    let mut sink = SeqSink {
                        specializer: &mut specializer,
                        callees: BTreeSet::new(),
                    };
                    let (function, fn_drops) =
                        instantiate_body(function, &types, next, drops, &mut sink)?;
                    let callees: Vec<usize> = sink.callees.into_iter().collect();
                    specializer.instantiating = None;
                    fn_drops.drain_into(
                        &mut emitted_drop_nodes,
                        &mut emitted_drop_types,
                        &mut found,
                    );
                    specializer.functions.push(function);
                    call_graph.push(callees);
                    next += 1;
                }
            } else {
                let start = next;
                let taken_bodies: Vec<Mutex<Option<TypedExpr>>> = (0..batch_len)
                    .map(|offset| {
                        let (id, _) = &specializer.requests[start + offset];
                        let template = &mut specializer.templates[*id];
                        if template.type_parameters.is_empty() {
                            Mutex::new(Some(std::mem::replace(
                                &mut template.body,
                                TypedExpr::error(template.span),
                            )))
                        } else {
                            Mutex::new(None)
                        }
                    })
                    .collect();
                let mut outcomes = Vec::with_capacity(batch_len);
                {
                    let specializer_ref = &specializer;
                    let wrapping_ref = &wrapping_calls;
                    let bodies_ref = &taken_bodies;
                    let mut tracker = BatchLimitTracker::default();
                    crate::parallel::ordered_for_each(
                        batch_len,
                        workers,
                        SPECIALIZE_CHUNK,
                        None,
                        |offset| {
                            let instance = start + offset;
                            let (id, ref types) = specializer_ref.requests[instance];
                            let tpl = &specializer_ref.templates[id];
                            if let Some(&span) = wrapping_ref.get(&id) {
                                return ParallelOutcome {
                                    origin: tpl.origin.generated(instance),
                                    events: Vec::new(),
                                    callees: BTreeSet::new(),
                                    result: Err(growth_error(&tpl.qualified_name(), span)),
                                };
                            }
                            let taken = bodies_ref[offset]
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .take();
                            let function = if let Some(body) = taken {
                                CheckedFunction {
                                    body,
                                    ..tpl.clone()
                                }
                            } else {
                                tpl.clone()
                            };
                            let mut sink = ParallelSink::new(
                                specializer_ref,
                                function.origin.generated(instance),
                            );
                            let result =
                                instantiate_body(function, types, instance, drops, &mut sink);
                            ParallelOutcome {
                                origin: sink.current,
                                events: sink.events,
                                callees: sink.callees,
                                result,
                            }
                        },
                        |offset, item| {
                            let outcome = item.get();
                            let stop = outcome.result.is_err()
                                || tracker.exceeds_limits(
                                    specializer_ref,
                                    start + offset,
                                    &outcome.events,
                                );
                            outcomes.push(outcome);
                            if stop {
                                ControlFlow::Break(())
                            } else {
                                ControlFlow::Continue(())
                            }
                        },
                    );
                }
                let processed = outcomes.len();
                for (offset, outcome) in outcomes.into_iter().enumerate() {
                    let instance = start + offset;
                    specializer.instantiating = Some(instance);
                    specializer.current = outcome.origin;
                    let resolved = replay_events(&mut specializer, outcome.events)?;
                    let (mut function, fn_drops) = outcome.result?;
                    specializer.instantiating = None;
                    let callees = if resolved.is_empty() {
                        outcome.callees.into_iter().collect()
                    } else {
                        patch_placeholders(&mut function.body, &resolved);
                        let mut mapped = BTreeSet::new();
                        for raw in outcome.callees {
                            let id = if (raw & LOCAL_PLACEHOLDER_BIT) != 0 {
                                resolved[raw & !LOCAL_PLACEHOLDER_BIT]
                            } else {
                                raw
                            };
                            mapped.insert(id);
                        }
                        mapped.into_iter().collect()
                    };
                    fn_drops.drain_into(
                        &mut emitted_drop_nodes,
                        &mut emitted_drop_types,
                        &mut found,
                    );
                    specializer.functions.push(function);
                    call_graph.push(callees);
                }
                debug_assert_eq!(processed, batch_len);
                next = start + processed;
            }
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
    let spec_count = specializer.functions.len();
    for edges in &mut call_graph {
        edges.retain(|&callee| callee < spec_count);
    }
    #[cfg(debug_assertions)]
    for (idx, function) in specializer.functions.iter().enumerate() {
        debug_assert_eq!(
            call_graph[idx],
            recursion::specialized_edges(function, spec_count),
            "inline callee collection diverged on {}",
            function.qualified_name()
        );
    }
    recursion::check_specialized_graph(&specializer.functions, &call_graph, &requires_rec)?;
    // PB20: what `E1017` compares with the limit of all specializations.
    crate::package_summary::note(
        crate::package_summary::Counter::Specializations,
        specializer
            .requests
            .len()
            .saturating_sub(specializer.base_count),
    );
    let generic_index_by_template: BTreeMap<usize, usize> = generic_entries
        .iter()
        .enumerate()
        .map(|(idx, (template_id, _))| (*template_id, idx))
        .collect();
    for (instance, (template_id, types)) in specializer.requests.iter().enumerate() {
        if let Some(&idx) = generic_index_by_template.get(template_id) {
            generic_entries[idx]
                .1
                .specializations
                .push((instance, types.clone()));
        }
    }
    let generic_declarations: Vec<GenericDeclaration> = generic_entries
        .into_iter()
        .map(|(_, declaration)| declaration)
        .collect();
    let mut refinement_entries = BTreeMap::new();
    if !module.refinement_entries.is_empty() {
        for (instance, (template_id, _)) in specializer.requests.iter().enumerate() {
            if let Some(facts) = module.refinement_entries.get(template_id) {
                refinement_entries.insert(instance, facts.clone());
            }
        }
    }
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
    // PB39 Phase 1: drop `specializer.templates`, `requests`, `lineage`, `requires_rec`, and
    // `call_graph` here rather than parking them mid-pipeline so `closures` and `ownership` reuse
    // their heap pages instead of inflating peak RSS.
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
        method_instances: BTreeMap::new(),
        objc,
        com: module.com,
        generic_recursive_children: std::sync::OnceLock::new(),
        refinement_entries,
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
    scoped_exclusive: &BTreeSet<crate::check::CompoundSpanKey>,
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
    let interner = TypeInterner::new();
    let _clear_spec_cache = ClearThreadSpecCache;
    let mut specializer = Specializer {
        templates: std::mem::take(&mut saved.templates),
        classes,
        names,
        interner: &interner,
        types,
        scoped_exclusive,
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
        lineage: vec![(None, 0); req_len],
        instantiating: None,
        drop_cache: RwLock::new(BTreeMap::new()),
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
        layout.by_reference = list
            .iter()
            .map(|&(class_id, method_idx)| {
                classes.declarations[class_id].methods[method_idx]
                    .signature
                    .as_ref()
                    .is_ok_and(|sig| matches!(sig.parameters.first(), Some(Type::Reference(..))))
            })
            .collect();
        layout.parameter_counts = list
            .iter()
            .map(|&(class_id, method_idx)| {
                classes.declarations[class_id].methods[method_idx]
                    .signature
                    .as_ref()
                    .map_or(1, |sig| sig.parameters.len())
            })
            .collect();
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

fn may_hold_drop_component(ty: &Type) -> bool {
    match ty {
        Type::Record(..)
        | Type::Union(..)
        | Type::Tuple(..)
        | Type::FixedArray(..)
        | Type::Array(..)
        | Type::List(..)
        | Type::Vec(..)
        | Type::Once(..) => true,
        Type::Shared(_, kind) => !kind.weak(),
        _ => false,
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
    if !may_hold_drop_component(ty) || seen.contains(ty) {
        return;
    }
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        if !may_hold_drop_component(&ty) || !seen.insert(ty.clone()) {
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
            Type::FixedArray(element, _)
            | Type::Array(element)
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
    pub(in crate::check) interner: &'a TypeInterner,
    pub(in crate::check) types: TypeContext<'a>,
    pub(in crate::check) scoped_exclusive: &'a BTreeSet<crate::check::CompoundSpanKey>,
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
    /// Memoized transitive `Drop` DAG nodes per concrete container type across all functions.
    pub(in crate::check) drop_cache: DropCache,
}

impl Specializer<'_> {
    pub(in crate::check) fn request(
        &mut self,
        id: usize,
        types: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        for ty in &types {
            bounded_type(ty, span)?;
            require_concrete(ty, span)?;
        }
        let template = &self.templates[id];
        if template.origin.module == ModuleOrigin::Std
            && template.module == "BumpArena"
            && matches!(
                template.name.as_str(),
                "copy_slice" | "init_slice" | "fill_slice" | "alloc"
            )
            && let Some(elem) = types.first()
        {
            validate_bump_arena_element(elem, &self.types, span)?;
        }
        let types = canonicalize_newtype_request_args(
            id,
            types,
            &self.templates[id],
            self.classes,
            self.names,
            &self.types,
        );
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
        let function = if template.type_parameters.is_empty() {
            let body = std::mem::replace(&mut template.body, TypedExpr::error(template.span));
            CheckedFunction {
                body,
                ..template.clone()
            }
        } else {
            template.clone()
        };
        let mut sink = SeqSink {
            specializer: self,
            callees: BTreeSet::new(),
        };
        let (function, _) = instantiate_body(function, types, instance, false, &mut sink)?;
        Ok(function)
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
                arithmetic_method: false,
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
            declared_captures: Vec::new(),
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
        let method_index = method;
        let declaration = &self.classes.declarations[class];
        let method = &declaration.methods[method_index];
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
            // A26 Phase 2 / D29: `Encode` and `Decode` have no operation, and only an anonymous
            // union has built-in instances of them.
            None if self.classes.anonymous_union(ty) && self.classes.structural(class, ty) => {
                let arguments: Vec<_> =
                    parameters.iter().map(|local| *argument(local.id)).collect();
                self.union_codec(class, method_index, ty, &signature.result, &arguments)?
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
                    kind: TypedExprKind::Method(Box::new((class, 0, element.clone()))),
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
                                    kind: TypedExprKind::Method(Box::new((
                                        class,
                                        0,
                                        element.clone(),
                                    ))),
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
                            kind: TypedExprKind::Method(Box::new((class, method, element.clone()))),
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
            declared_captures: Vec::new(),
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
                TypedExprKind::Method(Box::new((class, method, member.clone()))),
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
        method: usize,
        ty: &Type,
        result: &Type,
        arguments: &[TypedExpr],
    ) -> Result<TypedExprKind, Diagnostic> {
        let span = arguments[0].span;
        let members = structural_elements(ty);
        if self.classes.declarations[class].name == "Encode" {
            let body = anonymous_union::by_member(&arguments[0], members, |case, member| {
                let mut params = vec![Type::Reference(Box::new(member.clone()), false)];
                for extra in &arguments[1..] {
                    params.push(extra.ty.clone());
                }
                let encode = TypedExpr {
                    kind: TypedExprKind::Method(Box::new((class, method, member.clone()))),
                    ty: Type::function(params, result.clone()),
                    span,
                };
                anonymous_union::member_call_with_extra(
                    encode,
                    &arguments[0],
                    &arguments[1..],
                    member,
                    case,
                )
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
        if method == 1 {
            return Ok(anonymous_union::decode_from_body(
                &arguments[0],
                &arguments[1],
                ty,
                result,
                &kinds,
                class,
                self.names,
                &self.types,
            )?
            .kind);
        }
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
            declared_captures: Vec::new(),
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
                    kind: TypedExprKind::Method(Box::new((
                        self.classes.names["Display"],
                        0,
                        ty.clone(),
                    ))),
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
            declared_captures: Vec::new(),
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

/// C17: `BumpArena` resets and drops in O(1) without running per-element destructors and binds
/// returned slice lifetimes only to the arena (`{r}`), so elements must be flat `Copy` values
/// without `Drop` or borrows.
fn validate_bump_arena_element(
    elem: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<(), Diagnostic> {
    if elem.contains_error() {
        return Ok(());
    }
    if elem.is_copy(types) && !elem.needs_drop(types) && !elem.carries_loans(types) {
        return Ok(());
    }
    let reason = if elem.carries_loans(types) {
        "holds borrows"
    } else if elem.needs_drop(types) {
        "owns heap storage or requires Drop"
    } else {
        "is not Copy"
    };
    Err(Diagnostic::of(
        DiagnosticKind::NoInstance,
        format!(
            "BumpArena elements must be flat Copy values without Drop or borrows; {} {reason}",
            elem.display(types)
        ),
        span,
    ))
}

trait SpecializeSink {
    fn templates(&self) -> &[CheckedFunction];
    fn classes(&self) -> &Classes;
    fn names(&self) -> &Names;
    fn interner(&self) -> &TypeInterner;
    fn types(&self) -> &TypeContext<'_>;
    fn scoped_exclusive(&self) -> &BTreeSet<crate::check::CompoundSpanKey>;
    fn drop_cache(&self) -> &DropCache;
    fn set_current(&mut self, origin: FunctionOrigin);
    fn record_callee(&mut self, callee: usize);
    fn request(&mut self, id: usize, types: Vec<Type>, span: Span) -> Result<usize, Diagnostic>;
    fn borrowed_arithmetic_adapter(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic>;
    fn intrinsic_function(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic>;
    fn quoted_display_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic>;
    fn string_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic>;
    fn dyn_of(&mut self, instance: &BuiltinInstance, span: Span) -> Result<(), Diagnostic>;
}

struct SeqSink<'a, 'b> {
    specializer: &'b mut Specializer<'a>,
    callees: BTreeSet<usize>,
}

impl SpecializeSink for SeqSink<'_, '_> {
    fn templates(&self) -> &[CheckedFunction] {
        &self.specializer.templates
    }

    fn classes(&self) -> &Classes {
        self.specializer.classes
    }

    fn names(&self) -> &Names {
        self.specializer.names
    }

    fn interner(&self) -> &TypeInterner {
        self.specializer.interner
    }

    fn types(&self) -> &TypeContext<'_> {
        &self.specializer.types
    }

    fn scoped_exclusive(&self) -> &BTreeSet<crate::check::CompoundSpanKey> {
        self.specializer.scoped_exclusive
    }

    fn drop_cache(&self) -> &DropCache {
        &self.specializer.drop_cache
    }

    fn set_current(&mut self, origin: FunctionOrigin) {
        self.specializer.current = origin;
    }

    fn record_callee(&mut self, callee: usize) {
        self.callees.insert(callee);
    }

    fn request(&mut self, id: usize, types: Vec<Type>, span: Span) -> Result<usize, Diagnostic> {
        self.specializer.request(id, types, span)
    }

    fn borrowed_arithmetic_adapter(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        self.specializer.borrowed_arithmetic_adapter(
            class,
            method,
            ty,
            target_template,
            target_args,
            span,
        )
    }

    fn intrinsic_function(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        self.specializer.intrinsic_function(class, method, ty, span)
    }

    fn quoted_display_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        self.specializer.quoted_display_function(ty, span)
    }

    fn string_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        self.specializer.string_function(ty, span)
    }

    fn dyn_of(&mut self, instance: &BuiltinInstance, span: Span) -> Result<(), Diagnostic> {
        self.specializer.dyn_of(instance, span)
    }
}

enum PendingEvent {
    Request {
        id: usize,
        types: Vec<Type>,
        span: Span,
    },
    BorrowedArithmeticAdapter {
        class: usize,
        method: usize,
        ty: Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    },
    IntrinsicFunction {
        class: usize,
        method: usize,
        ty: Type,
        span: Span,
    },
    QuotedDisplay {
        ty: Type,
        span: Span,
    },
    ToString {
        ty: Type,
        span: Span,
    },
    DynUpcast {
        source: DynType,
        target: DynType,
    },
    DynOf {
        instance: BuiltinInstance,
        span: Span,
    },
}

struct ParallelOutcome {
    origin: FunctionOrigin,
    events: Vec<PendingEvent>,
    callees: BTreeSet<usize>,
    result: Result<(CheckedFunction, DropCollector), Diagnostic>,
}

#[derive(Default)]
struct BatchLimitTracker {
    new_requests: BTreeSet<(usize, Vec<Type>)>,
    new_adapters: BTreeSet<(usize, usize, Type)>,
    new_intrinsics: BTreeSet<(usize, usize, Type)>,
    new_quoted: BTreeSet<Type>,
    new_to_strings: BTreeSet<Type>,
    added_count: usize,
    saw_dyn_of: bool,
}

impl BatchLimitTracker {
    /// Returns `true` when replaying `events` at `instance` is guaranteed to fail with a
    /// specialization-limit or lineage-growth diagnostic, allowing `ordered_for_each` to stop
    /// scheduling later frontier chunks immediately.
    fn exceeds_limits(
        &mut self,
        specializer: &Specializer<'_>,
        instance: usize,
        events: &[PendingEvent],
    ) -> bool {
        let ceiling = specializer.base_count + specializer.limits.total;
        for event in events {
            match event {
                PendingEvent::Request { id, types, .. } => {
                    let key = (*id, types.clone());
                    if !specializer.keys.contains_key(&key) && self.new_requests.insert(key) {
                        if !self.saw_dyn_of {
                            let size = types
                                .iter()
                                .map(|ty| type_size(ty).unwrap_or(usize::MAX))
                                .fold(0, usize::saturating_add);
                            let mut growth = 0;
                            let mut ancestor = Some(instance);
                            for _ in 0..MAX_LINEAGE_WALK {
                                let Some(index) = ancestor else {
                                    break;
                                };
                                let (parent, ancestor_size) = specializer.lineage[index];
                                growth += usize::from(
                                    specializer.requests[index].0 == *id && ancestor_size < size,
                                );
                                ancestor = parent;
                            }
                            if growth > specializer.limits.depth {
                                return true;
                            }
                        }
                        self.added_count += 1;
                    }
                }
                PendingEvent::BorrowedArithmeticAdapter {
                    class, method, ty, ..
                } => {
                    let key = (*class, *method, ty.clone());
                    if !specializer.arithmetic_adapters.contains_key(&key)
                        && self.new_adapters.insert(key)
                    {
                        self.added_count += 1;
                    }
                }
                PendingEvent::IntrinsicFunction {
                    class, method, ty, ..
                } => {
                    let key = (*class, *method, ty.clone());
                    if !specializer.intrinsics.contains_key(&key) && self.new_intrinsics.insert(key)
                    {
                        self.added_count += 1;
                    }
                }
                PendingEvent::QuotedDisplay { ty, .. } => {
                    if !specializer.quoted_displays.contains_key(ty)
                        && self.new_quoted.insert(ty.clone())
                    {
                        self.added_count += 1;
                    }
                }
                PendingEvent::ToString { ty, .. } => {
                    if !specializer.to_strings.contains_key(ty)
                        && self.new_to_strings.insert(ty.clone())
                    {
                        self.added_count += 1;
                    }
                }
                PendingEvent::DynUpcast { .. } => {}
                PendingEvent::DynOf { .. } => {
                    self.saw_dyn_of = true;
                }
            }
            if specializer.requests.len() + self.added_count > ceiling {
                return true;
            }
        }
        false
    }
}

struct ParallelSink<'a, 'b> {
    snapshot: &'b Specializer<'a>,
    current: FunctionOrigin,
    events: Vec<PendingEvent>,
    placeholder_count: usize,
    local_requests: BTreeMap<(usize, Vec<Type>), usize>,
    local_arithmetic_adapters: BTreeMap<(usize, usize, Type), usize>,
    local_intrinsics: BTreeMap<(usize, usize, Type), usize>,
    local_quoted_displays: BTreeMap<Type, usize>,
    local_to_strings: BTreeMap<Type, usize>,
    local_upcasts: BTreeSet<(DynType, DynType)>,
    local_vtables: BTreeSet<(DynType, Type)>,
    callees: BTreeSet<usize>,
}

impl<'a, 'b> ParallelSink<'a, 'b> {
    fn new(snapshot: &'b Specializer<'a>, current: FunctionOrigin) -> Self {
        Self {
            snapshot,
            current,
            events: Vec::new(),
            placeholder_count: 0,
            local_requests: BTreeMap::new(),
            local_arithmetic_adapters: BTreeMap::new(),
            local_intrinsics: BTreeMap::new(),
            local_quoted_displays: BTreeMap::new(),
            local_to_strings: BTreeMap::new(),
            local_upcasts: BTreeSet::new(),
            local_vtables: BTreeSet::new(),
            callees: BTreeSet::new(),
        }
    }

    fn push_id_event(&mut self, event: PendingEvent) -> usize {
        let index = self.placeholder_count;
        self.placeholder_count += 1;
        self.events.push(event);
        LOCAL_PLACEHOLDER_BIT | index
    }
}

impl SpecializeSink for ParallelSink<'_, '_> {
    fn templates(&self) -> &[CheckedFunction] {
        &self.snapshot.templates
    }

    fn classes(&self) -> &Classes {
        self.snapshot.classes
    }

    fn names(&self) -> &Names {
        self.snapshot.names
    }

    fn interner(&self) -> &TypeInterner {
        self.snapshot.interner
    }

    fn types(&self) -> &TypeContext<'_> {
        &self.snapshot.types
    }

    fn scoped_exclusive(&self) -> &BTreeSet<crate::check::CompoundSpanKey> {
        self.snapshot.scoped_exclusive
    }

    fn drop_cache(&self) -> &DropCache {
        &self.snapshot.drop_cache
    }

    fn set_current(&mut self, origin: FunctionOrigin) {
        self.current = origin;
    }

    fn record_callee(&mut self, callee: usize) {
        self.callees.insert(callee);
    }

    fn request(&mut self, id: usize, types: Vec<Type>, span: Span) -> Result<usize, Diagnostic> {
        for ty in &types {
            bounded_type(ty, span)?;
            require_concrete(ty, span)?;
        }
        let types = canonicalize_newtype_request_args(
            id,
            types,
            &self.snapshot.templates[id],
            self.snapshot.classes,
            self.snapshot.names,
            &self.snapshot.types,
        );
        let key = (id, types);
        if let Some(&spec_id) = self.snapshot.keys.get(&key) {
            return Ok(spec_id);
        }
        if let Some(&placeholder) = self.local_requests.get(&key) {
            return Ok(placeholder);
        }
        let placeholder = self.push_id_event(PendingEvent::Request {
            id: key.0,
            types: key.1.clone(),
            span,
        });
        self.local_requests.insert(key, placeholder);
        Ok(placeholder)
    }

    fn borrowed_arithmetic_adapter(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(&tpl_id) = self.snapshot.arithmetic_adapters.get(&key) {
            return Ok(self.snapshot.keys[&(tpl_id, Vec::new())]);
        }
        if let Some(&placeholder) = self.local_arithmetic_adapters.get(&key) {
            return Ok(placeholder);
        }
        let _ = self.snapshot.classes.declarations[class].methods[method].signature(span)?;
        let placeholder = self.push_id_event(PendingEvent::BorrowedArithmeticAdapter {
            class,
            method,
            ty: ty.clone(),
            target_template,
            target_args,
            span,
        });
        self.local_arithmetic_adapters.insert(key, placeholder);
        Ok(placeholder)
    }

    fn intrinsic_function(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(&tpl_id) = self.snapshot.intrinsics.get(&key) {
            return Ok(self.snapshot.keys[&(tpl_id, Vec::new())]);
        }
        if let Some(&placeholder) = self.local_intrinsics.get(&key) {
            return Ok(placeholder);
        }
        let _ = self.snapshot.classes.declarations[class].methods[method].signature(span)?;
        let placeholder = self.push_id_event(PendingEvent::IntrinsicFunction {
            class,
            method,
            ty: ty.clone(),
            span,
        });
        self.local_intrinsics.insert(key, placeholder);
        Ok(placeholder)
    }

    fn quoted_display_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        if let Some(&tpl_id) = self.snapshot.quoted_displays.get(ty) {
            return Ok(self.snapshot.keys[&(tpl_id, Vec::new())]);
        }
        if let Some(&placeholder) = self.local_quoted_displays.get(ty) {
            return Ok(placeholder);
        }
        let placeholder = self.push_id_event(PendingEvent::QuotedDisplay {
            ty: ty.clone(),
            span,
        });
        self.local_quoted_displays.insert(ty.clone(), placeholder);
        Ok(placeholder)
    }

    fn string_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        if let Some(&tpl_id) = self.snapshot.to_strings.get(ty) {
            return Ok(self.snapshot.keys[&(tpl_id, Vec::new())]);
        }
        if let Some(&placeholder) = self.local_to_strings.get(ty) {
            return Ok(placeholder);
        }
        let placeholder = self.push_id_event(PendingEvent::ToString {
            ty: ty.clone(),
            span,
        });
        self.local_to_strings.insert(ty.clone(), placeholder);
        Ok(placeholder)
    }

    fn dyn_of(&mut self, instance: &BuiltinInstance, span: Span) -> Result<(), Diagnostic> {
        let [value, Type::Dyn(target)] = instance.types.as_slice() else {
            unreachable!("Dyn.of stores a value in a dyn type")
        };
        let key = target.vtable_key();
        if !target.borrowed && value.carries_loans(&self.snapshot.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsBorrowWithoutRegion,
                format!(
                    "a dyn value without a region cannot hold borrowed data, and {} holds borrows; store an owned value, or name a region, as in 'dyn Shapes.Shape {{r}}'",
                    value.display(&self.snapshot.types)
                ),
                span,
            ));
        }
        if let Type::Dyn(source) = value
            && self.snapshot.classes.upcasts(source, target)
        {
            let source = source.vtable_key();
            if source != key
                && !self
                    .snapshot
                    .upcasts
                    .contains(&(source.clone(), key.clone()))
                && self.local_upcasts.insert((source.clone(), key.clone()))
            {
                self.events.push(PendingEvent::DynUpcast {
                    source,
                    target: key,
                });
            }
            return Ok(());
        }
        if value.reaches_exclusive(&self.snapshot.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsExclusiveBorrow,
                format!(
                    "a dyn value cannot hold exclusive borrows, and {} holds one; store an owned value",
                    value.display(&self.snapshot.types)
                ),
                span,
            ));
        }
        let vtable_key = (key.clone(), value.clone());
        if self.snapshot.vtables.contains_key(&vtable_key)
            || self.local_vtables.contains(&vtable_key)
        {
            return Ok(());
        }
        self.local_vtables.insert(vtable_key);
        self.events.push(PendingEvent::DynOf {
            instance: instance.clone(),
            span,
        });
        Ok(())
    }
}

fn replay_events(
    specializer: &mut Specializer<'_>,
    events: Vec<PendingEvent>,
) -> Result<Vec<usize>, Diagnostic> {
    let mut resolved = Vec::new();
    for event in events {
        match event {
            PendingEvent::Request { id, types, span } => {
                resolved.push(specializer.request(id, types, span)?);
            }
            PendingEvent::BorrowedArithmeticAdapter {
                class,
                method,
                ty,
                target_template,
                target_args,
                span,
            } => {
                resolved.push(specializer.borrowed_arithmetic_adapter(
                    class,
                    method,
                    &ty,
                    target_template,
                    target_args,
                    span,
                )?);
            }
            PendingEvent::IntrinsicFunction {
                class,
                method,
                ty,
                span,
            } => {
                resolved.push(specializer.intrinsic_function(class, method, &ty, span)?);
            }
            PendingEvent::QuotedDisplay { ty, span } => {
                resolved.push(specializer.quoted_display_function(&ty, span)?);
            }
            PendingEvent::ToString { ty, span } => {
                resolved.push(specializer.string_function(&ty, span)?);
            }
            PendingEvent::DynUpcast { source, target } => {
                specializer.upcasts.insert((source, target));
            }
            PendingEvent::DynOf { instance, span } => {
                specializer.dyn_of(&instance, span)?;
            }
        }
    }
    Ok(resolved)
}

fn patch_placeholders(expression: &mut TypedExpr, resolved: &[usize]) {
    if let TypedExprKind::Function(FunctionRef::User(id)) = &mut expression.kind
        && (*id & LOCAL_PLACEHOLDER_BIT) != 0
    {
        *id = resolved[*id & !LOCAL_PLACEHOLDER_BIT];
    }
    let _ = expression.try_for_each_child_mut(&mut |child| {
        patch_placeholders(child, resolved);
        Ok(())
    });
}

fn resolve_member_target(
    names: &Names,
    templates: &[CheckedFunction],
    types_ctx: &TypeContext<'_>,
    member: &MemberConstraint,
) -> Result<(usize, Vec<Type>), Diagnostic> {
    let id = names.member_function(
        &member.module,
        &member.receiver,
        &member.name,
        types_ctx,
        member.span,
    )?;
    let Some(expected) = &member.signature else {
        return Ok((id, Vec::new()));
    };
    let target = &templates[id];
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
    inference.unify(&actual, expected, types_ctx, member.span)?;
    let types: Vec<_> = types.iter().map(|ty| inference.resolve(ty)).collect();
    for ty in &types {
        require_concrete(ty, member.span)?;
    }
    Ok((id, types))
}

#[derive(Debug)]
pub(in crate::check) struct DropNode {
    pub(in crate::check) own: Box<[Type]>,
    pub(in crate::check) children: Box<[Arc<DropNode>]>,
}

pub(in crate::check) type DropCache = RwLock<BTreeMap<Type, Option<Arc<DropNode>>>>;

#[derive(Default)]
struct DropCollector {
    seen_nodes: BTreeSet<usize>,
    roots: Vec<Arc<DropNode>>,
}

impl DropCollector {
    #[inline]
    fn record_with_cache(
        &mut self,
        ty: &Type,
        types: &TypeContext<'_>,
        drop_cache: &DropCache,
        interner: &TypeInterner,
        worker_cache: &mut ThreadSpecCache,
    ) {
        if TypeId::try_primitive(ty).is_some() || !may_hold_drop_component(ty) {
            return;
        }
        let id = worker_cache.intern(interner, ty);
        let node = if let Some(cached) = worker_cache.drops.get(&id) {
            cached.clone()
        } else {
            let resolved = resolve_cached_drop_node(ty, types, drop_cache);
            worker_cache.drops.insert(id, resolved.clone());
            resolved
        };
        if let Some(node) = node
            && self.seen_nodes.insert(Arc::as_ptr(&node) as usize)
        {
            self.roots.push(node);
        }
    }

    fn drain_into(
        self,
        emitted_nodes: &mut BTreeSet<usize>,
        emitted_types: &mut BTreeSet<Type>,
        found: &mut BTreeSet<Type>,
    ) {
        let mut stack = self.roots;
        while let Some(node) = stack.pop() {
            if !emitted_nodes.insert(Arc::as_ptr(&node) as usize) {
                continue;
            }
            for ty in &node.own {
                if emitted_types.insert(ty.clone()) {
                    found.insert(ty.clone());
                }
            }
            for child in &node.children {
                stack.push(Arc::clone(child));
            }
        }
    }
}

fn owned_drop_children(ty: &Type, types: &TypeContext<'_>) -> Vec<Type> {
    let mut out = Vec::new();
    match ty {
        Type::Record(id, arguments) => {
            for field in types.record_fields(*id, arguments) {
                if may_hold_drop_component(&field) {
                    out.push(field);
                }
            }
        }
        Type::Union(id, arguments) => {
            for payload in types.union_payloads(*id, arguments).into_iter().flatten() {
                if may_hold_drop_component(&payload) {
                    out.push(payload);
                }
            }
        }
        Type::Tuple(elements) => {
            for elem in elements {
                if may_hold_drop_component(elem) {
                    out.push(elem.clone());
                }
            }
        }
        Type::FixedArray(element, _)
        | Type::Array(element)
        | Type::List(element)
        | Type::Vec(element)
        | Type::Once(element)
            if may_hold_drop_component(element) =>
        {
            out.push((**element).clone());
        }
        // The last strong pointer drops the shared value (C10).
        Type::Shared(element, kind) if !kind.weak() && may_hold_drop_component(element) => {
            out.push((**element).clone());
        }
        _ => {}
    }
    out
}

/// Computes and memoizes the `DropNode` DAG for `ty` and every uncached owned descendant it
/// reaches using iterative Tarjan SCC. Types with no transitive `Drop` components cache `None`,
/// non-`Drop` wrappers with a single non-empty child reuse that child's `Arc<DropNode>` directly,
/// and multi-child or `Drop`-implementing SCCs store only their own `Drop` types plus child `Arc`
/// edges so cache memory stays `O(V + E)` rather than `O(N * M)`.
pub(in crate::check) fn resolve_cached_drop_node(
    ty: &Type,
    types: &TypeContext<'_>,
    cache: &DropCache,
) -> Option<Arc<DropNode>> {
    if !may_hold_drop_component(ty) {
        return None;
    }
    if let Some(cached) = cache
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(ty)
        .cloned()
    {
        return cached;
    }

    struct PoppedScc {
        members: Vec<Type>,
        own_drops: Vec<Type>,
        external_children: Vec<Type>,
    }

    let mut local_resolved: BTreeSet<Type> = BTreeSet::new();
    let is_resolved = |candidate: &Type, resolved: &BTreeSet<Type>| -> bool {
        resolved.contains(candidate)
            || cache
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(candidate)
    };

    let mut nodes: Vec<Type> = Vec::new();
    let mut node_ids: BTreeMap<Type, usize> = BTreeMap::new();
    let mut index_of: Vec<usize> = Vec::new();
    let mut lowlink: Vec<usize> = Vec::new();
    let mut on_stack: Vec<bool> = Vec::new();
    let mut parent_of: Vec<Option<usize>> = Vec::new();
    let mut children_of: Vec<Vec<Type>> = Vec::new();
    let mut scc_stack: Vec<usize> = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut popped_sccs: Vec<PoppedScc> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    let push_node = |node_ty: Type,
                     parent: Option<usize>,
                     nodes: &mut Vec<Type>,
                     node_ids: &mut BTreeMap<Type, usize>,
                     index_of: &mut Vec<usize>,
                     lowlink: &mut Vec<usize>,
                     on_stack: &mut Vec<bool>,
                     parent_of: &mut Vec<Option<usize>>,
                     children_of: &mut Vec<Vec<Type>>,
                     scc_stack: &mut Vec<usize>,
                     call_stack: &mut Vec<(usize, usize)>| {
        let id = nodes.len();
        let children = owned_drop_children(&node_ty, types);
        node_ids.insert(node_ty.clone(), id);
        nodes.push(node_ty);
        index_of.push(id);
        lowlink.push(id);
        on_stack.push(true);
        parent_of.push(parent);
        children_of.push(children);
        scc_stack.push(id);
        call_stack.push((id, 0));
    };

    push_node(
        ty.clone(),
        None,
        &mut nodes,
        &mut node_ids,
        &mut index_of,
        &mut lowlink,
        &mut on_stack,
        &mut parent_of,
        &mut children_of,
        &mut scc_stack,
        &mut call_stack,
    );

    while let Some((u, child_pos)) = call_stack.pop() {
        if child_pos < children_of[u].len() {
            call_stack.push((u, child_pos + 1));
            let child_ty = children_of[u][child_pos].clone();
            if is_resolved(&child_ty, &local_resolved) {
                continue;
            }
            if let Some(&v) = node_ids.get(&child_ty) {
                if on_stack[v] {
                    lowlink[u] = lowlink[u].min(index_of[v]);
                }
            } else {
                push_node(
                    child_ty,
                    Some(u),
                    &mut nodes,
                    &mut node_ids,
                    &mut index_of,
                    &mut lowlink,
                    &mut on_stack,
                    &mut parent_of,
                    &mut children_of,
                    &mut scc_stack,
                    &mut call_stack,
                );
            }
        } else {
            if lowlink[u] == index_of[u] {
                let mut component = Vec::new();
                while let Some(w) = scc_stack.pop() {
                    on_stack[w] = false;
                    component.push(w);
                    if w == u {
                        break;
                    }
                }
                let member_set: BTreeSet<Type> =
                    component.iter().map(|&w| nodes[w].clone()).collect();
                let mut own_drops = BTreeSet::new();
                let mut external_children = BTreeSet::new();
                for &w in &component {
                    if nodes[w].has_user_drop(types) {
                        own_drops.insert(nodes[w].clone());
                    }
                    for child_ty in &children_of[w] {
                        if !member_set.contains(child_ty) {
                            external_children.insert(child_ty.clone());
                        }
                    }
                }
                for member_ty in &member_set {
                    local_resolved.insert(member_ty.clone());
                }
                popped_sccs.push(PoppedScc {
                    members: member_set.into_iter().collect(),
                    own_drops: own_drops.into_iter().collect(),
                    external_children: external_children.into_iter().collect(),
                });
            }
            if let Some(p) = parent_of[u] {
                lowlink[p] = lowlink[p].min(lowlink[u]);
            }
        }
    }

    let mut guard = cache.write().unwrap_or_else(PoisonError::into_inner);
    for scc in popped_sccs {
        if scc.members.iter().all(|member| guard.contains_key(member)) {
            continue;
        }
        let mut child_nodes: Vec<Arc<DropNode>> = Vec::new();
        if scc.external_children.len() <= 1 {
            if let Some(child_ty) = scc.external_children.first()
                && let Some(Some(child_arc)) = guard.get(child_ty)
            {
                child_nodes.push(Arc::clone(child_arc));
            }
        } else {
            let mut seen_ptrs =
                std::collections::HashSet::with_capacity(scc.external_children.len());
            for child_ty in &scc.external_children {
                if let Some(Some(child_arc)) = guard.get(child_ty)
                    && seen_ptrs.insert(Arc::as_ptr(child_arc) as usize)
                {
                    child_nodes.push(Arc::clone(child_arc));
                }
            }
        }
        let node = if scc.own_drops.is_empty() && child_nodes.is_empty() {
            None
        } else if scc.own_drops.is_empty() && child_nodes.len() == 1 {
            Some(child_nodes.pop().unwrap())
        } else {
            Some(Arc::new(DropNode {
                own: scc.own_drops.into_boxed_slice(),
                children: child_nodes.into_boxed_slice(),
            }))
        };
        for member_ty in scc.members {
            guard.entry(member_ty).or_insert_with(|| node.clone());
        }
    }
    guard.get(ty).cloned().flatten()
}

fn instantiate_body(
    mut function: CheckedFunction,
    types: &[Type],
    instance: usize,
    collect_drops: bool,
    sink: &mut impl SpecializeSink,
) -> Result<(CheckedFunction, DropCollector), Diagnostic> {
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
        let inline = function.origin.inline;
        let cold = function.origin.cold;
        let pure = function.origin.pure;
        // A20: an instance is checked against the attributes of its declaration.
        let asserts = function.origin.asserts;
        let index_method = function.origin.index_method;
        let arithmetic_method = function.origin.arithmetic_method;
        let const_generic = function.origin.const_generic;
        function.origin = function.origin.generated(instance);
        function.origin.cpu = cpu;
        function.origin.inline = inline;
        function.origin.cold = cold;
        function.origin.pure = pure;
        function.origin.asserts = asserts;
        function.origin.index_method = index_method;
        function.origin.arithmetic_method = arithmetic_method;
        function.origin.const_generic = const_generic;
    }
    for constraint in &function.constraints {
        sink.classes().validate(
            &Constraint {
                class: constraint.class,
                ty: substitute(&constraint.ty, &substitutions),
                span: constraint.span,
            },
            sink.types(),
        )?;
    }
    for member in &function.members {
        let member = member.substituted(&substitutions, member.span);
        resolve_member_target(sink.names(), sink.templates(), sink.types(), &member)?;
    }
    if !substitutions.is_empty() {
        for parameter in &mut function.parameters {
            substitute_in_place(&mut parameter.ty, &substitutions);
        }
        for param_ty in &mut function.signature.parameters {
            substitute_in_place(param_ty, &substitutions);
        }
        substitute_in_place(&mut function.signature.result, &substitutions);
    }
    let types_ctx = *sink.types();
    let interner = sink.interner();
    let validate_cached =
        |ty: &Type, span: Span, worker_cache: &mut ThreadSpecCache| -> Result<(), Diagnostic> {
            if TypeId::try_primitive(ty).is_some() {
                return Ok(());
            }
            let id = worker_cache.intern(interner, ty);
            if worker_cache.types.validated.contains(&id) {
                return Ok(());
            }
            bounded_type(ty, span)?;
            require_concrete(ty, span)?;
            validate_size(ty, &types_ctx, span)?;
            worker_cache.types.validated.insert(id);
            Ok(())
        };
    let mut has_type_function = false;
    let mut needs_captures = false;
    THREAD_SPEC_CACHE.with(|cell| -> Result<(), Diagnostic> {
        let mut worker_cache = cell.borrow_mut();
        worker_cache.sync_interner(interner);
        let sig_ty = function.signature.as_type();
        bounded_type(&sig_ty, function.span)?;
        validate_size(&sig_ty, &types_ctx, function.span)?;
        if function.origin.const_generic && !substitutions.is_empty() {
            substitute_and_prune_const(&mut function.body, &substitutions, false);
        }
        let has_subs = !substitutions.is_empty();
        walk(&mut function.body, &mut |expression| {
            if has_subs && TypeId::try_primitive(&expression.ty).is_none() {
                substitute_in_place(&mut expression.ty, &substitutions);
            }
            validate_cached(&expression.ty, expression.span, &mut worker_cache)?;
            match &expression.kind {
                TypedExprKind::TypeFunction(..) => has_type_function = true,
                TypedExprKind::Lambda(..) => needs_captures = true,
                TypedExprKind::Function(FunctionRef::Builtin(instance))
                    if matches!(instance.builtin, Builtin::OwnedCall | Builtin::SeqState) =>
                {
                    needs_captures = true;
                }
                TypedExprKind::Call(..)
                    if matches!(expression.ty, Type::Function(..) | Type::Once(..)) =>
                {
                    needs_captures = true;
                }
                _ => {}
            }
            match &mut expression.kind {
                TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                    for ty in &mut instance.types {
                        if has_subs && TypeId::try_primitive(ty).is_none() {
                            substitute_in_place(ty, &substitutions);
                        }
                        validate_cached(ty, expression.span, &mut worker_cache)?;
                    }
                }
                TypedExprKind::GenericFunction(_, types) => {
                    for ty in types {
                        if has_subs && TypeId::try_primitive(ty).is_none() {
                            substitute_in_place(ty, &substitutions);
                        }
                        validate_cached(ty, expression.span, &mut worker_cache)?;
                    }
                }
                TypedExprKind::CaseConstructor { args, .. } => {
                    for ty in args.iter_mut() {
                        if has_subs && TypeId::try_primitive(ty).is_none() {
                            substitute_in_place(ty, &substitutions);
                        }
                        validate_cached(ty, expression.span, &mut worker_cache)?;
                    }
                }
                TypedExprKind::Method(m) => {
                    let ty = &mut m.2;
                    if has_subs && TypeId::try_primitive(ty).is_none() {
                        substitute_in_place(ty, &substitutions);
                    }
                    validate_cached(ty, expression.span, &mut worker_cache)?;
                }
                TypedExprKind::TypeFunction(tf) => {
                    let ty = &mut tf.receiver;
                    if has_subs && TypeId::try_primitive(ty).is_none() {
                        substitute_in_place(ty, &substitutions);
                    }
                    validate_cached(ty, expression.span, &mut worker_cache)?;
                }
                TypedExprKind::ConstParam(ty) => {
                    if has_subs && TypeId::try_primitive(ty).is_none() {
                        substitute_in_place(ty, &substitutions);
                    }
                    validate_cached(ty, expression.span, &mut worker_cache)?;
                }
                TypedExprKind::Block { bindings, .. } => {
                    for (local, _) in bindings {
                        if has_subs && TypeId::try_primitive(&local.ty).is_none() {
                            substitute_in_place(&mut local.ty, &substitutions);
                        }
                        validate_cached(&local.ty, local.span, &mut worker_cache)?;
                    }
                }
                TypedExprKind::ForRange(fr) => {
                    if has_subs && TypeId::try_primitive(&fr.local.ty).is_none() {
                        substitute_in_place(&mut fr.local.ty, &substitutions);
                    }
                    validate_cached(&fr.local.ty, fr.local.span, &mut worker_cache)?;
                }
                TypedExprKind::ForEach(fe) => {
                    if has_subs && TypeId::try_primitive(&fe.owner.ty).is_none() {
                        substitute_in_place(&mut fe.owner.ty, &substitutions);
                    }
                    validate_cached(&fe.owner.ty, fe.owner.span, &mut worker_cache)?;
                    if has_subs && TypeId::try_primitive(&fe.local.ty).is_none() {
                        substitute_in_place(&mut fe.local.ty, &substitutions);
                    }
                    validate_cached(&fe.local.ty, fe.local.span, &mut worker_cache)?;
                }
                TypedExprKind::Match(m) => {
                    if has_subs && TypeId::try_primitive(&m.local.ty).is_none() {
                        substitute_in_place(&mut m.local.ty, &substitutions);
                    }
                    validate_cached(&m.local.ty, m.local.span, &mut worker_cache)?;
                    for arm in &mut m.arms {
                        for alternative in &mut arm.alternatives {
                            for step in &mut alternative.steps {
                                if let PatternStep::Bind(local, _) = step {
                                    if has_subs && TypeId::try_primitive(&local.ty).is_none() {
                                        substitute_in_place(&mut local.ty, &substitutions);
                                    }
                                    validate_cached(&local.ty, local.span, &mut worker_cache)?;
                                }
                            }
                            for (local, _) in &mut alternative.bindings {
                                if has_subs && TypeId::try_primitive(&local.ty).is_none() {
                                    substitute_in_place(&mut local.ty, &substitutions);
                                }
                                validate_cached(&local.ty, local.span, &mut worker_cache)?;
                            }
                        }
                    }
                }
                TypedExprKind::Lambda(lam) => {
                    for local in lam
                        .parameters
                        .iter_mut()
                        .chain(&mut lam.captures)
                        .chain(&mut lam.recursive)
                    {
                        if has_subs && TypeId::try_primitive(&local.ty).is_none() {
                            substitute_in_place(&mut local.ty, &substitutions);
                        }
                        validate_cached(&local.ty, local.span, &mut worker_cache)?;
                    }
                }
                TypedExprKind::SelectWait(wait) => {
                    for arm in &mut wait.arms {
                        if has_subs && TypeId::try_primitive(&arm.item).is_none() {
                            substitute_in_place(&mut arm.item, &substitutions);
                        }
                        validate_cached(&arm.item, expression.span, &mut worker_cache)?;
                    }
                }
                _ => {}
            }
            Ok(())
        })
    })?;
    if has_type_function {
        walk(&mut function.body, &mut |expression| {
            if let TypedExprKind::TypeFunction(tf) = &expression.kind {
                let member = MemberConstraint {
                    receiver: tf.receiver.clone(),
                    name: tf.name.clone(),
                    module: tf.module.clone(),
                    signature: Some(expression.ty.clone()),
                    declared: false,
                    span: expression.span,
                };
                let (id, types) =
                    resolve_member_target(sink.names(), sink.templates(), &types_ctx, &member)?;
                expression.kind = TypedExprKind::GenericFunction(id, types);
            }
            Ok(())
        })?;
    }
    if needs_captures {
        for (class, ty, span) in captures(
            &mut function.body,
            sink.classes(),
            &types_ctx,
            sink.scoped_exclusive(),
            |id| sink.templates()[id].parameters.len(),
        )? {
            sink.classes().validate(
                &Constraint {
                    class: sink.classes().names[class],
                    ty,
                    span,
                },
                &types_ctx,
            )?;
        }
    }
    sink.set_current(function.origin.generated(instance));
    lower_tree_with_sink(&mut function.body, sink)?;
    let mut found_drops = DropCollector::default();
    if collect_drops {
        let types_ctx = *sink.types();
        let drop_cache = sink.drop_cache();
        let interner = sink.interner();
        THREAD_SPEC_CACHE.with(|cell| -> Result<(), Diagnostic> {
            let mut worker_cache = cell.borrow_mut();
            worker_cache.sync_interner(interner);
            for parameter in &function.parameters {
                found_drops.record_with_cache(
                    &parameter.ty,
                    &types_ctx,
                    drop_cache,
                    interner,
                    &mut worker_cache,
                );
            }
            found_drops.record_with_cache(
                &function.signature.as_type(),
                &types_ctx,
                drop_cache,
                interner,
                &mut worker_cache,
            );
            expression_types(&mut function.body, &mut |ty, _| {
                found_drops.record_with_cache(
                    ty,
                    &types_ctx,
                    drop_cache,
                    interner,
                    &mut worker_cache,
                );
                Ok(())
            })
        })?;
    }
    function.type_parameters.clear();
    function.constraints.clear();
    function.members.clear();
    Ok((function, found_drops))
}

/// A49: Substitutes `ConstParam` values inside `expr`, folds compile-time `i64`/`bool` expressions
/// (preserving wrapping `i64` arithmetic, shift masking, short-circuiting, and runtime traps), and
/// prunes unreachable branches of `if`, `&&`, `||`, and `while false` before type-bound checks,
/// monomorphization requests, closure lowering, ownership, effect checking, and LLVM emission.
fn substitute_and_prune_const(
    expr: &mut TypedExpr,
    substitutions: &BTreeMap<String, Type>,
    checked_arith: bool,
) {
    substitute_in_place(&mut expr.ty, substitutions);
    match &mut expr.kind {
        TypedExprKind::ConstParam(ty) => {
            substitute_in_place(ty, substitutions);
            if let Some(val) = const_type_expr::concrete_i64(ty) {
                expr.kind = TypedExprKind::Int((val as u64) as u128);
            } else if let Some(b) = const_type_expr::concrete_bool(ty) {
                expr.kind = TypedExprKind::Bool(b);
            }
        }
        TypedExprKind::Checked(inner) => {
            substitute_and_prune_const(inner, substitutions, true);
        }
        TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            substitute_and_prune_const(condition, substitutions, checked_arith);
            if let TypedExprKind::Bool(cond_val) = condition.kind {
                let chosen = if cond_val { then_branch } else { else_branch };
                substitute_and_prune_const(chosen, substitutions, checked_arith);
                let expected_ty = expr.ty.clone();
                let mut taken =
                    std::mem::replace(chosen.as_mut(), TypedExpr::error(Span::default()));
                if taken.ty != expected_ty && expected_ty.function_purity().is_some() {
                    taken = TypedExpr {
                        span: expr.span,
                        kind: TypedExprKind::Cast(Box::new(taken)),
                        ty: expected_ty,
                    };
                } else {
                    taken.ty = expected_ty;
                }
                *expr = taken;
            } else {
                substitute_and_prune_const(then_branch, substitutions, checked_arith);
                substitute_and_prune_const(else_branch, substitutions, checked_arith);
            }
        }
        TypedExprKind::While { condition, body } => {
            substitute_and_prune_const(condition, substitutions, checked_arith);
            if matches!(condition.kind, TypedExprKind::Bool(false)) {
                expr.kind = TypedExprKind::Unit;
                expr.ty = Type::Unit;
            } else {
                substitute_and_prune_const(body, substitutions, checked_arith);
            }
        }
        TypedExprKind::Binary(BinaryOp::And, left, right) => {
            substitute_and_prune_const(left, substitutions, checked_arith);
            if matches!(left.kind, TypedExprKind::Bool(false)) {
                expr.kind = TypedExprKind::Bool(false);
                return;
            }
            if matches!(left.kind, TypedExprKind::Bool(true)) {
                substitute_and_prune_const(right, substitutions, checked_arith);
                *expr = std::mem::replace(right.as_mut(), TypedExpr::error(Span::default()));
                return;
            }
            substitute_and_prune_const(right, substitutions, checked_arith);
            if matches!(right.kind, TypedExprKind::Bool(true)) && expr.ty == Type::Bool {
                *expr = std::mem::replace(left.as_mut(), TypedExpr::error(Span::default()));
            }
        }
        TypedExprKind::Binary(BinaryOp::Or, left, right) => {
            substitute_and_prune_const(left, substitutions, checked_arith);
            if matches!(left.kind, TypedExprKind::Bool(true)) {
                expr.kind = TypedExprKind::Bool(true);
                return;
            }
            if matches!(left.kind, TypedExprKind::Bool(false)) {
                substitute_and_prune_const(right, substitutions, checked_arith);
                *expr = std::mem::replace(right.as_mut(), TypedExpr::error(Span::default()));
                return;
            }
            substitute_and_prune_const(right, substitutions, checked_arith);
            if matches!(right.kind, TypedExprKind::Bool(false)) && expr.ty == Type::Bool {
                *expr = std::mem::replace(left.as_mut(), TypedExpr::error(Span::default()));
            }
        }
        TypedExprKind::Unary(op, inner) => {
            substitute_and_prune_const(inner, substitutions, checked_arith);
            match (*op, &inner.kind) {
                (UnaryOp::Not, TypedExprKind::Bool(b)) => {
                    expr.kind = TypedExprKind::Bool(!*b);
                }
                (UnaryOp::Negate, TypedExprKind::Int(v))
                    if !checked_arith && expr.ty == Type::I64 =>
                {
                    expr.kind = TypedExprKind::Int(((*v as i64).wrapping_neg() as u64) as u128);
                }
                (UnaryOp::Plus, TypedExprKind::Int(v)) if expr.ty == Type::I64 => {
                    expr.kind = TypedExprKind::Int(*v);
                }
                (UnaryOp::BitNot, TypedExprKind::Int(v)) if expr.ty == Type::I64 => {
                    expr.kind = TypedExprKind::Int((!(*v as i64) as u64) as u128);
                }
                _ => {}
            }
        }
        TypedExprKind::Binary(op, left, right) => {
            substitute_and_prune_const(left, substitutions, checked_arith);
            substitute_and_prune_const(right, substitutions, checked_arith);
            if let Some(folded) =
                fold_typed_scalar_binary(*op, left, right, &expr.ty, checked_arith)
            {
                expr.kind = folded;
            }
        }
        TypedExprKind::Length(array) => {
            substitute_and_prune_const(array, substitutions, checked_arith);
            if matches!(
                array.kind,
                TypedExprKind::Local(_) | TypedExprKind::Static(_)
            ) && let Some(n) = array.ty.fixed_length()
            {
                expr.kind = TypedExprKind::Int(n as u128);
            }
        }
        _ => {
            let _ = expr.try_for_each_child_mut(&mut |child| {
                substitute_and_prune_const(child, substitutions, checked_arith);
                Ok(())
            });
        }
    }
}

fn fold_typed_scalar_binary(
    op: BinaryOp,
    left: &TypedExpr,
    right: &TypedExpr,
    result_ty: &Type,
    checked_arith: bool,
) -> Option<TypedExprKind> {
    if let (TypedExprKind::Bool(lb), TypedExprKind::Bool(rb)) = (&left.kind, &right.kind) {
        let res = match op {
            BinaryOp::Equal => *lb == *rb,
            BinaryOp::NotEqual => *lb != *rb,
            BinaryOp::Less => !*lb & *rb,
            BinaryOp::LessEqual => *lb <= *rb,
            BinaryOp::Greater => *lb & !*rb,
            BinaryOp::GreaterEqual => *lb >= *rb,
            _ => return None,
        };
        return Some(TypedExprKind::Bool(res));
    }
    if left.ty != Type::I64 || right.ty != Type::I64 {
        return None;
    }
    let (TypedExprKind::Int(lr), TypedExprKind::Int(rr)) = (&left.kind, &right.kind) else {
        return None;
    };
    let (l, r) = (*lr as i64, *rr as i64);
    if checked_arith
        && matches!(
            op,
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Power
        )
    {
        return None;
    }
    Some(match op {
        BinaryOp::Add if *result_ty == Type::I64 => {
            TypedExprKind::Int((l.wrapping_add(r) as u64) as u128)
        }
        BinaryOp::Subtract if *result_ty == Type::I64 => {
            TypedExprKind::Int((l.wrapping_sub(r) as u64) as u128)
        }
        BinaryOp::Multiply if *result_ty == Type::I64 => {
            TypedExprKind::Int((l.wrapping_mul(r) as u64) as u128)
        }
        BinaryOp::Divide if *result_ty == Type::I64 && r != 0 && !(l == i64::MIN && r == -1) => {
            TypedExprKind::Int(((l / r) as u64) as u128)
        }
        BinaryOp::Remainder if *result_ty == Type::I64 && r != 0 && !(l == i64::MIN && r == -1) => {
            TypedExprKind::Int(((l % r) as u64) as u128)
        }
        BinaryOp::Power if *result_ty == Type::I64 && r >= 0 => {
            let (mut base, mut exp, mut prod) = (l, r as u64, 1i64);
            while exp != 0 {
                if exp & 1 == 1 {
                    prod = prod.wrapping_mul(base);
                }
                exp >>= 1;
                base = base.wrapping_mul(base);
            }
            TypedExprKind::Int((prod as u64) as u128)
        }
        BinaryOp::BitAnd if *result_ty == Type::I64 => TypedExprKind::Int(((l & r) as u64) as u128),
        BinaryOp::BitOr if *result_ty == Type::I64 => TypedExprKind::Int(((l | r) as u64) as u128),
        BinaryOp::BitXor if *result_ty == Type::I64 => TypedExprKind::Int(((l ^ r) as u64) as u128),
        BinaryOp::ShiftLeft if *result_ty == Type::I64 => {
            TypedExprKind::Int((l.wrapping_shl((r as u32) & 63) as u64) as u128)
        }
        BinaryOp::ShiftRight if *result_ty == Type::I64 => {
            TypedExprKind::Int((l.wrapping_shr((r as u32) & 63) as u64) as u128)
        }
        BinaryOp::ShiftRightUnsigned if *result_ty == Type::I64 => {
            TypedExprKind::Int(((l as u64).wrapping_shr((r as u32) & 63)) as u128)
        }
        BinaryOp::Equal => TypedExprKind::Bool(l == r),
        BinaryOp::NotEqual => TypedExprKind::Bool(l != r),
        BinaryOp::Less => TypedExprKind::Bool(l < r),
        BinaryOp::LessEqual => TypedExprKind::Bool(l <= r),
        BinaryOp::Greater => TypedExprKind::Bool(l > r),
        BinaryOp::GreaterEqual => TypedExprKind::Bool(l >= r),
        _ => return None,
    })
}

fn lower_tree_with_sink(
    expression: &mut TypedExpr,
    sink: &mut impl SpecializeSink,
) -> Result<(), Diagnostic> {
    // NC03 (D1-A): a direct full-argument call such as `Add.add a b` on a non-intrinsic type
    // borrows its operands directly via `operator_call`, matching `a + b` without a value
    // adapter wrapper or moving `a` and `b`.
    if let TypedExprKind::Call(callee, arguments) = &mut expression.kind
        && let TypedExprKind::Method(m) = &callee.kind
        && let (class, method, ty) = m.as_ref()
        && borrowed_arithmetic_class(&sink.classes().declarations[*class].name)
        && !sink.classes().intrinsic(*class, ty, sink.types())
        && arguments.len()
            == sink.classes().declarations[*class].methods[*method]
                .signature(expression.span)?
                .parameters
                .len()
    {
        let class = *class;
        let method = *method;
        let ty = ty.clone();
        for argument in arguments.iter_mut() {
            lower_tree_with_sink(argument, sink)?;
        }
        let args = std::mem::take(arguments);
        expression.kind = operator_call_with_sink(sink, class, method, &ty, args, expression.span)?;
        return Ok(());
    }
    if matches!(
        &expression.kind,
        TypedExprKind::Unary(UnaryOp::Negate, operand)
            if matches!(operand.kind, TypedExprKind::GenericFloat(_))
    ) {
        return lower_node_with_sink(expression, sink);
    }
    expression.try_for_each_child_mut(&mut |child| lower_tree_with_sink(child, sink))?;
    lower_node_with_sink(expression, sink)
}

fn lower_node_with_sink(
    expression: &mut TypedExpr,
    sink: &mut impl SpecializeSink,
) -> Result<(), Diagnostic> {
    use TypedExprKind::*;
    let replacement = match &expression.kind {
        Function(FunctionRef::User(id)) => {
            let spec_id = sink.request(*id, Vec::new(), expression.span)?;
            sink.record_callee(spec_id);
            Some(Function(FunctionRef::User(spec_id)))
        }
        GenericFunction(id, types) => {
            let template = &sink.templates()[*id];
            if !template.declared_captures.is_empty() {
                let substitutions: BTreeMap<_, _> = template
                    .type_parameters
                    .iter()
                    .cloned()
                    .zip(types.iter().cloned())
                    .collect();
                for constraint in &template.declared_captures {
                    sink.classes().validate_if_capture_required(
                        constraint.class,
                        &substitute(&constraint.ty, &substitutions),
                        expression.span,
                        sink.types(),
                    )?;
                }
            }
            let spec_id = sink.request(*id, types.clone(), expression.span)?;
            sink.record_callee(spec_id);
            Some(Function(FunctionRef::User(spec_id)))
        }
        Method(m) => {
            let (class, method, ty) = m.as_ref();
            // F15: a generic function's `Monoid` method gets its concrete receiver only here.
            if sink.classes().declarations[*class].name == MONOID_CLASS {
                if ty.holds_float(sink.types()) {
                    return Err(monoid_float(ty, sink.types(), expression.span));
                }
                if let Some(diag) = monoid_inexact_product(ty, sink.types(), expression.span) {
                    return Err(diag);
                }
            }
            if let Some((function, arguments)) =
                sink.classes()
                    .resolved_method(*class, *method, ty, sink.types())
            {
                sink.classes().validate_if_capture_required(
                    *class,
                    ty,
                    expression.span,
                    sink.types(),
                )?;
                let arguments = if sink.classes().declarations[*class].arity > 0 {
                    let target = &sink.templates()[function];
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
                        sink.types(),
                        expression.span,
                    )?;
                    variables.iter().map(|ty| inference.resolve(ty)).collect()
                } else {
                    arguments
                };
                let spec_id =
                    if borrowed_arithmetic_class(&sink.classes().declarations[*class].name) {
                        sink.borrowed_arithmetic_adapter(
                            *class,
                            *method,
                            ty,
                            function,
                            arguments,
                            expression.span,
                        )?
                    } else {
                        sink.request(function, arguments, expression.span)?
                    };
                sink.record_callee(spec_id);
                Some(Function(FunctionRef::User(spec_id)))
            } else {
                // Intrinsic method values get ordinary monomorphic wrappers as well.
                let id = sink.intrinsic_function(*class, *method, ty, expression.span)?;
                sink.record_callee(id);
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
            let class = sink.classes().names["Display"];
            let function = if sink.classes().anonymous_union(&instance.types[0]) {
                // A26: the payload keeps its quotes, which `Display.display` drops.
                let ty = instance.types[0].clone();
                sink.quoted_display_function(&ty, expression.span)?
            } else if let Some((function, arguments)) =
                sink.classes()
                    .resolved_method(class, 0, &instance.types[0], sink.types())
            {
                sink.classes().validate_if_capture_required(
                    class,
                    &instance.types[0],
                    expression.span,
                    sink.types(),
                )?;
                sink.request(function, arguments, expression.span)?
            } else {
                sink.intrinsic_function(class, 0, &instance.types[0], expression.span)?
            };
            sink.record_callee(function);
            Some(Function(FunctionRef::User(function)))
        }
        Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::ToString
                && !sink.classes().intrinsic(
                    sink.classes().names["Display"],
                    &instance.types[0],
                    sink.types(),
                ) =>
        {
            let id = sink.string_function(&instance.types[0], expression.span)?;
            sink.record_callee(id);
            Some(Function(FunctionRef::User(id)))
        }
        Function(FunctionRef::Builtin(instance)) if instance.builtin == Builtin::DynOf => {
            let instance = instance.clone();
            sink.dyn_of(&instance, expression.span)?;
            None
        }
        Function(FunctionRef::Builtin(instance))
            if instance.builtin.requires_flat_bump_element() =>
        {
            if let Some(elem) = instance.types.first() {
                validate_bump_arena_element(elem, sink.types(), expression.span)?;
            }
            None
        }
        GenericInteger(value, negative) => Some(
            Checker::integer_literal(
                *value,
                None,
                Some(&expression.ty),
                *negative,
                expression.span,
                sink.types(),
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
        Unary(UnaryOp::Negate, operand)
            if matches!(operand.kind, GenericFloat(_)) && expression.ty.is_float() =>
        {
            let GenericFloat(value) = &operand.kind else {
                unreachable!()
            };
            let bits = crate::numeric::float_literal(value, &expression.ty, expression.span)?;
            if !value.contains(['.', 'e', 'E'])
                && let Ok(mag) = value.parse::<u128>()
            {
                crate::numeric::ensure_exact_integer_in_float(
                    mag,
                    true,
                    &expression.ty,
                    expression.span,
                )?;
            }
            Some(Unary(
                UnaryOp::Negate,
                Box::new(TypedExpr {
                    kind: Float(bits),
                    ty: expression.ty.clone(),
                    span: operand.span,
                }),
            ))
        }
        GenericFloat(value) => {
            let bits = crate::numeric::float_literal(value, &expression.ty, expression.span)?;
            if !value.contains(['.', 'e', 'E'])
                && let Ok(mag) = value.parse::<u128>()
            {
                crate::numeric::ensure_exact_integer_in_float(
                    mag,
                    false,
                    &expression.ty,
                    expression.span,
                )?;
            }
            Some(Float(bits))
        }
        Binary(operator, left, right)
            if !matches!(operator, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe) =>
        {
            let (class, method) = sink.classes().operation(Operation::Binary(*operator));
            if sink.classes().intrinsic(class, &left.ty, sink.types()) {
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
                Some(operator_call_with_sink(
                    sink,
                    class,
                    method,
                    &left.ty,
                    vec![(**left).clone(), (**right).clone()],
                    expression.span,
                )?)
            }
        }
        Unary(operator, operand) if *operator != UnaryOp::Not => {
            let (class, method) = sink.classes().operation(Operation::Unary(*operator));
            if sink.classes().intrinsic(class, &operand.ty, sink.types()) {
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
                Some(operator_call_with_sink(
                    sink,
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

fn operator_call_with_sink(
    sink: &mut impl SpecializeSink,
    class: usize,
    method: usize,
    ty: &Type,
    arguments: Vec<TypedExpr>,
    span: Span,
) -> Result<TypedExprKind, Diagnostic> {
    let declaration = &sink.classes().declarations[class];
    let borrowed_arith = borrowed_arithmetic_class(&declaration.name)
        && !sink.classes().intrinsic(class, ty, sink.types());
    let borrows_operands = matches!(declaration.name.as_str(), "Eq" | "Ord") || borrowed_arith;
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
    let id = if sink.classes().structural(class, ty) {
        sink.intrinsic_function(class, method, ty, span)?
    } else {
        let (function, types) = sink
            .classes()
            .resolved_method(class, method, ty, sink.types())
            .ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::NoInstanceForOperator,
                    "no instance for this operator",
                    span,
                )
            })?;
        sink.classes()
            .validate_if_capture_required(class, ty, span, sink.types())?;
        sink.request(function, types, span)?
    };
    sink.record_callee(id);
    let arguments = if borrows_operands {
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

/// A60: erases `@newtype` wrappers in generic specialization keys when the corresponding type
/// parameter is purely parametric (no class/member dispatch or `dyn` dependency), so `[Port]`,
/// `[PosI32]`, and `[i32]` share a single monomorphized instance of generic functions like
/// `Array.map`. Preserves niche-bearing `@newtype`s when the type parameter appears inside a
/// `Union` (e.g. `Maybe<Port>` keeps its 4-byte `IntNiche` layout).
fn canonicalize_newtype_request_args(
    template_id: usize,
    mut types: Vec<Type>,
    template: &CheckedFunction,
    classes: &Classes,
    names: &Names,
    types_ctx: &TypeContext<'_>,
) -> Vec<Type> {
    if types.is_empty()
        || names.newtype_generated_fns.contains(&template_id)
        || !types_ctx.records.iter().any(|r| r.newtype.is_some())
    {
        return types;
    }
    let drop_class = classes.names.get("Drop").copied();
    let mut blocked_vars: BTreeSet<&str> = BTreeSet::new();
    for c in &template.constraints {
        if Some(c.class) == drop_class {
            continue;
        }
        collect_type_vars_in_type(&c.ty, &mut blocked_vars);
    }
    for m in &template.members {
        collect_type_vars_in_type(&m.receiver, &mut blocked_vars);
    }
    let mut union_or_dyn_vars: BTreeSet<&str> = BTreeSet::new();
    collect_union_or_dyn_vars_in_sig(&template.signature, &mut union_or_dyn_vars);
    collect_union_or_dyn_vars_in_expr(&template.body, &mut union_or_dyn_vars);

    for (idx, arg) in types.iter_mut().enumerate() {
        let Some(param) = template.type_parameters.get(idx) else {
            continue;
        };
        if param.starts_with('#') || blocked_vars.contains(param.as_str()) {
            continue;
        }
        let preserve_niche = union_or_dyn_vars.contains(param.as_str());
        *arg = erase_newtypes_in_arg(arg, types_ctx, preserve_niche);
    }
    types
}

fn collect_type_vars_in_type<'a>(ty: &'a Type, out: &mut BTreeSet<&'a str>) {
    match ty {
        Type::Variable(name) => {
            out.insert(name.as_str());
        }
        Type::Array(e)
        | Type::ArrayView(e)
        | Type::Vec(e)
        | Type::List(e)
        | Type::Reference(e, _)
        | Type::Shared(e, _)
        | Type::Once(e) => collect_type_vars_in_type(e, out),
        Type::FixedArray(e, n) => {
            collect_type_vars_in_type(e, out);
            collect_type_vars_in_type(n, out);
        }
        Type::Tuple(items) => {
            for t in items {
                collect_type_vars_in_type(t, out);
            }
        }
        Type::Record(_, args) | Type::Union(_, args) => {
            for t in args {
                collect_type_vars_in_type(t, out);
            }
        }
        Type::Function(params, ret) => {
            for p in &params.types {
                collect_type_vars_in_type(p, out);
            }
            collect_type_vars_in_type(ret, out);
        }
        _ => {}
    }
}

fn collect_union_or_dyn_vars_in_type<'a>(ty: &'a Type, out: &mut BTreeSet<&'a str>) {
    match ty {
        Type::Union(_, args) => {
            for t in args {
                collect_type_vars_in_type(t, out);
            }
        }
        Type::Dyn(_) => {}
        Type::Array(e)
        | Type::ArrayView(e)
        | Type::Vec(e)
        | Type::List(e)
        | Type::Reference(e, _)
        | Type::Shared(e, _)
        | Type::Once(e) => collect_union_or_dyn_vars_in_type(e, out),
        Type::FixedArray(e, _) => collect_union_or_dyn_vars_in_type(e, out),
        Type::Tuple(items) => {
            for t in items {
                collect_union_or_dyn_vars_in_type(t, out);
            }
        }
        Type::Record(_, args) => {
            for t in args {
                collect_union_or_dyn_vars_in_type(t, out);
            }
        }
        Type::Function(params, ret) => {
            for p in &params.types {
                collect_union_or_dyn_vars_in_type(p, out);
            }
            collect_union_or_dyn_vars_in_type(ret, out);
        }
        _ => {}
    }
}

fn collect_union_or_dyn_vars_in_sig<'a>(sig: &'a Signature, out: &mut BTreeSet<&'a str>) {
    for p in &sig.parameters {
        collect_union_or_dyn_vars_in_type(p, out);
    }
    collect_union_or_dyn_vars_in_type(&sig.result, out);
}

fn collect_union_or_dyn_vars_in_expr<'a>(expr: &'a TypedExpr, out: &mut BTreeSet<&'a str>) {
    collect_union_or_dyn_vars_in_type(&expr.ty, out);
    if let TypedExprKind::Function(FunctionRef::Builtin(inst)) = &expr.kind
        && inst.builtin == Builtin::DynOf
    {
        for t in &inst.types {
            collect_type_vars_in_type(t, out);
        }
    }
    let _ = expr.try_for_each_child(&mut |child| {
        collect_union_or_dyn_vars_in_expr(child, out);
        Ok(())
    });
}

fn erase_newtypes_in_arg(ty: &Type, ctx: &TypeContext<'_>, preserve_niche: bool) -> Type {
    match ty {
        Type::Record(id, args) => {
            if let Some(rec) = ctx.records.get(*id)
                && let Some(nt) = &rec.newtype
                && (!preserve_niche || nt.niche.is_none())
                && let Some((_, field_ty)) = rec.fields.first()
            {
                let subst: BTreeMap<String, Type> = rec
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let inst = substitute(field_ty, &subst);
                return erase_newtypes_in_arg(&inst, ctx, preserve_niche);
            }
            let new_args: Vec<Type> = args
                .iter()
                .map(|a| erase_newtypes_in_arg(a, ctx, preserve_niche))
                .collect();
            Type::Record(*id, new_args.into_boxed_slice())
        }
        Type::Union(id, args) => {
            // Inside a Union argument itself, preserve niche-bearing newtypes.
            let new_args: Vec<Type> = args
                .iter()
                .map(|a| erase_newtypes_in_arg(a, ctx, true))
                .collect();
            Type::Union(*id, new_args.into_boxed_slice())
        }
        Type::Array(e) => Type::Array(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche))),
        Type::ArrayView(e) => {
            Type::ArrayView(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche)))
        }
        Type::Vec(e) => Type::Vec(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche))),
        Type::List(e) => Type::List(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche))),
        Type::FixedArray(e, n) => Type::FixedArray(
            Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche)),
            n.clone(),
        ),
        Type::Reference(e, m) => {
            Type::Reference(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche)), *m)
        }
        Type::Shared(e, m) => {
            Type::Shared(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche)), *m)
        }
        Type::Once(e) => Type::Once(Box::new(erase_newtypes_in_arg(e, ctx, preserve_niche))),
        Type::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|t| erase_newtypes_in_arg(t, ctx, preserve_niche))
                .collect(),
        ),
        Type::Function(params, ret) => {
            let mut next_params = (**params).clone();
            next_params.types = params
                .types
                .iter()
                .map(|p| erase_newtypes_in_arg(p, ctx, preserve_niche))
                .collect();
            Type::Function(
                std::sync::Arc::new(next_params),
                std::sync::Arc::new(erase_newtypes_in_arg(ret, ctx, preserve_niche)),
            )
        }
        other => other.clone(),
    }
}
