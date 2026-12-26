use super::*;

#[derive(Clone)]
pub(super) struct SpeculativeRecords {
    noncanonical: Vec<Noncanonical>,
    dyn_types: Vec<TypeExpr>,
    aligned_statements: Vec<(usize, usize)>,
    pending_window_borrows: Vec<(Span, bool)>,
    uses_anonymous_unions: bool,
}

#[derive(Clone)]
pub(super) struct MemoExpr {
    result: Result<(Expr, usize, usize, SpeculativeRecords), (Diagnostic, usize)>,
}

struct ParserCheckpoint {
    type_remainder: Option<Token>,
    type_trailing: Option<Token>,
    position: usize,
    previous_end: usize,
    nesting: usize,
    in_routine: bool,
    in_entry_root: bool,
    ended_inline_body: Option<(usize, usize)>,
    stop_at_arm: bool,
    stop_at_arrow: bool,
    pattern_type_arrow: bool,
    type_offside: Option<usize>,
    extern_signature: bool,
    probing_own: bool,
    slice_context: Option<bool>,
    stop_at_slice_dotdot: bool,
    region_suffix: bool,
    in_handler: bool,
    exception_arms: bool,
    uses_anonymous_unions: bool,
    contract_site: Option<usize>,
    method_body: bool,
    site_lambdas: usize,
    in_ensures: bool,
    noncanonical: Vec<Noncanonical>,
    noncanonical_replace: usize,
    dyn_types: Vec<TypeExpr>,
    aligned_statements: Vec<(usize, usize)>,
    pending_window_borrows: Vec<(Span, bool)>,
    pipe_topics_len: usize,
    site_contracts: Vec<ContractClause>,
    pending_statement: Option<ComputationStatement>,
}

#[derive(Clone, Copy)]
enum SpeculativeExprKind {
    Group,
    Collection,
    RecordOrComputation,
}

fn is_active_value_pattern(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Binding(_) | PatternKind::Literal(_) | PatternKind::Argument(..) => true,
        PatternKind::Tuple(elements) => elements.iter().all(is_active_value_pattern),
        _ => false,
    }
}

impl Parser<'_> {
    pub(super) fn function_name(&mut self) -> Result<Ident, Diagnostic> {
        self.last_active_pattern = None;
        if !self.eat(&TokenKind::LeftParen) {
            return self.member_ident();
        }
        self.expect(&TokenKind::Pipe, "'|' before an active pattern name")?;
        let mut cases = Vec::new();
        let partial = loop {
            let case = self.ident()?;
            if !case.text.as_bytes()[0].is_ascii_uppercase() {
                return Err(Diagnostic::of(
                    DiagnosticKind::ActivePatternCaseName,
                    "an active pattern case starts with an uppercase letter",
                    case.span,
                ));
            }
            if cases
                .iter()
                .any(|previous: &Ident| previous.text == case.text)
            {
                return Err(duplicate_active_case(&case));
            }
            if cases.len() == MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyActivePatternCases,
                    "too many active pattern cases",
                ));
            }
            cases.push(case);
            self.expect(&TokenKind::Pipe, "'|' after the active pattern case")?;
            if matches!(&self.current().kind, TokenKind::Ident(name) if name == "_") {
                if cases.len() != 1 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::PartialActivePatternCaseCount,
                        "partial active patterns have exactly one case",
                        self.current().span,
                    ));
                }
                self.take();
                self.expect(&TokenKind::Pipe, "'|' after '_'")?;
                break true;
            }
            if self.at(&TokenKind::RightParen) {
                break false;
            }
        };
        self.expect(&TokenKind::RightParen, "')' after active pattern cases")?;
        let function = format!(
            "$active.{}.{}",
            cases
                .iter()
                .map(|case| case.text.as_str())
                .collect::<Vec<_>>()
                .join("."),
            if partial { "partial" } else { "total" }
        );
        let span = cases[0].span;
        let pattern = ActivePattern {
            cases,
            function: function.clone(),
            partial,
        };
        // E32: another declaration of the name, under another `@cfg`, keeps its own pattern.
        self.last_active_pattern = Some(pattern.clone());
        self.active_patterns
            .entry(function.clone())
            .or_insert(pattern);
        Ok(Ident {
            text: function,
            span,
            provenance: Provenance::Generated,
        })
    }

    pub(super) fn implicit_active_union(
        &self,
        mut function: FunctionDecl,
        unions: &mut Vec<UnionDecl>,
    ) -> Result<FunctionDecl, Diagnostic> {
        let Some(active) = self.active_patterns.get(&function.name.text) else {
            return Ok(function);
        };
        // E32: the pattern of this declaration, whose cases are where this one writes them.
        let active = self
            .other_active_patterns
            .iter()
            .find(|other| {
                other.function == active.function && other.cases[0].span == function.name.span
            })
            .unwrap_or(active);
        if active.cases.len() < 2 {
            return Ok(function);
        }
        if !matches!(&function.result.kind, TypeExprKind::Variable(name) if name == "T") {
            return Err(Diagnostic::of(
                DiagnosticKind::MultiCaseActivePatternResultType,
                "multi-case active patterns use the implicit result type 'T, not an explicit union",
                function.result.span,
            ));
        }
        let union_name = Ident {
            text: format!("Active{}$result", active.function.replace('.', "$")),
            span: function.name.span,
            provenance: Provenance::Generated,
        };
        let mut payload_cases = BTreeSet::new();
        function.body.visit(&mut |expression| {
            let callee = match &expression.kind {
                ExprKind::Call(callee, arguments) if !arguments.is_empty() => Some(callee),
                ExprKind::Binary(BinaryOp::Pipe, _, callee) => Some(callee),
                _ => None,
            };
            if let Some(Expr {
                kind: ExprKind::Name(name),
                ..
            }) = callee.map(Box::as_ref)
            {
                if active.cases.iter().any(|case| case.text == name.text) {
                    payload_cases.insert(name.text.clone());
                }
            }
        });
        let parameters: Vec<_> = active
            .cases
            .iter()
            .enumerate()
            .filter(|(_, case)| payload_cases.contains(&case.text))
            .map(|(index, case)| Ident {
                text: format!("$active_payload{index}"),
                span: case.span,
                provenance: Provenance::Generated,
            })
            .collect();
        let arguments: Box<[_]> = parameters
            .iter()
            .map(|parameter| TypeExpr {
                kind: TypeExprKind::Variable(parameter.text.clone()),
                span: parameter.span,
            })
            .collect();
        function.result.kind = if arguments.is_empty() {
            TypeExprKind::Named(union_name.text.clone())
        } else {
            TypeExprKind::Apply(Box::new(union_name.clone()), arguments)
        };
        let mut cases = Vec::new();
        let mut payloads = parameters.iter();
        for case in &active.cases {
            let payload = payload_cases.contains(&case.text).then(|| {
                let parameter = payloads.next().unwrap();
                TypeExpr {
                    kind: TypeExprKind::Variable(parameter.text.clone()),
                    span: case.span,
                }
            });
            let name = Ident {
                text: format!("{}${}", union_name.text, case.text),
                span: case.span,
                provenance: Provenance::Generated,
            };
            cases.push(UnionCaseDecl {
                name,
                payload,
                json: None,
            });
        }
        unions.push(UnionDecl {
            doc: None,
            visibility: function.visibility,
            name: union_name,
            parameters,
            regions: Vec::new(),
            cases,
            derives: Vec::new(),
        });
        Ok(function)
    }

    /// The range after `first` and its first operator `op1` (`..`, `..=` or `..<`). After a
    /// bare `..`, another operator makes the expression between them the step (A22).
    pub(super) fn range_expression(
        &mut self,
        first: Expr,
        op1: Token,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let op1_kind = super::range_op(&op1.kind).expect("range operator checked");
        if matches!(op1_kind, RangeOp::StartOpen | RangeOp::BothOpen)
            && !self.edition.range_family()
        {
            return Err(Diagnostic::of(
                DiagnosticKind::RangeFormNeedsEdition2028,
                format!(
                    "'{}' requires edition 2028",
                    super::range_op_spelling(op1_kind)
                ),
                op1.span,
            )
            .with_help(super::EDITION_2028_RANGE_HELP));
        }
        let next = self.expression_inner(1, allow_record, stop_at_newline)?;
        let (step, finish, op2) = if self.range_operator_ahead() {
            if matches!(op1_kind, RangeOp::StartOpen | RangeOp::BothOpen) {
                let form = super::range_op_spelling(op1_kind);
                return Err(Diagnostic::of(
                    DiagnosticKind::StartOpenRangeWithStep,
                    format!(
                        "'{form}' takes no step; start the range at its first value, as in 'first .. step .. last'"
                    ),
                    op1.span,
                ));
            }
            if op1_kind != RangeOp::Bare {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeTakesOneStep,
                    "a range takes at most one step; write 'start .. step ..= finish'",
                    self.current().span,
                ));
            }
            let op2 = self.take();
            let op2_kind = super::range_op(&op2.kind).expect("range operator checked");
            if matches!(op2_kind, RangeOp::StartOpen | RangeOp::BothOpen) {
                if !self.edition.range_family() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::RangeFormNeedsEdition2028,
                        format!(
                            "'{}' requires edition 2028",
                            super::range_op_spelling(op2_kind)
                        ),
                        op2.span,
                    )
                    .with_help(super::EDITION_2028_RANGE_HELP));
                }
                let form = super::range_op_spelling(op2_kind);
                return Err(Diagnostic::of(
                    DiagnosticKind::StartOpenRangeWithStep,
                    format!(
                        "'{form}' takes no step; start the range at its first value, as in 'first .. step .. last'"
                    ),
                    op2.span,
                ));
            }
            (
                Some(Box::new(next)),
                self.expression_inner(1, allow_record, stop_at_newline)?,
                op2,
            )
        } else {
            (None, next, op1)
        };
        // Only a chain of bare `..` goes on as before (its type check rejects it).
        if self.range_operator_ahead()
            && (op2.kind != TokenKind::DotDot || self.current().kind != TokenKind::DotDot)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::RangeTakesOneStep,
                "a range takes at most one step; write 'start .. step ..= finish'",
                self.current().span,
            ));
        }
        let op = super::range_op(&op2.kind).expect("range operator checked");
        if op == RangeOp::Bare {
            self.record_bare_range(op2.span);
        }
        let ends = RangeEnds {
            start_open: matches!(op, RangeOp::StartOpen | RangeOp::BothOpen),
            end_closed: matches!(op, RangeOp::Bare | RangeOp::Closed | RangeOp::StartOpen),
        };
        let span = first.span.through(finish.span);
        let depth = first
            .depth
            .max(finish.depth)
            .max(step.as_ref().map_or(0, |step| step.depth))
            + 1;
        self.make(
            ExprKind::Range {
                start: Box::new(first),
                step,
                finish: Box::new(finish),
                counted: false,
                descending: false,
                ends,
            },
            span,
            depth,
        )
    }

    /// `$"a{x}b"`: one expression per hole between the interpolation tokens.
    /// Each hole's expression counts toward the nesting limit as in a group.
    pub(super) fn interpolation(&mut self) -> Result<Expr, Diagnostic> {
        let outer = self.enter_delimited();
        let result = self.interpolation_holes();
        self.leave_delimited(outer);
        result
    }

    fn interpolation_holes(&mut self) -> Result<Expr, Diagnostic> {
        let first = self.take();
        let TokenKind::InterpolationStart(piece) = first.kind else {
            unreachable!("an interpolation starts at its first token")
        };
        let mut texts = vec![piece.text];
        let mut holes: Vec<InterpolationHole> = Vec::new();
        let mut depth = 0;
        let last = loop {
            let mut brace = self.tokens[self.position - 1].span;
            brace.start = brace.end - 1;
            if holes.len() == MAX_INTERPOLATION_HOLES {
                return Err(Diagnostic::of(
                    DiagnosticKind::TooManyInterpolationHoles,
                    format!(
                        "an interpolated string has at most {MAX_INTERPOLATION_HOLES} holes; split it into several strings"
                    ),
                    brace,
                ));
            }
            if matches!(
                self.current().kind,
                TokenKind::InterpolationMiddle(_) | TokenKind::InterpolationEnd(_)
            ) {
                let mut span = brace;
                span.end = self.current().span.start + 1;
                return Err(Diagnostic::of(
                    DiagnosticKind::EmptyInterpolationHole,
                    "an interpolation hole needs an expression; write '{{' for a literal brace",
                    span,
                ));
            }
            let value = self.expression(0, true)?;
            depth = depth.max(value.depth);
            if !matches!(
                self.current().kind,
                TokenKind::InterpolationMiddle(_) | TokenKind::InterpolationEnd(_)
            ) {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedInterpolationClose,
                    "expected '}' to close the interpolation hole",
                ));
            }
            let token = self.take();
            let (mut piece, last) = match token.kind {
                TokenKind::InterpolationMiddle(piece) => (piece, false),
                TokenKind::InterpolationEnd(piece) => (piece, true),
                _ => unreachable!("the token kind was checked above"),
            };
            if let Some(spec) = &mut piece.spec {
                spec.span.source = token.span.source;
            }
            holes.push(InterpolationHole {
                value,
                spec: piece.spec,
            });
            texts.push(piece.text);
            if last {
                break token.span;
            }
        };
        let span = first.span.through(last);
        self.make(
            ExprKind::Interpolated(Box::new(Interpolation { texts, holes })),
            span,
            depth + 1,
        )
    }

    pub(super) fn grouped_expression(&mut self) -> Result<Expr, Diagnostic> {
        if !self.pattern_expr_memo.is_empty()
            && let Some(expr) = self.replay_pattern_expr_memo(self.position)
        {
            return expr;
        }
        let start = self.take().span;
        let outer = self.stop_at_arm;
        let outer_arrow = self.stop_at_arrow;
        self.stop_at_arm = false;
        self.stop_at_arrow = false;
        let mut values = self.expressions(TokenKind::RightParen)?;
        self.stop_at_arm = outer;
        self.stop_at_arrow = outer_arrow;
        let span = start.through(self.tokens[self.position - 1].span);
        match values.len() {
            0 => self.make(ExprKind::Unit, span, 1),
            1 => {
                let mut value = values.pop().unwrap();
                value.span = span;
                Ok(value)
            }
            _ => {
                let depth = values.iter().map(|value| value.depth).max().unwrap() + 1;
                self.make(ExprKind::Tuple(values), span, depth)
            }
        }
    }

    pub(super) fn column(&self, span: Span) -> usize {
        let prefix = &self.source[..span.start];
        span.start - prefix.rfind(['\n', '\r']).map_or(0, |index| index + 1)
    }

    pub(super) fn body_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.body_expression_inner(false)
    }

    fn body_expression_inner(&mut self, lambda: bool) -> Result<Expr, Diagnostic> {
        let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
        let header_indent = if self.position > 0 {
            self.line_indent(self.tokens[self.position - 1].span)
        } else {
            0
        };
        let result = (|| {
            // A21: a nested lambda (`\a -> \b ->`) passes the site on to the innermost body.
            if self.contract_site == Some(self.position) && !self.at(&TokenKind::Backslash) {
                self.contract_site = None;
                if self.contract_ahead() {
                    self.site_contracts = self.contract_clauses()?;
                }
            }
            let inline = !self.newline_before_current();
            if self.at(&TokenKind::LeftBrace) && self.brace_is_whole_body_from(header_indent) {
                let body = if lambda {
                    self.expression_inner(0, true, true)
                } else {
                    self.block()
                }?;
                if inline {
                    self.ended_inline_body = Some((self.position, header_indent));
                }
                Ok(body)
            } else if self.newline_before_current() {
                let start = self.position;
                let body = self.layout_block(self.column(self.current().span))?;
                if self.position == start {
                    return Err(self.error_of(
                        DiagnosticKind::ExpectedBodyExpression,
                        "expected a body expression",
                    ));
                }
                Ok(body)
            } else if self.implicit_computation_ahead(Some(self.column(self.current().span))) {
                let body =
                    self.implicit_computation(Some(self.column(self.current().span)), true)?;
                self.ended_inline_body = Some((self.position, header_indent));
                Ok(body)
            } else {
                let body = self.expression_inner(0, true, true)?;
                self.ended_inline_body = Some((self.position, header_indent));
                Ok(body)
            }
        })();
        self.in_entry_root = outer_entry;
        if result.is_ok() {
            self.ended_body = Some(self.position);
        }
        result
    }

    pub(super) fn layout_block(&mut self, indent: usize) -> Result<Expr, Diagnostic> {
        if self.implicit_computation_ahead(Some(indent)) {
            return self.implicit_computation(Some(indent), false);
        }
        self.enter()?;
        let start = self.current().span;
        let mut bindings = Vec::new();
        let mut result: Option<Expr> = None;
        let mut first_statement: Option<Span> = None;
        loop {
            // An `and` that follows a `let rec` binding is its next member, not a top-level `and`.
            let member = result.is_none() && self.continues_group(bindings.last());
            if matches!(
                self.current().kind,
                TokenKind::End
                    | TokenKind::RightBrace
                    | TokenKind::RightParen
                    | TokenKind::RightBracket
                    | TokenKind::RightList
                    | TokenKind::Comma
                    | TokenKind::Else
                    | TokenKind::Elif
                    | TokenKind::Pipe
                    | TokenKind::Def
                    | TokenKind::Fn
                    | TokenKind::Export
                    | TokenKind::Private
                    | TokenKind::Record
                    | TokenKind::Union
                    | TokenKind::Test
                    | TokenKind::Bench
                    | TokenKind::Class
                    | TokenKind::Instance
                    | TokenKind::With
            ) || (self.at(&TokenKind::And) && !member)
                || self.column(self.current().span) < indent
                || (self.in_handler
                    && matches!(&self.current().kind, TokenKind::Ident(name) if name == "finally"))
            {
                break;
            }
            if !member {
                self.check_ended_inline_body()?;
            }
            let stmt_start = self.current().span;
            if let Some(first) = first_statement {
                self.record_aligned_statement(first, stmt_start);
            } else {
                first_statement = Some(stmt_start);
            }
            if let Some(value) = result.take() {
                bindings.push(Binding {
                    name: Ident {
                        text: "_".into(),
                        span: value.span,
                        provenance: Provenance::Generated,
                    },
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(TypeExpr {
                        kind: TypeExprKind::Named("unit".into()),
                        span: value.span,
                    }),
                    value,
                    else_branch: None,
                });
            }
            let checked = self.checked_attribute();
            let member = member || (checked && self.continues_group(bindings.last()));
            if member || self.eat(&TokenKind::Let) {
                let mut binding = self.binding(true, false, member, checked)?;
                if checked {
                    self.wrap_checked_binding(&mut binding)?;
                }
                bindings.push(binding);
            } else if self.use_binding_ahead() {
                self.take();
                let mut binding = self.binding(true, true, false, false)?;
                if checked {
                    self.wrap_checked_binding(&mut binding)?;
                }
                bindings.push(binding);
            } else {
                let mut value = self.expression_inner(0, true, true)?;
                if checked {
                    value = self.checked(value)?;
                }
                if self.eat(&TokenKind::Semicolon) {
                    bindings.push(Binding {
                        name: Ident {
                            text: "_".into(),
                            span: value.span,
                            provenance: Provenance::Generated,
                        },
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: None,
                        value,
                        else_branch: None,
                    });
                } else {
                    result = Some(value);
                    if !self.newline_before_current() {
                        break;
                    }
                }
            }
        }
        let result = result.unwrap_or(self.make(
            ExprKind::Unit,
            Span {
                start: self.previous_end,
                end: self.previous_end,
                source: start.source,
            },
            1,
        )?);
        let depth = bindings
            .iter()
            .map(Binding::depth)
            .max()
            .unwrap_or(0)
            .max(result.depth)
            + 1;
        let span = start.through(result.span);
        self.nesting -= 1;
        self.make(
            ExprKind::Block {
                bindings,
                result: Box::new(result),
            },
            span,
            depth,
        )
    }

    pub(super) fn type_product(&mut self) -> Result<TypeExpr, Diagnostic> {
        let first = self.type_primary()?;
        if !self.eat(&TokenKind::Star) {
            return Ok(first);
        }
        let mut elements = vec![first];
        loop {
            elements.push(self.type_primary()?);
            if elements.len() > MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyTupleElements,
                    "too many tuple elements",
                ));
            }
            if !self.eat(&TokenKind::Star) {
                break;
            }
        }
        let span = elements[0].span.through(elements.last().unwrap().span);
        Ok(TypeExpr {
            kind: TypeExprKind::Tuple(elements),
            span,
        })
    }

    pub(super) fn while_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        if self.eat(&TokenKind::Let) {
            let result = self.while_let(start)?;
            self.nesting -= 1;
            return Ok(result);
        }
        let condition = self.expression(0, false)?;
        self.expect(&TokenKind::Do, "'do' after the while condition")?;
        let body = self.body_expression()?;
        let depth = condition.depth.max(body.depth) + 1;
        let span = start.through(body.span);
        self.nesting -= 1;
        self.make(
            ExprKind::While {
                condition: Box::new(condition),
                body: Box::new(body),
            },
            span,
            depth,
        )
    }

    fn while_let(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let pattern = self.pattern(0)?;
        self.expect(&TokenKind::Equal, "'=' after the 'while let' pattern")?;
        let value = self.expression(0, false)?;
        let guard = if self.eat(&TokenKind::When) {
            Some(self.expression(0, false)?)
        } else {
            None
        };
        let body = if self.eat(&TokenKind::Do) {
            self.body_expression()?
        } else if self.at(&TokenKind::LeftBrace) {
            self.block()?
        } else {
            return Err(self.error_of(
                DiagnosticKind::ExpectedToken,
                "expected 'do' or '{' after the 'while let' condition",
            ));
        };
        let span = start.through(body.span);
        let depth = pattern
            .depth
            .max(value.depth)
            .max(guard.as_ref().map_or(0, |guard| guard.depth))
            .max(body.depth)
            + 1;
        self.make(
            ExprKind::WhileLet(Box::new(WhileLetExpr {
                pattern,
                value,
                guard,
                body,
            })),
            span,
            depth,
        )
    }

    pub(super) fn for_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        let pattern = Box::new(self.pattern(0)?);
        let source = self.for_source(&pattern)?;
        self.expect(&TokenKind::Do, "'do' after the enumerable expression")?;
        let body = self.body_expression()?;
        let span = start.through(body.span);
        let depth = source.depth.max(body.depth).max(pattern.depth) + 1;
        self.nesting -= 1;
        self.make(
            ExprKind::For {
                pattern,
                source: Box::new(source),
                body: Box::new(body),
            },
            span,
            depth,
        )
    }

    pub(super) fn for_source(&mut self, pattern: &Pattern) -> Result<Expr, Diagnostic> {
        if self.eat(&TokenKind::Equal) {
            if !matches!(pattern.kind, PatternKind::Binding(_)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ForLoopNeedsIdentifier,
                    "a for...to loop requires an identifier",
                    pattern.span,
                ));
            }
            let first = self.expression(0, false)?;
            let descending = self.eat(&TokenKind::Downto);
            if !descending {
                self.expect(&TokenKind::To, "'to' or 'downto' after the initial value")?;
            }
            let finish = self.expression(0, false)?;
            let span = first.span.through(finish.span);
            let depth = first.depth.max(finish.depth) + 1;
            self.make(
                ExprKind::Range {
                    start: Box::new(first),
                    step: None,
                    finish: Box::new(finish),
                    counted: true,
                    descending,
                    ends: RangeEnds {
                        start_open: false,
                        end_closed: true,
                    },
                },
                span,
                depth,
            )
        } else {
            self.expect(&TokenKind::In, "'in' or '=' after the loop pattern")?;
            self.expression(0, false)
        }
    }

    pub(super) fn explicit_lambda(&mut self) -> Result<Expr, Diagnostic> {
        let at_site = self.contract_site == Some(self.position);
        self.enter()?;
        let start = self.take().span;
        if self.at(&TokenKind::Match) {
            return self.match_lambda(start, at_site);
        }
        let mut parameters = Vec::new();
        let mut patterns = Vec::new();
        let mut guard = None;
        while !self.eat(&TokenKind::Arrow) {
            if !parameters.is_empty() && self.eat(&TokenKind::When) {
                // `\x when condition -> body` traps when the condition is false.
                let outer_arrow = std::mem::replace(&mut self.stop_at_arrow, true);
                let condition = self.expression_inner(0, true, true);
                self.stop_at_arrow = outer_arrow;
                guard = Some(condition?);
                self.expect(&TokenKind::Arrow, "'->' after the lambda guard")?;
                break;
            }
            let mutable = self.eat(&TokenKind::Mut);
            let pattern = self.pattern(4)?;
            let name = match &pattern.kind {
                PatternKind::Binding(name)
                    if !name.text.as_bytes()[0].is_ascii_uppercase()
                        && !name.text.contains(['.', ':']) =>
                {
                    name.clone()
                }
                _ => {
                    let name = Ident {
                        text: format!("$lambda{}", pattern.span.start),
                        span: pattern.span,
                        provenance: Provenance::Generated,
                    };
                    patterns.push((name.clone(), pattern));
                    name
                }
            };
            parameters.push((name, mutable));
            if parameters.len() > MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyLambdaParameters,
                    "too many lambda parameters",
                ));
            }
        }
        if parameters.is_empty() {
            return Err(self.error_of(
                DiagnosticKind::LambdaWithoutParameters,
                "a lambda requires at least one parameter; use '\\() -> ...' for unit",
            ));
        }
        let outer = self.in_routine;
        self.in_routine = false;
        // A21: the innermost lambda of a function's body holds its contract lines, unless it
        // guards its parameters.
        if at_site && guard.is_none() {
            self.contract_site = Some(self.position);
            self.site_lambdas += 1;
        }
        let mut body = if guard.is_none() && self.at(&TokenKind::Pipe) {
            self.guarded_definition(&parameters)?
        } else {
            self.body_expression_inner(true)?
        };
        self.in_routine = outer;
        if let Some(guard) = guard {
            // The guard sees the destructured names, so it wraps the body inside the patterns.
            let span = guard.span.through(body.span);
            let depth = body.depth.max(guard.depth) + 1;
            let value = self.make(ExprKind::Unit, guard.span, 1)?;
            let pattern = self.make_pattern(PatternKind::Wildcard, guard.span, 1)?;
            body = self.make(
                ExprKind::Match {
                    value: Box::new(value),
                    arms: vec![MatchArm {
                        pattern,
                        guard: Some(guard),
                        body,
                        span,
                    }],
                    origin: MatchOrigin::LambdaDestructuring,
                },
                span,
                depth,
            )?;
        }
        for (name, pattern) in patterns.into_iter().rev() {
            if at_site {
                self.wrap_site_contracts(&name, &pattern)?;
            }
            let value = self.make(ExprKind::Name(name.clone()), name.span, 1)?;
            let span = pattern.span.through(body.span);
            let depth = body.depth.max(pattern.depth) + 1;
            body = self.make(
                ExprKind::Match {
                    value: Box::new(value),
                    arms: vec![MatchArm {
                        pattern,
                        guard: None,
                        body,
                        span,
                    }],
                    origin: MatchOrigin::LambdaDestructuring,
                },
                span,
                depth,
            )?;
        }
        let span = start.through(body.span);
        let depth = body.depth + 1;
        self.nesting -= 1;
        self.make(ExprKind::Lambda(parameters, Box::new(body)), span, depth)
    }

    /// GD03: wraps each contract condition (and each `@old` operand inside it) with
    /// `match ref <param> with | <pattern> -> <expr>`, stripping annotations and replacing unused
    /// or result-shadowed bindings with `_` so contract lines can read destructured parameters
    /// without moving them or introducing unused bindings.
    fn wrap_site_contracts(&mut self, name: &Ident, pattern: &Pattern) -> Result<(), Diagnostic> {
        if self.site_contracts.is_empty() {
            return Ok(());
        }
        let mut bound = Vec::new();
        pattern.bound_names(&mut bound);
        if bound.is_empty() {
            return Ok(());
        }
        let bound_names: BTreeSet<String> = bound.into_iter().map(|ident| ident.text).collect();
        let mut clauses = std::mem::take(&mut self.site_contracts);
        for clause in &mut clauses {
            let shadowed = clause
                .kind
                .is_postcondition()
                .then(|| clause.binder.as_ref().map(|binder| binder.text.as_str()))
                .flatten()
                .filter(|binder| *binder != "_");
            let mut error = None;
            clause.condition.visit_mut(&mut |node| {
                if error.is_some() {
                    return false;
                }
                if let ExprKind::Call(callee, arguments) = &mut node.kind
                    && matches!(&callee.kind, ExprKind::Name(ident) if ident.text == "$old")
                    && arguments.len() == 1
                {
                    if let Err(err) = self.wrap_contract_expr(
                        &mut arguments[0],
                        name,
                        pattern,
                        &bound_names,
                        shadowed,
                        false,
                    ) {
                        error = Some(err);
                    }
                    return false;
                }
                true
            });
            if let Some(err) = error {
                return Err(err);
            }
            self.wrap_contract_expr(
                &mut clause.condition,
                name,
                pattern,
                &bound_names,
                shadowed,
                true,
            )?;
        }
        self.site_contracts = clauses;
        Ok(())
    }

    fn wrap_contract_expr(
        &mut self,
        expr: &mut Expr,
        name: &Ident,
        pattern: &Pattern,
        bound_names: &BTreeSet<String>,
        shadowed: Option<&str>,
        exclude_old: bool,
    ) -> Result<(), Diagnostic> {
        let mut initial_bound = BTreeSet::new();
        if let Some(s) = shadowed {
            initial_bound.insert(s.to_owned());
        }
        let mut used = BTreeSet::new();
        collect_free_contract_names(expr, bound_names, &initial_bound, exclude_old, &mut used);
        if used.is_empty() {
            return Ok(());
        }
        let (cleaned, binds) = clean_contract_pattern(pattern, &used);
        if !binds {
            return Ok(());
        }
        let value = self.make(ExprKind::Name(name.clone()), name.span, 1)?;
        let borrowed = self.make(
            ExprKind::Borrow(Box::new(value), false, Notation::Keyword),
            name.span,
            2,
        )?;
        let span = expr.span;
        let depth = expr.depth.max(cleaned.depth).max(2) + 1;
        let body = std::mem::replace(
            expr,
            Expr {
                kind: ExprKind::Unit,
                span,
                depth: 1,
            },
        );
        *expr = self.make(
            ExprKind::Match {
                value: Box::new(borrowed),
                arms: vec![MatchArm {
                    pattern: cleaned,
                    guard: None,
                    body,
                    span,
                }],
                origin: MatchOrigin::LambdaDestructuring,
            },
            span,
            depth,
        )?;
        Ok(())
    }

    pub(super) fn match_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        let value = self.expression(0, true)?;
        self.expect(&TokenKind::With, "'with' after the matched expression")?;
        let arms = self.match_arms(None)?;
        self.nesting -= 1;
        self.make_match(value, arms, start, MatchOrigin::Explicit)
    }

    /// `\match | p1 -> e1 | p2 -> e2` (B16): sugar for `\<fresh> -> match <fresh> with | ...`.
    fn match_lambda(&mut self, start: Span, at_site: bool) -> Result<Expr, Diagnostic> {
        let match_span = self.take().span;
        if at_site {
            self.contract_site = None;
        }
        let outer = self.in_routine;
        self.in_routine = false;
        let arms = self.match_arms(None);
        self.in_routine = outer;
        let arms = arms?;
        let parameter = Ident {
            text: format!("$case{}", start.start),
            span: start.through(match_span),
            provenance: Provenance::Generated,
        };
        // Empty span at `match` keeps hover/go-to-definition off the synthetic read while
        // giving the formatter `start < value.span.start` so `\` anchors aligned `|` arms.
        let value_span = Span {
            start: match_span.start,
            end: match_span.start,
            source: match_span.source,
        };
        let value = self.make(
            ExprKind::Name(Ident {
                text: parameter.text.clone(),
                span: value_span,
                provenance: Provenance::Generated,
            }),
            value_span,
            1,
        )?;
        let matched = self.make_match(value, arms, start, MatchOrigin::MatchLambda)?;
        let span = matched.span;
        let depth = matched.depth + 1;
        self.nesting -= 1;
        self.make(
            ExprKind::Lambda(vec![(parameter, false)], Box::new(matched)),
            span,
            depth,
        )
    }

    /// Whether `@requires`, `@ensures`, `@refines`, or `@returns` starts at the current token (A21, A60).
    pub(super) fn contract_ahead(&self) -> bool {
        self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name))
                    if matches!(name.as_str(), "requires" | "ensures" | "refines" | "returns")
            )
    }

    fn contract_misplaced(&self, span: Span) -> Diagnostic {
        if self.method_body {
            return Diagnostic::of(
                DiagnosticKind::ContractMisplaced,
                "contract lines are for 'def' functions, not for instance methods or class defaults",
                span,
            )
            .with_help("check the condition in a 'def' function that the method calls");
        }
        Diagnostic::of(
            DiagnosticKind::ContractMisplaced,
            "a contract line must start a function body: write '@requires' and '@ensures' on their own lines right after '=' or '->', before the first statement",
            span,
        )
        .with_help("move the line above the first statement of the function body")
    }

    /// The contract lines that start a function body, each on its own line at one column (A21).
    fn contract_clauses(&mut self) -> Result<Vec<ContractClause>, Diagnostic> {
        let column = self.column(self.current().span);
        let mut clauses = Vec::new();
        while self.contract_ahead() {
            let head = self
                .current()
                .span
                .through(self.tokens[self.position + 1].span);
            if !self.newline_before_current() || self.column(self.current().span) != column {
                return Err(self.contract_misplaced(head));
            }
            if clauses.len() == 32 {
                return Err(Diagnostic::of(
                    DiagnosticKind::ContractLineLimit,
                    "a function takes at most 32 contract lines; split the function",
                    head,
                ));
            }
            clauses.push(self.contract_clause()?);
        }
        if self.at(&TokenKind::LeftBrace) {
            if !self.newline_before_current() || self.column(self.current().span) != column {
                return Err(self.contract_misplaced(self.current().span));
            }
            if let Ok(expr) = self.probe().block()
                && !matches!(expr.kind, ExprKind::RecordUpdate { .. })
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::ContractMisplaced,
                    "contract lines cannot be written before a '{ }' block body",
                    self.current().span,
                )
                .with_help(
                    "remove the braces and write the statements as indented lines, or put the block in parentheses",
                ));
            }
        } else if self.newline_before_current() && self.column(self.current().span) > column {
            return Err(self.contract_misplaced(self.current().span));
        }
        if !self.newline_before_current() || self.column(self.current().span) < column {
            return Err(self.error_of(
                DiagnosticKind::ExpectedBodyExpression,
                "expected a body expression",
            ));
        }
        Ok(clauses)
    }

    /// One `@requires`, `@ensures \r ->`, `@refines`, or `@returns \r ->` line.
    fn contract_clause(&mut self) -> Result<ContractClause, Diagnostic> {
        let at = self.take().span;
        let name = self.take();
        let kind = match &name.kind {
            TokenKind::Ident(text) if text == "ensures" => ContractKind::Ensures,
            TokenKind::Ident(text) if text == "refines" => ContractKind::Refines,
            TokenKind::Ident(text) if text == "returns" => ContractKind::Returns,
            _ => ContractKind::Requires,
        };
        let head = at.through(name.span);
        let binder = if kind.is_postcondition() {
            let attr = kind.name();
            let wrong = |span: Span| {
                Diagnostic::of(
                    DiagnosticKind::ContractResultLambda,
                    format!(
                        "'@{attr}' takes a lambda that names the result: write '@{attr} \\r -> condition'"
                    ),
                    span,
                )
            };
            let next = self.current().span;
            if self.newline_before_current() {
                return Err(wrong(head));
            }
            if !self.eat(&TokenKind::Backslash) {
                return Err(wrong(next));
            }
            let binder = match &self.current().kind {
                TokenKind::Ident(text)
                    if !text.as_bytes()[0].is_ascii_uppercase() && !text.contains(['.', ':']) =>
                {
                    Ident {
                        text: text.clone(),
                        span: self.current().span,
                        provenance: Provenance::User,
                    }
                }
                _ => return Err(wrong(next)),
            };
            self.take();
            if !self.eat(&TokenKind::Arrow) {
                return Err(wrong(next));
            }
            Some(binder)
        } else {
            None
        };
        self.enter()?;
        let outer = std::mem::replace(&mut self.in_ensures, kind == ContractKind::Ensures);
        let condition = self.expression_inner(0, true, true);
        self.in_ensures = outer;
        let condition = condition?;
        self.nesting -= 1;
        // The condition as written, with the space between tokens (continuation lines included)
        // made one space; the text of each token, a string literal's spaces too, is kept.
        let first = self
            .tokens
            .partition_point(|token| token.span.start < condition.span.start);
        let mut text = String::new();
        let mut previous: Option<usize> = None;
        for token in self.tokens[first..]
            .iter()
            .take_while(|token| token.span.end <= condition.span.end)
            .filter(|token| token.span.start < token.span.end)
        {
            if previous.is_some_and(|end| token.span.start > end) {
                text.push(' ');
            }
            text.push_str(&self.source[token.span.start..token.span.end]);
            previous = Some(token.span.end);
        }
        Ok(ContractClause {
            kind,
            binder,
            span: at.through(condition.span),
            condition,
            text,
        })
    }

    /// `@old (expression)` inside an `@ensures` line (A21 Phase 6): the value of the expression
    /// on entry, as a call of the generated name `$old`.
    fn old_expression(&mut self) -> Result<Expr, Diagnostic> {
        let at = self.take().span;
        let name = self.take().span;
        if !self.in_ensures {
            return Err(Diagnostic::of(
                DiagnosticKind::ContractOldMisplaced,
                "'@old' is only valid inside an '@ensures' line",
                at.through(name),
            ));
        }
        if !self.at(&TokenKind::LeftParen) {
            return Err(self.error_of(DiagnosticKind::ExpectedToken, "expected '(' after '@old'"));
        }
        self.enter()?;
        let value = self.primary(true, false)?;
        self.nesting -= 1;
        let callee = self.make(
            ExprKind::Name(Ident {
                text: "$old".into(),
                span: at.through(name),
                provenance: Provenance::Generated,
            }),
            at.through(name),
            1,
        )?;
        let span = at.through(value.span);
        let depth = value.depth + 1;
        self.make(ExprKind::Call(Box::new(callee), vec![value]), span, depth)
    }

    /// `@checked expression`: the attribute covers the whole expression after it.
    #[inline(never)]
    pub(super) fn checked_expression(
        &mut self,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let start = self.current().span;
        if self.contract_ahead() {
            return Err(self.contract_misplaced(start.through(self.tokens[self.position + 1].span)));
        }
        if self.cfg_ahead() {
            return Err(self.misplaced_cfg_here("a statement or expression"));
        }
        if self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "old"
            )
        {
            return self.old_expression();
        }
        if let Some((kind, span)) = self.codegen_attribute()? {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedExpressionAfterAttribute,
                format!(
                    "'{}' applies to the 'def' signature of a top-level function; '@checked' is the only attribute of an expression",
                    kind.display()
                ),
                span,
            ));
        }
        if let Some((kind, span)) = self.effect_attribute_ahead() {
            return Err(Diagnostic::of(
                DiagnosticKind::EffectAttributeMisplaced,
                format!(
                    "'@{}' applies to the 'def' signature of a top-level function",
                    kind.name()
                ),
                span,
            ));
        }
        if !self.checked_attribute() {
            return Err(self.error_of(
                DiagnosticKind::ExpectedExpressionAfterAttribute,
                "expected an expression; '@checked' is the only attribute of an expression",
            ));
        }
        if stop_at_newline && self.newline_before_current() {
            return Err(self.error_of(
                DiagnosticKind::MisplacedCheckedAttribute,
                "'@checked' on its own line applies to the next statement of a body or block",
            ));
        }
        self.enter()?;
        let value = self.expression_inner(0, allow_record, stop_at_newline)?;
        self.nesting -= 1;
        let span = start.through(value.span);
        let depth = value.depth + 1;
        self.make(ExprKind::Checked(Box::new(value)), span, depth)
    }

    /// `try body with | pattern [is Exception] [when guard] -> handler ... [finally cleanup]`.
    /// The body, handlers, and cleanup run IO from `let!`/`do!` directly.
    #[inline(never)]
    pub(super) fn try_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        let indent = self.line_indent(start);
        let outer = self.enter_delimited();
        let outer_handler = std::mem::replace(&mut self.in_handler, false);
        let body = self.body_expression();
        self.leave_delimited(outer);
        let body = Self::direct(body?);
        self.expect(
            &TokenKind::With,
            "'with' and '| pattern -> handler' arms after the try body",
        )?;
        self.in_handler = true;
        self.exception_arms = true;
        let arms = self.match_arms(None);
        self.in_handler = outer_handler;
        let mut arms = arms?;
        for arm in &mut arms {
            let body = std::mem::replace(
                &mut arm.body,
                Expr {
                    kind: ExprKind::Unit,
                    span: arm.span,
                    depth: 1,
                },
            );
            arm.body = Self::direct(body);
        }
        let finally = if matches!(&self.current().kind, TokenKind::Ident(name) if name == "finally")
            && (!self.newline_before_current() || self.column(self.current().span) >= indent)
        {
            self.take();
            Some(Self::direct(self.body_expression()?))
        } else {
            None
        };
        let end = finally
            .as_ref()
            .map_or_else(|| arms.last().unwrap().body.span, |cleanup| cleanup.span);
        let depth = arms
            .iter()
            .map(|arm| {
                arm.pattern
                    .depth
                    .max(arm.body.depth)
                    .max(arm.guard.as_ref().map_or(0, |guard| guard.depth))
            })
            .chain(finally.iter().map(|cleanup| cleanup.depth))
            .max()
            .unwrap_or(0)
            .max(body.depth)
            + 1;
        self.nesting -= 1;
        self.make(
            ExprKind::Try(Box::new(TryExpr {
                body,
                arms,
                finally,
            })),
            start.through(end),
            depth,
        )
    }

    /// Marks an implicit computation body to run its IO binds directly.
    fn direct(mut body: Expr) -> Expr {
        if let ExprKind::Computation(builder, _) = &mut body.kind
            && builder.text == "$implicit"
        {
            builder.text = "$implicit.root.$direct".into();
        }
        body
    }

    /// The column of the first token on the line that holds `span`.
    pub(super) fn line_indent(&self, span: Span) -> usize {
        let line = self.source[..span.start]
            .rfind(['\n', '\r'])
            .map_or(0, |index| index + 1);
        self.source[line..span.start]
            .chars()
            .take_while(|character| *character == ' ' || *character == '\t')
            .count()
    }

    /// GC38: records `(later, first)` when both block statements start lines and `later` is
    /// indented deeper than `first`, so the formatter aligns `later` with `first`.
    pub(super) fn record_aligned_statement(&mut self, first: Span, later: Span) {
        let at_line_start = |offset: usize| -> Option<usize> {
            let line = self.source[..offset]
                .rfind(['\n', '\r'])
                .map_or(0, |index| index + 1);
            let prefix = self.source[line..offset]
                .strip_prefix('\u{feff}')
                .unwrap_or(&self.source[line..offset]);
            prefix
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c'))
                .then_some(prefix.len())
        };
        if let (Some(first_col), Some(later_col)) =
            (at_line_start(first.start), at_line_start(later.start))
            && later_col > first_col
        {
            self.aligned_statements.push((later.start, first.start));
        }
    }

    /// `pattern is Kind` in a handler arm matches an exception of that kind:
    /// `{ kind = Kind } & pattern`.
    #[inline(never)]
    fn exception_pattern(&mut self, pattern: Pattern) -> Result<Pattern, Diagnostic> {
        let start = self.take().span;
        let kind = self.qualified_ident()?;
        let span = pattern.span.through(kind.span);
        let field = Ident {
            text: "kind".into(),
            span: start,
            provenance: Provenance::Generated,
        };
        let case = Pattern {
            kind: PatternKind::Binding(kind),
            span,
            depth: 1,
        };
        let test = Pattern {
            kind: PatternKind::Record(
                None,
                vec![RecordPatternField {
                    name: field,
                    pattern: case,
                    shorthand: false,
                }],
            ),
            span,
            depth: 2,
        };
        let depth = pattern.depth.max(test.depth) + 1;
        Ok(Pattern {
            kind: PatternKind::And(Box::new(test), Box::new(pattern)),
            span,
            depth,
        })
    }

    pub(super) fn guarded_definition(
        &mut self,
        parameters: &[(Ident, bool)],
    ) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.current().span;
        let values = parameters
            .iter()
            .map(|(name, _)| self.make(ExprKind::Name(name.clone()), name.span, 1))
            .collect::<Result<Vec<_>, _>>()?;
        let mut value = match values.len() {
            0 => self.make(ExprKind::Unit, start, 1)?,
            1 => values.into_iter().next().unwrap(),
            _ => self.make(ExprKind::Tuple(values), start, 2)?,
        };
        let arms = self.match_arms(Some(parameters))?;
        if arms
            .iter()
            .all(|arm| matches!(arm.pattern.kind, PatternKind::Wildcard))
        {
            value = self.make(ExprKind::Unit, start, 1)?;
        }
        let result = self.make_match(value, arms, start, MatchOrigin::FunctionGuard)?;
        if !matches!(&self.current().kind, TokenKind::Ident(name) if name == "where")
            || !self.newline_before_current()
            || self.column(self.current().span) != self.column(start)
        {
            self.nesting -= 1;
            return Ok(result);
        }
        self.take();
        let indent = self.column(self.current().span);
        if !self.newline_before_current() || indent <= self.column(start) {
            return Err(self.error_of(
                DiagnosticKind::ExpectedWhereBindings,
                "expected indented bindings after 'where'",
            ));
        }
        let mut bindings = Vec::new();
        loop {
            if self.at(&TokenKind::Rec) {
                return Err(self.error_of(DiagnosticKind::RecursiveWhereBinding,
                    "'where' bindings cannot be recursive; define the function with 'let rec' in the body",
                ));
            }
            let bind_start = self.current().span;
            bindings.push(self.binding_value(true, bind_start, BindingHead::Where)?);
            if self.at(&TokenKind::End)
                || !self.newline_before_current()
                || self.column(self.current().span) < indent
            {
                break;
            }
            if self.column(self.current().span) != indent {
                return Err(self.error_of(
                    DiagnosticKind::WhereBindingIndentation,
                    "where bindings must have the same indentation",
                ));
            }
        }
        let span = start.through(bindings.last().unwrap().value.span);
        let depth = bindings
            .iter()
            .map(|binding| binding.value.depth)
            .max()
            .unwrap()
            .max(result.depth)
            + 1;
        self.nesting -= 1;
        self.make(
            ExprKind::Block {
                bindings,
                result: Box::new(result),
            },
            span,
            depth,
        )
    }

    fn make_match(
        &self,
        value: Expr,
        arms: Vec<MatchArm>,
        start: Span,
        origin: MatchOrigin,
    ) -> Result<Expr, Diagnostic> {
        let span = start.through(arms.last().unwrap().body.span);
        let depth = arms
            .iter()
            .map(|arm| {
                arm.pattern
                    .depth
                    .max(arm.body.depth)
                    .max(arm.guard.as_ref().map_or(0, |guard| guard.depth))
            })
            .max()
            .unwrap()
            .max(value.depth)
            + 1;
        self.make(
            ExprKind::Match {
                value: Box::new(value),
                arms,
                origin,
            },
            span,
            depth,
        )
    }

    /// `select | head [when guard] -> body ...` (TZ04): the arms line up as a match's do.
    pub(super) fn select_expression(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        let arms = self.select_arms()?;
        self.nesting -= 1;
        let span = start.through(arms.last().map_or(start, |arm| arm.span));
        let depth = arms
            .iter()
            .flat_map(|arm| arm.expressions())
            .map(|expression| expression.depth)
            .max()
            .unwrap_or(0)
            + 1;
        self.make(ExprKind::Select(arms), span, depth)
    }

    fn select_arms(&mut self) -> Result<Vec<SelectArm>, Diagnostic> {
        let outer_arm = self.stop_at_arm;
        let outer_arrow = self.stop_at_arrow;
        let column = self.column(self.current().span);
        let mut arms: Vec<SelectArm> = Vec::new();
        while self.at(&TokenKind::Pipe)
            && (!self.newline_before_current() || self.column(self.current().span) == column)
        {
            self.take();
            // The arm starts at its head word, which the formatter aligns the arms by.
            let start = self.current().span;
            self.stop_at_arm = true;
            self.stop_at_arrow = true;
            let word = match &self.current().kind {
                TokenKind::Ident(word) => word.clone(),
                _ => String::new(),
            };
            let head = match word.as_str() {
                "recv" => {
                    self.take();
                    let name = self.ident()?;
                    if !matches!(&self.current().kind, TokenKind::Ident(word) if word == "from") {
                        return Err(self.error_of(
                            DiagnosticKind::SelectArmExpected,
                            "expected 'from' and the channel after 'recv NAME'",
                        ));
                    }
                    self.take();
                    let channel = self.expression_inner(0, true, true)?;
                    SelectHead::Recv {
                        name,
                        channel: Box::new(channel),
                    }
                }
                "send" => {
                    self.take();
                    let value = self.expression_inner(0, true, true)?;
                    self.expect(&TokenKind::To, "'to' and the channel after 'send VALUE'")?;
                    let channel = self.expression_inner(0, true, true)?;
                    SelectHead::Send {
                        value: Box::new(value),
                        channel: Box::new(channel),
                    }
                }
                "default" => {
                    if arms
                        .iter()
                        .any(|arm| matches!(arm.head, SelectHead::Default))
                    {
                        return Err(self.error_of(
                            DiagnosticKind::SelectDefaultRepeated,
                            "a select has at most one 'default' arm",
                        ));
                    }
                    self.take();
                    SelectHead::Default
                }
                _ => {
                    return Err(self.error_of(
                        DiagnosticKind::SelectArmExpected,
                        "a select arm starts with 'recv NAME from CHANNEL', 'send VALUE to CHANNEL', or 'default'",
                    ));
                }
            };
            let guard = if self.at(&TokenKind::When) && matches!(head, SelectHead::Default) {
                return Err(self.error_of(
                    DiagnosticKind::SelectArmExpected,
                    "a 'default' arm takes no 'when' guard",
                ));
            } else if self.eat(&TokenKind::When) {
                Some(self.expression_inner(0, true, true)?)
            } else {
                None
            };
            self.expect(
                &TokenKind::Arrow,
                "'->' after the select arm and optional guard",
            )?;
            self.stop_at_arrow = false;
            let body = self.body_expression()?;
            let span = start.through(body.span);
            arms.push(SelectArm {
                head,
                guard,
                body,
                span,
            });
        }
        self.stop_at_arm = outer_arm;
        self.stop_at_arrow = outer_arrow;
        if arms.len() > 65_535 {
            return Err(Diagnostic::of(
                DiagnosticKind::SelectArmLimit,
                "a select has at most 65,535 arms; split it",
                arms[0].span,
            ));
        }
        Ok(arms)
    }

    fn match_arms(
        &mut self,
        function_parameters: Option<&[(Ident, bool)]>,
    ) -> Result<Vec<MatchArm>, Diagnostic> {
        let outer_arm = self.stop_at_arm;
        let outer_arrow = self.stop_at_arrow;
        // Only the arms of this `try` take `is`; matches inside the handlers do not.
        let exception_arms = std::mem::take(&mut self.exception_arms);
        let column = self.column(self.current().span);
        let mut arms = Vec::new();
        while self.at(&TokenKind::Pipe)
            && (!self.newline_before_current() || self.column(self.current().span) == column)
        {
            let start = self.take().span;
            self.stop_at_arm = true;
            self.stop_at_arrow = true;
            let (pattern, mut guard) = if function_parameters.is_some() {
                self.function_guard_arm(start)?
            } else {
                let pattern = self.pattern(0)?;
                if exception_arms
                    && matches!(&self.current().kind, TokenKind::Ident(name) if name == "is")
                {
                    (self.exception_pattern(pattern)?, None)
                } else {
                    (pattern, None)
                }
            };
            if self.eat(&TokenKind::When) {
                let condition = self.expression_inner(0, true, true)?;
                guard = Some(if let Some(first) = guard {
                    let span = first.span.through(condition.span);
                    let depth = first.depth.max(condition.depth) + 1;
                    self.make(
                        ExprKind::Binary(BinaryOp::And, Box::new(first), Box::new(condition)),
                        span,
                        depth,
                    )?
                } else {
                    condition
                });
            }
            self.expect(
                &TokenKind::Arrow,
                "'->' after the pattern and optional guard",
            )?;
            self.stop_at_arrow = false;
            let body = self.body_expression()?;
            let span = start.through(body.span);
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span,
            });
        }
        self.stop_at_arm = outer_arm;
        self.stop_at_arrow = outer_arrow;
        if arms.is_empty() {
            return Err(self.error_of(
                DiagnosticKind::MatchWithoutArms,
                "expected at least one '| pattern -> expression' arm",
            ));
        }
        Ok(arms)
    }

    fn is_guard_condition_pattern(pattern: &Pattern) -> bool {
        match &pattern.kind {
            PatternKind::Binding(name) => {
                name.text.contains(['.', ':'])
                    && name.text.rsplit(['.', ':']).next().is_some_and(|last| {
                        last.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    })
            }
            PatternKind::Argument(_, None) => true,
            _ => false,
        }
    }

    /// Reads one function-guard arm by attempting `pattern(0)` on a checkpoint first; if it reads
    /// a valid pattern ending at `->` or `when` (except a lowercase-ending qualified name such as
    /// `s.ready`, or a top-level expression-only group such as `(is_big n)`), keep the pattern.
    /// Otherwise parse the arm as a boolean condition, keeping `pattern_expr_memo` warm so nested
    /// `(match ...)` forms are not re-parsed (GC27).
    fn function_guard_arm(&mut self, start: Span) -> Result<(Pattern, Option<Expr>), Diagnostic> {
        self.speculative_pattern_depth += 1;
        let result = self.function_guard_arm_inner(start);
        self.speculative_pattern_depth -= 1;
        if self.speculative_pattern_depth == 0 {
            self.pattern_expr_memo.clear();
        }
        result
    }

    fn function_guard_arm_inner(
        &mut self,
        start: Span,
    ) -> Result<(Pattern, Option<Expr>), Diagnostic> {
        let checkpoint = self.take_checkpoint();
        let pat_result = self.pattern(0);
        let pat_err = match pat_result {
            Ok(pattern)
                if matches!(self.current().kind, TokenKind::Arrow | TokenKind::When)
                    && !Self::is_guard_condition_pattern(&pattern) =>
            {
                let records = self.take_records();
                self.restore_records(checkpoint);
                self.apply_records(records, false);
                return Ok((pattern, None));
            }
            Ok(_) => {
                let _ = self.take_records();
                None
            }
            Err(error) => {
                let _ = self.take_records();
                Some((error, self.position))
            }
        };
        self.reset_to_checkpoint(&checkpoint);
        match self.expression_inner(0, true, true) {
            Ok(condition) => {
                let records = self.take_records();
                self.restore_records(checkpoint);
                self.apply_records(records, false);
                Ok((
                    Pattern {
                        kind: PatternKind::Wildcard,
                        span: start,
                        depth: 1,
                    },
                    Some(condition),
                ))
            }
            Err(expr_err) => {
                let expr_pos = self.position;
                self.restore_checkpoint(checkpoint);
                Err(match pat_err {
                    Some((pat_err, pat_pos)) if pat_pos > expr_pos => pat_err,
                    _ => expr_err,
                })
            }
        }
    }

    /// Whether the tokens at `index` are `:` and `?` written together, which start a type test
    /// `:? T` (A24). Apart, `: ?` is no type test.
    pub(super) fn type_test_at(&self, index: usize) -> bool {
        match (self.tokens.get(index), self.tokens.get(index + 1)) {
            (Some(colon), Some(question)) => {
                colon.kind == TokenKind::Colon
                    && question.kind == TokenKind::Question
                    && colon.span.end == question.span.start
            }
            _ => false,
        }
    }

    pub(super) fn make_pattern(
        &self,
        kind: PatternKind,
        span: Span,
        depth: usize,
    ) -> Result<Pattern, Diagnostic> {
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::PatternNestingTooDeep,
                "pattern nesting exceeds the compiler limit",
                span,
            ));
        }
        Ok(Pattern { kind, span, depth })
    }

    pub(super) fn pattern(&mut self, minimum: u8) -> Result<Pattern, Diagnostic> {
        self.enter()?;
        let mut left = self.pattern_atom()?;
        loop {
            let precedence = match self.current().kind {
                TokenKind::As | TokenKind::Colon => 0,
                TokenKind::Pipe => 1,
                TokenKind::Ampersand => 2,
                TokenKind::DoubleColon => 3,
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            let token = self.take();
            left = self.pattern_suffix(left, token.kind, precedence)?;
        }
        self.nesting -= 1;
        Ok(left)
    }

    fn pattern_suffix(
        &mut self,
        left: Pattern,
        token: TokenKind,
        precedence: u8,
    ) -> Result<Pattern, Diagnostic> {
        if token == TokenKind::As {
            let name = self.ident()?;
            let span = left.span.through(name.span);
            let depth = left.depth + 1;
            self.make_pattern(PatternKind::As(Box::new(left), name), span, depth)
        } else if token == TokenKind::Colon {
            let ty = if self.pattern_type_arrow {
                self.type_expr()?
            } else {
                self.type_product()?
            };
            let span = left.span.through(ty.span);
            let depth = left.depth + 1;
            self.make_pattern(PatternKind::Annotated(Box::new(left), ty), span, depth)
        } else {
            let right = self.pattern(if precedence == 3 { 3 } else { precedence + 1 })?;
            let span = left.span.through(right.span);
            let depth = left.depth.max(right.depth) + 1;
            let kind = match token {
                TokenKind::Pipe => PatternKind::Or(Box::new(left), Box::new(right)),
                TokenKind::Ampersand => PatternKind::And(Box::new(left), Box::new(right)),
                _ => PatternKind::Cons(Box::new(left), Box::new(right)),
            };
            self.make_pattern(kind, span, depth)
        }
    }

    fn pattern_atom(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.current().span;
        let (kind, depth) = match &self.current().kind {
            TokenKind::Ident(_) => return self.named_pattern(),
            TokenKind::LeftBrace => return self.record_pattern(None),
            TokenKind::LeftParen => return self.grouped_pattern(false),
            TokenKind::LeftBracket | TokenKind::LeftList => return self.collection_pattern(),
            TokenKind::Minus => {
                self.take();
                if !is_number_token(&self.current().kind) {
                    return Err(self.error_of(
                        DiagnosticKind::NegativePatternNeedsNumber,
                        "a negative pattern requires a numeric literal",
                    ));
                }
                let value = self.literal()?;
                let span = start.through(value.span);
                let value =
                    self.make(ExprKind::Unary(UnaryOp::Negate, Box::new(value)), span, 2)?;
                (PatternKind::Literal(Box::new(value)), 1)
            }
            TokenKind::True | TokenKind::False => {
                let value = self.take().kind == TokenKind::True;
                (
                    PatternKind::Literal(Box::new(self.make(ExprKind::Bool(value), start, 1)?)),
                    1,
                )
            }
            TokenKind::Integer(_)
            | TokenKind::BigInteger(_)
            | TokenKind::Float(_)
            | TokenKind::String(_)
            | TokenKind::ByteString(_)
            | TokenKind::Char(_)
            | TokenKind::Utf8Char(_) => (PatternKind::Literal(Box::new(self.literal()?)), 1),
            TokenKind::Colon if self.type_test_at(self.position) => {
                return self.type_test_pattern();
            }
            _ => return Err(self.error_of(DiagnosticKind::ExpectedPattern, "expected a pattern")),
        };
        let span = start.through(self.tokens[self.position - 1].span);
        self.make_pattern(kind, span, depth)
    }

    /// `:? T` or `:? T as x` (A24). The type is a `type_product`, so a function type or an anonymous
    /// union needs parentheses; the span starts at the `:`, where the formatter keys its spacing.
    #[inline(never)]
    fn type_test_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.take().span;
        self.take();
        let ty = self.type_product()?;
        let binder = if self.eat(&TokenKind::As) {
            Some(self.ident()?)
        } else {
            None
        };
        self.uses_anonymous_unions = true;
        let end = binder.as_ref().map_or(ty.span, |binder| binder.span);
        let span = start.through(end);
        self.make_pattern(PatternKind::TypeTest(Box::new(ty), binder, span), span, 1)
    }

    fn named_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let name = self.qualified_path(18)?;
        if name.text == "null" {
            return Err(Diagnostic::of(
                DiagnosticKind::NullPattern,
                "Tsuzuri has no null values; null patterns are not supported",
                name.span,
            ));
        }
        if self.at(&TokenKind::LeftBrace) {
            return self.record_pattern(Some(name));
        }
        if name.text.rsplit(['.', ':']).next().unwrap().as_bytes()[0].is_ascii_uppercase() {
            let mut arguments = Vec::new();
            while !self.newline_before_current()
                && matches!(
                    self.current().kind,
                    TokenKind::Ident(_)
                        | TokenKind::LeftParen
                        | TokenKind::LeftBracket
                        | TokenKind::LeftList
                        | TokenKind::Integer(_)
                        | TokenKind::BigInteger(_)
                        | TokenKind::Float(_)
                        | TokenKind::String(_)
                        | TokenKind::ByteString(_)
                        | TokenKind::Char(_)
                        | TokenKind::Utf8Char(_)
                        | TokenKind::True
                        | TokenKind::False
                        | TokenKind::Minus
                )
            {
                arguments.push(self.named_pattern_argument()?);
            }
            if !arguments.is_empty() {
                let span = name.span.through(arguments.last().unwrap().span);
                let depth = arguments
                    .iter()
                    .map(|argument| argument.depth)
                    .max()
                    .unwrap()
                    + 1;
                return self.make_pattern(PatternKind::Apply(name, arguments), span, depth);
            }
        }
        let span = name.span;
        let kind = if name.text == "_" || name.text == "otherwise" {
            PatternKind::Wildcard
        } else {
            PatternKind::Binding(name)
        };
        self.make_pattern(kind, span, 1)
    }

    fn named_pattern_argument(&mut self) -> Result<Pattern, Diagnostic> {
        self.enter()?;
        let result = match &self.current().kind {
            TokenKind::LeftParen => self.grouped_pattern(true),
            TokenKind::LeftBracket | TokenKind::LeftList => self.collection_or_expr_pattern(),
            TokenKind::Ident(_) if self.record_or_computation_ahead() => {
                self.record_or_expr_pattern()
            }
            _ => self.pattern_atom(),
        };
        if result.is_ok() {
            self.nesting -= 1;
        }
        result
    }

    fn record_or_computation_ahead(&self) -> bool {
        let mut index = self.position;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Ident(_))
        ) {
            return false;
        }
        index += 1;
        let mut segments = 1usize;
        while segments < 18 {
            if matches!(
                self.tokens.get(index).map(|token| &token.kind),
                Some(TokenKind::PathSep | TokenKind::Dot)
            ) && matches!(
                self.tokens.get(index + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(_))
            ) {
                index += 2;
                segments += 1;
            } else {
                break;
            }
        }
        matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LeftBrace)
        )
    }

    fn grouped_pattern(&mut self, as_argument: bool) -> Result<Pattern, Diagnostic> {
        let start_pos = self.position;
        if self
            .tokens
            .get(start_pos + 1)
            .is_some_and(|token| token.kind == TokenKind::RightParen)
        {
            let start = self.take().span;
            let end = self.take().span;
            let span = start.through(end);
            let value = self.make(ExprKind::Unit, span, 1)?;
            return self.make_pattern(PatternKind::Literal(Box::new(value)), span, 1);
        }
        self.dual_pattern(
            start_pos,
            as_argument,
            SpeculativeExprKind::Group,
            |parser| {
                let start = parser.take().span;
                parser.grouped_pattern_body(start)
            },
        )
    }

    fn grouped_pattern_body(&mut self, start: Span) -> Result<Pattern, Diagnostic> {
        let outer_type_arrow = std::mem::replace(&mut self.pattern_type_arrow, true);
        let result = (|| {
            let mut first = self.pattern(0)?;
            if !self.eat(&TokenKind::Comma) {
                let end = self.expect(&TokenKind::RightParen, "')' after the pattern")?;
                // A type test keeps its own extent in its kind, where the checker reports what is
                // wrong with the test (A25, review rounds 1 and 3).
                first.span = start.through(end.span);
                return Ok(first);
            }
            let mut values = vec![first];
            loop {
                values.push(self.pattern(0)?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let end = self.expect(&TokenKind::RightParen, "')' after the tuple pattern")?;
            let depth = values.iter().map(|value| value.depth).max().unwrap() + 1;
            self.make_pattern(PatternKind::Tuple(values), start.through(end.span), depth)
        })();
        self.pattern_type_arrow = outer_type_arrow;
        result
    }

    fn collection_or_expr_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        self.dual_pattern(
            self.position,
            true,
            SpeculativeExprKind::Collection,
            Self::collection_pattern,
        )
    }

    fn record_or_expr_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        self.dual_pattern(
            self.position,
            true,
            SpeculativeExprKind::RecordOrComputation,
            Self::named_pattern,
        )
    }

    fn dual_pattern(
        &mut self,
        start_pos: usize,
        as_argument: bool,
        expr_kind: SpeculativeExprKind,
        parse_pattern: impl FnOnce(&mut Self) -> Result<Pattern, Diagnostic>,
    ) -> Result<Pattern, Diagnostic> {
        self.speculative_pattern_depth += 1;
        let result = self.dual_pattern_inner(start_pos, as_argument, expr_kind, parse_pattern);
        self.speculative_pattern_depth -= 1;
        if self.speculative_pattern_depth == 0 {
            self.pattern_expr_memo.clear();
        }
        result
    }

    fn dual_pattern_inner(
        &mut self,
        start_pos: usize,
        as_argument: bool,
        expr_kind: SpeculativeExprKind,
        parse_pattern: impl FnOnce(&mut Self) -> Result<Pattern, Diagnostic>,
    ) -> Result<Pattern, Diagnostic> {
        let checkpoint = self.take_checkpoint();
        let pat_result = parse_pattern(self);
        if let Ok(pat) = pat_result {
            if !as_argument || is_active_value_pattern(&pat) {
                let pat_records = self.take_records();
                self.restore_records(checkpoint);
                self.apply_records(pat_records, false);
                return Ok(pat);
            }
            let pat_pos = self.position;
            let pat_prev = self.previous_end;
            let pat_records = self.take_records();
            self.reset_to_checkpoint(&checkpoint);
            let expr_outcome = self.parse_speculative_expr(start_pos, expr_kind);
            self.restore_checkpoint(checkpoint);
            self.position = pat_pos;
            self.previous_end = pat_prev;
            self.apply_records(pat_records, false);
            return match expr_outcome {
                Ok((expr, expr_pos, _, expr_records)) if expr_pos == pat_pos => {
                    self.apply_records(expr_records, true);
                    let span = pat.span;
                    let depth = expr.depth.max(pat.depth);
                    self.make_pattern(
                        PatternKind::Argument(Box::new(expr), Some(Box::new(pat))),
                        span,
                        depth,
                    )
                }
                _ => Ok(pat),
            };
        }
        let pat_err = pat_result.unwrap_err();
        let pat_fail_pos = self.position;
        let _ = self.take_records();
        self.reset_to_checkpoint(&checkpoint);
        let expr_outcome = self.parse_speculative_expr(start_pos, expr_kind);
        self.restore_checkpoint(checkpoint);
        match expr_outcome {
            Ok((expr, expr_pos, expr_prev, expr_records)) => {
                self.position = expr_pos;
                self.previous_end = expr_prev;
                self.apply_records(expr_records, false);
                let span = expr.span;
                let depth = expr.depth + 1;
                self.make_pattern(PatternKind::Argument(Box::new(expr), None), span, depth)
            }
            Err((expr_err, expr_fail_pos)) => Err(if pat_fail_pos > expr_fail_pos {
                pat_err
            } else {
                expr_err
            }),
        }
    }

    fn parse_speculative_expr(
        &mut self,
        start_pos: usize,
        expr_kind: SpeculativeExprKind,
    ) -> Result<(Expr, usize, usize, SpeculativeRecords), (Diagnostic, usize)> {
        if let Some(entry) = self.pattern_expr_memo.get(&start_pos) {
            return entry.result.clone();
        }
        #[cfg(test)]
        crate::parser::note_speculative_expr_parse();
        let parsed = match expr_kind {
            SpeculativeExprKind::Group => {
                let outer = self.enter_delimited();
                let res = self.grouped_expression();
                self.leave_delimited(outer);
                res
            }
            SpeculativeExprKind::Collection => self.collection_literal(),
            SpeculativeExprKind::RecordOrComputation => self.identifier_expression(true, false),
        };
        let records = self.take_records();
        let outcome = match parsed {
            Ok(expr) => Ok((expr, self.position, self.previous_end, records)),
            Err(error) => Err((error, self.position)),
        };
        self.pattern_expr_memo.insert(
            start_pos,
            MemoExpr {
                result: outcome.clone(),
            },
        );
        outcome
    }

    pub(super) fn replay_pattern_expr_memo(
        &mut self,
        start: usize,
    ) -> Option<Result<Expr, Diagnostic>> {
        let entry = self.pattern_expr_memo.get(&start)?.clone();
        Some(match entry.result {
            Ok((expr, position, previous_end, records)) => {
                self.position = position;
                self.previous_end = previous_end;
                self.apply_records(records, false);
                Ok(expr)
            }
            Err((error, position)) => {
                self.position = position;
                Err(error)
            }
        })
    }

    fn take_checkpoint(&mut self) -> ParserCheckpoint {
        let uses_anonymous_unions = self.uses_anonymous_unions;
        self.uses_anonymous_unions = false;
        ParserCheckpoint {
            type_remainder: self.type_remainder.clone(),
            type_trailing: self.type_trailing.clone(),
            position: self.position,
            previous_end: self.previous_end,
            nesting: self.nesting,
            in_routine: self.in_routine,
            in_entry_root: self.in_entry_root,
            ended_inline_body: self.ended_inline_body,
            stop_at_arm: self.stop_at_arm,
            stop_at_arrow: self.stop_at_arrow,
            pattern_type_arrow: self.pattern_type_arrow,
            type_offside: self.type_offside,
            extern_signature: self.extern_signature,
            probing_own: self.probing_own,
            slice_context: self.slice_context,
            stop_at_slice_dotdot: self.stop_at_slice_dotdot,
            region_suffix: self.region_suffix,
            in_handler: self.in_handler,
            exception_arms: self.exception_arms,
            uses_anonymous_unions,
            contract_site: self.contract_site,
            method_body: self.method_body,
            site_lambdas: self.site_lambdas,
            in_ensures: self.in_ensures,
            noncanonical: std::mem::take(&mut self.noncanonical),
            noncanonical_replace: std::mem::replace(&mut self.noncanonical_replace, 0),
            dyn_types: std::mem::take(&mut self.dyn_types),
            aligned_statements: std::mem::take(&mut self.aligned_statements),
            pending_window_borrows: std::mem::take(&mut self.pending_window_borrows),
            pipe_topics_len: self.pipe_topics.len(),
            site_contracts: std::mem::take(&mut self.site_contracts),
            pending_statement: self.pending_statement.take(),
        }
    }

    fn reset_to_checkpoint(&mut self, checkpoint: &ParserCheckpoint) {
        self.type_remainder = checkpoint.type_remainder.clone();
        self.type_trailing = checkpoint.type_trailing.clone();
        self.position = checkpoint.position;
        self.previous_end = checkpoint.previous_end;
        self.nesting = checkpoint.nesting;
        self.in_routine = checkpoint.in_routine;
        self.in_entry_root = checkpoint.in_entry_root;
        self.ended_inline_body = checkpoint.ended_inline_body;
        self.stop_at_arm = checkpoint.stop_at_arm;
        self.stop_at_arrow = checkpoint.stop_at_arrow;
        self.pattern_type_arrow = checkpoint.pattern_type_arrow;
        self.type_offside = checkpoint.type_offside;
        self.extern_signature = checkpoint.extern_signature;
        self.probing_own = checkpoint.probing_own;
        self.slice_context = checkpoint.slice_context;
        self.stop_at_slice_dotdot = checkpoint.stop_at_slice_dotdot;
        self.region_suffix = checkpoint.region_suffix;
        self.in_handler = checkpoint.in_handler;
        self.exception_arms = checkpoint.exception_arms;
        self.uses_anonymous_unions = false;
        self.contract_site = checkpoint.contract_site;
        self.method_body = checkpoint.method_body;
        self.site_lambdas = checkpoint.site_lambdas;
        self.in_ensures = checkpoint.in_ensures;
        self.noncanonical.clear();
        self.noncanonical_replace = 0;
        self.dyn_types.clear();
        self.aligned_statements.clear();
        self.pending_window_borrows.clear();
        self.pipe_topics.truncate(checkpoint.pipe_topics_len);
        self.site_contracts.clear();
        self.pending_statement = None;
    }

    fn restore_records(&mut self, checkpoint: ParserCheckpoint) {
        self.uses_anonymous_unions = checkpoint.uses_anonymous_unions;
        self.noncanonical = checkpoint.noncanonical;
        self.noncanonical_replace = checkpoint.noncanonical_replace;
        self.dyn_types = checkpoint.dyn_types;
        self.aligned_statements = checkpoint.aligned_statements;
        self.pending_window_borrows = checkpoint.pending_window_borrows;
        self.pipe_topics.truncate(checkpoint.pipe_topics_len);
        self.site_contracts = checkpoint.site_contracts;
        self.pending_statement = checkpoint.pending_statement;
    }

    fn restore_checkpoint(&mut self, checkpoint: ParserCheckpoint) {
        self.reset_to_checkpoint(&checkpoint);
        self.restore_records(checkpoint);
    }

    fn take_records(&mut self) -> SpeculativeRecords {
        let uses_anonymous_unions = std::mem::replace(&mut self.uses_anonymous_unions, false);
        SpeculativeRecords {
            noncanonical: std::mem::take(&mut self.noncanonical),
            dyn_types: std::mem::take(&mut self.dyn_types),
            aligned_statements: std::mem::take(&mut self.aligned_statements),
            pending_window_borrows: std::mem::take(&mut self.pending_window_borrows),
            uses_anonymous_unions,
        }
    }

    fn apply_records(&mut self, records: SpeculativeRecords, dedup: bool) {
        self.uses_anonymous_unions |= records.uses_anonymous_unions;
        for item in records.noncanonical {
            if !dedup
                || !self
                    .noncanonical
                    .iter()
                    .any(|existing| existing.span == item.span && existing.kind == item.kind)
            {
                self.push_noncanonical(item);
            }
        }
        for ty in records.dyn_types {
            if !dedup
                || !self
                    .dyn_types
                    .iter()
                    .any(|existing| existing.span == ty.span)
            {
                self.dyn_types.push(ty);
            }
        }
        for pair in records.aligned_statements {
            if !dedup || !self.aligned_statements.contains(&pair) {
                self.aligned_statements.push(pair);
            }
        }
        for borrow in records.pending_window_borrows {
            if !dedup || !self.pending_window_borrows.contains(&borrow) {
                self.pending_window_borrows.push(borrow);
            }
        }
    }

    fn collection_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.take();
        let list = start.kind == TokenKind::LeftList;
        let end = if list {
            TokenKind::RightList
        } else {
            TokenKind::RightBracket
        };
        let mut prefix = Vec::new();
        let mut suffix = Vec::new();
        let mut rest: Option<(Option<Ident>, Span)> = None;
        while !self.at(&end) {
            if self.at(&TokenKind::DotDot) {
                let dotdot_span = self.take().span;
                if list {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedPattern,
                        "'..' rest patterns are only supported in array patterns '[...]'; use 'head :: tail' for lists",
                        dotdot_span,
                    ));
                }
                if rest.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedPattern,
                        "an array pattern can contain at most one '..' rest pattern",
                        dotdot_span,
                    ));
                }
                let binder = if !self.newline_before_current()
                    && matches!(self.current().kind, TokenKind::Ident(_))
                {
                    let ident = self.ident()?;
                    (ident.text != "_").then_some(ident)
                } else if matches!(
                    self.current().kind,
                    TokenKind::Comma | TokenKind::Semicolon | TokenKind::RightBracket
                ) {
                    None
                } else {
                    return Err(self.error_of(
                        DiagnosticKind::ExpectedIdentifier,
                        "expected an identifier, ',', or ']' after '..' in an array pattern",
                    ));
                };
                rest = Some((binder, dotdot_span));
            } else if rest.is_some() {
                suffix.push(self.pattern(0)?);
            } else {
                prefix.push(self.pattern(0)?);
            }
            if !self.eat(&TokenKind::Comma) && !self.eat(&TokenKind::Semicolon) {
                break;
            }
        }
        let end = self.expect(&end, "the end of the collection pattern")?;
        let depth = prefix
            .iter()
            .chain(&suffix)
            .map(|value| value.depth)
            .max()
            .unwrap_or(0)
            + 1;
        let kind = if list {
            PatternKind::List(prefix)
        } else if let Some((rest, dotdot_span)) = rest {
            PatternKind::ArrayRest(Box::new(ArrayRestPattern {
                prefix,
                rest,
                dotdot_span,
                suffix,
            }))
        } else {
            PatternKind::Array(prefix)
        };
        self.make_pattern(kind, start.span.through(end.span), depth)
    }

    fn record_pattern(&mut self, name: Option<Ident>) -> Result<Pattern, Diagnostic> {
        let start = name.as_ref().map_or(self.current().span, |name| name.span);
        self.expect(&TokenKind::LeftBrace, "'{' in the record pattern")?;
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RightBrace) {
            let is_ident = matches!(self.current().kind, TokenKind::Ident(_));
            let field = self.field_ident()?;
            let (pattern, shorthand) = if is_ident
                && matches!(
                    self.current().kind,
                    TokenKind::Comma | TokenKind::Semicolon | TokenKind::RightBrace
                ) {
                let span = field.span;
                (
                    self.make_pattern(PatternKind::Binding(field.clone()), span, 1)?,
                    true,
                )
            } else {
                if !self.eat(&TokenKind::Colon) {
                    self.expect(&TokenKind::Equal, "':' or '=' before a field pattern")?;
                }
                (self.pattern(0)?, false)
            };
            fields.push(RecordPatternField {
                name: field,
                pattern,
                shorthand,
            });
            if !self.eat(&TokenKind::Comma) && !self.eat(&TokenKind::Semicolon) {
                break;
            }
        }
        let end = self.expect(&TokenKind::RightBrace, "'}' after the record pattern")?;
        let depth = fields
            .iter()
            .map(|field| field.pattern.depth)
            .max()
            .unwrap_or(0)
            + 1;
        self.make_pattern(
            PatternKind::Record(name, fields),
            start.through(end.span),
            depth,
        )
    }
}

/// GD03: clones `pattern` for a contract condition, stripping type annotations and turning
/// bindings not in `used` into wildcards. Returns `(pattern, binds_any)`.
fn clean_contract_pattern(pattern: &Pattern, used: &BTreeSet<String>) -> (Pattern, bool) {
    use PatternKind::*;
    let clean_slice = |items: &[Pattern]| -> (Vec<Pattern>, bool) {
        let mut any = false;
        let out = items
            .iter()
            .map(|item| {
                let (cleaned, binds) = clean_contract_pattern(item, used);
                any |= binds;
                cleaned
            })
            .collect();
        (out, any)
    };
    let (kind, binds) = match &pattern.kind {
        Wildcard | Literal(_) | Argument(_, None) => (pattern.kind.clone(), false),
        Argument(value, Some(alternative)) => {
            let (alternative, binds) = clean_contract_pattern(alternative, used);
            (Argument(value.clone(), Some(Box::new(alternative))), binds)
        }
        Binding(name)
            if !name.text.as_bytes()[0].is_ascii_uppercase() && !name.text.contains(['.', ':']) =>
        {
            if used.contains(&name.text) {
                (Binding(name.clone()), true)
            } else {
                (Wildcard, false)
            }
        }
        Binding(_) => (pattern.kind.clone(), false),
        Apply(name, patterns) => {
            let (patterns, binds) = clean_slice(patterns);
            (Apply(name.clone(), patterns), binds)
        }
        Tuple(patterns) => {
            let (patterns, binds) = clean_slice(patterns);
            (Tuple(patterns), binds)
        }
        Array(patterns) => {
            let (patterns, binds) = clean_slice(patterns);
            (Array(patterns), binds)
        }
        List(patterns) => {
            let (patterns, binds) = clean_slice(patterns);
            (List(patterns), binds)
        }
        ArrayRest(rest_pat) => {
            let (prefix, prefix_binds) = clean_slice(&rest_pat.prefix);
            let (suffix, suffix_binds) = clean_slice(&rest_pat.suffix);
            let rest = rest_pat
                .rest
                .as_ref()
                .filter(|ident| used.contains(&ident.text))
                .cloned();
            let binds = prefix_binds || suffix_binds || rest.is_some();
            (
                ArrayRest(Box::new(ArrayRestPattern {
                    prefix,
                    rest,
                    dotdot_span: rest_pat.dotdot_span,
                    suffix,
                })),
                binds,
            )
        }
        Record(name, fields) => {
            let mut binds = false;
            let fields = fields
                .iter()
                .map(|field| {
                    let (cleaned, field_binds) = clean_contract_pattern(&field.pattern, used);
                    binds |= field_binds;
                    let shorthand = field.shorthand && !matches!(cleaned.kind, Wildcard);
                    RecordPatternField {
                        name: field.name.clone(),
                        pattern: cleaned,
                        shorthand,
                    }
                })
                .collect();
            (Record(name.clone(), fields), binds)
        }
        Cons(left, right) => {
            let (left, lb) = clean_contract_pattern(left, used);
            let (right, rb) = clean_contract_pattern(right, used);
            (Cons(Box::new(left), Box::new(right)), lb || rb)
        }
        Or(left, right) => {
            let (left, lb) = clean_contract_pattern(left, used);
            let (right, rb) = clean_contract_pattern(right, used);
            (Or(Box::new(left), Box::new(right)), lb || rb)
        }
        And(left, right) => {
            let (left, lb) = clean_contract_pattern(left, used);
            let (right, rb) = clean_contract_pattern(right, used);
            (And(Box::new(left), Box::new(right)), lb || rb)
        }
        As(inner, name) => {
            let (inner, inner_binds) = clean_contract_pattern(inner, used);
            if used.contains(&name.text) {
                (As(Box::new(inner), name.clone()), true)
            } else {
                return (inner, inner_binds);
            }
        }
        Annotated(inner, _) => return clean_contract_pattern(inner, used),
        TypeTest(ty, binder, test_span) => {
            let binder = binder
                .as_ref()
                .filter(|ident| used.contains(&ident.text))
                .cloned();
            let binds = binder.is_some();
            (TypeTest(ty.clone(), binder, *test_span), binds)
        }
    };
    (
        Pattern {
            kind,
            span: pattern.span,
            depth: pattern.depth,
        },
        binds,
    )
}

fn add_contract_pattern_names(pattern: &Pattern, bound: &mut BTreeSet<String>) {
    let mut names = Vec::new();
    pattern.bound_names(&mut names);
    for ident in names {
        bound.insert(ident.text);
    }
}

fn add_contract_binding_names(binding: &Binding, bound: &mut BTreeSet<String>) {
    let mut names = Vec::new();
    binding.bound_names(&mut names);
    for ident in names {
        bound.insert(ident.text);
    }
}

fn collect_free_contract_pattern_exprs(
    pattern: &Pattern,
    targets: &BTreeSet<String>,
    bound: &BTreeSet<String>,
    exclude_old: bool,
    out: &mut BTreeSet<String>,
) {
    use PatternKind::*;
    match &pattern.kind {
        Literal(expr) => collect_free_contract_names(expr, targets, bound, exclude_old, out),
        Argument(expr, alternative) => {
            collect_free_contract_names(expr, targets, bound, exclude_old, out);
            if let Some(alt) = alternative {
                collect_free_contract_pattern_exprs(alt, targets, bound, exclude_old, out);
            }
        }
        Apply(_, patterns) | Tuple(patterns) | Array(patterns) | List(patterns) => {
            for item in patterns {
                collect_free_contract_pattern_exprs(item, targets, bound, exclude_old, out);
            }
        }
        ArrayRest(rest_pat) => {
            for item in rest_pat.prefix.iter().chain(&rest_pat.suffix) {
                collect_free_contract_pattern_exprs(item, targets, bound, exclude_old, out);
            }
        }
        Record(_, fields) => {
            for field in fields {
                collect_free_contract_pattern_exprs(
                    &field.pattern,
                    targets,
                    bound,
                    exclude_old,
                    out,
                );
            }
        }
        Cons(left, right) | And(left, right) | Or(left, right) => {
            collect_free_contract_pattern_exprs(left, targets, bound, exclude_old, out);
            collect_free_contract_pattern_exprs(right, targets, bound, exclude_old, out);
        }
        As(inner, _) | Annotated(inner, _) => {
            collect_free_contract_pattern_exprs(inner, targets, bound, exclude_old, out);
        }
        Wildcard | Binding(_) | TypeTest(..) => {}
    }
}

fn collect_free_contract_range(
    range: &RangeKey,
    targets: &BTreeSet<String>,
    bound: &BTreeSet<String>,
    exclude_old: bool,
    out: &mut BTreeSet<String>,
) {
    for expr in [
        range.start.as_deref(),
        range.end.as_deref(),
        range.step.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        collect_free_contract_names(expr, targets, bound, exclude_old, out);
    }
}

fn collect_free_contract_block(
    block: &ComputationBlock,
    targets: &BTreeSet<String>,
    bound: &BTreeSet<String>,
    exclude_old: bool,
    out: &mut BTreeSet<String>,
) {
    use ComputationStatementKind::*;
    let mut inner = bound.clone();
    for stmt in &block.statements {
        match &stmt.kind {
            Let(binding, _) => {
                collect_free_contract_names(&binding.value, targets, &inner, exclude_old, out);
                if let Some((pattern, _)) = binding.pattern.as_deref() {
                    collect_free_contract_pattern_exprs(pattern, targets, &inner, exclude_old, out);
                }
                if let Some(let_else) = &binding.else_branch {
                    collect_free_contract_names(&let_else.body, targets, &inner, exclude_old, out);
                }
                add_contract_binding_names(binding, &mut inner);
            }
            LetAnd(bindings) => {
                for binding in bindings {
                    collect_free_contract_names(&binding.value, targets, &inner, exclude_old, out);
                    if let Some((pattern, _)) = binding.pattern.as_deref() {
                        collect_free_contract_pattern_exprs(
                            pattern,
                            targets,
                            &inner,
                            exclude_old,
                            out,
                        );
                    }
                    if let Some(let_else) = &binding.else_branch {
                        collect_free_contract_names(
                            &let_else.body,
                            targets,
                            &inner,
                            exclude_old,
                            out,
                        );
                    }
                }
                for binding in bindings {
                    add_contract_binding_names(binding, &mut inner);
                }
            }
            Match(value, arms) => {
                collect_free_contract_names(value, targets, &inner, exclude_old, out);
                for arm in arms {
                    collect_free_contract_pattern_exprs(
                        &arm.pattern,
                        targets,
                        &inner,
                        exclude_old,
                        out,
                    );
                    let mut arm_bound = inner.clone();
                    add_contract_pattern_names(&arm.pattern, &mut arm_bound);
                    if let Some(guard) = &arm.guard {
                        collect_free_contract_names(guard, targets, &arm_bound, exclude_old, out);
                    }
                    collect_free_contract_block(&arm.body, targets, &arm_bound, exclude_old, out);
                }
            }
            Do(expr) | Operation(_, expr) | Expression(expr) => {
                collect_free_contract_names(expr, targets, &inner, exclude_old, out);
            }
            If(cond, then_b, else_b) => {
                collect_free_contract_names(cond, targets, &inner, exclude_old, out);
                collect_free_contract_block(then_b, targets, &inner, exclude_old, out);
                if let Some(else_b) = else_b {
                    collect_free_contract_block(else_b, targets, &inner, exclude_old, out);
                }
            }
            IfLet(il) => {
                collect_free_contract_names(&il.value, targets, &inner, exclude_old, out);
                collect_free_contract_pattern_exprs(&il.pattern, targets, &inner, exclude_old, out);
                let mut then_bound = inner.clone();
                add_contract_pattern_names(&il.pattern, &mut then_bound);
                if let Some(guard) = &il.guard {
                    collect_free_contract_names(guard, targets, &then_bound, exclude_old, out);
                }
                collect_free_contract_block(
                    &il.then_branch,
                    targets,
                    &then_bound,
                    exclude_old,
                    out,
                );
                if let Some(else_b) = &il.else_branch {
                    collect_free_contract_block(else_b, targets, &inner, exclude_old, out);
                }
            }
            For(pat, source, body) => {
                collect_free_contract_names(source, targets, &inner, exclude_old, out);
                collect_free_contract_pattern_exprs(pat, targets, &inner, exclude_old, out);
                let mut body_bound = inner.clone();
                add_contract_pattern_names(pat, &mut body_bound);
                collect_free_contract_block(body, targets, &body_bound, exclude_old, out);
            }
            While(cond, body) => {
                collect_free_contract_names(cond, targets, &inner, exclude_old, out);
                collect_free_contract_block(body, targets, &inner, exclude_old, out);
            }
            WhileLet(wl) => {
                collect_free_contract_names(&wl.value, targets, &inner, exclude_old, out);
                collect_free_contract_pattern_exprs(&wl.pattern, targets, &inner, exclude_old, out);
                let mut body_bound = inner.clone();
                add_contract_pattern_names(&wl.pattern, &mut body_bound);
                if let Some(guard) = &wl.guard {
                    collect_free_contract_names(guard, targets, &body_bound, exclude_old, out);
                }
                collect_free_contract_block(&wl.body, targets, &body_bound, exclude_old, out);
            }
        }
    }
}

fn collect_free_contract_names(
    expr: &Expr,
    targets: &BTreeSet<String>,
    bound: &BTreeSet<String>,
    exclude_old: bool,
    out: &mut BTreeSet<String>,
) {
    use ExprKind::*;
    if exclude_old
        && let Call(callee, arguments) = &expr.kind
        && matches!(&callee.kind, Name(ident) if ident.text == "$old")
        && arguments.len() == 1
    {
        return;
    }
    match &expr.kind {
        Integer(..)
        | WideInteger(_)
        | BigInt(_)
        | Float(..)
        | String(_)
        | ByteString(_)
        | Char(_)
        | Utf8Char(_)
        | Bool(_)
        | Unit
        | Break
        | Continue
        | Hole(_)
        | TypeFunction(..)
        | DynDispatch { .. } => {}
        Name(ident) | QualifiedFunction(ident) => {
            if targets.contains(&ident.text) && !bound.contains(&ident.text) {
                out.insert(ident.text.clone());
            }
        }
        Return(value) => {
            if let Some(value) = value {
                collect_free_contract_names(value, targets, bound, exclude_old, out);
            }
        }
        TypeApply(inner, _)
        | Unary(_, inner)
        | Routine(inner)
        | ComputationBoundary(inner)
        | Checked(inner)
        | NewLiteral(inner)
        | Field(inner, _)
        | OptionalField(inner, _)
        | FromEnd(inner)
        | Borrow(inner, _, _)
        | Dereference(inner, _)
        | Cast(inner, _) => collect_free_contract_names(inner, targets, bound, exclude_old, out),
        Binary(_, lhs, rhs)
        | Index(lhs, rhs)
        | OptionalIndex(lhs, rhs)
        | PostfixAt(lhs, rhs)
        | OptionalPostfixAt(lhs, rhs)
        | Assign(lhs, rhs)
        | CompoundAssign {
            target: lhs,
            value: rhs,
            ..
        }
        | NewArray(_, lhs, rhs)
        | NewList(_, lhs, rhs) => {
            collect_free_contract_names(lhs, targets, bound, exclude_old, out);
            collect_free_contract_names(rhs, targets, bound, exclude_old, out);
        }
        Call(callee, args) => {
            collect_free_contract_names(callee, targets, bound, exclude_old, out);
            for arg in args {
                collect_free_contract_names(arg, targets, bound, exclude_old, out);
            }
        }
        Lambda(params, body) => {
            let mut inner = bound.clone();
            for (name, _) in params {
                if name.text != "_" {
                    inner.insert(name.text.clone());
                }
            }
            collect_free_contract_names(body, targets, &inner, exclude_old, out);
        }
        Select(arms) => {
            for arm in arms {
                let mut arm_bound = bound.clone();
                match &arm.head {
                    SelectHead::Recv { name, channel } => {
                        collect_free_contract_names(channel, targets, bound, exclude_old, out);
                        if name.text != "_" {
                            arm_bound.insert(name.text.clone());
                        }
                    }
                    SelectHead::Send { value, channel } => {
                        collect_free_contract_names(value, targets, bound, exclude_old, out);
                        collect_free_contract_names(channel, targets, bound, exclude_old, out);
                    }
                    _ => {}
                }
                if let Some(guard) = &arm.guard {
                    collect_free_contract_names(guard, targets, &arm_bound, exclude_old, out);
                }
                collect_free_contract_names(&arm.body, targets, &arm_bound, exclude_old, out);
            }
        }
        Computation(_, block) => {
            collect_free_contract_block(block, targets, bound, exclude_old, out);
        }
        If {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_free_contract_names(condition, targets, bound, exclude_old, out);
            collect_free_contract_names(then_branch, targets, bound, exclude_old, out);
            collect_free_contract_names(else_branch, targets, bound, exclude_old, out);
        }
        IfLet(il) => {
            collect_free_contract_names(&il.value, targets, bound, exclude_old, out);
            collect_free_contract_pattern_exprs(&il.pattern, targets, bound, exclude_old, out);
            let mut then_bound = bound.clone();
            add_contract_pattern_names(&il.pattern, &mut then_bound);
            if let Some(guard) = &il.guard {
                collect_free_contract_names(guard, targets, &then_bound, exclude_old, out);
            }
            collect_free_contract_names(&il.then_branch, targets, &then_bound, exclude_old, out);
            collect_free_contract_names(&il.else_branch, targets, bound, exclude_old, out);
        }
        While { condition, body } => {
            collect_free_contract_names(condition, targets, bound, exclude_old, out);
            collect_free_contract_names(body, targets, bound, exclude_old, out);
        }
        WhileLet(wl) => {
            collect_free_contract_names(&wl.value, targets, bound, exclude_old, out);
            collect_free_contract_pattern_exprs(&wl.pattern, targets, bound, exclude_old, out);
            let mut body_bound = bound.clone();
            add_contract_pattern_names(&wl.pattern, &mut body_bound);
            if let Some(guard) = &wl.guard {
                collect_free_contract_names(guard, targets, &body_bound, exclude_old, out);
            }
            collect_free_contract_names(&wl.body, targets, &body_bound, exclude_old, out);
        }
        For {
            pattern,
            source,
            body,
        } => {
            collect_free_contract_names(source, targets, bound, exclude_old, out);
            collect_free_contract_pattern_exprs(pattern, targets, bound, exclude_old, out);
            let mut body_bound = bound.clone();
            add_contract_pattern_names(pattern, &mut body_bound);
            collect_free_contract_names(body, targets, &body_bound, exclude_old, out);
        }
        Range {
            start,
            step,
            finish,
            ..
        } => {
            collect_free_contract_names(start, targets, bound, exclude_old, out);
            if let Some(step) = step {
                collect_free_contract_names(step, targets, bound, exclude_old, out);
            }
            collect_free_contract_names(finish, targets, bound, exclude_old, out);
        }
        Match { value, arms, .. } => {
            collect_free_contract_names(value, targets, bound, exclude_old, out);
            for arm in arms {
                collect_free_contract_pattern_exprs(&arm.pattern, targets, bound, exclude_old, out);
                let mut arm_bound = bound.clone();
                add_contract_pattern_names(&arm.pattern, &mut arm_bound);
                if let Some(guard) = &arm.guard {
                    collect_free_contract_names(guard, targets, &arm_bound, exclude_old, out);
                }
                collect_free_contract_names(&arm.body, targets, &arm_bound, exclude_old, out);
            }
        }
        Try(t) => {
            collect_free_contract_names(&t.body, targets, bound, exclude_old, out);
            for arm in &t.arms {
                collect_free_contract_pattern_exprs(&arm.pattern, targets, bound, exclude_old, out);
                let mut arm_bound = bound.clone();
                add_contract_pattern_names(&arm.pattern, &mut arm_bound);
                if let Some(guard) = &arm.guard {
                    collect_free_contract_names(guard, targets, &arm_bound, exclude_old, out);
                }
                collect_free_contract_names(&arm.body, targets, &arm_bound, exclude_old, out);
            }
            if let Some(finally) = &t.finally {
                collect_free_contract_names(finally, targets, bound, exclude_old, out);
            }
        }
        Block { bindings, result } => {
            let mut inner = bound.clone();
            let mut i = 0;
            while i < bindings.len() {
                if bindings[i].recursion == Recursion::Rec {
                    let start = i;
                    i += 1;
                    while i < bindings.len() && bindings[i].recursion == Recursion::And {
                        i += 1;
                    }
                    for binding in &bindings[start..i] {
                        add_contract_binding_names(binding, &mut inner);
                    }
                    for binding in &bindings[start..i] {
                        collect_free_contract_names(
                            &binding.value,
                            targets,
                            &inner,
                            exclude_old,
                            out,
                        );
                        if let Some((pattern, _)) = binding.pattern.as_deref() {
                            collect_free_contract_pattern_exprs(
                                pattern,
                                targets,
                                &inner,
                                exclude_old,
                                out,
                            );
                        }
                        if let Some(let_else) = &binding.else_branch {
                            collect_free_contract_names(
                                &let_else.body,
                                targets,
                                &inner,
                                exclude_old,
                                out,
                            );
                        }
                    }
                } else {
                    let binding = &bindings[i];
                    collect_free_contract_names(&binding.value, targets, &inner, exclude_old, out);
                    if let Some((pattern, _)) = binding.pattern.as_deref() {
                        collect_free_contract_pattern_exprs(
                            pattern,
                            targets,
                            &inner,
                            exclude_old,
                            out,
                        );
                    }
                    if let Some(let_else) = &binding.else_branch {
                        collect_free_contract_names(
                            &let_else.body,
                            targets,
                            &inner,
                            exclude_old,
                            out,
                        );
                    }
                    add_contract_binding_names(binding, &mut inner);
                    i += 1;
                }
            }
            collect_free_contract_names(result, targets, &inner, exclude_old, out);
        }
        Record { fields, .. } => {
            for field in fields {
                collect_free_contract_names(&field.value, targets, bound, exclude_old, out);
            }
        }
        RecordUpdate { base, fields } => {
            collect_free_contract_names(base, targets, bound, exclude_old, out);
            for field in fields {
                collect_free_contract_names(&field.value, targets, bound, exclude_old, out);
            }
        }
        Array(items) | List(items) | Tuple(items) => {
            for item in items {
                collect_free_contract_names(item, targets, bound, exclude_old, out);
            }
        }
        OptionalPipe(lhs, rhs) => {
            collect_free_contract_names(lhs, targets, bound, exclude_old, out);
            let mut rhs_bound = bound.clone();
            rhs_bound.insert("$".to_owned());
            collect_free_contract_names(rhs, targets, &rhs_bound, exclude_old, out);
        }
        ArenaCyclic(ac) => {
            collect_free_contract_names(&ac.arena, targets, bound, exclude_old, out);
            let mut inner = bound.clone();
            for (name, _, value) in &ac.bindings {
                collect_free_contract_names(value, targets, &inner, exclude_old, out);
                if name.text != "_" {
                    inner.insert(name.text.clone());
                }
            }
            if let Some(result) = &ac.result {
                collect_free_contract_names(result, targets, &inner, exclude_old, out);
            }
        }
        Slice { value, range, .. } => {
            collect_free_contract_names(value, targets, bound, exclude_old, out);
            collect_free_contract_range(range, targets, bound, exclude_old, out);
        }
        MultiIndex { value, keys, .. } => {
            collect_free_contract_names(value, targets, bound, exclude_old, out);
            for key in keys.iter() {
                match key {
                    IndexComponent::Expr(e) => {
                        collect_free_contract_names(e, targets, bound, exclude_old, out);
                    }
                    IndexComponent::Range(r) => {
                        collect_free_contract_range(r, targets, bound, exclude_old, out);
                    }
                    IndexComponent::Whole(_) => {}
                }
            }
        }
        Interpolated(interp) => {
            for hole in &interp.holes {
                collect_free_contract_names(&hole.value, targets, bound, exclude_old, out);
            }
        }
    }
}
