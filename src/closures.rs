use super::*;

#[path = "closures_rec.rs"]
mod letrec;

/// The value a lambda expression becomes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LambdaKind {
    /// A reusable function value. Copying it copies the captures, which need `Capture`.
    Function,
    /// The body of a `tzroutine { }` (TZ02), which runs once: its captures and result need `Send`.
    /// It was the `task { }` of the language until TZ12 removed `Task`.
    Once,
    /// The argument of `Owned.function` (B07): one parameter and borrowed `Send` captures.
    Owned,
}

impl Checker<'_> {
    /// `recursive` holds the `let rec` group that the lambda is a member of (B09; empty for any
    /// other lambda): the group's names are in scope in the body, and the lambda does not capture
    /// them.
    pub(super) fn lambda(
        &mut self,
        names: &[(Ident, bool)],
        body: &Expr,
        expected: Option<&Type>,
        span: Span,
        kind: LambdaKind,
        recursive: &[Local],
    ) -> Result<TypedExpr, Diagnostic> {
        let scoped =
            std::mem::take(&mut self.scoped_callback_lambda) && kind == LambdaKind::Function;
        if kind == LambdaKind::Owned && names.len() != 1 {
            return Err(Diagnostic::of(
                DiagnosticKind::OwnedFunctionParameterCount,
                "Owned.function takes a lambda with one parameter; take a tuple or return another function",
                span,
            ));
        }
        let (parameter_types, result) = if kind == LambdaKind::Once {
            let result = self.inference.fresh();
            if let Some(expected) = expected {
                self.same(&Type::Once(Box::new(result.clone())), expected, span)?;
            }
            (Vec::new(), self.inference.resolve(&result))
        } else {
            match expected {
                Some(ty) => self.call_signature(ty, names.len(), span)?,
                None => (
                    names.iter().map(|_| self.inference.fresh()).collect(),
                    self.inference.fresh(),
                ),
            }
        };
        let mut outer: BTreeMap<_, _> = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .map(|local| (local.id, local.clone()))
            .collect();
        letrec::leave_out(&mut outer, recursive);
        self.scopes.push(BTreeMap::new());
        let mut seen = BTreeSet::new();
        let mut parameters = Vec::new();
        let conventions = expected
            .map(|ty| self.inference.resolve(ty))
            .and_then(|ty| match ty {
                Type::Function(parameters, _) => Some(parameters.conventions.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let annotations = if conventions.is_empty() {
            BTreeMap::new()
        } else {
            parameter_annotations(body)
        };
        for (index, ((name, mutable), ty)) in names.iter().zip(parameter_types).enumerate() {
            if name.text != "_" && !seen.insert(name.text.clone()) {
                return Err(duplicate(name));
            }
            let local = self.bind(name, ty, *mutable);
            if matches!(
                conventions.get(index),
                Some(ParameterConvention::Read | ParameterConvention::Mut)
            ) && matches!(local.ty, Type::Reference(..))
                && !self.binds_annotated_reference(
                    &local.ty,
                    annotations.get(name.text.as_str()).copied(),
                )
            {
                self.read_value_parameters.insert(local.id);
            }
            parameters.push(local);
        }
        let outer_loop_depth = std::mem::take(&mut self.normal_loop_depth);
        let outer_return =
            std::mem::replace(&mut self.return_scope, ReturnScope::Target(result.clone()));
        self.at_function_body = true;
        let body = self.expression(body, Some(&result));
        self.return_scope = outer_return;
        self.normal_loop_depth = outer_loop_depth;
        let body = body?;
        self.scopes.pop();
        self.group_lambda(
            parameters, body, &outer, expected, span, kind, recursive, scoped,
        )
    }

    /// Whether a parameter of type `ref inner` (`parameter`) that a convention would read through
    /// (`read_value_parameters`) binds its reference instead, because its pattern is annotated
    /// with a reference type (A32): `\(text: ref string) -> …` where `[Read] string -> i64` is
    /// expected, or `\(counter: ref mut Counter) -> …` for a `mut Counter` parameter.
    ///
    /// It binds the reference only where the annotation could never match the value read
    /// through the parameter: `inner` is no inference variable, reference, type application,
    /// partial application of a type constructor or error, and `unify` equates `ref T` with
    /// nothing else. So each program that this changes is one whose annotated pattern failed with
    /// `E1003` before, and the parameter gets the type that the same lambda bound by `let` has.
    /// It also needs the annotation to match `parameter` itself (`Inference::unifies`, which
    /// solves nothing), and every class constraint on an open variable inside `inner` to hold
    /// with the solution that this match gives it (`[?]` of `[[1, 2], [3]]` cannot take `string`
    /// from `ref [string]`): a mistyped annotation (`ref [string]`, or `ref mut string` where the
    /// convention reads) keeps reading the value, so the pattern reports the error that it
    /// reported before, with the `ref` that the annotation has (`expected ref [string], found
    /// string`). The annotation is resolved without the side effects of `Checker::annotation`,
    /// which checks it again with the pattern; one that does not resolve counts as no reference.
    ///
    /// The one inference variable that it accepts as `inner` is the open type of a number
    /// literal (`[1, 2, 3] |> Array.map (\(x: ref i64) -> …)`, review 3): its `Integer`,
    /// `SignedInteger` or `Float` constraint holds for no reference and a program cannot add an
    /// instance of these classes, so reading the value failed there too, at the literal
    /// (`expected an integer, found ref i64`). It binds the reference only when the referent
    /// of the annotation is a number type that meets every constraint on the variable
    /// (`annotated_literal_takes`), so a mistyped referent (`ref string`, `ref u8` for `-1`) keeps that
    /// error.
    pub(super) fn binds_annotated_reference(
        &mut self,
        parameter: &Type,
        annotation: Option<&TypeExpr>,
    ) -> bool {
        let (Some(annotation), Type::Reference(inner, _)) = (annotation, parameter) else {
            return false;
        };
        let inner = self.inference.resolve(inner);
        let literal = match inner {
            Type::Infer(id) if self.inference.is_numeric_literal(&inner) => Some(id),
            Type::Infer(_) | Type::Reference(..) | Type::Application(..) | Type::Partial(..) => {
                return false;
            }
            _ if inner.contains_error() => return false,
            _ => None,
        };
        let Ok(annotated @ Type::Reference(..)) =
            resolve_type_with_kinds(annotation, self.module, self.names, &self.kinds)
        else {
            return false;
        };
        if let (Some(root), Type::Reference(referent, _)) = (literal, &annotated)
            && !self.annotated_literal_takes(root, referent)
        {
            return false;
        }
        // The trial solves the open variables that `inner` holds (`[?]` of `[[1, 2], [3]]` takes
        // `string` from `ref [string]`, review 4). Reading the value failed at the annotation
        // whatever they were, so the reference is bound only when every constraint on them holds
        // with the trial's solutions: one that would fail elsewhere (the literal's `Integer`)
        // keeps the parameter reading the value and the error where it was.
        let open = self.inference.open_variables(&inner);
        if open.is_empty() {
            return self
                .inference
                .unifies(parameter, &annotated, &self.types, |_| true);
        }
        let mentions_open = |ty: &Type| open.iter().any(|id| self.inference.mentions(ty, *id));
        if self
            .members
            .iter()
            .any(|member| mentions_open(&member.receiver))
        {
            return false;
        }
        let constraints: Vec<_> = self
            .constraints
            .iter()
            .filter(|constraint| mentions_open(&constraint.ty))
            .collect();
        let (classes, types) = (&self.classes, &self.types);
        self.inference
            .unifies(parameter, &annotated, types, |inference| {
                constraints.iter().all(|constraint| {
                    let ty = inference.resolve(&constraint.ty);
                    !inference.is_open(&ty) && classes.holds_class(constraint.class, &ty, types)
                })
            })
    }

    /// Whether the open type of a number literal (the variable `root`) can become `referent`
    /// without a new error from the constraints on it: `referent` is an integer or
    /// floating-point type; every class constraint that mentions `root` holds once `referent`
    /// takes its place, and mentions no other open variable (`Capture<[?]>` of an array that a
    /// function captures holds, `Show<?>` of a class without an instance for `i64` does not);
    /// one of them constrains `root` itself (the literal's own); and no member constraint
    /// mentions `root`. The program read the value before and failed at the literal, so a
    /// constraint that would fail now keeps it reading the value and failing as before.
    fn annotated_literal_takes(&self, root: usize, referent: &Type) -> bool {
        if !(referent.is_integer() || referent.is_float()) {
            return false;
        }
        let mut constrained = false;
        for constraint in &self.constraints {
            if !self.inference.mentions(&constraint.ty, root) {
                continue;
            }
            let ty = polymorph::map_type(&self.inference.resolve(&constraint.ty), &mut |part| {
                if *part == Type::Infer(root) {
                    referent.clone()
                } else {
                    part.clone()
                }
            });
            if self.inference.is_open(&ty)
                || !self.classes.holds_class(constraint.class, &ty, &self.types)
            {
                return false;
            }
            constrained |= ty == *referent;
        }
        constrained
            && !self
                .members
                .iter()
                .any(|member| self.inference.mentions(&member.receiver, root))
    }

    pub(super) fn checked_lambda(
        &mut self,
        parameters: Vec<Local>,
        body: TypedExpr,
        outer: &BTreeMap<usize, Local>,
        expected: Option<&Type>,
        span: Span,
        kind: LambdaKind,
    ) -> Result<TypedExpr, Diagnostic> {
        self.group_lambda(parameters, body, outer, expected, span, kind, &[], false)
    }

    /// The lambda of the function `parameters -> body`, with the captures it takes from `outer`;
    /// `recursive` is the `let rec` group that it is a member of, if any (B09).
    #[allow(clippy::too_many_arguments)]
    fn group_lambda(
        &mut self,
        parameters: Vec<Local>,
        mut body: TypedExpr,
        outer: &BTreeMap<usize, Local>,
        expected: Option<&Type>,
        span: Span,
        kind: LambdaKind,
        recursive: &[Local],
        scoped: bool,
    ) -> Result<TypedExpr, Diagnostic> {
        let task = kind == LambdaKind::Once;
        let pure = !task && expected.is_some_and(|ty| ty.function_purity() == Some(true));
        let scoped = scoped && !pure && recursive.is_empty();
        let mut mut_borrowed: BTreeMap<usize, Type> = BTreeMap::new();
        if scoped {
            let mut candidates = BTreeMap::new();
            for (&id, local) in outer {
                if local.mutable {
                    let resolved = self.inference.resolve(&local.ty);
                    if !matches!(resolved, Type::Reference(_, true)) {
                        candidates.insert(id, resolved);
                    }
                }
            }
            if !candidates.is_empty() {
                mut_borrowed = mutated_outer_locals(&body, &candidates);
                if !mut_borrowed.is_empty() {
                    let nested_spans = nested_lambda_spans(&body);
                    if !nested_spans.is_empty() {
                        self.exclusive_capture_borrows.retain(|(k, lid)| {
                            !(mut_borrowed.contains_key(lid) && nested_spans.contains(k))
                        });
                    }
                    rewrite_mut_borrowed_locals(&mut body, &mut_borrowed);
                }
            }
        }
        let mut used = Vec::new();
        free_locals(&body, &mut used);
        let mut captures = Vec::new();
        let mut has_exclusive_capture = false;
        let span_key = (span.source, span.start, span.end);
        for id in used.iter().enumerate().flat_map(|(word, &bits)| {
            (0..64).filter_map(move |bit| (bits & (1u64 << bit) != 0).then_some(word * 64 + bit))
        }) {
            if let Some(local) = outer.get(&id) {
                let mut capture = local.clone();
                if let Some(orig_ty) = mut_borrowed.get(&id) {
                    capture.ty = Type::Reference(Box::new(orig_ty.clone()), true);
                    self.exclusive_capture_borrows.push((span_key, id));
                } else {
                    capture.ty = self.inference.resolve(&capture.ty);
                }
                capture.mutable = false;
                if scoped && matches!(capture.ty, Type::Reference(_, true)) {
                    has_exclusive_capture = true;
                    captures.push(capture);
                    continue;
                }
                let class = if kind == LambdaKind::Function {
                    "Capture"
                } else {
                    "Send"
                };
                self.require(class, capture.ty.clone(), span)
                    .map_err(|error| {
                        if kind != LambdaKind::Owned
                            || error.code != "E1013"
                            || capture.ty.holds_rc(&self.types)
                            || capture.ty.holds_unsync_arc(&self.types)
                        {
                            return error;
                        }
                        Diagnostic::of(DiagnosticKind::OwnedFunctionCapturesReference,
                            format!(
                                "an owned function captures only owned values; {} contains a reference",
                                capture.ty.display(&self.types)
                            ),
                            span,
                        )
                    })?;
                captures.push(capture);
            }
        }
        if has_exclusive_capture {
            self.scoped_exclusive_lambdas.push(span_key);
        }
        let ty = if task {
            self.require("Send", body.ty.clone(), body.span)?;
            Type::Once(Box::new(body.ty.clone()))
        } else {
            self.pure_values |= pure;
            Type::function_with_conventions(
                parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone())
                    .collect(),
                body.ty.clone(),
                Vec::new(),
                pure,
            )
        };
        validate_size(&ty, &self.types, span)?;
        if let Some(expected) = expected {
            self.same(&ty, expected, span)?;
        }
        Ok(TypedExpr {
            ty: self.inference.resolve(&ty),
            kind: TypedExprKind::Lambda(Box::new(TypedLambda {
                parameters,
                captures,
                body: Box::new(body),
                owned: kind == LambdaKind::Owned,
                recursive: recursive.to_vec(),
            })),
            span,
        })
    }
}

/// The type annotations of the parameters that a lambda destructures, by the parameter's
/// generated name (A32). `explicit_lambda` names a parameter that is not a plain name `$lambda…`
/// and wraps the body in one `MatchOrigin::LambdaDestructuring` match on it with a single arm,
/// the first parameter outermost; a guard adds the innermost match, on `()`. A `def` whose body
/// is such a lambda takes its parameters and keeps the chain as its body. The walk stops at the
/// first expression that is not one of these matches.
pub(super) fn parameter_annotations(body: &Expr) -> BTreeMap<&str, &TypeExpr> {
    let mut annotations = BTreeMap::new();
    let mut current = body;
    while let ExprKind::Match {
        value,
        arms,
        origin: MatchOrigin::LambdaDestructuring,
    } = &current.kind
    {
        let (ExprKind::Name(name), [arm]) = (&value.kind, arms.as_slice()) else {
            break;
        };
        if arm.guard.is_some() {
            break;
        }
        if let PatternKind::Annotated(_, annotation) = &arm.pattern.kind {
            annotations.insert(name.text.as_str(), annotation);
        }
        current = &arm.body;
    }
    annotations
}

fn note_local(used: &mut Vec<u64>, id: usize) {
    let word = id / 64;
    if word >= used.len() {
        used.resize(word + 1, 0);
    }
    used[word] |= 1 << (id % 64);
}

fn free_locals(expression: &TypedExpr, used: &mut Vec<u64>) {
    use TypedExprKind::*;
    match &expression.kind {
        Local(id) => {
            note_local(used, *id);
        }
        Lambda(lam) => {
            for local in &lam.captures {
                note_local(used, local.id);
            }
        }
        _ => {
            expression
                .try_for_each_child(&mut |child| {
                    free_locals(child, used);
                    Ok(())
                })
                .expect("collecting free locals cannot fail");
        }
    }
}

/// Generated functions that stand for builtins and case constructors used as
/// values, one per concrete instance.
#[derive(Default)]
struct Generated {
    builtins: BTreeMap<(BuiltinInstance, Type), usize>,
    cases: BTreeMap<(usize, usize, Box<[Type]>), usize>,
    /// The `let rec` functions of the function being lowered (B09).
    recursive: letrec::State,
    exclusive_capture_borrows: BTreeSet<(CompoundSpanKey, usize)>,
    /// Parameter `id -> ty` map of the function or lifted lambda currently being lowered, so
    /// nested lambdas / `let rec` groups reading a `let mut` promoted to `ref mut T` dereference it.
    frame_locals: BTreeMap<usize, Type>,
}

/// The place that `expression` writes, or lends exclusively to code that may write it.
pub(crate) fn exclusive_place(expression: &TypedExpr) -> Option<&TypedExpr> {
    match &expression.kind {
        TypedExprKind::Assign(place, _) | TypedExprKind::Borrow(place, true) => Some(place),
        TypedExprKind::BorrowOperand(place)
            if matches!(expression.ty, Type::Reference(_, true)) =>
        {
            Some(place)
        }
        TypedExprKind::Slice { value: place, .. } if expression.ty.is_view() => Some(place),
        _ => None,
    }
}

fn mutated_outer_locals(
    body: &TypedExpr,
    candidates: &BTreeMap<usize, Type>,
) -> BTreeMap<usize, Type> {
    fn direct_root(mut place: &TypedExpr) -> Option<usize> {
        loop {
            match &place.kind {
                TypedExprKind::Local(id) => return Some(*id),
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::ListTail(inner, _)
                | TypedExprKind::UnionPayload { value: inner, .. } => place = inner,
                TypedExprKind::Dereference(inner) => match &inner.kind {
                    TypedExprKind::Borrow(target, true) => place = target,
                    _ => return None,
                },
                _ => return None,
            }
        }
    }
    let mut found = BTreeMap::new();
    let mut pending = vec![body];
    while let Some(expr) = pending.pop() {
        if let Some(place) = exclusive_place(expr) {
            if let Some(id) = direct_root(place)
                && let Some(ty) = candidates.get(&id)
            {
                found.insert(id, ty.clone());
            }
        } else if let TypedExprKind::Lambda(lam) = &expr.kind {
            for cap in &lam.captures {
                if matches!(cap.ty, Type::Reference(_, true))
                    && let Some(ty) = candidates.get(&cap.id)
                {
                    found.insert(cap.id, ty.clone());
                }
            }
            continue;
        }
        pending.extend(expr.children());
    }
    found
}

fn nested_lambda_spans(body: &TypedExpr) -> BTreeSet<CompoundSpanKey> {
    let mut spans = BTreeSet::new();
    let mut pending = vec![body];
    while let Some(expr) = pending.pop() {
        if matches!(expr.kind, TypedExprKind::Lambda { .. }) {
            spans.insert((expr.span.source, expr.span.start, expr.span.end));
        }
        pending.extend(expr.children());
    }
    spans
}

fn rewrite_mut_borrowed_locals(body: &mut TypedExpr, borrowed: &BTreeMap<usize, Type>) {
    let mut pending = vec![body];
    while let Some(expr) = pending.pop() {
        if matches!(expr.kind, TypedExprKind::Lambda { .. }) {
            continue;
        }
        if let TypedExprKind::Local(id) = expr.kind
            && let Some(orig_ty) = borrowed.get(&id)
        {
            let span = expr.span;
            expr.kind = TypedExprKind::Dereference(Box::new(TypedExpr {
                kind: TypedExprKind::Local(id),
                ty: Type::Reference(Box::new(orig_ty.clone()), true),
                span,
            }));
            continue;
        }
        let _ = expr.try_for_each_child_mut(&mut |child| {
            pending.push(child);
            Ok(())
        });
    }
}

fn capture_argument(
    local: &Local,
    lambda_span: Span,
    exclusive_borrows: &BTreeSet<(CompoundSpanKey, usize)>,
    frame_locals: &BTreeMap<usize, Type>,
) -> TypedExpr {
    if let Type::Reference(inner, true) = &local.ty {
        if let Type::ArrayView(element) = inner.as_ref() {
            let deref_place = TypedExpr {
                kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: local.ty.clone(),
                    span: lambda_span,
                })),
                ty: Type::Array(element.clone()),
                span: lambda_span,
            };
            return TypedExpr {
                ty: local.ty.clone(),
                kind: TypedExprKind::Slice {
                    value: Box::new(deref_place),
                    start: None,
                    end: None,
                },
                span: lambda_span,
            };
        }
        let span_key = (lambda_span.source, lambda_span.start, lambda_span.end);
        let place = if exclusive_borrows.contains(&(span_key, local.id)) {
            TypedExpr {
                kind: TypedExprKind::Local(local.id),
                ty: (**inner).clone(),
                span: lambda_span,
            }
        } else {
            TypedExpr {
                kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: local.ty.clone(),
                    span: lambda_span,
                })),
                ty: (**inner).clone(),
                span: lambda_span,
            }
        };
        return TypedExpr {
            ty: local.ty.clone(),
            kind: TypedExprKind::Borrow(Box::new(place), true),
            span: lambda_span,
        };
    }
    if let Some(frame_ty @ Type::Reference(inner, true)) = frame_locals.get(&local.id)
        && inner.as_ref() == &local.ty
    {
        return TypedExpr {
            ty: local.ty.clone(),
            kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                kind: TypedExprKind::Local(local.id),
                ty: frame_ty.clone(),
                span: lambda_span,
            })),
            span: lambda_span,
        };
    }
    local_value(local)
}

pub(super) struct SavedClosures {
    pub(super) builtins: BTreeMap<(BuiltinInstance, Type), usize>,
    pub(super) cases: BTreeMap<(usize, usize, Box<[Type]>), usize>,
    /// Per specialized function `0..original_count`, the global IDs of `$lambda` / `$once`
    /// functions lifted from it, in traversal order.
    pub(super) lambda_ids: Vec<Vec<usize>>,
    pub(super) has_export_bridges: bool,
}

pub(super) fn lower_saving(
    mut module: CheckedModule,
    save: Option<&mut Option<SavedClosures>>,
) -> Result<CheckedModule, Diagnostic> {
    let mut generated = Generated {
        exclusive_capture_borrows: module.compound_assigns.exclusive_capture_borrows.clone(),
        ..Generated::default()
    };
    let original_count = module.functions.len();
    let mut lambda_ids = if save.is_some() {
        Vec::with_capacity(original_count)
    } else {
        Vec::new()
    };
    for id in 0..original_count {
        let before = module.functions.len();
        let span = module.functions[id].body.span;
        let mut body = std::mem::replace(&mut module.functions[id].body, TypedExpr::error(span));
        let origin = module.functions[id].origin.generated(id);
        let types = TypeContext {
            records: &module.records,
            unions: &module.unions,
        };
        generated.frame_locals = module.functions[id]
            .parameters
            .iter()
            .map(|p| (p.id, p.ty.clone()))
            .collect();
        generated.recursive.start(&body);
        lower_expression(
            &mut body,
            &mut module.functions,
            &types,
            &mut generated,
            origin,
        )?;
        module.functions[id].body = body;
        if save.is_some() {
            let lifted: Vec<usize> = (before..module.functions.len())
                .filter(|&fid| matches!(module.functions[fid].module.as_str(), "$lambda" | "$once"))
                .collect();
            lambda_ids.push(lifted);
        }
    }
    let mut bridges = Vec::new();
    for (id, function) in module.functions.iter_mut().enumerate() {
        if function.exported && matches!(function.signature.result, Type::Function(..)) {
            let Type::Function(types, result) = function.signature.as_type() else {
                unreachable!()
            };
            let parameters: Vec<_> = types
                .iter()
                .enumerate()
                .map(|(id, ty)| Local {
                    id,
                    ty: ty.clone(),
                    name: format!("arg{id}"),
                    mutable: false,
                    span: function.span,
                    provenance: Provenance::Generated,
                })
                .collect();
            let callee = TypedExpr {
                kind: TypedExprKind::Function(FunctionRef::User(id)),
                ty: function.signature.as_type(),
                span: function.span,
            };
            let arguments = parameters.iter().map(local_value).collect();
            bridges.push(CheckedFunction {
                read_by_default: Vec::new(),
                module: "$export".into(),
                region_sources: None,
                callback_contracts: Vec::new(),
                region_slots: None,
                origin: function.origin.generated(id),
                name: function.name.clone(),
                visibility: Visibility::Public,
                exported: true,
                parameters,
                signature: Signature {
                    parameters: types.types.clone(),
                    result: (*result).clone(),
                },
                body: TypedExpr {
                    kind: TypedExprKind::Call(Box::new(callee), arguments),
                    ty: (*result).clone(),
                    span: function.span,
                },
                span: function.span,
                type_parameters: Vec::new(),
                constraints: Vec::new(),
                declared_captures: Vec::new(),
                members: Vec::new(),
                capture_count: 0,
                is_once: false,
                owned_captures: false,
                contracts: Default::default(),
            });
            function.exported = false;
        }
    }
    let has_export_bridges = !bridges.is_empty();
    module.functions.extend(bridges);
    if let Some(slot) = save {
        *slot = Some(SavedClosures {
            builtins: generated.builtins,
            cases: generated.cases,
            lambda_ids,
            has_export_bridges,
        });
    }
    Ok(module)
}

/// Incrementally re-lowers one specialized function `spec_id` against `saved`, reusing existing
/// `$builtin` / `$case` wrapper IDs and assigning its lifted `$lambda` / `$once` functions the
/// exact IDs `saved.lambda_ids[spec_id]`. Returns `None` if `let rec`, an export bridge, a new
/// wrapper, or a changed lambda count would alter global numbering.
pub(super) fn relower_function_in_place(
    saved: &SavedClosures,
    spec_id: usize,
    function: &mut CheckedFunction,
    types: &TypeContext<'_>,
    exclusive_borrows: &BTreeSet<(CompoundSpanKey, usize)>,
) -> Option<Vec<(usize, CheckedFunction)>> {
    if saved.has_export_bridges
        || (function.exported && matches!(function.signature.result, Type::Function(..)))
    {
        return None;
    }
    let expected_ids = saved.lambda_ids.get(spec_id)?;
    let mut cursor = 0usize;
    let mut lifted = Vec::with_capacity(expected_ids.len());
    let origin = function.origin.generated(spec_id);
    #[allow(clippy::too_many_arguments)]
    fn walk_relower(
        expression: &mut TypedExpr,
        saved: &SavedClosures,
        expected_ids: &[usize],
        cursor: &mut usize,
        lifted: &mut Vec<(usize, CheckedFunction)>,
        types: &TypeContext<'_>,
        origin: FunctionOrigin,
        exclusive_borrows: &BTreeSet<(CompoundSpanKey, usize)>,
        frame_locals: &BTreeMap<usize, Type>,
    ) -> Option<()> {
        use TypedExprKind::*;
        if letrec::involves(expression) {
            return None;
        }
        if let Some(initializer) = inline_fixed_array_init(expression) {
            return walk_relower(
                initializer,
                saved,
                expected_ids,
                cursor,
                lifted,
                types,
                origin,
                exclusive_borrows,
                frame_locals,
            );
        }
        match &mut expression.kind {
            Lambda(lam) => {
                let TypedLambda {
                    parameters,
                    captures,
                    body,
                    owned,
                    ..
                } = lam.as_mut();
                let inner_frame: BTreeMap<usize, Type> = captures
                    .iter()
                    .chain(parameters.iter())
                    .map(|l| (l.id, l.ty.clone()))
                    .collect();
                walk_relower(
                    body,
                    saved,
                    expected_ids,
                    cursor,
                    lifted,
                    types,
                    origin,
                    exclusive_borrows,
                    &inner_frame,
                )?;
                if *owned {
                    for capture in captures.iter() {
                        if !capture.ty.is_copy(types)
                            && body.consuming_use(capture.id, types).is_some()
                        {
                            return None;
                        }
                    }
                }
                let &id = expected_ids.get(*cursor)?;
                *cursor += 1;
                let mut all_parameters = captures.clone();
                all_parameters.extend(parameters.iter().cloned());
                lifted.push((
                    id,
                    CheckedFunction {
                        read_by_default: Vec::new(),
                        region_sources: None,
                        callback_contracts: Vec::new(),
                        region_slots: None,
                        module: if matches!(expression.ty, Type::Once(_)) {
                            "$once"
                        } else {
                            "$lambda"
                        }
                        .into(),
                        origin,
                        name: id.to_string(),
                        visibility: Visibility::Public,
                        exported: false,
                        signature: Signature {
                            parameters: all_parameters.iter().map(|l| l.ty.clone()).collect(),
                            result: body.ty.clone(),
                        },
                        parameters: all_parameters,
                        body: (**body).clone(),
                        span: expression.span,
                        type_parameters: Vec::new(),
                        constraints: Vec::new(),
                        declared_captures: Vec::new(),
                        members: Vec::new(),
                        capture_count: captures.len(),
                        is_once: matches!(expression.ty, Type::Once(_)),
                        owned_captures: *owned,
                        contracts: Default::default(),
                    },
                ));
                let span = expression.span;
                expression.kind = Closure(
                    id,
                    captures
                        .iter()
                        .map(|c| capture_argument(c, span, exclusive_borrows, frame_locals))
                        .collect(),
                );
            }
            Function(FunctionRef::Builtin(instance)) => {
                let &id = saved
                    .builtins
                    .get(&(instance.clone(), expression.ty.clone()))?;
                expression.kind = Function(FunctionRef::User(id));
            }
            CaseConstructor {
                union_id,
                case_id,
                args,
            } => {
                let &id = saved.cases.get(&(*union_id, *case_id, args.clone()))?;
                expression.kind = Function(FunctionRef::User(id));
            }
            Call(callee, arguments)
                if matches!(
                    &callee.kind,
                    Function(FunctionRef::Builtin(instance))
                        if matches!(
                            instance.builtin,
                            Builtin::ObjcSel | Builtin::ObjcLiteral | Builtin::ObjcCallBlock
                        ) || instance.builtin.is_com()
                ) =>
            {
                for argument in arguments {
                    walk_relower(
                        argument,
                        saved,
                        expected_ids,
                        cursor,
                        lifted,
                        types,
                        origin,
                        exclusive_borrows,
                        frame_locals,
                    )?;
                }
            }
            Call(callee, arguments)
                if matches!(
                    &callee.kind,
                    Function(FunctionRef::Builtin(instance))
                        if matches!(instance.builtin, Builtin::FnPtrOf | Builtin::ObjcBlock)
                ) =>
            {
                for argument in arguments {
                    let mut inner: &TypedExpr = argument;
                    while let Cast(sub) = &inner.kind {
                        inner = sub;
                    }
                    if !matches!(inner.kind, Function(FunctionRef::User(_))) {
                        walk_relower(
                            argument,
                            saved,
                            expected_ids,
                            cursor,
                            lifted,
                            types,
                            origin,
                            exclusive_borrows,
                            frame_locals,
                        )?;
                    }
                }
            }
            _ => {
                let mut ok = true;
                let _ = expression.try_for_each_child_mut(&mut |child| {
                    if ok
                        && walk_relower(
                            child,
                            saved,
                            expected_ids,
                            cursor,
                            lifted,
                            types,
                            origin,
                            exclusive_borrows,
                            frame_locals,
                        )
                        .is_none()
                    {
                        ok = false;
                    }
                    Ok(())
                });
                if !ok {
                    return None;
                }
            }
        }
        Some(())
    }
    let root_frame: BTreeMap<usize, Type> = function
        .parameters
        .iter()
        .map(|p| (p.id, p.ty.clone()))
        .collect();
    walk_relower(
        &mut function.body,
        saved,
        expected_ids,
        &mut cursor,
        &mut lifted,
        types,
        origin,
        exclusive_borrows,
        &root_frame,
    )?;
    (cursor == expected_ids.len()).then_some(lifted)
}

fn local_value(local: &Local) -> TypedExpr {
    TypedExpr {
        kind: TypedExprKind::Local(local.id),
        ty: local.ty.clone(),
        span: local.span,
    }
}

fn peel_callable_cast(mut expression: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Cast(inner) = &expression.kind
        && inner.ty.function_purity().is_some()
    {
        expression = inner;
    }
    expression
}

fn is_inline_fixed_array_init(result_ty: &Type, callee: &TypedExpr) -> bool {
    result_ty.fixed_length().is_some()
        && matches!(
            peel_callable_cast(callee).kind,
            TypedExprKind::Function(FunctionRef::Builtin(ref instance))
                if instance.builtin == Builtin::FixedArrayInit
        )
}

/// Normalizes a direct `FixedArray.init f` call or pipe `f |> FixedArray.init` whose result length
/// is statically known into `Call(callee, [f])` with callable casts peeled off `callee`, returning
/// the initializer expression so `callee` stays a builtin instead of lifting to a shared wrapper
/// (A45, PB46).
fn inline_fixed_array_init(expression: &mut TypedExpr) -> Option<&mut TypedExpr> {
    let ty = &expression.ty;
    let is_pipe = match &expression.kind {
        TypedExprKind::Call(callee, arguments)
            if arguments.len() == 1 && is_inline_fixed_array_init(ty, callee) =>
        {
            false
        }
        TypedExprKind::Binary(BinaryOp::Pipe, _, callee)
            if is_inline_fixed_array_init(ty, callee) =>
        {
            true
        }
        _ => return None,
    };
    if is_pipe {
        let TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) =
            std::mem::replace(&mut expression.kind, TypedExprKind::Unit)
        else {
            unreachable!()
        };
        expression.kind = TypedExprKind::Call(callee, vec![*argument]);
    }
    let TypedExprKind::Call(callee, arguments) = &mut expression.kind else {
        unreachable!()
    };
    let inner = peel_callable_cast(callee).clone();
    callee.kind = inner.kind;
    Some(&mut arguments[0])
}

/// Lowers lambdas, builtin values, and case constructor values in
/// `expression` to generated functions, which inherit `origin`.
fn lower_expression(
    expression: &mut TypedExpr,
    functions: &mut Vec<CheckedFunction>,
    types: &TypeContext<'_>,
    generated: &mut Generated,
    origin: FunctionOrigin,
) -> Result<(), Diagnostic> {
    use TypedExprKind::*;
    // A block that binds a `let rec` group lifts it as a group (B09). This is checked before the
    // match, and returned as it is, which keeps this frame, on the stack for every level of an
    // expression, as small as it was.
    if letrec::involves(expression) {
        return letrec::lower(expression, functions, types, generated, origin);
    }
    if let Some(initializer) = inline_fixed_array_init(expression) {
        return lower_expression(initializer, functions, types, generated, origin);
    }
    match &mut expression.kind {
        Lambda(lam) => {
            let TypedLambda {
                parameters,
                captures,
                body,
                owned,
                ..
            } = lam.as_mut();
            let inner_frame: BTreeMap<usize, Type> = captures
                .iter()
                .chain(parameters.iter())
                .map(|l| (l.id, l.ty.clone()))
                .collect();
            let outer_frame = std::mem::replace(&mut generated.frame_locals, inner_frame);
            let lowered = letrec::lower_body(body, functions, types, generated, origin);
            generated.frame_locals = outer_frame;
            lowered?;
            if *owned {
                // The environment outlives each call, so the body must not move captures.
                for capture in captures.iter() {
                    if capture.ty.is_copy(types) {
                        continue;
                    }
                    if let Some(span) = body.consuming_use(capture.id, types) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MoveOutOfOwnedFunction,
                            format!(
                                "cannot move '{}' out of an owned function; borrow it with 'ref' instead",
                                capture.name
                            ),
                            span,
                        ));
                    }
                }
            }
            let id = functions.len();
            let mut all_parameters = captures.clone();
            all_parameters.extend(parameters.iter().cloned());
            functions.push(CheckedFunction {
                read_by_default: Vec::new(),
                region_sources: None,
                callback_contracts: Vec::new(),
                region_slots: None,
                module: if matches!(expression.ty, Type::Once(_)) {
                    "$once"
                } else {
                    "$lambda"
                }
                .into(),
                origin,
                name: id.to_string(),
                visibility: Visibility::Public,
                exported: false,
                signature: Signature {
                    parameters: all_parameters
                        .iter()
                        .map(|local| local.ty.clone())
                        .collect(),
                    result: body.ty.clone(),
                },
                parameters: all_parameters,
                body: (**body).clone(),
                span: expression.span,
                type_parameters: Vec::new(),
                constraints: Vec::new(),
                declared_captures: Vec::new(),
                members: Vec::new(),
                capture_count: captures.len(),
                is_once: matches!(expression.ty, Type::Once(_)),
                owned_captures: *owned,
                contracts: Default::default(),
            });
            let span = expression.span;
            expression.kind = Closure(
                id,
                captures
                    .iter()
                    .map(|c| {
                        capture_argument(
                            c,
                            span,
                            &generated.exclusive_capture_borrows,
                            &generated.frame_locals,
                        )
                    })
                    .collect(),
            );
        }
        Function(FunctionRef::Builtin(instance)) => {
            let key = (instance.clone(), expression.ty.clone());
            let id = if let Some(id) = generated.builtins.get(&key) {
                *id
            } else {
                // One wrapper per instance takes every scheme parameter;
                // closure wrappers provide partial application.
                let builtin = instance.builtin;
                let scheme = builtin.scheme();
                let arity = scheme.parameters.len();
                let Type::Function(parameter_types, _) = &expression.ty else {
                    unreachable!()
                };
                let signature = Signature {
                    parameters: parameter_types[..arity].to_vec(),
                    result: expression.ty.after_arguments(arity),
                };
                let parameters: Vec<_> = signature
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(id, ty)| super::Local {
                        id,
                        ty: ty.clone(),
                        name: if arity == 1 {
                            "value".into()
                        } else {
                            format!("value{id}")
                        },
                        mutable: false,
                        span: expression.span,
                        provenance: Provenance::Generated,
                    })
                    .collect();
                let callee = TypedExpr {
                    kind: Function(FunctionRef::Builtin(instance.clone())),
                    ty: signature.as_type(),
                    span: expression.span,
                };
                let kind = Call(
                    Box::new(callee),
                    parameters.iter().map(local_value).collect(),
                );
                let body = TypedExpr {
                    kind,
                    ty: signature.result.clone(),
                    span: expression.span,
                };
                let id = functions.len();
                let region_slots = if builtin == Builtin::VecPushMut
                    && signature.parameters[0].carries_loans(types)
                {
                    let count = match &signature.parameters[0] {
                        Type::Record(id, _) => types.records[*id].region_count.max(1),
                        Type::Union(id, _) => types.unions[*id].region_count.max(1),
                        _ => 1,
                    };
                    Some(RegionSlots {
                        parameters: vec![vec![Some(0); count], vec![Some(1), Some(0)]],
                        targets: vec![false, true],
                        result_target: false,
                        writes: true,
                    })
                } else {
                    None
                };
                functions.push(CheckedFunction {
                    read_by_default: Vec::new(),
                    module: "$builtin".into(),
                    region_sources: None,
                    callback_contracts: Vec::new(),
                    region_slots,
                    origin,
                    // Instances of a polymorphic builtin get distinct symbols.
                    name: if scheme.variables.is_empty() {
                        builtin.name().into()
                    } else {
                        format!("{}.{id}", builtin.name())
                    },
                    visibility: Visibility::Public,
                    exported: false,
                    parameters,
                    signature,
                    body,
                    span: expression.span,
                    type_parameters: Vec::new(),
                    constraints: Vec::new(),
                    declared_captures: Vec::new(),
                    members: Vec::new(),
                    capture_count: 0,
                    is_once: false,
                    owned_captures: false,
                    contracts: Default::default(),
                });
                generated.builtins.insert(key, id);
                id
            };
            expression.kind = Function(FunctionRef::User(id));
        }
        CaseConstructor {
            union_id,
            case_id,
            args,
        } => {
            let (union_id, case_id) = (*union_id, *case_id);
            let key = (union_id, case_id, args.clone());
            let id = if let Some(id) = generated.cases.get(&key) {
                *id
            } else {
                let Type::Function(parameters, result) = &expression.ty else {
                    unreachable!("a case constructor is a function value")
                };
                let parameter = super::Local {
                    id: 0,
                    ty: parameters[0].clone(),
                    name: "payload".into(),
                    mutable: false,
                    span: expression.span,
                    provenance: Provenance::Generated,
                };
                let id = functions.len();
                let union = &types.unions[union_id];
                // Instances of a generic union get distinct symbols.
                let instance = if args.is_empty() {
                    std::string::String::new()
                } else {
                    format!(".$mono.{id}")
                };
                functions.push(CheckedFunction {
                    read_by_default: Vec::new(),
                    module: "$case".into(),
                    region_sources: None,
                    callback_contracts: Vec::new(),
                    region_slots: None,
                    origin,
                    name: format!("{}.{}{instance}", union.name, union.cases[case_id].0),
                    visibility: Visibility::Public,
                    exported: false,
                    signature: Signature {
                        parameters: vec![parameter.ty.clone()],
                        result: (**result).clone(),
                    },
                    body: TypedExpr {
                        kind: Construct {
                            union_id,
                            case_id,
                            payload: Some(Box::new(local_value(&parameter))),
                        },
                        ty: (**result).clone(),
                        span: expression.span,
                    },
                    parameters: vec![parameter],
                    span: expression.span,
                    type_parameters: Vec::new(),
                    constraints: Vec::new(),
                    declared_captures: Vec::new(),
                    members: Vec::new(),
                    capture_count: 0,
                    is_once: false,
                    owned_captures: false,
                    contracts: Default::default(),
                });
                generated.cases.insert(key, id);
                id
            };
            expression.kind = Function(FunctionRef::User(id));
        }
        // M01, M02, W25: `ObjC.sel`, `ObjC.literal` and COM built-ins lower inline at their call
        // sites (reading compile-time strings/IIDs), so the call keeps its callee instead of going
        // through a shared wrapper.
        Call(callee, arguments)
            if matches!(
                &callee.kind,
                Function(FunctionRef::Builtin(instance))
                    if matches!(
                        instance.builtin,
                        Builtin::ObjcSel | Builtin::ObjcLiteral | Builtin::ObjcCallBlock
                    ) || instance.builtin.is_com()
            ) =>
        {
            for argument in arguments {
                lower_expression(argument, functions, types, generated, origin)?;
            }
        }
        Call(callee, arguments)
            if matches!(
                &callee.kind,
                Function(FunctionRef::Builtin(instance))
                    if matches!(instance.builtin, Builtin::FnPtrOf | Builtin::ObjcBlock)
            ) =>
        {
            for argument in arguments {
                let mut inner: &TypedExpr = argument;
                while let Cast(sub) = &inner.kind {
                    inner = sub;
                }
                if !matches!(inner.kind, Function(FunctionRef::User(_))) {
                    lower_expression(argument, functions, types, generated, origin)?;
                }
            }
        }
        _ => {
            expression.try_for_each_child_mut(&mut |child| {
                lower_expression(child, functions, types, generated, origin)
            })?;
        }
    }
    Ok(())
}
