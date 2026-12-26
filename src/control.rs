use super::exhaustiveness::{
    Constructor, CoverageArm, CoveragePat, MatchCoverage, UnchangedWhileLet,
};
use super::*;

pub(super) const MAX_PATTERN_ALTERNATIVES: usize = 1024;

/// How pattern variable bindings are produced inside a `match` / `if let` pattern (A42).
#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingMode {
    /// Normal value / shared-view matching.
    Value,
    /// Inside a named union matched through an exclusive reference (`ref mut U`): variable
    /// bindings become `ref mut Payload` in the arm body and shared `ref Payload` in `when` guards.
    Exclusive,
    /// Behind a shared reference (`ref T`), a `Drop.drop` receiver, or a collection element/tail:
    /// cannot upgrade to `Exclusive`.
    Shared,
}

#[derive(Clone, Default)]
struct Alternative {
    steps: Vec<PatternStep>,
    bindings: Vec<(Ident, TypedExpr)>,
    /// The narrowings `:? W as x` of the alternative (A25), each with a hidden binding in
    /// `bindings`.
    narrowed: Vec<Narrowing>,
}

/// `:? W as x` where `W` has fewer members than the matched anonymous union (A25). The
/// alternative binds the matched value to the hidden name `hidden`, and `match_value` decides
/// how `name` gets that value as a value of `to` (`Checker::narrowing_pattern`).
#[derive(Clone)]
struct Narrowing {
    name: Ident,
    hidden: String,
    to: Type,
    /// (the case of the matched union, the case of `to`) for each member of `to`.
    cases: Vec<(usize, usize)>,
    /// The entry of `cases` that the alternative tests.
    case: (usize, usize),
    /// The first member of `to` that is not Copy: its payload has to move into the new value.
    moved: Option<Type>,
    /// Whether the hidden binding views the matched value where a binding would move or copy it:
    /// every member of `to` is Copy, so the narrowing copies the payload and leaves the value
    /// whole, and the matched union holds no loans, which no view may (`TypedMatchArm::views`),
    /// nor has a type variable, which a type that holds loans may replace.
    view: bool,
    /// Whether that view keeps the matched storage shared for the arm: the matched union is not
    /// Copy. Ownership lets the storage of a Copy value be moved or written over under a view.
    shared: bool,
    /// Every member of `to` is Copy, and the matched union is not Copy and may hold loans (or has
    /// a type variable): no binding can view it, nor take it without moving more than the
    /// payload, so the pattern copies the payload in a step (`stepped_narrowings`).
    copied: bool,
    /// The type test's own extent, from its `:?`, without parentheses around it.
    span: Span,
}

/// The name that hides the matched value of a narrowing into `name`. No source spells it
/// (`Local::hides_narrowed`).
fn narrowed_name(name: &str) -> String {
    format!("{NARROWED_PREFIX}{name}")
}

/// The locals through which code may reach the storage of the subject `matched` of a match: the
/// root of a place, or every local of a value that holds loans (`lends`: a reference may lend
/// any of them). A narrowing whose hidden binding views that storage keeps it shared (A25).
fn reached_locals(matched: &TypedExpr, lends: bool) -> BTreeSet<usize> {
    let mut place = matched;
    if is_place(place) {
        loop {
            match &place.kind {
                TypedExprKind::Local(id) => return BTreeSet::from([*id]),
                TypedExprKind::Field(value, _)
                | TypedExprKind::ListTail(value, _)
                | TypedExprKind::UnionPayload { value, .. }
                | TypedExprKind::Index(value, _)
                | TypedExprKind::Dereference(value) => place = value,
                _ => break,
            }
        }
    }
    let mut locals = BTreeSet::new();
    if lends || is_place(matched) {
        let mut pending = vec![matched];
        while let Some(expression) = pending.pop() {
            match &expression.kind {
                TypedExprKind::Local(id) => {
                    locals.insert(*id);
                }
                TypedExprKind::Lambda(lam) => {
                    locals.extend(lam.captures.iter().map(|capture| capture.id));
                }
                _ => {}
            }
            let _ = expression.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            });
        }
    }
    locals
}

/// One step of a place from its root local (`place_path`).
#[derive(PartialEq)]
enum PlaceStep {
    Field(usize),
    /// The payload of a union: every case has the same storage.
    Payload,
    Dereference,
}

/// The root local of the place `expression` and the steps from it to the place, or `None` for
/// another expression.
fn place_path(expression: &TypedExpr) -> Option<(usize, Vec<PlaceStep>)> {
    let mut steps = Vec::new();
    let mut place = expression;
    loop {
        place = match &place.kind {
            TypedExprKind::Local(id) => {
                steps.reverse();
                return Some((*id, steps));
            }
            TypedExprKind::Field(value, index) => {
                steps.push(PlaceStep::Field(*index));
                value
            }
            TypedExprKind::UnionPayload { value, .. } => {
                steps.push(PlaceStep::Payload);
                value
            }
            TypedExprKind::Dereference(value) => {
                steps.push(PlaceStep::Dereference);
                value
            }
            _ => return None,
        };
    }
}

/// Whether the places `left` and `right` may share storage: unless both are fields and payloads
/// of one local that part at a field, as `t.0` and `t.1` do.
fn overlaps(left: &TypedExpr, right: &TypedExpr) -> bool {
    let (Some((left_root, left)), Some((right_root, right))) =
        (place_path(left), place_path(right))
    else {
        return true;
    };
    left_root != right_root || left.iter().zip(&right).all(|(left, right)| left == right)
}

/// Whether `body` reads, writes, borrows or captures one of `locals`, at any depth.
fn reaches_any(body: &TypedExpr, locals: &BTreeSet<usize>) -> bool {
    if locals.is_empty() {
        return false;
    }
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            TypedExprKind::Local(id) if locals.contains(id) => return true,
            TypedExprKind::Lambda(lam)
                if lam
                    .captures
                    .iter()
                    .any(|capture| locals.contains(&capture.id)) =>
            {
                return true;
            }
            _ => {}
        }
        let _ = expression.try_for_each_child(&mut |child| {
            pending.push(child);
            Ok(())
        });
    }
    false
}

fn value(kind: TypedExprKind, ty: Type, span: Span) -> TypedExpr {
    TypedExpr { kind, ty, span }
}

fn local_value(local: &Local) -> TypedExpr {
    value(TypedExprKind::Local(local.id), local.ty.clone(), local.span)
}

/// Matches the place classification of ownership and LLVM lowering, which
/// view such a match subject in place instead of binding a temporary.
pub(super) fn is_place(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Local(_) | TypedExprKind::Dereference(_) => true,
        TypedExprKind::Field(value, _)
        | TypedExprKind::ListTail(value, _)
        | TypedExprKind::UnionPayload { value, .. } => is_place(value),
        TypedExprKind::Index(value, _) => {
            matches!(
                value.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ) && is_place(value)
        }
        _ => false,
    }
}

fn combine(
    left: Vec<Alternative>,
    right: Vec<Alternative>,
    span: Span,
) -> Result<Vec<Alternative>, Diagnostic> {
    if left.len().saturating_mul(right.len()) > MAX_PATTERN_ALTERNATIVES {
        return Err(Diagnostic::of(
            DiagnosticKind::PatternAlternativesLimit,
            "pattern alternatives exceed the compiler limit; split the match",
            span,
        ));
    }
    let mut result = Vec::new();
    for left in left {
        for right in &right {
            let mut combined = left.clone();
            combined.steps.extend(right.steps.iter().cloned());
            combined.bindings.extend(right.bindings.iter().cloned());
            combined.narrowed.extend(right.narrowed.iter().cloned());
            result.push(combined);
        }
    }
    Ok(result)
}

impl Checker<'_> {
    pub(super) fn control_expression(
        &mut self,
        expression: &Expr,
        expected: Option<&Type>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        let kind = match &expression.kind {
            ExprKind::While { condition, body } => {
                let condition = self.expression(condition, Some(&Type::Bool))?;
                self.normal_loop_depth += 1;
                let body = self.expression(body, Some(&Type::Unit));
                self.normal_loop_depth -= 1;
                TypedExprKind::While {
                    condition: Box::new(condition),
                    body: Box::new(body?),
                }
            }
            ExprKind::WhileLet(while_let) => {
                let condition = value(TypedExprKind::Bool(true), Type::Bool, expression.span);
                self.normal_loop_depth += 1;
                let slot = self.coverage.len();
                let matched = (|| -> Result<TypedExpr, Diagnostic> {
                    let scrutinee = self.expression(&while_let.value, None)?;
                    let fallback_span = while_let.pattern.span;
                    let arms = [
                        MatchArm {
                            pattern: while_let.pattern.clone(),
                            guard: while_let.guard.clone(),
                            body: while_let.body.clone(),
                            span: while_let.pattern.span.through(while_let.body.span),
                        },
                        MatchArm {
                            pattern: Pattern {
                                kind: PatternKind::Wildcard,
                                span: fallback_span,
                                depth: 1,
                            },
                            guard: None,
                            body: Expr {
                                kind: ExprKind::Break,
                                span: fallback_span,
                                depth: 1,
                            },
                            span: fallback_span,
                        },
                    ];
                    self.match_value(
                        scrutinee,
                        &arms,
                        Some(&Type::Unit),
                        expression.span,
                        Some(MatchOrigin::WhileLet),
                    )
                })();
                self.normal_loop_depth -= 1;
                let matched = matched?;
                if let Some(coverage) = self
                    .coverage
                    .get_mut(slot)
                    .filter(|coverage| coverage.origin == MatchOrigin::WhileLet)
                {
                    coverage.unchanged_while_let =
                        unchanged_while_let_candidate(while_let, &matched, &coverage.arms);
                }
                TypedExprKind::While {
                    condition: Box::new(condition),
                    body: Box::new(matched),
                }
            }
            ExprKind::For {
                pattern,
                source,
                body,
            } => {
                let (source, range, element) = if let ExprKind::Range {
                    start,
                    step,
                    finish,
                    counted: _,
                    descending,
                    ends,
                } = &source.kind
                {
                    // Both forms count in any integer type; an unsuffixed literal counter is `i32`.
                    let ty = self.inference.fresh();
                    let start = self.expression(start, Some(&ty))?;
                    let step = if let Some(step) = step {
                        self.expression(step, Some(&ty))?
                    } else {
                        // `downto` steps down by `1` (`descending`), so its step fits an unsigned type.
                        self.require("Integer", ty.clone(), source.span)?;
                        self.integer_literals.push(source.span);
                        let (kind, ty) = self.integer(1, None, Some(&ty), false, source.span)?;
                        value(kind, ty, source.span)
                    };
                    let finish = self.expression(finish, Some(&ty))?;
                    self.require("Integer", ty.clone(), source.span)?;
                    (
                        None,
                        Some((
                            start,
                            step,
                            finish,
                            *descending,
                            !ends.end_closed,
                            ends.start_open,
                        )),
                        self.inference.resolve(&ty),
                    )
                } else {
                    let raw_source = self.expression(source, None)?;
                    let source = Self::autoderef(raw_source.clone());
                    if source.ty.contains_error() {
                        return Ok(TypedExpr::error(expression.span));
                    }
                    if source.ty.sequence_element(&self.types).is_some() {
                        if let Some(expected) = expected {
                            self.same(&Type::Unit, expected, expression.span)?;
                        }
                        return self.sequence_loop(source, pattern, body, expression.span);
                    }
                    if let Some((receive, _)) = source.ty.channel_element(&self.types) {
                        if let Some(expected) = expected {
                            self.same(&Type::Unit, expected, expression.span)?;
                        }
                        return self.channel_loop(source, receive, pattern, body, expression.span);
                    }
                    let element = match &source.ty {
                        Type::Array(element) | Type::List(element) | Type::Vec(element) => {
                            (**element).clone()
                        }
                        Type::String => Type::Integer(16, false),
                        Type::Utf8String => Type::Integer(8, false),
                        Type::FixedArray(..) => {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ForOverFixedArray,
                                "a fixed-length array is not enumerable; iterate 'for i in 0 .. xs.length - 1' and index it",
                                source.span,
                            ));
                        }
                        _ => {
                            let resolved_raw = self.inference.resolve(&raw_source.ty);
                            if let Type::Reference(inner, mutable) = &resolved_raw {
                                if self
                                    .resolve_iterator_item(inner, 0, raw_source.span)?
                                    .is_some()
                                {
                                    if !*mutable {
                                        return Err(Diagnostic::of(
                                            DiagnosticKind::ForSourceNotIterable,
                                            format!(
                                                "cannot iterate over shared reference '{}'; advancing an Iterator mutates its state",
                                                resolved_raw.display_with(self.names)
                                            ),
                                            raw_source.span,
                                        )
                                        .with_help(
                                            "pass the iterator by value, or write 'ref mut ...' to advance it in place",
                                        ));
                                    }
                                    if let Some(expected) = expected {
                                        self.same(&Type::Unit, expected, expression.span)?;
                                    }
                                    return self.iterator_loop(
                                        raw_source,
                                        true,
                                        pattern,
                                        body,
                                        expression.span,
                                    );
                                }
                            } else if self
                                .resolve_iterator_item(&raw_source.ty, 0, raw_source.span)?
                                .is_some()
                            {
                                if let Some(expected) = expected {
                                    self.same(&Type::Unit, expected, expression.span)?;
                                }
                                return self.iterator_loop(
                                    raw_source,
                                    false,
                                    pattern,
                                    body,
                                    expression.span,
                                );
                            }
                            return Err(Diagnostic::of(
                                DiagnosticKind::ForSourceNotIterable,
                                "for...in expects an array, list, string, utf8string, integer range, Seq, Iterator, Channel, or ReceiveOnly",
                                source.span,
                            ));
                        }
                    };
                    (Some(source), None, element)
                };
                self.scopes.push(BTreeMap::new());
                let simple_binding = matches!(&pattern.kind, PatternKind::Binding(name)
                    if !name.text.contains(['.', ':'])
                        && self.active_recognizer(name)?.is_none()
                        && matches!(self.names.case_path(self.module, &name.text, name.span), Ok(None)));
                let name = match &pattern.kind {
                    PatternKind::Binding(name) if simple_binding => name.clone(),
                    _ => Ident {
                        text: format!("$iteration{}", pattern.span.start),
                        span: pattern.span,
                        provenance: Provenance::Generated,
                    },
                };
                let local = self.bind(&name, element, false);
                if source.is_some() {
                    self.borrowed.insert(local.id);
                }
                self.normal_loop_depth += 1;
                let body = if simple_binding || matches!(pattern.kind, PatternKind::Wildcard) {
                    self.expression(body, Some(&Type::Unit))?
                } else {
                    self.match_value(
                        local_value(&local),
                        &[MatchArm {
                            pattern: (**pattern).clone(),
                            guard: None,
                            body: (**body).clone(),
                            span: body.span,
                        }],
                        Some(&Type::Unit),
                        expression.span,
                        Some(MatchOrigin::ForDestructuring),
                    )?
                };
                self.normal_loop_depth -= 1;
                self.scopes.pop();
                if let Some((start, step, finish, descending, exclusive, start_open)) = range {
                    TypedExprKind::ForRange(Box::new(TypedForRange {
                        local,
                        start: Box::new(start),
                        step: Box::new(step),
                        finish: Box::new(finish),
                        body: Box::new(body),
                        descending,
                        exclusive,
                        start_open,
                    }))
                } else {
                    let source = source.unwrap();
                    let owner = self.bind(
                        &Ident {
                            text: "$enumerable".into(),
                            span: source.span,
                            provenance: Provenance::Generated,
                        },
                        source.ty.clone(),
                        false,
                    );
                    TypedExprKind::ForEach(Box::new(TypedForEach {
                        owner,
                        local,
                        source: Box::new(source),
                        body: Box::new(body),
                    }))
                }
            }
            ExprKind::Match {
                value,
                arms,
                origin,
            } => {
                let value = self.expression(value, None)?;
                return self.match_value_with_soft(
                    value,
                    arms,
                    expected,
                    expression.span,
                    origin.checks_coverage().then_some(*origin),
                    soft,
                );
            }
            ExprKind::IfLet(if_let) => {
                let value = self.expression(&if_let.value, None)?;
                let fallback_span = if if_let.has_else {
                    if_let.else_branch.span
                } else {
                    if_let.pattern.span
                };
                let arms = [
                    MatchArm {
                        pattern: if_let.pattern.clone(),
                        guard: if_let.guard.clone(),
                        body: if_let.then_branch.clone(),
                        span: if_let.pattern.span.through(if_let.then_branch.span),
                    },
                    MatchArm {
                        pattern: Pattern {
                            kind: PatternKind::Wildcard,
                            span: fallback_span,
                            depth: 1,
                        },
                        guard: None,
                        body: if_let.else_branch.clone(),
                        span: fallback_span,
                    },
                ];
                return self.match_value_with_soft(
                    value,
                    &arms,
                    expected,
                    expression.span,
                    Some(MatchOrigin::IfLet),
                    soft,
                );
            }
            _ => unreachable!("control expression kinds checked by expression"),
        };
        if let Some(expected) = expected {
            self.same(&Type::Unit, expected, expression.span)?;
        }
        Ok(value(kind, Type::Unit, expression.span))
    }

    /// `for x in ch` over a `Channel` or a `ReceiveOnly` (TZ03), Go's `for x := range ch`, with the
    /// `receive` function of its type: receives until the channel
    /// is closed and empty. Like `sequence_loop`, it checks a generated `while`, so `break` and
    /// `continue` keep their meaning:
    ///
    /// ```text
    /// while true do
    ///     match Channel.recv <channel> with
    ///     | Maybe.Some $item -> match $item with | <pattern> -> <body>
    ///     | Maybe.None -> break
    /// ```
    ///
    /// `<channel>` is a local of the loop: a shared borrow of a channel in a place, which stays
    /// usable after the loop, or a temporary channel, which the loop holds and drops after it.
    fn channel_loop(
        &mut self,
        source: TypedExpr,
        receive: &str,
        pattern: &Pattern,
        body: &Expr,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let depth = body.depth.max(pattern.depth) + 12 * (self.normal_loop_depth + 1);
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::SequenceLoopDepthLimit,
                "sequence loop expansion exceeds the compiler depth limit; extract the body into a function",
                span,
            ));
        }
        let ident = |name: &str| Ident {
            text: format!("$channel_{name}_{}", span.start),
            span,
            provenance: Provenance::Generated,
        };
        let named = |text: &str| Ident {
            text: text.into(),
            span,
            provenance: Provenance::Generated,
        };
        let make = |kind| Expr { kind, span, depth };
        let owner_name = ident("owner");
        let item_name = ident("item");
        let channel = make(ExprKind::Name(owner_name.clone()));
        let item_body = make(ExprKind::Match {
            value: Box::new(make(ExprKind::Name(item_name.clone()))),
            arms: vec![MatchArm {
                pattern: pattern.clone(),
                guard: None,
                body: body.clone(),
                span: body.span,
            }],
            origin: MatchOrigin::ForDestructuring,
        });
        let receive = make(ExprKind::Call(
            Box::new(make(ExprKind::QualifiedFunction(named(receive)))),
            vec![channel],
        ));
        let arms = vec![
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Apply(
                        named("::Maybe.Maybe.Some"),
                        vec![Pattern {
                            kind: PatternKind::Binding(item_name),
                            span,
                            depth: 1,
                        }],
                    ),
                    span,
                    depth: 2,
                },
                guard: None,
                body: item_body,
                span,
            },
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Binding(named("::Maybe.Maybe.None")),
                    span,
                    depth: 1,
                },
                guard: None,
                body: make(ExprKind::Break),
                span,
            },
        ];
        let loop_expression = make(ExprKind::While {
            condition: Box::new(make(ExprKind::Bool(true))),
            body: Box::new(make(ExprKind::Match {
                value: Box::new(receive),
                arms,
                origin: MatchOrigin::Internal,
            })),
        });
        let source = if is_place(&source) {
            let ty = Type::Reference(Box::new(source.ty.clone()), false);
            let span = source.span;
            value(TypedExprKind::Borrow(Box::new(source), false), ty, span)
        } else {
            source
        };
        self.scopes.push(BTreeMap::new());
        let owner = self.bind(&owner_name, source.ty.clone(), false);
        let result = self.expression(&loop_expression, Some(&Type::Unit));
        self.scopes.pop();
        Ok(value(
            TypedExprKind::Block {
                bindings: vec![(owner, source)],
                result: Box::new(result?),
            },
            Type::Unit,
            span,
        ))
    }

    fn sequence_loop(
        &mut self,
        source: TypedExpr,
        pattern: &Pattern,
        body: &Expr,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let depth = body.depth.max(pattern.depth) + 12 * (self.normal_loop_depth + 1);
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::SequenceLoopDepthLimit,
                "sequence loop expansion exceeds the compiler depth limit; extract the body into a function",
                span,
            ));
        }
        let ident = |name: &str| Ident {
            text: format!("$sequence_{name}_{}", span.start),
            span,
            provenance: Provenance::Generated,
        };
        let owner_name = ident("owner");
        let next_name = ident("next");
        let item_name = ident("item");
        let make = |kind| Expr { kind, span, depth };
        let binding_pattern = |name: Ident| Pattern {
            kind: PatternKind::Binding(name),
            span,
            depth: 1,
        };
        let named = |text: &str| Ident {
            text: text.into(),
            span,
            provenance: Provenance::Generated,
        };
        let advance = make(ExprKind::Assign(
            Box::new(make(ExprKind::Name(owner_name.clone()))),
            Box::new(make(ExprKind::Name(next_name.clone()))),
        ));
        let item_body = make(ExprKind::Match {
            value: Box::new(make(ExprKind::Name(item_name.clone()))),
            arms: vec![MatchArm {
                pattern: pattern.clone(),
                guard: None,
                body: body.clone(),
                span: body.span,
            }],
            origin: MatchOrigin::ForDestructuring,
        });
        let after_advance = |result| {
            make(ExprKind::Block {
                bindings: vec![Binding {
                    name: ident("advance"),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: None,
                    value: advance.clone(),
                    else_branch: None,
                }],
                result: Box::new(result),
            })
        };
        let step = make(ExprKind::Call(
            Box::new(make(ExprKind::QualifiedFunction(named("Seq.next")))),
            vec![make(ExprKind::Name(owner_name.clone()))],
        ));
        let arms = vec![
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Tuple(vec![
                        binding_pattern(next_name.clone()),
                        Pattern {
                            kind: PatternKind::Apply(
                                named("::Maybe.Maybe.Some"),
                                vec![binding_pattern(item_name)],
                            ),
                            span,
                            depth: 3,
                        },
                    ]),
                    span,
                    depth: 4,
                },
                guard: None,
                body: after_advance(item_body),
                span,
            },
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Tuple(vec![
                        binding_pattern(next_name),
                        binding_pattern(named("::Maybe.Maybe.None")),
                    ]),
                    span,
                    depth: 3,
                },
                guard: None,
                body: after_advance(make(ExprKind::Break)),
                span,
            },
        ];
        let body = make(ExprKind::Match {
            value: Box::new(step),
            arms,
            origin: MatchOrigin::Internal,
        });
        let loop_expression = make(ExprKind::While {
            condition: Box::new(make(ExprKind::Bool(true))),
            body: Box::new(body),
        });
        self.scopes.push(BTreeMap::new());
        let owner = self.bind(&owner_name, source.ty.clone(), true);
        let result = self.expression(&loop_expression, Some(&Type::Unit));
        self.scopes.pop();
        Ok(value(
            TypedExprKind::Block {
                bindings: vec![(owner, source)],
                result: Box::new(result?),
            },
            Type::Unit,
            span,
        ))
    }

    /// C19: `for <pattern> in <iter> do <body>` over a value-type `Iterator` (or `ref mut` to one),
    /// lowered to a stack-local mutable state loop calling `Iterator.next` directly without heap
    /// closure allocation:
    ///
    /// ```text
    /// let [mut] $iterator_owner = <source>
    /// while true do
    ///     match Iterator.next (ref mut $iterator_owner) with
    ///     | Maybe.Some $item -> match $item with | <pattern> -> <body>
    ///     | Maybe.None -> break
    /// ```
    fn iterator_loop(
        &mut self,
        source: TypedExpr,
        by_mut_ref: bool,
        pattern: &Pattern,
        body: &Expr,
        span: Span,
    ) -> Result<TypedExpr, Diagnostic> {
        let depth = body.depth.max(pattern.depth) + 12 * (self.normal_loop_depth + 1);
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::SequenceLoopDepthLimit,
                "sequence loop expansion exceeds the compiler depth limit; extract the body into a function",
                span,
            ));
        }
        let ident = |name: &str| Ident {
            text: format!("$iterator_{name}_{}", span.start),
            span,
            provenance: Provenance::Generated,
        };
        let named = |text: &str| Ident {
            text: text.into(),
            span,
            provenance: Provenance::Generated,
        };
        let make = |kind| Expr { kind, span, depth };
        let owner_name = ident("owner");
        let item_name = ident("item");
        let step_arg = make(ExprKind::Borrow(
            Box::new(make(ExprKind::Name(owner_name.clone()))),
            true,
            Notation::Keyword,
        ));
        let next_method = make(ExprKind::Field(
            Box::new(make(ExprKind::Name(named("$class.Iterator")))),
            named("next"),
        ));
        let step = make(ExprKind::Call(Box::new(next_method), vec![step_arg]));
        let item_body = make(ExprKind::Match {
            value: Box::new(make(ExprKind::Name(item_name.clone()))),
            arms: vec![MatchArm {
                pattern: pattern.clone(),
                guard: None,
                body: body.clone(),
                span: body.span,
            }],
            origin: MatchOrigin::ForDestructuring,
        });
        let arms = vec![
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Apply(
                        named("::Maybe.Maybe.Some"),
                        vec![Pattern {
                            kind: PatternKind::Binding(item_name),
                            span,
                            depth: 1,
                        }],
                    ),
                    span,
                    depth: 2,
                },
                guard: None,
                body: item_body,
                span,
            },
            MatchArm {
                pattern: Pattern {
                    kind: PatternKind::Binding(named("::Maybe.Maybe.None")),
                    span,
                    depth: 1,
                },
                guard: None,
                body: make(ExprKind::Break),
                span,
            },
        ];
        let loop_expression = make(ExprKind::While {
            condition: Box::new(make(ExprKind::Bool(true))),
            body: Box::new(make(ExprKind::Match {
                value: Box::new(step),
                arms,
                origin: MatchOrigin::Internal,
            })),
        });
        self.scopes.push(BTreeMap::new());
        let owner = self.bind(&owner_name, source.ty.clone(), !by_mut_ref);
        let result = self.expression(&loop_expression, Some(&Type::Unit));
        self.scopes.pop();
        Ok(value(
            TypedExprKind::Block {
                bindings: vec![(owner, source)],
                result: Box::new(result?),
            },
            Type::Unit,
            span,
        ))
    }

    /// Whether `place` lies behind a reference, inside a collection element
    /// or tail, or within a local that already aliases such storage. A match
    /// cannot move a non-Copy value out of it, so a pattern variable bound
    /// there may instead view it (`TypedMatchArm::views`).
    fn borrowed_place(&self, place: &TypedExpr) -> bool {
        match &place.kind {
            TypedExprKind::Local(id) => self.borrowed.contains(id),
            TypedExprKind::Dereference(_) => true,
            TypedExprKind::Index(value, _) | TypedExprKind::ListTail(value, _) => {
                matches!(
                    value.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) && is_place(value)
            }
            TypedExprKind::Field(value, _) | TypedExprKind::UnionPayload { value, .. } => {
                self.borrowed_place(value)
            }
            _ => false,
        }
    }

    /// The local that holds the subject `matched` of a match at `span`, bound in the innermost
    /// scope, which the caller has pushed for the match. A subject in borrowed storage is itself
    /// borrowed, so that the bindings below it are (`borrowed_place`).
    fn match_subject(&mut self, matched: &TypedExpr, span: Span) -> Local {
        let subject = self.bind(
            &Ident {
                text: format!("$match{}", span.start),
                span,
                provenance: Provenance::Generated,
            },
            matched.ty.clone(),
            false,
        );
        if self.borrowed_place(matched) {
            self.borrowed.insert(subject.id);
        }
        subject
    }

    /// `subset` as a value of the anonymous union `to` (A25): member `i` of the anonymous union
    /// that `subset` has is member `members[i]` of `to`. See `retag`.
    #[inline(never)]
    pub(super) fn widen_union(
        &mut self,
        subset: TypedExpr,
        to: &Type,
        members: &[usize],
    ) -> TypedExpr {
        let cases: Vec<(usize, usize)> = members.iter().copied().enumerate().collect();
        let span = subset.span;
        self.retag(subset, span, to, &cases)
    }

    /// A value of the union type `to` made from the union value `matched` (A25): for each
    /// `(from, into)` of `cases`, case `from` of `matched` becomes case `into` of `to` with the
    /// same payload. Both cases carry a payload of the same type, and `cases` names a case of
    /// `matched` at most once; a value of a case that `cases` does not name traps as a match
    /// without an arm for it does. This is the typed match of
    ///
    /// ```text
    /// match matched with
    /// | <case from0> x0 -> <case into0 of to> x0
    /// | <case from1> x1 -> <case into1 of to> x1
    /// ```
    ///
    /// in the shape that `match_value` gives it, so that ownership, last uses, effects and code
    /// generation treat it as the match that a program writes: `matched` is evaluated once, a
    /// tag test selects the arm (`switch_plan` switches on it), and the payload goes through the
    /// arm's binding, so that ownership sees it leave `matched`. No binding is a view (`borrowed`
    /// is empty): a payload in borrowed storage is taken out of it, which copies a Copy payload
    /// and which ownership rejects for any other, as it does for `Some s`.
    ///
    /// Everything has the span `span` (a widening gives the span of `matched`, a narrowing the
    /// span of its pattern), except what follows. The reads of the subject and
    /// of the bindings have the empty span at its end, so that a hover or a definition request
    /// on `matched` finds `matched` and not a local that no source spells. A binding whose type
    /// is never both Copy and in need of a drop also has that empty span: `LastUses` keeps one
    /// decision for each binding span, a binding of such a type always says "copied", and no
    /// one reads its decision, so with a span of its own it cannot take the move from the
    /// binding of an array member, which reports its copies at `span`.
    fn retag(
        &mut self,
        mut matched: TypedExpr,
        span: Span,
        to: &Type,
        cases: &[(usize, usize)],
    ) -> TypedExpr {
        matched.ty = self.inference.resolve(&matched.ty);
        let (Type::Union(from_id, from_arguments), Type::Union(to_id, _)) = (&matched.ty, to)
        else {
            unreachable!("a union value is given the cases of another union")
        };
        let (from_id, from_arguments, to_id) = (*from_id, from_arguments.clone(), *to_id);
        let read = Span {
            start: span.end,
            ..span
        };
        let tag = Type::Integer(32, true);
        self.scopes.push(BTreeMap::new());
        let subject = self.match_subject(&matched, span);
        let read_subject = || value(TypedExprKind::Local(subject.id), subject.ty.clone(), read);
        let mut arms = Vec::with_capacity(cases.len());
        for &(from, into) in cases {
            let payload = self
                .types
                .union_payload(from_id, &from_arguments, from)
                .expect("the case carries a payload");
            let payload = self.inference.resolve(&payload);
            // A type variable may stand for an array, so its binding is not set apart. An instance
            // that makes it a type that no binding moves takes no part in the decision of `span`
            // (`LastUses` passes over it, Copilot review round 2).
            let mut open = false;
            polymorph::map_type(&payload, &mut |leaf| {
                open |= polymorph::is_unknown(leaf);
                leaf.clone()
            });
            let copied = open || payload.is_copy(&self.types) && payload.needs_drop(&self.types);
            let binding = self.bind(
                &Ident {
                    text: format!("{RETAGGED_PREFIX}{}.{from}", span.start),
                    span: if copied { span } else { read },
                    provenance: Provenance::Generated,
                },
                payload.clone(),
                false,
            );
            let test = value(
                TypedExprKind::Binary(
                    BinaryOp::Equal,
                    Box::new(value(
                        TypedExprKind::UnionTag(Box::new(read_subject())),
                        tag.clone(),
                        span,
                    )),
                    Box::new(value(TypedExprKind::Int(from as u128), tag.clone(), span)),
                ),
                Type::Bool,
                span,
            );
            let projection = value(
                TypedExprKind::UnionPayload {
                    value: Box::new(read_subject()),
                    case_id: from,
                },
                payload.clone(),
                span,
            );
            let body = value(
                TypedExprKind::Construct {
                    union_id: to_id,
                    case_id: into,
                    payload: Some(Box::new(value(
                        TypedExprKind::Local(binding.id),
                        payload,
                        read,
                    ))),
                },
                to.clone(),
                span,
            );
            arms.push(TypedMatchArm {
                alternatives: vec![PatternAlternative {
                    steps: vec![PatternStep::Test(test)],
                    bindings: vec![(binding, projection)],
                }],
                guard: None,
                body,
                borrowed: BTreeSet::new(),
            });
        }
        self.scopes.pop();
        value(
            TypedExprKind::Match(Box::new(TypedMatch {
                local: subject,
                value: Box::new(matched),
                arms,
            })),
            to.clone(),
            span,
        )
    }

    /// Checks the arms of a match. With `coverage`, the arms' coverage is
    /// recorded so that `check_coverage` can reject a non-exhaustive match and
    /// warn about unreachable arms; destructuring keeps its runtime trap.
    pub(super) fn match_value(
        &mut self,
        matched: TypedExpr,
        arms: &[MatchArm],
        expected: Option<&Type>,
        span: Span,
        coverage: Option<MatchOrigin>,
    ) -> Result<TypedExpr, Diagnostic> {
        self.match_value_with_soft(matched, arms, expected, span, coverage, None)
    }

    /// Whether `expr` is rooted at the `self` parameter of the `Drop.drop` method currently being
    /// checked (A42). `Drop.drop` receives `ref mut T`, but matching the dropped receiver stays
    /// read-only so existing `match self with ...` reads continue to work while explicit exclusive
    /// borrows stay rejected.
    fn is_drop_receiver(&self, expr: &TypedExpr) -> bool {
        if !self
            .function
            .is_some_and(|id| self.classes.is_drop_function(id))
        {
            return false;
        }
        let mut cur = expr;
        loop {
            match &cur.kind {
                TypedExprKind::Local(0) => return true,
                TypedExprKind::Dereference(inner)
                | TypedExprKind::Field(inner, _)
                | TypedExprKind::UnionPayload { value: inner, .. }
                | TypedExprKind::Index(inner, _)
                | TypedExprKind::ListTail(inner, _) => cur = inner,
                _ => return false,
            }
        }
    }

    pub(super) fn match_value_with_soft(
        &mut self,
        matched: TypedExpr,
        arms: &[MatchArm],
        expected: Option<&Type>,
        span: Span,
        coverage: Option<MatchOrigin>,
        soft: Option<usize>,
    ) -> Result<TypedExpr, Diagnostic> {
        if matched.ty.contains_error() {
            return Ok(TypedExpr::error(span));
        }
        let initial_mode = if self.is_drop_receiver(&matched) {
            BindingMode::Shared
        } else {
            BindingMode::Value
        };
        let match_origin = coverage;
        let slot = coverage.map(|origin| {
            self.coverage.push(MatchCoverage {
                span,
                origin,
                scrutinee: matched.ty.clone(),
                arms: Vec::new(),
                append_at: arms
                    .last()
                    .filter(|_| matches!(origin, MatchOrigin::Explicit | MatchOrigin::MatchLambda))
                    .map(|arm| arm.body.span.end),
                unchanged_while_let: None,
            });
            self.coverage.len() - 1
        });
        let mut coverage = Vec::new();
        self.scopes.push(BTreeMap::new());
        let subject = self.match_subject(&matched, span);
        let mut checked = Vec::new();
        let mut result = expected.cloned();
        let expected_is_infer =
            expected.is_some_and(|ty| matches!(self.inference.resolve(ty), Type::Infer(_)));
        let has_non_literal_arm = match_origin != Some(MatchOrigin::LetElse)
            && arms
                .iter()
                .any(|arm| !Checker::untyped_numeric_tree(&arm.body));
        let has_float_literal_arm = !has_non_literal_arm
            && match_origin != Some(MatchOrigin::LetElse)
            && arms
                .iter()
                .all(|arm| Checker::untyped_numeric_tree(&arm.body))
            && arms
                .iter()
                .any(|arm| Checker::tree_has_float_literal(&arm.body));
        let has_guiding_arm = (expected.is_none() && has_non_literal_arm)
            || ((expected.is_none() || expected_is_infer) && has_float_literal_arm);
        let mut deferred_arms = Vec::new();
        let mut first_typed_span: Option<Span> = None;
        for (arm_index, arm) in arms.iter().enumerate() {
            self.scopes.push(BTreeMap::new());
            let (alternatives, pattern) =
                self.pattern_alternatives(&arm.pattern, local_value(&subject), initial_mode)?;
            let (stepped, owned) = self.stepped_narrowings(&alternatives, arm.guard.is_some())?;
            coverage.push(CoverageArm {
                pattern,
                guarded: arm.guard.is_some(),
                span: arm.pattern.span,
            });
            let mut locals: BTreeMap<String, Local> = BTreeMap::new();
            let mut plans = Vec::new();
            let mut borrowed = BTreeSet::new();
            // The narrowings of each alternative (A25): every alternative repeats those of the
            // first one.
            let mut narrowed: Vec<Vec<Narrowing>> = Vec::new();
            for (index, alternative) in alternatives.into_iter().enumerate() {
                for (at, narrowing) in alternative.narrowed.iter().enumerate() {
                    let name = &narrowing.name;
                    if alternative.narrowed[..at]
                        .iter()
                        .any(|other| other.name.text == name.text)
                        || alternative
                            .bindings
                            .iter()
                            .any(|(other, _)| other.text == name.text)
                    {
                        return Err(duplicate(name));
                    }
                    if index == 0 {
                        continue;
                    }
                    // The hidden bindings below report a name that only one side narrows.
                    if let Some(first) = narrowed[0]
                        .iter()
                        .find(|first| first.name.text == name.text)
                    {
                        self.same(&narrowing.to, &first.to, name.span)?;
                    }
                }
                narrowed.push(alternative.narrowed.clone());
                let mut seen = BTreeSet::new();
                let mut bindings = Vec::new();
                for (name, projection) in alternative.bindings {
                    if !seen.insert(name.text.clone()) {
                        return Err(duplicate(&name));
                    }
                    let local = if index == 0 {
                        let local = self.bind(&name, projection.ty.clone(), false);
                        locals.insert(name.text.clone(), local.clone());
                        local
                    } else {
                        let hidden = name.provenance == Provenance::Generated
                            && alternative
                                .narrowed
                                .iter()
                                .any(|narrowing| narrowing.hidden == name.text);
                        let unlike = || {
                            Diagnostic::of(
                                DiagnosticKind::OrPatternBindingMismatch,
                                "both sides of an OR pattern must narrow the same anonymous union with the same ':?' test to bind one name",
                                name.span,
                            )
                        };
                        let local = locals
                            .get(&name.text)
                            .ok_or_else(|| {
                                if hidden
                                    || narrowed[0]
                                        .iter()
                                        .any(|narrowing| narrowing.name.text == name.text)
                                {
                                    return unlike();
                                }
                                Diagnostic::of(
                                    DiagnosticKind::OrPatternBindingMismatch,
                                    "both sides of an OR pattern must bind the same names",
                                    name.span,
                                )
                            })?
                            .clone();
                        if hidden {
                            // One retagging serves the arm: every side narrows the same union.
                            if self.inference.resolve(&projection.ty)
                                != self.inference.resolve(&local.ty)
                            {
                                return Err(unlike());
                            }
                        } else {
                            self.same(&projection.ty, &local.ty, name.span)?;
                        }
                        self.note_name(&name, NameTarget::Local(local.id));
                        local
                    };
                    if self.borrowed_place(&projection)
                        || alternative.narrowed.iter().any(|narrowing| {
                            narrowing.view
                                && narrowing.hidden == local.name
                                && !stepped.contains(&narrowing.name.text)
                                && !owned.contains(&narrowing.name.text)
                        })
                    {
                        borrowed.insert(local.id);
                    }
                    bindings.push((local, projection));
                }
                if seen.len() != locals.len() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::OrPatternBindingMismatch,
                        "both sides of an OR pattern must bind the same names",
                        arm.pattern.span,
                    ));
                }
                plans.push(PatternAlternative {
                    steps: alternative.steps,
                    bindings,
                });
            }
            // The guard and the body see the narrowed names: a step of the pattern makes the
            // values of `stepped`, a block around the body the others.
            let mut wrapped = Vec::new();
            for (at, narrowing) in narrowed.first().into_iter().flatten().enumerate() {
                let hidden = locals[&narrowing.hidden].clone();
                let local = self.bind(&narrowing.name, narrowing.to.clone(), false);
                // The same name written again on another side of an OR pattern.
                let mut noted = BTreeSet::from([narrowing.name.span.start]);
                for other in narrowed[1..].iter().flatten() {
                    if other.name.text == narrowing.name.text && noted.insert(other.name.span.start)
                    {
                        self.note_name(&other.name, NameTarget::Local(local.id));
                    }
                }
                if stepped.contains(&narrowing.name.text) {
                    borrowed.remove(&hidden.id);
                    self.step_narrowing(&mut plans, &narrowed, at, &hidden, &local);
                } else {
                    wrapped.push((hidden, local, narrowing.clone(), at));
                }
            }
            self.borrowed.extend(&borrowed);
            // A42: in `when` guards, exclusive payload bindings (`ref mut Payload`) are exposed
            // only as shared `ref Payload` so guards cannot mutate payloads before the arm runs.
            let mut exclusive_guard_locals = Vec::new();
            if arm.guard.is_some() {
                let exclusive_ids: BTreeSet<usize> = plans
                    .iter()
                    .flat_map(|plan| &plan.bindings)
                    .filter(|(_, projection)| {
                        matches!(projection.kind, TypedExprKind::Borrow(_, true))
                    })
                    .map(|(local, _)| local.id)
                    .collect();
                if !exclusive_ids.is_empty() {
                    let scope = self.scopes.last_mut().unwrap();
                    for local in scope.values_mut() {
                        if exclusive_ids.contains(&local.id)
                            && let Type::Reference(inner, true) = self.inference.resolve(&local.ty)
                        {
                            exclusive_guard_locals.push((local.name.clone(), local.ty.clone()));
                            local.ty = Type::Reference(inner, false);
                        }
                    }
                }
            }
            let guard_result = arm
                .guard
                .as_ref()
                .map(|guard| self.expression(guard, Some(&Type::Bool)))
                .transpose();
            if !exclusive_guard_locals.is_empty() {
                let scope = self.scopes.last_mut().unwrap();
                for (name, ty) in exclusive_guard_locals {
                    if let Some(local) = scope.get_mut(&name) {
                        local.ty = ty;
                    }
                }
            }
            let guard = guard_result?;
            let arm_soft = if arm_index == 0 { soft } else { None };
            let is_let_else_fallback = match_origin == Some(MatchOrigin::LetElse) && arm_index == 1;
            let defer_result_ready = result.is_none()
                || (has_float_literal_arm
                    && result
                        .as_ref()
                        .is_some_and(|ty| matches!(self.inference.resolve(ty), Type::Infer(_))));
            let should_defer_body = if has_float_literal_arm {
                Checker::untyped_numeric_tree(&arm.body)
                    && !Checker::tree_has_float_literal(&arm.body)
            } else {
                Checker::untyped_numeric_tree(&arm.body)
            };
            if defer_result_ready && has_guiding_arm && !is_let_else_fallback && should_defer_body {
                self.scopes.pop();
                deferred_arms.push((arm_index, arm_soft, wrapped));
                checked.push(TypedMatchArm {
                    alternatives: plans,
                    guard,
                    body: TypedExpr::error(arm.body.span),
                    borrowed,
                });
                continue;
            }
            if arm_soft.is_some() {
                self.soft_hint_class = arm_soft;
            }
            let mut body = if is_let_else_fallback {
                let checked_else = self.expression(&arm.body, None)?;
                if !self.expr_diverges(&checked_else) {
                    let resolved = self.inference.resolve(&checked_else.ty);
                    let shown_ty = self
                        .inference
                        .numeric_default(&resolved)
                        .unwrap_or(resolved);
                    let shown = if matches!(shown_ty, Type::Infer(_)) {
                        Type::Unit.display(&self.types)
                    } else {
                        shown_ty.display(&self.types)
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeMismatch,
                        format!(
                            "'else' branch of 'let ... else' must diverge, found '{shown}'"
                        ),
                        arm.body.span,
                    )
                    .with_help(
                        "end every path of the 'else' branch with 'return', 'break', 'continue', or 'unreachable ()'",
                    ));
                }
                if matches!(self.inference.resolve(&checked_else.ty), Type::Infer(_))
                    && let Some(expected_ty) = result.as_ref().filter(|ty| !ty.contains_error())
                {
                    self.same(&checked_else.ty, expected_ty, arm.body.span)?;
                }
                checked_else
            } else {
                let body = self.expression(&arm.body, result.as_ref())?;
                if first_typed_span.is_none() {
                    first_typed_span = Some(arm.body.span);
                }
                if !result.as_ref().is_some_and(Type::contains_error) {
                    result = self.sibling_hint(&body.ty, result.as_ref()).cloned();
                }
                body
            };
            // A view of a union that is not Copy keeps the matched storage shared for the whole
            // arm. A body that reaches that storage, which it may move or replace, gets the
            // narrowed value from a step of the pattern instead, which copies the payload as the
            // arms `:? W0 as x`, `:? W1 as x` do (A25, review round 1). The view of a Copy union
            // shares nothing: the body may move or replace the storage after the retagging has
            // read it (`Local::hides_narrowed`).
            if wrapped.iter().any(|(_, _, narrowing, _)| narrowing.shared)
                && reaches_any(
                    &body,
                    &reached_locals(
                        &matched,
                        self.inference
                            .resolve(&matched.ty)
                            .carries_loans(&self.types),
                    ),
                )
            {
                let (copied, kept): (Vec<_>, Vec<_>) = wrapped
                    .into_iter()
                    .partition(|(_, _, narrowing, _)| narrowing.shared);
                for (hidden, local, _, at) in copied {
                    borrowed.remove(&hidden.id);
                    self.step_narrowing(&mut plans, &narrowed, at, &hidden, &local);
                }
                wrapped = kept;
            }
            if !wrapped.is_empty() {
                body = self.narrowed_body(wrapped, body);
            }
            self.scopes.pop();
            checked.push(TypedMatchArm {
                alternatives: plans,
                guard,
                body,
                borrowed,
            });
        }
        if !deferred_arms.is_empty() {
            let can_guide = result.as_ref().is_none_or(|ty| self.can_guide_numeric(ty));
            if can_guide {
                for (arm_idx, arm_soft, wrapped) in deferred_arms {
                    self.soft_hint_class = arm_soft;
                    let mut body = self.expression(&arms[arm_idx].body, result.as_ref())?;
                    if !result.as_ref().is_some_and(Type::contains_error) {
                        result = self.sibling_hint(&body.ty, result.as_ref()).cloned();
                    }
                    if !wrapped.is_empty() {
                        body = self.narrowed_body(wrapped, body);
                    }
                    checked[arm_idx].body = body;
                }
            } else {
                let target_ty = result.clone().unwrap();
                let mut lead_ty: Option<Type> = None;
                for (arm_idx, arm_soft, wrapped) in deferred_arms {
                    self.soft_hint_class = arm_soft;
                    let mut body = self.expression(&arms[arm_idx].body, lead_ty.as_ref())?;
                    if lead_ty.is_none() {
                        lead_ty = Some(body.ty.clone());
                    }
                    if !wrapped.is_empty() {
                        body = self.narrowed_body(wrapped, body);
                    }
                    checked[arm_idx].body = body;
                }
                if let Some(ref lead) = lead_ty
                    && !target_ty.contains_error()
                {
                    self.same(&target_ty, lead, first_typed_span.unwrap_or(span))?;
                }
            }
        }
        self.scopes.pop();
        if let Some(slot) = slot {
            self.coverage[slot].arms = coverage;
        }
        Ok(value(
            TypedExprKind::Match(Box::new(TypedMatch {
                local: subject,
                value: Box::new(matched),
                arms: checked,
            })),
            self.inference
                .resolve(&result.expect("match has at least one arm")),
            span,
        ))
    }

    /// The names that the narrowings of an arm's `alternatives` (A25) bind by a step of the
    /// pattern, which builds the narrowed value from a copy of the payload, as the result of a
    /// recognizer is bound (`active_pattern`), instead of a block around the arm's body:
    ///
    /// - every narrowing of an arm with a guard: the guard reads the name before the arm is
    ///   chosen, when nothing may move out of the matched value yet. A narrowing whose union
    ///   has a member that is not Copy cannot be copied, so it is an error there;
    /// - a narrowing that would view the matched value while another binding of the same
    ///   alternative moves out of it, as `whole` does in `(:? (i64 | f64) as n) as whole`: the
    ///   retagging reads the view after the bindings are made. When the matched union is Copy,
    ///   only a move of the part that the narrowing views counts;
    /// - a narrowing into Copy members of a matched union that is not Copy and may hold loans
    ///   (`Narrowing::copied`), as `:? (i64 | f64) as n` of `(i64 | f64 | string | (i64 -> i64))`.
    ///
    /// The second set has the names whose hidden binding takes the matched value as a binding
    /// does instead of viewing it: a view of a Copy union beside a move of another part of the
    /// matched value.
    ///
    /// A step keeps the match from being a switch, so the other narrowings keep the block, unless
    /// the arm's body reaches the matched storage (`match_value`, once the body is checked).
    #[inline(never)]
    fn stepped_narrowings(
        &self,
        alternatives: &[Alternative],
        guarded: bool,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>), Diagnostic> {
        let mut stepped = BTreeSet::new();
        let mut owned = BTreeSet::new();
        for alternative in alternatives {
            for narrowing in &alternative.narrowed {
                if guarded {
                    if let Some(member) = &narrowing.moved {
                        // The `:?` that starts the pattern.
                        let marker = Span {
                            end: narrowing.span.start + 2,
                            ..narrowing.span
                        };
                        return Err(Diagnostic::of(
                            DiagnosticKind::TypeTestNarrowBorrowed,
                            format!(
                                "cannot narrow a value into {} in an arm with a guard because {} is not Copy",
                                narrowing.to.display(&self.types),
                                member.display(&self.types)
                            ),
                            marker,
                        )
                        .with_help(
                            "match each member with its own ':?' arm, or test the condition in the arm's body",
                        ));
                    }
                    stepped.insert(narrowing.name.text.clone());
                    continue;
                }
                if narrowing.copied {
                    stepped.insert(narrowing.name.text.clone());
                    continue;
                }
                if !narrowing.view {
                    continue;
                }
                // A binding that takes a value that is not Copy out of storage that is not
                // borrowed moves it; the hidden binding of a viewing narrowing does not.
                let moves = |(name, projection): &(Ident, TypedExpr)| {
                    let views = name.provenance == Provenance::Generated
                        && alternative
                            .narrowed
                            .iter()
                            .any(|other| other.view && other.hidden == name.text);
                    !views
                        && !self.inference.resolve(&projection.ty).is_copy(&self.types)
                        && !self.borrowed_place(projection)
                };
                let mut moved = alternative
                    .bindings
                    .iter()
                    .filter(|binding| moves(binding))
                    .map(|(_, projection)| projection)
                    .peekable();
                if moved.peek().is_none() {
                    continue;
                }
                // The view of a Copy union keeps nothing shared (`Narrowing::shared`), so only a
                // move of the part that it views meets it. Beside a move of another part, as
                // `s` in `(s, :? (i64 | [i64]) as x)`, the hidden binding takes the value as a
                // binding does (it moves out of an owned subject that is dead afterwards), and
                // the retagging copies the payload once (Copilot review round 1, verification).
                let (_, viewed) = alternative
                    .bindings
                    .iter()
                    .find(|(name, _)| {
                        name.provenance == Provenance::Generated && name.text == narrowing.hidden
                    })
                    .expect("a narrowing binds the matched value to its hidden name");
                if narrowing.shared || moved.any(|projection| overlaps(projection, viewed)) {
                    stepped.insert(narrowing.name.text.clone());
                } else {
                    owned.insert(narrowing.name.text.clone());
                }
            }
        }
        // Every alternative repeats the narrowings of the first one, with one hidden binding.
        owned.retain(|name| !stepped.contains(name));
        Ok((stepped, owned))
    }

    /// Binds the name of narrowing `at` of an arm (A25) by a step of the pattern: in each of the
    /// arm's `plans`, the hidden binding of the matched value gives way to a step that fills
    /// the local `$narrowed..` with the narrowed value, built from the payload of the case that
    /// the alternative tests, and `local` binds that local. Every member of the narrowed union
    /// is Copy (`stepped_narrowings`), so the payload is copied and the matched value is left
    /// as it is.
    #[inline(never)]
    fn step_narrowing(
        &mut self,
        plans: &mut [PatternAlternative],
        narrowed: &[Vec<Narrowing>],
        at: usize,
        hidden: &Local,
        local: &Local,
    ) {
        let first = &narrowed[0][at];
        let Type::Union(to_id, members) = &first.to else {
            unreachable!("a narrowing makes a value of an anonymous union")
        };
        let built = self.bind(
            &Ident {
                text: format!("$narrowed{}", self.next_local),
                span: first.name.span,
                provenance: Provenance::Generated,
            },
            first.to.clone(),
            false,
        );
        for (plan, narrowings) in plans.iter_mut().zip(narrowed) {
            let (from, into) = narrowings
                .iter()
                .find(|narrowing| narrowing.name.text == first.name.text)
                .expect("every alternative repeats the narrowings of the first")
                .case;
            let bound = plan
                .bindings
                .iter()
                .position(|(binding, _)| binding.id == hidden.id)
                .expect("the alternative binds the matched value");
            let (_, place) = plan.bindings.remove(bound);
            let payload = value(
                TypedExprKind::UnionPayload {
                    value: Box::new(place),
                    case_id: from,
                },
                self.inference.resolve(&members[into]),
                first.span,
            );
            let made = value(
                TypedExprKind::Construct {
                    union_id: *to_id,
                    case_id: into,
                    payload: Some(Box::new(payload)),
                },
                first.to.clone(),
                first.span,
            );
            plan.steps.push(PatternStep::Bind(built.clone(), made));
            plan.bindings.push((local.clone(), local_value(&built)));
        }
    }

    /// The body of an arm that narrows (A25): a block that binds each narrowed name to the
    /// hidden binding of its matched value, retagged as the narrowed union, around `body`. An
    /// owned payload moves from the hidden binding into the narrowed value; a hidden binding
    /// that views borrowed storage has only Copy payloads to give (`narrowing_pattern`).
    #[inline(never)]
    fn narrowed_body(
        &mut self,
        narrowed: Vec<(Local, Local, Narrowing, usize)>,
        body: TypedExpr,
    ) -> TypedExpr {
        let bindings = narrowed
            .into_iter()
            .map(|(hidden, local, narrowing, _)| {
                // Read at the empty span after the pattern, like the reads that `retag` makes.
                let read = Span {
                    start: narrowing.span.end,
                    ..narrowing.span
                };
                let matched = value(TypedExprKind::Local(hidden.id), hidden.ty.clone(), read);
                let narrow = self.retag(matched, narrowing.span, &narrowing.to, &narrowing.cases);
                (local, narrow)
            })
            .collect();
        let (ty, span) = (body.ty.clone(), body.span);
        value(
            TypedExprKind::Block {
                bindings,
                result: Box::new(body),
            },
            ty,
            span,
        )
    }

    /// GD91: resolves `pattern` in value mode and binds its first alternative's names for
    /// speculative builder probing before watermark rollback.
    pub(in crate::check) fn bind_pattern_for_probe(
        &mut self,
        pattern: &Pattern,
        value: TypedExpr,
    ) -> Result<(), Diagnostic> {
        let (alternatives, _) = self.pattern_alternatives(pattern, value, BindingMode::Value)?;
        if let Some(first) = alternatives.first() {
            for (name, bound) in &first.bindings {
                self.bind(name, bound.ty.clone(), false);
            }
        }
        Ok(())
    }

    /// Resolves a pattern into lowering alternatives and, from the same
    /// resolution, the pattern's coverage for the exhaustiveness check.
    fn pattern_alternatives(
        &mut self,
        pattern: &Pattern,
        mut matched: TypedExpr,
        mut mode: BindingMode,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        matched.ty = self.inference.resolve(&matched.ty);
        if matches!(
            pattern.kind,
            PatternKind::Literal(_)
                | PatternKind::Tuple(_)
                | PatternKind::Record(..)
                | PatternKind::Array(_)
                | PatternKind::ArrayRest(_)
                | PatternKind::List(_)
                | PatternKind::Cons(..)
        ) {
            let mut cur = matched.ty.clone();
            while let Some(inner) = self.inference.resolve(&cur).dereferenced() {
                if matches!(self.inference.resolve(&cur), Type::Reference(_, false)) {
                    mode = BindingMode::Shared;
                }
                cur = inner;
            }
            matched = Self::autoderef(matched);
        }
        let mut alternatives = vec![Alternative::default()];
        let coverage = match &pattern.kind {
            PatternKind::Wildcard => CoveragePat::Wildcard,
            PatternKind::Binding(name) => {
                if let Some(case) = self.pattern_case(name)? {
                    return self.case_pattern(name, case, &[], matched, mode);
                }
                if self.active_recognizer(name)?.is_some() {
                    return self.active_pattern(name, &[], matched);
                }
                if name.text.contains(['.', ':']) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::QualifiedPatternBinding,
                        "a pattern binding cannot be a qualified name",
                        name.span,
                    ));
                }
                let binding = if mode == BindingMode::Exclusive {
                    value(
                        TypedExprKind::Borrow(Box::new(matched.clone()), true),
                        Type::Reference(Box::new(matched.ty.clone()), true),
                        name.span,
                    )
                } else {
                    matched
                };
                alternatives[0].bindings.push((name.clone(), binding));
                CoveragePat::Wildcard
            }
            PatternKind::Apply(name, arguments) => {
                if let Some(case) = self.pattern_case(name)? {
                    return self.case_pattern(name, case, arguments, matched, mode);
                }
                return self.active_pattern(name, arguments, matched);
            }
            PatternKind::Argument(_, Some(alternative)) => {
                return self.pattern_alternatives(alternative, matched, mode);
            }
            PatternKind::Argument(_, None) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExpressionInPattern,
                    "expressions are only allowed as recognizer arguments; use 'when' for a guard",
                    pattern.span,
                ));
            }
            PatternKind::Literal(literal) => {
                let literal = self.expression(literal, Some(&matched.ty))?;
                self.require("Eq", matched.ty.clone(), pattern.span)?;
                let coverage = CoveragePat::Literal(Box::new(literal.clone()));
                alternatives[0].steps.push(PatternStep::Test(value(
                    TypedExprKind::Binary(BinaryOp::Equal, Box::new(matched), Box::new(literal)),
                    Type::Bool,
                    pattern.span,
                )));
                coverage
            }
            PatternKind::TypeTest(tested, binder, span) => {
                return self.type_test_pattern(
                    *span,
                    pattern.depth,
                    tested,
                    binder.as_ref(),
                    matched,
                );
            }
            PatternKind::Annotated(inner, annotation) => {
                let ty = self.annotation(annotation)?;
                self.same(&matched.ty, &ty, pattern.span)?;
                matched.ty = self.inference.resolve(&ty);
                return self.pattern_alternatives(inner, matched, mode);
            }
            PatternKind::As(inner, name) => {
                let (mut alternatives, coverage) =
                    self.pattern_alternatives(inner, matched.clone(), mode)?;
                let binding = if mode == BindingMode::Exclusive {
                    value(
                        TypedExprKind::Borrow(Box::new(matched.clone()), true),
                        Type::Reference(Box::new(matched.ty.clone()), true),
                        name.span,
                    )
                } else {
                    matched
                };
                for alternative in &mut alternatives {
                    alternative.bindings.push((name.clone(), binding.clone()));
                }
                return Ok((alternatives, coverage));
            }
            PatternKind::Or(left, right) => {
                let (mut alternatives, left) =
                    self.pattern_alternatives(left, matched.clone(), mode)?;
                let (others, right) = self.pattern_alternatives(right, matched, mode)?;
                alternatives.extend(others);
                if alternatives.len() > MAX_PATTERN_ALTERNATIVES {
                    return Err(Diagnostic::of(
                        DiagnosticKind::OrPatternAlternativesLimit,
                        "too many OR pattern alternatives",
                        pattern.span,
                    ));
                }
                return Ok((
                    alternatives,
                    CoveragePat::Or(Box::new(left), Box::new(right)),
                ));
            }
            PatternKind::And(left, right) => {
                let (left, left_coverage) =
                    self.pattern_alternatives(left, matched.clone(), mode)?;
                let (right, right_coverage) = self.pattern_alternatives(right, matched, mode)?;
                return Ok((
                    combine(left, right, pattern.span)?,
                    CoveragePat::And(Box::new(left_coverage), Box::new(right_coverage)),
                ));
            }
            PatternKind::Tuple(patterns) => {
                let types: Vec<_> = patterns.iter().map(|_| self.inference.fresh()).collect();
                self.same(&matched.ty, &Type::Tuple(types.clone()), pattern.span)?;
                matched.ty = self.inference.resolve(&matched.ty);
                let mut elements = Vec::new();
                for (index, (pattern, ty)) in patterns.iter().zip(types).enumerate() {
                    let projection = value(
                        TypedExprKind::Field(Box::new(matched.clone()), index),
                        self.inference.resolve(&ty),
                        pattern.span,
                    );
                    let (next, coverage) = self.pattern_alternatives(pattern, projection, mode)?;
                    alternatives = combine(alternatives, next, pattern.span)?;
                    elements.push(coverage);
                }
                CoveragePat::Constructor(Constructor::Tuple(patterns.len()), elements)
            }
            PatternKind::Record(name, fields) => {
                let (id, arguments) = if let Some(name) = name {
                    let id = self.names.record(self.module, &name.text, name.span)?;
                    let arguments = (0..self.types.records[id].parameters.len())
                        .map(|_| self.inference.fresh())
                        .collect();
                    self.same(&matched.ty, &Type::Record(id, arguments), pattern.span)?;
                    matched.ty = self.inference.resolve(&matched.ty);
                    let Type::Record(id, arguments) = &matched.ty else {
                        unreachable!("the pattern type was unified with a record")
                    };
                    (*id, arguments.clone())
                } else if let Type::Record(id, arguments) = self.inference.resolve(&matched.ty) {
                    (id, arguments)
                } else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::RecordPatternUnknownType,
                        "an unqualified record pattern needs a known record type",
                        pattern.span,
                    ));
                };
                self.record_storage(id, pattern.span)?;
                if let Some(name) = name {
                    self.note_name(name, NameTarget::Record(id));
                }
                let is_packed = self.types.records[id].packed.is_some();
                let mut seen = BTreeSet::new();
                let field_count = self.types.records[id].fields.len();
                let mut coverage = vec![CoveragePat::Wildcard; field_count];
                for field in fields {
                    if !seen.insert(field.name.text.clone()) {
                        return Err(duplicate(&field.name));
                    }
                    let index = self.types.records[id]
                        .fields
                        .iter()
                        .position(|(name, _)| name == &field.name.text)
                        .ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::RecordHasNoField,
                                format!("record has no field '{}'", field.name.text),
                                field.name.span,
                            )
                        })?;
                    self.note_name(&field.name, NameTarget::Field(id, index, field.shorthand));
                    if field.shorthand {
                        self.shorthand_fields
                            .push((field.name.span.source, field.name.span.start));
                    }
                    let ty = self
                        .inference
                        .resolve(&self.types.record_field(id, &arguments, index));
                    let projection = value(
                        TypedExprKind::Field(Box::new(matched.clone()), index),
                        ty,
                        field.pattern.span,
                    );
                    let (next, pat) =
                        self.pattern_alternatives(&field.pattern, projection, mode)?;
                    if is_packed
                        && next.iter().any(|alt| {
                            alt.bindings.iter().any(|(_, expr)| {
                                matches!(expr.kind, TypedExprKind::Borrow(_, true))
                            })
                        })
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::CollectionElementExclusiveBorrow,
                            format!(
                                "cannot borrow packed record field '{}' as mutable; match the packed record by value",
                                field.name.text
                            ),
                            field.pattern.span,
                        ));
                    }
                    alternatives = combine(alternatives, next, pattern.span)?;
                    coverage[index] = pat;
                }
                CoveragePat::Constructor(
                    Constructor::Record {
                        record_id: id,
                        field_count,
                    },
                    coverage,
                )
            }
            PatternKind::Array(patterns) | PatternKind::List(patterns) => {
                if matches!(self.inference.resolve(&matched.ty), Type::FixedArray(..)) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ArrayPatternOnFixedArray,
                        "fixed-length arrays cannot be destructured by patterns; index the elements instead",
                        pattern.span,
                    ));
                }
                let element = self.inference.fresh();
                let ty = if matches!(pattern.kind, PatternKind::List(_)) {
                    Type::List(Box::new(element.clone()))
                } else {
                    Type::Array(Box::new(element.clone()))
                };
                self.same(&matched.ty, &ty, pattern.span)?;
                matched.ty = self.inference.resolve(&matched.ty);
                alternatives[0]
                    .steps
                    .push(PatternStep::Test(Self::length_test(
                        &matched,
                        patterns.len(),
                        BinaryOp::Equal,
                        pattern.span,
                    )));
                let mut elements = Vec::new();
                for (index, pattern) in patterns.iter().enumerate() {
                    let index = value(TypedExprKind::Int(index as u128), Type::I64, pattern.span);
                    let projection = value(
                        TypedExprKind::Index(Box::new(matched.clone()), Box::new(index)),
                        self.inference.resolve(&element),
                        pattern.span,
                    );
                    let (next, coverage) =
                        self.pattern_alternatives(pattern, projection, BindingMode::Shared)?;
                    alternatives = combine(alternatives, next, pattern.span)?;
                    elements.push(coverage);
                }
                if matches!(pattern.kind, PatternKind::List(_)) {
                    CoveragePat::list(elements)
                } else {
                    CoveragePat::Constructor(Constructor::ArrayLen(patterns.len()), elements)
                }
            }
            PatternKind::ArrayRest(rest_pat) => {
                if matches!(self.inference.resolve(&matched.ty), Type::FixedArray(..)) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ArrayPatternOnFixedArray,
                        "fixed-length arrays cannot be destructured by patterns; index the elements instead",
                        pattern.span,
                    ));
                }
                let element = self.inference.fresh();
                let array_ty = Type::Array(Box::new(element.clone()));
                self.same(&matched.ty, &array_ty, pattern.span)?;
                matched.ty = self.inference.resolve(&matched.ty);
                let element = self.inference.resolve(&element);
                let prefix_len = rest_pat.prefix.len();
                let suffix_len = rest_pat.suffix.len();
                let min_len = prefix_len + suffix_len;
                if min_len > 0 {
                    alternatives[0]
                        .steps
                        .push(PatternStep::Test(Self::length_test(
                            &matched,
                            min_len,
                            BinaryOp::GreaterEqual,
                            pattern.span,
                        )));
                }
                let mut elements = Vec::with_capacity(min_len);
                for (index, sub) in rest_pat.prefix.iter().enumerate() {
                    let idx = value(TypedExprKind::Int(index as u128), Type::I64, sub.span);
                    let projection = value(
                        TypedExprKind::Index(Box::new(matched.clone()), Box::new(idx)),
                        element.clone(),
                        sub.span,
                    );
                    let (next, cov) =
                        self.pattern_alternatives(sub, projection, BindingMode::Shared)?;
                    alternatives = combine(alternatives, next, sub.span)?;
                    elements.push(cov);
                }
                if let Some(rest_ident) = &rest_pat.rest
                    && rest_ident.text != "_"
                {
                    if rest_ident.text.contains(['.', ':']) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::QualifiedPatternBinding,
                            "a pattern binding cannot be a qualified name",
                            rest_ident.span,
                        ));
                    }
                    let start = (prefix_len > 0).then(|| {
                        Box::new(value(
                            TypedExprKind::Int(prefix_len as u128),
                            Type::I64,
                            rest_pat.dotdot_span,
                        ))
                    });
                    let end = (suffix_len > 0).then(|| {
                        let len_expr = value(
                            TypedExprKind::Length(Box::new(matched.clone())),
                            Type::I64,
                            rest_pat.dotdot_span,
                        );
                        let sub_amt = value(
                            TypedExprKind::Int(suffix_len as u128),
                            Type::I64,
                            rest_pat.dotdot_span,
                        );
                        Box::new(value(
                            TypedExprKind::Binary(
                                BinaryOp::Subtract,
                                Box::new(len_expr),
                                Box::new(sub_amt),
                            ),
                            Type::I64,
                            rest_pat.dotdot_span,
                        ))
                    });
                    let slice_ty =
                        Type::Reference(Box::new(Type::Array(Box::new(element.clone()))), false);
                    let slice_proj = value(
                        TypedExprKind::Slice {
                            value: Box::new(matched.clone()),
                            start,
                            end,
                        },
                        slice_ty,
                        rest_ident.span,
                    );
                    for alt in &mut alternatives {
                        alt.bindings.push((rest_ident.clone(), slice_proj.clone()));
                    }
                }
                for (offset, sub) in rest_pat.suffix.iter().enumerate() {
                    let from_end = suffix_len - offset;
                    let len_expr = value(
                        TypedExprKind::Length(Box::new(matched.clone())),
                        Type::I64,
                        sub.span,
                    );
                    let sub_amt = value(TypedExprKind::Int(from_end as u128), Type::I64, sub.span);
                    let idx = value(
                        TypedExprKind::Binary(
                            BinaryOp::Subtract,
                            Box::new(len_expr),
                            Box::new(sub_amt),
                        ),
                        Type::I64,
                        sub.span,
                    );
                    let projection = value(
                        TypedExprKind::Index(Box::new(matched.clone()), Box::new(idx)),
                        element.clone(),
                        sub.span,
                    );
                    let (next, cov) =
                        self.pattern_alternatives(sub, projection, BindingMode::Shared)?;
                    alternatives = combine(alternatives, next, sub.span)?;
                    elements.push(cov);
                }
                CoveragePat::Constructor(
                    Constructor::ArrayAtLeast {
                        prefix: prefix_len,
                        suffix: suffix_len,
                        min_len,
                    },
                    elements,
                )
            }
            PatternKind::Cons(head, tail) => {
                let element = self.inference.fresh();
                self.same(
                    &matched.ty,
                    &Type::List(Box::new(element.clone())),
                    pattern.span,
                )?;
                matched.ty = self.inference.resolve(&matched.ty);
                alternatives[0]
                    .steps
                    .push(PatternStep::Test(Self::length_test(
                        &matched,
                        1,
                        BinaryOp::GreaterEqual,
                        pattern.span,
                    )));
                let index = value(TypedExprKind::Int(0), Type::I64, head.span);
                let projection = value(
                    TypedExprKind::Index(Box::new(matched.clone()), Box::new(index)),
                    self.inference.resolve(&element),
                    head.span,
                );
                let (next, head_coverage) =
                    self.pattern_alternatives(head, projection, BindingMode::Shared)?;
                alternatives = combine(alternatives, next, head.span)?;
                let projection = value(
                    TypedExprKind::ListTail(Box::new(matched.clone()), 1),
                    matched.ty.clone(),
                    tail.span,
                );
                let (next, tail_coverage) =
                    self.pattern_alternatives(tail, projection, BindingMode::Shared)?;
                alternatives = combine(alternatives, next, tail.span)?;
                CoveragePat::Constructor(Constructor::ListCons, vec![head_coverage, tail_coverage])
            }
        };
        Ok((alternatives, coverage))
    }

    /// Resolves a pattern name to a union case, which takes precedence over
    /// active recognizers and bindings. An unqualified case of another module
    /// that meets a recognizer of this module is ambiguous.
    fn pattern_case(&self, name: &Ident) -> Result<Option<(usize, usize, bool)>, Diagnostic> {
        self.names.pattern_case(self.module, name)
    }

    /// A case pattern tests the tag of the matched union, then matches the
    /// payload projection of that case against the payload pattern.
    fn case_pattern(
        &mut self,
        name: &Ident,
        (union_id, case_id, has_payload): (usize, usize, bool),
        arguments: &[Pattern],
        matched: TypedExpr,
        mode: BindingMode,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        self.note_case(name, union_id, case_id);
        let payload = match (has_payload, arguments) {
            (false, []) => None,
            (true, [payload]) => Some(payload),
            (true, []) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::CasePatternMissingPayload,
                    format!(
                        "union case '{}' carries a payload; match it with a payload pattern such as '{} _'",
                        name.text, name.text
                    ),
                    name.span,
                ));
            }
            (false, _) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::CasePatternUnexpectedPayload,
                    format!(
                        "union case '{}' has no payload; remove the patterns after it",
                        name.text
                    ),
                    name.span,
                ));
            }
            (true, _) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::CasePatternPayloadShape,
                    format!(
                        "union case '{}' carries one payload; match several values with one tuple pattern such as '{} (a, b)'",
                        name.text, name.text
                    ),
                    name.span,
                ));
            }
        };
        self.union_case_pattern(name.span, union_id, case_id, payload, matched, mode)
    }

    /// The tag test of case `case_id` of union `union_id` on the matched value (dereferenced),
    /// and the payload projection matched against `payload`: the shared part of a case pattern
    /// and a type test `:? T` (A24). `span` locates the test.
    fn union_case_pattern(
        &mut self,
        span: Span,
        union_id: usize,
        case_id: usize,
        payload: Option<&Pattern>,
        matched: TypedExpr,
        mode: BindingMode,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        let mut saw_ref = false;
        let mut all_mut = true;
        let mut cur = matched.ty.clone();
        while let Some(inner) = self.inference.resolve(&cur).dereferenced() {
            saw_ref = true;
            if !matches!(self.inference.resolve(&cur), Type::Reference(_, true)) {
                all_mut = false;
            }
            cur = inner;
        }
        let next_mode = if self.names.is_anonymous_union(union_id) {
            BindingMode::Value
        } else if saw_ref {
            if all_mut && mode != BindingMode::Shared {
                BindingMode::Exclusive
            } else {
                BindingMode::Shared
            }
        } else {
            mode
        };
        let mut matched = Self::autoderef(matched);
        let arity = self.types.unions[union_id].parameters.len();
        let args: Box<[Type]> = (0..arity).map(|_| self.inference.fresh()).collect();
        self.same(&matched.ty, &Type::Union(union_id, args), span)?;
        matched.ty = self.inference.resolve(&matched.ty);
        let tag = Type::Integer(32, true);
        let test = value(
            TypedExprKind::Binary(
                BinaryOp::Equal,
                Box::new(value(
                    TypedExprKind::UnionTag(Box::new(matched.clone())),
                    tag.clone(),
                    span,
                )),
                Box::new(value(TypedExprKind::Int(case_id as u128), tag, span)),
            ),
            Type::Bool,
            span,
        );
        let alternatives = vec![Alternative {
            steps: vec![PatternStep::Test(test)],
            ..Alternative::default()
        }];
        let case = Constructor::Union { union_id, case_id };
        let Some(pattern) = payload else {
            return Ok((alternatives, CoveragePat::Constructor(case, Vec::new())));
        };
        let Type::Union(_, args) = &matched.ty else {
            unreachable!("the pattern type was unified with a union")
        };
        let ty = self
            .types
            .union_payload(union_id, args, case_id)
            .expect("the case carries a payload");
        let projection = value(
            TypedExprKind::UnionPayload {
                value: Box::new(matched.clone()),
                case_id,
            },
            self.inference.resolve(&ty),
            pattern.span,
        );
        let (next, coverage) = self.pattern_alternatives(pattern, projection, next_mode)?;
        Ok((
            combine(alternatives, next, pattern.span)?,
            CoveragePat::Constructor(case, vec![coverage]),
        ))
    }

    /// A type test `:? T [as x]` (A24): the case of member `T` of the matched anonymous union
    /// (dereferenced), whose payload `as x` binds as a case payload does. The matched type must
    /// be known to be an anonymous union when the pattern is checked, and `T`, resolved as a type
    /// annotation of the body, one of its members, or an anonymous union of its members (A25,
    /// `narrowing_pattern`).
    #[inline(never)]
    fn type_test_pattern(
        &mut self,
        span: Span,
        depth: usize,
        tested: &TypeExpr,
        binder: Option<&Ident>,
        matched: TypedExpr,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        // The `:?` that starts the pattern.
        let marker = Span {
            end: span.start + 2,
            ..span
        };
        let mut target = self.inference.resolve(&Self::autoderef(matched.clone()).ty);
        // A number literal takes a number type, never an anonymous union: it is named by the type
        // it takes when nothing else decides it.
        if let Some(default) = self.inference.numeric_default(&target) {
            target = default;
        }
        let (union_id, members) = match &target {
            Type::Union(id, members) if self.names.is_anonymous_union(*id) => (*id, members),
            Type::Error => {
                return Ok((
                    vec![Alternative {
                        steps: vec![PatternStep::Test(TypedExpr::error(span))],
                        ..Alternative::default()
                    }],
                    CoveragePat::Opaque,
                ));
            }
            Type::Infer(_) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeTestUnknownScrutinee,
                    "the type of the matched value must be known to use ':?'",
                    marker,
                )
                .with_help("annotate the parameter or binding with its anonymous union type"));
            }
            other => {
                let error = Diagnostic::of(
                    DiagnosticKind::TypeTestNotAnonymousUnion,
                    format!(
                        "':?' tests a member of an anonymous union, but the matched value has type {}",
                        other.display(&self.types)
                    ),
                    marker,
                );
                // The help fits a named union only.
                return Err(if matches!(other, Type::Union(..)) {
                    error.with_help("match the cases of a named union by name")
                } else {
                    error
                });
            }
        };
        let ty = self.annotation(tested)?;
        let ty = self.inference.resolve(&ty);
        if matches!(&ty, Type::Union(id, _) if self.names.is_anonymous_union(*id)) {
            return self.narrowing_pattern(span, tested.span, binder, matched, &target, &ty);
        }
        let Some(case) = self.type_test_member(&ty, members, tested.span)? else {
            return Err(self.not_tested_member(&ty, &target, members, tested.span));
        };
        // The payload: a wildcard (a type test covers the whole member), which the binder names as
        // `_ as x` does. The name always binds, as after the `as` of any pattern: a case or an
        // active recognizer of that name does not make it a pattern (A24, Copilot review round 5).
        // A narrowing binds its name directly, never as a pattern (`narrowing_pattern`).
        let payload_span = binder.map_or(span, |name| name.span);
        let wildcard = Pattern {
            kind: PatternKind::Wildcard,
            span: payload_span,
            depth,
        };
        let payload = match binder {
            Some(name) if name.text != "_" => Pattern {
                kind: PatternKind::As(Box::new(wildcard), name.clone()),
                span: payload_span,
                depth,
            },
            _ => wildcard,
        };
        self.union_case_pattern(
            span,
            union_id,
            case,
            Some(&payload),
            matched,
            BindingMode::Value,
        )
    }

    /// The member of `members` that the type `ty` after `:?` names: the one equal to it, or the
    /// only one that still holds an inference variable, or that differs from `ty` only in what
    /// unification does not compare, and is `ty` as unification reads the two, which becomes
    /// `ty`. A value is adapted where it is injected; a type test adapts nothing (`agrees`), and
    /// neither does a narrowing, which moves the payload as it is.
    fn type_test_member(
        &mut self,
        ty: &Type,
        members: &[Type],
        span: Span,
    ) -> Result<Option<usize>, Diagnostic> {
        if let Some(case) = members.iter().position(|member| member == ty) {
            return Ok(Some(case));
        }
        let fitting: Vec<usize> = members
            .iter()
            .enumerate()
            .filter(|(_, member)| self.agrees(ty, member))
            .map(|(case, _)| case)
            .collect();
        match fitting.as_slice() {
            [case] => {
                self.same(&members[*case], ty, span)?;
                Ok(Some(*case))
            }
            _ => Ok(None),
        }
    }

    #[cold]
    #[inline(never)]
    fn not_tested_member(
        &self,
        ty: &Type,
        target: &Type,
        members: &[Type],
        span: Span,
    ) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::TypeTestNotMember,
            format!(
                "{} is not a member of {}",
                ty.display(&self.types),
                target.display(&self.types)
            ),
            span,
        )
        .with_help(anonymous_union::members_help(members, &self.types))
    }

    /// A type test `:? W [as x]` whose type `narrowed` is an anonymous union (A25): the matched
    /// value (dereferenced), of the anonymous union `target`, holds one of the members of `W`,
    /// each of which is a member of `target`. The alternatives test the tag for each member of
    /// `W` in turn, and the coverage is that of `:? W0 | :? W1 | ...`.
    ///
    /// `as x` binds the value as a value of `W`. When `W` has every member of `target`, it is
    /// the matched value itself, bound as `x as` binds it, with nothing to test. Otherwise the
    /// value is made anew, with the tag of `W`. The projection of a pattern binding has to be a
    /// place (code generation takes its address, and ownership evaluates it twice while the
    /// subject is protected), so a new value cannot be one. Each alternative binds the matched
    /// value to a hidden name and records a `Narrowing`, from which `match_value` binds `x`:
    ///
    /// - by a block around the arm's body (`narrowed_body`, `retag`): an owned payload moves
    ///   into the new value, and a payload in borrowed storage is copied. When every member of
    ///   `W` is Copy, the hidden binding views the matched value also where a binding would
    ///   move it, so that the narrowing leaves the value whole, as the arms `:? W0 as x`,
    ///   `:? W1 as x` do, and also where a binding would copy it, a Copy union with an array
    ///   member, so that only the payload is copied (`Local::hides_narrowed`);
    /// - or by a step of the pattern that copies the payload (`stepped_narrowings`), in an arm
    ///   with a guard, where the view would meet a move and where the matched union may hold
    ///   loans, which no view may, and (`match_value`) where the arm's body reaches the matched
    ///   storage of a view that keeps it shared, which the body may move or replace.
    ///
    /// A copy needs a Copy payload: `as x` in borrowed storage (here) or under a guard
    /// (`stepped_narrowings`) is an error when a member of `W` is not Copy
    /// (`type_test_narrow_borrowed`).
    #[inline(never)]
    fn narrowing_pattern(
        &mut self,
        span: Span,
        tested: Span,
        binder: Option<&Ident>,
        matched: TypedExpr,
        target: &Type,
        narrowed: &Type,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        let (Type::Union(union_id, members), Type::Union(_, wanted)) = (target, narrowed) else {
            unreachable!("both types are anonymous unions")
        };
        // (the case of `target`, the case of `W`) for each member of `W`.
        let mut cases: Vec<(usize, usize)> = Vec::with_capacity(wanted.len());
        for (into, member) in wanted.iter().enumerate() {
            let from = self
                .type_test_member(member, members, tested)?
                .filter(|from| cases.iter().all(|(other, _)| other != from));
            let Some(from) = from else {
                return Err(self.not_tested_member(member, target, members, tested));
            };
            cases.push((from, into));
        }
        let binder = binder.filter(|name| name.text != "_");
        let mut place = Self::autoderef(matched);
        place.ty = self.inference.resolve(&place.ty);
        if cases.len() == members.len() {
            let mut alternative = Alternative::default();
            if let Some(name) = binder {
                alternative.bindings.push((name.clone(), place));
            }
            return Ok((vec![alternative], CoveragePat::Wildcard));
        }
        let moved = wanted
            .iter()
            .map(|member| self.inference.resolve(member))
            .find(|member| !member.is_copy(&self.types));
        if binder.is_some()
            && self.borrowed_place(&place)
            && let Some(member) = &moved
        {
            // The `:?` that starts the pattern.
            let marker = Span {
                end: span.start + 2,
                ..span
            };
            return Err(Diagnostic::of(
                DiagnosticKind::TypeTestNarrowBorrowed,
                format!(
                    "cannot narrow a borrowed value into {} because {} is not Copy",
                    narrowed.display(&self.types),
                    member.display(&self.types)
                ),
                marker,
            )
            .with_help("match each member with its own ':?' arm, or match an owned value"));
        }
        // A view of a value that may hold loans would lose them (`TypedMatchArm::views`); a Copy
        // value is copied whole by a binding that does not view it, an array member too (Copilot
        // review round 1). A type variable may stand for a type that holds loans, which
        // ownership and code generation see in each specialization (`Type::contains_unknown`):
        // `(i64 | f64 | Maybe<'a>)` with `'a` a pair of a string and a function is not Copy and
        // holds loans, so the narrowing steps in every specialization (Copilot review round 1,
        // verification).
        let copy = place.ty.is_copy(&self.types);
        let loans = place.ty.carries_loans(&self.types) || place.ty.contains_unknown();
        let view = moved.is_none() && !loans;
        let shared = view && !copy;
        let copied = moved.is_none() && loans && !copy;
        let tag = Type::Integer(32, true);
        let mut alternatives = Vec::with_capacity(cases.len());
        let mut coverage: Option<CoveragePat> = None;
        for &(from, into) in &cases {
            let test = value(
                TypedExprKind::Binary(
                    BinaryOp::Equal,
                    Box::new(value(
                        TypedExprKind::UnionTag(Box::new(place.clone())),
                        tag.clone(),
                        span,
                    )),
                    Box::new(value(TypedExprKind::Int(from as u128), tag.clone(), span)),
                ),
                Type::Bool,
                span,
            );
            let mut alternative = Alternative {
                steps: vec![PatternStep::Test(test)],
                ..Alternative::default()
            };
            if let Some(name) = binder {
                let hidden = narrowed_name(&name.text);
                // Ownership reports a move or a borrow of the hidden binding at its projection:
                // at the binder, which the source spells, as for a case payload.
                alternative.bindings.push((
                    Ident {
                        text: hidden.clone(),
                        span: name.span,
                        provenance: Provenance::Generated,
                    },
                    TypedExpr {
                        span: name.span,
                        ..place.clone()
                    },
                ));
                alternative.narrowed.push(Narrowing {
                    name: name.clone(),
                    hidden,
                    to: narrowed.clone(),
                    cases: cases.clone(),
                    case: (from, into),
                    moved: moved.clone(),
                    view,
                    shared,
                    copied,
                    span,
                });
            }
            alternatives.push(alternative);
            let case = CoveragePat::Constructor(
                Constructor::Union {
                    union_id: *union_id,
                    case_id: from,
                },
                vec![CoveragePat::Wildcard],
            );
            coverage = Some(match coverage {
                Some(others) => CoveragePat::Or(Box::new(others), Box::new(case)),
                None => case,
            });
        }
        Ok((
            alternatives,
            coverage.expect("an anonymous union has members"),
        ))
    }

    /// The payload pattern among the `arguments` of the recognizer `id` (G45), from its
    /// declaration rather than its signature, which may be poisoned: the last argument when there
    /// is one more argument than the recognizer's extra parameters (its parameters but the
    /// input), and none for a partial recognizer whose declared result is `bool`.
    fn poisoned_payload<'p>(&self, id: usize, arguments: &'p [Pattern]) -> Option<&'p Pattern> {
        self.names.active_payload(id, arguments)
    }

    /// The names that `pattern` binds, read from its syntax alone (G45): its bindings that are no
    /// case or recognizer, the names of `as` and of a type test, through tuples, records, arrays,
    /// lists, the payloads of cases and recognizers, and the first side of an or-pattern. A value
    /// argument of a recognizer binds nothing.
    fn payload_binders(&self, pattern: &Pattern, binders: &mut Vec<Ident>) {
        self.names.pattern_binders(self.module, pattern, binders);
    }

    fn active_recognizer(&self, name: &Ident) -> Result<Option<(usize, ActiveCase)>, Diagnostic> {
        self.names
            .active_pattern(self.module, &name.text, name.span)
    }

    fn active_argument(pattern: &Pattern) -> Result<Expr, Diagnostic> {
        let kind = match &pattern.kind {
            PatternKind::Binding(name) => {
                let mut segments = name.text.split('.');
                let root = segments.next().expect("a name has a first segment");
                let mut kind = ExprKind::Name(Ident {
                    text: root.into(),
                    span: name.span,
                    provenance: name.provenance,
                });
                for (depth, field) in segments.enumerate() {
                    let value = Expr {
                        kind,
                        span: name.span,
                        depth: depth + 1,
                    };
                    kind = ExprKind::Field(
                        Box::new(value),
                        Ident {
                            text: field.into(),
                            span: name.span,
                            provenance: name.provenance,
                        },
                    );
                }
                kind
            }
            PatternKind::Literal(expression) | PatternKind::Argument(expression, _) => {
                return Ok((**expression).clone());
            }
            PatternKind::Tuple(elements) => ExprKind::Tuple(
                elements
                    .iter()
                    .map(Self::active_argument)
                    .collect::<Result<_, _>>()?,
            ),
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ActiveArgumentNotValue,
                    "a recognizer argument must be a value expression, not a binding pattern",
                    pattern.span,
                ));
            }
        };
        Ok(Expr {
            kind,
            span: pattern.span,
            depth: pattern.depth,
        })
    }

    fn active_pattern(
        &mut self,
        name: &Ident,
        arguments: &[Pattern],
        matched: TypedExpr,
    ) -> Result<(Vec<Alternative>, CoveragePat), Diagnostic> {
        let (id, active_case) = self.active_recognizer(name)?.ok_or_else(|| {
            let unknown = Diagnostic::of(
                DiagnosticKind::UnknownCaseOrActivePattern,
                format!("unknown union case or active pattern '{}'", name.text),
                name.span,
            );
            find::with_suggestions(unknown, &name.text, name.span, &self.pattern_pool())
        })?;
        let (kind, ty) = self.function(id, name.span)?;
        if ty.contains_error() {
            // The recognizer's signature is poisoned, and its error is reported where it is
            // declared. The names of the payload pattern are still bound, as values of the error
            // type, so the arm does not report them as unknown values (G45).
            let mut binders = Vec::new();
            if let Some(payload) = self.poisoned_payload(id, arguments) {
                self.payload_binders(payload, &mut binders);
            }
            return Ok((
                vec![Alternative {
                    steps: vec![PatternStep::Test(TypedExpr::error(name.span))],
                    bindings: binders
                        .into_iter()
                        .map(|binder| {
                            let span = binder.span;
                            (binder, TypedExpr::error(span))
                        })
                        .collect(),
                    ..Alternative::default()
                }],
                CoveragePat::Opaque,
            ));
        }
        let Type::Function(parameters, result) = &ty else {
            unreachable!("recognizer signature checked")
        };
        let extras = parameters.len() - 1;
        let union_case = match active_case {
            ActiveCase::MaybePartial => {
                let Type::Union(union_id, _) = result.as_ref() else {
                    unreachable!("Maybe result checked")
                };
                Some((
                    *union_id,
                    self.types.unions[*union_id]
                        .cases
                        .iter()
                        .position(|(case, _)| case == "Some")
                        .unwrap(),
                ))
            }
            ActiveCase::TotalCase { index, .. } => {
                let Type::Union(union_id, _) = result.as_ref() else {
                    unreachable!("union result checked")
                };
                Some((*union_id, index))
            }
            _ => None,
        };
        let payload_type = match active_case {
            ActiveCase::BoolPartial => None,
            ActiveCase::TotalSingle => Some(result.as_ref().clone()),
            ActiveCase::MaybePartial | ActiveCase::TotalCase { .. } => {
                let Type::Union(union_id, args) = result.as_ref() else {
                    unreachable!()
                };
                self.types
                    .union_payload(*union_id, args, union_case.unwrap().1)
            }
        };
        let payload = if arguments.len() == extras + 1 && payload_type.is_some() {
            arguments.last()
        } else if arguments.len() == extras
            && payload_type.as_ref().is_none_or(|ty| *ty == Type::Unit)
        {
            None
        } else {
            return Err(Diagnostic::of(
                DiagnosticKind::ActivePatternArgumentCount,
                format!(
                    "recognizer '{}' expects {extras} arguments{}",
                    name.text,
                    match &payload_type {
                        Some(Type::Unit) => " and an optional unit payload pattern",
                        Some(_) => " followed by a payload pattern",
                        None => " and no payload pattern",
                    }
                ),
                name.span,
            ));
        };
        let mut values = Vec::new();
        for (argument, ty) in arguments[..extras].iter().zip(parameters.iter()) {
            values.push(self.argument(&Self::active_argument(argument)?, ty)?);
        }
        let input = self.inference.resolve(parameters.last().unwrap());
        let input = match input {
            Type::Reference(_, false) if matches!(matched.ty, Type::Reference(_, false)) => {
                self.same(&matched.ty, &input, name.span)?;
                matched
            }
            Type::Reference(inner, false) => {
                let matched = Self::autoderef(matched);
                self.same(&matched.ty, &inner, name.span)?;
                value(
                    TypedExprKind::Borrow(Box::new(matched), false),
                    Type::Reference(inner, false),
                    name.span,
                )
            }
            Type::Reference(_, true) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ActivePatternMutatesInput,
                    "active recognizers cannot mutate the matched input",
                    name.span,
                ));
            }
            input => {
                let matched = if polymorph::is_unknown(&input) {
                    matched
                } else {
                    Self::autoderef(matched)
                };
                self.same(&matched.ty, &input, name.span)?;
                matched
            }
        };
        values.push(input);
        let result_type = self.inference.resolve(result);
        let callee = value(kind, self.inference.resolve(&ty), name.span);
        let call = value(
            TypedExprKind::Call(Box::new(callee), values),
            result_type.clone(),
            name.span,
        );
        if active_case == ActiveCase::BoolPartial {
            return Ok((
                vec![Alternative {
                    steps: vec![PatternStep::Test(call)],
                    ..Alternative::default()
                }],
                CoveragePat::Opaque,
            ));
        }
        let local = self.bind(
            &Ident {
                text: format!("$recognizer{}", self.next_local),
                span: name.span,
                provenance: Provenance::Generated,
            },
            result_type,
            false,
        );
        let (mut alternatives, payload) = if let Some((union_id, case_id)) = union_case {
            let wildcard = Pattern {
                kind: PatternKind::Wildcard,
                span: name.span,
                depth: 1,
            };
            let has_payload = payload_type.is_some();
            let patterns = if has_payload {
                std::slice::from_ref(payload.unwrap_or(&wildcard))
            } else {
                &[]
            };
            let (alternatives, _) = self.case_pattern(
                name,
                (union_id, case_id, has_payload),
                patterns,
                local_value(&local),
                BindingMode::Value,
            )?;
            (alternatives, None)
        } else if let Some(payload) = payload {
            let (alternatives, coverage) =
                self.pattern_alternatives(payload, local_value(&local), BindingMode::Value)?;
            (alternatives, Some(Box::new(coverage)))
        } else {
            (vec![Alternative::default()], None)
        };
        for alternative in &mut alternatives {
            alternative
                .steps
                .insert(0, PatternStep::Bind(local.clone(), call.clone()));
        }
        let coverage = match active_case {
            ActiveCase::TotalSingle => CoveragePat::Total(payload),
            ActiveCase::TotalCase { index, count } => CoveragePat::ActiveCase {
                function: id,
                index,
                count,
            },
            _ => CoveragePat::Opaque,
        };
        Ok((alternatives, coverage))
    }

    fn length_test(matched: &TypedExpr, count: usize, operator: BinaryOp, span: Span) -> TypedExpr {
        let length = value(
            TypedExprKind::Length(Box::new(matched.clone())),
            Type::I64,
            span,
        );
        let count = value(TypedExprKind::Int(count as u128), Type::I64, span);
        value(
            TypedExprKind::Binary(operator, Box::new(length), Box::new(count)),
            Type::Bool,
            span,
        )
    }
}

fn coverage_pat_has_active(pat: &CoveragePat) -> bool {
    match pat {
        CoveragePat::Wildcard | CoveragePat::Literal(_) => false,
        CoveragePat::Constructor(_, args) => args.iter().any(coverage_pat_has_active),
        CoveragePat::Or(a, b) | CoveragePat::And(a, b) => {
            coverage_pat_has_active(a) || coverage_pat_has_active(b)
        }
        CoveragePat::Total(_) | CoveragePat::ActiveCase { .. } | CoveragePat::Opaque => true,
    }
}

fn root_local_of_place(mut expr: &TypedExpr) -> Option<usize> {
    loop {
        match &expr.kind {
            TypedExprKind::Local(id) => return Some(*id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ListTail(inner, _)
            | TypedExprKind::Borrow(inner, _)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::UnionPayload { value: inner, .. } => expr = inner,
            _ => return None,
        }
    }
}

impl Checker<'_> {
    /// Whether every execution path of `expr` diverges out of the enclosing scope (B15).
    /// Loop bodies (`While`, `ForRange`, `ForEach`) are not traversed by `expr_diverges` because a
    /// loop may run zero iterations unless it is `while true` without `break`, so `Break` and
    /// `Continue` here always target a loop enclosing `expr`.
    fn expr_diverges(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Error | TypedExprKind::Return(_) | TypedExprKind::Reraise => true,
            TypedExprKind::Break | TypedExprKind::Continue => true,
            TypedExprKind::Lambda { .. } | TypedExprKind::RoutineGo(_) => false,
            TypedExprKind::Call(callee, args) => {
                self.expr_diverges(callee)
                    || args.iter().any(|arg| self.expr_diverges(arg))
                    || self.is_noreturn_call(callee, args.len())
            }
            TypedExprKind::HostCall(_, args) | TypedExprKind::Parallel(_, args) => {
                args.iter().any(|arg| self.expr_diverges(arg))
            }
            TypedExprKind::Block { bindings, result } => {
                bindings.iter().any(|(_, value)| self.expr_diverges(value))
                    || self.expr_diverges(result)
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr_diverges(condition)
                    || (self.expr_diverges(then_branch) && self.expr_diverges(else_branch))
            }
            TypedExprKind::Match(m) => {
                self.expr_diverges(&m.value)
                    || (!m.arms.is_empty()
                        && m.arms.iter().all(|arm| self.expr_diverges(&arm.body)))
            }
            TypedExprKind::While { condition, body } => {
                self.expr_diverges(condition)
                    || (matches!(condition.kind, TypedExprKind::Bool(true))
                        && !contains_loop_break(body))
            }
            TypedExprKind::ForRange(fr) => {
                self.expr_diverges(&fr.start)
                    || self.expr_diverges(&fr.step)
                    || self.expr_diverges(&fr.finish)
            }
            TypedExprKind::ForEach(fe) => self.expr_diverges(&fe.source),
            TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, left, _) => {
                self.expr_diverges(left)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                self.expr_diverges(argument)
                    || self.expr_diverges(callee)
                    || self.is_noreturn_call(callee, 1)
            }
            TypedExprKind::SelectWait(wait) => wait.arms.iter().any(|arm| match &arm.guard {
                None => {
                    self.expr_diverges(&arm.channel)
                        || arm
                            .send
                            .as_ref()
                            .is_some_and(|send| self.expr_diverges(send))
                }
                Some(guard) => {
                    self.expr_diverges(guard)
                        || (matches!(guard.kind, TypedExprKind::Bool(true))
                            && (self.expr_diverges(&arm.channel)
                                || arm
                                    .send
                                    .as_ref()
                                    .is_some_and(|send| self.expr_diverges(send))))
                }
            }),
            TypedExprKind::Try(typed_try) => {
                (self.expr_diverges(&typed_try.body) && self.expr_diverges(&typed_try.handler))
                    || typed_try
                        .finally
                        .as_ref()
                        .is_some_and(|finally| self.expr_diverges(finally))
            }
            _ => expr
                .children()
                .into_iter()
                .any(|child| self.expr_diverges(child)),
        }
    }

    fn is_noreturn_call(&self, callee: &TypedExpr, args_len: usize) -> bool {
        let mut total_args = args_len;
        let mut head = callee;
        while let TypedExprKind::Call(inner, more) = &head.kind {
            total_args += more.len();
            head = inner;
        }
        match &head.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                instance.builtin == Builtin::Unreachable && total_args == 1
            }
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                let Some(scheme) = self.signatures.get(*id) else {
                    return false;
                };
                if scheme.is_poisoned() || scheme.signature.parameters.len() != total_args {
                    return false;
                }
                let Type::Variable(ret_var) = &scheme.signature.result else {
                    return false;
                };
                scheme.variables.contains(ret_var)
                    && !scheme
                        .signature
                        .parameters
                        .iter()
                        .any(|param| polymorph::variables(param).contains(ret_var))
                    && !scheme
                        .constraints
                        .iter()
                        .any(|c| polymorph::variables(&c.ty).contains(ret_var))
                    && !scheme.members.iter().any(|m| {
                        polymorph::variables(&m.receiver).contains(ret_var)
                            || m.signature
                                .as_ref()
                                .is_some_and(|sig| polymorph::variables(sig).contains(ret_var))
                    })
            }
            _ => false,
        }
    }
}

fn contains_loop_break(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Break => true,
        TypedExprKind::While { condition, .. } => contains_loop_break(condition),
        TypedExprKind::ForRange(fr) => {
            contains_loop_break(&fr.start)
                || contains_loop_break(&fr.step)
                || contains_loop_break(&fr.finish)
        }
        TypedExprKind::ForEach(fe) => contains_loop_break(&fe.source),
        TypedExprKind::Lambda(..) | TypedExprKind::RoutineGo(_) => false,
        _ => expr.children().into_iter().any(contains_loop_break),
    }
}

fn exits_by_return(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Return(_) => true,
        TypedExprKind::Lambda(..) | TypedExprKind::RoutineGo(_) => false,
        _ => expr.children().into_iter().any(exits_by_return),
    }
}

fn exits_while_let(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Break | TypedExprKind::Return(_) => true,
        TypedExprKind::While { condition, .. } => {
            contains_loop_break(condition) || exits_by_return(expr)
        }
        TypedExprKind::ForRange(fr) => {
            contains_loop_break(&fr.start)
                || contains_loop_break(&fr.step)
                || contains_loop_break(&fr.finish)
                || exits_by_return(expr)
        }
        TypedExprKind::ForEach(fe) => contains_loop_break(&fe.source) || exits_by_return(expr),
        TypedExprKind::Lambda(..) | TypedExprKind::RoutineGo(_) => false,
        _ => expr.children().into_iter().any(exits_while_let),
    }
}

fn guard_has_call_or_wait(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Call(..)
        | TypedExprKind::HostCall(..)
        | TypedExprKind::Method(..)
        | TypedExprKind::TypeFunction(..)
        | TypedExprKind::SelectWait(_)
        | TypedExprKind::RoutineGo(_)
        | TypedExprKind::DynDispatch { .. } => true,
        TypedExprKind::Lambda(..) => false,
        _ => expr.children().into_iter().any(guard_has_call_or_wait),
    }
}

fn collect_mentioned_locals(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    match &expr.kind {
        TypedExprKind::Local(id) => {
            out.insert(*id);
        }
        TypedExprKind::Lambda(lam) => {
            out.extend(lam.captures.iter().map(|c| c.id));
            return;
        }
        _ => {}
    }
    for child in expr.children() {
        collect_mentioned_locals(child, out);
    }
}

fn collect_while_let_mutations(
    expr: &TypedExpr,
    local_id: usize,
    mutated: &mut BTreeSet<usize>,
    borrow_operands: &mut Vec<(usize, Type)>,
    direct_local_use: &mut bool,
) {
    match &expr.kind {
        TypedExprKind::Assign(target, _) | TypedExprKind::Borrow(target, true) => {
            if let Some(root) = root_local_of_place(target) {
                mutated.insert(root);
            }
        }
        // `whole_view` and `ref mut xs[a..b]` borrow the place exclusively (C08, GD89).
        TypedExprKind::Slice { value, .. } if expr.ty.is_view() => {
            if let Some(root) = root_local_of_place(value) {
                mutated.insert(root);
            }
        }
        TypedExprKind::BorrowOperand(target) => {
            if let Some(root) = root_local_of_place(target) {
                borrow_operands.push((root, expr.ty.clone()));
            }
        }
        TypedExprKind::Dereference(inner) if matches!(inner.kind, TypedExprKind::Local(id) if id == local_id) =>
        {
            return;
        }
        TypedExprKind::Local(id) if *id == local_id => {
            *direct_local_use = true;
            return;
        }
        TypedExprKind::Local(id) => {
            borrow_operands.push((*id, expr.ty.clone()));
            return;
        }
        _ => {}
    }
    for child in expr.children() {
        collect_while_let_mutations(child, local_id, mutated, borrow_operands, direct_local_use);
    }
}

fn unchanged_while_let_candidate(
    while_let: &WhileLetExpr,
    matched: &TypedExpr,
    coverage_arms: &[CoverageArm],
) -> Option<UnchangedWhileLet> {
    let ident = match &while_let.value.kind {
        ExprKind::Name(ident) => ident,
        ExprKind::Borrow(inner, false, _) | ExprKind::Dereference(inner, _) => match &inner.kind {
            ExprKind::Name(ident) => ident,
            _ => return None,
        },
        _ => return None,
    };
    if ident.provenance != Provenance::User {
        return None;
    }
    let first_cov = coverage_arms.first()?;
    if coverage_pat_has_active(&first_cov.pattern) {
        return None;
    }
    let TypedExprKind::Match(m) = &matched.kind else {
        return None;
    };
    let (matched_value, typed_arms) = (&m.value, &m.arms);
    let mut cursor = matched_value.as_ref();
    let (local_id, local_ty) = loop {
        match &cursor.kind {
            TypedExprKind::Local(id) => break (*id, cursor.ty.clone()),
            TypedExprKind::Borrow(inner, false)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::Dereference(inner) => cursor = inner,
            _ => return None,
        }
    };
    let arm0 = typed_arms.first()?;
    if arm0.guard.as_ref().is_some_and(exits_while_let) || exits_while_let(&arm0.body) {
        return None;
    }
    let guard_locals = if let Some(guard) = &arm0.guard {
        if guard_has_call_or_wait(guard) {
            return None;
        }
        let mut locals = BTreeSet::new();
        collect_mentioned_locals(guard, &mut locals);
        Some(locals)
    } else {
        None
    };
    let mut mutated = BTreeSet::new();
    let mut borrow_operands = Vec::new();
    let mut direct_local_use = false;
    if let Some(guard) = &arm0.guard {
        collect_while_let_mutations(
            guard,
            local_id,
            &mut mutated,
            &mut borrow_operands,
            &mut direct_local_use,
        );
    }
    collect_while_let_mutations(
        &arm0.body,
        local_id,
        &mut mutated,
        &mut borrow_operands,
        &mut direct_local_use,
    );
    let mut exclusive_bindings = Vec::new();
    for alt in &arm0.alternatives {
        for (local, proj) in &alt.bindings {
            if matches!(proj.kind, TypedExprKind::Borrow(_, true)) {
                if mutated.contains(&local.id) {
                    return None;
                }
                exclusive_bindings.push(local.id);
            }
        }
    }
    Some(UnchangedWhileLet {
        name: ident.text.clone(),
        span: while_let.value.span,
        local_id,
        local_ty,
        direct_local_use,
        mutated,
        borrow_operands,
        exclusive_bindings,
        guard_locals,
    })
}

impl Names {
    /// Resolves a pattern name to a union case, which takes precedence over
    /// active recognizers and bindings. An unqualified case of another module
    /// that meets a recognizer of this module is ambiguous.
    pub(in crate::check) fn pattern_case(
        &self,
        module: &str,
        name: &Ident,
    ) -> Result<Option<(usize, usize, bool)>, Diagnostic> {
        let case = match self.case_path(module, &name.text, name.span) {
            Ok(Some(case)) => case,
            Ok(None) => return Ok(None),
            Err(error)
                if !name.text.contains(['.', ':'])
                    && error.kind == Some(DiagnosticKind::PrivateNameAccess.id()) =>
            {
                return match self.active_pattern(module, &name.text, name.span)? {
                    Some(_) => Ok(None),
                    None => Err(error),
                };
            }
            Err(error) => return Err(error),
        };
        if !name.text.contains(['.', ':'])
            && case.info.module != module
            && self.has_active_pattern(module, &format!("{module}.{}", name.text))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AmbiguousPatternName,
                format!(
                    "'{}' names both the union case '{}' and an active pattern of module '{}'; qualify the case as '{}'",
                    name.text, case.info.name, module, case.info.name
                ),
                name.span,
            ));
        }
        Ok(Some((case.info.id, case.case, case.has_payload)))
    }

    pub(in crate::check) fn active_payload<'p>(
        &self,
        id: usize,
        arguments: &'p [Pattern],
    ) -> Option<&'p Pattern> {
        let declared = self.declared.get(id)?;
        let arity = declared.parameters.len();
        (arity > 0 && !declared.bool_partial && arguments.len() == arity)
            .then(|| arguments.last())
            .flatten()
    }

    /// The names that `pattern` binds, read from its syntax alone (G45): its bindings that are no
    /// case or recognizer, the names of `as` and of a type test, through tuples, records, arrays,
    /// lists, the payloads of cases and recognizers, and the first side of an or-pattern. A value
    /// argument of a recognizer binds nothing.
    pub(in crate::check) fn pattern_binders(
        &self,
        module: &str,
        pattern: &Pattern,
        binders: &mut Vec<Ident>,
    ) {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Argument(_, None) | PatternKind::Literal(_) => {}
            PatternKind::Argument(_, Some(alternative)) => {
                self.pattern_binders(module, alternative, binders);
            }
            PatternKind::Binding(name) => {
                if !name.text.contains(['.', ':'])
                    && matches!(self.pattern_case(module, name), Ok(None))
                    && matches!(self.active_pattern(module, &name.text, name.span), Ok(None))
                {
                    binders.push(name.clone());
                }
            }
            // A case comes before a recognizer of the same name, as in `pattern_alternatives`.
            PatternKind::Apply(name, arguments) => match self.pattern_case(module, name) {
                Ok(Some(_)) => {
                    for argument in arguments {
                        self.pattern_binders(module, argument, binders);
                    }
                }
                Ok(None) => {
                    if let Ok(Some((id, _))) = self.active_pattern(module, &name.text, name.span)
                        && let Some(payload) = self.active_payload(id, arguments)
                    {
                        self.pattern_binders(module, payload, binders);
                    }
                }
                Err(_) => {}
            },
            PatternKind::Tuple(patterns)
            | PatternKind::Array(patterns)
            | PatternKind::List(patterns) => {
                for pattern in patterns {
                    self.pattern_binders(module, pattern, binders);
                }
            }
            PatternKind::ArrayRest(rest_pat) => {
                for pattern in &rest_pat.prefix {
                    self.pattern_binders(module, pattern, binders);
                }
                if let Some(rest) = &rest_pat.rest
                    && rest.text != "_"
                    && !rest.text.contains(['.', ':'])
                {
                    binders.push(rest.clone());
                }
                for pattern in &rest_pat.suffix {
                    self.pattern_binders(module, pattern, binders);
                }
            }
            PatternKind::Record(_, fields) => {
                for field in fields {
                    self.pattern_binders(module, &field.pattern, binders);
                }
            }
            PatternKind::Cons(left, right) | PatternKind::And(left, right) => {
                self.pattern_binders(module, left, binders);
                self.pattern_binders(module, right, binders);
            }
            PatternKind::Or(left, _) => self.pattern_binders(module, left, binders),
            PatternKind::As(pattern, name) => {
                self.pattern_binders(module, pattern, binders);
                binders.push(name.clone());
            }
            PatternKind::Annotated(pattern, _) => self.pattern_binders(module, pattern, binders),
            PatternKind::TypeTest(_, binder, _) => {
                if let Some(name) = binder.as_ref().filter(|name| name.text != "_") {
                    binders.push(name.clone());
                }
            }
        }
    }
}
