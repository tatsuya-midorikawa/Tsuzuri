use super::*;

struct CallTail<'a> {
    expression: &'a Expr,
    callee: TypedExpr,
    parameters: Vec<Type>,
    result: Type,
    arguments: &'a [Expr],
    piped: Option<Type>,
    expected: Option<&'a Type>,
    argument: bool,
    soft: Option<usize>,
    parallel: bool,
    synthetic_callee: bool,
    constraints_from: (usize, usize),
}

impl CallTail<'_> {
    fn clone_for_trial(&self) -> CallTail<'_> {
        CallTail {
            expression: self.expression,
            callee: self.callee.clone(),
            parameters: self.parameters.clone(),
            result: self.result.clone(),
            arguments: self.arguments,
            piped: self.piped.clone(),
            expected: self.expected,
            argument: self.argument,
            soft: self.soft,
            parallel: self.parallel,
            synthetic_callee: self.synthetic_callee,
            constraints_from: self.constraints_from,
        }
    }
}

struct CheckedIndexMutTarget {
    span: Span,
    raw_target: TypedExpr,
    key: TypedExpr,
    resolved: polymorph::ResolvedIndex,
    /// A56: the target is written `key@[container]`, so the key is evaluated before the container.
    key_first: bool,
}

enum CheckedAssignTarget {
    Place(Box<TypedExpr>),
    IndexMut(Box<CheckedIndexMutTarget>),
}

enum TupleAssignItem {
    Tuple(Vec<TupleAssignItem>),
    Wildcard,
    Target(Box<CheckedAssignTarget>, Span),
}

#[derive(Clone, PartialEq, Eq)]
enum StaticAssignStep {
    Deref,
    Field(usize),
    ConstIndex(u128, bool),
    LocalIndex(usize),
    FromEndConst(u128, bool),
    FromEndLocal(usize),
    Construct(usize, usize, Option<Box<StaticAssignStep>>),
    TupleIndex(Vec<StaticAssignStep>),
    DynamicIndex(usize),
}

impl<'a> Checker<'a> {
    pub(in crate::check) fn new(
        module: &'a str,
        names: &'a Names,
        types: TypeContext<'a>,
        signatures: &'a [Scheme],
        classes: &'a Classes,
    ) -> Self {
        Self {
            module,
            names,
            types,
            signatures,
            classes,
            inference: Inference::default(),
            constraints: Vec::new(),
            members: Vec::new(),
            type_parameters: Vec::new(),
            active_result: None,
            scopes: vec![BTreeMap::new()],
            old_locals: Vec::new(),
            open_locals: Vec::new(),
            kinds: BTreeMap::new(),
            next_local: 0,
            normal_loop_depth: 0,
            return_scope: ReturnScope::OutsideFunction,
            computation_depth: 0,
            last_value_hints: Vec::new(),
            discarded_do_hints: Vec::new(),
            undecided_borrows: Vec::new(),
            deferred_heap_adapters: Vec::new(),
            undecided_compound_targets: Vec::new(),
            undecided_compound_elements: Vec::new(),
            compound_assigns: Vec::new(),
            compound_calls: Vec::new(),
            compound_blocks: Vec::new(),
            compound_element_helps: Vec::new(),
            chained_window_helps: Vec::new(),
            explicit_rvalue_borrows: Vec::new(),
            arena_bracket_writes: Vec::new(),
            scoped_exclusive_lambdas: Vec::new(),
            exclusive_capture_borrows: Vec::new(),
            scoped_callback_lambda: false,
            tuple_assign_arms: Vec::new(),
            symbolic_borrows: Vec::new(),
            reference_borrows: Vec::new(),
            format_specs: Vec::new(),
            use_bindings: Vec::new(),
            piped: None,
            pipe_topics: Vec::new(),
            operand: Vec::new(),
            integer_literals: Vec::new(),
            float_literals: Vec::new(),
            families: Vec::new(),
            coverage: Vec::new(),
            shadowing_warnings: Vec::new(),
            shorthand_fields: Vec::new(),
            shorthand_value_fields: Vec::new(),
            contract_warnings: Vec::new(),
            range_warnings: Vec::new(),
            borrowed: BTreeSet::new(),
            mutable_locals: BTreeSet::new(),
            default_reads: BTreeMap::new(),
            read_value_parameters: BTreeSet::new(),
            read_conventions: names.borrowing_modules.contains(module),
            checking_derived_newtype: false,
            local_refinement_exprs: Vec::new(),
            local_refinements: BTreeMap::new(),
            pure_values: false,
            poisoned: false,
            recovering: false,
            recovered: Vec::new(),
            indexing: false,
            name_uses: Vec::new(),
            checked_arithmetic: false,
            dyn_callee: false,
            function: None,
            holes_searched: 0,
            call_constraints: Vec::new(),
            in_a40_tree: false,
            in_a40_trial: false,
            in_callback_retry: false,
            soft_hint_class: None,
            in_mut_place_spine: false,
            multiline_candidates: Vec::new(),
            at_function_body: false,
            suppress_implicit_control_at: None,
            failed_implicit_trials: BTreeSet::new(),
            probed_implicit_builders: BTreeMap::new(),
        }
    }

    /// Records the last segment of a possibly qualified name.
    #[inline(never)]
    pub(in crate::check) fn note_name(&mut self, name: &Ident, target: NameTarget) {
        if self.indexing && name.provenance == Provenance::User {
            let last = name.text.rsplit(['.', ':']).next().unwrap_or(&name.text);
            let start = name.span.end.saturating_sub(last.len());
            self.name_uses.push((Span { start, ..name.span }, target));
        }
    }

    /// Records a case name and a `Union.Case` qualifier spelled in one dotted name.
    #[inline(never)]
    pub(in crate::check) fn note_case(&mut self, name: &Ident, union: usize, case: usize) {
        if !self.indexing || name.provenance == Provenance::Generated {
            return;
        }
        self.note_name(name, NameTarget::Case(union, case));
        let mut segments = name.text.rsplit('.');
        let last = segments.next().unwrap_or_default();
        let short = self.types.unions[union].name.rsplit('.').next();
        if let Some(qualifier) = segments
            .next()
            .and_then(|segment| segment.rsplit(':').next())
            .filter(|segment| Some(*segment) == short)
        {
            let end = name.span.end.saturating_sub(last.len() + 1);
            let start = end.saturating_sub(qualifier.len());
            let span = Span {
                start,
                end,
                ..name.span
            };
            self.name_uses.push((span, NameTarget::Union(union)));
        }
    }

    /// Records `Case`, `Union.Case`, and `Module.Union.Case` written as field paths.
    #[inline(never)]
    pub(in crate::check) fn note_case_path(
        &mut self,
        expression: &Expr,
        union: usize,
        case: usize,
    ) {
        let ExprKind::Field(value, field) = &expression.kind else {
            return;
        };
        self.note_name(field, NameTarget::Case(union, case));
        let short = self.types.unions[union].name.rsplit('.').next();
        let qualifier = match &value.kind {
            ExprKind::Name(name) | ExprKind::Field(_, name) => name,
            _ => return,
        };
        if qualifier.text.rsplit(':').next() == short {
            self.note_name(qualifier, NameTarget::Union(union));
        }
    }

    pub(in crate::check) fn use_active_result(
        &mut self,
        result: &Type,
        active: &crate::syntax::ActivePattern,
    ) {
        if let Type::Union(union_id, arguments) = result {
            self.active_result = Some(Box::new(ActiveResult {
                union_id: *union_id,
                arguments: arguments.clone(),
                cases: active
                    .cases
                    .iter()
                    .enumerate()
                    .map(|(index, case)| (case.text.clone(), index))
                    .collect(),
            }));
        }
    }

    /// Binds the parameters of `function` with the types of `scheme`, as its body sees them. A
    /// `mut` parameter, and a parameter that `reads` marks (the default reads of edition 2027, the
    /// borrows of `pure def`, the reads of a class) whose type reaches a type variable or a
    /// function, are read through their reference where the body uses the value
    /// (`read_value_parameters`), unless an A32 annotation in the body asks for the reference.
    /// Every parameter that `reads` marks gets the hint of `default_reads`. The body of every
    /// function and the result inference of a multi-case active pattern (A36) share it.
    pub(in crate::check) fn bind_function_parameters(
        &mut self,
        function: &FunctionDecl,
        scheme: &Scheme,
        reads: &[bool],
    ) -> Vec<Local> {
        let mut parameters = Vec::new();
        // A32: `def … = \(counter: ref mut Counter) -> …` keeps the lambda's parameters, and
        // their annotations, in the chain of matches that starts the body.
        let annotations = closures::parameter_annotations(&function.body);
        for (parameter, ty) in function.parameters.iter().zip(&scheme.signature.parameters) {
            let local = self.bind(&parameter.name, ty.clone(), parameter.mutable);
            let annotated = |checker: &mut Checker<'_>| {
                let annotation = annotations.get(parameter.name.text.as_str()).copied();
                checker.binds_annotated_reference(ty, annotation)
            };
            if scheme.parameter_conventions.get(parameters.len()) == Some(&ParameterConvention::Mut)
                && !annotated(self)
            {
                self.read_value_parameters.insert(local.id);
            }
            if reads.get(parameters.len()) == Some(&true)
                && let Type::Reference(inner, _) = ty
            {
                self.default_reads.insert(
                    local.id,
                    (
                        local.name.clone(),
                        inner.display(&self.types),
                        function.pure,
                    ),
                );
                if self.types.reaches(inner, |part| {
                    matches!(part, Type::Variable(_) | Type::Function(..))
                }) && !annotated(self)
                {
                    self.read_value_parameters.insert(local.id);
                }
            }
            parameters.push(local);
        }
        parameters
    }

    pub(in crate::check) fn bind(&mut self, name: &Ident, ty: Type, mutable: bool) -> Local {
        if self.names.warning_options.shadowing
            && name.provenance == Provenance::User
            && !name.text.starts_with('_')
            && self
                .scopes
                .last()
                .and_then(|scope| scope.get(&name.text))
                .is_some_and(|previous| previous.provenance == Provenance::User)
        {
            self.shadowing_warnings.push(Diagnostic::of(
                DiagnosticKind::ShadowedLocal,
                format!(
                    "local '{}' shadows an earlier binding in the same scope",
                    name.text
                ),
                name.span,
            ));
        }
        let local = Local {
            id: self.next_local,
            ty,
            name: name.text.clone(),
            mutable,
            span: name.span,
            provenance: name.provenance,
        };
        self.next_local += 1;
        if mutable {
            self.mutable_locals.insert(local.id);
        }
        if name.text != "_" {
            if self.inference.is_open(&local.ty) {
                self.open_locals.push((local.id, name.text.clone()));
            }
            self.scopes
                .last_mut()
                .unwrap()
                .insert(name.text.clone(), local.clone());
        }
        local
    }

    /// Adds `ExpectedBecause` to the `E1003` mismatches that checking one expression reported, in
    /// `error` and in `self.recovered[from..]`, when they are at one of `tails`: the expression
    /// itself or a position that its expected type is passed down to. The callers call it only
    /// when the check reported an error, and keep the checked expression out of it, so that the
    /// recursive checks keep their frames.
    #[cold]
    #[inline(never)]
    pub(in crate::check) fn expected_because(
        &mut self,
        error: Option<&mut Diagnostic>,
        from: usize,
        tails: &[Span],
        declared: &Type,
        message: &str,
        because: Span,
    ) {
        // The declaration supplied the expected type only when the mismatch expects that type
        // (or, for a reference, its target, which an argument is borrowed for): an operator in
        // the tail position expects its own operand types, as `!` does in `let x: i64 = !1i64`.
        let declared = self.inference.resolve(declared);
        let mut types = vec![declared.display(&self.types)];
        if let Type::Reference(target, _) | Type::Shared(target, _) = &declared {
            types.push(self.inference.resolve(target).display(&self.types));
        }
        let note = |diagnostic: &mut Diagnostic| {
            if diagnostic.code == "E1003"
                && diagnostic
                    .detail
                    .expected
                    .as_ref()
                    .is_some_and(|expected| types.contains(expected))
                && diagnostic.related.is_empty()
                && because.end > because.start
                && tails.contains(&diagnostic.span)
            {
                diagnostic.add_related(RelatedRole::ExpectedBecause, message, because);
            }
        };
        for diagnostic in self.recovered.iter_mut().skip(from) {
            note(diagnostic);
        }
        if let Some(diagnostic) = error {
            note(diagnostic);
        }
    }

    /// `expected_because` for the value of a `let` with a type annotation.
    #[cold]
    #[inline(never)]
    pub(in crate::check) fn annotation_because(
        &mut self,
        binding: &Binding,
        annotation: Option<&Type>,
        from: usize,
        error: Option<&mut Diagnostic>,
    ) {
        // A generated binding's annotation is not written in the source.
        if let (Some(written), Some(annotation)) = (&binding.annotation, annotation)
            && binding.name.provenance == Provenance::User
            && !binding.name.text.starts_with('$')
        {
            self.expected_because(
                error,
                from,
                &tail_spans(&binding.value),
                annotation,
                "the type annotation declares this type",
                written.span,
            );
        }
    }

    /// `expected_because` for an argument of a call: the declared type of the parameter of a
    /// named function.
    #[cold]
    #[inline(never)]
    pub(in crate::check) fn argument_because(
        &mut self,
        callee: &TypedExpr,
        index: usize,
        argument: &Expr,
        parameter: &Type,
        from: usize,
        mut error: Option<&mut Diagnostic>,
    ) {
        // A mismatch of a builtin's argument names the builtin, for the hints that must know
        // which function it is.
        if matches!(
            callee.kind,
            TypedExprKind::Function(FunctionRef::Builtin(_))
        ) {
            let tails = tail_spans(argument);
            let spellings = self.data_channel_spellings(callee);
            for diagnostic in self.recovered.iter_mut().skip(from) {
                if tails.contains(&diagnostic.span) {
                    Self::name_builtin(callee, spellings, diagnostic);
                }
            }
            if let Some(diagnostic) = &mut error
                && tails.contains(&diagnostic.span)
            {
                Self::name_builtin(callee, spellings, diagnostic);
            }
        }
        if let Some((message, span)) = self.declared_parameter(callee, index) {
            self.expected_because(
                error,
                from,
                &tail_spans(argument),
                parameter,
                &format!("{message} is declared here"),
                span,
            );
        }
    }

    /// Notes on an `E1003` of an argument which builtin `callee` is and where its name is, with
    /// the `spellings` of `DataChannel` for a call of `Channel.send` or `Channel.recv`.
    pub(in crate::check) fn name_builtin(
        callee: &TypedExpr,
        spellings: Option<(bool, bool)>,
        diagnostic: &mut Diagnostic,
    ) {
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && diagnostic.code == "E1003"
        {
            diagnostic.detail.builtin = Some((instance.builtin.name(), callee.span));
            diagnostic.detail.data_channel = spellings;
        }
    }

    /// Whether `name` written bare before `.member` in a value position would not name a module:
    /// a local binding of the name, or a union of this module with the name, whose cases
    /// `Names::case_path` finds first for a bare `name.member` (E18 D2, E19, E20).
    pub(in crate::check) fn takes_bare_module(&self, name: &str) -> bool {
        self.has_value_binding(name)
            || self
                .names
                .unions
                .contains_key(&format!("{}.{name}", self.module))
    }

    /// E19: for a call of the builtin `Channel.send` or `Channel.recv`, whether `DataChannel`
    /// written bare (no local binding or union of this module has the name here:
    /// `takes_bare_module`) and written `std::DataChannel` name the
    /// std module from this module. The hint that rewrites an old `Channel.send` given an end of a
    /// `DataChannel` (`hints::renamed_channel_calls`) writes one of them, as `Names::removed_written`
    /// does for the other renamed names (E18 D2).
    pub(in crate::check) fn data_channel_spellings(
        &self,
        callee: &TypedExpr,
    ) -> Option<(bool, bool)> {
        let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
            return None;
        };
        if !matches!(instance.builtin.name(), "Channel.send" | "Channel.recv") {
            return None;
        }
        let bare = !self.takes_bare_module("DataChannel")
            && self
                .names
                .names_std_module(self.module, "DataChannel", "DataChannel");
        let qualified = self
            .names
            .names_std_module(self.module, "std::DataChannel", "DataChannel");
        Some((bare, qualified))
    }

    /// `parameter {n} of '{name}'` and the span of that parameter's declared type, when `callee`
    /// is a named function.
    pub(in crate::check) fn declared_parameter(
        &self,
        callee: &TypedExpr,
        index: usize,
    ) -> Option<(String, Span)> {
        let (TypedExprKind::Function(FunctionRef::User(id))
        | TypedExprKind::GenericFunction(id, _)) = &callee.kind
        else {
            return None;
        };
        let declared = self.names.declared.get(*id)?;
        let span = *declared.parameters.get(index)?;
        (!declared.name.starts_with('$')).then(|| {
            (
                format!("parameter {} of '{}'", index + 1, declared.name),
                span,
            )
        })
    }

    /// An `E1003` for a call whose value is a function because it left out trailing arguments:
    /// it passes fewer arguments than `callee` takes. A call that passes them all and returns a
    /// function, or a function without parameters (`fn() -> T`), needs the result called instead.
    #[cold]
    #[inline(never)]
    pub(in crate::check) fn partial_application(
        &self,
        mut error: Diagnostic,
        callee: &Type,
        passed: usize,
        result: &Type,
        hint: &Type,
    ) -> Diagnostic {
        if error.code == "E1003"
            && matches!(self.inference.resolve(callee), Type::Function(declared, _) if declared.len() > passed)
            && let Type::Function(missing, _) = self.inference.resolve(result)
            && !missing.is_empty()
            && !matches!(
                self.inference.resolve(hint),
                Type::Function(..) | Type::Infer(_) | Type::Error
            )
        {
            error.help = Some(format!(
                "a call with too few arguments evaluates to a function; add the missing argument(s) ({} more needed)",
                missing.len()
            ));
        }
        error
    }

    /// The locals in scope, innermost first, at most `MAX_SCOPE`.
    pub(in crate::check) fn scope_entries(&self) -> Vec<ScopeEntry> {
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        for scope in self.scopes.iter().rev() {
            for (name, local) in scope {
                if entries.len() == crate::diagnostic::MAX_SCOPE {
                    return entries;
                }
                if name == "_"
                    || name.starts_with('$')
                    || local.provenance != Provenance::User
                    || !seen.insert(name.clone())
                {
                    continue;
                }
                entries.push(ScopeEntry {
                    name: name.clone(),
                    ty: self.inference.resolve(&local.ty).display(&self.types),
                });
            }
        }
        entries.truncate(crate::diagnostic::MAX_SCOPE);
        entries
    }

    pub(in crate::check) fn same(
        &mut self,
        actual: &Type,
        expected: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.inference.unify(actual, expected, &self.types, span)
    }

    /// A21 Phase 6: `@old (e)` in an `@ensures` line reads the value bound on entry.
    pub(in crate::check) fn old_value(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
    ) -> Option<Result<TypedExpr, Diagnostic>> {
        if self.old_locals.is_empty() {
            return None;
        }
        let ExprKind::Call(callee, _) = &expression.kind else {
            return None;
        };
        if !matches!(&callee.kind, ExprKind::Name(name) if name.text == "$old") {
            return None;
        }
        let (_, local) = self
            .old_locals
            .iter()
            .find(|(span, _)| *span == expression.span)?;
        let local = local.clone();
        // A24: where an anonymous union is expected, the old value is injected as any other value
        // is: `injected_expression` checks it without an expected type (this function again, with
        // `None`), then `conform_union` wraps it as its member.
        if let Some(expected) = expected
            && !self.names.anonymous_unions.is_empty()
            && self.injects(expression, expected)
        {
            return Some(self.injected_expression(expression, expected));
        }
        Some((|| {
            if let Some(expected) = expected {
                self.same(&local.ty, expected, expression.span)?;
            }
            Ok(TypedExpr {
                kind: TypedExprKind::Local(local.id),
                ty: local.ty,
                span: expression.span,
            })
        })())
    }

    pub(in crate::check) fn expression(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let at_function_body = std::mem::take(&mut self.at_function_body);
        let suppress_control = self.suppress_implicit_control_at.take();
        if let Some(old) = self.old_value(expression, expected) {
            return old;
        }
        if expected.is_some_and(Type::contains_error) {
            self.poisoned = true;
            // During recovery an erroneous context is unknown: still check the operand unless its type needs that context.
            if !self.recovering
                || Self::untyped_number(expression)
                || matches!(expression.kind, ExprKind::Computation(..))
            {
                return Ok(TypedExpr::error(expression.span));
            }
        }
        let soft = self.soft_hint_class.take();
        let mut_spine = std::mem::take(&mut self.in_mut_place_spine);
        let mark = RecoveryMark {
            scopes: self.scopes.len(),
            pipe_topics: self.pipe_topics.len(),
            normal_loop_depth: self.normal_loop_depth,
            return_scope: self.return_scope.clone(),
            computation_depth: self.computation_depth,
        };
        // Continuations must not retain the large value-checking frame at every recursive step.
        let result = match expression.kind {
            // A24: a value where an anonymous union is expected is injected into it.
            _ if !self.names.anonymous_unions.is_empty()
                && expected.is_some_and(|expected| self.injects(expression, expected)) =>
            {
                self.injected_expression(expression, expected.expect("checked"))
            }
            ExprKind::Computation(ref builder, ref body) => {
                computation::check_implicit(self, builder, body, expected, at_function_body)
            }
            ExprKind::ComputationBoundary(ref body) => {
                let outer = std::mem::take(&mut self.normal_loop_depth);
                let outer_return =
                    std::mem::replace(&mut self.return_scope, ReturnScope::ComputationBoundary);
                self.soft_hint_class = soft;
                let result = self.expression(body, expected);
                self.return_scope = outer_return;
                self.normal_loop_depth = outer;
                result
            }
            _ if suppress_control != Some(expression.span)
                && let Some(trial) = computation::try_implicit_control_expr(
                    self,
                    expression,
                    expected,
                    at_function_body,
                ) =>
            {
                trial
            }
            ExprKind::While { .. }
            | ExprKind::WhileLet(..)
            | ExprKind::For { .. }
            | ExprKind::Match { .. }
            | ExprKind::IfLet(..) => self.control_expression(expression, expected, soft),
            ExprKind::Binary(..) => self.binary_expression_with_soft(expression, expected, soft),
            ExprKind::ArenaCyclic(ref cyclic) => {
                self.arena_cyclic_expression(cyclic, expression.span, expected, soft)
            }
            ExprKind::Lambda(..)
            | ExprKind::Routine(_)
            | ExprKind::Select(_)
            | ExprKind::Call(..)
            | ExprKind::Block { .. } => {
                self.composed_expression_with_soft(expression, expected, soft)
            }
            _ => self.value_expression_with_soft(expression, expected, soft, mut_spine),
        };
        let result = result.map_err(|mut error| {
            if error.code == "E1003"
                && let Some(expected) = expected
                && let ExprKind::Name(root) = &expression.kind
                && let Some(local) = self
                    .scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&root.text))
                && let Type::Reference(inner, false) = self.inference.resolve(&local.ty)
                && *inner == self.inference.resolve(expected)
                && let Some((name, ty, pure)) = self.default_reads.get(&local.id)
            {
                read_only_hint(&mut error, name, ty, *pure);
            }
            error
        });
        self.finish_recovery(result, mark, expression.span)
    }

    pub(in crate::check) fn finish_recovery(
        &mut self,
        result: Result<TypedExpr, Diagnostic>,
        mark: RecoveryMark,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        match result {
            Err(error) if self.recovering => {
                self.scopes.truncate(mark.scopes);
                self.pipe_topics.truncate(mark.pipe_topics);
                self.normal_loop_depth = mark.normal_loop_depth;
                self.return_scope = mark.return_scope;
                self.computation_depth = mark.computation_depth;
                self.recover_expression(error, span)
            }
            result => result,
        }
    }

    // A broken sibling keeps a valid hint, otherwise it passes its Error on as an unknown context.
    pub(in crate::check) fn sibling_hint<'t>(
        &self,
        ty: &'t Type,
        hint: Option<&'t Type>,
    ) -> Option<&'t Type> {
        if self.recovering && ty.contains_error() {
            hint.or(Some(ty))
        } else {
            Some(ty)
        }
    }

    // A non-callable target still lets its operands report their own errors.
    pub(in crate::check) fn recover_signature(
        &mut self,
        signature: Result<(Vec<Type>, Type), Diagnostic>,
        count: usize,
        span: Span,
    ) -> Result<(Vec<Type>, Type), Diagnostic> {
        match signature {
            Err(error) if self.recovering => {
                self.recover_expression(error, span)?;
                Ok((vec![Type::Error; count], Type::Error))
            }
            signature => signature,
        }
    }

    // Parameters that only the lost context would have typed stay unknown.
    pub(in crate::check) fn unknown_parameters(&self, parameters: &mut [Type]) {
        for parameter in parameters {
            if polymorph::is_unknown(&self.inference.resolve(parameter)) {
                *parameter = Type::Error;
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(in crate::check) fn recover_expression(
        &mut self,
        error: Diagnostic,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        if error.code == "E1017" || self.recovered.len() >= MAX_UNIQUE_DIAGNOSTICS {
            return Err(error);
        }
        self.recovered.push(error);
        self.poisoned = true;
        Ok(TypedExpr::error(span))
    }

    pub(in crate::check) fn is_soft_operator_hint(
        &self,
        class_id: usize,
        actual: &Type,
        expected: &Type,
    ) -> bool {
        let resolved_exp = self.inference.resolve(expected);
        let resolved_act = self.inference.resolve(actual);
        self.classes.head_in_oei_lro(class_id, &resolved_exp)
            || self.classes.head_in_oei_lr(class_id, &resolved_act)
    }

    pub(in crate::check) fn unifies_respecting_constraints(
        &mut self,
        actual: &Type,
        expected: &Type,
    ) -> bool {
        let before: Vec<(usize, Type)> = self
            .constraints
            .iter()
            .map(|c| (c.class, self.inference.resolve(&c.ty)))
            .collect();
        let classes = self.classes;
        let types = &self.types;
        self.inference.unifies(actual, expected, types, |trial| {
            before.iter().all(|(class, prev)| {
                let bound = trial.resolve(prev);
                if prev == &bound || bound.contains_error() {
                    return true;
                }
                if matches!(bound, Type::Infer(_) | Type::Variable(_)) {
                    return true;
                }
                classes.has_direct_candidate(*class, &bound, types)
            })
        })
    }

    pub(in crate::check) fn finish_expression(
        &mut self,
        kind: TypedExprKind,
        ty: Type,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        self.finish_expression_with_soft(kind, ty, expected, None, span)
    }

    pub(in crate::check) fn finish_expression_with_soft(
        &mut self,
        kind: TypedExprKind,
        ty: Type,
        expected: Option<&Type>,
        soft: Option<usize>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let mut value = TypedExpr { kind, ty, span };
        if matches!(value.kind, TypedExprKind::Local(id) if self.read_value_parameters.contains(&id))
            && let Some(ty) = value.ty.dereferenced()
        {
            value = TypedExpr {
                kind: TypedExprKind::Dereference(Box::new(value)),
                ty,
                span,
            };
        }
        if self.poisoned
            && (self.inference.resolve(&value.ty).contains_error()
                || value
                    .children()
                    .iter()
                    .any(|child| child.ty.contains_error()))
        {
            if self.recovering && matches!(value.kind, TypedExprKind::Block { .. }) {
                value.ty = Type::Error;
                return Ok(value);
            }
            return Ok(TypedExpr::error(span));
        }
        if let Some(expected) = expected {
            if let Some(cid) = soft
                && self.is_soft_operator_hint(cid, &value.ty, expected)
                && !self.unifies_respecting_constraints(&value.ty, expected)
            {
                value.ty = self.inference.resolve(&value.ty);
                return Ok(value);
            }
            value = self.callable_effect(value, expected)?;
            if self.read_conventions
                && matches!(expected, Type::Function(..) | Type::Infer(_))
                && let target @ Type::Function(..) = self.inference.resolve(expected)
            {
                value = self.callback_adapter(value, &target)?;
            }
            if value.ty.function_purity() == Some(true) && expected.function_purity() == Some(false)
            {
                let mut ty = value.ty.clone();
                ty.set_function_purity(false);
                value = TypedExpr {
                    span,
                    kind: TypedExprKind::Cast(Box::new(value)),
                    ty,
                };
            }
            self.same(&value.ty, expected, span)?;
        }
        value.ty = self.inference.resolve(&value.ty);
        Ok(value)
    }

    pub(in crate::check) fn binding_annotation(
        &mut self,
        binding: &Binding,
    ) -> Result<Option<Type>, Diagnostic> {
        let annotation = (|| {
            let annotation = binding
                .annotation
                .as_ref()
                .map(|ty| self.annotation(ty))
                .transpose()?;
            if let Some(ty) = &annotation {
                validate_size(ty, &self.types, binding.name.span)?;
            }
            Ok(annotation)
        })();
        match annotation {
            Err(error) if self.recovering => {
                self.recover_expression(error, binding.name.span)?;
                Ok(Some(Type::Error))
            }
            annotation => annotation,
        }
    }

    pub(in crate::check) fn composed_expression_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let expected = expected.map(|ty| self.inference.resolve(ty));
        let expected = expected.as_ref();
        let (kind, ty) = match &expression.kind {
            ExprKind::Lambda(parameters, body) => {
                return self.lambda(
                    parameters,
                    body,
                    expected,
                    expression.span,
                    LambdaKind::Function,
                    &[],
                );
            }
            ExprKind::Select(arms) => return self.select(arms, expected, expression.span),
            ExprKind::Routine(body) => {
                // The body is a run-once lambda (`Type::Once`): its captures are moved or copied, `Send`
                // and no borrow (the rules of the `task { }` of before TZ12), and the `unit` result
                // checks the body against `unit`, so that `let!` and `do!` run IO at once (TZ02).
                let closure = self.lambda(
                    &[],
                    body,
                    Some(&Type::Once(Box::new(Type::Unit))),
                    expression.span,
                    LambdaKind::Once,
                    &[],
                )?;
                if let Some(expected) = expected {
                    self.same(&Type::Unit, expected, expression.span)?;
                }
                return Ok(TypedExpr {
                    ty: Type::Unit,
                    kind: TypedExprKind::RoutineGo(Box::new(closure)),
                    span: expression.span,
                });
            }
            ExprKind::Call(..) => {
                return self.call_expression_with_soft(expression, expected, false, soft);
            }
            ExprKind::Block { bindings, result } => {
                self.scopes.push(BTreeMap::new());
                let checked_block = self.check_block_tail(bindings, result, expected, soft);
                self.scopes.pop();
                checked_block?
            }
            _ => unreachable!("composed expression kinds are checked by expression"),
        };
        self.finish_expression_with_soft(kind, ty, expected, soft, expression.span)
    }

    pub(in crate::check) fn check_block_tail(
        &mut self,
        bindings: &[Binding],
        result: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if let [binding] = bindings
            && binding.name.text == crate::parser::PIPE_TOPIC
            && binding.name.provenance == Provenance::Generated
            && binding.pattern.is_none()
            && !binding.mutable
            && !binding.using
            && binding.recursion == Recursion::None
            && binding.annotation.is_none()
            && binding.else_branch.is_none()
        {
            let value = self.expression(&binding.value, None)?;
            if self.is_immutable_pipe_place(&value) && !self.is_known_copy(&value.ty) {
                self.note_elided_pipe_lhs(&value);
                self.pipe_topics.push(Some(value));
                self.soft_hint_class = soft;
                let checked = self.expression(result, expected);
                self.pipe_topics.pop();
                let checked = checked?;
                let ty = checked.ty.clone();
                return Ok((
                    TypedExprKind::Block {
                        bindings: Vec::new(),
                        result: Box::new(checked),
                    },
                    ty,
                ));
            }
            let local = self.bind(&binding.name, value.ty.clone(), false);
            self.pipe_topics.push(None);
            self.soft_hint_class = soft;
            let checked = self.expression(result, expected);
            self.pipe_topics.pop();
            let checked = checked?;
            let ty = checked.ty.clone();
            return Ok((
                TypedExprKind::Block {
                    bindings: vec![(local, value)],
                    result: Box::new(checked),
                },
                ty,
            ));
        }
        let Some(split) = bindings
            .iter()
            .position(|binding| binding.pattern.is_some())
        else {
            let checked = self.block_bindings(bindings, Some(result.span))?;
            self.soft_hint_class = soft;
            let result = self.expression(result, expected)?;
            let ty = result.ty.clone();
            return Ok((
                TypedExprKind::Block {
                    bindings: checked,
                    result: Box::new(result),
                },
                ty,
            ));
        };
        let checked = self.block_bindings(&bindings[..split], None)?;
        let binding = &bindings[split];
        let rest = if split + 1 == bindings.len() {
            result.clone()
        } else {
            let tail_depth = bindings[split + 1..]
                .iter()
                .map(Binding::depth)
                .max()
                .unwrap_or(0)
                .max(result.depth)
                + 1;
            Expr {
                kind: ExprKind::Block {
                    bindings: bindings[split + 1..].to_vec(),
                    result: Box::new(result.clone()),
                },
                span: bindings[split + 1].name.span.through(result.span),
                depth: tail_depth,
            }
        };
        let matched = self.lower_pattern_binding(binding, rest, expected, soft)?;
        let ty = matched.ty.clone();
        Ok((
            TypedExprKind::Block {
                bindings: checked,
                result: Box::new(matched),
            },
            ty,
        ))
    }

    pub(crate) fn lower_pattern_binding(
        &mut self,
        binding: &Binding,
        rest: Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let (pattern, origin) = binding.pattern.as_ref().unwrap().as_ref();
        let annotation = self.binding_annotation(binding)?;
        let from = self.recovered.len();
        let value = match self.expression(&binding.value, annotation.as_ref()) {
            Ok(value) => value,
            Err(mut error) => {
                self.annotation_because(binding, annotation.as_ref(), from, Some(&mut error));
                return Err(error);
            }
        };
        if self.recovered.len() > from {
            self.annotation_because(binding, annotation.as_ref(), from, None);
        }
        if matches!(
            *origin,
            MatchOrigin::LetDestructuring | MatchOrigin::LetElse
        ) && self.names.warning_options.shadowing
        {
            let mut bound = Vec::new();
            self.names.pattern_binders(self.module, pattern, &mut bound);
            for ident in bound {
                if !ident.text.starts_with('_')
                    && self
                        .scopes
                        .last()
                        .and_then(|scope| scope.get(&ident.text))
                        .is_some_and(|previous| previous.provenance == Provenance::User)
                {
                    self.shadowing_warnings.push(Diagnostic::of(
                        DiagnosticKind::ShadowedLocal,
                        format!(
                            "local '{}' shadows an earlier binding in the same scope",
                            ident.text
                        ),
                        ident.span,
                    ));
                }
            }
        }
        let rest_span = rest.span;
        let (arms, match_span) = if let Some(let_else) = &binding.else_branch {
            let fallback_span = let_else.body.span;
            (
                vec![
                    MatchArm {
                        pattern: pattern.clone(),
                        guard: None,
                        body: rest,
                        span: pattern.span.through(rest_span),
                    },
                    MatchArm {
                        pattern: Pattern {
                            kind: PatternKind::Wildcard,
                            span: fallback_span,
                            depth: 1,
                        },
                        guard: None,
                        body: let_else.body.clone(),
                        span: fallback_span,
                    },
                ],
                let_else.let_span.through(rest_span),
            )
        } else {
            (
                vec![MatchArm {
                    pattern: pattern.clone(),
                    guard: None,
                    body: rest,
                    span: pattern.span,
                }],
                pattern.span,
            )
        };
        self.match_value_with_soft(value, &arms, expected, match_span, Some(*origin), soft)
    }

    /// Checks the bindings of a block in order, a `let rec` group (B09) as one. It is a function
    /// of its own so that its locals are not in the frame of `composed_expression`, which every
    /// level of an expression pays for.
    pub(in crate::check) fn block_bindings(
        &mut self,
        bindings: &[Binding],
        tail: Option<Span>,
    ) -> Result<Vec<(Local, TypedExpr)>, Diagnostic> {
        let is_unit_expr_stmt = |b: &Binding| {
            b.name.text == "_"
                && b.name.provenance == Provenance::Generated
                && b.pattern.is_none()
                && matches!(
                    &b.annotation,
                    Some(TypeExpr {
                        kind: TypeExprKind::Named(name),
                        ..
                    }) if name == "unit"
                )
        };
        let is_discarded_do_stmt = |b: &Binding| {
            b.name.text == "_"
                && b.name.provenance == Provenance::Generated
                && b.pattern.is_none()
                && b.annotation.is_none()
                && computation::value_has_implicit_computation(&b.value)
        };
        let mut checked = Vec::new();
        let mut index = 0;
        while index < bindings.len() {
            let binding = &bindings[index];
            if binding.recursion != Recursion::None {
                let count = recursive_group_len(&bindings[index..]);
                checked.extend(self.let_rec_group(&bindings[index..index + count])?);
                index += count;
                continue;
            }
            index += 1;
            let annotation = self.binding_annotation(binding)?;
            let is_contract_result = binding.name.text == "$contract.result"
                && binding.name.provenance == Provenance::Generated;
            let saved_return = is_contract_result
                .then(|| {
                    annotation.as_ref().map(|ty| {
                        std::mem::replace(&mut self.return_scope, ReturnScope::Target(ty.clone()))
                    })
                })
                .flatten();
            let from = self.recovered.len();
            let discarded_hint = (annotation.is_none() && is_discarded_do_stmt(binding))
                .then(|| self.inference.fresh());
            let checked_value = if let Some(hint) = &discarded_hint {
                self.discarded_do_hints.push(hint.clone());
                let res = self.expression(&binding.value, Some(hint));
                self.discarded_do_hints.pop();
                res
            } else {
                self.expression(&binding.value, annotation.as_ref())
            };
            if let Some(outer_return) = saved_return {
                self.return_scope = outer_return;
            }
            let value = match checked_value {
                Ok(value) => value,
                Err(mut error) => {
                    self.annotation_because(binding, annotation.as_ref(), from, Some(&mut error));
                    if is_unit_expr_stmt(binding)
                        && error.span == binding.value.span
                        && crate::hints::is_multiline_callee_candidate(&error)
                    {
                        let siblings: Vec<Span> = bindings[index..]
                            .iter()
                            .take_while(|other| is_unit_expr_stmt(other))
                            .map(|other| other.value.span)
                            .collect();
                        let next_tail = (index == bindings.len()).then_some(tail).flatten();
                        if !siblings.is_empty() || next_tail.is_some() {
                            self.multiline_candidates
                                .push(crate::hints::MultilineCallCandidate {
                                    callee: binding.value.span,
                                    siblings,
                                    tail: next_tail,
                                });
                        }
                    }
                    return Err(error);
                }
            };
            if self.recovered.len() > from {
                self.annotation_because(binding, annotation.as_ref(), from, None);
                if is_unit_expr_stmt(binding)
                    && self.recovered[from..].iter().any(|diag| {
                        diag.span == binding.value.span
                            && crate::hints::is_multiline_callee_candidate(diag)
                    })
                {
                    let siblings: Vec<Span> = bindings[index..]
                        .iter()
                        .take_while(|other| is_unit_expr_stmt(other))
                        .map(|other| other.value.span)
                        .collect();
                    let next_tail = (index == bindings.len()).then_some(tail).flatten();
                    if !siblings.is_empty() || next_tail.is_some() {
                        self.multiline_candidates
                            .push(crate::hints::MultilineCallCandidate {
                                callee: binding.value.span,
                                siblings,
                                tail: next_tail,
                            });
                    }
                }
            }
            let ty = if annotation.as_ref().is_some_and(Type::contains_error) {
                Type::Error
            } else {
                value.ty.clone()
            };
            self.require_use(binding, &ty)?;
            let local = self.bind(&binding.name, ty.clone(), binding.mutable);
            if let Some(written) = &binding.annotation
                && binding.name.provenance == Provenance::User
                && newtype::type_expr_contains_refinement(written, self.module, self.names)
            {
                self.local_refinement_exprs
                    .push((local.id, written.clone(), ty, written.span));
            }
            checked.push((local, value));
        }
        Ok(checked)
    }

    /// A `let rec` group (B09). Every name is bound before any function is checked, so each body
    /// can call itself and the other members, and the lambdas capture none of them: their uses
    /// become direct calls when `closures::lower` lifts the group.
    pub(in crate::check) fn let_rec_group(
        &mut self,
        group: &[Binding],
    ) -> Result<Vec<(Local, TypedExpr)>, Diagnostic> {
        let mut locals: Vec<Local> = Vec::with_capacity(group.len());
        for binding in group {
            if binding.name.text != "_"
                && locals.iter().any(|local| local.name == binding.name.text)
            {
                return Err(duplicate(&binding.name));
            }
            let ty = match self.binding_annotation(binding)? {
                Some(ty) => ty,
                None => self.inference.fresh(),
            };
            locals.push(self.bind(&binding.name, ty, false));
        }
        let mut checked = Vec::with_capacity(group.len());
        for (binding, local) in group.iter().zip(&locals) {
            let ExprKind::Lambda(names, body) = &binding.value.kind else {
                return Err(Diagnostic::of(
                    DiagnosticKind::InternalRecBindingNotLambda,
                    "internal compiler error: a 'let rec' binding is not a lambda",
                    binding.value.span,
                ));
            };
            let value = self.lambda(
                names,
                body,
                Some(&local.ty),
                binding.value.span,
                LambdaKind::Function,
                &locals,
            )?;
            checked.push((local.clone(), value));
        }
        Ok(checked)
    }

    /// A `use` binding is a `let` whose value type must implement `Drop` (B07).
    pub(in crate::check) fn require_use(
        &mut self,
        binding: &Binding,
        ty: &Type,
    ) -> Result<(), Diagnostic> {
        if !binding.using {
            return Ok(());
        }
        let span = binding.value.span;
        self.use_bindings.push(span);
        self.require("Drop", ty.clone(), span)
            .map_err(|error| self.use_error(error, ty, span))
    }

    pub(in crate::check) fn use_error(
        &self,
        error: Diagnostic,
        ty: &Type,
        span: Span,
    ) -> Diagnostic {
        if error.code != "E1005" {
            return error;
        }
        Diagnostic::of(
            DiagnosticKind::UseRequiresDrop,
            format!(
                "'use' needs a value whose type implements Drop; {} does not, so bind it with 'let'",
                self.inference.resolve(ty).display(&self.types)
            ),
            span,
        )
    }

    pub(in crate::check) fn call_expression(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        argument: bool,
    ) -> Result<TypedExpr, Diagnostic> {
        self.call_expression_with_soft(expression, expected, argument, None)
    }

    pub(in crate::check) fn call_expression_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        argument: bool,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let ExprKind::Call(callee, arguments) = &expression.kind else {
            unreachable!("call expressions only")
        };
        // An argument reaches here without `expression`.
        if let Some(old) = self.old_value(expression, expected) {
            return old;
        }
        if let ExprKind::Call(inner, first) = &callee.kind {
            if !first.is_empty() && !arguments.is_empty() {
                let mut combined = first.clone();
                combined.extend(arguments.iter().cloned());
                let combined = Expr {
                    kind: ExprKind::Call(inner.clone(), combined),
                    span: expression.span,
                    depth: expression.depth,
                };
                return self.call_expression_with_soft(&combined, expected, argument, soft);
            }
        }
        // `xs |> f a` passes `xs` last; its type fixes `f`'s next parameter before
        // the arguments, such as a lambda, are checked.
        let piped = self.piped.take();
        let synthetic_callee = matches!(callee.kind, ExprKind::QualifiedFunction(_));
        let constraints_from = (self.constraints.len(), self.call_constraints.len());
        self.dyn_callee = arguments.len() == 1 && piped.is_none() && self.names_dyn_of(callee);
        let callee = self.expression(callee, None);
        self.dyn_callee = false;
        let callee = callee?;
        let soa_unit_arg = (arguments.is_empty()
            && matches!(
                &callee.kind,
                TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::GenericFunction(id, _)
                    if self.names.soa_empty_fns.contains(id)
            ))
        .then_some([Expr {
            kind: ExprKind::Unit,
            span: expression.span,
            depth: 1,
        }]);
        let arguments = if let Some(unit_arg) = &soa_unit_arg {
            unit_arg.as_slice()
        } else if let [
            Expr {
                kind: ExprKind::Tuple(values),
                ..
            },
        ] = arguments.as_slice()
        {
            match &callee.ty {
                Type::Function(parameters, _)
                    if parameters.len() >= values.len()
                        && !matches!(
                            parameters[0],
                            Type::Tuple(_) | Type::Variable(_) | Type::Infer(_)
                        ) =>
                {
                    values
                }
                _ => arguments,
            }
        } else {
            arguments
        };
        let signature = self
            .call_signature(&callee.ty, arguments.len(), expression.span)
            .map_err(|error| Self::operator_spacing_hint(error, arguments));
        let (parameters, result) =
            self.recover_signature(signature, arguments.len(), expression.span)?;
        let parallel = matches!(&callee.kind, TypedExprKind::Function(FunctionRef::Builtin(instance)) if matches!(instance.builtin, Builtin::ParallelMap | Builtin::ParallelMapRef | Builtin::ParallelReduce | Builtin::ParallelForEachChunk | Builtin::ParallelForEachChunkWith) && arguments.len() == instance.builtin.scheme().parameters.len());
        let mut pending = None;
        let mut early_hint = None;
        if let Some(expected) = expected {
            if argument && !parallel && self.defers_argument_hint(&result, expected) {
                pending = Some(PendingHint {
                    expected: expected.clone(),
                    passed: arguments.len(),
                    span: expression.span,
                });
            } else {
                let hint = if argument {
                    self.argument_hint(&result, expected)
                } else {
                    expected.clone()
                };
                let drop_soft = soft.is_some_and(|cid| {
                    self.is_soft_operator_hint(cid, &result, &hint)
                        && !self.unifies_respecting_constraints(&result, &hint)
                });
                if !drop_soft && !self.leaves_hint_to_adapter(&result, &hint, expression.span) {
                    early_hint = Some(hint);
                }
            }
        }
        let tail = CallTail {
            expression,
            callee,
            parameters,
            result,
            arguments,
            piped,
            expected,
            argument,
            soft,
            parallel,
            synthetic_callee,
            constraints_from,
        };
        if !self.in_callback_retry
            && let Some(hint) = early_hint.as_ref()
            && self.retries_hint_with_adapter(&tail.result, hint, tail.arguments)
        {
            let mark = self.begin_watermark();
            self.inference.set_quiet(true);
            let with_hint = self.check_call_tail(tail.clone_for_trial(), Some(hint), None);
            if with_hint.is_ok()
                && self.recovered.len() == mark.recovered_len
                && !self.has_failing_ref_constraint(mark.constraints_len, mark.call_constraints_len)
            {
                self.commit_watermark(mark);
                return with_hint;
            }
            self.rollback_watermark(mark);

            let fallback_mark = self.begin_watermark();
            let saved_recovering = fallback_mark.recovering;
            self.recovering = false;
            self.inference.set_quiet(true);
            let without_hint = self.check_call_tail(tail.clone_for_trial(), None, None);
            if without_hint.is_ok()
                && self.recovered.len() == fallback_mark.recovered_len
                && !self.has_failing_ref_constraint(
                    fallback_mark.constraints_len,
                    fallback_mark.call_constraints_len,
                )
            {
                self.recovering = saved_recovering;
                self.commit_watermark(fallback_mark);
                return without_hint;
            }
            self.rollback_watermark(fallback_mark);

            // Disable nested retries only during diagnostic replay so `wrap (wrap ... missing)`
            // stays polynomial while independent callbacks inside hinted/fallback lambdas retry.
            self.in_callback_retry = true;
            let replay = self.check_call_tail(tail, early_hint.as_ref(), pending);
            self.in_callback_retry = false;
            return replay;
        }
        self.check_call_tail(tail, early_hint.as_ref(), pending)
    }

    fn check_call_tail(
        &mut self,
        tail: CallTail<'_>,
        early_hint: Option<&Type>,
        mut pending: Option<PendingHint>,
    ) -> Result<TypedExpr, Diagnostic> {
        let CallTail {
            expression,
            callee,
            mut parameters,
            result,
            arguments,
            piped,
            expected,
            argument,
            soft,
            parallel,
            synthetic_callee,
            constraints_from,
        } = tail;
        if let Some(hint) = early_hint {
            let mut actual = result.clone();
            if actual.function_purity() == Some(true)
                && self.inference.resolve(hint).function_purity() == Some(false)
            {
                actual.set_function_purity(false);
            }
            self.same(&actual, hint, expression.span).map_err(|error| {
                self.partial_application(error, &callee.ty, arguments.len(), &result, hint)
            })?;
        }
        if self.recovering && expected.is_some_and(|ty| matches!(ty, Type::Error)) {
            self.unknown_parameters(&mut parameters);
        }
        let has_piped = piped.is_some();
        if piped.is_some() {
            self.apply_piped(piped, &result, expression.span)?;
            // GA34: the lambdas among the arguments need the types that the piped type decides
            // through the type families, such as the item `'a` of `Iter.fold` from its `'it`.
            self.solve_families(false)?;
        }
        let total_call_args = arguments.len() + usize::from(has_piped);
        let owned = matches!(&callee.kind, TypedExprKind::Function(FunctionRef::Builtin(instance)) if instance.builtin == Builtin::OwnedFunction);
        let mut arguments: Vec<_> = if parallel {
            self.parallel_arguments(arguments, &parameters)?
        } else {
            // A plain loop keeps iterator adapter frames off the recursion through nested calls.
            // Lambdas are checked after the other arguments, whose types often fix the
            // lambdas' parameters, as in `Array.map (\text -> text.length) (ref texts)`.
            let mut checked = Vec::with_capacity(arguments.len());
            let mut deferred = false;
            let mut callbacks = Vec::new();
            for (index, (argument, parameter)) in arguments.iter().zip(&parameters).enumerate() {
                if !Self::deferred_lambda(arguments, index) {
                    self.settle_argument_hint(
                        &mut pending,
                        &callee,
                        &result,
                        Some((parameter, argument, constraints_from)),
                    )?;
                }
                checked.push(match &argument.kind {
                    _ if Self::deferred_lambda(arguments, index) => {
                        deferred = true;
                        TypedExpr::error(argument.span)
                    }
                    ExprKind::Lambda(names, body) if owned && index == 0 => {
                        self.owned_lambda(names, body, argument.span, parameter)?
                    }
                    _ if self.read_conventions
                        && Self::callback_parameter(
                            &self.inference.resolve(parameter),
                            matches!(&callee.ty, Type::Function(parameters, _)
                                if parameters.convention(index) != ParameterConvention::Own),
                        ) =>
                    {
                        callbacks.push(index);
                        TypedExpr::error(argument.span)
                    }
                    _ => {
                        let from = self.recovered.len();
                        if !synthetic_callee
                            && matches!(argument.kind, ExprKind::Lambda(..))
                            && self.can_pass_scoped_callback(
                                &callee,
                                index,
                                total_call_args,
                                parameter,
                            )
                        {
                            self.scoped_callback_lambda = true;
                        }
                        let pending_arg = pending.is_some().then_some(PendingArgument {
                            pending: &mut pending,
                            callee: &callee,
                            result: &result,
                            parameter,
                            parameters: &parameters,
                            constraints_from,
                        });
                        let arg_res = self.argument_with_pending(argument, parameter, pending_arg);
                        self.scoped_callback_lambda = false;
                        let checked = match arg_res {
                            Ok(checked) => checked,
                            Err(mut error) => {
                                self.argument_because(
                                    &callee,
                                    index,
                                    argument,
                                    parameter,
                                    from,
                                    Some(&mut error),
                                );
                                return Err(error);
                            }
                        };
                        if self.recovered.len() > from {
                            self.argument_because(&callee, index, argument, parameter, from, None);
                        }
                        checked
                    }
                });
            }
            for index in callbacks {
                self.settle_argument_hint(
                    &mut pending,
                    &callee,
                    &result,
                    Some((&parameters[index], &arguments[index], constraints_from)),
                )?;
                let allow_scoped = !synthetic_callee
                    && matches!(arguments[index].kind, ExprKind::Lambda(..))
                    && self.can_pass_scoped_callback(
                        &callee,
                        index,
                        total_call_args,
                        &parameters[index],
                    );
                if allow_scoped {
                    self.scoped_callback_lambda = true;
                }
                let res =
                    self.noted_argument(&callee, index, &arguments[index], &parameters[index]);
                self.scoped_callback_lambda = false;
                checked[index] = res?;
            }
            if deferred {
                // GA34: the deferred lambdas need the types that the other arguments decide
                // through the type families, such as the item of `it` in `Iter.fold f 0 it`.
                self.solve_families(false)?;
                self.lambda_arguments(
                    &callee,
                    arguments,
                    &parameters,
                    &mut checked,
                    (&mut pending, &result, constraints_from),
                    total_call_args,
                    synthetic_callee,
                )?;
            }
            checked
        };
        self.settle_argument_hint(&mut pending, &callee, &result, None)?;
        self.solve_families(false)?;
        self.temporary_borrows(&callee, &mut arguments, &result, expression.span)?;
        if matches!(&callee.kind, TypedExprKind::Function(FunctionRef::Builtin(instance)) if instance.builtin == Builtin::DynOf)
        {
            self.dyn_of(&callee, expression.span)?;
        }
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin == Builtin::ObjcBlock
            && arguments.len() == 2
        {
            let fn_ty = Type::normalize_fnptr_inner(self.inference.resolve(&instance.types[0]));
            let mut inner = &arguments[0];
            while let TypedExprKind::Cast(sub) = &inner.kind {
                inner = sub;
            }
            let is_plain_user_fn =
                matches!(&inner.kind, TypedExprKind::Function(FunctionRef::User(_)));
            match &fn_ty {
                Type::Function(params, ret) if !params.is_empty() => {
                    if is_plain_user_fn {
                        if params[0] != Type::I64 && !params[0].contains_unknown() {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcBlockFunctionType,
                                format!(
                                    "'ObjC.block' requires a function whose first parameter is the 'i64' Anchor token; found {}",
                                    fn_ty.display(&self.types)
                                ),
                                arguments[0].span,
                            ));
                        }
                        self.same(&params[0], &Type::I64, arguments[0].span)?;
                    } else if params[0].contains_unknown() {
                        let _ = self.same(&params[0], &Type::I64, arguments[0].span);
                    }
                    let block_sig = if params.len() == 1 {
                        Type::function(vec![Type::Unit], (**ret).clone())
                    } else {
                        Type::function(params[1..].to_vec(), (**ret).clone())
                    };
                    let block_sig = Type::normalize_fnptr_inner(block_sig);
                    if is_plain_user_fn {
                        self.same(&instance.types[1], &block_sig, expression.span)?;
                    } else {
                        let _ = self.same(&instance.types[1], &block_sig, expression.span);
                    }
                }
                _ => {
                    if is_plain_user_fn && !fn_ty.contains_unknown() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcBlockFunctionType,
                            format!(
                                "'ObjC.block' requires a function whose first parameter is the 'i64' Anchor token; found {}",
                                fn_ty.display(&self.types)
                            ),
                            arguments[0].span,
                        ));
                    }
                    let fallback = Type::function(vec![Type::Unit], Type::Unit);
                    let _ = self.same(&instance.types[1], &fallback, expression.span);
                }
            }
        }
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin == Builtin::ComObject
            && arguments.len() == 2
        {
            let methods_ty = self.inference.resolve(&instance.types[0]);
            let inferred_iface = match &methods_ty {
                Type::Record(id, args) if args.is_empty() => {
                    self.types.records[*id].com_methods_for.clone()
                }
                Type::Tuple(elems) if !elems.is_empty() => match &elems[0] {
                    Type::Record(id, args) if args.is_empty() => {
                        self.types.records[*id].com_methods_for.clone()
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(iface_name) = inferred_iface {
                let iface_ty = Type::Handle(iface_name.into(), HandleKind::Interface);
                self.same(&instance.types[1], &iface_ty, expression.span)?;
            }
        }
        let value = self.finish_expression_with_soft(
            Self::call_kind(callee, arguments),
            result,
            if argument { None } else { expected },
            if argument { None } else { soft },
            expression.span,
        )?;
        if let (true, Some(expected)) = (argument, expected) {
            self.coerce_argument(value, expected)
        } else {
            Ok(value)
        }
    }

    pub(in crate::check) fn is_oei_binary_op(op: BinaryOp) -> bool {
        matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Remainder
                | BinaryOp::Power
        )
    }

    pub(in crate::check) fn binary_op_symbol(op: BinaryOp) -> &'static str {
        match op {
            BinaryOp::Add => "+",
            BinaryOp::Subtract => "-",
            BinaryOp::Multiply => "*",
            BinaryOp::Divide => "/",
            BinaryOp::Remainder => "%",
            BinaryOp::BitAnd => "&",
            BinaryOp::BitOr => "|",
            BinaryOp::BitXor => "^",
            BinaryOp::ShiftLeft => "<<<",
            BinaryOp::ShiftRight => ">>>",
            BinaryOp::Power => "**",
            _ => "?",
        }
    }

    pub(in crate::check) fn untyped_number_info(
        expr: &Expr,
    ) -> (bool, Option<(u128, bool)>, String) {
        match &expr.kind {
            ExprKind::Integer(val, None) => (false, Some((*val, false)), val.to_string()),
            ExprKind::WideInteger(digits) => (
                false,
                None,
                crate::numeric::wide_radix_to_decimal(digits).unwrap_or_else(|| digits.to_string()),
            ),
            ExprKind::Float(text, None) => (true, None, text.clone()),
            ExprKind::Unary(UnaryOp::Negate, inner) => {
                let (is_flt, int_info, text) = Self::untyped_number_info(inner);
                let flipped = int_info.map(|(v, neg)| (v, !neg));
                (is_flt, flipped, format!("-{text}"))
            }
            ExprKind::Unary(UnaryOp::Plus, inner) => {
                let (is_flt, int_info, text) = Self::untyped_number_info(inner);
                (is_flt, int_info, format!("+{text}"))
            }
            ExprKind::Unary(_, inner) => {
                let (_, _, text) = Self::untyped_number_info(inner);
                (false, None, format!("~{text}"))
            }
            _ => (false, None, String::new()),
        }
    }

    pub(in crate::check) fn check_oei_literal(
        &mut self,
        expr: &Expr,
        hint: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let resolved_hint = self.inference.resolve(hint);
        let (is_flt, int_info, _) = Self::untyped_number_info(expr);
        if !is_flt
            && let Some((val, neg)) = int_info
            && matches!(resolved_hint, Type::Infer(_))
            && let Some(float_class) = self.classes.class_id("Float")
            && self
                .constraints
                .iter()
                .any(|c| c.class == float_class && self.inference.resolve(&c.ty) == resolved_hint)
        {
            let float = TypedExpr {
                kind: TypedExprKind::GenericFloat(val.to_string()),
                ty: resolved_hint.clone(),
                span: expr.span,
            };
            let kind = if neg {
                TypedExprKind::Unary(UnaryOp::Negate, Box::new(float))
            } else {
                float.kind
            };
            return self.finish_expression(
                kind,
                resolved_hint.clone(),
                Some(&resolved_hint),
                expr.span,
            );
        }
        self.expression(expr, Some(&resolved_hint))
    }

    pub(in crate::check) fn build_oei_call(
        &mut self,
        resolved: polymorph::ResolvedOperator,
        operands: Vec<(TypedExpr, bool)>,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        self.constraints.extend(resolved.constraints);
        let callee = TypedExpr {
            kind: if resolved.type_args.is_empty() {
                TypedExprKind::Function(FunctionRef::User(resolved.function))
            } else {
                TypedExprKind::GenericFunction(resolved.function, resolved.type_args)
            },
            ty: resolved.call_signature,
            span,
        };
        let mut args: Vec<TypedExpr> = operands
            .into_iter()
            .map(|(op_expr, stripped)| {
                let op_span = op_expr.span;
                if stripped {
                    let inner_ty = self.reference_operand(&op_expr.ty).unwrap();
                    TypedExpr {
                        kind: TypedExprKind::Borrow(
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Dereference(Box::new(op_expr)),
                                ty: inner_ty.clone(),
                                span: op_span,
                            }),
                            false,
                        ),
                        ty: Type::Reference(Box::new(inner_ty), false),
                        span: op_span,
                    }
                } else {
                    let op_ty = self.inference.resolve(&op_expr.ty);
                    TypedExpr {
                        kind: TypedExprKind::Borrow(Box::new(op_expr), false),
                        ty: Type::Reference(Box::new(op_ty), false),
                        span: op_span,
                    }
                }
            })
            .collect();
        self.temporary_borrows(&callee, &mut args, &resolved.output_ty, span)?;
        let out_ty = self.inference.resolve(&resolved.output_ty);
        let is_fixed_or_rat_scalar_oei = if args.len() == 2
            && let (Type::Reference(a0, false), Type::Reference(a1, false)) =
                (&args[0].ty, &args[1].ty)
        {
            let t0 = self.inference.resolve(a0);
            let t1 = self.inference.resolve(a1);
            match &out_ty {
                Type::FixedPoint(bits, _) => matches!(
                    (&t0, &t1),
                    (Type::FixedPoint(b, _), Type::Integer(ib, true))
                        | (Type::Integer(ib, true), Type::FixedPoint(b, _))
                        if *b == *bits && *ib == *bits
                ),
                Type::Rational(bits) => matches!(
                    (&t0, &t1),
                    (Type::Rational(b), Type::Integer(ib, true))
                        | (Type::Integer(ib, true), Type::Rational(b))
                        if *b == *bits && *ib == *bits
                ),
                _ => false,
            }
        } else {
            false
        };
        let call_kind = TypedExprKind::Call(Box::new(callee), args);
        if self.checked_arithmetic && is_fixed_or_rat_scalar_oei {
            Ok(Self::checked_kind(call_kind, &out_ty, span))
        } else {
            Ok((call_kind, out_ty))
        }
    }

    pub(in crate::check) fn attach_oei_fallback_help(
        &self,
        mut diag: Diagnostic,
        class_id: usize,
        left_ty: &Type,
        right_ty: &Type,
    ) -> Diagnostic {
        if matches!(diag.code, "E1003" | "E1005") && diag.help.is_none() {
            let class_name = self.classes.declared_name(class_id);
            let headers = self
                .classes
                .matching_oei_headers_for_help(class_id, left_ty, right_ty, self.names);
            if !headers.is_empty() {
                diag = diag.with_help(format!(
                    "available {class_name} operator instances include {}; operator instances do not implicitly convert element types",
                    headers.join(", ")
                ));
            }
        }
        diag
    }

    pub(in crate::check) fn binary_expression_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        outer_soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let ExprKind::Binary(operator, _, _) = &expression.kind else {
            unreachable!("binary expressions only")
        };
        if *operator != BinaryOp::Pipe && !self.in_a40_tree && !self.in_a40_trial {
            return self.try_operator_with_a40_soft(expression, expected, true, outer_soft);
        }
        if *operator != BinaryOp::Pipe && self.in_a40_trial {
            let (expr, _sibling_strip) =
                self.a40_binary_inner(expression, expected, false, outer_soft)?;
            return Ok(expr);
        }
        self.binary_expression_today_with_soft(expression, expected, outer_soft)
    }

    pub(in crate::check) fn binary_expression_today_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        outer_soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let ExprKind::Binary(operator, left_ast, right_ast) = &expression.kind else {
            unreachable!("binary expressions only")
        };
        if matches!(operator, BinaryOp::ShiftLeft | BinaryOp::ShiftRight) {
            let mark = self.begin_watermark();
            let normal_res =
                self.binary_expression_same_type_with_soft(expression, expected, outer_soft);
            let failed_shift_same_type = match &normal_res {
                Err(e) => matches!(e.code, "E1003" | "E1005" | "E1009"),
                Ok(_) => {
                    self.recovered.len() > mark.recovered_len
                        && self.recovered[mark.recovered_len..]
                            .iter()
                            .any(|e| matches!(e.code, "E1003" | "E1005" | "E1009"))
                }
            };
            let dead_ref = normal_res.is_ok()
                && self.recovered.len() == mark.recovered_len
                && self.has_dead_ref_constraint(mark.constraints_len);
            if !failed_shift_same_type && !dead_ref {
                self.commit_watermark(mark);
                return normal_res;
            }
            self.rollback_watermark(mark);

            let flex_mark = self.begin_watermark();
            let saved_recovering = flex_mark.recovering;
            self.recovering = false;
            self.inference.set_quiet(true);
            let flex_res = (|| -> Result<TypedExpr, Diagnostic> {
                let resolved_expected = expected.map(|ty| self.inference.resolve(ty));
                let left = self.expression(left_ast, resolved_expected.as_ref())?;
                let marked = self.operand_results(right_ast);
                let right_res = self.expression(right_ast, None);
                self.operand.truncate(marked);
                let right = right_res?;
                let result = self.validate_flexible_shift_types(
                    &left.ty,
                    &right.ty,
                    left.span,
                    right.span,
                    expression.span,
                )?;
                self.finish_binary_with_soft(
                    *operator,
                    left,
                    right,
                    result,
                    resolved_expected.as_ref(),
                    outer_soft,
                    expression.span,
                )
            })();
            if let Ok(flex_expr) = flex_res
                && self.recovered.len() == flex_mark.recovered_len
                && !self.has_dead_ref_constraint(flex_mark.constraints_len)
                && !self.has_unsatisfied_trial_constraint(flex_mark.constraints_len)
            {
                self.recovering = saved_recovering;
                self.commit_watermark(flex_mark);
                return Ok(flex_expr);
            }
            self.rollback_watermark(flex_mark);
        }
        self.binary_expression_same_type_with_soft(expression, expected, outer_soft)
    }

    pub(in crate::check) fn binary_expression_same_type_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        outer_soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let ExprKind::Binary(operator, left, right) = &expression.kind else {
            unreachable!("binary expressions only")
        };
        let expected = expected.map(|ty| self.inference.resolve(ty));
        let expected = expected.as_ref();
        let oei_class = Self::is_oei_binary_op(*operator)
            .then(|| {
                self.classes
                    .class_id(polymorph::binary_class(*operator))
                    .unwrap()
            })
            .filter(|&cid| self.classes.has_oei(cid));

        if *operator == BinaryOp::Pipe {
            return self.binary_pipe_expression(
                left,
                right,
                expected,
                false,
                outer_soft,
                expression.span,
            );
        }
        let (left, right) = if let Some(cid) = oei_class {
            let hint = expected;
            let op_sym = Self::binary_op_symbol(*operator);
            let both_untyped =
                Self::untyped_numeric_tree(left) && Self::untyped_numeric_tree(right);
            let left_has_float = both_untyped && Self::tree_has_float_literal(left);
            let right_has_float = both_untyped && Self::tree_has_float_literal(right);
            if left_has_float {
                self.soft_hint_class = Some(cid);
                let left = self.expression(left, hint)?;
                let sib = self.sibling_hint(&left.ty, hint);
                let marked = self.operand_results(right);
                self.soft_hint_class = Some(cid);
                let right = self.expression(right, sib);
                self.operand.truncate(marked);
                (left, right?)
            } else if right_has_float {
                self.soft_hint_class = Some(cid);
                let marked = self.operand_results(right);
                let right_res = self.expression(right, hint);
                self.operand.truncate(marked);
                let right = right_res?;
                let sib = self.sibling_hint(&right.ty, hint);
                self.soft_hint_class = Some(cid);
                let left = self.expression(left, sib)?;
                (left, right)
            } else if Self::untyped_number(left) && !Self::untyped_number(right) {
                self.soft_hint_class = Some(cid);
                let right = self.expression(right, hint)?;
                let right_ty = self.inference.resolve(&right.ty);
                let (is_flt, int_info, lit_text) = Self::untyped_number_info(left);
                let lit_hint = self.classes.operator_literal_hint(
                    cid,
                    op_sym,
                    &right_ty,
                    true,
                    is_flt,
                    int_info,
                    &lit_text,
                    &mut self.inference,
                    &self.constraints,
                    &self.types,
                    self.names,
                    expression.span,
                )?;
                let left = if let Some(lh) = lit_hint {
                    self.check_oei_literal(left, &lh)?
                } else {
                    let fallback = self.sibling_hint(&right.ty, hint);
                    let was_rec = std::mem::replace(&mut self.recovering, false);
                    let res = self.expression(left, fallback);
                    self.recovering = was_rec;
                    match res {
                        Ok(l) => l,
                        Err(err) => {
                            let err =
                                self.attach_oei_fallback_help(err, cid, &Type::Error, &right_ty);
                            if self.recovering {
                                self.recover_expression(err, left.span)?
                            } else {
                                return Err(err);
                            }
                        }
                    }
                };
                (left, right)
            } else if !Self::untyped_number(left) && Self::untyped_number(right) {
                self.soft_hint_class = Some(cid);
                let left = self.expression(left, hint)?;
                let left_ty = self.inference.resolve(&left.ty);
                let (is_flt, int_info, lit_text) = Self::untyped_number_info(right);
                let lit_hint = self.classes.operator_literal_hint(
                    cid,
                    op_sym,
                    &left_ty,
                    false,
                    is_flt,
                    int_info,
                    &lit_text,
                    &mut self.inference,
                    &self.constraints,
                    &self.types,
                    self.names,
                    expression.span,
                )?;
                let right = if let Some(rh) = lit_hint {
                    self.check_oei_literal(right, &rh)?
                } else {
                    let fallback = self.sibling_hint(&left.ty, hint);
                    let marked = self.operand_results(right);
                    let was_rec = std::mem::replace(&mut self.recovering, false);
                    let res = self.expression(right, fallback);
                    self.recovering = was_rec;
                    self.operand.truncate(marked);
                    match res {
                        Ok(r) => r,
                        Err(err) => {
                            let err =
                                self.attach_oei_fallback_help(err, cid, &left_ty, &Type::Error);
                            if self.recovering {
                                self.recover_expression(err, right.span)?
                            } else {
                                return Err(err);
                            }
                        }
                    }
                };
                (left, right)
            } else if Self::untyped_numeric_tree(left) && !Self::untyped_numeric_tree(right) {
                self.soft_hint_class = Some(cid);
                let marked = self.operand_results(right);
                let right_res = self.expression(right, hint);
                self.operand.truncate(marked);
                let right = right_res?;
                let sib = self.sibling_hint(&right.ty, hint);
                self.soft_hint_class = Some(cid);
                let left = self.expression(left, sib)?;
                (left, right)
            } else {
                self.soft_hint_class = Some(cid);
                let left = self.expression(left, hint)?;
                let sib = self.sibling_hint(&left.ty, hint);
                let marked = self.operand_results(right);
                self.soft_hint_class = Some(cid);
                let right = self.expression(right, sib);
                self.operand.truncate(marked);
                (left, right?)
            }
        } else {
            let hint = expected.filter(|_| {
                !matches!(
                    operator,
                    BinaryOp::Equal
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual
                        | BinaryOp::And
                        | BinaryOp::Or
                )
            });
            let both_untyped =
                Self::untyped_numeric_tree(left) && Self::untyped_numeric_tree(right);
            let left_has_float = both_untyped && Self::tree_has_float_literal(left);
            let right_has_float = both_untyped && Self::tree_has_float_literal(right);
            if left_has_float {
                let left = self.expression(left, hint)?;
                let expected = self.sibling_hint(&left.ty, hint);
                let marked = self.operand_results(right);
                let right = self.expression(right, expected);
                self.operand.truncate(marked);
                (left, right?)
            } else if right_has_float
                || (Self::untyped_number(left) && !Self::untyped_number(right))
                || (Self::untyped_numeric_tree(left) && !Self::untyped_numeric_tree(right))
            {
                // The number takes the right operand's type: it is injected, never widened.
                let right = self.expression(right, hint)?;
                let expected = self.sibling_hint(&right.ty, hint);
                (self.expression(left, expected)?, right)
            } else {
                let left = self.expression(left, hint)?;
                let expected = self.sibling_hint(&left.ty, hint);
                // A25: the operand that takes its sibling's type is no place where a subset union
                // is widened (it would move), nor is a branch, an arm or a block result that is
                // its value.
                let marked = self.operand_results(right);
                let right = self.expression(right, expected);
                self.operand.truncate(marked);
                (left, right?)
            }
        };

        if let Some(cid) = oei_class
            && !left.ty.contains_error()
            && !right.ty.contains_error()
        {
            let left_ty = self.inference.resolve(&left.ty);
            let right_ty = self.inference.resolve(&right.ty);
            // Step (b): same-type instance head matches -> existing path.
            let classes = self.classes;
            let types = self.types;
            let same_type_matches = self.unifies_respecting_constraints(&right_ty, &left_ty)
                && self
                    .inference
                    .unifies(&right_ty, &left_ty, &types, |trial| {
                        let t = trial.resolve(&left_ty);
                        classes.has_same_type_operator_head(cid, &t, &types)
                    });
            if !same_type_matches {
                // Step (c): query unified operator table when at least one side has a named non-builtin head
                // and neither side is an unresolved non-literal inference variable.
                let left_known = !matches!(left_ty, Type::Infer(_))
                    || self.inference.is_numeric_literal(&left_ty);
                let right_known = !matches!(right_ty, Type::Infer(_))
                    || self.inference.is_numeric_literal(&right_ty);
                if (polymorph::Classes::can_dispatch_oei(&left_ty, self.names)
                    || polymorph::Classes::can_dispatch_oei(&right_ty, self.names))
                    && left_known
                    && right_known
                    && let Some(resolved) = self.classes.resolve_operator(
                        cid,
                        Self::binary_op_symbol(*operator),
                        &left_ty,
                        Some(&right_ty),
                        &mut self.inference,
                        &self.constraints,
                        &self.types,
                        self.names,
                        expression.span,
                    )?
                {
                    let (call_kind, out_ty) = self.build_oei_call(
                        resolved,
                        vec![(left, false), (right, false)],
                        expression.span,
                    )?;
                    return self.finish_expression_with_soft(
                        call_kind,
                        out_ty,
                        expected,
                        outer_soft,
                        expression.span,
                    );
                }
                // Step (d): fallback to same-type path + attach OEI candidate hints on E1003/E1005.
                let mut left_ty = left_ty;
                let mut right_ty = right_ty;
                if !self.unifies_respecting_constraints(&right_ty, &left_ty) {
                    if let Some(def) = self.inference.numeric_default(&left_ty) {
                        let _ = self.same(&left_ty, &def, left.span);
                        left_ty = def;
                    }
                    if let Some(def) = self.inference.numeric_default(&right_ty) {
                        let _ = self.same(&right_ty, &def, right.span);
                        right_ty = def;
                    }
                }
                let result = self
                    .binary_type(*operator, &left, &right, expression.span)
                    .map_err(|err| self.attach_oei_fallback_help(err, cid, &left_ty, &right_ty))?;
                return self.finish_binary_with_soft(
                    *operator,
                    left,
                    right,
                    result,
                    expected,
                    outer_soft,
                    expression.span,
                );
            }
        }

        let result = if *operator == BinaryOp::Pipe {
            let signature = self.call_signature(&right.ty, 1, right.span);
            let (parameters, result) = self.recover_signature(signature, 1, right.span)?;
            let spellings = self.data_channel_spellings(&right);
            self.same(&left.ty, &parameters[0], left.span)
                .map_err(|mut error| {
                    Self::name_builtin(&right, spellings, &mut error);
                    error
                })?;
            self.solve_families(false)?;
            result
        } else {
            self.binary_type(*operator, &left, &right, expression.span)?
        };
        self.finish_binary_with_soft(
            *operator,
            left,
            right,
            result,
            expected,
            outer_soft,
            expression.span,
        )
    }

    /// The typed node of a checked binary expression: a pipe may borrow its
    /// temporary or become `!` for `x |> not`, and `@checked` marks arithmetic.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn finish_binary_with_soft(
        &mut self,
        operator: BinaryOp,
        mut left: TypedExpr,
        right: TypedExpr,
        result: Type,
        expected: Option<&Type>,
        soft: Option<usize>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        if operator == BinaryOp::Pipe {
            if self.pipe_needs_call_rewrite(&right) {
                let TypedExprKind::Call(callee, mut call_args) = right.kind else {
                    unreachable!("pipe rewrite checked")
                };
                let left_span = left.span;
                let (binding_val, last_arg) = match left.kind {
                    TypedExprKind::Borrow(inner, false) if !inner.is_place() => {
                        let inner_ty = self.inference.resolve(&inner.ty);
                        let local = self.index_generated_local(
                            TEMP_PIPE_LEFT_PREFIX,
                            inner_ty.clone(),
                            Span::default(),
                        );
                        let local_expr = TypedExpr {
                            kind: TypedExprKind::Local(local.id),
                            ty: inner_ty,
                            span: left_span,
                        };
                        let borrow = TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(local_expr), false),
                            ty: left.ty,
                            span: left_span,
                        };
                        ((local, *inner), borrow)
                    }
                    _ => {
                        let left_ty = self.inference.resolve(&left.ty);
                        let local = self.index_generated_local(
                            TEMP_PIPE_LEFT_PREFIX,
                            left_ty.clone(),
                            Span::default(),
                        );
                        let local_expr = TypedExpr {
                            kind: TypedExprKind::Local(local.id),
                            ty: left_ty,
                            span: left_span,
                        };
                        ((local, left), local_expr)
                    }
                };
                call_args.push(last_arg);
                self.temporary_borrows(&callee, &mut call_args, &result, span)?;
                let call = TypedExpr {
                    kind: TypedExprKind::Call(callee, call_args),
                    ty: result.clone(),
                    span,
                };
                let kind = TypedExprKind::Block {
                    bindings: vec![binding_val],
                    result: Box::new(call),
                };
                return self.finish_expression_with_soft(kind, result, expected, soft, span);
            }
            self.temporary_borrows(&right, std::slice::from_mut(&mut left), &result, span)?;
        }
        let kind = match &right.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if operator == BinaryOp::Pipe && instance.builtin == Builtin::Not =>
            {
                TypedExprKind::Unary(UnaryOp::Not, Box::new(left))
            }
            _ => TypedExprKind::Binary(operator, Box::new(left), Box::new(right)),
        };
        let (kind, result) = if self.checked_arithmetic
            && (matches!(
                operator,
                BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Power
            ) || (operator == BinaryOp::Divide
                && (result.is_fixed_point() || result.is_rational()))
                || (operator == BinaryOp::Remainder && result.is_rational()))
        {
            Self::checked_kind(kind, &result, span)
        } else {
            (kind, result)
        };
        self.finish_expression_with_soft(kind, result, expected, soft, span)
    }

    pub(in crate::check) fn value_expression_with_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
        mut_spine: bool,
    ) -> Result<TypedExpr, Diagnostic> {
        let expected = expected.map(|ty| self.inference.resolve(ty));
        let expected = expected.as_ref();
        let literal_expected = match (soft, expected) {
            (Some(cid), Some(exp))
                if self.classes.head_in_oei_lro(cid, exp)
                    && !exp.is_float()
                    && !exp.is_integer()
                    && !exp.is_fixed_point()
                    && !exp.is_rational()
                    && !self.is_bigint(exp) =>
            {
                None
            }
            _ => expected,
        };
        let case = match &expression.kind {
            ExprKind::Field(..) => self.case_reference(expression)?,
            _ => None,
        };
        // `Module.name` names a module function or a qualified builtin such
        // as `Routine.go` before any class method.
        let namespace = if case.is_none() && matches!(expression.kind, ExprKind::Field(..)) {
            self.namespace_value(expression)?
        } else {
            None
        };
        let method = if namespace.is_some() || case.is_some() {
            None
        } else {
            self.classes
                .method(expression, self.module, self.names, |name| {
                    self.has_value_binding(name)
                })?
        };
        let resolved = if namespace.is_some() {
            namespace
        } else {
            method
                .map(|(class, method)| self.method(class, method, expression.span))
                .transpose()?
        };
        if let Some((kind, ty)) = resolved {
            return self.finish_expression_with_soft(kind, ty, expected, soft, expression.span);
        }
        let (kind, ty) = match &expression.kind {
            ExprKind::Hole(name) => {
                return Err(self.typed_hole(name.as_ref(), expected, expression.span));
            }
            ExprKind::Integer(value, suffix) => self.integer(
                *value,
                suffix.as_deref(),
                literal_expected,
                false,
                expression.span,
            )?,
            ExprKind::WideInteger(digits) => {
                self.wide_integer(digits, literal_expected, false, expression.span)?
            }
            ExprKind::Float(value, suffix) => {
                if let Some(Type::Rational(bits)) = suffix
                    .as_deref()
                    .and_then(crate::numeric::primitive)
                    .or_else(|| {
                        if suffix.is_none() {
                            literal_expected.filter(|ty| ty.is_rational()).cloned()
                        } else {
                            None
                        }
                    })
                {
                    let pair =
                        crate::numeric::rational_literal(value, bits, false, expression.span)?;
                    (
                        TypedExprKind::Rational(Box::new(pair)),
                        Type::Rational(bits),
                    )
                } else if let Some(Type::FixedPoint(bits, scale)) =
                    suffix.as_deref().and_then(crate::numeric::primitive)
                {
                    let Type::Length(s) = *scale else {
                        unreachable!("fixed-point literal suffix carries concrete scale")
                    };
                    (
                        TypedExprKind::Int(crate::numeric::fixed_point_literal(
                            value,
                            bits,
                            s,
                            false,
                            expression.span,
                        )?),
                        Type::FixedPoint(bits, scale),
                    )
                } else if suffix.is_none()
                    && let Some(ty @ Type::FixedPoint(bits, scale)) = literal_expected
                {
                    let kind = match **scale {
                        Type::Length(s) => TypedExprKind::Int(crate::numeric::fixed_point_literal(
                            value,
                            *bits,
                            s,
                            false,
                            expression.span,
                        )?),
                        _ => TypedExprKind::GenericFloat(value.clone()),
                    };
                    (kind, ty.clone())
                } else if suffix.is_none() && literal_expected.is_none_or(polymorph::is_unknown) {
                    let is_fresh = literal_expected.is_none();
                    let ty = literal_expected
                        .cloned()
                        .unwrap_or_else(|| self.inference.fresh());
                    if !self.has_fixed_raw_family(&ty) {
                        self.require("Float", ty.clone(), expression.span)?;
                        if is_fresh {
                            self.inference.float_literal_default(&ty);
                            self.float_literals.push(expression.span);
                        } else {
                            self.inference.default_numeric(&ty, Type::F64);
                        }
                    }
                    (TypedExprKind::GenericFloat(value.clone()), ty)
                } else {
                    let ty = suffix
                        .as_deref()
                        .and_then(crate::numeric::primitive)
                        .or_else(|| literal_expected.filter(|ty| ty.is_float()).cloned())
                        .unwrap_or(Type::F64);
                    if !ty.is_float() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FloatLiteralType,
                            "a floating-point literal needs a binary or decimal floating-point type",
                            expression.span,
                        ));
                    }
                    (
                        TypedExprKind::Float(crate::numeric::float_literal(
                            value,
                            &ty,
                            expression.span,
                        )?),
                        ty,
                    )
                }
            }
            ExprKind::String(text) => (
                TypedExprKind::String(text.clone()),
                match text {
                    StringLiteral::Utf16(_) => Type::String,
                    StringLiteral::Utf8(_) => Type::Utf8String,
                },
            ),
            ExprKind::ByteString(bytes) => {
                if let Some(Type::FixedArray(element, length)) =
                    expected.map(|ty| self.inference.resolve(ty))
                {
                    let elements: Vec<Expr> = bytes
                        .iter()
                        .map(|byte| Expr {
                            kind: ExprKind::Integer(u128::from(*byte), Some("i8u".into())),
                            span: expression.span,
                            depth: 1,
                        })
                        .collect();
                    self.fixed_array_literal(&elements, *element, *length, expression.span)?
                } else {
                    (
                        TypedExprKind::ByteString(bytes.clone()),
                        Type::Array(Box::new(Type::Integer(8, false))),
                    )
                }
            }
            ExprKind::Bool(value) => (TypedExprKind::Bool(*value), Type::Bool),
            ExprKind::Unit => (TypedExprKind::Unit, Type::Unit),
            // The body of a generated `dyn` instance method has the method's result type (A14).
            ExprKind::DynDispatch { slot, slots } => {
                let ty = expected.cloned().ok_or_else(|| {
                    Diagnostic::of(
                        DiagnosticKind::DynDispatchResultType,
                        "a dyn dispatch needs the method's result type",
                        expression.span,
                    )
                })?;
                (
                    TypedExprKind::DynDispatch {
                        slot: *slot,
                        slots: *slots,
                    },
                    ty,
                )
            }
            ExprKind::Interpolated(interpolation) => {
                return self.interpolation(interpolation, expression.span, expected);
            }
            ExprKind::Tuple(values) => {
                let types = match expected {
                    Some(Type::Tuple(types)) if types.len() == values.len() => Some(types),
                    _ => None,
                };
                let unknown = expected.filter(|ty| matches!(ty, Type::Error));
                let values = values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        self.expression(value, types.map(|types| &types[index]).or(unknown))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = Type::Tuple(values.iter().map(|value| value.ty.clone()).collect());
                validate_size(&ty, &self.types, expression.span)?;
                (TypedExprKind::Tuple(values), ty)
            }
            ExprKind::Range { .. } => {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeAsValue,
                    "a range is an enumerable expression for 'for...in', not a stored value",
                    expression.span,
                ));
            }
            ExprKind::While { .. }
            | ExprKind::WhileLet(..)
            | ExprKind::For { .. }
            | ExprKind::Match { .. }
            | ExprKind::IfLet(..) => unreachable!("control expressions use their own checker"),
            ExprKind::Name(name) => self.name(name)?,
            ExprKind::TypeFunction(variable, name) => self.type_function(variable, name)?,
            ExprKind::TypeApply(callee, type_args) => {
                return self.type_apply_expression(
                    callee,
                    type_args,
                    expected,
                    soft,
                    expression.span,
                );
            }
            ExprKind::QualifiedFunction(name) => self.qualified_function(name)?,
            ExprKind::Computation(..) => unreachable!("computations expand before type checking"),
            ExprKind::BigInt(_)
            | ExprKind::Checked(_)
            | ExprKind::Try(_)
            | ExprKind::Unary(UnaryOp::Plus, _) => {
                return self.spec_expression(expression, expected);
            }
            ExprKind::Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, ExprKind::BigInt(_)) =>
            {
                return self.spec_expression(expression, expected);
            }
            ExprKind::Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, ExprKind::WideInteger(_)) =>
            {
                let ExprKind::WideInteger(digits) = &operand.kind else {
                    unreachable!()
                };
                self.wide_integer(digits, literal_expected, true, expression.span)?
            }
            ExprKind::Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, ExprKind::Integer(..)) =>
            {
                let ExprKind::Integer(value, suffix) = &operand.kind else {
                    unreachable!()
                };
                self.integer(
                    *value,
                    suffix.as_deref(),
                    literal_expected,
                    true,
                    expression.span,
                )?
            }
            ExprKind::Unary(operator, operand) => {
                if !self.in_a40_tree && !self.in_a40_trial {
                    return self.try_operator_with_a40_soft(expression, expected, false, soft);
                }
                if self.in_a40_trial {
                    let (expr, _sibling_strip) =
                        self.a40_unary_inner(expression, expected, false, soft)?;
                    return Ok(expr);
                }
                return self.unary_expression_today_with_soft(
                    *operator,
                    operand,
                    expected,
                    soft,
                    expression.span,
                );
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(condition, Some(&Type::Bool))?;
                let expected_is_infer =
                    expected.is_some_and(|ty| matches!(self.inference.resolve(ty), Type::Infer(_)));
                let else_has_float_group = Self::untyped_numeric_tree(then_branch)
                    && !Self::tree_has_float_literal(then_branch)
                    && Self::branch_is_untyped_numeric(else_branch)
                    && Self::branch_has_float_literal(else_branch);
                if (expected.is_none()
                    && Self::untyped_numeric_tree(then_branch)
                    && !Self::branch_is_untyped_numeric(else_branch))
                    || ((expected.is_none() || expected_is_infer) && else_has_float_group)
                {
                    self.soft_hint_class = soft;
                    let else_expected = if else_has_float_group { expected } else { None };
                    let else_branch = self.expression(else_branch, else_expected)?;
                    let (then_branch, ty) = if self.can_guide_numeric(&else_branch.ty) {
                        let branch_expected = self.sibling_hint(&else_branch.ty, else_expected);
                        let then_branch = self.expression(then_branch, branch_expected)?;
                        let ty = else_branch.ty.clone();
                        (then_branch, ty)
                    } else {
                        let then_branch = self.expression(then_branch, else_expected)?;
                        self.same(&else_branch.ty, &then_branch.ty, else_branch.span)?;
                        let ty = then_branch.ty.clone();
                        (then_branch, ty)
                    };
                    (
                        TypedExprKind::If {
                            condition: Box::new(condition),
                            then_branch: Box::new(then_branch),
                            else_branch: Box::new(else_branch),
                        },
                        ty,
                    )
                } else {
                    self.soft_hint_class = soft;
                    let then_branch = self.expression(then_branch, expected)?;
                    let branch_expected = self.sibling_hint(&then_branch.ty, expected);
                    let else_branch = self.expression(else_branch, branch_expected)?;
                    let ty = then_branch.ty.clone();
                    (
                        TypedExprKind::If {
                            condition: Box::new(condition),
                            then_branch: Box::new(then_branch),
                            else_branch: Box::new(else_branch),
                        },
                        ty,
                    )
                }
            }
            ExprKind::Record { name, fields } => {
                self.record_literal(name, fields, expected, expression.span)?
            }
            ExprKind::RecordUpdate { base, fields } => {
                self.record_update(base, fields, expression.span)?
            }
            ExprKind::Char(value) => (TypedExprKind::Int(u128::from(*value)), Type::Char),
            ExprKind::Utf8Char(value) => (TypedExprKind::Int(u128::from(*value)), Type::Utf8Char),
            ExprKind::Slice {
                value,
                range,
                mutable,
            } => {
                let is_mut = mutable.unwrap_or(false);
                let inner_exp = if soft.is_some() { None } else { expected };
                let (checked, _absorbed) = self.slice_expr(
                    value,
                    range,
                    is_mut,
                    expression.span,
                    IndexBorrowCover::Direct {
                        mutable: is_mut,
                        borrow_span: expression.span,
                        operand_span: Span {
                            start: value.span.start,
                            end: expression.span.end,
                            source: expression.span.source,
                        },
                        notation: Notation::Keyword,
                    },
                    inner_exp,
                )?;
                if soft.is_some() {
                    return self.finish_expression_with_soft(
                        checked.kind,
                        checked.ty,
                        expected,
                        soft,
                        expression.span,
                    );
                }
                return Ok(checked);
            }
            ExprKind::MultiIndex {
                value,
                keys,
                borrow,
            } => {
                let cover = match borrow {
                    Some(mutable) => IndexBorrowCover::Direct {
                        mutable: *mutable,
                        borrow_span: expression.span,
                        operand_span: Span {
                            start: value.span.start,
                            end: expression.span.end,
                            source: expression.span.source,
                        },
                        notation: Notation::Keyword,
                    },
                    None => IndexBorrowCover::Uncovered,
                };
                let inner_exp = if soft.is_some() { None } else { expected };
                let (expr, _absorbed) =
                    self.multi_index(expression.span, value, keys, cover, inner_exp)?;
                if soft.is_some() {
                    return self.finish_expression_with_soft(
                        expr.kind,
                        expr.ty,
                        expected,
                        soft,
                        expression.span,
                    );
                }
                return Ok(expr);
            }
            ExprKind::FromEnd(_) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::FromEndOutsideIndex,
                    "'^' counts from the end only at the start of an index or a slice bound, as in 'xs[^0]' or 'ref xs[1..^1]'",
                    expression.span,
                ));
            }
            ExprKind::Return(value) => {
                let target = match &self.return_scope {
                    ReturnScope::Target(ty) => ty.clone(),
                    ReturnScope::OutsideFunction => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::JumpOutsideLoop,
                            "return can only be used inside a function or lambda body",
                            expression.span,
                        ));
                    }
                    ReturnScope::ComputationBoundary => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::JumpOutsideLoop,
                            "return cannot cross a computation expression boundary; use the builder's 'return' statement at computation level or wrap in a lambda",
                            expression.span,
                        ));
                    }
                    ReturnScope::TryFinally => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::JumpOutsideLoop,
                            "return cannot leave a 'try' block that has a 'finally' clause; record the result and return after 'try'",
                            expression.span,
                        ));
                    }
                };
                let returned = match value {
                    Some(value) => self.expression(value, Some(&target))?,
                    None => {
                        self.same(&Type::Unit, &target, expression.span)?;
                        TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: Type::Unit,
                            span: expression.span,
                        }
                    }
                };
                let ty = self.inference.fresh_diverging();
                return self.finish_expression_with_soft(
                    TypedExprKind::Return(Box::new(returned)),
                    ty,
                    expected,
                    soft,
                    expression.span,
                );
            }
            ExprKind::Break | ExprKind::Continue => {
                let breaking = matches!(expression.kind, ExprKind::Break);
                if self.normal_loop_depth == 0 {
                    let keyword = if breaking { "break" } else { "continue" };
                    return Err(Diagnostic::of(
                        DiagnosticKind::JumpOutsideLoop,
                        format!(
                            "{keyword} can only target an enclosing for or while loop in the same function, tzroutine, or computation; return a value across boundaries"
                        ),
                        expression.span,
                    ));
                }
                (
                    if breaking {
                        TypedExprKind::Break
                    } else {
                        TypedExprKind::Continue
                    },
                    Type::Unit,
                )
            }
            ExprKind::Array(values) | ExprKind::List(values) => {
                let list = matches!(expression.kind, ExprKind::List(_));
                // A16: a literal is a fixed-length array only where one is expected.
                if !list
                    && let Some(Type::FixedArray(element, length)) =
                        expected.map(|ty| self.inference.resolve(ty))
                {
                    let (kind, ty) =
                        self.fixed_array_literal(values, *element, *length, expression.span)?;
                    return self.finish_expression(kind, ty, expected, expression.span);
                }
                let mut element_type = match (list, expected) {
                    (false, Some(Type::Array(element))) | (true, Some(Type::List(element))) => {
                        Some((**element).clone())
                    }
                    (_, Some(Type::Error)) => Some(Type::Error),
                    _ => None,
                };
                let mut checked = Vec::with_capacity(values.len());
                let elem_is_infer = element_type
                    .as_ref()
                    .is_some_and(|ty| matches!(self.inference.resolve(ty), Type::Infer(_)));
                let first_typed = if element_type.is_none() {
                    values
                        .iter()
                        .position(|v| !Self::untyped_numeric_tree(v))
                        .filter(|&i| i > 0)
                } else {
                    None
                };
                let first_float =
                    if first_typed.is_none() && (element_type.is_none() || elem_is_infer) {
                        values
                            .iter()
                            .take_while(|v| Self::untyped_numeric_tree(v))
                            .position(Self::tree_has_float_literal)
                            .filter(|&i| i > 0)
                    } else {
                        None
                    };
                if let Some(idx) = first_typed.or(first_float) {
                    let lead_expected = if first_float.is_some() {
                        element_type.as_ref()
                    } else {
                        None
                    };
                    let first_val = self.expression(&values[idx], lead_expected)?;
                    if self.can_guide_numeric(&first_val.ty) {
                        element_type = self.sibling_hint(&first_val.ty, lead_expected).cloned();
                        for value in &values[..idx] {
                            let value = self.expression(value, element_type.as_ref())?;
                            if !element_type.as_ref().is_some_and(Type::contains_error) {
                                element_type =
                                    self.sibling_hint(&value.ty, element_type.as_ref()).cloned();
                            }
                            checked.push(value);
                        }
                        checked.push(first_val);
                    } else {
                        for value in &values[..idx] {
                            let value = self.expression(value, element_type.as_ref())?;
                            if !element_type.as_ref().is_some_and(Type::contains_error) {
                                element_type =
                                    self.sibling_hint(&value.ty, element_type.as_ref()).cloned();
                            }
                            checked.push(value);
                        }
                        if let Some(ref elem_ty) = element_type
                            && !elem_ty.contains_error()
                        {
                            self.same(&first_val.ty, elem_ty, first_val.span)?;
                        }
                        checked.push(first_val);
                    }
                    for value in &values[idx + 1..] {
                        let value = self.expression(value, element_type.as_ref())?;
                        if !element_type.as_ref().is_some_and(Type::contains_error) {
                            element_type =
                                self.sibling_hint(&value.ty, element_type.as_ref()).cloned();
                        }
                        checked.push(value);
                    }
                } else {
                    for value in values {
                        let value = self.expression(value, element_type.as_ref())?;
                        if !element_type.as_ref().is_some_and(Type::contains_error) {
                            element_type =
                                self.sibling_hint(&value.ty, element_type.as_ref()).cloned();
                        }
                        checked.push(value);
                    }
                }
                let element = element_type.ok_or_else(|| {
                    Diagnostic::of(
                        DiagnosticKind::EmptyListNeedsAnnotation,
                        if list {
                            "an empty list needs a type annotation, for example '[|i64|]'"
                        } else {
                            "an empty array needs a type annotation, for example '[i64]'"
                        },
                        expression.span,
                    )
                })?;
                let (kind, ty) = if list {
                    (TypedExprKind::List(checked), Type::List(Box::new(element)))
                } else {
                    (
                        TypedExprKind::Array(checked),
                        Type::Array(Box::new(element)),
                    )
                };
                validate_size(&ty, &self.types, expression.span)?;
                (kind, ty)
            }
            ExprKind::NewArray(annotation, length, initializer)
            | ExprKind::NewList(annotation, length, initializer) => {
                let ty = self.annotation(annotation)?;
                validate_size(&ty, &self.types, expression.span)?;
                let (Type::Array(element) | Type::List(element)) = &ty else {
                    if matches!(ty, Type::FixedArray(..)) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::NewOnFixedArray,
                            "'new' creates a heap array or list; use 'FixedArray.init initializer' with an expected type '[T; N]' to create a fixed-length array value",
                            expression.span,
                        ));
                    }
                    if ty.contains_error() {
                        return Ok(TypedExpr::error(expression.span));
                    }
                    unreachable!("the parser requires a collection type after 'new'")
                };
                let length = self.index_operand(length)?;
                let initializer_type = Type::function(vec![Type::I64], (**element).clone());
                if matches!(initializer.kind, ExprKind::Lambda(..)) {
                    self.scoped_callback_lambda = true;
                }
                let init_res = self.expression(initializer, Some(&initializer_type));
                self.scoped_callback_lambda = false;
                let initializer = init_res?;
                let kind = if matches!(ty, Type::List(_)) {
                    TypedExprKind::NewList(Box::new(length), Box::new(initializer))
                } else {
                    TypedExprKind::NewArray(Box::new(length), Box::new(initializer))
                };
                (kind, ty)
            }
            ExprKind::NewLiteral(literal) => {
                let literal = self.expression(literal, expected)?;
                let ty = literal.ty.clone();
                if matches!(self.inference.resolve(&ty), Type::FixedArray(..)) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NewOnFixedArray,
                        "'new' creates a heap array or list; remove 'new' to create a fixed-length array value",
                        expression.span,
                    ));
                }
                (TypedExprKind::NewLiteral(Box::new(literal)), ty)
            }
            ExprKind::Field(..) if case.is_some() => {
                let (union_id, case_id) = case.unwrap();
                self.note_case_path(expression, union_id, case_id);
                self.case_value(union_id, case_id)
            }
            ExprKind::Field(value, field)
                if self
                    .value_path(value)
                    .is_some_and(|name| self.is_namespace(&name)) =>
            {
                let module = self.value_path(value).unwrap();
                let spelled = namespace_display(&module);
                let mut member = false;
                let message = if self.names.module_path(self.module, &spelled).is_none()
                    && self.names.namespace_path(self.module, &spelled).is_some()
                {
                    format!(
                        "'{spelled}' is a namespace; write '::' between a namespace and the names in it, as in '{spelled}::{}'",
                        field.text
                    )
                } else {
                    let whole = Span {
                        start: value.span.start,
                        end: field.span.end,
                        source: field.span.source,
                    };
                    if let Some(renamed) = self.renamed_std_function(&spelled, field, whole) {
                        // Recovery checks the new name with the module as written (`IO`,
                        // `std::IO`, `Dir`, `std::Dir`), so that one analysis finds every old
                        // name. The new name is the same function, so the function stays
                        // unpoisoned and `finish` reports its other errors (E18 D1, KS03).
                        if !self.recovering {
                            return Err(renamed);
                        }
                        let replaced = Expr {
                            kind: ExprKind::Field(
                                value.clone(),
                                Ident {
                                    text: renamed.fixes[0].edits[0].text.clone(),
                                    span: field.span,
                                    provenance: field.provenance,
                                },
                            ),
                            span: expression.span,
                            depth: expression.depth,
                        };
                        self.recovered.push(renamed);
                        return self
                            .value_expression_with_soft(&replaced, expected, soft, mut_spine);
                    }
                    if let Some((removed, replacement)) = self.names.removed_written(
                        self.module,
                        &spelled,
                        &field.text,
                        whole,
                        &|name| self.takes_bare_module(name),
                    ) {
                        // Recovery checks the name that replaced it, so that one analysis finds
                        // every use of the old names and `tsuzuri fix` moves a program in a round.
                        // The replacement is a whole expression of its own type, so the function
                        // stays unpoisoned and `finish` reports its other errors (E18 D1).
                        let Some((module, member)) = replacement
                            .as_deref()
                            .and_then(|text| text.rsplit_once('.'))
                            .filter(|_| self.recovering)
                        else {
                            return Err(removed);
                        };
                        let replaced = Expr {
                            kind: ExprKind::Field(
                                Box::new(Expr {
                                    kind: ExprKind::Name(Ident {
                                        text: module.to_owned(),
                                        span: value.span,
                                        provenance: field.provenance,
                                    }),
                                    span: value.span,
                                    depth: value.depth,
                                }),
                                Ident {
                                    text: member.to_owned(),
                                    span: field.span,
                                    provenance: field.provenance,
                                },
                            ),
                            span: expression.span,
                            depth: expression.depth,
                        };
                        self.recovered.push(removed);
                        return self
                            .value_expression_with_soft(&replaced, expected, soft, mut_spine);
                    }
                    member = true;
                    let mut message = format!(
                        "module '{spelled}' has no function or union case '{}'",
                        field.text
                    );
                    if let Some(suggested) = self
                        .names
                        .namespace_spelling(self.module, &format!("{spelled}.{}", field.text))
                    {
                        message.push_str(&format!(
                            "; join namespaces and modules with '::', as in '{suggested}'"
                        ));
                    }
                    message
                };
                let unknown =
                    Diagnostic::of(DiagnosticKind::UnknownModuleMember, message, field.span);
                return Err(if member {
                    let unknown = find::with_function_suggestions(
                        unknown,
                        &field.text,
                        field.span,
                        &self.member_pool(&spelled),
                    );
                    match self.names.excluded_cfg_help(
                        self.module,
                        &format!("{spelled}.{}", field.text),
                        false,
                    ) {
                        Some((help, declared)) => {
                            let mut unknown = unknown;
                            unknown.fixes.clear();
                            unknown.with_help(help).related(
                                RelatedRole::DeclaredHere,
                                "declared here",
                                declared,
                            )
                        }
                        None => unknown,
                    }
                } else {
                    unknown
                });
            }
            ExprKind::Field(value, field) => {
                self.field_access(value, field, mut_spine, expression.span)?
            }
            ExprKind::OptionalField(value, field) => {
                self.optional_field_expression(value, field, expression.span)?
            }
            ExprKind::OptionalIndex(value, index) => {
                self.optional_index_expression(value, index, expression.span)?
            }
            ExprKind::OptionalPostfixAt(key, container) => {
                self.optional_postfix_at_expression(key, container, expression.span)?
            }
            ExprKind::OptionalPipe(value, body) => {
                self.optional_pipe_expression(value, body, expression.span)?
            }
            ExprKind::Index(value, index) | ExprKind::PostfixAt(index, value) => {
                let inner_exp = if soft.is_some() { None } else { expected };
                let (expr, _absorbed) = self.index_access_with_spine(
                    expression.span,
                    value,
                    index,
                    IndexBorrowCover::Uncovered,
                    inner_exp,
                    mut_spine,
                    matches!(expression.kind, ExprKind::PostfixAt(..)),
                )?;
                if soft.is_some() {
                    return self.finish_expression_with_soft(
                        expr.kind,
                        expr.ty,
                        expected,
                        soft,
                        expression.span,
                    );
                }
                return Ok(expr);
            }
            ExprKind::Borrow(value, mutable, notation) => {
                if matches!(
                    value.kind,
                    ExprKind::Index(..)
                        | ExprKind::PostfixAt(..)
                        | ExprKind::MultiIndex { borrow: None, .. }
                ) {
                    let inner_exp = if soft.is_some() { None } else { expected };
                    let (checked, _absorbed) = self.borrow_index_expression(
                        expression.span,
                        value,
                        *mutable,
                        *notation,
                        inner_exp,
                        false,
                    )?;
                    if soft.is_some() {
                        return self.finish_expression_with_soft(
                            checked.kind,
                            checked.ty,
                            expected,
                            soft,
                            expression.span,
                        );
                    }
                    return Ok(checked);
                }
                let value = match notation {
                    Notation::Symbol => {
                        let hint = match expected {
                            Some(reference) if reference.is_view() => None,
                            Some(reference @ Type::Reference(_, expected_mutable))
                                if mutable == expected_mutable =>
                            {
                                reference.dereferenced()
                            }
                            Some(Type::Error) => Some(Type::Error),
                            _ => None,
                        };
                        if *mutable {
                            self.in_mut_place_spine = self.read_conventions;
                        }
                        let value = self.expression(value, hint.as_ref())?;
                        // The text before the operand holds the `&`, also when parentheses around
                        // the borrow widen the expression's span: `(&r)`.
                        let operator = Span {
                            start: expression.span.start,
                            end: value.span.start.max(expression.span.start),
                            source: expression.span.source,
                        };
                        self.symbolic_borrows.push((value.ty.clone(), operator));
                        value
                    }
                    Notation::Keyword => {
                        if *mutable {
                            self.in_mut_place_spine = self.read_conventions;
                        }
                        let value = self.expression(value, None)?;
                        if matches!(value.ty, Type::Infer(_)) {
                            self.undecided_borrows.push((value.ty.clone(), value.span));
                        }
                        Self::reborrow_operand(value)
                    }
                };
                if *mutable {
                    Self::require_mutable_reference(&value)?;
                    Self::reject_packed_mutable_borrow(&value, &self.types)?;
                    Self::exclusive_borrow(value, expected)?
                } else {
                    if !value.is_place()
                        && constants::constant_id(&value)
                            .is_none_or(|id| !self.names.constants.contains(&id))
                    {
                        self.explicit_rvalue_borrows.push((
                            expression.span.source,
                            expression.span.start,
                            expression.span.end,
                        ));
                    }
                    let ty = Type::Reference(Box::new(value.ty.clone()), false);
                    (TypedExprKind::Borrow(Box::new(value), false), ty)
                }
            }
            ExprKind::Dereference(value, notation) => {
                let value = self.expression(value, None)?;
                if value.ty.contains_error() {
                    return Ok(TypedExpr::error(expression.span));
                }
                let Some(ty) = value.ty.dereferenced() else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::DerefNonReference,
                        match notation {
                            Notation::Symbol => "dereference requires a reference",
                            Notation::Keyword => "'deref' requires a reference",
                        },
                        value.span,
                    ));
                };
                (TypedExprKind::Dereference(Box::new(value)), ty)
            }
            ExprKind::Assign(place, value) => {
                if let ExprKind::Tuple(elements) = &place.kind {
                    return self.tuple_assign(elements, value, expression.span, expected, soft);
                }
                let Some(target) = self.check_assign_target(place, expression.span)? else {
                    return Ok(TypedExpr::error(expression.span));
                };
                match target {
                    CheckedAssignTarget::Place(place) => {
                        let value = self.expression(value, Some(&place.ty))?;
                        (TypedExprKind::Assign(place, Box::new(value)), Type::Unit)
                    }
                    CheckedAssignTarget::IndexMut(target) => {
                        let CheckedIndexMutTarget {
                            span,
                            raw_target,
                            key,
                            resolved,
                            key_first,
                        } = *target;
                        self.constraints.extend(resolved.constraints.clone());
                        let rhs = self.expression(value, Some(&resolved.output_ty))?;
                        return self.finish_assign_index_mut(
                            span, raw_target, key, resolved, rhs, expected, key_first,
                        );
                    }
                }
            }
            ExprKind::CompoundAssign {
                op,
                op_span,
                target,
                value,
            } => {
                return self.compound_assign(
                    expression.span,
                    *op,
                    *op_span,
                    target,
                    value,
                    expected,
                    soft,
                );
            }
            ExprKind::Cast(value, ty) => {
                if newtype::type_expr_contains_refinement(ty, self.module, self.names) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::RefinementUnproven,
                        "cannot cast directly to a refinement type '{ v: T | P }'; cast to the underlying type and bind it with a refinement type annotation or validate it with 'try_make'",
                        ty.span,
                    ));
                }
                let target_ty = self.annotation(ty)?;
                let literal_hint = match &target_ty {
                    Type::Record(id, _)
                        if matches!(
                            value.kind,
                            ExprKind::Integer(_, None)
                                | ExprKind::WideInteger(_)
                                | ExprKind::Unary(UnaryOp::Negate | UnaryOp::Plus, _)
                        ) =>
                    {
                        self.types.records[*id]
                            .packed
                            .as_ref()
                            .map(PackedLayout::backing_type)
                    }
                    _ => None,
                };
                let mut value = self.expression(value, literal_hint.as_ref())?;
                if value.ty.contains_error() || target_ty.contains_error() {
                    return Ok(TypedExpr::error(expression.span));
                }
                value.ty = self.inference.resolve(&value.ty);
                let target_ty = self.inference.resolve(&target_ty);
                if let Type::Record(id, _) = &target_ty
                    && let Some(packed) = &self.types.records[*id].packed
                {
                    if value.ty != target_ty {
                        let backing = packed.backing_type();
                        self.same(&value.ty, &backing, value.span)?;
                        value.ty = self.inference.resolve(&value.ty);
                    }
                    (TypedExprKind::Cast(Box::new(value)), target_ty)
                } else if let Type::Record(id, _) = &value.ty
                    && let Some(packed) = &self.types.records[*id].packed
                {
                    if target_ty != value.ty {
                        let backing = packed.backing_type();
                        self.same(&target_ty, &backing, expression.span)?;
                    }
                    (TypedExprKind::Cast(Box::new(value)), target_ty)
                } else {
                    self.require("Numeric", value.ty.clone(), expression.span)?;
                    self.require("Numeric", target_ty.clone(), expression.span)?;
                    (TypedExprKind::Cast(Box::new(value)), target_ty)
                }
            }
            ExprKind::Binary(..)
            | ExprKind::Lambda(..)
            | ExprKind::Routine(_)
            | ExprKind::Select(_)
            | ExprKind::Call(..)
            | ExprKind::ComputationBoundary(_)
            | ExprKind::ArenaCyclic(_)
            | ExprKind::Block { .. } => unreachable!("composed expressions use their own checker"),
        };
        self.finish_expression_with_soft(kind, ty, expected, soft, expression.span)
    }

    pub(in crate::check) fn take_compound_meta(&mut self) -> CompoundOwnershipMeta {
        CompoundOwnershipMeta {
            assigns: std::mem::take(&mut self.compound_assigns)
                .into_iter()
                .collect(),
            calls: std::mem::take(&mut self.compound_calls)
                .into_iter()
                .collect(),
            blocks: std::mem::take(&mut self.compound_blocks)
                .into_iter()
                .collect(),
            element_helps: std::mem::take(&mut self.compound_element_helps)
                .into_iter()
                .collect(),
            chained_window_helps: std::mem::take(&mut self.chained_window_helps)
                .into_iter()
                .collect(),
            explicit_rvalue_borrows: std::mem::take(&mut self.explicit_rvalue_borrows)
                .into_iter()
                .collect(),
            arena_bracket_writes: std::mem::take(&mut self.arena_bracket_writes)
                .into_iter()
                .collect(),
            scoped_exclusive_lambdas: std::mem::take(&mut self.scoped_exclusive_lambdas)
                .into_iter()
                .collect(),
            exclusive_capture_borrows: std::mem::take(&mut self.exclusive_capture_borrows)
                .into_iter()
                .collect(),
            tuple_assign_arms: std::mem::take(&mut self.tuple_assign_arms)
                .into_iter()
                .collect(),
            local_refinements: std::mem::take(&mut self.local_refinements),
        }
    }

    pub(in crate::check) fn render_range_key(range: &crate::syntax::RangeKey) -> String {
        let start = range
            .start
            .as_deref()
            .map(Self::render_chain_expr)
            .unwrap_or_default();
        let end = range
            .end
            .as_deref()
            .map(Self::render_chain_expr)
            .unwrap_or_default();
        if let Some(step) = &range.step {
            let op2 = if range.ends.end_closed { ".." } else { "..<" };
            format!("{start}..{}{op2}{end}", Self::render_chain_expr(step))
        } else {
            let op = match (range.ends.start_open, range.ends.end_closed) {
                (false, true) => "..",
                (false, false) => "..<",
                (true, true) => "<..",
                (true, false) => "<..<",
            };
            format!("{start}{op}{end}")
        }
    }

    pub(in crate::check) fn render_index_component(comp: &crate::syntax::IndexComponent) -> String {
        match comp {
            crate::syntax::IndexComponent::Expr(e) => Self::render_chain_expr(e),
            crate::syntax::IndexComponent::Range(r) => Self::render_range_key(r),
            crate::syntax::IndexComponent::Whole(_) => "..".to_owned(),
        }
    }

    pub(in crate::check) fn render_chain_expr(expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Name(id) => id.text.clone(),
            ExprKind::Integer(v, None) => v.to_string(),
            ExprKind::Integer(v, Some(suf)) => format!("{v}{suf:?}").to_lowercase(),
            ExprKind::FromEnd(inner) => format!("^{}", Self::render_chain_expr(inner)),
            ExprKind::Field(base, field) => {
                format!("{}.{}", Self::render_chain_expr(base), field.text)
            }
            ExprKind::Dereference(inner, Notation::Keyword) => {
                format!("deref {}", Self::render_chain_expr(inner))
            }
            ExprKind::Dereference(inner, Notation::Symbol) => {
                format!("*{}", Self::render_chain_expr(inner))
            }
            ExprKind::Array(items) => {
                let parts: Vec<String> = items.iter().map(Self::render_chain_expr).collect();
                format!("[{}]", parts.join(", "))
            }
            ExprKind::Index(base, idx) => {
                format!(
                    "{}[{}]",
                    Self::render_chain_expr(base),
                    Self::render_chain_expr(idx)
                )
            }
            ExprKind::PostfixAt(key, container) => {
                format!(
                    "{}@[{}]",
                    Self::render_chain_expr(key),
                    Self::render_chain_expr(container)
                )
            }
            ExprKind::Slice { value, range, .. } => {
                format!(
                    "{}[{}]",
                    Self::render_chain_expr(value),
                    Self::render_range_key(range)
                )
            }
            ExprKind::MultiIndex { value, keys, .. } => {
                let parts: Vec<String> = keys.iter().map(Self::render_index_component).collect();
                format!("{}[{}]", Self::render_chain_expr(value), parts.join(", "))
            }
            ExprKind::Call(callee, args) => {
                let mut parts = vec![Self::render_chain_expr(callee)];
                parts.extend(args.iter().map(Self::render_chain_expr));
                parts.join(" ")
            }
            _ => "...".to_owned(),
        }
    }

    pub(in crate::check) fn is_std_slice_axis_array(&mut self, ty: &Type) -> bool {
        let resolved = self.inference.resolve(ty);
        let Type::Array(elem) = resolved else {
            return false;
        };
        let elem_res = self.inference.resolve(&elem);
        self.std_slice_union("Axis")
            .is_some_and(|id| matches!(elem_res, Type::Union(uid, _) if uid == id))
    }

    pub(in crate::check) fn is_std_tensor_family(&mut self, ty: &Type) -> bool {
        matches!(
            self.inference.resolve(ty),
            Type::Record(rec_id, _)
                if self.types.records[rec_id].origin == ModuleOrigin::Std
                    && matches!(
                        self.types.records[rec_id].name.as_str(),
                        "Tensor.Tensor" | "Tensor.View" | "Tensor.Mut"
                    )
        )
    }

    pub(in crate::check) fn is_tensor_or_fancy_selector_key(&mut self, key_ty: &Type) -> bool {
        let resolved = self.inference.resolve(key_ty);
        if self.is_std_tensor_family(&resolved) {
            return true;
        }
        if let Type::Array(inner) = resolved {
            let inner_res = self.inference.resolve(&inner);
            if self.is_std_tensor_family(&inner_res) || matches!(inner_res, Type::Array(_)) {
                return true;
            }
        }
        false
    }

    pub(in crate::check) fn has_builtin_element_projection(&self, place: &TypedExpr) -> bool {
        let mut cur = place;
        loop {
            match &cur.kind {
                TypedExprKind::Index(base, _) => {
                    if matches!(base.ty, Type::List(_) | Type::Vec(_))
                        || (!self.read_conventions
                            && matches!(base.ty, Type::Array(_) | Type::FixedArray(..)))
                    {
                        return true;
                    }
                    cur = base;
                }
                TypedExprKind::Field(base, _) => cur = base,
                _ => return false,
            }
        }
    }

    /// NC20: whether `ty` is any built-in type (including non-arithmetic built-ins like `bool`,
    /// tuples, arrays, functions, etc.), which lowers through the built-in `p = p op e` path.
    pub(crate) fn is_any_builtin_type(ty: &Type) -> bool {
        !matches!(
            ty,
            Type::Record(..)
                | Type::Union(..)
                | Type::Handle(..)
                | Type::Variable(_)
                | Type::Reference(..)
                | Type::Infer(_)
                | Type::Error
        )
    }

    /// NC20: whether `ty` has built-in arithmetic (`+`/`-`/`*`/`/`/`%` on at least one operator:
    /// integers, floats/decimals, numeric SIMD vectors excluding bool masks, `string`, `utf8string`).
    pub(crate) fn is_compound_builtin_arithmetic_type(ty: &Type) -> bool {
        match ty {
            Type::Integer(..)
            | Type::Binary(..)
            | Type::Decimal(..)
            | Type::FixedPoint(..)
            | Type::String
            | Type::Utf8String => true,
            Type::Simd(vector) => vector.kind != crate::simd::SimdKind::Mask,
            _ => false,
        }
    }

    /// D23: whether `ty` has a built-in element-level compound-assignment path for `op`.
    /// Bitwise/shift compound assignment covers scalar integers and non-float SIMD vectors
    /// (including SIMD masks); arithmetic compound assignment retains NC20's set.
    pub(crate) fn is_compound_builtin_type(op: BinaryOp, ty: &Type) -> bool {
        if matches!(
            op,
            BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
                | BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
        ) {
            matches!(ty, Type::Integer(..))
                || matches!(ty, Type::Simd(vector) if vector.kind != crate::simd::SimdKind::Float)
        } else {
            Self::is_compound_builtin_arithmetic_type(ty)
        }
    }

    pub(in crate::check) fn compound_target_name(expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Name(ident) => Some(ident.text.clone()),
            ExprKind::Field(base, field) => Some(format!(
                "{}.{}",
                Self::compound_target_name(base)?,
                field.text
            )),
            ExprKind::Index(base, _)
            | ExprKind::PostfixAt(_, base)
            | ExprKind::Slice { value: base, .. }
            | ExprKind::MultiIndex { value: base, .. } => Self::compound_target_name(base),
            ExprKind::Dereference(inner, _) => Self::compound_target_name(inner),
            _ => None,
        }
    }

    pub(in crate::check) fn is_simple_compound_place_index(expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(_) | TypedExprKind::Int(_) => true,
            TypedExprKind::SaturatingIndex(inner)
            | TypedExprKind::FromEnd { offset: inner, .. } => {
                Self::is_simple_compound_place_index(inner)
            }
            _ => false,
        }
    }

    fn is_simple_compound_ref(&self, expr: &TypedExpr) -> bool {
        matches!(expr.kind, TypedExprKind::Local(_))
            || (matches!(expr.kind, TypedExprKind::UnionPayload { .. })
                && self.is_owned_immutable_maybe_place(expr))
    }

    pub(in crate::check) fn is_simple_compound_place(&self, place: &TypedExpr) -> bool {
        match &place.kind {
            TypedExprKind::Local(_) => true,
            TypedExprKind::Dereference(inner) => self.is_simple_compound_ref(inner),
            TypedExprKind::Field(base, _) => self.is_simple_compound_place(base),
            TypedExprKind::Index(base, idx) => {
                self.is_simple_compound_place(base) && Self::is_simple_compound_place_index(idx)
            }
            _ => false,
        }
    }

    pub(in crate::check) fn simple_compound_index_local(expr: &TypedExpr) -> Option<usize> {
        match &expr.kind {
            TypedExprKind::Local(id) => Some(*id),
            TypedExprKind::SaturatingIndex(inner)
            | TypedExprKind::FromEnd { offset: inner, .. } => {
                Self::simple_compound_index_local(inner)
            }
            _ => None,
        }
    }

    pub(in crate::check) fn expr_mutates_local(expr: &TypedExpr, target_local: usize) -> bool {
        let mut stack = vec![expr];
        while let Some(current) = stack.pop() {
            if let TypedExprKind::Assign(written, _) | TypedExprKind::Borrow(written, true) =
                &current.kind
                && Self::place_root_local(written) == Some(target_local)
            {
                return true;
            }
            let _ = current.try_for_each_child(&mut |child| {
                stack.push(child);
                Ok(())
            });
        }
        false
    }

    pub(in crate::check) fn place_has_mutated_simple_index(
        place: &TypedExpr,
        later: &[&TypedExpr],
    ) -> bool {
        if later.is_empty() {
            return false;
        }
        match &place.kind {
            TypedExprKind::Field(base, _) | TypedExprKind::Dereference(base) => {
                Self::place_has_mutated_simple_index(base, later)
            }
            TypedExprKind::Index(base, idx) => {
                Self::simple_compound_index_local(idx)
                    .is_some_and(|id| later.iter().any(|e| Self::expr_mutates_local(e, id)))
                    || Self::place_has_mutated_simple_index(base, later)
            }
            _ => false,
        }
    }

    fn bind_compound_index_expr(&mut self, idx: TypedExpr) -> (Local, TypedExpr, TypedExpr) {
        match idx.kind {
            TypedExprKind::SaturatingIndex(inner) => {
                let inner_span = inner.span;
                let inner_ty = self.inference.resolve(&inner.ty);
                let loc =
                    self.index_generated_local("$compound.idx.", inner_ty.clone(), inner_span);
                let id = loc.id;
                let replacement = TypedExpr {
                    kind: TypedExprKind::SaturatingIndex(Box::new(TypedExpr {
                        kind: TypedExprKind::Local(id),
                        ty: inner_ty,
                        span: inner_span,
                    })),
                    ty: idx.ty,
                    span: idx.span,
                };
                (loc, *inner, replacement)
            }
            TypedExprKind::FromEnd { offset, after } => {
                let off_span = offset.span;
                let off_ty = self.inference.resolve(&offset.ty);
                let loc = self.index_generated_local("$compound.idx.", off_ty.clone(), off_span);
                let id = loc.id;
                let replacement = TypedExpr {
                    kind: TypedExprKind::FromEnd {
                        offset: Box::new(TypedExpr {
                            kind: TypedExprKind::Local(id),
                            ty: off_ty,
                            span: off_span,
                        }),
                        after,
                    },
                    ty: idx.ty,
                    span: idx.span,
                };
                (loc, *offset, replacement)
            }
            _ => {
                let idx_span = idx.span;
                let idx_ty = self.inference.resolve(&idx.ty);
                let loc = self.index_generated_local("$compound.idx.", idx_ty.clone(), idx_span);
                let id = loc.id;
                let replacement = TypedExpr {
                    kind: TypedExprKind::Local(id),
                    ty: idx_ty,
                    span: idx_span,
                };
                (loc, idx, replacement)
            }
        }
    }

    /// `pinned`: a key that is bound behind this place redirects a reference that the place
    /// dereferences (G86, `key_redirects_place`). `later`: keys evaluated after `place` (G90).
    pub(in crate::check) fn hoist_compound_place(
        &mut self,
        place: TypedExpr,
        pinned: bool,
        later: &[&TypedExpr],
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        if !pinned
            && self.is_simple_compound_place(&place)
            && !Self::place_has_mutated_simple_index(&place, later)
        {
            return place;
        }
        let span = place.span;
        let ty = self.inference.resolve(&place.ty);
        match place.kind {
            TypedExprKind::Dereference(inner) => {
                let inner = *inner;
                let inner_span = inner.span;
                let inner_ty = self.inference.resolve(&inner.ty);
                let ref_expr = if pinned && Self::is_exclusive_local_ref_chain(&inner) {
                    self.pin_reference(inner, bindings)
                } else if self.is_simple_compound_ref(&inner) {
                    inner
                } else if inner.is_place() && matches!(inner_ty, Type::Reference(_, true)) {
                    self.reborrow_reference_to_local("$compound.ref.", inner, bindings)
                } else {
                    let loc =
                        self.index_generated_local("$compound.ref.", inner_ty.clone(), inner_span);
                    let id = loc.id;
                    bindings.push((loc, inner));
                    TypedExpr {
                        kind: TypedExprKind::Local(id),
                        ty: inner_ty,
                        span: inner_span,
                    }
                };
                TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(ref_expr)),
                    ty,
                    span,
                }
            }
            TypedExprKind::Field(base, field) => {
                let hoisted_base = self.hoist_compound_place(*base, pinned, later, bindings);
                TypedExpr {
                    kind: TypedExprKind::Field(Box::new(hoisted_base), field),
                    ty,
                    span,
                }
            }
            TypedExprKind::Index(base, idx) => {
                let idx = *idx;
                let pinned = pinned || Self::key_redirects_place(&idx, &base);
                let hoisted_base = {
                    let mut inner_later = later.to_vec();
                    inner_later.push(&idx);
                    self.hoist_compound_place(*base, pinned, &inner_later, bindings)
                };
                let mutated_later = Self::simple_compound_index_local(&idx)
                    .is_some_and(|id| later.iter().any(|e| Self::expr_mutates_local(e, id)));
                let hoisted_idx = if Self::is_simple_compound_place_index(&idx) && !mutated_later {
                    idx
                } else {
                    let (loc, bound_val, replacement) = self.bind_compound_index_expr(idx);
                    bindings.push((loc, bound_val));
                    replacement
                };
                TypedExpr {
                    kind: TypedExprKind::Index(Box::new(hoisted_base), Box::new(hoisted_idx)),
                    ty,
                    span,
                }
            }
            _ => place,
        }
    }

    /// G90: when the right side of `p op= rhs` redirects a reference or mutates a simple index
    /// local left in `hoisted_place`, pins/hoists only those remaining components in source order.
    fn hoist_compound_place_for_rhs(
        &mut self,
        place: TypedExpr,
        pin_ref: bool,
        rhs: &TypedExpr,
        cursor: &mut usize,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        let span = place.span;
        let ty = place.ty.clone();
        match place.kind {
            TypedExprKind::Dereference(inner) => {
                let inner = *inner;
                let already_generated = matches!(
                    &inner.kind,
                    TypedExprKind::Local(id)
                        if bindings.get(*cursor).is_some_and(|(loc, _)| loc.id == *id)
                );
                let ref_expr = if already_generated {
                    *cursor += 1;
                    inner
                } else if pin_ref && Self::is_exclusive_local_ref_chain(&inner) {
                    let mut tmp = Vec::with_capacity(1);
                    let pinned = self.pin_reference(inner, &mut tmp);
                    for item in tmp {
                        bindings.insert(*cursor, item);
                        *cursor += 1;
                    }
                    pinned
                } else {
                    inner
                };
                TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(ref_expr)),
                    ty,
                    span,
                }
            }
            TypedExprKind::Field(base, field) => {
                let hoisted_base =
                    self.hoist_compound_place_for_rhs(*base, pin_ref, rhs, cursor, bindings);
                TypedExpr {
                    kind: TypedExprKind::Field(Box::new(hoisted_base), field),
                    ty,
                    span,
                }
            }
            TypedExprKind::Index(base, idx) => {
                let hoisted_base =
                    self.hoist_compound_place_for_rhs(*base, pin_ref, rhs, cursor, bindings);
                let idx = *idx;
                let idx_local = Self::simple_compound_index_local(&idx);
                let already_generated = idx_local
                    .is_some_and(|id| bindings.get(*cursor).is_some_and(|(loc, _)| loc.id == id));
                let hoisted_idx = if already_generated {
                    *cursor += 1;
                    idx
                } else if idx_local.is_some_and(|id| Self::expr_mutates_local(rhs, id)) {
                    let (loc, bound_val, replacement) = self.bind_compound_index_expr(idx);
                    bindings.insert(*cursor, (loc, bound_val));
                    *cursor += 1;
                    replacement
                } else {
                    idx
                };
                TypedExpr {
                    kind: TypedExprKind::Index(Box::new(hoisted_base), Box::new(hoisted_idx)),
                    ty,
                    span,
                }
            }
            _ => place,
        }
    }

    pub(in crate::check) fn place_has_deref_or_index(expr: &TypedExpr) -> bool {
        let mut cur = expr;
        loop {
            match &cur.kind {
                TypedExprKind::Dereference(_) | TypedExprKind::Index(..) => return true,
                TypedExprKind::Field(inner, _) => cur = inner,
                _ => return false,
            }
        }
    }

    pub(in crate::check) fn place_root_local(expr: &TypedExpr) -> Option<usize> {
        let mut cur = expr;
        loop {
            match &cur.kind {
                TypedExprKind::Local(id) => return Some(*id),
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::Dereference(inner) => cur = inner,
                _ => return None,
            }
        }
    }

    pub(in crate::check) fn expr_mentions_local(expr: &TypedExpr, root: usize) -> bool {
        let mut stack = vec![expr];
        while let Some(cur) = stack.pop() {
            if matches!(cur.kind, TypedExprKind::Local(id) if id == root) {
                return true;
            }
            let _ = cur.try_for_each_child(&mut |child| {
                stack.push(child);
                Ok(())
            });
        }
        false
    }

    pub(in crate::check) fn compound_builtin_rhs(
        &mut self,
        op: BinaryOp,
        op_span: Span,
        left: TypedExpr,
        value_expr: &Expr,
    ) -> Result<TypedExpr, Diagnostic> {
        let place_ty = self.inference.resolve(&left.ty);
        let was_rec = std::mem::replace(&mut self.recovering, false);
        let trial_result = (|| -> Option<TypedExpr> {
            let mark = self.begin_watermark();
            let direct = (|| -> Result<TypedExpr, Diagnostic> {
                let sib = self.sibling_hint(&left.ty, None);
                let marked = self.operand_results(value_expr);
                let right_res = self.expression(value_expr, sib);
                self.operand.truncate(marked);
                let right = right_res?;
                let result = self.binary_type(op, &left, &right, op_span)?;
                self.finish_binary_with_soft(
                    op,
                    left.clone(),
                    right,
                    result,
                    Some(&place_ty),
                    None,
                    op_span,
                )
            })();
            let (is_e1003_or_e1005, is_e1009) = match direct {
                Ok(ok) if !self.has_dead_ref_constraint(mark.constraints_len) => {
                    self.commit_watermark(mark);
                    return Some(ok);
                }
                Err(ref e) => (matches!(e.code, "E1003" | "E1005"), e.code == "E1009"),
                Ok(_) => (false, false),
            };
            self.rollback_watermark(mark);

            if is_e1003_or_e1005 {
                let mark_a40 = self.begin_watermark();
                let a40_try = (|| -> Result<TypedExpr, Diagnostic> {
                    let prev_trial = std::mem::replace(&mut self.in_a40_trial, true);
                    let res = self.a40_check_operand(value_expr, Some(&left.ty), true, None);
                    self.in_a40_trial = prev_trial;
                    let (mut right, r_strip, _) = res?;
                    if r_strip {
                        let stripped = self.reference_operand(&right.ty).unwrap();
                        let direct_deref = !matches!(
                            (op, &stripped),
                            (BinaryOp::Add, Type::String | Type::Utf8String)
                        );
                        right = Self::wrap_stripped_operand(right, stripped, direct_deref);
                    }
                    let result = self.binary_type(op, &left, &right, op_span)?;
                    self.finish_binary_with_soft(
                        op,
                        left.clone(),
                        right,
                        result,
                        Some(&place_ty),
                        None,
                        op_span,
                    )
                })();
                if let Ok(ok) = a40_try
                    && !self.has_dead_ref_constraint(mark_a40.constraints_len)
                {
                    self.commit_watermark(mark_a40);
                    return Some(ok);
                }
                self.rollback_watermark(mark_a40);
            }

            if (is_e1003_or_e1005 || is_e1009)
                && matches!(op, BinaryOp::ShiftLeft | BinaryOp::ShiftRight)
            {
                let mark_shift = self.begin_watermark();
                self.inference.set_quiet(true);
                let shift_try = (|| -> Result<TypedExpr, Diagnostic> {
                    let prev_trial = std::mem::replace(&mut self.in_a40_trial, true);
                    let marked = self.operand_results(value_expr);
                    let res = self.a40_check_operand(value_expr, None, false, None);
                    self.operand.truncate(marked);
                    self.in_a40_trial = prev_trial;
                    let (mut right, mut r_strip, _) = res?;
                    let mut r_eff = if r_strip {
                        self.reference_operand(&right.ty).unwrap()
                    } else {
                        self.inference.resolve(&right.ty)
                    };
                    if !r_strip && let Some(sr) = self.reference_operand(&r_eff) {
                        r_strip = true;
                        r_eff = sr;
                    }
                    if r_strip {
                        right = Self::wrap_stripped_operand(right, r_eff.clone(), true);
                    }
                    let result = self.validate_flexible_shift_types(
                        &place_ty, &r_eff, left.span, right.span, op_span,
                    )?;
                    self.finish_binary_with_soft(
                        op,
                        left.clone(),
                        right,
                        result,
                        Some(&place_ty),
                        None,
                        op_span,
                    )
                })();
                if let Ok(ok) = shift_try
                    && !self.has_dead_ref_constraint(mark_shift.constraints_len)
                    && !self.has_unsatisfied_trial_constraint(mark_shift.constraints_len)
                {
                    self.commit_watermark(mark_shift);
                    return Some(ok);
                }
                self.rollback_watermark(mark_shift);
            }

            if is_e1003_or_e1005 && (place_ty.is_fixed_point() || place_ty.is_rational()) {
                let mark_oei = self.begin_watermark();
                let oei_try = (|| -> Result<Option<TypedExpr>, Diagnostic> {
                    let Some(cid) = Self::is_oei_binary_op(op)
                        .then(|| self.classes.class_id(polymorph::binary_class(op)).unwrap())
                        .filter(|&cid| self.classes.has_oei(cid))
                    else {
                        return Ok(None);
                    };
                    let right = self.expression(value_expr, None)?;
                    let mut r_strip = false;
                    let mut r_eff = self.inference.resolve(&right.ty);
                    if let Some(sr) = self.reference_operand(&r_eff) {
                        r_strip = true;
                        r_eff = sr;
                    }
                    let Some(resolved) = self.classes.resolve_operator(
                        cid,
                        Self::binary_op_symbol(op),
                        &place_ty,
                        Some(&r_eff),
                        &mut self.inference,
                        &self.constraints,
                        &self.types,
                        self.names,
                        op_span,
                    )?
                    else {
                        return Ok(None);
                    };
                    let (call_kind, out_ty) = self.build_oei_call(
                        resolved,
                        vec![(left.clone(), false), (right, r_strip)],
                        op_span,
                    )?;
                    let finished = self.finish_expression_with_soft(
                        call_kind,
                        out_ty,
                        Some(&place_ty),
                        None,
                        op_span,
                    )?;
                    Ok(Some(finished))
                })();
                if let Ok(Some(ok)) = oei_try {
                    self.commit_watermark(mark_oei);
                    return Some(ok);
                }
                self.rollback_watermark(mark_oei);
            }
            None
        })();
        self.recovering = was_rec;
        if let Some(ok) = trial_result {
            return Ok(ok);
        }

        let sib = self.sibling_hint(&left.ty, None);
        let marked = self.operand_results(value_expr);
        let right_res = self.expression(value_expr, sib);
        self.operand.truncate(marked);
        let right = right_res?;
        let result = self.binary_type(op, &left, &right, op_span)?;
        self.finish_binary_with_soft(op, left, right, result, Some(&place_ty), None, op_span)
    }

    pub(in crate::check) fn resolve_assign_op_with_rhs(
        &mut self,
        op: BinaryOp,
        op_span: Span,
        target_ty: &Type,
        value_expr: &Expr,
    ) -> Result<(polymorph::ResolvedAssignOp, TypedExpr, bool), Diagnostic> {
        let op_str = op.compound_symbol();
        let Some(class_name) = polymorph::assign_op_class(op) else {
            let shown_target = self.inference.resolve(target_ty).display_with(self.names);
            let mut diag = Diagnostic::of(
                DiagnosticKind::CompoundAssignUnsupportedTarget,
                format!("'{op_str}' on {shown_target} is not available"),
                op_span,
            );
            if let Some(bits_class) = self.classes.class_id("Bits")
                && self
                    .classes
                    .has_direct_candidate(bits_class, target_ty, &self.types)
            {
                diag = diag.with_help(format!("write 'x = x {} y'", Self::binary_op_symbol(op)));
            }
            return Err(diag);
        };
        let class_id = self.classes.class_id(class_name).expect("assign class");
        let rhs_is_lit = Self::untyped_number(value_expr);
        let (lit_is_flt, lit_int, lit_text) = if rhs_is_lit {
            Self::untyped_number_info(value_expr)
        } else {
            (false, None, String::new())
        };
        let hint = self.classes.assign_op_rhs_hint(
            class_id,
            op_str,
            target_ty,
            rhs_is_lit,
            lit_is_flt,
            lit_int,
            &lit_text,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            op_span,
        )?;

        let rhs = if let Some(ref h) = hint {
            let mark = self.begin_watermark();
            let hinted_res = if rhs_is_lit {
                self.check_oei_literal(value_expr, h)
            } else {
                self.expression(value_expr, Some(h))
            };
            match hinted_res {
                Ok(ok) if !self.has_dead_ref_constraint(mark.constraints_len) => {
                    self.commit_watermark(mark);
                    ok
                }
                Err(ref e) if matches!(e.code, "E1003" | "E1005") && !rhs_is_lit => {
                    self.rollback_watermark(mark);
                    let unhinted_mark = self.begin_watermark();
                    match self.expression(value_expr, None) {
                        Ok(unhinted) if self.reference_operand(&unhinted.ty).is_some() => {
                            self.commit_watermark(unhinted_mark);
                            unhinted
                        }
                        _ => {
                            self.rollback_watermark(unhinted_mark);
                            self.expression(value_expr, Some(h))?
                        }
                    }
                }
                Ok(_) => {
                    self.rollback_watermark(mark);
                    self.expression(value_expr, None)?
                }
                Err(_) => {
                    self.rollback_watermark(mark);
                    if rhs_is_lit {
                        self.check_oei_literal(value_expr, h)?
                    } else {
                        self.expression(value_expr, Some(h))?
                    }
                }
            }
        } else {
            self.expression(value_expr, None)?
        };
        if rhs.ty.contains_error() {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeMismatch,
                "type error",
                rhs.span,
            ));
        }

        if let Some(resolved) = self.classes.resolve_assign_op(
            class_id,
            target_ty,
            &rhs.ty,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            op_span,
        )? {
            return Ok((resolved, rhs, false));
        }

        if let Some(stripped_ty) = self.reference_operand(&rhs.ty)
            && let Some(resolved) = self.classes.resolve_assign_op(
                class_id,
                target_ty,
                &stripped_ty,
                &mut self.inference,
                &self.constraints,
                &self.types,
                self.names,
                op_span,
            )?
        {
            return Ok((resolved, rhs, true));
        }

        let shown_target = self.inference.resolve(target_ty).display_with(self.names);
        let rhs_for_diag = self
            .reference_operand(&rhs.ty)
            .unwrap_or_else(|| self.inference.resolve(&rhs.ty));
        let shown_rhs = rhs_for_diag.display_with(self.names);
        let help = if self.classes.has_operator_for_assign_help(
            op,
            target_ty,
            &rhs_for_diag,
            &mut self.inference,
            &self.types,
        ) {
            format!("write 'x = x {} y'", Self::binary_op_symbol(op))
        } else {
            format!("define an instance of {class_name}<{shown_target}, {shown_rhs}>")
        };
        Err(Diagnostic::of(
            DiagnosticKind::NoInstance,
            format!("no instance for {class_name}<{shown_target}, {shown_rhs}>"),
            op_span,
        )
        .with_help(help))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn compound_assign_non_builtin(
        &mut self,
        span: Span,
        op: BinaryOp,
        op_span: Span,
        target_expr: &Expr,
        place: TypedExpr,
        target_name: Option<String>,
        value_expr: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let op_str = op.compound_symbol();
        let resolved_target = self.inference.resolve(&place.ty);
        let (resolved, rhs, stripped) =
            match self.resolve_assign_op_with_rhs(op, op_span, &resolved_target, value_expr) {
                Ok(res) => res,
                Err(_) if self.recovering && place.ty.contains_error() => {
                    return Ok(TypedExpr::error(span));
                }
                Err(diag) => return Err(diag),
            };
        self.constraints.extend(resolved.constraints);

        let has_elem_step = self.has_builtin_element_projection(&place);
        let mut bindings = Vec::new();
        let target_arg = if let TypedExprKind::Dereference(inner) = &place.kind
            && matches!(inner.ty, Type::Reference(_, true))
        {
            let inner = (**inner).clone();
            let ref_expr = if Self::is_local_ref_chain(&inner) {
                inner
            } else {
                self.bind_mut_ref_arg("$compound.ref.", inner, &mut bindings)
            };
            Self::reborrow_mut_ref(ref_expr)
        } else {
            let hoisted = if Self::is_mut_target_simple_or_d9(&place) {
                place
            } else {
                let pinned = Self::key_redirects_place(&rhs, &place);
                self.hoist_index_mut_place(place, pinned, &mut bindings)
            };
            let h_span = hoisted.span;
            let h_ty = self.inference.resolve(&hoisted.ty);
            if has_elem_step {
                let shown = h_ty.display_with(self.names);
                self.compound_element_helps.push((
                    (h_span.source, h_span.start, h_span.end),
                    format!(
                        "'{op_str}' on {shown} borrows its target exclusively, which an element cannot be; keep the value in a 'let mut' local or a record field"
                    ),
                ));
            }
            TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(hoisted), true),
                ty: Type::Reference(Box::new(h_ty), true),
                span: h_span,
            }
        };

        let rhs_span = rhs.span;
        let rhs_arg = if stripped {
            let inner_ty = self.reference_operand(&rhs.ty).unwrap();
            TypedExpr {
                kind: TypedExprKind::Borrow(
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Dereference(Box::new(rhs)),
                        ty: inner_ty.clone(),
                        span: rhs_span,
                    }),
                    false,
                ),
                ty: Type::Reference(Box::new(inner_ty), false),
                span: rhs_span,
            }
        } else {
            let rhs_ty = self.inference.resolve(&rhs.ty);
            TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(rhs), false),
                ty: Type::Reference(Box::new(rhs_ty), false),
                span: rhs_span,
            }
        };

        let callee_kind = if resolved.type_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(resolved.function))
        } else {
            TypedExprKind::GenericFunction(resolved.function, resolved.type_args)
        };
        let callee = TypedExpr {
            kind: callee_kind,
            ty: resolved.call_signature,
            span,
        };
        let mut args = vec![rhs_arg, target_arg];
        self.temporary_borrows(&callee, &mut args, &Type::Unit, span)?;

        let final_target_ty = self.inference.resolve(&resolved_target);
        let overlap_help = if self.is_std_tensor_family(&final_target_ty) {
            "copy the right side first with 'Tensor.clone', bound with 'let'".to_owned()
        } else {
            "compute a copy of the right side into a 'let' binding first".to_owned()
        };
        self.compound_calls.push((
            (span.source, span.start, span.end),
            (op, target_expr.span, target_name, overlap_help),
        ));

        let call = TypedExprKind::Call(Box::new(callee), args);
        let kind = if bindings.is_empty() {
            call
        } else {
            TypedExprKind::Block {
                bindings,
                result: Box::new(TypedExpr {
                    kind: call,
                    ty: Type::Unit,
                    span,
                }),
            }
        };
        self.finish_expression_with_soft(kind, Type::Unit, expected, soft, span)
    }

    /// The local of the key of `t[k] op= e`, and its position among the hoisted parts of `t`.
    /// `k@[t] op= e` (A56) evaluates the key in front of those parts, and a key with effects
    /// in front of the target: there it is not a `$compound.key.` local, which the ownership
    /// pass guards against a target that is already borrowed.
    fn compound_key_local(
        &mut self,
        key_first: bool,
        key_pure: bool,
        bindings: &[(Local, TypedExpr)],
        key_ty: Type,
        key_span: Span,
    ) -> (Local, usize) {
        if key_first && (!bindings.is_empty() || !key_pure) {
            (self.index_generated_local("$at.key.", key_ty, key_span), 0)
        } else {
            (
                self.index_generated_local("$compound.key.", key_ty, key_span),
                bindings.len(),
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn compound_assign_indexed(
        &mut self,
        span: Span,
        op: BinaryOp,
        op_span: Span,
        target: &Expr,
        base_expr: &Expr,
        outer_brackets: &str,
        value_base: TypedExpr,
        chain_kind: ChainBaseKind,
        key: TypedExpr,
        value_expr: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
        key_first: bool,
    ) -> Result<TypedExpr, Diagnostic> {
        let op_str = op.compound_symbol();
        Self::require_mutable_reference(&value_base)?;
        let self_ty = self.inference.resolve(&value_base.ty);
        let base_name = Self::compound_target_name(base_expr);

        // §7 Window-key path (`IndexBorrowMut<Self, Key, Win>` + `AddAssign<Win, Rhs>`).
        if let Some(win_resolved) = self.classes.resolve_index_borrow_mut(
            &self_ty,
            &key.ty,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            target.span,
            key.span,
        )? {
            self.constraints.extend(win_resolved.constraints);
            let win_ty = self.inference.resolve(&win_resolved.output_ty);
            let (assign_resolved, rhs, stripped) =
                self.resolve_assign_op_with_rhs(op, op_span, &win_ty, value_expr)?;
            self.constraints.extend(assign_resolved.constraints);

            let mut bindings = Vec::new();
            let base_mut_arg = if let TypedExprKind::Dereference(inner) = &value_base.kind
                && matches!(inner.ty, Type::Reference(_, true))
            {
                let inner = (**inner).clone();
                let ref_expr = if Self::is_local_ref_chain(&inner) {
                    inner
                } else {
                    self.bind_mut_ref_arg("$compound.ref.", inner, &mut bindings)
                };
                Self::reborrow_mut_ref(ref_expr)
            } else {
                let hoisted = if Self::is_mut_target_simple_or_d9(&value_base) {
                    value_base
                } else {
                    let pinned = (!key_first && Self::key_redirects_place(&key, &value_base))
                        || Self::key_redirects_place(&rhs, &value_base);
                    self.hoist_index_mut_place(value_base, pinned, &mut bindings)
                };
                if chain_kind == ChainBaseKind::MutWindow {
                    let inner_text = Self::render_chain_expr(base_expr);
                    self.chained_window_helps.push((
                        (hoisted.span.source, hoisted.span.start, hoisted.span.end),
                        format!(
                            "bind the inner window first: 'let mut w = ref mut {inner_text}', then 'w{outer_brackets} {op_str} ...'"
                        ),
                    ));
                }
                let h_span = hoisted.span;
                let h_ty = self.inference.resolve(&hoisted.ty);
                if self.has_builtin_element_projection(&hoisted) {
                    let shown = h_ty.display_with(self.names);
                    self.compound_element_helps.push((
                        (h_span.source, h_span.start, h_span.end),
                        format!(
                            "'{op_str}' on {shown} borrows its target exclusively, which an element cannot be; keep the value in a 'let mut' local or a record field"
                        ),
                    ));
                }
                TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(hoisted), true),
                    ty: Type::Reference(Box::new(h_ty), true),
                    span: h_span,
                }
            };

            let key_span = key.span;
            let key_ty = self.inference.resolve(&key.ty);
            let key_pure = self.is_pure_index_key(&key, false);
            let (key_local, key_at) =
                self.compound_key_local(key_first, key_pure, &bindings, key_ty.clone(), key_span);
            let key_id = key_local.id;
            bindings.insert(key_at, (key_local, key));

            let rhs_span = rhs.span;
            let rhs_arg_for_call = if stripped {
                let inner_ty = self.reference_operand(&rhs.ty).unwrap();
                let ref_ty = Type::Reference(Box::new(inner_ty.clone()), false);
                let rhs_local =
                    self.index_generated_local("$compound.rhs.", ref_ty.clone(), rhs_span);
                let rhs_id = rhs_local.id;
                bindings.push((
                    rhs_local,
                    TypedExpr {
                        kind: TypedExprKind::Borrow(
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Dereference(Box::new(rhs)),
                                ty: inner_ty,
                                span: rhs_span,
                            }),
                            false,
                        ),
                        ty: ref_ty.clone(),
                        span: rhs_span,
                    },
                ));
                TypedExpr {
                    kind: TypedExprKind::Local(rhs_id),
                    ty: ref_ty,
                    span: rhs_span,
                }
            } else if rhs.is_place() {
                let rhs_val_ty = self.inference.resolve(&rhs.ty);
                let ref_ty = Type::Reference(Box::new(rhs_val_ty), false);
                let rhs_local =
                    self.index_generated_local("$compound.rhs.", ref_ty.clone(), rhs_span);
                let rhs_id = rhs_local.id;
                bindings.push((
                    rhs_local,
                    TypedExpr {
                        kind: TypedExprKind::Borrow(Box::new(rhs), false),
                        ty: ref_ty.clone(),
                        span: rhs_span,
                    },
                ));
                TypedExpr {
                    kind: TypedExprKind::Local(rhs_id),
                    ty: ref_ty,
                    span: rhs_span,
                }
            } else {
                let rhs_val_ty = self.inference.resolve(&rhs.ty);
                let rhs_local =
                    self.index_generated_local("$compound.rhs.", rhs_val_ty.clone(), rhs_span);
                let rhs_id = rhs_local.id;
                bindings.push((rhs_local, rhs));
                TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(rhs_id),
                            ty: rhs_val_ty.clone(),
                            span: rhs_span,
                        }),
                        false,
                    ),
                    ty: Type::Reference(Box::new(rhs_val_ty), false),
                    span: rhs_span,
                }
            };

            let win_callee_kind = if win_resolved.type_args.is_empty() {
                TypedExprKind::Function(FunctionRef::User(win_resolved.function))
            } else {
                TypedExprKind::GenericFunction(win_resolved.function, win_resolved.type_args)
            };
            let win_call = TypedExpr {
                kind: TypedExprKind::Call(
                    Box::new(TypedExpr {
                        kind: win_callee_kind,
                        ty: win_resolved.call_signature,
                        span: target.span,
                    }),
                    vec![
                        TypedExpr {
                            kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                                kind: TypedExprKind::Local(key_id),
                                ty: key_ty,
                                span: key_span,
                            })),
                            ty: Type::Reference(
                                Box::new(self.inference.resolve(&win_resolved.output_ty)),
                                false,
                            ),
                            span: key_span,
                        },
                        base_mut_arg,
                    ],
                ),
                ty: win_ty.clone(),
                span: target.span,
            };
            // Fix key ref type on argument 0 of win_call.
            let win_call = match win_call.kind {
                TypedExprKind::Call(callee, mut wargs) => {
                    let k_ty = match &wargs[0].kind {
                        TypedExprKind::BorrowOperand(inner) => inner.ty.clone(),
                        _ => unreachable!(),
                    };
                    wargs[0].ty = Type::Reference(Box::new(k_ty), false);
                    TypedExpr {
                        kind: TypedExprKind::Call(callee, wargs),
                        ty: win_ty.clone(),
                        span: target.span,
                    }
                }
                _ => unreachable!(),
            };
            let mut win_local =
                self.index_generated_local("$compound.win.", win_ty.clone(), target.span);
            win_local.mutable = true;
            let win_id = win_local.id;
            self.mutable_locals.insert(win_id);
            bindings.push((win_local, win_call));

            let assign_callee_kind = if assign_resolved.type_args.is_empty() {
                TypedExprKind::Function(FunctionRef::User(assign_resolved.function))
            } else {
                TypedExprKind::GenericFunction(assign_resolved.function, assign_resolved.type_args)
            };
            let tail = TypedExpr {
                kind: TypedExprKind::Call(
                    Box::new(TypedExpr {
                        kind: assign_callee_kind,
                        ty: assign_resolved.call_signature,
                        span,
                    }),
                    vec![
                        rhs_arg_for_call,
                        TypedExpr {
                            kind: TypedExprKind::Borrow(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Local(win_id),
                                    ty: win_ty.clone(),
                                    span: target.span,
                                }),
                                true,
                            ),
                            ty: Type::Reference(Box::new(win_ty), true),
                            span: target.span,
                        },
                    ],
                ),
                ty: Type::Unit,
                span,
            };

            let base_label = base_name
                .as_deref()
                .map_or_else(|| "its target".to_owned(), |n| format!("'{n}'"));
            let overlap_help = format!(
                "the right side borrows {base_label}, which '{op_str}' writes; copy it first with 'Tensor.own' or 'Tensor.clone', bound with 'let'"
            );
            self.compound_blocks.push((
                (span.source, span.start, span.end),
                (op, base_expr.span, base_name, Some(overlap_help)),
            ));

            let kind = TypedExprKind::Block {
                bindings,
                result: Box::new(tail),
            };
            return self.finish_expression_with_soft(kind, Type::Unit, expected, soft, span);
        }

        // Check if `Index` resolves to a shared base-borrowing view without `IndexBorrowMut`
        // (e.g. `[Slice.Axis]` key, `View` base, `Matrix` base).
        let read_opt = self.classes.resolve_index(
            &self_ty,
            &key.ty,
            false,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            target.span,
            key.span,
        )?;
        let write_opt = self.classes.resolve_index(
            &self_ty,
            &key.ty,
            true,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            target.span,
            key.span,
        )?;

        if let Some(ref r) = read_opt
            && r.borrows_base
            && write_opt.is_none()
        {
            let mut diag = Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for IndexMut<{}, {}>; define an instance or use a supported key type",
                    self_ty.display_with(self.names),
                    self.inference.resolve(&key.ty).display_with(self.names)
                ),
                target.span,
            );
            if self.is_std_slice_axis_array(&key.ty) {
                diag = diag.with_help(
                    "use Slice.Sel keys for a writable window, for example 't[1..<3, ..] += ...' in edition 2028",
                );
            }
            return Err(diag);
        }

        let Some(write_resolved) = write_opt else {
            let key_ty = self.inference.resolve(&key.ty);
            let mut diag = Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for IndexMut<{}, {}>; define an instance or use a supported key type",
                    self_ty.display_with(self.names),
                    key_ty.display_with(self.names)
                ),
                target.span,
            );
            if self.is_tensor_or_fancy_selector_key(&key_ty) {
                diag = diag.with_help(format!(
                    "a mask or a list of positions selects copies; '{op_str}' needs positions, ranges or '..'"
                ));
            }
            return Err(diag);
        };
        let Some(read_resolved) = read_opt else {
            let key_ty = self.inference.resolve(&key.ty);
            let mut diag = Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for Index<{}, {}>; define an instance or use a supported key type",
                    self_ty.display_with(self.names),
                    key_ty.display_with(self.names)
                ),
                target.span,
            );
            if self.is_tensor_or_fancy_selector_key(&key_ty) {
                diag = diag.with_help(format!(
                    "a mask or a list of positions selects copies; '{op_str}' needs positions, ranges or '..'"
                ));
            }
            return Err(diag);
        };

        // §7 Element-key path (`Index` + `IndexMut` with same element type).
        self.same(
            &read_resolved.output_ty,
            &write_resolved.output_ty,
            target.span,
        )?;
        self.constraints.extend(read_resolved.constraints);
        self.constraints.extend(write_resolved.constraints);
        let elem_ty = self.inference.resolve(&read_resolved.output_ty);

        if let Type::Variable(var) = &elem_ty {
            return Err(Diagnostic::of(
                DiagnosticKind::CompoundAssignUnsupportedTarget,
                format!(
                    "'{op_str}' needs a concrete target type; write 'x = x {} y' for a generic '{var}",
                    Self::binary_op_symbol(op)
                ),
                target.span,
            ));
        }
        if !matches!(elem_ty, Type::Infer(_)) && !Self::is_compound_builtin_type(op, &elem_ty) {
            let rhs_probe = self.expression(value_expr, None);
            let rhs_ty = rhs_probe
                .as_ref()
                .map(|r| self.inference.resolve(&r.ty))
                .unwrap_or_else(|_| elem_ty.clone());
            let mut has_infer = false;
            polymorph::map_type(&elem_ty, &mut |part| {
                if matches!(part, Type::Infer(_)) {
                    has_infer = true;
                }
                part.clone()
            });
            if has_infer {
                self.undecided_compound_elements
                    .push((elem_ty, rhs_ty, op, op_span));
                return self.finish_expression_with_soft(
                    TypedExprKind::Unit,
                    Type::Unit,
                    expected,
                    soft,
                    span,
                );
            }
            let mut diag = Diagnostic::of(
                DiagnosticKind::CompoundAssignUnsupportedTarget,
                format!(
                    "'{op_str}' on an element of type {} is not available",
                    elem_ty.display_with(self.names)
                ),
                op_span,
            );
            if self.classes.has_operator_for_assign_help(
                op,
                &elem_ty,
                &rhs_ty,
                &mut self.inference,
                &self.types,
            ) {
                diag = diag.with_help(format!(
                    "write 't[k] = t[k] {} e'",
                    Self::binary_op_symbol(op)
                ));
            }
            return Err(diag);
        }

        let mut bindings = Vec::new();
        let mut base_already_pinned = true;
        let (shared_base_arg, mut mut_base_arg) = if let TypedExprKind::Dereference(inner) =
            &value_base.kind
            && matches!(inner.ty, Type::Reference(_, true))
        {
            let inner = (**inner).clone();
            let ref_expr = if Self::is_local_ref_chain(&inner) {
                inner
            } else {
                self.bind_mut_ref_arg("$compound.ref.", inner, &mut bindings)
            };
            let base_span = ref_expr.span;
            let deref_shared = TypedExpr {
                kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(ref_expr.clone())),
                    ty: self_ty.clone(),
                    span: base_span,
                })),
                ty: Type::Reference(Box::new(self_ty.clone()), false),
                span: base_span,
            };
            (deref_shared, Self::reborrow_mut_ref(ref_expr))
        } else {
            let hoisted = if Self::is_mut_target_simple_or_d9(&value_base) {
                value_base
            } else {
                let pinned = !key_first && Self::key_redirects_place(&key, &value_base);
                base_already_pinned = pinned;
                self.hoist_index_mut_place(value_base, pinned, &mut bindings)
            };
            if chain_kind == ChainBaseKind::MutWindow {
                let inner_text = Self::render_chain_expr(base_expr);
                self.chained_window_helps.push((
                    (hoisted.span.source, hoisted.span.start, hoisted.span.end),
                    format!(
                        "bind the inner window first: 'let mut w = ref mut {inner_text}', then 'w{outer_brackets} {op_str} ...'"
                    ),
                ));
            }
            let h_span = hoisted.span;
            let h_ty = self.inference.resolve(&hoisted.ty);
            if self.has_builtin_element_projection(&hoisted) {
                let shown = h_ty.display_with(self.names);
                self.compound_element_helps.push((
                    (h_span.source, h_span.start, h_span.end),
                    format!(
                        "'{op_str}' on {shown} borrows its target exclusively, which an element cannot be; keep the value in a 'let mut' local or a record field"
                    ),
                ));
            }
            let shared_arg = TypedExpr {
                kind: TypedExprKind::BorrowOperand(Box::new(hoisted.clone())),
                ty: Type::Reference(Box::new(h_ty.clone()), false),
                span: h_span,
            };
            let mut_arg = TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(hoisted), true),
                ty: Type::Reference(Box::new(h_ty), true),
                span: h_span,
            };
            (shared_arg, mut_arg)
        };

        let key_span = key.span;
        let key_ty = self.inference.resolve(&key.ty);
        let key_pure = self.is_pure_index_key(&key, false);
        let (key_local, key_at) =
            self.compound_key_local(key_first, key_pure, &bindings, key_ty.clone(), key_span);
        let key_id = key_local.id;
        bindings.insert(key_at, (key_local, key));

        let read_callee_kind = if read_resolved.type_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(read_resolved.function))
        } else {
            TypedExprKind::GenericFunction(read_resolved.function, read_resolved.type_args)
        };
        let old_call = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: read_callee_kind,
                    ty: read_resolved.call_signature,
                    span: target.span,
                }),
                vec![
                    TypedExpr {
                        kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                            kind: TypedExprKind::Local(key_id),
                            ty: key_ty.clone(),
                            span: key_span,
                        })),
                        ty: Type::Reference(Box::new(key_ty.clone()), false),
                        span: key_span,
                    },
                    shared_base_arg,
                ],
            ),
            ty: elem_ty.clone(),
            span: target.span,
        };
        let old_local = self.index_generated_local("$compound.old.", elem_ty.clone(), target.span);
        let old_id = old_local.id;
        bindings.push((old_local, old_call));

        let old_ref = TypedExpr {
            kind: TypedExprKind::Local(old_id),
            ty: elem_ty.clone(),
            span: target.span,
        };
        let combined = self.compound_builtin_rhs(op, op_span, old_ref, value_expr)?;
        let was_checked = matches!(combined.kind, TypedExprKind::Checked(_));
        let inner_combined = match combined.kind {
            TypedExprKind::Checked(inner) => *inner,
            other => TypedExpr {
                kind: other,
                ty: combined.ty.clone(),
                span: combined.span,
            },
        };
        if !base_already_pinned {
            let rhs_probe = match &inner_combined.kind {
                TypedExprKind::Binary(_, _, rhs_typed) => Some(rhs_typed.as_ref()),
                TypedExprKind::Call(_, call_args) => call_args.last(),
                _ => None,
            };
            if let Some(rhs_expr) = rhs_probe
                && let TypedExprKind::Borrow(raw_mut_base, true) = &mut_base_arg.kind
                && Self::key_redirects_place(rhs_expr, raw_mut_base)
            {
                let mut pin_bindings = Vec::new();
                fn replace_unpinned_deref(
                    checker: &mut Checker<'_>,
                    expr: &mut TypedExpr,
                    pinned_local: &mut Option<TypedExpr>,
                    pin_bindings: &mut Vec<(Local, TypedExpr)>,
                ) {
                    match &mut expr.kind {
                        TypedExprKind::Borrow(inner, _)
                        | TypedExprKind::BorrowOperand(inner)
                        | TypedExprKind::Field(inner, _)
                        | TypedExprKind::Index(inner, _) => {
                            replace_unpinned_deref(checker, inner, pinned_local, pin_bindings);
                        }
                        TypedExprKind::Dereference(ref_expr)
                            if Checker::is_exclusive_local_ref_chain(ref_expr) =>
                        {
                            let replacement = pinned_local.get_or_insert_with(|| {
                                checker.pin_reference((**ref_expr).clone(), pin_bindings)
                            });
                            **ref_expr = replacement.clone();
                        }
                        _ => {}
                    }
                }
                let mut pinned_local = None;
                replace_unpinned_deref(
                    self,
                    &mut mut_base_arg,
                    &mut pinned_local,
                    &mut pin_bindings,
                );
                if pinned_local.is_some() {
                    if let Some((_, old_val)) =
                        bindings.iter_mut().find(|(loc, _)| loc.id == old_id)
                        && let TypedExprKind::Call(_, args) = &mut old_val.kind
                        && let Some(shared_arg) = args.get_mut(1)
                    {
                        replace_unpinned_deref(
                            self,
                            shared_arg,
                            &mut pinned_local,
                            &mut pin_bindings,
                        );
                    }
                    let insert_at = usize::from(key_first && key_at == 0);
                    for (offset, item) in pin_bindings.into_iter().enumerate() {
                        bindings.insert(insert_at + offset, item);
                    }
                }
            }
        }
        let final_elem_ty = self.inference.resolve(&combined.ty);
        let bin_expr = match inner_combined.kind {
            TypedExprKind::Binary(bin_op, lhs_old, rhs_typed) => {
                let rhs_span = rhs_typed.span;
                let rhs_ty = self.inference.resolve(&rhs_typed.ty);
                if matches!(elem_ty, Type::Infer(_)) {
                    self.undecided_compound_elements.push((
                        elem_ty.clone(),
                        rhs_ty.clone(),
                        op,
                        op_span,
                    ));
                }
                let rhs_local =
                    self.index_generated_local("$compound.rhs.", rhs_ty.clone(), rhs_span);
                let rhs_id = rhs_local.id;
                bindings.push((rhs_local, *rhs_typed));
                TypedExpr {
                    kind: TypedExprKind::Binary(
                        bin_op,
                        lhs_old,
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(rhs_id),
                            ty: rhs_ty,
                            span: rhs_span,
                        }),
                    ),
                    ty: final_elem_ty.clone(),
                    span: op_span,
                }
            }
            TypedExprKind::Call(callee, mut call_args) => {
                if let Some(last) = call_args.last_mut()
                    && let TypedExprKind::Borrow(rhs_inner, false) = &last.kind
                {
                    let rhs_span = rhs_inner.span;
                    let rhs_ty = self.inference.resolve(&rhs_inner.ty);
                    let rhs_local =
                        self.index_generated_local("$compound.rhs.", rhs_ty.clone(), rhs_span);
                    let rhs_id = rhs_local.id;
                    bindings.push((rhs_local, (**rhs_inner).clone()));
                    *last = TypedExpr {
                        kind: TypedExprKind::Borrow(
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Local(rhs_id),
                                ty: rhs_ty.clone(),
                                span: rhs_span,
                            }),
                            false,
                        ),
                        ty: Type::Reference(Box::new(rhs_ty), false),
                        span: rhs_span,
                    };
                }
                TypedExpr {
                    kind: TypedExprKind::Call(callee, call_args),
                    ty: final_elem_ty.clone(),
                    span: op_span,
                }
            }
            _ => unreachable!("compound_builtin_rhs produces Binary or OEI Call"),
        };
        let new_val_expr = if was_checked {
            TypedExpr {
                kind: TypedExprKind::Checked(Box::new(bin_expr)),
                ty: final_elem_ty.clone(),
                span: op_span,
            }
        } else {
            bin_expr
        };
        let new_local =
            self.index_generated_local("$compound.new.", final_elem_ty.clone(), op_span);
        let new_id = new_local.id;
        bindings.push((new_local, new_val_expr));

        let write_callee_kind = if write_resolved.type_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(write_resolved.function))
        } else {
            TypedExprKind::GenericFunction(write_resolved.function, write_resolved.type_args)
        };
        let final_self = self.inference.resolve(&self_ty);
        let final_key = self.inference.resolve(&key_ty);
        let write_sig = Type::function(
            vec![
                Type::Reference(Box::new(final_key.clone()), false),
                final_elem_ty.clone(),
                Type::Reference(Box::new(final_self), true),
            ],
            Type::Unit,
        );
        let tail = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: write_callee_kind,
                    ty: write_sig,
                    span,
                }),
                vec![
                    TypedExpr {
                        kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                            kind: TypedExprKind::Local(key_id),
                            ty: final_key.clone(),
                            span: key_span,
                        })),
                        ty: Type::Reference(Box::new(final_key), false),
                        span: key_span,
                    },
                    TypedExpr {
                        kind: TypedExprKind::Local(new_id),
                        ty: final_elem_ty,
                        span: op_span,
                    },
                    mut_base_arg,
                ],
            ),
            ty: Type::Unit,
            span,
        };

        self.compound_blocks.push((
            (span.source, span.start, span.end),
            (op, base_expr.span, base_name, None),
        ));
        let kind = TypedExprKind::Block {
            bindings,
            result: Box::new(tail),
        };
        self.finish_expression_with_soft(kind, Type::Unit, expected, soft, span)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn compound_assign(
        &mut self,
        span: Span,
        op: BinaryOp,
        op_span: Span,
        target: &Expr,
        value: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let op_str = op.compound_symbol();
        if matches!(
            target.kind,
            ExprKind::Borrow(..)
                | ExprKind::Slice {
                    mutable: Some(_),
                    ..
                }
                | ExprKind::MultiIndex {
                    borrow: Some(_),
                    ..
                }
        ) {
            return Err(Diagnostic::of(
                DiagnosticKind::AssignToImmutablePlace,
                "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
                target.span,
            )
            .with_help(format!(
                "write the target without 'ref': 't[...] {op_str} ...'"
            )));
        }

        // Phase 3: check indexed targets (`t[k] += e`, `t[1..3] += u`, `t[1..3, ..] += u`, `t[1, 2] += 1.0`).
        match &target.kind {
            ExprKind::Slice {
                value: base_expr,
                range,
                mutable: None,
            } => {
                let inner_cover = IndexBorrowCover::ChainInner {
                    mutable: true,
                    compound_op: Some(op),
                };
                let (mut raw_base, chain_kind) = self.eval_index_base(base_expr, inner_cover)?;
                raw_base.ty = self.inference.resolve(&raw_base.ty);
                let value_base = Self::autoderef(raw_base);
                if value_base.ty.contains_error() {
                    return Ok(TypedExpr::error(span));
                }
                let self_ty = self.inference.resolve(&value_base.ty);
                if Self::is_builtin_six_indexable(&self_ty) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SliceMustBeBorrowed,
                        "array slices must be borrows; write 'ref xs[start..<end]' for a shared slice or 'ref mut xs[start..<end]' for an exclusive slice",
                        target.span,
                    ));
                }
                let has_index = self.classes.has_index_instances(
                    &self_ty,
                    false,
                    &mut self.inference,
                    &self.types,
                );
                if !self.module_edition().range_family() {
                    let mut diag = Diagnostic::of(
                        DiagnosticKind::SliceNonArray,
                        "a slice requires an array; lists and strings do not support array slicing",
                        target.span,
                    );
                    if has_index {
                        diag = diag.with_help(
                            "in edition 2028, 't[a..b] += ...' updates a window of a type with an IndexBorrowMut instance for [Slice.Sel]",
                        );
                    }
                    return Err(diag);
                }
                let comp = crate::syntax::IndexComponent::Range(range.clone());
                let (Some(pos_uid), Some(bound_uid), Some(sel_uid)) = (
                    self.std_slice_union("Pos"),
                    self.std_slice_union("Bound"),
                    self.std_slice_union("Sel"),
                ) else {
                    self.validate_window_components_without_slice_module(std::slice::from_ref(
                        &comp,
                    ))?;
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        format!(
                            "no instance for IndexBorrowMut<{}, [Slice.Sel]>; define an instance or use a supported key type",
                            self_ty.display_with(self.names)
                        ),
                        target.span,
                    ));
                };
                let sel = self.component_to_sel(&comp, pos_uid, bound_uid, sel_uid, target.span)?;
                let Some(key) = self.wrap_window_sels_opt(vec![sel], &self_ty, target.span) else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        format!(
                            "no instance for IndexMut<{}, [Slice.Sel]>; define an instance or use a supported key type",
                            self_ty.display_with(self.names)
                        ),
                        target.span,
                    ));
                };
                let outer_brackets = format!("[{}]", Self::render_range_key(range));
                return self.compound_assign_indexed(
                    span,
                    op,
                    op_span,
                    target,
                    base_expr,
                    &outer_brackets,
                    value_base,
                    chain_kind,
                    key,
                    value,
                    expected,
                    soft,
                    false,
                );
            }
            ExprKind::MultiIndex {
                value: base_expr,
                keys,
                borrow: None,
            } => {
                let inner_cover = IndexBorrowCover::ChainInner {
                    mutable: true,
                    compound_op: Some(op),
                };
                let (mut raw_base, chain_kind) = self.eval_index_base(base_expr, inner_cover)?;
                raw_base.ty = self.inference.resolve(&raw_base.ty);
                let value_base = Self::autoderef(raw_base);
                if value_base.ty.contains_error() {
                    return Ok(TypedExpr::error(span));
                }
                let self_ty = self.inference.resolve(&value_base.ty);
                let has_syntax_window = keys.iter().any(|k| {
                    matches!(
                        k,
                        crate::syntax::IndexComponent::Range(_)
                            | crate::syntax::IndexComponent::Whole(_)
                    )
                });
                if Self::is_builtin_six_indexable(&self_ty) {
                    if has_syntax_window {
                        return Err(Diagnostic::of(
                            DiagnosticKind::SliceMustBeBorrowed,
                            "index windows must be borrows; write 'ref t[...]' for a shared window",
                            target.span,
                        ));
                    }
                    return Err(Diagnostic::of(
                        DiagnosticKind::BuiltinIndexOneComponent,
                        "arrays, lists, Vec, and strings take one index; write 'xs[i][j]' for an element of a nested array",
                        target.span,
                    ));
                }
                let outer_brackets = {
                    let parts: Vec<String> =
                        keys.iter().map(Self::render_index_component).collect();
                    format!("[{}]", parts.join(", "))
                };
                let key = if has_syntax_window {
                    let (Some(pos_uid), Some(bound_uid), Some(sel_uid)) = (
                        self.std_slice_union("Pos"),
                        self.std_slice_union("Bound"),
                        self.std_slice_union("Sel"),
                    ) else {
                        self.validate_window_components_without_slice_module(keys)?;
                        return Err(Diagnostic::of(
                            DiagnosticKind::NoInstance,
                            format!(
                                "no instance for IndexMut<{}, [Slice.Sel]>; define an instance or use a supported key type",
                                self_ty.display_with(self.names)
                            ),
                            target.span,
                        ));
                    };
                    let mut sels = Vec::with_capacity(keys.len());
                    for comp in keys {
                        sels.push(self.component_to_sel(
                            comp,
                            pos_uid,
                            bound_uid,
                            sel_uid,
                            target.span,
                        )?);
                    }
                    self.wrap_window_sels_opt(sels, &self_ty, target.span)
                        .ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::NoInstance,
                                format!(
                                    "no instance for IndexMut<{}, [Slice.Sel]>; define an instance or use a supported key type",
                                    self_ty.display_with(self.names)
                                ),
                                target.span,
                            )
                        })?
                } else {
                    let has_from_end = keys.iter().any(|k| {
                        matches!(
                            k,
                            crate::syntax::IndexComponent::Expr(Expr {
                                kind: ExprKind::FromEnd(_),
                                ..
                            })
                        )
                    });
                    let hints = if has_from_end {
                        vec![None; keys.len()]
                    } else {
                        self.component_hints(&self_ty, true, keys.len())
                    };
                    enum PreChecked<'a> {
                        FromEnd { offset: TypedExpr, span: Span },
                        Expr { raw: &'a Expr, typed: TypedExpr },
                    }
                    let mut pre = Vec::with_capacity(keys.len());
                    let mut any_sel = false;
                    for (comp, hint) in keys.iter().zip(hints) {
                        let crate::syntax::IndexComponent::Expr(expr) = comp else {
                            unreachable!("syntax window handled above");
                        };
                        if let ExprKind::FromEnd(offset) = &expr.kind {
                            self.negative_from_end_warning(offset);
                            let off = self.window_i64_bound(offset)?;
                            if off.ty.contains_error() {
                                return Ok(TypedExpr::error(span));
                            }
                            pre.push(PreChecked::FromEnd {
                                offset: off,
                                span: expr.span,
                            });
                        } else {
                            let typed = self.expression(expr, hint.as_ref())?;
                            if typed.ty.contains_error() {
                                return Ok(TypedExpr::error(span));
                            }
                            self.check_not_slice_axis(&typed.ty, expr.span)?;
                            if self.is_std_slice_sel(&typed.ty) {
                                any_sel = true;
                            }
                            pre.push(PreChecked::Expr { raw: expr, typed });
                        }
                    }
                    if any_sel {
                        let (Some(pos_uid), Some(sel_uid)) =
                            (self.std_slice_union("Pos"), self.std_slice_union("Sel"))
                        else {
                            unreachable!("Slice.Sel value present implies Slice unions exist");
                        };
                        let pos_ty = Type::Union(pos_uid, Box::new([]));
                        let sel_ty = Type::Union(sel_uid, Box::new([]));
                        let mut sels = Vec::with_capacity(pre.len());
                        for item in pre {
                            match item {
                                PreChecked::FromEnd {
                                    offset,
                                    span: comp_span,
                                } => {
                                    let pos = Self::construct_union_payload(
                                        pos_uid,
                                        1,
                                        pos_ty.clone(),
                                        offset,
                                        comp_span,
                                    );
                                    sels.push(Self::construct_union_payload(
                                        sel_uid,
                                        0,
                                        sel_ty.clone(),
                                        pos,
                                        comp_span,
                                    ));
                                }
                                PreChecked::Expr { raw, typed } => {
                                    sels.push(self.expr_to_sel_item(raw, typed, pos_uid, sel_uid)?);
                                }
                            }
                        }
                        self.wrap_window_sels_opt(sels, &self_ty, target.span)
                            .ok_or_else(|| {
                                Diagnostic::of(
                                    DiagnosticKind::NoInstance,
                                    format!(
                                        "no instance for IndexMut<{}, [Slice.Sel]>; define an instance or use a supported key type",
                                        self_ty.display_with(self.names)
                                    ),
                                    target.span,
                                )
                            })?
                    } else {
                        let items: Vec<(TypedExpr, bool)> = pre
                            .into_iter()
                            .map(|item| match item {
                                PreChecked::FromEnd {
                                    mut offset,
                                    span: comp_span,
                                } => {
                                    offset.span = comp_span;
                                    (offset, true)
                                }
                                PreChecked::Expr { typed, .. } => (typed, false),
                            })
                            .collect();
                        self.build_element_or_pos_key(target.span, &self_ty, true, true, items)?
                    }
                };
                return self.compound_assign_indexed(
                    span,
                    op,
                    op_span,
                    target,
                    base_expr,
                    &outer_brackets,
                    value_base,
                    chain_kind,
                    key,
                    value,
                    expected,
                    soft,
                    false,
                );
            }
            ExprKind::Index(base_expr, key_expr) | ExprKind::PostfixAt(key_expr, base_expr) => {
                let key_first = matches!(target.kind, ExprKind::PostfixAt(..));
                let mark = self.begin_watermark();
                let inner_cover = IndexBorrowCover::ChainInner {
                    mutable: true,
                    compound_op: Some(op),
                };
                let probed = self.eval_index_base(base_expr, inner_cover);
                match probed {
                    Ok((mut raw_base, chain_kind)) => {
                        raw_base.ty = self.inference.resolve(&raw_base.ty);
                        let value_base = Self::autoderef(raw_base);
                        if value_base.ty.contains_error() {
                            self.commit_watermark(mark);
                            return Ok(TypedExpr::error(span));
                        }
                        let self_ty = self.inference.resolve(&value_base.ty);
                        if Self::is_builtin_six_indexable(&self_ty)
                            || (self.is_std_arena(&self_ty).is_some()
                                && !matches!(key_expr.kind, ExprKind::FromEnd(_)))
                        {
                            self.rollback_watermark(mark);
                        } else {
                            self.commit_watermark(mark);
                            let outer_brackets = format!("[{}]", Self::render_chain_expr(key_expr));
                            let key = if let ExprKind::FromEnd(offset) = &key_expr.kind {
                                if let Some(k) = self.one_component_from_end_key(
                                    &self_ty,
                                    true,
                                    offset,
                                    key_expr.span,
                                )? {
                                    k
                                } else {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::FromEndNeedsLength,
                                        format!(
                                            "'^' counts from the end of an array, a list, a Vec, a string, a utf8string or a fixed-length array, not of {}",
                                            self_ty.display_with(self.names)
                                        ),
                                        key_expr.span,
                                    ));
                                }
                            } else {
                                let hint = self.classes.index_key_hint(
                                    &self_ty,
                                    true,
                                    &mut self.inference,
                                    &self.types,
                                );
                                let k = self.expression(key_expr, hint.as_ref())?;
                                if k.ty.contains_error() {
                                    return Ok(TypedExpr::error(span));
                                }
                                if self.is_std_slice_sel(&k.ty) {
                                    let direct = self.classes.resolve_index_borrow_mut(
                                        &self_ty,
                                        &k.ty,
                                        &mut self.inference,
                                        &self.constraints,
                                        &self.types,
                                        self.names,
                                        target.span,
                                        k.span,
                                    )?;
                                    if direct.is_none()
                                        && let Some(wrapped) = self.wrap_window_sels_opt(
                                            vec![k.clone()],
                                            &self_ty,
                                            k.span,
                                        )
                                    {
                                        wrapped
                                    } else {
                                        k
                                    }
                                } else {
                                    k
                                }
                            };
                            return self.compound_assign_indexed(
                                span,
                                op,
                                op_span,
                                target,
                                base_expr,
                                &outer_brackets,
                                value_base,
                                chain_kind,
                                key,
                                value,
                                expected,
                                soft,
                                key_first,
                            );
                        }
                    }
                    Err(err) => {
                        self.commit_watermark(mark);
                        return Err(err);
                    }
                }
            }
            _ => {}
        }

        self.in_mut_place_spine = self.read_conventions;
        let place = self.expression(target, None)?;
        if place.ty.contains_error() {
            return Ok(TypedExpr::error(span));
        }
        let resolved_target = self.inference.resolve(&place.ty);
        if matches!(resolved_target, Type::Reference(..)) {
            let name = Self::compound_target_name(target);
            let help = match name {
                Some(n) => format!("write 'deref {n} {op_str} ...' to update what '{n}' refers to"),
                None => {
                    format!("write 'deref r {op_str} ...' to update what the reference refers to")
                }
            };
            return Err(Diagnostic::of(
                DiagnosticKind::CompoundAssignUnsupportedTarget,
                format!("'{op_str}' updates a place, not a reference"),
                target.span,
            )
            .with_help(help));
        }
        if let Type::Variable(var) = &resolved_target {
            return Err(Diagnostic::of(
                DiagnosticKind::CompoundAssignUnsupportedTarget,
                format!(
                    "'{op_str}' needs a concrete target type; write 'x = x {} y' for a generic '{var}",
                    Self::binary_op_symbol(op)
                ),
                target.span,
            ));
        }

        if !self.read_conventions
            && !matches!(target.kind, ExprKind::Dereference(..))
            && self.is_arena_at_deref(&place)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AssignToImmutablePlace,
                "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
                target.span,
            ));
        }

        Self::require_mutable_reference(&place)?;
        if matches!(&place.kind, TypedExprKind::Dereference(reference) if reference.ty.is_view()) {
            return Err(Diagnostic::of(
                DiagnosticKind::ReplaceExclusiveSlice,
                "cannot replace an exclusive slice as a whole because its length is fixed; write elements with 'Array.write' or replace the array through its owner ('ref mut [T]')",
                span,
            ));
        }
        let packed_ok = self.check_packed_field_assign(&place, target.span)?;
        let projection = matches!(place.kind, TypedExprKind::Field(..))
            || matches!(&place.kind, TypedExprKind::Index(base, _) if matches!(
                base.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ));
        if !matches!(
            place.kind,
            TypedExprKind::Local(_) | TypedExprKind::Dereference(_)
        ) && !packed_ok
            && !(self.read_conventions && projection)
        {
            let mut diag = Diagnostic::of(
                DiagnosticKind::AssignToImmutablePlace,
                "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
                target.span,
            );
            if matches!(place.kind, TypedExprKind::Field(..)) {
                diag = diag.with_help(format!(
                    "record fields can be updated with '{op_str}' from edition 2027"
                ));
            }
            return Err(diag);
        }

        let was_infer = matches!(resolved_target, Type::Infer(_));
        let target_name = Self::compound_target_name(target);
        if was_infer {
            self.undecided_compound_targets.push((
                place.ty.clone(),
                op,
                target.span,
                target_name.clone(),
            ));
        } else if !Self::is_any_builtin_type(&resolved_target) {
            return self.compound_assign_non_builtin(
                span,
                op,
                op_span,
                target,
                place,
                target_name,
                value,
                expected,
                soft,
            );
        }

        let mut bindings = Vec::new();
        let mut hoisted_place = self.hoist_compound_place(place, false, &[], &mut bindings);
        let read_place = hoisted_place.clone();
        let mut combined = match self.compound_builtin_rhs(op, op_span, read_place, value) {
            Ok(ok) => ok,
            Err(err) => {
                if was_infer {
                    let after = self.inference.resolve(&hoisted_place.ty);
                    let non_builtin = if !matches!(after, Type::Infer(_)) {
                        !after.contains_error() && !Self::is_any_builtin_type(&after)
                    } else {
                        self.expression(value, None).is_ok_and(|rhs_probe| {
                            let r_ty = self.inference.resolve(&rhs_probe.ty);
                            !r_ty.contains_error() && !Self::is_any_builtin_type(&r_ty)
                        })
                    };
                    if non_builtin {
                        let target_desc = match &target_name {
                            Some(n) => format!("'{n}'"),
                            None => "its target".to_owned(),
                        };
                        return Err(Diagnostic::of(
                            DiagnosticKind::CompoundAssignUnsupportedTarget,
                            format!(
                                "'{op_str}' must know the type of its target where it is checked; annotate {target_desc}"
                            ),
                            target.span,
                        ));
                    }
                }
                return Err(err);
            }
        };
        if !matches!(hoisted_place.kind, TypedExprKind::Dereference(_)) {
            let rhs_opt = {
                let inner = match &combined.kind {
                    TypedExprKind::Checked(inner) => inner.as_ref(),
                    _ => &combined,
                };
                match &inner.kind {
                    TypedExprKind::Binary(_, _, rhs) => Some(rhs.as_ref()),
                    TypedExprKind::Call(_, args) if args.len() == 2 => Some(&args[1]),
                    _ => None,
                }
            };
            if let Some(rhs_expr) = rhs_opt {
                let pin_ref = Self::key_redirects_place(rhs_expr, &hoisted_place);
                let mutates_idx = Self::place_has_mutated_simple_index(&hoisted_place, &[rhs_expr]);
                if pin_ref || mutates_idx {
                    let rhs_cloned = rhs_expr.clone();
                    let mut cursor = 0;
                    hoisted_place = self.hoist_compound_place_for_rhs(
                        hoisted_place,
                        pin_ref,
                        &rhs_cloned,
                        &mut cursor,
                        &mut bindings,
                    );
                    let inner_mut = match &mut combined.kind {
                        TypedExprKind::Checked(inner) => inner.as_mut(),
                        _ => &mut combined,
                    };
                    match &mut inner_mut.kind {
                        TypedExprKind::Binary(_, lhs, _) => **lhs = hoisted_place.clone(),
                        TypedExprKind::Call(_, args) if args.len() == 2 => {
                            if let TypedExprKind::Borrow(lhs, false) = &mut args[0].kind {
                                **lhs = hoisted_place.clone();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if op == BinaryOp::Add
            && matches!(hoisted_place.ty, Type::String | Type::Utf8String)
            && let TypedExprKind::Binary(BinaryOp::Add, ref mut lhs, ref rhs) = combined.kind
            && (Self::place_has_deref_or_index(&hoisted_place)
                || matches!(hoisted_place.kind, TypedExprKind::Field(..))
                || Self::place_root_local(&hoisted_place)
                    .is_some_and(|root| Self::expr_mentions_local(rhs, root)))
        {
            let p_span = lhs.span;
            let p_ty = lhs.ty.clone();
            let borrowed = TypedExpr {
                kind: TypedExprKind::Borrow(Box::new((**lhs).clone()), false),
                ty: Type::Reference(Box::new(p_ty.clone()), false),
                span: p_span,
            };
            **lhs = TypedExpr {
                kind: TypedExprKind::ReferenceOperand(Box::new(borrowed)),
                ty: p_ty,
                span: p_span,
            };
        }
        self.compound_assigns.push((
            (span.source, span.start, span.end),
            (op, target.span, target_name),
        ));
        let assign_kind = TypedExprKind::Assign(Box::new(hoisted_place), Box::new(combined));
        let kind = if bindings.is_empty() {
            assign_kind
        } else {
            TypedExprKind::Block {
                bindings,
                result: Box::new(TypedExpr {
                    kind: assign_kind,
                    ty: Type::Unit,
                    span,
                }),
            }
        };
        self.finish_expression_with_soft(kind, Type::Unit, expected, soft, span)
    }

    /// The lambda written directly as the argument of `Owned.function` (B07).
    pub(in crate::check) fn owned_lambda(
        &mut self,
        names: &[(Ident, bool)],
        body: &Expr,
        span: Span,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        if expected.contains_error() {
            self.poisoned = true;
            if !self.recovering {
                return Ok(TypedExpr::error(span));
            }
        }
        let mark = RecoveryMark {
            scopes: self.scopes.len(),
            pipe_topics: self.pipe_topics.len(),
            normal_loop_depth: self.normal_loop_depth,
            return_scope: self.return_scope.clone(),
            computation_depth: self.computation_depth,
        };
        let result = self.lambda(names, body, Some(expected), span, LambdaKind::Owned, &[]);
        self.finish_recovery(result, mark, span)
    }

    pub(in crate::check) fn argument(
        &mut self,
        expression: &Expr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        self.argument_with_pending(expression, expected, None)
    }

    pub(in crate::check) fn argument_with_pending(
        &mut self,
        expression: &Expr,
        expected: &Type,
        pending: Option<PendingArgument<'_>>,
    ) -> Result<TypedExpr, Diagnostic> {
        let mark = RecoveryMark {
            scopes: self.scopes.len(),
            pipe_topics: self.pipe_topics.len(),
            normal_loop_depth: self.normal_loop_depth,
            return_scope: self.return_scope.clone(),
            computation_depth: self.computation_depth,
        };
        let result = match expression.kind {
            // A24: first, so that a call is checked without the union as its expected type.
            _ if !self.names.anonymous_unions.is_empty()
                && self.anonymous_union_parameter(expected)
                && !expected.contains_error() =>
            {
                self.union_argument(expression, expected)
            }
            ExprKind::Call(..) if !expected.contains_error() => {
                self.call_expression(expression, Some(expected), true)
            }
            ExprKind::Name(_)
            | ExprKind::QualifiedFunction(_)
            | ExprKind::TypeFunction(..)
            | ExprKind::TypeApply(..)
            | ExprKind::Field(..)
            | ExprKind::Index(..)
            | ExprKind::PostfixAt(..)
            | ExprKind::Slice { .. }
            | ExprKind::MultiIndex { .. }
            | ExprKind::Dereference(..)
                if !expected.contains_error() =>
            {
                self.place_argument(expression, expected, pending)
            }
            // A temporary is borrowed like a call's result:
            // `xs |> Array.map f |> Array.sum`, `String.len "text"` and `List.len [|1, 2|]`.
            // GA51: non-pipe temporary expressions passed to `ref mut` also go through
            // `temporary_argument`, reporting `E1013` directly at the argument instead of
            // propagating `ref mut` into operands (`let f = \a b -> bump (a + b)`).
            ExprKind::Binary(op, ..)
                if self.shared_reference(expected)
                    || (op != BinaryOp::Pipe && self.exclusive_reference(expected)) =>
            {
                if op == BinaryOp::Pipe {
                    self.pipe_argument(expression, expected)
                } else {
                    self.temporary_argument(expression, expected)
                }
            }
            ExprKind::Checked(ref inner)
                if self.shared_reference(expected) || self.exclusive_reference(expected) =>
            {
                let outer = std::mem::replace(&mut self.checked_arithmetic, true);
                let checked = self.argument_with_pending(inner, expected, pending);
                self.checked_arithmetic = outer;
                checked
            }
            ExprKind::Unary(..)
            | ExprKind::Cast(..)
            | ExprKind::String(_)
            | ExprKind::ByteString(_)
            | ExprKind::Interpolated(_)
            | ExprKind::Array(_)
            | ExprKind::List(_)
            | ExprKind::Tuple(_)
                if self.shared_reference(expected) || self.exclusive_reference(expected) =>
            {
                self.temporary_argument(expression, expected)
            }
            ExprKind::Lambda(..)
                if self.shared_reference(expected) && expected.function_purity() == Some(true) =>
            {
                self.temporary_argument(expression, expected)
            }
            // A branch gives a value or a reference, so the argument is checked by itself first: a
            // value is borrowed as a temporary, and a reference is reborrowed as a place's is.
            ExprKind::If { .. }
            | ExprKind::IfLet(..)
            | ExprKind::Match { .. }
            | ExprKind::Try(_)
            | ExprKind::Block { .. }
            | ExprKind::OptionalField(..)
            | ExprKind::OptionalIndex(..)
            | ExprKind::OptionalPostfixAt(..)
            | ExprKind::OptionalPipe(..)
            | ExprKind::ArenaCyclic(_)
                if self.shared_reference(expected) =>
            {
                self.place_argument(expression, expected, pending)
            }
            ExprKind::Borrow(ref inner, false, notation)
                if matches!(
                    inner.kind,
                    ExprKind::Index(..)
                        | ExprKind::PostfixAt(..)
                        | ExprKind::MultiIndex { borrow: None, .. }
                ) && self.shared_reference(expected) =>
            {
                let (checked, absorbed) = self.borrow_index_expression(
                    expression.span,
                    inner,
                    false,
                    notation,
                    Some(expected),
                    true,
                )?;
                if absorbed {
                    self.coerce_argument(checked, expected)
                } else {
                    Ok(checked)
                }
            }
            ExprKind::Integer(..)
            | ExprKind::WideInteger(_)
            | ExprKind::Float(..)
            | ExprKind::BigInt(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Char(_)
            | ExprKind::Utf8Char(_)
            | ExprKind::Lambda(..)
            | ExprKind::Record { .. }
            | ExprKind::RecordUpdate { .. }
            | ExprKind::NewArray(..)
            | ExprKind::NewList(..)
            | ExprKind::NewLiteral(_)
                if self.read_conventions && self.shared_reference(expected) =>
            {
                self.temporary_argument(expression, expected)
            }
            _ => self.expression(expression, Some(expected)),
        };
        self.finish_recovery(result, mark, expression.span)
    }

    pub(in crate::check) fn place_argument(
        &mut self,
        expression: &Expr,
        expected: &Type,
        pending: Option<PendingArgument<'_>>,
    ) -> Result<TypedExpr, Diagnostic> {
        let value = self.expression(expression, None)?;
        if let Some(pending) = pending {
            self.settle_place_argument_hint(pending, &value.ty)?;
        }
        self.coerce_argument(value, expected)
    }

    /// Whether the lambda argument at `index` waits for a later non-lambda
    /// argument, whose type often fixes its parameters, as in
    /// `Array.map (\text -> text.length) (ref texts)`.
    pub(in crate::check) fn deferred_lambda(arguments: &[Expr], index: usize) -> bool {
        matches!(arguments[index].kind, ExprKind::Lambda(..))
            && arguments[index + 1..]
                .iter()
                .any(|later| !matches!(later.kind, ExprKind::Lambda(..)))
    }

    /// The deferred lambda arguments of a call; `checked` holds placeholders at
    /// their positions. An owned lambda comes first only in `Owned.function`,
    /// which takes one argument, so it is never deferred.
    pub(in crate::check) fn names_excluded_scoped_pipe_target(&self, mut expr: &Expr) -> bool {
        if let ExprKind::Call(callee, _) = &expr.kind {
            expr = callee;
        }
        match &expr.kind {
            ExprKind::QualifiedFunction(_) => true,
            ExprKind::Field(base, field) => {
                if let ExprKind::Name(m) = &base.kind {
                    return (m.text == "Owned" && field.text == "function")
                        || (m.text == "Domain" && field.text == "run")
                        || (m.text == "IO" && field.text == "thunk")
                        || (self.names.builders.contains_key(&m.text)
                            && self.names.searchable(self.module, &m.text)
                            && self.names.in_sight_module(self.module, &m.text)
                            && computation::is_builder_operation(&field.text));
                }
                false
            }
            _ => false,
        }
    }

    pub(in crate::check) fn can_pass_scoped_callback(
        &self,
        callee: &TypedExpr,
        index: usize,
        total_args: usize,
        parameter: &Type,
    ) -> bool {
        let resolved = self.inference.resolve(parameter);
        let fn_ty = match &resolved {
            Type::Reference(inner, false) => inner.as_ref(),
            other => other,
        };
        if fn_ty.function_purity() == Some(true) {
            return false;
        }
        match &callee.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                total_args == instance.builtin.scheme().parameters.len()
                    && scoped_serial_builtin_callback_params(instance.builtin).contains(&index)
            }
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                total_args == self.signatures[*id].signature.parameters.len()
                    && !self.signatures[*id].computation_builder
                    && self.names.functions.get("Domain.run").map(|f| f.id) != Some(*id)
                    && self.names.functions.get("IO.thunk").map(|f| f.id) != Some(*id)
            }
            _ => false,
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn lambda_arguments(
        &mut self,
        callee: &TypedExpr,
        arguments: &[Expr],
        parameters: &[Type],
        checked: &mut [TypedExpr],
        (pending, result, constraints_from): (&mut Option<PendingHint>, &Type, (usize, usize)),
        total_call_args: usize,
        synthetic_callee: bool,
    ) -> Result<(), Diagnostic> {
        for (index, (argument, parameter)) in arguments.iter().zip(parameters).enumerate() {
            if Self::deferred_lambda(arguments, index) {
                self.settle_argument_hint(
                    pending,
                    callee,
                    result,
                    Some((parameter, argument, constraints_from)),
                )?;
                if !synthetic_callee
                    && self.can_pass_scoped_callback(callee, index, total_call_args, parameter)
                {
                    self.scoped_callback_lambda = true;
                }
                let res = self.noted_argument(callee, index, argument, parameter);
                self.scoped_callback_lambda = false;
                checked[index] = res?;
            }
        }
        Ok(())
    }

    /// `argument` for an argument that is checked after the others, with the declared parameter
    /// type in its mismatches (`argument_because`).
    #[inline(never)]
    pub(in crate::check) fn noted_argument(
        &mut self,
        callee: &TypedExpr,
        index: usize,
        argument: &Expr,
        parameter: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let from = self.recovered.len();
        let checked = match self.argument(argument, parameter) {
            Ok(checked) => checked,
            Err(mut error) => {
                self.argument_because(callee, index, argument, parameter, from, Some(&mut error));
                return Err(error);
            }
        };
        if self.recovered.len() > from {
            self.argument_because(callee, index, argument, parameter, from, None);
        }
        Ok(checked)
    }

    /// `xs |> f a` fixes the next parameter of `f a` to the type of `xs`.
    #[inline(never)]
    pub(in crate::check) fn apply_piped(
        &mut self,
        piped: Option<Type>,
        result: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(piped) = piped
            && let Type::Function(remaining, _) = self.inference.resolve(result)
        {
            // A24: a value piped into an anonymous union is injected by `coerce_argument`.
            if !self.names.anonymous_unions.is_empty()
                && self.anonymous_union_parameter(&remaining[0])
                && let Some(result) = self.piped_into_union(&piped, &remaining[0], span)
            {
                return result;
            }
            // An array that passes on as an exclusive slice (`ref mut xs |> Array.write 0 1`) is sliced by
            // `coerce_slice_argument` once the call is complete; here only its elements are known to agree.
            if let Type::Reference(view, true) = self.inference.resolve(&remaining[0])
                && let Type::ArrayView(wanted) = *view
                && let Some(element) = match self.inference.resolve(&piped) {
                    Type::Reference(inner, true) => match *inner {
                        Type::Array(element) | Type::FixedArray(element, _) => Some(*element),
                        _ => None,
                    },
                    Type::Array(element) | Type::FixedArray(element, _) => Some(*element),
                    _ => None,
                }
            {
                return self.same(&element, &wanted, span);
            }
            let hint = self.argument_hint(&piped, &remaining[0]);
            self.same(&piped, &hint, span)?;
        }
        Ok(())
    }

    /// A temporary argument for a reference parameter, checked against the referenced type and
    /// then borrowed. For an exclusive reference (`ref mut`), a non-place result is rejected here
    /// with `E1013` at the argument's span instead of propagating `ref mut` into subexpressions.
    #[inline(never)]
    pub(in crate::check) fn temporary_argument(
        &mut self,
        expression: &Expr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let Type::Reference(inner, mutable) = self.inference.resolve(expected) else {
            unreachable!("reference checked")
        };
        let value = self.expression(expression, Some(&inner))?;
        if mutable
            && !matches!(
                self.inference.resolve(&value.ty),
                Type::Reference(_, true) | Type::Error
            )
        {
            return Err(Diagnostic::of(
                DiagnosticKind::BorrowOfTemporary,
                "borrow requires a local place; bind the temporary with 'let' first",
                expression.span,
            ));
        }
        self.coerce_argument(value, expected)
    }

    pub(in crate::check) fn shared_reference(&self, expected: &Type) -> bool {
        matches!(self.inference.resolve(expected), Type::Reference(_, false))
    }

    pub(in crate::check) fn exclusive_reference(&self, expected: &Type) -> bool {
        matches!(self.inference.resolve(expected), Type::Reference(_, true))
    }

    pub(in crate::check) fn argument_hint(&self, actual: &Type, expected: &Type) -> Type {
        let actual = self.inference.resolve(actual);
        let expected = self.inference.resolve(expected);
        match (&actual, &expected) {
            (_, Type::Infer(_) | Type::Error) => expected,
            // A16 / A41: a fixed-length array keeps its type; `coerce_argument` slices it.
            (Type::FixedArray(..), Type::Reference(inner, false))
                if matches!(**inner, Type::Array(_)) =>
            {
                actual
            }
            (Type::FixedArray(..), Type::Reference(inner, true))
                if matches!(**inner, Type::ArrayView(_)) =>
            {
                actual
            }
            (Type::Reference(target, _), Type::Reference(inner, false))
                if matches!(**target, Type::FixedArray(..))
                    && matches!(**inner, Type::Array(_)) =>
            {
                actual
            }
            (Type::Reference(target, _), Type::Reference(inner, true))
                if matches!(**target, Type::FixedArray(..))
                    && matches!(**inner, Type::ArrayView(_)) =>
            {
                actual
            }
            (Type::Reference(_, mutable), Type::Reference(inner, _)) => {
                if actual == **inner {
                    actual
                } else {
                    Type::Reference(inner.clone(), *mutable)
                }
            }
            (Type::Reference(inner, mutable), _) => {
                Type::Reference(Box::new(self.argument_hint(inner, &expected)), *mutable)
            }
            // A27: the open type of a number literal never becomes a reference (no reference type
            // has an `Integer` or `Float` instance), so it takes the referenced type and is lent.
            (Type::Infer(_), Type::Reference(inner, _))
                if self.inference.is_numeric_literal(&actual) =>
            {
                (**inner).clone()
            }
            (Type::Infer(_) | Type::Error, _) => expected,
            (_, Type::Reference(inner, _)) => (**inner).clone(),
            _ => expected,
        }
    }

    /// A27: whether a call passed to a `ref T` parameter waits with its argument hint. Its result
    /// must be open, not the type of a number literal (`argument_hint` decides that one), and not
    /// shared with a local, whose uses in the arguments would see it.
    pub(in crate::check) fn defers_argument_hint(
        &mut self,
        result: &Type,
        expected: &Type,
    ) -> bool {
        if let (Type::Reference(..), Type::Infer(root)) = (
            self.inference.resolve(expected),
            self.inference.resolve(result),
        ) {
            !self.inference.is_numeric_literal(result) && !self.locals_mention(root)
        } else {
            false
        }
    }

    /// GA31: whether a call whose result is a function leaves the expected function type `hint` to
    /// `callback_adapter`, which runs after the arguments are checked, instead of taking it before
    /// them. That is when the adapter's first trial (GA29 D1) would not take `hint` as it is.
    fn leaves_hint_to_adapter(&self, result: &Type, hint: &Type, span: Span) -> bool {
        if !self.read_conventions {
            return false;
        }
        let (result, hint) = (self.inference.resolve(result), self.inference.resolve(hint));
        if !matches!((&result, &hint), (Type::Function(..), Type::Function(..))) {
            return false;
        }
        let mut exact = self.inference.clone();
        exact.unify(&result, &hint, &self.types, span).is_err() || !self.keeps_candidates(&exact)
    }

    /// GA46: whether a call whose open parameter meets `ref T` should retry without the early
    /// contextual hint when checking with the hint fails or produces an unsatisfiable reference
    /// constraint, preserving field-access and non-`Copy` lambdas while still adapting nested
    /// partial applications (`twice (add 3)`) and constrained lambdas (`twice (\x -> x + 1)`).
    fn retries_hint_with_adapter(&self, result: &Type, hint: &Type, arguments: &[Expr]) -> bool {
        if !self.read_conventions || arguments.is_empty() {
            return false;
        }
        let (result, hint) = (self.inference.resolve(result), self.inference.resolve(hint));
        let (Type::Function(result_params, _), Type::Function(hint_params, _)) = (&result, &hint)
        else {
            return false;
        };
        result_params.len() == hint_params.len()
            && result_params
                .iter()
                .zip(hint_params.iter())
                .any(|pair| matches!(pair, (Type::Infer(_), Type::Reference(_, false))))
    }

    /// Whether a local in scope, or an `@old` local, has a type that mentions the open `root`. It
    /// looks only at `open_locals`, and drops from it the locals that are closed or out of scope.
    pub(in crate::check) fn locals_mention(&mut self, root: usize) -> bool {
        if self
            .old_locals
            .iter()
            .any(|(_, local)| self.inference.mentions(&local.ty, root))
        {
            return true;
        }
        let mut index = 0;
        while let Some((id, key)) = self.open_locals.get(index) {
            let local = self
                .scopes
                .iter()
                .find_map(|scope| scope.get(key).filter(|local| local.id == *id));
            match local {
                Some(local) if self.inference.mentions(&local.ty, root) => return true,
                Some(local) if self.inference.is_open(&local.ty) => index += 1,
                _ => {
                    self.open_locals.swap_remove(index);
                }
            }
        }
        false
    }

    /// A27 / G99: applies a waiting argument hint before the argument `next` (`None`: after the
    /// last argument) when that argument could see the result. A result that the arguments made a
    /// value is lent by `coerce_argument` instead, as a value's is: unifying it with `ref T` would
    /// fail.
    pub(in crate::check) fn settle_argument_hint(
        &mut self,
        pending: &mut Option<PendingHint>,
        callee: &TypedExpr,
        result: &Type,
        next: Option<(&Type, &Expr, (usize, usize))>,
    ) -> Result<(), Diagnostic> {
        let Some(expected_hint) = pending.as_ref().map(|hint| hint.expected.clone()) else {
            return Ok(());
        };
        let actual = self.inference.resolve(result);
        if let (Type::Infer(root), Some((parameter, argument, constraints_from))) = (&actual, next)
            && !self.inference.is_numeric_literal(&actual)
        {
            let target = self.argument_hint(result, &expected_hint);
            if !self.argument_sees_result(*root, parameter, argument, &target, constraints_from) {
                return Ok(());
            }
        }
        self.settle_argument_hint_now(pending, callee, result)
    }

    pub(in crate::check) fn settle_argument_hint_now(
        &mut self,
        pending: &mut Option<PendingHint>,
        callee: &TypedExpr,
        result: &Type,
    ) -> Result<(), Diagnostic> {
        let Some(hint) = pending.take() else {
            return Ok(());
        };
        let actual = self.inference.resolve(result);
        if matches!(
            actual,
            Type::Infer(_)
                | Type::Reference(..)
                | Type::Error
                | Type::Application(..)
                | Type::Partial(_)
        ) {
            let target = self.argument_hint(result, &hint.expected);
            self.same(result, &target, hint.span).map_err(|error| {
                self.partial_application(error, &callee.ty, hint.passed, result, &target)
            })?;
        }
        Ok(())
    }

    pub(in crate::check) fn settle_place_argument_hint(
        &mut self,
        pending: PendingArgument<'_>,
        value_ty: &Type,
    ) -> Result<(), Diagnostic> {
        let Some(expected_hint) = pending.pending.as_ref().map(|hint| hint.expected.clone()) else {
            return Ok(());
        };
        let actual = self.inference.resolve(pending.result);
        let Type::Infer(root) = actual else {
            return self.settle_argument_hint_now(pending.pending, pending.callee, pending.result);
        };
        if self.inference.is_numeric_literal(&actual) {
            return self.settle_argument_hint_now(pending.pending, pending.callee, pending.result);
        }
        let settle = if self.locals_mention(root) {
            true
        } else {
            let parameter = self.inference.resolve(pending.parameter);
            let mut references = 0usize;
            let mut passed = &parameter;
            while let Type::Reference(inner, _) = passed {
                references += 1;
                passed = inner;
            }
            if matches!(passed, Type::Infer(id) if *id == root) {
                let resolved_val = self.inference.resolve(value_ty);
                let mut value_refs = 0usize;
                let mut cur = &resolved_val;
                while let Type::Reference(inner, _) = cur {
                    value_refs += 1;
                    cur = inner;
                }
                let target = self.argument_hint(pending.result, &expected_hint);
                let can_pass_ref = if references >= 1 {
                    value_refs >= references
                } else {
                    value_refs == 0
                        && !self.read_conventions
                        && !matches!(
                            pending.callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(_))
                                | TypedExprKind::Method(..)
                        )
                        && !self.parameters_wrap_result(root, pending.parameters)
                };
                can_pass_ref
                    && self.result_allows_reference(root, &target, pending.constraints_from)
            } else {
                false
            }
        };
        if settle {
            self.settle_argument_hint_now(pending.pending, pending.callee, pending.result)?;
        }
        Ok(())
    }

    /// A27 / G99: whether checking `argument` against `parameter` could see the open result `root`
    /// before `argument` itself is checked. Places routed through `place_argument` are checked
    /// without `parameter` first and settle in `settle_place_argument_hint` once their value type
    /// is known; a direct value expression (`0`, `"text"`, `a + b`, a call) passed to `'a` or
    /// `ref 'a` determines `'a` as a value instead of turning it into `ref T`.
    pub(in crate::check) fn argument_sees_result(
        &mut self,
        root: usize,
        parameter: &Type,
        argument: &Expr,
        target: &Type,
        constraints_from: (usize, usize),
    ) -> bool {
        if self.locals_mention(root) {
            return true;
        }
        let raw_parameter = parameter;
        let parameter = self.inference.resolve(parameter);
        let mut references = 0usize;
        let mut passed = &parameter;
        while let Type::Reference(inner, _) = passed {
            references += 1;
            passed = inner;
        }
        if matches!(passed, Type::Infer(id) if *id == root) {
            if self.routes_to_place_argument(argument, raw_parameter) {
                return false;
            }
            return Self::explicit_shared_borrows(argument) > references
                && self.result_allows_reference(root, target, constraints_from);
        }
        (matches!(passed, Type::Function(..)) && self.inference.mentions(passed, root))
            || (!Self::outer_type_argument(argument) && self.inference.mentions(&parameter, root))
    }

    pub(in crate::check) fn routes_to_place_argument(
        &self,
        argument: &Expr,
        parameter: &Type,
    ) -> bool {
        if parameter.contains_error()
            || (!self.names.anonymous_unions.is_empty()
                && self.anonymous_union_parameter(parameter))
        {
            return false;
        }
        matches!(
            argument.kind,
            ExprKind::Name(_)
                | ExprKind::QualifiedFunction(_)
                | ExprKind::TypeFunction(..)
                | ExprKind::TypeApply(..)
                | ExprKind::Field(..)
                | ExprKind::Index(..)
                | ExprKind::PostfixAt(..)
                | ExprKind::Slice { .. }
                | ExprKind::MultiIndex { .. }
                | ExprKind::Dereference(..)
        ) || (self.shared_reference(parameter)
            && matches!(
                argument.kind,
                ExprKind::If { .. }
                    | ExprKind::IfLet(..)
                    | ExprKind::Match { .. }
                    | ExprKind::Try(_)
                    | ExprKind::Block { .. }
                    | ExprKind::OptionalField(..)
                    | ExprKind::OptionalIndex(..)
                    | ExprKind::OptionalPostfixAt(..)
                    | ExprKind::OptionalPipe(..)
                    | ExprKind::ArenaCyclic(_)
            ))
    }

    pub(in crate::check) fn explicit_shared_borrows(mut argument: &Expr) -> usize {
        let mut borrows = 0usize;
        while let ExprKind::Borrow(inner, false, notation) = &argument.kind {
            borrows += 1;
            if *notation == Notation::Keyword {
                break;
            }
            argument = inner;
        }
        borrows
    }

    pub(in crate::check) fn parameters_wrap_result(
        &self,
        root: usize,
        parameters: &[Type],
    ) -> bool {
        parameters.iter().any(|parameter| {
            let parameter = self.inference.resolve(parameter);
            let mut inner = &parameter;
            while let Type::Reference(sub, _) = inner {
                inner = sub;
            }
            !matches!(inner, Type::Infer(id) if *id == root) && self.inference.mentions(inner, root)
        })
    }

    pub(in crate::check) fn result_allows_reference(
        &self,
        root: usize,
        target: &Type,
        (constraints_from, call_constraints_from): (usize, usize),
    ) -> bool {
        if !matches!(target, Type::Reference(..)) {
            return true;
        }
        self.constraints[constraints_from..].iter().all(|c| {
            !matches!(self.inference.resolve(&c.ty), Type::Infer(id) if id == root)
                || self
                    .classes
                    .has_direct_candidate(c.class, target, &self.types)
        }) && self.call_constraints[call_constraints_from..]
            .iter()
            .all(|(class, ty)| {
                !matches!(self.inference.resolve(ty), Type::Infer(id) if id == root)
                    || self
                        .classes
                        .has_direct_candidate(*class, target, &self.types)
            })
    }

    /// A place, or a keyword `ref` of any operand, which `argument` checks without the parameter's
    /// type and then coerces by its outer type only (`place_argument`).
    pub(in crate::check) fn outer_type_argument(argument: &Expr) -> bool {
        matches!(
            argument.kind,
            ExprKind::Name(_)
                | ExprKind::QualifiedFunction(_)
                | ExprKind::TypeFunction(..)
                | ExprKind::TypeApply(..)
                | ExprKind::Field(..)
                | ExprKind::Index(..)
                | ExprKind::PostfixAt(..)
                | ExprKind::Slice { .. }
                | ExprKind::MultiIndex { .. }
                | ExprKind::Dereference(..)
                | ExprKind::Borrow(_, false, Notation::Keyword)
        )
    }

    pub(in crate::check) fn coerce_argument(
        &mut self,
        mut value: TypedExpr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        // A24: a piped value meets an anonymous union parameter here.
        if !self.names.anonymous_unions.is_empty() && self.anonymous_union_parameter(expected) {
            value = self.conform_argument(value, expected)?;
        }
        let expected = self.inference.resolve(expected);
        let mut value = match self.coerce_slice_argument(value, &expected)? {
            Ok(converted) => return Ok(converted),
            Err(value) => value,
        };
        value = self.callable_effect(value, &expected)?;
        if self.read_conventions {
            let target = match &expected {
                Type::Reference(inner, false) if matches!(**inner, Type::Function(..)) => {
                    inner.as_ref()
                }
                _ => &expected,
            };
            if matches!(target, Type::Function(..)) {
                value = self.callback_adapter(value, target)?;
            }
        }
        let literal = self.inference.is_numeric_literal(&value.ty);
        // GA32: a value whose open type is already what the parameter refers to (`a + b` passed to
        // `ref 'a`, which `temporary_argument` checked against `'a`) is lent as it is: unifying
        // its type with `ref 'a` would make the type infinite.
        let referent = matches!(value.ty, Type::Infer(_))
            && matches!(&expected, Type::Reference(inner, _)
                if **inner == self.inference.resolve(&value.ty));
        if matches!(value.ty, Type::Infer(_)) && !literal && !referent {
            self.same(&value.ty, &expected, value.span)?;
            value.ty = self.inference.resolve(&value.ty);
        }
        if literal || referent || !matches!(value.ty, Type::Infer(_) | Type::Error) {
            match &expected {
                Type::Reference(inner, mutable) => {
                    if value.ty != **inner && !self.literal_match(&value.ty, inner) {
                        value = Self::reborrow_operand(value);
                    }
                    if *mutable {
                        Self::require_mutable_reference(&value)?;
                        Self::reject_packed_mutable_borrow(&value, &self.types)?;
                    }
                    let ty = Type::Reference(Box::new(value.ty.clone()), *mutable);
                    value = TypedExpr {
                        span: value.span,
                        kind: TypedExprKind::Borrow(Box::new(value), *mutable),
                        ty,
                    };
                }
                Type::Infer(_) | Type::Error => {}
                _ => value = Self::autoderef(value),
            }
        }
        self.finish_expression(value.kind, value.ty, Some(&expected), value.span)
    }

    pub(in crate::check) fn callback_parameter(ty: &Type, borrowed: bool) -> bool {
        match ty {
            Type::Function(parameters, _) => parameters
                .conventions
                .iter()
                .any(|convention| *convention != ParameterConvention::Own),
            Type::Reference(inner, false) => {
                (borrowed && matches!(**inner, Type::Function(..)))
                    || Self::callback_parameter(inner, false)
            }
            _ => false,
        }
    }

    pub(in crate::check) fn borrow_index_expression(
        &mut self,
        borrow_span: Span,
        value: &Expr,
        mutable: bool,
        notation: Notation,
        expected: Option<&Type>,
        shared_arg: bool,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let built_in_hint = match notation {
            Notation::Symbol => match expected {
                Some(reference) if reference.is_view() => None,
                Some(reference @ Type::Reference(_, expected_mutable))
                    if mutable == *expected_mutable =>
                {
                    reference.dereferenced()
                }
                Some(Type::Error) => Some(Type::Error),
                _ => None,
            },
            Notation::Keyword => None,
        };
        let cover = IndexBorrowCover::Direct {
            mutable,
            borrow_span,
            operand_span: value.span,
            notation,
        };
        let (indexed, absorbed) = match &value.kind {
            ExprKind::Index(base_expr, key_expr) | ExprKind::PostfixAt(key_expr, base_expr) => self
                .index_access(
                    value.span,
                    base_expr,
                    key_expr,
                    cover,
                    built_in_hint.as_ref(),
                    matches!(value.kind, ExprKind::PostfixAt(..)),
                )?,
            ExprKind::MultiIndex {
                value: base_expr,
                keys,
                borrow: None,
            } => self.multi_index(value.span, base_expr, keys, cover, built_in_hint.as_ref())?,
            _ => unreachable!("index operand checked"),
        };
        if absorbed {
            let absorbed_expected = if shared_arg { None } else { expected };
            let finished =
                self.finish_expression(indexed.kind, indexed.ty, absorbed_expected, borrow_span)?;
            return Ok((finished, true));
        }
        let value = match notation {
            Notation::Symbol => {
                let operator = Span {
                    start: borrow_span.start,
                    end: value.span.start.max(borrow_span.start),
                    source: borrow_span.source,
                };
                self.symbolic_borrows.push((indexed.ty.clone(), operator));
                indexed
            }
            Notation::Keyword => {
                if matches!(indexed.ty, Type::Infer(_)) {
                    self.undecided_borrows
                        .push((indexed.ty.clone(), indexed.span));
                }
                Self::reborrow_operand(indexed)
            }
        };
        let (kind, ty) = if mutable {
            Self::require_mutable_reference(&value)?;
            Self::reject_packed_mutable_borrow(&value, &self.types)?;
            Self::exclusive_borrow(value, expected)?
        } else {
            let ty = Type::Reference(Box::new(value.ty.clone()), false);
            (TypedExprKind::Borrow(Box::new(value), false), ty)
        };
        let finished = self.finish_expression(kind, ty, expected, borrow_span)?;
        Ok((finished, false))
    }

    pub(in crate::check) fn eval_index_base(
        &mut self,
        base_expr: &Expr,
        cover: IndexBorrowCover,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        self.eval_index_base_with_spine(base_expr, cover, false)
    }

    pub(in crate::check) fn eval_index_base_with_spine(
        &mut self,
        base_expr: &Expr,
        cover: IndexBorrowCover,
        mut_spine: bool,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        let inner_cover = match cover {
            IndexBorrowCover::Uncovered => None,
            IndexBorrowCover::Direct { mutable, .. } => Some(IndexBorrowCover::ChainInner {
                mutable,
                compound_op: None,
            }),
            IndexBorrowCover::ChainInner {
                mutable,
                compound_op,
            } => Some(IndexBorrowCover::ChainInner {
                mutable,
                compound_op,
            }),
        };
        if let Some(inner_cover) = inner_cover {
            let inner_mut = matches!(
                inner_cover,
                IndexBorrowCover::ChainInner { mutable: true, .. }
            );
            match &base_expr.kind {
                ExprKind::Index(inner_base, inner_key)
                | ExprKind::PostfixAt(inner_key, inner_base) => {
                    let (expr, absorbed) = self.index_access_inner(
                        base_expr.span,
                        inner_base,
                        inner_key,
                        inner_cover,
                        None,
                        matches!(base_expr.kind, ExprKind::PostfixAt(..)),
                    )?;
                    return Ok((expr, absorbed));
                }
                ExprKind::MultiIndex {
                    value: inner_base,
                    keys: inner_keys,
                    borrow: None,
                } => {
                    let (expr, absorbed) = self.multi_index_inner(
                        base_expr.span,
                        inner_base,
                        inner_keys,
                        inner_cover,
                        None,
                    )?;
                    return Ok((expr, absorbed));
                }
                ExprKind::Slice {
                    value: inner_base,
                    range: inner_range,
                    mutable: slot,
                } if inner_mut || matches!(slot, Some(false) | None) => {
                    let (expr, absorbed) = self.slice_expr_inner(
                        inner_base,
                        inner_range,
                        inner_mut,
                        base_expr.span,
                        inner_cover,
                        None,
                    )?;
                    return Ok((expr, absorbed));
                }
                _ => {}
            }
        }
        let propagate_mut = mut_spine
            || (self.read_conventions
                && matches!(
                    cover,
                    IndexBorrowCover::Direct { mutable: true, .. }
                        | IndexBorrowCover::ChainInner { mutable: true, .. }
                ));
        if propagate_mut {
            self.in_mut_place_spine = true;
        }
        Ok((self.expression(base_expr, None)?, ChainBaseKind::None))
    }

    pub(in crate::check) fn is_builtin_six_indexable(ty: &Type) -> bool {
        matches!(
            ty,
            Type::Array(_)
                | Type::List(_)
                | Type::Vec(_)
                | Type::FixedArray(..)
                | Type::String
                | Type::Utf8String
        )
    }

    pub(in crate::check) fn std_slice_union(&self, short: &str) -> Option<usize> {
        let target = format!("Slice.{short}");
        self.types
            .unions
            .iter()
            .position(|u| u.origin == ModuleOrigin::Std && u.name == target)
    }

    pub(in crate::check) fn std_slice_pos_type(&self) -> Option<(usize, Type)> {
        let id = self.std_slice_union("Pos")?;
        Some((id, Type::Union(id, Box::new([]))))
    }

    pub(in crate::check) fn is_std_slice_sel(&self, ty: &Type) -> bool {
        let resolved = self.inference.resolve(ty);
        self.std_slice_union("Sel")
            .is_some_and(|id| matches!(resolved, Type::Union(uid, _) if uid == id))
    }

    pub(in crate::check) fn std_selector_unions(&self) -> Vec<usize> {
        ["Axis", "Sel", "Pos"]
            .into_iter()
            .filter_map(|short| self.std_slice_union(short))
            .collect()
    }

    pub(in crate::check) fn is_std_matrix_family(&self, ty: &Type) -> bool {
        matches!(
            self.inference.resolve(ty),
            Type::Record(rec_id, _)
                if self.types.records[rec_id].origin == ModuleOrigin::Std
                    && matches!(
                        self.types.records[rec_id].name.as_str(),
                        "Matrix.Matrix" | "MatrixView.MatrixView" | "MatrixView.Mut"
                    )
        )
    }

    pub(in crate::check) fn construct_union_unit(
        union_id: usize,
        case_id: usize,
        ty: Type,
        span: Span,
    ) -> TypedExpr {
        TypedExpr {
            kind: TypedExprKind::Construct {
                union_id,
                case_id,
                payload: None,
            },
            ty,
            span,
        }
    }

    pub(in crate::check) fn construct_union_payload(
        union_id: usize,
        case_id: usize,
        ty: Type,
        payload: TypedExpr,
        span: Span,
    ) -> TypedExpr {
        TypedExpr {
            kind: TypedExprKind::Construct {
                union_id,
                case_id,
                payload: Some(Box::new(payload)),
            },
            ty,
            span,
        }
    }

    pub(in crate::check) fn window_i64_bound(
        &mut self,
        expr: &Expr,
    ) -> Result<TypedExpr, Diagnostic> {
        let was_recovering = std::mem::replace(&mut self.recovering, false);
        let res = self.expression(expr, Some(&Type::I64));
        self.recovering = was_recovering;
        match res {
            Ok(typed) => Ok(typed),
            Err(diag) => {
                if diag.code == "E1003" {
                    Err(diag.with_help("Tensor and Matrix positions are i64; write 'a as i64'"))
                } else {
                    Err(diag)
                }
            }
        }
    }

    pub(in crate::check) fn one_component_from_end_key(
        &mut self,
        self_ty: &Type,
        mutable: bool,
        offset: &Expr,
        span: Span,
    ) -> Result<Option<TypedExpr>, Diagnostic> {
        let Some((pos_uid, pos_ty)) = self.std_slice_pos_type() else {
            return Ok(None);
        };
        if self.classes.has_exact_index_key(
            self_ty,
            mutable,
            &pos_ty,
            &mut self.inference,
            &self.types,
        ) {
            self.negative_from_end_warning(offset);
            let off = self.window_i64_bound(offset)?;
            if off.ty.contains_error() {
                return Ok(Some(TypedExpr::error(span)));
            }
            return Ok(Some(Self::construct_union_payload(
                pos_uid, 1, pos_ty, off, span,
            )));
        }
        let arr_pos_ty = Type::Array(Box::new(pos_ty.clone()));
        if self.classes.has_exact_index_key(
            self_ty,
            mutable,
            &arr_pos_ty,
            &mut self.inference,
            &self.types,
        ) {
            self.negative_from_end_warning(offset);
            let off = self.window_i64_bound(offset)?;
            if off.ty.contains_error() {
                return Ok(Some(TypedExpr::error(span)));
            }
            let elem = Self::construct_union_payload(pos_uid, 1, pos_ty, off, span);
            return Ok(Some(TypedExpr {
                kind: TypedExprKind::Array(vec![elem]),
                ty: arr_pos_ty,
                span,
            }));
        }
        Ok(None)
    }

    pub(in crate::check) fn is_std_arena(&self, ty: &Type) -> Option<Type> {
        match self.inference.resolve(ty) {
            Type::Record(rec_id, args)
                if self.types.records[rec_id].origin == ModuleOrigin::Std
                    && self.types.records[rec_id].name == "Arena.Arena"
                    && args.len() == 1 =>
            {
                Some(args[0].clone())
            }
            _ => None,
        }
    }

    pub(in crate::check) fn is_std_arena_handle(&self, ty: &Type) -> Option<Type> {
        match self.inference.resolve(ty) {
            Type::Record(rec_id, args)
                if self.types.records[rec_id].origin == ModuleOrigin::Std
                    && self.types.records[rec_id].name == "Arena.Handle"
                    && args.len() == 1 =>
            {
                Some(args[0].clone())
            }
            _ => None,
        }
    }

    pub(in crate::check) fn std_arena_handle_type(&self, elem_ty: Type) -> Option<Type> {
        let id = self
            .types
            .records
            .iter()
            .position(|r| r.origin == ModuleOrigin::Std && r.name == "Arena.Handle")?;
        Some(Type::Record(id, Box::new([elem_ty])))
    }

    pub(in crate::check) fn is_arena_at_deref(&self, expr: &TypedExpr) -> bool {
        let arena_at = self.names.functions.get("Arena.at").map(|info| info.id);
        let Some(at_id) = arena_at else {
            return false;
        };
        let mut cur = expr;
        while let TypedExprKind::Field(inner, _) | TypedExprKind::Index(inner, _) = &cur.kind {
            cur = inner;
        }
        let TypedExprKind::Dereference(inner) = &cur.kind else {
            return false;
        };
        let mut ref_expr = inner.as_ref();
        while let TypedExprKind::Block { result, .. } = &ref_expr.kind {
            ref_expr = result.as_ref();
        }
        matches!(
            &ref_expr.kind,
            TypedExprKind::Call(callee, _)
                if matches!(
                    &callee.kind,
                    TypedExprKind::Function(FunctionRef::User(id))
                        | TypedExprKind::GenericFunction(id, _)
                        if *id == at_id
                )
        )
    }

    /// Checks `base_expr[key_expr]` under `cover`. Returns `(typed_expr, absorbed_ref)` where
    /// `absorbed_ref` is `true` when an enclosing `ref` / `ref mut` was absorbed by a
    /// base-borrowing `Index` or `IndexBorrowMut`.
    pub(in crate::check) fn index_access(
        &mut self,
        span: Span,
        base_expr: &Expr,
        key_expr: &Expr,
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
        key_first: bool,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        self.index_access_with_spine(
            span,
            base_expr,
            key_expr,
            cover,
            built_in_expected,
            false,
            key_first,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn index_access_with_spine(
        &mut self,
        span: Span,
        base_expr: &Expr,
        key_expr: &Expr,
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
        mut_spine: bool,
        key_first: bool,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let (expr, chain_kind) = self.index_access_inner_with_spine(
            span,
            base_expr,
            key_expr,
            cover,
            built_in_expected,
            mut_spine,
            key_first,
        )?;
        Ok((expr, chain_kind != ChainBaseKind::None))
    }

    pub(in crate::check) fn index_access_inner(
        &mut self,
        span: Span,
        base_expr: &Expr,
        key_expr: &Expr,
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
        key_first: bool,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        self.index_access_inner_with_spine(
            span,
            base_expr,
            key_expr,
            cover,
            built_in_expected,
            false,
            key_first,
        )
    }

    /// `key_first` (A56) is set for `key@[container]`: the checks are those of `container[key]`,
    /// and the key is evaluated before the container.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn index_access_inner_with_spine(
        &mut self,
        span: Span,
        base_expr: &Expr,
        key_expr: &Expr,
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
        mut_spine: bool,
        key_first: bool,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        let (raw_base, chain_kind) =
            self.eval_index_base_with_spine(base_expr, cover, mut_spine)?;
        let is_mut = mut_spine
            || matches!(
                cover,
                IndexBorrowCover::Direct { mutable: true, .. }
                    | IndexBorrowCover::ChainInner { mutable: true, .. }
            );
        let value = if is_mut {
            Self::autoderef(raw_base)
        } else {
            self.autoderef_read(raw_base, span)
        };
        if value.ty.contains_error() {
            return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
        }
        let built_in_ty = match &value.ty {
            Type::Array(element)
            | Type::List(element)
            | Type::Vec(element)
            | Type::FixedArray(element, _) => Some((**element).clone()),
            Type::String => Some(Type::Integer(16, false)),
            Type::Utf8String => Some(Type::Integer(8, false)),
            _ => None,
        };
        if let Some(ty) = built_in_ty {
            let index = if let ExprKind::FromEnd(offset) = &key_expr.kind {
                self.negative_from_end_warning(offset);
                let offset = self.bound_operand(offset)?;
                TypedExpr {
                    kind: TypedExprKind::FromEnd {
                        offset: Box::new(offset),
                        after: false,
                    },
                    ty: Type::I64,
                    span: key_expr.span,
                }
            } else {
                self.negative_index_warning(key_expr);
                self.index_operand(key_expr)?
            };
            let expected = match cover {
                IndexBorrowCover::Uncovered | IndexBorrowCover::Direct { .. } => built_in_expected,
                IndexBorrowCover::ChainInner { .. } => None,
            };
            // A built-in element is read base first. Where the order can be told, a value that
            // is read goes behind its key, which is bound to a local first. An element that
            // stays a place (it is written, borrowed, or not Copy) cannot sit in such a block:
            // it keeps the base-first node when its container is a variable, a field of one,
            // or the target of an immutable reference, which no key can redirect and which the
            // ownership pass lends across the key (a key that changes it is `E1014`, never an
            // evaluation out of order). Any other container is rejected.
            let reads_value = !is_mut
                && matches!(cover, IndexBorrowCover::Uncovered)
                && (!value.is_place() || self.is_known_copy(&ty));
            let observable = key_first && self.key_first_order_observable(&index, &value);
            if observable && !reads_value && !self.is_simple_index_place(&value) {
                return Err(Diagnostic::of(
                    DiagnosticKind::PostfixAtPlaceOrder,
                    "'@[...]' cannot evaluate this key before this container where the element stays a place (it is written, borrowed, or not Copy)",
                    span,
                )
                .with_help("bind the key to an immutable 'let' first, then write 'k@[...]'"));
            }
            let kind = if observable && reads_value {
                let key_ty = self.inference.resolve(&index.ty);
                let key_span = index.span;
                let key_local = self.index_generated_local("$at.key.", key_ty.clone(), key_span);
                let key_use = TypedExpr {
                    kind: TypedExprKind::Local(key_local.id),
                    ty: key_ty,
                    span: key_span,
                };
                TypedExprKind::Block {
                    bindings: vec![(key_local, index)],
                    result: Box::new(TypedExpr {
                        kind: TypedExprKind::Index(Box::new(value), Box::new(key_use)),
                        ty: ty.clone(),
                        span,
                    }),
                }
            } else {
                TypedExprKind::Index(Box::new(value), Box::new(index))
            };
            let finished = self.finish_expression(kind, ty, expected, span)?;
            return Ok((finished, ChainBaseKind::None));
        }
        let self_ty = self.inference.resolve(&value.ty);
        let expected_after = match cover {
            IndexBorrowCover::Uncovered => built_in_expected,
            IndexBorrowCover::Direct { .. } | IndexBorrowCover::ChainInner { .. } => None,
        };
        let outer_brackets = format!("[{}]", Self::render_chain_expr(key_expr));
        if let Some(elem_ty) = self.is_std_arena(&self_ty)
            && !matches!(key_expr.kind, ExprKind::FromEnd(_))
        {
            let key = self.expression(key_expr, None)?;
            if key.ty.contains_error() {
                return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
            }
            let key_resolved = self.inference.resolve(&key.ty);
            if self.is_std_arena_handle(&key_resolved).is_some()
                || (matches!(key_resolved, Type::Infer(_))
                    && !self.inference.is_numeric_literal(&key_resolved))
            {
                let handle_ty = self
                    .std_arena_handle_type(elem_ty.clone())
                    .expect("Arena loaded implies Arena.Handle loaded");
                self.same(&key.ty, &handle_ty, key.span)?;
                if matches!(cover, IndexBorrowCover::Uncovered) {
                    let elem_ty = self.inference.resolve(&elem_ty);
                    let arena_ty = self.inference.resolve(&value.ty);
                    let use_mut = mut_spine;
                    let fn_name = if use_mut { "Arena.at_mut" } else { "Arena.at" };
                    let fn_id = self.names.functions[fn_name].id;
                    let (callee_kind, callee_ty) = self.function(fn_id, span)?;
                    if let TypedExprKind::GenericFunction(_, ref targs) = callee_kind
                        && let Some(first) = targs.first()
                    {
                        self.same(first, &elem_ty, span)?;
                    }
                    let callee_ty = self.inference.resolve(&callee_ty);
                    let ref_elem_ty = Type::Reference(Box::new(elem_ty.clone()), use_mut);
                    let mut bindings = Vec::new();
                    let val_span = value.span;
                    let base_arg = if use_mut {
                        Self::require_mutable_reference(&value)?;
                        // `Arena.at_mut key (ref mut base)` takes its key first and has no guard
                        // of an index method, so a base that stays in place (`deref r`,
                        // `r.nodes`) is pinned too when the key redirects it (G86); bracket writes
                        // also record their call span for a shared guard on the base (GD88).
                        let pinned = !key_first && Self::key_redirects_place(&key, &value);
                        if !key_first && !key.is_index_const() {
                            self.arena_bracket_writes
                                .push((span.source, span.start, span.end));
                        }
                        let hoisted = if pinned
                            || (!key_first
                                && !key.is_index_const()
                                && !Self::is_mut_target_simple_or_d9(&value))
                        {
                            self.hoist_index_mut_place(value, pinned, &mut bindings)
                        } else {
                            value
                        };
                        let h_span = hoisted.span;
                        TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(hoisted), true),
                            ty: Type::Reference(Box::new(arena_ty), true),
                            span: h_span,
                        }
                    } else if !value.is_place() {
                        if constants::constant_id(&value)
                            .is_none_or(|id| !self.names.constants.contains(&id))
                        {
                            self.explicit_rvalue_borrows
                                .push((span.source, span.start, span.end));
                        }
                        TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(value), false),
                            ty: Type::Reference(Box::new(arena_ty), false),
                            span,
                        }
                    } else {
                        // `Arena.at key (ref base)` takes its arguments key first, which is the
                        // order of `key@[base]` (A56); `base[key]` borrows its base before the key.
                        let hoisted = if !key_first && !key.is_index_const() {
                            self.hoist_index_read_place(value, &mut bindings)
                        } else {
                            value
                        };
                        TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(hoisted), false),
                            ty: Type::Reference(Box::new(arena_ty), false),
                            span: val_span,
                        }
                    };
                    let call = TypedExpr {
                        kind: TypedExprKind::Call(
                            Box::new(TypedExpr {
                                kind: callee_kind,
                                ty: callee_ty,
                                span,
                            }),
                            vec![key, base_arg],
                        ),
                        ty: ref_elem_ty.clone(),
                        span,
                    };
                    let ref_expr = if bindings.is_empty() {
                        call
                    } else {
                        TypedExpr {
                            kind: TypedExprKind::Block {
                                bindings,
                                result: Box::new(call),
                            },
                            ty: ref_elem_ty,
                            span,
                        }
                    };
                    let finished = self.finish_expression(
                        TypedExprKind::Dereference(Box::new(ref_expr)),
                        elem_ty,
                        expected_after,
                        span,
                    )?;
                    return Ok((finished, ChainBaseKind::None));
                }
                return self.index_access_typed(
                    span,
                    base_expr,
                    &outer_brackets,
                    value,
                    key,
                    cover,
                    chain_kind,
                    false,
                    expected_after,
                    key_first,
                );
            }
            return self.index_access_typed(
                span,
                base_expr,
                &outer_brackets,
                value,
                key,
                cover,
                chain_kind,
                false,
                expected_after,
                key_first,
            );
        }
        if let ExprKind::FromEnd(offset) = &key_expr.kind {
            if let Some(key) =
                self.one_component_from_end_key(&self_ty, false, offset, key_expr.span)?
            {
                if key.ty.contains_error() {
                    return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
                }
                return self.index_access_typed(
                    span,
                    base_expr,
                    &outer_brackets,
                    value,
                    key,
                    cover,
                    chain_kind,
                    false,
                    expected_after,
                    key_first,
                );
            }
            if self.is_std_matrix_family(&self_ty) {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    format!(
                        "no instance for Index<{}, Slice.Pos>; define an instance or use a supported key type",
                        self_ty.display_with(self.names)
                    ),
                    span,
                )
                .with_help("write 'ref m[i, ..]' for a row"));
            }
            return Err(Diagnostic::of(
                DiagnosticKind::FromEndNeedsLength,
                format!(
                    "'^' counts from the end of an array, a list, a Vec, a string, a utf8string or a fixed-length array, not of {}",
                    self_ty.display_with(self.names)
                ),
                key_expr.span,
            ));
        }
        let hint = self
            .classes
            .index_key_hint(&self_ty, false, &mut self.inference, &self.types);
        let key = if self.is_std_matrix_family(&self_ty)
            && !matches!(key_expr.kind, ExprKind::Tuple(_))
            && hint.is_some()
        {
            let was_recovering = std::mem::replace(&mut self.recovering, false);
            let res = self.expression(key_expr, hint.as_ref());
            self.recovering = was_recovering;
            match res {
                Ok(key) => key,
                Err(diag) => return Err(diag.with_help("write 'ref m[i, ..]' for a row")),
            }
        } else {
            self.expression(key_expr, hint.as_ref())?
        };
        if key.ty.contains_error() {
            return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
        }
        if self.is_std_slice_sel(&key.ty) {
            let direct = self.classes.resolve_index(
                &self_ty,
                &key.ty,
                false,
                &mut self.inference,
                &self.constraints,
                &self.types,
                self.names,
                span,
                key.span,
            )?;
            if direct.is_none()
                && let Some(wrapped) =
                    self.wrap_window_sels_opt(vec![key.clone()], &self_ty, key.span)
            {
                return self.index_access_typed(
                    span,
                    base_expr,
                    &outer_brackets,
                    value,
                    wrapped,
                    cover,
                    chain_kind,
                    false,
                    expected_after,
                    key_first,
                );
            }
        }
        self.index_access_typed(
            span,
            base_expr,
            &outer_brackets,
            value,
            key,
            cover,
            chain_kind,
            false,
            expected_after,
            key_first,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn index_access_typed(
        &mut self,
        span: Span,
        base_expr: &Expr,
        outer_brackets: &str,
        value: TypedExpr,
        key: TypedExpr,
        cover: IndexBorrowCover,
        chain_kind: ChainBaseKind,
        multi_all_expr: bool,
        expected: Option<&Type>,
        key_first: bool,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        // The calls below take the key before the base, which is the order of `key@[base]`
        // (A56): only `base[key]` has to hoist its base in front of the key.
        let base_first = !key_first && !key.is_index_const();
        let self_ty = self.inference.resolve(&value.ty);
        let wants_mut_window = matches!(
            cover,
            IndexBorrowCover::Direct { mutable: true, .. }
                | IndexBorrowCover::ChainInner { mutable: true, .. }
        );
        if wants_mut_window
            && let Some(resolved) = self.classes.resolve_index_borrow_mut(
                &self_ty,
                &key.ty,
                &mut self.inference,
                &self.constraints,
                &self.types,
                self.names,
                span,
                key.span,
            )?
        {
            Self::require_mutable_reference(&value)?;
            self.constraints.extend(resolved.constraints);
            let callee_kind = if resolved.type_args.is_empty() {
                TypedExprKind::Function(FunctionRef::User(resolved.function))
            } else {
                TypedExprKind::GenericFunction(resolved.function, resolved.type_args)
            };
            let mut bindings = Vec::new();
            let key = if key_first {
                self.bind_key_first(key, &mut bindings)
            } else {
                key
            };
            let key_span = key.span;
            let key_ty = self.inference.resolve(&key.ty);
            let base_arg = if let TypedExprKind::Dereference(inner) = &value.kind
                && matches!(inner.ty, Type::Reference(_, true))
            {
                let inner = (**inner).clone();
                let ref_expr = if base_first && !Self::is_local_ref_chain(&inner) {
                    self.bind_mut_ref_arg("$index.ref.", inner, &mut bindings)
                } else {
                    inner
                };
                Self::reborrow_mut_ref(ref_expr)
            } else {
                let hoisted = if base_first && !Self::is_mut_target_simple_or_d9(&value) {
                    let pinned = Self::key_redirects_place(&key, &value);
                    self.hoist_index_mut_place(value, pinned, &mut bindings)
                } else {
                    value
                };
                if chain_kind == ChainBaseKind::MutWindow {
                    let inner_text = Self::render_chain_expr(base_expr);
                    let help = if let IndexBorrowCover::ChainInner {
                        compound_op: Some(op),
                        ..
                    } = cover
                    {
                        format!(
                            "bind the inner window first: 'let mut w = ref mut {inner_text}', then 'w{outer_brackets} {} ...'",
                            op.compound_symbol()
                        )
                    } else {
                        format!(
                            "bind the inner window first: 'let mut w = ref mut {inner_text}', then 'ref mut w{outer_brackets}'"
                        )
                    };
                    self.chained_window_helps.push((
                        (hoisted.span.source, hoisted.span.start, hoisted.span.end),
                        help,
                    ));
                }
                let h_span = hoisted.span;
                let h_ty = self.inference.resolve(&hoisted.ty);
                TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(hoisted), true),
                    ty: Type::Reference(Box::new(h_ty), true),
                    span: h_span,
                }
            };
            let call = TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: callee_kind,
                    ty: resolved.call_signature,
                    span,
                }),
                vec![
                    TypedExpr {
                        kind: TypedExprKind::BorrowOperand(Box::new(key)),
                        ty: Type::Reference(Box::new(key_ty), false),
                        span: key_span,
                    },
                    base_arg,
                ],
            );
            let kind = if bindings.is_empty() {
                call
            } else {
                TypedExprKind::Block {
                    bindings,
                    result: Box::new(TypedExpr {
                        kind: call,
                        ty: resolved.output_ty.clone(),
                        span,
                    }),
                }
            };
            let finished = self.finish_expression(kind, resolved.output_ty, expected, span)?;
            return Ok((finished, ChainBaseKind::MutWindow));
        }

        let Some(resolved) = self.classes.resolve_index(
            &self_ty,
            &key.ty,
            false,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            span,
            key.span,
        )?
        else {
            let key_ty = self.inference.resolve(&key.ty);
            if self
                .classes
                .has_index_instances(&self_ty, false, &mut self.inference, &self.types)
            {
                let mut diag = Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    format!(
                        "no instance for Index<{}, {}>; define an instance or use a supported key type",
                        self_ty.display_with(self.names),
                        key_ty.display_with(self.names)
                    ),
                    span,
                );
                if !multi_all_expr
                    && self.is_std_matrix_family(&self_ty)
                    && !matches!(key_ty, Type::Tuple(_))
                {
                    diag = diag.with_help("write 'ref m[i, ..]' for a row");
                }
                return Err(diag);
            }
            return Err(Diagnostic::of(
                DiagnosticKind::IndexNonIndexable,
                "indexing requires an array, list, string, utf8string, or a type implementing Index",
                value.span,
            ));
        };

        let inner_was_view = chain_kind != ChainBaseKind::None;
        if resolved.borrows_base {
            match cover {
                IndexBorrowCover::Uncovered => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::IndexViewRequiresRef,
                        format!(
                            "this index gives {}, which borrows its base; write 'ref' before it",
                            resolved.output_ty.display_with(self.names)
                        ),
                        span,
                    )
                    .with_help(
                        "an index whose result borrows its base is written like an array slice, for example 'ref t[[...]]'",
                    )
                    .fix(
                        "wrap the index expression in '(ref ...)'",
                        crate::diagnostic::Applicability::Certain,
                        vec![
                            crate::diagnostic::Edit {
                                span: Span {
                                    start: span.start,
                                    end: span.start,
                                    source: span.source,
                                },
                                text: "(ref ".to_owned(),
                            },
                            crate::diagnostic::Edit {
                                span: Span {
                                    start: span.end,
                                    end: span.end,
                                    source: span.source,
                                },
                                text: ")".to_owned(),
                            },
                        ],
                    ));
                }
                IndexBorrowCover::Direct {
                    mutable: true,
                    borrow_span,
                    operand_span,
                    notation,
                } => {
                    let prefix_span = Span {
                        start: borrow_span.start,
                        end: operand_span.start.max(borrow_span.start),
                        source: borrow_span.source,
                    };
                    let mut edits = Vec::new();
                    let new_prefix = match (notation, borrow_span.end > operand_span.end) {
                        (Notation::Keyword, false) => "ref ",
                        (Notation::Keyword, true) => "(ref ",
                        (Notation::Symbol, false) => "&",
                        (Notation::Symbol, true) => "(&",
                    };
                    edits.push(crate::diagnostic::Edit {
                        span: prefix_span,
                        text: new_prefix.to_owned(),
                    });
                    if borrow_span.end > operand_span.end {
                        edits.push(crate::diagnostic::Edit {
                            span: Span {
                                start: operand_span.end,
                                end: borrow_span.end,
                                source: borrow_span.source,
                            },
                            text: ")".to_owned(),
                        });
                    }
                    let mut diag = Diagnostic::of(
                        DiagnosticKind::IndexViewNotWritable,
                        format!(
                            "'ref mut' cannot take a writable window from this index; it gives {}, a shared borrow of its base",
                            resolved.output_ty.display_with(self.names)
                        ),
                        borrow_span,
                    )
                    .fix(
                        "replace 'ref mut' with 'ref'",
                        crate::diagnostic::Applicability::Likely,
                        edits,
                    );
                    if self.is_std_slice_axis_array(&key.ty) {
                        diag = diag.with_help(
                            "use Slice.Sel keys for a writable window, for example 'ref mut t[1..<3, ..]' in edition 2028",
                        );
                    }
                    return Err(diag);
                }
                IndexBorrowCover::ChainInner {
                    mutable: true,
                    compound_op,
                } => {
                    let message = match compound_op {
                        Some(op) => format!(
                            "'{}' cannot write through this index; it gives {}, a shared borrow of its base",
                            op.compound_symbol(),
                            resolved.output_ty.display_with(self.names)
                        ),
                        None => format!(
                            "'ref mut' cannot take a writable window from this index; it gives {}, a shared borrow of its base",
                            resolved.output_ty.display_with(self.names)
                        ),
                    };
                    let mut diag =
                        Diagnostic::of(DiagnosticKind::IndexViewNotWritable, message, span);
                    if self.is_std_slice_axis_array(&key.ty) {
                        diag = diag.with_help(
                            "use Slice.Sel keys for a writable window, for example 'ref mut t[1..<3, ..]' in edition 2028",
                        );
                    }
                    return Err(diag);
                }
                IndexBorrowCover::Direct { mutable: false, .. }
                | IndexBorrowCover::ChainInner { mutable: false, .. } => {}
            }
        } else if let IndexBorrowCover::Direct {
            mutable,
            borrow_span,
            operand_span,
            ..
        } = cover
        {
            let kw = if mutable { "ref mut" } else { "ref" };
            let mut diag = Diagnostic::of(
                DiagnosticKind::IndexRefOnValue,
                format!(
                    "this index gives a value of type {}, not a borrow of its base; remove '{kw}'",
                    resolved.output_ty.display_with(self.names)
                ),
                borrow_span,
            );
            if inner_was_view {
                diag = diag.with_help("put 'ref' on the window only: '(ref t[[...]])[[...]]'");
                if !mutable
                    && borrow_span.end == operand_span.end
                    && value.span.end <= operand_span.end
                {
                    diag = diag.fix(
                        "put 'ref' on the inner window only",
                        crate::diagnostic::Applicability::Likely,
                        vec![
                            crate::diagnostic::Edit {
                                span: Span {
                                    start: borrow_span.start,
                                    end: borrow_span.start,
                                    source: borrow_span.source,
                                },
                                text: "(".to_owned(),
                            },
                            crate::diagnostic::Edit {
                                span: Span {
                                    start: value.span.end,
                                    end: value.span.end,
                                    source: borrow_span.source,
                                },
                                text: ")".to_owned(),
                            },
                        ],
                    );
                }
            } else {
                let mut edits = vec![crate::diagnostic::Edit {
                    span: Span {
                        start: borrow_span.start,
                        end: operand_span.start.max(borrow_span.start),
                        source: borrow_span.source,
                    },
                    text: String::new(),
                }];
                if borrow_span.end > operand_span.end {
                    edits.push(crate::diagnostic::Edit {
                        span: Span {
                            start: operand_span.end,
                            end: borrow_span.end,
                            source: borrow_span.source,
                        },
                        text: String::new(),
                    });
                }
                if multi_all_expr && !mutable {
                    diag =
                        diag.with_help("add a range component such as 'ref t[i, ..]' for a window");
                }
                diag = diag.fix(
                    format!("remove '{kw}'"),
                    crate::diagnostic::Applicability::Likely,
                    edits,
                );
            }
            return Err(diag);
        }

        self.constraints.extend(resolved.constraints);
        let callee_kind = if resolved.type_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(resolved.function))
        } else {
            TypedExprKind::GenericFunction(resolved.function, resolved.type_args)
        };
        let mut bindings = Vec::new();
        let key = if key_first {
            self.bind_key_first(key, &mut bindings)
        } else {
            key
        };
        let key_span = key.span;
        let key_ty = self.inference.resolve(&key.ty);
        let val_span = value.span;
        let val_ty = self.inference.resolve(&value.ty);
        let (value, temp_base) = if !base_first || self.is_simple_index_place(&value) {
            (value, false)
        } else if !value.is_place() {
            let base_local =
                self.index_generated_local(TEMP_INDEX_BASE_PREFIX, val_ty.clone(), val_span);
            let base_id = base_local.id;
            bindings.push((base_local, value));
            (
                TypedExpr {
                    kind: TypedExprKind::Local(base_id),
                    ty: val_ty.clone(),
                    span: val_span,
                },
                true,
            )
        } else {
            (self.hoist_index_read_place(value, &mut bindings), false)
        };
        let base_kind = if resolved.borrows_base && value.is_place() && !temp_base {
            TypedExprKind::Borrow(Box::new(value), false)
        } else {
            TypedExprKind::BorrowOperand(Box::new(value))
        };
        let call = TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: callee_kind,
                ty: resolved.call_signature,
                span,
            }),
            vec![
                TypedExpr {
                    kind: TypedExprKind::BorrowOperand(Box::new(key)),
                    ty: Type::Reference(Box::new(key_ty), false),
                    span: key_span,
                },
                TypedExpr {
                    kind: base_kind,
                    ty: Type::Reference(Box::new(val_ty), false),
                    span: val_span,
                },
            ],
        );
        let kind = if bindings.is_empty() {
            call
        } else {
            TypedExprKind::Block {
                bindings,
                result: Box::new(TypedExpr {
                    kind: call,
                    ty: resolved.output_ty.clone(),
                    span,
                }),
            }
        };
        let finished = self.finish_expression(kind, resolved.output_ty, expected, span)?;
        let ret_chain = if resolved.borrows_base {
            ChainBaseKind::SharedView
        } else {
            ChainBaseKind::None
        };
        Ok((finished, ret_chain))
    }

    fn resolve_index_mut_target(
        &mut self,
        span: Span,
        inner_ty: &Type,
        key: &TypedExpr,
    ) -> Result<polymorph::ResolvedIndex, Diagnostic> {
        let Some(resolved) = self.classes.resolve_index(
            inner_ty,
            &key.ty,
            true,
            &mut self.inference,
            &self.constraints,
            &self.types,
            self.names,
            span,
            key.span,
        )?
        else {
            let key_ty = self.inference.resolve(&key.ty);
            return Err(Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for IndexMut<{}, {}>; define an instance or use a supported key type",
                    inner_ty.display_with(self.names),
                    key_ty.display_with(self.names)
                ),
                span,
            ));
        };
        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_assign_index_mut(
        &mut self,
        span: Span,
        raw_target: TypedExpr,
        key: TypedExpr,
        resolved: polymorph::ResolvedIndex,
        rhs: TypedExpr,
        expected: Option<&Type>,
        key_first: bool,
    ) -> Result<TypedExpr, Diagnostic> {
        let mut bindings = Vec::new();
        let base_not_simple =
            !key.is_index_const() && !Self::is_mut_target_simple_or_d9(&raw_target);
        // The call takes the key, the value, then the target. `t[k] = v` (EVL-012) evaluates
        // `v`, `t`, `k`, so it hoists `v` and `t`; `k@[t] = v` (A56) evaluates `v`, `k`, `t`,
        // so it hoists `v` only.
        let base_needs_hoist = base_not_simple && !key_first;
        // A key of `k@[t] = v` that has effects is bound in front of the call (`bind_key_first`),
        // behind the value.
        let binds_key = key_first && !key.is_place() && !self.is_pure_index_key(&key, false);
        let rhs_needs_hoist = if base_not_simple || binds_key {
            !rhs.is_index_const()
        } else {
            !self.is_rhs_key_order_unobservable(&rhs, &key)
        };
        let rhs = if rhs_needs_hoist {
            let rhs_ty = self.inference.resolve(&rhs.ty);
            let rhs_span = rhs.span;
            let rhs_local = self.index_generated_local("$index.rhs.", rhs_ty.clone(), rhs_span);
            let rhs_id = rhs_local.id;
            bindings.push((rhs_local, rhs));
            TypedExpr {
                kind: TypedExprKind::Local(rhs_id),
                ty: rhs_ty,
                span: rhs_span,
            }
        } else {
            rhs
        };
        let key = if binds_key {
            self.bind_key_first(key, &mut bindings)
        } else {
            key
        };
        let target_arg = {
            let hoisted_target = if base_needs_hoist {
                let pinned = Self::key_redirects_place(&key, &raw_target);
                self.hoist_index_mut_place(raw_target, pinned, &mut bindings)
            } else {
                raw_target
            };
            let target_span = hoisted_target.span;
            let target_ty = self.inference.resolve(&hoisted_target.ty);
            TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(hoisted_target), true),
                ty: Type::Reference(Box::new(target_ty), true),
                span: target_span,
            }
        };
        let callee_kind = if resolved.type_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(resolved.function))
        } else {
            TypedExprKind::GenericFunction(resolved.function, resolved.type_args)
        };
        let key_span = key.span;
        let key_ty = self.inference.resolve(&key.ty);
        let call = TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: callee_kind,
                ty: resolved.call_signature,
                span,
            }),
            vec![
                TypedExpr {
                    kind: TypedExprKind::BorrowOperand(Box::new(key)),
                    ty: Type::Reference(Box::new(key_ty), false),
                    span: key_span,
                },
                rhs,
                target_arg,
            ],
        );
        let kind = if bindings.is_empty() {
            call
        } else {
            TypedExprKind::Block {
                bindings,
                result: Box::new(TypedExpr {
                    kind: call,
                    ty: Type::Unit,
                    span,
                }),
            }
        };
        self.finish_expression(kind, Type::Unit, expected, span)
    }

    fn check_assign_target(
        &mut self,
        place: &Expr,
        assign_span: Span,
    ) -> Result<Option<CheckedAssignTarget>, Diagnostic> {
        if let ExprKind::Index(target, key_expr) | ExprKind::PostfixAt(key_expr, target) =
            &place.kind
        {
            let key_first = matches!(place.kind, ExprKind::PostfixAt(..));
            let mark = self.begin_watermark();
            self.in_mut_place_spine = self.read_conventions;
            let raw_target = match self.expression(target, None) {
                Ok(t) => t,
                Err(e) => {
                    self.commit_watermark(mark);
                    return Err(e);
                }
            };
            if raw_target.ty.contains_error() {
                self.commit_watermark(mark);
                return Ok(None);
            }
            let mut cur_ty = self.inference.resolve(&raw_target.ty);
            while let Some(d) = cur_ty.dereferenced() {
                cur_ty = self.inference.resolve(&d);
            }
            let inner_ty = cur_ty;
            let built_in_or_arena_place = Self::is_builtin_six_indexable(&inner_ty)
                || (self.is_std_arena(&inner_ty).is_some()
                    && !matches!(key_expr.kind, ExprKind::FromEnd(_)));
            if built_in_or_arena_place {
                self.rollback_watermark(mark);
            } else {
                self.commit_watermark(mark);
                let raw_target = self.peel_mut_ref_target(raw_target)?;
                let key = if let ExprKind::FromEnd(offset) = &key_expr.kind {
                    if let Some(key) =
                        self.one_component_from_end_key(&inner_ty, true, offset, key_expr.span)?
                    {
                        key
                    } else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FromEndNeedsLength,
                            format!(
                                "'^' counts from the end of an array, a list, a Vec, a string, a utf8string or a fixed-length array, not of {}",
                                inner_ty.display_with(self.names)
                            ),
                            key_expr.span,
                        ));
                    }
                } else {
                    let hint = self.classes.index_key_hint(
                        &inner_ty,
                        true,
                        &mut self.inference,
                        &self.types,
                    );
                    let key = self.expression(key_expr, hint.as_ref())?;
                    if key.ty.contains_error() {
                        return Ok(None);
                    }
                    key
                };
                let resolved = self.resolve_index_mut_target(place.span, &inner_ty, &key)?;
                return Ok(Some(CheckedAssignTarget::IndexMut(Box::new(
                    CheckedIndexMutTarget {
                        span: place.span,
                        raw_target,
                        key,
                        resolved,
                        key_first,
                    },
                ))));
            }
        } else if let ExprKind::MultiIndex {
            value: target,
            keys,
            borrow: None,
        } = &place.kind
        {
            self.in_mut_place_spine = self.read_conventions;
            let raw_target = self.expression(target, None)?;
            if raw_target.ty.contains_error() {
                return Ok(None);
            }
            let mut cur_ty = self.inference.resolve(&raw_target.ty);
            while let Some(d) = cur_ty.dereferenced() {
                cur_ty = self.inference.resolve(&d);
            }
            let inner_ty = cur_ty;
            if Self::is_builtin_six_indexable(&inner_ty) {
                return Err(Diagnostic::of(
                    DiagnosticKind::BuiltinIndexOneComponent,
                    "arrays, lists, Vec, and strings take one index; write 'xs[i][j]' for an element of a nested array",
                    place.span,
                ));
            }
            let raw_target = self.peel_mut_ref_target(raw_target)?;
            let Some(key) = self.multi_index_assign_key(place.span, &inner_ty, keys)? else {
                return Ok(None);
            };
            let resolved = self.resolve_index_mut_target(place.span, &inner_ty, &key)?;
            return Ok(Some(CheckedAssignTarget::IndexMut(Box::new(
                CheckedIndexMutTarget {
                    span: place.span,
                    raw_target,
                    key,
                    resolved,
                    key_first: false,
                },
            ))));
        }
        let place_span = place.span;
        let is_explicit_deref = matches!(place.kind, ExprKind::Dereference(..));
        self.in_mut_place_spine = self.read_conventions;
        let place = self.expression(place, None)?;
        if place.ty.contains_error() {
            return Ok(None);
        }
        if !self.read_conventions && !is_explicit_deref && self.is_arena_at_deref(&place) {
            return Err(Diagnostic::of(
                DiagnosticKind::AssignToImmutablePlace,
                "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
                place_span,
            ));
        }
        Self::require_mutable_reference(&place)?;
        if matches!(&place.kind, TypedExprKind::Dereference(reference) if reference.ty.is_view()) {
            return Err(Diagnostic::of(
                DiagnosticKind::ReplaceExclusiveSlice,
                "cannot replace an exclusive slice as a whole because its length is fixed; write elements with 'Array.write' or replace the array through its owner ('ref mut [T]')",
                assign_span,
            ));
        }
        let packed_ok = self.check_packed_field_assign(&place, place_span)?;
        let projection = matches!(place.kind, TypedExprKind::Field(..))
            || matches!(&place.kind, TypedExprKind::Index(base, _) if matches!(
                base.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ));
        if !matches!(
            place.kind,
            TypedExprKind::Local(_) | TypedExprKind::Dereference(_)
        ) && !packed_ok
            && !(self.read_conventions && projection)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AssignToImmutablePlace,
                "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
                place_span,
            ));
        }
        Ok(Some(CheckedAssignTarget::Place(Box::new(place))))
    }

    fn prepare_tuple_assign_items(
        &mut self,
        elements: &[Expr],
        assign_span: Span,
    ) -> Result<Option<(Vec<TupleAssignItem>, Type)>, Diagnostic> {
        let mut items = Vec::with_capacity(elements.len());
        let mut types = Vec::with_capacity(elements.len());
        for element in elements {
            match &element.kind {
                ExprKind::Tuple(sub) => {
                    let Some((sub_items, sub_ty)) =
                        self.prepare_tuple_assign_items(sub, assign_span)?
                    else {
                        return Ok(None);
                    };
                    items.push(TupleAssignItem::Tuple(sub_items));
                    types.push(sub_ty);
                }
                ExprKind::Name(ident) if ident.text == "_" => {
                    let ty = self.inference.fresh();
                    items.push(TupleAssignItem::Wildcard);
                    types.push(ty);
                }
                _ => {
                    let Some(target) = self.check_assign_target(element, assign_span)? else {
                        return Ok(None);
                    };
                    let ty = match &target {
                        CheckedAssignTarget::Place(place) => place.ty.clone(),
                        CheckedAssignTarget::IndexMut(idx) => idx.resolved.output_ty.clone(),
                    };
                    items.push(TupleAssignItem::Target(Box::new(target), element.span));
                    types.push(ty);
                }
            }
        }
        Ok(Some((items, Type::Tuple(types))))
    }

    fn static_index_step(
        key: &TypedExpr,
        assigned_locals: &BTreeSet<usize>,
        next_dyn: &mut usize,
    ) -> StaticAssignStep {
        let mut cur = key;
        while let TypedExprKind::Cast(inner) | TypedExprKind::SaturatingIndex(inner) = &cur.kind {
            cur = inner;
        }
        match &cur.kind {
            TypedExprKind::Int(v) => StaticAssignStep::ConstIndex(*v, false),
            TypedExprKind::GenericInteger(v, neg) => StaticAssignStep::ConstIndex(*v, *neg),
            TypedExprKind::Local(id) if !assigned_locals.contains(id) => {
                StaticAssignStep::LocalIndex(*id)
            }
            TypedExprKind::FromEnd { offset, .. } => {
                let mut inner = offset.as_ref();
                while let TypedExprKind::Cast(sub) | TypedExprKind::SaturatingIndex(sub) =
                    &inner.kind
                {
                    inner = sub;
                }
                match &inner.kind {
                    TypedExprKind::Int(v) => StaticAssignStep::FromEndConst(*v, false),
                    TypedExprKind::GenericInteger(v, neg) => {
                        StaticAssignStep::FromEndConst(*v, *neg)
                    }
                    TypedExprKind::Local(id) if !assigned_locals.contains(id) => {
                        StaticAssignStep::FromEndLocal(*id)
                    }
                    _ => {
                        let d = *next_dyn;
                        *next_dyn += 1;
                        StaticAssignStep::DynamicIndex(d)
                    }
                }
            }
            TypedExprKind::Construct {
                union_id,
                case_id,
                payload,
            } => StaticAssignStep::Construct(
                *union_id,
                *case_id,
                payload
                    .as_ref()
                    .map(|p| Box::new(Self::static_index_step(p, assigned_locals, next_dyn))),
            ),
            TypedExprKind::Tuple(elems) => StaticAssignStep::TupleIndex(
                elems
                    .iter()
                    .map(|elem| Self::static_index_step(elem, assigned_locals, next_dyn))
                    .collect(),
            ),
            _ => {
                let d = *next_dyn;
                *next_dyn += 1;
                StaticAssignStep::DynamicIndex(d)
            }
        }
    }

    fn extract_static_assign_path(
        expr: &TypedExpr,
        assigned_locals: &BTreeSet<usize>,
        next_dyn: &mut usize,
        arena_at_mut_id: Option<usize>,
    ) -> Option<(usize, Vec<StaticAssignStep>)> {
        let mut tail = Vec::new();
        let mut lifted: BTreeMap<usize, &TypedExpr> = BTreeMap::new();
        let mut cur = expr;
        loop {
            match &cur.kind {
                TypedExprKind::Local(id) => {
                    if let Some(bound) = lifted.remove(id) {
                        cur = bound;
                        continue;
                    }
                    tail.reverse();
                    return Some((*id, tail));
                }
                TypedExprKind::Block { bindings, result } => {
                    for (local, rhs) in bindings {
                        if local.provenance == Provenance::Generated {
                            lifted.insert(local.id, rhs);
                        }
                    }
                    cur = result;
                }
                TypedExprKind::Dereference(inner) | TypedExprKind::ReferenceOperand(inner) => {
                    tail.push(StaticAssignStep::Deref);
                    cur = inner;
                }
                TypedExprKind::Field(inner, field) => {
                    tail.push(StaticAssignStep::Field(*field));
                    cur = inner;
                }
                TypedExprKind::Index(inner, key) => {
                    let key_expr = match &key.kind {
                        TypedExprKind::Local(id) => lifted.get(id).copied().unwrap_or(key),
                        _ => key,
                    };
                    tail.push(Self::static_index_step(key_expr, assigned_locals, next_dyn));
                    cur = inner;
                }
                TypedExprKind::Borrow(inner, true)
                | TypedExprKind::Cast(inner)
                | TypedExprKind::Slice {
                    value: inner,
                    start: None,
                    end: None,
                } => {
                    cur = inner;
                }
                TypedExprKind::Call(callee, args)
                    if args.len() == 2
                        && (matches!(
                            &callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(inst))
                                if inst.builtin == Builtin::ArrayAtMut
                        ) || matches!(
                            &callee.kind,
                            TypedExprKind::Function(FunctionRef::User(id))
                                | TypedExprKind::GenericFunction(id, _)
                                if arena_at_mut_id == Some(*id)
                        )) =>
                {
                    if let Some(last) = tail.last()
                        && *last == StaticAssignStep::Deref
                    {
                        tail.pop();
                    }
                    let key_expr = match &args[0].kind {
                        TypedExprKind::Local(id) => lifted.get(id).copied().unwrap_or(&args[0]),
                        _ => &args[0],
                    };
                    tail.push(Self::static_index_step(key_expr, assigned_locals, next_dyn));
                    cur = &args[1];
                }
                _ => return None,
            }
        }
    }

    fn check_tuple_assign_static_overlaps(
        items: &[TupleAssignItem],
        arena_at_mut_id: Option<usize>,
    ) -> Result<(), Diagnostic> {
        fn visit(
            items: &[TupleAssignItem],
            seen: &mut Vec<(usize, Vec<StaticAssignStep>, Span)>,
            assigned_locals: &mut BTreeSet<usize>,
            next_dyn: &mut usize,
            arena_at_mut_id: Option<usize>,
        ) -> Result<(), Diagnostic> {
            for item in items {
                match item {
                    TupleAssignItem::Tuple(sub) => {
                        visit(sub, seen, assigned_locals, next_dyn, arena_at_mut_id)?
                    }
                    TupleAssignItem::Wildcard => {}
                    TupleAssignItem::Target(target, span) => {
                        let path = match target.as_ref() {
                            CheckedAssignTarget::Place(place) => {
                                Checker::extract_static_assign_path(
                                    place,
                                    assigned_locals,
                                    next_dyn,
                                    arena_at_mut_id,
                                )
                            }
                            CheckedAssignTarget::IndexMut(idx) => {
                                Checker::extract_static_assign_path(
                                    &idx.raw_target,
                                    assigned_locals,
                                    next_dyn,
                                    arena_at_mut_id,
                                )
                                .map(|(root, mut steps)| {
                                    steps.push(Checker::static_index_step(
                                        &idx.key,
                                        assigned_locals,
                                        next_dyn,
                                    ));
                                    (root, steps)
                                })
                            }
                        };
                        if let Some((root, steps)) = path {
                            if let Some((_, _, prev_span)) =
                                seen.iter().find(|(prev_root, prev_steps, _)| {
                                    *prev_root == root
                                        && prev_steps.iter().zip(&steps).all(|(a, b)| a == b)
                                })
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::BorrowConflict,
                                    "cannot assign to duplicate or overlapping places in the same tuple assignment",
                                    *span,
                                )
                                .related(
                                    crate::diagnostic::RelatedRole::Note,
                                    "first assigned here in the same tuple assignment",
                                    *prev_span,
                                ));
                            }
                            if steps.is_empty() {
                                assigned_locals.insert(root);
                            }
                            seen.push((root, steps, *span));
                        }
                    }
                }
            }
            Ok(())
        }
        let mut seen = Vec::new();
        let mut assigned_locals = BTreeSet::new();
        let mut next_dyn = 0;
        visit(
            items,
            &mut seen,
            &mut assigned_locals,
            &mut next_dyn,
            arena_at_mut_id,
        )
    }

    fn emit_tuple_assign_items(
        &mut self,
        items: Vec<TupleAssignItem>,
        subject: &Local,
        path: &mut Vec<usize>,
        alt_bindings: &mut Vec<(Local, TypedExpr)>,
        assign_exprs: &mut Vec<TypedExpr>,
        leaf_spans: &mut BTreeSet<CompoundSpanKey>,
    ) -> Result<(), Diagnostic> {
        for (index, item) in items.into_iter().enumerate() {
            path.push(index);
            match item {
                TupleAssignItem::Tuple(sub) => {
                    self.emit_tuple_assign_items(
                        sub,
                        subject,
                        path,
                        alt_bindings,
                        assign_exprs,
                        leaf_spans,
                    )?;
                }
                TupleAssignItem::Wildcard => {}
                TupleAssignItem::Target(target, leaf_span) => {
                    let target_span = Span {
                        end: leaf_span.start,
                        ..leaf_span
                    };
                    let mut projection = TypedExpr {
                        kind: TypedExprKind::Local(subject.id),
                        ty: subject.ty.clone(),
                        span: target_span,
                    };
                    for &step in path.iter() {
                        let resolved = self.inference.resolve(&projection.ty);
                        let Type::Tuple(elements) = resolved else {
                            unreachable!("tuple assignment projection expects a tuple type")
                        };
                        let next_ty = self.inference.resolve(&elements[step]);
                        projection = TypedExpr {
                            kind: TypedExprKind::Field(Box::new(projection), step),
                            ty: next_ty,
                            span: target_span,
                        };
                    }
                    let leaf_ty = projection.ty.clone();
                    let temp =
                        self.index_generated_local("$tuple.elem.", leaf_ty.clone(), leaf_span);
                    let rhs_expr = TypedExpr {
                        kind: TypedExprKind::Local(temp.id),
                        ty: leaf_ty,
                        span: target_span,
                    };
                    alt_bindings.push((temp, projection));
                    let assign_expr = match *target {
                        CheckedAssignTarget::Place(mut place) => {
                            place.ty = self.inference.resolve(&place.ty);
                            leaf_spans.insert((leaf_span.source, leaf_span.start, leaf_span.end));
                            TypedExpr {
                                kind: TypedExprKind::Assign(place, Box::new(rhs_expr)),
                                ty: Type::Unit,
                                span: leaf_span,
                            }
                        }
                        CheckedAssignTarget::IndexMut(idx) => {
                            let CheckedIndexMutTarget {
                                span: leaf_assign_span,
                                mut raw_target,
                                key,
                                resolved,
                                key_first,
                            } = *idx;
                            self.constraints.extend(resolved.constraints.clone());
                            leaf_spans.insert((leaf_span.source, leaf_span.start, leaf_span.end));
                            raw_target.span = leaf_span;
                            self.finish_assign_index_mut(
                                leaf_assign_span,
                                raw_target,
                                key,
                                resolved,
                                rhs_expr,
                                None,
                                key_first,
                            )?
                        }
                    };
                    assign_exprs.push(assign_expr);
                }
            }
            path.pop();
        }
        Ok(())
    }

    fn tuple_assign(
        &mut self,
        elements: &[Expr],
        right: &Expr,
        span: Span,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let Some((items, expected_rhs_ty)) = self.prepare_tuple_assign_items(elements, span)?
        else {
            return Ok(TypedExpr::error(span));
        };
        let mut checked_right = self.expression(right, Some(&expected_rhs_ty))?;
        if checked_right.ty.contains_error() {
            return Ok(TypedExpr::error(span));
        }
        self.same(&checked_right.ty, &expected_rhs_ty, right.span)?;
        checked_right.ty = self.inference.resolve(&checked_right.ty);
        validate_size(&checked_right.ty, &self.types, span)?;
        let arena_at_mut_id = self.names.functions.get("Arena.at_mut").map(|info| info.id);
        Self::check_tuple_assign_static_overlaps(&items, arena_at_mut_id)?;

        let subject =
            self.index_generated_local("$match.", checked_right.ty.clone(), Span::default());
        let mut path = Vec::new();
        let mut alt_bindings = Vec::new();
        let mut assign_exprs = Vec::new();
        let mut leaf_spans = BTreeSet::new();
        self.emit_tuple_assign_items(
            items,
            &subject,
            &mut path,
            &mut alt_bindings,
            &mut assign_exprs,
            &mut leaf_spans,
        )?;

        let arm_body = match assign_exprs.len() {
            0 => TypedExpr {
                kind: TypedExprKind::Unit,
                ty: Type::Unit,
                span,
            },
            1 => assign_exprs.pop().unwrap(),
            _ => {
                if leaf_spans.len() >= 2 {
                    self.tuple_assign_arms
                        .push(((span.source, span.start, span.end), leaf_spans));
                }
                let last = assign_exprs.pop().unwrap();
                let bindings = assign_exprs
                    .into_iter()
                    .map(|stmt| {
                        let stmt_span = stmt.span;
                        let id = self.next_local;
                        self.next_local += 1;
                        let local = Local {
                            id,
                            ty: Type::Unit,
                            name: "_".into(),
                            mutable: false,
                            span: stmt_span,
                            provenance: Provenance::Generated,
                        };
                        (local, stmt)
                    })
                    .collect();
                TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings,
                        result: Box::new(last),
                    },
                    ty: Type::Unit,
                    span,
                }
            }
        };

        let kind = TypedExprKind::Match(Box::new(TypedMatch {
            local: subject,
            value: Box::new(checked_right),
            arms: vec![TypedMatchArm {
                alternatives: vec![PatternAlternative {
                    steps: Vec::new(),
                    bindings: alt_bindings,
                }],
                guard: None,
                body: arm_body,
                borrowed: BTreeSet::new(),
            }],
        }));
        self.finish_expression_with_soft(kind, Type::Unit, expected, soft, span)
    }

    pub(in crate::check) fn component_hints(
        &mut self,
        self_ty: &Type,
        mutable: bool,
        count: usize,
    ) -> Vec<Option<Type>> {
        let selectors = self.std_selector_unions();
        let hint = self
            .classes
            .index_key_hint(self_ty, mutable, &mut self.inference, &self.types);
        match hint {
            Some(Type::Tuple(items))
                if items.len() == count
                    && !items
                        .iter()
                        .any(|t| matches!(t, Type::Union(uid, _) if selectors.contains(uid))) =>
            {
                items.into_iter().map(Some).collect()
            }
            Some(Type::Array(elem)) if !matches!(elem.as_ref(), Type::Union(uid, _) if selectors.contains(uid)) =>
            {
                vec![Some(*elem); count]
            }
            _ => vec![None; count],
        }
    }

    pub(in crate::check) fn check_not_slice_axis(
        &mut self,
        ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let resolved = self.inference.resolve(ty);
        if self
            .std_slice_union("Axis")
            .is_some_and(|id| matches!(resolved, Type::Union(uid, _) if uid == id))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::IndexComponentType,
                "a bracket key takes positions, ranges, or Slice.Sel values, not Slice.Axis; keep Slice.Axis in the long form 't[[...]]'",
                span,
            ));
        }
        Ok(())
    }

    pub(in crate::check) fn build_element_or_pos_key(
        &mut self,
        span: Span,
        self_ty: &Type,
        mutable: bool,
        require_both_rw: bool,
        items: Vec<(TypedExpr, bool)>,
    ) -> Result<TypedExpr, Diagnostic> {
        let n = items.len();
        let has_from_end = items.iter().any(|(_, is_back)| *is_back);
        if has_from_end {
            let class_name = if mutable { "IndexMut" } else { "Index" };
            let Some((pos_uid, pos_ty)) = self.std_slice_pos_type() else {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    format!(
                        "no instance for {class_name}<{}, [Slice.Pos]>; define an instance with Slice.Pos keys to support '^' positions",
                        self_ty.display_with(self.names)
                    ),
                    span,
                ));
            };
            let mut pos_exprs = Vec::with_capacity(n);
            for (mut expr, is_back) in items {
                let expr_span = expr.span;
                if !is_back {
                    if self
                        .inference
                        .unify(&expr.ty, &Type::I64, &self.types, expr_span)
                        .is_err()
                    {
                        let shown = self.inference.resolve(&expr.ty).display_with(self.names);
                        let mut diag = Diagnostic::of(
                            DiagnosticKind::TypeMismatch,
                            format!("expected i64, found {shown}"),
                            expr_span,
                        );
                        if self.inference.resolve(&expr.ty).is_integer() {
                            diag = diag
                                .with_help("Tensor and Matrix positions are i64; write 'a as i64'");
                        }
                        return Err(diag);
                    }
                    expr =
                        self.finish_expression(expr.kind, expr.ty, Some(&Type::I64), expr_span)?;
                }
                let case_id = usize::from(is_back);
                pos_exprs.push(Self::construct_union_payload(
                    pos_uid,
                    case_id,
                    pos_ty.clone(),
                    expr,
                    expr_span,
                ));
            }
            let tuple_probe = if n == 1 {
                pos_ty.clone()
            } else {
                Type::Tuple(vec![pos_ty.clone(); n])
            };
            let has_tuple = self.classes.has_exact_index_key(
                self_ty,
                mutable,
                &tuple_probe,
                &mut self.inference,
                &self.types,
            ) && (!require_both_rw
                || self.classes.has_exact_index_key(
                    self_ty,
                    !mutable,
                    &tuple_probe,
                    &mut self.inference,
                    &self.types,
                ));
            if has_tuple {
                return Ok(if n == 1 {
                    pos_exprs.pop().expect("single pos")
                } else {
                    TypedExpr {
                        kind: TypedExprKind::Tuple(pos_exprs),
                        ty: tuple_probe,
                        span,
                    }
                });
            }
            let arr_probe = Type::Array(Box::new(pos_ty));
            if self.classes.has_exact_index_key(
                self_ty,
                mutable,
                &arr_probe,
                &mut self.inference,
                &self.types,
            ) || (require_both_rw
                && self.classes.has_exact_index_key(
                    self_ty,
                    !mutable,
                    &arr_probe,
                    &mut self.inference,
                    &self.types,
                ))
            {
                return Ok(TypedExpr {
                    kind: TypedExprKind::Array(pos_exprs),
                    ty: arr_probe,
                    span,
                });
            }
            return Err(Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for {class_name}<{}, {}>; define an instance with Slice.Pos keys to support '^' positions",
                    self_ty.display_with(self.names),
                    tuple_probe.display_with(self.names)
                ),
                span,
            )
            .with_help("use Slice.Pos keys, or compute the position from the container's shape"));
        }

        let exprs: Vec<TypedExpr> = items.into_iter().map(|(e, _)| e).collect();
        let selectors = self.std_selector_unions();
        let has_tuple = self.classes.has_element_tuple_key(
            self_ty,
            mutable,
            n,
            &selectors,
            &mut self.inference,
            &self.types,
        ) && (!require_both_rw
            || self.classes.has_element_tuple_key(
                self_ty,
                !mutable,
                n,
                &selectors,
                &mut self.inference,
                &self.types,
            ));
        if has_tuple {
            let tys = exprs.iter().map(|e| e.ty.clone()).collect();
            return Ok(TypedExpr {
                kind: TypedExprKind::Tuple(exprs),
                ty: Type::Tuple(tys),
                span,
            });
        }
        if self.classes.has_element_array_key(
            self_ty,
            mutable,
            &selectors,
            &mut self.inference,
            &self.types,
        ) || (require_both_rw
            && self.classes.has_element_array_key(
                self_ty,
                !mutable,
                &selectors,
                &mut self.inference,
                &self.types,
            ))
        {
            let elem_ty = self.inference.fresh();
            for item in &exprs {
                self.same(&item.ty, &elem_ty, item.span)?;
            }
            let resolved_elem = self.inference.resolve(&elem_ty);
            return Ok(TypedExpr {
                kind: TypedExprKind::Array(exprs),
                ty: Type::Array(Box::new(resolved_elem)),
                span,
            });
        }
        let class_name = if mutable { "IndexMut" } else { "Index" };
        let tuple_ty = Type::Tuple(
            exprs
                .iter()
                .map(|e| self.inference.resolve(&e.ty))
                .collect(),
        );
        if self
            .classes
            .has_index_instances(self_ty, mutable, &mut self.inference, &self.types)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::NoInstance,
                format!(
                    "no instance for {class_name}<{}, {}>; define an instance or use a supported key type",
                    self_ty.display_with(self.names),
                    tuple_ty.display_with(self.names)
                ),
                span,
            ));
        }
        Err(Diagnostic::of(
            DiagnosticKind::IndexNonIndexable,
            "indexing requires an array, list, string, utf8string, or a type implementing Index",
            span,
        ))
    }

    pub(in crate::check) fn multi_index_assign_key(
        &mut self,
        span: Span,
        inner_ty: &Type,
        keys: &[crate::syntax::IndexComponent],
    ) -> Result<Option<TypedExpr>, Diagnostic> {
        let has_from_end = keys.iter().any(|k| {
            matches!(
                k,
                crate::syntax::IndexComponent::Expr(Expr {
                    kind: ExprKind::FromEnd(_),
                    ..
                })
            )
        });
        let hints = if has_from_end {
            vec![None; keys.len()]
        } else {
            self.component_hints(inner_ty, true, keys.len())
        };
        let mut items = Vec::with_capacity(keys.len());
        for (comp, hint) in keys.iter().zip(hints) {
            let crate::syntax::IndexComponent::Expr(expr) = comp else {
                return Err(Diagnostic::of(
                    DiagnosticKind::IndexComponentType,
                    "cannot assign through a range component; index an element position",
                    span,
                ));
            };
            if let ExprKind::FromEnd(offset) = &expr.kind {
                self.negative_from_end_warning(offset);
                let mut off = self.window_i64_bound(offset)?;
                if off.ty.contains_error() {
                    return Ok(None);
                }
                off.span = expr.span;
                items.push((off, true));
            } else {
                let typed = self.expression(expr, hint.as_ref())?;
                if typed.ty.contains_error() {
                    return Ok(None);
                }
                self.check_not_slice_axis(&typed.ty, expr.span)?;
                items.push((typed, false));
            }
        }
        self.build_element_or_pos_key(span, inner_ty, true, false, items)
            .map(Some)
    }

    pub(in crate::check) fn expr_to_sel_item(
        &mut self,
        raw: &Expr,
        mut typed: TypedExpr,
        pos_uid: usize,
        sel_uid: usize,
    ) -> Result<TypedExpr, Diagnostic> {
        self.check_not_slice_axis(&typed.ty, raw.span)?;
        if self.is_std_slice_sel(&typed.ty) {
            return Ok(typed);
        }
        self.negative_window_index_warning(raw);
        if self
            .inference
            .unify(&typed.ty, &Type::I64, &self.types, raw.span)
            .is_err()
        {
            let resolved = self.inference.resolve(&typed.ty);
            let mut diag = Diagnostic::of(
                DiagnosticKind::IndexComponentType,
                format!(
                    "expected an i64 position or a Slice.Sel, found {}",
                    resolved.display_with(self.names)
                ),
                raw.span,
            );
            if resolved.is_integer() {
                diag = diag.with_help("Tensor and Matrix positions are i64; write 'a as i64'");
            }
            return Err(diag);
        }
        let span = typed.span;
        typed = self.finish_expression(typed.kind, typed.ty, Some(&Type::I64), span)?;
        let pos_ty = Type::Union(pos_uid, Box::new([]));
        let sel_ty = Type::Union(sel_uid, Box::new([]));
        let pos = Self::construct_union_payload(pos_uid, 0, pos_ty, typed, span);
        Ok(Self::construct_union_payload(sel_uid, 0, sel_ty, pos, span))
    }

    pub(in crate::check) fn range_bound_to_slice_bound(
        &mut self,
        bound: Option<&Expr>,
        excluded: bool,
        pos_uid: usize,
        bound_uid: usize,
        fallback_span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let bound_ty = Type::Union(bound_uid, Box::new([]));
        let Some(expr) = bound else {
            return Ok(Self::construct_union_unit(
                bound_uid,
                0,
                bound_ty,
                fallback_span,
            ));
        };
        let pos_ty = Type::Union(pos_uid, Box::new([]));
        let pos = if let ExprKind::FromEnd(offset) = &expr.kind {
            let off = self.window_i64_bound(offset)?;
            Self::construct_union_payload(pos_uid, 1, pos_ty, off, expr.span)
        } else {
            let val = self.window_i64_bound(expr)?;
            Self::construct_union_payload(pos_uid, 0, pos_ty, val, expr.span)
        };
        let case_id = if excluded { 2 } else { 1 };
        Ok(Self::construct_union_payload(
            bound_uid, case_id, bound_ty, pos, expr.span,
        ))
    }

    pub(in crate::check) fn component_to_sel(
        &mut self,
        component: &crate::syntax::IndexComponent,
        pos_uid: usize,
        bound_uid: usize,
        sel_uid: usize,
        fallback_span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let sel_ty = Type::Union(sel_uid, Box::new([]));
        match component {
            crate::syntax::IndexComponent::Whole(span) => {
                Ok(Self::construct_union_unit(sel_uid, 2, sel_ty, *span))
            }
            crate::syntax::IndexComponent::Expr(expr) => {
                if let ExprKind::FromEnd(offset) = &expr.kind {
                    self.negative_from_end_warning(offset);
                    let off = self.window_i64_bound(offset)?;
                    if off.ty.contains_error() {
                        return Ok(TypedExpr::error(expr.span));
                    }
                    let pos_ty = Type::Union(pos_uid, Box::new([]));
                    let pos = Self::construct_union_payload(pos_uid, 1, pos_ty, off, expr.span);
                    return Ok(Self::construct_union_payload(
                        sel_uid, 0, sel_ty, pos, expr.span,
                    ));
                }
                let is_int_lit = matches!(
                    &expr.kind,
                    ExprKind::Integer(_, None) | ExprKind::WideInteger(_)
                ) || matches!(
                    &expr.kind,
                    ExprKind::Unary(UnaryOp::Negate, inner)
                        if matches!(inner.kind, ExprKind::Integer(_, None) | ExprKind::WideInteger(_))
                );
                let hint = is_int_lit.then_some(Type::I64);
                let typed = self.expression(expr, hint.as_ref())?;
                if typed.ty.contains_error() {
                    return Ok(TypedExpr::error(expr.span));
                }
                self.expr_to_sel_item(expr, typed, pos_uid, sel_uid)
            }
            crate::syntax::IndexComponent::Range(range) => {
                self.negative_bound_warnings(range);
                let span = range
                    .start
                    .as_ref()
                    .map(|s| s.span)
                    .or_else(|| range.step.as_ref().map(|s| s.span))
                    .or_else(|| range.end.as_ref().map(|e| e.span))
                    .unwrap_or(fallback_span);
                let start_bound = self.range_bound_to_slice_bound(
                    range.start.as_deref(),
                    range.ends.start_open,
                    pos_uid,
                    bound_uid,
                    span,
                )?;
                let step_expr = match range.step.as_deref() {
                    Some(step) => Some(self.window_i64_bound(step)?),
                    None => None,
                };
                let end_bound = self.range_bound_to_slice_bound(
                    range.end.as_deref(),
                    !range.ends.end_closed,
                    pos_uid,
                    bound_uid,
                    span,
                )?;
                if start_bound.ty.contains_error()
                    || end_bound.ty.contains_error()
                    || step_expr.as_ref().is_some_and(|s| s.ty.contains_error())
                {
                    return Ok(TypedExpr::error(span));
                }
                let bound_ty = Type::Union(bound_uid, Box::new([]));
                let payload_ty = Type::Tuple(vec![bound_ty.clone(), bound_ty.clone(), Type::I64]);
                // NC18 §5: evaluate start, then step, then end when both `step` and `end` exist,
                // while `Span` stores `(start_bound, end_bound, step)`.
                if range.end.is_some()
                    && let Some(step_val) = step_expr
                {
                    let mut bindings = Vec::new();
                    let start_ref = if range.start.is_some() {
                        let s_span = start_bound.span;
                        let s_local =
                            self.index_generated_local("$sel.start.", bound_ty.clone(), s_span);
                        let s_id = s_local.id;
                        bindings.push((s_local, start_bound));
                        TypedExpr {
                            kind: TypedExprKind::Local(s_id),
                            ty: bound_ty.clone(),
                            span: s_span,
                        }
                    } else {
                        start_bound
                    };
                    let st_span = step_val.span;
                    let st_local = self.index_generated_local("$sel.step.", Type::I64, st_span);
                    let st_id = st_local.id;
                    bindings.push((st_local, step_val));
                    let e_span = end_bound.span;
                    let e_local = self.index_generated_local("$sel.end.", bound_ty.clone(), e_span);
                    let e_id = e_local.id;
                    bindings.push((e_local, end_bound));
                    let payload = TypedExpr {
                        kind: TypedExprKind::Tuple(vec![
                            start_ref,
                            TypedExpr {
                                kind: TypedExprKind::Local(e_id),
                                ty: bound_ty,
                                span: e_span,
                            },
                            TypedExpr {
                                kind: TypedExprKind::Local(st_id),
                                ty: Type::I64,
                                span: st_span,
                            },
                        ]),
                        ty: payload_ty,
                        span,
                    };
                    let constructed =
                        Self::construct_union_payload(sel_uid, 1, sel_ty.clone(), payload, span);
                    return Ok(TypedExpr {
                        kind: TypedExprKind::Block {
                            bindings,
                            result: Box::new(constructed),
                        },
                        ty: sel_ty,
                        span,
                    });
                }
                let step_val = step_expr.unwrap_or(TypedExpr {
                    kind: TypedExprKind::Int(1),
                    ty: Type::I64,
                    span,
                });
                let payload = TypedExpr {
                    kind: TypedExprKind::Tuple(vec![start_bound, end_bound, step_val]),
                    ty: payload_ty,
                    span,
                };
                Ok(Self::construct_union_payload(
                    sel_uid, 1, sel_ty, payload, span,
                ))
            }
        }
    }

    pub(in crate::check) fn wrap_window_sels_opt(
        &mut self,
        mut sels: Vec<TypedExpr>,
        self_ty: &Type,
        span: Span,
    ) -> Option<TypedExpr> {
        let sel_uid = self.std_slice_union("Sel")?;
        let sel_ty = Type::Union(sel_uid, Box::new([]));
        let arr_sel_ty = Type::Array(Box::new(sel_ty.clone()));
        if self.classes.has_exact_index_key(
            self_ty,
            false,
            &arr_sel_ty,
            &mut self.inference,
            &self.types,
        ) {
            return Some(TypedExpr {
                kind: TypedExprKind::Array(sels),
                ty: arr_sel_ty,
                span,
            });
        }
        let arity = self.classes.min_sel_tuple_arity(
            self_ty,
            sels.len(),
            &sel_ty,
            &mut self.inference,
            &self.types,
        )?;
        while sels.len() < arity {
            sels.push(Self::construct_union_unit(sel_uid, 2, sel_ty.clone(), span));
        }
        if arity == 1 {
            sels.pop()
        } else {
            Some(TypedExpr {
                kind: TypedExprKind::Tuple(sels),
                ty: Type::Tuple(vec![sel_ty; arity]),
                span,
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn finish_window_sels(
        &mut self,
        span: Span,
        base_expr: &Expr,
        outer_brackets: &str,
        value: TypedExpr,
        sels: Vec<TypedExpr>,
        cover: IndexBorrowCover,
        chain_kind: ChainBaseKind,
        expected: Option<&Type>,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        if sels.iter().any(|s| s.ty.contains_error()) {
            return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
        }
        let self_ty = self.inference.resolve(&value.ty);
        let Some(key) = self.wrap_window_sels_opt(sels, &self_ty, span) else {
            if self
                .classes
                .has_index_instances(&self_ty, false, &mut self.inference, &self.types)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    format!(
                        "no instance for Index<{}, [Slice.Sel]>; define an instance or use a supported key type",
                        self_ty.display_with(self.names)
                    ),
                    span,
                ));
            }
            return Err(Diagnostic::of(
                DiagnosticKind::IndexNonIndexable,
                "indexing requires an array, list, string, utf8string, or a type implementing Index",
                value.span,
            ));
        };
        let expected_after = match cover {
            IndexBorrowCover::Uncovered => expected,
            IndexBorrowCover::Direct { .. } | IndexBorrowCover::ChainInner { .. } => None,
        };
        self.index_access_typed(
            span,
            base_expr,
            outer_brackets,
            value,
            key,
            cover,
            chain_kind,
            false,
            expected_after,
            false,
        )
    }

    pub(in crate::check) fn validate_window_components_without_slice_module(
        &mut self,
        keys: &[crate::syntax::IndexComponent],
    ) -> Result<(), Diagnostic> {
        for comp in keys {
            match comp {
                crate::syntax::IndexComponent::Whole(_) => {}
                crate::syntax::IndexComponent::Expr(expr) => {
                    if let ExprKind::FromEnd(offset) = &expr.kind {
                        self.negative_from_end_warning(offset);
                        self.window_i64_bound(offset)?;
                    } else {
                        self.negative_window_index_warning(expr);
                        let typed = self.expression(expr, None)?;
                        if !typed.ty.contains_error()
                            && self
                                .inference
                                .unify(&typed.ty, &Type::I64, &self.types, expr.span)
                                .is_err()
                        {
                            let resolved = self.inference.resolve(&typed.ty);
                            return Err(Diagnostic::of(
                                DiagnosticKind::IndexComponentType,
                                format!(
                                    "expected an i64 position or a Slice.Sel, found {}",
                                    resolved.display_with(self.names)
                                ),
                                expr.span,
                            ));
                        }
                    }
                }
                crate::syntax::IndexComponent::Range(range) => {
                    self.negative_bound_warnings(range);
                    for bound in [
                        range.start.as_deref(),
                        range.step.as_deref(),
                        range.end.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if let ExprKind::FromEnd(offset) = &bound.kind {
                            self.window_i64_bound(offset)?;
                        } else {
                            self.window_i64_bound(bound)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(in crate::check) fn multi_index(
        &mut self,
        span: Span,
        base_expr: &Expr,
        keys: &[crate::syntax::IndexComponent],
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let (expr, chain_kind) =
            self.multi_index_inner(span, base_expr, keys, cover, built_in_expected)?;
        Ok((expr, chain_kind != ChainBaseKind::None))
    }

    pub(in crate::check) fn multi_index_inner(
        &mut self,
        span: Span,
        base_expr: &Expr,
        keys: &[crate::syntax::IndexComponent],
        cover: IndexBorrowCover,
        built_in_expected: Option<&Type>,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        let (raw_base, chain_kind) = self.eval_index_base(base_expr, cover)?;
        let is_mut = matches!(
            cover,
            IndexBorrowCover::Direct { mutable: true, .. }
                | IndexBorrowCover::ChainInner { mutable: true, .. }
        );
        let value = if is_mut {
            Self::autoderef(raw_base)
        } else {
            self.autoderef_read(raw_base, span)
        };
        if value.ty.contains_error() {
            return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
        }
        let self_ty = self.inference.resolve(&value.ty);
        if Self::is_builtin_six_indexable(&self_ty) {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinIndexOneComponent,
                "arrays, lists, Vec, and strings take one index; write 'xs[i][j]' for an element of a nested array",
                span,
            ));
        }
        let outer_brackets = {
            let parts: Vec<String> = keys.iter().map(Self::render_index_component).collect();
            format!("[{}]", parts.join(", "))
        };

        let has_syntax_window = keys.iter().any(|k| {
            matches!(
                k,
                crate::syntax::IndexComponent::Range(_) | crate::syntax::IndexComponent::Whole(_)
            )
        });
        if has_syntax_window {
            let (Some(pos_uid), Some(bound_uid), Some(sel_uid)) = (
                self.std_slice_union("Pos"),
                self.std_slice_union("Bound"),
                self.std_slice_union("Sel"),
            ) else {
                self.validate_window_components_without_slice_module(keys)?;
                if self.classes.has_index_instances(
                    &self_ty,
                    false,
                    &mut self.inference,
                    &self.types,
                ) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        format!(
                            "no instance for Index<{}, [Slice.Sel]>; define an instance or use a supported key type",
                            self_ty.display_with(self.names)
                        ),
                        span,
                    ));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::IndexNonIndexable,
                    "indexing requires an array, list, string, utf8string, or a type implementing Index",
                    value.span,
                ));
            };
            let mut sels = Vec::with_capacity(keys.len());
            for comp in keys {
                sels.push(self.component_to_sel(comp, pos_uid, bound_uid, sel_uid, span)?);
            }
            return self.finish_window_sels(
                span,
                base_expr,
                &outer_brackets,
                value,
                sels,
                cover,
                chain_kind,
                built_in_expected,
            );
        }

        let has_from_end = keys.iter().any(|k| {
            matches!(
                k,
                crate::syntax::IndexComponent::Expr(Expr {
                    kind: ExprKind::FromEnd(_),
                    ..
                })
            )
        });
        let hints = if has_from_end {
            vec![None; keys.len()]
        } else {
            self.component_hints(&self_ty, false, keys.len())
        };
        enum PreChecked<'a> {
            FromEnd { offset: TypedExpr, span: Span },
            Expr { raw: &'a Expr, typed: TypedExpr },
        }
        let mut pre = Vec::with_capacity(keys.len());
        let mut any_sel = false;
        for (comp, hint) in keys.iter().zip(hints) {
            let crate::syntax::IndexComponent::Expr(expr) = comp else {
                unreachable!("syntax window handled above");
            };
            if let ExprKind::FromEnd(offset) = &expr.kind {
                self.negative_from_end_warning(offset);
                let off = self.window_i64_bound(offset)?;
                if off.ty.contains_error() {
                    return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
                }
                pre.push(PreChecked::FromEnd {
                    offset: off,
                    span: expr.span,
                });
            } else {
                let typed = self.expression(expr, hint.as_ref())?;
                if typed.ty.contains_error() {
                    return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
                }
                self.check_not_slice_axis(&typed.ty, expr.span)?;
                if self.is_std_slice_sel(&typed.ty) {
                    any_sel = true;
                }
                pre.push(PreChecked::Expr { raw: expr, typed });
            }
        }

        if any_sel {
            let (Some(pos_uid), Some(sel_uid)) =
                (self.std_slice_union("Pos"), self.std_slice_union("Sel"))
            else {
                unreachable!("Slice.Sel value present implies Slice unions exist");
            };
            let pos_ty = Type::Union(pos_uid, Box::new([]));
            let sel_ty = Type::Union(sel_uid, Box::new([]));
            let mut sels = Vec::with_capacity(pre.len());
            for item in pre {
                match item {
                    PreChecked::FromEnd {
                        offset,
                        span: comp_span,
                    } => {
                        let pos = Self::construct_union_payload(
                            pos_uid,
                            1,
                            pos_ty.clone(),
                            offset,
                            comp_span,
                        );
                        sels.push(Self::construct_union_payload(
                            sel_uid,
                            0,
                            sel_ty.clone(),
                            pos,
                            comp_span,
                        ));
                    }
                    PreChecked::Expr { raw, typed } => {
                        sels.push(self.expr_to_sel_item(raw, typed, pos_uid, sel_uid)?);
                    }
                }
            }
            return self.finish_window_sels(
                span,
                base_expr,
                &outer_brackets,
                value,
                sels,
                cover,
                chain_kind,
                built_in_expected,
            );
        }

        let items: Vec<(TypedExpr, bool)> = pre
            .into_iter()
            .map(|item| match item {
                PreChecked::FromEnd {
                    mut offset,
                    span: comp_span,
                } => {
                    offset.span = comp_span;
                    (offset, true)
                }
                PreChecked::Expr { typed, .. } => (typed, false),
            })
            .collect();
        let key = self.build_element_or_pos_key(span, &self_ty, false, false, items)?;
        let expected_after = match cover {
            IndexBorrowCover::Uncovered => built_in_expected,
            IndexBorrowCover::Direct { .. } | IndexBorrowCover::ChainInner { .. } => None,
        };
        self.index_access_typed(
            span,
            base_expr,
            &outer_brackets,
            value,
            key,
            cover,
            chain_kind,
            true,
            expected_after,
            false,
        )
    }

    pub(in crate::check) fn callback_local(&mut self, ty: Type, span: Span) -> Local {
        let id = self.next_local;
        self.next_local += 1;
        Local {
            id,
            ty,
            name: format!("$convention.{id}"),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        }
    }

    pub(in crate::check) fn index_generated_local(
        &mut self,
        prefix: &str,
        ty: Type,
        span: Span,
    ) -> Local {
        let id = self.next_local;
        self.next_local += 1;
        Local {
            id,
            ty,
            name: format!("{prefix}{id}"),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        }
    }

    pub(in crate::check) fn is_simple_index_place(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(_) => true,
            TypedExprKind::Field(inner, _) => self.is_simple_index_place(inner),
            TypedExprKind::Dereference(inner)
            | TypedExprKind::UnionPayload { value: inner, .. } => {
                self.is_immutable_ref_chain(inner)
            }
            _ => false,
        }
    }

    pub(in crate::check) fn is_immutable_ref_chain(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(id) => !self.mutable_locals.contains(id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::UnionPayload { value: inner, .. } => {
                self.is_immutable_ref_chain(inner)
            }
            _ => false,
        }
    }

    /// A58: whether `expr` is an immutable place suitable for resolving `$` directly without moving
    /// into a stage local. Separate from `is_immutable_ref_chain` (D3), which A56 uses for index bases.
    fn is_immutable_pipe_place(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(id) => !self.mutable_locals.contains(id),
            TypedExprKind::Field(inner, _) | TypedExprKind::UnionPayload { value: inner, .. } => {
                self.is_immutable_pipe_place(inner)
            }
            TypedExprKind::Dereference(inner) => match &inner.kind {
                TypedExprKind::Call(callee, args)
                    if matches!(
                        callee.kind,
                        TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                            builtin: Builtin::RcGet | Builtin::ArcGet,
                            ..
                        }))
                    ) && args.len() == 1 =>
                {
                    matches!(
                        &args[0].kind,
                        TypedExprKind::Borrow(target, false) if self.is_immutable_pipe_place(target)
                    )
                }
                _ => {
                    matches!(self.inference.resolve(&inner.ty), Type::Reference(_, false))
                        && self.is_immutable_pipe_place(inner)
                }
            },
            _ => false,
        }
    }

    /// A58: whether `expr` is an owned, immutable `Maybe` place (`let m`, `own` parameter, or nested
    /// `|?>` payload projection of one), excluding `let mut` and `borrowed` view locals.
    fn is_owned_immutable_maybe_place(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(id) => {
                !self.mutable_locals.contains(id) && !self.borrowed.contains(id)
            }
            TypedExprKind::UnionPayload { value, .. } => self.is_owned_immutable_maybe_place(value),
            _ => false,
        }
    }

    /// A58 (D4): preserves an elided `lhs |> rhs` place tree for semantic indexing so LSP hover,
    /// definition, references, rename, and dot-completion receivers remain intact on every node.
    fn note_elided_pipe_lhs(&mut self, expr: &TypedExpr) {
        if self.indexing {
            self.name_uses
                .push((expr.span, NameTarget::ElidedExpr(Box::new(expr.clone()))));
        }
    }

    /// A58 (D4) / GA07: resolves open inference types and gives every node in one occurrence of
    /// `$` the span `dollar_span`, so ownership diagnostics and `value borrowed here` notes on
    /// inner dereference operands and `Rc.get`/`Arc.get` borrows carry `$`'s 1-character span.
    fn instantiate_pipe_topic(&mut self, mut place: TypedExpr, dollar_span: Span) -> TypedExpr {
        self.rewrite_pipe_topic_tree(&mut place, dollar_span);
        place
    }

    fn rewrite_pipe_topic_tree(&mut self, expr: &mut TypedExpr, dollar_span: Span) {
        expr.ty = self.inference.resolve(&expr.ty);
        expr.span = dollar_span;
        match &mut expr.kind {
            TypedExprKind::Local(_) => {}
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::Borrow(inner, _)
            | TypedExprKind::UnionPayload { value: inner, .. } => {
                self.rewrite_pipe_topic_tree(inner, dollar_span);
            }
            TypedExprKind::Call(callee, args) => {
                self.rewrite_pipe_topic_tree(callee, dollar_span);
                for arg in args {
                    self.rewrite_pipe_topic_tree(arg, dollar_span);
                }
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                for ty in &mut instance.types {
                    *ty = self.inference.resolve(ty);
                }
            }
            _ => unreachable!("pipe topic place contains only local/field/payload/deref/rc-get"),
        }
    }

    fn pipe_topic_root_local(expr: &TypedExpr) -> Option<usize> {
        let mut node = expr;
        loop {
            node = match &node.kind {
                TypedExprKind::Local(id) => return Some(*id),
                TypedExprKind::Field(inner, _)
                | TypedExprKind::Dereference(inner)
                | TypedExprKind::Borrow(inner, _)
                | TypedExprKind::UnionPayload { value: inner, .. } => inner,
                TypedExprKind::Call(callee, args)
                    if args.len() == 1
                        && matches!(
                            callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(_))
                        ) =>
                {
                    &args[0]
                }
                _ => return None,
            };
        }
    }

    pub(in crate::check) fn is_local_ref_chain(expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(_) => true,
            TypedExprKind::Field(inner, _) | TypedExprKind::Dereference(inner) => {
                Self::is_local_ref_chain(inner)
            }
            _ => false,
        }
    }

    pub(in crate::check) fn is_mut_target_simple_or_d9(expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Local(_) => true,
            TypedExprKind::Field(inner, _) => Self::is_mut_target_simple_or_d9(inner),
            TypedExprKind::Dereference(inner) => Self::is_local_ref_chain(inner),
            _ => false,
        }
    }

    /// G86: an exclusive reference that `pin_reference` can reborrow. A write through a shared
    /// one is rejected by the ownership pass, with the place as it is.
    fn is_exclusive_local_ref_chain(reference: &TypedExpr) -> bool {
        matches!(reference.ty, Type::Reference(_, true)) && Self::is_local_ref_chain(reference)
    }

    /// G86: whether `key` assigns or exclusively borrows the place that holds a reference that
    /// `place` dereferences (`r = ref mut ys` for `(deref r)[..]`), or a place that contains it.
    /// The lowering binds such a key in front of the place, which it leaves where the element
    /// is used, so the place would read the redirected reference: "base, then key" needs the
    /// reference pinned in front of the key (`pin_reference`). The places are compared by their
    /// paths: an assignment through another reference to the holder (`c.items = ..` after
    /// `let c = ref mut cell`) is not seen.
    fn key_redirects_place(key: &TypedExpr, place: &TypedExpr) -> bool {
        fn same_place(left: &TypedExpr, right: &TypedExpr) -> bool {
            match (&left.kind, &right.kind) {
                (TypedExprKind::Local(left), TypedExprKind::Local(right)) => left == right,
                (TypedExprKind::Field(left, name), TypedExprKind::Field(right, other)) => {
                    name == other && same_place(left, right)
                }
                (TypedExprKind::Dereference(left), TypedExprKind::Dereference(right)) => {
                    same_place(left, right)
                }
                _ => false,
            }
        }
        // `read`: the value of `place` is read, because a `deref` above it loads a reference
        // from it.
        fn redirects(written: &TypedExpr, place: &TypedExpr, read: bool) -> bool {
            (read && same_place(written, place))
                || match &place.kind {
                    TypedExprKind::Dereference(inner) => redirects(written, inner, true),
                    TypedExprKind::Field(inner, _) | TypedExprKind::Index(inner, _) => {
                        redirects(written, inner, read)
                    }
                    _ => false,
                }
        }
        let mut stack = vec![key];
        while let Some(current) = stack.pop() {
            if let TypedExprKind::Assign(written, _) | TypedExprKind::Borrow(written, true) =
                &current.kind
                && redirects(written, place, false)
            {
                return true;
            }
            let _ = current.try_for_each_child(&mut |child| {
                stack.push(child);
                Ok(())
            });
        }
        false
    }

    /// G86: binds a reborrow of the exclusive reference `reference` (a local, or a field or a
    /// target of one) to a local, in front of a key that redirects it. The reborrow reads the
    /// reference where the place is written in the source and moves nothing out of its holder,
    /// which the key may then assign. The ownership pass knows the `$index.pin.` local by its
    /// name: a conflict with the reborrow gets a help that names the key.
    fn pin_reference(
        &mut self,
        reference: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        self.reborrow_reference_to_local("$index.pin.", reference, bindings)
    }

    /// GD72: reborrows an exclusive reference expression without moving it.
    fn reborrow_mut_ref(inner: TypedExpr) -> TypedExpr {
        let span = inner.span;
        let operand = Self::reborrow_operand(inner);
        let ty = Type::Reference(Box::new(operand.ty.clone()), true);
        TypedExpr {
            kind: TypedExprKind::Borrow(Box::new(operand), true),
            ty,
            span,
        }
    }

    /// GD72: binds a non-local exclusive reference into a generated local (reborrowing places so
    /// the holder is not moved).
    fn bind_mut_ref_arg(
        &mut self,
        prefix: &str,
        inner: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        if inner.is_place() {
            return self.reborrow_reference_to_local(prefix, inner, bindings);
        }
        let ref_ty = self.inference.resolve(&inner.ty);
        let ref_span = inner.span;
        let ref_local = self.index_generated_local(prefix, ref_ty.clone(), ref_span);
        let ref_id = ref_local.id;
        bindings.push((ref_local, inner));
        TypedExpr {
            kind: TypedExprKind::Local(ref_id),
            ty: ref_ty,
            span: ref_span,
        }
    }

    /// GD72: peels all `ref mut` layers into a place, rejecting any intermediate shared `ref`
    /// with `E1014` (`mutate_through_shared_reference`).
    fn peel_mut_ref_target(&mut self, mut target: TypedExpr) -> Result<TypedExpr, Diagnostic> {
        loop {
            let ty = self.inference.resolve(&target.ty);
            match ty {
                Type::Reference(_, true) => {
                    target.ty = ty;
                    target = Self::reborrow_operand(target);
                }
                Type::Reference(_, false) => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MutateThroughSharedReference,
                        "cannot mutate or exclusively reborrow through a shared reference",
                        target.span,
                    )
                    .with_help(
                        "write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'",
                    ));
                }
                _ => {
                    Self::require_mutable_reference(&target)?;
                    return Ok(target);
                }
            }
        }
    }

    /// G86 / G91: binds a reborrow of the exclusive reference `reference` to a generated `prefix`
    /// local without moving the reference out of its holder.
    fn reborrow_reference_to_local(
        &mut self,
        prefix: &str,
        mut reference: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        reference.ty = self.inference.resolve(&reference.ty);
        let span = reference.span;
        let ref_ty = reference.ty.clone();
        let target = Self::reborrow_operand(reference);
        let (kind, ty) = if ref_ty.is_view() {
            Self::whole_view(target)
        } else {
            (TypedExprKind::Borrow(Box::new(target), true), ref_ty)
        };
        let local = self.index_generated_local(prefix, ty.clone(), span);
        let id = local.id;
        bindings.push((
            local,
            TypedExpr {
                kind,
                ty: ty.clone(),
                span,
            },
        ));
        TypedExpr {
            kind: TypedExprKind::Local(id),
            ty,
            span,
        }
    }

    pub(in crate::check) fn hoist_index_read_place(
        &mut self,
        place: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        if let TypedExprKind::Field(inner, field) = place.kind {
            let hoisted = self.hoist_index_read_place(*inner, bindings);
            return TypedExpr {
                kind: TypedExprKind::Field(Box::new(hoisted), field),
                ty: place.ty,
                span: place.span,
            };
        }
        if let TypedExprKind::Dereference(ref_expr) = place.kind {
            if !ref_expr.is_place() {
                let ref_ty = self.inference.resolve(&ref_expr.ty);
                let ref_span = ref_expr.span;
                let ref_local = self.index_generated_local("$index.ref.", ref_ty.clone(), ref_span);
                let ref_id = ref_local.id;
                bindings.push((ref_local, *ref_expr));
                return TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                        kind: TypedExprKind::Local(ref_id),
                        ty: ref_ty,
                        span: ref_span,
                    })),
                    ty: place.ty,
                    span: place.span,
                };
            }
            let place = TypedExpr {
                kind: TypedExprKind::Dereference(ref_expr),
                ty: place.ty,
                span: place.span,
            };
            return self.reborrow_index_place(place, bindings);
        }
        self.reborrow_index_place(place, bindings)
    }

    pub(in crate::check) fn reborrow_index_place(
        &mut self,
        place: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        let place_ty = self.inference.resolve(&place.ty);
        let place_span = place.span;
        let ptr_ty = Type::Reference(Box::new(place_ty.clone()), false);
        let ptr_local = self.index_generated_local("$index.place.", ptr_ty.clone(), place_span);
        let ptr_id = ptr_local.id;
        bindings.push((
            ptr_local,
            TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(place), false),
                ty: ptr_ty.clone(),
                span: place_span,
            },
        ));
        TypedExpr {
            kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                kind: TypedExprKind::Local(ptr_id),
                ty: ptr_ty,
                span: place_span,
            })),
            ty: place_ty,
            span: place_span,
        }
    }

    /// `pinned`: a key that is evaluated behind this place redirects a reference that the place
    /// dereferences (G86, `key_redirects_place`).
    pub(in crate::check) fn hoist_index_mut_place(
        &mut self,
        place: TypedExpr,
        pinned: bool,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        match place.kind {
            TypedExprKind::Field(inner, field) => {
                let hoisted = self.hoist_index_mut_place(*inner, pinned, bindings);
                TypedExpr {
                    kind: TypedExprKind::Field(Box::new(hoisted), field),
                    ty: place.ty,
                    span: place.span,
                }
            }
            TypedExprKind::Index(inner, idx) => {
                let pinned = pinned || Self::key_redirects_place(&idx, &inner);
                let hoisted_inner = self.hoist_index_mut_place(*inner, pinned, bindings);
                let hoisted_idx = match *idx {
                    TypedExpr {
                        kind: TypedExprKind::FromEnd { offset, after },
                        ty,
                        span,
                    } if !offset.is_index_const() => {
                        let off_ty = self.inference.resolve(&offset.ty);
                        let off_span = offset.span;
                        let off_local =
                            self.index_generated_local("$index.key.", off_ty.clone(), off_span);
                        let off_id = off_local.id;
                        bindings.push((off_local, *offset));
                        TypedExpr {
                            kind: TypedExprKind::FromEnd {
                                offset: Box::new(TypedExpr {
                                    kind: TypedExprKind::Local(off_id),
                                    ty: off_ty,
                                    span: off_span,
                                }),
                                after,
                            },
                            ty,
                            span,
                        }
                    }
                    idx if idx.is_index_const() => idx,
                    idx => {
                        let idx_ty = self.inference.resolve(&idx.ty);
                        let idx_span = idx.span;
                        let idx_local =
                            self.index_generated_local("$index.key.", idx_ty.clone(), idx_span);
                        let idx_id = idx_local.id;
                        bindings.push((idx_local, idx));
                        TypedExpr {
                            kind: TypedExprKind::Local(idx_id),
                            ty: idx_ty,
                            span: idx_span,
                        }
                    }
                };
                TypedExpr {
                    kind: TypedExprKind::Index(Box::new(hoisted_inner), Box::new(hoisted_idx)),
                    ty: place.ty,
                    span: place.span,
                }
            }
            TypedExprKind::Dereference(ref_expr) => {
                if pinned && Self::is_exclusive_local_ref_chain(&ref_expr) {
                    let pinned_ref = self.pin_reference(*ref_expr, bindings);
                    TypedExpr {
                        kind: TypedExprKind::Dereference(Box::new(pinned_ref)),
                        ty: place.ty,
                        span: place.span,
                    }
                } else if Self::is_local_ref_chain(&ref_expr) {
                    TypedExpr {
                        kind: TypedExprKind::Dereference(ref_expr),
                        ty: place.ty,
                        span: place.span,
                    }
                } else if !ref_expr.is_place() {
                    let ref_ty = self.inference.resolve(&ref_expr.ty);
                    let ref_span = ref_expr.span;
                    let ref_local =
                        self.index_generated_local("$index.ref.", ref_ty.clone(), ref_span);
                    let ref_id = ref_local.id;
                    bindings.push((ref_local, *ref_expr));
                    TypedExpr {
                        kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                            kind: TypedExprKind::Local(ref_id),
                            ty: ref_ty,
                            span: ref_span,
                        })),
                        ty: place.ty,
                        span: place.span,
                    }
                } else {
                    let hoisted_ref = self.hoist_index_mut_place(*ref_expr, pinned, bindings);
                    TypedExpr {
                        kind: TypedExprKind::Dereference(Box::new(hoisted_ref)),
                        ty: place.ty,
                        span: place.span,
                    }
                }
            }
            other => TypedExpr {
                kind: other,
                ty: place.ty,
                span: place.span,
            },
        }
    }

    /// A56: whether `key@[base]`, checked as the built-in `base[key]` (which reads its base
    /// first), could be told from an evaluation that takes the key first. It mirrors the bases
    /// that `base[key]` hoists in front of a call's key, and lets two pure reads commute.
    fn key_first_order_observable(&self, key: &TypedExpr, base: &TypedExpr) -> bool {
        fn pure_place(checker: &Checker, base: &TypedExpr) -> bool {
            match &base.kind {
                TypedExprKind::Local(_) => true,
                TypedExprKind::Field(inner, _) | TypedExprKind::Dereference(inner) => {
                    pure_place(checker, inner)
                }
                TypedExprKind::Index(inner, index) => {
                    pure_place(checker, inner) && checker.is_pure_index_key(index, false)
                }
                _ => false,
            }
        }
        // A key that is a constant or reads immutable locals only has one value whenever it is
        // evaluated; two pure reads commute.
        !self.is_pure_index_key(key, true)
            && !(self.is_pure_index_key(key, false) && pure_place(self, base))
    }

    /// A56: a key without effects: constants, locals, their fields and lengths, tuples, and
    /// built-in integer and boolean arithmetic over them (a call, a block or an assignment is
    /// not).
    /// With `stable`, every local it reads is immutable and nothing is read through a
    /// reference, so no other evaluation can change its value.
    fn is_pure_index_key(&self, key: &TypedExpr, stable: bool) -> bool {
        let scalar = |ty: &Type| matches!(ty, Type::Integer(..) | Type::Bool);
        if key.is_index_const() {
            return true;
        }
        match &key.kind {
            TypedExprKind::Local(id) => !stable || !self.mutable_locals.contains(id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Length(inner)
            | TypedExprKind::StringLength(inner)
            | TypedExprKind::Cast(inner)
            | TypedExprKind::SaturatingIndex(inner) => self.is_pure_index_key(inner, stable),
            TypedExprKind::Dereference(inner) => !stable && self.is_pure_index_key(inner, stable),
            TypedExprKind::Tuple(items) | TypedExprKind::Array(items) => items
                .iter()
                .all(|item| self.is_pure_index_key(item, stable)),
            TypedExprKind::Unary(_, inner) => {
                scalar(&inner.ty) && self.is_pure_index_key(inner, stable)
            }
            TypedExprKind::Binary(op, left, right) => {
                *op != BinaryOp::Pipe
                    && scalar(&left.ty)
                    && scalar(&right.ty)
                    && self.is_pure_index_key(left, stable)
                    && self.is_pure_index_key(right, stable)
            }
            _ => false,
        }
    }

    /// A56: `key@[container]` lends its container after the key. A call such as
    /// `Index.index key container` evaluates the key first, but the ownership pass lends the
    /// container across the key argument, so a key with effects is bound to a local in front
    /// of the call. A place is left where it is (binding it would move it).
    fn bind_key_first(
        &mut self,
        key: TypedExpr,
        bindings: &mut Vec<(Local, TypedExpr)>,
    ) -> TypedExpr {
        if key.is_place() || self.is_pure_index_key(&key, false) {
            return key;
        }
        let key_ty = self.inference.resolve(&key.ty);
        let key_span = key.span;
        let key_local = self.index_generated_local("$at.key.", key_ty.clone(), key_span);
        let key_use = TypedExpr {
            kind: TypedExprKind::Local(key_local.id),
            ty: key_ty,
            span: key_span,
        };
        bindings.push((key_local, key));
        key_use
    }

    pub(in crate::check) fn is_side_effect_free_index_expr(expr: &TypedExpr) -> bool {
        fn is_local_field_path(expr: &TypedExpr) -> bool {
            match &expr.kind {
                TypedExprKind::Local(_) => true,
                TypedExprKind::Field(inner, _) => is_local_field_path(inner),
                _ => false,
            }
        }
        if expr.is_index_const() || is_local_field_path(expr) {
            return true;
        }
        match &expr.kind {
            TypedExprKind::Tuple(items) | TypedExprKind::Array(items) => {
                items.iter().all(Self::is_side_effect_free_index_expr)
            }
            _ => false,
        }
    }

    pub(in crate::check) fn is_rhs_key_order_unobservable(
        &self,
        rhs: &TypedExpr,
        key: &TypedExpr,
    ) -> bool {
        if key.is_index_const() || rhs.is_index_const() {
            return true;
        }
        if !Self::is_side_effect_free_index_expr(rhs) || !Self::is_side_effect_free_index_expr(key)
        {
            return false;
        }
        fn root_local(expr: &TypedExpr) -> Option<usize> {
            match &expr.kind {
                TypedExprKind::Local(id) => Some(*id),
                TypedExprKind::Field(inner, _) => root_local(inner),
                _ => None,
            }
        }
        fn collect_reads(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
            if let Some(id) = root_local(expr) {
                out.insert(id);
                return;
            }
            if let TypedExprKind::Tuple(items) | TypedExprKind::Array(items) = &expr.kind {
                for item in items {
                    collect_reads(item, out);
                }
            }
        }
        fn collect_moved_by_value(
            checker: &Checker<'_>,
            expr: &TypedExpr,
            out: &mut BTreeSet<usize>,
        ) {
            if let Some(id) = root_local(expr) {
                let ty = checker.inference.resolve(&expr.ty);
                if !ty.is_copy(&checker.types) && !checker.inference.is_numeric_literal(&ty) {
                    out.insert(id);
                }
                return;
            }
            if let TypedExprKind::Tuple(items) | TypedExprKind::Array(items) = &expr.kind {
                for item in items {
                    collect_moved_by_value(checker, item, out);
                }
            }
        }
        let mut rhs_reads = BTreeSet::new();
        let mut key_reads = BTreeSet::new();
        let mut rhs_moved = BTreeSet::new();
        let mut key_moved = BTreeSet::new();
        collect_reads(rhs, &mut rhs_reads);
        collect_reads(key, &mut key_reads);
        collect_moved_by_value(self, rhs, &mut rhs_moved);
        if let TypedExprKind::Tuple(items) | TypedExprKind::Array(items) = &key.kind {
            for item in items {
                collect_moved_by_value(self, item, &mut key_moved);
            }
        }
        rhs_moved.is_disjoint(&key_reads) && key_moved.is_disjoint(&rhs_reads)
    }

    pub(in crate::check) fn callable_effect(
        &mut self,
        mut value: TypedExpr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let actual = self.inference.resolve(&value.ty);
        let expected = self.inference.resolve(expected);
        let (Some(actual), Some(expected)) = (actual.function_purity(), expected.function_purity())
        else {
            return Ok(value);
        };
        if actual == expected || !expected {
            return Ok(value);
        }
        if expected
            && !matches!(
                value.kind,
                TypedExprKind::Function(_)
                    | TypedExprKind::GenericFunction(..)
                    | TypedExprKind::Lambda(..)
                    | TypedExprKind::Closure(..)
                    | TypedExprKind::Method(..)
                    | TypedExprKind::TypeFunction(..)
            )
        {
            return Err(Diagnostic::of(
                DiagnosticKind::ImpureCallbackForPureContract,
                "an unknown ordinary callback cannot satisfy a pure function contract; pass a pure callback or a closed function",
                value.span,
            ));
        }
        value.ty = self.inference.resolve(&value.ty);
        value.ty.set_function_purity(expected);
        self.pure_values = true;
        Ok(value)
    }

    pub(in crate::check) fn callback_adapter(
        &mut self,
        value: TypedExpr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let actual = self.inference.resolve(&value.ty);
        let Type::Function(actual_parameters, actual_result) = &actual else {
            return Ok(value);
        };
        let Type::Function(expected_parameters, expected_result) = expected else {
            return Ok(value);
        };
        let mut exact = self.inference.clone();
        // GA29 (D1): a parameter type that is still open (`let scale = \v -> v * 3 + 1`) takes
        // `ref T` here when every class constraint that this decides keeps a candidate, or when
        // the adapter would copy heap data for each call; otherwise the adapter below reads the
        // value `T`, as the lambda written in place does.
        let exact_ok = exact
            .unify(&actual, expected, &self.types, value.span)
            .is_ok();
        let failed = if exact_ok {
            self.failing_candidates(&exact, value.span)
        } else {
            Vec::new()
        };
        if exact_ok
            && (failed.is_empty() || self.copies_heap_data(actual_parameters, expected_parameters))
        {
            self.inference = exact;
            return Ok(value);
        }
        if actual_parameters.len() != expected_parameters.len() {
            return Ok(value);
        }
        let mut trial = self.inference.clone();
        let mut adapted = false;
        // The positions where the function value takes the referent of a `ref T` parameter.
        let mut reads = vec![false; actual_parameters.len()];
        for (index, (actual, expected)) in actual_parameters
            .iter()
            .zip(expected_parameters.iter())
            .enumerate()
        {
            let (actual, expected) = match (actual, expected) {
                (Type::Reference(inner, false), expected)
                    if !matches!(expected, Type::Reference(..)) =>
                {
                    adapted = true;
                    (inner.as_ref(), expected)
                }
                (actual, Type::Reference(inner, false))
                    if !matches!(actual, Type::Reference(..)) =>
                {
                    adapted = true;
                    reads[index] = true;
                    (actual, inner.as_ref())
                }
                _ => (actual, expected),
            };
            if trial
                .unify(actual, expected, &self.types, value.span)
                .is_err()
            {
                return Ok(value);
            }
        }
        if !adapted
            || trial
                .unify(actual_result, expected_result, &self.types, value.span)
                .is_err()
        {
            return Ok(value);
        }
        // GA47: when a read-callback adapter was chosen while a referent was still open, record
        // the failing constraints against `exact` so `finish` enforces GA29 D8 if that referent
        // resolves to a heap-owning `Copy` type later in the function.
        if exact_ok && !failed.is_empty() && reads.iter().any(|&read| read) {
            let referents: Vec<Type> = expected_parameters
                .iter()
                .zip(reads.iter())
                .filter_map(|(expected, &read)| match expected {
                    Type::Reference(referent, false) if read => {
                        let resolved = self.inference.resolve(referent);
                        self.inference.is_open(&resolved).then_some(resolved)
                    }
                    _ => None,
                })
                .collect();
            if !referents.is_empty() {
                self.deferred_heap_adapters.push(DeferredHeapAdapter {
                    referents,
                    constraints: failed,
                });
            }
        }
        self.inference = trial;
        let span = value.span;
        let mut parameters = Vec::new();
        let mut arguments = Vec::new();
        for (index, (parameter, actual)) in expected_parameters
            .iter()
            .zip(actual_parameters.iter())
            .enumerate()
        {
            let parameter = self.callback_local(self.inference.resolve(parameter), span);
            let value = TypedExpr {
                kind: TypedExprKind::Local(parameter.id),
                ty: parameter.ty.clone(),
                span,
            };
            // GA29 (D4): read the referent through one dereference, whose type may still be open
            // (the element of an array literal), where `coerce_argument` would not dereference.
            arguments.push(match parameter.ty.dereferenced() {
                Some(ty) if reads[index] => TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(value)),
                    ty,
                    span,
                },
                _ => self.coerce_argument(value, actual)?,
            });
            parameters.push(parameter);
        }
        let result = self.inference.resolve(expected_result);
        // PR52 Item A: a first-class named function reference needs no capture environment; call it
        // directly with all adapted arguments so read-callback adaptation allocates nothing. Keep
        // direct-call-only externs and builtins on the bare-reference path so E1008 validators run.
        let mut direct_ref = &value;
        while let TypedExprKind::Cast(inner) = &direct_ref.kind {
            direct_ref = inner;
        }
        let can_inline_direct_ref = match &direct_ref.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => {
                !self.names.direct_only_externs.contains(id)
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                !instance.builtin.is_objc()
                    && !(instance.builtin.is_com() && instance.builtin != Builtin::ComAnchorError)
                    && !matches!(
                        instance.builtin,
                        Builtin::FnPtrOf
                            | Builtin::DynOf
                            | Builtin::ZStringLiteral
                            | Builtin::ZUtf8StringLiteral
                            | Builtin::SimdAlignr
                    )
            }
            TypedExprKind::GenericFunction(..) => true,
            _ => false,
        };
        if can_inline_direct_ref {
            let mut callee = direct_ref.clone();
            callee.ty = self.inference.resolve(&callee.ty);
            if let TypedExprKind::GenericFunction(_, ref mut types) = callee.kind {
                for ty in types.iter_mut() {
                    *ty = self.inference.resolve(ty);
                }
            }
            if let TypedExprKind::Function(FunctionRef::Builtin(ref mut instance)) = callee.kind {
                for ty in instance.types.iter_mut() {
                    *ty = self.inference.resolve(ty);
                }
            }
            return Ok(TypedExpr {
                kind: TypedExprKind::Lambda(Box::new(TypedLambda {
                    parameters,
                    captures: Vec::new(),
                    body: Box::new(TypedExpr {
                        kind: TypedExprKind::Call(Box::new(callee), arguments),
                        ty: result,
                        span,
                    }),
                    owned: false,
                    recursive: Vec::new(),
                })),
                ty: self.inference.resolve(expected),
                span,
            });
        }
        let captured = self.callback_local(self.inference.resolve(&value.ty), span);
        let callback = TypedExpr {
            kind: TypedExprKind::Local(captured.id),
            ty: captured.ty.clone(),
            span,
        };
        let lambda = TypedExpr {
            kind: TypedExprKind::Lambda(Box::new(TypedLambda {
                parameters,
                captures: vec![captured.clone()],
                body: Box::new(TypedExpr {
                    kind: TypedExprKind::Call(Box::new(callback), arguments),
                    ty: result,
                    span,
                }),
                owned: false,
                recursive: Vec::new(),
            })),
            ty: self.inference.resolve(expected),
            span,
        };
        Ok(TypedExpr {
            ty: lambda.ty.clone(),
            kind: TypedExprKind::Block {
                bindings: vec![(captured, value)],
                result: Box::new(lambda),
            },
            span,
        })
    }

    /// GA29 (D1): whether every class constraint whose type `trial`, a copy of `self.inference`
    /// with more solutions, decides further still has a candidate: an instance, by the rule of
    /// `unifies_respecting_constraints`, or a constraint of the same class that the checked
    /// function declares, or a superclass of one, whose type the bound type can still become
    /// (`Eq<ref 'a>` for `Eq<ref ?T>` in a default method whose class has the superclass
    /// `Eq<ref 'a>`). The constraints are the body's and those of the generic functions that it
    /// instantiated (`call_constraints`), as for `result_allows_reference`.
    fn keeps_candidates(&self, trial: &Inference) -> bool {
        self.failing_candidates(trial, Span::default()).is_empty()
    }

    fn has_failing_ref_constraint(
        &self,
        constraints_from: usize,
        call_constraints_from: usize,
    ) -> bool {
        let declared = self
            .function
            .and_then(|id| self.signatures.get(id))
            .map_or(&[][..], |scheme| &scheme.constraints[..]);
        self.constraints[constraints_from..]
            .iter()
            .map(|constraint| (constraint.class, &constraint.ty))
            .chain(
                self.call_constraints[call_constraints_from..]
                    .iter()
                    .map(|(class, ty)| (*class, ty)),
            )
            .any(|(class, ty)| {
                let bound = self.inference.resolve(ty);
                matches!(bound, Type::Reference(..))
                    && !bound.contains_error()
                    && !self
                        .classes
                        .has_direct_candidate(class, &bound, &self.types)
                    && !declared.iter().any(|constraint| {
                        self.classes
                            .normalize(constraint, &self.types)
                            .is_ok_and(|available| {
                                available.iter().any(|given| {
                                    given.class == class
                                        && self
                                            .inference
                                            .clone()
                                            .unify(&given.ty, &bound, &self.types, given.span)
                                            .is_ok()
                                })
                            })
                    })
            })
    }

    fn failing_candidates(&self, trial: &Inference, fallback_span: Span) -> Vec<Constraint> {
        let declared = self
            .function
            .and_then(|id| self.signatures.get(id))
            .map_or(&[][..], |scheme| &scheme.constraints[..]);
        self.constraints
            .iter()
            .map(|constraint| (constraint.class, &constraint.ty, constraint.span))
            .chain(
                self.call_constraints
                    .iter()
                    .map(|(class, ty)| (*class, ty, fallback_span)),
            )
            .filter_map(|(class, ty, span)| {
                let bound = trial.resolve(ty);
                let ok = bound == self.inference.resolve(ty)
                    || bound.contains_error()
                    || matches!(bound, Type::Infer(_) | Type::Variable(_))
                    || self
                        .classes
                        .has_direct_candidate(class, &bound, &self.types)
                    || declared.iter().any(|constraint| {
                        self.classes
                            .normalize(constraint, &self.types)
                            .is_ok_and(|available| {
                                available.iter().any(|given| {
                                    given.class == class
                                        && trial
                                            .clone()
                                            .unify(&given.ty, &bound, &self.types, given.span)
                                            .is_ok()
                                })
                            })
                    });
                (!ok).then_some(Constraint {
                    class,
                    ty: bound,
                    span,
                })
            })
            .collect()
    }

    /// GA29: whether the adapter of `callback_adapter` would read, out of a `ref T` parameter, a
    /// `T` that a `def` parameter reads through a reference and that is `Copy`, counting the open
    /// types in it as numbers (`[i64]`, `[{integer}]`, a record with an array field): it would copy
    /// the heap data for each call, where the lambda written in place reads it through the
    /// reference. A `T` that is still open is not known to own heap data.
    fn copies_heap_data(&self, actual: &[Type], expected: &[Type]) -> bool {
        actual
            .iter()
            .zip(expected)
            .any(|(actual, expected)| match expected {
                Type::Reference(referent, false) if !matches!(actual, Type::Reference(..)) => {
                    let referent = self.inference.resolve(referent);
                    let numbers = polymorph::map_type(&referent, &mut |part| match part {
                        Type::Infer(_) => Type::I64,
                        _ => part.clone(),
                    });
                    read_by_default(&referent, &self.types) && numbers.is_copy(&self.types)
                }
                _ => false,
            })
    }

    /// Whether `actual`, open only in number literal types (as `ref {integer}`
    /// is), can still become `expected`; such a value is not a reference.
    pub(in crate::check) fn literal_match(&self, actual: &Type, expected: &Type) -> bool {
        fn closed(checker: &Checker<'_>, ty: &Type, open: &mut bool) -> bool {
            match ty {
                Type::Infer(_) => {
                    *open = true;
                    checker.inference.is_numeric_literal(ty)
                }
                Type::Partial(_) | Type::Application(..) => false,
                Type::Array(ty)
                | Type::ArrayView(ty)
                | Type::FixedArray(ty, _)
                | Type::List(ty)
                | Type::Vec(ty)
                | Type::Once(ty)
                | Type::FnPtr(ty)
                | Type::Shared(ty, _)
                | Type::Reference(ty, _) => closed(checker, ty, open),
                Type::Function(parameters, result) => {
                    parameters.iter().all(|ty| closed(checker, ty, open))
                        && closed(checker, result, open)
                }
                Type::Tuple(types) => types.iter().all(|ty| closed(checker, ty, open)),
                Type::Record(_, types) | Type::Union(_, types) => {
                    types.iter().all(|ty| closed(checker, ty, open))
                }
                _ => true,
            }
        }
        let actual = self.inference.resolve(actual);
        let expected = self.inference.resolve(expected);
        // GA50: a reference such as `ref mut SliceIter<{integer}>` must not match an open
        // non-reference referent `?it`, or `coerce_argument` skips reborrowing.
        if matches!(actual, Type::Reference(..)) && !matches!(expected, Type::Reference(..)) {
            return false;
        }
        let mut open = false;
        if !closed(self, &actual, &mut open) || !open {
            return false;
        }
        let mut trial = self.inference.clone();
        trial
            .unify(&actual, &expected, &self.types, Span::default())
            .is_ok()
    }

    pub(in crate::check) fn reject_packed_mutable_borrow(
        value: &TypedExpr,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        let mut cur = value;
        loop {
            match &cur.kind {
                TypedExprKind::Field(base, index) => {
                    if let Type::Record(id, _) = &base.ty
                        && types.records[*id].packed.is_some()
                    {
                        let fname = &types.records[*id].fields[*index].0;
                        return Err(Diagnostic::of(
                            DiagnosticKind::CollectionElementExclusiveBorrow,
                            format!(
                                "cannot borrow packed record field '{fname}' as mutable; assign '{fname}' directly or update the record"
                            ),
                            value.span,
                        ));
                    }
                    cur = base;
                }
                TypedExprKind::Index(base, _) => cur = base,
                _ => return Ok(()),
            }
        }
    }

    pub(in crate::check) fn check_packed_field_assign(
        &self,
        place: &TypedExpr,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        if let TypedExprKind::Field(base, field_index) = &place.kind
            && let Type::Record(id, _) = &base.ty
            && let Some(packed) = &self.types.records[*id].packed
        {
            if packed.has_explicit_mut {
                if !packed.fields[*field_index].mutable {
                    let fname = &self.types.records[*id].fields[*field_index].0;
                    return Err(Diagnostic::of(
                        DiagnosticKind::AssignToImmutablePlace,
                        format!(
                            "field '{fname}' of '@packed' record is not declared 'mut'; add 'mut {fname}' or update with '{{ r with {fname} = ... }}'"
                        ),
                        span,
                    ));
                }
                return Ok(true);
            }
            return Ok(self.read_conventions);
        }
        Ok(false)
    }

    pub(in crate::check) fn require_mutable_reference(place: &TypedExpr) -> Result<(), Diagnostic> {
        let mut cur = place;
        while let TypedExprKind::Dereference(reference) = &cur.kind {
            if matches!(reference.ty, Type::Reference(_, false)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::MutateThroughSharedReference,
                    "cannot mutate or exclusively reborrow through a shared reference",
                    place.span,
                ));
            }
            cur = reference;
        }
        Ok(())
    }

    pub(in crate::check) fn autoderef(mut value: TypedExpr) -> TypedExpr {
        while let Some(ty) = value.ty.dereferenced() {
            let span = value.span;
            value = TypedExpr {
                kind: TypedExprKind::Dereference(Box::new(value)),
                ty,
                span,
            };
        }
        value
    }

    pub(in crate::check) fn autoderef_read(
        &mut self,
        mut value: TypedExpr,
        outer_span: Span,
    ) -> TypedExpr {
        loop {
            let resolved = self.inference.resolve(&value.ty);
            value.ty = resolved;
            if let Some(ty) = value.ty.dereferenced() {
                let span = value.span;
                value = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(value)),
                    ty,
                    span,
                };
                continue;
            }
            if let Type::Shared(inner, kind @ (SharedKind::Rc | SharedKind::Arc)) = &value.ty {
                let elem_ty = self.inference.resolve(inner);
                let shared_ty = value.ty.clone();
                let val_span = value.span;
                let builtin = match kind {
                    SharedKind::Rc => Builtin::RcGet,
                    SharedKind::Arc => Builtin::ArcGet,
                    SharedKind::RcWeak | SharedKind::ArcWeak => unreachable!(),
                };
                let borrow_span = if !value.is_place() {
                    if constants::constant_id(&value)
                        .is_none_or(|id| !self.names.constants.contains(&id))
                    {
                        self.explicit_rvalue_borrows.push((
                            outer_span.source,
                            outer_span.start,
                            outer_span.end,
                        ));
                    }
                    outer_span
                } else {
                    val_span
                };
                let ref_shared_ty = Type::Reference(Box::new(shared_ty), false);
                let ref_elem_ty = Type::Reference(Box::new(elem_ty.clone()), false);
                let callee_ty = Type::function(vec![ref_shared_ty.clone()], ref_elem_ty.clone());
                let call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                                builtin,
                                types: vec![elem_ty.clone()],
                            })),
                            ty: callee_ty,
                            span: val_span,
                        }),
                        vec![TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(value), false),
                            ty: ref_shared_ty,
                            span: borrow_span,
                        }],
                    ),
                    ty: ref_elem_ty,
                    span: val_span,
                };
                value = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(call)),
                    ty: elem_ty,
                    span: val_span,
                };
                continue;
            }
            break;
        }
        value
    }

    fn peels_to_maybe(&mut self, ty: &Type, maybe_uid: usize) -> bool {
        let mut cur = self.inference.resolve(ty);
        loop {
            if matches!(&cur, Type::Union(id, args) if *id == maybe_uid && args.len() == 1) {
                return true;
            }
            if let Some(inner) = cur.dereferenced() {
                cur = self.inference.resolve(&inner);
                continue;
            }
            if let Type::Shared(inner, SharedKind::Rc | SharedKind::Arc) = &cur {
                cur = self.inference.resolve(inner);
                continue;
            }
            return false;
        }
    }

    fn autoderef_optional_key(
        &mut self,
        mut value: TypedExpr,
        target: Option<&Type>,
        maybe_uid: Option<usize>,
        outer_span: Span,
    ) -> TypedExpr {
        let resolved_target = target.map(|t| self.inference.resolve(t));
        let peel_for_maybe = maybe_uid.is_some_and(|uid| {
            let target_is_maybe = resolved_target.as_ref().is_some_and(
                |t| matches!(t, Type::Union(id, args) if *id == uid && args.len() == 1),
            );
            !target_is_maybe && self.peels_to_maybe(&value.ty, uid)
        });
        loop {
            let resolved = self.inference.resolve(&value.ty);
            value.ty = resolved;
            if let Some(uid) = maybe_uid
                && matches!(&value.ty, Type::Union(id, args) if *id == uid && args.len() == 1)
            {
                break;
            }
            if !peel_for_maybe
                && let Some(ref want) = resolved_target
                && &value.ty == want
            {
                break;
            }
            if let Some(ty) = value.ty.dereferenced() {
                let span = value.span;
                value = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(value)),
                    ty,
                    span,
                };
                continue;
            }
            if let Type::Shared(inner, kind @ (SharedKind::Rc | SharedKind::Arc)) = &value.ty {
                let elem_ty = self.inference.resolve(inner);
                let shared_ty = value.ty.clone();
                let val_span = value.span;
                let builtin = match kind {
                    SharedKind::Rc => Builtin::RcGet,
                    SharedKind::Arc => Builtin::ArcGet,
                    SharedKind::RcWeak | SharedKind::ArcWeak => unreachable!(),
                };
                let borrow_span = if !value.is_place() {
                    if constants::constant_id(&value)
                        .is_none_or(|id| !self.names.constants.contains(&id))
                    {
                        self.explicit_rvalue_borrows.push((
                            outer_span.source,
                            outer_span.start,
                            outer_span.end,
                        ));
                    }
                    outer_span
                } else {
                    val_span
                };
                let ref_shared_ty = Type::Reference(Box::new(shared_ty), false);
                let ref_elem_ty = Type::Reference(Box::new(elem_ty.clone()), false);
                let callee_ty = Type::function(vec![ref_shared_ty.clone()], ref_elem_ty.clone());
                let call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                                builtin,
                                types: vec![elem_ty.clone()],
                            })),
                            ty: callee_ty,
                            span: val_span,
                        }),
                        vec![TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(value), false),
                            ty: ref_shared_ty,
                            span: borrow_span,
                        }],
                    ),
                    ty: ref_elem_ty,
                    span: val_span,
                };
                if !peel_for_maybe
                    && let Some(ref want) = resolved_target
                    && &call.ty == want
                {
                    value = call;
                    break;
                }
                value = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(call)),
                    ty: elem_ty,
                    span: val_span,
                };
                continue;
            }
            break;
        }
        value
    }

    /// Types `$"a{x}b"`: every hole is borrowed, never consumed, and shown
    /// by `Display.display`; the pieces are joined into one string at run time.
    #[inline(never)]
    pub(in crate::check) fn unary_expression_today_with_soft(
        &mut self,
        operator: UnaryOp,
        operand: &Expr,
        expected: Option<&Type>,
        outer_soft: Option<usize>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let neg_oei = (operator == UnaryOp::Negate)
            .then(|| self.classes.class_id("Neg").unwrap())
            .filter(|&cid| self.classes.has_oei(cid));
        if let Some(cid) = neg_oei {
            self.soft_hint_class = Some(cid);
        }
        if operator == UnaryOp::Negate {
            let rat_bits = match &operand.kind {
                ExprKind::Float(_, Some(suffix)) => match crate::numeric::primitive(suffix) {
                    Some(Type::Rational(bits)) => Some(bits),
                    _ => None,
                },
                ExprKind::Integer(_, None)
                | ExprKind::WideInteger(_)
                | ExprKind::Float(_, None) => {
                    expected.and_then(|t| match self.inference.resolve(t) {
                        Type::Rational(bits) => Some(bits),
                        _ => None,
                    })
                }
                _ => None,
            };
            if let Some(bits) = rat_bits {
                let raw_text = match &operand.kind {
                    ExprKind::Integer(val, _) => val.to_string(),
                    ExprKind::WideInteger(digits) => crate::numeric::wide_radix_to_decimal(digits)
                        .ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::IntegerLiteralOutOfRange,
                                format!("integer literal is outside the range of r{bits}"),
                                span,
                            )
                        })?,
                    ExprKind::Float(text, _) => text.clone(),
                    _ => unreachable!(),
                };
                let pair = crate::numeric::rational_literal(&raw_text, bits, true, span)?;
                return self.finish_expression_with_soft(
                    TypedExprKind::Rational(Box::new(pair)),
                    Type::Rational(bits),
                    expected,
                    outer_soft,
                    span,
                );
            }
            if let ExprKind::Float(text, Some(suffix)) = &operand.kind
                && let Some(Type::FixedPoint(bits, scale)) = crate::numeric::primitive(suffix)
                && let Type::Length(s) = *scale
            {
                let scaled = crate::numeric::fixed_point_literal(text, bits, s, true, span)?;
                return self.finish_expression_with_soft(
                    TypedExprKind::Int(scaled),
                    Type::FixedPoint(bits, scale),
                    expected,
                    outer_soft,
                    span,
                );
            }
        }
        if operator == UnaryOp::Negate
            && let Some(Type::FixedPoint(bits, scale)) = expected.map(|t| self.inference.resolve(t))
        {
            let ty = Type::FixedPoint(bits, scale.clone());
            match &operand.kind {
                ExprKind::Integer(val, None) => {
                    let kind = match *scale {
                        Type::Length(s) => TypedExprKind::Int(crate::numeric::fixed_point_literal(
                            &val.to_string(),
                            bits,
                            s,
                            true,
                            span,
                        )?),
                        _ => TypedExprKind::GenericInteger(*val, true),
                    };
                    return self.finish_expression_with_soft(kind, ty, expected, outer_soft, span);
                }
                ExprKind::WideInteger(digits) => {
                    let (kind, ty) = self.wide_integer(digits, Some(&ty), true, span)?;
                    return self.finish_expression_with_soft(kind, ty, expected, outer_soft, span);
                }
                ExprKind::Float(text, None) => {
                    let kind = match *scale {
                        Type::Length(s) => TypedExprKind::Int(crate::numeric::fixed_point_literal(
                            text, bits, s, true, span,
                        )?),
                        _ => TypedExprKind::Unary(
                            UnaryOp::Negate,
                            Box::new(TypedExpr {
                                kind: TypedExprKind::GenericFloat(text.clone()),
                                ty: ty.clone(),
                                span: operand.span,
                            }),
                        ),
                    };
                    return self.finish_expression_with_soft(kind, ty, expected, outer_soft, span);
                }
                _ => {}
            }
        }
        let operand = self.expression(operand, expected)?;
        if operator == UnaryOp::Not {
            self.same(&operand.ty, &Type::Bool, span)?;
        } else if let Some(cid) = neg_oei
            && !operand.ty.contains_error()
        {
            let op_ty = self.inference.resolve(&operand.ty);
            if !self
                .classes
                .has_same_type_operator_head(cid, &op_ty, &self.types)
                && polymorph::Classes::is_named_non_builtin_type(&op_ty, self.names)
                && let Some(resolved) = self.classes.resolve_operator(
                    cid,
                    "-",
                    &op_ty,
                    None,
                    &mut self.inference,
                    &self.constraints,
                    &self.types,
                    self.names,
                    span,
                )?
            {
                let (call_kind, out_ty) =
                    self.build_oei_call(resolved, vec![(operand, false)], span)?;
                return self
                    .finish_expression_with_soft(call_kind, out_ty, expected, outer_soft, span);
            }
            self.require("Neg", operand.ty.clone(), span)?;
        } else {
            self.require(
                if operator == UnaryOp::Negate {
                    "Neg"
                } else {
                    "Bits"
                },
                operand.ty.clone(),
                span,
            )?;
        }
        let ty = operand.ty.clone();
        let kind = TypedExprKind::Unary(operator, Box::new(operand));
        let (kind, ty) = if operator == UnaryOp::Negate && self.checked_arithmetic {
            Self::checked_kind(kind, &ty, span)
        } else {
            (kind, ty)
        };
        self.finish_expression_with_soft(kind, ty, expected, outer_soft, span)
    }

    /// A40: `Some(T)` when `ty` resolves to `ref T` or `ref mut T` and the head of `T` is known
    /// (neither a type variable nor an unresolved inference variable / open application). Strips
    /// at most one reference level.
    pub(crate) fn reference_operand(&self, ty: &Type) -> Option<Type> {
        let resolved = self.inference.resolve(ty);
        let Type::Reference(inner, _) = resolved else {
            return None;
        };
        let inner = self.inference.resolve(&inner);
        if matches!(
            inner,
            Type::Variable(_) | Type::Infer(_) | Type::Application(..) | Type::Partial(_)
        ) {
            return None;
        }
        Some(inner)
    }

    pub(in crate::check) fn begin_watermark(&mut self) -> CheckerWatermark {
        CheckerWatermark {
            inference: self.inference.begin_watermark(),
            constraints_len: self.constraints.len(),
            members_len: self.members.len(),
            scopes_len: self.scopes.len(),
            old_locals_len: self.old_locals.len(),
            open_locals_len: self.open_locals.len(),
            next_local: self.next_local,
            normal_loop_depth: self.normal_loop_depth,
            return_scope: self.return_scope.clone(),
            computation_depth: self.computation_depth,
            undecided_borrows_len: self.undecided_borrows.len(),
            deferred_heap_adapters_len: self.deferred_heap_adapters.len(),
            undecided_compound_targets_len: self.undecided_compound_targets.len(),
            undecided_compound_elements_len: self.undecided_compound_elements.len(),
            compound_assigns_len: self.compound_assigns.len(),
            compound_calls_len: self.compound_calls.len(),
            compound_blocks_len: self.compound_blocks.len(),
            compound_element_helps_len: self.compound_element_helps.len(),
            chained_window_helps_len: self.chained_window_helps.len(),
            explicit_rvalue_borrows_len: self.explicit_rvalue_borrows.len(),
            arena_bracket_writes_len: self.arena_bracket_writes.len(),
            scoped_exclusive_lambdas_len: self.scoped_exclusive_lambdas.len(),
            exclusive_capture_borrows_len: self.exclusive_capture_borrows.len(),
            scoped_callback_lambda: self.scoped_callback_lambda,
            tuple_assign_arms_len: self.tuple_assign_arms.len(),
            symbolic_borrows_len: self.symbolic_borrows.len(),
            reference_borrows_len: self.reference_borrows.len(),
            format_specs_len: self.format_specs.len(),
            use_bindings_len: self.use_bindings.len(),
            piped: self.piped.clone(),
            pipe_topics_len: self.pipe_topics.len(),
            operand_len: self.operand.len(),
            integer_literals_len: self.integer_literals.len(),
            float_literals_len: self.float_literals.len(),
            families_len: self.families.len(),
            coverage_len: self.coverage.len(),
            shadowing_warnings_len: self.shadowing_warnings.len(),
            shorthand_fields_len: self.shorthand_fields.len(),
            shorthand_value_fields_len: self.shorthand_value_fields.len(),
            contract_warnings_len: self.contract_warnings.len(),
            range_warnings_len: self.range_warnings.len(),
            poisoned: self.poisoned,
            recovering: self.recovering,
            recovered_len: self.recovered.len(),
            indexing: self.indexing,
            name_uses_len: self.name_uses.len(),
            checked_arithmetic: self.checked_arithmetic,
            dyn_callee: self.dyn_callee,
            holes_searched: self.holes_searched,
            call_constraints_len: self.call_constraints.len(),
            soft_hint_class: self.soft_hint_class,
            in_mut_place_spine: self.in_mut_place_spine,
        }
    }

    pub(in crate::check) fn commit_watermark(&mut self, mark: CheckerWatermark) {
        self.inference.commit_watermark(mark.inference);
    }

    pub(in crate::check) fn rollback_watermark(&mut self, mark: CheckerWatermark) {
        self.inference.rollback_watermark(mark.inference);
        self.constraints.truncate(mark.constraints_len);
        self.members.truncate(mark.members_len);
        self.scopes.truncate(mark.scopes_len);
        self.old_locals.truncate(mark.old_locals_len);
        self.open_locals.truncate(mark.open_locals_len);
        if self.next_local > mark.next_local {
            let limit = mark.next_local;
            for scope in &mut self.scopes {
                scope.retain(|_, local| local.id < limit);
            }
            self.borrowed.retain(|&id| id < limit);
            self.mutable_locals.retain(|&id| id < limit);
            self.default_reads.retain(|&id, _| id < limit);
            self.read_value_parameters.retain(|&id| id < limit);
            self.next_local = limit;
        }
        self.normal_loop_depth = mark.normal_loop_depth;
        self.return_scope = mark.return_scope;
        self.computation_depth = mark.computation_depth;
        self.undecided_borrows.truncate(mark.undecided_borrows_len);
        self.deferred_heap_adapters
            .truncate(mark.deferred_heap_adapters_len);
        self.undecided_compound_targets
            .truncate(mark.undecided_compound_targets_len);
        self.undecided_compound_elements
            .truncate(mark.undecided_compound_elements_len);
        self.compound_assigns.truncate(mark.compound_assigns_len);
        self.compound_calls.truncate(mark.compound_calls_len);
        self.compound_blocks.truncate(mark.compound_blocks_len);
        self.compound_element_helps
            .truncate(mark.compound_element_helps_len);
        self.chained_window_helps
            .truncate(mark.chained_window_helps_len);
        self.explicit_rvalue_borrows
            .truncate(mark.explicit_rvalue_borrows_len);
        self.arena_bracket_writes
            .truncate(mark.arena_bracket_writes_len);
        self.scoped_exclusive_lambdas
            .truncate(mark.scoped_exclusive_lambdas_len);
        self.exclusive_capture_borrows
            .truncate(mark.exclusive_capture_borrows_len);
        self.scoped_callback_lambda = mark.scoped_callback_lambda;
        self.tuple_assign_arms.truncate(mark.tuple_assign_arms_len);
        self.symbolic_borrows.truncate(mark.symbolic_borrows_len);
        self.reference_borrows.truncate(mark.reference_borrows_len);
        self.format_specs.truncate(mark.format_specs_len);
        self.use_bindings.truncate(mark.use_bindings_len);
        self.piped = mark.piped;
        self.pipe_topics.truncate(mark.pipe_topics_len);
        self.operand.truncate(mark.operand_len);
        self.integer_literals.truncate(mark.integer_literals_len);
        self.float_literals.truncate(mark.float_literals_len);
        self.families.truncate(mark.families_len);
        self.coverage.truncate(mark.coverage_len);
        self.shadowing_warnings
            .truncate(mark.shadowing_warnings_len);
        self.shorthand_fields.truncate(mark.shorthand_fields_len);
        self.shorthand_value_fields
            .truncate(mark.shorthand_value_fields_len);
        self.contract_warnings.truncate(mark.contract_warnings_len);
        self.range_warnings.truncate(mark.range_warnings_len);
        self.poisoned = mark.poisoned;
        self.recovering = mark.recovering;
        self.recovered.truncate(mark.recovered_len);
        self.indexing = mark.indexing;
        self.name_uses.truncate(mark.name_uses_len);
        self.checked_arithmetic = mark.checked_arithmetic;
        self.dyn_callee = mark.dyn_callee;
        self.holes_searched = mark.holes_searched;
        self.call_constraints.truncate(mark.call_constraints_len);
        self.soft_hint_class = mark.soft_hint_class;
        self.in_mut_place_spine = mark.in_mut_place_spine;
    }

    pub(in crate::check) fn has_dead_ref_constraint(&self, from: usize) -> bool {
        self.constraints[from..].iter().any(|c| {
            let resolved = self.inference.resolve(&c.ty);
            self.reference_operand(&resolved).is_some()
                && !self
                    .classes
                    .has_direct_candidate(c.class, &resolved, &self.types)
        })
    }

    pub(in crate::check) fn has_unsatisfied_trial_constraint(&self, from: usize) -> bool {
        self.constraints[from..].iter().any(|c| {
            let resolved = self.inference.resolve(&c.ty);
            let resolved = self
                .inference
                .numeric_default(&resolved)
                .unwrap_or(resolved);
            if matches!(resolved, Type::Infer(_) | Type::Variable(_) | Type::Error) {
                return false;
            }
            !self
                .classes
                .has_direct_candidate(c.class, &resolved, &self.types)
        })
    }

    pub(in crate::check) fn try_operator_with_a40_soft(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        is_binary: bool,
        outer_soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let mark = self.begin_watermark();
        self.in_a40_tree = true;
        let today_res = if is_binary {
            self.binary_expression_today_with_soft(expression, expected, outer_soft)
        } else {
            let ExprKind::Unary(op, operand) = &expression.kind else {
                unreachable!()
            };
            self.unary_expression_today_with_soft(
                *op,
                operand,
                expected,
                outer_soft,
                expression.span,
            )
        };
        self.in_a40_tree = false;

        let is_shift = is_binary
            && matches!(
                expression.kind,
                ExprKind::Binary(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, ..)
            );
        let failed_e1003_e1005 = match &today_res {
            Err(e) => matches!(e.code, "E1003" | "E1005") || (is_shift && e.code == "E1009"),
            Ok(_) => {
                self.recovered.len() > mark.recovered_len
                    && self.recovered[mark.recovered_len..].iter().any(|e| {
                        matches!(e.code, "E1003" | "E1005") || (is_shift && e.code == "E1009")
                    })
            }
        };
        let dead_ref = today_res.is_ok()
            && self.recovered.len() == mark.recovered_len
            && self.has_dead_ref_constraint(mark.constraints_len);
        if !failed_e1003_e1005 && !dead_ref {
            self.commit_watermark(mark);
            return today_res;
        }

        self.rollback_watermark(mark);
        let trial_mark = self.begin_watermark();
        self.in_a40_trial = true;
        self.recovering = false;
        self.inference.set_quiet(true);
        let a40_res = if is_binary {
            self.a40_binary_inner(expression, expected, false, outer_soft)
                .map(|(e, _)| e)
        } else {
            self.a40_unary_inner(expression, expected, false, outer_soft)
                .map(|(e, _)| e)
        };
        self.in_a40_trial = false;

        if let Ok(a40_expr) = a40_res
            && self.recovered.len() == trial_mark.recovered_len
            && !self.has_unsatisfied_trial_constraint(trial_mark.constraints_len)
        {
            self.commit_watermark(trial_mark);
            return Ok(a40_expr);
        }

        self.rollback_watermark(trial_mark);
        self.in_a40_tree = true;
        let replay = if is_binary {
            self.binary_expression_today_with_soft(expression, expected, outer_soft)
        } else {
            let ExprKind::Unary(op, operand) = &expression.kind else {
                unreachable!()
            };
            self.unary_expression_today_with_soft(
                *op,
                operand,
                expected,
                outer_soft,
                expression.span,
            )
        };
        self.in_a40_tree = false;
        replay
    }

    pub(in crate::check) fn constraints_mention(&self, root: usize) -> bool {
        self.constraints
            .iter()
            .any(|c| self.inference.mentions(&c.ty, root))
            || self
                .members
                .iter()
                .any(|m| self.inference.mentions(&m.receiver, root))
    }

    pub(in crate::check) fn is_isolated_open_expected(&mut self, expected: Option<&Type>) -> bool {
        let Some(exp) = expected else {
            return false;
        };
        let resolved = self.inference.resolve(exp);
        let Type::Infer(root) = resolved else {
            return false;
        };
        !self.inference.is_numeric_literal(&resolved)
            && !self.locals_mention(root)
            && !self.constraints_mention(root)
    }

    pub(in crate::check) fn is_a40_nested_operator(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Binary(op, _, _) => *op != BinaryOp::Pipe,
            ExprKind::Unary(UnaryOp::Negate, inner) => !matches!(
                inner.kind,
                ExprKind::Integer(..) | ExprKind::WideInteger(_) | ExprKind::BigInt(_)
            ),
            ExprKind::Unary(UnaryOp::Not | UnaryOp::BitNot, _) => true,
            _ => false,
        }
    }

    pub(in crate::check) fn is_a40_literal(expr: &Expr) -> bool {
        if Self::untyped_number(expr) {
            return true;
        }
        match &expr.kind {
            ExprKind::Integer(..)
            | ExprKind::WideInteger(_)
            | ExprKind::Float(..)
            | ExprKind::BigInt(_)
            | ExprKind::String(_)
            | ExprKind::ByteString(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Utf8Char(_) => true,
            ExprKind::Unary(UnaryOp::Negate, inner) => {
                matches!(
                    inner.kind,
                    ExprKind::Integer(..) | ExprKind::WideInteger(_) | ExprKind::BigInt(_)
                )
            }
            _ => false,
        }
    }

    /// Checks one operand in the A40 trial. Returns `(typed_operand, self_stripped, sibling_stripped)`.
    pub(in crate::check) fn a40_check_operand(
        &mut self,
        expr: &Expr,
        hint: Option<&Type>,
        hint_is_sibling: bool,
        soft_class: Option<usize>,
    ) -> Result<(TypedExpr, bool, bool), Diagnostic> {
        if Self::is_a40_nested_operator(expr) {
            let (typed, sib_stripped) = match &expr.kind {
                ExprKind::Binary(..) => {
                    self.a40_binary_inner(expr, hint, hint_is_sibling, soft_class)?
                }
                ExprKind::Unary(..) => {
                    self.a40_unary_inner(expr, hint, hint_is_sibling, soft_class)?
                }
                _ => unreachable!(),
            };
            return Ok((typed, false, sib_stripped));
        }

        if Self::is_a40_literal(expr) {
            if let Some(h) = hint {
                let h_res = self.inference.resolve(h);
                if (hint_is_sibling || Self::untyped_number(expr))
                    && let Some(stripped_h) = self.reference_operand(&h_res)
                    && hint_is_sibling
                {
                    self.soft_hint_class = soft_class;
                    let typed = self.expression(expr, Some(&stripped_h))?;
                    return Ok((typed, false, true));
                }
            }
            self.soft_hint_class = soft_class;
            let typed = self.expression(expr, hint)?;
            return Ok((typed, false, false));
        }

        if matches!(
            expr.kind,
            ExprKind::If { .. }
                | ExprKind::IfLet(..)
                | ExprKind::Match { .. }
                | ExprKind::Try(_)
                | ExprKind::Block { .. }
                | ExprKind::Lambda(..)
        ) {
            self.soft_hint_class = soft_class;
            let typed = self.expression(expr, hint)?;
            return Ok((typed, false, false));
        }

        // Value / place / call expression: check without hint first (or for calls, try with hint
        // first if not an isolated open var / ref sibling, falling back to `None` on mismatch).
        let typed = if matches!(expr.kind, ExprKind::Call(..))
            && let Some(h) = hint
            && !(hint_is_sibling && self.reference_operand(h).is_some())
        {
            let sub = self.begin_watermark();
            self.soft_hint_class = soft_class;
            match self.expression(expr, Some(h)) {
                Ok(ok) if !self.has_dead_ref_constraint(sub.constraints_len) => {
                    self.commit_watermark(sub);
                    return Ok((ok, false, false));
                }
                _ => {
                    self.rollback_watermark(sub);
                    self.expression(expr, None)?
                }
            }
        } else {
            self.expression(expr, None)?
        };

        let Some(h) = hint else {
            return Ok((typed, false, false));
        };
        let actual = self.inference.resolve(&typed.ty);
        let h_res = self.inference.resolve(h);

        // Defer isolated open expected type on reference operands (`Some (a + b)`).
        if !hint_is_sibling
            && self.reference_operand(&actual).is_some()
            && self.is_isolated_open_expected(Some(&h_res))
        {
            return Ok((typed, false, false));
        }

        if let Some(cid) = soft_class {
            let eff_act = self
                .reference_operand(&actual)
                .unwrap_or_else(|| actual.clone());
            let eff_exp = self
                .reference_operand(&h_res)
                .unwrap_or_else(|| h_res.clone());
            if self.is_soft_operator_hint(cid, &eff_act, &eff_exp)
                && !self.unifies_respecting_constraints(&actual, &h_res)
                && self
                    .reference_operand(&actual)
                    .is_none_or(|sa| !self.unifies_respecting_constraints(&sa, &h_res))
                && !(hint_is_sibling
                    && self.reference_operand(&h_res).is_some_and(|sh| {
                        self.unifies_respecting_constraints(&actual, &sh)
                            || self
                                .reference_operand(&actual)
                                .is_some_and(|sa| self.unifies_respecting_constraints(&sa, &sh))
                    }))
            {
                return Ok((typed, false, false));
            }
        }

        if self.unifies_respecting_constraints(&actual, &h_res) {
            self.same(&actual, &h_res, typed.span)?;
            return Ok((typed, false, false));
        }

        // (1-a): strip `actual` (`ref T` -> `T`) against `h_res`.
        if let Some(sa) = self.reference_operand(&actual)
            && self.unifies_respecting_constraints(&sa, &h_res)
        {
            self.same(&sa, &h_res, typed.span)?;
            return Ok((typed, true, false));
        }

        // (1-b): strip sibling `h_res` (`ref S` -> `S`) against `actual` or stripped `actual`.
        if hint_is_sibling && let Some(sh) = self.reference_operand(&h_res) {
            if self.unifies_respecting_constraints(&actual, &sh) {
                self.same(&actual, &sh, typed.span)?;
                return Ok((typed, false, true));
            }
            if let Some(sa) = self.reference_operand(&actual)
                && self.unifies_respecting_constraints(&sa, &sh)
            {
                self.same(&sa, &sh, typed.span)?;
                return Ok((typed, true, true));
            }
        }

        self.same(&actual, &h_res, typed.span)?;
        Ok((typed, false, false))
    }

    pub(in crate::check) fn wrap_stripped_operand(
        operand: TypedExpr,
        target_ty: Type,
        direct_deref: bool,
    ) -> TypedExpr {
        let span = operand.span;
        TypedExpr {
            kind: if direct_deref {
                TypedExprKind::Dereference(Box::new(operand))
            } else {
                TypedExprKind::ReferenceOperand(Box::new(operand))
            },
            ty: target_ty,
            span,
        }
    }

    pub(in crate::check) fn a40_binary_inner(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        expected_is_sibling: bool,
        outer_soft: Option<usize>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let ExprKind::Binary(operator, _, _) = &expression.kind else {
            unreachable!()
        };
        if matches!(operator, BinaryOp::ShiftLeft | BinaryOp::ShiftRight) {
            let mark = self.begin_watermark();
            let same_res =
                self.a40_binary_core(expression, expected, expected_is_sibling, outer_soft);
            if let Ok(ok) = same_res
                && !self.has_dead_ref_constraint(mark.constraints_len)
                && !self.has_unsatisfied_trial_constraint(mark.constraints_len)
            {
                self.commit_watermark(mark);
                return Ok(ok);
            }
            self.rollback_watermark(mark);
            return self.a40_flexible_shift(expression, expected, expected_is_sibling, outer_soft);
        }
        self.a40_binary_core(expression, expected, expected_is_sibling, outer_soft)
    }

    pub(in crate::check) fn a40_flexible_shift(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        expected_is_sibling: bool,
        outer_soft: Option<usize>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let ExprKind::Binary(operator, left_ast, right_ast) = &expression.kind else {
            unreachable!()
        };
        let op = *operator;
        let resolved_expected = expected.map(|ty| self.inference.resolve(ty));
        let mut parent_sibling_stripped = false;
        let adjusted_expected = if expected_is_sibling
            && let Some(ref exp) = resolved_expected
            && let Some(stripped_exp) = self.reference_operand(exp)
        {
            parent_sibling_stripped = true;
            Some(stripped_exp)
        } else {
            resolved_expected.clone()
        };
        let isolated_open = self.is_isolated_open_expected(adjusted_expected.as_ref());
        let child_hint = if !isolated_open {
            adjusted_expected.as_ref()
        } else {
            None
        };

        let (mut left, mut left_stripped, from_parent) =
            self.a40_check_operand(left_ast, child_hint, expected_is_sibling, None)?;
        parent_sibling_stripped |= from_parent;
        let mut left_eff = if left_stripped {
            self.reference_operand(&left.ty).unwrap()
        } else {
            self.inference.resolve(&left.ty)
        };
        if !left_stripped && let Some(sl) = self.reference_operand(&left_eff) {
            left_stripped = true;
            left_eff = sl;
        }

        let marked = self.operand_results(right_ast);
        let right_res = self.a40_check_operand(right_ast, None, false, None);
        self.operand.truncate(marked);
        let (mut right, mut right_stripped, _) = right_res?;
        let mut right_eff = if right_stripped {
            self.reference_operand(&right.ty).unwrap()
        } else {
            self.inference.resolve(&right.ty)
        };
        if !right_stripped && let Some(sr) = self.reference_operand(&right_eff) {
            right_stripped = true;
            right_eff = sr;
        }

        let result_ty = self.validate_flexible_shift_types(
            &left_eff,
            &right_eff,
            left.span,
            right.span,
            expression.span,
        )?;
        if left_stripped {
            left = Self::wrap_stripped_operand(left, self.inference.resolve(&left_eff), false);
        }
        if right_stripped {
            right = Self::wrap_stripped_operand(right, self.inference.resolve(&right_eff), false);
        }
        let finished = self.finish_binary_with_soft(
            op,
            left,
            right,
            result_ty,
            adjusted_expected.as_ref(),
            outer_soft,
            expression.span,
        )?;
        Ok((finished, parent_sibling_stripped))
    }

    pub(in crate::check) fn a40_binary_core(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        expected_is_sibling: bool,
        outer_soft: Option<usize>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let ExprKind::Binary(operator, left_ast, right_ast) = &expression.kind else {
            unreachable!()
        };
        let op = *operator;
        let oei_class = Self::is_oei_binary_op(op)
            .then(|| self.classes.class_id(polymorph::binary_class(op)).unwrap())
            .filter(|&cid| self.classes.has_oei(cid));
        let resolved_expected = expected.map(|ty| self.inference.resolve(ty));
        let mut parent_sibling_stripped = false;
        let adjusted_expected = if expected_is_sibling
            && let Some(ref exp) = resolved_expected
            && let Some(stripped_exp) = self.reference_operand(exp)
        {
            let keep_ref = matches!(
                op,
                BinaryOp::BitAnd
                    | BinaryOp::BitOr
                    | BinaryOp::BitXor
                    | BinaryOp::ShiftLeft
                    | BinaryOp::ShiftRight
                    | BinaryOp::ShiftRightUnsigned
            ) && self.classes.has_direct_candidate(
                self.classes.class_id("Bits").unwrap(),
                exp,
                &self.types,
            );
            if !keep_ref {
                parent_sibling_stripped = true;
                Some(stripped_exp)
            } else {
                Some(exp.clone())
            }
        } else {
            resolved_expected.clone()
        };

        let pass_down = !matches!(
            op,
            BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual
                | BinaryOp::And
                | BinaryOp::Or
        );
        let isolated_open = pass_down && self.is_isolated_open_expected(adjusted_expected.as_ref());
        let child_hint = if pass_down && !isolated_open {
            adjusted_expected.as_ref()
        } else {
            None
        };

        let both_untyped =
            Self::untyped_numeric_tree(left_ast) && Self::untyped_numeric_tree(right_ast);
        let left_has_float = both_untyped && Self::tree_has_float_literal(left_ast);
        let right_has_float = both_untyped && Self::tree_has_float_literal(right_ast);
        let (mut left, mut left_stripped, mut right, mut right_stripped) = if left_has_float {
            let (left, mut l_strip, from_parent) =
                self.a40_check_operand(left_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let l_eff = if l_strip {
                self.reference_operand(&left.ty).unwrap()
            } else {
                self.inference.resolve(&left.ty)
            };
            let marked = self.operand_results(right_ast);
            let res = self.a40_check_operand(right_ast, Some(&l_eff), true, oei_class);
            self.operand.truncate(marked);
            let (right, r_strip, strip_l) = res?;
            l_strip |= strip_l;
            (left, l_strip, right, r_strip)
        } else if right_has_float {
            let (right, mut r_strip, from_parent) =
                self.a40_check_operand(right_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let mut r_eff = if r_strip {
                self.reference_operand(&right.ty).unwrap()
            } else {
                self.inference.resolve(&right.ty)
            };
            if let Some(cid) = oei_class
                && !r_strip
                && let Some(sr) = self.reference_operand(&r_eff)
                && !self
                    .classes
                    .has_same_type_operator_head(cid, &r_eff, &self.types)
            {
                r_strip = true;
                r_eff = sr;
            }
            let (left, l_strip, strip_r) =
                self.a40_check_operand(left_ast, Some(&r_eff), true, oei_class)?;
            r_strip |= strip_r;
            (left, l_strip, right, r_strip)
        } else if Self::untyped_number(left_ast) && !Self::untyped_number(right_ast) {
            let (right, mut r_strip, from_parent) =
                self.a40_check_operand(right_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let mut r_eff = if r_strip {
                self.reference_operand(&right.ty).unwrap()
            } else {
                self.inference.resolve(&right.ty)
            };
            if let Some(cid) = oei_class {
                if !r_strip
                    && let Some(sr) = self.reference_operand(&r_eff)
                    && !self
                        .classes
                        .has_same_type_operator_head(cid, &r_eff, &self.types)
                {
                    r_strip = true;
                    r_eff = sr;
                }
                let (is_flt, int_info, lit_text) = Self::untyped_number_info(left_ast);
                if let Some(lh) = self.classes.operator_literal_hint(
                    cid,
                    Self::binary_op_symbol(op),
                    &r_eff,
                    true,
                    is_flt,
                    int_info,
                    &lit_text,
                    &mut self.inference,
                    &self.constraints,
                    &self.types,
                    self.names,
                    expression.span,
                )? {
                    let left = self.check_oei_literal(left_ast, &lh)?;
                    (left, false, right, r_strip)
                } else {
                    let (left, l_strip, strip_r) =
                        self.a40_check_operand(left_ast, Some(&r_eff), true, oei_class)?;
                    r_strip |= strip_r;
                    (left, l_strip, right, r_strip)
                }
            } else {
                let (left, l_strip, strip_r) =
                    self.a40_check_operand(left_ast, Some(&r_eff), true, oei_class)?;
                r_strip |= strip_r;
                (left, l_strip, right, r_strip)
            }
        } else if !Self::untyped_number(left_ast)
            && Self::untyped_number(right_ast)
            && let Some(cid) = oei_class
        {
            let (left, mut l_strip, from_parent) =
                self.a40_check_operand(left_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let mut l_eff = if l_strip {
                self.reference_operand(&left.ty).unwrap()
            } else {
                self.inference.resolve(&left.ty)
            };
            if !l_strip
                && let Some(sl) = self.reference_operand(&l_eff)
                && !self
                    .classes
                    .has_same_type_operator_head(cid, &l_eff, &self.types)
            {
                l_strip = true;
                l_eff = sl;
            }
            let (is_flt, int_info, lit_text) = Self::untyped_number_info(right_ast);
            if let Some(rh) = self.classes.operator_literal_hint(
                cid,
                Self::binary_op_symbol(op),
                &l_eff,
                false,
                is_flt,
                int_info,
                &lit_text,
                &mut self.inference,
                &self.constraints,
                &self.types,
                self.names,
                expression.span,
            )? {
                let right = self.check_oei_literal(right_ast, &rh)?;
                (left, l_strip, right, false)
            } else {
                let marked = self.operand_results(right_ast);
                let res = self.a40_check_operand(right_ast, Some(&l_eff), true, oei_class);
                self.operand.truncate(marked);
                let (right, r_strip, strip_l) = res?;
                l_strip |= strip_l;
                (left, l_strip, right, r_strip)
            }
        } else if Self::untyped_numeric_tree(left_ast) && !Self::untyped_numeric_tree(right_ast) {
            let (right, mut r_strip, from_parent) =
                self.a40_check_operand(right_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let mut r_eff = if r_strip {
                self.reference_operand(&right.ty).unwrap()
            } else {
                self.inference.resolve(&right.ty)
            };
            if let Some(cid) = oei_class
                && !r_strip
                && let Some(sr) = self.reference_operand(&r_eff)
                && !self
                    .classes
                    .has_same_type_operator_head(cid, &r_eff, &self.types)
            {
                r_strip = true;
                r_eff = sr;
            }
            let (left, l_strip, strip_r) =
                self.a40_check_operand(left_ast, Some(&r_eff), true, oei_class)?;
            r_strip |= strip_r;
            (left, l_strip, right, r_strip)
        } else {
            let (left, mut l_strip, from_parent) =
                self.a40_check_operand(left_ast, child_hint, expected_is_sibling, oei_class)?;
            parent_sibling_stripped |= from_parent;
            let l_eff = if l_strip {
                self.reference_operand(&left.ty).unwrap()
            } else {
                self.inference.resolve(&left.ty)
            };
            let marked = self.operand_results(right_ast);
            let res = self.a40_check_operand(right_ast, Some(&l_eff), true, oei_class);
            self.operand.truncate(marked);
            let (right, r_strip, strip_l) = res?;
            l_strip |= strip_l;
            (left, l_strip, right, r_strip)
        };

        let mut left_eff = if left_stripped {
            self.reference_operand(&left.ty).unwrap()
        } else {
            self.inference.resolve(&left.ty)
        };
        let mut right_eff = if right_stripped {
            self.reference_operand(&right.ty).unwrap()
        } else {
            self.inference.resolve(&right.ty)
        };

        if let Some(cid) = oei_class {
            let classes = self.classes;
            let types = self.types;
            let same_head = |l: &Type, trial: &polymorph::Inference| {
                let t = trial.resolve(l);
                classes.has_same_type_operator_head(cid, &t, &types)
            };
            let same_pair = if self.unifies_respecting_constraints(&right_eff, &left_eff)
                && self
                    .inference
                    .unifies(&right_eff, &left_eff, &types, |tr| same_head(&left_eff, tr))
            {
                true
            } else if !left_stripped
                && let Some(sl) = self.reference_operand(&left_eff)
                && self.unifies_respecting_constraints(&right_eff, &sl)
                && self
                    .inference
                    .unifies(&right_eff, &sl, &types, |tr| same_head(&sl, tr))
            {
                left_stripped = true;
                left_eff = sl;
                true
            } else if !right_stripped
                && let Some(sr) = self.reference_operand(&right_eff)
                && self.unifies_respecting_constraints(&sr, &left_eff)
                && self
                    .inference
                    .unifies(&sr, &left_eff, &types, |tr| same_head(&left_eff, tr))
            {
                right_stripped = true;
                right_eff = sr;
                true
            } else if !left_stripped
                && !right_stripped
                && let (Some(sl), Some(sr)) = (
                    self.reference_operand(&left_eff),
                    self.reference_operand(&right_eff),
                )
                && self.unifies_respecting_constraints(&sr, &sl)
                && self
                    .inference
                    .unifies(&sr, &sl, &types, |tr| same_head(&sl, tr))
            {
                left_stripped = true;
                right_stripped = true;
                left_eff = sl;
                right_eff = sr;
                true
            } else {
                false
            };

            if !same_pair {
                if !left_stripped
                    && let Some(sl) = self.reference_operand(&left_eff)
                    && !self
                        .classes
                        .has_same_type_operator_head(cid, &left_eff, &self.types)
                {
                    left_stripped = true;
                    left_eff = sl;
                }
                if !right_stripped
                    && let Some(sr) = self.reference_operand(&right_eff)
                    && !self
                        .classes
                        .has_same_type_operator_head(cid, &right_eff, &self.types)
                {
                    right_stripped = true;
                    right_eff = sr;
                }
                let left_known = !matches!(left_eff, Type::Infer(_))
                    || self.inference.is_numeric_literal(&left_eff);
                let right_known = !matches!(right_eff, Type::Infer(_))
                    || self.inference.is_numeric_literal(&right_eff);
                if (polymorph::Classes::can_dispatch_oei(&left_eff, self.names)
                    || polymorph::Classes::can_dispatch_oei(&right_eff, self.names))
                    && left_known
                    && right_known
                    && let Some(resolved) = self.classes.resolve_operator(
                        cid,
                        Self::binary_op_symbol(op),
                        &left_eff,
                        Some(&right_eff),
                        &mut self.inference,
                        &self.constraints,
                        &self.types,
                        self.names,
                        expression.span,
                    )?
                {
                    let (call_kind, out_ty) = self.build_oei_call(
                        resolved,
                        vec![(left, left_stripped), (right, right_stripped)],
                        expression.span,
                    )?;
                    let finished = self.finish_expression_with_soft(
                        call_kind,
                        out_ty,
                        adjusted_expected.as_ref(),
                        outer_soft,
                        expression.span,
                    )?;
                    return Ok((finished, parent_sibling_stripped));
                }
                if !self.unifies_respecting_constraints(&right_eff, &left_eff) {
                    if let Some(def) = self.inference.numeric_default(&left_eff) {
                        let _ = self.same(&left_eff, &def, left.span);
                        left_eff = def;
                    }
                    if let Some(def) = self.inference.numeric_default(&right_eff) {
                        let _ = self.same(&right_eff, &def, right.span);
                        right_eff = def;
                    }
                }
            }
        }

        // Stage 2: unify right and left.
        if self
            .inference
            .unifies(&right_eff, &left_eff, &self.types, |_| true)
        {
            self.same(&right_eff, &left_eff, right.span)?;
        } else if !left_stripped
            && let Some(sl) = self.reference_operand(&left_eff)
            && self
                .inference
                .unifies(&right_eff, &sl, &self.types, |_| true)
        {
            left_stripped = true;
            left_eff = sl;
            self.same(&right_eff, &left_eff, right.span)?;
        } else if !right_stripped
            && let Some(sr) = self.reference_operand(&right_eff)
            && self
                .inference
                .unifies(&sr, &left_eff, &self.types, |_| true)
        {
            right_stripped = true;
            right_eff = sr;
            self.same(&right_eff, &left_eff, right.span)?;
        } else if !left_stripped
            && !right_stripped
            && let (Some(sl), Some(sr)) = (
                self.reference_operand(&left_eff),
                self.reference_operand(&right_eff),
            )
            && self.inference.unifies(&sr, &sl, &self.types, |_| true)
        {
            left_stripped = true;
            right_stripped = true;
            left_eff = sl;
            right_eff = sr;
            self.same(&right_eff, &left_eff, right.span)?;
        } else {
            self.same(&right_eff, &left_eff, right.span)?;
        }

        left_eff = self.inference.resolve(&left_eff);
        right_eff = self.inference.resolve(&right_eff);

        // Stage 2 (And/Or) & Stage 3 (Class check).
        let result_ty = if matches!(op, BinaryOp::And | BinaryOp::Or) {
            if !self
                .inference
                .unifies(&left_eff, &Type::Bool, &self.types, |_| true)
                && !left_stripped
                && let Some(sl) = self.reference_operand(&left_eff)
                && self
                    .inference
                    .unifies(&sl, &Type::Bool, &self.types, |_| true)
            {
                left_stripped = true;
                left_eff = sl;
            }
            if !self
                .inference
                .unifies(&right_eff, &Type::Bool, &self.types, |_| true)
                && !right_stripped
                && let Some(sr) = self.reference_operand(&right_eff)
                && self
                    .inference
                    .unifies(&sr, &Type::Bool, &self.types, |_| true)
            {
                right_stripped = true;
                right_eff = sr;
            }
            self.same(&left_eff, &Type::Bool, expression.span)?;
            self.same(&right_eff, &Type::Bool, expression.span)?;
            Type::Bool
        } else {
            let class_name = polymorph::binary_class(op);
            let class_id = self.classes.class_id(class_name).unwrap();
            if self.reference_operand(&left_eff).is_some()
                && !self
                    .classes
                    .has_direct_candidate(class_id, &left_eff, &self.types)
                && !left_stripped
                && !right_stripped
                && let (Some(sl), Some(sr)) = (
                    self.reference_operand(&left_eff),
                    self.reference_operand(&right_eff),
                )
            {
                self.same(&sr, &sl, right.span)?;
                left_stripped = true;
                right_stripped = true;
                left_eff = self.inference.resolve(&sl);
                right_eff = self.inference.resolve(&sr);
            }
            self.require(class_name, left_eff.clone(), expression.span)?;
            match op {
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => Type::Bool,
                _ => left_eff.clone(),
            }
        };

        let is_logic = matches!(op, BinaryOp::And | BinaryOp::Or);
        if left_stripped {
            left = Self::wrap_stripped_operand(left, self.inference.resolve(&left_eff), is_logic);
        }
        if right_stripped {
            right =
                Self::wrap_stripped_operand(right, self.inference.resolve(&right_eff), is_logic);
        }

        let finished = self.finish_binary_with_soft(
            op,
            left,
            right,
            result_ty,
            adjusted_expected.as_ref(),
            outer_soft,
            expression.span,
        )?;
        Ok((finished, parent_sibling_stripped))
    }

    pub(in crate::check) fn a40_unary_inner(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        expected_is_sibling: bool,
        outer_soft: Option<usize>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let ExprKind::Unary(operator, operand_ast) = &expression.kind else {
            unreachable!()
        };
        let op = *operator;
        let neg_oei = (op == UnaryOp::Negate)
            .then(|| self.classes.class_id("Neg").unwrap())
            .filter(|&cid| self.classes.has_oei(cid));
        let resolved_expected = expected.map(|ty| self.inference.resolve(ty));
        let mut parent_sibling_stripped = false;
        let adjusted_expected = if expected_is_sibling
            && let Some(ref exp) = resolved_expected
            && let Some(stripped_exp) = self.reference_operand(exp)
        {
            let keep_ref = op == UnaryOp::BitNot
                && self.classes.has_direct_candidate(
                    self.classes.class_id("Bits").unwrap(),
                    exp,
                    &self.types,
                );
            if !keep_ref {
                parent_sibling_stripped = true;
                Some(stripped_exp)
            } else {
                Some(exp.clone())
            }
        } else {
            resolved_expected.clone()
        };

        let isolated_open = self.is_isolated_open_expected(adjusted_expected.as_ref());
        let child_hint = if !isolated_open {
            adjusted_expected.as_ref()
        } else {
            None
        };

        if op == UnaryOp::Negate {
            let rat_bits = match &operand_ast.kind {
                ExprKind::Float(_, Some(suffix)) => match crate::numeric::primitive(suffix) {
                    Some(Type::Rational(bits)) => Some(bits),
                    _ => None,
                },
                ExprKind::Integer(_, None)
                | ExprKind::WideInteger(_)
                | ExprKind::Float(_, None) => {
                    child_hint.and_then(|ty| match self.inference.resolve(ty) {
                        Type::Rational(bits) => Some(bits),
                        _ => None,
                    })
                }
                _ => None,
            };
            if let Some(bits) = rat_bits {
                let raw_text = match &operand_ast.kind {
                    ExprKind::Integer(val, _) => val.to_string(),
                    ExprKind::WideInteger(digits) => crate::numeric::wide_radix_to_decimal(digits)
                        .ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::IntegerLiteralOutOfRange,
                                format!("integer literal is outside the range of r{bits}"),
                                expression.span,
                            )
                        })?,
                    ExprKind::Float(raw, _) => raw.clone(),
                    _ => unreachable!(),
                };
                let pair =
                    crate::numeric::rational_literal(&raw_text, bits, true, expression.span)?;
                let finished = self.finish_expression_with_soft(
                    TypedExprKind::Rational(Box::new(pair)),
                    Type::Rational(bits),
                    adjusted_expected.as_ref(),
                    outer_soft,
                    expression.span,
                )?;
                return Ok((finished, parent_sibling_stripped));
            }
            if let ExprKind::Float(raw, Some(suffix)) = &operand_ast.kind
                && let Some(Type::FixedPoint(bits, scale)) = crate::numeric::primitive(suffix)
                && let Type::Length(s) = *scale
            {
                let scaled =
                    crate::numeric::fixed_point_literal(raw, bits, s, true, expression.span)?;
                let finished = self.finish_expression_with_soft(
                    TypedExprKind::Int(scaled),
                    Type::FixedPoint(bits, scale),
                    adjusted_expected.as_ref(),
                    outer_soft,
                    expression.span,
                )?;
                return Ok((finished, parent_sibling_stripped));
            }
            let fixed_target = child_hint.and_then(|ty| match self.inference.resolve(ty) {
                Type::FixedPoint(bits, scale_ty) => {
                    let fixed = Type::FixedPoint(bits, scale_ty);
                    fixed
                        .fixed_point_scale()
                        .map(|(_, scale)| (bits, scale, fixed))
                }
                _ => None,
            });
            match (&operand_ast.kind, fixed_target) {
                (ExprKind::WideInteger(digits), Some((bits, scale, fixed_ty))) => {
                    let decimal =
                        crate::numeric::wide_radix_to_decimal(digits).ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::IntegerLiteralOutOfRange,
                                format!(
                                    "integer literal is outside the range of {}",
                                    fixed_ty.display(&self.types)
                                ),
                                expression.span,
                            )
                        })?;
                    let scaled = crate::numeric::fixed_point_literal(
                        &decimal,
                        bits,
                        scale,
                        true,
                        expression.span,
                    )?;
                    let finished = self.finish_expression_with_soft(
                        TypedExprKind::Int(scaled),
                        fixed_ty,
                        adjusted_expected.as_ref(),
                        outer_soft,
                        expression.span,
                    )?;
                    return Ok((finished, parent_sibling_stripped));
                }
                (ExprKind::Integer(val, None), Some((bits, scale, fixed_ty))) => {
                    let scaled = crate::numeric::fixed_point_literal(
                        &val.to_string(),
                        bits,
                        scale,
                        true,
                        expression.span,
                    )?;
                    let finished = self.finish_expression_with_soft(
                        TypedExprKind::Int(scaled),
                        fixed_ty,
                        adjusted_expected.as_ref(),
                        outer_soft,
                        expression.span,
                    )?;
                    return Ok((finished, parent_sibling_stripped));
                }
                (ExprKind::Float(raw, None), Some((bits, scale, fixed_ty))) => {
                    let scaled = crate::numeric::fixed_point_literal(
                        raw,
                        bits,
                        scale,
                        true,
                        expression.span,
                    )?;
                    let finished = self.finish_expression_with_soft(
                        TypedExprKind::Int(scaled),
                        fixed_ty,
                        adjusted_expected.as_ref(),
                        outer_soft,
                        expression.span,
                    )?;
                    return Ok((finished, parent_sibling_stripped));
                }
                _ => {}
            }
        }

        let (mut operand, mut op_stripped, from_parent) =
            self.a40_check_operand(operand_ast, child_hint, expected_is_sibling, neg_oei)?;
        parent_sibling_stripped |= from_parent;
        let mut op_eff = if op_stripped {
            self.reference_operand(&operand.ty).unwrap()
        } else {
            self.inference.resolve(&operand.ty)
        };

        if op == UnaryOp::Not {
            if !self
                .inference
                .unifies(&op_eff, &Type::Bool, &self.types, |_| true)
                && !op_stripped
                && let Some(so) = self.reference_operand(&op_eff)
                && self
                    .inference
                    .unifies(&so, &Type::Bool, &self.types, |_| true)
            {
                op_stripped = true;
                op_eff = so;
            }
            self.same(&op_eff, &Type::Bool, expression.span)?;
        } else {
            let class_name = if op == UnaryOp::Negate { "Neg" } else { "Bits" };
            let class_id = self.classes.class_id(class_name).unwrap();
            if self.reference_operand(&op_eff).is_some()
                && !self
                    .classes
                    .has_direct_candidate(class_id, &op_eff, &self.types)
                && !op_stripped
                && let Some(so) = self.reference_operand(&op_eff)
            {
                op_stripped = true;
                op_eff = so;
            }
            if let Some(cid) = neg_oei
                && !self
                    .classes
                    .has_same_type_operator_head(cid, &op_eff, &self.types)
                && polymorph::Classes::is_named_non_builtin_type(&op_eff, self.names)
                && let Some(resolved) = self.classes.resolve_operator(
                    cid,
                    "-",
                    &op_eff,
                    None,
                    &mut self.inference,
                    &self.constraints,
                    &self.types,
                    self.names,
                    expression.span,
                )?
            {
                let (call_kind, out_ty) =
                    self.build_oei_call(resolved, vec![(operand, op_stripped)], expression.span)?;
                let finished = self.finish_expression_with_soft(
                    call_kind,
                    out_ty,
                    adjusted_expected.as_ref(),
                    outer_soft,
                    expression.span,
                )?;
                return Ok((finished, parent_sibling_stripped));
            }
            self.require(class_name, op_eff.clone(), expression.span)?;
        }

        op_eff = self.inference.resolve(&op_eff);
        if op_stripped {
            operand = Self::wrap_stripped_operand(operand, op_eff.clone(), op == UnaryOp::Not);
        }
        let kind = TypedExprKind::Unary(op, Box::new(operand));
        let (kind, ty) = if op == UnaryOp::Negate && self.checked_arithmetic {
            Self::checked_kind(kind, &op_eff, expression.span)
        } else {
            (kind, op_eff)
        };
        let finished = self.finish_expression_with_soft(
            kind,
            ty,
            adjusted_expected.as_ref(),
            outer_soft,
            expression.span,
        )?;
        Ok((finished, parent_sibling_stripped))
    }

    pub(in crate::check) fn interpolation(
        &mut self,
        interpolation: &Interpolation,
        span: Span,
        expected: Option<&Type>,
    ) -> Result<TypedExpr, Diagnostic> {
        let utf8 = matches!(interpolation.texts[0], StringLiteral::Utf8(_));
        let result = if utf8 { Type::Utf8String } else { Type::String };
        let mut holes = Vec::with_capacity(interpolation.holes.len());
        for hole in &interpolation.holes {
            holes.push(self.interpolation_hole(hole, utf8)?);
        }
        let kind = TypedExprKind::Interpolated(Box::new(TypedInterpolation {
            texts: interpolation.texts.clone(),
            holes,
        }));
        self.finish_expression(kind, result, expected, span)
    }

    #[inline(never)]
    pub(in crate::check) fn interpolation_hole(
        &mut self,
        hole: &InterpolationHole,
        utf8: bool,
    ) -> Result<TypedHole, Diagnostic> {
        let expression = &hole.value;
        let value = self.expression(expression, None)?;
        let operand = self.hole_operand(expression, value)?;
        let Type::Reference(inner, _) = &operand.ty else {
            // Error recovery left a hole of unknown type; nothing is shown.
            return Ok(TypedHole {
                operand,
                method: None,
                spec: hole.spec,
                custom: false,
            });
        };
        let inner = (**inner).clone();
        let own_text = if utf8 { Type::Utf8String } else { Type::String };
        let formatted = hole
            .spec
            .is_some_and(|spec| spec.plus || spec.precision.is_some() || spec.kind.is_some());
        // A spec on a record or union belongs to the type's `Format` instance.
        // Without an instance, a sign, precision, or type is an error and a
        // width and alignment pad the `Display` text.
        let resolved = self.inference.resolve(&inner);
        let custom = hole.spec.is_some()
            && matches!(resolved, Type::Record(..) | Type::Union(..))
            && (formatted || self.has_format_instance(&resolved));
        let direct = !formatted && resolved == own_text;
        let method = if custom {
            let (kind, ty) = self.format_method(expression.span)?;
            let shown = Type::function(
                vec![
                    Type::Reference(Box::new(inner.clone()), false),
                    Type::Reference(Box::new(Type::String), false),
                ],
                Type::String,
            );
            self.same(&ty, &shown, expression.span)?;
            Some(TypedExpr {
                kind,
                ty: self.inference.resolve(&ty),
                span: expression.span,
            })
        } else if direct || formatted {
            None
        } else {
            let (kind, ty) = self.display_method(expression.span)?;
            let shown = Type::function(
                vec![Type::Reference(Box::new(inner.clone()), false)],
                Type::String,
            );
            self.same(&ty, &shown, expression.span)?;
            Some(TypedExpr {
                kind,
                ty: self.inference.resolve(&ty),
                span: expression.span,
            })
        };
        if let Some(spec) = hole.spec.filter(|_| !custom) {
            self.format_specs.push((inner, spec));
        }
        Ok(TypedHole {
            operand,
            method,
            spec: hole.spec,
            custom,
        })
    }

    /// The borrow a hole shows: a place is borrowed as an argument of a
    /// `ref` parameter is, a reference is used as it is, and any other value
    /// is a temporary that the hole drops after copying its text.
    pub(in crate::check) fn hole_operand(
        &mut self,
        expression: &Expr,
        value: TypedExpr,
    ) -> Result<TypedExpr, Diagnostic> {
        // A bare name is a place unless it builds a value: a union case such as
        // `Light`, or a call of a function without parameters. Projections use
        // their typed value: `s.length`, `s[0]`, and `(f x).name` are not places.
        let place = match &expression.kind {
            ExprKind::Name(_) => !matches!(
                value.kind,
                TypedExprKind::Construct { .. } | TypedExprKind::Call(..)
            ),
            ExprKind::Field(..)
            | ExprKind::Index(..)
            | ExprKind::PostfixAt(..)
            | ExprKind::Dereference(..) => self.hole_place(&value),
            _ => false,
        };
        if place {
            let expected = Type::Reference(Box::new(self.inference.fresh()), false);
            return self.coerce_argument(value, &expected);
        }
        let span = value.span;
        Ok(match self.inference.resolve(&value.ty) {
            Type::Reference(inner, false) => TypedExpr {
                ty: Type::Reference(inner, false),
                ..value
            },
            Type::Reference(_, true) => {
                let operand = Self::reborrow_operand(value);
                TypedExpr {
                    ty: Type::Reference(Box::new(operand.ty.clone()), false),
                    kind: TypedExprKind::Borrow(Box::new(operand), false),
                    span,
                }
            }
            ty => TypedExpr {
                kind: TypedExprKind::BorrowOperand(Box::new(value)),
                ty: Type::Reference(Box::new(ty), false),
                span,
            },
        })
    }

    /// Keep parts of plain constants borrowed: folding turns them into static places.
    #[inline(never)]
    pub(in crate::check) fn hole_place(&self, value: &TypedExpr) -> bool {
        if let TypedExprKind::Field(base, _) = &value.kind
            && let Type::Record(id, _) = &base.ty
            && self.types.records[*id].packed.is_some()
        {
            return false;
        }
        value.is_place() || self.constant_part(value)
    }

    #[inline(never)]
    pub(in crate::check) fn constant_part(&self, value: &TypedExpr) -> bool {
        match &value.kind {
            TypedExprKind::Field(base, _) => self.plain_constant(base) || self.constant_part(base),
            TypedExprKind::Index(base, _) => {
                matches!(
                    base.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) && (self.plain_constant(base) || self.constant_part(base))
            }
            _ => false,
        }
    }

    /// Checks the format specs of this body's holes against the final types.
    pub(in crate::check) fn check_format_specs(&mut self) -> Result<(), Diagnostic> {
        for (ty, spec) in std::mem::take(&mut self.format_specs) {
            let ty = self.inference.resolve(&ty);
            if ty.contains_error() {
                continue;
            }
            let spelled = spec_text(&spec);
            let needs_number = spec.plus || spec.precision.is_some() || spec.kind.is_some();
            if needs_number && matches!(ty, Type::Infer(_) | Type::Variable(_)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::FormatSpecTypeUnknown,
                    format!(
                        "format spec '{spelled}' needs a concrete numeric type, found {}; annotate the value's type",
                        ty.display(&self.types)
                    ),
                    spec.span,
                ));
            }
            let reason = if spec.plus && !ty.is_numeric() {
                Some("'+' needs a number")
            } else if spec.precision.is_some()
                && !ty.is_float()
                && !ty.is_fixed_point()
                && !ty.is_rational()
            {
                Some("precision needs a floating-point or decimal number")
            } else if matches!(
                spec.kind,
                Some(
                    FormatKind::LowerHex
                        | FormatKind::UpperHex
                        | FormatKind::Octal
                        | FormatKind::Binary
                )
            ) && !ty.is_integer()
            {
                Some("'x', 'X', 'o' and 'b' need an integer")
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(Diagnostic::of(
                    DiagnosticKind::FormatSpecTypeMismatch,
                    format!(
                        "format spec '{spelled}' does not apply to {}; {reason}",
                        ty.display(&self.types)
                    ),
                    spec.span,
                ));
            }
        }
        Ok(())
    }

    /// Record literals are checked outside `value_expression` so their
    /// locals do not enlarge the frame retained by every nested expression.
    pub(in crate::check) fn record_literal(
        &mut self,
        name: &Ident,
        fields: &[RecordField],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let id = self.names.record(self.module, &name.text, name.span)?;
        self.record_storage(id, name.span)?;
        self.note_name(name, NameTarget::Record(id));
        let types = self.types;
        let record = &types.records[id];
        // Type arguments come from the expected type when it names this
        // record; otherwise the field values determine them.
        let args = match expected.map(|ty| self.inference.resolve(ty)) {
            Some(Type::Record(expected_id, args)) if expected_id == id => args,
            Some(Type::Error) => record.parameters.iter().map(|_| Type::Error).collect(),
            _ => record
                .parameters
                .iter()
                .map(|_| self.inference.fresh())
                .collect(),
        };
        let field_types = types.record_fields(id, &args);
        let mut seen = BTreeSet::new();
        let mut values = Vec::new();
        for field in fields {
            if !seen.insert(&field.name.text) {
                return Err(duplicate(&field.name));
            }
            let index = record
                .fields
                .iter()
                .position(|(name, _)| name == &field.name.text)
                .ok_or_else(|| {
                    let unknown = Diagnostic::of(
                        DiagnosticKind::RecordHasNoField,
                        format!(
                            "record '{}'{} has no field '{}'",
                            crate::package::without_instance(&record.name),
                            crate::package::package_note(&record.name),
                            field.name.text
                        ),
                        field.name.span,
                    )
                    .with_help(field_names_help(&record.name, &record.fields));
                    find::with_suggestions(
                        unknown,
                        &field.name.text,
                        field.name.span,
                        &self.field_pool(id),
                    )
                })?;
            self.note_name(&field.name, NameTarget::Field(id, index, field.shorthand));
            if field.shorthand {
                self.shorthand_value_fields
                    .push((field.name.span.source, field.name.span.start));
            }
            values.push((
                index,
                self.expression(&field.value, Some(&field_types[index]))?,
            ));
        }
        let missing: Vec<_> = record
            .fields
            .iter()
            .filter(|(name, _)| !seen.contains(name))
            .map(|(name, _)| name.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(Diagnostic::of(
                DiagnosticKind::MissingRecordFields,
                format!("missing fields: {}", missing.join(", ")),
                span,
            ));
        }
        let ty = self.inference.resolve(&Type::Record(id, args));
        validate_size(&ty, &self.types, span)?;
        Ok((TypedExprKind::Record(values), ty))
    }

    /// An index, a slice bound or an array length (`new [T](length, f)`) in any integer type, as
    /// the `i64` that addresses the collection. An `i64` stays as it is, and an unsuffixed literal
    /// or an undecided type becomes one. A narrower type widens; `i64u` keeps its bits, so a value
    /// above `i64.max` reads as negative; a 128-bit type or a type parameter saturates to `i64`
    /// (`SaturatingIndex`). A value that `i64` cannot hold therefore becomes one that no collection
    /// reaches, and it traps where an `i64` index would. Up to 64 bits the conversion is `as i64`,
    /// so `xs[i]` and `xs[i as i64]` compile to the same code.
    pub(in crate::check) fn index_operand(
        &mut self,
        index: &Expr,
    ) -> Result<TypedExpr, Diagnostic> {
        let index = self.expression(index, None)?;
        let span = index.span;
        let cast = |value: TypedExpr, ty: Type| TypedExpr {
            kind: TypedExprKind::Cast(Box::new(value)),
            ty,
            span,
        };
        match self.inference.resolve(&index.ty) {
            ty if ty.contains_error() => Ok(TypedExpr::error(span)),
            Type::I64 => Ok(index),
            Type::Integer(bits, _) if bits <= 64 => Ok(cast(index, Type::I64)),
            ty @ Type::Infer(_) => {
                self.same(&ty, &Type::I64, span)?;
                Ok(index)
            }
            ty @ (Type::Integer(..) | Type::Variable(_)) => {
                self.require("Integer", ty, span)?;
                Ok(TypedExpr {
                    kind: TypedExprKind::SaturatingIndex(Box::new(index)),
                    ty: Type::I64,
                    span,
                })
            }
            ty => Err(Diagnostic::of(
                DiagnosticKind::IndexNotInteger,
                format!(
                    "an index must have an integer type (i8 to i128 or i8u to i128u), found {}",
                    ty.display(&self.types)
                ),
                span,
            )),
        }
    }

    /// Converts a derived range bound (an inclusive end `b + 1`, an open start `a + 1`, or a
    /// from-end offset `k` in `^k`) to `i64`, saturating `i64u` values above `i64::MAX` via
    /// `SaturatingIndex` so `2^64 - 1` cannot wrap to `-1` and become `0` after `+ 1` (NC17).
    pub(in crate::check) fn bound_operand(
        &mut self,
        bound: &Expr,
    ) -> Result<TypedExpr, Diagnostic> {
        let bound = self.expression(bound, None)?;
        let span = bound.span;
        let cast = |value: TypedExpr, ty: Type| TypedExpr {
            kind: TypedExprKind::Cast(Box::new(value)),
            ty,
            span,
        };
        match self.inference.resolve(&bound.ty) {
            ty if ty.contains_error() => Ok(TypedExpr::error(span)),
            Type::I64 => Ok(bound),
            Type::Integer(bits, signed) if bits < 64 || (bits == 64 && signed) => {
                Ok(cast(bound, Type::I64))
            }
            ty @ Type::Infer(_) => {
                self.same(&ty, &Type::I64, span)?;
                Ok(bound)
            }
            ty @ (Type::Integer(..) | Type::Variable(_)) => {
                self.require("Integer", ty, span)?;
                Ok(TypedExpr {
                    kind: TypedExprKind::SaturatingIndex(Box::new(bound)),
                    ty: Type::I64,
                    span,
                })
            }
            ty => Err(Diagnostic::of(
                DiagnosticKind::IndexNotInteger,
                format!(
                    "an index must have an integer type (i8 to i128 or i8u to i128u), found {}",
                    ty.display(&self.types)
                ),
                span,
            )),
        }
    }

    pub(in crate::check) fn module_edition(&self) -> crate::syntax::Edition {
        self.names
            .module_editions
            .get(self.module)
            .copied()
            .unwrap_or(crate::syntax::Edition::E2026)
    }

    pub(in crate::check) fn negative_literal(expr: &Expr) -> Option<(u128, String, Span)> {
        if let ExprKind::Unary(UnaryOp::Negate, inner) = &expr.kind
            && let ExprKind::Integer(value, suffix) = &inner.kind
            && *value != 0
        {
            let text = match suffix {
                Some(suffix) => format!("-{value}{suffix}"),
                None => format!("-{value}"),
            };
            Some((*value, text, expr.span))
        } else {
            None
        }
    }

    pub(in crate::check) fn range_bound_help(&self) -> &'static str {
        if self.module_edition().range_family() {
            "count from the end with '^': '^0' is the last element, so 'ref xs[..^1]' drops it (NumPy 'a[:-1]')"
        } else {
            "edition 2028 counts from the end with '^'; here compute the position from 'xs.length'"
        }
    }

    pub(in crate::check) fn negative_slice_bound_warning(&mut self, bound: &Expr) {
        if let Some((_, text, span)) = Self::negative_literal(bound) {
            let help = self.range_bound_help();
            self.range_warnings.push(
                Diagnostic::of(
                    DiagnosticKind::NegativeLiteralRangeBound,
                    format!(
                        "'{text}' is a negative position; slice bounds never count from the end"
                    ),
                    span,
                )
                .with_help(help),
            );
        }
    }

    pub(in crate::check) fn negative_from_end_warning(&mut self, offset: &Expr) {
        if let Some((_, text, span)) = Self::negative_literal(offset) {
            let help = self.range_bound_help();
            self.range_warnings.push(
                Diagnostic::of(
                    DiagnosticKind::NegativeLiteralRangeBound,
                    format!("'^{text}' counts past the end; '^0' is the last element"),
                    span,
                )
                .with_help(help),
            );
        }
    }

    pub(crate) fn negative_bound_warnings(&mut self, range: &crate::syntax::RangeKey) {
        for bound in [range.start.as_deref(), range.end.as_deref()]
            .into_iter()
            .flatten()
        {
            if let ExprKind::FromEnd(offset) = &bound.kind {
                self.negative_from_end_warning(offset);
            } else {
                self.negative_slice_bound_warning(bound);
            }
        }
    }

    pub(crate) fn negative_index_warning(&mut self, index: &Expr) {
        if let Some((k, text, span)) = Self::negative_literal(index) {
            let k_minus_1 = k - 1;
            let help = if self.module_edition().range_family() {
                format!("'^0' is the last element: write 'xs[^{k_minus_1}]' for NumPy 'a[-{k}]'")
            } else {
                format!("write 'xs[xs.length - {k}]'; edition 2028 writes 'xs[^{k_minus_1}]'")
            };
            self.range_warnings.push(
                Diagnostic::of(
                    DiagnosticKind::NegativeLiteralIndex,
                    format!("'{text}' is a negative position; an index never counts from the end"),
                    span,
                )
                .with_help(help),
            );
        }
    }

    pub(in crate::check) fn negative_window_index_warning(&mut self, index: &Expr) {
        if let Some((k, text, span)) = Self::negative_literal(index) {
            let k_minus_1 = k - 1;
            let help = if self.module_edition().range_family() {
                format!(
                    "'^0' is the last element: write '^{k_minus_1}' (for example 'ref t[^{k_minus_1}, ..]')"
                )
            } else {
                format!(
                    "write 'Slice.Sel.Item (Slice.Pos.Back {k_minus_1})'; edition 2028 writes '^{k_minus_1}'"
                )
            };
            self.range_warnings.push(
                Diagnostic::of(
                    DiagnosticKind::NegativeLiteralIndex,
                    format!("'{text}' is a negative position; an index never counts from the end"),
                    span,
                )
                .with_help(help),
            );
        }
    }

    pub(in crate::check) fn wrapping_add_one(bound: TypedExpr, span: Span) -> TypedExpr {
        TypedExpr {
            kind: TypedExprKind::Binary(
                BinaryOp::Add,
                Box::new(bound),
                Box::new(TypedExpr {
                    kind: TypedExprKind::Int(1),
                    ty: Type::I64,
                    span,
                }),
            ),
            ty: Type::I64,
            span,
        }
    }

    pub(in crate::check) fn slice_expr(
        &mut self,
        source_expr: &Expr,
        range: &crate::syntax::RangeKey,
        mutable: bool,
        span: Span,
        cover: IndexBorrowCover,
        expected: Option<&Type>,
    ) -> Result<(TypedExpr, bool), Diagnostic> {
        let (expr, chain_kind) =
            self.slice_expr_inner(source_expr, range, mutable, span, cover, expected)?;
        Ok((expr, chain_kind != ChainBaseKind::None))
    }

    pub(in crate::check) fn slice_expr_inner(
        &mut self,
        source_expr: &Expr,
        range: &crate::syntax::RangeKey,
        mutable: bool,
        span: Span,
        cover: IndexBorrowCover,
        expected: Option<&Type>,
    ) -> Result<(TypedExpr, ChainBaseKind), Diagnostic> {
        let (mut raw_source, chain_kind) = self.eval_index_base(source_expr, cover)?;
        raw_source.ty = self.inference.resolve(&raw_source.ty);
        let source = if mutable {
            Self::autoderef(raw_source)
        } else {
            self.autoderef_read(raw_source, span)
        };
        if source.ty == Type::Error {
            return Ok((TypedExpr::error(span), ChainBaseKind::SharedView));
        }
        let element = match &source.ty {
            Type::Array(element) => element.clone(),
            // A16 / A41: a slice of a fixed-length array borrows its storage in place.
            Type::FixedArray(element, _) => {
                if !mutable {
                    self.fixed_slice_source(&source)?;
                }
                element.clone()
            }
            Type::List(_) | Type::Vec(_) | Type::String | Type::Utf8String => {
                return Err(Diagnostic::of(
                    DiagnosticKind::SliceNonArray,
                    "a slice requires an array; lists and strings do not support array slicing",
                    span,
                ));
            }
            _ => {
                let self_ty = self.inference.resolve(&source.ty);
                let has_index = self.classes.has_index_instances(
                    &self_ty,
                    false,
                    &mut self.inference,
                    &self.types,
                );
                if has_index && self.module_edition().range_family() {
                    let comp = crate::syntax::IndexComponent::Range(Box::new(range.clone()));
                    let (Some(pos_uid), Some(bound_uid), Some(sel_uid)) = (
                        self.std_slice_union("Pos"),
                        self.std_slice_union("Bound"),
                        self.std_slice_union("Sel"),
                    ) else {
                        self.validate_window_components_without_slice_module(
                            std::slice::from_ref(&comp),
                        )?;
                        return Err(Diagnostic::of(
                            DiagnosticKind::NoInstance,
                            format!(
                                "no instance for Index<{}, [Slice.Sel]>; define an instance or use a supported key type",
                                self_ty.display_with(self.names)
                            ),
                            span,
                        ));
                    };
                    let sel = self.component_to_sel(&comp, pos_uid, bound_uid, sel_uid, span)?;
                    let outer_brackets = format!("[{}]", Self::render_range_key(range));
                    return self.finish_window_sels(
                        span,
                        source_expr,
                        &outer_brackets,
                        source,
                        vec![sel],
                        cover,
                        chain_kind,
                        expected,
                    );
                }
                let mut diag = Diagnostic::of(
                    DiagnosticKind::SliceNonArray,
                    "a slice requires an array; lists and strings do not support array slicing",
                    span,
                );
                if has_index {
                    diag = diag.with_help(
                        "in edition 2028, 'ref t[a..b]' takes a window of a type with an Index instance for [Slice.Sel]",
                    );
                }
                return Err(diag);
            }
        };
        if let Some(step) = &range.step {
            return Err(Diagnostic::of(
                DiagnosticKind::ArraySliceWithStep,
                "array slices are contiguous; a range with a step cannot slice an array",
                step.span,
            )
            .with_help("copy the selected elements with a loop over 'first .. step .. last'"));
        }
        if mutable {
            Self::require_mutable_reference(&source)?;
            Self::named_slice_source(&source, span)?;
        }
        self.negative_bound_warnings(range);
        let start = match range.start.as_deref() {
            None => None,
            Some(Expr {
                kind: ExprKind::FromEnd(offset),
                span: bound_span,
                ..
            }) => {
                let offset = self.bound_operand(offset)?;
                Some(Box::new(TypedExpr {
                    kind: TypedExprKind::FromEnd {
                        offset: Box::new(offset),
                        after: range.ends.start_open,
                    },
                    ty: Type::I64,
                    span: *bound_span,
                }))
            }
            Some(value) if range.ends.start_open => {
                let bound = self.bound_operand(value)?;
                let bound_span = bound.span;
                Some(Box::new(Self::wrapping_add_one(bound, bound_span)))
            }
            Some(value) => Some(Box::new(self.index_operand(value)?)),
        };
        // A22 / NC17: an inclusive end `b` becomes `b + 1` (a wrapping addition on a saturated
        // `bound_operand`) so the slice's unsigned bounds checks reject `b = MAX` and negative
        // ends identically to any other out-of-bounds end.
        let end = match range.end.as_deref() {
            None => None,
            Some(Expr {
                kind: ExprKind::FromEnd(offset),
                span: bound_span,
                ..
            }) => {
                let offset = self.bound_operand(offset)?;
                Some(Box::new(TypedExpr {
                    kind: TypedExprKind::FromEnd {
                        offset: Box::new(offset),
                        after: range.ends.end_closed,
                    },
                    ty: Type::I64,
                    span: *bound_span,
                }))
            }
            Some(value) if range.ends.end_closed => {
                let bound = self.bound_operand(value)?;
                let bound_span = bound.span;
                Some(Box::new(Self::wrapping_add_one(bound, bound_span)))
            }
            Some(value) => Some(Box::new(self.index_operand(value)?)),
        };
        let ty = if mutable {
            Type::Reference(Box::new(Type::ArrayView(element)), true)
        } else {
            Type::Reference(Box::new(Type::Array(element)), false)
        };
        let kind = TypedExprKind::Slice {
            value: Box::new(source),
            start,
            end,
        };
        let finished = self.finish_expression(kind, ty, expected, span)?;
        Ok((finished, ChainBaseKind::None))
    }

    /// An exclusive slice borrows a named array: a local, a field path, or a dereference.
    pub(in crate::check) fn named_slice_source(
        source: &TypedExpr,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if source.is_place() {
            Ok(())
        } else {
            Err(Diagnostic::of(
                DiagnosticKind::ExclusiveSliceSource,
                "an exclusive slice must borrow a named array; bind the value with 'let mut' first",
                span,
            ))
        }
    }

    /// A slice of a fixed-length array borrows a named value, so the borrow cannot outlive the
    /// slot of a temporary (A16 D7). A constant of plain data is named static data (D11 Phase 2).
    pub(in crate::check) fn fixed_slice_source(
        &self,
        source: &TypedExpr,
    ) -> Result<(), Diagnostic> {
        if source.is_place() || self.plain_constant(source) {
            Ok(())
        } else {
            Err(Diagnostic::of(
                DiagnosticKind::FixedSliceSource,
                "slicing a fixed-length array requires a named value; bind it with 'let' first",
                source.span,
            ))
        }
    }

    /// A literal where a fixed-length array is expected (A16): exactly its length of elements, in
    /// order, as a tuple-like aggregate.
    #[inline(never)]
    pub(in crate::check) fn fixed_array_literal(
        &mut self,
        values: &[Expr],
        element: Type,
        length: Type,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let found = values.len() as u64;
        let length = match length {
            // An open length, as of a generic `[T; N]` parameter, is the literal's.
            Type::Infer(_) => {
                self.same(&Type::Length(found), &length, span)?;
                Type::Length(found)
            }
            length => length,
        };
        let ty = Type::FixedArray(Box::new(element.clone()), Box::new(length.clone()));
        if length != Type::Length(found) && !length.contains_error() {
            return Err(Diagnostic::of(
                DiagnosticKind::FixedArrayLiteralLength,
                format!(
                    "expected {} elements for '{}', found {found}",
                    length.display(&self.types),
                    self.inference.resolve(&ty).display(&self.types)
                ),
                span,
            ));
        }
        let mut checked = Vec::with_capacity(values.len());
        for value in values {
            let value = self.expression(value, Some(&element))?;
            self.same(&value.ty, &element, value.span)?;
            checked.push(value);
        }
        validate_size(&self.inference.resolve(&ty), &self.types, span)?;
        Ok((TypedExprKind::Tuple(checked), ty))
    }

    /// The exclusive slice of the whole array `source`, a place of type `[T]` or `[T; N]` (C08, A41).
    pub(in crate::check) fn whole_view(source: TypedExpr) -> (TypedExprKind, Type) {
        let element = match &source.ty {
            Type::Array(element) | Type::FixedArray(element, _) => element.clone(),
            _ => unreachable!("a whole view slices an array place"),
        };
        (
            TypedExprKind::Slice {
                value: Box::new(source),
                start: None,
                end: None,
            },
            Type::Reference(Box::new(Type::ArrayView(element)), true),
        )
    }

    /// `ref mut value` after the operand is checked: a reborrow of an exclusive slice stays an
    /// exclusive slice, and the whole array becomes one where an exclusive slice is expected.
    #[inline(never)]
    pub(in crate::check) fn exclusive_borrow(
        value: TypedExpr,
        expected: Option<&Type>,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let through_view =
            matches!(&value.kind, TypedExprKind::Dereference(inner) if inner.ty.is_view());
        if through_view {
            if let Some(Type::Reference(inner, true)) = expected
                && !matches!(**inner, Type::ArrayView(_) | Type::Infer(_) | Type::Error)
            {
                return Err(Self::whole_array_error(value.span));
            }
            return Ok(Self::whole_view(value));
        }
        if expected.is_some_and(Type::is_view)
            && matches!(value.ty, Type::Array(_) | Type::FixedArray(..))
        {
            Self::named_slice_source(&value, value.span)?;
            return Ok(Self::whole_view(value));
        }
        let ty = Type::Reference(Box::new(value.ty.clone()), true);
        Ok((TypedExprKind::Borrow(Box::new(value), true), ty))
    }

    pub(in crate::check) fn whole_array_error(span: Span) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::ExclusiveSliceWholeArrayParameter,
            "an exclusive slice cannot be passed as 'ref mut [T]' because that parameter may replace the whole array; declare the parameter as 'ref mut [T..]'",
            span,
        )
    }

    /// The call argument conversions of exclusive slices (C08 type rule 6, A41); `Err` hands the
    /// value back when no conversion applies.
    #[inline(never)]
    pub(in crate::check) fn coerce_slice_argument(
        &mut self,
        value: TypedExpr,
        expected: &Type,
    ) -> Result<Result<TypedExpr, TypedExpr>, Diagnostic> {
        if let Type::Reference(target, false) = expected
            && let Type::Array(element) = &**target
        {
            return self.fixed_array_view(value, element, expected);
        }
        let Type::Reference(target, true) = expected else {
            return Ok(Err(value));
        };
        let actual = self.inference.resolve(&value.ty);
        let mut value = value;
        value.ty = actual.clone();
        let span = value.span;
        let converted = if matches!(**target, Type::ArrayView(_)) {
            match &actual {
                ty if ty.is_view() => Self::whole_view(Self::reborrow_operand(value)),
                Type::Reference(inner, true)
                    if matches!(**inner, Type::Array(_) | Type::FixedArray(..)) =>
                {
                    Self::whole_view(Self::reborrow_operand(value))
                }
                Type::Reference(inner, false)
                    if matches!(**inner, Type::Array(_) | Type::FixedArray(..)) =>
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MutateThroughSharedReference,
                        "cannot mutate or exclusively reborrow through a shared reference",
                        span,
                    ));
                }
                Type::Array(_) | Type::FixedArray(..) => {
                    Self::require_mutable_reference(&value)?;
                    Self::named_slice_source(&value, span)?;
                    Self::whole_view(value)
                }
                _ => return Ok(Err(value)),
            }
        } else if actual.is_view() && !matches!(**target, Type::Error) {
            return Err(Self::whole_array_error(span));
        } else {
            return Ok(Err(value));
        };
        let (kind, ty) = converted;
        self.finish_expression(kind, ty, Some(expected), span)
            .map(Ok)
    }

    /// A16 D7: a fixed-length array place, or `ref [T; N]`, passes to `ref [T]` as the shared
    /// slice of all its elements; `Err` hands any other value back.
    pub(in crate::check) fn fixed_array_view(
        &mut self,
        value: TypedExpr,
        element: &Type,
        expected: &Type,
    ) -> Result<Result<TypedExpr, TypedExpr>, Diagnostic> {
        let actual = self.inference.resolve(&value.ty);
        let fixed = match &actual {
            Type::FixedArray(..) => true,
            Type::Reference(inner, _) => matches!(**inner, Type::FixedArray(..)),
            _ => false,
        };
        if !fixed {
            return Ok(Err(value));
        }
        let mut value = value;
        value.ty = actual;
        let source = Self::autoderef(value);
        self.fixed_slice_source(&source)?;
        let Type::FixedArray(actual_element, _) = &source.ty else {
            unreachable!("autoderef reaches the fixed-length array")
        };
        let span = source.span;
        self.same(&actual_element.clone(), element, span)?;
        let kind = TypedExprKind::Slice {
            value: Box::new(source),
            start: None,
            end: None,
        };
        let ty = Type::Reference(Box::new(Type::Array(Box::new(element.clone()))), false);
        self.finish_expression(kind, ty, Some(expected), span)
            .map(Ok)
    }

    pub(in crate::check) fn record_update(
        &mut self,
        base: &Expr,
        fields: &[RecordField],
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let mut base = self.expression(base, None)?;
        base.ty = self.inference.resolve(&base.ty);
        let base = Self::autoderef(base);
        if base.ty == Type::Error {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let Type::Record(id, args) = &base.ty else {
            return Err(Diagnostic::of(
                DiagnosticKind::RecordUpdateNonRecord,
                "record update requires a record value",
                span,
            ));
        };
        self.record_storage(*id, span)?;
        let id = *id;
        let types = self.types;
        let record = &types.records[id];
        let field_types = types.record_fields(id, args);
        let ty = base.ty.clone();
        let mut values = Vec::new();
        let mut seen = BTreeSet::new();
        for field in fields {
            if !seen.insert(&field.name.text) {
                return Err(duplicate(&field.name));
            }
            let index = record
                .fields
                .iter()
                .position(|(name, _)| name == &field.name.text)
                .ok_or_else(|| {
                    let unknown = Diagnostic::of(
                        DiagnosticKind::RecordHasNoField,
                        format!(
                            "record '{}'{} has no field '{}'",
                            crate::package::without_instance(&record.name),
                            crate::package::package_note(&record.name),
                            field.name.text
                        ),
                        field.name.span,
                    )
                    .with_help(field_names_help(&record.name, &record.fields));
                    find::with_suggestions(
                        unknown,
                        &field.name.text,
                        field.name.span,
                        &self.field_pool(id),
                    )
                })?;
            self.note_name(&field.name, NameTarget::Field(id, index, field.shorthand));
            if field.shorthand {
                self.shorthand_value_fields
                    .push((field.name.span.source, field.name.span.start));
            }
            values.push((
                index,
                self.expression(&field.value, Some(&field_types[index]))?,
            ));
        }
        Ok((
            TypedExprKind::RecordUpdate {
                base: Box::new(base),
                fields: values,
            },
            ty,
        ))
    }

    pub(in crate::check) fn field_access(
        &mut self,
        value: &Expr,
        field: &Ident,
        mut_spine: bool,
        outer_span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        self.in_mut_place_spine = mut_spine;
        let mut value = self.expression(value, None)?;
        value.ty = self.inference.resolve(&value.ty);
        let value = if mut_spine {
            Self::autoderef(value)
        } else {
            self.autoderef_read(value, outer_span)
        };
        self.project_typed_field(value, field)
    }

    pub(in crate::check) fn project_typed_field(
        &mut self,
        value: TypedExpr,
        field: &Ident,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        match &value.ty {
            Type::Error => Ok((TypedExprKind::Error, Type::Error)),
            Type::Record(id, args) => {
                self.record_storage(*id, field.span)?;
                let index = self.types.records[*id]
                    .fields
                    .iter()
                    .position(|(name, _)| name == &field.text)
                    .ok_or_else(|| {
                        let unknown = Diagnostic::of(
                            DiagnosticKind::UnknownField,
                            format!("unknown field '{}'", field.text),
                            field.span,
                        )
                        .with_help(field_names_help(
                            &self.types.records[*id].name,
                            &self.types.records[*id].fields,
                        ));
                        let pool = self.field_pool(*id);
                        find::with_suggestions(unknown, &field.text, field.span, &pool)
                    })?;
                let ty = self.types.record_field(*id, args, index);
                let id = *id;
                self.note_name(field, NameTarget::Field(id, index, false));
                Ok((TypedExprKind::Field(Box::new(value), index), ty))
            }
            Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                if field.text == "length" =>
            {
                Ok((TypedExprKind::Length(Box::new(value)), Type::I64))
            }
            Type::String | Type::Utf8String if field.text == "length" => {
                Ok((TypedExprKind::StringLength(Box::new(value)), Type::I64))
            }
            _ => Err(Diagnostic::of(
                DiagnosticKind::FieldAccessNonRecord,
                "field access requires a record, or '.length' on an array, list, string, or utf8string",
                field.span,
            )),
        }
    }

    fn std_maybe_union(&self) -> usize {
        self.types
            .unions
            .iter()
            .position(|u| u.origin == ModuleOrigin::Std && u.name == "Maybe.Maybe")
            .expect("std Maybe union is always loaded")
    }

    fn is_known_copy(&self, ty: &Type) -> bool {
        let ty = self.inference.resolve(ty);
        if self.inference.is_numeric_literal(&ty) {
            return true;
        }
        if matches!(&ty, Type::Record(_, args) | Type::Union(_, args) if !args.iter().any(Type::contains_var_or_infer))
        {
            return ty.is_copy(&self.types);
        }
        if self.types.recursive(&ty) || ty.is_noncopy_record(&self.types) {
            return false;
        }
        match &ty {
            Type::Variable(_) => {
                let Some(copy_class) = self.classes.class_id("Copy") else {
                    return false;
                };
                let Some(fn_id) = self.function else {
                    return false;
                };
                self.signatures[fn_id].constraints.iter().any(|c| {
                    (c.class == copy_class && c.ty == ty)
                        || self.classes.superclasses(c).is_ok_and(|sups| {
                            sups.iter().any(|s| s.class == copy_class && s.ty == ty)
                        })
                })
            }
            Type::Record(id, args) => self
                .types
                .record_fields_all(*id, args, |field_ty| self.is_known_copy(field_ty)),
            Type::Union(id, args) => self
                .types
                .union_payloads_all(*id, args, |payload_ty| self.is_known_copy(payload_ty)),
            Type::Array(elem) | Type::List(elem) | Type::FixedArray(elem, _) => {
                self.is_known_copy(elem)
            }
            Type::Tuple(elements) => elements.iter().all(|elem| self.is_known_copy(elem)),
            _ => ty.is_copy(&self.types),
        }
    }

    fn build_maybe_match(
        &mut self,
        maybe_uid: usize,
        maybe_expr: TypedExpr,
        inner_ty: Type,
        span: Span,
        build_some: impl FnOnce(&mut Self, TypedExpr, bool) -> Result<(TypedExpr, Type), Diagnostic>,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        self.build_maybe_match_of(maybe_uid, maybe_expr, inner_ty, span, false, build_some)
    }

    /// `build_maybe_match`, where `by_value` takes a subject that is a place by value (a copy,
    /// or a move of a non-Copy `Maybe`) instead of lending it.
    fn build_maybe_match_of(
        &mut self,
        maybe_uid: usize,
        maybe_expr: TypedExpr,
        inner_ty: Type,
        span: Span,
        by_value: bool,
        build_some: impl FnOnce(&mut Self, TypedExpr, bool) -> Result<(TypedExpr, Type), Diagnostic>,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let subject_is_place = !by_value && maybe_expr.is_place();
        let inner_is_copy = inner_ty.is_copy(&self.types);
        let subject_ty = self.inference.resolve(&maybe_expr.ty);
        let tag_ty = Type::Integer(32, true);

        if subject_is_place || inner_is_copy {
            let (bind_local, bind_init, matched_union) = if subject_is_place {
                let m_span = maybe_expr.span;
                let ref_m_ty = Type::Reference(Box::new(subject_ty.clone()), false);
                let r_local = self.index_generated_local("$opt.ref.", ref_m_ty.clone(), span);
                let r_id = r_local.id;
                let borrow_expr = TypedExpr {
                    kind: TypedExprKind::Borrow(Box::new(maybe_expr), false),
                    ty: ref_m_ty.clone(),
                    span: m_span,
                };
                let deref_union = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                        kind: TypedExprKind::Local(r_id),
                        ty: ref_m_ty,
                        span,
                    })),
                    ty: subject_ty,
                    span,
                };
                (r_local, borrow_expr, deref_union)
            } else {
                let v_local = self.index_generated_local("$opt.val.", subject_ty.clone(), span);
                let v_id = v_local.id;
                let read_union = TypedExpr {
                    kind: TypedExprKind::Local(v_id),
                    ty: subject_ty,
                    span,
                };
                (v_local, maybe_expr, read_union)
            };
            let is_none = TypedExpr {
                kind: TypedExprKind::Binary(
                    BinaryOp::Equal,
                    Box::new(TypedExpr {
                        kind: TypedExprKind::UnionTag(Box::new(matched_union.clone())),
                        ty: tag_ty.clone(),
                        span,
                    }),
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Int(0),
                        ty: tag_ty,
                        span,
                    }),
                ),
                ty: Type::Bool,
                span,
            };
            let payload_place = TypedExpr {
                kind: TypedExprKind::UnionPayload {
                    value: Box::new(matched_union),
                    case_id: 1,
                },
                ty: inner_ty,
                span,
            };
            let (some_body, out_maybe_ty) = build_some(self, payload_place, subject_is_place)?;
            let out_maybe_ty = self.inference.resolve(&out_maybe_ty);
            let none_body = Self::construct_union_unit(maybe_uid, 0, out_maybe_ty.clone(), span);
            let branch = TypedExpr {
                kind: TypedExprKind::If {
                    condition: Box::new(is_none),
                    then_branch: Box::new(none_body),
                    else_branch: Box::new(some_body),
                },
                ty: out_maybe_ty.clone(),
                span,
            };
            return Ok((
                TypedExprKind::Block {
                    bindings: vec![(bind_local, bind_init)],
                    result: Box::new(branch),
                },
                out_maybe_ty,
            ));
        }

        let subject = self.index_generated_local("$opt.", subject_ty.clone(), span);
        let matched_union = TypedExpr {
            kind: TypedExprKind::Local(subject.id),
            ty: subject_ty,
            span,
        };
        let is_none = TypedExpr {
            kind: TypedExprKind::Binary(
                BinaryOp::Equal,
                Box::new(TypedExpr {
                    kind: TypedExprKind::UnionTag(Box::new(matched_union.clone())),
                    ty: tag_ty.clone(),
                    span,
                }),
                Box::new(TypedExpr {
                    kind: TypedExprKind::Int(0),
                    ty: tag_ty,
                    span,
                }),
            ),
            ty: Type::Bool,
            span,
        };
        let raw_payload = TypedExpr {
            kind: TypedExprKind::UnionPayload {
                value: Box::new(matched_union),
                case_id: 1,
            },
            ty: inner_ty.clone(),
            span,
        };
        let item_local = self.index_generated_local("$opt.item.", inner_ty.clone(), span);
        let item_id = item_local.id;
        let payload_place = TypedExpr {
            kind: TypedExprKind::Local(item_id),
            ty: inner_ty,
            span,
        };
        let (some_body, out_maybe_ty) = build_some(self, payload_place, false)?;
        let out_maybe_ty = self.inference.resolve(&out_maybe_ty);
        let none_body = Self::construct_union_unit(maybe_uid, 0, out_maybe_ty.clone(), span);
        Ok((
            TypedExprKind::Match(Box::new(TypedMatch {
                local: subject,
                value: Box::new(maybe_expr),
                arms: vec![
                    TypedMatchArm {
                        alternatives: vec![PatternAlternative {
                            steps: vec![PatternStep::Test(is_none)],
                            bindings: Vec::new(),
                        }],
                        guard: None,
                        body: none_body,
                        borrowed: BTreeSet::new(),
                    },
                    TypedMatchArm {
                        alternatives: vec![PatternAlternative {
                            steps: Vec::new(),
                            bindings: vec![(item_local, raw_payload)],
                        }],
                        guard: None,
                        body: some_body,
                        borrowed: BTreeSet::new(),
                    },
                ],
            })),
            out_maybe_ty,
        ))
    }

    pub(in crate::check) fn optional_field_expression(
        &mut self,
        base_expr: &Expr,
        field: &Ident,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let raw_base = self.expression(base_expr, None)?;
        if raw_base.ty.contains_error() {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let base = self.autoderef_read(raw_base, span);
        let maybe_uid = self.std_maybe_union();
        let inner_var = self.inference.fresh();
        let expected_maybe = Type::Union(maybe_uid, Box::new([inner_var.clone()]));
        if self
            .same(&base.ty, &expected_maybe, base_expr.span)
            .is_err()
        {
            let found = self.inference.resolve(&base.ty).display_with(self.names);
            return Err(Diagnostic::of(
                DiagnosticKind::TypeMismatch,
                format!("expected Maybe<'a> before '?.', found {found}"),
                base_expr.span,
            ));
        }
        let inner_ty = self.inference.resolve(&inner_var);
        self.build_maybe_match(
            maybe_uid,
            base,
            inner_ty.clone(),
            span,
            |checker, payload_place, borrowed_subject| {
                let through_borrow = borrowed_subject
                    || matches!(
                        inner_ty,
                        Type::Reference(..) | Type::Shared(_, SharedKind::Rc | SharedKind::Arc)
                    );
                let deref_val = checker.autoderef_read(payload_place, field.span);
                let (proj_kind, proj_ty) = checker.project_typed_field(deref_val, field)?;
                let proj_ty = checker.inference.resolve(&proj_ty);
                let proj = TypedExpr {
                    kind: proj_kind,
                    ty: proj_ty.clone(),
                    span: field.span,
                };
                let proj_is_copy = checker.is_known_copy(&proj_ty);
                if let Type::Union(uid, ref m_args) = proj_ty
                    && uid == maybe_uid
                    && m_args.len() == 1
                {
                    if !through_borrow || proj_is_copy {
                        return Ok((proj, proj_ty));
                    }
                    let u_ty = checker.inference.resolve(&m_args[0]);
                    let ref_u_ty = Type::Reference(Box::new(u_ty.clone()), false);
                    let out_ty = Type::Union(maybe_uid, Box::new([ref_u_ty.clone()]));
                    let (match_kind, _) = checker.build_maybe_match(
                        maybe_uid,
                        proj,
                        u_ty,
                        span,
                        |_c, u_place, _| {
                            let u_ref = TypedExpr {
                                kind: TypedExprKind::Borrow(Box::new(u_place), false),
                                ty: ref_u_ty.clone(),
                                span: field.span,
                            };
                            Ok((
                                Self::construct_union_payload(
                                    maybe_uid,
                                    1,
                                    out_ty.clone(),
                                    u_ref,
                                    span,
                                ),
                                out_ty.clone(),
                            ))
                        },
                    )?;
                    return Ok((
                        TypedExpr {
                            kind: match_kind,
                            ty: out_ty.clone(),
                            span,
                        },
                        out_ty,
                    ));
                }
                if !through_borrow || proj_is_copy {
                    let out_ty = Type::Union(maybe_uid, Box::new([proj_ty]));
                    Ok((
                        Self::construct_union_payload(maybe_uid, 1, out_ty.clone(), proj, span),
                        out_ty,
                    ))
                } else {
                    let ref_f_ty = Type::Reference(Box::new(proj_ty), false);
                    let out_ty = Type::Union(maybe_uid, Box::new([ref_f_ty.clone()]));
                    let borrowed = TypedExpr {
                        kind: TypedExprKind::Borrow(Box::new(proj), false),
                        ty: ref_f_ty,
                        span: field.span,
                    };
                    Ok((
                        Self::construct_union_payload(maybe_uid, 1, out_ty.clone(), borrowed, span),
                        out_ty,
                    ))
                }
            },
        )
    }

    fn coerce_typed_index_operand(&mut self, index: TypedExpr) -> Result<TypedExpr, Diagnostic> {
        let span = index.span;
        match self.inference.resolve(&index.ty) {
            ty if ty.contains_error() => Ok(TypedExpr::error(span)),
            Type::I64 => Ok(index),
            Type::Integer(bits, _) if bits <= 64 => Ok(TypedExpr {
                kind: TypedExprKind::Cast(Box::new(index)),
                ty: Type::I64,
                span,
            }),
            ty @ Type::Infer(_) => {
                self.same(&ty, &Type::I64, span)?;
                Ok(index)
            }
            ty @ (Type::Integer(..) | Type::Variable(_)) => {
                self.require("Integer", ty, span)?;
                Ok(TypedExpr {
                    kind: TypedExprKind::SaturatingIndex(Box::new(index)),
                    ty: Type::I64,
                    span,
                })
            }
            ty => Err(Diagnostic::of(
                DiagnosticKind::IndexNotInteger,
                format!(
                    "an index must have an integer type (i8 to i128 or i8u to i128u), found {}",
                    ty.display(&self.types)
                ),
                span,
            )),
        }
    }

    fn optional_index_concrete_pair(
        &mut self,
        maybe_uid: usize,
        base_ref: TypedExpr,
        base_ty: Type,
        key: TypedExpr,
        span: Span,
        form: &str,
    ) -> Result<(TypedExpr, Type), Diagnostic> {
        let base_ty = self.inference.resolve(&base_ty);
        if let Some(elem_ty) = self.is_std_arena(&base_ty) {
            let handle_ty = self
                .std_arena_handle_type(elem_ty.clone())
                .expect("Arena loaded implies Arena.Handle loaded");
            self.same(&key.ty, &handle_ty, key.span)?;
            let elem_ty = self.inference.resolve(&elem_ty);
            let fn_id = self.names.functions["Arena.get"].id;
            let (callee_kind, callee_ty) = self.function(fn_id, span)?;
            if let TypedExprKind::GenericFunction(_, ref targs) = callee_kind
                && let Some(first) = targs.first()
            {
                self.same(first, &elem_ty, span)?;
            }
            let callee_ty = self.inference.resolve(&callee_ty);
            let out_ty = Type::Union(
                maybe_uid,
                Box::new([Type::Reference(Box::new(elem_ty), false)]),
            );
            let call = TypedExpr {
                kind: TypedExprKind::Call(
                    Box::new(TypedExpr {
                        kind: callee_kind,
                        ty: callee_ty,
                        span,
                    }),
                    vec![key, base_ref],
                ),
                ty: out_ty.clone(),
                span,
            };
            return Ok((call, out_ty));
        }

        match &base_ty {
            Type::Array(elem) | Type::FixedArray(elem, _) | Type::Vec(elem) => {
                let elem_ty = self.inference.resolve(elem);
                let idx_expr = self.coerce_typed_index_operand(key)?;
                let idx_local = self.index_generated_local("$opt.idx.", Type::I64, idx_expr.span);
                let idx_id = idx_local.id;
                let deref_base = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(base_ref)),
                    ty: base_ty.clone(),
                    span,
                };
                let len_expr = TypedExpr {
                    kind: TypedExprKind::Length(Box::new(deref_base.clone())),
                    ty: Type::I64,
                    span,
                };
                let idx_read = TypedExpr {
                    kind: TypedExprKind::Local(idx_id),
                    ty: Type::I64,
                    span,
                };
                let non_neg = TypedExpr {
                    kind: TypedExprKind::Binary(
                        BinaryOp::LessEqual,
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Int(0),
                            ty: Type::I64,
                            span,
                        }),
                        Box::new(idx_read.clone()),
                    ),
                    ty: Type::Bool,
                    span,
                };
                let below_len = TypedExpr {
                    kind: TypedExprKind::Binary(
                        BinaryOp::Less,
                        Box::new(idx_read.clone()),
                        Box::new(len_expr),
                    ),
                    ty: Type::Bool,
                    span,
                };
                let in_bounds = TypedExpr {
                    kind: TypedExprKind::Binary(
                        BinaryOp::And,
                        Box::new(non_neg),
                        Box::new(below_len),
                    ),
                    ty: Type::Bool,
                    span,
                };
                let indexed = TypedExpr {
                    kind: TypedExprKind::Index(Box::new(deref_base), Box::new(idx_read)),
                    ty: elem_ty.clone(),
                    span,
                };
                let elem_is_copy = self.is_known_copy(&elem_ty);
                let (some_payload, out_elem) = if elem_is_copy {
                    (indexed, elem_ty)
                } else {
                    let r_ty = Type::Reference(Box::new(elem_ty), false);
                    (
                        TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(indexed), false),
                            ty: r_ty.clone(),
                            span,
                        },
                        r_ty,
                    )
                };
                let out_ty = Type::Union(maybe_uid, Box::new([out_elem]));
                let branch = TypedExpr {
                    kind: TypedExprKind::If {
                        condition: Box::new(in_bounds),
                        then_branch: Box::new(Self::construct_union_payload(
                            maybe_uid,
                            1,
                            out_ty.clone(),
                            some_payload,
                            span,
                        )),
                        else_branch: Box::new(Self::construct_union_unit(
                            maybe_uid,
                            0,
                            out_ty.clone(),
                            span,
                        )),
                    },
                    ty: out_ty.clone(),
                    span,
                };
                let block = TypedExpr {
                    kind: TypedExprKind::Block {
                        bindings: vec![(idx_local, idx_expr)],
                        result: Box::new(branch),
                    },
                    ty: out_ty.clone(),
                    span,
                };
                return Ok((block, out_ty));
            }
            Type::List(elem) => {
                let elem_ty = self.inference.resolve(elem);
                let idx_expr = self.coerce_typed_index_operand(key)?;
                self.require("Copy", elem_ty.clone(), span)?;
                let fn_id = self.names.functions["List.try_item"].id;
                let (callee_kind, callee_ty) = self.function(fn_id, span)?;
                if let TypedExprKind::GenericFunction(_, ref targs) = callee_kind
                    && let Some(first) = targs.first()
                {
                    self.same(first, &elem_ty, span)?;
                }
                let callee_ty = self.inference.resolve(&callee_ty);
                let out_ty = Type::Union(maybe_uid, Box::new([elem_ty]));
                let call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: callee_kind,
                            ty: callee_ty,
                            span,
                        }),
                        vec![idx_expr, base_ref],
                    ),
                    ty: out_ty.clone(),
                    span,
                };
                return Ok((call, out_ty));
            }
            Type::Record(rec_id, args)
                if self.types.records[*rec_id].origin == ModuleOrigin::Std
                    && matches!(
                        self.types.records[*rec_id].name.as_str(),
                        "Map.Map" | "HashMap.HashMap"
                    )
                    && args.len() == 2 =>
            {
                let is_hash = self.types.records[*rec_id].name == "HashMap.HashMap";
                let k_ty = self.inference.resolve(&args[0]);
                let v_ty = self.inference.resolve(&args[1]);
                self.same(&key.ty, &k_ty, key.span)?;
                let k_ty = self.inference.resolve(&k_ty);
                if is_hash {
                    self.require("Hash", k_ty.clone(), key.span)?;
                    self.require("Eq", k_ty.clone(), key.span)?;
                } else {
                    self.require("Ord", k_ty.clone(), key.span)?;
                }
                let helper = if is_hash {
                    "HashMap.__try_at"
                } else {
                    "Map.__try_at"
                };
                let fn_id = self.names.functions[helper].id;
                let (callee_kind, callee_ty) = self.function(fn_id, span)?;
                if let TypedExprKind::GenericFunction(_, ref targs) = callee_kind
                    && targs.len() == 2
                {
                    self.same(&targs[0], &k_ty, span)?;
                    self.same(&targs[1], &v_ty, span)?;
                }
                let callee_ty = self.inference.resolve(&callee_ty);
                let key_span = key.span;
                let key_arg = TypedExpr {
                    kind: TypedExprKind::BorrowOperand(Box::new(key)),
                    ty: Type::Reference(Box::new(k_ty), false),
                    span: key_span,
                };
                let out_ty = Type::Union(
                    maybe_uid,
                    Box::new([Type::Reference(Box::new(v_ty), false)]),
                );
                let call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: callee_kind,
                            ty: callee_ty,
                            span,
                        }),
                        vec![key_arg, base_ref],
                    ),
                    ty: out_ty.clone(),
                    span,
                };
                return Ok((call, out_ty));
            }
            _ => {}
        }

        Err(Diagnostic::of(
            DiagnosticKind::IndexNonIndexable,
            format!(
                "optional indexing '{form}...]' requires an Arena, an array, a fixed-length array, a Vec, a list, a Map, or a HashMap, found {}",
                base_ty.display_with(self.names)
            ),
            span,
        ))
    }

    /// `value |?> body` (A57, A58): `Maybe.None` when `value` is, otherwise `body` with `$` bound
    /// to the payload, in line and without a closure. The parser wrote `body` (`pipe_stage`).
    pub(in crate::check) fn optional_pipe_expression(
        &mut self,
        value_expr: &Expr,
        body_expr: &Expr,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let raw = self.expression(value_expr, None)?;
        if raw.ty.contains_error() {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let maybe_uid = self.std_maybe_union();
        // A value, or an unaliased variable that holds the `Maybe` itself, is taken by value; a
        // non-Copy read-only view local (`borrowed`, e.g. `for m in maybes`), a `Maybe` read
        // through a reference / `Rc` / `Arc`, and a field or element of something else are lent
        // like `?.`. A view local whose payload is `Copy` is taken by value (GA09), keeping the
        // pre-A58 value-at-entry IR.
        let raw_is_ref_or_shared = matches!(
            self.inference.resolve(&raw.ty),
            Type::Reference(..) | Type::Shared(..)
        );
        let raw_is_view_local = matches!(
            raw.kind,
            TypedExprKind::Local(id) if self.borrowed.contains(&id)
        );
        let raw_is_value_or_local = !raw_is_ref_or_shared
            && (!raw.is_place() || matches!(raw.kind, TypedExprKind::Local(_)));
        let mut subject = self.autoderef_read(raw, span);
        let inner_var = self.inference.fresh();
        let expected_maybe = Type::Union(maybe_uid, Box::new([inner_var.clone()]));
        // A number literal has no type of its own yet, and would fail later with another message.
        let subject_ty = self.inference.resolve(&subject.ty);
        if self.inference.is_numeric_literal(&subject_ty)
            || self
                .same(&subject.ty, &expected_maybe, value_expr.span)
                .is_err()
        {
            let found = self.inference.resolve(&subject.ty).display_with(self.names);
            return Err(Diagnostic::of(
                DiagnosticKind::TypeMismatch,
                format!("expected Maybe<'a> before '|?>', found {found}"),
                value_expr.span,
            ));
        }
        let inner_ty = self.inference.resolve(&inner_var);
        let owned = raw_is_value_or_local && (!raw_is_view_local || self.is_known_copy(&inner_ty));
        if !raw_is_ref_or_shared
            && self.is_owned_immutable_maybe_place(&subject)
            && !self.is_known_copy(&inner_ty)
        {
            subject.ty = self.inference.resolve(&subject.ty);
            let tag_ty = Type::Integer(32, true);
            let is_none = TypedExpr {
                kind: TypedExprKind::Binary(
                    BinaryOp::Equal,
                    Box::new(TypedExpr {
                        kind: TypedExprKind::UnionTag(Box::new(subject.clone())),
                        ty: tag_ty.clone(),
                        span,
                    }),
                    Box::new(TypedExpr {
                        kind: TypedExprKind::Int(0),
                        ty: tag_ty,
                        span,
                    }),
                ),
                ty: Type::Bool,
                span,
            };
            let payload_place = TypedExpr {
                kind: TypedExprKind::UnionPayload {
                    value: Box::new(subject),
                    case_id: 1,
                },
                ty: inner_ty,
                span: value_expr.span,
            };
            self.pipe_topics.push(Some(payload_place));
            let body = self.expression(body_expr, None);
            self.pipe_topics.pop();
            let (some_body, out_maybe_ty) =
                self.finish_optional_pipe_some_body(maybe_uid, body?, span)?;
            let out_maybe_ty = self.inference.resolve(&out_maybe_ty);
            let none_body = Self::construct_union_unit(maybe_uid, 0, out_maybe_ty.clone(), span);
            return Ok((
                TypedExprKind::If {
                    condition: Box::new(is_none),
                    then_branch: Box::new(none_body),
                    else_branch: Box::new(some_body),
                },
                out_maybe_ty,
            ));
        }
        let topic = Ident {
            text: crate::parser::PIPE_TOPIC.into(),
            span: value_expr.span,
            provenance: Provenance::Generated,
        };
        self.build_maybe_match_of(
            maybe_uid,
            subject,
            inner_ty.clone(),
            span,
            owned,
            |checker, payload, lent| {
                let lent = lent && !checker.is_known_copy(&inner_ty);
                let (topic_ty, topic_value) = if lent {
                    let ref_ty = Type::Reference(Box::new(inner_ty.clone()), false);
                    let payload_span = payload.span;
                    (
                        ref_ty.clone(),
                        TypedExpr {
                            kind: TypedExprKind::Borrow(Box::new(payload), false),
                            ty: ref_ty,
                            span: payload_span,
                        },
                    )
                } else {
                    (inner_ty.clone(), payload)
                };
                checker.scopes.push(BTreeMap::new());
                let local = checker.bind(&topic, topic_ty, false);
                checker.pipe_topics.push(None);
                let body = checker.expression(body_expr, None);
                checker.pipe_topics.pop();
                checker.scopes.pop();
                let (result, out_ty) =
                    checker.finish_optional_pipe_some_body(maybe_uid, body?, span)?;
                Ok((
                    TypedExpr {
                        kind: TypedExprKind::Block {
                            bindings: vec![(local, topic_value)],
                            result: Box::new(result),
                        },
                        ty: out_ty.clone(),
                        span,
                    },
                    out_ty,
                ))
            },
        )
    }

    fn finish_optional_pipe_some_body(
        &mut self,
        maybe_uid: usize,
        mut body: TypedExpr,
        span: Span,
    ) -> Result<(TypedExpr, Type), Diagnostic> {
        let is_maybe = |ty: &Type| matches!(ty, Type::Union(uid, args) if *uid == maybe_uid && args.len() == 1);
        let mut body_ty = self.inference.resolve(&body.ty);
        // A shared reference to a `Maybe` is read as that `Maybe`, so that a lent
        // stage flattens what an owned stage flattens.
        if let Type::Reference(target, false) = &body_ty {
            let target = self.inference.resolve(target);
            if is_maybe(&target) {
                let body_span = body.span;
                body = TypedExpr {
                    kind: TypedExprKind::Dereference(Box::new(body)),
                    ty: target.clone(),
                    span: body_span,
                };
                body_ty = target;
            }
        }
        // A non-Copy place that is reached through a reference, an `Rc` or an `Arc`
        // cannot be moved out, so the result lends it. The topic itself, and a field
        // of an owned topic, are moved.
        let lends_place = body.is_place()
            && !self.is_known_copy(&body_ty)
            && Self::place_reads_through_reference(&body);
        if let Type::Union(_, m_args) = &body_ty
            && is_maybe(&body_ty)
            && lends_place
        {
            // A non-Copy `Maybe<U>` place under a lent payload is flattened to
            // `Maybe<ref U>`, like `?.field`.
            let u_ty = self.inference.resolve(&m_args[0]);
            let ref_u_ty = Type::Reference(Box::new(u_ty.clone()), false);
            let out_ty = Type::Union(maybe_uid, Box::new([ref_u_ty.clone()]));
            let body_span = body.span;
            let (kind, _) =
                self.build_maybe_match(maybe_uid, body, u_ty, span, |_, u_place, _| {
                    let borrowed = TypedExpr {
                        kind: TypedExprKind::Borrow(Box::new(u_place), false),
                        ty: ref_u_ty.clone(),
                        span: body_span,
                    };
                    Ok((
                        Self::construct_union_payload(maybe_uid, 1, out_ty.clone(), borrowed, span),
                        out_ty.clone(),
                    ))
                })?;
            Ok((
                TypedExpr {
                    kind,
                    ty: out_ty.clone(),
                    span,
                },
                out_ty,
            ))
        } else if body_ty.contains_error() || is_maybe(&body_ty) {
            Ok((body, body_ty))
        } else if lends_place {
            let ref_ty = Type::Reference(Box::new(body_ty), false);
            let out_ty = Type::Union(maybe_uid, Box::new([ref_ty.clone()]));
            let body_span = body.span;
            let borrowed = TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(body), false),
                ty: ref_ty,
                span: body_span,
            };
            Ok((
                Self::construct_union_payload(maybe_uid, 1, out_ty.clone(), borrowed, span),
                out_ty,
            ))
        } else {
            let out_ty = Type::Union(maybe_uid, Box::new([body_ty]));
            Ok((
                Self::construct_union_payload(maybe_uid, 1, out_ty.clone(), body, span),
                out_ty,
            ))
        }
    }

    /// Whether a place is reached through a dereference (of a reference, an `Rc` or an `Arc`).
    fn place_reads_through_reference(place: &TypedExpr) -> bool {
        match &place.kind {
            TypedExprKind::Dereference(_) => true,
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::UnionPayload { value: inner, .. } => {
                Self::place_reads_through_reference(inner)
            }
            _ => false,
        }
    }

    /// The key type of a std `Map` or `HashMap`, which `?[` and `?@[` use as the key's hint.
    fn optional_map_key_type(&mut self, base_ty: &Type) -> Option<Type> {
        match base_ty {
            Type::Record(rec_id, args)
                if self.types.records[*rec_id].origin == ModuleOrigin::Std
                    && matches!(
                        self.types.records[*rec_id].name.as_str(),
                        "Map.Map" | "HashMap.HashMap"
                    )
                    && args.len() == 2 =>
            {
                Some(self.inference.resolve(&args[0]))
            }
            _ => None,
        }
    }

    fn optional_index_starts_at_temp(&self, mut expr: &TypedExpr) -> bool {
        let mut through_deref = false;
        loop {
            match &expr.kind {
                TypedExprKind::Field(inner, _)
                | TypedExprKind::BorrowOperand(inner)
                | TypedExprKind::ReferenceOperand(inner) => expr = inner,
                TypedExprKind::Dereference(inner) => {
                    through_deref = true;
                    expr = inner;
                }
                TypedExprKind::Call(callee, args)
                    if through_deref
                        && args.len() == 1
                        && matches!(
                            callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                                builtin: Builtin::RcGet | Builtin::ArcGet,
                                ..
                            }))
                        ) =>
                {
                    expr = &args[0];
                }
                TypedExprKind::Borrow(inner, false) => {
                    through_deref = false;
                    expr = inner;
                }
                _ => {
                    return !through_deref
                        && !expr.is_place()
                        && constants::constant_id(expr)
                            .is_none_or(|id| !self.names.constants.contains(&id));
                }
            }
        }
    }

    fn wrap_optional_index_base(
        &mut self,
        base_ref_local: Local,
        base_borrow: TypedExpr,
        body: TypedExpr,
        out_ty: &Type,
        span: Span,
        from_temp: bool,
    ) -> TypedExpr {
        let kind = if from_temp {
            let match_ty = base_borrow.ty.clone();
            let match_span = base_borrow.span;
            let subject = self.index_generated_local("$opt.match.", match_ty.clone(), match_span);
            let subject_use = TypedExpr {
                kind: TypedExprKind::Local(subject.id),
                ty: match_ty,
                span: match_span,
            };
            TypedExprKind::Match(Box::new(TypedMatch {
                local: subject,
                value: Box::new(base_borrow),
                arms: vec![TypedMatchArm {
                    alternatives: vec![PatternAlternative {
                        steps: Vec::new(),
                        bindings: vec![(base_ref_local, subject_use)],
                    }],
                    guard: None,
                    body,
                    borrowed: BTreeSet::new(),
                }],
            }))
        } else {
            TypedExprKind::Block {
                bindings: vec![(base_ref_local, base_borrow)],
                result: Box::new(body),
            }
        };
        TypedExpr {
            kind,
            ty: out_ty.clone(),
            span,
        }
    }

    /// The shared borrow of the base of `?[` and `?@[`: its local, its initializer, a use, and
    /// whether the base starts at a temporary (which needs a `match` scope instead of a `let`).
    fn optional_index_base_borrow(
        &mut self,
        base: TypedExpr,
        base_ty: &Type,
        span: Span,
    ) -> (Local, TypedExpr, TypedExpr, bool) {
        let from_temp = self.optional_index_starts_at_temp(&base);
        let borrow_span = if !base.is_place() {
            if constants::constant_id(&base).is_none_or(|id| !self.names.constants.contains(&id)) {
                self.explicit_rvalue_borrows
                    .push((span.source, span.start, span.end));
            }
            span
        } else {
            base.span
        };
        let ref_base_ty = Type::Reference(Box::new(base_ty.clone()), false);
        let base_ref_local =
            self.index_generated_local("$opt.base.", ref_base_ty.clone(), base.span);
        let base_ref_use = TypedExpr {
            kind: TypedExprKind::Local(base_ref_local.id),
            ty: ref_base_ty.clone(),
            span: borrow_span,
        };
        let base_borrow = TypedExpr {
            kind: TypedExprKind::Borrow(Box::new(base), false),
            ty: ref_base_ty,
            span: borrow_span,
        };
        (base_ref_local, base_borrow, base_ref_use, from_temp)
    }

    /// `base?[key]` for a base and a key that are already unwrapped.
    fn optional_index_typed_pair(
        &mut self,
        maybe_uid: usize,
        base: TypedExpr,
        key: TypedExpr,
        span: Span,
    ) -> Result<(TypedExpr, Type), Diagnostic> {
        let base_ty = self.inference.resolve(&base.ty);
        let (base_ref_local, base_borrow, base_ref_use, from_temp) =
            self.optional_index_base_borrow(base, &base_ty, span);
        let (body, out_ty) =
            self.optional_index_concrete_pair(maybe_uid, base_ref_use, base_ty, key, span, "?@[")?;
        Ok((
            self.wrap_optional_index_base(
                base_ref_local,
                base_borrow,
                body,
                &out_ty,
                span,
                from_temp,
            ),
            out_ty,
        ))
    }

    /// `key?@[container]` (A56): the lookup of `container?[key]` with the key evaluated first. A
    /// `Maybe.None` key gives `Maybe.None` without evaluating the container.
    pub(in crate::check) fn optional_postfix_at_expression(
        &mut self,
        key_expr: &Expr,
        container_expr: &Expr,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        // The container is checked first, for the hint of the key, and placed after the key.
        let raw_base = self.expression(container_expr, None)?;
        if raw_base.ty.contains_error() {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let base = self.autoderef_read(raw_base, span);
        let base_ty = self.inference.resolve(&base.ty);
        let maybe_uid = self.std_maybe_union();
        let maybe_inner = match &base_ty {
            Type::Union(uid, args) if *uid == maybe_uid && args.len() == 1 => {
                Some(self.inference.resolve(&args[0]))
            }
            _ => None,
        };
        let mut lookup_ty = maybe_inner.clone().unwrap_or_else(|| base_ty.clone());
        loop {
            lookup_ty = match &lookup_ty {
                Type::Reference(inner, _)
                | Type::Shared(inner, SharedKind::Rc | SharedKind::Arc) => {
                    self.inference.resolve(inner)
                }
                _ => break,
            };
        }
        let map_key_ty = self.optional_map_key_type(&lookup_ty);
        let key_hint = map_key_ty
            .as_ref()
            .filter(|_| Self::untyped_number(key_expr));
        let raw_key = self.expression(key_expr, key_hint)?;
        if raw_key.ty.contains_error() {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let key = self.autoderef_optional_key(
            raw_key,
            map_key_ty.as_ref(),
            Some(maybe_uid),
            key_expr.span,
        );
        let key_ty = self.inference.resolve(&key.ty);
        let commutes =
            Self::is_side_effect_free_index_expr(&key) && self.is_simple_index_place(&base);

        let lookup = move |checker: &mut Self, key: TypedExpr| match maybe_inner {
            Some(inner_ty) => {
                let (kind, out_ty) = checker.build_maybe_match(
                    maybe_uid,
                    base,
                    inner_ty,
                    span,
                    |checker, payload, _| {
                        let unwrapped = checker.autoderef_read(payload, container_expr.span);
                        checker.optional_index_typed_pair(maybe_uid, unwrapped, key, span)
                    },
                )?;
                Ok((
                    TypedExpr {
                        kind,
                        ty: out_ty.clone(),
                        span,
                    },
                    out_ty,
                ))
            }
            None => checker.optional_index_typed_pair(maybe_uid, base, key, span),
        };

        if let Type::Union(uid, k_args) = &key_ty
            && *uid == maybe_uid
            && k_args.len() == 1
        {
            let inner_k_ty = self.inference.resolve(&k_args[0]);
            return self.build_maybe_match(
                maybe_uid,
                key,
                inner_k_ty,
                span,
                |checker, payload, _| {
                    let unwrapped = checker.autoderef_optional_key(
                        payload,
                        map_key_ty.as_ref(),
                        None,
                        key_expr.span,
                    );
                    lookup(checker, unwrapped)
                },
            );
        }
        if commutes {
            let (expr, out_ty) = lookup(self, key)?;
            return Ok((expr.kind, out_ty));
        }
        // The key is evaluated here, before the container: a non-Copy place is lent, another
        // key is kept by value (the container may then change the place it was read from).
        let key_span = key.span;
        let (key_local, key_init, key_use) = if key.is_place() && !self.is_known_copy(&key_ty) {
            let ref_ty = Type::Reference(Box::new(key_ty.clone()), false);
            let local = self.index_generated_local("$at.key.", ref_ty.clone(), key_span);
            let key_use = TypedExpr {
                kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: ref_ty.clone(),
                    span: key_span,
                })),
                ty: key_ty,
                span: key_span,
            };
            let init = TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(key), false),
                ty: ref_ty,
                span: key_span,
            };
            (local, init, key_use)
        } else {
            let local = self.index_generated_local("$at.key.", key_ty.clone(), key_span);
            let key_use = TypedExpr {
                kind: TypedExprKind::Local(local.id),
                ty: key_ty,
                span: key_span,
            };
            (local, key, key_use)
        };
        let (body, out_ty) = lookup(self, key_use)?;
        Ok((
            TypedExprKind::Block {
                bindings: vec![(key_local, key_init)],
                result: Box::new(body),
            },
            out_ty,
        ))
    }

    fn optional_index_with_base(
        &mut self,
        maybe_uid: usize,
        base: TypedExpr,
        key_expr: &Expr,
        span: Span,
    ) -> Result<(TypedExpr, Type), Diagnostic> {
        let base_ty = self.inference.resolve(&base.ty);
        let (base_ref_local, base_borrow, base_ref_use, from_temp) =
            self.optional_index_base_borrow(base, &base_ty, span);
        let map_key_ty = self.optional_map_key_type(&base_ty);
        let key_hint = map_key_ty
            .as_ref()
            .filter(|_| Self::untyped_number(key_expr));
        let raw_key = self.expression(key_expr, key_hint)?;
        if raw_key.ty.contains_error() {
            return Ok((TypedExpr::error(span), Type::Error));
        }
        let key_deref = self.autoderef_optional_key(
            raw_key,
            map_key_ty.as_ref(),
            Some(maybe_uid),
            key_expr.span,
        );
        let key_ty = self.inference.resolve(&key_deref.ty);

        let (body, out_ty) = if let Type::Union(uid, ref k_args) = key_ty
            && uid == maybe_uid
            && k_args.len() == 1
        {
            let inner_k_ty = self.inference.resolve(&k_args[0]);
            let (match_kind, out_ty) = self.build_maybe_match(
                maybe_uid,
                key_deref,
                inner_k_ty,
                span,
                |checker, k_place, _| {
                    let k_val = checker.autoderef_optional_key(
                        k_place,
                        map_key_ty.as_ref(),
                        None,
                        key_expr.span,
                    );
                    checker.optional_index_concrete_pair(
                        maybe_uid,
                        base_ref_use,
                        base_ty.clone(),
                        k_val,
                        span,
                        "?[",
                    )
                },
            )?;
            (
                TypedExpr {
                    kind: match_kind,
                    ty: out_ty.clone(),
                    span,
                },
                out_ty,
            )
        } else {
            self.optional_index_concrete_pair(
                maybe_uid,
                base_ref_use,
                base_ty,
                key_deref,
                span,
                "?[",
            )?
        };

        Ok((
            self.wrap_optional_index_base(
                base_ref_local,
                base_borrow,
                body,
                &out_ty,
                span,
                from_temp,
            ),
            out_ty,
        ))
    }

    pub(in crate::check) fn optional_index_expression(
        &mut self,
        base_expr: &Expr,
        key_expr: &Expr,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let raw_base = self.expression(base_expr, None)?;
        if raw_base.ty.contains_error() {
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let base = self.autoderef_read(raw_base, span);
        let base_ty = self.inference.resolve(&base.ty);
        let maybe_uid = self.std_maybe_union();
        if let Type::Union(uid, ref b_args) = base_ty
            && uid == maybe_uid
            && b_args.len() == 1
        {
            let inner_b_ty = self.inference.resolve(&b_args[0]);
            return self.build_maybe_match(
                maybe_uid,
                base,
                inner_b_ty,
                span,
                |checker, b_place, _| {
                    let b_val = checker.autoderef_read(b_place, base_expr.span);
                    checker.optional_index_with_base(maybe_uid, b_val, key_expr, span)
                },
            );
        }
        let (expr, out_ty) = self.optional_index_with_base(maybe_uid, base, key_expr, span)?;
        Ok((expr.kind, out_ty))
    }

    pub(in crate::check) fn arena_cyclic_expression(
        &mut self,
        cyclic: &ArenaCyclicExpr,
        span: Span,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let Some(arena_rec_id) = self
            .types
            .records
            .iter()
            .position(|r| r.origin == ModuleOrigin::Std && r.name == "Arena.Arena")
        else {
            return Err(Diagnostic::of(
                DiagnosticKind::UnknownModuleMember,
                "Arena module is not loaded",
                span,
            ));
        };
        let handle_rec_id = self
            .types
            .records
            .iter()
            .position(|r| r.origin == ModuleOrigin::Std && r.name == "Arena.Handle")
            .expect("Arena loaded implies Arena.Handle loaded");

        let elem_ty = self.inference.fresh();
        let arena_ty = Type::Record(arena_rec_id, Box::new([elem_ty.clone()]));
        let mut_arena_ty = Type::Reference(Box::new(arena_ty.clone()), true);

        self.in_mut_place_spine = self.read_conventions;
        let raw_arena = self.expression(&cyclic.arena, None)?;
        if raw_arena.ty.contains_error() {
            return Ok(TypedExpr::error(span));
        }
        let raw_arena_ty = self.inference.resolve(&raw_arena.ty);
        let arena_ref_expr = if matches!(raw_arena_ty, Type::Reference(_, true)) {
            self.same(&raw_arena_ty, &mut_arena_ty, cyclic.arena.span)?;
            if matches!(raw_arena.kind, TypedExprKind::Local(_)) {
                let a_span = raw_arena.span;
                let resolved_a = self.inference.resolve(&arena_ty);
                TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Dereference(Box::new(raw_arena)),
                            ty: resolved_a.clone(),
                            span: a_span,
                        }),
                        true,
                    ),
                    ty: Type::Reference(Box::new(resolved_a), true),
                    span: a_span,
                }
            } else {
                raw_arena
            }
        } else {
            let derefed = Self::autoderef(raw_arena);
            Self::require_mutable_reference(&derefed)?;
            self.same(&derefed.ty, &arena_ty, cyclic.arena.span)?;
            let a_span = derefed.span;
            let resolved_a = self.inference.resolve(&arena_ty);
            TypedExpr {
                kind: TypedExprKind::Borrow(Box::new(derefed), true),
                ty: Type::Reference(Box::new(resolved_a), true),
                span: a_span,
            }
        };

        let resolved_mut_arena_ty = self.inference.resolve(&mut_arena_ty);
        let arena_local = self.index_generated_local(
            "$arena.cyclic.",
            resolved_mut_arena_ty.clone(),
            cyclic.arena.span,
        );
        let arena_local_id = arena_local.id;
        let mut block_bindings = vec![(arena_local, arena_ref_expr)];

        self.scopes.push(BTreeMap::new());
        let step_res = (|| -> Result<TypedExpr, Diagnostic> {
            let reserve_fn_id = self.names.functions["Arena.reserve"].id;
            let put_fn_id = self.names.functions["Arena.put"].id;
            let mut handle_locals = Vec::with_capacity(cyclic.bindings.len());

            for (ident, ann_opt, _) in &cyclic.bindings {
                if let Some(ty_expr) = ann_opt {
                    let ann_ty = self.annotation(ty_expr)?;
                    if let Some(inner_h) = self.is_std_arena_handle(&ann_ty) {
                        self.same(&inner_h, &elem_ty, ty_expr.span)?;
                    } else {
                        self.same(&ann_ty, &elem_ty, ty_expr.span)?;
                    }
                }
                let cur_elem_ty = self.inference.resolve(&elem_ty);
                let cur_arena_ty = Type::Record(arena_rec_id, Box::new([cur_elem_ty.clone()]));
                let cur_mut_arena_ty = Type::Reference(Box::new(cur_arena_ty.clone()), true);
                let handle_ty = Type::Record(handle_rec_id, Box::new([cur_elem_ty.clone()]));

                let (res_callee_kind, res_callee_ty) = self.function(reserve_fn_id, ident.span)?;
                if let TypedExprKind::GenericFunction(_, ref targs) = res_callee_kind
                    && let Some(first) = targs.first()
                {
                    self.same(first, &cur_elem_ty, ident.span)?;
                }
                let res_callee_ty = self.inference.resolve(&res_callee_ty);
                let reborrow_arena = TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                                kind: TypedExprKind::Local(arena_local_id),
                                ty: cur_mut_arena_ty.clone(),
                                span: ident.span,
                            })),
                            ty: cur_arena_ty,
                            span: ident.span,
                        }),
                        true,
                    ),
                    ty: cur_mut_arena_ty,
                    span: ident.span,
                };
                let reserve_call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: res_callee_kind,
                            ty: res_callee_ty,
                            span: ident.span,
                        }),
                        vec![reborrow_arena],
                    ),
                    ty: handle_ty.clone(),
                    span: ident.span,
                };
                let local = self.bind(ident, handle_ty, false);
                handle_locals.push(local.clone());
                block_bindings.push((local, reserve_call));
            }

            let mut val_locals = Vec::with_capacity(cyclic.bindings.len());
            for (_, _, node_expr) in &cyclic.bindings {
                let expected_node = self.inference.resolve(&elem_ty);
                let val_expr = self.expression(node_expr, Some(&expected_node))?;
                self.same(&val_expr.ty, &elem_ty, node_expr.span)?;
                let resolved_elem = self.inference.resolve(&elem_ty);
                let val_local =
                    self.index_generated_local("$cyclic.val.", resolved_elem, node_expr.span);
                val_locals.push(val_local.clone());
                block_bindings.push((val_local, val_expr));
            }

            let resolved_elem = self.inference.resolve(&elem_ty);
            validate_size(&resolved_elem, &self.types, span)?;
            let final_arena_ty = Type::Record(arena_rec_id, Box::new([resolved_elem.clone()]));
            let final_mut_arena_ty = Type::Reference(Box::new(final_arena_ty.clone()), true);
            let final_handle_ty = Type::Record(handle_rec_id, Box::new([resolved_elem.clone()]));

            for (h_local, v_local) in handle_locals.into_iter().zip(val_locals) {
                let put_span = v_local.span;
                let (put_callee_kind, put_callee_ty) = self.function(put_fn_id, put_span)?;
                if let TypedExprKind::GenericFunction(_, ref targs) = put_callee_kind
                    && let Some(first) = targs.first()
                {
                    self.same(first, &resolved_elem, put_span)?;
                }
                let put_callee_ty = self.inference.resolve(&put_callee_ty);
                let reborrow_arena = TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Dereference(Box::new(TypedExpr {
                                kind: TypedExprKind::Local(arena_local_id),
                                ty: final_mut_arena_ty.clone(),
                                span: put_span,
                            })),
                            ty: final_arena_ty.clone(),
                            span: put_span,
                        }),
                        true,
                    ),
                    ty: final_mut_arena_ty.clone(),
                    span: put_span,
                };
                let put_call = TypedExpr {
                    kind: TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: put_callee_kind,
                            ty: put_callee_ty,
                            span: put_span,
                        }),
                        vec![
                            TypedExpr {
                                kind: TypedExprKind::Local(h_local.id),
                                ty: final_handle_ty.clone(),
                                span: h_local.span,
                            },
                            TypedExpr {
                                kind: TypedExprKind::Local(v_local.id),
                                ty: resolved_elem.clone(),
                                span: put_span,
                            },
                            reborrow_arena,
                        ],
                    ),
                    ty: Type::Unit,
                    span: put_span,
                };
                let unit_local = Local {
                    id: {
                        let id = self.next_local;
                        self.next_local += 1;
                        id
                    },
                    ty: Type::Unit,
                    name: "_".into(),
                    mutable: false,
                    span: put_span,
                    provenance: Provenance::Generated,
                };
                block_bindings.push((unit_local, put_call));
            }

            match &cyclic.result {
                Some(res_expr) => {
                    self.soft_hint_class = soft;
                    self.expression(res_expr, expected)
                }
                None => self.finish_expression_with_soft(
                    TypedExprKind::Unit,
                    Type::Unit,
                    expected,
                    soft,
                    span,
                ),
            }
        })();
        self.scopes.pop();
        let result_expr = step_res?;
        let res_ty = self.inference.resolve(&result_expr.ty);
        for (loc, _) in &mut block_bindings {
            loc.ty = self.inference.resolve(&loc.ty);
        }
        Ok(TypedExpr {
            kind: TypedExprKind::Block {
                bindings: block_bindings,
                result: Box::new(result_expr),
            },
            ty: res_ty,
            span,
        })
    }

    pub(in crate::check) fn record_storage(&self, id: usize, span: Span) -> Result<(), Diagnostic> {
        let record = &self.types.records[id];
        if record.newtype.is_some()
            && !self
                .function
                .is_some_and(|fn_id| self.names.newtype_generated_fns.contains(&fn_id))
            && !self.checking_derived_newtype
        {
            return Err(Diagnostic::of(
                DiagnosticKind::OpaqueTypeRepresentation,
                format!(
                    "the representation of '@newtype' '{}' is opaque; use '{}.make', '{}.try_make', '{}.get', or '{}.get_ref'",
                    type_display(&record.name),
                    type_display(&record.name),
                    type_display(&record.name),
                    type_display(&record.name),
                    type_display(&record.name),
                ),
                span,
            ));
        }
        if record.soa_for.is_some()
            && !self
                .function
                .is_some_and(|fn_id| self.names.soa_generated_fns.contains(&fn_id))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::OpaqueTypeRepresentation,
                format!(
                    "the representation of '{}' is opaque; use its companion methods",
                    type_display(&record.name)
                ),
                span,
            ));
        }
        // M12: the drop of `Gpu.Surface` is in the opt-in std module `GpuSurface` (see
        // `polymorph::validate_drop_instance`), and reads the surface's number.
        let surface_drop = self.module == "GpuSurface" && record.name == "Gpu.Surface";
        // E26: `Net.send_file` of the std module `Net` gives the number of a `File.Handle` to the runtime.
        let file_send = self.module == "Net" && record.name == "File.Handle";
        if record.opaque()
            && !surface_drop
            && !file_send
            && record
                .name
                .rsplit_once('.')
                .is_some_and(|(module, _)| module != self.module)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::OpaqueTypeRepresentation,
                format!(
                    "the representation of '{}' is opaque; use its module API",
                    type_display(&record.name)
                ),
                span,
            ));
        }
        Ok(())
    }

    /// Keyword `ref r` on a reference `r` builds the same tree as the symbol reborrow `&*r`.
    pub(in crate::check) fn reborrow_operand(value: TypedExpr) -> TypedExpr {
        let Some(ty) = value.ty.dereferenced() else {
            return value;
        };
        let span = value.span;
        TypedExpr {
            kind: TypedExprKind::Dereference(Box::new(value)),
            ty,
            span,
        }
    }

    /// `a *b` and `a &b` pass prefix arguments; point to the spaced binary form when the call fails.
    pub(in crate::check) fn operator_spacing_hint(
        mut error: Diagnostic,
        arguments: &[Expr],
    ) -> Diagnostic {
        if !matches!(error.code, "E1005" | "E1006") {
            return error;
        }
        let symbol = arguments.iter().find_map(|argument| match &argument.kind {
            ExprKind::Dereference(value, Notation::Symbol)
                if value.span.start == argument.span.start + 1 =>
            {
                Some('*')
            }
            ExprKind::Borrow(value, false, Notation::Symbol)
                if value.span.start == argument.span.start + 1 =>
            {
                Some('&')
            }
            _ => None,
        });
        if let Some(symbol) = symbol {
            error.message.push_str(&format!(
                "; '{symbol}' written directly before an operand starts a prefix argument, so write 'a {symbol} b' with spaces on both sides for the binary operator"
            ));
        }
        error
    }

    pub(in crate::check) fn untyped_number(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::Integer(_, None) | ExprKind::WideInteger(_) | ExprKind::Float(_, None) => {
                true
            }
            ExprKind::Unary(_, value) => Self::untyped_number(value),
            _ => false,
        }
    }

    /// NL02 (D-71): pure unsuffixed literal arithmetic tree containing no variables, calls, or effects.
    pub(in crate::check) fn untyped_numeric_tree(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::Integer(_, None) | ExprKind::WideInteger(_) | ExprKind::Float(_, None) => {
                true
            }
            ExprKind::Unary(UnaryOp::Negate | UnaryOp::Plus, inner) => {
                Self::untyped_numeric_tree(inner)
            }
            ExprKind::Binary(
                BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Remainder
                | BinaryOp::Power,
                left,
                right,
            ) => Self::untyped_numeric_tree(left) && Self::untyped_numeric_tree(right),
            _ => false,
        }
    }

    pub(in crate::check) fn tree_has_float_literal(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::Float(_, None) => true,
            ExprKind::Unary(_, inner) => Self::tree_has_float_literal(inner),
            ExprKind::Binary(_, left, right) => {
                Self::tree_has_float_literal(left) || Self::tree_has_float_literal(right)
            }
            _ => false,
        }
    }

    #[inline(never)]
    fn pipe_argument(
        &mut self,
        expression: &Expr,
        expected: &Type,
    ) -> Result<TypedExpr, Diagnostic> {
        let Type::Reference(inner, false) = self.inference.resolve(expected) else {
            unreachable!("shared reference checked")
        };
        let ExprKind::Binary(BinaryOp::Pipe, left, right) = &expression.kind else {
            unreachable!("pipe expression checked")
        };
        let value =
            self.binary_pipe_expression(left, right, Some(&inner), true, None, expression.span)?;
        self.coerce_argument(value, expected)
    }

    fn pipe_needs_call_rewrite(&self, right: &TypedExpr) -> bool {
        let TypedExprKind::Call(callee, call_args) = &right.kind else {
            return false;
        };
        let arity_matches = match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                self.signatures[*id].signature.parameters.len() == call_args.len() + 1
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                instance.builtin.scheme().parameters.len() == call_args.len() + 1
            }
            TypedExprKind::Method(m) => {
                let (class, method, ty) = m.as_ref();
                self.classes
                    .resolved_method(*class, *method, &self.inference.resolve(ty), &self.types)
                    .is_some_and(|(function, _)| {
                        self.signatures[function].signature.parameters.len() == call_args.len() + 1
                    })
            }
            _ => false,
        };
        if !arity_matches {
            return false;
        }
        let has_temp_borrow = |arg: &TypedExpr| {
            let mut expr = arg;
            while let TypedExprKind::Cast(inner) = &expr.kind
                && inner.ty.function_purity().is_some()
            {
                expr = inner;
            }
            matches!(
                &expr.kind,
                TypedExprKind::Borrow(value, false)
                    if !value.is_place()
                        && !self.plain_constant(value)
                        && !self.constant_part(value)
            )
        };
        call_args.iter().any(has_temp_borrow)
    }

    fn binary_pipe_expression(
        &mut self,
        left: &Expr,
        right: &Expr,
        expected: Option<&Type>,
        allow_ref_result: bool,
        outer_soft: Option<usize>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let (left, right) = if Self::untyped_numeric_tree(left) {
            if Self::tree_has_float_literal(left) {
                let mark = self.begin_watermark();
                match self.pipe_left_first(left, right, expected, allow_ref_result, span) {
                    Ok(pair)
                        if self.recovered.len() == mark.recovered_len
                            && !self.has_unsatisfied_trial_constraint(mark.constraints_len) =>
                    {
                        self.commit_watermark(mark);
                        pair
                    }
                    Err(err) if err.code == "E1009" => {
                        self.commit_watermark(mark);
                        return Err(err);
                    }
                    _ => {
                        self.rollback_watermark(mark);
                        let mark2 = self.begin_watermark();
                        match self.pipe_right_first(left, right, expected, allow_ref_result, span) {
                            Ok(pair)
                                if self.recovered.len() == mark2.recovered_len
                                    && !self.has_unsatisfied_trial_constraint(
                                        mark2.constraints_len,
                                    ) =>
                            {
                                self.commit_watermark(mark2);
                                pair
                            }
                            Err(err) if err.code == "E1009" => {
                                self.commit_watermark(mark2);
                                return Err(err);
                            }
                            _ => {
                                self.rollback_watermark(mark2);
                                self.pipe_left_first(left, right, expected, allow_ref_result, span)?
                            }
                        }
                    }
                }
            } else {
                let mark = self.begin_watermark();
                match self.pipe_right_first(left, right, expected, allow_ref_result, span) {
                    Ok(pair)
                        if self.recovered.len() == mark.recovered_len
                            && !self.has_unsatisfied_trial_constraint(mark.constraints_len) =>
                    {
                        self.commit_watermark(mark);
                        pair
                    }
                    Err(err) if err.code == "E1009" => {
                        self.commit_watermark(mark);
                        return Err(err);
                    }
                    _ => {
                        self.rollback_watermark(mark);
                        let mark2 = self.begin_watermark();
                        if let Ok(pair) =
                            self.pipe_left_first(left, right, expected, allow_ref_result, span)
                            && self.recovered.len() == mark2.recovered_len
                            && !self.has_unsatisfied_trial_constraint(mark2.constraints_len)
                        {
                            self.commit_watermark(mark2);
                            pair
                        } else {
                            self.rollback_watermark(mark2);
                            self.pipe_right_first(left, right, expected, allow_ref_result, span)?
                        }
                    }
                }
            }
        } else {
            self.pipe_left_first(left, right, expected, allow_ref_result, span)?
        };
        let signature = self.call_signature(&right.ty, 1, right.span);
        let (parameters, result) = self.recover_signature(signature, 1, right.span)?;
        let spellings = self.data_channel_spellings(&right);
        self.same(&left.ty, &parameters[0], left.span)
            .map_err(|mut error| {
                Self::name_builtin(&right, spellings, &mut error);
                error
            })?;
        self.solve_families(false)?;
        let finish_expected = expected.filter(|exp| {
            !(allow_ref_result
                && matches!(self.inference.resolve(&result), Type::Reference(..))
                && !matches!(self.inference.resolve(exp), Type::Reference(..)))
        });
        self.finish_binary_with_soft(
            BinaryOp::Pipe,
            left,
            right,
            result,
            finish_expected,
            outer_soft,
            span,
        )
    }

    fn pipe_left_first(
        &mut self,
        left: &Expr,
        right: &Expr,
        expected: Option<&Type>,
        allow_ref_result: bool,
        span: Span,
    ) -> Result<(TypedExpr, TypedExpr), Diagnostic> {
        let open = self.inference.fresh();
        if matches!(left.kind, ExprKind::Lambda(..))
            && !self.names_excluded_scoped_pipe_target(right)
        {
            self.scoped_callback_lambda = true;
        }
        let left_res = self.argument(left, &open);
        self.scoped_callback_lambda = false;
        let left = left_res?;
        if matches!(right.kind, ExprKind::Call(..)) {
            self.piped = Some(left.ty.clone());
        }
        let right = self.expression(right, None);
        self.piped = None;
        let right = right?;
        let signature = self.call_signature(&right.ty, 1, right.span);
        let (parameters, result) = self.recover_signature(signature, 1, right.span)?;
        if let Some(expected) = expected {
            let result_res = self.inference.resolve(&result);
            let expected_res = self.inference.resolve(expected);
            if !(allow_ref_result
                && matches!(result_res, Type::Reference(..))
                && !matches!(expected_res, Type::Reference(..)))
            {
                self.same(&result, expected, span)?;
            }
        }
        let spellings = self.data_channel_spellings(&right);
        let left = self
            .coerce_argument(left, &parameters[0])
            .map_err(|mut error| {
                Self::name_builtin(&right, spellings, &mut error);
                error
            })?;
        Ok((left, right))
    }

    fn pipe_right_first(
        &mut self,
        left: &Expr,
        right: &Expr,
        expected: Option<&Type>,
        allow_ref_result: bool,
        span: Span,
    ) -> Result<(TypedExpr, TypedExpr), Diagnostic> {
        self.piped = None;
        let right = self.expression(right, None)?;
        let signature = self.call_signature(&right.ty, 1, right.span);
        let (parameters, result) = self.recover_signature(signature, 1, right.span)?;
        if let Some(expected) = expected {
            let result_res = self.inference.resolve(&result);
            let expected_res = self.inference.resolve(expected);
            if !(allow_ref_result
                && matches!(result_res, Type::Reference(..))
                && !matches!(expected_res, Type::Reference(..)))
            {
                self.same(&result, expected, span)?;
            }
        }
        let spellings = self.data_channel_spellings(&right);
        let left = self.argument(left, &parameters[0]).map_err(|mut error| {
            Self::name_builtin(&right, spellings, &mut error);
            error
        })?;
        Ok((left, right))
    }

    pub(in crate::check) fn branch_is_untyped_numeric(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                Self::branch_is_untyped_numeric(then_branch)
                    && Self::branch_is_untyped_numeric(else_branch)
            }
            _ => Self::untyped_numeric_tree(expression),
        }
    }

    pub(in crate::check) fn branch_has_float_literal(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                Self::branch_has_float_literal(then_branch)
                    || Self::branch_has_float_literal(else_branch)
            }
            _ => Self::untyped_numeric_tree(expression) && Self::tree_has_float_literal(expression),
        }
    }

    pub(in crate::check) fn can_guide_numeric(&self, ty: &Type) -> bool {
        let resolved = self.inference.resolve(ty);
        match &resolved {
            Type::Integer(..)
            | Type::Binary(_)
            | Type::Decimal(_)
            | Type::FixedPoint(..)
            | Type::Rational(_)
            | Type::Variable(_)
            | Type::Infer(_)
            | Type::Error => true,
            Type::Record(..) => self.is_bigint(&resolved),
            Type::Union(id, _) => self.names.is_anonymous_union(*id),
            _ => false,
        }
    }

    pub(in crate::check) fn wide_integer(
        &mut self,
        digits: &str,
        expected: Option<&Type>,
        negative: bool,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if expected.is_some_and(|ty| self.is_bigint(ty)) {
            let value = self.bigint_literal(digits, negative, expected, span)?;
            return Ok((value.kind, value.ty));
        }
        let out_of_range = |ty: &Type, types: &TypeContext<'_>| {
            Diagnostic::of(
                DiagnosticKind::IntegerLiteralOutOfRange,
                format!(
                    "integer literal is outside the range of {}",
                    ty.display(types)
                ),
                span,
            )
        };
        let Some(decimal) = crate::numeric::wide_radix_to_decimal(digits) else {
            let ty = expected
                .filter(|ty| {
                    ty.is_integer()
                        || ty.is_float()
                        || matches!(ty, Type::Rational(_) | Type::FixedPoint(..))
                })
                .cloned()
                .unwrap_or(Type::I32);
            return Err(out_of_range(&ty, &self.types));
        };
        let digits = decimal.as_str();
        if let Some(Type::Rational(bits)) = expected {
            let pair = crate::numeric::rational_literal(digits, *bits, negative, span)?;
            return Ok((
                TypedExprKind::Rational(Box::new(pair)),
                Type::Rational(*bits),
            ));
        }
        if let Some(ty @ Type::FixedPoint(bits, scale)) = expected {
            let kind = match **scale {
                Type::Length(s) => TypedExprKind::Int(crate::numeric::fixed_point_literal(
                    digits, *bits, s, negative, span,
                )?),
                _ => {
                    return Err(out_of_range(ty, &self.types));
                }
            };
            return Ok((kind, ty.clone()));
        }
        if let Some(ty) = expected.filter(|ty| ty.is_float()) {
            let bits = crate::numeric::float_literal(digits, ty, span)?;
            crate::numeric::ensure_exact_integer_digits_in_float(digits, negative, ty, span)?;
            let float = TypedExpr {
                kind: TypedExprKind::Float(bits),
                ty: ty.clone(),
                span,
            };
            let kind = if negative {
                TypedExprKind::Unary(UnaryOp::Negate, Box::new(float))
            } else {
                float.kind
            };
            return Ok((kind, ty.clone()));
        }
        if let Some(ty) = expected
            && matches!(ty, Type::Infer(_))
            && self.inference.is_numeric_literal(ty)
            && let Some(float_class) = self.classes.class_id("Float")
            && self
                .constraints
                .iter()
                .any(|c| c.class == float_class && self.inference.resolve(&c.ty) == *ty)
            && !self.constraints.iter().any(|c| {
                self.inference.resolve(&c.ty) == *ty
                    && matches!(
                        self.classes.declared_name(c.class),
                        "Integer" | "SignedInteger" | "UnsignedInteger"
                    )
            })
        {
            let float = TypedExpr {
                kind: TypedExprKind::GenericFloat(digits.to_owned()),
                ty: ty.clone(),
                span,
            };
            let kind = if negative {
                TypedExprKind::Unary(UnaryOp::Negate, Box::new(float))
            } else {
                float.kind
            };
            return Ok((kind, ty.clone()));
        }
        let ty = expected
            .filter(|ty| ty.is_integer())
            .cloned()
            .unwrap_or(Type::I32);
        Err(Diagnostic::of(
            DiagnosticKind::IntegerLiteralOutOfRange,
            format!(
                "integer literal is outside the range of {}",
                ty.display(&self.types)
            ),
            span,
        ))
    }

    pub(in crate::check) fn integer(
        &mut self,
        value: u128,
        suffix: Option<&str>,
        expected: Option<&Type>,
        negative: bool,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if suffix.is_none()
            && let Some(Type::Rational(bits)) = expected
        {
            let pair = crate::numeric::rational_literal(&value.to_string(), *bits, negative, span)?;
            return Ok((
                TypedExprKind::Rational(Box::new(pair)),
                Type::Rational(*bits),
            ));
        }
        if suffix.is_none()
            && let Some(ty @ Type::FixedPoint(bits, scale)) = expected
        {
            let kind = match **scale {
                Type::Length(s) => TypedExprKind::Int(crate::numeric::fixed_point_literal(
                    &value.to_string(),
                    *bits,
                    s,
                    negative,
                    span,
                )?),
                _ => TypedExprKind::GenericInteger(value, negative),
            };
            return Ok((kind, ty.clone()));
        }
        if suffix.is_none()
            && let Some(ty) = expected.filter(|ty| ty.is_float())
        {
            // A float context reads an unsuffixed integer as that float: `let r: f64 = 2`.
            let bits = crate::numeric::float_literal(&value.to_string(), ty, span)?;
            crate::numeric::ensure_exact_integer_in_float(value, negative, ty, span)?;
            let float = TypedExpr {
                kind: TypedExprKind::Float(bits),
                ty: ty.clone(),
                span,
            };
            let kind = if negative {
                TypedExprKind::Unary(UnaryOp::Negate, Box::new(float))
            } else {
                float.kind
            };
            return Ok((kind, ty.clone()));
        }
        if suffix.is_none() && expected.is_some_and(|ty| self.is_bigint(ty)) {
            let value = self.bigint_literal(&value.to_string(), negative, expected, span)?;
            return Ok((value.kind, value.ty));
        }
        if suffix.is_none()
            && let Some(ty) = expected
            && matches!(ty, Type::Infer(_))
            && self.inference.is_numeric_literal(ty)
            && let Some(float_class) = self.classes.class_id("Float")
            && self
                .constraints
                .iter()
                .any(|c| c.class == float_class && self.inference.resolve(&c.ty) == *ty)
            && !self.constraints.iter().any(|c| {
                self.inference.resolve(&c.ty) == *ty
                    && matches!(
                        self.classes.declared_name(c.class),
                        "Integer" | "SignedInteger" | "UnsignedInteger"
                    )
            })
        {
            let float = TypedExpr {
                kind: TypedExprKind::GenericFloat(value.to_string()),
                ty: ty.clone(),
                span,
            };
            let kind = if negative {
                TypedExprKind::Unary(UnaryOp::Negate, Box::new(float))
            } else {
                float.kind
            };
            return Ok((kind, ty.clone()));
        }
        if suffix.is_none() && expected.is_none_or(polymorph::is_unknown) {
            // Like Rust, an unsuffixed integer takes the type that its uses
            // require, and `i32` when nothing does.
            let ty = expected.cloned().unwrap_or_else(|| self.inference.fresh());
            if !self.has_fixed_raw_family(&ty) {
                self.require(
                    if negative { "SignedInteger" } else { "Integer" },
                    ty.clone(),
                    span,
                )?;
                self.inference.integer_literal_default(&ty);
                self.integer_literals.push(span);
            }
            return Ok((TypedExprKind::GenericInteger(value, negative), ty));
        }
        Self::integer_literal(value, suffix, expected, negative, span, &self.types)
    }

    pub(in crate::check) fn integer_literal(
        value: u128,
        suffix: Option<&str>,
        expected: Option<&Type>,
        negative: bool,
        span: Span,
        types: &TypeContext<'_>,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if suffix.is_none()
            && let Some(Type::Rational(bits)) = expected
        {
            let pair = crate::numeric::rational_literal(&value.to_string(), *bits, negative, span)?;
            return Ok((
                TypedExprKind::Rational(Box::new(pair)),
                Type::Rational(*bits),
            ));
        }
        if suffix.is_none()
            && let Some(ty @ Type::FixedPoint(bits, scale)) = expected
            && let Type::Length(s) = **scale
        {
            let raw =
                crate::numeric::fixed_point_literal(&value.to_string(), *bits, s, negative, span)?;
            return Ok((TypedExprKind::Int(raw), ty.clone()));
        }
        let ty = suffix
            .and_then(crate::numeric::primitive)
            .or_else(|| expected.filter(|ty| ty.is_integer()).cloned())
            .unwrap_or(Type::I32);
        let Type::Integer(bits, signed) = ty else {
            return Err(Diagnostic::of(
                DiagnosticKind::IntegerLiteralType,
                "an integer literal needs an integer type",
                span,
            ));
        };
        let maximum = if signed {
            (1u128 << (bits - 1)) - u128::from(!negative)
        } else if bits == 128 {
            u128::MAX
        } else {
            (1u128 << bits) - 1
        };
        if value > maximum || (negative && !signed) {
            return Err(Diagnostic::of(
                DiagnosticKind::IntegerLiteralOutOfRange,
                format!(
                    "integer literal is outside the range of {}",
                    ty.display(types)
                ),
                span,
            ));
        }
        let value = if negative {
            value.wrapping_neg()
        } else {
            value
        };
        let value = if bits == 128 {
            value
        } else {
            value & ((1u128 << bits) - 1)
        };
        Ok((TypedExprKind::Int(value), ty))
    }

    pub(in crate::check) fn local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(in crate::check) fn has_value_binding(&self, name: &str) -> bool {
        if name == crate::parser::PIPE_TOPIC {
            !self.pipe_topics.is_empty()
        } else {
            self.local(name).is_some()
        }
    }

    /// The `E1040` of `spelled.field` (E17 / KS03) when `spelled` resolves to a standard library
    /// module (bare or `std::`-qualified) and `field` is one of its renamed functions: `whole`
    /// covers the qualified name, and the certain fix rewrites the function's name alone, keeping
    /// the module, spaces, and comments as written. A user-defined module of the same name (e.g.
    /// `Tools/Dir.tz`) resolves with `ModuleOrigin::User` and keeps its `E1002`.
    pub(in crate::check) fn renamed_std_function(
        &self,
        spelled: &str,
        field: &Ident,
        whole: Span,
    ) -> Option<Diagnostic> {
        let resolved = self.names.module_path(self.module, spelled)?;
        if self.names.origin(resolved) != ModuleOrigin::Std {
            return None;
        }
        if resolved == "IO" {
            return self.renamed_io_function(spelled, field, whole);
        }
        let name = renamed_std_function(resolved, &field.text)?;
        Some(
            Diagnostic::of(
                DiagnosticKind::RenamedStdFunction,
                format!("'{spelled}.{}' is now '{spelled}.{name}'", field.text),
                whole,
            )
            .with_help(RENAMED_STD_HELP)
            .fix(
                format!("write '{spelled}.{name}'"),
                crate::diagnostic::Applicability::Certain,
                vec![crate::diagnostic::Edit {
                    span: field.span,
                    text: name.to_owned(),
                }],
            ),
        )
    }

    /// Checks a `QualifiedFunction` ident (`Module.member` or `std::Module.member`) against
    /// `renamed_std_function` (KS03).
    fn renamed_qualified_function(&self, name: &Ident) -> Option<(Diagnostic, String)> {
        let (spelled, member) = name.text.rsplit_once('.')?;
        let member_span = Span {
            start: name.span.end.saturating_sub(member.len()),
            end: name.span.end,
            source: name.span.source,
        };
        let field = Ident {
            text: member.to_owned(),
            span: member_span,
            provenance: name.provenance,
        };
        let renamed = self.renamed_std_function(spelled, &field, name.span)?;
        let replacement = format!("{spelled}.{}", renamed.fixes[0].edits[0].text);
        Some((renamed, replacement))
    }

    /// The `E1040` of `spelled.field` (E17) when `spelled` names the std module `IO` (`IO`,
    /// `std::IO`) and `field` is one of its renamed functions: `whole` covers the qualified name,
    /// and the certain fix rewrites the function's name alone, which keeps the module, the spaces
    /// and the comments as written. A module `IO` of the program's own namespace keeps its
    /// `E1002`.
    pub(in crate::check) fn renamed_io_function(
        &self,
        spelled: &str,
        field: &Ident,
        whole: Span,
    ) -> Option<Diagnostic> {
        let name = renamed_io_function(&field.text)?;
        if self.names.module_path(self.module, spelled) != Some("IO")
            || self.names.origin("IO") != ModuleOrigin::Std
        {
            return None;
        }
        Some(
            Diagnostic::of(
                DiagnosticKind::RenamedIoFunction,
                format!("'{spelled}.{}' is now '{spelled}.{name}'", field.text),
                whole,
            )
            .with_help(RENAMED_IO_HELP)
            .fix(
                format!("write '{spelled}.{name}'"),
                crate::diagnostic::Applicability::Certain,
                vec![crate::diagnostic::Edit {
                    span: field.span,
                    text: name.to_owned(),
                }],
            ),
        )
    }

    /// Whether `name.x` can only mean a function or case of the namespace
    /// `name`: a visible module, a std module, or a builtin prefix such as `Routine`.
    pub(in crate::check) fn is_namespace(&self, name: &str) -> bool {
        let prefix = format!("{name}.");
        self.names
            .module_path(self.module, name)
            .is_some_and(|key| self.names.searchable(self.module, key))
            || self.names.namespace_path(self.module, name).is_some()
            || self
                .names
                .modules_in_sight(self.module)
                .range(prefix.clone()..)
                .take_while(|(full, _)| full.starts_with(&prefix))
                .any(|(_, key)| self.names.searchable(self.module, key))
            || crate::stdlib::is_reserved_module(name)
            // TZ12, TZ13: `Task.run`, `Async.run` and the other removed functions report `E1040`
            // (`removed_feature`), also with `std::` before them (E18).
            || name == "Task"
            || name == "Async"
            || name == "std::Task"
            || name == "std::Async"
            || Builtin::ALL.iter().any(|builtin| {
                builtin
                    .name()
                    .split_once('.')
                    .is_some_and(|(prefix, _)| prefix == name)
            })
    }

    pub(in crate::check) fn qualified_function(
        &mut self,
        name: &Ident,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        // Compiler-generated calls (such as `IO.run` for a directly run `let!`) may name
        // private std functions that user source cannot.
        if name.provenance == Provenance::Generated {
            if let Some(info) = self.names.functions.get(&name.text) {
                return self.function(info.id, name.span);
            }
            if let Some(builtin) = qualified_builtin(&name.text) {
                return self.builtin(builtin, name.span);
            }
        }
        self.names.check_path(self.module, &name.text, name.span)?;
        if let Some(path) = self.names.declaration_key(self.module, &name.text)
            && let Some(id) = self.names.function(self.module, &path, name.span)?
        {
            return self.function(id, name.span);
        }
        if let Some(builtin) = qualified_builtin(&name.text) {
            return self.builtin(builtin, name.span);
        }
        if let Some((renamed, replacement)) = self.renamed_qualified_function(name) {
            if !self.recovering {
                return Err(renamed);
            }
            self.recovered.push(renamed);
            return self.qualified_function(&Ident {
                text: replacement,
                span: name.span,
                provenance: name.provenance,
            });
        }
        let hint = self
            .names
            .namespace_spelling(self.module, &name.text)
            .map_or_else(String::new, |spelling| {
                format!("; join namespaces and modules with '::', as in '{spelling}'")
            });
        let unknown = Diagnostic::of(
            DiagnosticKind::UnknownFunction,
            format!("unknown function '{}'{hint}", name.text),
            name.span,
        );
        let unknown =
            find::with_function_suggestions(unknown, &name.text, name.span, &self.function_pool());
        Err(
            match self.names.out_of_scope_value_help(self.module, &name.text) {
                Some(help) => unknown.with_help(help),
                None => match self.names.excluded_cfg_help(self.module, &name.text, false) {
                    Some((help, declared)) => {
                        let mut unknown = unknown;
                        unknown.fixes.clear();
                        unknown.with_help(help).related(
                            RelatedRole::DeclaredHere,
                            "declared here",
                            declared,
                        )
                    }
                    None => unknown,
                },
            },
        )
    }

    pub(in crate::check) fn name(
        &mut self,
        name: &Ident,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if name.text == crate::parser::PIPE_TOPIC {
            return match self.pipe_topics.last() {
                Some(Some(place)) => {
                    let place = place.clone();
                    let omitted = name.span == place.span;
                    let single_local = matches!(place.kind, TypedExprKind::Local(_));
                    let root = Self::pipe_topic_root_local(&place);
                    let resolved = self.instantiate_pipe_topic(place, name.span);
                    if self.indexing
                        && !omitted
                        && let Some(root) = root
                    {
                        self.name_uses.push((
                            name.span,
                            NameTarget::PipeTopic {
                                ty: resolved.ty.clone(),
                                root,
                                single_local,
                            },
                        ));
                    }
                    Ok((resolved.kind, resolved.ty))
                }
                Some(None) => {
                    let local = self
                        .local(crate::parser::PIPE_TOPIC)
                        .expect("a bound pipe stage binds '$'");
                    Ok((TypedExprKind::Local(local.id), local.ty.clone()))
                }
                None => Err(Diagnostic::of(
                    DiagnosticKind::PipeTopicOutsidePipeline,
                    "'$' can only be used on the right-hand side of '|>' or '|?>'",
                    name.span,
                )),
            };
        }
        if let Some(local) = self.local(&name.text) {
            return Ok((TypedExprKind::Local(local.id), local.ty.clone()));
        }
        if self
            .type_parameters
            .iter()
            .any(|p| p.strip_prefix("#?") == Some(name.text.as_str()))
        {
            return Ok((
                TypedExprKind::ConstParam(Type::Variable(format!("#?{}", name.text))),
                Type::Bool,
            ));
        }
        if self
            .type_parameters
            .iter()
            .any(|p| p.strip_prefix('#') == Some(name.text.as_str()))
        {
            return Ok((
                TypedExprKind::ConstParam(Type::Variable(format!("#{}", name.text))),
                Type::I64,
            ));
        }
        if let Some(active) = &self.active_result {
            if let Some(&case_id) = active.cases.get(&name.text) {
                return Ok(self.case_value(active.union_id, case_id));
            }
        }
        if let Some(id) = self.names.local_function(self.module, &name.text) {
            return self.function(id, name.span);
        }
        if let Some(builtin) = Builtin::ALL
            .iter()
            .find(|builtin| builtin.name() == name.text)
        {
            return self.builtin(*builtin, name.span);
        }
        if let Some(case) = self.names.case(self.module, &name.text, name.span)? {
            let (union_id, case_id) = (case.info.id, case.case);
            self.note_name(name, NameTarget::Case(union_id, case_id));
            return Ok(self.case_value(union_id, case_id));
        }
        if let Some((builtin, replacement)) = renamed_builtin(&name.text) {
            let diagnostic = self.renamed_builtin_diagnostic(name, replacement);
            if !self.recovering {
                return Err(diagnostic);
            }
            self.recovered.push(diagnostic);
            return self.builtin(builtin, name.span);
        }
        Err(self.unknown_value(name))
    }

    fn renamed_builtin_diagnostic(&self, name: &Ident, replacement: &str) -> Diagnostic {
        let shadowed = self.local(replacement).is_some()
            || self.type_parameters.iter().any(|parameter| {
                parameter.strip_prefix("#?") == Some(replacement)
                    || parameter.strip_prefix('#') == Some(replacement)
            })
            || self
                .active_result
                .as_ref()
                .is_some_and(|active| active.cases.contains_key(replacement))
            || self
                .names
                .local_function(self.module, replacement)
                .is_some();
        let diagnostic = Diagnostic::of(
            DiagnosticKind::RenamedBuiltin,
            format!("'{}' is now '{replacement}'", name.text),
            name.span,
        );
        if shadowed {
            return diagnostic.with_help(format!(
                "'{replacement}' is shadowed by a local binding or const parameter here; rename '{replacement}' first, then replace '{}' with '{replacement}'",
                name.text
            ));
        }
        let text = if self
            .shorthand_value_fields
            .contains(&(name.span.source, name.span.start))
        {
            format!("{}: {replacement}", name.text)
        } else {
            replacement.to_owned()
        };
        diagnostic.with_help(RENAMED_BUILTIN_HELP).fix(
            format!("write '{text}'"),
            crate::diagnostic::Applicability::Certain,
            vec![crate::diagnostic::Edit {
                span: name.span,
                text,
            }],
        )
    }

    pub(in crate::check) fn type_apply_expression(
        &mut self,
        callee: &Expr,
        type_args: &[TypeExpr],
        expected: Option<&Type>,
        soft: Option<usize>,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let id = self.resolve_type_apply_callee(callee, span)?;
        let (kind, ty) = self.function_with_type_args(id, type_args, callee.span, span)?;
        let mut expr = self.finish_expression_with_soft(kind, ty, expected, soft, callee.span)?;
        if !matches!(expr.kind, TypedExprKind::GenericFunction(..)) {
            expr.span = span;
        }
        Ok(expr)
    }

    fn resolve_type_apply_callee(
        &mut self,
        callee: &Expr,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        match &callee.kind {
            ExprKind::Name(ident) => {
                if self.has_value_binding(&ident.text) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::CallNonFunction,
                        format!(
                            "local value '{}' cannot take '::<...>' type or const arguments; apply '::<...>' to a generic function",
                            ident.text
                        ),
                        span,
                    ));
                }
                if let Some(id) = self.names.local_function(self.module, &ident.text) {
                    return Ok(id);
                }
                if Builtin::ALL.iter().any(|b| b.name() == ident.text) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeArgumentCount,
                        format!(
                            "builtin '{}' takes no explicit '::<...>' arguments",
                            ident.text
                        ),
                        span,
                    ));
                }
                if self
                    .names
                    .case(self.module, &ident.text, ident.span)?
                    .is_none()
                    && let Some((_, replacement)) = renamed_builtin(&ident.text)
                {
                    let diagnostic = self.renamed_builtin_diagnostic(ident, replacement);
                    if !self.recovering {
                        return Err(diagnostic);
                    }
                    self.recovered.push(diagnostic);
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeArgumentCount,
                        format!("builtin '{replacement}' takes no explicit '::<...>' arguments"),
                        span,
                    ));
                }
                Err(self.unknown_value(ident))
            }
            ExprKind::QualifiedFunction(ident) => {
                self.names
                    .check_path(self.module, &ident.text, ident.span)?;
                if let Some(path) = self.names.declaration_key(self.module, &ident.text)
                    && let Some(id) = self.names.function(self.module, &path, ident.span)?
                {
                    return Ok(id);
                }
                if qualified_builtin(&ident.text).is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeArgumentCount,
                        format!(
                            "builtin '{}' takes no explicit '::<...>' arguments",
                            ident.text
                        ),
                        span,
                    ));
                }
                if let Some((renamed, replacement)) = self.renamed_qualified_function(ident) {
                    if !self.recovering {
                        return Err(renamed);
                    }
                    self.recovered.push(renamed);
                    if let Some(path) = self.names.declaration_key(self.module, &replacement)
                        && let Some(id) = self.names.function(self.module, &path, ident.span)?
                    {
                        return Ok(id);
                    }
                }
                Err(Diagnostic::of(
                    DiagnosticKind::UnknownFunction,
                    format!("unknown function '{}'", ident.text),
                    ident.span,
                ))
            }
            ExprKind::Field(value, field) => {
                if let Some(path) = self.value_path(callee) {
                    self.names.check_path(self.module, &path, callee.span)?;
                    if let Some(canonical) = self.names.declaration_key(self.module, &path) {
                        let standard = canonical.split_once('.').is_some_and(|(module, _)| {
                            self.names.modules.get(module) == Some(&ModuleOrigin::Std)
                        });
                        let owning = standard
                            .then(|| {
                                BORROWING_APIS
                                    .iter()
                                    .find(|(_, _, owned)| *owned == canonical)
                            })
                            .flatten();
                        let function_name =
                            owning.map_or(canonical.as_ref(), |(value, _, _)| *value);
                        if let Some(id) =
                            self.names
                                .function(self.module, function_name, callee.span)?
                        {
                            return Ok(id);
                        }
                    }
                    if qualified_builtin(&path).is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::TypeArgumentCount,
                            format!("builtin '{path}' takes no explicit '::<...>' arguments"),
                            span,
                        ));
                    }
                    if let Some(module) = self.value_path(value) {
                        let spelled = namespace_display(&module);
                        if let Some(renamed) =
                            self.renamed_std_function(&spelled, field, callee.span)
                        {
                            if !self.recovering {
                                return Err(renamed);
                            }
                            let replacement =
                                format!("{spelled}.{}", renamed.fixes[0].edits[0].text);
                            self.recovered.push(renamed);
                            if let Some(canonical) =
                                self.names.declaration_key(self.module, &replacement)
                                && let Some(id) =
                                    self.names.function(self.module, &canonical, callee.span)?
                            {
                                return Ok(id);
                            }
                            if qualified_builtin(&replacement).is_some() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TypeArgumentCount,
                                    format!(
                                        "builtin '{replacement}' takes no explicit '::<...>' arguments"
                                    ),
                                    span,
                                ));
                            }
                        }
                    }
                    return Err(Diagnostic::of(
                        DiagnosticKind::UnknownFunction,
                        format!("unknown function '{path}'"),
                        callee.span,
                    ));
                }
                Err(Diagnostic::of(
                    DiagnosticKind::CallNonFunction,
                    "'::<...>' applies to a named generic function, as in 'f::<1, true>'",
                    span,
                ))
            }
            _ => Err(Diagnostic::of(
                DiagnosticKind::CallNonFunction,
                "'::<...>' applies to a named generic function, as in 'f::<1, true>'",
                span,
            )),
        }
    }
    #[cold]
    #[inline(never)]
    pub(in crate::check) fn unknown_value(&self, name: &Ident) -> Diagnostic {
        let scope = self.scope_entries();
        let names: Vec<&str> = scope
            .iter()
            .take(8)
            .map(|entry| entry.name.as_str())
            .collect();
        let help = if names.is_empty() {
            "check the spelling, or define the name with 'let' or 'def'".to_owned()
        } else {
            format!(
                "check the spelling, or define the name with 'let' or 'def'; names in scope: {}",
                names.join(", ")
            )
        };
        let unknown = Diagnostic::of(
            DiagnosticKind::UnknownValue,
            format!("unknown value '{}'", name.text),
            name.span,
        )
        .with_help(help)
        .with_scope(scope);
        let unknown = find::with_function_suggestions(
            unknown,
            &name.text,
            name.span,
            &self.value_pool(&name.text),
        );
        match self.names.out_of_scope_value_help(self.module, &name.text) {
            Some(help) => unknown.with_help(help),
            None => match self.names.excluded_cfg_help(self.module, &name.text, false) {
                Some((help, declared)) => {
                    let mut unknown = unknown;
                    unknown.fixes.clear();
                    unknown.with_help(help).related(
                        RelatedRole::DeclaredHere,
                        "declared here",
                        declared,
                    )
                }
                None => unknown,
            },
        }
    }

    /// A case used as a value: a nullary case is a union value, and a case
    /// with a payload is a one-argument constructor function.
    pub(in crate::check) fn case_value(
        &mut self,
        union_id: usize,
        case_id: usize,
    ) -> (TypedExprKind, Type) {
        let arity = self.types.unions[union_id].parameters.len();
        let args: Box<[Type]> = match &self.active_result {
            Some(active) if active.union_id == union_id => active.arguments.clone(),
            _ => (0..arity).map(|_| self.inference.fresh()).collect(),
        };
        let union = Type::Union(union_id, args.clone());
        match self.types.union_payload(union_id, &args, case_id) {
            None => (
                TypedExprKind::Construct {
                    union_id,
                    case_id,
                    payload: None,
                },
                union,
            ),
            Some(payload) => (
                TypedExprKind::CaseConstructor {
                    union_id,
                    case_id,
                    args,
                },
                Type::function(vec![payload], union),
            ),
        }
    }

    /// The dotted path of names that `expression` spells, when its root is
    /// not a local binding.
    pub(in crate::check) fn value_path(&self, expression: &Expr) -> Option<String> {
        let (path, root) = expression_path(expression)?;
        (!self.has_value_binding(&root.text)).then_some(path)
    }

    /// Whether `callee` names `Dyn.of` (A14).
    pub(in crate::check) fn names_dyn_of(&self, callee: &Expr) -> bool {
        matches!(callee.kind, ExprKind::Field(..))
            && self
                .value_path(callee)
                .is_some_and(|path| qualified_builtin(&path) == Some(Builtin::DynOf))
    }

    /// The class constraints of `Dyn.of value` (A14 D9): the expected type is a `dyn` type, and
    /// the value's type implements its classes and markers. A stored dyn value of a type that
    /// dispatches the same classes is the value itself, so it satisfies them through the
    /// generated instances.
    #[inline(never)]
    pub(in crate::check) fn dyn_of(
        &mut self,
        callee: &TypedExpr,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
            unreachable!("Dyn.of is a builtin")
        };
        let value = instance.types[0].clone();
        let dyn_type = match self.inference.resolve(&instance.types[1]) {
            Type::Dyn(dyn_type) => dyn_type,
            Type::Error => return Ok(()),
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::DynOfNeedsExpectedType,
                    "Dyn.of needs an expected dyn type here; annotate the binding, parameter, or field, for example let shape: dyn Shapes.Shape = Dyn.of value",
                    span,
                ));
            }
        };
        for class in &dyn_type.classes {
            self.require(class, value.clone(), span)?;
        }
        if dyn_type.copy {
            self.require("Copy", value.clone(), span)?;
        }
        if dyn_type.send {
            self.require("Send", value, span)?;
        }
        Ok(())
    }

    pub(in crate::check) fn namespace_value(
        &mut self,
        expression: &Expr,
    ) -> Result<Option<(TypedExprKind, Type)>, Diagnostic> {
        let Some(path) = self.value_path(expression) else {
            return Ok(None);
        };
        let span = match &expression.kind {
            ExprKind::Field(_, field) => field.span,
            _ => expression.span,
        };
        // M02, M03: `Class.member`, `Category.member`, `Protocol.member` and `Class.Super.member`
        // name the function that sends the message.
        if let Some((owner_part, member)) = path.rsplit_once('.') {
            if let Some((class_part, "Super")) = owner_part.rsplit_once('.')
                && let Some(export_class) = self.names.objc_class(self.module, class_part, span)
            {
                let short = export_class
                    .rsplit('.')
                    .next()
                    .unwrap_or(export_class.as_str());
                let in_impl = self
                    .names
                    .objc
                    .classes
                    .get(&export_class)
                    .is_some_and(|c| c.export)
                    && self
                        .function
                        .and_then(|fn_id| self.names.objc_impl_classes.get(&fn_id))
                        .is_some_and(|set| set.contains(&export_class));
                if !in_impl {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ObjcSuperOutsideExportClass,
                        format!(
                            "'{short}.Super' can only be used inside a function bound with '= impl' to a member of 'extern class export {short}'"
                        ),
                        expression.span,
                    ));
                }
                if let Some(&id) = self
                    .names
                    .objc_super_sends
                    .get(&(export_class.clone(), member.to_owned()))
                {
                    return Ok(Some(self.function(id, span)?));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcSuperUnknownMember,
                    format!(
                        "base classes of '{}' declare no instance member '{member}'",
                        type_display(&export_class)
                    ),
                    span,
                ));
            }
            if let Some(owner) = self.names.objc_class(self.module, owner_part, span) {
                if member == "Super" {
                    let short = owner.rsplit('.').next().unwrap_or(owner.as_str());
                    let in_impl = self
                        .names
                        .objc
                        .classes
                        .get(&owner)
                        .is_some_and(|c| c.export)
                        && self
                            .function
                            .and_then(|fn_id| self.names.objc_impl_classes.get(&fn_id))
                            .is_some_and(|set| set.contains(&owner));
                    return Err(if !in_impl {
                        Diagnostic::of(
                            DiagnosticKind::ObjcSuperOutsideExportClass,
                            format!(
                                "'{short}.Super' can only be used inside a function bound with '= impl' to a member of 'extern class export {short}'"
                            ),
                            expression.span,
                        )
                    } else {
                        Diagnostic::of(
                            DiagnosticKind::ObjcMethodNotCalled,
                            format!(
                                "'{short}.Super' names base-class methods and must be followed by a member call, as in '{short}.Super.method (ref self)'"
                            ),
                            expression.span,
                        )
                    });
                }
                if self.names.objc.protocols.contains_key(&owner)
                    && let Some((_, proto_member)) = self.names.objc.protocol_member(&owner, member)
                {
                    if proto_member.optional {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcOptionalMemberCalled,
                            format!(
                                "member '{member}' of protocol '{}' is optional and cannot be sent directly",
                                type_display(&owner)
                            ),
                            span,
                        ));
                    }
                    if proto_member.class_method {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcMethodNotCalled,
                            format!(
                                "class member '{member}' of protocol '{}' cannot be sent on the protocol type; send it on a conforming class",
                                type_display(&owner)
                            ),
                            span,
                        ));
                    }
                }
                if let Some(&id) = self.names.objc_sends.get(&(owner, member.to_owned())) {
                    return Ok(Some(self.function(id, span)?));
                }
            }
            if let Some(owner) = self.names.com_interface(self.module, owner_part, span)
                && let Some(&id) = self.names.com_calls.get(&(owner, member.to_owned()))
            {
                return Ok(Some(self.function(id, span)?));
            }
            if let Some(owner) = self.names.newtype_container(self.module, owner_part, span) {
                if self.indexing
                    && let ExprKind::Field(receiver, _) = &expression.kind
                    && let Some(rec_info) = self.names.records.get(&owner)
                {
                    self.name_uses
                        .push((receiver.span, NameTarget::Record(rec_info.id)));
                }
                if let Some(&id) = self.names.newtype_calls.get(&(owner, member.to_owned())) {
                    return Ok(Some(self.function(id, span)?));
                }
            }
            if let Some(owner) = self.names.soa_container(self.module, owner_part, span) {
                if self.indexing
                    && let ExprKind::Field(receiver, _) = &expression.kind
                    && let Some(rec_info) = self.names.records.get(&owner)
                {
                    self.name_uses
                        .push((receiver.span, NameTarget::Record(rec_info.id)));
                }
                if let Some(&id) = self
                    .names
                    .soa_calls
                    .get(&(owner.clone(), member.to_owned()))
                {
                    return Ok(Some(self.function(id, span)?));
                }
                if member == "get"
                    && let Some((fname, fty)) = self.names.soa_noncopy_get.get(&owner)
                {
                    let short = type_display(&owner);
                    let base_short = short.strip_suffix("Soa").unwrap_or(&short);
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        format!(
                            "'{short}.get' requires '{base_short}' to be 'Copy', but field '{fname}' has non-Copy type '{fty}'; borrow the column slice '{short}.{fname}' or use '{short}.pop_mut'"
                        ),
                        span,
                    ));
                }
            }
        }
        self.names.check_path(self.module, &path, span)?;
        if let Some(canonical) = self.names.declaration_key(self.module, &path) {
            let standard = canonical.split_once('.').is_some_and(|(module, _)| {
                self.names.modules.get(module) == Some(&ModuleOrigin::Std)
            });
            let owning = standard
                .then(|| {
                    BORROWING_APIS
                        .iter()
                        .find(|(_, _, owned)| *owned == canonical)
                })
                .flatten();
            let function_name = owning.map_or(canonical.as_ref(), |(value, _, _)| *value);
            if let Some(id) = self.names.function(self.module, function_name, span)? {
                if self.indexing
                    && standard
                    && BORROWING_APIS
                        .iter()
                        .any(|(value, _, owned)| *value == canonical || *owned == canonical)
                {
                    self.name_uses.push((span, NameTarget::Function(id)));
                }
                let read_name = (self.read_conventions && standard && owning.is_none())
                    .then(|| {
                        BORROWING_APIS
                            .iter()
                            .find(|(value, _, _)| *value == canonical)
                            .map(|(_, read, _)| *read)
                    })
                    .flatten();
                if let Some(read_name) = read_name {
                    let read =
                        if let Some(read_id) = self.names.function(self.module, read_name, span)? {
                            Some(self.function(read_id, span)?)
                        } else {
                            qualified_builtin(read_name)
                                .map(|builtin| self.builtin(builtin, expression.span))
                                .transpose()?
                        };
                    if let Some((kind, mut ty)) = read {
                        Self::read_callback_type(&mut ty);
                        return Ok(Some((kind, ty)));
                    }
                }
                return Ok(Some(self.function(id, span)?));
            }
        }
        qualified_builtin(&path)
            .map(|builtin| {
                if self.indexing {
                    self.name_uses
                        .push((expression.span, NameTarget::Builtin(builtin)));
                }
                let spelling = path
                    .strip_prefix(crate::stdlib::NAMESPACE)
                    .and_then(|rest| rest.strip_prefix("::"))
                    .unwrap_or(&path);
                let owning = BORROWING_APIS
                    .iter()
                    .any(|(_, _, owned)| *owned == spelling);
                let read = (self.read_conventions && !owning)
                    .then(|| {
                        BORROWING_APIS
                            .iter()
                            .find(|(value, _, _)| *value == builtin.name())
                            .and_then(|(_, read, _)| qualified_builtin(read))
                    })
                    .flatten();
                let builtin = read.unwrap_or(builtin);
                let borrowed = read.is_some() && builtin != Builtin::VecPushMut;
                let (kind, mut ty) = self.builtin(builtin, expression.span)?;
                if borrowed {
                    Self::read_callback_type(&mut ty);
                }
                if builtin == Builtin::VecPushMut
                    && let Type::Function(parameters, _) = &mut ty
                {
                    std::sync::Arc::make_mut(parameters).conventions =
                        vec![ParameterConvention::Own, ParameterConvention::Mut].into_boxed_slice();
                }
                if builtin == Builtin::ComIid
                    && let Type::Function(parameters, result) = &ty
                    && parameters.as_slice() == [Type::Unit]
                {
                    let result_ty = (**result).clone();
                    let callee = TypedExpr {
                        kind,
                        ty,
                        span: expression.span,
                    };
                    let unit = TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Unit,
                        span: expression.span,
                    };
                    return Ok((TypedExprKind::Call(Box::new(callee), vec![unit]), result_ty));
                }
                Ok((kind, ty))
            })
            .transpose()
    }

    pub(in crate::check) fn read_callback_type(ty: &mut Type) {
        if let Type::Function(parameters, _) = ty
            && let Some(Type::Function(callback, _)) =
                std::sync::Arc::make_mut(parameters).types.first_mut()
        {
            let conventions = callback
                .iter()
                .map(|ty| {
                    if matches!(ty, Type::Reference(_, false)) {
                        ParameterConvention::Read
                    } else {
                        ParameterConvention::Own
                    }
                })
                .collect();
            std::sync::Arc::make_mut(callback).conventions = conventions;
        }
    }

    /// Resolves `Module.Case`, the current module's `Union.Case`, and
    /// `Module.Union.Case`. `None` leaves a path to module functions, class
    /// methods, and field access; a module function precedes a module case
    /// and a case of the current module's union that shares the module's name.
    pub(in crate::check) fn case_reference(
        &self,
        expression: &Expr,
    ) -> Result<Option<(usize, usize)>, Diagnostic> {
        let Some(path) = self.value_path(expression) else {
            return Ok(None);
        };
        let span = expression.span;
        if path.contains('.') && !path.starts_with(KEY_PATH) {
            self.names.check_path(self.module, &path, span)?;
            let function =
                self.names
                    .declaration_key(self.module, &path)
                    .is_some_and(|canonical| {
                        self.names.searchable_path(self.module, &canonical)
                            && self
                                .names
                                .functions
                                .get(canonical.as_ref())
                                .is_some_and(|info| info.visible_from(self.module))
                    });
            if function {
                return Ok(None);
            }
        }
        Ok(self
            .names
            .case_path(self.module, &path, span)?
            .map(|case| (case.info.id, case.case)))
    }

    /// A fully applied case constructor builds its union value directly,
    /// without a call.
    pub(in crate::check) fn parallel_arguments(
        &mut self,
        arguments: &[Expr],
        parameters: &[Type],
    ) -> Result<Vec<TypedExpr>, Diagnostic> {
        let last = arguments.len() - 1;
        let input = self.argument(&arguments[last], &parameters[last])?;
        let mut checked = arguments[..last]
            .iter()
            .zip(&parameters[..last])
            .map(|(argument, parameter)| self.argument(argument, parameter))
            .collect::<Result<Vec<_>, _>>()?;
        checked.push(input);
        Ok(checked)
    }

    pub(in crate::check) fn call_kind(
        callee: TypedExpr,
        mut arguments: Vec<TypedExpr>,
    ) -> TypedExprKind {
        match callee.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin.is_parallel()
                    && arguments.len() == instance.builtin.scheme().parameters.len() =>
            {
                TypedExprKind::Parallel(instance.builtin, arguments)
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::Not && arguments.len() == 1 =>
            {
                TypedExprKind::Unary(UnaryOp::Not, Box::new(arguments.remove(0)))
            }
            TypedExprKind::CaseConstructor {
                union_id, case_id, ..
            } if arguments.len() == 1 => TypedExprKind::Construct {
                union_id,
                case_id,
                payload: arguments.pop().map(Box::new),
            },
            kind => TypedExprKind::Call(Box::new(TypedExpr { kind, ..callee }), arguments),
        }
    }

    /// D23: validates a cross-width or scalar-RHS shift (`x <<< n`, `x >>> n`, `x <<<= n`, `x >>>= n`)
    /// when the same-type path failed.
    pub(in crate::check) fn validate_flexible_shift_types(
        &mut self,
        left_ty: &Type,
        right_ty: &Type,
        left_span: Span,
        right_span: Span,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let left_ty = self.inference.resolve(left_ty);
        let right_ty = self.inference.resolve(right_ty);
        if left_ty.contains_error() || right_ty.contains_error() {
            return Ok(Type::Error);
        }
        match &left_ty {
            Type::Integer(..) => {}
            Type::Simd(vector)
                if matches!(
                    vector.kind,
                    crate::simd::SimdKind::Signed | crate::simd::SimdKind::Unsigned
                ) => {}
            Type::Variable(_) => {
                self.require("Integer", left_ty.clone(), left_span)?;
            }
            Type::Infer(_)
                if self
                    .inference
                    .numeric_default(&left_ty)
                    .is_some_and(|d| d.is_integer()) =>
            {
                self.require("Integer", left_ty.clone(), left_span)?;
            }
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "flexible shift requires an integer or integer SIMD left operand",
                    span,
                ));
            }
        }
        match &right_ty {
            Type::Integer(..) => {}
            Type::Variable(_) => {
                self.require("Integer", right_ty.clone(), right_span)?;
            }
            Type::Infer(_)
                if self
                    .inference
                    .numeric_default(&right_ty)
                    .is_some_and(|d| d.is_integer()) =>
            {
                self.require("Integer", right_ty.clone(), right_span)?;
            }
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "shift count must be an integer",
                    right_span,
                ));
            }
        }
        Ok(left_ty)
    }

    pub(in crate::check) fn binary_type(
        &mut self,
        operator: BinaryOp,
        left: &TypedExpr,
        right: &TypedExpr,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        use BinaryOp::*;
        if left.ty.contains_error() || right.ty.contains_error() {
            return Ok(Type::Error);
        }
        self.same(&right.ty, &left.ty, right.span)?;
        if matches!(operator, And | Or) {
            self.same(&left.ty, &Type::Bool, span)?;
        } else {
            self.require(
                polymorph::binary_class(operator),
                self.inference.resolve(&left.ty),
                span,
            )?;
        }
        Ok(match operator {
            Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual | And | Or => Type::Bool,
            _ => left.ty.clone(),
        })
    }
}

pub(in crate::check) struct PendingArgument<'a> {
    pending: &'a mut Option<PendingHint>,
    callee: &'a TypedExpr,
    result: &'a Type,
    parameter: &'a Type,
    parameters: &'a [Type],
    constraints_from: (usize, usize),
}
