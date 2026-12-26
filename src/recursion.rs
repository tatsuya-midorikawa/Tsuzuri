use super::*;

pub(super) fn single_references(
    expression: &TypedExpr,
    classes: &Classes,
    names: &Names,
    types: &TypeContext<'_>,
    caller: usize,
) -> Result<Vec<usize>, Diagnostic> {
    let mut edges = BTreeSet::new();
    collect_references(expression, classes, names, types, &mut edges, caller)?;
    Ok(edges.into_iter().collect())
}

pub(super) fn has_open_targets(
    expression: &TypedExpr,
    classes: &Classes,
    types: &TypeContext<'_>,
) -> bool {
    let mut stack = vec![expression];
    while let Some(expr) = stack.pop() {
        if matches!(
            &expr.kind,
            TypedExprKind::TypeFunction(tf) if matches!(tf.receiver, Type::Variable(_))
        ) || classes.has_open_recursion_target(expr, types)
        {
            return true;
        }
        stack.extend(expr.children());
    }
    false
}

pub(super) fn check_graph_only(
    functions: &[CheckedFunction],
    declarations: &[(String, FunctionDecl)],
    graph: &[Vec<usize>],
) -> Result<(), Diagnostic> {
    check_graph(functions, graph, |id| {
        declarations
            .get(id)
            .is_some_and(|(_, declaration)| declaration.recursion.is_none())
    })
}

pub(super) fn type_function_targets(
    tf: &TypedTypeFunction,
    names: &Names,
    types: &TypeContext<'_>,
    span: Span,
    result: &mut BTreeSet<usize>,
) -> Result<(), Diagnostic> {
    let (receiver, name, module) = (&tf.receiver, &tf.name, &tf.module);
    if matches!(receiver, Type::Variable(_)) {
        result.extend(
            names
                .functions
                .values()
                .filter(|info| {
                    info.name
                        .rsplit_once('.')
                        .is_some_and(|(owner, member)| owner == info.module && member == name)
                        && info.visible_from(module)
                        && names.searchable(module, &info.module)
                        && (types.records.iter().any(|record| {
                            record
                                .name
                                .rsplit_once('.')
                                .is_some_and(|(owner, _)| owner == info.module)
                        }) || types
                            .unions
                            .iter()
                            .any(|union| union.module() == info.module))
                })
                .map(|info| info.id),
        );
    } else {
        result.insert(names.member_function(module, receiver, name, types, span)?);
    }
    Ok(())
}

fn collect_references(
    expression: &TypedExpr,
    classes: &Classes,
    names: &Names,
    types: &TypeContext<'_>,
    result: &mut BTreeSet<usize>,
    caller: usize,
) -> Result<(), Diagnostic> {
    if let TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::GenericFunction(id, _) =
        expression.kind
    {
        result.insert(id);
    }
    if let TypedExprKind::TypeFunction(tf) = &expression.kind {
        type_function_targets(tf, names, types, expression.span, result)?;
    }
    result.extend(classes.recursion_targets(expression, types, caller));
    for child in expression.children() {
        collect_references(child, classes, names, types, result, caller)?;
    }
    Ok(())
}

pub(super) fn check_with_precomputed(
    functions: &[CheckedFunction],
    declarations: &[(String, FunctionDecl)],
    classes: &Classes,
    names: &Names,
    types: &TypeContext<'_>,
    precomputed: &[Option<Vec<usize>>],
) -> Result<Vec<Vec<usize>>, Diagnostic> {
    let graph: Vec<_> = functions
        .iter()
        .enumerate()
        .map(|(caller, function)| {
            if let Some(Some(cached)) = precomputed.get(caller) {
                return Ok(cached.clone());
            }
            single_references(&function.body, classes, names, types, caller)
        })
        .collect::<Result<_, Diagnostic>>()?;
    check_graph_only(functions, declarations, &graph)?;
    Ok(graph)
}

pub(super) fn specialized_edges(function: &CheckedFunction, spec_count: usize) -> Vec<usize> {
    fn visit(expr: &TypedExpr, spec_count: usize, targets: &mut BTreeSet<usize>) {
        if let TypedExprKind::Function(FunctionRef::User(callee)) = expr.kind
            && callee < spec_count
        {
            targets.insert(callee);
        }
        let _ = expr.try_for_each_child(&mut |child| {
            visit(child, spec_count, targets);
            Ok(())
        });
    }
    let mut targets = BTreeSet::new();
    visit(&function.body, spec_count, &mut targets);
    targets.into_iter().collect()
}

pub(super) fn check_specialized_graph(
    functions: &[CheckedFunction],
    graph: &[Vec<usize>],
    requires_rec: &[bool],
) -> Result<(), Diagnostic> {
    check_graph(functions, graph, |id| requires_rec[id])
}

#[allow(dead_code)]
pub(super) fn check_specialized(
    functions: &[CheckedFunction],
    requires_rec: &[bool],
) -> Result<Vec<Vec<usize>>, Diagnostic> {
    let count = functions.len();
    let graph: Vec<_> = functions
        .iter()
        .map(|function| specialized_edges(function, count))
        .collect();
    check_specialized_graph(functions, &graph, requires_rec)?;
    Ok(graph)
}

fn check_graph(
    functions: &[CheckedFunction],
    graph: &[Vec<usize>],
    requires_rec: impl Fn(usize) -> bool,
) -> Result<(), Diagnostic> {
    let mut reverse = vec![Vec::new(); graph.len()];
    for (caller, edges) in graph.iter().enumerate() {
        for &callee in edges {
            reverse[callee].push(caller);
        }
    }
    let mut visited = vec![false; graph.len()];
    let mut order = Vec::with_capacity(graph.len());
    let mut stack = Vec::new();
    for root in 0..graph.len() {
        if visited[root] {
            continue;
        }
        stack.push((root, false));
        while let Some((node, finishing)) = stack.pop() {
            if finishing {
                order.push(node);
            } else if !std::mem::replace(&mut visited[node], true) {
                stack.push((node, true));
                stack.extend(graph[node].iter().rev().map(|&next| (next, false)));
            }
        }
    }
    visited.fill(false);
    for root in order.into_iter().rev() {
        if std::mem::replace(&mut visited[root], true) {
            continue;
        }
        let mut component = vec![root];
        let mut next = 0;
        while next < component.len() {
            for &caller in &reverse[component[next]] {
                if !std::mem::replace(&mut visited[caller], true) {
                    component.push(caller);
                }
            }
            next += 1;
        }
        if component.len() > 1 || graph[root].contains(&root) {
            let has_user = component
                .iter()
                .any(|&id| functions[id].origin.module == ModuleOrigin::User);
            for id in component {
                if has_user && functions[id].origin.module == ModuleOrigin::Std {
                    continue;
                }
                if requires_rec(id) {
                    let subject = crate::check::effects::display_name(functions, id);
                    let what = if let Some(rest) = subject.strip_prefix("the ") {
                        format!("recursive {rest}")
                    } else {
                        format!("recursive function {subject}")
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::MissingRecMarker,
                        format!(
                            "{what} requires 'rec' on its declaration and definition (or 'and' in a recursive group)"
                        ),
                        functions[id].span,
                    ));
                }
            }
        }
    }
    Ok(())
}
