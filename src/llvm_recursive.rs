use super::drop_plan::Owned;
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
        let node = if let Some(reused) = self.try_reuse_recursive_cell(ty) {
            reused
        } else {
            self.value(format!(
                "call ptr @tz.alloc(i64 {})",
                node_alloc_size(ty, self.module)
            ))
        };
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
                    if self.try_fast_drop_empty_shell(ty, value) {
                        return;
                    }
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

    fn can_reuse_cell(&self, ty: &Type) -> bool {
        const MAX_REUSE_IR_LINES: usize = 4_000;
        let Type::Union(id, _) = ty else {
            return false;
        };
        if self.module.unions[*id].user_drop || self.lines.len() > MAX_REUSE_IR_LINES {
            return false;
        }
        if !matches!(
            node_layout(ty, self.module),
            NodeLayout::HeaderlessTagged { .. } | NodeLayout::HeaderlessTagless { .. }
        ) {
            return false;
        }
        self.drop_pending.is_none()
            && self.clone_pending.is_none()
            && (self.symbol.starts_with("@tz.fn.") || self.symbol.starts_with("@tz.specialized."))
            && self.try_targets.is_empty()
            && crate::check::domain_calls(self.module).is_empty()
    }

    fn has_scope_candidate(&self, target_identity: &Type) -> bool {
        self.scopes
            .iter()
            .flatten()
            .any(|Owned { ty: slot_ty, .. }| {
                codegen_identity(slot_ty) == *target_identity
                    || matches!(
                        slot_ty,
                        Type::Tuple(elems)
                            if elems.iter().any(|e| codegen_identity(e) == *target_identity)
                    )
            })
    }

    fn collect_drop_leaves(
        &self,
        cur_ty: &Type,
        path: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
        ok: &mut bool,
    ) {
        let types = self.module.types();
        if !*ok || !cur_ty.needs_drop(&types) {
            return;
        }
        if out.len() >= 64 {
            *ok = false;
            return;
        }
        match cur_ty {
            Type::Tuple(elements) => {
                for (index, element) in elements.iter().enumerate() {
                    if element.needs_drop(&types) {
                        path.push(index);
                        self.collect_drop_leaves(element, path, out, ok);
                        path.pop();
                    }
                }
            }
            Type::Record(rec_id, rec_args)
                if !self.module.records[*rec_id].user_drop
                    && self.module.records[*rec_id].packed.is_none() =>
            {
                for (index, field) in types
                    .record_fields(*rec_id, rec_args)
                    .into_iter()
                    .enumerate()
                {
                    if field.needs_drop(&types) {
                        let pos = self.field_slot(cur_ty, index);
                        path.push(pos);
                        self.collect_drop_leaves(&field, path, out, ok);
                        path.pop();
                    }
                }
            }
            Type::FixedArray(element, _) => {
                if element.needs_drop(&types) {
                    let len = fixed_length(cur_ty);
                    if out.len().saturating_add(len) > 64 {
                        *ok = false;
                        return;
                    }
                    for index in 0..len {
                        path.push(index);
                        self.collect_drop_leaves(element, path, out, ok);
                        path.pop();
                    }
                }
            }
            _ => out.push(path.clone()),
        }
    }

    fn case_specs(&self, ty: &Type) -> Vec<Option<CaseSpec>> {
        let Type::Union(union_id, union_args) = ty else {
            unreachable!()
        };
        let empty = empty_case(ty, self.module);
        self.module
            .types()
            .union_payloads(*union_id, union_args)
            .into_iter()
            .enumerate()
            .map(|(case_id, payload)| {
                if Some(case_id) == empty {
                    return None;
                }
                let mut leaves = Vec::new();
                let mut ok = true;
                if let Some(payload_ty) = payload {
                    self.collect_drop_leaves(&payload_ty, &mut Vec::new(), &mut leaves, &mut ok);
                }
                if !ok || leaves.len() > 64 {
                    return None;
                }
                let required_mask = match leaves.len() {
                    0 => 0,
                    64 => u64::MAX,
                    n => (1u64 << n) - 1,
                };
                Some(CaseSpec {
                    leaves,
                    required_mask,
                })
            })
            .collect()
    }

    fn eligible_scrutinees(&self, target_identity: &Type) -> Vec<ReuseSource> {
        const MAX_TUPLE_BYTES: usize = 4_096;
        if !self.has_scope_candidate(target_identity) {
            return Vec::new();
        }
        let mut use_counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut def_depths: BTreeMap<usize, usize> = BTreeMap::new();
        for param in &self.function.parameters {
            if !param.mutable {
                def_depths.insert(param.id, 0);
            }
        }
        let mut matches: Vec<(&crate::check::TypedMatch, usize)> = Vec::new();
        collect_ast_facts(
            &self.function.body,
            0,
            &mut use_counts,
            &mut def_depths,
            &mut matches,
        );

        let types = self.module.types();
        let mut allowed_scalar_slots: BTreeMap<String, usize> = BTreeMap::new();
        let mut allowed_tuple_elems: BTreeMap<(String, usize), usize> = BTreeMap::new();

        for (m, match_depth) in matches {
            let mut pattern_subject_uses = 0usize;
            let mut arms_ok = true;
            for arm in &m.arms {
                if let Some(guard) = &arm.guard
                    && expr_constructs_identity(guard, target_identity)
                {
                    arms_ok = false;
                    break;
                }
                for alt in &arm.alternatives {
                    for step in &alt.steps {
                        let step_expr = step.expression();
                        pattern_subject_uses += count_local_in(step_expr, m.local.id);
                        if expr_constructs_identity(step_expr, target_identity) {
                            arms_ok = false;
                            break;
                        }
                    }
                    if !arms_ok {
                        break;
                    }
                    for (binding, proj) in &alt.bindings {
                        pattern_subject_uses += count_local_in(proj, m.local.id);
                        if arm.views(binding, &types)
                            || self.last_uses.views_readonly_copy(binding.id)
                            || expr_has_borrow_or_slice(proj)
                        {
                            arms_ok = false;
                            break;
                        }
                        if matches!(proj.kind, TypedExprKind::Local(id) if id == m.local.id)
                            && (alt.bindings.len() != 1
                                || (binding.ty.is_copy(&types)
                                    && !self.last_uses.moves_binding(binding.span)))
                        {
                            arms_ok = false;
                            break;
                        }
                        if let TypedExprKind::Field(inner, field_idx) = &proj.kind
                            && matches!(inner.kind, TypedExprKind::Local(id) if id == m.local.id)
                            && ((binding.ty.is_copy(&types)
                                && !self.last_uses.moves_binding(binding.span))
                                || alt
                                    .bindings
                                    .iter()
                                    .filter(|(_, other)| {
                                        proj_touches_tuple_field(other, m.local.id, *field_idx)
                                    })
                                    .count()
                                    != 1)
                        {
                            arms_ok = false;
                            break;
                        }
                    }
                    if !arms_ok {
                        break;
                    }
                }
                if !arms_ok {
                    break;
                }
            }
            if !arms_ok || use_counts.get(&m.local.id).copied().unwrap_or(0) != pattern_subject_uses
            {
                continue;
            }

            if !is_ast_place(&m.value) {
                let id = m.local.id;
                if self.borrowed_locals.contains(&id)
                    || self.mutable_locals.contains(&id)
                    || self.mutated_locals.contains(&id)
                    || self.frame_locals.contains_key(&id)
                {
                    continue;
                }
                let Some(slot) = self.locals.get(&id) else {
                    continue;
                };
                if self.frame_slots.contains_key(slot) {
                    continue;
                }
                if codegen_identity(&m.local.ty) == *target_identity {
                    if self
                        .allocas
                        .iter()
                        .any(|a| a.starts_with(&format!("{slot} = alloca ptr")))
                    {
                        allowed_scalar_slots.insert(slot.clone(), id);
                    }
                } else if let Type::Tuple(elems) = &m.local.ty
                    && layout_bound(&m.local.ty, self.module, false).0 <= MAX_TUPLE_BYTES
                    && self
                        .allocas
                        .iter()
                        .any(|a| a.starts_with(&format!("{slot} = alloca ")))
                {
                    for (idx, elem_ty) in elems.iter().enumerate() {
                        if codegen_identity(elem_ty) == *target_identity {
                            allowed_tuple_elems.insert((slot.clone(), idx), id);
                        }
                    }
                }
            } else if let TypedExprKind::Local(owner_id) = m.value.kind {
                if def_depths.get(&owner_id) != Some(&match_depth)
                    || use_counts.get(&owner_id) != Some(&1)
                    || self.borrowed_locals.contains(&owner_id)
                    || self.mutable_locals.contains(&owner_id)
                    || self.mutated_locals.contains(&owner_id)
                    || self.frame_locals.contains_key(&owner_id)
                    || codegen_identity(&m.value.ty) != *target_identity
                {
                    continue;
                }
                let Some(slot) = self.locals.get(&owner_id) else {
                    continue;
                };
                if !self.frame_slots.contains_key(slot)
                    && self
                        .allocas
                        .iter()
                        .any(|a| a.starts_with(&format!("{slot} = alloca ptr")))
                {
                    allowed_scalar_slots.insert(slot.clone(), owner_id);
                }
            }
        }

        if allowed_scalar_slots.is_empty() && allowed_tuple_elems.is_empty() {
            return Vec::new();
        }

        let mut seen_slots: BTreeSet<String> = BTreeSet::new();
        let mut sources = Vec::new();
        for (scope_idx, scope) in self.scopes.iter().enumerate().rev() {
            for Owned {
                slot,
                ty: slot_ty,
                of,
                ..
            } in scope.iter().rev()
            {
                if !seen_slots.insert(slot.clone()) {
                    continue;
                }
                let owner_id = of.as_ref().map(|(id, _)| *id);
                if let Some(&expected_id) = allowed_scalar_slots.get(slot)
                    && owner_id == Some(expected_id)
                    && codegen_identity(slot_ty) == *target_identity
                {
                    sources.push(ReuseSource::Scalar {
                        slot: slot.clone(),
                        scope_idx,
                    });
                } else if let Type::Tuple(elems) = slot_ty {
                    let tuple_ty = self.ty(slot_ty);
                    for (elem, elem_ty) in elems.iter().enumerate().rev() {
                        if let Some(owner) = owner_id
                            && codegen_identity(elem_ty) == *target_identity
                            && allowed_tuple_elems.get(&(slot.clone(), elem)) == Some(&owner)
                        {
                            sources.push(ReuseSource::TupleElem {
                                slot: slot.clone(),
                                tuple_ty: tuple_ty.clone(),
                                elem,
                                scope_idx,
                            });
                        }
                    }
                }
            }
        }
        sources
    }

    fn try_reuse_recursive_cell(&mut self, ty: &Type) -> Option<String> {
        if !self.can_reuse_cell(ty) {
            return None;
        }
        let target_identity = codegen_identity(ty);
        let candidates = self.eligible_scrutinees(&target_identity);
        if candidates.is_empty() {
            return None;
        }
        let cfg = self.analyze_scrutinee_cfg(ty, &candidates);
        let chosen = candidates
            .iter()
            .enumerate()
            .find(|(idx, src)| {
                matches!(src, ReuseSource::Scalar { .. })
                    && cfg.end_states[*idx]
                        == SlotState::EmptyShell {
                            guaranteed_nonnull: true,
                        }
            })
            .or_else(|| {
                candidates.iter().enumerate().find(|(idx, src)| {
                    matches!(src, ReuseSource::TupleElem { .. })
                        && cfg.end_states[*idx]
                            == SlotState::EmptyShell {
                                guaranteed_nonnull: true,
                            }
                })
            })
            .or_else(|| {
                candidates.iter().enumerate().find(|(idx, _)| {
                    cfg.end_states[*idx]
                        == SlotState::EmptyShell {
                            guaranteed_nonnull: false,
                        }
                })
            });

        let (cand_idx, source) = chosen?;
        let guaranteed_nonnull = matches!(
            cfg.end_states[cand_idx],
            SlotState::EmptyShell {
                guaranteed_nonnull: true
            }
        );
        // The cell leaves its slot behind the back of the drop plan, perhaps after a test for null.
        let (ReuseSource::Scalar { slot, .. } | ReuseSource::TupleElem { slot, .. }) = source;
        self.make_slot_dynamic(&slot.clone());
        let slot_ptr = match source {
            ReuseSource::Scalar { slot, .. } => slot.clone(),
            ReuseSource::TupleElem {
                slot,
                tuple_ty,
                elem,
                ..
            } => self.value(format!(
                "getelementptr inbounds {tuple_ty}, ptr {slot}, i32 0, i32 {elem}"
            )),
        };
        if guaranteed_nonnull {
            let node = self.value(format!("load ptr, ptr {slot_ptr}"));
            self.instruction(format!("store ptr null, ptr {slot_ptr}"));
            Some(node)
        } else {
            let cand = self.value(format!("load ptr, ptr {slot_ptr}"));
            let hit = self.value(format!("icmp ne ptr {cand}, null"));
            let hit_lbl = self.label();
            let miss_lbl = self.label();
            let done_lbl = self.label();
            self.branch(&hit, &hit_lbl, &miss_lbl);

            self.begin(&hit_lbl);
            self.instruction(format!("store ptr null, ptr {slot_ptr}"));
            self.jump(&done_lbl);

            self.begin(&miss_lbl);
            let fresh = self.value(format!(
                "call ptr @tz.alloc(i64 {})",
                node_alloc_size(ty, self.module)
            ));
            self.jump(&done_lbl);

            self.begin(&done_lbl);
            Some(self.value(format!(
                "phi ptr [ {cand}, %{hit_lbl} ], [ {fresh}, %{miss_lbl} ]"
            )))
        }
    }

    fn try_fast_drop_empty_shell(&mut self, ty: &Type, value: &str) -> bool {
        if !self.can_reuse_cell(ty) {
            return false;
        }
        let Some(last_raw) = self.lines.last() else {
            return false;
        };
        let last = clean_ir_inst(last_raw);
        let lhs_prefix = format!("{value} = ");
        let Some(rhs) = last.strip_prefix(&lhs_prefix) else {
            return false;
        };
        if !rhs.starts_with("load ptr, ptr ") && !rhs.starts_with("extractvalue ") {
            return false;
        }
        let target_identity = codegen_identity(ty);
        let candidates = self.eligible_scrutinees(&target_identity);
        if candidates.is_empty() {
            return false;
        }
        let cfg = self.analyze_scrutinee_cfg(ty, &candidates);
        match cfg.loaded_values.get(value).copied() {
            Some(SlotState::Null) => true,
            Some(SlotState::EmptyShell {
                guaranteed_nonnull: true,
            }) => {
                self.instruction(format!("call void @tz.free(ptr {value})"));
                true
            }
            Some(SlotState::EmptyShell {
                guaranteed_nonnull: false,
            }) => {
                let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                let free_lbl = self.label();
                let done_lbl = self.label();
                self.branch(&nonnull, &free_lbl, &done_lbl);
                self.begin(&free_lbl);
                self.instruction(format!("call void @tz.free(ptr {value})"));
                self.jump(&done_lbl);
                self.begin(&done_lbl);
                true
            }
            _ => false,
        }
    }

    fn analyze_scrutinee_cfg(&self, ty: &Type, candidates: &[ReuseSource]) -> CfgAnalysisResult {
        let Type::Union(union_id, _) = ty else {
            unreachable!()
        };
        let total_cases = self.module.unions[*union_id].cases.len();
        let empty_idx = empty_case(ty, self.module);
        let layout = node_layout(ty, self.module);
        let has_tag = !matches!(layout, NodeLayout::HeaderlessTagless { .. });
        let tagless_payload_case = match layout {
            NodeLayout::HeaderlessTagless { payload_case, .. } => Some(payload_case),
            _ => None,
        };
        let node_ty = node_type(ty, self.module);
        let specs = self.case_specs(ty);
        let loop_enclosed: Vec<bool> = candidates
            .iter()
            .map(|c| {
                self.loop_targets
                    .iter()
                    .any(|lt| lt.scope_base > c.scope_idx())
            })
            .collect();

        // Partition `self.lines` into basic blocks, stopping each block after its first terminator.
        let mut blocks: Vec<IrBlock<'_>> = vec![IrBlock {
            name: "loop",
            insts: Vec::new(),
            term: IrTerm::Open,
            has_backedge_phi: false,
        }];
        let mut block_index: BTreeMap<&str, usize> = BTreeMap::from([("loop", 0usize)]);
        let mut closed = false;
        let mut line_idx = 0usize;
        while line_idx < self.lines.len() {
            let raw = self.lines[line_idx].as_str();
            let trimmed = raw.trim();
            if !raw.starts_with(' ')
                && let Some(label) = trimmed.strip_suffix(':')
            {
                let idx = blocks.len();
                block_index.insert(label, idx);
                blocks.push(IrBlock {
                    name: label,
                    insts: Vec::new(),
                    term: IrTerm::Open,
                    has_backedge_phi: false,
                });
                closed = false;
                line_idx += 1;
                continue;
            }
            if closed {
                line_idx += 1;
                continue;
            }
            let inst = clean_ir_inst(raw);
            let cur_idx = blocks.len() - 1;
            if let Some(rest) = inst.strip_prefix("switch i32 ")
                && let Some((sel_part, def_part)) = rest.split_once(", label %")
                && let Some(def_lbl) = def_part.strip_suffix(" [")
            {
                let selector = sel_part.trim();
                let mut cases = Vec::new();
                line_idx += 1;
                while line_idx < self.lines.len() {
                    let arm_inst = clean_ir_inst(&self.lines[line_idx]);
                    if arm_inst == "]" {
                        break;
                    }
                    if let Some(arm_rest) = arm_inst.strip_prefix("i32 ")
                        && let Some((num_str, target_lbl)) = arm_rest.split_once(", label %")
                        && let Ok(num) = num_str.trim().parse::<usize>()
                    {
                        cases.push((num, target_lbl.trim()));
                    }
                    line_idx += 1;
                }
                blocks[cur_idx].term = IrTerm::Switch {
                    selector,
                    default: def_lbl.trim(),
                    cases,
                };
                closed = true;
                line_idx += 1;
                continue;
            }
            if let Some(target) = inst.strip_prefix("br label %") {
                blocks[cur_idx].term = IrTerm::Jump(target.trim());
                closed = true;
                line_idx += 1;
                continue;
            }
            if let Some(rest) = inst.strip_prefix("br i1 ")
                && let Some((cond, labels)) = rest.split_once(", label %")
                && let Some((yes, no)) = labels.split_once(", label %")
            {
                blocks[cur_idx].term = IrTerm::Cond {
                    cond: cond.trim(),
                    yes: yes.trim(),
                    no: no.trim(),
                };
                closed = true;
                line_idx += 1;
                continue;
            }
            if inst == "ret void" || inst.starts_with("ret ") || inst == "unreachable" {
                blocks[cur_idx].term = IrTerm::Exit;
                closed = true;
                line_idx += 1;
                continue;
            }
            if let Some((_, rhs)) = inst.split_once(" = ")
                && rhs.starts_with("phi ")
            {
                for part in rhs.split('[') {
                    if let Some((_, after_pct)) = part.split_once('%') {
                        let pred = after_pct.split([']', ' ', ',']).next().unwrap_or_default();
                        if pred != "entry"
                            && block_index.get(pred).is_none_or(|&p_idx| p_idx >= cur_idx)
                        {
                            blocks[cur_idx].has_backedge_phi = true;
                        }
                    }
                }
            }
            blocks[cur_idx].insts.push(inst);
            line_idx += 1;
        }

        let num_cands = candidates.len();
        let num_blocks = blocks.len();
        let mut in_states: Vec<Vec<SlotState>> =
            vec![vec![SlotState::Unvisited; num_cands]; num_blocks];
        in_states[0] = vec![SlotState::Unknown; num_cands];
        let mut in_backedge: Vec<bool> = vec![false; num_blocks];
        if blocks[0].has_backedge_phi {
            in_backedge[0] = true;
        }

        let mut val_origins: BTreeMap<String, ValOrigin> = BTreeMap::new();
        let mut cond_origins: BTreeMap<String, CondOrigin> = BTreeMap::new();
        let mut ptr_forwards: BTreeMap<String, Option<ValOrigin>> = BTreeMap::new();
        // GC64: populate `ptr_forwards` over every block in textual order before the worklist so a
        // slot names a leaf only when every store to that slot writes the same `PayloadPath`.
        let mut pre_state = vec![SlotState::Unknown; num_cands];
        let mut pre_loaded = BTreeMap::new();
        let mut pre_tuples = BTreeMap::new();
        for block in &blocks {
            for &inst in &block.insts {
                simulate_inst(
                    inst,
                    candidates,
                    &node_ty,
                    has_tag,
                    &specs,
                    false,
                    &loop_enclosed,
                    &mut pre_state,
                    &mut val_origins,
                    &mut cond_origins,
                    &mut ptr_forwards,
                    &mut pre_loaded,
                    &mut pre_tuples,
                );
            }
        }
        val_origins.clear();
        cond_origins.clear();

        let mut worklist: std::collections::VecDeque<usize> =
            std::collections::VecDeque::from([0usize]);
        let mut in_queue = vec![false; num_blocks];
        in_queue[0] = true;

        let cur_block_idx = block_index
            .get(self.block.as_str())
            .copied()
            .unwrap_or(num_blocks - 1);
        let mut cur_end_states = vec![SlotState::Unknown; num_cands];
        let mut cur_loaded_values: BTreeMap<String, SlotState> = BTreeMap::new();

        while let Some(b_idx) = worklist.pop_front() {
            in_queue[b_idx] = false;
            if in_states[b_idx].iter().all(|s| *s == SlotState::Unvisited) {
                continue;
            }
            let backedge_here = in_backedge[b_idx] || blocks[b_idx].has_backedge_phi;
            let mut state: Vec<SlotState> = in_states[b_idx]
                .iter()
                .enumerate()
                .map(|(c_idx, &s)| {
                    let s = if s == SlotState::Unvisited {
                        SlotState::Unknown
                    } else {
                        s
                    };
                    if (backedge_here || loop_enclosed[c_idx])
                        && s == (SlotState::EmptyShell {
                            guaranteed_nonnull: true,
                        })
                    {
                        SlotState::EmptyShell {
                            guaranteed_nonnull: false,
                        }
                    } else {
                        s
                    }
                })
                .collect();

            let mut loaded_values: BTreeMap<String, (usize, SlotState)> = BTreeMap::new();
            let mut tuple_snapshots: BTreeMap<String, Vec<(usize, SlotState)>> = BTreeMap::new();

            for &inst in &blocks[b_idx].insts {
                simulate_inst(
                    inst,
                    candidates,
                    &node_ty,
                    has_tag,
                    &specs,
                    backedge_here,
                    &loop_enclosed,
                    &mut state,
                    &mut val_origins,
                    &mut cond_origins,
                    &mut ptr_forwards,
                    &mut loaded_values,
                    &mut tuple_snapshots,
                );
            }

            if b_idx == cur_block_idx {
                cur_end_states.clone_from(&state);
                cur_loaded_values = loaded_values
                    .into_iter()
                    .map(|(k, (_, st))| (k, st))
                    .collect();
            }

            let mut propagate = |target_name: &str, edge_state: Vec<SlotState>| {
                let Some(&t_idx) = block_index.get(target_name) else {
                    return;
                };
                let next_backedge =
                    backedge_here || t_idx <= b_idx || blocks[t_idx].has_backedge_phi;
                let mut changed = false;
                if next_backedge && !in_backedge[t_idx] {
                    in_backedge[t_idx] = true;
                    changed = true;
                }
                for c_idx in 0..num_cands {
                    let mut incoming = edge_state[c_idx];
                    if (in_backedge[t_idx] || loop_enclosed[c_idx])
                        && incoming
                            == (SlotState::EmptyShell {
                                guaranteed_nonnull: true,
                            })
                    {
                        incoming = SlotState::EmptyShell {
                            guaranteed_nonnull: false,
                        };
                    }
                    let merged = meet_slot_state(in_states[t_idx][c_idx], incoming);
                    if merged != in_states[t_idx][c_idx] {
                        in_states[t_idx][c_idx] = merged;
                        changed = true;
                    }
                }
                if changed && !in_queue[t_idx] {
                    in_queue[t_idx] = true;
                    worklist.push_back(t_idx);
                }
            };

            match &blocks[b_idx].term {
                IrTerm::Open | IrTerm::Exit => {}
                IrTerm::Jump(target) => propagate(target, state),
                IrTerm::Cond { cond, yes, no } => {
                    let mut yes_state = state.clone();
                    let mut no_state = state;
                    if let Some(origin) = cond_origins.get(*cond).copied() {
                        match origin {
                            CondOrigin::TagCmp {
                                cand,
                                case_id,
                                is_eq,
                            } => {
                                let nonnull_ok = !backedge_here && !loop_enclosed[cand];
                                let refined =
                                    refine_case_state(case_id, empty_idx, &specs, nonnull_ok);
                                if is_eq {
                                    if yes_state[cand] == SlotState::Unknown {
                                        yes_state[cand] = refined;
                                    }
                                    if total_cases == 2
                                        && case_id < 2
                                        && no_state[cand] == SlotState::Unknown
                                    {
                                        no_state[cand] = refine_case_state(
                                            1 - case_id,
                                            empty_idx,
                                            &specs,
                                            nonnull_ok,
                                        );
                                    }
                                } else {
                                    if no_state[cand] == SlotState::Unknown {
                                        no_state[cand] = refined;
                                    }
                                    if total_cases == 2
                                        && case_id < 2
                                        && yes_state[cand] == SlotState::Unknown
                                    {
                                        yes_state[cand] = refine_case_state(
                                            1 - case_id,
                                            empty_idx,
                                            &specs,
                                            nonnull_ok,
                                        );
                                    }
                                }
                            }
                            CondOrigin::PtrNull { cand, is_eq } => {
                                let nonnull_ok = !backedge_here && !loop_enclosed[cand];
                                if is_eq {
                                    yes_state[cand] = SlotState::Null;
                                    if let Some(p_case) = tagless_payload_case
                                        && no_state[cand] == SlotState::Unknown
                                    {
                                        no_state[cand] = refine_case_state(
                                            p_case, empty_idx, &specs, nonnull_ok,
                                        );
                                    }
                                } else {
                                    no_state[cand] = SlotState::Null;
                                    if let Some(p_case) = tagless_payload_case
                                        && yes_state[cand] == SlotState::Unknown
                                    {
                                        yes_state[cand] = refine_case_state(
                                            p_case, empty_idx, &specs, nonnull_ok,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    propagate(yes, yes_state);
                    propagate(no, no_state);
                }
                IrTerm::Switch {
                    selector,
                    default,
                    cases,
                } => {
                    let tag_cand = match val_origins.get(*selector) {
                        Some(ValOrigin::Tag(cand)) => Some(*cand),
                        _ => None,
                    };
                    for &(case_id, target) in cases {
                        let mut arm_state = state.clone();
                        if let Some(cand) = tag_cand
                            && arm_state[cand] == SlotState::Unknown
                        {
                            let nonnull_ok = !backedge_here && !loop_enclosed[cand];
                            arm_state[cand] =
                                refine_case_state(case_id, empty_idx, &specs, nonnull_ok);
                        }
                        propagate(target, arm_state);
                    }
                    propagate(default, state);
                }
            }
        }

        CfgAnalysisResult {
            end_states: cur_end_states,
            loaded_values: cur_loaded_values,
        }
    }
}

#[derive(Clone, Debug)]
struct CaseSpec {
    leaves: Vec<Vec<usize>>,
    required_mask: u64,
}

#[derive(Clone, Debug)]
enum ReuseSource {
    Scalar {
        slot: String,
        scope_idx: usize,
    },
    TupleElem {
        slot: String,
        tuple_ty: String,
        elem: usize,
        scope_idx: usize,
    },
}

impl ReuseSource {
    fn scope_idx(&self) -> usize {
        match self {
            ReuseSource::Scalar { scope_idx, .. } | ReuseSource::TupleElem { scope_idx, .. } => {
                *scope_idx
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Unvisited,
    Matched { case_id: usize, moved_mask: u64 },
    EmptyShell { guaranteed_nonnull: bool },
    Null,
    Unknown,
}

struct CfgAnalysisResult {
    end_states: Vec<SlotState>,
    loaded_values: BTreeMap<String, SlotState>,
}

struct IrBlock<'a> {
    #[allow(dead_code)]
    name: &'a str,
    insts: Vec<&'a str>,
    term: IrTerm<'a>,
    has_backedge_phi: bool,
}

enum IrTerm<'a> {
    Open,
    Exit,
    Jump(&'a str),
    Cond {
        cond: &'a str,
        yes: &'a str,
        no: &'a str,
    },
    Switch {
        selector: &'a str,
        default: &'a str,
        cases: Vec<(usize, &'a str)>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ValOrigin {
    ElemSlot(usize),
    Node(usize),
    TagPtr(usize),
    Tag(usize),
    PayloadPath(usize, Vec<usize>),
}

#[derive(Clone, Copy, Debug)]
enum CondOrigin {
    TagCmp {
        cand: usize,
        case_id: usize,
        is_eq: bool,
    },
    PtrNull {
        cand: usize,
        is_eq: bool,
    },
}

fn clean_ir_inst(mut line: &str) -> &str {
    while let Some(pos) = line.rfind(", !") {
        line = &line[..pos];
    }
    line = line.trim();
    if let Some(pos) = line.rfind(", align ")
        && !line[pos + 8..].is_empty()
        && line[pos + 8..].bytes().all(|b| b.is_ascii_digit())
    {
        line = &line[..pos];
    }
    line
}

fn meet_slot_state(a: SlotState, b: SlotState) -> SlotState {
    use SlotState::*;
    if a == b {
        return a;
    }
    match (a, b) {
        (Unvisited, x) | (x, Unvisited) => x,
        (
            EmptyShell {
                guaranteed_nonnull: g1,
            },
            EmptyShell {
                guaranteed_nonnull: g2,
            },
        ) => EmptyShell {
            guaranteed_nonnull: g1 && g2,
        },
        (EmptyShell { .. }, Null) | (Null, EmptyShell { .. }) => EmptyShell {
            guaranteed_nonnull: false,
        },
        (
            Matched {
                case_id: c1,
                moved_mask: m1,
            },
            Matched {
                case_id: c2,
                moved_mask: m2,
            },
        ) if c1 == c2 => Matched {
            case_id: c1,
            moved_mask: m1 & m2,
        },
        _ => Unknown,
    }
}

fn refine_case_state(
    case_id: usize,
    empty_idx: Option<usize>,
    specs: &[Option<CaseSpec>],
    nonnull_ok: bool,
) -> SlotState {
    if Some(case_id) == empty_idx {
        return SlotState::Null;
    }
    match specs.get(case_id).and_then(Option::as_ref) {
        Some(spec) if spec.required_mask == 0 => SlotState::EmptyShell {
            guaranteed_nonnull: nonnull_ok,
        },
        Some(_) => SlotState::Matched {
            case_id,
            moved_mask: 0,
        },
        None => SlotState::Unknown,
    }
}

fn parse_last_gep_index(rhs: &str, base_ptr: &str) -> Option<usize> {
    let needle = format!(", ptr {base_ptr}, i32 0, i32 ");
    if let Some((_, idx_str)) = rhs.split_once(&needle) {
        return idx_str.trim().parse::<usize>().ok();
    }
    let needle64 = format!(", ptr {base_ptr}, i64 0, i64 ");
    if let Some((_, idx_str)) = rhs.split_once(&needle64) {
        return idx_str.trim().parse::<usize>().ok();
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn simulate_inst(
    inst: &str,
    candidates: &[ReuseSource],
    node_ty: &str,
    has_tag: bool,
    specs: &[Option<CaseSpec>],
    backedge_here: bool,
    loop_enclosed: &[bool],
    state: &mut [SlotState],
    val_origins: &mut BTreeMap<String, ValOrigin>,
    cond_origins: &mut BTreeMap<String, CondOrigin>,
    ptr_forwards: &mut BTreeMap<String, Option<ValOrigin>>,
    loaded_values: &mut BTreeMap<String, (usize, SlotState)>,
    tuple_snapshots: &mut BTreeMap<String, Vec<(usize, SlotState)>>,
) {
    if let Some((lhs, rhs)) = inst.split_once(" = ") {
        let lhs = lhs.trim();
        let rhs = rhs.trim();
        if let Some(ptr_op) = rhs.strip_prefix("load ptr, ptr ") {
            let ptr_op = ptr_op.trim();
            for (c_idx, src) in candidates.iter().enumerate() {
                if let ReuseSource::Scalar { slot, .. } = src
                    && slot == ptr_op
                {
                    val_origins.insert(lhs.to_owned(), ValOrigin::Node(c_idx));
                    loaded_values.insert(lhs.to_owned(), (c_idx, state[c_idx]));
                    return;
                }
            }
            if let Some(ValOrigin::ElemSlot(c_idx)) = val_origins.get(ptr_op).cloned() {
                val_origins.insert(lhs.to_owned(), ValOrigin::Node(c_idx));
                loaded_values.insert(lhs.to_owned(), (c_idx, state[c_idx]));
                return;
            }
            if let Some(Some(origin)) = ptr_forwards.get(ptr_op) {
                val_origins.insert(lhs.to_owned(), origin.clone());
                return;
            }
            return;
        }
        if rhs.starts_with("load ")
            && let Some((_, ptr_op)) = rhs.rsplit_once(", ptr ")
        {
            let ptr_op = ptr_op.trim();
            let mut snap = Vec::new();
            for (c_idx, src) in candidates.iter().enumerate() {
                if let ReuseSource::TupleElem { slot, tuple_ty, .. } = src
                    && slot == ptr_op
                    && rhs == format!("load {tuple_ty}, ptr {slot}")
                {
                    snap.push((c_idx, state[c_idx]));
                }
            }
            if !snap.is_empty() {
                tuple_snapshots.insert(lhs.to_owned(), snap);
                return;
            }
        }
        if let Some(rest) = rhs.strip_prefix("extractvalue ")
            && let Some((before_comma, idx_str)) = rest.rsplit_once(", ")
            && let Ok(elem_idx) = idx_str.trim().parse::<usize>()
            && let Some((_, agg_val)) = before_comma.rsplit_once(' ')
            && let Some(snap) = tuple_snapshots.get(agg_val.trim())
        {
            for &(c_idx, st) in snap {
                if let ReuseSource::TupleElem { elem, .. } = &candidates[c_idx]
                    && *elem == elem_idx
                {
                    val_origins.insert(lhs.to_owned(), ValOrigin::Node(c_idx));
                    loaded_values.insert(lhs.to_owned(), (c_idx, st));
                    return;
                }
            }
        }
        if let Some(ptr_op) = rhs.strip_prefix("load i32, ptr ")
            && let Some(ValOrigin::TagPtr(c_idx)) = val_origins.get(ptr_op.trim())
        {
            val_origins.insert(lhs.to_owned(), ValOrigin::Tag(*c_idx));
            return;
        }
        if rhs.starts_with("getelementptr inbounds ") {
            for (c_idx, src) in candidates.iter().enumerate() {
                if let ReuseSource::TupleElem {
                    slot,
                    tuple_ty,
                    elem,
                    ..
                } = src
                    && rhs
                        == format!(
                            "getelementptr inbounds {tuple_ty}, ptr {slot}, i32 0, i32 {elem}"
                        )
                {
                    val_origins.insert(lhs.to_owned(), ValOrigin::ElemSlot(c_idx));
                    return;
                }
            }
            let node_prefix = format!("getelementptr inbounds {node_ty}, ptr ");
            if let Some(after) = rhs.strip_prefix(&node_prefix)
                && let Some((base_ptr, field_part)) = after.split_once(", i32 0, i32 ")
                && let Some(ValOrigin::Node(c_idx)) = val_origins.get(base_ptr.trim()).cloned()
            {
                match (has_tag, field_part.trim()) {
                    (true, "0") => {
                        val_origins.insert(lhs.to_owned(), ValOrigin::TagPtr(c_idx));
                    }
                    (true, "1") | (false, "0") => {
                        val_origins
                            .insert(lhs.to_owned(), ValOrigin::PayloadPath(c_idx, Vec::new()));
                    }
                    _ => {}
                }
                return;
            }
            if let Some((_, after_ptr)) = rhs.rsplit_once(", ptr ")
                && let Some((base_ptr, _)) = after_ptr.split_once(',')
                && let Some(ValOrigin::PayloadPath(c_idx, base_path)) =
                    val_origins.get(base_ptr.trim()).cloned()
                && let Some(step) = parse_last_gep_index(rhs, base_ptr.trim())
            {
                let mut next = base_path;
                next.push(step);
                val_origins.insert(lhs.to_owned(), ValOrigin::PayloadPath(c_idx, next));
                return;
            }
            return;
        }
        if let Some(rest) = rhs.strip_prefix("phi i32 ") {
            for part in rest.split('[') {
                if let Some((val_part, _)) = part.split_once(',')
                    && let Some(ValOrigin::Tag(c_idx)) = val_origins.get(val_part.trim())
                {
                    val_origins.insert(lhs.to_owned(), ValOrigin::Tag(*c_idx));
                    return;
                }
            }
            return;
        }
        if let Some(rest) = rhs.strip_prefix("select i1 ")
            && let Some((cond_str, _)) = rest.split_once(',')
            && let Some(CondOrigin::PtrNull { cand, .. }) = cond_origins.get(cond_str.trim())
        {
            val_origins.insert(lhs.to_owned(), ValOrigin::Tag(*cand));
            return;
        }
        if let Some(rest) = rhs.strip_prefix("icmp eq i32 ")
            && let Some((op_a, op_b)) = rest.split_once(", ")
        {
            if let Some(ValOrigin::Tag(cand)) = val_origins.get(op_a.trim())
                && let Ok(case_id) = op_b.trim().parse::<usize>()
            {
                cond_origins.insert(
                    lhs.to_owned(),
                    CondOrigin::TagCmp {
                        cand: *cand,
                        case_id,
                        is_eq: true,
                    },
                );
            }
            return;
        }
        if let Some(rest) = rhs.strip_prefix("icmp ne i32 ")
            && let Some((op_a, op_b)) = rest.split_once(", ")
        {
            if let Some(ValOrigin::Tag(cand)) = val_origins.get(op_a.trim())
                && let Ok(case_id) = op_b.trim().parse::<usize>()
            {
                cond_origins.insert(
                    lhs.to_owned(),
                    CondOrigin::TagCmp {
                        cand: *cand,
                        case_id,
                        is_eq: false,
                    },
                );
            }
            return;
        }
        if let Some(rest) = rhs.strip_prefix("icmp eq ptr ")
            && let Some(ptr_op) = rest.strip_suffix(", null")
            && let Some(ValOrigin::Node(cand)) = val_origins.get(ptr_op.trim())
        {
            cond_origins.insert(
                lhs.to_owned(),
                CondOrigin::PtrNull {
                    cand: *cand,
                    is_eq: true,
                },
            );
            return;
        }
        if let Some(rest) = rhs.strip_prefix("icmp ne ptr ")
            && let Some(ptr_op) = rest.strip_suffix(", null")
            && let Some(ValOrigin::Node(cand)) = val_origins.get(ptr_op.trim())
        {
            cond_origins.insert(
                lhs.to_owned(),
                CondOrigin::PtrNull {
                    cand: *cand,
                    is_eq: false,
                },
            );
        }
        return;
    }

    if let Some(rest) = inst.strip_prefix("store ")
        && let Some((val_part, dst_ptr)) = rest.rsplit_once(", ptr ")
    {
        let val_part = val_part.trim();
        let dst_ptr = dst_ptr.trim();
        let is_zero = val_part == "ptr null"
            || val_part == "ptr zeroinitializer"
            || val_part.ends_with(" zeroinitializer");

        for (c_idx, src) in candidates.iter().enumerate() {
            match src {
                ReuseSource::Scalar { slot, .. } if slot == dst_ptr => {
                    loaded_values.retain(|_, (owner, _)| *owner != c_idx);
                    state[c_idx] = if is_zero {
                        SlotState::Null
                    } else {
                        SlotState::Unknown
                    };
                    return;
                }
                ReuseSource::TupleElem { slot, .. } if slot == dst_ptr => {
                    loaded_values.retain(|_, (owner, _)| *owner != c_idx);
                    state[c_idx] = if is_zero {
                        SlotState::Null
                    } else {
                        SlotState::Unknown
                    };
                }
                _ => {}
            }
        }
        if let Some(ValOrigin::ElemSlot(c_idx)) = val_origins.get(dst_ptr).cloned() {
            loaded_values.retain(|_, (owner, _)| *owner != c_idx);
            state[c_idx] = if is_zero {
                SlotState::Null
            } else {
                SlotState::Unknown
            };
            return;
        }
        if is_zero
            && let Some(ValOrigin::PayloadPath(c_idx, path)) = val_origins.get(dst_ptr).cloned()
        {
            if let SlotState::Matched {
                case_id,
                mut moved_mask,
            } = state[c_idx]
                && let Some(Some(spec)) = specs.get(case_id)
            {
                for (bit, leaf_path) in spec.leaves.iter().enumerate() {
                    if leaf_path.starts_with(&path) {
                        moved_mask |= 1u64 << bit;
                    }
                }
                if moved_mask == spec.required_mask {
                    state[c_idx] = SlotState::EmptyShell {
                        guaranteed_nonnull: !backedge_here && !loop_enclosed[c_idx],
                    };
                } else {
                    state[c_idx] = SlotState::Matched {
                        case_id,
                        moved_mask,
                    };
                }
            }
            return;
        }
        if let Some(src_ptr) = val_part.strip_prefix("ptr ") {
            let src_ptr = src_ptr.trim();
            let mut cleared = false;
            for (c_idx, src) in candidates.iter().enumerate() {
                let matches_slot = match src {
                    ReuseSource::Scalar { slot, .. } | ReuseSource::TupleElem { slot, .. } => {
                        slot == src_ptr
                    }
                };
                if matches_slot
                    || matches!(val_origins.get(src_ptr), Some(ValOrigin::ElemSlot(idx)) if *idx == c_idx)
                {
                    state[c_idx] = SlotState::Unknown;
                    loaded_values.retain(|_, (owner, _)| *owner != c_idx);
                    cleared = true;
                }
            }
            if cleared {
                ptr_forwards.insert(dst_ptr.to_owned(), None);
                return;
            }
            if let Some(origin @ ValOrigin::PayloadPath(..)) = val_origins.get(src_ptr) {
                let origin = origin.clone();
                ptr_forwards
                    .entry(dst_ptr.to_owned())
                    .and_modify(|slot| {
                        if slot.as_ref() != Some(&origin) {
                            *slot = None;
                        }
                    })
                    .or_insert(Some(origin));
            } else {
                ptr_forwards.insert(dst_ptr.to_owned(), None);
            }
        }
    }
}

fn is_ast_place(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Local(_) | TypedExprKind::Dereference(_) => true,
        TypedExprKind::Field(value, _)
        | TypedExprKind::ListTail(value, _)
        | TypedExprKind::UnionPayload { value, .. } => is_ast_place(value),
        TypedExprKind::Index(value, _) => {
            matches!(
                value.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ) && is_ast_place(value)
        }
        _ => false,
    }
}

fn count_local_in(expr: &TypedExpr, target: usize) -> usize {
    let mut count = usize::from(matches!(expr.kind, TypedExprKind::Local(id) if id == target));
    let _ = expr.try_for_each_child(&mut |child| {
        count += count_local_in(child, target);
        Ok(())
    });
    count
}

fn expr_has_borrow_or_slice(expr: &TypedExpr) -> bool {
    let mut found = matches!(
        expr.kind,
        TypedExprKind::Borrow(..) | TypedExprKind::Slice { .. }
    );
    if !found {
        let _ = expr.try_for_each_child(&mut |child| {
            if expr_has_borrow_or_slice(child) {
                found = true;
            }
            Ok(())
        });
    }
    found
}

fn expr_constructs_identity(expr: &TypedExpr, target_identity: &Type) -> bool {
    let mut found = matches!(expr.kind, TypedExprKind::Construct { .. })
        && codegen_identity(&expr.ty) == *target_identity;
    if !found {
        let _ = expr.try_for_each_child(&mut |child| {
            if expr_constructs_identity(child, target_identity) {
                found = true;
            }
            Ok(())
        });
    }
    found
}

fn proj_touches_tuple_field(expr: &TypedExpr, subject: usize, field_idx: usize) -> bool {
    let mut found = matches!(
        &expr.kind,
        TypedExprKind::Field(inner, idx)
            if *idx == field_idx && matches!(inner.kind, TypedExprKind::Local(id) if id == subject)
    );
    if !found {
        let _ = expr.try_for_each_child(&mut |child| {
            if proj_touches_tuple_field(child, subject, field_idx) {
                found = true;
            }
            Ok(())
        });
    }
    found
}

fn collect_ast_facts<'a>(
    expr: &'a TypedExpr,
    loop_depth: usize,
    use_counts: &mut BTreeMap<usize, usize>,
    def_depths: &mut BTreeMap<usize, usize>,
    matches: &mut Vec<(&'a crate::check::TypedMatch, usize)>,
) {
    match &expr.kind {
        TypedExprKind::Local(id) => {
            *use_counts.entry(*id).or_insert(0) += 1;
        }
        TypedExprKind::While { condition, body } => {
            collect_ast_facts(condition, loop_depth + 1, use_counts, def_depths, matches);
            collect_ast_facts(body, loop_depth + 1, use_counts, def_depths, matches);
        }
        TypedExprKind::ForRange(fr) => {
            collect_ast_facts(&fr.start, loop_depth, use_counts, def_depths, matches);
            collect_ast_facts(&fr.step, loop_depth, use_counts, def_depths, matches);
            collect_ast_facts(&fr.finish, loop_depth, use_counts, def_depths, matches);
            if !fr.local.mutable {
                def_depths.insert(fr.local.id, loop_depth + 1);
            }
            collect_ast_facts(&fr.body, loop_depth + 1, use_counts, def_depths, matches);
        }
        TypedExprKind::ForEach(fe) => {
            collect_ast_facts(&fe.source, loop_depth, use_counts, def_depths, matches);
            if !fe.local.mutable {
                def_depths.insert(fe.local.id, loop_depth + 1);
            }
            collect_ast_facts(&fe.body, loop_depth + 1, use_counts, def_depths, matches);
        }
        TypedExprKind::Block { bindings, result } => {
            for (local, init) in bindings {
                collect_ast_facts(init, loop_depth, use_counts, def_depths, matches);
                if !local.mutable {
                    def_depths.insert(local.id, loop_depth);
                }
            }
            collect_ast_facts(result, loop_depth, use_counts, def_depths, matches);
        }
        TypedExprKind::Match(m) => {
            collect_ast_facts(&m.value, loop_depth, use_counts, def_depths, matches);
            if !m.local.mutable {
                def_depths.insert(m.local.id, loop_depth);
            }
            matches.push((m, loop_depth));
            for arm in &m.arms {
                for alt in &arm.alternatives {
                    for step in &alt.steps {
                        if let crate::check::PatternStep::Bind(local, _) = step
                            && !local.mutable
                        {
                            def_depths.insert(local.id, loop_depth);
                        }
                        collect_ast_facts(
                            step.expression(),
                            loop_depth,
                            use_counts,
                            def_depths,
                            matches,
                        );
                    }
                    for (local, proj) in &alt.bindings {
                        collect_ast_facts(proj, loop_depth, use_counts, def_depths, matches);
                        if !local.mutable {
                            def_depths.insert(local.id, loop_depth);
                        }
                    }
                }
                if let Some(guard) = &arm.guard {
                    collect_ast_facts(guard, loop_depth, use_counts, def_depths, matches);
                }
                collect_ast_facts(&arm.body, loop_depth, use_counts, def_depths, matches);
            }
        }
        _ => {
            let _ = expr.try_for_each_child(&mut |child| {
                collect_ast_facts(child, loop_depth, use_counts, def_depths, matches);
                Ok(())
            });
        }
    }
}
