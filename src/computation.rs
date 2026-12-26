use super::*;

const OPERATIONS: &[&str] = &[
    "Bind",
    "Return",
    "ReturnFrom",
    "Yield",
    "YieldFrom",
    "Zero",
    "Combine",
    "Delay",
    "Run",
    "For",
    "While",
    "MergeSources",
    "BindReturn",
    "Bind2",
    "Using",
];

pub(crate) fn is_builder_operation(name: &str) -> bool {
    OPERATIONS.contains(&name)
}

/// The computation builders of `modules`: their public operations by module key, and the keys of
/// the builders that declare each `@alias` name.
pub(super) fn collect_all(
    modules: &[ModuleInput<'_>],
    diagnostics: &mut Diagnostics,
) -> (
    BTreeMap<String, BTreeSet<String>>,
    BTreeMap<String, Vec<String>>,
) {
    let mut builders = BTreeMap::new();
    let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (source, &ModuleInput { name, program, .. }) in modules.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        let collected = (|| {
            let Some(kind) = program.source_kind else {
                return Ok(None);
            };
            if kind != SourceKind::Computation
                && let Some(alias) = program.aliases.first()
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AliasOutsideBuilderFile,
                    format!(
                        "'@alias {}' names a computation builder, so it belongs in a .tc file; move it to the builder's .tc file or remove it",
                        alias.text
                    ),
                    alias.span,
                ));
            }
            if kind != SourceKind::TypeClass {
                if let Some(class) = program.classes.first() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ClassOutsideClassFile,
                        "type class declarations belong in a .tt file; a .tt file may declare multiple classes",
                        class.name.span,
                    ));
                }
            } else {
                let invalid = program
                    .records
                    .first()
                    .map(|record| record.name.span)
                    .or_else(|| program.unions.first().map(|union| union.name.span))
                    .or_else(|| program.type_aliases.first().map(|alias| alias.name.span))
                    .or_else(|| program.constants.first().map(|constant| constant.name.span))
                    .or_else(|| program.externs.first().map(|external| external.name.span))
                    .or_else(|| program.functions.first().map(|function| function.name.span))
                    .or_else(|| program.tests.first().map(|test| test.name_span))
                    .or_else(|| program.benches.first().map(|bench| bench.name_span))
                    .or_else(|| {
                        program
                            .instances
                            .first()
                            .map(|instance| instance.class.span)
                    })
                    .or_else(|| program.entry.as_ref().map(|entry| entry.span));
                if let Some(span) = invalid {
                    return Err(Diagnostic::of(
                        DiagnosticKind::DeclarationInClassFile,
                        "a .tt file contains only type class declarations; put records, unions, type aliases, functions, and instances in .tz or .tc files",
                        span,
                    ));
                }
            }
            if kind == SourceKind::Computation {
                if let Some(entry) = &program.entry {
                    return Err(Diagnostic::of(
                        DiagnosticKind::BuilderFileToplevelCode,
                        "a .tc file implements one builder named after the file; top-level execution belongs in Main.tz",
                        entry.span,
                    ));
                }
                if let Some(function) = program.functions.iter().find(|function| {
                    function.visibility == Visibility::Private
                        && OPERATIONS.contains(&function.name.text.as_str())
                }) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::PrivateBuilderOperation,
                        format!(
                            "builder operation '{}' cannot be private; make the operation public and keep helpers private",
                            function.name.text
                        ),
                        function.name.span,
                    ));
                }
                let methods: BTreeSet<_> = program
                    .functions
                    .iter()
                    .filter(|function| function.visibility == Visibility::Public)
                    .map(|function| function.name.text.clone())
                    .collect();
                if !OPERATIONS
                    .iter()
                    .any(|operation| methods.contains(*operation))
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::BuilderWithoutOperations,
                        "a .tc builder needs at least one computation operation, such as Bind, Return, Yield, or Zero",
                        program
                            .functions
                            .first()
                            .map_or(Span::default().in_source(source), |function| {
                                function.name.span
                            }),
                    ));
                }
                return Ok(Some(methods));
            }
            Ok(None)
        })();
        match collected {
            Ok(Some(methods)) => {
                builders.insert(name.to_owned(), methods);
                for alias in &program.aliases {
                    aliases
                        .entry(alias.text.clone())
                        .or_default()
                        .push(name.to_owned());
                }
            }
            Ok(None) => {}
            Err(error) => diagnostics.push(error),
        }
    }
    (builders, aliases)
}

/// The hole expressions of an interpolated string, kept out of `expand`'s frame.
#[inline(never)]
fn hole_values(interpolation: &mut Interpolation) -> Vec<&mut Expr> {
    interpolation
        .holes
        .iter_mut()
        .map(|hole| &mut hole.value)
        .collect()
}

/// The expressions of `try ... with ... finally` after expanding its arm
/// patterns, kept out of `expand`'s frame.
#[inline(never)]
fn try_children<'a>(
    handled: &'a mut TryExpr,
    names: &Names,
    module: &str,
    pattern_depth: &mut usize,
) -> Result<Vec<&'a mut Expr>, Diagnostic> {
    let TryExpr {
        body,
        arms,
        finally,
    } = handled;
    let mut values = vec![body];
    for arm in arms {
        expand_pattern(&mut arm.pattern, names, module)?;
        *pattern_depth = (*pattern_depth).max(arm.pattern.depth);
        values.extend(arm.guard.iter_mut());
        values.push(&mut arm.body);
    }
    values.extend(finally.iter_mut());
    Ok(values)
}

/// Lowers the computation expressions in `expression`, whose builder names
/// resolve from `module`.
pub(super) fn expand(expression: &mut Expr, names: &Names, module: &str) -> Result<(), Diagnostic> {
    let span = expression.span;
    let mut pattern_depth = 0;
    let children: Vec<&mut Expr> = match &mut expression.kind {
        ExprKind::Computation(builder, body) => {
            expand_block(body, names, module)?;
            if builder.text.starts_with("$implicit") {
                expression.depth = body.depth + 1;
                return bounded_depth(expression.depth, span);
            }
            let lowered = lower_in_module(builder, body, names, module)?;
            expression.depth = lowered.depth;
            expression.kind = ExprKind::ComputationBoundary(Box::new(lowered));
            bounded_depth(expression.depth, span)?;
            return Ok(());
        }
        ExprKind::Record { name, fields }
            if (fields.is_empty() || (fields.len() == 1 && fields[0].shorthand))
                && names.empty_block_is_computation(module, &name.text) =>
        {
            let statements = if let Some(field) = fields.pop() {
                vec![ComputationStatement {
                    span: field.value.span,
                    kind: ComputationStatementKind::Expression(field.value),
                    do_keyword: false,
                }]
            } else {
                Vec::new()
            };
            let body = ComputationBlock {
                statements,
                span,
                depth: 1,
            };
            let lowered = lower_in_module(name, &body, names, module)?;
            expression.depth = lowered.depth;
            expression.kind = ExprKind::ComputationBoundary(Box::new(lowered));
            bounded_depth(expression.depth, span)?;
            return Ok(());
        }
        ExprKind::ComputationBoundary(value) => {
            expand(value, names, module)?;
            expression.depth = value.depth;
            return Ok(());
        }
        ExprKind::Unary(_, value)
        | ExprKind::Lambda(_, value)
        | ExprKind::Routine(value)
        | ExprKind::Checked(value)
        | ExprKind::Field(value, _)
        | ExprKind::OptionalField(value, _)
        | ExprKind::Borrow(value, _, _)
        | ExprKind::Dereference(value, _)
        | ExprKind::FromEnd(value)
        | ExprKind::NewLiteral(value)
        | ExprKind::Cast(value, _) => vec![value],
        ExprKind::Return(value) => value.iter_mut().map(Box::as_mut).collect(),
        ExprKind::Binary(_, left, right)
        | ExprKind::Index(left, right)
        | ExprKind::OptionalIndex(left, right)
        | ExprKind::PostfixAt(left, right)
        | ExprKind::OptionalPostfixAt(left, right)
        | ExprKind::OptionalPipe(left, right)
        | ExprKind::Assign(left, right)
        | ExprKind::CompoundAssign {
            target: left,
            value: right,
            ..
        }
        | ExprKind::NewArray(_, left, right)
        | ExprKind::NewList(_, left, right) => vec![left, right],
        ExprKind::Call(callee, arguments) => {
            std::iter::once(callee.as_mut()).chain(arguments).collect()
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => vec![condition, then_branch, else_branch],
        ExprKind::IfLet(if_let) => {
            expand_pattern(&mut if_let.pattern, names, module)?;
            pattern_depth = if_let.pattern.depth;
            let mut values = vec![&mut if_let.value];
            values.extend(if_let.guard.iter_mut());
            values.push(&mut if_let.then_branch);
            values.push(&mut if_let.else_branch);
            values
        }
        ExprKind::While { condition, body } => vec![condition, body],
        ExprKind::WhileLet(while_let) => {
            expand_pattern(&mut while_let.pattern, names, module)?;
            pattern_depth = while_let.pattern.depth;
            let mut values = vec![&mut while_let.value];
            values.extend(while_let.guard.iter_mut());
            values.push(&mut while_let.body);
            values
        }
        ExprKind::For {
            pattern,
            source,
            body,
        } => {
            expand_pattern(pattern, names, module)?;
            pattern_depth = pattern.depth;
            vec![source, body]
        }
        ExprKind::Range {
            start,
            step,
            finish,
            ..
        } => {
            let mut values = vec![start.as_mut()];
            values.extend(step.iter_mut().map(Box::as_mut));
            values.push(finish);
            values
        }
        ExprKind::Match { value, arms, .. } => {
            let mut values = vec![value.as_mut()];
            for arm in arms {
                expand_pattern(&mut arm.pattern, names, module)?;
                pattern_depth = pattern_depth.max(arm.pattern.depth);
                values.extend(arm.guard.iter_mut());
                values.push(&mut arm.body);
            }
            values
        }
        ExprKind::Try(handled) => try_children(handled, names, module, &mut pattern_depth)?,
        ExprKind::Select(arms) => arms
            .iter_mut()
            .flat_map(SelectArm::expressions_mut)
            .collect(),
        ExprKind::Block { bindings, result } => {
            let mut values = Vec::with_capacity(bindings.len() + 1);
            for binding in bindings {
                if let Some((pattern, _)) = binding.pattern.as_deref_mut() {
                    expand_pattern(pattern, names, module)?;
                    pattern_depth = pattern_depth.max(pattern.depth);
                }
                values.push(&mut binding.value);
                if let Some(let_else) = &mut binding.else_branch {
                    values.push(&mut let_else.body);
                }
            }
            values.push(result.as_mut());
            values
        }
        ExprKind::Record { fields, .. } => {
            fields.iter_mut().map(|field| &mut field.value).collect()
        }
        ExprKind::Slice { value, range, .. } => std::iter::once(value.as_mut())
            .chain(range.start.iter_mut().map(Box::as_mut))
            .chain(range.step.iter_mut().map(Box::as_mut))
            .chain(range.end.iter_mut().map(Box::as_mut))
            .collect(),
        ExprKind::MultiIndex { value, keys, .. } => {
            let mut sub = vec![value.as_mut()];
            for key in keys {
                match key {
                    crate::syntax::IndexComponent::Expr(expr) => sub.push(expr),
                    crate::syntax::IndexComponent::Range(range) => {
                        sub.extend(range.start.iter_mut().map(Box::as_mut));
                        sub.extend(range.step.iter_mut().map(Box::as_mut));
                        sub.extend(range.end.iter_mut().map(Box::as_mut));
                    }
                    crate::syntax::IndexComponent::Whole(_) => {}
                }
            }
            sub
        }
        ExprKind::RecordUpdate { base, fields } => std::iter::once(base.as_mut())
            .chain(fields.iter_mut().map(|field| &mut field.value))
            .collect(),
        ExprKind::Array(values) | ExprKind::List(values) | ExprKind::Tuple(values) => {
            values.iter_mut().collect()
        }
        ExprKind::TypeApply(callee, _) => vec![callee.as_mut()],
        ExprKind::ArenaCyclic(cyclic) => {
            let mut values = Vec::with_capacity(cyclic.bindings.len() + 2);
            values.push(&mut cyclic.arena);
            for (_, _, val) in &mut cyclic.bindings {
                values.push(val);
            }
            if let Some(res) = &mut cyclic.result {
                values.push(res);
            }
            values
        }
        ExprKind::Interpolated(interpolation) => hole_values(interpolation),
        ExprKind::Integer(..)
        | ExprKind::WideInteger(_)
        | ExprKind::BigInt(_)
        | ExprKind::Float(..)
        | ExprKind::String(_)
        | ExprKind::ByteString(_)
        | ExprKind::Char(_)
        | ExprKind::Utf8Char(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Break
        | ExprKind::Continue
        | ExprKind::Hole(_)
        | ExprKind::Name(_)
        | ExprKind::TypeFunction(..)
        | ExprKind::QualifiedFunction(_)
        | ExprKind::DynDispatch { .. } => Vec::new(),
    };
    let mut depth = 0;
    for child in children {
        expand(child, names, module)?;
        depth = depth.max(child.depth);
    }
    expression.depth = depth.max(pattern_depth) + 1;
    bounded_depth(expression.depth, span)
}

/// Lowers an explicit `builder { body }` written in `module`. When `builder` unambiguously names
/// the standard `std::IO` module, lowers `body` into one `IO.thunk (\_ -> ...)` direct body so
/// mutable locals declared inside `IO { ... }` work across `while` and `for` loops (B12).
fn lower_in_module(
    written: &Ident,
    body: &ComputationBlock,
    names: &Names,
    module: &str,
) -> Result<Expr, Diagnostic> {
    names.check_module(module, &written.text, written.span)?;
    if names.names_std_module(module, &written.text, "IO") {
        return io_direct_thunk(written.span.through(body.span), body);
    }
    let resolved = match names.builder_name(module, &written.text) {
        BuilderName::Builder(key) => Some(Ident {
            text: key.to_owned(),
            ..written.clone()
        }),
        BuilderName::Ambiguous(keys) => {
            return Err(names.ambiguous_alias(module, &written.text, &keys, written.span));
        }
        BuilderName::Missing => None,
    };
    lower_resolved(written, resolved.as_ref(), body, names, Some(module))
}

fn has_pattern_before_bind(body: &ComputationBlock, allow_controls: bool, tail: bool) -> bool {
    let limit = if tail {
        body.statements.len().saturating_sub(1)
    } else {
        body.statements.len()
    };
    let mut saw_pattern = false;
    for statement in &body.statements[..limit] {
        match &statement.kind {
            ComputationStatementKind::Let(binding, false) if binding.pattern.is_some() => {
                saw_pattern = true;
            }
            ComputationStatementKind::Let(_, false) | ComputationStatementKind::Expression(_) => {}
            ComputationStatementKind::Let(_, true)
            | ComputationStatementKind::LetAnd(_)
            | ComputationStatementKind::Do(_)
            | ComputationStatementKind::Match(..)
            | ComputationStatementKind::Operation("ReturnFrom" | "YieldFrom", _) => {
                return saw_pattern;
            }
            ComputationStatementKind::If(..)
            | ComputationStatementKind::IfLet(..)
            | ComputationStatementKind::For(..)
            | ComputationStatementKind::While(..)
            | ComputationStatementKind::WhileLet(..)
                if allow_controls => {}
            _ => return false,
        }
    }
    false
}

fn expand_pattern(pattern: &mut Pattern, names: &Names, module: &str) -> Result<(), Diagnostic> {
    let children: Vec<&mut Pattern> = match &mut pattern.kind {
        PatternKind::Literal(value) => {
            expand(value, names, module)?;
            pattern.depth = value.depth;
            return bounded_depth(pattern.depth, pattern.span);
        }
        PatternKind::Argument(value, alternative) => {
            if let Some(alternative) = alternative {
                if expand(value, names, module).is_err() {
                    let PatternKind::Argument(_, Some(mut inner)) =
                        std::mem::replace(&mut pattern.kind, PatternKind::Wildcard)
                    else {
                        unreachable!()
                    };
                    expand_pattern(&mut inner, names, module)?;
                    *pattern = *inner;
                    return Ok(());
                }
                expand_pattern(alternative, names, module)?;
                pattern.depth = value.depth.max(alternative.depth);
                return bounded_depth(pattern.depth, pattern.span);
            }
            expand(value, names, module)?;
            pattern.depth = value.depth;
            return bounded_depth(pattern.depth, pattern.span);
        }
        PatternKind::Tuple(values)
        | PatternKind::Array(values)
        | PatternKind::List(values)
        | PatternKind::Apply(_, values) => values.iter_mut().collect(),
        PatternKind::ArrayRest(rest_pat) => rest_pat
            .prefix
            .iter_mut()
            .chain(&mut rest_pat.suffix)
            .collect(),
        PatternKind::Record(_, fields) => {
            fields.iter_mut().map(|field| &mut field.pattern).collect()
        }
        PatternKind::Cons(a, b) | PatternKind::Or(a, b) | PatternKind::And(a, b) => vec![a, b],
        PatternKind::As(pattern, _) | PatternKind::Annotated(pattern, _) => vec![pattern],
        PatternKind::Wildcard | PatternKind::Binding(_) | PatternKind::TypeTest(..) => Vec::new(),
    };
    let mut depth = 0;
    for child in children {
        expand_pattern(child, names, module)?;
        depth = depth.max(child.depth);
    }
    pattern.depth = depth + 1;
    bounded_depth(pattern.depth, pattern.span)
}

fn expand_block(
    body: &mut ComputationBlock,
    names: &Names,
    module: &str,
) -> Result<(), Diagnostic> {
    let mut depth = 0;
    for statement in &mut body.statements {
        let value = match &mut statement.kind {
            ComputationStatementKind::Let(binding, _) => {
                if let Some((pattern, _)) = binding.pattern.as_deref_mut() {
                    expand_pattern(pattern, names, module)?;
                }
                if let Some(let_else) = &mut binding.else_branch {
                    expand(&mut let_else.body, names, module)?;
                }
                &mut binding.value
            }
            ComputationStatementKind::LetAnd(bindings) => {
                for binding in bindings.iter_mut() {
                    if let Some((pattern, _)) = binding.pattern.as_deref_mut() {
                        expand_pattern(pattern, names, module)?;
                    }
                    expand(&mut binding.value, names, module)?;
                    if let Some(let_else) = &mut binding.else_branch {
                        expand(&mut let_else.body, names, module)?;
                    }
                }
                let mut seen = BTreeSet::new();
                for (slot, binding) in bindings.iter().enumerate() {
                    let mut bound = Vec::new();
                    if let Some((pattern, _)) = binding.pattern.as_deref() {
                        names.pattern_binders(module, pattern, &mut bound);
                    } else if binding.name.provenance == Provenance::User
                        && binding.name.text != "_"
                    {
                        bound.push(binding.name.clone());
                    }
                    if slot > 0 {
                        for ident in &bound {
                            if seen.contains(&ident.text) {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::DuplicateAndBinding,
                                    "duplicate and! binding name",
                                    ident.span,
                                ));
                            }
                        }
                    }
                    for ident in bound {
                        seen.insert(ident.text);
                    }
                }
                depth = depth.max(statement.depth());
                continue;
            }
            ComputationStatementKind::Match(value, arms) => {
                for arm in arms {
                    expand_pattern(&mut arm.pattern, names, module)?;
                    if let Some(guard) = &mut arm.guard {
                        expand(guard, names, module)?;
                    }
                    expand_block(&mut arm.body, names, module)?;
                }
                value
            }
            ComputationStatementKind::Do(value)
            | ComputationStatementKind::Operation(_, value)
            | ComputationStatementKind::Expression(value) => value,
            ComputationStatementKind::If(condition, yes, no) => {
                expand_block(yes, names, module)?;
                if let Some(no) = no {
                    expand_block(no, names, module)?;
                }
                condition
            }
            ComputationStatementKind::IfLet(if_let) => {
                expand_pattern(&mut if_let.pattern, names, module)?;
                if let Some(guard) = &mut if_let.guard {
                    expand(guard, names, module)?;
                }
                expand_block(&mut if_let.then_branch, names, module)?;
                if let Some(no) = &mut if_let.else_branch {
                    expand_block(no, names, module)?;
                }
                &mut if_let.value
            }
            ComputationStatementKind::For(pattern, source, body) => {
                expand_pattern(pattern, names, module)?;
                expand_block(body, names, module)?;
                source
            }
            ComputationStatementKind::While(source, body) => {
                expand_block(body, names, module)?;
                source
            }
            ComputationStatementKind::WhileLet(while_let) => {
                expand_pattern(&mut while_let.pattern, names, module)?;
                if let Some(guard) = &mut while_let.guard {
                    expand(guard, names, module)?;
                }
                expand_block(&mut while_let.body, names, module)?;
                &mut while_let.value
            }
        };
        expand(value, names, module)?;
        depth = depth.max(statement.depth());
    }
    body.depth = depth + 1;
    bounded_depth(body.depth, body.span)
}

fn lower(builder: &Ident, body: &ComputationBlock, names: &Names) -> Result<Expr, Diagnostic> {
    if builder.text == "IO" && names.origin("IO") == ModuleOrigin::Std {
        return io_direct_thunk(builder.span.through(body.span), body);
    }
    let resolved = names
        .builders
        .contains_key(&builder.text)
        .then(|| builder.clone());
    lower_resolved(builder, resolved.as_ref(), body, names, None)
}

/// Lowers `body` for `resolved` (`None` when `written` names no builder in `module`). A module
/// named `Async` decides the error of `Async { }` only where `module` sees it.
fn lower_resolved(
    written: &Ident,
    resolved: Option<&Ident>,
    body: &ComputationBlock,
    names: &Names,
    module: Option<&str>,
) -> Result<Expr, Diagnostic> {
    let Some((builder, methods)) =
        resolved.and_then(|builder| Some((builder, names.builders.get(&builder.text)?)))
    else {
        // TZ12: `task { }` was the language's own; a builder `@alias task` of the program comes first.
        if written.text == "task" {
            return Err(Diagnostic::of(
                DiagnosticKind::RemovedTaskExpression,
                "'task { }' was removed",
                written.span,
            )
            .with_help(
                "run the work directly, or spawn it with 'tzroutine { ... }' and wait with WaitGroup or a Channel",
            ));
        }
        // TZ13: `Async { }` and `async { }` were the std builder `Async`; a builder of the program named
        // `Async` or `@alias async` comes first, and a module of the program named `Async` that is
        // no builder gets the message of any other module.
        if written.text == "async"
            || (written.text == "Async"
                && !module.is_some_and(|module| names.module_path(module, "Async").is_some()))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::RemovedAsync,
                format!("'{} {{ }}' was removed", written.text),
                written.span,
            )
            .with_help(ASYNC_EXPRESSION_HELP));
        }
        // Module names are capitalized, so a lowercase name can only be an alias.
        let message = if written
            .text
            .starts_with(|first: char| first.is_ascii_lowercase())
        {
            format!(
                "unknown computation builder '{0}'; declare '@alias {0}' in the .tc file of its builder, or write the builder's name",
                written.text
            )
        } else {
            format!(
                "unknown computation builder '{}'; define its operations in {}.tc",
                written.text, written.text
            )
        };
        return Err(Diagnostic::of(
            DiagnosticKind::UnknownComputationBuilder,
            message,
            written.span,
        ));
    };
    let lowering = Lowering {
        builder,
        methods,
        implicit: false,
    };
    let span = written.span.through(body.span);
    let body = lowering.block(body)?;
    let body = lowering.delay(body, span)?;
    if methods.contains("Run") {
        lowering.call("Run", vec![body], span)
    } else {
        Ok(body)
    }
}

fn io_direct_run(value: &Expr) -> Result<Expr, Diagnostic> {
    let callee = make(
        ExprKind::QualifiedFunction(ident("IO.run", value.span)),
        value.span,
        1,
    )?;
    make(
        ExprKind::Call(Box::new(callee), vec![value.clone()]),
        value.span,
        value.depth + 1,
    )
}

fn continuation_lambda(
    parameters: Vec<(Ident, bool)>,
    body: Expr,
    span: Span,
    depth: usize,
) -> Result<Expr, Diagnostic> {
    let body_span = body.span;
    let body_depth = body.depth;
    let wrapped = make(
        ExprKind::ComputationBoundary(Box::new(body)),
        body_span,
        body_depth,
    )?;
    make(ExprKind::Lambda(parameters, Box::new(wrapped)), span, depth)
}

fn io_direct_thunk(span: Span, body: &ComputationBlock) -> Result<Expr, Diagnostic> {
    let direct = io_direct_block(body)?;
    let direct_depth = direct.depth;
    let lambda = continuation_lambda(
        vec![(ident("_", span), false)],
        direct,
        span,
        direct_depth + 1,
    )?;
    let lambda_depth = lambda.depth;
    let callee = make(
        ExprKind::QualifiedFunction(ident("IO.thunk", span)),
        span,
        1,
    )?;
    make(
        ExprKind::Call(Box::new(callee), vec![lambda]),
        span,
        lambda_depth + 1,
    )
}

fn io_direct_block(body: &ComputationBlock) -> Result<Expr, Diagnostic> {
    let mut bindings = Vec::new();
    let mut result = None;
    let count = body.statements.len();
    for (index, statement) in body.statements.iter().enumerate() {
        let span = statement.span;
        let value = match &statement.kind {
            ComputationStatementKind::Let(binding, false) => {
                bindings.push(binding.clone());
                continue;
            }
            ComputationStatementKind::Let(binding, true) => {
                bindings.push(Binding {
                    value: io_direct_run(&binding.value)?,
                    ..binding.clone()
                });
                continue;
            }
            ComputationStatementKind::LetAnd(group) => {
                for (slot, binding) in group.iter().enumerate() {
                    let source_name = ident(
                        &format!("$computation_source_{}_{}_{}", span.start, index, slot),
                        binding.name.span,
                    );
                    bindings.push(Binding {
                        name: source_name,
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: None,
                        value: binding.value.clone(),
                        else_branch: None,
                    });
                }
                for (slot, binding) in group.iter().enumerate() {
                    let source_name = ident(
                        &format!("$computation_source_{}_{}_{}", span.start, index, slot),
                        binding.name.span,
                    );
                    let bound_name = ident(
                        &format!("$computation_bound_{}_{}_{}", span.start, index, slot),
                        binding.name.span,
                    );
                    let source = make(ExprKind::Name(source_name), binding.value.span, 1)?;
                    bindings.push(Binding {
                        name: bound_name,
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: None,
                        value: io_direct_run(&source)?,
                        else_branch: None,
                    });
                }
                for (slot, binding) in group.iter().enumerate() {
                    let bound_name = ident(
                        &format!("$computation_bound_{}_{}_{}", span.start, index, slot),
                        binding.name.span,
                    );
                    let bound = make(ExprKind::Name(bound_name), binding.name.span, 1)?;
                    bindings.push(Binding {
                        value: bound,
                        ..binding.clone()
                    });
                }
                continue;
            }
            ComputationStatementKind::Do(value) => {
                bindings.push(Binding {
                    name: ident("_", span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", span)),
                    value: io_direct_run(value)?,
                    else_branch: None,
                });
                continue;
            }
            ComputationStatementKind::Expression(value) => {
                bindings.push(Binding {
                    name: ident("_", span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", span)),
                    value: value.clone(),
                    else_branch: None,
                });
                continue;
            }
            ComputationStatementKind::Operation("Return", value) => value.clone(),
            ComputationStatementKind::Operation("ReturnFrom", value) => io_direct_run(value)?,
            ComputationStatementKind::Operation(operation, _) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::BuilderMissingOperation,
                    format!("computation builder 'IO' does not define '{operation}'"),
                    span,
                ));
            }
            ComputationStatementKind::If(condition, yes, no) => {
                let then_branch = io_direct_block(yes)?;
                let else_branch = match no {
                    Some(no) => io_direct_block(no)?,
                    None => make(ExprKind::Unit, span, 1)?,
                };
                let depth = condition
                    .depth
                    .max(then_branch.depth)
                    .max(else_branch.depth)
                    + 1;
                make(
                    ExprKind::If {
                        condition: Box::new(condition.clone()),
                        then_branch: Box::new(then_branch),
                        else_branch: Box::new(else_branch),
                    },
                    span,
                    depth,
                )?
            }
            ComputationStatementKind::IfLet(if_let) => {
                let then_branch = io_direct_block(&if_let.then_branch)?;
                let has_else = if_let.else_branch.is_some();
                let else_branch = match &if_let.else_branch {
                    Some(no) => io_direct_block(no)?,
                    None => make(ExprKind::Unit, span, 1)?,
                };
                let depth = if_let
                    .pattern
                    .depth
                    .max(if_let.value.depth)
                    .max(if_let.guard.as_ref().map_or(0, |guard| guard.depth))
                    .max(then_branch.depth)
                    .max(else_branch.depth)
                    + 1;
                make(
                    ExprKind::IfLet(Box::new(IfLetExpr {
                        pattern: (*if_let.pattern).clone(),
                        value: if_let.value.clone(),
                        guard: if_let.guard.clone(),
                        then_branch,
                        else_branch,
                        has_else,
                    })),
                    span,
                    depth,
                )?
            }
            ComputationStatementKind::For(pattern, source, loop_body) => {
                let lowered_body = io_direct_block(loop_body)?;
                let depth = pattern.depth.max(source.depth).max(lowered_body.depth) + 1;
                make(
                    ExprKind::For {
                        pattern: pattern.clone(),
                        source: Box::new(source.clone()),
                        body: Box::new(lowered_body),
                    },
                    span,
                    depth,
                )?
            }
            ComputationStatementKind::While(condition, loop_body) => {
                let lowered_body = io_direct_block(loop_body)?;
                let depth = condition.depth.max(lowered_body.depth) + 1;
                make(
                    ExprKind::While {
                        condition: Box::new(condition.clone()),
                        body: Box::new(lowered_body),
                    },
                    span,
                    depth,
                )?
            }
            ComputationStatementKind::WhileLet(while_let) => {
                let lowered_body = io_direct_block(&while_let.body)?;
                let depth = while_let
                    .pattern
                    .depth
                    .max(while_let.value.depth)
                    .max(while_let.guard.as_ref().map_or(0, |guard| guard.depth))
                    .max(lowered_body.depth)
                    + 1;
                make(
                    ExprKind::WhileLet(Box::new(WhileLetExpr {
                        pattern: (*while_let.pattern).clone(),
                        value: while_let.value.clone(),
                        guard: while_let.guard.clone(),
                        body: lowered_body,
                    })),
                    span,
                    depth,
                )?
            }
            ComputationStatementKind::Match(value, arms) => {
                let matched_value = io_direct_run(value)?;
                let arms = arms
                    .iter()
                    .map(|arm| {
                        Ok(MatchArm {
                            pattern: arm.pattern.clone(),
                            guard: arm.guard.clone(),
                            body: io_direct_block(&arm.body)?,
                            span: arm.span,
                        })
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let arms_depth = arms
                    .iter()
                    .map(|arm| {
                        arm.body
                            .depth
                            .max(arm.pattern.depth)
                            .max(arm.guard.as_ref().map_or(0, |guard| guard.depth))
                    })
                    .max()
                    .unwrap_or(0);
                let depth = matched_value.depth.max(arms_depth) + 1;
                make(
                    ExprKind::Match {
                        value: Box::new(matched_value),
                        arms,
                        origin: MatchOrigin::Explicit,
                    },
                    span,
                    depth,
                )?
            }
        };
        if index + 1 < count {
            bindings.push(Binding {
                name: ident("_", span),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: Some(annotation("unit", span)),
                value,
                else_branch: None,
            });
        } else {
            result = Some(value);
        }
    }
    let result = match result {
        Some(result) => result,
        None => make(ExprKind::Unit, body.span, 1)?,
    };
    block(bindings, result, body.span)
}

struct Lowering<'a> {
    builder: &'a Ident,
    methods: &'a BTreeSet<String>,
    implicit: bool,
}

impl Lowering<'_> {
    fn nested_block(&self, body: &ComputationBlock) -> Result<Expr, Diagnostic> {
        if self.implicit {
            implicit_body(&self.builder.text, body.clone())
        } else {
            self.block(body)
        }
    }

    fn implicit_tail(
        &self,
        first: &ComputationStatement,
        tail: ComputationBlock,
    ) -> Result<Expr, Diagnostic> {
        if let ComputationStatementKind::Match(_, arms) = &first.kind {
            let (_, matched) = self.match_body(arms, first.span)?;
            if tail.statements.is_empty() {
                return Ok(matched);
            }
            let rest = self.delay(implicit_body(&self.builder.text, tail)?, first.span)?;
            self.call("Combine", vec![matched, rest], first.span)
        } else {
            implicit_body(&self.builder.text, tail)
        }
    }

    fn block(&self, body: &ComputationBlock) -> Result<Expr, Diagnostic> {
        let mut result = None;
        let mut bindings = Vec::new();
        let fusion = body
            .statements
            .len()
            .checked_sub(2)
            .filter(|index| {
                matches!(
                    body.statements[index + 1].kind,
                    ComputationStatementKind::Operation("Return", _)
                )
            })
            .and_then(|index| match &body.statements[index].kind {
                ComputationStatementKind::Let(_, true) if self.methods.contains("BindReturn") => {
                    Some((index, "BindReturn"))
                }
                ComputationStatementKind::LetAnd(group)
                    if group.len() == 2 && self.methods.contains("Bind2") =>
                {
                    Some((index, "Bind2"))
                }
                _ => None,
            });
        for (index, statement) in body.statements.iter().enumerate().rev() {
            let span = statement.span;
            if fusion.is_some_and(|(fused, _)| index == fused + 1)
                && let ComputationStatementKind::Operation("Return", value) = &statement.kind
            {
                result = Some(value.clone());
                continue;
            }
            let value = match &statement.kind {
                ComputationStatementKind::LetAnd(group) => {
                    let tail = self.finish(result, bindings, body.span)?;
                    result = Some(self.and_bindings(
                        group,
                        tail,
                        fusion.is_some_and(|(fused, _)| fused == index),
                        span,
                    )?);
                    bindings = Vec::new();
                    continue;
                }
                ComputationStatementKind::Match(source, arms) => {
                    self.match_binding(source, arms, span)?
                }
                ComputationStatementKind::Let(binding, false) => {
                    bindings.push(binding.clone());
                    continue;
                }
                ComputationStatementKind::Expression(value) => {
                    bindings.push(Binding {
                        name: ident("_", span),
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: Some(annotation("unit", span)),
                        value: value.clone(),
                        else_branch: None,
                    });
                    continue;
                }
                ComputationStatementKind::Let(binding, true) => {
                    let tail = self.finish(result, bindings, body.span)?;
                    let continuation = self.continuation(binding, tail, span)?;
                    result = Some(self.call(
                        if fusion.is_some_and(|(fused, _)| fused == index) {
                            "BindReturn"
                        } else {
                            "Bind"
                        },
                        vec![binding.value.clone(), continuation],
                        span,
                    )?);
                    bindings = Vec::new();
                    continue;
                }
                ComputationStatementKind::Do(value) => {
                    let tail = self.finish(result, bindings, body.span)?;
                    let binding = Binding {
                        name: ident("_", span),
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: Some(annotation("unit", span)),
                        value: value.clone(),
                        else_branch: None,
                    };
                    let continuation = self.continuation(&binding, tail, span)?;
                    result = Some(self.call("Bind", vec![value.clone(), continuation], span)?);
                    bindings = Vec::new();
                    continue;
                }
                ComputationStatementKind::Operation(operation, value) => {
                    self.call(operation, vec![value.clone()], span)?
                }
                ComputationStatementKind::If(condition, yes, no) => {
                    let yes = self.nested_block(yes)?;
                    let no = match no {
                        Some(no) => self.nested_block(no)?,
                        None => self.call("Zero", Vec::new(), span)?,
                    };
                    let depth = condition.depth.max(yes.depth).max(no.depth) + 1;
                    make(
                        ExprKind::If {
                            condition: Box::new(condition.clone()),
                            then_branch: Box::new(yes),
                            else_branch: Box::new(no),
                        },
                        span,
                        depth,
                    )?
                }
                ComputationStatementKind::IfLet(if_let) => {
                    let yes = self.nested_block(&if_let.then_branch)?;
                    let (no, fallback_span) = match &if_let.else_branch {
                        Some(no) => (self.nested_block(no)?, no.span),
                        None => (self.call("Zero", Vec::new(), span)?, if_let.pattern.span),
                    };
                    let depth = if_let
                        .pattern
                        .depth
                        .max(if_let.value.depth)
                        .max(if_let.guard.as_ref().map_or(0, |guard| guard.depth))
                        .max(yes.depth)
                        .max(no.depth)
                        + 1;
                    make(
                        ExprKind::Match {
                            value: Box::new(if_let.value.clone()),
                            arms: vec![
                                MatchArm {
                                    pattern: (*if_let.pattern).clone(),
                                    guard: if_let.guard.clone(),
                                    body: yes,
                                    span: if_let.pattern.span.through(if_let.then_branch.span),
                                },
                                MatchArm {
                                    pattern: Pattern {
                                        kind: PatternKind::Wildcard,
                                        span: fallback_span,
                                        depth: 1,
                                    },
                                    guard: None,
                                    body: no,
                                    span: fallback_span,
                                },
                            ],
                            origin: MatchOrigin::IfLet,
                        },
                        span,
                        depth,
                    )?
                }
                ComputationStatementKind::For(pattern, source, body) => {
                    let mut body = self.nested_block(body)?;
                    let simple = matches!(&pattern.kind, PatternKind::Binding(name) if !name.text.as_bytes()[0].is_ascii_uppercase() && !name.text.contains(['.', ':']));
                    let name = if simple {
                        let PatternKind::Binding(name) = &pattern.kind else {
                            unreachable!()
                        };
                        name.clone()
                    } else {
                        let name = ident("$computation.element", pattern.span);
                        let matched = make(ExprKind::Name(name.clone()), pattern.span, 1)?;
                        let depth = body.depth.max(pattern.depth) + 1;
                        body = make(
                            ExprKind::Match {
                                value: Box::new(matched),
                                arms: vec![MatchArm {
                                    pattern: (**pattern).clone(),
                                    guard: None,
                                    body,
                                    span,
                                }],
                                origin: MatchOrigin::ComputationDestructuring,
                            },
                            span,
                            depth,
                        )?;
                        name
                    };
                    let depth = body.depth + 1;
                    let body = continuation_lambda(vec![(name, false)], body, span, depth)?;
                    self.call("For", vec![source.clone(), body], span)?
                }
                ComputationStatementKind::While(condition, body) => {
                    let name = ident("$computation.condition", condition.span);
                    let guard = block(
                        vec![Binding {
                            name: name.clone(),
                            pattern: None,
                            mutable: false,
                            using: false,
                            recursion: Recursion::None,
                            annotation: Some(annotation("bool", condition.span)),
                            value: condition.clone(),
                            else_branch: None,
                        }],
                        make(ExprKind::Name(name), condition.span, 1)?,
                        condition.span,
                    )?;
                    let guard = self.thunk(guard, condition.span)?;
                    let body = self.thunk(self.nested_block(body)?, body.span)?;
                    let body = self.call("Delay", vec![body], span)?;
                    self.call("While", vec![guard, body], span)?
                }
                ComputationStatementKind::WhileLet(while_let) => {
                    if !self.methods.contains("While") {
                        return Err(Diagnostic::of(
                            DiagnosticKind::BuilderMissingOperation,
                            format!(
                                "computation builder '{}' does not define 'While'",
                                self.builder.text
                            ),
                            span,
                        ));
                    }
                    // GD25: lower `while let` through `B.While` and `B.Delay` so each iteration's
                    // matched values drop before the next iteration starts and stack stays O(1).
                    let call_std = |name: &str, args: Vec<Expr>| -> Result<Expr, Diagnostic> {
                        let depth = args.iter().map(|arg| arg.depth).max().unwrap_or(0) + 1;
                        let callee = make(ExprKind::QualifiedFunction(ident(name, span)), span, 1)?;
                        make(ExprKind::Call(Box::new(callee), args), span, depth)
                    };
                    let borrow_name = |name: &Ident| -> Result<Expr, Diagnostic> {
                        let target = make(ExprKind::Name(name.clone()), span, 1)?;
                        make(
                            ExprKind::Borrow(Box::new(target), false, Notation::Keyword),
                            span,
                            2,
                        )
                    };
                    let more_name =
                        ident(&format!("$computation_while_let_more_{}", span.start), span);
                    let off_name =
                        ident(&format!("$computation_while_let_off_{}", span.start), span);
                    let round_name = ident(&format!("$computation_while_let_{}", span.start), span);
                    let res_name =
                        ident(&format!("$computation_while_let_res_{}", span.start), span);
                    let bool_expr = |value: bool| make(ExprKind::Bool(value), span, 1);
                    let more_init = call_std(
                        "std::Arc.new",
                        vec![call_std("std::Atomic.create", vec![bool_expr(true)?])?],
                    )?;
                    let off_init = call_std("std::Arc.share", vec![borrow_name(&more_name)?])?;
                    let yes = self.nested_block(&while_let.body)?;
                    let yes_tuple = make(
                        ExprKind::Tuple(vec![bool_expr(true)?, yes.clone()]),
                        span,
                        yes.depth + 1,
                    )?;
                    let zero = self.call("Zero", Vec::new(), span)?;
                    let zero_tuple = make(
                        ExprKind::Tuple(vec![bool_expr(false)?, zero.clone()]),
                        span,
                        zero.depth + 1,
                    )?;
                    let fallback_span = while_let.pattern.span;
                    let match_depth = while_let
                        .pattern
                        .depth
                        .max(while_let.value.depth)
                        .max(while_let.guard.as_ref().map_or(0, |guard| guard.depth))
                        .max(yes_tuple.depth)
                        .max(zero_tuple.depth)
                        + 1;
                    let matched = make(
                        ExprKind::Match {
                            value: Box::new(while_let.value.clone()),
                            arms: vec![
                                MatchArm {
                                    pattern: (*while_let.pattern).clone(),
                                    guard: while_let.guard.clone(),
                                    body: yes_tuple,
                                    span: while_let.pattern.span.through(while_let.body.span),
                                },
                                MatchArm {
                                    pattern: Pattern {
                                        kind: PatternKind::Wildcard,
                                        span: fallback_span,
                                        depth: 1,
                                    },
                                    guard: None,
                                    body: zero_tuple,
                                    span: fallback_span,
                                },
                            ],
                            origin: MatchOrigin::WhileLet,
                        },
                        span,
                        match_depth,
                    )?;
                    let round_fn = self.thunk(matched, span)?;
                    let more_cell = call_std("std::Arc.get", vec![borrow_name(&more_name)?])?;
                    let guard_body = call_std("std::Atomic.load", vec![more_cell])?;
                    let guard = self.thunk(guard_body, span)?;
                    let round_call = make(
                        ExprKind::Call(
                            Box::new(make(ExprKind::Name(round_name.clone()), span, 1)?),
                            vec![make(ExprKind::Unit, span, 1)?],
                        ),
                        span,
                        2,
                    )?;
                    let res_expr = make(ExprKind::Name(res_name.clone()), span, 1)?;
                    let off_cell = call_std("std::Arc.get", vec![borrow_name(&off_name)?])?;
                    let stop_call =
                        call_std("std::Atomic.store", vec![off_cell, bool_expr(false)?])?;
                    let stop_block = block(
                        vec![Binding {
                            name: ident("_", span),
                            pattern: None,
                            mutable: false,
                            using: false,
                            recursion: Recursion::None,
                            annotation: Some(annotation("unit", span)),
                            value: stop_call,
                            else_branch: None,
                        }],
                        res_expr.clone(),
                        span,
                    )?;
                    let flag_pat = |flag: bool| -> Result<Pattern, Diagnostic> {
                        Ok(Pattern {
                            kind: PatternKind::Tuple(vec![
                                Pattern {
                                    kind: PatternKind::Literal(Box::new(bool_expr(flag)?)),
                                    span,
                                    depth: 1,
                                },
                                Pattern {
                                    kind: PatternKind::Binding(res_name.clone()),
                                    span,
                                    depth: 1,
                                },
                            ]),
                            span,
                            depth: 2,
                        })
                    };
                    let step_depth = stop_block.depth.max(round_call.depth) + 2;
                    let step = make(
                        ExprKind::Match {
                            value: Box::new(round_call),
                            arms: vec![
                                MatchArm {
                                    pattern: flag_pat(true)?,
                                    guard: None,
                                    body: res_expr,
                                    span,
                                },
                                MatchArm {
                                    pattern: flag_pat(false)?,
                                    guard: None,
                                    body: stop_block,
                                    span,
                                },
                            ],
                            origin: MatchOrigin::Internal,
                        },
                        span,
                        step_depth,
                    )?;
                    let step_thunk = self.thunk(step, span)?;
                    let delayed = self.call("Delay", vec![step_thunk], span)?;
                    let while_call = self.call("While", vec![guard, delayed], span)?;
                    block(
                        vec![
                            Binding {
                                name: more_name,
                                pattern: None,
                                mutable: false,
                                using: false,
                                recursion: Recursion::None,
                                annotation: None,
                                value: more_init,
                                else_branch: None,
                            },
                            Binding {
                                name: off_name,
                                pattern: None,
                                mutable: false,
                                using: false,
                                recursion: Recursion::None,
                                annotation: None,
                                value: off_init,
                                else_branch: None,
                            },
                            Binding {
                                name: round_name,
                                pattern: None,
                                mutable: false,
                                using: false,
                                recursion: Recursion::Rec,
                                annotation: None,
                                value: round_fn,
                                else_branch: None,
                            },
                        ],
                        while_call,
                        span,
                    )?
                }
            };
            result = Some(if result.is_some() || !bindings.is_empty() {
                let tail = self.finish(result, bindings, body.span)?;
                let tail = self.delay(tail, span)?;
                self.call("Combine", vec![value, tail], span)?
            } else {
                value
            });
            bindings = Vec::new();
        }
        self.finish(result, bindings, body.span)
    }

    fn match_binding(
        &self,
        source: &Expr,
        arms: &[ComputationMatchArm],
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let (name, matched) = self.match_body(arms, span)?;
        let depth = matched.depth + 1;
        let continuation = continuation_lambda(vec![(name, false)], matched, span, depth)?;
        self.call("Bind", vec![source.clone(), continuation], span)
    }

    fn match_body(
        &self,
        arms: &[ComputationMatchArm],
        span: Span,
    ) -> Result<(Ident, Expr), Diagnostic> {
        let name = ident("$computation_match", span);
        let arms: Vec<_> = arms
            .iter()
            .map(|arm| {
                Ok(MatchArm {
                    pattern: arm.pattern.clone(),
                    guard: arm.guard.clone(),
                    body: self.nested_block(&arm.body)?,
                    span: arm.span,
                })
            })
            .collect::<Result<_, Diagnostic>>()?;
        let depth = arms
            .iter()
            .map(|arm| {
                arm.body
                    .depth
                    .max(arm.pattern.depth)
                    .max(arm.guard.as_ref().map_or(0, |guard| guard.depth))
            })
            .max()
            .unwrap_or(0)
            + 1;
        let matched = make(
            ExprKind::Match {
                value: Box::new(make(ExprKind::Name(name.clone()), span, 1)?),
                arms,
                origin: MatchOrigin::Explicit,
            },
            span,
            depth,
        )?;
        Ok((name, matched))
    }

    fn and_bindings(
        &self,
        group: &[Binding],
        tail: Expr,
        fused: bool,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let mut staged = Vec::new();
        let mut sources = Vec::new();
        for (index, binding) in group.iter().enumerate() {
            let name = ident(
                &format!("$computation_source_{}_{}", span.start, index),
                binding.name.span,
            );
            staged.push(Binding {
                name: name.clone(),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: None,
                value: binding.value.clone(),
                else_branch: None,
            });
            sources.push(make(ExprKind::Name(name), binding.value.span, 1)?);
        }
        let value = if fused {
            let mut parameters = Vec::new();
            let mut annotations = Vec::new();
            for (index, binding) in group.iter().enumerate() {
                if binding.annotation.is_some() || binding.pattern.is_some() {
                    let name = ident(&format!("$computation_callback_{index}"), binding.name.span);
                    parameters.push((name.clone(), false));
                    annotations.push(Binding {
                        value: make(ExprKind::Name(name), binding.name.span, 1)?,
                        ..binding.clone()
                    });
                } else {
                    parameters.push((binding.name.clone(), binding.mutable));
                }
            }
            let body = block(annotations, tail, span)?;
            let depth = body.depth + 1;
            let continuation = continuation_lambda(parameters, body, span, depth)?;
            let mut arguments = sources;
            arguments.push(continuation);
            self.call("Bind2", arguments, span)?
        } else {
            let mut sources = sources.into_iter();
            let mut merged = sources.next().unwrap();
            for source in sources {
                merged = self.call("MergeSources", vec![merged, source], span)?;
            }
            let name = ident("$computation_pair", span);
            let mut pattern = None;
            let mut locals = Vec::new();
            for (index, binding) in group.iter().enumerate() {
                let name = ident(&format!("$computation_bound_{index}"), binding.name.span);
                locals.push(Binding {
                    value: make(ExprKind::Name(name.clone()), binding.name.span, 1)?,
                    ..binding.clone()
                });
                let next = Pattern {
                    kind: PatternKind::Binding(name),
                    span: binding.name.span,
                    depth: 1,
                };
                pattern = Some(if let Some(previous) = pattern {
                    let previous: Pattern = previous;
                    let depth = previous.depth + 1;
                    Pattern {
                        kind: PatternKind::Tuple(vec![previous, next]),
                        span,
                        depth,
                    }
                } else {
                    next
                });
            }
            let body = block(locals, tail, span)?;
            let pattern = pattern.unwrap();
            let depth = pattern.depth.max(body.depth) + 1;
            let matched = make(
                ExprKind::Match {
                    value: Box::new(make(ExprKind::Name(name.clone()), span, 1)?),
                    arms: vec![MatchArm {
                        pattern,
                        guard: None,
                        body,
                        span,
                    }],
                    origin: MatchOrigin::Internal,
                },
                span,
                depth,
            )?;
            let continuation = continuation_lambda(vec![(name, false)], matched, span, depth + 1)?;
            self.call("Bind", vec![merged, continuation], span)?
        };
        block(staged, value, span)
    }

    fn finish(
        &self,
        result: Option<Expr>,
        mut bindings: Vec<Binding>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let result = match result {
            Some(result) => result,
            None => self.call("Zero", Vec::new(), span)?,
        };
        bindings.reverse();
        block(bindings, result, span)
    }

    fn continuation(&self, binding: &Binding, body: Expr, span: Span) -> Result<Expr, Diagnostic> {
        if binding.annotation.is_none() && !binding.using && binding.pattern.is_none() {
            let depth = body.depth + 1;
            return continuation_lambda(
                vec![(binding.name.clone(), binding.mutable)],
                body,
                span,
                depth,
            );
        }
        // Generated names and qualified operations cannot be captured by user bindings.
        let parameter = ident("$computation.value", binding.name.span);
        let value = make(ExprKind::Name(parameter.clone()), binding.name.span, 1)?;
        let body = block(
            vec![Binding {
                name: binding.name.clone(),
                pattern: binding.pattern.clone(),
                mutable: binding.mutable,
                using: binding.using,
                recursion: binding.recursion,
                annotation: binding.annotation.clone(),
                value,
                else_branch: binding.else_branch.clone(),
            }],
            body,
            span,
        )?;
        let depth = body.depth + 1;
        continuation_lambda(vec![(parameter, false)], body, span, depth)
    }

    fn thunk(&self, body: Expr, span: Span) -> Result<Expr, Diagnostic> {
        self.continuation(
            &Binding {
                name: ident("_", span),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: Some(annotation("unit", span)),
                value: make(ExprKind::Unit, span, 1)?,
                else_branch: None,
            },
            body,
            span,
        )
    }

    fn delay(&self, body: Expr, span: Span) -> Result<Expr, Diagnostic> {
        if self.methods.contains("Delay") {
            self.call("Delay", vec![self.thunk(body, span)?], span)
        } else {
            Ok(body)
        }
    }

    fn call(&self, operation: &str, arguments: Vec<Expr>, span: Span) -> Result<Expr, Diagnostic> {
        if !self.methods.contains(operation) {
            return Err(Diagnostic::of(
                DiagnosticKind::BuilderMissingOperation,
                format!(
                    "computation builder '{}' does not define '{operation}'",
                    self.builder.text
                ),
                span,
            ));
        }
        let callee = make(
            ExprKind::QualifiedFunction(ident(&format!("{}.{operation}", self.builder.text), span)),
            span,
            1,
        )?;
        let depth = arguments.iter().map(|value| value.depth).max().unwrap_or(1) + 1;
        make(ExprKind::Call(Box::new(callee), arguments), span, depth)
    }
}

fn ident(name: &str, span: Span) -> Ident {
    Ident {
        text: name.to_owned(),
        span,
        provenance: Provenance::Generated,
    }
}

fn annotation(name: &str, span: Span) -> TypeExpr {
    TypeExpr {
        kind: TypeExprKind::Named(name.to_owned()),
        span,
    }
}

fn block(bindings: Vec<Binding>, result: Expr, span: Span) -> Result<Expr, Diagnostic> {
    if bindings.is_empty() {
        return Ok(result);
    }
    let depth = bindings
        .iter()
        .map(Binding::depth)
        .max()
        .unwrap_or(0)
        .max(result.depth)
        + 1;
    make(
        ExprKind::Block {
            bindings,
            result: Box::new(result),
        },
        span,
        depth,
    )
}

/// The bindings of the `let rec` group at the start of `statements`: the `let rec` statement and
/// the `and` members after it, which are bound together as in a block (B09). Empty when the first
/// statement is not a `let rec`.
fn recursive_group(statements: &[ComputationStatement]) -> Vec<Binding> {
    match statements.first().map(|statement| &statement.kind) {
        Some(ComputationStatementKind::Let(first, false)) if first.recursion != Recursion::None => {
        }
        _ => return Vec::new(),
    }
    statements
        .iter()
        .enumerate()
        .map_while(|(index, statement)| match &statement.kind {
            ComputationStatementKind::Let(binding, false)
                if index == 0 || binding.recursion == Recursion::And =>
            {
                Some(binding.clone())
            }
            _ => None,
        })
        .collect()
}

fn make(kind: ExprKind, span: Span, depth: usize) -> Result<Expr, Diagnostic> {
    bounded_depth(depth, span)?;
    Ok(Expr { kind, span, depth })
}

fn bounded_depth(depth: usize, span: Span) -> Result<(), Diagnostic> {
    if depth > MAX_NESTING {
        return Err(Diagnostic::of(
            DiagnosticKind::ComputationNestingTooDeep,
            format!("computation expansion exceeds depth {MAX_NESTING}; split the computation"),
            span,
        ));
    }
    Ok(())
}

fn implicit_body(builder: &str, body: ComputationBlock) -> Result<Expr, Diagnostic> {
    let span = body.span;
    let depth = body.depth + 1;
    make(
        ExprKind::Computation(
            ident(&format!("$implicit.body.{builder}"), span),
            Box::new(body),
        ),
        span,
        depth,
    )
}

/// A nested computation body that runs its IO binds directly as well.
fn direct_computation(body: &ComputationBlock) -> Result<Expr, Diagnostic> {
    make(
        ExprKind::Computation(
            ident("$implicit.root.$direct", body.span),
            Box::new(body.clone()),
        ),
        body.span,
        body.depth + 1,
    )
}

/// Top-level code that ends in a plain expression, such as `0` after
/// `do! IO.puts "hi" |> ignore`, runs its IO binds directly when its
/// builder is `IO`; that expression is the entry's value. Code that ends in
/// `do!` or `return`, or uses another builder, builds its computation.
pub(super) fn direct_entry(expression: &mut Expr) {
    if let ExprKind::Computation(builder, body) = &mut expression.kind
        && builder.text == "$implicit"
        && matches!(
            body.statements.last(),
            Some(ComputationStatement {
                kind: ComputationStatementKind::Expression(_),
                ..
            })
        )
    {
        builder.text = "$implicit.root.$entry".into();
    }
}

/// The ordinary expression for a `while`, `for` or `if` statement of a body that runs its IO binds
/// directly: its bodies run directly too (`$implicit.root.$direct`). `None` for other statements.
fn direct_control(statement: &ComputationStatement) -> Result<Option<Expr>, Diagnostic> {
    let span = statement.span;
    match &statement.kind {
        ComputationStatementKind::If(condition, yes, no) => {
            let then_branch = direct_computation(yes)?;
            let else_branch = match no {
                Some(no) => direct_computation(no)?,
                None => make(ExprKind::Unit, span, 1)?,
            };
            let depth = condition
                .depth
                .max(then_branch.depth)
                .max(else_branch.depth)
                + 1;
            Ok(Some(make(
                ExprKind::If {
                    condition: Box::new(condition.clone()),
                    then_branch: Box::new(then_branch),
                    else_branch: Box::new(else_branch),
                },
                span,
                depth,
            )?))
        }
        ComputationStatementKind::IfLet(if_let) => {
            let then_branch = direct_computation(&if_let.then_branch)?;
            let has_else = if_let.else_branch.is_some();
            let else_branch = match &if_let.else_branch {
                Some(no) => direct_computation(no)?,
                None => make(ExprKind::Unit, span, 1)?,
            };
            let depth = if_let
                .pattern
                .depth
                .max(if_let.value.depth)
                .max(if_let.guard.as_ref().map_or(0, |guard| guard.depth))
                .max(then_branch.depth)
                .max(else_branch.depth)
                + 1;
            Ok(Some(make(
                ExprKind::IfLet(Box::new(IfLetExpr {
                    pattern: (*if_let.pattern).clone(),
                    value: if_let.value.clone(),
                    guard: if_let.guard.clone(),
                    then_branch,
                    else_branch,
                    has_else,
                })),
                span,
                depth,
            )?))
        }
        ComputationStatementKind::For(pattern, source, body) => Ok(Some(make(
            ExprKind::For {
                pattern: pattern.clone(),
                source: Box::new(source.clone()),
                body: Box::new(direct_computation(body)?),
            },
            span,
            statement.depth() + 2,
        )?)),
        ComputationStatementKind::While(condition, body) => Ok(Some(make(
            ExprKind::While {
                condition: Box::new(condition.clone()),
                body: Box::new(direct_computation(body)?),
            },
            span,
            statement.depth() + 2,
        )?)),
        ComputationStatementKind::WhileLet(while_let) => {
            let lowered_body = direct_computation(&while_let.body)?;
            let depth = while_let
                .pattern
                .depth
                .max(while_let.value.depth)
                .max(while_let.guard.as_ref().map_or(0, |guard| guard.depth))
                .max(lowered_body.depth)
                + 1;
            Ok(Some(make(
                ExprKind::WhileLet(Box::new(WhileLetExpr {
                    pattern: (*while_let.pattern).clone(),
                    value: while_let.value.clone(),
                    guard: while_let.guard.clone(),
                    body: lowered_body,
                })),
                span,
                depth,
            )?))
        }
        _ => Ok(None),
    }
}

fn cannot_infer_builder(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::CannotInferBuilder,
        "cannot infer the computation builder; add a result type annotation or use Builder { ... }",
        span,
    )
}

/// The ordinary block for a body that runs IO where it is written: `let! x = io`
/// is `let x = IO.run io`, `do! io` runs `io` for its unit, and `return x` is `x`.
fn direct_block(body: &ComputationBlock) -> Result<Expr, Diagnostic> {
    let run = |value: &Expr| {
        let callee = make(
            ExprKind::QualifiedFunction(ident("IO.run", value.span)),
            value.span,
            1,
        )?;
        make(
            ExprKind::Call(Box::new(callee), vec![value.clone()]),
            value.span,
            value.depth + 1,
        )
    };
    let unsupported = |span: Span, what: &str| {
        Diagnostic::of(
            DiagnosticKind::ComputationWithoutBuilder,
            format!(
                "{what} needs a computation builder, but this body runs IO directly because its result type has none; use an explicit Builder {{ ... }}"
            ),
            span,
        )
    };
    let mut bindings = Vec::new();
    let mut result = None;
    let count = body.statements.len();
    for (index, statement) in body.statements.iter().enumerate() {
        let span = statement.span;
        let value = match &statement.kind {
            ComputationStatementKind::Let(binding, false) => {
                bindings.push(binding.clone());
                continue;
            }
            ComputationStatementKind::Let(binding, true) => {
                bindings.push(Binding {
                    value: run(&binding.value)?,
                    ..binding.clone()
                });
                continue;
            }
            ComputationStatementKind::Do(value) => {
                let value = run(value)?;
                if index + 1 < count {
                    bindings.push(Binding {
                        name: ident("_", span),
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: Some(annotation("unit", span)),
                        value,
                        else_branch: None,
                    });
                    continue;
                }
                value
            }
            ComputationStatementKind::Expression(value) => value.clone(),
            ComputationStatementKind::Operation("Return", value) => make(
                ExprKind::Return(Some(Box::new(value.clone()))),
                span,
                value.depth + 1,
            )?,
            ComputationStatementKind::Operation("ReturnFrom", value) => run(value)?,
            ComputationStatementKind::Operation(_, _) => return Err(unsupported(span, "yield")),
            ComputationStatementKind::LetAnd(_) => return Err(unsupported(span, "and!")),
            ComputationStatementKind::If(..)
            | ComputationStatementKind::IfLet(..)
            | ComputationStatementKind::For(..)
            | ComputationStatementKind::While(..)
            | ComputationStatementKind::WhileLet(..) => direct_control(statement)?.unwrap(),
            ComputationStatementKind::Match(value, arms) => {
                let value = run(value)?;
                let arms = arms
                    .iter()
                    .map(|arm| {
                        Ok(MatchArm {
                            pattern: arm.pattern.clone(),
                            guard: arm.guard.clone(),
                            body: direct_computation(&arm.body)?,
                            span: arm.span,
                        })
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let depth = statement.depth() + 2;
                make(
                    ExprKind::Match {
                        value: Box::new(value),
                        arms,
                        origin: MatchOrigin::Explicit,
                    },
                    span,
                    depth,
                )?
            }
        };
        if index + 1 < count {
            bindings.push(Binding {
                name: ident("_", span),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: Some(annotation("unit", span)),
                value,
                else_branch: None,
            });
        } else {
            result = Some(value);
        }
    }
    let result = match result {
        Some(result) => result,
        None => make(ExprKind::Unit, body.span, 1)?,
    };
    block(bindings, result, body.span)
}

/// Whether a body in a value position of `expression` ends in a statement written `do expr`
/// (W38). The value positions are the ones that take the expected type of the expression: the
/// branches of `if`, the arms of `match`, `select` and `try`, the result of a block, and the
/// last statement of a computation body.
fn value_ends_in_do(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Computation(_, body) => body_ends_in_do(body),
        ExprKind::ComputationBoundary(inner) | ExprKind::Checked(inner) => value_ends_in_do(inner),
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => value_ends_in_do(then_branch) || value_ends_in_do(else_branch),
        ExprKind::IfLet(branches) => {
            value_ends_in_do(&branches.then_branch) || value_ends_in_do(&branches.else_branch)
        }
        ExprKind::Match { arms, .. } => arms.iter().any(|arm| value_ends_in_do(&arm.body)),
        ExprKind::Select(arms) => arms.iter().any(|arm| value_ends_in_do(&arm.body)),
        ExprKind::Try(attempt) => {
            value_ends_in_do(&attempt.body)
                || attempt.arms.iter().any(|arm| value_ends_in_do(&arm.body))
        }
        ExprKind::Block { result, .. } => value_ends_in_do(result),
        _ => false,
    }
}

/// GD81: whether any value position of `expression` (same positions as `value_ends_in_do`) holds
/// an implicit computation (`$implicit`).
pub(super) fn value_has_implicit_computation(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Computation(builder, _) => builder.text == "$implicit",
        ExprKind::ComputationBoundary(inner) | ExprKind::Checked(inner) => {
            value_has_implicit_computation(inner)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            value_has_implicit_computation(then_branch)
                || value_has_implicit_computation(else_branch)
        }
        ExprKind::IfLet(branches) => {
            value_has_implicit_computation(&branches.then_branch)
                || value_has_implicit_computation(&branches.else_branch)
        }
        ExprKind::Match { arms, .. } => arms
            .iter()
            .any(|arm| value_has_implicit_computation(&arm.body)),
        ExprKind::Select(arms) => arms
            .iter()
            .any(|arm| value_has_implicit_computation(&arm.body)),
        ExprKind::Try(attempt) => {
            value_has_implicit_computation(&attempt.body)
                || attempt
                    .arms
                    .iter()
                    .any(|arm| value_has_implicit_computation(&arm.body))
        }
        ExprKind::Block { result, .. } => value_has_implicit_computation(result),
        _ => false,
    }
}

/// `value_ends_in_do` for the last statement of a computation body.
fn body_ends_in_do(body: &ComputationBlock) -> bool {
    body.statements.last().is_some_and(|last| match &last.kind {
        ComputationStatementKind::Expression(value) => last.do_keyword || value_ends_in_do(value),
        ComputationStatementKind::Operation("Return", value) => value_ends_in_do(value),
        ComputationStatementKind::If(_, yes, no) => {
            body_ends_in_do(yes) || no.as_ref().is_some_and(body_ends_in_do)
        }
        ComputationStatementKind::IfLet(branches) => {
            body_ends_in_do(&branches.then_branch)
                || branches.else_branch.as_ref().is_some_and(body_ends_in_do)
        }
        ComputationStatementKind::Match(_, arms) => {
            arms.iter().any(|arm| body_ends_in_do(&arm.body))
        }
        _ => false,
    })
}

/// W46: whether `body` contains no computation binds or builder operations (`let!`, `and!`,
/// `do!`, `match!`, `return`, `return!`, `yield`, `yield!`), recursively through control
/// statements. Such a body entered implicit computation parsing only because of a bare `do`
/// statement and can run directly as an ordinary block.
fn is_plain_direct_block(body: &ComputationBlock) -> bool {
    body.statements
        .iter()
        .all(|statement| match &statement.kind {
            ComputationStatementKind::Let(_, false) | ComputationStatementKind::Expression(_) => {
                true
            }
            ComputationStatementKind::If(_, yes, no) => {
                is_plain_direct_block(yes) && no.as_ref().is_none_or(is_plain_direct_block)
            }
            ComputationStatementKind::IfLet(if_let) => {
                is_plain_direct_block(&if_let.then_branch)
                    && if_let
                        .else_branch
                        .as_ref()
                        .is_none_or(is_plain_direct_block)
            }
            ComputationStatementKind::For(_, _, body)
            | ComputationStatementKind::While(_, body) => is_plain_direct_block(body),
            ComputationStatementKind::WhileLet(while_let) => is_plain_direct_block(&while_let.body),
            ComputationStatementKind::Let(_, true)
            | ComputationStatementKind::LetAnd(_)
            | ComputationStatementKind::Do(_)
            | ComputationStatementKind::Match(..)
            | ComputationStatementKind::Operation(..) => false,
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ImplicitTrialKind {
    PlainBlock,
    IoDirect,
    WholeComputation,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ImplicitTrialKey {
    source: Option<usize>,
    start: usize,
    end: usize,
    expected: Type,
    loop_depth: usize,
    return_kind: u8,
    return_target: Option<Type>,
    kind: ImplicitTrialKind,
}

fn implicit_trial_key(
    checker: &Checker<'_>,
    span: Span,
    expected: &Type,
    kind: ImplicitTrialKind,
) -> ImplicitTrialKey {
    let (return_kind, return_target) = match &checker.return_scope {
        ReturnScope::OutsideFunction => (0, None),
        ReturnScope::ComputationBoundary => (1, None),
        ReturnScope::TryFinally => (2, None),
        ReturnScope::Target(ty) => (3, Some(checker.inference.resolve(ty))),
    };
    ImplicitTrialKey {
        source: span.source,
        start: span.start,
        end: span.end,
        expected: checker.inference.resolve(expected),
        loop_depth: checker.normal_loop_depth,
        return_kind,
        return_target,
        kind,
    }
}

fn is_statement_binding(binding: &Binding) -> bool {
    binding.name.text == "_"
        && binding.name.provenance == Provenance::Generated
        && binding.pattern.is_none()
        && !binding.mutable
        && !binding.using
        && binding.else_branch.is_none()
        && binding
            .annotation
            .as_ref()
            .is_none_or(|ty| matches!(&ty.kind, TypeExprKind::Named(name) if name == "unit"))
}

fn body_has_top_level_bind(body: &ComputationBlock) -> bool {
    body.statements.iter().any(|statement| {
        matches!(
            statement.kind,
            ComputationStatementKind::Let(_, true)
                | ComputationStatementKind::LetAnd(_)
                | ComputationStatementKind::Do(_)
                | ComputationStatementKind::Match(..)
                | ComputationStatementKind::Operation("ReturnFrom" | "Yield" | "YieldFrom", _)
        )
    })
}

fn body_has_control_bind(body: &ComputationBlock) -> bool {
    fn nested_has_bind(body: &ComputationBlock) -> bool {
        body.statements
            .iter()
            .any(|statement| match &statement.kind {
                ComputationStatementKind::Let(_, true)
                | ComputationStatementKind::LetAnd(_)
                | ComputationStatementKind::Do(_)
                | ComputationStatementKind::Match(..)
                | ComputationStatementKind::Operation("ReturnFrom" | "Yield" | "YieldFrom", _) => {
                    true
                }
                ComputationStatementKind::If(_, yes, no) => {
                    nested_has_bind(yes) || no.as_ref().is_some_and(nested_has_bind)
                }
                ComputationStatementKind::IfLet(if_let) => {
                    nested_has_bind(&if_let.then_branch)
                        || if_let.else_branch.as_ref().is_some_and(nested_has_bind)
                }
                ComputationStatementKind::For(_, _, inner)
                | ComputationStatementKind::While(_, inner) => nested_has_bind(inner),
                ComputationStatementKind::WhileLet(while_let) => nested_has_bind(&while_let.body),
                ComputationStatementKind::Expression(expr) => expr_has_control_bind(expr),
                ComputationStatementKind::Let(_, false)
                | ComputationStatementKind::Operation(..) => false,
            })
    }
    body.statements
        .iter()
        .any(|statement| match &statement.kind {
            ComputationStatementKind::If(_, yes, no) => {
                nested_has_bind(yes) || no.as_ref().is_some_and(nested_has_bind)
            }
            ComputationStatementKind::IfLet(if_let) => {
                nested_has_bind(&if_let.then_branch)
                    || if_let.else_branch.as_ref().is_some_and(nested_has_bind)
            }
            ComputationStatementKind::For(_, _, inner)
            | ComputationStatementKind::While(_, inner) => nested_has_bind(inner),
            ComputationStatementKind::WhileLet(while_let) => nested_has_bind(&while_let.body),
            ComputationStatementKind::Expression(expr) => expr_has_control_bind(expr),
            _ => false,
        })
}

fn body_has_return_before_statement(body: &ComputationBlock) -> bool {
    fn contains_return_expr(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Return(_) => true,
            ExprKind::Computation(builder, inner) if builder.text == "$implicit" => {
                inner.statements.iter().any(stmt_contains_return)
            }
            ExprKind::Block { bindings, result } => {
                bindings
                    .iter()
                    .any(|b| is_statement_binding(b) && contains_return_expr(&b.value))
                    || contains_return_expr(result)
            }
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => contains_return_expr(then_branch) || contains_return_expr(else_branch),
            ExprKind::IfLet(if_let) => {
                contains_return_expr(&if_let.then_branch)
                    || contains_return_expr(&if_let.else_branch)
            }
            ExprKind::For { body, .. } | ExprKind::While { body, .. } => contains_return_expr(body),
            ExprKind::WhileLet(while_let) => contains_return_expr(&while_let.body),
            ExprKind::Match { arms, origin, .. } if *origin != MatchOrigin::LambdaDestructuring => {
                arms.iter().any(|arm| contains_return_expr(&arm.body))
            }
            _ => false,
        }
    }
    fn stmt_contains_return(statement: &ComputationStatement) -> bool {
        match &statement.kind {
            ComputationStatementKind::Operation("Return", _) => true,
            ComputationStatementKind::If(_, yes, no) => {
                yes.statements.iter().any(stmt_contains_return)
                    || no
                        .as_ref()
                        .is_some_and(|b| b.statements.iter().any(stmt_contains_return))
            }
            ComputationStatementKind::IfLet(if_let) => {
                if_let
                    .then_branch
                    .statements
                    .iter()
                    .any(stmt_contains_return)
                    || if_let
                        .else_branch
                        .as_ref()
                        .is_some_and(|b| b.statements.iter().any(stmt_contains_return))
            }
            ComputationStatementKind::For(_, _, inner)
            | ComputationStatementKind::While(_, inner) => {
                inner.statements.iter().any(stmt_contains_return)
            }
            ComputationStatementKind::WhileLet(while_let) => {
                while_let.body.statements.iter().any(stmt_contains_return)
            }
            ComputationStatementKind::Expression(expr) => contains_return_expr(expr),
            _ => false,
        }
    }
    for (index, statement) in body.statements.iter().enumerate() {
        let has_following = index + 1 < body.statements.len();
        if has_following && stmt_contains_return(statement) {
            return true;
        }
        match &statement.kind {
            ComputationStatementKind::If(_, yes, no) => {
                if body_has_return_before_statement(yes)
                    || no.as_ref().is_some_and(body_has_return_before_statement)
                {
                    return true;
                }
            }
            ComputationStatementKind::IfLet(if_let) => {
                if body_has_return_before_statement(&if_let.then_branch)
                    || if_let
                        .else_branch
                        .as_ref()
                        .is_some_and(body_has_return_before_statement)
                {
                    return true;
                }
            }
            ComputationStatementKind::For(_, _, inner)
            | ComputationStatementKind::While(_, inner) => {
                if body_has_return_before_statement(inner) {
                    return true;
                }
            }
            ComputationStatementKind::WhileLet(while_let) => {
                if body_has_return_before_statement(&while_let.body) {
                    return true;
                }
            }
            ComputationStatementKind::Expression(expr)
                if expr_has_return_before_statement(expr) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn expr_contains_return(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Return(_) => true,
        ExprKind::Computation(builder, body) if builder.text == "$implicit" => {
            body.statements.iter().any(|stmt| match &stmt.kind {
                ComputationStatementKind::Operation("Return", _) => true,
                ComputationStatementKind::If(_, yes, no) => {
                    yes.statements.iter().any(|s| match &s.kind {
                        ComputationStatementKind::Operation("Return", _) => true,
                        ComputationStatementKind::Expression(e) => expr_contains_return(e),
                        _ => false,
                    }) || no.as_ref().is_some_and(|b| {
                        b.statements.iter().any(|s| match &s.kind {
                            ComputationStatementKind::Operation("Return", _) => true,
                            ComputationStatementKind::Expression(e) => expr_contains_return(e),
                            _ => false,
                        })
                    })
                }
                ComputationStatementKind::Expression(e) => expr_contains_return(e),
                _ => false,
            })
        }
        ExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .any(|b| is_statement_binding(b) && expr_contains_return(&b.value))
                || expr_contains_return(result)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => expr_contains_return(then_branch) || expr_contains_return(else_branch),
        ExprKind::IfLet(if_let) => {
            expr_contains_return(&if_let.then_branch) || expr_contains_return(&if_let.else_branch)
        }
        ExprKind::For { body, .. } | ExprKind::While { body, .. } => expr_contains_return(body),
        ExprKind::WhileLet(while_let) => expr_contains_return(&while_let.body),
        ExprKind::Match { arms, origin, .. } if *origin != MatchOrigin::LambdaDestructuring => {
            arms.iter().any(|arm| expr_contains_return(&arm.body))
        }
        _ => false,
    }
}

fn expr_has_return_before_statement(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Return(None) => true,
        ExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .any(|b| is_statement_binding(b) && expr_contains_return(&b.value))
                || expr_has_return_before_statement(result)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            expr_has_return_before_statement(then_branch)
                || expr_has_return_before_statement(else_branch)
        }
        ExprKind::IfLet(if_let) => {
            expr_has_return_before_statement(&if_let.then_branch)
                || expr_has_return_before_statement(&if_let.else_branch)
        }
        ExprKind::For { body, .. } | ExprKind::While { body, .. } => {
            expr_has_return_before_statement(body)
        }
        ExprKind::WhileLet(while_let) => expr_has_return_before_statement(&while_let.body),
        ExprKind::Match { arms, origin, .. } if *origin != MatchOrigin::LambdaDestructuring => arms
            .iter()
            .any(|arm| expr_has_return_before_statement(&arm.body)),
        ExprKind::Computation(builder, body) if builder.text == "$implicit" => {
            body_has_return_before_statement(body)
        }
        _ => false,
    }
}

fn expr_has_control_bind(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Computation(builder, body) if builder.text == "$implicit" => {
            !is_plain_direct_block(body)
        }
        ExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .any(|b| is_statement_binding(b) && expr_has_control_bind(&b.value))
                || expr_has_control_bind(result)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => expr_has_control_bind(then_branch) || expr_has_control_bind(else_branch),
        ExprKind::IfLet(if_let) => {
            expr_has_control_bind(&if_let.then_branch) || expr_has_control_bind(&if_let.else_branch)
        }
        ExprKind::For { body, .. } | ExprKind::While { body, .. } => expr_has_control_bind(body),
        ExprKind::WhileLet(while_let) => expr_has_control_bind(&while_let.body),
        ExprKind::Match { arms, origin, .. } if *origin != MatchOrigin::LambdaDestructuring => {
            arms.iter().any(|arm| expr_has_control_bind(&arm.body))
        }
        _ => false,
    }
}

fn expr_has_non_value_control_bind(expr: &Expr, in_value_pos: bool) -> bool {
    match &expr.kind {
        ExprKind::Computation(builder, body) if builder.text == "$implicit" => {
            !in_value_pos && !is_plain_direct_block(body)
        }
        ExprKind::Block { bindings, result } => {
            bindings
                .iter()
                .any(|b| is_statement_binding(b) && expr_has_control_bind(&b.value))
                || expr_has_non_value_control_bind(result, in_value_pos)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            expr_has_non_value_control_bind(then_branch, in_value_pos)
                || expr_has_non_value_control_bind(else_branch, in_value_pos)
        }
        ExprKind::IfLet(if_let) => {
            expr_has_non_value_control_bind(&if_let.then_branch, in_value_pos)
                || expr_has_non_value_control_bind(&if_let.else_branch, in_value_pos)
        }
        ExprKind::For { body, .. } | ExprKind::While { body, .. } => expr_has_control_bind(body),
        ExprKind::WhileLet(while_let) => expr_has_control_bind(&while_let.body),
        ExprKind::Match { arms, origin, .. } if *origin != MatchOrigin::LambdaDestructuring => arms
            .iter()
            .any(|arm| expr_has_non_value_control_bind(&arm.body, in_value_pos)),
        _ => false,
    }
}

fn push_expr_as_statements(
    expr: &Expr,
    out: &mut Vec<ComputationStatement>,
    is_final: bool,
    is_root: bool,
) -> Option<()> {
    match &expr.kind {
        ExprKind::Computation(builder, body) if builder.text == "$implicit" => {
            if is_root || is_final {
                out.extend(body.statements.iter().cloned());
            } else {
                out.push(ComputationStatement {
                    kind: ComputationStatementKind::If(
                        Expr {
                            kind: ExprKind::Bool(true),
                            span: expr.span,
                            depth: 1,
                        },
                        (**body).clone(),
                        None,
                    ),
                    span: expr.span,
                    do_keyword: false,
                });
            }
        }
        ExprKind::Block { bindings, result } => {
            if !is_root && !is_final {
                if !expr_has_control_bind(expr) && !expr_contains_return(expr) {
                    out.push(ComputationStatement {
                        kind: ComputationStatementKind::Expression(expr.clone()),
                        span: expr.span,
                        do_keyword: false,
                    });
                } else {
                    let inner = expr_to_computation_block(expr)?;
                    out.push(ComputationStatement {
                        kind: ComputationStatementKind::If(
                            Expr {
                                kind: ExprKind::Bool(true),
                                span: expr.span,
                                depth: 1,
                            },
                            inner,
                            None,
                        ),
                        span: expr.span,
                        do_keyword: false,
                    });
                }
            } else {
                for binding in bindings {
                    if is_statement_binding(binding) {
                        push_expr_as_statements(&binding.value, out, false, false)?;
                    } else {
                        out.push(ComputationStatement {
                            kind: ComputationStatementKind::Let(binding.clone(), false),
                            span: binding.name.span,
                            do_keyword: false,
                        });
                    }
                }
                push_expr_as_statements(result, out, is_final, false)?;
            }
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let yes = expr_to_computation_block(then_branch)?;
            let no = if matches!(else_branch.kind, ExprKind::Unit) {
                None
            } else {
                Some(expr_to_computation_block(else_branch)?)
            };
            out.push(ComputationStatement {
                kind: ComputationStatementKind::If((**condition).clone(), yes, no),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::IfLet(if_let) => {
            let then_branch = expr_to_computation_block(&if_let.then_branch)?;
            let else_branch = if if_let.has_else {
                Some(expr_to_computation_block(&if_let.else_branch)?)
            } else {
                None
            };
            out.push(ComputationStatement {
                kind: ComputationStatementKind::IfLet(Box::new(ComputationIfLet {
                    pattern: Box::new(if_let.pattern.clone()),
                    value: if_let.value.clone(),
                    guard: if_let.guard.clone(),
                    then_branch,
                    else_branch,
                })),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::For {
            pattern,
            source,
            body,
        } => {
            out.push(ComputationStatement {
                kind: ComputationStatementKind::For(
                    pattern.clone(),
                    (**source).clone(),
                    expr_to_computation_block(body)?,
                ),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::While { condition, body } => {
            out.push(ComputationStatement {
                kind: ComputationStatementKind::While(
                    (**condition).clone(),
                    expr_to_computation_block(body)?,
                ),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::WhileLet(while_let) => {
            out.push(ComputationStatement {
                kind: ComputationStatementKind::WhileLet(Box::new(ComputationWhileLet {
                    pattern: Box::new(while_let.pattern.clone()),
                    value: while_let.value.clone(),
                    guard: while_let.guard.clone(),
                    body: expr_to_computation_block(&while_let.body)?,
                })),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::Return(Some(value)) => {
            out.push(ComputationStatement {
                kind: ComputationStatementKind::Operation("Return", (**value).clone()),
                span: expr.span,
                do_keyword: false,
            });
        }
        ExprKind::Return(None) => return None,
        ExprKind::Unit if !is_final => {}
        _ => {
            out.push(ComputationStatement {
                kind: ComputationStatementKind::Expression(expr.clone()),
                span: expr.span,
                do_keyword: false,
            });
        }
    }
    Some(())
}

fn expr_to_computation_block(expr: &Expr) -> Option<ComputationBlock> {
    let mut statements = Vec::new();
    push_expr_as_statements(expr, &mut statements, true, true)?;
    Some(ComputationBlock {
        statements,
        span: expr.span,
        depth: expr.depth + 1,
    })
}

fn try_io_direct(
    checker: &mut Checker<'_>,
    body: &ComputationBlock,
    expected: Option<&Type>,
    resolved: &Type,
) -> Option<Result<TypedExpr, Diagnostic>> {
    let key = implicit_trial_key(checker, body.span, resolved, ImplicitTrialKind::IoDirect);
    if checker.failed_implicit_trials.contains(&key) {
        return None;
    }
    let mark = checker.begin_watermark();
    checker.recovering = false;
    let outer_loop = std::mem::take(&mut checker.normal_loop_depth);
    let outer_return =
        std::mem::replace(&mut checker.return_scope, ReturnScope::ComputationBoundary);
    let trial =
        io_direct_thunk(body.span, body).and_then(|thunk| checker.expression(&thunk, expected));
    checker.return_scope = outer_return;
    checker.normal_loop_depth = outer_loop;
    match trial {
        Ok(typed) => {
            checker.recovering = mark.recovering;
            checker.commit_watermark(mark);
            Some(Ok(typed))
        }
        Err(_) => {
            checker.rollback_watermark(mark);
            checker.failed_implicit_trials.insert(key);
            None
        }
    }
}

pub(super) fn try_implicit_control_expr(
    checker: &mut Checker<'_>,
    expression: &Expr,
    expected: Option<&Type>,
    _at_function_body: bool,
) -> Option<Result<TypedExpr, Diagnostic>> {
    let expected = expected?;
    let is_control = matches!(
        expression.kind,
        ExprKind::Block { .. }
            | ExprKind::If { .. }
            | ExprKind::IfLet(..)
            | ExprKind::For { .. }
            | ExprKind::While { .. }
            | ExprKind::WhileLet(..)
    ) || matches!(
        expression.kind,
        ExprKind::Match { origin, .. } if origin != MatchOrigin::LambdaDestructuring
    );
    if !is_control {
        return None;
    }
    let resolved = checker.inference.resolve(expected);
    if matches!(resolved, Type::Unit | Type::Error | Type::Infer(_)) {
        return None;
    }
    if !expr_has_control_bind(expression) || expr_has_return_before_statement(expression) {
        return None;
    }
    let candidates = checker.implicit_candidates(&resolved, true);
    let [builder] = candidates.as_slice() else {
        return None;
    };
    let builder = builder.clone();
    let comp = expr_to_computation_block(expression)?;
    let is_std_io = builder == "IO" && checker.names.origin("IO") == ModuleOrigin::Std;
    let is_std_or_eager = checker.names.origin(&builder) == ModuleOrigin::Std
        || !checker
            .names
            .builders
            .get(&builder)
            .is_some_and(|methods| methods.contains("Delay"));
    if is_std_io {
        if let Some(ok) = try_io_direct(checker, &comp, Some(expected), &resolved) {
            return Some(ok);
        }
        let whole_key = implicit_trial_key(
            checker,
            expression.span,
            &resolved,
            ImplicitTrialKind::WholeComputation,
        );
        if !checker.failed_implicit_trials.contains(&whole_key) {
            let mark = checker.begin_watermark();
            checker.recovering = false;
            let trial = check_implicit_inner(
                checker,
                &ident("$implicit", expression.span),
                &comp,
                Some(expected),
                false,
                false,
            );
            match trial {
                Ok(typed) => {
                    checker.recovering = mark.recovering;
                    checker.commit_watermark(mark);
                    return Some(Ok(typed));
                }
                Err(error) => {
                    checker.rollback_watermark(mark);
                    checker.failed_implicit_trials.insert(whole_key);
                    if expr_has_non_value_control_bind(expression, true) {
                        return Some(Err(error));
                    }
                    return None;
                }
            }
        }
        None
    } else if is_std_or_eager {
        let plain_key = implicit_trial_key(
            checker,
            expression.span,
            &resolved,
            ImplicitTrialKind::PlainBlock,
        );
        if checker.failed_implicit_trials.contains(&plain_key) {
            return None;
        }
        let mark = checker.begin_watermark();
        checker.recovering = false;
        checker.suppress_implicit_control_at = Some(expression.span);
        let plain = checker.expression(expression, Some(expected));
        match plain {
            Ok(typed) => {
                checker.recovering = mark.recovering;
                checker.commit_watermark(mark);
                Some(Ok(typed))
            }
            Err(plain_error) => {
                checker.rollback_watermark(mark);
                checker.failed_implicit_trials.insert(plain_key);
                let whole_key = implicit_trial_key(
                    checker,
                    expression.span,
                    &resolved,
                    ImplicitTrialKind::WholeComputation,
                );
                if !checker.failed_implicit_trials.contains(&whole_key) {
                    let mark = checker.begin_watermark();
                    checker.recovering = false;
                    let trial = check_implicit_inner(
                        checker,
                        &ident("$implicit", expression.span),
                        &comp,
                        Some(expected),
                        false,
                        false,
                    );
                    match trial {
                        Ok(typed) => {
                            checker.recovering = mark.recovering;
                            checker.commit_watermark(mark);
                            return Some(Ok(typed));
                        }
                        Err(_) => {
                            checker.rollback_watermark(mark);
                            checker.failed_implicit_trials.insert(whole_key);
                        }
                    }
                }
                Some(Err(plain_error))
            }
        }
    } else {
        let whole_key = implicit_trial_key(
            checker,
            expression.span,
            &resolved,
            ImplicitTrialKind::WholeComputation,
        );
        if !checker.failed_implicit_trials.contains(&whole_key) {
            let mark = checker.begin_watermark();
            checker.recovering = false;
            let trial = check_implicit_inner(
                checker,
                &ident("$implicit", expression.span),
                &comp,
                Some(expected),
                false,
                false,
            );
            match trial {
                Ok(typed) => {
                    checker.recovering = mark.recovering;
                    checker.commit_watermark(mark);
                    return Some(Ok(typed));
                }
                Err(_) => {
                    checker.rollback_watermark(mark);
                    checker.failed_implicit_trials.insert(whole_key);
                }
            }
        }
        None
    }
}

fn has_only_plain_returns(body: &ComputationBlock, allow_do: bool) -> bool {
    fn plain_or_return(body: &ComputationBlock, allow_do: bool) -> bool {
        body.statements.iter().all(|statement| {
            (allow_do || !statement.do_keyword)
                && match &statement.kind {
                    ComputationStatementKind::Let(_, false)
                    | ComputationStatementKind::Expression(_)
                    | ComputationStatementKind::Operation("Return", _) => true,
                    ComputationStatementKind::If(_, yes, no) => {
                        plain_or_return(yes, allow_do)
                            && no.as_ref().is_none_or(|b| plain_or_return(b, allow_do))
                    }
                    ComputationStatementKind::IfLet(if_let) => {
                        plain_or_return(&if_let.then_branch, allow_do)
                            && if_let
                                .else_branch
                                .as_ref()
                                .is_none_or(|b| plain_or_return(b, allow_do))
                    }
                    ComputationStatementKind::For(_, _, body)
                    | ComputationStatementKind::While(_, body) => plain_or_return(body, allow_do),
                    ComputationStatementKind::WhileLet(while_let) => {
                        plain_or_return(&while_let.body, allow_do)
                    }
                    _ => false,
                }
        })
    }
    !is_plain_direct_block(body) && plain_or_return(body, allow_do)
}

type StagedComputation = (Vec<(Local, TypedExpr)>, Expr);

pub(super) fn check_implicit(
    checker: &mut Checker<'_>,
    builder: &Ident,
    body: &ComputationBlock,
    expected: Option<&Type>,
    at_function_body: bool,
) -> Result<TypedExpr, Diagnostic> {
    check_implicit_inner(checker, builder, body, expected, at_function_body, true)
}

fn check_implicit_inner(
    checker: &mut Checker<'_>,
    builder: &Ident,
    body: &ComputationBlock,
    expected: Option<&Type>,
    at_function_body: bool,
    allow_control_fallback: bool,
) -> Result<TypedExpr, Diagnostic> {
    bounded_depth(checker.computation_depth + body.depth + 4, body.span)?;
    checker.computation_depth += 4;
    let checked = if let Some(builder) = builder.text.strip_prefix("$implicit.body.") {
        checker.implicit_sequence(builder, body, expected)
    } else {
        let forced = builder.text.strip_prefix("$implicit.root.");
        if forced.is_none()
            && let Some(expected_ty) = expected
            && checker.is_discarded_do_hint(expected_ty)
            && let Some(result) = checker.check_discarded_do(builder, body, expected_ty)
        {
            checker.computation_depth -= 4;
            return result;
        }
        if forced.is_none() && matches!(checker.return_scope, ReturnScope::Target(_)) {
            let has_unique_builder =
                expected.is_some_and(|ty| checker.implicit_candidates(ty, true).len() == 1);
            if has_only_plain_returns(body, has_unique_builder) {
                if !has_unique_builder {
                    checker.scopes.push(BTreeMap::new());
                    let direct = checker.direct_root(Vec::new(), body, expected);
                    checker.scopes.pop();
                    checker.computation_depth -= 4;
                    return direct;
                }
                let resolved = checker.inference.resolve(expected.unwrap());
                let key = implicit_trial_key(
                    checker,
                    body.span,
                    &resolved,
                    ImplicitTrialKind::PlainBlock,
                );
                if !checker.failed_implicit_trials.contains(&key) {
                    let mark = checker.begin_watermark();
                    checker.recovering = false;
                    checker.scopes.push(BTreeMap::new());
                    let trial = checker.plain_direct_root(Vec::new(), body, body.span, expected);
                    checker.scopes.pop();
                    if let Ok(typed) = trial {
                        checker.recovering = mark.recovering;
                        checker.commit_watermark(mark);
                        checker.computation_depth -= 4;
                        return Ok(typed);
                    }
                    checker.rollback_watermark(mark);
                    checker.failed_implicit_trials.insert(key);
                }
            }
        }
        // GD38 B: try a plain bare-`do` body directly first even when a unique builder exists
        // (except at non-function `unit` positions, preserving D1 / `Trace.tc`).
        if forced.is_none()
            && is_plain_direct_block(body)
            && let Some(expected_ty) = expected
        {
            let resolved = checker.inference.resolve(expected_ty);
            let is_unit_like = resolved == Type::Unit
                || (checker.is_last_value_hint(&resolved)
                    && !checker.implicit_candidates(&Type::Unit, true).is_empty());
            if !(is_unit_like && !at_function_body)
                && checker.implicit_candidates(&resolved, true).len() == 1
            {
                let key = implicit_trial_key(
                    checker,
                    body.span,
                    &resolved,
                    ImplicitTrialKind::PlainBlock,
                );
                if !checker.failed_implicit_trials.contains(&key) {
                    let mark = checker.begin_watermark();
                    checker.recovering = false;
                    checker.scopes.push(BTreeMap::new());
                    let trial = checker.plain_direct_root(Vec::new(), body, body.span, expected);
                    checker.scopes.pop();
                    if let Ok(typed) = trial {
                        checker.recovering = mark.recovering;
                        checker.commit_watermark(mark);
                        checker.computation_depth -= 4;
                        return Ok(typed);
                    }
                    checker.rollback_watermark(mark);
                    checker.failed_implicit_trials.insert(key);
                }
            }
        }
        // GD38 C: braced `$implicit` block whose binds appear only inside control statements.
        if allow_control_fallback
            && forced.is_none()
            && !is_plain_direct_block(body)
            && !body_has_top_level_bind(body)
            && body_has_control_bind(body)
            && !body_has_return_before_statement(body)
            && let Some(expected_ty) = expected
        {
            let resolved = checker.inference.resolve(expected_ty);
            if !matches!(resolved, Type::Unit | Type::Error | Type::Infer(_)) {
                let candidates = checker.implicit_candidates(&resolved, true);
                if let [target_builder] = candidates.as_slice()
                    && target_builder == "IO"
                    && checker.names.origin("IO") == ModuleOrigin::Std
                    && let Some(ok) = try_io_direct(checker, body, expected, &resolved)
                {
                    checker.computation_depth -= 4;
                    return ok;
                }
            }
        }
        checker
            .keep_unit_context(forced, expected, body.span)
            .and_then(|()| {
                // A built computation is a boundary: its statements end up in the builder's
                // closures. A plain bare-`do` body with no binds runs directly as ordinary code
                // whenever no unique builder is selected from `expected`.
                let preserve_loop = checker.runs_directly(forced, expected)
                    || (forced.is_none()
                        && is_plain_direct_block(body)
                        && expected
                            .is_none_or(|ty| checker.implicit_candidates(ty, true).len() != 1));
                let (outer_loop, outer_return) = if preserve_loop {
                    (checker.normal_loop_depth, None)
                } else {
                    (
                        std::mem::take(&mut checker.normal_loop_depth),
                        Some(std::mem::replace(
                            &mut checker.return_scope,
                            ReturnScope::ComputationBoundary,
                        )),
                    )
                };
                let outer = checker
                    .scopes
                    .iter()
                    .flat_map(|scope| scope.values())
                    .map(|local| (local.id, local.clone()))
                    .collect();
                checker.scopes.push(BTreeMap::new());
                let result = checker.implicit_root(forced, body, expected, &outer);
                checker.scopes.pop();
                if let Some(outer_return) = outer_return {
                    checker.return_scope = outer_return;
                }
                checker.normal_loop_depth = outer_loop;
                result
            })
    };
    checker.computation_depth -= 4;
    checked
}

impl Checker<'_> {
    /// Whether an implicit computation runs its IO binds where it is written (`direct_root`): `forced`
    /// is the builder name after `$implicit.root.`. Such a body is ordinary code of the enclosing
    /// function, so a loop around it stays the target of its `break` and `continue` (W02).
    fn runs_directly(&self, forced: Option<&str>, expected: Option<&Type>) -> bool {
        forced == Some("$direct") || (forced.is_none() && self.direct_context(expected))
    }

    /// A body whose known result type no computation builder produces (such as the
    /// `i32` of `def main :: unit -> i32`) runs its IO binds directly instead of building one.
    /// So does a body in the value position of a last expression that `last_value` is checking
    /// (W38): its expected type is that hint, which stands where `unit` stood.
    fn direct_context(&self, expected: Option<&Type>) -> bool {
        let Some(expected) = expected.map(|ty| self.inference.resolve(ty)) else {
            return false;
        };
        match expected {
            Type::Error => false,
            Type::Infer(_) => self.is_last_value_hint(&expected),
            _ => self.implicit_candidates(&expected, true).is_empty(),
        }
    }

    /// Whether `expected` matches an active discarded-statement `$implicit` hint (GD81).
    fn is_discarded_do_hint(&self, expected: &Type) -> bool {
        let resolved = self.inference.resolve(expected);
        !matches!(resolved, Type::Error)
            && self
                .discarded_do_hints
                .iter()
                .any(|hint| self.inference.resolve(hint) == resolved)
    }

    /// GD81: decides whether a branch of a discarded statement runs its binds directly (`std::IO`
    /// or control-statement-only binds) or builds a value (`Maybe`/`Result`/custom builder).
    #[inline(never)]
    fn check_discarded_do(
        &mut self,
        builder: &Ident,
        body: &ComputationBlock,
        expected: &Type,
    ) -> Option<Result<TypedExpr, Diagnostic>> {
        if is_plain_direct_block(body) {
            let result =
                check_implicit_inner(self, builder, body, None, false, false).and_then(|typed| {
                    self.same(&typed.ty, expected, body.span)?;
                    Ok(typed)
                });
            return Some(result);
        }
        enum Probe {
            Builder(String),
            ControlOnly,
            Unknown,
        }
        let mark = self.begin_watermark();
        self.recovering = false;
        self.scopes.push(BTreeMap::new());
        let mut probe = Probe::ControlOnly;
        let mut index = 0;
        while let Some(statement) = body.statements.get(index) {
            let group = recursive_group(&body.statements[index..]);
            if !group.is_empty() {
                if self.let_rec_group(&group).is_err() {
                    probe = Probe::Unknown;
                    break;
                }
                index += group.len();
                continue;
            }
            match &statement.kind {
                ComputationStatementKind::Let(binding, false) if binding.pattern.is_none() => {
                    let ann = match binding
                        .annotation
                        .as_ref()
                        .map(|ty| self.annotation(ty))
                        .transpose()
                    {
                        Ok(ann) => ann,
                        Err(_) => {
                            probe = Probe::Unknown;
                            break;
                        }
                    };
                    let Ok(value) = self.expression(&binding.value, ann.as_ref()) else {
                        probe = Probe::Unknown;
                        break;
                    };
                    self.bind(&binding.name, value.ty, binding.mutable);
                    index += 1;
                }
                ComputationStatementKind::Expression(_)
                | ComputationStatementKind::If(..)
                | ComputationStatementKind::IfLet(..)
                | ComputationStatementKind::For(..)
                | ComputationStatementKind::While(..)
                | ComputationStatementKind::WhileLet(..) => {
                    index += 1;
                }
                ComputationStatementKind::Let(binding, true) => {
                    probe = self
                        .expression(&binding.value, None)
                        .and_then(|v| self.implicit_source_builder(&v.ty, None, binding.value.span))
                        .map_or(Probe::Unknown, Probe::Builder);
                    break;
                }
                ComputationStatementKind::LetAnd(group) => {
                    probe = self
                        .expression(&group[0].value, None)
                        .and_then(|v| {
                            self.implicit_source_builder(&v.ty, None, group[0].value.span)
                        })
                        .map_or(Probe::Unknown, Probe::Builder);
                    break;
                }
                ComputationStatementKind::Do(value)
                | ComputationStatementKind::Operation("ReturnFrom" | "YieldFrom", value) => {
                    probe = self
                        .expression(value, None)
                        .and_then(|v| self.implicit_source_builder(&v.ty, None, value.span))
                        .map_or(Probe::Unknown, Probe::Builder);
                    break;
                }
                ComputationStatementKind::Match(value, _) => {
                    probe = self
                        .expression(value, None)
                        .and_then(|v| self.implicit_source_builder(&v.ty, None, value.span))
                        .map_or(Probe::Unknown, Probe::Builder);
                    break;
                }
                _ => {
                    probe = Probe::Unknown;
                    break;
                }
            }
        }
        self.scopes.pop();
        self.rollback_watermark(mark);
        let run_direct = matches!(probe, Probe::ControlOnly)
            || matches!(
                probe,
                Probe::Builder(ref name) if name == "IO" && self.names.origin("IO") == ModuleOrigin::Std
            );
        if run_direct {
            self.scopes.push(BTreeMap::new());
            let direct = self.direct_root(Vec::new(), body, Some(&Type::Unit));
            self.scopes.pop();
            let result = direct.and_then(|typed| {
                self.same(expected, &Type::Unit, body.span)?;
                Ok(typed)
            });
            return Some(result);
        }
        let result =
            check_implicit_inner(self, builder, body, None, false, false).and_then(|typed| {
                self.same(&typed.ty, expected, body.span)?;
                Ok(typed)
            });
        Some(result)
    }

    /// Whether the resolved type `expected` is the open hint of a last expression that
    /// `last_value` is checking.
    fn is_last_value_hint(&self, expected: &Type) -> bool {
        matches!(expected, Type::Infer(_))
            && self
                .last_value_hints
                .iter()
                .any(|hint| self.inference.resolve(hint) == *expected)
    }

    /// W38: a body in the value position of a last expression that `last_value` is checking was
    /// checked against `unit` before. When a builder produces `unit`, that builder still
    /// composes it: the hint takes `unit` here, and the body is checked as it was. Without such
    /// a builder the hint stays open and the body runs directly, as it did for `unit`.
    fn keep_unit_context(
        &mut self,
        forced: Option<&str>,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if forced.is_none()
            && let Some(expected) = expected
            && self.is_last_value_hint(&self.inference.resolve(expected))
            && !self.implicit_candidates(&Type::Unit, true).is_empty()
        {
            self.same(expected, &Type::Unit, span)?;
        }
        Ok(())
    }

    /// Whether `parameter` satisfies every class constraint attached to the numeric-literal
    /// inference variable `ty` (GD91). Returns `None` when `parameter` stays open (a fallback
    /// candidate), `Some(true)` if all constraints validate, and `Some(false)` otherwise.
    fn fits_numeric_literal(
        &self,
        ty: &Type,
        parameter: &Type,
        inference: &Inference,
    ) -> Option<bool> {
        let root = self.inference.resolve(ty);
        let resolved = inference.resolve(parameter);
        if matches!(resolved, Type::Variable(_) | Type::Infer(_)) {
            return None;
        }
        for constraint in &self.constraints {
            if self.inference.resolve(&constraint.ty) != root {
                continue;
            }
            let check = Constraint {
                class: constraint.class,
                ty: resolved.clone(),
                span: constraint.span,
            };
            if self.classes.validate(&check, &self.types).is_err() {
                return Some(false);
            }
        }
        Some(true)
    }

    fn implicit_candidates_for(
        &self,
        ty: &Type,
        operations: &[&str],
        result: bool,
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut candidates = Vec::new();
        let mut fallback = Vec::new();
        let mut numeric_rejected = Vec::new();
        let numeric_literal = !result && self.inference.is_numeric_literal(ty);
        for (builder, methods) in &self.names.builders {
            if !self.names.searchable(self.module, builder)
                || !self.names.in_sight_module(self.module, builder)
            {
                continue;
            }
            let Some(operation) = operations
                .iter()
                .copied()
                .find(|method| methods.contains(*method))
            else {
                continue;
            };
            let Some(function) = self.names.functions.get(&format!("{builder}.{operation}")) else {
                continue;
            };
            let scheme = &self.signatures[function.id];
            if scheme.is_poisoned() {
                continue;
            }
            let template = if result {
                &scheme.signature.result
            } else if let Some(parameter) = scheme.signature.parameters.first() {
                parameter
            } else {
                continue;
            };
            let mut inference = self.inference.clone();
            let substitutions = scheme
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let parameter = polymorph::substitute(template, &substitutions);
            if inference
                .unify(ty, &parameter, &self.types, Span::default())
                .is_ok()
            {
                if numeric_literal {
                    match self.fits_numeric_literal(ty, &parameter, &inference) {
                        Some(true) => candidates.push(builder.clone()),
                        None => fallback.push(builder.clone()),
                        Some(false) => {
                            if inference.resolve(&parameter).is_numeric() {
                                numeric_rejected.push(builder.clone());
                            }
                        }
                    }
                } else if matches!(template, Type::Variable(_) | Type::Application(..)) {
                    fallback.push(builder.clone());
                } else {
                    candidates.push(builder.clone());
                }
            }
        }
        (candidates, fallback, numeric_rejected)
    }

    fn implicit_candidates(&self, ty: &Type, result: bool) -> Vec<String> {
        if result {
            let (candidates, _, _) = self.implicit_candidates_for(
                ty,
                &[
                    "Run",
                    "Delay",
                    "Return",
                    "Yield",
                    "Zero",
                    "BindReturn",
                    "Bind2",
                ],
                true,
            );
            return candidates;
        }
        let (candidates, fallback, numeric_rejected) =
            self.implicit_candidates_for(ty, &["Bind"], false);
        if !candidates.is_empty() {
            return candidates;
        }
        if !fallback.is_empty() {
            return fallback;
        }
        let (alt_candidates, alt_fallback, alt_numeric_rejected) =
            self.implicit_candidates_for(ty, &["BindReturn", "Bind2", "MergeSources"], false);
        if !alt_candidates.is_empty() {
            alt_candidates
        } else if !alt_fallback.is_empty() {
            alt_fallback
        } else if !numeric_rejected.is_empty() {
            numeric_rejected
        } else {
            alt_numeric_rejected
        }
    }

    fn matches_own_return_from(&self, builder: &str, value_ty: &Type, expected: &Type) -> bool {
        if self.inference.is_open(expected) {
            return false;
        }
        let Some(methods) = self.names.builders.get(builder) else {
            return false;
        };
        if !methods.contains("ReturnFrom") {
            return false;
        }
        let Some(function) = self.names.functions.get(&format!("{builder}.ReturnFrom")) else {
            return false;
        };
        let scheme = &self.signatures[function.id];
        if scheme.is_poisoned() {
            return false;
        }
        let Some(param_template) = scheme.signature.parameters.first() else {
            return false;
        };
        if matches!(param_template, Type::Variable(_)) {
            return false;
        }
        let mut inference = self.inference.clone();
        let substitutions = scheme
            .variables
            .iter()
            .map(|name| (name.clone(), inference.fresh()))
            .collect();
        let param = polymorph::substitute(param_template, &substitutions);
        let result = polymorph::substitute(&scheme.signature.result, &substitutions);
        inference
            .unify(value_ty, &param, &self.types, Span::default())
            .is_ok()
            && inference
                .unify(expected, &result, &self.types, Span::default())
                .is_ok()
    }

    fn implicit_source_builder(
        &self,
        ty: &Type,
        preferred: Option<&str>,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let candidates = self.implicit_candidates(ty, false);
        if let Some(preferred) =
            preferred.filter(|name| candidates.iter().any(|candidate| candidate == name))
        {
            return Ok(preferred.to_owned());
        }
        if let [builder] = candidates.as_slice() {
            return Ok(builder.clone());
        }
        Err(Diagnostic::of(
            DiagnosticKind::NoBuilderForValue,
            if candidates.is_empty() {
                "no computation builder has a Bind operation for this value; use an explicit builder or a type annotation".into()
            } else {
                format!(
                    "ambiguous computation builders: {}; use an explicit Builder {{ ... }} or a result type annotation",
                    candidates.join(", ")
                )
            },
            span,
        ))
    }

    fn implicit_function(
        &mut self,
        builder: &str,
        operation: &str,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let expression = make(
            ExprKind::QualifiedFunction(ident(&format!("{builder}.{operation}"), span)),
            span,
            1,
        )?;
        self.expression(&expression, None)
    }

    fn implicit_apply(
        &mut self,
        callee: TypedExpr,
        arguments: Vec<TypedExpr>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let (parameters, result) = self.call_signature(&callee.ty, arguments.len(), span)?;
        for (value, parameter) in arguments.iter().zip(parameters) {
            self.same(&value.ty, &parameter, value.span)?;
        }
        self.finish_expression(Self::call_kind(callee, arguments), result, None, span)
    }

    /// A computation body that runs its IO binds directly, after the already
    /// checked `prefix` bindings; kept out of `implicit_root`'s frame.
    #[inline(never)]
    fn direct_root(
        &mut self,
        prefix: Vec<(Local, TypedExpr)>,
        body: &ComputationBlock,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let trailing_do = body.statements.last().and_then(|last| {
            (matches!(last.kind, ComputationStatementKind::Expression(_)) && last.do_keyword)
                .then_some(last.span)
        });
        let result = if let Some(span) = trailing_do {
            let checked = self.expression(&direct_block(body)?, Some(&Type::Unit))?;
            if let Some(expected) = expected {
                self.same(&checked.ty, expected, span)?;
            }
            checked
        } else {
            self.expression(&direct_block(body)?, expected)?
        };
        Ok(typed_block(prefix, result, body.span))
    }

    /// W46: runs `remaining` directly while preserving the `unit` operand check when a branch or
    /// tail ends in a statement written `do expr`.
    fn plain_direct_root(
        &mut self,
        prefix: Vec<(Local, TypedExpr)>,
        remaining: &ComputationBlock,
        body_span: Span,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        if body_ends_in_do(remaining) {
            let checked = self.direct_root(prefix, remaining, Some(&Type::Unit))?;
            if let Some(expected) = expected {
                self.same(&checked.ty, expected, body_span)?;
            }
            return Ok(checked);
        }
        self.direct_root(prefix, remaining, expected)
    }

    /// W46: checks a plain bare-`do` body that ends in an ordinary non-`do` expression by checking
    /// all preceding plain statements directly and delegating the final expression to `last_value`
    /// so CTL-035's unresolved-tail and `value_ends_in_do` rules still apply.
    #[inline(never)]
    fn plain_direct_with_last_value(
        &mut self,
        mut prefix: Vec<(Local, TypedExpr)>,
        remaining: &ComputationBlock,
        body_span: Span,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let Some((last, head)) = remaining.statements.split_last() else {
            unreachable!("plain_direct_with_last_value requires a trailing expression")
        };
        let ComputationStatementKind::Expression(last_expr) = &last.kind else {
            unreachable!("plain_direct_with_last_value requires an expression tail")
        };
        let mut bindings = Vec::with_capacity(head.len());
        for statement in head {
            let span = statement.span;
            bindings.push(match &statement.kind {
                ComputationStatementKind::Let(binding, false) => binding.clone(),
                ComputationStatementKind::Expression(value) => Binding {
                    name: ident("_", span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", span)),
                    value: value.clone(),
                    else_branch: None,
                },
                ComputationStatementKind::If(..)
                | ComputationStatementKind::IfLet(..)
                | ComputationStatementKind::For(..)
                | ComputationStatementKind::While(..)
                | ComputationStatementKind::WhileLet(..) => Binding {
                    name: ident("_", span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", span)),
                    value: direct_control(statement)?.unwrap(),
                    else_branch: None,
                },
                _ => unreachable!("is_plain_direct_block verified plain statements"),
            });
        }
        if let Some(split) = bindings.iter().position(|b| b.pattern.is_some()) {
            let head_checked = self.block_bindings(&bindings[..split], None)?;
            prefix.extend(head_checked);
            let mut tail_stmts = Vec::with_capacity(head.len() - split);
            tail_stmts.extend(head[split + 1..].iter().cloned());
            tail_stmts.push(last.clone());
            let tail_span = last.span;
            let tail_depth = remaining.depth;
            let tail_block = ComputationBlock {
                statements: tail_stmts,
                span: tail_span,
                depth: tail_depth,
            };
            let rest = make(
                ExprKind::Computation(ident("$implicit", tail_span), Box::new(tail_block)),
                tail_span,
                tail_depth + 1,
            )?;
            let matched = self.lower_pattern_binding(&bindings[split], rest, expected, None)?;
            return Ok(typed_block(prefix, matched, body_span));
        }
        prefix.extend(self.block_bindings(&bindings, None)?);
        self.last_value(prefix, last_expr, last.span, body_span, expected)
    }

    /// The value of a body that names no builder, binds nothing and ends in an expression:
    /// top-level code (W38), and a lambda or block without a result type (W43). Bare `do`s are
    /// unit statements, so the last expression is the body's value, unless its type is unit, an
    /// error or open (no number literal), which keeps the unit statement and `()` of before (same
    /// IR). The expression is checked against a fresh hint, not against nothing, so that the
    /// implicit bodies in its value position (the arms of a last `match`) run directly as they
    /// did when it was checked as a unit statement. When one of those bodies ends in a statement
    /// written `do expr`, which has no value, the expression is that unit statement still: it is
    /// checked against `unit`, operands of `do` and sibling arms included. Kept out of
    /// `implicit_root`'s frame.
    #[inline(never)]
    fn last_value(
        &mut self,
        mut prefix: Vec<(Local, TypedExpr)>,
        value: &Expr,
        statement: Span,
        body: Span,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let unit_statement = value_ends_in_do(value);
        let hint = if unit_statement {
            Type::Unit
        } else {
            self.inference.fresh()
        };
        self.last_value_hints.push(hint.clone());
        let checked = self.expression(value, Some(&hint));
        self.last_value_hints.pop();
        let checked = checked?;
        let ty = self.inference.resolve(&checked.ty);
        let unit = unit_statement
            || matches!(ty, Type::Unit | Type::Error)
            || (matches!(ty, Type::Infer(_)) && !self.inference.is_numeric_literal(&ty));
        if !unit {
            if let Some(expected) = expected {
                self.same(&checked.ty, expected, value.span)?;
            }
            return Ok(typed_block(prefix, checked, body));
        }
        self.same(&checked.ty, &Type::Unit, statement)?;
        let local = self.bind(&ident("_", statement), checked.ty.clone(), false);
        prefix.push((local, checked));
        let result = self.expression(&make(ExprKind::Unit, body, 1)?, expected)?;
        Ok(typed_block(prefix, result, body))
    }

    /// Checks and binds what a computation body does before the statement that needs the builder:
    /// ordinary `let`s, expression statements, and `let rec` groups, whose names are bound
    /// together as in a block (B09). Returns how many statements it took; kept out of
    /// `implicit_root`'s frame.
    #[inline(never)]
    fn implicit_prefix(
        &mut self,
        body: &ComputationBlock,
        prefix: &mut Vec<(Local, TypedExpr)>,
        direct_controls: bool,
    ) -> Result<usize, Diagnostic> {
        let mut count = 0;
        while let Some(statement) = body.statements.get(count) {
            if direct_controls && count + 1 >= body.statements.len() {
                break;
            }
            let group = recursive_group(&body.statements[count..]);
            if !group.is_empty() {
                if direct_controls && count + group.len() >= body.statements.len() {
                    break;
                }
                prefix.extend(self.let_rec_group(&group)?);
                count += group.len();
                continue;
            }
            let binding = match &statement.kind {
                ComputationStatementKind::Let(binding, false) if binding.pattern.is_none() => {
                    binding.clone()
                }
                ComputationStatementKind::Expression(value) => Binding {
                    name: ident("_", statement.span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", statement.span)),
                    value: value.clone(),
                    else_branch: None,
                },
                _ if direct_controls => match direct_control(statement)? {
                    Some(value) => Binding {
                        name: ident("_", statement.span),
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: Some(annotation("unit", statement.span)),
                        value,
                        else_branch: None,
                    },
                    None => break,
                },
                _ => break,
            };
            let expected = binding
                .annotation
                .as_ref()
                .map(|ty| self.annotation(ty))
                .transpose()?;
            let value = self.expression(&binding.value, expected.as_ref())?;
            self.require_use(&binding, &value.ty)?;
            let local = self.bind(&binding.name, value.ty.clone(), binding.mutable);
            prefix.push((local, value));
            count += 1;
        }
        Ok(count)
    }

    /// GD91: probes past destructuring `let` statements before the first bind on a watermark so
    /// the whole body stays inside the chosen builder's `Delay` when `implicit_root` lowers it.
    #[inline(never)]
    fn probe_builder_after_pattern_let(
        &mut self,
        body: &ComputationBlock,
        entry: bool,
        tail: bool,
    ) -> Result<Option<(String, bool)>, Diagnostic> {
        let limit = if tail {
            body.statements.len().saturating_sub(1)
        } else {
            body.statements.len()
        };
        let mark = self.begin_watermark();
        self.recovering = false;
        self.scopes.push(BTreeMap::new());
        let mut assumed_direct = false;
        let mut index = 0usize;
        let outcome = (|| -> Result<Option<(String, bool)>, Diagnostic> {
            while index < limit {
                let group = recursive_group(&body.statements[index..limit]);
                if !group.is_empty() {
                    let _ = self.let_rec_group(&group)?;
                    index += group.len();
                    continue;
                }
                let statement = &body.statements[index];
                match &statement.kind {
                    ComputationStatementKind::Let(binding, false) => {
                        let expected = binding
                            .annotation
                            .as_ref()
                            .map(|ty| self.annotation(ty))
                            .transpose()?;
                        let value = self.expression(&binding.value, expected.as_ref())?;
                        self.require_use(binding, &value.ty)?;
                        if let Some((pattern, _)) = binding.pattern.as_deref() {
                            self.bind_pattern_for_probe(pattern, value)?;
                        } else {
                            self.bind(&binding.name, value.ty.clone(), binding.mutable);
                        }
                        index += 1;
                    }
                    ComputationStatementKind::Expression(value) => {
                        let unit = Type::Unit;
                        let _ = self.expression(value, Some(&unit))?;
                        index += 1;
                    }
                    ComputationStatementKind::Let(binding, true) => {
                        let value = self.expression(&binding.value, None)?;
                        let chosen =
                            self.implicit_source_builder(&value.ty, None, binding.value.span)?;
                        return Ok(Some((chosen, assumed_direct)));
                    }
                    ComputationStatementKind::LetAnd(group) => {
                        let value = self.expression(&group[0].value, None)?;
                        let chosen =
                            self.implicit_source_builder(&value.ty, None, group[0].value.span)?;
                        return Ok(Some((chosen, assumed_direct)));
                    }
                    ComputationStatementKind::Do(source)
                    | ComputationStatementKind::Operation("ReturnFrom" | "YieldFrom", source) => {
                        let value = self.expression(source, None)?;
                        let chosen = self.implicit_source_builder(&value.ty, None, source.span)?;
                        return Ok(Some((chosen, assumed_direct)));
                    }
                    ComputationStatementKind::Match(source, _) => {
                        let value = self.expression(source, None)?;
                        let chosen = self.implicit_source_builder(&value.ty, None, source.span)?;
                        return Ok(Some((chosen, assumed_direct)));
                    }
                    _ if entry => {
                        if let Some(control_expr) = direct_control(statement)? {
                            assumed_direct = true;
                            let unit = Type::Unit;
                            let _ = self.expression(&control_expr, Some(&unit))?;
                            index += 1;
                        } else {
                            return Ok(None);
                        }
                    }
                    _ => return Ok(None),
                }
            }
            Ok(None)
        })();
        self.rollback_watermark(mark);
        outcome
    }

    fn implicit_root(
        &mut self,
        forced: Option<&str>,
        body: &ComputationBlock,
        expected: Option<&Type>,
        outer: &BTreeMap<usize, Local>,
    ) -> Result<TypedExpr, Diagnostic> {
        if self.runs_directly(forced, expected) {
            return self.direct_root(Vec::new(), body, expected);
        }
        let entry = forced == Some("$entry");
        let forced = forced.filter(|name| *name != "$entry");
        // W38, W43: the last statement of a body that names no builder is its value when it is an
        // expression. One written `do expr` is a unit statement.
        let tail = forced.is_none()
            && body.statements.last().is_some_and(|last| {
                matches!(last.kind, ComputationStatementKind::Expression(_)) && !last.do_keyword
            });
        let mut builder = forced.map(str::to_owned).or_else(|| {
            let candidates = self.implicit_candidates(expected?, true);
            (candidates.len() == 1).then(|| candidates[0].clone())
        });
        let mut prefix = Vec::new();
        let mut remaining = body.clone();
        let mut assumed_direct = false;
        if builder.is_none() && has_pattern_before_bind(&remaining, entry, tail) {
            let key = (body.span.source, body.span.start, body.span.end);
            let cached = expected
                .is_none()
                .then(|| self.probed_implicit_builders.get(&key).cloned())
                .flatten();
            let probed = if let Some(cached) = cached {
                Some(cached)
            } else {
                let result = self.probe_builder_after_pattern_let(&remaining, entry, tail)?;
                if let Some(found) = &result
                    && expected.is_none()
                {
                    self.probed_implicit_builders.insert(key, found.clone());
                }
                result
            };
            if let Some((chosen, direct)) = probed {
                builder = Some(chosen);
                assumed_direct = direct;
            }
        }
        if builder.is_none() {
            // The prefix stops before the statement that is the body's value.
            let last = if tail {
                remaining.statements.pop()
            } else {
                None
            };
            let count = self.implicit_prefix(&remaining, &mut prefix, false)?;
            remaining.statements.extend(last);
            remaining.statements.drain(..count);
            // W31: top-level code that ends in an expression runs directly when its builder is IO,
            // so the `while`, `for` and `if` statements before its first bind are checked as that
            // code runs them.
            assumed_direct = entry
                && remaining.statements.first().is_some_and(|statement| {
                    matches!(
                        statement.kind,
                        ComputationStatementKind::If(..)
                            | ComputationStatementKind::IfLet(..)
                            | ComputationStatementKind::For(..)
                            | ComputationStatementKind::While(..)
                            | ComputationStatementKind::WhileLet(..)
                    )
                });
            if assumed_direct {
                let count = self.implicit_prefix(&remaining, &mut prefix, true)?;
                remaining.statements.drain(..count);
            }
            if let Some(statement) = remaining.statements.first_mut() {
                let source = match &mut statement.kind {
                    ComputationStatementKind::Let(binding, true) => Some(&mut binding.value),
                    ComputationStatementKind::LetAnd(group) => Some(&mut group[0].value),
                    ComputationStatementKind::Do(value) => Some(value),
                    ComputationStatementKind::Match(value, _) => Some(value.as_mut()),
                    ComputationStatementKind::Operation("ReturnFrom" | "YieldFrom", value) => {
                        Some(value)
                    }
                    _ => None,
                };
                if let Some(source) = source {
                    let value = self.expression(source, None)?;
                    builder = Some(self.implicit_source_builder(&value.ty, None, source.span)?);
                    let name = ident("$implicit.source", source.span);
                    let local = self.bind(&name, value.ty.clone(), false);
                    *source = make(ExprKind::Name(name), source.span, 1)?;
                    prefix.push((local, value));
                }
            }
            if assumed_direct && builder.is_none() {
                return self.plain_direct_root(prefix, &remaining, body.span, expected);
            }
        }
        let Some(builder) = builder else {
            let result = match remaining.statements.as_slice() {
                [] => self.expression(&make(ExprKind::Unit, body.span, 1)?, expected)?,
                [
                    ComputationStatement {
                        kind: ComputationStatementKind::Operation("Return", value),
                        ..
                    },
                ] => self.expression(value, expected)?,
                [
                    ComputationStatement {
                        kind: ComputationStatementKind::Expression(value),
                        span,
                        do_keyword: false,
                    },
                ] if tail => return self.last_value(prefix, value, *span, body.span, expected),
                _ if forced.is_none() && is_plain_direct_block(&remaining) => {
                    if tail {
                        return self
                            .plain_direct_with_last_value(prefix, &remaining, body.span, expected);
                    }
                    return self.plain_direct_root(prefix, &remaining, body.span, expected);
                }
                _ => return Err(cannot_infer_builder(body.span)),
            };
            return Ok(typed_block(prefix, result, body.span));
        };
        if entry && builder == "IO" {
            return self.direct_root(prefix, &remaining, expected);
        }
        if assumed_direct {
            return Err(cannot_infer_builder(body.span));
        }
        let names = self.names;
        let methods = &names.builders[&builder];
        let mut required = expected.cloned().unwrap_or_else(|| self.inference.fresh());
        let run = if methods.contains("Run") {
            let callee = self.implicit_function(&builder, "Run", body.span)?;
            let (parameters, result) = self.call_signature(&callee.ty, 1, body.span)?;
            self.same(&result, &required, body.span)?;
            required = parameters[0].clone();
            Some(callee)
        } else {
            None
        };
        let delay = if methods.contains("Delay") {
            let callee = self.implicit_function(&builder, "Delay", body.span)?;
            let (parameters, result) = self.call_signature(&callee.ty, 1, body.span)?;
            self.same(&result, &required, body.span)?;
            let (arguments, result) = self.call_signature(&parameters[0], 1, body.span)?;
            self.same(&arguments[0], &Type::Unit, body.span)?;
            required = result;
            Some(callee)
        } else {
            None
        };
        let result = self.implicit_sequence(&builder, &remaining, Some(&required))?;
        let mut result = typed_block(prefix, result, body.span);
        if let Some(delay) = delay {
            let parameter = self.bind(&ident("$implicit.unit", body.span), Type::Unit, false);
            let closure = self.checked_lambda(
                vec![parameter],
                result,
                outer,
                None,
                body.span,
                LambdaKind::Function,
            )?;
            result = self.implicit_apply(delay, vec![closure], body.span)?;
        }
        if let Some(run) = run {
            result = self.implicit_apply(run, vec![result], body.span)?;
        }
        if let Some(expected) = expected {
            self.same(&result.ty, expected, body.span)?;
        }
        Ok(result)
    }

    fn implicit_sequence(
        &mut self,
        builder: &str,
        body: &ComputationBlock,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let names = self.names;
        let builder_name = ident(builder, body.span);
        let lowering = Lowering {
            builder: &builder_name,
            methods: &names.builders[builder],
            implicit: true,
        };
        match body.statements.first().map(|statement| &statement.kind) {
            Some(
                ComputationStatementKind::Let(_, true)
                | ComputationStatementKind::Do(_)
                | ComputationStatementKind::Match(..),
            ) => self.implicit_binding(&lowering, body, expected),
            Some(ComputationStatementKind::LetAnd(group)) => {
                self.implicit_group(&lowering, group, body, expected)
            }
            _ => self.implicit_nonbinding_sequence(builder, body, expected),
        }
    }

    fn implicit_nonbinding_sequence(
        &mut self,
        builder: &str,
        body: &ComputationBlock,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let names = self.names;
        let builder_name = ident(builder, body.span);
        let lowering = Lowering {
            builder: &builder_name,
            methods: &names.builders[builder],
            implicit: true,
        };
        let Some(first) = body.statements.first() else {
            return self.expression(&lowering.call("Zero", Vec::new(), body.span)?, expected);
        };
        let mut prefix = Vec::new();
        for statement in &body.statements {
            prefix.push(match &statement.kind {
                ComputationStatementKind::Let(binding, false) => binding.clone(),
                ComputationStatementKind::Expression(value) => Binding {
                    name: ident("_", statement.span),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(annotation("unit", statement.span)),
                    value: value.clone(),
                    else_branch: None,
                },
                _ => break,
            });
        }
        if !prefix.is_empty() {
            let mut tail = body.clone();
            tail.statements.drain(..prefix.len());
            let result = implicit_body(builder, tail)?;
            return self.expression(&block(prefix, result, body.span)?, expected);
        }
        if let ComputationStatementKind::Operation("ReturnFrom", source) = &first.kind {
            let value = self.expression(source, None)?;
            let own_return_from = expected
                .is_some_and(|expected| self.matches_own_return_from(builder, &value.ty, expected));
            let source_builder = if own_return_from {
                builder.to_owned()
            } else {
                self.implicit_source_builder(&value.ty, Some(builder), source.span)
                    .unwrap_or_else(|_| builder.to_owned())
            };
            self.scopes.push(BTreeMap::new());
            let name = ident("$implicit.returned", source.span);
            let local = self.bind(&name, value.ty.clone(), false);
            let source = make(ExprKind::Name(name), source.span, 1)?;
            let expression = if source_builder == builder {
                lowering.call("ReturnFrom", vec![source], first.span)?
            } else {
                let foreign = ComputationBlock {
                    statements: vec![ComputationStatement {
                        kind: ComputationStatementKind::Operation("ReturnFrom", source),
                        span: first.span,
                        do_keyword: false,
                    }],
                    span: first.span,
                    depth: 2,
                };
                let result = lower(&ident(&source_builder, first.span), &foreign, names)?;
                lowering.call("Return", vec![result], first.span)?
            };
            let checked = self.expression(&expression, expected);
            self.scopes.pop();
            return Ok(typed_block(vec![(local, value)], checked?, first.span));
        }
        let mut single = body.clone();
        single.statements.truncate(1);
        let mut value = lowering.block(&single)?;
        if body.statements.len() > 1 {
            let mut tail = body.clone();
            tail.statements.remove(0);
            let rest = lowering.delay(implicit_body(builder, tail)?, body.span)?;
            value = lowering.call("Combine", vec![value, rest], body.span)?;
        }
        self.expression(&value, expected)
    }

    fn implicit_binding(
        &mut self,
        lowering: &Lowering<'_>,
        body: &ComputationBlock,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        self.scopes.push(BTreeMap::new());
        let checked =
            self.lower_implicit_binding(lowering, body)
                .and_then(|(local, value, expression)| {
                    self.expression(&expression, expected)
                        .map(|result| typed_block(vec![(local, value)], result, body.span))
                });
        self.scopes.pop();
        checked
    }

    fn lower_implicit_binding(
        &mut self,
        lowering: &Lowering<'_>,
        body: &ComputationBlock,
    ) -> Result<(Local, TypedExpr, Expr), Diagnostic> {
        let first = &body.statements[0];
        let mut binding = match &first.kind {
            ComputationStatementKind::Let(binding, true) => binding.clone(),
            ComputationStatementKind::Do(value) => Binding {
                name: ident("_", first.span),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: Some(annotation("unit", first.span)),
                value: value.clone(),
                else_branch: None,
            },
            ComputationStatementKind::Match(value, _) => Binding {
                name: ident("$computation_match", first.span),
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: None,
                value: (**value).clone(),
                else_branch: None,
            },
            _ => unreachable!(),
        };
        let value = self.expression(&binding.value, None)?;
        let source_builder = self.implicit_source_builder(
            &value.ty,
            Some(&lowering.builder.text),
            binding.value.span,
        )?;
        let source_name = ident("$implicit.bound", binding.value.span);
        let local = self.bind(&source_name, value.ty.clone(), false);
        binding.value = make(ExprKind::Name(source_name), binding.value.span, 1)?;
        let mut tail = body.clone();
        tail.statements.remove(0);
        let result = if source_builder == lowering.builder.text {
            if matches!(first.kind, ComputationStatementKind::Match(..))
                && !tail.statements.is_empty()
                && self.names.origin(&source_builder) != ModuleOrigin::Std
            {
                let ComputationStatementKind::Match(_, arms) = &first.kind else {
                    unreachable!()
                };
                let matched = lowering.match_binding(&binding.value, arms, first.span)?;
                let rest =
                    lowering.delay(implicit_body(&lowering.builder.text, tail)?, first.span)?;
                lowering.call("Combine", vec![matched, rest], first.span)?
            } else {
                let fused = lowering.methods.contains("BindReturn")
                    && matches!(first.kind, ComputationStatementKind::Let(_, true))
                    && matches!(
                        tail.statements.as_slice(),
                        [ComputationStatement {
                            kind: ComputationStatementKind::Operation("Return", _),
                            ..
                        }]
                    );
                let rest = if fused {
                    let ComputationStatementKind::Operation(_, value) = &tail.statements[0].kind
                    else {
                        unreachable!()
                    };
                    value.clone()
                } else {
                    lowering.implicit_tail(first, tail)?
                };
                let continuation = lowering.continuation(&binding, rest, first.span)?;
                lowering.call(
                    if fused { "BindReturn" } else { "Bind" },
                    vec![binding.value.clone(), continuation],
                    first.span,
                )?
            }
        } else if lowering.methods.contains("Using") {
            let callback = ident("$implicit.next", first.span);
            let payload = ident("$implicit.payload", first.span);
            let returned = make(
                ExprKind::Call(
                    Box::new(make(ExprKind::Name(callback.clone()), first.span, 1)?),
                    vec![make(ExprKind::Name(payload.clone()), first.span, 1)?],
                ),
                first.span,
                2,
            )?;
            let foreign = ComputationBlock {
                statements: vec![
                    ComputationStatement {
                        kind: ComputationStatementKind::Let(
                            Binding {
                                name: payload,
                                pattern: None,
                                mutable: false,
                                using: false,
                                recursion: Recursion::None,
                                annotation: None,
                                value: binding.value.clone(),
                                else_branch: None,
                            },
                            true,
                        ),
                        span: first.span,
                        do_keyword: false,
                    },
                    ComputationStatement {
                        kind: ComputationStatementKind::Operation("Return", returned),
                        span: first.span,
                        do_keyword: false,
                    },
                ],
                span: first.span,
                depth: 3,
            };
            let handler = lower(&ident(&source_builder, first.span), &foreign, self.names)?;
            let depth = handler.depth + 1;
            let handler = continuation_lambda(vec![(callback, false)], handler, first.span, depth)?;
            let continuation = lowering.continuation(
                &binding,
                lowering.implicit_tail(first, tail)?,
                first.span,
            )?;
            lowering.call("Using", vec![handler, continuation], first.span)?
        } else {
            let mut foreign = body.clone();
            if let ComputationStatementKind::Match(source, _) = &mut foreign.statements[0].kind {
                **source = binding.value;
            } else {
                foreign.statements[0].kind = ComputationStatementKind::Let(binding, true);
            }
            let computation = make(
                ExprKind::Computation(
                    ident(&format!("$implicit.root.{source_builder}"), body.span),
                    Box::new(foreign),
                ),
                body.span,
                body.depth + 1,
            )?;
            lowering.call("Return", vec![computation], first.span)?
        };
        Ok((local, value, result))
    }

    fn implicit_group(
        &mut self,
        lowering: &Lowering<'_>,
        group: &[Binding],
        body: &ComputationBlock,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        self.scopes.push(BTreeMap::new());
        let checked =
            self.lower_implicit_group(lowering, group, body)
                .and_then(|(staged, expression)| {
                    self.expression(&expression, expected)
                        .map(|result| typed_block(staged, result, body.span))
                });
        self.scopes.pop();
        checked
    }

    fn lower_implicit_group(
        &mut self,
        lowering: &Lowering<'_>,
        group: &[Binding],
        body: &ComputationBlock,
    ) -> Result<StagedComputation, Diagnostic> {
        let mut staged = Vec::new();
        let mut sources = Vec::new();
        let mut source_builder = None;
        for (index, binding) in group.iter().enumerate() {
            let value = self.expression(&binding.value, None)?;
            if source_builder.is_none() {
                source_builder = Some(self.implicit_source_builder(
                    &value.ty,
                    Some(&lowering.builder.text),
                    binding.value.span,
                )?);
            }
            let name = ident(&format!("$implicit.source.{index}"), binding.value.span);
            let local = self.bind(&name, value.ty.clone(), false);
            staged.push((local, value));
            sources.push(Binding {
                value: make(ExprKind::Name(name), binding.value.span, 1)?,
                ..binding.clone()
            });
        }
        let source_builder = source_builder.unwrap();
        let mut tail = body.clone();
        tail.statements.remove(0);
        let expression = if source_builder == lowering.builder.text {
            let fused = group.len() == 2
                && lowering.methods.contains("Bind2")
                && matches!(
                    tail.statements.as_slice(),
                    [ComputationStatement {
                        kind: ComputationStatementKind::Operation("Return", _),
                        ..
                    }]
                );
            let rest = if fused {
                let ComputationStatementKind::Operation(_, value) = &tail.statements[0].kind else {
                    unreachable!()
                };
                value.clone()
            } else {
                implicit_body(&source_builder, tail)?
            };
            lowering.and_bindings(&sources, rest, fused, body.span)?
        } else if lowering.methods.contains("Using") {
            let callback = ident("$implicit.next", body.span);
            let tuple = ident("$implicit.tuple", body.span);
            let mut values = Vec::new();
            let mut patterns = Vec::new();
            let mut locals = Vec::new();
            let mut handler_sources = Vec::new();
            for (index, binding) in sources.iter().enumerate() {
                let name = ident(&format!("$implicit_item_{index}"), binding.name.span);
                let value = make(ExprKind::Name(name.clone()), binding.name.span, 1)?;
                values.push(value.clone());
                patterns.push(Pattern {
                    kind: PatternKind::Binding(name.clone()),
                    span: binding.name.span,
                    depth: 1,
                });
                locals.push(Binding {
                    value,
                    ..binding.clone()
                });
                handler_sources.push(Binding {
                    name,
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: None,
                    value: binding.value.clone(),
                    else_branch: None,
                });
            }
            let returned = make(
                ExprKind::Call(
                    Box::new(make(ExprKind::Name(callback.clone()), body.span, 1)?),
                    vec![make(ExprKind::Tuple(values), body.span, 2)?],
                ),
                body.span,
                3,
            )?;
            let foreign = ComputationBlock {
                statements: vec![
                    ComputationStatement {
                        kind: ComputationStatementKind::LetAnd(handler_sources),
                        span: body.span,
                        do_keyword: false,
                    },
                    ComputationStatement {
                        kind: ComputationStatementKind::Operation("Return", returned),
                        span: body.span,
                        do_keyword: false,
                    },
                ],
                span: body.span,
                depth: 4,
            };
            let handler = lower(&ident(&source_builder, body.span), &foreign, self.names)?;
            let depth = handler.depth + 1;
            let handler = continuation_lambda(vec![(callback, false)], handler, body.span, depth)?;
            let rest = block(
                locals,
                implicit_body(&lowering.builder.text, tail)?,
                body.span,
            )?;
            let depth = rest.depth + 1;
            let matched = make(
                ExprKind::Match {
                    value: Box::new(make(ExprKind::Name(tuple.clone()), body.span, 1)?),
                    arms: vec![MatchArm {
                        pattern: Pattern {
                            kind: PatternKind::Tuple(patterns),
                            span: body.span,
                            depth: 2,
                        },
                        guard: None,
                        body: rest,
                        span: body.span,
                    }],
                    origin: MatchOrigin::Internal,
                },
                body.span,
                depth,
            )?;
            let continuation =
                continuation_lambda(vec![(tuple, false)], matched, body.span, depth + 1)?;
            lowering.call("Using", vec![handler, continuation], body.span)?
        } else {
            let mut foreign = body.clone();
            foreign.statements[0].kind = ComputationStatementKind::LetAnd(sources);
            let expression = make(
                ExprKind::Computation(
                    ident(&format!("$implicit.root.{source_builder}"), body.span),
                    Box::new(foreign),
                ),
                body.span,
                body.depth + 1,
            )?;
            lowering.call("Return", vec![expression], body.span)?
        };
        Ok((staged, expression))
    }
}

fn typed_block(bindings: Vec<(Local, TypedExpr)>, result: TypedExpr, span: Span) -> TypedExpr {
    if bindings.is_empty() {
        return result;
    }
    TypedExpr {
        ty: result.ty.clone(),
        kind: TypedExprKind::Block {
            bindings,
            result: Box::new(result),
        },
        span,
    }
}
