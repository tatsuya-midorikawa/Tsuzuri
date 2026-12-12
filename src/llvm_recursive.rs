use super::*;

const INLINE_STACK_CAP: usize = 64;

/// How a recursive union's heap node is laid out and traversed (PM18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeLayout {
    /// Generic `{ ptr next, ptr drop_fn, ptr clone_fn, i32 tag, payload }` node used for mutually
    /// recursive unions, unions reaching deferred `Rc`/`Arc`, dynamic-length recursive collections,
    /// or nodes with more inline recursive children than the inline stack holds.
    Generic,
    /// Headerless `{ i32 tag, payload }` node for a self-contained single recursive union.
    HeaderlessTagged { max_children: usize },
    /// Headerless, tagless `{ payload }` node for a 2-case self-contained single recursive union
    /// whose nullary case uses the null pointer (`!user_drop`, `cases.len() == 2`).
    HeaderlessTagless {
        payload_case: usize,
        max_children: usize,
    },
}

/// Active worklist context while emitting a recursive drop helper.
pub(super) enum DropPending {
    /// Generic heterogeneous `%pending` worklist of `%tz.rec.header` nodes.
    Generic(String),
    /// Headerless single-type iterative drop collecting direct `target` children of the current node.
    SelfOnly {
        target: Type,
        collector: DropCollector,
    },
}

pub(super) enum DropCollector {
    /// `max_children == 1`: single `ptr` slot holding the next child (or null).
    Single(String),
    /// `max_children == 2`: two scalar `ptr` slots promoted to registers by SROA.
    Pair { first: String, second: String },
    /// `3 <= max_children <= INLINE_STACK_CAP`: fixed array buffer plus element count slot.
    Many {
        buf: String,
        count: String,
        capacity: usize,
    },
}

/// Active worklist context while emitting a recursive clone helper.
pub(super) enum ClonePending {
    /// Generic heterogeneous `%pending` worklist of `%tz.rec.header` nodes.
    Generic(String),
    /// Headerless single-type iterative clone enqueuing `(dst, src)` pairs for `target`.
    SelfOnly {
        target: Type,
        worklist: CloneWorklist,
    },
}

#[derive(Clone)]
pub(super) enum CloneWorklist {
    /// `max_children == 1`: single `(next_dst, next_src)` slot pair.
    Single { next_dst: String, next_src: String },
    /// `max_children >= 2`: inline stack arrays overflowing into uninitialized destination nodes.
    Multi {
        stack_dst: String,
        stack_src: String,
        sp: String,
        spill: String,
    },
}

pub(super) fn node_type(ty: &Type, module: &CheckedModule) -> String {
    format!("%\"tz.rec.node.{}\"", canonical_type(ty, module))
}

fn action(ty: &Type, module: &CheckedModule, operation: &str) -> String {
    format!("@\"tz.{operation}.rec.{}\"", canonical_type(ty, module))
}

pub(super) fn empty_case(ty: &Type, module: &CheckedModule) -> Option<usize> {
    let Type::Union(id, _) = ty else {
        unreachable!()
    };
    // Every value of a Drop union owns a node, so null only marks moved-out storage (B07).
    if module.unions[*id].user_drop {
        return None;
    }
    module.unions[*id]
        .cases
        .iter()
        .position(|(_, payload)| payload.is_none())
}

/// Counts inline occurrences of `root_id` inside `ty`, returning `None` if `ty` reaches another
/// recursive union, a deferred shared pointer (`Rc`/`Arc` reaching recursion), or a dynamic-length
/// collection of a recursive type (requiring per-child `next` links in the generic header).
fn inline_self_children(ty: &Type, root_id: &Type, module: &CheckedModule) -> Option<usize> {
    let types = module.types();
    match ty {
        Type::Union(..) if types.recursive(ty) => {
            if codegen_identity(ty) == *root_id {
                Some(1)
            } else {
                None
            }
        }
        Type::Shared(inner, _) | Type::Array(inner) | Type::List(inner) | Type::Vec(inner) => {
            if inner.reaches_recursive(&types) {
                None
            } else {
                Some(0)
            }
        }
        Type::FixedArray(inner, _) => {
            let per_element = inline_self_children(inner, root_id, module)?;
            per_element.checked_mul(fixed_length(ty))
        }
        Type::Record(id, arguments) => {
            let mut total = 0usize;
            for field in types.record_fields(*id, arguments) {
                total = total.checked_add(inline_self_children(&field, root_id, module)?)?;
            }
            Some(total)
        }
        Type::Tuple(elements) => {
            let mut total = 0usize;
            for element in elements {
                total = total.checked_add(inline_self_children(element, root_id, module)?)?;
            }
            Some(total)
        }
        Type::Union(id, arguments) => {
            let mut maximum = 0usize;
            for payload in types.union_payloads(*id, arguments).into_iter().flatten() {
                maximum = maximum.max(inline_self_children(&payload, root_id, module)?);
            }
            Some(maximum)
        }
        _ => Some(0),
    }
}

fn is_concrete(ty: &Type) -> bool {
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Variable(_)
            | Type::Infer(_)
            | Type::Partial(_)
            | Type::Error
            | Type::Application(..) => return false,
            Type::Record(_, args) | Type::Union(_, args) => pending.extend(args.iter()),
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::Once(inner)
            | Type::Reference(inner, _)
            | Type::Shared(inner, _) => pending.push(inner),
            Type::FixedPoint(_, scale) => pending.push(scale),
            Type::FixedArray(element, length) => {
                pending.push(element);
                pending.push(length);
            }
            Type::Tuple(elements) => pending.extend(elements.iter()),
            Type::Function(parameters, result) => {
                pending.extend(parameters.iter());
                pending.push(result);
            }
            _ => {}
        }
    }
    true
}

/// Records every recursive union reachable through stored (non-reference, owned/shared) components
/// of `root`, excluding `exclude` itself when walking a recursive union's own payloads.
fn collect_stored_recursive_unions(
    root: &Type,
    exclude: Option<&Type>,
    module: &CheckedModule,
    out: &mut BTreeSet<Type>,
) {
    let types = module.types();
    let mut visited = BTreeSet::new();
    let mut pending = vec![root.clone()];
    while let Some(ty) = pending.pop() {
        if !visited.insert(ty.clone()) {
            continue;
        }
        match &ty {
            Type::Union(id, args) => {
                if types.recursive(&ty) {
                    let identity = codegen_identity(&ty);
                    if exclude.is_none_or(|owner| *owner != identity) {
                        out.insert(identity);
                    }
                }
                pending.extend(types.union_payloads(*id, args).into_iter().flatten());
            }
            Type::Record(id, args) => {
                pending.extend(types.record_fields(*id, args));
            }
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Array(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _) => pending.push((**inner).clone()),
            Type::Shared(inner, kind) if !kind.weak() => pending.push((**inner).clone()),
            _ => {}
        }
    }
}

/// Returns the set of recursive union codegen identities in `module` that are stored inside
/// another recursive union or a deferred `Rc`/`Arc` block. Those types can be dropped while
/// `DropPending::Generic` is active and therefore retain `NodeLayout::Generic` to preserve
/// exact LIFO destructor ordering across interacting types.
fn generic_recursive_children(module: &CheckedModule) -> &BTreeSet<Type> {
    module.generic_recursive_children.get_or_init(|| {
        let types = module.types();
        let mut seen = BTreeSet::new();
        let mut worklist = Vec::new();
        let push = |ty: &Type, seen: &mut BTreeSet<Type>, worklist: &mut Vec<Type>| {
            if is_concrete(ty) && seen.insert(ty.clone()) {
                worklist.push(ty.clone());
            }
        };
        for (id, union) in module.unions.iter().enumerate() {
            if union.parameters.is_empty() {
                push(&Type::Union(id, Box::new([])), &mut seen, &mut worklist);
            }
        }
        for (id, record) in module.records.iter().enumerate() {
            if record.parameters.is_empty() {
                push(&Type::Record(id, Box::new([])), &mut seen, &mut worklist);
            }
        }
        for ty in module
            .user_drops
            .keys()
            .chain(module.vtables.keys().map(|(_, ty)| ty))
        {
            push(ty, &mut seen, &mut worklist);
        }
        for function in &module.functions {
            for ty in function
                .signature
                .parameters
                .iter()
                .chain([&function.signature.result])
                .chain(function.parameters.iter().map(|local| &local.ty))
            {
                push(ty, &mut seen, &mut worklist);
            }
            let mut exprs = vec![&function.body];
            while let Some(expr) = exprs.pop() {
                push(&expr.ty, &mut seen, &mut worklist);
                exprs.extend(expr.children());
            }
        }
        for data in module.statics.values() {
            let mut exprs = vec![&data.value];
            while let Some(expr) = exprs.pop() {
                push(&expr.ty, &mut seen, &mut worklist);
                exprs.extend(expr.children());
            }
        }

        let mut carriers_union = Vec::new();
        let mut carriers_shared = Vec::new();
        while let Some(ty) = worklist.pop() {
            match &ty {
                Type::Union(id, args) => {
                    if types.recursive(&ty) {
                        carriers_union.push(ty.clone());
                    }
                    for arg in args {
                        push(arg, &mut seen, &mut worklist);
                    }
                    for payload in types.union_payloads(*id, args).into_iter().flatten() {
                        push(&payload, &mut seen, &mut worklist);
                    }
                }
                Type::Record(id, args) => {
                    for arg in args {
                        push(arg, &mut seen, &mut worklist);
                    }
                    for field in types.record_fields(*id, args) {
                        push(&field, &mut seen, &mut worklist);
                    }
                }
                Type::Shared(inner, kind) => {
                    if !kind.weak() && inner.reaches_recursive(&types) {
                        carriers_shared.push((**inner).clone());
                    }
                    push(inner, &mut seen, &mut worklist);
                }
                Type::Array(inner)
                | Type::ArrayView(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::Once(inner)
                | Type::Reference(inner, _)
                | Type::FixedArray(inner, _) => push(inner, &mut seen, &mut worklist),
                Type::Tuple(elements) => {
                    for element in elements {
                        push(element, &mut seen, &mut worklist);
                    }
                }
                Type::Function(parameters, result) => {
                    for parameter in parameters.iter() {
                        push(parameter, &mut seen, &mut worklist);
                    }
                    push(result, &mut seen, &mut worklist);
                }
                _ => {}
            }
        }

        let mut out = BTreeSet::new();
        for union_ty in carriers_union {
            let Type::Union(id, args) = &union_ty else {
                unreachable!()
            };
            let owner = codegen_identity(&union_ty);
            for payload in types.union_payloads(*id, args).into_iter().flatten() {
                collect_stored_recursive_unions(&payload, Some(&owner), module, &mut out);
            }
        }
        for shared_inner in carriers_shared {
            collect_stored_recursive_unions(&shared_inner, None, module, &mut out);
        }
        out
    })
}

pub(super) fn node_layout(ty: &Type, module: &CheckedModule) -> NodeLayout {
    let Type::Union(id, arguments) = ty else {
        unreachable!("only recursive unions have node layouts")
    };
    let root_id = codegen_identity(ty);
    if generic_recursive_children(module).contains(&root_id) {
        return NodeLayout::Generic;
    }
    let mut max_children = 0usize;
    for payload in module
        .types()
        .union_payloads(*id, arguments)
        .into_iter()
        .flatten()
    {
        let Some(count) = inline_self_children(&payload, &root_id, module) else {
            return NodeLayout::Generic;
        };
        max_children = max_children.max(count);
    }
    if max_children == 0 || max_children > INLINE_STACK_CAP {
        return NodeLayout::Generic;
    }
    if let Some(empty_idx) = empty_case(ty, module)
        && module.unions[*id].cases.len() == 2
    {
        return NodeLayout::HeaderlessTagless {
            payload_case: 1 - empty_idx,
            max_children,
        };
    }
    NodeLayout::HeaderlessTagged { max_children }
}

pub(super) fn has_node_tag(ty: &Type, module: &CheckedModule) -> bool {
    !matches!(
        node_layout(ty, module),
        NodeLayout::HeaderlessTagless { .. }
    )
}

pub(super) fn node_definition(ty: &Type, module: &CheckedModule) -> String {
    let region = layout::node_region(ty, module);
    match node_layout(ty, module) {
        NodeLayout::Generic => format!("{{ ptr, ptr, ptr, i32, {region} }}"),
        NodeLayout::HeaderlessTagged { .. } => format!("{{ i32, {region} }}"),
        NodeLayout::HeaderlessTagless { .. } => format!("{{ {region} }}"),
    }
}

fn node_alloc_size(ty: &Type, module: &CheckedModule) -> String {
    format!(
        "ptrtoint (ptr getelementptr ({}, ptr null, i32 1) to i64)",
        node_type(ty, module)
    )
}

pub(super) fn emit_helpers(
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mut output = String::new();
    let mut completed = BTreeSet::new();
    let mut shared_completed = BTreeSet::new();
    let mut anchor_completed = BTreeSet::new();
    loop {
        if let Some(anchored) = globals
            .anchor_types
            .iter()
            .find(|ty| !anchor_completed.contains(*ty))
            .cloned()
        {
            anchor_completed.insert(anchored.clone());
            output.push_str(&super::anchor::emit_type_helpers(
                &anchored,
                module,
                builtins,
                intrinsics,
                globals,
                specializations,
            ));
            continue;
        }
        // Dropping a shared value can reach recursive nodes and the reverse, so both kinds of
        // helper are emitted until neither set grows (C10).
        if let Some(shared) = globals
            .shared_types
            .iter()
            .find(|shared| !shared_completed.contains(*shared))
            .cloned()
        {
            shared_completed.insert(shared.clone());
            output.push_str(&super::shared::emit_action(
                &shared.0,
                shared.1,
                module,
                builtins,
                intrinsics,
                globals,
                specializations,
            ));
            continue;
        }
        let Some(ty) = globals
            .recursive_types
            .iter()
            .find(|ty| !completed.contains(*ty))
            .cloned()
        else {
            break;
        };
        completed.insert(ty.clone());
        let function = &module.functions[0];
        let Type::Union(id, arguments) = &ty else {
            unreachable!()
        };
        let payloads: Vec<_> = module
            .types()
            .union_payloads(*id, arguments)
            .into_iter()
            .enumerate()
            .filter_map(|(index, ty)| ty.map(|ty| (index, ty)))
            .collect();
        match node_layout(&ty, module) {
            NodeLayout::Generic => {
                emit_generic_helpers(
                    &ty,
                    *id,
                    &payloads,
                    module,
                    function,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                    &mut output,
                );
            }
            NodeLayout::HeaderlessTagged { max_children } => {
                emit_headerless_drop(
                    &ty,
                    *id,
                    false,
                    max_children,
                    &payloads,
                    module,
                    function,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                    &mut output,
                );
                if ty.can_capture(&module.types()) {
                    emit_headerless_clone(
                        &ty,
                        false,
                        max_children,
                        &payloads,
                        module,
                        function,
                        builtins,
                        intrinsics,
                        globals,
                        specializations,
                        &mut output,
                    );
                }
            }
            NodeLayout::HeaderlessTagless { max_children, .. } => {
                emit_headerless_drop(
                    &ty,
                    *id,
                    true,
                    max_children,
                    &payloads,
                    module,
                    function,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                    &mut output,
                );
                if ty.can_capture(&module.types()) {
                    emit_headerless_clone(
                        &ty,
                        true,
                        max_children,
                        &payloads,
                        module,
                        function,
                        builtins,
                        intrinsics,
                        globals,
                        specializations,
                        &mut output,
                    );
                }
            }
        }
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn emit_generic_helpers(
    ty: &Type,
    id: usize,
    payloads: &[(usize, Type)],
    module: &CheckedModule,
    function: &CheckedFunction,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    output: &mut String,
) {
    let mut drop = FunctionEmitter::new(
        module,
        function,
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    drop.drop_pending = Some(DropPending::Generic("%pending".into()));
    // The user drop runs once per node, before the node's children are queued (B07 D8).
    let node = if module.unions[id].user_drop {
        drop.call_user_drop(ty, "%node")
    } else {
        "%node".to_owned()
    };
    let cases: Vec<_> = payloads
        .iter()
        .filter(|(_, ty)| ty.needs_drop(&module.types()))
        .cloned()
        .collect();
    let (labels, done) = drop.case_switch(ty, &node, &cases);
    for ((_, payload), label) in cases.iter().zip(labels) {
        drop.begin(&label);
        let pointer = drop.recursive_payload(ty, &node);
        let value = drop.value(format!("load {}, ptr {pointer}", drop.ty(payload)));
        drop.drop_value(payload, &value);
        drop.jump(&done);
    }
    drop.begin(&done);
    drop.instruction(format!("call void @tz.free(ptr {node})"));
    drop.instruction("ret void");
    let drop_name = action(ty, module, "drop");
    output.push_str(&drop.auxiliary(&format!("void {drop_name}(ptr %node, ptr %pending)")));
    if ty.can_capture(&module.types()) {
        let mut create = FunctionEmitter::new(
            module,
            function,
            0,
            builtins,
            intrinsics,
            globals,
            specializations,
        );
        let node = create.value(format!(
            "call ptr @tz.alloc(i64 {})",
            node_alloc_size(ty, module)
        ));
        let head = create.value("load ptr, ptr %pending");
        create.recursive_header(
            ty,
            &node,
            &head,
            &action(ty, module, "clone.step"),
            "%source",
        );
        create.instruction(format!("store ptr {node}, ptr %pending"));
        create.instruction(format!("ret ptr {node}"));
        output.push_str(&create.auxiliary(&format!(
            "ptr {}(ptr %source, ptr %pending)",
            action(ty, module, "clone.new")
        )));
        let mut clone = FunctionEmitter::new(
            module,
            function,
            0,
            builtins,
            intrinsics,
            globals,
            specializations,
        );
        clone.clone_pending = Some(ClonePending::Generic("%pending".into()));
        let source_tag = clone.recursive_tag(ty, "%source");
        let destination_tag = clone.value(format!(
            "getelementptr inbounds {}, ptr %node, i32 0, i32 3",
            node_type(ty, module)
        ));
        clone.instruction(format!("store i32 {source_tag}, ptr {destination_tag}"));
        let (labels, done) = clone.case_switch(ty, "%source", payloads);
        for ((_, payload), label) in payloads.iter().zip(labels) {
            clone.begin(&label);
            let source = clone.recursive_payload(ty, "%source");
            let value = clone.value(format!("load {}, ptr {source}", clone.ty(payload)));
            let value = clone.clone_value(payload, &value);
            let target = clone.recursive_payload(ty, "%node");
            clone.instruction(format!("store {} {value}, ptr {target}", clone.ty(payload)));
            clone.jump(&done);
        }
        clone.begin(&done);
        clone.recursive_header(
            ty,
            "%node",
            "null",
            &drop_name,
            &action(ty, module, "clone.new"),
        );
        clone.instruction("ret void");
        output.push_str(&clone.auxiliary(&format!(
            "void {}(ptr %node, ptr %source, ptr %pending)",
            action(ty, module, "clone.step")
        )));
    }
}

/// Emits the payload-visiting step of a headerless drop loop: runs `user_drop` once if present,
/// drops non-recursive fields, and collects direct self-recursive child pointers via `collector`.
fn emit_headerless_drop_visit(
    drop: &mut FunctionEmitter<'_, '_>,
    ty: &Type,
    id: usize,
    tagless: bool,
    payloads: &[(usize, Type)],
    cur: &str,
    collector: DropCollector,
) -> (String, DropCollector) {
    let module = drop.module;
    // The user drop runs once per node, before the node's children are extracted/freed (B07 D8).
    let node = if module.unions[id].user_drop {
        drop.call_user_drop(ty, cur)
    } else {
        cur.to_owned()
    };

    match &collector {
        DropCollector::Single(next_slot) => {
            drop.instruction(format!("store ptr null, ptr {next_slot}"));
        }
        DropCollector::Pair { first, second } => {
            drop.instruction(format!("store ptr null, ptr {first}"));
            drop.instruction(format!("store ptr null, ptr {second}"));
        }
        DropCollector::Many { count, .. } => {
            drop.instruction(format!("store i64 0, ptr {count}"));
        }
    }

    drop.drop_pending = Some(DropPending::SelfOnly {
        target: codegen_identity(ty),
        collector,
    });

    if tagless {
        let (_, payload) = &payloads[0];
        let pointer = drop.recursive_payload(ty, &node);
        let value = drop.value(format!("load {}, ptr {pointer}", drop.ty(payload)));
        drop.drop_value(payload, &value);
    } else {
        let cases: Vec<_> = payloads
            .iter()
            .filter(|(_, payload)| payload.needs_drop(&module.types()))
            .cloned()
            .collect();
        let tag = drop.value(format!("load i32, ptr {node}"));
        let labels: Vec<_> = cases.iter().map(|_| drop.label()).collect();
        let after_payload = drop.label();
        drop.instruction(format!("switch i32 {tag}, label %{after_payload} ["));
        for ((case_idx, _), label) in cases.iter().zip(&labels) {
            drop.instruction(format!("  i32 {case_idx}, label %{label}"));
        }
        drop.instruction("]");
        for ((_, payload), label) in cases.iter().zip(labels) {
            drop.begin(&label);
            let pointer = drop.recursive_payload(ty, &node);
            let value = drop.value(format!("load {}, ptr {pointer}", drop.ty(payload)));
            drop.drop_value(payload, &value);
            drop.jump(&after_payload);
        }
        drop.begin(&after_payload);
    }

    let Some(DropPending::SelfOnly { collector, .. }) = drop.drop_pending.take() else {
        unreachable!()
    };
    (node, collector)
}

/// Emits a constant-stack iterative drop loop for a headerless single self-recursive union (PM18).
/// Uses pointer-chasing for `max_children == 1`, a zero-stack-frame fast path paired with a
/// `[64 x ptr]` + dead-parent spill worker for `max_children == 2`, and the general `[64 x ptr]`
/// + dead-parent spill loop for `max_children >= 3`.
#[allow(clippy::too_many_arguments)]
fn emit_headerless_drop(
    ty: &Type,
    id: usize,
    tagless: bool,
    max_children: usize,
    payloads: &[(usize, Type)],
    module: &CheckedModule,
    function: &CheckedFunction,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    output: &mut String,
) {
    if max_children == 2 {
        let deep_name = action(ty, module, "drop.deep");

        // Fast entry: zero `[64 x ptr]` stack allocation so leaves, moved-out shells, and
        // single-child chains inline and free in place without a 512 B frame.
        let mut fast = FunctionEmitter::new(
            module,
            function,
            0,
            builtins,
            intrinsics,
            globals,
            specializations,
        );
        let cur_slot = fast.fresh();
        let first = fast.fresh();
        let second = fast.fresh();
        fast.allocas.push(format!("{cur_slot} = alloca ptr"));
        fast.allocas.push(format!("{first} = alloca ptr"));
        fast.allocas.push(format!("{second} = alloca ptr"));

        let root_null = fast.value("icmp eq ptr %root, null");
        let start = fast.label();
        let loop_lbl = fast.label();
        let done = fast.label();
        fast.branch(&root_null, &done, &start);

        fast.begin(&start);
        fast.instruction(format!("store ptr %root, ptr {cur_slot}"));
        fast.jump(&loop_lbl);

        fast.begin(&loop_lbl);
        let cur = fast.value(format!("load ptr, ptr {cur_slot}"));
        let (node, collector) = emit_headerless_drop_visit(
            &mut fast,
            ty,
            id,
            tagless,
            payloads,
            &cur,
            DropCollector::Pair { first, second },
        );
        let DropCollector::Pair { first, second } = collector else {
            unreachable!()
        };
        let free_done = fast.label();
        let has_one = fast.label();
        let chase_only = fast.label();
        let fork_deep = fast.label();

        let c0 = fast.value(format!("load ptr, ptr {first}"));
        let c0_null = fast.value(format!("icmp eq ptr {c0}, null"));
        fast.branch(&c0_null, &free_done, &has_one);

        fast.begin(&free_done);
        fast.instruction(format!("call void @tz.free(ptr {node})"));
        fast.jump(&done);

        fast.begin(&has_one);
        let c1 = fast.value(format!("load ptr, ptr {second}"));
        let c1_null = fast.value(format!("icmp eq ptr {c1}, null"));
        fast.branch(&c1_null, &chase_only, &fork_deep);

        fast.begin(&chase_only);
        fast.instruction(format!("call void @tz.free(ptr {node})"));
        fast.instruction(format!("store ptr {c0}, ptr {cur_slot}"));
        fast.jump(&loop_lbl);

        fast.begin(&fork_deep);
        fast.instruction(format!("call void @tz.free(ptr {node})"));
        fast.instruction(format!("call void {deep_name}(ptr {c0}, ptr {c1})"));
        fast.jump(&done);

        fast.begin(&done);
        fast.instruction("ret void");
        let drop_name = action(ty, module, "drop");
        output.push_str(&fast.auxiliary(&format!("void {drop_name}(ptr %root)")));

        // Deep iterative worker entered at most once per tree when a node has 2 non-null children.
        let mut drop = FunctionEmitter::new(
            module,
            function,
            0,
            builtins,
            intrinsics,
            globals,
            specializations,
        );
        let cur_slot = drop.fresh();
        let stack = drop.fresh();
        let sp_slot = drop.fresh();
        let spill_slot = drop.fresh();
        let first = drop.fresh();
        let second = drop.fresh();
        drop.allocas.push(format!("{cur_slot} = alloca ptr"));
        drop.allocas
            .push(format!("{stack} = alloca [{INLINE_STACK_CAP} x ptr]"));
        drop.allocas.push(format!("{sp_slot} = alloca i64"));
        drop.allocas.push(format!("{spill_slot} = alloca ptr"));
        drop.allocas.push(format!("{first} = alloca ptr"));
        drop.allocas.push(format!("{second} = alloca ptr"));

        let slot0 = drop.value(format!(
            "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack}, i64 0, i64 0"
        ));
        drop.instruction(format!("store ptr %pending_first, ptr {slot0}"));
        drop.instruction(format!("store i64 1, ptr {sp_slot}"));
        drop.instruction(format!("store ptr null, ptr {spill_slot}"));
        drop.instruction(format!("store ptr %initial_cur, ptr {cur_slot}"));

        let loop_lbl = drop.label();
        let done = drop.label();
        drop.jump(&loop_lbl);

        drop.begin(&loop_lbl);
        let cur = drop.value(format!("load ptr, ptr {cur_slot}"));
        let (node, collector) = emit_headerless_drop_visit(
            &mut drop,
            ty,
            id,
            tagless,
            payloads,
            &cur,
            DropCollector::Pair { first, second },
        );
        let DropCollector::Pair { first, second } = collector else {
            unreachable!()
        };
        let pop_lbl = drop.label();
        let free_and_pop = drop.label();
        let has_one = drop.label();
        let chase_only = drop.label();
        let has_two = drop.label();
        let push_inline = drop.label();
        let push_spill = drop.label();

        let c0 = drop.value(format!("load ptr, ptr {first}"));
        let c0_null = drop.value(format!("icmp eq ptr {c0}, null"));
        drop.branch(&c0_null, &free_and_pop, &has_one);

        drop.begin(&free_and_pop);
        drop.instruction(format!("call void @tz.free(ptr {node})"));
        drop.jump(&pop_lbl);

        drop.begin(&has_one);
        let c1 = drop.value(format!("load ptr, ptr {second}"));
        let c1_null = drop.value(format!("icmp eq ptr {c1}, null"));
        drop.branch(&c1_null, &chase_only, &has_two);

        drop.begin(&chase_only);
        drop.instruction(format!("call void @tz.free(ptr {node})"));
        drop.instruction(format!("store ptr {c0}, ptr {cur_slot}"));
        drop.jump(&loop_lbl);

        drop.begin(&has_two);
        let sp = drop.value(format!("load i64, ptr {sp_slot}"));
        let fits = drop.value(format!("icmp ult i64 {sp}, {INLINE_STACK_CAP}"));
        drop.branch(&fits, &push_inline, &push_spill);

        drop.begin(&push_inline);
        let dst = drop.value(format!(
            "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack}, i64 0, i64 {sp}"
        ));
        drop.instruction(format!("store ptr {c0}, ptr {dst}"));
        let sp1 = drop.value(format!("add nuw nsw i64 {sp}, 1"));
        drop.instruction(format!("store i64 {sp1}, ptr {sp_slot}"));
        drop.instruction(format!("call void @tz.free(ptr {node})"));
        drop.instruction(format!("store ptr {c1}, ptr {cur_slot}"));
        drop.jump(&loop_lbl);

        drop.begin(&push_spill);
        let old_spill = drop.value(format!("load ptr, ptr {spill_slot}"));
        drop.instruction(format!("store ptr {old_spill}, ptr {node}"));
        let node1 = drop.value(format!("getelementptr inbounds ptr, ptr {node}, i64 1"));
        drop.instruction(format!("store ptr {c0}, ptr {node1}"));
        drop.instruction(format!("store ptr {node}, ptr {spill_slot}"));
        drop.instruction(format!("store ptr {c1}, ptr {cur_slot}"));
        drop.jump(&loop_lbl);

        emit_headerless_drop_pop(
            &mut drop,
            &pop_lbl,
            &loop_lbl,
            &done,
            &cur_slot,
            &stack,
            &sp_slot,
            &spill_slot,
            None,
            2,
        );

        drop.begin(&done);
        drop.instruction("ret void");
        output.push_str(&drop.auxiliary_with(
            &format!("void {deep_name}(ptr %pending_first, ptr %initial_cur)"),
            "nounwind noinline",
        ));
        return;
    }

    let mut drop = FunctionEmitter::new(
        module,
        function,
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    let cur_slot = drop.fresh();
    drop.allocas.push(format!("{cur_slot} = alloca ptr"));
    let (collector, multi_state) = if max_children == 1 {
        let next_slot = drop.fresh();
        drop.allocas.push(format!("{next_slot} = alloca ptr"));
        (DropCollector::Single(next_slot), None)
    } else {
        let stack = drop.fresh();
        drop.allocas
            .push(format!("{stack} = alloca [{INLINE_STACK_CAP} x ptr]"));
        let sp_slot = drop.fresh();
        drop.allocas.push(format!("{sp_slot} = alloca i64"));
        let spill_slot = drop.fresh();
        drop.allocas.push(format!("{spill_slot} = alloca ptr"));
        let buf = drop.fresh();
        drop.allocas
            .push(format!("{buf} = alloca [{max_children} x ptr]"));
        let count = drop.fresh();
        drop.allocas.push(format!("{count} = alloca i64"));
        let idx = drop.fresh();
        drop.allocas.push(format!("{idx} = alloca i64"));
        (
            DropCollector::Many {
                buf,
                count,
                capacity: max_children,
            },
            Some((stack, sp_slot, spill_slot, Some(idx))),
        )
    };

    let root_null = drop.value("icmp eq ptr %root, null");
    let start = drop.label();
    let loop_lbl = drop.label();
    let done = drop.label();
    drop.branch(&root_null, &done, &start);

    drop.begin(&start);
    drop.instruction(format!("store ptr %root, ptr {cur_slot}"));
    if let Some((_, ref sp_slot, ref spill_slot, _)) = multi_state {
        drop.instruction(format!("store i64 0, ptr {sp_slot}"));
        drop.instruction(format!("store ptr null, ptr {spill_slot}"));
    }
    drop.jump(&loop_lbl);

    drop.begin(&loop_lbl);
    let cur = drop.value(format!("load ptr, ptr {cur_slot}"));
    if max_children == 1 {
        let visit = drop.label();
        let is_null = drop.value(format!("icmp eq ptr {cur}, null"));
        drop.branch(&is_null, &done, &visit);
        drop.begin(&visit);
    }

    let (node, collector) =
        emit_headerless_drop_visit(&mut drop, ty, id, tagless, payloads, &cur, collector);

    match collector {
        DropCollector::Single(next_slot) => {
            drop.instruction(format!("call void @tz.free(ptr {node})"));
            let next = drop.value(format!("load ptr, ptr {next_slot}"));
            drop.instruction(format!("store ptr {next}, ptr {cur_slot}"));
            drop.jump(&loop_lbl);
        }
        DropCollector::Pair { .. } => unreachable!(),
        DropCollector::Many {
            buf,
            count,
            capacity,
        } => {
            let (stack, sp_slot, spill_slot, idx_slot) = multi_state.unwrap();
            let idx_slot = idx_slot.unwrap();
            let pop_lbl = drop.label();
            let free_and_pop = drop.label();
            let has_children = drop.label();
            let chase_only = drop.label();
            let defer_rest = drop.label();
            let push_inline = drop.label();
            let inline_cond = drop.label();
            let inline_body = drop.label();
            let inline_done = drop.label();
            let push_spill = drop.label();
            let spill_copy_cond = drop.label();
            let spill_copy_body = drop.label();
            let spill_pad_cond = drop.label();
            let spill_pad_body = drop.label();
            let spill_done = drop.label();

            let cnt = drop.value(format!("load i64, ptr {count}"));
            let zero = drop.value(format!("icmp eq i64 {cnt}, 0"));
            drop.branch(&zero, &free_and_pop, &has_children);

            drop.begin(&free_and_pop);
            drop.instruction(format!("call void @tz.free(ptr {node})"));
            drop.jump(&pop_lbl);

            drop.begin(&has_children);
            let deferred = drop.value(format!("sub nuw nsw i64 {cnt}, 1"));
            let tail_ptr = drop.value(format!(
                "getelementptr inbounds [{capacity} x ptr], ptr {buf}, i64 0, i64 {deferred}"
            ));
            let tail = drop.value(format!("load ptr, ptr {tail_ptr}"));
            let only_one = drop.value(format!("icmp eq i64 {deferred}, 0"));
            drop.branch(&only_one, &chase_only, &defer_rest);

            drop.begin(&chase_only);
            drop.instruction(format!("call void @tz.free(ptr {node})"));
            drop.instruction(format!("store ptr {tail}, ptr {cur_slot}"));
            drop.jump(&loop_lbl);

            drop.begin(&defer_rest);
            let cur_spill = drop.value(format!("load ptr, ptr {spill_slot}"));
            let no_spill = drop.value(format!("icmp eq ptr {cur_spill}, null"));
            let sp = drop.value(format!("load i64, ptr {sp_slot}"));
            let new_sp = drop.value(format!("add nuw nsw i64 {sp}, {deferred}"));
            let sp_fits = drop.value(format!("icmp ule i64 {new_sp}, {INLINE_STACK_CAP}"));
            let fits = drop.value(format!("and i1 {no_spill}, {sp_fits}"));
            drop.branch(&fits, &push_inline, &push_spill);

            drop.begin(&push_inline);
            drop.instruction(format!("store i64 0, ptr {idx_slot}"));
            drop.jump(&inline_cond);

            drop.begin(&inline_cond);
            let i = drop.value(format!("load i64, ptr {idx_slot}"));
            let more = drop.value(format!("icmp ult i64 {i}, {deferred}"));
            drop.branch(&more, &inline_body, &inline_done);

            drop.begin(&inline_body);
            let src_ptr = drop.value(format!(
                "getelementptr inbounds [{capacity} x ptr], ptr {buf}, i64 0, i64 {i}"
            ));
            let child = drop.value(format!("load ptr, ptr {src_ptr}"));
            let dst_idx = drop.value(format!("add nuw nsw i64 {sp}, {i}"));
            let dst_ptr = drop.value(format!(
                "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack}, i64 0, i64 {dst_idx}"
            ));
            drop.instruction(format!("store ptr {child}, ptr {dst_ptr}"));
            let i1 = drop.value(format!("add nuw nsw i64 {i}, 1"));
            drop.instruction(format!("store i64 {i1}, ptr {idx_slot}"));
            drop.jump(&inline_cond);

            drop.begin(&inline_done);
            drop.instruction(format!("store i64 {new_sp}, ptr {sp_slot}"));
            drop.instruction(format!("call void @tz.free(ptr {node})"));
            drop.instruction(format!("store ptr {tail}, ptr {cur_slot}"));
            drop.jump(&loop_lbl);

            drop.begin(&push_spill);
            let old_spill = drop.value(format!("load ptr, ptr {spill_slot}"));
            drop.instruction(format!("store ptr {old_spill}, ptr {node}"));
            drop.instruction(format!("store i64 0, ptr {idx_slot}"));
            drop.jump(&spill_copy_cond);

            drop.begin(&spill_copy_cond);
            let ci = drop.value(format!("load i64, ptr {idx_slot}"));
            let copy_more = drop.value(format!("icmp ult i64 {ci}, {deferred}"));
            drop.branch(&copy_more, &spill_copy_body, &spill_pad_cond);

            drop.begin(&spill_copy_body);
            let src_ptr = drop.value(format!(
                "getelementptr inbounds [{capacity} x ptr], ptr {buf}, i64 0, i64 {ci}"
            ));
            let child = drop.value(format!("load ptr, ptr {src_ptr}"));
            let n_idx = drop.value(format!("add nuw nsw i64 {ci}, 1"));
            let n_ptr = drop.value(format!(
                "getelementptr inbounds ptr, ptr {node}, i64 {n_idx}"
            ));
            drop.instruction(format!("store ptr {child}, ptr {n_ptr}"));
            let ci1 = drop.value(format!("add nuw nsw i64 {ci}, 1"));
            drop.instruction(format!("store i64 {ci1}, ptr {idx_slot}"));
            drop.jump(&spill_copy_cond);

            drop.begin(&spill_pad_cond);
            let pi = drop.value(format!("load i64, ptr {idx_slot}"));
            let pad_more = drop.value(format!("icmp ult i64 {pi}, {}", capacity - 1));
            drop.branch(&pad_more, &spill_pad_body, &spill_done);

            drop.begin(&spill_pad_body);
            let n_idx = drop.value(format!("add nuw nsw i64 {pi}, 1"));
            let n_ptr = drop.value(format!(
                "getelementptr inbounds ptr, ptr {node}, i64 {n_idx}"
            ));
            drop.instruction(format!("store ptr null, ptr {n_ptr}"));
            let pi1 = drop.value(format!("add nuw nsw i64 {pi}, 1"));
            drop.instruction(format!("store i64 {pi1}, ptr {idx_slot}"));
            drop.jump(&spill_pad_cond);

            drop.begin(&spill_done);
            drop.instruction(format!("store ptr {node}, ptr {spill_slot}"));
            drop.instruction(format!("store ptr {tail}, ptr {cur_slot}"));
            drop.jump(&loop_lbl);

            emit_headerless_drop_pop(
                &mut drop,
                &pop_lbl,
                &loop_lbl,
                &done,
                &cur_slot,
                &stack,
                &sp_slot,
                &spill_slot,
                Some(&idx_slot),
                capacity,
            );
        }
    }

    drop.begin(&done);
    drop.instruction("ret void");
    let drop_name = action(ty, module, "drop");
    output.push_str(&drop.auxiliary(&format!("void {drop_name}(ptr %root)")));
}

#[allow(clippy::too_many_arguments)]
fn emit_headerless_drop_pop(
    drop: &mut FunctionEmitter<'_, '_>,
    pop_lbl: &str,
    loop_lbl: &str,
    done: &str,
    cur_slot: &str,
    stack: &str,
    sp_slot: &str,
    spill_slot: &str,
    idx_slot: Option<&str>,
    max_children: usize,
) {
    // Preserve one strict logical LIFO stack across both tiers: newer spilled cells sit above
    // the inline array, so `spill_slot` is always drained before `stack`.
    let pop_spill = drop.label();
    let check_inline = drop.label();
    let pop_inline = drop.label();

    drop.begin(pop_lbl);
    let dead = drop.value(format!("load ptr, ptr {spill_slot}"));
    let has_spill = drop.value(format!("icmp ne ptr {dead}, null"));
    drop.branch(&has_spill, &pop_spill, &check_inline);

    drop.begin(&pop_spill);
    if let Some(idx_slot) = idx_slot
        && max_children >= 3
    {
        // Multi-child spill cells keep children in push order at `dead[1..=d]` (`dead[d+1..]` null).
        // Pop the highest non-null slot `k`; leave `dead` at the head of `spill_slot` until `k == 1`
        // so nested subtrees visited from `dead[k]` spill strictly above `dead[1..k-1]`.
        let scan_loop = drop.label();
        let scan_dec = drop.label();
        let pop_found = drop.label();
        let keep_cell = drop.label();
        let free_cell = drop.label();

        drop.instruction(format!("store i64 {}, ptr {idx_slot}", max_children - 1));
        drop.jump(&scan_loop);

        drop.begin(&scan_loop);
        let k = drop.value(format!("load i64, ptr {idx_slot}"));
        let ek_ptr = drop.value(format!("getelementptr inbounds ptr, ptr {dead}, i64 {k}"));
        let ek = drop.value(format!("load ptr, ptr {ek_ptr}"));
        let found = drop.value(format!("icmp ne ptr {ek}, null"));
        drop.branch(&found, &pop_found, &scan_dec);

        drop.begin(&scan_dec);
        let k_prev = drop.value(format!("sub nuw nsw i64 {k}, 1"));
        drop.instruction(format!("store i64 {k_prev}, ptr {idx_slot}"));
        drop.jump(&scan_loop);

        drop.begin(&pop_found);
        let is_last = drop.value(format!("icmp eq i64 {k}, 1"));
        drop.branch(&is_last, &free_cell, &keep_cell);

        drop.begin(&keep_cell);
        drop.instruction(format!("store ptr null, ptr {ek_ptr}"));
        drop.instruction(format!("store ptr {ek}, ptr {cur_slot}"));
        drop.jump(loop_lbl);

        drop.begin(&free_cell);
        let next_spill = drop.value(format!("load ptr, ptr {dead}"));
        drop.instruction(format!("store ptr {next_spill}, ptr {spill_slot}"));
        drop.instruction(format!("call void @tz.free(ptr {dead})"));
        drop.instruction(format!("store ptr {ek}, ptr {cur_slot}"));
        drop.jump(loop_lbl);
    } else {
        let next_spill = drop.value(format!("load ptr, ptr {dead}"));
        drop.instruction(format!("store ptr {next_spill}, ptr {spill_slot}"));
        let dead1 = drop.value(format!("getelementptr inbounds ptr, ptr {dead}, i64 1"));
        let spilled_child = drop.value(format!("load ptr, ptr {dead1}"));
        drop.instruction(format!("call void @tz.free(ptr {dead})"));
        drop.instruction(format!("store ptr {spilled_child}, ptr {cur_slot}"));
        drop.jump(loop_lbl);
    }

    drop.begin(&check_inline);
    let sp_pop = drop.value(format!("load i64, ptr {sp_slot}"));
    let has_inline = drop.value(format!("icmp ne i64 {sp_pop}, 0"));
    drop.branch(&has_inline, &pop_inline, done);

    drop.begin(&pop_inline);
    let sp_dec = drop.value(format!("sub nuw nsw i64 {sp_pop}, 1"));
    drop.instruction(format!("store i64 {sp_dec}, ptr {sp_slot}"));
    let src = drop.value(format!(
        "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack}, i64 0, i64 {sp_dec}"
    ));
    let popped = drop.value(format!("load ptr, ptr {src}"));
    drop.instruction(format!("store ptr {popped}, ptr {cur_slot}"));
    drop.jump(loop_lbl);
}

/// Emits a constant-stack iterative clone loop for a headerless single self-recursive union (PM18).
/// Overflow pairs `(dst, src)` are linked intrusively inside the uninitialized freshly allocated
/// `dst` node (`>= 2 * ptr` bytes whenever `max_children >= 2`).
#[allow(clippy::too_many_arguments)]
fn emit_headerless_clone(
    ty: &Type,
    tagless: bool,
    max_children: usize,
    payloads: &[(usize, Type)],
    module: &CheckedModule,
    function: &CheckedFunction,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    output: &mut String,
) {
    let mut clone = FunctionEmitter::new(
        module,
        function,
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    let cur_dst = clone.fresh();
    let cur_src = clone.fresh();
    clone.allocas.push(format!("{cur_dst} = alloca ptr"));
    clone.allocas.push(format!("{cur_src} = alloca ptr"));
    let worklist = if max_children == 1 {
        let next_dst = clone.fresh();
        let next_src = clone.fresh();
        clone.allocas.push(format!("{next_dst} = alloca ptr"));
        clone.allocas.push(format!("{next_src} = alloca ptr"));
        CloneWorklist::Single { next_dst, next_src }
    } else {
        let stack_dst = clone.fresh();
        let stack_src = clone.fresh();
        let sp = clone.fresh();
        let spill = clone.fresh();
        clone
            .allocas
            .push(format!("{stack_dst} = alloca [{INLINE_STACK_CAP} x ptr]"));
        clone
            .allocas
            .push(format!("{stack_src} = alloca [{INLINE_STACK_CAP} x ptr]"));
        clone.allocas.push(format!("{sp} = alloca i64"));
        clone.allocas.push(format!("{spill} = alloca ptr"));
        CloneWorklist::Multi {
            stack_dst,
            stack_src,
            sp,
            spill,
        }
    };

    let is_null = clone.value("icmp eq ptr %root, null");
    let ret_null = clone.label();
    let start = clone.label();
    let loop_lbl = clone.label();
    let done = clone.label();
    clone.branch(&is_null, &ret_null, &start);

    clone.begin(&ret_null);
    clone.instruction("ret ptr null");

    clone.begin(&start);
    let root_dst = clone.value(format!(
        "call ptr @tz.alloc(i64 {})",
        node_alloc_size(ty, module)
    ));
    clone.instruction(format!("store ptr {root_dst}, ptr {cur_dst}"));
    clone.instruction(format!("store ptr %root, ptr {cur_src}"));
    if let CloneWorklist::Multi { sp, spill, .. } = &worklist {
        clone.instruction(format!("store i64 0, ptr {sp}"));
        clone.instruction(format!("store ptr null, ptr {spill}"));
    }
    clone.jump(&loop_lbl);

    clone.begin(&loop_lbl);
    let dst = clone.value(format!("load ptr, ptr {cur_dst}"));
    let src = clone.value(format!("load ptr, ptr {cur_src}"));
    if let CloneWorklist::Single { next_src, .. } = &worklist {
        clone.instruction(format!("store ptr null, ptr {next_src}"));
    }

    clone.clone_pending = Some(ClonePending::SelfOnly {
        target: codegen_identity(ty),
        worklist,
    });

    if tagless {
        let (_, payload) = &payloads[0];
        let src_ptr = clone.recursive_payload(ty, &src);
        let value = clone.value(format!("load {}, ptr {src_ptr}", clone.ty(payload)));
        let copied = clone.clone_value(payload, &value);
        let dst_ptr = clone.recursive_payload(ty, &dst);
        clone.instruction(format!(
            "store {} {copied}, ptr {dst_ptr}",
            clone.ty(payload)
        ));
    } else {
        let tag = clone.value(format!("load i32, ptr {src}"));
        clone.instruction(format!("store i32 {tag}, ptr {dst}"));
        let labels: Vec<_> = payloads.iter().map(|_| clone.label()).collect();
        let after_payload = clone.label();
        clone.instruction(format!("switch i32 {tag}, label %{after_payload} ["));
        for ((case_idx, _), label) in payloads.iter().zip(&labels) {
            clone.instruction(format!("  i32 {case_idx}, label %{label}"));
        }
        clone.instruction("]");
        for ((_, payload), label) in payloads.iter().zip(labels) {
            clone.begin(&label);
            let src_ptr = clone.recursive_payload(ty, &src);
            let value = clone.value(format!("load {}, ptr {src_ptr}", clone.ty(payload)));
            let copied = clone.clone_value(payload, &value);
            let dst_ptr = clone.recursive_payload(ty, &dst);
            clone.instruction(format!(
                "store {} {copied}, ptr {dst_ptr}",
                clone.ty(payload)
            ));
            clone.jump(&after_payload);
        }
        clone.begin(&after_payload);
    }

    let Some(ClonePending::SelfOnly { worklist, .. }) = clone.clone_pending.take() else {
        unreachable!()
    };

    match worklist {
        CloneWorklist::Single { next_dst, next_src } => {
            let ns = clone.value(format!("load ptr, ptr {next_src}"));
            let more = clone.value(format!("icmp ne ptr {ns}, null"));
            let step = clone.label();
            clone.branch(&more, &step, &done);

            clone.begin(&step);
            let nd = clone.value(format!("load ptr, ptr {next_dst}"));
            clone.instruction(format!("store ptr {nd}, ptr {cur_dst}"));
            clone.instruction(format!("store ptr {ns}, ptr {cur_src}"));
            clone.jump(&loop_lbl);
        }
        CloneWorklist::Multi {
            stack_dst,
            stack_src,
            sp,
            spill,
        } => {
            let pop_spill = clone.label();
            let check_inline = clone.label();
            let pop_inline = clone.label();

            let pending_dst = clone.value(format!("load ptr, ptr {spill}"));
            let has_spill = clone.value(format!("icmp ne ptr {pending_dst}, null"));
            clone.branch(&has_spill, &pop_spill, &check_inline);

            clone.begin(&pop_spill);
            let next_spill = clone.value(format!("load ptr, ptr {pending_dst}"));
            clone.instruction(format!("store ptr {next_spill}, ptr {spill}"));
            let src_slot = clone.value(format!(
                "getelementptr inbounds ptr, ptr {pending_dst}, i64 1"
            ));
            let ns = clone.value(format!("load ptr, ptr {src_slot}"));
            clone.instruction(format!("store ptr {pending_dst}, ptr {cur_dst}"));
            clone.instruction(format!("store ptr {ns}, ptr {cur_src}"));
            clone.jump(&loop_lbl);

            clone.begin(&check_inline);
            let sp_val = clone.value(format!("load i64, ptr {sp}"));
            let has_inline = clone.value(format!("icmp ne i64 {sp_val}, 0"));
            clone.branch(&has_inline, &pop_inline, &done);

            clone.begin(&pop_inline);
            let sp_dec = clone.value(format!("sub nuw nsw i64 {sp_val}, 1"));
            clone.instruction(format!("store i64 {sp_dec}, ptr {sp}"));
            let nd_ptr = clone.value(format!(
                "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack_dst}, i64 0, i64 {sp_dec}"
            ));
            let ns_ptr = clone.value(format!(
                "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack_src}, i64 0, i64 {sp_dec}"
            ));
            let nd = clone.value(format!("load ptr, ptr {nd_ptr}"));
            let ns = clone.value(format!("load ptr, ptr {ns_ptr}"));
            clone.instruction(format!("store ptr {nd}, ptr {cur_dst}"));
            clone.instruction(format!("store ptr {ns}, ptr {cur_src}"));
            clone.jump(&loop_lbl);
        }
    }

    clone.begin(&done);
    clone.instruction(format!("ret ptr {root_dst}"));
    let clone_name = action(ty, module, "clone");
    output.push_str(&clone.auxiliary(&format!("ptr {clone_name}(ptr %root)")));
}

impl FunctionEmitter<'_, '_> {
    pub(super) fn recursive_construct(
        &mut self,
        ty: &Type,
        case: usize,
        payload: Option<(String, String)>,
    ) -> String {
        self.globals.recursive_types.insert(codegen_identity(ty));
        if empty_case(ty, self.module) == Some(case) {
            return "null".into();
        }
        let node = self.value(format!(
            "call ptr @tz.alloc(i64 {})",
            node_alloc_size(ty, self.module)
        ));
        match node_layout(ty, self.module) {
            NodeLayout::Generic => {
                let clone = if ty.can_capture(&self.module.types()) {
                    action(ty, self.module, "clone.new")
                } else {
                    "null".into()
                };
                self.recursive_header(ty, &node, "null", &action(ty, self.module, "drop"), &clone);
                let tag = self.value(format!(
                    "getelementptr inbounds {}, ptr {node}, i32 0, i32 3",
                    node_type(ty, self.module)
                ));
                self.instruction(format!("store i32 {case}, ptr {tag}"));
            }
            NodeLayout::HeaderlessTagged { .. } => {
                let tag = self.value(format!(
                    "getelementptr inbounds {}, ptr {node}, i32 0, i32 0",
                    node_type(ty, self.module)
                ));
                self.instruction(format!("store i32 {case}, ptr {tag}"));
            }
            NodeLayout::HeaderlessTagless { .. } => {}
        }
        if let Some((value, payload_type)) = payload {
            let pointer = self.recursive_payload(ty, &node);
            self.instruction(format!("store {payload_type} {value}, ptr {pointer}"));
        }
        node
    }

    fn recursive_header(
        &mut self,
        ty: &Type,
        node: &str,
        next: &str,
        action: &str,
        auxiliary: &str,
    ) {
        for (index, value) in [next, action, auxiliary].into_iter().enumerate() {
            let pointer = self.value(format!(
                "getelementptr inbounds {}, ptr {node}, i32 0, i32 {index}",
                node_type(ty, self.module)
            ));
            self.instruction(format!("store ptr {value}, ptr {pointer}"));
        }
    }

    pub(super) fn recursive_payload(&mut self, ty: &Type, node: &str) -> String {
        let field = match node_layout(ty, self.module) {
            NodeLayout::Generic => 4,
            NodeLayout::HeaderlessTagged { .. } => 1,
            NodeLayout::HeaderlessTagless { .. } => 0,
        };
        self.value(format!(
            "getelementptr inbounds {}, ptr {node}, i32 0, i32 {field}",
            node_type(ty, self.module)
        ))
    }

    pub(super) fn recursive_tag(&mut self, ty: &Type, node: &str) -> String {
        match node_layout(ty, self.module) {
            NodeLayout::HeaderlessTagless { payload_case, .. } => {
                let empty = empty_case(ty, self.module).expect("tagless node has an empty case");
                let is_null = self.value(format!("icmp eq ptr {node}, null"));
                self.value(format!(
                    "select i1 {is_null}, i32 {empty}, i32 {payload_case}"
                ))
            }
            layout => {
                let tag_field = match layout {
                    NodeLayout::Generic => 3,
                    NodeLayout::HeaderlessTagged { .. } => 0,
                    NodeLayout::HeaderlessTagless { .. } => unreachable!(),
                };
                if let Some(case) = empty_case(ty, self.module) {
                    let empty = self.value(format!("icmp eq ptr {node}, null"));
                    let none = self.label();
                    let some = self.label();
                    let done = self.label();
                    self.branch(&empty, &none, &some);
                    self.begin(&none);
                    self.jump(&done);
                    self.begin(&some);
                    let pointer = self.value(format!(
                        "getelementptr inbounds {}, ptr {node}, i32 0, i32 {tag_field}",
                        node_type(ty, self.module)
                    ));
                    let tag = self.value(format!("load i32, ptr {pointer}"));
                    self.jump(&done);
                    self.begin(&done);
                    self.value(format!("phi i32 [ {case}, %{none} ], [ {tag}, %{some} ]"))
                } else {
                    let pointer = self.value(format!(
                        "getelementptr inbounds {}, ptr {node}, i32 0, i32 {tag_field}",
                        node_type(ty, self.module)
                    ));
                    self.value(format!("load i32, ptr {pointer}"))
                }
            }
        }
    }

    pub(super) fn drop_recursive(&mut self, ty: &Type, value: &str) {
        let identity = codegen_identity(ty);
        self.globals.recursive_types.insert(identity.clone());
        match node_layout(ty, self.module) {
            NodeLayout::Generic => {
                if let Some(DropPending::Generic(pending)) = &self.drop_pending {
                    let pending = pending.clone();
                    self.instruction(format!(
                        "call void @tz.rec.enqueue(ptr {value}, ptr {pending})"
                    ));
                } else {
                    self.instruction(format!("call void @tz.rec.drop(ptr {value})"));
                }
            }
            NodeLayout::HeaderlessTagged { .. } | NodeLayout::HeaderlessTagless { .. } => {
                if let Some(DropPending::SelfOnly { target, collector }) = &self.drop_pending
                    && *target == identity
                {
                    match collector {
                        DropCollector::Single(next_slot) => {
                            let next_slot = next_slot.clone();
                            self.instruction(format!("store ptr {value}, ptr {next_slot}"));
                        }
                        DropCollector::Pair { first, second } => {
                            let first = first.clone();
                            let second = second.clone();
                            let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                            let take = self.label();
                            let set_first = self.label();
                            let set_second = self.label();
                            let skip = self.label();
                            self.branch(&nonnull, &take, &skip);

                            self.begin(&take);
                            let existing = self.value(format!("load ptr, ptr {first}"));
                            let empty = self.value(format!("icmp eq ptr {existing}, null"));
                            self.branch(&empty, &set_first, &set_second);

                            self.begin(&set_first);
                            self.instruction(format!("store ptr {value}, ptr {first}"));
                            self.jump(&skip);

                            self.begin(&set_second);
                            self.instruction(format!("store ptr {value}, ptr {second}"));
                            self.jump(&skip);

                            self.begin(&skip);
                        }
                        DropCollector::Many {
                            buf,
                            count,
                            capacity,
                        } => {
                            let buf = buf.clone();
                            let count = count.clone();
                            let capacity = *capacity;
                            let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                            let save = self.label();
                            let skip = self.label();
                            self.branch(&nonnull, &save, &skip);

                            self.begin(&save);
                            let idx = self.value(format!("load i64, ptr {count}"));
                            let slot = self.value(format!(
                                "getelementptr inbounds [{capacity} x ptr], ptr {buf}, i64 0, i64 {idx}"
                            ));
                            self.instruction(format!("store ptr {value}, ptr {slot}"));
                            let idx1 = self.value(format!("add nuw nsw i64 {idx}, 1"));
                            self.instruction(format!("store i64 {idx1}, ptr {count}"));
                            self.jump(&skip);

                            self.begin(&skip);
                        }
                    }
                } else {
                    self.instruction(format!(
                        "call void {}(ptr {value})",
                        action(ty, self.module, "drop")
                    ));
                }
            }
        }
    }

    pub(super) fn clone_recursive(&mut self, ty: &Type, value: &str) -> String {
        let identity = codegen_identity(ty);
        self.globals.recursive_types.insert(identity.clone());
        match node_layout(ty, self.module) {
            NodeLayout::Generic => {
                if let Some(ClonePending::Generic(pending)) = &self.clone_pending {
                    let pending = pending.clone();
                    self.value(format!(
                        "call ptr @tz.rec.clone.enqueue(ptr {value}, ptr {pending})"
                    ))
                } else {
                    self.value(format!("call ptr @tz.rec.clone(ptr {value})"))
                }
            }
            NodeLayout::HeaderlessTagged { .. } | NodeLayout::HeaderlessTagless { .. } => {
                if let Some(ClonePending::SelfOnly { target, worklist }) = &self.clone_pending
                    && *target == identity
                {
                    let worklist = worklist.clone();
                    let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                    let entry = self.block.clone();
                    let copy = self.label();
                    let done = self.label();
                    let size = node_alloc_size(ty, self.module);
                    match worklist {
                        CloneWorklist::Single { next_dst, next_src } => {
                            self.branch(&nonnull, &copy, &done);
                            self.begin(&copy);
                            let child_dst = self.value(format!("call ptr @tz.alloc(i64 {size})"));
                            self.instruction(format!("store ptr {child_dst}, ptr {next_dst}"));
                            self.instruction(format!("store ptr {value}, ptr {next_src}"));
                            self.jump(&done);
                            self.begin(&done);
                            self.value(format!(
                                "phi ptr [ null, %{entry} ], [ {child_dst}, %{copy} ]"
                            ))
                        }
                        CloneWorklist::Multi {
                            stack_dst,
                            stack_src,
                            sp,
                            spill,
                        } => {
                            let push_inline = self.label();
                            let push_spill = self.label();
                            let pushed = self.label();
                            self.branch(&nonnull, &copy, &done);

                            self.begin(&copy);
                            let child_dst = self.value(format!("call ptr @tz.alloc(i64 {size})"));
                            let sp_val = self.value(format!("load i64, ptr {sp}"));
                            let fits =
                                self.value(format!("icmp ult i64 {sp_val}, {INLINE_STACK_CAP}"));
                            self.branch(&fits, &push_inline, &push_spill);

                            self.begin(&push_inline);
                            let d_ptr = self.value(format!(
                                "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack_dst}, i64 0, i64 {sp_val}"
                            ));
                            let s_ptr = self.value(format!(
                                "getelementptr inbounds [{INLINE_STACK_CAP} x ptr], ptr {stack_src}, i64 0, i64 {sp_val}"
                            ));
                            self.instruction(format!("store ptr {child_dst}, ptr {d_ptr}"));
                            self.instruction(format!("store ptr {value}, ptr {s_ptr}"));
                            let sp1 = self.value(format!("add nuw nsw i64 {sp_val}, 1"));
                            self.instruction(format!("store i64 {sp1}, ptr {sp}"));
                            self.jump(&pushed);

                            self.begin(&push_spill);
                            let old_spill = self.value(format!("load ptr, ptr {spill}"));
                            self.instruction(format!("store ptr {old_spill}, ptr {child_dst}"));
                            let slot1 = self.value(format!(
                                "getelementptr inbounds ptr, ptr {child_dst}, i64 1"
                            ));
                            self.instruction(format!("store ptr {value}, ptr {slot1}"));
                            self.instruction(format!("store ptr {child_dst}, ptr {spill}"));
                            self.jump(&pushed);

                            self.begin(&pushed);
                            self.jump(&done);

                            self.begin(&done);
                            self.value(format!(
                                "phi ptr [ null, %{entry} ], [ {child_dst}, %{pushed} ]"
                            ))
                        }
                    }
                } else {
                    self.value(format!(
                        "call ptr {}(ptr {value})",
                        action(ty, self.module, "clone")
                    ))
                }
            }
        }
    }
}
